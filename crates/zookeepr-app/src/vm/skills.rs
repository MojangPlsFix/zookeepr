//! The Agent skills page model (M3.U12, D47; AC-PANEL-34..39, AC-SKILL-18).
//!
//! One section per rail environment, in rail order. A connected environment lists its two targets from
//! `skill.status`: Claude Code (`~/.claude/skills`) and Codex / Pi / omp (`~/.agents/skills`), each with the
//! status of its stub and at most one action: Not installed → Install, Update available → Update, Installed →
//! Remove, Modified by you → none (a file the user changed is never overwritten or deleted). A stopped distro
//! shows only the line `Start <distro> to manage skills`, which opens the start confirmation: nothing is sent to
//! it and no distro boots before that is confirmed (D37). The keyboard visits every action, every row without an
//! action and every stopped-environment line, in section order, and wraps ([`Page::step`]).
//!
//! The model decides; `ui/skills.rs` paints it and `ui/root/skills.rs` sends what [`Page::activate`] asks for.

use zookeepr_proto::skill::{SkillRow, SkillState, SkillStatus, SkillTarget};

use crate::vm::env_chooser;
use crate::vm::keymap::{Chord, Key};
use crate::vm::rail::EnvState;
use crate::vm::tabs::Harness;

/// `copy.skills_title`: the page heading.
pub const TITLE: &str = "Agent skills";
/// `copy.skills_about`: the line under it.
pub const ABOUT: &str = "Lets agents run zookeepr commands: worktrees, terminals, agents.";

/// `copy.skills_statuses`, in [`SkillState`] order of declaration.
pub fn status_label(state: SkillState) -> &'static str {
    match state {
        SkillState::NotInstalled => "Not installed",
        SkillState::Installed => "Installed",
        SkillState::UpdateAvailable => "Update available",
        SkillState::Modified => "Modified by you",
        SkillState::Unknown => "Unknown",
    }
}

/// `copy.skills_target_claude` and `copy.skills_target_agents`.
pub fn target_label(target: SkillTarget) -> &'static str {
    match target {
        SkillTarget::Claude => "Claude Code",
        SkillTarget::Agents => "Codex, Pi, omp",
        SkillTarget::Unknown => "Other",
    }
}

/// The harnesses that read the target's skill root (the row's icons).
pub fn target_harnesses(target: SkillTarget) -> &'static [Harness] {
    match target {
        SkillTarget::Claude => &[Harness::Claude],
        SkillTarget::Agents => &[Harness::Codex, Harness::Pi, Harness::Omp],
        SkillTarget::Unknown => &[],
    }
}

/// The stub's directory as the page shows it: `path` (the `SKILL.md` file, in the environment's own spelling)
/// without the file name and with the environment's `home` written `~`.
pub fn display_path(path: &str, home: &str) -> String {
    let dir = match path.rfind(['/', '\\']) {
        Some(at) if path[at + 1..].eq_ignore_ascii_case("SKILL.md") => &path[..=at],
        _ => path,
    };
    let home = home.trim_end_matches(['/', '\\']);
    match dir.strip_prefix(home) {
        Some(rest) if !home.is_empty() && (rest.starts_with('/') || rest.starts_with('\\')) => format!("~{rest}"),
        _ => dir.to_owned(),
    }
}

/// The target as ids spell it (`skills.row:<env>:claude`).
pub fn target_key(target: SkillTarget) -> &'static str {
    match target {
        SkillTarget::Claude => "claude",
        SkillTarget::Agents => "agents",
        SkillTarget::Unknown => "unknown",
    }
}

/// `copy.skills_start_env` for environment `env_id` (`Start Arch to manage skills`).
pub fn start_line(env_id: &str) -> String {
    format!("Start {} to manage skills", env_chooser::env_name(env_id))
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
            Action::Install => "Install",
            Action::Update => "Update",
            Action::Remove => "Remove",
        }
    }
}

/// The action a row in `state` offers; `None` for a file the user modified (never written, never removed).
pub fn action_for(state: SkillState) -> Option<Action> {
    match state {
        SkillState::NotInstalled => Some(Action::Install),
        SkillState::UpdateAvailable => Some(Action::Update),
        SkillState::Installed => Some(Action::Remove),
        SkillState::Modified | SkillState::Unknown => None,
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

/// One target's row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub target: SkillTarget,
    /// The stub's path in the environment, `~/…` as the daemon reports it.
    pub path: String,
    pub state: SkillState,
    /// Its action was sent and has no answer yet: a second activation sends nothing.
    pub busy: bool,
    /// Why its last action was refused, shown on the row until the row changes or is tried again.
    pub error: Option<String>,
}

impl Row {
    /// The action the row offers now.
    pub fn action(&self) -> Option<Action> {
        action_for(self.state)
    }
}

/// What a section shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Body {
    /// Connected, `skill.status` not answered yet.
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
    pub body: Body,
}

