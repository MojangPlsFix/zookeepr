//! The `zookeepr <noun> <verb>` grammar (D44, PLAN §Command table) and its mapping to wire requests. Pure: a
//! parsed command and the caller's cwd become a [`Plan`]; relative paths resolve against that cwd because the
//! daemon runs elsewhere. Argument errors are clap's and exit 2 before any socket is touched.
//!
//! `core serve` and `core connect` never reach this grammar (`main.rs` hands them to the daemon and the
//! bridge); `core status|stop|restart` use the management envelope client. `usage report-claude` is not part of
//! the public grammar.

use std::path::Path;

use clap::builder::{PossibleValue, PossibleValuesParser};
use clap::{ArgGroup, Args, Parser, Subcommand, ValueEnum};
use serde_json::{Map, Value, json};
use zookeepr_proto::agent::AGENT_RESTART;
use zookeepr_proto::clone::{CloneStart, PROJECT_CLONE, PROJECT_CLONE_CANCEL};
use zookeepr_proto::closed::{TERMINAL_CLOSED, TERMINAL_REOPEN};
use zookeepr_proto::model::{Choice, Icon, parse_icon};
use zookeepr_proto::msg::TERMINAL_NEW;
use zookeepr_proto::terminal::{TERMINAL_SEND_KEY, TERMINAL_UPDATE, TERMINAL_WAIT};
use zookeepr_proto::update::{AGENT_UPDATE, AGENT_VERSIONS, UpdateParams, VersionsParams};
use zookeepr_proto::workspace::{
    PROJECT_ADD, PROJECT_LIST, PROJECT_REMOVE, PROJECT_UPDATE, ProjectAdd, ProjectRemove, WORKTREE_UPDATE,
};

use super::config::{self, ConfigCmd};
use super::env::{self, EnvCmd};
use super::files::{self, ChangesCmd, FilesCmd, Hunks, Show};
use crate::agent::harness;
use crate::core::info::VERSION;
use crate::ipc::client::{CoreCmd, Then};

/// The default `agent wait --timeout`, in seconds: under Claude's 2-min Bash default (PLAN §Command table).
pub const WAIT_TIMEOUT_S: u64 = 110;

/// The most lines `terminal read` / `agent output` return.
pub const MAX_LINES: u32 = 2000;

#[derive(Debug, Parser)]
#[command(
    name = "zookeepr",
    version = VERSION,
    about = "Control zookeepr's projects, worktrees, terminals and agents from the command line.",
    long_about = "Control zookeepr's projects, worktrees, terminals and agents from the command line.\n\n\
        Every command prints one JSON envelope on stdout: {\"ok\":true,\"result\":…} or \
        {\"ok\":false,\"error\":{\"code\",\"message\",\"hint\"?}}.\n\
        Exit codes: 0 ok, 1 command error, 2 usage error, 3 transport error.",
    disable_help_subcommand = true
)]
pub struct Cli {
    #[command(subcommand)]
    pub noun: Noun,
}

