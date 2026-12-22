//! M3.U12 Agent skills page (ACCEPTANCE §PANEL, AC-PANEL-34..41; `s4-skills`, `s4-skills-installed`).
//!
//! The page's data is the fixture's `[[skill]]` rows (FIXTURES §7.12: `native` and `wsl:Ubuntu` connected,
//! `wsl:Arch` stopped), which no real core holds, so the page is played by a host over the real view, palette and
//! start confirmation with a fake daemon per environment that answers from those rows and records every request.
//! The wiring on the real root (palette and rail entry, `skill.status` / `skill.install` to a real core, focus back
//! to the invoker) runs on `s4-skills` with FakeCore's environments.

use std::{cell::Cell, rc::Rc};

use gpui::{
    AppContext as _, Context, Entity, FocusHandle, Focusable as _, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, Window, div,
};
use zookeepr_app::{
    ui::{
        actions::{self, chord_from_keystroke},
        palette::PaletteView,
        skills::{SkillsEvent, SkillsView},
        test_ids::ui_id,
        text_input::bind_keys,
        theme,
    },
    vm::{
        env_chooser::{self, Command as EnvCommand, StartPrompt},
        keymap::{Focus, Keymap, Route, dispatch},
        palette::{Mode, Outcome, Palette},
        rail::{Distro, EnvButton, EnvState, NativeOs, RailInput, RailModel, env_label},
        skills::{Action, Body, Command, EnvInfo, Page, PageKey, status_label},
    },
};
use zookeepr_proto::skill::{SkillRow, SkillState, SkillStatus, SkillTarget};

mod real;

use crate::harness::{
    Backend, Spec, case,
    ids::Rect,
    probe::Edge,
    render::{Driver, new_context},
    scenario::Fixture,
};

const WINDOW: (f32, f32) = (1280.0, 800.0);
/// The invoker's home on every environment of the fake daemons.
const HOME: &str = "/home/u";
/// `skills-page.html` `.modal.skills`: left 272, top 160, width 736.
const PAGE: Rect = Rect {
    x: 272.0,
    y: 160.0,
    w: 736.0,
    h: 0.0,
};

/// One request the fake daemons saw.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Req {
    env: String,
    method: &'static str,
    target: Option<&'static str>,
}

fn req(env: &str, method: &'static str, target: Option<&'static str>) -> Req {
    Req {
        env: env.into(),
        method,
        target,
    }
}

fn target_name(target: SkillTarget) -> &'static str {
    match target {
        SkillTarget::Claude => "claude",
        SkillTarget::Agents => "agents",
        SkillTarget::Unknown => "unknown",
    }
}

fn parse_target(name: &str) -> SkillTarget {
    match name {
        "claude" => SkillTarget::Claude,
        "agents" => SkillTarget::Agents,
        other => panic!("[[skill]] target {other:?}"),
    }
}

fn parse_state(name: &str) -> SkillState {
    match name {
        "not_installed" => SkillState::NotInstalled,
        "installed" => SkillState::Installed,
        "update_available" => SkillState::UpdateAvailable,
        "modified" => SkillState::Modified,
        other => panic!("[[skill]] status {other:?}"),
    }
}

/// The fixture's `[[skill]]` rows: environment, target, status.
fn fixture_states(id: &str) -> Vec<(String, SkillTarget, SkillState)> {
    let table = Fixture::raw(id);
    let rows = table["skill"]
        .as_array()
        .unwrap_or_else(|| panic!("{id}: no [[skill]] rows"));
    rows.iter()
        .map(|row| {
            let text = |key: &str| {
                row[key]
                    .as_str()
                    .unwrap_or_else(|| panic!("{id}: [[skill]] has no {key}"))
                    .to_owned()
            };
            (text("env"), parse_target(&text("target")), parse_state(&text("status")))
        })
        .collect()
}

/// The fixture's `expect.focus_ids`, in order.
fn expected_focus_ids(id: &str) -> Vec<String> {
    Fixture::raw(id)["expect"]["focus_ids"]
        .as_array()
        .unwrap_or_else(|| panic!("{id}: no expect.focus_ids"))
        .iter()
        .map(|v| v.as_str().unwrap_or_default().to_owned())
        .collect()
}

