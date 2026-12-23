use std::path::Path;
use std::sync::mpsc;
use std::sync::{Arc, Barrier};
use std::time::Duration;

use super::*;

const WAIT: Duration = Duration::from_secs(10);

fn linux() -> Scrub {
    Scrub::new(
        Some(Path::new("/home/mira.kovac")),
        &[
            (Path::new("/home/mira.kovac/.local/state/zookeepr"), "state"),
            (Path::new("/home/mira.kovac/.local/state/zookeepr/run/"), "run"),
        ],
    )
}

fn windows() -> Scrub {
    Scrub::new(
        Some(Path::new(r"C:\Users\Mira Kovac")),
        &[(Path::new(r"C:\Users\Mira Kovac\AppData\Local\zookeepr"), "state")],
    )
}

fn check(scrub: &Scrub, cases: &[(&str, &str)]) {
    for (text, want) in cases {
        assert_eq!(scrub.text(text), *want, "{text}");
    }
}

/// AC-ERR-04: file and project names go, zookeepr's own files stay readable, the home is `~`.
#[test]
fn paths_name_no_project_and_no_user() {
    check(
        &linux(),
        &[
            (
                "/home/mira.kovac/.local/state/zookeepr/core.json is unusable",
                "<state>/core.json is unusable",
            ),
            (
                "bind /home/mira.kovac/.local/state/zookeepr/run/core.sock: in use",
                "bind <run>/core.sock: in use",
            ),
            ("/home/mira.kovac/.local/state/zookeepr: denied", "<state>: denied"),
            (
                "cannot remove /home/mira.kovac/.local/state/zookeepr/files/t_1/Acme plan.png: busy",
                "cannot remove <state>/files/…: busy",
            ),
            (
                "/home/mira.kovac/src/acme-secret: No such file (os error 2)",
                "~/…: No such file (os error 2)",
            ),
            (
                "cannot read /home/mira.kovac/My Acme Work/x (os error 13)",
                "cannot read ~/… (os error 13)",
            ),
            ("root=/srv/acme secret/app err=gone", "root=<path> err=gone"),
            ("no folder ~/acme", "no folder ~/…"),
            ("the home /home/mira.kovac is gone", "the home ~ is gone"),
            // Another user's folder that starts alike is not the home.
            ("/home/mira.kovac2/x: denied", "<path>: denied"),
            ("/homeXmira.kovac/x: denied", "<path>: denied"),
            ("open /srv/acme 'x' failed", "open <path>… failed"),
            ("open /srv/acme =x y", "open <path>"),
            ("at x:src/acme gone", "at … gone"),
            ("failed:/opt/acme/bin", "failed:<path>"),
            ("open file (/opt/acme)", "open file (<path>"),
            ("the worktree acme/login-fix is gone", "the worktree … is gone"),
            ("moved src\\acme\\x.rs", "moved …"),
            (
                "an I/O error at crates/zookeepr/src/main.rs:12",
                "an I/O error at crates/zookeepr/src/main.rs:12",
            ),
            ("50 / 50", "50 / 50"),
            ("/", "/"),
        ],
    );
    check(
        &windows(),
        &[
            (
                r"c:\users\mira kovac\AppData\Local\zookeepr\ui.json: Access is denied.",
                "<state>/ui.json: Access is denied.",
            ),
            (r"D:\Acme Secret\app: not found", "<path>: not found"),
            (r"open C:/Users/Mira Kovac/acme: not found", "open ~/…: not found"),
            (r"\\wsl.localhost\Work\home\x: not found", "<path>: not found"),
            ("step 3: \\ is no path", "step 3: \\ is no path"),
        ],
    );
}

