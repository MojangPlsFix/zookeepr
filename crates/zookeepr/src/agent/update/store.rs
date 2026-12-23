//! `agent-versions.json` (PLAN §State files): what the harnesses' publishers answered last, so each is asked at most
//! once a day, also across core restarts; which version was installed when it was last read, so a start knows without
//! running anything which harness is outdated; and the updaters that run, so a core that follows one that died never
//! starts an agent whose program is still being replaced. Pure: the file's shape and when to ask again.

use serde::{Deserialize, Serialize};
use zookeepr_proto::statefile::{Migration, StateFile};

use super::version::{self, Release};
use crate::agent::harness::Published;
use crate::store::Schema;

pub const VERSION: u32 = StateFile::AgentVersions.version();
pub const SCHEMA: Schema = Schema {
    current: VERSION,
    // 2 adds `installed` and `updaters`, which a file of 1 leaves out.
    ladder: &[Migration { from: 1, apply: Ok }],
};

/// An answer holds this long.
pub const DAY_MS: u64 = 24 * 60 * 60 * 1000;
/// A publisher that did not answer (offline, an error) is asked again after this long.
pub const RETRY_MS: u64 = 60 * 60 * 1000;

/// The last request to one harness's publisher.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    pub harness: String,
    /// The address asked, with `#<field>`: another channel's answer is not this one's.
    pub source: String,
    /// The last version answered, and when.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest: Option<String>,
    #[serde(default)]
    pub at_ms: u64,
    /// When it was asked last, whether or not it answered.
    pub tried_ms: u64,
    /// The installed version when it was last read; absent for an install zookeepr does not update.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed: Option<String>,
}

/// An updater that runs, or ran when its core died: the first process of its session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Updater {
    pub harness: String,
    pub pid: u32,
    /// The process's own start, which its id alone does not tell apart from a later one's.
    pub start: u64,
    /// The boot it runs in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boot: Option<String>,
    /// When it is stopped at the latest, Unix ms.
    pub until_ms: u64,
}

/// `agent-versions.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionsFile {
    pub version: u32,
    #[serde(default)]
    pub checks: Vec<Check>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub updaters: Vec<Updater>,
}

impl Default for VersionsFile {
    fn default() -> Self {
        Self {
            version: VERSION,
            checks: Vec::new(),
            updaters: Vec::new(),
        }
    }
}

impl VersionsFile {
    /// `updater` runs now, the only one of its harness.
    pub fn note(&mut self, updater: Updater) {
        self.forget(&updater.harness);
        self.updaters.push(updater);
    }

    /// The updater of `harness` ended; whether one was noted.
    pub fn forget(&mut self, harness: &str) -> bool {
        let before = self.updaters.len();
        self.updaters.retain(|updater| updater.harness != harness);
        self.updaters.len() < before
    }

    /// Keeps the updaters of the boot `boot` that `runs` finds still there.
    pub fn keep_running(&mut self, boot: Option<&str>, runs: impl Fn(&Updater) -> bool) {
        self.updaters
            .retain(|updater| updater.boot.as_deref() == boot && runs(updater));
    }
}

/// The `source` of `published`.
fn source(published: &Published) -> String {
    match published.field {
        Some(field) => format!("{}#{field}", published.url),
        None => published.url.to_owned(),
    }
}

impl VersionsFile {
    fn check(&self, harness: &str, published: &Published) -> Option<&Check> {
        let source = source(published);
        self.checks
            .iter()
            .find(|check| check.harness == harness && check.source == source)
    }

    /// When `published` may be asked again for `harness`; 0: now. A time ahead of `now_ms` (the clock was set back)
    /// counts as none.
    pub fn next_ms(&self, harness: &str, published: &Published, now_ms: u64) -> u64 {
        self.check(harness, published)
            .filter(|check| check.tried_ms <= now_ms)
            .map_or(0, |check| {
                let answered = check.latest.is_some() && check.at_ms == check.tried_ms;
                check.tried_ms.saturating_add(if answered { DAY_MS } else { RETRY_MS })
            })
    }

    /// The last version `published` answered for `harness`, and when.
    pub fn latest(&self, harness: &str, published: &Published) -> Option<(Release, u64)> {
        let check = self.check(harness, published)?;
        Some((version::find(check.latest.as_deref()?)?, check.at_ms))
    }

    /// `published` was asked for `harness` at `now_ms`: a failure (`None`) keeps the last answer.
    pub fn record(&mut self, harness: &str, published: &Published, answer: Option<&Release>, now_ms: u64) {
        let kept = self
            .check(harness, published)
            .map(|check| (check.latest.clone(), check.at_ms, check.installed.clone()));
        let (latest, at_ms, installed) = kept.unwrap_or_default();
        let (latest, at_ms) = match answer {
            Some(release) => (Some(release.to_string()), now_ms),
            None => (latest, at_ms),
        };
        self.checks.retain(|check| check.harness != harness);
        self.checks.push(Check {
            harness: harness.to_owned(),
            source: source(published),
            latest,
            at_ms,
            tried_ms: now_ms,
            installed,
        });
    }

    /// `installed` was read for `harness`, which `published` updates (`None`: zookeepr does not update it). Whether
    /// that is news; without a request to its publisher there is nothing to compare it with.
    pub fn installed(&mut self, harness: &str, published: &Published, installed: Option<&Release>) -> bool {
        let source = source(published);
        let mut checks = self.checks.iter_mut();
        let Some(check) = checks.find(|check| check.harness == harness && check.source == source) else {
            return false;
        };
        let installed = installed.map(ToString::to_string);
        let news = check.installed != installed;
        check.installed = installed;
        news
    }

