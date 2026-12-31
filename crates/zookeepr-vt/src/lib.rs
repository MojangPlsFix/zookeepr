//! Safe wrapper over `ghostty-vt-sys`: terminal state, callbacks, paint, render state, input encoders and text.
//!
//! Boundary: the only crate that uses `ghostty-vt-sys` (D14). Used by the daemon (authoritative VT) and the app
//! (mirror). All `unsafe` FFI calls are confined here.

mod anchor;
mod callbacks;
mod clear;
pub mod find;
mod graphics;
pub mod input;
pub mod link;
mod paint;
mod placeholder;
mod prompt;
pub mod render;
mod terminal;
pub mod text;
mod wraps;

pub use anchor::Place;
pub use callbacks::{
    CLIPBOARD_MAX, Hooks, Notification, OscTerminator, ProgramStatus, PromptKind, ReportedCwd, SemanticPrompt,
    StatusKind, StatusState, UNKNOWN_OSC_MAX_PAYLOAD, UnknownOsc,
};
pub use clear::{Clearing, Keep};
pub use graphics::{Output, Placed, Unfinished};
pub use paint::Paint;
pub use terminal::{
    CONTINUATION_MAX_BYTES, Cell, CellWidth, Color, Colors, Error, MemoryUsage, Mode, Rgb, SCROLLBACK_MAX_BYTES,
    SCROLLBACK_MAX_LINES, Terminal,
};
