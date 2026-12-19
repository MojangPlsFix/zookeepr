//! Steps of the lifecycle journeys (E2E-05, E2E-32): the login registration's command line, a fake agent and its
//! launches, a daemon kill and the app's reconnect, and typing into the visible tab while the CLI creates tabs.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::{DaemonHandle, Instance, PATIENCE, POLL, wait_for};

use crate::app_steps::connected;
use crate::git_steps::{ok, until};

/// The login registration the app wrote under `<h>/autostart/` (`vm::autostart`): the program and its arguments
/// of the `.desktop` entry's `Exec` line (Windows: the Run value's stand-in, `"<exe>" <args>`).
pub fn login_command(inst: &Instance) -> (PathBuf, Vec<String>) {
    let dir = inst.path("autostart");
    if cfg!(windows) {
        let text = std::fs::read_to_string(dir.join("zookeepr.run")).expect("the Run value stand-in");
        let rest = text.trim().strip_prefix('"').expect("a quoted exe");
        let (exe, args) = rest.split_once('"').expect("the closing quote");
        (PathBuf::from(exe), args.split_whitespace().map(str::to_owned).collect())
    } else {
        let text = std::fs::read_to_string(dir.join("zookeepr.desktop")).expect("the desktop entry");
        let exec = text
            .lines()
            .find_map(|l| l.strip_prefix("Exec="))
            .expect("an Exec line");
        let mut words = exec.split_whitespace().map(str::to_owned);
        let exe = words.next().expect("the exe");
        (PathBuf::from(exe), words.collect())
    }
}

/// The fake's launches of terminal `t`, in order (`--help` and `--version` probes aside).
pub fn launches(inst: &Instance, t: &str) -> Vec<Value> {
    inst.fake()
        .launches()
        .into_iter()
        .filter(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t && l["mode"] != "help" && l["mode"] != "version")
        .collect()
}

/// Launch `n` (0-based) of terminal `t` once it is logged.
#[track_caller]
pub fn launch(inst: &Instance, t: &str, n: usize) -> Value {
    wait_for(&format!("launch {n} of {t}"), PATIENCE, || {
        launches(inst, t).get(n).cloned()
    })
}

/// A launch's harness argv (after the program).
pub fn argv(launch: &Value) -> Vec<String> {
    zookeepr_testkit::fake_harness::launch_argv(launch)
}

/// Terminal `t`'s record in `workspace.json`.
#[track_caller]
pub fn record(inst: &Instance, t: &str) -> Value {
    inst.workspace_json()
        .and_then(|w| {
            w["terminals"]
                .as_array()
                .and_then(|ts| ts.iter().find(|r| r["id"] == t).cloned())
        })
        .unwrap_or_else(|| panic!("no record {t}"))
}

/// Waits until terminal `t` runs (`terminal list`).
#[track_caller]
pub fn running(inst: &Instance, t: &str) {
    wait_for(&format!("{t} running"), PATIENCE, || {
        ok(inst, &["terminal", "list"])
            .as_array()?
            .iter()
            .any(|x| x["id"] == t && x["running"] == true)
            .then_some(())
    });
}

/// `agent spawn claude --cwd <cwd>` once its fake has started; returns the terminal id and its session id.
#[track_caller]
pub fn spawn_claude(inst: &Instance, cwd: &str) -> (String, String) {
    let r = ok(inst, &["agent", "spawn", "claude", "--cwd", cwd]);
    let t = r["terminal"]["id"].as_str().expect("terminal id").to_owned();
    launch(inst, &t, 0);
    (t, r["session_id"].as_str().expect("session id").to_owned())
}

/// Sends `line` to the control channel of terminal `t`'s latest launch.
#[track_caller]
pub fn ctl(inst: &Instance, t: &str, line: &str) {
    let last = launches(inst, t).pop().unwrap_or_else(|| panic!("{t} never launched"));
    inst.fake().ctl(last["pid"].as_u64().expect("pid")).send(line);
}

/// `kill -9` (Windows: `TerminateProcess`) of the current daemon and its PTY holder, once gone: a loss its terminals
/// do not survive (a holder crash, a reboot), so the next daemon resumes them (D41).
#[track_caller]
pub fn kill9(inst: &Instance) -> DaemonHandle {
    let mut daemon = inst.daemon();
    daemon.kill9_with_holders();
    daemon.wait_exit(PATIENCE);
    daemon
}

