//! M4.Q6 pure rules of the credential watch and auth hold.

use std::time::Duration;
use zookeepr::usage::creds::{
    AUTH_STRIKES, BACKOFF_BASE_MS, BACKOFF_MAX_MS, Fingerprinter, Gate, Guard, Outcome, Signature, Trigger, Watch,
    backoff_ms, token_usable,
};

const T0: i64 = 1_000_000;
fn fpr() -> Fingerprinter {
    Fingerprinter::new([7; 32])
}
fn sig(len: u64, mtime_ms: i64) -> Option<Signature> {
    Some(Signature { len, mtime_ms })
}
fn auth() -> Outcome {
    Outcome::Auth { retry_after: None }
}
fn transient() -> Outcome {
    Outcome::Transient { retry_after: None }
}

#[test]
fn watch_baseline_then_changes() {
    let mut w = Watch::new();
    assert!(!w.observe(sig(10, 5)), "first observation is a baseline");
    assert!(!w.observe(sig(10, 5)));
    assert!(w.observe(sig(11, 5)), "length");
    assert!(w.observe(sig(11, 6)), "mtime");
    assert!(w.observe(None), "deleted");
    assert!(!w.observe(None));
    assert!(w.observe(sig(11, 6)), "created");
    let mut absent = Watch::new();
    assert!(!absent.observe(None), "absent at first is a baseline too");
}

#[test]
fn expiry_checks() {
    assert!(token_usable(None, T0, 0));
    assert!(token_usable(Some(T0 + 1), T0, 0));
    assert!(!token_usable(Some(T0), T0, 0));
    assert!(!token_usable(Some(T0 - 1), T0, 0));
    assert!(token_usable(Some(T0 + 60_001), T0, 60_000));
    assert!(!token_usable(Some(T0 + 60_000), T0, 60_000));
    assert!(!token_usable(Some(i64::MIN), i64::MAX, 60_000));
    assert!(!token_usable(Some(i64::MAX), i64::MAX, 60_000));
}

#[test]
fn fingerprint_is_keyed_and_stable() {
    let a = fpr().fingerprint("tok");
    assert_eq!(a, fpr().fingerprint("tok"));
    assert_ne!(a, fpr().fingerprint("tok2"));
    assert_ne!(a, Fingerprinter::new([8; 32]).fingerprint("tok"));
    assert_eq!(format!("{a:?}"), "TokenFp(..)");
}

#[test]
fn backoff_doubles_to_the_cap() {
    assert_eq!(BACKOFF_BASE_MS, 30_000);
    assert_eq!(BACKOFF_MAX_MS, 900_000);
    let got: Vec<i64> = (0..8).map(backoff_ms).collect();
    assert_eq!(got, [0, 30_000, 60_000, 120_000, 240_000, 480_000, 900_000, 900_000]);
    assert_eq!(backoff_ms(u32::MAX), 900_000);
}

#[test]
fn transient_failures_back_off_for_auto_only() {
    let f = fpr().fingerprint("t");
    let mut g = Guard::new();
    assert_eq!(g.admit(f, Trigger::Auto, T0), Gate::Send);
    g.record(f, transient(), T0);
    assert_eq!(
        g.admit(f, Trigger::Auto, T0 + 29_999),
        Gate::Backoff { until_ms: T0 + 30_000 }
    );
    assert_eq!(g.admit(f, Trigger::Auto, T0 + 30_000), Gate::Send);
    assert_eq!(
        g.admit(f, Trigger::Manual, T0 + 1),
        Gate::Send,
        "manual ignores the backoff"
    );
    g.record(f, transient(), T0 + 30_000);
    assert_eq!(
        g.admit(f, Trigger::Auto, T0 + 89_999),
        Gate::Backoff { until_ms: T0 + 90_000 }
    );
    assert_eq!(g.next_auto_ms(), Some(T0 + 90_000));
    g.record(f, Outcome::Success, T0 + 90_000);
    assert_eq!(g.next_auto_ms(), None);
    assert_eq!(g.admit(f, Trigger::Auto, T0 + 90_001), Gate::Send);
    g.record(f, transient(), T0 + 100_000);
    assert_eq!(
        g.admit(f, Trigger::Auto, T0 + 129_999),
        Gate::Backoff { until_ms: T0 + 130_000 },
        "streak restarted"
    );
    assert_eq!(g.strikes(), 0);
}

