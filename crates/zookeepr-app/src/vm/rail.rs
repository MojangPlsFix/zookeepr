//! Environment rail view model (M1.U16, D26, R10, R11).
//!
//! Turns what the app knows (the native environment, the WSL distros discovery found, the persisted user order,
//! hidden ids, per-environment blocked counts, usage readings) into the buttons the rail draws, and decides how
//! the keyboard moves through them. No `gpui` import: `ui/rail.rs` only paints this and forwards input.
//!
//! Rules (docs/ui/ACCEPTANCE.md AC-RAIL-*):
//! - Environments are the native one plus every visible distro. `docker-desktop*` is never listed and ids in
//!   `[environments] hidden` have no button (AC-RAIL-22, D37). Order is the user's persisted order; anything
//!   not in it follows, native first, then distros in discovery order (AC-RAIL-03).
//! - Icon ink: selected `fg_strong`, others `muted`, stopped or starting `faint` even when selected (R11,
//!   AC-RAIL-04/05, AC-STATE-06). Nothing animates (D27, AC-STATE-07).
//! - The badge is the blocked count; absent at 0 and `9+` above nine (AC-RAIL-06/07). Without blocked agents, done
//!   agents whose result is not seen yet show a dot in the badge's place and are named in the tooltip (AC-RAIL-07,
//!   DECISIONS 2026-12-18). Only a connected environment shows either.
//! - A usage button shows the most-constrained percentage: `muted` below 80 %, `blocked` from 80 %, `error`
//!   from 90 % (D51, AC-RAIL-08). An errored provider shows its icon alone (AC-RAIL-11).
//! - Keyboard: every button is a tab stop in visual order; ↑/↓ move between buttons without wrapping, Home and
//!   End jump to the first and last, Enter and Space activate, `[`/`]` select the previous or next environment,
//!   Escape leaves the rail.

mod mark;

use std::collections::{BTreeMap, BTreeSet};

use zookeepr_proto::model::EnvId;
use zookeepr_proto::usage::Provider;

use crate::icons::Icon;
use crate::vm::env_look::Drawn;

use super::errors::count_tooltip;
use super::palette::SEARCH_PLACEHOLDER;
use super::usage::{fits, provider_id, shown_percent};
use super::wsl_id;
use mark::marks;

pub use mark::Mark;

// Metrics (`ui-spec [metrics.rail]`, logical px at scale 1). The unit tests compare them with the spec file.

/// The rail column, excluding its 1 px right hairline.
pub const WIDTH: f32 = 44.0;
pub const PADDING_TOP: f32 = 4.0;
pub const PADDING_BOTTOM: f32 = 8.0;
/// Between consecutive buttons of one group.
pub const GAP: f32 = 4.0;
/// Environment, search and settings buttons are this square.
pub const BUTTON: f32 = 32.0;
pub const BUTTON_RADIUS: f32 = 2.0;
pub const ENV_ICON: f32 = 16.0;
/// A server's frame, as high as the other icons, and the size of its letters (AC-RAIL-25).
pub const SERVER_ICON_WIDTH: f32 = 20.0;
pub const SERVER_LETTERS: f32 = 10.0;
pub const USAGE_BUTTON_WIDTH: f32 = 32.0;
pub const USAGE_BUTTON_HEIGHT: f32 = 40.0;
pub const USAGE_ICON: f32 = 14.0;
/// Provider icon to percentage.
pub const USAGE_GAP: f32 = 4.0;
/// The `.gap` spacer of layout-c3 between the usage group and the settings button.
pub const GROUP_GAP: f32 = 4.0;
pub const BADGE_RIGHT: f32 = 2.0;
pub const BADGE_BOTTOM: f32 = 1.0;
/// The done dot's diameter; it sits where the badge does (`BADGE_RIGHT`, `BADGE_BOTTOM`).
pub const DONE_DOT: f32 = 6.0;

