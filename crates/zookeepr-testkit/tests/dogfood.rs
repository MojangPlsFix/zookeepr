//! `just dogfood-check` (docs/dogfooding.md, DECISIONS "Agent decisions (2026-12-20): dogfooding", AC-ENV-21,
//! AC-ENV-22, AC-CLI-44): zookeepr is developed inside zookeepr terminals, so nothing a developer or an agent runs there may
//! reach the instance hosting them. A canary instance (its own home, core, PTY holder and one shell terminal) stands
//! in for the daily driver; representative dev workflows then run with exactly the variables a terminal of the canary
//! gives (`ZOOKEEPR_SOCKET`, `ZOOKEEPR_TERMINAL_ID`, `ZOOKEEPR_ENV`, `ZOOKEEPR_BIN_DIR` first on `PATH`,
//! `TERM_PROGRAM`) on top of the developer's own environment: a slice of `just test-unit`, `just test-int core`, one
//! journey, a `just dev` launch (Windows: `ci/dev-launch.ps1`, as `ci/win.sh launch` runs it) and the holder audit.
//! Afterwards the canary's core and holder are the same processes, its terminal still runs and was sent no signal,
//! its core accepted no connection, and its state and hook files are byte for byte the same. Last, from inside its
//! terminal, `core stop` is refused and `core restart` keeps the terminal.
//!
//! Run outside cargo and nextest (the recipe copies the binary): the workflows run nextest themselves, and on
//! Windows a persistent core cannot start inside cargo's kill-on-close job. On Windows the test joins a job that
//! allows breakaway, as nextest gives each test.
#![cfg(any(target_os = "linux", windows))]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use zookeepr_testkit::{Cli, Instance, Must, PATIENCE, TERMINAL_VARS, TerminalEnv, TestApp, fnv64, wait_for};

/// How long the dev app gets to build (a cold `cargo run`) and connect its own core.
const LAUNCH_DEADLINE: Duration = Duration::from_secs(900);
/// What a `core.log` line of an accepted connection says (`zookeepr::ipc::conn` at debug).
const CONNECTED: &str = "client connected";

/// The checkout: `target/..`.
fn checkout() -> PathBuf {
    let target = zookeepr_testkit::workspace_target();
    target.parent().must("the workspace root").to_path_buf()
}

/// The canary's terminal as its programs see it: this process's environment (the developer's) without any
/// terminal variables it has, plus the canary terminal's, with its bin dir first on `PATH`.
fn terminal_env(t: &TerminalEnv) -> BTreeMap<String, String> {
    let is_path = |k: &str| k.eq_ignore_ascii_case("PATH");
    let mut env: BTreeMap<String, String> = std::env::vars()
        .filter(|(k, _)| !TERMINAL_VARS.contains(&k.as_str()) && !k.starts_with("TERM_PROGRAM") && !is_path(k))
        .collect();
    for key in TERMINAL_VARS
        .iter()
        .copied()
        .chain(["TERM_PROGRAM", "TERM_PROGRAM_VERSION"])
    {
        env.insert(
            key.to_owned(),
            t.get(key).must(format!("the canary terminal has {key}")).to_owned(),
        );
    }
    let sep = if cfg!(windows) { ";" } else { ":" };
    let path = std::env::var("PATH").unwrap_or_default();
    env.insert("PATH".to_owned(), format!("{}{sep}{path}", env["ZOOKEEPR_BIN_DIR"]));
    env
}

/// `program args…` in the checkout with exactly `env`.
fn command(program: &str, args: &[&str], env: &BTreeMap<String, String>) -> Command {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(checkout())
        .env_clear()
        .envs(env)
        .stdin(Stdio::null());
    cmd
}

/// Runs one workflow to its end; it must succeed.
#[track_caller]
fn workflow(what: &str, program: &str, args: &[&str], env: &BTreeMap<String, String>) {
    eprintln!("dogfood: == {what}: {program} {}", args.join(" "));
    let start = Instant::now();
    let status = command(program, args, env).status().must(format!("start {what}"));
    eprintln!("dogfood: {what}: {status} after {:.0?}", start.elapsed());
    assert!(status.success(), "{what} failed: {status}");
}

