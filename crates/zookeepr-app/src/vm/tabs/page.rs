//! The tab of a file or the changes: one of the strip like the others, beside the terminal's it was opened from until the user
//! puts it elsewhere (AC-FILES-06). The core knows no such tab, so its place is kept by the terminals left and right of it.

use serde::{Deserialize, Serialize};

use super::*;

/// The page's id among the tabs; no terminal's (`t_…`) nor a pending one's.
pub const PAGE: &str = "page";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StripPage {
    pub title: String,
    /// What its tooltip says: a file's path in the worktree.
    pub whole: String,
    pub icon: Icon,
    /// It is the tab in front.
    pub shown: bool,
    pub spot: Spot,
}

/// A place in the strip: the tabs left and right of it, from left to right.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Spot {
    left: Vec<String>,
    right: Vec<String>,
}

impl Spot {
    fn at(tabs: &[&str], at: usize) -> Spot {
        let (left, right) = tabs.split_at(at);
        let owned = |tabs: &[&str]| tabs.iter().map(|tab| (*tab).to_owned()).collect();
        Spot {
            left: owned(left),
            right: owned(right),
        }
    }

    /// Right beside tab `of` of `tabs`, behind them all without it.
    pub fn beside(tabs: &[&str], of: Option<&str>) -> Spot {
        let at = of.and_then(|of| tabs.iter().position(|tab| *tab == of));
        Spot::at(tabs, at.map_or(tabs.len(), |at| at + 1))
    }

    /// Where in `tabs`, of which the first `pinned` stand by themselves, that place is now: where the fewest of them are on
    /// another side of it than they were. Of such places it is the one beside the tab that was on its left, or the next one
    /// there when that is gone, else the first.
    fn among(&self, tabs: &[&str], pinned: usize) -> usize {
        let has = |side: &[String], tab: &str| side.iter().any(|of| of == tab);
        let left = self.left.iter().rev().find(|of| tabs.contains(&of.as_str()));
        let mut wrong = tabs.iter().filter(|tab| has(&self.left, tab)).count();
        let mut best = None;
        for at in 0..=tabs.len() {
            let before = at.checked_sub(1).map(|at| tabs[at]);
            if let Some(tab) = before {
                if has(&self.left, tab) {
                    wrong -= 1;
                } else if has(&self.right, tab) {
                    wrong += 1;
                }
            }
            let apart = before.is_none() || before != left.map(String::as_str);
            let rank = (wrong, apart, at);
            if at >= pinned && best.is_none_or(|best| rank < best) {
                best = Some(rank);
            }
        }
        best.map_or(tabs.len(), |(_, _, at)| at)
    }

    /// The same place among the tabs there are now.
    pub fn follow(&self, tabs: &[&str], pinned: usize) -> Spot {
        Spot::at(tabs, self.among(tabs, pinned))
    }

    /// The pending tab `key` has its terminal.
    pub fn became(&mut self, key: &str, terminal: &str) {
        for tab in self.left.iter_mut().chain(&mut self.right).filter(|tab| *tab == key) {
            terminal.clone_into(tab);
        }
    }
}

impl TabStrip {
    /// The page the strip shows; false when it did already.
    pub fn set_page(&mut self, page: Option<StripPage>) -> bool {
        if self.page == page {
            return false;
        }
        let before: Vec<String> = self.tabs.iter().map(|tab| tab.id.clone()).collect();
        self.page = page;
        self.compose();
        self.widths = Vec::new();
        if !self.tabs.iter().map(|tab| &tab.id).eq(&before) {
            self.drag = None;
        }
        true
    }

    /// Puts the page's tab in its place, and says which one tab is in front.
    pub(super) fn compose(&mut self) {
        self.tabs.retain(|tab| tab.page.is_none());
        let shown = self.page.as_ref().is_some_and(|page| page.shown);
        for tab in &mut self.tabs {
            tab.active = !shown && self.front.as_deref() == Some(tab.id.as_str());
        }
        let Some(page) = &self.page else { return };
        let (tabs, pinned) = self.terminals();
        let at = page.spot.among(&tabs, pinned);
        let tab = Tab {
            id: PAGE.to_owned(),
            harness: Harness::Shell,
            title: page.title.clone(),
            full_title: page.whole.clone(),
            status: None,
            msg: None,
            pinned: false,
            style: Style::default(),
            page: Some(page.icon),
            active: shown,
        };
        self.tabs.insert(at, tab);
    }

