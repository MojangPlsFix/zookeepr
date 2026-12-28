//! M2.G4 status refresh against real git in temp repos (AC-GIT-02, 11, 16): parsed values in both modes, one
//! `sh` per project on Linux with every git its direct child, G5 only in the triggered worktree on the
//! per-command path, no index write, and single flight.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use zookeepr::exec::{self, ExecError, ExecRequest};
use zookeepr::git::porcelain::{EntryKind, Status};
use zookeepr::git::refresh::{Outcome, Scope};
use zookeepr::git::script::Untracked;
use zookeepr::git::{Callback, First, Mode, Refresher, Runner};

const WAIT: Duration = Duration::from_secs(30);

/// A temp tree: `origin.git` (bare), `app` (main pushed to origin, one local commit ahead), linked worktrees
/// `app.worktrees/a` (branch `feat`, dirty: staged + unstaged + untracked) and `app.worktrees/b` (detached).
struct Repo {
    tmp: PathBuf,
    root: String,
    a: String,
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.tmp);
    }
}

fn isolate(cmd: ExecRequest, tmp: &Path) -> ExecRequest {
    cmd.env("GIT_CONFIG_GLOBAL", tmp.join("gitconfig").to_string_lossy())
        .env("GIT_CONFIG_NOSYSTEM", "1")
}

fn git(tmp: &Path, dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", tmp.join("gitconfig"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn repo(tag: &str) -> Repo {
    let tmp = std::env::temp_dir().join(format!("zk-git-refresh-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    std::fs::write(
        tmp.join("gitconfig"),
        "[user]\n\tname = t\n\temail = t@t\n[init]\n\tdefaultBranch = main\n[core]\n\tautocrlf = false\n",
    )
    .unwrap();
    let app = tmp.join("app");
    std::fs::create_dir_all(&app).unwrap();
    git(&tmp, &tmp, &["init", "-q", "--bare", "origin.git"]);
    git(&tmp, &app, &["init", "-q"]);
    std::fs::write(app.join("f.txt"), "one\n").unwrap();
    git(&tmp, &app, &["add", "f.txt"]);
    git(&tmp, &app, &["commit", "-q", "-m", "one"]);
    git(&tmp, &app, &["remote", "add", "origin", "../origin.git"]);
    git(&tmp, &app, &["push", "-q", "-u", "origin", "main"]);
    std::fs::write(app.join("g.txt"), "two\n").unwrap();
    git(&tmp, &app, &["add", "g.txt"]);
    git(&tmp, &app, &["commit", "-q", "-m", "two"]);
    git(
        &tmp,
        &app,
        &["worktree", "add", "-q", "-b", "feat", "../app.worktrees/a"],
    );
    git(&tmp, &app, &["worktree", "add", "-q", "--detach", "../app.worktrees/b"]);
    let a = tmp.join("app.worktrees").join("a");
    std::fs::write(a.join("f.txt"), "changed\n").unwrap();
    std::fs::write(a.join("new.txt"), "staged\n").unwrap();
    git(&tmp, &a, &["add", "new.txt"]);
    std::fs::write(a.join("loose.txt"), "untracked\n").unwrap();
    let s = |p: PathBuf| p.to_string_lossy().into_owned();
    Repo {
        root: s(app),
        a: s(a),
        tmp,
    }
}

type Log = Arc<Mutex<Vec<Vec<String>>>>;

/// [`exec::run`] with the repo's isolated git config, logging every argv.
fn runner(tmp: &Path, extra: Vec<(String, String)>) -> (Runner, Log) {
    let log: Log = Arc::default();
    let (l, tmp) = (Arc::clone(&log), tmp.to_owned());
    let run: Runner = Arc::new(move |req: ExecRequest| {
        l.lock().unwrap().push(req.argv.clone());
        let mut req = isolate(req, &tmp);
        req.env.extend(extra.iter().cloned());
        exec::run(req)
    });
    (run, log)
}

type Done = Result<Outcome, ExecError>;

fn refresh(r: &Refresher, root: &str, scope: Scope) -> Outcome {
    let (tx, rx) = mpsc::channel::<Done>();
    r.request(root, scope, Box::new(move |o: &Done| tx.send(o.clone()).unwrap()));
    rx.recv_timeout(WAIT).unwrap().unwrap()
}

fn name(path: &str) -> String {
    Path::new(path).file_name().unwrap().to_string_lossy().into_owned()
}

fn status<'a>(o: &'a Outcome, wt: &str) -> &'a Status {
    let found = o.batch.status.iter().find(|(p, _)| name(p) == wt);
    found
        .and_then(|(_, s)| s.as_ref())
        .unwrap_or_else(|| panic!("no status for {wt}: {:?}", o.batch.status))
}

