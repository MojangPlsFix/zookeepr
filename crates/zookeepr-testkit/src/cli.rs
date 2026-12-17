//! `Cli` (testing/E2E.md §2.5): the real `zookeepr` binary of `<h>/install/`, unmanaged (`ZOOKEEPR_HOME` set,
//! `ZOOKEEPR_SOCKET` unset) or managed (the environment of a terminal, as its program saw it). It never inherits the
//! developer's environment. Every run is appended to `<h>/artifacts/cli.jsonl` and the journey timeline.

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::instance::TestHome;
use crate::{Must, PATIENCE, journey, procs, wait_for};

/// The error codes that exit 3 (transport); every other command error exits 1 (D43, PLAN §Conventions).
pub const TRANSPORT_CODES: [&str; 4] = ["unavailable", "sandbox_denied", "proto_mismatch", "breakaway_denied"];

/// The exit code the CLI uses for error `code`.
pub fn exit_for(code: &str) -> i32 {
    if TRANSPORT_CODES.contains(&code) { 3 } else { 1 }
}

/// `KEY=value` records separated by NUL (`env -0`).
pub fn parse_env0(bytes: &[u8]) -> BTreeMap<String, String> {
    bytes
        .split(|&b| b == 0)
        .filter_map(|rec| {
            let rec = String::from_utf8_lossy(rec);
            let (k, v) = rec.split_once('=')?;
            (!k.is_empty()).then(|| (k.to_owned(), v.to_owned()))
        })
        .collect()
}

/// The environment of a terminal's program, as dumped by the kit's eval shell (`<h>/test/env/<id>.env`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalEnv {
    pub terminal: String,
    pub vars: BTreeMap<String, String>,
}

impl TerminalEnv {
    /// Where the eval shell of terminal `id` dumps its environment, under `<h>`.
    pub fn path(root: &Path, id: &str) -> std::path::PathBuf {
        root.join("test").join("env").join(format!("{id}.env"))
    }

    /// Waits for terminal `id`'s dump.
    pub fn load(home: &TestHome, id: &str) -> TerminalEnv {
        let path = TerminalEnv::path(home.root(), id);
        let bytes = wait_for(&format!("the env dump of {id}"), PATIENCE, || std::fs::read(&path).ok());
        TerminalEnv {
            terminal: id.to_owned(),
            vars: parse_env0(&bytes),
        }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.vars.get(key).map(String::as_str)
    }
}

/// The environment of a managed call: `base` without `ZOOKEEPR_HOME`, plus the terminal's `ZOOKEEPR_*` variables
/// and `PATH` (on Windows matched without case, as Windows names it `Path`).
pub fn managed_env(base: &[(String, String)], t: &TerminalEnv) -> BTreeMap<String, String> {
    let mut env: BTreeMap<String, String> = base.iter().cloned().collect();
    env.remove("ZOOKEEPR_HOME");
    let is_path = |k: &str| k == "PATH" || (cfg!(windows) && k.eq_ignore_ascii_case("PATH"));
    for (k, v) in &t.vars {
        if k.starts_with("ZOOKEEPR_") {
            env.insert(k.clone(), v.clone());
        } else if is_path(k) {
            env.insert("PATH".to_owned(), v.clone());
        }
    }
    env
}

/// What `env` changes against `base`: new or different values, and `null` for removed keys.
pub fn env_diff(base: &[(String, String)], env: &BTreeMap<String, String>) -> serde_json::Map<String, Value> {
    let base: BTreeMap<&str, &str> = base.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let mut diff = serde_json::Map::new();
    for (k, v) in env {
        if base.get(k.as_str()) != Some(&v.as_str()) {
            diff.insert(k.clone(), json!(v));
        }
    }
    for k in base.keys().filter(|k| !env.contains_key(**k)) {
        diff.insert((*k).to_owned(), Value::Null);
    }
    diff
}

/// One CLI run.
#[derive(Clone, Debug)]
pub struct CliOutput {
    pub argv: Vec<String>,
    pub exit: i32,
    pub stdout: String,
    pub stderr: String,
    /// stdout as JSON, when it is.
    pub envelope: Option<Value>,
    pub ms: u64,
}

impl CliOutput {
    /// The `result` of a success (exit 0, `ok:true`).
    #[track_caller]
    pub fn assert_ok(&self) -> &Value {
        let envelope = self.envelope();
        assert!(
            self.exit == 0 && envelope["ok"] == true,
            "{:?} failed: {self:?}",
            self.argv
        );
        &envelope["result"]
    }

    /// The `error` of a failure with `code`, checking exit 1 or 3 per the code.
    #[track_caller]
    pub fn assert_err(&self, code: &str) -> &Value {
        let envelope = self.envelope();
        assert_eq!(envelope["ok"], false, "{:?}: {self:?}", self.argv);
        assert_eq!(envelope["error"]["code"], code, "{:?}: {self:?}", self.argv);
        assert_eq!(
            self.exit,
            exit_for(code),
            "{:?}: exit code for {code}: {self:?}",
            self.argv
        );
        &envelope["error"]
    }

