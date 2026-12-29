use super::*;

const M: Metrics = Metrics {
    header: 24.0,
    row: 24.0,
};
/// A two-line Attention item (who, then the message).
const ITEM: f32 = 44.0;

/// The panel of a 1280×800 window: head 32, filter 40.
fn content(attention: usize, agents: usize, folded: usize) -> Content {
    Content {
        height: 728.0,
        panel: 768.0,
        attention: vec![ITEM; attention],
        agents,
        agents_folded: folded,
        pinned: 0,
        words: 0.0,
    }
}

#[test]
fn spec_values() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
    let spec: toml::Table =
        toml::from_str(&std::fs::read_to_string(path).expect("read ui-spec.toml")).expect("parse ui-spec.toml");
    let number = |value: &toml::Value| {
        value
            .as_float()
            .or_else(|| value.as_integer().map(|i| i as f64))
            .expect("number") as f32
    };
    let limit = |key: &str| number(&spec["limits"][key]);
    let panel = |key: &str| number(&spec["metrics"]["panel"][key]);
    assert_eq!(
        (
            ATTENTION_MAX_ROWS as f32,
            AGENTS_MAX_FRACTION,
            PROJECTS_MIN_ROWS as f32,
            SECTION_MIN_ROWS as f32,
            PINNED_MAX_ROWS as f32
        ),
        (
            limit("attention_max_rows"),
            limit("agents_max_height_fraction"),
            limit("projects_min_visible_rows"),
            limit("section_min_rows"),
            limit("pinned_max_rows")
        )
    );
    assert_eq!(
        (SECTION_GAP, AGENTS_PADDING_TOP, AGENTS_PADDING_BOTTOM, RESIZE_HIT),
        (
            panel("section_gap"),
            panel("agents_padding_top"),
            panel("agents_padding_bottom"),
            panel("resize_hit")
        )
    );
    assert_eq!(projects_min(M), 96.0);
    assert_eq!(
        (Split::Attention.id(), Split::Agents.id()),
        ("panel.split:attention", "panel.split:agents")
    );
}

/// AC-PANEL-18: nothing to show draws neither section.
#[test]
fn ac_panel_18_empty_sections_are_not_drawn() {
    let l = layout(M, &content(0, 0, 0), Caps::default());
    assert_eq!(
        l,
        Layout {
            min_body: 96.0,
            ..Layout::default()
        }
    );
}

/// AC-PANEL-21: by default at most two items and a `+N` entry; fewer are content-sized.
#[test]
fn ac_panel_21_attention_default_cap() {
    let l = layout(M, &content(4, 0, 0), Caps::default());
    assert_eq!(
        (l.attention_rows, l.attention_more, l.attention),
        (2, 2, 24.0 + 2.0 * ITEM + 24.0)
    );
    let l = layout(M, &content(2, 0, 0), Caps::default());
    assert_eq!(
        (l.attention_rows, l.attention_more, l.attention),
        (2, 0, 24.0 + 2.0 * ITEM)
    );
    let l = layout(M, &content(1, 0, 0), Caps::default());
    assert_eq!((l.attention_rows, l.attention_more, l.attention), (1, 0, 68.0));
    assert_eq!(l.min_body, 68.0 + SECTION_GAP + 96.0);
    // Items of different heights: the cap counts what is drawn.
    let mixed = Content {
        attention: vec![24.0, ITEM, 24.0],
        ..content(0, 0, 0)
    };
    let l = layout(M, &mixed, Caps::default());
    assert_eq!(
        (l.attention_rows, l.attention_more, l.attention),
        (2, 1, 24.0 + 24.0 + ITEM + 24.0)
    );
}

