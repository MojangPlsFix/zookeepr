//! The app's own update (D55; AC-PKG-30, AC-PKG-31, AC-RAIL-24, AC-STATE-27): what the release check means for the
//! notice, what the card says, and where "Update now" stands. Pure; `ui/root/updates.rs` runs the check, the download
//! and the installer (`update_sys.rs`) and feeds their results back.
//!
//! - A newer release is one notification ([`Updates::answered`]) and stays on the rail until it runs.
//! - "Update now" downloads, installs and starts the app again; each step can fail, which leaves the installed version
//!   and a reason on the card.
//! - After an update the release's "In short" shows once ([`Card`] of kind news).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use zookeepr_proto::release::{Answer, Release, Version};

/// Between two checks of a running app: a day.
pub const CHECK_EVERY_MS: u64 = 86_400_000;
/// After a failed check a window that gains focus asks again, five minutes later at the earliest: an app started at login
/// is often there before the network.
pub const RETRY_MS: u64 = 300_000;
/// What `install.ps1` leaves in the install dir it made (its `$OptionsFile`).
pub const OPTIONS_FILE: &str = "install-options.json";
/// What `install.sh` leaves in the install dir it made (its `MANIFEST_NAME`).
pub const MANIFEST_FILE: &str = ".install-manifest";
/// The release's installer, run by hand (README).
pub const COMMAND: &str = if cfg!(windows) {
    "irm https://github.com/MojangPlsFix/zookeepr/releases/latest/download/install.ps1 | iex"
} else {
    "curl -fsSL https://github.com/MojangPlsFix/zookeepr/releases/latest/download/install.sh | bash"
};

/// `copy.update_title`, `{version}` the release.
pub const TITLE: &str = "zookeepr {version} is available";
/// `copy.update_news_title`.
pub const NEWS_TITLE: &str = "Updated to zookeepr {version}";
/// `copy.update_toast_body`.
pub const TOAST_BODY: &str = "Open zookeepr to see what is new and to update.";
/// `copy.update_keeps_running`.
pub const KEEPS_RUNNING: &str = "zookeepr restarts. Your terminals keep running.";
/// `copy.update_downloading`.
pub const DOWNLOADING: &str = "Downloading…";
/// `copy.update_installing`.
pub const INSTALLING: &str = "Installing…";
/// `copy.update_failed`, `{why}` the reason.
pub const FAILED: &str = "The update failed, nothing was changed: {why}";
/// `copy.update_by_hand`.
pub const BY_HAND: &str = "zookeepr cannot replace this installation. Update it the way you installed it, or run:";

/// What `ui.json` keeps about updates.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Memory {
    /// The newer release last found, so that it shows again without asking; once it runs, until there is a newer one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offer: Option<Release>,
    /// The newest version a notification was raised for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notified: Option<Version>,
    /// The version that last ran and had its "In short" shown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seen: Option<Version>,
}

/// Where "Update now" stands.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    #[default]
    Idle,
    Downloading,
    Installing,
    Failed(String),
}

/// What a click on the card's button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Update,
    /// Copies [`COMMAND`].
    Copy,
    Close,
}

impl Action {
    /// `copy.update_action`, `copy.update_copy_action`, `copy.update_close_action`.
    pub const fn label(self) -> &'static str {
        match self {
            Action::Update => "Update now",
            Action::Copy => "Copy command",
            Action::Close => "Close",
        }
    }
}

/// What the update card shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub title: String,
    /// The release's "In short".
    pub points: Vec<String>,
    pub note: Option<String>,
    /// The note is a failure.
    pub failed: bool,
    pub command: Option<&'static str>,
    /// `None` while the update runs.
    pub action: Option<Action>,
}

/// The app's update state.
#[derive(Clone, Debug)]
pub struct Updates {
    running: Version,
    memory: Memory,
    stage: Stage,
    /// The running release's "In short", still to be shown.
    news: Option<Release>,
    /// The failure of [`Stage::Failed`] was not on screen yet.
    failure_unseen: bool,
    /// The app was updated, and its "In short" is not known yet.
    news_wanted: bool,
    /// `[app] check_updates`.
    enabled: bool,
    /// The app can replace its own installation.
    replaceable: bool,
    /// The last check: when it was made (Unix ms), and whether it was answered; `None` while it runs.
    last: Option<(u64, Option<bool>)>,
}

