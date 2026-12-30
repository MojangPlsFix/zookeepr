//! Linux notifications (M3.U9, D30): `org.freedesktop.Notifications.Notify` on the session bus with app name
//! `zookeepr`, the Huddle image as `app_icon` and a `default` action; the server's `ActionInvoked(id, "default")`
//! (a click on the notification) reports the toast.
//!
//! One that is taken back is closed with `CloseNotification`, which also takes it out of the desktop's list.
//!
//! IO shell over `zbus::block_on` (no runtime of ours): one parked thread sends, one follows `ActionInvoked`. The
//! payload is `vm/attention.rs`, the body encoding and the click table `vm::toast`.

use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use futures_lite::StreamExt as _;
use zbus::message::Type as MessageType;
use zbus::{Connection, MatchRule, MessageStream, Variant, connection};

use super::{Clicks, Handle, Task};
use crate::vm::attention::{APP_NAME, Order, Route, Toast};
use crate::vm::toast::{BODY_MARKUP, DEFAULT_ACTION, FDO_PATH as PATH, Sent, fdo_body};

const SERVER: &str = "org.freedesktop.Notifications";
/// How long a server that hangs holds up those after it. One that is only slow is shown the notification for all that.
const ANSWER: Duration = Duration::from_secs(5);
/// The default action's label, for servers that show it as a button.
const OPEN: &str = "Open";

/// Connects to the session bus (`address`, else `DBUS_SESSION_BUS_ADDRESS`); `icon` is the Huddle image's `file://`
/// URI. A click on toast `id` calls `clicks(id)` on the signal thread.
pub fn start(address: Option<&str>, icon: String, clicks: Clicks) -> Result<Handle, String> {
    let builder = match address {
        Some(address) => connection::Builder::address(address),
        None => connection::Builder::session(),
    };
    let conn = zbus::block_on(builder.method_timeout(ANSWER).build()).map_err(|e| format!("session bus: {e}"))?;
    let rule = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .path(PATH)
        .interface(SERVER)
        .member("ActionInvoked")
        .build()
        .map_err(|e| format!("{SERVER}: {e}"))?;
    // Subscribed before the first `Notify`, so no click can come before its match rule.
    let mut actions = zbus::block_on(MessageStream::for_match_rule(rule, &conn, NonZeroUsize::new(16)))
        .map_err(|e| format!("{SERVER}: {e}"))?;
    // The notifications the server accepted. The sending thread holds the lock from before each `Notify` until
    // its id is recorded, so a click the server signals ahead of its reply waits for the id instead of missing it.
    let sent: Arc<Mutex<Sent>> = Arc::default();
    let (orders, queue) = mpsc::channel::<Task>();
    let recorded = sent.clone();
    std::thread::Builder::new()
        .name("notify-send".into())
        .spawn(move || {
            // Whether the server renders body markup: asked once, until it answers.
            let mut markup: Option<bool> = None;
            for (order, done) in queue {
                let toast = match order {
                    Order::Show(toast) => *toast,
                    Order::Withdraw(ids) => {
                        close(&conn, &recorded, ids);
                        continue;
                    }
                    Order::WithdrawAll => {
                        let all = recorded.lock().unwrap_or_else(PoisonError::into_inner).toasts();
                        close(&conn, &recorded, all);
                        // Nobody may wait any more.
                        let _ = done.map(|done| done.send(()));
                        continue;
                    }
                };
                if markup.is_none() {
                    markup = body_markup(&conn)
                        .inspect_err(|e| tracing::warn!("{SERVER} GetCapabilities: {e}"))
                        .ok();
                }
                let mut sent = recorded.lock().unwrap_or_else(PoisonError::into_inner);
                // Unknown capabilities escape: literal text on a plain server, never markup from agent text.
                match notify(&conn, &icon, &toast, markup.unwrap_or(true)) {
                    Ok((owner, server_id)) => sent.record(&owner, server_id, toast.id),
                    Err(e) => tracing::warn!("notification {}: {e}", toast.id),
                }
            }
        })
        .map_err(|e| format!("notification thread: {e}"))?;
    std::thread::Builder::new()
        .name("notify-actions".into())
        .spawn(move || {
            while let Some(message) = zbus::block_on(actions.next()) {
                let Ok(message) = message else { continue };
                let Ok((server_id, action)) = message.body().deserialize::<(u32, String)>() else {
                    continue;
                };
                let header = message.header();
                let toast = sent.lock().unwrap_or_else(PoisonError::into_inner).click(
                    header.sender().map(|s| s.as_str()),
                    header.path().map(|p| p.as_str()),
                    server_id,
                    &action,
                );
                if let Some(toast) = toast {
                    clicks(toast);
                }
            }
        })
        .map_err(|e| format!("notification thread: {e}"))?;
    Ok(Handle {
        orders,
        route: Route::FdoAppIcon,
    })
}

