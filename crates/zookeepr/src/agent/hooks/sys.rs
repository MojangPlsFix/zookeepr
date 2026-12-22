//! IO of the session hooks ([`super`]): reads and rewrites the harness config files (through a temp file and a
//! rename, so a harness starting meanwhile never reads half a file), only in config dirs that exist (a harness the
//! user never ran gets nothing), and keeps the one-time notice's state. A file that is a symlink (a dotfile
//! manager's) is rewritten where it points, so the link stays, and a rewritten file keeps its permissions (Unix
//! mode and group, Windows ACL); the temp file is private until then. A read-only file is left as it is. Every
//! failure is logged and skips that harness; nothing here stops the daemon. Also the records of the instances
//! keeping the shared hook ([`owners`]).

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use super::super::harness::{self, Harness, Hook};
use super::owners::{self, Record};
use super::{Roots, codex, ext, group, install, jsonc, others, ours, uninstall};
use crate::env::Probe;
use crate::ipc::platform;
use crate::term::spawn::Os;

/// What a sync did to one harness.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Done {
    /// Installed or updated now.
    Installed,
    /// Ours was there already, as it should be.
    Kept,
    Removed,
    /// Its config dir does not exist, or there was nothing to remove.
    Absent,
    /// Left as it is: another instance keeps the hook there ([`owners`]).
    Shared,
    /// Its file could not be read, parsed or written (logged).
    Failed,
}

/// What a sync did to `harness`'s hook in the config dir `dir`.
pub type Synced = (Harness, PathBuf, Done);

fn read(path: &Path) -> io::Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

/// Replaces the file at `path` (where it points, when it is a symlink) with `text` through a private temp file
/// beside it, which takes the replaced file's permissions; a new file is private.
fn write(path: &Path, text: &str) -> io::Result<()> {
    let target = if fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink()) {
        fs::canonicalize(path)?
    } else {
        path.to_path_buf()
    };
    let original = match fs::metadata(&target) {
        // A rename would replace it all the same (Unix); the user made it read-only for a reason.
        Ok(meta) if meta.permissions().readonly() => {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "the file is read-only"));
        }
        Ok(meta) => Some(meta),
        Err(err) if err.kind() == io::ErrorKind::NotFound => None,
        Err(err) => return Err(err),
    };
    let mut tmp = target.as_os_str().to_owned();
    tmp.push(format!(".zookeepr-{}", std::process::id()));
    let tmp = PathBuf::from(tmp);
    let _ = fs::remove_file(&tmp);
    let mut file = platform::sys_create_private(&tmp)?;
    let written = file
        .write_all(text.as_bytes())
        .and_then(|()| match &original {
            Some(meta) => platform::sys_take_access(&file, meta),
            None => Ok(()),
        })
        .and_then(|()| file.sync_all());
    drop(file);
    written
        .and_then(|()| platform::sys_replace(&tmp, &target))
        .inspect_err(|_| {
            let _ = fs::remove_file(&tmp);
        })
}

/// Whether the file at `path` (where it points) is read-only, so it is not rewritten.
fn read_only(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|meta| meta.permissions().readonly())
}

fn failed(harness: Harness, path: &Path, what: &str) -> Done {
    tracing::warn!(harness = harness.key(), path = %path.display(), "session hook not changed: {what}");
    Done::Failed
}

/// `harness`'s `settings.json` in `dir`.
fn settings_json(harness: Harness, dir: &Path, os: Os, on: bool) -> Done {
    let path = dir.join("settings.json");
    let text = match read(&path) {
        Ok(text) => text,
        Err(err) => return failed(harness, &path, &err.to_string()),
    };
    let changed = match (on, text.as_deref()) {
        (true, text) => install(text, &group(harness, os)),
        (false, Some(text)) => uninstall(text),
        (false, None) => return Done::Absent,
    };
    match changed {
        Ok(Some(new)) => match write(&path, &new) {
            Ok(()) if on => Done::Installed,
            Ok(()) => Done::Removed,
            Err(err) => failed(harness, &path, &err.to_string()),
        },
        Ok(None) if on => Done::Kept,
        Ok(None) => Done::Absent,
        Err(jsonc::Malformed) => failed(harness, &path, "not a JSON object"),
    }
}

