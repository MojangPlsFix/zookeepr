//! What the cores send costs only what it changes (performance review of alpha 3): the frames the app draws and the
//! state files it writes while terminals that are not on screen work, while a hidden tab floods, and for one echoed
//! character; and that quitting or losing a core right after a change still leaves it on disk. Counts, never wall time.

use std::io;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use gpui::Entity;
use serde_json::{Value, json};
use zookeepr_app::conn::{Item, StreamFrame};
use zookeepr_app::ui::root::RootView;
use zookeepr_app::ui::window::StdUiFs;
use zookeepr_app::vm::env_snapshot::QUIET_SAVE_MS;
use zookeepr_app::vm::ui_state::{FaultPoint, SAVE_DEBOUNCE_MS, UiFs};
use zookeepr_proto::msg::{DaemonMsg, Event, EventBody, RecordKind, TerminalInfo};

use crate::env_snapshot::{connect, open_on, spec, tab};
use crate::harness::{Backend, Scenario, case, render::Driver};
use crate::panel::state_dir;
use crate::root_wiring::through_root::silent;
use crate::tree::root_of;

fn event(body: EventBody) -> Item {
    Item::Msg(DaemonMsg::Event(Event { seq: 90_000, body }))
}

fn upsert(terminal: &TerminalInfo) -> Item {
    event(EventBody::Upsert {
        kind: RecordKind::Terminal,
        value: serde_json::to_value(terminal).expect("a record"),
    })
}

fn status(terminal: &TerminalInfo, state: &str, seq: u64) -> Item {
    event(EventBody::Status {
        terminal: terminal.id.clone(),
        status: json!({"word": state, "seq": seq, "since_ms": 1_797_172_320_000_u64, "state": state}),
    })
}

/// c3-main once everything its cores do on their own is over; `(visible tab, its worktree, another worktree)`.
fn quiet_app() -> (Driver, Entity<RootView>, (String, String, String)) {
    let mut d = Scenario::new("c3-main").backend(Backend::NoGpu).open();
    crate::stat::focus(&mut d);
    let root = root_of(&mut d);
    let places = d.cx.update(|cx| {
        let root = root.read(cx);
        let visible = root.active_tab().expect("a visible tab").to_owned();
        let tree = root.projects().read(cx).tree();
        let here = tree.selected().expect("a current worktree").path.as_str().to_owned();
        let other = tree
            .worktrees()
            .iter()
            .map(|w| w.path.as_str())
            .find(|path| **path != here);
        (visible, here.clone(), other.expect("a second worktree").to_owned())
    });
    // The focus catches the ages up, the saves run out.
    d.advance(Duration::from_secs(5));
    d.app_draws();
    (d, root, places)
}

/// Ten shells of another worktree print and change their titles, and every record comes twice: nothing of that is on
/// screen, so nothing is drawn. What is shown is drawn once: an agent that asks, a title in the strip.
#[test]
fn terminals_that_are_not_shown_draw_nothing() {
    case(
        "terminals_that_are_not_shown_draw_nothing",
        None,
        "c3-main",
        "perf",
        || {
            let (mut d, _, (_, here, other)) = quiet_app();
            let mut shells: Vec<TerminalInfo> = (0..10)
                .map(|n| tab("wsl:Ubuntu", &format!("t_000009{n:02}"), &other))
                .collect();
            for shell in &shells {
                d.deliver(upsert(shell));
            }
            assert_eq!(d.app_draws(), 0, "a shell of another worktree is in no list on screen");
            for step in 0..5u64 {
                for shell in &mut shells {
                    shell.title = format!("step {step}");
                    shell.last_active_ms = Some(1_797_172_320_000 + step);
                    d.deliver(upsert(shell));
                    d.deliver(upsert(shell));
                    d.deliver(event(EventBody::Activity {
                        terminal: shell.id.clone(),
                    }));
                }
            }
            assert_eq!(d.app_draws(), 0, "titles and output nobody sees");

            d.deliver(status(&shells[0], "blocked", 1));
            assert_eq!(d.app_draws(), 1, "the badge, the tree and Attention in one frame");
            for _ in 0..5 {
                d.deliver(status(&shells[0], "blocked", 1));
                d.advance(Duration::from_millis(300));
            }
            assert_eq!(d.app_draws(), 0, "the same status again");

            let mut shown = tab("wsl:Ubuntu", "t_00000950", &here);
            d.deliver(upsert(&shown));
            assert_eq!(d.app_draws(), 1, "a new tab in the strip");
            shown.title = "vim".into();
            d.deliver(upsert(&shown));
            assert_eq!(d.app_draws(), 1, "its title");
        },
    );
}

