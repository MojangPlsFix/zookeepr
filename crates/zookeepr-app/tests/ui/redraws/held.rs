//! The click on the note about waiting messages does what the user saw, and the note says where they wait.

use super::*;

const SHOW: &str = "term.held.show:wsl:Ubuntu/t_00000977";
const SEND: &str = "term.held.send:wsl:Ubuntu/t_00000977";

/// A message waits in another tab, called as the one on screen.
fn waiting() -> (Driver, Entity<RootView>, TerminalInfo, String) {
    let (mut d, root, (visible, here, _)) = quiet_app();
    let mut other = tab("wsl:Ubuntu", "t_00000977", &here);
    other.held = vec!["claude".to_owned()];
    d.deliver(upsert(&other));
    (d, root, other, visible)
}

/// What a core that does not know the terminal says to a message let in: nothing where nobody asked.
fn told(d: &mut Driver, root: &Entity<RootView>) -> Option<String> {
    d.settle_cores();
    d.cx.update(|cx| root.read(cx).notice().map(|notice| notice.text.clone()))
}

fn active(d: &mut Driver, root: &Entity<RootView>) -> Option<String> {
    d.cx.update(|cx| root.read(cx).active_tab().map(str::to_owned))
}

/// A double click on `Show it` shows the tab and lets nothing in there, though the other button stands at that place by
/// then; nor does a click a moment later.
#[test]
fn a_double_click_on_show_it_sends_nothing() {
    case(
        "a_double_click_on_show_it_sends_nothing",
        None,
        "c3-main",
        "interact",
        || {
            let (mut d, root, ..) = waiting();
            d.advance(SETTLED);
            d.double_click(SHOW);
            assert_eq!(active(&mut d, &root).as_deref(), Some("t_00000977"));
            d.advance(Duration::from_millis(100));
            d.click(SEND);
            assert_eq!(told(&mut d, &root), None, "the second click, and one right after");
            d.advance(SETTLED);
            d.click(SEND);
            assert!(told(&mut d, &root).is_some(), "one he means");
        },
    );
}

/// He is about to click `Show it` when a message comes for the tab on screen, and its button takes that place.
#[test]
fn a_message_that_comes_before_the_click_is_not_let_in() {
    case(
        "a_message_that_comes_before_the_click_is_not_let_in",
        None,
        "c3-main",
        "interact",
        || {
            let (mut d, root, _, visible) = waiting();
            let terminals = d.cx.update(|cx| root.read(cx).terminals().to_vec());
            let shown = terminals.into_iter().find(|t| t.id.as_str() == visible);
            let mut shown = shown.expect("the tab on screen");
            d.advance(SETTLED);
            let at = d.layout().bounds_of(SHOW).center();
            shown.held = vec!["codex".to_owned()];
            d.deliver(upsert(&shown));
            d.advance(Duration::from_millis(100));
            let other = format!("term.held.send:wsl:Ubuntu/{visible}");
            assert!(
                d.layout().bounds_of(&other).contains_point(at),
                "the other button stands there"
            );
            d.click_at(at);
            assert_eq!(active(&mut d, &root), Some(visible));
            assert_eq!(told(&mut d, &root), None);
        },
    );
}

/// In a narrow window the note stays in the terminal's area, and its button is whole.
#[test]
fn the_note_is_never_wider_than_the_terminal() {
    case(
        "the_note_is_never_wider_than_the_terminal",
        None,
        "c3-main",
        "interact",
        || {
            let (mut d, _, mut other, _) = waiting();
            other.title = "a tab with a rather long name".to_owned();
            other.held = vec!["an agent with a long name".to_owned(), "another one".to_owned()];
            d.deliver(upsert(&other));
            let wide = d.capture().bounds_of(SHOW).w;
            crate::narrow::resize_to(&mut d, (560.0, 600.0));
            let shot = d.capture();
            shot.assert_inside("term.held", "term");
            shot.assert_inside(SHOW, "term.held");
            shot.assert_width(SHOW, wide);
        },
    );
}
