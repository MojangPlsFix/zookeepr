//! The Agents page model (M3.U12, D47 as amended 2026-12-22; AC-PANEL-34..39, AC-SKILL-18).
//!
//! One section per rail environment, in rail order. A connected environment lists the harnesses found there, each with
//! the one status of its setup (skill and session hook) and at most one action, as its core decided them. An alpha 2
//! core knows only the skill: its section lists the two skill roots and says so. A stopped distro shows only the line
//! `Start <distro> to set up its agents`, which opens the start confirmation: nothing is sent to it and no distro boots
//! before that is confirmed (D37). `Set up all` stands under the sections with what the last one did:
//! a line that goes by itself when everything was done, else with the next thing started here.
//!
//! Beside its name a row shows the harness's version and, where a newer one can be installed, `Update`, which is apart
//! from the setup's action ([`HarnessVersions::shown`]); `Update agents` stands beside `Set up all`. While a harness
//! is updated, its row's other action waits. With open sessions the word is `Update and resume`, which ends them and
//! brings them back, and `Cancel` while that waits for one that works; `Update agents` leaves such a harness alone.
//!
//! The keyboard visits every row (its action, then `Update` or `Copy`), every stopped-environment line,
//! `Update agents` and `Set up all`, in that order, and wraps ([`Page::step`]).
//!
//! The model decides; `ui/skills.rs` paints it and `ui/root/skills.rs` sends what [`Page::activate`] asks for.

use zookeepr_proto::setup::{SetupAction, SetupRow, SetupState, SetupStatus};
use zookeepr_proto::skill::SkillTarget;

use crate::vm::env_chooser;
use crate::vm::harness_versions::{HarnessVersions, Note, Shown};
use crate::vm::keymap::{Chord, Key};
use crate::vm::rail::{EnvState, SERVER_LABEL, WSL_LABEL};
use crate::vm::session_updates;
use crate::vm::setup::{Run, SetupCall};
use crate::vm::status::sanitize_msg;
use crate::vm::tabs::Harness;
use crate::vm::trust::is_server;

/// `copy.skills_title`: the page heading.
pub const TITLE: &str = "Agents";
/// `copy.skills_about`: the line under it.
pub const ABOUT: &str = "Set up, agents come back after a restart and can use zookeepr commands.";
/// `copy.skills_hooks_off`, under the head of an environment.
pub const HOOKS_OFF: &str = "harness_hooks = false in config.toml: agents you type yourself do not come back.";
/// `copy.skills_older_core`, under the head of an environment.
pub const OLDER_CORE: &str = "An older zookeepr core runs here: until it restarts, only the skill is shown.";
/// `copy.skills_none`: an environment without a harness.
pub const NONE: &str = "No agents found here.";

/// `copy.skills_statuses`, in [`SetupState`] order of declaration.
pub fn status_label(state: SetupState) -> &'static str {
    match state {
        SetupState::NotInstalled => "Not set up",
        SetupState::Installed => "Ready",
        SetupState::UpdateAvailable => "Setup outdated",
        SetupState::Modified => "Edited by you",
        SetupState::Failed => "Setup failed",
        SetupState::Unknown => "Unknown",
    }
}

/// `copy.skills_updates`: a row's version action, what it reads while the update waits or runs, the copy of a command,
/// and the footer's.
pub const UPDATE: &str = "Update";
pub const UPDATE_SESSIONS: &str = session_updates::UPDATE;
pub const CANCEL: &str = "Cancel";
pub const WAITING: &str = "Waiting…";
pub const UPDATING: &str = "Updating…";
pub const COPY: &str = "Copy";
pub const UPDATE_ALL: &str = "Update agents";

/// `copy.skills_start_env` for the environment called `name` (`Start Arch to set up its agents`).
pub fn start_line(name: &str) -> String {
    format!("Start {name} to set up its agents")
}

/// A row's one action, `copy.skills_actions`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Install,
    Update,
    Remove,
}

impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Action::Install => "Set up",
            Action::Update => "Update setup",
            Action::Remove => "Remove",
        }
    }

    /// What a screen reader says of it on the row of `agent`; it starts with the label.
    pub fn name(self, agent: &str) -> String {
        match self {
            Action::Install => format!("Set up {agent}"),
            Action::Update => format!("Update setup of {agent}"),
            Action::Remove => format!("Remove setup of {agent}"),
        }
    }

    fn of(action: SetupAction) -> Option<Action> {
        match action {
            SetupAction::Install => Some(Action::Install),
            SetupAction::Update => Some(Action::Update),
            SetupAction::Remove => Some(Action::Remove),
            SetupAction::Unknown => None,
        }
    }

    /// The request that performs it on the row `key`.
    pub fn call(self, key: &str) -> SetupCall {
        match self {
            Action::Install | Action::Update => SetupCall::Install(Some(vec![key.to_owned()])),
            Action::Remove => SetupCall::Remove(key.to_owned()),
        }
    }
}

/// An environment as the rail lists it: the page has a section for each.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvInfo {
    /// `native` or `wsl:<distro>`.
    pub id: String,
    /// The label of the section (`Windows`, `Ubuntu`).
    pub label: String,
    pub state: EnvState,
    /// The environment's home directory, which paths are shown relative to (`~`); empty while unknown.
    pub home: String,
}

impl EnvInfo {
    /// Its name without what kind of environment it is.
    fn name(&self) -> &str {
        let label = self.label.as_str();
        label
            .strip_prefix(SERVER_LABEL)
            .or_else(|| label.strip_prefix(WSL_LABEL))
            .unwrap_or(label)
    }
}

/// One harness's row; one skill root's of an older core.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// The harness's wire key, or the skill root's.
    pub key: String,
    pub name: String,
    pub state: SetupState,
    /// The action the row offers.
    pub action: Option<Action>,
    /// What is missing, what stays or why it failed.
    pub note: Option<String>,
    /// The files it is made of, as the daemon reports them.
    pub paths: Vec<String>,
    /// Its action was sent and has no answer yet: a second activation sends nothing.
    pub busy: bool,
    /// Why its last action was refused, shown on the row until the row changes or is tried again.
    pub error: Option<String>,
}

impl Row {
    /// The row's icons: its harness, or the harnesses that read an older core's skill root.
    pub fn icons(&self) -> Vec<Harness> {
        match self.key.as_str() {
            "agents" => Harness::readers(SkillTarget::Agents),
            key => vec![Harness::of_key(key)],
        }
    }

    /// The files with the environment's `home` written `~`, one per line: the row's tooltip.
    pub fn files(&self, home: &str) -> String {
        let shown: Vec<String> = self.paths.iter().map(|path| display_path(path, home)).collect();
        shown.join("\n")
    }

    fn incomplete(&self) -> bool {
        matches!(self.action, Some(Action::Install | Action::Update))
    }
}

/// `path` with the environment's `home` written `~`.
fn display_path(path: &str, home: &str) -> String {
    let home = home.trim_end_matches(['/', '\\']);
    match path.strip_prefix(home) {
        Some(rest) if !home.is_empty() && (rest.starts_with('/') || rest.starts_with('\\')) => format!("~{rest}"),
        _ => path.to_owned(),
    }
}

/// What a section shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Body {
    /// Connected, its status not answered yet.
    Loading,
    /// The status could not be read.
    Failed(String),
    Rows(Vec<Row>),
    /// A stopped distro: the line that asks to start it.
    Stopped(String),
    /// A starting distro: its core connects, nothing to manage yet.
    Starting(String),
}

/// One environment's section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    pub env: String,
    pub label: String,
    pub home: String,
    /// [`HOOKS_OFF`] or [`OLDER_CORE`], when one holds for it.
    pub note: Option<&'static str>,
    pub body: Body,
    /// The harnesses' versions as its connection knows them; nothing from an older core.
    pub versions: HarnessVersions,
}

