//! How the two side panes open and close (AC-PANEL-64): the panel at the left and the sidebar "Files and changes" at the
//! right, by one rule, mirrored. A pane's edge moves, and what stands beside it takes the room up to it in the same
//! frame. A [`Pane`] says how much of it is in; [`Sides`] what both take of the window then.
//!
//! What stands beside is laid out as if a pane on its way were not there at all: it is as wide as it gets as soon as a
//! pane closes, and stays so until one that opens is in. Its lines are wrapped once, a terminal's program gets one size,
//! and there is always something under the moving edge. Where the window has room for one of them only and the two swap, it is
//! laid out for the wider of the two ends.

use std::time::{Duration, Instant};

use super::files::bar;
use super::motion::PANEL_SLIDE_MS;

const SLIDE: Duration = Duration::from_millis(PANEL_SLIDE_MS);
/// The frame that starts a way lays the window out anew, which may take long. No more than a frame at 60 Hz of that
/// counts, else the second one would jump.
const FIRST: Duration = Duration::from_micros(16_667);

/// One of the two panes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pane {
    open: bool,
    /// How much of it is in, 0 to 1.
    part: f32,
    way: Option<Way>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Way {
    from: f32,
    begun: Begun,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Begun {
    /// With the next frame.
    Next,
    /// With the frame at this time, the last one.
    First(Instant),
    At(Instant),
}

impl Pane {
    /// It opens or closes from where it is; at once unless it `moves`.
    pub fn turn(&mut self, open: bool, moves: bool) {
        if !moves {
            return self.set(open);
        }
        if self.open != open {
            self.open = open;
            self.way = Some(Way {
                from: self.part,
                begun: Begun::Next,
            });
        }
    }

    /// It is open or closed now, for another reason than being opened or closed. A way that leads there goes on.
    pub fn set(&mut self, open: bool) {
        if self.open != open || self.way.is_none() {
            self.open = open;
            self.end();
        }
    }

    /// It is where it was going.
    pub fn end(&mut self) {
        self.way = None;
        self.part = if self.open { 1.0 } else { 0.0 };
    }

    /// Before the frame at `now`: goes on, ease-out. Whether another frame has to follow.
    pub fn step(&mut self, now: Instant) -> bool {
        let Some(way) = &mut self.way else { return false };
        let begun = match way.begun {
            Begun::Next => {
                way.begun = Begun::First(now);
                now
            }
            Begun::First(at) => {
                let at = now.checked_sub(FIRST).map_or(at, |latest| latest.max(at));
                // Two frames may come at one time.
                if at < now {
                    way.begun = Begun::At(at);
                }
                at
            }
            Begun::At(at) => at,
        };
        let gone = now.saturating_duration_since(begun);
        if gone >= SLIDE {
            self.end();
            return false;
        }
        let left = 1.0 - gone.as_secs_f32() / SLIDE.as_secs_f32();
        let to = if self.open { 1.0 } else { 0.0 };
        self.part = to + (way.from - to) * left * left;
        true
    }

    pub fn moving(&self) -> bool {
        self.way.is_some()
    }

    /// It is on its way out.
    pub fn closing(&self) -> bool {
        self.moving() && !self.open
    }

    /// Whether it is drawn: also on its way with nothing of it in yet, else the focus it was opened with would be lost.
    pub fn drawn(&self) -> bool {
        self.open || self.moving()
    }

    /// How much of it is in, 0 to 1.
    pub fn part(&self) -> f32 {
        self.part
    }
}

/// What the panes take of the window in one frame, in px, on whole pixels of the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sides {
    /// What is in of the panel, and of the sidebar.
    pub panel: f32,
    pub files: f32,
    /// The sidebar's own width.
    pub files_width: f32,
    /// How much wider than its place what stands beside them is laid out: 0 at rest.
    pub hold: f32,
    /// How much wider its place is now than at the end of the way; less than 0 where it narrows.
    pub to_end: f32,
}

