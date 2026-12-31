//! The harnesses' versions and updates on the Agents page (AC-PANEL-53 to AC-PANEL-56): what a row says and offers, over
//! the [`host`] whose fake daemons answer with given rows, and the real root over FakeCore's real cores, fake harnesses
//! and fake publishers (`s-agent-updates`, `s-agent-updating`).

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use zookeepr_app::vm::harness_versions::{OlderCore, Progress, Shown};
use zookeepr_proto::setup::SetupState;
use zookeepr_testkit::FakeHarness;

use super::host::{Opened, States, open, open_in};
use super::real::{page_of, settled_page};
use crate::conn::{App, Home};
use crate::copy::copy_audit;
use crate::harness::config::MemConfig;
use crate::harness::fake_core::config_over;
use crate::harness::{Scenario, case, ids::Rect, render::Shot, zookeepr_bin};

const CLAUDE: &str = "native:claude";

fn states() -> States {
    let row = |env: &str, key: &str, state| (env.to_owned(), key.to_owned(), state);
    vec![
        row("native", "claude", SetupState::UpdateAvailable),
        row("native", "codex", SetupState::Installed),
        row("wsl:Ubuntu", "claude", SetupState::Installed),
    ]
}

/// A harness with a newer version, with `change`.
fn newer(harness: &str, change: Value) -> Value {
    let mut row = json!({"harness": harness, "name": harness, "installed": "2.1.356", "latest": "2.1.360",
                         "state": "newer", "updatable": true});
    row.as_object_mut()
        .expect("a row")
        .extend(change.as_object().expect("a change").clone());
    row
}

/// The core of `env` answered with `rows`.
fn answer(t: &mut Opened, env: &str, rows: Value) {
    let rows = serde_json::from_value(json!({"harnesses": rows, "check": true})).expect("rows");
    t.versions(env, |versions| {
        versions.answered(Ok(rows));
    });
}

/// The update of `harness` in `env` ended with this result.
fn ended(t: &mut Opened, env: &str, harness: &str, mut result: Value) {
    result["harness"] = json!(harness);
    result["name"] = json!(harness);
    let done = serde_json::from_value(json!({"results": [result]})).expect("a result");
    t.versions(env, |versions| versions.update_ended(harness, Ok(done)));
}

/// The page with the row [`CLAUDE`] of a core that answered with `change`.
fn page_with(change: Value) -> Opened {
    let mut t = open(states());
    t.open_page();
    answer(&mut t, "native", json!([newer("claude", change)]));
    t
}

fn says(t: &mut Opened, text: &str) -> bool {
    t.driver.text_dump().has(text)
}

/// The row's parts that are drawn: its version, its Update, its command's copy.
fn parts(shot: &Shot) -> [bool; 3] {
    ["version", "update", "copy"].map(|part| shot.has_id(&format!("skills.row.{part}:{CLAUDE}")))
}

#[test]
fn ac_panel_53_a_row_shows_what_is_known_of_its_version() {
    case(
        "ac_panel_53_a_row_shows_what_is_known_of_its_version",
        Some("AC-PANEL-53"),
        "s-agent-updates",
        "interact, layout",
        || {
            let mut t = page_with(json!({}));
            let shot = t.driver.capture();
            assert_eq!(parts(&shot), [true, true, false]);
            assert!(says(&mut t, "2.1.356 → 2.1.360"));
            // Current: its version alone.
            let current = json!({"installed": "2.1.360", "state": "current"});
            answer(&mut t, "native", json!([newer("claude", current)]));
            assert_eq!(parts(&t.driver.capture()), [true, false, false]);
            assert!(says(&mut t, "2.1.360") && !says(&mut t, "→"));
            // Unknown: no word and no placeholder, and the row is as high as one without an answer.
            let unknown = json!({"installed": null, "latest": null, "state": "unknown"});
            answer(&mut t, "native", json!([newer("claude", unknown)]));
            let shot = t.driver.capture();
            assert_eq!(parts(&shot), [false; 3]);
            assert!(!shot.has_id("skills.update_all"));
            let row = shot.bounds_of(&format!("skills.row:{CLAUDE}")).h;
            answer(&mut t, "native", json!([]));
            assert_eq!(t.driver.capture().bounds_of(&format!("skills.row:{CLAUDE}")).h, row);
            // Too old, whether a newer one is known or not.
            let old = "Claude Code 2.1.1 is too old to report its status to zookeepr (2.1.295 or newer does)";
            let row = json!({"installed": "2.1.1", "latest": null, "state": "unknown", "warning": old});
            answer(&mut t, "native", json!([newer("claude", row)]));
            assert!(says(&mut t, &format!("{old}.")));
            assert_eq!(parts(&t.driver.capture()), [true, false, false]);
        },
    );
}

