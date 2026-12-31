//! `FakeSessionBus` (testing/E2E.md §2.1, §2.6; M2.X3): a private `dbus-daemon --session` for the Linux tray suites
//! (INT-15, E2E-16). It plays the desktop's tray host, a fake `org.kde.StatusNotifierWatcher` that can go away and
//! come back, and clicks the app's StatusNotifierItem menu as a user would. An app launched with [`FakeSessionBus::env`]
//! shows its real tray on this bus instead of the recorded one. It also plays the desktop's notification server, a
//! fake `org.freedesktop.Notifications` that records every `Notify` call (AC-NOTIF-16) and clicks notifications
//! (`ActionInvoked`, AC-NOTIF-17).
//!
//! `dbus-daemon` is a capability (`dbus`): a test that cannot start the bus ends with [`crate::skip_without`].

use std::collections::HashMap;
use std::io::{BufRead as _, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use zbus::object_server::SignalEmitter;
use zbus::{Connection, OwnedVariant, Structure, Variant, connection};

use crate::Must;

/// The item interface and the menu interface the app serves.
const ITEM: &str = "org.kde.StatusNotifierItem";
const MENU: &str = "com.canonical.dbusmenu";

/// A private session bus, killed on drop.
pub struct FakeSessionBus {
    child: Child,
    address: String,
    client: Connection,
    /// The watcher's connection while a tray host is present.
    watcher: Option<Connection>,
    items: Arc<Mutex<Vec<String>>>,
    /// The notification server's connection: it owns the name and sends the server's signals.
    notifications: Connection,
    notified: Arc<Mutex<Vec<NotifyCall>>>,
    closed: Arc<Mutex<Vec<u32>>>,
    server: Arc<ServerKnobs>,
}

/// What the fake notification server lists and does, changed by the test while the app runs.
#[derive(Default)]
struct ServerKnobs {
    /// The capabilities `GetCapabilities` lists.
    capabilities: Mutex<Vec<String>>,
    /// How many `GetCapabilities` calls came in.
    capability_calls: AtomicUsize,
    /// Whether `Notify` signals the click (`ActionInvoked(id, "default")`) before it replies.
    click_before_reply: Mutex<bool>,
    /// Whether do not disturb is on.
    inhibited: AtomicBool,
}

/// One `org.freedesktop.Notifications.Notify` call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotifyCall {
    pub app_name: String,
    pub app_icon: String,
    pub summary: String,
    pub body: String,
    pub actions: Vec<String>,
    /// The app asks for no sound.
    pub suppress_sound: bool,
}

/// The fake notification server: every `Notify` is recorded and gets the next id.
struct Notifications {
    calls: Arc<Mutex<Vec<NotifyCall>>>,
    closed: Arc<Mutex<Vec<u32>>>,
    knobs: Arc<ServerKnobs>,
}

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Notifications {
    #[allow(clippy::too_many_arguments)]
    async fn notify(
        &self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
        app_name: &str,
        _replaces_id: u32,
        app_icon: &str,
        summary: &str,
        body: &str,
        actions: Vec<String>,
        hints: HashMap<String, OwnedVariant>,
        _expire_timeout: i32,
    ) -> u32 {
        let id = {
            let mut calls = self.calls.lock().unwrap_or_else(PoisonError::into_inner);
            calls.push(NotifyCall {
                app_name: app_name.to_owned(),
                app_icon: app_icon.to_owned(),
                summary: summary.to_owned(),
                body: body.to_owned(),
                actions,
                suppress_sound: hints
                    .get("suppress-sound")
                    .is_some_and(|hint| bool::try_from(hint) == Ok(true)),
            });
            u32::try_from(calls.len()).unwrap_or(u32::MAX)
        };
        if *self
            .knobs
            .click_before_reply
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
        {
            let _ = emitter
                .emit("org.freedesktop.Notifications", "ActionInvoked", &(id, "default"))
                .await;
            // The reply trails the signal, so the client has seen the click before it knows the id.
            std::thread::sleep(Duration::from_millis(50));
        }
        id
    }

    /// KDE's: do not disturb is on.
    #[zbus(property)]
    fn inhibited(&self) -> bool {
        self.knobs.inhibited.load(Ordering::SeqCst)
    }

    fn close_notification(&self, id: u32) {
        self.closed.lock().unwrap_or_else(PoisonError::into_inner).push(id);
    }

    fn get_capabilities(&self) -> Vec<String> {
        self.knobs.capability_calls.fetch_add(1, Ordering::SeqCst);
        self.knobs
            .capabilities
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn get_server_information(&self) -> (String, String, String, String) {
        (
            "zk-fake".to_owned(),
            "zookeepr".to_owned(),
            "0".to_owned(),
            "1.2".to_owned(),
        )
    }
}

/// The fake `org.kde.StatusNotifierWatcher`: a host is registered; items are recorded.
struct Watcher {
    items: Arc<Mutex<Vec<String>>>,
}

#[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    fn register_status_notifier_item(&self, service: &str) {
        self.items
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(service.to_owned());
    }

    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn protocol_version(&self) -> i32 {
        0
    }
}

