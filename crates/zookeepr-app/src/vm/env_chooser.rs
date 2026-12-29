//! Environment chooser and the stopped-distro row (M1.U17, D37; AC-STATE-06, AC-STATE-07, AC-PAL-18).
//!
//! - The palette lists `Environment: <name>` for every rail button (visible environments only, in rail order);
//!   choosing one selects it, whatever its state. Selecting a stopped distro never starts it (D37).
//! - A selected stopped distro shows the banner `Arch is stopped` with the action `Start Arch`, which starts it: the click
//!   is the user's word (D37). The panel says the same without a button of its own; a starting one shows `Starting Arch`.
//!   Who chose a tab of a stopped distro in the search did not ask for a start: a palette confirmation
//!   ([`start_confirmation`]) does, and only its accept row yields [`Command::Start`].
//! - [`allows`] is the single gate for everything the app does to an environment: a stopped distro is touched by
//!   nothing but the user's start and the cached tree, never by a `wsl.exe` run or a UNC path (D37). The
//!   `fast_env_audit` test checks that no source under `ui/` or `vm/` can do either.
//!
//! A [`Chooser`] names its rows `env.select.<n>` (the position in the snapshot taken when the palette opened)
//! and resolves a chosen id against that snapshot; a [`StartPrompt`]
//! does the same for the single `env.start` accept row. Nothing parses an environment id out of an item id.

use zookeepr_proto::model::EnvId;

use crate::vm::{
    conn_state::Phase,
    palette::{Palette, PaletteItem},
    rail::{EnvButton, EnvState},
    wsl_id,
};

/// Prefix of a palette title (`Environment: Arch`): `copy.palette_environment_row` up to its `{name}`.
pub const TITLE_PREFIX: &str = "Environment: ";
/// The id of the accept row of a start confirmation.
pub const START: &str = "env.start";
/// `panel.notice:<kind>` ids.
pub const NOTICE_STOPPED: &str = "stopped";
pub const NOTICE_STARTING: &str = "starting";

/// The chooser has a row for the first this many environments (the rail lists them all).
pub const MAX_ROWS: usize = SELECT_IDS.len();
const SELECT_IDS: [&str; 32] = [
    "env.select.0",
    "env.select.1",
    "env.select.2",
    "env.select.3",
    "env.select.4",
    "env.select.5",
    "env.select.6",
    "env.select.7",
    "env.select.8",
    "env.select.9",
    "env.select.10",
    "env.select.11",
    "env.select.12",
    "env.select.13",
    "env.select.14",
    "env.select.15",
    "env.select.16",
    "env.select.17",
    "env.select.18",
    "env.select.19",
    "env.select.20",
    "env.select.21",
    "env.select.22",
    "env.select.23",
    "env.select.24",
    "env.select.25",
    "env.select.26",
    "env.select.27",
    "env.select.28",
    "env.select.29",
    "env.select.30",
    "env.select.31",
];

/// What a chooser or confirmation row asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Select this environment (rail click equivalent).
    Select(String),
    /// Start this stopped distro: the accept row of [`start_confirmation`].
    Start(String),
}

/// The `Environment: <name>` rows of one open palette, in rail order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chooser {
    /// Id and name of each listed environment.
    envs: Vec<(String, String)>,
}

impl Chooser {
    /// A snapshot of the rail's environments (visible ones only, so hidden distros have no row).
    pub fn new(envs: &[EnvButton]) -> Chooser {
        Chooser {
            envs: envs
                .iter()
                .take(MAX_ROWS)
                .map(|e| (e.id.clone(), e.name.clone()))
                .collect(),
        }
    }

    pub fn items(&self) -> Vec<PaletteItem> {
        self.envs
            .iter()
            .zip(SELECT_IDS)
            .map(|((_, name), id)| PaletteItem::new(id, format!("{TITLE_PREFIX}{name}")))
            .collect()
    }