/// AC-PANEL-26: Agents is content-sized under 40 % of the panel; past it the idle rows fold and it stops at the cap.
#[test]
fn ac_panel_26_agents_default_cap_and_fold() {
    let l = layout(M, &content(0, 5, 5), Caps::default());
    assert_eq!((l.agents, l.folded), (1.0 + 4.0 + 24.0 + 5.0 * 24.0 + 8.0, false));
    // 14 agents past 307 px: 8 busy rows plus `+6 idle` fit once folded, content-sized.
    let l = layout(M, &content(0, 14, 9), Caps::default());
    assert_eq!((l.agents, l.folded), (37.0 + 9.0 * 24.0, true));
    // 11 busy rows plus `+3 idle` still pass the cap: the list stops at it and scrolls.
    let l = layout(M, &content(0, 14, 12), Caps::default());
    assert_eq!((l.agents, l.folded), ((768.0_f32 * 0.4).floor(), true));
    // Exactly at the cap (157 px of 392.5 × 40 %): content-sized, nothing folds.
    let at_cap = Content {
        panel: 392.5,
        ..content(0, 5, 3)
    };
    assert_eq!(layout(M, &at_cap, Caps::default()).agents, 157.0);
    assert!(!layout(M, &at_cap, Caps::default()).folded);
    // Nothing folds when folding would not shorten the list.
    let l = layout(M, &content(0, 14, 14), Caps::default());
    assert!(!l.folded);
}

/// AC-PANEL-42: a stored cap replaces the default; Attention with less content stays content-sized, Agents takes its
/// cap past its rows (user 2026-12-17).
#[test]
fn ac_panel_42_stored_caps() {
    let caps = Caps {
        attention: Some(400),
        agents: Some(427),
    };
    let l = layout(M, &content(4, 14, 9), caps);
    assert_eq!(
        (l.attention_rows, l.attention_more, l.attention),
        (4, 0, 24.0 + 4.0 * ITEM)
    );
    assert_eq!((l.agents, l.folded), (427.0, false));
    // A small Attention cap draws the items that fit plus `+N`, never fewer than one.
    let small = Caps {
        attention: Some(120),
        agents: None,
    };
    let l = layout(M, &content(4, 0, 0), small);
    assert_eq!((l.attention_rows, l.attention_more), (1, 3));
    let tiny = Caps {
        attention: Some(10),
        agents: Some(10),
    };
    let l = layout(M, &content(4, 3, 3), tiny);
    assert_eq!((l.attention_rows, l.attention), (1, 24.0 + ITEM + 24.0));
    assert_eq!(l.agents, 1.0 + 4.0 + 24.0 + 24.0 + 8.0);
}

/// AC-PANEL-28, AC-PANEL-43: a short window shrinks Agents first, then Attention, each to its minimum; Projects keeps
/// its header (a stored cap gave its rows away); below that the body needs more than it has (the panel scrolls).
#[test]
fn ac_panel_43_short_windows_shrink_agents_then_attention() {
    let caps = Caps {
        attention: Some(400),
        agents: Some(300),
    };
    // 1280×480: body 408.
    let short = |attention, agents, folded| Content {
        height: 408.0,
        panel: 448.0,
        ..content(attention, agents, folded)
    };
    let l = layout(M, &short(4, 14, 9), caps);
    // Attention keeps its 4 items (200): Agents gets the rest above the Projects header.
    assert_eq!(l.attention, 200.0);
    assert_eq!(l.agents, 408.0 - 24.0 - 12.0 - 200.0);
    assert_eq!(l.min_body, 408.0);
    // Shorter still: Agents at its minimum (header + one row), then Attention gives way.
    let shorter = Content {
        height: 228.0,
        ..short(4, 14, 9)
    };
    let l = layout(M, &shorter, caps);
    assert_eq!(l.agents, 61.0);
    assert_eq!((l.attention_rows, l.attention_more, l.attention), (1, 3, 92.0));
    // With room for two items Attention keeps them.
    let roomier = Content {
        height: 233.0,
        ..short(4, 14, 9)
    };
    let l = layout(M, &roomier, caps);
    assert_eq!((l.agents, l.attention_rows, l.attention), (61.0, 2, 136.0));
    // Far too short: both at their minimum, and the body needs more than it has.
    let tiny = Content {
        height: 100.0,
        ..short(4, 14, 9)
    };
    let l = layout(M, &tiny, caps);
    assert_eq!((l.attention_rows, l.agents), (1, 61.0));
    assert_eq!(l.min_body, 24.0 + ITEM + 24.0 + 12.0 + 24.0 + 61.0);
    // The default caps at 480: Attention ≤ 2 rows (AC-PANEL-28), and Projects keeps its three rows.
    let l = layout(M, &short(4, 14, 9), Caps::default());
    assert!(l.attention_rows <= ATTENTION_MAX_ROWS);
    assert_eq!(l.min_body, l.attention + 12.0 + 96.0 + l.agents);
    assert!(l.min_body <= 408.0);
}

