//! WSL discovery (registry `Lxss`, `wsl.exe -l -q` fallback) and Linux <-> Windows path helpers (M1.W1, M1.W5).
//!
//! Everything here is pure: parsing, filtering and decisions run on injected data so the whole module is
//! testable (and mutation-tested) on Linux. The Windows registry, service-manager and process IO live in
//! `wsl_sys` behind [`WslHost`]. Discovery never boots a distro: the registry read spawns nothing, the
//! fallback only runs `wsl.exe -l -q` (after the WSL service is confirmed to exist), and running state is
//! `wsl.exe -l --running -q`, requested explicitly by the caller (app start, chooser open), never polled (D37).
//!
//! The path helpers are derived from Herdr's `wsl.rs` (`guest_path`, `host_path_with`, `decode_output`).
//!
//! Derived from herdr-app src/wsl.rs, Apache-2.0; modified (pure string conversion, typed refusals, automount
//! root instead of `wslpath`, registry discovery added).

use std::fmt;

use crate::vm::rail;

#[cfg(windows)]
#[path = "wsl_sys.rs"]
mod wsl_sys;

#[cfg(windows)]
pub use wsl_sys::SystemHost;

// ---------------------------------------------------------------------------------------------------------
// Discovery (W1)
// ---------------------------------------------------------------------------------------------------------

/// Logical environment id prefix for a WSL distro (`wsl:<name>`).
const ENV_PREFIX: &str = "wsl:";

/// Registry subkey names / WSL listings of Docker Desktop's internal distros start with this.
const DOCKER_DESKTOP_PREFIX: &str = "docker-desktop";

/// Logical environment id of a distro: `wsl:<name>`.
pub fn env_id(distro: &str) -> String {
    format!("{ENV_PREFIX}{distro}")
}

/// The distro name inside a `wsl:<name>` environment id; `None` for any other id or an empty name.
pub fn distro_of_env_id(id: &str) -> Option<&str> {
    id.strip_prefix(ENV_PREFIX).filter(|name| !name.is_empty())
}

/// Whether a distro is running. Unknown when the state was not (or could not be) queried.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DistroState {
    Running,
    Stopped,
    #[default]
    Unknown,
}

/// One registered WSL distro.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Distro {
    pub name: String,
    /// Registration GUID (`{...}`); only known from the registry.
    pub guid: Option<String>,
    /// WSL version (1 or 2); only known from the registry.
    pub version: Option<u32>,
    pub is_default: bool,
    pub state: DistroState,
}

impl Distro {
    pub fn env_id(&self) -> String {
        env_id(&self.name)
    }
}

/// How the list was obtained.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Registry,
    WslExe,
    /// No `Lxss` key and no WSL service: WSL is not installed (nothing was spawned).
    Absent,
}

/// Result of [`discover`]: the visible distros (docker-desktop and user-hidden ones removed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Discovery {
    pub source: Source,
    pub distros: Vec<Distro>,
    /// Set when the `wsl.exe` fallback failed or timed out; the list is then empty. For the app log.
    pub error: Option<String>,
}

impl Discovery {
    /// No WSL: nothing listed (a host without WSL, or one that is not Windows).
    pub fn absent() -> Discovery {
        Discovery {
            source: Source::Absent,
            distros: Vec::new(),
            error: None,
        }
    }

    /// The default distro, if it is visible.
    pub fn default_distro(&self) -> Option<&Distro> {
        self.distros.iter().find(|d| d.is_default)
    }
}

/// One `Lxss\{GUID}` subkey, as read by the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LxssKey {
    pub guid: String,
    /// `DistributionName`; a subkey without one is not a usable registration.
    pub name: Option<String>,
    pub version: Option<u32>,
}

/// The enumerated `HKCU\Software\Microsoft\Windows\CurrentVersion\Lxss` key.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Lxss {
    /// The key's own `DefaultDistribution` value: the default registration's GUID.
    pub default_guid: Option<String>,
    pub subkeys: Vec<LxssKey>,
}