fn rail(arch: EnvState) -> Vec<EnvButton> {
    RailModel::build(&RailInput {
        native: Some(EnvState::Connected),
        host: NativeOs::Windows,
        distros: vec![
            Distro {
                name: "Ubuntu".into(),
                state: EnvState::Connected,
                guid: None,
            },
            Distro {
                name: "Arch".into(),
                state: arch,
                guid: None,
            },
        ],
        hidden: Vec::new(),
        order: Vec::new(),
        selected: Some("native".into()),
        blocked: Default::default(),
        done: Default::default(),
        notes: Default::default(),
        usage: Vec::new(),
        search: None,
        update: None,
    })
    .envs
}

struct Host {
    keymap: Keymap,
    rail: Vec<EnvButton>,
    terminal: FocusHandle,
    page: Option<Entity<SkillsView>>,
    palette: Option<Entity<PaletteView>>,
    prompt: Option<StartPrompt>,
    /// Each environment's daemon: the state of every target.
    states: Vec<(String, SkillTarget, SkillState)>,
    log: Vec<Req>,
    /// Distros the start confirmation started.
    started: Vec<String>,
    /// How many times the page asked for focus restore to the invoker.
    closed: u32,
}

impl Host {
    fn infos(&self) -> Vec<EnvInfo> {
        self.rail
            .iter()
            .map(|e| EnvInfo {
                id: e.id.clone(),
                label: env_label(&e.id, &e.name),
                state: e.state,
                home: HOME.into(),
            })
            .collect()
    }

    fn row(&self, env: &str, target: SkillTarget) -> Option<SkillRow> {
        let (_, _, state) = self.states.iter().find(|(e, t, _)| e == env && *t == target)?;
        Some(SkillRow {
            target,
            path: format!("{HOME}/.{}/skills/zookeepr/SKILL.md", target_name(target)),
            state: *state,
        })
    }

    /// `skill.status` (every target) or one target's reply of `skill.install` / `skill.remove`.
    fn status(&self, env: &str, only: Option<SkillTarget>) -> SkillStatus {
        SkillStatus {
            targets: SkillTarget::ALL
                .into_iter()
                .filter(|t| only.is_none_or(|o| o == *t))
                .filter_map(|t| self.row(env, t))
                .collect(),
        }
    }

    fn answer(&mut self, env: &str, status: &SkillStatus, cx: &mut Context<Self>) {
        if let Some(view) = self.page.clone() {
            view.update(cx, |view, cx| {
                view.update_page(cx, |page| page.answered(env, status, None))
            });
        }
    }

    fn open_skills(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let page = Page::open(&self.infos());
        let read = page.connected();
        let view = cx.new(|cx| SkillsView::new(page, cx));
        cx.subscribe_in(&view, window, |this, _, event: &SkillsEvent, window, cx| match event {
            SkillsEvent::Close => {
                this.page = None;
                this.closed += 1;
                window.focus(&this.terminal, cx);
                cx.notify();
            }
            SkillsEvent::Run(command) => this.run_command(command.clone(), window, cx),
        })
        .detach();
        window.focus(&view.focus_handle(cx), cx);
        self.page = Some(view);
        for env in read {
            self.log.push(req(&env, "skill.status", None));
            let status = self.status(&env, None);
            self.answer(&env, &status, cx);
        }
        cx.notify();
    }

