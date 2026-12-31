//! The Linux StatusNotifierItem (M1.U23, D12) on a private session bus (`dbus-daemon --session`), with a fake
//! `org.kde.StatusNotifierWatcher`: no watcher means no tray host (the app then quits on close, AC-TRAY-04); with
//! one, the item registers, serves the Huddle icon (AC-TRAY-05) and the `com.canonical.dbusmenu` menu model
//! (AC-TRAY-02), announces what changed in them (AC-TRAY-31), turns clicks into tray events, and follows the host going and coming back.
//!
//! Skipped (with a note) where no `dbus-daemon` is installed.

#![cfg(target_os = "linux")]

use std::collections::HashMap;
use std::io::{BufRead as _, BufReader};
use std::num::NonZeroUsize;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use zbus::{Connection, OwnedObjectPath, OwnedVariant, Structure, Variant as Value, connection};
use zookeepr_app::tray_sys::{Icon as _, TrayEvent, linux};
use zookeepr_app::vm::close::{TrayCommand, TrayHost};
use zookeepr_app::vm::dev_mark::DevMark;
use zookeepr_app::vm::tray::icon::{ICON_SIZE, Variant, raster};
use zookeepr_app::vm::tray::menu::{Kind, Menu, Row, View};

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
        zbus::block_on(connection::Builder::address(self.address.as_str()).build()).expect("client connection")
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
        .serve_at("/StatusNotifierWatcher", Watcher { items: items.clone() })
        .name("org.kde.StatusNotifierWatcher")
        .build();
    (zbus::block_on(conn).expect("watcher"), items)
}

type Pixmaps = Vec<(i32, i32, Vec<u8>)>;
type ToolTip = (String, Pixmaps, String, String);
type Events = Arc<Mutex<Vec<TrayEvent>>>;

fn sink() -> (zookeepr_app::tray_sys::Sink, Events) {
    let events: Events = Arc::default();
    let seen = events.clone();
    (
        Arc::new(move |e| seen.lock().unwrap_or_else(PoisonError::into_inner).push(e)),
        events,
    )
}

fn icon(attention: bool) -> Vec<u8> {
    raster(DevMark(false), attention, ICON_SIZE)
        .expect("icon")
        .argb(Variant::White)
}

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < PATIENCE, "timed out waiting for {what}");
        std::thread::sleep(POLL);
    }
}

fn get(client: &Connection, dest: &str, path: &str, iface: &str, name: &str) -> OwnedVariant {
    zbus::block_on(client.call_method(
        Some(dest),
        path,
        Some("org.freedesktop.DBus.Properties"),
        "Get",
        &(iface, name),
    ))
    .and_then(|reply| reply.body().deserialize::<OwnedVariant>())
    .unwrap_or_else(|e| panic!("{iface}.{name}: {e}"))
}

/// Whether somebody on the bus owns `name`.
fn has_owner(client: &Connection, name: &str) -> bool {
    zbus::block_on(async {
        let dbus = zbus::fdo::DBusProxy::new(client).await.expect("proxy");
        dbus.name_has_owner(name.try_into().expect("name"))
            .await
            .expect("has owner")
    })
}

/// One row as the host gets it: its id, its label and whether it is enabled; a separator has neither.
type WireRow = (i32, Option<String>, Option<bool>);

fn wire(view: &View) -> Vec<WireRow> {
    let row = |row: &Row| match row.kind {
        Kind::Separator => (row.id, None, None),
        kind => (row.id, Some(row.text.replace('_', "__")), Some(kind != Kind::Note)),
    };
    view.rows.iter().map(row).collect()
}

/// The tray host's side of item `name`.
struct Host<'a> {
    client: &'a Connection,
    name: &'a str,
}

