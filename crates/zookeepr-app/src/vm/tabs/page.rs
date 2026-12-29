//! The tab of a file or the changes: one of the strip like the others, right of the terminal's it was opened from
//! (AC-FILES-06).

use std::collections::BTreeMap;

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
    /// The terminal's tab it stands beside; behind them all where that is not in the strip.
    pub beside: Option<String>,
}

impl TabStrip {
    /// The page the strip shows; false when it did already.
    pub fn set_page(&mut self, page: Option<StripPage>) -> bool {
        if self.page == page {
            return false;
        }
        self.page = page;
        self.compose();
        self.widths = Vec::new();
        self.drag = None;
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
        let beside = page.beside.as_deref().and_then(|id| self.index(id));
        // Behind the pinned ones, which stand by themselves.
        let pinned = self.tabs.iter().filter(|tab| tab.pinned).count();
        let at = beside.map_or(self.tabs.len(), |at| (at + 1).max(pinned));
        let tab = Tab {
            id: PAGE.to_owned(),
            harness: Harness::Shell,
            title: page.title.clone(),
            full_title: page.whole.clone(),
            status: None,
            msg: None,
            command: None,
            fresh: false,
            pinned: false,
            page: Some(page.icon),
            active: shown,
        };
        self.tabs.insert(at, tab);
    }
}

/// Where each worktree's page stands: beside the terminal it was opened from.
#[derive(Clone, Debug, Default)]
pub struct PageSpots {
    /// By worktree: what the page shows, and the terminal's tab.
    spots: BTreeMap<String, (String, Option<String>)>,
    /// The page was in front when this was asked last.
    shown: bool,
}

impl PageSpots {
    /// The tab beside which the page of `worktree` stands that shows `what` now, with the terminal `active` in front or
    /// right behind it. Another file read from the page stays where the page is; one opened from another terminal takes
    /// the page there.
    pub fn beside(&mut self, worktree: &str, what: Option<&str>, active: Option<&str>, shown: bool) -> Option<String> {
        let before = std::mem::replace(&mut self.shown, shown);
        let Some(what) = what else {
            self.spots.remove(worktree);
            return None;
        };
        if let Some((of, _)) = self.spots.get_mut(worktree)
            && (before || of == what)
        {
            what.clone_into(of);
        } else {
            let spot = (what.to_owned(), active.map(str::to_owned));
            self.spots.insert(worktree.to_owned(), spot);
        }
        self.spots.get(worktree)?.1.clone()
    }

    /// The pending tab `key` has its terminal.
    pub fn became(&mut self, key: &str, terminal: &str) {
        for (_, beside) in self.spots.values_mut() {
            if beside.as_deref() == Some(key) {
                *beside = Some(terminal.to_owned());
            }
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
        fn update_title(&mut self, _: &str, _: &str) {}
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
                command: None,
                fresh: false,
                pinned: id < "c",
            })
            .to_vec();
        input.active = Some("c".to_owned());
        let mut strip = TabStrip::new(input);
        strip.set_page(Some(StripPage {
            title: "x.rs".to_owned(),
            whole: "src/x.rs".to_owned(),
            icon: Icon::File,
            shown,
            beside: Some("c".to_owned()),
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
            assert!(strip.rename_prompt(PAGE).is_none());
            strip.set_page(None);
            assert_eq!((ids(&strip).as_str(), active(&strip)), ("abcde", vec!["c".to_owned()]));
        }
        let mut last = strip(true);
        let lost = last.page.clone().map(|page| StripPage { beside: None, ..page });
        last.set_page(lost);
        assert_eq!(ids(&last), "abcdeP");
    }

    #[test]
    fn a_tab_moves_among_its_own_and_past_the_page() {
        // AC-TABS-14, AC-TABS-43
        let (mut sent, mut strip) = (Sent::default(), strip(false));
        // Active `c`: past the page and then past `d`.
        assert!(strip.move_active(Move::Right, &mut sent));
        assert!(strip.move_active(Move::Right, &mut sent));
        assert_eq!(
            (ids(&strip).as_str(), &sent.0[..]),
            ("abPdce", &[("c".to_owned(), 2), ("c".to_owned(), 3)][..])
        );
        // To the far left it stops behind the pinned ones, which stay among themselves.
        strip.begin_drag("e", 0.0);
        strip.drag_to(-500.0);
        strip.end_drag(&mut sent);
        assert_eq!(ids(&strip), "abePdc");
        strip.begin_drag("a", 0.0);
        strip.drag_to(5_000.0);
        assert_eq!(strip.end_drag(&mut sent), DragEnd::Moved);
        assert_eq!(ids(&strip), "baePdc");
        assert_eq!(sent.0[2..], [("e".to_owned(), 2), ("a".to_owned(), 1)]);
        strip.begin_drag(PAGE, 0.0);
        assert!(!strip.dragging());
    }

    #[test]
    fn a_page_stays_where_it_was_opened() {
        // AC-FILES-06
        let mut spots = PageSpots::default();
        let mut at = |what, active, shown| spots.beside("w", what, Some(active), shown);
        assert_eq!(at(None, "a", false), None);
        assert_eq!(at(Some("x.rs"), "a", true).as_deref(), Some("a"));
        assert_eq!(at(Some("y.rs"), "a", true).as_deref(), Some("a"), "read from the page");
        assert_eq!(at(Some("y.rs"), "b", false).as_deref(), Some("a"), "he went to b");
        assert_eq!(at(Some("y.rs"), "b", true).as_deref(), Some("a"), "and back to it");
        at(Some("y.rs"), "b", false);
        assert_eq!(at(Some("z.rs"), "b", true).as_deref(), Some("b"), "opened from b");
        assert_eq!(at(None, "b", false), None);
        assert_eq!(at(Some("z.rs"), "a", true).as_deref(), Some("a"));
        assert_eq!(spots.beside("v", Some("z.rs"), Some("k"), false).as_deref(), Some("k"));
        spots.became("a", "t_1");
        assert_eq!(spots.beside("w", Some("z.rs"), None, false).as_deref(), Some("t_1"));
    }
}
