//! WSL environment ids (`wsl:<distro>`), distro name comparison, which distros are shown (D37: the one rule that
//! discovery (`wsl.rs`), the rail and `[environments] hidden` share) and the default automount root. Pure string work.

/// What a distro's environment id starts with.
pub const PREFIX: &str = "wsl:";

/// A distro's automount root when its core does not report one (`/etc/wsl.conf` `[automount] root`).
pub const DEFAULT_AUTOMOUNT_ROOT: &str = "/mnt/";

/// Docker Desktop's internal distros start with this (`ui-spec.toml` `[environments] always_hidden_prefix`).
const DOCKER_DESKTOP_PREFIX: &str = "docker-desktop";

/// The distro name inside a `wsl:<name>` environment id; `None` for any other id or an empty name.
pub fn distro_of(env_id: &str) -> Option<&str> {
    env_id.strip_prefix(PREFIX).filter(|name| !name.is_empty())
}

/// Whether two distro names name the same distro: `wsl -d` ignores ASCII case.
pub fn same_name(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// Whether the distro is one of Docker Desktop's internal distros (`docker-desktop`, `docker-desktop-data`).
/// `my-docker-desktop` is a user distro and is kept.
pub fn is_docker_desktop(distro: &str) -> bool {
    distro
        .get(..DOCKER_DESKTOP_PREFIX.len())
        .is_some_and(|p| p.eq_ignore_ascii_case(DOCKER_DESKTOP_PREFIX))
}

/// Whether the distro is not shown and gets no connection: a Docker Desktop distro, or one whose environment id is
/// in `hidden` (`[environments] hidden`).
pub fn is_hidden(distro: &str, hidden: &[String]) -> bool {
    is_docker_desktop(distro)
        || hidden
            .iter()
            .filter_map(|id| distro_of(id))
            .any(|h| same_name(h, distro))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distro_of_wsl_ids_only() {
        for (id, distro) in [
            ("wsl:Ubuntu", Some("Ubuntu")),
            ("wsl:", None),
            ("native", None),
            ("xwsl:Ubuntu", None),
        ] {
            assert_eq!(distro_of(id), distro, "{id}");
        }
    }

    #[test]
    fn docker_desktop_is_a_prefix_match_on_the_name() {
        for (name, docker) in [
            ("docker-desktop", true),
            ("docker-desktop-data", true),
            ("Docker-Desktop", true),
            ("my-docker-desktop", false),
            ("docker-deskto", false),
            ("docker", false),
            ("", false),
            ("dockér-desktop", false),
        ] {
            assert_eq!(is_docker_desktop(name), docker, "{name}");
        }
    }

    #[test]
    fn hidden_by_name_in_any_case_or_as_docker_desktop() {
        let hidden = ["wsl:ubuntu", "native", "Debian", "wsl:"].map(str::to_owned);
        for (name, is) in [
            ("Ubuntu", true),
            ("UBUNTU", true),
            ("Ubuntu-22.04", false),
            ("Debian", false),
            ("native", false),
            ("", false),
            ("Docker-Desktop-data", true),
            ("my-docker-desktop", false),
        ] {
            assert_eq!(is_hidden(name, &hidden), is, "{name}");
        }
        assert!(is_hidden("docker-desktop", &[]));
    }
}
