use std::sync::LazyLock;

use serde_json::json;
use zookeepr_proto::model::{Choice, EnvPath};

use super::glyphs::{codepoint, entry};
use super::save::icon_param;
use super::*;

/// 48 cells like `[icons] curated`: owl, horse, …; `folder` at 30 as in the real set; duck at 11.
static CURATED: LazyLock<Vec<(&'static str, char)>> = LazyLock::new(|| {
    (0..48u32)
        .map(|i| {
            let name = match i {
                0 => "owl",
                1 => "horse",
                11 => "duck",
                30 => "folder",
                32 => "flask",
                _ => "other",
            };
            (name, char::from_u32(0xf0000 + i).unwrap_or('?'))
        })
        .collect()
});
const SWATCHES: &[(&str, u32)] = &[
    ("clay", 0xbe8874),
    ("sand", 0xb69d7c),
    ("olive", 0x9fa578),
    ("sage", 0x84a484),
    ("teal", 0x76a7a7),
    ("slate", 0x8696bb),
    ("iris", 0x9992bf),
    ("rose", 0xb889a1),
];

fn curated() -> &'static [(&'static str, char)] {
    CURATED.as_slice()
}

fn glyph(i: u32) -> char {
    char::from_u32(0xf0000 + i).unwrap_or('?')
}

fn project(extra: Value) -> ProjectView {
    let mut base = json!({"env": "wsl:Ubuntu", "id": "p_1", "name": "zookeepr", "root": "/home/n/src/zookeepr",
                          "kind": "git", "order": 0,
                          "groups": [{"name": "Experiments", "icon": {"nf": "flask"}, "color": "teal"},
                                     {"name": "Later"}]});
    if let (Some(base), Some(extra)) = (base.as_object_mut(), extra.as_object()) {
        base.extend(extra.clone());
    }
    serde_json::from_value(base).expect("project")
}

fn zk() -> Edit {
    let p = project(json!({"icon": {"nf": "md-owl"}, "color": "clay"}));
    Edit::project(&p, "~/src/zookeepr".into(), curated(), SWATCHES)
}

fn worktree(extra: Value) -> Worktree {
    let mut base = json!({"id": "w_1", "project": "p_1", "env": "wsl:Ubuntu", "name": "Login rework",
                          "path": "/home/n/src/zookeepr-login/", "main": false, "order": 3,
                          "branch": "feat/login", "alias": "Login rework"});
    if let (Some(base), Some(extra)) = (base.as_object_mut(), extra.as_object()) {
        base.extend(extra.clone());
    }
    serde_json::from_value(base).expect("worktree")
}

fn saved(outcome: Outcome) -> (&'static str, Value) {
    match outcome {
        Outcome::Save(Request { method, params }) => (method, params),
        other => panic!("not a save: {other:?}"),
    }
}

fn keys(edit: &mut Edit, keys: &[ModalKey]) {
    for key in keys {
        assert_eq!(edit.handle(*key), Outcome::Stay, "{key:?}");
    }
}

use ModalKey::{Down, Enter, Escape, Left, Next, Prev, Right, Space, Up};

#[test]
fn ac_modal_03_04_edit_project_shows_title_name_path_icon_and_colour() {
    let edit = zk();
    assert_eq!(edit.title(), "Edit project");
    assert_eq!(edit.primary(), "Save");
    assert_eq!(edit.initial_name(), "zookeepr");
    assert!(!edit.selects_name());
    assert_eq!(edit.info(), Some(&Info::Path("~/src/zookeepr".into())));
    assert!(edit.styled());
    assert_eq!(edit.icon(), &IconPick::Glyph(glyph(0)));
    assert_eq!(edit.color(), ColorPick::Swatch(0));
    assert_eq!(edit.tint(), Some(0xbe8874));
    assert_eq!((edit.current_cell(), edit.current_swatch()), (0, 1));
    assert_eq!(edit.focus(), Stop::Name);
    assert_eq!(edit.picker(), None);
    assert_eq!((edit.error(), edit.hex_error()), (None, None));
    assert!(matches!(edit.kind(), Kind::Project { id, name } if id == "p_1" && name == "zookeepr"));
    // An alias is the name shown; a custom colour opens the picker; an unknown glyph name is the folder.
    let p = project(json!({"alias": "Zoo", "icon": {"nf": "dev-no_such_glyph"}, "color": "#7FB4CA"}));
    let edit = Edit::project(&p, String::new(), curated(), SWATCHES);
    assert_eq!(edit.initial_name(), "Zoo");
    assert_eq!(edit.icon(), &IconPick::Folder);
    assert_eq!(edit.current_cell(), 30);
    assert_eq!(edit.color(), ColorPick::Custom(0x7fb4ca));
    assert_eq!(edit.current_swatch(), 9);
    assert_eq!(edit.hex(), "#7fb4ca");
    assert!(edit.picker().is_some());
    let p = project(json!({"icon": {"image": "/i/zoo.png"}, "color": "bogus"}));
    let edit = Edit::project(&p, String::new(), curated(), SWATCHES);
    assert_eq!(edit.icon(), &IconPick::Image("/i/zoo.png".into()));
    assert_eq!(edit.current_cell(), 48, "an image outlines Custom…");
    assert_eq!(
        (edit.color(), edit.tint(), edit.current_swatch()),
        (ColorPick::None, None, 0)
    );
}

