//! Pictures of a terminal (user, 2026-12-25; the kitty graphics protocol): the core reads a program's graphics commands
//! itself, keeps the pictures as they were sent ([`store`]) and gives the VT and every viewer a stamp for each place one
//! shows ([`zookeepr_proto::picture`]). The VT moves, crops and drops the stamps with the text; [`Pictures`] knows which
//! stamp is whose, answers the program and has the commands' meaning: numbers, replacing, deleting.
//!
//! A program can send anything (`docs/security.md`): what it sends is kept or refused by its size, never unpacked here; how
//! many pictures and places a terminal has is limited, and the oldest go. Only data in the stream are taken, so no path a
//! program names is ever opened. Not supported, and answered so: files and shared memory, animations (the first picture
//! stays) and placements relative to others.

mod command;
mod handover;
mod store;

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};
use zookeepr_proto::base64;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::picture::{
    self, CELL_PARTS, PICTURE_MAX_BYTES, PICTURE_MAX_CELLS, PICTURE_PART_MAX, PictureKey, PicturePart, Place, Stamp,
};
use zookeepr_vt::{Output, Terminal};

use command::{Keys, Picture, Refusal};
pub use handover::starts_inside;
use store::Store;

/// The longest command that is read: a picture in one piece, its keys around it.
const COMMAND_MAX: usize = 48 << 20;
/// The most pictures one screen of a terminal knows.
const IMAGES_MAX: usize = 1024;
/// The most places pictures show in on one screen and its scrollback.
const PLACES_MAX: usize = 4096;
/// The numbers of the stamps placed at a cell. A program's own are where its text says so, under the program's number.
const STAMP_IDS: std::ops::RangeInclusive<u32> = 0xe000_0000..=0xffff_fffe;
/// The placement of a text stamp whose program named none.
const UNNAMED: u32 = u32::MAX;
/// The size of a cell while no app has said one.
const CELL_PX: (u16, u16) = (8, 16);
/// How many new places pass before the VT is asked which ones it dropped with the scrollback.
const ASK_AFTER: u32 = 64;

static STORE: LazyLock<Mutex<Store>> = LazyLock::new(Mutex::default);

fn store() -> MutexGuard<'static, Store> {
    STORE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The pictures of one terminal.
pub struct Pictures {
    /// Whose they are in the store.
    terminal: u64,
    state: State,
    /// The size of a cell in pixels.
    cell: (u16, u16),
    /// The VT's count of changes to its stamps, per screen, when they were last looked at.
    seen: [u64; 2],
    /// Places since the VT was last asked.
    placed: u32,
}

/// What a core hands over to the next one.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct State {
    /// The main screen's and the alternate one's.
    screens: [Screen; 2],
    /// A picture that comes in parts.
    loading: Option<Loading>,
    next_stamp: u32,
    /// Counts the images, so the newest of a number is known.
    images: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Screen {
    /// By the program's number, or the one it was given.
    images: BTreeMap<u32, Image>,
    /// The stamps at cells.
    stamps: BTreeMap<u32, Shown>,
    /// The stamps the text places: image and placement.
    in_text: BTreeSet<(u32, u32)>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Image {
    key: PictureKey,
    width: u32,
    height: u32,
    /// The program's `I`.
    number: u32,
    /// Neither an id nor a number: gone once it shows nowhere.
    unnamed: bool,
    /// Its place in the order they came.
    order: u64,
}

/// What a stamp stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Shown {
    image: u32,
    /// The program's placement; 0 for none.
    placement: u32,
}

/// A picture that comes in parts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Loading {
    /// The first part's keys as they were written.
    keys: String,
    quiet: u32,
    #[serde(skip)]
    data: Vec<u8>,
    /// Why nothing comes of it; the rest of its parts is read past.
    refused: Option<Cow<'static, str>>,
}

/// Where a command's effects go: the stamps to the viewers and the answer to the program.
struct Io<'a> {
    out: &'a mut Vec<u8>,
    reply: &'a mut dyn FnMut(&[u8]),
}

impl Io<'_> {
    /// Gives the VT and the viewers a command of ours.
    fn stamp(&mut self, vt: &mut Terminal, command: &[u8]) {
        vt.write(command);
        self.out.extend_from_slice(command);
    }
}