#[test]
fn ac_panel_54_update_runs_once_and_its_row_waits() {
    case(
        "ac_panel_54_update_runs_once_and_its_row_waits",
        Some("AC-PANEL-54"),
        "s-agent-updates",
        "interact",
        || {
            let mut t = page_with(json!({}));
            let update = format!("skills.row.update:{CLAUDE}");
            let one = [("native".to_owned(), "claude".to_owned())];
            t.driver.click(&update);
            assert_eq!(t.read(|h, _| h.updates.clone()), one);
            assert!(says(&mut t, "Updating…"));
            // Neither it nor the setup's action does anything until it ended.
            t.driver.click(&update);
            t.driver.keys("enter");
            t.driver.click(&format!("skills.row.action:{CLAUDE}"));
            assert_eq!((t.read(|h, _| h.updates.clone()), t.writes()), (one.to_vec(), vec![]));
            t.driver.click("skills.row.action:native:codex");
            assert_eq!(t.writes().len(), 1, "another row works");
            t.driver.click(&update);
            // It is done: the row says so and works again, and the focus stayed in it.
            ended(
                &mut t,
                "native",
                "claude",
                json!({"outcome": "updated", "from": "2.1.356", "to": "2.1.360"}),
            );
            let current = json!({"installed": "2.1.360", "state": "current"});
            answer(&mut t, "native", json!([newer("claude", current)]));
            assert!(says(&mut t, "Updated from 2.1.356."));
            assert_eq!(parts(&t.driver.capture()), [true, false, false]);
            assert_eq!(t.focused_id(), Some(format!("skills.row.action:{CLAUDE}")));
            t.driver.keys("enter");
            assert_eq!(t.writes().len(), 2);
        },
    );
}

#[test]
fn ac_panel_55_a_row_says_why_it_was_not_updated() {
    case(
        "ac_panel_55_a_row_says_why_it_was_not_updated",
        Some("AC-PANEL-55"),
        "s-agent-updates",
        "interact",
        || {
            // Agents of it run: known before, or only when it was asked.
            let running = json!([{"terminal": "t_1", "title": "fix login"}, {"terminal": "t_2", "title": "api"}]);
            let why = "“fix login” and “api” have no session to come back to. Send them a message or close them, then update.";
            let mut t = page_with(json!({"running": running}));
            assert!(says(&mut t, why));
            assert_eq!(parts(&t.driver.capture()), [true, false, false]);
            // A core that cannot tell says nothing of sessions.
            t.versions("native", |versions| versions.older = Some(OlderCore { restart: true }));
            let older = "Runs in “fix login” and “api”. Click Restart core above the terminal, then update here with them open.";
            assert!(says(&mut t, older) && !says(&mut t, why));
            t.versions("native", |versions| versions.older = None);
            answer(&mut t, "native", json!([newer("claude", json!({}))]));
            assert!(!says(&mut t, why), "they are gone");
            t.driver.click(&format!("skills.row.update:{CLAUDE}"));
            let error = json!({"code": "busy", "message": "Claude Code runs in t_1, t_2"});
            let refused = json!({"outcome": "refused", "running": running, "error": error});
            ended(&mut t, "native", "claude", refused);
            assert!(says(&mut t, why) && !says(&mut t, "t_1"));
            // It failed: why, and another try.
            answer(&mut t, "native", json!([newer("claude", json!({}))]));
            let error =
                json!({"code": "update_failed", "message": "the updater of Claude Code ended with exit code 1"});
            ended(
                &mut t,
                "native",
                "claude",
                json!({"outcome": "failed", "to": "2.1.356", "error": error, "log": ["no space left"]}),
            );
            let failed = "Not updated: The updater of Claude Code ended with exit code 1.";
            assert!(says(&mut t, failed));
            t.driver.click(&format!("skills.row.update:{CLAUDE}"));
            assert!(!says(&mut t, failed) && says(&mut t, "Updating…"));
            assert_eq!(t.read(|h, _| h.updates.len()), 2);
        },
    );
}

