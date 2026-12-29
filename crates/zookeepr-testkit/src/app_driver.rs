//! `AppDriver` (testing/E2E.md §2.6, M2.X3): the real `zookeepr-app` (built with `ui-test,test-hooks`) run as its
//! own process with `--e2e-control stdio`, driven by JSON lines on its stdin/stdout.
//!
//! The app is the installed copy in `<h>/install/`, so it finds the installed `zookeepr` beside it and connects
//! through the production `core connect` (autostarting the daemon with `<h>/test/bootstrap.toml`). Its window is
//! the headless one; its tray, toasts and focus are recorded (`query()["platform_log"]`).
//!
//! Every request waits for its reply; a failed request panics with the app's error (and, for `wait`, its last
//! state). Key chords come from `docs/ui/ui-spec.toml [keys]` ([`AppDriver::keys_for`]), never literals. Each
//! request and reply is appended to `<h>/artifacts/app-<n>.jsonl`, the app's stderr to `app-<n>.stderr`.
//!
//! After every step that changes the app's state (keys, typing, clicks, actions, window, tray and toast requests,
//! clock moves, waits) the driver checks the app invariants ([`crate::app_invariants`]): it queries until none is
//! broken, and fails the step with the broken ones and the full state after [`PATIENCE`].
//! [`AppDriver::check_invariants`] adds the input probe (the visible shell echoes what is typed). A journey passing
//! through a state that breaks one on purpose wraps those steps in [`AppDriver::transient`], with a comment.
//!
//! [`pseudo_env`] adds a second environment: another instance's core, shown in the rail as a running WSL distro
//! (`ZOOKEEPR_TEST_ENVS`, E2E.md §2.10), on Linux and Windows.