    fn run_command(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            Command::Send { env, target, action } => {
                let method = if action == Action::Remove {
                    "skill.remove"
                } else {
                    "skill.install"
                };
                self.log.push(req(&env, method, Some(target_name(target))));
                // The daemon never writes into a Modified target (`conflict`).
                let at = self.states.iter().position(|(e, t, _)| *e == env && *t == target);
                if let Some(at) = at.filter(|at| self.states[*at].2 != SkillState::Modified) {
                    self.states[at].2 = if action == Action::Remove {
                        SkillState::NotInstalled
                    } else {
                        SkillState::Installed
                    };
                }
                let status = self.status(&env, Some(target));
                self.answer(&env, &status, cx);
            }
            Command::Start(env) => {
                if let Some((palette, prompt)) = env_chooser::start_confirmation(&self.rail, &env) {
                    self.prompt = Some(prompt);
                    self.open_palette(palette, window, cx);
                }
            }
        }
    }

    fn open_palette(&mut self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.new(|cx| PaletteView::new(palette, cx));
        window.focus(&view.focus_handle(cx), cx);
        self.palette = Some(view);
        cx.notify();
    }

    /// The palette closed: focus goes back to the page that is open, else the terminal.
    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette = None;
        self.prompt = None;
        match &self.page {
            Some(page) => window.focus(&page.focus_handle(cx), cx),
            None => window.focus(&self.terminal, cx),
        }
        cx.notify();
    }

    /// A confirmed start: the distro is starting, and the page follows the rail.
    fn start(&mut self, env: &str, cx: &mut Context<Self>) {
        self.started.push(env.to_owned());
        for e in &mut self.rail {
            if e.id == env {
                e.state = EnvState::Starting;
            }
        }
        self.sync(cx);
    }

    fn sync(&mut self, cx: &mut Context<Self>) {
        let infos = self.infos();
        let Some(view) = self.page.clone() else { return };
        let read = view.update(cx, |view, cx| view.update_page(cx, |page| page.sync(&infos)));
        for env in read {
            self.log.push(req(&env, "skill.status", None));
            let status = self.status(&env, None);
            self.answer(&env, &status, cx);
        }
    }

    fn run_row(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let command = self.prompt.as_ref().and_then(|p| p.resolve(id));
        self.close_palette(window, cx);
        match (command, id) {
            (Some(EnvCommand::Start(env)), _) => self.start(&env, cx),
            (_, "skills.open") => self.open_skills(window, cx),
            _ => {}
        }
    }

    fn on_key(&mut self, event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chord) = chord_from_keystroke(&event.keystroke) else {
            return;
        };
        if self.palette.is_none()
            && let Some(page) = self.page.clone()
        {
            if let Some(key) = PageKey::from_chord(chord) {
                page.update(cx, |view, cx| view.handle_key(key, cx));
            }
            cx.stop_propagation();
            return;
        }
        match dispatch(&self.keymap, self.palette.is_some(), Focus::Terminal, chord) {
            Route::Palette(key) => {
                let Some(view) = self.palette.clone() else { return };
                match view.update(cx, |view, cx| view.handle_key(key, window, cx)) {
                    Outcome::Close => self.close_palette(window, cx),
                    Outcome::Run(id) => self.run_row(&id, window, cx),
                    _ => {}
                }
            }
            Route::Global(id) if id == actions::PALETTE_OPEN => {
                let items = actions::command_items(&self.keymap, &|id| id == "skills.open");
                self.open_palette(Palette::open(Mode::Commands, items), window, cx);
            }
            _ => return,
        }
        cx.stop_propagation();
    }
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        ui_id(
            div()
                .size_full()
                .bg(theme::BG)
                .text_color(theme::FG)
                .capture_key_down(cx.listener(Self::on_key))
                .flex()
                .child(div().flex_1().track_focus(&self.terminal))
                .children(self.page.clone())
                .children(self.palette.clone()),
            "window.root",
        )
    }
}

struct Opened {
    driver: Driver,
    host: Entity<Host>,
}

fn open(states: Vec<(String, SkillTarget, SkillState)>) -> Opened {
    let backend = Backend::selected();
    let (mut cx, missing) = new_context(backend);
    cx.update(|cx| bind_keys(cx).unwrap_or_else(|e| panic!("bind_keys: {e:?}")));
    let notifies = Rc::new(Cell::new(0));
    let mut host = None;
    let window = Driver::open_view(&mut cx, WINDOW, notifies.clone(), |window, cx| {
        let terminal = cx.focus_handle();
        window.focus(&terminal, cx);
        let entity = cx.new(|_| Host {
            keymap: Keymap::defaults(),
            rail: rail(EnvState::Stopped),
            terminal,
            page: None,
            palette: None,
            prompt: None,
            states,
            log: Vec::new(),
            started: Vec::new(),
            closed: 0,
        });
        host = Some(entity.clone());
        entity
    });
    let host = host.unwrap_or_else(|| panic!("host view was not built"));
    let fixture = Fixture {
        id: "s4-skills".into(),
        available: "M3".into(),
        base: None,
        scene: "skills-host".into(),
        size: Some([WINDOW.0, WINDOW.1]),
        scales: vec![1.0],
        clock: String::new(),
        step: Vec::new(),
    };
    let mut driver = Driver::from_parts(cx, window, backend, &fixture, 1.0, WINDOW, missing, notifies);
    driver.capture();
    Opened { driver, host }
}

impl Opened {
    fn read<R>(&mut self, f: impl FnOnce(&Host, &gpui::App) -> R) -> R {
        let host = self.host.clone();
        self.driver.cx.update(|cx| f(host.read(cx), cx))
    }

