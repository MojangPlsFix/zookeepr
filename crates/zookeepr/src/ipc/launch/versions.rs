//! Versioned copies (D11, PLAN §Upgrades): naming `<core>/<ver>-<hash8>/`, and which old copies the collector
//! removes. Pure; the filesystem work is in `launch::copy`.
//!
//! `<hash8>` is FNV-1a 32 over the executable's bytes (the hash family of D54's `hash8`), so each distinct build
//! gets its own directory and an unchanged build maps to the existing one.

/// Version directories kept besides the ones in use.
pub const KEEP: usize = 2;
/// Prefix of a copy being built; renamed into place when complete.
pub const TMP_PREFIX: &str = ".tmp-";
/// Prefix of a copy being collected; renamed out of place before it is deleted.
pub const GC_PREFIX: &str = ".gc-";
/// A `.tmp-`/`.gc-` entry older than this was left by a crashed launcher.
pub const STALE_MS: u64 = 900_000; // 15 min

/// Streaming FNV-1a 32.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fnv32(u32);

impl Default for Fnv32 {
    fn default() -> Self {
        Fnv32(0x811c_9dc5)
    }
}

impl Fnv32 {
    pub fn update(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 ^= u32::from(b);
            self.0 = self.0.wrapping_mul(0x0100_0193);
        }
    }

    /// 8 lowercase hex digits.
    pub fn hash8(self) -> String {
        format!("{:08x}", self.0)
    }
}

/// The build string `<ver>+<hash8>`; `Layout::core_version_dir` and `Layout::unit_name` turn `+` into `-`.
pub fn version_key(ver: &str, hash8: &str) -> String {
    format!("{ver}+{hash8}")
}

/// The build `<ver>+<hash8>` a version dir `<ver>-<hash8>` of `ver` names; `None` for any other name.
pub fn dir_build(name: &str, ver: &str) -> Option<String> {
    let hash8 = name.strip_prefix(ver)?.strip_prefix('-')?;
    (is_version_dir(name) && hash8.len() == 8).then(|| version_key(ver, hash8))
}

/// `<ver>-<hash8>`: anything else in the core dir is never collected.
pub fn is_version_dir(name: &str) -> bool {
    match name.rsplit_once('-') {
        Some((ver, hash)) => {
            !ver.is_empty()
                && !ver.starts_with('.')
                && hash.len() == 8
                && hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        }
        None => false,
    }
}

/// One entry of the core dir.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub modified_ms: u64,
}

