//! Repository files are inert (AC-WTREE-17, M2.P1; D34): a repository full of setup scripts and config files that
//! would leave a sentinel if anything ran or read them goes through project add, refresh, create from all three
//! sources and remove, and no sentinel appears, `.env` is copied nowhere, the daemon's only git subcommands are
//! the command table's, and the core log never mentions `.zookeepr.toml`. On Linux the daemon runs under
//! `strace` (process syscalls only), and every process it spawned ran `git` or `sh` (the refresh batch). The
//! `--agent` path (AC-WTREE-32, M3.A12) adds only the login shell and the fake harness. The
//! daemon's `git` is the testkit's `git-shim` (`just e2e-build`).
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

mod git_fixture;

use std::fs;
use std::path::{Path, PathBuf};

use git_fixture::{Repo, s, subcommand};
use serde_json::Value;
use zookeepr_testkit::Instance;
#[cfg(target_os = "linux")]
use zookeepr_testkit::{PATIENCE, wait_for};

#[track_caller]
fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

/// Writes the trap files into `root` and commits them; each would create `<sentinels>/<name>` if acted on.
fn plant(repo: &Repo, sentinels: &Path) {
    let root = &repo.root;
    let touch = |name: &str| format!("touch '{}'", s(&sentinels.join(name)));
    let files: [(&str, String); 9] = [
        (
            ".zookeepr.toml",
            format!("setup = \"{}\"\n[[[ malformed", touch("zookeepr_toml")),
        ),
        ("orca.yaml", format!("setup: {}\n", touch("orca"))),
        (
            "conductor.json",
            format!("{{\"scripts\":{{\"setup\":\"{}\"}}}}\n", touch("conductor")),
        ),
        (".envrc", format!("{}\n", touch("envrc"))),
        (
            ".vscode/tasks.json",
            format!(
                "{{\"tasks\":[{{\"command\":\"{}\",\"runOptions\":{{\"runOn\":\"folderOpen\"}}}}]}}\n",
                touch("vscode")
            ),
        ),
        (
            "package.json",
            format!("{{\"scripts\":{{\"postinstall\":\"{}\"}}}}\n", touch("npm")),
        ),
        ("Makefile", format!("all:\n\t{}\n", touch("make"))),
        ("setup.sh", format!("#!/bin/sh\n{}\n", touch("setup"))),
        (".worktreeinclude", ".env\n".to_owned()),
    ];
    for (name, body) in &files {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, body).unwrap();
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(root.join("setup.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    }
    fs::write(root.join(".gitignore"), ".env\n").unwrap();
    repo.git(root, &["add", "-A"]);
    repo.git(root, &["commit", "-q", "-m", "traps"]);
    repo.git(root, &["push", "-q", "origin", "main"]);
    fs::write(root.join(".env"), "SECRET=1\n").unwrap();
}

/// The program names allowed as the daemon's children: `git`, `sh` (the refresh batch), the environment's shell
/// (its start-time login-shell probe of PATH, D40, and an agent's login-shell wrapper) and `extra`.
#[cfg(target_os = "linux")]
fn assert_spawned_only(inst: &Instance, trace: &Path, extra: &[&str]) {
    let status = inst.cli().args(["core", "status"]).run().assert_ok().clone();
    let shell = status["env"]["shell"]
        .as_str()
        .unwrap()
        .rsplit('/')
        .next()
        .unwrap()
        .to_owned();
    // A child has no name between its clone and its `execve`.
    let log = wait_for("a program in every child of the daemon", PATIENCE, || {
        let log = fs::read_to_string(trace).unwrap();
        (!spawned(&log).iter().any(|p| p == "(none)")).then_some(log)
    });
    let programs = spawned(&log);
    assert!(
        programs.iter().any(|p| p == "git"),
        "the trace saw the daemon's git: {programs:?}"
    );
    let odd: Vec<&String> = programs
        .iter()
        .filter(|p| !(matches!(p.as_str(), "git" | "sh") || **p == shell || extra.contains(&p.as_str())))
        .collect();
    let execs: Vec<&str> = log
        .lines()
        .filter(|l| odd.iter().any(|p| l.contains(&format!("/{p}\""))))
        .collect();
    assert!(odd.is_empty(), "the daemon spawned {odd:?}: {execs:#?}");
}

/// Puts the installed `zookeepr` behind a wrapper that runs `core serve` under `strace -D -f` (the daemon keeps
/// its pid; the tracer is a detached grandchild), logging process creation and `execve` to the returned file.
#[cfg(target_os = "linux")]
fn trace_daemon(inst: &Instance) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let bin = inst.zookeepr();
    let real = bin.with_file_name("zookeepr.real");
    let log = inst.path("test").join("processes.strace");
    fs::create_dir_all(log.parent().unwrap()).unwrap();
    fs::rename(&bin, &real).unwrap();
    let strace = zookeepr_testkit::fs_audit::strace();
    let script = format!(
        "#!/bin/sh\n\
         [ \"$1 $2\" = 'core serve' ] && exec '{}' -D -f -q -s 256 -e trace=execve,clone,clone3,fork,vfork -o '{}' '{}' \"$@\"\n\
         exec '{}' \"$@\"\n",
        strace.display(),
        log.display(),
        real.display(),
        real.display(),
    );
    fs::write(&bin, script).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    log
}

/// The program (`execve` path's file name) of every process the traced daemon created, from an `strace -f` log:
/// its tasks are the first `execve`'s pid and the threads it starts (`CLONE_THREAD`); any other clone, fork or
/// vfork of a task is a child, named by its first successful `execve` (`(none)` when it never ran one). The daemon's
/// PTY holder (`core holder`, started through a double fork) runs its terminals' programs, so its tasks count as the
/// daemon's: a child that has not run another program yet is tracked; the holder, a fork that only started another
/// process and a child that ended before it ran any (killed, or its program was not there) are not listed.
#[cfg(target_os = "linux")]
fn spawned(log: &str) -> Vec<String> {
    use std::collections::{BTreeMap, BTreeSet};
    let mut tasks = BTreeSet::new();
    let mut children = BTreeSet::new();
    let (mut holders, mut forks, mut ended) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    // A vfork child's `execve` is logged before its parent's `clone3` returns, so names are matched at the end.
    let mut first_exec: BTreeMap<u32, String> = BTreeMap::new();
    let mut pending: BTreeMap<u32, String> = BTreeMap::new();
    for line in log.lines() {
        let Some((pid, rest)) = line.split_once(' ') else {
            continue;
        };
        let Ok(pid) = pid.parse::<u32>() else { continue };
        let rest = rest.trim_start();
        if rest.starts_with("+++ ") {
            ended.insert(pid);
            continue;
        }
        // A call split by another task's line: the unfinished head keeps the flags.
        let call = if let Some(head) = rest.strip_suffix("<unfinished ...>") {
            pending.insert(pid, head.to_owned());
            continue;
        } else if rest.starts_with("<... ") {
            format!("{}{}", pending.remove(&pid).unwrap_or_default(), rest)
        } else {
            rest.to_owned()
        };
        let result = call
            .rsplit_once(" = ")
            .and_then(|(_, r)| r.split_whitespace().next()?.parse::<i64>().ok());
        if call.starts_with("execve(") || call.starts_with("<... execve") {
            if result != Some(0) {
                continue;
            }
            if tasks.is_empty() {
                tasks.insert(pid);
            } else {
                first_exec.entry(pid).or_insert_with(|| {
                    let path = call.split('"').nth(1).unwrap_or_default();
                    Path::new(path)
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                });
                if call.contains("\"core\", \"holder\"") {
                    holders.insert(pid);
                } else if !holders.contains(&pid) {
                    tasks.remove(&pid);
                }
            }
            continue;
        }
        let creates = ["clone(", "clone3(", "fork(", "vfork("]
            .iter()
            .any(|c| call.starts_with(c));
        let Some(new) = result.filter(|n| *n > 0).and_then(|n| u32::try_from(n).ok()) else {
            continue;
        };
        if creates && tasks.contains(&pid) {
            if call.contains("CLONE_THREAD") {
                tasks.insert(new);
            } else {
                children.insert(new);
                if children.contains(&pid) {
                    forks.insert(pid);
                }
                // Until it runs a program other than the holder, a child's own children are the daemon's too.
                if holders.contains(&new) || !first_exec.contains_key(&new) {
                    tasks.insert(new);
                }
            }
        }
    }
    children
        .iter()
        .filter(|pid| !holders.contains(pid))
        .filter(|pid| first_exec.contains_key(pid) || !(forks.contains(pid) || ended.contains(pid)))
        .map(|pid| first_exec.get(pid).cloned().unwrap_or_else(|| "(none)".to_owned()))
        .collect()
}

#[cfg(target_os = "linux")]
#[test]
fn spawned_reads_threads_children_and_split_calls() {
    let log = "\
10 execve(\"/h/zookeepr.real\", [\"zookeepr\", \"core\", \"serve\"], 0x1 /* 3 vars */) = 0
10 clone3({flags=CLONE_VM|CLONE_THREAD|CLONE_SIGHAND, exit_signal=0}, 88) = 11
11 clone3({flags=CLONE_VM|CLONE_VFORK|CLONE_CLEAR_SIGHAND, exit_signal=SIGCHLD}, 88 <unfinished ...>
12 execve(\"/x/never\", [], 0x1) = 0
20 execve(\"/f/git\", [\"git\"], 0x1) = 0
11 <... clone3 resumed>) = 20
20 clone3({flags=CLONE_VM|CLONE_VFORK, exit_signal=SIGCHLD}, 88) = 30
30 execve(\"/usr/bin/git-upload-pack\", [], 0x1) = 0
21 execve(\"/bin/missing\", [], 0x1) = -1 ENOENT (No such file or directory)
21 execve(\"/bin/sh\", [\"sh\"], 0x1) = 0
10 vfork() = 21
21 execve(\"/bin/other\", [], 0x1) = 0
10 clone(child_stack=NULL, flags=SIGCHLD) = 22
10 clone(child_stack=NULL, flags=SIGCHLD) = 23
23 +++ killed by SIGKILL +++
20 +++ exited with 0 +++
";
    assert_eq!(spawned(log), ["git", "sh", "(none)"]);
}

#[cfg(target_os = "linux")]
#[test]
fn spawned_counts_the_holders_programs_as_the_daemons() {
    // The double fork of the holder: a middle fork (never runs a program), the holder, its thread, its shell.
    let log = "\
10 execve(\"/h/zookeepr.real\", [\"zookeepr\", \"core\", \"serve\"], 0x1) = 0
10 clone(child_stack=NULL, flags=SIGCHLD) = 40
40 clone(child_stack=NULL, flags=SIGCHLD) = 41
41 execve(\"/h/zookeepr.real\", [\"zookeepr\", \"core\", \"holder\", \"0a1b2c\"], 0x1) = 0
41 clone3({flags=CLONE_VM|CLONE_THREAD|CLONE_SIGHAND, exit_signal=0}, 88) = 42
50 execve(\"/bin/zsh\", [\"zsh\", \"-l\"], 0x1) = 0
42 clone3({flags=CLONE_VM|CLONE_VFORK, exit_signal=SIGCHLD}, 88) = 50
50 clone3({flags=CLONE_VM|CLONE_VFORK, exit_signal=SIGCHLD}, 88) = 51
51 execve(\"/repo/setup.sh\", [], 0x1) = 0
";
    assert_eq!(spawned(log), ["zsh"]);
}

#[test]
fn repository_files_never_executed_or_read() {
    let inst = Instance::builder().git_shim().build();
    #[cfg(target_os = "linux")]
    let trace = trace_daemon(&inst);
    inst.start_daemon_direct();
    let repo = Repo::new(&inst.path("t"));
    let sentinels = inst.path("t").join("sentinels");
    fs::create_dir_all(&sentinels).unwrap();
    plant(&repo, &sentinels);
    // A local branch and a remote-only one for the other two sources.
    repo.git(&repo.root, &["branch", "feat/local"]);
    repo.git(&repo.root, &["push", "-q", "origin", "HEAD:refs/heads/topic"]);
    repo.git(&repo.root, &["fetch", "-q", "origin"]);

    ok(&inst, &["project", "add", &s(&repo.root)]);
    ok(&inst, &["worktree", "list", "--refresh", "--project", "app"]);
    let mut made: Vec<(PathBuf, String)> = Vec::new();
    for args in [
        &["worktree", "create", "feat/new", "--project", "app"][..],
        &[
            "worktree",
            "create",
            "local",
            "--project",
            "app",
            "--existing",
            "feat/local",
        ],
        &[
            "worktree",
            "create",
            "topic",
            "--project",
            "app",
            "--existing",
            "origin/topic",
        ],
    ] {
        let w = ok(&inst, args);
        assert_eq!(w["created"], true, "{args:?}");
        made.push((
            PathBuf::from(w["worktree"]["path"].as_str().unwrap()),
            w["worktree"]["id"].as_str().unwrap().to_owned(),
        ));
    }
    ok(&inst, &["worktree", "list", "--refresh", "--project", "app"]);
    for (path, _) in &made {
        assert!(path.join(".zookeepr.toml").is_file(), "the checkout has the trap files");
        assert!(
            !path.join(".env").exists(),
            ".env is never copied into {}",
            path.display()
        );
    }
    for (_, id) in &made {
        ok(&inst, &["worktree", "remove", id]);
    }

    let left: Vec<_> = fs::read_dir(&sentinels)
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert!(left.is_empty(), "sentinels: {left:?}");
    let table = [
        "worktree",
        "for-each-ref",
        "status",
        "check-ref-format",
        "fetch",
        "rev-list",
        "rev-parse",
    ];
    for line in inst.git_shim_log() {
        let sub = subcommand(&line);
        assert!(table.contains(&sub.as_str()), "unexpected git {sub}: {line}");
    }
    assert!(
        !inst.core_log().contains(".zookeepr.toml"),
        "the core log mentions .zookeepr.toml"
    );
    #[cfg(target_os = "linux")]
    assert_spawned_only(&inst, &trace, &[]);
}

/// AC-WTREE-32: the same trap repository on the `--agent` path: no sentinel, no `.env`, and the daemon spawns only
/// git, the shell and the (fake) harness; the core log never mentions `.zookeepr.toml`.
#[test]
fn agent_path_repository_files_inert() {
    let inst = Instance::builder().git_shim().fake_harnesses(&["claude"]).build();
    #[cfg(target_os = "linux")]
    let trace = trace_daemon(&inst);
    inst.start_daemon_direct();
    let repo = Repo::new(&inst.path("t"));
    let sentinels = inst.path("t").join("sentinels");
    fs::create_dir_all(&sentinels).unwrap();
    plant(&repo, &sentinels);
    ok(&inst, &["project", "add", &s(&repo.root)]);
    let w = ok(
        &inst,
        &[
            "worktree",
            "create",
            "feat/a",
            "--project",
            "app",
            "--agent",
            "claude",
            "--prompt",
            "hi",
        ],
    );
    let t = w["agent_terminal"].as_str().unwrap().to_owned();
    zookeepr_testkit::wait_for("the agent's launch", zookeepr_testkit::PATIENCE, || {
        inst.fake()
            .launches()
            .into_iter()
            .find(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t.as_str())
    });
    let path = PathBuf::from(w["worktree"]["path"].as_str().unwrap());
    assert!(path.join(".zookeepr.toml").is_file(), "the checkout has the trap files");
    assert!(!path.join(".env").exists(), ".env is never copied");
    let left: Vec<_> = fs::read_dir(&sentinels)
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert!(left.is_empty(), "sentinels: {left:?}");
    assert!(
        !inst.core_log().contains(".zookeepr.toml"),
        "the core log mentions .zookeepr.toml"
    );
    #[cfg(target_os = "linux")]
    assert_spawned_only(&inst, &trace, &["claude"]);
}