/// AC-ERR-04: quoted values, addresses, tokens and the account go.
#[test]
fn values_tokens_and_accounts_are_left_out() {
    check(
        &linux(),
        &[
            (
                r#"unknown variant "acme", expected "x" or "y" here"#,
                "unknown variant … here",
            ),
            (
                "byte 3 is inside `a prompt with ` in it` here",
                "byte 3 is inside … here",
            ),
            ("can't start 'git push' now, can't stop", "can't start …t stop"),
            ("fatal: 'acme' it's an unclosed \"rest of it", "fatal: …s an unclosed …"),
            ("ref “acme” and ‘topic’ failed", "ref … and … failed"),
            ("GET https://mira:pw@host/x?a=b,c failed", "GET <url> failed"),
            ("account mira@example.com is out", "account <address> is out"),
            ("clone git@github.com:acme/app.git failed", "clone <address> failed"),
            ("an @ sign @home x@ y", "an @ sign @home x@ y"),
            ("mira is not Kovac's miracle", "<user> is not <user>'s miracle"),
            ("api_token=hunter2 next", "api_token= <token> next"),
            ("api_tokens=hunter2 next", "api_tokens= <token> next"),
            ("Password: hunter2 next", "Password: <token> next"),
            ("Authorization: Bearer abc def", "Authorization: <token> def"),
            ("sent Bearer abc def", "sent Bearer <token> def"),
            ("crate::token::read failed", "crate::token::read failed"),
            // What stands before a secret is cleaned like the rest.
            (
                "GET https://mira:pw@host/x?token=abc failed",
                "GET <url> <token> failed",
            ),
            (
                "GET https://mira:pw@host/x?a=b&api_key= abc now",
                "GET <url> <token> now",
            ),
            ("mira:pw@host?token=abc failed", "<address> <token> failed"),
            ("GET acme/x?token=abc failed", "GET … <token> failed"),
            ("key:hunter2;token:abc failed", "key: <token> failed"),
            ("bad sk-ant-x1 and ghp_abcd", "bad <token> and <token>"),
            ("sk-abc is short", "sk-abc is short"),
            ("id 0f8fad5b-d9cb-469f-a165-70867728950e", "id <token>"),
            ("abcdefghij0123456789", "<token>"),
            ("abcdefghi0123456789", "abcdefghi0123456789"),
            ("unregistered-environment-entry", "unregistered-environment-entry"),
            ("12345678901234567890", "12345678901234567890"),
            (
                "terminal t_7a01c3e2 of w_5d1c9a07, op_3f1a",
                "terminal t_… of w_…, op_…",
            ),
            ("t_abc and t_shirt", "t_abc and t_shirt"),
            ("build 0.1.0-alpha.3+ab12cd34", "build 0.1.0-alpha.3+ab12cd34"),
            ("  two\nlines\tof it  ", "two lines of it"),
        ],
    );
    let nobody = Scrub::new(
        Some(Path::new("/root")),
        &[(Path::new("/"), "state"), (Path::new(""), "run")],
    );
    check(&nobody, &[("the root /root/x: gone /", "the root ~/…: gone /")]);
}

#[test]
fn a_log_line_loses_what_others_wrote() {
    let line =
        "2026-12-22T10:00:00.123456Z ERROR zk zookeepr_app::ui: request failed code=git_failed detail=on acme x=1";
    assert_eq!(
        linux().log_line(line),
        "2026-12-22T10:00:00.123456Z ERROR zk zookeepr_app::ui: request failed code=git_failed detail=…"
    );
    assert_eq!(linux().log_line("  in /srv/x"), "in <path>");
}

fn keeper() -> Keeper {
    Keeper {
        scrub: linux(),
        build: "1.0".into(),
        system: "Linux (x86_64)".into(),
    }
}

/// AC-ERR-04: only the message and zookeepr's own reasons are taken from an event.
#[test]
fn an_event_is_kept_without_its_other_fields() {
    let mut raw = Raw::at("zookeepr::ipc", Some(r"crates\zookeepr\src\ipc\conn.rs"), Some(7));
    for (name, value) in [
        ("message", "cannot write"),
        ("err", "/srv/acme: disk full"),
        ("detail", "acme"),
        ("terminal", "t_12345678"),
        ("location", "elsewhere.rs:1"),
        ("step", "Bind"),
        ("shown", "true"),
    ] {
        raw.field(name, value.to_owned());
    }
    let kept = keeper().keep(&raw, 5);
    assert_eq!(
        kept,
        KeptError {
            message: "cannot write: <path>: disk full: Bind".into(),
            crash: false,
            place: "crates/zookeepr/src/ipc/conn.rs:7".into(),
            count: 1,
            first_ms: 5,
            last_ms: 5,
            build: "1.0".into(),
            system: "Linux (x86_64)".into(),
            shown: true,
        }
    );
    raw.field("shown", "false".into());
    assert!(!keeper().keep(&raw, 5).shown);

    let mut long = Raw::at("x", None, None);
    long.field("message", "é".repeat(MAX_MESSAGE + 1));
    let kept = keeper().keep(&long, 0);
    assert_eq!(kept.message, format!("{}…", "é".repeat(MAX_MESSAGE - 1)));
    assert_eq!(kept.place, "");
    long.field("message", "é".repeat(MAX_MESSAGE));
    assert_eq!(keeper().keep(&long, 0).message, "é".repeat(MAX_MESSAGE));
}

