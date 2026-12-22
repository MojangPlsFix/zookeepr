//! Whether an install is the user's own, which its updater may replace, or belongs to a package manager or to root.
//! Decided from the program's resolved path; whatever is not clearly the user's gets text instead of an update.
//! Pure: [`super::sys`] resolves the path and its owner.

use zookeepr_proto::update::Manual;

/// What is known of an installed program.
#[derive(Clone, Copy)]
pub struct Facts<'a> {
    /// The program's file with every link resolved.
    pub file: &'a str,
    pub windows: bool,
    /// Unix: the file and its folder belong to this user. Windows: the file is under one of the user's own folders.
    pub own: bool,
    /// Whether a program is at this path (the system's package managers).
    pub exists: &'a dyn Fn(&str) -> bool,
}

/// The folders only root or a package manager fills, whoever runs the core (a distro's only user may be root).
const SYSTEM: [&str; 7] = ["/usr/", "/opt/", "/bin/", "/sbin/", "/lib/", "/lib64/", "/snap/"];

/// Version managers that keep each version in a folder of its own, by the folders they use. Their tool names are not
/// in the path, so no command is offered.
const VERSION_MANAGERS: [(&str, &str); 4] = [
    ("mise", "/mise/installs/"),
    ("asdf", "/.asdf/installs/"),
    ("Volta", "/.volta/"),
    ("Volta", "/volta/tools/"),
];

/// The part of `path` after `marker` up to the next `/`, compared without case.
fn after<'a>(path: &'a str, marker: &str) -> Option<&'a str> {
    let at = path.to_ascii_lowercase().find(&marker.to_ascii_lowercase())? + marker.len();
    path.get(at..)?.split('/').next().filter(|name| !name.is_empty())
}

/// The npm package `path` lies in: what follows its last `node_modules/`.
fn npm_package(path: &str) -> Option<String> {
    let (_, rest) = path.rsplit_once("/node_modules/")?;
    let mut parts = rest.split('/');
    let first = parts.next().filter(|name| !name.is_empty())?;
    match first.strip_prefix('@') {
        Some(_) => Some(format!("{first}/{}", parts.next()?)),
        None => Some(first.to_owned()),
    }
}

