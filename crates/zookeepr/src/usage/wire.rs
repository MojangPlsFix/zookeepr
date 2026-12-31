//! Which providers a daemon registers and where each reads (M4.Q8, Q9, Q12; D48, D52): the environment-local
//! credential roots of the instance layout, handed to the three providers with the transport that reaches their
//! hosts. Outbound calls are off in isolated mode unless enabled ([`network_allowed`]): then each provider is an
//! [`Offline`] one, which reads and sends nothing and reports `unavailable` (AC-USE-43).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use zookeepr_proto::layout::{Layout, ProviderRoots};
use zookeepr_proto::usage::{Failure, Provider, Reading, Source};

use crate::agent::sys::Agents;
use crate::agent::update::gate::Gate;

use super::claude::Claude;
use super::codex::Codex;
use super::copilot_sys::{Place, provider as copilot_provider};
use super::cred_fs_sys::StdFs;
use super::http::{Transport, network_allowed};
use super::provider::{FetchCtx, FetchError, Providers, UsageProvider};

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
    /// The instance's home, whose programs alone are run for its usage; `None`: the user's own, also of an isolated instance
    /// that may use the real home.
    pub only: Option<PathBuf>,
    /// A folder in the state dir that a read of Copilot's usage has for itself.
    pub scratch: PathBuf,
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
        Self {
            only: layout.home.clone().filter(|_| !layout.real_home),
            scratch: layout.state.join("copilot-usage"),
            ..Self::from_roots(
                &layout.providers,
                layout.home.as_deref(),
                claude_config_dir,
                allow_network,
            )
        }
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
            only: home.map(Path::to_path_buf),
            scratch: PathBuf::new(),
            isolated,
            network: network_allowed(isolated, allow_network),
        }
    }
}

/// A provider of a daemon whose outbound calls are off (D52): it opens no credential file, sends nothing, starts
/// no `gh`, and answers `unavailable`, so a reload still reports every provider.
struct Offline(Provider);

/// Why an [`Offline`] provider has no reading.
const OFFLINE: &str = "Usage reads are off in an isolated instance; ZOOKEEPR_ALLOW_NETWORK=1 turns them on.";

impl UsageProvider for Offline {
    fn provider(&self) -> Provider {
        self.0
    }

    fn credential_files(&self) -> Vec<PathBuf> {
        Vec::new()
    }

    fn fetch(&self, _: &FetchCtx<'_>) -> Result<Reading, FetchError> {
        let source = match self.0 {
            Provider::Claude => Source::ClaudeOauth,
            Provider::Codex => Source::CodexHttp,
            Provider::Copilot => Source::CopilotGh,
            Provider::Unknown => Source::Unknown,
        };
        let mut err = FetchError::new(Failure::Unavailable, source);
        err.message = Some(OFFLINE.into());
        Err(err)
    }
}

/// The providers this daemon runs: [`Offline`] ones while outbound calls are off.
#[must_use]
pub fn providers(plan: &Plan, transport: &Arc<dyn Transport>, agents: &Arc<Agents>, gate: &Arc<Gate>) -> Providers {
    if !plan.network {
        return Provider::ALL
            .iter()
            .map(|&provider| Box::new(Offline(provider)) as Box<dyn UsageProvider>)
            .collect();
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
        Box::new(copilot_provider(Place {
            root: plan.copilot_root.clone(),
            only: plan.only.clone(),
            scratch: plan.scratch.clone(),
            agents: Arc::clone(agents),
            gate: Arc::clone(gate),
        })),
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
            only: Some("/h".into()),
            scratch: "/h/state/copilot-usage".into(),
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

    fn agents() -> Arc<Agents> {
        Arc::new(Agents::new(None, false))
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
    fn while_calls_are_off_every_provider_reports_unavailable_and_touches_nothing() {
        let fixture = Arc::new(super::super::http::Fixture::new());
        let transport: Arc<dyn Transport> = fixture.clone();
        let offline = providers(&plan(false), &transport, &agents(), &Arc::default());
        let kinds: Vec<Provider> = offline.iter().map(|p| p.provider()).collect();
        assert_eq!(kinds, [Provider::Claude, Provider::Codex, Provider::Copilot]);
        let switches = zookeepr_proto::msg::UsageSwitches::default();
        let ctx = FetchCtx {
            env: &zookeepr_proto::model::EnvId::Native,
            now_ms: 7,
            switches: &switches,
            manual: true,
        };
        let sources = [Source::ClaudeOauth, Source::CodexHttp, Source::CopilotGh];
        for (p, source) in offline.iter().zip(sources) {
            assert!(
                p.credential_files().is_empty(),
                "{:?} watches no credential file",
                p.provider()
            );
            let err = p.fetch(&ctx).unwrap_err();
            assert_eq!(
                (err.failure, err.source, err.auth),
                (Failure::Unavailable, source, false)
            );
            assert_eq!(err.message.as_deref(), Some(OFFLINE));
        }
        assert!(fixture.requests().is_empty(), "nothing is sent");
    }

    #[test]
    fn all_three_run_while_calls_are_on() {
        let transport: Arc<dyn Transport> = Arc::new(super::super::http::Fixture::new());
        let kinds: Vec<Provider> = providers(&plan(true), &transport, &agents(), &Arc::default())
            .iter()
            .map(|p| p.provider())
            .collect();
        assert_eq!(kinds, [Provider::Claude, Provider::Codex, Provider::Copilot]);
        assert!(
            !providers(&plan(true), &transport, &agents(), &Arc::default())[0]
                .credential_files()
                .is_empty()
        );
    }

    /// While its files are replaced Copilot is not run, and the reading says why there are no numbers.
    #[test]
    fn a_copilot_that_is_being_updated_is_not_asked() {
        let transport: Arc<dyn Transport> = Arc::new(super::super::http::Fixture::new());
        let gate = Arc::new(Gate::default());
        let all = providers(&plan(true), &transport, &agents(), &gate);
        let ctx = FetchCtx {
            env: &zookeepr_proto::model::EnvId::Native,
            now_ms: 7,
            switches: &zookeepr_proto::msg::UsageSwitches::default(),
            manual: true,
        };
        let told = || all[2].fetch(&ctx).unwrap_err().message;
        let copilot = crate::agent::harness::Harness::from_key("copilot").unwrap();
        let updating = gate.update(copilot).unwrap();
        assert_eq!(told().as_deref(), Some("Copilot CLI is being updated"));
        drop(updating);
        assert_eq!(told(), None, "none is installed under /h");
    }

    #[test]
    fn credential_files_follow_the_plan() {
        let transport: Arc<dyn Transport> = Arc::new(super::super::http::Fixture::new());
        let all = providers(&plan(true), &transport, &agents(), &Arc::default());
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
