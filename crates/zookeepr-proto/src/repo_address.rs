//! What a person types or pastes for a Git repository (user, 2026-12-28): whether it is an address at all, the address git
//! gets, and the name of its folder. The app reads it to know which rows to show, the core to decide: an address is
//! untrusted text. Pure.

/// The hosts whose addresses are known without a scheme, and whose pages lead to a repository.
const HOSTS: [&str; 4] = ["github.com", "gitlab.com", "bitbucket.org", "codeberg.org"];
/// The one whose repositories are in groups of any depth; [`GITLAB_REST`] begins what is not the repository.
const GITLAB: &str = "gitlab.com";
const GITLAB_REST: &str = "-";

/// How well-known tokens start; some are pasted as the user of an address.
const TOKEN_STARTS: [&str; 9] = [
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "github_pat_",
    "glpat-",
    "gldt-",
    "ATCTT",
];
/// A user of an HTTP address this long that mixes letters and digits is a token, whatever it starts with. The one of SSH is
/// an account: a server may name them so (AWS CodeCommit), and what signs in is the key.
const TOKEN_MIN: usize = 20;

/// How git reaches the repository.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scheme {
    Http,
    Https,
    /// `ssh://…`, and `user@host:path`.
    Ssh,
}

/// A repository's address without a secret, a query or a place inside the repository.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    /// What git gets.
    pub url: String,
    pub scheme: Scheme,
    pub host: String,
    port: Option<u16>,
    /// Decoded, without the leading `/`.
    path: String,
    /// The folder a clone makes, as git would name it.
    pub name: String,
}

/// Why a text that means an address is none that is cloned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// It carries a password or a token.
    Secret,
    /// `file://`, `ext::` and whatever else git knows.
    Scheme,
    /// A host, or a page that belongs to no repository.
    NoRepository,
}

impl Refusal {
    /// One sentence. It never repeats the text, which may hold the secret.
    pub fn message(self) -> &'static str {
        match self {
            Refusal::Secret => "The address holds a password or a token. Leave it out: git signs in by itself.",
            Refusal::Scheme => "Only https://, http://, ssh:// and git@host:path addresses can be cloned.",
            Refusal::NoRepository => "The address names no repository.",
        }
    }
}

/// What a text is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Parsed {
    /// No address: a folder, as before.
    Path,
    Refused(Refusal),
    Address(Address),
}

/// Reads `text` as a person typed or pasted it.
pub fn parse(text: &str) -> Parsed {
    let text = text.trim();
    let Some(rest) = after_git_clone(text) else {
        return read(text);
    };
    match read(rest) {
        // `git clone ../x`, `git clone -u… x`: no folder is called that.
        Parsed::Path => Parsed::Refused(Refusal::NoRepository),
        read => read,
    }
}

/// The first word after `git clone`, without its quotes.
fn after_git_clone(text: &str) -> Option<&str> {
    let rest = text.strip_prefix("git")?;
    let rest = rest.trim_start().strip_prefix("clone").filter(|_| spaced(rest))?;
    if !rest.is_empty() && !spaced(rest) {
        return None;
    }
    let rest = rest.trim_start();
    for quote in ['"', '\''] {
        if let Some(quoted) = rest.strip_prefix(quote) {
            return Some(quoted.split(quote).next().unwrap_or(quoted));
        }
    }
    Some(rest.split_whitespace().next().unwrap_or_default())
}

fn spaced(text: &str) -> bool {
    text.starts_with(char::is_whitespace)
}

fn read(text: &str) -> Parsed {
    if let Some((scheme, rest)) = text.split_once("://") {
        let word = |c: char| c.is_ascii_alphanumeric() || "+-.:".contains(c);
        if scheme.is_empty() || !scheme.chars().all(word) {
            return Parsed::Path;
        }
        let scheme = match scheme.to_ascii_lowercase().as_str() {
            "https" => Scheme::Https,
            "http" => Scheme::Http,
            "ssh" => Scheme::Ssh,
            _ => return Parsed::Refused(Refusal::Scheme),
        };
        return url(scheme, rest).map_or_else(Parsed::Refused, Parsed::Address);
    }
    // `ext::sh -c …`: git runs the helper `git-remote-ext`. One letter is a drive.
    if let Some((helper, _)) = text.split_once("::")
        && helper.len() > 1
        && helper.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
    {
        return Parsed::Refused(Refusal::Scheme);
    }
    let host = text.split('/').next().unwrap_or_default();
    if text.contains('/') && known(host).is_some() {
        return url(Scheme::Https, text).map_or_else(Parsed::Refused, Parsed::Address);
    }
    scp(text)
}

