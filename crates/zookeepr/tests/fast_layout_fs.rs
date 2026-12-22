//! Instance layout on the real filesystem under a temp root (M1.D1): run-dir creation and owner/mode checks,
//! the socket length failure, runtime-dir symlinks, and the process-env shell (via a re-executed child).
//! AC-ENV-07, AC-ENV-08, AC-WSL-06 (integration parts). Part of the mutation suite.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

use zookeepr::layout::{RealFacts, prepare_run_dir, process_env, resolve_current};
use zookeepr_proto::layout::{Env, Facts, Inputs, Layout, LayoutError, Platform, SocketSource, Untrusted, resolve};

struct TempRoot(PathBuf);

impl TempRoot {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "zkl-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp root");
        Self(dir)
    }

    fn path(&self, rel: &str) -> String {
        format!("{}/{rel}", self.0.display())
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn real(env: &Env, cwd: &str) -> Result<Layout, LayoutError> {
    resolve(&Inputs {
        platform: Platform::Linux,
        env,
        cwd,
        facts: &RealFacts::default(),
    })
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).expect("stat").permissions().mode() & 0o7777
}

fn mkdir(path: &str, mode: u32) {
    fs::create_dir_all(path).expect("mkdir");
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("chmod");
}

fn my_uid(t: &TempRoot) -> u32 {
    fs::metadata(&t.0).expect("stat").uid()
}

#[test]
fn state_run_dir_owner_checked() {
    // AC-ENV-07: platform-default fallback with a fake HOME and XDG_STATE_HOME under the temp root.
    let t = TempRoot::new();
    let env = Env::new()
        .with("HOME", &t.path("home"))
        .with("XDG_STATE_HOME", &t.path("xs"));
    let layout = real(&env, &t.path("")).expect("resolve");
    let run_dir = PathBuf::from(t.path("xs/zookeepr/run"));
    assert_eq!(layout.socket, run_dir.join("core.sock"));
    assert_eq!(layout.socket_source, SocketSource::StateRun);
    assert!(!run_dir.exists(), "resolution creates nothing");
    assert!(!Path::new(&t.path("home")).exists(), "the fake HOME is never written");

    prepare_run_dir(&layout).expect("prepare");
    assert_eq!(mode(&run_dir), 0o700);
    assert_eq!(fs::metadata(&run_dir).expect("stat").uid(), my_uid(&t));
    prepare_run_dir(&layout).expect("idempotent");

    // A loosened dir: resolution and preparation fail loudly, naming it, and never chmod it back.
    fs::set_permissions(&run_dir, fs::Permissions::from_mode(0o755)).expect("chmod");
    let expected = LayoutError::UntrustedRunDir {
        path: run_dir.display().to_string(),
        reason: Untrusted::Mode(0o40_755),
    };
    assert_eq!(real(&env, "/").expect_err("0755"), expected);
    assert_eq!(prepare_run_dir(&layout).expect_err("0755"), expected);
    assert!(expected.to_string().contains(&run_dir.display().to_string()));
    assert_eq!(mode(&run_dir), 0o755);

    // A file where the dir should be.
    fs::remove_dir(&run_dir).expect("rmdir");
    fs::write(&run_dir, b"").expect("file");
    assert!(matches!(
        prepare_run_dir(&layout),
        Err(LayoutError::UntrustedRunDir {
            reason: Untrusted::NotDir,
            ..
        })
    ));
}

#[test]
fn isolated_run_dir_created_private() {
    // AC-SEC-02: <h>/run is created 0700 under the home; the parents are created as needed.
    let t = TempRoot::new();
    let layout = real(&Env::new().with("ZOOKEEPR_HOME", "h"), &t.path("")).expect("resolve");
    assert_eq!(layout.run, PathBuf::from(t.path("h/run")));
    prepare_run_dir(&layout).expect("prepare");
    assert_eq!(mode(&layout.run), 0o700);

    // An unwritable parent is an Io error naming the path.
    let t2 = TempRoot::new();
    mkdir(&t2.path("ro"), 0o500);
    let layout = real(&Env::new().with("ZOOKEEPR_HOME", &t2.path("ro/h")), "/").expect("resolve");
    let in_ro = real(&Env::new().with("ZOOKEEPR_HOME", &t2.path("ro")), "/").expect("resolve");
    if my_uid(&t2) != 0 {
        let e = prepare_run_dir(&layout).expect_err("read-only grandparent");
        assert!(
            matches!(&e, LayoutError::Io { path, .. } if path.ends_with("ro/h")),
            "{e:?}"
        );
        // The parent exists but is read-only: the mkdir error itself is reported.
        let e = prepare_run_dir(&in_ro).expect_err("read-only parent");
        assert!(
            matches!(&e, LayoutError::Io { path, error } if path.ends_with("ro/run") && error.contains("ermission denied")),
            "{e:?}"
        );
    }
}

