//! The icons and colours the user gave worktrees and tabs: where they stand (`s-own-icons`), where the agent's own logo stays,
//! and the Edit modal by keyboard against a real core. AC-TREE-31, AC-TABS-46, AC-MODAL-45.

use zookeepr_app::{icons, icons::Icon, vm::edit::Stop};
use zookeepr_proto::msg::Settings;

use crate::{
    agents::core_key,
    conn::{App, Home},
    harness::{
        Backend, Scenario, case,
        fake_core::real_id,
        ids::Rect,
        render::Shot,
        spec::{Rgb, Spec},
    },
    layout::metric,
    tree::{has_ink, part},
};

const SCENE: &str = "s-own-icons";
const ROCKET: char = '\u{f14df}';
const PENGUIN: char = '\u{f0ec0}';
const PALETTE: char = '\u{f0e0c}';
const BRACES: char = '\u{f0169}';

fn swatch(name: &str) -> Rgb {
    let hex = Spec::get().raw["swatches"][name].as_str().expect("a swatch");
    Rgb::parse(hex).expect("hex")
}

/// Where the one icon with asset `path` stands in `row`.
fn icon_in(shot: &Shot, path: &str, row: &str) -> Rect {
    let found = shot.icons_in(path, shot.bounds_of(row));
    assert_eq!(found.len(), 1, "{path} in {row}");
    found[0].bounds
}

fn assert_ink(shot: &Shot, at: Rect, ink: Rgb, what: &str) {
    assert!(!shot.backend.has_pixels() || has_ink(shot, at, ink), "{what}");
}

/// AC-TREE-31: the icon stands between the sign and the name, as a group's does, in the user's colour; a row without one is
/// where it was, and a colour alone tints a project's folder.
#[test]
fn ac_tree_31_a_worktrees_icon_stands_before_its_name() {
    case(
        "ac_tree_31_a_worktrees_icon_stands_before_its_name",
        Some("AC-TREE-31"),
        SCENE,
        "layout, probe",
        || {
            let (shot, plain) = (Scenario::new(SCENE).render(), Scenario::new("c3-main").render());
            let id = |name: &str| real_id(&core_key(SCENE), name);
            let before = |name: &str| real_id("base-c3", name);
            for (name, glyph, color) in [("w_ui_mockups", ROCKET, "teal"), ("w_fix_pty", PENGUIN, "iris")] {
                let key = id(name);
                let at = |of: &str| shot.bounds_of(&part(of, &key));
                let (lead, icon, text) = (at("lead"), at("icon"), at("name"));
                let old = plain.bounds_of(&part("lead", &before(name)));
                assert_eq!((lead.x, lead.w), (old.x, old.w), "the sign's place");
                assert_eq!(
                    icon.x,
                    plain.bounds_of(&part("name", &before(name))).x,
                    "where the name was"
                );
                assert_eq!(text.x - icon.right(), metric("tree", "project_icon_margin"));
                let drawn = icon_in(&shot, &icons::glyph_path(glyph), &format!("panel.tree.row:{key}"));
                assert_ink(&shot, drawn, swatch(color), name);
                let ink = shot.backend.has_pixels() && has_ink(&shot, text, swatch(color));
                assert!(!ink, "{name}: the name keeps its colour");
            }
            for name in ["w_zk_main", "w_login", "w_log_replay"] {
                shot.assert_absent(&part("icon", &id(name)));
                for of in ["lead", "name"] {
                    let (now, old) = (part(of, &id(name)), part(of, &before(name)));
                    let (now, old) = (shot.bounds_of(&now), plain.bounds_of(&old));
                    assert_eq!((now.x, now.w), (old.x, old.w), "{name} {of}");
                }
            }
            let folder = format!("panel.tree.row:{}", id("p_dotfiles"));
            assert_ink(
                &shot,
                icon_in(&shot, Icon::Folder.path(), &folder),
                swatch("sand"),
                "the folder",
            );
        },
    );
}

/// AC-TABS-46: the user's icon stands in the strip and in Pinned, in its colour on a tab that is not in front too; the lists
/// of agents show the agent's logo as it is.
#[test]
fn ac_tabs_46_a_tabs_icon_is_the_users_but_not_in_the_lists_of_agents() {
    case(
        "ac_tabs_46_a_tabs_icon_is_the_users_but_not_in_the_lists_of_agents",
        Some("AC-TABS-46"),
        SCENE,
        "layout, probe",
        || {
            let shot = Scenario::new(SCENE).render();
            let id = |name: &str| real_id(&core_key(SCENE), name);
            let (agent, shell, plain) = (id("t_update_ui_plan"), id("t_zsh"), id("t_nvim"));
            for (tab, glyph, color) in [(&agent, PALETTE, "rose"), (&shell, BRACES, "clay")] {
                for row in ["tabs.tab", "panel.pinned.row"] {
                    let row = format!("{row}:{tab}");
                    assert_ink(
                        &shot,
                        icon_in(&shot, &icons::glyph_path(glyph), &row),
                        swatch(color),
                        &row,
                    );
                }
            }
            icon_in(&shot, Icon::Shell.path(), &format!("tabs.tab:{plain}"));
            let muted = Spec::get().color("muted");
            for list in ["panel.agents.row", "panel.attention.row"] {
                let row = format!("{list}:{agent}");
                assert_ink(&shot, icon_in(&shot, Icon::Claude.path(), &row), muted, &row);
                let own = shot.icons_in(&icons::glyph_path(PALETTE), shot.bounds_of(&row));
                assert!(own.is_empty(), "{row}");
            }
        },
    );
}

