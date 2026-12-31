//! What `ssh` asks, in the window (DECISIONS "Questions of a server's ssh"; AC-SSH-27 to AC-SSH-32): the root with a real
//! `zookeepr ssh-ask`, and in place of `ssh` the askpass program itself, which prints the answer it gets. The rules are
//! `vm/ask_tests.rs`'s, the way through a real `ssh` is in `zookeepr`'s `tests/ssh_ask.rs`.

use std::cell::{Cell, RefCell};
use std::process::Child;
use std::rc::Rc;

use gpui::{
    AppContext as _, Context, Entity, Focusable as _, IntoElement, ParentElement as _, Render, Styled as _, Window, div,
};
use serde_json::json;
use zookeepr_app::conn::env::EnvSpec;
use zookeepr_app::conn::{Item, Launch};
use zookeepr_app::ui::ask_dialog::AskView;
use zookeepr_app::ui::root::RootView;
use zookeepr_app::vm::ask::{Asks, ChangedHost, Sheet, Stop};
use zookeepr_app::vm::conn_state::Phase;
use zookeepr_proto::msg::DaemonMsg;

use crate::conn::{App, Home};
use crate::harness::render::{Driver, new_context};
use crate::harness::scenario::Fixture;
use crate::harness::{Backend, Spec, report, zookeepr_bin};

const BUILD: &str = "ssh:build";
const OTHER: &str = "ssh:other";
const PRINT: &str = "SHA256:p2QAMXNIC1TJYWeIOttrVc98/R1BUFWu3/LiyKgUfQM";

fn server(id: &str, name: &str) -> EnvSpec {
    EnvSpec {
        id: id.into(),
        name: name.into(),
        launch: None,
    }
}

/// Two servers without a connection, the first selected, and this computer.
fn open(home: &Home) -> App {
    App::open_envs(
        vec![server(BUILD, "Build box"), server(OTHER, "Other"), home.spec()],
        None,
    )
}

/// The askpass program as `ssh` starts it for `prompt`.
fn asking(prompt: &str) -> Launch {
    Launch {
        label: BUILD.into(),
        args: vec![prompt.into()],
        zookeepr: None,
        ..Launch::native(zookeepr_bin())
    }
}

fn update<R>(app: &mut App, f: impl FnOnce(&mut RootView, &mut Window, &mut Context<RootView>) -> R) -> R {
    let (root, window) = (app.root.clone(), app.driver.window);
    let done = app
        .driver
        .cx
        .update_window(window, |_, window, cx| root.update(cx, |root, cx| f(root, window, cx)));
    app.driver.cx.run_until_parked();
    done.expect("window open")
}

fn sheet(app: &mut App) -> Option<Sheet> {
    app.read(|r, cx| r.ask_view().map(|view| view.read(cx).sheet().clone()))
}

fn title(app: &mut App) -> Option<String> {
    sheet(app).map(|sheet| sheet.title)
}

fn wait_title(app: &mut App, title: &str) -> Sheet {
    app.wait(title, |a| self::title(a).as_deref() == Some(title));
    sheet(app).expect("open")
}

fn select(app: &mut App, env: &str) {
    update(app, |root, window, cx| root.show_env(env, window, cx));
}

/// More than one `ssh` for the environments, as the removal of a server starts one: the test runs the callers.
struct Job {
    launch: Rc<RefCell<Option<Launch>>>,
    cancelled: Rc<Cell<bool>>,
    env: usize,
}

impl Job {
    fn start(app: &mut App, env: usize) -> Job {
        let job = Job {
            launch: Rc::default(),
            cancelled: Rc::default(),
            env,
        };
        let (launch, cancelled) = (job.launch.clone(), job.cancelled.clone());
        update(app, |root, _, cx| {
            root.with_questions(
                env,
                asking(""),
                move |_, _, _| cancelled.set(true),
                move |_, ready, _| *launch.borrow_mut() = Some(ready),
                cx,
            )
        });
        app.wait("the listener", |_| job.launch.borrow().is_some());
        job
    }

    fn ask(&self, prompt: &str) -> Child {
        let mut launch = self.launch.borrow().clone().expect("started");
        launch.args = vec![prompt.into()];
        launch.command().spawn().expect("ask")
    }

    fn end(&self, app: &mut App) {
        let env = self.env;
        update(app, |root, _, cx| root.end_questions(env, cx));
    }
}

