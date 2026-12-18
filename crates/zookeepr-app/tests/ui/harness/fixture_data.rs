//! The user data a scenario shows, for the `text` checks that exempt it (AC-COPY-01/02, AC-TYPE-01/04): every
//! string of its data base after its `[[delta]]` edits (names, aliases, titles, branches, paths, messages), the
//! remote names of its branches, and the text its steps type.

use std::collections::BTreeSet;

use super::{scenario::Fixture, ui_dir};

pub struct ScenarioData {
    /// Every string value of the data base, and every typed text.
    pub strings: BTreeSet<String>,
    /// Branch names: `branch` fields, `[[branch]]` names, their `origin/` remotes, and typed text (a branch about
    /// to be created).
    pub branches: BTreeSet<String>,
    /// Text the scenario's steps type (queries).
    pub typed: Vec<String>,
}

fn walk(value: &toml::Value, key: &str, data: &mut ScenarioData) {
    match value {
        toml::Value::String(s) => {
            data.strings.insert(s.clone());
            if key == "branch" || key == "upstream" {
                data.branches.insert(s.clone());
            }
        }
        toml::Value::Array(items) => items.iter().for_each(|v| walk(v, key, data)),
        toml::Value::Table(table) => {
            let is_branch = table
                .get("kind")
                .and_then(|k| k.as_str())
                .is_some_and(|k| k == "local" || k == "remote")
                && table.contains_key("name");
            if is_branch && let Some(name) = table.get("name").and_then(|n| n.as_str()) {
                data.branches.insert(name.to_owned());
            }
            table.iter().for_each(|(k, v)| walk(v, k, data));
        }
        _ => {}
    }
}

impl ScenarioData {
    pub fn of(id: &str) -> ScenarioData {
        let fixture = Fixture::load(id);
        let mut data = ScenarioData {
            strings: BTreeSet::new(),
            branches: BTreeSet::new(),
            typed: Vec::new(),
        };
        if let Some(base) = fixture.data_base() {
            let path = ui_dir().join("fixtures").join(format!("{base}.toml"));
            let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
            let table: toml::Table = toml::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            walk(&toml::Value::Table(table), "", &mut data);
            for delta in fixture.deltas() {
                walk(&toml::Value::Table(delta), "", &mut data);
            }
        }
        data.typed = fixture.step.iter().filter_map(|s| s.text.clone()).collect();
        for typed in &data.typed {
            data.strings.insert(typed.clone());
            data.branches.insert(typed.clone());
        }
        let remotes: Vec<String> = data.branches.iter().map(|b| format!("origin/{b}")).collect();
        data.branches.extend(remotes);
        data
    }

    /// Whether `word` is user data: one of the strings, or a word of one (split at whitespace or `/`), also with
    /// the sentence punctuation around it removed (`docs/PLAN.md` in the message `Allow edit to docs/PLAN.md?`).
    pub fn has_word(&self, word: &str) -> bool {
        let punct = |c: char| matches!(c, '.' | ',' | '?' | '!' | ':' | ';' | '…' | '(' | ')' | '"' | '\'');
        self.strings.iter().any(|s| {
            s == word
                || s.split(|c: char| c.is_whitespace() || c == '/').any(|w| w == word)
                || s.split_whitespace().any(|w| w.trim_matches(punct) == word)
        })
    }

    /// Whether `text` is user data, or a prefix of it cut by an ellipsis (`feat…`).
    pub fn is_data(&self, text: &str) -> bool {
        let (text, cut) = match text.strip_suffix('…') {
            Some(prefix) => (prefix, true),
            None => (text, false),
        };
        self.strings
            .iter()
            .any(|s| if cut { s.starts_with(text) } else { s == text })
    }

    /// Whether `text` is a branch, or one cut by an ellipsis.
    pub fn is_branch(&self, text: &str) -> bool {
        match text.strip_suffix('…') {
            Some(prefix) => self.branches.iter().any(|b| b.starts_with(prefix)),
            None => self.branches.contains(text),
        }
    }
}
