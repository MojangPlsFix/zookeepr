//! Boot identity (PLAN §Persistence and auto-resume, D41): which boot the daemon runs in, for the `reboot` start
//! class, plus the boot's wall-clock time, so a reboot prunes only crash-window entries older than the boot.
//!
//! Parsing only; the reads live in `ipc::platform` (`sys_boot_facts`). Linux reads the kernel boot id
//! (`/proc/sys/kernel/random/boot_id`) and `btime` from `/proc/stat`; Windows reads the registry boot counter and
//! the kernel-recorded boot time. Neither derives the identity from `now − uptime` arithmetic.

use serde::Deserialize;

/// Test hook (`test-hooks` builds only): a JSON file `{"id":"A","booted_ms":…}` replacing the platform facts.
pub const BOOT_ID_HOOK: &str = "ZOOKEEPR_TEST_BOOT_ID_FILE";

/// The current boot as far as the platform reports it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct BootFacts {
    /// Stable for one boot; `None` when unreadable (then no start is ever classified `reboot`).
    pub id: Option<String>,
    /// The boot's wall-clock time in Unix ms, when known.
    #[serde(rename = "booted_ms")]
    pub time_ms: Option<u64>,
}

/// `/proc/sys/kernel/random/boot_id`: one UUID line.
pub fn parse_linux_boot_id(text: &str) -> Option<String> {
    let id = text.trim();
    (!id.is_empty()).then(|| id.to_owned())
}

/// The `btime <unix seconds>` line of `/proc/stat`, in ms.
pub fn parse_btime_ms(stat: &str) -> Option<u64> {
    stat.lines()
        .find_map(|line| line.strip_prefix("btime "))
        .and_then(|secs| secs.trim().parse::<u64>().ok())
        .and_then(|secs| secs.checked_mul(1000))
}

/// Windows: the registry `BootId` counter (incremented once per boot) as the identity.
pub fn windows_boot_id(counter: u32) -> String {
    format!("win-boot-{counter}")
}

/// Seconds between 1601-01-01 (FILETIME epoch) and 1970-01-01.
const FILETIME_UNIX_SECS: u64 = 11_644_473_600;

/// A FILETIME (100 ns ticks since 1601) as Unix ms; `None` before 1970.
pub fn filetime_to_unix_ms(ticks: i64) -> Option<u64> {
    u64::try_from(ticks)
        .ok()
        .map(|t| t / 10_000)
        .and_then(|ms| ms.checked_sub(FILETIME_UNIX_SECS * 1000))
}

/// The boot hook file's facts; `None` when it is not the documented JSON.
pub fn parse_hook(text: &str) -> Option<BootFacts> {
    serde_json::from_str(text).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_facts_parse() {
        assert_eq!(
            parse_linux_boot_id("0b5c3a1e-7d0f-4e3b-9c43-1a2b3c4d5e6f\n").as_deref(),
            Some("0b5c3a1e-7d0f-4e3b-9c43-1a2b3c4d5e6f")
        );
        assert_eq!(parse_linux_boot_id(" \n"), None);
        let stat = "cpu  1 2 3\nintr 5\nbtime 1765500000\nprocesses 9\n";
        assert_eq!(parse_btime_ms(stat), Some(1_765_500_000_000));
        assert_eq!(parse_btime_ms("cpu 1\nbtimex 5\n"), None);
        assert_eq!(parse_btime_ms("btime x\n"), None);
        assert_eq!(parse_btime_ms(&format!("btime {}\n", u64::MAX)), None);
    }

    #[test]
    fn windows_facts_convert() {
        assert_eq!(windows_boot_id(41), "win-boot-41");
        assert_ne!(windows_boot_id(41), windows_boot_id(42));
        // 2025-12-12T00:40:00Z = 1765500000 s.
        let ticks = (1_765_500_000 + 11_644_473_600) * 10_000_000 + 1_230_000;
        assert_eq!(filetime_to_unix_ms(ticks), Some(1_765_500_000_123));
        assert_eq!(filetime_to_unix_ms(116_444_736_000_000_000), Some(0));
        assert_eq!(filetime_to_unix_ms(116_444_735_990_000_000), None);
        assert_eq!(filetime_to_unix_ms(-1), None);
    }

    #[test]
    fn hook_file_parses() {
        assert_eq!(
            parse_hook(r#"{"id":"A","booted_ms":5}"#),
            Some(BootFacts {
                id: Some("A".to_owned()),
                time_ms: Some(5)
            })
        );
        assert_eq!(parse_hook(r#"{"id":"B"}"#).and_then(|f| f.id).as_deref(), Some("B"));
        assert_eq!(parse_hook("nope"), None);
    }
}