#[test]
fn retry_after_binds_auto_and_manual() {
    let f = fpr().fingerprint("t");
    let mut g = Guard::new();
    let ra = Some(Duration::from_secs(300));
    g.record(f, Outcome::Transient { retry_after: ra }, T0);
    let until = T0 + 300_000;
    assert_eq!(
        g.admit(f, Trigger::Auto, T0 + 299_999),
        Gate::RetryAfter { until_ms: until }
    );
    assert_eq!(
        g.admit(f, Trigger::Manual, T0 + 299_999),
        Gate::RetryAfter { until_ms: until }
    );
    assert_eq!(g.admit(f, Trigger::Auto, until), Gate::Send);
    assert_eq!(g.admit(f, Trigger::Manual, until), Gate::Send);
    // a shorter later Retry-After never shortens the bound
    g.record(
        f,
        Outcome::Transient {
            retry_after: Some(Duration::from_secs(1)),
        },
        T0 + 1000,
    );
    assert_eq!(
        g.admit(f, Trigger::Manual, until - 1),
        Gate::RetryAfter { until_ms: until }
    );
    assert_eq!(g.next_auto_ms(), Some(until));
    // backoff longer than Retry-After wins for auto
    let mut h = Guard::new();
    for i in 0..6 {
        h.record(
            f,
            Outcome::Transient {
                retry_after: Some(Duration::from_secs(1)),
            },
            T0 + i,
        );
    }
    assert_eq!(h.next_auto_ms(), Some(T0 + 5 + 900_000));
}

#[test]
fn three_auth_strikes_hold_the_token() {
    assert_eq!(AUTH_STRIKES, 3);
    let f = fpr().fingerprint("t");
    let mut g = Guard::new();
    let mut now = T0;
    for n in 1..=2 {
        g.record(f, auth(), now);
        assert_eq!(g.strikes(), n);
        assert!(!g.held());
        now += 20 * 60_000;
        assert_eq!(g.admit(f, Trigger::Auto, now), Gate::Send);
    }
    g.record(f, auth(), now);
    assert!(g.held());
    assert_eq!(g.strikes(), 3);
    now += 20 * 60_000;
    assert_eq!(g.admit(f, Trigger::Auto, now), Gate::Held);
    assert_eq!(g.admit(f, Trigger::Auto, now + 1), Gate::Held);
}

#[test]
fn held_token_gets_one_manual_retry() {
    let f = fpr().fingerprint("t");
    let mut g = Guard::new();
    for _ in 0..3 {
        g.record(f, auth(), T0);
    }
    let later = T0 + 3_600_000;
    assert_eq!(g.admit(f, Trigger::Manual, later), Gate::Send);
    assert_eq!(
        g.admit(f, Trigger::Manual, later),
        Gate::Held,
        "the retry is spent at admission"
    );
    g.record(f, auth(), later);
    assert!(g.held());
    assert_eq!(g.admit(f, Trigger::Manual, later + 1), Gate::Held);
    assert_eq!(g.admit(f, Trigger::Auto, later + 1), Gate::Held);
}

#[test]
fn held_token_manual_retry_honours_retry_after() {
    let f = fpr().fingerprint("t");
    let mut g = Guard::new();
    g.record(
        f,
        Outcome::Auth {
            retry_after: Some(Duration::from_secs(60)),
        },
        T0,
    );
    g.record(f, auth(), T0);
    g.record(f, auth(), T0);
    assert_eq!(
        g.admit(f, Trigger::Manual, T0 + 59_999),
        Gate::RetryAfter { until_ms: T0 + 60_000 }
    );
    assert_eq!(
        g.admit(f, Trigger::Manual, T0 + 60_000),
        Gate::Send,
        "waiting did not spend the retry"
    );
}

