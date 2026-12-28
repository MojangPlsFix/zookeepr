//! The WSL deploy (M1.W2, D54; AC-WSL-01 – 05, 26 – 29, 31): the embedded script driven through `wsl_deploy`, the
//! same code the app's connect runs, with the S5 cases of `docs/spikes/d-wsl.md` (fresh home, second start,
//! missing and wrong link, corrupt and truncated binary, truncated and killed pipe, isolated root) plus wrong hash,
//! concurrent deploys and a read-only home.
//!
//! Windows: through the real `wsl.exe` pipe into the throwaway distro named by `ZOOKEEPR_TEST_WSL_DISTRO` (never
//! the user's own distro), each case as a brand-new user, so its home is fresh and empty; without the variable the
//! cases are skipped. Linux: the same cases with the script under `/bin/sh` in a temp `HOME`.
//!
//! The bundle is a synthetic 3 MiB executable (a shell script followed by pseudo-random bytes) that prints
//! `zookeepr test-bundle <args>`.

use std::ffi::OsString;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use zookeepr_app::vm::deploy::{self, Bundle, Mode, Status};
use zookeepr_app::wsl_deploy::{self, CALL_TIMEOUT, Deploy, Finished};

const ROOT: &str = deploy::DEFAULT_ROOT;
const BUNDLE_HEAD: &[u8] = b"#!/bin/sh\necho \"zookeepr test-bundle $*\"\nexit 0\n";
const BUNDLE_LEN: usize = 3 << 20;
const PATIENCE: Duration = Duration::from_secs(20);

fn unique(name: &str) -> String {
    static N: AtomicU32 = AtomicU32::new(0);
    format!("{name}{}x{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed))
}

/// `'…'` for `/bin/sh`.
fn q(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// The synthetic bundle's bytes.
fn bundle_bytes() -> Vec<u8> {
    let mut bytes = BUNDLE_HEAD.to_vec();
    let mut x = 0x2545_f491_4f6c_dd1d_u64;
    while bytes.len() < BUNDLE_LEN {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        bytes.extend_from_slice(&x.to_le_bytes());
    }
    bytes.truncate(BUNDLE_LEN);
    bytes
}

/// Where the deploy runs: a fresh distro user (Windows) or a temp `HOME` (Linux). Removed on drop.
struct Target {
    program: PathBuf,
    prefix: Vec<OsString>,
    /// Windows-side scratch dir (bundle files).
    scratch: PathBuf,
    #[cfg(windows)]
    user: (String, String),
}

impl Target {
    /// `None` on Windows without `ZOOKEEPR_TEST_WSL_DISTRO`.
    fn new(case: &str) -> Option<Target> {
        let scratch = std::env::temp_dir().join(unique(&format!("zk-w2-{case}-")));
        std::fs::create_dir_all(&scratch).expect("scratch dir");
        #[cfg(windows)]
        {
            let Some(distro) = std::env::var("ZOOKEEPR_TEST_WSL_DISTRO").ok().filter(|d| !d.is_empty()) else {
                let _ = std::fs::remove_dir_all(&scratch);
                return None;
            };
            let user = unique("zkw");
            as_root(
                &distro,
                &format!("flock /tmp/zk-w2-users.lock useradd -m -s /bin/sh {user}"),
            );
            let prefix = ["-d", &distro, "-u", &user, "--exec"].map(OsString::from).to_vec();
            Some(Target {
                program: wsl_deploy::wsl_exe(),
                prefix,
                scratch,
                user: (distro, user),
            })
        }
        #[cfg(not(windows))]
        {
            let home = scratch.join("home");
            std::fs::create_dir(&home).expect("temp HOME");
            let prefix = vec![
                OsString::from(format!("HOME={}", home.display())),
                "SHELL=/bin/sh".into(),
            ];
            Some(Target {
                program: PathBuf::from("env"),
                prefix,
                scratch,
            })
        }
    }

    /// A [`Deploy`] of `bundle` under `root` (relative to the target's `$HOME`).
    fn deploy(&self, root: &str, bundle: &Path) -> Deploy {
        Deploy {
            label: "test".to_owned(),
            program: self.program.clone(),
            prefix: self.prefix.clone(),
            bundle: bundle.to_owned(),
            root: root.to_owned(),
            isolated: root != ROOT,
        }
    }

    /// Writes `bytes` as a bundle file on the Windows (host) side.
    fn bundle(&self, bytes: &[u8]) -> PathBuf {
        let path = self.scratch.join(unique("zookeepr-"));
        std::fs::write(&path, bytes).expect("write the bundle");
        path
    }

    /// `script` under `/bin/sh` inside the target, in `$HOME`: (success, stdout + stderr).
    fn try_sh(&self, script: &str) -> (bool, String) {
        let out = Command::new(&self.program)
            .args(&self.prefix)
            .args(["/bin/sh", "-c", &format!("cd \"$HOME\" && {{ {script}\n}}")])
            .output()
            .expect("run sh in the target");
        let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&out.stderr));
        (out.status.success(), text.replace("\r\n", "\n"))
    }

    #[track_caller]
    fn sh(&self, script: &str) -> String {
        let (ok, out) = self.try_sh(script);
        assert!(ok, "{script}\n{out}");
        out.trim_end().to_owned()
    }

    fn home(&self) -> String {
        self.sh("printf %s \"$HOME\"")
    }
}

