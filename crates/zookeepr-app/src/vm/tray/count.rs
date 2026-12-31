//! The number of agents that need the user, on the taskbar's button (AC-TRAY-34): a disc in the colour the state has on
//! the rail and on the tray icon, with the rail's number (`1` to `9`, then `9+`) cut into it in black. Windows takes an
//! icon and no text there, so the figures are drawn here, as strokes: they are sharp at every size a taskbar has.

use std::f32::consts::PI;

use super::icon::DOT_RGB;
use crate::vm::rail::badge_text;

type Point = (f32, f32);

/// The height of the figures and the width of their strokes, in the disc's diameter; `9+` is smaller, to fit.
const HEIGHT: (f32, f32) = (0.60, 0.46);
const STROKE: (f32, f32) = (0.125, 0.105);
/// The width of a figure and the gap between two, in their height.
const WIDTH: f32 = 0.6;
const BETWEEN: f32 = 0.24;

/// A square icon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Badge {
    pub side: usize,
    /// BGRA rows top to bottom, not premultiplied: the bitmap `CreateIconIndirect` takes.
    pub bgra: Vec<u8>,
}

/// Points of the ellipse around `centre`, from the angle `from` to `to` in half turns, 0 at the right, going down.
fn arc(centre: Point, radius: Point, from: f32, to: f32) -> Vec<Point> {
    let at = |step: u8| {
        let angle = (from + (to - from) * f32::from(step) / 16.0) * PI;
        (centre.0 + radius.0 * angle.cos(), centre.1 + radius.1 * angle.sin())
    };
    (0..=16).map(at).collect()
}

/// The strokes of `figure` in a box [`WIDTH`] wide and 1 high.
fn strokes(figure: char) -> Vec<Vec<Point>> {
    let half = WIDTH / 2.0;
    let six = || {
        vec![
            arc((half, 0.69), (half, 0.31), 0.0, 2.0),
            vec![(0.01, 0.62), (0.14, 0.32), (0.4, 0.0)],
        ]
    };
    let end = |mut stroke: Vec<Point>, last: &[Point]| {
        stroke.extend_from_slice(last);
        stroke
    };
    match figure {
        '1' => vec![vec![(0.08, 0.2), (0.36, 0.0), (0.36, 1.0)]],
        '2' => vec![end(
            arc((half, 0.28), (0.28, 0.28), -0.95, 0.2),
            &[(0.0, 1.0), (WIDTH, 1.0)],
        )],
        '3' => vec![
            arc((0.28, 0.25), (0.27, 0.25), -0.85, 0.5),
            arc((0.28, 0.74), (0.31, 0.26), -0.5, 0.85),
        ],
        '4' => vec![vec![(0.44, 1.0), (0.44, 0.0), (0.0, 0.7), (WIDTH, 0.7)]],
        '5' => vec![end(
            vec![(0.54, 0.0), (0.09, 0.0), (0.05, 0.44)],
            &arc((0.27, 0.67), (0.32, 0.33), -0.72, 0.82),
        )],
        '6' => six(),
        '7' => vec![vec![(0.0, 0.0), (WIDTH, 0.0), (0.2, 1.0)]],
        '8' => vec![
            arc((half, 0.24), (0.25, 0.24), 0.0, 2.0),
            arc((half, 0.74), (half, 0.26), 0.0, 2.0),
        ],
        // A six on its head.
        '9' => {
            let turn = |stroke: Vec<Point>| stroke.into_iter().map(|(x, y)| (WIDTH - x, 1.0 - y)).collect();
            six().into_iter().map(turn).collect()
        }
        _ => vec![vec![(half, 0.3), (half, 0.9)], vec![(0.0, 0.6), (WIDTH, 0.6)]],
    }
}

