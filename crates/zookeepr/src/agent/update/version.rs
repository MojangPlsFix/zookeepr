//! The version of a harness: read out of what its `--version` prints or its publisher answers, and ordered as semver
//! orders it (a pre-release comes before its release; build metadata does not count).

use std::cmp::Ordering;
use std::fmt;

use crate::agent::harness::Version;

/// The longest pre-release kept; a longer one is no version.
const PRE_MAX: usize = 64;

/// A released version, `major.minor.patch[-pre]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub numbers: Version,
    /// `canary.1` of `19.4.11-canary.1`.
    pub pre: Option<String>,
}

impl fmt::Display for Release {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Version(major, minor, patch) = self.numbers;
        write!(f, "{major}.{minor}.{patch}")?;
        self.pre.as_ref().map_or(Ok(()), |pre| write!(f, "-{pre}"))
    }
}

impl Ord for Release {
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

impl PartialOrd for Release {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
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

/// The first version in `text`: `2.1.295 (Claude Code)`, `codex-cli 0.163.0`, `rust-v0.179.0`.
pub fn find(text: &str) -> Option<Release> {
    let bytes = text.as_bytes();
    (0..bytes.len())
        .filter(|&at| bytes[at].is_ascii_digit())
        .filter(|&at| at == 0 || !(bytes[at - 1].is_ascii_digit() || bytes[at - 1] == b'.'))
        .find_map(|at| release(&text[at..]))
}

/// The version `text` starts with.
fn release(text: &str) -> Option<Release> {
    let (major, rest) = number(text)?;
    let (minor, rest) = number(rest.strip_prefix('.')?)?;
    let (patch, rest) = number(rest.strip_prefix('.')?)?;
    let pre = match rest.strip_prefix('-') {
        Some(tail) => {
            let end = tail
                .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '-')))
                .unwrap_or(tail.len());
            Some(tail[..end].trim_end_matches('.'))
        }
        None => None,
    };
    if pre.is_some_and(|pre| pre.is_empty() || pre.len() > PRE_MAX) {
        return None;
    }
    Some(Release {
        numbers: Version(major, minor, patch),
        pre: pre.map(str::to_owned),
    })
}

/// The number `text` starts with, and what follows it.
fn number(text: &str) -> Option<(u32, &str)> {
    let end = text.find(|c: char| !c.is_ascii_digit()).unwrap_or(text.len());
    Some((text[..end].parse().ok()?, &text[end..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(text: &str) -> Option<String> {
        find(text).map(|release| release.to_string())
    }

    #[test]
    fn the_version_is_found_in_what_the_harnesses_print() {
        for (text, want) in [
            ("2.1.295 (Claude Code)", "2.1.295"),
            ("codex-cli 0.163.0\n", "0.163.0"),
            ("rust-v0.179.0", "0.179.0"),
            ("omp/19.4.11-canary.1 linux", "19.4.11-canary.1"),
            ("0.180.0-alpha.12.1", "0.180.0-alpha.12.1"),
            ("1.2.3+build.7", "1.2.3"),
            ("version 1.2.3.", "1.2.3"),
            ("node 22, pi 1.11.0", "1.11.0"),
        ] {
            assert_eq!(shown(text).as_deref(), Some(want), "{text}");
        }
        let longest = format!("1.2.3-{}", "a".repeat(PRE_MAX));
        assert_eq!(shown(&longest).as_ref(), Some(&longest));
        let long = format!("1.2.3-{}", "a".repeat(PRE_MAX + 1));
        for text in [
            "",
            "unknown",
            "1.2",
            "v2",
            "1.2.",
            "99999999999.1.1",
            "99999999999.1.2.3",
            "1.2.3-",
            "<html>",
            &long,
        ] {
            assert_eq!(shown(text), None, "{text}");
        }
    }

    #[test]
    fn versions_are_ordered_as_semver_orders_them() {
        let ordered = [
            "0.99.9",
            "1.0.0-alpha",
            "1.0.0-alpha.1",
            "1.0.0-alpha.beta",
            "1.0.0-beta.2",
            "1.0.0-beta.11",
            "1.0.0",
            "1.0.1-canary.1",
            "1.0.1",
            "1.0.10",
            "1.2.0",
        ];
        let releases: Vec<Release> = ordered.iter().map(|text| find(text).unwrap()).collect();
        for (at, a) in releases.iter().enumerate() {
            for (other, b) in releases.iter().enumerate() {
                assert_eq!(a.cmp(b), at.cmp(&other), "{a} and {b}");
            }
        }
    }
}
