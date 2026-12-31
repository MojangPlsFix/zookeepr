//! A value from a newer build in any enum position of the management envelope or an additive message never makes the
//! message unreadable: an installed build's parsers cannot be fixed for it later.

use std::collections::BTreeSet;
use std::path::Path;

use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use zookeepr_proto::agent::{Agent, AgentList, AgentSpawned, AgentWait};
use zookeepr_proto::app_ask::{AppAsk, EnvRow, UpdateChecked};
use zookeepr_proto::clone::CloneState;
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::files::{Changes, ChangesList, FileContent, FileDiff, FileEntries};
use zookeepr_proto::frame::CloseReason;
use zookeepr_proto::handshake::{Hello, Refused, Welcome};
use zookeepr_proto::linger::LingerResult;
use zookeepr_proto::mgmt::CoreStatus;
use zookeepr_proto::model::{ProjectView, TerminalRec};
use zookeepr_proto::msg::{DaemonMsg, Event, Reply, Settings, StatusResult, TerminalInfo, decode_daemon_msg};
use zookeepr_proto::notes::{PlacedNote, SendNotes};
use zookeepr_proto::picture::PicturePart;
use zookeepr_proto::setup::{SetupAnswer, SetupStatus};
use zookeepr_proto::skill::{SkillParams, SkillStatus};
use zookeepr_proto::terminal::CommandState;
use zookeepr_proto::terminal::TerminalWaited;
use zookeepr_proto::update::{AgentUpdated, AgentVersions, SessionUpdate, SessionUpdateParams};
use zookeepr_proto::usage::{Reading, RefreshResult, UsageRefresh};
use zookeepr_proto::worktree::WorktreeRemoved;

/// Enums read from the wire that need no unknown case, and why.
const EXEMPT: [(&str, &str); 9] = [
    (
        "Checked",
        "`zookeepr app-update check` of the app's own installation prints it",
    ),
    (
        "CheckFailure",
        "`zookeepr app-update check` of the app's own installation prints it",
    ),
    ("Handshake", "which message this is: the protocol itself"),
    ("Reply", "which message this is: the protocol itself"),
    ("OpOutcome", "ok or err: the reply shape, the protocol itself"),
    (
        "FromAsk",
        "which message this is, between the app and the `zookeepr` of its own bridge",
    ),
    ("ToAsk", "as `FromAsk`"),
    ("EnvId", "an id: a client names the environment it connects to"),
    ("Raw", "the private reader of `AutoBool`"),
];

type Decode = fn(Value) -> Result<(), String>;

fn decode<T: DeserializeOwned>(value: Value) -> Result<(), String> {
    serde_json::from_value::<T>(value).map(drop).map_err(|e| e.to_string())
}

/// One message with each of its enum positions: the enum's name and the JSON pointer.
struct Message {
    decode: Decode,
    sample: Value,
    positions: Vec<(&'static str, &'static str)>,
}

fn message<T: DeserializeOwned>(sample: Value, positions: &[(&'static str, &'static str)]) -> Message {
    Message {
        decode: decode::<T>,
        sample,
        positions: positions.to_vec(),
    }
}

