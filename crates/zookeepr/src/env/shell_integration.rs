//! Shell integration (M1.T12, D21, PLAN §Shell integration): OSC 7 (cwd) and OSC 133 (prompt marks) from bash,
//! zsh, fish and PowerShell, and a cwd `PROMPT` for cmd. The scripts are embedded here and written under the
//! versioned core dir (`<core>/<ver>-<hash8>/shell/`), never a cache dir; user rc files are never touched.
//!
//! Deciding code is pure ([`kind_of`], [`stale`], [`inject`], [`pwsh_command`]); [`ensure`] is the one place that
//! writes. One global switch (`[shell_integration] enabled`) decides whether the caller asks for either.

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};

use crate::term::spawn::Os;

/// Name of the directory under the versioned core dir that holds the scripts.
pub const DIR: &str = "shell";

/// One embedded script and where it lives, relative to [`DIR`].
#[derive(Clone, Copy, Debug)]
pub struct Script {
    pub path: &'static str,
    pub content: &'static str,
}

pub const BASH: Script = Script {
    path: "zookeepr.bash",
    content: include_str!("../../assets/shell/zookeepr.bash"),
};
pub const ZSH: Script = Script {
    path: "zsh/.zshenv",
    content: include_str!("../../assets/shell/zsh/.zshenv"),
};
/// Read by fish from the `vendor_conf.d` of every `XDG_DATA_DIRS` entry: the entry is the [`DIR`] itself.
pub const FISH: Script = Script {
    path: "fish/vendor_conf.d/zookeepr.fish",
    content: include_str!("../../assets/shell/fish/vendor_conf.d/zookeepr.fish"),
};
/// Also the text of the pwsh `-EncodedCommand`; the file is for inspection and parity (AC-SHELL-11).
pub const PWSH: Script = Script {
    path: "zookeepr.ps1",
    content: include_str!("../../assets/shell/zookeepr.ps1"),
};

/// Every script, in write order.
pub const SCRIPTS: [Script; 4] = [BASH, ZSH, FISH, PWSH];

/// `PROMPT` of cmd: the cwd as OSC 9;9, then the usual `$P$G` (AC-SHELL-05).
pub const CMD_PROMPT: &str = r"$e]9;9;$P$e\$P$G";

/// Where the scripts of the versioned core dir `core_version_dir` live.
pub fn shell_dir(core_version_dir: &Path) -> PathBuf {
    core_version_dir.join(DIR)
}

/// The shells with an integration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Bash,
    Zsh,
    Fish,
    /// PowerShell 7 and Windows PowerShell 5.1.
    Pwsh,
    Cmd,
}

/// The integration for the shell program `program` on `os`, if there is one. Unix: bash, zsh, fish, pwsh.
/// Windows: pwsh, powershell and cmd. Matches the file name only, ignoring case and a `.exe` suffix; both
/// path separators split, whatever the host.
pub fn kind_of(os: Os, program: &OsStr) -> Option<Kind> {
    let program = program.to_str()?;
    let name = program.rsplit(['/', '\\']).next()?.to_ascii_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    match (os, name) {
        (Os::Unix, "bash") => Some(Kind::Bash),
        (Os::Unix, "zsh") => Some(Kind::Zsh),
        (Os::Unix, "fish") => Some(Kind::Fish),
        (_, "pwsh") | (Os::Windows, "powershell") => Some(Kind::Pwsh),
        (Os::Windows, "cmd") => Some(Kind::Cmd),
        _ => None,
    }
}

/// The scripts under `dir` ([`shell_dir`]) that are missing or differ from the embedded copy; `current` reads a
/// file (`None` when it does not exist or cannot be read).
pub fn stale(dir: &Path, current: impl Fn(&Path) -> Option<Vec<u8>>) -> Vec<Script> {
    SCRIPTS
        .into_iter()
        .filter(|script| current(&dir.join(script.path)).is_none_or(|bytes| bytes != script.content.as_bytes()))
        .collect()
}