impl Host<'_> {
    fn menu_call<B: serde::Serialize + zbus::DynamicType>(&self, method: &str, body: &B) -> zbus::Message {
        let call = self.client.call_method(
            Some(self.name),
            "/MenuBar",
            Some("com.canonical.dbusmenu"),
            method,
            body,
        );
        zbus::block_on(call).unwrap_or_else(|e| panic!("{method}: {e}"))
    }

    /// The menu's revision and rows.
    fn layout(&self) -> (u32, Vec<WireRow>) {
        type Node = (i32, HashMap<String, OwnedVariant>, Vec<OwnedVariant>);
        let reply = self.menu_call("GetLayout", &(0i32, -1i32, Vec::<String>::new()));
        let (revision, (root, _, children)): (u32, Node) = reply.body().deserialize().expect("GetLayout");
        assert_eq!(root, 0);
        let row = |child: OwnedVariant| {
            let structure: Structure<'_> = Value::from(child).try_into().expect("structure");
            let (id, props, _): Node = structure.try_into().expect("node");
            let of = |key: &str| props.get(key).map(|v| v.try_clone().expect("clone"));
            let separator = of("type").map(|v| String::try_from(v).expect("str"));
            assert_eq!(separator.is_some(), of("label").is_none(), "{id}");
            (
                id,
                of("label").map(|v| String::try_from(v).expect("str")),
                of("enabled").map(|v| bool::try_from(v).expect("bool")),
            )
        };
        (revision, children.into_iter().map(row).collect())
    }

    /// The names of the item's signals from now on.
    fn signals(&self) -> impl Iterator<Item = String> + use<> {
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(self.name.to_owned())
            .build()
            .expect("rule");
        let stream = zbus::MessageStream::for_match_rule(rule, self.client, NonZeroUsize::new(16));
        let mut stream = zbus::block_on(stream).expect("signals");
        std::iter::from_fn(move || zbus::block_on(stream.next()))
            .flatten()
            .filter_map(|message| Some(message.header().member()?.to_string()))
            .filter(|member| member != "NameOwnerChanged")
    }
}

/// AC-TRAY-04 (platform side), AC-CORE-44: a session bus without a StatusNotifierWatcher has no tray host;
/// nothing is registered. AC-TRAY-31: one that comes after the app, as a panel at login can, gets the item.
#[test]
fn an_sni_host_that_comes_later_gets_the_item() {
    let bus = match Bus::start() {
        Ok(bus) => bus,
        Err(why) => return zookeepr_testkit::skip_without("dbus", &why),
    };
    let (sink, events) = sink();
    let (tray, host) = linux::start(Some(&bus.address), DevMark(false), sink).expect("bus");
    assert_eq!(host, TrayHost::Absent);
    let client = bus.connect();
    assert!(!has_owner(&client, &format!("{ITEM}-{}-1", std::process::id())));
    assert!(events.lock().unwrap_or_else(PoisonError::into_inner).is_empty());

    let (_watcher, items) = watcher(&bus);
    wait_for("the host", || {
        events.lock().unwrap_or_else(PoisonError::into_inner).as_slice() == [TrayEvent::Host(TrayHost::Present)]
    });
    assert_eq!(
        *items.lock().unwrap_or_else(PoisonError::into_inner),
        [tray.name().to_owned()]
    );
}