    /// The installed and the published version of `harness` when the last word was that it is outdated and zookeepr
    /// can update it.
    pub fn outdated(&self, harness: &str) -> Option<(Release, Release)> {
        let check = self.checks.iter().find(|check| check.harness == harness)?;
        let installed = version::find(check.installed.as_deref()?)?;
        let latest = version::find(check.latest.as_deref()?)?;
        (latest > installed).then_some((installed, latest))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LATEST: Published = Published {
        url: "https://h/v",
        field: Some("latest"),
    };
    const STABLE: Published = Published {
        url: "https://h/v",
        field: Some("stable"),
    };

    fn latest(file: &VersionsFile, published: &Published) -> Option<(String, u64)> {
        file.latest("claude", published).map(|(v, at)| (v.to_string(), at))
    }

    #[test]
    fn an_answer_holds_a_day_and_a_failure_keeps_it() {
        let mut file = VersionsFile::default();
        assert_eq!(file.next_ms("claude", &LATEST, 5), 0, "never asked");
        let release = version::find("2.1.355").unwrap();
        file.record("claude", &LATEST, Some(&release), 1_000);
        assert_eq!(file.next_ms("claude", &LATEST, 1_000), 86_401_000);
        assert_eq!(latest(&file, &LATEST), Some(("2.1.355".to_owned(), 1_000)));

        let later = 1_000 + DAY_MS;
        file.record("claude", &LATEST, None, later);
        assert_eq!(latest(&file, &LATEST), Some(("2.1.355".to_owned(), 1_000)));
        assert_eq!(file.next_ms("claude", &LATEST, later), later + 3_600_000);
        assert_eq!(file.next_ms("claude", &LATEST, later - 1), 0, "the clock was set back");
        assert_eq!(file.next_ms("codex", &LATEST, later), 0, "another harness");
    }

    #[test]
    fn another_channel_is_another_answer() {
        let mut file = VersionsFile::default();
        file.record("claude", &LATEST, version::find("2.1.355").as_ref(), 7);
        assert_eq!((latest(&file, &STABLE), file.next_ms("claude", &STABLE, 7)), (None, 0));
        file.record("claude", &STABLE, None, 8);
        assert_eq!(latest(&file, &STABLE), None, "not the other channel's version");
        assert_eq!(file.next_ms("claude", &STABLE, 8), 8 + RETRY_MS, "nothing answered yet");
        assert_eq!(file.checks.len(), 1, "one entry per harness");
    }

    #[test]
    fn what_was_read_last_says_whether_a_harness_is_outdated() {
        let mut file = VersionsFile::default();
        let release = |text| version::find(text);
        let outdated = |file: &VersionsFile| {
            file.outdated("claude")
                .map(|(from, to)| (from.to_string(), to.to_string()))
        };
        assert!(
            !file.installed("claude", &LATEST, release("2.1.350").as_ref()),
            "never asked"
        );
        file.record("claude", &LATEST, release("2.1.355").as_ref(), 7);
        assert_eq!(outdated(&file), None, "the installed one is not known");
        assert!(file.installed("claude", &LATEST, release("2.1.350").as_ref()));
        assert!(
            !file.installed("claude", &LATEST, release("2.1.350").as_ref()),
            "no news"
        );
        let behind = Some(("2.1.350".to_owned(), "2.1.355".to_owned()));
        assert_eq!(outdated(&file), behind);
        file.record("claude", &LATEST, None, 8);
        assert_eq!(outdated(&file), behind, "a failure keeps both");
        assert!(
            !file.installed("claude", &STABLE, release("2.1.355").as_ref()),
            "another channel"
        );
        assert_eq!(outdated(&file), behind);
        assert_eq!(file.outdated("codex"), None);
        assert!(file.installed("claude", &LATEST, release("2.1.355").as_ref()));
        assert_eq!(outdated(&file), None, "current");
        assert!(file.installed("claude", &LATEST, None));
        assert_eq!(outdated(&file), None, "not zookeepr's to update");
    }

    /// One updater a harness; after a reboot, or once its process is gone, it is no longer there.
    #[test]
    fn the_updaters_noted_are_those_that_run() {
        let updater = |harness: &str, pid, boot: &str| Updater {
            harness: harness.to_owned(),
            pid,
            start: 7,
            boot: Some(boot.to_owned()),
            until_ms: 9,
        };
        let mut file = VersionsFile::default();
        for (harness, pid, boot) in [
            ("pi", 1, "b"),
            ("omp", 2, "b"),
            ("codex", 3, "a"),
            ("claude", 4, "b"),
            ("pi", 5, "b"),
        ] {
            file.note(updater(harness, pid, boot));
        }
        let pids = |file: &VersionsFile| file.updaters.iter().map(|one| one.pid).collect::<Vec<_>>();
        assert_eq!(pids(&file), [2, 3, 4, 5]);
        file.keep_running(Some("b"), |one| one.pid != 4);
        assert_eq!(pids(&file), [2, 5]);
        assert!(file.forget("omp") && !file.forget("omp"));
        assert_eq!(pids(&file), [5]);
        file.keep_running(None, |_| true);
        assert_eq!(pids(&file), [0; 0]);
    }
}
