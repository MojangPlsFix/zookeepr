//! The daemon-owned WSL keeper's IO shell (D7, M1.W4; decisions in [`crate::core::keeper`]). It runs on the
//! daemon's timer thread: at start, when its deadline is due, and when the hub sees a `keepalive` connection come
//! or go. A launch runs `<wsl.exe> -d <distro> --exec … core keepalive` with `WSL_INTEROP=/run/WSL/1_interop` (S5
//! pin P1) and stdio on `/dev/null`, detached in its own session by the daemon itself: the launcher's double fork
//! and `setsid` ([`platform::sys_spawn_daemon`]), so no distro tool (util-linux `setsid`, absent on busybox
//! distros) is needed. The spawn returns once `wsl.exe` is exec'd (an exec failure such as a missing `wsl.exe` is
//! reported), so the timer thread never waits for Windows; whether the keeper came up is learned from its
//! `hello`, within the connect deadline.

use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use super::launch::{DaemonCommand, SpawnError};
use super::platform;
use super::server::Shared;
use crate::core::keeper::{INIT_INTEROP, Keeper};

/// Test hook (`test-hooks` builds only): a program run in place of `<wsl.exe>`, with the whole keeper argv as its
/// arguments, so keeper logic runs on plain Linux (a local `core keepalive`, or a launcher that fails or holds).
pub const INTEROP_LAUNCHER_HOOK: &str = "ZOOKEEPR_TEST_INTEROP_LAUNCHER";

/// The keeper schedule of one daemon and the command a launch runs.
pub struct Shell {
    machine: Mutex<Keeper>,
    command: Option<(String, Vec<String>)>,
}

impl Shell {
    /// `command` is the program and arguments a launch runs, detached; `None` makes every launch fail.
    pub fn new(machine: Keeper, command: Option<(String, Vec<String>)>) -> Self {
        Self {
            machine: Mutex::new(machine),
            command,
        }
    }

    /// A daemon without a keeper (not in WSL, or a server that is not `core serve`).
    pub fn off() -> Self {
        Self::new(Keeper::new(false, false, 0), None)
    }

    /// When [`Shell::tick`] must run next.
    pub(crate) fn deadline(&self) -> Option<u64> {
        self.machine.lock().unwrap_or_else(PoisonError::into_inner).deadline()
    }

    /// Advances the schedule to the clock and the hub's keeper connection: launches when one is due, re-arms the
    /// next deadline, and publishes the `core` event when the reported persistence moved.
    pub(crate) fn tick(&self, shared: &Shared) {
        let live = shared.hub.live();
        let now = shared.clock.mono_ms();
        let draining = shared.hub.draining();
        let mut machine = self.machine.lock().unwrap_or_else(PoisonError::into_inner);
        let step = machine.step(live.keeper_connected, now);
        if step.changed {
            tracing::info!(connected = live.keeper_connected, "keeper connection changed");
        }
        if step.missed {
            tracing::warn!("persistence degraded: the keeper did not connect within 30 s; relaunching");
        }
        if step.launch && !draining {
            // One that went away may have gone with the computer or the distro, which `wsl.exe` would boot again.
            let ends = machine.again() && super::ending::ending();
            let outcome = if ends {
                Err("the computer or the distro stops".to_owned())
            } else {
                self.launch()
            };
            match &outcome {
                Ok(()) => tracing::info!(command = ?self.command, "keeper launched"),
                Err(err) => tracing::warn!(%err, "persistence degraded: cannot launch the keeper"),
            }
            machine.launched(outcome.is_ok(), now);
        }
        // A draining daemon launches nothing more.
        let deadline = machine.deadline().filter(|_| !draining);
        drop(machine);
        shared.hub.arm_keeper(deadline);
        if step.changed {
            shared.hub.publish_core(&shared.info);
        }
    }

    fn launch(&self) -> Result<(), String> {
        let (program, args) = self.command.as_ref().ok_or("no keeper command")?;
        // The daemon's own environment, with the init's interop server instead of the inherited one (P1).
        let mut env: Vec<(String, String)> = std::env::vars_os()
            .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
            .filter(|(k, _)| k != "WSL_INTEROP")
            .collect();
        env.push(("WSL_INTEROP".to_owned(), INIT_INTEROP.to_owned()));
        let cmd = DaemonCommand {
            bin: PathBuf::from(program),
            args: args.clone(),
            cwd: std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/")),
            env,
            log: PathBuf::from("/dev/null"),
        };
        platform::sys_spawn_daemon(&cmd).map_err(|err| match err {
            SpawnError::Failed(err) => format!("{program}: {err}"),
            SpawnError::BreakawayDenied(why) => format!("{program}: {why}"),
        })
    }
}
