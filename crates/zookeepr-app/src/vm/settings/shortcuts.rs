//! Shortcuts on the settings page (AC-CONFIG-12): how an action's chords read, which chord a pressed one is written
//! as, why it is refused, and the clash with another action, told before anything is saved.

use std::collections::BTreeMap;

use crate::vm::keymap::{ALLOWED_CHORDS, Chord, KeyLayout, Keymap, KeymapWarning, NONE};

/// The button that unbinds, and an unbound action's shortcut.
pub const NONE_LABEL: &str = "None";
/// `copy.settings_recording`: the shortcut's field while it waits for the keys.
pub const RECORDING: &str = "Press the keys";

/// An action's title in a sentence: without the ellipsis of one that asks further.
pub fn plain_title(title: &str) -> &str {
    title.trim_end_matches('…')
}

/// Every chord of `action`, the first one of its default or `[keys]` entry first.
pub fn shown(keymap: &Keymap, action: &str) -> Option<String> {
    let first = keymap.chord_for(action)?;
    let others = keymap.bindings().filter(|(chord, id)| *id == action && *chord != first);
    let mut text = first.to_string();
    for (chord, _) in others {
        text.push_str(&format!(", {chord}"));
    }
    Some(text)
}

/// The shortcuts as they are.
pub struct Shortcuts<'a> {
    /// `[keys]` in force.
    pub keys: &'a BTreeMap<String, String>,
    pub layout: &'a KeyLayout,
    pub actions: &'a [(&'static str, &'static str)],
}

impl Shortcuts<'_> {
    /// The text `[keys]` gets when the key that arrived as `chord` is to run `action`; `None` when it does already.
    /// The error says why it cannot.
    pub fn pressed(&self, action: &str, chord: Chord) -> Result<Option<String>, String> {
        let written = self.layout.written(chord);
        if !written.is_global() {
            return Err(format!("{written} cannot be a shortcut: {ALLOWED_CHORDS}"));
        }
        let (now, _) = self.keymap(self.keys);
        let mut own = now.bindings().filter(|(_, id)| *id == action).map(|(chord, _)| chord);
        if own.next() == Some(written) && own.next().is_none() {
            return Ok(None);
        }
        let text = written.to_string();
        match self.clash(action, Some(&text)) {
            Some(other) => Err(format!(
                "{text} is the shortcut of {other}. Press another one, or set that one to {NONE_LABEL} first"
            )),
            None => Ok(Some(text)),
        }
    }

    /// The chords of `action` now, or `none`.
    pub fn now(&self, action: &str) -> String {
        shown(&self.keymap(self.keys).0, action).unwrap_or_else(|| NONE.to_owned())
    }

    /// The text `[keys]` gets for `action` when `text` is typed for it, a chord or `none`. The error says why it cannot.
    pub fn written(&self, action: &str, text: &str) -> Result<String, String> {
        if text.trim().eq_ignore_ascii_case(NONE) {
            return Ok(NONE.to_owned());
        }
        let Some(chord) = Chord::parse(text) else {
            return Err(format!("{text} is no shortcut: write it like Ctrl+Shift+Y, or {NONE}"));
        };
        if !chord.is_global() {
            return Err(format!("{chord} cannot be a shortcut: {ALLOWED_CHORDS}"));
        }
        let text = chord.to_string();
        match self.clash(action, Some(&text)) {
            Some(other) => Err(format!(
                "{text} is the shortcut of {other}: set that one to {NONE} first"
            )),
            None => Ok(text),
        }
    }

    /// Why `action` cannot go back to its default now.
    pub fn reset_clash(&self, action: &str) -> Option<String> {
        let other = self.clash(action, None)?;
        Some(format!(
            "Its default is now the shortcut of {other}. Change that one first"
        ))
    }

    /// The title of the action that has, or would lose, the chord `action` gets with `value` (`None`: its default).
    fn clash(&self, action: &str, value: Option<&str>) -> Option<&str> {
        let mut keys = self.keys.clone();
        match value {
            Some(value) => keys.insert(action.to_owned(), value.to_owned()),
            None => keys.remove(action),
        };
        let (_, before) = self.keymap(self.keys);
        let (_, after) = self.keymap(&keys);
        after.iter().filter(|w| !before.contains(w)).find_map(|warning| {
            let KeymapWarning::Conflict { kept, dropped, .. } = warning else {
                return None;
            };
            let other = if *kept == action { *dropped } else { *kept };
            let title = self.actions.iter().find(|(id, _)| *id == other);
            Some(title.map_or(other, |(_, title)| plain_title(title)))
        })
    }

    fn keymap(&self, keys: &BTreeMap<String, String>) -> (Keymap, Vec<KeymapWarning>) {
        let (keymap, mut warnings) = Keymap::from_config(keys, self.actions.iter().map(|(id, _)| *id));
        let (keymap, more) = keymap.with_layout(self.layout.clone());
        warnings.extend(more);
        (keymap, warnings)
    }
}