    fn log(&mut self) -> Vec<Req> {
        self.read(|h, _| h.log.clone())
    }

    /// The page's model.
    fn page(&mut self) -> Option<Page> {
        self.read(|h, cx| h.page.as_ref().map(|p| p.read(cx).page().clone()))
    }

    fn focused_id(&mut self) -> Option<String> {
        self.page().and_then(|p| p.focused()).map(|s| s.id())
    }

    fn terminal_focused(&mut self) -> bool {
        let host = self.host.clone();
        let window = self.driver.window;
        self.driver
            .cx
            .update_window(window, |_, window, cx| host.read(cx).terminal.is_focused(window))
            .unwrap_or(false)
    }

    fn page_focused(&mut self) -> bool {
        let host = self.host.clone();
        let window = self.driver.window;
        self.driver
            .cx
            .update_window(window, |_, window, cx| {
                host.read(cx)
                    .page
                    .as_ref()
                    .is_some_and(|p| p.focus_handle(cx).contains_focused(window, cx))
            })
            .unwrap_or(false)
    }

    /// FIXTURES §7.12: `action palette.open`, `type "manage agent skills"`, `keys "enter"` from `term` focus.
    fn open_page(&mut self) {
        self.driver.keys("ctrl-shift-p");
        self.driver.type_text("manage agent skills");
        self.driver.keys("enter");
    }

    fn rows(&mut self, env: &str) -> Vec<(SkillTarget, SkillState, bool)> {
        let page = self.page().unwrap_or_else(|| panic!("the page is not open"));
        match &page
            .sections()
            .iter()
            .find(|s| s.env == env)
            .unwrap_or_else(|| panic!("no section {env}"))
            .body
        {
            Body::Rows(rows) => rows.iter().map(|r| (r.target, r.state, r.busy)).collect(),
            other => panic!("{env}: {other:?}"),
        }
    }

    fn state(&mut self, env: &str, target: SkillTarget) -> SkillState {
        self.rows(env)
            .into_iter()
            .find(|(t, ..)| *t == target)
            .unwrap_or_else(|| panic!("no row {env}/{target:?}"))
            .1
    }

    /// The writes the fake daemons recorded.
    fn writes(&mut self) -> Vec<Req> {
        self.log().into_iter().filter(|r| r.method != "skill.status").collect()
    }
}

fn skills_walk() -> Vec<String> {
    expected_focus_ids("s4-skills")
}

#[test]
fn ac_panel_34_opens_from_the_palette_and_escape_restores_focus() {
    case(
        "ac_panel_34_opens_from_the_palette_and_escape_restores_focus",
        Some("AC-PANEL-34"),
        "s4-skills",
        "interact",
        || {
            let mut t = open(fixture_states("s4-skills"));
            assert!(t.page().is_none());
            assert!(t.terminal_focused());
            t.open_page();
            assert!(t.page().is_some(), "Enter on `Manage agent skills` opens the page");
            assert!(t.page_focused());
            // The modal of skills-page.html: 736 px wide, 160 px from the top, centred.
            let shot = t.driver.capture();
            let page = shot.bounds_of("skills.page");
            assert_eq!((page.x, page.y, page.w), (PAGE.x, PAGE.y, PAGE.w));
            assert!(shot.has_id("skills.scrim") && shot.has_id("skills.title") && shot.has_id("skills.close"));
            assert!(t.driver.text_dump().has("Agent skills"));
            // Escape closes it and focus returns to the invoker.
            t.driver.keys("escape");
            assert!(t.page().is_none());
            assert!(t.terminal_focused());
            assert!(!t.driver.capture().has_id("skills.page"));
            // The close button and the scrim close it too.
            t.open_page();
            t.driver.click("skills.close");
            assert!(t.page().is_none() && t.terminal_focused());
            t.open_page();
            t.driver.click_at((20.0, 20.0));
            assert!(t.page().is_none() && t.terminal_focused());
            assert_eq!(t.read(|h, _| h.closed), 3);
        },
    );
}

