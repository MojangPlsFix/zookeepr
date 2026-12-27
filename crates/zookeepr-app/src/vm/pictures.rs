//! The pictures terminals show, from the stamp in a terminal's text to the pixels GPUI draws.
//!
//! The core sends stamps in the place of pictures. A view that paints says which pictures it needs and how large
//! ([`Pictures::paint`]); this store says which parts to ask the core for ([`Pictures::asks`]), one at a time so that what
//! the user types passes between them, and what to turn into pixels next ([`Pictures::next_job`]), one at a time on a
//! background thread ([`decode`]). What it keeps has two budgets, and what was not painted for longest goes first; what
//! the last paint needed never goes, and what would not fit beside it is not made, so nothing is made and dropped in turns.
//!
//! **What is asked for next, the viewer's half of the rule at [`zookeepr_proto::picture::layers_gone`]: a picture of which
//! something came goes on; else the place that waits longest has its turn with its highest picture, or, when the last one it
//! asked for was gone before the question arrived, with its lowest. Pixels are made in the order of those turns. What is above
//! the picture that shows and what lies under it are two places, and one whose last picture is not made yet waits for that.**
//! So an animation shows something on a link and a computer of any speed, and holds up neither another one nor a still picture
//! (`pictures/play_tests.rs` plays it through).
//!
//! GPUI-free: `I` is what the UI draws, held here and nowhere else.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use zookeepr_proto::base64;
use zookeepr_proto::picture::{PICTURE_MAX_BYTES, PICTURE_PART_MAX, PictureKey, PicturePart};

pub mod decode;
pub mod place;

pub use decode::{File, decode, framed};
pub use place::{Place, place};

/// Width and height in pixels.
pub type Size = (u32, u32);

/// The most bytes of files kept, whole or not, so that another size or tab does not ask the core again.
pub const FILES_MAX: usize = 32 << 20;
/// What a file counts for at least, and pixels: a great many small ones have an end too.
const FILE_MIN: usize = 256;
const PIXELS_MIN: usize = 4 << 10;
/// The most bytes of pixels kept. A window of 3840 × 2160 is 32 MiB.
pub const PIXELS_MAX: usize = 96 << 20;
/// A picture the core did not have is asked for again after this, when it is painted again: the program may have sent it.
pub const ASK_AGAIN: Duration = Duration::from_secs(2);

/// How long pixels are kept that no paint needs, for a tab one comes back to.
pub const REST_AFTER: Duration = Duration::from_secs(30);

/// The most pictures a paint waits for: the ones after them have their turn at the next.
const WANTED_MAX: usize = 256;
/// The most bytes of files while the last paint waits for them: beside [`FILES_MAX`] the first part of each, which says how
/// large it is.
const FILES_NEEDED_MAX: usize = FILES_MAX + WANTED_MAX * PICTURE_PART_MAX;

/// How many bytes of files are kept: [`FILES_MAX`], and [`FILES_NEEDED_MAX`] while the last paint waits for them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Limits {
    files: usize,
    needed: usize,
}

const LIMITS: Limits = Limits {
    files: FILES_MAX,
    needed: FILES_NEEDED_MAX,
};

/// The most pictures known by name; what is only known not to be there goes first.
const KNOWN_MAX: usize = 2048;

/// A picture of an environment (its index): two cores never share one, so none can pass another's off as its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Id {
    env: usize,
    key: PictureKey,
}

/// Where a picture shows on the screen, exactly, with its z: the frames of an animation have one.
pub type Spot = ([u32; 4], i32);

/// A picture that a paint needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Want {
    pub key: PictureKey,
    pub size: Size,
    pub spot: Spot,
}

type Side = (usize, Spot, bool);

/// The turns of a place.
#[derive(Clone, Copy, Debug, Default)]
struct Turns {
    /// The one it last had, or the one it came at.
    last: u64,
    /// The core no longer had the picture it was last asked for here.
    gone: bool,
}

/// What a paint needs and does not have.
struct Wanted {
    id: Id,
    size: Size,
    spot: Spot,
    terminal: String,
    /// One above it on the same place is there.
    under: bool,
}

/// The next part of a picture to ask a core for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    pub env: usize,
    pub terminal: String,
    pub key: PictureKey,
    pub from: u32,
}

/// A picture to turn into pixels.
#[derive(Clone, Debug)]
pub struct Job {
    id: Id,
    pub size: Size,
    pub file: Arc<File>,
}