/// Sends `org.freedesktop.Notifications.ActionInvoked(id, action)` from `conn` at `path`.
fn emit_action(conn: &Connection, path: &str, id: u32, action: &str) {
    zbus::block_on(conn.emit_signal(
        None::<()>,
        path,
        "org.freedesktop.Notifications",
        "ActionInvoked",
        &(id, action),
    ))
    .must("ActionInvoked");
}

impl FakeSessionBus {
    /// Starts the bus with a tray host present; `Err` says why `dbus-daemon` cannot start.
    pub fn start() -> Result<FakeSessionBus, String> {
        let mut child = Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--nopidfile", "--print-address=1"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("dbus-daemon cannot start: {e}"))?;
        crate::procs::own(child.id());
        let mut line = String::new();
        BufReader::new(child.stdout.take().must("dbus-daemon stdout"))
            .read_line(&mut line)
            .must("the bus address");
        let address = line.trim().to_owned();
        let client = zbus::block_on(connection::Builder::address(address.as_str()).build())
            .must("a client connection to the private bus");
        let notified = Arc::<Mutex<Vec<NotifyCall>>>::default();
        let closed = Arc::<Mutex<Vec<u32>>>::default();
        let knobs = Arc::new(ServerKnobs {
            capabilities: Mutex::new(vec!["actions".to_owned(), "body".to_owned()]),
            ..ServerKnobs::default()
        });
        let server = Notifications {
            calls: notified.clone(),
            closed: closed.clone(),
            knobs: knobs.clone(),
        };
        let notifications = connection::Builder::address(address.as_str())
            .serve_at("/org/freedesktop/Notifications", server)
            .name("org.freedesktop.Notifications")
            .build();
        let notifications = zbus::block_on(notifications).must("the fake notification server");
        let mut bus = FakeSessionBus {
            child,
            address,
            client,
            watcher: None,
            items: Arc::default(),
            notifications,
            notified,
            closed,
            server: knobs,
        };
        bus.add_host();
        Ok(bus)
    }

    pub fn address(&self) -> &str {
        &self.address
    }

    /// The variable that points an app at this bus.
    pub fn env(&self) -> (String, String) {
        ("DBUS_SESSION_BUS_ADDRESS".to_owned(), self.address.clone())
    }

    /// The tray host appears: a new watcher owns `org.kde.StatusNotifierWatcher` (no-op while one does).
    pub fn add_host(&mut self) {
        if self.watcher.is_some() {
            return;
        }
        let watcher = Watcher {
            items: self.items.clone(),
        };
        let conn = connection::Builder::address(self.address.as_str())
            .serve_at("/StatusNotifierWatcher", watcher)
            .name("org.kde.StatusNotifierWatcher")
            .build();
        let conn = zbus::block_on(conn).must("the fake StatusNotifierWatcher");
        self.watcher = Some(conn);
    }

    /// The tray host goes away (the panel crashed or the session has none).
    pub fn remove_host(&mut self) {
        self.watcher = None;
    }

