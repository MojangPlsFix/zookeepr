//! The strip layout for a width: [`LayoutInput::layout`].

use super::*;

fn layout(chrome: Chrome, label: Option<f32>, content: f32, width: f32) -> StripLayout {
    let input = LayoutInput {
        chrome,
        add: true,
        nav: 0.0,
        label_width: label,
        zoom_width: None,
        files: Files::default(),
        content,
        pinned: 0.0,
        active: None,
        edges: Edges::default(),
    };
    input.layout(width, &mut Scroll::default())
}

/// The terminal zoom label (`vm::zoom_indicator`) takes the right end of the drag gap, left of the caption
/// buttons; tabs that overflow leave it its room and the gap beside it.
#[test]
fn the_zoom_label_sits_at_the_gap_end_and_tabs_leave_it_room() {
    let with = |chrome, content, width| {
        LayoutInput {
            chrome,
            add: true,
            nav: 0.0,
            label_width: None,
            zoom_width: Some(46.0),
            files: Files::default(),
            content,
            pinned: 0.0,
            active: None,
            edges: Edges::default(),
        }
        .layout(width, &mut Scroll::default())
    };
    let l = with(Chrome::Windows, 364.0, 970.0);
    assert_eq!(l.zoom, Some(Span { x: 786.0, w: 46.0 }));
    assert_eq!(l.drag, Span { x: 396.0, w: 390.0 });
    assert_eq!(l.caption.map(|c| c[0].x), Some(832.0));
    assert_eq!(
        l.hit(800.0, 16.0),
        Hit::Client,
        "the label is a client region, not caption"
    );
    assert_eq!(l.hit(500.0, 16.0), Hit::Caption);
    // Overflowing tabs keep the label and the least drag gap.
    let l = with(Chrome::Windows, 2000.0, 970.0);
    assert_eq!(l.viewport.w, 970.0 - 32.0 - 46.0 - 138.0 - 46.0);
    assert_eq!(l.zoom, Some(Span { x: 786.0, w: 46.0 }));
    assert_eq!(
        l.drag,
        Span {
            x: l.add.right(),
            w: MIN_DRAG_GAP
        }
    );
    // Server decorations: the label ends at the strip's right edge.
    let l = with(Chrome::LinuxServer, 2000.0, 970.0);
    assert_eq!(l.zoom, Some(Span { x: 924.0, w: 46.0 }));
    assert_eq!(l.viewport.w, 970.0 - 32.0 - 46.0);
    assert_eq!(l.drag.w, 0.0);
    // Without the label nothing changes; in a strip too narrow for it, it gives way to the drag gap (AC-TABS-27).
    assert_eq!(layout(Chrome::Windows, None, 364.0, 970.0).zoom, None);
    let l = with(Chrome::Windows, 2000.0, 200.0);
    assert_eq!(l.zoom, Some(Span { x: 62.0, w: 0.0 }));
    assert_eq!(l.drag, Span { x: 38.0, w: 24.0 });
}

#[test]
fn ac_tabs_07_add_follows_tabs_caption_at_right_end() {
    let l = layout(Chrome::Windows, None, 364.0, 970.0);
    assert_eq!(l.label, None);
    assert_eq!(l.viewport, Span { x: 0.0, w: 364.0 });
    assert_eq!(l.add, Span { x: 364.0, w: 32.0 });
    assert_eq!(
        l.drag,
        Span {
            x: 396.0,
            w: 970.0 - 138.0 - 396.0
        }
    );
    assert_eq!(
        l.caption,
        Some([
            Span { x: 832.0, w: 46.0 },
            Span { x: 878.0, w: 46.0 },
            Span { x: 924.0, w: 46.0 },
        ])
    );
    // The collapsed-panel label comes first.
    let l = layout(Chrome::LinuxClient, Some(80.0), 364.0, 970.0);
    assert_eq!(l.label, Some(Span { x: 0.0, w: 80.0 }));
    assert_eq!(l.viewport, Span { x: 80.0, w: 364.0 });
    assert_eq!(l.add.x, 444.0);
}