#[test]
fn too_long_socket_fails_loudly() {
    // AC-ENV-08 (integration part): a home whose socket exceeds 106 bytes fails resolution and creates nothing.
    let t = TempRoot::new();
    let home = t.path(&"зоо-🦒".repeat(12));
    let e = real(&Env::new().with("ZOOKEEPR_HOME", &home), "/").expect_err("too long");
    let socket = format!("{home}/run/core.sock");
    assert_eq!(
        e,
        LayoutError::SocketTooLong {
            bytes: socket.len(),
            path: socket.clone()
        }
    );
    let text = e.to_string();
    assert!(
        text.contains(&socket) && text.contains(&format!("{} bytes", socket.len())),
        "{text}"
    );
    assert!(!Path::new(&home).exists());
}

#[test]
fn runtime_dir_real_checks() {
    // AC-ENV-04/06 and AC-WSL-06 on the real filesystem: owned 0700 runtime dir (directly or via a symlink) is
    // used; a 0755 one falls back to the state run dir.
    let t = TempRoot::new();
    mkdir(&t.path("rt"), 0o700);
    std::os::unix::fs::symlink(t.path("rt"), t.path("link")).expect("symlink");
    // A short XDG_STATE_HOME keeps the fallback socket within 106 bytes under a long TMPDIR.
    let env = |rt: &str| {
        Env::new()
            .with("HOME", &t.path("home"))
            .with("XDG_STATE_HOME", &t.path("s"))
            .with("XDG_RUNTIME_DIR", rt)
    };

    let l = real(&env(&t.path("rt")), "/").expect("rt");
    assert_eq!(
        (l.socket_source, l.socket),
        (SocketSource::Runtime, PathBuf::from(t.path("rt/zookeepr/core.sock")))
    );
    let l = real(&env(&t.path("link")), "/").expect("link");
    assert_eq!(
        (l.socket_source, &l.socket),
        (SocketSource::Runtime, &PathBuf::from(t.path("link/zookeepr/core.sock")))
    );
    prepare_run_dir(&l).expect("prepare");
    assert_eq!(mode(Path::new(&t.path("rt/zookeepr"))), 0o700);

    fs::set_permissions(t.path("rt"), fs::Permissions::from_mode(0o755)).expect("chmod");
    assert_eq!(
        real(&env(&t.path("rt")), "/").expect("fallback").socket_source,
        SocketSource::StateRun
    );
    assert_eq!(
        real(&env(&t.path("missing")), "/").expect("missing").socket_source,
        SocketSource::StateRun
    );
}

#[test]
fn real_facts() {
    let t = TempRoot::new();
    let facts = RealFacts::new();
    let me = my_uid(&t);
    assert_eq!(facts.uid(), me);
    let st = facts.stat(&t.path("")).expect("stat");
    assert!(st.is_dir);
    assert_eq!(st.uid, me);
    fs::write(t.path("f"), b"").expect("file");
    assert!(!facts.stat(&t.path("f")).expect("stat file").is_dir);
    assert_eq!(facts.stat(&t.path("nope")), None);
    assert_eq!(facts.canonicalize(&t.path("nope")), None);
    assert!(
        !facts.on_drvfs(&t.path("nope/deeper/core.sock")),
        "a temp dir is not drvfs"
    );

    // Every 9p mount this host has (WSL's /mnt/c, if any) is detected through a not-yet-existing child path.
    let mounts = fs::read_to_string("/proc/self/mounts").unwrap_or_default();
    for line in mounts.lines() {
        let mut fields = line.split(' ');
        let (Some(_), Some(dir), Some(kind)) = (fields.next(), fields.next(), fields.next()) else {
            continue;
        };
        if kind == "9p" && !dir.contains('\\') && fs::metadata(dir).is_ok() {
            assert!(facts.on_drvfs(&format!("{dir}/zk-missing/core.sock")), "{dir}");
        }
    }
}

/// Child half of the process-env tests: runs only when re-executed with `ZKL_CHILD` set.
#[test]
fn child_probe() {
    // not-a-skip: this is the re-executed child's half
    let Ok(mode) = std::env::var("ZKL_CHILD") else { return };
    match mode.as_str() {
        "resolve" => {
            let l = resolve_current().expect("resolve_current");
            println!("ZKL platform={:?}", l.platform);
            println!(
                "ZKL home={}",
                l.home
                    .as_deref()
                    .map(Path::display)
                    .map(|d| d.to_string())
                    .unwrap_or_default()
            );
            println!("ZKL socket={}", l.socket.display());
        }
        "env" => match process_env() {
            Ok(env) => println!("ZKL env-home={:?}", env.get("HOME")),
            Err(e) => println!("ZKL env-error={e}"),
        },
        _ => {}
    }
}