/// A keyboard stop, and what a click or Enter on it means.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stop {
    /// A row's action button: `skills.row.action:<env>:<target>`.
    Action { env: String, target: SkillTarget },
    /// A row without an action (Modified by you): `skills.row:<env>:<target>`.
    Row { env: String, target: SkillTarget },
    /// A stopped environment's line: `skills.notice:<env>`.
    Notice { env: String },
}

impl Stop {
    pub fn id(&self) -> String {
        match self {
            Stop::Action { env, target } => format!("skills.row.action:{env}:{}", target_key(*target)),
            Stop::Row { env, target } => format!("skills.row:{env}:{}", target_key(*target)),
            Stop::Notice { env } => format!("skills.notice:{env}"),
        }
    }
}

/// What the root does after an activation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// `skill.install {target}` (Install and Update) or `skill.remove {target}` (Remove) to `env`'s daemon.
    Send {
        env: String,
        target: SkillTarget,
        action: Action,
    },
    /// Ask to start the stopped distro `env` (the palette confirmation).
    Start(String),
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
    /// The user moved the focus: until then it stays on the first stop, whichever section's answer arrives first.
    moved: bool,
}

fn body_for(env: &EnvInfo) -> Body {
    match env.state {
        EnvState::Connected => Body::Loading,
        EnvState::Stopped => Body::Stopped(start_line(&env.id)),
        EnvState::Starting => Body::Starting(starting_line(&env.id)),
    }
}

fn starting_line(env_id: &str) -> String {
    env_chooser::notice(env_id, EnvState::Starting).map_or_else(
        || format!("Starting {}", env_chooser::env_name(env_id)),
        |notice| notice.text,
    )
}

impl Page {
    /// The page over `envs` (rail order): connected ones wait for their `skill.status`
    /// ([`Page::connected`] names them).
    pub fn open(envs: &[EnvInfo]) -> Page {
        Page {
            sections: envs
                .iter()
                .map(|env| Section {
                    env: env.id.clone(),
                    label: env.label.clone(),
                    home: env.home.clone(),
                    body: body_for(env),
                })
                .collect(),
            focus: 0,
            moved: false,
        }
    }

    pub fn sections(&self) -> &[Section] {
        &self.sections
    }

    /// The environments that get a `skill.status` when the page opens: every connected one, in order.
    pub fn connected(&self) -> Vec<String> {
        self.sections
            .iter()
            .filter(|s| !matches!(s.body, Body::Stopped(_) | Body::Starting(_)))
            .map(|s| s.env.clone())
            .collect()
    }

    fn section_mut(&mut self, env: &str) -> Option<&mut Section> {
        self.sections.iter_mut().find(|s| s.env == env)
    }

    /// The keyboard stops in section order.
    pub fn stops(&self) -> Vec<Stop> {
        let mut stops = Vec::new();
        for section in &self.sections {
            let env = section.env.clone();
            match &section.body {
                Body::Rows(rows) => stops.extend(rows.iter().map(|row| {
                    let env = env.clone();
                    let target = row.target;
                    if row.action().is_some() {
                        Stop::Action { env, target }
                    } else {
                        Stop::Row { env, target }
                    }
                })),
                Body::Stopped(_) => stops.push(Stop::Notice { env }),
                Body::Loading | Body::Failed(_) | Body::Starting(_) => {}
            }
        }
        stops
    }

    /// The focused stop; `None` while the page has none.
    pub fn focused(&self) -> Option<Stop> {
        self.stops().into_iter().nth(self.focus)
    }

    /// Moves the focus to `stop` (a click); false when it is not a stop now.
    pub fn focus_on(&mut self, stop: &Stop) -> bool {
        match self.stops().iter().position(|s| s == stop) {
            Some(at) => {
                self.focus = at;
                self.moved = true;
                true
            }
            None => false,
        }
    }

    /// The next (`forward`) or previous stop, wrapping.
    pub fn step(&mut self, forward: bool) {
        let count = self.stops().len();
        if count == 0 {
            return;
        }
        self.moved = true;
        self.focus = if forward {
            (self.focus + 1) % count
        } else {
            (self.focus + count - 1) % count
        };
    }

