//! The sounds of the notices (DECISIONS "Notices, sounds and a restart of an agent"): which there are, which one a notice
//! plays, when none does, and the step of the settings page that chooses one. What plays them is `sound_sys`.
//!
//! Each was made for zookeepr by `ci/sounds.py`; the first of each [`Moment`] in use is the one the user chose.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use crate::vm::attention::Kind;
use crate::vm::palette::{Group, Mode, Palette, PaletteItem};

pub mod wav;

/// The value for no sound.
pub const NONE: &str = "none";
/// The switch of all of them.
pub const SWITCH: &str = "notify.sound";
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

    /// `copy.settings_sound_step`: the placeholder of the step that chooses it.
    pub const fn step(self) -> &'static str {
        match self {
            Moment::Asks => "Sound when an agent waits for you",
            Moment::Done => "Sound when something is done",
            Moment::Failed => "Sound when something failed",
        }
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
            // QUNS_RUNNING_D3D_FULL_SCREEN, QUNS_PRESENTATION_MODE, QUNS_QUIET_TIME, QUNS_APP
            3 | 4 | 6 | 7 => Presence::Quiet,
            _ => Presence::Free,
        }
    }

    /// Whether a notice may be heard. `ours`: the window in front is zookeepr's own, which may be what fills the screen.
    /// `disturbs_not`: Windows' do not disturb is on.
    pub fn hears(self, ours: bool, disturbs_not: bool) -> bool {
        !disturbs_not
            && match self {
                Presence::Free => true,
                Presence::Busy => ours,
                Presence::Quiet => false,
            }
    }
}

/// The row that asks for a file.
const OWN: &str = "own";
const ROW: &str = "sound:";
/// `copy.settings_sound_own`.
pub const OWN_TITLE: &str = "Your own WAV file…";
/// The end text of the one in use.
const CHOSEN: &str = "Chosen";

/// The rows of the step for `moment`, whose value is `now`: none, those made for it, the others, a file of one's own.
pub fn items(moment: Moment, now: &str) -> Vec<PaletteItem> {
    let row = |id: &str, title: Cow<'static, str>, chosen: bool| {
        let item = PaletteItem::new(format!("{ROW}{id}"), title).group(Group::Choices);
        if chosen { item.end(CHOSEN) } else { item }
    };
    let ours = |own: bool| SOUNDS.iter().filter(move |sound| (sound.made_for == moment) == own);
    let sounds = ours(true).chain(ours(false)).map(|sound| {
        let item = row(sound.id, sound.name.into(), sound.id == now);
        item.second(sound.line, Vec::new())
    });
    let file = match choice(now) {
        Some(Choice::Own(path)) => row(OWN, OWN_TITLE.into(), true).second(path.to_owned(), Vec::new()),
        _ => row(OWN, OWN_TITLE.into(), false),
    };
    let none = row(NONE, label(NONE).to_owned().into(), now == NONE);
    sounds.chain([none, file]).collect()
}

/// The step for `moment`, at the sound in use.
pub fn palette(moment: Moment, now: &str) -> Palette {
    let mut palette = Palette::open(Mode::Sound(moment), items(moment, now));
    let id = match choice(now) {
        Some(Choice::Own(_)) => OWN,
        _ => now,
    };
    palette.select(&format!("{ROW}{id}"));
    palette
}

/// What the row `key` of the step stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row<'a> {
    /// This value.
    Value(&'a str),
    /// The user chooses a file.
    Own,
}

pub fn of_row(key: &str) -> Option<Row<'_>> {
    let id = key.strip_prefix(ROW)?;
    Some(if id == OWN { Row::Own } else { Row::Value(id) })
}

#[cfg(test)]
#[path = "sounds_tests.rs"]
mod tests;