/// Distance between two neighbouring groups: usage and settings at the bottom, the search and the environments at the
/// top. layout-c3 puts its 4 px `.gap` spacer inside a flex column that already has a 4 px gap, so they are 12 px apart.
pub const GROUP_SPACING: f32 = GAP + GROUP_GAP + GAP;
/// `metrics.rail.divider_bottom`: the line between what the usage group tells and the buttons, above the first of these
/// in the space of [`GROUP_SPACING`]; the usage numbers end nearer to their button's edge than the icons.
pub const DIVIDER_BOTTOM: f32 = 4.0;

/// `[limits] usage_warn_pct` / `usage_crit_pct` (D51).
pub const USAGE_WARN_PCT: u8 = 80;
pub const USAGE_CRIT_PCT: u8 = 90;

/// Largest badge count drawn as a digit; more reads `9+`. Two digits would run into the icon.
const BADGE_MAX: u32 = 9;

/// The native Windows environment's id.
pub const NATIVE_ID: &str = "native";

/// The id of a WSL distro's environment (`wsl:<name>`).
pub fn wsl_env_id(distro: &str) -> String {
    format!("{}{distro}", wsl_id::PREFIX)
}

/// Where an environment is in its life. Connected environments are usable; stopped distros never boot
/// implicitly (D37); starting ones are waiting for the core's `welcome` (M1.W3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnvState {
    Connected,
    Starting,
    Stopped,
    /// A server that does not answer. The app tries again by itself, and nothing waits for it.
    Away,
}

/// A registered distro as the app keeps it: its name, whether it is usable, and its registration GUID (which names
/// its `envs/` snapshot, M2.D2). The glue maps `wsl::Distro` (`Running` → `Connected`, `Stopped` → `Stopped`) and
/// core connection progress (→ `Starting`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Distro {
    pub name: String,
    pub state: EnvState,
    /// `{…}` from the registry; `None` when discovery had no registry.
    pub guid: Option<String>,
}

/// A server as the rail lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerEntry {
    /// `ssh:<key>`.
    pub id: String,
    pub name: String,
    pub state: EnvState,
}

/// Which icon an environment draws (AC-RAIL-17).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnvIcon {
    Windows,
    Ubuntu,
    Arch,
    /// Any other distro.
    Linux,
    /// A server: a frame with its letters (AC-RAIL-25).
    Server(Mark),
}

impl EnvIcon {
    /// The icon for a distro by name: `Ubuntu`, `Ubuntu-22.04` and the like are Ubuntu, `Arch` and `archlinux`
    /// are Arch, everything else is the generic penguin.
    pub fn of_distro(name: &str) -> EnvIcon {
        let name = name.to_ascii_lowercase();
        if name.starts_with("ubuntu") {
            EnvIcon::Ubuntu
        } else if name == "arch" || name.starts_with("arch-") || name.starts_with("archlinux") {
            EnvIcon::Arch
        } else {
            EnvIcon::Linux
        }
    }

    /// The letters of a server called `name`, by itself.
    pub fn of_server(name: &str) -> EnvIcon {
        marks([name]).pop().map_or(EnvIcon::Linux, EnvIcon::Server)
    }

    /// `ui-spec [icons] env_*`; a server has none.
    pub const fn icon(self) -> Option<Icon> {
        match self {
            EnvIcon::Windows => Some(Icon::EnvWindows),
            EnvIcon::Ubuntu => Some(Icon::EnvUbuntu),
            EnvIcon::Arch => Some(Icon::EnvArch),
            EnvIcon::Linux => Some(Icon::EnvLinux),
            EnvIcon::Server(_) => None,
        }
    }
}

/// The OS the native environment runs on: it names the native button and picks its icon (AC-RAIL-17).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeOs {
    Windows,
    Linux,
}

impl NativeOs {
    /// The host this build runs on.
    pub const CURRENT: NativeOs = if cfg!(windows) {
        NativeOs::Windows
    } else {
        NativeOs::Linux
    };