#[test]
fn ac_panel_55_a_managed_install_shows_its_command_to_copy() {
    case(
        "ac_panel_55_a_managed_install_shows_its_command_to_copy",
        Some("AC-PANEL-55"),
        "s-agent-updates",
        "interact",
        || {
            let command = "sudo npm install -g @anthropic-ai/claude-code@latest";
            let manual = json!({"reason": "installed with npm for all users", "command": command});
            let mut t = page_with(json!({"updatable": false, "manual": manual}));
            let shot = t.driver.capture();
            assert_eq!(parts(&shot), [true, false, true]);
            assert!(!shot.has_id("skills.update_all"));
            assert!(says(&mut t, "Installed with npm for all users.") && says(&mut t, command));
            t.driver.keys("down down enter");
            assert_eq!(t.focused_id(), Some(format!("skills.row.copy:{CLAUDE}")));
            let copied = t.driver.cx.update(|cx| cx.read_from_clipboard().and_then(|c| c.text()));
            assert_eq!(copied.as_deref(), Some(command));
            assert!(t.read(|h, _| h.updates.is_empty()));
        },
    );
}

fn right(rect: Rect) -> f32 {
    rect.x + rect.w
}

#[test]
fn ac_panel_56_the_setup_and_the_update_stay_apart_in_the_smallest_window() {
    case(
        "ac_panel_56_the_setup_and_the_update_stay_apart_in_the_smallest_window",
        Some("AC-PANEL-56"),
        "s-agent-updates-small",
        "layout, interact",
        || {
            for size in [(1280.0, 800.0), (420.0, 420.0)] {
                let mut t = open_in(states(), size);
                t.open_page();
                for env in ["native", "wsl:Ubuntu"] {
                    answer(&mut t, env, json!([newer("claude", json!({}))]));
                }
                let shot = t.driver.capture();
                let [page, version, update, setup] = [
                    "page",
                    "row.version:native:claude",
                    "row.update:native:claude",
                    "row.action:native:claude",
                ]
                .map(|id| shot.bounds_of(&format!("skills.{id}")));
                assert!(page.x >= 16.0 && right(page) <= size.0 - 16.0, "{page:?}");
                // The update stands beside its version; the setup's button at the right, never touching it.
                assert!(
                    update.x >= right(version) && update.x - right(version) <= 8.0,
                    "{version:?} {update:?}"
                );
                let below = setup.y >= update.y + update.h;
                assert!(
                    right(setup) <= right(page) && (below || setup.x - right(update) > 100.0),
                    "{setup:?}"
                );
                assert_eq!(below, size.0 < 500.0);
                let (one, all) = (
                    shot.bounds_of("skills.update_all"),
                    shot.bounds_of("skills.install_all"),
                );
                assert!(right(one) < all.x && one.y == all.y && right(all) <= right(page));
                // Every stop is reached, and seen when it is.
                let stops: Vec<String> = t.page().expect("the page").stops().iter().map(|s| s.id()).collect();
                assert_eq!(stops.len(), 9, "{stops:?}");
                for stop in &stops {
                    assert_eq!(t.focused_id().as_ref(), Some(stop));
                    let shot = t.driver.capture();
                    shot.assert_inside(stop, "skills.page");
                    assert!(
                        shot.bounds_of(stop).y + shot.bounds_of(stop).h <= shot.bounds_of("skills.update_all").y + 28.0
                    );
                    t.driver.keys("tab");
                }
            }
        },
    );
}