enum Kept {
    /// Its bytes so far. `size` is of all of them, 0 until the first came.
    Coming {
        data: Vec<u8>,
        size: usize,
        used: u64,
    },
    Here {
        file: Arc<File>,
        used: u64,
    },
    /// The core does not have it, as it said then; or it was not asked yet.
    Missing(Option<Instant>),
    /// It is no picture.
    Broken,
}

struct Pixels<I> {
    image: I,
    bytes: usize,
    used: u64,
}

pub struct Pictures<I> {
    files: HashMap<Id, Kept>,
    pixels: HashMap<(Id, Size), Pixels<I>>,
    /// Counts the paints.
    paint: u64,
    /// What the last paint wanted and did not have.
    wanted: Vec<Wanted>,
    /// The places of the last paint, by environment: what is above the picture that is there, and what lies under it (`true`).
    spots: HashMap<Side, Turns>,
    /// Counts the turns.
    turn: u64,
    /// The picture each environment was asked for, and its place.
    asked: HashMap<usize, (PictureKey, Side)>,
    making: bool,
    limits: Limits,
}

impl<I> Default for Pictures<I> {
    fn default() -> Self {
        Pictures {
            files: HashMap::new(),
            pixels: HashMap::new(),
            paint: 0,
            wanted: Vec::new(),
            spots: HashMap::new(),
            turn: 0,
            asked: HashMap::new(),
            making: false,
            limits: LIMITS,
        }
    }
}

impl<I: Clone> Pictures<I> {
    /// A view of `terminal` paints `wants`, from low to high: those that are there.
    pub fn paint(
        &mut self,
        env: usize,
        terminal: &str,
        wants: impl DoubleEndedIterator<Item = Want>,
    ) -> Vec<Option<I>> {
        let before = self.begin_paint();
        let mut there: Vec<Option<I>> = Vec::new();
        let mut covered = HashSet::new();
        for want in wants.rev() {
            let image = self.want(env, terminal, want, covered.contains(&want.spot), &before);
            if image.is_some() {
                covered.insert(want.spot);
            }
            there.push(image);
        }
        there.reverse();
        there
    }

    /// A paint begins: what the last one wanted counts no more. Returns its places.
    fn begin_paint(&mut self) -> HashMap<Side, Turns> {
        self.paint += 1;
        self.wanted.clear();
        std::mem::take(&mut self.spots)
    }

    /// The picture `want` of `terminal` for the paint that began, which the last one had `before`; one of another size until
    /// that one is made. `under`: one above it on the same place is there.
    fn want(
        &mut self,
        env: usize,
        terminal: &str,
        Want { key, size, spot }: Want,
        under: bool,
        before: &HashMap<Side, Turns>,
    ) -> Option<I> {
        let id = Id { env, key };
        if let Some(Kept::Here { used, .. } | Kept::Coming { used, .. }) = self.files.get_mut(&id) {
            *used = self.paint;
        }
        if let Some(pixels) = self.pixels.get_mut(&(id, size)) {
            pixels.used = self.paint;
            return Some(pixels.image.clone());
        }
        if self.wanted.len() < WANTED_MAX && !self.wanted.iter().any(|w| (w.id, w.size) == (id, size)) {
            let new = Turns {
                last: self.turn,
                gone: false,
            };
            let side = (env, spot, under);
            self.spots.insert(side, before.get(&side).copied().unwrap_or(new));
            self.wanted.push(Wanted {
                id,
                size,
                spot,
                terminal: terminal.to_owned(),
                under,
            });
        }
        let others = self.pixels.iter_mut().filter(|((other, _), _)| *other == id);
        let (_, other) = others.max_by_key(|((_, size), _)| *size)?;
        // It stays for longest of all that this paint does not need.
        other.used = other.used.max(self.paint - 1);
        Some(other.image.clone())
    }

    /// What to ask the cores for now. Each is answered with [`Pictures::arrived`], or its link ends.
    pub fn asks(&mut self, now: Instant) -> Vec<Ask> {
        if self.files.len() > KNOWN_MAX {
            self.files
                .retain(|_, file| matches!(file, Kept::Coming { .. } | Kept::Here { .. }));
        }
        let envs: Vec<usize> = (self.wanted.iter())
            .map(|w| w.id.env)
            .filter(|env| !self.asked.contains_key(env))
            .collect();
        let mut asks = Vec::new();
        for env in envs {
            if !self.asked.contains_key(&env)
                && let Some(n) = self.next_ask(env, now)
            {
                asks.push(self.ask(n));
            }
        }
        asks
    }