impl Section {
    /// What the row `key` says of its harness's version. A command that a server names is shown as its text and is none to
    /// copy.
    pub fn shown(&self, key: &str) -> Option<Shown> {
        let mut shown = self.versions.shown(key)?;
        if is_server(&self.env)
            && let Some(command) = shown.command.take()
        {
            let name = self.label.strip_prefix(SERVER_LABEL).unwrap_or(&self.label);
            shown.notes.push(Note {
                text: format!("{name} suggests: “{}”", sanitize_msg(&command)),
                alert: false,
                detail: String::new(),
            });
        }
        Some(shown)
    }

    /// The rows `Update agents` covers.
    fn updatable(&self) -> impl Iterator<Item = &Row> {
        let rows = match &self.body {
            Body::Rows(rows) => rows.as_slice(),
            _ => &[],
        };
        let offered = self.versions.offered();
        rows.iter().filter(move |row| offered.contains(&row.key))
    }

    /// A harness its updater left broken is no longer found here, and why is told all the same: in a row of its own.
    fn keep_failures(&mut self) {
        let Body::Rows(rows) = &mut self.body else { return };
        for failure in self.versions.failures() {
            if !rows.iter().any(|row| row.key == failure.harness) {
                rows.push(Row {
                    key: failure.harness.clone(),
                    name: failure.name.clone(),
                    state: SetupState::Unknown,
                    action: None,
                    note: None,
                    paths: Vec::new(),
                    busy: false,
                    error: None,
                });
            }
        }
    }
}

/// A keyboard stop, and what a click or Enter on it means.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stop {
    /// `skills.close`, where the keyboard starts.
    Close,
    /// A row's action button: `skills.row.action:<env>:<harness>`.
    Action { env: String, key: String },
    /// A row without an action, or one that was given a `Remove` while the keyboard stood there: `skills.row:<env>:<harness>`.
    Row { env: String, key: String },
    /// A row's `Update` of the harness itself: `skills.row.update:<env>:<harness>`.
    Update { env: String, key: String },
    /// The copy of the command that updates it: `skills.row.copy:<env>:<harness>`.
    Copy { env: String, key: String },
    /// A stopped environment's line: `skills.notice:<env>`.
    Notice { env: String },
    /// `skills.update_all`.
    UpdateAll,
    /// `skills.install_all`.
    InstallAll,
}

impl Stop {
    pub fn id(&self) -> String {
        match self {
            Stop::Close => "skills.close".to_owned(),
            Stop::Action { env, key } => format!("skills.row.action:{env}:{key}"),
            Stop::Row { env, key } => format!("skills.row:{env}:{key}"),
            Stop::Update { env, key } => format!("skills.row.update:{env}:{key}"),
            Stop::Copy { env, key } => format!("skills.row.copy:{env}:{key}"),
            Stop::Notice { env } => format!("skills.notice:{env}"),
            Stop::UpdateAll => "skills.update_all".to_owned(),
            Stop::InstallAll => "skills.install_all".to_owned(),
        }
    }

    /// Whether it stands in the row `key` of `env`, or is the line of a section without rows (`None`).
    pub fn is_in(&self, env: &str, key: Option<&str>) -> bool {
        match (self, key) {
            (Stop::Notice { env: own }, None) => own == env,
            (_, Some(key)) => self.row() == Some((env, key)),
            _ => false,
        }
    }

    /// The environment and harness of a row's stop.
    fn row(&self) -> Option<(&str, &str)> {
        match self {
            Stop::Action { env, key }
            | Stop::Row { env, key }
            | Stop::Update { env, key }
            | Stop::Copy { env, key } => Some((env, key)),
            Stop::Close | Stop::Notice { .. } | Stop::UpdateAll | Stop::InstallAll => None,
        }
    }
}

/// What the root does after an activation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Close the page.
    Close,
    /// Performs `action` on the row `key` in `env`'s daemon.
    Send { env: String, key: String, action: Action },
    /// Update these harnesses, by environment and key.
    Update(Vec<(String, String)>),
    /// Update this harness of `env` together with its open sessions, or no longer wait for them to.
    Sessions { env: String, key: String, update: bool },
    /// Copy this command.
    Copy(String),
    /// Ask to start the stopped distro `env` (the palette confirmation).
    Start(String),
    /// Install every setup that is not complete, in every connected environment.
    InstallAll,
}