/// How far `p` is from the line between `a` and `b`.
fn distance(p: Point, (a, b): (Point, Point)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let along = ((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy).max(f32::EPSILON);
    let along = along.clamp(0.0, 1.0);
    (p.0 - a.0 - along * dx).hypot(p.1 - a.1 - along * dy)
}

/// The icon for `count` agents in a place `side` px wide; `None` when nobody waits.
pub fn badge(count: u32, side: usize) -> Option<Badge> {
    let text = badge_text(count)?;
    let size = side as f32;
    let figures = text.chars().count() as f32;
    let (height, stroke) = if figures > 1.0 {
        (HEIGHT.1, STROKE.1)
    } else {
        (HEIGHT.0, STROKE.0)
    };
    let (height, stroke) = (height * size, stroke * size);
    let wide = (figures * WIDTH + (figures - 1.0) * BETWEEN) * height;
    // On whole pixels, so that straight strokes are not blurred over two.
    let top = ((size - height - stroke) / 2.0).round() + stroke / 2.0;
    let left = ((size - wide - stroke) / 2.0).round() + stroke / 2.0;
    let mut lines = Vec::new();
    for (at, figure) in text.chars().enumerate() {
        let left = left + at as f32 * (WIDTH + BETWEEN) * height;
        let place = |(x, y): Point| (left + x * height, top + y * height);
        for points in strokes(figure) {
            lines.extend(points.windows(2).map(|line| (place(line[0]), place(line[1]))));
        }
    }
    let mut bgra = Vec::with_capacity(side * side * 4);
    for at in 0..side * side {
        let p = ((at % side) as f32 + 0.5, (at / side) as f32 + 0.5);
        // How much of the pixel lies within `reach` of what is `away` from its middle.
        let within = |away: f32, reach: f32| (reach - away + 0.5).clamp(0.0, 1.0);
        let disc = within((p.0 - size / 2.0).hypot(p.1 - size / 2.0), size / 2.0);
        let away = lines.iter().map(|line| distance(p, *line)).fold(f32::MAX, f32::min);
        let light = 1.0 - within(away, stroke / 2.0);
        let [r, g, b] = DOT_RGB.map(|c| (f32::from(c) * light).round() as u8);
        bgra.extend([b, g, r, (disc * 255.0).round() as u8]);
    }
    Some(Badge { side, bgra })
}

/// `copy.taskbar_waiting`: what a screen reader says for it.
pub fn description(count: u32) -> String {
    match count {
        1 => "1 agent waits for you".to_owned(),
        n => format!("{n} agents wait for you"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `#` the disc, `o` the figures, `.` clear, `+` in between.
    fn drawn(badge: &Badge) -> Vec<String> {
        let pixel = |p: &[u8]| match (p[3], p[2]) {
            (0..64, _) => '.',
            (64..192, _) => '+',
            (_, 0..100) => 'o',
            (_, 180..) => '#',
            _ => '+',
        };
        let rows = badge.bgra.chunks(badge.side * 4);
        rows.map(|row| row.chunks(4).map(pixel).collect()).collect()
    }

    /// AC-TRAY-34: nobody waits, no icon; each number up to nine has its own, and then all have one.
    #[test]
    fn each_number_has_its_icon() {
        assert_eq!(badge(0, 16), None);
        for side in [16, 20, 24, 28, 32, 40] {
            let icons: Vec<Badge> = (1..=10).map(|count| badge(count, side).expect("an icon")).collect();
            for (at, icon) in icons.iter().enumerate() {
                assert_eq!((icon.side, icon.bgra.len()), (side, side * side * 4));
                for other in &icons[at + 1..] {
                    // Told apart: several pixels are clearly another colour.
                    let apart = icon.bgra.iter().zip(&other.bgra).filter(|(a, b)| a.abs_diff(**b) > 120);
                    assert!(apart.count() >= 6, "{} and another at {side}", at + 1);
                }
                let rows = drawn(icon);
                assert!(rows.iter().all(|row| row.contains('#')), "{rows:#?}");
                let figures: usize = rows.iter().map(|row| row.matches('o').count()).sum();
                assert!(figures > side, "{} at {side}: {rows:#?}", at + 1);
                // The figures keep off the edge of the disc.
                assert!(!rows[0].contains('o') && !rows[side - 1].contains('o'));
                assert!(rows.iter().all(|row| !row.starts_with('o') && !row.ends_with('o')));
            }
            assert_eq!(badge(400, side).as_ref(), icons.last());
        }
    }

    /// AC-TRAY-34: the colour of an agent that asks, whole in the middle of the disc and clear in its corners.
    #[test]
    fn it_is_a_disc_in_the_colour_of_an_agent_that_asks() {
        let icon = badge(1, 32).expect("an icon");
        let at = |x: usize, y: usize| &icon.bgra[(y * 32 + x) * 4..][..4];
        assert_eq!(at(4, 16), [DOT_RGB[2], DOT_RGB[1], DOT_RGB[0], 0xff]);
        for (x, y) in [(0, 0), (31, 0), (0, 31), (31, 31)] {
            assert_eq!(at(x, y)[3], 0);
        }
        // The stem of the 1.
        assert_eq!(at(17, 16), [0, 0, 0, 0xff]);
    }

    #[test]
    fn it_says_how_many() {
        assert_eq!(description(1), "1 agent waits for you");
        assert_eq!(description(12), "12 agents wait for you");
    }
}
