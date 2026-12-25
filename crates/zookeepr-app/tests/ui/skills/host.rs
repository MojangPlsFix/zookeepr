//! A host over the real Agents page, palette and start confirmation, with a fake daemon per environment that answers
//! from given rows and records every request.

use std::{cell::Cell, collections::BTreeMap, rc::Rc};

use gpui::{
    AppContext as _, ClipboardItem, Context, Entity, FocusHandle, Focusable as _, InteractiveElement as _, IntoElement,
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
        harness_versions::HarnessVersions,
        keymap::{Focus, Keymap, Route, dispatch},
        palette::{Mode, Outcome, Palette},
        rail::{Distro, EnvButton, EnvState, NativeOs, RailInput, RailModel, env_label},
        setup::{Run, SetupCall},
        skills::{Body, Command, EnvInfo, Page, PageKey},
    },
};
use zookeepr_proto::setup::{SetupAction, SetupRow, SetupState, SetupStatus};

use crate::harness::{
    Backend,
    render::{Driver, new_context},
    scenario::Fixture,
};

pub const WINDOW: (f32, f32) = (1280.0, 800.0);
/// The invoker's home on every environment of the fake daemons.
const HOME: &str = "/home/u";
/// What the fake daemons know: environment, harness and the state of its setup.
pub type States = Vec<(String, String, SetupState)>;

/// One request the fake daemons saw, by environment.
pub type Req = (String, SetupCall);

pub fn install(env: &str, harness: &str) -> Req {
    (env.into(), SetupCall::Install(Some(vec![harness.into()])))
}

pub fn remove(env: &str, harness: &str) -> Req {
    (env.into(), SetupCall::Remove(harness.into()))
}

pub fn read(env: &str) -> Req {
    (env.into(), SetupCall::Status)
}

