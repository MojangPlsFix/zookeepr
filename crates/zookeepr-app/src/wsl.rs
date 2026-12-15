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
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    fn utf16(text: &str, bom: bool) -> Vec<u8> {
        let units: Vec<u16> = if bom {
            std::iter::once(0xfeff).chain(text.encode_utf16()).collect()
        } else {
            text.encode_utf16().collect()
        };
        units.into_iter().flat_map(u16::to_le_bytes).collect()
    }

    fn strs(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    // ------------------------------------------------------------------ discovery

    const GUID1: &str = "{11111111-1111-1111-1111-111111111111}";
    const GUID2: &str = "{22222222-2222-2222-2222-222222222222}";
    const GUID3: &str = "{33333333-3333-3333-3333-333333333333}";
    const GUID4: &str = "{44444444-4444-4444-4444-444444444444}";
    const GUID5: &str = "{55555555-5555-5555-5555-555555555555}";

    fn key(guid: &str, name: &str, version: u32) -> LxssKey {
        LxssKey {
            guid: guid.to_owned(),
            name: Some(name.to_owned()),
            version: Some(version),
        }
    }

    /// The AC-WSL-20 registry.
    fn ac20_lxss() -> Lxss {
        Lxss {
            default_guid: Some(GUID1.to_owned()),
            subkeys: vec![
                key(GUID1, "Ubuntu", 2),
                key(GUID2, "docker-desktop", 2),
                key(GUID3, "docker-desktop-data", 2),
                key(GUID4, "Debian", 1),
                key(GUID5, "my-docker-desktop", 2),
            ],
        }
    }

    #[derive(Default)]
    struct FakeHost {
        lxss: Option<Lxss>,
        service: bool,
        quiet: Option<Result<Vec<u8>, String>>,
        running: Option<Result<Vec<u8>, String>>,
        /// Every `wsl.exe` invocation, as the spawn recorder would see it.
        spawns: RefCell<Vec<&'static str>>,
        service_checks: Cell<u32>,
    }

    impl WslHost for FakeHost {
        fn read_lxss(&self) -> Option<Lxss> {
            self.lxss.clone()
        }
        fn service_present(&self) -> bool {
            self.service_checks.set(self.service_checks.get() + 1);
            self.service
        }
        fn list_quiet(&self) -> Result<Vec<u8>, String> {
            self.spawns.borrow_mut().push("-l -q");
            self.quiet.clone().unwrap_or_else(|| Err("no output".into()))
        }
        fn list_running(&self) -> Result<Vec<u8>, String> {
            self.spawns.borrow_mut().push("-l --running -q");
            self.running.clone().unwrap_or_else(|| Err("no output".into()))
        }
    }

    #[test]
    fn registry_lists_user_distros_filters_docker_desktop() {
        let host = FakeHost {
            lxss: Some(ac20_lxss()),
            ..FakeHost::default()
        };
        let d = discover(&host, &[]);
        assert_eq!(d.source, Source::Registry);
        assert_eq!(d.error, None);
        let got: Vec<(String, Option<&str>, bool)> = d
            .distros
            .iter()
            .map(|x| (x.env_id(), x.guid.as_deref(), x.is_default))
            .collect();
        assert_eq!(
            got,
            vec![
                ("wsl:Ubuntu".to_owned(), Some(GUID1), true),
                ("wsl:Debian".to_owned(), Some(GUID4), false),
                ("wsl:my-docker-desktop".to_owned(), Some(GUID5), false),
            ]
        );
        assert_eq!(d.distros[0].version, Some(2));
        assert_eq!(d.distros[1].version, Some(1));
        assert!(d.distros.iter().all(|x| x.state == DistroState::Unknown));
        assert_eq!(d.default_distro().map(|x| x.name.as_str()), Some("Ubuntu"));
        assert!(host.spawns.borrow().is_empty(), "registry discovery spawns nothing");
        assert_eq!(host.service_checks.get(), 0);
    }

    /// The rail sees a running distro as usable and every other one as stopped: an unknown state is never
    /// resolved by booting it (D37).
    #[test]
    fn rail_distros_map_running_to_connected_and_the_rest_to_stopped() {
        let distro = |name: &str, state| Distro {
            name: name.to_owned(),
            guid: None,
            version: None,
            is_default: false,
            state,
        };
        let got = rail_distros(&[
            distro("Ubuntu", DistroState::Running),
            distro("Debian", DistroState::Stopped),
            distro("Arch", DistroState::Unknown),
        ]);
        let want = [
            ("Ubuntu", rail::EnvState::Connected),
            ("Debian", rail::EnvState::Stopped),
            ("Arch", rail::EnvState::Stopped),
        ]
        .map(|(name, state)| rail::Distro {
            name: name.to_owned(),
            state,
        });
        assert_eq!(got, want);
    }

    #[test]
    fn default_moves_first_and_matches_guid_case_insensitively() {
        let lxss = Lxss {
            default_guid: Some(GUID4.to_ascii_uppercase()),
            subkeys: vec![key(GUID1, "Ubuntu", 2), key(GUID4, "Debian", 2)],
        };
        let r = registrations(&lxss);
        assert_eq!(r[0].name, "Debian");
        assert!(r[0].is_default);
        assert!(!r[1].is_default);
        assert_eq!(r[1].name, "Ubuntu");
    }

    #[test]
    fn no_default_value_means_no_default_and_registry_order() {
        let lxss = Lxss {
            default_guid: None,
            subkeys: vec![key(GUID1, "Ubuntu", 2), key(GUID4, "Debian", 2)],
        };
        let r = registrations(&lxss);
        assert_eq!(
            r.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(),
            ["Ubuntu", "Debian"]
        );
        assert!(r.iter().all(|d| !d.is_default));
        let host = FakeHost {
            lxss: Some(lxss),
            ..FakeHost::default()
        };
        assert!(discover(&host, &[]).default_distro().is_none());
    }

    #[test]
    fn subkeys_without_a_name_are_skipped() {
        let lxss = Lxss {
            default_guid: None,
            subkeys: vec![
                LxssKey {
                    guid: GUID1.into(),
                    name: None,
                    version: Some(2),
                },
                LxssKey {
                    guid: GUID2.into(),
                    name: Some(String::new()),
                    version: None,
                },
                key(GUID4, "Debian", 2),
            ],
        };
        let r = registrations(&lxss);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].name, "Debian");
    }

    #[test]
    fn config_hidden_envs() {
        let host = FakeHost {
            lxss: Some(ac20_lxss()),
            ..FakeHost::default()
        };
        let ids = |d: &Discovery| d.distros.iter().map(Distro::env_id).collect::<Vec<_>>();
        let hidden = strs(&["wsl:Debian"]);
        assert_eq!(ids(&discover(&host, &hidden)), ["wsl:Ubuntu", "wsl:my-docker-desktop"]);
        assert_eq!(
            ids(&discover(&host, &[])),
            ["wsl:Ubuntu", "wsl:Debian", "wsl:my-docker-desktop"]
        );
        // docker-desktop* stays hidden with an unrelated hidden entry too.
        assert_eq!(
            ids(&discover(&host, &strs(&["wsl:my-docker-desktop"]))),
            ["wsl:Ubuntu", "wsl:Debian"]
        );
        // Non-wsl ids and a bare name hide nothing; an id matches case-insensitively like `wsl -d`.
        assert_eq!(ids(&discover(&host, &strs(&["native", "Debian", "wsl:"]))).len(), 3);
        assert_eq!(ids(&discover(&host, &strs(&["wsl:debian"]))).len(), 2);
    }

    #[test]
    fn docker_desktop_filter_is_a_prefix_match_on_the_name() {
        assert!(is_docker_desktop("docker-desktop"));
        assert!(is_docker_desktop("docker-desktop-data"));
        assert!(is_docker_desktop("Docker-Desktop"));
        assert!(!is_docker_desktop("my-docker-desktop"));
        assert!(!is_docker_desktop("docker-deskto"));
        assert!(!is_docker_desktop("docker"));
        assert!(!is_docker_desktop(""));
        assert!(!is_docker_desktop("dockér-desktop"));
    }

    #[test]
    fn wsl_absent_no_spawn() {
        let host = FakeHost::default();
        let d = discover(&host, &[]);
        assert_eq!(d.source, Source::Absent);
        assert!(d.distros.is_empty());
        assert_eq!(d.error, None);
        assert!(host.spawns.borrow().is_empty());
        assert_eq!(host.service_checks.get(), 1);
    }

    #[test]
    fn empty_registry_key_is_not_absent_and_does_not_fall_back() {
        let host = FakeHost {
            lxss: Some(Lxss::default()),
            service: true,
            ..FakeHost::default()
        };
        let d = discover(&host, &[]);
        assert_eq!(d.source, Source::Registry);
        assert!(d.distros.is_empty());
        assert!(host.spawns.borrow().is_empty());
    }

    #[test]
    fn fallback_decodes_utf16_and_utf8() {
        let text = "Ubuntü-22.04\r\nDebian\r\n";
        for bytes in [utf16(text, true), utf16(text, false), text.as_bytes().to_vec()] {
            assert_eq!(parse_list_quiet(&bytes), ["Ubuntü-22.04", "Debian"]);
            let host = FakeHost {
                service: true,
                quiet: Some(Ok(bytes)),
                ..FakeHost::default()
            };
            let d = discover(&host, &[]);
            assert_eq!(d.source, Source::WslExe);
            assert_eq!(d.error, None);
            let names: Vec<&str> = d.distros.iter().map(|x| x.name.as_str()).collect();
            assert_eq!(names, ["Ubuntü-22.04", "Debian"]);
            assert!(names.iter().all(|n| !n.contains(['\0', '\r', '\u{feff}'])));
            assert_eq!(*host.spawns.borrow(), ["-l -q"]);
            assert!(d.distros[0].is_default && !d.distros[1].is_default);
            assert!(d.distros.iter().all(|x| x.guid.is_none() && x.version.is_none()));
        }
    }

    #[test]
    fn fallback_filters_and_hides_and_default_may_be_filtered_out() {
        let host = FakeHost {
            service: true,
            quiet: Some(Ok(b"docker-desktop\r\nUbuntu\r\nDebian\r\n".to_vec())),
            ..FakeHost::default()
        };
        let d = discover(&host, &strs(&["wsl:Debian"]));
        assert_eq!(d.distros.len(), 1);
        assert_eq!(d.distros[0].name, "Ubuntu");
        assert!(!d.distros[0].is_default, "the default was docker-desktop");
        assert!(d.default_distro().is_none());
    }

    #[test]
    fn fallback_failure_yields_no_environments_and_an_error() {
        let host = FakeHost {
            service: true,
            quiet: Some(Err("wsl.exe -l -q timed out after 5s".into())),
            ..FakeHost::default()
        };
        let d = discover(&host, &[]);
        assert_eq!(d.source, Source::WslExe);
        assert!(d.distros.is_empty());
        assert_eq!(d.error.as_deref(), Some("wsl.exe -l -q timed out after 5s"));
    }

    #[test]
    fn decode_output_handles_every_encoding() {
        assert_eq!(decode_output(b""), "");
        assert_eq!(decode_output(b"a"), "a");
        assert_eq!(decode_output(b"Ubuntu\r\n"), "Ubuntu\n");
        assert_eq!(decode_output(&utf16("Ubuntu\r\n日本語\r\n", true)), "Ubuntu\n日本語\n");
        assert_eq!(decode_output(&utf16("Ubuntu\r\n日本語\r\n", false)), "Ubuntu\n日本語\n");
        assert_eq!(decode_output("日本語\r\n".as_bytes()), "日本語\n");
        assert_eq!(decode_output("\u{feff}Ubuntu".as_bytes()), "Ubuntu");
        // BOM only.
        assert_eq!(decode_output(&[0xFF, 0xFE]), "");
        // UTF-8 with stray NULs loses them.
        assert_eq!(decode_output(b"Ub\0untu"), "Ubuntu");
        // Two-byte even-length UTF-16 without BOM.
        assert_eq!(decode_output(&utf16("ab", false)), "ab");
        // Even-length UTF-8 that is not UTF-16 (no zero high bytes).
        assert_eq!(decode_output(b"abcd"), "abcd");
        // Exactly half of the high bytes zero still counts as UTF-16 (CJK mixed with ASCII).
        assert_eq!(decode_output(&utf16("日a", false)), "日a");
    }

    #[test]
    fn list_quiet_skips_blank_lines_and_trims() {
        assert_eq!(parse_list_quiet(b"\r\n  Ubuntu  \r\n\r\nDebian"), ["Ubuntu", "Debian"]);
        assert!(parse_list_quiet(b"").is_empty());
        assert!(parse_list_quiet(b"\r\n \r\n").is_empty());
    }

    #[test]
    fn verbose_list_parses_state_default_and_version() {
        let text = "  NAME              STATE           VERSION\r\n\
                    * Ubuntu            Running         2\r\n\
                      Debian            Stopped         1\r\n\
                      Alpine            Installing      2\r\n\
                      with space        Running         2\r\n\
                      a b c             Stopped         1\r\n";
        let rows = parse_list_verbose(text.as_bytes());
        assert_eq!(
            rows,
            vec![
                VerboseEntry {
                    name: "Ubuntu".into(),
                    is_default: true,
                    state: DistroState::Running,
                    version: 2
                },
                VerboseEntry {
                    name: "Debian".into(),
                    is_default: false,
                    state: DistroState::Stopped,
                    version: 1
                },
                VerboseEntry {
                    name: "Alpine".into(),
                    is_default: false,
                    state: DistroState::Unknown,
                    version: 2
                },
                VerboseEntry {
                    name: "with space".into(),
                    is_default: false,
                    state: DistroState::Running,
                    version: 2
                },
                VerboseEntry {
                    name: "a b c".into(),
                    is_default: false,
                    state: DistroState::Stopped,
                    version: 1
                },
            ]
        );
        assert_eq!(parse_list_verbose(&utf16(text, true)), rows);
        // Two columns only, or a message line, is not a row.
        assert!(parse_list_verbose(b"Ubuntu 2\r\nThere are no running distributions.\r\n").is_empty());
        // `*` alone and a row with a `*` but too few fields.
        assert!(parse_list_verbose(b"* Ubuntu 2\r\n").is_empty());
    }

    fn two_distros() -> Vec<Distro> {
        from_quiet_list(strs(&["Ubuntu", "Debian"]))
    }

    #[test]
    fn running_state_marks_listed_running_and_others_stopped() {
        let mut d = two_distros();
        apply_running(&mut d, &strs(&["debian"]));
        assert_eq!(d[0].state, DistroState::Stopped);
        assert_eq!(d[1].state, DistroState::Running);
        apply_running(&mut d, &[]);
        assert!(d.iter().all(|x| x.state == DistroState::Stopped));
    }

    #[test]
    fn verbose_state_applies_by_name_and_missing_rows_are_unknown() {
        let mut d = two_distros();
        d[0].state = DistroState::Running;
        let rows = parse_list_verbose(b"  NAME STATE VERSION\r\n  debian Running 2\r\n");
        apply_verbose(&mut d, &rows);
        assert_eq!(d[0].state, DistroState::Unknown);
        assert_eq!(d[1].state, DistroState::Running);
    }

    #[test]
    fn running_state_never_polled() {
        let host = FakeHost {
            lxss: Some(ac20_lxss()),
            running: Some(Ok(utf16("Debian\r\n", true))),
            ..FakeHost::default()
        };
        let mut d = discover(&host, &[]).distros;
        assert!(host.spawns.borrow().is_empty(), "discovery itself never lists running");
        refresh_running(&host, &mut d).unwrap();
        assert_eq!(*host.spawns.borrow(), ["-l --running -q"]);
        let states: Vec<_> = d.iter().map(|x| (x.name.as_str(), x.state)).collect();
        assert_eq!(
            states,
            [
                ("Ubuntu", DistroState::Stopped),
                ("Debian", DistroState::Running),
                ("my-docker-desktop", DistroState::Stopped)
            ]
        );
        // Each chooser open is exactly one more.
        refresh_running(&host, &mut d).unwrap();
        assert_eq!(host.spawns.borrow().len(), 2);
    }

    #[test]
    fn refresh_running_with_nothing_to_classify_spawns_nothing() {
        let host = FakeHost::default();
        refresh_running(&host, &mut []).unwrap();
        assert!(host.spawns.borrow().is_empty());
    }

    #[test]
    fn refresh_running_failure_makes_states_unknown() {
        let host = FakeHost {
            running: Some(Err("timed out".into())),
            ..FakeHost::default()
        };
        let mut d = two_distros();
        d[0].state = DistroState::Running;
        d[1].state = DistroState::Stopped;
        assert_eq!(refresh_running(&host, &mut d), Err("timed out".to_owned()));
        assert!(d.iter().all(|x| x.state == DistroState::Unknown));
    }

    #[test]
    fn env_id_round_trip() {
        assert_eq!(env_id("Ubuntu"), "wsl:Ubuntu");
        assert_eq!(distro_of_env_id("wsl:Ubuntu"), Some("Ubuntu"));
        assert_eq!(distro_of_env_id("wsl:"), None);
        assert_eq!(distro_of_env_id("native"), None);
        assert_eq!(distro_of_env_id("xwsl:Ubuntu"), None);
    }

    // ------------------------------------------------------------------ paths

    #[test]
    fn project_paths_route_to_their_environment() {
        let route = |p: &str, selected: &str| project_target(p, selected);
        assert_eq!(
            route(r"\\wsl.localhost\Ubuntu\home\u\src\app", "native"),
            ("wsl:Ubuntu".to_owned(), "/home/u/src/app".to_owned())
        );
        assert_eq!(
            route(r"\\wsl$\Ubuntu-22.04\home\u", "wsl:Debian"),
            ("wsl:Ubuntu-22.04".to_owned(), "/home/u".to_owned())
        );
        for (path, selected) in [
            (r"C:\src\app", "wsl:Ubuntu"),
            ("c:/src", "wsl:Ubuntu"),
            (r"\\fileserver\share\app", "wsl:Ubuntu"),
            ("//fileserver/share", "wsl:Ubuntu"),
        ] {
            assert_eq!(route(path, selected), ("native".to_owned(), path.to_owned()), "{path}");
        }
        for path in ["/home/u/app", "relative", "1:/x", ":", ""] {
            assert_eq!(
                route(path, "wsl:Arch"),
                ("wsl:Arch".to_owned(), path.to_owned()),
                "{path:?}"
            );
        }
    }

    #[test]
    fn unc_to_guest_path() {
        for p in [
            r"\\wsl.localhost\Ubuntu\home\u\app",
            r"\\wsl$\Ubuntu\home\u\app",
            r"\\?\UNC\wsl.localhost\Ubuntu\home\u\app",
            r"\\?\UNC\wsl$\Ubuntu\home\u\app",
            r"\\WSL.LOCALHOST\Ubuntu\home\u\app",
            r"\\?\unc\WSL$\Ubuntu\home\u\app",
            "//wsl.localhost/Ubuntu/home/u/app",
            r"\\wsl.localhost\Ubuntu\home\u\app\",
        ] {
            let loc = unc_to_guest(p).unwrap_or_else(|| panic!("{p}"));
            assert_eq!(loc.env_id(), "wsl:Ubuntu", "{p}");
            assert_eq!(loc.path, "/home/u/app", "{p}");
        }
        let loc = unc_to_guest(r"\\wsl.localhost\Ubuntu\home\u\проект x").unwrap();
        assert_eq!(loc.path, "/home/u/проект x");
        assert_eq!(unc_to_guest(r"\\wsl.localhost\Ubuntu").unwrap().path, "/");
        assert_eq!(unc_to_guest(r"\\wsl.localhost\Ubuntu\").unwrap().path, "/");
        assert_eq!(
            unc_to_guest(r"\\wsl$\ubuntu\home\\alice\.\x").unwrap().path,
            "/home/alice/x"
        );
        assert_eq!(unc_to_guest(r"\\wsl$\ubuntu\home").unwrap().distro, "ubuntu");
        for p in [
            r"\\wsl.localhost\",
            r"\\wsl.localhost",
            r"\\wsl.localhostx\Ubuntu\home",
            r"\\server\share\x",
            r"\\?\C:\Users\u",
            r"C:\Users\u",
            "/home/u",
            "",
            "wsl.localhost/Ubuntu/home",
            "é",
        ] {
            assert_eq!(unc_to_guest(p), None, "{p}");
        }
    }

    #[test]
    fn guest_path_matches_only_the_active_distro() {
        assert_eq!(
            guest_path("/home/alice/O'Brien \\src ", "Ubuntu").as_deref(),
            Some("/home/alice/O'Brien \\src ")
        );
        assert_eq!(guest_path("/", "Ubuntu").as_deref(), Some("/"));
        assert_eq!(
            guest_path(r"\\wsl.localhost\Ubuntu\home\alice\repo", "Ubuntu").as_deref(),
            Some("/home/alice/repo")
        );
        assert_eq!(
            guest_path(r"\\wsl$\ubuntu\home\alice", "Ubuntu").as_deref(),
            Some("/home/alice")
        );
        assert_eq!(guest_path(r"\\wsl.localhost\Ubuntu", "Ubuntu").as_deref(), Some("/"));
        assert_eq!(
            guest_path(r"\\?\UNC\WSL.LOCALHOST\Ubuntu\home\alice", "Ubuntu").as_deref(),
            Some("/home/alice")
        );
        assert_eq!(guest_path(r"\\wsl.localhost\Debian\home\alice", "Ubuntu"), None);
        assert_eq!(guest_path(r"C:\Users\Alice Smith\project ", "Ubuntu"), None);
        assert_eq!(guest_path("//wsl.localhost-ish/x", "Ubuntu"), None);
        assert_eq!(guest_path("relative", "Ubuntu"), None);
    }

    #[test]
    fn linux_drive_round_trip() {
        let root = DEFAULT_AUTOMOUNT_ROOT;
        for (linux, windows) in [
            ("/home/u/a b/проект", r"\\wsl.localhost\Ubuntu\home\u\a b\проект"),
            ("/mnt/c/Users/u", r"C:\Users\u"),
            ("/mnt/c", r"C:\"),
            ("/", r"\\wsl.localhost\Ubuntu\"),
            ("/mnt", r"\\wsl.localhost\Ubuntu\mnt"),
            ("/mnt/wsl/x", r"\\wsl.localhost\Ubuntu\mnt\wsl\x"),
            ("/mnt/cc/x", r"\\wsl.localhost\Ubuntu\mnt\cc\x"),
            ("/mnt/C/x", r"\\wsl.localhost\Ubuntu\mnt\C\x"),
            ("/mnt/1/x", r"\\wsl.localhost\Ubuntu\mnt\1\x"),
            ("/.brain/note.txt", r"\\wsl.localhost\Ubuntu\.brain\note.txt"),
            ("/home/.h/..x", r"\\wsl.localhost\Ubuntu\home\.h\..x"),
        ] {
            assert_eq!(linux_to_windows(linux, "Ubuntu", root).unwrap(), windows, "{linux}");
            assert_eq!(windows_to_linux(windows, "Ubuntu", root).unwrap(), linux, "{windows}");
        }
        assert_eq!(windows_to_linux(r"C:\x\y", "Ubuntu", root).unwrap(), "/mnt/c/x/y");
        assert_eq!(linux_to_windows("/mnt/c/x/y", "Ubuntu", root).unwrap(), r"C:\x\y");
        assert_eq!(windows_to_linux(r"C:\x\y", "Ubuntu", "/mnt").unwrap(), "/mnt/c/x/y");
    }

    #[test]
    fn linux_to_windows_normalizes_noop_components() {
        let r = DEFAULT_AUTOMOUNT_ROOT;
        assert_eq!(
            linux_to_windows("/home/alice/./.brain//note.txt/", "Ubuntu", r).unwrap(),
            r"\\wsl.localhost\Ubuntu\home\alice\.brain\note.txt"
        );
        assert_eq!(
            linux_to_windows("/mnt/c/./Users//u/", "Ubuntu", r).unwrap(),
            r"C:\Users\u"
        );
    }

    #[test]
    fn custom_automount_root_drives() {
        assert_eq!(linux_to_windows("/win/c/x/y", "Ubuntu", "/win/").unwrap(), r"C:\x\y");
        assert_eq!(linux_to_windows("/win/d", "Ubuntu", "/win").unwrap(), r"D:\");
        assert_eq!(windows_to_linux(r"C:\x\y", "Ubuntu", "/win/").unwrap(), "/win/c/x/y");
        // With a custom root, /mnt/c is an ordinary guest directory.
        assert_eq!(
            linux_to_windows("/mnt/c/Users/u", "Ubuntu", "/win/").unwrap(),
            r"\\wsl.localhost\Ubuntu\mnt\c\Users\u"
        );
        // Nested root, and the root directory itself is not a drive.
        assert_eq!(linux_to_windows("/a/b/e/p", "Ubuntu", "/a/b/").unwrap(), r"E:\p");
        assert_eq!(
            linux_to_windows("/win", "Ubuntu", "/win/").unwrap(),
            r"\\wsl.localhost\Ubuntu\win"
        );
        assert_eq!(
            linux_to_windows("/win/", "Ubuntu", "/win/").unwrap(),
            r"\\wsl.localhost\Ubuntu\win"
        );
        // A bare "/" root puts drives at the top.
        assert_eq!(linux_to_windows("/c/x", "Ubuntu", "/").unwrap(), r"C:\x");
        assert_eq!(windows_to_linux(r"C:\x", "Ubuntu", "/").unwrap(), "/c/x");
        assert_eq!(windows_to_linux(r"C:\", "Ubuntu", "/").unwrap(), "/c");
        assert_eq!(windows_to_linux(r"C:\", "Ubuntu", "/mnt/").unwrap(), "/mnt/c");
    }

    #[test]
    fn automount_root_normalization() {
        assert_eq!(normalize_automount_root("/mnt/").unwrap(), "/mnt/");
        assert_eq!(normalize_automount_root("/mnt").unwrap(), "/mnt/");
        assert_eq!(normalize_automount_root("/win//").unwrap(), "/win/");
        assert_eq!(normalize_automount_root("/").unwrap(), "/");
        assert_eq!(normalize_automount_root("//").unwrap(), "/");
        assert_eq!(normalize_automount_root("/a/b").unwrap(), "/a/b/");
        for bad in ["", "mnt", "mnt/", r"/m\nt"] {
            assert_eq!(
                normalize_automount_root(bad),
                Err(PathError::BadAutomountRoot),
                "{bad:?}"
            );
        }
        assert_eq!(
            linux_to_windows("/x", "Ubuntu", "mnt"),
            Err(PathError::BadAutomountRoot)
        );
        assert_eq!(
            windows_to_linux(r"C:\x", "Ubuntu", "mnt"),
            Err(PathError::BadAutomountRoot)
        );
    }

    #[test]
    fn refuses_dotdot_trailing_dot_space_backslash() {
        let r = DEFAULT_AUTOMOUNT_ROOT;
        for (path, err) in [
            (r"/home/alice/back\slash.txt", PathError::Backslash),
            (r"\home", PathError::NotLinuxAbsolute),
            ("/mnt/c/../c/note.txt", PathError::DotDot),
            ("/home/alice/..", PathError::DotDot),
            ("/../x", PathError::DotDot),
            ("/home/alice/note ", PathError::TrailingDotOrSpace),
            ("/home/alice/note.", PathError::TrailingDotOrSpace),
            ("/home/alice/dir./note", PathError::TrailingDotOrSpace),
            ("/home/alice/dir /note", PathError::TrailingDotOrSpace),
            ("/home/alice/...", PathError::TrailingDotOrSpace),
            ("/mnt/c/Users/u.", PathError::TrailingDotOrSpace),
            ("/mnt/c/a\\b", PathError::Backslash),
        ] {
            assert_eq!(linux_to_windows(path, "Ubuntu", r), Err(err), "{path}");
        }
        // Not Linux-absolute at all.
        for path in ["", "relative/x", "//wsl.localhost/x", "C:/x"] {
            assert_eq!(
                linux_to_windows(path, "Ubuntu", r),
                Err(PathError::NotLinuxAbsolute),
                "{path:?}"
            );
        }
        // Dot-prefixed and dot-containing names are fine.
        assert!(linux_to_windows("/home/a/.config/x.y/.z", "Ubuntu", r).is_ok());
        // Distro names that would escape the UNC share.
        for bad in ["", "a/b", r"a\b"] {
            assert_eq!(linux_to_windows("/x", bad, r), Err(PathError::BadDistro), "{bad:?}");
            assert_eq!(windows_to_linux(r"C:\x", bad, r), Err(PathError::BadDistro), "{bad:?}");
        }
    }

    #[test]
    fn windows_to_linux_cases() {
        let r = DEFAULT_AUTOMOUNT_ROOT;
        let ok = |p: &str| windows_to_linux(p, "Ubuntu", r);
        // Linux input is already guest syntax and is returned untouched.
        assert_eq!(ok("/home/u/x ").unwrap(), "/home/u/x ");
        // UNC for the same distro (any case) and other forms.
        assert_eq!(ok(r"\\wsl$\UBUNTU\home\u").unwrap(), "/home/u");
        assert_eq!(ok(r"\\?\UNC\wsl.localhost\Ubuntu\home\u").unwrap(), "/home/u");
        assert_eq!(
            ok(r"\\wsl.localhost\Debian\home\u"),
            Err(PathError::ForeignDistro("Debian".into()))
        );
        assert_eq!(ok(r"\\server\share\x"), Err(PathError::UnsupportedUnc));
        assert_eq!(ok(r"\\?\UNC\server\share\x"), Err(PathError::UnsupportedUnc));
        // Drive forms.
        assert_eq!(
            ok(r"C:\Users\Alice Smith\project").unwrap(),
            "/mnt/c/Users/Alice Smith/project"
        );
        assert_eq!(ok("c:/x/y").unwrap(), "/mnt/c/x/y");
        assert_eq!(ok(r"D:\").unwrap(), "/mnt/d");
        assert_eq!(ok(r"\\?\C:\x\y").unwrap(), "/mnt/c/x/y");
        assert_eq!(ok(r"Z:\a\.\b\\c").unwrap(), "/mnt/z/a/b/c");
        assert_eq!(ok(r"C:\Users\u\проект").unwrap(), "/mnt/c/Users/u/проект");
        // Not absolute or not convertible.
        for p in ["", "relative", r"C:", r"C:x", r"1:\x", r"\x", "//", r"\\", "é:/x"] {
            assert!(ok(p).is_err(), "{p:?}");
        }
        assert_eq!(ok(r"C:x"), Err(PathError::NotWindowsAbsolute));
        assert_eq!(ok(r"1:\x"), Err(PathError::NotWindowsAbsolute));
    }

    #[test]
    fn path_errors_display_distinct_messages() {
        let all = [
            PathError::NotLinuxAbsolute,
            PathError::DotDot,
            PathError::TrailingDotOrSpace,
            PathError::Backslash,
            PathError::BadDistro,
            PathError::BadAutomountRoot,
            PathError::NotWindowsAbsolute,
            PathError::UnsupportedUnc,
            PathError::ForeignDistro("Debian".into()),
        ];
        let msgs: Vec<String> = all.iter().map(ToString::to_string).collect();
        for (i, m) in msgs.iter().enumerate() {
            assert!(!m.is_empty());
            assert_eq!(msgs.iter().filter(|x| *x == m).count(), 1, "{i}: {m}");
        }
        assert!(msgs[8].contains("Debian"));
    }
}