use std::fs::File;
use std::io::{BufRead as _, BufReader, BufWriter, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::instance::TestHome;
use crate::{Must, PATIENCE, POLL, app_invariants, journey, procs};

/// Starting the app.
mod launch;
/// An app that another took the place of (the app's own update).
mod replaced;

/// The app's control switch.
pub const CONTROL_FLAG: &str = "--e2e-control";
/// How long a failed query waits for the app's exit before it counts as a failure: a quitting app has closed its
/// end of the control pipe and ends within this.
const EXIT_GRACE: Duration = Duration::from_secs(2);

/// The app variable listing pseudo environments (E2E.md §2.10).
pub const TEST_ENVS: &str = "ZOOKEEPR_TEST_ENVS";

/// `ZOOKEEPR_TEST_KEYBOARD_LAYOUT` for [`AppDriver::launch_env`]: the app stands in for the `layout` keyboard
/// (`de`): it matches its chords as that layout delivers them, and [`AppDriver::press`] types on it.
pub fn keyboard_layout(layout: &str) -> (String, String) {
    ("ZOOKEEPR_TEST_KEYBOARD_LAYOUT".to_owned(), layout.to_owned())
}

/// `ZOOKEEPR_TEST_ENVS` for [`AppDriver::launch_env`]: each `(id, home)` (`("wsl:Fake", &second)`) is a running
/// distro in the app's rail, or a server (`"ssh:build"`, on the rail when `config.toml` has `[servers.build]`), whose bridge is `home`'s installed `zookeepr core connect` with exactly `home`'s
/// environment, so its core is that instance's own daemon.
pub fn pseudo_env(envs: &[(&str, &TestHome)]) -> (String, String) {
    let list: Vec<Value> = envs
        .iter()
        .map(|(id, home)| {
            json!({
                "id": id,
                "argv": [home.zookeepr(), "core", "connect"],
                "env": home.env(),
            })
        })
        .collect();
    (TEST_ENVS.to_owned(), Value::Array(list).to_string())
}

/// [`pseudo_env`] of distros that the user did not add.
pub fn offered_env(envs: &[(&str, &TestHome)]) -> (String, String) {
    let (key, value) = pseudo_env(envs);
    let mut list: Value = serde_json::from_str(&value).must("ZOOKEEPR_TEST_ENVS is JSON");
    for env in list.as_array_mut().must("a list") {
        env["offered"] = json!(true);
    }
    (key, list.to_string())
}

/// Probe markers are unique within the test process, so one left on a screen is never mistaken for the next.
static PROBES: AtomicU32 = AtomicU32::new(0);

/// The real app under `--e2e-control stdio`.
pub struct AppDriver {
    home: TestHome,
    /// Extra arguments (`--background` for the login launch, E2E-05) and variables (a `FakeSessionBus`), kept for
    /// [`AppDriver::relaunch`].
    args: Vec<String>,
    env: Vec<(String, String)>,
    child: Child,
    stdin: Option<ChildStdin>,
    /// The app's stdout lines, each with the moment the reader thread got it.
    rx: Receiver<(Instant, Value)>,
    seq: u64,
    /// When the last request was written to the app, and when the last line from it arrived: the app's own
    /// latency, without this process's own work in between ([`AppDriver::last_sent`]).
    sent_at: Instant,
    received_at: Instant,
    /// Lines for the transcript file, written by a thread of its own so its IO never runs inside a timed step.
    transcript: Option<Sender<String>>,
    writer: Option<JoinHandle<()>>,
    /// The `exit` event, once the app sent it.
    pub exit_event: Option<Value>,
    /// The pid of a `ready` event after the first one: an app the driven one started in its place on its own stdio.
    ready_pid: Option<u32>,
    /// That app, once waited for: its pid and start time.
    replacement: Option<(u32, u64)>,
    /// The invariants are checked after each step (off inside [`AppDriver::transient`]).
    checking: bool,
}

impl AppDriver {
    #[track_caller]
    fn start(home: &TestHome, exe: &Path, args: &[&str], env: &[(String, String)]) -> AppDriver {
        let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
        let mut child = home
            .command(exe)
            .arg(CONTROL_FLAG)
            .arg("stdio")
            .args(&args)
            .envs(env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .must(format!("spawn {}", exe.display()));
        procs::own(child.id());
        let mut argv = vec![json!("zookeepr-app"), json!(CONTROL_FLAG), json!("stdio")];
        argv.extend(args.iter().map(|a| json!(a)));
        journey::record("spawn", json!({"pid": child.id(), "argv": argv}));
        let n = home.next_id();
        let stderr = child.stderr.take().must("app stderr");
        let log = home.path(&format!("artifacts/app-{n}.stderr"));
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = BufReader::new(stderr).read_to_end(&mut bytes);
            let _ = std::fs::write(log, bytes);
        });
        let stdout = child.stdout.take().must("app stdout");
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                let value = serde_json::from_str(&line).unwrap_or_else(|_| json!({"unparsed": line}));
                if tx.send((Instant::now(), value)).is_err() {
                    break;
                }
            }
        });
        let file = File::create(home.path(&format!("artifacts/app-{n}.jsonl"))).must("create app transcript");
        let (transcript, lines) = mpsc::channel::<String>();
        let writer = std::thread::spawn(move || {
            let mut file = BufWriter::new(file);
            for line in lines {
                let _ = writeln!(file, "{line}").and_then(|()| file.flush());
            }
        });
        let mut driver = AppDriver {
            home: home.clone(),
            args,
            env: env.to_vec(),
            stdin: child.stdin.take(),
            child,
            rx,
            seq: 0,
            sent_at: Instant::now(),
            received_at: Instant::now(),
            transcript: Some(transcript),
            writer: Some(writer),
            exit_event: None,
            ready_pid: None,
            replacement: None,
            checking: true,
        };
        let ready = driver.next_line(PATIENCE).must("the app's ready event");
        assert_eq!(ready["event"], "ready", "the app's first line: {ready}");
        driver.ready_pid = None;
        driver
    }

    /// The home the app runs in.
    pub fn home(&self) -> &TestHome {
        &self.home
    }

    /// The app's pid.
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    fn note(&mut self, dir: &str, value: &Value) {
        let line = json!({"t_ms": journey::now_ms(), "dir": dir, "line": value});
        if let Some(transcript) = &self.transcript {
            let _ = transcript.send(line.to_string());
        }
    }

    fn next_line(&mut self, within: Duration) -> Option<Value> {
        match self.rx.recv_timeout(within) {
            Ok((at, value)) => {
                self.received_at = at;
                self.note("in", &value);
                if value["event"] == "exit" {
                    self.exit_event = Some(value.clone());
                }
                if value["event"] == "ready" {
                    self.ready_pid = value["pid"].as_u64().and_then(|pid| u32::try_from(pid).ok());
                }
                Some(value)
            }
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => None,
        }
    }

    /// Sends `request` (an object with `cmd` and its fields) and returns the reply: `Ok(result)` or
    /// `Err((error, last state))`. `within` bounds the wait for the reply.
    pub fn try_request(&mut self, mut request: Value, within: Duration) -> Result<Value, (String, Option<Value>)> {
        self.seq += 1;
        let seq = self.seq;
        request["seq"] = json!(seq);
        self.note("out", &request);
        let sent = self
            .stdin
            .as_mut()
            .ok_or_else(|| "the app's stdin is closed".to_owned())
            .and_then(|stdin| {
                writeln!(stdin, "{request}")
                    .and_then(|()| stdin.flush())
                    .map_err(|e| format!("write to the app: {e}"))
            });
        sent.map_err(|e| (e, None))?;
        self.sent_at = Instant::now();
        let deadline = Instant::now() + within;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let Some(reply) = self.next_line(left) else {
                let why = if self.exit_event.is_some() || self.child.try_wait().ok().flatten().is_some() {
                    "the app exited"
                } else {
                    "timed out"
                };
                return Err((format!("{why} before replying to {request}"), None));
            };
            if reply["seq"] != json!(seq) {
                continue;
            }
            return if reply["ok"] == true {
                Ok(reply["result"].clone())
            } else {
                Err((
                    reply["error"].as_str().unwrap_or("?").to_owned(),
                    reply.get("state").cloned(),
                ))
            };
        }
    }

    /// When the last request was written to the app's stdin.
    pub fn last_sent(&self) -> Instant {
        self.sent_at
    }

    /// When the reader thread got the app's last line (a reply is timed by its arrival, not by when this thread got
    /// to it after its transcript writes).
    pub fn last_received(&self) -> Instant {
        self.received_at
    }

    /// [`AppDriver::try_request`] that must succeed.
    #[track_caller]
    pub fn request(&mut self, request: Value) -> Value {
        match self.try_request(request.clone(), PATIENCE) {
            Ok(result) => result,
            Err((error, state)) => panic!(
                "app request {request} failed: {error}{}",
                state.map(|s| format!("\nlast state: {s:#}")).unwrap_or_default()
            ),
        }
    }

    /// Runs `steps`, which pass through a state that breaks an invariant on purpose (say which in a comment at the
    /// call), without the per-step checks; the state they end in is checked.
    #[track_caller]
    pub fn transient<T>(&mut self, steps: impl FnOnce(&mut AppDriver) -> T) -> T {
        let was = std::mem::replace(&mut self.checking, false);
        let out = steps(self);
        self.checking = was;
        self.after("the transient steps");
        out
    }

    /// The per-step check, unless inside [`AppDriver::transient`].
    #[track_caller]
    fn after(&mut self, step: &str) {
        if self.checking {
            self.settle_invariants(step);
        }
    }

    /// Queries until no invariant is broken; returns that state (`Null` once the app is exiting). Fails with the
    /// broken invariants and the full state after [`PATIENCE`].
    #[track_caller]
    fn settle_invariants(&mut self, step: &str) -> Value {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let state = match self.try_request(json!({"cmd": "query"}), PATIENCE) {
                Ok(state) if state["exiting"] == true => return Value::Null,
                Ok(state) => state,
                // A step that quits (tray Quit) can end the app before the query reaches it: the write meets a
                // closed pipe while the process is still ending, so its exit is awaited, not only polled once.
                Err(_) if self.exited() || self.wait_exit(EXIT_GRACE).is_some() => return Value::Null,
                Err((error, _)) => panic!("app invariants after {step}: query failed: {error}"),
            };
            let broken = app_invariants::violations(&state);
            if broken.is_empty() {
                return state;
            }
            if Instant::now() >= deadline {
                journey::record("invariants", json!({"step": step, "broken": broken}));
                panic!(
                    "app invariants broken after {step} (for {} s):\n  - {}\nstate: {state:#}",
                    PATIENCE.as_secs(),
                    broken.join("\n  - ")
                );
            }
            self.idle();
        }
    }

    /// The app sent `exit` or its process ended.
    fn exited(&mut self) -> bool {
        self.exit_event.is_some() || self.child.try_wait().ok().flatten().is_some()
    }

    /// Every invariant, plus the input probe: when the visible tab is a running shell with nothing over it, a
    /// marker typed into it is echoed on its input line (the last line on screen), and erased from it again.
    /// Journey helpers call it after each navigation; returns the settled state.
    ///
    /// The input line, not the whole screen: a shell still running its startup files (Ubuntu's once-a-day MOTD in
    /// a fresh WSL distro) lets the terminal echo the typed-ahead marker into that output, where no backspace
    /// reaches it; its line editor then shows the marker on the prompt's line once it starts.
    #[track_caller]
    pub fn check_invariants(&mut self) -> Value {
        let state = self.settle_invariants("check_invariants");
        let facts = &state["facts"];
        let Some(active) = facts["active"]["id"].as_str() else {
            return state;
        };
        let shell = facts["terminals"]
            .as_array()
            .and_then(|ts| ts.iter().find(|t| t["id"] == active))
            .is_some_and(|t| t["kind"] == "shell" && t["running"] == true);
        let covered = ["palette", "menu", "dialog"].iter().any(|of| !state[of].is_null());
        if !shell || covered || facts["phase"] != "connected" || state["window_open"] != true {
            return state;
        }
        let marker = format!("zkprobe{}", PROBES.fetch_add(1, Ordering::Relaxed) + 1);
        let echoed = |state: &Value| {
            state["screen"]
                .as_array()
                .and_then(|lines| lines.last())
                .and_then(Value::as_str)
                .is_some_and(|line| line.contains(&marker))
        };
        self.request(json!({"cmd": "type", "text": marker}));
        self.poll_state(&format!("the visible tab {active} echoes {marker}"), |s| echoed(s));
        let erase = vec!["backspace"; marker.len()].join(" ");
        self.request(json!({"cmd": "keys", "keys": erase}));
        self.poll_state(&format!("the visible tab {active} erases {marker}"), |s| !echoed(s))
    }

    /// Queries until `holds`; fails with `what` and the last state after [`PATIENCE`].
    #[track_caller]
    fn poll_state(&mut self, what: &str, holds: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let state = self.query();
            if holds(&state) {
                return state;
            }
            assert!(Instant::now() < deadline, "{what}: last state {state:#}");
            self.idle();
        }
    }

    /// A project worktree selected in the tree, as a tab needs (no tab outside a project, I2): when the app lists
    /// no project, `<h>/src/shells` (a git repository with one commit) is added through the CLI; when no worktree
    /// is selected, the first one's tree row is clicked.
    #[track_caller]
    pub fn ensure_project(&mut self) {
        let state = self.query();
        if state["projects"].as_array().is_none_or(Vec::is_empty) {
            let dir = self.home.path("src/shells");
            std::fs::create_dir_all(&dir).must("create <h>/src/shells");
            let identity = ["-c", "user.name=zk", "-c", "user.email=zk@example.invalid"];
            for args in [
                &["init", "-q", "-b", "main"][..],
                &[&identity[..], &["commit", "-q", "--allow-empty", "-m", "shells"]].concat(),
            ] {
                let status = self
                    .home
                    .command("git")
                    .args(args)
                    .current_dir(&dir)
                    .status()
                    .must("run git");
                assert!(status.success(), "git {args:?} in {}: {status}", dir.display());
            }
            let path = dir.to_str().must("UTF-8 <h>").to_owned();
            crate::Cli::new(&self.home)
                .args(["project", "add", &path])
                .run()
                .assert_ok();
        }
        let state = self.poll_state("the tree lists a worktree", |s| {
            s["worktrees"].as_array().is_some_and(|w| !w.is_empty())
        });
        if state["selected_worktree"].is_null() {
            let id = state["worktrees"][0]["id"].as_str().must("worktree id").to_owned();
            self.click_shown(&format!("panel.tree.row:{id}"));
            self.wait(json!({"path": "$.selected_worktree", "eq": id}));
        }
    }

    /// Clicks `ui_id` through the window's hit testing once a drawn frame shows it (a real pointer: move, press,
    /// release at its centre).
    #[track_caller]
    pub fn click_shown(&mut self, ui_id: &str) {
        self.poll_state(&format!("{ui_id} is drawn"), |state| shown(state, ui_id));
        self.click(ui_id);
    }

    /// Keystrokes in GPUI syntax, space-separated. Prefer [`AppDriver::keys_for`] for bound actions.
    #[track_caller]
    pub fn keys(&mut self, keys: &str) {
        self.request(json!({"cmd": "keys", "keys": keys}));
        self.after(&format!("keys {keys}"));
    }

    /// The default chord of `action` from `ui-spec.toml [keys]`.
    #[track_caller]
    pub fn keys_for(&mut self, action: &str) {
        let chord = chord_for(action);
        self.keys(&chord);
    }

    /// Key presses on the keyboard layout the app was launched with ([`keyboard_layout`]), space-separated, each
    /// naming the key by the US key at its place: `ctrl-shift-7`, `ctrl-]` (the German `+` key), `altgr-q` (`@`).
    /// The app receives what the platform delivers for them on this OS.
    #[track_caller]
    pub fn press(&mut self, keys: &str) {
        self.request(json!({"cmd": "press", "keys": keys}));
        self.after(&format!("press {keys}"));
    }

    /// Types `text` one character at a time (`\n` is Enter).
    #[track_caller]
    pub fn type_text(&mut self, text: &str) {
        self.request(json!({"cmd": "type", "text": text}));
        self.after(&format!("type {text:?}"));
    }

    /// A left click at the centre of the drawn `ui_id`, through the window's hit testing.
    #[track_caller]
    pub fn click(&mut self, ui_id: &str) {
        self.request(json!({"cmd": "click", "ui_id": ui_id}));
        self.after(&format!("click {ui_id}"));
    }

    #[track_caller]
    pub fn hover(&mut self, ui_id: &str) {
        self.request(json!({"cmd": "hover", "ui_id": ui_id}));
    }

    /// A root action by id (`tab.new`, `palette.open`).
    #[track_caller]
    pub fn action(&mut self, action: &str) {
        self.request(json!({"cmd": "action", "action": action}));
        self.after(&format!("action {action}"));
    }

    /// The app's state (`title`, `phase`, `tabs`, `screen`, `palette`, `ids`, `banners`, `tray_menu`, …).
    #[track_caller]
    pub fn query(&mut self) -> Value {
        self.request(json!({"cmd": "query"}))
    }

    /// Pumps the app until `predicate` (`{"path": "$.screen", "contains": "hi"}`; tests `eq`, `ne`, `contains`,
    /// `len`, `exists`) holds, within [`PATIENCE`]; returns the state that satisfied it.
    #[track_caller]
    pub fn wait(&mut self, predicate: Value) -> Value {
        self.wait_within(predicate, PATIENCE)
    }

    /// [`AppDriver::wait`] with its own deadline.
    #[track_caller]
    pub fn wait_within(&mut self, predicate: Value, deadline: Duration) -> Value {
        let ms = u64::try_from(deadline.as_millis()).unwrap_or(u64::MAX);
        let request = json!({"cmd": "wait", "predicate": predicate, "deadline_ms": ms});
        match self.try_request(request, deadline + PATIENCE) {
            Ok(state) => {
                self.after(&format!("wait {predicate}"));
                state
            }
            Err((error, state)) => panic!(
                "{error}{}",
                state.map(|s| format!("\nlast state: {s:#}")).unwrap_or_default()
            ),
        }
    }

    /// The caption close: to the tray (with a tray host) or quit.
    #[track_caller]
    pub fn window_close(&mut self) {
        self.request(json!({"cmd": "window", "op": "close"}));
        self.after("window close");
    }

    /// OS focus gained or lost.
    #[track_caller]
    pub fn window_focus(&mut self, focused: bool) {
        self.request(json!({"cmd": "window", "op": "focus", "focused": focused}));
        self.after("window focus");
    }

    #[track_caller]
    pub fn window_size(&mut self, w: f32, h: f32) {
        self.request(json!({"cmd": "window", "op": "size", "w": w, "h": h}));
        self.after("window size");
    }

    /// Adds `<h>/src/<name>` as a plain-folder project through the CLI and waits until the app shows a current
    /// worktree, where new tabs open (no terminals outside projects, DECISIONS 2026-12-14). Returns the folder.
    #[track_caller]
    pub fn add_folder_project(&mut self, name: &str) -> PathBuf {
        let folder = self.home.path(&format!("src/{name}"));
        std::fs::create_dir_all(&folder).must(format!("create {}", folder.display()));
        crate::Cli::new(&self.home)
            .args(["project", "add", "--folder", folder.to_str().must("a UTF-8 path")])
            .run()
            .assert_ok();
        self.wait(json!({"path": "$.selected_worktree", "ne": null}));
        folder
    }

    /// The app ends without `Quit zookeepr`, as when its window closes and there is no tray: the cores and their terminals
    /// run on. Returns once it is gone.
    #[track_caller]
    pub fn leave(&mut self) {
        // It may be gone before it answers.
        let _ = self.try_request(json!({"cmd": "leave"}), PATIENCE);
        let status = self.wait_exit(PATIENCE).must("the app to end");
        assert!(status.success(), "{status}");
    }

    /// A tray menu item: `open` or `quit`.
    #[track_caller]
    pub fn tray(&mut self, item: &str) {
        self.request(json!({"cmd": "tray", "item": item}));
        self.after(&format!("tray {item}"));
    }

    /// The tray menu's row that reads `label`.
    #[track_caller]
    pub fn tray_row(&mut self, label: &str) {
        self.request(json!({"cmd": "tray_row", "label": label}));
        self.after(&format!("tray row {label}"));
    }

    /// Clicks the recorded notification `toast`. With the checks on, the click must land (I12): the toast's
    /// environment selected and its terminal the visible tab, then every invariant.
    #[track_caller]
    pub fn toast_activate(&mut self, toast: &str) -> Result<(), String> {
        self.try_request(json!({"cmd": "toast", "op": "activate", "toast": toast}), PATIENCE)
            .map_err(|(e, _)| e)?;
        if self.checking {
            let state = self.query();
            let entry = state["toasts"]
                .as_array()
                .and_then(|ts| ts.iter().find(|t| t["id"] == toast))
                .cloned()
                .unwrap_or_default();
            let (env, tab) = (entry["env"].clone(), entry["terminal"].clone());
            self.poll_state(&format!("toast {toast} lands on {env} tab {tab} (I12)"), |s| {
                s["facts"]["env"] == env && s["facts"]["active"]["id"] == tab
            });
        }
        self.after(&format!("toast activate {toast}"));
        Ok(())
    }

    /// One poll step of a journey waiting for the app: sleeps [`POLL`] and lets the same time pass on the app's
    /// virtual clock, as it passes for a user watching the window. Without it, what the app holds back for a
    /// moment (a status change inside its repaint window, `vm::status_pace`) would never show to a poll. Time
    /// moves only while a journey waits; [`AppDriver::advance`] is still how it jumps.
    #[track_caller]
    pub fn idle(&mut self) {
        let start = Instant::now();
        std::thread::sleep(POLL);
        let ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.request(json!({"cmd": "advance", "ms": ms}));
    }

    /// Moves the app's virtual clock.
    #[track_caller]
    pub fn advance(&mut self, by: Duration) {
        let ms = u64::try_from(by.as_millis()).unwrap_or(u64::MAX);
        self.request(json!({"cmd": "advance", "ms": ms}));
        self.after(&format!("advance {ms} ms"));
    }

    /// `(env id, pid)` of the app's bridges (`core connect`, `wsl.exe`).
    #[track_caller]
    pub fn bridges(&mut self) -> Vec<(String, u32)> {
        parse_bridges(&self.request(json!({"cmd": "bridges"})))
    }

    /// Waits up to `within` for the app to exit; `None` if it still runs.
    pub fn wait_exit(&mut self, within: Duration) -> Option<ExitStatus> {
        let deadline = Instant::now() + within;
        loop {
            if let Some(status) = self.child.try_wait().must("try_wait on the app") {
                while self.next_line(Duration::ZERO).is_some() {}
                return Some(status);
            }
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(crate::POLL);
        }
    }

    /// SIGKILL / `TerminateProcess`: an app crash. Its bridges end with it (stdin EOF; the Windows bridge job),
    /// and this returns once they have: a `wsl.exe` started while WSL1 still tears a killed bridge's session down
    /// can fail with `Wsl/Service/0xd0000225` (E2E-20 on CI, 40 ms after the kill).
    pub fn kill(&mut self) {
        journey::record("kill", json!({"pid": self.pid(), "what": "zookeepr-app"}));
        // Asked before the kill; an app that does not answer names none.
        let bridges: Vec<(u32, u64)> = self
            .try_request(json!({"cmd": "bridges"}), Duration::from_secs(5))
            .map(|reply| parse_bridges(&reply))
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(_, pid)| Some((pid, procs::start_time(pid)?)))
            .collect();
        let _ = self.child.kill();
        let _ = self.child.wait();
        procs::disown(self.pid());
        self.stdin = None;
        for (pid, start) in bridges {
            crate::eventually(&format!("bridge {pid} ended with the app"), PATIENCE, || {
                !procs::alive(pid, start)
            });
        }
    }

    /// Starts the app again with the same `<h>` and arguments; the previous process must have exited (call
    /// [`AppDriver::kill`] or quit it first).
    #[track_caller]
    pub fn relaunch(&mut self) {
        let exited = self.child.try_wait().must("try_wait on the app");
        assert!(exited.is_some(), "relaunch: the app (pid {}) still runs", self.pid());
        let args: Vec<&str> = self.args.iter().map(String::as_str).collect();
        let next = AppDriver::launch_env(&self.home, &args, &self.env);
        // The old process is reaped; dropping it runs no kill.
        let _ = std::mem::replace(self, next);
    }
}