/// The keys the page takes; every other chord is ignored while it is open (it is modal).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageKey {
    /// `Tab`, `↓`.
    Next,
    /// `Shift+Tab`, `↑`.
    Prev,
    /// `Enter`, `Space`.
    Activate,
    Close,
}

impl PageKey {
    pub fn from_chord(chord: Chord) -> Option<PageKey> {
        let plain = chord == Chord::bare(chord.key);
        match chord.key {
            Key::Tab if plain => Some(PageKey::Next),
            Key::Tab if chord.shift && !chord.ctrl && !chord.alt => Some(PageKey::Prev),
            Key::Down if plain => Some(PageKey::Next),
            Key::Up if plain => Some(PageKey::Prev),
            Key::Enter | Key::Space if plain => Some(PageKey::Activate),
            Key::Escape if plain => Some(PageKey::Close),
            _ => None,
        }
    }
}

/// The open page.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Page {
    sections: Vec<Section>,
    /// The focused stop's index in [`Page::stops`].
    focus: usize,
    /// The user moved the focus: until then it stays on the close button.
    moved: bool,
    /// The row, by environment and key, that was given its `Remove` while the focus was there: it is the stop in its place
    /// until the focus moves.
    held: Option<(String, String)>,
    /// What the last "Set up all" did, and whether that goes by itself.
    summary: Option<String>,
    passes: bool,
    /// A "Set up all" runs.
    running: bool,
}

fn body_for(env: &EnvInfo) -> Body {
    let name = env.name();
    match env.state {
        EnvState::Connected => Body::Loading,
        EnvState::Stopped | EnvState::Away if env.label.starts_with(SERVER_LABEL) => {
            Body::Stopped(format!("Connect to {name} to set up its agents"))
        }
        EnvState::Stopped | EnvState::Away => Body::Stopped(start_line(name)),
        EnvState::Starting => Body::Starting(starting_line(&env.id, name)),
    }
}

fn starting_line(env_id: &str, name: &str) -> String {
    env_chooser::notice(env_id, name, EnvState::Starting)
        .map_or_else(|| format!("Starting {name}"), |notice| notice.text)
}

impl Page {
    /// The page over `envs` (rail order): connected ones wait for their status ([`Page::connected`] names them).
    pub fn open(envs: &[EnvInfo]) -> Page {
        Page {
            sections: envs
                .iter()
                .map(|env| Section {
                    env: env.id.clone(),
                    label: env.label.clone(),
                    home: env.home.clone(),
                    note: None,
                    body: body_for(env),
                    versions: HarnessVersions::default(),
                })
                .collect(),
            ..Page::default()
        }
    }

    pub fn sections(&self) -> &[Section] {
        &self.sections
    }

    /// The environments that are read when the page opens: every connected one, in order.
    pub fn connected(&self) -> Vec<String> {
        self.sections
            .iter()
            .filter(|s| !matches!(s.body, Body::Stopped(_) | Body::Starting(_)))
            .map(|s| s.env.clone())
            .collect()
    }

    /// What the last "Set up all" did ([`Run::summary`]), while that is shown.
    pub fn summary(&self) -> Option<&str> {
        self.summary.as_deref()
    }

    /// Whether the summary shown goes by itself ([`Run::all_done`]); one to act on stays.
    pub fn summary_passes(&self) -> bool {
        self.passes && self.summary.is_some()
    }

    pub fn drop_summary(&mut self) {
        self.summary = None;
    }

    /// Whether `Set up all` has something to do now, or is at it; it is not shown otherwise.
    pub fn offers_all(&self) -> bool {
        self.running
            || self.sections.iter().any(|section| match &section.body {
                Body::Rows(rows) => section.note != Some(OLDER_CORE) && rows.iter().any(Row::incomplete),
                _ => false,
            })
    }