/// `path` without the `\\?\` prefix Windows' canonical paths carry, `\\?\UNC\srv` as `\\srv`: Codex keys its trust
/// by the plain path.
fn plain(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{unc}"));
    }
    match text.strip_prefix(r"\\?\") {
        Some(rest) => PathBuf::from(rest),
        None => path,
    }
}

/// Our hooks' trust (key, hash) in the Codex `hooks.json` text `text`.
fn codex_trust(hooks_json: &Path, text: &str) -> Vec<(String, String)> {
    let Ok(root) = jsonc::parse(text) else {
        return Vec::new();
    };
    let commands = |(g, h): (usize, usize)| {
        let groups = root
            .get("hooks")?
            .value
            .get("SessionStart")?
            .value
            .items()
            .get(g)?
            .clone();
        let handler = groups.get("hooks")?.value.items().get(h)?.clone();
        handler.get("command")?.value.as_str().map(str::to_owned)
    };
    ours(&root)
        .into_iter()
        .filter_map(|at| Some((codex::key(hooks_json, at), codex::hash(&commands(at)?))))
        .collect()
}

/// The names Codex may have keyed its trust in `dir` by: as written (`~/.codex`), and canonical (a `CODEX_HOME`).
fn codex_names(dir: &Path) -> Vec<PathBuf> {
    owners::union(&[&[dir.to_path_buf()], &[canonical(dir)]])
}

fn canonical(dir: &Path) -> PathBuf {
    plain(fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf()))
}

/// `harness`'s `hooks.json` and the trust in `config.toml` in `dir` ([`codex`]), whose keys name it as `names` do
/// (one when installing). A `config.toml` the trust cannot be recorded in leaves both files alone.
fn trusted_hooks(harness: Harness, dir: &Path, names: &[PathBuf], os: Os, on: bool) -> Done {
    let hooks_path = dir.join("hooks.json");
    let config_path = dir.join("config.toml");
    let (hooks, config) = match (read(&hooks_path), read(&config_path)) {
        (Ok(hooks), Ok(config)) => (hooks, config.unwrap_or_default()),
        (Err(err), _) | (_, Err(err)) => return failed(harness, dir, &err.to_string()),
    };
    let named: Vec<PathBuf> = names.iter().map(|name| name.join("hooks.json")).collect();
    let trust_in =
        |text: &str| -> Vec<(String, String)> { named.iter().flat_map(|path| codex_trust(path, text)).collect() };
    let before = hooks.as_deref().map(trust_in).unwrap_or_default();
    if codex::trust(&config, &[], &[], &[]).is_err() {
        return failed(harness, &config_path, "config.toml cannot record the hook's trust");
    }
    let changed = match (on, hooks.as_deref()) {
        (true, text) => install(text, &group(harness, os)),
        (false, Some(text)) => uninstall(text),
        (false, None) => return Done::Absent,
    };
    let new = match changed {
        Ok(new) => new,
        Err(jsonc::Malformed) => return failed(harness, &hooks_path, "not a JSON object"),
    };
    let now = new.as_deref().or(hooks.as_deref()).unwrap_or_default();
    let (was, is) = (others(hooks.as_deref().unwrap_or_default()), others(now));
    let moved: Vec<(String, String)> = named.iter().flat_map(|path| codex::moves(path, &was, &is)).collect();
    let trusted = if on { trust_in(now) } else { Vec::new() };
    let gone: Vec<String> = before.iter().map(|(key, _)| key.clone()).collect();
    let config = if on {
        codex::trust(&config, &trusted, &gone, &moved)
    } else {
        codex::untrust(&config, &before, &moved)
    };
    let Ok(config) = config else {
        return failed(harness, &config_path, "config.toml cannot record the hook's trust");
    };
    // Checked before `hooks.json` changes: a hook without its trust would not run, one removed would leave it.
    if config.is_some() && read_only(&config_path) {
        return failed(harness, &config_path, "the file is read-only");
    }
    if let Some(new) = &new
        && let Err(err) = write(&hooks_path, new)
    {
        return failed(harness, &hooks_path, &err.to_string());
    }
    if let Some(text) = config
        && let Err(err) = write(&config_path, &text)
    {
        return failed(harness, &config_path, &err.to_string());
    }
    match (on, new.is_some()) {
        (true, true) => Done::Installed,
        (true, false) => Done::Kept,
        (false, true) => Done::Removed,
        (false, false) => Done::Absent,
    }
}

