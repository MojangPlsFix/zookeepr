//! Who adds a Windows PC with an administrator's account reads that a normal one is safer (AC-SSH-102). A stand-in for `ssh`
//! says what the PC is and answers for the script there; what the app does with it is all its own.

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::json;
use zookeepr_app::conn::{Before, Launch};
use zookeepr_app::vm::server::Server;
use zookeepr_app::vm::server_words::ADMINISTRATOR;
use zookeepr_proto::frame::encode_msg;

use crate::harness::case;
use crate::servers::App;

/// An `ssh` to a Windows PC. The command for a Linux server, which comes first, gets no answer; the script gets `LOGIN` and
/// then the core's first message.
const SSH: &str = r#"#!/bin/sh
case $1 in
-V) echo 'OpenSSH_9.6p1, OpenSSL 3.0.13' >&2; exit ;;
-G) exit ;;
esac
for command; do :; done
echo 'debug1: Remote protocol version 2.0, remote software version OpenSSH_for_Windows_9.5' >&2
case $command in powershell*) ;; *) exec sleep 30 ;; esac
IFS= read -r line
id=$(printf %s "$line" | cut -d "'" -f 2)
printf '\nLOGIN%s ready k C:\\zookeepr\n' "$id"
printf 'WELCOME'
exec cat >/dev/null
"#;

/// The launch of `server` through a stand-in in `dir`, for an administrator's account or not.
fn stand_in(dir: &Path, server: &Server, administrator: bool) -> Launch {
    let welcome = json!({"welcome": {
        "proto": 2, "build": "0.1.0+00000000", "pid": 7, "started_ms": 1, "ghostty": "x", "safe_mode": false,
        "live_terminals": 0, "persistence": "durable",
        "env": {"id": "native", "kind": "native", "home": r"C:\Users\dev", "shell": "powershell.exe"},
    }});
    let mut bytes = Vec::new();
    encode_msg(&mut bytes, &welcome).expect("a frame");
    let octal: String = bytes.iter().map(|byte| format!("\\{byte:03o}")).collect();
    let login = if administrator {
        "'\"$id\"' administrator\\n"
    } else {
        ""
    };
    let ssh = dir.join("ssh");
    fs::write(&ssh, SSH.replace("LOGIN", login).replace("WELCOME", &octal)).expect("write ssh");
    fs::set_permissions(&ssh, fs::Permissions::from_mode(0o755)).expect("make it run");
    let program = dir.join("zookeepr.exe");
    fs::write(&program, "a program").expect("write the program");
    let mut launch = Launch::server(server, true);
    launch.program = ssh;
    let Some(Before::Server(way)) = launch.deploy.as_mut() else {
        panic!("a server's launch")
    };
    (way.options, way.bundle, way.windows) = (Vec::new(), program.clone(), Some(program));
    launch
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// What the dialog says once the PC `address` is connected; `None` when it closed by itself.
fn told_after_adding(address: &str, administrator: bool) -> Option<(bool, String)> {
    let dir = std::env::temp_dir().join(format!("zk-admin-{}-{administrator}", std::process::id()));
    fs::create_dir_all(&dir).expect("a folder");
    let scratch = Scratch(dir.clone());
    let mut app = App::launching("# mine\n", Vec::new(), move |server| {
        stand_in(&dir, server, administrator)
    });
    assert!(app.run("server.add"));
    app.d.type_text(address);
    app.d.keys("enter");
    let start = Instant::now();
    let told = loop {
        app.d.cx.run_until_parked();
        app.d.capture();
        let told = app.told();
        if told
            .as_ref()
            .is_none_or(|(error, text)| *error || text.starts_with("Connected"))
        {
            break told;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "{told:?}");
        std::thread::sleep(Duration::from_millis(5));
    };
    drop(scratch);
    told
}

#[test]
fn ac_ssh_102_an_administrator_is_told_that_a_normal_account_is_safer() {
    case(
        "ac_ssh_102_an_administrator_is_told_that_a_normal_account_is_safer",
        Some("AC-SSH-102"),
        "s-servers",
        "interact",
        || {
            let told = told_after_adding("dev@admin-pc.example", true);
            assert_eq!(told, Some((false, ADMINISTRATOR.to_owned())));
            assert_eq!(told_after_adding("dev@plain-pc.example", false), None);
        },
    );
}
