//! IO of the session hooks ([`super`]): reads and rewrites the harness config files (through a temp file and a
//! rename, so a harness starting meanwhile never reads half a file). A file that is a symlink (a dotfile
//! manager's) is rewritten where it points, so the link stays, and a rewritten file keeps its permissions (Unix
//! mode and group, Windows ACL); the temp file is private until then. A read-only file is left as it is. Every
//! failure is logged and skips that harness; nothing here stops the daemon. Also the records of the instances
//! keeping the shared hook ([`owners`]).

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use zookeepr_proto::variables::{Named, Secret};

use super::super::harness::{self, Hook, Mark};
use super::super::setup::HookPart;
use super::owners::{self, Record};
use super::plugin::{self, Unlisted};
use super::{Roots, codex, ext, group, install, jsonc, others, ours, uninstall};
use crate::env::Probe;
use crate::ipc::platform;
use crate::term::spawn::Os;

/// What an install or removal did to one harness.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Done {
    /// Installed or updated now.
    Installed,
    /// Ours was there already, as it should be.
    Kept,
    Removed,
    /// There was nothing to remove.
    Absent,
    /// Left as it is: another instance keeps the hook there ([`owners`]).
    Shared,
    /// Its file could not be read, parsed or written (logged): one plain sentence saying which and why.
    Failed(String),
}

/// What an install or removal did to `harness`'s hook in the config dir `dir`.
pub type Synced = (Mark, PathBuf, Done);

/// What has to be written so that a harness's hook is there, or gone.
struct Plan {
    /// Each file with its new text, `None` where it goes; empty when all is as it should be.
    files: Vec<(PathBuf, Option<String>)>,
    /// Our hook is there now, in whatever version.
    held: bool,
    /// The folders of the file that go with it when nothing else is in them, the innermost first.
    folders: Vec<PathBuf>,
}

/// `path`'s file and what is wrong with it, as the user reads it.
fn refused(path: &Path, what: &str) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
    format!("{name} {what}")
}

fn unreadable(path: &Path, err: &io::Error) -> String {
    refused(path, &format!("cannot be read: {err}"))
}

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

/// Whether the hook file text `text` holds a handler of ours.
fn holds_ours(text: Option<&str>) -> bool {
    text.is_some_and(|text| jsonc::parse(text).is_ok_and(|root| !ours(&root).is_empty()))
}

/// The hook file `path` holding `text` with our handler for `harness` (`on`) or without: its new text, if any.
fn hook_text(harness: &Mark, path: &Path, text: Option<&str>, os: Os, on: bool) -> Result<Option<String>, String> {
    match (on, text) {
        (true, text) => install(text, &group(harness, os)),
        (false, Some(text)) => uninstall(text),
        (false, None) => Ok(None),
    }
    .map_err(|jsonc::Malformed| refused(path, "is not a JSON object"))
}

/// `harness`'s `settings.json` in `dir`.
fn settings_json(harness: &Mark, dir: &Path, os: Os, on: bool) -> Result<Plan, String> {
    let path = dir.join("settings.json");
    let text = read(&path).map_err(|err| unreadable(&path, &err))?;
    let held = holds_ours(text.as_deref());
    let new = hook_text(harness, &path, text.as_deref(), os, on)?;
    Ok(Plan {
        files: new.into_iter().map(|new| (path.clone(), Some(new))).collect(),
        held,
        folders: Vec::new(),
    })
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

fn canonical(dir: &Path) -> PathBuf {
    plain(fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf()))
}

/// Whether `a` and `b` name one folder, however each is spelled (a symlink, a junction, letter case on Windows).
pub fn same_dir(a: &Path, b: &Path) -> bool {
    a == b || canonical(a) == canonical(b)
}

/// The folders of `dirs`, each once, by the first name it has there, with every name Codex may have keyed its trust
/// there by: as written (`~/.codex`), and canonical (a `CODEX_HOME`).
fn folders(dirs: &[PathBuf]) -> Vec<(&Path, Vec<PathBuf>)> {
    let mut folders: Vec<(&Path, PathBuf, Vec<PathBuf>)> = Vec::new();
    for dir in dirs {
        let real = canonical(dir);
        match folders.iter_mut().find(|(_, known, _)| *known == real) {
            Some((_, _, names)) if names.contains(dir) => {}
            Some((_, _, names)) => names.push(dir.clone()),
            None => folders.push((dir, real.clone(), owners::union(&[std::slice::from_ref(dir), &[real]]))),
        }
    }
    folders.into_iter().map(|(dir, _, names)| (dir, names)).collect()
}