/// AC-STATE-01: without a project the strip draws no `+`: the drag gap starts right after the tabs, and
/// overflowing tabs get its square too.
#[test]
fn ac_state_01_no_project_strip_has_no_add() {
    let input = |content| LayoutInput {
        chrome: Chrome::Windows,
        add: false,
        nav: 0.0,
        label_width: None,
        zoom_width: None,
        files: Files::default(),
        content,
        pinned: 0.0,
        active: None,
        edges: Edges::default(),
    };
    let l = input(364.0).layout(970.0, &mut Scroll::default());
    assert_eq!(l.add, Span { x: 364.0, w: 0.0 });
    assert_eq!(
        l.drag,
        Span {
            x: 364.0,
            w: 970.0 - 138.0 - 364.0
        }
    );
    let l = input(2000.0).layout(970.0, &mut Scroll::default());
    assert_eq!(l.viewport.w, 970.0 - 138.0 - MIN_DRAG_GAP);
    let strip = TabStrip::new(StripInput { add: false, ..c3() });
    assert!(!strip.add() && !strip.layout_input(None).add);
    assert!(TabStrip::new(c3()).add());
}

#[test]
fn ac_tabs_08_server_decorations_draw_no_caption() {
    let l = layout(Chrome::LinuxServer, None, 364.0, 970.0);
    assert_eq!(l.caption, None);
    assert_eq!(l.drag, Span { x: 396.0, w: 574.0 });
    // Overflowing tabs then use the whole width but `+`.
    let l = layout(Chrome::LinuxServer, None, 2000.0, 970.0);
    assert_eq!(l.viewport.w, 938.0);
    assert_eq!(l.drag.w, 0.0);
    assert!(!Chrome::LinuxServer.caption_buttons());
    assert!(Chrome::LinuxClient.caption_buttons() && Chrome::Windows.caption_buttons());
    assert!(Chrome::LinuxClient.client_caption());
    assert!(!Chrome::Windows.client_caption() && !Chrome::LinuxServer.client_caption());
}

#[test]
fn ac_tabs_22_overflow_shrinks_viewport_keeps_drag_gap() {
    let l = layout(Chrome::Windows, None, 2000.0, 970.0);
    assert_eq!(
        l.viewport,
        Span {
            x: 0.0,
            w: 970.0 - 32.0 - 46.0 - 138.0
        }
    );
    assert_eq!(l.add.x, l.viewport.right());
    assert_eq!(
        l.drag,
        Span {
            x: l.add.right(),
            w: MIN_DRAG_GAP
        }
    );
}

