//! Pure parsing for the environment probe (M1.W6): login-shell runs and their marker output, wsl.conf, passwd.

/// Delimiter around the PATH in the login-shell output; rc files may print anything else.
pub const MARKER: &str = "__ZOOKEEPR_PATH_7f3a__";

/// Set to `1` in the login-shell probe's environment, so an rc file can skip what only a person's terminal needs
/// (a multiplexer, a greeting), as with VS Code's `VSCODE_RESOLVING_ENVIRONMENT`.
pub const RESOLVING_VAR: &str = "ZOOKEEPR_RESOLVING_ENVIRONMENT";

/// Flags of an interactive login run (`<shell> -i -l -c <script>`).
pub const INTERACTIVE_LOGIN: &[&str] = &["-i", "-l", "-c"];
/// Flags of a plain (non-interactive) login run.
pub const LOGIN: &[&str] = &["-l", "-c"];

/// The login-shell runs of the probe for `shell` (a path), in order; the first whose output holds the PATH marker
/// answers ([`first_answer`]). bash, zsh and fish run interactive first, as the launch wrapper starts them (`-lic`,
/// D40): `.bashrc`, `.zshrc` and the interactive part of `config.fish`, where most people extend `PATH`, are read
/// only then. Their plain login run follows only when that one fails (an rc that hangs, `exec`s another program or
/// prints no marker). Other shells get the plain login run alone.
#[must_use]
pub fn login_runs(shell: &str) -> &'static [&'static [&'static str]] {
    match shell.rsplit('/').next() {
        Some("bash" | "zsh" | "fish") => &[INTERACTIVE_LOGIN, LOGIN],
        _ => &[LOGIN],
    }
}

/// The output the probe keeps: the first of `outputs` (each run's stdout in [`login_runs`] order; `None` when it
/// failed or timed out) that holds a PATH between the markers. Pulls no output past that one, so a lazy iterator
/// starts the next run only when the previous gave no answer.
pub fn first_answer(outputs: impl IntoIterator<Item = Option<String>>) -> Option<String> {
    outputs
        .into_iter()
        .flatten()
        .find(|out| parse_marker_output(out).is_some())
}

/// Default WSL automount root.
pub const DEFAULT_AUTOMOUNT_ROOT: &str = "/mnt/";

/// Delimiter around the harness config variables in the login-shell output.
pub const VARS_MARKER: &str = "__ZOOKEEPR_VARS_7f3a__";

/// How a git of the user's reaches a server over SSH: his agent, and the program he chose.
pub const GIT_VARS: [&str; 3] = ["SSH_AUTH_SOCK", "GIT_SSH_COMMAND", "GIT_SSH"];

/// Where Copilot keeps its sign-in and its copy of the account's numbers (`usage::copilot`).
pub const COPILOT_VARS: [&str; 3] = ["COPILOT_HOME", "COPILOT_CACHE_HOME", "XDG_CACHE_HOME"];

/// The login environment's variables the daemon reads besides PATH: where the harnesses keep their config (their
/// session hooks go there, D41), [`GIT_VARS`] and [`COPILOT_VARS`].
pub fn vars() -> impl Iterator<Item = &'static str> {
    crate::agent::hooks::CONFIG_VARS
        .into_iter()
        .chain(GIT_VARS)
        .chain(COPILOT_VARS)
}

/// Shell command line (for `-c`) that prints `MARKER PATH MARKER`, then `VARS_MARKER` and each of [`vars`] as
/// `NAME=value` ended by a unit separator (0x1f), then `VARS_MARKER`. POSIX sh and fish read it alike.
#[must_use]
pub fn path_script() -> String {
    let vars: String = vars()
        .map(|name| format!("; printf '{name}=%s\\037' \"${name}\""))
        .collect();
    format!("printf '%s%s%s' '{MARKER}' \"$PATH\" '{MARKER}'; printf '{VARS_MARKER}'{vars}; printf '{VARS_MARKER}'")
}

/// The non-empty [`vars`] in the probe output `out`.
#[must_use]
pub fn parse_vars(out: &str) -> Vec<(String, String)> {
    let Some(start) = out.find(VARS_MARKER).map(|at| at + VARS_MARKER.len()) else {
        return Vec::new();
    };
    let rest = &out[start..];
    let block = &rest[..rest.find(VARS_MARKER).unwrap_or(rest.len())];
    block
        .split('\u{1f}')
        .filter_map(|pair| pair.split_once('='))
        .filter(|(name, value)| vars().any(|known| known == *name) && !value.is_empty())
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}

/// Extract the text between the first two markers; `None` if absent or empty.
#[must_use]
pub fn parse_marker_output(out: &str) -> Option<String> {
    let start = out.find(MARKER)? + MARKER.len();
    let rest = &out[start..];
    let end = rest.find(MARKER)?;
    let value = &rest[..end];
    (!value.is_empty()).then(|| value.to_owned())
}

/// `[automount] root` from wsl.conf text, normalised to end in `/`; default `/mnt/`.
#[must_use]
pub fn parse_wsl_conf_root(text: &str) -> String {
    let mut in_automount = false;
    let mut root = None;
    for raw in text.lines() {
        let line = raw.trim();
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            in_automount = name.trim().eq_ignore_ascii_case("automount");
            continue;
        }
        if !in_automount {
            continue;
        }
        if let Some((key, value)) = line.split_once('=')
            && key.trim().eq_ignore_ascii_case("root")
        {
            let value = value.trim().trim_matches('"');
            let value = value.split(" #").next().unwrap_or(value).trim();
            root = (!value.is_empty()).then(|| value.to_owned());
        }
    }
    match root {
        Some(mut r) => {
            if !r.ends_with('/') {
                r.push('/');
            }
            r
        }
        None => DEFAULT_AUTOMOUNT_ROOT.to_owned(),
    }
}

/// Whether `dir` is on a drive of Windows, which WSL mounts as one letter below its automount `root` (it ends in `/`). Only
/// that: with `root = /` every folder is below it, and a disk of Linux can be at `/mnt/data`.
#[must_use]
pub fn on_windows_drive(root: &str, dir: &str) -> bool {
    let drive = dir.strip_prefix(root).and_then(|rest| rest.split('/').next());
    drive.is_some_and(|drive| drive.len() == 1 && drive.as_bytes()[0].is_ascii_alphabetic())
}

/// The user's home: on Windows `%USERPROFILE%`, else the profile folder `profile` reports (a Windows `HOME`, as Git
/// Bash and MSYS set it, is not the home); elsewhere `$HOME`. `var` reads an environment variable; an empty one
/// counts as unset. `None`: no home could be established.
pub fn pick_home(
    windows: bool,
    var: impl Fn(&str) -> Option<std::ffi::OsString>,
    profile: impl FnOnce() -> Option<std::path::PathBuf>,
) -> Option<std::path::PathBuf> {
    let set = |key: &str| var(key).filter(|value| !value.is_empty()).map(std::path::PathBuf::from);
    if windows {
        set("USERPROFILE").or_else(|| profile().filter(|dir| !dir.as_os_str().is_empty()))
    } else {
        set("HOME")
    }
}

/// Login shell of `uid` from `/etc/passwd` text.
#[must_use]
pub fn parse_passwd_shell(text: &str, uid: u32) -> Option<String> {
    text.lines().find_map(|line| {
        let f: Vec<&str> = line.split(':').collect();
        if f.len() >= 7 && f[2].parse::<u32>().ok() == Some(uid) && !f[6].is_empty() {
            Some(f[6].to_owned())
        } else {
            None
        }
    })
}