/// `harness`'s `hooks.json` and the trust in `config.toml` in `dir` ([`codex`]), whose keys name it as `names` do
/// (one when installing). A `config.toml` the trust cannot be recorded in leaves both files alone.
fn trusted_hooks(harness: &Mark, dir: &Path, names: &[PathBuf], os: Os, on: bool) -> Result<Plan, String> {
    let hooks_path = dir.join("hooks.json");
    let config_path = dir.join("config.toml");
    let hooks = read(&hooks_path).map_err(|err| unreadable(&hooks_path, &err))?;
    let config = read(&config_path)
        .map_err(|err| unreadable(&config_path, &err))?
        .unwrap_or_default();
    let named: Vec<PathBuf> = names.iter().map(|name| name.join("hooks.json")).collect();
    let trust_in =
        |text: &str| -> Vec<(String, String)> { named.iter().flat_map(|path| codex_trust(path, text)).collect() };
    let before = hooks.as_deref().map(trust_in).unwrap_or_default();
    let untrustable = || refused(&config_path, "cannot be read as Codex's settings");
    codex::trust(&config, &[], &[], &[]).map_err(|_| untrustable())?;
    let new = hook_text(harness, &hooks_path, hooks.as_deref(), os, on)?;
    let now = new.as_deref().or(hooks.as_deref()).unwrap_or_default();
    let (was, is) = (others(hooks.as_deref().unwrap_or_default()), others(now));
    let moved: Vec<(String, String)> = named.iter().flat_map(|path| codex::moves(path, &was, &is)).collect();
    let trusted = if on { trust_in(now) } else { Vec::new() };
    let gone: Vec<String> = before.iter().map(|(key, _)| key.clone()).collect();
    let config = if on {
        codex::trust(&config, &trusted, &gone, &moved)
    } else {
        codex::untrust(&config, &before, &moved)
    }
    .map_err(|_| untrustable())?;
    let files = [(hooks_path, new), (config_path, config)];
    Ok(Plan {
        files: files
            .into_iter()
            .filter_map(|(path, new)| Some((path, Some(new?))))
            .collect(),
        held: holds_ours(hooks.as_deref()),
        folders: Vec::new(),
    })
}

/// `harness`'s extension file `path`.
fn extension(harness: &Mark, path: PathBuf, on: bool) -> Result<Plan, String> {
    let current = read(&path).map_err(|err| unreadable(&path, &err))?;
    if current.as_deref().is_some_and(|text| !ext::is_ours(text)) {
        return Err(refused(&path, "there is not zookeepr's"));
    }
    let text = on.then(|| ext::text(harness));
    Ok(Plan {
        held: current.is_some(),
        files: if current == text {
            Vec::new()
        } else {
            vec![(path, text)]
        },
        folders: Vec::new(),
    })
}

/// `harness`'s plugin in the config dir `dir` and its entry in the settings that list it ([`plugin`]), which goes first: a
/// listed plugin without its file is an error to the harness.
fn tui_plugin(harness: &Mark, dir: &Path, on: bool) -> Result<Plan, String> {
    let file = hook_file(Hook::TuiPlugin, dir);
    let folders = file.ancestors().skip(1).take(plugin::DIR.len());
    let folders = folders.map(Path::to_path_buf).collect();
    let config = dir.join(plugin::CONFIG);
    let text = read(&config).map_err(|err| unreadable(&config, &err))?;
    let unusable = |jsonc::Malformed| refused(&config, "cannot be read as a list of plugins");
    let listed = if on {
        plugin::list(text.as_deref()).map_err(unusable)?.map(Some)
    } else {
        match plugin::unlist(text.as_deref().unwrap_or_default()).map_err(unusable)? {
            Unlisted::Absent => None,
            Unlisted::Text(text) => Some(Some(text)),
            Unlisted::Empty => Some(None),
        }
    };
    let mut plan = extension(harness, file, on)?;
    let listed = listed.map(|text| (config, text));
    if on {
        plan.files.extend(listed);
    } else {
        plan.files.splice(0..0, listed);
        plan.folders = folders;
    }
    Ok(plan)
}

