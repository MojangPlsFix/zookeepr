//! Scrolling a terminal by pixels (AC-TERM-31): where between two rows it stands, and how a turn of the wheel gets there. A
//! touchpad moves it by what the finger did; a wheel's lines take [`WHEEL_MS`], a further turn adding to what is left.
//! `ui/terminal_view/scroll.rs` moves the viewport by whole rows and paints the rest.

use std::time::{Duration, Instant};

/// `motion.wheel_glide_ms`: how long the way of one turn of the wheel takes.
pub const WHEEL_MS: u64 = 120;

/// A way being gone, ease-out cubic as every slide.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glide {
    way: f32,
    gone: f32,
    since: Instant,
}

impl Glide {
    /// `by` more px (down is positive) from `now` on, with what is left of the way `before`. A turn the other way drops that.
    pub fn on(before: Option<Glide>, by: f32, now: Instant) -> Glide {
        let left = before.map_or(0.0, |glide| glide.way - glide.gone);
        Glide {
            way: if left * by < 0.0 { by } else { left + by },
            gone: 0.0,
            since: now,
        }
    }

    /// The px to move at `now`, since the last time.
    pub fn step(&mut self, now: Instant) -> f32 {
        let gone = if self.over(now) {
            self.way
        } else {
            let part = now.saturating_duration_since(self.since).as_secs_f32() * 1000.0 / WHEEL_MS as f32;
            self.way * (1.0 - (1.0 - part).powi(3))
        };
        gone - std::mem::replace(&mut self.gone, gone)
    }

    pub fn over(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.since) >= Duration::from_millis(WHEEL_MS)
    }
}

/// Where a viewport stands in rows of `cell` px: the first row it shows, and how many px of that are above its edge.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stand {
    pub row: u64,
    pub cut: f32,
}

/// Less than this is no part of a row, but what sums of floats leave.
const SPECK: f32 = 0.01;

impl Stand {
    /// `by` px further down, between the first row and row `last`, which is the output's end.
    pub fn moved(self, by: f32, cell: f32, last: u64) -> Stand {
        let px = self.cut + by;
        let rows = (px / cell).floor();
        let mut cut = px - rows * cell;
        let mut row = i64::try_from(self.row).unwrap_or(i64::MAX).saturating_add(rows as i64);
        if cell - cut < SPECK {
            (row, cut) = (row.saturating_add(1), 0.0);
        } else if cut < SPECK {
            cut = 0.0;
        }
        match u64::try_from(row) {
            Err(_) => Stand::default(),
            Ok(row) if row >= last => Stand { row: last, cut: 0.0 },
            Ok(row) => Stand { row, cut },
        }
    }

    /// The whole row this is at but for half a px, which the frames of a glide may leave.
    pub fn settled(self, cell: f32, last: u64) -> Stand {
        match self.cut {
            cut if cut < 0.5 => Stand { cut: 0.0, ..self },
            cut if cell - cut < 0.5 => self.moved(cell - cut, cell, last),
            _ => self,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CELL: f32 = 18.0;

    #[test]
    fn a_stand_moves_by_pixels_between_the_ends() {
        let at = |row, cut| Stand { row, cut };
        for (from, by, to) in [
            (at(5, 0.0), 7.0, at(5, 7.0)),
            (at(5, 7.0), -7.0, at(5, 0.0)),
            (at(5, 0.0), -1.0, at(4, 17.0)),
            (at(5, 17.0), 1.0, at(6, 0.0)),
            (at(5, 4.0), 40.0, at(7, 8.0)),
            // Both ends, and a wheel that turns on there.
            (at(0, 3.0), -4.0, at(0, 0.0)),
            (at(9, 17.0), 5.0, at(10, 0.0)),
            (at(10, 0.0), 500.0, at(10, 0.0)),
            (at(3, 0.0), -5000.0, at(0, 0.0)),
            // What adding thirds leaves is a whole row.
            (at(5, 17.995), 0.0, at(6, 0.0)),
            (at(5, 0.005), 0.0, at(5, 0.0)),
        ] {
            assert_eq!(from.moved(by, CELL, 10), to, "{from:?} {by}");
        }
        for (from, to) in [
            (at(5, 0.4), at(5, 0.0)),
            (at(5, 17.6), at(6, 0.0)),
            (at(9, 17.6), at(10, 0.0)),
            (at(5, 0.5), at(5, 0.5)),
            (at(5, 17.5), at(5, 17.5)),
        ] {
            assert_eq!(from.settled(CELL, 10), to, "{from:?}");
        }
    }

    #[test]
    fn a_glide_goes_its_whole_way_and_a_second_turn_adds_to_it() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut glide = Glide::on(None, 54.0, start);
        let first = glide.step(at(40));
        assert!(first > 18.0 && first < 54.0, "{first}");
        let second = glide.step(at(80));
        assert!(second > 0.0 && second < first, "it slows down: {second}");
        assert!(!glide.over(at(119)) && glide.over(at(WHEEL_MS)));
        assert!((first + second + glide.step(at(120)) - 54.0).abs() < 1e-3);
        assert_eq!(glide.step(at(500)), 0.0);

        let mut glide = Glide::on(None, 54.0, start);
        let gone = glide.step(at(40));
        let mut on = Glide::on(Some(glide), 54.0, at(40));
        assert!((gone + on.step(at(200)) - 108.0).abs() < 1e-3);
        // Back at once, not after the rest of the way.
        let mut back = Glide::on(Some(glide), -54.0, at(40));
        assert!((back.step(at(200)) + 54.0).abs() < 1e-3);
    }

    #[test]
    fn the_time_equals_ui_spec() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
        let spec: toml::Table = toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        assert_eq!(spec["motion"]["wheel_glide_ms"].as_integer(), Some(WHEEL_MS as i64));
    }
}