    /// The native environment's name: `Windows` or `Linux`.
    pub const fn name(self) -> &'static str {
        match self {
            NativeOs::Windows => "Windows",
            NativeOs::Linux => "Linux",
        }
    }

    /// `icons.env_windows` on Windows, the generic `icons.env_linux` penguin on a Linux host.
    pub const fn icon(self) -> EnvIcon {
        match self {
            NativeOs::Windows => EnvIcon::Windows,
            NativeOs::Linux => EnvIcon::Linux,
        }
    }
}

impl Default for NativeOs {
    fn default() -> NativeOs {
        NativeOs::CURRENT
    }
}

/// In front of a server's name in its label.
pub const SERVER_LABEL: &str = "SSH · ";
/// In front of a distro's.
pub const WSL_LABEL: &str = "WSL · ";

/// An environment's display label (rail tooltip, panel head; AC-RAIL-13, AC-PANEL-02): `WSL · <distro>` for a
/// `wsl:<distro>` id, `SSH · <name>` for a server, else `name` (the native host's name).
pub fn env_label(id: &str, name: &str) -> String {
    match id.parse() {
        Ok(EnvId::Wsl(_)) => format!("{WSL_LABEL}{name}"),
        Ok(EnvId::Ssh(_)) => format!("{SERVER_LABEL}{name}"),
        Ok(EnvId::Native) | Err(_) => name.to_string(),
    }
}

/// A colour token an icon or number is painted in; `ui/rail.rs` maps it to the theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    FgStrong,
    Fg,
    Muted,
    Faint,
    /// `status.blocked.color`.
    Blocked,
    /// `status.error.color`.
    Error,
}

/// Hover text: a title line and an optional muted second line (degraded persistence, inbox ConPTY).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tooltip {
    pub title: String,
    pub note: Option<String>,
}

impl Tooltip {
    fn plain(title: &str) -> Tooltip {
        Tooltip {
            title: title.to_string(),
            note: None,
        }
    }

    /// Byte range of the chord at the end of the title, set off by two spaces (R15: `Search everything  Ctrl+Shift+O`);
    /// the chord is drawn muted inside the same text run.
    pub fn chord(&self) -> Option<std::ops::Range<usize>> {
        let at = self.title.find("  ")?;
        Some(at + 2..self.title.len())
    }
}

/// `ui-spec [copy] tooltip_settings` (AC-RAIL-13).
pub const SETTINGS_TOOLTIP: &str = "Settings";
/// `ui-spec [copy] tooltip_add_server` (AC-RAIL-26).
pub const ADD_TOOLTIP: &str = "Add server";
/// `ui-spec [copy] tooltip_env_menu`: the panel head's `⋯` (AC-PANEL-58).
pub const TOOLTIP_ENV_MENU: &str = "Environment menu";
/// `ui-spec [copy] tooltip_env_done_one` (AC-RAIL-07).
pub const DONE_ONE_TOOLTIP: &str = "1 agent done";
/// `ui-spec [copy] tooltip_env_done`, `{n}` the count above one (AC-RAIL-07).
pub const DONE_TOOLTIP: &str = "{n} agents done";

/// The environment tooltip's line for `count` done agents not seen yet; `None` for 0.
pub fn done_text(count: u32) -> Option<String> {
    match count {
        0 => None,
        1 => Some(DONE_ONE_TOOLTIP.to_string()),
        _ => Some(DONE_TOOLTIP.replace("{n}", &count.to_string())),
    }
}

/// One environment button.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvButton {
    /// `native`, `wsl:<name>` or `ssh:<key>`.
    pub id: String,
    /// `Windows`, `Linux`, or the distro's or server's name.
    pub name: String,
    pub icon: EnvIcon,
    pub state: EnvState,
    pub selected: bool,
    /// Blocked agents in this environment (AC-RAIL-07); 0 unless connected.
    pub blocked: u32,
    /// Done agents whose result is not seen yet (AC-RAIL-07); 0 unless connected.
    pub done: u32,
    pub tooltip: Tooltip,
    /// The icon and colour the user gave it.
    pub look: Drawn,
}