/// `(staged, unstaged, untracked)` by the acceptance definitions.
fn counts(s: &Status) -> (usize, usize, usize) {
    let tracked = |pick: fn(&[u8; 2]) -> u8| {
        s.entries
            .iter()
            .filter(|e| matches!(e.kind, EntryKind::Changed | EntryKind::Renamed { .. }) && pick(&e.xy) != b'.')
            .count()
    };
    let untracked = s.entries.iter().filter(|e| e.kind == EntryKind::Untracked).count();
    (tracked(|xy| xy[0]), tracked(|xy| xy[1]), untracked)
}

fn check_values(o: &Outcome) {
    let listed: Vec<String> = o
        .batch
        .worktrees
        .as_ref()
        .unwrap()
        .iter()
        .map(|w| name(&w.path))
        .collect();
    assert_eq!(listed, ["app", "a", "b"]);
    let refs: Vec<&str> = o
        .batch
        .refs
        .as_ref()
        .unwrap()
        .iter()
        .map(|r| r.refname.as_str())
        .collect();
    assert_eq!(refs, ["refs/heads/feat", "refs/heads/main", "refs/remotes/origin/main"]);
    let main = status(o, "app");
    assert_eq!(
        (main.head.as_deref(), main.upstream.as_deref(), main.ahead_behind),
        (Some("main"), Some("origin/main"), Some((1, 0)))
    );
    assert_eq!(counts(main), (0, 0, 0));
    let a = status(o, "a");
    assert_eq!(
        (a.head.as_deref(), a.upstream.as_deref(), a.ahead_behind),
        (Some("feat"), None, None)
    );
    assert_eq!(counts(a), (1, 1, 1));
    let b = status(o, "b");
    assert_eq!((b.head.as_deref(), b.oid.as_ref().map(String::len)), (None, Some(40)));
    assert_eq!(o.untracked, Untracked::Normal);
}

#[test]
fn native_refresh_reports_real_values() {
    let repo = repo("values");
    let (run, _) = runner(&repo.tmp, Vec::new());
    let o = refresh(&Refresher::new(Mode::native(), run), &repo.root, Scope::Project);
    check_values(&o);
}

#[test]
fn per_command_runs_status_only_in_the_triggered_worktree() {
    let repo = repo("scope");
    let (run, log) = runner(&repo.tmp, Vec::new());
    let o = refresh(
        &Refresher::new(Mode::PerCommand, run),
        &repo.root,
        Scope::worktree(repo.a.clone()),
    );
    let calls = log.lock().unwrap().clone();
    let at = |sub: &str| -> Vec<&str> {
        calls
            .iter()
            .filter(|c| c.iter().any(|x| x == sub))
            .map(|c| c[4].as_str())
            .collect()
    };
    assert_eq!(at("list"), [repo.root.as_str()]);
    assert_eq!(at("for-each-ref"), [repo.root.as_str()]);
    assert_eq!(at("status"), [repo.a.as_str()]);
    for c in calls.iter().filter(|c| c.iter().any(|x| x == "status")) {
        let pos = |s: &str| c.iter().position(|x| x == s).unwrap();
        assert!(pos("--no-optional-locks") < pos("status"), "{c:?}");
    }
    assert_eq!(o.batch.status.len(), 1);
    assert_eq!(counts(status(&o, "a")), (1, 1, 1));
}

