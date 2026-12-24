//! The pure instance-layout resolver (M1.D1, D45, D52, D54): environment-variable values plus injected filesystem
//! facts in, one [`Layout`] out. No I/O happens here; `zookeepr::layout` supplies the real [`Facts`] and the
//! process env. It lives in the proto crate so `zookeepr-app`, which never depends on `zookeepr`, computes the same
//! WSL instance root and socket paths.
//!
//! Paths are built as strings in the target platform's syntax, so Windows layouts resolve (and are tested) on any
//! host.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use crate::model::EnvId;

/// The socket path may be at most this many UTF-8 bytes; with the terminating NUL it stays under 108 (D45).
pub const SOCKET_MAX_BYTES: usize = 106;
/// File name of the daemon socket inside the run dir.
pub const SOCKET_NAME: &str = "core.sock";
/// WSLg shares this tree across distros, so a runtime dir under it is never trusted (D45).
pub const WSLG_ROOT: &str = "/mnt/wslg";
/// Prefix of the systemd unit name; the full name is `zookeepr-core-<instance8>-<ver>-<hash8>`.
pub const UNIT_PREFIX: &str = "zookeepr-core-";
/// The value an `ZOOKEEPR_ALLOW_*` flag must have exactly to take effect.
pub const ALLOW_VALUE: &str = "1";

/// Every environment variable the layout reads. Anything else in the process env is ignored.
pub const ENV_KEYS: &[&str] = &[
    "ZOOKEEPR_HOME",
    "ZOOKEEPR_SOCKET",
    "ZOOKEEPR_STATE_DIR",
    "ZOOKEEPR_ALLOW_REAL_HOME",
    "ZOOKEEPR_ALLOW_NETWORK",
    "HOME",
    "XDG_CONFIG_HOME",
    "XDG_STATE_HOME",
    "XDG_DATA_HOME",
    "XDG_RUNTIME_DIR",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "CLAUDE_CONFIG_DIR",
    "CODEX_HOME",
    "COPILOT_HOME",
];

/// The OS flavour the layout is resolved for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Linux,
    /// Linux inside a WSL distro: the versioned core lives under `~/.local/share/zookeepr` (D54).
    Wsl,
    Windows,
}

impl Platform {
    /// `windows` is the compile-time target; `wsl_distro` is `$WSL_DISTRO_NAME`.
    pub fn detect(windows: bool, wsl_distro: Option<&str>) -> Self {
        if windows {
            Self::Windows
        } else if wsl_distro.is_some_and(|d| !d.is_empty()) {
            Self::Wsl
        } else {
            Self::Linux
        }
    }

    fn sep(self) -> &'static str {
        match self {
            Self::Windows => "\\",
            Self::Linux | Self::Wsl => "/",
        }
    }

    fn is_sep(self, c: char) -> bool {
        c == '/' || (self == Self::Windows && c == '\\')
    }
}

/// Injected environment-variable values. Empty values count as unset.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Env {
    vars: BTreeMap<String, String>,
}

impl Env {
    pub fn new() -> Self {
        Self::default()
    }

    /// Builder form of [`Env::insert`].
    #[must_use]
    pub fn with(mut self, key: &str, value: &str) -> Self {
        self.insert(key, value);
        self
    }

    pub fn insert(&mut self, key: &str, value: &str) {
        self.vars.insert(key.to_owned(), value.to_owned());
    }

    /// A copy without `key`, e.g. to compute the socket the layout resolves when `ZOOKEEPR_SOCKET` is ignored.
    #[must_use]
    pub fn without(&self, key: &str) -> Self {
        let mut vars = self.vars.clone();
        vars.remove(key);
        Self { vars }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.vars.get(key).map(String::as_str).filter(|v| !v.is_empty())
    }
}

/// What `stat` reports about a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DirFacts {
    pub is_dir: bool,
    pub uid: u32,
    /// Raw `st_mode`; only the permission bits are compared.
    pub mode: u32,
}

/// Filesystem facts the resolver needs. Paths are absolute, in the platform's syntax. A Windows layout asks only
/// about its run dir.
pub trait Facts {
    /// The caller's effective uid.
    fn uid(&self) -> u32;
    /// `stat` (following symlinks); `None` when the path does not exist.
    fn stat(&self, path: &str) -> Option<DirFacts>;
    /// The canonical path (symlinks resolved); `None` when it cannot be resolved.
    fn canonicalize(&self, path: &str) -> Option<String>;
    /// Whether the nearest existing ancestor of `path` is on drvfs or a 9p mount.
    fn on_drvfs(&self, path: &str) -> bool;
}

