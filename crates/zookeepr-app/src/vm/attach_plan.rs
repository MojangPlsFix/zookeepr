//! Attach planning for one environment (M1.U12; D8, PLAN §Attach, AC-PROTO-25): the visible tab is attached and
//! owns the terminal's size; the two most recently visible tabs stay attached behind it (an LRU of
//! [`LRU_ATTACHED`]) so switching back costs no repaint; every other tab is detached (`CLOSE`, empty payload) and
//! its mirror freed.
//!
//! Only the visible attachment resizes ([`AttachPlan::may_resize`]): hidden ones keep their last geometry. After a
//! reconnect every stream is gone; only the visible tab is attached again (a full resync: its paint replaces the
//! frozen mirror). Pure: the connection layer performs the [`Step`]s.

use std::time::Duration;

/// `limits.lru_attached_tabs` (D8): hidden tabs kept attached.
pub const LRU_ATTACHED: usize = 2;

/// A hidden tab's view frees its render state once hidden longer than this (M5.T1; research/terminal-core.md
/// §Session data flow). It stays attached and keeps parsing; its first frame when shown again rebuilds every row
/// from the mirror.
pub const HIDDEN_RENDER_FREE: Duration = Duration::from_secs(10);

/// What to send for one selection change.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Step {
    /// `terminal.attach` this terminal (as the size owner).
    pub attach: Option<String>,
    /// `CLOSE` these streams and drop their mirrors, oldest first.
    pub detach: Vec<String>,
}

/// The attached set: the visible tab, then the hidden ones, most recently visible first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AttachPlan {
    visible: Option<String>,
    hidden: Vec<String>,
}

impl AttachPlan {
    /// The visible tab.
    pub fn visible(&self) -> Option<&str> {
        self.visible.as_deref()
    }

    /// Every attached tab: the visible one first, then the LRU.
    pub fn attached(&self) -> impl Iterator<Item = &str> {
        self.visible.iter().chain(&self.hidden).map(String::as_str)
    }

    pub fn is_attached(&self, id: &str) -> bool {
        self.attached().any(|a| a == id)
    }

    /// Only the visible attachment sends `RESIZE`.
    pub fn may_resize(&self, id: &str) -> bool {
        self.visible.as_deref() == Some(id)
    }

    /// Tab `id` becomes visible: attached when it is not already, the previous visible tab joins the LRU, and the
    /// LRU's overflow is detached but for those that `stay`.
    pub fn show(&mut self, id: &str, stay: impl Fn(&str) -> bool) -> Step {
        if self.visible.as_deref() == Some(id) {
            return Step::default();
        }
        let attach = match self.hidden.iter().position(|h| h == id) {
            Some(i) => {
                self.hidden.remove(i);
                None
            }
            None => Some(id.to_owned()),
        };
        if let Some(previous) = self.visible.replace(id.to_owned()) {
            self.hidden.insert(0, previous);
        }
        Step {
            attach,
            detach: self.trim(stay),
        }
    }

    /// No tab is visible (a project without tabs): the visible tab joins the LRU, whose overflow goes as in
    /// [`Self::show`].
    pub fn hide(&mut self, stay: impl Fn(&str) -> bool) -> Step {
        if let Some(previous) = self.visible.take() {
            self.hidden.insert(0, previous);
        }
        Step {
            attach: None,
            detach: self.trim(stay),
        }
    }

    /// Tab `id` is attached behind the visible one, for the keys that wait to go into it; whether it has to be. No other one
    /// goes for it until a tab is shown, and it does not go before it has them.
    pub fn behind(&mut self, id: &str) -> bool {
        let new = !self.is_attached(id);
        if new {
            self.hidden.insert(0, id.to_owned());
        }
        new
    }

    /// The environment does not show any more: every tab is let go but those that `stay`, none of them visible. Returns
    /// those that go.
    pub fn leave(&mut self, stay: impl Fn(&str) -> bool) -> Vec<String> {
        let all = self.visible.take().into_iter().chain(self.lost());
        let (kept, gone) = all.partition(|id| stay(id));
        self.hidden = kept;
        gone
    }

    /// The terminal is gone (closed, removed, or its stream ended): forgotten without a `CLOSE`. Returns whether
    /// it was attached.
    pub fn forget(&mut self, id: &str) -> bool {
        if self.visible.as_deref() == Some(id) {
            self.visible = None;
            return true;
        }
        let before = self.hidden.len();
        self.hidden.retain(|h| h != id);
        self.hidden.len() != before
    }

    /// The connection was lost: every stream is gone. Returns the hidden tabs whose mirrors are freed; the visible
    /// tab keeps its (frozen) mirror until [`AttachPlan::resync`].
    pub fn lost(&mut self) -> Vec<String> {
        std::mem::take(&mut self.hidden)
    }

    /// A new connection: attach the visible tab again; its paint replaces the frozen mirror.
    pub fn resync(&mut self) -> Step {
        Step {
            attach: self.visible.clone(),
            detach: self.lost(),
        }
    }