/// Windows-side facts and IO behind discovery. The real implementation is `wsl_sys::SystemHost`.
pub trait WslHost {
    /// Enumerate `Lxss`; `None` when the key is missing or cannot be enumerated. Spawns nothing.
    fn read_lxss(&self) -> Option<Lxss>;
    /// Whether the WSL service exists (checked through the service manager; spawns nothing).
    fn service_present(&self) -> bool;
    /// Raw output of `wsl.exe -l -q` (5 s timeout, no window, `WSL_UTF8=1`). `Err` on spawn failure,
    /// timeout or a non-zero exit (e.g. "no installed distributions").
    fn list_quiet(&self) -> Result<Vec<u8>, String>;
    /// Raw output of `wsl.exe -l --running -q`. Never boots a distro. `Err` on spawn failure or timeout.
    fn list_running(&self) -> Result<Vec<u8>, String>;
}

/// Decodes `wsl.exe` output: UTF-16LE with or without BOM, or UTF-8 (`WSL_UTF8=1`). The result has `\n`
/// line ends and no BOM or stray NULs.
pub fn decode_output(bytes: &[u8]) -> String {
    let utf16_bom = bytes.starts_with(&[0xFF, 0xFE]);
    let bytes = bytes.strip_prefix(&[0xFF, 0xFE]).unwrap_or(bytes);
    // Without a BOM, UTF-16LE text of ASCII-ish names has a zero in (at least) half the odd positions.
    let looks_utf16 = bytes.len() >= 2
        && bytes.len().is_multiple_of(2)
        && bytes.iter().skip(1).step_by(2).filter(|&&b| b == 0).count() * 2 >= bytes.len() / 2;
    let text = if utf16_bom || looks_utf16 {
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).replace('\0', "")
    };
    text.trim_start_matches('\u{feff}').replace("\r\n", "\n")
}

/// Names from `wsl.exe -l -q`-style output: one per non-blank line, trimmed.
pub fn parse_list_quiet(bytes: &[u8]) -> Vec<String> {
    decode_output(bytes)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect()
}

/// One row of `wsl.exe -l -v`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerboseEntry {
    pub name: String,
    pub is_default: bool,
    pub state: DistroState,
    pub version: u32,
}

/// Parses `wsl.exe -l -v` output (`* Ubuntu   Running   2`). Rows are read from the right (version, state),
/// so the header (non-numeric last column) and any message lines are skipped. Only the English state words
/// are recognised; any other word maps to [`DistroState::Unknown`].
pub fn parse_list_verbose(bytes: &[u8]) -> Vec<VerboseEntry> {
    let text = decode_output(bytes);
    let mut entries = Vec::new();
    for line in text.lines() {
        let mut fields: Vec<&str> = line.split_whitespace().collect();
        let is_default = fields.first() == Some(&"*");
        if is_default {
            fields.remove(0);
        }
        if fields.len() < 3 {
            continue;
        }
        let Ok(version) = fields[fields.len() - 1].parse::<u32>() else {
            continue;
        };
        let state = match fields[fields.len() - 2] {
            "Running" => DistroState::Running,
            "Stopped" => DistroState::Stopped,
            _ => DistroState::Unknown,
        };
        entries.push(VerboseEntry {
            name: fields[..fields.len() - 2].join(" "),
            is_default,
            state,
            version,
        });
    }
    entries
}

