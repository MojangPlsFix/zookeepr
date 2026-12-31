//! Status glyphs as drawn (M3.U10): their boxes in their slots (AC-STAT-02), colour only on the glyph
//! (AC-STAT-03), the blocked `!`'s weight (AC-STAT-04), and status that never rests on colour alone (AC-A11Y-07).

use std::{cell::Cell, rc::Rc, time::Duration};

use gpui::{
    AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _, Render, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestAppContext, Window, div,
};
use zookeepr_app::{
    ui::{status, test_ids::ui_id, theme},
    vm::{
        status::{name, tooltip},
        tabs::TabStatus,
    },
};

use crate::harness::{
    Backend, Scenario, Spec,
    a11y::A11yTree,
    case,
    fake_core::real_id,
    probe::iou,
    render::{Driver, Shot, new_context},
    scan::hued,
    scenario::Fixture,
    spec::Rgb,
};

/// `status.glyph_box`, `status.lead_slot`.
fn status_metric(name: &str) -> f32 {
    Spec::get().raw["status"][name]
        .as_integer()
        .unwrap_or_else(|| panic!("status.{name}")) as f32
}

/// Every status glyph box of a frame, by id prefix.
const GLYPHS: [&str; 5] = [
    "panel.tree.row.glyph:",
    "tabs.tab.glyph:",
    "panel.attention.row.glyph:",
    "panel.agents.row.glyph:",
    "palette.row.status:",
];

pub(crate) fn glyph_ids(shot: &Shot) -> Vec<String> {
    GLYPHS
        .iter()
        .flat_map(|prefix| shot.ids_matching(prefix))
        .map(|b| b.id.clone())
        .collect()
}

fn assert_box(shot: &Shot, id: &str, size: f32) {
    let b = shot.bounds_of(id);
    let tol = shot.layout_tolerance();
    assert!(
        (b.w - size).abs() <= tol && (b.h - size).abs() <= tol,
        "{id}: {}×{} is not a {size} px box",
        b.w,
        b.h
    );
}

fn assert_centred(shot: &Shot, inner: &str, outer: &str) {
    let (i, o) = (shot.bounds_of(inner).center(), shot.bounds_of(outer).center());
    let tol = shot.layout_tolerance();
    assert!(
        (i.0 - o.0).abs() <= tol && (i.1 - o.1).abs() <= tol,
        "{inner} is not centred in {outer}: {i:?} vs {o:?}"
    );
}

/// AC-STAT-02: each glyph is a `status.glyph_box` box centred in its `status.lead_slot` slot; a row without a
/// status keeps the empty slot, so its name starts where its neighbours' do. The tree, the strip, Attention and
/// Agents.
#[test]
fn ac_stat_02_a_glyphs_sit_centred_in_their_lead_slots() {
    case(
        "ac_stat_02_a_glyphs_sit_centred_in_their_lead_slots",
        Some("AC-STAT-02"),
        "s-all-statuses",
        "layout",
        || {
            let (glyph_box, slot) = (status_metric("glyph_box"), status_metric("lead_slot"));
            let shot = Scenario::new("s-all-statuses").render();
            let tol = shot.layout_tolerance();
            for row in ["panel.tree.row", "panel.attention.row", "panel.agents.row"] {
                let glyphs = shot.ids_matching(&format!("{row}.glyph:"));
                assert!(!glyphs.is_empty(), "no {row} glyph in s-all-statuses");
                for g in glyphs {
                    let key = g.id.split_once(':').map(|(_, k)| k).unwrap_or_default();
                    let lead = format!("{row}.lead:{key}");
                    assert_box(&shot, &g.id, glyph_box);
                    assert_box(&shot, &lead, slot);
                    assert_centred(&shot, &g.id, &lead);
                }
            }
            // The tab strip has no slot: its glyph is the same box, centred on the tab's line.
            // Only the drawn ones: on Windows the caption buttons narrow the strip, which scrolls the last tabs out.
            let tabs: Vec<_> = shot
                .ids_matching("tabs.tab.glyph:")
                .into_iter()
                .filter(|g| g.visible)
                .collect();
            assert!(!tabs.is_empty(), "no tab glyph in s-all-statuses");
            for g in tabs {
                let key = g.id.split_once(':').map(|(_, k)| k).unwrap_or_default();
                assert_box(&shot, &g.id, glyph_box);
                let (glyph, tab) = (shot.bounds_of(&g.id), shot.bounds_of(&format!("tabs.tab:{key}")));
                assert!(
                    (glyph.center().1 - tab.center().1).abs() <= tol,
                    "{}: the glyph is off the tab's centre line",
                    g.id
                );
            }
            // Tree rows with and without a glyph start their names at the same offset from their lead slots.
            let with: Vec<String> = shot
                .ids_matching("panel.tree.row.glyph:")
                .iter()
                .map(|g| g.id.replace(".glyph:", ".lead:"))
                .collect();
            let offset = |lead: &str| {
                let key = lead.split_once(':').map(|(_, k)| k).unwrap_or_default();
                shot.bounds_of(&format!("panel.tree.row.name:{key}")).x - shot.bounds_of(lead).x
            };
            let worktrees = shot.ids_matching("panel.tree.row.lead:w_");
            let without: Vec<String> = worktrees
                .iter()
                .map(|l| l.id.clone())
                .filter(|l| !with.contains(l))
                .collect();
            assert!(
                !with.is_empty() && !without.is_empty(),
                "worktree rows with and without a status"
            );
            let expect = offset(&with[0]);
            for lead in with.iter().chain(&without) {
                assert!(
                    (offset(lead) - expect).abs() <= tol,
                    "{lead}: the name starts {} px after the slot, not {expect}",
                    offset(lead)
                );
            }
        },
    );
}