#[test]
fn ac_panel_35_rows_per_target_per_environment() {
    case(
        "ac_panel_35_rows_per_target_per_environment",
        Some("AC-PANEL-35"),
        "s4-skills",
        "unit, layout",
        || {
            let mut t = open(fixture_states("s4-skills"));
            t.open_page();
            let shot = t.driver.capture();
            // A section per environment in rail order; two rows per connected one.
            for env in ["native", "wsl:Ubuntu"] {
                assert!(shot.has_id(&format!("skills.env:{env}")), "{env}");
                for target in ["claude", "agents"] {
                    assert!(shot.has_id(&format!("skills.row:{env}:{target}")), "{env}/{target}");
                    assert!(shot.has_id(&format!("skills.row.status:{env}:{target}")));
                    shot.assert_inside(&format!("skills.row:{env}:{target}"), "skills.page");
                }
            }
            shot.assert_vertical_order(&[
                "skills.env:native",
                "skills.row:native:claude",
                "skills.row:native:agents",
                "skills.env:wsl:Ubuntu",
                "skills.row:wsl:Ubuntu:claude",
                "skills.row:wsl:Ubuntu:agents",
                "skills.env:wsl:Arch",
                "skills.notice:wsl:Arch",
            ]);
            assert_eq!(
                shot.ids_matching("skills.row:").len(),
                4,
                "exactly the rows of FIXTURES §7.12"
            );
            // The status of each row and at most one action: Remove, Install, Update, none.
            assert_eq!(
                t.rows("native"),
                [
                    (SkillTarget::Claude, SkillState::Installed, false),
                    (SkillTarget::Agents, SkillState::NotInstalled, false)
                ]
            );
            assert_eq!(
                t.rows("wsl:Ubuntu"),
                [
                    (SkillTarget::Claude, SkillState::UpdateAvailable, false),
                    (SkillTarget::Agents, SkillState::Modified, false)
                ]
            );
            for id in [
                "skills.row.action:native:claude",
                "skills.row.action:native:agents",
                "skills.row.action:wsl:Ubuntu:claude",
            ] {
                assert!(shot.has_id(id), "{id}");
            }
            assert!(
                !shot.has_id("skills.row.action:wsl:Ubuntu:agents"),
                "Modified by you offers no action"
            );
            assert_eq!(shot.ids_matching("skills.row.action:").len(), 3);
            // The painted words are `copy.skills_*`.
            let dump = t.driver.text_dump();
            for state in [
                SkillState::NotInstalled,
                SkillState::Installed,
                SkillState::UpdateAvailable,
                SkillState::Modified,
            ] {
                assert!(dump.has(status_label(state)), "{}", status_label(state));
            }
            for word in [
                "Install",
                "Update",
                "Remove",
                "Claude Code",
                "Codex, Pi, omp",
                "WSL · Ubuntu",
                "WSL · Arch",
            ] {
                assert!(dump.has(word), "{word}");
            }
            assert!(dump.has("~/.claude/skills/zookeepr/") && dump.has("~/.agents/skills/zookeepr/"));
            assert!(dump.has("Start Arch to manage skills"));
            assert!(dump.has("Agent skills"));
        },
    );
}

#[test]
fn ac_panel_36_status_once_per_environment_and_one_request_per_action() {
    case(
        "ac_panel_36_status_once_per_environment_and_one_request_per_action",
        Some("AC-PANEL-36"),
        "s4-skills-installed",
        "interact",
        || {
            let mut t = open(fixture_states("s4-skills"));
            t.open_page();
            // One `skill.status` to each connected environment, none to the stopped one.
            assert_eq!(
                t.log(),
                [
                    req("native", "skill.status", None),
                    req("wsl:Ubuntu", "skill.status", None)
                ]
            );
            // `s4-skills-installed`: down, Enter (Install on native/agents), down, Enter (Update on Ubuntu/claude).
            t.driver.keys("down enter");
            assert_eq!(t.state("native", SkillTarget::Agents), SkillState::Installed);
            t.driver.keys("down enter");
            assert_eq!(t.state("wsl:Ubuntu", SkillTarget::Claude), SkillState::Installed);
            assert_eq!(
                t.writes(),
                [
                    req("native", "skill.install", Some("agents")),
                    req("wsl:Ubuntu", "skill.install", Some("claude"))
                ],
                "exactly two writes, each to its own environment's daemon"
            );
            // The rows show the replies; the Modified one and the other targets are as they were.
            assert_eq!(t.state("native", SkillTarget::Claude), SkillState::Installed);
            assert_eq!(t.state("wsl:Ubuntu", SkillTarget::Agents), SkillState::Modified);
            let shot = t.driver.capture();
            assert!(shot.has_id("skills.row.action:native:agents"));
            // Both now offer Remove: Remove sends `skill.remove {target}`, once.
            t.driver.click("skills.row.action:native:claude");
            assert_eq!(t.writes().last(), Some(&req("native", "skill.remove", Some("claude"))));
            assert_eq!(t.writes().len(), 3);
            assert_eq!(t.state("native", SkillTarget::Claude), SkillState::NotInstalled);
            // No status read after the actions: the replies carry the new state; no request to `wsl:Arch`.
            assert_eq!(t.log().iter().filter(|r| r.method == "skill.status").count(), 2);
            assert!(t.log().iter().all(|r| r.env != "wsl:Arch"));
            assert!(t.read(|h, _| h.started.is_empty()));
        },
    );
}

