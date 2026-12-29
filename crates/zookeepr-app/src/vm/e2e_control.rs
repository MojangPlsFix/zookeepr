//! The E2E control protocol (testing/E2E.md §2.6, M2.X3): what `zookeepr-app --e2e-control stdio` reads and
//! writes, one JSON object per line. Decisions only; `src/e2e_control.rs` performs the requests on the headless
//! app. Built for unit tests and in `test-hooks` builds, never in a release binary (`just no-test-hooks`).
//!
//! Requests carry a `seq` the reply echoes:
//!
//! ```text
//! {"seq":1,"cmd":"keys","keys":"ctrl-shift-t"}           {"seq":1,"ok":true,"result":null}
//! {"seq":2,"cmd":"wait","predicate":{"path":"$.screen","contains":"hi"},"deadline_ms":20000}
//!                                                         {"seq":2,"ok":false,"error":"…","state":{…}}
//! ```
//!
//! Events have no `seq`: `{"event":"ready","pid":…}` once the loop runs, `{"event":"exit","reason":…}` last.

use serde::Deserialize;
use serde_json::{Value, json};
use zookeepr_proto::model::{EnvId, ServerKey};

use crate::vm::autostart::BACKGROUND_FLAG;
use crate::vm::conn_state::Phase;
use crate::vm::rail::{Distro, EnvState};

mod layout;
pub use layout::{Delivery, KEYBOARD_LAYOUT, Layout, keyboard_layout};

/// The command-line switch; its one value is [`STDIO`].
pub const FLAG: &str = "--e2e-control";
pub const STDIO: &str = "stdio";

/// `--e2e-control stdio`, optionally with `--background` (the login launch's command line, E2E-05) before or
/// after it: `None` without the switch, else whether the start is the background one, or the usage line.
pub fn control_args(args: &[String]) -> Option<Result<bool, String>> {
    let at = args.iter().position(|a| a == FLAG)?;
    let value = args.get(at + 1).map(String::as_str);
    let rest: Vec<&str> = args
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != at && *i != at + 1)
        .map(|(_, a)| a.as_str())
        .collect();
    Some(match (value, rest.as_slice()) {
        (Some(STDIO), []) => Ok(false),
        (Some(STDIO), [flag]) if *flag == BACKGROUND_FLAG => Ok(true),
        _ => Err(format!("usage: zookeepr-app {FLAG} {STDIO} [{BACKGROUND_FLAG}]")),
    })
}