#[derive(Debug, Subcommand)]
pub enum Noun {
    /// The core, the caller's terminal context and recent long operations.
    Status,
    /// Projects: add, clone, list, remove, rename.
    #[command(subcommand)]
    Project(ProjectCmd),
    /// Worktrees of a project.
    #[command(subcommand)]
    Worktree(WorktreeCmd),
    /// Manual worktree groups.
    #[command(subcommand)]
    Group(GroupCmd),
    /// Terminal tabs.
    #[command(subcommand)]
    Terminal(TerminalCmd),
    /// Coding agents running in terminals.
    #[command(subcommand)]
    Agent(AgentCmd),
    /// The files of a worktree: list a folder, find a file, show one in the app.
    #[command(subcommand)]
    Files(FilesCmd),
    /// What changed in a worktree: list it, read the lines, stage whole files, show it in the app.
    #[command(subcommand)]
    Changes(ChangesCmd),
    /// The environments of the app: this computer, WSL distros, and servers over SSH.
    #[command(subcommand)]
    Env(EnvCmd),
    /// The app's settings: the keys of config.toml. Some are the user's alone to change.
    #[command(subcommand)]
    Config(ConfigCmd),
    /// zookeepr's own updates; installing one is the user's click in the app.
    #[command(subcommand)]
    Update(UpdateCmd),
    /// Show a notification tagged with the calling terminal.
    Notify {
        text: String,
        #[arg(long)]
        title: Option<String>,
    },
    /// Print the agent guide; `install` and `remove` manage the skill stub.
    Skill {
        #[command(subcommand)]
        cmd: Option<SkillCmd>,
    },
    /// The core, which keeps the terminals: status, stop, restart.
    #[command(subcommand)]
    Core(CoreVerb),
    /// The errors of the core and the app here, with the log around each. Nothing is ever sent.
    Errors {
        /// Print the JSON envelope instead of text.
        #[arg(long)]
        json: bool,
        /// Empty the list.
        #[arg(long)]
        clear: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum ProjectCmd {
    /// Add a git repository (a path inside it, or inside a linked worktree, adds its main checkout) or, with
    /// --folder, a plain folder. Where git is missing or too old, every directory is added as a folder: `waits_for` in the
    /// answer says what it needs to become a git project by itself.
    Add {
        path: String,
        #[arg(long)]
        name: Option<String>,
        /// Add a plain folder rather than a git repository.
        #[arg(long)]
        folder: bool,
        /// Show the project in the app.
        #[arg(long)]
        focus: bool,
    },
    /// Clone a Git repository and add it; waits until it is done, however long that takes. The answer is that of `add`, with
    /// `cloned`: false when a checkout of it was there already.
    Clone {
        /// https://…, ssh://…, git@host:owner/repo or github.com/owner/repo, without a password or token.
        address: String,
        /// The folder it becomes, not there yet or empty. Without it a folder of the repository's name in the current one, as
        /// `git clone` does.
        path: Option<String>,
        /// Show the project in the app.
        #[arg(long)]
        focus: bool,
    },
    /// Stop a clone; `status` lists its op.
    CloneCancel { op: String },
    /// List projects in user order.
    List,
    /// Remove a project from the list; nothing on disk changes.
    Remove {
        project: String,
        #[arg(long)]
        force: bool,
    },
    /// Move a project to another place.
    Move {
        project: String,
        /// The place from the top, 0 first.
        order: u32,
    },
    /// Change a project's name in the list, its icon or colour.
    #[command(group(ArgGroup::new("change").args(["name", "icon", "color"]).required(true).multiple(true)))]
    Rename {
        project: String,
        name: Option<String>,
        #[command(flatten)]
        style: Style,
    },
}

/// `--icon` / `--color` (`none` clears).
#[derive(Debug, Args)]
pub struct Style {
    #[arg(long)]
    pub icon: Option<String>,
    #[arg(long)]
    pub color: Option<String>,
}

#[derive(Debug, Subcommand)]
pub enum WorktreeCmd {
    /// List worktrees.
    List {
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        refresh: bool,
    },
    /// The caller's worktree.
    Current,
    /// Create (or reuse) a worktree.
    Create {
        name: String,
        #[arg(long)]
        project: Option<String>,
        #[arg(long, conflicts_with = "existing")]
        branch: Option<String>,
        #[arg(long)]
        existing: Option<String>,
        #[arg(long, conflicts_with = "existing")]
        from: Option<String>,
        #[arg(long, value_parser = harness_keys())]
        agent: Option<String>,
        #[arg(long, requires = "agent")]
        prompt: Option<String>,
        #[arg(long)]
        focus: bool,
    },
    /// Change a worktree's name in the list, its icon or colour; its branch and folder keep theirs.
    #[command(group(ArgGroup::new("change").args(["name", "icon", "color"]).required(true).multiple(true)))]
    Rename {
        worktree: String,
        name: Option<String>,
        #[command(flatten)]
        style: Style,
    },
    /// Move a worktree to a group, or give it another place in its project.
    #[command(group(ArgGroup::new("to").args(["group", "order"]).required(true)))]
    Move {
        worktree: String,
        #[arg(long)]
        group: Option<String>,
        /// The place among the project's worktrees; 0 is always the main checkout.
        #[arg(long)]
        order: Option<u32>,
    },
    /// Remove a worktree; refuses a dirty one, or one with an agent that works or waits for the user, without --force.
    Remove {
        worktree: String,
        #[arg(long)]
        force: bool,
        #[arg(long)]
        delete_branch: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum UpdateCmd {
    /// Ask for the newest release now; nothing is installed.
    Check,
}

#[derive(Debug, Subcommand)]
pub enum GroupCmd {
    /// Create a group.
    Create {
        name: String,
        #[arg(long)]
        project: Option<String>,
        #[command(flatten)]
        style: Style,
    },
    /// Change a group's name, icon or colour.
    #[command(group(ArgGroup::new("change").args(["name", "icon", "color"]).required(true).multiple(true)))]
    Rename {
        group: String,
        name: Option<String>,
        #[arg(long)]
        project: Option<String>,
        #[command(flatten)]
        style: Style,
    },
    /// Remove a group; its worktrees become unassigned.
    Remove {
        group: String,
        #[arg(long)]
        project: Option<String>,
    },
}

/// Where a new terminal or agent runs.
#[derive(Debug, Args)]
pub struct Place {
    #[arg(long, conflicts_with = "cwd")]
    pub worktree: Option<String>,
    #[arg(long)]
    pub cwd: Option<String>,
}

/// `--project P | --worktree W`.
#[derive(Debug, Args)]
pub struct Scope {
    #[arg(long, conflicts_with = "worktree")]
    pub project: Option<String>,
    #[arg(long)]
    pub worktree: Option<String>,
}

#[derive(Debug, Args)]
pub struct SendArgs {
    pub terminal: String,
    pub text: String,
    /// Do not press Enter after the text.
    #[arg(long)]
    pub no_enter: bool,
    /// Send at once: even to an agent that waits for the user, or while the user has an unfinished line there.
    #[arg(long)]
    pub force: bool,
}

#[derive(Debug, Subcommand)]
pub enum TerminalCmd {
    /// Open a terminal (a shell unless a command follows `--`).
    New {
        #[command(flatten)]
        place: Place,
        /// Run one of the user's own programs, the [[programs]] of config.toml, by its name.
        #[arg(long, conflicts_with = "argv")]
        program: Option<String>,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        focus: bool,
        #[arg(last = true)]
        argv: Vec<String>,
    },
    /// List terminals in tab order.
    List {
        #[command(flatten)]
        scope: Scope,
    },
    /// Type text into a terminal (bracketed paste), then Enter.
    Send(SendArgs),
    /// Press keys in a terminal, as the program there reads them: ctrl+c, esc, up, enter, shift+tab, f5, y.
    SendKey {
        terminal: String,
        #[arg(required = true)]
        keys: Vec<String>,
        /// Press them even in an agent that waits for the user, or Enter into a line the user has not finished.
        #[arg(long)]
        force: bool,
    },
    /// Wait until the command running in a terminal ends, or until a text appears in it.
    Wait {
        terminal: String,
        /// Wait for this text: on the screen already, or in the output from now on.
        #[arg(long = "for", value_name = "TEXT")]
        text: Option<String>,
        /// Seconds before returning `timed_out:true` (at most 600).
        #[arg(long, default_value_t = WAIT_TIMEOUT_S)]
        timeout: u64,
    },
    /// Read a terminal's screen and recent scrollback.
    Read {
        terminal: String,
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..=i64::from(MAX_LINES)))]
        lines: Option<u32>,
    },
    /// Change a tab's name, its icon or colour; an empty name brings the program's title back.
    #[command(group(ArgGroup::new("change").args(["name", "icon", "color"]).required(true).multiple(true)))]
    Rename {
        terminal: String,
        name: Option<String>,
        #[command(flatten)]
        style: Style,
    },
    /// Pin a tab: it stands on top of the app's list of agents, whatever runs in it.
    Pin { terminal: String },
    /// Take the pin of a tab away.
    Unpin { terminal: String },
    /// Move a tab to another place among the tabs of its worktree, or to another worktree. What runs in it goes on, in the
    /// folder it is in.
    Move {
        terminal: String,
        /// The place from the left, 0 first.
        #[arg(required_unless_present = "worktree")]
        order: Option<u32>,
        /// The worktree it moves to, behind its tabs.
        #[arg(long)]
        worktree: Option<String>,
    },
    /// Close a terminal and end what runs in it. What was started there with setsid or tmux goes on, and with nohup
    /// where the program keeps to it (Node programs do not); on Windows nothing does.
    Close {
        terminal: String,
        #[arg(long)]
        force: bool,
    },
    /// List the closed tabs that can be opened again, the last closed first.
    Closed,
    /// Open a closed tab again: an agent with its conversation, a shell in its folder.
    Reopen {
        /// The id `terminal closed` lists; without one, the last closed tab.
        terminal: Option<String>,
        #[arg(long)]
        focus: bool,
    },
}

/// The values of a harness argument: the harness table's keys. One that is no longer supported is not listed, and the
/// core's answer to it says so.
fn harness_keys() -> PossibleValuesParser {
    let listed = harness::supported().map(|harness| PossibleValue::new(harness.key()));
    let retired = harness::retired().map(|mark| PossibleValue::new(mark.key).hide(true));
    PossibleValuesParser::new(listed.chain(retired))
}

/// Displayed agent states.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum AgentState {
    Working,
    Blocked,
    Done,
    Idle,
}

