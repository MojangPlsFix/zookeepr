//! Derived from herdr-core crates/herdr-core/src/resume/protocol.rs (tests), Apache-2.0; modified.

use super::*;

/// The spec's example token and time (§Examples: each `mac` is the real hash of its report).
const TOKEN: &str = "dummy-token-replace-me";
const TIME: u64 = 1795543200;
const CLEAR: &[u8] =
    b"pid=74877:time=1795543200:clear=1:mac=c30603369f98fef581a4098be889175b0c74f0641e49f8b25f4326cb38f97c93";

fn set(argv: &[&str], cwd: Option<&str>) -> Option<Action> {
    Some(Action::Set {
        argv: argv.iter().map(|a| (*a).to_owned()).collect(),
        cwd: cwd.map(str::to_owned),
    })
}

/// An authenticated report of `fields` (pid 5, the spec time) on `os`.
fn signed(fields: &str, os: Os) -> Option<Report> {
    let body = format!("pid=5:time={TIME}:{fields}");
    let body = format!("{body}:mac={}", mac(body.as_bytes(), TOKEN));
    authenticate(body.as_bytes(), TOKEN, TIME, os)
}

fn parse(fields: &str) -> Option<Report> {
    signed(fields, Os::Unix)
}

#[test]
fn the_spec_examples_authenticate() {
    let nvim = b"pid=74877:time=1795543200:argv=bnZpbQ==,LVM=,L2hvbWUvdXNlci8ubG9jYWwvc3RhdGUvbnZpbS9zZXNzaW9ucy84ZjJjMWQudmlt:mac=9dbb99bfb856749a87563839d7ce9062818d78cf25909db93f309e0cd3b1909b";
    let report = authenticate(nvim, TOKEN, TIME, Os::Unix).unwrap();
    assert_eq!((report.pid, report.time), (74877, TIME));
    assert_eq!(
        report.action,
        set(
            &["nvim", "-S", "/home/user/.local/state/nvim/sessions/8f2c1d.vim"],
            None
        )
    );
    let lazygit = b"pid=74877:time=1795543200:argv=bGF6eWdpdA==:cwd=L2hvbWUvdXNlci9zcmMvcHJvamVjdA==:mac=35cb909805c380336efd3689a125acc774a9dec8422a1d21492ebec06ca758e1";
    assert_eq!(
        authenticate(lazygit, TOKEN, TIME, Os::Unix).unwrap().action,
        set(&["lazygit"], Some("/home/user/src/project"))
    );
    // A Unix cwd is not absolute on Windows: rejected there.
    assert_eq!(authenticate(lazygit, TOKEN, TIME, Os::Windows).unwrap().action, None);
    let wrap = b"pid=90412:time=1795543200:argv=cmVzdW1lLXdyYXA=,c3No,ZGV2Ym94:mac=e76149d0ba54a83570ffab0583867dacdfa23928ba9d18604f0badea88b62b65";
    let report = authenticate(wrap, TOKEN, TIME, Os::Unix).unwrap();
    assert_eq!(report.pid, 90412);
    assert_eq!(report.action, set(&["resume-wrap", "ssh", "devbox"], None));
    assert_eq!(
        authenticate(CLEAR, TOKEN, TIME, Os::Unix).unwrap().action,
        Some(Action::Clear)
    );
}

#[test]
fn a_wrong_mac_or_time_outside_the_window_is_ignored() {
    assert!(authenticate(CLEAR, TOKEN, TIME - 60, Os::Unix).is_some());
    assert!(authenticate(CLEAR, TOKEN, TIME + 60, Os::Unix).is_some());
    assert!(authenticate(CLEAR, TOKEN, TIME - 61, Os::Unix).is_none());
    assert!(authenticate(CLEAR, TOKEN, TIME + 61, Os::Unix).is_none());
    assert!(authenticate(CLEAR, "other-token", TIME, Os::Unix).is_none());
    let mut flipped = CLEAR.to_vec();
    let last = flipped.len() - 1;
    flipped[last] = b'0';
    assert!(authenticate(&flipped, TOKEN, TIME, Os::Unix).is_none());
    // Two bytes off by the same bit: their differences must not cancel out.
    let mut twice = CLEAR.to_vec();
    twice[last] ^= 1;
    twice[last - 1] ^= 1;
    assert!(authenticate(&twice, TOKEN, TIME, Os::Unix).is_none());
    // §Examples, invalid reports: no mac, mac not last, no time, a time far away.
    let fields = "pid=74877:time=1795543200:argv=bnZpbQ==";
    assert!(authenticate(fields.as_bytes(), TOKEN, TIME, Os::Unix).is_none());
    let first = format!("mac={}:{fields}", mac(fields.as_bytes(), TOKEN));
    assert!(authenticate(first.as_bytes(), TOKEN, TIME, Os::Unix).is_none());
    let no_time = "pid=74877:argv=bnZpbQ==";
    let no_time = format!("{no_time}:mac={}", mac(no_time.as_bytes(), TOKEN));
    assert!(authenticate(no_time.as_bytes(), TOKEN, TIME, Os::Unix).is_none());
    let old = "pid=74877:time=1000000000:argv=bnZpbQ==";
    let old = format!("{old}:mac={}", mac(old.as_bytes(), TOKEN));
    assert!(authenticate(old.as_bytes(), TOKEN, TIME, Os::Unix).is_none());
    assert!(
        parse("clear=1:time=99999999999999999999999").is_none(),
        "a time too large to hold"
    );
    assert!(parse("clear=1:pid=6").is_none(), "two owners");
    assert!(parse("clear=1:time=1").is_none(), "two times");
    let zero = "pid=0:time=1795543200:clear=1";
    let zero = format!("{zero}:mac={}", mac(zero.as_bytes(), TOKEN));
    assert!(
        authenticate(zero.as_bytes(), TOKEN, TIME, Os::Unix).is_none(),
        "no usable pid"
    );
}

