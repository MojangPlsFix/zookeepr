//! AC-NOTIF-23: the apps hear of the end of a long command that the user typed, in every shell, with what he typed; not of
//! a short one, one that an agent sent or he stopped, and not while he has its tab in front of him.

use std::time::Duration;

use serde_json::{Value, json};
use zookeepr_testkit::{PATIENCE, TestApp, wait_for};

use crate::rig::*;
use crate::unix::*;

/// Long enough for an event to arrive if one were sent.
const QUIET: Duration = Duration::from_millis(100);

/// The `command_ended` events so far, after a quiet spell.
fn ended(app: &mut TestApp) -> Vec<Value> {
    app.drain_for(QUIET);
    let events = app.events.iter().map(|event| serde_json::to_value(event).unwrap());
    events.filter(|event| event["ev"] == "command_ended").collect()
}

#[test]
fn ac_notif_23_the_end_of_a_long_command_of_the_users_is_told() {
    for shell in shells() {
        let (inst, t) = shell_at_prompt(&shell);
        let (mut app, stream) = user(&inst, &t);
        app.subscribe();
        let runs = |inst: &zookeepr_testkit::Instance| {
            wait_for("the command running", PATIENCE, || {
                (foreground(inst, &t) == "zk-test-block").then_some(())
            });
        };
        let after = if shell.ends_with("fish") {
            "sh -c 'exit 3'"
        } else {
            "(exit 3)"
        };

        // With a key in front of it, over two rows.
        let (command, pipe) = blocked(&inst, "long", after);
        press(&mut app, stream, format!("ZK_KEY=hidden {command}\r").as_bytes());
        runs(&inst);
        advance(&inst, 31_000);
        release(&pipe);
        at_prompt(&inst, &t);
        let told = ended(&mut app);
        assert_eq!(told.len(), 1, "{shell:?}: {told:?}");
        let (event, shown) = (&told[0], told[0]["command"].as_str().unwrap_or_default());
        assert_eq!(
            (&event["terminal"], &event["code"]),
            (&json!(t), &json!(3)),
            "{shell:?}: {event}"
        );
        assert!((31_000..40_000).contains(&event["ms"].as_u64().unwrap()), "{event}");
        let begins: String = command.chars().take(40).collect();
        assert!(shown.starts_with(&begins), "{shell:?}: {event}");

        // Short.
        let (command, pipe) = blocked(&inst, "short", after);
        press(&mut app, stream, format!("{command}\r").as_bytes());
        runs(&inst);
        advance(&inst, 29_000);
        release(&pipe);
        at_prompt(&inst, &t);
        // Looked at.
        let (command, pipe) = blocked(&inst, "seen", after);
        press(&mut app, stream, format!("{command}\r").as_bytes());
        runs(&inst);
        advance(&inst, 31_000);
        app.ok(
            "app.view",
            json!({"visible": true, "focused": true, "visible_terminal": t}),
        );
        release(&pipe);
        at_prompt(&inst, &t);
        app.ok(
            "app.view",
            json!({"visible": true, "focused": false, "visible_terminal": t}),
        );
        // Stopped by him.
        let (command, _pipe) = blocked(&inst, "stopped", after);
        press(&mut app, stream, format!("{command}\r").as_bytes());
        runs(&inst);
        advance(&inst, 31_000);
        app.input(stream, b"\x03");
        at_prompt(&inst, &t);
        // An agent's.
        advance(&inst, 3_000);
        let (command, pipe) = blocked(&inst, "sent", after);
        goes_in(&inst, &["terminal", "send", &t, &command]);
        runs(&inst);
        advance(&inst, 31_000);
        release(&pipe);
        at_prompt(&inst, &t);
        assert_eq!(ended(&mut app).len(), 1, "{shell:?}: {:?}", ended(&mut app));
    }
}
