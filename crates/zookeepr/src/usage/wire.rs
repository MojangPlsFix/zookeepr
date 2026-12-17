//! Which providers a daemon registers and where each reads (M4.Q8, Q9, Q12; D48, D52): the environment-local
//! credential roots of the instance layout, handed to the three providers with the transport that reaches their
//! hosts. Outbound calls are off in isolated mode unless enabled ([`network_allowed`]): then nothing is registered.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use zookeepr_proto::layout::{Layout, ProviderRoots};

use super::claude::Claude;
use super::codex::Codex;
use super::copilot_sys::provider as copilot_provider;
use super::cred_fs_sys::StdFs;
use super::http::{Transport, network_allowed};
use super::provider::Providers;

/// The machine-wide Codex config files a daemon outside isolation also checks for a rerouted usage host.
#[cfg(unix)]
const SYSTEM_CODEX: [&str; 2] = ["/etc/codex/config.toml", "/etc/codex/managed_config.toml"];
#[cfg(not(unix))]
const SYSTEM_CODEX: [&str; 0] = [];

/// Where the providers of one daemon read, and whether they may call out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub claude_root: PathBuf,
    pub claude_json: PathBuf,
    pub codex_home: PathBuf,
    pub codex_system: Vec<PathBuf>,
    pub copilot_root: PathBuf,
    pub isolated: bool,
    pub network: bool,
}

/// The Claude account file: `<root>/.claude.json` when the root is the instance's own (`CLAUDE_CONFIG_DIR` set,
/// or an isolated instance's fixture root), else `~/.claude.json` beside the default `~/.claude`.
#[must_use]
pub fn claude_json(root: &Path, own_root: bool) -> PathBuf {
    match root.parent() {
        Some(home) if !own_root => home.join(".claude.json"),
        _ => root.join(".claude.json"),
    }
}

impl Plan {
    /// The plan for `layout`; `claude_config_dir` is whether `CLAUDE_CONFIG_DIR` is set and `allow_network` is
    /// the value of `ZOOKEEPR_ALLOW_NETWORK`.
    #[must_use]
    pub fn of(layout: &Layout, claude_config_dir: bool, allow_network: Option<&str>) -> Self {
        Self::from_roots(
            &layout.providers,
            layout.home.as_deref(),
            claude_config_dir,
            allow_network,
        )
    }

    /// The plan for provider `roots` under the isolated home `home` (`None`: the user's own).
    #[must_use]
    pub fn from_roots(
        roots: &ProviderRoots,
        home: Option<&Path>,
        claude_config_dir: bool,
        allow_network: Option<&str>,
    ) -> Self {
        let isolated = home.is_some();
        let fixture_root = home.is_some_and(|home| roots.claude.starts_with(home));
        Self {
            claude_root: roots.claude.clone(),
            claude_json: claude_json(&roots.claude, claude_config_dir || fixture_root),
            codex_home: roots.codex.clone(),
            codex_system: if isolated {
                Vec::new()
            } else {
                SYSTEM_CODEX.iter().map(PathBuf::from).collect()
            },
            copilot_root: roots.copilot.clone(),
            isolated,
            network: network_allowed(isolated, allow_network),
        }
    }
}

/// The providers this daemon runs: none while outbound calls are off.
#[must_use]
pub fn providers(plan: &Plan, transport: &Arc<dyn Transport>) -> Providers {
    if !plan.network {
        return Vec::new();
    }
    let fs = Arc::new(StdFs);
    vec![
        Box::new(Claude::new(
            plan.claude_root.clone(),
            plan.claude_json.clone(),
            fs.clone(),
            Arc::clone(transport),
        )),
        Box::new(Codex::new(
            plan.codex_home.clone(),
            plan.codex_system.clone(),
            fs,
            Arc::clone(transport),
        )),
        Box::new(copilot_provider(&plan.copilot_root, plan.isolated)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use zookeepr_proto::usage::Provider;

    fn plan(network: bool) -> Plan {
        Plan {
            claude_root: "/h/providers/claude".into(),
            claude_json: "/h/providers/claude/.claude.json".into(),
            codex_home: "/h/providers/codex".into(),
            codex_system: Vec::new(),
            copilot_root: "/h/providers/copilot".into(),
            isolated: true,
            network,
        }
    }

    #[test]
    fn account_file_sits_beside_the_default_root_or_inside_an_own_one() {
        assert_eq!(
            claude_json(Path::new("/home/u/.claude"), false),
            Path::new("/home/u/.claude.json")
        );
        assert_eq!(
            claude_json(Path::new("/home/u/.claude"), true),
            Path::new("/home/u/.claude/.claude.json")
        );
        assert_eq!(claude_json(Path::new("/"), false), Path::new("/.claude.json"));
    }

    fn roots(claude: &str) -> ProviderRoots {
        ProviderRoots {
            claude: claude.into(),
            codex: "/c".into(),
            copilot: "/p".into(),
        }
    }

    #[test]
    fn the_plan_follows_isolation_and_the_claude_config_dir() {
        // The user's own roots: the account file beside `~/.claude`, system Codex configs checked, calls on.
        let own = Plan::from_roots(&roots("/home/u/.claude"), None, false, None);
        assert_eq!(own.claude_json, Path::new("/home/u/.claude.json"));
        assert!(own.network && !own.isolated);
        assert_eq!(own.codex_system.is_empty(), !cfg!(unix));
        // `CLAUDE_CONFIG_DIR` set: the account file lives in it.
        let set = Plan::from_roots(&roots("/cfg"), None, true, None);
        assert_eq!(set.claude_json, Path::new("/cfg/.claude.json"));
        // An isolated instance's fixture root is its own; no system configs; calls off unless allowed.
        let home = Path::new("/h");
        let fixture = Plan::from_roots(&roots("/h/providers/claude"), Some(home), false, None);
        assert_eq!(fixture.claude_json, Path::new("/h/providers/claude/.claude.json"));
        assert!(fixture.isolated && !fixture.network && fixture.codex_system.is_empty());
        assert!(Plan::from_roots(&roots("/h/providers/claude"), Some(home), false, Some("1")).network);
        // Isolated with the real home allowed: the roots are the user's, so the default rule applies.
        let real = Plan::from_roots(&roots("/home/u/.claude"), Some(home), false, None);
        assert_eq!(real.claude_json, Path::new("/home/u/.claude.json"));
    }

    #[test]
    fn no_provider_runs_while_calls_are_off_and_all_three_otherwise() {
        let transport: Arc<dyn Transport> = Arc::new(super::super::http::Fixture::new());
        assert!(providers(&plan(false), &transport).is_empty());
        let kinds: Vec<Provider> = providers(&plan(true), &transport)
            .iter()
            .map(|p| p.provider())
            .collect();
        assert_eq!(kinds, [Provider::Claude, Provider::Codex, Provider::Copilot]);
    }

    #[test]
    fn credential_files_follow_the_plan() {
        let transport: Arc<dyn Transport> = Arc::new(super::super::http::Fixture::new());
        let all = providers(&plan(true), &transport);
        assert!(
            all[0]
                .credential_files()
                .contains(&PathBuf::from("/h/providers/claude/.credentials.json"))
        );
        assert!(
            all[1]
                .credential_files()
                .contains(&PathBuf::from("/h/providers/codex/auth.json"))
        );
    }
}