#[test]
fn ac_panel_36_a_click_on_an_action_sends_once() {
    case(
        "ac_panel_36_a_click_on_an_action_sends_once",
        Some("AC-PANEL-36"),
        "s4-skills",
        "interact",
        || {
            let mut t = open(fixture_states("s4-skills"));
            t.open_page();
            t.driver.click("skills.row.action:native:agents");
            assert_eq!(t.writes(), [req("native", "skill.install", Some("agents"))]);
            assert_eq!(t.focused_id().as_deref(), Some("skills.row.action:native:agents"));
            assert_eq!(t.state("native", SkillTarget::Agents), SkillState::Installed);
        },
    );
}

#[test]
fn ac_panel_37_a_modified_target_is_never_written() {
    case(
        "ac_panel_37_a_modified_target_is_never_written",
        Some("AC-PANEL-37"),
        "s4-skills-installed",
        "unit, interact",
        || {
            let mut t = open(fixture_states("s4-skills"));
            t.open_page();
            // By click on the row, by keyboard on its stop (the walk's fourth), by Space and Enter.
            t.driver.click("skills.row:wsl:Ubuntu:agents");
            assert_eq!(t.focused_id().as_deref(), Some("skills.row:wsl:Ubuntu:agents"));
            t.driver.keys("enter space");
            t.driver.keys("shift-tab tab enter");
            assert!(t.writes().is_empty(), "{:?}", t.writes());
            assert_eq!(t.state("wsl:Ubuntu", SkillTarget::Agents), SkillState::Modified);
            // The page offers neither word on that row.
            let shot = t.driver.capture();
            assert!(!shot.has_id("skills.row.action:wsl:Ubuntu:agents"));
            // `s4-skills-installed`: after Install and Update the row is unchanged and still writes nothing.
            let mut t = open(fixture_states("s4-skills"));
            t.open_page();
            t.driver.keys("down enter down enter");
            assert_eq!(t.state("wsl:Ubuntu", SkillTarget::Agents), SkillState::Modified);
            assert!(
                t.writes()
                    .iter()
                    .all(|r| !(r.env == "wsl:Ubuntu" && r.target == Some("agents")))
            );
        },
    );
}

