//! Keyboard scrolling (user decision 2026-12-22): the `scroll.*` chords and prompt jumps over a fed terminal view,
//! and the chords through the real root and a real core.

use zookeepr_app::vm::{keymap::Keymap, scroll_step::ScrollStep};
use zookeepr_vt::text::Scrollbar;

use crate::conn::{App, Home};
use crate::term_view::{SMALL, Term, open};

const CHORDS: &str = "ctrl-shift-pageup ctrl-shift-pagedown ctrl-shift-home ctrl-shift-end";

fn bar(t: &mut Term) -> Scrollbar {
    t.update(|v, _| v.scrollbar().expect("scrollbar"))
}

fn step(t: &mut Term, step: ScrollStep) -> u64 {
    t.update(|v, cx| v.scroll_step(step, cx));
    bar(t).offset
}

/// AC-TERM-13: the prompt jumps go from OSC 133 mark to mark and back to the output, sending nothing.
#[test]
fn ac_term_13_prompt_steps_jump_between_shell_prompts() {
    let mut t = open();
    let blocks: String = (0..12)
        .map(|i| format!("\x1b]133;A\x1b\\$ {i}\x1b]133;B\x1b\\\r\n\x1b]133;C\x1b\\a\r\nb\r\n"))
        .collect();
    t.feed(&blocks);
    let bottom = bar(&mut t).offset;
    // A prompt starts every third row.
    let above = (bottom - 1) / 3 * 3;
    assert_eq!(step(&mut t, ScrollStep::PreviousPrompt), above);
    assert_eq!(step(&mut t, ScrollStep::PreviousPrompt), above - 3);
    assert_eq!(step(&mut t, ScrollStep::NextPrompt), above);
    assert_eq!(step(&mut t, ScrollStep::NextPrompt), bottom);
    assert!(t.take_sent().is_empty());
}

/// AC-KEY-16: over the scrollback the chords are the app's, so the program receives nothing, with mouse reporting
/// too; typing returns to the output. On the alternate screen the program gets the plain scroll key instead, and
/// nothing for a prompt jump. A chord bound to `"none"` is the program's.
#[test]
fn ac_key_16_scroll_chords_reach_only_a_fullscreen_program() {
    let mut t = open();
    t.feed(&(0..60).map(|i| format!("line {i}\r\n")).collect::<String>());
    t.feed("\x1b[?1000h\x1b[?1006h");
    let bottom = bar(&mut t);
    assert_eq!(step(&mut t, ScrollStep::PageUp), bottom.offset - (bottom.len - 1));
    t.driver.keys("a");
    assert_eq!(bar(&mut t).offset, bottom.offset, "typing follows the output");
    t.take_sent();
    t.driver.keys(CHORDS);
    assert!(t.take_sent().is_empty());
    t.feed("\x1b[?1000l\x1b[?1049h");
    let alternate = bar(&mut t);
    for s in [ScrollStep::PreviousPrompt, ScrollStep::NextPrompt] {
        assert_eq!(step(&mut t, s), alternate.offset, "{s:?}");
    }
    assert!(t.take_sent().is_empty(), "no key stands for a prompt jump");
    t.driver.keys(CHORDS);
    assert!(t.take_sent().is_empty(), "the view leaves the chord itself to the app");
    let ends = [
        ScrollStep::PageUp,
        ScrollStep::PageDown,
        ScrollStep::Top,
        ScrollStep::Bottom,
    ];
    for s in ends {
        assert_eq!(step(&mut t, s), alternate.offset, "{s:?}");
    }
    assert_eq!(t.take_sent().concat(), b"\x1b[5~\x1b[6~\x1b[1;5H\x1b[1;5F");
    t.feed("\x1b[?1049l");
    for s in ends {
        step(&mut t, s);
    }
    assert!(t.take_sent().is_empty(), "back on the normal screen");

    let keys = [("scroll.page_up".to_owned(), "none".to_owned())].into();
    let (keymap, warnings) = Keymap::from_config(&keys, []);
    assert!(warnings.is_empty(), "{warnings:?}");
    let mut t = Term::open(1.0, SMALL, keymap, false);
    t.driver.keys("ctrl-shift-pageup");
    assert_eq!(t.take_sent(), [b"\x1b[5;6~".to_vec()]);
}

fn viewport(app: &mut App) -> Scrollbar {
    app.read(|r, cx| {
        let view = r
            .active_tab()
            .and_then(|id| r.terminal_view(id))
            .expect("a visible terminal");
        view.read(cx).scrollbar().expect("scrollbar")
    })
}

/// AC-KEY-16 through the root and a real core: each chord moves the visible tab's viewport.
#[test]
fn ac_key_16_scroll_chords_move_the_visible_terminal() {
    let mut home = Home::new();
    let mut app = App::open_with_config(&home, Some(crate::harness::fake_core::config(Vec::new())));
    app.connected(&mut home);
    // PowerShell on Windows, the login shell elsewhere.
    let count = if cfg!(windows) { "1..200" } else { "seq 1 200" };
    app.new_tab_and_run(&format!("{count}; echo end"), "end");
    let bottom = viewport(&mut app);
    let page = bottom.len - 1;
    let mut to = |keys: &str| {
        app.driver.keys(keys);
        viewport(&mut app).offset
    };
    assert_eq!(to("ctrl-shift-pageup"), bottom.offset - page);
    assert_eq!(to("ctrl-shift-pagedown"), bottom.offset);
    assert_eq!(to("ctrl-shift-home"), 0);
    assert_eq!(to("ctrl-shift-pageup"), 0);
    assert_eq!(to("ctrl-shift-pagedown"), page);
    assert_eq!(to("ctrl-shift-end"), bottom.offset);
    assert_eq!(to("ctrl-shift-pagedown"), bottom.offset);

    // Covered by the settings page, the terminal neither scrolls nor gets a key.
    app.driver.capture();
    app.driver.click("rail.config");
    assert!(app.read(|r, _| r.settings().is_some()));
    app.driver.keys("ctrl-shift-pageup ctrl-shift-home");
    assert_eq!(viewport(&mut app).offset, bottom.offset);
}
