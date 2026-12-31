//! StatusNotifierItem over D-Bus (M1.U23, D12): `org.kde.StatusNotifierItem` at `/StatusNotifierItem` with a
//! `com.canonical.dbusmenu` menu at `/MenuBar`, registered with `org.kde.StatusNotifierWatcher`.
//!
//! IO shell: the menu, icon and lifecycle decisions are `vm/tray.rs`. zbus works inside `zbus::block_on`, and on a helper
//! thread of its own while nobody is in there (no tokio, no runtime of ours); method calls arrive there and go to the
//! [`Sink`]. A new
//! [`View`] is announced by the signal of what changed (`LayoutUpdated`, `NewIcon`, `NewToolTip`), and the host reads
//! it again when it needs it.

use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures_lite::StreamExt as _;
use zbus::message::Type as MessageType;
use zbus::object_server::SignalEmitter;
use zbus::{Connection, MatchRule, MessageStream, connection, fdo, interface};
use zbus::{OwnedObjectPath, OwnedVariant, Structure, Variant as Value};

use super::{Icon, Sink, TrayEvent};
use crate::vm::close::{TrayCommand, TrayHost};
use crate::vm::dev_mark::DevMark;
use crate::vm::tray::TITLE;
use crate::vm::tray::icon::{ICON_SIZE, Raster, Variant, raster};
use crate::vm::tray::menu::{Kind, Menu as Content, Row, View, literal};

/// How long a tray that hangs holds up the start of the app, or a thread that follows it.
pub(super) const ANSWER: Duration = Duration::from_secs(2);
const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const ITEM_PATH: &str = "/StatusNotifierItem";
const MENU_PATH: &str = "/MenuBar";
const HOST_PROPERTY: &str = "IsStatusNotifierHostRegistered";

/// `a(iiay)`: one ARGB32 pixmap per size.
type Pixmaps = Vec<(i32, i32, Vec<u8>)>;

/// What the host reads.
struct Shown {
    view: View,
    /// The menu's version, which the host compares.
    revision: u32,
}

/// [`Shown`], written by the app and read on the bus connection's thread.
#[derive(Clone)]
struct Shared(Arc<Mutex<Shown>>);

impl Shared {
    fn get(&self) -> MutexGuard<'_, Shown> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

struct Item {
    /// Without and with the dot of an agent that needs the user.
    icons: [Raster; 2],
    title: &'static str,
    shown: Shared,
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
        let icon = &self.icons[usize::from(self.shown.get().view.attention)];
        let side = i32::try_from(icon.side).unwrap_or_default();
        // SNI hosts draw on the panel, which GNOME, KDE and most bars keep dark.
        vec![(side, side, icon.argb(Variant::White))]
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
        let title = self.shown.get().view.tooltip(self.title);
        (String::new(), Vec::new(), title, String::new())
    }