/// `harness`'s extension in the extension dir `dir`, made when the harness's agent dir (its parent) exists.
fn extension(harness: Harness, dir: &Path, on: bool) -> Done {
    let path = dir.join(ext::FILE);
    let current = match read(&path) {
        Ok(current) => current,
        Err(err) => return failed(harness, &path, &err.to_string()),
    };
    if current.as_deref().is_some_and(|text| !ext::is_ours(text)) {
        return failed(harness, &path, "a file of that name is not ours");
    }
    if !on {
        return match current {
            Some(_) => match fs::remove_file(&path) {
                Ok(()) => Done::Removed,
                Err(err) => failed(harness, &path, &err.to_string()),
            },
            None => Done::Absent,
        };
    }
    let text = ext::text(harness);
    if current.as_deref() == Some(text.as_str()) {
        return Done::Kept;
    }
    match fs::create_dir_all(dir).and_then(|()| write(&path, &text)) {
        Ok(()) => Done::Installed,
        Err(err) => failed(harness, &path, &err.to_string()),
    }
}

/// Whether `harness`'s hook file in `dir` holds our entry: removing it there would change the file, or (an unread
/// or broken file that names it) it cannot be told.
fn holds(harness: Harness, dir: &Path) -> bool {
    let Some((hook, _)) = harness.spec().hook else {
        return false;
    };
    let path = dir.join(match hook {
        Hook::SettingsJson => "settings.json",
        Hook::TrustedHooksJson => "hooks.json",
        Hook::Extension => ext::FILE,
    });
    match read(&path) {
        Ok(None) => false,
        Ok(Some(text)) if hook == Hook::Extension => ext::is_of(&text, harness),
        Ok(Some(text)) => match uninstall(&text) {
            Ok(changed) => changed.is_some(),
            Err(jsonc::Malformed) => text.contains("report-session") || text.contains("-EncodedCommand"),
        },
        Err(_) => true,
    }
}

/// Installs our session hooks in every harness of `roots` on `os` whose config dir exists; returns what happened
/// to each harness with a hook.
pub fn install_all(roots: &Roots, os: Os) -> Vec<Synced> {
    let agent_dir = |dir: &Path| dir.parent().is_some_and(Path::is_dir);
    owners::dirs(roots)
        .into_iter()
        .map(|(harness, dir)| {
            let done = match harness.spec().hook {
                Some((Hook::SettingsJson, _)) if dir.is_dir() => settings_json(harness, &dir, os, true),
                Some((Hook::TrustedHooksJson, _)) if dir.is_dir() => {
                    let name = if roots.codex_canonical {
                        canonical(&dir)
                    } else {
                        dir.clone()
                    };
                    trusted_hooks(harness, &dir, &[name], os, true)
                }
                Some((Hook::Extension, _)) if agent_dir(&dir) => extension(harness, &dir, true),
                _ => Done::Absent,
            };
            (harness, dir, done)
        })
        .collect()
}

/// Removes our session hooks from each of `dirs` that holds one, but leaves those in `kept` ([`owners::kept`]) as
/// they are; returns what happened to each hook found.
pub fn remove_all(dirs: &[PathBuf], os: Os, kept: &[PathBuf]) -> Vec<Synced> {
    let remove = |harness: Harness, dir: &Path| match harness.spec().hook {
        _ if kept.iter().any(|k| k == dir) => Done::Shared,
        Some((Hook::SettingsJson, _)) => settings_json(harness, dir, os, false),
        Some((Hook::TrustedHooksJson, _)) => trusted_hooks(harness, dir, &codex_names(dir), os, false),
        Some((Hook::Extension, _)) => extension(harness, dir, false),
        None => Done::Absent,
    };
    dirs.iter()
        .flat_map(|dir| {
            harness::ALL
                .into_iter()
                .filter(move |harness| holds(*harness, dir))
                .map(move |harness| (harness, dir.clone(), remove(harness, dir)))
        })
        .collect()
}

