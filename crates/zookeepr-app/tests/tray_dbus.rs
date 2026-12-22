//! The Linux StatusNotifierItem (M1.U23, D12) on a private session bus (`dbus-daemon --session`), with a fake
//! `org.kde.StatusNotifierWatcher`: no watcher means no tray host (the app then quits on close, AC-TRAY-04); with
//! one, the item registers, serves the Huddle icon (AC-TRAY-05) and the `com.canonical.dbusmenu` menu model
//! (AC-TRAY-02), turns clicks into tray commands, and follows the host going and coming back.
//!
//! Skipped (with a note) where no `dbus-daemon` is installed.

#![cfg(target_os = "linux")]

use std::collections::HashMap;
use std::io::{BufRead as _, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use zbus::blocking::{Connection, connection};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Structure, Value};
use zookeepr_app::tray_sys::{TrayEvent, linux};
use zookeepr_app::vm::close::{TrayCommand, TrayHost};
use zookeepr_app::vm::tray::{OPEN, QUIT, QUIT_STOP, TRAY_16_SVG, Variant, argb, parse_grid};

const PATIENCE: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(10);
const ITEM: &str = "org.kde.StatusNotifierItem";

/// A private session bus, killed on drop.
struct Bus {
    child: Child,
    address: String,
}

impl Bus {
    fn start() -> Result<Bus, String> {
        let mut child = Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--nopidfile", "--print-address=1"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("dbus-daemon cannot start: {e}"))?;
        let stdout = child.stdout.take().expect("stdout");
        let mut line = String::new();
        BufReader::new(stdout).read_line(&mut line).expect("bus address");
        Ok(Bus {
            child,
            address: line.trim().to_owned(),
        })
    }

    fn connect(&self) -> Connection {
        connection::Builder::address(self.address.as_str())
            .and_then(|b| b.build())
            .expect("client connection")
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A fake `org.kde.StatusNotifierWatcher` with a registered host.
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

fn watcher(bus: &Bus) -> (Connection, Arc<Mutex<Vec<String>>>) {
    let items = Arc::new(Mutex::new(Vec::new()));
    let conn = connection::Builder::address(bus.address.as_str())
        .and_then(|b| b.serve_at("/StatusNotifierWatcher", Watcher { items: items.clone() }))
        .and_then(|b| b.name("org.kde.StatusNotifierWatcher"))
        .and_then(|b| b.build())
        .expect("watcher");
    (conn, items)
}

type Events = Arc<Mutex<Vec<TrayEvent>>>;

fn sink() -> (zookeepr_app::tray_sys::Sink, Events) {
    let events: Events = Arc::default();
    let seen = events.clone();
    (
        Arc::new(move |e| seen.lock().unwrap_or_else(PoisonError::into_inner).push(e)),
        events,
    )
}

fn icon() -> Vec<u8> {
    argb(&parse_grid(TRAY_16_SVG).expect("grid"), Variant::White)
}

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < PATIENCE, "timed out waiting for {what}");
        std::thread::sleep(POLL);
    }
}

fn get(client: &Connection, dest: &str, path: &str, iface: &str, name: &str) -> OwnedValue {
    client
        .call_method(
            Some(dest),
            path,
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &(iface, name),
        )
        .and_then(|reply| reply.body().deserialize::<OwnedValue>())
        .unwrap_or_else(|e| panic!("{iface}.{name}: {e}"))
}

/// AC-TRAY-04 (platform side), AC-CORE-44: a session bus without a StatusNotifierWatcher has no tray host;
/// nothing is registered.
#[test]
fn no_sni_host_registers_nothing() {
    let bus = match Bus::start() {
        Ok(bus) => bus,
        Err(why) => return zookeepr_testkit::skip_without("dbus", &why),
    };
    let (sink, events) = sink();
    let tray = linux::start(Some(&bus.address), icon(), "zookeepr", sink).expect("bus");
    assert!(tray.is_none());
    let client = bus.connect();
    let dbus = zbus::blocking::fdo::DBusProxy::new(&client).expect("proxy");
    let name = format!("{ITEM}-{}-1", std::process::id());
    assert!(
        !dbus
            .name_has_owner(name.as_str().try_into().expect("name"))
            .expect("has owner")
    );
    assert!(events.lock().unwrap_or_else(PoisonError::into_inner).is_empty());
}

