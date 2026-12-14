//! Safe wrapper over `ghostty-vt-sys`: terminal state, callbacks, paint, render state, input encoders and text.
//!
//! Boundary: the only crate that uses `ghostty-vt-sys` (D14). Used by the daemon (authoritative VT) and the app
//! (mirror). All `unsafe` FFI calls are confined here.
//!
//! The modules follow `ghostty-vt-sys`, which exposes bindings on Linux only until M0.B5b adds Windows.

#[cfg(any(target_os = "linux", target_os = "windows"))]
mod callbacks;
pub mod input;
#[cfg(any(target_os = "linux", target_os = "windows"))]
mod paint;
pub mod render;
#[cfg(any(target_os = "linux", target_os = "windows"))]
mod terminal;
pub mod text;

#[cfg(any(target_os = "linux", target_os = "windows"))]
pub use callbacks::{
    Hooks, Notification, OscTerminator, ProgramStatus, PromptKind, ReportedCwd, SemanticPrompt, StatusKind,
    StatusState, UNKNOWN_OSC_MAX_PAYLOAD, UnknownOsc,
};
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub use paint::Paint;
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub use terminal::{
    CONTINUATION_MAX_BYTES, Cell, CellWidth, Color, Colors, Error, MemoryUsage, Mode, Rgb, SCROLLBACK_MAX_BYTES,
    SCROLLBACK_MAX_LINES, Terminal,
};
