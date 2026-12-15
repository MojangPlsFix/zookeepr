//! The write debouncer beyond its AC timing: deadlines, synchronous commits, flushes, retries after failed
//! publications, and the flusher thread.

use super::*;

#[test]
fn later_changes_do_not_extend_the_deadline() {
    let (fs, clock, e) = setup();
    let w = Writer::new(e, file());
    w.schedule(bytes(&["a"]));
    clock.advance_ms(DEBOUNCE_MS - 1);
    w.schedule(bytes(&["b"]));
    assert_eq!(w.wait_ms(), Some(1));
    assert!(!w.poll());
    clock.advance_ms(1);
    assert!(w.poll());
    assert_eq!(fs.get(&file()), Some(bytes(&["b"])));
}

#[test]
fn a_synchronous_commit_supersedes_pending_cosmetic_bytes() {
    let (fs, clock, e) = setup();
    let w = Writer::new(e, file());
    w.schedule(bytes(&["cosmetic"]));
    w.commit(&bytes(&["committed"])).expect("commit");
    assert_eq!(fs.get(&file()), Some(bytes(&["committed"])));
    assert_eq!(w.wait_ms(), None);
    clock.advance_ms(1000);
    assert!(!w.poll());
    assert_eq!(publications(&fs), 1);
    assert_eq!(fs.get(&file()), Some(bytes(&["committed"])));
}

#[test]
fn flush_publishes_pending_bytes_once() {
    let (fs, _clock, e) = setup();
    let w = Writer::new(e, file());
    w.flush().expect("nothing pending");
    assert!(fs.log().is_empty());
    w.schedule(bytes(&["x"]));
    w.shutdown().expect("flush");
    assert_eq!(fs.get(&file()), Some(bytes(&["x"])));
    w.flush().expect("nothing pending");
    assert_eq!(publications(&fs), 1);
}

#[test]
fn failed_background_publication_is_retried_after_another_window() {
    let (fs, clock, e) = setup();
    fs.put(&file(), &bytes(&["old"]));
    let w = Writer::new(e, file());
    w.schedule(bytes(&["new"]));
    fs.fault_at(FaultPoint::AfterTmp, FaultKind::Error);
    clock.advance_ms(DEBOUNCE_MS);
    assert!(!w.poll());
    assert_eq!(w.take_background_error().map(|e| e.stage), Some(Stage::Temp));
    assert!(w.take_background_error().is_none());
    assert_eq!(fs.get(&file()), Some(bytes(&["old"])));
    assert_eq!(w.wait_ms(), Some(DEBOUNCE_MS));
    fs.reboot();
    clock.advance_ms(DEBOUNCE_MS);
    assert!(w.poll());
    assert_eq!(fs.get(&file()), Some(bytes(&["new"])));
}

#[test]
fn failed_flush_keeps_the_bytes_for_a_retry() {
    let (fs, _clock, e) = setup();
    let w = Writer::new(e, file());
    w.schedule(bytes(&["x"]));
    fs.fault_at(FaultPoint::AfterTmp, FaultKind::Error);
    assert!(w.flush().is_err());
    fs.reboot();
    w.flush().expect("retry");
    assert_eq!(fs.get(&file()), Some(bytes(&["x"])));
}

// ---- AC-PERSIST-17 ----

#[test]
fn debouncer_reports_whether_a_change_is_pending() {
    let mut d = Debouncer::new();
    assert!(!d.is_pending());
    d.mark(5);
    assert!(d.is_pending());
    d.clear();
    assert!(!d.is_pending());
}

#[test]
fn the_flusher_thread_publishes_debounced_writes_without_a_flush() {
    use std::time::{Duration, Instant};
    let (fs, clock, e) = setup();
    let w = Writer::new(e, file());
    let flusher = w.run_flusher().expect("spawn");
    w.schedule(bytes(&["cosmetic"]));
    assert!(!fs.exists(&file()), "published before the debounce window");
    clock.advance_ms(DEBOUNCE_MS);
    let start = Instant::now();
    // Each iteration re-notifies the flusher (a no-op for the data) and waits a bounded step.
    while !fs.exists(&file()) && start.elapsed() < Duration::from_secs(5) {
        w.schedule(bytes(&["cosmetic"]));
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(fs.get(&file()), Some(bytes(&["cosmetic"])));
    w.shutdown().expect("shutdown");
    flusher.join().expect("flusher exits");
}