impl Updates {
    /// The state of a starting app of version `running`; `failure` is what an installer that ran while no app did left.
    pub fn new(running: Version, memory: Memory, enabled: bool, replaceable: bool, failure: Option<String>) -> Updates {
        let updated = memory.seen.as_ref().is_some_and(|seen| *seen < running);
        let news = memory
            .offer
            .clone()
            .filter(|offer| enabled && updated && offer.version == running && !offer.in_short.is_empty());
        let mut updates = Updates {
            news_wanted: updated && news.is_none() && enabled,
            news,
            stage: Stage::Idle,
            failure_unseen: false,
            running,
            memory,
            enabled,
            replaceable,
            last: None,
        };
        if updates.news.is_none() && !updates.news_wanted {
            updates.settle();
        }
        if let Some(why) = failure.filter(|_| updates.offer().is_some()) {
            updates.fail(why);
        }
        updates
    }

    pub fn memory(&self) -> &Memory {
        &self.memory
    }

    pub fn stage(&self) -> &Stage {
        &self.stage
    }

    /// The newer release to show, while the check is on.
    pub fn offer(&self) -> Option<&Release> {
        self.memory
            .offer
            .as_ref()
            .filter(|offer| self.enabled && offer.version > self.running)
    }

    /// `[app] check_updates` was read again; true when it was turned on, which asks at once. Turned off, the running
    /// version's news go too, for good.
    pub fn enable(&mut self, on: bool) -> bool {
        let turned_on = on && !self.enabled;
        self.enabled = on;
        if !on {
            self.news = None;
            self.news_wanted = false;
            self.settle();
        }
        turned_on
    }

    /// A check starts.
    pub fn asked(&mut self, now_ms: u64) {
        self.last = Some((now_ms, None));
    }

    /// The check that ran failed: nothing changes, and it is repeated sooner ([`Updates::due`]).
    pub fn unanswered(&mut self) {
        self.last = self.last.map(|(at, _)| (at, Some(false)));
    }

    /// Whether a window that gains focus asks again: the last answer is a day old (the timer stands still while the
    /// computer sleeps), or the last check failed a while ago.
    pub fn due(&self, now_ms: u64) -> bool {
        self.last.is_some_and(|(at, answered)| {
            let wait = match answered {
                None => return false,
                Some(true) => CHECK_EVERY_MS,
                Some(false) => RETRY_MS,
            };
            now_ms.saturating_sub(at) >= wait
        })
    }

    /// The check answered: the version to raise a notification for, once per version. What an update in progress
    /// installs does not change under it.
    pub fn answered(&mut self, answer: Answer) -> Option<Version> {
        self.last = self.last.map(|(at, _)| (at, Some(true)));
        if self.news_wanted {
            self.news_wanted = false;
            self.news = answer
                .running
                .filter(|r| r.version == self.running && !r.in_short.is_empty());
            if self.news.is_none() {
                self.settle();
            }
        }
        if self.busy() {
            return None;
        }
        // The running version's own release stays: should an installer put the version before it back, that one has
        // something to say why about.
        let own = self.memory.offer.take().filter(|offer| offer.version == self.running);
        self.memory.offer = answer.newer.or(own);
        let version = self.offer()?.version.clone();
        if self.memory.notified.as_ref().is_some_and(|told| *told >= version) {
            return None;
        }
        self.memory.notified = Some(version.clone());
        Some(version)
    }

    fn busy(&self) -> bool {
        matches!(self.stage, Stage::Downloading | Stage::Installing)
    }

    /// "Update now": the version to download, unless an update runs already or none can.
    pub fn start(&mut self) -> Option<Version> {
        if self.busy() || !self.replaceable {
            return None;
        }
        let version = self.offer()?.version.clone();
        self.stage = Stage::Downloading;
        Some(version)
    }

    /// The step under way ended; true when the next one follows: the installer after the download, the restart after
    /// the installer.
    pub fn stepped(&mut self, done: Result<(), String>) -> bool {
        match done {
            Err(why) => self.fail(why),
            // The installer's own end leaves it there: the app quits.
            Ok(()) => self.stage = Stage::Installing,
        }
        self.busy()
    }