#[test]
fn ac_modal_20_21_edit_worktree_and_edit_group() {
    let edit = Edit::worktree(&worktree(json!({})), OWN, SWATCHES);
    assert_eq!(edit.title(), "Edit worktree");
    assert_eq!(edit.initial_name(), "Login rework");
    assert!(edit.selects_name());
    assert!(edit.styled() && !edit.shows_icon(), "none is chosen");
    assert_eq!((edit.current_cell(), edit.current_swatch()), (0, 0));
    assert!(!edit.clone().without_style().styled(), "an older core keeps none");
    assert_eq!(edit.info(), Some(&Info::Branch("feat/login".into())));
    assert!(matches!(edit.kind(), Kind::Worktree { dir, .. } if dir == "zookeepr-login"));
    let detached = Edit::worktree(&worktree(json!({"branch": null, "detached": "abc1234"})), OWN, SWATCHES);
    assert_eq!(detached.info(), Some(&Info::Branch("abc1234".into())));
    let folder = Edit::worktree(&worktree(json!({"branch": null})), OWN, SWATCHES);
    assert_eq!(folder.info(), None);

    let edit = Edit::group(&project(json!({})), "Experiments", curated(), SWATCHES).expect("group");
    assert_eq!(edit.title(), "Edit group");
    assert_eq!(edit.initial_name(), "Experiments");
    assert_eq!(edit.info(), None);
    assert_eq!(edit.icon(), &IconPick::Glyph(glyph(32)));
    assert_eq!(edit.color(), ColorPick::Swatch(4));
    assert!(Edit::group(&project(json!({})), "Nope", curated(), SWATCHES).is_none());

    let edit = Edit::new_group(&project(json!({"alias": "Zoo"})), curated(), SWATCHES);
    assert_eq!(edit.title(), "New group in Zoo");
    assert_eq!(edit.primary(), "Create group");
    assert_eq!(edit.initial_name(), "");
    assert_eq!(
        (edit.current_cell(), edit.current_swatch()),
        (30, 0),
        "folder and None outlined"
    );
    let edit = Edit::new_group(&project(json!({})), curated(), SWATCHES);
    assert_eq!(edit.title(), "New group in zookeepr");
}

#[test]
fn ac_modal_11_tab_walks_the_stops_and_arrows_move_only_focus() {
    // FIXTURES §7.2.3 s-walk-modal.
    let mut edit = zk();
    keys(&mut edit, &[Next]);
    assert_eq!(
        (edit.focus(), edit.grid_cursor()),
        (Stop::Icons, 0),
        "the current choice: owl"
    );
    keys(&mut edit, &[Right]);
    assert_eq!(edit.grid_cursor(), 1);
    keys(&mut edit, &[Down]);
    assert_eq!(edit.grid_cursor(), 11, "ten columns: horse → duck");
    keys(&mut edit, &[Next]);
    assert_eq!(
        (edit.focus(), edit.swatch_cursor()),
        (Stop::Colors, 1),
        "the current choice: clay"
    );
    assert_eq!(edit.grid_cursor(), 11, "leaving the grid keeps its cursor");
    keys(&mut edit, &[Right]);
    assert_eq!(edit.swatch_cursor(), 2);
    keys(&mut edit, &[Next]);
    assert_eq!((edit.focus(), edit.swatch_cursor()), (Stop::Cancel, 2));
    assert_eq!(edit.handle(Left), Outcome::Stay, "an arrow on Cancel does not press it");
    keys(&mut edit, &[Next]);
    assert_eq!(edit.focus(), Stop::Primary);
    keys(&mut edit, &[Next]);
    assert_eq!(edit.focus(), Stop::Name, "wraps");
    assert_eq!(
        (edit.icon(), edit.color()),
        (&IconPick::Glyph(glyph(0)), ColorPick::Swatch(0))
    );
    keys(&mut edit, &[Prev]);
    assert_eq!(edit.focus(), Stop::Primary);
    keys(&mut edit, &[Prev, Prev]);
    assert_eq!(
        (edit.focus(), edit.swatch_cursor()),
        (Stop::Colors, 1),
        "re-entering starts on the current"
    );
    keys(&mut edit, &[Left, Left, Left]);
    assert_eq!(edit.swatch_cursor(), 0);
    keys(&mut edit, &[Right; 12]);
    assert_eq!(edit.swatch_cursor(), 9, "clamped at Custom");
    keys(&mut edit, &[Up, Down]);
    assert_eq!(edit.swatch_cursor(), 9);
    assert_eq!(edit.handle(Escape), Outcome::Close);

    let mut edit = Edit::worktree(&worktree(json!({})), OWN, SWATCHES);
    keys(&mut edit, &[Next]);
    assert_eq!(edit.focus(), Stop::Icons, "a worktree has the rows of a project");

    let mut edit = Edit::worktree(&worktree(json!({})), OWN, SWATCHES).without_style();
    keys(&mut edit, &[Next]);
    assert_eq!(edit.focus(), Stop::Cancel, "no icon or colour rows with an older core");
    keys(&mut edit, &[Next, Next]);
    assert_eq!(edit.focus(), Stop::Name);
    assert_eq!(edit.handle(Space), Outcome::Stay, "Space types in the name");
}

