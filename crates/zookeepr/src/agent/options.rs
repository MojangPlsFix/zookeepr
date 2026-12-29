//! The options a hand-typed agent comes back with (DECISIONS "An agent typed by hand comes back with its options"):
//! read from its process's command line, only those its harness lists ([`super::harness::Spec::options`]), and among
//! them only values that are safe to repeat. A prompt, what picks a session or runs once, an option the table does not
//! list and anything that looks like a secret are left out, without an error. Pure.

use super::harness::Harness;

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
const RESTRICTS: [&str; 48] = [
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
    "--disable-slash-commands",
    "--no-chrome",
    "--no-skills",
    "--no-rules",
    "--no-context-files",
    "--no-lsp",
    "--no-pty",
    "--offline",
    "--no-judge",
    "--no-spotlight",
    "--max-cost",
];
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

/// What [`keep`] returns in place of the options then: it says so again when filtered again.
pub const RESTRICTION_LOST: &str = "--zookeepr-restriction-lost";

/// Whether `options` are of an agent that must not be resumed by itself.
pub fn restriction_lost(options: &[String]) -> bool {
    options.first().is_some_and(|first| first == RESTRICTION_LOST)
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

/// The arguments of `cmdline` (program first) when it runs `harness`: by the program's own name, or by `node` or `bun`
/// with its script, named after it or in its npm package.
pub fn arguments(harness: Harness, cmdline: &[String]) -> Option<&[String]> {
    let (program, rest) = cmdline.split_first()?;
    let program = base_name(program);
    if harness.is_program(program) {
        return Some(rest);
    }
    let program = program.to_ascii_lowercase();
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

/// What a resume of the agent tab started with the recorded `argv` repeats of it ([`keep`]): the shell in front of the
/// harness and the statusline zookeepr adds itself are none of its options.
pub fn launched(harness: Harness, argv: &[String], is_dir: &dyn Fn(&str) -> bool) -> Vec<String> {
    let Some(args) = (0..argv.len()).find_map(|at| arguments(harness, &argv[at..])) else {
        return Vec::new();
    };
    let ours = args.iter().position(|arg| crate::usage::inject::ours(arg));
    match ours.filter(|&at| at > 0) {
        Some(at) => keep(harness, &[&args[..at - 1], &args[at + 1..]].concat(), is_dir),
        None => keep(harness, args, is_dir),
    }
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

/// The option and the value that share one word (`-sread-only`, `-cKEY=VALUE`), where `harness` reads them so.
fn short_value<'a>(harness: Harness, token: &'a str, kind: &dyn Fn(&str) -> Option<Arg>) -> Option<(&'a str, &'a str)> {
    if !harness.spec().joined_values || token.starts_with("--") {
        return None;
    }
    let (flag, value) = (token.get(..2)?, token.get(2..)?);
    let takes = !matches!(kind(flag)?, Arg::Switch);
    (takes && !value.is_empty()).then(|| (flag, value.strip_prefix('=').unwrap_or(value)))
}

/// The arguments among `args` (without the program) that a resume of `harness` repeats, as they were typed. `is_dir`
/// says whether a folder named there is one.
pub fn keep(harness: Harness, args: &[String], is_dir: &dyn Fn(&str) -> bool) -> Vec<String> {
    let table = harness.spec().options;
    let kind = |flag: &str| table.iter().find(|(name, _)| *name == flag).map(|(_, arg)| *arg);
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
        let (flag, attached) = match short_value(harness, token, &kind) {
            Some((flag, value)) => (flag, Some(value)),
            None => match token.split_once('=') {
                Some((flag, value)) => (flag, Some(value)),
                None => (token.as_str(), None),
            },
        };
        // An option the table does not list is left out; a value of it is no option and falls away above.
        let Some(arg) = kind(flag) else {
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