    /// Runs `f`, which may change the stops; the focus stays on the same stop when it still exists, else on the
    /// stop at the same position (the last one at most).
    fn keeping_focus(&mut self, f: impl FnOnce(&mut Page)) {
        let was = self.focused();
        f(self);
        if !self.moved {
            self.focus = 0;
            return;
        }
        let stops = self.stops();
        self.focus = was
            .and_then(|was| stops.iter().position(|s| *s == was))
            .unwrap_or_else(|| self.focus.min(stops.len().saturating_sub(1)));
    }

    /// `skill.status` / `skill.install` / `skill.remove` of `env` answered: the rows of its targets take the new
    /// state (the first answer of a section lists the targets it names, claude first). `wrote` is the target of
    /// the install or remove that was answered (`None` for a status read): only its row stops being busy and
    /// loses its error; another row keeps an action still in flight, and an error stays while its state does.
    pub fn answered(&mut self, env: &str, status: &SkillStatus, wrote: Option<SkillTarget>) {
        self.keeping_focus(|page| {
            let Some(section) = page.section_mut(env) else { return };
            if matches!(section.body, Body::Stopped(_) | Body::Starting(_)) {
                return;
            }
            let Body::Rows(rows) = &mut section.body else {
                section.body = Body::Rows(known_targets(status).map(row_of).collect());
                sort_rows(&mut section.body);
                return;
            };
            for reply in known_targets(status) {
                match rows.iter_mut().find(|r| r.target == reply.target) {
                    Some(row) => {
                        let mut new = row_of(reply);
                        let wrote = wrote == Some(reply.target);
                        new.busy = row.busy && !wrote;
                        new.error = row.error.take().filter(|_| !wrote && row.state == new.state);
                        *row = new;
                    }
                    None => rows.push(row_of(reply)),
                }
            }
            sort_rows(&mut section.body);
        });
    }

    /// A request to `env` was refused or never answered: a section without rows shows `message`; one with rows
    /// keeps them, and the write of `target` (none for a status read) stops being busy with `message` on its row.
    pub fn failed(&mut self, env: &str, target: Option<SkillTarget>, message: &str) {
        self.keeping_focus(|page| {
            let Some(section) = page.section_mut(env) else { return };
            match &mut section.body {
                Body::Rows(rows) => {
                    for row in rows.iter_mut().filter(|r| Some(r.target) == target) {
                        row.busy = false;
                        row.error = Some(message.to_owned());
                    }
                }
                Body::Loading | Body::Failed(_) => section.body = Body::Failed(message.to_owned()),
                Body::Stopped(_) | Body::Starting(_) => {}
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
                let body = match (kept, env.state) {
                    (Some(old), EnvState::Connected) if !matches!(old.body, Body::Stopped(_) | Body::Starting(_)) => {
                        old.body
                    }
                    (_, EnvState::Connected) => {
                        read.push(env.id.clone());
                        Body::Loading
                    }
                    _ => body_for(env),
                };
                sections.push(Section {
                    env: env.id.clone(),
                    label: env.label.clone(),
                    home: env.home.clone(),
                    body,
                });
            }
            page.sections = sections;
        });
        read
    }

    /// What activating `stop` asks for. An action sends once: its row is busy until the answer. Nothing for a
    /// stop that is not there, a row without an action or a row already busy.
    pub fn activate(&mut self, stop: &Stop) -> Option<Command> {
        match stop {
            Stop::Notice { env } => {
                let section = self.sections.iter().find(|s| s.env == *env)?;
                matches!(section.body, Body::Stopped(_)).then(|| Command::Start(env.clone()))
            }
            Stop::Row { .. } => None,
            Stop::Action { env, target } => {
                let section = self.section_mut(env)?;
                let Body::Rows(rows) = &mut section.body else {
                    return None;
                };
                let row = rows.iter_mut().find(|r| r.target == *target)?;
                let action = row.action().filter(|_| !row.busy)?;
                row.busy = true;
                row.error = None;
                Some(Command::Send {
                    env: env.clone(),
                    target: *target,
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

/// The rows of the targets this build knows; a newer core's other targets are left out.
fn known_targets(status: &SkillStatus) -> impl Iterator<Item = &SkillRow> {
    status.targets.iter().filter(|row| row.target != SkillTarget::Unknown)
}

fn row_of(reply: &SkillRow) -> Row {
    Row {
        target: reply.target,
        path: reply.path.clone(),
        state: reply.state,
        busy: false,
        error: None,
    }
}

/// Claude Code first, then Codex / Pi / omp (the order of [`SkillTarget::ALL`]).
fn sort_rows(body: &mut Body) {
    if let Body::Rows(rows) = body {
        rows.sort_by_key(|r| SkillTarget::ALL.iter().position(|t| *t == r.target));
    }
}

#[cfg(test)]
#[path = "skills_tests.rs"]
mod tests;