/// One request.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    /// Space-separated keystrokes in GPUI syntax (`"ctrl-shift-p"`, `"ctrl-k down enter"`).
    Keys { keys: String },
    /// Text typed one character at a time.
    Type { text: String },
    /// A left click at the centre of the element recorded as `ui_id`.
    Click { ui_id: String },
    /// The pointer moved to the centre of `ui_id`.
    Hover { ui_id: String },
    /// A root action by id (`tab.new`, `palette.open`).
    Action { action: String },
    /// The app's observable state.
    Query,
    /// Pumps until `predicate` holds on a query, or fails with the last state after `deadline_ms` (real time).
    Wait { predicate: Predicate, deadline_ms: u64 },
    /// `window close|focus|size`.
    Window(WindowOp),
    /// A tray menu item.
    Tray { item: TrayItem },
    /// The app ends without Quit: the tray host is gone and the window closes, so every core runs on (AC-TRAY-04).
    Leave,
    /// The tray menu's row that reads `label`.
    TrayRow { label: String },
    /// A recorded notification.
    Toast(ToastOp),
    /// Moves the app's virtual clock.
    Advance { ms: u64 },
    /// Space-separated key presses as made on the keyboard of [`KEYBOARD_LAYOUT`]'s layout, each naming the key by
    /// the US key at its place (`ctrl-shift-7`, `ctrl-]`, `altgr-q`); the app receives what the platform would
    /// deliver for them ([`Layout::press`]). Refused without the hook.
    Press { keys: String },
    /// The pids of the bridges the app runs.
    Bridges,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum WindowOp {
    /// The caption close: to the tray with a tray host, else quit.
    Close,
    /// OS focus gained or lost.
    Focus { focused: bool },
    /// A resize of the content to `w`×`h` logical px.
    Size { w: f32, h: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrayItem {
    Open,
    Quit,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum ToastOp {
    Activate { toast: String },
}

#[derive(Deserialize)]
struct Envelope {
    seq: u64,
    #[serde(flatten)]
    request: Request,
}

/// Parses one request line into its `seq` and request. The error names the `seq` when the line has one, so the
/// reply still reaches the waiting caller.
pub fn parse(line: &str) -> Result<(u64, Request), (Option<u64>, String)> {
    let value: Value = serde_json::from_str(line).map_err(|e| (None, format!("not JSON: {e}")))?;
    let seq = value.get("seq").and_then(Value::as_u64);
    let envelope: Envelope = serde_json::from_value(value).map_err(|e| (seq, format!("bad request: {e}")))?;
    if let Request::Wait { predicate, .. } = &envelope.request {
        parse_path(&predicate.path).map_err(|e| (seq, e))?;
    }
    Ok((envelope.seq, envelope.request))
}

/// The reply to `seq`.
pub fn reply_ok(seq: u64, result: Value) -> String {
    json!({"seq": seq, "ok": true, "result": result}).to_string()
}

/// A failed request; `state` is the last query of a failed `wait`.
pub fn reply_err(seq: Option<u64>, error: &str, state: Option<Value>) -> String {
    let mut reply = json!({"seq": seq, "ok": false, "error": error});
    if let Some(state) = state {
        reply["state"] = state;
    }
    reply.to_string()
}

/// An event line.
pub fn event(name: &str, fields: Value) -> String {
    let mut line = json!({"event": name});
    if let (Some(line), Value::Object(fields)) = (line.as_object_mut(), fields) {
        line.extend(fields);
    }
    line.to_string()
}

/// A `wait` condition: the value at `path` (`$.tabs[0].id`, `$.screen`) passes `test`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Predicate {
    pub path: String,
    #[serde(flatten)]
    pub test: Test,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Test {
    /// Equal to the value.
    Eq(Value),
    /// Present and not equal to the value.
    Ne(Value),
    /// A string containing the string, or an array with an element equal to the value.
    Contains(Value),
    /// A string, array or object of this many characters, elements or keys.
    Len(usize),
    /// Present (`true`) or absent or `null` (`false`).
    Exists(bool),
}

impl Predicate {
    /// Whether `state` satisfies the predicate; an unparsable path never holds.
    pub fn holds(&self, state: &Value) -> bool {
        let Ok(path) = parse_path(&self.path) else {
            return false;
        };
        let found = lookup(state, &path).filter(|v| !v.is_null());
        match (&self.test, found) {
            (Test::Exists(want), found) => found.is_some() == *want,
            (_, None) => false,
            (Test::Eq(want), Some(v)) => v == want,
            (Test::Ne(want), Some(v)) => v != want,
            (Test::Contains(want), Some(Value::String(s))) => want.as_str().is_some_and(|w| s.contains(w)),
            (Test::Contains(want), Some(Value::Array(items))) => items.contains(want),
            (Test::Contains(_), Some(_)) => false,
            (Test::Len(n), Some(v)) => len(v) == Some(*n),
        }
    }
}

fn len(v: &Value) -> Option<usize> {
    match v {
        Value::String(s) => Some(s.chars().count()),
        Value::Array(a) => Some(a.len()),
        Value::Object(o) => Some(o.len()),
        _ => None,
    }
}

/// One step of a path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Seg {
    Key(String),
    Index(usize),
}

/// `$`, then `.key` (letters, digits, `_`) and `[n]` steps.
pub fn parse_path(path: &str) -> Result<Vec<Seg>, String> {
    let bad = |why: &str| format!("path {path:?}: {why}");
    let mut rest = path.strip_prefix('$').ok_or_else(|| bad("must start with `$`"))?;
    let mut segs = Vec::new();
    while let Some(c) = rest.chars().next() {
        match c {
            '.' => {
                let body = &rest[1..];
                let end = body
                    .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .unwrap_or(body.len());
                if end == 0 {
                    return Err(bad("empty key"));
                }
                segs.push(Seg::Key(body[..end].to_owned()));
                rest = &body[end..];
            }
            '[' => {
                let close = rest.find(']').ok_or_else(|| bad("unclosed `[`"))?;
                let index = rest[1..close].parse().map_err(|_| bad("index is not a number"))?;
                segs.push(Seg::Index(index));
                rest = &rest[close + 1..];
            }
            _ => return Err(bad("expected `.` or `[`")),
        }
    }
    Ok(segs)
}

/// The value at `path` in `root`.
pub fn lookup<'a>(root: &'a Value, path: &[Seg]) -> Option<&'a Value> {
    path.iter().try_fold(root, |v, seg| match seg {
        Seg::Key(k) => v.get(k.as_str()),
        Seg::Index(i) => v.get(*i),
    })
}

