//! Questions of Windows' own OpenSSH reach the app from an install folder whose path is not ASCII, as below the profile of a
//! user called Zoë (AC-SSH-27): `ssh-keygen` asks for a key's passphrase in the way `ssh` does, without a server.
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use zookeepr_app::conn::Launch;
use zookeepr_app::conn::ask::Asker;
use zookeepr_app::ssh_deploy::ssh_program;
use zookeepr_proto::ssh_ask::{FromAsk, Secret, ToAsk};

const PASSPHRASE: &str = "öffne dich";

/// The `zookeepr.exe` under test, in `dir` with the library it loads.
fn installed_in(dir: &Path) -> PathBuf {
    let from = match std::env::var_os("ZOOKEEPR_TEST_BIN_DIR").filter(|d| !d.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => zookeepr_testkit::workspace_target().join(if cfg!(debug_assertions) { "debug" } else { "release" }),
    };
    std::fs::create_dir_all(dir).expect("the install folder");
    for file in ["zookeepr.exe", "ghostty-vt.dll"] {
        std::fs::copy(from.join(file), dir.join(file)).unwrap_or_else(|e| panic!("{}: {e}", from.join(file).display()));
    }
    dir.join("zookeepr.exe")
}

#[test]
fn a_question_comes_from_a_folder_ssh_cannot_read_the_name_of() {
    let keygen = ssh_program().with_file_name("ssh-keygen.exe");
    let home = std::env::temp_dir().join(format!("zk-ask-{}", std::process::id()));
    let zookeepr = installed_in(&home.join("Zoë Müller"));
    let key = home.join("key");
    let made = Command::new(&keygen)
        .args(["-q", "-t", "ed25519", "-N", PASSPHRASE, "-f"])
        .arg(&key)
        .stdin(Stdio::null())
        .status()
        .expect("ssh-keygen");
    assert!(made.success());

    let mut native = Launch::native(zookeepr);
    native.env = vec![("ZOOKEEPR_HOME".into(), home.clone().into())];
    let mut asker = Asker::start(&native).expect("the listener");
    let told = asker.told();
    let asks = asker.serve(Launch {
        args: vec!["-y".into(), "-f".into(), key.into()],
        ..Launch::native(keygen)
    });
    let asking = asks.command().spawn().expect("ssh-keygen");
    let output = std::thread::spawn(move || asking.wait_with_output().expect("ssh-keygen"));
    // Without a question it ends by itself, and what it said is the reason.
    let question = std::thread::spawn(move || gpui::block_on(told.next()));
    zookeepr_testkit::eventually("a question, or an end without one", zookeepr_testkit::PATIENCE, || {
        question.is_finished() || output.is_finished()
    });
    if question.is_finished() {
        let messages = question.join().expect("the question");
        let [FromAsk::Ask { id, prompt, .. }] = messages.as_slice() else {
            panic!("{messages:?}");
        };
        assert!(prompt.starts_with("Enter passphrase"), "{prompt}");
        asker.send(&ToAsk::Answer {
            id: *id,
            text: Secret::new(PASSPHRASE.to_owned()),
        });
    }
    let output = output.join().expect("ssh-keygen's end");
    assert!(
        output.status.success() && output.stdout.starts_with(b"ssh-ed25519 "),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    drop(asker);
    // The listener still holds its program for a moment.
    zookeepr_testkit::eventually("the folder to go", zookeepr_testkit::PATIENCE, || {
        std::fs::remove_dir_all(&home).is_ok()
    });
}
