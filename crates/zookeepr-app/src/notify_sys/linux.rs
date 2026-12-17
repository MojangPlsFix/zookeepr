//! Linux notifications (M3.U9, D30): `org.freedesktop.Notifications.Notify` on the session bus with app name
//! `zookeepr`, the Huddle image as `app_icon` and a `default` action; the server's `ActionInvoked(id, "default")`
//! (a click on the notification) reports the toast.
//!
//! IO shell over blocking `zbus` (no runtime of ours): one parked thread sends, one follows `ActionInvoked`. The
//! payload is `vm/attention.rs`, the body encoding `vm::toast::fdo_body`.

use std::collections::{HashMap, VecDeque};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};

use zbus::MatchRule;
use zbus::blocking::{Connection, MessageIterator, connection};
use zbus::message::Type as MessageType;
use zbus::zvariant::Value;

use super::Clicks;
use crate::vm::attention::{APP_NAME, KEPT, Route, Toast};
use crate::vm::toast::fdo_body;

const SERVER: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
/// The action key a click on the notification body invokes.
const DEFAULT_ACTION: &str = "default";
/// Its label, for servers that show the default action as a button.
const OPEN: &str = "Open";

/// Shows toasts; the threads park for the life of the app.
pub struct Notifier {
    send: mpsc::Sender<Toast>,
}

impl Notifier {
    pub fn route(&self) -> Route {
        Route::FdoAppIcon
    }

    /// Queues `toast` for the sending thread.
    pub fn show(&self, toast: &Toast) {
        // The sending thread only ends with the connection.
        let _ = self.send.send(toast.clone());
    }
}

/// Connects to the session bus (`address`, else `DBUS_SESSION_BUS_ADDRESS`); `icon` is the Huddle image's `file://`
/// URI. A click on toast `id` calls `clicks(id)` on the signal thread.
pub fn start(address: Option<&str>, icon: String, clicks: Clicks) -> Result<Notifier, String> {
    let conn = match address {
        Some(address) => connection::Builder::address(address),
        None => connection::Builder::session(),
    }
    .and_then(|b| b.build())
    .map_err(|e| format!("session bus: {e}"))?;
    let rule = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .interface(SERVER)
        .and_then(|b| b.member("ActionInvoked"))
        .map(|b| b.build())
        .map_err(|e| format!("{SERVER}: {e}"))?;
    // Subscribed before the first `Notify`, so no click can come before its match rule.
    let actions = MessageIterator::for_match_rule(rule, &conn, Some(16)).map_err(|e| format!("{SERVER}: {e}"))?;
    // The server's notification id → our toast id, for the last [`KEPT`] toasts.
    let ids: Arc<Mutex<VecDeque<(u32, u64)>>> = Arc::default();
    let (send, queue) = mpsc::channel::<Toast>();
    let sent = ids.clone();
    std::thread::Builder::new()
        .name("notify-send".into())
        .spawn(move || {
            for toast in queue {
                match notify(&conn, &icon, &toast) {
                    Ok(server_id) => {
                        let mut ids = sent.lock().unwrap_or_else(PoisonError::into_inner);
                        if ids.len() == KEPT {
                            ids.pop_front();
                        }
                        ids.push_back((server_id, toast.id));
                    }
                    Err(e) => tracing::warn!("notification {}: {e}", toast.id),
                }
            }
        })
        .map_err(|e| format!("notification thread: {e}"))?;
    std::thread::Builder::new()
        .name("notify-actions".into())
        .spawn(move || {
            for message in actions.flatten() {
                let Ok((server_id, action)) = message.body().deserialize::<(u32, String)>() else {
                    continue;
                };
                let toast = ids
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .iter()
                    .find(|(id, _)| *id == server_id)
                    .map(|&(_, toast)| toast);
                if let Some(toast) = toast.filter(|_| action == DEFAULT_ACTION) {
                    clicks(toast);
                }
            }
        })
        .map_err(|e| format!("notification thread: {e}"))?;
    Ok(Notifier { send })
}

/// One `Notify` call; returns the server's id for the notification.
fn notify(conn: &Connection, icon: &str, toast: &Toast) -> zbus::Result<u32> {
    let hints: HashMap<&str, Value<'_>> = HashMap::new();
    let reply = conn.call_method(
        Some(SERVER),
        PATH,
        Some(SERVER),
        "Notify",
        &(
            APP_NAME,
            0u32,
            icon,
            toast.title.as_str(),
            fdo_body(toast),
            vec![DEFAULT_ACTION, OPEN],
            hints,
            -1i32,
        ),
    )?;
    reply.body().deserialize::<u32>()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use zookeepr_testkit::bus::FakeSessionBus;
    use zookeepr_testkit::{PATIENCE, wait_for};

    use super::*;
    use crate::vm::attention::Kind;

    /// AC-NOTIF-17 at the platform seam: one `Notify` with app name `zookeepr`, the Huddle `app_icon`, the title,
    /// the body with its attribution line and a `default` action; the server's `ActionInvoked(id, "default")`
    /// reports that toast, any other action or id nothing.
    #[test]
    fn notify_and_action_invoked() {
        let Some(bus) = FakeSessionBus::start() else {
            eprintln!("skipped: no dbus-daemon");
            return;
        };
        let (clicked, clicks_rx) = mpsc::channel();
        let clicks: Clicks = Arc::new(move |id| {
            let _ = clicked.send(id);
        });
        let icon = "file:///tmp/zk/zookeepr-toast.png".to_owned();
        let notifier = start(Some(bus.address()), icon.clone(), clicks).expect("start");
        assert_eq!(notifier.route(), Route::FdoAppIcon);
        let toast = Toast {
            id: 7,
            kind: Kind::Blocked,
            env: "native".into(),
            terminal: Some("t_1".into()),
            title: "ui-mockups needs input".into(),
            body: "Allow edit to docs/PLAN.md?".into(),
            attribution: Some("Claude Code · zookeepr · Linux".into()),
            route: Route::FdoAppIcon,
        };
        notifier.show(&toast);
        let call = wait_for("one Notify call", PATIENCE, || bus.notify_calls().into_iter().next());
        assert_eq!(call.app_name, "zookeepr");
        assert_eq!(call.app_icon, icon);
        assert_eq!(call.summary, "ui-mockups needs input");
        assert_eq!(call.body, "Allow edit to docs/PLAN.md?\nClaude Code · zookeepr · Linux");
        assert_eq!(call.actions, ["default", "Open"]);
        // The fake server numbers notifications from 1.
        bus.invoke_action(1, "close");
        bus.invoke_action(2, DEFAULT_ACTION);
        bus.invoke_action(1, DEFAULT_ACTION);
        assert_eq!(clicks_rx.recv_timeout(PATIENCE), Ok(7));
        assert!(
            clicks_rx.recv_timeout(Duration::from_millis(100)).is_err(),
            "one click only"
        );
    }
}
