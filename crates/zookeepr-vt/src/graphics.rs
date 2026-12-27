//! Pictures in a terminal: the kitty graphics commands of a program are taken out of its output, and libghostty tracks
//! a small stamp for each picture instead ([`zookeepr_proto::picture`]).
//!
//! [`Terminal::write_program`] hands every graphics command to its caller, who answers with stamps; libghostty's own
//! parser says where such a string starts, so none passes in another spelling. Once [`Terminal::enable_pictures`] was
//! called, [`Terminal::write`] lets only stamps through, which is what a viewer of another machine's terminal needs.
//! Without it libghostty has no storage for images and ignores them.

// bindgen names C enum values `<Enum>_<VARIANT>`.
#![allow(non_upper_case_globals)]

use std::collections::HashSet;
use std::ptr;

use ghostty_vt_sys::*;
use zookeepr_proto::picture::{self, STAMP_COMMAND_MAX, STAMP_PLACES_MAX, Stamp, StampCommand, stamp_command};

use crate::terminal::{Error, Terminal, check};
use crate::text::{blank_selection, optional};

/// The bytes of stamps one screen holds: more than its places and those between two sweeps take, so that libghostty never
/// has to choose what goes.
pub(crate) const STAMPS_MAX: u64 = 16 << 20;
/// How many stamps come in on a screen before what became of the ones before them is looked at.
const SWEEP_AFTER: u32 = 1024;
/// The most places on a screen. The core has fewer ([`STAMP_PLACES_MAX`]) and says when one goes, but not when its row leaves
/// the core's scrollback, which can be shorter than a viewer's.
const PLACES_MAX: usize = 4 * STAMP_PLACES_MAX;

/// What a program wrote, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Output<'a> {
    /// The terminal has these bytes.
    Text(&'a [u8]),
    /// A graphics command it has not: what stands between the `G` and the end.
    Graphics(Vec<u8>),
    /// One longer than the limit, of which this is the start.
    TooLong(Vec<u8>),
}

/// The start of a command longer than the limit that is kept: its keys.
const KEPT_OF_TOO_LONG: usize = 1 << 10;

/// A graphics command of which the end has not come.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Unfinished {
    pub bytes: Vec<u8>,
    /// Longer than the limit; `bytes` is its start.
    pub too_long: bool,
    /// The first half of its end came.
    pub closing: bool,
}

/// Where the output stands between two writes.
#[derive(Debug, Default)]
pub(crate) enum Split {
    #[default]
    Text,
    /// A string began that is a graphics command if its first byte is `G`.
    Opened,
    Command(Unfinished),
}

/// What came in of stamps on one screen. libghostty keeps an image whose row went out of the scrollback, and every place it
/// ever got: left alone, each new one costs more than the one before.
#[derive(Debug, Default)]
pub(crate) struct Stamped {
    /// The images it may still have.
    images: HashSet<u32>,
    /// The last image that came: its place may be yet to come.
    last: u32,
    /// Stamps since the last sweep.
    since: u32,
    /// It has as many places as it may: new ones are dropped until the next sweep finds room.
    full: bool,
}

/// Whether `byte` ends an APC string, as libghostty's parser has it.
fn ends(byte: u8) -> bool {
    matches!(byte, 0x18 | 0x1a | 0x1b | 0x80..=0x97 | 0x99..=0x9d)
}

/// The first byte's meaning after an APC string began: its content, or nothing (libghostty skips it).
fn skipped(byte: u8) -> bool {
    byte >= 0x80 && !ends(byte)
}

impl Unfinished {
    fn push(&mut self, bytes: &[u8], max: usize) {
        if self.too_long {
            return;
        }
        self.bytes.extend(bytes.iter().filter(|&&b| !skipped(b)));
        if self.bytes.len() > max {
            self.too_long = true;
            self.bytes.truncate(KEPT_OF_TOO_LONG);
            self.bytes.shrink_to_fit();
        }
    }

    fn done(self) -> Output<'static> {
        if self.too_long {
            Output::TooLong(self.bytes)
        } else {
            Output::Graphics(self.bytes)
        }
    }
}

