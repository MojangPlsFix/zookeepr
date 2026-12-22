//! How the app shows each harness: the only place with per-harness presentation. The core owns everything else about
//! a harness and sends its key with each terminal (`harness`, `status.harness`). A harness the app has no
//! presentation of gets the neutral icon and the display name the core gave it (`harness_descriptors`).

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use zookeepr_proto::handshake::HarnessDescriptor;

use super::Harness;
use crate::icons::Icon;

/// The core's display names of the harnesses without a presentation, by key. A [`Harness::Other`] holds its key for
/// the process's life, so both are kept for as long; a core names a handful.
static DESCRIBED: Mutex<BTreeMap<&'static str, &'static str>> = Mutex::new(BTreeMap::new());

fn described() -> MutexGuard<'static, BTreeMap<&'static str, &'static str>> {
    DESCRIBED.lock().unwrap_or_else(PoisonError::into_inner)
}

fn keep(text: &str) -> &'static str {
    Box::leak(text.into())
}

impl Harness {
    /// The built-in entries, in chooser order (PLAN §Tab strip: Shell, Claude Code, Codex, omp, Pi).
    pub const ALL: [Harness; 5] = [
        Harness::Shell,
        Harness::Claude,
        Harness::Codex,
        Harness::Omp,
        Harness::Pi,
    ];

    /// The wire and `ui-spec [icons]` key.
    pub const fn id(self) -> &'static str {
        match self {
            Harness::Shell => "shell",
            Harness::Claude => "claude",
            Harness::Codex => "codex",
            Harness::Omp => "omp",
            Harness::Pi => "pi",
            Harness::Other(key) => key,
        }
    }

    /// `ui-spec [icons]`: the asset keyed by the harness id; the terminal glyph for one the app does not know.
    pub const fn icon(self) -> Icon {
        match self {
            Harness::Shell | Harness::Other(_) => Icon::Shell,
            Harness::Claude => Icon::Claude,
            Harness::Codex => Icon::Codex,
            Harness::Omp => Icon::Omp,
            Harness::Pi => Icon::Pi,
        }
    }

    /// `ui-spec [copy] harness_names`; for another harness the name its core gave, else its key.
    pub fn name(self) -> &'static str {
        match self {
            Harness::Shell => "Shell",
            Harness::Claude => "Claude Code",
            Harness::Codex => "Codex",
            Harness::Omp => "omp",
            Harness::Pi => "Pi",
            Harness::Other(key) => described().get(key).copied().unwrap_or(key),
        }
    }

    /// The quick-launch action (`tab.new_shell` … `tab.new_pi`); empty without one.
    pub const fn action(self) -> &'static str {
        match self {
            Harness::Shell => "tab.new_shell",
            Harness::Claude => "tab.new_claude",
            Harness::Codex => "tab.new_codex",
            Harness::Omp => "tab.new_omp",
            Harness::Pi => "tab.new_pi",
            Harness::Other(_) => "",
        }
    }

    fn built_in(key: &str) -> Option<Harness> {
        Harness::ALL.into_iter().find(|h| h.id() == key)
    }

    /// The harness of the user's choice `id`: a built-in one or one a core described.
    pub fn from_id(id: &str) -> Option<Harness> {
        Harness::built_in(id).or_else(|| described().get_key_value(id).map(|(key, _)| Harness::Other(key)))
    }

    /// The harness of the key a core sent; any key is one.
    pub fn of_key(key: &str) -> Harness {
        Harness::from_id(key).unwrap_or_else(|| {
            let key = keep(key);
            described().insert(key, key);
            Harness::Other(key)
        })
    }

    /// Keeps the names a core gave its harnesses (`welcome`, `core.status`), read for those without a presentation
    /// here.
    pub fn describe(harnesses: &[HarnessDescriptor]) {
        let mut names = described();
        for harness in harnesses {
            if names.get(harness.key.as_str()) != Some(&harness.name.as_str()) {
                names.insert(keep(&harness.key), keep(&harness.name));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::jump::{self, harness_items};
    use crate::vm::keymap::Keymap;
    use crate::vm::palette::Lead;
    use crate::vm::tabs::chooser_entries;

    /// The seam (skill `zk-add-harness`): a harness the app has never heard of shows with the neutral icon and the
    /// core's name, and the new-tab chooser offers it once the core reports it installed.
    #[test]
    fn a_harness_without_a_presentation_shows_with_the_fallback_icon_and_the_cores_name() {
        let key = "zk-test-harness";
        assert_eq!(Harness::from_id(key), None, "no core described it");
        assert_eq!(chooser_entries(&[key.to_owned()]).len(), 1, "the shell alone");
        let other = Harness::of_key(key);
        assert_eq!(other, Harness::Other(key));
        assert_eq!((other.id(), other.name(), other.icon()), (key, key, Icon::Shell));
        let described = |name: &str| {
            Harness::describe(&[HarnessDescriptor {
                key: key.to_owned(),
                name: name.to_owned(),
            }]);
        };
        described("Test Harness");
        assert_eq!(other.name(), "Test Harness");
        described("Renamed");
        assert_eq!(other.name(), "Renamed");
        assert_eq!(Harness::from_id(key), Some(other));
        assert_eq!(Harness::of_key("pi"), Harness::Pi);

        let entries = chooser_entries(&[key.to_owned(), "codex".to_owned()]);
        let kinds: Vec<Harness> = entries.iter().map(|e| e.harness).collect();
        assert_eq!(kinds, [Harness::Shell, Harness::Codex, other]);
        let items = harness_items(&entries, &Keymap::default());
        let last = &items[2];
        assert_eq!(
            (last.id.as_ref(), &last.lead),
            ("harness:zk-test-harness", &Lead::Icon(Icon::Shell))
        );
        assert_eq!(jump::launch_harness(other.action()), None, "no quick-launch action");
    }
}
