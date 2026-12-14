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
//! - The badge is the blocked count; absent at 0 and `9+` above nine (AC-RAIL-06/07).
//! - A usage button shows the most-constrained percentage: `muted` below 80 %, `blocked` from 80 %, `error`
//!   from 90 % (D51, AC-RAIL-08). An errored provider shows its icon alone (AC-RAIL-11).
//! - Keyboard: every button is a tab stop in visual order; ↑/↓ move between buttons without wrapping, Home and
//!   End jump to the first and last, Enter and Space activate, `[`/`]` select the previous or next environment,
//!   Escape leaves the rail.

use std::collections::{BTreeMap, BTreeSet};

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
pub const USAGE_BUTTON_WIDTH: f32 = 32.0;
pub const USAGE_BUTTON_HEIGHT: f32 = 40.0;
pub const USAGE_ICON: f32 = 14.0;
/// Provider icon to percentage.
pub const USAGE_GAP: f32 = 4.0;
/// The `.gap` spacer of layout-c3 between the search button, the usage group and the settings button.
pub const GROUP_GAP: f32 = 4.0;
pub const BADGE_RIGHT: f32 = 2.0;
pub const BADGE_BOTTOM: f32 = 1.0;

/// Distance between two neighbouring groups at the bottom of the rail. layout-c3 puts its 4 px `.gap` spacer
/// inside a flex column that already has a 4 px gap, so search, usage and settings are 12 px apart
/// (c3-main.png: search ends at y = 607, the Claude button starts at 619).
pub const GROUP_SPACING: f32 = GAP + GROUP_GAP + GAP;

/// `[limits] usage_warn_pct` / `usage_crit_pct` (D51).
pub const USAGE_WARN_PCT: u8 = 80;
pub const USAGE_CRIT_PCT: u8 = 90;

/// Largest badge count drawn as a digit; more reads `9+`. Two digits would run into the icon.
const BADGE_MAX: u32 = 9;

/// The native Windows environment's id.
pub const NATIVE_ID: &str = "native";
const WSL_PREFIX: &str = "wsl:";
const DOCKER_DESKTOP: &str = "docker-desktop";

/// The id of a WSL distro's environment (`wsl:<name>`).
pub fn wsl_env_id(distro: &str) -> String {
    format!("{WSL_PREFIX}{distro}")
}

/// Where an environment is in its life. Connected environments are usable; stopped distros never boot
/// implicitly (D37); starting ones are waiting for the core's `welcome` (M1.W3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnvState {
    Connected,
    Starting,
    Stopped,
}

/// A registered distro as the rail needs it: its name and whether it is usable. The glue maps
/// `wsl::Distro` (`Running` → `Connected`, `Stopped` → `Stopped`) and core connection progress (→ `Starting`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Distro {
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

    /// `ui-spec [icons] env_*` (Symbols Nerd Font Mono).
    pub const fn glyph(self) -> char {
        match self {
            EnvIcon::Windows => '\u{e70f}',
            EnvIcon::Ubuntu => '\u{f31b}',
            EnvIcon::Arch => '\u{f303}',
            EnvIcon::Linux => '\u{f17c}',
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

/// An environment's display label (rail tooltip, panel head; AC-RAIL-13, AC-PANEL-02): `WSL · <distro>` for a
/// `wsl:<distro>` id, else `name` (the native host's name).
pub fn env_label(id: &str, name: &str) -> String {
    if id.starts_with(WSL_PREFIX) {
        format!("WSL · {name}")
    } else {
        name.to_string()
    }
}

/// A colour token an icon or number is painted in; `ui/rail.rs` maps it to the theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    FgStrong,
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

    /// Byte range of the chord at the end of the title, set off by two spaces (R15: `Go to session  Ctrl+Shift+O`);
    /// the chord is drawn muted inside the same text run.
    pub fn chord(&self) -> Option<std::ops::Range<usize>> {
        let at = self.title.find("  ")?;
        Some(at + 2..self.title.len())
    }
}

/// `ui-spec [copy] tooltip_go_to_session` (AC-RAIL-20).
pub const SEARCH_TOOLTIP: &str = "Go to session  Ctrl+Shift+O";
/// `ui-spec [copy] tooltip_settings` (AC-RAIL-13).
pub const SETTINGS_TOOLTIP: &str = "Settings";

/// One environment button.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvButton {
    /// `native` or `wsl:<name>`.
    pub id: String,
    /// `Windows`, `Linux`, or the distro name.
    pub name: String,
    pub icon: EnvIcon,
    pub state: EnvState,
    pub selected: bool,
    /// Blocked agents in this environment (AC-RAIL-07).
    pub blocked: u32,
    pub tooltip: Tooltip,
}

