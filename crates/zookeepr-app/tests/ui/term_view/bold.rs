//! Bold text in the terminal (AC-TERM-27).

use zookeepr_app::vm::keymap::Keymap;

use super::{SMALL, Term, cells};
use crate::harness::{case, render::Shot};

/// The light of the cells `from..to` of `row`, over all their pixels.
fn light(t: &mut Term, shot: &Shot, (from, to): (usize, usize), row: usize) -> u64 {
    let (x0, y0, x1, y1) = cells(t, shot, (from, to), row);
    let points = (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y)));
    points
        .map(|(x, y)| shot.pixel(x, y).0.iter().map(|c| u64::from(*c)).sum::<u64>())
        .sum()
}

/// Bold and bold italic text has more ink than the same text in the regular faces, and what follows it stands where it
/// stood: the columns stay.
#[test]
fn ac_term_27_bold_text_is_bolder_and_as_wide() {
    case(
        "ac_term_27_bold_text_is_bolder_and_as_wide",
        Some("AC-TERM-27"),
        "term-view",
        "probe",
        || {
            for scale in [1.0, 1.5] {
                let mut t = Term::open(scale, SMALL, Keymap::defaults(), false);
                let rows = ["0", "1", "3", "1;3"].map(|sgr| format!("\x1b[{sgr}mErrorwmi\x1b[0m|"));
                t.feed(&format!("\x1b[?25l{}", rows.join("\r\n")));
                let shot = t.driver.capture();
                if !shot.backend.has_pixels() {
                    return zookeepr_testkit::skip_without("pixels", "the backend draws no pixels");
                }
                for (regular, bold) in [(0, 1), (2, 3)] {
                    let thin = light(&mut t, &shot, (0, 8), regular);
                    let thick = light(&mut t, &shot, (0, 8), bold);
                    assert!(
                        thick * 100 > thin * 112,
                        "@{scale} row {bold}: {thick} of light, the regular face has {thin}"
                    );
                    let after = [regular, bold].map(|row| light(&mut t, &shot, (8, 9), row));
                    assert_eq!(after[0], after[1], "@{scale} row {bold}: what follows moved");
                }
            }
        },
    );
}
