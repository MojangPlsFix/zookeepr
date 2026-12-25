use super::*;
use crate::icons::Icon;
use crate::vm::usage::provider_icon;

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

fn distro(name: &str, state: EnvState) -> Distro {
    Distro {
        name: name.into(),
        state,
        guid: None,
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

/// c3-collapsed: the panel is hidden, so the rail has the search.
fn collapsed() -> RailInput {
    RailInput {
        search: Some("Search everything  Ctrl+Shift+O".into()),
        ..c3()
    }
}

fn ids(model: &RailModel) -> Vec<&str> {
    model.envs.iter().map(|e| e.id.as_str()).collect()
}

fn usage(provider: Provider, reading: UsageReading) -> UsageInput {
    UsageInput {
        provider,
        reading,
        short: None,
        tooltip: Tooltip::plain(&format!("{} tooltip", provider_id(provider))),
        remaining: false,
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
        ("done_dot", DONE_DOT),
        ("server_icon_width", SERVER_ICON_WIDTH),
        ("server_letters", SERVER_LETTERS),
    ] {
        assert_eq!(num(rail, key), ours, "metrics.rail.{key}");
    }
    let limits = table(&spec, "limits");
    assert_eq!(num(limits, "usage_warn_pct"), f32::from(USAGE_WARN_PCT));
    assert_eq!(num(limits, "usage_crit_pct"), f32::from(USAGE_CRIT_PCT));
    // `[icons]` assets by key (`icons::tests` pins each asset to its spec codepoint).
    assert_eq!(EnvIcon::Windows.icon(), Some(Icon::EnvWindows));
    assert_eq!(EnvIcon::Ubuntu.icon(), Some(Icon::EnvUbuntu));
    assert_eq!(EnvIcon::Arch.icon(), Some(Icon::EnvArch));
    assert_eq!(EnvIcon::Linux.icon(), Some(Icon::EnvLinux));
    for provider in Provider::ALL {
        assert_eq!(provider_icon(provider).key(), provider_id(provider), "{provider:?}");
    }
    assert_eq!(GROUP_SPACING, 12.0, "c3-main.png: 12 px between two groups");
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
            "rail.usage:claude",
            "rail.usage:codex",
            "rail.usage:copilot",
            "rail.config",
        ]
    );
    // While the panel is hidden the search stands on top; nothing else changes (AC-RAIL-20).
    input.search = collapsed().search;
    let mut with_search = RailModel::build(&input).stops();
    assert_eq!(with_search.remove(0), Stop::Search);
    assert_eq!(with_search, model.stops());
    // The usage group is empty until a reading exists (AC-RAIL-10).
    let bare = RailModel::build(&c3());
    assert!(bare.usage.is_empty());
    assert_eq!(bare.stops().len(), 4);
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
    input.hidden = vec!["wsl:ubuntu".into(), "native".into(), "wsl:".into()];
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
    assert_eq!(env_label("ssh:build", "Build box"), "SSH · Build box");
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
    let search = RailModel::build(&collapsed()).tooltip(&Stop::Search);
    assert_eq!(search.title, "Search everything  Ctrl+Shift+O");
    assert_eq!(search.chord(), Some(19..31));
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

/// DECISIONS 2026-12-18: done agents not seen yet show a dot and a tooltip line; blocked agents' badge wins; a
/// stopped environment shows neither; the dot goes once every done agent is seen.
#[test]
fn ac_rail_07_done_dot_without_blocked_agents() {
    let spec = spec();
    let copy = table(&spec, "copy");
    assert_eq!(copy["tooltip_env_done_one"].as_str(), Some(DONE_ONE_TOOLTIP));
    assert_eq!(copy["tooltip_env_done"].as_str(), Some(DONE_TOOLTIP));
    assert_eq!(done_text(0), None);
    assert_eq!(done_text(1).as_deref(), Some("1 agent done"));
    assert_eq!(done_text(3).as_deref(), Some("3 agents done"));

    let mut input = c3();
    input.done = BTreeMap::from([
        ("native".to_string(), 1),
        ("wsl:Ubuntu".to_string(), 2),
        ("wsl:Arch".to_string(), 4),
    ]);
    input.notes.insert("wsl:Ubuntu".into(), "a note".into());
    let model = RailModel::build(&input);
    let dots: Vec<bool> = model.envs.iter().map(EnvButton::done_dot).collect();
    // Native: the dot. Ubuntu: its blocked badge wins. Arch is stopped: nothing.
    assert_eq!(dots, [true, false, false]);
    assert_eq!(model.envs[1].badge().as_deref(), Some("1"));
    assert_eq!(model.envs[2].done, 0);
    let notes: Vec<Option<&str>> = model.envs.iter().map(|e| e.tooltip.note.as_deref()).collect();
    assert_eq!(notes, [Some("1 agent done"), Some("2 agents done\na note"), None]);
    // Ubuntu's blocked agent answered: its dot shows.
    input.blocked.clear();
    assert!(RailModel::build(&input).envs[1].done_dot());
    // Every done agent seen: no dot, no line.
    input.done.clear();
    let model = RailModel::build(&input);
    assert!(model.envs.iter().all(|e| !e.done_dot()));
    assert_eq!(model.envs[0].tooltip.note, None);
    assert_eq!(model.envs[1].tooltip.note.as_deref(), Some("a note"));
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
    assert_eq!(model.usage[0].tooltip.title, "claude tooltip");
}

#[test]
fn ac_rail_11_12_error_shows_no_value_and_open_fills() {
    let mut input = c3();
    let mut errored = usage(Provider::Codex, UsageReading::Error);
    errored.tooltip = Tooltip::plain("Codex: updates the next time Codex runs");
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
    assert_eq!(codex.tooltip.title, "Codex: updates the next time Codex runs");
}

#[test]
fn ac_usage_11_short_line_only_where_it_fits() {
    let mut input = c3();
    let mut claude = usage(Provider::Claude, UsageReading::Percent(42));
    claude.short = Some("5h 42% · wk 18%".into());
    let mut fitting = usage(Provider::Codex, UsageReading::Percent(7));
    // Four characters: 26 px.
    fitting.short = Some("wk 7".into());
    input.usage = vec![claude, fitting];
    let model = RailModel::build(&input);
    assert_eq!(
        model.usage[0].value.as_deref(),
        Some("42%"),
        "the 32 px button has no room for the short line"
    );
    assert_eq!(
        model.usage[1].value.as_deref(),
        Some("wk 7"),
        "a line that fits replaces the percentage"
    );
}

#[test]
fn ac_usage_01_popover_bottom_follows_its_trigger() {
    let model = with_usage();
    let h = USAGE_BUTTON_HEIGHT;
    let base = PADDING_BOTTOM + BUTTON + GROUP_SPACING;
    assert_eq!(model.usage_bottom_inset(Provider::Codex, h), Some(base));
    assert_eq!(model.usage_bottom_inset(Provider::Claude, h), Some(base + h + GAP));
    assert_eq!(
        model.usage_bottom_inset(Provider::Claude, h + 3.0),
        Some(base + h + 3.0 + GAP)
    );
    assert_eq!(model.usage_bottom_inset(Provider::Copilot, h), None);
    // The count of new errors stands between the usage and the gear.
    let errors = RailModel { errors: 3, ..model };
    assert_eq!(errors.usage_bottom_inset(Provider::Codex, h), Some(base + h + GAP));
    assert_eq!(
        errors.usage_bottom_inset(Provider::Claude, h),
        Some(base + 2.0 * (h + GAP))
    );
}

/// AC-ERR-05: the count is a stop above the gear, and only while there is one.
#[test]
fn the_error_count_stands_above_the_gear() {
    let model = with_usage();
    assert!(!model.stops().contains(&Stop::Errors));
    let errors = RailModel { errors: 1, ..model };
    assert!(errors.stops().ends_with(&[Stop::Errors, Stop::Config]));
    assert_eq!(Stop::Errors.action(), RailAction::OpenErrors);
}

/// AC-RAIL-24: a button of its own above the settings while there is an update, which moves the usage buttons up.
#[test]
fn ac_rail_24_the_update_button_stands_above_the_settings() {
    let mut model = with_usage();
    let (h, codex) = (USAGE_BUTTON_HEIGHT, Provider::Codex);
    let below = model.usage_bottom_inset(codex, h).unwrap();
    assert!(!model.stops().contains(&Stop::Update));
    model.update = Some(UpdateButton {
        tooltip: "zookeepr 0.2.0 is available".into(),
        open: false,
    });
    assert_eq!(model.usage_bottom_inset(codex, h), Some(below + BUTTON + GAP));
    let at = PADDING_BOTTOM + BUTTON + GAP;
    assert_eq!(model.update_bottom_inset(h), at);
    // The count of new errors stands between it and the settings.
    let errors = RailModel {
        errors: 2,
        ..model.clone()
    };
    assert_eq!(errors.update_bottom_inset(h), at + h + GAP);
    assert_eq!(
        errors.usage_bottom_inset(codex, h),
        Some(below + BUTTON + h + 2.0 * GAP)
    );
    assert!(errors.stops().ends_with(&[Stop::Update, Stop::Errors, Stop::Config]));
    assert_eq!(model.tooltip(&Stop::Update).title, "zookeepr 0.2.0 is available");
    let go = |from: Stop, key| model.navigate(&from, key);
    assert_eq!(go(Stop::Usage(codex), NavKey::Down), Nav::Focus(Stop::Update));
    assert_eq!(go(Stop::Config, NavKey::Up), Nav::Focus(Stop::Update));
    assert_eq!(go(Stop::Update, NavKey::Activate), Nav::Act(RailAction::OpenUpdate));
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
    let mut model = with_usage();
    model.search = collapsed().search;
    let go = |from: Stop, key| model.navigate(&from, key);
    assert_eq!(go(env("native"), NavKey::Down), Nav::Focus(env("wsl:Ubuntu")));
    assert_eq!(
        go(env("wsl:Arch"), NavKey::Down),
        Nav::Focus(Stop::Usage(Provider::Claude))
    );
    assert_eq!(go(Stop::Usage(Provider::Codex), NavKey::Down), Nav::Focus(Stop::Config));
    assert_eq!(go(Stop::Config, NavKey::Down), Nav::Stay);
    assert_eq!(go(Stop::Config, NavKey::Up), Nav::Focus(Stop::Usage(Provider::Codex)));
    assert_eq!(go(Stop::Search, NavKey::Down), Nav::Focus(env("native")));
    assert_eq!(go(env("native"), NavKey::Up), Nav::Focus(Stop::Search));
    assert_eq!(go(Stop::Search, NavKey::Up), Nav::Stay);
    assert_eq!(go(Stop::Config, NavKey::Home), Nav::Focus(Stop::Search));
    assert_eq!(go(Stop::Search, NavKey::End), Nav::Focus(Stop::Config));
    // With the panel shown the environments are first, and without usage buttons settings follows them.
    let bare = RailModel::build(&c3());
    assert_eq!(bare.navigate(&env("native"), NavKey::Up), Nav::Stay);
    assert_eq!(bare.navigate(&env("wsl:Arch"), NavKey::Down), Nav::Focus(Stop::Config));
}

#[test]
fn keyboard_activate_runs_the_button_action() {
    let mut model = with_usage();
    model.search = collapsed().search;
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
        RailModel::build(&input).navigate(&Stop::Config, NavKey::EnvNext),
        Nav::Stay
    );
    input.selected = Some("native".into());
    assert_eq!(
        RailModel::build(&input).navigate(&Stop::Config, NavKey::EnvPrev),
        Nav::Stay
    );
    input.selected = None;
    assert_eq!(
        RailModel::build(&input).navigate(&Stop::Config, NavKey::EnvNext),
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

fn server(id: &str, name: &str, state: EnvState) -> ServerEntry {
    ServerEntry {
        id: id.into(),
        name: name.into(),
        state,
    }
}

/// AC-RAIL-25: servers follow the distros, in the user's order when he made one, hidden ones not at all; each has letters
/// of its own, which hiding another does not change.
#[test]
fn servers_are_listed_with_their_letters_and_what_their_connection_does() {
    let mut input = RailInput {
        native: Some(EnvState::Connected),
        servers: vec![
            server("ssh:box", "Build box", EnvState::Connected),
            server("ssh:bob", "bbs", EnvState::Starting),
            server("ssh:bb", "bb", EnvState::Stopped),
        ],
        ..RailInput::default()
    };
    let shown = |input: &RailInput| -> Vec<(String, Option<String>)> {
        let envs = RailModel::build(input).envs.into_iter();
        envs.map(|env| {
            let mark = match env.icon {
                EnvIcon::Server(mark) => Some(mark.text()),
                _ => None,
            };
            (env.tooltip.title, mark)
        })
        .collect()
    };
    let host = NativeOs::CURRENT.name();
    let row = |title: &str, mark: Option<&str>| (title.to_owned(), mark.map(str::to_owned));
    assert_eq!(
        shown(&input),
        [
            row(host, None),
            row("SSH · Build box", Some("BB")),
            row("SSH · bbs (connecting)", Some("BS")),
            row("SSH · bb (not connected)", Some("B2")),
        ]
    );
    input.hidden = vec!["ssh:box".into()];
    input.order = vec!["ssh:bb".into(), "native".into()];
    assert_eq!(
        shown(&input),
        [
            row("SSH · bb (not connected)", Some("B2")),
            row(host, None),
            row("SSH · bbs (connecting)", Some("BS")),
        ]
    );
}

/// AC-RAIL-26: `+` stands below the environments and opens the dialog.
#[test]
fn a_server_is_added_below_the_environments() {
    let input = RailInput {
        native: Some(EnvState::Connected),
        add_server: true,
        ..RailInput::default()
    };
    let model = RailModel::build(&input);
    assert_eq!(model.stops(), [Stop::Env("native".into()), Stop::Add, Stop::Config]);
    assert_eq!(model.tooltip(&Stop::Add).title, "Add server");
    assert_eq!(
        model.navigate(&Stop::Add, NavKey::Activate),
        Nav::Act(RailAction::AddServer)
    );
    assert_eq!(Stop::Add.element_id(), "rail.add");
}

/// AC-RAIL-27: an environment changes places with its neighbour and stops at the ends; the ones the rail does not show
/// keep their places.
#[test]
fn environments_move_among_those_shown() {
    let input = RailInput {
        native: Some(EnvState::Connected),
        servers: vec![
            server("ssh:a", "a", EnvState::Connected),
            server("ssh:b", "b", EnvState::Connected),
        ],
        ..RailInput::default()
    };
    let model = RailModel::build(&input);
    let env = |id: &str| Stop::Env(id.into());
    let moved = |id: &str, to| Nav::Act(RailAction::Move { id: id.into(), to });
    assert_eq!(model.shift(&env("ssh:a"), false), moved("ssh:a", 0));
    assert_eq!(model.shift(&env("ssh:a"), true), moved("ssh:a", 2));
    assert_eq!(model.shift(&env("native"), false), Nav::Stay);
    assert_eq!(model.shift(&env("ssh:b"), true), Nav::Stay);
    assert_eq!(model.shift(&Stop::Config, true), Nav::Stay);

    let list = |text: &str| -> Vec<String> { text.split_whitespace().map(str::to_owned).collect() };
    for (order, shown, id, to, want) in [
        ("", "n a b", "b", 0, "b n a"),
        ("", "n a b", "n", 2, "a b n"),
        ("", "n a b", "n", 9, "a b n"),
        ("", "n a b", "a", 1, "n a b"),
        // `x` is hidden or gone for now.
        ("n x a", "n a b", "b", 1, "n b x a"),
        ("n x a", "n a b", "n", 1, "x a n b"),
        ("x n a", "n a", "a", 0, "x a n"),
        ("n", "n", "n", 0, "n"),
    ] {
        assert_eq!(
            reordered(&list(order), &list(shown), id, to),
            list(want),
            "{order} | {shown}: {id} to {to}"
        );
    }
}

/// AC-MODAL-43: the user's name takes the place of the environment's own, and his colour shows while it is connected.
#[test]
fn an_environment_has_the_look_the_user_gave_it() {
    let mut input = c3();
    let look = Drawn {
        name: Some("Work".into()),
        icon: None,
        tint: Some(0x76a7a7),
    };
    input.looks = [("wsl:Ubuntu".to_owned(), look.clone()), ("wsl:Arch".to_owned(), look)].into();
    let shown = |input: &RailInput| -> Vec<(String, EnvIcon, Option<u32>)> {
        let envs = RailModel::build(input).envs;
        let of = |env: EnvButton| (env.tooltip.title.clone(), env.icon, env.tint());
        envs.into_iter().filter(|env| env.id != NATIVE_ID).map(of).collect()
    };
    assert_eq!(
        shown(&input),
        [
            ("WSL · Work".into(), EnvIcon::Ubuntu, Some(0x76a7a7)),
            ("WSL · Work (stopped)".into(), EnvIcon::Arch, None),
        ]
    );
}
