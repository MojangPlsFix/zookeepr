//! An environment's menu, its name, icon and colour, and hiding it (AC-RAIL-28, AC-MODAL-43, AC-PANEL-58), over a
//! scripted `config.toml`.

use zookeepr_app::vm::rail::{Distro, EnvState};
use zookeepr_app::vm::tree::IconDraw;

use crate::harness::case;
use crate::pal::palette;
use crate::servers::App;

const FILE: &str = "# mine\n[servers.bee]\ndestination = \"dev@bee\"\n";

fn start(text: &str) -> App {
    let distro = Distro {
        name: "Ubuntu-22.04".into(),
        state: EnvState::Stopped,
        guid: None,
    };
    App::start_with(text, vec![distro])
}

/// The titles of the open menu's rows.
fn menu(app: &mut App) -> Vec<String> {
    let rows = palette(&mut app.d).expect("a menu");
    rows.items().iter().map(|item| item.title.to_string()).collect()
}

fn tooltip(app: &mut App, id: &str) -> String {
    app.read(|root, cx| {
        let envs = root.rail_envs(cx);
        let env = envs.iter().find(|env| env.id == id).expect("on the rail");
        env.tooltip.title.clone()
    })
}

/// AC-RAIL-28, AC-PANEL-58: right click, the menu key and `⋯` list what applies, and act on that environment, not on the
/// selected one.
#[test]
fn every_environment_has_a_menu() {
    case(
        "every_environment_has_a_menu",
        Some("AC-RAIL-28"),
        "s-servers",
        "interact",
        || {
            let mut app = start(FILE);
            let (edit, hide) = ("Edit environment…", "Hide environment");
            let (up, down) = ("Move environment up", "Move environment down");
            app.d.capture();
            app.d.right_click("rail.env:native");
            assert_eq!(menu(&mut app), [edit, down]);
            app.d.keys("escape");
            app.d.capture();
            app.d.right_click("rail.env:wsl:Ubuntu-22.04");
            assert_eq!(menu(&mut app), [edit, hide, up, down, "Remove WSL distro…"]);
            app.d.keys("escape");
            app.d.capture();
            app.d.right_click("rail.env:ssh:bee");
            assert_eq!(menu(&mut app), [edit, "Disconnect server", hide, up, "Remove server…"]);
            assert_eq!(app.selected(), "native", "the menu selects nothing");
            app.picture("env-menu");

            // Up it goes, and the selected one stays.
            app.d.type_text("up");
            app.d.keys("enter");
            let order: Vec<String> = app.rail().into_iter().map(|(id, _)| id).collect();
            assert_eq!(order, ["native", "ssh:bee", "wsl:Ubuntu-22.04"]);
            assert_eq!(app.selected(), "native");
            // Without a menu the palette is about the selected one.
            assert!(!app.run("server.remove"));

            // The keyboard's menu key on the button, and the panel's head.
            crate::pal::walk_to(&mut app.d, "rail.env:ssh:bee");
            app.d.keys("shift-f10");
            assert!(menu(&mut app).contains(&"Remove server…".to_owned()));
            app.d.keys("escape");
            assert_eq!(app.d.capture().focus(), Some("rail.env:ssh:bee"));
            app.d.keys("menu escape");
            app.d.capture();
            app.d.click("panel.head.more");
            assert_eq!(menu(&mut app), [edit, down]);
        },
    );
}

