//! AC-SSH-84: the scripts that run on a server, and the installer, delete nothing but zookeepr's, whatever part of them arrives and whatever
//! the environment says. They run here in a home full of the user's files, with an `rm` that refuses to leave it.
#![cfg(target_os = "linux")]

use std::collections::BTreeMap;
use std::fs;
use std::io::Write as _;
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use zookeepr_app::vm::deploy::Bundle;
use zookeepr_app::vm::{ssh_deploy, ssh_remove};
use zookeepr_testkit::Must as _;

const SHARE: &str = ".local/share/zookeepr";
const STATE: &str = ".local/state/zookeepr";
const KEY: &str = "0.1.0-alpha.6-0123abcd";

/// A home with zookeepr in it and with files of the user's, some in folders that are called as zookeepr's are.
struct Bed(PathBuf);

impl Drop for Bed {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn put(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().must("a parent")).must("a folder");
    fs::write(path, text).must("a file");
}

fn script_file(path: &Path, text: &str) {
    put(path, text);
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).must("a program");
}

impl Bed {
    fn new() -> Bed {
        static N: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "zk-scripts-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        );
        let bed = Bed(std::env::temp_dir().join(name));
        for file in [
            ".bashrc",
            "projects/zookeepr/.git/HEAD",
            "projects/zookeepr/bin/build",
            "projects/zookeepr/core/main.rs",
            "projects/zookeepr/files/a",
            ".local/share/other/data",
            ".local/state/other",
            ".config/other",
        ] {
            put(&bed.home().join(file), "mine");
        }
        put(&bed.0.join("run/other"), "mine");
        // The last line of defense for the computer that runs this test.
        script_file(
            &bed.0.join("bin/rm"),
            &format!(
                "#!/bin/sh\nif test -e {0}/cannot; then exit 1; fi\nfor arg; do case $arg in -*) ;; {0}/*) ;; *) echo \"$arg\" >>{0}/escaped; exit 1 ;; esac; done\n\
                 exec /bin/rm \"$@\"\n",
                bed.0.display()
            ),
        );
        // Nor does anything here end a program, load something or start a session.
        put(&bed.0.join("no-kill"), "kill() { :; }\nreadonly -f kill\n");
        for name in ["curl", "wget", "setsid", "systemd-run"] {
            script_file(&bed.0.join("bin").join(name), "#!/bin/sh\nexit 1\n");
        }
        bed.install();
        bed
    }

    fn home(&self) -> PathBuf {
        self.0.join("home")
    }

    fn at(&self, path: &str) -> PathBuf {
        self.home().join(path)
    }

    fn install(&self) {
        script_file(
            &self.at(&format!("{SHARE}/core/{KEY}/zookeepr")),
            &format!("#!/bin/sh\necho \"$*\" >>{}/calls\n", self.0.display()),
        );
        put(
            &self.at(&format!("{SHARE}/core/newest")),
            &format!("1000001006 {KEY}\n"),
        );
        for file in [
            "core.json",
            "core.json.bak",
            "core.log",
            "files/t_1/a.png",
            "hooks/lock",
        ] {
            put(&self.at(STATE).join(file), "{}");
        }
        put(&self.0.join("run/zookeepr/core.sock"), "");
    }

