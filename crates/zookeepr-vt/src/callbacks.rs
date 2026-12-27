//! libghostty-vt effect callbacks, routed into one [`Hooks`] value per terminal.
//!
//! Soundness model. `Terminal::new` boxes a [`HookState`] and registers its address as `GHOSTTY_TERMINAL_OPT_USERDATA`;
//! the box lives until after `ghostty_terminal_free`. libghostty calls the trampolines below only synchronously, from
//! inside `ghostty_terminal_vt_write` or `ghostty_terminal_resize`, which `Terminal` calls through `&mut self` while
//! holding no reference into the state. A trampoline therefore holds the only reference to the state for the length of
//! the call. Hook closures are `'static`, so they cannot reach the `Terminal` that runs them and cannot re-enter
//! libghostty on it.
//!
//! Panics never cross the C boundary: every trampoline runs inside `catch_unwind`. The first panic is parked in the
//! state, later callbacks of the same call are skipped, and `Terminal` re-raises the panic once libghostty returns.
//!
//! A program may write the clipboard (OSC 52, D44), never read it: `CLIPBOARD_READ` is never registered, so a query is
//! not answered.

// bindgen names C enum values `<Enum>_<VARIANT>`; they are matched as patterns here.
#![allow(non_upper_case_globals)]

use crate::terminal::{Error, check};
use ghostty_vt_sys::*;
use std::any::Any;
use std::borrow::Cow;
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;

/// Largest OSC payload (the bytes after `<code>;`) the unknown-OSC hook receives. Longer sequences are dropped
/// whole; the text after them still renders (AC-VT-19).
pub const UNKNOWN_OSC_MAX_PAYLOAD: usize = 64 * 1024;

/// Room for the numeric code and its `;` in front of the payload (`u32::MAX` has 10 digits).
const UNKNOWN_OSC_CODE_BYTES: usize = 11;

type WritePtyHook = Box<dyn FnMut(&[u8]) + Send>;
type TitleHook = Box<dyn FnMut(&str) + Send>;
type SemanticPromptHook = Box<dyn for<'a> FnMut(SemanticPrompt<'a>) + Send>;
type ProgramStatusHook = Box<dyn for<'a> FnMut(ProgramStatus<'a>) + Send>;
type NotificationHook = Box<dyn for<'a> FnMut(Notification<'a>) + Send>;
type ClipboardHook = Box<dyn FnMut(&str) + Send>;

/// The longest text a program puts on the clipboard; a longer write is ignored.
pub const CLIPBOARD_MAX: usize = 1 << 20;
type UnknownOscHook = Box<dyn for<'a> FnMut(UnknownOsc<'a>) + Send>;

/// The effects a terminal reports. A hook that is not set is not registered with libghostty at all, which matters:
/// without `write_pty` no query is ever answered (the app's mirror VT relies on this, AC-VT-13), and without
/// `program_status` the `OSC 7501;?` probe gets no reply.
///
/// Every payload is borrowed for the call only; copy what you keep.
#[derive(Default)]
pub struct Hooks {
    write_pty: Option<WritePtyHook>,
    title: Option<TitleHook>,
    cwd: Option<Box<dyn FnMut(ReportedCwd) + Send>>,
    semantic_prompt: Option<SemanticPromptHook>,
    program_status: Option<ProgramStatusHook>,
    notification: Option<NotificationHook>,
    clipboard: Option<ClipboardHook>,
    unknown_osc: Option<UnknownOscHook>,
    reset: Option<Box<dyn FnMut() + Send>>,
}

impl Hooks {
    pub fn new() -> Hooks {
        Hooks::default()
    }

    /// Replies for the PTY (DA1/DA2, DSR, mode reports, `OSC 7501;?`, …), in order.
    pub fn on_write_pty(mut self, f: impl FnMut(&[u8]) + Send + 'static) -> Hooks {
        self.write_pty = Some(Box::new(f));
        self
    }

    /// The new window title after OSC 0 / OSC 2.
    pub fn on_title(mut self, f: impl FnMut(&str) + Send + 'static) -> Hooks {
        self.title = Some(Box::new(f));
        self
    }

