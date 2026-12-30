//! Accessible names and roles where GPUI exposes them (AC-A11Y-08, M0.S7): after activation the AccessKit tree
//! names the rail buttons, the tabs, the palette rows, the Edit modal's fields and the dialog (title as name, body
//! as description), and reports the focused control.

use gpui::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _, TestAppContext, Window, div,
};
use zookeepr_app::{
    ui::{
        actions,
        agents::{AgentsView, PanelAgents},
        close_confirm::ConfirmView,
        edit_modal::EditModal,
        palette::PaletteView,
        projects::ProjectsView,
        rail::Rail,
        tabs::Tabs,
        theme::{CURATED_ICONS, SWATCHES},
    },
    vm::{
        edit::Edit,
        keymap::Keymap,
        metrics::ZoomStep,
        new_worktree::Source,
        palette::{Mode, Palette, Step},
        quit_stop::{Stake, dialog},
        rail::{EnvState, RailInput, RailModel},
        tabs::{Chrome, Harness, StripInput, TabInput, TabRequests, TabStatus},
    },
};

use std::collections::BTreeSet;

use zookeepr_proto::model::ProjectView;

use crate::{
    harness::{
        Scenario,
        a11y::A11yTree,
        fake_core::{real_id, settle},
        render::Driver,
        render::Shot,
    },
    splitter::{move_to, press, release},
};

struct NoDaemon;

impl TabRequests for NoDaemon {
    fn update_order(&mut self, _: &str, _: usize) {}
}

/// The controls side by side in one window.
struct Host {
    rail: Entity<Rail>,
    tabs: Entity<Tabs>,
    palette: Entity<PaletteView>,
    modal: Entity<EditModal>,
    dialog: Entity<ConfirmView>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .child(self.rail.clone())
            .child(self.tabs.clone())
            .child(self.palette.clone())
            .child(self.modal.clone())
            .child(self.dialog.clone())
    }
}

/// Edit project with a custom colour and the glyph search open: every field the modal has.
fn edit_project(cx: &mut Context<EditModal>) -> EditModal {
    let project: ProjectView = serde_json::from_value(serde_json::json!({
        "env": "native", "id": "p_00000001", "name": "zookeepr", "color": "#7fb4ca",
        "root": "/src/zookeepr", "kind": "git", "order": 0
    }))
    .expect("project view");
    let mut edit = Edit::project(&project, "~/src/zookeepr".into(), &CURATED_ICONS, &SWATCHES);
    edit.click_icon(edit.custom_cell());
    EditModal::new(edit, cx)
}

fn tab(id: &str, name: &str) -> TabInput {
    TabInput {
        id: id.into(),
        harness: Harness::Shell,
        name: name.into(),
        osc_title: None,
        user_title: None,
        status: None,
        msg: None,
        pinned: false,
        style: Default::default(),
    }
}

/// The dialog with the most buttons, before a core has listed its terminals.
fn quit_stop() -> zookeepr_app::vm::close::Dialog {
    dialog(&Stake::of([], true))
}

