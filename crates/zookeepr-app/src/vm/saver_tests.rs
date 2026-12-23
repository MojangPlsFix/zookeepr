use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use super::*;
use crate::vm::ui_state::tests::{Fs, NOW, PID, dir};
use crate::vm::ui_state::{FaultPoint, UiFs, UiState, UiStore, WindowGeometry};

const FILE: &str = "ui.json";

fn saver(fs: &Fs) -> Saver<UiState> {
    Saver::new(UiStore::new(Box::new(fs.clone()), &dir(), PID))
}

fn doc(width: u32) -> UiState {
    UiState {
        window: Some(WindowGeometry {
            x: 0,
            y: 0,
            w: width,
            h: 1,
            maximized: false,
        }),
        ..UiState::default()
    }
}

fn on_disk(fs: &Fs) -> Option<u32> {
    let state: UiState = serde_json::from_slice(&fs.get(FILE)?).expect("whole");
    state.window.map(|window| window.w)
}

#[test]
fn only_the_newest_document_is_written_and_once() {
    let fs = Fs::default();
    let saver = saver(&fs);
    saver.write().expect("nothing to write");
    assert_eq!(fs.take_ops(), Vec::<String>::new());
    saver.put(doc(1), NOW);
    saver.put(doc(2), NOW);
    // Whoever writes, a clone on another thread too.
    let other = saver.clone();
    thread::spawn(move || other.write().expect("write"))
        .join()
        .expect("thread");
    assert_eq!((on_disk(&fs), fs.get("ui.json.bak")), (Some(2), None));
    fs.take_ops();
    saver.write().expect("nothing left");
    assert_eq!(fs.take_ops(), Vec::<String>::new());
}

#[test]
fn a_document_that_was_not_written_waits_for_the_next_write() {
    let fs = Fs::default();
    let saver = saver(&fs);
    fs.0.fail_at.set(Some(FaultPoint::AfterTmp));
    saver.put(doc(1), NOW);
    assert!(!saver.failed(), "not tried yet");
    assert_eq!(saver.write().expect_err("fault").stage, Stage::Temp);
    assert!(saver.failed());
    fs.revive();
    saver.write().expect("written now");
    assert_eq!(on_disk(&fs), Some(1));
    assert!(!saver.failed());
}

/// A file of a newer build is left alone, and its document is not kept for it.
#[test]
fn a_refused_document_is_dropped() {
    let fs = Fs::default();
    fs.put(FILE, br#"{"version":99}"#);
    let mut store = UiStore::new(Box::new(fs.clone()), &dir(), PID);
    store.load(NOW);
    let saver = Saver::new(store);
    saver.put(doc(1), NOW);
    assert_eq!(saver.write().expect_err("refused").stage, Stage::Blocked);
    assert!(!saver.failed());
    assert_eq!(fs.get(FILE).as_deref(), Some(&br#"{"version":99}"#[..]));
}

/// A disk whose first write stands still until told to go on, or to fail; it counts the writes at work.
struct Slow {
    fs: Fs,
    entered: Sender<()>,
    go_on: Mutex<Receiver<io::Result<()>>>,
    writes: AtomicUsize,
    at_work: AtomicUsize,
}

impl UiFs for Slow {
    fn read(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        self.fs.read(path)
    }
    fn create_dir_all(&self, dir: &Path) -> io::Result<()> {
        assert_eq!(
            self.at_work.fetch_add(1, Ordering::SeqCst),
            0,
            "two writers of one file"
        );
        if self.writes.fetch_add(1, Ordering::SeqCst) == 0 {
            self.entered.send(()).expect("the test waits");
            let told = lock(&self.go_on).recv().expect("the test tells");
            if told.is_err() {
                self.at_work.fetch_sub(1, Ordering::SeqCst);
                return told;
            }
        }
        self.fs.create_dir_all(dir)
    }
    fn create_new_synced(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.fs.create_new_synced(path, bytes)
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.fs.rename(from, to)
    }
    fn rename_noreplace(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.fs.rename_noreplace(from, to)
    }
    fn sync_dir(&self, dir: &Path) -> io::Result<()> {
        self.at_work.fetch_sub(1, Ordering::SeqCst);
        self.fs.sync_dir(dir)
    }
    fn remove(&self, path: &Path) -> io::Result<()> {
        self.fs.remove(path)
    }
    fn checkpoint(&self, point: FaultPoint) -> io::Result<()> {
        self.fs.checkpoint(point)
    }
}

/// Quitting while a write is under way on another thread, which then ends with `told`: the last write waits for it and
/// the newer document is what the file holds.
fn quit_during_a_write(told: io::Result<()>) {
    let fs = Fs::default();
    let (entered, reached) = mpsc::channel();
    let (tell, go_on) = mpsc::channel();
    let slow = Slow {
        fs: fs.clone(),
        entered,
        go_on: Mutex::new(go_on),
        writes: AtomicUsize::new(0),
        at_work: AtomicUsize::new(0),
    };
    let saver = Saver::new(UiStore::new(Box::new(slow), &PathBuf::from("/h/state"), PID));
    saver.put(doc(1), NOW);
    let background = saver.clone();
    let background = thread::spawn(move || background.write().is_ok());
    reached.recv().expect("the write began");
    saver.put(doc(2), NOW);
    let failed = told.is_err();
    let teller = thread::spawn(move || tell.send(told).expect("the write waits"));
    saver.write().expect("the last write");
    assert_eq!(on_disk(&fs), Some(2));
    fs.take_ops();
    saver.write().expect("nothing left");
    assert_eq!(fs.take_ops(), Vec::<String>::new());
    teller.join().expect("teller");
    assert_eq!(background.join().expect("background"), !failed);
}

#[test]
fn the_last_write_waits_for_the_one_under_way() {
    quit_during_a_write(Ok(()));
}

#[test]
fn a_write_that_fails_late_never_brings_the_older_document_back() {
    quit_during_a_write(Err(io::Error::other("fault")));
}
