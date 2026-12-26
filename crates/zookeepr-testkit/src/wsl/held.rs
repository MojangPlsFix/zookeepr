//! A distro kept running by one `wsl.exe` whose shell also runs the test's commands. Each new `wsl.exe` is a session
//! of the WSL service, and the service refuses one (`Wsl/Service/0xd0000225`) while it still clears the sessions of
//! an app that was killed; a command sent to a shell that runs already needs none. Under WSL1 this holds only a distro
//! that the test booted: one that the app booted goes down with the app, this shell too (E2E.md §3.3).

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::process::ExitStatusExt;
use std::process::{Child, ChildStdin, ChildStdout, ExitStatus, Output, Stdio};
use std::sync::{Arc, Mutex, PoisonError};

use zookeepr_proto::base64;

use super::{Distro, wsl_command};
use crate::{Must, PATIENCE, wait_for};

type Shells = Mutex<BTreeMap<String, Arc<Mutex<Shell>>>>;

/// The held shells of this process, by distro.
static SHELLS: Shells = Mutex::new(BTreeMap::new());

/// Runs the commands of its stdin, one base64 line each, and answers each with `<exit> <stdout> <stderr>`, base64 too.
const LOOP: &str = r#"t=$(mktemp -d) || exit 1
trap 'rm -rf "$t"' EXIT
while read -r c; do
/bin/sh -c "$(printf %s "$c" | base64 -d)" </dev/null >"$t/o" 2>"$t/e"
printf '%s %s %s\n' "$?" "$(base64 -w0 <"$t/o")" "$(base64 -w0 <"$t/e")"
done"#;

struct Shell {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
}

impl Shell {
    /// `None` when the shell is gone (the distro was terminated).
    fn run(&mut self, script: &str) -> Option<Output> {
        let stdin = self.stdin.as_mut()?;
        writeln!(stdin, "{}", base64::encode(script.as_bytes())).ok()?;
        stdin.flush().ok()?;
        let mut line = String::new();
        self.stdout.read_line(&mut line).ok()?;
        let mut words = line.strip_suffix('\n')?.splitn(3, ' ');
        let code: u32 = words.next()?.parse().ok()?;
        Some(Output {
            stdout: base64::decode(words.next()?)?,
            stderr: base64::decode(words.next()?)?,
            status: ExitStatus::from_raw(code),
        })
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        // Its loop ends at the end of its input and removes its directory; the kill is for one that hangs.
        drop(self.stdin.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn shells() -> std::sync::MutexGuard<'static, BTreeMap<String, Arc<Mutex<Shell>>>> {
    SHELLS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `script` through the held shell of `distro`, as its default user; `None` without one.
pub(super) fn run(distro: &str, script: &str) -> Option<Output> {
    let shell = Arc::clone(shells().get(distro)?);
    let out = shell.lock().unwrap_or_else(PoisonError::into_inner).run(script);
    if out.is_none() {
        shells().remove(distro);
    }
    out
}

/// The distro runs while this lives.
pub struct Held(String);

impl Drop for Held {
    fn drop(&mut self) {
        shells().remove(&self.0);
    }
}

/// Starts `distro` and keeps it running until the returned handle drops.
pub fn hold(distro: &Distro) -> Held {
    let mut child = wsl_command()
        .args(["--distribution", distro.name(), "--exec", "/bin/sh", "-c", LOOP])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .must("hold the distro");
    let stdin = child.stdin.take();
    let stdout = BufReader::new(child.stdout.take().must("the held shell's stdout"));
    let mut shell = Shell { child, stdin, stdout };
    let ready = shell.run("true").must("an answer of the held shell");
    assert!(ready.status.success(), "{ready:?}");
    shells().insert(distro.name().to_owned(), Arc::new(Mutex::new(shell)));
    wait_for(&format!("{} running", distro.name()), PATIENCE, || {
        distro.is_running().then_some(())
    });
    Held(distro.name().to_owned())
}