impl Drop for Target {
    fn drop(&mut self) {
        #[cfg(windows)]
        as_root(
            &self.user.0,
            &format!(
                "flock /tmp/zk-w2-users.lock userdel -r {} 2>/dev/null; true",
                self.user.1
            ),
        );
        #[cfg(not(windows))]
        {
            // A read-only case leaves locked dirs.
            let _ = Command::new("chmod").arg("-R").arg("u+rwx").arg(&self.scratch).status();
        }
        let _ = std::fs::remove_dir_all(&self.scratch);
    }
}

#[cfg(windows)]
fn as_root(distro: &str, script: &str) {
    let out = Command::new(wsl_deploy::wsl_exe())
        .args(["-d", distro, "-u", "root", "--exec", "/bin/sh", "-c", script])
        .output()
        .expect("wsl.exe as root");
    assert!(
        out.status.success(),
        "{script}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

macro_rules! target {
    ($case:expr) => {
        match Target::new($case) {
            Some(t) => t,
            None => return zookeepr_testkit::skip_without("wsl", "ZOOKEEPR_TEST_WSL_DISTRO names no throwaway distro"),
        }
    };
}

/// One script call with `input` on stdin.
fn call(d: &Deploy, mode: Mode, b: &Bundle, input: Option<Vec<u8>>) -> Finished {
    wsl_deploy::run(d.command(mode, b), input.map(Cursor::new), CALL_TIMEOUT).expect("the script runs")
}

/// `check` alone: its status and absolute root.
#[track_caller]
fn check(d: &Deploy, b: &Bundle) -> (Status, String) {
    let done = call(d, Mode::Check, b, None);
    assert!(done.success, "check: {done:?}");
    let reply = deploy::parse_reply(&done.stdout).unwrap_or_else(|| panic!("check: {done:?}"));
    (reply.status, reply.root)
}

/// The deployed binary: mode, SHA-256 and the link's target, as `<mode> <sha> <link>`.
fn published(t: &Target, root: &str, key: &str) -> String {
    let bin = deploy::binary(root, key);
    t.sh(&format!(
        "stat -c %a {b}; sha256sum < {b} | cut -d' ' -f1; readlink {l}",
        b = q(&bin),
        l = q(&format!("{root}/bin/zookeepr"))
    ))
    .replace('\n', " ")
}

/// Nothing was published: no binary, no `.z.*` temp, no link.
#[track_caller]
fn assert_nothing_published(t: &Target, root: &str, key: &str) {
    let dir = format!("{root}/core/{key}");
    assert_eq!(
        t.sh(&format!(
            "ls -A {d} 2>/dev/null | grep -c . || true; test -e {b} && echo binary; test -L {l} && echo link; true",
            d = q(&dir),
            b = q(&deploy::binary(root, key)),
            l = q(&format!("{root}/bin/zookeepr"))
        )),
        "0",
        "the versioned dir is empty and nothing is linked"
    );
}

/// Waits until `script` prints `want` (a killed `wsl.exe`'s Linux side finishes on its own).
fn eventually(t: &Target, script: &str, want: &str) {
    let start = Instant::now();
    loop {
        let got = t.sh(script);
        if got == want {
            return;
        }
        assert!(start.elapsed() < PATIENCE, "{script}: {got:?}, want {want:?}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// S5 case 1, AC-WSL-01, AC-WSL-27: a fresh, empty home gets the versioned dir, `bin/` and the link, verified; the
/// linked binary runs; nothing lands anywhere else under `$HOME`.
#[test]
fn fresh_empty_home() {
    let t = target!("fresh");
    let file = t.bundle(&bundle_bytes());
    let d = t.deploy(ROOT, &file);
    let b = wsl_deploy::bundle(&file).expect("hash the bundle");
    assert_eq!(
        t.sh("ls -A | grep -c '^\\.local$' || true"),
        "0",
        "the home has no ~/.local"
    );
    let home = t.home();
    let root = format!("{home}/{ROOT}");
    assert_eq!(check(&d, &b), (Status::Missing, root.clone()));

    let out = d.ensure().expect("deploy");
    assert_eq!(
        (out.root.as_str(), out.key.as_str(), out.deployed),
        (root.as_str(), b.key.as_str(), true)
    );
    let bin = deploy::binary(&root, &b.key);
    assert_eq!(published(&t, &root, &b.key), format!("755 {} {bin}", b.sha256));
    assert_eq!(
        t.sh(&format!("{} --version", q(&format!("{root}/bin/zookeepr")))),
        "zookeepr test-bundle --version"
    );
    // The bridge's argv starts the deployed binary.
    let bridge = Command::new(&t.program)
        .args(d.bridge_args(&out).iter().take(t.prefix.len() + 1))
        .arg("--version")
        .output()
        .expect("run the bridge binary");
    assert_eq!(
        String::from_utf8_lossy(&bridge.stdout).trim_end(),
        "zookeepr test-bundle --version"
    );
    assert_eq!(check(&d, &b), (Status::Ok, root));
    // Only the deploy root was created under $HOME: never a cache dir or anything else.
    assert_eq!(
        t.sh("find . -mindepth 1 -path ./.local/share/zookeepr -prune -o -print | grep -v '^\\./\\.\\(bash\\|profile\\)' | sort"),
        "./.local\n./.local/share"
    );
    #[cfg(windows)]
    assert_eq!(
        t.sh("find /tmp /var/tmp -user \"$(id -u)\" 2>/dev/null | wc -l"),
        "0",
        "nothing under /tmp"
    );
}

/// S5 case 2, AC-WSL-26: a second start runs only `check`, which prints `ok`; nothing is piped.
#[test]
fn second_start_no_redeploy() {
    let t = target!("second");
    let file = t.bundle(&bundle_bytes());
    let d = t.deploy(ROOT, &file);
    assert!(d.ensure().expect("first start").deployed);
    let before = t.sh(&format!("stat -c %Y.%i {}/core/*/zookeepr", q(ROOT)));
    let again = d.ensure().expect("second start");
    assert!(!again.deployed, "no deploy call on the second start");
    assert_eq!(
        t.sh(&format!("stat -c %Y.%i {}/core/*/zookeepr", q(ROOT))),
        before,
        "the binary is untouched"
    );
}

/// S5 cases 3 and 4, AC-WSL-05: with a valid binary, a missing link, a missing `bin/` and a link to another
/// version are all reconciled by `check` alone.
#[test]
fn link_reconciled_without_redeploy() {
    let t = target!("link");
    let file = t.bundle(&bundle_bytes());
    let d = t.deploy(ROOT, &file);
    let first = d.ensure().expect("deploy");
    let bin = deploy::binary(&first.root, &first.key);
    let link = q(&format!("{}/bin/zookeepr", first.root));
    for (case, break_it) in [
        ("missing link", format!("rm {link}")),
        ("missing bin/", format!("rm -r {}", q(&format!("{}/bin", first.root)))),
        (
            "older version",
            format!(
                "ln -sfn {} {link}",
                q(&format!("{}/core/0.0.9-0badc0de/zookeepr", first.root))
            ),
        ),
        ("elsewhere", format!("ln -sfn /bin/true {link}")),
    ] {
        t.sh(&break_it);
        let again = d.ensure().unwrap_or_else(|e| panic!("{case}: {e}"));
        assert!(!again.deployed, "{case}: no binary bytes piped");
        assert_eq!(t.sh(&format!("readlink {link}")), bin, "{case}");
    }
}

/// A zookeepr that was installed in the distro itself keeps its command.
#[test]
fn a_command_that_is_no_link_of_ours_stays() {
    let t = target!("own");
    let file = t.bundle(&bundle_bytes());
    let d = t.deploy(ROOT, &file);
    let first = d.ensure().expect("deploy");
    let command = q(&format!("{}/bin/zookeepr", first.root));
    let manifest = q(&format!("{}/.install-manifest", first.root));
    t.sh(&format!("rm {command}; echo mine > {command}"));
    d.ensure().expect("a file stays");
    assert_eq!(t.sh(&format!("cat {command}")), "mine");
    t.sh(&format!("touch {manifest}; ln -sfn /bin/true {command}"));
    d.ensure().expect("beside a manifest");
    assert_eq!(t.sh(&format!("readlink {command}")), "/bin/true");
}

/// AC-WSL-61: the command of every terminal is linked where the user's programs are looked for, only where nothing has the
/// name, and never by an isolated instance or beside a zookeepr of the distro's own.
#[test]
fn every_terminal_finds_the_command() {
    let t = target!("command");
    let file = t.bundle(&bundle_bytes());
    let d = t.deploy(ROOT, &file);
    let first = d.ensure().expect("deploy");
    assert!(!t.try_sh("test -e .local/bin").0, "nobody looks there");
    let ours = format!("{}/bin/zookeepr", first.root);
    let command = ".local/bin/zookeepr";
    let again = || assert!(!d.ensure().expect("connect again").deployed);
    let leads = || t.sh(&format!("readlink {command} || true"));

    // The folder came since: no new version is needed.
    t.sh("mkdir .local/bin");
    again();
    assert_eq!(leads(), ours);
    assert_eq!(t.sh(&format!("{command} --version")), "zookeepr test-bundle --version");
    again();
    assert_eq!(leads(), ours, "made once");

    for (what, put, is) in [
        ("a file", "echo mine >", "cat"),
        ("a link to elsewhere", "ln -s /bin/true", "readlink"),
        ("a link to nowhere", "ln -s /nowhere", "readlink"),
        ("a link into the versions", "ln -s ../share/zookeepr/core/x", "readlink"),
        ("a folder", "mkdir", "ls -d"),
    ] {
        t.sh(&format!("rm -rf {command}; {put} {command}"));
        let before = t.sh(&format!("{is} {command}"));
        again();
        assert_eq!(t.sh(&format!("{is} {command}")), before, "{what} stays");
    }

    t.sh(&format!("rm -rf {command}; touch {}/.install-manifest", q(&first.root)));
    again();
    assert_eq!(leads(), "", "beside an installation");
    let isolated = t.deploy(".zookeepr-home/1ff21a4b", &file);
    assert!(isolated.ensure().expect("an isolated instance").deployed);
    assert_eq!(leads(), "", "an isolated instance");

    // It cannot be made: the distro is connected all the same.
    t.sh(&format!(
        "rm {}/.install-manifest; chmod 500 .local/bin",
        q(&first.root)
    ));
    again();
    t.sh("chmod 700 .local/bin");
}

/// AC-WSL-61: without the folder the login shell tells whether it would look there; one that hangs or prints is no harm.
#[test]
fn a_login_shell_that_looks_there_gets_the_command() {
    let t = target!("login");
    let file = t.bundle(&bundle_bytes());
    let d = t.deploy(ROOT, &file);
    t.sh("echo 'echo hello; cat; PATH=$HOME/.local/bin:$PATH' >.profile; rm -f .bash_profile");
    let first = d.ensure().expect("deploy");
    assert!(first.deployed);
    assert_eq!(
        t.sh("readlink .local/bin/zookeepr"),
        format!("{}/bin/zookeepr", first.root)
    );
}

/// S5 cases 5 and 6, AC-WSL-04: an existing binary that is empty, random, truncated or has one flipped byte (same
/// size, still executable) is `corrupt` and gets redeployed.
#[test]
fn corrupt_existing_binary_replaced() {
    let t = target!("corrupt");
    let file = t.bundle(&bundle_bytes());
    let d = t.deploy(ROOT, &file);
    let b = wsl_deploy::bundle(&file).expect("hash");
    let first = d.ensure().expect("deploy");
    let bin = q(&deploy::binary(&first.root, &first.key));
    for (case, corrupt) in [
        ("0 bytes", format!(": > {bin}")),
        ("4 KiB random", format!("head -c 4096 /dev/urandom > {bin}")),
        ("truncated", format!("truncate -s 1000000 {bin}")),
        (
            "one flipped byte",
            format!("printf '\\377' | dd of={bin} bs=1 seek=4096 conv=notrunc status=none"),
        ),
    ] {
        t.sh(&format!("{corrupt}; chmod 755 {bin}"));
        assert_eq!(check(&d, &b).0, Status::Corrupt, "{case}");
        let again = d.ensure().unwrap_or_else(|e| panic!("{case}: {e}"));
        assert!(again.deployed, "{case}: redeployed");
        assert_eq!(
            published(&t, &first.root, &first.key),
            format!("755 {} {}", b.sha256, deploy::binary(&first.root, &first.key)),
            "{case}"
        );
        assert_eq!(check(&d, &b).0, Status::Ok, "{case}");
    }
}

/// S5 case 7, AC-WSL-02: 0, N/2 and N−1 bytes then EOF fail and publish nothing, leaving no temp file; a stale
/// `.z.*` temp (a SIGKILLed deploy) older than 10 minutes is swept, a fresh one (a concurrent deploy's) is not; the
/// next full deploy succeeds.
#[test]
fn truncated_pipe_publishes_nothing() {
    let t = target!("truncated");
    let bytes = bundle_bytes();
    let file = t.bundle(&bytes);
    let d = t.deploy(ROOT, &file);
    let b = wsl_deploy::bundle(&file).expect("hash");
    let root = format!("{}/{ROOT}", t.home());
    for n in [0, bytes.len() / 2, bytes.len() - 1] {
        let done = call(&d, Mode::Deploy, &b, Some(bytes[..n].to_vec()));
        assert!(!done.success, "{n} bytes: {done:?}");
        assert!(
            done.stderr
                .contains(&format!("short or corrupt: {n} of {} bytes", bytes.len())),
            "{n}: {done:?}"
        );
        assert_nothing_published(&t, &root, &b.key);
    }
    let dir = q(&format!("{root}/core/{}", b.key));
    t.sh(&format!(
        "touch -d '11 minutes ago' {dir}/.z.stale && touch {dir}/.z.fresh"
    ));
    let out = d.ensure().expect("the next run deploys");
    assert!(out.deployed);
    assert_eq!(
        published(&t, &root, &b.key),
        format!("755 {} {}", b.sha256, deploy::binary(&root, &b.key))
    );
    assert_eq!(t.sh(&format!("ls -A {dir} | tr '\\n' ' '")), ".z.fresh zookeepr");
}

/// S5 case 8, AC-WSL-02 (real-pipe leg): the deploying process killed after 2 MiB (`wsl.exe` on Windows, SIGTERM
/// to the shell on Linux) publishes nothing and its trap removes the temp; the next run deploys.
#[test]
fn killed_pipe_publishes_nothing() {
    let t = target!("killed");
    let bytes = bundle_bytes();
    let file = t.bundle(&bytes);
    let d = t.deploy(ROOT, &file);
    let b = wsl_deploy::bundle(&file).expect("hash");
    let root = format!("{}/{ROOT}", t.home());
    let mut child = d.command(Mode::Deploy, &b).spawn().expect("spawn the deploy");
    let mut stdin = child.stdin.take().expect("stdin");
    stdin.write_all(&bytes[..2 << 20]).expect("pipe 2 MiB");
    stdin.flush().expect("flush");
    // The temp exists once the script reads.
    eventually(
        &t,
        &format!(
            "ls -A {} 2>/dev/null | grep -c '^\\.z\\.' || true",
            q(&format!("{root}/core/{}", b.key))
        ),
        "1",
    );
    #[cfg(windows)]
    child.kill().expect("kill wsl.exe");
    #[cfg(not(windows))]
    assert!(
        Command::new("kill")
            .arg(child.id().to_string())
            .status()
            .expect("kill")
            .success()
    );
    drop(stdin);
    let status = child.wait().expect("wait");
    assert!(!status.success());
    eventually(
        &t,
        &format!("ls -A {} | wc -l", q(&format!("{root}/core/{}", b.key))),
        "0",
    );
    assert_nothing_published(&t, &root, &b.key);
    assert!(d.ensure().expect("the next run deploys").deployed);
    assert_eq!(
        published(&t, &root, &b.key),
        format!("755 {} {}", b.sha256, deploy::binary(&root, &b.key))
    );
}

/// AC-WSL-03: N bytes with one byte flipped fail and publish nothing.
#[test]
fn wrong_hash_publishes_nothing() {
    let t = target!("hash");
    let bytes = bundle_bytes();
    let file = t.bundle(&bytes);
    let d = t.deploy(ROOT, &file);
    let b = wsl_deploy::bundle(&file).expect("hash");
    let mut flipped = bytes.clone();
    flipped[4096] ^= 0xff;
    let done = call(&d, Mode::Deploy, &b, Some(flipped));
    assert!(!done.success, "{done:?}");
    assert!(
        done.stderr
            .contains(&format!("short or corrupt: {0} of {0} bytes", bytes.len())),
        "{done:?}"
    );
    assert_nothing_published(&t, &format!("{}/{ROOT}", t.home()), &b.key);
}

/// S5 case 9, AC-WSL-31: isolated Windows homes with the same basename deploy into different
/// `.zookeepr-home/<hash8>` roots; the default root is never touched.
#[test]
fn isolated_instance_roots() {
    let t = target!("isolated");
    let file = t.bundle(&bundle_bytes());
    let home = t.home();
    let (a, b) = (
        deploy::root(Some(r"C:\dev\a\.dev-home")),
        deploy::root(Some(r"C:\dev\b\.dev-home")),
    );
    assert_ne!(a, b);
    for root in [&a, &b] {
        let out = t.deploy(root, &file).ensure().expect("deploy");
        assert_eq!(out.root, format!("{home}/{root}"));
        assert_eq!(
            t.sh(&format!("readlink {}", q(&format!("{root}/bin/zookeepr")))),
            deploy::binary(&out.root, &out.key)
        );
        let args = t.deploy(root, &file).bridge_args(&out);
        assert_eq!(
            args[t.prefix.len() + 1],
            OsString::from(format!("ZOOKEEPR_HOME={home}/{root}")),
            "the bridge runs in the instance root"
        );
    }
    assert_eq!(
        t.sh("ls -A | grep -c '^\\.local$' || true"),
        "0",
        "the default root is untouched"
    );
}

/// AC-WSL-28: two deploys of the same version at once both succeed and converge; no temp or link temp remains.
#[test]
fn concurrent_deploys_converge() {
    let t = target!("concurrent");
    let bytes = bundle_bytes();
    let file = t.bundle(&bytes);
    let d = t.deploy(ROOT, &file);
    let b = wsl_deploy::bundle(&file).expect("hash");
    let root = format!("{}/{ROOT}", t.home());
    let results: Vec<Finished> = std::thread::scope(|s| {
        let runs: Vec<_> = (0..2)
            .map(|_| s.spawn(|| call(&d, Mode::Deploy, &b, Some(bytes.clone()))))
            .collect();
        runs.into_iter().map(|r| r.join().expect("deploy thread")).collect()
    });
    for done in &results {
        assert!(done.success, "{done:?}");
        assert_eq!(
            deploy::parse_reply(&done.stdout).map(|r| r.status),
            Some(Status::Deployed)
        );
    }
    assert_eq!(
        published(&t, &root, &b.key),
        format!("755 {} {}", b.sha256, deploy::binary(&root, &b.key))
    );
    assert_eq!(
        t.sh(&format!(
            "cd {} && ls -A core/* bin | grep -v ':$' | grep . | sort | tr '\\n' ' '",
            q(&root)
        )),
        "zookeepr zookeepr"
    );
}

/// AC-WSL-29 (script part): with `~/.local/share` read-only the deploy fails with the script's reason and creates
/// nothing under the deploy root.
#[test]
fn readonly_home_fails_clean() {
    let t = target!("readonly");
    let file = t.bundle(&bundle_bytes());
    let d = t.deploy(ROOT, &file);
    t.sh("mkdir -p .local/share && chmod 0555 .local/share");
    let err = d.ensure().expect_err("a read-only home cannot deploy");
    assert!(err.starts_with("deploy[test] deploy failed: "), "{err}");
    assert_eq!(t.sh("ls -A .local/share | wc -l"), "0");
    t.sh("chmod 0755 .local/share");
}

/// The bundle hash matches what the script verifies (`sha256sum` inside the target).
#[test]
fn bundle_hash_matches_the_targets_sha256sum() {
    let t = target!("sha");
    let bytes = bundle_bytes();
    let file = t.bundle(&bytes);
    let b = wsl_deploy::bundle(&file).expect("hash");
    assert_eq!(b.len, bytes.len() as u64);
    let mut piped = Command::new(&t.program)
        .args(&t.prefix)
        .args(["/bin/sh", "-c", "sha256sum | cut -d' ' -f1"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("sha256sum");
    let mut stdin = piped.stdin.take().expect("stdin");
    let writer = std::thread::spawn(move || stdin.write_all(&bytes));
    let mut out = String::new();
    piped
        .stdout
        .take()
        .expect("stdout")
        .read_to_string(&mut out)
        .expect("read");
    writer.join().expect("writer").expect("write");
    assert!(piped.wait().expect("wait").success());
    assert_eq!(out.trim_end(), b.sha256);
}
