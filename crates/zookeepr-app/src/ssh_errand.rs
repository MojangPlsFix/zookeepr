//! What an `ssh` is to do on a server of one kind (`vm/ssh_windows.rs`, `System`): the script it runs there and the files of
//! the program, read from this app's own folder. `ssh_deploy.rs` runs it.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use zookeepr_proto::release::Version;

use crate::ssh_deploy::Ssh;
use crate::vm::deploy::Bundle;
use crate::vm::server::{Destination, End};
use crate::vm::ssh_deploy::{Cksum, Run, command, rank, script};
use crate::vm::ssh_windows::{self, System};
use crate::wsl_deploy::{self, FileMemo};

/// What an `ssh` is to do on one kind of server.
pub(crate) struct Errand {
    pub(crate) script: String,
    pub(crate) command: String,
    /// The files that are sent, in this order, and their length.
    pub(crate) files: Vec<(PathBuf, u64)>,
    pub(crate) build: String,
}

/// What the servers were that this app met, by address: the next connection starts right.
static MET: Mutex<Option<HashMap<String, System>>> = Mutex::new(None);

pub(crate) fn met(destination: &Destination) -> System {
    let met = MET.lock().unwrap_or_else(PoisonError::into_inner);
    let system = met.as_ref().and_then(|met| met.get(destination.as_str()));
    system.copied().unwrap_or_default()
}

pub(crate) fn remember(destination: &Destination, system: System) {
    let mut met = MET.lock().unwrap_or_else(PoisonError::into_inner);
    met.get_or_insert_default()
        .insert(destination.as_str().to_owned(), system);
}

/// What is to be done on a server that is a `system`; `id` marks the script's answers.
pub(crate) fn errand(ssh: &Ssh, system: System, id: &str) -> Result<Errand, End> {
    let flags = if ssh.isolated {
        wsl_deploy::allowed_flags()
    } else {
        Vec::new()
    };
    let rank = Version::parse(env!("CARGO_PKG_VERSION")).as_ref().map_or(0, rank);
    match system {
        System::Posix => {
            let (bundle, crc) = bundle(&ssh.bundle).map_err(|e| no_bundle(&ssh.bundle, &e))?;
            let script = script(&Run {
                id,
                root: &ssh.root,
                bundle: &bundle,
                crc,
                rank,
                isolated: ssh.isolated,
                known: ssh.known,
                flags: &flags,
            });
            Ok(Errand {
                command: command(&script),
                script,
                files: vec![(ssh.bundle.clone(), bundle.len)],
                build: bundle.build,
            })
        }
        System::Windows => {
            let program = ssh
                .windows
                .as_deref()
                .ok_or_else(|| End::Bundle(NO_WINDOWS.to_owned()))?;
            let program = windows_program(program).map_err(|e| no_bundle(program, &e))?;
            let script = ssh_windows::script(&ssh_windows::Run {
                id,
                root: &ssh.root,
                key: &program.key,
                parts: &program.parts,
                rank,
                isolated: ssh.isolated,
                known: ssh.known,
                flags: &flags,
            });
            Ok(Errand {
                command: ssh_windows::command(&script),
                script,
                files: program.files,
                build: program.build,
            })
        }
    }
}

/// Why this app has no program for a server that runs Windows.
const NO_WINDOWS: &str = "This one runs Windows, and for now only zookeepr for Windows connects to that";

/// The program for a server that runs Windows.
#[derive(Clone)]
struct WindowsProgram {
    key: String,
    build: String,
    parts: Vec<ssh_windows::Part>,
    files: Vec<(PathBuf, u64)>,
}

/// The `zookeepr.exe` at `path` and what it needs beside it, read once per version of that file.
fn windows_program(path: &Path) -> io::Result<WindowsProgram> {
    static PROGRAM: FileMemo<WindowsProgram> = FileMemo::new();
    PROGRAM.get(path, |path| {
        let main = wsl_deploy::hash_bundle(path, env!("CARGO_PKG_VERSION"))?;
        let mut program = WindowsProgram {
            key: main.key,
            build: main.build,
            parts: Vec::new(),
            files: Vec::new(),
        };
        let dir = path.parent().unwrap_or(Path::new("."));
        for name in ssh_windows::FILES {
            let file = dir.join(name);
            let bundle = match wsl_deploy::hash_bundle(&file, "") {
                Ok(bundle) => bundle,
                // A build for tests may do without one, as `zookeepr` itself does when it copies itself.
                Err(e) if e.kind() == io::ErrorKind::NotFound && name != ssh_windows::FILES[0] => continue,
                Err(e) => return Err(e),
            };
            program.parts.push(ssh_windows::Part {
                name,
                len: bundle.len,
                sha256: bundle.sha256,
            });
            program.files.push((file, bundle.len));
        }
        Ok(program)
    })
}

/// Why there is nothing to send.
fn no_bundle(path: &Path, error: &io::Error) -> End {
    End::Bundle(match error.kind() {
        io::ErrorKind::NotFound => format!("{} is missing. Install zookeepr again.", path.display()),
        _ => error.to_string(),
    })
}

/// The program at `path` and its `cksum`, read once per file version.
fn bundle(path: &Path) -> io::Result<(Bundle, u32)> {
    static CRC: FileMemo<u32> = FileMemo::new();
    let bundle = wsl_deploy::bundle(path)?;
    let crc = CRC.get(path, |path| {
        let mut file = File::open(path)?;
        let mut buf = vec![0; 256 << 10];
        let mut sum = Cksum::default();
        loop {
            match file.read(&mut buf)? {
                0 => return Ok(sum.finish(bundle.len)),
                n => sum.update(&buf[..n]),
            }
        }
    })?;
    Ok((bundle, crc))
}