    fn trim(&mut self, stay: impl Fn(&str) -> bool) -> Vec<String> {
        let over = self.hidden.split_off(self.hidden.len().min(LRU_ATTACHED));
        let (kept, mut detach): (Vec<String>, Vec<String>) = over.into_iter().partition(|id| stay(id));
        self.hidden.extend(kept);
        detach.reverse();
        detach
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(attach: Option<&str>, detach: &[&str]) -> Step {
        Step {
            attach: attach.map(str::to_owned),
            detach: detach.iter().map(|s| s.to_string()).collect(),
        }
    }

    fn set(plan: &AttachPlan) -> Vec<&str> {
        plan.attached().collect()
    }

    /// AC-PROTO-25: a tab that keys wait for is attached though another one shows, or another environment.
    #[test]
    fn a_tab_that_keys_wait_for_is_attached_behind() {
        let mut plan = AttachPlan::default();
        for id in ["A", "B", "C"] {
            plan.show(id, |_| false);
        }
        assert!(plan.behind("D") && !plan.behind("D") && !plan.behind("C"));
        assert_eq!((plan.visible(), set(&plan)), (Some("C"), vec!["C", "D", "B", "A"]));
        assert_eq!(plan.leave(|id| id == "D"), ["C", "B", "A"]);
        assert_eq!((plan.visible(), set(&plan)), (None, vec!["D"]));
        assert_eq!(plan.show("D", |_| false), step(None, &[]), "it is attached");
        assert_eq!(plan.leave(|_| false), ["D"]);
    }

    /// AC-TABS-48: however many begin at once, none goes before it has the keys that wait for it.
    #[test]
    fn no_tab_goes_that_keys_wait_for() {
        let mut plan = AttachPlan::default();
        let waits = |id: &str| id != "C";
        for id in ["A", "B", "C", "D", "E"] {
            assert_eq!(plan.show(id, waits), step(Some(id), &[]));
        }
        assert_eq!(plan.show("F", waits), step(Some("F"), &["C"]));
        assert_eq!(set(&plan), ["F", "E", "D", "B", "A"]);
        assert_eq!(plan.hide(waits), step(None, &[]));
        assert_eq!(plan.show("F", |id| id == "A"), step(None, &["B"]));
        assert_eq!(plan.show("F", |_| false), Step::default(), "already visible");
        assert_eq!(plan.hide(|_| false), step(None, &["A", "D"]));
    }

    /// AC-PROTO-25: A→B→C→D leaves {D (owner), C, B}; A is detached. Re-selecting B makes it the owner without
    /// an attach.
    #[test]
    fn visible_plus_lru_two() {
        let mut plan = AttachPlan::default();
        assert_eq!(plan.show("A", |_| false), step(Some("A"), &[]));
        assert_eq!(plan.show("B", |_| false), step(Some("B"), &[]));
        assert_eq!(plan.show("C", |_| false), step(Some("C"), &[]));
        assert_eq!(plan.show("D", |_| false), step(Some("D"), &["A"]));
        assert_eq!(set(&plan), ["D", "C", "B"]);
        assert!(plan.may_resize("D"));
        assert!(!plan.may_resize("C") && !plan.may_resize("B") && !plan.may_resize("A"));
        assert!(!plan.is_attached("A"));
        assert!(plan.is_attached("D") && plan.is_attached("C") && plan.is_attached("B"));

        assert_eq!(plan.show("B", |_| false), step(None, &[]));
        assert_eq!(set(&plan), ["B", "D", "C"]);
        assert_eq!(plan.visible(), Some("B"));
        assert!(plan.may_resize("B") && !plan.may_resize("D"));
        assert_eq!(plan.show("B", |_| false), Step::default(), "already visible");
    }

    #[test]
    fn hide_keeps_the_tab_in_the_lru() {
        let mut plan = AttachPlan::default();
        plan.show("A", |_| false);
        plan.show("B", |_| false);
        plan.show("C", |_| false);
        assert_eq!(plan.hide(|_| false), step(None, &["A"]));
        assert_eq!(plan.visible(), None);
        assert_eq!(set(&plan), ["C", "B"]);
        assert_eq!(plan.hide(|_| false), Step::default());
        assert_eq!(plan.show("B", |_| false), step(None, &[]));
    }

    #[test]
    fn overflow_detaches_oldest_first() {
        let mut plan = AttachPlan::default();
        plan.show("A", |_| false);
        plan.show("B", |_| false);
        plan.show("C", |_| false);
        plan.forget("C");
        plan.show("D", |_| false);
        assert_eq!(set(&plan), ["D", "B", "A"]);
        plan.hidden.push("X".into());
        assert_eq!(plan.show("E", |_| false), step(Some("E"), &["X", "A"]));
    }

    #[test]
    fn forget_drops_without_close() {
        let mut plan = AttachPlan::default();
        plan.show("A", |_| false);
        plan.show("B", |_| false);
        assert!(plan.forget("A"));
        assert!(!plan.forget("A"));
        assert!(plan.forget("B"));
        assert_eq!(plan.visible(), None);
        assert_eq!(set(&plan), Vec::<&str>::new());
        assert!(!plan.forget("Z"));
    }

    /// Full resync on reattach (M1.U15): hidden mirrors are freed, the visible tab is attached again.
    #[test]
    fn reconnect_reattaches_only_the_visible_tab() {
        let mut plan = AttachPlan::default();
        plan.show("A", |_| false);
        plan.show("B", |_| false);
        plan.show("C", |_| false);
        assert_eq!(plan.resync(), step(Some("C"), &["B", "A"]));
        assert_eq!(set(&plan), ["C"]);
        assert_eq!(plan.show("A", |_| false), step(Some("A"), &[]));
        assert_eq!(plan.lost(), vec!["C".to_owned()]);
        assert_eq!(AttachPlan::default().resync(), Step::default());
    }
}