/// Where the socket path came from (AC-ENV-04 rule numbers).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SocketSource {
    /// (1) `$ZOOKEEPR_SOCKET`.
    Explicit,
    /// (2) `<ZOOKEEPR_HOME>/run/core.sock`.
    Home,
    /// (3) `$XDG_RUNTIME_DIR/zookeepr/core.sock`.
    Runtime,
    /// (4) `<state>/run/core.sock` (Windows: `%LOCALAPPDATA%\zookeepr\run\core.sock`).
    StateRun,
}

/// Why an existing run dir is not trusted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Untrusted {
    NotDir,
    Owner {
        found: u32,
        expected: u32,
    },
    Mode(u32),
    /// Windows: someone else owns the directory, or its DACL lets someone besides this user in.
    Acl,
}

/// A layout that cannot be used. Every variant maps to the `unavailable` error code at the CLI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayoutError {
    /// A variable the platform default needs is unset, empty or not absolute.
    MissingVar(&'static str),
    /// A layout variable holds a value that is not valid Unicode.
    NotUnicode(&'static str),
    /// The socket path is longer than [`SOCKET_MAX_BYTES`] UTF-8 bytes.
    SocketTooLong { path: String, bytes: usize },
    /// The socket would live on drvfs or 9p, where `AF_UNIX` does not work.
    SocketOnDrvfs { path: String },
    /// The run dir exists but is not a 0700 dir owned by us.
    UntrustedRunDir { path: String, reason: Untrusted },
    /// A skill or provider root is a WSL/UNC path.
    UncRoot { path: String },
    /// Creating or checking a directory failed.
    Io { path: String, error: String },
}

impl fmt::Display for LayoutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingVar(key) => write!(f, "${key} must be set to an absolute path"),
            Self::NotUnicode(key) => write!(f, "${key} is not valid Unicode"),
            Self::SocketTooLong { path, bytes } => write!(
                f,
                "socket path {path} is {bytes} bytes ({} with the NUL terminator); the limit is {SOCKET_MAX_BYTES} bytes",
                bytes + 1
            ),
            Self::SocketOnDrvfs { path } => write!(
                f,
                "socket path {path} is on drvfs/9p; sockets must be on a Linux filesystem"
            ),
            Self::UntrustedRunDir { path, reason } => match reason {
                Untrusted::NotDir => write!(f, "run dir {path} is not a directory"),
                Untrusted::Owner { found, expected } => {
                    write!(f, "run dir {path} is owned by uid {found}, expected {expected}")
                }
                Untrusted::Mode(mode) => write!(f, "run dir {path} has mode {:04o}, expected 0700", mode & 0o7777),
                Untrusted::Acl => write!(
                    f,
                    "run dir {path} is not private to this user: its owner or DACL lets others in"
                ),
            },
            Self::UncRoot { path } => write!(f, "root {path} is a UNC path; roots must be local to the environment"),
            Self::Io { path, error } => write!(f, "{path}: {error}"),
        }
    }
}

impl std::error::Error for LayoutError {}

/// Skill stub roots (D47): the directory holding the `zookeepr` skill for each harness family.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillRoots {
    pub claude: PathBuf,
    pub agents: PathBuf,
}

/// Provider credential roots (D49).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderRoots {
    pub claude: PathBuf,
    pub codex: PathBuf,
    pub copilot: PathBuf,
}

/// One resolved instance layout, shared by every process of an instance (D52).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    pub platform: Platform,
    /// The resolved absolute `ZOOKEEPR_HOME`, when isolated.
    pub home: Option<PathBuf>,
    pub config: PathBuf,
    pub state: PathBuf,
    /// Directory of the socket and the reporter stamps.
    pub run: PathBuf,
    pub socket: PathBuf,
    pub socket_source: SocketSource,
    /// Root of the versioned cores (`<data>/core`) and, on WSL, the `bin/zookeepr` link (D54).
    pub data: PathBuf,
    pub core: PathBuf,
    /// hash8 of the isolated home, else of the state dir: two instances never share a unit name.
    pub instance8: String,
    pub skills: SkillRoots,
    pub providers: ProviderRoots,
    /// Real-home harness discovery is on (always outside isolated mode).
    pub real_home: bool,
    /// Outbound usage calls are on (always outside isolated mode).
    pub network: bool,
}

impl Layout {
    pub fn is_isolated(&self) -> bool {
        self.home.is_some()
    }

