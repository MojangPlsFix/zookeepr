//! The sounds of the notices (DECISIONS "Notices, sounds and a restart of an agent"): which there are, which one a notice
//! plays, when none does, and what the settings page offers. What plays them is `sound_sys`.
//!
//! Each was made for zookeepr by `ci/sounds.py`; the first of each [`Moment`] in use is the one the user chose.

use std::path::{Path, PathBuf};

use crate::vm::attention::Kind;

pub mod wav;

/// The value for no sound.
pub const NONE: &str = "none";
pub const VOLUME: &str = "notify.sound_volume";
/// Sounds are at least this far apart: of several agents that end together only the first is heard.
const APART_MS: u64 = 2_000;

/// What a sound says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moment {
    Asks,
    Done,
    Failed,
}

impl Moment {
    pub const ALL: [Moment; 3] = [Moment::Asks, Moment::Done, Moment::Failed];

    /// What a notice of `kind` plays. A message of a program is news like a result.
    pub fn of(kind: Kind) -> Moment {
        match kind {
            Kind::Blocked => Moment::Asks,
            Kind::Error | Kind::Command { failed: true } => Moment::Failed,
            Kind::Done | Kind::Command { failed: false } | Kind::Notify => Moment::Done,
        }
    }

    /// Its key in `config.toml`.
    pub const fn path(self) -> &'static str {
        match self {
            Moment::Asks => "notify.sound_asks",
            Moment::Done => "notify.sound_done",
            Moment::Failed => "notify.sound_failed",
        }
    }

    pub fn of_path(path: &str) -> Option<Moment> {
        Moment::ALL.into_iter().find(|moment| moment.path() == path)
    }
}

/// A sound of ours.
#[derive(Debug)]
pub struct Sound {
    /// Its value in `config.toml`, and its file's name.
    pub id: &'static str,
    pub name: &'static str,
    /// What one hears.
    pub line: &'static str,
    /// What it was made for; it can be chosen for each.
    pub made_for: Moment,
    pub wav: &'static [u8],
}

macro_rules! sounds {
    ($($id:literal $name:literal $line:literal $moment:ident,)+) => {
        /// All of them, in the order of `ci/sounds.py`.
        pub static SOUNDS: [Sound; [$($id),+].len()] = [$(Sound {
            id: $id,
            name: $name,
            line: $line,
            made_for: Moment::$moment,
            wav: include_bytes!(concat!("../../../../assets/sounds/", $id, ".wav")),
        }),+];
    };
}

sounds! {
    "zebra-crossing" "Zebra crossing" "Tick tick, now you may walk" Asks,
    "giraffe" "Giraffe" "Up, up, up the long neck" Asks,
    "hippo" "Hippo" "Two bubbles come up" Asks,
    "elephant-bloom" "Elephant Bloom" "A fluttering trumpet fans into a chord" Asks,
    "gecko" "Gecko" "Little tongue clicks turn into thumb piano" Asks,
    "owl" "Owl" "Hoo-hoo on bamboo, a bell far away" Asks,
    "zookeepers-keys" "Zookeeper's keys" "A small jingle: the gate is open" Done,
    "peanut" "Peanut" "Crack, and a happy pop" Done,
    "flamingo" "Flamingo" "One thin leg wobbles and stands" Done,
    "zebra" "Zebra" "Kwa-ha! Two hooves tap underneath" Done,
    "woodpecker" "Woodpecker" "A hollow drumroll ends in rosewood" Done,
    "penguin" "Penguin" "Two reedy voices tuck into harmony" Done,
    "sloth" "Sloth" "A tiny yawn, then nothing" Failed,
    "turtle" "Turtle" "Knocks twice and goes back inside" Failed,
    "big-step" "Big step" "An elephant sits down softly" Failed,
    "cat-purr" "Cat Purr" "A velvet purr under muted piano" Failed,
}

/// What a value of `config.toml` names.
#[derive(Clone, Copy, Debug)]
pub enum Choice<'a> {
    None,
    Ours(&'static Sound),
    /// A file of the user's.
    Own(&'a str),
}

/// What `value` names; `None` for one that is neither a sound of ours nor a whole path.
pub fn choice(value: &str) -> Option<Choice<'_>> {
    if value == NONE {
        return Some(Choice::None);
    }
    if let Some(sound) = SOUNDS.iter().find(|sound| sound.id == value) {
        return Some(Choice::Ours(sound));
    }
    let drive = value.as_bytes().get(1) == Some(&b':');
    let whole = value.starts_with(['/', '\\']) || drive;
    whole.then_some(Choice::Own(value))
}

