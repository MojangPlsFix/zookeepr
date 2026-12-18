//! The terminal zoom indicator (user, 2026-12-17; DECISIONS D30a): a persistent label at the right end of the tab
//! strip while the terminal zoom is not 100 %, and a pill at the top of the terminal area for `PILL_MS` after every
//! change of the level. Texts, sizes and times are `ui-spec` values (`copy.zoom_label`, `copy.zoom_pill`,
//! `copy.tooltip_reset_zoom`, `metrics.strip.zoom_label_padding_x`, `metrics.zoom_pill`, `motion.zoom_pill_ms`).

use super::metrics::ZoomStep;

/// `motion.zoom_pill_ms`: how long the pill shows after the last change.
pub const PILL_MS: u64 = 1200;
/// `metrics.strip.zoom_label_padding_x`: the label's padding on each side.
pub const LABEL_PADDING_X: f32 = 8.0;
/// `metrics.zoom_pill.top`: the pill's distance from the top of the terminal area.
pub const PILL_TOP: f32 = 8.0;
/// `metrics.zoom_pill.padding_x` and `padding_y`.
pub const PILL_PADDING_X: f32 = 8.0;
pub const PILL_PADDING_Y: f32 = 4.0;
/// `copy.tooltip_reset_zoom`.
pub const TOOLTIP_RESET_ZOOM: &str = "Reset zoom  Ctrl+0";

/// The strip label's text (`copy.zoom_label`, `120%`) while `zoom` is not 100 %.
pub fn label(zoom: ZoomStep) -> Option<String> {
    (zoom != ZoomStep::DEFAULT).then(|| format!("{}%", zoom.percent()))
}

/// The pill's text (`copy.zoom_pill`, `Zoom 120%`).
pub fn pill_text(zoom: ZoomStep) -> String {
    format!("Zoom {}%", zoom.percent())
}

/// The level the pill shows after the terminal zoom went from `before` to `after`: the new one, or none when the
/// level did not change.
pub fn pill_after(before: ZoomStep, after: ZoomStep) -> Option<ZoomStep> {
    (before != after).then_some(after)
}

/// The label's width, whole px: padding · text · padding.
pub fn label_width(text_width: f32) -> f32 {
    (LABEL_PADDING_X + text_width + LABEL_PADDING_X).ceil()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> toml::Table {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
        toml::from_str(&std::fs::read_to_string(path).expect("read ui-spec.toml")).expect("parse ui-spec.toml")
    }

    fn table<'a>(t: &'a toml::Table, path: &str) -> &'a toml::Table {
        path.split('.')
            .try_fold(t, |t, key| t.get(key)?.as_table())
            .unwrap_or_else(|| panic!("ui-spec has no [{path}]"))
    }

    fn num(t: &toml::Table, key: &str) -> f32 {
        match &t[key] {
            toml::Value::Float(f) => *f as f32,
            toml::Value::Integer(i) => *i as f32,
            other => panic!("{key}: {other:?}"),
        }
    }

    #[test]
    fn metrics_motion_and_copy_equal_ui_spec() {
        let spec = spec();
        assert_eq!(
            num(table(&spec, "metrics.strip"), "zoom_label_padding_x"),
            LABEL_PADDING_X
        );
        let pill = table(&spec, "metrics.zoom_pill");
        assert_eq!(num(pill, "top"), PILL_TOP);
        assert_eq!(num(pill, "padding_x"), PILL_PADDING_X);
        assert_eq!(num(pill, "padding_y"), PILL_PADDING_Y);
        assert_eq!(num(table(&spec, "motion"), "zoom_pill_ms") as u64, PILL_MS);
        let copy = table(&spec, "copy");
        assert_eq!(copy["tooltip_reset_zoom"].as_str(), Some(TOOLTIP_RESET_ZOOM));
        assert_eq!(copy["zoom_label"].as_str(), Some("{percent}%"));
        assert_eq!(copy["zoom_pill"].as_str(), Some("Zoom {percent}%"));
    }

    /// The label follows the zoom table's steps and is absent at 100 %.
    #[test]
    fn the_label_shows_off_100_and_follows_the_steps() {
        assert_eq!(label(ZoomStep::DEFAULT), None);
        let texts: Vec<String> = ZoomStep::all().filter_map(label).collect();
        assert_eq!(
            texts,
            [
                "50%", "67%", "75%", "80%", "90%", "110%", "125%", "150%", "175%", "200%", "250%", "300%"
            ]
        );
        assert_eq!(pill_text(ZoomStep::new(1)), "Zoom 110%");
        assert_eq!(pill_text(ZoomStep::DEFAULT), "Zoom 100%");
    }

    #[test]
    fn the_pill_shows_the_new_level_only_when_it_changed() {
        let (a, b) = (ZoomStep::new(2), ZoomStep::new(3));
        assert_eq!(pill_after(a, b), Some(b));
        assert_eq!(pill_after(b, a), Some(a));
        assert_eq!(pill_after(a, a), None);
        assert_eq!(pill_after(a, ZoomStep::DEFAULT), Some(ZoomStep::DEFAULT));
    }

    #[test]
    fn the_label_is_padded_and_rounded_up_to_whole_px() {
        assert_eq!(label_width(30.0), 46.0);
        assert_eq!(label_width(30.2), 47.0);
    }
}