impl EnvButton {
    /// Icon ink (AC-RAIL-04/05, AC-STATE-06).
    pub fn tone(&self) -> Tone {
        match (self.state, self.selected) {
            (EnvState::Stopped | EnvState::Starting, _) => Tone::Faint,
            (EnvState::Connected, true) => Tone::FgStrong,
            (EnvState::Connected, false) => Tone::Muted,
        }
    }

    /// The badge text, absent at 0 blocked agents.
    pub fn badge(&self) -> Option<String> {
        badge_text(self.blocked)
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

/// The usage providers, in rail order (AC-RAIL-08).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Provider {
    Claude,
    Codex,
    Copilot,
}

impl Provider {
    pub const ALL: [Provider; 3] = [Provider::Claude, Provider::Codex, Provider::Copilot];

    /// The key in element ids (`rail.usage:claude`).
    pub const fn id(self) -> &'static str {
        match self {
            Provider::Claude => "claude",
            Provider::Codex => "codex",
            Provider::Copilot => "copilot",
        }
    }

    /// `ui-spec [icons] claude|codex|copilot`.
    pub const fn glyph(self) -> char {
        match self {
            Provider::Claude => '\u{ec82}',
            Provider::Codex => '\u{ec81}',
            Provider::Copilot => '\u{ec1e}',
        }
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
    /// `Claude: 5-hour 42% · weekly 18%`, or the error reason (AC-RAIL-11/18); built by the usage view model.
    pub tooltip: String,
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
    pub tooltip: String,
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
            UsageReading::Percent(p) => (Some(format!("{p}%")), usage_tone(p)),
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
    /// `[environments] hidden`: environment ids (`wsl:Arch`).
    pub hidden: Vec<String>,
    /// The user's persisted environment order (`ui.json`).
    pub order: Vec<String>,
    pub selected: Option<String>,
    /// Blocked agents per environment id (`status.blocked` display state, unseen errors included).
    pub blocked: BTreeMap<String, u32>,
    /// Extra tooltip line per environment id.
    pub notes: BTreeMap<String, String>,
    /// Readings for the selected environment only (D49); any order.
    pub usage: Vec<UsageInput>,
}

/// One focusable button of the rail.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Stop {
    Env(String),
    Search,
    Usage(Provider),
    Config,
}

impl Stop {
    /// The element id (`rail.env:wsl:Ubuntu`, `rail.search`, `rail.usage:claude`, `rail.config`).
    pub fn element_id(&self) -> String {
        match self {
            Stop::Env(id) => format!("rail.env:{id}"),
            Stop::Search => "rail.search".to_string(),
            Stop::Usage(provider) => format!("rail.usage:{}", provider.id()),
            Stop::Config => "rail.config".to_string(),
        }
    }

    /// What clicking or activating this button asks the app to do.
    pub fn action(&self) -> RailAction {
        match self {
            Stop::Env(id) => RailAction::SelectEnv(id.clone()),
            Stop::Search => RailAction::OpenSearch,
            Stop::Usage(provider) => RailAction::OpenUsage(*provider),
            Stop::Config => RailAction::OpenSettings,
        }
    }
}

/// What the rail asks the rest of the app to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RailAction {
    SelectEnv(String),
    /// The palette in Go to session mode (AC-RAIL-20).
    OpenSearch,
    OpenUsage(Provider),
    /// The palette filtered to the settings actions (AC-RAIL-15).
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

/// The rail as drawn, top to bottom: environments, search, usage, settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RailModel {
    pub envs: Vec<EnvButton>,
    pub usage: Vec<UsageButton>,
}

