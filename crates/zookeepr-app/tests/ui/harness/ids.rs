//! Element ids (TEST-PLAN §2.6) and the `layout` method (§3.3): `bounds_of`, `center_of`, `ids_matching` and
//! bounds assertions against `[metrics]` with `limits.layout_tolerance_px`.

use std::collections::BTreeMap;

use gpui::{Bounds, Pixels};
use zookeepr_app::ui::test_ids::{UiIconRecord, UiIdRecord};

use super::{render::Shot, spec::Spec};

/// A logical-pixel rectangle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub fn center(&self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    pub fn contains(&self, other: &Rect) -> bool {
        other.x >= self.x && other.y >= self.y && other.right() <= self.right() && other.bottom() <= self.bottom()
    }

    pub fn contains_point(&self, (x, y): (f32, f32)) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    /// Shrinks every edge by `by`.
    pub fn inset(&self, by: f32) -> Rect {
        Rect {
            x: self.x + by,
            y: self.y + by,
            w: (self.w - 2.0 * by).max(0.0),
            h: (self.h - 2.0 * by).max(0.0),
        }
    }
}

impl From<Bounds<Pixels>> for Rect {
    fn from(of: Bounds<Pixels>) -> Rect {
        Rect {
            x: f32::from(of.origin.x),
            y: f32::from(of.origin.y),
            w: f32::from(of.size.width),
            h: f32::from(of.size.height),
        }
    }
}

/// One element id in a captured frame.
#[derive(Clone, Debug, PartialEq)]
pub struct IdBox {
    pub id: String,
    pub bounds: Rect,
    /// The part of them that nothing around it clips.
    pub seen: Rect,
    /// Prepaint order (z-order proxy: later paints over earlier).
    pub order: usize,
    pub visible: bool,
    /// The element holds keyboard focus (recorded by `ui_focus_id`).
    pub focused: bool,
    /// The element has a click listener.
    pub click: bool,
    /// A screen reader hears that it is disabled.
    pub disabled: bool,
}

/// Grammar check: `<region>.<part>[.<sub>…][:<key>]`, lower-case ASCII before the first `:`; the key is free.
pub fn valid_id(id: &str) -> bool {
    let (path, key) = match id.split_once(':') {
        Some((path, key)) => (path, Some(key)),
        None => (id, None),
    };
    let parts_ok = !path.is_empty()
        && path.split('.').all(|part| {
            !part.is_empty()
                && part
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        });
    parts_ok && key.is_none_or(|key| !key.is_empty())
}

impl IdBox {
    /// Converts recorded ids, failing the frame on a malformed or duplicate id.
    pub fn from_records(scenario: &str, records: Vec<UiIdRecord>) -> Vec<IdBox> {
        let mut seen = BTreeMap::new();
        for record in &records {
            assert!(valid_id(&record.id), "{scenario}: malformed ui id {:?}", record.id);
            *seen.entry(record.id.to_string()).or_insert(0usize) += 1;
        }
        let duplicates: Vec<_> = seen.into_iter().filter(|(_, n)| *n > 1).collect();
        assert!(
            duplicates.is_empty(),
            "{scenario}: duplicate ui ids in one frame: {duplicates:?}"
        );
        records
            .into_iter()
            .map(|r| IdBox {
                id: r.id.to_string(),
                bounds: r.bounds.into(),
                seen: r.seen.into(),
                order: r.order,
                visible: r.visible,
                focused: r.focused,
                click: r.click,
                disabled: r.disabled,
            })
            .collect()
    }
}

/// One chrome icon painted in a captured frame: its asset path (`icons/<key>.svg`, `glyph/<hex>.svg`).
#[derive(Clone, Debug, PartialEq)]
pub struct IconBox {
    pub path: String,
    pub bounds: Rect,
    pub visible: bool,
}

impl IconBox {
    pub fn from_record(r: UiIconRecord) -> IconBox {
        IconBox {
            path: r.path.to_string(),
            bounds: r.bounds.into(),
            visible: r.visible,
        }
    }
}

impl Shot {
    pub fn id(&self, id: &str) -> Option<&IdBox> {
        self.ids.iter().find(|b| b.id == id)
    }

    /// The visible icons with asset `path` painted inside `within` (logical px).
    pub fn icons_in(&self, path: &str, within: Rect) -> Vec<&IconBox> {
        self.icons
            .iter()
            .filter(|i| i.visible && i.path == path && within.contains(&i.bounds))
            .collect()
    }

    /// Logical bounds of a visible id; panics with the known ids when absent.
    pub fn bounds_of(&self, id: &str) -> Rect {
        self.shown(id).bounds
    }

    /// Where the pointer reaches `id`: the middle of what is in sight of it. A tab half beyond the strip's end has its own
    /// middle under what stands beside the strip.
    pub fn aim_at(&self, id: &str) -> (f32, f32) {
        let at = self.shown(id).seen.center();
        let over = self.ids_matching("tabs.more.");
        let over = over
            .iter()
            .find(|b| id.starts_with("tabs.tab") && b.visible && b.bounds.contains_point(at));
        if let Some(over) = over {
            panic!("{}: {id} lies under {}", self.scenario, over.id);
        }
        at
    }

    fn shown(&self, id: &str) -> &IdBox {
        match self.id(id) {
            Some(b) if b.visible => b,
            Some(_) => panic!("{}: {id} is recorded but not visible", self.scenario),
            None => panic!(
                "{}: no element {id}; ids: {:?}",
                self.scenario,
                self.ids.iter().map(|b| &b.id).collect::<Vec<_>>()
            ),
        }
    }