/// What the caller got: its exit code and what it printed.
fn got(caller: Child) -> (Option<i32>, String) {
    let out = caller.wait_with_output().expect("the caller");
    (out.status.code(), String::from_utf8_lossy(&out.stdout).into_owned())
}

/// AC-SSH-27: typed, masked, sent once by Enter; a second time says that it was wrong; nothing of it is in what the
/// app tells about itself.
#[test]
fn a_password_goes_from_the_field_to_who_asked() {
    let home = Home::new();
    let mut app = open(&home);
    let job = Job::start(&mut app, 0);
    let first = job.ask("dev@build's password: ");
    let asked = wait_title(&mut app, "Build box asks:");
    assert_eq!(asked.quote.as_deref(), Some("dev@build's password:"));
    assert!(!asked.again);
    app.driver.keys("enter");
    assert!(sheet(&mut app).is_some(), "nothing typed yet");
    // A global chord does nothing over it, and a space is a character.
    // A double click takes all of a text that is hidden, with the keyboard in it before or not.
    for keys in ["", "tab"] {
        app.driver.type_text("wrong one").keys(keys);
        app.driver.double_click("ask.field");
    }
    app.driver.type_text("hunter 2").keys("ctrl-shift-p");
    assert!(app.read(|r, _| r.palette().is_none()));
    let facts = app.read(|r, cx| {
        format!(
            "{:?}{:?}",
            r.ask_view().map(|v| v.read(cx).sheet().clone()),
            r.ui_state()
        )
    });
    assert!(!facts.contains("hunter"), "{facts}");
    app.driver.keys("enter");
    assert_eq!(got(first), (Some(0), "hunter 2\n".into()));
    assert!(sheet(&mut app).is_none());

    let second = job.ask("dev@build's password: ");
    assert!(wait_title(&mut app, "Build box asks:").again);
    app.driver.type_text("right").keys("tab tab enter");
    assert_eq!(got(second), (Some(0), "right\n".into()), "by the button");
    job.end(&mut app);
}

/// AC-SSH-28: the host in facts, the focus on Cancel, and the fingerprint as the answer.
#[test]
fn trusting_a_host_is_a_choice_of_its_own() {
    let home = Home::new();
    let mut app = open(&home);
    let job = Job::start(&mut app, 0);
    let prompt = unknown_host();
    let caller = job.ask(&prompt);
    let asked = wait_title(&mut app, "Is this the right server?");
    assert!(asked.facts.contains(&("Fingerprint", PRINT.to_owned())));
    assert_eq!(
        app.read(|r, cx| r.ask_view().map(|v| v.read(cx).stop())),
        Some(Stop::Cancel)
    );
    app.driver.click("ask.btn:confirm");
    assert_eq!(got(caller), (Some(0), format!("{PRINT}\n")));

    let caller = job.ask(&prompt);
    wait_title(&mut app, "Is this the right server?");
    app.driver.keys("enter");
    assert!(job.cancelled.get(), "Enter does not trust");
    job.end(&mut app);
    assert_eq!(got(caller), (Some(1), String::new()));
}

/// Several servers ask at once: each question shows with its own server, and its answer goes there.
#[test]
fn each_server_asks_on_its_own_page() {
    let home = Home::new();
    let mut app = open(&home);
    let (build, other) = (Job::start(&mut app, 0), Job::start(&mut app, 1));
    let of_other = other.ask("(dev@other) Code: ");
    let of_build = build.ask("dev@build's password: ");
    wait_title(&mut app, "Build box asks:");
    app.driver.type_text("half");
    app.driver.advance(std::time::Duration::from_secs(2));
    select(&mut app, OTHER);
    wait_title(&mut app, "Other asks:");
    app.driver.type_text("123456").keys("enter");
    assert_eq!(got(of_other), (Some(0), "123456\n".into()));
    assert!(
        sheet(&mut app).is_none(),
        "the other server's question is not shown here"
    );
    app.driver.advance(std::time::Duration::from_secs(2));
    select(&mut app, BUILD);
    wait_title(&mut app, "Build box asks:");
    app.driver.type_text("whole").keys("enter");
    assert_eq!(got(of_build), (Some(0), "whole\n".into()), "an empty field again");
    build.end(&mut app);
    other.end(&mut app);
}

