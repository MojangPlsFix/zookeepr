//! Reads the host names of the user's `~/.ssh/config` (`vm/ssh_config.rs`), which only `ssh` itself changes.

use std::path::{Path, PathBuf};

use crate::vm::ssh_config::{fits, hosts};

/// The largest file read: a config of hosts is far smaller.
const FILE_MAX: u64 = 1 << 20;

/// The names to offer; none without a config.
pub fn read() -> Vec<String> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    let Some(home) = home.filter(|home| !home.is_empty()).map(PathBuf::from) else {
        return Vec::new();
    };
    let other = std::env::var_os(crate::ssh_deploy::CONFIG_VAR).filter(|file| !file.is_empty());
    let config = other.map_or_else(|| home.join(".ssh").join("config"), PathBuf::from);
    hosts_of(&config, &home)
}

fn hosts_of(config: &Path, home: &Path) -> Vec<String> {
    let Some(text) = text(config) else { return Vec::new() };
    hosts(&text, &mut |pattern| included(pattern, home))
}

fn text(file: &Path) -> Option<String> {
    let small = std::fs::metadata(file)
        .ok()
        .filter(|m| m.is_file() && m.len() <= FILE_MAX);
    small.and_then(|_| std::fs::read_to_string(file).ok())
}

/// The files `pattern` names, by name; as `ssh` reads it, relative to `~/.ssh`.
fn included(pattern: &str, home: &Path) -> Vec<String> {
    let path = match pattern.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => home.join(".ssh").join(pattern),
    };
    let (Some(dir), Some(name)) = (path.parent(), path.file_name().and_then(|name| name.to_str())) else {
        return Vec::new();
    };
    if !name.contains(['*', '?']) {
        return text(&path).into_iter().collect();
    }
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut names: Vec<_> = entries.map(|entry| entry.file_name()).collect();
    names.retain(|file| {
        file.to_str()
            .is_some_and(|file| !file.starts_with('.') && fits(name, file))
    });
    names.sort();
    names.iter().filter_map(|name| text(&dir.join(name))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn included_files_are_found_from_the_ssh_folder() {
        let home = std::env::temp_dir().join(format!("zk-ssh-hosts-{}", std::process::id()));
        let ssh = home.join(".ssh");
        std::fs::create_dir_all(ssh.join("conf.d")).unwrap();
        for (file, text) in [
            ("config", "Include conf.d/*.conf ~/.ssh/one missing\nHost last"),
            ("conf.d/b.conf", "Host b"),
            ("conf.d/a.conf", "Host a"),
            ("conf.d/.hidden.conf", "Host hidden"),
            ("conf.d/a.bak", "Host old"),
            ("one", "Host one"),
        ] {
            std::fs::write(ssh.join(file), text).unwrap();
        }
        assert_eq!(hosts_of(&ssh.join("config"), &home), ["a", "b", "one", "last"]);
        assert!(hosts_of(&ssh.join("none"), &home).is_empty());
        std::fs::remove_dir_all(&home).unwrap();
    }
}
