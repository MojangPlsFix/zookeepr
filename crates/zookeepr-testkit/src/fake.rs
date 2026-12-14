//! The test side of `zk-fake-harness` (testing/E2E.md §2.4): install it under harness names, write the plan and
//! scripts, read `fake.log` and the per-launch CLI logs, and drive the control FIFO. The richer `FakeHarness` API
//! (Windows shims, `plan.toml` builders) grows with M3.X3.

use std::io::Write;
use std::path::PathBuf;

use serde_json::Value;

use crate::block::open_writer_nonblocking;
use crate::instance::TestHome;
use crate::{Must, PATIENCE, wait_for};

/// JSON lines of `text`; malformed lines fail.
pub fn json_lines(text: &str) -> Vec<Value> {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).must(format!("JSON line {l:?}")))
        .collect()
}

/// The fake harnesses of one home.
pub struct FakeHarness {
    home: TestHome,
}

impl FakeHarness {
    /// Links `zk-fake-harness` into `<h>/fakebin/` as each of `names` (`claude`, `codex`, `pi`, `omp`).
    pub fn install(home: &TestHome, names: &[&str]) -> FakeHarness {
        let program = home.helper("zk-fake-harness");
        for name in names {
            let link = home.path("fakebin").join(name);
            if std::fs::hard_link(&program, &link).is_err() {
                std::fs::copy(&program, &link).must(format!("install fake {name}"));
            }
        }
        FakeHarness { home: home.clone() }
    }

    /// Writes `<h>/fake/plan.toml`.
    pub fn plan(&self, toml: &str) {
        std::fs::write(self.home.path("fake/plan.toml"), toml).must("write plan.toml");
    }

    /// Writes the script `<h>/fake/<name>`.
    pub fn script(&self, name: &str, text: &str) {
        std::fs::write(self.home.path("fake").join(name), text).must(format!("write {name}"));
    }

    /// Every launch recorded in `<h>/fake.log`.
    pub fn launches(&self) -> Vec<Value> {
        json_lines(&std::fs::read_to_string(self.home.path("fake.log")).unwrap_or_default())
    }

    /// Waits for at least `n` launches.
    pub fn wait_launches(&self, n: usize) -> Vec<Value> {
        wait_for(&format!("{n} fake launches"), PATIENCE, || {
            let launches = self.launches();
            (launches.len() >= n).then_some(launches)
        })
    }

    /// The `cli` commands launch `pid` ran.
    pub fn cli_calls(&self, pid: u64) -> Vec<Value> {
        json_lines(&std::fs::read_to_string(self.home.path(&format!("fake/{pid}.cli.jsonl"))).unwrap_or_default())
    }

    /// The `probe` results of launch `pid`.
    pub fn probes(&self, pid: u64) -> Vec<Value> {
        json_lines(&std::fs::read_to_string(self.home.path(&format!("fake/{pid}.probe.jsonl"))).unwrap_or_default())
    }

    /// The control channel of launch `pid`.
    pub fn ctl(&self, pid: u64) -> Ctl {
        Ctl {
            path: self.home.path(&format!("fake/{pid}.ctl")),
        }
    }
}

/// One launch's control FIFO.
pub struct Ctl {
    path: PathBuf,
}

impl Ctl {
    /// Sends one line (an ad-hoc command such as `emit 7501 state=idle`, or `next`) once the fake listens.
    pub fn send(&self, line: &str) {
        let mut writer = wait_for(
            &format!("the fake listening on {}", self.path.display()),
            PATIENCE,
            || open_writer_nonblocking(&self.path).ok(),
        );
        writer
            .write_all(format!("{line}\n").as_bytes())
            .must("write to the fake");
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
        assert!(std::panic::catch_unwind(|| json_lines("{bad")).is_err());
    }
}
