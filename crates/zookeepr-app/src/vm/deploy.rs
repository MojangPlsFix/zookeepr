//! The WSL deploy plan (M1.W2, D54, PLAN §WSL deploy, connect, keepalive): which root a distro's core lives under,
//! the argv of the `check`/`deploy` calls of the embedded script and of the bridge, and what follows each call.
//! Pure; the `wsl.exe` IO is `wsl_deploy.rs`.
//!
//! Every connect runs `check` (length + SHA-256 of the existing binary, link reconciled); only `missing` or
//! `corrupt` lead to a second, `deploy` call that pipes the bundled `linux/zookeepr` (S5 pin P3). Both print the
//! absolute root, so the bridge execs `<root>/core/<ver>-<hash8>/zookeepr` by absolute path without expanding
//! `$HOME` on the Windows side.

use zookeepr_proto::layout::{hash8, normalize_windows_path};

/// The deploy script (`assets/wsl-deploy.sh`), passed to `/bin/sh -c`.
pub const SCRIPT: &str = include_str!("../../assets/wsl-deploy.sh");
/// The deploy root under the distro user's `$HOME` without `ZOOKEEPR_HOME` (D54).
pub const DEFAULT_ROOT: &str = ".local/share/zookeepr";
/// Parent of the isolated instance roots under `$HOME` (D52).
pub const ISOLATED_PARENT: &str = ".zookeepr-home";

/// The bundled Linux core as the deploy verifies it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bundle {
    /// Byte length.
    pub len: u64,
    /// Lowercase hex SHA-256.
    pub sha256: String,
    /// `<ver>-<hash8>`: the versioned dir name, `hash8` being FNV-1a 32 of the bytes (the daemon's own launcher
    /// names its versioned copy the same way, so it finds the deployed binary already in place).
    pub key: String,
    /// `<ver>+<hash8>`: the build the deployed core reports in `welcome` ([`core_build`]).
    pub build: String,
}

/// `<ver>-<hash8>`.
pub fn version_key(version: &str, fnv8: &str) -> String {
    format!("{version}-{fnv8}")
}

/// The build a core binary of product version `version` whose bytes hash to `fnv8` (FNV-1a 32) reports:
/// `<ver>+<hash8>`, the key its launcher names the versioned copy after. Two binaries of one version are two
/// builds, so a link's core of another binary takes the upgrade flow (M5.D1).
pub fn core_build(version: &str, fnv8: &str) -> String {
    format!("{version}+{fnv8}")
}

/// The deploy root relative to the distro user's `$HOME`: [`DEFAULT_ROOT`], or for a Windows-side
/// `ZOOKEEPR_HOME` `.zookeepr-home/<hash8 of the full normalized Windows path>` (D52, AC-WSL-31), so two Windows
/// homes with the same basename never share WSL state.
pub fn root(windows_home: Option<&str>) -> String {
    match windows_home {
        Some(home) => format!("{ISOLATED_PARENT}/{}", hash8(&normalize_windows_path(home))),
        None => DEFAULT_ROOT.to_owned(),
    }
}

/// The calls of the script.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Whether zookeepr was put there before; writes nothing.
    Look,
    /// Verify the existing binary and reconcile the link; reads nothing.
    Check,
    /// Read the binary from stdin, verify, publish, link.
    Deploy,
}

impl Mode {
    pub fn arg(self) -> &'static str {
        match self {
            Mode::Look => "look",
            Mode::Check => "check",
            Mode::Deploy => "deploy",
        }
    }
}

/// `/bin/sh -c <script> sh <mode> <root> <key> <len> <sha256>`: what follows `wsl.exe -d <distro> --exec`.
pub fn script_args(mode: Mode, root: &str, bundle: &Bundle) -> Vec<String> {
    vec![
        "/bin/sh".to_owned(),
        "-c".to_owned(),
        SCRIPT.to_owned(),
        "sh".to_owned(),
        mode.arg().to_owned(),
        root.to_owned(),
        bundle.key.clone(),
        bundle.len.to_string(),
        bundle.sha256.clone(),
    ]
}

/// The deployed binary under the absolute `root`.
pub fn binary(root: &str, key: &str) -> String {
    format!("{}/core/{key}/zookeepr", root.trim_end_matches('/'))
}

/// The app's `ZOOKEEPR_ALLOW_*` flags an isolated WSL instance inherits (D52): set to `1` in the app, they are set
/// in the distro too (`ci/win.sh launch` runs the dev app as the user's real test install).
pub const FORWARDED_FLAGS: [&str; 2] = ["ZOOKEEPR_ALLOW_REAL_HOME", "ZOOKEEPR_ALLOW_NETWORK"];

