//! The built-in harness table (M3.A3, D40, PLAN §Harness table). Everything zookeepr knows about one harness is its
//! [`Spec`], in its own file under `harness/`. Lifecycle, IPC and UI code asks a [`Harness`] for the fact it needs
//! and never compares it with a named one (`ci/test-policy.py` rule `harness-names`); adding one is the
//! `zk-add-harness` skill, which also says how one is retired: its [`Spec::retired`], then its row in [`gone`]. Code,
//! not config: resume argv comes only from here (D41). Session ids are lowercase
//! UUIDv4 where zookeepr picks them. The table's argv never carries a permission-bypass flag; only the options a user
//! typed himself come back with his hand-typed agent ([`Spec::options`]).

use crate::term::look::Composer;
use crate::term::own_marks::Zones;
use std::path::{Path, PathBuf};

use zookeepr_proto::error::ErrorBody;
use zookeepr_proto::handshake::HarnessDescriptor;
use zookeepr_proto::skill::SkillTarget;
use zookeepr_proto::variables::{Named, Place, Variables};

use super::hooks::Roots;
use super::options::Arg;
use super::update::version::Release;

mod claude;
mod codex;
mod copilot;
mod gone;
mod omp;
mod opencode;
mod pi;
#[cfg(any(feature = "test-hooks", test))]
mod test_harness;

