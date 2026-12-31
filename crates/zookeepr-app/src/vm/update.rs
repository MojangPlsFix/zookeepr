//! The app's own update (D55; AC-PKG-30, AC-PKG-31, AC-RAIL-24, AC-STATE-27): what the release check means for the
//! notice, what the card says, and where "Update now" stands. Pure; `ui/root/updates.rs` runs the check, the download
//! and the installer (`update_sys.rs`) and feeds their results back.
//!
//! - A newer release stays on the rail, in the tray menu and on the settings page until it runs; nothing interrupts the user.
//! - It asks at the start and then every hour ([`Updates::next_ms`], [`Updates::due`]), or when the user does; never twice at
//!   once ([`Updates::ask`]). The settings page says what came out ([`Updates::line`]).
//! - "Update now" downloads, installs and starts the app again; each step can fail, which leaves the installed version
//!   and a reason on the card.
//! - After an update the release's "In short" shows once ([`Card`] of kind news).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use zookeepr_proto::app_ask::{UpdateChecked, UpdateState};
use zookeepr_proto::release::{Answer, CheckFailure, Checked, Release, Version};

/// Between two checks of a running app: an hour …
pub const CHECK_EVERY_MS: u64 = 3_600_000;
/// … and at most this much more, by chance, so that the apps of one network do not all ask at once.
pub const SHIFT_MS: u64 = 300_000;
/// After a failed check a window that gains focus asks again, five minutes later at the earliest: an app started at login
/// is often there before the network.
pub const RETRY_MS: u64 = 300_000;
/// An agent that asks again within this time gets the same answer.
const FRESH_MS: u64 = 60_000;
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
/// `copy.update_keeps_running`.
pub const KEEPS_RUNNING: &str = "zookeepr restarts. Your terminals keep running.";
/// `copy.update_downloading`.
pub const DOWNLOADING: &str = "Downloading…";
/// `copy.update_installing`.
pub const INSTALLING: &str = "Installing…";
/// `copy.update_failed`, `{why}` the reason.
pub const FAILED: &str = "The update failed, nothing was changed: {why}";
/// The action that checks by hand.
pub const CHECK: &str = "update.check";
/// `copy.update_checking`: the row on the settings page, and the notice, while a check runs.
pub const CHECKING: &str = "Checking…";
/// `copy.update_none`.
pub const NONE: &str = "zookeepr is up to date.";
/// `copy.update_known`, `{version}` the release.
pub const KNOWN: &str = "{version} is available.";
/// `copy.update_check_failed`, `{why}` one of the reasons below.
pub const CHECK_FAILED: &str = "Could not check for updates. {why}";
/// `copy.update_check_reasons`.
pub const UNREACHABLE: &str = "GitHub could not be reached. Is this computer online?";
pub const REFUSED: &str = "GitHub takes no more requests from this network until {time}.";
pub const UNUSABLE: &str = "GitHub gave no usable answer. Try again later.";
pub const LOCAL: &str = "The check did not run. The log says why.";
/// `copy.update_last_checked`: what was last asked, and what was asked without an answer.
pub const LAST_CHECKED: &str = "Last checked: {time}.";
pub const LAST_TRIED: &str = "Last tried: {time}.";
/// `copy.update_not_checked`.
pub const NOT_CHECKED: &str = "Not checked since zookeepr started.";
/// `copy.update_development`.
pub const DEVELOPMENT: &str = "A development build is not offered updates.";
/// `copy.update_not_ours`: the row's words for [`BY_HAND`].
pub const NOT_OURS: &str =
    "zookeepr cannot replace this installation. Update it the way you installed it, or run the command.";
/// `copy.update_by_hand`.
pub const BY_HAND: &str = "zookeepr cannot replace this installation. Update it the way you installed it, or run:";

/// What `ui.json` keeps about updates.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Memory {
    /// The newer release last found, so that it shows again without asking; once it runs, until there is a newer one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offer: Option<Release>,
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

/// Why a check got no answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unanswered {
    pub why: CheckFailure,
    /// For the log.
    pub detail: String,
}

/// What the settings page says about the app's version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// The version that runs.
    pub version: String,
    pub about: String,
    /// A newer release is known.
    pub newer: bool,
    /// What can be done about it.
    pub action: Option<Action>,
    /// Whether this app can look for one.
    pub checks: bool,
}

