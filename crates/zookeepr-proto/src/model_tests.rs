//! Tests of the model records' wire and disk shapes.

#[test]
fn a_typed_agent_writes_only_what_it_has() {
    let mut typed = super::TypedAgent {
        options: Vec::new(),
        harness: "claude".into(),
        session_id: "s".into(),
        path: None,
        seq: 0,
        resumed: false,
    };
    assert_eq!(
        serde_json::to_value(&typed).unwrap(),
        serde_json::json!({"harness": "claude", "session_id": "s"})
    );
    typed.seq = 7;
    typed.resumed = true;
    typed.options = vec!["--model".into(), "opus".into()];
    // The options are `tabs.json`'s, never the record's: the release before refuses a record it does not know.
    assert_eq!(
        serde_json::to_value(&typed).unwrap(),
        serde_json::json!({"harness": "claude", "session_id": "s", "seq": 7, "resumed": true})
    );
}
use serde_json::json;

use super::*;

#[test]
fn env_id_round_trips_as_a_string() {
    assert_eq!(serde_json::to_value(EnvId::Native).unwrap(), json!("native"));
    assert_eq!(
        serde_json::to_value(EnvId::Wsl("Ubuntu".into())).unwrap(),
        json!("wsl:Ubuntu")
    );
    assert_eq!(
        serde_json::from_value::<EnvId>(json!("wsl:Arch")).unwrap(),
        EnvId::Wsl("Arch".into())
    );
    assert_eq!(EnvId::Wsl("a:b".into()).to_string(), "wsl:a:b");
    let build = EnvId::Ssh(ServerKey::new("build-2").unwrap());
    assert_eq!(serde_json::to_value(&build).unwrap(), json!("ssh:build-2"));
    assert_eq!(serde_json::from_value::<EnvId>(json!("ssh:build-2")).unwrap(), build);
    let longest = "a".repeat(SERVER_KEY_MAX);
    assert_eq!(ServerKey::new(&longest).unwrap().as_str(), longest);
    let long = format!("ssh:{longest}a");
    for bad in [
        "ssh:",
        "ssh",
        "ssh:Build",
        "ssh:a.b",
        "ssh:../x",
        "ssh:a/b",
        "ssh:a b",
        "ssh:ä",
        &long,
    ] {
        assert!(bad.parse::<EnvId>().is_err(), "{bad:?}");
    }
    for bad in ["", "Native", "wsl:", "wsl", "windows", "native "] {
        assert!(bad.parse::<EnvId>().is_err(), "{bad:?}");
        assert!(serde_json::from_value::<EnvId>(json!(bad)).is_err(), "{bad:?}");
    }
    assert!(EnvIdError("x".into()).to_string().contains("\"x\""));
}

/// An unaliased main checkout reads as its branch, then its short detached commit, then its directory.
#[test]
fn worktree_display_name() {
    let base = json!({"id": "w_0000000a", "project": "p_0000000a", "env": "native", "name": "app",
                      "path": "/src/app", "main": true, "order": 0});
    let with = |extra: serde_json::Value| {
        let mut value = base.clone();
        value
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        serde_json::from_value::<Worktree>(value).unwrap()
    };
    assert_eq!(with(json!({"branch": "main"})).display_name(), "main");
    assert_eq!(with(json!({"detached": "1a2b3c4d5e6f"})).display_name(), "1a2b3c4");
    assert_eq!(with(json!({"detached": "1a2b"})).display_name(), "1a2b");
    assert_eq!(with(json!({})).display_name(), "app", "a folder project's main");
    let aliased = json!({"branch": "main", "alias": "Trunk", "name": "Trunk"});
    assert_eq!(with(aliased).display_name(), "Trunk");
    let linked = json!({"branch": "feat/x", "main": false, "name": "x", "order": 1});
    assert_eq!(with(linked).display_name(), "x");
}

#[test]
fn worktree_id_is_fnv1a32_of_env_and_path() {
    // fnv1a32("native/a") computed independently.
    assert_eq!(
        worktree_id(&EnvId::Native, &EnvPath("/a".into())).as_str(),
        "w_a7c1ecfa"
    );
    assert_eq!(
        worktree_id(&EnvId::Native, &EnvPath("/a".into())),
        worktree_id(&EnvId::Native, &EnvPath("/a".into()))
    );
    assert_ne!(
        worktree_id(&EnvId::Native, &EnvPath("/a".into())),
        worktree_id(&EnvId::Native, &EnvPath("/b".into()))
    );
    assert_ne!(
        worktree_id(&EnvId::Native, &EnvPath("/a".into())),
        worktree_id(&EnvId::Wsl("U".into()), &EnvPath("/a".into()))
    );
}