/// AC-TRAY-02, AC-TRAY-05 on the wire: the item registers with the watcher, serves the 16 px Huddle pixmap and the
/// menu Open zookeepr, separator, Quit, Quit and stop all terminals; clicks and activation become tray commands.
/// When the watcher goes, the host is gone; a new watcher gets the item registered again.
#[test]
fn sni_item_registers_serves_the_menu_and_follows_the_host() {
    let bus = match Bus::start() {
        Ok(bus) => bus,
        Err(why) => return zookeepr_testkit::skip_without("dbus", &why),
    };
    let (watcher_conn, items) = watcher(&bus);
    let (sink, events) = sink();
    let tray = linux::start(Some(&bus.address), icon(), "zookeepr", sink)
        .expect("bus")
        .expect("a tray host");
    let name = tray.name().to_owned();
    assert_eq!(name, format!("{ITEM}-{}-1", std::process::id()));
    assert_eq!(
        *items.lock().unwrap_or_else(PoisonError::into_inner),
        std::slice::from_ref(&name)
    );

    let client = bus.connect();
    let title: String = get(&client, &name, "/StatusNotifierItem", ITEM, "Title")
        .try_into()
        .expect("title");
    assert_eq!(title, "zookeepr");
    let pixmaps: Vec<(i32, i32, Vec<u8>)> = get(&client, &name, "/StatusNotifierItem", ITEM, "IconPixmap")
        .try_into()
        .expect("pixmap");
    assert_eq!(pixmaps, [(16, 16, icon())]);
    let menu: OwnedObjectPath = get(&client, &name, "/StatusNotifierItem", ITEM, "Menu")
        .try_into()
        .expect("menu path");
    assert_eq!(menu.as_str(), "/MenuBar");

    // The menu model.
    type Node = (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);
    let (_, (root, _, children)): (u32, Node) = client
        .call_method(
            Some(name.as_str()),
            "/MenuBar",
            Some("com.canonical.dbusmenu"),
            "GetLayout",
            &(0i32, -1i32, Vec::<String>::new()),
        )
        .and_then(|reply| reply.body().deserialize())
        .expect("GetLayout");
    assert_eq!(root, 0);
    let rows: Vec<(i32, Option<String>, Option<String>)> = children
        .into_iter()
        .map(|child| {
            let structure: Structure<'_> = Value::from(child).try_into().expect("structure");
            let (id, props, _): Node = structure.try_into().expect("node");
            let text = |key: &str| {
                props
                    .get(key)
                    .map(|v| String::try_from(v.try_clone().expect("clone")).expect("str"))
            };
            (id, text("label"), text("type"))
        })
        .collect();
    assert_eq!(
        rows,
        [
            (1, Some(OPEN.to_owned()), None),
            (2, None, Some("separator".to_owned())),
            (3, Some(QUIT.to_owned()), None),
            (4, Some(QUIT_STOP.to_owned()), None),
        ]
    );

    // Clicks and activation.
    for id in [1i32, 2, 3, 4] {
        client
            .call_method(
                Some(name.as_str()),
                "/MenuBar",
                Some("com.canonical.dbusmenu"),
                "Event",
                &(id, "clicked", Value::from(0i32), 0u32),
            )
            .expect("Event");
    }
    client
        .call_method(
            Some(name.as_str()),
            "/StatusNotifierItem",
            Some(ITEM),
            "Activate",
            &(0i32, 0i32),
        )
        .expect("Activate");
    assert_eq!(
        *events.lock().unwrap_or_else(PoisonError::into_inner),
        [
            TrayEvent::Command(TrayCommand::Open),
            TrayEvent::Command(TrayCommand::Quit),
            TrayEvent::Command(TrayCommand::QuitAndStop),
            TrayEvent::Command(TrayCommand::Open),
        ]
    );
    events.lock().unwrap_or_else(PoisonError::into_inner).clear();

    // The host goes away, then comes back: the item registers with the new watcher.
    drop(watcher_conn);
    wait_for("the host to go", || {
        events.lock().unwrap_or_else(PoisonError::into_inner).as_slice() == [TrayEvent::Host(TrayHost::Absent)]
    });
    let (_watcher_conn, items) = watcher(&bus);
    wait_for("the host to come back", || {
        events.lock().unwrap_or_else(PoisonError::into_inner).last() == Some(&TrayEvent::Host(TrayHost::Present))
    });
    wait_for("the item to register again", || {
        items.lock().unwrap_or_else(PoisonError::into_inner).contains(&name)
    });

    // Dropping the tray releases its name: the host removes the icon.
    drop(tray);
    let dbus = zbus::blocking::fdo::DBusProxy::new(&client).expect("proxy");
    assert!(
        !dbus
            .name_has_owner(name.as_str().try_into().expect("name"))
            .expect("has owner")
    );
}
