//! Start at login (M1.U24, D12; PLAN §Tray and login lifecycle; AC-PKG-17..20, AC-TRAY-24).
//!
//! `app.start_at_login` (default false) registers the app's login launch, `<abs zookeepr-app> --background`, which
//! starts tray-only; false removes it. The registration is reconciled at start and whenever the setting changes:
//!
//! - Windows: `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` value `zookeepr` = `"<exe>" --background`; a
//!   stale value that points elsewhere is rewritten (AC-PKG-17).
//! - Linux: `$XDG_CONFIG_HOME/autostart/zookeepr.desktop` (default `~/.config/autostart/`) marked
//!   `X-Zookeepr-Managed=true`. A file there without the marker is the user's own: never overwritten or deleted
//!   (AC-PKG-18).
//! - Isolated (`ZOOKEEPR_HOME=<h>`): only `<h>/autostart/` is written, never the real login registration
//!   (AC-PKG-19): `zookeepr.desktop` on Linux, `zookeepr.run` (the Run value's text) on Windows.
//!
//! Decisions only; the shell in `ui/window.rs` supplies the [`Store`] over the filesystem and the registry.

use std::io;
use std::path::{Path, PathBuf};

/// The flag of the login launch: start tray-only (AC-PKG-20).
pub const BACKGROUND_FLAG: &str = "--background";
/// The XDG autostart entry's file name.
pub const DESKTOP_FILE: &str = "zookeepr.desktop";
/// The isolated stand-in for the Windows Run value.
pub const RUN_FILE: &str = "zookeepr.run";
/// The Run value's name under [`RUN_KEY`].
pub const RUN_VALUE: &str = "zookeepr";
/// `HKCU\` + this key holds the Run values.
pub const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
/// The line that marks an autostart entry as the app's own.
pub const MARKER: &str = "X-Zookeepr-Managed=true";
/// The line that says that the app made the folder of the entry too: `install.sh --uninstall` removes it when it is empty.
pub const MADE_FOLDER: &str = "X-Zookeepr-Made-Folder=true";
/// The isolated home's registration directory.
pub const ISOLATED_DIR: &str = "autostart";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Linux,
    Windows,
}

/// Where the registration lives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Location {
    /// A file: the XDG autostart entry, or the isolated home's stand-in.
    File(PathBuf),
    /// `HKCU\<RUN_KEY>` value [`RUN_VALUE`].
    RunValue,
}

/// The environment the location follows. Paths are absolute; relative ones are ignored like unset ones.
#[derive(Clone, Copy, Debug, Default)]
pub struct Facts<'a> {
    /// The resolved `ZOOKEEPR_HOME`, when isolated.
    pub zookeepr_home: Option<&'a Path>,
    pub xdg_config_home: Option<&'a Path>,
    /// `$HOME`.
    pub home: Option<&'a Path>,
}

/// The registration's location; `None` when it cannot be placed (Linux without an absolute `$HOME`).
pub fn location(os: Os, facts: &Facts<'_>) -> Option<Location> {
    let absolute = |p: Option<&Path>| p.filter(|p| p.is_absolute()).map(Path::to_path_buf);
    if let Some(h) = absolute(facts.zookeepr_home) {
        let name = match os {
            Os::Linux => DESKTOP_FILE,
            Os::Windows => RUN_FILE,
        };
        return Some(Location::File(h.join(ISOLATED_DIR).join(name)));
    }
    match os {
        Os::Windows => Some(Location::RunValue),
        Os::Linux => absolute(facts.xdg_config_home)
            .or_else(|| absolute(facts.home).map(|h| h.join(".config")))
            .map(|config| Location::File(config.join("autostart").join(DESKTOP_FILE))),
    }
}

/// One `Exec` argument of a desktop entry: quoted when it holds a reserved character, `%` doubled, then
/// escaped as a desktop-entry string (Desktop Entry Specification, "The Exec key").
pub fn exec_arg(arg: &str) -> String {
    const RESERVED: &str = " \t\n\"'\\><~|&;$*?#()`";
    let quoted = if arg.chars().any(|c| RESERVED.contains(c)) {
        let mut q = String::with_capacity(arg.len() + 2);
        q.push('"');
        for c in arg.chars() {
            if matches!(c, '"' | '`' | '$' | '\\') {
                q.push('\\');
            }
            q.push(c);
        }
        q.push('"');
        q
    } else {
        arg.to_owned()
    };
    quoted.replace('%', "%%").replace('\\', "\\\\")
}