/// Where a stamp is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placed {
    pub image: u32,
    pub placement: u32,
    /// The text says where: placeholders name it.
    pub in_text: bool,
    pub cols: u32,
    pub rows: u32,
    pub z: i32,
    /// The rows of the stamp's pixels that show: from, and how many (0: all).
    pub crop: (u32, u32),
    /// Its first cell: the column, and the row from the top of the scrollback. None in text and once its row is gone.
    pub at: Option<(u16, u32)>,
}

impl Terminal {
    /// Lets stamps in: images at all, which are off otherwise. Nothing else gets past [`Terminal::write`] from here on.
    pub fn enable_pictures(&mut self) -> Result<(), Error> {
        let (storage, command) = (STAMPS_MAX, STAMP_COMMAND_MAX);
        // SAFETY: `raw` is live; the option takes a uint64_t pointer to a local.
        check("ghostty_terminal_set(KITTY_IMAGE_STORAGE_LIMIT)", unsafe {
            ghostty_terminal_set(
                self.raw_terminal(),
                GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_KITTY_IMAGE_STORAGE_LIMIT,
                (&raw const storage).cast(),
            )
        })?;
        // A second bound under the one of `is_stamp`: no command of a program fills libghostty's buffer.
        // SAFETY: `raw` is live; the option takes a size_t pointer to a local.
        check("ghostty_terminal_set(APC_MAX_BYTES_KITTY)", unsafe {
            ghostty_terminal_set(
                self.raw_terminal(),
                GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_APC_MAX_BYTES_KITTY,
                (&raw const command).cast(),
            )
        })?;
        self.split = Some(Split::Text);
        Ok(())
    }