#[test]
fn status_never_rewrites_the_index() {
    let repo = repo("index");
    let index = Path::new(&repo.root).join(".git").join("index");
    let tracked = std::fs::File::options()
        .write(true)
        .open(Path::new(&repo.root).join("f.txt"))
        .unwrap();
    tracked
        .set_modified(SystemTime::now() + Duration::from_secs(5))
        .unwrap();
    drop(tracked);
    let before = (
        std::fs::read(&index).unwrap(),
        std::fs::metadata(&index).unwrap().modified().unwrap(),
    );
    let (run, _) = runner(&repo.tmp, Vec::new());
    let r = Refresher::new(Mode::native(), run);
    refresh(&r, &repo.root, Scope::Project);
    let (run, _) = runner(&repo.tmp, Vec::new());
    refresh(&Refresher::new(Mode::PerCommand, run), &repo.root, Scope::Project);
    let after = (
        std::fs::read(&index).unwrap(),
        std::fs::metadata(&index).unwrap().modified().unwrap(),
    );
    assert!(before == after, ".git/index changed");
    assert!(!index.with_file_name("index.lock").exists());
}

#[test]
fn single_flight_with_one_pending_rerun() {
    let repo = repo("flight");
    let other = repo.tmp.join("other");
    std::fs::create_dir_all(&other).unwrap();
    git(&repo.tmp, &other, &["init", "-q"]);
    let other = other.to_string_lossy().into_owned();
    let (run, log) = runner(&repo.tmp, Vec::new());
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let held = Mutex::new(Some((entered_tx, release_rx)));
    let root = repo.root.clone();
    let gated: Runner = Arc::new(move |req: ExecRequest| {
        let mine = req.argv.contains(&root);
        let gate = if mine { held.lock().unwrap().take() } else { None };
        if let Some((entered, release)) = gate {
            entered.send(()).unwrap();
            release.recv().unwrap();
        }
        run(req)
    });
    let r = Refresher::new(Mode::native(), gated);
    let (tx, rx) = mpsc::channel::<(String, Done)>();
    let cb = |tag: &str| -> Callback {
        let (tx, tag) = (tx.clone(), tag.to_owned());
        Box::new(move |o: &Done| tx.send((tag, o.clone())).unwrap())
    };
    r.request(&repo.root, Scope::Project, cb("p"));
    entered_rx.recv_timeout(WAIT).unwrap();
    for _ in 0..3 {
        r.request(&repo.root, Scope::Project, cb("p"));
    }
    r.request(&other, Scope::Project, cb("q"));
    let (tag, q) = rx.recv_timeout(WAIT).unwrap();
    assert_eq!(tag, "q", "Q completes while P is held");
    assert_eq!(q.unwrap().batch.worktrees.unwrap().len(), 1);
    release_tx.send(()).unwrap();
    for _ in 0..4 {
        let (tag, p) = rx.recv_timeout(WAIT).unwrap();
        assert_eq!(tag, "p");
        check_values(&p.unwrap());
    }
    let calls = log.lock().unwrap().clone();
    let refreshes = calls
        .iter()
        .filter(|c| (c[0] == "sh" || c.iter().any(|a| a == "list")) && c.contains(&repo.root))
        .count();
    assert_eq!(refreshes, 2, "one run held, then exactly one rerun for the 3 triggers");
}

/// AC-GIT-33: with real git the worktree somebody looks at has its values first, and the rest has all the others.
#[test]
fn the_worktree_he_looks_at_is_left_out_of_the_rest() {
    let repo = repo("first");
    let (run, calls) = runner(&repo.tmp, Vec::new());
    let r = Refresher::new(Mode::native(), Arc::clone(&run));
    // As the core knows it: from git's list (the temporary folder may have a short name), in this system's spelling.
    let listing = refresh(&r, &repo.root, Scope::Project)
        .batch
        .worktrees
        .expect("a listing");
    let listed = listing.into_iter().find(|w| name(&w.path) == name(&repo.a));
    let looked_at = listed
        .expect("the worktree")
        .path
        .replace('/', std::path::MAIN_SEPARATOR_STR);
    calls.lock().unwrap().clear();
    let (tx, rx) = mpsc::channel();
    let (tx, a) = (Mutex::new(tx), looked_at.clone());
    r.set_first(First {
        worktree: Box::new(move |_| Some(a.clone())),
        done: Box::new(move |_, outcome| tx.lock().unwrap().send(outcome.clone()).unwrap()),
        run,
    });
    let rest = refresh(&r, &repo.root, Scope::Project);
    let first = rx.try_recv().expect("before the rest");
    let names = |o: &Outcome| o.batch.status.iter().map(|(path, _)| name(path)).collect::<Vec<_>>();
    assert_eq!(names(&first), [name(&repo.a)]);
    assert!(first.batch.status[0].1.is_some());
    let listed = rest.batch.worktrees.as_ref().expect("a listing").len();
    assert_eq!(names(&rest).len(), listed - 1);
    assert!(!names(&rest).contains(&name(&repo.a)));
    let of = |call: &&Vec<String>| call[0] != "sh" && call.contains(&looked_at);
    assert_eq!(calls.lock().unwrap().iter().filter(of).count(), 1, "once");
}