impl EnvButton {
    /// Whether the icon is drawn weaker: the environment is not connected. Never the selected one, where the user works, and
    /// whose banner and panel say how it is (AC-STATE-36).
    pub fn dimmed(&self) -> bool {
        self.state != EnvState::Connected && !self.selected
    }

    /// Icon ink (AC-RAIL-04/05, AC-STATE-06).
    pub fn tone(&self) -> Tone {
        match (self.state, self.selected) {
            (_, true) => Tone::FgStrong,
            (EnvState::Connected, false) => Tone::Muted,
            (EnvState::Stopped | EnvState::Starting | EnvState::Away, false) => Tone::Faint,
        }
    }

    /// The `0xRRGGBB` ink of the user's colour; a dimmed environment has none.
    pub fn tint(&self) -> Option<u32> {
        self.look.tint.filter(|_| !self.dimmed())
    }

    /// The badge text, absent at 0 blocked agents.
    pub fn badge(&self) -> Option<String> {
        badge_text(self.blocked)
    }

    /// The done dot: done agents not seen yet and no blocked one (the badge takes precedence).
    pub fn done_dot(&self) -> bool {
        self.blocked == 0 && self.done > 0
    }
}

/// `1`..`9`, then `9+`; `None` for 0.
pub fn badge_text(count: u32) -> Option<String> {
    match count {
        0 => None,
        1..=BADGE_MAX => Some(count.to_string()),
        _ => Some(format!("{BADGE_MAX}+")),
    }
}

/// What the usage store knows about one provider in the selected environment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsageReading {
    /// The most-constrained window, in percent.
    Percent(u8),
    /// The provider is in error: icon only (AC-RAIL-11).
    Error,
}

/// One provider's usage as given to the rail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsageInput {
    pub provider: Provider,
    pub reading: UsageReading,
    /// `5h 42% · wk 18%`: shown instead of the percentage where it fits (D51); `None` in error.
    pub short: Option<String>,
    /// `Claude: 5-hour 42% · weekly 18%`, or the error reason (AC-RAIL-11/18); built by `vm::usage`.
    pub tooltip: Tooltip,
    /// `[usage] show_remaining`: the value shows what is left; its tone stays that of the used share.
    pub remaining: bool,
    /// The usage popover is open on this button (AC-RAIL-12).
    pub open: bool,
}

/// One usage button.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsageButton {
    pub provider: Provider,
    /// `42%`; `None` while the provider is in error.
    pub value: Option<String>,
    /// Colour of the value (AC-RAIL-08).
    pub value_tone: Tone,
    /// Icon ink: `fg_strong` while the popover is open, else `muted`.
    pub icon_tone: Tone,
    /// Filled like a selected environment while the popover is open (R11, AC-RAIL-12).
    pub open: bool,
    pub tooltip: Tooltip,
}

/// `muted` below 80 %, `blocked` from 80 %, `error` from 90 % (D51).
pub fn usage_tone(percent: u8) -> Tone {
    if percent >= USAGE_CRIT_PCT {
        Tone::Error
    } else if percent >= USAGE_WARN_PCT {
        Tone::Blocked
    } else {
        Tone::Muted
    }
}

impl UsageButton {
    fn new(input: &UsageInput) -> UsageButton {
        let (value, value_tone) = match input.reading {
            UsageReading::Percent(p) => {
                let text = match &input.short {
                    Some(short) if fits(short, USAGE_BUTTON_WIDTH) => short.clone(),
                    _ => format!("{}%", shown_percent(p, input.remaining)),
                };
                (Some(text), usage_tone(p))
            }
            UsageReading::Error => (None, Tone::Muted),
        };
        UsageButton {
            provider: input.provider,
            value,
            value_tone,
            icon_tone: if input.open { Tone::FgStrong } else { Tone::Muted },
            open: input.open,
            tooltip: input.tooltip.clone(),
        }
    }
}