/// What follows `wsl.exe -d <distro> --exec` for the bridge: `<root>/core/<key>/zookeepr core connect`, prefixed
/// with `env ZOOKEEPR_HOME=<root>` for an isolated instance (D52), so deploy, bridge and (through the daemon) the
/// keeper agree on one instance root, and with `<flag>=1` for each of `flags` (the [`FORWARDED_FLAGS`] the app
/// has on).
pub fn bridge_args(root: &str, key: &str, isolated: bool, flags: &[&str]) -> Vec<String> {
    let mut args = Vec::new();
    if isolated {
        args.push("env".to_owned());
        args.push(format!("ZOOKEEPR_HOME={}", root.trim_end_matches('/')));
        args.extend(flags.iter().map(|flag| format!("{flag}=1")));
    }
    args.extend([binary(root, key), "core".to_owned(), "connect".to_owned()]);
    args
}

/// A script call's status word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Ok,
    Missing,
    Corrupt,
    Deployed,
}

/// The last stdout line of a script call: `<status> <absolute root>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reply {
    pub status: Status,
    pub root: String,
}

/// Parses the last non-blank stdout line (`\r\n` tolerated). `None` for anything else, including a relative root.
pub fn parse_reply(stdout: &str) -> Option<Reply> {
    let line = stdout.lines().map(str::trim_end).rfind(|l| !l.is_empty())?;
    let (word, root) = line.split_once(' ')?;
    let status = match word {
        "ok" => Status::Ok,
        "missing" => Status::Missing,
        "corrupt" => Status::Corrupt,
        "deployed" => Status::Deployed,
        _ => return None,
    };
    root.starts_with('/').then(|| Reply {
        status,
        root: root.to_owned(),
    })
}

/// What a finished call leads to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Run the script again in this mode.
    Run(Mode),
    /// The binary is in place under this absolute root and linked: start the bridge.
    Bridge(String),
    /// The connect attempt fails with this reason (for the app log and the connection state).
    Failed(String),
}

/// Whether zookeepr was put there before, from what a finished [`Mode::Look`] printed; `None` when it did not say.
pub fn is_there(success: bool, stdout: &str) -> Option<bool> {
    let line = stdout.lines().map(str::trim).rfind(|line| !line.is_empty())?;
    match line.split_once(' ')?.0 {
        "there" if success => Some(true),
        "new" if success => Some(false),
        _ => None,
    }
}

/// The last non-blank line of `text`.
fn last_line(text: &str) -> Option<&str> {
    text.lines().map(str::trim).rfind(|l| !l.is_empty())
}