/// AC-PANEL-42: dragging moves the boundary with the pointer and stops at the minimums and at the Projects header.
#[test]
fn ac_panel_42_drag_moves_and_clamps() {
    let c = content(4, 14, 12);
    let l = layout(M, &c, Caps::default());
    let mut drag = Drag::default();
    assert!(!drag.active() && !drag.moved(10.0) && drag.release().is_none());
    assert_eq!(drag.press(Split::Agents, 1, 500.0, M, &c, &l), Press::Began);
    assert!(drag.active());
    // Up by 120: Agents 120 px taller than its default cap.
    assert!(drag.moved(380.0));
    assert_eq!(drag.caps(Caps::default()).agents, Some(307 + 120));
    assert!(!drag.moved(380.0), "no move, no change");
    // Down by 400 from the press: Agents stops at its header plus one row.
    drag.moved(900.0);
    assert_eq!(drag.caps(Caps::default()).agents, Some(61));
    assert_eq!(drag.release(), Some((Split::Agents, 61)));
    assert!(!drag.active());
    // Attention down by 400: it may grow until only the Projects header is left.
    let caps = Caps {
        attention: None,
        agents: Some(61),
    };
    let l = layout(M, &c, caps);
    drag.press(Split::Attention, 1, 100.0, M, &c, &l);
    drag.moved(500.0);
    let grown = drag.caps(caps);
    assert_eq!(grown.agents, Some(61), "the other cap is kept");
    assert_eq!(grown.attention, Some((l.attention + 400.0) as u32));
    let shown = layout(M, &c, grown);
    assert_eq!(
        (shown.attention_rows, shown.attention_more, shown.attention),
        (4, 0, 200.0)
    );
    drag.moved(5000.0);
    assert_eq!(drag.caps(caps).attention, Some((728.0 - 24.0 - 12.0 - 61.0) as u32));
    drag.moved(-5000.0);
    assert_eq!(drag.caps(caps).attention, Some(24 + 44 + 24));
    drag.release();
    // Agents up as far as it goes: the Projects header is left below the drawn Attention.
    drag.press(Split::Agents, 1, 600.0, M, &c, &shown);
    drag.moved(-5000.0);
    let top = (728.0 - 24.0 - 12.0 - shown.attention) as u32;
    assert_eq!(drag.caps(caps).agents, Some(top));
    let tallest = layout(M, &c, drag.caps(grown));
    assert_eq!((tallest.agents, tallest.attention), (top as f32, shown.attention));
    drag.cancel();
    assert_eq!((drag.active(), drag.caps(caps)), (false, caps));
}

/// AC-PANEL-43: a double-click resets instead of dragging; reset and store touch one cap.
#[test]
fn ac_panel_43_double_click_and_reset() {
    let c = content(4, 14, 9);
    let l = layout(M, &c, Caps::default());
    let mut drag = Drag::default();
    drag.press(Split::Agents, 1, 500.0, M, &c, &l);
    assert_eq!(drag.press(Split::Agents, 2, 500.0, M, &c, &l), Press::Reset);
    assert!(!drag.active());
    let caps = Caps {
        attention: Some(150),
        agents: Some(200),
    };
    assert_eq!(
        reset(caps, Split::Agents),
        Caps {
            attention: Some(150),
            agents: None
        }
    );
    assert_eq!(
        reset(caps, Split::Attention),
        Caps {
            attention: None,
            agents: Some(200)
        }
    );
    assert_eq!(
        store(caps, Split::Attention, 90),
        Caps {
            attention: Some(90),
            agents: Some(200)
        }
    );
    assert_eq!(
        store(caps, Split::Agents, 90),
        Caps {
            attention: Some(150),
            agents: Some(90)
        }
    );
}

