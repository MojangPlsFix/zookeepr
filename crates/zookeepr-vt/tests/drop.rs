//! Drop safety: repeated create/write/free leaks neither libghostty memory nor hook state. Its own test binary so
//! the RSS figures see no other test's allocations.
// RSS comes from `/proc/self/status`, so this binary is Linux-only.
#![cfg(target_os = "linux")]

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use zookeepr_vt::{Hooks, Terminal};

/// Resident set size in KiB.
fn rss_kib() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find(|l| l.starts_with("VmRSS:")).unwrap();
    line.split_whitespace().nth(1).unwrap().parse().unwrap()
}

/// A terminal with hooks that share `seen`, fed output that fires them and fills scrollback.
fn cycle(seen: &Arc<AtomicUsize>) {
    let (a, b, c) = (seen.clone(), seen.clone(), seen.clone());
    let hooks = Hooks::new()
        .on_write_pty(move |_| {
            a.fetch_add(1, Ordering::Relaxed);
        })
        .on_title(move |_| {
            b.fetch_add(1, Ordering::Relaxed);
        })
        .on_unknown_osc(move |_| {
            c.fetch_add(1, Ordering::Relaxed);
        });
    let mut t = Terminal::new(80, 24, hooks).unwrap();
    t.write(b"\x1b[c\x1b]2;title\x1b\\\x1b]7577;x\x1b\\");
    for _ in 0..200 {
        t.write(b"\x1b[31mhello \xe6\x97\xa5\xe6\x9c\xac\x1b[0m world\r\n");
    }
    t.resize(100, 30, 8, 16).unwrap();
    t.write(b"\x1b[?1049h\x1b[2Jalt");
}

#[test]
fn repeated_create_free_releases_everything() {
    let seen = Arc::new(AtomicUsize::new(0));
    for _ in 0..200 {
        cycle(&seen);
    }
    let before = rss_kib();
    for _ in 0..2000 {
        cycle(&seen);
    }
    let grown = rss_kib().saturating_sub(before);
    assert_eq!(seen.load(Ordering::Relaxed), 2200 * 3, "every hook ran in every cycle");
    // Every closure (and its Arc clone) was dropped with its terminal.
    assert_eq!(Arc::strong_count(&seen), 1);
    // One leaked terminal holds hundreds of KiB of pages; 2000 of them would be hundreds of MiB.
    assert!(grown < 16 * 1024, "RSS grew {grown} KiB over 2000 terminals");

    // A terminal unwinding out of a panicking hook still frees everything.
    for _ in 0..100 {
        let held = seen.clone();
        let mut t = Terminal::new(
            80,
            24,
            Hooks::new().on_write_pty(move |_| {
                let _keep = &held;
                panic!("boom");
            }),
        )
        .unwrap();
        assert!(catch_unwind(AssertUnwindSafe(|| t.write(b"\x1b[c"))).is_err());
    }
    assert_eq!(Arc::strong_count(&seen), 1);

    // A failed creation drops the hooks it was given.
    let held = seen.clone();
    let made = Terminal::new(0, 0, Hooks::new().on_reset(move || drop(held.clone())));
    assert!(made.is_err());
    assert_eq!(Arc::strong_count(&seen), 1);
}