/// AC-MODAL-43: a name, an icon and a colour are written and shown everywhere, and Default takes them back.
#[test]
fn an_environment_is_edited_like_a_project() {
    case(
        "an_environment_is_edited_like_a_project",
        Some("AC-MODAL-43"),
        "s-servers",
        "interact",
        || {
            let mut app = start(FILE);
            app.d.capture();
            app.d.right_click("rail.env:wsl:Ubuntu-22.04");
            app.d.keys("enter");
            let shot = app.d.capture();
            assert_eq!(shot.focus(), Some("modal.name"));
            shot.assert_absent("modal.address");
            app.picture("env-edit-distro");
            app.d.keys("ctrl-a");
            app.d.type_text("Work");
            app.d.click("modal.icon:owl");
            app.d.capture();
            app.d.click("modal.color:teal");
            app.d.capture();
            app.d.click("modal.btn:primary");
            assert_eq!(
                app.file.text(),
                format!(
                    "{FILE}\n[environments.\"wsl:Ubuntu-22.04\"]\nname = \"Work\"\nicon = \"U+F03D2\"\ncolor = \"teal\"\n"
                )
            );
            assert_eq!(tooltip(&mut app, "wsl:Ubuntu-22.04"), "WSL · Work (stopped)");
            let icon = app.read(|root, cx| root.rail_envs(cx)[1].look.icon.clone());
            assert_eq!(icon, Some(IconDraw::Glyph('\u{f03d2}')));
            assert_eq!(app.selected(), "native");

            // A server has its address on top, and takes the name of this computer's kind of icon too.
            app.d.capture();
            app.d.right_click("rail.env:ssh:bee");
            app.d.keys("enter");
            assert!(app.d.capture().has_id("modal.address"));
            app.picture("env-edit-server");
            app.d.click("modal.icon:cat");
            app.d.keys("enter tab tab tab enter");
            app.d.capture();
            assert!(
                app.file
                    .text()
                    .contains("destination = \"dev@bee\"\nicon = \"U+F011B\"\n")
            );
            assert!(app.attempts.borrow().is_empty(), "nothing is connected anew");
            app.picture("env-icons");

            // Back to what they are.
            app.d.right_click("rail.env:ssh:bee");
            app.d.keys("enter");
            app.d.capture();
            app.d.click("modal.icon:default");
            app.d.capture();
            app.d.click("modal.btn:primary");
            app.d.capture();
            app.d.right_click("rail.env:wsl:Ubuntu-22.04");
            app.d.keys("enter ctrl-a backspace");
            app.d.capture();
            app.d.click("modal.icon:default");
            app.d.capture();
            app.d.click("modal.color:none");
            app.d.capture();
            app.d.click("modal.btn:primary");
            assert_eq!(app.file.text(), FILE);
            assert_eq!(tooltip(&mut app, "wsl:Ubuntu-22.04"), "WSL · Ubuntu-22.04 (stopped)");
        },
    );
}

/// AC-RAIL-28: hidden from its menu, an environment leaves the rail, and the window says where it went.
#[test]
fn an_environment_is_hidden_from_its_menu() {
    case(
        "an_environment_is_hidden_from_its_menu",
        Some("AC-RAIL-28"),
        "s-servers",
        "interact",
        || {
            let mut app = start(FILE);
            app.d.capture();
            app.d.click("rail.env:ssh:bee");
            assert!(app.run("env.hide"));
            assert_eq!(app.selected(), "native");
            assert!(app.rail().iter().all(|(id, _)| id != "ssh:bee"));
            assert!(app.file.text().contains("hidden = [\"ssh:bee\"]"));
            assert!(app.d.text_dump().has("bee is hidden. Settings can show it again."));
            assert!(!app.run("env.hide"), "this computer stays");
        },
    );
}

/// AC-MODAL-43: a chosen colour shows while the environment is connected or selected, a dimmed one has none, and a picture that is no
/// picture leaves the environment its own icon.
#[test]
fn a_look_from_the_file_is_drawn() {
    case(
        "a_look_from_the_file_is_drawn",
        Some("AC-MODAL-43"),
        "s-servers",
        "interact",
        || {
            let picture = concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../assets/icons/hicolor/256x256/apps/zookeepr.png"
            );
            let servers = ["picture", "gone", "glyph", "letters"].map(|key| {
                let icon = match key {
                    "picture" => format!("icon = '{picture}'\n"),
                    "gone" => "icon = \"/no/such/file.png\"\n".to_owned(),
                    "glyph" => "icon = \"md-server\"\ncolor = \"rose\"\n".to_owned(),
                    _ => "color = \"teal\"\n".to_owned(),
                };
                format!("[servers.{key}]\ndestination = \"dev@{key}\"\n{icon}")
            });
            let text = format!(
                "{}[environments.native]\nname = \"Desk\"\ncolor = \"sand\"\n",
                servers.concat()
            );
            let mut app = App::start(&text);
            let tints = |app: &mut App| -> Vec<Option<u32>> {
                app.read(|root, cx| root.rail_envs(cx).iter().map(|env| env.tint()).collect())
            };
            let (sand, rose, teal) = (Some(0xb69d7c), Some(0xb889a1), Some(0x76a7a7));
            let waiting = [sand, None, None, None, None];
            assert_eq!(
                tints(&mut app),
                waiting,
                "not connected yet: only the selected one is not dim"
            );
            for env in 0..5 {
                app.welcome(env, 1000);
            }
            // Servers by their keys: glyph, gone, letters, picture.
            assert_eq!(tints(&mut app), [sand, rose, None, teal, None]);
            assert!(app.d.text_dump().has("Desk"), "the panel's head has the name");
            app.picture("env-looks");
        },
    );
}