    #[zbus(property)]
    fn item_is_menu(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn menu(&self) -> OwnedObjectPath {
        OwnedObjectPath::try_from(MENU_PATH).unwrap_or_default()
    }

    #[zbus(signal)]
    async fn new_icon(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn new_tool_tip(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

struct Menu {
    shown: Shared,
    sink: Sink,
}

/// `(ia{sv}av)` of one menu node.
type Node = (i32, HashMap<String, OwnedVariant>, Vec<OwnedVariant>);

fn owned(value: Value<'_>) -> fdo::Result<OwnedVariant> {
    value.try_to_owned().map_err(|e| fdo::Error::Failed(e.to_string()))
}

type Properties = HashMap<String, OwnedVariant>;

/// The properties of the menu itself (node 0).
fn root_properties() -> fdo::Result<Properties> {
    Ok(HashMap::from([(
        "children-display".to_owned(),
        owned(Value::from("submenu"))?,
    )]))
}

fn row_properties(row: &Row) -> fdo::Result<Properties> {
    if row.kind == Kind::Separator {
        return Ok(HashMap::from([("type".to_owned(), owned(Value::from("separator"))?)]));
    }
    Ok(HashMap::from([
        // A single `_` underlines the next letter.
        (
            "label".to_owned(),
            owned(Value::from(literal(&row.text, '_').as_ref()))?,
        ),
        ("enabled".to_owned(), owned(Value::from(row.kind != Kind::Note))?),
        ("visible".to_owned(), owned(Value::from(true))?),
    ]))
}

/// The properties of node `id` of `view`; `None` for one that is not (or no longer) in it.
fn properties(view: &View, id: i32) -> Option<fdo::Result<Properties>> {
    if id == 0 {
        return Some(root_properties());
    }
    view.rows.iter().find(|row| row.id == id).map(row_properties)
}

fn no_item(id: i32) -> fdo::Error {
    fdo::Error::InvalidArgs(format!("no menu item {id}"))
}

fn layout(view: &View) -> fdo::Result<Node> {
    let mut children = Vec::with_capacity(view.rows.len());
    for row in &view.rows {
        let child: Node = (row.id, row_properties(row)?, Vec::new());
        children.push(owned(Value::Structure(Structure::from(child)))?);
    }
    Ok((0, root_properties()?, children))
}

#[interface(name = "com.canonical.dbusmenu")]
impl Menu {
    fn get_layout(&self, parent_id: i32, _depth: i32, _names: Vec<String>) -> fdo::Result<(u32, Node)> {
        let shown = self.shown.get();
        let node = if parent_id == 0 {
            layout(&shown.view)?
        } else {
            let row = properties(&shown.view, parent_id).ok_or_else(|| no_item(parent_id))??;
            (parent_id, row, Vec::new())
        };
        Ok((shown.revision, node))
    }

    fn get_group_properties(&self, ids: Vec<i32>, _names: Vec<String>) -> fdo::Result<Vec<(i32, Properties)>> {
        let view = &self.shown.get().view;
        let ids = if ids.is_empty() {
            view.rows.iter().map(|row| row.id).collect()
        } else {
            ids
        };
        // A host may still ask for a row that is gone.
        ids.into_iter()
            .filter_map(|id| Some(properties(view, id)?.map(|row| (id, row))))
            .collect()
    }

    fn get_property(&self, id: i32, name: &str) -> fdo::Result<OwnedVariant> {
        let props = properties(&self.shown.get().view, id).ok_or_else(|| no_item(id))??;
        props
            .get(name)
            .map(OwnedVariant::try_clone)
            .transpose()
            .map_err(|e| fdo::Error::Failed(e.to_string()))?
            .ok_or_else(|| fdo::Error::InvalidArgs(format!("no property {name}")))
    }

    fn event(&self, id: i32, event_id: &str, _data: Value<'_>, _timestamp: u32) {
        if event_id == "clicked" {
            (self.sink)(TrayEvent::Menu(id));
        }
    }

    fn event_group(&self, events: Vec<(i32, String, OwnedVariant, u32)>) -> Vec<i32> {
        for (id, event_id, _, _) in &events {
            if event_id == "clicked" {
                (self.sink)(TrayEvent::Menu(*id));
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

    #[zbus(signal)]
    async fn layout_updated(emitter: &SignalEmitter<'_>, revision: u32, parent: i32) -> zbus::Result<()>;
}

/// A registered StatusNotifierItem. Dropping it releases the item's name, so the host removes the icon.
pub struct Tray {
    conn: Connection,
    name: String,
    shown: Shared,
}

impl Tray {
    /// The item's bus name, `org.kde.StatusNotifierItem-<pid>-1`.
    pub fn name(&self) -> &str {
        &self.name
    }
}

impl Icon for Tray {
    fn show(&self, view: &View) {
        let (rows, counts, attention, revision) = {
            let mut shown = self.shown.get();
            let old = &shown.view;
            let changed = (
                old.rows != view.rows,
                old.counts != view.counts,
                old.attention != view.attention,
            );
            if changed == (false, false, false) {
                return;
            }
            shown.revision += u32::from(changed.0);
            shown.view = view.clone();
            (changed.0, changed.1, changed.2, shown.revision)
        };
        // On a bus that is gone there is no host to tell.
        let _ = self.announce(rows.then_some(revision), counts, attention);
    }
}

impl Tray {
    fn announce(&self, menu: Option<u32>, tooltip: bool, icon: bool) -> zbus::Result<()> {
        let item = SignalEmitter::new(&self.conn, ITEM_PATH)?;
        zbus::block_on(async {
            if let Some(revision) = menu {
                let menu = SignalEmitter::new(&self.conn, MENU_PATH)?;
                Menu::layout_updated(&menu, revision, 0).await?;
            }
            if icon {
                Item::new_icon(&item).await?;
            }
            if tooltip {
                Item::new_tool_tip(&item).await?;
            }
            Ok(())
        })
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        let _ = zbus::block_on(self.conn.release_name(self.name.as_str()));
    }
}

/// Whether a StatusNotifierWatcher with a registered host is on the bus.
async fn host(conn: &Connection) -> TrayHost {
    let Ok(dbus) = fdo::DBusProxy::new(conn).await else {
        return TrayHost::Absent;
    };
    let Ok(watcher) = zbus::names::BusName::try_from(WATCHER) else {
        return TrayHost::Absent;
    };
    if !dbus.name_has_owner(watcher).await.unwrap_or(false) {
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
        .await
        .and_then(|reply| reply.body().deserialize::<OwnedVariant>())
        .is_ok_and(|value| bool::try_from(value).unwrap_or(false));
    if registered {
        TrayHost::Present
    } else {
        TrayHost::Absent
    }
}

async fn register(conn: &Connection, name: &str) -> zbus::Result<()> {
    conn.request_name(name).await?;
    conn.call_method(
        Some(WATCHER),
        WATCHER_PATH,
        Some(WATCHER),
        "RegisterStatusNotifierItem",
        &(name,),
    )
    .await
    .map(|_| ())
}

/// Connects to the session bus (`address`, else `DBUS_SESSION_BUS_ADDRESS`) and registers the item with the 16 px icon
/// and title of `mark` with the tray host, now or once there is one: at login the app can be there before the panel. The
/// host's comings and goings arrive as [`TrayEvent::Host`]; the second value is whether there is one now.
pub fn start(address: Option<&str>, mark: DevMark, sink: Sink) -> Result<(Tray, TrayHost), String> {
    let icons = [raster(mark, false, ICON_SIZE)?, raster(mark, true, ICON_SIZE)?];
    let builder = match address {
        Some(address) => connection::Builder::address(address),
        None => connection::Builder::session(),
    };
    let shown = Shared(Arc::new(Mutex::new(Shown {
        view: Content::default().view().clone(),
        revision: 1,
    })));
    let name = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
    let item = Item {
        icons,
        title: mark.tray_title(),
        shown: shown.clone(),
        sink: sink.clone(),
    };
    let menu = Menu {
        shown: shown.clone(),
        sink: sink.clone(),
    };
    let (conn, host) = zbus::block_on(async {
        let conn = builder
            .method_timeout(ANSWER)
            .serve_at(ITEM_PATH, item)
            .serve_at(MENU_PATH, menu)
            .build()
            .await
            .map_err(|e| format!("session bus: {e}"))?;
        let host = watch_host(&conn, name.clone(), sink)
            .await
            .map_err(|e| format!("{WATCHER}: {e}"))?;
        Ok::<_, String>((conn, host))
    })?;
    Ok((Tray { conn, name, shown }, host))
}

/// Registers with the host that is there, and follows the watcher's owner and host registrations on two parked threads.
async fn watch_host(conn: &Connection, name: String, sink: Sink) -> zbus::Result<TrayHost> {
    let owner = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .sender("org.freedesktop.DBus")
        .member("NameOwnerChanged")
        .arg(0, WATCHER)
        .build()?;
    let hosts = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .interface(WATCHER)
        .member("StatusNotifierHostRegistered")
        .build()?;
    let mut owners = MessageStream::for_match_rule(owner, conn, NonZeroUsize::new(8)).await?;
    let mut hosts = MessageStream::for_match_rule(hosts, conn, NonZeroUsize::new(8)).await?;
    let conn = conn.clone();
    // Asked while the streams listen already: one that comes meanwhile is in them.
    let now = host(&conn).await;
    if now == TrayHost::Present {
        register(&conn, &name).await?;
    }
    let last = Mutex::new(now);
    let report = Arc::new(move |host: TrayHost| {
        let mut last = last.lock().unwrap_or_else(PoisonError::into_inner);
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
            zbus::block_on(async {
                while let Some(message) = owners.next().await {
                    let Ok(message) = message else { continue };
                    let gained = message
                        .body()
                        .deserialize::<(String, String, String)>()
                        .is_ok_and(|(_, _, new_owner)| !new_owner.is_empty());
                    if gained && host(&owner_conn).await == TrayHost::Present {
                        let _ = register(&owner_conn, &owner_name).await;
                        on_owner(TrayHost::Present);
                    } else if !gained {
                        on_owner(TrayHost::Absent);
                    }
                }
            });
        })
        .map_err(|e| zbus::Error::Failure(e.to_string()))?;
    std::thread::Builder::new()
        .name("tray-host-registered".into())
        .spawn(move || {
            zbus::block_on(async {
                while let Some(message) = hosts.next().await {
                    if message.is_ok() {
                        let _ = register(&conn, &name).await;
                        report(TrayHost::Present);
                    }
                }
            });
        })
        .map_err(|e| zbus::Error::Failure(e.to_string()))?;
    Ok(now)
}