/// On Linux a project refresh is one `sh`: the runner sees one call, and every git it starts is that shell's
/// direct child, with the refresh environment and a null stdin, running only read-only subcommands.
#[cfg(unix)]
#[test]
fn linux_one_shell_per_project_refresh() {
    use std::os::unix::fs::PermissionsExt;
    let repo = repo("shell");
    let real = Command::new("sh").args(["-c", "command -v git"]).output().unwrap();
    let real = String::from_utf8(real.stdout).unwrap().trim().to_owned();
    let shim_dir = repo.tmp.join("shim");
    std::fs::create_dir_all(&shim_dir).unwrap();
    let log = repo.tmp.join("shim.log");
    let shim = shim_dir.join("git");
    std::fs::write(
        &shim,
        format!(
            "#!/bin/sh\nprintf '%s|%s|%s|%s %s %s|%s\\n' \"$PPID\" \"$(cat /proc/$PPID/comm)\" \"$(readlink /proc/$$/fd/0)\" \
             \"$LC_ALL\" \"$GIT_TERMINAL_PROMPT\" \"$GIT_OPTIONAL_LOCKS\" \"$*\" >> '{}'\nexec '{real}' \"$@\"\n",
            log.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", shim_dir.display(), std::env::var("PATH").unwrap_or_default());
    let (run, calls) = runner(&repo.tmp, vec![("PATH".into(), path)]);
    let o = refresh(
        &Refresher::new(Mode::Batch, run),
        &repo.root,
        Scope::worktree(repo.a.clone()),
    );
    check_values(&o);
    let calls = calls.lock().unwrap().clone();
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(&calls[0][..3], ["sh", "-s", "--"]);
    let lines = std::fs::read_to_string(&log).unwrap();
    let rows: Vec<Vec<&str>> = lines.lines().map(|l| l.splitn(5, '|').collect()).collect();
    assert_eq!(rows.len(), 5, "G3 + G4 + 3 × G5:\n{lines}");
    let ppid = rows[0][0];
    assert_ne!(ppid, std::process::id().to_string());
    for r in &rows {
        assert_eq!((r[0], r[2], r[3]), (ppid, "/dev/null", "C 0 0"), "{lines}");
        assert_ne!(r[1], "git");
        let sub = r[4]
            .split(' ')
            .find(|w| ["worktree", "for-each-ref", "--no-optional-locks"].contains(w));
        assert!(sub.is_some(), "unexpected git call: {}", r[4]);
    }
    let statuses: Vec<&str> = rows.iter().map(|r| r[4]).filter(|a| a.contains(" status ")).collect();
    assert_eq!(statuses.len(), 3);
    assert!(
        statuses
            .iter()
            .all(|a| a.contains("--no-optional-locks status --porcelain=v2 --branch -z --untracked-files=normal"))
    );
}

/// A worktree path holding a newline splits in the shell loop; the refresh still gets its status.
#[cfg(unix)]
#[test]
fn newline_path_worktree_still_gets_a_status() {
    let repo = repo("newline");
    git(
        &repo.tmp,
        Path::new(&repo.root),
        &["worktree", "add", "-q", "-b", "nl", "../app.worktrees/n\nl"],
    );
    let (run, calls) = runner(&repo.tmp, Vec::new());
    let o = refresh(&Refresher::new(Mode::Batch, run), &repo.root, Scope::Project);
    let nl = o
        .batch
        .status
        .iter()
        .find(|(p, _)| p.ends_with("n\nl"))
        .and_then(|(_, s)| s.as_ref());
    assert_eq!(nl.and_then(|s| s.head.as_deref()), Some("nl"));
    assert_eq!(o.batch.status.len(), 4);
    assert_eq!(calls.lock().unwrap().len(), 2, "the batch, then one direct G5");
}