/// The visible tab and a hidden one that stays attached.
fn two_attached(d: &mut Driver, root: &Entity<RootView>, visible: &str) -> String {
    let hidden = d.cx.update(|cx| {
        let tabs = root.read(cx).tab_ids(cx);
        tabs.into_iter().find(|id| id != visible).expect("a second tab")
    });
    for id in [&hidden, &visible.to_owned()] {
        d.click(&format!("tabs.tab:{id}"));
        crate::harness::fake_core::settle(d);
    }
    // Off the strip, where a tab that changes its width would move under it.
    d.hover("term");
    d.settle_cores();
    d.advance(Duration::from_secs(5));
    d.app_draws();
    hidden
}

fn output(d: &mut Driver, root: &Entity<RootView>, terminal: &str, text: &str) {
    let stream = d.cx.update(|cx| root.read(cx).stream_of(terminal));
    let stream = stream.unwrap_or_else(|| panic!("{terminal} is not attached"));
    d.deliver(Item::Stream {
        stream,
        frame: StreamFrame::Data(text.as_bytes().to_vec()),
    });
}

fn screen(d: &mut Driver, root: &Entity<RootView>, terminal: &str) -> (String, u64) {
    d.cx.update(|cx| {
        let view = root.read(cx).terminal_view(terminal).expect("a mirror");
        let view = view.read(cx);
        (view.text(5).expect("text"), view.paints())
    })
}

/// An attached tab that is not shown takes heavy output without a frame. A character for the shown one costs exactly
/// one, which has it; so does output that comes together with a change of the lists.
#[test]
fn only_shown_output_is_drawn_and_in_one_frame() {
    case(
        "only_shown_output_is_drawn_and_in_one_frame",
        None,
        "c3-main",
        "perf",
        || {
            let (mut d, root, (visible, ..)) = quiet_app();
            let hidden = two_attached(&mut d, &root, &visible);
            for n in 0..60 {
                output(&mut d, &root, &hidden, &format!("line {n} of a flood\r\n"));
            }
            assert_eq!(d.app_draws(), 0, "output of a hidden tab");
            assert!(screen(&mut d, &root, &hidden).0.contains("line 59 of a flood"));

            let (_, paints) = screen(&mut d, &root, &visible);
            for (n, char) in ["Q", "W", "Z"].into_iter().enumerate() {
                output(&mut d, &root, &visible, char);
                assert_eq!(d.app_draws(), 1, "one frame for one character");
                let (text, now) = screen(&mut d, &root, &visible);
                assert_eq!(now, paints + n as u64 + 1, "the terminal painted once");
                assert!(text.trim_end().ends_with(&"QWZ"[..=n]), "{text:?}");
            }

            // Quiet for longer than a frame, then the character and a new title in one batch.
            std::thread::sleep(Duration::from_millis(20));
            let (stream, mut info) = d.cx.update(|cx| {
                let root = root.read(cx);
                let info = root.terminals().iter().find(|t| t.id.as_str() == visible);
                (
                    root.stream_of(&visible).expect("attached"),
                    info.expect("listed").clone(),
                )
            });
            info.title = "titled".into();
            let frame = StreamFrame::Data(b"J".to_vec());
            d.deliver_batch(vec![upsert(&info), Item::Stream { stream, frame }]);
            assert_eq!(d.app_draws(), 1, "the title and the character in one frame");
            assert!(screen(&mut d, &root, &visible).0.trim_end().ends_with("QWZJ"));
        },
    );
}