/// AC-SSH-34: `ssh`'s question is this computer's. Nothing the core of the same server sends closes it, opens something
/// over it or gets the keys.
#[test]
fn nothing_a_server_sends_touches_the_question() {
    let home = Home::new();
    let mut core = Home::beside(&home);
    let specs = vec![core.spec_as(BUILD, "Build box"), home.spec()];
    let mut app = App::open_envs(specs, None);
    app.connected(&mut core);
    app.in_project();
    app.new_tab_and_run("echo mine", "mine");
    app.wait("the lists", |a| {
        a.read(|r, _| !r.requests_pending() && !r.inbox_pending())
    });
    let tab = app.read(|r, _| r.active_tab().map(str::to_owned));
    let job = Job::start(&mut app, 0);
    app.driver.advance(std::time::Duration::from_secs(2));
    let caller = job.ask("dev@build's password: ");
    wait_title(&mut app, "Build box asks:");
    app.driver.type_text("half");
    let work = crate::conn::add_work_project(&core.env());
    let asked = app.cli(&core, &["terminal", "new", "--focus", "--cwd", &work]);
    let other = asked["id"].as_str().expect("an id").to_owned();
    app.wait("the mark", |a| a.read(|r, _| r.is_marked(0, &other)));
    let round = json!([{"harness": "claude", "round": 1, "name": "Claude Code", "phase": "asking", "sessions": 1}]);
    let events = [
        json!({"ev": "app.activate", "seq": 1, "terminal": other}),
        json!({"ev": "core", "seq": 1, "safe_mode": true, "persistence": "degraded", "updates": round,
            "warnings": ["logout_ends_terminals"]}),
    ];
    for event in events {
        let event = Item::Msg(DaemonMsg::Event(serde_json::from_value(event).expect("an event")));
        update(&mut app, |root, _, _| root.deliver(0, event));
    }
    assert_eq!(title(&mut app).as_deref(), Some("Build box asks:"));
    assert!(app.read(|r, cx| r.dialog(cx).is_none()));
    assert_eq!(app.read(|r, _| r.active_tab().map(str::to_owned)), tab);
    app.driver.type_text(" more").keys("enter");
    assert_eq!(got(caller), (Some(0), "half more\n".into()));
    job.end(&mut app);
}

/// A question that opens by itself waits until he does not type, and then takes what he types.
#[test]
fn a_question_waits_for_the_end_of_a_sentence() {
    let home = Home::new();
    let mut core = Home::beside(&home);
    let mut app = App::open_envs(vec![core.spec_as(BUILD, "Build box"), home.spec()], None);
    app.connected(&mut core);
    app.new_tab_and_run("echo mine", "mine");
    let job = Job::start(&mut app, 0);
    app.driver.type_text("echo se");
    let caller = job.ask("dev@build's password: ");
    app.wait("the question to be known", |a| a.read(|r, _| r.is_asked()));
    app.driver.type_text("cond");
    assert_eq!(title(&mut app), None);
    app.driver.advance(std::time::Duration::from_millis(1_100));
    wait_title(&mut app, "Build box asks:");
    app.driver.type_text("right").keys("enter");
    assert_eq!(got(caller), (Some(0), "right\n".into()));
    app.wait("the whole word", |a| {
        a.screen().is_some_and(|s| s.contains("echo second"))
    });
    job.end(&mut app);
}

/// Nor does anything on this computer: a command with `--focus` leaves the password where it is typed, and only marks
/// its tab.
#[test]
fn a_command_takes_no_key_of_a_password() {
    let home = Home::new();
    let mut core = Home::beside(&home);
    let mut app = App::open_envs(vec![core.spec_as("native", "Here"), server(BUILD, "Build box")], None);
    app.connected(&mut core);
    app.new_tab_and_run("echo mine", "mine");
    let tab = app.read(|r, _| r.active_tab().map(str::to_owned));
    app.driver.advance(std::time::Duration::from_secs(2));
    let job = Job::start(&mut app, 0);
    let caller = job.ask("dev@build's password: ");
    app.wait("the question", |a| title(a).is_some());
    app.driver.type_text("hun");
    let work = crate::conn::add_work_project(&core.env());
    let made = app.cli(&core, &["terminal", "new", "--focus", "--cwd", &work]);
    let other = made["id"].as_str().expect("an id").to_owned();
    app.wait("the mark", |a| a.read(|r, _| r.is_marked(0, &other)));
    app.driver.type_text("ter").advance(std::time::Duration::from_secs(2));
    assert!(title(&mut app).is_some());
    app.driver.type_text("2").keys("enter");
    assert_eq!(got(caller), (Some(0), "hunter2\n".into()));
    assert_eq!(app.read(|r, _| r.active_tab().map(str::to_owned)), tab);
    assert!(!app.screen().expect("the shell").contains("ter"));
    job.end(&mut app);
}

