//! The launch-scoped statusline of a Claude launch (M4.Q11, D48): which `--settings` value, if any, a spawn or
//! resume carries. A `statusLine` in the **project** or **local** settings suppresses the injection (zookeepr never
//! runs a repo-defined command, D34, and `--settings` would override it); a **user-scoped** command is chained by
//! the reporter, never copied into a file. Pure: the settings texts are read by `inject_sys`.

use serde_json::Value;

use super::b64;

/// The facts a launch's injection depends on.
#[derive(Clone, Copy, Debug)]
pub struct Inputs<'a> {
    /// `usage.claude.enabled` and `usage.claude.statusline`.
    pub enabled: bool,
    /// The versioned `zookeepr`'s absolute path.
    pub exe: &'a str,
    /// Command lines follow Windows quoting (no backslash escapes).
    pub windows: bool,
    /// The texts of `<claude config>/settings.json`, `<cwd>/.claude/settings.json` and
    /// `<cwd>/.claude/settings.local.json`, when those files exist.
    pub user: Option<&'a str>,
    pub project: Option<&'a str>,
    pub local: Option<&'a str>,
}

/// What a settings text says about `statusLine`.
#[derive(Debug, PartialEq, Eq)]
enum Line {
    Absent,
    /// A command statusline.
    Command(String),
    /// Anything else: not chainable, never overridden.
    Other,
}

fn line(text: Option<&str>) -> Line {
    let Some(Value::Object(root)) = text.and_then(|t| serde_json::from_str(t).ok()) else {
        return Line::Absent;
    };
    match root.get("statusLine") {
        None | Some(Value::Null) => Line::Absent,
        Some(Value::Object(sl)) => {
            let typed = sl.get("type").is_none_or(|t| t == "command");
            match sl.get("command") {
                Some(Value::String(cmd)) if typed && cmd.trim().is_empty() => Line::Absent,
                Some(Value::String(cmd)) if typed => Line::Command(cmd.clone()),
                _ => Line::Other,
            }
        }
        Some(_) => Line::Other,
    }
}

