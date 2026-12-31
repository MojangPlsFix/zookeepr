//! Unit tests of the stream-0 message types: colours, settings and display pushes, `app.view`/`app.activate`, and
//! the terminal shapes (`terminal.read` lines, `TerminalInfo` with its `worktree` and `harness`).

use serde_json::json;

use super::*;

#[test]
fn rgb_parses_only_hash_and_six_hex_digits() {
    assert_eq!(Rgb::parse("#d0D0d0"), Some(Rgb([0xd0, 0xd0, 0xd0])));
    assert_eq!(Rgb::parse("#010203"), Some(Rgb([1, 2, 3])));
    for bad in [
        "d0d0d0", "#d0d0d", "#d0d0d0d", "#1234567", "#+f+f+f", "#12345g", "#ééé", "",
    ] {
        assert_eq!(Rgb::parse(bad), None, "{bad}");
    }
    assert_eq!(Rgb([0xab, 0x0c, 0xff]).to_string(), "#ab0cff");
    assert_eq!(serde_json::to_value(Rgb([0xab, 0x0c, 0xff])).unwrap(), json!("#ab0cff"));
    assert!(serde_json::from_value::<Rgb>(json!("red")).is_err());
}

#[test]
fn settings_default_to_the_config_defaults() {
    let s: Settings = serde_json::from_value(json!({})).unwrap();
    assert_eq!(s, Settings::default());
    assert_eq!(
        serde_json::to_value(&s).unwrap(),
        json!({"shell":"auto","shell_integration":true,
               "scrollback":{"lines":10000,"max_bytes":8388608},
               "resume":{"enabled":true,"max_parallel_agents":2,"harness_hooks":true},
               "agents":{"codex_no_daemon":"auto","check_updates":true},
               "usage":{"claude":{"enabled":true,"poll":true,"statusline":true},
                        "codex":{"enabled":true},"copilot":{"enabled":true}},
               "closed":{"tabs":20,"days":7}})
    );
}

#[test]
fn settings_keep_what_is_pushed() {
    let s: Settings = serde_json::from_value(json!({
        "shell":"/bin/fish","shell_integration":false,"scrollback":{"lines":1000},
        "resume":{"max_parallel_agents":4},
        "agents":{"codex_no_daemon":true,"check_updates":false,"update_before_resume":"always"},
        "usage":{"claude":{"poll":false},"copilot":{"enabled":false}},"unknown":1}))
    .unwrap();
    assert_eq!((s.shell.as_str(), s.shell_integration), ("/bin/fish", false));
    assert_eq!(
        s.scrollback,
        Scrollback {
            lines: 1000,
            max_bytes: DEFAULT_SCROLLBACK_MAX_BYTES
        }
    );
    assert_eq!(
        s.resume,
        ResumeSettings {
            enabled: true,
            max_parallel_agents: 4,
            harness_hooks: true
        }
    );
    assert_eq!(
        (
            s.agents.codex_no_daemon,
            s.agents.check_updates,
            s.agents.update_before_resume
        ),
        (AutoBool::Fixed(true), false, Some(UpdateBeforeResume::Always))
    );
    assert_eq!(
        s.usage.claude,
        ClaudeUsage {
            enabled: true,
            poll: false,
            statusline: true
        }
    );
    assert_eq!((s.usage.codex.enabled, s.usage.copilot.enabled), (true, false));
}

#[test]
fn auto_bool_round_trips() {
    for (wire, value) in [
        (json!("auto"), AutoBool::Auto),
        (json!(true), AutoBool::Fixed(true)),
        (json!(false), AutoBool::Fixed(false)),
    ] {
        assert_eq!(serde_json::from_value::<AutoBool>(wire.clone()).unwrap(), value);
        assert_eq!(serde_json::to_value(value).unwrap(), wire);
    }
    assert_eq!(
        serde_json::from_value::<AutoBool>(json!("maybe")).unwrap(),
        AutoBool::Auto,
        "a newer word is left to the probe"
    );
    assert!(serde_json::from_value::<AutoBool>(json!(1)).is_err());
}

#[test]
fn display_caps_the_palette() {
    let mut d = json!({"fg":"#d0d0d0","bg":"#000000","cursor":"#d0d0d0","cell":[8,15],"grid":[130,48]});
    let parsed: Display = serde_json::from_value(d.clone()).unwrap();
    assert!(parsed.palette.is_empty());
    d["palette"] = json!(vec!["#000000"; PALETTE_LEN]);
    assert_eq!(
        serde_json::from_value::<Display>(d.clone()).unwrap().palette.len(),
        PALETTE_LEN
    );
    d["palette"] = json!(vec!["#000000"; PALETTE_LEN + 1]);
    let err = serde_json::from_value::<Display>(d.clone()).unwrap_err();
    assert!(err.to_string().contains("at most 256"), "{err}");
    d["palette"] = json!(["#00000"]);
    assert!(serde_json::from_value::<Display>(d).is_err());
}