    /// Which of the wanted pictures the core of `env` is asked for next: the rule at the top.
    fn next_ask(&self, env: usize, now: Instant) -> Option<usize> {
        let room = self.room();
        // One that could not be made for this paint must not hold up one that can.
        let open = |w: &Wanted| bytes(w.size) <= room && !self.pixels.contains_key(&(w.id, w.size));
        // The files that are here and still to be made into pixels, and their places: the core keeps what a place shows only
        // until two newer ones were read.
        let (mut waiting, mut making) = (0, HashSet::new());
        for w in self.wanted.iter().filter(|w| open(w)) {
            if let Some(Kept::Here { file, .. }) = self.files.get(&w.id) {
                waiting += file.data.len();
                making.insert((w.id.env, w.spot));
            }
        }
        let mut next: Option<(u64, usize, Side)> = None;
        for (n, w) in self.wanted.iter().enumerate().filter(|(_, w)| w.id.env == env) {
            let begun = match self.files.get(&w.id) {
                _ if !open(w) => continue,
                Some(Kept::Here { .. } | Kept::Broken) => continue,
                Some(Kept::Missing(Some(at))) if now.saturating_duration_since(*at) < ASK_AGAIN => continue,
                // One of them would have to go for it, and then come again for this one to go.
                Some(Kept::Coming { size, .. }) if waiting + size > self.limits.files => continue,
                Some(Kept::Coming { data, .. }) => !data.is_empty(),
                _ => false,
            };
            if begun {
                return Some(n);
            }
            if making.contains(&(env, w.spot)) {
                continue;
            }
            let side = (env, w.spot, w.under);
            let Turns { last, gone } = self.spots.get(&side).copied().unwrap_or_default();
            if next.is_none_or(|(best, _, of)| last < best || (gone && of == side)) {
                next = Some((last, n, side));
            }
        }
        next.map(|(_, n, _)| n)
    }

    /// Asks for the wanted picture `n`.
    fn ask(&mut self, n: usize) -> Ask {
        let Wanted {
            id,
            spot,
            terminal,
            under,
            ..
        } = &self.wanted[n];
        let begun = matches!(self.files.get(id), Some(Kept::Coming { data, .. }) if !data.is_empty());
        let side = (id.env, *spot, *under);
        if !begun {
            self.turn += 1;
            if let Some(turns) = self.spots.get_mut(&side) {
                turns.last = self.turn;
            }
            let coming = Kept::Coming {
                data: Vec::new(),
                size: 0,
                used: self.paint,
            };
            self.files.insert(*id, coming);
        }
        let from = match self.files.get(id) {
            Some(Kept::Coming { data, .. }) => data.len() as u32,
            _ => 0,
        };
        self.asked.insert(id.env, (id.key, side));
        Ask {
            env: id.env,
            terminal: terminal.clone(),
            key: id.key,
            from,
        }
    }

    /// The core of `env` answered: the next part of picture `key`, or that it has none.
    pub fn arrived(&mut self, env: usize, key: PictureKey, part: Option<&PicturePart>, now: Instant) {
        if let Some((_, side)) = self.asked.get(&env).copied().filter(|(asked, _)| *asked == key) {
            self.asked.remove(&env);
            if let Some(turns) = self.spots.get_mut(&side) {
                turns.gone = part.is_none();
            }
        }
        let id = Id { env, key };
        let Some(kept @ Kept::Coming { .. }) = self.files.get_mut(&id) else {
            return;
        };
        let Some(part) = part else {
            *kept = Kept::Missing(Some(now));
            return;
        };
        let Kept::Coming { data, size, .. } = kept else {
            return;
        };
        *size = part.size as usize;
        let (size, before) = (*size, data.len());
        let read = size <= PICTURE_MAX_BYTES && base64::decode_onto(part.data.as_bytes(), data);
        if !read || data.len() > size || data.len() == before {
            *kept = Kept::Broken;
        } else if data.len() == size {
            *kept = Kept::Here {
                file: Arc::new(File {
                    format: part.format,
                    size: (part.width, part.height),
                    data: std::mem::take(data),
                }),
                used: self.paint,
            };
        }
        self.trim_files(id);
    }

    /// The link of `env` ended: what was on its way starts again.
    pub fn link_lost(&mut self, env: usize) {
        self.asked.remove(&env);
        self.files
            .retain(|id, file| id.env != env || !matches!(file, Kept::Coming { .. } | Kept::Missing(_)));
    }

    /// The bytes of pixels there is room for beside those the last paint needs.
    fn room(&self) -> usize {
        let used = self.pixels.values().filter(|pixels| pixels.used == self.paint);
        PIXELS_MAX.saturating_sub(used.map(|pixels| pixels.bytes).sum())
    }

