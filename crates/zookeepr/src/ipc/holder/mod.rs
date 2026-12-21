//! The PTY holder (PLAN §PTY holder; user decision "PTY holder now", 2026-12-19): a small, rarely-changing process,
//! `zookeepr core holder <key>`, that owns every terminal's PTY (Unix) or pseudo console and kill-on-close job
//! (Windows), is every program's parent, reaps it, and keeps a bounded output tail per terminal. `core serve` is
//! its one controller over a private socket: it can restart, upgrade or crash without ending a terminal.
//!
//! - `serve`: the holder process.
//! - `link`: the core's side: its links to every holder, the held terminals' PTY stand-ins, adoption, handover.
//!
//! Each holder has a key (6 hex digits): its socket is `<run>/h-<key>` and its record `<run>/h-<key>.json` holds the
//! token a controller must present. The run dir is the owner-only directory of the core's own socket, so both are
//! private to the user; it does not survive a reboot, and neither does a holder. The decisions live in
//! [`crate::core::holder`], the wire in [`crate::core::holder_proto`].

pub mod link;
pub mod serve;

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};
use zookeepr_proto::layout::Layout;
use zookeepr_proto::statefile::StateFile;

use super::launch::detach::{self, Detach};
use super::launch::{DaemonCommand, SpawnError};
use super::platform;

/// What a holder's record says. A newer core reads the record of a holder an older one started, and `hello` needs
/// its `token` whatever the version: the field never changes, and a reader ignores what it does not know.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    /// [`StateFile::Holder`]'s version; a record without one is at version 1.
    #[serde(default = "first_version")]
    pub version: u32,
    pub token: String,
}

fn first_version() -> u32 {
    1
}

/// The socket of holder `key`.
pub fn socket_path(layout: &Layout, key: &str) -> PathBuf {
    layout.run.join(format!("h-{key}"))
}

/// The record of holder `key`.
pub fn record_path(layout: &Layout, key: &str) -> PathBuf {
    layout.run.join(format!("h-{key}.json"))
}

/// `n` random bytes as lowercase hex.
fn random_hex(n: usize) -> io::Result<String> {
    let mut bytes = vec![0u8; n];
    getrandom::fill(&mut bytes).map_err(|err| io::Error::other(err.to_string()))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// The keys of every holder record in the run dir.
pub fn keys(layout: &Layout) -> Vec<String> {
    let Ok(dir) = std::fs::read_dir(&layout.run) else {
        return Vec::new();
    };
    let mut keys: Vec<String> = dir
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let key = name.strip_prefix("h-")?.strip_suffix(".json")?;
            (key.len() == 6 && key.bytes().all(|b| b.is_ascii_hexdigit())).then(|| key.to_owned())
        })
        .collect();
    keys.sort();
    keys
}

/// Whether a holder of this instance still listens; the records of the ones gone are forgotten on the way.
pub fn any_live(layout: &Layout) -> bool {
    let mut live = false;
    for key in keys(layout) {
        match platform::sys_connect(&socket_path(layout, &key)) {
            Ok(_) => live = true,
            Err(err) if matches!(err.kind(), io::ErrorKind::ConnectionRefused | io::ErrorKind::NotFound) => {
                forget(layout, &key);
            }
            Err(_) => live = true,
        }
    }
    live
}

pub fn read_record(layout: &Layout, key: &str) -> io::Result<Record> {
    let text = std::fs::read(record_path(layout, key))?;
    serde_json::from_slice(&text).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
}

/// Forgets a holder that is gone: its record and socket.
pub fn forget(layout: &Layout, key: &str) {
    let _ = std::fs::remove_file(record_path(layout, key));
    let _ = std::fs::remove_file(socket_path(layout, key));
}

/// Starts a new holder from this executable (the versioned core copy), detached the way `core serve` is (a
/// transient `systemd --user` service of its own, else the double fork / breakaway start), so neither the core's
/// exit nor its unit's cleanup reaches it. Returns its key once its record is written; the holder binds its socket
/// right after it starts.
pub fn launch(layout: &Layout) -> io::Result<String> {
    let bin = std::env::current_exe()?;
    let key = loop {
        let key = random_hex(3)?;
        if !record_path(layout, &key).exists() && !socket_path(layout, &key).exists() {
            break key;
        }
    };
    let record = Record {
        version: StateFile::Holder.version(),
        token: random_hex(16)?,
    };
    let bytes = serde_json::to_vec(&record).map_err(io::Error::other)?;
    let path = record_path(layout, &key);
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, &path)?;
    let caller = super::launch::caller_env();
    let mut env = detach::daemon_env(layout, &caller, &[]);
    if let Some(job) = super::daemon::hook(super::daemon::JOB_HOOK) {
        env.push((super::daemon::JOB_HOOK.to_owned(), job));
    }
    let args = ["core", "holder", key.as_str()];
    let systemd = detach::systemd_private(layout.platform, &caller).is_some_and(|p| p.exists());
    let started = match detach::choose(systemd) {
        Detach::Systemd => spawn_systemd(layout, &key, &bin, &env, &args, caller.get("XDG_RUNTIME_DIR")),
        Detach::Direct => Err(SpawnError::Failed(io::ErrorKind::NotFound.into())),
    };
    let started = match started {
        Err(SpawnError::Failed(err)) if err.kind() == io::ErrorKind::NotFound => {
            platform::sys_spawn_daemon(&DaemonCommand {
                cwd: bin.parent().map_or_else(|| PathBuf::from("."), Path::to_path_buf),
                bin,
                args: args.iter().map(|arg| (*arg).to_owned()).collect(),
                env,
                log: layout.state.join("holder.log"),
            })
        }
        other => other,
    };
    match started {
        Ok(()) => Ok(key),
        Err(err) => {
            forget(layout, &key);
            Err(match err {
                SpawnError::Failed(err) => err,
                SpawnError::BreakawayDenied(why) => io::Error::other(why),
            })
        }
    }
}

fn spawn_systemd(
    layout: &Layout,
    key: &str,
    bin: &Path,
    env: &[(String, String)],
    args: &[&str],
    runtime: Option<&str>,
) -> Result<(), SpawnError> {
    let unit = format!("{}-{key}", layout.holder_unit_prefix());
    let argv = detach::systemd_argv(&unit, bin, env, args);
    let mut cmd = Command::new(&argv[0]);
    if let Some(rt) = runtime {
        cmd.env("XDG_RUNTIME_DIR", rt);
    }
    let out = cmd.args(&argv[1..]).stdin(Stdio::null()).output()?;
    if out.status.success() {
        return Ok(());
    }
    Err(SpawnError::Failed(io::Error::other(format!(
        "systemd-run exited with {}: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr).trim()
    ))))
}
