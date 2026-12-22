//! M1.X3 isolation sentinel (AC-ENV-11, the M1 parts of AC-ENV-13, the daemon part of AC-PERSIST-21; D1, D5, D52,
//! D54): a full daemon + CLI + WSL deploy run under a temp `ZOOKEEPR_HOME` changes nothing outside it and writes
//! nothing under the app's `<state>/envs/`, and two homes with the same basename map to different instances (units,
//! sockets, locks, WSL instance roots). Automates what S5 ran by hand (`docs/spikes/d-wsl.md`).
//!
//! The sentinels are the instance's fake HOME (`.claude`, `.agents`, `.codex`, `.config`, `.local`, read-only),
//! plus `$XDG_RUNTIME_DIR`, `$XDG_CACHE_HOME` and `$TMPDIR` dirs outside `<h>` that every call carries. Their
//! fingerprints cover the entry list, kinds, modes, sizes, mtimes and content hashes (`find -printf '%p %y %m %s
//! %T@'` plus content, as S5 did). The deploy leg pipes the bundled core with the app's embedded script
//! (`crates/zookeepr-app/assets/wsl-deploy.sh`) into the fake HOME's isolated WSL instance root, then runs the
//! deployed binary there as the WSL side would: its daemon, CLI and state stay under that root.
//!
//! Fingerprints prove only that nothing was written; that nothing under the sentinels was even read, stat'ed or
//! listed is proved by the strace audit ([`FsAudit`]) around every `zookeepr` process of the run (the CLI calls,
//! the bridge, and the daemons they start). `strace` is required; without it the test fails.
#![cfg(target_os = "linux")]

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Value, json};
use zookeepr_proto::layout::{ENVS_DIR, hash8, normalize_windows_path, wsl_instance_root};
use zookeepr_testkit::fs_audit::Allow;
use zookeepr_testkit::{Cli, FsAudit, Instance, PATIENCE, TestApp, TestHome, fnv64, wait_for};

/// The app's deploy script, as `wsl_deploy` passes it to `/bin/sh -c`.
const DEPLOY_SCRIPT: &str = include_str!("../../zookeepr-app/assets/wsl-deploy.sh");

/// Set only on the calling CLI: it must never reach the daemon.
const CALLER_ONLY: &str = "ZOOKEEPR_TEST_CALLER_ONLY";

/// One line per entry under `dir`: relative path, kind, mode, size, mtime (ns) and, for files, a content hash.
fn fingerprint(dir: &Path) -> Vec<String> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
        let Ok(entries) = fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            let kind = if meta.is_dir() {
                'd'
            } else if meta.is_symlink() {
                'l'
            } else {
                'f'
            };
            let content = if meta.is_file() {
                fnv64(&fs::read(&path).unwrap_or_default())
            } else {
                0
            };
            out.push(format!(
                "{} {kind} {:o} {} {}.{:09} {content:016x}",
                path.strip_prefix(root).unwrap_or(&path).display(),
                meta.mode() & 0o7777,
                meta.len(),
                meta.mtime(),
                meta.mtime_nsec()
            ));
            if meta.is_dir() {
                walk(root, &path, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

/// The names directly in `dir`.
fn names(dir: &Path) -> BTreeSet<String> {
    fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

/// A read-only sentinel dir with one file, outside `<h>`'s product dirs.
fn sentinel_dir(path: &Path) -> PathBuf {
    fs::create_dir_all(path).expect("sentinel dir");
    fs::write(path.join("SENTINEL"), "zookeepr isolation sentinel\n").expect("sentinel file");
    fs::set_permissions(path, fs::Permissions::from_mode(0o500)).expect("chmod sentinel dir");
    path.to_owned()
}

/// FNV-1a 32 of `bytes` (the versioned dir's `<hash8>`).
fn fnv32(bytes: &[u8]) -> String {
    let mut h: u32 = 0x811c_9dc5;
    for &b in bytes {
        h ^= u32::from(b);
        h = h.wrapping_mul(0x0100_0193);
    }
    format!("{h:08x}")
}

/// A CLI call that carries the sentinel XDG/TMPDIR dirs and the caller-only variable.
fn cli(home: &TestHome, extra: &[(String, String)]) -> Cli {
    let mut cli = Cli::new(home).env(CALLER_ONLY, "1");
    for (k, v) in extra {
        cli = cli.env(k, v.clone());
    }
    cli
}

/// The daemon's environment variable names (`/proc/<pid>/environ`).
fn daemon_env(pid: u64) -> BTreeSet<String> {
    let raw = fs::read(format!("/proc/{pid}/environ")).expect("daemon environ");
    raw.split(|&b| b == 0)
        .filter_map(|kv| kv.split(|&b| b == b'=').next())
        .filter(|k| !k.is_empty())
        .map(|k| String::from_utf8_lossy(k).into_owned())
        .collect()
}

/// `zookeepr` (some binary) with a cleared environment: (exit code, the `result` or `error`).
fn run(bin: &Path, env: &[(String, String)], args: &[&str]) -> (i32, Value) {
    let out = Command::new(bin)
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k, v)))
        .args(args)
        .stdin(Stdio::null())
        .output()
        .expect("run zookeepr");
    let v: Value = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("{args:?}: {e}: {}", String::from_utf8_lossy(&out.stderr)));
    (out.status.code().unwrap_or(-1), v)
}