    /// A decoded working-directory report: OSC 7 (`file://` or `kitty-shell-cwd://`), OSC 9;9 or OSC 1337
    /// `CurrentDir`. Malformed and cleared reports are not delivered.
    pub fn on_cwd(mut self, f: impl FnMut(ReportedCwd) + Send + 'static) -> Hooks {
        self.cwd = Some(Box::new(f));
        self
    }

    /// OSC 133 shell-integration marks.
    pub fn on_semantic_prompt(mut self, f: impl for<'a> FnMut(SemanticPrompt<'a>) + Send + 'static) -> Hooks {
        self.semantic_prompt = Some(Box::new(f));
        self
    }

    /// Validated OSC 7501 program status reports. Setting this also makes the terminal answer `OSC 7501;?`.
    pub fn on_program_status(mut self, f: impl for<'a> FnMut(ProgramStatus<'a>) + Send + 'static) -> Hooks {
        self.program_status = Some(Box::new(f));
        self
    }

    /// Desktop notifications (OSC 9 and OSC 777 `notify`).
    pub fn on_notification(mut self, f: impl for<'a> FnMut(Notification<'a>) + Send + 'static) -> Hooks {
        self.notification = Some(Box::new(f));
        self
    }

    /// Text a program puts on the clipboard (`OSC 52 ; c`, or the kitty protocol's write): UTF-8 of 1 to
    /// [`CLIPBOARD_MAX`] bytes. Writes to another selection, empty and longer ones are ignored.
    pub fn on_clipboard(mut self, f: impl FnMut(&str) + Send + 'static) -> Hooks {
        self.clipboard = Some(Box::new(f));
        self
    }

    /// Complete OSC sequences libghostty does not implement (OSC 7577, the Program Resume Protocol), with a numeric
    /// code and a payload of at most [`UNKNOWN_OSC_MAX_PAYLOAD`] bytes.
    pub fn on_unknown_osc(mut self, f: impl for<'a> FnMut(UnknownOsc<'a>) + Send + 'static) -> Hooks {
        self.unknown_osc = Some(Box::new(f));
        self
    }

    /// A full reset (RIS, `ESC c`) by the program: title, cwd and status records are gone.
    pub fn on_reset(mut self, f: impl FnMut() + Send + 'static) -> Hooks {
        self.reset = Some(Box::new(f));
        self
    }

    fn wanted(&self) -> Wanted {
        Wanted {
            write_pty: self.write_pty.is_some(),
            title: self.title.is_some(),
            cwd: self.cwd.is_some(),
            semantic_prompt: self.semantic_prompt.is_some(),
            program_status: self.program_status.is_some(),
            notification: self.notification.is_some(),
            clipboard: self.clipboard.is_some(),
            unknown_osc: self.unknown_osc.is_some(),
            reset: self.reset.is_some(),
        }
    }
}

/// Which hooks are set, taken before the hooks move into their [`HookState`].
#[derive(Clone, Copy)]
struct Wanted {
    write_pty: bool,
    title: bool,
    cwd: bool,
    semantic_prompt: bool,
    program_status: bool,
    notification: bool,
    clipboard: bool,
    unknown_osc: bool,
    reset: bool,
}

/// A working directory reported by the shell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReportedCwd {
    /// The URI host of an OSC 7 report (`None` for `file:///…` and for bare paths). Deciding whether it is this
    /// machine is the caller's business.
    pub host: Option<String>,
    /// The decoded absolute path (`/tmp/a b`, `C:\x`, `C:/x`).
    pub path: String,
}

