//! AC-SSH-43: what "Also stop everything and remove zookeepr there" leaves, over the test bed's `sshd` with a real core.
#![cfg(target_os = "linux")]

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::json;
use zookeepr_app::conn::{Before, Inbox, Item, Launch, Link};
use zookeepr_app::ssh_remove::Removal;
use zookeepr_app::vm::server::{Destination, End, Server};
use zookeepr_app::vm::ssh_remove::Kept;
use zookeepr_proto::model::ServerKey;
use zookeepr_proto::msg::{DaemonMsg, EventBody};
use zookeepr_testkit::sshd::HOST;
use zookeepr_testkit::{Must as _, Sshd, bin_dir, eventually, skip_without};

const PATIENCE: Duration = Duration::from_secs(60);

fn launch(sshd: &Sshd) -> Launch {
    let server = Server {
        key: ServerKey::new("box").must("a key"),
        destination: Destination::new(HOST).must("a destination"),
        name: None,
    };
    let mut launch = Launch::server(&server, false);
    launch.program = sshd.client_dir().join("ssh");
    let Some(Before::Server(ssh)) = launch.deploy.as_mut() else {
        panic!("a server's launch: {launch:?}")
    };
    ssh.bundle = bin_dir().join("zookeepr");
    ssh.root = ".local/share/zookeepr".to_owned();
    ssh.isolated = false;
    // The user said yes to setting it up there (AC-SSH-104).
    ssh.agreed = true;
    launch
}

/// Everything below `dir`, files with their text.
fn tree(dir: &Path) -> Vec<(PathBuf, Option<String>)> {
    let mut found = Vec::new();
    let mut open = vec![dir.to_path_buf()];
    while let Some(at) = open.pop() {
        for entry in fs::read_dir(&at).must("a folder") {
            let path = entry.must("an entry").path();
            if path.is_dir() && !path.is_symlink() {
                open.push(path.clone());
                found.push((path, None));
            } else {
                found.push((path.clone(), Some(fs::read_to_string(&path).must("a text"))));
            }
        }
    }
    found.sort();
    found
}