    /// The selection a chosen item id stands for; `None` for every other id.
    pub fn resolve(&self, id: &str) -> Option<Command> {
        let at = SELECT_IDS.iter().position(|s| *s == id)?;
        self.envs.get(at).map(|(env, _)| Command::Select(env.clone()))
    }
}

/// What the panel shows for a selected environment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Content {
    /// The live tree from the environment's core.
    Live,
    /// The cached snapshot in muted text, no git counters, and no request to the environment (D42).
    Cached,
}

pub fn content(state: EnvState) -> Content {
    match state {
        EnvState::Connected => Content::Live,
        EnvState::Starting | EnvState::Stopped | EnvState::Away => Content::Cached,
    }
}

/// The notice row of the selected environment (`panel.notice:<kind>`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    /// [`NOTICE_STOPPED`] or [`NOTICE_STARTING`].
    pub kind: &'static str,
    pub text: String,
    /// The one action's label, where no banner has it: a server's `Connect`.
    pub action: Option<String>,
}

/// `copy.server_connect`.
pub const CONNECT: &str = "Connect";

/// `Arch is stopped`: the distro called `name` in the banner and in the panel.
pub fn stopped_text(name: &str) -> String {
    format!("{name} is stopped")
}

/// `Starting Arch`, in both; while zookeepr is put there it says that.
pub fn starting_text(name: &str, setting_up: bool) -> String {
    if setting_up {
        super::set_up::setting_up(name)
    } else {
        format!("Starting {name}…")
    }
}

/// `Start Arch`: the banner's button, and the accept row of [`start_confirmation`].
pub fn start_label(name: &str) -> String {
    format!("Start {name}")
}

/// `Arch is stopped`, whose banner has the start, or `Starting Arch`; nothing for a connected or native environment. `name`
/// is the environment's.
pub fn notice(env_id: &str, name: &str, state: EnvState) -> Option<Notice> {
    if matches!(env_id.parse(), Ok(EnvId::Ssh(_))) {
        return super::server_state::panel_notice(name, state, None, false);
    }
    wsl_id::distro_of(env_id)?;
    match state {
        EnvState::Connected | EnvState::Away => None,
        EnvState::Stopped => Some(Notice {
            kind: NOTICE_STOPPED,
            text: stopped_text(name),
            action: None,
        }),
        EnvState::Starting => Some(Notice {
            kind: NOTICE_STARTING,
            text: starting_text(name, false),
            action: None,
        }),
    }
}

/// The distro a start confirmation is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartPrompt {
    env_id: String,
}

impl StartPrompt {
    /// [`Command::Start`] for the accept row's id; `None` for any other.
    pub fn resolve(&self, id: &str) -> Option<Command> {
        (id == START).then(|| Command::Start(self.env_id.clone()))
    }
}

/// The palette confirmation that starts `env_id`: `Start Arch` then `Cancel`. `None` unless the environment is
/// a listed WSL distro that is stopped (a starting or connected one never opens it, so a start cannot repeat).
pub fn start_confirmation(envs: &[EnvButton], env_id: &str) -> Option<(Palette, StartPrompt)> {
    let env = envs.iter().find(|e| e.id == env_id)?;
    wsl_id::distro_of(env_id)?;
    let name = &env.name;
    if env.state != EnvState::Stopped {
        return None;
    }
    let label = start_label(name);
    let palette = Palette::confirm(format!("{label}?"), label, START);
    Some((
        palette,
        StartPrompt {
            env_id: env_id.to_string(),
        },
    ))
}

/// Whether distro `name` is among the `running` ones; `None` when that query failed.
pub fn runs(running: Option<&[String]>, name: &str) -> Option<bool> {
    Some(running?.iter().any(|n| wsl_id::same_name(n, name)))
}

/// Whether the app connects an environment's core: one discovery reported running (the native one always is), or
/// a stopped distro once the user started it. Connecting boots a distro, so a stopped one never is
/// connected on its own (D37).
pub fn connects(discovered: EnvState, started: bool) -> bool {
    discovered == EnvState::Connected || started
}