/// One OSC 133 mark.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SemanticPrompt<'a> {
    /// `133;A`: the shell started drawing a prompt.
    PromptStart(PromptKind),
    /// `133;B`: the user can type.
    InputStart,
    /// `133;C`: the command runs; `command` is empty unless the shell sent it.
    OutputStart { command: Cow<'a, str> },
    /// `133;D[;code]`: the command finished; `None` when the shell sent no exit code.
    CommandEnd { exit_code: Option<i32> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptKind {
    Primary,
    Right,
    Continuation,
    Secondary,
}

/// One validated OSC 7501 report, strings already decoded by libghostty.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProgramStatus<'a> {
    pub state: StatusState,
    /// What a blocked program needs; `None` otherwise or when unsaid.
    pub kind: Option<StatusKind>,
    /// 0–100 for working/blocked reports that carry one.
    pub progress: Option<u8>,
    /// Empty for the root record.
    pub id: Cow<'a, str>,
    pub app: Cow<'a, str>,
    pub title: Cow<'a, str>,
    pub message: Cow<'a, str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusState {
    Idle,
    Working,
    Done,
    Blocked,
    Error,
    /// Remove the record with this id and every record beneath it (all records for an empty id).
    Clear,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusKind {
    Permission,
    Question,
    Auth,
}

/// A desktop notification request; `title` is empty for OSC 9.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notification<'a> {
    pub title: Cow<'a, str>,
    pub body: Cow<'a, str>,
}

/// A complete OSC sequence libghostty does not implement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnknownOsc<'a> {
    /// The number after `ESC ]`.
    pub code: u32,
    /// The bytes after `<code>;`, untrusted and possibly binary.
    pub payload: &'a [u8],
    /// How the program ended the sequence; a reply should end the same way.
    pub terminator: OscTerminator,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OscTerminator {
    /// `ESC \`
    St,
    /// `BEL`
    Bel,
}

/// The userdata libghostty hands every trampoline.
pub(crate) struct HookState {
    hooks: Hooks,
    /// The first panic raised by a hook during the current libghostty call.
    panic: Option<Box<dyn Any + Send>>,
}

impl HookState {
    pub(crate) fn new(hooks: Hooks) -> HookState {
        HookState { hooks, panic: None }
    }

    pub(crate) fn take_panic(&mut self) -> Option<Box<dyn Any + Send>> {
        self.panic.take()
    }
}

/// Registers `state` as userdata and a trampoline for every set hook; clipboard reads stay unanswered.
///
/// # Safety
/// `raw` is a live terminal and `state` a live, uniquely owned `HookState` that outlives `raw`.
pub(crate) unsafe fn register(raw: GhosttyTerminal, state: *mut HookState) -> Result<(), Error> {
    // SAFETY: the caller guarantees `state` is live; no callback runs while options are set, so this shared borrow
    // is the only access.
    let wanted = unsafe { &(*state).hooks }.wanted();
    let set = |option: GhosttyTerminalOption, value: *const c_void| {
        // SAFETY: `raw` is live (caller contract); every value below is the input type terminal.h documents for its
        // option: the userdata pointer, a callback of the option's typedef (type-checked by `callback!`), a size_t
        // pointer to a local, or NULL to unset.
        check("ghostty_terminal_set", unsafe {
            ghostty_terminal_set(raw, option, value)
        })
    };
    macro_rules! callback {
        ($on:expr, $ty:ty, $f:expr) => {{
            let f: $ty = Some($f);
            match f {
                Some(f) if $on => f as *const c_void,
                _ => ptr::null(),
            }
        }};
    }
    set(
        GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_USERDATA,
        state.cast_const().cast(),
    )?;
    set(
        GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_WRITE_PTY,
        callback!(wanted.write_pty, GhosttyTerminalWritePtyFn, on_write_pty),
    )?;
    set(
        GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_SIZE,
        callback!(wanted.write_pty, GhosttyTerminalSizeFn, on_size),
    )?;
    set(
        GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_TITLE_CHANGED,
        callback!(wanted.title, GhosttyTerminalTitleChangedFn, on_title_changed),
    )?;
    set(
        GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_PWD_CHANGED,
        callback!(wanted.cwd, GhosttyTerminalPwdChangedFn, on_pwd_changed),
    )?;
    set(
        GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_SEMANTIC_PROMPT,
        callback!(
            wanted.semantic_prompt,
            GhosttyTerminalSemanticPromptFn,
            on_semantic_prompt
        ),
    )?;
    set(
        GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_PROGRAM_STATUS,
        callback!(wanted.program_status, GhosttyTerminalProgramStatusFn, on_program_status),
    )?;
    set(
        GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_DESKTOP_NOTIFICATION,
        callback!(
            wanted.notification,
            GhosttyTerminalDesktopNotificationFn,
            on_desktop_notification
        ),
    )?;
    set(
        GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_RESET,
        callback!(wanted.reset, GhosttyTerminalResetFn, on_reset),
    )?;
    let unknown_max: usize = if wanted.unknown_osc {
        UNKNOWN_OSC_MAX_PAYLOAD + UNKNOWN_OSC_CODE_BYTES
    } else {
        0
    };
    set(
        GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_UNKNOWN_MAX_BYTES,
        (&raw const unknown_max).cast(),
    )?;
    set(
        GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_UNKNOWN_SEQUENCE,
        callback!(
            wanted.unknown_osc,
            GhosttyTerminalUnknownSequenceFn,
            on_unknown_sequence
        ),
    )?;
    set(
        GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_CLIPBOARD_WRITE,
        callback!(wanted.clipboard, GhosttyTerminalClipboardWriteFn, on_clipboard_write),
    )?;
    set(GhosttyTerminalOption_GHOSTTY_TERMINAL_OPT_CLIPBOARD_READ, ptr::null())
}

/// Runs `f` on the hooks unless an earlier hook of this call panicked; parks a new panic.
///
/// # Safety
/// `userdata` is the `HookState` registered by [`register`], and no other reference to it is live (true inside a
/// libghostty callback, see the module docs).
unsafe fn with_hooks(userdata: *mut c_void, f: impl FnOnce(&mut Hooks)) {
    // SAFETY: the caller's contract.
    let state = unsafe { &mut *userdata.cast::<HookState>() };
    if state.panic.is_some() {
        return;
    }
    let hooks = &mut state.hooks;
    if let Err(payload) = catch_unwind(AssertUnwindSafe(|| f(hooks))) {
        state.panic = Some(payload);
    }
}

/// The bytes of a libghostty string.
///
/// # Safety
/// `s` comes from libghostty and is still valid: `ptr` points to `len` readable bytes, or `len` is 0.
unsafe fn bytes(s: &GhosttyString) -> &[u8] {
    if s.ptr.is_null() || s.len == 0 {
        &[]
    } else {
        // SAFETY: the caller's contract; the slice borrows `s`, which lives no longer than the callback.
        unsafe { std::slice::from_raw_parts(s.ptr, s.len) }
    }
}

/// # Safety
/// As [`bytes`].
unsafe fn text(s: &GhosttyString) -> Cow<'_, str> {
    // SAFETY: the caller's contract.
    String::from_utf8_lossy(unsafe { bytes(s) })
}

