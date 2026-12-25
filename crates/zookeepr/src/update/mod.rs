//! The app's own update (D55): which release is newer, its "In short", and the files an install needs with the check
//! against the release's `SHA256SUMS`. Pure; the requests and the files are [`sys`], which the app runs as
//! `zookeepr app-update check [<known>]` and `zookeepr app-update fetch <version> <dir>` (hidden; `zookeepr update check` is
//! the user's and asks the app). The install itself is the release's
//! own `install.sh` / `install.ps1` (`--update`, `-Update`), which the app starts.
//!
//! `SHA256SUMS` comes from the same release as the files: the check catches a damaged or incomplete download, not a
//! release somebody else published (docs/security.md).

pub mod sys;

use serde::Deserialize;
use serde_json::Value;
use zookeepr_proto::release::{Answer, Release, Source, Version};
use zookeepr_proto::text::{hidden, joiner};

use crate::usage::http::{RETRY_AFTER_CAP, parse_retry_after};

/// The verbs `main` hands to [`sys::run`].
pub const NOUN: &str = "app-update";
pub const CHECK: &str = "check";
pub const FETCH: &str = "fetch";
/// What [`NOUN`] was called up to alpha 5, whose app runs it until it is started again: after an install beside it the
/// program is this one already. To be deleted after alpha 7, with [`sys::run_for_alpha_5`].
pub const NOUN_OF_ALPHA_5: &str = "update";

const API: &str = "https://api.github.com/repos/MojangPlsFix/zookeepr/releases";
const PAGES: &str = "https://github.com/MojangPlsFix/zookeepr/releases";
/// Releases one check looks at, newest first: enough to find the newest finished one behind a run of alphas.
const PER_PAGE: u32 = 20;
/// What GitHub asks to wait at least when it refuses without saying how long.
const UNSAID_WAIT_S: u64 = 60;
/// The list of the hashes of a release's other files.
pub const SUMS: &str = "SHA256SUMS";
/// At most this many points of an "In short" are shown (`ci/release-changes.py` allows as many) …
const POINTS: usize = 6;
/// … each cut to this many characters.
const POINT_CHARS: usize = 300;

/// The release list's address.
pub fn list_url(source: &Source) -> String {
    let base = match source {
        Source::GitHub => API.to_owned(),
        Source::Server(url) => format!("{url}/releases"),
    };
    format!("{base}?per_page={PER_PAGE}")
}

/// The page that redirects to the latest release. It is no part of the API: GitHub does not count it against the 60
/// requests an hour that everybody behind one address shares, and it answers without a body.
pub fn latest_url(source: &Source) -> String {
    match source {
        Source::GitHub => format!("{PAGES}/latest"),
        Source::Server(url) => format!("{url}/releases/latest"),
    }
}

/// The version [`latest_url`] redirects to; `None` when `location` names none (a repository without a release).
pub fn latest_of(location: &str) -> Option<Version> {
    Version::parse(location.rsplit_once("/releases/tag/")?.1)
}

/// What a refusal says about when to come back: `Retry-After`, `X-RateLimit-Remaining` and `X-RateLimit-Reset`.
#[derive(Clone, Copy, Debug, Default)]
pub struct Limits<'a> {
    pub retry_after: Option<&'a str>,
    pub remaining: Option<&'a str>,
    /// Unix seconds.
    pub reset: Option<&'a str>,
}

/// The seconds to wait when `status` refuses this address for asking too often, at most a day; `None` when it does not.
/// A 403 without a word about that is another kind of no (a proxy's).
pub fn refusal(status: u16, limits: Limits<'_>, now_unix_ms: i64) -> Option<u64> {
    if !matches!(status, 403 | 429) {
        return None;
    }
    let after = limits
        .retry_after
        .and_then(|raw| parse_retry_after(raw, now_unix_ms))
        .map(|wait| wait.as_secs());
    let reset = || {
        let at: i64 = limits.reset.filter(|_| limits.remaining == Some("0"))?.parse().ok()?;
        // The second it names is still refused.
        let wait = at.saturating_sub(now_unix_ms.div_euclid(1000)).saturating_add(1);
        Some(u64::try_from(wait).unwrap_or(0).min(RETRY_AFTER_CAP.as_secs()))
    };
    after.or_else(reset).or((status == 429).then_some(UNSAID_WAIT_S))
}

/// The address of `file` of release `version`.
pub fn file_url(source: &Source, version: &Version, file: &str) -> String {
    match source {
        Source::GitHub => format!("{PAGES}/download/v{version}/{file}"),
        Source::Server(url) => format!("{url}/download/v{version}/{file}"),
    }
}