/// User 2026-12-17: a few agents are no limit, the Agents section grows past its rows with the drag and keeps the
/// stored height; the default stays content-sized.
#[test]
fn agents_grow_past_their_rows() {
    let c = content(0, 2, 2);
    let rows = 1.0 + 4.0 + 24.0 + 2.0 * 24.0 + 8.0;
    let l = layout(M, &c, Caps::default());
    assert_eq!(l.agents, rows, "content-sized by default");
    let mut drag = Drag::default();
    drag.press(Split::Agents, 1, 600.0, M, &c, &l);
    assert!(drag.moved(400.0), "up by 200");
    let caps = drag.caps(Caps::default());
    assert_eq!(caps.agents, Some((rows + 200.0) as u32));
    assert_eq!(layout(M, &c, caps).agents, rows + 200.0, "drawn as tall as dragged");
    assert!(drag.moved(700.0), "back down by 100 past the press");
    assert_eq!(layout(M, &c, drag.caps(Caps::default())).agents, 61.0);
    let (split, height) = drag.release().expect("a drag ran");
    let stored = store(Caps::default(), split, height + 300);
    assert_eq!(
        layout(M, &c, stored).agents,
        (height + 300) as f32,
        "a stored cap is the height"
    );
}

/// AC-PANEL-59: Pinned has a row for each pin up to its most, and the other sections share what is below it; in a short window
/// it gives way before they go below their smallest, down to one row. Without a pin nothing changes.
#[test]
fn pinned_stands_above_the_others() {
    let pinned = |pinned, height| Content {
        pinned,
        height,
        ..content(1, 3, 3)
    };
    let of = |pins, height| layout(M, &pinned(pins, height), Caps::default());
    let (none, two) = (of(0, 728.0), of(2, 728.0));
    assert_eq!(none.pinned, 0.0);
    assert_eq!(two.pinned, 24.0 + 2.0 * 24.0);
    assert_eq!((two.attention, two.agents), (none.attention, none.agents));
    assert_eq!(two.min_body, none.min_body + 72.0 + 12.0);
    assert_eq!(of(9, 728.0).pinned, 24.0 + 6.0 * 24.0, "the rest scrolls");
    // The others at their smallest: Attention's header and item, the gap, Projects' header and three rows, Agents' and one.
    let smallest = 24.0 + ITEM + 12.0 + 96.0 + 61.0;
    let short = of(4, smallest + 12.0 + 60.0);
    assert_eq!((short.pinned, short.agents), (60.0, 61.0));
    let shorter = of(4, smallest);
    assert_eq!(shorter.pinned, 48.0);
    assert!(shorter.min_body > smallest, "the panel scrolls");
}

/// A press where Projects already has no room to give: the drag cannot shrink the section below its minimum or
/// grow it at all.
#[test]
fn drag_without_room_stays_at_the_minimum() {
    let c = Content {
        height: 80.0,
        ..content(0, 14, 9)
    };
    let l = layout(M, &c, Caps::default());
    let mut drag = Drag::default();
    drag.press(Split::Agents, 1, 0.0, M, &c, &l);
    drag.moved(-300.0);
    assert_eq!(drag.caps(Caps::default()).agents, Some(61));
}

/// AC-PANEL-62: the agents' last words are drawn all or not at all: where every row fits with them under the cap, the user's
/// or the default one, and in the window; else the list is as tall as without any.
#[test]
fn last_words_take_only_room_that_is_left() {
    let spoken = |agents, words, panel: f32| Content {
        words,
        panel,
        height: panel - 40.0,
        ..content(0, agents, agents)
    };
    // 5 rows are 157 px; 40 % of 768 is 307.
    let l = layout(M, &spoken(5, 80.0, 768.0), Caps::default());
    assert!(l.words && l.agents == 237.0, "{l:?}");
    let l = layout(M, &spoken(10, 80.0, 768.0), Caps::default());
    assert!(
        !l.words && l.agents == 277.0 && !l.folded,
        "no row folds or scrolls for them: {l:?}"
    );
    // The user made the list as tall as it takes, or not quite.
    for (height, words) in [(357, true), (356, false)] {
        let caps = Caps {
            agents: Some(height),
            ..Caps::default()
        };
        let l = layout(M, &spoken(10, 80.0, 768.0), caps);
        assert_eq!((l.words, l.agents), (words, height as f32));
    }
    // A short window gives the rows first.
    let short = Content {
        height: 300.0,
        ..spoken(5, 80.0, 768.0)
    };
    assert!(!layout(M, &short, Caps::default()).words);
    assert!(
        !layout(M, &spoken(5, 0.0, 768.0), Caps::default()).words,
        "nobody said anything"
    );
}