#[test]
fn app_view_and_activate_shapes() {
    let view: AppView = serde_json::from_value(json!({"visible":true,"focused":false})).unwrap();
    assert_eq!(
        serde_json::to_value(&view).unwrap(),
        json!({"visible":true,"focused":false})
    );
    assert!(serde_json::from_value::<AppView>(json!({"visible":true})).is_err());
    assert_eq!(
        serde_json::to_value(ActivateResult { shown: false }).unwrap(),
        json!({"shown":false})
    );
}

#[test]
fn terminal_read_lines_default_to_60_and_cap_at_2000() {
    let read = |lines: Option<u32>| TerminalRead {
        id: TerminalId::from_u32(1),
        lines,
    };
    assert_eq!(read(None).line_count(), 60);
    assert_eq!(read(Some(5)).line_count(), 5);
    assert_eq!(read(Some(2000)).line_count(), 2000);
    assert_eq!(read(Some(2001)).line_count(), 2000);
    assert_eq!(read(Some(0)).line_count(), 0);
}

#[test]
fn terminal_shapes() {
    let attach: TerminalAttach = serde_json::from_value(json!({"id":"t_1","cols":130,"rows":48})).unwrap();
    assert!(!attach.owner);
    let new: TerminalNew = serde_json::from_value(json!({"argv":["sh"],"worktree":"w_1"})).unwrap();
    assert_eq!((new.argv, new.cwd, new.focus), (vec!["sh".to_owned()], None, false));
    let info = TerminalInfo {
        held: Vec::new(),
        id: TerminalId::from_u32(1),
        title: "sh".into(),
        env: "native".into(),
        cwd: "/tmp".into(),
        worktree: "/w/app".into(),
        kind: TerminalKind::Command,
        harness: None,
        running: false,
        exit_code: Some(3),
        persistence: Persistence::Durable,
        foreground: None,
        program: None,
        file: None,
        jobs: Vec::new(),
        resumable: false,
        status: None,
        state: None,
        last_active_ms: None,
        sessions: 0,
        command: None,
        pinned: false,
        quiet: false,
        style: Default::default(),
    };
    let value = json!({"id":"t_00000001","title":"sh","env":"native","cwd":"/tmp","worktree":"/w/app",
                       "kind":"command","running":false,"exit_code":3,"persistence":"durable"});
    assert_eq!(serde_json::to_value(&info).unwrap(), value);
    assert_eq!(serde_json::from_value::<TerminalInfo>(value).unwrap(), info);
    let busy = TerminalInfo {
        running: true,
        exit_code: None,
        foreground: Some("sleep".into()),
        jobs: vec!["npm run dev".into()],
        resumable: true,
        ..info
    };
    let value = serde_json::to_value(&busy).unwrap();
    assert_eq!(
        (&value["foreground"], &value["jobs"], &value["resumable"]),
        (&json!("sleep"), &json!(["npm run dev"]), &json!(true))
    );
    assert_eq!(serde_json::from_value::<TerminalInfo>(value).unwrap(), busy);
    let stopped = TerminalInfo {
        running: false,
        exit_code: None,
        state: Some(TermState::Stopped {
            reason: "resume_failed".into(),
        }),
        ..busy.clone()
    };
    let value = serde_json::to_value(&stopped).unwrap();
    assert_eq!(value["state"], json!({"type":"stopped","reason":"resume_failed"}));
    assert_eq!(serde_json::from_value::<TerminalInfo>(value).unwrap(), stopped);
    let active = TerminalInfo {
        last_active_ms: Some(1_797_172_320_000),
        ..busy.clone()
    };
    let value = serde_json::to_value(&active).unwrap();
    assert_eq!(value["last_active_ms"], 1_797_172_320_000_u64);
    assert_eq!(serde_json::from_value::<TerminalInfo>(value).unwrap(), active);
    let agent = TerminalInfo {
        harness: Some("claude".into()),
        sessions: 2,
        ..busy
    };
    let value = serde_json::to_value(&agent).unwrap();
    assert_eq!((&value["harness"], &value["sessions"]), (&json!("claude"), &json!(2)));
    assert_eq!(serde_json::from_value::<TerminalInfo>(value).unwrap(), agent);
}

