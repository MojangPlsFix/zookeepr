//! Who keeps the shared session hook (DECISIONS, Agent decisions 2026-12-20: dogfooding). Every instance that uses
//! the real home (the daily-driver install, a dev build run with `ZOOKEEPR_ALLOW_REAL_HOME=1`) and in which the user
//! set the agent up keeps the same entry in the same harness config files, and the entry reaches the instance of the terminal it runs in through that
//! terminal's variables. So an instance that opts out (`[resume] harness_hooks = false`) removes it only from the
//! config dirs no other instance still keeps it in. Each keeping instance has a record in the machine's (in WSL, the
//! distro's) default state dir, `<state>/hooks/<instance8>.json`: its home, whose removal makes the record stale, and
//! the config dirs it keeps the hook in, those of an earlier start under another `CODEX_HOME` (or the like) included,
//! so a removal finds them from any terminal. Builds of different versions share these files, so a record one of
//! them cannot read still counts ([`other`]). Pure: [`super::sys`] reads and writes the records.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use zookeepr_proto::statefile::{Parsed, Schema, StateFile, parse_unversioned};

use super::super::harness::{self, Harness};
use super::Roots;
use crate::term::spawn::Os;

/// One instance's record: it keeps the hook in `dirs` while `home` exists. After an opt-out, `dirs` are those the
/// hook could not be removed from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    /// [`StateFile::Hooks`]'s version; a record without one is at version 1.
    pub version: u32,
    /// The instance's `ZOOKEEPR_HOME`, or its state dir when it has none.
    pub home: PathBuf,
    pub dirs: Vec<PathBuf>,
}

impl Record {
    /// The record of the instance at `home` keeping the hook in `dirs`.
    pub fn new(home: &Path, dirs: Vec<PathBuf>) -> Record {
        Record {
            version: SCHEMA.current,
            home: home.to_path_buf(),
            dirs,
        }
    }
}

/// The versioning contract of a record (no history yet).
pub const SCHEMA: Schema = Schema::new(StateFile::Hooks.version());

/// The record in `bytes`, when this build can read all of it.
pub fn readable(bytes: &[u8]) -> Option<Record> {
    match parse_unversioned(bytes, &SCHEMA) {
        Parsed::Ok { value, .. } => Some(value),
        _ => None,
    }
}

/// What another instance's record file tells an instance looking at the config dirs `asked`. One this build cannot
/// read (a newer build's) counts as keeping every one of them while the home it names exists; every version names it
/// `home`, and without that the record counts as long as `registry` holds it. `None`: not JSON at all, so no record.
pub fn other(bytes: &[u8], asked: &[PathBuf], registry: &Path) -> Option<Record> {
    if let Some(record) = readable(bytes) {
        return Some(record);
    }
    let doc: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let home = doc.get("home").and_then(serde_json::Value::as_str);
    Some(Record::new(home.map_or(registry, Path::new), asked.to_vec()))
}

/// Whether a newer build wrote these record bytes.
pub fn newer(bytes: &[u8]) -> bool {
    matches!(parse_unversioned::<Record>(bytes, &SCHEMA), Parsed::TooNew(_))
}

/// The dirs of `lists` in order, each once.
pub fn union(lists: &[&[PathBuf]]) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = Vec::new();
    for dir in lists.iter().flat_map(|list| list.iter()) {
        if !all.contains(dir) {
            all.push(dir.clone());
        }
    }
    all
}

/// The config dir in `roots` of each harness with a hook.
pub fn dirs(roots: &Roots) -> Vec<(Harness, PathBuf)> {
    harness::ALL
        .into_iter()
        .filter_map(|harness| {
            let (_, dir) = harness.spec().hook?;
            Some((harness, dir(roots)?.to_path_buf()))
        })
        .collect()
}

/// Where the records live: the default state dir of the user `home` (`$XDG_STATE_HOME`, else `~/.local/state`; on
/// Windows `%LOCALAPPDATA%`) plus `zookeepr/hooks`, the same for every instance of this user on this machine.
pub fn registry(os: Os, home: &Path, var: &dyn Fn(&str) -> Option<String>) -> PathBuf {
    let set = |name: &str| var(name).filter(|value| !value.is_empty()).map(PathBuf::from);
    let state = match os {
        Os::Unix => set("XDG_STATE_HOME").unwrap_or_else(|| home.join(".local").join("state")),
        Os::Windows => set("LOCALAPPDATA").unwrap_or_else(|| home.join("AppData").join("Local")),
    };
    state.join("zookeepr").join("hooks")
}

