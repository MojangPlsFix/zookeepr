//! Which zookeepr this is, at the foot of the settings page (AC-CONFIG-19) and, copied, for a bug report.
//! The copied text names no computer, server, distro or path.

use zookeepr_proto::release::Version;

use crate::vm::config::same_env;
use crate::vm::dev_mark::LABEL;

/// `copy.settings_news`.
pub const NEWS: &str = "What's new";
/// `copy.settings_copied`.
pub const COPIED: &str = "Copied";
/// `copy.settings_copy_version`: the tooltip.
pub const COPY: &str = "Copy version info";
/// `copy.settings_other_core`, in its environment's row: a core of another version, and one that a restart replaces.
pub const OTHER_CORE: &str = "Runs zookeepr {version}.";
pub const OLD_CORE: &str = "Runs zookeepr {version} until Restart core.";
const RELEASES: &str = "https://github.com/MojangPlsFix/zookeepr/releases";
const DOT: &str = " · ";
/// The first build of Windows 11, which calls itself Windows 10 in the registry.
const WINDOWS_11: u32 = 22_000;

/// An operating system: its name and version (`Windows 11`), and what only a report needs (`26100`, `in WSL`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct System {
    pub name: String,
    pub detail: Option<String>,
}

/// This program and the system it runs on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Own {
    pub version: String,
    /// The hash `zookeepr --version` shows behind its version.
    pub build: Option<String>,
    pub system: System,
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
    /// The environment's id.
    pub env: String,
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
    /// `zookeepr 0.1.0-alpha.6`, with `DEV` for a dev build.
    fn program(&self) -> String {
        let dev = if self.dev { format!(" {LABEL}") } else { String::new() };
        format!("zookeepr {}{dev}", self.own.version)
    }

    /// The two lines below the categories.
    pub fn lines(&self) -> [String; 2] {
        let system = self.own.system.name.as_str();
        let second: Vec<&str> = self.own.build.as_deref().into_iter().chain([system]).collect();
        [self.program(), second.join(DOT)]
    }

    /// The one line below the rows, where the categories have no column.
    pub fn line(&self) -> String {
        let parts = [Some(self.program()), self.own.build.clone()];
        parts.into_iter().flatten().collect::<Vec<_>>().join(DOT)
    }

    /// Whether `core` is of another version. That is the core's own word, a server's too: anything else than a version is
    /// not passed on.
    fn differs(&self, core: &Core) -> bool {
        core.version() != self.own.version && Version::parse(core.version()).is_some()
    }

    /// What the row of the environment `env` says when its core is of another version.
    pub fn other_core(&self, env: &str) -> Option<String> {
        let core = self.cores.iter().find(|core| same_env(&core.env, env))?;
        let text = if core.restart { OLD_CORE } else { OTHER_CORE };
        self.differs(core).then(|| text.replace("{version}", core.version()))
    }

    /// Everything, for somebody else: an environment goes by its kind, not by its name.
    pub fn copied(&self) -> String {
        let System { name, detail } = &self.own.system;
        let mut parts = vec![self.program()];
        parts.extend(self.own.build.as_ref().map(|build| format!("build {build}")));
        parts.push(
            detail
                .as_ref()
                .map_or_else(|| name.clone(), |detail| format!("{name} {detail}")),
        );
        parts.extend(self.cores.iter().filter(|core| self.differs(core)).map(|core| {
            let place = match core.place {
                Place::Native => "core",
                Place::Wsl => "core in WSL",
                Place::Server => "core on a server",
            };
            format!("{place} {}", core.version())
        }));
        parts.join(DOT)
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
pub fn windows(build: Option<&str>) -> System {
    let build = build.and_then(|build| build.parse::<u32>().ok());
    let name = match build {
        Some(build) if build < WINDOWS_11 => "Windows 10",
        Some(_) => "Windows 11",
        None => "Windows",
    };
    System {
        name: name.to_owned(),
        detail: build.map(|build| build.to_string()),
    }
}

/// Linux by its `/etc/os-release`: the distribution's name and version.
pub fn linux(os_release: &str, wsl: bool) -> System {
    let value = |key: &str| {
        let line = os_release
            .lines()
            .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))?;
        let value = line.trim().trim_matches(['"', '\'']);
        (!value.is_empty()).then(|| super::status::sanitize_msg(value))
    };
    let name = value("NAME").unwrap_or_else(|| "Linux".to_owned());
    System {
        name: match value("VERSION_ID") {
            Some(version) => format!("{name} {version}"),
            None => name,
        },
        detail: wsl.then(|| "in WSL".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn about() -> About {
        let core = |env: &str, place, build: &str, restart| Core {
            env: env.to_owned(),
            place,
            build: build.to_owned(),
            restart,
        };
        About {
            own: Own {
                version: "0.1.0-alpha.6".to_owned(),
                build: Some("583a4657".to_owned()),
                system: windows(Some("26100")),
            },
            dev: false,
            cores: vec![
                core("native", Place::Native, "0.1.0-alpha.6+583a4657", false),
                core("wsl:daniels-ubuntu", Place::Wsl, "0.1.0-alpha.5+00000001", true),
                core("ssh:secret-box", Place::Server, "0.1.0-alpha.7+00000002", false),
                core("ssh:liar", Place::Server, "0.1.0 at /home/daniel+00000003", false),
            ],
        }
    }

    /// AC-CONFIG-19: the page shows this program alone; what is copied has the cores of another version too, and names
    /// no environment.
    #[test]
    fn the_copied_text_names_nobody() {
        let about = about();
        assert_eq!(about.lines(), ["zookeepr 0.1.0-alpha.6", "583a4657 · Windows 11"]);
        assert_eq!(about.line(), "zookeepr 0.1.0-alpha.6 · 583a4657");
        assert_eq!(
            about.copied(),
            "zookeepr 0.1.0-alpha.6 · build 583a4657 · Windows 11 26100 · core in WSL 0.1.0-alpha.5 · core on a \
             server 0.1.0-alpha.7"
        );
    }

    /// AC-CONFIG-19: a core of another version is told in its environment's row, a distro by its name in any case.
    #[test]
    fn a_core_of_another_version_is_told_where_it_runs() {
        let about = about();
        for (env, text) in [
            ("native", None),
            (
                "wsl:Daniels-Ubuntu",
                Some("Runs zookeepr 0.1.0-alpha.5 until Restart core."),
            ),
            ("ssh:secret-box", Some("Runs zookeepr 0.1.0-alpha.7.")),
            ("ssh:liar", None),
            ("wsl:Arch", None),
        ] {
            assert_eq!(about.other_core(env).as_deref(), text, "{env}");
        }
    }

    #[test]
    fn a_dev_build_says_so_and_has_no_release_of_its_own() {
        let mut about = about();
        assert_eq!(about.news_url(), format!("{RELEASES}/tag/v0.1.0-alpha.6"));
        about.dev = true;
        // Not known until the first link has started.
        about.own.build = None;
        assert_eq!(about.lines(), ["zookeepr 0.1.0-alpha.6 DEV", "Windows 11"]);
        assert_eq!(about.line(), "zookeepr 0.1.0-alpha.6 DEV");
        assert!(
            about
                .copied()
                .starts_with("zookeepr 0.1.0-alpha.6 DEV · Windows 11 26100 · ")
        );
        assert_eq!(about.news_url(), RELEASES);
    }

    #[test]
    fn a_system_is_told_by_its_name_and_version() {
        let told = |system: System| (system.name, system.detail);
        let is = |name: &str, detail: Option<&str>| (name.to_owned(), detail.map(str::to_owned));
        for (build, name, detail) in [
            (Some("26100"), "Windows 11", Some("26100")),
            (Some("22000"), "Windows 11", Some("22000")),
            (Some("19045"), "Windows 10", Some("19045")),
            (Some("?"), "Windows", None),
            (None, "Windows", None),
        ] {
            assert_eq!(told(windows(build)), is(name, detail));
        }
        let ubuntu = "PRETTY_NAME=\"Ubuntu 24.04.1 LTS\"\nNAME=\"Ubuntu\"\nVERSION_ID=\"24.04\"\n";
        assert_eq!(told(linux(ubuntu, true)), is("Ubuntu 24.04", Some("in WSL")));
        assert_eq!(
            told(linux("NAME='Arch Linux'\nID=arch\n", false)),
            is("Arch Linux", None)
        );
        assert_eq!(told(linux("", false)), is("Linux", None));
    }
}