/// `agent wait --until` (one mode).
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Until {
    TurnEnd,
}

#[derive(Debug, Subcommand)]
pub enum AgentCmd {
    /// Start an agent harness in a new terminal.
    Spawn {
        #[arg(value_parser = harness_keys())]
        harness: String,
        #[command(flatten)]
        place: Place,
        #[arg(long, conflicts_with_all = ["worktree", "cwd"])]
        project: Option<String>,
        #[arg(long, conflicts_with = "prompt_file")]
        prompt: Option<String>,
        #[arg(long)]
        prompt_file: Option<String>,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        focus: bool,
        /// No notification when the agent is done; one that waits for the user or failed still notifies.
        #[arg(long)]
        quiet: bool,
        #[arg(last = true)]
        extra: Vec<String>,
    },
    /// List agents.
    List {
        #[command(flatten)]
        scope: Scope,
        #[arg(long, value_enum)]
        state: Option<AgentState>,
    },
    /// Type text into an agent, then Enter.
    Send(SendArgs),
    /// Read an agent's screen.
    Output {
        terminal: String,
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..=i64::from(MAX_LINES)))]
        lines: Option<u32>,
    },
    /// Wait until one of the agents ends its turn.
    Wait {
        #[arg(required = true)]
        terminals: Vec<String>,
        #[arg(long, value_enum, default_value = "turn-end")]
        until: Until,
        /// Seconds before returning `timed_out:true` (at most 600).
        #[arg(long, default_value_t = WAIT_TIMEOUT_S)]
        timeout: u64,
    },
    /// Show the installed agents' versions, or update them with their own updaters (all of them with --all).
    Update {
        #[arg(value_parser = harness_keys(), conflicts_with = "all")]
        harnesses: Vec<String>,
        /// Update every installed agent that has a newer version.
        #[arg(long)]
        all: bool,
        /// Change nothing: show the installed and the newest version. Also what it does without arguments.
        #[arg(long)]
        check: bool,
    },
    /// End an agent and start it again in the same conversation (after an update, or for new skills).
    Restart {
        terminal: String,
        /// Also while it works or waits for an answer.
        #[arg(long)]
        force: bool,
    },
    /// Resume a stopped agent, or every one with --all.
    #[command(group(ArgGroup::new("which").args(["terminal", "all"]).required(true)))]
    Resume {
        terminal: Option<String>,
        #[arg(long)]
        all: bool,
    },
}