#[test]
fn a_new_token_clears_the_hold_and_strikes() {
    let (a, b) = (fpr().fingerprint("a"), fpr().fingerprint("b"));
    let mut g = Guard::new();
    for _ in 0..3 {
        g.record(a, auth(), T0);
    }
    let later = T0 + 3_600_000;
    assert_eq!(g.admit(b, Trigger::Auto, later), Gate::Send);
    assert!(!g.held());
    assert_eq!(g.strikes(), 0);
    // the old token is no longer remembered as held
    assert_eq!(g.admit(a, Trigger::Auto, later), Gate::Send);
}

#[test]
fn strikes_restart_when_the_token_changes_between_failures() {
    let (a, b) = (fpr().fingerprint("a"), fpr().fingerprint("b"));
    let mut g = Guard::new();
    g.record(a, auth(), T0);
    g.record(a, auth(), T0);
    g.record(b, auth(), T0);
    assert_eq!(g.strikes(), 1);
    assert!(!g.held());
    g.record(b, auth(), T0);
    g.record(b, auth(), T0);
    assert!(g.held());
}

#[test]
fn success_and_invalidate_reset_everything() {
    let f = fpr().fingerprint("t");
    let mut g = Guard::new();
    for _ in 0..3 {
        g.record(
            f,
            Outcome::Auth {
                retry_after: Some(Duration::from_secs(5)),
            },
            T0,
        );
    }
    g.invalidate();
    assert_eq!(g, Guard::new());
    assert_eq!(g.admit(f, Trigger::Auto, T0), Gate::Send);
    g.record(f, auth(), T0);
    g.record(f, Outcome::Success, T0 + 1);
    assert_eq!(g, Guard::new());
}

#[test]
fn transient_failures_do_not_reset_or_add_strikes() {
    let f = fpr().fingerprint("t");
    let mut g = Guard::new();
    g.record(f, auth(), T0);
    g.record(f, transient(), T0);
    g.record(f, auth(), T0);
    assert_eq!(g.strikes(), 2);
    g.record(f, auth(), T0);
    assert!(g.held());
}

#[test]
fn no_retry_outcome_blocks_auto_until_invalidated() {
    let f = fpr().fingerprint("t");
    let mut g = Guard::new();
    g.record(f, Outcome::NoRetry, T0);
    assert_eq!(g.admit(f, Trigger::Auto, T0 + 10_000_000), Gate::NoRetry);
    assert_eq!(g.admit(f, Trigger::Manual, T0), Gate::Send);
    assert_eq!(g.next_auto_ms(), None);
    g.invalidate();
    assert_eq!(g.admit(f, Trigger::Auto, T0), Gate::Send);
}

#[test]
fn restored_guard_continues_the_streak_and_keeps_retry_after() {
    let f = fpr().fingerprint("t");
    let mut g = Guard::restored(3, T0 + 120_000);
    assert_eq!(g.streak(), 3);
    assert_eq!(g.retry_after_until_ms(), Some(T0 + 120_000));
    assert_eq!(
        g.admit(f, Trigger::Manual, T0),
        Gate::RetryAfter { until_ms: T0 + 120_000 }
    );
    assert_eq!(g.admit(f, Trigger::Auto, T0 + 120_000), Gate::Send);
    g.record(f, transient(), T0 + 120_000);
    assert_eq!(g.streak(), 4, "the next step continues from the saved streak");
    assert_eq!(g.next_auto_ms(), Some(T0 + 120_000 + backoff_ms(4)));
    assert_eq!(Guard::restored(0, 0), Guard::new());
}

#[test]
fn retry_after_getter_is_none_until_one_is_recorded() {
    let f = fpr().fingerprint("t");
    let mut g = Guard::new();
    assert_eq!(g.retry_after_until_ms(), None);
    g.record(f, transient(), T0);
    assert_eq!(g.retry_after_until_ms(), None, "a backoff is not a Retry-After");
    g.record(
        f,
        Outcome::Transient {
            retry_after: Some(Duration::from_secs(60)),
        },
        T0,
    );
    assert_eq!(g.retry_after_until_ms(), Some(T0 + 60_000));
}