/// AC-TABS-27: in a narrow strip the caption buttons still end at its right edge; the label gives way first, then
/// the tabs, and nothing goes negative.
#[test]
fn ac_tabs_27_caption_buttons_stay_inside_a_narrow_strip() {
    use crate::vm::panel::work_min_width;
    // The arrows, `+` and one tab with its sign (AC-TABS-45).
    assert_eq!(
        work_min_width(Chrome::Windows),
        3.0 * 46.0 + 24.0 + 64.0 + 32.0 + 115.0 + 42.0
    );
    assert_eq!(work_min_width(Chrome::LinuxServer), 64.0 + 32.0 + 115.0 + 42.0);
    let work_min = 3.0 * 46.0 + 46.0 + 32.0 + 88.0;
    // At the work column's minimum one tab, `+`, the drag gap and the caption buttons fit side by side.
    // Too narrow for the sign, the name and the cross of the tab in front: the drag gap gives what it can.
    let l = layout(Chrome::Windows, None, 2000.0, work_min);
    assert_eq!(l.viewport.w, 166.0 - 32.0 - NARROW_DRAG_GAP);
    assert_eq!(l.drag.w, NARROW_DRAG_GAP);
    let l = layout(Chrome::Windows, None, 2000.0, work_min + 15.0);
    assert_eq!((l.viewport.w, l.drag.w), (FRONT_MIN_WIDTH, 34.0));
    let l = layout(Chrome::Windows, None, 80.0, work_min);
    assert_eq!((l.viewport.w, l.drag.w), (80.0, 54.0), "a short one needs none of it");
    let l = layout(Chrome::Windows, None, 2000.0, work_min);
    assert_eq!(l.caption.map(|c| c[2].right()), Some(work_min));
    // The collapsed label shrinks so one tab keeps its minimum width.
    let l = layout(Chrome::Windows, Some(150.0), 2000.0, work_min + 100.0);
    assert_eq!(l.label.map(|s| s.w), Some(100.0));
    assert_eq!(l.viewport.w, TAB_MIN_WIDTH);
    let l = layout(Chrome::Windows, Some(150.0), 50.0, work_min + 100.0);
    assert_eq!(l.label.map(|s| s.w), Some(138.0), "a narrower tab leaves more");
    assert_eq!(l.caption.map(|c| c[2].right()), Some(work_min + 100.0));
    // Narrower than the chrome: the label has no room and the tabs next to none, the caption buttons still end at the edge.
    let l = layout(Chrome::Windows, Some(100.0), 2000.0, 200.0);
    assert_eq!(l.label, Some(Span { x: 0.0, w: 0.0 }));
    assert_eq!(l.viewport, Span { x: 0.0, w: 6.0 });
    assert_eq!(l.drag, Span { x: 38.0, w: 24.0 });
    assert_eq!(l.caption.map(|c| (c[0].x, c[2].right())), Some((62.0, 200.0)));
    let l = layout(Chrome::Windows, None, 2000.0, 100.0);
    assert_eq!(l.caption.map(|c| c[0].x), Some(0.0), "nothing negative");
    assert_eq!(l.drag.w, 0.0);
    // The zoom label gives way first, then the collapsed-panel label: one tab, `+` and the drag gap keep theirs.
    let both = |label, width| {
        LayoutInput {
            chrome: Chrome::Windows,
            add: true,
            nav: 0.0,
            label_width: Some(label),
            zoom_width: Some(46.0),
            files: Files::default(),
            content: 2000.0,
            pinned: 0.0,
            active: None,
            edges: Edges::default(),
        }
        .layout(width, &mut Scroll::default())
    };
    let l = both(40.0, work_min + 100.0);
    assert_eq!((l.label.map(|s| s.w), l.zoom.map(|z| z.w)), (Some(40.0), Some(46.0)));
    assert_eq!(l.viewport.w, 266.0 - 40.0 - 32.0 - 46.0 - 46.0);
    let l = both(80.0, work_min + 100.0);
    assert_eq!((l.label.map(|s| s.w), l.zoom.map(|z| z.w)), (Some(80.0), Some(20.0)));
    let l = both(150.0, work_min + 100.0);
    assert_eq!((l.label.map(|s| s.w), l.zoom.map(|z| z.w)), (Some(100.0), Some(0.0)));
    assert_eq!((l.viewport.w, l.drag.w), (TAB_MIN_WIDTH, MIN_DRAG_GAP));
    assert_eq!(l.caption.map(|c| c[2].right()), Some(work_min + 100.0));
    // Collapsed for want of room, the label has no show-panel tool.
    assert!(TabStrip::new(c3()).panel_toggle());
    let squeezed = StripInput {
        worktree_label: Some("fix-pty".into()),
        panel_toggle: false,
        ..c3()
    };
    assert!(!TabStrip::new(squeezed).panel_toggle());
}

/// AC-TABS-45: the arrows' room comes off the front of the strip and nothing else moves: what stands at its end stays there,
/// and the first tab, pinned or not, comes right behind them.
#[test]
fn ac_tabs_45_the_arrows_stand_before_everything() {
    let strip = |nav: f32, width: f32, pinned: f32, label: Option<f32>| {
        LayoutInput {
            chrome: Chrome::Windows,
            add: true,
            nav,
            label_width: label,
            zoom_width: Some(46.0),
            files: Files::default(),
            content: 600.0,
            pinned,
            active: None,
            edges: Edges::default(),
        }
        .layout(width, &mut Scroll::default())
    };
    for (pinned, label) in [(0.0, None), (120.0, None), (0.0, Some(80.0)), (120.0, Some(80.0))] {
        for width in [1000.0, 700.0, 390.0] {
            let (without, with) = (
                strip(0.0, width - NAV_WIDTH, pinned, label),
                strip(NAV_WIDTH, width, pinned, label),
            );
            let moved = |span: Span| Span {
                x: span.x + NAV_WIDTH,
                ..span
            };
            assert_eq!(with.label, without.label.map(moved));
            assert_eq!(with.pinned, without.pinned.map(moved));
            assert_eq!(with.viewport, moved(without.viewport));
            assert_eq!(with.add, moved(without.add));
            assert_eq!(with.zoom, without.zoom.map(moved));
            assert_eq!(with.caption, without.caption.map(|c| c.map(moved)));
        }
    }
    // In a narrow strip the zoom label goes, then the panel's label; the arrows and one tab stay.
    let l = strip(NAV_WIDTH, 390.0, 0.0, Some(80.0));
    assert_eq!((l.label.map(|s| s.w), l.zoom.map(|z| z.w)), (Some(22.0), Some(0.0)));
    assert_eq!(
        (l.viewport.x, l.viewport.w),
        (NAV_WIDTH + 22.0, 93.0),
        "5 px of the drag gap"
    );
}