    /// The harnesses `Update agents` updates now, by environment and key.
    fn updatable(&self) -> Vec<(String, String)> {
        let rows = self.sections.iter().flat_map(|section| {
            let rows = section.updatable();
            rows.map(|row| (section.env.clone(), row.key.clone()))
        });
        rows.collect()
    }

    /// Whether `Update agents` is shown: there is something to update, or at it.
    pub fn offers_updates(&self) -> bool {
        self.updates_run() || self.sections.iter().any(|section| section.updatable().next().is_some())
    }

    /// Whether every update there is was asked for already.
    pub fn updates_run(&self) -> bool {
        self.sections.iter().any(|section| section.versions.updates())
            && self.sections.iter().all(|section| section.updatable().next().is_none())
    }

    /// What the connection of `env` knows of its harnesses' versions now.
    pub fn set_versions(&mut self, env: &str, versions: &HarnessVersions) {
        self.keeping_focus(|page| {
            if let Some(section) = page.section_mut(env) {
                section.versions.clone_from(versions);
                section.keep_failures();
            }
        });
    }

    /// Whether a "Set up all" runs.
    pub fn running(&self) -> bool {
        self.running
    }

    /// A "Set up all" started (`None`), or ended.
    pub fn ran(&mut self, ended: Option<&Run>) {
        self.keeping_focus(|page| {
            page.running = ended.is_none();
            page.summary = ended.map(Run::summary);
            page.passes = ended.is_some_and(Run::all_done);
        });
    }

    fn section_mut(&mut self, env: &str) -> Option<&mut Section> {
        self.sections.iter_mut().find(|s| s.env == env)
    }

    /// The keyboard stops: the close button, those of the sections in their order, then the footer's.
    pub fn stops(&self) -> Vec<Stop> {
        let mut stops = vec![Stop::Close];
        for section in &self.sections {
            let env = section.env.clone();
            match &section.body {
                Body::Rows(rows) => {
                    for row in rows {
                        let at = || (env.clone(), row.key.clone());
                        let (env, key) = at();
                        let held = self
                            .held
                            .as_ref()
                            .is_some_and(|held| *held == (env.clone(), key.clone()));
                        stops.push(match row.action {
                            Some(_) if !held => Stop::Action { env, key },
                            _ => Stop::Row { env, key },
                        });
                        let shown = section.shown(&row.key).unwrap_or_default();
                        if shown.update_to.is_some() || shown.waits || shown.progress.is_some() {
                            let (env, key) = at();
                            stops.push(Stop::Update { env, key });
                        }
                        if shown.command.is_some() {
                            let (env, key) = at();
                            stops.push(Stop::Copy { env, key });
                        }
                    }
                }
                Body::Stopped(_) => stops.push(Stop::Notice { env }),
                Body::Loading | Body::Failed(_) | Body::Starting(_) => {}
            }
        }
        if self.offers_updates() {
            stops.push(Stop::UpdateAll);
        }
        if self.offers_all() {
            stops.push(Stop::InstallAll);
        }
        stops
    }

    /// The focused stop; `None` while the page has none.
    pub fn focused(&self) -> Option<Stop> {
        self.stops().into_iter().nth(self.focus)
    }

    /// Moves the focus to `stop` (a click); false when it is not a stop now.
    pub fn focus_on(&mut self, stop: &Stop) -> bool {
        let held = self.held.take();
        match self.stops().iter().position(|s| s == stop) {
            Some(at) => {
                self.focus = at;
                self.moved = true;
                true
            }
            None => {
                self.held = held;
                false
            }
        }
    }

    /// Whether `stop` is a row's `Remove`.
    fn removes(&self, stop: &Stop) -> bool {
        let Stop::Action { env, key } = stop else { return false };
        let section = self.sections.iter().find(|section| section.env == *env);
        let rows = section.map(|section| &section.body);
        matches!(rows, Some(Body::Rows(rows)) if rows.iter().any(|row| row.key == *key && row.action == Some(Action::Remove)))
    }