/// AC-STAT-02 in the search: the slot leads every row, empty for a shell, and the glyph is centred in it.
#[test]
fn ac_stat_02_b_session_rows_keep_the_slot_empty_without_a_status() {
    case(
        "ac_stat_02_b_session_rows_keep_the_slot_empty_without_a_status",
        Some("AC-STAT-02"),
        "f3-go-to-session",
        "layout",
        || {
            let (glyph_box, slot) = (status_metric("glyph_box"), status_metric("lead_slot"));
            let shot = Scenario::new("f3-go-to-session").render();
            let tol = shot.layout_tolerance();
            let slots = shot.ids_matching("palette.row.glyph:");
            let mut shown = 0;
            let mut x = None;
            for s in &slots {
                let key = s.id.split_once(':').map(|(_, k)| k).unwrap_or_default();
                assert_box(&shot, &s.id, slot);
                let (slot_box, row) = (shot.bounds_of(&s.id), shot.bounds_of(&format!("palette.row:{key}")));
                let at = slot_box.x - row.x;
                assert!((at - *x.get_or_insert(at)).abs() <= tol, "{}: the slot moved", s.id);
                let glyph = format!("palette.row.status:{key}");
                if shot.has_id(&glyph) {
                    shown += 1;
                    assert_box(&shot, &glyph, glyph_box);
                    assert_centred(&shot, &glyph, &s.id);
                }
            }
            assert!(shown >= 2, "{shown} status glyphs among {} session rows", slots.len());
            assert!(shown < slots.len(), "a session row without a status keeps its slot");
        },
    );
}

/// AC-STAT-03: colour stays on the glyph: in the tree, the tab strip, Attention, Agents and the search no pixel
/// outside the glyph boxes (and the tinted project icons, D31) has a hue, text or background.
#[test]
fn ac_stat_03_only_the_glyph_carries_colour() {
    case(
        "ac_stat_03_only_the_glyph_carries_colour",
        Some("AC-STAT-03"),
        "c3-main, f3-go-to-session",
        "scan",
        || {
            for (scenario, regions) in [
                ("c3-main", &["panel", "tabs"][..]),
                ("f3-go-to-session", &["panel", "tabs", "palette"][..]),
            ] {
                let shot = Scenario::new(scenario).render();
                let glyphs = glyph_ids(&shot);
                assert!(!glyphs.is_empty(), "{scenario}: no status glyph");
                // Hued by design: the status glyphs, a swatch-tinted project or group icon (AC-TREE-08; its glyph
                // overhangs its box by a pixel), a collapsed project's blocked count (AC-TREE-21), the changed lines in
                // the strip and git's counters (AC-TREE-28, AC-TREE-30).
                let mut exempt: Vec<_> = glyphs.iter().map(|id| shot.device_rect(shot.bounds_of(id))).collect();
                for prefix in [
                    "panel.tree.row.icon:",
                    "panel.tree.row.count:",
                    "panel.tree.row.git:",
                    "tabs.files",
                ] {
                    exempt.extend(
                        shot.ids_matching(prefix)
                            .iter()
                            .map(|b| shot.device_rect(b.bounds.inset(-2.0))),
                    );
                }
                let chroma = Spec::get().limits.chroma_neutral_max;
                for region in regions {
                    let rect = shot.device_rect(shot.bounds_of(region));
                    let hits = hued(shot.pixels(), rect, &exempt, chroma);
                    assert!(
                        hits.is_empty(),
                        "{scenario}: {region} has hued pixels outside the glyph boxes: {:?}",
                        &hits[..hits.len().min(20)]
                    );
                }
            }
        },
    );
}