/// The release files an install on this OS needs besides [`SUMS`]: the installer and the archive it installs.
pub fn files(windows: bool, version: &Version) -> [String; 2] {
    if windows {
        [
            "install.ps1".to_owned(),
            format!("zookeepr-{version}-windows-x86_64.zip"),
        ]
    } else {
        [
            "install.sh".to_owned(),
            format!("zookeepr-{version}-linux-x86_64.tar.gz"),
        ]
    }
}

/// One entry of the release list, as GitHub's API answers it.
#[derive(Deserialize)]
struct Listed {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    body: Option<String>,
}

/// What the release list `body` means for a build of version `running`. A pre-release is offered only to a pre-release.
/// Entries that are no version of zookeepr are skipped.
///
/// # Errors
/// `body` is no release list.
pub fn answer(body: &[u8], running: &Version) -> Result<Answer, String> {
    let list: Vec<Value> = serde_json::from_slice(body).map_err(|e| format!("the release list is unreadable: {e}"))?;
    let mut answer = Answer::default();
    for listed in list
        .into_iter()
        .filter_map(|entry| serde_json::from_value::<Listed>(entry).ok())
    {
        let Some(version) = Version::parse(&listed.tag_name).filter(|_| !listed.draft) else {
            continue;
        };
        let release = |version| Release {
            version,
            in_short: in_short(listed.body.as_deref().unwrap_or_default()),
        };
        let offered = running.is_pre() || !(version.is_pre() || listed.prerelease);
        let newest = answer.newer.as_ref().map_or(running, |newer| &newer.version);
        if offered && version > *newest {
            answer.newer = Some(release(version));
        } else if version == *running {
            answer.running = Some(release(version));
        }
    }
    Ok(answer)
}

/// The points under `### In short` of a release's notes, as plain text.
pub fn in_short(notes: &str) -> Vec<String> {
    let section = notes
        .lines()
        .skip_while(|line| line.trim_end() != "### In short")
        .skip(1)
        .take_while(|line| !line.starts_with('#'));
    let mut points: Vec<String> = Vec::new();
    for line in section {
        if let Some(point) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            points.push(point.to_owned());
        } else if let Some(point) = points.last_mut().filter(|_| line.starts_with(' ')) {
            // A point wrapped in the source.
            point.push(' ');
            point.push_str(line.trim());
        }
    }
    points.truncate(POINTS);
    points
        .iter()
        .map(|point| plain(point))
        .filter(|point| !point.is_empty())
        .collect()
}

/// `markdown` of one point as one line of plain text: links as their text, no emphasis or code marks, nothing invisible.
fn plain(markdown: &str) -> String {
    let mut text = String::new();
    let mut rest = markdown;
    while let Some(at) = rest.find('[') {
        text.push_str(&rest[..at]);
        rest = &rest[at..];
        let link = rest
            .split_once("](")
            .and_then(|(label, target)| Some((&label[1..], target.split_once(')')?.1)));
        match link {
            Some((label, after)) => {
                text.push_str(label);
                rest = after;
            }
            None => {
                text.push('[');
                rest = &rest[1..];
            }
        }
    }
    text.push_str(rest);
    let text = text.replace("**", "").replace('`', "");
    let mut chars = text
        .trim()
        .chars()
        .filter(|c| !(c.is_control() || hidden(*c) || joiner(*c)));
    let mut shown: String = chars.by_ref().take(POINT_CHARS).collect();
    if chars.next().is_some() {
        shown.push('…');
    }
    shown
}

/// The hash `sums` (`<sha256>  <name>` lines, a `*` before a name allowed) lists for `file`, in lower case.
pub fn listed_hash(sums: &str, file: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let (hash, name) = line.trim().split_once(char::is_whitespace)?;
        let name = name.trim_start();
        let hex = hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit());
        (hex && name.strip_prefix('*').unwrap_or(name) == file).then(|| hash.to_ascii_lowercase())
    })
}

/// Holds `file`, whose content has the hash `got`, against `sums`.
///
/// # Errors
/// What to tell the user: the release does not list the file, or the file is not the listed one.
pub fn verify(sums: &str, file: &str, got: &str) -> Result<(), String> {
    match listed_hash(sums, file) {
        Some(want) if want == got => Ok(()),
        Some(_) => Err(format!(
            "the downloaded {file} is damaged: its checksum is not the one the release lists"
        )),
        None => Err(format!("the release lists no checksum for {file}")),
    }
}

#[cfg(test)]
mod tests;
