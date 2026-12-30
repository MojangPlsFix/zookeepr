//! Runs the script that takes zookeepr off a server (`vm/ssh_remove.rs`) over an `ssh` of its own: the bridge there ends
//! with the core it is to remove.

use std::ffi::OsString;
use std::io::{self, Read, Write as _};
use std::process::{Child, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use crate::conn::{Before, Launch};
use crate::ssh_deploy::{Config, random_id, version};
use crate::ssh_errand::met;
use crate::vm::server::End;
use crate::vm::ssh_args;
use crate::vm::ssh_deploy::command;
use crate::vm::ssh_end::Said;
use crate::vm::ssh_remove::{Kept, outcome, script};
use crate::vm::ssh_windows::{self, System};
use crate::wsl_deploy;

const THREAD_STACK: usize = 128 << 10;
/// What is kept of what the server prints.
const SAID_MAX: u64 = 64 << 10;

/// A running removal; its clones share it.
#[derive(Clone, Default)]
pub struct Removal(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    begun: bool,
    child: Option<Child>,
    cancelled: bool,
}

impl Removal {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// It is about to run: what becomes of it is told then.
    pub fn begin(&self) {
        self.state().begun = true;
    }

    pub fn begun(&self) -> bool {
        self.state().begun
    }

    /// Ends `ssh`, also while it asks for a password. What the server began it goes on with.
    pub fn cancel(&self) {
        let mut state = self.state();
        state.cancelled = true;
        if let Some(child) = state.child.as_mut() {
            let _ = child.kill();
        }
    }

    /// Runs the script on the server of `launch`; takes as long as that does.
    pub fn run(&self, launch: &Launch) -> Result<(), Kept> {
        let Some(Before::Server(ssh)) = &launch.deploy else {
            return Err(Kept::Refused("this is no server".to_owned()));
        };
        let cannot = |e: io::Error| Kept::NoLink(End::Ssh(format!("cannot start {}: {e}", launch.program.display())));
        let version = version(&launch.program).map_err(|why| Kept::NoLink(End::Ssh(why)))?;
        let config = Config::of(ssh, &launch.program, version);
        let id = random_id();
        // A server is connected when it is to go, so the app has met it.
        let (text, command) = match met(&ssh.destination) {
            System::Posix => {
                let text = script(&id, &ssh.root, ssh.isolated);
                let command = command(&text);
                (text, command)
            }
            System::Windows => {
                let text = ssh_windows::remove_script(&id, &ssh.root, ssh.isolated);
                let command = ssh_windows::command(&text);
                (text, command)
            }
        };
        let ours = ssh_args::args(version, &ssh.destination, ssh.asking, &command);
        let args = ssh.options.iter().cloned().chain(ours.into_iter().map(OsString::from));
        let launch = Launch {
            args: args.collect(),
            ..launch.clone()
        };
        let mut child = {
            let mut state = self.state();
            if state.cancelled {
                return Err(Kept::NoLink(End::SignIn));
            }
            let mut command = launch.command();
            command
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            let mut child = wsl_deploy::spawn(&mut command).map_err(cannot)?;
            let pipes = (child.stdin.take(), child.stdout.take(), child.stderr.take());
            state.child = Some(child);
            pipes
        };
        let errors = child.2.take().map(|stderr| {
            thread::Builder::new()
                .name("zk-ssh-rm-err".to_owned())
                .stack_size(THREAD_STACK)
                .spawn(move || read(stderr))
        });
        // `head` on the other side takes the whole script before anything of it runs.
        if let Some(mut stdin) = child.0.take() {
            let _ = stdin.write_all(text.as_bytes());
        }
        let printed = child.1.take().map(read).unwrap_or_default();
        // Its output ended, so it is about to; waited for without the lock, which a cancel takes on the UI thread.
        let ended = self.state().child.take();
        let ended = ended.map(|mut child| child.wait());
        let errors = errors.and_then(Result::ok).and_then(|thread| thread.join().ok());
        let said = Said {
            printed,
            errors: errors.unwrap_or_default().lines().map(str::to_owned).collect(),
        };
        let code = ended.and_then(Result::ok).and_then(|status| status.code());
        outcome(&id, code, &said, || config.read())
    }
}

/// The start of what comes from `from`, all of which is read.
fn read(mut from: impl Read) -> String {
    let mut kept = Vec::new();
    let _ = from.by_ref().take(SAID_MAX).read_to_end(&mut kept);
    let _ = io::copy(&mut from, &mut io::sink());
    String::from_utf8_lossy(&kept).into_owned()
}