/// After a distro's bridge ended, whether the app reconnects: not when one running-state query (`running`, `None`
/// when it failed) says the distro has stopped (`wsl --terminate`, a shutdown): it is then drawn stopped and boots
/// only when the user starts it, as at app start (D37, AC-STATE-06, AC-WSL-21).
pub fn reconnects_after_loss(running: Option<bool>) -> bool {
    running != Some(false)
}

/// What one running-state query (`running`, `None` when it failed) makes of a distro that is not connected: one a config
/// reload shows again, or one that was stopped. Nothing watched it, so what was known before does not count; only a
/// positive answer is running (D37).
pub fn shown_state(running: Option<bool>) -> EnvState {
    if running == Some(true) {
        EnvState::Connected
    } else {
        EnvState::Stopped
    }
}

/// The rail state of an environment from its connection `phase`; `linked` is whether the app connects it
/// ([`connects`]). Only a welcomed core is connected; a linked one in any other phase is starting (its core
/// connects, reconnects or waits for an update); without a link, or without a core to link to, it is stopped.
pub fn env_state(phase: Phase, linked: bool) -> EnvState {
    match phase {
        Phase::Connected => EnvState::Connected,
        Phase::Starting | Phase::Disconnected { .. } | Phase::Refused { .. } if linked => EnvState::Starting,
        Phase::NotDeployed | Phase::Starting | Phase::Disconnected { .. } | Phase::Refused { .. } => EnvState::Stopped,
    }
}

/// Something the app does to an environment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnvOp {
    /// Reading the persisted snapshot from the app's own state dir.
    CachedTree,
    /// Any request to the environment's core (tree, terminals, sessions, skills).
    Request,
    /// Running `wsl.exe` for the distro.
    WslExe,
    /// Touching `\\wsl$\…` / `\\wsl.localhost\…`.
    UncPath,
    /// Booting the distro and connecting its core.
    Start,
}

