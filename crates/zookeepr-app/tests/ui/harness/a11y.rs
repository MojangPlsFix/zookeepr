//! The `a11y` method's tree side (TEST-PLAN §3.6): parse `Window::debug_a11y_tree_json()` into nodes with role,
//! label and children, and walk it. Activation needs `VisualTestContext::simulate_accessibility_activation`
//! (docs/spikes/b-gpui.md §7: unreachable from `HeadlessAppContext`), so a11y tests use `TestAppContext`.

use std::collections::BTreeMap;

use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct A11yNode {
    pub key: String,
    pub role: String,
    pub label: Option<String>,
    pub description: Option<String>,
    pub shortcut: Option<String>,
    pub selected: bool,
    pub children: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct A11yTree {
    pub root: String,
    pub focus: Option<String>,
    /// The row that stands for the focused list around it.
    pub active: Option<String>,
    pub tab_stops: u64,
    pub nodes: BTreeMap<String, A11yNode>,
}

impl A11yTree {
    pub fn parse(json: &str) -> Result<A11yTree, String> {
        let value: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
        let text = |v: &Value| v.as_str().map(String::from);
        let root = value.get("root").and_then(text).ok_or("no root")?;
        let focus = value.get("gpui_focus").and_then(text);
        let active = value.get("active_descendant_focus").and_then(text);
        let tab_stops = value
            .pointer("/frame/tab_stop_count")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let nodes = value
            .get("nodes")
            .and_then(Value::as_object)
            .ok_or("no nodes")?
            .iter()
            .map(|(key, node)| {
                let aria = node.get("aria");
                let field = |name: &str| aria.and_then(|a| a.get(name)).and_then(text);
                let children = node
                    .get("children")
                    .and_then(Value::as_array)
                    .map(|list| list.iter().filter_map(text).collect())
                    .unwrap_or_default();
                let node = A11yNode {
                    key: key.clone(),
                    role: field("role").unwrap_or_default(),
                    label: field("label"),
                    description: field("description"),
                    shortcut: field("keyboard_shortcut"),
                    selected: aria.and_then(|a| a.get("selected")) == Some(&Value::Bool(true)),
                    children,
                };
                (key.clone(), node)
            })
            .collect();
        Ok(A11yTree {
            root,
            focus,
            active,
            tab_stops,
            nodes,
        })
    }

    /// Nodes in depth-first document order from the root.
    pub fn walk(&self) -> Vec<&A11yNode> {
        let mut out = Vec::new();
        let mut stack = vec![self.root.as_str()];
        while let Some(key) = stack.pop() {
            if let Some(node) = self.nodes.get(key) {
                out.push(node);
                stack.extend(node.children.iter().rev().map(String::as_str));
            }
        }
        out
    }

    pub fn find_label(&self, label: &str) -> Option<&A11yNode> {
        self.nodes.values().find(|n| n.label.as_deref() == Some(label))
    }

    /// Every node with one of `roles` has a non-empty label (focusable controls are named).
    pub fn unnamed(&self, roles: &[&str]) -> Vec<&A11yNode> {
        self.nodes
            .values()
            .filter(|n| roles.contains(&n.role.as_str()) && n.label.as_deref().is_none_or(str::is_empty))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TREE: &str = r#"{"root":"e","gpui_focus":"b","frame":{"tab_stop_count":2},"nodes":{
        "a":{"aria":{"role":"Button","label":"New session","keyboard_shortcut":"Control+Shift+N"}},
        "b":{"aria":{"role":"Button","label":"Settings"}},
        "c":{"aria":{"role":"Button"}},
        "d":{"children":["a","b","c"],"aria":{"role":"Application","label":"zookeepr"}},
        "e":{"children":["d"],"aria":{"role":"Window"}}}}"#;

    #[test]
    fn harness_a11y_tree_parse_and_walk() {
        let tree = A11yTree::parse(TREE).expect("parse");
        assert_eq!(tree.focus.as_deref(), Some("b"));
        assert_eq!(tree.tab_stops, 2);
        let order: Vec<&str> = tree.walk().iter().map(|n| n.key.as_str()).collect();
        assert_eq!(order, ["e", "d", "a", "b", "c"]);
        assert_eq!(
            tree.find_label("New session").and_then(|n| n.shortcut.as_deref()),
            Some("Control+Shift+N")
        );
        assert_eq!(
            tree.unnamed(&["Button"])
                .iter()
                .map(|n| n.key.as_str())
                .collect::<Vec<_>>(),
            ["c"]
        );
    }
}