impl Line {
    /// An app that never looks for updates.
    pub fn development(version: &str) -> Line {
        Line {
            version: version.to_owned(),
            about: DEVELOPMENT.to_owned(),
            newer: false,
            action: None,
            checks: false,
        }
    }
}

/// A check that ended.
#[derive(Clone, Copy, Debug)]
struct Ended {
    /// Unix ms.
    at: u64,
    failed: Option<CheckFailure>,
}

impl Ended {
    /// How long after it the next one is made, `failed_ms` after a failure; a refusal lasts as long as it says.
    fn wait_ms(&self, failed_ms: u64) -> u64 {
        match self.failed {
            None => CHECK_EVERY_MS,
            Some(CheckFailure::Refused { wait_s }) => wait_s.saturating_mul(1000).max(failed_ms),
            Some(_) => failed_ms,
        }
    }
}

/// What an app that never looks for updates tells an agent.
pub fn told_development(version: &str) -> UpdateChecked {
    UpdateChecked {
        installed: version.to_owned(),
        state: UpdateState::Unknown,
        newest: None,
        checked_ms: None,
        reason: Some(DEVELOPMENT.to_owned()),
    }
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
    /// The release was found by a check the user asked for: it shows with `enabled` off too.
    found_by_hand: bool,
    /// A check is under way, and whether the user waits for it.
    asking: Option<bool>,
    last: Option<Ended>,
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
            found_by_hand: false,
            asking: None,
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

    /// The newer release to show, while the check is on or after one by hand.
    pub fn offer(&self) -> Option<&Release> {
        self.newer().filter(|_| self.enabled || self.found_by_hand)
    }

    fn newer(&self) -> Option<&Release> {
        self.memory.offer.as_ref().filter(|offer| offer.version > self.running)
    }

    /// `[app] check_updates` was read again; true when it was turned on, which asks at once. Turned off, the running
    /// version's news go too, for good.
    pub fn enable(&mut self, on: bool) -> bool {
        let turned_on = on && !self.enabled;
        self.enabled = on;
        if !on {
            self.found_by_hand = false;
            self.news = None;
            self.news_wanted = false;
            self.settle();
        }
        turned_on
    }

    /// A check is wanted, by the user or by the clock; true when it is to be made. One that runs already answers both.
    pub fn ask(&mut self, by_hand: bool) -> bool {
        let runs = self.asking.is_some();
        self.asking = Some(by_hand || self.asking == Some(true));
        !runs
    }

    /// Whether a check runs.
    pub fn asking(&self) -> bool {
        self.asking.is_some()
    }

    /// Whether an agent that asks at `now_ms` gets the last answer instead of a new check: it is a moment old, or GitHub still
    /// refuses. Everybody behind one address shares what GitHub takes.
    pub fn answers(&self, now_ms: u64) -> bool {
        let wait = |last: &Ended| match last.failed {
            Some(CheckFailure::Refused { .. }) => last.wait_ms(FRESH_MS),
            _ => FRESH_MS,
        };
        self.last
            .as_ref()
            .is_some_and(|last| now_ms.saturating_sub(last.at) < wait(last))
    }

    /// What an agent is told of the last check. It knows the release with the check turned off too.
    pub fn told(&self, time: impl Fn(u64) -> String) -> UpdateChecked {
        let newer = self.newer().map(|newer| newer.version.to_string());
        let reason = self.why_unanswered(time);
        let answered = self.last.is_some() && reason.is_none();
        let installed = self.running.to_string();
        UpdateChecked {
            state: match newer {
                Some(_) => UpdateState::Newer,
                None if answered => UpdateState::Current,
                None => UpdateState::Unknown,
            },
            newest: newer.or_else(|| answered.then(|| installed.clone())),
            installed,
            checked_ms: self.last.map(|last| last.at),
            reason,
        }
    }

    /// Whether the user waits for the check that runs.
    pub fn asked_by_hand(&self) -> bool {
        self.asking == Some(true)
    }

    /// The latest release this app knows all about, which a check need not read again; `None` while it lacks its own
    /// "In short".
    pub fn known(&self) -> Option<Version> {
        let newest = self.newer().map_or(&self.running, |newer| &newer.version);
        (!self.news_wanted).then(|| newest.clone())
    }

    /// The check that ran failed: nothing changes, and it is repeated sooner ([`Updates::due`]).
    pub fn unanswered(&mut self, why: CheckFailure, now_ms: u64) {
        self.asking = None;
        self.last = Some(Ended {
            at: now_ms,
            failed: Some(why),
        });
    }

    /// Whether a window that gains focus asks again: the last answer is an hour old (the timer stands still while the
    /// computer sleeps), or the last check failed a while ago.
    pub fn due(&self, now_ms: u64) -> bool {
        let old = |last: &Ended| now_ms.saturating_sub(last.at) >= last.wait_ms(RETRY_MS);
        self.asking.is_none() && self.last.as_ref().is_some_and(old)
    }

    /// How long the timer sleeps after a check; `chance` is any number.
    pub fn next_ms(&self, chance: u64) -> u64 {
        let wait = self.last.map_or(CHECK_EVERY_MS, |last| last.wait_ms(CHECK_EVERY_MS));
        wait.saturating_add(chance % (SHIFT_MS + 1))
    }

    /// The check answered. What an update in progress installs does not change under it.
    pub fn answered(&mut self, checked: Checked, now_ms: u64) {
        self.found_by_hand |= self.asking.take() == Some(true);
        self.last = Some(Ended {
            at: now_ms,
            failed: None,
        });
        if let Checked::Listed(answer) = checked {
            self.listed(answer);
        }
    }

    fn listed(&mut self, answer: Answer) {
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
            return;
        }
        // The running version's own release stays: should an installer put the version before it back, that one has
        // something to say why about.
        let own = self.memory.offer.take().filter(|offer| offer.version == self.running);
        self.memory.offer = answer.newer.or(own);
    }

    /// Why the last check brought nothing, `time` giving a moment (Unix ms) in words.
    pub fn why_unanswered(&self, time: impl Fn(u64) -> String) -> Option<String> {
        let last = self.last?;
        Some(match last.failed? {
            CheckFailure::Unreachable => UNREACHABLE.to_owned(),
            CheckFailure::Refused { wait_s } => {
                let until = last.at.saturating_add(wait_s.saturating_mul(1000));
                REFUSED.replace("{time}", &time(until))
            }
            CheckFailure::Unusable => UNUSABLE.to_owned(),
            CheckFailure::Local => LOCAL.to_owned(),
        })
    }

    /// The version's row on the settings page: a newer release, how far its update is, and the last check. It knows the
    /// release with the check turned off too.
    pub fn line(&self, time: impl Fn(u64) -> String) -> Line {
        let newer = self.newer();
        let mut said = Vec::new();
        if let Some(newer) = newer {
            said.push(KNOWN.replace("{version}", &newer.version.to_string()));
        }
        match &self.stage {
            Stage::Downloading => said.push(DOWNLOADING.to_owned()),
            Stage::Installing => said.push(INSTALLING.to_owned()),
            Stage::Failed(why) if newer.is_some() => {
                said.push(format!("{}.", FAILED.replace("{why}", why.trim_end_matches('.'))));
            }
            _ if newer.is_some() && !self.replaceable => said.push(NOT_OURS.to_owned()),
            _ => {}
        }
        match self.last {
            _ if self.asking.is_some() => said.push(CHECKING.to_owned()),
            None => said.push(NOT_CHECKED.to_owned()),
            Some(last) => {
                let failed = self.why_unanswered(&time);
                let label = if failed.is_some() { LAST_TRIED } else { LAST_CHECKED };
                said.extend(failed.or_else(|| newer.is_none().then(|| NONE.to_owned())));
                said.push(label.replace("{time}", &time(last.at)));
            }
        }
        Line {
            version: self.running.to_string(),
            about: said.join(" "),
            newer: newer.is_some(),
            action: match newer {
                Some(_) if !self.replaceable => Some(Action::Copy),
                Some(_) if !self.busy() => Some(Action::Update),
                _ => None,
            },
            checks: true,
        }
    }

    /// Whether an update is under way.
    pub fn busy(&self) -> bool {
        matches!(self.stage, Stage::Downloading | Stage::Installing)
    }

    /// "Update now" on the settings page, which offers the release with the check turned off too.
    pub fn start_by_hand(&mut self) -> Option<Version> {
        self.found_by_hand = true;
        self.start()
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