/// Everything the rail is built from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RailInput {
    /// State of the native environment.
    pub native: Option<EnvState>,
    /// The OS the native environment runs on.
    pub host: NativeOs,
    /// Registered distros as discovery reported them, hidden ones included.
    pub distros: Vec<Distro>,
    /// The servers of `config.toml`, hidden ones included.
    pub servers: Vec<ServerEntry>,
    /// Whether a server can be added: `+` below the environments (AC-RAIL-26).
    pub add_server: bool,
    /// `[environments] hidden`: environment ids (`wsl:Arch`).
    pub hidden: Vec<String>,
    /// The user's persisted environment order (`ui.json`).
    pub order: Vec<String>,
    pub selected: Option<String>,
    /// Blocked agents per environment id (`status.blocked` display state, unseen errors included).
    pub blocked: BTreeMap<String, u32>,
    /// Done agents whose result is not seen yet, per environment id.
    pub done: BTreeMap<String, u32>,
    /// What the user made of an environment, by its id.
    pub looks: BTreeMap<String, Drawn>,
    /// Extra tooltip line per environment id.
    pub notes: BTreeMap<String, String>,
    /// Readings for the selected environment only (D49); any order.
    pub usage: Vec<UsageInput>,
    /// The search button's tooltip (`copy.tooltip_search`) while the rail has one: the panel, whose search row stands
    /// for it, is hidden (AC-RAIL-20).
    pub search: Option<String>,
    /// A newer zookeepr, or the news of the running one (AC-RAIL-24).
    pub update: Option<UpdateButton>,
    /// Errors the user has not seen (AC-ERR-05).
    pub errors: usize,
}

/// The update button, above the count of new errors and the settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateButton {
    /// The card's title.
    pub tooltip: String,
    /// The card is open: filled like a selected environment.
    pub open: bool,
}

/// One focusable button of the rail.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Stop {
    Search,
    Env(String),
    /// `+` below the environments.
    Add,
    Usage(Provider),
    Update,
    /// The count of new errors, above the gear.
    Errors,
    Config,
}

impl Stop {
    /// The element id (`rail.env:wsl:Ubuntu`, `rail.search`, `rail.usage:claude`, `rail.config`).
    pub fn element_id(&self) -> String {
        match self {
            Stop::Env(id) => format!("rail.env:{id}"),
            Stop::Search => "rail.search".to_string(),
            Stop::Add => "rail.add".to_string(),
            Stop::Usage(provider) => format!("rail.usage:{}", provider_id(*provider)),
            Stop::Update => "rail.update".to_string(),
            Stop::Errors => "rail.errors".to_string(),
            Stop::Config => "rail.config".to_string(),
        }
    }

    /// What clicking or activating this button asks the app to do.
    pub fn action(&self) -> RailAction {
        match self {
            Stop::Env(id) => RailAction::SelectEnv(id.clone()),
            Stop::Search => RailAction::OpenSearch,
            Stop::Add => RailAction::AddServer,
            Stop::Usage(provider) => RailAction::OpenUsage(*provider),
            Stop::Update => RailAction::OpenUpdate,
            Stop::Errors => RailAction::OpenErrors,
            Stop::Config => RailAction::OpenSettings,
        }
    }
}

/// What the rail asks the rest of the app to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RailAction {
    SelectEnv(String),
    /// The menu of an environment (AC-RAIL-28).
    Menu(String),
    /// The dialog that adds a server (AC-RAIL-26).
    AddServer,
    /// Environment `id` goes to place `to` among those the rail shows (AC-RAIL-27).
    Move {
        id: String,
        to: usize,
    },
    /// The search (AC-RAIL-20).
    OpenSearch,
    OpenUsage(Provider),
    /// The update card (AC-STATE-27).
    OpenUpdate,
    /// The list of kept errors.
    OpenErrors,
    /// The settings page, or away from it (AC-RAIL-15).
    OpenSettings,
    /// Escape: focus goes back to the terminal.
    Leave,
}

