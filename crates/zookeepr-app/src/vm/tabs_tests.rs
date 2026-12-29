use super::*;

#[path = "tabs_layout_tests.rs"]
mod layout;

fn spec() -> toml::Table {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
    let text = std::fs::read_to_string(&path).expect("read ui-spec.toml");
    toml::from_str(&text).expect("parse ui-spec.toml")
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

#[derive(Debug, Default, PartialEq)]
struct Sent(Vec<(String, String)>);

impl TabRequests for Sent {
    fn update_order(&mut self, id: &str, order: usize) {
        self.0.push((id.into(), format!("order={order}")));
    }
    fn update_title(&mut self, id: &str, title: &str) {
        self.0.push((id.into(), format!("title={title}")));
    }
}

fn tab(id: &str, harness: Harness, name: &str) -> TabInput {
    TabInput {
        id: id.into(),
        harness,
        name: name.into(),
        osc_title: None,
        user_title: None,
        status: None,
        msg: None,
        command: None,
        fresh: false,
        pinned: false,
    }
}

/// c3-main: Update UI plan (claude, blocked, active), zsh, nvim.
fn c3() -> StripInput {
    let mut update = tab("t_update_ui_plan", Harness::Claude, "Claude Code");
    update.osc_title = Some("Update UI plan".into());
    update.status = Some(TabStatus::Blocked);
    StripInput {
        tabs: vec![
            update,
            tab("t_zsh", Harness::Shell, "zsh"),
            tab("t_nvim", Harness::Shell, "nvim"),
        ],
        active: Some("t_update_ui_plan".into()),
        ..StripInput::new(Chrome::Windows)
    }
}

/// c3-main with every title measured `w` px wide.
fn strip(input: StripInput, w: f32) -> TabStrip {
    let mut strip = TabStrip::new(input);
    strip.set_title_widths(vec![w; strip.tabs().len()]);
    strip
}

fn ids(strip: &TabStrip) -> Vec<&str> {
    strip.tabs().iter().map(|t| t.id.as_str()).collect()
}

fn drawn(strip: &TabStrip) -> Vec<&str> {
    strip
        .display_order()
        .into_iter()
        .map(|i| strip.tabs()[i].id.as_str())
        .collect()
}

#[test]
fn metrics_icons_and_copy_equal_ui_spec() {
    let spec = spec();
    let s = table(&spec, "metrics.strip");
    for (key, ours) in [
        ("height", HEIGHT),
        ("tab_padding_x", TAB_PADDING_X),
        ("tab_gap", TAB_GAP),
        ("tab_min_width", TAB_MIN_WIDTH),
        ("tab_max_width", TAB_MAX_WIDTH),
        ("add_button", ADD_BUTTON),
        ("caption_button_width", CAPTION_BUTTON_WIDTH),
        ("front_min_width", FRONT_MIN_WIDTH),
        ("narrow_drag_gap", NARROW_DRAG_GAP),
        ("caption_button_height", CAPTION_BUTTON_HEIGHT),
        ("collapsed_toggle_width", COLLAPSED_TOGGLE_WIDTH),
        ("collapsed_label_padding_left", COLLAPSED_LABEL_PADDING_LEFT),
        ("collapsed_label_padding_right", COLLAPSED_LABEL_PADDING_RIGHT),
        ("collapsed_label_gap", COLLAPSED_LABEL_GAP),
        ("tooltip_max_width", TOOLTIP_MAX_WIDTH),
    ] {
        assert_eq!(num(s, key), ours, "metrics.strip.{key}");
    }
    let m = table(&spec, "metrics");
    assert_eq!(num(m, "icon_box"), HARNESS_ICON);
    assert_eq!(num(m, "icon_small"), ICON_SMALL);
    assert_eq!(num(m, "hairline"), HAIRLINE);
    let limits = table(&spec, "limits");
    assert_eq!(num(limits, "tab_min_width"), TAB_MIN_WIDTH);
    assert_eq!(num(limits, "tab_max_width"), TAB_MAX_WIDTH);
    assert_eq!(num(limits, "tab_title_max_chars") as usize, TITLE_MAX_CHARS);
    assert_eq!(
        num(limits, "tab_tooltip_title_max_chars") as usize,
        TOOLTIP_TITLE_MAX_CHARS
    );
    let roles = table(&spec, "type.roles");
    for role in ["tab_active", "tab_inactive"] {
        assert_eq!(num(table(roles, role), "size"), TITLE_SIZE, "{role}");
    }
    // Each harness draws the `[icons]` asset keyed by its id (`icons::tests` pins the assets to the spec).
    for harness in Harness::ALL {
        assert_eq!(harness.icon().key(), harness.id(), "{harness:?}");
    }
    let copy = table(&spec, "copy");
    for (key, ours) in [
        ("tooltip_close_tab", TOOLTIP_CLOSE_TAB),
        ("tooltip_new_tab", TOOLTIP_NEW_TAB),
        ("tooltip_show_panel", TOOLTIP_SHOW_PANEL),
        ("tooltip_hide_panel", TOOLTIP_HIDE_PANEL),
        ("caption_minimize", CAPTION_NAMES[0]),
        ("caption_maximize", CAPTION_NAMES[1]),
        ("caption_close", CAPTION_NAMES[2]),
        ("palette_rename_tab_path", RENAME_TAB_PATH),
    ] {
        assert_eq!(copy[key].as_str(), Some(ours), "copy.{key}");
    }
    let names: Vec<&str> = copy["harness_names"]
        .as_array()
        .expect("harness_names")
        .iter()
        .filter_map(toml::Value::as_str)
        .collect();
    for harness in Harness::ALL {
        assert!(names.contains(&harness.name()), "{harness:?}");
    }
}

#[test]
fn harness_ids_round_trip() {
    for harness in Harness::ALL {
        assert_eq!(Harness::from_id(harness.id()), Some(harness));
    }
    assert_eq!(Harness::from_id("copilot"), None);
}

#[test]
fn ac_tabs_02_width_is_content_clamped_to_88_200() {
    // 12 + 14 + 8 + title + 8 + 12 + 1 = title + 55, the last gap for a close button under the pointer; a status glyph adds
    // 8 + 14, the active close 12.
    assert_eq!(tab_width(0.0, false, false), TAB_MIN_WIDTH);
    assert_eq!(
        tab_width(33.0, false, false),
        TAB_MIN_WIDTH,
        "88 exactly at a 33 px title"
    );
    assert_eq!(tab_width(34.0, false, false), 89.0);
    assert_eq!(tab_width(33.2, false, false), 89.0, "rounded up to whole px");
    assert_eq!(tab_width(42.0, true, false), 119.0);
    assert_eq!(tab_width(42.0, false, true), 109.0);
    assert_eq!(tab_width(42.0, true, true), 131.0);
    assert_eq!(tab_width(145.0, false, false), TAB_MAX_WIDTH);
    assert_eq!(tab_width(144.0, false, false), 199.0);
    assert_eq!(tab_width(111.0, true, true), TAB_MAX_WIDTH);
    assert_eq!(tab_width(110.0, true, true), 199.0);
    assert_eq!(tab_width(500.0, true, true), TAB_MAX_WIDTH);
    assert_eq!(label_width(70.0, true), 4.0 + 32.0 + 4.0 + 70.0 + 12.0 + 1.0);
    assert_eq!(label_width(69.5, true), 123.0);
    assert_eq!(label_width(70.0, false), 4.0 + 70.0 + 12.0 + 1.0, "no tool, no gap");
    assert_eq!(label_width(0.0, true), 4.0 + 32.0 + 12.0 + 1.0, "no name, no gap");
}

#[test]
fn ac_tabs_02_spans_are_contiguous_in_order() {
    let mut s = TabStrip::new(c3());
    s.set_title_widths(vec![90.0, 20.0, 30.0]);
    let spans: Vec<Span> = s.spans().into_iter().map(|(_, s)| s).collect();
    assert_eq!(
        spans,
        [
            Span { x: 0.0, w: 179.0 },
            Span { x: 179.0, w: 88.0 },
            Span { x: 267.0, w: 88.0 },
        ]
    );
    let input = s.layout_input(None);
    assert_eq!(input.content, 355.0);
    assert_eq!(input.active, Some(("t_update_ui_plan".into(), spans[0])));
    // Unmeasured titles count as empty: every tab at its minimum.
    let unmeasured = TabStrip::new(c3());
    assert_eq!(unmeasured.layout_input(None).content, 89.0 + 88.0 + 88.0);
}

#[test]
fn ac_tabs_10_title_precedence_and_sanitization() {
    let long = "⠋ Update the UI section of docs/PLAN.md to match the round 3 design notes";
    assert_eq!(sanitize_title(long), "Update the UI section of docs/PLAN.md to");
    assert_eq!(sanitize_title(long).chars().count(), TITLE_MAX_CHARS);
    // The user's name wins over the OSC title, which wins over the harness or shell name.
    let shown = |user: Option<&str>, osc: Option<&str>, name: &str| {
        let mut t = tab("t", Harness::Shell, name);
        t.user_title = user.map(str::to_owned);
        t.osc_title = osc.map(str::to_owned);
        let strip = TabStrip::new(StripInput {
            tabs: vec![t],
            ..StripInput::new(Chrome::Windows)
        });
        strip.tabs()[0].title.clone()
    };
    assert_eq!(shown(Some("build"), Some(long), "zsh"), "build");
    assert_eq!(
        shown(None, Some(long), "zsh"),
        "Update the UI section of docs/PLAN.md to"
    );
    assert_eq!(shown(None, None, "zsh"), "zsh");
    // A title that sanitizes to nothing falls through.
    assert_eq!(shown(Some("  "), Some("⠙⠹ \u{1b}"), "Claude Code"), "Claude Code");
    assert_eq!(shown(Some(""), Some("✳ Fix login"), "x"), "Fix login");
}

#[test]
fn ac_tabs_28_the_tooltip_has_the_uncut_clean_title_and_the_place() {
    let tip = |osc: &str, user: Option<&str>, place: Option<&str>| {
        let mut t = tab("t", Harness::Shell, "zsh");
        t.osc_title = Some(osc.into());
        t.user_title = user.map(str::to_owned);
        let strip = TabStrip::new(StripInput {
            tabs: vec![t],
            place: place.map(str::to_owned),
            ..StripInput::new(Chrome::Windows)
        });
        let tab = &strip.tabs()[0];
        (tab.title.clone(), strip.tooltip(tab))
    };
    let long = "⠋ Update the UI section of docs/PLAN.md to match the round 3 design notes";
    let (title, shown) = tip(long, None, Some("zookeepr › main"));
    assert_eq!(title, "Update the UI section of docs/PLAN.md to");
    assert_eq!(
        shown.title,
        "Update the UI section of docs/PLAN.md to match the round 3 design notes"
    );
    assert_eq!(shown.note.as_deref(), Some("zookeepr › main"));
    // A renamed tab says its new name; an unknown place leaves the title alone.
    let (title, shown) = tip(long, Some("build"), None);
    assert_eq!((title.as_str(), shown.title.as_str()), ("build", "build"));
    assert_eq!(shown.note, None);
    // Hostile characters go, and the tooltip has its own limit.
    let (_, shown) = tip("a\u{202e}b\u{1b}\u{7}  c\nd\u{200b}", None, None);
    assert_eq!(shown.title, "ab c d");
    let (_, shown) = tip(&"é".repeat(500), None, None);
    assert_eq!(shown.title, "é".repeat(TOOLTIP_TITLE_MAX_CHARS));
}

#[test]
fn ac_tabs_28_place_names_both_or_nothing() {
    assert_eq!(
        place_line("zoo\u{202e}keepr", "fix\n⠋pty", None).as_deref(),
        Some("zookeepr › fix pty")
    );
    assert_eq!(
        place_line("zookeepr", "s5", Some("ne\u{202e}xt")).as_deref(),
        Some("zookeepr › s5 (next)")
    );
    assert_eq!(place_line("", "main", None), None);
    assert_eq!(place_line("zookeepr", "\u{200b}", Some("next")), None);
}

#[test]
fn sanitize_strips_spinners_controls_and_invisible_marks() {
    assert_eq!(sanitize_title("✶ Thinking ✻"), "Thinking");
    assert_eq!(sanitize_title("◐ build ◓"), "build");
    assert_eq!(sanitize_title("\u{2722}\u{2733}\u{273d}◴◷ a"), "a");
    assert_eq!(sanitize_title("a\u{7}b\tc\n\u{9b}d"), "a b c d");
    assert_eq!(
        sanitize_title("evil\u{202e}gpj.exe\u{200b}\u{feff}\u{2066}"),
        "evilgpj.exe"
    );
    assert_eq!(sanitize_title("\u{200e}\u{200f}\u{202a}\u{2069}ok"), "ok");
    assert_eq!(sanitize_title("   a    b   "), "a b");
    assert_eq!(sanitize_title(""), "");
    // Characters next to the spinner set survive.
    assert_eq!(
        sanitize_title("\u{27ff}\u{2900}\u{25cf}\u{25d4}·"),
        "\u{27ff}\u{2900}\u{25cf}\u{25d4}·"
    );
    // The cap counts grapheme clusters, so an accent stays on its letter; the cut drops a trailing space.
    let accents = "e\u{301}".repeat(45);
    assert_eq!(sanitize_title(&accents), "e\u{301}".repeat(40));
    let spaced = format!("{} b", "a".repeat(40));
    assert_eq!(sanitize_title(&spaced), "a".repeat(40));
    let edge = format!("{} b", "a".repeat(39));
    assert_eq!(sanitize_title(&edge), "a".repeat(39));
    assert_eq!(sanitize_title(&"x".repeat(40)), "x".repeat(40));
}

#[test]
fn scroll_into_view_scrolls_least() {
    let span = Span { x: 300.0, w: 100.0 };
    assert_eq!(scroll_into_view(0.0, 500.0, span), 0.0, "already visible");
    assert_eq!(scroll_into_view(0.0, 400.0, span), 0.0, "right edge exactly in view");
    assert_eq!(scroll_into_view(0.0, 350.0, span), 50.0, "right edge aligns");
    assert_eq!(scroll_into_view(350.0, 200.0, span), 300.0, "left edge aligns");
    assert_eq!(scroll_into_view(300.0, 200.0, span), 300.0);
    assert_eq!(scroll_into_view(250.0, 100.0, span), 300.0, "as wide as the viewport");
    assert_eq!(scroll_into_view(0.0, 80.0, span), 300.0, "wider than the viewport");
    assert_eq!(clamp_offset(-5.0, 100.0, 300.0), 0.0);
    assert_eq!(clamp_offset(250.0, 100.0, 300.0), 200.0);
    assert_eq!(clamp_offset(120.0, 100.0, 300.0), 120.0);
    assert_eq!(clamp_offset(50.0, 300.0, 100.0), 0.0);
}

#[test]
fn ac_tabs_22_scroll_reveals_active_then_wheel_is_free() {
    let mut scroll = Scroll::default();
    let last = Span { x: 1500.0, w: 100.0 };
    assert_eq!(scroll.fit(600.0, 1600.0, [0.0; 2], Some(("t18", last))), 1000.0);
    // The wheel moves freely while the active tab, its span and the viewport stay put.
    scroll.scroll_by(-400.0);
    assert_eq!(scroll.offset(), 600.0);
    assert_eq!(scroll.fit(600.0, 1600.0, [0.0; 2], Some(("t18", last))), 600.0);
    scroll.scroll_by(-1000.0);
    assert_eq!(scroll.offset(), 0.0);
    scroll.scroll_by(5000.0);
    assert_eq!(scroll.offset(), 1000.0);
    // A new active tab is brought into view.
    let first = Span { x: 0.0, w: 120.0 };
    assert_eq!(scroll.fit(600.0, 1600.0, [0.0; 2], Some(("t1", first))), 0.0);
    // So is the same tab once its span or the viewport changes.
    scroll.scroll_by(300.0);
    let moved = Span { x: 100.0, w: 120.0 };
    assert_eq!(scroll.fit(600.0, 1600.0, [0.0; 2], Some(("t1", moved))), 100.0);
    scroll.scroll_by(300.0);
    assert_eq!(scroll.fit(500.0, 1600.0, [0.0; 2], Some(("t1", moved))), 100.0);
    // Without an active tab the offset is only clamped, and a returning tab is revealed again even with
    // the same span and viewport as before.
    let far = Span { x: 900.0, w: 100.0 };
    assert_eq!(scroll.fit(500.0, 1600.0, [0.0; 2], Some(("t1", far))), 500.0);
    scroll.scroll_by(-500.0);
    assert_eq!(scroll.fit(500.0, 400.0, [0.0; 2], None), 0.0);
    assert_eq!(scroll.fit(500.0, 1600.0, [0.0; 2], Some(("t1", far))), 500.0);
}

#[test]
fn layout_scrolls_active_into_view_and_maps_pointer() {
    let mut s = strip(
        StripInput {
            tabs: (0..18).map(|i| tab(&format!("t{i}"), Harness::Shell, "zsh")).collect(),
            active: Some("t17".into()),
            ..StripInput::new(Chrome::Windows)
        },
        21.0,
    );
    let input = s.layout_input(None);
    assert_eq!(input.content, 18.0 * 88.0);
    let mut scroll = Scroll::default();
    let l = input.layout(970.0, &mut scroll);
    assert_eq!(l.viewport.w, 690.0);
    assert_eq!(l.offset, 18.0 * 88.0 - 690.0);
    assert_eq!(l.content_x(l.viewport.x), l.offset);
    assert_eq!(l.content_x(NAV_WIDTH + 36.0), 36.0 + l.offset);
    // The label shifts the viewport and the mapping.
    s.set_title_widths(vec![21.0; 18]);
    let l = s.layout_input(Some(50.0)).layout(970.0, &mut Scroll::default());
    assert_eq!(l.content_x(NAV_WIDTH + 50.0), l.offset);
}

#[test]
fn a_keyboard_focused_tab_scrolls_into_view() {
    // 18 tabs of 88 px, t17 active at the far right: focusing t1 scrolls back to it.
    let s = strip(
        StripInput {
            tabs: (0..18).map(|i| tab(&format!("t{i}"), Harness::Shell, "zsh")).collect(),
            active: Some("t17".into()),
            ..StripInput::new(Chrome::Windows)
        },
        21.0,
    );
    let mut scroll = Scroll::default();
    assert!(s.layout_input(None).layout(970.0, &mut scroll).offset > 0.0);
    let input = s.layout_input_revealing(None, "t1");
    assert_eq!(input.active, Some(("t1".to_string(), Span { x: 88.0, w: 88.0 })));
    assert_eq!(input.layout(970.0, &mut scroll).offset, 88.0);
    // An id the strip does not show keeps the active tab.
    assert_eq!(
        s.layout_input_revealing(None, "gone").active,
        s.layout_input(None).active
    );
}

#[test]
fn active_tone_and_close() {
    let mut s = TabStrip::new(c3());
    let (active, zsh) = (s.tabs()[0].clone(), s.tabs()[1].clone());
    assert_eq!(s.tone(&active), Tone::FgStrong);
    assert_eq!(s.tone(&zsh), Tone::Muted);
    assert_eq!(s.active().map(|t| t.id.as_str()), Some("t_update_ui_plan"));
    assert_eq!(active.title, "Update UI plan");
    assert_eq!(zsh.element_id(), "tabs.tab:t_zsh");
    assert!(s.shows_close(&active));
    assert!(!s.shows_close(&zsh));
    assert!(s.hover("t_zsh", true));
    assert!(!s.hover("t_zsh", true));
    assert!(s.shows_close(&zsh));
    assert_eq!(s.tone(&zsh), Tone::Fg, "a hovered tab brightens");
    s.hover("t_update_ui_plan", true);
    assert_eq!(s.tone(&active), Tone::FgStrong, "the active tab stays fg_strong");
    assert_eq!(s.tone(&zsh), Tone::Muted);
    s.hover("t_update_ui_plan", false);
    s.hover("t_zsh", true);
    // Entering nvim before zsh's leave arrives: the late leave keeps nvim hovered.
    assert!(s.hover("t_nvim", true));
    assert!(!s.shows_close(&zsh));
    assert!(!s.hover("t_zsh", false));
    assert!(s.shows_close(&s.tabs()[2].clone()));
    assert!(s.hover("t_nvim", false));
    assert!(!s.shows_close(&s.tabs()[2].clone()));
    assert!(!s.hover("t_nvim", false));
    // A new snapshot keeps the hover and drops a drag.
    s.hover("t_nvim", true);
    s.begin_drag("t_zsh", 0.0);
    let moved = StripInput {
        active: Some("t_zsh".into()),
        ..c3()
    };
    s.set_title_widths(vec![90.0, 20.0, 30.0]);
    assert!(s.set_input(moved.clone()));
    assert!(!s.dragging());
    // The widths measured for the tabs before it go: they are measured again.
    let fresh = TabStrip::new(moved.clone());
    assert_eq!(s.layout_input(None), fresh.layout_input(None));
    // One that says the same changes nothing: a drag goes on, the measured widths stay.
    s.set_title_widths(vec![90.0, 20.0, 30.0]);
    s.begin_drag("t_zsh", 0.0);
    let dragged = s.clone();
    assert!(!s.set_input(moved));
    assert_eq!(s, dragged);
    s.end_drag(&mut Sent::default());
    assert!(s.shows_close(&s.tabs()[2].clone()));
    assert_eq!(s.active().map(|t| t.id.as_str()), Some("t_zsh"));
    assert_eq!(s.chrome(), Chrome::Windows);
    assert_eq!(s.label(), None);
    let collapsed = TabStrip::new(StripInput {
        worktree_label: Some("ui-mockups".into()),
        ..c3()
    });
    assert_eq!(collapsed.label(), Some("ui-mockups"));
    let no_active = TabStrip::new(StripInput { active: None, ..c3() });
    assert!(no_active.active().is_none());
    assert_eq!(no_active.layout_input(None).active, None);
}

#[test]
fn ac_tabs_14_drag_reorders_and_sends_order() {
    // Widths 179 (claude, blocked, active), 88, 88.
    let mut s = TabStrip::new(c3());
    s.set_title_widths(vec![90.0, 20.0, 30.0]);
    let mut sent = Sent::default();
    assert!(!s.drag_to(100.0), "no drag in progress");
    assert_eq!(s.end_drag(&mut sent), DragEnd::Back);
    s.begin_drag("t_update_ui_plan", 50.0);
    assert!(s.dragging());
    // Its left edge at 40: the slot edges among zsh, nvim are 0, 88, 176; 0 is closest.
    assert!(!s.drag_to(90.0));
    assert_eq!(drawn(&s), ["t_update_ui_plan", "t_zsh", "t_nvim"]);
    // Left edge 45 is nearer 88 than 0.
    assert!(s.drag_to(95.0));
    assert_eq!(drawn(&s), ["t_zsh", "t_update_ui_plan", "t_nvim"]);
    assert_eq!(s.spans()[1], (0, Span { x: 88.0, w: 179.0 }));
    assert!(s.drag_to(250.0));
    assert_eq!(drawn(&s), ["t_zsh", "t_nvim", "t_update_ui_plan"]);
    assert!(!s.drag_to(5000.0));
    assert_eq!(s.end_drag(&mut sent), DragEnd::Moved);
    assert!(!s.dragging());
    assert_eq!(ids(&s), ["t_zsh", "t_nvim", "t_update_ui_plan"]);
    assert_eq!(sent.0, [("t_update_ui_plan".to_string(), "order=2".to_string())]);
    // Widths travel with their tabs.
    assert_eq!(s.spans()[2].1, Span { x: 176.0, w: 179.0 });
    // Dropped where it started: nothing is sent.
    s.begin_drag("t_zsh", 10.0);
    assert!(!s.drag_to(-500.0));
    assert_eq!(s.end_drag(&mut sent), DragEnd::Back);
    assert_eq!(sent.0.len(), 1);
    // Leftwards, with a tie at equal distance keeping the lower slot.
    s.begin_drag("t_update_ui_plan", 0.0);
    assert!(s.drag_to(44.0));
    assert_eq!(drawn(&s), ["t_update_ui_plan", "t_zsh", "t_nvim"]);
    assert_eq!(s.end_drag(&mut sent), DragEnd::Moved);
    assert_eq!(sent.0[1], ("t_update_ui_plan".to_string(), "order=0".to_string()));
    // An unknown id starts nothing.
    s.begin_drag("t_gone", 0.0);
    assert!(!s.dragging());
}

/// AC-TABS-14: only a release over the dragged tab, in its own slot, is a press on it.
#[test]
fn a_drag_ends_on_its_own_tab_only_under_the_pointer() {
    // Widths 179, 88, 88: the second tab spans 179 to 267, the last 267 to 355.
    let mut s = TabStrip::new(c3());
    s.set_title_widths(vec![90.0, 20.0, 30.0]);
    let on = |id: &str| DragEnd::OnItself(id.to_owned());
    for (id, grab, path, end) in [
        // The release may come before any further move.
        ("t_zsh", 3.0, &[][..], on("t_zsh")),
        ("t_zsh", 3.0, &[179.0], on("t_zsh")),
        ("t_zsh", 3.0, &[178.5], DragEnd::Back),
        ("t_nvim", 40.0, &[354.5], on("t_nvim")),
        ("t_nvim", 40.0, &[355.0], DragEnd::Back),
        // Away and back.
        ("t_nvim", 40.0, &[100.0, 310.0], on("t_nvim")),
    ] {
        s.begin_drag(id, grab);
        for x in path {
            s.drag_to(*x);
        }
        assert_eq!(s.end_drag(&mut Sent::default()), end, "{id} {path:?}");
    }
}

#[test]
fn ac_tabs_24_move_active_left_right() {
    let mut s = TabStrip::new(c3());
    let mut sent = Sent::default();
    assert!(
        !s.move_active(Move::Left, &mut sent),
        "first tab: Move left sends nothing"
    );
    assert!(sent.0.is_empty());
    assert!(s.move_active(Move::Right, &mut sent));
    assert!(s.move_active(Move::Right, &mut sent));
    assert_eq!(ids(&s), ["t_zsh", "t_nvim", "t_update_ui_plan"]);
    assert!(
        !s.move_active(Move::Right, &mut sent),
        "last tab: Move right sends nothing"
    );
    assert!(s.move_active(Move::Left, &mut sent));
    assert_eq!(ids(&s), ["t_zsh", "t_update_ui_plan", "t_nvim"]);
    let orders: Vec<&str> = sent.0.iter().map(|(_, o)| o.as_str()).collect();
    assert_eq!(orders, ["order=1", "order=2", "order=1"]);
    assert!(sent.0.iter().all(|(id, _)| id == "t_update_ui_plan"));
    let mut none = TabStrip::new(StripInput { active: None, ..c3() });
    assert!(!none.move_active(Move::Right, &mut sent));
    // Measured widths move with the tab.
    let mut m = TabStrip::new(c3());
    m.set_title_widths(vec![90.0, 20.0, 30.0]);
    assert!(m.move_active(Move::Right, &mut sent));
    let widths: Vec<f32> = m.spans().into_iter().map(|(_, s)| s.w).collect();
    assert_eq!(widths, [88.0, 179.0, 88.0]);
}

/// AC-TABS-24: the host's list follows a move made in the strip; tabs the strip does not show keep their place.
#[test]
fn the_tab_list_follows_the_strip_order() {
    let strip = |ids: &[&str]| ids.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    let mut list = ["a", "x", "b", "y", "c"];
    follow_strip(&mut list, |t: &&str| *t, &strip(&["c", "a", "b"]));
    assert_eq!(list, ["c", "x", "a", "y", "b"]);
    follow_strip(&mut list, |t: &&str| *t, &strip(&["c", "a", "b"]));
    assert_eq!(list, ["c", "x", "a", "y", "b"], "unchanged order: unchanged list");
    follow_strip(&mut list, |t: &&str| *t, &strip(&["y", "gone", "x"]));
    assert_eq!(list, ["c", "y", "a", "x", "b"], "an id the list lacks is skipped");
}

/// A pending tab is keyed by its request, ends with its answer or its environment's link, and restores the
/// tab that was visible before it.
#[test]
fn pending_tabs_follow_their_requests() {
    let mut p = PendingTabs::default();
    let a = p.open(0, 7, Some("t_a".into()));
    let b = p.open(0, 8, None);
    let c = p.open(1, 7, Some("t_c".into()));
    assert_eq!(
        (a.as_str(), b.as_str(), c.as_str()),
        ("pending:0:7", "pending:0:8", "pending:1:7")
    );
    assert!(p.contains(&a) && p.contains(&c) && !p.contains("t_a"));
    let keys = |p: &PendingTabs, env| p.of_env(env).map(|t| t.key.clone()).collect::<Vec<_>>();
    assert_eq!(keys(&p, 0), [a.clone(), b.clone()]);
    assert_eq!(p.take(0, 9), None, "unknown request");
    assert_eq!(p.take(1, 8), None, "request of another environment");
    let taken = p.take(0, 7).expect("pending");
    assert_eq!((taken.key, taken.previous.as_deref()), (a.clone(), Some("t_a")));
    assert!(!p.contains(&a));
    assert_eq!(p.take(0, 7), None, "answered once");
    let agent = p.open_agent(0, 9, None, Some("t_old".into()));
    let spawned = p.take(0, 9).expect("agent pending");
    assert_eq!(
        (spawned.key, spawned.agent, spawned.replaces.as_deref()),
        (agent, true, Some("t_old"))
    );
    assert!(
        !taken.agent && taken.replaces.is_none(),
        "terminal.new opens plain tabs"
    );
    let lost: Vec<String> = p.take_env(0).into_iter().map(|t| t.key).collect();
    assert_eq!(lost, [b]);
    assert_eq!(keys(&p, 1), std::slice::from_ref(&c));
    p.clear();
    assert!(!p.contains(&c));
}

#[test]
fn ac_tabs_23_rename_sends_one_title_update() {
    let mut s = TabStrip::new(c3());
    let mut sent = Sent::default();
    let prompt = s.rename_prompt("t_zsh").expect("tab");
    assert_eq!(
        prompt,
        RenamePrompt {
            id: "t_zsh".into(),
            path: "Rename tab ›",
            query: "zsh".into(),
        }
    );
    assert_eq!(s.rename_prompt("t_gone"), None);
    assert!(!s.rename("t_zsh", "   ", &mut sent), "an empty name sends nothing");
    assert!(!s.rename("t_zsh", "⠋", &mut sent));
    assert!(!s.rename("t_gone", "x", &mut sent));
    assert!(sent.0.is_empty());
    assert!(s.rename("t_zsh", "  build\n", &mut sent));
    assert_eq!(sent.0, [("t_zsh".to_string(), "title=build".to_string())]);
    assert_eq!(s.tabs()[1].title, "build");
    assert_eq!(s.rename_prompt("t_zsh").map(|p| p.query), Some("build".into()));
    // A restart reads `title_user` back, which beats any OSC title.
    let mut zsh = tab("t_zsh", Harness::Shell, "zsh");
    zsh.user_title = Some("build".into());
    zsh.osc_title = Some("vim README.md".into());
    let restarted = TabStrip::new(StripInput {
        tabs: vec![zsh],
        ..StripInput::new(Chrome::Windows)
    });
    assert_eq!(restarted.tabs()[0].title, "build");
}

#[test]
fn ac_tabs_15_new_tab_in_m1_is_a_shell_at_once() {
    let s = TabStrip::new(c3());
    assert_eq!(s.new_tab(), Some(TabsEvent::NewTab(Harness::Shell)));
    let empty = TabStrip::new(StripInput {
        chooser: Vec::new(),
        ..c3()
    });
    assert_eq!(empty.new_tab(), None);
}

#[test]
fn chooser_preselects_last_used_kind() {
    let all: Vec<ChooserEntry> = Harness::ALL
        .into_iter()
        .map(|harness| ChooserEntry {
            harness,
            on_path: harness != Harness::Pi,
        })
        .collect();
    let chooser = Chooser::new(all.clone(), Some(Harness::Codex)).expect("entries");
    assert_eq!((chooser.selected, chooser.preselected()), (2, Harness::Codex));
    assert_eq!(chooser.clone().open(), TabsEvent::Choose(chooser));
    let first = Chooser::new(all.clone(), None).expect("entries");
    assert_eq!(first.preselected(), Harness::Shell);
    // A last-used kind that is not offered falls back to the first entry.
    let shell_only = Chooser::new(M1_CHOOSER.to_vec(), Some(Harness::Codex)).expect("entries");
    assert_eq!(shell_only.preselected(), Harness::Shell);
    assert_eq!(shell_only.open(), TabsEvent::NewTab(Harness::Shell));
    assert_eq!(Chooser::new(Vec::new(), Some(Harness::Shell)), None);
    let s = TabStrip::new(StripInput {
        chooser: all,
        last_used: Some(Harness::Omp),
        ..c3()
    });
    match s.new_tab() {
        Some(TabsEvent::Choose(c)) => assert_eq!(c.preselected(), Harness::Omp),
        other => panic!("{other:?}"),
    }
}

#[test]
fn span_edges() {
    let s = Span { x: 10.0, w: 5.0 };
    assert_eq!(s.right(), 15.0);
    assert!(s.contains(10.0) && s.contains(14.99));
    assert!(!s.contains(15.0) && !s.contains(9.99));
}

/// AC-TABS-21: the chooser lists the shell and the reported harnesses in chooser order, whatever order or
/// duplicates the core reports; an unknown key adds nothing.
#[test]
fn chooser_entries_follow_the_reported_harnesses() {
    let kinds = |reported: &[&str]| -> Vec<Harness> {
        let reported: Vec<String> = reported.iter().map(|h| (*h).to_owned()).collect();
        chooser_entries(&reported).into_iter().map(|e| e.harness).collect()
    };
    assert_eq!(kinds(&[]), [Harness::Shell]);
    assert_eq!(
        kinds(&["omp", "codex", "claude", "claude", "emacs"]),
        [Harness::Shell, Harness::Claude, Harness::Codex, Harness::Omp]
    );
    let reversed: Vec<&str> = Harness::ALL.iter().skip(1).rev().map(|h| h.id()).collect();
    assert_eq!(kinds(&reversed), Harness::ALL);
    assert!(chooser_entries(&[]).iter().all(|e| e.on_path));
    let reported = vec!["codex".to_owned()];
    assert!(available(Harness::Shell, &[]) && available(Harness::Codex, &reported));
    assert!(!available(Harness::Claude, &reported) && !available(Harness::Pi, &[]));
}

#[test]
fn sanitize_strips_claudes_whole_spinner_cycle_and_the_leading_dot() {
    for glyph in ["✢", "✳", "✶", "✻", "✽", "·", "⠋", "⠿"] {
        assert_eq!(
            sanitize_title(&format!("{glyph} Ask tool questions…")),
            "Ask tool questions…",
            "{glyph}"
        );
    }
    assert_eq!(sanitize_title("a · b"), "a · b", "an inner dot is text");
}

#[test]
fn closing_the_active_tab_selects_its_right_neighbour_else_the_left() {
    use super::neighbour_after_close as pick;
    assert_eq!(pick(&["a", "b", "c"], "b", &["a", "c"]), Some("c"));
    assert_eq!(pick(&["a", "b", "c"], "c", &["a", "b"]), Some("b"));
    assert_eq!(pick(&["a", "b", "c"], "a", &["b", "c"]), Some("b"));
    assert_eq!(
        pick(&["a", "b", "c", "d"], "b", &["a", "d"]),
        Some("d"),
        "skips other tabs that left"
    );
    assert_eq!(
        pick(&["a", "b", "c"], "b", &["a", "b", "c"]),
        Some("c"),
        "the tab itself is never its replacement"
    );
    assert_eq!(pick(&["a", "b"], "b", &[]), None);
    assert_eq!(pick(&["a"], "z", &["a"]), None);
}

/// AC-TABS-41, 42: a command's sign takes the room of a state, never beside one; the dot takes none, and the tab in front has
/// none.
#[test]
fn signs_of_a_command_and_of_new_output() {
    use crate::vm::command_sign::CommandSign;
    let signed = |status| TabInput {
        status,
        command: Some(CommandSign::Worked),
        fresh: true,
        ..tab("a", Harness::Shell, "zsh")
    };
    let mut input = StripInput::new(Chrome::LinuxServer);
    input.tabs = vec![
        signed(None),
        signed(Some(TabStatus::Working)),
        TabInput {
            fresh: true,
            ..tab("b", Harness::Shell, "zsh")
        },
        signed(None),
    ];
    input.tabs[3].id = "front".into();
    input.active = Some("front".into());
    let mut strip = TabStrip::new(input);
    strip.set_title_widths(vec![60.0; 4]);
    let fresh = |strip: &TabStrip| strip.tabs().iter().map(|t| strip.shows_fresh(t)).collect::<Vec<_>>();
    assert_eq!(fresh(&strip), [true, true, true, false]);
    strip.hover("b", true);
    assert_eq!(
        fresh(&strip),
        [true, true, false, false],
        "its close button stands there"
    );
    strip.hover("a", true);
    let hovered = strip.tabs()[0].clone();
    let said = strip.tooltip(&hovered).note.unwrap_or_default();
    assert!(said.contains("Command "), "{said}");
    let tabs = strip.tabs();
    assert_eq!(tabs[0].command, Some(CommandSign::Worked));
    assert_eq!(tabs[1].command, None, "the agent's state stands there");
    let widths: Vec<f32> = strip.spans().iter().map(|(_, span)| span.w).collect();
    assert_eq!(widths[0], widths[1]);
    assert_eq!(
        widths[2],
        tab_width(60.0, false, false),
        "the dot stands in the padding"
    );
}
