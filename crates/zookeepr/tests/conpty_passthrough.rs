//! AC-PTY-01 (the S4 gate of docs/spikes/c-conpty.md): the bundled ConPTY hands the OSC 7, 133, 7501 and 9 that pwsh 7
//! prints to the reader byte for byte, each exactly once. The query round trips (AC-PTY-02) are `int_pty_windows.rs`.
//! The bundle is loaded by full path from the versioned core (AC-PTY-20).
#![cfg(windows)]

use std::ffi::OsString;
#[cfg(feature = "test-hooks")]
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use zookeepr::pty::{Exit, Pty, Size, Spawn};
use zookeepr::term::pictures::typed;
#[cfg(feature = "test-hooks")]
use zookeepr_testkit::sys_windows::{image_path, module_paths, processes};
#[cfg(feature = "test-hooks")]
use zookeepr_testkit::{Instance, wait_for};

const PATIENCE: Duration = Duration::from_secs(20);
/// ConPTY asks for the device attributes at startup; the daemon's VT answers.
const DA1: &[u8] = b"\x1b[c";
const DA1_REPLY: &[u8] = b"\x1b[?62;22c";

/// The question of a program that wants to show pictures, and the core's answer.
const QUERY: &[u8] = b"\x1b_Ga=q,";
const QUERY_REPLY: &[u8] = b"\x1b_Gi=9;OK\x1b\\";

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

