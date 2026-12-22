//! The search's two-line tab rows (AC-PAL-25, AC-PAL-17).

use super::*;

/// AC-PAL-25 (f3-go-to-session): session rows are `row_height_two_line` tall: the status glyph slot, then the
/// `colors.muted` harness icon and the title; a `type.roles.secondary` second line; a right-aligned
/// `type.roles.time` end text.
#[test]
fn ac_pal_25_two_line_session_rows() {
    case(
        "ac_pal_25_two_line_session_rows",
        Some("AC-PAL-25"),
        "f3-go-to-session",
        "layout",
        || {
            let mut driver = Scenario::new("f3-go-to-session").open();
            let p = palette(&mut driver).expect("palette open");
            let shot = driver.capture();
            let text = driver.text_dump();
            let ids = rows(&shot);
            assert!(ids.len() >= 3, "session rows {ids:?}");
            let tol = shot.layout_tolerance();
            let (pad, gap) = (metric("row_padding_x"), metric("row_gap"));
            let (secondary, time) = (role("secondary").0, role("time").0);
            let slot_w = Spec::get().raw["status"]["lead_slot"]
                .as_integer()
                .expect("status.lead_slot") as f32;
            let mut glyphs = 0;
            for key in &ids {
                let item = p.items().iter().find(|i| i.id == key.as_str()).expect("row item");
                let Lead::Found { status, .. } = item.lead else {
                    panic!("{key}: not a session row: {:?}", item.lead)
                };
                let id = format!("palette.row:{key}");
                shot.assert_height(&id, metric("row_height_two_line"));
                let r = shot.bounds_of(&id);
                // The glyph slot leads the row, empty without a status.
                let slot = shot.bounds_of(&format!("palette.row.glyph:{key}"));
                assert!(
                    (slot.x - (r.x + pad)).abs() <= tol && (slot.w - slot_w).abs() <= tol,
                    "{key}: glyph slot {slot:?}"
                );
                glyphs += usize::from(status.is_some());
                if shot.backend.has_pixels() {
                    let icon = Rect {
                        x: slot.right() + gap,
                        y: r.y,
                        w: 14.0,
                        h: r.h / 2.0,
                    };
                    assert!(
                        has_ink(&shot, icon, Spec::get().color("muted")),
                        "{key}: muted harness icon"
                    );
                }
                let second = item.second.as_ref().unwrap_or_else(|| panic!("{key}: no second line"));
                let runs: Vec<_> = text
                    .text_runs()
                    .filter(|run| run.line == second.text.as_ref())
                    .collect();
                assert!(!runs.is_empty(), "{key}: second line {:?} not painted", second.text);
                for run in runs.iter().filter(|run| run.family != "JetBrains Mono") {
                    assert_eq!(run.size, secondary, "{key}: second line run {:?}", run.text);
                }
                // The time since the agent's status changed, or since a shell's last activity.
                let end_text = item
                    .end
                    .as_deref()
                    .unwrap_or_else(|| panic!("{key}: a row without its time"));
                let end = shot.bounds_of(&format!("palette.row.end:{key}"));
                assert!(
                    (r.right() - pad - end.right()).abs() <= tol + 0.5,
                    "{key}: end text right-aligned"
                );
                assert!(
                    text.text_runs().any(|run| run.line == end_text && run.size == time),
                    "{key}: end text {end_text:?} at type.roles.time"
                );
            }
            assert!(glyphs >= 2, "status glyphs in {ids:?}");
        },
    );
}

/// AC-PAL-17 (f3-go-to-session): the second line of every session row, the agent's message after its place, is
/// `colors.muted` with no hue; only the characters the query matched (`plan`) are brighter (`fg_strong`, R4). A row
/// without a match in its second line holds the row's background and `muted`, and nothing else.
#[test]
fn ac_pal_17_session_second_lines_are_muted_without_hue() {
    case(
        "ac_pal_17_session_second_lines_are_muted_without_hue",
        Some("AC-PAL-17"),
        "f3-go-to-session",
        "scan",
        || {
            let mut driver = Scenario::new("f3-go-to-session").open();
            let p = palette(&mut driver).expect("palette open");
            let shot = driver.capture();
            if !shot.backend.has_pixels() {
                return zookeepr_testkit::skip_without("pixels", "the backend draws no pixels");
            }
            let spec = Spec::get();
            let (muted, strong) = (spec.color("muted"), spec.color("fg_strong"));
            let (pad, gap) = (metric("row_padding_x"), metric("row_gap"));
            let slot_w = spec.raw["status"]["lead_slot"].as_integer().expect("status.lead_slot") as f32;
            let icon_w = 14.0;
            let ids = rows(&shot);
            assert!(ids.len() >= 3, "session rows {ids:?}");
            let (mut matched, mut plain) = (0, 0);
            for key in &ids {
                let item = p.items().iter().find(|i| i.id == key.as_str()).expect("row item");
                let second = item.second.as_ref().unwrap_or_else(|| panic!("{key}: no second line"));
                let r = shot.bounds_of(&format!("palette.row:{key}"));
                let end_x = shot
                    .id(&format!("palette.row.end:{key}"))
                    .map_or(r.right() - pad, |end| end.bounds.x);
                let text_x = r.x + pad + slot_w + gap + icon_w + gap;
                // The lower half of the row, between the icon column and the end text.
                let region = Rect {
                    x: text_x,
                    y: r.y + r.h / 2.0,
                    w: end_x - gap - text_x,
                    h: r.h / 2.0 - 1.0,
                };
                let (px, py) = shot.device_point((r.x + 2.0, r.y + 2.0));
                let row_bg = shot.pixel(px, py);
                shot.no_hue(Some(region), &[]);
                assert!(
                    has_ink(&shot, region, muted),
                    "{key}: second line {:?} is painted in muted",
                    second.text
                );
                if second.text.to_lowercase().contains("plan") {
                    matched += 1;
                    shot.scan_region(Some(region), &[row_bg, muted, strong], &[]);
                } else {
                    plain += 1;
                    shot.scan_region(Some(region), &[row_bg, muted], &[]);
                }
            }
            assert!(matched >= 1 && plain >= 1, "matched {matched}, plain {plain}: {ids:?}");
        },
    );
}