/// `(env, pid)` of each bridge in a `bridges` reply.
fn parse_bridges(reply: &Value) -> Vec<(String, u32)> {
    reply
        .as_array()
        .must("bridges is an array")
        .iter()
        .map(|b| {
            (
                b["env"].as_str().must("bridge env").to_owned(),
                u32::try_from(b["pid"].as_u64().must("bridge pid")).must("pid"),
            )
        })
        .collect()
}

impl Drop for AppDriver {
    fn drop(&mut self) {
        // Closing stdin ends the control loop; a hung app is killed.
        self.stdin = None;
        if self.wait_exit(Duration::from_secs(5)).is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
        procs::disown(self.pid());
        // The transcript is complete once its writer has drained the channel.
        self.transcript = None;
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
    }
}

/// Whether the drawn frame of `state` shows `ui_id`.
pub fn shown(state: &Value, ui_id: &str) -> bool {
    state["ids"]
        .as_array()
        .is_some_and(|ids| ids.iter().any(|i| i["id"] == ui_id && i["visible"] == true))
}

fn installed_app(home: &TestHome) -> PathBuf {
    // Fails with "run `just e2e-build`" when the binary under test is missing.
    crate::bin("zookeepr-app");
    let exe = home
        .path("install")
        .join(format!("zookeepr-app{}", std::env::consts::EXE_SUFFIX));
    assert!(
        exe.is_file(),
        "{} is missing: the app is installed when the home is built",
        exe.display()
    );
    exe
}

