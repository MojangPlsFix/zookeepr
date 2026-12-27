//! IO of `vm/windows_setup.rs`: the user's public key, and PowerShell on this PC.

use std::io::Read as _;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use crate::vm::windows_setup::{elevated, public_key, text};
use crate::wsl_deploy;

/// What the dialog that adds a server does for a Windows PC; a test names a stand-in, since the second changes the computer.
#[derive(Clone, Copy)]
pub struct Setup {
    pub text: fn() -> (String, bool),
    pub here: fn() -> std::io::Result<()>,
}

impl Default for Setup {
    fn default() -> Setup {
        Setup {
            text: for_another,
            here,
        }
    }
}

/// A public key is far shorter.
const FILE_MAX: u64 = 16 << 10;

/// The text for another PC, with the key that `ssh` here offers first; and whether there is one.
pub fn for_another() -> (String, bool) {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    let keys = [
        "id_ed25519.pub",
        "id_ecdsa.pub",
        "id_ed25519_sk.pub",
        "id_ecdsa_sk.pub",
        "id_rsa.pub",
    ];
    let key = home.and_then(|home| {
        keys.iter().find_map(|name| {
            let mut file = String::new();
            let open = std::fs::File::open(home.join(".ssh").join(name)).ok()?;
            open.take(FILE_MAX).read_to_string(&mut file).ok()?;
            public_key(&file)
        })
    });
    (text(key.as_deref()), key.is_some())
}

/// Prepares this PC: Windows asks the user first. Only for his click.
pub fn here() -> std::io::Result<()> {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let powershell = PathBuf::from(root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let mut command = Command::new(powershell);
    command
        .args(elevated(&text(None)))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = wsl_deploy::spawn(&mut command)?;
    // It ends as soon as the user answered.
    std::thread::Builder::new()
        .name("zk-setup".to_owned())
        .stack_size(128 << 10)
        .spawn(move || drop(child.wait()))
        .map(drop)
}