fn table() -> Vec<Message> {
    let env = json!({"id":"native","kind":"native","home":"/h","shell":"/bin/sh","uid":1});
    let core = json!({"running":true,"build":"b","proto":1,"pid":2,"env":env,"started_ms":3,"start_class":"clean",
        "safe_mode":false,"live_terminals":0,"persistence":"durable","app_attached":true});
    let status = json!({"word":"blocked","kind":"auth","completion":"done","last_reason":"done","state":"idle"});
    let terminal = json!({"id":"t_1","title":"sh","env":"native","cwd":"/","kind":"shell","running":true,
        "persistence":"durable","status":status,"state":{"type":"exited","code":1},
        "command":{"state":"ended","code":1}});
    let record = json!({"id":"t_1","worktree":"/w","kind":{"type":"shell"},"start_cwd":"/w","size":[80,24],
        "state":{"type":"lost"},"status":status,"created_by":{"type":"app"}});
    let terminal_positions = [
        ("TerminalKind", "/kind"),
        ("Persistence", "/persistence"),
        ("Word", "/status/word"),
        ("BlockKind", "/status/kind"),
        ("Completion", "/status/completion"),
        ("Reason", "/status/last_reason"),
        ("Shown", "/status/state"),
        ("TermState", "/state/type"),
        ("CommandState", "/command/state"),
    ];
    let event = |sample: Value, positions: &[(&'static str, &'static str)]| {
        let mut all = vec![("EventBody", "/ev")];
        all.extend_from_slice(positions);
        message::<Event>(sample, &all)
    };
    vec![
        message::<Hello>(json!({"proto":1,"client":"app","build":"b"}), &[("Role", "/client")]),
        message::<Welcome>(
            json!({"proto":1,"build":"b","pid":2,"started_ms":3,"env":env,"ghostty":"1","safe_mode":false,
                "live_terminals":0,"persistence":"durable"}),
            &[("EnvKind", "/env/kind"), ("Persistence", "/persistence")],
        ),
        message::<Refused>(
            json!({"code":"already","have":1,"build":"b","live_terminals":0}),
            &[("RefusedCode", "/code")],
        ),
        message::<CoreStatus>(
            core.clone(),
            &[
                ("EnvKind", "/env/kind"),
                ("StartClass", "/start_class"),
                ("Persistence", "/persistence"),
            ],
        ),
        message::<ErrorBody>(json!({"code":"busy","message":"m"}), &[("ErrorCode", "/code")]),
        message::<PicturePart>(
            json!({"format":"png","width":1,"height":1,"size":1,"data":""}),
            &[("PictureFormat", "/format")],
        ),
        message::<StatusResult>(
            json!({"core":core,"ops":[{"op":"op_1","method":"x","state":"done",
                "result":{"err":{"code":"timeout","message":"m"}}}]}),
            &[
                ("StartClass", "/core/start_class"),
                ("OpPoll", "/ops/0/state"),
                ("ErrorCode", "/ops/0/result/err/code"),
            ],
        ),
        event(
            json!({"ev":"upsert","seq":1,"kind":"terminal","value":{}}),
            &[("RecordKind", "/kind")],
        ),
        event(
            json!({"ev":"remove","seq":1,"kind":"project","id":"p_1"}),
            &[("RecordKind", "/kind")],
        ),
        event(
            json!({"ev":"taken_off","seq":1,"id":"p_1","what":"project","name":"shop"}),
            &[("Taken", "/what")],
        ),
        event(
            json!({"ev":"input_rejected","seq":1,"terminal":"t_1","stream":1,"bytes":1,"reason":"overflow"}),
            &[("RejectReason", "/reason")],
        ),
        event(
            json!({"ev":"attention","seq":1,"terminal":"t_1","reason":"done"}),
            &[("AttentionReason", "/reason")],
        ),
        event(
            json!({"ev":"core","seq":1,"safe_mode":false,"persistence":"durable"}),
            &[("Persistence", "/persistence")],
        ),
        event(
            json!({"ev":"op.done","seq":1,"op":"op_1","err":{"code":"timeout","message":"m"}}),
            &[("ErrorCode", "/err/code")],
        ),
        message::<TerminalInfo>(terminal.clone(), &terminal_positions),
        message::<TerminalRec>(
            record,
            &[
                ("TermKind", "/kind/type"),
                ("TermState", "/state/type"),
                ("Creator", "/created_by/type"),
                ("Word", "/status/word"),
            ],
        ),
        message::<AgentSpawned>(
            json!({"terminal":terminal,"harness":"claude","prompt":"argv","persistence":"durable","focus":"shown"}),
            &[
                ("FocusOutcome", "/focus"),
                ("PromptDelivery", "/prompt"),
                ("Persistence", "/persistence"),
                ("TerminalKind", "/terminal/kind"),
            ],
        ),
        message::<Agent>(
            json!({"terminal":"t_1","harness":"claude","state":"idle","kind":"auth","word":"idle",
                "last_reason":"done","since_ms":1,"seen":true,"running":true,"worktree":"w_1"}),
            &[
                ("Shown", "/state"),
                ("BlockKind", "/kind"),
                ("Word", "/word"),
                ("Reason", "/last_reason"),
            ],
        ),
        message::<AgentList>(json!({"state":"idle"}), &[("Shown", "/state")]),
        message::<AgentWait>(json!({"ids":["t_1"],"until":"turn-end"}), &[("Until", "/until")]),
        message::<TerminalWaited>(
            json!({"terminal":"t_1","reason":"exit","timed_out":false}),
            &[("WaitedFor", "/reason")],
        ),
        message::<ProjectView>(
            json!({"env":"native","id":"p_1","name":"z","root":"/z","kind":"git","order":0,"icon":{"nf":"U+F000"},
                "groups":[{"name":"g","icon":{"image":"/i.png"}}]}),
            &[("ProjectKind", "/kind"), ("Icon", "/icon"), ("Icon", "/groups/0/icon")],
        ),
        message::<ProjectView>(
            json!({"env":"native","id":"p_1","name":"z","root":"/z","kind":"folder","order":0,"waits_for":"git"}),
            &[("WaitsFor", "/waits_for")],
        ),
        message::<WorktreeRemoved>(
            json!({"removed":true,"terminals_closed":[],"branch":"b","branch_deleted":false,
                "branch_kept_reason":"not_merged"}),
            &[("BranchKept", "/branch_kept_reason")],
        ),
        message::<SkillStatus>(
            json!({"targets":[{"target":"claude","path":"/p","state":"installed"}]}),
            &[("SkillTarget", "/targets/0/target"), ("SkillState", "/targets/0/state")],
        ),
        message::<SkillParams>(json!({"target":"claude"}), &[("SkillTarget", "/target")]),
        message::<SetupStatus>(
            json!({"harnesses":[{"harness":"pi","name":"Pi","state":"installed","action":"remove","outcome":"done"}]}),
            &[
                ("SetupState", "/harnesses/0/state"),
                ("SetupAction", "/harnesses/0/action"),
                ("SetupOutcome", "/harnesses/0/outcome"),
            ],
        ),
        message::<SetupAnswer>(json!({"answer":"not_now"}), &[("Answer", "/answer")]),
        message::<LingerResult>(json!({"state":"kept"}), &[("LingerState", "/state")]),
        message::<Reading>(
            json!({"provider":"claude","env":"native","windows":[{"kind":"weekly","used_pct":1.0,"window_min":1}],
                "status":"error","failure":"network","source":"codex_http","observed_at_ms":1,"checked_at_ms":2}),
            &[
                ("Provider", "/provider"),
                ("Status", "/status"),
                ("Failure", "/failure"),
                ("Source", "/source"),
                ("WinKind", "/windows/0/kind"),
            ],
        ),
        message::<RefreshResult>(
            json!({"readings":[],"throttled":[{"provider":"codex","until_ms":1,"reason":"auth_hold"}],
                "disabled":["claude"]}),
            &[
                ("Provider", "/throttled/0/provider"),
                ("ThrottleReason", "/throttled/0/reason"),
                ("Provider", "/disabled/0"),
            ],
        ),
        message::<UsageRefresh>(json!({"provider":"claude"}), &[("Provider", "/provider")]),
        message::<CloseReason>(json!({"reason":"lost"}), &[("CloseReason", "/reason")]),
        message::<CommandState>(json!({"state":"paused"}), &[("CommandState", "/state")]),
        message::<AgentVersions>(
            json!({"harnesses":[{"harness":"x","name":"X","state":"newer"}],"check":true}),
            &[("VersionState", "/harnesses/0/state")],
        ),
        message::<AgentUpdated>(
            json!({"results":[{"harness":"x","name":"X","outcome":"failed","error":{"code":"busy","message":"m"}}]}),
            &[
                ("UpdateOutcome", "/results/0/outcome"),
                ("ErrorCode", "/results/0/error/code"),
            ],
        ),
        message::<SessionUpdate>(
            json!({"harness":"x","name":"X","phase":"failed","error":{"code":"timeout","message":"m"}}),
            &[("SessionPhase", "/phase"), ("ErrorCode", "/error/code")],
        ),
        message::<CloneState>(
            json!({"op":"op_1","name":"zoo","address":"https://h/zoo","path":"/zoo","step":"receiving",
                "error":{"code":"needs_user","message":"m"}}),
            &[("CloneStep", "/step"), ("ErrorCode", "/error/code")],
        ),
        message::<SessionUpdateParams>(
            json!({"op":"start","harnesses":[{"harness":"x","round":1}]}),
            &[("SessionUpdateOp", "/op")],
        ),
        message::<FileEntries>(
            json!({"entries":[{"name":"a","kind":"file"}]}),
            &[("EntryKind", "/entries/0/kind")],
        ),
        message::<FileContent>(json!({"kind":"binary","size":1}), &[("FileContent", "/kind")]),
        message::<ChangesList>(
            json!({"worktree":"w","against":{"branch":"main"}}),
            &[("Against", "/against")],
        ),
        message::<Changes>(
            json!({"files":[{"group":"staged","path":"a","kind":"added","endings":["lf","crlf"],"only":"mode"}]}),
            &[
                ("ChangeGroup", "/files/0/group"),
                ("ChangeKind", "/files/0/kind"),
                ("LineEnding", "/files/0/endings/0"),
                ("LineEnding", "/files/0/endings/1"),
                ("Only", "/files/0/only"),
            ],
        ),
        message::<FileDiff>(
            json!({"id":{"group":"staged","path":"a"},
                "hunks":[{"old_start":1,"new_start":1,"lines":[{"kind":"same","text":"x"}]}]}),
            &[("LineKind", "/hunks/0/lines/0/kind")],
        ),
        message::<PlacedNote>(
            json!({"id":"n1","path":"a","group":"unstaged","side":"new","first":1,"last":1,"code":[],"text":"t",
                "author":{"by":"user"},"created_ms":1,"state":"draft"}),
            &[("Side", "/side"), ("NoteState", "/state"), ("Author", "/author/by")],
        ),
        message::<SendNotes>(
            json!({"worktree":"w","terminal":"t_1","when":"idle"}),
            &[("SendWhen", "/when")],
        ),
        message::<AppAsk>(json!({"op":{"do":"env_list"}}), &[("AppOp", "/op/do")]),
        event(
            json!({"ev":"app.asked","seq":1,"ask":1,"op":{"do":"env_list"}}),
            &[("AppOp", "/op/do")],
        ),
        message::<UpdateChecked>(
            json!({"installed":"1.0.0","state":"newer"}),
            &[("UpdateState", "/state")],
        ),
        message::<EnvRow>(
            json!({"id":"native","name":"Linux","kind":"native","state":"connected","shown":true}),
            &[("EnvRowKind", "/kind"), ("EnvRowState", "/state")],
        ),
        message::<Settings>(
            json!({"agents":{"codex_no_daemon":"auto","update_before_resume":"ask"}}),
            &[
                ("AutoBool", "/agents/codex_no_daemon"),
                ("UpdateBeforeResume", "/agents/update_before_resume"),
            ],
        ),
    ]
}

