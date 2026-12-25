//! The plugin of a harness whose terminal interface loads one ([`Hook::TuiPlugin`](super::super::harness::Hook)): a
//! file in a folder of zookeepr's own under `plugins/` in the harness's config dir. OpenCode 2 loads every folder there;
//! OpenCode 1 reads only files there, as plugins of its server, and takes the interface's from the `plugin` list of
//! `tui.json` and `tui.jsonc`. The list goes into `tui.jsonc`: OpenCode 2 never reads that one, and takes a `tui.json`
//! over into its own settings at its first start (as Herdr's `src/integration/opencode_config.rs`). The file's text and
//! marker are [`super::ext`]'s. Pure.

use serde_json::json;

use super::jsonc::{self, Malformed, Node};

/// The plugin's folder, its own: it goes with the file, since the harness takes every folder there for a plugin.
pub const DIR: [&str; 2] = ["plugins", "zookeepr-session"];
/// The plugin's file in [`DIR`].
pub const FILE: &str = "tui.js";
/// The settings file that lists it.
pub const CONFIG: &str = "tui.jsonc";
/// The list in [`CONFIG`], and how the plugin is named there, relative to the file.
const LIST: &str = "plugin";
const ENTRY: &str = "./plugins/zookeepr-session/tui.js";

/// Where our entry is in the list: a name, or a name with options.
fn position(list: &Node) -> Option<usize> {
    let named = |item: &Node| item.as_str().or_else(|| item.items().first()?.as_str()) == Some(ENTRY);
    list.items().iter().position(named)
}

/// The settings `text` (`None`: no file) with our plugin in the list: `Ok(None)` when it is there already.
pub fn list(text: Option<&str>) -> Result<Option<String>, Malformed> {
    let Some(text) = text.filter(|text| !text.trim().is_empty()) else {
        let fresh = serde_json::to_string_pretty(&json!({LIST: [ENTRY]})).unwrap_or_default();
        return Ok(Some(format!("{fresh}\n")));
    };
    let root = jsonc::parse(text)?;
    if !matches!(root, Node::Object { .. }) {
        return Err(Malformed);
    }
    match root.get(LIST).map(|member| &member.value) {
        Some(list @ Node::Array { .. }) if position(list).is_some() => Ok(None),
        Some(list @ Node::Array { .. }) => Ok(Some(jsonc::append(text, list, None, &json!(ENTRY)))),
        Some(_) => Err(Malformed),
        None => Ok(Some(jsonc::append(text, &root, Some(LIST), &json!([ENTRY])))),
    }
}

/// What taking our plugin out of the settings leaves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unlisted {
    /// It was not there.
    Absent,
    /// The new text.
    Text(String),
    /// Nothing: the file goes.
    Empty,
}

/// The settings `text` without our plugin, and without the list and the object it leaves empty (one with a comment of the
/// user's stays).
pub fn unlist(text: &str) -> Result<Unlisted, Malformed> {
    if text.trim().is_empty() {
        return Ok(Unlisted::Absent);
    }
    let root = jsonc::parse(text)?;
    let Node::Object { members, .. } = &root else {
        return Ok(Unlisted::Absent);
    };
    let Some(at) = members.iter().position(|member| member.key == LIST) else {
        return Ok(Unlisted::Absent);
    };
    let list = &members[at].value;
    let Some(entry) = position(list) else {
        return Ok(Unlisted::Absent);
    };
    Ok(if !jsonc::holds_only(text, list, entry) {
        Unlisted::Text(jsonc::remove(text, list, entry))
    } else if !jsonc::holds_only(text, &root, at) {
        Unlisted::Text(jsonc::remove(text, &root, at))
    } else {
        Unlisted::Empty
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(text: Option<&str>) -> String {
        list(text).unwrap().expect("a change")
    }

    #[test]
    fn a_fresh_file_lists_the_plugin_and_goes_with_it() {
        let fresh = listed(None);
        assert_eq!(fresh, format!("{{\n  \"plugin\": [\n    \"{ENTRY}\"\n  ]\n}}\n"));
        assert_eq!(listed(Some(" \n")), fresh);
        assert_eq!(list(Some(&fresh)), Ok(None));
        assert_eq!(unlist(&fresh), Ok(Unlisted::Empty));
    }

    #[test]
    fn the_users_settings_come_back_as_they_were() {
        for text in [
            "{\n  // mine\n  \"theme\": \"nord\"\n}\n",
            "{\n  \"plugin\": [\"theirs\", [\"other\", {\"a\": 1}]]\n}\n",
            "{\n  \"plugin\": [\n    // none yet\n  ]\n}\n",
        ] {
            let with = listed(Some(text));
            assert!(with.contains(ENTRY), "{with}");
            assert_eq!(list(Some(&with)), Ok(None), "once: {with}");
            assert_eq!(unlist(&with), Ok(Unlisted::Text(text.to_owned())), "{with}");
        }
        // An empty list of the user's goes with ours, the rest stays.
        let with = listed(Some("{\"theme\": \"nord\", \"plugin\": []}"));
        assert_eq!(unlist(&with), Ok(Unlisted::Text("{\"theme\": \"nord\"}".to_owned())));
        // The user gave it options.
        let options = format!("{{\"plugin\": [[\"{ENTRY}\", {{}}], \"theirs\"]}}");
        assert_eq!(list(Some(&options)), Ok(None));
        assert_eq!(
            unlist(&options),
            Ok(Unlisted::Text("{\"plugin\": [\"theirs\"]}".to_owned()))
        );
    }

    #[test]
    fn a_file_of_another_shape_is_left_alone() {
        for text in ["[]", "{\"plugin\": \"theirs\"}", "{\"plugin\""] {
            assert_eq!(list(Some(text)), Err(Malformed), "{text}");
        }
        for text in ["", "[]", "{}", "{\"plugin\": \"theirs\"}", "{\"plugin\": [\"theirs\"]}"] {
            assert_eq!(unlist(text), Ok(Unlisted::Absent), "{text}");
        }
        assert_eq!(unlist("{\"plugin\""), Err(Malformed));
    }
}