/// The longest line there is, a failure with its reason beside both buttons: all of it can be read, and the page stays in
/// the window.
#[test]
fn ac_panel_56_a_long_summary_leaves_room_for_the_page() {
    use zookeepr_app::vm::rail::EnvState;
    use zookeepr_app::vm::setup::{Env, Known, Plan, Run};
    case(
        "ac_panel_56_a_long_summary_leaves_room_for_the_page",
        Some("AC-PANEL-56"),
        "s-agent-updates-small",
        "layout",
        || {
            let envs = [("Ubuntu", EnvState::Connected), ("Arch", EnvState::Stopped)].map(|(name, state)| Env {
                id: name.to_owned(),
                name: name.to_owned(),
                state,
                known: Known::Nothing,
            });
            let (mut run, calls) = Run::start(&envs, &Plan::All);
            let why = "/home/u/.claude/settings.json is not valid JSON: it ends in the middle of an object";
            assert!(run.answered("Ubuntu", &calls[0].1, Err(why)));
            for size in [(1280.0, 800.0), (420.0, 420.0)] {
                let mut t = open_in(states(), size);
                t.open_page();
                for env in ["native", "wsl:Ubuntu"] {
                    answer(&mut t, env, json!([newer("claude", json!({}))]));
                }
                t.ran(&run);
                let shot = t.driver.capture();
                let page = shot.bounds_of("skills.page");
                assert!(page.y + page.h <= size.1 - 24.0, "{page:?}");
                let ids = ["skills.summary", "skills.update_all", "skills.install_all"];
                for id in ids {
                    shot.assert_inside(id, "skills.page");
                }
                let [line, updates, setup] = ids.map(|id| shot.bounds_of(id));
                assert!(line.w > 300.0 && updates.w == setup.w, "{line:?}");
                let (below, beside) = (updates.y >= line.y + line.h, updates.x >= right(line));
                assert_eq!((below, beside), (size.0 < 500.0, size.0 > 500.0));
            }
        },
    );
}

#[test]
fn ac_panel_53_the_rows_say_what_the_cores_know() {
    case(
        "ac_panel_53_the_rows_say_what_the_cores_know",
        Some("AC-PANEL-53"),
        "s-agent-updates",
        "interact",
        || {
            let mut d = Scenario::new("s-agent-updates").open();
            let page = settled_page(&mut d);
            let version = |page: &zookeepr_app::vm::skills::Page, env: &str, key: &str| {
                let section = page.sections().iter().find(|s| s.env == env).expect("a section");
                section.shown(key).and_then(|shown| shown.version)
            };
            assert_eq!(version(&page, "native", "claude").as_deref(), Some("2.1.356 → 2.1.360"));
            assert_eq!(version(&page, "native", "codex").as_deref(), Some("0.179.0"));
            assert_eq!(
                version(&page, "wsl:Ubuntu", "codex").as_deref(),
                Some("0.150.0 → 0.179.0")
            );
            assert!(
                d.text_dump()
                    .has("Codex 0.150.0 is too old to report its status to zookeepr (0.163.0 or newer does).")
            );
        },
    );
}

#[test]
fn ac_panel_54_update_all_covers_the_connected_environments_which_take_turns() {
    case(
        "ac_panel_54_update_all_covers_the_connected_environments_which_take_turns",
        Some("AC-PANEL-54"),
        "s-agent-updating",
        "interact",
        || {
            let mut d = Scenario::new("s-agent-updating").open();
            let page = page_of(&mut d).expect("the page");
            let progress = |env: &str, key: &str| {
                let section = page.sections().iter().find(|s| s.env == env).expect("a section");
                section.shown(key).and_then(|shown| shown.progress)
            };
            assert_eq!(progress("native", "claude"), Some(Progress::Running));
            assert_eq!(progress("native", "codex"), None);
            assert_eq!(progress("wsl:Ubuntu", "claude"), Some(Progress::Running));
            assert_eq!(progress("wsl:Ubuntu", "codex"), Some(Progress::Waiting));
            // Nothing is left to ask for, and the distro that does not run was not started for it.
            assert!(page.updates_run() && d.capture().has_id("skills.notice:wsl:Arch"));
        },
    );
}