#[test]
fn grid_arrows_clamp_and_custom_spans_the_last_columns() {
    assert_eq!(grid_step(0, 48, Left), 0);
    assert_eq!(grid_step(5, 48, Left), 4);
    assert_eq!(grid_step(47, 48, Right), 48);
    assert_eq!(grid_step(48, 48, Right), 48);
    assert_eq!(grid_step(5, 48, Up), 5);
    assert_eq!(grid_step(15, 48, Up), 5);
    assert_eq!(grid_step(48, 48, Up), 38);
    assert_eq!(grid_step(39, 48, Down), 48);
    assert_eq!(grid_step(41, 48, Down), 48);
    assert_eq!(grid_step(48, 48, Down), 48);
    assert_eq!(grid_step(7, 48, Down), 17);
    assert_eq!(grid_step(7, 48, Enter), 7);
}

#[test]
fn ac_modal_09_picking_changes_the_icon_and_colour_and_save_sends_them() {
    let mut edit = zk();
    keys(&mut edit, &[Next, Right, Enter]);
    assert_eq!(edit.icon(), &IconPick::Glyph(glyph(1)));
    keys(&mut edit, &[Next, Right, Space]);
    assert_eq!((edit.color(), edit.tint()), (ColorPick::Swatch(1), Some(0xb69d7c)));
    keys(&mut edit, &[Next, Next]);
    let (method, params) = saved(edit.handle(Enter));
    assert_eq!(method, "project.rename");
    assert_eq!(params, json!({"id": "p_1", "icon": "U+F0001", "color": "sand"}));

    // The folder clears the icon, None clears the colour.
    let mut edit = zk();
    assert_eq!(edit.click_icon(30), Outcome::Stay);
    edit.click_color(0);
    assert_eq!(edit.focus(), Stop::Colors);
    edit.set_focus(Stop::Name);
    let (_, params) = saved(edit.handle(Enter));
    assert_eq!(params, json!({"id": "p_1", "icon": "none", "color": "none"}));

    // Clicks clamp to the last cell.
    let mut edit = zk();
    assert_eq!(edit.click_icon(99), Outcome::Stay);
    assert_eq!((edit.grid_cursor(), edit.focus()), (48, Stop::Glyphs));
    let mut edit = zk();
    edit.click_color(99);
    assert_eq!((edit.swatch_cursor(), edit.focus()), (9, Stop::Hex));
}

#[test]
fn ac_modal_24_save_validates_and_sends_only_changes() {
    let mut edit = zk();
    assert_eq!(edit.handle(Enter), Outcome::Close, "nothing changed");
    edit.set_name("   ");
    assert_eq!(edit.handle(Enter), Outcome::Stay);
    assert_eq!(edit.error(), Some(EMPTY_NAME));
    edit.set_name(" Zoo ");
    assert_eq!(edit.error(), None, "typing clears the error");
    let (_, params) = saved(edit.handle(Enter));
    assert_eq!(params, json!({"id": "p_1", "name": "Zoo"}));
    // Back to the project's own name clears the alias.
    let p = project(json!({"alias": "Zoo"}));
    let mut edit = Edit::project(&p, String::new(), curated(), SWATCHES);
    edit.set_name("zookeepr");
    let (_, params) = saved(edit.handle(Enter));
    assert_eq!(params, json!({"id": "p_1", "name": ""}));
    // Cancel and Primary.
    let mut edit = zk();
    keys(&mut edit, &[Prev, Prev]);
    assert_eq!(edit.focus(), Stop::Cancel);
    assert_eq!(edit.handle(Space), Outcome::Close);
    let mut edit = zk();
    edit.set_name("Zoo");
    keys(&mut edit, &[Prev]);
    assert_eq!(saved(edit.handle(Space)).0, "project.rename");
    let mut edit = zk();
    keys(&mut edit, &[Prev]);
    assert_eq!(edit.handle(Left), Outcome::Stay);
}

