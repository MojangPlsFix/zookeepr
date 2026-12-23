//! StatusNotifierItem over D-Bus (M1.U23, D12): `org.kde.StatusNotifierItem` at `/StatusNotifierItem` with a
//! `com.canonical.dbusmenu` menu at `/MenuBar`, registered with `org.kde.StatusNotifierWatcher`.
//!
//! IO shell: the menu, icon and lifecycle decisions are `vm/tray.rs`. zbus runs in blocking mode on its own
//! executor thread (no tokio, no second runtime of ours); method calls arrive there and go to the [`Sink`].

use std::collections::HashMap;
use std::sync::Arc;

use zbus::blocking::{Connection, MessageIterator, connection};
use zbus::message::Type as MessageType;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Structure, Value};
use zbus::{MatchRule, fdo, interface};

use super::{Sink, TrayEvent};
use crate::vm::close::{TrayCommand, TrayHost};
use crate::vm::tray::{ICON_SIZE, MENU, MenuItem, TITLE, command_for, menu_id};

const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const ITEM_PATH: &str = "/StatusNotifierItem";
const MENU_PATH: &str = "/MenuBar";
const HOST_PROPERTY: &str = "IsStatusNotifierHostRegistered";

/// `a(iiay)`: one ARGB32 pixmap per size.
type Pixmaps = Vec<(i32, i32, Vec<u8>)>;

struct Item {
    pixmap: Pixmaps,
    title: &'static str,
    sink: Sink,
}

#[interface(name = "org.kde.StatusNotifierItem")]
impl Item {
    fn activate(&self, _x: i32, _y: i32) {
        (self.sink)(TrayEvent::Command(TrayCommand::Open));
    }

    fn secondary_activate(&self, _x: i32, _y: i32) {
        (self.sink)(TrayEvent::Command(TrayCommand::Open));
    }

    /// Hosts show [`Menu`] themselves; nothing to do.
    fn context_menu(&self, _x: i32, _y: i32) {}

    fn scroll(&self, _delta: i32, _orientation: &str) {}

    #[zbus(property)]
    fn category(&self) -> &str {
        "ApplicationStatus"
    }

    #[zbus(property)]
    fn id(&self) -> &str {
        TITLE
    }

    #[zbus(property)]
    fn title(&self) -> &str {
        self.title
    }

    #[zbus(property)]
    fn status(&self) -> &str {
        "Active"
    }

    #[zbus(property)]
    fn window_id(&self) -> i32 {
        0
    }

    #[zbus(property)]
    fn icon_name(&self) -> &str {
        ""
    }

    #[zbus(property)]
    fn icon_pixmap(&self) -> Pixmaps {
        self.pixmap.clone()
    }

    #[zbus(property)]
    fn overlay_icon_name(&self) -> &str {
        ""
    }

    #[zbus(property)]
    fn overlay_icon_pixmap(&self) -> Pixmaps {
        Vec::new()
    }

    #[zbus(property)]
    fn attention_icon_name(&self) -> &str {
        ""
    }

    #[zbus(property)]
    fn attention_icon_pixmap(&self) -> Pixmaps {
        Vec::new()
    }

    #[zbus(property)]
    fn attention_movie_name(&self) -> &str {
        ""
    }

    #[zbus(property)]
    fn tool_tip(&self) -> (String, Pixmaps, String, String) {
        (String::new(), Vec::new(), self.title.to_owned(), String::new())
    }

