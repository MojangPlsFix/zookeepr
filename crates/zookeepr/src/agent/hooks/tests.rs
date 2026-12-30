use std::path::Path;

use serde_json::json;

use super::*;

/// A hook in a file with a handler of its own, and one that has to be trusted.
const CLAUDE: Mark = mark("claude", "Claude Code", Hook::SettingsJson);
const CODEX: Mark = mark("codex", "Codex", Hook::TrustedHooksJson);

const fn mark(key: &'static str, name: &'static str, hook: Hook) -> Mark {
    Mark {
        key,
        name,
        hook: Some((hook, |_| None)),
        skill: zookeepr_proto::skill::SkillTarget::Agents,
    }
}

fn no_vars(_: &str) -> Option<String> {
    None
}

#[test]
fn an_isolated_instance_only_touches_its_own_provider_roots() {
    let vars = |name: &str| Some(format!("/real/{name}"));
    let roots = login(Some(Path::new("/zk")), Path::new("/home/u"), &vars);
    assert_eq!(
        roots,
        Roots {
            claude: "/zk/providers/claude".into(),
            codex: "/zk/providers/codex".into(),
            codex_canonical: true,
            omp: Some("/zk/providers/omp/agent/extensions".into()),
            pi: "/zk/providers/pi/agent/extensions".into(),
            opencode: "/zk/providers/opencode".into(),
            copilot: "/zk/providers/copilot".into(),
        }
    );
}

#[test]
fn the_real_roots_follow_the_login_environment_else_the_defaults() {
    assert_eq!(
        roots(None, Path::new("/home/u"), &no_vars),
        Roots {
            claude: "/home/u/.claude".into(),
            codex: "/home/u/.codex".into(),
            codex_canonical: false,
            omp: Some("/home/u/.omp/agent/extensions".into()),
            pi: "/home/u/.pi/agent/extensions".into(),
            opencode: "/home/u/.config/opencode".into(),
            copilot: "/home/u/.copilot".into(),
        }
    );
    let vars = |name: &str| match name {
        "CLAUDE_CONFIG_DIR" => Some("~/work/.claude".to_owned()),
        "CODEX_HOME" => Some("/opt/codex".to_owned()),
        "PI_CONFIG_DIR" => Some(".omp-dev".to_owned()),
        "COPILOT_HOME" => Some("/opt/copilot".to_owned()),
        "PI_CODING_AGENT_DIR" => Some(String::new()),
        _ => None,
    };
    let custom = roots(None, Path::new("/home/u"), &vars);
    assert_eq!(custom.claude, Path::new("/home/u/work/.claude"));
    assert_eq!(custom.copilot, Path::new("/opt/copilot"));
    assert_eq!(
        (custom.codex.as_path(), custom.codex_canonical),
        (Path::new("/opt/codex"), true)
    );
    assert_eq!(
        custom.omp.as_deref(),
        Some(Path::new("/home/u/.omp-dev/agent/extensions"))
    );
    let opencode = |name: &str, value: &str| {
        roots(None, Path::new("/home/u"), &|var| {
            (var == name).then(|| value.to_owned()).or_else(|| vars(var))
        })
        .opencode
    };
    assert_eq!(opencode("XDG_CONFIG_HOME", "/x"), Path::new("/x/opencode"));
    assert_eq!(opencode("OPENCODE_CONFIG_DIR", "~/oc"), Path::new("/home/u/oc"));
    // One agent dir for both: omp gets none, as the dir cannot tell the two apart.
    let shared = |name: &str| (name == "PI_CODING_AGENT_DIR").then(|| "~".to_owned());
    let shared = roots(None, Path::new("/home/u"), &shared);
    assert_eq!((shared.omp, shared.pi), (None, "/home/u/extensions".into()));
}