#[gpui::test]
fn ac_a11y_08_controls_are_named_where_gpui_exposes_them(cx: &mut TestAppContext) {
    let (host, cx) = cx.add_window_view(|_, cx| {
        let rail = RailModel::build(&RailInput {
            native: Some(EnvState::Connected),
            search: Some("Search everything  Ctrl+Shift+O".into()),
            ..RailInput::default()
        });
        let strip = StripInput {
            tabs: vec![tab("t_zsh", "zsh"), tab("t_nvim", "nvim")],
            active: Some("t_zsh".into()),
            ..StripInput::new(Chrome::LinuxClient)
        };
        let items = actions::listed_items(&["config.open", "logs.open"], &Keymap::defaults(), &|_| true);
        Host {
            rail: cx.new(|cx| Rail::new(rail, cx)),
            tabs: cx.new(|cx| Tabs::new(strip, Box::new(NoDaemon), cx)),
            palette: cx.new(|cx| PaletteView::new(Palette::open(Mode::Commands, items), cx)),
            modal: cx.new(edit_project),
            dialog: cx.new(|cx| ConfirmView::new(quit_stop(), cx)),
        }
    });
    cx.simulate_accessibility_activation();
    let modal = cx.read(|cx| host.read(cx).modal.clone());
    cx.update(|window, cx| window.focus(&gpui::Focusable::focus_handle(modal.read(cx), cx), cx));
    cx.run_until_parked();
    let json = cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        window.debug_a11y_tree_json()
    });
    let tree = A11yTree::parse(&json.expect("a11y tree after activation")).expect("tree json");
    let unnamed: Vec<&str> = tree
        .unnamed(&["Button", "Tab", "ListBoxOption", "TextInput", "AlertDialog", "CheckBox"])
        .iter()
        .map(|n| n.key.as_str())
        .collect();
    assert!(unnamed.is_empty(), "controls without a name: {unnamed:?}");
    let role = |label: &str| tree.find_label(label).map(|n| n.role.as_str());
    // Rail: the tooltip without its chord, which goes to the shortcut.
    assert_eq!(role("Settings"), Some("Button"));
    let search = tree.find_label("Search everything").expect("rail search named");
    assert_eq!(search.shortcut.as_deref(), Some("Ctrl+Shift+O"));
    assert_eq!(role("zsh"), Some("Tab"));
    assert_eq!(role("New tab"), Some("Button"));
    assert_eq!(role("Minimize"), Some("Button"));
    assert_eq!(role("Open config file"), Some("ListBoxOption"));
    for field in ["Name", "Glyph name or codepoint", "Hex colour"] {
        assert_eq!(role(field), Some("TextInput"), "{field}");
    }
    let d = quit_stop();
    assert_eq!(role(&d.title), Some("AlertDialog"));
    assert_eq!(role(&d.confirm), Some("Button"));
    assert_eq!(role("Quit, keep them running"), Some("Button"));
    assert!(json_has(&tree, &d.body), "the dialog body is its description");
    let focused = tree.focus.as_ref().and_then(|key| tree.nodes[key].label.as_deref());
    // The modal of this scene has its glyph search open.
    assert_eq!(
        focused,
        Some("Glyph name or codepoint"),
        "the focused field is reported"
    );
}

fn json_has(tree: &A11yTree, text: &str) -> bool {
    tree.nodes.values().any(|n| n.description.as_deref() == Some(text))
}