    /// The next (`forward`) or previous stop, wrapping.
    pub fn step(&mut self, forward: bool) {
        // As many as with a row that is held: that is one stop too.
        let count = self.stops().len();
        self.held = None;
        self.moved = true;
        self.focus = if forward {
            (self.focus + 1) % count
        } else {
            (self.focus + count - 1) % count
        };
    }

    /// Runs `f`, which may change the stops; the focus stays on the same stop when it still exists, else in
    /// its row, else on the stop at the same position (the last one at most). It never comes to stand on a `Remove` by that:
    /// what set a row up or updated it is over then, and the next Enter would undo it. The row itself has it until he moves on.
    fn keeping_focus(&mut self, f: impl FnOnce(&mut Page)) {
        let was = self.focused();
        let removed = was.as_ref().is_some_and(|stop| self.removes(stop));
        f(self);
        if !self.moved {
            self.focus = 0;
            return;
        }
        let stops = self.stops();
        self.focus = was
            .as_ref()
            .and_then(|was| {
                let same = stops.iter().position(|s| s == was);
                same.or_else(|| stops.iter().position(|s| s.row().is_some() && s.row() == was.row()))
            })
            .unwrap_or_else(|| self.focus.min(stops.len().saturating_sub(1)));
        let now = &stops[self.focus];
        let chosen = removed && was.as_ref() == Some(now);
        if !chosen && self.removes(now) {
            self.held = now.row().map(|(env, key)| (env.to_owned(), key.to_owned()));
        }
    }

    /// `call` of `env` answered with `status`: every harness found there, but from an older core (`skill_only`) only the
    /// rows the call names. The rows it wrote stop being busy and lose their error; another row keeps an action still
    /// in flight, and an error stays while its state does.
    pub fn answered(&mut self, env: &str, status: &SetupStatus, skill_only: bool, call: &SetupCall) {
        self.keeping_focus(|page| {
            let Some(section) = page.section_mut(env) else { return };
            if matches!(section.body, Body::Stopped(_) | Body::Starting(_)) {
                return;
            }
            section.note = match (skill_only, status.hooks_off) {
                (true, _) => Some(OLDER_CORE),
                (false, true) => Some(HOOKS_OFF),
                (false, false) => None,
            };
            let mut old = match std::mem::replace(&mut section.body, Body::Loading) {
                Body::Rows(rows) => rows,
                _ => Vec::new(),
            };
            let mut rows: Vec<Row> = Vec::new();
            for reply in &status.harnesses {
                let mut new = row_of(reply);
                if let Some(at) = old.iter().position(|row| row.key == new.key) {
                    let was = old[at].clone();
                    let wrote = call.writes(&new.key);
                    new.busy = was.busy && !wrote;
                    new.error = was.error.filter(|_| !wrote && was.state == new.state);
                    if skill_only {
                        old[at] = new;
                        continue;
                    }
                }
                rows.push(new);
            }
            if skill_only {
                old.extend(rows);
                rows = old;
            }
            section.body = Body::Rows(rows);
            section.keep_failures();
        });
    }

    /// `call` to `env` was refused or never answered: a section without rows shows `message`; one with rows keeps
    /// them, and the rows the call would have written stop being busy with `message` on them.
    pub fn failed(&mut self, env: &str, call: &SetupCall, message: &str) {
        self.keeping_focus(|page| {
            let Some(section) = page.section_mut(env) else { return };
            match &mut section.body {
                Body::Rows(rows) => {
                    for row in rows.iter_mut().filter(|row| call.writes(&row.key)) {
                        row.busy = false;
                        row.error = Some(message.to_owned());
                    }
                }
                Body::Loading | Body::Failed(_) => section.body = Body::Failed(message.to_owned()),
                Body::Stopped(_) | Body::Starting(_) => {}
            }
        });
    }

    /// What the section of `env` tells of the setup is void: its rows offer nothing until its next status.
    pub fn void(&mut self, env: &str) {
        self.keeping_focus(|page| {
            if let Some(Body::Rows(rows)) = page.section_mut(env).map(|section| &mut section.body) {
                for row in rows {
                    (row.action, row.busy) = (None, false);
                }
            }
        });
    }

