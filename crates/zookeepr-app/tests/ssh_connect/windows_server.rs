//! A server that runs Windows, as `ssh` tells of it: a stand-in for `ssh` says what the server is and answers for the
//! script. The script itself runs in `ssh_windows.rs`, against Windows' own `sshd`.

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::PathBuf;

use zookeepr_app::conn::Launch;
use zookeepr_app::vm::server::End;
use zookeepr_app::wsl_deploy;
use zookeepr_proto::frame::encode_msg;

use super::{Scratch, attempt, launch, program, ssh_of};

/// An `ssh` to a server whose SSH program is the text in the file `software` beside it. It notes each command it is given
/// as `<n>`; the script gets the answer `ready` where the command fits the server, and nothing else ever comes.
const SSH: &str = r#"#!/bin/sh
here=$(dirname "$0")
case $1 in
-V) echo 'OpenSSH_9.6p1, OpenSSL 3.0.13' >&2; exit ;;
-G) exit ;;
esac
for command; do :; done
n=1
while test -e "$here/$n"; do n=$((n + 1)); done
printf %s "$command" >"$here/$n"
software=$(cat "$here/software")
echo "debug1: Remote protocol version 2.0, remote software version $software" >&2
case $software,$command in
OpenSSH_for_Windows*,powershell*) root='C:\Users\Zoë M\AppData\Local\zookeepr' ;;
OpenSSH_9*,exec*) root=/home/dev/zookeepr ;;
*) exec sleep 30 ;;
esac
# What a program there may print later changes nothing.
echo 'debug1: Remote protocol version 2.0, remote software version OpenSSH_9.6' >&2
IFS= read -r line
id=$(printf %s "$line" | cut -d "'" -f 2)
printf '\n%s ready k %s\n' "$id" "$root"
printf 'HELLO'
exec cat >/dev/null
"#;

/// `address`: each test's own, since the app remembers what it met there.
fn stand_in(scratch: &Scratch, address: &str) -> (PathBuf, Launch) {
    let dir = scratch.0.join("ssh");
    fs::create_dir(&dir).expect("a folder for ssh");
    let mut hello = Vec::new();
    encode_msg(&mut hello, &serde_json::json!({"id": 1, "ok": {}})).expect("a frame");
    let octal: String = hello.iter().map(|b| format!("\\{b:03o}")).collect();
    let ssh = dir.join("ssh");
    fs::write(&ssh, SSH.replace("HELLO", &octal)).expect("write ssh");
    fs::set_permissions(&ssh, fs::Permissions::from_mode(0o755)).expect("make it run");
    let mut launch = launch(address, program(&scratch.0, "true", 4096));
    launch.program = ssh;
    (dir, launch)
}

/// AC-SSH-92: a Windows server is told by its first word, its own script runs with a second `ssh`, and the next connection
/// starts with that one. When another system answers at the address, it gets its own again.
#[test]
fn each_system_gets_its_own_script() {
    let scratch = Scratch::new();
    let (dir, mut launch) = stand_in(&scratch, "dev@one.example");
    let windows = scratch.0.join("zookeepr.exe");
    fs::write(&windows, "windows").expect("write the Windows program");
    ssh_of(&mut launch).windows = Some(windows.clone());
    let commands = || {
        let read = |n: u32| fs::read_to_string(dir.join(n.to_string())).ok();
        let first = |command: String| command.split(' ').next().unwrap_or_default().to_owned();
        (1..).map_while(read).map(first).collect::<Vec<_>>()
    };
    let ours = |file: &PathBuf| wsl_deploy::bundle(file).expect("hash the program").build;

    fs::write(dir.join("software"), "OpenSSH_for_Windows_9.5").expect("a Windows server");
    let first = attempt(&launch).connected();
    assert_eq!(first.build, Some(ours(&windows)));
    assert_eq!(commands(), ["exec", "powershell"]);
    attempt(&launch).connected();
    assert_eq!(commands(), ["exec", "powershell", "powershell"]);

    fs::write(dir.join("software"), "OpenSSH_9.6p1").expect("a Linux server");
    let linux = attempt(&launch).connected();
    assert_eq!(linux.build, Some(ours(&scratch.0.join("zookeepr"))));
    assert_eq!(commands()[3..], ["powershell", "exec"]);
}

/// AC-SSH-92: the app for Linux has no program for Windows.
#[test]
fn an_app_without_the_program_for_windows_says_so() {
    let scratch = Scratch::new();
    let (dir, launch) = stand_in(&scratch, "dev@two.example");
    fs::write(dir.join("software"), "OpenSSH_for_Windows_9.5").expect("a Windows server");
    let End::Bundle(why) = attempt(&launch).failed() else {
        panic!("another reason")
    };
    assert!(why.contains("runs Windows"), "{why}");
}