/// Reads a string-valued terminal datum (title or pwd) from inside its change callback.
///
/// # Safety
/// `terminal` is the live handle libghostty passed to the running callback.
unsafe fn terminal_string(terminal: GhosttyTerminal, data: GhosttyTerminalData) -> Option<Vec<u8>> {
    let mut s = GhosttyString {
        ptr: ptr::null(),
        len: 0,
    };
    // SAFETY: `terminal` is live; TITLE and PWD write a GhosttyString, and terminal.h tells callbacks to read them
    // with ghostty_terminal_get.
    let rc = unsafe { ghostty_terminal_get(terminal, data, (&raw mut s).cast()) };
    // SAFETY: on success `s` borrows terminal-owned bytes valid until the next mutation, which cannot happen before
    // this copy.
    (rc == GhosttyResult_GHOSTTY_SUCCESS).then(|| unsafe { bytes(&s) }.to_vec())
}

unsafe extern "C" fn on_write_pty(_terminal: GhosttyTerminal, userdata: *mut c_void, data: *const u8, len: usize) {
    let run = |hooks: &mut Hooks| {
        let Some(f) = hooks.write_pty.as_mut() else { return };
        let reply = GhosttyString { ptr: data, len };
        // SAFETY: libghostty passes `len` readable bytes at `data`, valid for this call.
        f(unsafe { bytes(&reply) });
    };
    // SAFETY: `userdata` is the registered HookState and libghostty calls this only during a `&mut Terminal` call.
    unsafe { with_hooks(userdata, run) }
}