    /// The terminals' tabs in the strip, and how many of them are pinned.
    pub fn terminals(&self) -> (Vec<&str>, usize) {
        let tabs = self.tabs.iter().filter(|tab| tab.page.is_none());
        let pinned = tabs.clone().filter(|tab| tab.pinned).count();
        (tabs.map(|tab| tab.id.as_str()).collect(), pinned)
    }

    /// Where the page stands, after the user moved a tab.
    pub fn spot(&self) -> Option<&Spot> {
        self.page.as_ref().map(|page| &page.spot)
    }

    /// A tab was moved: the page stands where it is drawn.
    pub(super) fn settle_page(&mut self) {
        let Some(at) = self.tabs.iter().position(|tab| tab.page.is_some()) else {
            return;
        };
        let spot = Spot::at(&self.terminals().0, at);
        if let Some(page) = &mut self.page {
            page.spot = spot;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Sent(Vec<(String, usize)>);

    impl TabRequests for Sent {
        fn update_order(&mut self, id: &str, order: usize) {
            self.0.push((id.to_owned(), order));
        }
    }

    /// `a` and `b` are pinned, `c` to `e` are not; a page beside `c`.
    fn strip(shown: bool) -> TabStrip {
        let mut input = StripInput::new(Chrome::LinuxServer);
        input.tabs = ["a", "b", "c", "d", "e"]
            .map(|id| TabInput {
                id: id.to_owned(),
                harness: Harness::Shell,
                name: id.to_owned(),
                osc_title: None,
                user_title: None,
                status: None,
                msg: None,
                pinned: id < "c",
                style: Default::default(),
            })
            .to_vec();
        input.active = Some("c".to_owned());
        let mut strip = TabStrip::new(input);
        strip.set_page(Some(StripPage {
            title: "x.rs".to_owned(),
            whole: "src/x.rs".to_owned(),
            icon: Icon::File,
            shown,
            spot: Spot::beside(&["a", "b", "c", "d", "e"], Some("c")),
        }));
        let widths = vec![60.0; strip.tabs().len()];
        strip.set_title_widths(widths);
        strip
    }

    fn ids(strip: &TabStrip) -> String {
        let tabs = strip.tabs().iter();
        tabs.map(|tab| if tab.page.is_some() { "P" } else { tab.id.as_str() })
            .collect()
    }

    #[test]
    fn a_page_is_a_tab_and_one_tab_is_in_front() {
        // AC-FILES-06
        for (shown, front) in [(false, "c"), (true, PAGE)] {
            let mut strip = strip(shown);
            assert_eq!(ids(&strip), "abcPde");
            let active = |strip: &TabStrip| -> Vec<String> {
                let tabs = strip.tabs().iter().filter(|tab| tab.active);
                tabs.map(|tab| tab.id.clone()).collect()
            };
            assert_eq!(active(&strip), [front]);
            let page = strip.tabs()[3].clone();
            assert_eq!(strip.shows_close(&page), shown);
            strip.hover(PAGE, true);
            assert!(strip.shows_close(&page));
            strip.set_page(None);
            assert_eq!((ids(&strip).as_str(), active(&strip)), ("abcde", vec!["c".to_owned()]));
        }
    }

    #[test]
    fn a_tab_moves_among_its_own_and_past_the_page() {
        // AC-TABS-14, AC-TABS-43
        let (mut sent, mut strip) = (Sent::default(), strip(false));
        // Active `c`: past the page, which the core has not to know, and then past `d`.
        assert_eq!(strip.move_active(Move::Right, &mut sent), Some(Moved::Page));
        assert_eq!(strip.move_active(Move::Right, &mut sent), Some(Moved::Order));
        assert_eq!(
            (ids(&strip).as_str(), &sent.0[..]),
            ("abPdce", &[("c".to_owned(), 3)][..])
        );
        // To the far left it stops behind the pinned ones, which stay among themselves.
        strip.begin_drag("e", 0.0);
        strip.drag_to(-500.0);
        strip.end_drag(&mut sent);
        assert_eq!(ids(&strip), "abePdc");
        strip.begin_drag("a", 0.0);
        strip.drag_to(5_000.0);
        assert_eq!(strip.end_drag(&mut sent), DragEnd::Moved(Moved::Order));
        assert_eq!(ids(&strip), "baePdc");
        assert_eq!(sent.0[1..], [("e".to_owned(), 2), ("a".to_owned(), 1)]);
    }

    #[test]
    fn a_tab_that_only_begins_is_none_of_the_cores() {
        // AC-TABS-14: `c`, one that begins, and `d` in front.
        let mut input = StripInput::new(Chrome::LinuxServer);
        let begins = format!("{PENDING_PREFIX}0:1");
        input.tabs = ["c", &begins, "d"]
            .map(|id| TabInput {
                id: id.to_owned(),
                harness: Harness::Shell,
                name: id.to_owned(),
                osc_title: None,
                user_title: None,
                status: None,
                msg: None,
                pinned: false,
                style: Default::default(),
            })
            .to_vec();
        input.active = Some("d".to_owned());
        let (mut sent, mut strip) = (Sent::default(), TabStrip::new(input));
        assert_eq!(strip.move_active(Move::Left, &mut sent), Some(Moved::Page));
        assert!(sent.0.is_empty(), "the core has it behind `c` still");
        assert_eq!(strip.move_active(Move::Left, &mut sent), Some(Moved::Order));
        assert_eq!(sent.0, [("d".to_owned(), 0)]);
        strip.set_title_widths(vec![60.0; 3]);
        strip.begin_drag(&begins, 0.0);
        strip.drag_to(-500.0);
        assert!(!matches!(strip.end_drag(&mut sent), DragEnd::Moved(_)));
        assert_eq!(sent.0.len(), 1);
    }

    #[test]
    fn the_page_moves_as_the_others_do() {
        // AC-FILES-06
        let (mut sent, mut strip) = (Sent::default(), strip(true));
        for (to, shown) in [(5_000.0, "abcdeP"), (-500.0, "abPcde")] {
            strip.begin_drag(PAGE, 0.0);
            strip.drag_to(to);
            assert_eq!(strip.end_drag(&mut sent), DragEnd::Moved(Moved::Page));
            assert_eq!(ids(&strip), shown);
        }
        assert_eq!(
            strip.move_active(Move::Left, &mut sent),
            None,
            "the pinned ones are there"
        );
        assert_eq!(strip.move_active(Move::Right, &mut sent), Some(Moved::Page));
        assert_eq!(ids(&strip), "abcPde");
        assert!(sent.0.is_empty());
        // What the core says next leaves it there.
        assert_eq!(strip.spot(), Some(&Spot::beside(&["a", "b", "c", "d", "e"], Some("c"))));
    }

    #[test]
    fn a_page_stays_where_it_is_put() {
        // AC-FILES-06: `P` in the first is where it stands, `P` in the second where it has to be then.
        for (was, pinned, now) in [
            // Tabs come, beside it and at the ends.
            ("aPb", 0, "aPnb"),
            ("aPb", 0, "naPb"),
            ("abP", 0, "abPn"),
            ("Pab", 0, "Pabn"),
            ("P", 0, "Pab"),
            // They go: the next one on the left counts, not the end.
            ("abPcd", 0, "aPcd"),
            ("aPbc", 0, "Pbc"),
            ("aPbc", 0, "aPc"),
            // They are moved by another window, or pinned.
            ("aPbc", 0, "Pbca"),
            ("abPc", 1, "baPc"),
            ("aPbc", 1, "caPb"),
            ("aPbc", 0, "caPb"),
            ("Pab", 1, "bPa"),
        ] {
            let of = |text: &str| -> (Vec<String>, usize) {
                let at = text.find('P').expect("the page");
                (text.replace('P', "").chars().map(String::from).collect(), at)
            };
            let ((before, at), (after, want)) = (of(was), of(now));
            let before: Vec<&str> = before.iter().map(String::as_str).collect();
            let after: Vec<&str> = after.iter().map(String::as_str).collect();
            let spot = Spot::at(&before, at);
            assert_eq!(spot.among(&after, pinned), want, "{was} {now}");
            assert_eq!(spot.follow(&after, pinned), Spot::at(&after, want));
        }
        let mut spot = Spot::beside(&["a", "pending:1"], Some("pending:1"));
        spot.became("pending:1", "t_1");
        assert_eq!(spot, Spot::beside(&["a", "t_1"], Some("t_1")));
        assert_eq!(Spot::beside(&["a"], None), Spot::beside(&["a"], Some("a")));
    }
}