#[test]
fn ac_modal_22_groups_refuse_duplicates_and_the_reserved_name() {
    let p = project(json!({}));
    let mut edit = Edit::new_group(&p, curated(), SWATCHES);
    edit.set_name("Experiments");
    assert_eq!(edit.handle(Enter), Outcome::Stay);
    assert_eq!(edit.error(), Some("Experiments already exists."));
    edit.set_name("NONE");
    assert_eq!(edit.handle(Enter), Outcome::Stay);
    assert_eq!(edit.error(), Some(RESERVED_GROUP));
    edit.set_name("experiments");
    let (method, params) = saved(edit.handle(Enter));
    assert_eq!(method, "group.create");
    assert_eq!(
        params,
        json!({"project": "p_1", "name": "experiments"}),
        "a new group always goes out"
    );
    let mut edit = Edit::new_group(&p, curated(), SWATCHES);
    edit.set_name("Spikes");
    edit.click_icon(0);
    edit.click_color(5);
    edit.set_focus(Stop::Name);
    let (_, params) = saved(edit.handle(Enter));
    assert_eq!(
        params,
        json!({"project": "p_1", "name": "Spikes", "icon": "U+F0000", "color": "teal"})
    );

    let mut edit = Edit::group(&p, "Experiments", curated(), SWATCHES).expect("group");
    assert_eq!(edit.handle(Enter), Outcome::Close, "its own name is no duplicate");
    edit.set_name("Later");
    assert_eq!(edit.handle(Enter), Outcome::Stay);
    assert_eq!(edit.error(), Some("Later already exists."));
    edit.set_name("Spikes");
    let (method, params) = saved(edit.handle(Enter));
    assert_eq!(method, "group.rename");
    assert_eq!(
        params,
        json!({"project": "p_1", "group": "Experiments", "name": "Spikes"})
    );
    let mut edit = Edit::group(&p, "Experiments", curated(), SWATCHES).expect("group");
    edit.click_color(0);
    edit.set_focus(Stop::Name);
    let (_, params) = saved(edit.handle(Enter));
    assert_eq!(
        params,
        json!({"project": "p_1", "group": "Experiments", "color": "none"})
    );
}

#[test]
fn worktree_rename_sends_the_alias_or_clears_it() {
    let mut edit = Edit::worktree(&worktree(json!({})), OWN, SWATCHES);
    assert_eq!(edit.handle(Enter), Outcome::Close);
    edit.set_name("Login");
    let (method, params) = saved(edit.handle(Enter));
    assert_eq!(method, "worktree.rename");
    assert_eq!(params, json!({"id": "w_1", "name": "Login"}));
    edit.set_name("zookeepr-login");
    let (_, params) = saved(edit.handle(Enter));
    assert_eq!(
        params,
        json!({"id": "w_1", "name": ""}),
        "the directory name clears the alias"
    );
}

#[test]
fn ac_modal_45_a_worktree_sends_its_icon_and_colour_and_takes_them_back() {
    let mut edit = Edit::worktree(&worktree(json!({})), OWN, SWATCHES);
    edit.click_icon(1);
    edit.click_color(5);
    assert!(edit.shows_icon());
    let (method, params) = saved(enter(&mut edit));
    assert_eq!(method, "worktree.rename");
    assert_eq!(params, json!({"id": "w_1", "icon": "U+F0000", "color": "teal"}));

    let styled = json!({"icon": {"nf": "U+F0000"}, "color": "teal"});
    let mut edit = Edit::worktree(&worktree(styled), OWN, SWATCHES);
    assert_eq!((edit.current_cell(), edit.current_swatch()), (1, 5));
    edit.click_icon(0);
    edit.click_color(0);
    let (_, params) = saved(enter(&mut edit));
    assert_eq!(params, json!({"id": "w_1", "icon": "none", "color": "none"}));
}

#[test]
fn ac_tabs_23_a_tab_sends_what_changed_and_no_name_gives_the_programs_title_back() {
    let info = |fields: serde_json::Value| -> TerminalInfo {
        let mut tab = json!({"id": "t_00000001", "title": "⠋ zsh", "env": "native", "cwd": "/home/u/src", "worktree": "/home/u/src",
            "kind": "shell", "running": true, "persistence": "durable"});
        for (key, value) in fields.as_object().expect("fields") {
            tab[key] = value.clone();
        }
        serde_json::from_value(tab).expect("a terminal")
    };
    let open = |fields| Edit::terminal(&info(fields), crate::icons::Icon::Shell, "~/src".into(), OWN, SWATCHES);
    let mut edit = open(json!({}));
    assert_eq!((edit.title(), edit.initial_name()), ("Edit tab", "zsh"));
    assert_eq!(edit.info(), Some(&Info::Path("~/src".into())));
    assert_eq!(edit.own_icon(), Some(Own::Program(crate::icons::Icon::Shell)));
    assert!(edit.selects_name() && edit.shows_icon());
    assert_eq!(enter(&mut edit), Outcome::Close, "nothing changed");
    edit.click_icon(2);
    let (method, params) = saved(enter(&mut edit));
    assert_eq!(method, "terminal.update");
    let icon_alone = json!({"id": "t_00000001", "icon": "U+F0001"});
    assert_eq!(params, icon_alone, "the program's title is not made the user's");

    let mut edit = open(json!({"icon": {"nf": "U+F0001"}, "color": "clay"}));
    edit.set_name("  build\n");
    edit.click_icon(0);
    edit.click_color(0);
    let (_, params) = saved(enter(&mut edit));
    let back = json!({"id": "t_00000001", "title": "build", "icon": "none", "color": "none"});
    assert_eq!(params, back);
    for none in ["", "   ", "⠋"] {
        edit.set_name(none);
        let (_, params) = saved(enter(&mut edit));
        assert_eq!(params["title"], "", "{none:?}");
    }
}