#[test]
fn project_matches_the_plan_shape_and_defaults_missing_keys() {
    let doc = json!({
        "id": "p_9f0c11aa", "name": "app", "root": "/home/u/app", "kind": "git", "order": 2,
        "groups": [{ "name": "Features" }],
        "worktrees": [{ "path": "/home/u/app", "tab_order": ["t_7a01c3e2"], "future_key": 1 }],
        "unknown": true
    });
    let p: Project = serde_json::from_value(doc).unwrap();
    assert_eq!(p.kind, ProjectKind::Git);
    assert_eq!(p.order, 2);
    assert_eq!(p.alias, None);
    assert_eq!(p.groups[0].name, "Features");
    assert_eq!(p.worktrees[0].tab_order[0].as_str(), "t_7a01c3e2");
    let out = serde_json::to_value(&p).unwrap();
    assert!(out.get("alias").is_none());
    assert!(out.get("icon").is_none());
    let minimal: Project =
        serde_json::from_value(json!({"id":"p_1","name":"n","root":"/r","kind":"folder","order":0})).unwrap();
    assert!(minimal.groups.is_empty() && minimal.worktrees.is_empty());
}

#[test]
fn project_ids_are_validated() {
    let bad = json!({"id":"w_1","name":"n","root":"/r","kind":"folder","order":0});
    assert!(serde_json::from_value::<Project>(bad).is_err());
}

#[test]
fn icon_choices_by_syntax() {
    let nf = |s: &str| Ok(Choice::Set(Icon::Nf(s.to_owned())));
    let image = |s: &str| Ok(Choice::Set(Icon::Image(EnvPath(s.to_owned()))));
    for clear in ["none", "None", "NONE"] {
        assert_eq!(parse_icon(clear), Ok(Choice::Clear));
    }
    assert_eq!(parse_icon("md-owl"), nf("md-owl"));
    assert_eq!(parse_icon("cod-squirrel"), nf("cod-squirrel"));
    assert_eq!(parse_icon("fa-2-x_y-z9"), nf("fa-2-x_y-z9"));
    assert_eq!(parse_icon("u+f03d2"), nf("U+F03D2"));
    assert_eq!(parse_icon("U+ec82"), nf("U+EC82"));
    assert_eq!(parse_icon("U+10FFFF"), nf("U+10FFFF"));
    assert_eq!(parse_icon("U+0041"), nf("U+0041"));
    assert_eq!(parse_icon("img/zebra.svg"), image("img/zebra.svg"));
    assert_eq!(parse_icon("/i/Z.PNG"), image("/i/Z.PNG"));
    assert_eq!(parse_icon(r"C:\i\a.png"), image(r"C:\i\a.png"));
    assert_eq!(parse_icon("a.Svg"), image("a.Svg"));
    for bad in [
        "U+110000",
        "U+D800",
        "U+DFFF",
        "U+ZZZZ",
        "U+12",
        "U+123",
        "U+1234567",
        "U++123",
        "U+-123",
        "md owl",
        "MD-OWL",
        "-owl",
        "owl-",
        "owl",
        "md--owl",
        "md_x-owl",
        "md-Owl",
        "md-ow.l",
        "zebra.gif",
        ".png",
        "/i/.svg",
        r"C:\i\.png",
        "",
        "nonee",
    ] {
        assert!(parse_icon(bad).is_err(), "{bad:?}");
    }
    assert!(parse_icon("U+D800").unwrap_err().contains("U+D800"));
    assert!(parse_icon("md owl").unwrap_err().contains("\"md owl\""));
}

#[test]
fn color_choices_are_swatches_or_hex() {
    for swatch in SWATCHES {
        assert_eq!(parse_color(swatch), Ok(Choice::Set(swatch.to_owned())));
    }
    assert_eq!(parse_color("none"), Ok(Choice::Clear));
    assert_eq!(parse_color("NoNe"), Ok(Choice::Clear));
    assert_eq!(parse_color("#A1B2C3"), Ok(Choice::Set("#a1b2c3".to_owned())));
    assert_eq!(parse_color("#00ff7f"), Ok(Choice::Set("#00ff7f".to_owned())));
    for bad in [
        "#abc", "red", "#12345g", "a1b2c3", "#a1b2c3d", "Sage", "", "#", "##a1b2c",
    ] {
        assert!(parse_color(bad).is_err(), "{bad:?}");
    }
    assert!(parse_color("red").unwrap_err().contains("clay, sand"));
}

