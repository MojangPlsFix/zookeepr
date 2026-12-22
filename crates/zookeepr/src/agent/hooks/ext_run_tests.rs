//! The shipped extension, run by a real JavaScript runtime with a fake `pi` object, as omp and Pi run it. The fake
//! `zookeepr` in `ZOOKEEPR_BIN_DIR` records its arguments. Needs `node` or `bun`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};
use zookeepr_testkit::skip_without;

use super::super::super::harness::Harness;
use super::text;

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

/// The fake `zookeepr`: a copy of the runtime under that name, run in a directory where `agent.js` (its first
/// argument) appends the rest of them to `$OUT`.
const RECORD: &str =
    r#"require("node:fs").appendFileSync(process.env.OUT, JSON.stringify(process.argv.slice(2)) + "\n");"#;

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
        let root = std::env::temp_dir().join(format!("zk-ext-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("bin")).unwrap();
        fs::write(root.join("driver.mjs"), DRIVER).unwrap();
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
    fn run(&self, harness: Harness, extra: &[(&str, &str)], calls: &Value) -> (Value, Vec<Value>) {
        let asset = self.root.join(format!("{}.mjs", harness.key()));
        fs::write(&asset, text(harness)).unwrap();
        let log = self.root.join("log");
        let _ = fs::remove_file(&log);
        let out = Command::new(&self.runtime)
            .current_dir(&self.root)
            .args([Path::new("driver.mjs"), &asset])
            .env_remove("OMPCODE")
            .env("ZOOKEEPR_TERMINAL_ID", "t_1")
            .env("ZOOKEEPR_SOCKET", "sock")
            .env("ZOOKEEPR_BIN_DIR", self.root.join("bin"))
            .env("OUT", &log)
            .env("CALLS", calls.to_string())
            .envs(extra.iter().copied())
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
    let (events, reports) = rig.run(Harness::Pi, &[], &calls);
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
    let (events, reports) = rig.run(Harness::Omp, &[], &calls);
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

    // An omp started from another omp's shell, and a shell outside zookeepr, subscribe to nothing.
    let none = (json!([]), Vec::new());
    assert_eq!(rig.run(Harness::Omp, &[("OMPCODE", "1")], &json!([])), none);
    assert_eq!(rig.run(Harness::Pi, &[("ZOOKEEPR_TERMINAL_ID", "")], &json!([])), none);
}
