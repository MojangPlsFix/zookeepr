//! What the formatter leaves out of a paint: what a program can come back to later (its saved modes, its saved cursor, the
//! kitty key flags below those in force) and each screen's cursor shape. libghostty tells most of it only by going back, so a copy of
//! the terminal does.

use std::os::raw::c_void;

use super::*;

/// The DEC modes a program can save (XTSAVE), each with what is saved of it at first. Not those that do something when they
/// are set: 132 columns (3, 40), a held frame (2026) and reports (2033, 2048).
const SAVED: [(u16, bool); 33] = [
    (1, false),
    (4, false),
    (5, false),
    (6, false),
    (7, true),
    (8, false),
    (9, false),
    (12, false),
    (25, true),
    (45, false),
    (47, false),
    (66, false),
    (67, false),
    (69, false),
    (1000, false),
    (1002, false),
    (1003, false),
    (1004, false),
    (1005, false),
    (1006, false),
    (1007, true),
    (1015, false),
    (1016, false),
    (1035, true),
    (1036, true),
    (1039, false),
    (1045, false),
    (1047, false),
    (1049, false),
    (2004, false),
    (2027, false),
    (2031, false),
    (9001, false),
];

/// How deep the stack of kitty key flags is.
const KITTY_STACK: usize = 8;

/// The modes that show the alternate screen, the one that also saves the cursor first.
const ALTERNATE: [u16; 3] = [1049, 1047, 47];

const CURSOR: GhosttyFormatterExtras = GHOSTTY_FORMATTER_EXTRA_CURSOR
    | GHOSTTY_FORMATTER_EXTRA_STYLE
    | GHOSTTY_FORMATTER_EXTRA_PROTECTION
    | GHOSTTY_FORMATTER_EXTRA_CHARSETS;

impl View {
    /// What a viewer needs before anything is painted: the modes `t` has saved, which leaves those in force to be set after.
    pub(super) fn put_saved_modes(self, out: &mut Vec<u8>) -> Result<(), Error> {
        let Some(copy) = self.copy() else { return Ok(()) };
        for (mode, first) in SAVED {
            copy.write(format!("\x1b[?{mode}r").as_bytes());
            let saved = copy.view().mode(Mode::dec(mode))?;
            if saved != first {
                let (set, back) = if saved { ('h', 'l') } else { ('l', 'h') };
                out.extend_from_slice(format!("\x1b[?{mode}{set}\x1b[?{mode}s\x1b[?{mode}{back}").as_bytes());
            }
        }
        Ok(())
    }

    /// Into the alternate screen, by the modes that read as set.
    pub(super) fn put_alternate(self, out: &mut Vec<u8>) -> Result<(), Error> {
        let before = out.len();
        for mode in ALTERNATE {
            if self.mode(Mode::dec(mode))? {
                out.extend_from_slice(format!("\x1b[?{mode}h").as_bytes());
            }
        }
        if out.len() == before {
            out.extend_from_slice(b"\x1b[?1049h");
        }
        Ok(())
    }

    /// The alternate screen that is hidden behind the main one: a program that goes there again has its key flags and its saved
    /// cursor there. Not the text, which every program but the oldest clears. One of those modes can still read as set:
    /// another one of them led back.
    pub(super) fn put_left_alternate(self, out: &mut Vec<u8>) -> Result<(), Error> {
        if let Some(copy) = self.copy() {
            copy.write(b"\x1b[?47h");
            let mut kept = Vec::new();
            copy.view().put_kept(&mut kept)?;
            if kept != b"\x1b[H" {
                out.extend_from_slice(b"\x1b[?47h");
                out.extend(kept);
                out.extend_from_slice(b"\x1b[?47l");
            }
        }
        let mut back = None;
        let mut any = false;
        for mode in ALTERNATE {
            if self.mode(Mode::dec(mode))? {
                any = true;
                out.extend_from_slice(format!("\x1b[?{mode}h").as_bytes());
            } else {
                back = Some(mode);
            }
        }
        if let Some(mode) = back.filter(|_| any) {
            out.extend_from_slice(format!("\x1b[?{mode}l").as_bytes());
        }
        Ok(())
    }

    /// What belongs to the active screen: the cursor a program saved there, and the key flags below those in force, and
    /// the shape of its cursor. Leaves the cursor at home and plain.
    pub(super) fn put_kept(self, out: &mut Vec<u8>) -> Result<(), Error> {
        let Some(copy) = self.copy() else { return Ok(()) };
        let t = copy.view();
        let mut flags = Vec::with_capacity(KITTY_STACK);
        for _ in 0..KITTY_STACK {
            flags.push(t.kitty_flags()?);
            copy.write(b"\x1b[<u");
        }
        // From the lowest that is on; what is below it is off, as in a fresh terminal.
        while flags.last() == Some(&0) {
            flags.pop();
        }
        for (n, flags) in flags.into_iter().rev().enumerate() {
            let put = if n == 0 {
                format!("\x1b[={flags};1u")
            } else {
                format!("\x1b[>{flags}u")
            };
            out.extend_from_slice(put.as_bytes());
        }
        if self.mode(Mode::dec(1048))? {
            out.extend_from_slice(b"\x1b[H\x1b[?1048h");
        }
        copy.write(b"\x1b8");
        let origin = t.mode(Mode::dec(6))?;
        let saved = t.extras(CURSOR)?;
        if origin || saved != b"\x1b[1;1H\x1b[0m" {
            if origin {
                out.extend_from_slice(b"\x1b[?6h");
            }
            out.extend_from_slice(&saved);
            out.extend_from_slice(b"\x1b7\x1b[?6l\x1b[0m\x1b[0\"q\x0f\x1b(B\x1b)B\x1b*B\x1b+B");
        }
        // One that does not show has no shape to tell.
        copy.write(b"\x1b[?25h");
        let shape = match copy.shape()? {
            GhosttyCursorStyle_GHOSTTY_CURSOR_STYLE_UNDERLINE => Some(3),
            GhosttyCursorStyle_GHOSTTY_CURSOR_STYLE_BAR => Some(5),
            _ => None,
        };
        if let Some(shape) = shape {
            // Whether it blinks is a mode, for both screens.
            let steady = u8::from(!self.mode(Mode::dec(12))?);
            out.extend_from_slice(format!("\x1b[{} q", shape + steady).as_bytes());
        }
        out.extend_from_slice(b"\x1b[H");
        Ok(())
    }

