//! Moving a tab along the strip: by the pointer (AC-TABS-14) and by `tab.move_left`/`tab.move_right` (AC-TABS-24). A pinned tab
//! stays among the pinned ones and the others behind them, the tab of a file too.

use super::*;

/// A tab being dragged: where it started, where the pointer holds it and the slot it would drop into.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Drag {
    pub(super) from: usize,
    /// Pointer x minus the tab's left edge when the drag began.
    grab: f32,
    pub(super) to: usize,
    /// The pointer is over the tab in its own slot.
    on_itself: bool,
}

/// What a tab that moved changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moved {
    /// The order of the terminals, which was sent.
    Order,
    /// Only where the tab of a file stands among them, which the core does not know.
    Page,
}

/// What a drag came to.
#[derive(Clone, Debug, PartialEq)]
pub enum DragEnd {
    /// The tab went to another slot.
    Moved(Moved),
    /// The pointer never left the tab `id`, or came back to it.
    OnItself(String),
    /// Beside the tab, which stays in its slot.
    Back,
}

impl TabStrip {
    /// Starts dragging tab `id`, held `grab` px right of its left edge.
    pub fn begin_drag(&mut self, id: &str, grab: f32) {
        if let Some(from) = self.index(id) {
            self.drag = Some(Drag {
                from,
                grab,
                to: from,
                on_itself: true,
            });
        }
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// The places tab `at` may take.
    fn places(&self, at: usize) -> std::ops::Range<usize> {
        let pinned = self.tabs.iter().filter(|tab| tab.pinned).count();
        if self.tabs[at].id.starts_with(PENDING_PREFIX) {
            // None: the core has no terminal to move yet.
            0..0
        } else if self.tabs[at].pinned {
            0..pinned
        } else {
            pinned..self.tabs.len()
        }
    }

    /// Moves the drop slot to follow the pointer at content x `pointer`: the slot whose left edge is closest
    /// to the dragged tab's left edge among the other tabs. True when the slot changed.
    pub fn drag_to(&mut self, pointer: f32) -> bool {
        let Some(drag) = &self.drag else {
            return false;
        };
        let (from, left) = (drag.from, pointer - drag.grab);
        let places = self.places(from);
        let mut edge = 0.0;
        let mut best = (from, f32::INFINITY);
        let others = (0..self.tabs.len()).filter(|i| *i != from).map(|i| self.width(i));
        for (slot, width) in others.chain([0.0]).enumerate() {
            let distance = (edge - left).abs();
            if places.contains(&slot) && distance < best.1 {
                best = (slot, distance);
            }
            edge += width;
        }
        let start: f32 = (0..from).map(|i| self.width(i)).sum();
        let on_itself = best.0 == from && (start..start + self.width(from)).contains(&pointer);
        if let Some(drag) = &mut self.drag {
            drag.on_itself = on_itself;
        }
        match &mut self.drag {
            Some(drag) if drag.to != best.0 => {
                drag.to = best.0;
                true
            }
            _ => false,
        }
    }

    /// Ends a drag: a tab dropped in a new slot moves there and its order is sent (AC-TABS-14).
    pub fn end_drag(&mut self, requests: &mut dyn TabRequests) -> DragEnd {
        match self.drag.take() {
            Some(Drag { from, to, .. }) if from != to => DragEnd::Moved(self.move_tab(from, to, requests)),
            Some(Drag {
                from, on_itself: true, ..
            }) => self
                .tabs
                .get(from)
                .map_or(DragEnd::Back, |tab| DragEnd::OnItself(tab.id.clone())),
            _ => DragEnd::Back,
        }
    }

    fn move_tab(&mut self, from: usize, to: usize, requests: &mut dyn TabRequests) -> Moved {
        // Those the core lists.
        let listed = |tab: &&Tab| tab.page.is_none() && !tab.id.starts_with(PENDING_PREFIX);
        let terminals = |tabs: &[Tab]| tabs.iter().filter(listed).count();
        let before = terminals(&self.tabs[..from]);
        let tab = self.tabs.remove(from);
        let order = terminals(&self.tabs[..to]);
        let moved = if tab.page.is_none() && order != before {
            requests.update_order(&tab.id, order);
            Moved::Order
        } else {
            Moved::Page
        };
        self.tabs.insert(to, tab);
        if self.widths.len() == self.tabs.len() {
            let width = self.widths.remove(from);
            self.widths.insert(to, width);
        }
        self.settle_page();
        moved
    }

    /// `tab.move_left` / `tab.move_right`: moves the active tab one place; nothing at either end (AC-TABS-24).
    pub fn move_active(&mut self, direction: Move, requests: &mut dyn TabRequests) -> Option<Moved> {
        let from = self.tabs.iter().position(|tab| tab.active)?;
        let to = match direction {
            Move::Left => from.checked_sub(1)?,
            Move::Right => from + 1,
        };
        let there = self.places(from).contains(&to);
        there.then(|| self.move_tab(from, to, requests))
    }
}