    /// The rail's environments changed: sections follow them. A section that became connected waits for its
    /// status again; the environments to read are returned.
    pub fn sync(&mut self, envs: &[EnvInfo]) -> Vec<String> {
        let mut read = Vec::new();
        self.keeping_focus(|page| {
            let mut sections = Vec::with_capacity(envs.len());
            for env in envs {
                let kept = page
                    .sections
                    .iter()
                    .position(|s| s.env == env.id)
                    .map(|at| page.sections.remove(at));
                let (body, note, versions) = match (kept, env.state) {
                    (Some(old), EnvState::Connected) if !matches!(old.body, Body::Stopped(_) | Body::Starting(_)) => {
                        (old.body, old.note, old.versions)
                    }
                    (_, EnvState::Connected) => {
                        read.push(env.id.clone());
                        (Body::Loading, None, HarnessVersions::default())
                    }
                    _ => (body_for(env), None, HarnessVersions::default()),
                };
                sections.push(Section {
                    env: env.id.clone(),
                    label: env.label.clone(),
                    home: env.home.clone(),
                    note,
                    body,
                    versions,
                });
            }
            page.sections = sections;
        });
        read
    }

    /// What activating `stop` asks for. An action sends once: its row is busy until the answer. Nothing for a
    /// stop that is not there, a row without an action, a row already busy or being updated, or a "Set up all" already
    /// running. Whatever starts something takes the last summary away.
    pub fn activate(&mut self, stop: &Stop) -> Option<Command> {
        let command = self.command(stop)?;
        if !matches!(command, Command::Copy(_)) {
            self.drop_summary();
        }
        Some(command)
    }

    fn command(&mut self, stop: &Stop) -> Option<Command> {
        match stop {
            Stop::Close => Some(Command::Close),
            Stop::Notice { env } => {
                let section = self.sections.iter().find(|s| s.env == *env)?;
                matches!(section.body, Body::Stopped(_)).then(|| Command::Start(env.clone()))
            }
            Stop::Row { .. } => None,
            Stop::InstallAll => (!self.running && self.offers_all()).then_some(Command::InstallAll),
            Stop::UpdateAll => Some(self.updatable())
                .filter(|rows| !rows.is_empty())
                .map(Command::Update),
            Stop::Update { env, key } => {
                let section = self.sections.iter().find(|s| s.env == *env)?;
                let shown = section.shown(key)?;
                if shown.waits || shown.sessions > 0 {
                    return Some(Command::Sessions {
                        env: env.clone(),
                        key: key.clone(),
                        update: !shown.waits,
                    });
                }
                let row = section.updatable().find(|row| row.key == *key)?;
                (!row.busy).then(|| Command::Update(vec![(env.clone(), key.clone())]))
            }
            Stop::Copy { env, key } => {
                let section = self.sections.iter().find(|s| s.env == *env)?;
                section.shown(key)?.command.map(Command::Copy)
            }
            Stop::Action { env, key } => {
                let section = self.section_mut(env)?;
                if section.shown(key).is_some_and(|shown| shown.progress.is_some()) {
                    return None;
                }
                let Body::Rows(rows) = &mut section.body else {
                    return None;
                };
                let row = rows.iter_mut().find(|r| r.key == *key)?;
                let action = row.action.filter(|_| !row.busy)?;
                row.busy = true;
                row.error = None;
                Some(Command::Send {
                    env: env.clone(),
                    key: key.clone(),
                    action,
                })
            }
        }
    }

    /// [`Page::activate`] on the focused stop.
    pub fn activate_focused(&mut self) -> Option<Command> {
        let stop = self.focused()?;
        self.activate(&stop)
    }
}

fn row_of(reply: &SetupRow) -> Row {
    Row {
        key: reply.harness.clone(),
        name: reply.name.clone(),
        state: reply.state,
        action: reply.action.and_then(Action::of),
        note: reply.note.clone(),
        paths: reply.paths.clone(),
        busy: false,
        error: None,
    }
}

#[cfg(test)]
#[path = "skills_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "skills_server_tests.rs"]
mod server_tests;