/// Whether `op` may run against an environment in `state`; `confirmed`: the user asked for the start. A stopped distro
/// permits the cached tree, and only then a start; a starting one waits for its core's `welcome`.
pub fn allows(state: EnvState, op: EnvOp, confirmed: bool) -> bool {
    match op {
        EnvOp::CachedTree => true,
        EnvOp::Start => state == EnvState::Stopped && confirmed,
        EnvOp::Request | EnvOp::WslExe | EnvOp::UncPath => state == EnvState::Connected,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::{
        keymap::PaletteKey,
        palette::{CANCEL, Mode, Outcome},
        rail::{Distro, NativeOs, RailInput, RailModel},
    };
    use std::collections::BTreeSet;

    #[test]
    fn title_prefix_is_the_copy_row_template() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
        let spec: toml::Table =
            toml::from_str(&std::fs::read_to_string(&path).expect("read ui-spec.toml")).expect("parse ui-spec.toml");
        let row = spec["copy"]["palette_environment_row"]
            .as_str()
            .expect("copy.palette_environment_row");
        assert_eq!(row, format!("{TITLE_PREFIX}{{name}}"));
    }

    fn rail(distros: &[(&str, EnvState)], hidden: &[&str]) -> Vec<EnvButton> {
        RailModel::build(&RailInput {
            looks: Default::default(),
            native: Some(EnvState::Connected),
            host: NativeOs::Windows,
            servers: Vec::new(),
            add: None,
            distros: distros
                .iter()
                .map(|(name, state)| Distro {
                    name: (*name).into(),
                    state: *state,
                    guid: None,
                })
                .collect(),
            hidden: hidden.iter().map(|s| (*s).into()).collect(),
            order: Vec::new(),
            selected: Some("native".into()),
            blocked: Default::default(),
            done: Default::default(),
            notes: Default::default(),
            usage: Vec::new(),
            search: None,
            update: None,
            errors: 0,
        })
        .envs
    }

    const DISTROS: [(&str, EnvState); 3] = [
        ("Ubuntu", EnvState::Connected),
        ("Arch", EnvState::Stopped),
        ("docker-desktop", EnvState::Stopped),
    ];

    #[test]
    fn names() {}

    #[test]
    fn one_row_per_visible_environment_in_rail_order() {
        let items = Chooser::new(&rail(&DISTROS, &[])).items();
        let titles: Vec<_> = items.iter().map(|i| i.title.to_string()).collect();
        assert_eq!(
            titles,
            ["Environment: Windows", "Environment: Ubuntu", "Environment: Arch"]
        );
        let ids: Vec<_> = items.iter().map(|i| i.id.as_ref()).collect();
        assert_eq!(ids, ["env.select.0", "env.select.1", "env.select.2"]);
        assert!(items.iter().all(|i| i.chord.is_none()));
        // Hidden distros have no row (AC-RAIL-22).
        let hidden = Chooser::new(&rail(&DISTROS, &["wsl:Arch"])).items();
        assert_eq!(hidden.len(), 2);
        assert!(hidden.iter().all(|i| !i.title.contains("Arch")));
        assert!(Chooser::new(&[]).items().is_empty());
        // A native Linux host is listed by its own name.
        let mut envs = rail(&DISTROS, &[]);
        envs[0].name = "Linux".into();
        assert_eq!(Chooser::new(&envs).items()[0].title, "Environment: Linux");
    }

    #[test]
    fn rows_resolve_against_the_snapshot() {
        let chooser = Chooser::new(&rail(&DISTROS, &[]));
        assert_eq!(chooser.resolve("env.select.0"), Some(Command::Select("native".into())));
        assert_eq!(
            chooser.resolve("env.select.1"),
            Some(Command::Select("wsl:Ubuntu".into()))
        );
        assert_eq!(
            chooser.resolve("env.select.2"),
            Some(Command::Select("wsl:Arch".into()))
        );
        for id in [
            "env.select.3",
            "env.select.31",
            "env.select.32",
            "env.select",
            "env.start",
            "tab.close",
            "",
        ] {
            assert_eq!(chooser.resolve(id), None, "{id:?}");
        }
        // A row id is not a start.
        assert_eq!(chooser.resolve(START), None);
    }

    #[test]
    fn ids_are_distinct_and_the_last_row_resolves() {
        let ids: BTreeSet<_> = SELECT_IDS.iter().collect();
        assert_eq!(ids.len(), MAX_ROWS);
        let many: Vec<EnvButton> = (0..MAX_ROWS + 3)
            .map(|i| {
                let mut e = rail(&[], &[]).remove(0);
                e.id = format!("wsl:D{i}");
                e
            })
            .collect();
        let chooser = Chooser::new(&many);
        assert_eq!(chooser.items().len(), MAX_ROWS);
        let last = format!("wsl:D{}", MAX_ROWS - 1);
        assert_eq!(chooser.resolve(SELECT_IDS[MAX_ROWS - 1]), Some(Command::Select(last)));
    }

    #[test]
    fn notice_per_state() {
        assert_eq!(
            notice("wsl:Arch", "Arch", EnvState::Stopped),
            Some(Notice {
                kind: "stopped",
                text: "Arch is stopped".into(),
                action: None
            })
        );
        assert_eq!(
            notice("wsl:Arch", "Arch", EnvState::Starting),
            Some(Notice {
                kind: "starting",
                text: "Starting Arch…".into(),
                action: None
            })
        );
        assert_eq!(notice("wsl:Arch", "Arch", EnvState::Connected), None);
        for state in [
            EnvState::Connected,
            EnvState::Starting,
            EnvState::Stopped,
            EnvState::Away,
        ] {
            assert_eq!(notice("native", "x", state), None);
            assert_eq!(notice("wsl:", "x", state), None);
        }
    }

    #[test]
    fn a_server_is_connected_not_started() {
        let told = |state| notice("ssh:build", "Build box", state).map(|n| (n.kind, n.text, n.action));
        assert_eq!(told(EnvState::Connected), None);
        assert_eq!(
            told(EnvState::Stopped),
            Some(("stopped", "Not connected".into(), Some("Connect".into())))
        );
        assert_eq!(
            told(EnvState::Starting),
            Some(("starting", "Connecting to Build box…".into(), None))
        );
        assert_eq!(told(EnvState::Away), told(EnvState::Stopped));
    }

    #[test]
    fn panel_content() {
        assert_eq!(content(EnvState::Connected), Content::Live);
        assert_eq!(content(EnvState::Starting), Content::Cached);
        assert_eq!(content(EnvState::Stopped), Content::Cached);
    }

    #[test]
    fn a_distro_runs_only_when_it_is_listed() {
        let listed = ["Ubuntu".to_owned(), "Arch".to_owned()];
        assert_eq!(runs(Some(&listed), "arch"), Some(true));
        assert_eq!(runs(Some(&listed), "Arch2"), Some(false));
        assert_eq!(runs(Some(&[]), "Arch"), Some(false));
        assert_eq!(runs(None, "Arch"), None);
    }

    #[test]
    fn a_stopped_distro_is_not_reconnected_after_its_bridge_ends() {
        assert!(
            !reconnects_after_loss(Some(false)),
            "a terminated distro is not booted by the reconnect"
        );
        assert!(
            reconnects_after_loss(Some(true)),
            "a lost core in a running distro reconnects"
        );
        assert!(
            reconnects_after_loss(None),
            "an unanswered query keeps the old behaviour"
        );
    }

    #[test]
    fn confirmation_starts_only_after_accept() {
        let envs = rail(&DISTROS, &[]);
        let (mut p, prompt) = start_confirmation(&envs, "wsl:Arch").expect("Arch is stopped");
        assert_eq!(
            p.mode(),
            &Mode::Confirm {
                prompt: "Start Arch?".into(),
                action: "env.start"
            }
        );
        let titles: Vec<_> = p.items().iter().map(|i| i.title.to_string()).collect();
        assert_eq!(titles, ["Start Arch", "Cancel"]);
        // Cancel, Escape and a down + Enter never produce the start.
        assert_eq!(p.handle(PaletteKey::Escape), Outcome::Close);
        p.handle(PaletteKey::Down);
        assert_eq!(p.selected().map(|i| i.id.as_ref()), Some(CANCEL));
        assert_eq!(p.handle(PaletteKey::Enter), Outcome::Close);
        // Enter on the accept row yields the start command.
        p.handle(PaletteKey::Up);
        let Outcome::Run(id) = p.handle(PaletteKey::Enter) else {
            panic!("accept row runs");
        };
        assert_eq!(prompt.resolve(&id), Some(Command::Start("wsl:Arch".into())));
        assert_eq!(prompt.resolve(CANCEL), None);
        assert_eq!(prompt.resolve("env.select.2"), None);
    }

    #[test]
    fn only_stopped_wsl_distros_open_a_confirmation() {
        let envs = rail(
            &[
                ("Ubuntu", EnvState::Connected),
                ("Arch", EnvState::Stopped),
                ("Debian", EnvState::Starting),
            ],
            &[],
        );
        assert!(start_confirmation(&envs, "wsl:Arch").is_some());
        assert!(start_confirmation(&envs, "wsl:Ubuntu").is_none());
        assert!(start_confirmation(&envs, "wsl:Debian").is_none());
        assert!(start_confirmation(&envs, "native").is_none());
        assert!(start_confirmation(&envs, "wsl:Missing").is_none());
        assert!(start_confirmation(&envs, "wsl:docker-desktop").is_none());
        let mut native_stopped = envs;
        if let Some(n) = native_stopped.iter_mut().find(|e| e.id == "native") {
            n.state = EnvState::Stopped;
        }
        assert!(start_confirmation(&native_stopped, "native").is_none());
    }

    /// The audit's model half: for a stopped distro the only operations that pass are the cached tree and a
    /// confirmed start; `wsl.exe` and UNC access never do (D37).
    #[test]
    fn stopped_distro_is_touched_only_by_cache_and_confirmed_start() {
        let ops = [
            EnvOp::CachedTree,
            EnvOp::Request,
            EnvOp::WslExe,
            EnvOp::UncPath,
            EnvOp::Start,
        ];
        for confirmed in [false, true] {
            let allowed: Vec<EnvOp> = ops
                .into_iter()
                .filter(|op| allows(EnvState::Stopped, *op, confirmed))
                .collect();
            let want: &[EnvOp] = if confirmed {
                &[EnvOp::CachedTree, EnvOp::Start]
            } else {
                &[EnvOp::CachedTree]
            };
            assert_eq!(allowed, want, "confirmed={confirmed}");
        }
        for confirmed in [false, true] {
            let starting: Vec<EnvOp> = ops
                .into_iter()
                .filter(|op| allows(EnvState::Starting, *op, confirmed))
                .collect();
            assert_eq!(starting, [EnvOp::CachedTree]);
            let connected: Vec<EnvOp> = ops
                .into_iter()
                .filter(|op| allows(EnvState::Connected, *op, confirmed))
                .collect();
            assert_eq!(
                connected,
                [EnvOp::CachedTree, EnvOp::Request, EnvOp::WslExe, EnvOp::UncPath]
            );
        }
    }

    #[test]
    fn selecting_a_stopped_distro_is_not_a_start() {
        // The chooser row of a stopped distro parses to a selection, which asks the gate for nothing but the
        // cache; the start is a different id that only the confirmation produces.
        let envs = rail(&DISTROS, &[]);
        let chooser = Chooser::new(&envs);
        let arch = chooser
            .items()
            .into_iter()
            .find(|i| i.title == "Environment: Arch")
            .expect("Arch row");
        assert_eq!(chooser.resolve(&arch.id), Some(Command::Select("wsl:Arch".into())));
        assert_eq!(content(EnvState::Stopped), Content::Cached);
        assert!(!allows(EnvState::Stopped, EnvOp::Start, false));
    }

    /// D37: a stopped distro is connected only after a confirmed start; a running one (and native) always.
    #[test]
    fn only_running_or_started_environments_connect() {
        assert!(connects(EnvState::Connected, false));
        assert!(connects(EnvState::Connected, true));
        assert!(!connects(EnvState::Stopped, false));
        assert!(connects(EnvState::Stopped, true));
        assert!(!connects(EnvState::Starting, false));
    }

    /// AC-STATE-06/07: the rail state follows the connection; nothing without a welcomed core is connected.
    #[test]
    fn env_state_follows_the_link() {
        let lost = Phase::Disconnected { since: 5 };
        let refused = Phase::Refused { live_terminals: 2 };
        for linked in [false, true] {
            assert_eq!(env_state(Phase::Connected, linked), EnvState::Connected);
            assert_eq!(env_state(Phase::NotDeployed, linked), EnvState::Stopped);
        }
        for phase in [Phase::Starting, lost, refused] {
            assert_eq!(env_state(phase, true), EnvState::Starting, "{phase:?}");
            assert_eq!(env_state(phase, false), EnvState::Stopped, "{phase:?}");
        }
    }

    /// AC-RAIL-22, D37: a distro shown again connects on a positive running answer only.
    #[test]
    fn a_distro_shown_again_is_running_only_on_a_positive_answer() {
        assert_eq!(shown_state(Some(true)), EnvState::Connected);
        assert_eq!(shown_state(Some(false)), EnvState::Stopped);
        assert_eq!(shown_state(None), EnvState::Stopped, "a failed query never boots");
    }
}