    #[track_caller]
    fn envelope(&self) -> &Value {
        self.envelope
            .as_ref()
            .must(format!("{:?} printed no JSON envelope: {self:?}", self.argv))
    }
}

/// A `zookeepr` invocation.
pub struct Cli {
    home: TestHome,
    args: Vec<String>,
    env: BTreeMap<String, String>,
    stdin: Option<Vec<u8>>,
    deadline: Duration,
    cwd: Option<std::path::PathBuf>,
}

impl Cli {
    /// Unmanaged: the home's base environment (`ZOOKEEPR_HOME` set, `ZOOKEEPR_SOCKET` unset).
    pub fn new(home: &TestHome) -> Cli {
        Cli {
            home: home.clone(),
            args: Vec::new(),
            env: home.env().iter().cloned().collect(),
            stdin: None,
            deadline: PATIENCE,
            cwd: None,
        }
    }

    /// Managed: as terminal `t`'s program would run it, with its `ZOOKEEPR_*` variables and `PATH` (the base env
    /// without `ZOOKEEPR_HOME`, unless the terminal carries one).
    pub fn managed(home: &TestHome, t: &TerminalEnv) -> Cli {
        Cli {
            env: managed_env(home.env(), t),
            ..Cli::new(home)
        }
    }

    pub fn arg(mut self, arg: impl Into<String>) -> Cli {
        self.args.push(arg.into());
        self
    }