/// The entries to remove: of the version dirs, all but the newest [`KEEP`], the `current` one and those
/// `in_use`; plus stale `.tmp-`/`.gc-` leftovers. Newest is by modification time, then by name.
pub fn gc_victims(entries: &[Entry], current: &str, in_use: &[String], now_ms: u64) -> Vec<String> {
    let mut versions: Vec<&Entry> = entries.iter().filter(|e| is_version_dir(&e.name)).collect();
    versions.sort_by(|a, b| b.modified_ms.cmp(&a.modified_ms).then_with(|| b.name.cmp(&a.name)));
    let old = versions
        .into_iter()
        .skip(KEEP)
        .filter(|e| e.name != current && !in_use.contains(&e.name));
    let stale = entries.iter().filter(|e| {
        (e.name.starts_with(TMP_PREFIX) || e.name.starts_with(GC_PREFIX))
            && now_ms.saturating_sub(e.modified_ms) >= STALE_MS
    });
    old.chain(stale).map(|e| e.name.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, modified_ms: u64) -> Entry {
        Entry {
            name: name.to_owned(),
            modified_ms,
        }
    }

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn a_version_dir_names_its_build() {
        assert_eq!(dir_build("0.1.0-47de1fda", "0.1.0").as_deref(), Some("0.1.0+47de1fda"));
        // Another version's dir, a dir that is no version dir, a hash that is not 8 lowercase hex digits.
        for name in [
            "0.2.0-47de1fda",
            "0.1.0",
            "0.1.0-",
            "0.1.0-47DE1FDA",
            "0.1.0-47de1fd",
            "0.1.0-47de1fda0",
            "0.1.0-rc1-47de1fda",
            "x0.1.0-47de1fda",
            "release",
        ] {
            assert_eq!(dir_build(name, "0.1.0"), None, "{name}");
        }
    }

    #[test]
    fn gc_keeps_newest_two_and_in_use() {
        // AC-UPG-04: v1–v4 present, the daemon runs from v1, ensuring v4 leaves {v4, v3, v1}.
        let entries = [
            entry("0.1.0-11111111", 1_000),
            entry("0.2.0-22222222", 2_000),
            entry("0.3.0-33333333", 3_000),
            entry("0.4.0-44444444", 4_000),
        ];
        let in_use = names(&["0.1.0-11111111"]);
        assert_eq!(
            gc_victims(&entries, "0.4.0-44444444", &in_use, 5_000),
            names(&["0.2.0-22222222"])
        );
        // Nothing in use: only the newest two survive.
        assert_eq!(
            gc_victims(&entries, "0.4.0-44444444", &[], 5_000),
            names(&["0.2.0-22222222", "0.1.0-11111111"])
        );
        // A downgrade to an old copy keeps it as well as the newest two.
        assert_eq!(
            gc_victims(&entries, "0.1.0-11111111", &[], 5_000),
            names(&["0.2.0-22222222"])
        );
    }

    #[test]
    fn gc_orders_by_time_then_name() {
        let entries = [
            entry("0.1.0-aaaaaaaa", 7),
            entry("0.1.0-bbbbbbbb", 7),
            entry("0.1.0-cccccccc", 7),
        ];
        assert_eq!(gc_victims(&entries, "x", &[], 7), names(&["0.1.0-aaaaaaaa"]));
        let entries = [
            entry("0.9.0-00000000", 9),
            entry("0.1.0-ffffffff", 3),
            entry("0.5.0-00000000", 5),
        ];
        assert_eq!(gc_victims(&entries, "x", &[], 9), names(&["0.1.0-ffffffff"]));
    }

    #[test]
    fn gc_never_touches_foreign_entries() {
        let entries = [
            entry("notes", 0),
            entry("0.1.0-1234567", 0),
            entry("0.1.0-123456789", 0),
            entry("0.1.0-1234567g", 0),
            entry("0.1.0-ABCDEF12", 0),
            entry("-12345678", 0),
            entry(".x-12345678", 0),
            entry("12345678", 0),
            entry("0.3.0-33333333", 3),
            entry("0.2.0-22222222", 2),
        ];
        assert_eq!(gc_victims(&entries, "0.3.0-33333333", &[], 0), Vec::<String>::new());
    }

    #[test]
    fn gc_removes_only_stale_leftovers() {
        let entries = [
            entry(".tmp-0.1.0+1-9-0", 0),
            entry(".gc-0.1.0-11111111-9", 1),
            entry(".tmp-fresh", 2),
            entry(".other", 0),
        ];
        assert_eq!(gc_victims(&entries, "x", &[], STALE_MS), names(&[".tmp-0.1.0+1-9-0"]));
        assert_eq!(
            gc_victims(&entries, "x", &[], STALE_MS + 1),
            names(&[".tmp-0.1.0+1-9-0", ".gc-0.1.0-11111111-9"])
        );
        assert_eq!(gc_victims(&entries, "x", &[], STALE_MS - 1), Vec::<String>::new());
        // A clock behind the entries never underflows.
        assert_eq!(gc_victims(&entries, "x", &[], 0), Vec::<String>::new());
    }

    #[test]
    fn version_dir_names() {
        assert!(is_version_dir("0.1.0-0123abcd"));
        assert!(is_version_dir("0.1.0-rc.1-89abcdef"));
        for bad in ["0.1.0", "-01234567", ".tmp-01234567", "0.1.0-0123abc", "0.1.0-0123abcG"] {
            assert!(!is_version_dir(bad), "{bad}");
        }
    }

    #[test]
    fn fnv_and_key() {
        // The same function as `zookeepr_proto::layout::hash8` over bytes, fed in pieces.
        let mut h = Fnv32::default();
        assert_eq!(h.hash8(), "811c9dc5");
        h.update(b"zook");
        h.update(b"eepr");
        assert_eq!(h.hash8(), zookeepr_proto::layout::hash8("zookeepr"));
        let mut a = Fnv32::default();
        a.update(b"a");
        assert_eq!(a.hash8(), "e40c292c");
        assert_eq!(version_key("0.4.0", "1a2b3c4d"), "0.4.0+1a2b3c4d");
    }
}
