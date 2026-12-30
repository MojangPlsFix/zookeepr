//! The test side of `zk-fake-harness` (testing/E2E.md §2.4): install it under harness names, write the plan and
//! scripts, read `fake.log`, the per-launch CLI and probe logs and the sessions, and drive the control channel.
//!
//! Install layout in `<h>/fakebin/`: on Linux one hard link (or copy) per harness name; on Windows `claude.exe` and
//! `codex.exe`, and `pi`/`omp` as npm-style `<name>.cmd` shims running `node.exe` (the fake again) on
//! `node_modules/<package entry>`, the way npm installs them. [`FakeHarness::npm_shim`] adds such a shim for any
//! harness (AGENT-36…39).

use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::fake_harness::{npm_entry, npm_shim};
use crate::instance::TestHome;
use crate::{Must, PATIENCE, wait_for};

/// JSON lines of `text`; malformed lines fail. A last line without its newline is still being written: not there yet.
pub fn json_lines(text: &str) -> Vec<Value> {
    let written = text.rfind('\n').map_or(0, |end| end + 1);
    text[..written]
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).must(format!("JSON line {l:?}")))
        .collect()
}

/// The fake harnesses of one home.
pub struct FakeHarness {
    root: PathBuf,
    program: PathBuf,
}

fn link(program: &Path, to: &Path) {
    if to.exists() {
        return;
    }
    if std::fs::hard_link(program, to).is_err() {
        std::fs::copy(program, to).must(format!("install {}", to.display()));
    }
}

impl FakeHarness {
    /// Installs `zk-fake-harness` of `home`'s `fakebin/` under each of `names` (`claude`, `codex`, `pi`, `omp`).
    pub fn install(home: &TestHome, names: &[&str]) -> FakeHarness {
        FakeHarness::install_at(home.root(), &home.helper("zk-fake-harness"), names)
    }

    /// The fake harnesses already installed in `home`.
    pub fn of(home: &TestHome) -> FakeHarness {
        FakeHarness {
            root: home.root().to_owned(),
            program: home
                .path("fakebin")
                .join(format!("zk-fake-harness{}", std::env::consts::EXE_SUFFIX)),
        }
    }

    /// Installs `program` (a `zk-fake-harness` build) into `<root>/fakebin/` under each of `names`.
    pub fn install_at(root: &Path, program: &Path, names: &[&str]) -> FakeHarness {
        for dir in ["fakebin", "fake"] {
            std::fs::create_dir_all(root.join(dir)).must(format!("create <h>/{dir}"));
        }
        let fake = FakeHarness {
            root: root.to_owned(),
            program: program.to_owned(),
        };
        for name in names {
            if cfg!(windows) && matches!(*name, "pi" | "omp" | "opencode" | "copilot") {
                fake.npm_shim(name);
            } else {
                fake.exe(name);
            }
        }
        fake
    }

    /// `<h>/fakebin/<name>[.exe]`: the fake as a native executable.
    pub fn exe(&self, name: &str) -> PathBuf {
        let path = self
            .root
            .join("fakebin")
            .join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        link(&self.program, &path);
        path
    }

    /// The npm-style install of `harness`: `<h>/fakebin/<harness>.cmd` running `node[.exe]` (the fake) on the
    /// package entry point `node_modules/<entry>`, which exists. Returns the shim.
    pub fn npm_shim(&self, harness: &str) -> PathBuf {
        let bin = self.root.join("fakebin");
        let entry = npm_entry(harness).must(format!("{harness} has no npm entry point"));
        let entry = bin.join("node_modules").join(entry);
        std::fs::create_dir_all(entry.parent().must("entry dir")).must("create the npm package");
        if entry.extension().is_some_and(|ext| ext == "exe") {
            link(&self.program, &entry);
        } else {
            std::fs::write(&entry, format!("// zk-fake-harness: the {harness} entry point\n")).must("write the entry");
            link(&self.program, &self.exe("node"));
        }
        let shim = bin.join(format!("{harness}.cmd"));
        std::fs::write(&shim, npm_shim(harness).must("npm shim")).must(format!("write {}", shim.display()));
        shim
    }