/// Declares [`Harness`] and [`TABLE`] from one row per harness.
macro_rules! table {
    ($($(#[$only:meta])? $harness:ident = $spec:path,)+) => {
        /// An agent harness of the table. Code beside this module gets only supported ones ([`supported`]).
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum Harness {
            $($(#[$only])? $harness,)+
        }

        /// Every row, in the new-tab chooser's order, retired ones too.
        const TABLE: [Harness; [$($(#[$only])? (),)+].len()] = [$($(#[$only])? Harness::$harness,)+];

        impl Harness {
            /// All that is known about it.
            pub const fn spec(self) -> &'static Spec {
                match self {
                    $($(#[$only])? Harness::$harness => &$spec,)+
                }
            }
        }
    };
}

table! {
    Claude = claude::SPEC,
    Codex = codex::SPEC,
    Omp = omp::SPEC,
    Pi = pi::SPEC,
    OpenCode = opencode::SPEC,
    Copilot = copilot::SPEC,
    // The extra harness that proves the seam, played by `zk-fake-harness`: in no release build. Unit tests have it as a
    // retired one.
    #[cfg(any(feature = "test-hooks", test))]
    Test = test_harness::SPEC,
}

/// The harnesses zookeepr offers, starts and resumes, in the new-tab chooser's order.
pub fn supported() -> impl DoubleEndedIterator<Item = Harness> + Clone {
    TABLE.into_iter().filter(|harness| !harness.retired())
}

/// What is known of a harness whether zookeepr supports it or not: enough to name it and to take out what zookeepr
/// wrote for it.
#[derive(Clone, Copy)]
pub struct Mark {
    pub key: &'static str,
    pub name: &'static str,
    pub hook: Option<(Hook, HookDir)>,
    pub skill: SkillTarget,
}

/// One mark per key.
impl PartialEq for Mark {
    fn eq(&self, other: &Mark) -> bool {
        self.key == other.key
    }
}

impl Eq for Mark {}

impl std::fmt::Debug for Mark {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.key)
    }
}

/// Every harness zookeepr knows or knew: a removal goes over these.
pub fn marks() -> impl Iterator<Item = Mark> + Clone {
    TABLE.into_iter().map(Harness::mark).chain(gone::GONE.iter().copied())
}

/// The marks of the harnesses zookeepr no longer supports.
pub fn retired() -> impl Iterator<Item = Mark> + Clone {
    marks().filter(|mark| Harness::from_key(mark.key).is_none())
}

/// The mark of a wire key.
pub fn mark(key: &str) -> Option<Mark> {
    marks().find(|mark| mark.key == key)
}

/// The display name of the harness `key`; the key of one this build never knew.
pub fn name_of(key: &str) -> &str {
    mark(key).map_or(key, |mark| mark.name)
}

/// What a user reads of the harness `key` that this build does not support: one of [`retired`], or one that only another
/// release knows.
pub fn no_longer(key: &str) -> String {
    format!("zookeepr no longer supports {}", name_of(key))
}

/// Where the session id of an agent terminal comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionId {
    /// zookeepr picks it at launch.
    Launch,
    /// The resume command the harness reports over OSC 7577 ([`crate::resume::program::codex_thread`]'s form).
    ResumeCommand,
    /// Its session hook alone reports it, once there is a session.
    Hook,
}

/// What a lost agent terminal with no stored session id comes back as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unrecorded {
    /// Nothing: every launch has an id, so the record is damaged.
    Invalid,
    /// A new session.
    Fresh,
    /// The latest session of its worktree, a guess (D40).
    Latest,
}

/// How a harness's session hook is installed (D41, [`super::hooks`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hook {
    /// A `SessionStart` handler in `settings.json`; on Windows it runs with `"shell": "powershell"`.
    SettingsJson,
    /// A `SessionStart` handler in `hooks.json`, run only once `config.toml` trusts it; on Windows its command is
    /// encoded ([`super::hooks::codex`]).
    TrustedHooksJson,
    /// zookeepr's extension file in the extension dir.
    Extension,
    /// zookeepr's own file in the folder of hooks ([`super::hooks::ext::HOOKS_FILE`]).
    HooksFile,
    /// zookeepr's plugin in a folder of its own, listed in `tui.jsonc` ([`super::hooks::plugin`]).
    TuiPlugin,
}

/// The config dir a harness's hook goes to, among the roots; `None` when this instance keeps none there.
pub type HookDir = fn(&Roots) -> Option<&Path>;

/// Where a harness keeps the transcript of a session.
#[derive(Clone, Copy, Debug)]
pub struct Transcript {
    /// The config dir it is kept under.
    pub dir: fn(&Roots) -> &Path,
    /// The file of session `id` of the agent started in `cwd`, under `dir`; `None` when zookeepr cannot tell.
    pub file: fn(dir: &Path, cwd: &str, id: &str) -> Option<PathBuf>,
    /// The options a new session may be started with and still be empty, and whether each takes a value
    /// ([`super::launch::empty_start`]): none that names a session, gives a prompt or takes any number of values.
    pub plain_flags: &'static [(&'static str, bool)],
}

/// What a harness's updates depend on.
#[derive(Clone, Copy, Debug, Default)]
pub struct Setup<'a> {
    /// The program's file with every link resolved (Windows: the entry script behind an npm shim).
    pub file: &'a str,
    /// The installed version, when it could be read.
    pub version: Option<&'a Release>,
    /// The text of [`Updates::settings`]' file, when it is there.
    pub settings: Option<&'a str>,
}

impl Setup<'_> {
    /// Whether an npm-style package manager installed it: its updater then takes the version from the npm registry.
    pub fn from_npm(&self) -> bool {
        self.file.split(['/', '\\']).any(|part| part == "node_modules")
    }
}

/// Where the newest version is published: a fixed HTTPS address that answers with the version as text, or as the
/// string `field` of a JSON object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Published {
    pub url: &'static str,
    pub field: Option<&'static str>,
}

/// How a harness is updated (User decisions 2026-12-22; sources in `docs/research/agents.md` §Updates).
#[derive(Clone, Copy, Debug)]
pub struct Updates {
    /// The source its own updater takes the version from, so nothing is offered that the updater does not install.
    pub source: fn(&Setup<'_>) -> Published,
    /// The harness's settings file, when [`Updates::source`] depends on it (a release channel). Only read.
    pub settings: Option<fn(&Roots) -> PathBuf>,
    /// Its updater's arguments.
    pub argv: &'static [&'static str],
}