    fn kitty_flags(self) -> Result<u8, Error> {
        let mut flags: GhosttyKittyKeyFlags = 0;
        self.get(
            GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_KITTY_KEYBOARD_FLAGS,
            &mut flags,
        )?;
        Ok(flags)
    }

    /// `extras` alone.
    fn extras(self, extras: GhosttyFormatterExtras) -> Result<Vec<u8>, Error> {
        let top = self.history_rows()?;
        let Some(cell) = self.grid_ref(0, top) else {
            return Ok(Vec::new());
        };
        // The formatter has no way to leave the text out.
        let text = self.format(&span(cell, cell), 0)?;
        let all = self.format(&span(cell, cell), extras)?;
        Ok(all.strip_prefix(text.as_slice()).unwrap_or_default().to_vec())
    }

    /// This terminal as it is now, without its history, to try things on.
    fn copy(self) -> Option<Restored> {
        let mut kept = Snapshot::default();
        let writer = GhosttyWriter {
            write: Some(Snapshot::write),
            userdata: (&raw mut kept).cast(),
        };
        // SAFETY: the terminal is live, and `kept` outlives the call, which is the only one to use it. The writer ends it
        // once the screens are written, which is an error here.
        let _ = unsafe { ghostty_snapshot_encode(self.0, writer) };
        if !kept.ready {
            return None;
        }
        decode(&kept.bytes, |decoder, raw| {
            // SAFETY: the decoder is live and `raw` is a valid out pointer.
            unsafe { ghostty_snapshot_decoder_ready(decoder, raw) }
        })
    }
}

impl Restored {
    pub(super) fn write(&self, bytes: &[u8]) {
        // SAFETY: the terminal is live and registers no callbacks; the bytes are readable for their length.
        unsafe { ghostty_terminal_vt_write(self.0, bytes.as_ptr(), bytes.len()) };
    }

    fn shape(&self) -> Result<GhosttyCursorStyle, Error> {
        let mut state = ptr::null_mut();
        // SAFETY: NULL selects the default allocator and `state` is a valid out pointer.
        check("ghostty_render_state_new", unsafe {
            ghostty_render_state_new(ptr::null(), &mut state)
        })?;
        let mut shape = GhosttyCursorStyle_GHOSTTY_CURSOR_STYLE_BLOCK;
        // SAFETY: both handles are live, and the data takes a pointer to a visual style.
        let told = unsafe {
            check(
                "ghostty_render_state_update",
                ghostty_render_state_update(state, self.0),
            )
            .and_then(|()| {
                let data = GhosttyRenderStateData_GHOSTTY_RENDER_STATE_DATA_CURSOR_VISUAL_STYLE;
                let out = (&raw mut shape).cast();
                check("ghostty_render_state_get", ghostty_render_state_get(state, data, out))
            })
        };
        // SAFETY: the state is live and freed exactly once.
        unsafe { ghostty_render_state_free(state) };
        told.map(|()| shape)
    }
}

/// The first part of a snapshot: the terminal and its screens. The history behind it can be a hundred times that.
#[derive(Default)]
struct Snapshot {
    bytes: Vec<u8>,
    /// Where the next record begins.
    next: usize,
    ready: bool,
}

impl Snapshot {
    const ENVELOPE: usize = 10;
    const HEADER: usize = 10;
    /// The tag of the record behind the last screen.
    const READY: u16 = 5;

    unsafe extern "C" fn write(userdata: *mut c_void, data: *const u8, len: usize) -> bool {
        // SAFETY: `userdata` is the `Snapshot` of `View::copy`, which nothing else uses during the call.
        let kept = unsafe { &mut *userdata.cast::<Snapshot>() };
        if len > 0 {
            // SAFETY: libghostty passes `len` readable bytes.
            kept.bytes
                .extend_from_slice(unsafe { std::slice::from_raw_parts(data, len) });
        }
        kept.follow();
        !kept.ready
    }

    fn follow(&mut self) {
        self.next = self.next.max(Self::ENVELOPE);
        while !self.ready
            && let Some([tag, tag_high, a, b, c, d, ..]) = self.bytes.get(self.next..self.next + Self::HEADER)
        {
            let end = self.next + Self::HEADER + u32::from_le_bytes([*a, *b, *c, *d]) as usize;
            if end > self.bytes.len() {
                return;
            }
            self.ready = u16::from_le_bytes([*tag, *tag_high]) == Self::READY;
            self.next = end;
        }
    }
}
