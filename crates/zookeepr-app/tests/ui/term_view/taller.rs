//! A taller window (AC-TERM-22): whether the app's mirror of a terminal brings scrollback down, by its core's OS.

use zookeepr_app::conn::{Item, StreamFrame};

use crate::harness::{Backend, Scenario, case, render::Driver};
use crate::narrow::resize_to;
use crate::tree::root_of;

/// The first row of the visible terminal, counted from the top of its scrollback, and how many rows it shows: with 200
/// lines above the prompt, then with the window 200 px taller.
fn grown(scenario: &str) -> [(u64, u64); 2] {
    let mut d = Scenario::new(scenario).backend(Backend::NoGpu).open();
    d.settle_cores();
    let root = root_of(&mut d);
    let (id, stream) = d.cx.update(|cx| {
        let root = root.read(cx);
        let id = root.active_tab().expect("a visible tab").to_owned();
        let stream = root.stream_of(&id).expect("attached");
        (id, stream)
    });
    let shown = |d: &mut Driver| {
        d.capture();
        d.cx.update(|cx| {
            let view = root.read(cx).terminal_view(&id).expect("a mirror").read(cx);
            let bar = view.scrollbar().expect("scrollbar");
            (bar.offset, bar.len)
        })
    };
    let lines: String = (1..=200).map(|n| format!("line {n}\r\n")).collect();
    d.deliver(Item::Stream {
        stream,
        frame: StreamFrame::Data(format!("{lines}$ ").into_bytes()),
    });
    // The stream ends, so nothing answers the resize: the fixture's program would print its screen again.
    d.deliver(Item::Stream {
        stream,
        frame: StreamFrame::Close(None),
    });
    let before = shown(&mut d);
    let (width, height) = d.logical;
    resize_to(&mut d, (width, height + 200.0));
    d.logical = (width, height + 200.0);
    let after = shown(&mut d);
    assert!(after.1 > before.1 + 5, "{before:?}, then {after:?}");
    [before, after]
}

#[test]
fn a_taller_window_keeps_the_first_row_of_a_windows_terminal() {
    case(
        "a_taller_window_keeps_the_first_row_of_a_windows_terminal",
        Some("AC-TERM-22"),
        "s-env-native",
        "interact",
        || {
            let [before, after] = grown("s-env-native");
            assert_eq!(after.0, before.0);
        },
    );
}

#[test]
fn a_taller_window_shows_more_scrollback_of_a_linux_terminal() {
    case(
        "a_taller_window_shows_more_scrollback_of_a_linux_terminal",
        Some("AC-TERM-22"),
        "c3-main",
        "interact",
        || {
            let [before, after] = grown("c3-main");
            assert_eq!(
                after.0 + after.1,
                before.0 + before.1,
                "the prompt stays on the last row"
            );
        },
    );
}