/// Everything zookeepr knows about one harness: plain data and functions. How it takes a pasted image is in each
/// file's doc: every one takes the file's path, so the app pastes a path for any program (DECISIONS "Image paste
/// per harness").
#[derive(Clone, Copy, Debug)]
pub struct Spec {
    /// The wire and CLI key, also the program looked up on `PATH`.
    pub key: &'static str,
    /// How its composer looks ([`crate::term::look`]), tried with the real program; `None`: not known.
    pub composer: Option<Composer>,
    /// The prompt marks it writes around its messages by itself.
    pub zones: Option<Zones>,
    /// The display name.
    pub name: &'static str,
    /// The OSC 7501 `app` values it reports.
    pub app_ids: &'static [&'static str],
    /// The first version that reports OSC 7501 (research/agents.md §2), itself or through its hook: one for each major
    /// version line, oldest first.
    pub min_versions: &'static [Version],
    /// Whether it reports `done` at the end of a turn, so that `idle` after `working` is an interrupted one. Otherwise
    /// `idle` is its only word for the end, and counts as a result.
    pub reports_done: bool,
    /// The arguments that begin `start`, before the user's arguments and the prompt.
    pub launch: fn(Start<'_>, &Options<'_>) -> Vec<String>,
    /// The arguments that give a new session its prompt, after the user's ([`operand_prompt`]). No prompt may be read as
    /// an option; what else it may be read as is refused by [`super::prompt::check_text`].
    pub prompt: fn(&str) -> Vec<String>,
    /// The arguments that resume a hand-typed session, by its id or (with [`Spec::resumes_by_path`]) its file.
    pub resume: fn(&str) -> Vec<String>,
    /// Whether a hand-typed session resumes from its session file too, not only from its id.
    pub resumes_by_path: bool,
    /// The options a hand-typed agent comes back with (those that are safe to repeat) and the ones whose values are
    /// only stepped over ([`super::options`]; sources in `docs/research/agents.md` §Options). Every other option is left
    /// out.
    pub options: &'static [(&'static str, Arg)],
    /// The npm packages that install it, to know it run by `node` or `bun`.
    pub packages: &'static [&'static str],
    /// The version its `--version` names, where another program has its name: `None` of it is that one, which is not offered
    /// ([`super::own_sys`]).
    pub own_version: Option<fn(&str) -> Option<Release>>,
    /// Where the session id of its agent terminals comes from.
    pub session_id: SessionId,
    /// Whether its session ids are UUIDs, not any plain word.
    pub uuid_sessions: bool,
    /// What a lost agent terminal with no stored session id comes back as.
    pub unrecorded: Unrecorded,
    /// Where its transcript is, in a directory per project of which it searches all: a session whose file is in none has
    /// nothing to resume, so it starts fresh. `None`: it
    /// opens or creates the id itself, or zookeepr cannot tell.
    pub transcript: Option<Transcript>,
    /// The variables that move the folder it keeps its settings, its login or its conversations in ([`folders`]): the names in
    /// its own code (research/agents.md §Folders).
    pub folder_vars: &'static [&'static str],
    /// Its session hook: how it is installed and where; `None`: it needs none.
    pub hook: Option<(Hook, HookDir)>,
    /// The skill root it reads ([`crate::skill`]); harnesses that name the same one share the file.
    pub skill: SkillTarget,
    /// The folder under the home its own installer puts the program into, when it is none of
    /// [`super::launch::INSTALL_DIRS`].
    pub install_dir: Option<&'static str>,
    /// Whether its parser takes a short option's value in the same word (`-sread-only`).
    pub joined_values: bool,
    /// The variable a hook inherits that names the session of the harness process around it.
    pub parent_session_env: Option<&'static str>,
    /// Whether it takes zookeepr's statusline through `--settings` (D48).
    pub statusline: bool,
    /// Whether it may run a shared daemon that `--no-daemon` leaves out, when its `--help` lists it (M3.A5).
    pub shared_daemon: bool,
    /// The subcommands (and aliases) a whole operand still names after `--`.
    pub operand_commands: &'static [&'static str],
    /// The first characters that make its prompt something else than text: Pi attaches `@…` as a file even after `--`, Codex
    /// and Copilot run `!…` in a shell without a question. In the others both are text (tried, `docs/research/agents.md` §2f).
    pub prompt_signs: &'static [char],
    /// What makes a message typed into its composer a command that it runs without a question, by its beginning; a space
    /// stands for any blank (tried, `docs/research/agents.md` §2f).
    pub shell_signs: &'static [&'static str],
    /// What it skips in front of one.
    pub shell_skips: fn(char) -> bool,
    /// Its version check and updater; `None`: neither is offered. The installed version is the first `x.y.z` its
    /// `--version` prints.
    pub updates: Option<Updates>,
    /// zookeepr no longer supports it: it is neither offered nor started, its sessions do not resume, and a core's start
    /// takes its hook out. A later release deletes the entry and keeps its mark in [`gone`].
    pub retired: bool,
}