/// The connection dies while the user types: he is told, and what he types on goes nowhere.
#[test]
fn a_question_whose_connection_died_says_so() {
    let home = Home::new();
    let mut app = open(&home);
    let job = Job::start(&mut app, 0);
    let mut caller = job.ask("dev@build's password: ");
    wait_title(&mut app, "Build box asks:");
    app.driver.type_text("hun");
    caller.kill().expect("kill");
    caller.wait().expect("reap");
    let next = job.ask("(dev@build) Code: ");
    let over = wait_title(&mut app, "Build box is no longer waiting");
    assert!(over.field.is_none());
    app.driver.type_text("ter2").keys("enter");
    wait_title(&mut app, "Build box asks:");
    job.end(&mut app);
    assert_eq!(got(next), (Some(1), String::new()));
    wait_title(&mut app, "Build box is no longer waiting");
    app.driver.keys("escape");
    assert!(sheet(&mut app).is_none() && !job.cancelled.get());
}

/// The window closed to the tray: the question waits, and shows in the next window.
#[test]
fn a_question_waits_for_the_window() {
    let home = Home::new();
    let mut app = open(&home);
    let job = Job::start(&mut app, 0);
    let caller = job.ask("dev@build's password: ");
    wait_title(&mut app, "Build box asks:");
    update(&mut app, |root, _, cx| root.detach_window(cx));
    assert!(sheet(&mut app).is_none());
    update(&mut app, |root, window, cx| root.attach_window(window, cx));
    wait_title(&mut app, "Build box asks:");
    app.driver.type_text("x").keys("enter");
    assert_eq!(got(caller), (Some(0), "x\n".into()));
    job.end(&mut app);
}

/// The server's own link: it asks only in this attempt, Cancel ends it for good, and the next attempt has the plain launch.
#[test]
fn cancel_ends_the_link_and_nothing_is_tried_again() {
    let home = Home::new();
    // By itself it only fails, as `BatchMode` does.
    let mut build = server(BUILD, "Build box");
    build.launch = Some(asking("no question"));
    let mut app = App::open_envs(vec![build, home.spec()], None);
    app.wait("the first failure", |a| {
        matches!(a.phase(), Some(Phase::Disconnected { .. }))
    });
    update(&mut app, |root, _, cx| {
        root.connect_asking(0, asking("dev@build's password: "), cx)
    });
    wait_title(&mut app, "Build box asks:");
    assert_eq!(
        app.read(|r, _| r.bridge_pids().iter().filter(|(id, _)| id == BUILD).count()),
        1
    );
    app.driver.click("ask.btn:cancel");
    app.wait("the link's end", |a| {
        a.read(|r, _| r.bridge_pids().iter().all(|(id, _)| id != BUILD))
    });
    assert!(sheet(&mut app).is_none());
    // Nothing was sent, so nothing was refused.
    let said = app.driver.text_dump();
    assert!(said.has("Build box needs you to sign in."), "{:?}", said.strings());
    assert!(matches!(app.phase(), Some(Phase::Disconnected { .. })));
    app.driver.advance(std::time::Duration::from_secs(120));
    assert!(
        app.read(|r, _| r.bridge_pids().iter().all(|(id, _)| id != BUILD)),
        "tried again"
    );

    // An `ssh` that ends by itself ends the question.
    update(&mut app, |root, _, cx| {
        root.connect_asking(0, asking("dev@build's password: "), cx)
    });
    wait_title(&mut app, "Build box asks:");
    app.driver.type_text("x").keys("enter");
    app.wait("the link's end", |a| {
        a.read(|r, _| r.bridge_pids().iter().all(|(id, _)| id != BUILD))
    });
    assert!(sheet(&mut app).is_none());
}

/// The app's own connection to the test bed's `sshd`, each question answered in the window.
#[cfg(target_os = "linux")]
mod with_ssh {
    use zookeepr_app::conn::{Before, bin_name};
    use zookeepr_app::vm::server::{Destination, End, Server};
    use zookeepr_proto::model::ServerKey;
    use zookeepr_testkit::sshd::HOST;
    use zookeepr_testkit::{Sshd, skip_without};