/// AC-TREE-32 through a real core and its bridge: a green picture of a project is drawn in the tree, of a distro and of a server.
/// The path is one of this computer too, which is not looked at: it is gone before the picture could be read from it.
#[test]
fn ac_tree_32_a_picture_of_a_distro_or_a_server_is_drawn() {
    const GREEN: &str = "iVBORw0KGgoAAAANSUhEUgAAACAAAAAgCAIAAAD8GO2jAAAAKklEQVR42mNQOOBAU8QwasGoBaMWjFowasGoBaMWjFowasGoBaMWDBULACVngD1iCym4AAAAAElFTkSuQmCC";
    for env in ["wsl:Fake", "ssh:build"] {
        let mut home = Home::new();
        let file = home.root.join("green.png");
        std::fs::write(&file, zookeepr_proto::base64::decode(GREEN).expect("base64")).expect("a picture");
        let mut app = App::open_in(
            vec![home.spec_as(env, "There")],
            None,
            Settings::default(),
            Backend::selected(),
            (1000.0, 600.0),
        );
        app.connected(&mut home);
        app.new_tab_and_run("echo ready", "ready");
        let id = home.cli(&["project", "list"], &[])[0]["id"]
            .as_str()
            .expect("a project")
            .to_owned();
        home.cli(&["project", "rename", &id, "--icon", &file.to_string_lossy()], &[]);
        app.wait("the picture", |a| {
            a.read(|_, cx| zookeepr_app::ui::picture::far_held(cx) == 1)
        });
        std::fs::remove_file(&file).expect("gone");
        let shot = app.driver.capture();
        if !shot.backend.has_pixels() {
            continue;
        }
        let icon = shot.bounds_of(&format!("panel.tree.row.icon:{id}"));
        assert!(has_ink(&shot, icon, Rgb::parse("#20c040").expect("hex")), "{env}");
    }
}

/// A picture from elsewhere that breaks its reader is none, and the next one is drawn.
#[test]
fn a_picture_of_a_distro_that_breaks_its_reader_is_none() {
    use zookeepr_app::ui::{guard::fault, picture};
    let mut home = Home::new();
    let mut app = App::open_in(
        vec![home.spec_as("wsl:Fake", "There")],
        None,
        Settings::default(),
        Backend::selected(),
        (1000.0, 600.0),
    );
    app.connected(&mut home);
    app.new_tab_and_run("echo ready", "ready");
    let id = home.cli(&["project", "list"], &[])[0]["id"]
        .as_str()
        .expect("a project")
        .to_owned();
    let icon = |name: &str| {
        let file = home.root.join(name);
        image::RgbaImage::new(4, 4).save(&file).expect("a picture");
        home.cli(&["project", "rename", &id, "--icon", &file.to_string_lossy()], &[]);
    };
    fault::set(Some("icon"));
    icon("breaks.png");
    app.wait("the reader", |_| fault::broke());
    fault::set(None);
    assert_eq!(app.read(|_, cx| picture::far_held(cx)), 0);
    icon("whole.png");
    app.wait("the next picture", |a| a.read(|_, cx| picture::far_held(cx)) == 1);
}

/// AC-MODAL-45 with the keys alone: `rename` finds `Edit tab…`, the first cell is the terminal's own icon, the one beside it
/// is picked and saved, and the first one takes it back. A worktree by the same way.
#[test]
fn ac_modal_45_a_tab_and_a_worktree_get_an_icon_by_keyboard() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    app.new_tab_and_run("echo ready", "ready");
    let stop = |a: &mut App| a.read(|r, cx| r.edit_modal().map(|m| m.read(cx).edit().focus()));
    for (what, list) in [("tab", "terminal"), ("worktree", "worktree")] {
        let save = |app: &mut App, keys: &str, want: serde_json::Value| {
            app.driver
                .keys("ctrl-shift-p")
                .type_text(&format!("rename {what}"))
                .keys("enter");
            let title = app.read(|r, cx| r.edit_modal().map(|m| m.read(cx).edit().title().to_owned()));
            assert_eq!(title.as_deref(), Some(format!("Edit {what}").as_str()));
            app.driver.keys("tab");
            assert_eq!(stop(app), Some(Stop::Icons));
            app.driver.keys(keys);
            app.driver.keys("tab tab tab");
            assert_eq!(stop(app), Some(Stop::Primary));
            app.driver.keys("enter");
            assert_eq!(stop(app), None, "saved with the button");
            app.wait(what, |_| {
                let rows = home.cli(&[list, "list"], &[]);
                [&rows[0]["icon"], &rows[0]["color"]] == [&want["icon"], &want["color"]]
            });
        };
        let owl = serde_json::json!({"icon": {"nf": "U+F03D2"}, "color": "clay"});
        save(&mut app, "right enter tab right enter shift-tab", owl);
        save(&mut app, "left enter tab left enter shift-tab", serde_json::json!({}));
    }
}
