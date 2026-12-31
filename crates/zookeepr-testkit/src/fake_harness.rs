//! The pure parts of `zk-fake-harness` (testing/E2E.md §2.4), shared by the binary and the test side: which harness
//! a process plays (`argv[0]`, or the npm entry point of `node <entry> …` on Windows), what its argv asks for (new,
//! resume, continue, open-or-create, `--help`, `--version`), the session log, the version lines, the npm-style
//! `.cmd` shim and the Windows control pipe name.

use std::path::Path;

/// The harnesses the fake plays.
pub const HARNESSES: [&str; 6] = ["claude", "codex", "pi", "omp", "opencode", "copilot"];

/// The minimum versions of research/agents.md §5 (the first with OSC 7501), printed by `--version` unless the plan
/// sets `[<harness>] version`.
pub fn min_version(harness: &str) -> Option<&'static str> {
    match harness {
        "claude" => Some("2.1.295"),
        "codex" => Some("0.163.0"),
        "pi" => Some("1.1.0"),
        "omp" => Some("18.10.3"),
        "opencode" => Some("2.1.0"),
        "copilot" => Some("1.0.107"),
        _ => None,
    }
}

/// What `<harness> --version` prints, in the real harness's shape.
pub fn version_line(harness: &str, version: Option<&str>) -> String {
    let v = version.or_else(|| min_version(harness)).unwrap_or("0.0.0");
    match harness {
        "claude" => format!("{v} (Claude Code)"),
        "codex" => format!("codex-cli {v}"),
        "opencode" => format!("opencode v{v}"),
        "copilot" => format!("GitHub Copilot CLI {v}.\nRun 'copilot update' to check for updates."),
        _ => v.to_owned(),
    }
}

/// The npm package entry point of `harness`, relative to `node_modules/`.
pub fn npm_entry(harness: &str) -> Option<&'static str> {
    match harness {
        "claude" => Some("@anthropic-ai/claude-code/cli.js"),
        "codex" => Some("@openai/codex/bin/codex.js"),
        "pi" => Some("@earendil-works/pi-coding-agent/dist/cli.js"),
        "omp" => Some("@oh-my-pi/pi-coding-agent/dist/cli.js"),
        "opencode" => Some("@opencode/cli/bin/opencode.exe"),
        "copilot" => Some("@github/copilot/npm-loader.js"),
        _ => None,
    }
}

/// The npm (`cmd-shim`) launcher `<harness>.cmd`: runs `%dp0%\node.exe` (else `node`) on the package entry point, or an
/// entry point that is a program itself.
pub fn npm_shim(harness: &str) -> Option<String> {
    let entry = npm_entry(harness)?.replace('/', "\\");
    let head = [
        "@ECHO off".to_owned(),
        "GOTO start".to_owned(),
        ":find_dp0".to_owned(),
        "SET dp0=%~dp0".to_owned(),
        "EXIT /b".to_owned(),
        ":start".to_owned(),
        "SETLOCAL".to_owned(),
        "CALL :find_dp0".to_owned(),
    ];
    let program = [format!("\"%dp0%\\node_modules\\{entry}\"   %*")];
    let script = [
        String::new(),
        "IF EXIST \"%dp0%\\node.exe\" (".to_owned(),
        "  SET \"_prog=%dp0%\\node.exe\"".to_owned(),
        ") ELSE (".to_owned(),
        "  SET \"_prog=node\"".to_owned(),
        "  SET PATHEXT=%PATHEXT:;.JS;=;%".to_owned(),
        ")".to_owned(),
        String::new(),
        format!(
            "endLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & \"%_prog%\"  \"%dp0%\\node_modules\\{entry}\" %*"
        ),
    ];
    let run: &[String] = if entry.ends_with(".exe") { &program } else { &script };
    Some(head.iter().chain(run).map(|l| format!("{l}\r\n")).collect())
}

/// The last component of a path written with either separator.
fn base_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// The harness a process plays and where its harness argv starts in `args` (the full process argv): the name of
/// `argv[0]` without `.exe`, or for `node <entry> …` the harness whose npm entry point `<entry>` is.
pub fn personality(args: &[String]) -> Option<(String, usize)> {
    let name = base_name(args.first()?);
    let lower = name.to_ascii_lowercase();
    let stem = lower.strip_suffix(".exe").map_or(name, |_| &name[..name.len() - 4]);
    if !stem.eq_ignore_ascii_case("node") {
        return Some((stem.to_owned(), 1));
    }
    let entry = args.get(1)?.replace('\\', "/").to_ascii_lowercase();
    HARNESSES
        .iter()
        .find(|h| npm_entry(h).is_some_and(|e| entry.ends_with(&format!("node_modules/{e}"))))
        .map(|h| ((*h).to_owned(), 2))
}

