//! The number on the taskbar's button (AC-TRAY-34), Linux: the signal of Unity's launcher, which KDE's taskbar and
//! Ubuntu's dock show on the icon of `zookeepr.desktop`. GNOME's own dash shows none, and says nothing about it.

use std::cell::OnceCell;
use std::collections::HashMap;
use std::sync::mpsc;

use zbus::{Variant, connection};

const DESKTOP_ENTRY: &str = "application://zookeepr.desktop";

/// What shows a number, on the session bus (`address`, else `DBUS_SESSION_BUS_ADDRESS`): on a thread of its own, which starts with the first agent that waits and keeps the
/// connection, as the number goes with it.
pub fn shower(address: Option<String>) -> impl Fn(u32) {
    let numbers = OnceCell::new();
    move |count| {
        if count == 0 && numbers.get().is_none() {
            return;
        }
        if let Some(numbers) = numbers.get_or_init(|| start(address.clone())) {
            // Without a session bus the thread is gone, and nothing shows a number.
            let _ = mpsc::Sender::send(numbers, count);
        }
    }
}

fn start(address: Option<String>) -> Option<mpsc::Sender<u32>> {
    let (numbers, shown) = mpsc::channel();
    let run = move || {
        if let Err(error) = follow(address.as_deref(), &shown) {
            tracing::warn!(%error, "no number on the taskbar");
        }
    };
    let thread = std::thread::Builder::new().name("taskbar".into()).spawn(run);
    thread.map(|_| numbers).ok()
}

fn follow(address: Option<&str>, numbers: &mpsc::Receiver<u32>) -> zbus::Result<()> {
    let builder = address.map_or_else(connection::Builder::session, connection::Builder::address);
    let bus = zbus::block_on(builder.method_timeout(super::linux::ANSWER).build())?;
    while let Ok(count) = numbers.recv() {
        let shown: HashMap<&str, Variant<'_>> = HashMap::from([
            ("count", i64::from(count).into()),
            ("count-visible", (count > 0).into()),
        ]);
        zbus::block_on(bus.emit_signal(
            None::<&str>,
            "/com/canonical/unity/launcherentry/zookeepr",
            "com.canonical.Unity.LauncherEntry",
            "Update",
            &(DESKTOP_ENTRY, shown),
        ))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;

    use futures_lite::StreamExt as _;
    use zbus::{MatchRule, MessageStream, OwnedVariant, message::Type};
    use zookeepr_testkit::bus::FakeSessionBus;
    use zookeepr_testkit::skip_without;

    use super::*;

    /// AC-TRAY-34: nothing before the first agent waits; then each number, and none again.
    #[test]
    fn the_dock_hears_each_number() {
        let bus = match FakeSessionBus::start() {
            Ok(bus) => bus,
            Err(why) => return skip_without("dbus", &why),
        };
        let dock = zbus::block_on(connection::Builder::address(bus.address()).build()).expect("the dock");
        let rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .interface("com.canonical.Unity.LauncherEntry")
            .member("Update")
            .build();
        let rule = rule.expect("a rule");
        let heard = zbus::block_on(MessageStream::for_match_rule(rule, &dock, NonZeroUsize::new(16)));
        let mut heard = heard.expect("a stream");
        let show = shower(Some(bus.address().to_owned()));
        for count in [0, 2, 1, 0] {
            show(count);
        }
        for (count, visible) in [(2, true), (1, true), (0, false)] {
            let message = zbus::block_on(heard.next()).expect("a signal").expect("a message");
            let body = message.body();
            let (app, shown): (String, HashMap<String, OwnedVariant>) = body.deserialize().expect("its form");
            assert_eq!(app, DESKTOP_ENTRY);
            assert_eq!(i64::try_from(&shown["count"]), Ok(count));
            assert_eq!(bool::try_from(&shown["count-visible"]), Ok(visible));
        }
    }
}