#[test]
fn ac_tabs_09_windows_hit_test() {
    let l = layout(Chrome::Windows, None, 364.0, 970.0);
    for (x, y, want) in [
        (10.0, 16.0, Hit::Client),  // a tab
        (380.0, 16.0, Hit::Client), // `+`
        (395.9, 16.0, Hit::Client),
        (396.0, 16.0, Hit::Caption), // the drag gap starts at `+`'s right edge
        (600.0, 0.0, Hit::Caption),
        (831.9, 31.9, Hit::Caption),
        (832.0, 16.0, Hit::Min),
        (877.9, 16.0, Hit::Min),
        (878.0, 16.0, Hit::Max),
        (924.0, 16.0, Hit::Close),
        (969.9, 16.0, Hit::Close),
        (970.0, 16.0, Hit::Client), // beyond the strip
        (600.0, 32.0, Hit::Client), // below it
        (600.0, -0.1, Hit::Client),
        (-1.0, 16.0, Hit::Client),
    ] {
        assert_eq!(l.hit(x, y), want, "({x}, {y})");
    }
    // Without caption buttons the gap is still a drag region and nothing is a button.
    let l = layout(Chrome::LinuxServer, None, 364.0, 970.0);
    assert_eq!(l.hit(969.0, 16.0), Hit::Caption);
    assert_eq!(l.hit(396.0, 16.0), Hit::Caption);
}

/// "Files and changes" in the strip: its button at the end of what the sidebar leaves. In a
/// narrow strip the numbers go first, then the button; the tabs and the gap to move the window by keep their room.
#[test]
fn the_files_have_their_button() {
    let at = |width, sidebar| {
        LayoutInput {
            chrome: Chrome::Windows,
            add: true,
            nav: 0.0,
            label_width: None,
            zoom_width: None,
            files: Files {
                button: Some((90.0, 32.0)),
                sidebar,
            },
            content: 200.0,
            pinned: 0.0,
            active: None,
            edges: Edges::default(),
        }
        .layout(width, &mut Scroll::default())
    };
    let l = at(1_000.0, 0.0);
    assert_eq!(l.add.x, 200.0);
    assert_eq!(
        l.button,
        Some((
            Span {
                x: 1_000.0 - 138.0 - 90.0,
                w: 90.0
            },
            true
        ))
    );
    assert_eq!(l.drag.right(), 772.0);
    // Open, the sidebar's head and the caption buttons share the strip's end.
    let l = at(1_000.0, 320.0);
    assert_eq!(l.button.map(|(span, _)| span.right()), Some(680.0));
    assert_eq!(l.caption.map(|c| c[2].right()), Some(1_000.0));
    let least = 138.0 + 32.0 + 46.0 + 88.0;
    assert_eq!(
        at(least + 89.0, 0.0).button.map(|(span, numbers)| (span.w, numbers)),
        Some((32.0, false))
    );
    let l = at(least + 31.0, 0.0);
    assert_eq!((l.button, l.drag.w), (None, 46.0));
    assert!(l.viewport.w >= 88.0);
}

/// AC-TABS-35: the active tab stands clear of the numbers, at either end; the first and the last tab reach the strip's own
/// ends, where nothing is hidden beyond them.
#[test]
fn the_active_tab_stands_clear_of_the_numbers() {
    let input = |active: usize| {
        let span = |tab: usize| Span {
            x: tab as f32 * 100.0,
            w: 100.0,
        };
        let tabs = (0..20).map(|tab| Lined {
            tab,
            span: span(tab),
            status: None,
            sign: false,
        });
        LayoutInput {
            chrome: Chrome::LinuxServer,
            add: true,
            nav: 0.0,
            label_width: None,
            zoom_width: None,
            files: Files::default(),
            content: 2000.0,
            pinned: 0.0,
            active: Some((format!("t_{active}"), span(active))),
            edges: Edges {
                tabs: tabs.collect(),
                width: 42.0,
                one: false,
            },
        }
    };
    let mut scroll = Scroll::default();
    let mut shown = |active: usize| {
        let l = input(active).layout(632.0, &mut scroll);
        assert_eq!(l.viewport.w, 600.0);
        let counts = l.more.map(|more| more.map_or(0, |more| more.count));
        (l.offset, counts)
    };
    assert_eq!(shown(0), (0.0, [0, 14]));
    // 10 ends where the right number begins; 5 has less than its icon beside the left one.
    assert_eq!(shown(10), (1100.0 + 42.0 - 600.0, [6, 9]));
    assert_eq!(shown(6), (542.0, [6, 9]), "clear already");
    // 5 begins where the left one ends.
    assert_eq!(shown(5), (500.0 - 42.0, [5, 10]));
    assert_eq!(shown(19), (1400.0, [14, 0]));
}

