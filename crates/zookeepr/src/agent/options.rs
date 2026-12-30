//! The options a hand-typed agent comes back with (DECISIONS "An agent typed by hand comes back with its options"):
//! read from its process's command line, only those its harness lists ([`super::harness::Spec::options`]), and among
//! them only values that are safe to repeat. A prompt, what picks a session or runs once, an option the table does not
//! list and anything that looks like a secret are left out, without an error. Pure.

use super::harness::Harness;
use super::launch::{start_flags, unwrapped};

/// What an option of a harness's command line is worth on a resume, and the values it takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arg {
    /// Kept; takes no value.
    Switch,
    /// Kept with its value, a short word (an effort, a permission mode).
    Word,
    /// Kept with its value, a name (a model, a profile, a list of tools).
    Name,
    /// Kept with every following value, each a name.
    Names,
    /// Kept with its value, a folder that is there.
    Folder,
    /// Kept with every following value that is a folder that is there.
    Folders,
    /// A `key=value` setting, kept when the key is this one and the value a word.
    Config(&'static str),
    /// Never kept; takes a value, which is not read as an option.
    Skipped,
}

/// The options that take access away, in every harness's spelling. One that cannot be repeated whole ([`keep`]) leaves
/// no resume at all: the agent would come back with more access than the user gave it. Environment variables in front
/// of the command are not seen; an alias is, as the program's own arguments.
const RESTRICTS: [&str; 65] = [
    "--disallowedTools",
    "--disallowed-tools",
    "--tools",
    "-t",
    "-xt",
    "--exclude-tools",
    "--no-tools",
    "-nt",
    "--no-builtin-tools",
    "-nbt",
    "--restricted",
    "--strict-mcp-config",
    "--permission-mode",
    "--settings",
    "--setting-sources",
    "--safe-mode",
    "--bare",
    "--agent",
    "--sandbox",
    "-s",
    "--ask-for-approval",
    "-a",
    "--approval-mode",
    "--disable",
    "-p",
    "--profile",
    "--preset",
    "--config",
    "--only-mcp",
    "--no-mcp",
    "--no-extensions",
    "-ne",
    "--extension",
    "-e",
    "--trusted-extension",
    "--hook",
    "--no-approve",
    "-na",
    "--disable-slash-commands",
    "--no-chrome",
    "--no-skills",
    "-ns",
    "--no-rules",
    "--no-context-files",
    "-nc",
    "--no-lsp",
    "--no-pty",
    "--offline",
    "--no-judge",
    "--no-spotlight",
    "--max-cost",
    "--deny-tool",
    "--deny-url",
    "--available-tools",
    "--excluded-tools",
    "--secret-env-vars",
    "--disable-builtin-mcps",
    "--disable-mcp-server",
    "--disallow-temp-dir",
    "--no-custom-instructions",
    "--max-ai-credits",
    "--additional-content-exclusion-policies",
    "--pure",
    "--sync-session",
    "--untrusted-project",
];
/// The options that give more access, in every harness's spelling. A program that reports how it is resumed names what its
/// user allowed for one session among them; only what the agent was started with comes back ([`added`]).
const GRANTS: [(&str, Grant); 26] = [
    ("--allow-all", Grant::Switch),
    ("--allow-all-tools", Grant::Switch),
    ("--allow-all-paths", Grant::Switch),
    ("--allow-all-urls", Grant::Switch),
    ("--allow-all-mcp-server-instructions", Grant::Switch),
    ("--autopilot", Grant::Switch),
    ("--no-sandbox", Grant::Switch),
    ("--yolo", Grant::Switch),
    ("--dangerously-bypass-approvals-and-sandbox", Grant::Switch),
    ("--dangerously-skip-permissions", Grant::Switch),
    ("--allow-dangerously-skip-permissions", Grant::Switch),
    ("--full-auto", Grant::Switch),
    ("--approve-for-me", Grant::Switch),
    ("--auto-approve", Grant::Switch),
    ("--auto", Grant::Switch),
    ("--approve", Grant::Switch),
    ("--allow-tool", Grant::Values),
    ("--allow-url", Grant::Values),
    ("--allowedTools", Grant::Values),
    ("--allowed-tools", Grant::Values),
    ("--add-dir", Grant::Values),
    ("--enable-mcp-server", Grant::Value),
    (
        "--sandbox",
        Grant::Level(&["read-only", "workspace-write"], &["danger-full-access"]),
    ),
    (
        "--ask-for-approval",
        Grant::Level(&["untrusted", "on-failure", "on-request"], &["never"]),
    ),
    (
        "--permission-mode",
        Grant::Level(
            &["plan", "manual", "default"],
            &["acceptEdits", "auto", "dontAsk", "bypassPermissions"],
        ),
    ),
    ("--approval-mode", Grant::Level(&["always-ask", "write"], &["yolo"])),
];
/// How an option of [`GRANTS`] is written.
#[derive(Clone, Copy)]
enum Grant {
    /// Alone.
    Switch,
    /// With one value, or with every following one.
    Value,
    Values,
    /// With one value of these, each of which gives more than the one before: one that gives more than the value the agent was
    /// started with, or of the second list when it was started with none.
    Level(&'static [&'static str], &'static [&'static str]),
}
/// Codex's `-c` settings that say what it may do: the first part of their key.
const RESTRICTING_KEYS: [&str; 14] = [
    "allow_login_shell",
    "approval_policy",
    "approvals_reviewer",
    "default_permissions",
    "features",
    "mcp_servers",
    "permissions",
    "profile",
    "projects",
    "sandbox_mode",
    "sandbox_permissions",
    "sandbox_workspace_write",
    "shell_environment_policy",
    "tools",
];