/// The keys the rail understands, after modifiers were ruled out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavKey {
    Up,
    Down,
    Home,
    End,
    Activate,
    Leave,
    EnvPrev,
    EnvNext,
}

impl NavKey {
    /// The key named by a GPUI keystroke (`up`, `enter`, `space`, `[`); `None` for anything else. Chords with
    /// modifiers belong to the global keymap, so the caller passes `plain = false` for them.
    pub fn parse(key: &str, plain: bool) -> Option<NavKey> {
        if !plain {
            return None;
        }
        match key {
            "up" => Some(NavKey::Up),
            "down" => Some(NavKey::Down),
            "home" => Some(NavKey::Home),
            "end" => Some(NavKey::End),
            "enter" | "space" => Some(NavKey::Activate),
            "escape" => Some(NavKey::Leave),
            "[" => Some(NavKey::EnvPrev),
            "]" => Some(NavKey::EnvNext),
            _ => None,
        }
    }
}

/// The outcome of a key in the rail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Nav {
    /// Move keyboard focus to this button.
    Focus(Stop),
    Act(RailAction),
    /// The key does nothing here.
    Stay,
}

/// The rail as drawn, top to bottom: the search while it has one, environments, usage, the update while there is one,
/// the count of new errors while there are any, settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RailModel {
    /// The settings page is open: its button is filled. The root sets it.
    pub settings_open: bool,
    /// The search button's tooltip; `None`: no button.
    pub search: Option<String>,
    pub envs: Vec<EnvButton>,
    /// `+` below them.
    pub add_server: bool,
    pub usage: Vec<UsageButton>,
    pub update: Option<UpdateButton>,
    /// The number on the error button; 0: no button.
    pub errors: usize,
}

impl RailModel {
    pub fn build(input: &RailInput) -> RailModel {
        let usage = Provider::ALL
            .iter()
            .filter_map(|provider| input.usage.iter().find(|u| u.provider == *provider))
            .map(UsageButton::new)
            .collect();
        RailModel {
            settings_open: false,
            search: input.search.clone(),
            envs: env_buttons(input),
            add_server: input.add_server,
            usage,
            update: input.update.clone(),
            errors: input.errors,
        }
    }

    /// The hover text of a button.
    pub fn tooltip(&self, stop: &Stop) -> Tooltip {
        match stop {
            Stop::Env(id) => self
                .envs
                .iter()
                .find(|env| env.id == *id)
                .map_or_else(|| Tooltip::plain(id), |env| env.tooltip.clone()),
            Stop::Add => Tooltip::plain(ADD_TOOLTIP),
            Stop::Search => Tooltip::plain(self.search.as_deref().unwrap_or(SEARCH_PLACEHOLDER)),
            Stop::Usage(provider) => self
                .usage
                .iter()
                .find(|u| u.provider == *provider)
                .map_or_else(|| Tooltip::plain(provider_id(*provider)), |u| u.tooltip.clone()),
            Stop::Update => Tooltip::plain(self.update.as_ref().map_or("", |u| &u.tooltip)),
            Stop::Errors => Tooltip::plain(&count_tooltip(self.errors)),
            Stop::Config => Tooltip::plain(SETTINGS_TOOLTIP),
        }
    }