    /// The next picture to make, for [`Pictures::made`] to take: none while one is being made.
    pub fn next_job(&mut self) -> Option<Job> {
        if self.making {
            return None;
        }
        let room = self.room();
        let ready = self.wanted.iter().filter_map(|w| match self.files.get(&w.id) {
            Some(Kept::Here { file, .. }) if bytes(w.size) <= room && !self.pixels.contains_key(&(w.id, w.size)) => {
                Some((w, file))
            }
            _ => None,
        });
        // The place that had its turn longest ago, as for the next question: the highest of all would always be the same.
        let turn = |w: &Wanted| self.spots.get(&(w.id.env, w.spot, w.under)).map(|turns| turns.last);
        let job = ready.min_by_key(|(w, _)| turn(w)).map(|(w, file)| Job {
            id: w.id,
            size: w.size,
            file: Arc::clone(file),
        });
        self.making = job.is_some();
        job
    }

    /// `job` gave `image`, or it is no picture. Returns the images that went for it.
    pub fn made(&mut self, job: &Job, image: Option<I>) -> Vec<I> {
        self.making = false;
        let Some(image) = image else {
            self.files.insert(job.id, Kept::Broken);
            return Vec::new();
        };
        let made = Pixels {
            image,
            bytes: bytes(job.size),
            used: self.paint,
        };
        // Those of another size stood in for it.
        let stood_in = |(id, _): &(Id, Size), pixels: &mut Pixels<I>| *id == job.id && pixels.used < self.paint;
        let gone = self.pixels.extract_if(stood_in);
        let mut gone: Vec<I> = gone.map(|(_, pixels)| pixels.image).collect();
        self.pixels.insert((job.id, job.size), made);
        // Last in line is what this paint needs, which fits: it was asked before the job began.
        let mut old: Vec<(u64, (Id, Size))> = self.pixels.iter().map(|(at, pixels)| (pixels.used, *at)).collect();
        old.sort_unstable_by_key(|(used, _)| *used);
        let mut left = self.pixel_bytes();
        for (_, at) in old {
            if left <= PIXELS_MAX {
                break;
            }
            if let Some(pixels) = self.pixels.remove(&at) {
                left -= pixels.bytes;
                gone.push(pixels.image);
            }
        }
        gone
    }

    /// Whether pixels are kept that the last paint did not need.
    pub fn idle(&self) -> bool {
        self.pixels.values().any(|pixels| pixels.used < self.paint)
    }

    /// Lets go of the pixels the last paint did not need: their files make them again.
    pub fn rest(&mut self) -> Vec<I> {
        let idle = self.pixels.extract_if(|_, pixels| pixels.used < self.paint);
        idle.map(|(_, pixels)| pixels.image).collect()
    }

    /// The bytes of pixels kept.
    pub fn pixel_bytes(&self) -> usize {
        self.pixels.values().map(|pixels| pixels.bytes).sum()
    }

    /// Lets go of the files used longest ago until they fit, but not of `new`, of which something came, nor of one on its way.
    /// What the last paint waits for goes only when that alone is far too much: it would be asked for again.
    fn trim_files(&mut self, new: Id) {
        let mut all = 0;
        let mut old: Vec<(bool, u64, usize, Id)> = Vec::new();
        let waits = |id: &Id| {
            let made = |w: &Wanted| self.pixels.contains_key(&(w.id, w.size));
            self.wanted.iter().any(|w| w.id == *id && !made(w))
        };
        for (id, file) in &self.files {
            let (bytes, used) = match file {
                Kept::Here { file, used } => (file.data.len(), *used),
                Kept::Coming { data, used, .. } => (data.len(), *used),
                Kept::Missing(_) | Kept::Broken => continue,
            };
            let bytes = bytes.max(FILE_MIN);
            all += bytes;
            if *id != new && self.asked.get(&id.env).is_none_or(|(key, _)| *key != id.key) {
                old.push((waits(id), used, bytes, *id));
            }
        }
        old.sort_unstable_by_key(|(waits, used, ..)| (*waits, *used));
        for (waits, _, bytes, id) in old {
            if all <= if waits { self.limits.needed } else { self.limits.files } {
                break;
            }
            all -= bytes;
            self.files.remove(&id);
        }
    }
}

fn bytes(size: Size) -> usize {
    let (width, height) = decode::framed(size);
    (width as usize * height as usize * 4).max(PIXELS_MIN)
}

#[cfg(test)]
#[path = "pictures/tests.rs"]
mod tests;
