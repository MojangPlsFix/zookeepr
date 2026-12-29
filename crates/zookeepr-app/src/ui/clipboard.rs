//! The one way to the clipboard.

use std::time::Duration;

use gpui::{App, ClipboardItem};

use crate::vm::clipboard;

/// Between two tries; all of them take less than a sixth of a second.
const WAIT: Duration = Duration::from_millis(10);

/// Copies `text`; false if another program kept the clipboard, which is then to be said ([`clipboard::NOT_COPIED`]).
#[must_use]
pub fn copy(text: String, cx: &App) -> bool {
    let item = ClipboardItem::new_string(text.clone());
    if !cfg!(windows) {
        cx.write_to_clipboard(item);
        return true;
    }
    clipboard::put(
        &text,
        || cx.write_to_clipboard(item.clone()),
        || cx.read_from_clipboard().and_then(|item| item.text()),
        || std::thread::sleep(WAIT),
    )
}
