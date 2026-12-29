//! The tabs out of sight, as a number at the edge of the strip they are beyond (AC-TABS-35): how many, whether one of them
//! asks for the user, and where a press leads.

use super::*;
use crate::vm::status::{self, counts_blocked};

/// Less of a tab than this in sight does not even show its icon: it counts as hidden.
const SEEN_MIN: f32 = TAB_PADDING_X + HARNESS_ICON;
/// What the numbers at both edges leave of a tab between them, at least; a narrower strip has none.
const BETWEEN_MIN: f32 = TAB_MIN_WIDTH / 2.0;
/// `metrics.strip.more_padding_x` and `more_gap`.
pub const MORE_PADDING_X: f32 = 4.0;
pub const MORE_GAP: f32 = 4.0;

/// The left and the right end of the strip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Left,
    Right,
}

impl Edge {
    pub const BOTH: [Edge; 2] = [Edge::Left, Edge::Right];

    pub const fn id(self) -> &'static str {
        match self {
            Edge::Left => "tabs.more.left",
            Edge::Right => "tabs.more.right",
        }
    }
}

/// A tab as the edges look at it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lined {
    /// Its index in [`TabStrip::tabs`].
    pub tab: usize,
    pub span: Span,
    pub status: Option<TabStatus>,
}

/// The tabs left to right, and the room a number takes. Without room (the default) there are none.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Edges {
    pub tabs: Vec<Lined>,
    pub width: f32,
}

/// The number at one edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct More {
    pub edge: Edge,
    /// What it covers of the strip: its own room, and what is left in sight of the nearest hidden tab.
    pub span: Span,
    /// Its own room, at the outer end of that.
    pub room: f32,
    /// It begins within a tab that is in sight, not where one ends (which has a line there).
    pub cuts: bool,
    pub count: usize,
    /// The most urgent state among the hidden tabs that asks for the user.
    pub asks: Option<TabStatus>,
    /// Where a press leads, an index in [`TabStrip::tabs`]: the tab that asks, else the nearest hidden one.
    pub tab: usize,
    /// The scroll offset that shows it, with as many of the hidden ones as fit.
    pub offset: f32,
}

/// How urgent `status` is, as Attention ranks it; `None`: it asks for nothing.
fn rank(status: Option<TabStatus>) -> Option<u8> {
    match status? {
        status if counts_blocked(status) => Some(0),
        TabStatus::Done => Some(1),
        _ => None,
    }
}

impl Edges {
    /// What each number covers of a viewport `room` px wide onto `content` px of tabs; 0 where there are none.
    pub(super) fn pad(&self, room: f32, content: f32) -> f32 {
        let fits = content > room && room >= 2.0 * self.width + BETWEEN_MIN;
        if fits { self.width } else { 0.0 }
    }

    /// The numbers over `viewport` scrolled to `offset`. A number hides a little more itself, which it counts too.
    pub(super) fn numbers(&self, viewport: Span, offset: f32, content: f32) -> [Option<More>; 2] {
        let pad = self.pad(viewport.w, content);
        Edge::BOTH.map(|edge| {
            let hidden = |cover: f32| {
                let tabs = self.tabs.iter().filter(move |tab| match edge {
                    Edge::Left => tab.span.right() - (offset + cover) < SEEN_MIN,
                    Edge::Right => offset + viewport.w - cover - tab.span.x < SEEN_MIN,
                });
                tabs.copied().collect::<Vec<Lined>>()
            };
            if pad <= 0.0 || hidden(0.0).is_empty() {
                return None;
            }
            let mut beyond = hidden(pad);
            // From the edge outwards.
            if edge == Edge::Left {
                beyond.reverse();
            }
            let asking = beyond.iter().filter_map(|tab| Some((rank(tab.status)?, tab)));
            let asking = asking.min_by_key(|(rank, _)| *rank).map(|(_, tab)| tab);
            let nearest = beyond.first()?;
            let to = asking.unwrap_or(nearest);
            let (span, wanted, cuts) = match edge {
                Edge::Left => {
                    let w = pad.max(nearest.span.right() - offset);
                    (Span { x: viewport.x, w }, to.span.right() + pad - viewport.w, false)
                }
                Edge::Right => {
                    let w = pad.max(offset + viewport.w - nearest.span.x);
                    let x = viewport.right() - w;
                    let cuts = viewport.x + nearest.span.x - offset > x + 0.5;
                    (Span { x, w }, to.span.x - pad, cuts)
                }
            };
            Some(More {
                edge,
                span,
                room: pad,
                cuts,
                count: beyond.len(),
                asks: asking.and_then(|tab| tab.status),
                tab: to.tab,
                offset: clamp_offset(wanted, viewport.w, content),
            })
        })
    }
}

/// `+4`.
pub fn more_text(count: usize) -> String {
    format!("+{count}")
}

/// What a number has room for whose widest text is `text_width` px wide: the sign of a state too, so that it does not move
/// when an agent begins to ask.
pub fn more_width(text_width: f32) -> f32 {
    (MORE_PADDING_X + STATUS_GLYPH + MORE_GAP + text_width + MORE_PADDING_X).ceil()
}