    #[zbus(property)]
    fn item_is_menu(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn menu(&self) -> OwnedObjectPath {
        OwnedObjectPath::try_from(MENU_PATH).unwrap_or_default()
    }
}

struct Menu {
    sink: Sink,
}

/// `(ia{sv}av)` of one menu node.
type Node = (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);

fn owned(value: Value<'_>) -> fdo::Result<OwnedValue> {
    value.try_to_owned().map_err(|e| fdo::Error::Failed(e.to_string()))
}

/// The properties of the node `id` (0 is the root).
fn properties(id: i32) -> fdo::Result<HashMap<String, OwnedValue>> {
    let mut props = HashMap::new();
    if id == 0 {
        props.insert("children-display".to_owned(), owned(Value::from("submenu"))?);
        return Ok(props);
    }
    let index = usize::try_from(id - 1).map_err(|_| fdo::Error::InvalidArgs(format!("no menu item {id}")))?;
    match MENU.get(index) {
        Some(MenuItem::Command { label, .. }) => {
            props.insert("label".to_owned(), owned(Value::from(*label))?);
            props.insert("enabled".to_owned(), owned(Value::from(true))?);
            props.insert("visible".to_owned(), owned(Value::from(true))?);
        }
        Some(MenuItem::Separator) => {
            props.insert("type".to_owned(), owned(Value::from("separator"))?);
        }
        None => return Err(fdo::Error::InvalidArgs(format!("no menu item {id}"))),
    }
    Ok(props)
}

fn layout() -> fdo::Result<Node> {
    let mut children = Vec::with_capacity(MENU.len());
    for index in 0..MENU.len() {
        let id = menu_id(index);
        let child: Node = (id, properties(id)?, Vec::new());
        children.push(owned(Value::Structure(Structure::from(child)))?);
    }
    Ok((0, properties(0)?, children))
}

#[interface(name = "com.canonical.dbusmenu")]
impl Menu {
    fn get_layout(&self, parent_id: i32, _depth: i32, _names: Vec<String>) -> fdo::Result<(u32, Node)> {
        if parent_id == 0 {
            return Ok((1, layout()?));
        }
        Ok((1, (parent_id, properties(parent_id)?, Vec::new())))
    }

    fn get_group_properties(
        &self,
        ids: Vec<i32>,
        _names: Vec<String>,
    ) -> fdo::Result<Vec<(i32, HashMap<String, OwnedValue>)>> {
        let ids = if ids.is_empty() {
            (0..MENU.len()).map(menu_id).collect()
        } else {
            ids
        };
        ids.into_iter().map(|id| Ok((id, properties(id)?))).collect()
    }

    fn get_property(&self, id: i32, name: &str) -> fdo::Result<OwnedValue> {
        let props = properties(id)?;
        props
            .get(name)
            .map(OwnedValue::try_clone)
            .transpose()
            .map_err(|e| fdo::Error::Failed(e.to_string()))?
            .ok_or_else(|| fdo::Error::InvalidArgs(format!("no property {name}")))
    }

    fn event(&self, id: i32, event_id: &str, _data: Value<'_>, _timestamp: u32) {
        if event_id == "clicked"
            && let Some(command) = command_for(id)
        {
            (self.sink)(TrayEvent::Command(command));
        }
    }

    fn event_group(&self, events: Vec<(i32, String, OwnedValue, u32)>) -> Vec<i32> {
        for (id, event_id, _, _) in &events {
            if event_id == "clicked"
                && let Some(command) = command_for(*id)
            {
                (self.sink)(TrayEvent::Command(command));
            }
        }
        Vec::new()
    }

    fn about_to_show(&self, _id: i32) -> bool {
        false
    }

    fn about_to_show_group(&self, _ids: Vec<i32>) -> (Vec<i32>, Vec<i32>) {
        (Vec::new(), Vec::new())
    }

    #[zbus(property)]
    fn version(&self) -> u32 {
        3
    }

    #[zbus(property)]
    fn text_direction(&self) -> &str {
        "ltr"
    }

    #[zbus(property)]
    fn status(&self) -> &str {
        "normal"
    }