/// Lines of the glyph table, in its order (inflating and searching all of it is `ac_modal_15`'s to cover).
const RUST_GLYPHS: &str = "cod-workspace_trusted\tebc1\ncod-workspace_untrusted\tebc2\ndev-rust\te7a8\n\
md-language_rust\tf1617\nseti-rust\te68b\nzz-other\tf000\n";

#[test]
fn ac_modal_13_14_custom_icon_searches_and_picks() {
    let mut edit = zk();
    keys(&mut edit, &[Next, Up, Down, Down, Down, Down, Down]);
    assert_eq!(edit.grid_cursor(), 48);
    keys(&mut edit, &[Enter]);
    assert_eq!(edit.focus(), Stop::Glyphs);
    assert_eq!(edit.glyphs().map(|(h, at)| (h.len(), at)), Some((0, 0)));
    keys(&mut edit, &[Next]);
    assert_eq!(edit.focus(), Stop::Colors, "the search replaces the grid stop");
    keys(&mut edit, &[Prev]);
    edit.set_query(RUST_GLYPHS, "rust");
    let names: Vec<&str> = edit
        .glyphs()
        .map(|(h, _)| h.iter().map(|h| h.name.as_str()).collect())
        .unwrap_or_default();
    assert_eq!(
        names,
        [
            "dev-rust",
            "seti-rust",
            "md-language_rust",
            "cod-workspace_trusted",
            "cod-workspace_untrusted"
        ]
    );
    keys(&mut edit, &[Down, Down, Up]);
    assert_eq!(edit.glyphs().map(|(_, at)| at), Some(1));
    keys(&mut edit, &[Down; 9]);
    assert_eq!(
        edit.glyphs().map(|(_, at)| at),
        Some(5),
        "Choose image… is the last row"
    );
    assert_eq!(edit.handle(Enter), Outcome::ChooseImage);
    keys(&mut edit, &[Up, Up, Up, Up, Up, Up, Up, Left]);
    assert_eq!(edit.glyphs().map(|(_, at)| at), Some(0));
    keys(&mut edit, &[Enter]);
    assert_eq!(edit.icon(), &IconPick::Glyph('\u{e7a8}'));
    assert_eq!(
        (edit.glyphs(), edit.focus(), edit.grid_cursor()),
        (None, Stop::Icons, 48)
    );
    assert_eq!(edit.current_cell(), 48, "a searched glyph outlines Custom…");
    let (_, params) = saved({
        edit.set_focus(Stop::Name);
        edit.handle(Enter)
    });
    assert_eq!(params, json!({"id": "p_1", "icon": "U+E7A8"}));

    // Clicks, the back chevron, an image.
    let mut edit = zk();
    edit.click_icon(48);
    edit.set_query(RUST_GLYPHS, "U+F1617");
    assert_eq!(edit.click_glyph(1), Outcome::ChooseImage);
    edit.set_image("C:\\icons\\split-16.TXT");
    assert!(edit.glyphs().is_some(), "not a PNG or SVG");
    assert_eq!(
        (edit.error(), edit.icon()),
        (Some(NOT_IMAGE), &IconPick::Glyph(glyph(0))),
        "said, not ignored"
    );
    edit.set_image("C:\\icons\\split-16.PNG");
    assert_eq!(edit.icon(), &IconPick::Image("C:\\icons\\split-16.PNG".into()));
    assert_eq!(edit.error(), None, "a valid file clears the error");
    assert_eq!(edit.glyphs(), None);
    edit.set_image("/i/a.svg");
    assert_eq!(edit.icon(), &IconPick::Image("/i/a.svg".into()));
    edit.click_icon(48);
    edit.set_query(RUST_GLYPHS, "f1617");
    assert_eq!(edit.click_glyph(0), Outcome::Stay);
    assert_eq!(edit.icon(), &IconPick::Glyph('\u{f1617}'));
    edit.click_icon(48);
    edit.back();
    assert_eq!((edit.glyphs(), edit.focus()), (None, Stop::Icons));
    edit.set_focus(Stop::Name);
    edit.back();
    assert_eq!(edit.focus(), Stop::Name, "back without the view changes nothing");
    edit.set_query(RUST_GLYPHS, "rust");
    assert_eq!(edit.glyphs(), None, "a query without the view is ignored");
    let mut edit = zk();
    edit.click_icon(48);
    edit.set_query(RUST_GLYPHS, "");
    assert_eq!(edit.click_glyph(3), Outcome::ChooseImage, "no hits: only Choose image…");
}