#[test]
fn ac_panel_38_a_stopped_environment_shows_only_its_start_line() {
    case(
        "ac_panel_38_a_stopped_environment_shows_only_its_start_line",
        Some("AC-PANEL-38"),
        "s4-skills",
        "interact, unit",
        || {
            let mut t = open(fixture_states("s4-skills"));
            t.open_page();
            let shot = t.driver.capture();
            assert!(shot.has_id("skills.notice:wsl:Arch"));
            assert!(shot.ids_matching("skills.row:wsl:Arch").is_empty());
            assert!(shot.ids_matching("skills.row.action:wsl:Arch").is_empty());
            assert!(t.driver.text_dump().has("Start Arch to manage skills"));
            // Activating it opens the start confirmation; nothing reached Arch and nothing started.
            t.driver.click("skills.notice:wsl:Arch");
            let confirm = t.read(|h, cx| h.palette.as_ref().map(|p| p.read(cx).palette().clone()));
            assert!(confirm.is_some(), "the palette confirmation opens");
            assert!(t.log().iter().all(|r| r.env != "wsl:Arch"));
            assert!(t.read(|h, _| h.started.is_empty()));
            assert!(t.driver.text_dump().has("Start Arch"));
            // Cancel: still nothing, and focus is back on the page.
            t.driver.keys("escape");
            assert!(t.read(|h, _| h.palette.is_none()));
            assert!(t.page().is_some() && t.page_focused());
            assert!(t.read(|h, _| h.started.is_empty()));
            // Keyboard: the clicked line is the focused stop; Enter asks again, the accept row starts the distro.
            t.driver.keys("enter");
            assert!(t.read(|h, _| h.palette.is_some()));
            t.driver.keys("enter");
            assert_eq!(t.read(|h, _| h.started.clone()), ["wsl:Arch"]);
            assert!(t.page_focused());
            // `Starting Arch` stands in for the line; no request was sent to it before it is connected.
            assert!(t.log().iter().all(|r| r.env != "wsl:Arch"));
            let shot = t.driver.capture();
            assert!(shot.has_id("skills.starting:wsl:Arch") && !shot.has_id("skills.notice:wsl:Arch"));
            // Once its core welcomed, its status is read and its rows appear.
            let host = t.host.clone();
            t.driver.cx.update(|cx| {
                host.update(cx, |h, cx| {
                    for e in &mut h.rail {
                        if e.id == "wsl:Arch" {
                            e.state = EnvState::Connected;
                        }
                    }
                    h.states
                        .push(("wsl:Arch".into(), SkillTarget::Claude, SkillState::NotInstalled));
                    h.states
                        .push(("wsl:Arch".into(), SkillTarget::Agents, SkillState::NotInstalled));
                    h.sync(cx);
                })
            });
            t.driver.cx.run_until_parked();
            assert_eq!(t.log().last(), Some(&req("wsl:Arch", "skill.status", None)));
            assert_eq!(t.rows("wsl:Arch").len(), 2);
        },
    );
}

#[test]
fn ac_panel_39_keyboard_walk() {
    case(
        "ac_panel_39_keyboard_walk",
        Some("AC-PANEL-39"),
        "s4-skills",
        "interact",
        || {
            let walk = skills_walk();
            assert_eq!(walk.len(), 5);
            let spec = Spec::get();
            let mut t = open(fixture_states("s4-skills"));
            t.open_page();
            assert_eq!(
                t.focused_id().as_deref(),
                Some(walk[0].as_str()),
                "focus starts on the first row action"
            );
            // Down visits every stop in section order, then wraps.
            let mut visited = vec![t.focused_id().unwrap_or_default()];
            for _ in 0..walk.len() - 1 {
                t.driver.keys("down");
                visited.push(t.focused_id().unwrap_or_default());
            }
            assert_eq!(visited, walk);
            t.driver.keys("down");
            assert_eq!(t.focused_id().as_deref(), Some(walk[0].as_str()), "wraps");
            // Tab visits the same stops in the same order; Shift+Tab and Up walk back.
            let mut tabbed = vec![t.focused_id().unwrap_or_default()];
            for _ in 0..walk.len() - 1 {
                t.driver.keys("tab");
                tabbed.push(t.focused_id().unwrap_or_default());
            }
            assert_eq!(tabbed, walk);
            t.driver.keys("tab");
            assert_eq!(t.focused_id().as_deref(), Some(walk[0].as_str()));
            t.driver.keys("shift-tab");
            assert_eq!(t.focused_id().as_deref(), Some(walk[4].as_str()));
            t.driver.keys("up");
            assert_eq!(t.focused_id().as_deref(), Some(walk[3].as_str()));
            // Every stop shows its ring: a button's border is `fg_strong`, a row's or the line's inset outline
            // is `muted`, and each is an element on the page.
            for (at, id) in walk.iter().enumerate() {
                while t.focused_id().as_deref() != Some(id.as_str()) {
                    t.driver.keys("down");
                }
                let shot = t.driver.capture();
                assert!(shot.has_id(id), "{id} is not on the page");
                if shot.backend.has_pixels() {
                    // A row's left edge is under its icons; its top edge is clear.
                    let (edge, token) = if id.starts_with("skills.row.action:") {
                        (Edge::Left, "fg_strong")
                    } else {
                        (Edge::Top, "muted")
                    };
                    shot.probe_hairline(id, edge, spec.color(token));
                    // The ring is on this stop only: the first action's border is back to `line_strong`.
                    if at != 0 {
                        shot.probe_hairline(&walk[0], Edge::Left, spec.color("line_strong"));
                    }
                }
            }
            // Escape returns focus to the terminal.
            t.driver.keys("escape");
            assert!(t.terminal_focused());
        },
    );
}