/// AC-STAT-04: the blocked `!` is shaped at `status.blocked.weight`, never 600 or 700.
#[test]
fn ac_stat_04_the_blocked_mark_is_regular_weight() {
    case(
        "ac_stat_04_the_blocked_mark_is_regular_weight",
        Some("AC-STAT-04"),
        "s-all-statuses",
        "text",
        || {
            let shot = Scenario::new("s-all-statuses").render();
            let weight = Spec::get().raw["status"]["blocked"]["weight"]
                .as_integer()
                .expect("status.blocked.weight") as u16;
            let marks: Vec<_> = shot.text().text_runs().filter(|run| run.text == "!").collect();
            assert!(!marks.is_empty(), "no `!` in {:?}", shot.text().strings());
            for mark in marks {
                assert_eq!(mark.weight(), weight, "the `!` run {mark:?}");
                assert!(![600, 700].contains(&mark.weight()), "the `!` run {mark:?}");
            }
        },
    );
}

/// The luminance mask of glyph box `id`: pixels whose grey differs from the box's corner (its background) by more
/// than 40 of 255 (colour dropped).
fn grey_ink(shot: &Shot, id: &str) -> Vec<bool> {
    let (x0, y0, x1, y1) = shot.device_rect(shot.bounds_of(id));
    let image = shot.pixels();
    let grey = |x, y| {
        let [r, g, b] = Rgb::from_pixel(image.get_pixel(x, y)).0.map(f32::from);
        0.299 * r + 0.587 * g + 0.114 * b
    };
    let bg = grey(x0, y0);
    (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .map(|(x, y)| (grey(x, y) - bg).abs() > 40.0)
        .collect()
}

/// Pairwise: no two masks overlap by 80 % or more (intersection over union).
fn assert_distinct(glyphs: &[(&str, Vec<bool>)]) {
    for (name, mask) in glyphs {
        assert!(mask.iter().any(|ink| *ink), "{name}: no ink");
    }
    for (i, (a, ma)) in glyphs.iter().enumerate() {
        for (b, mb) in &glyphs[i + 1..] {
            let overlap = iou(ma, mb);
            assert!(
                overlap < 0.8,
                "{a} and {b} overlap by {:.0} % in greyscale",
                overlap * 100.0
            );
        }
    }
}

/// The six glyphs on the app's background, as `Glyphs` draws them, in their own window.
fn glyph_scene() -> Driver {
    let (mut cx, missing) = new_context(Backend::selected());
    let notifies = Rc::new(Cell::new(0));
    let window = Driver::open_view(&mut cx, SCENE, notifies.clone(), |_, cx| cx.new(|_| Glyphs));
    let fixture = Fixture {
        id: "status-glyphs".into(),
        available: "M3".into(),
        base: None,
        scene: "status-glyphs".into(),
        size: Some([SCENE.0, SCENE.1]),
        scales: vec![1.0],
        clock: String::new(),
        config: String::new(),
        step: Vec::new(),
    };
    Driver::from_parts(cx, window, Backend::selected(), &fixture, 1.0, SCENE, missing, notifies)
}

/// AC-A11Y-07 (probe): in greyscale the six glyphs are pairwise distinct (their ink masks overlap by less than
/// 80 %), in the strip of `s-all-statuses` and on their own; each glyph's tooltip names its state.
#[test]
fn ac_a11y_07_glyphs_differ_without_colour_and_hover_to_their_names() {
    case(
        "ac_a11y_07_glyphs_differ_without_colour_and_hover_to_their_names",
        Some("AC-A11Y-07"),
        "s-all-statuses",
        "probe",
        || {
            // The six display states on their own (the resuming one needs the core's own resume state, which
            // FakeCore cannot hold).
            let mut scene = glyph_scene();
            let shot = scene.capture();
            let masks: Vec<(&str, Vec<bool>)> = STATES
                .iter()
                .map(|s| (name(*s), grey_ink(&shot, &format!("glyph:{}", name(*s)))))
                .collect();
            assert_distinct(&masks);
            // The current worktree's strip holds an agent tab for five of them.
            let base = "base-c3~s-all-statuses";
            let tabs = [
                ("t_update_ui_plan", "Waits for you"),
                ("t_s_working", "Working"),
                ("t_s_done", "Done"),
                ("t_s_idle", "Idle"),
                ("t_s_error", "Error"),
            ];
            // Wide enough that the eight tabs fit beside the caption buttons (the fixtures' custom titlebar): at
            // 1280 px the strip overflows and scrolls (AC-TABS-22), which would hide some of the probed glyphs.
            let mut d = Scenario::new("s-all-statuses").size(1600.0, 800.0).open();
            let shot = d.capture();
            let ids: Vec<String> = tabs
                .iter()
                .map(|(t, _)| format!("tabs.tab.glyph:{}", real_id(base, t)))
                .collect();
            let masks: Vec<(&str, Vec<bool>)> = tabs
                .iter()
                .zip(&ids)
                .map(|((_, name), id)| (*name, grey_ink(&shot, id)))
                .collect();
            assert_distinct(&masks);
            // The tooltip names the state, whatever the glyph's colour. (GPUI shapes an identical line once per
            // frame: a name some other element already paints cannot be told from the tooltip's.)
            let before = d.text_dump().strings();
            for ((_, name), id) in tabs.iter().zip(&ids) {
                // Off the previous glyph first: a tooltip waits for the pointer to settle on a new target.
                d.hover("rail");
                d.advance(Duration::from_millis(600));
                d.capture();
                // A hovered tab shows its close button inside its width, which can move the glyph: settle there.
                d.hover(&id.replace("tabs.tab.glyph:", "tabs.tab:"));
                d.capture();
                d.hover(id);
                d.advance(Duration::from_millis(600));
                let shot = d.capture();
                assert!(shot.has_id("tooltip"), "{id} ({name}): no tooltip");
                let lines = d.text_dump().strings();
                assert!(
                    before.iter().any(|l| l == name) || lines.iter().any(|l| l == name),
                    "{id}: no `{name}` line in {lines:?}"
                );
            }
            // The resuming one's tooltip is the state alone (no message while it waits).
            assert_eq!(tooltip(TabStatus::Resuming, None).title, "Resuming");
        },
    );
}

const STATES: [TabStatus; 6] = [
    TabStatus::Working,
    TabStatus::Blocked,
    TabStatus::Done,
    TabStatus::Idle,
    TabStatus::Error,
    TabStatus::Resuming,
];
const SCENE: (f32, f32) = (240.0, 60.0);

/// Six status glyphs as the app builds them, one per state.
struct Glyphs;

impl Render for Glyphs {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("root")
            .role(Role::Application)
            .aria_label("zookeepr")
            .size_full()
            .bg(theme::BG)
            .p_4()
            .flex()
            .gap_4()
            .children(STATES.map(|s| {
                let id = format!("glyph:{}", name(s));
                ui_id(status::glyph(s, SharedString::from(id.clone()), cx), id)
            }))
    }
}

/// AC-A11Y-07 (a11y): each status glyph is an image named by its state.
#[gpui::test]
fn ac_a11y_07_each_glyph_is_named_by_its_state(cx: &mut TestAppContext) {
    let (_view, cx) = cx.add_window_view(|_, _| Glyphs);
    cx.simulate_accessibility_activation();
    cx.run_until_parked();
    let json = cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        window.debug_a11y_tree_json()
    });
    let tree = A11yTree::parse(&json.expect("a11y tree after activation")).expect("tree json");
    let images: Vec<&str> = tree
        .walk()
        .into_iter()
        .filter(|n| n.role == "Image")
        .filter_map(|n| n.label.as_deref())
        .collect();
    assert_eq!(images, STATES.map(name));
    assert!(tree.unnamed(&["Image"]).is_empty());
}