/// The config dirs whose hook stays when this instance opts out: those another instance's record that is not stale
/// (`live` says its home exists) keeps.
pub fn kept(others: &[Record], live: &dyn Fn(&Path) -> bool) -> Vec<PathBuf> {
    others
        .iter()
        .filter(|record| live(&record.home))
        .flat_map(|record| record.dirs.iter().cloned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn real(home: &str) -> Roots {
        super::super::roots(None, Path::new(home), &|_| None)
    }

    fn config_dirs(roots: &Roots) -> Vec<PathBuf> {
        dirs(roots).into_iter().map(|(_, dir)| dir).collect()
    }

    /// `parts` joined as the host joins paths.
    fn p(parts: &[&str]) -> PathBuf {
        parts.iter().collect()
    }

    #[test]
    fn every_harness_has_its_config_dir() {
        assert_eq!(
            config_dirs(&real("/u")),
            [
                p(&["/u", ".claude"]),
                p(&["/u", ".codex"]),
                p(&["/u", ".omp", "agent", "extensions"]),
                p(&["/u", ".pi", "agent", "extensions"]),
                p(&["/u", ".config", "opencode"]),
            ]
        );
        // omp shares Pi's dir: one entry for it.
        let shared_dir = super::super::roots(None, Path::new("/u"), &|name| {
            (name == "PI_CODING_AGENT_DIR").then(|| "/u/agent".to_owned())
        });
        let harnesses: Vec<Harness> = dirs(&shared_dir).into_iter().map(|(h, _)| h).collect();
        assert_eq!(
            harnesses,
            [Harness::Claude, Harness::Codex, Harness::Pi, Harness::OpenCode]
        );
    }

    #[test]
    fn a_record_this_build_cannot_read_keeps_every_dir() {
        let mine = config_dirs(&real("/u"));
        let registry = Path::new("/r");
        let every = |home: &str| Some(Record::new(Path::new(home), mine.clone()));
        let read = |text: &str| other(text.as_bytes(), &mine, registry);
        // The same version, and the form written before records had one.
        for text in [r#"{"version":1,"home":"/v","dirs":[]}"#, r#"{"home":"/v","dirs":[]}"#] {
            assert_eq!(
                read(text).map(|r| (r.home, r.dirs)),
                Some((PathBuf::from("/v"), Vec::new())),
                "{text}"
            );
            assert!(!newer(text.as_bytes()));
        }
        // A higher version, or keys this build would drop.
        for text in [
            r#"{"version":2,"home":"/v","keeps":{}}"#,
            r#"{"version":1,"home":"/v","dirs":[],"harnesses":["claude"]}"#,
        ] {
            assert_eq!(read(text), every("/v"), "{text}");
            assert!(newer(text.as_bytes()), "{text}");
            assert_eq!(readable(text.as_bytes()), None, "{text}");
        }
        // No `home` to go by: it counts while the records dir does.
        assert_eq!(read(r#"{"version":2}"#), every("/r"));
        assert_eq!(read("[]"), every("/r"));
        assert_eq!(read("not json"), None);
        assert!(!newer(b"not json"));
    }

    #[test]
    fn the_registry_is_the_users_default_state_dir() {
        let none = |_: &str| None;
        let unix_default = p(&["/u", ".local", "state", "zookeepr", "hooks"]);
        let windows_default = p(&["/w", "AppData", "Local", "zookeepr", "hooks"]);
        assert_eq!(registry(Os::Unix, Path::new("/u"), &none), unix_default);
        let xdg = |name: &str| (name == "XDG_STATE_HOME").then(|| "/x/state".to_owned());
        assert_eq!(
            registry(Os::Unix, Path::new("/u"), &xdg),
            p(&["/x/state", "zookeepr", "hooks"])
        );
        let local = |name: &str| (name == "LOCALAPPDATA").then(|| "/w/local".to_owned());
        assert_eq!(
            registry(Os::Windows, Path::new("/w"), &local),
            p(&["/w/local", "zookeepr", "hooks"])
        );
        assert_eq!(registry(Os::Windows, Path::new("/w"), &none), windows_default);
        // An empty variable counts as unset; each OS reads only its own.
        let empty = |_: &str| Some(String::new());
        assert_eq!(registry(Os::Unix, Path::new("/u"), &empty), unix_default);
        assert_eq!(registry(Os::Unix, Path::new("/u"), &local), unix_default);
        assert_eq!(registry(Os::Windows, Path::new("/w"), &xdg), windows_default);
    }

    #[test]
    fn an_opt_out_leaves_the_dirs_a_live_instance_keeps() {
        let record = |home: &str, dirs: &[&str]| Record::new(Path::new(home), dirs.iter().map(PathBuf::from).collect());
        let live = |home: &Path| home != Path::new("/gone");
        assert!(kept(&[], &live).is_empty());
        // A stale record (its home removed) keeps nothing.
        let others = [
            record("/u/.local/state/zookeepr", &["/u/.claude", "/w"]),
            record("/gone", &["/u/.codex"]),
            record("/v", &["/v/.claude"]),
        ];
        assert_eq!(
            kept(&others, &live),
            ["/u/.claude", "/w", "/v/.claude"].map(PathBuf::from)
        );
    }

    #[test]
    fn dirs_are_listed_once_in_order() {
        let list = |dirs: &[&str]| dirs.iter().map(PathBuf::from).collect::<Vec<_>>();
        assert_eq!(
            union(&[&list(&["/a", "/b"]), &list(&["/c", "/a"]), &list(&["/b"])]),
            list(&["/a", "/b", "/c"])
        );
    }
}