    /// Everything of the user's, with its text.
    fn mine(&self) -> BTreeMap<PathBuf, String> {
        let ours = [self.at(SHARE), self.at(STATE), self.0.join("run/zookeepr")];
        let mut found = BTreeMap::new();
        let mut open = vec![self.home(), self.0.join("run")];
        while let Some(dir) = open.pop() {
            for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if ours.contains(&path) {
                    continue;
                }
                if path.is_dir() && !path.is_symlink() {
                    open.push(path);
                } else {
                    let text = fs::read_to_string(&path).unwrap_or_default();
                    found.insert(path, text);
                }
            }
        }
        found
    }

    /// A login's environment, in which every variable of the scripts has a value that would do harm.
    fn sh(&self) -> Command {
        let mut sh = Command::new("/bin/sh");
        let home = self.home();
        sh.env_clear()
            .env("PATH", format!("{}/bin:/usr/bin:/bin", self.0.display()))
            .env("HOME", &home)
            .env("XDG_RUNTIME_DIR", self.0.join("run"))
            .env("BASH_ENV", self.0.join("no-kill"))
            .env("TMPDIR", self.0.join("home"))
            .current_dir(&home)
            .stdin(Stdio::null());
        for name in [
            "root", "state", "run", "folder", "path", "new", "core", "program", "dest", "data", "tmp",
        ] {
            sh.env(name, &home);
        }
        sh.env("sub", "projects/").env("isolated", "0").env("id", "x");
        sh
    }

    fn run(&self, text: &str) -> Output {
        self.sh().arg("-c").arg(text).output().must("sh")
    }

    fn removal(&self) -> String {
        ssh_remove::script("k7", SHARE, false)
    }

    /// `text` runs and leaves everything of the user's as `mine` has it.
    fn spares(&self, shell: &str, text: &str, mine: &BTreeMap<PathBuf, String>, what: &str) {
        // What is left of a script may call itself for ever: little time, stack and memory, and nobody reads it.
        let limits = "ulimit -c 0; ulimit -s 512; ulimit -v 400000; ulimit -t 2; exec timeout -s KILL 5 $SHELL -c \"$0\" x --uninstall --purge";
        let ended = self
            .sh()
            .args(["-c", limits, text])
            .env("SHELL", shell)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .must("sh");
        let escaped = fs::read_to_string(self.0.join("escaped"));
        assert!(escaped.is_err(), "{what}: rm {escaped:?}");
        let left = self.mine();
        let gone: Vec<_> = mine
            .iter()
            .filter(|(path, text)| left.get(*path) != Some(*text))
            .collect();
        assert!(gone.is_empty(), "{what} took {gone:?} ({ended})");
        if !self.at(SHARE).join("core/newest").exists() || !self.at(STATE).join("core.json").exists() {
            self.install();
        }
    }
}

fn answer(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn connecting() -> String {
    let bundle = Bundle {
        len: 4,
        sha256: "00".repeat(32),
        key: KEY.into(),
        build: "0.1.0".into(),
    };
    ssh_deploy::script(&ssh_deploy::Run {
        id: "n1",
        root: SHARE,
        bundle: &bundle,
        crc: 7,
        rank: 9_000_000_000,
        isolated: false,
        known: false,
        flags: &[],
    })
}

/// `text` without a part of it: cut after and before every byte (`every` line only), without every line and without 200
/// parts from everywhere.
fn cuts(text: &str, every: Every) -> Vec<(std::ops::Range<usize>, String)> {
    let len = text.len();
    let from = |at: &usize| every == Every::Byte || *at == 0 || text.as_bytes()[at - 1] == b'\n';
    let mut ranges: Vec<_> = (0..len).filter(from).flat_map(|at| [0..at, at..len]).collect();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        ranges.push(at..at + line.len());
        at += line.len();
    }
    let mut x = 0x2545_f491_4f6c_dd1d_u64;
    let mut below = |n: usize| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        usize::try_from(x % n as u64).must("a small number")
    };
    for _ in 0..200 {
        let start = below(len);
        let end = start + below(len - start) + 1;
        ranges.push(start..end);
    }
    let without = |cut: std::ops::Range<usize>| {
        let rest = [&text[..cut.start], &text[cut.end..]].concat();
        (cut, rest)
    };
    ranges.into_iter().map(without).collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Every {
    Byte,
    Line,
}

#[test]
fn no_part_of_a_script_takes_anything_of_the_users() {
    let installer = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../dist/install.sh");
    let installer = fs::read_to_string(installer).must("the installer");
    let installer = installer.replace(|c: char| !c.is_ascii(), ".");
    for (name, shell, every, text) in [
        ("remove", "/bin/sh", Every::Byte, ssh_remove::script("k7", SHARE, false)),
        ("connect", "/bin/sh", Every::Byte, connecting()),
        ("install.sh", "bash", Every::Line, installer),
    ] {
        assert!(text.is_ascii());
        let cuts = cuts(&text, every);
        let next = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get().min(12)) {
                scope.spawn(|| {
                    let bed = Bed::new();
                    let mine = bed.mine();
                    while let Some((cut, rest)) = cuts.get(next.fetch_add(1, Ordering::Relaxed)) {
                        bed.spares(shell, rest, &mine, &format!("{name} without {cut:?}"));
                    }
                });
            }
        });
    }
}

