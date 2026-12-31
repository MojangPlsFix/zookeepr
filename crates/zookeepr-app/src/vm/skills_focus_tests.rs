//! Where the keyboard stands on the Agents page (AC-PANEL-39).

use super::*;

#[test]
fn focus_starts_on_the_close_button_whichever_answer_comes_first() {
    let mut page = Page::open(&rail());
    assert_eq!(page.focused(), Some(Stop::Close));
    let both = status(&[("claude", Installed, REMOVE), ("codex", Installed, REMOVE)]);
    answered(&mut page, "wsl:Ubuntu", &both);
    answered(&mut page, "native", &both);
    assert_eq!(page.focused(), Some(Stop::Close));
    assert_eq!(
        page.activate_focused(),
        Some(Command::Close),
        "Enter on a fresh page removes nothing"
    );
    // Once the user moved, answers keep the focus where it is.
    page.step(true);
    page.step(true);
    answered(
        &mut page,
        "native",
        &status(&[("claude", Installed, REMOVE), ("codex", Modified, None)]),
    );
    assert_eq!(focused(&page).as_deref(), Some("skills.row:native:codex"));
}

#[test]
fn stepping_an_empty_page_stays_put() {
    let mut page = Page::open(&[env("native", "Windows", EnvState::Connected)]);
    page.step(true);
    page.step(true);
    page.step(false);
    assert_eq!(page.focused(), Some(Stop::Close));
}

/// AC-PANEL-39: what was set up or updated gets a `Remove`, and the keyboard is not on it: one more Enter does nothing. The
/// way on goes from there, and who comes back to it finds the button.
#[test]
fn the_focus_never_comes_to_a_remove_by_itself() {
    let all = |claude, codex| status(&[("claude", Installed, claude), ("codex", Installed, codex)]);
    let mut page = fixture_page();
    page.focus_on(&action("native", "codex"));
    assert!(page.activate_focused().is_some());
    page.answered("native", &all(REMOVE, REMOVE), false, &install("codex"));
    assert_eq!(page.focused(), Some(row("native", "codex")));
    assert_eq!(page.activate_focused(), None);
    // Another answer changes nothing of that.
    answered(&mut page, "native", &all(REMOVE, REMOVE));
    assert_eq!(page.focused(), Some(row("native", "codex")));
    let after = page.clone();
    page.step(true);
    assert_eq!(page.focused(), Some(action("wsl:Ubuntu", "claude")));
    page.step(false);
    assert_eq!(page.focused(), Some(action("native", "codex")), "he went there");
    answered(&mut page, "native", &all(REMOVE, REMOVE));
    assert_eq!(
        page.focused(),
        Some(action("native", "codex")),
        "and it stays his choice"
    );
    // The pointer takes it at once.
    page = after;
    assert!(page.focus_on(&action("native", "codex")));

    // An update that is done takes its own stop away, and the row has a `Remove` alone.
    page.set_versions("native", &both());
    assert!(page.focus_on(&update("native", "claude")));
    page.set_versions("native", &HarnessVersions::default());
    assert_eq!(page.focused(), Some(row("native", "claude")));
    // So does a row that goes, with the next one coming into its place.
    page.focus_on(&action("native", "claude"));
    answered(&mut page, "native", &status(&[("codex", Installed, REMOVE)]));
    assert!(
        !matches!(page.focused(), Some(Stop::Action { .. })),
        "{:?}",
        page.focused()
    );
}

#[test]
fn focus_on_a_stop() {
    let mut page = fixture_page();
    assert!(page.focus_on(&row("wsl:Ubuntu", "codex")));
    assert_eq!(page.focused(), Some(row("wsl:Ubuntu", "codex")));
    // The stop of a row with an action is the action; without one it is the row.
    assert!(!page.focus_on(&action("wsl:Ubuntu", "codex")));
    assert!(!page.focus_on(&row("native", "codex")));
    assert!(!page.focus_on(&Stop::Notice { env: "native".into() }));
    assert_eq!(page.focused(), Some(row("wsl:Ubuntu", "codex")));
}

#[test]
fn an_answer_keeps_the_focus_on_its_stop() {
    let mut page = fixture_page();
    // Focus Ubuntu's last row, then the one before it changes: the focus stays.
    assert!(page.focus_on(&row("wsl:Ubuntu", "codex")));
    let updated = status(&[("claude", Installed, REMOVE), ("codex", Modified, None)]);
    answered(&mut page, "wsl:Ubuntu", &updated);
    assert_eq!(page.focused(), Some(row("wsl:Ubuntu", "codex")));
    // A row whose stop changes kind (its action goes away): the focus stays on the same position.
    assert!(page.focus_on(&action("native", "codex")));
    answered(&mut page, "native", &updated);
    assert_eq!(page.focused(), Some(row("native", "codex")));
    // The focused stop vanishes at the end of the list: the last stop is focused.
    assert!(page.focus_on(&Stop::Notice { env: "wsl:Arch".into() }));
    let mut shorter = rail();
    shorter.pop();
    page.sync(&shorter);
    assert_eq!(page.focused(), Some(row("wsl:Ubuntu", "codex")));
}