/// Of the user's own `variables` for `place`, those that move a folder of some harness ([`Spec::folder_vars`]) or the home
/// itself, by the name of the table: what a program in a terminal there finds its conversations by.
pub fn folders(variables: &Variables, place: &Place, home: &str, windows: bool) -> Named {
    let given = variables.given(place, home, windows);
    given
        .filter_map(|(name, value)| Some((folder_var(name, windows)?.to_owned(), value)))
        .collect()
}

/// `name` as the table writes it, when it moves such a folder.
pub fn folder_var(name: &str, windows: bool) -> Option<&'static str> {
    let home = if windows { "USERPROFILE" } else { "HOME" };
    let every = supported().flat_map(|harness| harness.spec().folder_vars.iter().copied());
    every
        .chain([home])
        .find(|var| *var == name || windows && var.eq_ignore_ascii_case(name))
}

/// The prompt as an operand after `--`, so none is read as an option, nor as a Codex or omp subcommand (clap and omp
/// match no subcommand after it).
fn operand_prompt(prompt: &str) -> Vec<String> {
    words(&["--", prompt])
}

impl Harness {
    /// The wire and CLI key, also the program name.
    pub fn key(self) -> &'static str {
        self.spec().key
    }

    /// The display name.
    pub fn name(self) -> &'static str {
        self.spec().name
    }

    /// The supported harness of a wire key.
    pub fn from_key(key: &str) -> Option<Harness> {
        supported().find(|h| h.key() == key)
    }

    /// The supported harness a request names, or why there is none.
    pub fn named(key: &str) -> Result<Harness, ErrorBody> {
        Harness::from_key(key).ok_or_else(|| {
            ErrorBody::bad_request(match mark(key) {
                Some(_) => no_longer(key),
                None => format!("unknown harness {key}"),
            })
        })
    }

    /// [`Spec::retired`]; `test-hooks` builds retire more with `ZOOKEEPR_TEST_RETIRED=<key>[,<key>…]`.
    fn retired(self) -> bool {
        #[cfg(feature = "test-hooks")]
        {
            static MORE: std::sync::LazyLock<String> =
                std::sync::LazyLock::new(|| std::env::var("ZOOKEEPR_TEST_RETIRED").unwrap_or_default());
            if MORE.split(',').any(|key| key == self.key()) {
                return true;
            }
        }
        self.spec().retired
    }

    /// What stays known of it once it is no longer supported.
    pub fn mark(self) -> Mark {
        let spec = self.spec();
        Mark {
            key: spec.key,
            name: spec.name,
            hook: spec.hook,
            skill: spec.skill,
        }
    }

    /// The executable looked up on `PATH`.
    pub fn program(self) -> &'static str {
        self.key()
    }

    /// Whether it would run the message `text` instead of reading it.
    pub fn runs(self, text: &str) -> bool {
        let spec = self.spec();
        let text = text.trim_start_matches(spec.shell_skips);
        spec.shell_signs.iter().any(|sign| match sign.strip_suffix(' ') {
            Some(sign) => text
                .strip_prefix(sign)
                .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_whitespace() || c.is_ascii_control())),
            None => text.starts_with(sign),
        })
    }

    /// Whether the process name `name` is this harness's own program (`claude`, `codex.exe`).
    pub fn is_program(self, name: &str) -> bool {
        let name = name.to_ascii_lowercase();
        name.strip_suffix(".exe").unwrap_or(&name) == self.program()
    }

    /// The OSC 7501 `app` values this harness reports.
    pub fn app_ids(self) -> &'static [&'static str] {
        self.spec().app_ids
    }

    /// The harness behind an OSC 7501 `app` value; any other value is a generic program.
    pub fn from_app(app: &str) -> Option<Harness> {
        supported().find(|h| h.app_ids().contains(&app))
    }

    /// The first version that reports a status, of the major version line `major` belongs to ([`Spec::min_versions`]).
    pub fn min_version(self, major: u32) -> Version {
        let lines = self.spec().min_versions;
        let line = lines.iter().rev().find(|first| first.0 <= major);
        *line.unwrap_or(&lines[0])
    }

    /// [`Spec::operand_commands`].
    pub fn operand_commands(self) -> &'static [&'static str] {
        self.spec().operand_commands
    }

    /// Whether zookeepr picks a new session's id ([`Spec::session_id`]).
    pub fn owns_session_id(self) -> bool {
        self.spec().session_id == SessionId::Launch
    }

    /// [`Spec::resumes_by_path`].
    pub fn resumes_by_path(self) -> bool {
        self.spec().resumes_by_path
    }

    /// [`Spec::unrecorded`].
    pub fn unrecorded(self) -> Unrecorded {
        self.spec().unrecorded
    }

    /// Whether a session whose transcript is gone has nothing to resume ([`Spec::transcript`]).
    pub fn missing_transcript_is_fresh(self) -> bool {
        self.spec().transcript.is_some()
    }
}

