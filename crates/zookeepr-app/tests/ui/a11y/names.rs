//! Accessible names and roles where GPUI exposes them (AC-A11Y-08, M0.S7): after activation the AccessKit tree
//! names the rail buttons, the tabs, the palette rows, the Edit modal's fields and the dialog (title as name, body
//! as description), and reports the focused control.

use gpui::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _, TestAppContext, Window, div,
};
use zookeepr_app::{
    ui::{
        actions,
        close_confirm::ConfirmView,
        palette::PaletteView,
        rail::Rail,
        tabs::Tabs,
        text_input::{TextInput, TextInputStyle},
    },
    vm::{
        close::quit_stop_dialog,
        keymap::Keymap,
        metrics::ZoomStep,
        palette::{Mode, Palette},
        rail::{EnvState, RailInput, RailModel},
        tabs::{Chrome, Harness, StripInput, TabInput, TabRequests},
    },
};

use crate::harness::a11y::A11yTree;

struct NoDaemon;

impl TabRequests for NoDaemon {
    fn update_order(&mut self, _: &str, _: usize) {}
    fn update_title(&mut self, _: &str, _: &str) {}
}

/// The controls side by side in one window.
struct Host {
    rail: Entity<Rail>,
    tabs: Entity<Tabs>,
    palette: Entity<PaletteView>,
    name: Entity<TextInput>,
    dialog: Entity<ConfirmView>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .child(self.rail.clone())
            .child(self.tabs.clone())
            .child(self.palette.clone())
            .child(self.name.clone())
            .child(self.dialog.clone())
    }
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
    }
}

#[gpui::test]
fn ac_a11y_08_controls_are_named_where_gpui_exposes_them(cx: &mut TestAppContext) {
    let (host, cx) = cx.add_window_view(|_, cx| {
        let rail = RailModel::build(&RailInput {
            native: Some(EnvState::Connected),
            ..RailInput::default()
        });
        let strip = StripInput {
            tabs: vec![tab("t_zsh", "zsh"), tab("t_nvim", "nvim")],
            active: Some("t_zsh".into()),
            ..StripInput::new(Chrome::LinuxClient)
        };
        let items = actions::settings_items(&Keymap::defaults(), &|_| true);
        Host {
            rail: cx.new(|cx| Rail::new(rail, cx)),
            tabs: cx.new(|cx| Tabs::new(strip, Box::new(NoDaemon), cx)),
            palette: cx.new(|cx| PaletteView::new(Palette::open(Mode::Settings, items), cx)),
            name: cx.new(|cx| TextInput::new("", TextInputStyle::field(), cx).named("Name")),
            dialog: cx.new(|cx| ConfirmView::new(quit_stop_dialog(), cx)),
        }
    });
    cx.simulate_accessibility_activation();
    let dialog = cx.read(|cx| host.read(cx).dialog.clone());
    cx.update(|window, cx| window.focus(&gpui::Focusable::focus_handle(dialog.read(cx), cx), cx));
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
    let search = tree.find_label("Go to session").expect("rail search named");
    assert_eq!(search.shortcut.as_deref(), Some("Ctrl+Shift+O"));
    assert_eq!(role("zsh"), Some("Tab"));
    assert_eq!(role("New tab"), Some("Button"));
    assert_eq!(role("Minimize"), Some("Button"));
    assert_eq!(role("Open config"), Some("ListBoxOption"));
    assert_eq!(role("Name"), Some("TextInput"));
    let d = quit_stop_dialog();
    assert_eq!(role(&d.title), Some("AlertDialog"));
    assert_eq!(role(&d.confirm), Some("Button"));
    assert!(json_has(&tree, &d.body), "the dialog body is its description");
}

fn json_has(tree: &A11yTree, text: &str) -> bool {
    tree.nodes.values().any(|n| n.description.as_deref() == Some(text))
}

/// The keyboard path of a control the pointer reaches without a focus stop of its own.
enum Path {
    /// A registered action: palette row and, where it has one, its chord.
    Action(&'static str),
    /// A key on the focused overlay (`Escape` cancels it as a click on its scrim does).
    Key(&'static str),
}

/// Pointer-only controls of c3-main, f3-palette and c3-edit-project (everything else clickable is a focus stop the
/// keyboard walk visits, `walk.rs`).
const POINTER_ONLY: &[(&str, Path)] = &[
    ("tabs.tab.close", Path::Action("tab.close")),
    ("panel.tree.row.actions.add", Path::Action("worktree.create")),
    // `⋯` opens the palette on the row's actions; the palette lists them for the tree cursor.
    ("panel.tree.row.actions.more", Path::Action("palette.open")),
    ("panel.tree.header.add", Path::Action("project.add")),
    ("panel.attention.more", Path::Action("session.goto")),
    ("panel.resize", Path::Action("panel.reset_width")),
    ("panel.split", Path::Action("panel.reset_sections")),
    ("palette.row", Path::Key("down")),
    ("palette.scrim", Path::Key("escape")),
    ("modal.scrim", Path::Key("escape")),
    ("dialog.scrim", Path::Key("escape")),
];

/// AC-A11Y-06: every pointer-only control has a keyboard path, an action of the registry or a key.
#[test]
fn ac_a11y_06_every_pointer_only_control_has_a_keyboard_path() {
    crate::harness::case(
        "ac_a11y_06_every_pointer_only_control_has_a_keyboard_path",
        Some("AC-A11Y-06"),
        "c3-main, c3-edit-project, f3-palette",
        "unit",
        || {
            for (id, path) in POINTER_ONLY {
                match path {
                    Path::Action(action) => assert!(
                        actions::find(action).is_some() || *action == actions::PALETTE_OPEN,
                        "{id}: {action} is not a registered action"
                    ),
                    Path::Key(key) => assert!(
                        zookeepr_app::vm::keymap::Chord::parse(key).is_some(),
                        "{id}: {key} is not a key"
                    ),
                }
            }
        },
    );
}

/// The strip alone, for the zoom label.
struct StripHost(Entity<Tabs>);

impl Render for StripHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.0.clone())
    }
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
    let tree = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        let json = cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            window.debug_a11y_tree_json()
        });
        A11yTree::parse(&json.expect("a11y tree after activation")).expect("tree json")
    };
    assert!(tree(cx).find_label("Zoom 125%").is_none(), "no label at 100 %");
    cx.update(|_, cx| tabs.update(cx, |tabs, cx| tabs.set_zoom(ZoomStep::new(2), cx)));
    let tree = tree(cx);
    let node = tree.find_label("Zoom 125%").expect("the label is named by its value");
    assert_eq!(node.role, "Button");
    assert_eq!(node.description.as_deref(), Some("Reset zoom"));
    assert_eq!(node.shortcut.as_deref(), Some("Ctrl+0"));
}