/// Skill targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Target {
    Claude,
    Agents,
}

#[derive(Debug, Subcommand)]
pub enum SkillCmd {
    /// Install or update the agent skill.
    Install {
        #[arg(long, value_enum)]
        target: Option<Target>,
    },
    /// Remove the agent skill.
    Remove {
        #[arg(long, value_enum)]
        target: Option<Target>,
    },
}

#[derive(Debug, Subcommand)]
pub enum CoreVerb {
    /// The core's status; `{"running":false}` when none runs (never starts one).
    Status,
    /// Stop the core and every terminal; the next start brings them back as after a reboot. Where systemd runs for the user,
    /// what was started there with nohup, setsid or tmux ends too. The answer names the agents and programs that ended and do
    /// not come back.
    Stop {
        /// Stop it also from inside one of its own terminals, which ends with it.
        #[arg(long)]
        force: bool,
        /// End everything for good: the next start resumes nothing by itself.
        #[arg(long)]
        no_resume: bool,
        /// For the script that takes zookeepr off a server: nothing comes back, and the connected apps are told so.
        #[arg(long, hide = true)]
        removed: bool,
    },
    /// Restart the core with this build; its terminals keep running.
    Restart {
        /// Refuse with `busy` while terminals or work are live.
        #[arg(long)]
        if_idle: bool,
    },
}

