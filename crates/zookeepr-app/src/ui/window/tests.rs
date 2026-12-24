use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use super::*;
use crate::conn::Before;
use crate::vm::config::FileStamp;
use crate::wsl::{self, Lxss, LxssKey, WslHost};

/// `config.toml` in memory, with a settable mtime.
#[derive(Clone, Default)]
struct MemFs(Rc<RefCell<Option<(SystemTime, String)>>>);

impl MemFs {
    fn put(&self, secs: u64, text: &str) {
        *self.0.borrow_mut() = Some((SystemTime::UNIX_EPOCH + Duration::from_secs(secs), text.to_owned()));
    }
}

impl ConfigFs for MemFs {
    fn stamp(&self, path: &Path) -> io::Result<Stamp> {
        Ok(self.0.borrow().as_ref().map(|(modified, text)| FileStamp {
            modified: *modified,
            len: text.len() as u64,
            at: path.to_path_buf(),
        }))
    }

    fn read(&self, _: &Path) -> io::Result<Option<String>> {
        Ok(self.0.borrow().as_ref().map(|(_, t)| t.clone()))
    }

    fn create_new(&self, _: &Path, _: &str) -> io::Result<()> {
        Err(io::Error::from(io::ErrorKind::AlreadyExists))
    }

    fn replace(&self, _: &Path, read: &Stamp, contents: &str) -> io::Result<bool> {
        let written = read.as_ref().map_or(SystemTime::UNIX_EPOCH, |s| s.modified) + Duration::from_secs(1);
        *self.0.borrow_mut() = Some((written, contents.to_owned()));
        Ok(true)
    }
}

/// The AC-WSL-20 registry: `Ubuntu` (default), `Debian`, `my-docker-desktop` and Docker Desktop's two.
struct Registry;

impl WslHost for Registry {
    fn read_lxss(&self) -> Option<Lxss> {
        let key = |guid: &str, name: &str| LxssKey {
            guid: guid.to_owned(),
            name: Some(name.to_owned()),
            version: Some(2),
            state: Some(1),
            run_oobe: None,
        };
        Some(Lxss {
            default_guid: Some("{1}".to_owned()),
            subkeys: vec![
                key("{1}", "Ubuntu"),
                key("{2}", "Debian"),
                key("{3}", "docker-desktop"),
                key("{4}", "docker-desktop-data"),
                key("{5}", "my-docker-desktop"),
            ],
        })
    }

    fn service_present(&self) -> bool {
        true
    }

    fn list_quiet(&self) -> Result<Vec<u8>, String> {
        Err("not expected: the registry answered".to_owned())
    }

    fn list_running(&self) -> Result<Vec<u8>, String> {
        Err("not expected: discovery does not query running state".to_owned())
    }
}

fn ids(config: &AppConfig) -> Vec<String> {
    config
        .environments(Launch::native(PathBuf::from("zookeepr")))
        .into_iter()
        .map(|spec| spec.id)
        .collect()
}

/// AC-WSL-20, AC-RAIL-22: the environments are native then the registry's distros minus `docker-desktop*`
/// and `[environments] hidden`; a reload that drops the entry brings the distro back without rediscovery.
#[test]
fn environments_list_registry_distros_minus_hidden_and_docker_desktop() {
    let fs = MemFs::default();
    fs.put(1, "[environments]\nhidden = [\"wsl:Debian\"]\n");
    let paths = ConfigPaths::new(Path::new("/h/config"), Path::new("/h/state"));
    let discovered = wsl::discover(&Registry, &[]);
    let mut config = AppConfig::new(Box::new(fs.clone()), paths, wsl::rail_distros(&discovered.distros));
    assert_eq!(ids(&config), ["native", "wsl:Ubuntu", "wsl:my-docker-desktop"]);
    let specs = config.environments(Launch::native(PathBuf::from("zookeepr")));
    assert!(specs[0].launch.is_some(), "the native core is launched");
    let deployed: Vec<Option<&str>> = specs[1..]
        .iter()
        .map(|s| match s.launch.as_ref()?.deploy.as_ref()? {
            Before::Distro(deploy) => Some(deploy.label.as_str()),
            Before::Server(_) => None,
        })
        .collect();
    assert_eq!(
        deployed,
        [Some("Ubuntu"), Some("my-docker-desktop")],
        "each distro deploys its core, then bridges"
    );
    assert_eq!(specs[1].name, "Ubuntu");
    let registered: Vec<&str> = config.distros().iter().map(|d| d.name.as_str()).collect();
    assert_eq!(
        registered,
        ["Ubuntu", "Debian", "my-docker-desktop"],
        "hidden kept for the rail"
    );

    fs.put(2, "[environments]\nhidden = []\n");
    assert!(config.check(Trigger::Focus));
    assert_eq!(config.generation(), 1);
    assert_eq!(
        ids(&config),
        ["native", "wsl:Ubuntu", "wsl:Debian", "wsl:my-docker-desktop"]
    );
    assert!(!config.check(Trigger::Focus), "unchanged mtime: nothing reloaded");
    assert_eq!(config.generation(), 1);
}

