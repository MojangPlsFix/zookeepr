//! The one notice about `zookeepr` in the user's other terminals of a distro or on a server (`vm/command_notice.rs`).

use serde_json::json;
use zookeepr_app::conn::Item;
use zookeepr_app::vm::rail::{Distro, EnvState};
use zookeepr_proto::msg::DaemonMsg;

use crate::harness::case;
use crate::servers::App;

const SERVER: &str = "[servers.build]\ndestination = \"dev@build\"\nname = \"Build box\"\n";
const RAIL: [&str; 3] = ["rail.env:native", "rail.env:wsl:Ubuntu", "rail.env:ssh:build"];

impl App {
    /// Environment `env` is welcomed by a core that says the login shell does not look in `~/.local/bin`.
    fn welcome_hidden(&mut self, env: usize) {
        let welcome = json!({
            "proto": 2, "build": "0.1.0+00000000", "pid": 7, "started_ms": env, "ghostty": "x", "safe_mode": false,
            "live_terminals": 0, "persistence": "durable", "warnings": ["command_hidden"],
            "env": {"id": "native", "kind": "native", "home": "/home/dev", "shell": "/bin/sh", "uid": 1000},
        });
        let welcome = serde_json::from_value(welcome).expect("a welcome");
        self.deliver(env, Item::Msg(DaemonMsg::Welcome(welcome)));
    }

    fn notice(&mut self) -> Option<String> {
        self.read(|root, _| root.notice().map(|notice| notice.text.clone()))
    }
}

/// AC-WSL-62: once for each distro and server, when it is looked at; never for this computer, whose installer says it.
#[test]
fn a_shell_that_does_not_find_the_command_is_told_once() {
    case(
        "a_shell_that_does_not_find_the_command_is_told_once",
        None,
        "s-command-notice",
        "interact",
        || {
            let distro = Distro {
                name: "Ubuntu".into(),
                state: EnvState::Connected,
                guid: None,
            };
            let mut app = App::start_with(SERVER, vec![distro]);
            let spec: toml::Table = toml::from_str(include_str!("../../../../docs/ui/ui-spec.toml")).expect("the spec");
            let text = spec["copy"]["command_hidden"].as_str().expect("the text");
            let told = |name: &str| Some(text.replace("{name}", name));

            app.d.click(RAIL[0]);
            for env in 0..RAIL.len() {
                app.welcome_hidden(env);
            }
            assert_eq!(app.notice(), None, "this computer");
            for (env, name) in [(1, "Ubuntu"), (2, "Build box")] {
                app.d.click(RAIL[env]);
                app.d.capture();
                assert_eq!(app.notice(), told(name));
                app.picture(name);
                app.d.click("term.notice.action:Dismiss");
                // A later connection, and a look at another environment.
                app.welcome_hidden(env);
                app.d.click(RAIL[0]);
                app.d.click(RAIL[env]);
                app.d.capture();
                assert_eq!(app.notice(), None, "{name} is told once");
            }
        },
    );
}
