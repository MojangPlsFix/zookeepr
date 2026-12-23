//! The write debouncer beyond its AC timing: deadlines, synchronous commits, flushes and retries after
//! failed publications.

use super::*;

#[test]
fn later_changes_do_not_extend_the_deadline() {
    let (fs, clock, e) = setup();
    let w = Waiting::new(e);
    w.change(bytes(&["a"]));
    clock.advance_ms(DEBOUNCE_MS - 1);
    w.change(bytes(&["b"]));
    assert_eq!(w.writer.wait_ms(), Some(1));
    assert!(!w.poll());
    clock.advance_ms(1);
    assert!(w.poll());
    assert_eq!(fs.get(&file()), Some(bytes(&["b"])));
}

#[test]
fn a_synchronous_commit_supersedes_pending_cosmetic_bytes() {
    let (fs, clock, e) = setup();
    let w = Waiting::new(e);
    w.change(bytes(&["cosmetic"]));
    w.writer.commit(&bytes(&["committed"])).expect("commit");
    assert_eq!(fs.get(&file()), Some(bytes(&["committed"])));
    assert_eq!(w.writer.wait_ms(), None);
    clock.advance_ms(1000);
    assert!(!w.poll());
    assert_eq!(publications(&fs), 1);
    assert_eq!(fs.get(&file()), Some(bytes(&["committed"])));
}

#[test]
fn flush_publishes_pending_bytes_once() {
    let (fs, _clock, e) = setup();
    let w = Waiting::new(e);
    w.flush().expect("nothing pending");
    assert!(fs.log().is_empty());
    w.change(bytes(&["x"]));
    w.flush().expect("flush");
    assert_eq!(fs.get(&file()), Some(bytes(&["x"])));
    w.flush().expect("nothing pending");
    assert_eq!(publications(&fs), 1);
}

#[test]
fn failed_background_publication_is_retried_after_another_window() {
    let (fs, clock, e) = setup();
    fs.put(&file(), &bytes(&["old"]));
    let w = Waiting::new(e);
    w.change(bytes(&["new"]));
    fs.fault_at(FaultPoint::AfterTmp, FaultKind::Error);
    clock.advance_ms(DEBOUNCE_MS);
    assert_eq!(w.fire().unwrap().unwrap_err().stage, Stage::Temp);
    assert_eq!(fs.get(&file()), Some(bytes(&["old"])));
    assert_eq!(w.writer.wait_ms(), Some(DEBOUNCE_MS));
    fs.reboot();
    clock.advance_ms(DEBOUNCE_MS);
    assert!(w.poll());
    assert_eq!(fs.get(&file()), Some(bytes(&["new"])));
}

#[test]
fn failed_flush_keeps_the_bytes_for_a_retry() {
    let (fs, _clock, e) = setup();
    let w = Waiting::new(e);
    w.change(bytes(&["x"]));
    fs.fault_at(FaultPoint::AfterTmp, FaultKind::Error);
    assert!(w.flush().is_err());
    fs.reboot();
    w.flush().expect("retry");
    assert_eq!(fs.get(&file()), Some(bytes(&["x"])));
}

/// Whatever fails, the file follows: a commit that fails leaves the wait there was, and one that fails after its bytes
/// are in the file starts one, since the caller keeps the state before them.
#[test]
fn a_failed_commit_leaves_a_deadline_while_the_file_may_be_behind() {
    for (point, waits, left) in [
        (FaultPoint::AfterTmp, false, None),
        (FaultPoint::AfterTmp, true, Some(100)),
        (FaultPoint::BeforeDirSync, false, Some(DEBOUNCE_MS)),
        (FaultPoint::BeforeDirSync, true, Some(100)),
    ] {
        let (fs, clock, e) = setup();
        let w = Waiting::new(e);
        *w.state.borrow_mut() = bytes(&["kept"]);
        if waits {
            w.change(bytes(&["kept"]));
            clock.advance_ms(DEBOUNCE_MS - 100);
        }
        fs.fault_at(point, FaultKind::Error);
        assert!(w.writer.commit(&bytes(&["refused"])).is_err());
        assert_eq!(w.writer.wait_ms(), left, "{point:?} {waits}");
        fs.reboot();
        clock.advance_ms(DEBOUNCE_MS);
        assert_eq!(w.poll(), left.is_some());
        assert_eq!(fs.get(&file()), left.map(|_| bytes(&["kept"])));
        assert_eq!(w.writer.wait_ms(), None);
    }
}

#[test]
fn a_state_taken_but_not_written_is_due_again() {
    let (fs, clock, e) = setup();
    let w = Waiting::new(e);
    w.change(bytes(&["x"]));
    clock.advance_ms(DEBOUNCE_MS);
    drop(w.writer.take_due(|| Ok(bytes(&["x"]))));
    assert_eq!(w.writer.wait_ms(), Some(DEBOUNCE_MS));
    clock.advance_ms(DEBOUNCE_MS);
    let broken = || Err(serde::ser::Error::custom("no bytes"));
    assert!(w.writer.take_due(broken).unwrap().is_err());
    assert_eq!(w.writer.wait_ms(), Some(DEBOUNCE_MS));
    assert!(w.writer.flush(broken).is_err());
    w.flush().unwrap();
    assert_eq!((fs.get(&file()), w.writer.wait_ms()), (Some(bytes(&["x"])), None));
}