/// `word` for a POSIX shell.
fn quoted(word: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "/._-+@:=".contains(c);
    if !word.is_empty() && word.chars().all(plain) {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

fn manual(reason: impl Into<String>, command: Option<String>) -> Option<Manual> {
    Some(Manual {
        reason: reason.into(),
        command,
    })
}

/// The command of the system's package manager that updates the package owning `file`.
fn system_command(file: &str, exists: &dyn Fn(&str) -> bool) -> Option<(&'static str, String)> {
    let file = quoted(file);
    let known: [(&str, &str, String); 4] = [
        ("/usr/bin/pacman", "pacman", "sudo pacman -Syu".to_owned()),
        (
            "/usr/bin/dpkg",
            "apt",
            format!("sudo apt update && sudo apt install --only-upgrade \"$(dpkg -S {file} | cut -d: -f1)\""),
        ),
        (
            "/usr/bin/dnf",
            "dnf",
            format!("sudo dnf upgrade \"$(rpm -qf --qf '%{{NAME}}' {file})\""),
        ),
        ("/sbin/apk", "apk", "sudo apk upgrade --update-cache".to_owned()),
    ];
    known
        .into_iter()
        .find(|(program, ..)| exists(program))
        .map(|(_, name, command)| (name, command))
}

/// Why zookeepr leaves the install at `facts` alone and what to run instead; `None`: it is the user's own.
pub fn managed(facts: &Facts<'_>) -> Option<Manual> {
    let path = if facts.windows {
        facts.file.replace('\\', "/")
    } else {
        facts.file.to_owned()
    };
    if facts.windows {
        if let Some(app) = after(&path, "/scoop/apps/") {
            return manual("installed with Scoop", Some(format!("scoop update {app}")));
        }
        if let Some(package) = after(&path, "/winget/packages/") {
            let id = package.split('_').next().unwrap_or(package);
            return manual("installed with WinGet", Some(format!("winget upgrade --id {id}")));
        }
        if let Some(package) = after(&path, "/chocolatey/lib/") {
            return manual("installed with Chocolatey", Some(format!("choco upgrade {package}")));
        }
    } else {
        if let Some(formula) = after(&path, "/Cellar/") {
            return manual("installed with Homebrew", Some(format!("brew upgrade {formula}")));
        }
        if let Some(cask) = after(&path, "/Caskroom/") {
            return manual("installed with Homebrew", Some(format!("brew upgrade --cask {cask}")));
        }
        if path.starts_with("/nix/store/") {
            return manual("installed with Nix; update it in your Nix configuration", None);
        }
    }
    let lower = path.to_ascii_lowercase();
    if let Some((name, _)) = VERSION_MANAGERS.iter().find(|(_, folder)| lower.contains(folder)) {
        return manual(format!("installed with {name}; update it there"), None);
    }
    let system = !facts.windows && SYSTEM.iter().any(|root| path.starts_with(root));
    if facts.own && !system {
        return None;
    }
    if let Some(package) = npm_package(&path) {
        let sudo = if facts.windows { "" } else { "sudo " };
        return manual(
            "installed with npm for all users",
            Some(format!("{sudo}npm install -g {package}@latest")),
        );
    }
    let packaged = system && !path.starts_with("/usr/local/") && !path.starts_with("/opt/");
    if packaged && let Some((name, command)) = system_command(&path, facts.exists) {
        return manual(format!("installed for all users, with {name}"), Some(command));
    }
    manual(
        format!(
            "{} does not belong to you alone; update it the way it was installed",
            facts.file
        ),
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unix(file: &str, own: bool, manager: &str) -> Option<(String, Option<String>)> {
        managed(&Facts {
            file,
            windows: false,
            own,
            exists: &|program| program == manager,
        })
        .map(|manual| (manual.reason, manual.command))
    }

    fn windows(file: &str, own: bool) -> Option<(String, Option<String>)> {
        managed(&Facts {
            file,
            windows: true,
            own,
            exists: &|_| false,
        })
        .map(|manual| (manual.reason, manual.command))
    }

    fn command(found: Option<(String, Option<String>)>) -> String {
        found.expect("managed").1.expect("a command")
    }

    #[test]
    fn the_users_own_installs_are_updated() {
        for file in [
            "/home/u/.local/share/claude/versions/2.1.355",
            "/home/u/.codex/packages/standalone/releases/0.179.0-x/bin/codex",
            "/home/u/.bun/install/global/node_modules/@oh-my-pi/pi-coding-agent/dist/cli.js",
            "/home/u/.nvm/versions/node/v24.1.0/lib/node_modules/@openai/codex/bin/codex.js",
        ] {
            assert_eq!(unix(file, true, "/usr/bin/pacman"), None, "{file}");
        }
        for file in [
            r"C:\Users\u\.local\bin\claude.exe",
            r"C:\Users\u\AppData\Roaming\npm\node_modules\@openai\codex\bin\codex.js",
        ] {
            assert_eq!(windows(file, true), None, "{file}");
        }
    }

    #[test]
    fn a_package_managers_install_gets_its_command() {
        for (file, want) in [
            (
                "/home/linuxbrew/.linuxbrew/Cellar/codex/0.179.0/bin/codex",
                "brew upgrade codex",
            ),
            (
                "/opt/homebrew/Caskroom/claude-code@latest/2.1/claude",
                "brew upgrade --cask claude-code@latest",
            ),
            (
                "/usr/lib/node_modules/@openai/codex/bin/codex.js",
                "sudo npm install -g @openai/codex@latest",
            ),
            ("/usr/local/lib/node_modules/pi/cli.js", "sudo npm install -g pi@latest"),
            ("/usr/bin/claude", "sudo pacman -Syu"),
        ] {
            // Also when the core itself runs as root and so owns the file.
            for own in [false, true] {
                assert_eq!(command(unix(file, own, "/usr/bin/pacman")), want, "{file}");
            }
        }
        for (file, want) in [
            (r"C:\Users\u\scoop\apps\codex\current\codex.exe", "scoop update codex"),
            (
                r"C:\Users\u\AppData\Local\Microsoft\WinGet\Packages\Anthropic.ClaudeCode_Microsoft.Winget.Source_8wekyb\claude.exe",
                "winget upgrade --id Anthropic.ClaudeCode",
            ),
            (
                r"C:\ProgramData\chocolatey\lib\codex\tools\codex.exe",
                "choco upgrade codex",
            ),
        ] {
            assert_eq!(command(windows(file, true)), want, "{file}");
        }
        assert_eq!(
            command(windows(
                r"C:\Program Files\nodejs\node_modules\@openai\codex\bin\codex.js",
                false
            )),
            "npm install -g @openai/codex@latest"
        );
    }

    #[test]
    fn a_system_package_is_named_by_the_file_it_owns() {
        assert_eq!(
            command(unix("/usr/bin/claude", false, "/usr/bin/dpkg")),
            "sudo apt update && sudo apt install --only-upgrade \"$(dpkg -S /usr/bin/claude | cut -d: -f1)\""
        );
        assert_eq!(
            command(unix("/usr/lib/a b/it's", false, "/usr/bin/dnf")),
            r#"sudo dnf upgrade "$(rpm -qf --qf '%{NAME}' '/usr/lib/a b/it'\''s')""#
        );
        assert!(command(unix("/usr/bin/omp", false, "/sbin/apk")).contains("apk upgrade"));
    }

    #[test]
    fn whatever_is_not_clearly_the_users_gets_text() {
        for (file, own) in [
            ("/usr/local/bin/omp", false),
            ("/usr/local/bin/omp", true),
            ("/opt/claude/claude", false),
            ("/srv/tools/pi", false),
            ("/usr/bin/omp", false),
        ] {
            let (reason, command) = unix(file, own, "none").expect(file);
            assert!(reason.contains(file) && command.is_none(), "{file}: {reason}");
        }
        // The distro's package manager owns none of these, although it is there.
        for file in ["/usr/local/bin/omp", "/opt/claude/claude", "/srv/tools/pi"] {
            let (_, command) = unix(file, false, "/usr/bin/pacman").expect(file);
            assert_eq!(command, None, "{file}");
        }
        for (file, name) in [
            ("/nix/store/abc-codex/bin/codex", "Nix"),
            ("/home/u/.local/share/mise/installs/codex/0.179.0/codex", "mise"),
            ("/home/u/.asdf/installs/nodejs/22/lib/node_modules/x/cli.js", "asdf"),
            ("/home/u/.volta/tools/image/packages/x/bin/pi", "Volta"),
        ] {
            let (reason, command) = unix(file, true, "none").expect(file);
            assert!(reason.contains(name) && command.is_none(), "{file}: {reason}");
        }
        assert!(windows(r"D:\tools\claude.exe", false).is_some_and(|(_, command)| command.is_none()));
    }
}
