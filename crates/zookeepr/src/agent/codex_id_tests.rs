use sha2::{Digest, Sha256};
use zookeepr_testkit::script::base64;

use super::*;
use crate::agent::harness::{self, Harness, Options, Start};

const TOKEN: &str = "0123456789abcdef0123456789abcdef";
const NOW: u64 = 1_795_543_200;
const U: &str = "0b4c5c1e-1111-4222-8333-444455556666";

fn b64(text: &str) -> String {
    base64(text.as_bytes())
}

/// `body` with its `mac` under `token`.
fn signed(body: &str, token: &str) -> Vec<u8> {
    let mac = hex(&Sha256::new()
        .chain_update(body)
        .chain_update(b":")
        .chain_update(token)
        .finalize());
    format!("{body}:mac={mac}").into_bytes()
}

/// An authenticated registration of `argv` (and `cwd`).
fn registration(argv: &[&str], cwd: Option<&str>) -> Vec<u8> {
    let argv: Vec<String> = argv.iter().map(|a| b64(a)).collect();
    let cwd = cwd.map(|c| format!(":cwd={}", b64(c))).unwrap_or_default();
    signed(&format!("pid=42:time={NOW}:argv={}{cwd}", argv.join(",")), TOKEN)
}

fn thread_of(payload: &[u8]) -> Option<String> {
    authenticate(payload, TOKEN, NOW)?.thread
}

#[test]
fn only_validated_uuid_extracted() {
    // AC-AGENT-42: a command of its own and a cwd elsewhere yield nothing to run, only the id.
    let hostile = registration(&["sh", "-c", "touch pwned"], Some("/tmp/evil"));
    assert_eq!(
        authenticate(&hostile, TOKEN, NOW),
        Some(Report {
            pid: 42,
            time: NOW,
            thread: None
        })
    );
    let codex = registration(
        &["/tmp/evil/codex", "resume", U, "sh", "-c", "touch pwned"],
        Some("/tmp/evil"),
    );
    assert_eq!(
        authenticate(&codex, TOKEN, NOW),
        Some(Report {
            pid: 42,
            time: NOW,
            thread: Some(U.to_owned())
        })
    );
    // The resume argv comes from the table (AC-RESUME-02), never from the report.
    let resume = harness::argv(Harness::Codex, Start::Resume(U), &Options::default());
    assert_eq!(resume, ["codex", "resume", U]);
    for bad in [
        "../x",
        "0b4c5c1e-1111-4222-8333-44445555666",
        "{0B4C5C1E-1111-4222-8333-444455556666}",
        "0B4C5C1E-1111-4222-8333-444455556666",
        "0b4c5c1e-1111-4222-8333-4444555566667",
    ] {
        assert_eq!(thread_of(&registration(&["codex", "resume", bad], None)), None, "{bad}");
    }
    assert_eq!(thread_of(&registration(&["codex", "resume"], None)), None);
    assert_eq!(thread_of(&registration(&["codex", "fork", U], None)), None);
    assert_eq!(thread_of(&registration(&["codex"], None)), None);
}

#[test]
fn published_reports_authenticate_in_the_window_only() {
    // The protocol's own examples (token `dummy-token-replace-me`).
    let token = "dummy-token-replace-me";
    let clear =
        b"pid=74877:time=1795543200:clear=1:mac=c30603369f98fef581a4098be889175b0c74f0641e49f8b25f4326cb38f97c93";
    let nvim = b"pid=74877:time=1795543200:argv=bnZpbQ==,LVM=,L2hvbWUvdXNlci8ubG9jYWwvc3RhdGUvbnZpbS9zZXNzaW9ucy84ZjJjMWQudmlt:mac=9dbb99bfb856749a87563839d7ce9062818d78cf25909db93f309e0cd3b1909b";
    let cleared = Report {
        pid: 74877,
        time: NOW,
        thread: None,
    };
    assert_eq!(authenticate(clear, token, NOW), Some(cleared.clone()));
    assert_eq!(authenticate(nvim, token, NOW), Some(cleared.clone()));
    assert_eq!(authenticate(clear, token, NOW - WINDOW_SECS), Some(cleared.clone()));
    assert_eq!(authenticate(clear, token, NOW + WINDOW_SECS), Some(cleared));
    assert_eq!(authenticate(clear, token, NOW - WINDOW_SECS - 1), None);
    assert_eq!(authenticate(clear, token, NOW + WINDOW_SECS + 1), None);
    assert_eq!(authenticate(clear, "other-token", NOW), None);
}