fn same_name(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// Whether the distro is one of Docker Desktop's internal distros (`docker-desktop`, `docker-desktop-data`).
/// `my-docker-desktop` is a user distro and is kept.
pub fn is_docker_desktop(name: &str) -> bool {
    name.get(..DOCKER_DESKTOP_PREFIX.len())
        .is_some_and(|p| p.eq_ignore_ascii_case(DOCKER_DESKTOP_PREFIX))
}

/// Registrations from an enumerated `Lxss` key; the default distro first, then registry order.
/// Subkeys without a `DistributionName` are skipped.
pub fn registrations(lxss: &Lxss) -> Vec<Distro> {
    let mut distros: Vec<Distro> = lxss
        .subkeys
        .iter()
        .filter_map(|key| {
            let name = key.name.as_deref().filter(|n| !n.is_empty())?;
            let is_default = lxss.default_guid.as_deref().is_some_and(|g| same_name(g, &key.guid));
            Some(Distro {
                name: name.to_owned(),
                guid: Some(key.guid.clone()),
                version: key.version,
                is_default,
                state: DistroState::Unknown,
            })
        })
        .collect();
    // Stable: the default moves to the front, everything else keeps its order.
    distros.sort_by_key(|d| !d.is_default);
    distros
}

/// Distros from a `wsl.exe -l -q` listing. `wsl` lists the default distro first, so the first name is it.
pub fn from_quiet_list(names: Vec<String>) -> Vec<Distro> {
    names
        .into_iter()
        .enumerate()
        .map(|(i, name)| Distro {
            name,
            guid: None,
            version: None,
            is_default: i == 0,
            state: DistroState::Unknown,
        })
        .collect()
}

/// Removes `docker-desktop*` and user-hidden distros. `hidden` holds environment ids (`wsl:Debian`) as in
/// `[environments] hidden`; docker-desktop stays hidden regardless of that list.
pub fn visible(distros: Vec<Distro>, hidden: &[String]) -> Vec<Distro> {
    distros
        .into_iter()
        .filter(|d| !is_docker_desktop(&d.name))
        .filter(|d| {
            !hidden
                .iter()
                .filter_map(|id| distro_of_env_id(id))
                .any(|h| same_name(h, &d.name))
        })
        .collect()
}

/// Sets each distro's state from the names `wsl.exe -l --running -q` printed: listed means running,
/// otherwise stopped.
pub fn apply_running(distros: &mut [Distro], running: &[String]) {
    for d in distros {
        let is_running = running.iter().any(|r| same_name(r, &d.name));
        d.state = if is_running {
            DistroState::Running
        } else {
            DistroState::Stopped
        };
    }
}

/// Sets each distro's state from `wsl.exe -l -v` rows; distros without a row become Unknown.
pub fn apply_verbose(distros: &mut [Distro], rows: &[VerboseEntry]) {
    for d in distros {
        d.state = rows
            .iter()
            .find(|r| same_name(&r.name, &d.name))
            .map_or(DistroState::Unknown, |r| r.state);
    }
}

/// Discovers WSL distros without booting any: registry first; if `Lxss` cannot be enumerated, the
/// `wsl.exe -l -q` fallback, but only when the WSL service exists; otherwise WSL is absent and nothing is
/// spawned. The returned distros have state [`DistroState::Unknown`]; see [`refresh_running`].
pub fn discover(host: &impl WslHost, hidden: &[String]) -> Discovery {
    if let Some(lxss) = host.read_lxss() {
        return Discovery {
            source: Source::Registry,
            distros: visible(registrations(&lxss), hidden),
            error: None,
        };
    }
    if !host.service_present() {
        return Discovery::absent();
    }
    match host.list_quiet() {
        Ok(bytes) => Discovery {
            source: Source::WslExe,
            distros: visible(from_quiet_list(parse_list_quiet(&bytes)), hidden),
            error: None,
        },
        Err(e) => Discovery {
            source: Source::WslExe,
            distros: Vec::new(),
            error: Some(e),
        },
    }
}

/// The rail's view of discovered distros (`RailInput::distros`): `Running` is usable (`Connected`); `Stopped`
/// and `Unknown` are `Stopped`, since finding out would mean booting it (D37).
pub fn rail_distros(distros: &[Distro]) -> Vec<rail::Distro> {
    distros
        .iter()
        .map(|d| rail::Distro {
            name: d.name.clone(),
            guid: d.guid.clone(),
            state: match d.state {
                DistroState::Running => rail::EnvState::Connected,
                DistroState::Stopped | DistroState::Unknown => rail::EnvState::Stopped,
            },
        })
        .collect()
}

/// App start (M1.W1): the registered distros (`docker-desktop*` removed, `[environments] hidden` NOT applied,
/// so a config reload can change it) with their running state from one `wsl.exe -l --running -q`. Never boots
/// a distro; problems are logged and leave the list empty or the states `Stopped`. No WSL outside Windows.
pub fn discover_app() -> Vec<rail::Distro> {
    #[cfg(windows)]
    {
        let host = SystemHost;
        let mut discovery = discover(&host, &[]);
        if let Some(e) = &discovery.error {
            tracing::warn!("WSL discovery: {e}");
        }
        if let Err(e) = refresh_running(&host, &mut discovery.distros) {
            tracing::warn!("WSL running state: {e}");
        }
        rail_distros(&discovery.distros)
    }
    #[cfg(not(windows))]
    Vec::new()
}

/// Whether distro `name` runs, from one `wsl.exe -l --running -q` (never boots it); `None` when that fails or off
/// Windows. Asked when a distro's bridge ended (D37: an event, not a poll), so a terminated distro is not booted again
/// by the reconnect.
pub fn distro_running(name: &str) -> Option<bool> {
    #[cfg(windows)]
    {
        distro_running_on(&SystemHost, name)
    }
    #[cfg(not(windows))]
    {
        let _ = name;
        None
    }
}

/// [`distro_running`] against `host`: one `list_running`, `None` when it fails.
pub fn distro_running_on(host: &impl WslHost, name: &str) -> Option<bool> {
    let bytes = host.list_running().ok()?;
    Some(parse_list_quiet(&bytes).iter().any(|n| same_name(n, name)))
}

/// Queries running state with exactly one `wsl.exe -l --running -q` (none when there is nothing to
/// classify). On failure every distro becomes Unknown and the error is returned for logging.
pub fn refresh_running(host: &impl WslHost, distros: &mut [Distro]) -> Result<(), String> {
    if distros.is_empty() {
        return Ok(());
    }
    match host.list_running() {
        Ok(bytes) => {
            apply_running(distros, &parse_list_quiet(&bytes));
            Ok(())
        }
        Err(e) => {
            for d in distros {
                d.state = DistroState::Unknown;
            }
            Err(e)
        }
    }
}

// ---------------------------------------------------------------------------------------------------------
// Path helpers (W5)
// ---------------------------------------------------------------------------------------------------------

/// UNC host names under which Windows exposes WSL distro file systems.
const UNC_PREFIXES: [&str; 2] = ["//wsl.localhost/", "//wsl$/"];

/// Default automount root when `/etc/wsl.conf` has no `[automount] root`.
pub const DEFAULT_AUTOMOUNT_ROOT: &str = "/mnt/";

/// Why a path cannot be converted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathError {
    /// A Linux path must start with a single `/`.
    NotLinuxAbsolute,
    /// A Linux path component Windows would rewrite (`..`).
    DotDot,
    /// A Linux path component ending in `.` or a space, which Windows would alias to another name.
    TrailingDotOrSpace,
    /// A Linux path containing a backslash, which Windows would read as a separator.
    Backslash,
    /// An empty distro name or one containing a path separator.
    BadDistro,
    /// An automount root that is not an absolute Linux path.
    BadAutomountRoot,
    /// A Windows path that is neither a drive path (`C:\...`), a WSL UNC path nor a verbatim form of those.
    NotWindowsAbsolute,
    /// A `\\server\share` path that is not WSL.
    UnsupportedUnc,
    /// A WSL UNC path for another distro.
    ForeignDistro(String),
}