/// The short and other spellings of the options above, and of those a program takes once.
const SPELLINGS: [(&str, &str); 16] = [
    ("-m", "--model"),
    ("-p", "--profile"),
    ("-s", "--sandbox"),
    ("-a", "--ask-for-approval"),
    ("-c", "--config"),
    ("-t", "--tools"),
    ("-xt", "--exclude-tools"),
    ("-nt", "--no-tools"),
    ("-nbt", "--no-builtin-tools"),
    ("-ne", "--no-extensions"),
    ("-na", "--no-approve"),
    ("-ns", "--no-skills"),
    ("-nc", "--no-context-files"),
    ("-e", "--extension"),
    ("--disallowed-tools", "--disallowedTools"),
    ("--yolo", "--dangerously-bypass-approvals-and-sandbox"),
];
/// Options that count once more with each value, so that another value of one does not stand for it.
const ADDS_UP: [&str; 13] = [
    "--additional-content-exclusion-policies",
    "--add-dir",
    "--available-tools",
    "--deny-tool",
    "--deny-url",
    "--disable",
    "--disable-mcp-server",
    "--disallowedTools",
    "--excluded-tools",
    "--extension",
    "--hook",
    "--secret-env-vars",
    "--trusted-extension",
];

/// What [`keep`] returns in place of the options then: it says so again when filtered again.
pub const RESTRICTION_LOST: &str = "--zookeepr-restriction-lost";

/// Whether `options` are of an agent that must not be resumed by itself.
pub fn restriction_lost(options: &[String]) -> bool {
    options.first().is_some_and(|first| first == RESTRICTION_LOST)
}

/// Stands behind the options that an agent told itself, since its command line does not hold them ([`overwritten`]): so
/// what it was started with is known, also when that was none. [`keep`] leaves it out.
const TOLD: &str = "--zookeepr-told";

/// `options` as the agent's own word.
pub fn told(mut options: Vec<String>) -> Vec<String> {
    options.push(TOLD.to_owned());
    options
}

/// Whether `options` are the agent's own word.
pub fn are_told(options: &[String]) -> bool {
    options.last().is_some_and(|last| last == TOLD)
}

/// Stands behind the options of an agent that has others too, for all anybody knows: its command line could not be read, or
/// what was written down of it could not. [`keep`] leaves it out.
const UNKNOWN: &str = "--zookeepr-unknown";

/// `options`, not known to be all of them.
pub fn unknown(mut options: Vec<String>) -> Vec<String> {
    options.retain(|option| option != TOLD && option != UNKNOWN);
    options.push(UNKNOWN.to_owned());
    options
}

/// Whether `options` may lack some that the agent was started with.
pub fn are_unknown(options: &[String]) -> bool {
    options.last().is_some_and(|last| last == UNKNOWN)
}