/// One wire request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call {
    pub method: &'static str,
    pub params: Value,
}

/// What a command does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Plan {
    /// One request over a `cli` connection, autostarting the daemon for an unmanaged caller.
    Wire(Call),
    /// `terminal new --program`: `ask` for its command, then `new` with it.
    Program { ask: Call, new: Call },
    /// `changes show`: `changes.list`, then `changes.diff` of what was asked for.
    Show(Show),
    /// `changes stage|unstage --hunk`: `changes.diff`, then `changes.stage` of those blocks of it.
    Hunks(Hunks),
    /// A management-envelope command; never autostarts.
    Core(CoreCmd),
    /// `core stop`: the management command, refused without `force` inside a terminal of the core it stops.
    Stop { force: bool, then: Then },
    /// `errors`: this environment's kept errors, read from its files; no daemon is started.
    Errors { json: bool, clear: bool },
    /// `skill`: the guide as plain text, from this binary; no daemon, socket or layout is touched.
    Guide,
}

/// `path` as an absolute path in the caller's environment; a relative one joins `cwd` without its `.` segments.
pub fn absolute(cwd: &Path, path: &str) -> String {
    if Path::new(path).is_absolute() {
        path.to_owned()
    } else {
        cwd.join(path)
            .components()
            .collect::<std::path::PathBuf>()
            .to_string_lossy()
            .into_owned()
    }
}

/// An object of the present fields only.
fn fields<const N: usize>(pairs: [(&str, Option<Value>); N]) -> Value {
    let map: Map<String, Value> = pairs
        .into_iter()
        .filter_map(|(key, value)| value.map(|v| (key.to_owned(), v)))
        .collect();
    Value::Object(map)
}

fn text(value: Option<String>) -> Option<Value> {
    value.map(Value::String)
}

/// An `--icon`: an image path resolves against `cwd`; a glyph, a codepoint, `none` and anything invalid go as
/// written (the daemon validates).
pub(super) fn icon_path(raw: String, cwd: &Path) -> String {
    match parse_icon(&raw) {
        Ok(Choice::Set(Icon::Image(_))) => absolute(cwd, &raw),
        _ => raw,
    }
}

fn icon(value: Option<String>, cwd: &Path) -> Option<Value> {
    text(value.map(|raw| icon_path(raw, cwd)))
}

fn wire(method: &'static str, params: Value) -> Plan {
    Plan::Wire(Call { method, params })
}

pub(super) fn to_value<T: serde::Serialize>(params: &T) -> Value {
    serde_json::to_value(params).unwrap_or(Value::Null)
}