/// Whom an answer is about, as the program named it.
struct Subject {
    id: u32,
    number: u32,
    placement: u32,
    quiet: u32,
}

impl Subject {
    fn of(keys: &Keys) -> Subject {
        Subject {
            id: keys.get(b'i'),
            number: keys.get(b'I'),
            placement: keys.get(b'p'),
            quiet: keys.get(b'q'),
        }
    }

    /// Answers the program, unless it wants none or could not tell whom the answer is about.
    fn answer(&self, result: Result<(), &str>, io: &mut Io<'_>) {
        let wanted = match result {
            Ok(()) => self.quiet == 0,
            Err(_) => self.quiet < 2,
        };
        if !wanted || (self.id == 0 && self.number == 0) {
            return;
        }
        let mut keys = Vec::new();
        for (key, value) in [("i", self.id), ("I", self.number), ("p", self.placement)] {
            if value > 0 {
                keys.push(format!("{key}={value}"));
            }
        }
        let text = result.err().unwrap_or("OK");
        (io.reply)(format!("\x1b_G{};{text}\x1b\\", keys.join(",")).as_bytes());
    }
}

/// `answer` as the program's terminal takes it in: a `console_host` (ConPTY) drops the strings of the protocol that come
/// as text, so it gets them key by key (its win32-input-mode, which it asks every terminal for).
pub fn typed(answer: &[u8], console_host: bool) -> Cow<'_, [u8]> {
    if !console_host {
        return Cow::Borrowed(answer);
    }
    let key = |byte: &u8| format!("\x1b[0;0;{byte};1;0;1_\x1b[0;0;{byte};0;0;1_");
    Cow::Owned(answer.iter().map(key).collect::<String>().into_bytes())
}

impl Default for Pictures {
    fn default() -> Pictures {
        Pictures::new()
    }
}

impl Pictures {
    pub fn new() -> Pictures {
        static TERMINALS: AtomicU64 = AtomicU64::new(0);
        Pictures {
            terminal: TERMINALS.fetch_add(1, Ordering::Relaxed),
            state: State {
                next_stamp: *STAMP_IDS.start(),
                ..State::default()
            },
            cell: CELL_PX,
            seen: [0; 2],
            placed: 0,
        }
    }

    /// The size of a cell in pixels, which programs size their pictures by; 0 is not known.
    pub fn set_cell(&mut self, (width, height): (u16, u16)) {
        if width > 0 && height > 0 {
            self.cell = (width, height);
        }
    }

    pub fn cell(&self) -> (u16, u16) {
        self.cell
    }