#[test]
fn icon_wire_forms() {
    assert_eq!(
        serde_json::to_value(Icon::Nf("md-owl".into())).unwrap(),
        json!({"nf": "md-owl"})
    );
    assert_eq!(
        serde_json::to_value(Icon::Image(EnvPath("/i.png".into()))).unwrap(),
        json!({"image": "/i.png"})
    );
}

#[test]
fn project_view_flattens_the_record_next_to_env() {
    let p: Project =
        serde_json::from_value(json!({"id":"p_1","name":"n","root":"/r","kind":"folder","order":0})).unwrap();
    let view = ProjectView {
        env: EnvId::Native,
        project: p,
    };
    let v = serde_json::to_value(&view).unwrap();
    assert_eq!(
        (v["env"].as_str(), v["name"].as_str(), v["kind"].as_str()),
        (Some("native"), Some("n"), Some("folder"))
    );
    assert!(v.get("default_branch").is_none());
    assert_eq!(serde_json::from_value::<ProjectView>(v).unwrap(), view);
}

#[test]
fn git_project_carries_its_default_branch() {
    let p: Project = serde_json::from_value(
        json!({"id":"p_1","name":"app","root":"/r","kind":"git","default_branch":"main","order":0}),
    )
    .unwrap();
    assert_eq!(p.default_branch.as_deref(), Some("main"));
    assert_eq!(serde_json::to_value(&p).unwrap()["default_branch"], "main");
}

#[test]
fn worktree_matches_the_cli_shape() {
    let wt = Worktree {
        hidden: false,
        style: Default::default(),
        id: WorktreeId::from_u32(1),
        project: ProjectId::from_u32(2),
        env: EnvId::Native,
        name: "notes".into(),
        path: EnvPath("/n".into()),
        main: true,
        order: 0,
        branch: None,
        detached: None,
        locked: None,
        prunable: None,
        alias: None,
        group: None,
        status: None,
    };
    let v = serde_json::to_value(&wt).unwrap();
    assert_eq!(
        v,
        json!({"id":"w_00000001","project":"p_00000002","env":"native","name":"notes","path":"/n",
               "main":true,"order":0,"branch":null,"status":null})
    );
    assert_eq!(serde_json::from_value::<Worktree>(v).unwrap(), wt);
    let status = GitStatus {
        upstream: Some("origin/main".into()),
        ahead: 2,
        untracked: None,
        ..GitStatus::default()
    };
    let s = serde_json::to_value(&status).unwrap();
    assert!(s.get("untracked").is_none());
    assert_eq!(s["upstream"], "origin/main");
    assert_eq!(s["ahead"], 2);
    let detached = Worktree {
        detached: Some("abc".into()),
        locked: Some(String::new()),
        status: Some(status),
        ..wt
    };
    let v = serde_json::to_value(&detached).unwrap();
    assert_eq!((v["detached"].as_str(), v["locked"].as_str()), (Some("abc"), Some("")));
    assert_eq!(v["status"]["ahead"], 2);
}

#[test]
fn terminal_record_matches_the_plan_shape() {
    let doc = json!({
        "id": "t_7a01c3e2", "worktree": "/w",
        "kind": { "type": "agent", "harness": "claude", "session_id": "550e8400" },
        "argv": ["claude"], "start_cwd": "/w", "last_cwd": null, "title_user": null, "size": [130, 48],
        "state": { "type": "exited", "code": 0 }, "pid_start": [31337, 1765612340000u64], "retry": null,
        "status": { "word": "blocked", "kind": "permission", "msg": "approve", "seq": 41,
                    "completion_gen": 3, "seen_gen": 2, "last_reason": "blocked", "since_ms": 5 },
        "created_by": { "type": "cli", "caller": "t_0b2f6c1e" }
    });
    let rec: TerminalRec = serde_json::from_value(doc).unwrap();
    assert_eq!(rec.size, (130, 48));
    assert_eq!(rec.state, TermState::Exited { code: Some(0) });
    assert_eq!(rec.status.word, Some(Word::Blocked));
    assert_eq!(rec.status.kind, Some(BlockKind::Permission));
    assert_eq!(rec.status.last_reason, Some(Reason::Blocked));
    assert_eq!(
        rec.created_by,
        Creator::Cli {
            caller: Some(TermId::from_u32(0x0b2f6c1e))
        }
    );
    assert!(matches!(rec.kind, TermKind::Agent { .. }));
    let again: TerminalRec = serde_json::from_value(serde_json::to_value(&rec).unwrap()).unwrap();
    assert_eq!(again, rec);
}

