//! M2.G4 status refresh without git: requests and script contract, output handling, reconciling, and the
//! refresher's single flight, `-uno` downgrade and per-command scope against a fake runner (AC-GIT-11, 12, 16).

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use zookeepr::exec::{ExecError, ExecOutput, ExecRequest};
use zookeepr::git::porcelain::{Batch, Worktree};
use zookeepr::git::refresh::{Outcome, Report, Scope, reconcile, status_targets, wants_status};
use zookeepr::git::script::{
    BATCH_SCRIPT, GIT_ENV, MAX_OUTPUT, REFS_FORMAT, STEP_TIMEOUT, Untracked, batch_request, batch_timeout,
    list_request, list_result, parse_batch_output, refs_request, refs_result, status_request, status_result,
    uptime_span,
};
use zookeepr::git::{Callback, First, Mode, Refresher, Runner};

const WAIT: Duration = Duration::from_secs(10);
const STATUS: &[u8] = b"# branch.oid abc\0# branch.head main\0";

fn env() -> Vec<(String, String)> {
    GIT_ENV
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

fn out(code: i32, stdout: &[u8]) -> ExecOutput {
    ExecOutput {
        code: Some(code),
        stdout: String::from_utf8(stdout.to_vec()).unwrap(),
        stderr: String::new(),
        stdout_truncated: false,
        stderr_truncated: false,
        elapsed: Duration::from_millis(5),
        bytes: Vec::new(),
    }
}

fn wt(path: &str) -> Worktree {
    Worktree {
        path: path.into(),
        head: Some("1".into()),
        ..Worktree::default()
    }
}

#[test]
fn batch_request_runs_the_script_on_stdin() {
    let r = batch_request("/r -x", Untracked::No, 0, None);
    assert_eq!(r.argv, ["sh", "-s", "--", "/r -x", "no"]);
    assert_eq!(r.stdin.as_deref(), Some(BATCH_SCRIPT.as_bytes()));
    assert_eq!((r.env, r.cwd, r.max_output), (env(), None, MAX_OUTPUT));
    assert_eq!(r.timeout, Duration::from_secs(60));
    assert_eq!(batch_request("/r", Untracked::Normal, 7, None).argv[4], "normal");
    assert_eq!(
        batch_request("/r", Untracked::Normal, 7, None).timeout,
        Duration::from_secs(90)
    );
}

#[test]
fn batch_timeout_scales_with_known_worktrees() {
    assert_eq!(STEP_TIMEOUT, Duration::from_secs(10));
    assert_eq!(batch_timeout(0), Duration::from_secs(60));
    assert_eq!(batch_timeout(4), Duration::from_secs(60));
    assert_eq!(batch_timeout(5), Duration::from_secs(70));
    assert_eq!(
        batch_timeout(usize::MAX),
        STEP_TIMEOUT * u32::MAX,
        "saturates instead of wrapping"
    );
}

#[test]
fn per_command_requests() {
    let head = ["git", "-c", "core.longpaths=true", "-C"];
    let l = list_request("C:/r");
    assert_eq!(
        l.argv,
        [&head[..], &["C:/r", "worktree", "list", "--porcelain"]].concat()
    );
    let r = refs_request("C:/r");
    assert_eq!(
        r.argv,
        [
            &head[..],
            &["C:/r", "for-each-ref", REFS_FORMAT, "refs/heads", "refs/remotes/origin"]
        ]
        .concat()
    );
    let s = status_request("C:/r/a", Untracked::Normal);
    let tail = [
        "C:/r/a",
        "--no-optional-locks",
        "status",
        "--porcelain=v2",
        "--branch",
        "-z",
        "--untracked-files=normal",
    ];
    assert_eq!(s.argv, [&head[..], &tail].concat());
    assert_eq!(
        status_request("C:/r/a", Untracked::No).argv.last().unwrap(),
        "--untracked-files=no"
    );
    for req in [l, r, s] {
        assert_eq!(
            (req.timeout, req.max_output, &req.env),
            (STEP_TIMEOUT, MAX_OUTPUT, &env())
        );
        assert!(req.stdin.is_none() && req.cwd.is_none());
    }
}

#[test]
fn results_need_success_and_a_parse() {
    assert_eq!(list_result(&out(0, b"worktree /a\nHEAD 1\n\n")), Some(vec![wt("/a")]));
    assert_eq!(list_result(&out(128, b"worktree /a\nHEAD 1\n\n")), None);
    assert_eq!(list_result(&out(0, b"")), None, "the main worktree is always listed");
    assert_eq!(list_result(&out(0, b"HEAD 1\n")), None);
    assert_eq!(refs_result(&out(0, b"")), Some(vec![]));
    assert_eq!(refs_result(&out(1, b"")), None);
    assert_eq!(refs_result(&out(0, b"x\n")), None);
    assert_eq!(status_result(&out(0, STATUS)).unwrap().head.as_deref(), Some("main"));
    assert_eq!(status_result(&out(128, STATUS)), None);
    assert_eq!(status_result(&out(0, b"")), None);
}

#[test]
fn uptime_spans() {
    assert_eq!(
        uptime_span(b"100.00 7.5\n101.60 8.0"),
        Some(Duration::from_millis(1600))
    );
    assert_eq!(uptime_span(b"100.00\n100.00"), Some(Duration::ZERO));
    assert_eq!(uptime_span(b"101.00 1\n100.00 1"), None, "backwards");
    assert_eq!(uptime_span(b"100.00 1"), None);
    assert_eq!(uptime_span(b"\n100.00"), None);
    assert_eq!(uptime_span(b"100.00\n"), None);
    assert_eq!(uptime_span(b"x\n1.0"), None);
}

#[test]
fn batch_output_failure_markers_and_timings() {
    let ok = b"\x1eL\0worktree /a\nHEAD 1\n\n\x1eR\0\x1eS/a\0# branch.oid x\0\x1eT/a\x0010.00 1\n12.50 1\x1eFS\0";
    let (b, t) = parse_batch_output(ok);
    assert_eq!((b.refs, t), (Some(vec![]), vec![Duration::from_millis(2500)]));
    assert_eq!(b.status.len(), 1);
    let (b, t) = parse_batch_output(b"\x1eL\0worktree /a\n\n\x1eR\0\x1eFR\0\x1eT/a\0\n");
    assert_eq!((b.refs, b.worktrees.map(|w| w.len()), t), (None, Some(1), vec![]));
}

#[test]
fn status_targets_by_scope() {
    let mut bare = wt("/bare");
    bare.bare = true;
    let mut gone = wt("/gone");
    gone.prunable = Some(String::new());
    assert!(wants_status(&wt("/a")) && !wants_status(&bare) && !wants_status(&gone));
    let listed = [bare, wt("/a"), gone, wt("/b")];
    assert_eq!(status_targets(&Scope::Project, Some(&listed)), ["/a", "/b"]);
    assert!(status_targets(&Scope::Project, None).is_empty());
    let scoped = Scope::worktree("/z").merge(Scope::worktree("/a"));
    assert_eq!(status_targets(&scoped, Some(&listed)), ["/a", "/z"]);
    assert_eq!(status_targets(&scoped, None), ["/a", "/z"]);
}

#[test]
fn reconcile_drops_strays_and_names_the_missed() {
    let mut gone = wt("/gone");
    gone.prunable = Some(String::new());
    let mut b = Batch {
        worktrees: Some(vec![wt("/a"), wt("/n\nl"), gone, wt("/c")]),
        refs: None,
        status: vec![("/a".into(), None), ("/n".into(), None), ("/c".into(), None)],
    };
    assert_eq!(reconcile(&mut b), ["/n\nl"]);
    assert_eq!(b.status, [("/a".into(), None), ("/c".into(), None)]);
    let mut unlisted = Batch {
        worktrees: None,
        refs: None,
        status: vec![("/x".into(), None)],
    };
    assert!(reconcile(&mut unlisted).is_empty());
    assert_eq!(unlisted.status.len(), 1);
}

#[test]
fn report_of_an_outcome() {
    let b = Batch {
        worktrees: Some(vec![wt("/a"), wt("/b")]),
        ..Batch::default()
    };
    let r = Report::of(
        &b,
        &[
            Duration::from_millis(3),
            Duration::from_millis(9),
            Duration::from_millis(1),
        ],
    );
    assert_eq!(
        r,
        Report {
            slowest_status: Some(Duration::from_millis(9)),
            listed: Some(2)
        }
    );
    assert_eq!(Report::of(&Batch::default(), &[]), Report::default());
}

// ---- the refresher against a fake runner ----

type Reply = Arc<dyn Fn(&ExecRequest) -> Result<ExecOutput, ExecError> + Send + Sync>;
type Log = Arc<Mutex<Vec<Vec<String>>>>;

/// The `-C`/batch directory of a call: the project root, or the worktree of a G5.
fn dir(call: &[String]) -> &str {
    if call[0] == "sh" { &call[3] } else { &call[4] }
}

fn is_refresh(call: &[String]) -> bool {
    call[0] == "sh" || call.iter().any(|a| a == "list")
}

fn is_status(call: &[String]) -> bool {
    call[0] == "sh" || call.iter().any(|a| a == "status")
}

fn untracked_arg(call: &[String]) -> &str {
    if call[0] == "sh" {
        &call[4]
    } else {
        call.last().unwrap().trim_start_matches("--untracked-files=")
    }
}

/// A runner that logs every argv and answers with `reply`. With `gate`, the first call naming that directory
/// signals `entered` and blocks until `release`.
fn fake(reply: Reply, gate: Option<&str>) -> (Runner, Log, Receiver<()>, Sender<()>) {
    let log: Log = Arc::default();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let held = Mutex::new(gate.map(|g| (g.to_owned(), entered_tx, release_rx)));
    let l = Arc::clone(&log);
    let runner: Runner = Arc::new(move |req: ExecRequest| {
        l.lock().unwrap().push(req.argv.clone());
        let mut h = held.lock().unwrap();
        if h.as_ref().is_some_and(|(g, _, _)| g == dir(&req.argv)) {
            let (_, entered, release) = h.take().unwrap();
            drop(h);
            entered.send(()).unwrap();
            release.recv().unwrap();
        }
        reply(&req)
    });
    (runner, log, entered_rx, release_tx)
}

type Done = Result<Outcome, ExecError>;

fn sink() -> (impl Fn() -> Callback, Receiver<Done>) {
    let (tx, rx) = mpsc::channel::<Done>();
    let tx = Mutex::new(tx);
    let make = move || -> Callback {
        let tx = tx.lock().unwrap().clone();
        Box::new(move |r: &Done| tx.send(r.clone()).unwrap())
    };
    (make, rx)
}

/// git as seen by both modes for a project `<root>` with one linked worktree `<root>/a`; every G5 takes `ms`.
fn reply_ok(ms: u64) -> Reply {
    Arc::new(move |req| {
        let a = &req.argv;
        let root = dir(a);
        let listing = format!("worktree {root}\nHEAD 1\n\nworktree {root}/a\nHEAD 2\n\n");
        let body: Vec<u8> = if a[0] == "sh" {
            let mut b = format!("\x1eL\0{listing}\x1eR\0").into_bytes();
            for p in [root.to_owned(), format!("{root}/a")] {
                b.extend_from_slice(format!("\x1eS{p}\0").as_bytes());
                b.extend_from_slice(STATUS);
                let end = format!("{}.{:02}", 100 + ms / 1000, (ms % 1000) / 10);
                b.extend_from_slice(format!("\x1eT{p}\x00100.00 1\n{end} 1").as_bytes());
            }
            b
        } else if a.iter().any(|x| x == "list") {
            listing.into_bytes()
        } else if a.iter().any(|x| x == "status") {
            STATUS.to_vec()
        } else {
            Vec::new()
        };
        let mut o = out(0, &body);
        o.elapsed = Duration::from_millis(ms);
        Ok(o)
    })
}

#[test]
fn single_flight_with_one_pending_rerun() {
    for mode in [Mode::Batch, Mode::PerCommand] {
        let (runner, log, entered, release) = fake(reply_ok(10), Some("/p"));
        let r = Refresher::new(mode, runner);
        let (cb, rx) = sink();
        r.request("/p", Scope::Project, cb());
        entered.recv_timeout(WAIT).unwrap();
        for _ in 0..3 {
            r.request("/p", Scope::worktree("/p/a"), cb());
        }
        r.request("/q", Scope::Project, cb());
        let q = rx.recv_timeout(WAIT).unwrap().unwrap();
        assert_eq!(q.batch.worktrees.unwrap()[0].path, "/q", "Q ran while P was held");
        release.send(()).unwrap();
        for _ in 0..4 {
            let o = rx.recv_timeout(WAIT).unwrap().unwrap();
            assert_eq!(o.batch.worktrees.unwrap()[0].path, "/p");
        }
        assert!(
            rx.recv_timeout(Duration::from_millis(50)).is_err(),
            "every waiter is answered once"
        );
        let calls = log.lock().unwrap().clone();
        let refreshes = |root: &str| calls.iter().filter(|c| is_refresh(c) && dir(c) == root).count();
        assert_eq!((refreshes("/p"), refreshes("/q")), (2, 1), "{mode:?}");
        if mode == Mode::PerCommand {
            let p: Vec<&str> = calls
                .iter()
                .filter(|c| c.iter().any(|a| a == "status"))
                .map(|c| dir(c))
                .filter(|d| d.starts_with("/p"))
                .collect();
            assert_eq!(p, ["/p", "/p/a", "/p/a"], "the rerun covers the merged scope only");
        }
    }
}

#[test]
fn per_command_runs_status_only_in_the_triggered_worktree() {
    let (runner, log, _, _) = fake(reply_ok(10), None);
    let r = Refresher::new(Mode::PerCommand, runner);
    let (cb, rx) = sink();
    r.request("/p", Scope::worktree("/p/a"), cb());
    let o = rx.recv_timeout(WAIT).unwrap().unwrap();
    let calls = log.lock().unwrap().clone();
    assert_eq!(
        calls,
        [
            list_request("/p").argv,
            refs_request("/p").argv,
            status_request("/p/a", Untracked::Normal).argv
        ]
    );
    assert_eq!(o.batch.worktrees.map(|w| w.len()), Some(2));
    assert_eq!(o.batch.refs, Some(vec![]));
    assert_eq!(o.batch.status.len(), 1);
    assert_eq!(o.batch.status[0].0, "/p/a");
    assert!(o.batch.status[0].1.is_some());
}

#[test]
fn slow_status_switches_only_that_project_to_uno() {
    for mode in [Mode::Batch, Mode::PerCommand] {
        let ms = Arc::new(Mutex::new(1600u64));
        let m = Arc::clone(&ms);
        let reply: Reply = Arc::new(move |req| reply_ok(*m.lock().unwrap())(req));
        let (runner, log, _, _) = fake(reply, None);
        let r = Refresher::new(mode, runner);
        let (cb, rx) = sink();
        let refresh = |root: &str| {
            r.request(root, Scope::Project, cb());
            let o = rx.recv_timeout(WAIT).unwrap().unwrap();
            let calls = log.lock().unwrap().clone();
            let used: Vec<String> = calls
                .iter()
                .rev()
                .take_while(|c| !is_refresh(c))
                .filter(|c| is_status(c))
                .map(|c| untracked_arg(c).to_owned())
                .collect();
            let used_batch = calls
                .last()
                .filter(|c| c[0] == "sh")
                .map(|c| untracked_arg(c).to_owned());
            (o.untracked, used_batch.map_or(used, |u| vec![u]))
        };
        let normal = (
            Untracked::Normal,
            vec!["normal".to_owned(); 2 - usize::from(mode == Mode::Batch)],
        );
        let no = (
            Untracked::No,
            vec!["no".to_owned(); 2 - usize::from(mode == Mode::Batch)],
        );
        assert_eq!(
            refresh("/p"),
            normal,
            "{mode:?}: the slow run itself still counts untracked"
        );
        *ms.lock().unwrap() = 10;
        assert_eq!(refresh("/p"), no, "{mode:?}");
        assert_eq!(refresh("/q"), normal, "{mode:?}");
        assert_eq!(refresh("/p"), no, "{mode:?}: the switch stays");
    }
}

#[test]
fn status_at_exactly_the_threshold_does_not_switch() {
    let (runner, _, _, _) = fake(reply_ok(1500), None);
    let r = Refresher::new(Mode::PerCommand, runner);
    let (cb, rx) = sink();
    for _ in 0..2 {
        r.request("/p", Scope::Project, cb());
        assert_eq!(rx.recv_timeout(WAIT).unwrap().unwrap().untracked, Untracked::Normal);
    }
}

#[test]
fn batch_fills_missed_worktrees_with_direct_status() {
    let reply: Reply = Arc::new(|req| {
        let body: &[u8] = if req.argv[0] == "sh" {
            b"\x1eL\0worktree /p\nHEAD 1\n\nworktree /p/n\nl\nHEAD 2\n\n\x1eR\0\x1eS/p\0# branch.oid a\0\x1eS/p/n\0\x1eSl\0"
        } else {
            STATUS
        };
        Ok(out(0, body))
    });
    let (runner, log, _, _) = fake(reply, None);
    let r = Refresher::new(Mode::Batch, runner);
    let (cb, rx) = sink();
    r.request("/p", Scope::Project, cb());
    let o = rx.recv_timeout(WAIT).unwrap().unwrap();
    let paths: Vec<&str> = o.batch.status.iter().map(|(p, _)| p.as_str()).collect();
    assert_eq!(paths, ["/p", "/p/n\nl"]);
    assert!(o.batch.status.iter().all(|(_, s)| s.is_some()));
    let calls = log.lock().unwrap().clone();
    assert_eq!(
        calls,
        [
            batch_request("/p", Untracked::Normal, 0, None).argv,
            status_request("/p/n\nl", Untracked::Normal).argv
        ]
    );
}

#[test]
fn a_shell_that_did_not_finish_listed_nothing() {
    // AC-GIT-07: the batch was killed between two records, so what arrived looks like a whole listing.
    let reply: Reply = Arc::new(|req| {
        if req.argv[0] != "sh" {
            return Ok(out(0, STATUS));
        }
        let mut killed = out(0, b"\x1eL\0worktree /p\nHEAD 1\n\n");
        killed.code = None;
        Ok(killed)
    });
    let (runner, log, _, _) = fake(reply, None);
    let r = Refresher::new(Mode::Batch, runner);
    let (cb, rx) = sink();
    r.request("/p", Scope::Project, cb());
    let o = rx.recv_timeout(WAIT).unwrap().unwrap();
    assert_eq!(o.batch.worktrees, None);
    assert_eq!(log.lock().unwrap().len(), 1, "no status for worktrees nothing listed");
}

#[test]
fn batch_timeout_follows_the_last_listing() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s = Arc::clone(&seen);
    let runner: Runner = Arc::new(move |req: ExecRequest| {
        if req.argv[0] != "sh" {
            return Ok(out(0, STATUS));
        }
        s.lock().unwrap().push(req.timeout);
        let listing: String = (0..7).map(|n| format!("worktree /p/{n}\nHEAD 1\n\n")).collect();
        Ok(out(0, format!("\x1eL\0{listing}").as_bytes()))
    });
    let r = Refresher::new(Mode::Batch, runner);
    let (cb, rx) = sink();
    for _ in 0..2 {
        r.request("/p", Scope::Project, cb());
        assert_eq!(rx.recv_timeout(WAIT).unwrap().unwrap().batch.status.len(), 7);
    }
    assert_eq!(*seen.lock().unwrap(), [batch_timeout(0), batch_timeout(7)]);
}

