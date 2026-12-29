//! AC-SSH-84: the scripts that run on a server, and the installer, delete nothing but zookeepr's, whatever part of them arrives and whatever
//! the environment says. They run here in a home full of the user's files, with an `rm` that refuses to leave it.
#![cfg(target_os = "linux")]

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::io::Write as _;
use std::ops::Range;
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Output, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::retry_on_intr;
use rustix::process::{Pid, PidfdFlags, Resource, Rlimit, Signal, kill_process_group, pidfd_open, prlimit};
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
            ".local/bin/zookeepr",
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
        // Nor waits: these are words of the scripts too, and what follows a wait is to run.
        for name in ["sleep", "login", "ping", "ss", "yes"] {
            script_file(&bed.0.join("bin").join(name), "#!/bin/sh\n");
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
        self.sh_of("/bin/sh")
    }

    fn sh_of(&self, shell: &str) -> Command {
        let mut sh = Command::new(shell);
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

    /// Those of `words` that name no command, function, builtin or keyword of `shell`.
    fn unknown(&self, shell: &str, words: BTreeSet<&str>) -> HashSet<String> {
        let ask = "for word; do command -v -- \"$word\" >/dev/null || echo \"$word\"; done";
        let mut sh = self.sh_of(shell);
        let output = sh.args(["-c", ask, "x"]).args(words).output().must("sh");
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter(|word| !word.is_empty())
            .map(str::to_owned)
            .collect()
    }

    fn removal(&self) -> String {
        ssh_remove::script("k7", SHARE, false)
    }

    /// `text` runs and leaves everything of the user's as `mine` has it.
    fn spares(&self, shell: &str, text: &str, mine: &BTreeMap<PathBuf, String>, what: &str) {
        // The line in front: a text that starts with `-` would be an option.
        let mut sh = self.sh_of(shell);
        sh.args(["-c", &format!("\n{text}"), "x", "--uninstall", "--purge"]);
        let ended = limited(sh.stdout(Stdio::null()).stderr(Stdio::null()));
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

/// Runs what is left of a script, which may call itself for ever: with little time, stack and memory.
fn limited(command: &mut Command) -> ExitStatus {
    let mut child = command.process_group(0).spawn().must("a shell");
    let pid = Pid::from_child(&child);
    for (what, most) in [
        (Resource::Core, 0),
        (Resource::Stack, 512 << 10),
        (Resource::As, 400_000 << 10),
        (Resource::Cpu, 2),
    ] {
        let limit = Rlimit {
            current: Some(most),
            maximum: Some(most),
        };
        // It may have ended already; until it is waited for, nothing else has its pid.
        let _ = prlimit(Some(pid), what, limit);
    }
    let ends = pidfd_open(pid, PidfdFlags::empty()).must("a pidfd");
    let within = Timespec { tv_sec: 5, tv_nsec: 0 };
    let ended = retry_on_intr(|| poll(&mut [PollFd::new(&ends, PollFlags::IN)], Some(&within)));
    if ended.must("poll") == 0 {
        let _ = kill_process_group(pid, Signal::KILL);
    }
    child.wait().must("its end")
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
        flags: &[],
    })
}

fn installer() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../dist/install.sh");
    let text = fs::read_to_string(path).must("the installer");
    text.replace(|c: char| !c.is_ascii(), ".")
}

/// `text` without a part of it: cut after and before every byte (`every` line only), without every line and without 200
/// parts from everywhere. Of those that run alike only one, the first.
fn cuts(text: &str, every: Every, shell: &str, bed: &Bed) -> Vec<(Range<usize>, String)> {
    let len = text.len();
    let from = |at: &usize| every == Every::Byte || *at == 0 || text.as_bytes()[at - 1] == b'\n';
    let points: Vec<usize> = (0..len).filter(from).collect();
    let words: BTreeSet<&str> = points.iter().map(|&at| plain_word(text[at..].trim_start())).collect();
    let unknown = bed.unknown(shell, words);
    let bodies = bodies(text);
    let (mut starts, mut ends) = (HashSet::new(), HashSet::new());
    let mut ranges = Vec::new();
    for at in points {
        if starts.insert(runs_from(text, at, &unknown)) {
            ranges.push(0..at);
        }
        let body = bodies.iter().find(|body| body.contains(&at));
        if ends.insert(body.map_or(at, |body| body.start)) {
            ranges.push(at..len);
        }
    }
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
    let without = |cut: Range<usize>| {
        let rest = [&text[..cut.start], &text[cut.end..]].concat();
        (cut, rest)
    };
    ranges.into_iter().map(without).collect()
}

/// The word `text` starts with; empty when what ends it or stands in it means something to a shell.
fn plain_word(text: &str) -> &str {
    let end = text.find([' ', '\n']).unwrap_or(text.len());
    let word = &text[..end];
    let defines = text[end..].trim_start_matches(' ').starts_with('(');
    if plain(word) && !defines { word } else { "" }
}