    pub fn core_log(&self) -> PathBuf {
        self.state.join("core.log")
    }

    pub fn core_lock(&self) -> PathBuf {
        self.state.join("core.lock")
    }

    pub fn spawn_lock(&self) -> PathBuf {
        self.state.join("spawn.lock")
    }

    /// The statusline reporter's stamp for one terminal, next to the socket (never a shared `$TMPDIR`).
    pub fn reporter_stamp(&self, terminal: &str) -> PathBuf {
        self.run.join(format!("sl-{terminal}"))
    }

    /// `zookeepr-core-<instance8>`.
    pub fn unit_prefix(&self) -> String {
        format!("{UNIT_PREFIX}{}", self.instance8)
    }

    /// `zookeepr-holder-<instance8>`: the PTY holders' units, outside [`Layout::unit_prefix`] so a running holder
    /// never counts as a core.
    pub fn holder_unit_prefix(&self) -> String {
        format!("zookeepr-holder-{}", self.instance8)
    }

    /// `zookeepr-core-<instance8>-<ver>-<hash8>` for a build string `<ver>+<hash8>` (`+` is invalid in unit names).
    pub fn unit_name(&self, build: &str) -> String {
        format!("{}-{}", self.unit_prefix(), build.replace('+', "-"))
    }

    /// The stable `bin/zookeepr` link the WSL deploy reconciles (D54).
    pub fn bin_link(&self) -> PathBuf {
        self.data.join("bin").join("zookeepr")
    }

    /// `<core>/<ver>-<hash8>` for a build string `<ver>+<hash8>`.
    pub fn core_version_dir(&self, build: &str) -> PathBuf {
        self.core.join(build.replace('+', "-"))
    }
}

/// Inputs of [`resolve`].
pub struct Inputs<'a> {
    pub platform: Platform,
    pub env: &'a Env,
    /// Absolute working directory; relative `ZOOKEEPR_HOME` / `ZOOKEEPR_SOCKET` / `ZOOKEEPR_STATE_DIR` resolve
    /// against it.
    pub cwd: &'a str,
    pub facts: &'a dyn Facts,
}

/// Resolves the instance layout. Never touches the real filesystem except through `facts`; in isolated mode the
/// runtime and state XDG dirs are never consulted.
pub fn resolve(inputs: &Inputs<'_>) -> Result<Layout, LayoutError> {
    let p = inputs.platform;
    let env = inputs.env;
    let home = env.get("ZOOKEEPR_HOME").map(|h| absolutize(p, inputs.cwd, h));
    let allow_real_home = env.get("ZOOKEEPR_ALLOW_REAL_HOME") == Some(ALLOW_VALUE);
    let allow_network = env.get("ZOOKEEPR_ALLOW_NETWORK") == Some(ALLOW_VALUE);

    let roots = roots(p, env, inputs.cwd, home.as_deref())?;

    let (socket, socket_source) = if let Some(s) = env.get("ZOOKEEPR_SOCKET") {
        (absolutize(p, inputs.cwd, s), SocketSource::Explicit)
    } else if let Some(h) = &home {
        (join(p, h, &["run", SOCKET_NAME]), SocketSource::Home)
    } else if let Some(rt) = trusted_runtime_dir(p, env, inputs.facts) {
        (join(p, &rt, &["zookeepr", SOCKET_NAME]), SocketSource::Runtime)
    } else {
        (join(p, &roots.state, &["run", SOCKET_NAME]), SocketSource::StateRun)
    };
    let run = parent(p, &socket);
    check_socket(p, &socket, &run, socket_source, inputs.facts)?;

    let (skills, providers) = match &home {
        Some(h) => {
            let skills = SkillRoots {
                claude: join(p, h, &["skills", "claude", "zookeepr"]).into(),
                agents: join(p, h, &["skills", "agents", "zookeepr"]).into(),
            };
            let providers = if allow_real_home {
                real_providers(p, env)?
            } else {
                ProviderRoots {
                    claude: join(p, h, &["providers", "claude"]).into(),
                    codex: join(p, h, &["providers", "codex"]).into(),
                    copilot: join(p, h, &["providers", "copilot"]).into(),
                }
            };
            (skills, providers)
        }
        None => (real_skills(p, env)?, real_providers(p, env)?),
    };
    for root in [
        &skills.claude,
        &skills.agents,
        &providers.claude,
        &providers.codex,
        &providers.copilot,
    ] {
        reject_unc(root)?;
    }

    let instance8 = hash8(home.as_deref().unwrap_or(&roots.state));
    let core = join(p, &roots.data, &["core"]);
    Ok(Layout {
        platform: p,
        real_home: home.is_none() || allow_real_home,
        network: home.is_none() || allow_network,
        home: home.map(PathBuf::from),
        config: roots.config.into(),
        state: roots.state.into(),
        run: run.into(),
        socket: socket.into(),
        socket_source,
        data: roots.data.into(),
        core: core.into(),
        instance8,
        skills,
        providers,
    })
}

