//! The shipped extension, run by a real JavaScript runtime with a fake `pi` object, as omp and Pi run it, and the shipped
//! plugin with the fake objects OpenCode 1 and 2 give it. The fake
//! `zookeepr` in `ZOOKEEPR_BIN_DIR` records its arguments. Needs `node` or `bun`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::{Value, json};
use zookeepr_testkit::skip_without;

use super::super::super::harness::{Hook, Mark};
use super::text;

fn hooked(key: &'static str, hook: Hook) -> Mark {
    Mark {
        key,
        name: key,
        hook: Some((hook, |_| None)),
        skill: zookeepr_proto::skill::SkillTarget::Agents,
    }
}

fn extension(key: &'static str) -> Mark {
    hooked(key, Hook::Extension)
}

/// Loads the extension, then raises the events of `CALLS`; prints the events it subscribed to.
const DRIVER: &str = r#"
import { pathToFileURL } from "node:url";
const handlers = {};
const extension = await import(pathToFileURL(process.argv[2]).href);
extension.default({ on: (name, handler) => { handlers[name] = handler; } });
for (const [name, event, mode, hasUI, file, id] of JSON.parse(process.env.CALLS)) {
  handlers[name]?.(event, { mode, hasUI, sessionManager: { getSessionFile: () => file, getSessionId: () => id } });
}
console.log(JSON.stringify(Object.keys(handlers).sort()));
"#;

/// Loads the plugin, starts it as version `VERSION` of OpenCode does and shows it each of `SCREENS`:
/// `[route's session, {session: [parent, status, permissions, questions]}]`. Prints what it wrote to the terminal.
const PLUGIN_DRIVER: &str = r#"
import { pathToFileURL } from "node:url";
// The driver is the clock.
const timers = new Set();
globalThis.setInterval = (tick) => { const timer = { tick }; timers.add(timer); return timer; };
globalThis.clearInterval = (timer) => timers.delete(timer);
const plugin = (await import(pathToFileURL(process.argv[2]).href)).default;
let route, sessions = {}, dispose, wrote = [];
const handlers = {};
const session = (id) => sessions[id] ?? [];
const get = (id) => sessions[id] && { id, parentID: sessions[id][0] ?? undefined };
if (process.env.VERSION === "1") {
  await plugin.tui({
    route: { get current() { return route ? { name: "session", params: { sessionID: route } } : { name: "home" }; } },
    // Its state lists no session of a subagent: `event` tells them.
    state: { session: {
      get: (id) => (session(id)[0] ? undefined : get(id)),
      status: (id) => session(id)[1] && { type: session(id)[1] },
      permission: (id) => Array(session(id)[2] ?? 0).fill({}),
      question: (id) => Array(session(id)[3] ?? 0).fill({}),
    } },
    event: { on: (type, handler) => { handlers[type] = handler; return () => { delete handlers[type]; }; } },
    renderer: { writeOut: (text) => { wrote.push(text); } },
    lifecycle: { onDispose: (stop) => { dispose = stop; } },
  });
} else {
  dispose = plugin.setup({
    data: { session: { get, status: (id) => (session(id)[1] === "busy" ? "running" : "idle") } },
    ui: { router: { current: () => (route ? { type: "session", sessionID: route } : { type: "home" }) } },
  });
}
for (const [shown, known] of JSON.parse(process.env.SCREENS)) {
  [route, sessions] = [shown, known];
  for (const id of Object.keys(known)) handlers["session.updated"]?.({ properties: { info: get(id) } });
  // Twice: what did not change is told once.
  for (const { tick } of [...timers, ...timers]) tick();
}
dispose?.();
console.log(JSON.stringify([plugin.id, ...wrote, Object.keys(handlers).length + timers.size]));
"#;

/// The fake `zookeepr`: a copy of the runtime under that name, run in a directory where `agent.js` (its first
/// argument) appends the rest of them to `$OUT`.
const RECORD: &str = r#"require("node:fs").appendFileSync(process.env.OUT, JSON.stringify(process.argv.slice(2)) + "\n");
require("node:fs").appendFileSync(process.env.OUT + ".argv", (process.env.ZOOKEEPR_AGENT_ARGV ?? "none") + "\n");"#;