/// Closes the notifications of `toasts` at the server that shows them. One the user closed is no longer known there, and a
/// server that was restarted has none of them: both answer with an error that changes nothing.
fn close(conn: &Connection, sent: &Mutex<Sent>, toasts: Vec<u64>) {
    for toast in toasts {
        let shown = sent.lock().unwrap_or_else(PoisonError::into_inner).take(toast);
        let Some((owner, id)) = shown else { continue };
        let id = (id,);
        let closed = conn.call_method(Some(owner.as_str()), PATH, Some(SERVER), "CloseNotification", &id);
        if let Err(e) = zbus::block_on(closed) {
            tracing::debug!("notification {toast} is gone already: {e}");
        }
    }
}

/// Whether the server lists [`BODY_MARKUP`] among its capabilities.
fn body_markup(conn: &Connection) -> zbus::Result<bool> {
    let reply = zbus::block_on(conn.call_method(Some(SERVER), PATH, Some(SERVER), "GetCapabilities", &()))?;
    Ok(reply
        .body()
        .deserialize::<Vec<String>>()?
        .iter()
        .any(|c| c == BODY_MARKUP))
}

/// One `Notify` call; returns the replying server's bus name and its id for the notification.
fn notify(conn: &Connection, icon: &str, toast: &Toast, markup: bool) -> zbus::Result<(String, u32)> {
    let mut hints: HashMap<&str, Variant<'_>> = HashMap::new();
    if toast.silent {
        hints.insert("suppress-sound", true.into());
    }
    let reply = zbus::block_on(conn.call_method(
        Some(SERVER),
        PATH,
        Some(SERVER),
        "Notify",
        &(
            APP_NAME,
            0u32,
            icon,
            toast.title.as_str(),
            fdo_body(toast, markup),
            vec![DEFAULT_ACTION, OPEN],
            hints,
            -1i32,
        ),
    ))?;
    let owner = reply
        .header()
        .sender()
        .map(|s| s.to_string())
        .ok_or_else(|| zbus::Error::Failure("the reply names no sender".into()))?;
    Ok((owner, reply.body().deserialize::<u32>()?))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use zookeepr_testkit::bus::FakeSessionBus;
    use zookeepr_testkit::skip_without;
    use zookeepr_testkit::{PATIENCE, wait_for};

    use super::*;
    use crate::vm::attention::Kind;

    /// AC-NOTIF-17 at the platform seam: one `Notify` with app name `zookeepr`, the Huddle `app_icon`, the title,
    /// the body with its attribution line and a `default` action; the server's `ActionInvoked(id, "default")`
    /// reports that toast, any other action or id nothing.
    #[test]
    fn notify_and_action_invoked() {
        let bus = match FakeSessionBus::start() {
            Ok(bus) => bus,
            Err(why) => return skip_without("dbus", &why),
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
            title: "ui-mockups waits for you".into(),
            body: "Allow edit to docs/PLAN.md?".into(),
            attribution: Some("Claude Code · zookeepr · Linux".into()),
            silent: false,
            ..crate::vm::notices::tests::toast(7)
        };
        notifier.carry_out(Order::Show(Box::new(toast)));
        let call = wait_for("one Notify call", PATIENCE, || bus.notify_calls().into_iter().next());
        assert_eq!(call.app_name, "zookeepr");
        assert_eq!(call.app_icon, icon);
        assert_eq!(call.summary, "ui-mockups waits for you");
        assert_eq!(call.body, "Allow edit to docs/PLAN.md?\nClaude Code · zookeepr · Linux");
        assert_eq!(call.actions, ["default", "Open"]);
        assert!(!call.suppress_sound, "the desktop's own sound");
        // The fake server numbers notifications from 1. Other actions, other ids, another peer sending the signal
        // and another object path report nothing.
        bus.invoke_action(1, "close");
        bus.invoke_action(2, DEFAULT_ACTION);
        bus.invoke_action_from_peer(1, DEFAULT_ACTION);
        bus.invoke_action_at("/org/freedesktop/Other", 1, DEFAULT_ACTION);
        bus.invoke_action(1, DEFAULT_ACTION);
        assert_eq!(clicks_rx.recv_timeout(PATIENCE), Ok(7));
        assert!(
            clicks_rx.recv_timeout(Duration::from_millis(100)).is_err(),
            "one click only"
        );
    }

    fn show(id: u64, body: &str, attribution: &str) -> Order {
        Order::Show(Box::new(Toast {
            id,
            kind: Kind::Blocked,
            env: "native".into(),
            terminal: Some("t_1".into()),
            title: "title".into(),
            body: body.into(),
            attribution: Some(attribution.into()),
            ..crate::vm::notices::tests::toast(id)
        }))
    }

    fn clicks_channel() -> (Clicks, mpsc::Receiver<u64>) {
        let (clicked, rx) = mpsc::channel();
        let clicks: Clicks = Arc::new(move |id| {
            let _ = clicked.send(id);
        });
        (clicks, rx)
    }

    /// A server that lists `body-markup` renders agent text as markup: `& < >` of the body and the attribution are
    /// escaped, and capabilities are asked once. A server without it gets the text as is.
    #[test]
    fn body_markup_servers_get_escaped_bodies() {
        let bus = match FakeSessionBus::start() {
            Ok(bus) => bus,
            Err(why) => return skip_without("dbus", &why),
        };
        bus.set_capabilities(&["actions", "body", "body-markup"]);
        let (clicks, _rx) = clicks_channel();
        let notifier = start(Some(bus.address()), "file:///i.png".into(), clicks).expect("start");
        notifier.carry_out(show(1, "<a href=\"x\">a & b</a>", "Codex <zookeepr>"));
        notifier.carry_out(show(2, "second & last", "Linux"));
        let calls = wait_for("two Notify calls", PATIENCE, || {
            Some(bus.notify_calls()).filter(|c| c.len() == 2)
        });
        assert_eq!(
            calls[0].body,
            "&lt;a href=\"x\"&gt;a &amp; b&lt;/a&gt;\nCodex &lt;zookeepr&gt;"
        );
        assert_eq!(calls[1].body, "second &amp; last\nLinux");
        assert!(calls[1].suppress_sound, "zookeepr plays its own");
        assert_eq!(bus.capability_calls(), 1, "GetCapabilities once");

        let plain = FakeSessionBus::start().expect("a second bus");
        let (clicks, _rx) = clicks_channel();
        let notifier = start(Some(plain.address()), "file:///i.png".into(), clicks).expect("start");
        notifier.carry_out(show(1, "a < b & c", "Linux"));
        let call = wait_for("a Notify call", PATIENCE, || plain.notify_calls().into_iter().next());
        assert_eq!(call.body, "a < b & c\nLinux");
        assert_eq!(plain.capability_calls(), 1);
    }

    /// AC-NOTIF-22 at the platform seam: a toast that is taken back closes its own notification, one that was never shown
    /// none, and the last order closes the rest before it returns.
    #[test]
    fn withdrawn_toasts_close_their_notifications() {
        let bus = match FakeSessionBus::start() {
            Ok(bus) => bus,
            Err(why) => return skip_without("dbus", &why),
        };
        let (clicks, _rx) = clicks_channel();
        let notifier = start(Some(bus.address()), "file:///i.png".into(), clicks).expect("start");
        // The fake server numbers notifications from 1, so toast 21 is notification 1.
        for id in 21..=24 {
            notifier.carry_out(show(id, "body", "Linux"));
        }
        notifier.carry_out(Order::Withdraw(vec![22, 99]));
        let closed = wait_for("one closed", PATIENCE, || Some(bus.closed()).filter(|c| !c.is_empty()));
        assert_eq!(closed, [2]);
        notifier.carry_out(Order::WithdrawAll);
        assert_eq!(bus.closed(), [2, 1, 3, 4]);
    }

    /// A click the server signals before its `Notify` reply is not lost: the id is not known yet, and the click
    /// still reports the toast.
    #[test]
    fn a_click_before_the_notify_reply_is_kept() {
        let bus = match FakeSessionBus::start() {
            Ok(bus) => bus,
            Err(why) => return skip_without("dbus", &why),
        };
        bus.click_before_reply();
        let (clicks, clicks_rx) = clicks_channel();
        let notifier = start(Some(bus.address()), "file:///i.png".into(), clicks).expect("start");
        notifier.carry_out(show(9, "body", "Linux"));
        assert_eq!(clicks_rx.recv_timeout(PATIENCE), Ok(9));
    }
}