/// Whether the process name `name` is a daemon that a harness starts for all its sessions (`omp daemon`; Codex, whose
/// daemon has the program's own name).
pub fn is_shared_daemon(name: &str) -> bool {
    let (key, role) = name.split_once(' ').unwrap_or((name, ""));
    Harness::from_key(key).is_some_and(|harness| !role.is_empty() || harness.spec().shared_daemon)
}

/// Whether an agent of the harness `key` comes back with its latest session when none is known
/// ([`Unrecorded::Latest`]).
pub fn resumes_latest(key: &str) -> bool {
    Harness::from_key(key).is_some_and(|harness| harness.unrecorded() == Unrecorded::Latest)
}

/// Whether an agent of the harness `key` gets its session id from its own resume report ([`Spec::session_id`]).
pub fn captures_session(key: &str) -> bool {
    Harness::from_key(key).is_some_and(|harness| harness.spec().session_id == SessionId::ResumeCommand)
}

/// Whether the program that reports as `app` says `done` after a turn ([`Spec::reports_done`]); one the table does not know
/// is taken by its word.
pub fn reports_done(app: Option<&str>) -> bool {
    let harness = app.and_then(Harness::from_app);
    harness.is_none_or(|harness| harness.spec().reports_done)
}

/// A hand-typed agent's session, as its hook or extension reported it (D41, User decisions 2026-12-19).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionRef<'a> {
    Id(&'a str),
    /// The session file ([`Spec::resumes_by_path`]).
    Path(&'a str),
}

/// The argv (program first) that resumes hand-typed `harness`'s `session` (D41: the resume argv comes only from this
/// table). `None` for a path of a harness that resumes by id only.
pub fn typed_argv(harness: Harness, session: SessionRef<'_>) -> Option<Vec<String>> {
    match session {
        SessionRef::Path(_) if !harness.resumes_by_path() => None,
        SessionRef::Id(value) | SessionRef::Path(value) => Some(reported_argv(harness, value)),
    }
}

/// The argv (program first) that resumes the session `harness` reported as `session`, its id or its file.
pub fn reported_argv(harness: Harness, session: &str) -> Vec<String> {
    let mut argv = vec![harness.program().to_owned()];
    argv.extend((harness.spec().resume)(session));
    argv
}

/// A `major.minor.patch` version.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub u32, pub u32, pub u32);

/// How a session starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start<'a> {
    /// A new session with zookeepr's id (none where the harness picks it) and an optional initial prompt.
    New {
        session: Option<&'a str>,
        prompt: Option<&'a str>,
    },
    /// Resume the session with this id.
    Resume(&'a str),
    /// Resume the latest session in the cwd (unknown id, [`Unrecorded::Latest`]).
    Continue,
}

/// Launch options from settings and the spawn request.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options<'a> {
    /// Add `--no-daemon` (M3.A5, [`Spec::shared_daemon`]).
    pub codex_no_daemon: bool,
    /// The `--settings` value (M4 statusline injection, [`Spec::statusline`]), re-applied on resume.
    pub settings: Option<&'a str>,
    /// User arguments after `--`, kept for resume.
    pub extra: &'a [String],
}