    pub fn center_of(&self, id: &str) -> (f32, f32) {
        self.bounds_of(id).center()
    }

    /// Ids starting with `prefix`, in paint order.
    pub fn ids_matching(&self, prefix: &str) -> Vec<&IdBox> {
        self.ids.iter().filter(|b| b.id.starts_with(prefix)).collect()
    }

    /// The strip's tabs (`tabs.tab:<t-id>`), left to right.
    pub fn strip_tabs(&self) -> Vec<&IdBox> {
        let mut tabs = self.ids_matching("tabs.tab:");
        tabs.sort_by(|a, b| a.bounds.x.total_cmp(&b.bounds.x));
        tabs
    }

    /// The focus stop holding keyboard focus (TEST-PLAN §3.6 `Shot.focus`); `None` when focus is elsewhere (the
    /// terminal). Fails the frame when two stops claim it.
    pub fn focus(&self) -> Option<&str> {
        let focused: Vec<&str> = self.ids.iter().filter(|b| b.focused).map(|b| b.id.as_str()).collect();
        assert!(
            focused.len() <= 1,
            "{}: several focused stops {focused:?}",
            self.scenario
        );
        focused.first().copied()
    }

    pub fn has_id(&self, id: &str) -> bool {
        self.id(id).is_some_and(|b| b.visible)
    }

    /// Layout tolerance in logical px: `layout_tolerance_px` at scale 1, one device px at other scales.
    pub fn layout_tolerance(&self) -> f32 {
        if self.scale == 1.0 {
            Spec::get().limits.layout_tolerance_px
        } else {
            1.0 / self.scale
        }
    }

    pub fn assert_width(&self, id: &str, expected: f32) {
        let got = self.bounds_of(id).w;
        assert!(
            (got - expected).abs() <= self.layout_tolerance(),
            "{}: {id} width {got} != {expected}",
            self.scenario
        );
    }

    pub fn assert_height(&self, id: &str, expected: f32) {
        let got = self.bounds_of(id).h;
        assert!(
            (got - expected).abs() <= self.layout_tolerance(),
            "{}: {id} height {got} != {expected}",
            self.scenario
        );
    }

    /// `inner` lies entirely inside `outer` (or inside the window when `outer` is `window`).
    pub fn assert_inside(&self, inner: &str, outer: &str) {
        let outer_rect = if outer == "window" {
            self.window_rect()
        } else {
            self.bounds_of(outer)
        };
        let inner_rect = self.bounds_of(inner);
        let tol = self.layout_tolerance();
        let grown = Rect {
            x: outer_rect.x - tol,
            y: outer_rect.y - tol,
            w: outer_rect.w + 2.0 * tol,
            h: outer_rect.h + 2.0 * tol,
        };
        assert!(
            grown.contains(&inner_rect),
            "{}: {inner} {inner_rect:?} not inside {outer} {outer_rect:?}",
            self.scenario
        );
    }

    /// Ids appear top to bottom in exactly this order.
    pub fn assert_vertical_order(&self, ids: &[&str]) {
        let tops: Vec<f32> = ids.iter().map(|id| self.bounds_of(id).y).collect();
        assert!(
            tops.windows(2).all(|w| w[0] < w[1]),
            "{}: {ids:?} not top-to-bottom: {tops:?}",
            self.scenario
        );
    }

    /// Two ids share a bottom edge (e.g. the tab strip and the panel head, R0).
    pub fn assert_same_bottom(&self, a: &str, b: &str) {
        let (ya, yb) = (self.bounds_of(a).bottom(), self.bounds_of(b).bottom());
        assert!(
            (ya - yb).abs() <= self.layout_tolerance(),
            "{}: {a} bottom {ya} != {b} bottom {yb}",
            self.scenario
        );
    }

    pub fn assert_absent(&self, id: &str) {
        assert!(!self.has_id(id), "{}: {id} should be absent", self.scenario);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn harness_id_grammar() {
        for ok in [
            "window.root",
            "rail.env:wsl:Ubuntu",
            "panel.tree.row:w_login",
            "tabs.ctl:min",
            "palette.row:create:feat/x",
        ] {
            assert!(valid_id(ok), "{ok}");
        }
        for bad in ["", "Window.root", "rail..env", "rail.env:", ".rail", "rail-env"] {
            assert!(!valid_id(bad), "{bad}");
        }
    }

    #[test]
    #[should_panic(expected = "duplicate ui ids")]
    fn harness_duplicate_ids_fail_the_frame() {
        let record = UiIdRecord {
            id: "window.root".into(),
            bounds: Default::default(),
            seen: Default::default(),
            order: 0,
            visible: true,
            focused: false,
            click: false,
            disabled: false,
        };
        IdBox::from_records("t", vec![record.clone(), record]);
    }

    #[test]
    fn harness_rect_geometry() {
        let r = Rect {
            x: 10.0,
            y: 20.0,
            w: 30.0,
            h: 40.0,
        };
        assert_eq!(r.center(), (25.0, 40.0));
        assert!(r.contains(&r.inset(5.0)));
        assert!(!r.inset(5.0).contains(&r));
        assert!(r.contains_point((10.0, 20.0)) && !r.contains_point((40.0, 20.0)));
    }
}