/// What the registration holds for the app at `exe`: the desktop entry on Linux, the Run value on Windows.
pub fn entry(os: Os, exe: &str) -> String {
    match os {
        Os::Windows => format!("\"{exe}\" {BACKGROUND_FLAG}"),
        Os::Linux => format!(
            "[Desktop Entry]\nType=Application\nName=zookeepr\nComment=zookeepr in the background\n\
             Exec={} {BACKGROUND_FLAG}\nIcon=zookeepr\nTerminal=false\nX-GNOME-Autostart-enabled=true\n{MARKER}\n",
            exec_arg(exe)
        ),
    }
}

/// Whether an existing registration is the app's: a Run value always is (its name is the app's); a desktop
/// file only with the marker line.
pub fn is_ours(os: Os, existing: &str) -> bool {
    match os {
        Os::Windows => true,
        Os::Linux => existing.lines().any(|line| line.trim() == MARKER),
    }
}

/// What to do with the registration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// It already matches the setting.
    Keep,
    /// Write (create or rewrite) the entry.
    Write,
    /// Delete the entry.
    Remove,
    /// The user's own entry is there: left alone, with a warning.
    Foreign,
}

pub fn plan(os: Os, want: bool, existing: Option<&str>, desired: &str) -> Step {
    match existing {
        Some(current) if !is_ours(os, current) => Step::Foreign,
        Some(_) if !want => Step::Remove,
        Some(current) if current == desired => Step::Keep,
        Some(_) => Step::Write,
        None if want => Step::Write,
        None => Step::Keep,
    }
}

/// The registration storage: files and the Run value.
pub trait Store {
    fn read(&self, at: &Location) -> io::Result<Option<String>>;
    /// Whether the entry's folder is there; there is none to make for a Run value.
    fn has_folder(&self, at: &Location) -> bool;
    /// Creates parent directories as needed.
    fn write(&mut self, at: &Location, contents: &str) -> io::Result<()>;
    fn remove(&mut self, at: &Location) -> io::Result<()>;
}