/// The config dirs of `roots` the hooks go to.
fn config_dirs(roots: &Roots) -> Vec<PathBuf> {
    owners::dirs(roots).into_iter().map(|(_, dir)| dir).collect()
}

/// The records of the instances keeping the shared hook in `registry`, but `mine`'s (`<instance8>`), as an instance
/// looking at `asked` reads them ([`owners::other`]); a file that cannot be read counts as none.
pub fn records(registry: &Path, mine: &str, asked: &[PathBuf]) -> Vec<Record> {
    fs::read_dir(registry)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().file_stem().is_some_and(|stem| stem != mine))
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "json"))
        .filter_map(|entry| owners::other(&fs::read(entry.path()).ok()?, asked, registry))
        .collect()
}

/// The dirs the instance `mine` recorded in `registry`; none without a record this build can read.
fn recorded(registry: &Path, mine: &str) -> Vec<PathBuf> {
    fs::read(registry.join(format!("{mine}.json")))
        .ok()
        .and_then(|bytes| owners::readable(&bytes))
        .map_or_else(Vec::new, |record| record.dirs)
}

/// Records (`Some`) or forgets (`None`) that the instance `mine` keeps the shared hook. Failures are logged: the worst
/// outcome is another instance's opt-out removing an entry this one still wants, until this one's next start.
pub fn set_record(registry: &Path, mine: &str, record: Option<&Record>) {
    let path = registry.join(format!("{mine}.json"));
    let done = match record {
        // A newer build of this instance wrote it, so it keeps the hook already: what it says stays.
        Some(_) if fs::read(&path).is_ok_and(|bytes| owners::newer(&bytes)) => Ok(()),
        Some(record) => {
            fs::create_dir_all(registry).and_then(|()| write(&path, &serde_json::to_string(record).unwrap_or_default()))
        }
        None => match fs::remove_file(&path) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other,
        },
    };
    if let Err(err) = done {
        tracing::warn!(path = %path.display(), %err, "session hook record not changed");
    }
}

/// A harness variable from the login environment `probe` reports (waiting for it), else from this process's own.
fn login_var(probe: Option<&Probe>, name: &str) -> Option<String> {
    probe.and_then(|p| p.login_var(name)).map(str::to_owned).or_else(|| {
        crate::pty::base_env()
            .into_iter()
            .find(|(k, _)| k.to_str().is_some_and(|k| Os::HOST.is(k, name)))
            .and_then(|(_, v)| v.into_string().ok())
    })
}

/// The hook dirs of an instance ([`super::roots`]; `isolated` its `ZOOKEEPR_HOME` when it may not touch the real
/// home) for the user whose home is `home`: the harness variables from the login environment `probe` reports
/// (waiting for it), else from this process's own environment.
pub fn login_roots(isolated: Option<&Path>, home: &Path, probe: Option<&Probe>) -> Roots {
    super::roots(isolated, home, &|name| login_var(probe, name))
}

/// What an instance using the real home shares its hooks through.
pub struct RealHome {
    /// The keepers' records ([`owners::registry`]).
    pub registry: PathBuf,
    /// The harnesses' dirs when no variable names another: where the hooks may be whatever this process was told.
    pub defaults: Roots,
}

/// The [`RealHome`] of the user whose home is `home`, its registry from the same login environment.
pub fn real_home(home: &Path, probe: Option<&Probe>) -> RealHome {
    RealHome {
        registry: owners::registry(Os::HOST, home, &|name| login_var(probe, name)),
        defaults: super::roots(None, home, &|_| None),
    }
}

/// Blocks until this process holds the lock of the keepers' records in `registry` (`<registry>/lock`, a file lock,
/// so across processes), released when the returned file is dropped; `None` when it cannot be taken (logged).
fn lock(registry: &Path) -> Option<fs::File> {
    let path = registry.join("lock");
    fs::create_dir_all(registry)
        .and_then(|()| {
            fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(false)
                .open(&path)
        })
        .and_then(|file| file.lock().map(|()| file))
        .inspect_err(|err| tracing::warn!(path = %path.display(), %err, "cannot lock the session hook records"))
        .ok()
}