/// The state directory alone (the app's `ui.json`, `app.lock`, `envs/`): exactly [`Layout::state`], without the
/// socket and root checks of [`resolve`] that need filesystem facts, so a socket problem never hides the app's
/// view state.
pub fn state_dir(platform: Platform, env: &Env, cwd: &str) -> Result<PathBuf, LayoutError> {
    let home = env.get("ZOOKEEPR_HOME").map(|h| absolutize(platform, cwd, h));
    Ok(roots(platform, env, cwd, home.as_deref())?.state.into())
}

/// Whether `state` is the folder zookeepr makes for itself, and not one that `ZOOKEEPR_STATE_DIR` names.
pub fn owns_state(platform: Platform, env: &Env, cwd: &str, state: &Path) -> bool {
    state_dir(platform, &env.without("ZOOKEEPR_STATE_DIR"), cwd).is_ok_and(|own| own == state)
}

/// The config directory alone (`config.toml`): exactly [`Layout::config`], without [`resolve`]'s filesystem facts.
pub fn config_dir(platform: Platform, env: &Env, cwd: &str) -> Result<PathBuf, LayoutError> {
    let home = env.get("ZOOKEEPR_HOME").map(|h| absolutize(platform, cwd, h));
    Ok(roots(platform, env, cwd, home.as_deref())?.config.into())
}

struct Roots {
    config: String,
    state: String,
    data: String,
}

/// `<home>/{config,state}` when isolated, else the platform roots.
fn roots(p: Platform, env: &Env, cwd: &str, home: Option<&str>) -> Result<Roots, LayoutError> {
    match home {
        Some(h) => Ok(Roots {
            config: join(p, h, &["config"]),
            state: join(p, h, &["state"]),
            data: h.to_owned(),
        }),
        None => platform_roots(p, env, cwd),
    }
}

fn platform_roots(p: Platform, env: &Env, cwd: &str) -> Result<Roots, LayoutError> {
    let state_override = env.get("ZOOKEEPR_STATE_DIR").map(|s| absolutize(p, cwd, s));
    if p == Platform::Windows {
        let appdata = abs_var(p, env, "APPDATA").ok_or(LayoutError::MissingVar("APPDATA"))?;
        let local = abs_var(p, env, "LOCALAPPDATA").ok_or(LayoutError::MissingVar("LOCALAPPDATA"))?;
        let data = join(p, &local, &["zookeepr"]);
        return Ok(Roots {
            config: join(p, &appdata, &["zookeepr"]),
            state: state_override.unwrap_or_else(|| data.clone()),
            data,
        });
    }
    let home = user_home(p, env)?;
    let xdg = |key: &str, dflt: &[&str]| abs_var(p, env, key).unwrap_or_else(|| join(p, &home, dflt));
    let data = if p == Platform::Wsl {
        join(p, &home, &[".local", "share", "zookeepr"])
    } else {
        join(p, &xdg("XDG_DATA_HOME", &[".local", "share"]), &["zookeepr"])
    };
    Ok(Roots {
        config: join(p, &xdg("XDG_CONFIG_HOME", &[".config"]), &["zookeepr"]),
        state: state_override.unwrap_or_else(|| join(p, &xdg("XDG_STATE_HOME", &[".local", "state"]), &["zookeepr"])),
        data,
    })
}

/// `$HOME` on Linux/WSL, `%USERPROFILE%` on Windows.
fn user_home(p: Platform, env: &Env) -> Result<String, LayoutError> {
    let key = if p == Platform::Windows { "USERPROFILE" } else { "HOME" };
    abs_var(p, env, key).ok_or(LayoutError::MissingVar(key))
}

fn claude_dir(p: Platform, env: &Env, home: &str) -> String {
    abs_var(p, env, "CLAUDE_CONFIG_DIR").unwrap_or_else(|| join(p, home, &[".claude"]))
}

