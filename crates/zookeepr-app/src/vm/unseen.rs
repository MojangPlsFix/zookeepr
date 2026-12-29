//! Which tabs printed something since the user looked at them (AC-TABS-42). The cores tell of output at most once a second for
//! each terminal; the first word after a look marks the tab, the rest change nothing.
//!
//! What comes right after a look is no news: a program redraws when it loses the focus, and what it was printing was seen.
//! Neither is what a program draws while it starts.

use std::collections::{BTreeMap, BTreeSet};

/// For how long after the user left a tab its output is still what he saw: longer than the second a core may take to tell of it.
pub const LEFT_MS: u64 = 1_500;
/// For how long after its program started (or the first word of it) a terminal only draws its first screen: a shell's files
/// may take their time.
pub const START_MS: u64 = 10_000;

/// Terminal ids: each belongs to one environment only.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Unseen {
    marked: BTreeSet<String>,
    /// Until when output of a terminal is no news.
    quiet: BTreeMap<String, u64>,
    shown: Option<String>,
}

impl Unseen {
    /// The tab the user sees at `now`, if any.
    pub fn show(&mut self, tab: Option<&str>, now: u64) {
        if self.shown.as_deref() != tab {
            if let Some(left) = self.shown.take() {
                let until = self.quiet.entry(left).or_default();
                *until = (*until).max(now + LEFT_MS);
            }
            self.shown = tab.map(str::to_owned);
        }
        if let Some(tab) = tab {
            self.marked.remove(tab);
        }
    }

    /// The program of `tab` started at `now`.
    pub fn started(&mut self, tab: &str, now: u64) {
        self.marked.remove(tab);
        self.quiet.insert(tab.to_owned(), now + START_MS);
    }

    /// `tab` printed something at `now`; `hidden`: there is no window. True when it is marked for it now.
    pub fn output(&mut self, tab: &str, hidden: bool, now: u64) -> bool {
        if self.marked.contains(tab) || (!hidden && self.shown.as_deref() == Some(tab)) {
            return false;
        }
        match self.quiet.get(tab) {
            None => {
                self.quiet.insert(tab.to_owned(), now + START_MS);
                false
            }
            Some(until) if now < *until => false,
            Some(_) => self.marked.insert(tab.to_owned()),
        }
    }

    pub fn is_marked(&self, tab: &str) -> bool {
        self.marked.contains(tab)
    }

    /// Only the tabs `listed` says are there are kept.
    pub fn retain(&mut self, listed: impl Fn(&str) -> bool) {
        self.marked.retain(|tab| listed(tab));
        self.quiet.retain(|tab, _| listed(tab));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_marks_a_tab_once_until_it_is_looked_at() {
        // AC-TABS-42
        let mut unseen = Unseen::default();
        unseen.show(Some("a"), 0);
        unseen.show(Some("b"), 5_000);
        assert!(!unseen.output("a", false, 6_499), "what he saw it print");
        assert!(unseen.output("a", false, 6_500));
        assert!(!unseen.output("a", false, 7_000), "marked already");
        assert!(unseen.is_marked("a"));
        assert!(!unseen.output("b", false, 7_000), "he looks at it");
        unseen.show(Some("a"), 8_000);
        assert!(!unseen.is_marked("a"));
        assert!(!unseen.output("a", false, 8_100));
        // With no window nobody looks, and the window that comes back shows it.
        assert!(unseen.output("a", true, 8_200));
        unseen.show(Some("a"), 21_000);
        assert!(!unseen.is_marked("a"));
    }

    #[test]
    fn a_program_that_starts_is_no_news() {
        let mut unseen = Unseen::default();
        assert!(!unseen.output("new", false, 100));
        assert!(!unseen.output("new", false, 10_099));
        assert!(unseen.output("new", false, 10_100));
        unseen.started("new", 11_000);
        assert!(!unseen.is_marked("new"));
        assert!(!unseen.output("new", false, 20_999));
        assert!(unseen.output("new", false, 21_000));
        // To look at it meanwhile does not make its start news.
        unseen.started("new", 30_000);
        unseen.show(Some("new"), 31_000);
        unseen.show(None, 32_000);
        assert!(!unseen.output("new", false, 39_999));
        assert!(unseen.output("new", false, 40_000));
        unseen.retain(|tab| tab != "new");
        assert!(!unseen.is_marked("new"));
    }
}