/// What a launch asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// A new conversation (with `claude --session-id U`, a new session `U`).
    New,
    /// A known session (`claude --resume U`, `codex resume U`): it must exist.
    Resume,
    /// The newest session of this harness in this directory (`--continue`, `codex resume --last`).
    Continue,
    /// `pi`/`omp`/`copilot --session-id U`: opens or creates `U`.
    Open,
    Help,
    Version,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::New => "new",
            Mode::Resume => "resume",
            Mode::Continue => "continue",
            Mode::Open => "open",
            Mode::Help => "help",
            Mode::Version => "version",
        }
    }
}

/// A launch's argv, read the way the harness reads it (research/agents.md §5 table).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invocation {
    pub mode: Mode,
    pub session: Option<String>,
    /// The first positional argument: the initial prompt.
    pub prompt: Option<String>,
}

/// Parses `argv` (without the program) as `harness` would.
pub fn invocation(harness: &str, argv: &[String]) -> Invocation {
    let mut inv = Invocation {
        mode: Mode::New,
        session: None,
        prompt: None,
    };
    match argv {
        [only] if only == "--help" => inv.mode = Mode::Help,
        [only] if only == "--version" => inv.mode = Mode::Version,
        _ => {}
    }
    if inv.mode != Mode::New {
        return inv;
    }
    let mut args = argv.iter();
    let mut positional = Vec::new();
    while let Some(arg) = args.next() {
        match (harness, arg.as_str()) {
            // The end of options: what follows is positional, never a flag or a subcommand.
            (_, "--") => positional.extend(args.by_ref().cloned()),
            ("codex", "resume") if positional.is_empty() => {
                inv.mode = Mode::Continue;
                for rest in args.by_ref() {
                    if !rest.starts_with('-') && inv.session.is_none() {
                        inv.mode = Mode::Resume;
                        inv.session = Some(rest.clone());
                    }
                }
            }
            // Codex has no session or continue flags: only `resume` reaches a saved chat.
            ("codex", flag) if flag.starts_with('-') => {}
            (_, "--session-id") => {
                inv.mode = if harness == "claude" { Mode::New } else { Mode::Open };
                inv.session = args.next().cloned();
            }
            ("claude", "--resume" | "-r") => {
                inv.mode = Mode::Resume;
                inv.session = args.next().cloned();
            }
            // A hand-typed omp or Pi session resumes from its session file (D41): the fake's sessions are
            // `<h>/fake/sessions/<id>`, so the file's name is the id.
            ("omp" | "copilot", flag) if flag.starts_with("--resume=") => {
                inv.mode = Mode::Resume;
                inv.session = Some(file_session(&flag["--resume=".len()..]));
            }
            ("pi", "--session") => {
                inv.mode = Mode::Resume;
                inv.session = args.next().map(|value| file_session(value));
            }
            // OpenCode's operand is a folder; its prompt is an option.
            ("opencode", "--session") => {
                inv.mode = Mode::Resume;
                inv.session = args.next().cloned();
            }
            ("opencode", flag) if flag.starts_with("--prompt=") => {
                inv.prompt = Some(flag["--prompt=".len()..].to_owned());
            }
            // Copilot has no operand.
            ("copilot", flag) if flag.starts_with("--interactive=") => {
                inv.prompt = Some(flag["--interactive=".len()..].to_owned());
            }
            (_, "--continue" | "-c") => inv.mode = Mode::Continue,
            // Claude takes `--settings <json|file>`: its value is not the prompt.
            ("claude", SETTINGS_FLAG) => {
                args.next();
            }
            _ if !arg.starts_with('-') => positional.push(arg.clone()),
            _ => {}
        }
    }
    if !matches!(harness, "opencode" | "copilot") {
        inv.prompt = positional.into_iter().next();
    }
    inv
}

/// The session a `--resume=`/`--session` value names: a path's last component, else the id itself.
fn file_session(value: &str) -> String {
    value.rsplit(['/', '\\']).next().unwrap_or(value).to_owned()
}

/// One line of `<h>/fake/sessions.jsonl`, the creation order of the fake's sessions.
pub fn session_line(id: &str, harness: &str, cwd: &Path) -> String {
    serde_json::json!({"id": id, "harness": harness, "cwd": cwd}).to_string()
}

