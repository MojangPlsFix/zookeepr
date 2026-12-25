//! How the app shows each harness: the only place with per-harness presentation. The core owns everything else about
//! a harness and sends its key with each terminal (`harness`, `status.harness`). A harness the app has no
//! presentation of gets the neutral icon and the display name the core gave it (`harness_descriptors`).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use zookeepr_proto::handshake::HarnessDescriptor;

use super::{Harness, short_name};
use crate::icons::Icon;

/// The core's display names of the harnesses without a presentation, by key. A [`Harness::Other`] holds its key for
/// the process's life, so both are kept for as long; a core names a handful.
static DESCRIBED: Mutex<BTreeMap<&'static str, &'static str>> = Mutex::new(BTreeMap::new());

/// The longest key and name of a harness, in characters.
const NAME_MAX: usize = 64;
/// How many keys and names are kept for the process's life; all the cores of a user bring a few.
const KEPT_MAX: usize = 1_024;
/// What a harness beyond that is.
const UNNAMED: Harness = Harness::Other("agent");

fn described() -> MutexGuard<'static, BTreeMap<&'static str, &'static str>> {
    DESCRIBED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `text` for the process's life; `None` once [`KEPT_MAX`] are kept.
fn keep(text: &str) -> Option<&'static str> {
    static KEPT: AtomicUsize = AtomicUsize::new(0);
    has_room(KEPT.fetch_add(1, Ordering::Relaxed)).then(|| &*Box::leak(text.into()))
}

/// Whether one more is kept beside `kept`.
fn has_room(kept: usize) -> bool {
    kept < KEPT_MAX
}

impl Harness {
    /// The built-in entries, in chooser order (PLAN §Tab strip: Shell, Claude Code, Codex, omp, Pi, OpenCode).
    pub const ALL: [Harness; 6] = [
        Harness::Shell,
        Harness::Claude,
        Harness::Codex,
        Harness::Omp,
        Harness::Pi,
        Harness::OpenCode,
    ];

    /// The wire and `ui-spec [icons]` key.
    pub const fn id(self) -> &'static str {
        match self {
            Harness::Shell => "shell",
            Harness::Claude => "claude",
            Harness::Codex => "codex",
            Harness::Omp => "omp",
            Harness::Pi => "pi",
            Harness::OpenCode => "opencode",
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
            Harness::OpenCode => Icon::OpenCode,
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
            Harness::OpenCode => "OpenCode",
            Harness::Other(key) => described().get(key).copied().unwrap_or(key),
        }
    }

    /// The quick-launch action (`tab.new_shell` … `tab.new_opencode`); empty without one.
    pub const fn action(self) -> &'static str {
        match self {
            Harness::Shell => "tab.new_shell",
            Harness::Claude => "tab.new_claude",
            Harness::Codex => "tab.new_codex",
            Harness::Omp => "tab.new_omp",
            Harness::Pi => "tab.new_pi",
            Harness::OpenCode => "tab.new_opencode",
            Harness::Other(_) => "",
        }
    }

    fn built_in(key: &str) -> Option<Harness> {
        Harness::ALL.into_iter().find(|h| h.id() == key)
    }

    /// Whether the app has a presentation of harness `key`.
    pub fn is_built_in(key: &str) -> bool {
        Harness::built_in(key).is_some()
    }

    /// Whether harness `key` has a name, the app's or one a core gave it.
    pub fn is_named(key: &str) -> bool {
        Harness::is_built_in(key) || described().get(key).is_some_and(|name| *name != key)
    }

    /// The harness of the user's choice `id`: a built-in one or one a core described.
    pub fn from_id(id: &str) -> Option<Harness> {
        Harness::built_in(id).or_else(|| described().get_key_value(id).map(|(key, _)| Harness::Other(key)))
    }

    /// The harness of the key a core sent; any key is one, but for what no harness is called.
    pub fn of_key(key: &str) -> Harness {
        Harness::from_id(key).unwrap_or_else(|| {
            let kept = Some(key).filter(|key| key.chars().count() <= NAME_MAX).and_then(keep);
            let Some(key) = kept else { return UNNAMED };
            described().insert(key, key);
            Harness::Other(key)
        })
    }

    /// Keeps the names a core gave its harnesses (`welcome`, `core.status`), read for those without a presentation
    /// here.
    pub fn describe(harnesses: &[HarnessDescriptor]) {
        let mut names = described();
        for harness in harnesses {
            let name = short_name(&harness.name, NAME_MAX);
            if harness.key.chars().count() > NAME_MAX || names.get(harness.key.as_str()) == Some(&name.as_str()) {
                continue;
            }
            let key = names.get_key_value(harness.key.as_str()).map(|(key, _)| *key);
            if let (Some(key), Some(name)) = (key.or_else(|| keep(&harness.key)), keep(&name)) {
                names.insert(key, name);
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

    /// What a core calls a harness is kept while the app runs: neither long texts nor text without end.
    #[test]
    fn a_core_cannot_have_names_kept_without_end() {
        let longest = "k".repeat(NAME_MAX);
        assert_eq!(Harness::of_key(&longest).id(), longest);
        assert_eq!(Harness::of_key(&format!("{longest}k")), UNNAMED);
        let describe = |key: &str, name: &str| {
            let (key, name) = (key.to_owned(), name.to_owned());
            Harness::describe(&[HarnessDescriptor { key, name }]);
        };
        assert!(!Harness::is_named(&longest) && Harness::is_named("claude"));
        describe(&longest, &format!("A\u{202e}\nB{}", "n".repeat(500)));
        assert!(Harness::is_named(&longest));
        let name = Harness::of_key(&longest).name();
        assert!(name.starts_with('A') && !name.contains(['\n', '\u{202e}']), "{name:?}");
        assert_eq!(name.chars().count(), NAME_MAX);
        describe(&format!("{longest}k"), "Too long");
        assert_eq!(Harness::from_id(&format!("{longest}k")), None);

        assert!(has_room(KEPT_MAX - 1) && !has_room(KEPT_MAX));
        let kept = (0..2 * KEPT_MAX).filter(|n| Harness::of_key(&format!("zk-flood-{n}")) != UNNAMED);
        assert!((KEPT_MAX / 2..=KEPT_MAX).contains(&kept.count()));
        describe("zk-late", "Late");
        assert_eq!(Harness::from_id("zk-late"), None);
        describe(&longest, "Renamed");
        assert_eq!(Harness::of_key(&longest).name(), name, "nothing more is kept");
        assert_eq!(Harness::of_key("claude"), Harness::Claude);
    }
}