#[test]
fn a_crash_is_told_by_its_place() {
    let at = |location: &str| {
        let mut raw = Raw::at("panic", Some("crates/zookeepr/src/log.rs"), Some(1));
        raw.field("location", location.into());
        raw.field("message", "panicked: index `mine` out of range".into());
        let kept = keeper().keep(&raw, 0);
        assert!(kept.crash);
        assert_eq!(kept.message, format!("{} panicked: index … out of range", kept.place));
        kept.place
    };
    for (location, want) in [
        ("crates/zookeepr/src/a.rs:3:9", "crates/zookeepr/src/a.rs:3:9"),
        (
            "/home/mira.kovac/acme/crates/zookeepr-app/src/a.rs:3:9",
            "crates/zookeepr-app/src/a.rs:3:9",
        ),
        (
            r"C:\cargo\registry\src\index-1f\gpui-0.3.0\src\w.rs:1:2",
            "gpui-0.3.0/src/w.rs:1:2",
        ),
        (
            "/rustc/abc/library/core/src/str/mod.rs:5:1",
            "library/core/src/str/mod.rs:5:1",
        ),
        ("/home/mira.kovac/acme/x.rs:1:1", "x.rs:1:1"),
    ] {
        assert_eq!(at(location), want);
    }
    let mut ended = Raw::at("panic", Some("crates/zookeepr-app/src/errors.rs"), Some(1));
    ended.field("message", "it ended".into());
    let kept = keeper().keep(&ended, 0);
    assert_eq!(
        (kept.message.as_str(), kept.place.as_str(), kept.crash),
        ("it ended", "", true)
    );
    assert_eq!(
        Raw::at("x", Some("crates/zookeepr/build.rs"), None).place,
        "crates/zookeepr/build.rs"
    );
}

/// AC-ERR-04: an entry of another process is one short line per text, and one of ours stays as it is.
#[test]
fn an_entry_of_another_process_is_tidied() {
    let long = "é".repeat(MAX_MESSAGE);
    let ours = KeptError {
        place: "crates/zookeepr/src/a.rs:1".into(),
        ..error(&long, 1)
    };
    let theirs = KeptError {
        place: "a\u{1b}[2J".into(),
        build: "b\u{85}c\u{2028}d".into(),
        system: format!("{long}x"),
        ..error("one\r\ntwo\u{202e}", 1)
    };
    let tidied = tidy(vec![ours.clone(), theirs]);
    assert_eq!(tidied[0], ours);
    let cut = format!("{}…", "é".repeat(MAX_MESSAGE - 1));
    assert_eq!(
        tidied[1],
        KeptError {
            place: "a [2J".into(),
            build: "b c d".into(),
            system: cut,
            ..error("one  two ", 1)
        }
    );
    assert_eq!(tidy(vec![ours; MAX_ERRORS + 1]).len(), MAX_ERRORS);
}

fn error(message: &str, at: u64) -> KeptError {
    KeptError {
        message: message.into(),
        crash: false,
        place: String::new(),
        count: 1,
        first_ms: at,
        last_ms: at,
        build: format!("b{at}"),
        system: "Linux".into(),
        shown: false,
    }
}

/// AC-ERR-02: the same error is one entry with its count, first and last time and latest build.
#[test]
fn equal_errors_are_counted() {
    let mut errors = vec![error("a", 5)];
    add(&mut errors, error("b", 6));
    add(
        &mut errors,
        KeptError {
            count: 3,
            first_ms: 2,
            shown: true,
            ..error("a", 9)
        },
    );
    add(
        &mut errors,
        KeptError {
            crash: true,
            ..error("a", 9)
        },
    );
    assert_eq!(errors.len(), 3);
    assert_eq!(
        errors[0],
        KeptError {
            count: 4,
            first_ms: 2,
            last_ms: 9,
            shown: true,
            ..error("a", 9)
        }
    );
    // One that comes late (a flush after another process wrote) keeps the newer time.
    add(&mut errors, error("a", 1));
    assert_eq!((errors[0].count, errors[0].first_ms, errors[0].last_ms), (5, 1, 9));

    // Which time, which process and which file of that second differ each time; anything shorter says something.
    let same = |a: &str, b: &str| {
        let mut errors = vec![error(a, 1)];
        add(&mut errors, error(b, 2));
        errors.len() == 1
    };
    assert!(same(
        "kept as ui.json.corrupt-1797998374",
        "kept as ui.json.corrupt-1797998375-12"
    ));
    assert!(same("pid 123456 ended", "pid 9876543 ended"));
    assert!(!same("pid 123456 ended", "pid 123456-7 failed"));
    assert!(!same("exit code 10001", "exit code 10002"));
    assert!(!same("run 123456-", "run 123456"));
}