#[test]
fn a_whole_removal_takes_what_is_zookeeprs_and_says_so() {
    let bed = Bed::new();
    let mine = bed.mine();
    assert_eq!(answer(&bed.run(&bed.removal())), "k7 removed");
    assert_eq!(bed.mine(), mine);
    for gone in [bed.at(SHARE), bed.at(STATE), bed.0.join("run/zookeepr")] {
        assert!(!gone.exists(), "{}", gone.display());
    }
    let calls = fs::read_to_string(bed.0.join("calls")).must("its program ran");
    assert_eq!(calls, "core stop --removed\nagent hooks remove\n");
}

/// The command checks what arrived before any of it runs: a login script may have read the start.
#[test]
fn a_script_that_did_not_arrive_whole_does_not_run() {
    let bed = Bed::new();
    let text = bed.removal();
    let command = ssh_deploy::command(&text);
    let sent = |input: &str| {
        let mut child = bed
            .sh()
            .args(["-c", &command])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .must("sh");
        let mut stdin = child.stdin.take().must("its input");
        let _ = stdin.write_all(input.as_bytes());
        drop(stdin);
        child.wait_with_output().must("its end")
    };
    let changed = text.replacen("sub", "bus", 1);
    let longer = format!("{}{text}", "x");
    for input in [&text[1..], &text[700..], &text[..text.len() - 1], "", &changed, &longer] {
        let output = sent(input);
        assert_eq!((answer(&output).as_str(), output.status.code()), ("", Some(1)));
        let said = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(said.contains("did not arrive whole"), "{said}");
        assert!(bed.at(SHARE).join("core/newest").exists() && bed.at(STATE).join("core.json").exists());
    }
    assert!(!bed.0.join("calls").exists(), "zookeepr was not even called");
    assert_eq!(answer(&sent(&text)), "k7 removed");
}

/// AC-SSH-85: where a link leads, zookeepr's files go and the user's stay.
#[test]
fn a_linked_folder_is_emptied_of_what_is_zookeeprs() {
    let bed = Bed::new();
    let big = bed.0.join("home/disk/state");
    fs::create_dir_all(bed.at("disk")).must("a folder");
    fs::rename(bed.at(STATE), &big).must("moved");
    symlink(&big, bed.at(STATE)).must("a link");
    fs::rename(bed.at(SHARE), bed.at("disk/share")).must("moved");
    symlink(bed.at("disk/share"), bed.at(SHARE)).must("a link");
    fs::rename(bed.at("disk/state/files"), bed.at("disk/files")).must("moved");
    symlink(bed.at("disk/files"), big.join("files")).must("a link");
    for file in ["disk/share/notes", "disk/share/core/mine", "disk/files/mine"] {
        put(&bed.at(file), "mine");
    }
    let kept = [
        bed.at("disk/share/notes"),
        bed.at("disk/share/core/mine"),
        bed.at("disk/files/mine"),
    ];
    assert_eq!(answer(&bed.run(&bed.removal())), "k7 removed");
    let left: Vec<_> = bed
        .mine()
        .into_keys()
        .filter(|path| path.starts_with(bed.at("disk")))
        .collect();
    let mut expected = kept.to_vec();
    expected.push(big.join("files"));
    expected.sort();
    assert_eq!(left, expected, "a link of the user's inside stays too");
    assert!(!bed.at(STATE).is_symlink() && !bed.at(SHARE).is_symlink());
}

/// `XDG_STATE_HOME` may lead into a folder where the user has a project of that name.
#[test]
fn another_place_loses_only_zookeeprs_names() {
    let bed = Bed::new();
    let mine = bed.mine();
    let project = bed.at("projects/zookeepr");
    for file in ["core.json", "core.lock", "files/t_1/a", "terminal-bin/zookeepr"] {
        put(&project.join(file), "{}");
    }
    let run = |home: Option<&str>, state: &str| {
        let mut sh = bed.sh();
        match home {
            Some(home) => sh.env("HOME", home),
            None => sh.env_remove("HOME"),
        };
        answer(
            &sh.env("XDG_STATE_HOME", state)
                .arg("-c")
                .arg(bed.removal())
                .output()
                .must("sh"),
        )
    };
    for home in [None, Some("/"), Some("//"), Some("/."), Some("."), Some("")] {
        let said = run(home, "/");
        assert!(said.starts_with("k7 kept HOME is "), "{home:?}: {said}");
    }
    assert!(bed.at(SHARE).exists() && !bed.0.join("escaped").exists());
    let home = bed.home();
    assert_eq!(
        run(home.to_str(), bed.at("projects").to_str().must("text")),
        "k7 removed"
    );
    assert_eq!(bed.mine(), mine);
}