/// One typed character as a GPUI keystroke source (`"e->e"`, `"space"`, `"enter"`) and whether Shift is down.
pub fn type_keystroke(ch: char) -> (String, bool) {
    let source = match ch {
        ' ' => "space".to_owned(),
        '\n' | '\r' => "enter".to_owned(),
        '\t' => "tab".to_owned(),
        _ => format!("{}->{ch}", ch.to_lowercase()),
    };
    (source, ch.is_uppercase())
}

/// The window under the control channel (`ZOOKEEPR_TEST_UI_BACKEND`, TEST-PLAN §2.5): pixels are never asserted
/// by journeys, so unset means `no-gpu`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    /// A headless GPU renderer (lavapipe in CI); `auto` falls back to `no-gpu` without an adapter.
    GpuHeadless {
        required: bool,
    },
    NoGpu,
}

impl Backend {
    pub fn parse(value: Option<&str>) -> Result<Backend, String> {
        match value.unwrap_or("") {
            "" | "no-gpu" => Ok(Backend::NoGpu),
            "auto" => Ok(Backend::GpuHeadless { required: false }),
            "gpu-headless" => Ok(Backend::GpuHeadless { required: true }),
            other => Err(format!(
                "ZOOKEEPR_TEST_UI_BACKEND={other}: the E2E app supports auto|gpu-headless|no-gpu"
            )),
        }
    }
}

/// The centre of a logical rect `(x, y, w, h)`.
pub fn centre(rect: (f32, f32, f32, f32)) -> (f32, f32) {
    (rect.0 + rect.2 / 2.0, rect.1 + rect.3 / 2.0)
}

/// Mirror text as lines without trailing blanks, trailing empty lines dropped (what `$.screen` holds).
pub fn screen_lines(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = text.lines().map(|l| l.trim_end().to_owned()).collect();
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines
}

/// What a tab's mirror tells the query.
#[derive(Clone, Copy, Debug)]
pub struct MirrorFacts<'a> {
    /// Grid paints so far.
    pub paints: u64,
    /// It holds a render state: false once freed after 10 s hidden (AC-PERF-12), until its next paint.
    pub render: bool,
    /// The programs' pictures in its last paint.
    pub pictures: usize,
    /// The mirror's text.
    pub text: &'a str,
}

/// One `$.tabs[]` entry. `mirror` is present while the tab has a mirror (the visible tab and the LRU-attached
/// hidden ones): a hidden tab keeps parsing, so its `screen` moves, while its `paints` stays until it is shown
/// (AC-TERM-09) and its `render` turns false once it has been hidden for 10 s (AC-PERF-12).
pub fn tab_entry(id: &str, title: Option<&str>, active: bool, mirror: Option<MirrorFacts<'_>>) -> Value {
    json!({
        "id": id,
        "title": title,
        "active": active,
        "paints": mirror.map(|m| m.paints),
        "render": mirror.map(|m| m.render),
        "pictures": mirror.map(|m| m.pictures),
        "screen": mirror.map(|m| screen_lines(m.text)),
    })
}

/// The variable naming the extra pseudo environments of an E2E run (testing/E2E.md §2.10).
pub const TEST_ENVS: &str = "ZOOKEEPR_TEST_ENVS";