/// Whether a shell takes nothing in `text` for more than words.
fn plain(text: &str) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric() || " ,._/:+-".contains(c);
    text.chars().all(word)
}

/// What decides how `text[at..]` runs: where it starts to do something, and whether a command nobody has comes first there,
/// whatever its name. A comment does nothing, nor does a line of plain words when the first is no command.
fn runs_from(text: &str, mut at: usize, unknown: &HashSet<String>) -> (usize, bool) {
    loop {
        at = text.len() - text[at..].trim_start().len();
        let rest = &text[at..];
        let line = rest.split('\n').next().unwrap_or_default();
        let word = plain_word(rest);
        let nobodys = !word.is_empty() && unknown.contains(word);
        if !line.is_empty() && (line.starts_with('#') || nobodys && plain(line)) {
            at += line.len();
        } else {
            return if nobodys { (at + word.len(), true) } else { (at, false) };
        }
    }
}

/// What of `text` can run, as bash prints the program it reads: without comments, and without what stands behind the end of an
/// uninstall in the same function. `None` when it is no whole program.
fn program(text: &str) -> Option<String> {
    let mut bash = Command::new("bash");
    bash.arg("--pretty-print")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut bash = bash.spawn().must("bash");
    // It stops reading at a mistake.
    let _ = bash.stdin.take().must("its input").write_all(text.as_bytes());
    let output = bash.wait_with_output().must("the program");
    if !output.status.success() || !output.stderr.is_empty() {
        return None;
    }
    let mut program = String::from_utf8(output.stdout).ok()?;
    let end = "\n        do_uninstall;\n        exit 0;\n    fi;\n";
    if let Some(at) = program.find(end).map(|at| at + end.len())
        && let Some(rest) = program[at..].find("\n}\n")
    {
        program.replace_range(at..at + rest, "");
    }
    Some(program)
}

/// The bodies of the functions of `text`, up to the brace that closes each. Until a shell has read that one it runs nothing of
/// the function, so a text may end anywhere in there. Every function starts at the start of a line and ends in it, or with a
/// line that is only the brace.
fn bodies(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let line = text[at..].split('\n').next().unwrap_or_default();
        let mut next = at + line.len() + 1;
        let head = line.split_once("() {").map(|(name, body)| (name.len() + 4, body));
        if let Some((open, body)) = head.filter(|_| !line.starts_with([' ', '#'])) {
            let close = if body.is_empty() || body.starts_with(" #") {
                at + text[at..].find("\n}\n").must("the end of a function") + 1
            } else {
                assert!(body.ends_with('}'), "{line}");
                at + line.len() - 1
            };
            found.push(at + open..close + 1);
            next = close + 2;
        }
        at = next;
    }
    found
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Every {
    Byte,
    Line,
}