/// The value clap shows for a value enum.
fn choice<T: ValueEnum>(value: T) -> Option<Value> {
    value
        .to_possible_value()
        .map(|v| Value::String(v.get_name().to_owned()))
}

/// The request (or management command) for `noun`; relative paths resolve against `cwd`.
pub fn plan(noun: Noun, cwd: &Path) -> Plan {
    match noun {
        Noun::Status => wire("status", json!({})),
        Noun::Project(cmd) => project(cmd, cwd),
        Noun::Worktree(cmd) => worktree(cmd, cwd),
        Noun::Group(cmd) => group(cmd, cwd),
        Noun::Terminal(cmd) => terminal(cmd, cwd),
        Noun::Agent(cmd) => agent(cmd, cwd),
        Noun::Files(cmd) => files::files(cmd),
        Noun::Changes(cmd) => files::changes(cmd),
        Noun::Env(cmd) => env::plan(cmd, cwd),
        Noun::Config(cmd) => config::plan(cmd),
        Noun::Update(UpdateCmd::Check) => env::update_check(),
        Noun::Notify { text: body, title } => wire(
            "notify",
            fields([("title", text(title)), ("body", Some(Value::String(body)))]),
        ),
        Noun::Skill { cmd: None } => Plan::Guide,
        Noun::Skill {
            cmd: Some(SkillCmd::Install { target }),
        } => wire("skill.install", fields([("target", target.and_then(choice))])),
        Noun::Skill {
            cmd: Some(SkillCmd::Remove { target }),
        } => wire("skill.remove", fields([("target", target.and_then(choice))])),
        Noun::Errors { json, clear } => Plan::Errors { json, clear },
        Noun::Core(CoreVerb::Status) => Plan::Core(CoreCmd::Status),
        Noun::Core(CoreVerb::Stop {
            force,
            no_resume,
            removed,
        }) => Plan::Stop {
            force,
            then: match (removed, no_resume) {
                (true, _) => Then::Removed,
                (false, true) => Then::Nothing,
                (false, false) => Then::Resume,
            },
        },
        Noun::Core(CoreVerb::Restart { if_idle }) => Plan::Core(CoreCmd::Restart { if_idle }),
    }
}

fn project(cmd: ProjectCmd, cwd: &Path) -> Plan {
    match cmd {
        ProjectCmd::Add {
            path,
            name,
            folder,
            focus,
        } => wire(
            PROJECT_ADD,
            to_value(&ProjectAdd {
                path: absolute(cwd, &path),
                name,
                folder,
                focus,
            }),
        ),
        ProjectCmd::Clone { address, path, focus } => {
            let into = path.is_none();
            let path = absolute(cwd, path.as_deref().unwrap_or("."));
            wire(
                PROJECT_CLONE,
                to_value(&CloneStart {
                    address,
                    path,
                    into,
                    focus,
                }),
            )
        }
        ProjectCmd::CloneCancel { op } => wire(PROJECT_CLONE_CANCEL, json!({"op": op})),
        ProjectCmd::List => wire(PROJECT_LIST, json!({})),
        ProjectCmd::Remove { project, force } => wire(PROJECT_REMOVE, to_value(&ProjectRemove { id: project, force })),
        ProjectCmd::Move { project, order } => wire(PROJECT_UPDATE, json!({"id": project, "order": order})),
        ProjectCmd::Rename { project, name, style } => rename("project.rename", project, ("name", name), style, cwd),
    }
}

