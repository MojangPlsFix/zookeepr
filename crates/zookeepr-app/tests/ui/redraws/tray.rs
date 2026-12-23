//! AC-TRAY-31: the tray icon hears only of what it shows, with a window and without one. Counts, never wall time.

use std::cell::Cell;
use std::rc::Rc;

use zookeepr_app::ui::root::RootEvent;
use zookeepr_proto::usage::Reading;

use super::*;

/// How often the root told the tray since the last call.
struct Told(Rc<Cell<usize>>);

impl Told {
    fn listen(d: &mut Driver, root: &Entity<RootView>) -> Told {
        let told = Rc::new(Cell::new(0));
        let count = told.clone();
        d.cx.update(|cx| {
            cx.subscribe(root, move |_, event: &RootEvent, _| {
                if matches!(event, RootEvent::Tray) {
                    count.set(count.get() + 1);
                }
            })
            .detach();
        });
        Told(told)
    }

    fn take(&self) -> usize {
        self.0.take()
    }
}

fn texts(d: &mut Driver, root: &Entity<RootView>) -> Vec<String> {
    let rows = d.cx.update(|cx| root.read(cx).tray_view().rows.clone());
    rows.into_iter().map(|row| row.text).collect()
}

fn usage(used_pct: f32) -> Item {
    let reading = json!({
        "provider": "claude", "env": "wsl:Ubuntu", "windows": [{"kind": "five_hour", "used_pct": used_pct, "window_min": 300}],
        "status": "ok", "source": "claude_oauth", "observed_at_ms": 1, "checked_at_ms": 1,
    });
    let reading: Reading = serde_json::from_value(reading).expect("a reading");
    crate::harness::usage_fixture::changed(&[reading])
}

#[test]
fn ac_tray_31_the_tray_hears_only_of_what_it_shows() {
    case(
        "ac_tray_31_the_tray_hears_only_of_what_it_shows",
        Some("AC-TRAY-31"),
        "c3-main",
        "perf",
        || {
            let (mut d, root, (_, _, other)) = quiet_app();
            let told = Told::listen(&mut d, &root);
            // An idle minute, and the ages in the panel that follow it.
            d.advance(Duration::from_secs(61));
            assert_eq!(told.take(), 0, "idle");
            for window in [true, false] {
                if !window {
                    d.cx.update(|cx| root.update(cx, |root, cx| root.detach_window(cx)));
                    d.cx.run_until_parked();
                    assert_eq!(told.take(), 0, "closing the window changes nothing the tray says");
                }
                let mut shells: Vec<TerminalInfo> = (0..10)
                    .map(|n| tab("wsl:Ubuntu", &format!("t_000009{n}{}", u8::from(window)), &other))
                    .collect();
                d.deliver_batch(shells.iter().map(upsert).collect());
                assert_eq!(told.take(), 1, "ten more terminals to stop, told once");
                for step in 0..5u64 {
                    for shell in &mut shells {
                        shell.title = format!("step {step}");
                        shell.last_active_ms = Some(1_797_172_320_000 + step);
                        d.deliver(upsert(shell));
                        d.deliver(event(EventBody::Activity {
                            terminal: shell.id.clone(),
                        }));
                    }
                }
                assert_eq!(told.take(), 0, "titles and output");

                d.deliver(status(&shells[0], "blocked", 1));
                d.advance(Duration::from_secs(1));
                assert_eq!(told.take(), 1, "an agent asks");
                for _ in 0..5 {
                    d.deliver(status(&shells[0], "blocked", 1));
                }
                assert_eq!(told.take(), 0, "the same status again");
                d.deliver(status(&shells[0], "idle", 2));
                d.advance(Duration::from_secs(1));
                assert_eq!(told.take(), 1, "it was answered");
                d.deliver(status(&shells[1], "idle", 1));
                d.advance(Duration::from_secs(1));
                assert_eq!(told.take(), 0, "an idle agent is not mentioned");

                d.deliver(usage(41.6));
                assert_eq!(told.take(), 1);
                assert!(texts(&mut d, &root).contains(&"Claude 42 %".to_owned()));
                d.deliver(usage(42.2));
                assert_eq!(told.take(), 0, "the same whole percent");
                d.deliver(usage(43.0));
                assert_eq!(told.take(), 1);
            }
        },
    );
}