    /// The npm entry point of `harness` as installed by [`FakeHarness::npm_shim`].
    pub fn npm_entry_path(&self, harness: &str) -> PathBuf {
        self.root
            .join("fakebin/node_modules")
            .join(npm_entry(harness).must(format!("{harness} has no npm entry point")))
    }

    /// Writes `<h>/fake/plan.toml`.
    pub fn plan(&self, toml: &str) {
        std::fs::write(self.root.join("fake/plan.toml"), toml).must("write plan.toml");
    }

    /// Writes the script `<h>/fake/<name>`.
    pub fn script(&self, name: &str, text: &str) {
        std::fs::write(self.root.join("fake").join(name), text).must(format!("write {name}"));
    }

    /// Every launch recorded in `<h>/fake.log`.
    pub fn launches(&self) -> Vec<Value> {
        json_lines(&std::fs::read_to_string(self.root.join("fake.log")).unwrap_or_default())
    }

    /// Waits for at least `n` launches.
    pub fn wait_launches(&self, n: usize) -> Vec<Value> {
        wait_for(&format!("{n} fake launches"), PATIENCE, || {
            let launches = self.launches();
            (launches.len() >= n).then_some(launches)
        })
    }

    /// Whether the session `id` exists (created by a launch).
    pub fn has_session(&self, id: &str) -> bool {
        self.root.join("fake/sessions").join(id).is_file()
    }

    fn log(&self, pid: u64, kind: &str) -> Vec<Value> {
        json_lines(&std::fs::read_to_string(self.root.join(format!("fake/{pid}.{kind}.jsonl"))).unwrap_or_default())
    }

    /// The `cli` commands launch `pid` ran.
    pub fn cli_calls(&self, pid: u64) -> Vec<Value> {
        self.log(pid, "cli")
    }

    /// The `probe` results of launch `pid`.
    pub fn probes(&self, pid: u64) -> Vec<Value> {
        self.log(pid, "probe")
    }

    /// The control channel of launch `pid`.
    pub fn ctl(&self, pid: u64) -> Ctl {
        Ctl {
            path: self.root.join(format!("fake/{pid}.ctl")),
        }
    }
}

/// One launch's control channel: the FIFO `<h>/fake/<pid>.ctl` on Unix; on Windows the named pipe whose name that
/// file holds.
pub struct Ctl {
    path: PathBuf,
}

impl Ctl {
    /// Sends one line (an ad-hoc command such as `emit 7501 state=idle`, or `next`) once the fake listens.
    pub fn send(&self, line: &str) {
        let mut writer = wait_for(
            &format!("the fake listening on {}", self.path.display()),
            PATIENCE,
            || self.open(),
        );
        writer
            .write_all(format!("{line}\n").as_bytes())
            .must("write to the fake");
    }

    #[cfg(unix)]
    fn open(&self) -> Option<std::fs::File> {
        crate::block::open_writer_nonblocking(&self.path).ok()
    }

    #[cfg(windows)]
    fn open(&self) -> Option<std::fs::File> {
        let name = std::fs::read_to_string(&self.path).ok()?;
        std::fs::OpenOptions::new().write(true).open(name).ok()
    }

    /// Lets a `wait ctl` go on.
    pub fn next(&self) {
        self.send("next");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_lines_skip_blanks() {
        assert_eq!(json_lines("{\"a\":1}\n\n{\"b\":2}\n").len(), 2);
        assert!(json_lines("").is_empty());
        assert!(std::panic::catch_unwind(|| json_lines("{bad\n")).is_err());
        assert_eq!(
            json_lines("{\"a\":1}\n{\"b\"").len(),
            1,
            "the last line is being written"
        );
    }
}
