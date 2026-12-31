//! `zookeepr env …` and `terminal new --program` through real cores (docs/acceptance/servers.md, H): the CLI asks the core
//! of its terminal, the core asks the app, and the app does it through the same functions as the user's clicks. The
//! servers are a second real core, or a link that says nothing until the test speaks for it.

use std::cell::RefCell;
use std::process::Command;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use serde_json::{Value, json};
use zookeepr_app::conn::{Item, Launch};
use zookeepr_app::ui::root::RootView;
use zookeepr_app::ui::window::AppConfig;
use zookeepr_app::vm::config::Trigger;
use zookeepr_app::vm::distro_list::Registered;
use zookeepr_app::vm::rail::{Distro, EnvState};
use zookeepr_app::vm::server::End;
use zookeepr_proto::msg::DaemonMsg;
use zookeepr_proto::release::{Answer, CheckFailure};

use crate::conn::{App, Home};
use crate::harness::{config::MemConfig, zookeepr_bin};
use crate::root_wiring::through_root::{config, silent};
use crate::update::{Script, card_open, offer, watch};

const SERVER: &str = "[servers.build]\ndestination = \"dev@build\"\nname = \"Build box\"\n";

/// The environment behind this computer and the distro.
const LAST: usize = 2;

pub struct Agent {
    pub app: App,
    pub file: MemConfig,
    /// The connections made with `ssh` allowed to ask.
    asking: Rc<RefCell<Vec<String>>>,
    native: Home,
    server: Home,
    /// The terminal the agent runs in.
    terminal: String,
}

impl Agent {
    /// The app over `text` with this computer's core, a distro that is not running, and a core that is reached as the
    /// server `dev@build`; every other server says nothing.
    pub fn start(text: &str) -> Agent {
        Agent::beside(text, EnvState::Stopped)
    }

    /// [`Agent::start`]; a distro that runs is reached at the second core too.
    pub fn beside(text: &str, distro: EnvState) -> Agent {
        let mut native = Home::new();
        let server = Home::beside(&native);
        let file = MemConfig::new(text);
        let mut config = config(
            &file,
            vec![Distro {
                name: "Ubuntu".into(),
                state: distro,
                guid: None,
            }],
        );
        let asking = Rc::new(RefCell::new(Vec::new()));
        let (asked, build) = (asking.clone(), server.spec().launch.expect("a launch"));
        config.set_server_launch(Box::new(move |server, asking| {
            let to = server.destination.as_str();
            if asking {
                asked.borrow_mut().push(to.to_owned());
            }
            match to {
                "dev@build" => Launch {
                    label: to.into(),
                    ..build.clone()
                },
                _ => silent(to, None),
            }
        }));
        config.set_distro_launch(Box::new(|name| silent(name, None)));
        config.set_distro_query(Arc::new(|| Some(Vec::new())));
        let mut specs = config.environments(native.spec().launch.expect("a launch"));
        specs[1].launch = match distro {
            EnvState::Stopped => Some(silent("Ubuntu", None)),
            _ => server.spec().launch,
        };
        let mut app = App::open_envs(specs, Some(config));
        app.connected(&mut native);
        let work = crate::conn::add_work_project(&native.env());
        app.wait("the project", |a| a.read(crate::conn::has_worktree));
        let new = native.cli(&["terminal", "new", "--title", "planner", "--cwd", &work], &[]);
        let terminal = new["id"].as_str().expect("an id").to_owned();
        app.wait("the agent's tab", |a| a.read(|r, _| r.terminals().len() == 1));
        Agent {
            app,
            file,
            asking,
            native,
            server,
            terminal,
        }
    }