/// Writes the stale scripts under `dir`, each through a temp file and a rename so a shell that starts meanwhile
/// never reads half a script. Scripts that are current are not rewritten.
pub fn ensure(dir: &Path) -> io::Result<()> {
    for script in stale(dir, |path| std::fs::read(path).ok()) {
        let path = dir.join(script.path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
        std::fs::write(&tmp, script.content)?;
        if let Err(err) = std::fs::rename(&tmp, &path) {
            let _ = std::fs::remove_file(&tmp);
            return Err(err);
        }
    }
    Ok(())
}

/// The `-EncodedCommand` payload of the pwsh integration: the script as base64 of UTF-16LE.
pub fn pwsh_command() -> String {
    encoded(PWSH.content)
}

/// [`pwsh_command`] with `then` run after the script, on a line of its own (a resumed shell's helper call, D41).
pub fn pwsh_command_then(then: &str) -> String {
    encoded(&format!("{}\n{then}", PWSH.content))
}

/// `script` as the base64 of its UTF-16LE, what `-EncodedCommand` takes.
fn encoded(script: &str) -> String {
    let utf16: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    base64(&utf16)
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let byte = |i: usize| u32::from(chunk.get(i).copied().unwrap_or(0));
        let n = (byte(0) << 16) + (byte(1) << 8) + byte(2);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The variable `name` in `env`.
fn get<'a>(os: Os, env: &'a [(OsString, OsString)], name: &str) -> Option<&'a OsString> {
    env.iter()
        .find(|(key, _)| key.to_str().is_some_and(|key| os.is(key, name)))
        .map(|(_, value)| value)
}

/// Sets `name` to `value`, replacing the variable of that name.
fn set(os: Os, env: &mut Vec<(OsString, OsString)>, name: &str, value: OsString) {
    match env
        .iter_mut()
        .find(|(key, _)| key.to_str().is_some_and(|key| os.is(key, name)))
    {
        Some((_, old)) => *old = value,
        None => env.push((name.into(), value)),
    }
}

fn remove(os: Os, env: &mut Vec<(OsString, OsString)>, name: &str) {
    env.retain(|(key, _)| !key.to_str().is_some_and(|key| os.is(key, name)));
}