/// AC-ENV-11: daemon autostart, `project add --folder`, wire `terminal.new/send/read/close`, `core restart`, `core
/// stop` and a WSL-style deploy + run under the deploy's instance root change no sentinel, create nothing in the
/// fake HOME but the WSL instance root, and every command exits 0. The caller-only variable never reaches a daemon.
#[test]
fn sentinel_home_untouched_by_daemon_cli_and_deploy() {
    let inst = Instance::builder().build();
    let fake_home = inst.path("home");
    let outside = inst.path("outside");
    let outside_root = outside.clone();
    let xdg = [
        ("XDG_RUNTIME_DIR", sentinel_dir(&outside.join("run-user"))),
        ("XDG_CACHE_HOME", sentinel_dir(&outside.join("cache"))),
        ("TMPDIR", sentinel_dir(&outside.join("tmp"))),
        ("XDG_CONFIG_HOME", fake_home.join(".config")),
        ("XDG_STATE_HOME", fake_home.join(".local/state")),
        ("XDG_DATA_HOME", fake_home.join(".local/share")),
    ];
    let extra: Vec<(String, String)> = xdg
        .iter()
        .map(|(k, v)| ((*k).to_owned(), v.display().to_string()))
        .collect();
    // The distro's own default instance, as a real install leaves it: the fingerprint below holds it unchanged.
    let default_state = fake_home.join(".local/share/zookeepr/state");
    let sealed = default_state
        .ancestors()
        .find(|dir| dir.is_dir())
        .expect("the fake HOME");
    let mode = fs::metadata(sealed).expect("stat").permissions();
    fs::set_permissions(sealed, fs::Permissions::from_mode(0o700)).expect("unseal");
    fs::create_dir_all(&default_state).expect("default state");
    fs::write(default_state.join("workspace.json"), "{}").expect("default workspace");
    fs::set_permissions(sealed, mode).expect("seal");
    let audit = FsAudit::install(&inst);
    let home_names = names(&fake_home);
    let before: Vec<(PathBuf, Vec<String>)> = [fake_home.clone(), outside]
        .into_iter()
        .map(|d| (d.clone(), fingerprint(&d)))
        .collect();

    let wsl_root_rel = format!(
        ".zookeepr-home/{}",
        hash8(&normalize_windows_path(r"C:\dev\zk\.dev-home"))
    );
    // Snapshots as the app leaves them, in both instances of the run.
    let envs = [inst.state(), &fake_home.join(&wsl_root_rel).join("state")].map(|state| state.join(ENVS_DIR));
    for (dir, env) in envs.iter().zip(["native", "wsl:Ubuntu"]) {
        fs::create_dir_all(dir).expect("envs dir");
        let snapshot = json!({"version": 1, "env": env, "projects": [], "agents": []});
        fs::write(dir.join("native.json"), snapshot.to_string()).expect("snapshot");
    }
    // Daemon + CLI + wire under <h>.
    let folder = inst.path("src");
    let added = cli(&inst, &extra)
        .args(["project", "add", "--folder", folder.to_str().expect("UTF-8")])
        .run();
    added.assert_ok();
    let daemon = inst.daemon();
    assert!(
        !daemon_env(u64::from(daemon.pid)).contains(CALLER_ONLY),
        "a caller-only variable reached the daemon"
    );
    let mut app = TestApp::connect(&inst);
    let id = app.terminal(&["sh", "-c", "read line; echo \"got:$line\"; exec cat"], Some(&folder));
    // Input over the wire (an attach stream's DATA; the `terminal.send` verb arrives with M3.C1).
    let stream = app.attach(&id, 80, 24, true);
    app.input(stream, b"sentinel\r");
    wait_for("the echo", PATIENCE, || {
        let read = app.read(&id, 20);
        read.to_string().contains("got:sentinel").then_some(())
    });
    app.ok("terminal.close", json!({"id": id, "force": true}));
    drop(app);
    cli(&inst, &extra).args(["core", "restart"]).run().assert_ok();
    cli(&inst, &extra).args(["project", "list"]).run().assert_ok();
    cli(&inst, &extra).args(["core", "stop"]).run().assert_ok();

    // The WSL leg: deploy the core into the isolated instance root of a Windows-side home, then run it there.
    let bundled = FsAudit::real(&inst);
    let core = fs::read(&bundled).expect("read the bundled core");
    let key = format!("{}-{}", env!("CARGO_PKG_VERSION"), fnv32(&core));
    let sha = {
        let out = Command::new("sha256sum").arg(&bundled).output().expect("sha256sum");
        String::from_utf8_lossy(&out.stdout)
            .split(' ')
            .next()
            .unwrap_or_default()
            .to_owned()
    };
    let mut deploy = Command::new("/bin/sh")
        .args([
            "-c",
            DEPLOY_SCRIPT,
            "sh",
            "deploy",
            &wsl_root_rel,
            &key,
            &core.len().to_string(),
            &sha,
        ])
        .env_clear()
        .env("HOME", &fake_home)
        .env("PATH", "/usr/bin:/bin")
        .envs(extra.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn the deploy script");
    std::io::Write::write_all(&mut deploy.stdin.take().expect("stdin"), &core).expect("pipe the core");
    let out = deploy.wait_with_output().expect("deploy");
    assert!(out.status.success(), "deploy failed");
    let root = fake_home.join(&wsl_root_rel);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim_end(),
        format!("deployed {}", root.display())
    );
    let deployed = root.join("core").join(&key).join("zookeepr");
    assert_eq!(fs::read_link(root.join("bin/zookeepr")).expect("link"), deployed);
    let mut wsl_env: Vec<(String, String)> = vec![
        ("ZOOKEEPR_HOME".into(), root.display().to_string()),
        ("HOME".into(), fake_home.display().to_string()),
        ("PATH".into(), "/usr/bin:/bin".into()),
        (CALLER_ONLY.into(), "1".into()),
    ];
    wsl_env.extend(extra.iter().cloned());
    // The WSL-side CLI and its daemon are traced like the native ones.
    let wsl_traced = inst.path("test/wsl-zookeepr");
    audit.wrap(&wsl_traced, &deployed, "w");
    let traced_run = |args: &[&str]| run(&wsl_traced, &wsl_env, args);
    let (code, listed) = traced_run(&["project", "add", "--folder", folder.to_str().expect("UTF-8")]);
    assert_eq!(code, 0, "{listed}");
    let (code, status) = run(&deployed, &wsl_env, &["core", "status"]);
    assert_eq!(code, 0, "{status}");
    assert_eq!(status["result"]["paths"]["home"], json!(root.display().to_string()));
    let pid = status["result"]["pid"].as_u64().expect("pid");
    assert!(
        !daemon_env(pid).contains(CALLER_ONLY),
        "a caller-only variable reached the WSL-side daemon"
    );
    assert_eq!(
        fs::read_link(format!("/proc/{pid}/exe")).expect("daemon exe"),
        deployed,
        "the daemon runs the deployed binary, not a second copy"
    );
    // AC-WSL-31: connect as the app's bridge does and run a terminal in the isolated instance.
    let mut bridge = Command::new(&wsl_traced);
    bridge
        .args(["core", "connect"])
        .env_clear()
        .envs(wsl_env.iter().map(|(k, v)| (k, v)));
    let mut app = TestApp::connect_with(&inst, bridge, "app");
    let id = app.terminal(&["sh", "-c", "echo ran-here; exec cat"], Some(&folder));
    wait_for("the isolated terminal's output", PATIENCE, || {
        app.read(&id, 20).to_string().contains("ran-here").then_some(())
    });
    app.ok("terminal.close", json!({"id": id, "force": true}));
    drop(app);
    let (code, stopped) = traced_run(&["core", "stop"]);
    assert_eq!(code, 0, "{stopped}");

    // Nothing traced touched a sentinel: not even a read, stat or listing (the WSL instance root is that
    // instance's own <h>).
    let allow = Allow {
        roots: vec![root],
        exact: vec![outside_root.join("run-user/systemd/private")],
    };
    audit.assert_clean(&[fake_home.clone(), outside_root], &allow);
    // AC-PERSIST-21: `<state>/envs/` is the app's alone. No daemon or CLI process of the run opened the snapshot
    // the app had written there, or anything else under it.
    audit.assert_clean(&envs, &Default::default());

    // Nothing outside <h>'s own dirs changed; the fake HOME only gained the WSL instance root.
    let mut expected_names = home_names;
    expected_names.insert(".zookeepr-home".to_owned());
    assert_eq!(names(&fake_home), expected_names);
    for (dir, fp) in before {
        let now: Vec<String> = fingerprint(&dir)
            .into_iter()
            .filter(|l| !l.starts_with(".zookeepr-home"))
            .collect();
        let gone: Vec<&String> = fp.iter().filter(|l| !now.contains(l)).collect();
        let new: Vec<&String> = now.iter().filter(|l| !fp.contains(l)).collect();
        assert!(
            gone.is_empty() && new.is_empty(),
            "{} changed:\n- {gone:?}\n+ {new:?}",
            dir.display()
        );
    }
}

