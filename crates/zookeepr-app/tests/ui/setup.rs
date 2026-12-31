//! The agents' setup through the root against REAL cores with fake harnesses (User decisions 2026-12-22, AC-PANEL-48
//! to AC-PANEL-51): the question and its three answers, the bar for an environment that comes later, and "Set up
//! all". `native` is one core and a second home's core is the distro `wsl:Fake`; `wsl:Off` is stopped. The rules are
//! `src/vm/setup_tests.rs`; here they meet the wire, the window and the files.
//!
//! Like `conn.rs` these wait on process start-up: plain tests outside the per-case budget.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::json;
use zookeepr_app::conn::Item;
use zookeepr_app::conn::env::EnvSpec;
use zookeepr_app::ui::root::{Errand, RootView, UpdateJobs};
use zookeepr_app::ui::settings::SettingsEvent;
use zookeepr_app::vm::close::Action;
use zookeepr_app::vm::rail::{Distro, EnvState, NativeOs};
use zookeepr_app::vm::setup::{BODY, BODY_NO_HOOKS, Offer};
use zookeepr_app::vm::skills::Body;
use zookeepr_proto::msg::DaemonMsg;
use zookeepr_proto::release::{Answer, Checked, Release, Version};
use zookeepr_proto::setup::{SetupState, SetupStatus};

use crate::conn::{App, Home};
use crate::harness::config::MemConfig;
use crate::harness::fake_core::{Client, config_over};
use crate::pal::terminal_focused;
use crate::state::Bridge;

const FAKE: &str = "wsl:Fake";
const OFF: &str = "wsl:Off";
/// How the app names the native environment.
const OS: &str = NativeOs::CURRENT.name();

/// A home whose core finds `harnesses`.
fn home(harnesses: &[&str]) -> Home {
    let home = Home::new();
    home.harnesses(harnesses);
    home
}

/// The app over the environments `specs`, `wsl:Off` stopped among them when `distros`.
fn open(specs: Vec<EnvSpec>) -> App {
    open_over(MemConfig::default(), specs)
}

/// [`open`] with `file` as the `config.toml`.
fn open_over(file: MemConfig, specs: Vec<EnvSpec>) -> App {
    let running = specs.iter().any(|spec| spec.id == FAKE);
    let distro = |name: &str, state| Distro {
        name: name.into(),
        state,
        guid: None,
    };
    let mut distros = vec![distro("Off", EnvState::Stopped)];
    if running {
        distros.insert(0, distro("Fake", EnvState::Connected));
    }
    let mut specs = specs;
    specs.push(EnvSpec {
        id: OFF.into(),
        name: "Off".into(),
        launch: None,
    });
    App::open_envs(specs, Some(config_over(file, distros)))
}

/// `native` with Claude Code and `wsl:Fake` with Codex and Pi, both connected.
fn two_envs() -> (App, Home, Home) {
    let mut native = home(&["claude"]);
    let mut fake = Home::beside(&native);
    fake.harnesses(&["codex", "pi"]);
    let mut app = open(vec![native.spec(), fake.spec_as(FAKE, "Fake")]);
    app.connected(&mut native);
    app.wait("the second environment", |a| {
        let envs = a.read(|r, cx| r.rail_envs(cx));
        envs.iter()
            .any(|env| env.id == FAKE && env.state == EnvState::Connected)
    });
    fake.pids.push(client(&fake).pid);
    (app, native, fake)
}

/// A link of its own to the core of `home`.
fn client(home: &Home) -> Client {
    let launch = home.spec().launch.expect("a launch");
    Client::open(&launch, home.state().join("core.log"))
}

/// What the setup wrote into `home`: every file in the harness config dirs and the skill roots.
fn written(home: &Home) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut open = vec![home.root.join("providers"), home.root.join("skills")];
    while let Some(dir) = open.pop() {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                open.push(path)
            } else {
                files.push(path)
            }
        }
    }
    files
}

fn asks(app: &mut App) -> bool {
    app.read(|r, cx| r.dialog(cx).is_some_and(|d| matches!(d.action, Action::Agents(_))))
}

