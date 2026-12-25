//! zookeepr's own releases (D55): the version order, what the release check answers the app, and where it asks. The
//! requests are made by `zookeepr app-update check|fetch` (`zookeepr::update`), which the app starts.

use std::cmp::Ordering;
use std::fmt;

use serde::{Deserialize, Serialize};

/// Another place to ask and download from (`http://…` or `https://…`), for tests and for trying a release before it is
/// published: `<url>/releases` answers as GitHub's API, `<url>/download/v<version>/<file>` serves the files, and
/// `<url>/releases/latest`, which may be missing, redirects to `…/releases/tag/v<version>` as github.com does.
pub const URL_VAR: &str = "ZOOKEEPR_UPDATE_URL";

/// The file that marks the folder of a download as the updater's: the app deletes no folder without it. `install.ps1`
/// writes it too when it reports a failure.
pub const MARK: &str = ".zookeepr-update";

/// Where releases are looked up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// zookeepr's repository on GitHub.
    GitHub,
    /// The server [`URL_VAR`] names, without a `/` at its end.
    Server(String),
}

impl Source {
    /// The source for a process with the variables `get` reads. `None`: never ask. An instance with its own
    /// `ZOOKEEPR_HOME` (a dev build, a test) asks nobody but a configured server.
    pub fn of(get: impl Fn(&str) -> Option<String>) -> Option<Source> {
        let set = |key| get(key).filter(|value| !value.is_empty());
        if let Some(url) = set(URL_VAR) {
            let known = url.starts_with("http://") || url.starts_with("https://");
            return known.then(|| Source::Server(url.trim_end_matches('/').to_owned()));
        }
        set("ZOOKEEPR_HOME").is_none().then_some(Source::GitHub)
    }
}

/// A released version, `major.minor.patch[-pre]`, ordered as semver orders it (a pre-release comes before its release).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Version {
    numbers: [u32; 3],
    pre: Option<String>,
}

/// The longest pre-release accepted.
const PRE_MAX: usize = 64;

impl Version {
    /// Reads exactly one version, with or without the tag's `v`. Anything else, build metadata too, is none: the text
    /// becomes part of addresses and file names.
    pub fn parse(text: &str) -> Option<Version> {
        let text = text.strip_prefix('v').unwrap_or(text);
        let (numbers, pre) = match text.split_once('-') {
            Some((numbers, pre)) => (numbers, Some(pre)),
            None => (text, None),
        };
        let mut parts = numbers.split('.').map(|part| {
            let digits = !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
            digits.then(|| part.parse::<u32>().ok()).flatten()
        });
        let numbers = [parts.next()??, parts.next()??, parts.next()??];
        let named = |pre: &str| {
            pre.len() <= PRE_MAX
                && pre
                    .split('.')
                    .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        };
        if parts.next().is_some() || !pre.is_none_or(named) {
            return None;
        }
        Some(Version {
            numbers,
            pre: pre.map(str::to_owned),
        })
    }

    /// Major, minor and patch.
    pub fn numbers(&self) -> [u32; 3] {
        self.numbers
    }

    /// `alpha.3` of `0.1.0-alpha.3`.
    pub fn pre(&self) -> Option<&str> {
        self.pre.as_deref()
    }

    pub fn is_pre(&self) -> bool {
        self.pre.is_some()
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [major, minor, patch] = self.numbers;
        write!(f, "{major}.{minor}.{patch}")?;
        self.pre.as_ref().map_or(Ok(()), |pre| write!(f, "-{pre}"))
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.numbers
            .cmp(&other.numbers)
            .then_with(|| match (&self.pre, &other.pre) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => pre_order(a, b),
            })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl TryFrom<String> for Version {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        Version::parse(&text).ok_or_else(|| format!("{text:?} is no version"))
    }
}

impl From<Version> for String {
    fn from(version: Version) -> String {
        version.to_string()
    }
}

/// Semver's order of two pre-releases: part by part, numbers by value and before words, the shorter one first.
fn pre_order(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.split('.'), b.split('.'));
    loop {
        let order = match (a.next(), b.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => Ordering::Less,
            (Some(_), None) => Ordering::Greater,
            (Some(a), Some(b)) => match (a.parse::<u64>(), b.parse::<u64>()) {
                (Ok(a), Ok(b)) => a.cmp(&b),
                (Ok(_), Err(_)) => Ordering::Less,
                (Err(_), Ok(_)) => Ordering::Greater,
                (Err(_), Err(_)) => a.cmp(b),
            },
        };
        if order != Ordering::Equal {
            return order;
        }
    }
}

