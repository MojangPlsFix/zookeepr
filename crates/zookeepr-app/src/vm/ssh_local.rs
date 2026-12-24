//! What the user's own `ssh` config says about a server, as `ssh -G` prints it: this computer's word, which nobody at the
//! other end can write. Pure; `ssh_deploy.rs` runs it.

fn value<'a>(config: &'a str, key: &str) -> Option<&'a str> {
    let mut lines = config.lines().filter_map(|line| line.trim_end().split_once(' '));
    lines
        .find(|(name, _)| name.eq_ignore_ascii_case(key))
        .map(|(_, value)| value)
}

/// Whether `ssh` refuses an unknown host without asking.
pub fn only_known_hosts(config: &str) -> bool {
    matches!(value(config, "stricthostkeychecking"), Some("true" | "yes"))
}

/// The command that forgets the known key of the server that `config` (the output of `ssh -G`) leads to. `None` where that
/// is not certain: through a jump host it may be the jump host's key that changed.
pub fn forget_known_key(config: &str) -> Option<String> {
    let value = |key| value(config, key);
    if value("proxyjump")
        .or(value("proxycommand"))
        .is_some_and(|by| by != "none")
    {
        return None;
    }
    let known_as = match value("hostkeyalias") {
        Some(alias) => alias.to_ascii_lowercase(),
        None => {
            let host = value("hostname")?.to_ascii_lowercase();
            match value("port").filter(|port| *port != "22") {
                Some(port) => format!("[{host}]:{port}"),
                None => host,
            }
        }
    };
    forget(&known_as, known_hosts(value("userknownhostsfile")?)?)
}

/// The known hosts of the user, of the files `ssh` prints in one line without quotes.
#[derive(Clone, Copy)]
enum KnownHosts<'a> {
    /// `~/.ssh/known_hosts`, which `ssh-keygen` takes by itself.
    Default,
    File(&'a str),
}

fn known_hosts(files: &str) -> Option<KnownHosts<'_>> {
    // The default is two files, and the home may have a space.
    let first = files.get(..files.len().saturating_sub(1) / 2);
    if let Some(first) = first.filter(|first| files == format!("{first} {first}2"))
        && first.replace('\\', "/").ends_with("/.ssh/known_hosts")
    {
        return Some(KnownHosts::Default);
    }
    let certain = !files.contains(' ') && !matches!(files, "" | "none" | "/dev/null");
    certain.then_some(KnownHosts::File(files))
}

/// `ssh-keygen -R` for `host`, only of a plain name and path: the user may run it.
fn forget(host: &str, known: KnownHosts<'_>) -> Option<String> {
    let name = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':' | '[' | ']');
    if host.is_empty() || host.starts_with('-') || !host.chars().all(name) {
        return None;
    }
    // A shell reads brackets as a pattern.
    let host = if host.contains('[') {
        format!("\"{host}\"")
    } else {
        host.to_owned()
    };
    match known {
        KnownHosts::Default => Some(format!("ssh-keygen -R {host}")),
        KnownHosts::File(file) => {
            let plain = |c: char| !c.is_control() && !matches!(c, '"' | '$' | '`' | '%' | '!');
            file.chars()
                .all(plain)
                .then(|| format!("ssh-keygen -f \"{file}\" -R {host}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEFAULT: &str = "/home/u/.ssh/known_hosts /home/u/.ssh/known_hosts2";

    fn told(lines: &[&str], files: &str) -> Option<String> {
        forget_known_key(&format!(
            "user dev\n{}\nuserknownhostsfile {files}\r\n",
            lines.join("\r\n")
        ))
    }

    #[test]
    fn the_known_name_is_the_one_ssh_looks_for() {
        for (lines, name) in [
            (&["host box", "hostname Build.Example", "port 22"][..], "build.example"),
            (&["host box", "hostname build", "port 2222"], "\"[build]:2222\""),
            (&["hostname build", "port 2222", "hostkeyalias Farm"], "farm"),
            (&["hostname ::1", "port 22", "proxycommand none"], "::1"),
        ] {
            assert_eq!(told(lines, DEFAULT), Some(format!("ssh-keygen -R {name}")), "{lines:?}");
        }
        for lines in [
            &["host box", "port 22"][..],
            &["hostname a;b", "port 22"],
            &["hostname -oProxyCommand=x", "port 22"],
            &["hostname -f", "port 22"],
            &["hostname build", "port 22", "proxyjump gate"],
            &["hostname build", "port 22", "proxycommand nc %h %p"],
        ] {
            assert_eq!(told(lines, DEFAULT), None, "{lines:?}");
        }
        assert_eq!(forget_known_key("hostname build\nport 22\n"), None);
    }

    #[test]
    fn a_config_that_takes_only_known_hosts_is_known() {
        for (value, strict) in [("true", true), ("yes", true), ("ask", false), ("accept-new", false)] {
            let config = format!("port 22\nstricthostkeychecking {value}\r\n");
            assert_eq!(only_known_hosts(&config), strict, "{value}");
        }
        assert!(!only_known_hosts(""));
    }

    #[test]
    fn another_known_hosts_file_is_named_and_an_unclear_one_is_not_guessed() {
        let at = |files: &str| told(&["hostname b", "port 22"], files);
        let default = Some("ssh-keygen -R b".to_owned());
        assert_eq!(
            at(r"C:\Users\Max Muster/.ssh/known_hosts C:\Users\Max Muster/.ssh/known_hosts2"),
            default
        );
        assert_eq!(
            at("/etc/zk/hosts").as_deref(),
            Some("ssh-keygen -f \"/etc/zk/hosts\" -R b")
        );
        for unclear in [
            "/a/hosts /b/hosts",
            "/a/hosts /a/hosts2",
            "none",
            "/dev/null",
            "/a/$(x)",
            "/ü ü",
        ] {
            assert_eq!(at(unclear), None, "{unclear}");
        }
    }
}