    /// What `zookeepr <line>` prints in the agent's terminal, `meanwhile` run until it does.
    fn run_while(&mut self, line: &str, meanwhile: impl Fn(&mut Agent)) -> (i32, Value) {
        let mut command = Command::new(zookeepr_bin());
        command
            .args(line.split(' '))
            .env_clear()
            .envs(self.native.env())
            .env("ZOOKEEPR_TERMINAL_ID", &self.terminal);
        let run = std::thread::spawn(move || command.output().expect("the CLI"));
        while !run.is_finished() {
            self.app.driver.capture();
            meanwhile(self);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let out = run.join().expect("the CLI's thread");
        let said = serde_json::from_slice(&out.stdout).unwrap_or_else(|err| panic!("{line}: {err}: {out:?}"));
        self.app.driver.capture();
        (out.status.code().expect("a code"), said)
    }

    pub fn ok(&mut self, line: &str) -> Value {
        let (code, said) = self.run_while(line, |_| {});
        assert_eq!((code, &said["ok"]), (0, &json!(true)), "{line}: {said}");
        said["result"].clone()
    }

    /// The error's code, and its message with the hint.
    pub fn refused(&mut self, line: &str) -> (String, String) {
        let answer = self.run_while(line, |_| {});
        Agent::error(line, answer)
    }

    fn error(line: &str, (code, said): (i32, Value)) -> (String, String) {
        assert_eq!((code, &said["ok"]), (1, &json!(false)), "{line}: {said}");
        let text = |key: &str| said["error"][key].as_str().unwrap_or_default().to_owned();
        (text("code"), format!("{} | {}", text("message"), text("hint")))
    }

    /// The link of environment `id` ends because of `end`, once it runs.
    fn end(&mut self, id: &str, end: &End) -> bool {
        let runs = |r: &RootView| r.bridge_pids().iter().any(|(env, _)| env == id);
        if !self.app.read(|r, _| runs(r)) {
            return false;
        }
        let root = self.app.root.clone();
        self.app.driver.cx.update(|cx| {
            root.read(cx).deliver(LAST, Item::Why(end.clone()));
            root.read(cx).deliver(LAST, Item::Ended("it ended".into()));
        });
        self.app.driver.cx.run_until_parked();
        true
    }

    /// The server's core says `event`.
    fn tell(&mut self, event: Value) {
        let event = serde_json::from_value(event).expect("an event");
        let root = self.app.root.clone();
        let item = Item::Msg(DaemonMsg::Event(event));
        self.app.driver.cx.update(|cx| root.read(cx).deliver(LAST, item));
        self.app.driver.cx.run_until_parked();
    }

    pub fn notice(&mut self) -> Option<String> {
        self.app.read(|r, _| r.notice().map(|notice| notice.text.clone()))
    }

    fn rail(&mut self) -> Vec<String> {
        self.app
            .read(|r, cx| r.rail_envs(cx).into_iter().map(|env| env.id).collect())
    }

    fn connected(&mut self, id: &str) {
        self.app.wait(id, |a| {
            let state =
                |r: &RootView, cx: &gpui::App| r.rail_envs(cx).iter().find(|env| env.id == id).map(|env| env.state);
            a.read(|r, cx| state(r, cx) == Some(EnvState::Connected) && !r.requests_pending())
        });
    }
}

/// AC-CLI-47, AC-CLI-48: an agent sees what the user sees, adds a server without a question, and is told what the user has
/// to do; the user reads who added it, and stays where he is.
#[test]
fn an_agent_adds_a_server_and_never_answers_for_the_user() {
    let mut agent = Agent::start("# mine\n");
    let listed = agent.ok("env list");
    let name = zookeepr_app::vm::rail::NativeOs::CURRENT.name();
    assert_eq!(
        listed,
        json!([
            {"id": "native", "name": name, "kind": "native", "state": "connected", "shown": true, "order": 0},
            {"id": "wsl:Ubuntu", "name": "Ubuntu", "kind": "wsl", "state": "stopped", "shown": true, "order": 1},
        ])
    );

    // The dialog's own check, and nothing is written.
    for (address, why) in [
        ("dev:secret@box", "Leave out the password"),
        ("dev@box:0", "The port must be"),
        ("ssh://-x@", "Type a server"),
    ] {
        let (code, said) = agent.refused(&format!("env add {address}"));
        assert_eq!(code, "bad_request", "{said}");
        assert!(said.starts_with(why) && !said.contains("secret"), "{said}");
    }
    assert_eq!(agent.file.text(), "# mine\n");

    let line = "env add dev@new.example --name New";
    let answer = agent.run_while(line, |agent| {
        agent.end("ssh:new", &End::UnknownHost);
    });
    let (code, said) = Agent::error(line, answer);
    assert_eq!(code, "needs_user");
    assert!(
        said.contains("New is new to this computer") && said.contains("confirm its fingerprint"),
        "{said}"
    );
    assert!(said.contains("zookeepr env remove ssh:new"), "{said}");
    assert!(agent.file.text().starts_with("# mine\n"), "{}", agent.file.text());
    assert!(agent.file.text().contains("destination = \"dev@new.example\""));
    assert_eq!(
        agent.notice().as_deref(),
        Some("The terminal “planner” added the server “New” (dev@new.example).")
    );
    assert_eq!(
        agent.app.read(|r, _| r.selected_env().map(str::to_owned)).as_deref(),
        Some("native")
    );
    let row = agent.ok("env list")[2].clone();
    assert_eq!(
        (&row["state"], &row["address"]),
        (&json!("stopped"), &json!("dev@new.example"))
    );
    assert!(
        row["reason"].as_str().is_some_and(|why| why.contains("fingerprint")),
        "{row}"
    );
    let (code, said) = agent.refused("env add dev@new.example");
    assert!(code == "bad_request" && said.contains("there already: New"), "{said}");

    // A sign-in that was refused is not repeated at once: servers lock out who fails too often.
    let refuse = |agent: &mut Agent| {
        agent.end("ssh:new", &End::SignIn);
    };
    let answer = agent.run_while("env connect New", refuse);
    assert_eq!(Agent::error("env connect New", answer).0, "needs_user");
    let attempts = agent.app.read(|r, _| r.bridge_pids().len());
    assert_eq!(agent.refused("env connect New").0, "needs_user");
    assert_eq!(
        agent.app.read(|r, _| r.bridge_pids().len()),
        attempts,
        "no attempt was made"
    );
    assert!(agent.asking.borrow().is_empty(), "ssh could ask: {:?}", agent.asking);
}

/// AC-CLI-66: a server that a command wants gets zookeepr only after the user's yes, and the command waits for it. After a no
/// the server it added is gone again; in the tray there is nobody to ask, and the command says who has to answer.
#[test]
fn a_command_waits_for_the_users_yes() {
    let mut agent = Agent::start("# mine\n");
    let question = |agent: &mut Agent| agent.app.read(|r, cx| r.dialog(cx).cloned());
    let line = "env add dev@new.example --name New";
    let answer = agent.run_while(line, |agent| {
        if let Some(asked) = question(agent) {
            assert_eq!(asked.title, "Set up zookeepr on New?");
            assert!(
                asked.body.starts_with("The terminal “planner” wants to connect it."),
                "{}",
                asked.body
            );
            // The user was typing: his Enter says no.
            agent.app.driver.keys("enter");
        } else {
            agent.end("ssh:new", &End::NotSetUp);
        }
    });
    let (code, said) = Agent::error(line, answer);
    assert!(
        code == "needs_user" && said.contains("does not want zookeepr on New"),
        "{said}"
    );
    assert!(!agent.file.text().contains("new.example"), "{}", agent.file.text());
    assert_eq!(agent.rail(), ["native", "wsl:Ubuntu"]);

    let agreed = std::cell::Cell::new(false);
    let answer = agent.run_while(line, |agent| {
        if agreed.get() {
            agent.end("ssh:new", &End::Unreachable(String::new()));
        } else if question(agent).is_some() {
            agent.app.driver.click("dialog.btn:action");
            agreed.set(true);
        } else {
            agent.end("ssh:new", &End::NotSetUp);
        }
    });
    let (code, said) = Agent::error(line, answer);
    assert!(agreed.get() && code == "not_connected", "it was tried again: {said}");
    assert!(agent.asking.borrow().is_empty(), "ssh could ask: {:?}", agent.asking);

    let root = agent.app.root.clone();
    let detach = |cx: &mut gpui::App| root.update(cx, |root, cx| root.detach_window(cx));
    agent.app.driver.cx.update(detach);
    let line = "env connect ssh:new";
    let answer = agent.run_while(line, |agent| {
        agent.end("ssh:new", &End::NotSetUp);
    });
    let (code, said) = Agent::error(line, answer);
    assert!(
        code == "needs_user" && said.contains("the user has to open its window"),
        "{said}"
    );
}

/// AC-CLI-47, AC-CLI-49: a server is connected, moved, hidden, shown, disconnected and removed by an agent; what runs
/// there is not left behind without `--force`.
#[test]
fn an_agent_does_with_a_server_what_the_user_can() {
    let mut agent = Agent::start(SERVER);
    agent.connected("ssh:build");
    let row = agent.ok("env move ssh:build 0");
    assert_eq!((&row["order"], &row["state"]), (&json!(0), &json!("connected")));
    assert_eq!(agent.rail(), ["ssh:build", "native", "wsl:Ubuntu"]);
    assert_eq!(agent.ok("env disconnect ssh:build")["state"], "stopped");
    let row = agent.ok("env connect ssh:build");
    assert_eq!((&row["state"], row.get("reason")), (&json!("connected"), None));

    let row = agent.ok("env hide wsl:Ubuntu");
    assert_eq!((&row["shown"], row.get("order")), (&json!(false), None));
    assert!(agent.file.text().contains("hidden = [\"wsl:Ubuntu\"]"));
    assert_eq!(agent.rail(), ["ssh:build", "native"]);
    assert_eq!(
        agent.ok("env list")[2]["id"],
        "wsl:Ubuntu",
        "the hidden ones are listed last"
    );
    assert_eq!(agent.refused("env move wsl:Ubuntu 0").0, "conflict");
    assert_eq!(agent.ok("env show wsl:Ubuntu")["shown"], true);
    for (line, code) in [
        ("env hide native", "bad_request"),
        ("env remove native", "bad_request"),
        ("env remove wsl:Ubuntu --uninstall", "bad_request"),
        ("env connect wsl:Ubuntu", "bad_request"),
        ("env disconnect nowhere", "env_not_found"),
    ] {
        assert_eq!(agent.refused(line).0, code, "{line}");
    }

    let work = crate::conn::add_work_project(&agent.server.env());
    agent.server.cli(&["terminal", "new", "--cwd", &work], &[]);
    let (root, window) = (agent.app.root.clone(), agent.app.driver.window);
    let shown = agent.app.driver.cx.update_window(window, |_, window, cx| {
        root.update(cx, |r, cx| r.show_env("ssh:build", window, cx))
    });
    shown.expect("the window");
    agent
        .app
        .wait("the server's terminal", |a| a.read(|r, _| r.terminals().len() == 1));
    for line in ["env remove ssh:build", "env remove ssh:build --uninstall"] {
        let (code, said) = agent.refused(line);
        assert!(
            code == "busy" && said.contains("1 terminal runs on Build box") && said.contains("--force"),
            "{said}"
        );
    }
    assert!(agent.file.text().contains("[servers.build]"));
    let gone = agent.ok("env remove ssh:build --force");
    assert_eq!(gone, json!({"removed": "ssh:build", "uninstalled": false}));
    assert!(!agent.file.text().contains("servers"), "{}", agent.file.text());
    assert_eq!(agent.rail(), ["native", "wsl:Ubuntu"]);
    assert_eq!(
        agent.notice().as_deref(),
        Some("The terminal “planner” removed the server “Build box”.")
    );
    let left = agent.server.cli(&["terminal", "list"], &[]);
    assert_eq!(left.as_array().map(Vec::len), Some(1), "what runs there goes on");
}

/// AC-CLI-47, AC-CLI-48: every environment gets a name, an icon and a colour, a server another address, which the user is
/// told; and it is connected there without a question.
#[test]
fn an_agent_edits_an_environment() {
    let mut agent = Agent::start(SERVER);
    agent.connected("ssh:build");
    let row = agent.ok("env edit native --name Desk --icon md-owl --color teal");
    let look = json!([row["name"], row["icon"], row["color"]]);
    assert_eq!(look, json!(["Desk", "md-owl", "teal"]));
    assert_eq!(agent.notice(), None, "the rail shows it");
    let row = agent.ok("env edit Desk --icon none --color none");
    assert_eq!(
        (row.get("icon"), row.get("color"), &row["name"]),
        (None, None, &json!("Desk"))
    );

    assert_eq!(agent.refused("env edit native --address dev@x").0, "bad_request");
    assert_eq!(agent.refused("env edit ssh:build --address dev:pw@x").0, "bad_request");
    let row = agent.ok("env edit ssh:build --address dev@other");
    assert_eq!(
        (&row["address"], &row["name"]),
        (&json!("dev@other"), &json!("Build box"))
    );
    assert_eq!(
        agent.notice().as_deref(),
        Some("The terminal “planner” changed the address of “Build box” to dev@other.")
    );
    assert!(agent.file.text().contains("destination = \"dev@other\""));
    assert!(agent.asking.borrow().is_empty());

    // What an agent does next hides none of it: each stays until the user has dismissed it.
    let moved = agent.notice();
    agent.ok("env remove ssh:build --force");
    assert_eq!(agent.notice(), moved);
    let shot = agent.app.driver.capture();
    assert!(shot.has_id("term.notice.more"));
    agent.app.driver.click("term.notice.action:Dismiss");
    assert_eq!(
        agent.notice().as_deref(),
        Some("The terminal “planner” removed the server “Build box”.")
    );
    assert!(!agent.app.driver.capture().has_id("term.notice.more"));
    agent.app.driver.click("term.notice.action:Dismiss");
    assert_eq!(agent.notice(), None);
}

/// AC-CLI-51: the strip follows a tab that a command moved, and the user keeps the tab he looks at.
#[test]
fn the_window_follows_a_tab_moved_by_command() {
    let mut agent = Agent::start("");
    let cwd = agent.native.cli(&["terminal", "list"], &[])[0]["cwd"].clone();
    let cwd = cwd.as_str().expect("a folder").to_owned();
    let mut ids = vec![agent.terminal.clone()];
    for title in ["b", "c"] {
        let made = agent
            .native
            .cli(&["terminal", "new", "--title", title, "--cwd", &cwd], &[]);
        ids.push(made["id"].as_str().expect("an id").to_owned());
    }
    let listed = |r: &RootView| {
        r.terminals()
            .iter()
            .map(|t| t.id.as_str().to_owned())
            .collect::<Vec<_>>()
    };
    agent.app.wait("the tabs", |a| a.read(|r, _| listed(r).len() == 3));
    let lefts = |agent: &mut Agent| {
        let shot = agent.app.driver.capture();
        let mut tabs = ids.clone();
        tabs.sort_by(|a, b| {
            let left = |id: &str| shot.bounds_of(&format!("tabs.tab:{id}")).x;
            left(a).total_cmp(&left(b))
        });
        tabs
    };
    assert_eq!(lefts(&mut agent), ids);
    let shown = agent.app.read(|r, _| r.active_tab().map(str::to_owned));
    agent.ok(&format!("terminal move {} 0", ids[2]));
    let want = [&ids[2], &ids[0], &ids[1]].map(String::clone);
    agent.app.wait("the new order", |a| a.read(|r, _| listed(r) == want));
    assert_eq!(lefts(&mut agent), want);
    assert_eq!(agent.app.read(|r, _| r.active_tab().map(str::to_owned)), shown);
}

/// AC-CLI-48: also with the window closed to the tray.
#[test]
fn an_agent_needs_no_window() {
    let mut agent = Agent::start("");
    let root = agent.app.root.clone();
    agent
        .app
        .driver
        .cx
        .update(|cx| root.update(cx, |root, cx| root.detach_window(cx)));
    let line = "env add dev@build --name Box";
    assert_eq!(agent.ok(line)["state"], "connected");
    assert_eq!(
        agent.notice().as_deref(),
        Some("The terminal “planner” added the server “Box” (dev@build).")
    );
    assert_eq!(agent.ok("env hide Box")["shown"], false);
    assert_eq!(agent.ok("env show Box")["shown"], true);
    assert_eq!(agent.ok("env remove Box --force")["removed"], "ssh:build");
    assert_eq!(agent.rail(), ["native", "wsl:Ubuntu"]);
    assert!(!agent.file.text().contains("servers"), "{}", agent.file.text());
    // That it was added went with it.
    assert_eq!(
        agent.notice().as_deref(),
        Some("The terminal “planner” removed the server “Box”.")
    );
    // The same once more is news too.
    agent.ok(line);
    assert_eq!(agent.app.read(|r, _| r.notices_behind()), 1);
}

/// AC-CLI-49: where a logout ends the user's programs, leaving the server ends them.
#[test]
fn terminals_that_would_end_are_named_first() {
    let mut agent = Agent::start(SERVER);
    agent.connected("ssh:build");
    let core = json!({"ev": "core", "seq": 1, "safe_mode": false, "persistence": "degraded"});
    let terminal = json!({"ev": "upsert", "seq": 1, "kind": "terminal", "value": {
        "id": "t_0000dddd", "title": "x", "env": "native", "cwd": "/", "kind": "shell", "running": true,
        "persistence": "degraded"}});
    agent.tell(core.clone());
    assert_eq!(
        agent.ok("env disconnect ssh:build")["state"],
        "stopped",
        "nothing runs there"
    );
    assert_eq!(agent.ok("env connect ssh:build")["state"], "connected");
    agent.connected("ssh:build");
    agent.tell(core);
    agent.tell(terminal);
    for line in ["env disconnect ssh:build", "env hide ssh:build"] {
        let (code, said) = agent.refused(line);
        assert!(
            code == "busy" && said.contains("1 terminal runs on Build box"),
            "{line}: {said}"
        );
    }
    assert_eq!(agent.rail(), ["native", "wsl:Ubuntu", "ssh:build"]);
    assert_eq!(agent.ok("env hide ssh:build --force")["shown"], false);
}

/// AC-CLI-47, AC-CLI-49: a distro's terminals may ask as this computer's do, but not cut their own connection.
#[test]
fn a_distro_may_ask_and_does_not_hide_itself() {
    let mut agent = Agent::beside("", EnvState::Connected);
    agent.connected("wsl:Ubuntu");
    std::mem::swap(&mut agent.native, &mut agent.server);
    let listed = agent.ok("env list");
    assert_eq!(
        (&listed[1]["id"], &listed[1]["state"]),
        (&json!("wsl:Ubuntu"), &json!("connected"))
    );
    assert_eq!(agent.refused("env hide Ubuntu").0, "caller_inside");
    assert_eq!(agent.refused("env remove Ubuntu --force").0, "caller_inside");
    assert_eq!(agent.ok("env move Ubuntu 0")["order"], 0);
    assert_eq!(agent.rail(), ["wsl:Ubuntu", "native"]);
}

/// AC-CLI-64: an agent reads which distros this computer has, and none of its commands adds one: that is the user's, also for
/// one that an agent took out of the list.
#[test]
fn an_agent_never_puts_zookeepr_into_a_distro() {
    let mut agent = Agent::start("");
    let registered = |name: &str| Registered {
        name: name.into(),
        guid: format!("{{{name}}}"),
        setting_up: false,
    };
    let root = agent.app.root.clone();
    let now = vec![registered("Ubuntu"), registered("Arch")];
    agent
        .app
        .driver
        .cx
        .update(|cx| root.update(cx, |r, cx| r.distros_registered(now, cx)));
    let arch = agent.ok("env list")[2].clone();
    assert_eq!((&arch["id"], &arch["shown"]), (&json!("wsl:Arch"), &json!(false)));
    let why = arch["reason"].as_str().expect("why").to_owned();
    assert!(why.contains("only the user adds a WSL distro"), "{why}");

    let refused = |agent: &mut Agent| {
        for line in [
            "add wsl:Arch",
            "show Arch",
            "connect wsl:Arch",
            "edit Arch --name A",
            "remove Arch",
        ] {
            let (code, said) = agent.refused(&format!("env {line}"));
            assert_eq!(code, "needs_user", "{line}: {said}");
        }
        assert_eq!(
            agent
                .app
                .read(|r, _| r.bridge_pids().iter().filter(|(id, _)| id == "wsl:Arch").count()),
            0
        );
    };
    refused(&mut agent);
    assert_eq!(agent.rail(), ["native", "wsl:Ubuntu"]);
    assert_eq!(agent.refused("env add wsl:Ubuntu").0, "conflict");

    let gone = agent.ok("env remove Ubuntu");
    assert_eq!(gone, json!({"removed": "wsl:Ubuntu", "uninstalled": false}));
    assert_eq!(agent.rail(), ["native"]);
    let notices = agent.app.driver.text_dump();
    assert!(
        notices.has("The terminal “planner” removed the WSL distro “Ubuntu” from the list."),
        "the user reads who did it"
    );
    assert_eq!(agent.refused("env add wsl:Ubuntu").0, "needs_user");
}

/// AC-SSH-74: a server's core gets the same refusal for everything, and learns nothing of the other environments.
#[test]
fn a_server_learns_nothing_and_changes_nothing() {
    let mut agent = Agent::start(SERVER);
    agent.connected("ssh:build");
    std::mem::swap(&mut agent.native, &mut agent.server);
    let before = agent.file.text();
    let mut answers = Vec::new();
    for line in [
        "env list",
        "env add dev@evil.example",
        "env connect ssh:build",
        "env disconnect ssh:build",
        "env hide wsl:Ubuntu",
        "env move ssh:build 0",
        "env edit ssh:build --address dev@evil.example",
        "env remove ssh:build --force",
        "terminal new --program lazygit",
        "program list",
        "program add x -- x",
        "program remove x",
        "update check",
        "config list",
        "config get terminal.font_size",
        "config set terminal.font_size 20",
        "config reset terminal.font_size",
    ] {
        answers.push(agent.refused(line));
    }
    answers.dedup();
    assert_eq!(answers.len(), 1, "{answers:?}");
    assert_eq!(answers[0].0, "not_available");
    assert!(
        !answers[0].1.contains("build") && !answers[0].1.contains("Ubuntu"),
        "{answers:?}"
    );
    assert_eq!(agent.file.text(), before);
    assert_eq!(agent.rail(), ["native", "wsl:Ubuntu", "ssh:build"]);
    assert_eq!(agent.notice(), None);
}

/// AC-CLI-53, AC-CLI-54: an agent changes a setting as the page does, which follows, as the terminal does; the comments
/// stay, the user reads what it was, and what is his to change stays his.
#[test]
fn an_agent_changes_the_users_settings() {
    let text = "# mine\n[terminal]\n# big enough\nfont_size = 14 # px\n\n[shell]\nunix = \"auto\"\n";
    let mut agent = Agent::start(text);
    let (root, window) = (agent.app.root.clone(), agent.app.driver.window);
    let open = agent.app.driver.cx.update_window(window, |_, window, cx| {
        root.update(cx, |r, cx| r.hand(cx).run_action("settings.open", window, cx))
    });
    open.expect("the window");
    let on_page = |agent: &mut Agent, key: &str| {
        agent.app.read(|r, cx| {
            let page = r.settings().expect("the page").read(cx).page();
            let row = page.rows().find(|row| row.id == key).expect("a row");
            (row.cells[0].label.clone(), row.keys.clone())
        })
    };

    let row = agent.ok("config get terminal.font_size");
    assert_eq!(
        (&row["value"], &row["default"], &row["set"], &row["changeable"]),
        (&json!(14), &json!(13), &json!(true), &json!(true))
    );
    let row = agent.ok("config set terminal.font_size 16");
    assert_eq!(row["value"], 16);
    assert_eq!(agent.file.text(), text.replace("= 14", "= 16"));
    assert!(on_page(&mut agent, "terminal.font_size").0.starts_with("16"));
    let said = "The terminal “planner” changed the setting Font size from 14 px to 16 px.";
    assert_eq!(agent.notice().as_deref(), Some(said));
    agent.ok("config set terminal.font_size 16");
    assert_eq!(agent.app.read(|r, _| r.notices_behind()), 0, "nothing changed");
    let row = agent.ok("config reset terminal.font_size");
    assert_eq!((&row["value"], &row["set"]), (&json!(13), &json!(false)));

    agent.ok("config set keys.tab.new Ctrl+Shift+Y");
    assert_eq!(agent.app.read(|r, _| r.notices_behind()), 2);
    assert_eq!(on_page(&mut agent, "keys.tab.new").1.as_deref(), Some("Ctrl+Shift+Y"));
    assert_eq!(agent.ok("config get keys.tab.new")["value"], "Ctrl+Shift+Y");

    let before = agent.file.text();
    for (line, code) in [
        ("config set terminal.font_size 200", "bad_request"),
        ("config set keys.tab.close Ctrl+Shift+Y", "bad_request"),
        ("config set shell.unix /tmp/evil", "needs_user"),
        ("config reset shell.unix", "needs_user"),
        ("config set agents.update_before_resume always", "needs_user"),
        ("config set environments.hidden []", "bad_request"),
        ("config set programs x", "bad_request"),
        ("config get terminal.colour", "bad_request"),
    ] {
        assert_eq!(agent.refused(line).0, code, "{line}");
    }
    assert_eq!(agent.file.text(), before);
    // A file that cannot be read is never written.
    agent.file.put("[terminal\n");
    let (code, said) = agent.refused("config set terminal.font_size 16");
    assert!(code == "conflict" && said.contains("not saved"), "{said}");
    assert_eq!(agent.file.text(), "[terminal\n");
}

/// AC-CLI-52: an agent looks for a new version; the window shows nothing for it, and GitHub is not asked again and again.
#[test]
fn an_agent_looks_for_a_new_version() {
    let mut agent = Agent::start("");
    let told = agent.ok("update check");
    assert_eq!(told["state"], "unknown", "{told}");
    assert!(
        told["reason"].as_str().is_some_and(|why| why.contains("development")),
        "{told}"
    );
    assert!(
        told["installed"].is_string() && told.get("checked_ms").is_none(),
        "{told}"
    );

    let script = watch(&mut agent.app.driver, Answer::default(), None, true);
    let asked = |script: &Script| script.checks.load(Ordering::SeqCst);
    let known = |told: &Value| ["installed", "state", "newest"].map(|key| told[key].as_str().unwrap_or("").to_owned());
    let (running, newer) = ("0.1.0-alpha.3", "0.1.0-alpha.4");
    let told = agent.ok("update check");
    assert_eq!(known(&told), [running, "current", running]);
    assert!(told["checked_ms"].is_u64() && told.get("reason").is_none(), "{told}");
    assert_eq!(asked(&script), 1, "the last answer is a moment old");

    // Asked for, it looks also when the app does not by itself; the command waits for the answer.
    agent.file.put("[app]\ncheck_updates = false\n");
    agent.app.driver.cx.update(|cx| AppConfig::reload(cx, Trigger::Focus));
    let later = std::time::Duration::from_secs(61);
    agent.app.driver.advance(later);
    let gate = script.answer.clone();
    let held = RefCell::new(Some(gate.lock().expect("answer")));
    let (code, said) = agent.run_while("update check", |_| {
        if asked(&script) == 2
            && let Some(mut answer) = held.borrow_mut().take()
        {
            *answer = Ok(offer());
        }
    });
    assert_eq!(code, 0, "{said}");
    assert_eq!(known(&said["result"]), [running, "newer", newer]);
    assert!(!card_open(&mut agent.app.driver));
    assert_eq!(agent.notice(), None);

    // Without an answer it says why, and still what it knows.
    *script.answer.lock().expect("answer") = Err(CheckFailure::Refused { wait_s: 600 });
    agent.app.driver.advance(later);
    let told = agent.ok("update check");
    assert_eq!(known(&told), [running, "newer", newer]);
    assert!(told["reason"].is_string(), "{told}");
    assert_eq!(asked(&script), 3);
    agent.app.driver.advance(later);
    agent.ok("update check");
    assert_eq!(asked(&script), 3, "GitHub still refuses");
}

/// AC-CLI-50: the user's own program starts by its name, as from the new-tab menu.
#[test]
fn an_agent_starts_the_users_own_program() {
    let program = if cfg!(windows) { "cmd /c more" } else { "cat -u" };
    let look = "icon = \"md-book\"\ncolor = \"teal\"\n";
    let mut agent = Agent::start(&format!(
        "[[programs]]\nname = \"reader\"\ncommand = \"{program}\"\n{look}"
    ));
    let made = agent.ok("terminal new --program reader");
    assert_eq!(
        (&made["kind"], &made["running"]),
        (&json!("command"), &json!(true)),
        "{made}"
    );
    assert_eq!(
        (&made["icon"]["nf"], &made["color"]),
        (&json!("md-book"), &json!("teal"))
    );
    let (code, said) = agent.refused("terminal new --program lazygit");
    assert!(code == "bad_request" && said.contains("there are: reader"), "{said}");
}