#[test]
fn runner_errors_reach_every_waiter_and_the_project_recovers() {
    for mode in [Mode::Batch, Mode::PerCommand] {
        let fail = Arc::new(Mutex::new(true));
        let f = Arc::clone(&fail);
        let reply: Reply = Arc::new(move |req| {
            if *f.lock().unwrap() {
                Err(ExecError::Spawn("no git".into()))
            } else {
                reply_ok(1)(req)
            }
        });
        let (runner, _, _, _) = fake(reply, None);
        let r = Refresher::new(mode, runner);
        let (cb, rx) = sink();
        r.request("/p", Scope::Project, cb());
        assert_eq!(rx.recv_timeout(WAIT).unwrap(), Err(ExecError::Spawn("no git".into())));
        *fail.lock().unwrap() = false;
        r.request("/p", Scope::Project, cb());
        assert!(rx.recv_timeout(WAIT).unwrap().is_ok(), "{mode:?}");
    }
}

#[test]
fn per_command_keeps_failed_sections_as_none() {
    let reply: Reply = Arc::new(|req| {
        if req.argv.iter().any(|a| a == "list") {
            Ok(out(128, b""))
        } else if req.argv.iter().any(|a| a == "for-each-ref") {
            Err(ExecError::Timeout)
        } else {
            Ok(out(128, b""))
        }
    });
    let (runner, log, _, _) = fake(reply, None);
    let r = Refresher::new(Mode::PerCommand, runner);
    let (cb, rx) = sink();
    r.request("/p", Scope::Project, cb());
    let o = rx.recv_timeout(WAIT).unwrap().unwrap();
    assert_eq!(o.batch, Batch::default(), "no listing: no G5 for the whole project");
    assert_eq!(log.lock().unwrap().len(), 2);
    r.request("/p", Scope::worktree("/p/a"), cb());
    let o = rx.recv_timeout(WAIT).unwrap().unwrap();
    assert_eq!(o.batch.status, [("/p/a".to_owned(), None)]);
}