#[test]
fn hook_commands_use_the_terminals_own_zookeepr_and_stay_quiet_outside() {
    assert_eq!(
        command(&CLAUDE, Os::Unix),
        r#"[ -z "$ZOOKEEPR_BIN_DIR" ] || "$ZOOKEEPR_BIN_DIR/zookeepr" agent report-session claude || true"#
    );
    assert_eq!(
        command(&CLAUDE, Os::Windows),
        "if ($env:ZOOKEEPR_BIN_DIR) { & (Join-Path $env:ZOOKEEPR_BIN_DIR 'zookeepr.exe') agent report-session \
         claude }"
    );
    let codex = command(&CODEX, Os::Windows);
    assert!(
        codex.starts_with("powershell -NoProfile -NonInteractive -EncodedCommand "),
        "{codex}"
    );
    for harness in [&CLAUDE, &CODEX] {
        for os in [Os::Unix, Os::Windows] {
            assert!(is_ours(&command(harness, os)), "{harness:?} {os:?}");
        }
    }
    for other in [
        "echo hi",
        "zookeepr status",
        "agent report-session claude",
        "powershell -EncodedCommand ZQBjAGgAbwA=",
        "powershell -EncodedCommand !!",
        // Encoded, naming the verb but not zookeepr.
        "powershell -EncodedCommand eAAgAGEAZwBlAG4AdAAgAHIAZQBwAG8AcgB0AC0AcwBlAHMAcwBpAG8AbgA=",
    ] {
        assert!(!is_ours(other), "{other}");
    }
}

#[test]
fn the_group_runs_for_every_session_start() {
    assert_eq!(
        group(&CLAUDE, Os::Unix),
        json!({"matcher": "^(startup|resume|clear|compact|fork)$", "hooks": [
            {"type": "command", "command": command(&CLAUDE, Os::Unix), "timeout": 10}
        ]})
    );
    assert_eq!(group(&CLAUDE, Os::Windows)["hooks"][0]["shell"], "powershell");
    assert!(group(&CODEX, Os::Windows)["hooks"][0].get("shell").is_none());
}

/// A settings file with comments, a user hook beside ours and an unrelated setting.
const USER: &str = r#"{
  // my statusline
  "statusLine": {"type": "command", "command": "~/bin/line"},
  "hooks": {
    "SessionStart": [
      {"matcher": "startup", "hooks": [{"type": "command", "command": "~/bin/greet"}]}
    ],
    "Stop": [{"hooks": [{"type": "command", "command": "say done"}]}]
  }
}
"#;

fn claude() -> Value {
    group(&CLAUDE, Os::Unix)
}