/// AC-RAIL-22: a distro hidden under another case (`wsl:ubuntu`) gets no launch although it runs; it stays registered,
/// so a reload that drops the entry connects it without rediscovery.
#[test]
fn a_hidden_running_distro_gets_no_launch_and_stays_for_a_reload() {
    let fs = MemFs::default();
    fs.put(
        1,
        "[environments]\nhidden = [\"wsl:ubuntu\", \"wsl:MY-DOCKER-DESKTOP\"]\n",
    );
    let paths = ConfigPaths::new(Path::new("/h/config"), Path::new("/h/state"));
    let mut distros = wsl::rail_distros(&wsl::discover(&Registry, &[]).distros);
    distros[0].state = crate::vm::rail::EnvState::Connected;
    let mut config = AppConfig::new(Box::new(fs.clone()), paths, distros);
    assert_eq!(ids(&config), ["native", "wsl:Debian"]);
    assert_eq!(config.distros()[0].name, "Ubuntu");

    fs.put(2, "[environments]\nhidden = []\n");
    assert!(config.check(Trigger::Focus));
    assert_eq!(
        ids(&config),
        ["native", "wsl:Ubuntu", "wsl:Debian", "wsl:my-docker-desktop"]
    );
}

/// `core.settings` per environment: a distro core always takes `[shell] unix`; the native core this OS's.
#[test]
fn settings_follow_the_core_os() {
    let fs = MemFs::default();
    fs.put(
        1,
        "[shell]\nwindows = \"pwsh.exe\"\nunix = \"/bin/fish\"\n[terminal]\nscrollback_lines = 100\n",
    );
    let paths = ConfigPaths::new(Path::new("/h/config"), Path::new("/h/state"));
    let config = AppConfig::new(Box::new(fs), paths, Vec::new());
    let native = if cfg!(windows) { "pwsh.exe" } else { "/bin/fish" };
    let settings = |env| config.settings_for(env).expect("a usable file");
    assert_eq!(settings(NATIVE_ID).shell, native);
    assert_eq!(settings("wsl:Ubuntu").shell, "/bin/fish");
    assert_eq!(
        settings("ssh:build").shell,
        "auto",
        "a path of this computer is none there"
    );
    assert_eq!(settings(NATIVE_ID).scrollback.lines, 100);
}

/// AC-CONFIG-03: a file that is unusable at the app's start gives no core settings and follows nothing; once fixed,
/// all of it counts as new, also what equals the defaults that stood in for it.
#[test]
fn an_unusable_file_at_start_gives_no_settings_until_it_is_fixed() {
    let fs = MemFs::default();
    fs.put(1, "[app\nstart_at_login = false\n");
    let paths = ConfigPaths::new(Path::new("/h/config"), Path::new("/h/state"));
    let mut config = AppConfig::new(Box::new(fs.clone()), paths, Vec::new());
    assert_eq!(config.settings_for(NATIVE_ID), None);
    assert_eq!(config.settings_for("wsl:Ubuntu"), None);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let log = seen.clone();
    config.set_on_applied(Box::new(move |_, diff| log.borrow_mut().push(diff.clone())));
    assert!(!config.check(Trigger::Action), "still broken");
    assert_eq!(config.settings_for(NATIVE_ID), None);
    fs.put(2, "[terminal]\nscrollback_lines = 100\n");
    assert!(config.check(Trigger::Focus));
    assert_eq!(*seen.borrow(), [ConfigDiff::all()]);
    assert_eq!(config.settings_for(NATIVE_ID).map(|s| s.scrollback.lines), Some(100));
    // Broken again later: the settings of the last good file stay, for the cores too.
    fs.put(3, "[terminal");
    assert!(!config.check(Trigger::Focus));
    assert_eq!(config.settings_for(NATIVE_ID).map(|s| s.scrollback.lines), Some(100));
}

/// An applied reload runs the hook with the changed sections (the login registration follows `[app]`); a
/// broken file keeps the previous settings and runs nothing.
#[test]
fn applied_reloads_run_the_hook_and_failed_ones_do_not() {
    let fs = MemFs::default();
    fs.put(1, "");
    let paths = ConfigPaths::new(Path::new("/h/config"), Path::new("/h/state"));
    let mut config = AppConfig::new(Box::new(fs.clone()), paths, Vec::new());
    let seen = Rc::new(RefCell::new(Vec::new()));
    let log = seen.clone();
    config.set_on_applied(Box::new(move |c, diff| {
        log.borrow_mut()
            .push((c.app.start_at_login, diff.contains(Section::App)))
    }));
    fs.put(2, "[app]\nstart_at_login = false\n");
    assert!(config.check(Trigger::Focus));
    fs.put(3, "[app\n");
    assert!(!config.check(Trigger::Focus));
    assert!(
        !config.config().app.start_at_login,
        "the previous settings stay in force"
    );
    assert!(!config.check(Trigger::Action), "still broken");
    fs.put(4, "[app]\nstart_at_login = false\n");
    assert!(config.check(Trigger::Action));
    assert_eq!(*seen.borrow(), [(false, true), (false, false)]);
    assert_eq!(config.generation(), 2);
}

/// AC-SEC-19.
#[cfg(unix)]
#[test]
fn the_app_closes_its_state_dir_to_others() {
    use std::os::unix::fs::PermissionsExt as _;
    let root = std::env::temp_dir().join(format!("zk-app-state-{}", std::process::id()));
    let state = root.join("zookeepr");
    let mode = || fs::metadata(&state).unwrap().permissions().mode() & 0o777;
    sys_state_dir(&state, true).unwrap();
    assert_eq!(mode(), 0o700);
    for (own, left) in [(false, 0o755), (true, 0o700)] {
        fs::set_permissions(&state, fs::Permissions::from_mode(0o755)).unwrap();
        sys_state_dir(&state, own).unwrap();
        assert_eq!(mode(), left);
    }
    fs::remove_dir_all(&root).unwrap();
}