/// What reaches the reader when pwsh 7 runs `script`.
fn printed(name: &str, script: &str) -> String {
    let dir = std::env::temp_dir().join(format!("zk-passthrough-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("emit.ps1"), script).unwrap();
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
        size: Size::new(120, 30),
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
                if chunk.windows(QUERY.len()).any(|w| w == QUERY) {
                    let _ = input.send(b"\x1b[6;18;9t".to_vec());
                    let _ = input.send(typed(QUERY_REPLY, true).into_owned());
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
    text
}

/// AC-PTY-37: pictures get through as they are, in the order of the text, and so do the answers to a program that asks: a
/// cell's size as it is, the one about pictures key by key.
#[test]
fn bundled_passes_pictures() {
    let script = r#"$e = [char]27
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$cell = [char]::ConvertFromUtf32(0x10EEEE) + [char]0x305
[Console]::Write("one$e[4;3H$($e)_Ga=T,f=24,s=1,v=1,i=7,q=2;AAAA$e\two")
[Console]::Write("$($e)_Ga=t,f=24,s=1,v=1,i=8,m=1;AA$e\$($e)_Gm=0;AA$e\$e[38;5;8m$cell$cell$e[39mthree")
[Console]::Write("$e[16t$($e)_Ga=q,i=9,s=1,v=1,f=24;AAAA$e\")
$got = ""
while (-not $got.EndsWith("$e\", [StringComparison]::Ordinal)) { $got += [Console]::ReadKey($true).KeyChar }
[Console]::Write("got " + ($got -replace $e, "ESC"))
"#;
    let text = printed("pictures", script);
    for sequence in [
        "one\x1b[4;3H\x1b_Ga=T,f=24,s=1,v=1,i=7,q=2;AAAA\x1b\\two\x1b_Ga=t,f=24,s=1,v=1,i=8,m=1;AA\x1b\\\x1b_Gm=0;AA\x1b\\",
        "\x1b[38;5;8m\u{10EEEE}\u{305}\u{10EEEE}\u{305}\x1b[39mthree\x1b[16t",
        "got ESC[6;18;9tESC_Gi=9;OKESC\\",
    ] {
        assert_eq!(text.matches(sequence).count(), 1, "{sequence:?} in {text:?}");
    }
}

#[test]
fn bundled_passes_osc_7_133_7501_9() {
    // The test binary has `conpty\` beside it (build.rs), so the bundle loads and nothing is degraded.
    assert!(zookeepr::pty::warnings().is_empty(), "{:?}", zookeepr::pty::warnings());
    let text = printed("osc", SCRIPT);
    for sequence in SEQUENCES {
        assert_eq!(text.matches(sequence).count(), 1, "{sequence:?} in {text:?}");
    }
}

/// AC-PTY-20: the daemon that runs from its versioned copy, and the PTY holder it starts, load `conpty.dll` by its
/// full path there and run its `OpenConsole.exe`; a `conpty.dll` in their working directory or on `PATH` stays
/// unloaded.
#[cfg(feature = "test-hooks")]
#[test]
fn conpty_is_loaded_by_full_path_past_decoys_in_the_cwd_and_on_path() {
    let inst = Instance::builder().build();
    let project = inst.project();
    let versioned = inst.daemon().exe().expect("the daemon's image");
    let versioned = versioned.parent().expect("the versioned dir").to_path_buf();
    assert!(versioned.starts_with(&inst.layout().core), "{}", versioned.display());
    inst.cli().args(["core", "stop"]).run().assert_ok();
    wait_for("the daemon's exit", PATIENCE, || {
        (!inst.daemon_lock_held()).then_some(())
    });

    // Planted before the next start, which loads ConPTY: the daemon's and the holder's cwd (also beside their exe),
    // and the first directory of the daemon's PATH. A real DLL without the ConPTY exports, under ConPTY's name.
    let other = PathBuf::from(std::env::var_os("SystemRoot").expect("SystemRoot")).join(r"System32\version.dll");
    let decoys = [versioned.join("conpty.dll"), inst.path("fakebin").join("conpty.dll")];
    for decoy in &decoys {
        std::fs::copy(&other, decoy).expect("plant a decoy");
    }

    let cmd = std::env::var("ComSpec").expect("ComSpec");
    let made = inst
        .cli()
        .cwd(&project)
        .args([
            "terminal",
            "new",
            "--",
            &cmd,
            "/d",
            "/c",
            "echo hi& ping -n 30 127.0.0.1 >NUL",
        ])
        .run()
        .assert_ok()
        .clone();
    let id = made["id"].as_str().expect("terminal id").to_owned();
    wait_for("cmd's output", PATIENCE, || {
        let read = inst.cli().args(["terminal", "read", &id]).run().assert_ok().clone();
        read["text"]
            .as_str()
            .expect("text")
            .lines()
            .any(|l| l.trim() == "hi")
            .then_some(())
    });

    let lower = |path: &Path| path.to_string_lossy().to_lowercase();
    let bundled = lower(&versioned.join(r"conpty\conpty.dll"));
    let daemon = inst.daemon();
    assert!(daemon.exe().is_some_and(|exe| exe.starts_with(&versioned)));
    let holder = inst.holder_processes().first().expect("the PTY holder").pid;
    for (who, pid) in [("daemon", daemon.pid), ("holder", holder)] {
        let loaded: Vec<String> = module_paths(pid).iter().map(|p| lower(p)).collect();
        for decoy in &decoys {
            assert!(!loaded.contains(&lower(decoy)), "{who} loaded {}", decoy.display());
        }
        let conpty: Vec<&String> = loaded.iter().filter(|p| p.ends_with(r"\conpty.dll")).collect();
        assert_eq!(conpty, [&bundled], "{who}");
    }
    let console = lower(&versioned.join(r"conpty\x64\OpenConsole.exe"));
    let hosts: Vec<String> = processes()
        .into_iter()
        .filter(|&(_, parent)| parent == holder)
        .filter_map(|(pid, _)| image_path(pid))
        .map(|image| lower(&image))
        .filter(|image| image.ends_with(r"\openconsole.exe"))
        .collect();
    assert_eq!(hosts, [console], "the pseudoconsole host");
    let status = inst.cli().args(["core", "status"]).run().assert_ok().clone();
    let warnings = status["warnings"].as_array().cloned().unwrap_or_default();
    assert!(!warnings.iter().any(|w| w == "conpty_inbox"), "{status}");
    inst.cli().args(["terminal", "close", &id]).run().assert_ok();
}
