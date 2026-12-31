//! `zookeepr agent report-session <harness>` (D41, User decisions 2026-12-19): what a harness's session hook
//! (Claude Code, Codex: the `SessionStart` JSON on stdin) or extension (omp, Pi: `--id`, `--path`, `--source`)
//! reports becomes an `agent.report_session` request. Pure: `report_sys` reads the environment and stdin, and
//! sends it.

use serde::Deserialize;
use zookeepr_proto::agent::SessionReport;
use zookeepr_proto::ids::TerminalId;

use super::harness::Harness;
use super::options;

/// The hidden noun and verb, dispatched before the CLI grammar.
pub const NOUN: &str = "agent";
pub const VERB: &str = "report-session";

/// The variable in which an extension tells the arguments of its agent, a JSON list. A variable, since the `zookeepr` of a
/// release before refuses an argument it does not know, and since others can read a command line.
pub const ARGV_ENV: &str = "ZOOKEEPR_AGENT_ARGV";

/// What follows `report-session`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Args {
    pub harness: String,
    pub id: Option<String>,
    pub path: Option<String>,
    pub source: Option<String>,
}

impl Args {
    /// Whether the session comes on stdin (a hook) rather than in the arguments (an extension).
    pub fn reads_stdin(&self) -> bool {
        self.id.is_none() && self.path.is_none()
    }
}

/// Parses `<harness> [--id <id>] [--path <path>] [--source <source>]`; `None` for anything else (an unknown
/// harness too: the hook stays silent).
pub fn parse(args: &[String]) -> Option<Args> {
    let (harness, rest) = args.split_first()?;
    Harness::from_key(harness)?;
    let mut parsed = Args {
        harness: harness.clone(),
        ..Args::default()
    };
    let mut rest = rest.iter();
    while let Some(flag) = rest.next() {
        let value = Some(rest.next()?.clone());
        match flag.as_str() {
            "--id" => parsed.id = value,
            "--path" => parsed.path = value,
            "--source" => parsed.source = value,
            _ => return None,
        }
    }
    Some(parsed)
}

/// The fields of a `SessionStart` hook's input that are read (Claude Code and Codex share them).
#[derive(Deserialize)]
struct HookInput {
    #[serde(default)]
    hook_event_name: Option<String>,
    #[serde(default)]
    session_id: Option<String>,
    #[serde(default)]
    transcript_path: Option<String>,
    #[serde(default)]
    source: Option<String>,
    /// Set for a subagent's session (Claude Code).
    #[serde(default)]
    agent_id: Option<serde_json::Value>,
}

/// The report of a hook whose stdin was `input`, for terminal `terminal` at `seq`; `None` for another event, a
/// subagent, or input that is not a hook's. `parent_session` is the value of the harness's
/// [`Spec::parent_session_env`](super::harness::Spec::parent_session_env) the hook inherited: a harness started from
/// another's shell carries its parent's, and does not report over it.
pub fn from_hook(
    args: &Args,
    input: &[u8],
    terminal: TerminalId,
    seq: u64,
    parent_session: Option<&str>,
) -> Option<SessionReport> {
    let hook: HookInput = serde_json::from_slice(input).ok()?;
    if hook
        .hook_event_name
        .as_deref()
        .is_some_and(|event| event != "SessionStart")
        || hook.agent_id.is_some()
    {
        return None;
    }
    let session_id = hook.session_id.filter(|id| !id.is_empty())?;
    if Harness::from_key(&args.harness).is_some_and(|harness| harness.spec().parent_session_env.is_some())
        && parent_session.is_some_and(|parent| !parent.is_empty() && parent != session_id)
    {
        return None;
    }
    Some(SessionReport {
        terminal,
        harness: args.harness.clone(),
        session_id: Some(session_id),
        path: hook.transcript_path.filter(|path| !path.is_empty()),
        source: hook.source.or_else(|| args.source.clone()),
        options: None,
        seq,
    })
}

/// The options in `argv`, the arguments of the agent itself as [`ARGV_ENV`] holds them. Its prompt and whatever else no
/// resume repeats end here.
fn told(harness: &str, argv: &str) -> Option<Vec<String>> {
    let argv: Vec<String> = serde_json::from_str(argv).ok()?;
    Some(options::keep(Harness::from_key(harness)?, &argv, &|_| true))
}

