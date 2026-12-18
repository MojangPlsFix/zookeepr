//! Pure parsing for the environment probe (M1.W6): marker output, wsl.conf, passwd, git version.

/// Delimiter around the PATH in the login-shell output; rc files may print anything else.
pub const MARKER: &str = "__ZOOKEEPR_PATH_7f3a__";

/// Default WSL automount root.
pub const DEFAULT_AUTOMOUNT_ROOT: &str = "/mnt/";

/// Shell command line (for `-c`) that prints `MARKER PATH MARKER`.
#[must_use]
pub fn path_script() -> String {
    format!("printf '%s%s%s' '{MARKER}' \"$PATH\" '{MARKER}'")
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

/// Version from `git --version` output (`git version 2.43.0.windows.1` → `2.43.0.windows.1`).
#[must_use]
pub fn parse_git_version(out: &str) -> Option<String> {
    let v = out.trim().strip_prefix("git version ")?.trim();
    (!v.is_empty()).then(|| v.to_owned())
}