    /// Every `Notify` call so far, in order.
    pub fn notify_calls(&self) -> Vec<NotifyCall> {
        self.notified.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The notifications the app closed (`CloseNotification`), in order.
    pub fn closed(&self) -> Vec<u32> {
        self.closed.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The user clicks notification `id` (`action` `default`) or one of its buttons: the server's broadcast
    /// `ActionInvoked(id, action)` (AC-NOTIF-17).
    pub fn invoke_action(&self, id: u32, action: &str) {
        self.invoke_action_at("/org/freedesktop/Notifications", id, action);
    }

    /// The server's `ActionInvoked(id, action)` from object `path`, which is not the service's own.
    pub fn invoke_action_at(&self, path: &str, id: u32, action: &str) {
        emit_action(&self.notifications, path, id, action);
    }

    /// Another peer on the bus (not the notification server) sends `ActionInvoked(id, action)` from the service's
    /// object path.
    pub fn invoke_action_from_peer(&self, id: u32, action: &str) {
        let peer =
            zbus::block_on(connection::Builder::address(self.address.as_str()).build()).must("a peer connection");
        emit_action(&peer, "/org/freedesktop/Notifications", id, action);
    }

    /// The capabilities the server lists from now on (`GetCapabilities`).
    pub fn set_capabilities(&self, capabilities: &[&str]) {
        *self.server.capabilities.lock().unwrap_or_else(PoisonError::into_inner) =
            capabilities.iter().map(|c| (*c).to_owned()).collect();
    }

    /// The user switches do not disturb on or off.
    pub fn set_inhibited(&self, inhibited: bool) {
        self.server.inhibited.store(inhibited, Ordering::SeqCst);
    }

    /// How many `GetCapabilities` calls the server has answered.
    pub fn capability_calls(&self) -> usize {
        self.server.capability_calls.load(Ordering::SeqCst)
    }

    /// From now on every `Notify` signals the click (`ActionInvoked(id, "default")`) before it replies.
    pub fn click_before_reply(&self) {
        *self
            .server
            .click_before_reply
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = true;
    }

    /// Every item registration so far, in order (an item registers again with each new host).
    pub fn registrations(&self) -> Vec<String> {
        self.items.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Whether `name` (an item's bus name) has an owner: false once the app removed its icon.
    pub fn has_owner(&self, name: &str) -> bool {
        let name = zbus::names::BusName::try_from(name).must("a bus name");
        zbus::block_on(async {
            let dbus = zbus::fdo::DBusProxy::new(&self.client).await.must("the bus proxy");
            dbus.name_has_owner(name).await.unwrap_or(false)
        })
    }

    /// The menu of item `name`, top to bottom: `(id, label)`, a separator's label being `None`.
    pub fn menu(&self, name: &str) -> Vec<(i32, Option<String>)> {
        type Node = (i32, HashMap<String, OwnedVariant>, Vec<OwnedVariant>);
        let (_, (_, _, children)): (u32, Node) = self
            .call(
                name,
                "/MenuBar",
                MENU,
                "GetLayout",
                &(0i32, -1i32, Vec::<String>::new()),
            )
            .body()
            .deserialize()
            .must("GetLayout");
        children
            .into_iter()
            .map(|child| {
                let structure: Structure<'_> = Variant::from(child).try_into().must("a menu node");
                let (id, props, _): Node = structure.try_into().must("a menu node");
                let label = props
                    .get("label")
                    .and_then(|v| v.try_clone().ok())
                    .and_then(|v| String::try_from(v).ok());
                (id, label)
            })
            .collect()
    }

    /// Clicks the menu row labelled `label` of item `name`.
    #[track_caller]
    pub fn click(&self, name: &str, label: &str) {
        let menu = self.menu(name);
        let (id, _) = menu
            .iter()
            .find(|(_, l)| l.as_deref() == Some(label))
            .must(format!("no menu row {label:?} in {menu:?}"));
        self.call(
            name,
            "/MenuBar",
            MENU,
            "Event",
            &(*id, "clicked", Variant::from(0i32), 0u32),
        );
    }

    /// A left click on the icon of item `name` (`Activate`).
    pub fn activate(&self, name: &str) {
        self.call(name, "/StatusNotifierItem", ITEM, "Activate", &(0i32, 0i32));
    }

    /// The app's reply to one call on item `name`.
    fn call<B>(&self, name: &str, path: &str, interface: &str, method: &str, body: &B) -> zbus::Message
    where
        B: zbus::export::serde::Serialize + zbus::DynamicType,
    {
        zbus::block_on(self.client.call_method(Some(name), path, Some(interface), method, body)).must(method)
    }
}

impl Drop for FakeSessionBus {
    fn drop(&mut self) {
        self.watcher = None;
        let _ = self.child.kill();
        let _ = self.child.wait();
        crate::procs::disown(self.child.id());
    }
}