/// The core is stopping (the daemon drains): a refresh in flight starts no further git command, and a refresh
/// asked for afterwards runs nothing (its callback is dropped uncalled).
#[test]
fn stop_runs_no_further_git() {
    for mode in [Mode::Batch, Mode::PerCommand] {
        let (runner, log, entered, release) = fake(reply_ok(10), Some("/p"));
        let r = Refresher::new(mode, runner);
        let (cb, rx) = sink();
        r.request("/p", Scope::Project, cb());
        entered.recv_timeout(WAIT).unwrap();
        r.stop();
        release.send(()).unwrap();
        let _ = rx.recv_timeout(WAIT).unwrap();
        assert_eq!(log.lock().unwrap().len(), 1, "{mode:?}: no command after the stop");

        let (tx, never) = mpsc::channel::<Done>();
        r.request(
            "/q",
            Scope::Project,
            Box::new(move |d: &Done| tx.send(d.clone()).unwrap()),
        );
        assert_eq!(
            never.recv_timeout(WAIT),
            Err(mpsc::RecvTimeoutError::Disconnected),
            "{mode:?}: no refresh after the stop"
        );
        assert_eq!(log.lock().unwrap().len(), 1, "{mode:?}");
    }
}

#[test]
fn native_mode() {
    assert_eq!(
        Mode::native(),
        if cfg!(windows) { Mode::PerCommand } else { Mode::Batch }
    );
}