/// What running a keyboard path must do, so a path that no longer reaches its control fails.
enum Effect {
    /// This text is painted only after the keys.
    Shows(&'static str),
    /// This element is gone after the keys.
    Closes(&'static str),
    /// The keys undo a pointer drag of the handle `grab`: its left or top edge returns to where it was.
    Resets { grab: &'static str, dx: f32, dy: f32 },
}

/// The keyboard path of a control the pointer reaches without a focus stop of its own.
struct Path {
    /// The element's id before its key.
    id: &'static str,
    scene: &'static str,
    /// Chords, then text typed, then chords.
    keys: (&'static str, &'static str, &'static str),
    effect: Effect,
}

const POINTER_ONLY: &[Path] = &[
    Path {
        id: "tabs.tab.close.hit",
        scene: "c3-main",
        keys: ("ctrl-shift-w", "", ""),
        effect: Effect::Shows("Close an agent that waits for you?"),
    },
    // Running it would take the shared core's result away; `panel_signs.rs` runs it on its own.
    Path {
        id: "panel.attention.read",
        scene: "c3-main",
        keys: ("ctrl-shift-p", "mark everything", ""),
        effect: Effect::Shows("Mark everything as read"),
    },
    Path {
        id: "panel.tree.header.add",
        scene: "c3-main",
        keys: ("ctrl-shift-p", "add project", "enter"),
        effect: Effect::Shows("Add project ›"),
    },
    Path {
        id: "panel.tree.header.filter",
        scene: "c3-main",
        keys: ("ctrl-shift-s", "", ""),
        effect: Effect::Shows("Filter projects"),
    },
    Path {
        id: "panel.tree.row.actions.add.hit",
        scene: "c3-main",
        keys: ("ctrl-shift-e ctrl-shift-p", "new worktree", "enter"),
        effect: Effect::Shows("New worktree ›"),
    },
    // The menu key of the row itself.
    Path {
        id: "panel.agents.row.more",
        scene: "c3-main",
        keys: ("ctrl-shift-a shift-f10", "", ""),
        effect: Effect::Shows("Move to worktree…"),
    },
    Path {
        id: "panel.attention.row.more",
        scene: "c3-main",
        keys: ("ctrl-shift-e shift-tab shift-f10", "", ""),
        effect: Effect::Shows("Move to worktree…"),
    },
    // The menu key opens the same menu at the row.
    Path {
        id: "panel.tree.row.actions.more.hit",
        scene: "c3-main",
        keys: ("ctrl-shift-e shift-f10", "", ""),
        effect: Effect::Shows("Remove…"),
    },
    Path {
        id: "palette.row",
        scene: "f3-palette",
        keys: ("down enter", "", ""),
        effect: Effect::Closes("palette.query.input"),
    },
    Path {
        id: "palette.scrim",
        scene: "f3-palette",
        keys: ("escape", "", ""),
        effect: Effect::Closes("palette.query.input"),
    },
    // The icon grid's last cell: the grid's arrows reach it.
    Path {
        id: "modal.icon.custom",
        scene: "c3-edit-project",
        keys: (
            "tab down down down down down down down down right right right right right right right space",
            "",
            "",
        ),
        effect: Effect::Shows("Choose image…"),
    },
    Path {
        id: "modal.scrim",
        scene: "c3-edit-project",
        keys: ("escape", "", ""),
        effect: Effect::Closes("modal.name"),
    },
    Path {
        id: "panel.resize",
        scene: "c3-main",
        keys: ("ctrl-shift-p", "reset panel width", "enter"),
        effect: Effect::Resets {
            grab: "panel.resize",
            dx: 60.0,
            dy: 0.0,
        },
    },
    Path {
        id: "panel.split",
        scene: "c3-main",
        keys: ("ctrl-shift-p", "reset panel sections", "enter"),
        effect: Effect::Resets {
            grab: "panel.split:agents",
            dx: 0.0,
            dy: 60.0,
        },
    },
];

fn part(id: &str) -> &str {
    id.split_once(':').map_or(id, |(part, _)| part)
}

/// The elements of `shot` with a click listener, by the id before the key.
fn clickable(shot: &Shot, found: &mut BTreeSet<String>) {
    found.extend(
        shot.ids
            .iter()
            .filter(|b| b.visible && b.click)
            .map(|b| part(&b.id).to_owned()),
    );
}

fn run(path: &Path) {
    let mut d = Scenario::new(path.scene).open();
    let shot = d.layout();
    let present = shot.ids.iter().any(|b| b.visible && part(&b.id) == path.id);
    // Row actions show on the hovered row only; `clickable` saw them there.
    assert!(
        present || path.id.starts_with("panel.tree.row.actions"),
        "{}: not in {}",
        path.id,
        path.scene
    );
    let (first, typed, last) = path.keys;
    let keys = |d: &mut Driver| {
        d.keys(first);
        d.type_text(typed);
        d.keys(last);
        // Some paths ask the core first (closing a tab waits for its `terminal.list`).
        settle(d);
    };
    match path.effect {
        Effect::Shows(text) => {
            assert!(!d.text_dump().has(text), "{}: {text:?} before the keys", path.id);
            keys(&mut d);
            let dump = d.text_dump();
            assert!(
                dump.has(text),
                "{}: no {text:?} after the keys: {:?}",
                path.id,
                dump.strings()
            );
        }
        Effect::Closes(id) => {
            assert!(d.layout().has_id(id), "{}: no {id} before the keys", path.id);
            keys(&mut d);
            assert!(!d.layout().has_id(id), "{}: {id} still there after the keys", path.id);
        }
        Effect::Resets { grab, dx, dy } => {
            let edge = |d: &mut Driver| {
                let at = d.bounds_now(grab);
                (at.x, at.y)
            };
            let before = edge(&mut d);
            let (x, y) = d.bounds_now(grab).center();
            press(&mut d, (x, y));
            move_to(&mut d, (x + dx, y + dy), true);
            release(&mut d, (x + dx, y + dy));
            assert_ne!(edge(&mut d), before, "{}: the drag moved nothing", path.id);
            keys(&mut d);
            assert_eq!(edge(&mut d), before, "{}: the keys did not reset it", path.id);
        }
    }
}

/// One case per scene (`limits.max_test_ms`): everything clickable in `scene` has a keyboard path. `known` are controls
/// the detection must see there, so that it cannot pass by seeing nothing.
fn every_clickable_has_a_path(name: &str, scene: &str, known: &[&str]) {
    crate::harness::case(name, Some("AC-A11Y-06"), scene, "interact", || {
        let listed: Vec<&str> = POINTER_ONLY.iter().map(|p| p.id).collect();
        assert_eq!(CASED, listed, "every path has its case");

        let mut found = BTreeSet::new();
        let mut d = Scenario::new(scene).open();
        clickable(&d.layout(), &mut found);
        // Row actions show on the hovered row only.
        if scene == "c3-main" {
            d.hover(&format!("panel.tree.row:{}", real_id("base-c3", "w_fix_pty")));
            clickable(&d.layout(), &mut found);
        }
        // The detection sees controls of every kind.
        for known in known {
            assert!(found.contains(*known), "{known} not seen as clickable: {found:?}");
        }

        // The arrows are stops while they lead somewhere, which they do not in the walk (AC-TABS-45 has theirs).
        let arrows = ["tabs.back", "tabs.forward"];
        let walked = super::walk::FOCUS_IDS.iter().chain(&arrows);
        let stops: BTreeSet<&str> = walked.map(|id| part(id)).collect();
        let unreachable: Vec<&String> = found
            .iter()
            .filter(|id| !stops.contains(id.as_str()) && !POINTER_ONLY.iter().any(|p| p.id == id.as_str()))
            .collect();
        assert!(
            unreachable.is_empty(),
            "clickable without a keyboard path: {unreachable:?}"
        );
    });
}

/// AC-A11Y-06: every element of the mockup scenarios that takes a click is a focus stop the keyboard walk visits
/// (`walk.rs`) or has a keyboard path in `POINTER_ONLY` that is run here. The drag handles and the modal's scrim
/// take the pointer without a click listener, so the table alone names them.
#[test]
fn ac_a11y_06_every_pointer_only_control_has_a_keyboard_path() {
    every_clickable_has_a_path(
        "ac_a11y_06_every_pointer_only_control_has_a_keyboard_path",
        "c3-main",
        &["rail.config", "tabs.tab.close.hit", "panel.tree.row.actions.more.hit"],
    );
}

#[test]
fn ac_a11y_06_every_pointer_only_control_of_the_edit_modal_has_a_keyboard_path() {
    every_clickable_has_a_path(
        "ac_a11y_06_every_pointer_only_control_of_the_edit_modal_has_a_keyboard_path",
        "c3-edit-project",
        &["modal.btn"],
    );
}

#[test]
fn ac_a11y_06_every_pointer_only_control_of_the_palette_has_a_keyboard_path() {
    every_clickable_has_a_path(
        "ac_a11y_06_every_pointer_only_control_of_the_palette_has_a_keyboard_path",
        "f3-palette",
        &["palette.row"],
    );
}

/// One case per `POINTER_ONLY` path: each opens its scene anew, and two openings leave no room in a case's time
/// budget on a slow machine.
macro_rules! path_cases {
    ($($case:ident => $id:literal,)*) => {
        /// The ids the path cases run, in the table's order.
        const CASED: &[&str] = &[$($id),*];
        $(
            #[test]
            fn $case() {
                run_path(stringify!($case), $id);
            }
        )*
    };
}

path_cases! {
    ac_a11y_06_path_tab_close => "tabs.tab.close.hit",
    ac_a11y_06_path_mark_read => "panel.attention.read",
    ac_a11y_06_path_header_add => "panel.tree.header.add",
    ac_a11y_06_path_header_filter => "panel.tree.header.filter",
    ac_a11y_06_path_row_add => "panel.tree.row.actions.add.hit",
    ac_a11y_06_path_agents_row_more => "panel.agents.row.more",
    ac_a11y_06_path_attention_row_more => "panel.attention.row.more",
    ac_a11y_06_path_row_more => "panel.tree.row.actions.more.hit",
    ac_a11y_06_path_palette_row => "palette.row",
    ac_a11y_06_path_palette_scrim => "palette.scrim",
    ac_a11y_06_path_modal_custom_icon => "modal.icon.custom",
    ac_a11y_06_path_modal_scrim => "modal.scrim",
    ac_a11y_06_path_panel_resize => "panel.resize",
    ac_a11y_06_path_panel_split => "panel.split",
}

fn run_path(name: &str, id: &str) {
    let path = POINTER_ONLY.iter().find(|p| p.id == id).expect("a listed path");
    crate::harness::case(name, Some("AC-A11Y-06"), path.scene, "interact", || run(path));
}

/// The two lists whose rows the arrows go through while the list has the keyboard.
struct Lists {
    projects: Entity<ProjectsView>,
    sessions: Entity<PanelAgents>,
    agents: Entity<AgentsView>,
}

impl Render for Lists {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let column = div().size_full().flex().flex_col();
        column.child(self.projects.clone()).child(self.agents.clone())
    }
}

/// AC-A11Y-08: a screen reader hears the row the keyboard is on, not the window.
#[gpui::test]
fn ac_a11y_08_the_row_with_the_keyboard_is_reported(cx: &mut TestAppContext) {
    let (host, cx) = cx.add_window_view(|_, cx| {
        let model = cx.new(|_| PanelAgents::default());
        Lists {
            projects: cx.new(ProjectsView::new),
            agents: cx.new(|cx| AgentsView::new(model.clone(), cx)),
            sessions: model,
        }
    });
    let (projects, agents) = cx.read(|cx| (host.read(cx).projects.clone(), host.read(cx).agents.clone()));
    let listed: Vec<ProjectView> = ["one", "two"]
        .iter()
        .enumerate()
        .map(|(order, name)| {
            serde_json::from_value(serde_json::json!({
                "env": "native", "id": format!("p_0000000{order}"), "name": name,
                "root": format!("/src/{name}"), "kind": "git", "order": order
            }))
            .expect("project view")
        })
        .collect();
    let (sessions, now) = crate::copy::fixture_sessions("base-c3");
    cx.update(|_, cx| {
        projects.update(cx, |view, cx| view.refresh(&listed, &[], cx));
        let model = host.read(cx).sessions.clone();
        model.update(cx, |model, cx| {
            model.set(sessions, "native", now, cx);
            model.compute(ZoomStep::default(), 800.0, 800.0, Default::default());
        });
    });
    cx.simulate_accessibility_activation();
    let heard = |cx: &mut gpui::VisualTestContext| {
        let tree = strip_tree(cx);
        let named = |key: &Option<String>| {
            let node = &tree.nodes[key.as_ref().expect("reported")];
            (node.role.clone(), node.label.clone().unwrap_or_default())
        };
        (named(&tree.focus), named(&tree.active))
    };
    let told = |role: &str, name: &str| (role.to_owned(), name.to_owned());
    cx.update(|window, cx| projects.update(cx, |view, cx| view.focus_tree(window, cx)));
    assert_eq!(heard(cx), (told("Tree", "Projects"), told("TreeItem", "one")));
    cx.simulate_keystrokes("down");
    assert_eq!(heard(cx).1, told("TreeItem", "two"));

    cx.update(|window, cx| assert!(agents.update(cx, |view, cx| view.focus_list(window, cx))));
    let (list, first) = heard(cx);
    assert_eq!((list, first.0.as_str()), (told("List", "Agents"), "ListItem"));
    cx.simulate_keystrokes("down");
    let (_, second) = heard(cx);
    assert!(second.0 == "ListItem" && second != first, "{second:?}");
}

/// AC-A11Y-08: the step of a new worktree that has no placeholder says what it is, and the rows of the custom icons are
/// named buttons.
#[gpui::test]
fn ac_a11y_08_a_field_without_a_placeholder_has_a_name(cx: &mut TestAppContext) {
    let source = Source {
        project: "p_00000001".into(),
        root: "/src/zookeepr".into(),
        home: "/home/dev".into(),
        base: None,
        branches: Vec::new(),
    };
    let step = Mode::Text(Step::From(source, "fix-login".into()));
    assert_eq!(step.name().as_deref(), Some("New worktree › fix-login › from"));
    let (host, cx) = cx.add_window_view(|_, cx| Picking {
        palette: cx.new(|cx| PaletteView::new(Palette::open(step, Vec::new()), cx)),
        modal: cx.new(edit_project),
    });
    cx.simulate_accessibility_activation();
    let modal = cx.read(|cx| host.read(cx).modal.clone());
    cx.update(|window, cx| window.focus(&gpui::Focusable::focus_handle(modal.read(cx), cx), cx));
    cx.simulate_input("rocket");
    let tree = strip_tree(cx);
    let role = |label: &str| tree.find_label(label).map(|n| n.role.as_str());
    assert_eq!(role("New worktree › fix-login › from"), Some("TextInput"));
    assert_eq!(role("Back to icons"), Some("Button"));
    let first = cx.read(|cx| {
        modal.read(cx).edit().glyphs().expect("the custom icons").0[0]
            .name
            .to_string()
    });
    assert_eq!(role(&first), Some("Button"), "{first}");
}

/// A step of the palette and the custom icons.
struct Picking {
    palette: Entity<PaletteView>,
    modal: Entity<EditModal>,
}

impl Render for Picking {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.palette.clone()).child(self.modal.clone())
    }
}

/// The strip alone, for the zoom label.
struct StripHost(Entity<Tabs>);

impl Render for StripHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.0.clone())
    }
}