impl RailModel {
    pub fn build(input: &RailInput) -> RailModel {
        let usage = Provider::ALL
            .iter()
            .filter_map(|provider| input.usage.iter().find(|u| u.provider == *provider))
            .map(UsageButton::new)
            .collect();
        RailModel {
            envs: env_buttons(input),
            usage,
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
            Stop::Search => Tooltip::plain(SEARCH_TOOLTIP),
            Stop::Usage(provider) => self
                .usage
                .iter()
                .find(|u| u.provider == *provider)
                .map_or_else(|| Tooltip::plain(provider.id()), |u| Tooltip::plain(&u.tooltip)),
            Stop::Config => Tooltip::plain(SETTINGS_TOOLTIP),
        }
    }

    /// Every button in visual (and Tab) order.
    pub fn stops(&self) -> Vec<Stop> {
        self.envs
            .iter()
            .map(|env| Stop::Env(env.id.clone()))
            .chain([Stop::Search])
            .chain(self.usage.iter().map(|u| Stop::Usage(u.provider)))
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

fn is_docker_desktop(name: &str) -> bool {
    name.get(..DOCKER_DESKTOP.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(DOCKER_DESKTOP))
}

/// Visible environments in order: ids from `order` that exist, then native, then the remaining distros in
/// discovery order. Each id appears once.
fn env_buttons(input: &RailInput) -> Vec<EnvButton> {
    let hidden: BTreeSet<String> = input
        .hidden
        .iter()
        .filter_map(|id| id.strip_prefix(WSL_PREFIX))
        .map(str::to_ascii_lowercase)
        .collect();
    let mut seen = BTreeSet::new();
    let mut candidates: Vec<(String, EnvIcon, EnvState, String)> = Vec::new();
    if let Some(state) = input.native {
        candidates.push((
            NATIVE_ID.to_string(),
            input.host.icon(),
            state,
            input.host.name().to_string(),
        ));
    }
    for distro in &input.distros {
        let key = distro.name.to_ascii_lowercase();
        if distro.name.is_empty() || is_docker_desktop(&distro.name) || hidden.contains(&key) || !seen.insert(key) {
            continue;
        }
        candidates.push((
            wsl_env_id(&distro.name),
            EnvIcon::of_distro(&distro.name),
            distro.state,
            distro.name.clone(),
        ));
    }
    let rank = |id: &str| input.order.iter().position(|o| o == id).unwrap_or(usize::MAX);
    // Stable: ids missing from the user's order keep native-then-discovery order after the ordered ones.
    candidates.sort_by_key(|(id, ..)| rank(id));
    candidates
        .into_iter()
        .map(|(id, icon, state, name)| {
            let suffix = match state {
                EnvState::Connected => "",
                EnvState::Starting => " (starting)",
                EnvState::Stopped => " (stopped)",
            };
            EnvButton {
                selected: input.selected.as_deref() == Some(id.as_str()),
                blocked: input.blocked.get(&id).copied().unwrap_or(0),
                tooltip: Tooltip {
                    title: format!("{}{suffix}", env_label(&id, &name)),
                    note: input.notes.get(&id).cloned(),
                },
                id,
                name,
                icon,
                state,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> toml::Table {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
        let text = std::fs::read_to_string(&path).expect("read ui-spec.toml");
        toml::from_str(&text).expect("parse ui-spec.toml")
    }

    fn table<'a>(t: &'a toml::Table, path: &str) -> &'a toml::Table {
        path.split('.')
            .try_fold(t, |t, key| t.get(key)?.as_table())
            .unwrap_or_else(|| panic!("ui-spec has no [{path}]"))
    }

    fn num(t: &toml::Table, key: &str) -> f32 {
        match &t[key] {
            toml::Value::Float(f) => *f as f32,
            toml::Value::Integer(i) => *i as f32,
            other => panic!("{key}: {other:?}"),
        }
    }

    fn glyph(icons: &toml::Table, key: &str) -> char {
        let cp = u32::from_str_radix(icons[key].as_str().expect("codepoint"), 16).expect("hex codepoint");
        char::from_u32(cp).expect("scalar value")
    }

    fn distro(name: &str, state: EnvState) -> Distro {
        Distro {
            name: name.into(),
            state,
        }
    }

    /// c3-main: native and Ubuntu connected, Arch stopped, Ubuntu selected.
    fn c3() -> RailInput {
        RailInput {
            native: Some(EnvState::Connected),
            host: NativeOs::Windows,
            distros: vec![distro("Ubuntu", EnvState::Connected), distro("Arch", EnvState::Stopped)],
            order: vec!["native".into(), "wsl:Ubuntu".into(), "wsl:Arch".into()],
            selected: Some("wsl:Ubuntu".into()),
            blocked: BTreeMap::from([("wsl:Ubuntu".to_string(), 1)]),
            ..RailInput::default()
        }
    }

    fn ids(model: &RailModel) -> Vec<&str> {
        model.envs.iter().map(|e| e.id.as_str()).collect()
    }

    fn usage(provider: Provider, reading: UsageReading) -> UsageInput {
        UsageInput {
            provider,
            reading,
            tooltip: format!("{} tooltip", provider.id()),
            open: false,
        }
    }

    #[test]
    fn metrics_and_icons_equal_ui_spec() {
        let spec = spec();
        let rail = table(&spec, "metrics.rail");
        for (key, ours) in [
            ("width", WIDTH),
            ("padding_top", PADDING_TOP),
            ("padding_bottom", PADDING_BOTTOM),
            ("gap", GAP),
            ("button", BUTTON),
            ("button_radius", BUTTON_RADIUS),
            ("env_icon", ENV_ICON),
            ("usage_button_width", USAGE_BUTTON_WIDTH),
            ("usage_button_height", USAGE_BUTTON_HEIGHT),
            ("usage_icon", USAGE_ICON),
            ("usage_gap", USAGE_GAP),
            ("group_gap", GROUP_GAP),
            ("badge_right", BADGE_RIGHT),
            ("badge_bottom", BADGE_BOTTOM),
        ] {
            assert_eq!(num(rail, key), ours, "metrics.rail.{key}");
        }
        let limits = table(&spec, "limits");
        assert_eq!(num(limits, "usage_warn_pct"), f32::from(USAGE_WARN_PCT));
        assert_eq!(num(limits, "usage_crit_pct"), f32::from(USAGE_CRIT_PCT));
        let icons = table(&spec, "icons");
        assert_eq!(glyph(icons, "env_windows"), EnvIcon::Windows.glyph());
        assert_eq!(glyph(icons, "env_ubuntu"), EnvIcon::Ubuntu.glyph());
        assert_eq!(glyph(icons, "env_arch"), EnvIcon::Arch.glyph());
        assert_eq!(glyph(icons, "env_linux"), EnvIcon::Linux.glyph());
        for provider in Provider::ALL {
            assert_eq!(glyph(icons, provider.id()), provider.glyph(), "{provider:?}");
        }
        assert_eq!(
            GROUP_SPACING, 12.0,
            "c3-main.png: 12 px between search, usage and settings"
        );
    }

    #[test]
    fn ac_rail_03_user_order_then_native_then_discovery() {
        let model = RailModel::build(&c3());
        assert_eq!(ids(&model), ["native", "wsl:Ubuntu", "wsl:Arch"]);
        // A user order wins over discovery order.
        let mut input = c3();
        input.order = vec!["wsl:Arch".into(), "native".into()];
        assert_eq!(ids(&RailModel::build(&input)), ["wsl:Arch", "native", "wsl:Ubuntu"]);
        // No saved order: native, then distros as discovered.
        let mut input = c3();
        input.order.clear();
        input.distros.push(distro("Debian", EnvState::Connected));
        assert_eq!(
            ids(&RailModel::build(&input)),
            ["native", "wsl:Ubuntu", "wsl:Arch", "wsl:Debian"]
        );
        // Unknown ids in the order are ignored; a new distro goes after the ordered ones.
        let mut input = c3();
        input.order = vec!["wsl:Gone".into(), "wsl:Arch".into()];
        input.distros.push(distro("Debian", EnvState::Connected));
        assert_eq!(
            ids(&RailModel::build(&input)),
            ["wsl:Arch", "native", "wsl:Ubuntu", "wsl:Debian"]
        );
    }

    #[test]
    fn ac_rail_03_stop_order_is_visual_order() {
        let mut input = c3();
        input.usage = vec![
            usage(Provider::Copilot, UsageReading::Percent(93)),
            usage(Provider::Claude, UsageReading::Percent(42)),
            usage(Provider::Codex, UsageReading::Percent(82)),
        ];
        let model = RailModel::build(&input);
        let order: Vec<String> = model.stops().iter().map(Stop::element_id).collect();
        assert_eq!(
            order,
            [
                "rail.env:native",
                "rail.env:wsl:Ubuntu",
                "rail.env:wsl:Arch",
                "rail.search",
                "rail.usage:claude",
                "rail.usage:codex",
                "rail.usage:copilot",
                "rail.config",
            ]
        );
        // The usage group is empty until a reading exists (AC-RAIL-10).
        let bare = RailModel::build(&c3());
        assert!(bare.usage.is_empty());
        assert_eq!(bare.stops().len(), 5);
    }

    #[test]
    fn ac_rail_22_hidden_and_docker_desktop_distros_have_no_button() {
        let mut input = c3();
        input.distros.push(distro("docker-desktop", EnvState::Stopped));
        input.distros.push(distro("docker-desktop-data", EnvState::Stopped));
        input.distros.push(distro("Docker-Desktop", EnvState::Stopped));
        input.hidden = vec!["wsl:Arch".into()];
        assert_eq!(ids(&RailModel::build(&input)), ["native", "wsl:Ubuntu"]);
        // Hidden ids match case-insensitively; `native` and non-wsl ids in the list are not distros.
        input.hidden = vec!["wsl:ubuntu".into(), "native".into()];
        assert_eq!(ids(&RailModel::build(&input)), ["native", "wsl:Arch"]);
        // `my-docker-desktop` is a user distro (D37).
        let mut input = c3();
        input.distros.push(distro("my-docker-desktop", EnvState::Connected));
        assert!(ids(&RailModel::build(&input)).contains(&"wsl:my-docker-desktop"));
        // Duplicate registrations and empty names produce no extra button.
        let mut input = c3();
        input.distros.push(distro("ubuntu", EnvState::Connected));
        input.distros.push(distro("", EnvState::Connected));
        assert_eq!(ids(&RailModel::build(&input)), ["native", "wsl:Ubuntu", "wsl:Arch"]);
        // A hidden selection selects nothing.
        let mut input = c3();
        input.hidden = vec!["wsl:Ubuntu".into()];
        assert!(RailModel::build(&input).selected().is_none());
    }

    #[test]
    fn rail_without_native_lists_only_distros() {
        let mut input = c3();
        input.native = None;
        assert_eq!(ids(&RailModel::build(&input)), ["wsl:Ubuntu", "wsl:Arch"]);
    }

    #[test]
    fn ac_rail_17_icons_follow_kind() {
        assert_eq!(EnvIcon::of_distro("Ubuntu"), EnvIcon::Ubuntu);
        assert_eq!(EnvIcon::of_distro("Ubuntu-22.04"), EnvIcon::Ubuntu);
        assert_eq!(EnvIcon::of_distro("ubuntu"), EnvIcon::Ubuntu);
        assert_eq!(EnvIcon::of_distro("Arch"), EnvIcon::Arch);
        assert_eq!(EnvIcon::of_distro("archlinux"), EnvIcon::Arch);
        assert_eq!(EnvIcon::of_distro("Arch-Test"), EnvIcon::Arch);
        assert_eq!(EnvIcon::of_distro("Archive"), EnvIcon::Linux);
        assert_eq!(EnvIcon::of_distro("Debian"), EnvIcon::Linux);
        assert_eq!(EnvIcon::of_distro(""), EnvIcon::Linux);
        let model = RailModel::build(&c3());
        let icons: Vec<EnvIcon> = model.envs.iter().map(|e| e.icon).collect();
        assert_eq!(icons, [EnvIcon::Windows, EnvIcon::Ubuntu, EnvIcon::Arch]);
        // A native Linux host is the penguin named `Linux`, never the Windows logo.
        let mut input = c3();
        input.host = NativeOs::Linux;
        let native = &RailModel::build(&input).envs[0];
        assert_eq!((native.icon, native.name.as_str()), (EnvIcon::Linux, "Linux"));
        assert_eq!(native.tooltip.title, "Linux");
        assert_eq!(
            NativeOs::CURRENT,
            if cfg!(windows) {
                NativeOs::Windows
            } else {
                NativeOs::Linux
            }
        );
        assert_eq!(RailInput::default().host, NativeOs::CURRENT);
    }

    #[test]
    fn ac_panel_02_env_label() {
        assert_eq!(env_label("wsl:Ubuntu", "Ubuntu"), "WSL · Ubuntu");
        assert_eq!(env_label("native", "Windows"), "Windows");
        assert_eq!(env_label("native", "Linux"), "Linux");
    }

    #[test]
    fn ac_rail_04_05_icon_ink_by_state_and_selection() {
        let model = RailModel::build(&c3());
        let tones: Vec<Tone> = model.envs.iter().map(EnvButton::tone).collect();
        // native muted, selected Ubuntu fg_strong, stopped Arch faint.
        assert_eq!(tones, [Tone::Muted, Tone::FgStrong, Tone::Faint]);
        assert_eq!(model.selected().map(|e| e.id.as_str()), Some("wsl:Ubuntu"));
        // A selected stopped or starting environment stays faint (AC-STATE-06).
        let mut input = c3();
        input.selected = Some("wsl:Arch".into());
        assert_eq!(
            RailModel::build(&input).selected().map(EnvButton::tone),
            Some(Tone::Faint)
        );
        input.distros[1].state = EnvState::Starting;
        assert_eq!(
            RailModel::build(&input).selected().map(EnvButton::tone),
            Some(Tone::Faint)
        );
        input.selected = Some("native".into());
        input.native = Some(EnvState::Starting);
        assert_eq!(
            RailModel::build(&input).selected().map(EnvButton::tone),
            Some(Tone::Faint)
        );
        input.native = Some(EnvState::Connected);
        assert_eq!(
            RailModel::build(&input).selected().map(EnvButton::tone),
            Some(Tone::FgStrong)
        );
    }

    #[test]
    fn ac_rail_13_tooltips() {
        let model = RailModel::build(&c3());
        assert_eq!(model.tooltip(&env("wsl:Arch")).title, "WSL · Arch (stopped)");
        assert_eq!(model.tooltip(&Stop::Config).title, "Settings");
        assert_eq!(model.tooltip(&Stop::Search).title, "Go to session  Ctrl+Shift+O");
        assert_eq!(model.tooltip(&Stop::Search).chord(), Some(15..27));
        assert_eq!(model.tooltip(&Stop::Config).chord(), None);
        assert_eq!(model.tooltip(&env("native")).chord(), None);
        let with_usage = with_usage();
        assert_eq!(with_usage.tooltip(&Stop::Usage(Provider::Codex)).title, "codex tooltip");
        let titles: Vec<&str> = model.envs.iter().map(|e| e.tooltip.title.as_str()).collect();
        assert_eq!(titles, ["Windows", "WSL · Ubuntu", "WSL · Arch (stopped)"]);
        let mut input = c3();
        input.distros[1].state = EnvState::Starting;
        input.notes.insert(
            "wsl:Ubuntu".into(),
            "Terminals in Ubuntu won't survive closing WSL windows".into(),
        );
        let model = RailModel::build(&input);
        assert_eq!(model.envs[2].tooltip.title, "WSL · Arch (starting)");
        assert_eq!(model.envs[2].tooltip.note, None);
        assert_eq!(
            model.envs[1].tooltip.note.as_deref(),
            Some("Terminals in Ubuntu won't survive closing WSL windows")
        );
    }

    #[test]
    fn ac_rail_07_badge_is_the_blocked_count() {
        assert_eq!(badge_text(0), None);
        assert_eq!(badge_text(1).as_deref(), Some("1"));
        assert_eq!(badge_text(9).as_deref(), Some("9"));
        assert_eq!(badge_text(10).as_deref(), Some("9+"));
        assert_eq!(badge_text(400).as_deref(), Some("9+"));
        let model = RailModel::build(&c3());
        let badges: Vec<Option<String>> = model.envs.iter().map(EnvButton::badge).collect();
        assert_eq!(badges, [None, Some("1".to_string()), None]);
        // A count for a hidden or unknown environment adds nothing anywhere (AC-RAIL-22).
        let mut input = c3();
        input.hidden = vec!["wsl:Arch".into()];
        input.blocked.insert("wsl:Arch".into(), 3);
        input.blocked.insert("wsl:Nope".into(), 2);
        let model = RailModel::build(&input);
        assert_eq!(model.envs.iter().map(|e| e.blocked).sum::<u32>(), 1);
        // The next status event moves the badge: rebuild with new counts.
        let mut input = c3();
        input.blocked.clear();
        assert!(RailModel::build(&input).envs.iter().all(|e| e.badge().is_none()));
    }

    #[test]
    fn ac_rail_08_usage_value_tones_and_order() {
        assert_eq!(usage_tone(0), Tone::Muted);
        assert_eq!(usage_tone(42), Tone::Muted);
        assert_eq!(usage_tone(79), Tone::Muted);
        assert_eq!(usage_tone(80), Tone::Blocked);
        assert_eq!(usage_tone(82), Tone::Blocked);
        assert_eq!(usage_tone(89), Tone::Blocked);
        assert_eq!(usage_tone(90), Tone::Error);
        assert_eq!(usage_tone(93), Tone::Error);
        assert_eq!(usage_tone(100), Tone::Error);
        let mut input = c3();
        input.usage = vec![
            usage(Provider::Copilot, UsageReading::Percent(93)),
            usage(Provider::Claude, UsageReading::Percent(42)),
            usage(Provider::Codex, UsageReading::Percent(82)),
            usage(Provider::Claude, UsageReading::Percent(7)),
        ];
        let model = RailModel::build(&input);
        let shown: Vec<(Provider, Option<&str>, Tone)> = model
            .usage
            .iter()
            .map(|u| (u.provider, u.value.as_deref(), u.value_tone))
            .collect();
        assert_eq!(
            shown,
            [
                (Provider::Claude, Some("42%"), Tone::Muted),
                (Provider::Codex, Some("82%"), Tone::Blocked),
                (Provider::Copilot, Some("93%"), Tone::Error),
            ]
        );
        assert_eq!(model.usage[0].tooltip, "claude tooltip");
    }

    #[test]
    fn ac_rail_11_12_error_shows_no_value_and_open_fills() {
        let mut input = c3();
        let mut errored = usage(Provider::Codex, UsageReading::Error);
        errored.tooltip = "Codex updates the next time Codex runs".into();
        let mut open = usage(Provider::Claude, UsageReading::Percent(42));
        open.open = true;
        input.usage = vec![open, errored];
        let model = RailModel::build(&input);
        let claude = &model.usage[0];
        assert!(claude.open);
        assert_eq!(claude.icon_tone, Tone::FgStrong);
        assert_eq!(claude.value_tone, Tone::Muted, "open does not recolour the value");
        let codex = &model.usage[1];
        assert_eq!(
            (codex.value.as_deref(), codex.open, codex.icon_tone),
            (None, false, Tone::Muted)
        );
        assert_eq!(codex.tooltip, "Codex updates the next time Codex runs");
    }

    #[test]
    fn nav_key_parse_ignores_modified_chords() {
        let table = [
            ("up", NavKey::Up),
            ("down", NavKey::Down),
            ("home", NavKey::Home),
            ("end", NavKey::End),
            ("enter", NavKey::Activate),
            ("space", NavKey::Activate),
            ("escape", NavKey::Leave),
            ("[", NavKey::EnvPrev),
            ("]", NavKey::EnvNext),
        ];
        for (key, nav) in table {
            assert_eq!(NavKey::parse(key, true), Some(nav), "{key}");
            assert_eq!(NavKey::parse(key, false), None, "{key} with a modifier");
        }
        for key in ["a", "tab", "left", "right", "pageup", ""] {
            assert_eq!(NavKey::parse(key, true), None, "{key}");
        }
    }

    fn with_usage() -> RailModel {
        let mut input = c3();
        input.usage = vec![
            usage(Provider::Claude, UsageReading::Percent(42)),
            usage(Provider::Codex, UsageReading::Percent(82)),
        ];
        RailModel::build(&input)
    }

    fn env(id: &str) -> Stop {
        Stop::Env(id.into())
    }

    #[test]
    fn keyboard_up_down_move_without_wrapping() {
        let model = with_usage();
        let go = |from: Stop, key| model.navigate(&from, key);
        assert_eq!(go(env("native"), NavKey::Down), Nav::Focus(env("wsl:Ubuntu")));
        assert_eq!(go(env("wsl:Arch"), NavKey::Down), Nav::Focus(Stop::Search));
        assert_eq!(
            go(Stop::Search, NavKey::Down),
            Nav::Focus(Stop::Usage(Provider::Claude))
        );
        assert_eq!(go(Stop::Usage(Provider::Codex), NavKey::Down), Nav::Focus(Stop::Config));
        assert_eq!(go(Stop::Config, NavKey::Down), Nav::Stay);
        assert_eq!(go(Stop::Config, NavKey::Up), Nav::Focus(Stop::Usage(Provider::Codex)));
        assert_eq!(go(Stop::Search, NavKey::Up), Nav::Focus(env("wsl:Arch")));
        assert_eq!(go(env("native"), NavKey::Up), Nav::Stay);
        assert_eq!(go(Stop::Search, NavKey::Home), Nav::Focus(env("native")));
        assert_eq!(go(Stop::Search, NavKey::End), Nav::Focus(Stop::Config));
        // Without usage buttons the settings button follows search directly.
        let bare = RailModel::build(&c3());
        assert_eq!(bare.navigate(&Stop::Search, NavKey::Down), Nav::Focus(Stop::Config));
        assert_eq!(bare.navigate(&Stop::Config, NavKey::Up), Nav::Focus(Stop::Search));
    }

    #[test]
    fn keyboard_activate_runs_the_button_action() {
        let model = with_usage();
        assert_eq!(
            model.navigate(&env("wsl:Arch"), NavKey::Activate),
            Nav::Act(RailAction::SelectEnv("wsl:Arch".into()))
        );
        assert_eq!(
            model.navigate(&Stop::Search, NavKey::Activate),
            Nav::Act(RailAction::OpenSearch)
        );
        assert_eq!(
            model.navigate(&Stop::Usage(Provider::Codex), NavKey::Activate),
            Nav::Act(RailAction::OpenUsage(Provider::Codex))
        );
        assert_eq!(
            model.navigate(&Stop::Config, NavKey::Activate),
            Nav::Act(RailAction::OpenSettings)
        );
        assert_eq!(
            model.navigate(&Stop::Config, NavKey::Leave),
            Nav::Act(RailAction::Leave)
        );
        // The same actions come from a click.
        assert_eq!(env("native").action(), RailAction::SelectEnv("native".into()));
    }

    #[test]
    fn ac_rail_14_brackets_select_the_neighbouring_environment() {
        let model = with_usage();
        // Selected is Ubuntu; the focused button does not matter.
        for from in [Stop::Config, env("native"), Stop::Usage(Provider::Claude)] {
            assert_eq!(
                model.navigate(&from, NavKey::EnvNext),
                Nav::Act(RailAction::SelectEnv("wsl:Arch".into()))
            );
            assert_eq!(
                model.navigate(&from, NavKey::EnvPrev),
                Nav::Act(RailAction::SelectEnv("native".into()))
            );
        }
        // No wrap at either end, and nothing without a selection.
        let mut input = c3();
        input.selected = Some("wsl:Arch".into());
        assert_eq!(
            RailModel::build(&input).navigate(&Stop::Search, NavKey::EnvNext),
            Nav::Stay
        );
        input.selected = Some("native".into());
        assert_eq!(
            RailModel::build(&input).navigate(&Stop::Search, NavKey::EnvPrev),
            Nav::Stay
        );
        input.selected = None;
        assert_eq!(
            RailModel::build(&input).navigate(&Stop::Search, NavKey::EnvNext),
            Nav::Stay
        );
    }

    #[test]
    fn navigate_from_an_unknown_stop_stays() {
        let model = RailModel::build(&c3());
        assert_eq!(model.navigate(&env("wsl:Gone"), NavKey::Down), Nav::Stay);
        assert_eq!(
            model.navigate(&Stop::Usage(Provider::Claude), NavKey::Activate),
            Nav::Stay
        );
    }

    #[test]
    fn element_ids_follow_the_test_plan() {
        assert_eq!(env("wsl:Ubuntu").element_id(), "rail.env:wsl:Ubuntu");
        assert_eq!(Stop::Search.element_id(), "rail.search");
        assert_eq!(Stop::Usage(Provider::Copilot).element_id(), "rail.usage:copilot");
        assert_eq!(Stop::Config.element_id(), "rail.config");
        assert_eq!(wsl_env_id("Arch"), "wsl:Arch");
    }
}