#[test]
fn install_adds_one_group_and_keeps_the_users_file() {
    let installed = install(Some(USER), &claude()).unwrap().unwrap();
    assert!(installed.starts_with("{\n  // my statusline\n"), "{installed}");
    assert!(installed.contains(r#"{"matcher": "startup", "hooks": [{"type": "command", "command": "~/bin/greet"}]}"#));
    assert!(installed.contains(r#""Stop": [{"hooks": [{"type": "command", "command": "say done"}]}]"#));
    let root = jsonc::parse(&installed).unwrap();
    assert_eq!(ours(&root), [(1, 0)]);
    // Idempotent: installing again changes nothing.
    assert_eq!(install(Some(&installed), &claude()), Ok(None));
    // Uninstall gives the user's file back.
    assert_eq!(uninstall(&installed).unwrap().as_deref(), Some(USER));
    assert_eq!(uninstall(USER), Ok(None));
}

#[test]
fn install_creates_what_is_missing() {
    let fresh = install(None, &claude()).unwrap().unwrap();
    let value: Value = serde_json::from_str(&fresh).unwrap();
    assert_eq!(value, json!({"hooks": {"SessionStart": [claude()]}}));
    assert!(fresh.ends_with("}\n"));
    assert_eq!(install(Some("  \n// nothing\n"), &claude()), Ok(Some(fresh)));
    for (text, value) in [
        (
            "{\"model\": \"opus\"}",
            json!({"model": "opus", "hooks": {"SessionStart": [claude()]}}),
        ),
        (
            "{\"hooks\": {\"Stop\": []}}",
            json!({"hooks": {"Stop": [], "SessionStart": [claude()]}}),
        ),
        (
            "{\"hooks\": {\"SessionStart\": []}}",
            json!({"hooks": {"SessionStart": [claude()]}}),
        ),
    ] {
        let out = install(Some(text), &claude()).unwrap().unwrap();
        assert_eq!(serde_json::from_str::<Value>(&out).unwrap(), value, "{out}");
        // Back to an equivalent of the start (empty containers ours made are gone).
        let back = uninstall(&out).unwrap().unwrap();
        assert!(!back.contains("report-session"), "{back}");
    }
    assert_eq!(uninstall("{\"model\": 1}"), Ok(None));
    // Another event before ours: only `SessionStart` goes.
    let text = json!({"hooks": {"Stop": [], "SessionStart": [claude()]}}).to_string();
    let back: Value = serde_json::from_str(&uninstall(&text).unwrap().unwrap()).unwrap();
    assert_eq!(back, json!({"hooks": {"Stop": []}}));
    assert_eq!(uninstall(" "), Ok(None));
}

#[test]
fn an_older_entry_of_ours_is_replaced_in_place_of_the_new_one() {
    let old = json!({"matcher": "startup", "hooks": [
        {"type": "command", "command": "/old/zookeepr agent report-session claude", "timeout": 5}
    ]});
    let text = serde_json::to_string_pretty(&json!({"hooks": {"SessionStart": [old, old]}})).unwrap();
    let out = install(Some(&text), &claude()).unwrap().unwrap();
    let value: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(value, json!({"hooks": {"SessionStart": [claude()]}}));
}

#[test]
fn a_handler_of_ours_inside_a_users_group_leaves_the_users_handler() {
    let text = json!({"hooks": {"SessionStart": [{"matcher": "", "hooks": [
        {"type": "command", "command": "~/bin/greet"},
        {"type": "command", "command": command(&CLAUDE, Os::Unix)}
    ]}]}})
    .to_string();
    let out = uninstall(&text).unwrap().unwrap();
    let value: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        value,
        json!({"hooks": {"SessionStart": [{"matcher": "", "hooks": [{"type": "command", "command": "~/bin/greet"}]}]}})
    );
}

#[test]
fn a_file_of_another_shape_is_left_alone() {
    for text in ["[]", "{\"hooks\": []}", "{\"hooks\": {\"SessionStart\": {}}}", "{oops"] {
        assert_eq!(install(Some(text), &claude()), Err(Malformed), "{text}");
    }
    assert_eq!(uninstall("{oops"), Err(Malformed));
}

#[test]
fn the_removal_report_names_what_was_removed_and_fails_on_a_file_it_could_not_change() {
    use sys::Done;
    const OMP: Mark = mark("omp", "omp", Hook::Extension);
    const PI: Mark = mark("pi", "Pi", Hook::Extension);
    let at = |harness, dir: &str, done| (harness, PathBuf::from(dir), done);
    let (text, code) = removal_report(
        &[
            at(CLAUDE, "/u/.claude", Done::Removed),
            at(CODEX, "/u/.codex", Done::Absent),
            at(OMP, "/u/omp", Done::Kept),
            at(PI, "/u/pi", Done::Removed),
        ],
        &[],
    );
    assert_eq!(
        text,
        "removed the Claude Code session hook from /u/.claude\nremoved the Pi session hook from /u/pi\n"
    );
    assert_eq!(code, 0);
    let (text, code) = removal_report(
        &[
            at(CODEX, "/u/.codex", Done::Failed("why".to_owned())),
            at(CLAUDE, "/u/.claude", Done::Installed),
        ],
        &[],
    );
    assert_eq!(
        text,
        "could not change the Codex config in /u/.codex; zookeepr's session hook may still be there\n"
    );
    assert_eq!(code, 1);
    // Another instance keeps it (dogfooding, AC-RESUME-31): left in place, which is no failure.
    assert_eq!(
        removal_report(&[at(CLAUDE, "/w", Done::Shared)], &[]),
        (
            "left the Claude Code session hook in /w: another zookeepr instance still keeps it\n".to_owned(),
            0
        )
    );
    // The skill files: removed, edited by the user, or not removable.
    let file = |path: &str, done| (PathBuf::from(path), done);
    let skills = [
        file("/a", Done::Removed),
        file("/b", Done::Kept),
        file("/c", Done::Absent),
    ];
    assert_eq!(
        removal_report(&[], &skills),
        (
            "removed the zookeepr skill /a\nleft the zookeepr skill /b: you edited it\n".to_owned(),
            0
        )
    );
    assert_eq!(
        removal_report(&[], &[file("/a", Done::Failed("full".to_owned()))]),
        ("could not remove the zookeepr skill /a: full\n".to_owned(), 1)
    );
    for done in [Done::Absent, Done::Kept, Done::Installed] {
        assert_eq!(
            removal_report(&[at(CLAUDE, "/u/.claude", done)], &[]),
            ("no session hooks to remove\n".to_owned(), 0)
        );
    }
}

#[test]
fn comments_in_empty_containers_survive_install_and_uninstall() {
    for text in [
        "{\n  // my settings, later\n}\n",
        "{\n  \"hooks\": {\n    // my hooks, later\n  }\n}\n",
        "{\n  \"hooks\": {\n    \"SessionStart\": [\n      // mine, later\n    ]\n  }\n}\n",
        "{\n  \"hooks\": {\n    \"SessionStart\": [\n      /* mine */ {\"hooks\": [\n        // mine, later\n      ]}\n    ]\n  }\n}\n",
    ] {
        let installed = install(Some(text), &claude()).unwrap().unwrap();
        for comment in [
            "// my settings, later",
            "// my hooks, later",
            "// mine, later",
            "/* mine */",
        ] {
            assert_eq!(installed.contains(comment), text.contains(comment), "{installed}");
        }
        assert_eq!(ours(&jsonc::parse(&installed).unwrap()).len(), 1, "{installed}");
        assert_eq!(uninstall(&installed).unwrap().as_deref(), Some(text));
    }
}

#[test]
fn an_outdated_group_of_ours_is_updated_where_it_is() {
    let old = json!({"matcher": "startup", "hooks": [
        {"type": "command", "command": "/old/zookeepr agent report-session claude", "timeout": 5}
    ]});
    let user = json!({"hooks": [{"type": "command", "command": "~/bin/greet"}]});
    let text = serde_json::to_string_pretty(&json!({"hooks": {"SessionStart": [old, user]}})).unwrap();
    let out = install(Some(&text), &claude()).unwrap().unwrap();
    let value: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(value, json!({"hooks": {"SessionStart": [claude(), user]}}));
    assert_eq!(ours(&jsonc::parse(&out).unwrap()), [(0, 0)]);
    assert_eq!(others(&out), [(1, 0)]);
    assert_eq!(install(Some(&out), &claude()), Ok(None));
    // One of ours beside a user's handler is not a group of ours: it moves to its own group at the end.
    let mixed = json!({"hooks": {"SessionStart": [{"hooks": [
        {"type": "command", "command": "/old/zookeepr agent report-session claude"},
        {"type": "command", "command": "~/bin/greet"}
    ]}]}})
    .to_string();
    let out = install(Some(&mixed), &claude()).unwrap().unwrap();
    assert_eq!(ours(&jsonc::parse(&out).unwrap()), [(1, 0)]);
    assert_eq!(others(&mixed), [(0, 1)]);
    assert_eq!(others(&out), [(0, 0)]);
    assert_eq!(others("{oops"), []);
}

/// AC-CONFIG-25: whatever moves the config folder of a harness is one of the variables that a terminal writes down for it
/// ([`Spec::folder_vars`](crate::agent::harness::Spec::folder_vars)), and one the login shell is asked for; the user's own go
/// before the login shell's, also in an isolated instance.
#[test]
fn a_variable_that_moves_a_folder_is_in_the_table() {
    use crate::agent::harness::{folder_var, supported};
    use zookeepr_proto::variables::{Named, Secret};
    let (home, cwd) = (Path::new("/home/u"), Path::new("/w"));
    let every = supported().flat_map(|harness| harness.spec().folder_vars.iter().copied());
    let asked = std::cell::RefCell::new(std::collections::BTreeSet::new());
    let _ = roots(None, home, &|name| {
        asked.borrow_mut().insert(name.to_owned());
        None
    });
    for name in asked.borrow().iter() {
        assert!(folder_var(name, false).is_some(), "{name}");
        assert!(CONFIG_VARS.contains(&name.as_str()), "{name}");
    }
    let mut moved = std::collections::BTreeSet::new();
    for name in every.chain(["HOME"]) {
        let own = Named::from([(name.to_owned(), Secret::new("/moved"))]);
        for isolated in [None, Some(Path::new("/instance"))] {
            let of = |own: &Named| sys::terminal_roots(isolated, home, None, (own, cwd));
            let (before, after) = (of(&Named::new()), of(&own));
            for harness in supported() {
                let (_, dir) = harness.spec().hook.expect("a hook");
                if dir(&before) == dir(&after) {
                    continue;
                }
                moved.insert(harness);
                let of_its_own = harness.spec().folder_vars.contains(&name) || name == "HOME";
                assert!(of_its_own, "{name} moves the folder of {}", harness.key());
            }
        }
    }
    assert_eq!(moved.len(), supported().count(), "each can be moved");
    // As the program reads them: a relative one is in the folder it runs in, `~` is no home there, an empty one is none.
    let claude = |value: &str| {
        let own = Named::from([("CLAUDE_CONFIG_DIR".to_owned(), Secret::new(value))]);
        sys::terminal_roots(Some(Path::new("/instance")), home, None, (&own, cwd)).claude
    };
    assert_eq!(claude("~/work"), Path::new("/w/~/work"));
    assert_eq!(claude(""), Path::new("/instance/providers/claude"));
}