/// The most arguments that come back, and the longest of them.
const MAX_ARGS: usize = 32;
const MAX_VALUE: usize = 1024;
/// The longest word ([`Arg::Word`]).
const MAX_WORD: usize = 32;
/// A part of a name between punctuation at least this long that mixes letters and digits is taken for a key: no
/// model or profile is named so.
const RANDOM_PART: usize = 20;
/// What keys and tokens start with.
const KEY_PREFIXES: [&str; 17] = [
    "sk-",
    "sk_",
    "rk_",
    "pk_",
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "github_pat_",
    "glpat-",
    "xox",
    "akia",
    "asia",
    "aiza",
    "ya29.",
    "eyj",
];
/// What an assignment of a secret is spelled like.
const ASSIGNMENTS: [&str; 6] = ["token=", "key=", "secret=", "password=", "passwd=", "bearer "];
/// The interpreters an npm-style install runs a harness with.
const RUNTIMES: [&str; 2] = ["node", "bun"];

/// The last part of a path written with either separator.
fn base_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Whether `program`, in lower case and without its folder, is `harness`'s.
fn is_named(harness: Harness, program: &str) -> bool {
    // npm's shim on Windows, where no program behind it was found.
    let shim = [".cmd", ".bat"]
        .iter()
        .find_map(|extension| program.strip_suffix(extension));
    harness.is_program(shim.unwrap_or(program))
}

/// Whether the program of `harness` that runs as `cmdline` wrote its name over it: Node's `process.title` (Pi's) leaves
/// nothing of what stood behind.
pub fn overwritten(harness: Harness, cmdline: &[String]) -> bool {
    let Some((program, rest)) = cmdline.split_first() else {
        return false;
    };
    !rest.is_empty() && rest.iter().all(String::is_empty) && is_named(harness, &base_name(program).to_ascii_lowercase())
}

/// The arguments of `cmdline` (program first) when it runs `harness`: by the program's own name, or by `node` or `bun`
/// with its script, named after it or in its npm package. `None` as well when it is [`overwritten`].
pub fn arguments(harness: Harness, cmdline: &[String]) -> Option<&[String]> {
    if overwritten(harness, cmdline) {
        return None;
    }
    let (program, rest) = cmdline.split_first()?;
    let program = base_name(program).to_ascii_lowercase();
    if is_named(harness, &program) {
        return Some(rest);
    }
    let program = program.strip_suffix(".exe").unwrap_or(&program);
    if !RUNTIMES.contains(&program) {
        return None;
    }
    let at = rest.iter().position(|arg| !arg.starts_with('-'))?;
    let script = rest[at].replace('\\', "/");
    let name = base_name(&script);
    let name = [".js", ".mjs", ".cjs"]
        .iter()
        .find_map(|extension| name.strip_suffix(extension))
        .unwrap_or(name);
    let packaged = harness
        .spec()
        .packages
        .iter()
        .any(|package| script.contains(&format!("node_modules/{package}/")));
    (packaged || harness.is_program(name)).then_some(&rest[at + 1..])
}

/// The options of the agent tab started with the recorded `argv` ([`keep`]): the shell in front of the harness and what
/// zookeepr adds itself, the session and then the statusline, are none of them. `None` when the command cannot be read:
/// nobody can say what it restricted.
pub fn launched(harness: Harness, argv: &[String], is_dir: &dyn Fn(&str) -> bool) -> Option<Vec<String>> {
    let args = arguments(harness, unwrapped(argv))?;
    let own = args.rsplit(|arg| crate::usage::inject::ours(arg)).next();
    Some(keep(harness, own.unwrap_or(args), is_dir))
}

/// What a resume of that tab repeats, or why it does not come back at all ([`unrepeatable`]). One that was started with nothing
/// but flags is started with them again, whatever they say. Without any command, as in the note that alpha 7 kept of a closed
/// tab, nobody knows them: it comes back with none and is told so.
pub fn repeated(harness: Harness, argv: &[String], is_dir: &dyn Fn(&str) -> bool) -> Result<Vec<String>, &'static str> {
    if argv.is_empty() {
        return Ok(Vec::new());
    }
    let kept = launched(harness, argv, is_dir);
    match (unrepeatable(kept.as_deref()), start_flags(harness, argv)) {
        (None, _) => Ok(kept.unwrap_or_default()),
        (Some(_), Some(flags)) => Ok(flags.to_vec()),
        (Some(why), None) => Err(why),
    }
}

/// Why an agent whose options are `had` ([`launched`]) would come back with more access than it has.
pub fn unrepeatable(had: Option<&[String]>) -> Option<&'static str> {
    match had {
        None => Some("the command the agent was started with cannot be read, so a restart could lose a restriction"),
        Some(had) => restriction_lost(had).then_some(LOST),
    }
}