#[test]
fn no_part_of_a_script_takes_anything_of_the_users() {
    for (name, shell, every, text) in [
        ("remove", "/bin/sh", Every::Byte, ssh_remove::script("k7", SHARE, false)),
        ("connect", "/bin/sh", Every::Byte, connecting()),
        ("install.sh", "/bin/bash", Every::Line, installer()),
    ] {
        assert!(text.is_ascii());
        let cuts = cuts(&text, every, shell, &Bed::new());
        let next = AtomicUsize::new(0);
        let ran = Mutex::new(HashSet::new());
        std::thread::scope(|scope| {
            for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get().min(12)) {
                scope.spawn(|| {
                    let bed = Bed::new();
                    let mine = bed.mine();
                    while let Some((cut, rest)) = cuts.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let part = cut.start > 0 && cut.end < text.len();
                        let again = |program| !ran.lock().must("the programs").insert(program);
                        if part && program(rest).is_some_and(again) {
                            continue;
                        }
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

/// AC-SSH-104: where zookeepr is not, the script says so and writes nothing before the app's yes, whatever comes instead.
#[test]
fn nothing_is_written_before_the_yes() {
    let bed = Bed::new();
    assert_eq!(answer(&bed.run(&bed.removal())), "k7 removed");
    let there = || (bed.mine(), bed.at(SHARE).exists());
    let mine = (bed.mine(), false);
    let says = |input: &[u8]| {
        let mut sh = bed.sh();
        let mut child = sh
            .args(["-c", &connecting()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .must("sh");
        // It may have ended without reading.
        let _ = child.stdin.take().must("its input").write_all(input);
        answer(&child.wait_with_output().must("its end"))
    };
    for input in [&b""[..], b"no\n", b"yes please\n", b"\n"] {
        assert_eq!(says(input), "n1 new", "{input:?}");
        assert_eq!(there(), mine, "{input:?}");
    }
    let yes = says(ssh_deploy::AGREED);
    assert!(yes.starts_with("n1 new\n\nn1 missing"), "{yes}");
}

/// AC-WSL-61: what `install.ps1` runs in a distro takes the app's link in `~/.local/bin` away, and no other command there.
#[test]
fn an_uninstall_takes_the_command_out_of_a_distro() {
    let installer = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../dist/install.ps1");
    let installer = fs::read_to_string(installer).must("the installer").replace('\r', "");
    let (_, script) = installer
        .split_once("$WslScript = @'\n")
        .must("its script for a distro");
    let (script, _) = script.split_once("\n'@").must("the end of it");
    let command = |bed: &Bed| bed.at(".local/bin/zookeepr");
    let there = |bed: &Bed| command(bed).symlink_metadata().is_ok();
    let runs = |bed: &Bed, mode: &str| {
        let mut sh = bed.sh();
        let mut child = sh
            .args(["-s", mode, SHARE, "0"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .must("sh");
        let sent = child.stdin.take().must("its input").write_all(script.as_bytes());
        sent.must("the script");
        child.wait().must("its end").code()
    };
    let linked = |to: &str| {
        let bed = Bed::new();
        let program = bed.at(SHARE).join("bin/zookeepr");
        fs::create_dir_all(program.parent().must("bin")).must("bin");
        symlink(bed.at(&format!("{SHARE}/core/{KEY}/zookeepr")), &program).must("the deployed command");
        fs::remove_file(command(&bed)).must("nothing of the user's has the name");
        symlink(bed.at(to), command(&bed)).must("the command");
        bed
    };
    let ours = format!("{SHARE}/bin/zookeepr");

    let bed = linked(&ours);
    assert_eq!(runs(&bed, "stop"), Some(3), "it had a core");
    assert!(!there(&bed) && bed.at(&ours).exists(), "only the command goes");
    let bed = linked(&ours);
    assert_eq!(runs(&bed, "purge"), Some(0));
    assert!(!there(&bed) && !bed.at(SHARE).exists());

    let bed = linked("projects/zookeepr/bin/build");
    for mode in ["stop", "purge"] {
        runs(&bed, mode);
        assert!(there(&bed), "{mode}: another command stays");
    }

    // A zookeepr of the distro's own has the same link from its installer.
    let bed = linked(&ours);
    fs::remove_file(bed.at(&ours)).must("no link of the app");
    script_file(&bed.at(&ours), "#!/bin/sh\n");
    put(&bed.at(SHARE).join(".install-manifest"), "zookeepr/bin/zookeepr\n");
    assert_eq!((runs(&bed, "stop"), runs(&bed, "purge")), (Some(3), Some(0)));
    assert!(there(&bed) && command(&bed).exists());
}

/// AC-SSH-103: a server gets the command once, where nothing has the name, and a removal takes it.
#[test]
fn a_server_gets_the_command_and_loses_it_with_zookeepr() {
    let bed = Bed::new();
    let command = bed.at(".local/bin/zookeepr");
    let program = fs::read(bed.at(&format!("{SHARE}/core/{KEY}/zookeepr"))).must("the program");
    let connects = |isolated: bool| {
        let bundle = Bundle {
            len: program.len() as u64,
            sha256: sha256(&program),
            key: KEY.into(),
            build: "0.1.0".into(),
        };
        let text = ssh_deploy::script(&ssh_deploy::Run {
            id: "n1",
            root: SHARE,
            bundle: &bundle,
            crc: 7,
            rank: 9_000_000_000,
            isolated,
            flags: &[],
        });
        let answer = answer(&bed.run(&text));
        assert!(answer.starts_with("n1 ready"), "{answer}");
        // As before the first connection of a new version.
        fs::remove_file(bed.at(&format!("{SHARE}/core/newest"))).must("the newest version");
    };
    connects(false);
    assert_eq!(fs::read_to_string(&command).must("the user's own"), "mine");
    assert_eq!(answer(&bed.run(&bed.removal())), "k7 removed");
    assert_eq!(fs::read_to_string(&command).must("the user's own"), "mine");

    bed.install();
    fs::remove_dir_all(bed.at(".local/bin")).must("no folder either");
    connects(true);
    assert!(!command.exists(), "a test installation");
    fs::remove_dir_all(bed.at(&format!("{SHARE}/bin"))).must("no command of it");
    connects(false);
    assert_eq!(
        fs::read_link(&command).must("a link"),
        bed.at(&format!("{SHARE}/bin/zookeepr"))
    );
    assert!(command.exists(), "it leads to the program");
    assert_eq!(answer(&bed.run(&bed.removal())), "k7 removed");
    assert!(command.symlink_metadata().is_err());
}

fn sha256(bytes: &[u8]) -> String {
    let mut sum = Command::new("sha256sum")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .must("sha256sum");
    let sent = sum.stdin.take().must("its input").write_all(bytes);
    sent.must("the bytes");
    let output = sum.wait_with_output().must("the sum");
    String::from_utf8_lossy(&output.stdout)[..64].to_owned()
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