/// AC-GIT-33: the status of the worktree somebody looks at is read before anything else of its project and handed out at
/// once; the rest of the refresh leaves it out, so nothing is read twice.
#[test]
fn the_worktree_he_looks_at_comes_first_and_once() {
    for mode in [Mode::Batch, Mode::PerCommand] {
        let (runner, log, entered, release) = fake(reply_ok(10), Some("/p"));
        let r = Refresher::new(mode, Arc::clone(&runner));
        let (tx, first) = mpsc::channel();
        let tx = Mutex::new(tx);
        r.set_first(First {
            worktree: Box::new(|root| (root == "/p").then(|| "/p/a".to_owned())),
            done: Box::new(move |_, outcome| tx.lock().unwrap().send(outcome.clone()).unwrap()),
            run: runner,
        });
        let (cb, rx) = sink();
        r.request("/p", Scope::Project, cb());
        // The rest is held.
        entered.recv_timeout(WAIT).unwrap();
        let one = first.recv_timeout(WAIT).unwrap();
        assert_eq!((one.batch.worktrees, one.batch.status[0].0.as_str()), (None, "/p/a"));
        assert!(rx.try_recv().is_err());
        release.send(()).unwrap();
        let rest = rx.recv_timeout(WAIT).unwrap().unwrap();
        assert_eq!(rest.batch.worktrees.map(|w| w.len()), Some(2));
        let calls = log.lock().unwrap().clone();
        assert_eq!(calls[0], status_request("/p/a", Untracked::Normal).argv);
        let of = |dir: &str| {
            calls
                .iter()
                .filter(|c| c[0] != "sh" && is_status(c) && self::dir(c) == dir)
                .count()
        };
        assert_eq!(of("/p/a"), 1, "{mode:?}");
        if mode == Mode::Batch {
            assert_eq!(
                calls[1].last().map(String::as_str),
                Some("/p/a"),
                "the script passes it by"
            );
        }

        // One that nobody looks at is as before.
        r.request("/q", Scope::Project, cb());
        rx.recv_timeout(WAIT).unwrap().unwrap();
        assert!(first.try_recv().is_err());
    }
}