/// See [`unrepeatable`].
pub const LOST: &str = "the agent was started with a restriction that a restart cannot repeat";

/// One option of a command line.
struct Given<'a> {
    flag: &'a str,
    arg: Arg,
    /// It with its values, as typed.
    words: &'a [String],
    /// The value that shares a word with it.
    attached: Option<&'a str>,
}

impl Given<'_> {
    fn values(&self) -> impl Iterator<Item = &str> {
        let own = self.words[1..].iter().map(String::as_str);
        self.attached.into_iter().chain(own)
    }

    /// Its one spelling.
    fn name(&self) -> &str {
        let long = SPELLINGS.iter().find(|(short, _)| *short == self.flag);
        long.map_or(self.flag, |(_, long)| long)
    }

    /// Whether `other` says the same thing, with whichever value: the program takes the option once.
    fn stands_for(&self, other: &Given<'_>) -> bool {
        let key = |given: &Given<'_>| {
            let value = given.values().next().unwrap_or_default();
            value.split('=').next().unwrap_or_default().trim().to_owned()
        };
        self.name() == other.name()
            && match self.arg {
                Arg::Config(_) => key(self) == key(other),
                _ => true,
            }
    }

    /// The values of it that none of `others` has, of an option that counts once more with each; `None` for any other.
    fn missing<'b>(&'b self, others: &'b [Given<'_>]) -> Option<Vec<&'b str>> {
        let same = || others.iter().filter(|other| other.name() == self.name());
        let held = |value: &&str| same().any(|other| other.values().any(|has| has == *value));
        ADDS_UP
            .contains(&self.name())
            .then(|| self.values().filter(|value| !held(value)).collect())
    }

    /// Whether `others` say what it says.
    fn is_in(&self, others: &[Given<'_>]) -> bool {
        match self.missing(others) {
            Some(missing) => missing.is_empty(),
            None => others.iter().any(|other| other.stands_for(self)),
        }
    }

    fn restricts(&self) -> bool {
        takes_access(self.flag, self.arg, self.values().next().unwrap_or_default())
    }
}

/// The options among `args` that the table of `harness` lists.
fn given(harness: Harness, args: &[String]) -> Vec<Given<'_>> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(token) = args.get(at).filter(|token| *token != "--") {
        let from = at;
        at += 1;
        if !token.starts_with('-') {
            continue;
        }
        let (flag, attached) = split(harness, token);
        let Some(arg) = kind(harness, flag) else {
            continue;
        };
        let values = args[at..].iter().take_while(|value| !value.starts_with('-')).count();
        at += match (arg, attached) {
            (Arg::Switch, _) | (_, Some(_)) => 0,
            (Arg::Names | Arg::Folders, None) => values,
            // Its value may look like an option.
            (Arg::Skipped, None) => usize::from(at < args.len()),
            (_, None) => values.min(1),
        };
        out.push(Given {
            flag,
            arg,
            words: &args[from..at],
            attached,
        });
    }
    out
}

/// Whether an agent with the options `had` has more access when it is started with `args`.
pub fn loses_restriction(harness: Harness, had: &[String], args: &[String]) -> bool {
    let args = given(harness, args);
    let mut held = given(harness, had).into_iter().filter(Given::restricts);
    restriction_lost(had) || held.any(|had| !had.is_in(&args))
}

/// `args` without the options that give more access than those of `had` ([`GRANTS`]).
fn without_grants(harness: Harness, args: &[String], had: &[Given<'_>]) -> Vec<String> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(token) = args.get(at) {
        if token == "--" {
            out.extend(args[at..].iter().cloned());
            break;
        }
        let (flag, attached) = split(harness, token);
        let long = SPELLINGS.iter().find(|(short, _)| *short == flag);
        // Pi's `-a` approves, Codex's says when to ask.
        let name = match kind(harness, flag) {
            Some(Arg::Switch) if flag == "-a" => "--approve",
            _ => long.map_or(flag, |(_, long)| long),
        };
        let behind = args[at + 1..].iter().take_while(|value| !value.starts_with('-'));
        let grant = GRANTS.iter().find(|(grant, _)| *grant == name).map(|(_, grant)| grant);
        let taken = match (grant, attached) {
            (Some(Grant::Level(usual, more)), attached) => {
                let level = |value: &str| usual.iter().chain(*more).position(|level| *level == value);
                let value = attached.or_else(|| behind.clone().next().map(String::as_str));
                let own = usize::from(attached.is_none());
                let started = had.iter().find(|had| had.name() == name);
                let started = started.and_then(|had| level(had.values().next()?));
                let most = started.map_or(usual.len(), |level| level + 1);
                value.and_then(level).filter(|level| *level >= most).map(|_| 1 + own)
            }
            (Some(_), Some(_)) | (Some(Grant::Switch), None) => Some(1),
            (Some(Grant::Value), None) => Some(1 + behind.count().min(1)),
            (Some(Grant::Values), None) => Some(1 + behind.count()),
            (None, _) => None,
        };
        // What stands behind an option that takes any value is no option.
        let value = kind(harness, flag) == Some(Arg::Skipped) && attached.is_none() && at + 1 < args.len();
        let own = 1 + usize::from(value);
        if taken.is_none() {
            out.extend(args[at..at + own].iter().cloned());
        }
        at += taken.unwrap_or(own);
    }
    out
}

