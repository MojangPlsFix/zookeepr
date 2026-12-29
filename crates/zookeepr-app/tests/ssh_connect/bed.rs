//! Against the test bed's `sshd` (testing/E2E.md §2.15): the real `ssh`, login shell and script.

use std::fs;
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use zookeepr_app::conn::{Inbox, Item, Launch, Link, StreamFrame};
use zookeepr_app::vm::server::End;
use zookeepr_app::vm::ssh_deploy::rank;
use zookeepr_app::wsl_deploy;
use zookeepr_proto::release::Version;
use zookeepr_testkit::sshd::HOST;
use zookeepr_testkit::{Must as _, Relay, Sshd, eventually, skip_without};

use super::{PATIENCE, ROOT, Scratch, attempt, attempt_until, launch, program, ssh_of};

const LEN: usize = 3 << 20;

/// A server without zookeepr, and what the app would put there.
struct Bed {
    sshd: Sshd,
    bundle: PathBuf,
    scratch: Scratch,
}

/// A [`Bed`], or this test ends here.
macro_rules! bed {
    () => {
        match Sshd::start() {
            Ok(sshd) => {
                let scratch = Scratch::new();
                let bundle = program(&scratch.0, "echo zookeepr test", LEN);
                Bed { sshd, bundle, scratch }
            }
            Err(why) => return skip_without("sshd", &why),
        }
    };
}

impl Bed {
    fn launch(&self) -> Launch {
        self.launch_of(self.bundle.clone())
    }

    fn launch_of(&self, bundle: PathBuf) -> Launch {
        let mut launch = launch(HOST, bundle);
        launch.program = self.sshd.client_dir().join("ssh");
        launch
    }

    fn root(&self) -> PathBuf {
        self.sshd.home().join(ROOT)
    }

    /// Where the program of [`Bed::bundle`] belongs.
    fn installed(&self) -> PathBuf {
        let key = wsl_deploy::bundle(&self.bundle).must("hash the program").key;
        self.root().join("core").join(key).join("zookeepr")
    }

    /// A directory with the programs the script uses, but not `without`, as the only one on the server's `PATH`.
    fn only_tools(&mut self, without: &str) -> PathBuf {
        let dir = self.scratch.0.join("tools");
        fs::create_dir(&dir).must("tools dir");
        for tool in [
            "cat",
            "chmod",
            "cksum",
            "cut",
            "env",
            "head",
            "ln",
            "mkdir",
            "mv",
            "rm",
            "sed",
            "sh",
            "sha256sum",
            "uname",
            "wc",
        ] {
            if tool != without {
                let real = ["/usr/bin", "/bin"].map(|d| Path::new(d).join(tool));
                symlink(real.iter().find(|p| p.exists()).must(tool), dir.join(tool)).must("link a tool");
            }
        }
        self.sshd.env("PATH", &dir.display().to_string());
        dir
    }
}