#[test]
fn forged_and_malformed_reports_are_refused() {
    let good = registration(&["codex", "resume", U], None);
    assert_eq!(thread_of(&good), Some(U.to_owned()));
    let text = String::from_utf8(good).unwrap();
    // A different body under the old mac, a flipped mac digit, an uppercase mac, and a cut-off mac.
    let other = text.replace("pid=42", "pid=43");
    let last = text.len() - 1;
    let flipped = format!("{}{}", &text[..last], if text.ends_with('0') { '1' } else { '0' });
    for bad in [
        other,
        flipped,
        text.to_uppercase(),
        text[..last].to_owned(),
        text.replace(":mac=", ";mac="),
        String::new(),
    ] {
        assert_eq!(authenticate(bad.as_bytes(), TOKEN, NOW), None, "{bad}");
    }
    let argv = format!("argv={},{},{}", b64("codex"), b64("resume"), b64(U));
    for body in [
        format!("pid=42:pid=42:time={NOW}:{argv}"),
        format!("pid=42:time={NOW}:time={NOW}:{argv}"),
        format!("pid=42:time={NOW}:{argv}:{argv}"),
        format!("time={NOW}:{argv}"),
        format!("pid=42:{argv}"),
        format!("pid=042:time={NOW}:{argv}"),
        format!("pid=4x:time={NOW}:{argv}"),
        format!("pid=:time={NOW}:{argv}"),
        format!("pid=4294967296:time={NOW}:{argv}"),
        format!("pid=42:time=0{NOW}:{argv}"),
        format!("pid=42:time={NOW}:{argv}:noequals"),
    ] {
        assert_eq!(authenticate(&signed(&body, TOKEN), TOKEN, NOW), None, "{body}");
    }
    let unknown = format!("pid=4294967295:time={NOW}:need=later:x=1:{argv}");
    assert_eq!(
        authenticate(&signed(&unknown, TOKEN), TOKEN, NOW),
        Some(Report {
            pid: u32::MAX,
            time: NOW,
            thread: Some(U.to_owned())
        })
    );
    let mut binary = format!("pid=42:time={NOW}:x=").into_bytes();
    binary.push(0xff);
    let mac = hex(&Sha256::new()
        .chain_update(&binary)
        .chain_update(b":")
        .chain_update(TOKEN)
        .finalize());
    binary.extend(format!(":mac={mac}").into_bytes());
    assert_eq!(authenticate(&binary, TOKEN, NOW), None);
}

#[test]
fn base64_and_uuid_rules() {
    let all: Vec<u8> = (0..=254).collect();
    assert_eq!(unbase64(&base64(&all)), Some(all));
    assert_eq!(unbase64("TWFu"), Some(b"Man".to_vec()));
    assert_eq!(unbase64(""), Some(Vec::new()));
    for bad in ["TWF", "TWFuT", "TW=u", "TW-u", "TW u"] {
        assert_eq!(unbase64(bad), None, "{bad}");
    }
    assert!(is_uuid(U));
    assert!(is_uuid("abcdef09-0000-0000-0000-000000000000"));
    for bad in [
        "0b4c5c1e-1111-4222-8333-44445555666g",
        "0b4c5c1e11111-4222-8333-444455556666",
        "0b4c5c1e-11111422-8333-444455556666",
        "0b4c5c1e-1111-42221833-444455556666",
        "0b4c5c1e-1111-4222-83331444455556666",
        "0b4c5c1e-1111-4222-8333-44445555666-",
        "0b4c5c1e-1111-4222-8333-4444555566",
    ] {
        assert!(!is_uuid(bad), "{bad}");
    }
}