    use super::*;

    fn launch(sshd: &Sshd, home: &Home) -> Launch {
        let server = Server {
            key: ServerKey::new("build").expect("a key"),
            destination: Destination::new(HOST).expect("a destination"),
            name: Some("Build box".into()),
        };
        // No program of ours: the sign-in works, and nothing is installed.
        let bundle = home.root.join(bin_name());
        std::fs::write(&bundle, "no program").expect("write the bundle");
        let mut launch = Launch::server(&server, true);
        launch.program = sshd.client_dir().join("ssh");
        match launch.deploy.as_mut() {
            Some(Before::Server(ssh)) => ssh.bundle = bundle,
            other => panic!("a server's launch: {other:?}"),
        }
        launch
    }

    fn connect(app: &mut App, sshd: &Sshd, home: &Home) {
        let launch = launch(sshd, home);
        update(app, |root, _, cx| root.connect_asking(0, launch, cx));
    }

    fn end(app: &mut App) -> End {
        let mut end = None;
        app.wait("the end of the link", |a| {
            end = a.read(|r, _| r.end().cloned());
            end.is_some()
        });
        end.expect("waited for")
    }

    /// AC-SSH-27, AC-SSH-28, AC-SSH-29.
    #[test]
    fn the_window_answers_a_real_sign_in() {
        let sshd = match Sshd::start() {
            Ok(sshd) => sshd,
            Err(why) => return skip_without("sshd", &why),
        };
        let home = Home::new();
        let mut app = open(&home);
        sshd.forget_host();
        sshd.lock_key("open sesame");

        connect(&mut app, &sshd, &home);
        wait_title(&mut app, "Is this the right server?");
        app.driver.keys("escape");
        assert_eq!(end(&mut app), End::UnknownHost);

        connect(&mut app, &sshd, &home);
        let asked = wait_title(&mut app, "Is this the right server?");
        assert!(asked.facts.contains(&("Fingerprint", sshd.fingerprint())), "{asked:?}");
        app.driver.keys("tab enter");
        wait_title(&mut app, "Passphrase of your SSH key");
        app.driver.type_text("wrong").keys("enter");
        app.wait("the question again", |a| sheet(a).is_some_and(|sheet| sheet.again));
        app.driver.type_text("open sesame").keys("enter");
        // AC-SSH-104: signed in, zookeepr is not there, and nothing is before the yes.
        let title = "Set up zookeepr on Build box?";
        app.wait(title, |a| {
            a.read(|r, cx| r.dialog(cx).is_some_and(|dialog| dialog.title == title))
        });
        assert!(sheet(&mut app).is_none());
        assert!(!sshd.home().join(".local/share/zookeepr").exists());
        app.driver.capture();
        app.driver.click("dialog.btn:action");
        let end_of_it = end(&mut app);
        assert!(matches!(end_of_it, End::NotInstalled(_)), "signed in: {end_of_it:?}");
        assert!(sheet(&mut app).is_none());

        connect(&mut app, &sshd, &home);
        wait_title(&mut app, "Passphrase of your SSH key");
        app.driver.keys("escape");
        assert_eq!(end(&mut app), End::SignIn);

        sshd.change_host_key();
        connect(&mut app, &sshd, &home);
        let changed = wait_title(&mut app, "The identity of Build box has changed");
        assert_eq!(changed.facts, [("Reported fingerprint", sshd.fingerprint())]);
        app.driver.keys("shift-tab enter");
        let copied = app
            .driver
            .cx
            .update(|cx| cx.read_from_clipboard())
            .and_then(|item| item.text());
        assert_eq!(copied, changed.command);
        app.driver.keys("escape");
        assert!(sheet(&mut app).is_none());
        update(&mut app, |root, _, cx| root.show_changed_host(0, cx));
        assert_eq!(sheet(&mut app), Some(changed), "again, on request");
    }
}

fn unknown_host() -> String {
    format!(
        "The authenticity of host 'build.example (192.0.2.17)' can't be established.\nED25519 key fingerprint is {PRINT}.\n\
         This key is not known by any other names.\nAre you sure you want to continue connecting (yes/no/[fingerprint])? "
    )
}