fn real_skills(p: Platform, env: &Env) -> Result<SkillRoots, LayoutError> {
    let home = user_home(p, env)?;
    Ok(SkillRoots {
        claude: join(p, &claude_dir(p, env, &home), &["skills", "zookeepr"]).into(),
        agents: join(p, &home, &[".agents", "skills", "zookeepr"]).into(),
    })
}

fn real_providers(p: Platform, env: &Env) -> Result<ProviderRoots, LayoutError> {
    let home = user_home(p, env)?;
    let var_or = |key: &str, dflt: &str| abs_var(p, env, key).unwrap_or_else(|| join(p, &home, &[dflt]));
    Ok(ProviderRoots {
        claude: claude_dir(p, env, &home).into(),
        codex: var_or("CODEX_HOME", ".codex").into(),
        copilot: var_or("COPILOT_HOME", ".copilot").into(),
    })
}

/// Rule (3) of AC-ENV-04: `$XDG_RUNTIME_DIR` owned by us, mode 0700, canonically outside `/mnt/wslg`.
fn trusted_runtime_dir(p: Platform, env: &Env, facts: &dyn Facts) -> Option<String> {
    if p == Platform::Windows {
        return None;
    }
    let rt = abs_var(p, env, "XDG_RUNTIME_DIR")?;
    let st = facts.stat(&rt)?;
    if check_dir(st, facts.uid()).is_err() {
        return None;
    }
    let canonical = facts.canonicalize(&rt)?;
    if is_under(&canonical, WSLG_ROOT) {
        return None;
    }
    Some(rt)
}

/// Owner and mode rule for a socket directory: a directory, owned by `uid`, permission bits exactly 0700.
pub fn check_dir(st: DirFacts, uid: u32) -> Result<(), Untrusted> {
    if !st.is_dir {
        return Err(Untrusted::NotDir);
    }
    if st.uid != uid {
        return Err(Untrusted::Owner {
            found: st.uid,
            expected: uid,
        });
    }
    if st.mode & 0o777 != 0o700 {
        return Err(Untrusted::Mode(st.mode));
    }
    Ok(())
}

/// [`check_dir`] for the run dir on `platform`. Windows has no uid or mode: [`Facts::stat`] reports mode 0700 only
/// for a directory this user owns whose DACL allows no one else (AC-SEC-04).
pub fn check_run_dir(platform: Platform, st: DirFacts, uid: u32) -> Result<(), Untrusted> {
    check_dir(st, uid).map_err(|reason| match reason {
        Untrusted::Mode(_) if platform == Platform::Windows => Untrusted::Acl,
        reason => reason,
    })
}

fn check_socket(
    p: Platform,
    socket: &str,
    run: &str,
    source: SocketSource,
    facts: &dyn Facts,
) -> Result<(), LayoutError> {
    if socket.len() > SOCKET_MAX_BYTES {
        return Err(LayoutError::SocketTooLong {
            path: socket.to_owned(),
            bytes: socket.len(),
        });
    }
    if p != Platform::Windows && facts.on_drvfs(run) {
        return Err(LayoutError::SocketOnDrvfs {
            path: socket.to_owned(),
        });
    }
    if source != SocketSource::Explicit
        && let Some(st) = facts.stat(run)
    {
        check_run_dir(p, st, facts.uid()).map_err(|reason| LayoutError::UntrustedRunDir {
            path: run.to_owned(),
            reason,
        })?;
    }
    Ok(())
}

fn reject_unc(root: &std::path::Path) -> Result<(), LayoutError> {
    let s = root.to_string_lossy();
    let lower = s.to_lowercase();
    if lower.starts_with("\\\\wsl") || lower.starts_with("//wsl") || lower.starts_with("\\\\?\\unc") {
        return Err(LayoutError::UncRoot { path: s.into_owned() });
    }
    Ok(())
}

/// A variable holding an absolute path, normalized; relative values count as unset (XDG Base Directory rule).
fn abs_var(p: Platform, env: &Env, key: &str) -> Option<String> {
    env.get(key).filter(|v| is_absolute(p, v)).map(|v| normalize(p, v))
}