/// Where the fake Claude Code keeps session `id` started in `cwd`, as Claude Code does: its config dir `config`
/// (`CLAUDE_CONFIG_DIR`, else the isolated instance's `<h>/providers/claude`), then
/// `projects/<cwd with every UTF-16 unit but an ASCII letter or digit as '-'>/<id>.jsonl`. A test removes it to
/// model a session quit before its first message, which Claude Code never writes.
pub fn claude_transcript(config: &Path, cwd: &Path, id: &str) -> std::path::PathBuf {
    let name: String = cwd
        .to_string_lossy()
        .chars()
        .flat_map(|c| {
            let (keep, units) = if c.is_ascii_alphanumeric() {
                (c, 1)
            } else {
                ('-', c.len_utf16())
            };
            std::iter::repeat_n(keep, units)
        })
        .collect();
    config.join("projects").join(name).join(format!("{id}.jsonl"))
}

/// Whether the fake Claude Code started in `cwd` finds session `id`, as Claude Code 2.1.357 does: in that project's
/// directory, else in exactly one other.
pub fn claude_finds(config: &Path, cwd: &Path, id: &str) -> bool {
    let own = claude_transcript(config, cwd, id);
    let elsewhere = || {
        let projects = std::fs::read_dir(config.join("projects"))
            .into_iter()
            .flatten()
            .flatten();
        projects
            .filter(|project| project.path().join(format!("{id}.jsonl")).is_file())
            .count()
            == 1
    };
    own.is_file() || elsewhere()
}

/// The newest session of `harness` created in `cwd`, from `sessions.jsonl`.
pub fn last_session(log: &str, harness: &str, cwd: &Path) -> Option<String> {
    let cwd = cwd.to_string_lossy();
    log.lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|v| v["harness"] == harness && v["cwd"].as_str() == Some(cwd.as_ref()))
        .filter_map(|v| v["id"].as_str().map(str::to_owned))
        .next_back()
}

/// The Windows control pipe of launch `pid` of the home `<h>`: `\\.\pipe\zk-fake-<8 hex of h>-<pid>`.
pub fn ctl_pipe_name(home: &Path, pid: u32) -> String {
    let digest = crate::fnv64(home.to_string_lossy().as_bytes()) as u32;
    format!(r"\\.\pipe\zk-fake-{digest:08x}-{pid}")
}

/// `--settings`: the launch-scoped statusline zookeepr adds to every Claude launch (M4.Q11, D48).
const SETTINGS_FLAG: &str = "--settings";

/// `argv` without the statusline injection: the `--settings <json>` pair of a Claude launch, whose JSON must be
/// `{"statusLine":{"type":"command","command":"<exe> usage report-claude[ --chain <b64>]"}}`. Everything else, the
/// prompt after `--` included, is returned untouched for exact comparison.
#[track_caller]
pub fn without_statusline(argv: Vec<String>) -> Vec<String> {
    let Some(at) = argv.iter().take_while(|a| *a != "--").position(|a| a == SETTINGS_FLAG) else {
        return argv;
    };
    let json = argv.get(at + 1).expect("--settings has a value");
    let value: serde_json::Value = serde_json::from_str(json).expect("--settings is JSON");
    let line = &value["statusLine"];
    let command = line["command"].as_str().expect("a statusLine command");
    assert_eq!(line["type"], "command", "{json}");
    assert!(
        command.contains(" usage report-claude") && value.as_object().is_some_and(|o| o.len() == 1),
        "unexpected injected statusline: {json}"
    );
    let mut rest = argv;
    rest.drain(at..at + 2);
    rest
}