/// Installs (`on`) or removes the hooks of an instance (`instance` its home, `instance8` its hash) whose config
/// dirs are `roots`. An isolated one (`real` `None`) touches only those. One using the real home records every dir
/// it keeps the hook in, an earlier start's while the hook is still there, and removes from the recorded, current
/// and default dirs, leaving what another live instance keeps; a dir it could not change stays recorded for the
/// next removal. It holds the registry's [`lock`] from its record change through its hook edits, so an opt-out
/// never removes an entry another instance registered for and kept meanwhile.
pub fn sync_instance(
    roots: &Roots,
    real: Option<&RealHome>,
    (instance, instance8): (&Path, &str),
    os: Os,
    on: bool,
) -> Vec<Synced> {
    let current = config_dirs(roots);
    let Some(RealHome { registry, defaults }) = real else {
        return if on {
            install_all(roots, os)
        } else {
            remove_all(&current, os, &[])
        };
    };
    let _held = lock(registry);
    let mut earlier = recorded(registry, instance8);
    if on {
        earlier.retain(|dir| harness::ALL.into_iter().any(|harness| holds(harness, dir)));
        let dirs = owners::union(&[&current, &earlier]);
        set_record(registry, instance8, Some(&Record::new(instance, dirs)));
        return install_all(roots, os);
    }
    let dirs = owners::union(&[&current, &earlier, &config_dirs(defaults)]);
    let kept = owners::kept(&records(registry, instance8, &dirs), &|home| home.exists());
    let done = remove_all(&dirs, os, &kept);
    let left: Vec<PathBuf> = done
        .iter()
        .filter(|(_, _, done)| *done == Done::Failed)
        .map(|(_, dir, _)| dir.clone())
        .collect();
    let record = (!left.is_empty()).then(|| Record::new(instance, owners::union(&[&left])));
    set_record(registry, instance8, record.as_ref());
    done
}

/// Runs `zookeepr agent hooks remove` ([`super::REMOVE_ARGV`]): removes the current instance's session hooks
/// ([`sync_instance`], with its `core serve`'s login environment and isolation), prints what it changed, could not
/// change or left, and where, and returns the exit code of [`super::removal_report`]. A running core with
/// `harness_hooks` on puts them back, so the uninstall stops the cores first.
pub fn remove_now() -> i32 {
    let layout = match crate::layout::resolve_current() {
        Ok(layout) => layout,
        Err(err) => {
            eprintln!("zookeepr agent hooks remove: {err}");
            return 1;
        }
    };
    let isolated = layout.home.clone().filter(|_| !layout.real_home);
    // The daemon's own choice of home (`daemon_info`).
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .filter(|home| home.is_absolute());
    let home = match (home, &isolated) {
        (Some(home), _) => home,
        (None, Some(isolated)) => isolated.clone(),
        (None, None) => {
            eprintln!("zookeepr agent hooks remove: neither HOME nor USERPROFILE is an absolute path");
            return 1;
        }
    };
    // An isolated instance's dirs do not depend on the login environment.
    let probe = isolated.is_none().then(Probe::detect);
    let real = isolated.is_none().then(|| real_home(&home, probe.as_ref()));
    let instance = layout.home.clone().unwrap_or_else(|| layout.state.clone());
    let done = sync_instance(
        &login_roots(isolated.as_deref(), &home, probe.as_ref()),
        real.as_ref(),
        (&instance, &layout.instance8),
        Os::HOST,
        false,
    );
    let (text, code) = super::removal_report(&done);
    print!("{text}");
    code
}

/// Whether the one-time notice was shown in the instance whose state dir is `state`.
pub fn noticed(state: &Path) -> bool {
    state.join("harness-hooks-noticed").exists()
}

/// Records that the one-time notice was shown.
pub fn set_noticed(state: &Path) {
    if let Err(err) = fs::write(state.join("harness-hooks-noticed"), "") {
        tracing::warn!(%err, "cannot record the session hook notice");
    }
}

#[cfg(test)]
#[path = "sys_tests.rs"]
mod tests;
