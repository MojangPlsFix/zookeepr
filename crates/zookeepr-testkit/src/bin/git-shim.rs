//! `git-shim`: installed as `git` (`git.exe`) first on a daemon's `PATH` by the git suites (projects-git.md
//! §Conventions, M2.G6). Every invocation appends one JSON line to `$ZOOKEEPR_HOME/git-shim.log`:
//! `{argv, cwd, ppid, start_ns, end_ns, stdin_is_null, env:{LC_ALL, GIT_TERMINAL_PROMPT, GIT_OPTIONAL_LOCKS},
//! console_window_null?}` (the last on Windows only), then runs the real git named by `ZOOKEEPR_TEST_REAL_GIT`
//! with the same arguments and stdio and exits with its code.
//!
//! Shim-only modes, which zookeepr never reads:
//! - `SHIM_VERSION=<text>` answers `--version` with `<text>`.
//! - `SHIM_GATE=<file>` (relative to `$ZOOKEEPR_HOME`): while `<file>` exists, an invocation whose arguments
//!   contain the word on its second line (any invocation when there is none) first reads the pipe named on its
//!   first line (a testkit `Hold`: a FIFO or named pipe) to EOF. That open is how the test sees git held.
//! - `SHIM_FAIL=<file>` (relative to `$ZOOKEEPR_HOME`): while `<file>` exists, an invocation whose arguments
//!   contain the file's first line (any invocation when it is empty) prints `fatal: git-shim: forced failure` and
//!   exits 128 without running git.
//! - `SHIM_BLOAT=<file>` (relative to `$ZOOKEEPR_HOME`): while `<file>` exists, an invocation whose arguments
//!   contain the file's first line has a record of [`BLOAT`] bytes put after the first record of its output (the
//!   main checkout of a worktree listing), so that the output passes the core's cap and is cut inside it.
//! - `SHIM_GIT_CONFIG=<file>` (relative to `$ZOOKEEPR_HOME`): the real git runs with
//!   `GIT_CONFIG_GLOBAL=$ZOOKEEPR_HOME/<file>`, the fixture's isolated global config (testing/E2E.md §2.3), which a
//!   bootstrap entry cannot name before `<h>` exists.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::json;

/// Above the core's cap for one git output.
const BLOAT: usize = 9 * 1024 * 1024;

fn now_ns() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos())
}

#[cfg(unix)]
fn ppid() -> Option<u32> {
    Some(std::os::unix::process::parent_id())
}

#[cfg(windows)]
fn ppid() -> Option<u32> {
    zookeepr_testkit::sys_windows::parent_pid()
}

#[cfg(unix)]
fn stdin_is_null() -> bool {
    std::fs::read_link("/proc/self/fd/0").is_ok_and(|p| p == std::path::Path::new("/dev/null"))
}

#[cfg(windows)]
fn stdin_is_null() -> bool {
    zookeepr_testkit::sys_windows::stdin_is_null()
}

fn var(key: &str) -> Option<String> {
    std::env::var(key).ok()
}

/// The lines of the mode file `key` names (relative to `$ZOOKEEPR_HOME`), while it exists.
fn mode_file(key: &str) -> Option<Vec<String>> {
    let home = var("ZOOKEEPR_HOME").map(PathBuf::from).unwrap_or_default();
    let text = std::fs::read_to_string(home.join(var(key)?)).ok()?;
    Some(text.lines().map(|l| l.trim().to_owned()).collect())
}

/// Whether `word` (none or empty: anything) is one of `args`.
fn picks(word: Option<&String>, args: &[String]) -> bool {
    word.is_none_or(|w| w.is_empty() || args.iter().any(|a| a == w))
}

/// Whether `SHIM_FAIL` forces this invocation to fail.
fn forced_failure(args: &[String]) -> bool {
    mode_file("SHIM_FAIL").is_some_and(|lines| picks(lines.first(), args))
}

