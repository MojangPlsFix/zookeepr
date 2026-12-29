//! Back and forward (AC-TABS-45): the places the user was at, in the order he went to them. A place is a tab: a terminal or an
//! agent, or a file or the changes in the tab of a worktree's files. Kept while the app runs.

use crate::vm::files::state::Page;

/// How many places are kept.
const KEPT: usize = 50;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// Wherever the tab stands now: it may have moved to another worktree.
    Tab {
        env: String,
        id: String,
    },
    Page {
        env: String,
        worktree: String,
        page: Page,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Back,
    Forward,
}

#[derive(Debug, Default)]
pub struct Trail {
    /// Before the one the user is at, the nearest last.
    behind: Vec<Place>,
    /// `None` before the first, and while the one he was at is forgotten.
    now: Option<Place>,
    /// After it, the nearest last.
    ahead: Vec<Place>,
}

impl Trail {
    /// The user is at `place`. Somewhere new cuts off what was ahead.
    pub fn note(&mut self, place: Place) {
        if self.now.as_ref() == Some(&place) {
            return;
        }
        // What closed under him left him where he was before: that is not new.
        if self.now.is_none() && self.behind.last() == Some(&place) {
            self.now = self.behind.pop();
            return;
        }
        self.behind.extend(self.now.replace(place));
        self.ahead.clear();
        let over = (self.behind.len() + 1).saturating_sub(KEPT);
        self.behind.drain(..over);
    }

    /// The next place that way: one that is `there` and not the one the user is at.
    pub fn next(&self, way: Way, there: impl Fn(&Place) -> bool) -> Option<&Place> {
        let places = match way {
            Way::Back => &self.behind,
            Way::Forward => &self.ahead,
        };
        let fits = |place: &&Place| self.now.as_ref() != Some(*place) && there(place);
        places.iter().rev().find(fits)
    }

    /// The user goes to `place`, the [`Self::next`] that way.
    pub fn go(&mut self, way: Way, place: &Place) {
        let (from, to) = match way {
            Way::Back => (&mut self.behind, &mut self.ahead),
            Way::Forward => (&mut self.ahead, &mut self.behind),
        };
        to.extend(self.now.take());
        while let Some(next) = from.pop() {
            if next == *place {
                self.now = Some(next);
                break;
            }
            to.push(next);
        }
    }

    /// The places that are `gone` for good: the tab of the files was closed.
    pub fn forget(&mut self, gone: impl Fn(&Place) -> bool) {
        self.behind.retain(|place| !gone(place));
        self.now.take_if(|place| gone(place));
        self.ahead.retain(|place| !gone(place));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(id: &str) -> Place {
        Place::Tab {
            env: "native".into(),
            id: id.into(),
        }
    }

    fn file(path: &str) -> Place {
        Place::Page {
            env: "native".into(),
            worktree: "w_1".into(),
            page: Page::File(path.into()),
        }
    }

    fn at(trail: &mut Trail, way: Way, there: impl Fn(&Place) -> bool) -> Option<Place> {
        let place = trail.next(way, there)?.clone();
        trail.go(way, &place);
        Some(place)
    }

    fn been(places: &[Place]) -> Trail {
        let mut trail = Trail::default();
        places.iter().for_each(|place| trail.note(place.clone()));
        trail
    }

    #[test]
    fn back_and_forward_until_he_goes_somewhere_new() {
        let all = |_: &Place| true;
        let mut trail = Trail::default();
        assert_eq!(at(&mut trail, Way::Back, all), None);
        trail = been(&[tab("a"), tab("a"), file("x.rs"), tab("b")]);
        assert_eq!(at(&mut trail, Way::Forward, all), None);
        assert_eq!(at(&mut trail, Way::Back, all), Some(file("x.rs")));
        // Arriving is no new place.
        trail.note(file("x.rs"));
        assert_eq!(at(&mut trail, Way::Back, all), Some(tab("a")));
        assert_eq!(at(&mut trail, Way::Back, all), None, "the same place twice is one");
        assert_eq!(at(&mut trail, Way::Forward, all), Some(file("x.rs")));
        trail.note(tab("c"));
        assert_eq!(at(&mut trail, Way::Forward, all), None, "what was ahead is cut off");
        assert_eq!(at(&mut trail, Way::Back, all), Some(file("x.rs")));
    }

    #[test]
    fn a_closed_tab_is_skipped() {
        let open = |place: &Place| *place != tab("b");
        // Closing b put him at a again.
        let mut trail = been(&[tab("c"), tab("a"), tab("b"), tab("a")]);
        assert_eq!(at(&mut trail, Way::Back, open), Some(tab("c")), "not to where he is");
        assert_eq!(at(&mut trail, Way::Forward, open), Some(tab("a")));
        assert_eq!(at(&mut trail, Way::Forward, open), None);
        // The last tab closed: nothing shows, and what was before is still there.
        let mut trail = been(&[tab("a"), tab("b")]);
        assert_eq!(at(&mut trail, Way::Back, open), Some(tab("a")));
    }

    #[test]
    fn a_closed_page_is_forgotten() {
        let page = |place: &Place| matches!(place, Place::Page { .. });
        let mut trail = been(&[tab("a"), file("x"), file("y"), tab("b")]);
        assert_eq!(at(&mut trail, Way::Back, |_| true), Some(file("y")));
        trail.forget(page);
        trail.note(tab("a"));
        assert_eq!(at(&mut trail, Way::Back, |_| true), None);
        assert_eq!(at(&mut trail, Way::Forward, |_| true), Some(tab("b")));
        // With nothing before it, what is ahead is still ahead.
        let mut trail = been(&[file("x"), tab("b")]);
        assert_eq!(at(&mut trail, Way::Back, |_| true), Some(file("x")));
        trail.forget(page);
        assert_eq!(trail.next(Way::Back, |_| true), None);
        assert_eq!(at(&mut trail, Way::Forward, |_| true), Some(tab("b")));
    }

    #[test]
    fn the_oldest_places_go() {
        let trail = been(&(0..60).map(|n| tab(&n.to_string())).collect::<Vec<_>>());
        assert_eq!(trail.behind.len() + 1, KEPT);
        assert_eq!(trail.behind[0], tab("10"));
        assert_eq!(trail.next(Way::Back, |_| true), Some(&tab("58")));
    }
}