    pub fn args<I: IntoIterator<Item = S>, S: Into<String>>(mut self, args: I) -> Cli {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    pub fn env(mut self, key: &str, value: impl Into<String>) -> Cli {
        self.env.insert(key.to_owned(), value.into());
        self
    }

    pub fn unset(mut self, key: &str) -> Cli {
        self.env.remove(key);
        self
    }

    /// `ZOOKEEPR_SOCKET=<path>` (a managed caller; E2E-11's sandbox simulation).
    pub fn socket(self, path: impl AsRef<Path>) -> Cli {
        let path = path.as_ref().to_str().must("socket path is UTF-8").to_owned();
        self.env("ZOOKEEPR_SOCKET", path)
    }

    /// Runs in `dir` instead of the home's project (or `<h>`): the caller's cwd the daemon places a terminal by.
    pub fn cwd(mut self, dir: impl AsRef<Path>) -> Cli {
        self.cwd = Some(dir.as_ref().to_owned());
        self
    }

    pub fn stdin(mut self, bytes: impl Into<Vec<u8>>) -> Cli {
        self.stdin = Some(bytes.into());
        self
    }

    pub fn deadline(mut self, deadline: Duration) -> Cli {
        self.deadline = deadline;
        self
    }

    /// Runs to completion; panics when it cannot start or outlives its deadline.
    #[track_caller]
    pub fn run(self) -> CliOutput {
        let argv = self.args.clone();
        self.try_run().unwrap_or_else(|err| panic!("zookeepr {argv:?}: {err}"))
    }

    /// [`Cli::run`] without panicking.
    pub fn try_run(self) -> Result<CliOutput, String> {
        let start = Instant::now();
        let mut child = self
            .home
            .command(self.home.zookeepr())
            .env_clear()
            .envs(&self.env)
            .current_dir(self.cwd.clone().unwrap_or_else(|| self.home.cli_dir()))
            .args(&self.args)
            .stdin(if self.stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|err| format!("spawn: {err}"))?;
        procs::own(child.id());
        let writer = child.stdin.take().zip(self.stdin.clone()).map(|(mut pipe, bytes)| {
            std::thread::spawn(move || {
                let _ = pipe.write_all(&bytes);
            })
        });
        let read = |pipe: Option<Box<dyn Read + Send>>| {
            std::thread::spawn(move || {
                let mut out = Vec::new();
                if let Some(mut pipe) = pipe {
                    let _ = pipe.read_to_end(&mut out);
                }
                out
            })
        };
        let stdout = read(child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
        let stderr = read(child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) if start.elapsed() >= self.deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break Err(format!("still running after {:?}", self.deadline));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(2)),
                Err(err) => break Err(format!("wait: {err}")),
            }
        };
        procs::disown(child.id());
        if let Some(writer) = writer {
            let _ = writer.join();
        }
        let stdout = String::from_utf8_lossy(&stdout.join().unwrap_or_default()).into_owned();
        let stderr = String::from_utf8_lossy(&stderr.join().unwrap_or_default()).into_owned();
        let ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        let exit = status.as_ref().ok().and_then(|s| s.code()).unwrap_or(-1);
        let out = CliOutput {
            argv: self.args.clone(),
            exit,
            envelope: serde_json::from_str(stdout.trim()).ok(),
            stdout,
            stderr,
            ms,
        };
        self.log(&out);
        status.map(|_| out)
    }

    fn log(&self, out: &CliOutput) {
        let record = json!({
            "argv": out.argv, "env_diff": env_diff(self.home.env(), &self.env), "exit": out.exit,
            "stdout": out.stdout, "stderr": out.stderr,
            "ms": out.ms,
        });
        journey::record("cli", json!({"argv": out.argv, "exit": out.exit, "ms": out.ms}));
        if let Ok(mut file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.home.path("artifacts/cli.jsonl"))
        {
            let _ = writeln!(file, "{record}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_codes_per_error_code() {
        for code in TRANSPORT_CODES {
            assert_eq!(exit_for(code), 3);
        }
        assert_eq!(exit_for("bad_request"), 1);
        assert_eq!(exit_for("terminal_not_found"), 1);
    }

    fn pairs(v: &[(&str, &str)]) -> Vec<(String, String)> {
        v.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
    }

    #[test]
    fn managed_env_takes_the_terminals_zookeepr_vars_and_path() {
        let base = pairs(&[("ZOOKEEPR_HOME", "/h"), ("HOME", "/h/home"), ("PATH", "/usr/bin")]);
        let t = TerminalEnv {
            terminal: "t_1".to_owned(),
            vars: pairs(&[
                ("ZOOKEEPR_SOCKET", "/h/run/core.sock"),
                ("ZOOKEEPR_TERMINAL_ID", "t_1"),
                ("PATH", "/h/core/v/bin:/usr/bin"),
                ("TERM", "xterm-256color"),
                ("SHLVL", "2"),
            ])
            .into_iter()
            .collect(),
        };
        assert_eq!(t.get("SHLVL"), Some("2"));
        assert_eq!(t.get("NOPE"), None);
        let env = managed_env(&base, &t);
        assert_eq!(
            env.into_iter().collect::<Vec<_>>(),
            pairs(&[
                ("HOME", "/h/home"),
                ("PATH", "/h/core/v/bin:/usr/bin"),
                ("ZOOKEEPR_SOCKET", "/h/run/core.sock"),
                ("ZOOKEEPR_TERMINAL_ID", "t_1"),
            ])
        );
        assert_eq!(
            TerminalEnv::path(Path::new("/h"), "t_1"),
            Path::new("/h/test/env/t_1.env")
        );
    }

    #[test]
    fn env_diff_shows_changes_and_removals() {
        let base = pairs(&[("A", "1"), ("B", "2"), ("C", "3")]);
        let env: BTreeMap<String, String> = pairs(&[("A", "1"), ("B", "x"), ("D", "4")]).into_iter().collect();
        assert_eq!(
            Value::Object(env_diff(&base, &env)),
            json!({"B": "x", "C": null, "D": "4"})
        );
        let same: BTreeMap<String, String> = base.iter().cloned().collect();
        assert!(env_diff(&base, &same).is_empty());
    }

    #[test]
    fn env0_records() {
        let vars = parse_env0(b"A=1\0B=x=y\0\0=bad\0NOEQ\0C=\0");
        assert_eq!(
            vars.into_iter().collect::<Vec<_>>(),
            vec![
                ("A".to_owned(), "1".to_owned()),
                ("B".to_owned(), "x=y".to_owned()),
                ("C".to_owned(), String::new())
            ]
        );
    }

    fn out(exit: i32, stdout: &str) -> CliOutput {
        CliOutput {
            argv: vec!["x".to_owned()],
            exit,
            stdout: stdout.to_owned(),
            stderr: String::new(),
            envelope: serde_json::from_str(stdout).ok(),
            ms: 0,
        }
    }

    #[test]
    fn assertions_check_exit_and_envelope() {
        assert_eq!(out(0, r#"{"ok":true,"result":[1]}"#).assert_ok(), &json!([1]));
        let denied = out(3, r#"{"ok":false,"error":{"code":"sandbox_denied","hint":"h"}}"#);
        assert_eq!(denied.assert_err("sandbox_denied")["hint"], "h");
        let fails =
            |o: CliOutput, f: fn(&CliOutput)| std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&o))).is_err();
        assert!(fails(out(1, r#"{"ok":true,"result":1}"#), |o| {
            o.assert_ok();
        }));
        assert!(fails(out(0, r#"{"ok":false}"#), |o| {
            o.assert_ok();
        }));
        assert!(fails(out(0, "not json"), |o| {
            o.assert_ok();
        }));
        assert!(fails(
            out(1, r#"{"ok":false,"error":{"code":"sandbox_denied"}}"#),
            |o| {
                o.assert_err("sandbox_denied");
            }
        ));
        assert!(fails(out(3, r#"{"ok":false,"error":{"code":"unavailable"}}"#), |o| {
            o.assert_err("sandbox_denied");
        }));
        assert!(fails(out(3, r#"{"ok":true,"result":1}"#), |o| {
            o.assert_err("sandbox_denied");
        }));
    }
}