/// The command `argv` a program of `harness` reported for its own resume, without what it allows beyond the options `kept`
/// it was started with, and with those of them that it does not name itself; `None` when it runs another program, which has
/// other options.
pub fn added(harness: Harness, argv: &[String], kept: &[String]) -> Option<Vec<String>> {
    let args = arguments(harness, argv)?;
    let kept = given(harness, kept);
    let own = without_grants(harness, args, &kept);
    let named = given(harness, &own);
    let mut more: Vec<String> = Vec::new();
    let mut said: Vec<(&str, &str)> = Vec::new();
    for kept in &kept {
        let Some(mut missing) = kept.missing(&named) else {
            if !named.iter().any(|arg| arg.stands_for(kept)) {
                more.extend(kept.words.iter().cloned());
            }
            continue;
        };
        // One said twice adds up to nothing more.
        missing.retain(|value| !said.contains(&(kept.name(), value)));
        said.extend(missing.iter().map(|value| (kept.name(), *value)));
        if missing.is_empty() {
            continue;
        }
        if kept.attached.is_some() {
            more.extend(kept.words.iter().cloned());
        } else {
            more.push(kept.flag.to_owned());
            more.extend(missing.into_iter().map(str::to_owned));
        }
    }
    let mut out = argv[..argv.len() - args.len()].to_vec();
    // Nothing behind `--` is an option.
    let end = own.iter().position(|arg| arg == "--").unwrap_or(own.len());
    out.extend(own[..end].iter().cloned());
    out.extend(more);
    out.extend(own[end..].iter().cloned());
    Some(out)
}

/// Whether `value` reads like a key, a token or a password.
pub fn looks_secret(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    let part = |c: char| {
        !matches!(
            c,
            '-' | '_' | '.' | '/' | ':' | '=' | '@' | ',' | ' ' | '[' | ']' | '\\'
        )
    };
    // A prefix counts at the start of the value or of a part behind punctuation (`provider/sk-…`, `x=ghp_…`).
    let starts = |prefix: &str| {
        lower
            .match_indices(prefix)
            .any(|(at, _)| at == 0 || !lower[..at].ends_with(|c: char| c.is_ascii_alphanumeric()))
    };
    KEY_PREFIXES.iter().any(|prefix| starts(prefix))
        || ASSIGNMENTS.iter().any(|assignment| lower.contains(assignment))
        || (lower.contains("://") && lower.contains('@'))
        || value.split(|c| !part(c)).any(|run| {
            run.len() >= RANDOM_PART
                && run.bytes().any(|b| b.is_ascii_digit())
                && run.bytes().any(|b| b.is_ascii_alphabetic())
        })
}

fn clean(value: &str) -> bool {
    value.len() <= MAX_VALUE && !value.chars().any(char::is_control)
}

fn name(value: &str) -> bool {
    clean(value) && !looks_secret(value)
}

fn word(value: &str) -> bool {
    value.len() <= MAX_WORD
        && !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        && !looks_secret(value)
}

/// Whether the `key=value` setting says what the program may do.
fn restricting(setting: &str) -> bool {
    let key = setting.split(['=', '.']).next().unwrap_or_default().trim();
    RESTRICTING_KEYS.contains(&key)
}

/// Whether dropping `value` of option `flag` would give the program more access.
fn takes_access(flag: &str, arg: Arg, value: &str) -> bool {
    match arg {
        Arg::Config(_) => restricting(value),
        _ => RESTRICTS.contains(&flag),
    }
}