fn child(mode: &str, cwd: &Path, vars: &[(&str, &std::ffi::OsStr)]) -> String {
    let mut cmd = Command::new(std::env::current_exe().expect("exe"));
    cmd.args(["--exact", "child_probe", "--nocapture", "--test-threads=1"])
        .env_clear()
        .env("ZKL_CHILD", mode)
        .current_dir(cwd);
    for (k, v) in vars {
        cmd.env(k, v);
    }
    let out = cmd.output().expect("child");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    // libtest prints `test child_probe ... ` without a newline, so a marker may start mid-line.
    let stdout = String::from_utf8_lossy(&out.stdout);
    stdout
        .lines()
        .filter_map(|l| l.find("ZKL ").map(|i| &l[i + 4..]))
        .collect::<Vec<_>>()
        .join("\n")
}

/// AC-ENV-23: a core started without a usable `$XDG_RUNTIME_DIR` listens under the state dir. While it, or a PTY
/// holder of it, runs there, a process that has the variable finds it there; later the variable counts again.
#[test]
fn a_running_instance_keeps_its_run_dir() {
    use std::os::unix::net::UnixListener;
    let t = TempRoot::new();
    let (state, last, runtime) = (t.path("zookeepr"), t.path("zookeepr/run"), t.path("rt"));
    mkdir(&state, 0o755);
    mkdir(&last, 0o700);
    mkdir(&runtime, 0o700);
    fs::write(
        format!("{state}/core.json"),
        format!(r#"{{"version":1,"run_dir":"{last}"}}"#),
    )
    .expect("core.json");
    let socket = |extra: &[(&str, &str)]| {
        let (home, root) = (t.path("home"), t.path(""));
        let mut vars = vec![
            ("HOME", home.as_str()),
            ("XDG_STATE_HOME", &root),
            ("XDG_RUNTIME_DIR", &runtime),
        ];
        vars.extend(extra);
        let vars: Vec<_> = vars.iter().map(|(k, v)| (*k, std::ffi::OsStr::new(v))).collect();
        let out = child("resolve", &t.0, &vars);
        out.rsplit_once("socket=").expect("a socket").1.to_owned()
    };
    let (there, here) = (format!("{last}/core.sock"), format!("{runtime}/zookeepr/core.sock"));

    assert_eq!(socket(&[]), here, "nothing runs there");
    let core = UnixListener::bind(&there).expect("bind");
    assert_eq!(socket(&[]), there, "the core runs there");
    let named = t.path("named/core.sock");
    assert_eq!(socket(&[("ZOOKEEPR_SOCKET", &named)]), named, "a named socket is exact");
    fs::set_permissions(&last, fs::Permissions::from_mode(0o755)).expect("chmod");
    assert_eq!(socket(&[]), here, "a dir others may enter is not trusted");
    fs::set_permissions(&last, fs::Permissions::from_mode(0o700)).expect("chmod");
    drop(core);
    assert_eq!(socket(&[]), here, "the core is gone");

    fs::write(format!("{last}/h-abc123.json"), r#"{"token":"t"}"#).expect("record");
    let holder = UnixListener::bind(format!("{last}/h-abc123")).expect("bind");
    assert_eq!(socket(&[]), there, "a holder runs there");
    drop(holder);
    assert_eq!(socket(&[]), here, "the holder is gone");
}

#[test]
fn process_shell_reads_env_cwd_and_platform() {
    let t = TempRoot::new();
    let os = |s: &str| std::ffi::OsString::from(s);
    let home = os(&t.path("home"));
    let out = child(
        "resolve",
        &t.0,
        &[
            ("ZOOKEEPR_HOME", &os("h")),
            ("HOME", &home),
            ("WSL_DISTRO_NAME", &os("Ubuntu")),
        ],
    );
    let root = t.0.canonicalize().expect("canonical").display().to_string();
    let expected = format!("platform=Wsl\nhome={root}/h\nsocket={root}/h/run/core.sock");
    assert_eq!(out, expected);
    let out = child("resolve", &t.0, &[("ZOOKEEPR_HOME", &os("h")), ("HOME", &home)]);
    assert!(out.starts_with("platform=Linux\n"), "{out}");

    let out = child("env", &t.0, &[("HOME", &home), ("UNRELATED", &os("x"))]);
    assert_eq!(out, format!("env-home=Some({:?})", t.path("home")));
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::ffi::OsStrExt;
        let bad = std::ffi::OsStr::from_bytes(b"/home/\xff");
        let out = child("env", &t.0, &[("HOME", bad)]);
        assert_eq!(out, "env-error=$HOME is not valid Unicode");
    }
}