/// A release as the app shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    pub version: Version,
    /// The points of its notes' "In short", as plain text.
    #[serde(default)]
    pub in_short: Vec<String>,
}

/// What the release list means for a build.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Answer {
    /// The newest release this build is offered; `None` when it is the newest itself.
    pub newer: Option<Release>,
    /// The release this build is.
    pub running: Option<Release>,
}

/// What `zookeepr app-update check [<known>]` prints.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Checked {
    /// The release list was read.
    Listed(Answer),
    /// The latest release is still `<known>`; the list was not read.
    Unchanged,
}

/// What it prints instead when it got no answer, with exit code 1 and the detail as one line on stderr.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckFailure {
    /// Nothing, or not all of it, came back.
    Unreachable,
    /// The server takes no request from this address for this long.
    Refused { wait_s: u64 },
    /// It answered something else than releases.
    Unusable,
    /// The check itself did not run.
    Local,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_ordered_as_semver_orders_them() {
        let ordered = [
            "0.1.0-alpha",
            "0.1.0-alpha.2",
            "0.1.0-alpha.10",
            "0.1.0-alpha.beta",
            "0.1.0-beta.1",
            "0.1.0",
            "0.1.1-alpha.1",
            "0.1.10",
            "0.2.0",
            "1.0.0",
        ];
        let versions: Vec<Version> = ordered.iter().map(|text| Version::parse(text).unwrap()).collect();
        for (at, a) in versions.iter().enumerate() {
            for (other, b) in versions.iter().enumerate() {
                assert_eq!(a.partial_cmp(b), Some(at.cmp(&other)), "{a} and {b}");
            }
        }
    }

    /// The version ends up in addresses and paths: only a whole, plain version is one.
    #[test]
    fn only_a_whole_version_is_read() {
        let longest = format!("1.2.3-{}", "a".repeat(PRE_MAX));
        for text in ["0.1.0-alpha.3", "10.20.30", "1.0.0-rc-1.x", &longest] {
            let version = Version::parse(text).expect(text);
            assert_eq!(version.to_string(), text);
            let [major, minor, patch] = version.numbers();
            let pre = version.pre().map_or(String::new(), |pre| format!("-{pre}"));
            assert_eq!(format!("{major}.{minor}.{patch}{pre}"), text);
            assert_eq!(Version::parse(&format!("v{text}")), Some(version.clone()));
            assert_eq!(version.is_pre(), text.contains('-'));
        }
        for text in [
            "",
            "v",
            "nightly",
            "1.2",
            "1.2.3.4",
            "1..3",
            "+1.2.3",
            "1.2.3-",
            "1.2.3-a..b",
            "1.2.3+build",
            "1.2.3 ",
            "1.2.3-../../x",
            "1.2.3-a/b",
            "99999999999.0.0",
            &format!("{longest}a"),
        ] {
            assert_eq!(Version::parse(text), None, "{text:?}");
        }
        assert!(serde_json::from_str::<Version>("\"latest\"").is_err());
        let json = "\"0.1.0-alpha.3\"";
        let version: Version = serde_json::from_str(json).unwrap();
        assert_eq!(serde_json::to_string(&version).unwrap(), json);
    }

    #[test]
    fn an_own_home_asks_nobody_but_a_configured_server() {
        let of = |vars: &[(&str, &str)]| {
            Source::of(|key| vars.iter().find(|(k, _)| *k == key).map(|(_, v)| (*v).to_owned()))
        };
        assert_eq!(of(&[]), Some(Source::GitHub));
        assert_eq!(of(&[("ZOOKEEPR_HOME", ""), (URL_VAR, "")]), Some(Source::GitHub));
        assert_eq!(of(&[("ZOOKEEPR_HOME", "/src/.dev-home")]), None);
        let server = Some(Source::Server("http://127.0.0.1:8080".into()));
        assert_eq!(of(&[(URL_VAR, "http://127.0.0.1:8080/")]), server);
        assert_eq!(
            of(&[("ZOOKEEPR_HOME", "/h"), (URL_VAR, "http://127.0.0.1:8080")]),
            server
        );
        // A mistyped server never falls back to GitHub.
        assert_eq!(of(&[(URL_VAR, "file:///srv/releases")]), None);
    }
}
