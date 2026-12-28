//! The git commands of a clone (pure).

use std::time::Duration;

use zookeepr_proto::repo_address::{Address, Parsed, Scheme, parse};

use crate::exec::ExecRequest;
use crate::git::script::{GIT_ENV, STEP_TIMEOUT};

/// Variables of a git that started this process, by which a clone would write into that one's repository.
const REPOSITORY_VARS: [&str; 7] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_COMMON_DIR",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_NAMESPACE",
];

/// What the user may have set to say which `ssh` git runs; ours only stands where none of them is.
pub const SSH_VARS: [&str; 2] = ["GIT_SSH_COMMAND", "GIT_SSH"];
/// It asks nothing, so it fails where a person would be asked, at an unknown host key too.
const OUR_SSH: &str = "ssh -o BatchMode=yes";

fn with_env(mut req: ExecRequest) -> ExecRequest {
    for var in REPOSITORY_VARS {
        req = req.env_remove(var);
    }
    for (key, value) in GIT_ENV {
        req = req.env(key, value);
    }
    req
}

/// The protocols git may use for `address`, after a redirect or a rewrite of the user's configuration (`insteadOf`) too:
/// never from `https` down to `http`.
fn protocols(address: &Address) -> &'static str {
    match address.scheme {
        Scheme::Http => "http:https:ssh",
        Scheme::Https | Scheme::Ssh => "https:ssh",
    }
}

/// `git clone` of `address` into the new folder `into`. No submodules, and `--` before what comes from outside.
#[must_use]
pub fn clone_request(address: &Address, into: &str, own_ssh: bool) -> ExecRequest {
    let req = with_env(ExecRequest::new([
        "git",
        "-c",
        "core.longpaths=true",
        "clone",
        "--progress",
        "--origin",
        "origin",
        "--no-recurse-submodules",
        "--",
        &address.url,
        into,
    ]))
    // Beside those of `GIT_ENV`: a checkout would fetch submodules where the user's configuration says so.
    .env("GIT_CONFIG_COUNT", "2")
    .env("GIT_CONFIG_KEY_1", "submodule.recurse")
    .env("GIT_CONFIG_VALUE_1", "false")
    .env("GIT_ALLOW_PROTOCOL", protocols(address))
    .timeout(Duration::MAX);
    if own_ssh { req } else { req.env(SSH_VARS[0], OUR_SSH) }
}

/// An empty repository at `dir`, to read the configuration that will count for the clone beside it.
#[must_use]
pub fn probe_request(dir: &str) -> ExecRequest {
    with_env(ExecRequest::new(["git", "init", "-q", "--", dir])).timeout(STEP_TIMEOUT)
}

/// The user's `core.sshCommand` for `address` from `dir`: his configuration may depend on the folder and on the address
/// (`includeIf`).
#[must_use]
pub fn ssh_command_request(dir: &str, address: &Address) -> ExecRequest {
    let remote = format!("remote.origin.url={}", address.url);
    with_env(ExecRequest::new([
        "git",
        "-C",
        dir,
        "-c",
        &remote,
        "config",
        "--get",
        "core.sshCommand",
    ]))
    .timeout(STEP_TIMEOUT)
}

/// The addresses of the remotes of the checkout `dir`.
#[must_use]
pub fn remotes_request(dir: &str) -> ExecRequest {
    let pattern = r"^remote\..*\.url$";
    with_env(ExecRequest::new(["git", "-C", dir, "config", "--get-regexp", pattern])).timeout(STEP_TIMEOUT)
}

/// Whether one of the remotes [`remotes_request`] listed is `address`.
#[must_use]
pub fn is_remote(listed: &str, address: &Address) -> bool {
    listed
        .lines()
        .filter_map(|line| line.split_once(' '))
        .any(|(_, url)| matches!(parse(url), Parsed::Address(remote) if remote.same_repository(address)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address(text: &str) -> Address {
        match parse(text) {
            Parsed::Address(address) => address,
            other => panic!("{other:?}"),
        }
    }

    fn var<'a>(req: &'a ExecRequest, name: &str) -> Option<&'a str> {
        let mut set = req.env.iter().rev();
        set.find(|(key, _)| key == name).map(|(_, value)| value.as_str())
    }

    #[test]
    fn the_address_comes_after_the_options_and_only_known_protocols_are_used() {
        for (text, protocols) in [
            ("https://h.example/zoo", "https:ssh"),
            ("http://h.example/zoo", "http:https:ssh"),
            ("git@h.example:zoo", "https:ssh"),
        ] {
            let address = address(text);
            let req = clone_request(&address, "/p/.w/zoo", false);
            let end = req.argv.iter().position(|arg| arg == "--").unwrap();
            assert_eq!(req.argv[end + 1..], [address.url.as_str(), "/p/.w/zoo"]);
            assert_eq!(var(&req, "GIT_ALLOW_PROTOCOL"), Some(protocols));
            assert_eq!(var(&req, "GIT_TERMINAL_PROMPT"), Some("0"));
            assert_eq!(var(&req, "LC_ALL"), Some("C"));
            assert_eq!(var(&req, "GIT_CONFIG_COUNT"), Some("2"));
            assert!(req.argv.contains(&"--no-recurse-submodules".to_owned()));
            assert!(req.env_remove.iter().any(|name| name == "GIT_WORK_TREE"));
        }
    }

    #[test]
    fn ssh_asks_nothing_unless_the_user_chose_his_own() {
        let address = address("git@h.example:zoo");
        let ours = clone_request(&address, "/w", false);
        assert_eq!(var(&ours, "GIT_SSH_COMMAND"), Some("ssh -o BatchMode=yes"));
        assert_eq!(var(&clone_request(&address, "/w", true), "GIT_SSH_COMMAND"), None);
    }

    #[test]
    fn a_checkout_is_known_by_any_of_its_remotes() {
        let listed = "remote.fork.url git@github.com:me/zoo.git\nremote.origin.url https://github.com/o/zoo\n";
        assert!(is_remote(listed, &address("git@github.com:o/zoo.git")));
        assert!(is_remote(listed, &address("github.com/me/zoo")));
        assert!(!is_remote(listed, &address("github.com/x/zoo")));
        assert!(!is_remote("", &address("github.com/x/zoo")));
        assert!(!is_remote("remote.origin.url /srv/zoo\n", &address("github.com/x/zoo")));
    }
}