/// `harness`'s file in the folder of hooks of the config dir `dir`; a folder it was alone in goes with it.
fn hooks_file(harness: &Mark, dir: &Path, on: bool) -> Result<Plan, String> {
    let mut plan = extension(harness, hook_file(Hook::HooksFile, dir), on)?;
    if !on {
        plan.folders = vec![dir.join(ext::HOOKS_DIR)];
    }
    Ok(plan)
}

/// What `harness`'s hook in `dir`, which Codex's trust names as `names` do, needs to be there (`on`) or gone. Checked
/// as a whole before anything is written: a hook without its trust would not run, one removed would leave it.
fn plan(harness: &Mark, dir: &Path, names: &[PathBuf], os: Os, on: bool) -> Result<Plan, String> {
    let plan = match harness.hook {
        Some((Hook::SettingsJson, _)) => settings_json(harness, dir, os, on),
        Some((Hook::TrustedHooksJson, _)) => trusted_hooks(harness, dir, names, os, on),
        Some((hook @ Hook::Extension, _)) => extension(harness, hook_file(hook, dir), on),
        Some((Hook::TuiPlugin, _)) => tui_plugin(harness, dir, on),
        Some((Hook::HooksFile, _)) => hooks_file(harness, dir, on),
        None => Ok(Plan {
            files: Vec::new(),
            held: false,
            folders: Vec::new(),
        }),
    }?;
    match plan.files.iter().find(|(path, new)| new.is_some() && read_only(path)) {
        Some((path, _)) => Err(refused(path, "is read-only")),
        None => Ok(plan),
    }
}

/// Writes what `plan` says for `harness`'s hook in `dir`.
fn carry_out(harness: &Mark, dir: &Path, plan: Result<Plan, String>, on: bool) -> Done {
    let written = plan.and_then(|plan| {
        for (path, new) in &plan.files {
            match (new, path.parent()) {
                (Some(text), Some(parent)) => fs::create_dir_all(parent).and_then(|()| write(path, text)),
                (Some(text), None) => write(path, text),
                (None, _) => fs::remove_file(path),
            }
            .map_err(|err| refused(path, &format!("cannot be changed: {err}")))?;
        }
        for folder in &plan.folders {
            // Never a link, which Windows would remove whatever it leads to; not when the user keeps something there.
            if !fs::symlink_metadata(folder).is_ok_and(|meta| meta.is_dir()) || fs::remove_dir(folder).is_err() {
                break;
            }
        }
        Ok(!plan.files.is_empty())
    });
    match (written, on) {
        (Ok(true), true) => Done::Installed,
        (Ok(false), true) => Done::Kept,
        (Ok(true), false) => Done::Removed,
        (Ok(false), false) => Done::Absent,
        (Err(why), _) => {
            tracing::warn!(harness = harness.key, dir = %dir.display(), "session hook not changed: {why}");
            Done::Failed(why)
        }
    }
}

/// The file in the config dir `dir` that a hook installed as `hook` is in.
fn hook_file(hook: Hook, dir: &Path) -> PathBuf {
    match hook {
        Hook::SettingsJson => dir.join("settings.json"),
        Hook::TrustedHooksJson => dir.join("hooks.json"),
        Hook::Extension => dir.join(ext::FILE),
        Hook::HooksFile => dir.join(ext::HOOKS_DIR).join(ext::HOOKS_FILE),
        Hook::TuiPlugin => plugin::DIR
            .iter()
            .fold(dir.to_path_buf(), |dir, step| dir.join(step))
            .join(plugin::FILE),
    }
}