#[test]
fn state_and_creator_tags() {
    assert_eq!(
        serde_json::to_value(TermState::Running).unwrap(),
        json!({"type":"running"})
    );
    assert_eq!(
        serde_json::to_value(TermState::Stopped { reason: "user".into() }).unwrap(),
        json!({"type":"stopped","reason":"user"})
    );
    assert_eq!(serde_json::to_value(Creator::App).unwrap(), json!({"type":"app"}));
    assert_eq!(
        serde_json::from_value::<TermState>(json!({"type":"exited"})).unwrap(),
        TermState::Exited { code: None }
    );
    assert_eq!(
        serde_json::to_value(TermKind::Command {
            argv: vec!["ls".into()]
        })
        .unwrap(),
        json!({"type":"command","argv":["ls"]})
    );
}

#[test]
fn env_path_displays_raw() {
    assert_eq!(EnvPath("/a b".into()).to_string(), "/a b");
    assert_eq!(EnvPath("/a".into()).as_str(), "/a");
}

/// AC-AGENT-55, AC-PANEL-47: which turn has a result to show: one that ended, until something came after it.
#[test]
fn a_result_stands_until_something_comes_after_it() {
    use Completion::{Done, Error, IdleAfterWorking};
    let result = |word, completion, last_reason| {
        AgentStatus {
            word,
            completion: Some(completion),
            last_reason: Some(last_reason),
            ..AgentStatus::default()
        }
        .result()
    };
    assert_eq!(result(Some(Word::Done), Done, Reason::Done), Some(Done));
    assert_eq!(result(Some(Word::Error), Error, Reason::Error), Some(Error));
    let idle = Some(Word::Idle);
    assert_eq!(result(idle, IdleAfterWorking, Reason::Done), Some(IdleAfterWorking));
    // Back in its tab.
    assert_eq!(result(idle, Done, Reason::Done), Some(Done));
    assert_eq!(result(idle, Error, Reason::Error), Some(Error));
    for later in [Reason::Interrupted, Reason::Blocked, Reason::Exited, Reason::Cleared] {
        assert_eq!(result(idle, Done, later), None, "{later:?}");
    }
    for word in [None, Some(Word::Working), Some(Word::Blocked)] {
        assert_eq!(result(word, Done, Reason::Done), None, "{word:?}");
    }
}

/// AC-TREE-04: the branch shows beside a worktree's name exactly where the name does not say it.
#[test]
fn a_branch_shows_only_where_the_name_does_not_say_it() {
    let worktree = |main: bool, name: &str, alias: Option<&str>, branch: Option<&str>, detached: Option<&str>| {
        let value = serde_json::json!({"id": "w_1", "project": "p_1", "env": "native", "name": alias.unwrap_or(name),
            "path": "/w", "main": main, "order": 0, "alias": alias, "branch": branch, "detached": detached});
        let worktree: Worktree = serde_json::from_value(value).expect("a worktree");
        worktree.branch_beside().map(str::to_owned)
    };
    for (name, branch, shown) in [
        ("s5", "next", true),
        ("s1", "agent/s1", true),
        ("login-fix", "login-fix", false),
        ("feature-login", "feature/login", false),
        ("CON_", "CON", false),
    ] {
        assert_eq!(
            worktree(false, name, None, Some(branch), None).is_some(),
            shown,
            "{name} {branch}"
        );
    }
    assert_eq!(
        worktree(true, "z", None, Some("main"), None),
        None,
        "the main checkout reads as its branch"
    );
    assert_eq!(
        worktree(true, "z", Some("Base"), Some("main"), None).as_deref(),
        Some("main")
    );
    let commit = "0123456789abcdef";
    assert_eq!(
        worktree(false, "s5", None, None, Some(commit)).as_deref(),
        Some("0123456")
    );
    assert_eq!(worktree(true, "z", None, None, Some(commit)), None);
    assert_eq!(worktree(false, "s5", None, None, None), None);
}