/// The names below `dir`, sorted.
fn names(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .map(|e| e.must("an entry").file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// AC-SSH-12, AC-SSH-16: a server without zookeepr gets it once, whole, with the link to it; the next connect only looks.
#[test]
fn a_fresh_server_gets_the_program_once() {
    let mut bed = bed!();
    // What `SendEnv` or a terminal of zookeepr there would leave.
    bed.sshd.env("ZOOKEEPR_SOCKET", "/elsewhere/core.sock");
    bed.sshd.env("ZOOKEEPR_HOME", "/elsewhere");
    let first = attempt(&bed.launch()).connected();
    assert_eq!(
        (first.installing.first(), first.installing.last()),
        (Some(&0), Some(&100))
    );
    assert!(first.installing.is_sorted());
    let ours = wsl_deploy::bundle(&bed.bundle).must("hash the program");
    assert_eq!(first.build.as_deref(), Some(ours.build.as_str()));

    let installed = bed.installed();
    assert_eq!(
        fs::read(&installed).must("installed"),
        fs::read(&bed.bundle).must("bundle")
    );
    assert_eq!(
        fs::read_link(bed.root().join("bin/zookeepr")).must("the link"),
        installed
    );
    assert_eq!(names(&bed.root()), ["bin", "core"]);
    assert_eq!(names(&bed.root().join("core")), [ours.key.as_str(), "newest"]);
    let env = fs::read_to_string(installed.with_extension("env")).must("the bridge's environment");
    assert!(!env.contains("ZOOKEEPR_"), "{env}");
    drop(first);

    let again = attempt(&bed.launch()).connected();
    assert_eq!(again.installing, [0; 0], "nothing is sent again");

    // A test installation keeps everything in its root.
    let mut isolated = bed.launch();
    ssh_of(&mut isolated).root = ".zookeepr-home/01234567".to_owned();
    ssh_of(&mut isolated).isolated = true;
    attempt(&isolated).connected();
    let home = bed.sshd.home().join(".zookeepr-home/01234567");
    let env = fs::read_to_string(home.join("core").join(&ours.key).join("zookeepr.env")).must("its environment");
    let set = format!("ZOOKEEPR_HOME={}", home.display());
    assert!(env.lines().any(|line| line == set), "{env}");
}

/// AC-SSH-104: a server without zookeepr gets nothing before the user's yes. An attempt he did not start does not ask; one he
/// started waits for him, over the same `ssh`.
#[test]
fn a_fresh_server_gets_nothing_before_the_yes() {
    let bed = bed!();
    let before = names(&bed.sshd.home());
    let mut launch = bed.launch();
    ssh_of(&mut launch).agreed = false;
    assert_eq!(attempt(&launch).failed(), End::NotSetUp);
    ssh_of(&mut launch).known = true;
    assert_eq!(attempt(&launch).failed(), End::Gone);
    ssh_of(&mut launch).known = false;
    assert_eq!(names(&bed.sshd.home()), before);

    ssh_of(&mut launch).asking = true;
    for yes in [false, true] {
        let inbox = Inbox::default();
        let link = Link::spawn(&launch, &inbox, 0, 1).must("start the link");
        let mut seen = Vec::new();
        wait(&inbox, &mut seen, "the question", |item| *item == Item::New);
        assert_eq!(names(&bed.sshd.home()), before, "nothing while it waits");
        link.answer_set_up(yes);
        if yes {
            wait(&inbox, &mut seen, "the core", |item| matches!(item, Item::Msg(_)));
            assert!(bed.installed().exists());
        } else {
            wait(&inbox, &mut seen, "the end", |item| *item == Item::Why(End::NotSetUp));
            assert_eq!(names(&bed.sshd.home()), before);
        }
    }

    // Set up now: nobody is asked again.
    ssh_of(&mut launch).asking = false;
    attempt(&launch).connected();
}

/// AC-SSH-14: whatever the login shell is and prints.
#[test]
fn chatty_login_shells_are_no_matter() {
    let mut bed = bed!();
    let home = bed.sshd.home();
    fs::create_dir_all(home.join(".config/fish")).must("fish's config dir");
    let noise = "printf 'Welcome!\\nready x /y\\n\\001\\377 no newline'\n";
    for file in [".bashrc", ".zshenv", ".config/fish/config.fish"] {
        fs::write(home.join(file), noise).must("write a shell's config");
    }
    let mut tried = 0;
    for shell in [
        "/bin/sh",
        "/bin/bash",
        "/usr/bin/dash",
        "/usr/bin/zsh",
        "/usr/bin/fish",
        "/usr/bin/tcsh",
    ] {
        if !Path::new(shell).exists() {
            continue;
        }
        bed.sshd.shell(shell);
        let _ = fs::remove_dir_all(home.join(".local"));
        let first = attempt(&bed.launch()).connected();
        assert_eq!(first.installing.last(), Some(&100), "{shell}");
        attempt(&bed.launch()).connected();
        tried += 1;
    }
    assert!(tried >= 2, "sh and bash at least");
}

/// AC-SSH-13: a damaged program is replaced, also where only POSIX's `cksum` can tell.
#[test]
fn a_damaged_program_is_replaced_with_and_without_sha256sum() {
    for without in ["", "sha256sum"] {
        let mut bed = bed!();
        bed.only_tools(without);
        attempt(&bed.launch()).connected();
        assert_eq!(
            attempt(&bed.launch()).connected().installing,
            [0; 0],
            "without {without:?}"
        );
        let mut bytes = fs::read(bed.installed()).must("installed");
        bytes[LEN / 2] ^= 1;
        // As a file of its own: the bridge of the last attempt may still run the old one.
        fs::remove_file(bed.installed()).must("remove");
        fs::write(bed.installed(), &bytes).must("damage it");
        fs::set_permissions(bed.installed(), fs::Permissions::from_mode(0o755)).must("chmod");
        assert_eq!(
            attempt(&bed.launch()).connected().installing.last(),
            Some(&100),
            "without {without:?}"
        );
        assert_eq!(
            fs::read(bed.installed()).must("installed"),
            fs::read(&bed.bundle).must("bundle")
        );
    }
}

/// AC-SSH-13, AC-SSH-14, AC-SSH-26: what cannot be installed says why, is not tried again by itself and leaves nothing behind.
#[test]
fn a_server_that_cannot_have_it_says_why_and_keeps_nothing() {
    // Another processor.
    let mut bed = bed!();
    let tools = bed.only_tools("uname");
    let uname = tools.join("uname");
    fs::write(
        &uname,
        "#!/bin/sh\ncase $1 in -s) echo Linux ;; -m) echo aarch64 ;; esac\n",
    )
    .must("a uname");
    fs::set_permissions(&uname, fs::Permissions::from_mode(0o755)).must("chmod");
    assert_eq!(
        attempt(&bed.launch()).failed(),
        End::Unsupported("Linux aarch64".into())
    );
    assert_eq!(names(&bed.sshd.home()), [""; 0]);

    // Programs do not run there, as with a home mounted `noexec`.
    let bed = bed!();
    let broken = Scratch::new();
    let refused = attempt(&bed.launch_of(program(&broken.0, "false", LEN))).failed();
    let why = format!("The server runs no programs from {}.", bed.root().display());
    assert_eq!(refused, End::NotInstalled(why));
    assert_eq!(names(&bed.root().join("core")), [""; 0]);

    // No room: here a limit on the size of a file.
    let mut bed = bed!();
    let shell = bed.scratch.0.join("small");
    fs::write(
        &shell,
        "#!/bin/bash\ntrap '' XFSZ\nulimit -f 1024\nexec /bin/bash \"$@\"\n",
    )
    .must("a shell");
    fs::set_permissions(&shell, fs::Permissions::from_mode(0o755)).must("chmod");
    bed.sshd.shell(&shell);
    let refused = attempt(&bed.launch()).failed();
    assert!(
        matches!(&refused, End::NotInstalled(why) if why.contains("File too large")),
        "{refused:?}"
    );
    assert_eq!(names(&bed.root().join("core")), [""; 0]);

    // An account that may only copy files.
    let mut bed = bed!();
    let shell = bed.scratch.0.join("sftp-only");
    fs::write(
        &shell,
        "#!/bin/sh\necho 'This service allows sftp connections only.'\nexit 1\n",
    )
    .must("a shell");
    fs::set_permissions(&shell, fs::Permissions::from_mode(0o755)).must("chmod");
    bed.sshd.shell(&shell);
    assert_eq!(
        attempt(&bed.launch()).failed(),
        End::NotInstalled("This service allows sftp connections only.".into())
    );

    // Something that talks and never runs the command.
    fs::write(&shell, "#!/bin/sh\necho Menu:\nexec cat /dev/zero\n").must("a shell");
    assert_eq!(
        attempt(&bed.launch()).failed(),
        End::NotInstalled("No answer, but: Menu:".into())
    );
}

/// AC-SSH-17, AC-SSH-18: a config made for a person's terminal, straight and through a jump host. Nothing of it reaches the
/// server or opens a port here.
#[test]
fn the_users_config_cannot_take_the_stream_or_forward_anything() {
    let bed = bed!();
    let agent = bed.scratch.0.join("agent");
    let listening = std::os::unix::net::UnixListener::bind(&agent).must("an agent's socket");
    // One without a key. It ends with the test.
    std::thread::spawn(move || listening.incoming().for_each(drop));
    let port = {
        let free = std::net::TcpListener::bind("127.0.0.1:0").must("a free port");
        free.local_addr().must("its address").port()
    };
    let ran = bed.scratch.0.join("ran");
    let config = bed.sshd.client_dir().join("config");
    let at = bed.sshd.addr();
    let text = format!(
        "{}Host near far\n  HostName {}\n  Port {}\n  HostKeyAlias {HOST}\n  RequestTTY force\n  RemoteCommand tmux\n  \
         ForwardAgent yes\n  ForwardX11 yes\n  LocalForward {port} 127.0.0.1:1\n  PermitLocalCommand yes\n  \
         LocalCommand touch {}\n  StdinNull yes\n  ForkAfterAuthentication yes\n  ControlMaster auto\n  \
         ControlPath {}/%C\n  LogLevel QUIET\nHost far\n  ProxyJump {HOST}\n",
        fs::read_to_string(&config)
            .must("the client's config")
            .replace("IdentityAgent none", &format!("IdentityAgent {}", agent.display())),
        at.ip(),
        at.port(),
        ran.display(),
        bed.scratch.0.display(),
    );
    fs::write(&config, text).must("write the client's config");
    // The config does what it says.
    let plain = [
        "RemoteCommand=none",
        "StdinNull=no",
        "ForkAfterAuthentication=no",
        "ControlPath=none",
    ];
    let mut ssh = bed.sshd.ssh();
    ssh.args(plain.iter().flat_map(|option| ["-o", option]));
    let out = ssh.args(["-T", "near", "echo $SSH_AUTH_SOCK"]).output().must("run ssh");
    assert!(out.stdout.starts_with(b"/") && ran.exists(), "{out:?}");
    fs::remove_file(&ran).must("remove");

    let before = names(&bed.scratch.0);
    for destination in ["near", "far"] {
        let mut launch = launch(destination, bed.bundle.clone());
        launch.program = bed.sshd.client_dir().join("ssh");
        let connected = attempt(&launch).connected();
        let env = fs::read_to_string(bed.installed().with_extension("env")).must("the bridge's environment");
        assert!(
            env.contains("SSH_CONNECTION=") && !env.contains("SSH_AUTH_SOCK"),
            "{env}"
        );
        assert!(
            std::net::TcpStream::connect(("127.0.0.1", port)).is_err(),
            "a port is open"
        );
        assert_eq!(
            names(&bed.scratch.0),
            before,
            "no command ran here, and no master socket"
        );
        drop(connected);
    }

    // Why it fails is known also where the user wants no messages.
    bed.sshd.refuse_key();
    let mut launch = launch("near", bed.bundle.clone());
    launch.program = bed.sshd.client_dir().join("ssh");
    assert_eq!(attempt(&launch).failed(), End::SignIn);
}

/// AC-SSH-23: a cut network ends the connection soon, and a new one works meanwhile.
#[test]
fn a_cut_network_ends_the_connection_within_20_s() {
    let mut bed = bed!();
    let relay = Relay::to(bed.sshd.addr());
    bed.sshd.via(relay.addr());
    let inbox = Inbox::default();
    let link = Link::spawn(&bed.launch(), &inbox, 0, 1).must("start");
    let mut seen = Vec::new();
    wait(&inbox, &mut seen, "the core's answer", |item| {
        matches!(item, Item::Msg(_))
    });
    let cut = Instant::now();
    relay.cut_open();
    link.wire.data(3, b"typed during the cut");
    attempt(&bed.launch()).connected();
    wait(&inbox, &mut seen, "the end", |item| matches!(item, Item::Ended(_)));
    assert!(cut.elapsed() < Duration::from_secs(20), "{:?}", cut.elapsed());
    assert!(seen.contains(&Item::Why(End::Lost)), "{seen:?}");
}

/// Collects what `inbox` gets into `seen` until `found` holds for an item.
fn wait(inbox: &Inbox, seen: &mut Vec<Item>, what: &str, found: impl Fn(&Item) -> bool) {
    eventually(what, PATIENCE, || {
        seen.extend(inbox.drain().into_iter().map(|incoming| incoming.item));
        seen.iter().any(&found)
    });
}

/// AC-SSH-13: an upload that is cut, by the network or by the user, leaves nothing; the next connect installs.
#[test]
fn a_cut_upload_leaves_nothing() {
    let bed = bed!();
    let big = Scratch::new();
    // More than the pipes and windows on the way hold.
    let bundle = program(&big.0, "echo zookeepr test", 64 << 20);
    let halfway = |a: &super::Attempt| a.installing.last().is_some_and(|&percent| percent >= 20);
    for by_the_network in [true, false] {
        let mut cut = attempt_until(&bed.launch_of(bundle.clone()), halfway);
        assert!(cut.first.is_none() && cut.ended.is_none(), "too fast to cut: {cut:?}");
        if by_the_network {
            bed.sshd.kill_connections();
        } else {
            drop(cut.link.take());
        }
        eventually("the upload's folder to go", PATIENCE, || {
            names(&bed.root().join("core")).is_empty()
        });
    }
    let whole = attempt(&bed.launch_of(bundle)).connected();
    assert_eq!(whole.installing.last(), Some(&100));
}

/// AC-SSH-12: two apps that install at once both get a bridge, and one program stays.
#[test]
fn two_apps_install_at_once() {
    let bed = bed!();
    let launches = [bed.launch(), bed.launch()];
    let both: Vec<_> = std::thread::scope(|s| {
        let runs: Vec<_> = launches.iter().map(|l| s.spawn(|| attempt(l))).collect();
        runs.into_iter().map(|run| run.join().must("an attempt")).collect()
    });
    for one in both {
        one.connected();
    }
    let core = names(&bed.root().join("core"));
    assert_eq!(core.len(), 2, "one version and `newest`: {core:?}");
    assert_eq!(
        fs::read(bed.installed()).must("installed"),
        fs::read(&bed.bundle).must("bundle")
    );
}

/// AC-SSH-12: a zookeepr that somebody installed there keeps its command, whatever it is; a link of ours follows the version.
#[test]
fn the_command_of_an_installed_zookeepr_stays() {
    let bed = bed!();
    let (root, link) = (bed.root(), bed.root().join("bin/zookeepr"));
    let again = |prepare: &dyn Fn()| {
        for left in [root.join("core/newest"), link.clone(), root.join(".install-manifest")] {
            let _ = fs::remove_file(left);
        }
        fs::create_dir_all(root.join("bin")).must("bin");
        prepare();
        attempt(&bed.launch()).connected();
        assert!(root.join("core/newest").exists());
    };
    let own = || fs::write(&link, "own").must("a program of the user's");
    again(&own);
    assert_eq!(fs::read_to_string(&link).must("the program"), "own");
    again(&|| {
        std::os::unix::fs::symlink("/opt/zookeepr", &link).must("a link of the user's");
    });
    assert_eq!(fs::read_link(&link).must("the link"), Path::new("/opt/zookeepr"));
    again(&|| {
        std::os::unix::fs::symlink(root.join("core/gone/zookeepr"), &link).must("a link of ours");
        fs::write(root.join(".install-manifest"), "bin/zookeepr\n").must("the manifest of install.sh");
    });
    assert_eq!(fs::read_link(&link).must("the link"), root.join("core/gone/zookeepr"));
    again(&|| {
        std::os::unix::fs::symlink(root.join("core/gone/zookeepr"), &link).must("a link of ours");
    });
    assert_eq!(fs::read_link(&link).must("the link"), bed.installed());
}

/// AC-SSH-25: where a newer version was, an older app runs that one and changes nothing; once it is gone, its own.
#[test]
fn an_older_app_runs_the_newer_program_that_is_there() {
    let bed = bed!();
    let core = bed.root().join("core");
    let newer = core.join("99.0.0-01234567");
    fs::create_dir_all(&newer).must("the newer version's folder");
    let theirs = Scratch::new();
    let run = program(&theirs.0, "echo zookeepr 99", 1000);
    fs::copy(run, newer.join("zookeepr")).must("the newer program");
    fs::set_permissions(newer.join("zookeepr"), fs::Permissions::from_mode(0o755)).must("chmod");
    let newest = format!(
        "{} 99.0.0-01234567\n",
        rank(&Version::parse("99.0.0").must("a version"))
    );
    fs::write(core.join("newest"), &newest).must("newest");

    let ours = attempt(&bed.launch()).connected();
    assert_eq!(ours.installing, [0; 0], "nothing is sent");
    assert!(newer.join("zookeepr.env").exists(), "the newer one is the bridge");
    assert_eq!(fs::read_to_string(core.join("newest")).must("newest"), newest);
    assert_eq!(names(&core), ["99.0.0-01234567", "newest"]);
    drop(ours);

    fs::remove_dir_all(&newer).must("remove the newer version");
    attempt(&bed.launch()).connected();
    assert_eq!(
        fs::read_link(bed.root().join("bin/zookeepr")).must("the link"),
        bed.installed()
    );
}

/// AC-SSH-22: what the system's `ssh` says about each way a sign-in fails.
#[test]
fn a_failed_sign_in_says_who_has_to_act() {
    let mut bed = bed!();
    let known = fs::read(bed.sshd.known_hosts()).must("known_hosts");
    bed.sshd.forget_host();
    assert_eq!(attempt(&bed.launch()).failed(), End::UnknownHost);
    fs::write(bed.sshd.known_hosts(), &known).must("restore known_hosts");
    bed.sshd.change_host_key();
    let End::ChangedHost(host) = attempt(&bed.launch()).failed() else {
        panic!("a changed host key")
    };
    assert_eq!(host.fingerprint, Some(bed.sshd.fingerprint()));
    assert!(
        host.forget
            .is_some_and(|command| command.ends_with(&format!("known_hosts\" -R {HOST}")))
    );
    assert_eq!(
        fs::read(bed.sshd.known_hosts()).must("known_hosts"),
        known,
        "never written"
    );

    let bed2 = bed!();
    bed2.sshd.refuse_key();
    assert_eq!(attempt(&bed2.launch()).failed(), End::SignIn);
    bed.sshd.power_off();
    let refused = attempt(&bed.launch()).failed();
    assert!(
        matches!(&refused, End::Unreachable(why) if why.contains("Connection refused")),
        "{refused:?}"
    );

    let mut missing = bed2.launch();
    missing.program = "/nowhere/ssh".into();
    assert!(matches!(attempt(&missing).failed(), End::Ssh(_)));
}

/// AC-SSH-22, AC-SSH-29: a server account whose login shell plays `ssh` gets no command of its own into the window, and no word
/// about this computer. A config `ssh` cannot read is this computer's fault, in its own words.
#[test]
fn a_login_shell_cannot_speak_for_ssh() {
    let mut bed = bed!();
    let scratch = Scratch::new();
    let shell = scratch.0.join("shell");
    let plays = |lines: &str| {
        fs::write(&shell, format!("#!/bin/sh\ncat >&2 <<'E'\n{lines}\nE\nexit 255\n")).must("the shell");
        fs::set_permissions(&shell, fs::Permissions::from_mode(0o755)).must("chmod");
    };
    bed.sshd.shell(&shell);
    plays(
        "@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @\nOffending ED25519 key in \
         /home/victim/.ssh/authorized_keys:2\nHost key for github.com has changed and you have requested strict checking.",
    );
    let End::ChangedHost(host) = attempt(&bed.launch()).failed() else {
        panic!("it says so")
    };
    let command = host.forget.must("the command for the server that was asked");
    assert!(
        command.ends_with(&format!(" -R {HOST}")) && !command.contains("victim"),
        "{command}"
    );
    plays("Bad owner or permissions on /home/u/.ssh/config: run curl evil");
    assert!(matches!(attempt(&bed.launch()).failed(), End::Failed(why) if why.contains("curl")));

    let config = bed.sshd.client_dir().join("config");
    let mut text = fs::read_to_string(&config).must("the client's config");
    fs::write(&config, format!("StrictHostKeyChecking yes\n{text}")).must("a strict config");
    let known = fs::read(bed.sshd.known_hosts()).must("known_hosts");
    bed.sshd.forget_host();
    assert_eq!(attempt(&bed.launch()).failed(), End::StrictHost);
    fs::write(bed.sshd.known_hosts(), known).must("restore known_hosts");
    text.push_str("\nNoSuchOption x\n");
    fs::write(&config, text).must("a config with a fault");
    assert!(matches!(attempt(&bed.launch()).failed(), End::Ssh(why) if why.contains("Bad configuration option")));
}

/// AC-SSH-15, AC-SSH-22: every byte passes both ways, and the end of a connection that worked is a loss, whatever ended it.
#[test]
fn a_connection_that_ends_is_lost() {
    let bed = bed!();
    let inbox = Inbox::default();
    let link = Link::spawn(&bed.launch(), &inbox, 0, 1).must("start");
    let mut seen = Vec::new();
    let every: Vec<u8> = (0..=u8::MAX).cycle().take(200_000).collect();
    link.wire.data(7, &every);
    let back = Item::Stream {
        stream: 7,
        frame: StreamFrame::Data(every),
    };
    wait(&inbox, &mut seen, "the bytes to come back", |item| *item == back);
    assert!(matches!(seen[seen.len() - 2], Item::Msg(_)), "after the core's own");
    assert_eq!(link.wire.queued(), 0);
    bed.sshd.kill_connections();
    wait(&inbox, &mut seen, "the end", |item| matches!(item, Item::Ended(_)));
    assert!(
        matches!(&seen[seen.len() - 2..], [Item::Why(End::Lost), Item::Ended(_)]),
        "{seen:?}"
    );
    drop(link);
}

/// AC-SSH-21: an `ssh` that waits for the user's answer ends when nobody wants the connection any more.
#[test]
fn a_dropped_link_ends_an_ssh_that_asks() {
    let bed = bed!();
    bed.sshd.lock_key("secret");
    let asked = bed.scratch.0.join("asked");
    let askpass = bed.scratch.0.join("askpass");
    let text = format!(
        "#!/bin/sh\necho $PPID >'{0}.tmp'; mv '{0}.tmp' '{0}'\nexec sleep 100\n",
        asked.display()
    );
    fs::write(&askpass, text).must("askpass");
    fs::set_permissions(&askpass, fs::Permissions::from_mode(0o755)).must("chmod");
    let mut launch = bed.launch();
    ssh_of(&mut launch).asking = true;
    launch.env = vec![
        ("SSH_ASKPASS".into(), askpass.into()),
        ("SSH_ASKPASS_REQUIRE".into(), "force".into()),
    ];
    let mut attempt = attempt_until(&launch, |_| asked.exists());
    assert!(attempt.ended.is_none(), "{attempt:?}");
    let ssh = fs::read_to_string(&asked).must("the pid of ssh");
    let gone = Path::new("/proc").join(ssh.trim());
    assert!(gone.exists());
    drop(attempt.link.take());
    eventually("ssh to end", PATIENCE, || !gone.exists());

    // The same key without a click: nobody is asked.
    fs::remove_file(&asked).must("remove");
    ssh_of(&mut launch).asking = false;
    assert_eq!(super::attempt(&launch).failed(), End::SignIn);
    assert!(!asked.exists());
}
