//! AC-PTY-01 (the S4 gate of docs/spikes/c-conpty.md): the bundled ConPTY hands the OSC 7, 133, 7501 and 9 that pwsh 7
//! prints to the reader byte for byte, each exactly once. The query round trips (AC-PTY-02) are `int_pty_windows.rs`.
#![cfg(windows)]

use std::ffi::OsString;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use zookeepr::pty::{Exit, Pty, Size, Spawn};

const PATIENCE: Duration = Duration::from_secs(20);
/// ConPTY asks for the device attributes at startup; the daemon's VT answers.
const DA1: &[u8] = b"\x1b[c";
const DA1_REPLY: &[u8] = b"\x1b[?62;22c";

/// `$e` is ESC; the trailing `\` of each sequence completes its ST.
const SCRIPT: &str = r#"$e = [char]27
[Console]::Write("$e]7;file://host/C:/x$e\$e]133;A$e\$e]133;B$e\$e]133;C$e\$e]133;D;0$e\$e]7501;state=blocked:kind=permission:app=terraform:msg=QXBwbHk/$e\$e]9;hello$e\")
"#;

const SEQUENCES: [&str; 7] = [
    "\x1b]7;file://host/C:/x\x1b\\",
    "\x1b]133;A\x1b\\",
    "\x1b]133;B\x1b\\",
    "\x1b]133;C\x1b\\",
    "\x1b]133;D;0\x1b\\",
    "\x1b]7501;state=blocked:kind=permission:app=terraform:msg=QXBwbHk/\x1b\\",
    "\x1b]9;hello\x1b\\",
];

#[test]
fn bundled_passes_osc_7_133_7501_9() {
    // The test binary has `conpty\` beside it (build.rs), so the bundle loads and nothing is degraded.
    assert!(zookeepr::pty::warnings().is_empty(), "{:?}", zookeepr::pty::warnings());
    let dir = std::env::temp_dir().join(format!("zk-passthrough-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("emit.ps1"), SCRIPT).unwrap();
    let argv = [
        "pwsh",
        "-NoLogo",
        "-NoProfile",
        "-ExecutionPolicy",
        "Bypass",
        "-File",
        "emit.ps1",
    ];
    let spec = Spawn {
        argv: argv.iter().map(OsString::from).collect(),
        cwd: dir.clone(),
        env: std::env::vars_os().collect(),
        size: Size { cols: 120, rows: 30 },
    };
    let output = Arc::new(Mutex::new(Vec::new()));
    let (input, input_rx) = mpsc::channel::<Vec<u8>>();
    let (exit_tx, exited) = mpsc::channel::<Exit>();
    let pty = Pty::spawn(
        &spec,
        {
            let output = Arc::clone(&output);
            let input = input.clone();
            move |chunk: &[u8]| {
                if chunk.windows(DA1.len()).any(|w| w == DA1) {
                    let _ = input.send(DA1_REPLY.to_vec());
                }
                output.lock().unwrap().extend_from_slice(chunk);
            }
        },
        move |exit| {
            let _ = exit_tx.send(exit);
        },
        input_rx,
    )
    .unwrap();
    // The exit comes after the last output.
    let exit = exited.recv_timeout(PATIENCE);
    drop((pty, input));
    let text = String::from_utf8_lossy(&output.lock().unwrap()).into_owned();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(exit.expect("pwsh exits").code, Some(0), "{text:?}");
    for sequence in SEQUENCES {
        assert_eq!(text.matches(sequence).count(), 1, "{sequence:?} in {text:?}");
    }
}