/// What a core of a server with `XDG_DATA_HOME` put there goes too, and nothing beside it. An installation there is its
/// user's own.
#[test]
fn the_cores_own_copy_goes_from_the_data_folder() {
    let bed = Bed::new();
    let mine = bed.mine();
    let copy = bed.at("projects/zookeepr/core").join(KEY).join("zookeepr");
    put(&copy, "");
    let run = || {
        let mut sh = bed.sh();
        sh.env("XDG_DATA_HOME", bed.at("projects")).arg("-c").arg(bed.removal());
        answer(&sh.output().must("sh"))
    };
    let manifest = bed.at("projects/zookeepr/.install-manifest");
    put(&manifest, "");
    assert_eq!(run(), "k7 own");
    assert!(copy.exists() && bed.at(STATE).exists());
    fs::remove_file(manifest).must("no installation");
    assert_eq!(run(), "k7 removed");
    assert!(!copy.exists());
    assert_eq!(bed.mine(), mine);
}

/// BusyBox' `flock` knows no `-w`: a free lock is free there too, and a held one keeps everything.
#[test]
fn a_lock_is_read_without_the_option_that_busybox_lacks() {
    let bed = Bed::new();
    put(&bed.at(STATE).join("core.lock"), "");
    let flock = |free: bool| {
        script_file(
            &bed.0.join("bin/flock"),
            &format!("#!/bin/sh\ntest \"$1\" = -n && {free}\n"),
        );
    };
    flock(false);
    assert_eq!(answer(&bed.run(&bed.removal())), "k7 kept its core is still running");
    assert!(bed.at(STATE).exists());
    flock(true);
    assert_eq!(answer(&bed.run(&bed.removal())), "k7 removed");
}

#[test]
fn what_cannot_be_deleted_is_not_called_gone() {
    let bed = Bed::new();
    let full = bed.0.join("cannot");
    put(&full, "");
    let said = answer(&bed.run(&bed.removal()));
    fs::remove_file(&full).must("rm works again");
    assert_eq!(
        said,
        format!("k7 kept {} could not be deleted", bed.at(STATE).display())
    );
    assert!(bed.at(SHARE).exists(), "so that it can be done again");
    // What was installed by hand is not touched at all.
    put(&bed.at(SHARE).join(".install-manifest"), "");
    assert_eq!(answer(&bed.run(&bed.removal())), "k7 own");
    assert!(bed.at(STATE).exists());
}

/// AC-SSH-83: gone, it is installed again only by somebody who asks for it.
#[test]
fn an_app_that_only_connects_again_finds_zookeepr_gone() {
    let bed = Bed::new();
    let known = connecting().replace("known='0'", "known='1'");
    assert_eq!(answer(&bed.run(&bed.removal())), "k7 removed");
    assert_eq!(answer(&bed.run(&known)), "n1 gone");
    assert!(!bed.at(SHARE).exists());
    assert!(answer(&bed.run(&connecting())).starts_with("n1 missing"));
}

/// The rules of what may go stand in three files, since each is sent or downloaded alone.
#[test]
fn the_rules_are_the_same_everywhere() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let rules = |text: &str, file: &str| {
        let text = text.replace('\r', "");
        let from = text.find("# ---- What zookeepr deletes").must(file);
        let to = text[from..].find("    rm -rf -- \"${1:?}\"\n}\n").must(file);
        text[from..from + to].to_owned()
    };
    let ours = rules(ssh_remove::SCRIPT, "ssh-remove.sh");
    for file in ["dist/install.sh", "dist/install.ps1"] {
        let text = fs::read_to_string(root.join(file)).must(file);
        assert!(rules(&text, file) == ours, "{file} has other rules than ssh-remove.sh");
    }
}
