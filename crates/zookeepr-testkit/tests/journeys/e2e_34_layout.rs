//! E2E-34 · A German keyboard: the real app against a real daemon with `ZOOKEEPR_TEST_KEYBOARD_LAYOUT=de`, so the
//! keymap is matched as that layout delivers its keys (PLAN §Keybindings, layout rule) and the journey presses keys
//! by the US key at their place (`AppDriver::press`). AltGr characters reach the program as text, a
//! `Ctrl+Shift+<digit>` no action binds reaches the program as the key the layout sends, the zoom chords are the
//! app's on the keys that type `+`, `=` and `-`, and `Ctrl+Shift+]`, `Ctrl+Shift+[` (the `Ü` key) and the quick-launch digits work by position.
//! Typed keys change only the visible tab's screen (I7); the §2.14 invariants run after every step.
//!
//! GPUI cannot type on a layout in a headless window, so the keystrokes a layout delivers are the vendored
//! platform mappers' pinned ones (`vm::e2e_control::Layout`); what the journey proves is that the real app, with
//! the real terminal input path and PTY, does the right thing with them.

use serde_json::{Value, json};
use zookeepr_testkit::{GitFixture, Must, zk_journey};

use crate::app_steps::connected;
use crate::env_steps::{main_worktree, open_worktree, repo};
use crate::git_steps::{id_of, ok, s, until};
use crate::keys_steps::{
    CTRL_SLASH, X, altgr_line, arm_reader, launch_german, press_opens_tab, reader_got, tab_ids, tab_screen,
    terminal_zoom,
};

/// Nothing but the visible tab's screen changed: the same tabs, no overlay, and the hidden tab's mirror is
/// byte-identical to `hidden_before` (I7).
#[track_caller]
fn only_the_visible_tab_moved(state: &Value, tabs: &[String], hidden: &str, hidden_before: &Value) {
    assert_eq!(tab_ids(state), tabs, "no tab opened or closed: {state:#}");
    assert!(
        state["palette"].is_null() && state["dialog"].is_null(),
        "an overlay opened: {state:#}"
    );
    assert_eq!(
        &tab_screen(state, hidden),
        hidden_before,
        "I7: a hidden tab's screen changed: {state:#}"
    );
}

zk_journey! {
    id = "E2E-34", milestone = "M3", platforms = "linux,windows", tier = "fast",
    fn e2e_34_german_layout_chords(j) {
        let inst = j.instance(|b| b.git_fixture());
        let r = repo(&inst, "app");
        ok(&inst, &["project", "add", s(&r.root)]);
        let main = main_worktree(&inst, "app");
        let second = id_of(&ok(&inst, &["worktree", "create", "wt-two", "--project", "app"])["worktree"]);
        let mut app = launch_german(&inst);
        connected(&mut app);
        open_worktree(&mut app, &main);
        // Quick launch by position: on this keyboard the shell chord is `Ctrl+Shift+1`, arriving as `Ctrl+!`.
        let hidden = press_opens_tab(&mut app, "ctrl-shift-1");
        let visible = press_opens_tab(&mut app, "ctrl-shift-1");
        app.check_invariants();
        let tabs = vec![hidden.clone(), visible];
        let hidden_before = tab_screen(&app.query(), &hidden);
        assert!(hidden_before.is_array(), "the hidden tab keeps its mirror: {hidden_before}");

        j.step("AltGr characters (@ € { } \\ ~) are text: they reach the visible shell, no chord fires", &["AC-KEY-03"], || {
            altgr_line(
                &mut app,
                "zk",
                "altgr-q altgr-e altgr-7 altgr-0 altgr-- altgr-]",
                "$((6*7))",
                "zk@€{}\\~42",
            );
            let state = app.check_invariants();
            only_the_visible_tab_moved(&state, &tabs, &hidden, &hidden_before);
        });
        j.step("Ctrl+Shift+7 binds nothing: it reaches the program as Ctrl+/", &["AC-KEY-03"], || {
            arm_reader(&mut app, 1);
            app.press("ctrl-shift-7");
            assert_eq!(reader_got(&mut app, 1), CTRL_SLASH, "the program read another key");
            let state = app.check_invariants();
            only_the_visible_tab_moved(&state, &tabs, &hidden, &hidden_before);
        });
        j.step("Ctrl++ (the + key), Ctrl+= (Shift+0) and Ctrl+- (the - key) zoom and never reach the program; Ctrl+0 resets", &[
            "AC-KEY-02",
        ], || {
            let before = terminal_zoom(&app.query());
            assert_eq!(before, 0, "starts at 100 %");
            let mut n = 1;
            for (chord, zoom) in [("ctrl-]", 1), ("ctrl-shift-0", 2), ("ctrl-/", 1), ("ctrl-0", 0)] {
                n += 1;
                arm_reader(&mut app, n);
                app.press(chord);
                until(&mut app, &format!("{chord} zooms to step {zoom}"), |state| {
                    (terminal_zoom(state) == zoom).then_some(())
                });
                // The next plain key is the program's first: the chord was the app's alone.
                app.type_text("x");
                assert_eq!(reader_got(&mut app, n), X, "{chord} reached the program");
                let state = app.check_invariants();
                only_the_visible_tab_moved(&state, &tabs, &hidden, &hidden_before);
            }
        });
        j.step("Ctrl+Shift+] selects the next worktree and Ctrl+Shift+1 opens a shell there, by position", &[
            "AC-KEY-10", "AC-TABS-25",
        ], || {
            let state = app.query();
            assert_eq!(state["selected_worktree"], json!(main));
            app.press("ctrl-shift-]");
            app.wait(json!({"path": "$.selected_worktree", "eq": second}));
            let opened = press_opens_tab(&mut app, "ctrl-shift-1");
            let state = app.check_invariants();
            assert_eq!(state["selected_worktree"], json!(second), "{state:#}");
            assert_eq!(state["facts"]["strip"], json!([opened]), "the worktree's strip: {state:#}");
            assert_eq!(
                ok(&inst, &["terminal", "list", "--worktree", &second])
                    .as_array()
                    .must("terminals")
                    .iter()
                    .map(id_of)
                    .collect::<Vec<_>>(),
                std::slice::from_ref(&opened),
                "the core placed it in the worktree"
            );
        });
        j.step("Ctrl+Shift+[ (the Ü key) selects the previous worktree, by position", &["AC-KEY-10"], || {
            app.press("ctrl-shift-[");
            app.wait(json!({"path": "$.selected_worktree", "eq": main}));
            let state = app.check_invariants();
            assert!(state["palette"].is_null() && state["dialog"].is_null(), "{state:#}");
        });
    }
}