/// Runs `git` to completion and writes its output with the `SHIM_BLOAT` record after the first one.
fn bloated(git: &mut Command) -> std::io::Result<i32> {
    let out = git.stderr(std::process::Stdio::inherit()).output()?;
    let first = out.stdout.windows(2).position(|w| w == b"\n\n").map_or(0, |i| i + 2);
    let mut stdout = std::io::stdout().lock();
    stdout.write_all(&out.stdout[..first])?;
    write!(stdout, "worktree /shim-bloat\nfiller {}\n\n", "x".repeat(BLOAT))?;
    stdout.write_all(&out.stdout[first..])?;
    Ok(out.status.code().unwrap_or(128))
}

/// The pipe `SHIM_GATE` holds this invocation on, if any.
fn gate(args: &[String]) -> Option<String> {
    let lines = mode_file("SHIM_GATE")?;
    picks(lines.get(1), args).then(|| lines.first().cloned()).flatten()
}

fn log(line: &serde_json::Value) {
    let Some(home) = var("ZOOKEEPR_HOME") else { return };
    let path = PathBuf::from(home).join("git-shim.log");
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        // One write per line: appends of whole lines never interleave.
        let _ = file.write_all(format!("{line}\n").as_bytes());
    }
}

fn run(args: &[OsString], text: &[String]) -> i32 {
    if let Some(pipe) = gate(text) {
        let mut sink = Vec::new();
        if let Ok(mut pipe) = std::fs::File::open(pipe) {
            // The test releases by writing and closing; a broken pipe is a release too.
            let _ = pipe.read_to_end(&mut sink);
        }
    }
    if forced_failure(text) {
        eprintln!("fatal: git-shim: forced failure");
        return 128;
    }
    if text.iter().any(|a| a == "--version")
        && let Some(version) = var("SHIM_VERSION")
    {
        println!("{version}");
        return 0;
    }
    let Some(real) = std::env::var_os("ZOOKEEPR_TEST_REAL_GIT") else {
        eprintln!("git-shim: ZOOKEEPR_TEST_REAL_GIT is not set");
        return 127;
    };
    let mut git = Command::new(real);
    if let (Some(home), Some(file)) = (var("ZOOKEEPR_HOME"), var("SHIM_GIT_CONFIG")) {
        git.env("GIT_CONFIG_GLOBAL", PathBuf::from(home).join(file));
    }
    git.args(args);
    let code = if mode_file("SHIM_BLOAT").is_some_and(|lines| picks(lines.first(), text)) {
        bloated(&mut git)
    } else {
        git.status().map(|status| status.code().unwrap_or(128))
    };
    match code {
        Ok(code) => code,
        Err(err) => {
            eprintln!("git-shim: cannot run the real git: {err}");
            127
        }
    }
}

fn main() {
    let start_ns = now_ns();
    let argv: Vec<OsString> = std::env::args_os().collect();
    let text: Vec<String> = argv.iter().map(|a| a.to_string_lossy().into_owned()).collect();
    let code = run(&argv[1..], &text[1..]);
    let line = json!({
        "argv": text,
        "cwd": std::env::current_dir().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default(),
        "ppid": ppid(),
        "start_ns": start_ns.to_string(),
        "end_ns": now_ns().to_string(),
        "stdin_is_null": stdin_is_null(),
        "exit": code,
        "env": {
            "LC_ALL": var("LC_ALL"),
            "GIT_TERMINAL_PROMPT": var("GIT_TERMINAL_PROMPT"),
            "GIT_OPTIONAL_LOCKS": var("GIT_OPTIONAL_LOCKS"),
            "GIT_CONFIG_NOSYSTEM": var("GIT_CONFIG_NOSYSTEM"),
            "SHIM_GIT_CONFIG": var("SHIM_GIT_CONFIG"),
        },
    });
    #[cfg(windows)]
    let line = {
        let mut line = line;
        line["console_window_null"] = zookeepr_testkit::sys_windows::console_window_null().into();
        line
    };
    log(&line);
    std::process::exit(code);
}