/// The harness argv (program first) for `start`.
pub fn argv(harness: Harness, start: Start<'_>, opts: &Options<'_>) -> Vec<String> {
    let mut argv = vec![harness.program().to_owned()];
    argv.extend((harness.spec().launch)(start, opts));
    argv.extend(opts.extra.iter().cloned());
    if let Start::New {
        prompt: Some(prompt), ..
    } = start
    {
        argv.extend((harness.spec().prompt)(prompt));
    }
    argv
}

/// Owned arguments.
fn words(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

/// The launch of a harness that opens or creates the id given with `--session-id` (omp, Pi, Copilot).
fn session_id_launch(start: Start<'_>, _: &Options<'_>) -> Vec<String> {
    match start {
        Start::New { session, .. } => session.map_or_else(Vec::new, |id| words(&["--session-id", id])),
        Start::Resume(id) => words(&["--session-id", id]),
        Start::Continue => words(&["--continue"]),
    }
}

/// A lowercase UUIDv4 from 16 random bytes: version nibble 4, variant `10`.
pub fn uuid_v4(mut bytes: [u8; 16]) -> String {
    // `+` over the cleared bits: `|` and `^` would be equivalent there.
    bytes[6] = 0x40 + (bytes[6] & 0x0f);
    bytes[8] = 0x80 + (bytes[8] & 0x3f);
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

/// The transcript file of session `id` of `harness` started in `cwd`, under its config dir `dir`
/// ([`Spec::transcript`]); `None` when zookeepr cannot tell.
pub fn session_file(harness: Harness, dir: &Path, cwd: &str, id: &str) -> Option<PathBuf> {
    (harness.spec().transcript?.file)(dir, cwd, id)
}

/// The `harness_descriptors` of `welcome` / `core.status`: every harness with a name, in chooser order. Old tabs are
/// still named after one that is no longer supported; [`available`] says what is offered.
pub fn descriptors() -> Vec<HarnessDescriptor> {
    marks()
        .map(|mark| HarnessDescriptor {
            key: mark.key.to_owned(),
            name: mark.name.to_owned(),
        })
        .collect()
}

/// The `harnesses` list of `welcome` / `core.status`: the keys of the harnesses `found` reports installed, in
/// chooser order.
pub fn available(found: impl Fn(Harness) -> bool) -> Vec<String> {
    supported().filter(|h| found(*h)).map(|h| h.key().to_owned()).collect()
}

/// For [`Spec::shell_skips`]: every blank and control character, as the programs in JavaScript trim them (`\u{feff}` too).
pub(super) fn any_blank(c: char) -> bool {
    c.is_whitespace() || c.is_control() || c == '\u{feff}'
}

#[cfg(test)]
#[path = "harness_tests.rs"]
mod tests;