/// AC-ERR-02: a time or a process id in the text makes no other error, a code or a line does; the latest text stays.
#[test]
fn a_long_number_makes_no_other_error() {
    let mut errors = Vec::new();
    for message in [
        "kept as ui.json.corrupt-1797975912",
        "kept as ui.json.corrupt-1797975913",
        "code 10054",
        "code 10061",
        "kept as ui.json.corrupt-179797x5913",
    ] {
        add(&mut errors, error(message, 1));
    }
    let kept: Vec<_> = errors.iter().map(|e| (e.message.as_str(), e.count)).collect();
    assert_eq!(
        kept,
        [
            ("kept as ui.json.corrupt-1797975913", 2),
            ("code 10054", 1),
            ("code 10061", 1),
            ("kept as ui.json.corrupt-179797x5913", 1),
        ]
    );
}

/// AC-ERR-02: the list is bounded; the error seen longest ago leaves.
#[test]
fn a_full_list_drops_the_longest_unseen_error() {
    let mut errors = Vec::new();
    let last = u64::try_from(MAX_ERRORS).unwrap();
    for at in 0..last {
        add(&mut errors, error(&format!("e{at}"), at));
    }
    add(&mut errors, error("e0", last));
    assert_eq!(errors.len(), MAX_ERRORS);
    add(&mut errors, error("new", last + 1));
    assert_eq!(errors.len(), MAX_ERRORS);
    let has = |message: &str| errors.iter().any(|e| e.message == message);
    assert!(has("new") && has("e0") && has("e2") && !has("e1"));
}

fn run(since_ms: u64, build: &str, session: &str) -> Run {
    Run {
        since_ms,
        build: build.into(),
        session: session.into(),
    }
}

/// AC-ERR-05: a run that is still noted at the next start crashed, unless something else explains its end.
#[test]
fn a_run_that_never_closed_is_told_once() {
    let mut file = ErrorsFile::default();
    assert_eq!(file.begin(run(10, "1", "s")), None, "the first run");
    let left = file.clone();
    assert_eq!(file.begin(run(20, "1", "s")), Some(run(10, "1", "s")));
    assert_eq!(file.run, Some(run(20, "1", "s")));
    assert_eq!(left.clone().begin(run(20, "2", "s")), None, "an update ended it");
    assert_eq!(left.clone().begin(run(20, "1", "t")), None, "the login ended");
    let crash = |at| KeptError {
        crash: true,
        ..error("x", at)
    };
    let mut told = left.clone();
    told.errors = vec![crash(10)];
    assert_eq!(told.begin(run(20, "1", "s")), None, "its panic is on record");
    let mut before = left;
    before.errors = vec![crash(9), error("y", 11)];
    assert!(before.begin(run(20, "1", "s")).is_some(), "an earlier run's crash");
}

/// AC-ERR-05: crashes one after another are each told, though every run but the first told of the one before it.
#[test]
fn every_crash_in_a_row_is_told() {
    let mut file = ErrorsFile::default();
    file.begin(run(10, "1", "s"));
    for at in [20, 30, 40] {
        assert!(file.begin(run(at, "1", "s")).is_some(), "the crash before {at}");
        let told = KeptError {
            crash: true,
            ..error(UNCLEAN_END, at + 1)
        };
        add(&mut file.errors, told);
    }
    assert_eq!((file.errors.len(), file.errors[0].count), (1, 3));
}

fn decoded(url: &str) -> String {
    let mut bytes = Vec::new();
    let mut rest = url.bytes();
    while let Some(byte) = rest.next() {
        if byte == b'%' {
            let hex: String = rest.by_ref().take(2).map(char::from).collect();
            bytes.push(u8::from_str_radix(&hex, 16).unwrap());
        } else {
            bytes.push(byte);
        }
    }
    String::from_utf8(bytes).unwrap()
}

/// AC-ERR-06: the prefilled issue says what is kept, and its address fits.
#[test]
fn the_issue_is_filled_in() {
    let error = KeptError {
        count: 3,
        place: "crates/zookeepr/src/a.rs:1".into(),
        ..error("cannot write & read: 100 %", 7)
    };
    let url = issue_url("core", &error);
    let query = url
        .strip_prefix("https://github.com/MojangPlsFix/zookeepr/issues/new?title=")
        .unwrap();
    let (title, body) = query.split_once("&body=").unwrap();
    assert!(!body.contains(['&', ' ', '#', '\n']), "{body}");
    assert_eq!(decoded(title), error.message);
    assert_eq!(
        decoded(body),
        "**What were you doing?**\n\n\n**Error** (seen 3 times)\n\n```\ncannot write & read: 100 %\n```\n\n\
         - Program: core\n- Build: b7\n- System: Linux\n- Place in the code: crates/zookeepr/src/a.rs:1\n"
    );
    let crash = KeptError {
        crash: true,
        count: 1,
        place: String::new(),
        ..error
    };
    let body = decoded(&issue_url("app", &crash));
    assert!(
        body.contains("**Crash** (seen once)") && !body.contains("Place in the code"),
        "{body}"
    );
}