fn strip_tree(cx: &mut gpui::VisualTestContext) -> A11yTree {
    cx.run_until_parked();
    let json = cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        window.debug_a11y_tree_json()
    });
    A11yTree::parse(&json.expect("a11y tree after activation")).expect("tree json")
}

/// AC-TABS-35: the number of the tabs out of sight is a button whose name says how many, where, and which one asks.
#[gpui::test]
fn ac_tabs_35_the_number_names_what_is_out_of_sight(cx: &mut TestAppContext) {
    let (_, cx) = cx.add_window_view(|_, cx| {
        let mut tabs: Vec<_> = (0..60).map(|i| tab(&format!("t_{i}"), "zsh")).collect();
        tabs[59].status = Some(TabStatus::Blocked);
        let strip = StripInput {
            tabs,
            active: Some("t_0".into()),
            ..StripInput::new(Chrome::LinuxClient)
        };
        StripHost(cx.new(|cx| Tabs::new(strip, Box::new(NoDaemon), cx)))
    });
    cx.simulate_accessibility_activation();
    let tree = strip_tree(cx);
    let walk = tree.walk();
    let more = walk
        .iter()
        .filter(|node| node.label.as_deref().is_some_and(|label| label.contains(" more tabs")));
    let [node] = more.collect::<Vec<_>>()[..] else {
        panic!("one edge has tabs beyond it")
    };
    let label = node.label.as_deref().unwrap_or_default();
    assert!(
        label.ends_with(" more tabs to the right · Waits for you: zsh"),
        "{label}"
    );
    assert_eq!(node.role, "Button");
}