/// The question is due, asked or not.
fn wait_due(app: &mut App) {
    app.wait("what the core knows", |a| {
        a.read(|r, cx| matches!(r.setup_offer(cx), Some(Offer::Question { hooks: true })))
    });
}

fn wait_question(app: &mut App) {
    app.wait("the question", asks);
}

/// The state of every row of the open page's section `env`, once nothing is in flight.
fn page_states(app: &mut App, env: &str) -> Vec<(String, SetupState)> {
    let mut states = Vec::new();
    app.wait("the page's rows", |a| {
        let Some(page) = a.read(|r, cx| r.skills_page(cx)) else {
            return false;
        };
        let section = page.sections().iter().find(|s| s.env == env).expect("a section");
        let Body::Rows(rows) = &section.body else { return false };
        states = rows.iter().map(|row| (row.key.clone(), row.state)).collect();
        !page.running() && rows.iter().all(|row| !row.busy)
    });
    states
}

fn run(app: &mut App, action: &'static str) {
    let (root, window) = (app.root.clone(), app.driver.window);
    app.driver
        .cx
        .update_window(window, |_, window, cx| {
            root.update(cx, |r: &mut RootView, cx| {
                assert!(r.hand(cx).run_action(action, window, cx), "{action}")
            })
        })
        .expect("window");
    app.driver.cx.run_until_parked();
}

fn notice(app: &mut App) -> String {
    app.read(|r, _| r.notice().map(|n| n.text.clone())).unwrap_or_default()
}

/// The app is gone and starts again over the same cores.
fn reopened(app: App, native: &mut Home, fake: Option<&Home>) -> App {
    drop(app);
    let mut specs = vec![native.spec()];
    specs.extend(fake.map(|home| home.spec_as(FAKE, "Fake")));
    let mut app = open(specs);
    app.connected(native);
    app
}