impl fmt::Display for PathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotLinuxAbsolute => f.write_str("not an absolute Linux path"),
            Self::DotDot => f.write_str("path contains a '..' component; use a guest command instead"),
            Self::TrailingDotOrSpace => {
                f.write_str("path has a name ending in a space or period; Windows would alias it")
            }
            Self::Backslash => f.write_str("path contains a literal backslash"),
            Self::BadDistro => f.write_str("invalid distro name"),
            Self::BadAutomountRoot => f.write_str("automount root is not an absolute Linux path"),
            Self::NotWindowsAbsolute => f.write_str("not an absolute Windows drive or WSL path"),
            Self::UnsupportedUnc => f.write_str("network share paths are not supported"),
            Self::ForeignDistro(d) => write!(f, "path belongs to another WSL distro ({d})"),
        }
    }
}

impl std::error::Error for PathError {}

/// A location inside a distro: the distro name as written in the UNC path and its Linux path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuestLocation {
    pub distro: String,
    pub path: String,
}

impl GuestLocation {
    /// `wsl:<distro>`.
    pub fn env_id(&self) -> String {
        env_id(&self.distro)
    }
}

fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    s.get(..prefix.len())
        .filter(|p| p.eq_ignore_ascii_case(prefix))
        .map(|_| &s[prefix.len()..])
}