/// `4 more tabs to the left`, and with a tab that asks its state and its `title`: the tooltip and the accessible name.
pub fn more_label(more: &More, title: &str) -> String {
    let tabs = if more.count == 1 { "tab" } else { "tabs" };
    let side = match more.edge {
        Edge::Left => "left",
        Edge::Right => "right",
    };
    let asks = more
        .asks
        .map(|state| format!(" · {}: {title}", status::name(state)))
        .unwrap_or_default();
    format!("{} more {tabs} to the {side}{asks}", more.count)
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: f32 = 42.0;

    /// `n` tabs of 100 px, with states by index.
    fn edges(n: usize, states: &[(usize, TabStatus)]) -> (Edges, f32) {
        let tab = |tab: usize| Lined {
            tab,
            span: Span {
                x: tab as f32 * 100.0,
                w: 100.0,
            },
            status: states.iter().find(|(at, _)| *at == tab).map(|(_, state)| *state),
        };
        let tabs = (0..n).map(tab).collect();
        (Edges { tabs, width: W }, n as f32 * 100.0)
    }

    fn at(edges: &(Edges, f32), offset: f32) -> [Option<More>; 2] {
        edges.0.numbers(Span { x: 50.0, w: 400.0 }, offset, edges.1)
    }

    fn counts(more: [Option<More>; 2]) -> [usize; 2] {
        more.map(|more| more.map_or(0, |more| more.count))
    }

    /// Each edge counts what is beyond it, with the tab its own number covers, and the two never miss a tab.
    #[test]
    fn each_edge_counts_the_tabs_beyond_it() {
        let ten = edges(10, &[]);
        // 0 to 3 are whole; the number covers the end of 3, whose start is still seen.
        assert_eq!(counts(at(&ten, 0.0)), [0, 6]);
        assert_eq!(counts(at(&ten, 600.0)), [6, 0]);
        // 3 begins to be cut at the left, 7 is cut at the right.
        assert_eq!(counts(at(&ten, 310.0)), [3, 3]);
        let [left, right] = at(&ten, 310.0).map(|more| more.expect("both edges").span);
        assert_eq!((left, right), (Span { x: 50.0, w: W }, Span { x: 408.0, w: W }));
        // What is left of a hidden tab beside its number goes under it.
        let [left, right] = at(&ten, 345.0).map(|more| more.expect("both edges"));
        assert_eq!((left.count, left.span), (4, Span { x: 50.0, w: 55.0 }));
        assert_eq!(
            (right.count, right.span, right.room),
            (3, Span { x: 405.0, w: 45.0 }, W)
        );
        // A tab that is only cut is not out of sight.
        assert_eq!(counts(at(&edges(5, &[]), 60.0)), [0, 0]);
        // Less than its icon in sight is.
        assert_eq!(counts(at(&edges(5, &[]), 80.0)), [1, 0]);
        assert_eq!(counts(at(&edges(4, &[]), 0.0)), [0, 0], "all fit");
    }

    /// A press shows the nearest hidden tab whole beside the other number, or at the strip's end.
    #[test]
    fn a_press_leads_to_the_next_ones() {
        let ten = edges(10, &[]);
        let [_, right] = at(&ten, 0.0);
        let right = right.expect("hidden at the right");
        assert_eq!((right.tab, right.offset, right.asks), (4, 400.0 - W, None));
        assert_eq!(counts(at(&ten, right.offset)), [4, 3]);
        assert!(right.cuts, "3 goes on under it");
        // 6 ends where the number begins.
        assert_eq!(
            at(&ten, 300.0 + W)[1].map(|more| (more.count, more.cuts)),
            Some((3, false))
        );
        let [left, _] = at(&ten, 600.0);
        let left = left.expect("hidden at the left");
        assert_eq!((left.tab, left.offset), (5, 600.0 + W - 400.0));
        let [left, _] = at(&ten, left.offset);
        assert_eq!(left.map(|more| more.offset), Some(0.0), "never before the first");
    }

    /// The most urgent hidden tab shows at the number and is where a press leads; what is in sight or asks for nothing does
    /// not.
    #[test]
    fn a_hidden_tab_that_asks_shows_at_the_number() {
        use TabStatus::{Blocked, Done, Error, Idle, Working};
        let tabs = edges(12, &[(0, Blocked), (6, Done), (8, Working), (9, Blocked), (11, Error)]);
        let [left, right] = at(&tabs, 210.0).map(|more| more.expect("both edges"));
        assert_eq!((left.tab, left.asks, left.offset), (0, Some(Blocked), 0.0));
        assert_eq!(
            (right.tab, right.asks),
            (9, Some(Blocked)),
            "the nearest of the most urgent"
        );
        let quiet = edges(12, &[(2, Blocked), (8, Working), (9, Idle)]);
        let [_, right] = at(&quiet, 0.0);
        assert_eq!(right.map(|more| more.asks), Some(None));
        let done = edges(12, &[(10, Done)]);
        assert_eq!(
            at(&done, 0.0)[1].map(|more| (more.tab, more.asks)),
            Some((10, Some(Done)))
        );
    }

    /// Two numbers need room for half a tab between them.
    #[test]
    fn a_narrow_strip_has_no_numbers() {
        let (ten, content) = edges(10, &[]);
        let of = |w| {
            ten.numbers(Span { x: 0.0, w }, 300.0, content)
                .map(|more| more.is_some())
        };
        assert_eq!(of(2.0 * W + 44.0), [true, true]);
        assert_eq!(of(2.0 * W + 43.0), [false, false]);
    }

    #[test]
    fn a_number_says_what_it_stands_for() {
        let ten = edges(10, &[]);
        let [_, right] = at(&ten, 0.0);
        assert_eq!(more_label(&right.expect("six"), "x"), "6 more tabs to the right");
        let one = edges(6, &[(0, TabStatus::Blocked)]);
        let [left, _] = at(&one, 80.0);
        assert_eq!(
            more_label(&left.expect("one"), "Update UI plan"),
            "1 more tab to the left · Waits for you: Update UI plan"
        );
        assert_eq!((more_text(12), more_width(16.2)), ("+12".to_owned(), 43.0));
    }
}