/// The step after a `mode` call that exited (`success`) with `stdout` and `stderr`. `check` → `ok` bridges,
/// `missing`/`corrupt` deploy; `deploy` → `deployed` bridges. Anything else fails, so the sequence is at most
/// check, deploy, bridge. A failure's reason is the last stderr line, else the last stdout line (`wsl.exe`
/// prints its own errors there).
pub fn next(mode: Mode, success: bool, stdout: &str, stderr: &str) -> Step {
    if !success {
        let why = last_line(stderr).or_else(|| last_line(stdout)).unwrap_or("no message");
        return Step::Failed(format!("{} failed: {why}", mode.arg()));
    }
    match (mode, parse_reply(stdout)) {
        (
            Mode::Check,
            Some(Reply {
                status: Status::Ok,
                root,
            }),
        )
        | (
            Mode::Deploy,
            Some(Reply {
                status: Status::Deployed,
                root,
            }),
        ) => Step::Bridge(root),
        (
            Mode::Check,
            Some(Reply {
                status: Status::Missing | Status::Corrupt,
                ..
            }),
        ) => Step::Run(Mode::Deploy),
        _ => Step::Failed(format!("{}: unexpected reply {:?}", mode.arg(), stdout.trim())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bundle() -> Bundle {
        Bundle {
            len: 5_212_000,
            sha256: "ab".repeat(32),
            key: version_key("0.1.0", "af6482d3"),
            build: core_build("0.1.0", "af6482d3"),
        }
    }

    #[test]
    fn a_build_is_the_version_and_the_binary_hash() {
        // The daemon's `welcome.build` for a binary in `<root>/core/0.1.0-af6482d3/`.
        assert_eq!(core_build("0.1.0", "af6482d3"), "0.1.0+af6482d3");
        assert_ne!(core_build("0.1.0", "af6482d3"), core_build("0.1.0", "47de1fda"));
    }

    #[test]
    fn roots_default_and_isolated_by_full_path() {
        assert_eq!(root(None), ".local/share/zookeepr");
        let a = root(Some(r"C:\dev\a\.dev-home"));
        let b = root(Some(r"C:\dev\b\.dev-home"));
        assert!(a.starts_with(".zookeepr-home/") && b.starts_with(".zookeepr-home/"));
        assert_eq!(a.len(), ".zookeepr-home/".len() + 8);
        assert_ne!(a, b, "same basename, different homes");
        assert_eq!(root(Some(r"C:\dev\a\.dev-home\")), a);
        assert_eq!(root(Some("C:/dev/a/.dev-home")), a);
        assert_eq!(root(Some(r"c:\DEV\A\.dev-home")), a);
        assert_eq!(
            a,
            format!(
                ".zookeepr-home/{}",
                hash8(&normalize_windows_path(r"C:\dev\a\.dev-home"))
            )
        );
    }

    #[test]
    fn script_argv_carries_mode_root_key_length_and_hash() {
        let args = script_args(Mode::Check, ".local/share/zookeepr", &bundle());
        assert_eq!(&args[..2], ["/bin/sh", "-c"]);
        assert_eq!(args[2], SCRIPT);
        assert_eq!(
            &args[3..],
            [
                "sh",
                "check",
                ".local/share/zookeepr",
                "0.1.0-af6482d3",
                "5212000",
                &"ab".repeat(32)
            ]
        );
        assert_eq!(script_args(Mode::Deploy, "/r", &bundle())[4], "deploy");
        assert!(SCRIPT.starts_with("set -eu\n"));
    }

    #[test]
    fn bridge_execs_the_versioned_binary_with_the_isolated_home() {
        assert_eq!(
            bridge_args(
                "/home/u/.local/share/zookeepr",
                "0.1.0-af6482d3",
                false,
                &FORWARDED_FLAGS
            ),
            [
                "/home/u/.local/share/zookeepr/core/0.1.0-af6482d3/zookeepr",
                "core",
                "connect"
            ]
        );
        assert_eq!(
            bridge_args("/home/u/.zookeepr-home/1ff21a4b/", "0.1.0-af6482d3", true, &[]),
            [
                "env",
                "ZOOKEEPR_HOME=/home/u/.zookeepr-home/1ff21a4b",
                "/home/u/.zookeepr-home/1ff21a4b/core/0.1.0-af6482d3/zookeepr",
                "core",
                "connect"
            ]
        );
        // The dev launcher's real test install: the isolated instance may use the real home (and network).
        assert_eq!(
            bridge_args("/h/i", "k", true, &FORWARDED_FLAGS[..1]),
            [
                "env",
                "ZOOKEEPR_HOME=/h/i",
                "ZOOKEEPR_ALLOW_REAL_HOME=1",
                "/h/i/core/k/zookeepr",
                "core",
                "connect"
            ]
        );
    }

    #[test]
    fn replies_parse_status_and_absolute_root() {
        let reply = |status, root: &str| {
            Some(Reply {
                status,
                root: root.to_owned(),
            })
        };
        assert_eq!(parse_reply("ok /home/u/r\n"), reply(Status::Ok, "/home/u/r"));
        assert_eq!(parse_reply("missing /h/a b\r\n"), reply(Status::Missing, "/h/a b"));
        assert_eq!(parse_reply("noise\ncorrupt /r\n\n"), reply(Status::Corrupt, "/r"));
        assert_eq!(parse_reply("deployed /r"), reply(Status::Deployed, "/r"));
        for bad in [
            "",
            "\n",
            "ok",
            "ok ",
            "ok relative/root",
            "fine /r",
            "ok /r\nnoise",
            "OK /r",
        ] {
            assert_eq!(parse_reply(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn check_then_deploy_then_bridge() {
        assert_eq!(next(Mode::Check, true, "ok /r\n", ""), Step::Bridge("/r".into()));
        assert_eq!(next(Mode::Check, true, "missing /r\n", ""), Step::Run(Mode::Deploy));
        assert_eq!(next(Mode::Check, true, "corrupt /r\n", ""), Step::Run(Mode::Deploy));
        assert_eq!(next(Mode::Deploy, true, "deployed /r\n", ""), Step::Bridge("/r".into()));
    }

    #[test]
    fn anything_else_fails_without_looping() {
        for (mode, out) in [
            (Mode::Check, "deployed /r"),
            (Mode::Deploy, "ok /r"),
            (Mode::Deploy, "missing /r"),
            (Mode::Deploy, "corrupt /r"),
            (Mode::Check, "garbage"),
        ] {
            assert_eq!(
                next(mode, true, out, ""),
                Step::Failed(format!("{}: unexpected reply {out:?}", mode.arg())),
                "{mode:?} {out}"
            );
        }
        assert_eq!(
            next(
                Mode::Deploy,
                false,
                "",
                "mkdir: cannot create\nshort or corrupt: 3 of 5 bytes\n\n"
            ),
            Step::Failed("deploy failed: short or corrupt: 3 of 5 bytes".into())
        );
        assert_eq!(
            next(Mode::Check, false, "", " \n"),
            Step::Failed("check failed: no message".into())
        );
        assert_eq!(
            next(Mode::Check, false, "Error: the distribution is gone\n\n", ""),
            Step::Failed("check failed: Error: the distribution is gone".into())
        );
    }

    #[test]
    fn binary_path_ignores_a_trailing_slash() {
        assert_eq!(binary("/r/", "v-h"), "/r/core/v-h/zookeepr");
        assert_eq!(binary("/r", "v-h"), "/r/core/v-h/zookeepr");
    }
}