/// `\\?\UNC\host\share` -> `//host/share`, other verbatim prefixes dropped; separators become `/`.
fn normalize_windows(path: &str) -> String {
    let n = path.replace('\\', "/");
    if let Some(rest) = strip_prefix_ci(&n, "//?/UNC/") {
        format!("//{rest}")
    } else if let Some(rest) = n.strip_prefix("//?/") {
        rest.to_owned()
    } else {
        n
    }
}

/// Joins the meaningful components: empty and `.` are no-ops on every OS and dropped.
fn join_components<'a>(parts: impl Iterator<Item = &'a str>, sep: &str) -> String {
    parts
        .filter(|p| !p.is_empty() && *p != ".")
        .collect::<Vec<_>>()
        .join(sep)
}

/// Maps `\\wsl.localhost\D\...`, `\\wsl$\D\...` and their `\\?\UNC\` forms to the distro and Linux path
/// without spawning anything. Host names match case-insensitively; `None` for any other path.
pub fn unc_to_guest(path: &str) -> Option<GuestLocation> {
    let normalized = normalize_windows(path);
    let rest = UNC_PREFIXES
        .iter()
        .find_map(|prefix| strip_prefix_ci(&normalized, prefix))?;
    let (distro, tail) = rest.split_once('/').unwrap_or((rest, ""));
    if distro.is_empty() {
        return None;
    }
    let tail = join_components(tail.split('/'), "/");
    Some(GuestLocation {
        distro: distro.to_owned(),
        path: format!("/{tail}"),
    })
}

/// The environment and path a project path chosen in the app is added in (M2.P7, AC-PROJ-32): a WSL UNC path
/// goes to its distro's environment with its Linux path, so Windows git never runs on it (D32); any other Windows
/// path (a drive path, a network share) to the native environment unchanged; anything else, such as a Linux
/// path, to the `selected` environment.
pub fn project_target(path: &str, selected: &str) -> (String, String) {
    if let Some(loc) = unc_to_guest(path) {
        return (loc.env_id(), loc.path);
    }
    let windows = matches!(path.as_bytes(), [letter, b':', ..] if letter.is_ascii_alphabetic())
        || path.starts_with("\\\\")
        || path.starts_with("//");
    let env = if windows { crate::vm::rail::NATIVE_ID } else { selected };
    (env.to_owned(), path.to_owned())
}

/// A path already in `distro`'s namespace: a Linux path as is, or a WSL UNC path for that distro
/// (case-insensitive). Anything else, including another distro's UNC path, is `None`.
pub fn guest_path(path: &str, distro: &str) -> Option<String> {
    if path.starts_with('/') && !path.starts_with("//") {
        return Some(path.to_owned());
    }
    unc_to_guest(path)
        .filter(|loc| same_name(&loc.distro, distro))
        .map(|loc| loc.path)
}

