//! zookeepr's own notifications (DECISIONS "zookeepr's own notifications", AC-NOTIF-27 to 29): which of them stand, how long,
//! how large each is and where they are. The window is `ui/notices.rs`; what one says is [`crate::vm::attention::Card`].
//!
//! They stand one above the other in one window at the lower right of the screen's work area, the newest nearest the
//! corner. Each has [`LIFE_MS`]. No time passes while the pointer is on one, nor while the user is away; when he left just
//! as one came, it has its whole time again once he is back.

use crate::vm::attention::Toast;

/// `limits.notices`: a further one takes the place of the oldest.
pub const MOST: usize = 3;
/// `limits.notice_life_s`, in ms.
pub const LIFE_MS: u64 = 8_000;
/// `limits.notice_away_s`, in ms: without any input for so long nobody sits at the computer.
pub const AWAY_MS: u64 = 60_000;
/// While he is away and one waits for him, whether he is back is asked so often.
const LOOK_MS: u64 = 1_000;

/// `metrics.notice.*`.
pub const WIDTH: f32 = 432.0;
/// Between two, and from the edges of the work area.
pub const GAP: f32 = 8.0;
pub const MARGIN: f32 = 16.0;
pub const PADDING: f32 = 12.0;
pub const LINE: f32 = 20.0;
/// Between the title, the message and the place.
pub const LINE_GAP: f32 = 4.0;
/// The column of the sign, and what is between the parts of a line.
pub const SIGN: f32 = 16.0;
pub const PART_GAP: f32 = 8.0;
/// `limits.notice_message_lines`.
pub const MESSAGE_LINES: usize = 2;
const HAIRLINE: f32 = 1.0;

/// One that stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub toast: Toast,
    /// When it came (Unix ms).
    pub came_ms: u64,
    left_ms: u64,
}

/// Those that stand, the oldest first.
#[derive(Debug, Default)]
pub struct Stack {
    notices: Vec<Notice>,
    /// Those that wait for the answer whether anything may be shown now.
    asked: Vec<u64>,
    /// The pointer is on one of them.
    pointed: bool,
    away: bool,
    /// The system took their window, and none of them is seen.
    hidden: bool,
    /// Up to when the time that passed is counted (ms of the app's clock).
    counted_ms: u64,
}

impl Stack {
    pub fn notices(&self) -> &[Notice] {
        &self.notices
    }

    pub fn is_empty(&self) -> bool {
        self.notices.is_empty()
    }

    pub fn pointed(&self) -> bool {
        self.pointed
    }

    /// Toast `id` comes, if nothing says that now is no time for it.
    pub fn ask(&mut self, id: u64) {
        self.asked.push(id);
    }

    /// The answer for toast `id` is there: whether it still waits for it.
    pub fn answered(&mut self, id: u64) -> bool {
        let at = self.asked.iter().position(|asked| *asked == id);
        at.map(|at| self.asked.swap_remove(at)).is_some()
    }

    /// `toast` stands from `now_ms` on; `unix_ms` is the time of day.
    pub fn add(&mut self, toast: Toast, now_ms: u64, unix_ms: u64) {
        self.count(now_ms);
        if self.notices.len() == MOST {
            self.notices.remove(0);
        }
        self.notices.push(Notice {
            toast,
            came_ms: unix_ms,
            left_ms: LIFE_MS,
        });
    }

    /// The toasts `ids` go, wherever they are. True when one stood.
    pub fn take(&mut self, ids: &[u64]) -> bool {
        self.asked.retain(|id| !ids.contains(id));
        self.keep(|notice| !ids.contains(&notice.toast.id))
    }

    /// Every one goes.
    pub fn clear(&mut self) {
        self.asked.clear();
        self.keep(|_| false);
    }

    /// Those that stand go; the answer to those that were asked about is still to come.
    pub fn clear_standing(&mut self) {
        self.keep(|_| false);
    }

    fn keep(&mut self, stays: impl Fn(&Notice) -> bool) -> bool {
        let before = self.notices.len();
        self.notices.retain(stays);
        if self.notices.is_empty() {
            // Its window goes, and tells nothing more of the pointer.
            self.pointed = false;
        }
        self.notices.len() != before
    }

    /// The pointer is on one of them, or not. True when that is new.
    pub fn point(&mut self, on: bool, now_ms: u64) -> bool {
        self.count(now_ms);
        std::mem::replace(&mut self.pointed, on) != on
    }

    /// Their window is gone, or there again. No time passes without one.
    pub fn hide(&mut self, hidden: bool, now_ms: u64) {
        self.count(now_ms);
        self.hidden = hidden;
        // It tells nothing more of the pointer.
        self.pointed &= !hidden;
    }

    /// What is known of the user at `now_ms`. Those whose time is over go, unless he is away. True when one did.
    pub fn look(&mut self, away: bool, now_ms: u64) -> bool {
        self.count(now_ms);
        self.away = away;
        if away {
            let over = self.notices.iter_mut().filter(|notice| notice.left_ms == 0);
            over.for_each(|notice| notice.left_ms = LIFE_MS);
        }
        self.keep(|notice| notice.left_ms > 0)
    }

    /// In how many ms to look again; `None` while nothing passes: none stands, the pointer is on one, or none is seen.
    pub fn next_look(&self) -> Option<u64> {
        let soonest = self.notices.iter().map(|notice| notice.left_ms).min()?;
        if self.hidden {
            return None;
        }
        match (self.away, self.pointed) {
            (true, _) => Some(LOOK_MS),
            (false, true) => None,
            (false, false) => Some(soonest),
        }
    }

    /// The time until `now_ms` has passed for those that stand, by what was known until now.
    pub fn count(&mut self, now_ms: u64) {
        let passed = now_ms.saturating_sub(self.counted_ms);
        self.counted_ms = now_ms;
        if !self.away && !self.pointed && !self.hidden {
            for notice in &mut self.notices {
                notice.left_ms = notice.left_ms.saturating_sub(passed);
            }
        }
    }
}

/// The room of a message in a notification `width` px wide.
pub fn message_width(width: f32) -> f32 {
    width - 2.0 * (PADDING + HAIRLINE) - SIGN - PART_GAP
}

/// How high one with a message of `lines` lines is, with the line of its `place`.
pub fn height(lines: usize, place: bool) -> f32 {
    let message = if lines > 0 { LINE_GAP + lines as f32 * LINE } else { 0.0 };
    let place = if place { LINE_GAP + LINE } else { 0.0 };
    2.0 * (PADDING + HAIRLINE) + LINE + message + place
}

/// The size of the window that holds notifications of `heights` in a work area `width` px wide.
pub fn window_size(heights: &[f32], width: f32) -> (f32, f32) {
    let gaps = heights.len().saturating_sub(1) as f32 * GAP;
    (WIDTH.min(width - 2.0 * MARGIN), heights.iter().sum::<f32>() + gaps)
}

/// The window's top left corner in the work area `[left, top, right, bottom]`.
pub fn origin([_, _, right, bottom]: [f32; 4], (width, height): (f32, f32)) -> (f32, f32) {
    (right - MARGIN - width, bottom - MARGIN - height)
}

#[cfg(test)]
#[path = "notices_tests.rs"]
pub(crate) mod tests;