/// Every file of `dirs` (relative path → content hash), but the logs: what a foreign process could have changed.
fn files(dirs: &[&Path]) -> BTreeMap<String, u64> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, u64>) {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                walk(root, &path, out);
            } else if !name.starts_with("core.log") {
                let rel = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().into_owned();
                out.insert(rel, fnv64(&std::fs::read(&path).unwrap_or_default()));
            }
        }
    }
    let mut out = BTreeMap::new();
    for dir in dirs {
        walk(dir.parent().unwrap_or(dir), dir, &mut out);
    }
    out
}

/// The `core.log` lines of accepted connections.
fn connections(canary: &Instance) -> usize {
    canary.core_log().lines().filter(|l| l.contains(CONNECTED)).count()
}

/// The holders of the canary: (pid, start).
fn holders(canary: &Instance) -> Vec<(u32, u64)> {
    let mut found: Vec<(u32, u64)> = canary
        .holder_processes()
        .iter()
        .map(|p| (p.pid, p.stat.start))
        .collect();
    found.sort_unstable();
    found
}

/// The shell's pid and start time, as it wrote it.
fn shell(canary: &Instance) -> (u32, u64) {
    let pid: u32 = wait_for("the shell's pid", PATIENCE, || {
        std::fs::read_to_string(canary.path("test/shell.pid"))
            .ok()?
            .trim()
            .parse()
            .ok()
    });
    (pid, zookeepr_testkit::procs::start_time(pid).must("the shell runs"))
}

/// The terminal still runs its shell: a line sent to it runs.
#[track_caller]
fn answers(canary: &Instance, t: &str, n: u32) {
    let marker = canary.path(&format!("test/alive-{n}"));
    let marker_s = marker.to_str().must("UTF-8");
    let line = if cfg!(windows) {
        format!(
            "Set-Content -LiteralPath {} 'alive'",
            zookeepr_testkit::ps_quote(marker_s)
        )
    } else {
        format!("echo alive > {}", zookeepr_testkit::sh_quote(marker_s))
    };
    canary.cli().args(["terminal", "send", t, &line]).run().assert_ok();
    wait_for("the canary terminal to answer", PATIENCE, || {
        marker.exists().then_some(())
    });
}

/// The shell prefix of the canary terminal: records its pid and (Unix) every signal it gets.
fn shell_prefix(canary: &Instance) -> String {
    let pid = canary.path("test/shell.pid");
    let pid = pid.to_str().must("UTF-8");
    if cfg!(windows) {
        return format!(
            "$PID | Set-Content -NoNewline -LiteralPath {}; ",
            zookeepr_testkit::ps_quote(pid)
        );
    }
    let signals = canary.path("test/signals");
    let signals = zookeepr_testkit::sh_quote(signals.to_str().must("UTF-8"));
    let traps: String = [
        "HUP", "INT", "QUIT", "TERM", "USR1", "USR2", "ALRM", "PIPE", "CONT", "TSTP",
    ]
    .iter()
    .map(|sig| format!("trap 'echo {sig} >> {signals}' {sig}; "))
    .collect();
    format!("echo $$ > {}; {traps}", zookeepr_testkit::sh_quote(pid))
}