/// Normalizes an automount root (`/win`, `/win/`) to a `/`-terminated absolute Linux path.
pub fn normalize_automount_root(root: &str) -> Result<String, PathError> {
    if !root.starts_with('/') || root.contains('\\') {
        return Err(PathError::BadAutomountRoot);
    }
    let inner = join_components(root.split('/'), "/");
    Ok(if inner.is_empty() {
        "/".to_owned()
    } else {
        format!("/{inner}/")
    })
}

/// Refusal rules for a Linux path before Windows sees it: Windows normalizes `..` (breaking symlink and
/// mount-boundary semantics), aliases names ending in `.` or a space to a different file, and treats a
/// backslash as a separator. Returns the meaningful components on success.
fn safe_linux_components(path: &str) -> Result<Vec<&str>, PathError> {
    if !path.starts_with('/') || path.starts_with("//") {
        return Err(PathError::NotLinuxAbsolute);
    }
    if path.contains('\\') {
        return Err(PathError::Backslash);
    }
    let mut out = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => return Err(PathError::DotDot),
            p if p.ends_with('.') || p.ends_with(' ') => return Err(PathError::TrailingDotOrSpace),
            p => out.push(p),
        }
    }
    Ok(out)
}

fn is_drive_letter(part: &str) -> bool {
    matches!(part.as_bytes(), [b'a'..=b'z'])
}

/// Linux path in `distro` -> Windows path: a drive path (`/mnt/c/Users/u` -> `C:\Users\u`) under the
/// distro's automount root, else `\\wsl.localhost\<distro>\...`. Refuses unsafe paths (see
/// [`PathError`]); never spawns. `automount_root` is the distro's `[automount] root` (default `/mnt/`).
pub fn linux_to_windows(path: &str, distro: &str, automount_root: &str) -> Result<String, PathError> {
    if distro.is_empty() || distro.contains(['/', '\\']) {
        return Err(PathError::BadDistro);
    }
    let root = normalize_automount_root(automount_root)?;
    let parts = safe_linux_components(path)?;
    let root_parts: Vec<&str> = root.split('/').filter(|p| !p.is_empty()).collect();
    if parts.len() > root_parts.len()
        && parts[..root_parts.len()] == root_parts[..]
        && is_drive_letter(parts[root_parts.len()])
    {
        let drive = parts[root_parts.len()].to_ascii_uppercase();
        let tail = parts[root_parts.len() + 1..].join("\\");
        return Ok(format!("{drive}:\\{tail}"));
    }
    let tail = parts.join("\\");
    Ok(format!("\\\\wsl.localhost\\{distro}\\{tail}"))
}

/// Windows path -> Linux path in `distro`: a Linux path as is, a WSL UNC path for this distro, or a drive
/// path under the automount root (`C:\x\y` -> `/mnt/c/x/y`). Never spawns.
pub fn windows_to_linux(path: &str, distro: &str, automount_root: &str) -> Result<String, PathError> {
    if distro.is_empty() || distro.contains(['/', '\\']) {
        return Err(PathError::BadDistro);
    }
    let root = normalize_automount_root(automount_root)?;
    if path.starts_with('/') && !path.starts_with("//") {
        return Ok(path.to_owned());
    }
    if let Some(loc) = unc_to_guest(path) {
        return if same_name(&loc.distro, distro) {
            Ok(loc.path)
        } else {
            Err(PathError::ForeignDistro(loc.distro))
        };
    }
    let normalized = normalize_windows(path);
    if normalized.starts_with("//") {
        return Err(PathError::UnsupportedUnc);
    }
    match normalized.as_bytes() {
        [letter, b':', b'/', ..] if letter.is_ascii_alphabetic() => {
            let tail = join_components(normalized[3..].split('/'), "/");
            let drive = letter.to_ascii_lowercase() as char;
            Ok(if tail.is_empty() {
                format!("{root}{drive}")
            } else {
                format!("{root}{drive}/{tail}")
            })
        }
        _ => Err(PathError::NotWindowsAbsolute),
    }
}

#[cfg(test)]
#[path = "wsl_tests.rs"]
mod tests;