/// `path` as one shell word: bare when it needs no quoting, else double-quoted.
fn word(path: &str, windows: bool) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "/._-+:@%".contains(c) || (windows && c == '\\');
    if !path.is_empty() && path.chars().all(plain) {
        return path.to_owned();
    }
    let mut out = String::from("\"");
    for c in path.chars() {
        if matches!(c, '"' | '$' | '`') || (c == '\\' && !windows) {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

/// What an injected command holds after the program.
const REPORTER: &str = " usage report-claude";

/// Whether `text` is a value [`settings`] made, by whichever build.
pub fn ours(text: &str) -> bool {
    matches!(line(Some(text)), Line::Command(command) if command.contains(REPORTER))
}

/// The `--settings` value of a launch: `{"statusLine":{"type":"command","command":"<exe> usage report-claude
/// [--chain <b64>]"}}`; `None` when injection is off or the repo or the user already owns the statusline.
pub fn settings(inputs: &Inputs<'_>) -> Option<String> {
    if !inputs.enabled || line(inputs.project) != Line::Absent || line(inputs.local) != Line::Absent {
        return None;
    }
    let mut command = format!("{}{REPORTER}", word(inputs.exe, inputs.windows));
    match line(inputs.user) {
        Line::Absent => {}
        Line::Command(chained) => {
            command.push_str(" --chain ");
            command.push_str(&b64::encode(chained.as_bytes()));
        }
        Line::Other => return None,
    }
    let command = serde_json::to_string(&command).ok()?;
    Some(format!(r#"{{"statusLine":{{"type":"command","command":{command}}}}}"#))
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXE: &str = "/home/u/.local/share/zookeepr/core/0.4.0-1a2b3c4d/zookeepr";

    fn inputs() -> Inputs<'static> {
        Inputs {
            enabled: true,
            exe: EXE,
            windows: false,
            user: None,
            project: None,
            local: None,
        }
    }

    fn command_of(value: &str) -> String {
        let json: Value = serde_json::from_str(value).unwrap();
        json["statusLine"]["command"].as_str().unwrap().to_owned()
    }

    #[test]
    fn injected_when_unset() {
        let want = format!(r#"{{"statusLine":{{"type":"command","command":"{EXE} usage report-claude"}}}}"#);
        assert_eq!(settings(&inputs()), Some(want.clone()));
        let other_keys = r#"{"model":"opus","statusLine":null}"#;
        let mut i = inputs();
        i.user = Some(other_keys);
        i.project = Some("{}");
        i.local = Some("not json");
        assert_eq!(settings(&i), Some(want));
    }

    #[test]
    fn user_command_is_chained_byte_for_byte() {
        for cmd in ["~/bin/line.sh", "echo \"ü $HOME\"\n`x` 'y' \\", "a --chain b"] {
            let user = serde_json::json!({"statusLine": {"type": "command", "command": cmd}}).to_string();
            let mut i = inputs();
            i.user = Some(&user);
            let got = command_of(&settings(&i).unwrap());
            let (head, chain) = got.split_once(" --chain ").unwrap();
            assert_eq!(head, format!("{EXE} usage report-claude"));
            assert_eq!(b64::decode(chain).unwrap(), cmd.as_bytes());
        }
    }

    #[test]
    fn untyped_command_counts_as_command() {
        let mut i = inputs();
        i.user = Some(r#"{"statusLine":{"command":"x"}}"#);
        assert!(command_of(&settings(&i).unwrap()).ends_with(" --chain eA=="));
    }

    #[test]
    fn blank_user_command_is_no_statusline() {
        let mut i = inputs();
        i.user = Some(r#"{"statusLine":{"type":"command","command":"  "}}"#);
        assert!(!command_of(&settings(&i).unwrap()).contains("--chain"));
    }

    #[test]
    fn repo_statusline_suppresses_injection() {
        let some = r#"{"statusLine":{"type":"command","command":"repo-cmd"}}"#;
        for (project, local) in [(Some(some), None), (None, Some(some)), (Some(some), Some(some))] {
            let mut i = inputs();
            i.project = project;
            i.local = local;
            assert_eq!(settings(&i), None);
            i.user = Some(r#"{"statusLine":{"type":"command","command":"mine"}}"#);
            assert_eq!(settings(&i), None);
        }
        let mut i = inputs();
        i.local = Some(r#"{"statusLine":"x"}"#);
        assert_eq!(settings(&i), None);
    }

    #[test]
    fn unchainable_user_statusline_is_left_alone() {
        for user in [
            r#"{"statusLine":{"type":"static","command":"x"}}"#,
            r#"{"statusLine":{"type":"command"}}"#,
            r#"{"statusLine":{"type":"command","command":5}}"#,
            r#"{"statusLine":"x"}"#,
        ] {
            let mut i = inputs();
            i.user = Some(user);
            assert_eq!(settings(&i), None, "{user}");
        }
    }

    #[test]
    fn respects_switches() {
        let mut i = inputs();
        i.enabled = false;
        assert_eq!(settings(&i), None);
    }

    #[test]
    fn exe_with_special_characters_is_quoted() {
        let mut i = inputs();
        i.exe = "/home/a b/$x/\"q\"/zk";
        assert_eq!(
            command_of(&settings(&i).unwrap()),
            r#""/home/a b/\$x/\"q\"/zk" usage report-claude"#
        );
        i.exe = r"C:\Program Files\zk\zookeepr.exe";
        i.windows = true;
        assert_eq!(
            command_of(&settings(&i).unwrap()),
            r#""C:\Program Files\zk\zookeepr.exe" usage report-claude"#
        );
        i.exe = r"C:\zk\zookeepr.exe";
        assert_eq!(
            command_of(&settings(&i).unwrap()),
            r"C:\zk\zookeepr.exe usage report-claude"
        );
        i.windows = false;
        assert_eq!(
            command_of(&settings(&i).unwrap()),
            r#""C:\\zk\\zookeepr.exe" usage report-claude"#
        );
    }
}