    /// Distance from the window's bottom edge to the bottom of `provider`'s usage button, whose buttons are
    /// `button_height` tall (taller at UI zoom): the usage popover's bottom aligns with it (AC-USAGE-01). Below
    /// it come the later usage buttons, the group spacing, the update button while there is one, what is below that
    /// ([`RailModel::update_bottom_inset`]).
    pub fn usage_bottom_inset(&self, provider: Provider, button_height: f32) -> Option<f32> {
        let at = self.usage.iter().position(|u| u.provider == provider)?;
        let below = (self.usage.len() - 1 - at) as f32;
        let update = if self.update.is_some() { BUTTON + GAP } else { 0.0 };
        let base = self.update_bottom_inset(button_height) - GAP + update;
        Some(base + GROUP_SPACING + below * (button_height + GAP))
    }

    /// The same for the update button, where its card's bottom goes: below it come the error button (as tall as a usage
    /// button) while there is one, the settings button and the bottom padding.
    pub fn update_bottom_inset(&self, button_height: f32) -> f32 {
        let errors = if self.errors > 0 { button_height + GAP } else { 0.0 };
        PADDING_BOTTOM + BUTTON + GAP + errors
    }

    /// Every button in visual (and Tab) order.
    pub fn stops(&self) -> Vec<Stop> {
        self.search
            .iter()
            .map(|_| Stop::Search)
            .chain(self.envs.iter().map(|env| Stop::Env(env.id.clone())))
            .chain(self.add_server.then_some(Stop::Add))
            .chain(self.usage.iter().map(|u| Stop::Usage(u.provider)))
            .chain(self.update.iter().map(|_| Stop::Update))
            .chain((self.errors > 0).then_some(Stop::Errors))
            .chain([Stop::Config])
            .collect()
    }

    pub fn selected(&self) -> Option<&EnvButton> {
        self.envs.iter().find(|env| env.selected)
    }

    /// What a key does when `from` has keyboard focus. `Stay` for a key the rail ignores or a `from` the rail
    /// does not have.
    pub fn navigate(&self, from: &Stop, key: NavKey) -> Nav {
        let stops = self.stops();
        let Some(at) = stops.iter().position(|s| s == from) else {
            return Nav::Stay;
        };
        let focus = |index: usize| stops.get(index).cloned().map_or(Nav::Stay, Nav::Focus);
        match key {
            NavKey::Up => at.checked_sub(1).map_or(Nav::Stay, focus),
            NavKey::Down => focus(at + 1),
            NavKey::Home => focus(0),
            NavKey::End => focus(stops.len() - 1),
            NavKey::Activate => Nav::Act(from.action()),
            NavKey::Leave => Nav::Act(RailAction::Leave),
            NavKey::EnvPrev => self.neighbour(false),
            NavKey::EnvNext => self.neighbour(true),
        }
    }

    /// What `Alt+Up` and `Alt+Down` (`down`) on the button `from` do: its environment changes places with its neighbour.
    pub fn shift(&self, from: &Stop, down: bool) -> Nav {
        let at = self
            .envs
            .iter()
            .position(|env| matches!(from, Stop::Env(id) if *id == env.id));
        let to = at.and_then(|at| if down { Some(at + 1) } else { at.checked_sub(1) });
        match (from, to) {
            (Stop::Env(id), Some(to)) if to < self.envs.len() => Nav::Act(RailAction::Move { id: id.clone(), to }),
            _ => Nav::Stay,
        }
    }

    /// Selects the environment before or after the selected one; no wrap, and nothing without a selection.
    fn neighbour(&self, next: bool) -> Nav {
        let Some(at) = self.envs.iter().position(|env| env.selected) else {
            return Nav::Stay;
        };
        let target = if next { at.checked_add(1) } else { at.checked_sub(1) };
        target
            .and_then(|i| self.envs.get(i))
            .map_or(Nav::Stay, |env| Nav::Act(RailAction::SelectEnv(env.id.clone())))
    }
}