/// Whether `value` of an option of kind `arg` comes back.
fn kept(arg: Arg, value: &str, is_dir: &dyn Fn(&str) -> bool) -> bool {
    match arg {
        Arg::Word => word(value),
        Arg::Name | Arg::Names => name(value),
        Arg::Folder | Arg::Folders => !value.is_empty() && clean(value) && is_dir(value),
        Arg::Config(key) => value.split_once('=').is_some_and(|(of, set)| {
            of == key && word(set.trim_matches(['"', '\''])) || restricting(value) && name(value)
        }),
        Arg::Switch | Arg::Skipped => false,
    }
}

/// What the table of `harness` says of the option `flag`.
fn kind(harness: Harness, flag: &str) -> Option<Arg> {
    let mut table = harness.spec().options.iter();
    table.find(|(name, _)| *name == flag).map(|(_, arg)| *arg)
}

/// The option `token` is, and the value in the same word.
fn split(harness: Harness, token: &str) -> (&str, Option<&str>) {
    match short_value(harness, token).or_else(|| token.split_once('=')) {
        Some((flag, value)) => (flag, Some(value)),
        None => (token, None),
    }
}

/// The option and the value that share one word (`-sread-only`, `-cKEY=VALUE`), where `harness` reads them so.
fn short_value(harness: Harness, token: &str) -> Option<(&str, &str)> {
    if !harness.spec().joined_values || token.starts_with("--") {
        return None;
    }
    let (flag, value) = (token.get(..2)?, token.get(2..)?);
    let takes = !matches!(kind(harness, flag)?, Arg::Switch);
    (takes && !value.is_empty()).then(|| (flag, value.strip_prefix('=').unwrap_or(value)))
}

/// The arguments among `args` (without the program) that a resume of `harness` repeats, as they were typed. `is_dir`
/// says whether a folder named there is one.
pub fn keep(harness: Harness, args: &[String], is_dir: &dyn Fn(&str) -> bool) -> Vec<String> {
    let lost = || vec![RESTRICTION_LOST.to_owned()];
    if restriction_lost(args) {
        return lost();
    }
    let mut out: Vec<String> = Vec::new();
    let mut at = 0;
    while let Some(token) = args.get(at) {
        at += 1;
        // Nothing behind `--` is an option.
        if token == "--" {
            break;
        }
        // A prompt, or a value that its option below already took.
        if !token.starts_with('-') {
            continue;
        }
        let (flag, attached) = split(harness, token);
        // An option the table does not list is left out; a value of it is no option and falls away above.
        let Some(arg) = kind(harness, flag) else {
            continue;
        };
        let room = |out: &Vec<String>, more: usize| out.len() + more <= MAX_ARGS;
        match (arg, attached) {
            (Arg::Switch, None) => {
                if room(&out, 1) {
                    out.push(token.clone());
                } else if RESTRICTS.contains(&flag) {
                    return lost();
                }
            }
            (Arg::Switch, Some(_)) if RESTRICTS.contains(&flag) => return lost(),
            (Arg::Switch, Some(_)) => {}
            (Arg::Skipped, None) => at += 1,
            (Arg::Skipped, Some(_)) => {}
            (_, Some(value)) => {
                if kept(arg, value, is_dir) && room(&out, 1) {
                    out.push(token.clone());
                } else if takes_access(flag, arg, value) {
                    return lost();
                }
            }
            (Arg::Names | Arg::Folders, None) => {
                let values = args[at..].iter().take_while(|value| !value.starts_with('-'));
                let taken = values.clone().count();
                let values: Vec<&String> = values.filter(|value| kept(arg, value, is_dir)).collect();
                let fits = !values.is_empty() && room(&out, values.len() + 1);
                if RESTRICTS.contains(&flag) && (!fits || values.len() < taken) {
                    return lost();
                }
                if fits {
                    out.push(token.clone());
                    out.extend(values.into_iter().cloned());
                }
            }
            (_, None) => {
                let Some(value) = args.get(at).filter(|value| !value.starts_with('-')) else {
                    continue;
                };
                if kept(arg, value, is_dir) && room(&out, 2) {
                    out.extend([token.clone(), value.clone()]);
                } else if takes_access(flag, arg, value) {
                    return lost();
                }
            }
        }
    }
    out
}

#[cfg(test)]
#[path = "options_tests.rs"]
mod tests;