/// Whether `harness`'s hook file in `dir` holds our entry: removing it there would change the file, or (an unread
/// or broken file that names it) it cannot be told.
fn holds(harness: &Mark, dir: &Path) -> bool {
    let Some((hook, _)) = harness.hook else {
        return false;
    };
    let listed = || {
        let text = read(&dir.join(plugin::CONFIG)).ok().flatten();
        text.is_some_and(|text| plugin::unlist(&text).is_ok_and(|left| left != Unlisted::Absent))
    };
    match read(&hook_file(hook, dir)) {
        Ok(None) => hook == Hook::TuiPlugin && listed(),
        Ok(Some(text)) if matches!(hook, Hook::Extension | Hook::TuiPlugin | Hook::HooksFile) => {
            ext::is_of(&text, harness)
        }
        Ok(Some(text)) => match uninstall(&text) {
            Ok(changed) => changed.is_some(),
            Err(jsonc::Malformed) => text.contains("report-session") || text.contains("-EncodedCommand"),
        },
        Err(_) => true,
    }
}

/// The name Codex gives its home `dir` of `roots` in the trust of a hook installed there.
fn codex_name(roots: &Roots, dir: &Path) -> PathBuf {
    if roots.codex_canonical {
        canonical(dir)
    } else {
        dir.to_path_buf()
    }
}

/// `harness`'s hook in `roots` as it is on disk, and its file; writes nothing. `None`: none belongs there.
pub fn inspect(roots: &Roots, os: Os, harness: &Mark) -> Option<(HookPart, PathBuf)> {
    let (hook, dir) = harness.hook?;
    let dir = dir(roots)?;
    let part = match plan(harness, dir, &[codex_name(roots, dir)], os, true) {
        Ok(plan) if plan.files.is_empty() => HookPart::Current,
        Ok(plan) if plan.held => HookPart::Outdated,
        Ok(_) => HookPart::Missing,
        Err(why) => HookPart::Failed {
            why,
            ours: holds(harness, dir),
        },
    };
    Some((part, hook_file(hook, dir)))
}

/// The file of `harness`'s hook in `roots` while our entry is in it.
pub fn held(roots: &Roots, harness: &Mark) -> Option<PathBuf> {
    let (hook, dir) = harness.hook?;
    let dir = dir(roots)?;
    holds(harness, dir).then(|| hook_file(hook, dir))
}

/// Installs our session hooks of `harnesses` in `roots` on `os`, making a config dir its harness has not made yet;
/// returns what happened to each with a hook.
fn install_all(roots: &Roots, os: Os, harnesses: &[Mark]) -> Vec<Synced> {
    owners::dirs(roots, harnesses)
        .into_iter()
        .map(|(harness, dir)| {
            // First the dir: Codex's trust names it by its canonical path.
            let made = fs::create_dir_all(&dir).map_err(|err| refused(&dir, &format!("cannot be made: {err}")));
            let plan = made.and_then(|()| plan(&harness, &dir, &[codex_name(roots, &dir)], os, true));
            let done = carry_out(&harness, &dir, plan, true);
            (harness, dir, done)
        })
        .collect()
}

/// Removes our session hooks of `harnesses` from each of `dirs` that holds one, but leaves those in `kept`
/// ([`owners::kept`]) as they are; returns what happened to each hook found.
fn remove_all(dirs: &[PathBuf], os: Os, kept: &[PathBuf], harnesses: &[Mark]) -> Vec<Synced> {
    let mut all = Vec::new();
    for (dir, names) in folders(dirs) {
        let shared = kept.iter().any(|kept| same_dir(kept, dir));
        for harness in harnesses.iter().filter(|harness| holds(harness, dir)) {
            let done = if shared {
                Done::Shared
            } else {
                carry_out(harness, dir, plan(harness, dir, &names, os, false), false)
            };
            all.push((*harness, dir.to_path_buf(), done));
        }
    }
    all
}

/// The config dirs of `roots` the hooks of `harnesses` go to.
fn config_dirs(roots: &Roots, harnesses: &[Mark]) -> Vec<PathBuf> {
    owners::dirs(roots, harnesses).into_iter().map(|(_, dir)| dir).collect()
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
    super::login(isolated, home, &|name| login_var(probe, name))
}