/// The size a program asks for (`CSI 14 t` and its like, mode 2048), as the last resize set it; no answer before the size
/// of a cell is known.
unsafe extern "C" fn on_size(
    terminal: GhosttyTerminal,
    _userdata: *mut c_void,
    out: *mut GhosttySizeReportSize,
) -> bool {
    fn get<T: Default>(terminal: GhosttyTerminal, data: GhosttyTerminalData) -> T {
        let mut value = T::default();
        // SAFETY: `terminal` is the live handle of the running callback; COLS and ROWS write a uint16_t, WIDTH_PX and
        // HEIGHT_PX a uint32_t, which is what the calls below ask for.
        unsafe { ghostty_terminal_get(terminal, data, (&raw mut value).cast()) };
        value
    }
    let columns: u16 = get(terminal, GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_COLS);
    let rows: u16 = get(terminal, GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_ROWS);
    let width: u32 = get(terminal, GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_WIDTH_PX);
    let height: u32 = get(terminal, GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_HEIGHT_PX);
    let size = GhosttySizeReportSize {
        rows,
        columns,
        cell_width: width / u32::from(columns).max(1),
        cell_height: height / u32::from(rows).max(1),
    };
    let known = size.cell_width > 0 && size.cell_height > 0;
    if known {
        // SAFETY: libghostty passes a valid pointer to write the size to.
        unsafe { out.write(size) };
    }
    known
}

unsafe extern "C" fn on_title_changed(terminal: GhosttyTerminal, userdata: *mut c_void) {
    let run = |hooks: &mut Hooks| {
        let Some(f) = hooks.title.as_mut() else { return };
        // SAFETY: `terminal` is the handle of the running callback.
        if let Some(title) = unsafe { terminal_string(terminal, GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_TITLE) } {
            f(&String::from_utf8_lossy(&title));
        }
    };
    // SAFETY: as in `on_write_pty`.
    unsafe { with_hooks(userdata, run) }
}

unsafe extern "C" fn on_pwd_changed(terminal: GhosttyTerminal, userdata: *mut c_void) {
    let run = |hooks: &mut Hooks| {
        let Some(f) = hooks.cwd.as_mut() else { return };
        // SAFETY: `terminal` is the handle of the running callback.
        let raw = unsafe { terminal_string(terminal, GhosttyTerminalData_GHOSTTY_TERMINAL_DATA_PWD) };
        if let Some(cwd) = raw.as_deref().and_then(decode_cwd) {
            f(cwd);
        }
    };
    // SAFETY: as in `on_write_pty`.
    unsafe { with_hooks(userdata, run) }
}

unsafe extern "C" fn on_semantic_prompt(
    _terminal: GhosttyTerminal,
    userdata: *mut c_void,
    event: *const GhosttyTerminalSemanticPrompt,
) {
    let run = |hooks: &mut Hooks| {
        let Some(f) = hooks.semantic_prompt.as_mut() else {
            return;
        };
        // SAFETY: libghostty passes a valid event for the duration of the call.
        let event = unsafe { &*event };
        let mark = match event.kind {
            GhosttySemanticPromptKind_GHOSTTY_SEMANTIC_PROMPT_PROMPT_START => SemanticPrompt::PromptStart(match event
                .prompt_kind
            {
                GhosttySemanticPromptPromptKind_GHOSTTY_SEMANTIC_PROMPT_PROMPT_RIGHT => PromptKind::Right,
                GhosttySemanticPromptPromptKind_GHOSTTY_SEMANTIC_PROMPT_PROMPT_CONTINUATION => PromptKind::Continuation,
                GhosttySemanticPromptPromptKind_GHOSTTY_SEMANTIC_PROMPT_PROMPT_SECONDARY => PromptKind::Secondary,
                _ => PromptKind::Primary,
            }),
            GhosttySemanticPromptKind_GHOSTTY_SEMANTIC_PROMPT_INPUT_START => SemanticPrompt::InputStart,
            GhosttySemanticPromptKind_GHOSTTY_SEMANTIC_PROMPT_OUTPUT_START => {
                // SAFETY: the event's strings are valid for the call.
                let command = unsafe { text(&event.command) };
                SemanticPrompt::OutputStart { command }
            }
            GhosttySemanticPromptKind_GHOSTTY_SEMANTIC_PROMPT_COMMAND_END => SemanticPrompt::CommandEnd {
                exit_code: event.has_exit_code.then_some(event.exit_code),
            },
            _ => return,
        };
        f(mark);
    };
    // SAFETY: as in `on_write_pty`.
    unsafe { with_hooks(userdata, run) }
}