#[test]
fn a_future_value_in_every_enum_position_still_decodes() {
    for Message {
        decode,
        sample,
        positions,
    } in table()
    {
        decode(sample.clone()).unwrap_or_else(|e| panic!("{sample}: {e}"));
        for (name, pointer) in positions {
            // The variants that carry data may arrive as a map too.
            let mut futures = vec![json!("zz_future")];
            if matches!(name, "Icon" | "WinKind" | "Against") {
                futures.push(json!({"zz_future": {"n": 1}}));
            }
            for future in futures {
                let mut changed = sample.clone();
                *changed
                    .pointer_mut(pointer)
                    .unwrap_or_else(|| panic!("{name}: {sample} has no {pointer}")) = future;
                decode(changed.clone()).unwrap_or_else(|e| panic!("{name} at {pointer} of {changed}: {e}"));
            }
        }
    }
}

/// The server's message survives a code this build does not know, over the stream-0 decoder a client uses.
#[test]
fn an_unknown_error_code_keeps_the_message() {
    let reply = br#"{"id":1,"err":{"code":"zz_future","message":"the disk is full","hint":"h"}}"#;
    let Ok(DaemonMsg::Response(response)) = decode_daemon_msg(reply) else {
        panic!("a response")
    };
    let Reply::Err(err) = response.reply else {
        panic!("an error")
    };
    assert_eq!(
        (err.code, err.message.as_str(), err.hint.as_deref()),
        (ErrorCode::Unknown, "the disk is full", Some("h"))
    );
    assert!(!ErrorCode::ALL.contains(&ErrorCode::Unknown));
}