/// Makes the registration at `at` follow `want` for the app at `exe`, returning what was done.
pub fn reconcile(store: &mut dyn Store, os: Os, at: &Location, want: bool, exe: &str) -> io::Result<Step> {
    let mut desired = entry(os, exe);
    let existing = store.read(at)?;
    let made = match &existing {
        Some(entry) => entry.lines().any(|line| line == MADE_FOLDER),
        None => !store.has_folder(at),
    };
    if os == Os::Linux && made {
        desired.push_str(MADE_FOLDER);
        desired.push('\n');
    }
    let step = plan(os, want, existing.as_deref(), &desired);
    match step {
        Step::Write => store.write(at, &desired)?,
        Step::Remove => store.remove(at)?,
        Step::Keep | Step::Foreign => {}
    }
    Ok(step)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    #[derive(Default)]
    struct Mem {
        entries: BTreeMap<String, String>,
        fail: bool,
        no_folder: bool,
    }

    fn key(at: &Location) -> String {
        match at {
            Location::File(p) => p.display().to_string(),
            Location::RunValue => format!("HKCU\\{RUN_KEY}\\{RUN_VALUE}"),
        }
    }

    impl Store for Mem {
        fn read(&self, at: &Location) -> io::Result<Option<String>> {
            if self.fail {
                return Err(io::Error::other("denied"));
            }
            Ok(self.entries.get(&key(at)).cloned())
        }
        fn has_folder(&self, _: &Location) -> bool {
            !self.no_folder
        }
        fn write(&mut self, at: &Location, contents: &str) -> io::Result<()> {
            self.no_folder = false;
            self.entries.insert(key(at), contents.to_owned());
            Ok(())
        }
        fn remove(&mut self, at: &Location) -> io::Result<()> {
            self.entries.remove(&key(at));
            Ok(())
        }
    }

    const EXE: &str = "/opt/zk/zookeepr-app";

    /// AC-PKG-17: the Run value follows the setting; a stale value is rewritten.
    #[test]
    fn windows_run_value_reconciled() {
        let exe = "C:\\Users\\u\\AppData\\Local\\zookeepr\\zookeepr-app.exe";
        let want = "\"C:\\Users\\u\\AppData\\Local\\zookeepr\\zookeepr-app.exe\" --background";
        let at = Location::RunValue;
        let mut reg = Mem::default();
        assert_eq!(
            reconcile(&mut reg, Os::Windows, &at, true, exe).expect("on"),
            Step::Write
        );
        assert_eq!(reg.entries[&key(&at)], want);
        assert_eq!(
            reconcile(&mut reg, Os::Windows, &at, true, exe).expect("again"),
            Step::Keep
        );
        reg.entries
            .insert(key(&at), "\"D:\\old\\zookeepr-app.exe\" --background".into());
        assert_eq!(
            reconcile(&mut reg, Os::Windows, &at, true, exe).expect("stale"),
            Step::Write
        );
        assert_eq!(reg.entries[&key(&at)], want);
        assert_eq!(
            reconcile(&mut reg, Os::Windows, &at, false, exe).expect("off"),
            Step::Remove
        );
        assert!(reg.entries.is_empty());
        assert_eq!(
            reconcile(&mut reg, Os::Windows, &at, false, exe).expect("off"),
            Step::Keep
        );
        assert_eq!(
            reconcile(&mut reg, Os::Windows, &at, true, exe).expect("on"),
            Step::Write
        );
        assert_eq!(reg.entries[&key(&at)], want);
    }

    /// AC-PKG-18: the desktop entry carries the marker; a file without it is never touched.
    #[test]
    fn xdg_autostart_marker_managed() {
        let at = Location::File("/home/u/.config/autostart/zookeepr.desktop".into());
        let mut fs = Mem::default();
        assert_eq!(reconcile(&mut fs, Os::Linux, &at, true, EXE).expect("on"), Step::Write);
        let text = fs.entries[&key(&at)].clone();
        assert!(text.starts_with("[Desktop Entry]\n"));
        assert!(
            text.lines().any(|l| l == "Exec=/opt/zk/zookeepr-app --background"),
            "{text}"
        );
        assert!(text.lines().any(|l| l == "X-GNOME-Autostart-enabled=true"));
        assert!(text.lines().any(|l| l == MARKER));
        assert!(!text.contains("Hidden=true"));
        assert_eq!(
            reconcile(&mut fs, Os::Linux, &at, true, EXE).expect("again"),
            Step::Keep
        );
        assert_eq!(
            reconcile(&mut fs, Os::Linux, &at, true, "/new/zookeepr-app").expect("moved"),
            Step::Write
        );
        assert_eq!(
            reconcile(&mut fs, Os::Linux, &at, false, EXE).expect("off"),
            Step::Remove
        );
        assert!(fs.entries.is_empty());
        // The user's own file: kept whatever the setting.
        let own = "[Desktop Entry]\nExec=zookeepr-app\n".to_owned();
        fs.entries.insert(key(&at), own.clone());
        assert_eq!(
            reconcile(&mut fs, Os::Linux, &at, true, EXE).expect("own"),
            Step::Foreign
        );
        assert_eq!(
            reconcile(&mut fs, Os::Linux, &at, false, EXE).expect("own"),
            Step::Foreign
        );
        assert_eq!(fs.entries[&key(&at)], own);
    }

    /// Only a folder that the app made is noted, and a rewritten entry keeps the note.
    #[test]
    fn the_entry_says_who_made_its_folder() {
        let at = Location::File("/home/u/.config/autostart/zookeepr.desktop".into());
        for no_folder in [true, false] {
            let mut fs = Mem {
                no_folder,
                ..Mem::default()
            };
            for (exe, step) in [(EXE, Step::Write), (EXE, Step::Keep), ("/new/app", Step::Write)] {
                assert_eq!(reconcile(&mut fs, Os::Linux, &at, true, exe).expect("on"), step);
                let noted = fs.entries[&key(&at)].lines().any(|line| line == MADE_FOLDER);
                assert_eq!(noted, no_folder, "{exe}");
            }
        }
        let mut registry = Mem {
            no_folder: true,
            ..Mem::default()
        };
        reconcile(&mut registry, Os::Windows, &Location::RunValue, true, EXE).expect("on");
        assert_eq!(registry.entries[&key(&Location::RunValue)], entry(Os::Windows, EXE));
    }

    #[test]
    fn reconcile_reports_store_errors() {
        let mut fs = Mem {
            fail: true,
            ..Mem::default()
        };
        assert!(reconcile(&mut fs, Os::Linux, &Location::RunValue, true, EXE).is_err());
        assert!(fs.entries.is_empty());
    }

    #[test]
    fn plan_table() {
        let ours = format!("x\n  {MARKER}  \n");
        assert_eq!(plan(Os::Linux, true, None, "d"), Step::Write);
        assert_eq!(plan(Os::Linux, false, None, "d"), Step::Keep);
        assert_eq!(plan(Os::Linux, true, Some(&ours), &ours), Step::Keep);
        assert_eq!(plan(Os::Linux, true, Some(&ours), "d"), Step::Write);
        assert_eq!(plan(Os::Linux, false, Some(&ours), &ours), Step::Remove);
        assert_eq!(plan(Os::Linux, true, Some("mine"), "mine"), Step::Foreign);
        assert_eq!(plan(Os::Windows, false, Some("anything"), "d"), Step::Remove);
        assert!(is_ours(Os::Windows, ""));
        assert!(!is_ours(Os::Linux, "X-Zookeepr-Managed=false"));
        assert!(!is_ours(Os::Linux, "# X-Zookeepr-Managed=true"));
    }

    /// AC-PKG-19: isolated, only `<h>/autostart/`; otherwise XDG, then `~/.config`.
    #[test]
    fn location_follows_isolation_and_xdg() {
        // Absolute on the host running the test (`Path::is_absolute` follows the host's rules).
        let root = PathBuf::from(if cfg!(windows) { "C:\\" } else { "/" });
        let h = root.join("zk").join("h");
        let home = root.join("home").join("u");
        let xdg = root.join("xc");
        let isolated = Facts {
            zookeepr_home: Some(&h),
            xdg_config_home: Some(&xdg),
            home: Some(&home),
        };
        let real = Facts {
            zookeepr_home: None,
            ..isolated
        };
        let relative_home = Facts {
            zookeepr_home: Some(Path::new("h")),
            home: Some(Path::new("u")),
            xdg_config_home: Some(Path::new("x")),
        };

        // Windows: the HKCU Run value, or `<h>\autostart\zookeepr.run` when isolated; a relative
        // `ZOOKEEPR_HOME` is not an isolated home.
        assert_eq!(
            location(Os::Windows, &isolated),
            Some(Location::File(h.join("autostart").join("zookeepr.run")))
        );
        assert_eq!(location(Os::Windows, &real), Some(Location::RunValue));
        assert_eq!(location(Os::Windows, &Facts::default()), Some(Location::RunValue));
        assert_eq!(location(Os::Windows, &relative_home), Some(Location::RunValue));

        // Linux: `<h>/autostart/zookeepr.desktop` when isolated, else XDG, else `~/.config`; nothing without an
        // absolute home.
        assert_eq!(
            location(Os::Linux, &isolated),
            Some(Location::File(h.join("autostart").join("zookeepr.desktop")))
        );
        assert_eq!(
            location(Os::Linux, &real),
            Some(Location::File(xdg.join("autostart").join("zookeepr.desktop")))
        );
        let no_xdg = Facts {
            xdg_config_home: Some(Path::new("rel")),
            ..real
        };
        assert_eq!(
            location(Os::Linux, &no_xdg),
            Some(Location::File(
                home.join(".config").join("autostart").join("zookeepr.desktop")
            ))
        );
        assert_eq!(location(Os::Linux, &Facts::default()), None);
        assert_eq!(location(Os::Linux, &relative_home), None);
    }

    #[test]
    fn exec_arg_quotes_reserved_characters() {
        assert_eq!(exec_arg("/opt/zk/zookeepr-app"), "/opt/zk/zookeepr-app");
        assert_eq!(exec_arg("/opt/my zk/app"), "\"/opt/my zk/app\"");
        // `"` `$` `` ` `` `\` are backslash-escaped inside quotes, then every `\` is doubled for the string.
        assert_eq!(exec_arg("/a\"b"), "\"/a\\\\\"b\"");
        assert_eq!(exec_arg("/a$b"), "\"/a\\\\$b\"");
        assert_eq!(exec_arg("/a`b"), "\"/a\\\\`b\"");
        assert_eq!(exec_arg("/a\\b"), "\"/a\\\\\\\\b\"");
        assert_eq!(exec_arg("/a'b"), "\"/a'b\"");
        assert_eq!(exec_arg("/100%"), "/100%%");
        assert_eq!(exec_arg("/100% x"), "\"/100%% x\"");
    }

    #[test]
    fn entries() {
        assert_eq!(entry(Os::Windows, "C:\\z.exe"), "\"C:\\z.exe\" --background");
        let linux = entry(Os::Linux, "/opt/my zk/app");
        assert!(
            linux.lines().any(|l| l == "Exec=\"/opt/my zk/app\" --background"),
            "{linux}"
        );
        assert!(is_ours(Os::Linux, &linux));
    }
}