impl Sides {
    /// In a window `window` px wide at `scale`, with a panel of `panel_width` px and a sidebar of `files_width` px where
    /// there is room for it.
    pub fn of(
        window: f32,
        scale: f32,
        (panel, panel_width): (&Pane, u32),
        (files, files_width): (&Pane, u32),
    ) -> Sides {
        let whole = |px: f32| (px * scale).round() / scale;
        let panel_width = whole(panel_width as f32);
        // One that goes for lack of room had the least.
        let files_beside =
            |panel: f32| whole(files_width.min(bar::room(window, panel).unwrap_or(bar::MIN_WIDTH)) as f32);
        // Where only one of them has room the other goes as it comes, in step.
        let swap = panel.moving()
            && files.moving()
            && ((panel.part + files.part) * 1000.0).round() == 1000.0
            && bar::room(window, panel_width).is_none();
        let panel_in = whole(panel.part * panel_width);
        let width = files_beside(if swap { 0.0 } else { panel_in });
        let files_in = whole(files.part * width);
        // What they take at rest.
        let taken = |panel: bool, files: bool| {
            let panel = if panel { panel_width } else { 0.0 };
            panel + if files { files_beside(panel) } else { 0.0 }
        };
        let end = taken(panel.open, files.open);
        let laid = if swap {
            end.min(taken(!panel.open, !files.open))
        } else {
            taken(panel.open && !panel.moving(), files.open && !files.moving())
        };
        Sides {
            panel: panel_in,
            files: files_in,
            files_width: width,
            hold: panel_in + files_in - laid,
            to_end: end - panel_in - files_in,
        }
    }

    pub fn both(&self) -> f32 {
        self.panel + self.files
    }
}

/// What stands in the strip where a pane is, `closed` px wide without it and `open` px with it, while `part` of it is in.
pub fn between(closed: f32, open: f32, part: f32) -> f32 {
    closed + (open - closed) * part
}

#[cfg(test)]
mod tests {
    use super::*;

    const HZ60: Duration = Duration::from_micros(16_667);

    fn at_rest(open: bool) -> Pane {
        let mut pane = Pane::default();
        pane.set(open);
        pane
    }

    /// The parts of every frame from `now` on, one each 60th of a second, until it asks for no more.
    fn frames(pane: &mut Pane, now: &mut Instant) -> Vec<f32> {
        let mut parts = Vec::new();
        loop {
            let more = pane.step(*now);
            parts.push(pane.part());
            if !more {
                return parts;
            }
            *now += HZ60;
        }
    }

    #[test]
    fn it_closes_and_opens_alike_and_ends_in_time() {
        let mut now = Instant::now();
        let mut pane = at_rest(true);
        assert!(!pane.step(now), "nothing is asked for at rest");
        pane.turn(false, true);
        let start = now;
        let closing = frames(&mut pane, &mut now);
        assert_eq!((closing[0], *closing.last().unwrap()), (1.0, 0.0));
        assert!(now - start <= SLIDE + HZ60, "{:?}", now - start);
        let steps: Vec<f32> = closing.windows(2).map(|two| two[0] - two[1]).collect();
        assert!(steps.windows(2).all(|two| two[1] < two[0] && two[1] > 0.0), "{steps:?}");
        assert!(steps[0] < 0.17, "{steps:?}");
        assert!(!pane.moving() && !pane.step(now));

        pane.turn(true, true);
        let opening = frames(&mut pane, &mut now);
        for (closing, opening) in closing.iter().zip(&opening) {
            assert!((closing + opening - 1.0).abs() < 1e-4, "mirrored in time");
        }
        assert_eq!(closing.len(), opening.len());
    }

    #[test]
    fn a_long_first_frame_is_no_part_of_the_way() {
        let now = Instant::now();
        let mut pane = at_rest(true);
        pane.turn(false, true);
        assert!(pane.step(now));
        assert!(pane.step(now), "drawn twice at one time");
        assert_eq!(pane.part(), 1.0);
        let late = now + Duration::from_millis(150);
        assert!(pane.step(late));
        let first = pane.part();
        assert!(first > 0.83 && first < 1.0, "{first}");
        // From then on by the clock.
        assert!(pane.step(late + Duration::from_millis(100)));
        assert!(pane.part() < 0.25 * first);
        assert!(!pane.step(late + SLIDE));
        assert_eq!(pane.part(), 0.0);
    }