/// AC-SSH-60: on a server the last hit is the last row, and no key or click asks for an image.
#[test]
fn without_images_the_glyphs_are_all_there_is() {
    let mut edit = zk().without_images();
    assert!(!edit.images() && zk().images());
    edit.click_icon(48);
    assert_eq!(edit.handle(ModalKey::Enter), Outcome::Stay, "no hits");
    keys(&mut edit, &[ModalKey::Down]);
    assert_eq!(edit.glyphs().map(|(_, at)| at), Some(0));
    edit.set_query(RUST_GLYPHS, "rust");
    let last = edit.glyphs().map_or(0, |(hits, _)| hits.len()) - 1;
    keys(&mut edit, &[ModalKey::Down; 9]);
    assert_eq!(edit.glyphs().map(|(_, at)| at), Some(last));
    assert_eq!(edit.click_glyph(last + 1), Outcome::Stay);
}

#[test]
fn ac_modal_14_search_ranks_codepoints_whole_names_word_starts_then_the_rest() {
    let lines = "a-bar\tf001\nb-foobar\tf002\nc-foo_bar\tf003\nd-bar\tf004\ne-x\tf1617\nf-bard\tf005\nbad\nz-y\tzz\n";
    let names = |q: &str| -> Vec<String> { search(lines, q).into_iter().map(|h| h.name).collect() };
    assert_eq!(names("BAR"), ["a-bar", "d-bar", "c-foo_bar", "f-bard", "b-foobar"]);
    assert_eq!(names(" bar "), names("bar"));
    assert_eq!(names("a-b"), ["a-bar"], "a start-of-name match is a word start");
    assert_eq!(names("U+F1617"), ["e-x"]);
    assert_eq!(names("u+f1617"), ["e-x"]);
    assert_eq!(names("F1617"), ["e-x"]);
    assert!(names("").is_empty());
    assert!(names("f16170").is_empty(), "a scalar no glyph has");
    let hits = search(lines, "f001");
    assert_eq!(
        hits[0],
        Hit {
            name: "a-bar".into(),
            glyph: '\u{f001}',
            matched: None
        }
    );
    let hits = search(lines, "bar");
    assert_eq!(hits[2].matched, Some(6..9));
    assert_eq!(codepoint("e7a8"), Some('\u{e7a8}'));
    assert_eq!(codepoint("e7a"), None);
    assert_eq!(codepoint("1234567"), None);
    assert_eq!(codepoint("d800"), None, "a surrogate is no char");
    assert_eq!(codepoint("+e7a8"), None);
    assert_eq!(entry("x\t110000"), None);
    let many: String = (0..300).map(|i| format!("n-{i}\tf{i:03x}\n")).collect();
    assert_eq!(search(&many, "n").len(), 200);
}

#[test]
fn ac_modal_15_the_table_inflates_on_first_use_and_stays() {
    static TABLE: GlyphTable = GlyphTable::new(include_bytes!("../../../assets/glyphnames.deflate"));
    assert!(!TABLE.is_loaded());
    assert!(TABLE.packed_len() <= 300 * 1024);
    assert_eq!(
        TABLE.packed_len(),
        include_bytes!("../../../assets/glyphnames.deflate").len()
    );
    assert!(TABLE.packed_len() > 0);
    let first = TABLE.lines();
    assert!(TABLE.is_loaded());
    assert!(first.lines().count() > 10_000);
    assert!(std::ptr::eq(first, TABLE.lines()), "reused, not inflated again");
    static BROKEN: GlyphTable = GlyphTable::new(b"\xff\xff not deflate");
    assert_eq!(BROKEN.lines(), "");
}

#[test]
fn glyph_rows_follow_the_selection() {
    let lines: String = (0..10).map(|i| format!("n-{i}\tf{i:03x}\n")).collect();
    let mut edit = zk();
    assert_eq!(edit.glyph_window(), 0..0);
    edit.click_icon(48);
    edit.set_query(&lines, "n");
    assert_eq!(edit.glyph_window(), 0..6);
    keys(&mut edit, &[Down; 5]);
    assert_eq!(edit.glyph_window(), 0..6);
    keys(&mut edit, &[Down; 2]);
    assert_eq!(edit.glyph_window(), 2..8);
    keys(&mut edit, &[Down; 5]);
    assert_eq!(edit.glyph_window(), 4..10, "Choose image… selected: the last hits");
    edit.set_query(&lines, "n-3");
    assert_eq!(edit.glyph_window(), 0..1);
}