/// The installed runtime's own executable.
fn runtime() -> Option<PathBuf> {
    ["node", "bun"].into_iter().find_map(|name| {
        let out = Command::new(name)
            .args(["-e", "process.stdout.write(process.execPath)"])
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| PathBuf::from(String::from_utf8_lossy(&out.stdout).into_owned()))
    })
}

struct Rig {
    root: PathBuf,
    runtime: PathBuf,
}

impl Rig {
    fn new(runtime: PathBuf) -> Rig {
        static RIGS: AtomicU32 = AtomicU32::new(0);
        let rig = RIGS.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("zk-ext-{}-{rig}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("bin")).unwrap();
        fs::write(root.join("driver.mjs"), DRIVER).unwrap();
        fs::write(root.join("plugin.mjs"), PLUGIN_DRIVER).unwrap();
        fs::write(root.join("agent.js"), RECORD).unwrap();
        let exe = root
            .join("bin")
            .join(format!("zookeepr{}", std::env::consts::EXE_SUFFIX));
        #[cfg(unix)]
        std::os::unix::fs::symlink(&runtime, &exe).unwrap();
        #[cfg(windows)]
        fs::hard_link(&runtime, &exe)
            .or_else(|_| fs::copy(&runtime, &exe).map(drop))
            .unwrap();
        Rig { root, runtime }
    }

    /// Runs `harness`'s copy with the terminal's variables and `extra`: the events it subscribed to and the argument
    /// lists `zookeepr` got, sorted (the runs overlap).
    fn run(&self, harness: &Mark, extra: &[(&str, &str)], calls: &Value) -> (Value, Vec<Value>) {
        let calls = calls.to_string();
        let env = [&[("CALLS", calls.as_str())], extra].concat();
        self.drive("driver.mjs", harness, &env)
    }

    /// What `driver` printed for `harness`'s copy, and the reports.
    fn drive(&self, driver: &str, harness: &Mark, env: &[(&str, &str)]) -> (Value, Vec<Value>) {
        let asset = self.root.join(format!("{}.mjs", harness.key));
        fs::write(&asset, text(harness)).unwrap();
        let log = self.root.join("log");
        let _ = fs::remove_file(&log);
        let out = Command::new(&self.runtime)
            .current_dir(&self.root)
            .args([Path::new(driver), &asset])
            .env_remove("OMPCODE")
            .env("ZOOKEEPR_TERMINAL_ID", "t_1")
            .env("ZOOKEEPR_SOCKET", "sock")
            .env("ZOOKEEPR_BIN_DIR", self.root.join("bin"))
            .env("OUT", &log)
            .envs(env.iter().copied())
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let mut reports: Vec<Value> = fs::read_to_string(&log)
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        reports.sort_by_key(Value::to_string);
        (serde_json::from_slice(&out.stdout).unwrap(), reports)
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn the_extension_reports_the_session_the_user_runs() {
    let Some(runtime) = runtime() else {
        return skip_without("node", "neither node nor bun is installed");
    };
    let rig = Rig::new(runtime);
    let file = if cfg!(windows) { "C:\\s\\a.jsonl" } else { "/s/a.jsonl" };

    let calls = json!([
        ["session_start", {}, "tui", false, file, "abc"],
        // Not the interactive TUI, a relative path, nothing known.
        ["session_start", {}, "print", true, file, "other"],
        ["agent_start", {}, "tui", false, "rel.jsonl", "def"],
        ["agent_start", {}, "tui", false, null, ""],
        ["session_switch", {}, "tui", false, file, "switched"],
    ]);
    let (events, reports) = rig.run(&extension("pi"), &[], &calls);
    assert_eq!(events, json!(["agent_start", "session_start"]));
    assert_eq!(
        reports,
        [
            json!(["report-session", "pi", "--id", "def"]),
            json!([
                "report-session",
                "pi",
                "--path",
                file,
                "--id",
                "abc",
                "--source",
                "startup"
            ]),
        ]
    );

    let calls = json!([
        ["session_switch", {"reason": "new"}, "", true, file, "abc"],
        ["agent_start", {}, "tui", false, file, "nested"],
    ]);
    let (events, reports) = rig.run(&extension("omp"), &[], &calls);
    assert_eq!(events, json!(["agent_start", "session_start", "session_switch"]));
    assert_eq!(
        reports,
        [json!([
            "report-session",
            "omp",
            "--path",
            file,
            "--id",
            "abc",
            "--source",
            "new"
        ])]
    );

    // What the agent itself was started with, since its command line may no longer say it (AC-RESUME-47).
    let told = fs::read_to_string(rig.root.join("log.argv")).unwrap();
    let argv = |harness: &str| json!([rig.root.join(format!("{harness}.mjs"))]).to_string();
    let mut told: Vec<&str> = told.lines().collect();
    told.sort_unstable();
    assert_eq!(told, [argv("omp"), argv("pi"), argv("pi")]);

    // An omp started from another omp's shell, and a shell outside zookeepr, subscribe to nothing.
    let none = (json!([]), Vec::new());
    assert_eq!(rig.run(&extension("omp"), &[("OMPCODE", "1")], &json!([])), none);
    assert_eq!(
        rig.run(&extension("pi"), &[("ZOOKEEPR_TERMINAL_ID", "")], &json!([])),
        none
    );
}

#[test]
fn the_plugin_reports_the_session_on_the_screen_and_the_status_version_1_does_not() {
    let Some(runtime) = runtime() else {
        return skip_without("node", "neither node nor bun is installed");
    };
    let rig = Rig::new(runtime);
    let run = |version: &str, terminal: &str| {
        let screens = json!([
            [null, {"other": [null, "busy", 1]}],
            ["root", {"root": [null, "busy"], "other": [null, "busy", 1]}],
            // Its subagent asks; the user looks at the subagent's session.
            ["root", {"root": [null, "busy"], "child": ["root", "busy", 1]}],
            ["child", {"root": [null, "busy"], "child": ["root", "busy", 0, 1]}],
            // A request that outlived its turn.
            ["root", {"root": [null, "idle", 1], "child": ["root", "idle"]}],
            ["root", {"root": [null, "retry"]}],
            // The first one goes on while another is on the screen, or none.
            ["second", {"second": [null, null], "root": [null, "busy"]}],
            [null, {"second": [null, null], "root": [null, "idle"]}],
        ])
        .to_string();
        let env = [
            ("VERSION", version),
            ("SCREENS", &screens),
            ("ZOOKEEPR_TERMINAL_ID", terminal),
        ];
        rig.drive("plugin.mjs", &hooked("opencode", Hook::TuiPlugin), &env)
    };
    let told = |id: &str| json!(["report-session", "opencode", "--id", id]);
    let status = |status: &str| format!("\u{1b}]7501;state={status}\u{1b}\\");
    let id = "zookeepr.session";

    let (wrote, reports) = run("1", "t_1");
    let states = [
        "idle:app=opencode",
        "working:app=opencode",
        "blocked:kind=permission:app=opencode",
        "blocked:kind=question:app=opencode",
        "idle:app=opencode",
        "working:app=opencode",
        "idle:app=opencode",
        "clear",
    ];
    let mut want = vec![json!(id)];
    want.extend(states.map(|state| json!(status(state))));
    want.push(json!(0));
    assert_eq!(wrote, Value::Array(want));
    assert_eq!(reports, [told("root"), told("root"), told("second")]);

    // Version 2 writes its status itself, and a retry is no turn of its own there.
    let (wrote, reports) = run("2", "t_1");
    assert_eq!(wrote, json!([id, 0]));
    assert_eq!(reports, [told("root"), told("second")]);

    for version in ["1", "2"] {
        let (wrote, reports) = run(version, "");
        assert_eq!((wrote, reports), (json!([id, 0]), vec![]), "outside of zookeepr");
    }
}
