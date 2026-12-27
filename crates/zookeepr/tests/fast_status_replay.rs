//! M3.X1 / AC-AGENT-15, 17: recorded OSC 7501 / OSC 133 streams of the harnesses, replayed through the daemon's
//! VT (`zookeepr-vt`, no PTY) into the status machine. Each `tests/fixtures/vt/<harness>/<case>.vt` has its expected
//! display sequence, final generation and reason, and the display after seen and after exit beside it in
//! `<case>.expect`.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use zookeepr::agent::harness;
use zookeepr::status::{self, Event, Report};
use zookeepr_proto::model::{AgentStatus, Reason, Shown};
use zookeepr_vt::{Hooks, ProgramStatus, SemanticPrompt, Terminal};

/// What the VT handed the daemon, in order.
#[derive(Debug)]
enum Fed {
    Status(ProgramStatus<'static>),
    PromptStart,
}

struct Replay {
    status: AgentStatus,
    /// The display after each status change, repeats collapsed.
    displays: Vec<Option<Shown>>,
    probe_replies: usize,
    events: usize,
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/vt")
}

fn replay(bytes: &[u8]) -> Replay {
    let fed: Arc<Mutex<Vec<Fed>>> = Arc::default();
    let replies: Arc<Mutex<Vec<Vec<u8>>>> = Arc::default();
    let hooks = Hooks::new()
        .on_write_pty({
            let replies = Arc::clone(&replies);
            move |bytes| replies.lock().unwrap().push(bytes.to_vec())
        })
        .on_program_status({
            let fed = Arc::clone(&fed);
            move |s| {
                fed.lock().unwrap().push(Fed::Status(ProgramStatus {
                    state: s.state,
                    kind: s.kind,
                    progress: s.progress,
                    id: s.id.into_owned().into(),
                    app: s.app.into_owned().into(),
                    title: s.title.into_owned().into(),
                    message: s.message.into_owned().into(),
                }))
            }
        })
        .on_semantic_prompt({
            let fed = Arc::clone(&fed);
            move |mark| {
                if let SemanticPrompt::PromptStart(_) = mark {
                    fed.lock().unwrap().push(Fed::PromptStart);
                }
            }
        });
    let mut vt = Terminal::new(120, 32, hooks).unwrap();
    vt.write(bytes);
    let mut out = Replay {
        status: AgentStatus::default(),
        displays: Vec::new(),
        probe_replies: 0,
        events: 0,
    };
    for fed in fed.lock().unwrap_or_else(PoisonError::into_inner).iter() {
        let changed = match fed {
            Fed::Status(s) => {
                let report = Report::from_vt(s);
                let reports_done = harness::reports_done(Some(report.app));
                status::apply(&mut out.status, Event::Report(report), reports_done, 1)
            }
            Fed::PromptStart => status::apply(&mut out.status, Event::PromptStart, true, 1),
        };
        if changed {
            out.events += 1;
            let shown = status::shown(&out.status);
            if out.displays.last() != Some(&shown) {
                out.displays.push(shown);
            }
        }
    }
    out.probe_replies = replies
        .lock()
        .unwrap()
        .iter()
        .filter(|r| r.starts_with(b"\x1b]7501;?"))
        .count();
    out
}

fn name(shown: Option<Shown>) -> &'static str {
    match shown {
        None => "none",
        Some(Shown::Working) => "working",
        Some(Shown::Blocked) => "blocked",
        Some(Shown::Done) => "done",
        Some(Shown::Idle) => "idle",
        Some(Shown::Unknown) => "unknown",
    }
}

fn reason(reason: Option<Reason>) -> String {
    reason.map_or_else(
        || "none".to_owned(),
        |r| serde_json::to_value(r).unwrap().as_str().unwrap().to_owned(),
    )
}

/// `key = value` lines of an `.expect` file.
fn expected(path: &Path) -> Vec<(String, String)> {
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .filter(|line| !line.starts_with('#') && !line.trim().is_empty())
        .map(|line| {
            let (key, value) = line.split_once('=').unwrap();
            (key.trim().to_owned(), value.trim().to_owned())
        })
        .collect()
}

fn cases() -> Vec<PathBuf> {
    let mut cases = Vec::new();
    for harness in std::fs::read_dir(fixtures()).unwrap() {
        for file in std::fs::read_dir(harness.unwrap().path()).unwrap() {
            let path = file.unwrap().path();
            if path.extension().is_some_and(|ext| ext == "vt") {
                cases.push(path);
            }
        }
    }
    cases.sort();
    cases
}

#[test]
fn recorded_harness_transitions() {
    let cases = cases();
    for harness in ["claude", "codex", "omp", "pi"] {
        for case in ["permission_turn", "interrupted", "error_turn"] {
            let path = fixtures().join(harness).join(format!("{case}.vt"));
            assert!(cases.contains(&path), "missing fixture {}", path.display());
        }
    }
    for path in cases {
        let run = replay(&std::fs::read(&path).unwrap());
        let label = path.display().to_string();
        for (key, want) in expected(&path.with_extension("expect")) {
            let got = match key.as_str() {
                "sequence" => run.displays.iter().map(|s| name(*s)).collect::<Vec<_>>().join(" "),
                "completion_gen" => run.status.completion_gen.to_string(),
                "last_reason" => reason(run.status.last_reason),
                "probe_replies" => run.probe_replies.to_string(),
                "after_seen" => {
                    let mut seen = run.status.clone();
                    status::apply(&mut seen, Event::Seen, true, 2);
                    name(status::shown(&seen)).to_owned()
                }
                "after_exit" => {
                    let mut exited = run.status.clone();
                    status::apply(&mut exited, Event::Exited, true, 2);
                    name(status::shown(&exited)).to_owned()
                }
                other => panic!("{label}: unknown key {other}"),
            };
            assert_eq!(got, want, "{label}: {key}");
        }
    }
}

/// AC-AGENT-15: spinner titles, screen text, OSC 133 B/C/D and OSC 9 without OSC 7501 make no record and no event.
#[test]
fn no_status_without_7501() {
    let run = replay(&std::fs::read(fixtures().join("claude/no_status.vt")).unwrap());
    assert_eq!(run.status, AgentStatus::default());
    assert_eq!(run.events, 0);
}

/// The probe is answered once per query, on its terminator; a harness that never probes gets no reply.
#[test]
fn probe_answered_only_when_asked() {
    let both = replay(b"\x1b]7501;?\x1b\\\x1b]7501;?\x07");
    assert_eq!(both.probe_replies, 2);
    assert_eq!(replay(b"\x1b]7501;state=working:app=omp\x1b\\").probe_replies, 0);
}