/// The app's state files on the disk, counting how often `envs/native.json` is replaced.
struct Counted(Arc<AtomicUsize>);

impl UiFs for Counted {
    fn read(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        StdUiFs.read(path)
    }
    fn create_dir_all(&self, dir: &Path) -> io::Result<()> {
        StdUiFs.create_dir_all(dir)
    }
    fn create_new_synced(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        StdUiFs.create_new_synced(path, bytes)
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        if to.ends_with("envs/native.json") {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
        StdUiFs.rename(from, to)
    }
    fn rename_noreplace(&self, from: &Path, to: &Path) -> io::Result<()> {
        StdUiFs.rename_noreplace(from, to)
    }
    fn sync_dir(&self, dir: &Path) -> io::Result<()> {
        StdUiFs.sync_dir(dir)
    }
    fn remove(&self, path: &Path) -> io::Result<()> {
        StdUiFs.remove(path)
    }
    fn checkpoint(&self, point: FaultPoint) -> io::Result<()> {
        StdUiFs.checkpoint(point)
    }
}

/// An app over the state files in `dir`, linked to a core that never answers: the test sends for it.
struct Linked {
    d: Driver,
    root: Entity<RootView>,
    dir: std::path::PathBuf,
    writes: Arc<AtomicUsize>,
}

impl Linked {
    fn open(name: &str) -> Linked {
        let dir = state_dir(name);
        let writes = Arc::new(AtomicUsize::new(0));
        let (mut d, root) = open_on(Box::new(Counted(writes.clone())), Backend::NoGpu, &dir, None);
        connect(
            &mut d,
            &root,
            vec![spec("native", "native", Some(silent("native", None)))],
        );
        let mut app = Linked { d, root, dir, writes };
        assert_eq!(app.written(), 1, "the first start writes the file at once");
        app
    }

    fn send(&mut self, item: Item) {
        let root = self.root.clone();
        self.d.cx.update(|cx| root.update(cx, |root, _| root.deliver(0, item)));
        self.d.cx.run_until_parked();
    }

    /// Writes since the last call.
    fn written(&mut self) -> usize {
        self.d.cx.run_until_parked();
        self.writes.swap(0, Ordering::Relaxed)
    }

    fn tabs(&self) -> Vec<Value> {
        let text = std::fs::read(self.dir.join("envs/native.json")).expect("written");
        let doc: Value = serde_json::from_slice(&text).expect("whole");
        doc["tabs"].as_array().expect("tabs").clone()
    }

