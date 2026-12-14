//! Safe wrapper over `ghostty-vt-sys`: terminal state, callbacks, paint, render state, input encoders and text.
//!
//! Boundary: the only crate that uses `ghostty-vt-sys` (D14). Used by the daemon (authoritative VT) and the app
//! (mirror). All `unsafe` FFI calls are confined here.

use ghostty_vt_sys as _;