/// AC-TABS-26: the terminal zoom label is a button whose accessible name is its value, with the reset as its
/// description and `Ctrl+0` as its shortcut; at 100 % there is no such node.
#[gpui::test]
fn ac_tabs_26_the_zoom_labels_name_carries_its_value(cx: &mut TestAppContext) {
    let (host, cx) = cx.add_window_view(|_, cx| {
        let strip = StripInput {
            tabs: vec![tab("t_zsh", "zsh")],
            active: Some("t_zsh".into()),
            ..StripInput::new(Chrome::LinuxClient)
        };
        StripHost(cx.new(|cx| Tabs::new(strip, Box::new(NoDaemon), cx)))
    });
    cx.simulate_accessibility_activation();
    let tabs = cx.read(|cx| host.read(cx).0.clone());
    assert!(strip_tree(cx).find_label("Zoom 125%").is_none(), "no label at 100 %");
    cx.update(|_, cx| tabs.update(cx, |tabs, cx| tabs.set_zoom(ZoomStep::new(2), cx)));
    let tree = strip_tree(cx);
    let node = tree.find_label("Zoom 125%").expect("the label is named by its value");
    assert_eq!(node.role, "Button");
    assert_eq!(node.description.as_deref(), Some("Reset zoom"));
    assert_eq!(node.shortcut.as_deref(), Some("Ctrl+0"));
}