fn rail(arch: EnvState) -> Vec<EnvButton> {
    RailModel::build(&RailInput {
        looks: Default::default(),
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
        servers: Vec::new(),
        add_server: false,
        hidden: Vec::new(),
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

pub struct Host {
    keymap: Keymap,
    pub rail: Vec<EnvButton>,
    terminal: FocusHandle,
    page: Option<Entity<SkillsView>>,
    pub palette: Option<Entity<PaletteView>>,
    prompt: Option<StartPrompt>,
    pub states: States,
    /// What each environment's connection knows of the versions.
    versions: BTreeMap<String, HarnessVersions>,
    /// The harnesses the page asked to update, by environment.
    pub updates: Vec<(String, String)>,
    /// What it asked for a harness with open sessions: to update it (`true`) or not to wait any more.
    pub sessions: Vec<(String, String, bool)>,
    log: Vec<Req>,
    /// Distros the start confirmation started.
    pub started: Vec<String>,
    /// How many times the page asked for focus restore to the invoker.
    pub closed: u32,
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

    fn status(&self, env: &str) -> SetupStatus {
        let own = self.states.iter().filter(|(e, ..)| e == env);
        SetupStatus {
            harnesses: own.map(|(_, harness, state)| row(harness, *state)).collect(),
            answered: true,
            hooks_off: false,
        }
    }

    fn answer(&mut self, env: &str, call: &SetupCall, cx: &mut Context<Self>) {
        self.log.push((env.to_owned(), call.clone()));
        let status = self.status(env);
        if let Some(view) = self.page.clone() {
            view.update(cx, |view, cx| {
                view.update_page(cx, |page| page.answered(env, &status, false, call))
            });
        }
    }

    /// `change` of what the connection of `env` knows reaches the page.
    fn change_versions(&mut self, env: &str, cx: &mut Context<Self>, change: impl FnOnce(&mut HarnessVersions)) {
        let versions = self.versions.entry(env.to_owned()).or_default();
        change(versions);
        let versions = versions.clone();
        if let Some(view) = self.page.clone() {
            view.update(cx, |view, cx| {
                view.update_page(cx, |page| page.set_versions(env, &versions))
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
            self.answer(&env, &SetupCall::Status, cx);
        }
        cx.notify();
    }

    fn run_command(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            Command::Send { env, key, action } => {
                let call = action.call(&key);
                let at = self.states.iter().position(|(e, k, _)| *e == env && *k == key);
                let state = &mut self.states[at.expect("a listed harness")].2;
                *state = match (&call, *state) {
                    (SetupCall::Remove(_), _) => SetupState::NotInstalled,
                    // The core never writes over the edited skill.
                    (_, SetupState::Modified) => SetupState::Modified,
                    _ => SetupState::Installed,
                };
                self.answer(&env, &call, cx);
            }
            Command::InstallAll => panic!("Set up all is the root's (tests/ui/setup.rs)"),
            Command::Sessions { env, key, update } => self.sessions.push((env, key, update)),
            Command::Copy(command) => cx.write_to_clipboard(ClipboardItem::new_string(command)),
            Command::Update(harnesses) => {
                for (env, harness) in harnesses {
                    self.change_versions(&env, cx, |versions| {
                        versions.update_asked(&harness);
                    });
                    self.updates.push((env, harness));
                }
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

    pub fn sync(&mut self, cx: &mut Context<Self>) {
        let infos = self.infos();
        let Some(view) = self.page.clone() else { return };
        let read = view.update(cx, |view, cx| view.update_page(cx, |page| page.sync(&infos)));
        for env in read {
            self.answer(&env, &SetupCall::Status, cx);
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

fn row(harness: &str, state: SetupState) -> SetupRow {
    let (action, note) = match state {
        SetupState::NotInstalled => (SetupAction::Install, None),
        SetupState::UpdateAvailable => (SetupAction::Update, Some("The skill is missing.")),
        SetupState::Modified => (SetupAction::Remove, Some("Your edited skill stays as it is.")),
        SetupState::Failed => (SetupAction::Install, Some("hooks.json is not valid JSON.")),
        _ => (SetupAction::Remove, None),
    };
    SetupRow {
        harness: harness.into(),
        name: match harness {
            "claude" => "Claude Code".into(),
            "codex" => "Codex".into(),
            _ => harness.to_owned(),
        },
        state,
        action: Some(action),
        note: note.map(str::to_owned),
        paths: vec![
            format!("{HOME}/.{harness}/hooks.json"),
            format!("{HOME}/.agents/skills/zookeepr/SKILL.md"),
        ],
        outcome: None,
        offer: false,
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

pub struct Opened {
    pub driver: Driver,
    pub host: Entity<Host>,
}

pub fn open(states: States) -> Opened {
    open_in(states, WINDOW)
}

/// [`open`] in a window of this size.
pub fn open_in(states: States, size: (f32, f32)) -> Opened {
    open_scene("s4-skills", states, size)
}

/// [`open_in`] for the scenario `id`.
pub fn open_scene(id: &str, states: States, size: (f32, f32)) -> Opened {
    let backend = Backend::selected();
    let (mut cx, missing) = new_context(backend);
    cx.update(|cx| bind_keys(cx).unwrap_or_else(|e| panic!("bind_keys: {e:?}")));
    let notifies = Rc::new(Cell::new(0));
    let mut host = None;
    let window = Driver::open_view(&mut cx, size, notifies.clone(), |window, cx| {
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
            versions: BTreeMap::new(),
            updates: Vec::new(),
            sessions: Vec::new(),
            log: Vec::new(),
            started: Vec::new(),
            closed: 0,
        });
        host = Some(entity.clone());
        entity
    });
    let host = host.unwrap_or_else(|| panic!("host view was not built"));
    let fixture = Fixture {
        id: id.into(),
        available: "M3".into(),
        base: None,
        scene: "skills-host".into(),
        size: Some([size.0, size.1]),
        scales: vec![1.0],
        clock: String::new(),
        config: String::new(),
        step: Vec::new(),
    };
    let mut driver = Driver::from_parts(cx, window, backend, &fixture, 1.0, size, missing, notifies);
    driver.capture();
    Opened { driver, host }
}

impl Opened {
    pub fn read<R>(&mut self, f: impl FnOnce(&Host, &gpui::App) -> R) -> R {
        let host = self.host.clone();
        self.driver.cx.update(|cx| f(host.read(cx), cx))
    }

    pub fn log(&mut self) -> Vec<Req> {
        self.read(|h, _| h.log.clone())
    }

    /// The page's model.
    pub fn page(&mut self) -> Option<Page> {
        self.read(|h, cx| h.page.as_ref().map(|p| p.read(cx).page().clone()))
    }

    pub fn focused_id(&mut self) -> Option<String> {
        self.page().and_then(|p| p.focused()).map(|s| s.id())
    }

    /// `change` of what the connection of `env` knows of its harnesses' versions.
    pub fn versions(&mut self, env: &str, change: impl FnOnce(&mut HarnessVersions)) {
        let host = self.host.clone();
        self.driver
            .cx
            .update(|cx| host.update(cx, |host, cx| host.change_versions(env, cx, change)));
        self.driver.cx.run_until_parked();
    }

    /// The page's "Set up all" ended.
    pub fn ran(&mut self, run: &Run) {
        let host = self.host.clone();
        self.driver.cx.update(|cx| {
            let page = host.read(cx).page.clone().expect("the page is not open");
            page.update(cx, |page, cx| page.ran(Some(run), cx));
        });
        self.driver.cx.run_until_parked();
    }

    pub fn terminal_focused(&mut self) -> bool {
        let host = self.host.clone();
        let window = self.driver.window;
        self.driver
            .cx
            .update_window(window, |_, window, cx| host.read(cx).terminal.is_focused(window))
            .unwrap_or(false)
    }

    pub fn page_focused(&mut self) -> bool {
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

    /// FIXTURES §7.12: `action palette.open`, `type "manage agents"`, `keys "enter"` from `term` focus.
    pub fn open_page(&mut self) {
        self.driver.keys("ctrl-shift-p");
        self.driver.type_text("manage agents");
        self.driver.keys("enter");
    }

    pub fn rows(&mut self, env: &str) -> Vec<(String, SetupState, bool)> {
        let page = self.page().unwrap_or_else(|| panic!("the page is not open"));
        match &page
            .sections()
            .iter()
            .find(|s| s.env == env)
            .unwrap_or_else(|| panic!("no section {env}"))
            .body
        {
            Body::Rows(rows) => rows.iter().map(|r| (r.key.clone(), r.state, r.busy)).collect(),
            other => panic!("{env}: {other:?}"),
        }
    }

    pub fn state(&mut self, env: &str, harness: &str) -> SetupState {
        self.rows(env)
            .into_iter()
            .find(|(t, ..)| *t == harness)
            .unwrap_or_else(|| panic!("no row {env}/{harness}"))
            .1
    }

    /// The writes the fake daemons recorded.
    pub fn writes(&mut self) -> Vec<Req> {
        self.log()
            .into_iter()
            .filter(|(_, call)| *call != SetupCall::Status)
            .collect()
    }
}
