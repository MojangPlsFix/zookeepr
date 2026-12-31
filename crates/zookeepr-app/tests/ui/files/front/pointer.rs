//! What he chooses with the pointer is his doing like what he chooses with a key, also where it lies over the window: a
//! menu, a step, a dialog.

use super::*;

/// Presses that the elements under a menu never hear.
#[test]
fn a_row_he_clicks_comes_over_what_he_wrote() {
    let (mut repo, tabs) = tabs();
    let opened = |repo: &mut Repo| repo.app.read(|r, _| r.palette().is_some());
    repo.app.driver.keys("ctrl-shift-s").type_text("wo");
    repo.app.driver.right_click(&format!("panel.tree.row:{}", tabs.project));
    menus::choose(&mut repo.app.driver, "worktree.create");
    assert!(opened(&mut repo), "the step of the menu's row");

    again(&mut repo, &tabs);
    run(&mut repo, "settings.open");
    repo.app.driver.keys("ctrl-shift-o").type_text("beside");
    let row = repo.app.read(|r, cx| {
        let step = r.palette()?.read(cx).palette();
        Some(step.selected()?.id.to_string())
    });
    repo.app.driver.click(&format!("palette.row:{}", row.expect("a row")));
    // At once: his own doing is heard.
    repo.app.driver.type_text("z");
    assert_eq!(active(&mut repo.app).as_ref(), Some(&tabs.there));
    assert!(repo.app.read(|r, _| r.settings().is_none()));
    repo.app
        .wait("his letter", |a| a.screen().is_some_and(|s| s.contains('z')));
}
