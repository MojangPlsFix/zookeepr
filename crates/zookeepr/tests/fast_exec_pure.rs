//! M1.D10 pure decisions: output cap, truncation marker, permit gate, poll schedule, request builder.

use std::time::Duration;
use zookeepr::exec::cap::{Capped, marker};
use zookeepr::exec::plan::{Gate, Poll, TICK, has_program, poll};
use zookeepr::exec::{DEFAULT_MAX_OUTPUT, DEFAULT_TIMEOUT, ExecError, ExecRequest};

#[test]
fn capped_keeps_prefix_and_counts_dropped() {
    let mut c = Capped::new(5);
    c.push(b"abc");
    assert!(!c.truncated());
    assert_eq!(c.text(), "abc");
    c.push(b"defgh");
    assert_eq!((c.stored(), c.dropped()), (5, 3));
    assert!(c.truncated());
    assert_eq!(c.text(), format!("abcde{}", marker(3)));
    c.push(b"xy");
    assert_eq!((c.stored(), c.dropped()), (5, 5));
}

#[test]
fn capped_exact_fit_is_not_truncated() {
    let mut c = Capped::new(3);
    c.push(b"abc");
    assert!(!c.truncated());
    assert_eq!(c.text(), "abc");
}

#[test]
fn capped_zero_cap_drops_everything() {
    let mut c = Capped::new(0);
    c.push(b"abc");
    assert_eq!((c.stored(), c.dropped()), (0, 3));
    assert_eq!(c.text(), marker(3));
}

#[test]
fn capped_cut_inside_utf8_is_lossy_not_a_panic() {
    let mut c = Capped::new(1);
    c.push("é".as_bytes());
    assert!(c.text().starts_with('\u{FFFD}'));
    assert!(c.truncated());
}

#[test]
fn marker_names_the_dropped_count() {
    assert_eq!(marker(42), "\n[truncated: 42 bytes dropped]");
}

#[test]
fn gate_admits_up_to_limit_then_refuses() {
    let mut g = Gate::new(2);
    assert!(g.try_acquire());
    assert!(g.try_acquire());
    assert!(!g.try_acquire());
    assert_eq!(g.in_use(), 2);
    g.release();
    assert_eq!(g.in_use(), 1);
    assert!(g.try_acquire());
}

#[test]
fn gate_release_without_permit_stays_at_zero() {
    let mut g = Gate::new(1);
    g.release();
    assert_eq!(g.in_use(), 0);
    assert!(g.try_acquire());
    assert!(!g.try_acquire());
}

#[test]
fn gate_zero_limit_never_admits() {
    assert!(!Gate::new(0).try_acquire());
}

#[test]
fn poll_sleeps_a_tick_then_times_out_at_the_deadline() {
    let t = Duration::from_secs(1);
    assert_eq!(poll(Duration::ZERO, t), Poll::Sleep(TICK));
    assert_eq!(
        poll(Duration::from_millis(997), t),
        Poll::Sleep(Duration::from_millis(3))
    );
    assert_eq!(
        poll(Duration::from_millis(999), t),
        Poll::Sleep(Duration::from_millis(1))
    );
    assert_eq!(poll(t, t), Poll::TimedOut);
    assert_eq!(poll(Duration::from_secs(2), t), Poll::TimedOut);
    assert_eq!(poll(Duration::ZERO, Duration::ZERO), Poll::TimedOut);
}

#[test]
fn has_program_needs_a_nonempty_first_arg() {
    assert!(!has_program(&[]));
    assert!(!has_program(&[String::new(), "x".into()]));
    assert!(has_program(&["git".into()]));
}

#[test]
fn request_builder_sets_every_field() {
    let r = ExecRequest::new(["git", "status"]);
    assert_eq!(r.argv, ["git", "status"]);
    assert_eq!((r.timeout, r.max_output), (DEFAULT_TIMEOUT, DEFAULT_MAX_OUTPUT));
    assert_eq!(DEFAULT_MAX_OUTPUT, 1_048_576);
    assert!(r.cwd.is_none() && r.stdin.is_none() && r.env.is_empty());
    let r = r
        .cwd("/tmp")
        .stdin("in")
        .timeout(Duration::from_secs(1))
        .max_output(7)
        .env("A", "1")
        .env("B", "2");
    assert_eq!(
        r.env,
        [("A".to_owned(), "1".to_owned()), ("B".to_owned(), "2".to_owned())]
    );
    assert_eq!(r.cwd.as_deref(), Some(std::path::Path::new("/tmp")));
    assert_eq!(r.stdin.as_deref(), Some(&b"in"[..]));
    assert_eq!((r.timeout, r.max_output), (Duration::from_secs(1), 7));
}

#[test]
fn errors_render_distinct_messages() {
    let msgs: Vec<String> = [
        ExecError::NoProgram,
        ExecError::Spawn("x".into()),
        ExecError::Timeout,
        ExecError::Io("x".into()),
        ExecError::Pool("x".into()),
    ]
    .iter()
    .map(ToString::to_string)
    .collect();
    for (i, a) in msgs.iter().enumerate() {
        assert!(!a.is_empty());
        for b in &msgs[i + 1..] {
            assert_ne!(a, b);
        }
    }
}