/// The known host `host` is, also as `www.…`.
fn known(host: &str) -> Option<&'static str> {
    let host = host.to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    HOSTS.into_iter().find(|known| *known == host)
}

fn valid_host(host: &str) -> bool {
    if let Some(v6) = host.strip_prefix('[').and_then(|host| host.strip_suffix(']')) {
        return !v6.is_empty() && v6.chars().all(|c| c.is_ascii_hexdigit() || ":.".contains(c));
    }
    !host.is_empty() && !host.starts_with(['-', '.']) && host.chars().all(|c| c.is_alphanumeric() || "-._".contains(c))
}

fn valid_user(user: &str) -> bool {
    !user.is_empty() && !user.starts_with('-') && user.chars().all(|c| c.is_alphanumeric() || "-._+~%".contains(c))
}

fn is_secret(scheme: Scheme, user: &str) -> bool {
    let digit = user.bytes().any(|b| b.is_ascii_digit());
    let letter = user.bytes().any(|b| b.is_ascii_alphabetic());
    let plain = user.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    let random = scheme != Scheme::Ssh && user.len() >= TOKEN_MIN && digit && letter && plain;
    TOKEN_STARTS.iter().any(|start| user.starts_with(start)) || random
}

/// `rest` of `scheme://rest`.
fn url(scheme: Scheme, rest: &str) -> Result<Address, Refusal> {
    let end = rest.find(['/', '?', '#', '\\']).unwrap_or(rest.len());
    let (authority, rest) = rest.split_at(end);
    let (user, place) = match authority.rsplit_once('@') {
        Some((user, place)) => (Some(user), place),
        None => (None, authority),
    };
    if let Some(user) = user {
        if user.contains(':') || is_secret(scheme, user) {
            return Err(Refusal::Secret);
        }
        if !valid_user(user) {
            return Err(Refusal::NoRepository);
        }
    }
    // The colons of `[::1]` are the host's.
    let colon = place.rfind(':').filter(|at| !place[*at..].contains(']'));
    let (host, port) = match colon {
        Some(at) => (&place[..at], &place[at + 1..]),
        None => (place, ""),
    };
    let port: Option<u16> = match port {
        "" => None,
        port => Some(port.parse().map_err(|_| Refusal::NoRepository)?),
    };
    if !valid_host(host) || rest.contains(char::is_control) {
        return Err(Refusal::NoRepository);
    }
    let path = rest.split(['?', '#']).next().unwrap_or_default().trim_matches('/');
    let known = known(host).filter(|_| scheme != Scheme::Ssh);
    let (scheme, host, path) = match known {
        Some(host) => (Scheme::Https, host.to_owned(), repository_of_page(host, path)?),
        None => (scheme, host.to_lowercase(), path.to_owned()),
    };
    let word = match scheme {
        Scheme::Http => "http",
        Scheme::Https => "https",
        Scheme::Ssh => "ssh",
    };
    let user = user.map(|user| format!("{user}@")).unwrap_or_default();
    // Another port of a known host is not the known service.
    let shown_port = port.map(|port| format!(":{port}")).unwrap_or_default();
    let url = format!("{word}://{user}{host}{shown_port}/{}", encode(&path));
    address(url, scheme, host, port, decode(&path))
}

/// The repository that the page at `path` of the known `host` belongs to.
fn repository_of_page(host: &str, path: &str) -> Result<String, Refusal> {
    let mut parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    if host == GITLAB {
        let rest = parts.iter().position(|part| *part == GITLAB_REST);
        parts.truncate(rest.unwrap_or(parts.len()));
    } else {
        parts.truncate(2);
    }
    if parts.len() < 2 {
        return Err(Refusal::NoRepository);
    }
    let path = parts.join("/");
    Ok(if path.ends_with(".git") {
        path
    } else {
        format!("{path}.git")
    })
}

