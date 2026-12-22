//! `agent-versions.json` (PLAN §State files): what the harnesses' publishers answered last, so each is asked at most
//! once a day, also across core restarts. Pure: the file's shape and when to ask again.

use serde::{Deserialize, Serialize};
use zookeepr_proto::statefile::StateFile;

use super::version::{self, Release};
use crate::agent::harness::Published;
use crate::store::Schema;

pub const VERSION: u32 = StateFile::AgentVersions.version();
pub const SCHEMA: Schema = Schema::new(VERSION);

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
}

/// `agent-versions.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionsFile {
    pub version: u32,
    #[serde(default)]
    pub checks: Vec<Check>,
}

impl Default for VersionsFile {
    fn default() -> Self {
        Self {
            version: VERSION,
            checks: Vec::new(),
        }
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
            .map(|check| (check.latest.clone(), check.at_ms));
        let (latest, at_ms) = match answer {
            Some(release) => (Some(release.to_string()), now_ms),
            None => kept.unwrap_or_default(),
        };
        self.checks.retain(|check| check.harness != harness);
        self.checks.push(Check {
            harness: harness.to_owned(),
            source: source(published),
            latest,
            at_ms,
            tried_ms: now_ms,
        });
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
        assert_eq!(file.next_ms("claude", &LATEST, 1_000), 1_000 + DAY_MS);
        assert_eq!(latest(&file, &LATEST), Some(("2.1.355".to_owned(), 1_000)));

        let later = 1_000 + DAY_MS;
        file.record("claude", &LATEST, None, later);
        assert_eq!(latest(&file, &LATEST), Some(("2.1.355".to_owned(), 1_000)));
        assert_eq!(file.next_ms("claude", &LATEST, later), later + RETRY_MS);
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
}