    /// Parses a program's output into `vt` and returns what a viewer of it gets: the same bytes, with stamps for the
    /// graphics commands. `reply` takes the answers for the program.
    pub fn feed<'a>(&mut self, vt: &mut Terminal, bytes: &'a [u8], reply: &mut dyn FnMut(&[u8])) -> Cow<'a, [u8]> {
        let mut out = Vec::new();
        let mut whole = false;
        vt.write_program(bytes, COMMAND_MAX, &mut |vt, output| match output {
            Output::Text(text) if text.len() == bytes.len() => whole = true,
            Output::Text(text) => out.extend_from_slice(text),
            Output::Graphics(command) => self.command(vt, &command, &mut Io { out: &mut out, reply }),
            Output::TooLong(start) => self.too_long(&start, &mut Io { out: &mut out, reply }),
        });
        self.look(vt, false);
        match (whole, out.is_empty()) {
            (true, true) => Cow::Borrowed(bytes),
            // `bytes` only ended a command.
            (true, false) => Cow::Owned([bytes, &out[..]].concat()),
            (false, _) => Cow::Owned(out),
        }
    }

    /// The bytes of picture `key` from `from` on.
    pub fn part(&self, key: PictureKey, from: u32) -> Result<PicturePart, ErrorBody> {
        let gone = || ErrorBody::new(ErrorCode::NotAvailable, "the picture is no longer kept");
        let picture = store().get(self.terminal, key).ok_or_else(gone)?;
        let from = from as usize;
        let data = picture.data.get(from..).ok_or_else(gone)?;
        Ok(PicturePart {
            format: picture.format,
            width: picture.width,
            height: picture.height,
            size: picture.data.len() as u32,
            data: base64::encode(&data[..data.len().min(PICTURE_PART_MAX)]),
        })
    }

    fn too_long(&mut self, start: &[u8], io: &mut Io<'_>) {
        self.state.loading = None;
        if let Some((keys, _)) = Keys::read(start) {
            Subject::of(&keys).answer(Err(command::TOO_LARGE), io);
        }
    }

    fn command(&mut self, vt: &mut Terminal, command: &[u8], io: &mut Io<'_>) {
        // What is no command is ignored, as elsewhere.
        let Some((keys, data)) = Keys::read(command) else {
            return;
        };
        let screen = usize::from(vt.is_alt_screen().unwrap_or(false));
        match keys.letter(b'a', b't') {
            b't' | b'T' | b'f' => self.transmit(vt, screen, &keys, command, data, io),
            b'q' => {
                let result = direct(&keys).and_then(|()| {
                    let mut decoded = Vec::new();
                    let read = base64::decode_onto(data, &mut decoded);
                    Picture::read(&keys, decoded).and(if read { Ok(()) } else { Err(command::BAD_DATA) })
                });
                Subject::of(&keys).answer(result, io);
            }
            b'p' => {
                let mut subject = Subject::of(&keys);
                let result = one_id(&keys).and_then(|()| {
                    let id = self.find(screen, &keys).ok_or(command::NOT_FOUND)?;
                    subject.id = id;
                    self.place(vt, screen, &keys, id, io)
                });
                subject.answer(result, io);
            }
            b'd' => self.delete(vt, screen, &keys, io),
            b'c' => Subject::of(&keys).answer(Err(command::ANIMATION), io),
            _ => {}
        }
    }

    /// The image a command names: by its id, or the newest of its number.
    fn find(&self, screen: usize, keys: &Keys) -> Option<u32> {
        let (id, number) = (keys.get(b'i'), keys.get(b'I'));
        let images = &self.state.screens[screen].images;
        if id > 0 {
            return images.contains_key(&id).then_some(id);
        }
        let of_number = images.iter().filter(|(_, image)| number > 0 && image.number == number);
        of_number.max_by_key(|(_, image)| image.order).map(|(&id, _)| id)
    }

    /// Takes a picture's data, all at once or a part.
    fn transmit(
        &mut self,
        vt: &mut Terminal,
        screen: usize,
        keys: &Keys,
        command: &[u8],
        data: &[u8],
        io: &mut Io<'_>,
    ) {
        let goes_on = |loading: &Loading| {
            let first = Keys::read(loading.keys.as_bytes()).map(|(first, _)| first);
            // One that a program left unfinished ends where another picture starts.
            let names = *b"fsviI";
            keys.letter(b't', b'd') == b'd'
                && first.is_some_and(|first| {
                    names
                        .iter()
                        .all(|&key| keys.given(key).is_none_or(|value| first.given(key) == Some(value)))
                })
        };
        let mut loading = match self.state.loading.take().filter(goes_on) {
            Some(loading) => loading,
            None => {
                let refused = if keys.letter(b'a', b't') == b'f' {
                    Err(command::ANIMATION)
                } else {
                    one_id_at_most(keys).and_then(|()| direct(keys))
                };
                let end = command.iter().position(|&b| b == b';').unwrap_or(command.len());
                Loading {
                    keys: String::from_utf8_lossy(&command[..end]).into_owned(),
                    quiet: 0,
                    data: Vec::new(),
                    refused: refused.err().map(Cow::Borrowed),
                }
            }
        };
        loading.quiet = loading.quiet.max(keys.get(b'q'));
        loading.take(data);
        if keys.get(b'm') == 1 {
            self.state.loading = Some(loading);
        } else if let Some((keys, _)) = Keys::read(loading.keys.as_bytes()) {
            self.loaded(vt, screen, &keys, loading.quiet, loading.refused, loading.data, io);
        }
    }

    /// Every part of a picture came.
    #[allow(clippy::too_many_arguments)]
    fn loaded(
        &mut self,
        vt: &mut Terminal,
        screen: usize,
        keys: &Keys,
        quiet: u32,
        refused: Option<Cow<'static, str>>,
        data: Vec<u8>,
        io: &mut Io<'_>,
    ) {
        let mut subject = Subject {
            quiet,
            ..Subject::of(keys)
        };
        let action = keys.letter(b'a', b't');
        if action != b'f' {
            // One of the same number goes, also when nothing takes its place.
            self.remove(vt, screen, subject.id, io);
        }
        let picture = match refused {
            Some(refusal) => return subject.answer(Err(&refusal), io),
            None => match Picture::read(keys, data) {
                Ok(picture) => picture,
                Err(refusal) => return subject.answer(Err(refusal), io),
            },
        };
        let unnamed = subject.id == 0 && subject.number == 0;
        // Nobody could ever ask for one that has no name and is not shown.
        if unnamed && action != b'T' {
            return;
        }
        let id = self.keep(vt, screen, &subject, picture, io);
        let result = if action == b'T' {
            self.place(vt, screen, keys, id, io)
        } else {
            Ok(())
        };
        if unnamed {
            self.drop_unnamed(screen);
        } else {
            subject.id = id;
            subject.answer(result, io);
        }
    }

    /// Keeps `picture` under the number `subject` gives it or a free one, which is returned.
    fn keep(&mut self, vt: &mut Terminal, screen: usize, subject: &Subject, picture: Picture, io: &mut Io<'_>) -> u32 {
        while self.state.screens[screen].images.len() >= IMAGES_MAX {
            let Some(id) = self.state.screens[screen].oldest() else {
                break;
            };
            self.remove(vt, screen, id, io);
        }
        let key = picture.key();
        self.state.images += 1;
        let image = Image {
            key,
            width: picture.width,
            height: picture.height,
            number: subject.number,
            unnamed: subject.id == 0 && subject.number == 0,
            order: self.state.images,
        };
        store().put(self.terminal, key, picture);
        let images = &mut self.state.screens[screen].images;
        let free = |mut ids: std::ops::RangeFrom<u32>| ids.find(|id| !images.contains_key(id)).unwrap_or(1);
        let id = match (subject.id, image.unnamed) {
            (0, false) => free(1..),
            // Out of the way of the numbers programs choose.
            (0, true) => free(0xd000_0000..),
            (id, _) => id,
        };
        images.insert(id, image);
        id
    }

    /// Shows image `id` where `keys` say.
    fn place(
        &mut self,
        vt: &mut Terminal,
        screen: usize,
        keys: &Keys,
        id: u32,
        io: &mut Io<'_>,
    ) -> Result<(), Refusal> {
        if keys.get(b'P') > 0 {
            return Err(command::RELATIVE);
        }
        let on = &mut self.state.screens[screen];
        let image = on.images.get(&id).ok_or(command::NOT_FOUND)?;
        if !store().touch(self.terminal, image.key) {
            on.images.remove(&id);
            return Err(command::NOT_FOUND);
        }
        let in_text = keys.get(b'U') == 1;
        let spot = Spot::of(keys, image, self.cell, in_text)?;
        let mut stamp = Stamp {
            key: image.key,
            width: image.width,
            height: image.height,
            source: spot.source,
            size: spot.size,
            offset: spot.offset,
            rows: spot.rows,
        };
        let placement = keys.get(b'p');
        if in_text {
            stamp.rows = 0;
            // The program's number may be one of ours.
            if on.stamps.remove(&id).is_some() {
                io.stamp(vt, &picture::delete(id));
            }
            if !on.in_text.iter().any(|(of, _)| *of == id) {
                io.stamp(vt, &picture::store(id, &stamp.pixels()));
            }
            let placement = if placement == 0 { UNNAMED } else { placement };
            on.in_text.insert((id, placement));
            io.stamp(vt, &picture::place(id, placement, spot.cols, spot.rows, Place::Text));
            if on.in_text.len() > PLACES_MAX
                && let Some((image, placement)) = on.in_text.pop_first()
            {
                io.stamp(vt, &picture::delete_placement(image, placement));
            }
        } else {
            let shown = Shown { image: id, placement };
            let again = on.stamps.iter().find(|(_, was)| placement > 0 && **was == shown);
            let gone = again.map(|(&stamp, _)| stamp);
            let too_many = || on.stamps.first_key_value().map(|(&stamp, _)| stamp);
            if let Some(gone) = gone.or_else(|| (on.stamps.len() >= PLACES_MAX).then(too_many).flatten()) {
                on.stamps.remove(&gone);
                io.stamp(vt, &picture::delete(gone));
            }
            let number = on.free_stamp(&mut self.state.next_stamp);
            on.stamps.insert(number, shown);
            io.stamp(vt, &picture::store(number, &stamp.pixels()));
            let place = Place::Cursor {
                z: keys.signed(b'z'),
                crop: None,
            };
            io.stamp(vt, &picture::place(number, 1, spot.cols, spot.rows, place));
            if keys.get(b'C') != 1 {
                let past = spot.past(vt);
                io.stamp(vt, &past);
            }
        }
        self.seen[screen] = vt.stamps_generation();
        self.placed += 1;
        if self.placed >= ASK_AFTER {
            self.look(vt, true);
        }
        Ok(())
    }

    fn delete(&mut self, vt: &mut Terminal, screen: usize, keys: &Keys, io: &mut Io<'_>) {
        // A picture that is still coming is given up.
        self.state.loading = None;
        let what = keys.letter(b'd', b'a');
        let free = what.is_ascii_uppercase();
        // The images that lost a place, or were named.
        let mut images = BTreeSet::new();
        match what.to_ascii_lowercase() {
            b'i' | b'n' => {
                let named = match what.to_ascii_lowercase() {
                    b'i' => Some(keys.get(b'i')),
                    _ => self.find(screen, keys),
                };
                if let Some(id) = named {
                    self.unplace(vt, screen, id, keys.get(b'p'), io);
                    images.insert(id);
                }
            }
            b'r' => {
                let on = &self.state.screens[screen];
                let known = on
                    .images
                    .keys()
                    .copied()
                    .chain(on.stamps.values().map(|shown| shown.image));
                let range = keys.get(b'x')..=keys.get(b'y');
                images.extend(known.filter(|id| range.contains(id)));
                for &id in &images {
                    self.unplace(vt, screen, id, 0, io);
                }
            }
            place @ (b'a' | b'c' | b'p' | b'q' | b'x' | b'y' | b'z') => {
                let mut command = format!("\x1b_Ga=d,q=2,d={}", char::from(place.to_ascii_uppercase()));
                for key in *b"xy" {
                    if let Some(value) = keys.given(key) {
                        command += &format!(",{}={value}", char::from(key));
                    }
                }
                if keys.given(b'z').is_some() {
                    command += &format!(",z={}", keys.signed(b'z'));
                }
                command += "\x1b\\";
                io.stamp(vt, command.as_bytes());
                images = self.look(vt, true);
            }
            _ => {}
        }
        if free {
            let shown = self.state.screens[screen].shown();
            for id in images.into_iter().filter(|id| !shown.contains(id)) {
                self.forget(screen, id);
            }
        }
        self.drop_unnamed(screen);
        self.seen[screen] = vt.stamps_generation();
    }

    /// Takes image `id` off the screen, or only its placement `placement`.
    fn unplace(&mut self, vt: &mut Terminal, screen: usize, id: u32, placement: u32, io: &mut Io<'_>) {
        let on = &mut self.state.screens[screen];
        let gone = |shown: &Shown| shown.image == id && (placement == 0 || shown.placement == placement);
        for (stamp, _) in on.stamps.extract_if(.., |_, shown| gone(shown)) {
            io.stamp(vt, &picture::delete(stamp));
        }
        if placement == 0 {
            let before = on.in_text.len();
            on.in_text.retain(|(image, _)| *image != id);
            if on.in_text.len() < before {
                io.stamp(vt, &picture::delete(id));
            }
        } else if on.in_text.remove(&(id, placement)) {
            io.stamp(vt, &picture::delete_placement(id, placement));
        }
    }

    /// Image `id` goes with all of its places.
    fn remove(&mut self, vt: &mut Terminal, screen: usize, id: u32, io: &mut Io<'_>) {
        self.unplace(vt, screen, id, 0, io);
        self.forget(screen, id);
        self.seen[screen] = vt.stamps_generation();
    }

    /// Forgets image `id`, and its picture unless another image is the same.
    fn forget(&mut self, screen: usize, id: u32) {
        if let Some(image) = self.state.screens[screen].images.remove(&id) {
            let mut others = self.state.screens.iter().flat_map(|screen| screen.images.values());
            if !others.any(|other| other.key == image.key) {
                store().remove(self.terminal, image.key);
            }
        }
    }

    /// Images without a name that show nowhere are out of reach.
    fn drop_unnamed(&mut self, screen: usize) {
        let on = &self.state.screens[screen];
        let shown = on.shown();
        let unnamed = on.images.iter().filter(|(_, image)| image.unnamed);
        let gone: Vec<u32> = unnamed.map(|(&id, _)| id).filter(|id| !shown.contains(id)).collect();
        for id in gone {
            self.forget(screen, id);
        }
    }

    /// Asks the VT which stamps it still has, if any went or came since (or `anyway`): it drops them with the text they
    /// stand in. Returns the images that lost one.
    fn look(&mut self, vt: &Terminal, anyway: bool) -> BTreeSet<u32> {
        let screen = usize::from(vt.is_alt_screen().unwrap_or(false));
        let generation = vt.stamps_generation();
        let was = std::mem::replace(&mut self.seen[screen], generation);
        if generation == was && !anyway {
            return BTreeSet::new();
        }
        self.placed = 0;
        if generation == 0 {
            // A full reset; it leaves the alternate screen too.
            self.state.screens[screen..].fill_with(Screen::default);
            self.drop_unkept();
            return BTreeSet::new();
        }
        let Ok(stamps) = vt.stamps() else {
            return BTreeSet::new();
        };
        let there: BTreeSet<u32> = stamps
            .iter()
            .filter(|stamp| stamp.at.is_some())
            .map(|stamp| stamp.image)
            .collect();
        let on = &mut self.state.screens[screen];
        let gone = on.stamps.extract_if(.., |stamp, _| !there.contains(stamp));
        let images = gone.map(|(_, shown)| shown.image).collect();
        self.drop_unnamed(screen);
        images
    }

    /// Drops the pictures no image is of.
    fn drop_unkept(&mut self) {
        let images = self.state.screens.iter().flat_map(|screen| screen.images.values());
        let keys: BTreeSet<PictureKey> = images.map(|image| image.key).collect();
        let mut store = store();
        let gone: Vec<PictureKey> = store
            .of(self.terminal)
            .map(|(key, _)| key)
            .filter(|key| !keys.contains(key))
            .collect();
        for key in gone {
            store.remove(self.terminal, key);
        }
    }
}

