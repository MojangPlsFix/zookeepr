//! Putting a text on a clipboard that other programs share. On Windows one program at a time has it open: a clipboard history
//! or a remote desktop takes it for a moment after every change, and what is written meanwhile is lost without a word.

/// Said in place of `Copied`.
pub const NOT_COPIED: &str = "Not copied: another program is using the clipboard. Try again.";

/// How often it is tried, with a wait between.
const TRIES: usize = 15;

/// Writes `text` until it is what `read` finds there; false if it never was.
pub fn put(
    text: &str,
    mut write: impl FnMut(),
    mut read: impl FnMut() -> Option<String>,
    mut wait: impl FnMut(),
) -> bool {
    // As Windows keeps it.
    let kept = |text: &str| text.replace("\r\n", "\n").replace('\0', " ");
    let want = kept(text);
    write();
    for tried in 1..=TRIES {
        match read() {
            Some(found) if kept(&found) == want => return true,
            // It may be there, only not to be read yet: writing it again would call every listener again.
            None if tried % 3 != 0 => {}
            _ => write(),
        }
        wait();
    }
    false
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;

    /// A clipboard that holds `old` and is taken for the first `taken` waits; what was asked of it is counted.
    fn try_put(text: &str, taken: usize) -> (bool, String, usize) {
        let (held, waited, writes) = (RefCell::new("old".to_owned()), Cell::new(0), Cell::new(0));
        let free = || waited.get() >= taken;
        let done = put(
            text,
            || {
                writes.set(writes.get() + 1);
                if free() {
                    *held.borrow_mut() = text.replace('\0', " ");
                }
            },
            || free().then(|| held.borrow().clone()),
            || waited.set(waited.get() + 1),
        );
        (done, held.into_inner(), writes.get())
    }

    #[test]
    fn a_text_is_copied_once_the_clipboard_is_free_or_not_at_all() {
        assert_eq!(try_put("a\r\nb\0", 0), (true, "a\r\nb ".to_owned(), 1));
        let (done, held, _) = try_put("new", 5);
        assert!(done && held == "new");
        let (done, held, writes) = try_put("new", usize::MAX);
        assert!(!done && held == "old" && writes <= 6, "{writes}");
    }

    #[test]
    fn a_text_that_cannot_be_read_yet_is_not_written_again() {
        let (waited, writes) = (Cell::new(0), Cell::new(0));
        let done = put(
            "new",
            || writes.set(writes.get() + 1),
            || (waited.get() == 2).then(|| "new".to_owned()),
            || waited.set(waited.get() + 1),
        );
        assert!(done);
        assert_eq!(writes.get(), 1);
    }
}
