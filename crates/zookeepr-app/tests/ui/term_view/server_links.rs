//! Links in a terminal on a server (AC-SSH-59): what names the server itself says so instead of opening this computer's own.

use gpui::MouseButton;
use zookeepr_app::ui::terminal_view::TerminalEvent;
use zookeepr_app::vm::paste::PasteTarget;

use super::links::{CTRL, HINT, PLAIN, ctrl_click, hover, tells, underlined};
use super::open;
use crate::harness::case;

/// AC-SSH-59: in a terminal on a server, an address of the server itself and a file there open nothing here: the tooltip and
/// the click say where they are. Every other address opens, and elsewhere `localhost` does too.
#[test]
fn an_address_on_a_server_says_that_it_is_there() {
    case(
        "an_address_on_a_server_says_that_it_is_there",
        None,
        "term-view",
        "interact",
        || {
            let mut t = open();
            t.feed(
                "http://localhost:3000/\r\nfile:///srv/a.html\r\nhttps://a.example/\r\n\
                 \x1b]8;;http://127.0.0.1:1/\x1b\\docs\x1b]8;;\x1b\\",
            );
            let target = |env| PasteTarget::new(env, "/bin/bash", false, None, None, true);
            t.set_target(PasteTarget {
                server: Some("Build box".into()),
                ..target("ssh:build")
            });
            let address = "This address is on Build box, not on this computer.";
            let file = "This file is on Build box, not on this computer.";
            for (row, says) in [(0, address), (1, file), (3, address)] {
                hover(&mut t, (2, row), PLAIN);
                underlined(&mut t, (0, 4), row, true);
                assert!(tells(&mut t, says) && !tells(&mut t, HINT), "row {row}");
                let at = t.at(2, row);
                t.press(MouseButton::Left, at, 1, CTRL);
                t.release(MouseButton::Left, at, 1);
                let events = std::mem::take(&mut *t.events.borrow_mut());
                assert_eq!(events, [TerminalEvent::Refused(says.into())], "row {row}");
            }
            assert_eq!(ctrl_click(&mut t, (2, 2), 1), ["https://a.example/"]);
            t.set_target(target("native"));
            assert_eq!(ctrl_click(&mut t, (2, 0), 1), ["http://localhost:3000/"]);
            assert_eq!(ctrl_click(&mut t, (2, 1), 1), [""; 0]);
        },
    );
}