/// `user@host:path`.
fn scp(text: &str) -> Parsed {
    let Some((before, path)) = text.split_once(':') else {
        return Parsed::Path;
    };
    let Some((user, host)) = before.split_once('@') else {
        // `user:token@host/…` without a scheme.
        let place = path.split(['/', '\\']).next().unwrap_or_default();
        let secret = valid_user(before)
            && place
                .rsplit_once('@')
                .is_some_and(|(_, host)| host.contains('.') && valid_host(host.split(':').next().unwrap_or(host)));
        return if secret {
            Parsed::Refused(Refusal::Secret)
        } else {
            Parsed::Path
        };
    };
    if !valid_user(user) || !valid_host(host) {
        return Parsed::Path;
    }
    if is_secret(Scheme::Ssh, user) {
        return Parsed::Refused(Refusal::Secret);
    }
    if path.split('/').next().is_some_and(|first| first.contains('@')) {
        // `user@host:token@…`.
        return Parsed::Refused(Refusal::Secret);
    }
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() || trimmed.starts_with('-') || trimmed.contains(char::is_control) {
        return Parsed::Refused(Refusal::NoRepository);
    }
    let host = host.to_lowercase();
    let url = format!("{user}@{host}:{trimmed}");
    let path = trimmed.trim_start_matches('/').to_owned();
    address(url, Scheme::Ssh, host, None, path).map_or_else(Parsed::Refused, Parsed::Address)
}

fn address(url: String, scheme: Scheme, host: String, port: Option<u16>, path: String) -> Result<Address, Refusal> {
    let name = name(&path).ok_or(Refusal::NoRepository)?;
    Ok(Address {
        url,
        scheme,
        host,
        port,
        path,
        name,
    })
}

/// The last folder of `path` without its `.git`; `None` when no folder of a checkout may be called so.
fn name(path: &str) -> Option<String> {
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix("/.git").unwrap_or(path);
    let last = path.rsplit(['/', '\\']).next()?.trim();
    let name = last.strip_suffix(".git").unwrap_or(last).trim();
    // Windows drops dots and spaces at the end: nothing, `.` or `..` would be left.
    let empty = name.trim_matches(['.', ' ']).is_empty();
    (!empty && !name.contains(char::is_control) && !is_git_dir(name)).then(|| name.to_owned())
}

/// Whether a folder `name` is the Git directory of the folder around it, on whichever system its disk is of: Windows' takes
/// no notice of case, of dots and spaces at the end and of what follows a colon, and knows `.git` as `git~1` too.
#[must_use]
pub fn is_git_dir(name: &str) -> bool {
    let name = name.split(':').next().unwrap_or(name);
    let name = name.trim_end_matches(['.', ' ']).to_ascii_lowercase();
    let short = |number: &str| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit());
    name == ".git" || name.strip_prefix("git~").is_some_and(short)
}