#[test]
fn ac_modal_17_18_custom_colour_follows_hex_and_drags() {
    let mut edit = zk();
    keys(&mut edit, &[Next, Next, Left]);
    keys(&mut edit, &[Right; 9]);
    keys(&mut edit, &[Enter]);
    assert_eq!(edit.focus(), Stop::Hex);
    assert_eq!(
        edit.color(),
        ColorPick::Custom(0xbe8874),
        "starts from the colour in effect"
    );
    assert_eq!(edit.hex(), "#be8874");
    edit.set_hex("#7FB4CA");
    assert_eq!(
        (edit.color(), edit.tint()),
        (ColorPick::Custom(0x7fb4ca), Some(0x7fb4ca))
    );
    let hsv = edit.picker().expect("picker");
    let (x, y) = hsv.ring();
    assert!((x - 74.2).abs() < 0.1 && (y - 25.0).abs() < 0.1, "ring at ({x}, {y})");
    assert!((hsv.bar() - 109.8).abs() < 0.1, "bar at {}", hsv.bar());
    // Invalid text keeps the tint; the error shows on Enter or Tab.
    edit.set_hex("#7fb4c");
    assert_eq!((edit.tint(), edit.hex_error()), (Some(0x7fb4ca), None));
    assert_eq!(edit.handle(Enter), Outcome::Stay);
    assert_eq!(edit.hex_error(), Some(BAD_HEX));
    edit.set_hex("#7fb4cz");
    assert_eq!(edit.hex_error(), None);
    keys(&mut edit, &[Next]);
    assert_eq!((edit.focus(), edit.hex_error()), (Stop::Cancel, Some(BAD_HEX)));
    keys(&mut edit, &[Prev]);
    assert_eq!(edit.focus(), Stop::Hex);
    edit.set_hsv(Hsv { h: 0.0, s: 1.0, v: 1.0 });
    assert_eq!(
        (edit.hex(), edit.color(), edit.hex_error()),
        ("#ff0000", ColorPick::Custom(0xff0000), None)
    );
    let (_, params) = saved(edit.handle(Enter));
    assert_eq!(params, json!({"id": "p_1", "color": "#ff0000"}));
    keys(&mut edit, &[Prev, Prev]);
    assert_eq!(edit.focus(), Stop::Icons);
    // The last swatch is a swatch, the cell after it Custom.
    let mut edit = zk();
    edit.click_color(8);
    assert_eq!((edit.color(), edit.picker()), (ColorPick::Swatch(7), None));
    // From None the picker starts grey.
    let mut edit = Edit::new_group(&project(json!({})), curated(), SWATCHES);
    edit.click_color(9);
    assert_eq!(edit.color(), ColorPick::Custom(0x7f7f7f));
    // Tab past a valid hex sets no error.
    keys(&mut edit, &[Next]);
    assert_eq!((edit.focus(), edit.hex_error()), (Stop::Cancel, None));
}

#[test]
fn hsv_round_trips_every_sector() {
    for rgb in [
        0xff0000, 0xffff00, 0x00ff00, 0x00ffff, 0x0000ff, 0xff00ff, 0x000000, 0xffffff, 0x7f7f7f, 0x7fb4ca, 0xbe8874,
        0x9fa578, 0x9992bf, 0xb889a1, 0x123456, 0x654321, 0xfe01fd,
    ] {
        assert_eq!(Hsv::from_rgb(rgb).to_rgb(), rgb, "{rgb:06x}");
    }
    let h = |rgb| Hsv::from_rgb(rgb).h;
    assert_eq!(
        [
            h(0xff0000),
            h(0xffff00),
            h(0x00ff00),
            h(0x00ffff),
            h(0x0000ff),
            h(0xff00ff)
        ],
        [0.0, 60.0, 120.0, 180.0, 240.0, 300.0]
    );
    assert_eq!(h(0xff0080).round(), 330.0, "negative (g - b) wraps");
    assert_eq!(Hsv::from_rgb(0x000000), Hsv { h: 0.0, s: 0.0, v: 0.0 });
    assert_eq!(Hsv::from_rgb(0x808080).s, 0.0);
    assert_eq!(
        Hsv {
            h: 360.0,
            s: 1.0,
            v: 1.0
        }
        .to_rgb(),
        0xff0000
    );
    assert_eq!(Hsv { h: 0.0, s: 0.0, v: 0.5 }.ring(), (0.0, 60.0));
    assert_eq!(
        Hsv {
            h: 180.0,
            s: 0.5,
            v: 1.0
        }
        .bar(),
        100.0
    );
}