unsafe extern "C" fn on_program_status(
    _terminal: GhosttyTerminal,
    userdata: *mut c_void,
    report: *const GhosttyTerminalProgramStatus,
) {
    let run = |hooks: &mut Hooks| {
        let Some(f) = hooks.program_status.as_mut() else { return };
        // SAFETY: libghostty passes a valid report for the duration of the call.
        let r = unsafe { &*report };
        let state = match r.state {
            GhosttyProgramStatusState_GHOSTTY_PROGRAM_STATUS_STATE_IDLE => StatusState::Idle,
            GhosttyProgramStatusState_GHOSTTY_PROGRAM_STATUS_STATE_WORKING => StatusState::Working,
            GhosttyProgramStatusState_GHOSTTY_PROGRAM_STATUS_STATE_DONE => StatusState::Done,
            GhosttyProgramStatusState_GHOSTTY_PROGRAM_STATUS_STATE_BLOCKED => StatusState::Blocked,
            GhosttyProgramStatusState_GHOSTTY_PROGRAM_STATUS_STATE_ERROR => StatusState::Error,
            GhosttyProgramStatusState_GHOSTTY_PROGRAM_STATUS_STATE_CLEAR => StatusState::Clear,
            _ => return,
        };
        let kind = match r.kind {
            GhosttyProgramStatusKind_GHOSTTY_PROGRAM_STATUS_KIND_PERMISSION => Some(StatusKind::Permission),
            GhosttyProgramStatusKind_GHOSTTY_PROGRAM_STATUS_KIND_QUESTION => Some(StatusKind::Question),
            GhosttyProgramStatusKind_GHOSTTY_PROGRAM_STATUS_KIND_AUTH => Some(StatusKind::Auth),
            _ => None,
        };
        // SAFETY: the report's strings are valid for the call.
        let (id, app, title, message) = unsafe { (text(&r.id), text(&r.app), text(&r.title), text(&r.message)) };
        f(ProgramStatus {
            state,
            kind,
            progress: u8::try_from(r.progress).ok(),
            id,
            app,
            title,
            message,
        });
    };
    // SAFETY: as in `on_write_pty`.
    unsafe { with_hooks(userdata, run) }
}

unsafe extern "C" fn on_desktop_notification(
    _terminal: GhosttyTerminal,
    userdata: *mut c_void,
    notification: *const GhosttyTerminalDesktopNotification,
) {
    let run = |hooks: &mut Hooks| {
        let Some(f) = hooks.notification.as_mut() else { return };
        // SAFETY: libghostty passes a valid request whose strings are valid for the call.
        let (title, body) = unsafe { (text(&(*notification).title), text(&(*notification).body)) };
        f(Notification { title, body });
    };
    // SAFETY: as in `on_write_pty`.
    unsafe { with_hooks(userdata, run) }
}

unsafe extern "C" fn on_clipboard_write(
    _terminal: GhosttyTerminal,
    userdata: *mut c_void,
    write: *const GhosttyClipboardWrite,
) {
    // SAFETY: libghostty passes a valid request whose contents are valid for the call.
    let request = unsafe { &*write };
    let mut result = GhosttyClipboardWriteResult_GHOSTTY_CLIPBOARD_WRITE_RESULT_DENIED;
    let run = |hooks: &mut Hooks| {
        let Some(f) = hooks.clipboard.as_mut() else { return };
        if request.location != GhosttyClipboardLocation_GHOSTTY_CLIPBOARD_LOCATION_STANDARD
            || request.contents.is_null()
        {
            return;
        }
        // SAFETY: `contents` holds `contents_len` representations.
        let contents = unsafe { std::slice::from_raw_parts(request.contents, request.contents_len) };
        // SAFETY: each string is valid for the call.
        let plain = contents
            .iter()
            .find(|content| unsafe { bytes(&content.mime) } == b"text/plain");
        // SAFETY: as above.
        let data = plain.map_or(&[][..], |content| unsafe { bytes(&content.data) });
        if data.is_empty() || data.len() > CLIPBOARD_MAX {
            return;
        }
        if let Ok(text) = std::str::from_utf8(data) {
            f(text);
            result = GhosttyClipboardWriteResult_GHOSTTY_CLIPBOARD_WRITE_RESULT_SUCCESS;
        }
    };
    // SAFETY: as in `on_write_pty`.
    unsafe { with_hooks(userdata, run) }
    if let Some(reply) = request.reply {
        let answer = GhosttyClipboardWriteReply {
            size: std::mem::size_of::<GhosttyClipboardWriteReply>(),
            result,
            remember: false,
        };
        // SAFETY: the request is answered once, during its callback, with a sized reply.
        unsafe { reply(write, &answer) };
    }
}

