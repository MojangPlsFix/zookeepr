//! The pictures terminals show, from the stamp in a terminal's text to the pixels GPUI draws.
//!
//! The core sends stamps in the place of pictures. A view that paints says which pictures it needs and how large
//! ([`Pictures::paint`]); this store says which parts to ask the core for ([`Pictures::asks`]), one at a time so that what
//! the user types passes between them, and what to turn into pixels next ([`Pictures::next_job`]), one at a time on a
//! background thread ([`decode`]). What it keeps has two budgets, and what was not painted for longest goes first; what
//! the last paint needed never goes, and what would not fit beside it is not made, so nothing is made and dropped in turns.
//!
//! GPUI-free: `I` is what the UI draws, held here and nowhere else.

use std::collections::HashMap;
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
    /// Its bytes so far; `terminal` shows it. `size` is of all of them, 0 until the first came.
    Coming {
        terminal: String,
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
    wanted: Vec<(Id, Size, String)>,
    /// The picture each environment was asked for.
    asked: HashMap<usize, PictureKey>,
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
            asked: HashMap::new(),
            making: false,
            limits: LIMITS,
        }
    }
}

impl<I: Clone> Pictures<I> {
    /// A view of `terminal` paints `wants`, from low to high: those that are there. The highest is what one sees, so it is
    /// fetched and made first; of an animation the lowest is gone before it came.
    pub fn paint(
        &mut self,
        env: usize,
        terminal: &str,
        wants: impl DoubleEndedIterator<Item = (PictureKey, Size)>,
    ) -> Vec<Option<I>> {
        self.begin_paint();
        let highest_first = wants.rev().map(|(key, size)| self.want(env, terminal, key, size));
        let mut there: Vec<Option<I>> = highest_first.collect();
        there.reverse();
        there
    }

    /// A paint begins: what the last one wanted counts no more.
    fn begin_paint(&mut self) {
        self.paint += 1;
        self.wanted.clear();
    }

    /// Picture `key` of `terminal` at `size` for the paint that began; one of another size until that one is made.
    fn want(&mut self, env: usize, terminal: &str, key: PictureKey, size: Size) -> Option<I> {
        let id = Id { env, key };
        if let Some(Kept::Here { used, .. } | Kept::Coming { used, .. }) = self.files.get_mut(&id) {
            *used = self.paint;
        }
        if let Some(pixels) = self.pixels.get_mut(&(id, size)) {
            pixels.used = self.paint;
            return Some(pixels.image.clone());
        }
        if self.wanted.len() < WANTED_MAX && !self.wanted.iter().any(|(wanted, at, _)| (*wanted, *at) == (id, size)) {
            self.wanted.push((id, size, terminal.to_owned()));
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
        let mut asks = Vec::new();
        let room = self.room();
        // The files that are here and still to be made into pixels.
        let mut waiting = 0;
        for (id, size, terminal) in &self.wanted {
            if self.asked.contains_key(&id.env) || self.pixels.contains_key(&(*id, *size)) {
                continue;
            }
            // It could not be made for this paint, and must not hold up one that can.
            if bytes(*size) > room {
                continue;
            }
            match self.files.get(id) {
                Some(Kept::Here { file, .. }) => {
                    waiting += file.data.len();
                    continue;
                }
                // One of them would have to go for it, and then come again for this one to go.
                Some(Kept::Coming { size, .. }) if waiting + size > self.limits.files => continue,
                _ => {}
            }
            let file = self.files.entry(*id).or_insert(Kept::Missing(None));
            if matches!(file, Kept::Missing(at) if at.is_none_or(|at| now.saturating_duration_since(at) >= ASK_AGAIN)) {
                *file = Kept::Coming {
                    terminal: terminal.clone(),
                    data: Vec::new(),
                    size: 0,
                    used: self.paint,
                };
            }
            if let Kept::Coming { terminal, data, .. } = file {
                self.asked.insert(id.env, id.key);
                asks.push(Ask {
                    env: id.env,
                    terminal: terminal.clone(),
                    key: id.key,
                    from: data.len() as u32,
                });
            }
        }
        asks
    }

    /// The core of `env` answered: the next part of picture `key`, or that it has none.
    pub fn arrived(&mut self, env: usize, key: PictureKey, part: Option<&PicturePart>, now: Instant) {
        if self.asked.get(&env) == Some(&key) {
            self.asked.remove(&env);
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
        let job = self.wanted.iter().find_map(|(id, size, _)| match self.files.get(id) {
            Some(Kept::Here { file, .. }) if bytes(*size) <= room && !self.pixels.contains_key(&(*id, *size)) => {
                Some(Job {
                    id: *id,
                    size: *size,
                    file: Arc::clone(file),
                })
            }
            _ => None,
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
    /// What the last paint waits for goes only when that alone is far too much, the last it would ask for first: it would be
    /// asked for again.
    fn trim_files(&mut self, new: Id) {
        let mut all = 0;
        let mut old: Vec<(bool, u64, usize, Id)> = Vec::new();
        let waits = |id: &Id| {
            let place = self.wanted.iter().position(|(wanted, ..)| wanted == id)?;
            let made =
                (self.wanted.iter()).all(|(wanted, size, _)| wanted != id || self.pixels.contains_key(&(*id, *size)));
            (!made).then_some((self.wanted.len() - place) as u64)
        };
        for (id, file) in &self.files {
            let (bytes, used) = match file {
                Kept::Here { file, used } => (file.data.len(), *used),
                Kept::Coming { data, used, .. } => (data.len(), *used),
                Kept::Missing(_) | Kept::Broken => continue,
            };
            let bytes = bytes.max(FILE_MIN);
            all += bytes;
            if *id != new && self.asked.get(&id.env) != Some(&id.key) {
                let waits = waits(id);
                old.push((waits.is_some(), waits.unwrap_or(used), bytes, *id));
            }
        }
        old.sort_unstable_by_key(|(waits, order, ..)| (*waits, *order));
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
