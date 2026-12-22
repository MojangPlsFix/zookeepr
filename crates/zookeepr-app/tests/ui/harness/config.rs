//! `config.toml` in memory: every write is a new state of the file, and reads are counted.

use std::cell::RefCell;
use std::io;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use zookeepr_app::vm::config::{ConfigFs, FileStamp, Stamp};

#[derive(Default)]
struct File {
    text: String,
    writes: u64,
    reads: usize,
}

#[derive(Clone, Default)]
pub struct MemConfig(Rc<RefCell<File>>);

impl gpui::Global for MemConfig {}

impl MemConfig {
    pub fn new(text: &str) -> MemConfig {
        let config = MemConfig::default();
        config.put(text);
        config
    }

    /// An edit from outside the app.
    pub fn put(&self, text: &str) {
        let mut file = self.0.borrow_mut();
        file.writes += 1;
        file.text = text.to_owned();
    }

    pub fn reads(&self) -> usize {
        self.0.borrow().reads
    }
}

impl ConfigFs for MemConfig {
    fn stamp(&self, path: &Path) -> io::Result<Stamp> {
        let file = self.0.borrow();
        Ok(Some(FileStamp {
            modified: SystemTime::UNIX_EPOCH + Duration::from_secs(file.writes),
            len: file.text.len() as u64,
            at: path.to_path_buf(),
        }))
    }

    fn read(&self, _: &Path) -> io::Result<Option<String>> {
        let mut file = self.0.borrow_mut();
        file.reads += 1;
        Ok(Some(file.text.clone()))
    }

    fn create_new(&self, _: &Path, _: &str) -> io::Result<()> {
        Err(io::ErrorKind::AlreadyExists.into())
    }
}