#[test]
fn hex_text() {
    assert_eq!(hex(0x00000f), "#00000f");
    assert_eq!(parse_hex("#7FB4CA"), Some(0x7fb4ca));
    assert_eq!(parse_hex(" 7fb4ca "), Some(0x7fb4ca));
    assert_eq!(parse_hex("#7fb4c"), None);
    assert_eq!(parse_hex("#7fb4cag"), None);
    assert_eq!(parse_hex("#+7fb4c"), None);
    assert_eq!(parse_hex(""), None);
}

#[test]
fn icon_params() {
    assert_eq!(icon_param(&IconPick::Folder), "none");
    assert_eq!(icon_param(&IconPick::Glyph('\u{e7a8}')), "U+E7A8");
    assert_eq!(icon_param(&IconPick::Glyph('A')), "U+0041");
    assert_eq!(icon_param(&IconPick::Image("/i/a.png".into())), "/i/a.png");
}

/// The cells of what has another look by itself than a folder: that one first.
const OWN: &[(&str, char)] = &[("default", '\0'), ("owl", '\u{f0000}'), ("cat", '\u{f0001}')];

fn environment(look: &Look, address: Option<&str>) -> Edit {
    let shown = look.name.as_deref().unwrap_or("Ubuntu");
    let id = if address.is_some() { "ssh:box" } else { "wsl:Ubuntu" };
    Edit::environment(id, "Ubuntu", shown, EnvIcon::Ubuntu, look, address, None, OWN, SWATCHES)
}

fn enter(edit: &mut Edit) -> Outcome {
    edit.set_focus(Stop::Name);
    edit.handle(ModalKey::Enter)
}

#[test]
fn an_environment_sends_only_what_changed() {
    let mut edit = environment(&Look::default(), None);
    assert_eq!((edit.icon(), edit.current_cell()), (&IconPick::Folder, 0));
    assert_eq!(
        (edit.own_icon(), edit.curated()),
        (Some(Own::Env(EnvIcon::Ubuntu)), OWN)
    );
    assert_eq!(edit.address(), None);
    assert_eq!(enter(&mut edit), Outcome::Close);
    edit.click_icon(2);
    let icon = EnvEdit {
        icon: Some(Choice::Set(Icon::Nf("U+F0001".into()))),
        ..EnvEdit::default()
    };
    assert_eq!(enter(&mut edit), Outcome::SaveEnv("wsl:Ubuntu".into(), icon));
    // Back on its own icon nothing changed.
    edit.click_icon(0);
    assert_eq!(enter(&mut edit), Outcome::Close);
    edit.set_image("C:\\bee.png");
    let picture = EnvEdit {
        icon: Some(Choice::Set(Icon::Image(EnvPath("C:\\bee.png".into())))),
        ..EnvEdit::default()
    };
    assert_eq!(enter(&mut edit), Outcome::SaveEnv("wsl:Ubuntu".into(), picture));
}

#[test]
fn defaults_take_the_look_of_an_environment_back() {
    let look = Look {
        name: Some("Work".into()),
        icon: Some("U+F0000".into()),
        color: Some("teal".into()),
    };
    // Its own name typed again is no name of the user's, nor is none.
    for name in ["Ubuntu", "  "] {
        let mut edit = environment(&look, None);
        assert_eq!((edit.initial_name(), edit.current_cell()), ("Work", 1));
        edit.set_name(name);
        edit.click_icon(0);
        edit.click_color(0);
        let gone = EnvEdit {
            name: Some(None),
            icon: Some(Choice::Clear),
            color: Some(Choice::Clear),
            address: None,
        };
        assert_eq!(enter(&mut edit), Outcome::SaveEnv("wsl:Ubuntu".into(), gone));
    }
}

#[test]
fn a_server_is_refused_at_the_field_that_changed() {
    let mut edit = environment(&Look::default(), Some("dev@box"));
    assert_eq!(edit.focus(), Stop::Name);
    edit.handle(ModalKey::Prev);
    assert_eq!(edit.focus(), Stop::Address);
    edit.set_address("dev@other");
    assert_eq!(edit.address(), Some("dev@other"));
    let moved = EnvEdit {
        address: Some("dev@other".into()),
        ..EnvEdit::default()
    };
    assert_eq!(edit.handle(ModalKey::Enter), Outcome::SaveEnv("ssh:box".into(), moved));
    edit.refuse("Taken.".into());
    assert_eq!(
        (edit.address_error(), edit.error(), edit.focus()),
        (Some("Taken."), None, Stop::Address)
    );
    // The view's echo of the same text leaves the reason.
    edit.set_address("dev@other");
    assert!(edit.address_error().is_some());
    edit.set_address("dev@box");
    assert_eq!(edit.address_error(), None);
    edit.refuse("Not saved.".into());
    assert_eq!((edit.error(), edit.focus()), (Some("Not saved."), Stop::Name));
}