    fn fail(&mut self, why: String) {
        self.stage = Stage::Failed(why);
        self.failure_unseen = true;
    }

    /// Whether the card says something the user must not have to look for: the running version's "In short", or why an
    /// update failed.
    pub fn unseen(&self) -> bool {
        self.news.is_some() || self.failure_unseen
    }

    /// The card, the running version's news first; `None` when there is neither news nor a newer release.
    pub fn card(&self) -> Option<Card> {
        if let Some(news) = &self.news {
            return Some(Card {
                title: NEWS_TITLE.replace("{version}", &news.version.to_string()),
                points: news.in_short.clone(),
                note: None,
                failed: false,
                command: None,
                action: Some(Action::Close),
            });
        }
        let offer = self.offer()?;
        let (note, command, action) = match &self.stage {
            _ if !self.replaceable => (BY_HAND.to_owned(), Some(COMMAND), Some(Action::Copy)),
            Stage::Idle => (KEEPS_RUNNING.to_owned(), None, Some(Action::Update)),
            Stage::Downloading => (DOWNLOADING.to_owned(), None, None),
            Stage::Installing => (INSTALLING.to_owned(), None, None),
            Stage::Failed(why) => (FAILED.replace("{why}", why), None, Some(Action::Update)),
        };
        Some(Card {
            title: TITLE.replace("{version}", &offer.version.to_string()),
            points: offer.in_short.clone(),
            note: Some(note),
            failed: matches!(self.stage, Stage::Failed(_)),
            command,
            action,
        })
    }

    /// The card is on screen: its news never show again after a restart.
    pub fn card_opened(&mut self) {
        self.failure_unseen = false;
        if self.news.is_some() {
            self.settle();
        }
    }

    /// The card is closed: what it says next is about a newer release.
    pub fn card_closed(&mut self) {
        self.news = None;
    }

    fn settle(&mut self) {
        self.memory.seen = Some(self.running.clone());
    }
}

/// The installation of the app at `exe` as its installer laid it out: where that installer puts the next one, and the
/// folders it writes to. `None` when no installer of ours made it (a package, an unpacked archive, a build).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installation {
    /// Windows: the install dir (`-InstallDir`). Linux: the data dir above it (`$XDG_DATA_HOME`).
    pub target: PathBuf,
    pub app: PathBuf,
    pub writes: Vec<PathBuf>,
}

impl Installation {
    pub fn of(exe: &Path, windows: bool, is_file: impl Fn(&Path) -> bool) -> Option<Installation> {
        let bin = exe.parent()?;
        if windows {
            // The whole folder is swapped, so its parent is written to.
            return is_file(&bin.join(OPTIONS_FILE)).then(|| Installation {
                target: bin.to_owned(),
                app: exe.to_owned(),
                writes: bin.parent().into_iter().chain([bin]).map(Path::to_owned).collect(),
            });
        }
        let dest = bin.parent()?;
        let data = dest.parent()?;
        let ours = bin.ends_with("zookeepr/bin") && is_file(&dest.join(MANIFEST_FILE));
        ours.then(|| Installation {
            target: data.to_owned(),
            app: exe.to_owned(),
            writes: vec![bin.to_owned()],
        })
    }
}

/// The reason an installer gave: the last line it wrote, without its own name.
pub fn reason(output: &str) -> Option<String> {
    let line = output.lines().map(str::trim).rfind(|line| !line.is_empty())?;
    let line = ["install.sh: ", "install.ps1: "]
        .iter()
        .find_map(|name| line.strip_prefix(name))
        .unwrap_or(line);
    Some(super::status::sanitize_msg(line))
}

/// `text` as a PowerShell string literal. PowerShell also ends one at a typographic single quote.
pub fn ps_quote(text: &str) -> String {
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('\'');
    for c in text.chars() {
        if matches!(c, '\'' | '\u{2018}'..='\u{201b}') {
            quoted.push(c);
        }
        quoted.push(c);
    }
    quoted.push('\'');
    quoted
}

#[cfg(test)]
#[path = "update_tests.rs"]
mod tests;