unsafe extern "C" fn on_unknown_sequence(
    _terminal: GhosttyTerminal,
    userdata: *mut c_void,
    sequence: *const GhosttyTerminalUnknownSequence,
) {
    let run = |hooks: &mut Hooks| {
        let Some(f) = hooks.unknown_osc.as_mut() else { return };
        // SAFETY: libghostty passes a valid sequence for the duration of the call.
        let sequence = unsafe { &*sequence };
        if sequence.tag != GhosttyTerminalUnknownSequenceTag_GHOSTTY_TERMINAL_UNKNOWN_SEQUENCE_OSC {
            return;
        }
        // SAFETY: the tag says `osc` is the active union field.
        let osc = unsafe { &sequence.value.osc };
        if osc.truncated {
            return;
        }
        // SAFETY: the content is valid for the call.
        let Some((code, payload)) = split_unknown_osc(unsafe { bytes(&osc.content) }) else {
            return;
        };
        let terminator = if osc.terminator == GhosttyOscTerminator_GHOSTTY_OSC_TERMINATOR_BEL {
            OscTerminator::Bel
        } else {
            OscTerminator::St
        };
        f(UnknownOsc {
            code,
            payload,
            terminator,
        });
    };
    // SAFETY: as in `on_write_pty`.
    unsafe { with_hooks(userdata, run) }
}

unsafe extern "C" fn on_reset(_terminal: GhosttyTerminal, userdata: *mut c_void) {
    let run = |hooks: &mut Hooks| {
        if let Some(f) = hooks.reset.as_mut() {
            f();
        }
    };
    // SAFETY: as in `on_write_pty`.
    unsafe { with_hooks(userdata, run) }
}

/// Splits `<code>[;<payload>]`; `None` for a non-numeric code or an over-long payload.
fn split_unknown_osc(content: &[u8]) -> Option<(u32, &[u8])> {
    let (code, payload) = match content.iter().position(|&b| b == b';') {
        Some(at) => (&content[..at], &content[at + 1..]),
        None => (content, &content[content.len()..]),
    };
    if code.is_empty() || !code.iter().all(u8::is_ascii_digit) || payload.len() > UNKNOWN_OSC_MAX_PAYLOAD {
        return None;
    }
    let code = std::str::from_utf8(code).ok()?.parse().ok()?;
    Some((code, payload))
}

// Derived from herdr-core crates/herdr-core/src/foreground.rs (`reported_directory`), Apache-2.0; modified: no
// hostname filter (the host is returned), bare OSC 9;9 / OSC 1337 paths, Windows drive and UNC paths.
/// Decodes libghostty's raw pwd report, which is the OSC 7 URI as sent or the bare OSC 9;9 / 1337 path.
fn decode_cwd(report: &[u8]) -> Option<ReportedCwd> {
    let report = std::str::from_utf8(report).ok()?;
    let cwd = if let Some(uri) = report.strip_prefix("file:") {
        uri_cwd(uri, true)?
    } else if let Some(uri) = report.strip_prefix("kitty-shell-cwd:") {
        uri_cwd(uri, false)?
    } else if is_bare_absolute(report) {
        ReportedCwd {
            host: None,
            path: report.to_owned(),
        }
    } else {
        return None;
    };
    (!cwd.path.chars().any(char::is_control)).then_some(cwd)
}

fn uri_cwd(uri: &str, escaped: bool) -> Option<ReportedCwd> {
    let (host, path) = match uri.strip_prefix("//") {
        Some(rest) => {
            let (host, path) = rest.split_at(rest.find('/')?);
            (Some(host).filter(|h| !h.is_empty()), path)
        }
        None => (None, uri),
    };
    if !path.starts_with('/') {
        return None;
    }
    let path = if escaped {
        percent_decode(path)?
    } else {
        path.to_owned()
    };
    if path.starts_with("//") {
        return None;
    }
    // `file:///C:/x` names a Windows drive path.
    let path = match path.strip_prefix('/') {
        Some(rest) if is_drive_path(rest) => rest.to_owned(),
        _ => path,
    };
    Some(ReportedCwd {
        host: host.map(str::to_owned),
        path,
    })
}

