//! Who keeps the shared session hook (DECISIONS, Agent decisions 2026-12-20: dogfooding). Every instance that uses
//! the real home (the daily-driver install, a dev build run with `ZOOKEEPR_ALLOW_REAL_HOME=1`) keeps the same entry
//! in the same harness config files, and the entry reaches the instance of the terminal it runs in through that
//! terminal's variables. So an instance that opts out (`[resume] harness_hooks = false`) removes it only from the
//! config dirs no other instance still keeps it in. Each keeping instance has a record in the machine's (in WSL, the
//! distro's) default state dir, `<state>/hooks/<instance8>.json`: its home, whose removal makes the record stale, and
//! its config dirs. Pure: [`super::sys`] reads and writes the records.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::super::harness::Harness;
use super::Roots;
use crate::term::spawn::Os;

/// One instance's record: it keeps the hook in `dirs` while `home` exists.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    /// The instance's `ZOOKEEPR_HOME`, or its state dir when it has none.
    pub home: PathBuf,
    pub dirs: Vec<PathBuf>,
}

impl Record {
    /// The record of the instance at `home` keeping the hooks of `roots`.
    pub fn new(home: &Path, roots: &Roots) -> Record {
        Record {
            home: home.to_path_buf(),
            dirs: dirs(roots).into_iter().map(|(_, dir)| dir).collect(),
        }
    }
}

/// The config dir of each harness in `roots`.
pub fn dirs(roots: &Roots) -> Vec<(Harness, PathBuf)> {
    let mut dirs = vec![
        (Harness::Claude, roots.claude.clone()),
        (Harness::Codex, roots.codex.clone()),
    ];
    dirs.extend(roots.omp.clone().map(|omp| (Harness::Omp, omp)));
    dirs.push((Harness::Pi, roots.pi.clone()));
    dirs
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

/// The harnesses of `mine` whose hook stays when this instance opts out: another instance's record that is not
/// stale (`live` says its home exists) keeps that config dir.
pub fn shared(mine: &Roots, others: &[Record], live: &dyn Fn(&Path) -> bool) -> Vec<Harness> {
    let kept: Vec<&PathBuf> = others
        .iter()
        .filter(|record| live(&record.home))
        .flat_map(|record| &record.dirs)
        .collect();
    dirs(mine)
        .into_iter()
        .filter(|(_, dir)| kept.contains(&dir))
        .map(|(harness, _)| harness)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn real(home: &str) -> Roots {
        super::super::roots(None, Path::new(home), &|_| None)
    }

    /// `parts` joined as the host joins paths.
    fn p(parts: &[&str]) -> PathBuf {
        parts.iter().collect()
    }

    #[test]
    fn records_name_every_config_dir() {
        let roots = real("/u");
        assert_eq!(
            Record::new(Path::new("/u/dev/.dev-home"), &roots),
            Record {
                home: PathBuf::from("/u/dev/.dev-home"),
                dirs: vec![
                    p(&["/u", ".claude"]),
                    p(&["/u", ".codex"]),
                    p(&["/u", ".omp", "agent", "extensions"]),
                    p(&["/u", ".pi", "agent", "extensions"]),
                ],
            }
        );
        // omp shares Pi's dir: one entry for it.
        let shared_dir = super::super::roots(None, Path::new("/u"), &|name| {
            (name == "PI_CODING_AGENT_DIR").then(|| "/u/agent".to_owned())
        });
        let harnesses: Vec<Harness> = dirs(&shared_dir).into_iter().map(|(h, _)| h).collect();
        assert_eq!(harnesses, [Harness::Claude, Harness::Codex, Harness::Pi]);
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
        let mine = real("/u");
        let other = |home: &str, dirs: Vec<PathBuf>| Record {
            home: PathBuf::from(home),
            dirs,
        };
        let live = |home: &Path| home != Path::new("/gone");
        assert_eq!(shared(&mine, &[], &live), []);
        let alpha = other(
            "/u/.local/state/zookeepr",
            vec![p(&["/u", ".claude"]), p(&["/u", ".pi", "agent", "extensions"])],
        );
        assert_eq!(shared(&mine, &[alpha], &live), [Harness::Claude, Harness::Pi]);
        // A stale record (its home removed) keeps nothing; one with other dirs keeps only those.
        let stale = other("/gone", vec![p(&["/u", ".codex"])]);
        let elsewhere = other(
            "/v",
            vec![p(&["/v", ".claude"]), p(&["/u", ".omp", "agent", "extensions"])],
        );
        assert_eq!(shared(&mine, &[stale, elsewhere], &live), [Harness::Omp]);
    }
}