/// What `kind` needs to start with its integration: the argv to run and the changes to `env`. `argv[0]` is the
/// shell, `login` says whether it is a login shell, `dir` is [`shell_dir`] (its scripts exist, see [`ensure`]).
///
/// - bash: `--rcfile <dir>/zookeepr.bash -i`, which replaces `-l`; the script sources the login files itself
///   when `ZOOKEEPR_SHELL_LOGIN` is set.
/// - zsh: `ZDOTDIR` is ours, the user's saved in `ZOOKEEPR_USER_ZDOTDIR` (empty when there was none).
/// - fish: `dir` first in `XDG_DATA_DIRS` (fish reads `<entry>/fish/vendor_conf.d`).
/// - pwsh: `-NoLogo -NoExit -EncodedCommand <script>`.
/// - cmd: `PROMPT`.
pub fn inject(
    kind: Kind,
    os: Os,
    login: bool,
    dir: &Path,
    mut argv: Vec<OsString>,
    env: &mut Vec<(OsString, OsString)>,
) -> Vec<OsString> {
    match kind {
        Kind::Bash => {
            argv.truncate(1);
            argv.extend(["--rcfile".into(), dir.join(BASH.path).into_os_string(), "-i".into()]);
            remove(os, env, "ZOOKEEPR_SHELL_LOGIN");
            if login {
                env.push(("ZOOKEEPR_SHELL_LOGIN".into(), "1".into()));
            }
        }
        Kind::Zsh => {
            let user = get(os, env, "ZDOTDIR").cloned().unwrap_or_default();
            set(os, env, "ZOOKEEPR_USER_ZDOTDIR", user);
            set(os, env, "ZDOTDIR", dir.join("zsh").into_os_string());
        }
        Kind::Fish => {
            let mut value = dir.as_os_str().to_owned();
            value.push(":");
            match get(os, env, "XDG_DATA_DIRS").filter(|old| !old.is_empty()) {
                Some(old) => value.push(old),
                // What fish and the XDG spec assume when it is unset; ours must not hide them.
                None => value.push("/usr/local/share:/usr/share"),
            }
            set(os, env, "XDG_DATA_DIRS", value);
        }
        Kind::Pwsh => {
            argv.truncate(1);
            argv.extend([
                "-NoLogo".into(),
                "-NoExit".into(),
                "-EncodedCommand".into(),
                pwsh_command().into(),
            ]);
        }
        Kind::Cmd => set(os, env, "PROMPT", CMD_PROMPT.into()),
    }
    argv
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn os(s: &str) -> OsString {
        s.into()
    }

    fn vars(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        pairs.iter().map(|(k, v)| (os(k), os(v))).collect()
    }

    fn argv(items: &[&str]) -> Vec<OsString> {
        items.iter().map(|s| os(s)).collect()
    }

    const DIR: &str = "/core/0.1.0-abcd1234/shell";

    #[test]
    fn kind_by_file_name() {
        let k = |os, p: &str| kind_of(os, OsStr::new(p));
        assert_eq!(k(Os::Unix, "/usr/bin/bash"), Some(Kind::Bash));
        assert_eq!(k(Os::Unix, "/bin/zsh"), Some(Kind::Zsh));
        assert_eq!(k(Os::Unix, "/usr/bin/fish"), Some(Kind::Fish));
        assert_eq!(k(Os::Unix, "/usr/bin/pwsh"), Some(Kind::Pwsh));
        assert_eq!(k(Os::Unix, "bash"), Some(Kind::Bash));
        for other in [
            "/bin/sh",
            "/bin/dash",
            "/usr/bin/nu",
            "/opt/bash/bin/sh",
            "/usr/bin/powershell",
            "cmd",
            "",
            "/bin/",
        ] {
            assert_eq!(k(Os::Unix, other), None, "{other}");
        }
        assert_eq!(
            k(Os::Windows, r"C:\Program Files\PowerShell\7\pwsh.exe"),
            Some(Kind::Pwsh)
        );
        assert_eq!(
            k(
                Os::Windows,
                r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"
            ),
            Some(Kind::Pwsh)
        );
        assert_eq!(k(Os::Windows, r"C:\Windows\System32\CMD.EXE"), Some(Kind::Cmd));
        assert_eq!(k(Os::Windows, r"C:\Windows\System32\cmd"), Some(Kind::Cmd));
        for other in [
            r"C:\Program Files\Git\bin\bash.exe",
            r"C:\x\zsh.exe",
            r"C:\x\fish.exe",
            r"C:\x\nu.exe",
        ] {
            assert_eq!(k(Os::Windows, other), None, "{other}");
        }
        assert_eq!(kind_of(Os::Unix, OsStr::new("")), None);
        assert_eq!(k(Os::Unix, r"C:\x\bash.exe"), Some(Kind::Bash), "both separators split");
    }

    #[cfg(unix)]
    #[test]
    fn kind_of_non_utf8_is_none() {
        use std::os::unix::ffi::OsStrExt;
        assert_eq!(kind_of(Os::Unix, OsStr::from_bytes(b"/bin/ba\xffsh")), None);
    }

    #[test]
    fn stale_lists_missing_and_changed_scripts_only() {
        let dir = Path::new("/d");
        let none: HashMap<PathBuf, Vec<u8>> = HashMap::new();
        let all = stale(dir, |p| none.get(p).cloned());
        assert_eq!(all.len(), SCRIPTS.len());

        let mut files: HashMap<PathBuf, Vec<u8>> = SCRIPTS
            .iter()
            .map(|s| (dir.join(s.path), s.content.as_bytes().to_vec()))
            .collect();
        assert!(stale(dir, |p| files.get(p).cloned()).is_empty());

        files.insert(dir.join(ZSH.path), b"old".to_vec());
        files.remove(&dir.join(FISH.path));
        let paths: Vec<&str> = stale(dir, |p| files.get(p).cloned()).iter().map(|s| s.path).collect();
        assert_eq!(paths, [ZSH.path, FISH.path]);

        // A copy that is a prefix of the embedded one, or has it as a prefix, is stale as well.
        files.insert(dir.join(ZSH.path), ZSH.content.as_bytes()[1..].to_vec());
        files.insert(dir.join(FISH.path), [FISH.content.as_bytes(), b"\n"].concat());
        assert_eq!(stale(dir, |p| files.get(p).cloned()).len(), 2);
        // An empty file is a file, and it differs.
        files.insert(dir.join(FISH.path), Vec::new());
        files.insert(dir.join(ZSH.path), ZSH.content.as_bytes().to_vec());
        assert_eq!(stale(dir, |p| files.get(p).cloned()).len(), 1);
    }

    #[test]
    fn ensure_writes_missing_and_stale_scripts_and_leaves_current_ones() {
        let root = std::env::temp_dir().join(format!("zk-si-unit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = shell_dir(&root.join("core").join("0.1.0-abcd1234"));
        ensure(&dir).unwrap();
        for script in SCRIPTS {
            assert_eq!(std::fs::read_to_string(dir.join(script.path)).unwrap(), script.content);
        }
        assert!(stale(&dir, |p| std::fs::read(p).ok()).is_empty());
        let names: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names.len(), 4, "bash, ps1 and the two dirs, no temp files: {names:?}");

        std::fs::write(dir.join(BASH.path), "stale").unwrap();
        std::fs::write(dir.join(ZSH.path), ZSH.content).unwrap();
        let before = std::fs::metadata(dir.join(ZSH.path)).unwrap().modified().unwrap();
        ensure(&dir).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join(BASH.path)).unwrap(), BASH.content);
        assert_eq!(
            std::fs::metadata(dir.join(ZSH.path)).unwrap().modified().unwrap(),
            before
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn ensure_fails_when_the_dir_cannot_be_made() {
        let root = std::env::temp_dir().join(format!("zk-si-unit-blocked-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("file");
        std::fs::write(&file, "").unwrap();
        assert!(ensure(&file.join("shell")).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn base64_matches_rfc4648() {
        for (input, expected) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(input.as_bytes()), expected, "{input:?}");
        }
        assert_eq!(base64(&[0xfb, 0xff, 0xfe]), "+//+");
        assert_eq!(base64(&[0, 0, 0]), "AAAA");
        assert_eq!(base64(&[0xff, 0xff, 0xff]), "////");
    }

    /// Decodes the command back: UTF-16LE of exactly the embedded script.
    #[test]
    fn pwsh_command_then_runs_after_the_script() {
        // The same encoding as `pwsh_command`, with the extra line after the script.
        assert_eq!(pwsh_command_then("& x"), encoded(&format!("{}\n& x", PWSH.content)));
        assert_ne!(pwsh_command_then("& x"), pwsh_command());
        assert!(pwsh_command_then("& x").len() > pwsh_command().len());
    }

    #[test]
    fn pwsh_command_is_the_script_as_utf16le_base64() {
        let encoded = pwsh_command();
        let mut bytes = Vec::new();
        let mut acc = 0u32;
        let mut bits = 0;
        for c in encoded.bytes().take_while(|c| *c != b'=') {
            let v = match c {
                b'A'..=b'Z' => c - b'A',
                b'a'..=b'z' => c - b'a' + 26,
                b'0'..=b'9' => c - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                other => panic!("not base64: {other}"),
            };
            acc = (acc << 6) | u32::from(v);
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                bytes.push(u8::try_from((acc >> bits) & 0xff).unwrap());
            }
        }
        let units: Vec<u16> = bytes.chunks(2).map(|p| u16::from_le_bytes([p[0], p[1]])).collect();
        assert_eq!(String::from_utf16(&units).unwrap(), PWSH.content);
        assert!(
            encoded.len() < 16 * 1024,
            "command line budget (32767 chars on Windows): {}",
            encoded.len()
        );
    }

    #[test]
    #[cfg(unix)]
    fn bash_gets_rcfile_and_login_flag_via_env() {
        let mut env = vars(&[("A", "1"), ("ZOOKEEPR_SHELL_LOGIN", "stale")]);
        let out = inject(
            Kind::Bash,
            Os::Unix,
            true,
            Path::new(DIR),
            argv(&["/bin/bash", "-l"]),
            &mut env,
        );
        assert_eq!(
            out,
            argv(&["/bin/bash", "--rcfile", &format!("{DIR}/zookeepr.bash"), "-i"])
        );
        assert_eq!(env, vars(&[("A", "1"), ("ZOOKEEPR_SHELL_LOGIN", "1")]));
        let mut env = vars(&[("A", "1"), ("ZOOKEEPR_SHELL_LOGIN", "stale")]);
        let out = inject(
            Kind::Bash,
            Os::Unix,
            false,
            Path::new(DIR),
            argv(&["/bin/bash"]),
            &mut env,
        );
        assert_eq!(
            out,
            argv(&["/bin/bash", "--rcfile", &format!("{DIR}/zookeepr.bash"), "-i"])
        );
        assert_eq!(
            env,
            vars(&[("A", "1")]),
            "a non-login shell never inherits the login flag"
        );
    }

    #[test]
    #[cfg(unix)]
    fn zsh_saves_the_users_zdotdir_and_keeps_argv() {
        let mut env = vars(&[("ZDOTDIR", "/home/u/zdot"), ("A", "1")]);
        let out = inject(
            Kind::Zsh,
            Os::Unix,
            true,
            Path::new(DIR),
            argv(&["/bin/zsh", "-l"]),
            &mut env,
        );
        assert_eq!(out, argv(&["/bin/zsh", "-l"]));
        assert_eq!(
            env,
            vars(&[
                ("ZDOTDIR", &format!("{DIR}/zsh")),
                ("A", "1"),
                ("ZOOKEEPR_USER_ZDOTDIR", "/home/u/zdot")
            ])
        );
        let mut env = vars(&[("A", "1")]);
        inject(
            Kind::Zsh,
            Os::Unix,
            true,
            Path::new(DIR),
            argv(&["/bin/zsh", "-l"]),
            &mut env,
        );
        assert_eq!(
            env,
            vars(&[
                ("A", "1"),
                ("ZOOKEEPR_USER_ZDOTDIR", ""),
                ("ZDOTDIR", &format!("{DIR}/zsh"))
            ]),
            "no user ZDOTDIR is saved as the empty string"
        );
    }

    #[test]
    fn fish_puts_the_dir_first_and_keeps_the_rest_in_order() {
        let mut env = vars(&[("XDG_DATA_DIRS", "/a:/b")]);
        let out = inject(
            Kind::Fish,
            Os::Unix,
            true,
            Path::new(DIR),
            argv(&["/bin/fish", "-l"]),
            &mut env,
        );
        assert_eq!(out, argv(&["/bin/fish", "-l"]));
        assert_eq!(env, vars(&[("XDG_DATA_DIRS", &format!("{DIR}:/a:/b"))]));
        for unset in [vars(&[]), vars(&[("XDG_DATA_DIRS", "")])] {
            let mut env = unset;
            inject(Kind::Fish, Os::Unix, true, Path::new(DIR), argv(&["fish"]), &mut env);
            assert_eq!(
                env,
                vars(&[("XDG_DATA_DIRS", &format!("{DIR}:/usr/local/share:/usr/share"))])
            );
        }
    }

    #[test]
    fn pwsh_gets_the_encoded_command() {
        let mut env = vars(&[("A", "1")]);
        let out = inject(
            Kind::Pwsh,
            Os::Windows,
            false,
            Path::new(DIR),
            argv(&["pwsh.exe"]),
            &mut env,
        );
        assert_eq!(out[..4], argv(&["pwsh.exe", "-NoLogo", "-NoExit", "-EncodedCommand"]));
        assert_eq!(out[4], os(&pwsh_command()));
        assert_eq!(out.len(), 5);
        assert_eq!(env, vars(&[("A", "1")]));
    }

    #[test]
    fn cmd_gets_the_prompt_and_windows_names_ignore_case() {
        assert_eq!(CMD_PROMPT, "$e]9;9;$P$e\\$P$G");
        let mut env = vars(&[("Prompt", "$P$G"), ("A", "1")]);
        let out = inject(
            Kind::Cmd,
            Os::Windows,
            false,
            Path::new(DIR),
            argv(&["cmd.exe"]),
            &mut env,
        );
        assert_eq!(out, argv(&["cmd.exe"]));
        assert_eq!(env, vars(&[("Prompt", CMD_PROMPT), ("A", "1")]));
        let mut env = vars(&[("A", "1")]);
        inject(
            Kind::Cmd,
            Os::Windows,
            false,
            Path::new(DIR),
            argv(&["cmd.exe"]),
            &mut env,
        );
        assert_eq!(env, vars(&[("A", "1"), ("PROMPT", CMD_PROMPT)]));
    }

    /// The scripts carry what the integration contract needs (the installed shells run them in
    /// `tests/shell_integration.rs`; fish and pwsh are checked here when they are not installed).
    #[test]
    fn scripts_carry_the_marks_and_chain_user_hooks() {
        for needle in [
            "133;A",
            "133;B",
            "133;C",
            "133;D;",
            "]7;file://",
            "PS0",
            "PROMPT_COMMAND",
            "ZOOKEEPR_BIN_DIR",
        ] {
            assert!(BASH.content.contains(needle), "bash: {needle}");
        }
        assert!(BASH.content.contains("--rcfile") || BASH.content.contains("bash_profile"));
        for needle in [
            "ZOOKEEPR_USER_ZDOTDIR",
            "add-zsh-hook precmd",
            "add-zsh-hook preexec",
            "add-zsh-hook chpwd",
            "133;D;",
            "]7;file://",
        ] {
            assert!(ZSH.content.contains(needle), "zsh: {needle}");
        }
        for needle in [
            "--on-event fish_prompt",
            "--on-event fish_preexec",
            "--on-event fish_postexec",
            "--on-variable PWD",
            "functions -c fish_prompt",
            "133;A",
            "133;B",
            "133;C",
            "133;D;",
            "]7;file://",
            "style=url",
        ] {
            assert!(FISH.content.contains(needle), "fish: {needle}");
        }
        for needle in [
            "$function:prompt",
            "PSConsoleHostReadLine",
            "133;A",
            "133;B",
            "133;C",
            "133;D;",
            "]7;file://",
            "]9;9;",
            "OutputEncoding",
            "ZOOKEEPR_BIN_DIR",
        ] {
            assert!(PWSH.content.contains(needle), "pwsh: {needle}");
        }
    }
}