/// `path` as a URL has it: what a browser would write as `%20` is written so, what is written so stays.
fn encode(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for (at, byte) in path.bytes().enumerate() {
        let escape = byte == b'%' && hex(path.as_bytes(), at).is_some();
        if escape || byte.is_ascii_alphanumeric() || b"/-._~!$&'()*+,;=:@".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The byte `%xx` at `at` stands for.
fn hex(bytes: &[u8], at: usize) -> Option<u8> {
    let pair = bytes.get(at + 1..at + 3)?;
    if !pair.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()
}

/// `path` with every `%xx` decoded; as it is when that is no text.
fn decode(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        match hex(bytes, at).filter(|_| bytes[at] == b'%') {
            Some(byte) => {
                out.push(byte);
                at += 3;
            }
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| path.to_owned())
}

impl Address {
    /// The same repository over SSH, for one that wants a sign-in over HTTP.
    pub fn over_ssh(&self) -> Option<Address> {
        if self.scheme == Scheme::Ssh || self.path.starts_with('-') {
            return None;
        }
        let url = format!("git@{}:{}", self.host, self.path);
        address(url, Scheme::Ssh, self.host.clone(), None, self.path.clone()).ok()
    }

    /// Whether both name one repository, over whichever protocol.
    pub fn same_repository(&self, other: &Address) -> bool {
        // The port of HTTP says nothing of the one of SSH.
        let ports = (self.scheme == Scheme::Ssh) != (other.scheme == Scheme::Ssh) || self.port == other.port;
        self.host == other.host && ports && self.place() == other.place()
    }

    fn place(&self) -> String {
        let path = self.path.trim_matches('/');
        let path = path.strip_suffix(".git").unwrap_or(path);
        if known(&self.host).is_some() {
            path.to_lowercase()
        } else {
            path.to_owned()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller]
    fn found(text: &str) -> Address {
        match parse(text) {
            Parsed::Address(address) => address,
            other => panic!("{text}: {other:?}"),
        }
    }

    #[test]
    fn what_a_person_pastes_is_read() {
        for (text, url, name) in [
            ("https://github.com/o/zoo", "https://github.com/o/zoo.git", "zoo"),
            (" https://github.com/o/zoo.git/ ", "https://github.com/o/zoo.git", "zoo"),
            ("HTTPS://GitHub.com/O/Zoo", "https://github.com/O/Zoo.git", "Zoo"),
            ("http://github.com/o/zoo", "https://github.com/o/zoo.git", "zoo"),
            ("github.com/o/zoo", "https://github.com/o/zoo.git", "zoo"),
            ("www.github.com/o/zoo/", "https://github.com/o/zoo.git", "zoo"),
            ("codeberg.org/o/zoo", "https://codeberg.org/o/zoo.git", "zoo"),
            (
                "https://github.com/o/.github",
                "https://github.com/o/.github.git",
                ".github",
            ),
            // Pages in a repository.
            (
                "https://github.com/o/zoo/tree/main/src",
                "https://github.com/o/zoo.git",
                "zoo",
            ),
            (
                "https://github.com/o/zoo/pull/12#issue-1",
                "https://github.com/o/zoo.git",
                "zoo",
            ),
            (
                "https://github.com/o/zoo?tab=readme-ov-file",
                "https://github.com/o/zoo.git",
                "zoo",
            ),
            ("github.com/o/zoo#readme", "https://github.com/o/zoo.git", "zoo"),
            (
                "https://bitbucket.org/o/zoo/src/main/",
                "https://bitbucket.org/o/zoo.git",
                "zoo",
            ),
            (
                "https://gitlab.com/a/b/c/zoo/-/tree/main/x",
                "https://gitlab.com/a/b/c/zoo.git",
                "zoo",
            ),
            ("https://gitlab.com/a/b/zoo", "https://gitlab.com/a/b/zoo.git", "zoo"),
            // Other hosts stay as they are.
            (
                "https://git.example.org:8443/a/zoo.git",
                "https://git.example.org:8443/a/zoo.git",
                "zoo",
            ),
            ("http://127.0.0.1:80/zoo?x=1", "http://127.0.0.1:80/zoo", "zoo"),
            (
                "https://ada@bitbucket.org/o/zoo.git",
                "https://ada@bitbucket.org/o/zoo.git",
                "zoo",
            ),
            (
                "https://h.example/srv/zoo/.git",
                "https://h.example/srv/zoo/.git",
                "zoo",
            ),
            // Over SSH.
            ("git@github.com:o/zoo.git", "git@github.com:o/zoo.git", "zoo"),
            ("me@work.example:zoo", "me@work.example:zoo", "zoo"),
            ("me@work.example:a/b@c", "me@work.example:a/b@c", "b@c"),
            (
                "git@h.example:/srv/git/zoo.git/",
                "git@h.example:/srv/git/zoo.git",
                "zoo",
            ),
            (
                "ssh://git@h.example:2222/~/zoo.git",
                "ssh://git@h.example:2222/~/zoo.git",
                "zoo",
            ),
            ("ssh://git@[::1]/zoo", "ssh://git@[::1]/zoo", "zoo"),
            ("ssh://[::1]:22/zoo", "ssh://[::1]:22/zoo", "zoo"),
            // The whole command.
            (
                "git clone https://github.com/o/zoo.git",
                "https://github.com/o/zoo.git",
                "zoo",
            ),
            (
                "git  clone 'git@github.com:o/zoo.git' here",
                "git@github.com:o/zoo.git",
                "zoo",
            ),
            ("git clone \"github.com/o/zoo\"", "https://github.com/o/zoo.git", "zoo"),
            // Spaces and umlauts.
            (
                "https://h.example/a/Prüf stand.git",
                "https://h.example/a/Pr%C3%BCf%20stand.git",
                "Prüf stand",
            ),
            ("https://h.example/a/my%20zoo", "https://h.example/a/my%20zoo", "my zoo"),
            ("https://h.example/a/100%", "https://h.example/a/100%25", "100%"),
            (
                "https://h.example/a/zoo.git%20",
                "https://h.example/a/zoo.git%20",
                "zoo",
            ),
            // Not Git's own directory, though it looks like it.
            ("https://h.example/a/.gitea", "https://h.example/a/.gitea", ".gitea"),
            ("https://h.example/a/git~", "https://h.example/a/git~", "git~"),
            (
                "https://h.example/a/x.git.git",
                "https://h.example/a/x.git.git",
                "x.git",
            ),
            (
                "git@h.example:a/Prüf stand.git",
                "git@h.example:a/Prüf stand.git",
                "Prüf stand",
            ),
        ] {
            let address = found(text);
            assert_eq!((address.url.as_str(), address.name.as_str()), (url, name), "{text}");
        }
    }

    #[test]
    fn a_folder_stays_a_folder() {
        for text in [
            "",
            "zoo",
            "o/zoo",
            "~/x",
            "~",
            "/srv/zoo",
            "./github.com/o/zoo",
            "~/github.com/o/zoo",
            "github.com",
            "example.org/o/zoo",
            "C:\\x",
            "C:/x",
            "c:x",
            "c::x",
            "notes:me@home",
            "a b@h.example:zoo",
            "C:\\a@b:c",
            r"\\wsl.localhost\Ubuntu\home\u",
            r"\\wsl$\Ubuntu",
            "//wsl.localhost/Ubuntu/home",
            r"\\?\C:\x",
            "a/b@c:d",
            "host:path",
            "git clones/x",
            "github",
            "gitclone x",
            "my folder/x://y",
        ] {
            assert_eq!(parse(text), Parsed::Path, "{text}");
        }
    }

    #[test]
    fn nothing_else_git_knows_is_cloned() {
        for text in [
            "file:///srv/zoo",
            "git://h.example/zoo",
            "ftp://h.example/zoo",
            "ext::sh -c touch% /tmp/x",
            "git clone ext::sh",
            "fd::17/zoo",
            "http::https://h.example/zoo",
            "git clone file:///srv/zoo",
        ] {
            assert_eq!(parse(text), Parsed::Refused(Refusal::Scheme), "{text}");
        }
        assert!(Refusal::Scheme.message().contains("ssh://"), "it names what can be");
        for text in [
            "https://",
            "https://github.com",
            "https://github.com/o",
            "https://github.com/o/?tab=repositories",
            "https://gitlab.com/o/-/x",
            "https://h.example",
            "https://h.example/",
            "https://h.example/..",
            "https://h.example/.git",
            "https://h.example:port/zoo",
            "https://-oProxyCommand=x/zoo",
            "https://-h.example/zoo",
            "https://h!.example/zoo",
            "ssh://git@[]/zoo",
            "ssh://git@[zz]/zoo",
            "https://h.example/zoo\u{7}",
            "ssh://-oProxyCommand=x/zoo",
            "ssh://-u@h.example/zoo",
            "git@h.example:",
            "git@h.example:-u/zoo",
            "git clone",
            "git clone ../zoo",
            "git clone -uevil https://github.com/o/zoo",
            "git clone --upload-pack=evil x",
            // What a checkout would be the Git directory of the folder around it with, or that folder itself.
            "http://h.example/o/.git%20",
            "http://h.example/o/.git%20/",
            "http://h.example/o/.git%09",
            "http://h.example/o/%2egit%2e",
            "http://h.example/o/%2egit%20.",
            "http://h.example/o/.%67it%20",
            "http://h.example/o/.git.git",
            "http://h.example/o/.git%20.git",
            "http://h.example/o/.GIT",
            "http://h.example/o/.Git.git",
            "http://h.example/o/x%5c.git%20",
            "http://h.example/o/x%2f.git%20",
            "http://h.example/o/.git::$INDEX_ALLOCATION",
            "http://h.example/o/.git%3aconfig",
            "http://h.example/o/git~1",
            "http://h.example/o/GIT~1%20.git",
            "http://h.example/o/%2e%2e",
            "http://h.example/o/%2e%2e%20",
            "http://h.example/o/..%20.git",
            "http://h.example/o/...git",
            "http://h.example/o/%2e%2e%2f",
            "http://h.example/o/%2e%2e%5c",
            "http://h.example/o/.%20.",
            "http://h.example/o/%20",
            "github.com/o/.git%20",
            "https://github.com/o/%2e%2e",
            "git@h.example:o/.git /",
            "git@h.example:o/.git. ",
            "ssh://git@h.example/o/.git%20",
        ] {
            assert_eq!(parse(text), Parsed::Refused(Refusal::NoRepository), "{text}");
        }
    }

    #[test]
    fn an_address_with_a_secret_is_refused_without_repeating_it() {
        for text in [
            "https://ada:hunter2@github.com/o/zoo",
            "https://ada:@github.com/o/zoo",
            "https://ghp_abcdefgh@github.com/o/zoo",
            "https://glpat-x@gitlab.com/o/zoo",
            "https://x0123456789abcdefghij@h.example/zoo",
            "https://x0123456789_abcdefghij@h.example/zoo",
            "ssh://ada:hunter2@h.example/zoo",
            "ada:hunter2@github.com/o/zoo",
            "ada:hunter2@h.example:o/zoo",
            "ghp_abcdefgh@github.com:o/zoo",
            "ssh://ghp_abcdefgh@github.com/o/zoo",
            "ada@h.example:hunter2@h.example/zoo",
            "git clone https://ada:hunter2@github.com/o/zoo",
        ] {
            assert_eq!(parse(text), Parsed::Refused(Refusal::Secret), "{text}");
        }
        assert!(Refusal::Secret.message().contains("password or a token"));
        // Names, long ones too.
        for text in [
            "https://o365-team@dev.azure.com/a/_git/zoo",
            "https://mojangplsfix_and_friends@h.example/zoo",
            // The account of an SSH address, as AWS CodeCommit has them.
            "ssh://APKAEIBAERJR2EXAMPLE@git-codecommit.us-east-2.amazonaws.com/v1/repos/MyDemoRepo",
            "APKAEIBAERJR2EXAMPLE@h.example:zoo",
        ] {
            found(text);
        }
    }

    #[test]
    fn the_same_repository_over_ssh() {
        for (text, ssh) in [
            ("https://github.com/o/zoo/issues", Some("git@github.com:o/zoo.git")),
            (
                "http://127.0.0.1:8080/a/Pr%C3%BCf%20stand",
                Some("git@127.0.0.1:a/Prüf stand"),
            ),
            ("https://ada@h.example/zoo.git", Some("git@h.example:zoo.git")),
            ("https://h.example/-u/zoo", None),
            ("git@github.com:o/zoo", None),
            ("ssh://git@github.com/o/zoo", None),
        ] {
            assert_eq!(found(text).over_ssh().map(|a| a.url).as_deref(), ssh, "{text}");
        }
    }

    #[test]
    fn two_spellings_of_one_repository_are_the_same() {
        let same = |a: &str, b: &str| found(a).same_repository(&found(b));
        for (a, b) in [
            ("https://github.com/o/zoo", "git@github.com:O/Zoo.git"),
            ("https://github.com/o/zoo", "ssh://git@github.com/o/zoo"),
            ("https://ada@h.example/zoo", "https://h.example/zoo.git"),
            ("http://h.example:81/zoo", "git@h.example:/zoo"),
            ("https://h.example/my%20zoo", "https://h.example/my zoo"),
        ] {
            assert!(same(a, b) && same(b, a), "{a} {b}");
        }
        for (a, b) in [
            ("https://github.com/o/zoo", "https://github.com/p/zoo"),
            ("https://github.com/o/zoo", "https://gitlab.com/o/zoo"),
            ("http://h.example:81/zoo", "http://h.example:82/zoo"),
            ("https://h.example/zoo", "https://h.example/Zoo"),
        ] {
            assert!(!same(a, b) && !same(b, a), "{a} {b}");
        }
    }
}
