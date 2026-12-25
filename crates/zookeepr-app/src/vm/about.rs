//! The footer of the settings page (AC-CONFIG-19): which zookeepr this is, for the user and, copied, for a bug report.
//! The copied text names no computer, server, distro or path.

use zookeepr_proto::release::Version;

use crate::vm::dev_mark::LABEL;

/// `copy.settings_news`.
pub const NEWS: &str = "What's new";
/// `copy.settings_copied`.
pub const COPIED: &str = "Copied";
/// `copy.settings_other_core`: a core of another version, and one that a restart replaces.
pub const OTHER_CORE: &str = "{name} runs {version}";
pub const OLD_CORE: &str = "{name} runs {version} until Restart core";
const RELEASES: &str = "https://github.com/MojangPlsFix/zookeepr/releases";
const DOT: &str = " · ";
/// The first build of Windows 11, which calls itself Windows 10 in the registry.
const WINDOWS_11: u32 = 22_000;

/// This program and the system it runs on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Own {
    pub version: String,
    /// The hash `zookeepr --version` shows behind its version.
    pub build: Option<String>,
    pub system: String,
}

/// Where a core runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Native,
    Wsl,
    Server,
}

/// The core of an environment that answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Core {
    /// The environment's name.
    pub name: String,
    pub place: Place,
    /// `<version>+<hash>`.
    pub build: String,
    /// `Restart core` replaces it.
    pub restart: bool,
}

impl Core {
    fn version(&self) -> &str {
        self.build.split_once('+').map_or(&self.build, |(version, _)| version)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct About {
    pub own: Own,
    /// The instance is marked as a dev build.
    pub dev: bool,
    pub cores: Vec<Core>,
}

impl About {
    fn text(&self, core: impl Fn(&Core) -> String) -> String {
        let Own { version, build, system } = &self.own;
        let dev = if self.dev { format!(" {LABEL}") } else { String::new() };
        let mut parts = vec![format!("zookeepr {version}{dev}")];
        parts.extend(build.as_ref().map(|build| format!("build {build}")));
        parts.push(system.clone());
        // The version is the core's own word, a server's too: anything else than one is not passed on.
        let other = |c: &&Core| c.version() != version && Version::parse(c.version()).is_some();
        parts.extend(self.cores.iter().filter(other).map(core));
        parts.join(DOT)
    }

    /// What the page shows; of the cores only those of another version.
    pub fn shown(&self) -> String {
        self.text(|core| {
            let text = if core.restart { OLD_CORE } else { OTHER_CORE };
            text.replace("{version}", core.version()).replace("{name}", &core.name)
        })
    }

    /// The same for somebody else, with the kind of an environment in place of its name.
    pub fn copied(&self) -> String {
        self.text(|core| {
            let place = match core.place {
                Place::Native => "core",
                Place::Wsl => "core in WSL",
                Place::Server => "core on a server",
            };
            format!("{place} {}", core.version())
        })
    }

    /// The page of the running version's release; a dev build may have none, so that one gets the list.
    pub fn news_url(&self) -> String {
        match Version::parse(&self.own.version) {
            Some(version) if !self.dev => format!("{RELEASES}/tag/v{version}"),
            _ => RELEASES.to_owned(),
        }
    }
}

/// Windows by the build number its registry has.
pub fn windows_text(build: Option<&str>) -> String {
    match build.and_then(|build| build.parse::<u32>().ok()) {
        Some(build) => format!("Windows {} {build}", if build < WINDOWS_11 { 10 } else { 11 }),
        None => "Windows".to_owned(),
    }
}

/// Linux by its `/etc/os-release`: the distribution's name and version.
pub fn linux_text(os_release: &str, wsl: bool) -> String {
    let value = |key: &str| {
        let line = os_release
            .lines()
            .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))?;
        let value = line.trim().trim_matches(['"', '\'']);
        (!value.is_empty()).then(|| super::status::sanitize_msg(value))
    };
    let mut text = value("NAME").unwrap_or_else(|| "Linux".to_owned());
    if let Some(version) = value("VERSION_ID") {
        text = format!("{text} {version}");
    }
    if wsl { format!("{text} in WSL") } else { text }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn about() -> About {
        let core = |name: &str, place, build: &str, restart| Core {
            name: name.to_owned(),
            place,
            build: build.to_owned(),
            restart,
        };
        About {
            own: Own {
                version: "0.1.0-alpha.6".to_owned(),
                build: Some("583a4657".to_owned()),
                system: "Windows 11 26100".to_owned(),
            },
            dev: false,
            cores: vec![
                core("Windows", Place::Native, "0.1.0-alpha.6+583a4657", false),
                core("daniels-ubuntu", Place::Wsl, "0.1.0-alpha.5+00000001", true),
                core("secret-box", Place::Server, "0.1.0-alpha.7+00000002", false),
                core("liar", Place::Server, "0.1.0 at /home/daniel+00000003", false),
            ],
        }
    }

    /// AC-CONFIG-19: only a core of another version is told, and what is copied names no environment.
    #[test]
    fn the_copied_text_names_nobody() {
        let about = about();
        assert_eq!(
            about.shown(),
            "zookeepr 0.1.0-alpha.6 · build 583a4657 · Windows 11 26100 · daniels-ubuntu runs 0.1.0-alpha.5 until \
             Restart core · secret-box runs 0.1.0-alpha.7"
        );
        assert_eq!(
            about.copied(),
            "zookeepr 0.1.0-alpha.6 · build 583a4657 · Windows 11 26100 · core in WSL 0.1.0-alpha.5 · core on a \
             server 0.1.0-alpha.7"
        );
    }

    #[test]
    fn a_dev_build_says_so_and_has_no_release_of_its_own() {
        let mut about = about();
        about.cores.clear();
        assert_eq!(about.news_url(), format!("{RELEASES}/tag/v0.1.0-alpha.6"));
        about.dev = true;
        about.own.build = None;
        assert_eq!(about.shown(), "zookeepr 0.1.0-alpha.6 DEV · Windows 11 26100");
        assert_eq!(about.news_url(), RELEASES);
    }

    #[test]
    fn a_system_is_told_by_its_name_and_version() {
        for (build, text) in [
            (Some("26100"), "Windows 11 26100"),
            (Some("22000"), "Windows 11 22000"),
            (Some("19045"), "Windows 10 19045"),
            (Some("?"), "Windows"),
            (None, "Windows"),
        ] {
            assert_eq!(windows_text(build), text);
        }
        let ubuntu = "PRETTY_NAME=\"Ubuntu 24.04.1 LTS\"\nNAME=\"Ubuntu\"\nVERSION_ID=\"24.04\"\n";
        assert_eq!(linux_text(ubuntu, true), "Ubuntu 24.04 in WSL");
        assert_eq!(linux_text("NAME='Arch Linux'\nID=arch\n", false), "Arch Linux");
        assert_eq!(linux_text("", false), "Linux");
    }
}
