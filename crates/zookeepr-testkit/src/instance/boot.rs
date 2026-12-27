//! Boot identity and the power cut (testing/E2E.md §2.8, E2E-05): with [`InstanceBuilder::boot_id`] the daemon's
//! boot facts come from `<h>/test/boot_id` (`ZOOKEEPR_TEST_BOOT_ID_FILE`, `{"id":…,"booted_ms":…}`) instead of the
//! kernel's, and [`Instance::simulate_reboot`] kills everything of `<h>` at once and starts the next boot.
//!
//! [`InstanceBuilder::boot_id`]: super::InstanceBuilder::boot_id

use std::fs;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use super::Instance;
use crate::procs::{self, ProcInfo};
use crate::{Must, PATIENCE, POLL, journey};

/// The daemon variable naming the boot file (a `test-hooks` hook, passed through the bootstrap).
pub const BOOT_ID_HOOK: &str = "ZOOKEEPR_TEST_BOOT_ID_FILE";

/// The boot file, relative to `<h>`.
pub const BOOT_ID_FILE: &str = "test/boot_id";

/// How long before the instance's start (the virtual clock's start, else now) its first boot happened.
pub const FIRST_BOOT_AGO: Duration = Duration::from_secs(3600);

/// The next boot happened this long before the moment of the power cut ...
pub const BOOTED_BEFORE_CUT: Duration = Duration::from_secs(30);

/// ... and the virtual clock moves on by this much while the machine is off.
pub const POWER_OFF: Duration = Duration::from_secs(90);

/// The boot file's content.
pub fn boot_record(id: &str, booted_ms: u64) -> String {
    format!("{}\n", json!({"id": id, "booted_ms": booted_ms}))
}

/// The id of the boot after `id`: the next letter for a single capital before `Z` (`A` → `B`), else `id` with
/// `'` appended. Never equal to `id`.
pub fn next_boot_id(id: &str) -> String {
    match id.as_bytes() {
        [c @ b'A'..=b'Y'] => char::from(c + 1).to_string(),
        _ => format!("{id}'"),
    }
}

/// The real wall clock in Unix ms.
pub(super) fn wall_ms() -> u64 {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .must("the clock is after 1970");
    u64::try_from(since.as_millis()).must("ms fit u64")
}

/// Whether `p` is a `zookeepr-app`, which would reconnect and autostart a daemon in the old boot.
fn is_app(p: &ProcInfo) -> bool {
    p.cmdline.contains("zookeepr-app")
}

impl Instance {
    /// The power cut and the next boot (E2E-05 step 1): SIGKILL (Windows: `TerminateProcess`) of every process of
    /// `<h>` (the apps first, then their bridges, the daemons and every terminal process) until none is left; then
    /// the boot file names the next boot ([`next_boot_id`]), booted [`BOOTED_BEFORE_CUT`] before the cut, and the
    /// virtual clock (when the instance has one) moves on by [`POWER_OFF`]. Returns the new boot id. An
    /// [`crate::app_driver::AppDriver`] of this home is dead afterwards: drop it or relaunch it.
    #[track_caller]
    pub fn simulate_reboot(&self) -> String {
        let file = self.path(BOOT_ID_FILE);
        let text = fs::read_to_string(&file).must("simulate_reboot needs InstanceBuilder::boot_id");
        let id = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|v| v["id"].as_str().map(str::to_owned))
            .must(format!("{} holds {text:?}", file.display()));
        self.power_off();
        let cut = if self.virtual_clock {
            self.clock().now_ms()
        } else {
            wall_ms()
        };
        let next = next_boot_id(&id);
        let booted = cut.saturating_sub(u64::try_from(BOOTED_BEFORE_CUT.as_millis()).must("ms"));
        fs::write(&file, boot_record(&next, booted)).must("write the boot file");
        if self.virtual_clock {
            self.clock().advance(POWER_OFF);
        }
        journey::record("reboot", json!({"from": id, "to": next, "booted_ms": booted}));
        next
    }

    /// Kills every process of `<h>` until none is left. A killed one is waited for by itself: once its main thread is
    /// gone nothing under `/proc` ties it to `<h>` any more, yet until its last thread has exited it holds its files,
    /// `core.lock` among them, and the next boot's core would take that for a core that serves and end at once.
    #[track_caller]
    fn power_off(&self) {
        let deadline = Instant::now() + PATIENCE;
        let mut dying: Vec<ProcInfo> = Vec::new();
        loop {
            procs::reap_orphans();
            let mut left: Vec<ProcInfo> = procs::scan(self.base(), false)
                .into_iter()
                .filter(|p| procs::alive(p.pid, p.stat.start))
                .collect();
            dying.retain(|p| procs::alive(p.pid, p.stat.start));
            if left.is_empty() && dying.is_empty() {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "power off: still alive after {} s:\n{}",
                PATIENCE.as_secs(),
                procs::render(if left.is_empty() { &dying } else { &left })
            );
            left.sort_by_key(|p| !is_app(p));
            for p in &left {
                journey::record("kill", json!({"pid": p.pid, "why": "power off", "cmdline": p.cmdline}));
                procs::kill9(p.pid, p.stat.start);
            }
            dying.extend(left);
            std::thread::sleep(POLL);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_boot_id_moves_on() {
        assert_eq!(next_boot_id("A"), "B");
        assert_eq!(next_boot_id("Y"), "Z");
        assert_eq!(next_boot_id("Z"), "Z'");
        assert_eq!(next_boot_id("boot-1"), "boot-1'");
        assert_eq!(next_boot_id(""), "'");
    }

    #[test]
    fn boot_record_is_the_hook_shape() {
        let v: Value = serde_json::from_str(&boot_record("B", 42)).unwrap();
        assert_eq!(v, json!({"id": "B", "booted_ms": 42}));
    }
}