/// The default chord of `action` in `docs/ui/ui-spec.toml [keys]`, in GPUI syntax (`Ctrl+Shift+T` →
/// `ctrl-shift-t`); the first chord when several are listed.
#[track_caller]
pub fn chord_for(action: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
    let text = std::fs::read_to_string(&path).must(format!("read {}", path.display()));
    let spec: toml::Table = text.parse().must("ui-spec.toml");
    let entry = spec
        .get("keys")
        .and_then(|k| k.get(action))
        .must(format!("ui-spec.toml [keys] has no {action:?}"));
    let first = match entry {
        toml::Value::String(s) => s.as_str(),
        toml::Value::Array(items) => items.first().and_then(toml::Value::as_str).must("a chord"),
        other => panic!("ui-spec.toml [keys] {action:?} = {other}"),
    };
    assert_ne!(first, "none", "{action:?} has no default chord");
    gpui_chord(first)
}

/// `Ctrl+Shift+T` → `ctrl-shift-t`, `Ctrl++` → `ctrl-+`, `Ctrl+-` → `ctrl--`.
pub fn gpui_chord(spec: &str) -> String {
    let (mods, key) = match spec.strip_suffix("++") {
        Some(mods) => (mods, "+"),
        None => spec.rsplit_once('+').unwrap_or(("", spec)),
    };
    mods.split('+')
        .filter(|m| !m.is_empty())
        .chain(std::iter::once(key))
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join("-")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chords_in_gpui_syntax() {
        assert_eq!(gpui_chord("Ctrl+Shift+T"), "ctrl-shift-t");
        assert_eq!(gpui_chord("Ctrl+Tab"), "ctrl-tab");
        assert_eq!(gpui_chord("Ctrl+Shift+]"), "ctrl-shift-]");
        assert_eq!(gpui_chord("Ctrl++"), "ctrl-+");
        assert_eq!(gpui_chord("Ctrl+-"), "ctrl--");
        assert_eq!(gpui_chord("Enter"), "enter");
    }

    #[test]
    fn chords_come_from_the_spec() {
        assert_eq!(chord_for("tab.new"), "ctrl-shift-t");
        assert_eq!(chord_for("zoom.in"), "ctrl-=");
    }
}