#[test]
fn the_longest_issue_stays_under_the_limit() {
    let long = KeptError {
        message: "😀".repeat(MAX_MESSAGE),
        place: "漢".repeat(500),
        build: "b".repeat(500),
        ..error("", 1)
    };
    let url = issue_url("app", &long);
    assert!(url.len() <= MAX_URL, "{}", url.len());
    assert!(issue_url("app", &error("a-b c", 1)).contains("a-b%20c"));
    // Cut no more than needed, and only when needed.
    let short = KeptError {
        message: "x".repeat(MAX_MESSAGE),
        ..error("", 1)
    };
    assert!(decoded(&issue_url("app", &short)).contains(&short.message));
    let wide = KeptError {
        message: "é".repeat(MAX_MESSAGE),
        ..error("", 1)
    };
    let url = issue_url("app", &wide);
    assert!(url.len() <= MAX_URL && url.len() > MAX_URL / 2, "{}", url.len());
    // Facts of wide characters are cut too, and leave room for what went wrong.
    let facts = KeptError {
        build: "😀".repeat(120),
        system: "漢".repeat(120),
        place: "😀".repeat(120),
        ..error("the disk is full", 1)
    };
    let url = issue_url("app", &facts);
    assert!(url.len() <= MAX_URL, "{}", url.len());
    let text = decoded(&url);
    assert!(text.contains("```\nthe disk is full\n```"), "{text}");
    for (fact, start) in [("Build", "😀"), ("System", "漢"), ("Place in the code", "😀")] {
        assert!(text.contains(&format!("- {fact}: {}", start.repeat(20))), "{text}");
    }
}

/// A burst is written once, with its count, and off the thread that has the error.
#[test]
fn a_burst_is_one_write() {
    let (tx, rx) = mpsc::channel();
    let gate = Arc::new(Barrier::new(2));
    let held = Arc::clone(&gate);
    let recorder = Recorder::new(Duration::ZERO, move |errors| {
        tx.send((std::thread::current().id(), errors)).unwrap();
        held.wait();
    });
    recorder.record(error("a", 1));
    let (writer, first) = rx.recv_timeout(WAIT).unwrap();
    assert_ne!(writer, std::thread::current().id());
    assert_eq!(first, [error("a", 1)]);
    // The writer is held: these wait for it together.
    for at in 2..5 {
        recorder.record(error("a", at));
    }
    gate.wait();
    let (_, second) = rx.recv_timeout(WAIT).unwrap();
    assert_eq!(
        second,
        [KeptError {
            count: 3,
            first_ms: 2,
            ..error("a", 4)
        }]
    );
    // Nobody can write now, and a flush gives up rather than hang a crashing process; one with patience waits.
    recorder.record(error("b", 5));
    recorder.flush(Duration::from_millis(20));
    assert!(rx.try_recv().is_err());
    let (ended, flushed) = mpsc::channel();
    std::thread::spawn(move || {
        recorder.flush(WAIT);
        ended.send(()).unwrap();
    });
    assert!(flushed.recv_timeout(Duration::from_millis(50)).is_err());
    gate.wait();
    assert_eq!(rx.recv_timeout(WAIT).unwrap().1, [error("b", 5)]);
    gate.wait();
}

/// After a quiet time the next error is written again; a flush writes on the calling thread.
#[test]
fn a_flush_writes_what_waits() {
    let (tx, rx) = mpsc::channel();
    let recorder = Recorder::new(WAIT, move |errors| {
        tx.send((std::thread::current().id(), errors)).unwrap()
    });
    recorder.flush(WAIT);
    recorder.record(error("a", 1));
    rx.recv_timeout(WAIT).unwrap();
    // The writer pauses for longer than this test lasts.
    recorder.record(error("b", 2));
    recorder.flush(WAIT);
    assert_eq!(
        rx.try_recv().unwrap(),
        (std::thread::current().id(), vec![error("b", 2)])
    );

    let (tx, rx) = mpsc::channel();
    let recorder = Recorder::new(Duration::ZERO, move |errors| tx.send(errors).unwrap());
    for at in 0..50 {
        recorder.record(error("a", at));
        assert_eq!(rx.recv_timeout(WAIT).unwrap(), [error("a", at)]);
    }
}