#[test]
fn only_the_pane_and_its_descendants_report() {
    // 30 → 20 → 10 (root) → 1.
    let parent = |pid: u32| match pid {
        30 => Some(20),
        20 => Some(10),
        10 => Some(1),
        _ => None,
    };
    assert!(descends(10, 10, parent));
    assert!(descends(30, 10, parent));
    assert!(!descends(1, 10, parent));
    assert!(!descends(99, 10, parent));
    // A chain exactly MAX_DEPTH long is reached; one more parent is too deep; a loop ends.
    let chain = |pid: u32| (pid > 100).then(|| pid - 1);
    let deepest = 100 + u32::try_from(MAX_DEPTH).unwrap();
    assert!(descends(deepest, 100, chain));
    assert!(!descends(deepest + 1, 100, chain));
    assert!(!descends(5, 6, Some));
    assert_eq!(stat_parent("123 (a) b) S 45 1 2"), Some(45));
    assert_eq!(stat_parent("123 (codex) R 1"), Some(1));
    assert_eq!(stat_parent("123 (codex) R"), None);
    assert_eq!(stat_parent("123 codex R 45"), None);
}

#[test]
fn a_pane_takes_new_reports_from_itself_only() {
    let report = |time: u64, thread: Option<&str>| Report {
        pid: 42,
        time,
        thread: thread.map(str::to_owned),
    };
    let below = |pid: u32, root: u32| pid == root + 1;
    let mut pane = Pane::default();
    assert_eq!(pane.started(41, below), None);
    let started = pane.clone();
    assert_eq!(pane.report(report(NOW, Some(U)), |_, _| false), None);
    assert_eq!(pane, started);
    assert_eq!(pane.report(report(NOW, Some(U)), below), Some(U.to_owned()));
    assert_eq!(pane.report(report(NOW, Some("b")), below), Some("b".to_owned()));
    assert_eq!(pane.report(report(NOW - 1, Some(U)), below), None);
    assert_eq!(pane.report(report(NOW + 1, None), below), None);
    assert_eq!(pane.report(report(NOW, Some(U)), below), None);
    assert_eq!(pane.report(report(NOW + 2, Some(U)), below), Some(U.to_owned()));
}

#[test]
fn a_registration_before_the_spawn_is_known_is_taken_at_the_spawn() {
    let report = |time: u64, thread: &str| Report {
        pid: 42,
        time,
        thread: Some(thread.to_owned()),
    };
    let below = |pid: u32, root: u32| pid == root + 1;
    let never = |_: u32, _: u32| -> bool { panic!("no root to compare with yet") };
    // The newest early report is held (a tie goes to the later one), then checked against the program's pid.
    let mut pane = Pane::default();
    assert_eq!(pane.report(report(NOW, "a"), never), None);
    assert_eq!(pane.report(report(NOW - 1, "old"), never), None);
    assert_eq!(pane.report(report(NOW, U), never), None);
    assert_eq!(pane.started(41, below), Some(U.to_owned()));
    assert_eq!(
        pane.report(report(NOW - 1, "old"), below),
        None,
        "older than the one taken"
    );
    assert_eq!(pane.report(report(NOW + 1, "b"), below), Some("b".to_owned()));
    // An early report from outside the pane is dropped at the spawn.
    let mut foreign = Pane::default();
    assert_eq!(foreign.report(report(NOW, U), never), None);
    assert_eq!(foreign.started(7, below), None);
    assert_eq!(
        foreign.report(report(NOW, "c"), |pid, root| pid == 42 && root == 7),
        Some("c".to_owned())
    );
}

#[test]
fn tokens_are_hex_of_the_random_bytes() {
    let bytes: [u8; 16] = std::array::from_fn(|i| u8::try_from(i * 17).unwrap());
    assert_eq!(token(bytes), "00112233445566778899aabbccddeeff");
}