/// The config dirs that an agent in `cwd` finds in a terminal of that instance with `folders` of the user's own variables
/// ([`harness::folders`](crate::agent::harness::folders)): those first, taken as they are written, then the login
/// environment's.
pub fn terminal_roots(
    isolated: Option<&Path>,
    home: &Path,
    probe: Option<&Probe>,
    (folders, cwd): (&Named, &Path),
) -> Roots {
    // An empty one counts as none to every harness.
    let value = |name: &str| folders.get(name).map(Secret::reveal).filter(|value| !value.is_empty());
    let own = |name: &str| value(name).map(|dir| cwd.join(dir));
    let own_home = own(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    // Another home has nothing of the instance's own folders.
    let isolated = isolated.filter(|_| own_home.is_none());
    super::roots(isolated, own_home.as_deref().unwrap_or(home), &|name| {
        if !folders.contains_key(name) {
            return login_var(probe, name).filter(|_| isolated.is_none());
        }
        // The one that is a name, not a path.
        if name == "PI_CONFIG_DIR" {
            return value(name).map(str::to_owned);
        }
        own(name).map(|dir| dir.to_string_lossy().into_owned())
    })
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

/// Of the config dirs of `roots`, those another live instance than `mine` keeps the shared hook in.
pub fn kept_elsewhere(roots: &Roots, real: &RealHome, mine: &str) -> Vec<PathBuf> {
    let every: Vec<Mark> = harness::marks().collect();
    let dirs = config_dirs(roots, &every);
    owners::kept(&records(&real.registry, mine, &dirs), &|home| home.exists())
}

/// Installs the hooks of `harnesses` for an instance (`instance` its home, `instance8` its hash) whose config dirs
/// are `roots`. An isolated one (`real` `None`) records nothing. One using the real home records every dir it keeps
/// a hook in, an earlier start's while the hook is still there, and holds the registry's [`lock`] from its record
/// change through its hook edits, so another one's removal never takes an entry this one registered for meanwhile.
pub fn install_hooks(
    roots: &Roots,
    real: Option<&RealHome>,
    (instance, instance8): (&Path, &str),
    os: Os,
    harnesses: &[Mark],
) -> Vec<Synced> {
    let Some(RealHome { registry, .. }) = real else {
        return install_all(roots, os, harnesses);
    };
    let _held = lock(registry);
    let mut earlier = recorded(registry, instance8);
    earlier.retain(|dir| harness::marks().any(|harness| holds(&harness, dir)));
    let dirs = owners::union(&[&config_dirs(roots, harnesses), &earlier]);
    set_record(registry, instance8, Some(&Record::new(instance, dirs)));
    install_all(roots, os, harnesses)
}

/// Removes the hooks of `harnesses` of an instance, as [`install_hooks`] names it. An isolated one touches only its
/// own dirs. One using the real home removes from the recorded, current and default dirs, leaving what another live
/// instance keeps; its record keeps the dirs of its other harnesses, and one it could not change for the next removal.
pub fn remove_hooks(
    roots: &Roots,
    real: Option<&RealHome>,
    (instance, instance8): (&Path, &str),
    os: Os,
    harnesses: &[Mark],
) -> Vec<Synced> {
    let current = config_dirs(roots, harnesses);
    let Some(RealHome { registry, defaults }) = real else {
        return remove_all(&current, os, &[], harnesses);
    };
    let _held = lock(registry);
    let earlier = recorded(registry, instance8);
    let dirs = owners::union(&[&current, &earlier, &config_dirs(defaults, harnesses)]);
    let kept = owners::kept(&records(registry, instance8, &dirs), &|home| home.exists());
    let done = remove_all(&dirs, os, &kept, harnesses);
    let still_ours = |dir: &PathBuf| {
        let mut rest = harness::marks().filter(|harness| !harnesses.contains(harness));
        rest.any(|harness| holds(&harness, dir))
    };
    let failed: Vec<PathBuf> = done
        .iter()
        .filter(|(_, _, done)| matches!(done, Done::Failed(_)))
        .map(|(_, dir, _)| dir.clone())
        .collect();
    let others: Vec<PathBuf> = earlier.into_iter().filter(still_ours).collect();
    let left = owners::union(&[&failed, &others]);
    let record = (!left.is_empty()).then(|| Record::new(instance, left));
    set_record(registry, instance8, record.as_ref());
    done
}

#[cfg(test)]
#[path = "sys_tests.rs"]
mod tests;