/// Waits for what `link` brings until `pick` finds what it wants.
fn until<T>(inbox: &Inbox, pick: impl Fn(DaemonMsg) -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        for incoming in inbox.drain() {
            match incoming.item {
                Item::Msg(msg) => {
                    if let Some(found) = pick(msg) {
                        return found;
                    }
                }
                Item::Ended(why) => panic!("the link ended: {why}"),
                _ => {}
            }
        }
        assert!(start.elapsed() < PATIENCE, "no answer");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn eventually_some<T>(mut find: impl FnMut() -> Option<T>) -> T {
    let mut found = None;
    eventually("an answer", PATIENCE, || {
        found = find();
        found.is_some()
    });
    found.must("an answer")
}

#[test]
fn zookeepr_leaves_with_everything_it_brought_and_nothing_else() {
    let sshd = match Sshd::start() {
        Ok(sshd) => sshd,
        Err(why) => return skip_without("sshd", &why),
    };
    let home = sshd.home();
    let tools = home.join("tools");
    for dir in [".claude", ".local/share/other", ".local/state/other", "tools"] {
        fs::create_dir_all(home.join(dir)).must("a folder of the user");
    }
    for (file, text) in [
        (".claude/settings.json", "{\n  \"model\": \"opus\"\n}\n"),
        (".local/share/other/data", "mine"),
        (".local/state/other/data", "mine"),
        (".bash_profile", "PATH=$HOME/tools:$PATH\n"),
        (".zprofile", "PATH=$HOME/tools:$PATH\n"),
        ("tools/claude", "#!/bin/sh\necho '1.0.0 (Claude Code)'\n"),
    ] {
        fs::write(home.join(file), text).must("a file of the user");
    }
    fs::set_permissions(tools.join("claude"), fs::Permissions::from_mode(0o755)).must("chmod");
    let before = tree(&home);

    let launch = launch(&sshd);
    let inbox = Inbox::default();
    let link = Link::spawn(&launch, &inbox, 0, 1).must("start the link");
    link.wire.hello_app("ssh:box");
    let pid = until(&inbox, |msg| match msg {
        DaemonMsg::Welcome(welcome) => Some(welcome.pid),
        _ => None,
    });
    // AC-WSL-62, AC-SSH-103: the command is there, and the core finds out that this login shell does not look for it.
    let command = home.join(".local/bin/zookeepr");
    assert_eq!(
        fs::read_link(&command).must("the command"),
        home.join(".local/share/zookeepr/bin/zookeepr")
    );
    let mut id = 100;
    eventually("the core says so", PATIENCE, || {
        id += 1;
        link.wire.request(id, "core.status", json!({}));
        until(&inbox, |msg| match msg {
            DaemonMsg::Response(answer) if answer.id == id => Some(format!("{:?}", answer.reply)),
            _ => None,
        })
        .contains("command_hidden")
    });
    link.wire.request(1, "setup.install", json!({"harnesses": ["claude"]}));
    let set_up = until(&inbox, |msg| match msg {
        DaemonMsg::Response(answer) if answer.id == 1 => Some(format!("{:?}", answer.reply)),
        _ => None,
    });
    let settings = home.join(".claude/settings.json");
    let text = fs::read_to_string(&settings).must("the settings");
    assert!(
        text.contains("zookeepr"),
        "no session hook to take out: {set_up}: {text}"
    );

    // AC-SSH-83: another app is connected too.
    let theirs = Inbox::default();
    let other = Link::spawn(&launch, &theirs, 0, 1).must("start another app's link");
    other.wire.hello_app("ssh:theirs");
    other.wire.request(1, "events.subscribe", json!({}));
    until(&theirs, |msg| {
        matches!(msg, DaemonMsg::Response(answer) if answer.id == 1).then_some(())
    });

    // Another run of the script while the bridge is still there, as the app's own link may be.
    assert_eq!(Removal::default().run(&launch), Ok(()));
    until(&theirs, |msg| {
        matches!(msg, DaemonMsg::Event(event) if event.body == EventBody::CoreStopped { removed: true }).then_some(())
    });
    drop(other);
    eventually("the core ends", PATIENCE, || {
        !Path::new(&format!("/proc/{pid}")).exists()
    });
    let text = fs::read_to_string(&settings).must("the settings");
    assert!(
        !text.contains("zookeepr") && text.contains("\"model\": \"opus\""),
        "{text}"
    );
    let left = |tree: Vec<(PathBuf, Option<String>)>| -> Vec<(PathBuf, Option<String>)> {
        tree.into_iter().filter(|(path, _)| *path != settings).collect()
    };
    let (now, before) = (left(tree(&home)), left(before));
    let new: Vec<_> = now.iter().filter(|entry| !before.contains(entry)).collect();
    assert!(
        new.iter()
            .all(|(path, text)| text.is_none() && !path.to_string_lossy().contains("zookeepr")),
        "{new:?}"
    );
    assert!(before.iter().all(|entry| now.contains(entry)), "{now:?}");
    drop(link);

    // An app that was connected here before, one that was closed meanwhile say, does not install it again by itself.
    let mut again = launch.clone();
    if let Some(Before::Server(ssh)) = again.deploy.as_mut() {
        ssh.known = true;
        ssh.agreed = false;
    }
    let inbox = Inbox::default();
    let link = Link::spawn(&again, &inbox, 0, 1).must("start the link");
    let why = eventually_some(|| {
        inbox.drain().into_iter().find_map(|incoming| match incoming.item {
            Item::Why(end) => Some(end),
            _ => None,
        })
    });
    assert_eq!(why, End::Gone);
    assert!(!home.join(".local/share/zookeepr").exists());
    drop(link);

    // Nothing there is fine too, and what the installer put there stays.
    assert_eq!(Removal::default().run(&launch), Ok(()));
    let own = home.join(".local/share/zookeepr");
    fs::create_dir_all(own.join("bin")).must("an installation");
    fs::write(own.join(".install-manifest"), "bin/zookeepr\n").must("its manifest");
    assert_eq!(Removal::default().run(&launch), Err(Kept::Own));
    assert!(own.join(".install-manifest").exists() && own.join("bin").exists());
    // So does a program of the user's own there, whoever put it.
    fs::remove_file(own.join(".install-manifest")).must("no manifest");
    fs::write(own.join("bin/zookeepr"), "#!/bin/sh\necho mine\n").must("a program");
    assert_eq!(Removal::default().run(&launch), Err(Kept::Own));
    assert!(own.join("bin/zookeepr").exists());

    // No sign-in: nothing changed, and the reason is ssh's.
    sshd.refuse_key();
    assert_eq!(Removal::default().run(&launch), Err(Kept::NoLink(End::SignIn)));
    let cancelled = Removal::default();
    cancelled.cancel();
    assert!(cancelled.run(&launch).is_err());
}