fn percent_decode(path: &str) -> Option<String> {
    let mut bytes = path.bytes();
    let mut out = Vec::with_capacity(path.len());
    while let Some(b) = bytes.next() {
        out.push(match b {
            b'%' => {
                let hi = char::from(bytes.next()?).to_digit(16)?;
                let lo = char::from(bytes.next()?).to_digit(16)?;
                u8::try_from((hi << 4) | lo).ok()?
            }
            b'?' | b'#' => return None,
            _ => b,
        });
    }
    String::from_utf8(out).ok()
}

/// `/x`, `C:\x`, `C:/x` or `\\server\share`.
fn is_bare_absolute(path: &str) -> bool {
    path.starts_with('/') || path.starts_with(r"\\") || is_drive_path(path)
}

fn is_drive_path(path: &str) -> bool {
    matches!(path.as_bytes(), [letter, b':', b'\\' | b'/', ..] if letter.is_ascii_alphabetic())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cwd(host: Option<&str>, path: &str) -> Option<ReportedCwd> {
        Some(ReportedCwd {
            host: host.map(str::to_owned),
            path: path.to_owned(),
        })
    }

    #[test]
    fn cwd_reports_decode_to_absolute_paths() {
        for (report, want) in [
            ("file:/tmp", cwd(None, "/tmp")),
            ("file:///", cwd(None, "/")),
            ("file://box/tmp/a%20b", cwd(Some("box"), "/tmp/a b")),
            ("file://LOCALHOST/tmp/a%20b%23c", cwd(Some("LOCALHOST"), "/tmp/a b#c")),
            ("file://box/tmp/zk-%C3%BC", cwd(Some("box"), "/tmp/zk-ü")),
            ("file://box/tmp/zk-%c3%bc", cwd(Some("box"), "/tmp/zk-ü")),
            ("file:///C:/Users/x", cwd(None, "C:/Users/x")),
            ("kitty-shell-cwd://box/tmp/a%20b#c", cwd(Some("box"), "/tmp/a%20b#c")),
            ("/srv", cwd(None, "/srv")),
            (r"C:\x", cwd(None, r"C:\x")),
            ("d:/x", cwd(None, "d:/x")),
            (r"\\server\share", cwd(None, r"\\server\share")),
        ] {
            assert_eq!(decode_cwd(report.as_bytes()), want, "{report}");
        }
    }

    #[test]
    fn malformed_cwd_reports_are_rejected() {
        for report in [
            "",
            "not a url",
            "relative/dir",
            "C:",
            "C:x",
            "https://host/tmp",
            "file://host",
            "file:relative/path",
            "file:///tmp?query",
            "file:///tmp#fragment",
            "file:///%2Felsewhere/tmp",
            "file:///tmp/%00",
            "file:///tmp/%A",
            "file:///tmp/%G0",
            "file:///tmp/%FF",
            "/tmp/\u{7}bell",
        ] {
            assert_eq!(decode_cwd(report.as_bytes()), None, "{report:?}");
        }
        assert_eq!(decode_cwd(b"/tmp/\xff"), None);
    }

    #[test]
    fn unknown_osc_splits_code_and_bounds_payload() {
        assert_eq!(split_unknown_osc(b"7577;abc"), Some((7577, &b"abc"[..])));
        assert_eq!(split_unknown_osc(b"7577;a;b"), Some((7577, &b"a;b"[..])));
        assert_eq!(split_unknown_osc(b"7577;"), Some((7577, &b""[..])));
        assert_eq!(split_unknown_osc(b"7577"), Some((7577, &b""[..])));
        assert_eq!(split_unknown_osc(b"x7577;abc"), None);
        assert_eq!(split_unknown_osc(b";abc"), None);
        assert_eq!(split_unknown_osc(b"99999999999;abc"), None);
        let max = [b"1;".as_slice(), &[b'p'; UNKNOWN_OSC_MAX_PAYLOAD]].concat();
        assert_eq!(
            split_unknown_osc(&max).map(|(c, p)| (c, p.len())),
            Some((1, UNKNOWN_OSC_MAX_PAYLOAD))
        );
        let over = [max.as_slice(), b"p"].concat();
        assert_eq!(split_unknown_osc(&over), None);
    }
}