/// The user's order of environments (`ui.json`) after `id` moved to place `to` among the `shown` ones. The others keep
/// their places, those the rail does not show now too.
pub fn reordered(order: &[String], shown: &[String], id: &str, to: usize) -> Vec<String> {
    let missing = shown.iter().filter(|id| !order.contains(id));
    let mut order: Vec<String> = order
        .iter()
        .chain(missing)
        .filter(|other| *other != id)
        .cloned()
        .collect();
    let others: Vec<&String> = shown.iter().filter(|other| *other != id).collect();
    let place = |other: &String| order.iter().position(|o| o == other);
    // Behind the one that is above it then, else in front of the first.
    let at = match to.min(others.len()).checked_sub(1) {
        Some(above) => place(others[above]).map(|at| at + 1),
        None => others.first().and_then(|first| place(first)),
    };
    order.insert(at.unwrap_or(0), id.to_owned());
    order
}

/// Visible environments in order: ids from `order` that exist, then native, then the remaining distros in
/// discovery order, then the servers by their keys. Each id appears once.
fn env_buttons(input: &RailInput) -> Vec<EnvButton> {
    let named = |id: &str, own: &str| {
        let given = input.looks.get(id).and_then(|look| look.name.clone());
        given.unwrap_or_else(|| own.to_owned())
    };
    let mut seen = BTreeSet::new();
    let mut candidates: Vec<(String, EnvIcon, EnvState, String)> = Vec::new();
    if let Some(state) = input.native {
        candidates.push((
            NATIVE_ID.to_string(),
            input.host.icon(),
            state,
            named(NATIVE_ID, input.host.name()),
        ));
    }
    for distro in &input.distros {
        if distro.name.is_empty()
            || wsl_id::is_hidden(&distro.name, &input.hidden)
            || !seen.insert(distro.name.to_ascii_lowercase())
        {
            continue;
        }
        let id = wsl_env_id(&distro.name);
        let name = named(&id, &distro.name);
        candidates.push((id, EnvIcon::of_distro(&distro.name), distro.state, name));
    }
    let letters = marks(input.servers.iter().map(|server| server.name.as_str()));
    for (server, mark) in input.servers.iter().zip(letters) {
        if !input.hidden.contains(&server.id) {
            let icon = EnvIcon::Server(mark);
            candidates.push((server.id.clone(), icon, server.state, server.name.clone()));
        }
    }
    let rank = |id: &str| input.order.iter().position(|o| o == id).unwrap_or(usize::MAX);
    // Stable: ids missing from the user's order keep native-then-discovery order after the ordered ones.
    candidates.sort_by_key(|(id, ..)| rank(id));
    candidates
        .into_iter()
        .map(|(id, icon, state, name)| {
            // A server runs by itself: only the connection to it comes and goes.
            let server = matches!(icon, EnvIcon::Server(_));
            let suffix = match state {
                EnvState::Connected => "",
                EnvState::Starting if server => " (connecting)",
                EnvState::Stopped if server => " (not connected)",
                EnvState::Away => " (does not answer)",
                EnvState::Starting => " (starting)",
                EnvState::Stopped => " (stopped)",
            };
            // A stopped or starting environment's cached agents are of unknown state (DECISIONS 2026-12-16).
            let count = |counts: &BTreeMap<String, u32>| match state {
                EnvState::Connected => counts.get(&id).copied().unwrap_or(0),
                EnvState::Starting | EnvState::Stopped | EnvState::Away => 0,
            };
            let done = count(&input.done);
            let note = [done_text(done), input.notes.get(&id).cloned()]
                .into_iter()
                .flatten()
                .reduce(|done, note| format!("{done}\n{note}"));
            EnvButton {
                selected: input.selected.as_deref() == Some(id.as_str()),
                blocked: count(&input.blocked),
                done,
                tooltip: Tooltip {
                    title: format!("{}{suffix}", env_label(&id, &name)),
                    note,
                },
                look: input.looks.get(&id).cloned().unwrap_or_default(),
                id,
                name,
                icon,
                state,
            }
        })
        .collect()
}

#[cfg(test)]
#[path = "rail_tests.rs"]
mod tests;