fn is_under(path: &str, root: &str) -> bool {
    path.strip_prefix(root)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Absolute paths: `/…` on Linux/WSL; `X:\…`, `X:/…` or a `\\` UNC prefix on Windows.
pub fn is_absolute(p: Platform, s: &str) -> bool {
    match p {
        Platform::Linux | Platform::Wsl => s.starts_with('/'),
        Platform::Windows => {
            let mut chars = s.chars();
            let first = chars.next();
            let second = chars.next();
            let third = chars.next();
            match (first, second, third) {
                (Some(a), Some(b), _) if p.is_sep(a) && p.is_sep(b) => true,
                (Some(d), Some(':'), Some(c)) => d.is_ascii_alphabetic() && p.is_sep(c),
                _ => false,
            }
        }
    }
}

/// Joins `s` to `cwd` when it is relative, then normalizes.
pub fn absolutize(p: Platform, cwd: &str, s: &str) -> String {
    if is_absolute(p, s) {
        normalize(p, s)
    } else {
        normalize(p, &format!("{cwd}{}{s}", p.sep()))
    }
}

/// Lexical normalization: one separator style, no empty or `.` components, `..` folded, no trailing separator.
pub fn normalize(p: Platform, s: &str) -> String {
    let (mut out, rest) = split_root(p, s);
    let mut parts: Vec<&str> = Vec::new();
    for part in rest.split(|c| p.is_sep(c)) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    out.push_str(&parts.join(p.sep()));
    out
}

/// Splits the root prefix (`/`, `\\` or `X:\`) from the rest.
fn split_root(p: Platform, s: &str) -> (String, &str) {
    let mut chars = s.char_indices();
    match (chars.next(), chars.next()) {
        (Some((_, a)), Some((_, b))) if p == Platform::Windows && p.is_sep(a) && p.is_sep(b) => {
            ("\\\\".to_owned(), &s[2..])
        }
        (Some((_, d)), Some((_, ':'))) if p == Platform::Windows && d.is_ascii_alphabetic() => {
            (format!("{d}:\\"), &s[2..])
        }
        (Some((_, a)), _) if p.is_sep(a) => (p.sep().to_owned(), &s[a.len_utf8()..]),
        _ => (String::new(), s),
    }
}

/// `base` + separator + `parts`; `base` is normalized, so only a bare root ends in a separator.
fn join(p: Platform, base: &str, parts: &[&str]) -> String {
    let mut out = base.to_owned();
    for part in parts {
        if !out.ends_with(|c| p.is_sep(c)) {
            out.push_str(p.sep());
        }
        out.push_str(part);
    }
    out
}

/// Everything before the last separator (the socket's directory).
fn parent(p: Platform, s: &str) -> String {
    match s.rfind(|c| p.is_sep(c)) {
        Some(0) => p.sep().to_owned(),
        Some(i) => s[..i].to_owned(),
        None => String::new(),
    }
}

/// 8 lowercase hex digits of the 32-bit FNV-1a hash of the UTF-8 bytes. Stable across builds and platforms.
pub fn hash8(s: &str) -> String {
    let mut h: u32 = 0x811c_9dc5;
    for b in s.bytes() {
        h ^= u32::from(b);
        h = h.wrapping_mul(0x0100_0193);
    }
    format!("{h:08x}")
}

/// The app's per-environment snapshot directory inside the state dir (`<state>/envs/`, D9, D52).
pub const ENVS_DIR: &str = "envs";

/// The snapshot file name of environment `env` inside [`ENVS_DIR`] (D9, AC-ENV-15): `native.json`, `ssh-<key>.json`, or
/// `wsl-<hash8>.json` of the distro's registration GUID, or of its name when no GUID is known, lowercased first
/// (WSL compares both case-insensitively). The logical id is never part of it, so it never contains `:`.
pub fn env_snapshot_file(env: &EnvId, guid: Option<&str>) -> String {
    match env {
        EnvId::Native => "native.json".to_owned(),
        EnvId::Wsl(name) => format!("wsl-{}.json", hash8(&guid.unwrap_or(name).to_lowercase())),
        EnvId::Ssh(key) => format!("ssh-{key}.json"),
    }
}

/// Normalized form of a Windows path for hashing: `\` separators, no trailing separator, no `.` components, and
/// case-folded (Windows paths compare case-insensitively).
pub fn normalize_windows_path(path: &str) -> String {
    normalize(Platform::Windows, path).to_lowercase()
}

/// The WSL-side instance root for a Windows-side `ZOOKEEPR_HOME` (D52, PLAN §WSL deploy step 5):
/// `<wsl_home>/.zookeepr-home/<hash8 of the full normalized Windows path>`. Never the basename alone.
pub fn wsl_instance_root(wsl_home: &str, windows_home: &str) -> String {
    let base = normalize(Platform::Wsl, wsl_home);
    join(
        Platform::Wsl,
        &base,
        &[".zookeepr-home", &hash8(&normalize_windows_path(windows_home))],
    )
}