/// A new name, as the method calls it, icon and colour for `id`.
fn rename(
    method: &'static str,
    id: String,
    (key, name): (&'static str, Option<String>),
    style: Style,
    cwd: &Path,
) -> Plan {
    wire(
        method,
        fields([
            ("id", Some(Value::String(id))),
            (key, text(name)),
            ("icon", icon(style.icon, cwd)),
            ("color", text(style.color)),
        ]),
    )
}

fn worktree(cmd: WorktreeCmd, cwd: &Path) -> Plan {
    match cmd {
        WorktreeCmd::List { project, refresh } => wire(
            "worktree.list",
            fields([("project", text(project)), ("refresh", Some(Value::Bool(refresh)))]),
        ),
        WorktreeCmd::Current => wire("worktree.current", json!({})),
        WorktreeCmd::Create {
            name,
            project,
            branch,
            existing,
            from,
            agent,
            prompt,
            focus,
        } => wire(
            "worktree.create",
            fields([
                ("name", Some(Value::String(name))),
                ("project", text(project)),
                ("branch", text(branch)),
                ("existing", text(existing)),
                ("from", text(from)),
                ("agent", text(agent)),
                ("prompt", text(prompt)),
                ("focus", Some(Value::Bool(focus))),
            ]),
        ),
        WorktreeCmd::Rename { worktree, name, style } => {
            rename("worktree.rename", worktree, ("name", name), style, cwd)
        }
        WorktreeCmd::Move {
            worktree,
            group: Some(group),
            ..
        } => wire("worktree.move", json!({"id": worktree, "group": group})),
        WorktreeCmd::Move { worktree, order, .. } => wire(WORKTREE_UPDATE, json!({"id": worktree, "order": order})),
        WorktreeCmd::Remove {
            worktree,
            force,
            delete_branch,
        } => wire(
            "worktree.remove",
            json!({"id": worktree, "force": force, "stop_busy": force, "delete_branch": delete_branch}),
        ),
    }
}

fn group(cmd: GroupCmd, cwd: &Path) -> Plan {
    match cmd {
        GroupCmd::Create { name, project, style } => wire(
            "group.create",
            fields([
                ("name", Some(Value::String(name))),
                ("project", text(project)),
                ("icon", icon(style.icon, cwd)),
                ("color", text(style.color)),
            ]),
        ),
        GroupCmd::Rename {
            group,
            name,
            project,
            style,
        } => wire(
            "group.rename",
            fields([
                ("group", Some(Value::String(group))),
                ("name", text(name)),
                ("project", text(project)),
                ("icon", icon(style.icon, cwd)),
                ("color", text(style.color)),
            ]),
        ),
        GroupCmd::Remove { group, project } => wire(
            "group.remove",
            fields([("group", Some(Value::String(group))), ("project", text(project))]),
        ),
    }
}

fn place(place: Place, cwd: &Path) -> [(&'static str, Option<Value>); 2] {
    [
        ("worktree", text(place.worktree)),
        ("cwd", text(place.cwd.map(|dir| absolute(cwd, &dir)))),
    ]
}

fn scope(scope: Scope) -> [(&'static str, Option<Value>); 2] {
    [("project", text(scope.project)), ("worktree", text(scope.worktree))]
}

fn send(method: &'static str, send: SendArgs) -> Plan {
    wire(
        method,
        json!({"id": send.terminal, "text": send.text, "enter": !send.no_enter, "force": send.force}),
    )
}

fn read(method: &'static str, terminal: String, lines: Option<u32>) -> Plan {
    wire(
        method,
        fields([("id", Some(Value::String(terminal))), ("lines", lines.map(Value::from))]),
    )
}

fn terminal(cmd: TerminalCmd, cwd: &Path) -> Plan {
    match cmd {
        TerminalCmd::New {
            place: at,
            program,
            title,
            focus,
            argv,
        } => {
            let [worktree, dir] = place(at, cwd);
            let new = Call {
                method: TERMINAL_NEW,
                params: fields([
                    worktree,
                    dir,
                    ("title", text(title)),
                    ("argv", (!argv.is_empty()).then(|| json!(argv))),
                    ("focus", Some(Value::Bool(focus))),
                ]),
            };
            match program {
                Some(name) => Plan::Program {
                    ask: env::program(name),
                    new,
                },
                None => Plan::Wire(new),
            }
        }
        TerminalCmd::List { scope: within } => wire("terminal.list", fields(scope(within))),
        TerminalCmd::Send(args) => send("terminal.send", args),
        TerminalCmd::SendKey { terminal, keys, force } => {
            wire(TERMINAL_SEND_KEY, json!({"id": terminal, "keys": keys, "force": force}))
        }
        TerminalCmd::Wait {
            terminal,
            text: wanted,
            timeout,
        } => wire(
            TERMINAL_WAIT,
            fields([
                ("id", Some(Value::String(terminal))),
                ("text", text(wanted)),
                ("timeout_s", Some(Value::from(timeout))),
            ]),
        ),
        TerminalCmd::Read { terminal, lines } => read("terminal.read", terminal, lines),
        TerminalCmd::Rename { terminal, name, style } => rename(TERMINAL_UPDATE, terminal, ("title", name), style, cwd),
        TerminalCmd::Pin { terminal } => wire(TERMINAL_UPDATE, json!({"id": terminal, "pinned": true})),
        TerminalCmd::Unpin { terminal } => wire(TERMINAL_UPDATE, json!({"id": terminal, "pinned": false})),
        TerminalCmd::Move {
            terminal,
            order,
            worktree,
        } => wire(
            TERMINAL_UPDATE,
            fields([
                ("id", Some(json!(terminal))),
                ("worktree", text(worktree)),
                ("order", order.map(Value::from)),
            ]),
        ),
        TerminalCmd::Close { terminal, force } => wire("terminal.close", json!({"id": terminal, "force": force})),
        TerminalCmd::Closed => wire(TERMINAL_CLOSED, json!({})),
        TerminalCmd::Reopen { terminal, focus } => wire(
            TERMINAL_REOPEN,
            fields([("id", text(terminal)), ("focus", Some(Value::Bool(focus)))]),
        ),
    }
}

fn agent(cmd: AgentCmd, cwd: &Path) -> Plan {
    match cmd {
        AgentCmd::Spawn {
            harness,
            place: at,
            project,
            prompt,
            prompt_file,
            title,
            focus,
            quiet,
            extra,
        } => {
            let [worktree, dir] = place(at, cwd);
            wire(
                "agent.spawn",
                fields([
                    ("harness", text(Some(harness))),
                    worktree,
                    dir,
                    ("project", text(project)),
                    ("prompt", text(prompt)),
                    ("prompt_file", text(prompt_file.map(|file| absolute(cwd, &file)))),
                    ("title", text(title)),
                    ("focus", Some(Value::Bool(focus))),
                    ("quiet", quiet.then_some(Value::Bool(true))),
                    ("extra", (!extra.is_empty()).then(|| json!(extra))),
                ]),
            )
        }
        AgentCmd::List { scope: within, state } => {
            let [project, worktree] = scope(within);
            wire(
                "agent.list",
                fields([project, worktree, ("state", state.and_then(choice))]),
            )
        }
        AgentCmd::Send(args) => send("agent.send", args),
        AgentCmd::Output { terminal, lines } => read("agent.output", terminal, lines),
        AgentCmd::Wait {
            terminals,
            until,
            timeout,
        } => wire(
            "agent.wait",
            fields([
                ("ids", Some(json!(terminals))),
                ("until", choice(until)),
                ("timeout_s", Some(Value::from(timeout))),
            ]),
        ),
        AgentCmd::Update { harnesses, all, check } if check || (harnesses.is_empty() && !all) => {
            wire(AGENT_VERSIONS, to_value(&VersionsParams { harnesses }))
        }
        AgentCmd::Update { harnesses, all, .. } => wire(AGENT_UPDATE, to_value(&UpdateParams { harnesses, all })),
        AgentCmd::Restart { terminal, force } => wire(AGENT_RESTART, json!({"id": terminal, "force": force})),
        AgentCmd::Resume { terminal: Some(id), .. } => wire("terminal.resume", json!({"id": id})),
        AgentCmd::Resume { terminal: None, .. } => wire("core.resume_all", json!({})),
    }
}

#[cfg(test)]
#[path = "args_tests.rs"]
mod tests;