/// A home whose core finds Claude Code 2.1.356, published as 2.1.360, and Codex 0.170.0, published as 0.179.0. Every
/// launch of them, their updaters too, goes on once its control pipe says so.
pub(super) fn home_with_claude() -> (Home, FakeHarness) {
    let home = Home::new();
    for dir in ["test", "state"] {
        std::fs::create_dir_all(home.root.join(dir)).expect("a dir");
    }
    let answers = json!({"published": {
        "https://downloads.claude.ai/claude-code-releases/latest": [{"body": "2.1.360"}],
        "https://releases.openai.com/codex/channels/latest": [{"body": {"tag_name": "0.179.0"}}],
    }});
    std::fs::write(home.root.join("test/http.json"), answers.to_string()).expect("http.json");
    std::fs::write(home.state().join("setup.json"), r#"{"version":1,"answer":"not_now"}"#).expect("setup.json");
    let fake = home.harnesses(&["claude", "codex"]);
    fake.plan(
        "[[launch]]\nharness = \"claude\"\nargv = [\"update\"]\nscript = \"claude.zkfake\"\n\
         [[launch]]\nharness = \"codex\"\nargv = [\"update\"]\nscript = \"codex.zkfake\"\n\
         [default]\nscript = \"agent.zkfake\"\n\
         [claude]\nversion = \"2.1.356\"\n[codex]\nversion = \"0.170.0\"\n",
    );
    fake.script("claude.zkfake", "wait ctl\nversion 2.1.360\nexit 0\n");
    fake.script("codex.zkfake", "wait ctl\nversion 0.179.0\nexit 0\n");
    fake.script("agent.zkfake", "print up\nwait ctl\nexit 0\n");
    (home, fake)
}

/// The launch of the fake with these arguments, once it is there.
pub(super) fn launched(fake: &FakeHarness, wanted: impl Fn(&Value) -> bool) -> u64 {
    let start = Instant::now();
    loop {
        if let Some(launch) = fake.launches().into_iter().find(|launch| wanted(launch)) {
            return launch["pid"].as_u64().expect("a pid");
        }
        assert!(start.elapsed() < Duration::from_secs(20), "never launched");
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub(super) fn open_page(app: &mut App) {
    let (root, window) = (app.root.clone(), app.driver.window);
    let ran = app.driver.cx.update_window(window, |_, window, cx| {
        root.update(cx, |r, cx| r.hand(cx).run_action("skills.open", window, cx))
    });
    assert!(ran.expect("a window"));
}

/// What the open page says of `harness`.
pub(super) fn shown(app: &mut App, harness: &str) -> Option<Shown> {
    let page = app.read(|r, cx| r.skills_page(cx))?;
    page.sections()[0].shown(harness)
}

fn claude(app: &mut App) -> Option<Shown> {
    shown(app, "claude")
}

/// AC-PANEL-53, AC-PANEL-55: an agent that runs keeps its harness from being updated until it is gone, and the open page
/// notices both by itself.
#[test]
fn ac_panel_53_55_the_page_follows_the_agents_that_run() {
    let (mut home, fake) = home_with_claude();
    let mut app = App::open(&home);
    app.connected(&mut home);
    let dir = home.add_project();
    let dir = dir.to_string_lossy().into_owned();
    open_page(&mut app);
    let offered =
        |a: &mut App| claude(a).is_some_and(|row| row.update_to.as_deref() == Some("2.1.360") && row.notes.is_empty());
    app.wait("the update's offer", offered);
    home.cli(&["agent", "spawn", "claude", "--cwd", &dir], &[]);
    let agent = launched(&fake, |launch| launch["mode"] == "open" || launch["mode"] == "new");
    app.wait("the agent's name", |a| {
        claude(a).is_some_and(|row| {
            row.notes
                .iter()
                .any(|note| note.text.contains("” has no session to come back to."))
        })
    });
    assert_eq!(claude(&mut app).and_then(|row| row.update_to), None);
    fake.ctl(agent).next();
    app.wait("the update's offer again", offered);
}

/// AC-PANEL-54: once every harness is current there is no `Update agents` any more, over a real core: one updated on its
/// row, the other with the button, and a "Set up all" while the first updater runs.
#[test]
fn ac_panel_54_update_agents_goes_with_the_last_update() {
    let (mut home, fake) = home_with_claude();
    let mut app = App::open(&home);
    app.connected(&mut home);
    open_page(&mut app);
    let buttons = |a: &mut App| {
        let shot = a.driver.capture();
        ["update_all", "install_all"].map(|id| shot.has_id(&format!("skills.{id}")))
    };
    let updater = |name: &str| {
        launched(&fake, |launch| {
            launch["name"] == name && launch["argv"] == json!(["update"])
        })
    };
    let version = |a: &mut App, key: &str| {
        let row = shown(a, key).filter(|row| row.progress.is_none() && row.update_to.is_none())?;
        row.version
    };
    app.wait("both offers", |a| {
        let shot = a.driver.capture();
        ["claude", "codex"].map(|key| shot.has_id(&format!("skills.row.update:native:{key}"))) == [true; 2]
    });
    assert_eq!(buttons(&mut app), [true, true]);
    app.driver.click("skills.row.update:native:claude");
    let claude = updater("claude");
    app.driver.capture();
    app.driver.click("skills.install_all");
    app.wait("the setup", |a| buttons(a) == [true, false]);
    fake.ctl(claude).next();
    app.wait("the first update", |a| {
        version(a, "claude").as_deref() == Some("2.1.360")
    });
    assert_eq!(buttons(&mut app), [true, false], "Codex is behind");
    app.driver.click("skills.update_all");
    fake.ctl(updater("codex")).next();
    app.wait("the second update", |a| {
        version(a, "codex").as_deref() == Some("0.179.0")
    });
    let read = |a: &mut App| {
        a.read(|r, cx| {
            r.skills_page(cx)
                .is_some_and(|page| !page.sections()[0].versions.asking)
        })
    };
    app.wait("the versions of now", read);
    assert_eq!(buttons(&mut app), [false, false]);
    assert_eq!(version(&mut app, "claude").as_deref(), Some("2.1.360"));
}

/// AC-PANEL-53: `[agents] check_updates` turned off under the open page takes the newest versions and their `Update` away
/// at once; the installed ones stay. Turned on again, the page asks again.
#[test]
fn ac_panel_53_the_open_page_follows_the_check_setting() {
    let (mut home, _fake) = home_with_claude();
    let file = MemConfig::default();
    let mut app = App::open_with_config(&home, Some(config_over(file.clone(), Vec::new())));
    app.connected(&mut home);
    open_page(&mut app);
    let offered = |a: &mut App| claude(a).is_some_and(|row| row.update_to.is_some());
    app.wait("the update's offer", offered);
    let set = |app: &mut App, text: &str| {
        file.put(text);
        let (root, window) = (app.root.clone(), app.driver.window);
        let ran = app.driver.cx.update_window(window, |_, window, cx| {
            root.update(cx, |r, cx| r.hand(cx).run_action("config.reload", window, cx))
        });
        assert!(ran.expect("a window"));
    };
    set(&mut app, "[agents]\ncheck_updates = false\n");
    assert!(!offered(&mut app), "before any answer");
    app.wait("the versions of now", |a| {
        a.read(|r, cx| {
            r.skills_page(cx)
                .is_some_and(|page| !page.sections()[0].versions.asking)
        })
    });
    let row = claude(&mut app).expect("a row");
    assert_eq!((row.version.as_deref(), row.update_to), (Some("2.1.356"), None));
    set(&mut app, "");
    app.wait("the update's offer again", offered);
}

/// AC-PANEL-53: an update that the CLI asked for shows on the open page, and so does its end.
#[test]
fn ac_panel_53_the_page_follows_an_update_from_elsewhere() {
    let (mut home, fake) = home_with_claude();
    let mut app = App::open(&home);
    app.connected(&mut home);
    let mut update = std::process::Command::new(zookeepr_bin())
        .args(["agent", "update", "claude"])
        .env_clear()
        .envs(home.env())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .spawn()
        .expect("zookeepr agent update");
    let updater = launched(&fake, |launch| launch["argv"] == json!(["update"]));
    open_page(&mut app);
    app.wait("the running update", |a| {
        claude(a).is_some_and(|row| row.progress == Some(Progress::Running))
    });
    // The page looks again by itself; closed, nothing does. Codex is what a look runs then: Claude Code is not, while it
    // is updated.
    assert!(app.read(|r, cx| r.follows_an_update(cx)));
    app.driver.keys("escape");
    let looks = |fake: &FakeHarness| {
        let launches = fake.launches();
        launches.iter().filter(|launch| launch["mode"] == "version").count()
    };
    let before = looks(&fake);
    assert!(before > 0, "the looks are counted");
    for _ in 0..5 {
        app.driver.advance(Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(looks(&fake), before, "no version is read with the page closed");
    open_page(&mut app);
    app.wait("the running update again", |a| a.read(|r, cx| r.follows_an_update(cx)));
    fake.ctl(updater).next();
    assert!(update.wait().expect("the CLI").success());
    app.wait("the new version", |a| {
        a.driver.advance(Duration::from_secs(1));
        claude(a).is_some_and(|row| row.progress.is_none() && row.version.as_deref() == Some("2.1.360"))
    });
    assert!(!app.read(|r, cx| r.follows_an_update(cx)), "it ended");
}

#[test]
fn ac_copy_01_02_04_05_06_07_10_s_agent_updates() {
    copy_audit("ac_copy_01_02_04_05_06_07_10_s_agent_updates", "s-agent-updates");
}

#[gpui::test]
fn ac_panel_56_the_buttons_have_roles_and_names(cx: &mut gpui::TestAppContext) {
    use zookeepr_app::ui::skills::SkillsView;
    use zookeepr_app::vm::{
        harness_versions::HarnessVersions,
        rail::EnvState,
        setup::SetupCall,
        skills::{EnvInfo, Page},
    };

    let envs = ["native", "wsl:Ubuntu"].map(|id| EnvInfo {
        id: id.to_owned(),
        label: id.to_owned(),
        state: EnvState::Connected,
        home: String::new(),
    });
    let mut page = Page::open(&envs);
    let setup = json!({"harnesses": [{"harness": "claude", "name": "Claude Code", "state": "update_available",
                                      "action": "update", "paths": []}], "answered": true});
    let mut versions = HarnessVersions::default();
    let rows = json!({"harnesses": [newer("claude", json!({}))]});
    versions.answered(Ok(serde_json::from_value(rows).expect("rows")));
    for env in &envs {
        let status = serde_json::from_value(setup.clone()).expect("a status");
        page.answered(&env.id, &status, false, &SetupCall::Status);
        page.set_versions(&env.id, &versions);
    }
    let (_, cx) = cx.add_window_view(|_, cx| SkillsView::new(page, cx));
    cx.simulate_accessibility_activation();
    cx.run_until_parked();
    let json = cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        window.debug_a11y_tree_json()
    });
    let tree = crate::harness::a11y::A11yTree::parse(&json.expect("a tree")).expect("parses");
    let mut names: Vec<_> = tree
        .walk()
        .iter()
        .filter(|n| n.role == "Button")
        .map(|n| n.label.clone())
        .collect();
    names.sort();
    let want = [
        "Close",
        "Set up all",
        "Update Claude Code in native to 2.1.360",
        "Update Claude Code in wsl:Ubuntu to 2.1.360",
        "Update agents",
        "Update setup of Claude Code in native",
        "Update setup of Claude Code in wsl:Ubuntu",
    ];
    let names: Vec<String> = names.into_iter().flatten().collect();
    assert_eq!(names, want);
}