impl Drop for Pictures {
    fn drop(&mut self) {
        store().forget(self.terminal);
    }
}

impl Loading {
    /// Takes the next part; one that is refused keeps nothing.
    fn take(&mut self, part: &[u8]) {
        if self.refused.is_none() {
            if !base64::decode_onto(part, &mut self.data) {
                self.refused = Some(command::BAD_DATA.into());
            } else if self.data.len() > PICTURE_MAX_BYTES {
                self.refused = Some(command::TOO_LARGE.into());
            }
        }
        if self.refused.is_some() {
            self.data = Vec::new();
        }
    }
}

impl Screen {
    /// The images that show anywhere.
    fn shown(&self) -> HashSet<u32> {
        let at_cells = self.stamps.values().map(|shown| shown.image);
        at_cells.chain(self.in_text.iter().map(|(image, _)| *image)).collect()
    }

    /// The image to give up first: the oldest that shows nowhere, else the oldest.
    fn oldest(&self) -> Option<u32> {
        let shown = self.shown();
        let oldest = self
            .images
            .iter()
            .min_by_key(|(id, image)| (shown.contains(id), image.order));
        oldest.map(|(&id, _)| id)
    }

    /// A number for a new stamp, after `last`.
    fn free_stamp(&self, next: &mut u32) -> u32 {
        loop {
            let stamp = *next;
            *next = if stamp >= *STAMP_IDS.end() {
                *STAMP_IDS.start()
            } else {
                stamp + 1
            };
            // There are more numbers than stamps and images.
            if !self.stamps.contains_key(&stamp) && !self.in_text.iter().any(|(image, _)| *image == stamp) {
                return stamp;
            }
        }
    }
}