/// X3, AC-ENV-13 (M1 parts), AC-ENV-14, AC-WSL-31: two homes with the same basename `home` get different
/// `instance8` (unit names), sockets, `core.lock` files and daemons; a terminal of one is not in the other's list,
/// each lists only its projects, and stopping one leaves the other serving. Their Windows-side counterparts map
/// to different WSL instance roots.
#[test]
fn same_basename_homes_map_to_distinct_instances() {
    let a = Instance::builder().home_name("home").build();
    let b = Instance::builder().home_name("home").build();
    assert_eq!(a.root().file_name(), b.root().file_name());
    assert_ne!(a.layout().unit_prefix(), b.layout().unit_prefix());
    assert_ne!(a.socket(), b.socket());
    assert_ne!(a.layout().core_lock(), b.layout().core_lock());
    let (wa, wb) = (r"C:\dev\a\home", r"C:\dev\b\home");
    assert_ne!(wsl_instance_root("/home/u", wa), wsl_instance_root("/home/u", wb));
    assert_eq!(
        wsl_instance_root("/home/u", wa),
        wsl_instance_root("/home/u", "c:/DEV/a/home/")
    );

    for (inst, name) in [(&a, "a"), (&b, "b")] {
        let folder = inst.path(&format!("src/{name}"));
        fs::create_dir_all(&folder).expect("project folder");
        cli(inst, &[])
            .args(["project", "add", "--folder", folder.to_str().expect("UTF-8")])
            .run()
            .assert_ok();
    }
    let (da, db) = (a.daemon(), b.daemon());
    assert_ne!(da.pid, db.pid);
    for d in [&da, &db] {
        assert!(!daemon_env(u64::from(d.pid)).contains(CALLER_ONLY));
    }
    for (inst, name) in [(&a, "a"), (&b, "b")] {
        let listed = cli(inst, &[]).args(["project", "list"]).run().assert_ok().to_string();
        let other = if name == "a" { "b" } else { "a" };
        assert!(listed.contains(&format!("src/{name}")), "{listed}");
        assert!(!listed.contains(&format!("src/{other}\"")), "{listed}");
        let status = cli(inst, &[]).args(["core", "status"]).run().assert_ok().clone();
        assert_eq!(status["paths"]["socket"], json!(inst.socket()));
        assert_eq!(status["paths"]["core_lock"], json!(inst.layout().core_lock()));
    }

    let mut app_a = TestApp::connect(&a);
    let t = app_a.terminal(&["sleep", "4242"], None);
    let mut app_b = TestApp::connect(&b);
    let in_b = app_b.ok("terminal.list", json!({}));
    assert!(!in_b.to_string().contains(&t), "{t} leaked into the other home: {in_b}");
    drop(app_b);
    app_a.ok("terminal.close", json!({"id": t, "force": true}));
    drop(app_a);

    cli(&a, &[]).args(["core", "stop"]).run().assert_ok();
    wait_for("A's daemon to exit", PATIENCE, || (!da.is_alive()).then_some(()));
    assert!(db.is_alive(), "stopping A stopped B");
    assert!(b.try_daemon().is_some_and(|d| d.same_process(&db)));
}