#[test]
fn terminal_info_worktree_round_trips_and_defaults_when_absent() {
    // The envelope an app sees: a `terminal` upsert event carrying the record, then the same record from an
    // older daemon without the field.
    let info = TerminalInfo {
        held: Vec::new(),
        id: TerminalId::from_u32(2),
        title: "bash".into(),
        env: "native".into(),
        cwd: "/tmp".into(),
        worktree: "/home/u/app".into(),
        kind: TerminalKind::Shell,
        harness: None,
        running: true,
        exit_code: None,
        persistence: Persistence::Durable,
        foreground: None,
        program: None,
        file: None,
        jobs: Vec::new(),
        resumable: false,
        status: None,
        state: None,
        last_active_ms: None,
        sessions: 0,
        command: None,
        pinned: false,
        quiet: false,
        style: Default::default(),
    };
    let event = EventBody::Upsert {
        kind: RecordKind::Terminal,
        value: serde_json::to_value(&info).unwrap(),
    };
    let wire = serde_json::to_value(&event).unwrap();
    let EventBody::Upsert { value, .. } = serde_json::from_value::<EventBody>(wire).unwrap() else {
        panic!("not an upsert");
    };
    assert_eq!(value["worktree"], "/home/u/app");
    assert_eq!(serde_json::from_value::<TerminalInfo>(value.clone()).unwrap(), info);
    let mut old = value;
    old.as_object_mut().unwrap().remove("worktree");
    assert_eq!(serde_json::from_value::<TerminalInfo>(old).unwrap().worktree, "");
}

/// What is lost with a terminal: its program in front, but not the client of a tmux or screen, whose sessions go on.
#[test]
fn a_client_of_a_multiplexer_is_not_lost() {
    let front = |name: serde_json::Value| -> TerminalInfo {
        serde_json::from_value(
            json!({"id": "t_00000001", "title": "sh", "env": "native", "cwd": "/", "kind": "shell",
            "running": true, "persistence": "durable", "foreground": name}),
        )
        .unwrap()
    };
    assert_eq!(front(json!("nvim")).lost_in_front(), Some("nvim"));
    for nothing in [json!(null), json!(""), json!("tmux: client"), json!("screen")] {
        assert_eq!(front(nothing.clone()).lost_in_front(), None, "{nothing}");
    }
}

/// What a stop ends for good: an agent whose session nobody knows, a command, and a shell's program in front; with nothing
/// resumed also what else comes back. Neither an ended terminal nor a shell at its prompt loses anything.
#[test]
fn what_does_not_come_back_is_lost() {
    let lost = |fields: serde_json::Value, resumes: bool| {
        let mut info = json!({"id": "t_00000001", "title": "tab", "env": "native", "cwd": "/", "kind": "shell",
            "running": true, "persistence": "durable"});
        info.as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        let info: TerminalInfo = serde_json::from_value(info).unwrap();
        match info.lost(resumes) {
            Some(Lost::Agent(name)) => format!("agent {name}"),
            Some(Lost::Program(name)) => name.to_owned(),
            None => String::new(),
        }
    };
    let done = json!({"state": "done", "seq": 1, "at_ms": 1, "harness": "claude", "seen": false});
    for (fields, resumed, not) in [
        (json!({}), "", ""),
        (json!({"foreground": "vim"}), "vim", "vim"),
        (json!({"foreground": "vim", "resumable": true}), "", "vim"),
        (
            json!({"harness": "claude", "foreground": "node"}),
            "agent claude",
            "agent claude",
        ),
        (json!({"harness": "claude", "sessions": 1}), "", "agent claude"),
        // The result of an agent that ended in a shell stays until it is seen; a command's program may still report.
        (json!({"status": done}), "", ""),
        (
            json!({"kind": "command", "status": done}),
            "agent claude",
            "agent claude",
        ),
        // An older core does not say what the tab was opened for.
        (json!({"kind": "command"}), "tab", "tab"),
        (
            json!({"kind": "command", "title": "~/s/shop", "program": "fish"}),
            "fish",
            "fish",
        ),
        (
            json!({"kind": "command", "program": "fish", "foreground": "make"}),
            "make",
            "make",
        ),
        // The sessions of a tmux go on.
        (json!({"kind": "command", "program": ""}), "", ""),
        (json!({"kind": "command", "foreground": "make"}), "make", "make"),
        (json!({"kind": "command", "running": false}), "", ""),
    ] {
        assert_eq!(lost(fields.clone(), true), resumed, "{fields}");
        assert_eq!(lost(fields.clone(), false), not, "{fields}");
    }
}
