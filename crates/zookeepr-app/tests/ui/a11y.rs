//! `a11y` tree availability (TEST-PLAN §11 M0.S7 row; the file lands with M1.U0): after activation the
//! AccessKit tree names div-based controls with their roles and follows GPUI focus.

use gpui::{
    Context, FocusHandle, InteractiveElement as _, IntoElement, ParentElement as _, Render, Role,
    StatefulInteractiveElement as _, Styled as _, TestAppContext, Window, div,
};

use crate::harness::a11y::A11yTree;

mod names;
mod tokens;
mod walk;

struct Controls {
    first: FocusHandle,
    second: FocusHandle,
}

impl Render for Controls {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("root")
            .role(Role::Application)
            .aria_label("zookeepr")
            .size_full()
            .child(
                div()
                    .id("first")
                    .role(Role::Button)
                    .aria_label("First")
                    .track_focus(&self.first)
                    .child("1"),
            )
            .child(
                div()
                    .id("second")
                    .role(Role::Button)
                    .aria_label("Second")
                    .track_focus(&self.second)
                    .child("2"),
            )
    }
}

#[gpui::test]
fn a11y_harness_tree_names_roles_and_focus(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(|_, cx| Controls {
        // Tab order lives on the focus handle (docs/spikes/b-gpui.md §7).
        first: cx.focus_handle().tab_index(0).tab_stop(true),
        second: cx.focus_handle().tab_index(1).tab_stop(true),
    });
    cx.simulate_accessibility_activation();
    let second = cx.read(|cx| view.read(cx).second.clone());
    cx.update(|window, cx| window.focus(&second, cx));
    cx.run_until_parked();
    let json = cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        window.debug_a11y_tree_json()
    });
    let tree = A11yTree::parse(&json.expect("a11y tree after activation")).expect("tree json");
    assert!(tree.unnamed(&["Button"]).is_empty());
    let focused = tree
        .focus
        .as_ref()
        .and_then(|key| tree.nodes.get(key))
        .and_then(|n| n.label.as_deref());
    assert_eq!(focused, Some("Second"));
    assert_eq!(tree.tab_stops, 2);
    let labels: Vec<&str> = tree.walk().iter().filter_map(|n| n.label.as_deref()).collect();
    assert_eq!(labels, ["zookeepr", "First", "Second"]);
}