/// One pseudo environment of [`TEST_ENVS`], bridged by `argv` with exactly the variables `env` (a second instance's
/// `core connect`), never through `wsl.exe` or `ssh`. `id` names a distro (`wsl:Fake`), shown in the rail as running unless
/// `stopped`, or a server (`ssh:build`), which the app treats as one: `config.toml` lists it. With `real` it is the real distro of that name instead (Windows, the WSL journeys of E2E.md
/// §3.3): its state comes from WSL discovery and it connects through the production deploy and `wsl.exe` bridge;
/// it then has no `argv`, `env` or `stopped`. Every distro not listed stays hidden either way.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TestEnv {
    pub id: String,
    #[serde(default)]
    pub argv: Vec<String>,
    #[serde(default)]
    pub env: Vec<(String, String)>,
    /// Discovery lists the distro as stopped: the app shows its snapshot and connects it only after a confirmed
    /// start (D37, D42).
    #[serde(default)]
    pub stopped: bool,
    #[serde(default)]
    pub real: bool,
    /// The user has not added the distro: what the app knows of it from before decides, as at every start, and else `+` offers
    /// it. Without this it is added.
    #[serde(default)]
    pub offered: bool,
}

impl TestEnv {
    /// The distro the rail shows for it; none for a server.
    pub fn distro(&self) -> Option<&str> {
        // Not `crate::wsl`: view models never reach the WSL module (D37, `fast_env_audit`).
        self.id.strip_prefix("wsl:")
    }

    /// The key of the server it is.
    pub fn server(&self) -> Option<ServerKey> {
        match self.id.parse() {
            Ok(EnvId::Ssh(key)) => Some(key),
            Ok(EnvId::Native | EnvId::Wsl(_)) | Err(_) => None,
        }
    }

    /// The state discovery reports for the distro.
    pub fn discovered(&self) -> EnvState {
        if self.stopped {
            EnvState::Stopped
        } else {
            EnvState::Connected
        }
    }
}

/// [`TEST_ENVS`]'s value (a JSON array of [`TestEnv`]): none when unset or empty. Each id is `wsl:<name>` or
/// `ssh:<key>`, unique, with a program to run, or a `real` distro with none.
pub fn test_envs(value: Option<&str>) -> Result<Vec<TestEnv>, String> {
    let Some(value) = value.filter(|v| !v.trim().is_empty()) else {
        return Ok(Vec::new());
    };
    let envs: Vec<TestEnv> = serde_json::from_str(value).map_err(|e| format!("{TEST_ENVS}: {e}"))?;
    for (i, env) in envs.iter().enumerate() {
        match env.id.parse() {
            Ok(EnvId::Wsl(_)) => {}
            Ok(EnvId::Ssh(_)) if !env.real && !env.stopped && !env.offered => {}
            Ok(EnvId::Ssh(_)) => {
                return Err(format!(
                    "{TEST_ENVS}: {} is a server: not real, stopped or offered",
                    env.id
                ));
            }
            Ok(EnvId::Native) | Err(_) => {
                return Err(format!("{TEST_ENVS}: {:?} is not a wsl:<name> or ssh:<key> id", env.id));
            }
        }
        if env.real && (!env.argv.is_empty() || !env.env.is_empty() || env.stopped) {
            return Err(format!(
                "{TEST_ENVS}: {} is a real distro: no argv, env or stopped",
                env.id
            ));
        }
        if !env.real && env.argv.first().is_none_or(String::is_empty) {
            return Err(format!("{TEST_ENVS}: {} has no program", env.id));
        }
        if envs[..i].iter().any(|e| e.id == env.id) {
            return Err(format!("{TEST_ENVS}: {} is listed twice", env.id));
        }
    }
    Ok(envs)
}

/// The rail's distros for `envs` (`ZOOKEEPR_TEST_ENVS`): a pseudo distro in its declared state, a real one as WSL
/// discovery `found` it (its registered name and running state); a real one discovery did not find is an error.
pub fn listed_distros(envs: &[TestEnv], found: &[Distro]) -> Result<Vec<Distro>, String> {
    envs.iter()
        .filter_map(|t| Some((t, t.distro()?)))
        .map(|(t, name)| {
            if !t.real {
                return Ok(Distro {
                    name: name.to_owned(),
                    state: t.discovered(),
                    guid: None,
                });
            }
            found
                .iter()
                .find(|d| d.name.eq_ignore_ascii_case(name))
                .cloned()
                .ok_or_else(|| format!("{TEST_ENVS}: WSL discovery found no distro {name}"))
        })
        .collect()
}