/// AC-TABS-43: pinned tabs stand still at the left of what scrolls. Where they would leave the others no room, all scroll.
#[test]
fn pinned_tabs_stand_still() {
    let input = |active: usize| {
        let span = |tab: usize| Span {
            x: tab as f32 * 100.0,
            w: 100.0,
        };
        let tabs = (0..12).map(|tab| Lined {
            tab,
            span: span(tab),
            status: None,
            sign: false,
        });
        LayoutInput {
            chrome: Chrome::LinuxServer,
            add: true,
            nav: 0.0,
            label_width: Some(50.0),
            zoom_width: None,
            files: Files::default(),
            content: 1200.0,
            pinned: 200.0,
            active: Some((format!("t_{active}"), span(active))),
            edges: Edges {
                tabs: tabs.collect(),
                width: 42.0,
                one: false,
            },
        }
    };
    let mut scroll = Scroll::default();
    let l = input(11).layout(682.0, &mut scroll);
    assert_eq!(l.pinned, Some(Span { x: 50.0, w: 200.0 }));
    assert_eq!((l.viewport, l.add.x), (Span { x: 250.0, w: 400.0 }, 650.0));
    // The last one ends where the number begins.
    assert_eq!(l.offset, 1200.0 + 42.0 - 400.0);
    assert_eq!(l.more.map(|more| more.map(|more| more.count)), [None, Some(6)]);
    // A pinned one in front moves nothing.
    assert_eq!(input(0).layout(682.0, &mut scroll).offset, 842.0);
    // The pointer means the pinned one it is over, else what is scrolled there.
    assert_eq!((l.content_x(60.0), l.content_x(260.0)), (10.0, 852.0));
    let narrow = input(0).layout(400.0, &mut Scroll::default());
    assert_eq!((narrow.pinned, narrow.viewport.x), (None, 50.0));
}

/// AC-TABS-02: a strip narrower than the tab in front cuts its title, not its close button.
#[test]
fn the_tab_in_front_is_no_wider_than_what_is_seen_of_the_tabs() {
    let input = |file_width: f32, sign: bool| {
        let widths = [120.0, file_width, 88.0];
        let mut x = 0.0;
        let tabs = widths.into_iter().enumerate().map(|(tab, w)| {
            let span = Span { x, w };
            x += w;
            Lined {
                tab,
                span,
                status: None,
                sign,
            }
        });
        let tabs: Vec<Lined> = tabs.collect();
        LayoutInput {
            chrome: Chrome::LinuxServer,
            add: true,
            nav: 0.0,
            label_width: None,
            zoom_width: None,
            files: Files::default(),
            content: x,
            pinned: 0.0,
            active: Some(("file".into(), tabs[1].span)),
            edges: Edges {
                tabs,
                width: 30.0,
                one: false,
            },
        }
    };
    let file = Span { x: 120.0, w: 200.0 };
    let last = Span { x: 320.0, w: 88.0 };
    let l = input(200.0, false).layout(232.0, &mut Scroll::default());
    assert_eq!((l.viewport.w, l.squeeze.drawn(file).w), (200.0, 140.0), "both numbers");
    assert_eq!(l.offset, 90.0, "it stands between them");
    assert_eq!(l.squeeze.drawn(last), Span { x: 260.0, w: 88.0 });
    assert_eq!(l.content_x(171.0), 321.0, "where the last one is dragged");
    let l = input(200.0, false).layout(140.0, &mut Scroll::default());
    assert_eq!(l.squeeze.drawn(file).w, TAB_MIN_WIDTH);
    let l = input(200.0, true).layout(150.0, &mut Scroll::default());
    assert_eq!(l.squeeze.drawn(file).w, TAB_MIN_WIDTH + 22.0, "a sign has its own room");
    let l = input(200.0, true).layout(132.0, &mut Scroll::default());
    assert_eq!(l.squeeze.drawn(file).w, 200.0, "the name goes before the cross");
    for (w, width) in [(130.0, 232.0), (200.0, 440.0)] {
        let l = input(w, false).layout(width, &mut Scroll::default());
        assert_eq!(l.squeeze.drawn(Span { x: 120.0, w }).w, w, "it has the room");
    }
}