#[test]
fn a_sequence_over_the_limit_is_ignored_and_one_at_it_is_read() {
    let base = "argv=Yg:x=";
    let fill = |n: usize| parse(&format!("{base}{}", "a".repeat(n)));
    let empty = format!("pid=5:time={TIME}:{base}:mac=").len() + 64;
    // The whole sequence counts: `ESC ] 7577 ;` (7 bytes) and the longer terminator `ESC \` (2).
    let room = LIMIT - 9 - empty;
    assert!(fill(room).unwrap().action.is_some());
    assert!(fill(room + 1).is_none());
}

#[test]
fn authenticated_malformed_reports_are_rejected() {
    for bad in [
        "argv=Yg==:argv=Yg==",
        "argv=Yg==:clear=1",
        "argv=Yg==:need=later",
        "argv=Yg==:Tag=x",
        "argv=Yg==:unknown=!",
        "argv=Yg==:need=",
        "argv=Yg==:=x",
        "argv=Yg==:novalue",
        "argv=Yg=",
        "argv=YWJjZ=",
        "argv=Y=",
        "argv=Yh==",
        "argv=Yh",
        "argv=Yg===",
        "argv=Y",
        "argv=Yg==,wqA=,AA==",
        "argv=Yg==,f4A=",
        "argv=Yg==,woA=",
        "argv=",
        "argv=Li9h",
        "argv=LWE=",
        "argv=Lg==",
        "argv=Li4=",
        "argv=Yg==:cwd=cmVs",
        "argv=bnZpbQ==:cwd=cHJvamVjdA==",
        "argv=Li9ydW4uc2g=",
        "clear=0",
        "argv=Yg==:clear=0",
        "clear=11",
        "",
    ] {
        assert_eq!(parse(bad).unwrap().action, None, "{bad}");
    }
}

#[test]
fn padding_is_optional_empty_elements_count_and_unknown_keys_are_skipped() {
    assert_eq!(
        parse("argv=Yg,LA==,:unused=abc").unwrap().action,
        set(&["b", ",", ""], None)
    );
    assert_eq!(parse("argv=Yg==:need=argv,cwd").unwrap().action, set(&["b"], None));
    assert_eq!(parse("argv=YWJj").unwrap().action, set(&["abc"], None));
    assert_eq!(parse("argv=YWI").unwrap().action, set(&["ab"], None));
    let args = format!("argv=Yg{}", ",YQ".repeat(MAX_ARGS - 1));
    assert!(parse(&args).unwrap().action.is_some());
    assert_eq!(parse(&format!("{args},YQ")).unwrap().action, None);
}

#[test]
fn commands_and_paths_follow_each_system() {
    for (program, unix, windows) in [
        ("nvim", true, true),
        ("/usr/bin/nvim", true, false),
        (r"C:\bin\omp.exe", true, true),
        ("C:/bin/omp.exe", false, true),
        (r"\\server\share\omp.exe", true, true),
        (r"\bin\omp", true, false),
        ("C:omp", true, false),
        ("./run", false, false),
        ("bin/run", false, false),
        ("-x", false, false),
        ("", false, false),
        (".", false, false),
        ("..", false, false),
    ] {
        assert_eq!(command(program, Os::Unix), unix, "{program} on Unix");
        assert_eq!(command(program, Os::Windows), windows, "{program} on Windows");
    }
    assert!(!absolute("/C:/x", Os::Windows));
    assert!(!absolute("/code", Os::Windows));
    assert!(!absolute("C:", Os::Windows));
    let cwd = zookeepr_proto::base64::encode(br"C:\work");
    let program = zookeepr_proto::base64::encode(b"omp");
    assert_eq!(
        signed(&format!("argv={program}:cwd={cwd}"), Os::Windows)
            .unwrap()
            .action,
        set(&["omp"], Some(r"C:\work"))
    );
    assert_eq!(
        signed(&format!("argv={program}:cwd={cwd}"), Os::Unix).unwrap().action,
        None
    );
}

#[test]
fn tokens_are_32_hex_digits() {
    let token = token([0xab; 16]);
    assert_eq!(token, "ab".repeat(16));
    assert_eq!(super::token([0; 16]).len(), 32);
}