/// Every enum this crate reads from bytes, by name, found in its sources.
fn readable_enums(dir: &Path, found: &mut BTreeSet<String>) {
    for entry in std::fs::read_dir(dir).expect("src") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            readable_enums(&path, found);
            continue;
        }
        if path.to_string_lossy().ends_with("tests.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("source");
        let mut attributes = String::new();
        let mut enums = Vec::new();
        for line in text.lines().map(str::trim) {
            let declared = line.strip_prefix("pub ").unwrap_or(line).strip_prefix("enum ");
            if let Some(rest) = declared {
                let name: String = rest.chars().take_while(|c| c.is_alphanumeric()).collect();
                if attributes.contains("Deserialize") {
                    found.insert(name.clone());
                }
                enums.push(name);
            }
            if line.starts_with("#[") {
                attributes.push_str(line);
            } else if !line.starts_with("//") {
                attributes.clear();
            }
        }
        for name in enums {
            let by_hand = format!("Deserialize<'de> for {name}");
            if text.lines().any(|line| line.contains(&by_hand)) {
                found.insert(name);
            }
        }
    }
}

#[test]
fn every_readable_enum_is_in_the_table() {
    let mut found = BTreeSet::new();
    readable_enums(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut found);
    let exempt: BTreeSet<String> = EXEMPT.iter().map(|(name, _)| (*name).to_owned()).collect();
    let covered: BTreeSet<String> = table()
        .iter()
        .flat_map(|m| m.positions.iter().map(|(name, _)| (*name).to_owned()))
        .collect();
    let expected: BTreeSet<String> = found.difference(&exempt).cloned().collect();
    assert_eq!(
        covered, expected,
        "a new enum needs an unknown case and a row in `table`"
    );
}