/// AC-TRAY-02, AC-TRAY-05, AC-TRAY-29, AC-TRAY-31 on the wire: the item registers with the watcher, serves the 16 px
/// Huddle pixmap and the menu model's rows; clicks and activation become tray events; a new view is announced by the
/// signals of what changed in it. When the watcher goes, the host is gone; a new watcher gets the item registered again.
#[test]
fn sni_item_registers_serves_the_menu_and_follows_the_host() {
    let bus = match Bus::start() {
        Ok(bus) => bus,
        Err(why) => return zookeepr_testkit::skip_without("dbus", &why),
    };
    let (watcher_conn, items) = watcher(&bus);
    let (sink, events) = sink();
    let (tray, host) = linux::start(Some(&bus.address), DevMark(false), sink).expect("bus");
    assert_eq!(host, TrayHost::Present);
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
    let pixmaps: Pixmaps = get(&client, &name, "/StatusNotifierItem", ITEM, "IconPixmap")
        .try_into()
        .expect("pixmap");
    assert_eq!(pixmaps, [(16, 16, icon(false))]);
    let menu: OwnedObjectPath = get(&client, &name, "/StatusNotifierItem", ITEM, "Menu")
        .try_into()
        .expect("menu path");
    assert_eq!(menu.as_str(), "/MenuBar");

    // The menu model.
    let host = Host {
        client: &client,
        name: &name,
    };
    let (revision, rows) = host.layout();
    let plain = Menu::default();
    assert_eq!(rows, wire(plain.view()));

    // Every row's click arrives by its id; what it does is the menu model's.
    let ids: Vec<i32> = plain.view().rows.iter().map(|row| row.id).collect();
    for &id in &ids {
        host.menu_call("Event", &(id, "clicked", Value::from(0i32), 0u32));
        host.menu_call("Event", &(id, "hovered", Value::from(0i32), 0u32));
    }
    let clicked: Vec<TrayEvent> = ids.into_iter().map(TrayEvent::Menu).collect();
    assert_eq!(
        std::mem::take(&mut *events.lock().unwrap_or_else(PoisonError::into_inner)),
        clicked
    );

    // News: each part is announced when it changed and read again; nothing new is not announced.
    let signals = host.signals();
    let row = |id, kind, text: &str| Row {
        id,
        kind,
        text: text.into(),
    };
    let news = View {
        rows: vec![
            row(100, Kind::Item, "Claude Code · snake_case › main"),
            row(2, Kind::Note, "3 working"),
            row(4, Kind::Separator, ""),
            row(5, Kind::Default, "Open zookeepr"),
        ],
        counts: "1 blocked · 3 working".into(),
        attention: true,
    };
    tray.show(plain.view());
    tray.show(&news);
    tray.show(&news);
    let rows_only = View {
        rows: news.rows[1..].to_vec(),
        ..news.clone()
    };
    tray.show(&rows_only);
    let told: Vec<String> = signals.take(4).collect();
    assert_eq!(told, ["LayoutUpdated", "NewIcon", "NewToolTip", "LayoutUpdated"]);
    let (later, rows) = host.layout();
    assert_eq!(later, revision + 2);
    assert_eq!(rows, wire(&rows_only));
    tray.show(&news);
    let (_, rows) = host.layout();
    assert_eq!(rows, wire(&news));
    assert_eq!(
        rows[0],
        (100, Some("Claude Code · snake__case › main".to_owned()), Some(true)),
        "an underscore stands for itself"
    );
    let pixmaps: Pixmaps = get(&client, &name, "/StatusNotifierItem", ITEM, "IconPixmap")
        .try_into()
        .expect("pixmap");
    assert_eq!(pixmaps, [(16, 16, icon(true))]);
    let tooltip = get(&client, &name, "/StatusNotifierItem", ITEM, "ToolTip");
    let (_, _, tooltip, _): ToolTip = tooltip.try_into().expect("tooltip");
    assert_eq!(tooltip, "zookeepr · 1 blocked · 3 working");
    // A host may ask for a row that is gone: it gets the others.
    let props: Vec<(i32, HashMap<String, OwnedVariant>)> = host
        .menu_call("GetGroupProperties", &(vec![2i32, 77], Vec::<String>::new()))
        .body()
        .deserialize()
        .expect("properties");
    assert_eq!(props.iter().map(|(id, _)| *id).collect::<Vec<_>>(), [2]);

    // Activation.
    zbus::block_on(client.call_method(
        Some(name.as_str()),
        "/StatusNotifierItem",
        Some(ITEM),
        "Activate",
        &(0i32, 0i32),
    ))
    .expect("Activate");
    assert_eq!(
        *events.lock().unwrap_or_else(PoisonError::into_inner),
        [TrayEvent::Command(TrayCommand::Open)]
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
    assert!(!has_owner(&client, &name));
}