/// `$.phase`.
pub fn phase_name(phase: Phase) -> &'static str {
    match phase {
        Phase::NotDeployed => "not_deployed",
        Phase::Starting => "starting",
        Phase::Connected => "connected",
        Phase::Disconnected { .. } => "disconnected",
        Phase::Refused { .. } => "refused",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(line: &str) -> Request {
        parse(line).expect("parses").1
    }

    #[test]
    fn test_envs_parse_and_refuse() {
        assert_eq!(test_envs(None), Ok(Vec::new()));
        assert_eq!(test_envs(Some(" ")), Ok(Vec::new()));
        let envs = test_envs(Some(
            r#"[{"id":"wsl:Fake","argv":["zk","core","connect"],"env":[["A","1"]]}]"#,
        ))
        .expect("parses");
        assert_eq!(
            envs,
            [TestEnv {
                id: "wsl:Fake".into(),
                argv: vec!["zk".into(), "core".into(), "connect".into()],
                env: vec![("A".into(), "1".into())],
                stopped: false,
                real: false,
                offered: false,
            }]
        );
        assert_eq!((envs[0].distro(), envs[0].server()), (Some("Fake"), None));
        assert_eq!(envs[0].discovered(), EnvState::Connected);
        let stopped = test_envs(Some(r#"[{"id":"wsl:B","argv":["zk"],"stopped":true}]"#)).expect("stopped");
        assert_eq!(stopped[0].discovered(), EnvState::Stopped);
        assert_eq!(
            test_envs(Some(r#"[{"id":"wsl:B","argv":["zk"]}]"#)).expect("no env")[0].env,
            []
        );
        let real = test_envs(Some(r#"[{"id":"wsl:zk-e2e-ubuntu","real":true}]"#)).expect("real");
        assert!(real[0].real && real[0].argv.is_empty());
        assert_eq!(real[0].distro(), Some("zk-e2e-ubuntu"));
        let server = test_envs(Some(r#"[{"id":"ssh:build","argv":["zk"]}]"#)).expect("a server");
        assert_eq!(
            (server[0].distro(), server[0].server()),
            (None, ServerKey::new("build"))
        );
        for bad in [
            r#"[{"id":"native","argv":["zk"]}]"#,
            r#"[{"id":"wsl:","argv":["zk"]}]"#,
            r#"[{"id":"wsl:A","argv":[]}]"#,
            r#"[{"id":"wsl:A","argv":[""]}]"#,
            r#"[{"id":"wsl:A","argv":["zk"]},{"id":"wsl:A","argv":["zk"]}]"#,
            r#"[{"id":"wsl:A","argv":["zk"],"x":1}]"#,
            r#"[{"id":"wsl:A"}]"#,
            r#"[{"id":"wsl:A","real":true,"argv":["zk"]}]"#,
            r#"[{"id":"wsl:A","real":true,"env":[["A","1"]]}]"#,
            r#"[{"id":"wsl:A","real":true,"stopped":true}]"#,
            r#"[{"id":"ssh:","argv":["zk"]}]"#,
            r#"[{"id":"ssh:Build","argv":["zk"]}]"#,
            r#"[{"id":"ssh:a"}]"#,
            r#"[{"id":"ssh:a","argv":["zk"],"stopped":true}]"#,
            r#"[{"id":"ssh:a","real":true}]"#,
            "{",
        ] {
            assert!(test_envs(Some(bad)).is_err(), "{bad}");
        }
        assert_eq!(
            test_envs(Some(r#"[{"id":"wsl:A","argv":["a"]},{"id":"wsl:B","argv":["b"]}]"#)).map(|e| e.len()),
            Ok(2)
        );
    }

    #[test]
    fn listed_distros_take_real_ones_from_discovery() {
        let envs = test_envs(Some(
            r#"[{"id":"wsl:Fake","argv":["zk"],"stopped":true},{"id":"wsl:zk-e2e-ubuntu","real":true},{"id":"ssh:build","argv":["zk"]}]"#,
        ))
        .expect("parses");
        let found = [
            Distro {
                name: "FedoraLinux-45".into(),
                state: EnvState::Connected,
                guid: Some("{f}".into()),
            },
            Distro {
                name: "ZK-E2E-Ubuntu".into(),
                state: EnvState::Stopped,
                guid: Some("{u}".into()),
            },
        ];
        assert_eq!(
            listed_distros(&envs, &found),
            Ok(vec![
                Distro {
                    name: "Fake".into(),
                    state: EnvState::Stopped,
                    guid: None
                },
                Distro {
                    name: "ZK-E2E-Ubuntu".into(),
                    state: EnvState::Stopped,
                    guid: Some("{u}".into())
                },
            ])
        );
        let err = listed_distros(&envs, &found[..1]).expect_err("an unregistered real distro");
        assert!(err.contains("found no distro zk-e2e-ubuntu"), "{err}");
    }

    #[test]
    fn parses_every_request() {
        assert_eq!(
            parse(r#"{"seq":7,"cmd":"keys","keys":"ctrl-shift-t"}"#),
            Ok((
                7,
                Request::Keys {
                    keys: "ctrl-shift-t".into()
                }
            ))
        );
        assert_eq!(
            req(r#"{"seq":1,"cmd":"type","text":"echo hi"}"#),
            Request::Type { text: "echo hi".into() }
        );
        assert_eq!(
            req(r#"{"seq":1,"cmd":"click","ui_id":"tab.close"}"#),
            Request::Click {
                ui_id: "tab.close".into()
            }
        );
        assert_eq!(
            req(r#"{"seq":1,"cmd":"hover","ui_id":"rail"}"#),
            Request::Hover { ui_id: "rail".into() }
        );
        assert_eq!(
            req(r#"{"seq":1,"cmd":"action","action":"tab.new"}"#),
            Request::Action {
                action: "tab.new".into()
            }
        );
        assert_eq!(req(r#"{"seq":1,"cmd":"query"}"#), Request::Query);
        assert_eq!(req(r#"{"seq":1,"cmd":"bridges"}"#), Request::Bridges);
        assert_eq!(
            req(r#"{"seq":1,"cmd":"advance","ms":1500}"#),
            Request::Advance { ms: 1500 }
        );
        assert_eq!(
            req(r#"{"seq":1,"cmd":"wait","predicate":{"path":"$.tabs","len":1},"deadline_ms":20000}"#),
            Request::Wait {
                predicate: Predicate {
                    path: "$.tabs".into(),
                    test: Test::Len(1)
                },
                deadline_ms: 20000
            }
        );
        assert_eq!(
            req(r#"{"seq":1,"cmd":"window","op":"close"}"#),
            Request::Window(WindowOp::Close)
        );
        assert_eq!(
            req(r#"{"seq":1,"cmd":"window","op":"focus","focused":false}"#),
            Request::Window(WindowOp::Focus { focused: false })
        );
        assert_eq!(
            req(r#"{"seq":1,"cmd":"window","op":"size","w":800,"h":600.5}"#),
            Request::Window(WindowOp::Size { w: 800.0, h: 600.5 })
        );
        for (item, want) in [("open", TrayItem::Open), ("quit", TrayItem::Quit)] {
            assert_eq!(
                req(&format!(r#"{{"seq":1,"cmd":"tray","item":"{item}"}}"#)),
                Request::Tray { item: want }
            );
        }
        assert_eq!(
            req(r#"{"seq":1,"cmd":"tray_row","label":"Settings"}"#),
            Request::TrayRow {
                label: "Settings".into()
            }
        );
        assert_eq!(
            req(r#"{"seq":1,"cmd":"toast","op":"activate","toast":"t1"}"#),
            Request::Toast(ToastOp::Activate { toast: "t1".into() })
        );
    }

    #[test]
    fn bad_requests_keep_their_seq() {
        assert_eq!(parse("nope").map_err(|e| e.0), Err(None));
        assert_eq!(parse(r#"{"seq":4,"cmd":"fly"}"#).map_err(|e| e.0), Err(Some(4)));
        assert_eq!(
            parse(r#"{"seq":5,"cmd":"keys","keys":"a","extra":1}"#).map_err(|e| e.0),
            Err(Some(5))
        );
        assert_eq!(parse(r#"{"cmd":"query"}"#).map_err(|e| e.0), Err(None));
        let bad_path = parse(r#"{"seq":6,"cmd":"wait","predicate":{"path":"tabs","eq":1},"deadline_ms":1}"#);
        assert!(
            matches!(&bad_path, Err((Some(6), e)) if e.contains("must start with `$`")),
            "{bad_path:?}"
        );
    }

    #[test]
    fn replies_and_events() {
        let ok: Value = serde_json::from_str(&reply_ok(3, json!([1]))).expect("json");
        assert_eq!(ok, json!({"seq": 3, "ok": true, "result": [1]}));
        let err: Value = serde_json::from_str(&reply_err(Some(4), "no", Some(json!({"a": 1})))).expect("json");
        assert_eq!(err, json!({"seq": 4, "ok": false, "error": "no", "state": {"a": 1}}));
        let bare: Value = serde_json::from_str(&reply_err(None, "x", None)).expect("json");
        assert_eq!(bare, json!({"seq": null, "ok": false, "error": "x"}));
        let ready: Value = serde_json::from_str(&event("ready", json!({"pid": 9}))).expect("json");
        assert_eq!(ready, json!({"event": "ready", "pid": 9}));
        let bare_event: Value = serde_json::from_str(&event("exit", Value::Null)).expect("json");
        assert_eq!(bare_event, json!({"event": "exit"}));
    }

    #[test]
    fn paths() {
        assert_eq!(parse_path("$"), Ok(vec![]));
        assert_eq!(
            parse_path("$.tabs[10].id_2"),
            Ok(vec![Seg::Key("tabs".into()), Seg::Index(10), Seg::Key("id_2".into())])
        );
        assert_eq!(parse_path("$[0][1]"), Ok(vec![Seg::Index(0), Seg::Index(1)]));
        for bad in ["", "tabs", "$.", "$..a", "$[x]", "$[1", "$a", "$.a-b"] {
            assert!(parse_path(bad).is_err(), "{bad:?} parsed");
        }
        let state = json!({"tabs": [{"id": "t1"}, {"id": "t2"}]});
        assert_eq!(
            lookup(&state, &parse_path("$.tabs[1].id").expect("path")),
            Some(&json!("t2"))
        );
        assert_eq!(lookup(&state, &parse_path("$.tabs[2]").expect("path")), None);
        assert_eq!(lookup(&state, &parse_path("$.nope.id").expect("path")), None);
        assert_eq!(lookup(&state, &[]), Some(&state));
    }

    fn holds(path: &str, test: Test, state: &Value) -> bool {
        Predicate {
            path: path.into(),
            test,
        }
        .holds(state)
    }

    #[test]
    fn predicates() {
        let s = json!({"title": "zookeepr", "screen": ["$ echo hi", "hi"], "n": 2, "none": null, "o": {"a": 1}});
        assert!(holds("$.title", Test::Eq(json!("zookeepr")), &s));
        assert!(!holds("$.title", Test::Eq(json!("x")), &s));
        assert!(holds("$.title", Test::Ne(json!("x")), &s));
        assert!(!holds("$.title", Test::Ne(json!("zookeepr")), &s));
        assert!(!holds("$.missing", Test::Ne(json!("x")), &s), "absent never differs");
        assert!(holds("$.title", Test::Contains(json!("keep")), &s));
        assert!(!holds("$.title", Test::Contains(json!("kept")), &s));
        assert!(!holds("$.title", Test::Contains(json!(1)), &s));
        assert!(holds("$.screen", Test::Contains(json!("hi")), &s), "an element equal");
        assert!(
            !holds("$.screen", Test::Contains(json!("echo")), &s),
            "not a substring of an element"
        );
        assert!(!holds("$.n", Test::Contains(json!(2)), &s));
        assert!(holds("$.screen", Test::Len(2), &s));
        assert!(!holds("$.screen", Test::Len(1), &s));
        assert!(holds("$.title", Test::Len(8), &s));
        assert!(holds("$.o", Test::Len(1), &s));
        assert!(!holds("$.n", Test::Len(2), &s));
        assert!(holds("$.n", Test::Exists(true), &s));
        assert!(!holds("$.n", Test::Exists(false), &s));
        assert!(holds("$.none", Test::Exists(false), &s), "null counts as absent");
        assert!(holds("$.missing", Test::Exists(false), &s));
        assert!(!holds("$.missing", Test::Exists(true), &s));
        assert!(!holds("$.missing", Test::Eq(Value::Null), &s));
        assert!(!holds("bad", Test::Exists(false), &s), "a bad path never holds");
    }

    #[test]
    fn typed_characters() {
        assert_eq!(type_keystroke('e'), ("e->e".into(), false));
        assert_eq!(type_keystroke('E'), ("e->E".into(), true));
        assert_eq!(type_keystroke(' '), ("space".into(), false));
        assert_eq!(type_keystroke('\n'), ("enter".into(), false));
        assert_eq!(type_keystroke('\r'), ("enter".into(), false));
        assert_eq!(type_keystroke('\t'), ("tab".into(), false));
        assert_eq!(type_keystroke('-'), ("-->-".into(), false));
    }

    #[test]
    fn backends() {
        assert_eq!(Backend::parse(None), Ok(Backend::NoGpu));
        assert_eq!(Backend::parse(Some("")), Ok(Backend::NoGpu));
        assert_eq!(Backend::parse(Some("no-gpu")), Ok(Backend::NoGpu));
        assert_eq!(
            Backend::parse(Some("auto")),
            Ok(Backend::GpuHeadless { required: false })
        );
        assert_eq!(
            Backend::parse(Some("gpu-headless")),
            Ok(Backend::GpuHeadless { required: true })
        );
        assert!(Backend::parse(Some("gpu-native-hidden")).is_err());
    }

    #[test]
    fn centres() {
        assert_eq!(centre((10.0, 20.0, 30.0, 40.0)), (25.0, 40.0));
    }

    #[test]
    fn screens() {
        assert_eq!(screen_lines("$ echo hi  \nhi\n\n   \n"), ["$ echo hi", "hi"]);
        assert_eq!(screen_lines("\n a \n\nb"), ["", " a", "", "b"]);
        assert!(screen_lines("  \n\n").is_empty());
    }

    #[test]
    fn command_lines() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(control_args(&args(&[])), None);
        assert_eq!(control_args(&args(&["--background"])), None);
        assert_eq!(control_args(&args(&["--e2e-control", "stdio"])), Some(Ok(false)));
        assert_eq!(
            control_args(&args(&["--e2e-control", "stdio", "--background"])),
            Some(Ok(true))
        );
        assert_eq!(
            control_args(&args(&["--background", "--e2e-control", "stdio"])),
            Some(Ok(true))
        );
        for bad in [
            &["--e2e-control"][..],
            &["--e2e-control", "tcp"],
            &["--e2e-control", "stdio", "--version"],
            &["--e2e-control", "stdio", "--background", "--background"],
            &["stdio", "--e2e-control"],
        ] {
            let got = control_args(&args(bad));
            assert!(matches!(&got, Some(Err(u)) if u.contains("usage")), "{bad:?}: {got:?}");
        }
    }

    #[test]
    fn tab_entries() {
        assert_eq!(
            tab_entry(
                "t1",
                Some("bash"),
                true,
                Some(MirrorFacts {
                    paints: 7,
                    render: true,
                    pictures: 2,
                    text: "$ ls  \nfile\n\n"
                })
            ),
            json!({"id": "t1", "title": "bash", "active": true, "paints": 7, "render": true, "pictures": 2, "screen": ["$ ls", "file"]})
        );
        assert_eq!(
            tab_entry(
                "t2",
                None,
                false,
                Some(MirrorFacts {
                    paints: 3,
                    render: false,
                    pictures: 0,
                    text: "x"
                })
            )["render"],
            json!(false)
        );
        assert_eq!(
            tab_entry("pending:0:1", None, false, None),
            json!({"id": "pending:0:1", "title": null, "active": false, "paints": null, "render": null, "pictures": null, "screen": null})
        );
    }

    #[test]
    fn parses_the_press_request() {
        assert_eq!(
            req(r#"{"seq":1,"cmd":"press","keys":"altgr-q"}"#),
            Request::Press { keys: "altgr-q".into() }
        );
    }

    #[test]
    fn phases() {
        assert_eq!(phase_name(Phase::NotDeployed), "not_deployed");
        assert_eq!(phase_name(Phase::Starting), "starting");
        assert_eq!(phase_name(Phase::Connected), "connected");
        assert_eq!(phase_name(Phase::Disconnected { since: 3 }), "disconnected");
        assert_eq!(phase_name(Phase::Refused { live_terminals: 1 }), "refused");
    }
}