/// Waits until the cores of `homes` were answered and have nothing more to offer.
fn settled(homes: &[&Home]) {
    let start = Instant::now();
    for home in homes {
        let mut core = client(home);
        loop {
            let status: SetupStatus = serde_json::from_value(core.call("setup.status", json!({}))).expect("a status");
            if status.answered && status.offered().is_empty() {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(20), "not answered: {status:?}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// Nothing is asked and nothing offered, although the cores of `homes` have told. A core answers in order, so its answer
/// here means that the app's own, older request is answered too; the frames after it would show the question.
fn quiet(app: &mut App, homes: &[&Home]) {
    settled(homes);
    for _ in 0..10 {
        app.driver.cx.run_until_parked();
        app.driver.capture();
        assert!(!asks(app));
        assert_eq!(app.read(|r, cx| r.setup_offer(cx)), None);
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// AC-PANEL-48: one agreement for all of them, nothing written before it; AC-PANEL-51: then both connected
/// environments are set up, the stopped one stays stopped, and one line says so.
#[test]
fn ac_panel_48_51_install_all_answers_for_every_connected_environment() {
    let (mut app, mut native, fake) = two_envs();
    wait_question(&mut app);
    let dump = app.driver.text_dump();
    for word in ["Set up your agents?", "Set up all", "Choose", "Not now"] {
        assert!(dump.has(word), "{word}");
    }
    assert_eq!(
        (written(&native), written(&fake)),
        (vec![], vec![]),
        "nothing before the answer"
    );
    app.driver.click("dialog.btn:action");
    app.wait("the summary", |a| notice(a).starts_with("Set up "));
    let text = notice(&mut app);
    let want = format!("Set up Claude Code in {OS}, Codex in Fake, Pi in Fake. Skipped: Off (stopped).");
    assert_eq!(text, want);
    assert!(!written(&native).is_empty() && !written(&fake).is_empty());
    run(&mut app, "skills.open");
    assert_eq!(
        page_states(&mut app, "native"),
        [("claude".into(), SetupState::Installed)]
    );
    let both = [
        ("codex".into(), SetupState::Installed),
        ("pi".into(), SetupState::Installed),
    ];
    assert_eq!(page_states(&mut app, FAKE), both);
    let mut app = reopened(app, &mut native, Some(&fake));
    quiet(&mut app, &[&native, &fake]);
}

/// AC-PANEL-48: `Not now` writes nothing, in no environment, and is final; the page is still the way to it.
#[test]
fn ac_panel_48_not_now_is_final() {
    let (mut app, mut native, fake) = two_envs();
    wait_question(&mut app);
    app.driver.keys("escape");
    assert!(!asks(&mut app));
    settled(&[&native, &fake]);
    let mut app = reopened(app, &mut native, Some(&fake));
    quiet(&mut app, &[&native, &fake]);
    native.restart_core();
    app.wait("the next core", |a| {
        a.read(|r, _| r.core_pid())
            .is_some_and(|pid| Some(&pid) != native.pids.last())
    });
    app.connected(&mut native);
    quiet(&mut app, &[&native, &fake]);
    assert_eq!((written(&native), written(&fake)), (vec![], vec![]));
    run(&mut app, "agents.install_all");
    app.wait("the summary", |a| notice(a).starts_with("Set up "));
    assert!(!written(&native).is_empty() && !written(&fake).is_empty());
}

/// AC-PANEL-48: `Choose`, which a stray Enter takes too, opens the page and writes nothing; one row is set up there.
#[test]
fn ac_panel_48_choose_opens_the_page() {
    let mut native = home(&["claude", "codex"]);
    let mut app = open(vec![native.spec()]);
    app.connected(&mut native);
    wait_question(&mut app);
    app.driver.keys("enter");
    use SetupState::{Installed, NotInstalled};
    let rows = |claude, codex| [("claude".to_owned(), claude), ("codex".to_owned(), codex)];
    assert_eq!(page_states(&mut app, "native"), rows(NotInstalled, NotInstalled));
    assert_eq!(written(&native), Vec::<PathBuf>::new());
    app.driver.click("skills.row.action:native:codex");
    assert_eq!(page_states(&mut app, "native"), rows(NotInstalled, Installed));
    // Closed and opened again, and in the next app: no question about the one that was left out.
    app.driver.keys("escape");
    quiet(&mut app, &[&native]);
    let mut app = reopened(app, &mut native, None);
    quiet(&mut app, &[&native]);
    // AC-PANEL-51: from the page, its own line says what was done.
    run(&mut app, "skills.open");
    page_states(&mut app, "native");
    app.driver.click("skills.install_all");
    assert_eq!(page_states(&mut app, "native"), rows(Installed, Installed));
    let summary = app.read(|r, cx| r.skills_page(cx).and_then(|page| page.summary().map(str::to_owned)));
    assert_eq!(
        summary.as_deref(),
        Some(format!("Set up Claude Code in {OS}. Skipped: Off (stopped).").as_str())
    );
    assert_eq!(notice(&mut app), "");
}

/// The page's line about the last "Set up all", as it is drawn.
fn summary(app: &mut App) -> Option<String> {
    let drawn = app.driver.capture().has_id("skills.summary");
    let summary = app.read(|r, cx| r.skills_page(cx).and_then(|page| page.summary().map(str::to_owned)));
    assert_eq!(drawn, summary.is_some());
    summary
}

/// Takes the setup of `harness` away on the open page and lets `Set up all` bring it back; what that says.
fn set_up_again(app: &mut App, harness: &str) -> Option<String> {
    app.driver.click(&format!("skills.row.action:native:{harness}"));
    app.wait("the removal", |a| {
        page_states(a, "native").contains(&(harness.to_owned(), SetupState::NotInstalled))
    });
    app.driver.capture();
    app.driver.click("skills.install_all");
    page_states(app, "native");
    summary(app)
}

/// Short of `motion.setup_summary_ms` by more than a motion, whose frames the capture before it may have delivered.
const ALMOST: Duration = Duration::from_millis(5600);
const REST: Duration = Duration::from_millis(500);

/// AC-PANEL-51, AC-BUD-01: what a "Set up all" did goes by itself after `motion.setup_summary_ms` when nothing is left to
/// act on, in the bar and on the page; no timer outlives it.
#[test]
fn ac_panel_51_a_success_goes_by_itself() {
    let mut native = home(&["claude", "codex"]);
    let mut app = App::open(&native);
    app.connected(&mut native);
    wait_question(&mut app);
    app.driver.click("dialog.btn:action");
    app.wait("the summary", |a| notice(a) == "Set up Claude Code, Codex.");
    assert!(app.driver.capture().has_id("term.notice"));
    app.driver.advance(ALMOST);
    assert!(app.driver.capture().has_id("term.notice"));
    app.driver.advance(REST);
    assert!(!app.driver.capture().has_id("term.notice"));

    run(&mut app, "skills.open");
    page_states(&mut app, "native");
    let done = Some("Set up Codex.".to_owned());
    let timed = |app: &mut App| app.read(|r, cx| r.times_summary(cx));
    assert_eq!(set_up_again(&mut app, "codex"), done);
    app.driver.advance(ALMOST);
    assert_eq!((summary(&mut app), timed(&mut app)), (done.clone(), true));
    app.driver.advance(REST);
    assert_eq!((summary(&mut app), timed(&mut app)), (None, false));
    // The next run has its own time, and the one before does not cut it short.
    assert_eq!(set_up_again(&mut app, "codex"), done);
    app.driver.advance(ALMOST);
    assert_eq!(set_up_again(&mut app, "codex"), done);
    app.driver.advance(ALMOST);
    assert_eq!(summary(&mut app), done);
    // Anything else started here takes it away at once.
    app.driver.click("skills.row.action:native:codex");
    assert_eq!((summary(&mut app), timed(&mut app)), (None, false));
    page_states(&mut app, "native");
    app.driver.click("skills.install_all");
    page_states(&mut app, "native");
    assert_eq!(summary(&mut app), done);
    app.driver.keys("escape");
    run(&mut app, "skills.open");
    page_states(&mut app, "native");
    assert_eq!((summary(&mut app), timed(&mut app)), (None, false));
    assert_eq!(notice(&mut app), "");
}

/// AC-PANEL-51: a failure or something skipped stays until something else is started or the page closes; in the bar until
/// it is dismissed.
#[test]
fn ac_panel_51_what_needs_the_user_stays() {
    const LONG: Duration = Duration::from_secs(600);
    let mut native = home(&["claude", "codex"]);
    let mut app = open(vec![native.spec()]);
    app.connected(&mut native);
    wait_question(&mut app);
    app.driver.click("dialog.btn:action");
    let skipped = format!("Set up Claude Code in {OS}, Codex in {OS}. Skipped: Off (stopped).");
    app.wait("the summary", |a| notice(a) == skipped);
    app.driver.capture();
    app.driver.advance(LONG);
    assert_eq!(notice(&mut app), skipped);
    app.driver.capture();
    app.driver.click("term.notice.action:Dismiss");
    assert_eq!(notice(&mut app), "");

    run(&mut app, "skills.open");
    page_states(&mut app, "native");
    app.driver.click("skills.row.action:native:claude");
    page_states(&mut app, "native");
    // Its hook has no place any more.
    let settings = native.root.join("providers/claude/settings.json");
    std::fs::write(&settings, "{").expect("a broken file");
    app.driver.capture();
    app.driver.click("skills.install_all");
    page_states(&mut app, "native");
    let failed = summary(&mut app).expect("a summary");
    assert!(failed.contains("Failed: Claude Code in "), "{failed}");
    app.driver.advance(LONG);
    assert_eq!(summary(&mut app).as_ref(), Some(&failed));
    // A new run replaces it.
    std::fs::write(&settings, "{}").expect("a good file");
    app.driver.capture();
    app.driver.click("skills.install_all");
    page_states(&mut app, "native");
    let skipped = format!("Set up Claude Code in {OS}. Skipped: Off (stopped).");
    assert_eq!(summary(&mut app), Some(skipped));
    app.driver.advance(LONG);
    assert!(summary(&mut app).is_some());
    app.driver.keys("escape");
    run(&mut app, "skills.open");
    page_states(&mut app, "native");
    assert_eq!((summary(&mut app), notice(&mut app)), (None, String::new()));
}

/// AC-PANEL-48: the open question says what its answer writes. Once `harness_hooks` changed under it nothing can be
/// answered to it, and the core's next status asks the one that holds now, from the start.
#[test]
fn ac_panel_48_the_open_question_follows_the_hook_setting() {
    let mut native = home(&["claude"]);
    let file = MemConfig::default();
    let mut app = open_over(file.clone(), vec![native.spec()]);
    app.connected(&mut native);
    wait_question(&mut app);
    for (text, body) in [("[resume]\nharness_hooks = false\n", BODY_NO_HOOKS), ("", BODY)] {
        app.driver.keys("tab");
        assert_ne!(app.driver.capture().focus(), Some("dialog.btn:alternate"));
        file.put(text);
        run(&mut app, "config.reload");
        let old = app.read(|r, cx| r.dialog(cx).is_some_and(|dialog| dialog.body != body));
        assert!(!old, "the old question is still open");
        assert_eq!(written(&native), Vec::<PathBuf>::new());
        app.wait(&format!("the question to say {body:?}"), |a| {
            a.read(|r, cx| r.dialog(cx).is_some_and(|dialog| dialog.body == body))
        });
        assert_eq!(app.driver.capture().focus(), Some("dialog.btn:alternate"));
    }
}

/// AC-PANEL-48, AC-PANEL-49: an environment that was answered for joins under the open question. That one goes, answered
/// by nobody, and the bar offers what is left.
#[test]
fn ac_panel_48_49_the_question_gives_way_to_the_bar() {
    let mut native = home(&["claude"]);
    let fake = Home::beside(&native);
    std::fs::create_dir_all(fake.state()).expect("a state dir");
    std::fs::write(fake.state().join("setup.json"), r#"{"version":1,"answer":"not_now"}"#).expect("setup.json");
    let late = Bridge::new();
    late.cut();
    let mut spec = fake.spec_as(FAKE, "Fake");
    spec.launch.as_mut().expect("a launch").program = late.path.clone();
    let mut app = open(vec![native.spec(), spec]);
    app.connected(&mut native);
    wait_question(&mut app);
    late.restore();
    app.wait("the bar", |a| {
        a.driver.advance(Duration::from_secs(1));
        a.driver.capture().has_id("term.setup")
    });
    assert!(!asks(&mut app));
    assert_eq!(written(&native), Vec::<PathBuf>::new());
    let status = client(&native).call("setup.status", json!({}));
    let status: SetupStatus = serde_json::from_value(status).expect("a status");
    assert_eq!((status.answered, status.offered()), (false, vec!["claude".to_owned()]));
}

/// AC-PANEL-48: it waits for what is open, and for a window.
#[test]
fn ac_panel_48_the_question_never_covers_an_overlay_and_waits_for_a_window() {
    let mut native = home(&["claude"]);
    let mut app = open(vec![native.spec()]);
    run(&mut app, "palette.open");
    app.connected(&mut native);
    wait_due(&mut app);
    app.driver.capture();
    assert!(!asks(&mut app));
    app.driver.keys("escape");
    wait_question(&mut app);
    drop(app);
    // It waits for the Edit modal as well, which here outlives the settings page under it.
    native.cli(&["core", "stop"], &[]);
    crate::conn::add_work_project(&native.env());
    native.cli(&["core", "stop"], &[]);
    let mut app = open(vec![native.spec()]);
    run(&mut app, "settings.open");
    app.connected(&mut native);
    wait_due(&mut app);
    app.wait("the project", |app| app.read(crate::conn::has_worktree));
    run(&mut app, "worktree.rename");
    app.driver.cx.update(|cx| {
        let page = app.root.read(cx).settings().cloned().expect("the page");
        page.update(cx, |_, cx| cx.emit(SettingsEvent::Close));
    });
    app.driver.cx.run_until_parked();
    assert!(app.read(|r, _| r.edit_modal().is_some() && r.settings().is_none()));
    app.driver.capture();
    assert!(!asks(&mut app));
    app.driver.keys("escape");
    assert!(app.read(|r, _| r.edit_modal().is_none()));
    assert!(asks(&mut app), "at once, not with what the core tells next");
    drop(app);
    // The settings page is no overlay, and the question waits for it all the same. The core is stopped first: one that
    // runs could answer, and the question open, before the page does.
    native.cli(&["core", "stop"], &[]);
    let mut app = open(vec![native.spec()]);
    run(&mut app, "settings.open");
    app.connected(&mut native);
    wait_due(&mut app);
    app.driver.capture();
    assert!(!asks(&mut app) && app.read(|r, _| r.settings().is_some()));
    app.driver.keys("escape");
    wait_question(&mut app);
    // Settings chosen in the tray close it unanswered (AC-TRAY-30); it comes back after them.
    let (root, window) = (app.root.clone(), app.driver.window);
    app.driver
        .cx
        .update_window(window, |_, window, cx| {
            root.update(cx, |r, cx| r.run_errand(Errand::Settings, window, cx))
        })
        .expect("window");
    app.driver.cx.run_until_parked();
    assert!(!asks(&mut app) && app.read(|r, _| r.settings().is_some()));
    app.driver.keys("escape");
    wait_question(&mut app);
    // The app starts in the tray: the core is read, and nothing is asked until a window shows.
    drop(app);
    let mut app = open(vec![native.spec()]);
    let (root, window) = (app.root.clone(), app.driver.window);
    app.driver.cx.update(|cx| root.update(cx, |r, cx| r.detach_window(cx)));
    wait_due(&mut app);
    assert!(!asks(&mut app));
    assert_eq!(written(&native), Vec::<PathBuf>::new());
    app.driver
        .cx
        .update_window(window, |_, window, cx| {
            root.update(cx, |r, cx| r.attach_window(window, cx))
        })
        .expect("window");
    app.driver.cx.run_until_parked();
    wait_question(&mut app);
}

/// AC-STATE-27: the news of an update and the question never cover each other; what came second waits.
#[test]
fn ac_state_27_the_question_and_the_news_take_turns() {
    let release = |version: &str| Release {
        version: Version::parse(version).expect("a version"),
        in_short: vec!["It starts faster.".into()],
    };
    let news = |app: &mut App| {
        let jobs = UpdateJobs {
            check: Arc::new(move |_| {
                Ok(Checked::Listed(Answer {
                    newer: None,
                    running: Some(release("0.1.0-alpha.3")),
                }))
            }),
            fetch: Arc::new(|_| Err("not in this test".into())),
            install: Arc::new(|()| Err("not in this test".into())),
        };
        let root = app.root.clone();
        app.driver.cx.update(|cx| {
            root.update(cx, |r, cx| {
                r.remember_seen_version("0.1.0-alpha.2");
                r.start_updates(release("0.1.0-alpha.3").version, true, None, jobs, cx);
            })
        });
    };
    let card = |app: &mut App| app.read(|r, _| r.update_card().is_some());
    let mut native = home(&["claude"]);
    // The news come first.
    let mut app = open(vec![native.spec()]);
    news(&mut app);
    app.wait("the news", card);
    app.connected(&mut native);
    wait_due(&mut app);
    assert!(!asks(&mut app), "the question covers the news");
    app.driver.capture();
    app.driver.click("update.action");
    wait_question(&mut app);
    assert!(!card(&mut app));
    drop(app);
    // The question comes first.
    let mut app = open(vec![native.spec()]);
    wait_question(&mut app);
    news(&mut app);
    app.wait("the check", |a| a.read(|r, _| r.update_unseen()));
    assert!(!card(&mut app) && asks(&mut app), "the news cover the question");
    app.driver.capture();
    app.driver.keys("escape");
    app.wait("the news after the answer", card);
}

/// AC-PANEL-49: an environment that comes after the answer gets a bar, which takes no focus; its `Not now` holds.
#[test]
fn ac_panel_49_a_later_environment_gets_a_bar() {
    let mut native = home(&["claude"]);
    let mut app = open(vec![native.spec()]);
    app.connected(&mut native);
    wait_question(&mut app);
    app.driver.click("dialog.btn:action");
    app.wait("the summary", |a| notice(a).starts_with("Set up "));
    app.new_tab_by_and_run("ctrl-shift-1", "echo first", "first");

    let mut fake = Home::beside(&native);
    fake.harnesses(&["pi"]);
    let mut app = reopened(app, &mut native, Some(&fake));
    fake.pids.push(client(&fake).pid);
    app.wait("the bar", |a| a.driver.capture().has_id("term.setup"));
    assert!(!asks(&mut app));
    let lines = app.driver.text_dump().strings();
    let offer = lines
        .iter()
        .any(|line| line.starts_with("Not set up yet: Pi in Fake. "));
    assert!(offer, "{lines:?}");
    assert!(terminal_focused(&mut app.driver));
    app.driver.click("term.setup.action:Set up all");
    app.wait("the summary", |a| notice(a) == "Set up Pi in Fake.");
    assert!(!app.driver.capture().has_id("term.setup"));
    assert!(!written(&fake).is_empty());

    // Another harness appears there later: offered once more, and declined for good.
    fake.harnesses(&["pi", "omp"]);
    fake.restart_core();
    let mut app = reopened(app, &mut native, Some(&fake));
    fake.pids.push(client(&fake).pid);
    app.wait("the bar", |a| a.driver.capture().has_id("term.setup"));
    app.driver.click("term.setup.action:Not now");
    assert!(!app.driver.capture().has_id("term.setup"));
    settled(&[&fake]);
    let mut app = reopened(app, &mut native, Some(&fake));
    quiet(&mut app, &[&native, &fake]);
}

/// AC-TRAY-32: the tray's row leads to the question it names also while this one is open. It closes answered by nobody, waits
/// while the other one does, and comes back after its answer.
#[test]
fn ac_tray_32_the_update_question_comes_before_the_setups() {
    let mut native = home(&["claude"]);
    let mut app = open(vec![native.spec()]);
    app.connected(&mut native);
    wait_question(&mut app);
    let (root, window) = (app.root.clone(), app.driver.window);
    // As the core tells that sessions of Claude Code wait, and that it still reads (or has read) a version of Codex.
    let tell = |app: &mut App, codex: &str| {
        let round = |harness: &str, round: u64, phase: &str| json!({"harness": harness, "round": round, "name": harness, "phase": phase, "from": "1.0", "to": "1.1", "sessions": 1});
        let core = json!({"seq": 1_000_000, "ev": "core", "safe_mode": false, "persistence": "durable",
            "updates": [round("claude", 1, "asking"), round("codex", 2, codex)]});
        let event = Item::Msg(DaemonMsg::Event(serde_json::from_value(core).expect("a core event")));
        app.driver.cx.update(|cx| root.update(cx, |r, _| r.deliver(0, event)));
        app.driver.cx.run_until_parked();
    };
    let update = |app: &mut App| {
        app.read(|r, cx| {
            r.dialog(cx)
                .is_some_and(|d| matches!(d.action, Action::UpdateFirst { .. }))
        })
    };
    tell(&mut app, "checking");
    assert!(asks(&mut app), "nothing takes an open question away by itself");
    app.driver
        .cx
        .update_window(window, |_, window, cx| {
            root.update(cx, |r, cx| r.run_errand(Errand::Question, window, cx))
        })
        .expect("window");
    app.driver.cx.run_until_parked();
    assert_eq!((asks(&mut app), update(&mut app)), (false, false), "it waits for Codex");
    tell(&mut app, "asking");
    assert_eq!((asks(&mut app), update(&mut app)), (false, true));
    app.driver.keys("escape");
    assert!(!update(&mut app));
    wait_question(&mut app);
    assert_eq!(written(&native), Vec::<PathBuf>::new());
}