/// Each kind of sheet, by the name of its picture.
fn sheets() -> Vec<(&'static str, Sheet)> {
    let of = |prompts: &[&str]| {
        let mut asks = Asks::new("Build box");
        for (id, prompt) in prompts.iter().enumerate() {
            let id = id as u64;
            asks.asked(id, prompt, None);
            if id as usize + 1 < prompts.len() {
                asks.answer(id, zookeepr_proto::ssh_ask::Secret::new("x".into()));
            }
        }
        asks.sheet().expect("a sheet").1
    };
    let password = "dev@build.example's password: ";
    let mut changed = Asks::new("Build box");
    changed.host_changed(ChangedHost {
        fingerprint: Some(PRINT.into()),
        forget: Some("ssh-keygen -R build.example".into()),
    });
    let mut over = Asks::new("Build box");
    over.asked(1, password, None);
    over.shown();
    over.ended();
    vec![
        ("password", of(&[password])),
        ("password-again", of(&[password, password])),
        (
            "passphrase",
            of(&["Enter passphrase for key '/home/dev/.ssh/id_ed25519': "]),
        ),
        (
            "server-text",
            of(&[
                "(dev@build.example) Duo two-factor login for dev\n\nEnter a passcode or select one of the following options:\n\n 1. Duo Push to XXX-1234\n\nPasscode or option (1-1): ",
            ]),
        ),
        ("unknown-host", of(&[&unknown_host()])),
        ("changed-host", changed.sheet().expect("a sheet").1),
        ("over", over.sheet().expect("a sheet").1),
    ]
}

struct Host(Entity<AskView>);

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().bg(zookeepr_app::ui::theme::BG).child(self.0.clone())
    }
}

fn draw(name: &str, sheet: Sheet, size: (f32, f32)) -> Driver {
    let backend = Backend::selected();
    let (mut cx, missing) = new_context(backend);
    let notifies = Rc::new(Cell::new(0));
    let window = Driver::open_view(&mut cx, size, notifies.clone(), |window, cx| {
        let view = cx.new(|cx| AskView::new(sheet, cx));
        window.focus(&view.focus_handle(cx), cx);
        cx.new(|_| Host(view))
    });
    let fixture = Fixture {
        id: format!("ask-{name}"),
        available: "M1".into(),
        base: None,
        scene: "ask".into(),
        size: Some([size.0, size.1]),
        scales: vec![1.0],
        clock: String::new(),
        config: String::new(),
        step: Vec::new(),
    };
    Driver::from_parts(cx, window, backend, &fixture, 1.0, size, missing, notifies)
}

fn metric(table: &str, key: &str) -> f32 {
    let value = &Spec::get().raw["metrics"][table][key];
    value.as_integer().unwrap_or_else(|| panic!("{table}.{key}")) as f32
}

/// AC-MODAL-42: the size and edges of the other dialogs, also in the smallest window; AC-SSH-29: a changed host has no
/// button to accept it. Pictures: `target/ui-shots`.
#[test]
fn ac_modal_42_every_question_fits() {
    let min = |key: &str| Spec::get().raw["metrics"]["window"][key].as_integer().expect(key) as f32;
    let small = (min("min_width"), min("min_height"));
    for (name, sheet) in sheets() {
        for size in [(1280.0, 800.0), small] {
            let picture = if size == small {
                format!("{name}-small")
            } else {
                name.to_owned()
            };
            let mut driver = draw(&picture, sheet.clone(), size);
            let shot = driver.capture();
            shot.save(&report::shots_dir());
            let edge = metric("dialog", "edge");
            let ask = shot.bounds_of("ask");
            assert_eq!(ask.w, metric("dialog", "width").min(size.0 - 2.0 * edge), "{picture}");
            assert!(ask.y >= edge && ask.bottom() <= size.1 - edge, "{picture}: {ask:?}");
            for part in ["ask.title", "ask.btn:cancel"] {
                shot.assert_inside(part, "ask");
            }
            assert_eq!(shot.has_id("ask.btn:confirm"), sheet.confirm.is_some(), "{picture}");
            for (part, there) in [
                ("ask.field", sheet.field.is_some()),
                ("ask.btn:copy", sheet.command.is_some()),
            ] {
                assert_eq!(shot.has_id(part), there, "{picture}: {part}");
                if there {
                    shot.assert_inside(part, "ask");
                }
            }
            if size != small {
                assert_eq!(ask.y, metric("dialog", "top"), "{picture}");
            }
        }
    }
}
