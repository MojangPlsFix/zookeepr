//! The dev build's mark (DECISIONS, 2026-12-22): an app that runs with its own `ZOOKEEPR_HOME` (`just dev`,
//! `ci/win.sh launch`) says so, beside the installed app that looks the same otherwise. The window title, the tray
//! tooltip and icon (`vm/tray.rs`) and the panel head show it. Single-instance behaviour and notifications stay as
//! they are.

use zookeepr_proto::layout::Env;

/// `copy.window_title_dev_prefix`.
pub const TITLE_PREFIX: &str = "DEV · ";
/// `copy.tray_title_dev`.
pub const TRAY_TITLE: &str = "zookeepr DEV";
/// `copy.dev_label`.
pub const LABEL: &str = "DEV";

/// Whether the app is marked as a dev build. Unmarked by default: only the app's own start reads the environment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DevMark(pub bool);

impl DevMark {
    /// The mark of the instance the layout resolves from `env`: marked exactly when `ZOOKEEPR_HOME` isolates it.
    pub fn of(env: &Env) -> DevMark {
        DevMark(env.get("ZOOKEEPR_HOME").is_some())
    }

    /// The window title `title` of this instance.
    pub fn window_title(self, title: String) -> String {
        if self.0 {
            format!("{TITLE_PREFIX}{title}")
        } else {
            title
        }
    }

    /// The tray tooltip and SNI title.
    pub fn tray_title(self) -> &'static str {
        if self.0 { TRAY_TITLE } else { crate::vm::tray::TITLE }
    }

    /// The label in the panel head.
    pub fn label(self) -> Option<&'static str> {
        self.0.then_some(LABEL)
    }
}

#[cfg(test)]
mod tests {
    use zookeepr_proto::layout::Env;

    use super::*;

    fn spec_copy(key: &str) -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
        let spec: toml::Table = toml::from_str(&std::fs::read_to_string(path).expect("ui-spec")).expect("toml");
        spec["copy"][key].as_str().expect("copy string").to_owned()
    }

    /// AC-TRAY-27: an isolated home marks the title, the tray and the panel head; a normal one none of them.
    #[test]
    fn ac_tray_27_only_an_isolated_home_is_marked() {
        let mut env = Env::new();
        for home in [None, Some("")] {
            if let Some(home) = home {
                env.insert("ZOOKEEPR_HOME", home);
            }
            let mark = DevMark::of(&env);
            assert_eq!(mark.window_title("zookeepr".into()), spec_copy("window_title"));
            assert_eq!(mark.tray_title(), spec_copy("window_title"));
            assert_eq!(mark.label(), None);
        }
        env.insert("ZOOKEEPR_HOME", "/src/.dev-home");
        let mark = DevMark::of(&env);
        assert_eq!(
            mark.window_title("(2) zookeepr".into()),
            spec_copy("window_title_dev_prefix") + "(2) zookeepr"
        );
        assert_eq!(mark.tray_title(), spec_copy("tray_title_dev"));
        assert_eq!(mark.label(), Some(spec_copy("dev_label").as_str()));
    }
}