/// A display for the dev app: the developer's, else a private Xvfb (its process, to stop afterwards).
#[cfg(unix)]
fn display(env: &mut BTreeMap<String, String>) -> Option<std::process::Child> {
    if env.contains_key("DISPLAY") || env.contains_key("WAYLAND_DISPLAY") {
        return None;
    }
    use std::io::Read;
    let mut xvfb = Command::new("Xvfb")
        .args(["-displayfd", "1", "-nolisten", "tcp", "-screen", "0", "1280x800x24"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .must("the dev launch needs a display: set DISPLAY, or install Xvfb");
    let mut number = String::new();
    let mut out = xvfb.stdout.take().must("Xvfb stdout");
    let mut byte = [0u8; 1];
    while out.read(&mut byte).is_ok_and(|n| n == 1) && byte[0] != b'\n' {
        number.push(char::from(byte[0]));
    }
    env.insert("DISPLAY".to_owned(), format!(":{}", number.trim()));
    Some(xvfb)
}

/// The `just dev` launch (Unix) or `ci/dev-launch.ps1` (Windows, as `ci/win.sh launch` runs it) with the dev home
/// `home`: it must connect its own core, never the canary's. Stops the app and that core afterwards.
fn dev_launch(canary: &Instance, env: &BTreeMap<String, String>, home: &Path) {
    eprintln!("dogfood: == dev launch into {}", home.display());
    let start = Instant::now();
    #[cfg(unix)]
    let (mut app, xvfb) = {
        use std::os::unix::process::CommandExt;
        let mut env = env.clone();
        let xvfb = display(&mut env);
        env.insert("ZK_DEV_HOME".to_owned(), home.to_string_lossy().into_owned());
        if env.contains_key("ZOOKEEPR_NEXTEST_ARCHIVE") {
            // CI: nothing is built; the e2e build's app runs the `zookeepr` beside it.
            let app = zookeepr_testkit::bin_dir().join("zookeepr-app");
            env.insert("ZK_DEV_APP".to_owned(), app.to_string_lossy().into_owned());
        }
        let app = command("just", &["dev"], &env)
            .process_group(0)
            .spawn()
            .must("start just dev");
        (app, xvfb)
    };
    #[cfg(windows)]
    let app = {
        // The isolated dev home lists no WSL distro: the launch must not deploy into the developer's distros.
        let config = home.join("config");
        std::fs::create_dir_all(&config).must("create the dev config dir");
        let listed = Command::new("wsl.exe").args(["--list", "--quiet"]).output().ok();
        let utf16: Vec<u16> = listed
            .map(|o| {
                o.stdout
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_le_bytes(*c))
                    .collect()
            })
            .unwrap_or_default();
        let hidden: Vec<String> = String::from_utf16_lossy(&utf16)
            .lines()
            .map(|d| d.trim_matches(|c: char| c.is_whitespace() || c == '\0'))
            .filter(|d| !d.is_empty())
            .map(|d| format!("\"wsl:{d}\""))
            .collect();
        std::fs::write(
            config.join("config.toml"),
            format!("[environments]\nhidden = [{}]\n", hidden.join(", ")),
        )
        .must("write the dev config");
        let dir = zookeepr_testkit::bin_dir();
        let script = checkout().join("ci").join("dev-launch.ps1");
        let out = command(
            "powershell.exe",
            &[
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
                script.to_str().must("UTF-8"),
                "-Dir",
                dir.to_str().must("UTF-8"),
                "-ZkHome",
                home.to_str().must("UTF-8"),
                "-Isolated",
            ],
            env,
        )
        .output()
        .must("run ci/dev-launch.ps1");
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(
            out.status.success(),
            "ci/dev-launch.ps1 failed: {text}{}",
            String::from_utf8_lossy(&out.stderr)
        );
        text.lines()
            .last()
            .and_then(|l| l.trim().parse::<u32>().ok())
            .must(format!("the app's pid in {text:?}"))
    };
    // The dev core: started by the app in its own home.
    let dev = |args: &[&str]| {
        let out = canary
            .command(canary.zookeepr())
            .args(args)
            .env("ZOOKEEPR_HOME", home)
            .output()
            .must("run zookeepr in the dev home");
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap_or_default()
    };
    let foreign = connections(canary);
    let connected = loop {
        if dev(&["core", "status"])["result"]["running"] == true {
            break Ok(());
        }
        // A launch that reaches the canary instead (an inherited `ZOOKEEPR_SOCKET`) fails at once.
        if connections(canary) != foreign {
            break Err("the dev app connected the canary's core instead of its own");
        }
        #[cfg(unix)]
        if let Some(status) = app.try_wait().must("poll just dev") {
            panic!(
                "just dev exited ({status}) before its app connected a core in {}",
                home.display()
            );
        }
        if start.elapsed() > LAUNCH_DEADLINE {
            break Err("the dev app connected no core of its own in time");
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    eprintln!("dogfood: dev launch: {connected:?} after {:.0?}", start.elapsed());
    #[cfg(unix)]
    {
        let group = rustix::process::Pid::from_raw(i32::try_from(app.id()).must("pid")).must("a pid");
        let _ = rustix::process::kill_process_group(group, rustix::process::Signal::TERM);
        let _ = app.wait();
        if let Some(mut xvfb) = xvfb {
            let _ = xvfb.kill();
            let _ = xvfb.wait();
        }
    }
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill.exe")
            .args(["/PID", &app.to_string(), "/T", "/F"])
            .output();
    }
    dev(&["core", "stop"]);
    if let Err(why) = connected {
        panic!("{why} ({LAUNCH_DEADLINE:?}):\n{}", canary.core_log());
    }
}

#[test]
#[ignore = "run by `just dogfood-check`: it runs other suites"]
fn dogfood_check() {
    // Windows: in a job that allows breakaway, as nextest runs every test. Outside it the immediate job is the
    // launcher's (a CI runner step's forbids breakaway), where the canary's autostarted core is refused
    // (`breakaway_denied`, D10); from inside it the core breaks away into the launcher's job, as under nextest.
    #[cfg(windows)]
    let _job = {
        use zookeepr_testkit::sys_windows::{assign_current, breakaway_ok_job};
        let job = breakaway_ok_job().must("a breakaway job");
        assign_current(&job).must("join the breakaway job");
        job
    };
    // The run-level holder audit of `ci/holder-audit.sh` (its binary: on Windows a bare `bash` may be WSL's).
    let audit = zookeepr_testkit::bin_dir().join(format!("zk-holder-audit{}", std::env::consts::EXE_SUFFIX));
    let audit = audit.to_str().must("UTF-8").to_owned();
    let audit_mark = {
        let out = Command::new(&audit)
            .arg("--mark")
            .current_dir(checkout())
            .output()
            .must("zk-holder-audit --mark");
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };
    // The canary: its core logs every accepted connection, and it keeps its session hooks in config dirs of its own.
    let canary = Instance::builder()
        .test_name("dogfood")
        .bootstrap_env("ZOOKEEPR_LOG", "info,zookeepr::ipc::conn=debug")
        .build();
    for dir in [
        "providers/claude",
        "providers/codex",
        "providers/omp/agent",
        "providers/pi/agent",
    ] {
        std::fs::create_dir_all(canary.path(dir)).must("create a provider dir");
    }
    canary.project();
    let (t, terminal) = {
        let mut app = TestApp::connect(&canary);
        let t = app.shell(&shell_prefix(&canary));
        let env = app.terminal_env(&t);
        (t, env)
    };
    let shell_proc = shell(&canary);
    let hooks = canary.path("providers");
    wait_for("the canary's session hooks", PATIENCE, || {
        std::fs::read_to_string(hooks.join("claude").join("settings.json"))
            .ok()
            .filter(|text| text.contains("report-session"))
    });
    let holder = wait_for("the canary's PTY holder", PATIENCE, || {
        Some(holders(&canary)).filter(|h| !h.is_empty())
    });
    let core = canary.daemon();
    let core_proc = (core.pid, core.start_time);
    answers(&canary, &t, 0);
    // Settled: the app left and the hooks are written.
    wait_for("the canary to settle", PATIENCE, || {
        let before = (files(&[canary.state(), &hooks]), connections(&canary));
        std::thread::sleep(Duration::from_millis(100));
        (before == (files(&[canary.state(), &hooks]), connections(&canary))).then_some(())
    });
    let state_before = files(&[canary.state(), &hooks]);
    let connections_before = connections(&canary);
    // Positive control of the last check: the canary's own app and `cli send` above were counted.
    assert!(
        connections_before > 0,
        "no `{CONNECTED}` in core.log:\n{}",
        canary.core_log()
    );

    let env = terminal_env(&terminal);
    workflow("unit tier slice", "just", &["test-unit", "zookeepr"], &env);
    workflow("integration suite", "just", &["test-int", "core"], &env);
    workflow("journey", "just", &["e2e", "E2E-16"], &env);
    if cfg!(windows) {
        // The Windows suites that start cores of their own, run without the justfile around them.
        let direct = "binary(core_windows) | binary(launch_windows) | binary(int_pty_windows)";
        match env.get("ZOOKEEPR_NEXTEST_ARCHIVE") {
            Some(archive) => workflow(
                "Windows core suites, no just",
                "cargo",
                &[
                    "nextest",
                    "run",
                    "--archive-file",
                    archive,
                    "--workspace-remap",
                    ".",
                    "--no-tests=pass",
                    "-E",
                    direct,
                ],
                &env,
            ),
            None => workflow(
                "Windows core suites, no just",
                "cargo",
                &[
                    "nextest",
                    "run",
                    "--locked",
                    "--features",
                    "zookeepr/test-hooks",
                    "-p",
                    "zookeepr",
                    "--no-tests=pass",
                    "-E",
                    direct,
                ],
                &env,
            ),
        }
    }
    dev_launch(&canary, &env, &canary.path("test/dev-home"));
    workflow("holder audit", &audit, &["--since", &audit_mark], &env);

    // AC-ENV-21: nothing reached the canary.
    assert_eq!(
        connections(&canary),
        connections_before,
        "the canary core accepted connections:\n{}",
        canary.core_log()
    );
    let state_after = files(&[canary.state(), &hooks]);
    let changed: Vec<&String> = state_before
        .keys()
        .chain(state_after.keys())
        .filter(|k| state_before.get(*k) != state_after.get(*k))
        .collect();
    assert!(changed.is_empty(), "canary state or hook files changed: {changed:?}");
    assert_eq!(
        holders(&canary),
        holder,
        "the canary's PTY holder is not the same process"
    );
    let core = canary.daemon();
    assert_eq!(
        (core.pid, core.start_time),
        core_proc,
        "the canary core is not the same process"
    );
    assert!(
        zookeepr_testkit::procs::alive(shell_proc.0, shell_proc.1),
        "the canary terminal's shell is gone"
    );
    let signals = std::fs::read_to_string(canary.path("test/signals")).unwrap_or_default();
    assert!(signals.is_empty(), "the canary terminal's shell got signals: {signals}");
    answers(&canary, &t, 1);

    // AC-CLI-44: inside its terminal, `core stop` is refused (the core keeps running) and `core restart` keeps the
    // terminal: the PTY holder hands it to the new core.
    let refused = Cli::managed(&canary, &terminal).args(["core", "stop"]).run();
    let error = refused.assert_err("caller_inside");
    assert!(error["hint"].as_str().is_some_and(|h| h.contains("--force")), "{error}");
    assert_eq!(
        canary.daemon().pid,
        core_proc.0,
        "the refused core stop stopped the core"
    );
    let restarted = Cli::managed(&canary, &terminal)
        .args(["core", "restart"])
        .deadline(Duration::from_secs(60))
        .run();
    assert_eq!(restarted.assert_ok()["restarted"], true, "{restarted:?}");
    assert_ne!(canary.daemon().pid, core_proc.0, "core restart left the old core");
    assert!(
        zookeepr_testkit::procs::alive(shell_proc.0, shell_proc.1),
        "core restart ended the terminal's shell"
    );
    answers(&canary, &t, 2);
}
