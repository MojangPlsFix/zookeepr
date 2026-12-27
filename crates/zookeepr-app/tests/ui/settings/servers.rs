//! The settings page stays while its servers are connected, added, edited and removed (AC-SSH-91).

use zookeepr_app::conn::Item;
use zookeepr_app::vm::ask::ChangedHost;
use zookeepr_app::vm::server::End;

use super::*;
use crate::servers::{App, TWO};

const ADD: &str = "settings.control:server.add";

/// The page at its servers, opened from the rail's button.
fn page(text: &str) -> App {
    let mut app = App::start(text);
    app.d.click(GEAR);
    show(&mut app.d, "Environments");
    app
}

/// What the row of the server `key` says: its line, and why there is no connection.
fn says(app: &mut App, key: &str) -> (String, Option<String>) {
    app.read(|root, cx| {
        let page = root.settings().expect("the page stays").read(cx).page();
        let row = page.rows().find(|row| row.id == format!("server.add:ssh:{key}"));
        let row = row.expect("the server's row");
        (row.about.clone().unwrap_or_default(), row.failed.clone())
    })
}

fn focused(app: &mut App) -> Option<String> {
    app.d.capture().focus().map(str::to_owned)
}

/// The page is there, `env` is shown as before, and the keys are with the control `stop`.
fn stays(app: &mut App, env: &str, stop: &str) {
    assert!(open(&mut app.d), "the page stays");
    assert_eq!(app.selected(), env);
    assert_eq!(focused(app).as_deref(), Some(stop));
}

#[test]
fn a_server_is_connected_without_leaving_the_page() {
    case(
        "a_server_is_connected_without_leaving_the_page",
        None,
        "s-servers",
        "interact",
        || {
            const CONNECT: &str = "settings.server.connect:ssh:b";
            const END: &str = "settings.server.disconnect:ssh:b";
            let mut app = page(TWO);
            assert_eq!(says(&mut app, "b").0, "dev@b. Connecting to Bee…");
            assert_eq!(label(&mut app.d, END), "Cancel");
            app.d.click(END);
            assert_eq!(says(&mut app, "b"), ("dev@b. Not connected.".to_owned(), None));
            stays(&mut app, "native", CONNECT);

            app.d.keys("enter");
            assert_eq!(*app.attempts.borrow(), [("dev@b".to_owned(), true)]);
            app.asking("ssh:b");
            assert_eq!(says(&mut app, "b").0, "dev@b. Connecting to Bee…");
            stays(&mut app, "native", END);
            app.deliver(2, Item::Installing(40));
            assert_eq!(says(&mut app, "b").0, "dev@b. Installing zookeepr on Bee, 40 %…");
            app.welcome(2, 1000);
            assert_eq!(says(&mut app, "b").0, "dev@b. Connected. Runs zookeepr 0.1.0.");
            assert_eq!(label(&mut app.d, END), "Disconnect");
            stays(&mut app, "native", END);

            // It ends by itself: why, what to do, and the button for it.
            app.d.keys("enter");
            stays(&mut app, "native", CONNECT);
            app.d.keys("enter");
            app.asking("ssh:b");
            app.fail(2, End::NotInstalled("No space left on device".to_owned()));
            let (about, failed) = says(&mut app, "b");
            assert_eq!(about, "dev@b");
            let why = failed.expect("a reason");
            assert!(why.starts_with("The disk of Bee is full."), "{why}");
            assert_eq!(label(&mut app.d, CONNECT), "Try again");
            stays(&mut app, "native", CONNECT);
            // The rail selects, as ever.
            app.d.click("rail.env:ssh:b");
            assert!(!open(&mut app.d));
            assert_eq!(app.selected(), "ssh:b");
        },
    );
}

/// What `ssh` has to say opens over the page, though another environment is selected, and gives the keys back.
#[test]
fn a_question_of_a_server_opens_over_the_page() {
    case(
        "a_question_of_a_server_opens_over_the_page",
        None,
        "s-servers",
        "interact",
        || {
            let details = "settings.server.details:ssh:b";
            let mut app = page(TWO);
            app.d.click("settings.server.disconnect:ssh:b");
            app.d.keys("enter");
            app.asking("ssh:b");
            app.fail(2, End::ChangedHost(ChangedHost::default()));
            assert!(app.read(|root, _| root.ask_view().is_some()), "over the page");
            assert!(open(&mut app.d));
            app.d.keys("escape");
            assert!(app.read(|root, _| root.ask_view().is_none()));
            stays(&mut app, "native", details);
            app.d.keys("enter");
            assert!(app.read(|root, _| root.ask_view().is_some()), "again, by its button");
            app.d.keys("escape");
            stays(&mut app, "native", details);
        },
    );
}

#[test]
fn a_server_is_added_without_leaving_the_page() {
    case(
        "a_server_is_added_without_leaving_the_page",
        None,
        "s-servers",
        "interact",
        || {
            let mut app = page("");
            // Given up: it is gone again.
            app.d.click(ADD);
            app.d.type_text("dev@build").keys("enter");
            assert!(open(&mut app.d));
            app.d.keys("escape");
            stays(&mut app, "native", ADD);
            assert_eq!(app.rail().len(), 1);

            app.d.click(ADD);
            app.d.type_text("dev@build").keys("enter");
            app.asking("ssh:build");
            app.welcome(1, 1000);
            assert_eq!(app.told(), None, "the dialog closes");
            stays(&mut app, "native", ADD);
            assert_eq!(says(&mut app, "build").0, "dev@build. Connected. Runs zookeepr 0.1.0.");

            // From the rail it is shown, as before.
            app.d.click("rail.add");
            app.d.type_text("dev@web-1").keys("enter");
            assert!(!open(&mut app.d));
            assert_eq!(app.selected(), "ssh:web-1");
        },
    );
}

#[test]
fn a_shown_server_is_edited_hidden_and_removed_without_leaving_the_page() {
    case(
        "a_shown_server_is_edited_hidden_and_removed_without_leaving_the_page",
        None,
        "s-servers",
        "interact",
        || {
            let mut app = App::start(TWO);
            app.d.click("rail.env:ssh:b");
            app.welcome(2, 1000);
            app.d.click(GEAR);
            show(&mut app.d, "Environments");
            let edit = "settings.server.edit:ssh:b";
            app.d.click(edit);
            app.d.keys("shift-tab ctrl-a");
            app.d.type_text("dev@c").keys("enter");
            assert_eq!(*app.attempts.borrow(), [("dev@c".to_owned(), true)]);
            stays(&mut app, "ssh:b", edit);

            // Out of the rail, this computer is shown in its place, below the page.
            let shown = "settings.control:environments.hidden:ssh:b";
            app.d.click(shown);
            stays(&mut app, "native", shown);
            assert_eq!(says(&mut app, "b").0, "dev@c. Hidden.");
            app.d.click(shown);
            app.d.click("rail.env:ssh:b");
            app.d.click(GEAR);
            app.d.click("settings.server.remove:ssh:b");
            app.d.click("dialog.btn:action");
            stays(&mut app, "native", ADD);
            assert_eq!(app.rail().len(), 2);

            // With zookeepr there taken off too, the page waits for that.
            app.welcome(1, 1000);
            app.d.click("settings.server.remove:ssh:a");
            app.d.click("dialog.option");
            app.d.click("dialog.btn:action");
            assert!(open(&mut app.d));
            assert_eq!(app.selected(), "native");
        },
    );
}