/// The report of an extension's arguments, with `argv` from [`ARGV_ENV`].
pub fn from_args(args: &Args, argv: Option<&str>, terminal: TerminalId, seq: u64) -> SessionReport {
    SessionReport {
        terminal,
        harness: args.harness.clone(),
        session_id: args.id.clone(),
        path: args.path.clone(),
        source: args.source.clone(),
        options: argv.and_then(|argv| told(&args.harness, argv)),
        seq,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const U: &str = "0150dfa9-cfda-469c-aca4-03b1d25b2a8f";

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    fn t() -> TerminalId {
        TerminalId::from_u32(7)
    }

    #[test]
    fn arguments_name_the_harness_and_maybe_the_session() {
        let claude = parse(&s(&["claude"])).unwrap();
        assert!(claude.reads_stdin());
        let omp = parse(&s(&["omp", "--path", "/s.jsonl", "--source", "startup", "--id", "a"])).unwrap();
        assert_eq!(
            omp,
            Args {
                harness: "omp".into(),
                id: Some("a".into()),
                path: Some("/s.jsonl".into()),
                source: Some("startup".into())
            }
        );
        assert!(!omp.reads_stdin());
        assert!(!parse(&s(&["pi", "--id", "x"])).unwrap().reads_stdin());
        assert!(!parse(&s(&["pi", "--path", "/x"])).unwrap().reads_stdin());
        assert!(parse(&s(&["pi", "--source", "x"])).unwrap().reads_stdin());
        for bad in [&[][..], &["vim"], &["claude", "--id"], &["claude", "--what", "x"]] {
            assert_eq!(parse(&s(bad)), None, "{bad:?}");
        }
    }

    fn hook(value: serde_json::Value) -> Vec<u8> {
        value.to_string().into_bytes()
    }

    #[test]
    fn a_session_start_hook_reports_its_session() {
        let args = parse(&s(&["claude"])).unwrap();
        let input = hook(json!({
            "hook_event_name": "SessionStart", "session_id": U, "transcript_path": "/t.jsonl",
            "source": "clear", "cwd": "/w"
        }));
        assert_eq!(
            from_hook(&args, &input, t(), 9, None),
            Some(SessionReport {
                terminal: t(),
                harness: "claude".into(),
                session_id: Some(U.into()),
                path: Some("/t.jsonl".into()),
                source: Some("clear".into()),
                options: None,
                seq: 9
            })
        );
        // No event name (an older harness) still counts; an empty path is none.
        let bare = from_hook(
            &args,
            &hook(json!({"session_id": U, "transcript_path": ""})),
            t(),
            1,
            None,
        )
        .unwrap();
        assert_eq!((bare.path, bare.source), (None, None));
    }

    #[test]
    fn other_events_subagents_and_garbage_report_nothing() {
        let args = parse(&s(&["claude"])).unwrap();
        for input in [
            hook(json!({"hook_event_name": "Stop", "session_id": U})),
            hook(json!({"hook_event_name": "SessionStart", "session_id": U, "agent_id": "a1"})),
            hook(json!({"hook_event_name": "SessionStart"})),
            hook(json!({"hook_event_name": "SessionStart", "session_id": ""})),
            b"not json".to_vec(),
            Vec::new(),
        ] {
            assert_eq!(from_hook(&args, &input, t(), 1, None), None, "{input:?}");
        }
    }

    #[test]
    fn a_codex_inside_another_codex_does_not_report_over_it() {
        let codex = parse(&s(&["codex"])).unwrap();
        let input = hook(json!({"hook_event_name": "SessionStart", "session_id": U}));
        assert_eq!(from_hook(&codex, &input, t(), 1, Some("other")), None);
        assert!(from_hook(&codex, &input, t(), 1, Some(U)).is_some());
        assert!(from_hook(&codex, &input, t(), 1, Some("")).is_some());
        // Only Codex sets it.
        let claude = parse(&s(&["claude"])).unwrap();
        assert!(from_hook(&claude, &input, t(), 1, Some("other")).is_some());
    }

    #[test]
    fn an_extension_reports_its_arguments() {
        let args = parse(&s(&["pi", "--path", "/s.jsonl", "--source", "fork"])).unwrap();
        let report = from_args(&args, None, t(), 3);
        assert_eq!(report.options, None);
        assert_eq!(
            (
                report.harness.as_str(),
                report.session_id,
                report.path.as_deref(),
                report.source.as_deref(),
                report.seq
            ),
            ("pi", None, Some("/s.jsonl"), Some("fork"), 3)
        );
        let told = |argv: &str| from_args(&args, Some(argv), t(), 3).options;
        assert_eq!(
            told(r#"["--no-tools","--api-key","x","fix the login"]"#),
            Some(s(&["--no-tools"]))
        );
        assert_eq!(told("[]"), Some(Vec::new()), "none is an answer");
        assert_eq!(told("no list"), None);
    }
}