/// Where and how large a picture shows.
struct Spot {
    source: [u32; 4],
    size: [u32; 2],
    offset: [u16; 2],
    cols: u32,
    rows: u32,
}

impl Spot {
    /// What moves the cursor from the picture's first cell to the right of its last row, or below it at the edge.
    fn past(&self, vt: &Terminal) -> Vec<u8> {
        let (Ok((x, y)), Ok((cols, rows))) = (vt.cursor(), vt.size()) else {
            return Vec::new();
        };
        let column = u32::from(x) + self.cols;
        let (column, below) = if column < u32::from(cols) { (column, 0) } else { (0, 1) };
        // Of one taller than the screen at most a screen's rows scroll, as in kitty.
        let most = u32::from(rows - 1 - y) + u32::from(rows);
        let down = (self.rows - 1 + below).min(most);
        format!("{}\x1b[{}G", "\x1bD".repeat(down as usize), column + 1).into_bytes()
    }

    fn of(keys: &Keys, image: &Image, cell: (u16, u16), in_text: bool) -> Result<Spot, Refusal> {
        // The part of `side` pixels that shows.
        let part = |from: u8, len: u8, side: u32| {
            let from = keys.get(from).min(side);
            let len = keys.given(len).filter(|&len| len > 0).unwrap_or(side);
            (from, len.min(side - from))
        };
        let (x, width) = part(b'x', b'w', image.width);
        let (y, height) = part(b'y', b'h', image.height);
        let (x, y, width, height) = if in_text {
            // Its cells say which piece shows.
            (0, 0, image.width, image.height)
        } else {
            (x, y, width, height)
        };
        if width == 0 || height == 0 {
            return Err(command::NOTHING_SHOWS);
        }
        let (cell_w, cell_h) = (u64::from(cell.0), u64::from(cell.1));
        let (left, top) = if in_text {
            (0, 0)
        } else {
            let within = |key, side: u64| u64::from(keys.get(key)).min(side - 1);
            (within(b'X', cell_w), within(b'Y', cell_h))
        };
        let (cols, rows) = (u64::from(keys.get(b'c')), u64::from(keys.get(b'r')));
        let (wide, high) = (u64::from(width), u64::from(height));
        let (box_w, box_h) = (
            (cols * cell_w).saturating_sub(left).max(1),
            (rows * cell_h).saturating_sub(top).max(1),
        );
        let (shown_w, shown_h) = match (cols, rows) {
            (0, 0) => (wide, high),
            (_, 0) => (box_w, (box_w * high / wide).max(1)),
            (0, _) => ((box_h * wide / high).max(1), box_h),
            _ => (box_w, box_h),
        };
        let (cols, rows) = ((shown_w + left).div_ceil(cell_w), (shown_h + top).div_ceil(cell_h));
        if cols.max(rows) > u64::from(PICTURE_MAX_CELLS) {
            return Err(command::TOO_LARGE);
        }
        // At most a few thousand cells: it fits.
        let parts = |len: u64, cell: u64| (len * u64::from(CELL_PARTS) / cell) as u32;
        Ok(Spot {
            source: [x, y, width, height],
            size: [parts(shown_w, cell_w), parts(shown_h, cell_h)],
            offset: [parts(left, cell_w) as u16, parts(top, cell_h) as u16],
            cols: cols as u32,
            rows: rows as u32,
        })
    }
}

fn one_id_at_most(keys: &Keys) -> Result<(), Refusal> {
    if keys.get(b'i') > 0 && keys.get(b'I') > 0 {
        return Err(command::BOTH_IDS);
    }
    Ok(())
}

fn one_id(keys: &Keys) -> Result<(), Refusal> {
    if keys.get(b'i') == 0 && keys.get(b'I') == 0 {
        return Err(command::NO_ID);
    }
    one_id_at_most(keys)
}

/// Whether the data are in the command itself: a path or a shared memory's name is never opened, whoever sent it.
fn direct(keys: &Keys) -> Result<(), Refusal> {
    if keys.letter(b't', b'd') == b'd' {
        Ok(())
    } else {
        Err(command::MEDIUM)
    }
}

#[cfg(test)]
#[path = "pictures/tests.rs"]
mod tests;