    fn titles(&self) -> Vec<String> {
        let title = |tab: &Value| tab["title"].as_str().expect("a title").to_owned();
        self.tabs().iter().map(title).collect()
    }
}

/// AC-PERSIST-33: agents that work change their titles all the time: one write a minute keeps them, also when `ui.json` is
/// saved meanwhile, while a new tab is on disk within half a second.
#[test]
fn working_terminals_write_their_state_once_a_minute() {
    case(
        "working_terminals_write_their_state_once_a_minute",
        None,
        "c3-main",
        "perf",
        || {
            let mut app = Linked::open("redraws-writes");
            let mut tabs: Vec<TerminalInfo> = (0..10)
                .map(|n| tab("native", &format!("t_000000{n:02}"), "/src/a"))
                .collect();
            for tab in &tabs {
                app.send(upsert(tab));
            }
            assert_eq!(app.written(), 0, "debounced");
            app.d.advance(Duration::from_millis(SAVE_DEBOUNCE_MS));
            assert_eq!(app.written(), 1, "ten new tabs, one write");
            assert_eq!(app.titles().len(), 10);

            // 25 s of work, two changes a second each.
            for step in 0..50 {
                for tab in &mut tabs {
                    tab.title = format!("step {step}");
                    app.send(upsert(tab));
                }
                app.d.advance(Duration::from_millis(500));
            }
            assert_eq!(app.written(), 0);
            let root = app.root.clone();
            app.d.cx.update(|cx| root.update(cx, |root, cx| root.toggle_panel(cx)));
            app.d.advance(Duration::from_millis(SAVE_DEBOUNCE_MS));
            let ui = std::fs::read(app.dir.join("ui.json")).expect("ui.json");
            let ui: Value = serde_json::from_slice(&ui).expect("whole");
            assert_eq!((&ui["panel"]["visible"], app.written()), (&Value::Bool(false), 0));
            app.d.advance(Duration::from_millis(QUIET_SAVE_MS));
            assert_eq!(app.written(), 1);
            assert_eq!(app.titles(), vec!["step 49"; 10]);
            app.d.advance(Duration::from_millis(3 * QUIET_SAVE_MS));
            assert_eq!(app.written(), 0, "nothing changed since");
        },
    );
}

/// The last change is on disk when the app quits right after it, closes to the tray, or loses the core.
#[test]
fn quitting_or_losing_the_core_right_after_a_change_keeps_it() {
    case(
        "quitting_or_losing_the_core_right_after_a_change_keeps_it",
        None,
        "c3-main",
        "interact",
        || {
            let mut app = Linked::open("redraws-quit");
            let mut shell = tab("native", "t_00000001", "/src/a");
            app.send(upsert(&shell));
            app.d.advance(Duration::from_millis(SAVE_DEBOUNCE_MS));
            let mut retitle = |app: &mut Linked, title: &str| {
                shell.title = title.into();
                app.send(upsert(&shell));
                assert_ne!(app.titles(), [title], "not written yet");
            };

            retitle(&mut app, "closing");
            let root = app.root.clone();
            app.d.cx.update(|cx| root.update(cx, |root, cx| root.detach_window(cx)));
            app.d.cx.run_until_parked();
            assert_eq!(app.titles(), ["closing"]);

            retitle(&mut app, "losing");
            app.send(Item::Ended("gone".into()));
            assert_eq!(app.titles(), ["losing"]);

            let mut app = Linked::open("redraws-quit-2");
            app.send(upsert(&shell));
            let root = app.root.clone();
            // Read in the same turn: nothing runs after it when the process ends.
            app.d.cx.update(|cx| {
                root.update(cx, |root, cx| {
                    root.toggle_panel(cx);
                    root.quitting(cx);
                })
            });
            assert_eq!(app.titles(), ["losing"]);
            let ui = std::fs::read(app.dir.join("ui.json")).expect("ui.json");
            let ui: Value = serde_json::from_slice(&ui).expect("whole");
            assert_eq!(ui["panel"]["visible"], false);
        },
    );
}

/// The strip shows a status at most every quarter of a second, but what is stored when the core goes, the window closes
/// or the app quits is the newest one, not the one the strip still shows.
#[test]
fn the_newest_status_is_stored_though_the_strip_still_shows_the_one_before() {
    case(
        "the_newest_status_is_stored_though_the_strip_still_shows_the_one_before",
        None,
        "c3-main",
        "interact",
        || {
            type End = fn(&mut Linked);
            let ends: [(&str, End); 3] = [
                ("lost", |app| app.send(Item::Ended("gone".into()))),
                ("closed", |app| {
                    let root = app.root.clone();
                    app.d.cx.update(|cx| root.update(cx, |root, cx| root.detach_window(cx)));
                    app.d.cx.run_until_parked();
                }),
                ("quit", |app| {
                    let root = app.root.clone();
                    app.d.cx.update(|cx| root.update(cx, |root, cx| root.quitting(cx)));
                }),
            ];
            for (name, end) in ends {
                let mut app = Linked::open(&format!("redraws-held-{name}"));
                let mut agent = tab("native", "t_00000001", "/src/a");
                agent.harness = Some("claude".into());
                app.send(upsert(&agent));
                app.send(status(&agent, "working", 1));
                app.send(status(&agent, "blocked", 2));
                let shown = app.d.cx.update(|cx| {
                    let info = &app.root.read(cx).terminals()[0];
                    info.status.as_ref().and_then(|view| view.status.word)
                });
                assert_eq!(shown, Some(zookeepr_proto::model::Word::Working), "held");
                end(&mut app);
                assert_eq!(app.tabs()[0]["status"]["state"], "blocked", "{name}");
                app.written();
                app.d.advance(Duration::from_millis(QUIET_SAVE_MS));
                assert_eq!(app.written(), 0, "{name}: nothing is left to write");
            }
        },
    );
}

#[path = "redraws/held.rs"]
mod held;
#[path = "redraws/tray.rs"]
mod tray;

/// The note has stood there long enough for a click to be meant for it.
const SETTLED: Duration = Duration::from_millis(600);

/// A message that waits for the line the user is typing is named over the terminal (`term.held`), and goes with the
/// record once it was delivered.
#[test]
fn a_waiting_message_is_named_over_the_terminal() {
    case(
        "a_waiting_message_is_named_over_the_terminal",
        None,
        "c3-main",
        "interact",
        || {
            let (mut d, root, (visible, here, _)) = quiet_app();
            let mut shown =
                d.cx.update(|cx| {
                    let shown = root.read(cx).terminals().iter().find(|t| t.id.as_str() == visible);
                    shown.cloned()
                })
                .unwrap_or_else(|| tab("wsl:Ubuntu", &visible, &here));
            d.capture().assert_absent("term.held");
            shown.held = vec!["claude".to_owned()];
            d.app_draws();
            d.deliver(upsert(&shown));
            assert!(d.app_draws() > 0, "it shows without anything else happening");
            let shot = d.capture();
            shot.assert_inside("term.held", "term");
            shown.held.clear();
            d.app_draws();
            d.deliver(upsert(&shown));
            assert!(d.app_draws() > 0, "and goes");
            d.capture().assert_absent("term.held");
        },
    );
}

/// A message that waits in another tab is named too: one click shows that tab, the next one tells its core that the line
/// there is empty.
#[test]
fn a_message_that_waits_goes_in_with_a_click() {
    case(
        "a_message_that_waits_goes_in_with_a_click",
        None,
        "c3-main",
        "interact",
        || {
            let (mut d, root, (visible, here, _)) = quiet_app();
            // Its core does not know this one: what it answers shows that it was asked.
            let mut other = tab("wsl:Ubuntu", "t_00000977", &here);
            d.deliver(upsert(&other));
            d.app_draws();
            other.held = vec!["claude".to_owned()];
            d.deliver(upsert(&other));
            assert!(d.app_draws() > 0, "it shows without anything else happening");
            let active = |d: &mut Driver| d.cx.update(|cx| root.read(cx).active_tab().map(str::to_owned));
            assert_eq!(active(&mut d), Some(visible));
            d.advance(SETTLED);
            d.click("term.held.show:wsl:Ubuntu/t_00000977");
            assert_eq!(active(&mut d).as_deref(), Some("t_00000977"));
            d.capture().assert_inside("term.held", "term");
            d.advance(SETTLED);
            d.click("term.held.send:wsl:Ubuntu/t_00000977");
            d.settle_cores();
            let notice =
                d.cx.update(|cx| root.read(cx).notice().map(|notice| notice.text.clone()));
            assert!(
                notice
                    .as_deref()
                    .is_some_and(|text| text.starts_with("Could not send the message")),
                "{notice:?}"
            );
        },
    );
}