    #[test]
    fn it_turns_round_where_it_is() {
        let now = Instant::now();
        let mut pane = at_rest(true);
        pane.turn(false, true);
        for ms in [0, 16, 32, 48] {
            pane.step(now + Duration::from_millis(ms));
        }
        let there = pane.part();
        assert!(there > 0.0 && there < 1.0);
        pane.turn(true, true);
        assert!(pane.step(now + Duration::from_millis(64)));
        assert_eq!(pane.part(), there);
        pane.step(now + Duration::from_millis(80));
        assert!(pane.part() > there && pane.part() < there + 0.17);
        // Told again what it does already it goes on.
        let on = pane;
        pane.turn(true, true);
        pane.set(true);
        assert_eq!(pane, on);
        pane.set(false);
        assert_eq!((pane.part(), pane.moving()), (0.0, false), "anything else ends it");
        pane.turn(true, false);
        assert_eq!((pane.part(), pane.moving()), (1.0, false), "without motion");
    }

    /// Every frame of `panel` and `files` as they go: the width of what stands beside them, as laid out and as seen.
    fn widths(window: f32, scale: f32, panel: &mut Pane, files: &mut Pane) -> Vec<(f32, f32)> {
        let mut now = Instant::now();
        let mut widths = Vec::new();
        loop {
            let more = panel.step(now) | files.step(now);
            let sides = Sides::of(window, scale, (panel, 221), (files, 400));
            let seen = window - 45.0 - sides.both();
            let end = Sides::of(window, scale, (&at_rest(panel.open), 221), (&at_rest(files.open), 400));
            assert_eq!(end.hold, 0.0);
            assert!((seen - sides.to_end - (window - 45.0 - end.both())).abs() < 1e-3);
            assert!(sides.hold > -1e-3, "never an empty place: {sides:?}");
            for edge in [sides.panel, sides.files, sides.files_width] {
                let on = edge * scale;
                assert!((on - on.round()).abs() < 1e-3, "{edge} on whole pixels");
            }
            widths.push((seen + sides.hold, seen));
            if !more {
                return widths;
            }
            now += HZ60;
        }
    }

    #[test]
    fn what_stands_beside_them_is_laid_out_once_for_each_turn() {
        // Room for all, and one where the sidebar gives way to the panel.
        for (window, scale) in [
            (1_600.0, 1.0),
            (1_601.0, 1.25),
            (1_600.0, 1.5),
            (900.0, 1.0),
            (850.0, 1.0),
        ] {
            for (left, open) in [(true, true), (true, false), (false, true), (false, false)] {
                // The sidebar is there, and comes and goes, with its room.
                let room = |panel: bool| bar::room(window, if panel { 221.0 } else { 0.0 }).is_some();
                let mut panel = at_rest(!left || !open);
                let mut files = at_rest((left || !open) && room(panel.open));
                let had = Sides::of(window, scale, (&panel, 221), (&files, 400));
                let had = window - 45.0 - had.both();
                if left {
                    panel.turn(open, true);
                }
                files.turn((left || open) && room(panel.open), true);
                let widths = widths(window, scale, &mut panel, &mut files);
                let mut laid = vec![had];
                for (as_laid, _) in &widths {
                    if (laid[laid.len() - 1] - as_laid).abs() > 1e-2 {
                        laid.push(*as_laid);
                    }
                }
                assert!(laid.len() <= 2, "{window} @{scale} {left} {open}: {laid:?}");
                assert!((widths[0].1 - had).abs() < 1e-2, "the first frame stands");
                let steps: Vec<f32> = widths.windows(2).map(|two| two[1].1 - two[0].1).collect();
                assert!(steps.iter().all(|step| step.abs() < 80.0), "{steps:?}");
            }
        }
    }

    #[test]
    fn at_rest_they_take_their_widths_and_the_sidebar_no_more_than_there_is() {
        let of = |window, files| {
            let sides = Sides::of(window, 1.0, (&at_rest(true), 221), (&at_rest(files), 400));
            assert_eq!((sides.hold, sides.to_end), (0.0, 0.0));
            (sides.panel, sides.files, sides.files_width)
        };
        assert_eq!(of(1_600.0, true), (221.0, 400.0, 400.0));
        assert_eq!(of(900.0, true), (221.0, 330.0, 330.0));
        assert_eq!(of(900.0, false), (221.0, 0.0, 330.0));
    }

    #[test]
    fn the_strip_goes_from_one_to_the_other() {
        assert_eq!(between(138.0, 320.0, 0.0), 138.0);
        assert_eq!(between(138.0, 320.0, 1.0), 320.0);
        assert_eq!(between(120.0, 0.0, 0.25), 90.0);
    }
}