/// Waits until the app is connected to a daemon other than `old`; returns the new one. An attempt that met the
/// dying daemon is retried after the app's backoff, which runs on its virtual clock: while no bridge runs, that
/// clock moves on a second at a time, as real time would.
#[track_caller]
pub fn reconnected(app: &mut AppDriver, inst: &Instance, old: &DaemonHandle) -> DaemonHandle {
    let deadline = Instant::now() + PATIENCE;
    let daemon = loop {
        if let Some(d) = inst.try_daemon().filter(|d| !d.same_process(old) && d.is_alive()) {
            break d;
        }
        assert!(
            Instant::now() < deadline,
            "no new daemon after {} s",
            PATIENCE.as_secs()
        );
        if app.bridges().is_empty() {
            app.advance(Duration::from_secs(1));
        }
        std::thread::sleep(POLL);
    };
    app.wait(json!({"path": "$.core_pid", "eq": daemon.pid}));
    connected(app);
    daemon
}

/// Whether the visible tab's screen holds a line containing `text`.
pub fn on_screen(state: &Value, text: &str) -> bool {
    state["screen"]
        .as_array()
        .is_some_and(|lines| lines.iter().any(|l| l.as_str().is_some_and(|l| l.contains(text))))
}

/// What the user sees and types into (D44, I24): environment, tree selection, visible tab, keyboard focus.
pub fn focus_facts(state: &Value) -> Value {
    json!({
        "env": state["facts"]["env"],
        "tree_selected": state["facts"]["tree_selected"],
        "active": state["facts"]["active"]["id"],
        "focus": state["focus"],
        "window_open": state["window_open"],
    })
}

/// The keys typed while the CLI works: no shell metacharacters, the same in `sh` and PowerShell.
const KEYS: &[u8] = b"zkfocuskeys";

/// The most typed in one go, so the line never wraps on the 120-column grid with the prompt before it.
const MOST: usize = 64;

/// Runs `cli` (a CLI call that creates a terminal somewhere) on a thread while typing into the visible tab, one
/// key per request, until the call returned and `landed` holds for the app's state (then a few keys more). Every
/// key must land in the visible tab, which `cli` must not move (I24: no focus steal, AC-KEY-11); the typed keys are
/// erased again. Returns the call's result.
#[track_caller]
pub fn type_while(
    app: &mut AppDriver,
    inst: &Instance,
    args: &[&str],
    mut landed: impl FnMut(&Value, &Value) -> bool,
) -> Value {
    let before = app.query();
    let seen = focus_facts(&before);
    let log = before["platform_log"].as_array().map_or(0, Vec::len);
    let mut typed = String::new();
    let key = |app: &mut AppDriver, typed: &mut String| {
        if typed.len() < MOST {
            let c = char::from(KEYS[typed.len() % KEYS.len()]);
            app.type_text(&c.to_string());
            typed.push(c);
        }
    };
    let result = std::thread::scope(|scope| {
        let call = scope.spawn(|| ok(inst, args));
        while !call.is_finished() {
            key(app, &mut typed);
        }
        call.join().expect("the CLI call")
    });
    let mut after = 0;
    until(app, &format!("{args:?} lands in the app"), |state| {
        assert_eq!(
            focus_facts(state),
            seen,
            "the CLI call {args:?} moved the user's focus: {state:#}"
        );
        landed(state, &result).then_some(())
    });
    while after < 4 {
        key(app, &mut typed);
        after += 1;
    }
    let state = until(
        app,
        &format!("every key typed during {args:?} on the visible tab"),
        |state| on_screen(state, &typed).then(|| state.clone()),
    );
    assert_eq!(focus_facts(&state), seen, "{state:#}");
    let entries = state["platform_log"].as_array().map_or(0, Vec::len);
    assert_eq!(
        entries, log,
        "no window request during the CLI call: {:#}",
        state["platform_log"]
    );
    app.keys(&vec!["backspace"; typed.len()].join(" "));
    until(app, "the typed keys erased", |state| {
        (!on_screen(state, &typed)).then_some(())
    });
    result
}

/// The path of `inst`'s worktree `id`.
#[track_caller]
pub fn worktree_path(inst: &Instance, project: &str, id: &str) -> String {
    let listed = ok(inst, &["worktree", "list", "--project", project]);
    let w = listed
        .as_array()
        .and_then(|ws| ws.iter().find(|w| w["id"] == id).cloned())
        .unwrap_or_else(|| panic!("{project} has no worktree {id}: {listed}"));
    w["path"].as_str().expect("path").to_owned()
}