/// A fake launch record's `argv` (its arguments after the program name) without the statusline injection.
#[track_caller]
pub fn launch_argv(launch: &serde_json::Value) -> Vec<String> {
    without_statusline(serde_json::from_value(launch["argv"].clone()).expect("launch argv"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| (*x).to_owned()).collect()
    }

    fn inv(harness: &str, argv: &[&str]) -> (Mode, Option<String>, Option<String>) {
        let i = invocation(harness, &s(argv));
        (i.mode, i.session, i.prompt)
    }

    fn some(x: &str) -> Option<String> {
        Some(x.to_owned())
    }

    #[test]
    fn personality_from_argv0_or_node_entry() {
        assert_eq!(personality(&s(&["/h/fakebin/claude", "x"])), Some(("claude".into(), 1)));
        assert_eq!(personality(&s(&[r"C:\h\fakebin\Codex.EXE"])), Some(("Codex".into(), 1)));
        assert_eq!(personality(&s(&["pi"])), Some(("pi".into(), 1)));
        let entry = r"C:\h\fakebin\node_modules\@oh-my-pi\pi-coding-agent\dist\cli.js";
        assert_eq!(personality(&s(&["node.exe", entry, "-c"])), Some(("omp".into(), 2)));
        assert_eq!(
            personality(&s(&["/x/node", "/x/node_modules/@anthropic-ai/claude-code/cli.js"])),
            Some(("claude".into(), 2))
        );
        assert_eq!(personality(&s(&["node", "/x/other.js"])), None);
        assert_eq!(personality(&s(&["node"])), None);
        assert_eq!(personality(&[]), None);
    }

    #[test]
    fn omp_and_pi_resume_from_a_session_file() {
        assert_eq!(
            inv("omp", &["--resume=/h/fake/sessions/U"]),
            (Mode::Resume, some("U"), None)
        );
        assert_eq!(inv("omp", &["--resume=U"]), (Mode::Resume, some("U"), None));
        assert_eq!(
            inv("pi", &["--session", r"C:\h\fake\sessions\U"]),
            (Mode::Resume, some("U"), None)
        );
        assert_eq!(inv("pi", &["--session"]), (Mode::Resume, None, None));
    }

    #[test]
    fn opencode_takes_its_prompt_as_an_option() {
        assert_eq!(inv("opencode", &["--prompt=--help"]), (Mode::New, None, some("--help")));
        assert_eq!(
            inv("opencode", &["--session", "ses_1"]),
            (Mode::Resume, some("ses_1"), None)
        );
        assert_eq!(inv("opencode", &["--", "a folder"]), (Mode::New, None, None));
        let shim = npm_shim("opencode").unwrap_or_default();
        assert!(
            shim.ends_with("CALL :find_dp0\r\n\"%dp0%\\node_modules\\@opencode\\cli\\bin\\opencode.exe\"   %*\r\n")
        );
    }

    #[test]
    fn copilot_takes_its_prompt_as_an_option() {
        assert_eq!(
            inv("copilot", &["--session-id", "U", "--interactive=--help"]),
            (Mode::Open, some("U"), some("--help"))
        );
        assert_eq!(inv("copilot", &["--resume=U"]), (Mode::Resume, some("U"), None));
        assert_eq!(inv("copilot", &["update"]), (Mode::New, None, None));
        assert_eq!(
            version_line("copilot", None).lines().next(),
            Some("GitHub Copilot CLI 1.0.107.")
        );
    }

    #[test]
    fn claude_argv() {
        assert_eq!(
            inv("claude", &["--session-id", "U", "fix it"]),
            (Mode::New, some("U"), some("fix it"))
        );
        assert_eq!(inv("claude", &["--resume", "U"]), (Mode::Resume, some("U"), None));
        assert_eq!(
            inv("claude", &["--session-id", "U", "--settings", "{}", "--", "fix it"]),
            (Mode::New, some("U"), some("fix it"))
        );
        assert_eq!(
            inv("claude", &["--resume", "U", "--settings", "{}"]),
            (Mode::Resume, some("U"), None)
        );
        assert_eq!(inv("claude", &["-r", "U", "--x"]), (Mode::Resume, some("U"), None));
        assert_eq!(inv("claude", &["--continue"]), (Mode::Continue, None, None));
        assert_eq!(inv("claude", &["-c", "go"]), (Mode::Continue, None, some("go")));
        assert_eq!(inv("claude", &["--flag", "p1", "p2"]), (Mode::New, None, some("p1")));
        assert_eq!(
            inv("claude", &["--", "-dash prompt"]),
            (Mode::New, None, some("-dash prompt"))
        );
        assert_eq!(inv("claude", &["--session-id"]), (Mode::New, None, None));
        assert_eq!(inv("claude", &[]), (Mode::New, None, None));
    }

    #[test]
    fn pi_and_omp_open_or_create() {
        assert_eq!(
            inv("pi", &["--session-id", "S", "hi"]),
            (Mode::Open, some("S"), some("hi"))
        );
        assert_eq!(inv("omp", &["--session-id", "S"]), (Mode::Open, some("S"), None));
        assert_eq!(inv("omp", &["--continue"]), (Mode::Continue, None, None));
        // `--resume` is claude's only.
        assert_eq!(inv("pi", &["--resume", "S"]), (Mode::New, None, some("S")));
    }

    #[test]
    fn codex_argv() {
        assert_eq!(
            inv("codex", &["--no-daemon", "do it"]),
            (Mode::New, None, some("do it"))
        );
        assert_eq!(
            inv("codex", &["--no-daemon", "resume", "--last"]),
            (Mode::Continue, None, None)
        );
        assert_eq!(inv("codex", &["resume", "T1"]), (Mode::Resume, some("T1"), None));
        assert_eq!(inv("codex", &["resume", "T1", "T2"]), (Mode::Resume, some("T1"), None));
        // `resume` as the prompt's later word is not the subcommand.
        assert_eq!(inv("codex", &["fix", "resume"]), (Mode::New, None, some("fix")));
        assert_eq!(inv("codex", &["--session-id", "X"]), (Mode::New, None, some("X")));
        // After `--`, `resume` and flags are the prompt (clap).
        assert_eq!(
            inv("codex", &["--no-daemon", "--", "resume"]),
            (Mode::New, None, some("resume"))
        );
        assert_eq!(inv("codex", &["--", "--help"]), (Mode::New, None, some("--help")));
    }

    #[test]
    fn help_and_version_only_alone() {
        assert_eq!(inv("pi", &["--help"]).0, Mode::Help);
        assert_eq!(inv("pi", &["--version"]).0, Mode::Version);
        assert_eq!(inv("pi", &["--version", "x"]), (Mode::New, None, some("x")));
        let names: Vec<_> = [
            Mode::New,
            Mode::Resume,
            Mode::Continue,
            Mode::Open,
            Mode::Help,
            Mode::Version,
        ]
        .map(Mode::as_str)
        .into();
        assert_eq!(names, ["new", "resume", "continue", "open", "help", "version"]);
    }

    #[test]
    fn versions() {
        assert_eq!(version_line("claude", None), "2.1.295 (Claude Code)");
        assert_eq!(version_line("codex", Some("0.1.0")), "codex-cli 0.1.0");
        assert_eq!(version_line("pi", None), "1.1.0");
        assert_eq!(version_line("omp", None), "18.10.3");
        assert_eq!(version_line("zz", None), "0.0.0");
        assert!(
            HARNESSES
                .iter()
                .all(|h| min_version(h).is_some() && npm_entry(h).is_some())
        );
    }

    #[test]
    fn shim_runs_node_on_the_entry() {
        let shim = npm_shim("claude").unwrap_or_default();
        assert!(shim.ends_with("\"%_prog%\"  \"%dp0%\\node_modules\\@anthropic-ai\\claude-code\\cli.js\" %*\r\n"));
        assert!(shim.starts_with("@ECHO off\r\n"));
        assert!(shim.contains("SET \"_prog=%dp0%\\node.exe\""));
        assert_eq!(npm_shim("zz"), None);
    }

    #[test]
    fn last_session_is_per_harness_and_cwd() {
        let a = Path::new("/w/a");
        let log = [
            session_line("1", "claude", a),
            session_line("2", "pi", a),
            session_line("3", "claude", Path::new("/w/b")),
            session_line("4", "claude", a),
            "garbage".to_owned(),
        ]
        .join("\n");
        assert_eq!(last_session(&log, "claude", a), some("4"));
        assert_eq!(last_session(&log, "pi", a), some("2"));
        assert_eq!(last_session(&log, "omp", a), None);
        assert_eq!(last_session(&log, "claude", Path::new("/w/b")), some("3"));
    }

    #[test]
    fn statusline_injection_is_stripped_and_nothing_else() {
        let v = |items: &[&str]| items.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let json = r#"{"statusLine":{"type":"command","command":"/z/zk usage report-claude"}}"#;
        assert_eq!(
            without_statusline(v(&["--session-id", "U", "--settings", json, "--", "--settings"])),
            v(&["--session-id", "U", "--", "--settings"])
        );
        assert_eq!(without_statusline(v(&["--resume", "U"])), v(&["--resume", "U"]));
    }

    #[test]
    #[should_panic(expected = "unexpected injected statusline")]
    fn a_foreign_settings_value_is_refused() {
        without_statusline(vec![
            "--settings".into(),
            r#"{"statusLine":{"type":"command","command":"x"}}"#.into(),
        ]);
    }

    #[test]
    fn ctl_pipe_names_differ_per_home_and_pid() {
        let a = ctl_pipe_name(Path::new("/h/a"), 7);
        assert!(a.starts_with(r"\\.\pipe\zk-fake-") && a.ends_with("-7"));
        assert_eq!(a.len(), r"\\.\pipe\zk-fake-".len() + 8 + 2);
        assert_ne!(a, ctl_pipe_name(Path::new("/h/b"), 7));
    }
}