    /// Parses a program's output, giving `on` the bytes the terminal took and, in their place, the graphics commands it did
    /// not take, none longer than `max` bytes. `on` may write to the terminal; what it writes comes before the rest.
    pub fn write_program(&mut self, bytes: &[u8], max: usize, on: &mut dyn FnMut(&mut Terminal, Output<'_>)) {
        self.split_write(bytes, max, on);
        self.wrote();
    }

    /// [`Terminal::write`] with pictures on.
    pub(crate) fn write_stamps(&mut self, bytes: &[u8]) {
        self.split_write(bytes, STAMP_COMMAND_MAX, &mut |term, output| {
            if let Output::Graphics(command) = output
                && let Some(does) = stamp_command(&command)
                && term.takes(does)
            {
                term.write_raw(&[b"\x1b_G", &command[..], b"\x1b\\"].concat());
            }
        });
    }

    /// Whether a stamp's command goes to libghostty: a place only while there is room for one.
    fn takes(&mut self, command: StampCommand) -> bool {
        if command == StampCommand::Delete {
            return true;
        }
        let screen = usize::from(self.is_alt_screen().unwrap_or(false));
        self.stamped[screen].since += 1;
        if self.stamped[screen].since >= SWEEP_AFTER {
            self.sweep(screen);
        }
        let stamped = &mut self.stamped[screen];
        if let StampCommand::Store(id) = command {
            stamped.images.insert(id);
            stamped.last = id;
            return true;
        }
        !stamped.full
    }

    /// Deletes the images of the active `screen` that show nowhere any more, and counts the places of the others.
    fn sweep(&mut self, screen: usize) {
        let Ok(places) = placements(self.raw_terminal(), |_| true) else {
            return;
        };
        let shows = |place: &&Placed| place.in_text || place.at.is_some();
        let mut live: HashSet<u32> = places.iter().filter(shows).map(|place| place.image).collect();
        live.insert(self.stamped[screen].last);
        let images = std::mem::take(&mut self.stamped[screen].images);
        for &gone in images.difference(&live) {
            self.write_raw(&picture::delete(gone));
        }
        let left = places.iter().filter(|place| live.contains(&place.image)).count();
        let stamped = &mut self.stamped[screen];
        stamped.images = images.intersection(&live).copied().collect();
        stamped.since = 0;
        stamped.full = left > PLACES_MAX;
    }

    fn split_write(&mut self, mut bytes: &[u8], max: usize, on: &mut dyn FnMut(&mut Terminal, Output<'_>)) {
        // While `on` runs the terminal is between two strings.
        let mut split = self.split.replace(Split::Text).unwrap_or_default();
        while let Some(&first) = bytes.first() {
            split = match split {
                Split::Text => {
                    let (taken, opened) = self.write_until_string(bytes);
                    on(self, Output::Text(&bytes[..taken]));
                    bytes = &bytes[taken..];
                    if opened { Split::Opened } else { Split::Text }
                }
                Split::Opened if first == b'G' => {
                    bytes = &bytes[1..];
                    Split::Command(Unfinished::default())
                }
                Split::Opened if skipped(first) => {
                    bytes = &bytes[1..];
                    Split::Opened
                }
                Split::Opened => Split::Text,
                Split::Command(mut command) if command.closing => {
                    // Anything but the second half gives the command up, and the rest is output again.
                    if first == b'\\' {
                        self.write_raw(b"\\");
                        on(self, Output::Text(b"\\"));
                        bytes = &bytes[1..];
                        command.closing = false;
                        on(self, command.done());
                    }
                    Split::Text
                }
                Split::Command(mut command) => {
                    let len = bytes.iter().position(|&b| ends(b)).unwrap_or(bytes.len());
                    command.push(&bytes[..len], max);
                    bytes = &bytes[len..];
                    match bytes.first() {
                        None => Split::Command(command),
                        Some(0x1b) => {
                            self.write_raw(b"\x1b");
                            on(self, Output::Text(b"\x1b"));
                            bytes = &bytes[1..];
                            command.closing = true;
                            Split::Command(command)
                        }
                        Some(0x9c) => {
                            self.write_raw(b"\x9c");
                            on(self, Output::Text(b"\x9c"));
                            bytes = &bytes[1..];
                            on(self, command.done());
                            Split::Text
                        }
                        Some(_) => Split::Text,
                    }
                }
            };
        }
        self.split = Some(split);
    }

    /// Writes up to the start of the next string that can be a graphics command: how many bytes were taken, and whether
    /// one started.
    fn write_until_string(&mut self, bytes: &[u8]) -> (usize, bool) {
        let mut stop = GhosttyTerminalWriteStop {
            size: size_of::<GhosttyTerminalWriteStop>(),
            consumed: 0,
            reached: 0,
            kind: 0,
            introducer: 0,
            end: 0,
            byte: 0,
        };
        // SAFETY: `raw` is live, `bytes` is readable for its length and `stop` a valid sized struct; hooks reach the state
        // through userdata while this function holds no reference to it.
        let rc = unsafe {
            ghostty_terminal_vt_write_until(
                self.raw_terminal(),
                bytes.as_ptr(),
                bytes.len(),
                GhosttyTerminalBoundary_GHOSTTY_TERMINAL_BOUNDARY_APC_START as _,
                &mut stop,
            )
        };
        if rc == GhosttyResult_GHOSTTY_SUCCESS {
            (stop.consumed, true)
        } else {
            (bytes.len(), false)
        }
    }

    /// The graphics command whose end has not come, for a terminal that takes this one's place.
    pub fn unfinished(&self) -> Option<&Unfinished> {
        match &self.split {
            Some(Split::Command(command)) => Some(command),
            _ => None,
        }
    }

    /// Goes on with `command` of the terminal this one takes the place of, after its repaint.
    pub fn resume_unfinished(&mut self, command: Unfinished) {
        self.split = Some(Split::Command(command));
    }

    /// Changes whenever a stamp of the active screen came, changed or went; 0 while it never had one, also after a full
    /// reset.
    pub fn stamps_generation(&self) -> u64 {
        generation(self.raw_terminal()).unwrap_or(0)
    }

    /// The stamps of the active screen.
    pub fn stamps(&self) -> Result<Vec<Placed>, Error> {
        placements(self.raw_terminal(), |_| true)
    }

    /// Those of the images `wanted` that the active screen shows at cells, by their numbers, and what each says.
    pub fn stamps_of(&self, wanted: impl Fn(u32) -> bool) -> Result<Vec<(Placed, Stamp)>, Error> {
        let placed = placements(self.raw_terminal(), wanted)?;
        let shown = placed.into_iter().filter(|placed| placed.at.is_some());
        let read = |placed: Placed| Some((placed, Stamp::read(&pixels(self.raw_terminal(), placed.image)?)?));
        Ok(shown.filter_map(read).collect())
    }
}

/// The image storage of the active screen of the live `terminal`.
fn storage(terminal: GhosttyTerminal) -> Option<GhosttyKittyGraphics> {
    let mut graphics: GhosttyKittyGraphics = ptr::null_mut();
    // SAFETY: the terminal is live; KITTY_GRAPHICS writes a GhosttyKittyGraphics.
    let rc = unsafe {
        ghostty_terminal_get(
            terminal,
            GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_KITTY_GRAPHICS,
            (&raw mut graphics).cast(),
        )
    };
    (rc == GhosttyResult_GHOSTTY_SUCCESS && !graphics.is_null()).then_some(graphics)
}

pub(crate) fn generation(terminal: GhosttyTerminal) -> Option<u64> {
    let mut generation = 0u64;
    // SAFETY: the storage is live until the next mutation, which does not happen here; GENERATION writes a uint64_t.
    let rc = unsafe {
        ghostty_kitty_graphics_get(
            storage(terminal)?,
            GhosttyKittyGraphicsData_GHOSTTY_KITTY_GRAPHICS_DATA_GENERATION,
            (&raw mut generation).cast(),
        )
    };
    (rc == GhosttyResult_GHOSTTY_SUCCESS).then_some(generation)
}

/// The pixels of image `id` of the live `terminal`.
pub(crate) fn pixels(terminal: GhosttyTerminal, id: u32) -> Option<Vec<u8>> {
    let mut data = GhosttyString {
        ptr: ptr::null(),
        len: 0,
    };
    // SAFETY: the storage is live until the next mutation, which does not happen here; an unknown id gives NULL, which
    // `image_get` answers with an error; PIXELS writes a GhosttyString.
    let rc = unsafe {
        ghostty_kitty_graphics_image_get(
            ghostty_kitty_graphics_image(storage(terminal)?, id),
            GhosttyKittyGraphicsImageData_GHOSTTY_KITTY_GRAPHICS_IMAGE_DATA_PIXELS,
            (&raw mut data).cast(),
        )
    };
    if rc != GhosttyResult_GHOSTTY_SUCCESS || data.ptr.is_null() {
        return None;
    }
    // SAFETY: on success `data` borrows terminal-owned bytes, valid until the next mutation.
    Some(unsafe { std::slice::from_raw_parts(data.ptr, data.len) }.to_vec())
}

/// A placement iterator, freed on drop.
struct Placements(GhosttyKittyGraphicsPlacementIterator);

impl Placements {
    fn get<T: Default>(&self, data: GhosttyKittyGraphicsPlacementData) -> Result<T, Error> {
        let mut out = T::default();
        // SAFETY: the iterator is on a placement; every caller asks for the type kitty_graphics.h documents for `data`.
        check("ghostty_kitty_graphics_placement_get", unsafe {
            ghostty_kitty_graphics_placement_get(self.0, data, (&raw mut out).cast())
        })?;
        Ok(out)
    }

    /// The first cell of the placement the iterator is on.
    fn at(&self, image: GhosttyKittyGraphicsImage, terminal: GhosttyTerminal) -> Result<Option<(u16, u32)>, Error> {
        let mut cells = blank_selection();
        // SAFETY: the iterator is on a placement of `image`, all handles are live and `cells` is a valid out pointer.
        let rc = unsafe { ghostty_kitty_graphics_placement_rect(self.0, image, terminal, &mut cells) };
        if !optional("ghostty_kitty_graphics_placement_rect", rc)? {
            return Ok(None);
        }
        let mut at = GhosttyPointCoordinate { x: 0, y: 0 };
        // SAFETY: `cells.start` is a reference into the live terminal, which was not changed since.
        let rc = unsafe {
            ghostty_terminal_point_from_grid_ref(
                terminal,
                &cells.start,
                GhosttyPointTag_GHOSTTY_POINT_TAG_SCREEN,
                &mut at,
            )
        };
        Ok(optional("ghostty_terminal_point_from_grid_ref", rc)?.then_some((at.x, at.y)))
    }
}

impl Drop for Placements {
    fn drop(&mut self) {
        // SAFETY: the iterator is live and freed exactly once, here.
        unsafe { ghostty_kitty_graphics_placement_iterator_free(self.0) };
    }
}

/// The placements on the active screen of the live `terminal` whose image is `wanted`, by image and placement.
pub(crate) fn placements(terminal: GhosttyTerminal, wanted: impl Fn(u32) -> bool) -> Result<Vec<Placed>, Error> {
    // Empty for as long as nothing was ever placed, which is every terminal without pictures.
    let Some(graphics) = storage(terminal).filter(|_| generation(terminal).is_some_and(|generation| generation > 0))
    else {
        return Ok(Vec::new());
    };
    let mut raw = ptr::null_mut();
    // SAFETY: NULL selects the default allocator and `raw` is a valid out pointer.
    check("ghostty_kitty_graphics_placement_iterator_new", unsafe {
        ghostty_kitty_graphics_placement_iterator_new(ptr::null(), &mut raw)
    })?;
    let mut all = Placements(raw);
    // SAFETY: the storage is live; PLACEMENT_ITERATOR fills the iterator it is given.
    check("ghostty_kitty_graphics_get(PLACEMENT_ITERATOR)", unsafe {
        ghostty_kitty_graphics_get(
            graphics,
            GhosttyKittyGraphicsData_GHOSTTY_KITTY_GRAPHICS_DATA_PLACEMENT_ITERATOR,
            (&raw mut all.0).cast(),
        )
    })?;
    let mut out = Vec::new();
    // SAFETY: the iterator is live and the terminal unchanged since it was filled.
    while unsafe { ghostty_kitty_graphics_placement_next(all.0) } {
        let image = all.get(GhosttyKittyGraphicsPlacementData_GHOSTTY_KITTY_GRAPHICS_PLACEMENT_DATA_IMAGE_ID)?;
        if !wanted(image) {
            continue;
        }
        // SAFETY: the storage is live; an unknown id gives NULL, which `placement_rect` answers with an error.
        let handle = unsafe { ghostty_kitty_graphics_image(graphics, image) };
        let crop = (
            all.get(GhosttyKittyGraphicsPlacementData_GHOSTTY_KITTY_GRAPHICS_PLACEMENT_DATA_SOURCE_Y)?,
            all.get(GhosttyKittyGraphicsPlacementData_GHOSTTY_KITTY_GRAPHICS_PLACEMENT_DATA_SOURCE_HEIGHT)?,
        );
        out.push(Placed {
            image,
            placement: all.get(GhosttyKittyGraphicsPlacementData_GHOSTTY_KITTY_GRAPHICS_PLACEMENT_DATA_PLACEMENT_ID)?,
            in_text: all.get(GhosttyKittyGraphicsPlacementData_GHOSTTY_KITTY_GRAPHICS_PLACEMENT_DATA_IS_VIRTUAL)?,
            cols: all.get(GhosttyKittyGraphicsPlacementData_GHOSTTY_KITTY_GRAPHICS_PLACEMENT_DATA_COLUMNS)?,
            rows: all.get(GhosttyKittyGraphicsPlacementData_GHOSTTY_KITTY_GRAPHICS_PLACEMENT_DATA_ROWS)?,
            z: all.get(GhosttyKittyGraphicsPlacementData_GHOSTTY_KITTY_GRAPHICS_PLACEMENT_DATA_Z)?,
            crop,
            at: all.at(handle, terminal)?,
        });
    }
    // The storage is a hash map.
    out.sort_unstable_by_key(|placed| (placed.image, placed.placement));
    Ok(out)
}