/// `value` as the settings show it: the sound's name, or the file's.
pub fn label(value: &str) -> &str {
    match choice(value) {
        Some(Choice::None) => "None",
        Some(Choice::Ours(sound)) => sound.name,
        Some(Choice::Own(path)) => path.rsplit(['/', '\\']).next().unwrap_or(path),
        None => value,
    }
}

/// What one hears with `value`, of ours.
pub fn about(value: &str) -> Option<&'static str> {
    match choice(value) {
        Some(Choice::Ours(sound)) => Some(sound.line),
        _ => None,
    }
}

/// What is to be played.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Play {
    pub from: From,
    /// Percent.
    pub volume: u8,
    /// The user tries it: nothing keeps it quiet.
    pub tried: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum From {
    Ours(&'static [u8]),
    File(PathBuf),
}

/// What `value` plays at `volume`; `None` for silence.
pub fn play(value: &str, volume: u8, tried: bool) -> Option<Play> {
    let from = match choice(value)? {
        Choice::None => return None,
        Choice::Ours(sound) => From::Ours(sound.wav),
        Choice::Own(path) => From::File(Path::new(path).to_path_buf()),
    };
    (volume > 0).then_some(Play { from, volume, tried })
}

/// Keeps the sounds of notices apart.
#[derive(Clone, Copy, Debug, Default)]
pub struct Pace {
    last: Option<u64>,
}

impl Pace {
    /// Whether a notice may be heard at `now`.
    pub fn may(&mut self, now: u64) -> bool {
        let may = self.last.is_none_or(|last| now.abs_diff(last) >= APART_MS);
        if may {
            self.last = Some(now);
        }
        may
    }
}

/// What Windows says of a moment to disturb the user (`QUERY_USER_NOTIFICATION_STATE`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presence {
    /// Something fills the screen, or the computer is set up for a presentation.
    Busy,
    /// A game fills the screen, a presentation runs, or Windows keeps quiet for another reason.
    Quiet,
    /// He may be told; also while the screen is locked, as a sound reaches him in the next room.
    Free,
}

impl Presence {
    pub fn of(state: i32) -> Presence {
        match state {
            2 => Presence::Busy,
            // QUNS_RUNNING_D3D_FULL_SCREEN, QUNS_PRESENTATION_MODE, QUNS_QUIET_TIME. Not QUNS_APP (7): an open Start menu gives
            // it already, and an app that fills the screen is QUNS_BUSY.
            3 | 4 | 6 => Presence::Quiet,
            _ => Presence::Free,
        }
    }

    /// Whether nobody is there: the screen is locked or shows its saver, or another user is in front (`QUNS_NOT_PRESENT`).
    pub fn absent(state: i32) -> bool {
        state == 1
    }

    /// Whether a notice may be shown and heard. `ours`: the window in front is zookeepr's own, which may be what fills the screen.
    /// `disturbs_not`: Windows' do not disturb is on.
    pub fn free(self, ours: bool, disturbs_not: bool) -> bool {
        !disturbs_not
            && match self {
                Presence::Free => true,
                Presence::Busy => ours,
                Presence::Quiet => false,
            }
    }
}

/// `copy.settings_sound_own`: the last entry of the list.
pub const OWN_TITLE: &str = "Choose a file…";
/// `copy.settings_play`: the tooltip of the button beside a sound.
pub const PLAY: &str = "Play";

/// What the settings page asks for about a sound.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    /// Use this value, and let him hear it.
    Use(Moment, String),
    /// He looks for a file of his own.
    File(Moment),
    /// Let him hear the one in use.
    Play(Moment),
}

/// The values to choose from for `moment`, whose value is `now`: those made for it, the others, none, and his own file
/// while it is in use.
pub fn values(moment: Moment, now: &str) -> impl Iterator<Item = &str> {
    let ours = move |own: bool| SOUNDS.iter().filter(move |sound| (sound.made_for == moment) == own);
    let own = matches!(choice(now), Some(Choice::Own(_))).then_some(now);
    let sounds = ours(true).chain(ours(false)).map(|sound| sound.id);
    sounds.chain([NONE]).chain(own)
}

#[cfg(test)]
#[path = "sounds_tests.rs"]
mod tests;