    #[zbus(property)]
    fn icon_theme_path(&self) -> Vec<String> {
        Vec::new()
    }
}

/// A registered StatusNotifierItem. Dropping it releases the item's name, so the host removes the icon.
pub struct Tray {
    conn: Connection,
    name: String,
}

impl Tray {
    /// The item's bus name, `org.kde.StatusNotifierItem-<pid>-1`.
    pub fn name(&self) -> &str {
        &self.name
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        let _ = self.conn.release_name(self.name.as_str());
    }
}

/// Whether a StatusNotifierWatcher with a registered host is on the bus.
fn host(conn: &Connection) -> TrayHost {
    let Ok(dbus) = zbus::blocking::fdo::DBusProxy::new(conn) else {
        return TrayHost::Absent;
    };
    let Ok(watcher) = zbus::names::BusName::try_from(WATCHER) else {
        return TrayHost::Absent;
    };
    if !dbus.name_has_owner(watcher).unwrap_or(false) {
        return TrayHost::Absent;
    }
    let registered = conn
        .call_method(
            Some(WATCHER),
            WATCHER_PATH,
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &(WATCHER, HOST_PROPERTY),
        )
        .and_then(|reply| reply.body().deserialize::<OwnedValue>())
        .is_ok_and(|value| bool::try_from(value).unwrap_or(false));
    if registered {
        TrayHost::Present
    } else {
        TrayHost::Absent
    }
}

fn register(conn: &Connection, name: &str) -> zbus::Result<()> {
    conn.call_method(
        Some(WATCHER),
        WATCHER_PATH,
        Some(WATCHER),
        "RegisterStatusNotifierItem",
        &(name,),
    )
    .map(|_| ())
}

/// Connects to the session bus (`address`, else `DBUS_SESSION_BUS_ADDRESS`) and, when a tray host exists,
/// registers the item with `icon` (16 px ARGB32, `vm::tray::argb`), titled `title`. `Ok(None)`: no host, nothing registered.
/// Afterwards the host's comings and goings arrive as [`TrayEvent::Host`] (the item re-registers with a new
/// watcher).
pub fn start(address: Option<&str>, icon: Vec<u8>, title: &'static str, sink: Sink) -> Result<Option<Tray>, String> {
    let builder = match address {
        Some(address) => connection::Builder::address(address),
        None => connection::Builder::session(),
    }
    .map_err(|e| format!("session bus: {e}"))?;
    let name = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
    let size = i32::try_from(ICON_SIZE).unwrap_or(16);
    let item = Item {
        pixmap: vec![(size, size, icon)],
        title,
        sink: sink.clone(),
    };
    let menu = Menu { sink: sink.clone() };
    let conn = builder
        .serve_at(ITEM_PATH, item)
        .and_then(|b| b.serve_at(MENU_PATH, menu))
        .and_then(|b| b.build())
        .map_err(|e| format!("session bus: {e}"))?;
    if host(&conn) == TrayHost::Absent {
        return Ok(None);
    }
    conn.request_name(name.as_str()).map_err(|e| format!("{name}: {e}"))?;
    register(&conn, &name).map_err(|e| format!("{WATCHER}: {e}"))?;
    watch_host(&conn, name.clone(), sink).map_err(|e| format!("watching {WATCHER}: {e}"))?;
    Ok(Some(Tray { conn, name }))
}

/// Follows the watcher's owner and host registrations on a parked thread.
fn watch_host(conn: &Connection, name: String, sink: Sink) -> zbus::Result<()> {
    let owner = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .sender("org.freedesktop.DBus")?
        .member("NameOwnerChanged")?
        .arg(0, WATCHER)?
        .build();
    let hosts = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .interface(WATCHER)?
        .member("StatusNotifierHostRegistered")?
        .build();
    let owner_iter = MessageIterator::for_match_rule(owner, conn, Some(8))?;
    let hosts_iter = MessageIterator::for_match_rule(hosts, conn, Some(8))?;
    let conn = conn.clone();
    let last = std::sync::Mutex::new(TrayHost::Present);
    let report = Arc::new(move |host: TrayHost| {
        let mut last = last.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if *last != host {
            *last = host;
            sink(TrayEvent::Host(host));
        }
    });
    let on_owner = report.clone();
    let owner_conn = conn.clone();
    let owner_name = name.clone();
    std::thread::Builder::new()
        .name("tray-host".into())
        .spawn(move || {
            for message in owner_iter.flatten() {
                let gained = message
                    .body()
                    .deserialize::<(String, String, String)>()
                    .is_ok_and(|(_, _, new_owner)| !new_owner.is_empty());
                if gained && host(&owner_conn) == TrayHost::Present {
                    let _ = register(&owner_conn, &owner_name);
                    on_owner(TrayHost::Present);
                } else if !gained {
                    on_owner(TrayHost::Absent);
                }
            }
        })
        .map_err(|e| zbus::Error::Failure(e.to_string()))?;
    std::thread::Builder::new()
        .name("tray-host-registered".into())
        .spawn(move || {
            for _ in hosts_iter.flatten() {
                let _ = register(&conn, &name);
                report(TrayHost::Present);
            }
        })
        .map_err(|e| zbus::Error::Failure(e.to_string()))?;
    Ok(())
}
