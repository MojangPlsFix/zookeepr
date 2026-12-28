//! Logs with a terminal's colour codes: the same page of lines in those colours, the codes behind the switch.

use zookeepr_app::vm::files::state::shown::Kind;

use super::live::reading;
use crate::conn::App;
use crate::harness::Backend;

const LOG: &str = "start\n\u{1b}[32mok\u{1b}[0m done\n\u{1b}]0;title\u{7}\u{1b}[2Jend\n";

/// The second line of the page.
fn second(app: &mut App) -> String {
    app.read(|r, cx| {
        let view = r.files_hub().read(cx).files().view().expect("a page");
        let doc = view.blocks[0].doc.as_ref().expect("read");
        doc.text(1).to_owned()
    })
}

fn copied(app: &mut App) -> Option<String> {
    app.driver.keys("ctrl-a ctrl-c");
    app.driver
        .cx
        .update(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
}

/// AC-FILES-62: whatever the file is called, its codes are its colours; copying gives the text without them, and the switch
/// the text with them.
#[test]
fn a_log_shows_its_colours_and_copies_without_the_codes() {
    let (mut app, _home) = reading("out.txt", LOG, Backend::selected());
    app.wait("the page", |a| a.driver.layout().has_id("page.code"));
    assert_eq!(second(&mut app), "ok done");
    assert_eq!(copied(&mut app).as_deref(), Some("start\nok done\nend"));
    app.driver.click("page.look");
    assert_eq!(second(&mut app), "\u{1b}[32mok\u{1b}[0m done");
    assert_eq!(app.read(|r, _| r.ui_state().files.code.clone()), [Kind::Log]);
    app.driver.keys("v");
    assert_eq!(second(&mut app), "ok done");
}

#[test]
fn a_text_without_codes_has_no_switch() {
    let (mut app, _home) = reading("out.txt", "start\n[31m no code\n", Backend::selected());
    app.wait("the page", |a| a.driver.layout().has_id("page.code"));
    assert!(!app.driver.layout().has_id("page.look"));
}
