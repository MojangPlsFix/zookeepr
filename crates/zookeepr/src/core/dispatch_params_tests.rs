//! Params decoding of the metadata, `fs.complete`, worktree, project and terminal methods: what the model and
//! the registry are handed, and the bad requests.

use zookeepr_proto::terminal::{TerminalClose, TerminalSend, TerminalUpdate};
use zookeepr_proto::workspace::{
    GroupCreate, GroupRemove, GroupRename, ProjectRename, WorktreeHide, WorktreeMove, WorktreeRename, WorktreeUpdate,
};

use super::*;

#[test]
fn metadata_methods_decode_their_params_for_the_model() {
    let mut h = Harness::new();
    h.hello(PROTO, "cli");
    let op = |h: &mut Harness, m: &str, p: Value| match h.request(1, m, p) {
        Action::Project { id: 1, op } => op,
        other => panic!("{m}: {other:?}"),
    };
    let s = |v: &str| Some(v.to_owned());
    let p = json!({"id":"app","name":"","icon":"md-owl","color":"none"});
    let want = ProjectRename {
        id: "app".into(),
        name: s(""),
        icon: s("md-owl"),
        color: s("none"),
    };
    assert_eq!(op(&mut h, "project.rename", p), ProjectOp::Rename(want));
    let want = ProjectRename {
        id: "app".into(),
        ..Default::default()
    };
    assert_eq!(
        op(&mut h, "project.rename", json!({"id":"app"})),
        ProjectOp::Rename(want)
    );
    let c = zookeepr_proto::handshake::Caller {
        terminal: Some("t_9f2c1a00".parse().unwrap()),
        cwd: Some("/w".into()),
    };
    let want = WorktreeRename {
        id: "w_1".into(),
        name: Some("X".into()),
        ..WorktreeRename::default()
    };
    let got = op(&mut h, "worktree.rename", json!({"id":"w_1","name":"X"}));
    assert_eq!(got, ProjectOp::WorktreeRename(want, c.clone()));
    let want = WorktreeMove {
        id: "w_1".into(),
        group: "none".into(),
    };
    let got = op(&mut h, "worktree.move", json!({"id":"w_1","group":"none"}));
    assert_eq!(got, ProjectOp::WorktreeMove(want, c.clone()));
    let hide = |id: &str, hidden| WorktreeHide {
        id: id.into(),
        hidden,
        force: false,
    };
    let got = op(&mut h, "worktree.hide", json!({"id":"w_1"}));
    assert_eq!(
        got,
        ProjectOp::WorktreeHide(hide("w_1", true), c.clone()),
        "hidden defaults to true"
    );
    let got = op(&mut h, "worktree.hide", json!({"id":"w_1","hidden":false}));
    assert_eq!(got, ProjectOp::WorktreeHide(hide("w_1", false), c.clone()));
    assert_eq!(
        op(&mut h, "worktree.current", json!({"x":1})),
        ProjectOp::WorktreeCurrent(c.clone())
    );
    let p = json!({"project":"app","name":"Sub","parent":"Features","color":"sage"});
    let want = GroupCreate {
        project: "app".into(),
        name: "Sub".into(),
        icon: None,
        color: s("sage"),
    };
    assert_eq!(op(&mut h, "group.create", p), ProjectOp::GroupCreate(want, c.clone()));
    let p = json!({"project":"app","group":"F","icon":"none"});
    let want = GroupRename {
        project: "app".into(),
        group: "F".into(),
        icon: s("none"),
        ..Default::default()
    };
    assert_eq!(op(&mut h, "group.rename", p), ProjectOp::GroupRename(want, c.clone()));
    let want = GroupRemove {
        project: "app".into(),
        group: "F".into(),
    };
    let got = op(&mut h, "group.remove", json!({"project":"app","group":"F"}));
    assert_eq!(got, ProjectOp::GroupRemove(want, c.clone()));
    // An omitted group project is empty: the caller's.
    let want = GroupRemove {
        project: String::new(),
        group: "F".into(),
    };
    assert_eq!(
        op(&mut h, "group.remove", json!({"group":"F"})),
        ProjectOp::GroupRemove(want, c)
    );
    for m in [
        "project.rename",
        "worktree.rename",
        "worktree.move",
        "group.create",
        "group.rename",
        "group.remove",
    ] {
        assert_eq!(
            err(&h.request(2, m, json!({"id":1})), 2).code,
            ErrorCode::BadRequest,
            "{m}"
        );
    }
}

#[test]
fn fs_complete_carries_the_prefix_as_typed() {
    let mut h = Harness::new();
    h.hello(PROTO, "app");
    for prefix in ["/src/zo", "src", "~/", ""] {
        assert_eq!(
            h.request(3, "fs.complete", json!({ "prefix": prefix })),
            Action::Complete {
                id: 3,
                prefix: prefix.into(),
            }
        );
    }
    assert_eq!(
        err(&h.request(5, "fs.complete", json!({})), 5).code,
        ErrorCode::BadRequest
    );
}

#[test]
fn worktree_methods_decode_their_params_for_the_model() {
    let mut h = Harness::new();
    h.hello(PROTO, "app");
    assert_eq!(
        h.request(1, "worktree.list", json!({})),
        Action::Project {
            id: 1,
            op: ProjectOp::WorktreeList(WorktreeList::default()),
        }
    );
    assert_eq!(
        h.request(2, "worktree.list", json!({"project":"app","refresh":true})),
        Action::Project {
            id: 2,
            op: ProjectOp::WorktreeList(WorktreeList {
                project: Some("app".to_owned()),
                refresh: true,
            }),
        }
    );
    assert_eq!(
        h.request(3, "worktree.update", json!({"id":"w_0000000a","order":1})),
        Action::Project {
            id: 3,
            op: ProjectOp::WorktreeUpdate(
                WorktreeUpdate {
                    id: "w_0000000a".to_owned(),
                    order: 1,
                },
                Caller {
                    terminal: Some("t_9f2c1a00".parse().unwrap()),
                    cwd: Some("/w".into()),
                }
            ),
        }
    );
    for (id, m, p) in [
        (10, "worktree.list", json!({"project":1})),
        (11, "worktree.update", json!({"id":"w_1"})),
    ] {
        assert_eq!(err(&h.request(id, m, p), id).code, ErrorCode::BadRequest, "{m}");
    }
}

#[test]
fn project_methods_decode_their_params_for_the_model() {
    let mut h = Harness::new();
    h.hello(PROTO, "cli");
    assert_eq!(
        h.request(
            1,
            "project.add",
            json!({"path":"/srv/app","folder":true,"name":"App","focus":true})
        ),
        Action::Project {
            id: 1,
            op: ProjectOp::Add(ProjectAdd {
                path: "/srv/app".to_owned(),
                name: Some("App".to_owned()),
                folder: true,
                focus: true,
            }),
        }
    );
    assert_eq!(
        h.request(2, "project.add", json!({"path":"/srv/repo"})),
        Action::Project {
            id: 2,
            op: ProjectOp::Add(ProjectAdd {
                path: "/srv/repo".to_owned(),
                name: None,
                folder: false,
                focus: false,
            }),
        }
    );
    assert_eq!(
        h.request(3, "project.list", json!({})),
        Action::Project {
            id: 3,
            op: ProjectOp::List
        }
    );
    assert_eq!(
        h.request(4, "project.remove", json!({"id":"p_1"})),
        Action::Project {
            id: 4,
            op: ProjectOp::Remove(
                ProjectRemove {
                    id: "p_1".to_owned(),
                    force: false,
                },
                Caller {
                    terminal: Some("t_9f2c1a00".parse().expect("an id")),
                    cwd: Some("/w".to_owned()),
                }
            ),
        }
    );
    assert_eq!(
        h.request(5, "project.update", json!({"id":"app","order":2})),
        Action::Project {
            id: 5,
            op: ProjectOp::Update(ProjectUpdate {
                id: "app".to_owned(),
                order: 2,
            }),
        }
    );
    for (n, m) in ["project.add", "project.remove", "project.update"]
        .into_iter()
        .enumerate()
    {
        let id = 10 + n as u64;
        let e = err(&h.request(id, m, json!({"path":1,"id":2})), id);
        assert_eq!(e.code, ErrorCode::BadRequest, "{m}");
    }
    h.draining = true;
    assert_eq!(err(&h.request(20, "project.list", json!({})), 20).code, ErrorCode::Busy);
}

#[test]
fn terminal_methods_decode_their_params_for_the_registry() {
    let mut h = Harness::new();
    h.hello(PROTO, "app");
    let id = TerminalId::from_u32(0x9f2c_1a00);
    // The harness's `hello` carries this caller.
    let caller = Caller {
        terminal: Some(id.clone()),
        cwd: Some("/w".to_owned()),
    };
    assert_eq!(
        h.request(1, "terminal.new", json!({"argv":["sh","-c","exit 3"],"title":"t"})),
        Action::Terminal {
            id: 1,
            op: TermOp::New {
                params: TerminalNew {
                    cwd: None,
                    title: Some("t".to_owned()),
                    argv: vec!["sh".to_owned(), "-c".to_owned(), "exit 3".to_owned()],
                    focus: false,
                    icon: None,
                    color: None,
                    program: None,
                    cols: None,
                    rows: None,
                },
                by: Creator::App,
                worktree: None,
                caller: caller.clone(),
            },
        }
    );
    assert_eq!(
        h.request(2, "terminal.list", json!({"project":"p_1"})),
        Action::Terminal {
            id: 2,
            op: TermOp::List(
                TerminalScope {
                    project: Some("p_1".to_owned()),
                    worktree: None,
                },
                caller
            )
        }
    );
    assert_eq!(
        h.request(9, "terminal.send", json!({"id":"t_9f2c1a00","text":"hi","force":true})),
        Action::Terminal {
            id: 9,
            op: TermOp::Send(
                TerminalSend {
                    id: id.clone(),
                    text: "hi".to_owned(),
                    enter: true,
                    force: true,
                },
                // The connection's own terminal, named to the user while the message waits.
                "t_9f2c1a00".parse().ok()
            ),
        }
    );
    assert_eq!(
        h.request(
            8,
            "terminal.put_file",
            json!({"id":"t_9f2c1a00","name":"image.png","data":"aGk="})
        ),
        Action::Terminal {
            id: 8,
            op: TermOp::PutFile(zookeepr_proto::terminal::TerminalPutFile {
                id: id.clone(),
                name: "image.png".to_owned(),
                data: "aGk=".to_owned(),
            }),
        }
    );
    assert_eq!(
        h.request(
            7,
            "terminal.put_part",
            json!({"id":"t_9f2c1a00","total":2,"name":"a b.png","data":"aGk=","last":true})
        ),
        Action::Terminal {
            id: 7,
            op: TermOp::PutPart(zookeepr_proto::terminal::TerminalPutPart {
                id: id.clone(),
                total: Some(2),
                name: Some("a b.png".to_owned()),
                data: "aGk=".to_owned(),
                last: true,
            }),
        }
    );
    assert_eq!(
        h.request(
            6,
            "terminal.picture",
            json!({"id":"t_9f2c1a00","key":"000102030405060708090a0b0c0d0e0f","from":7})
        ),
        Action::Terminal {
            id: 6,
            op: TermOp::Picture(zookeepr_proto::picture::TerminalPicture {
                id: id.clone(),
                key: zookeepr_proto::picture::PictureKey(std::array::from_fn(|n| n as u8)),
                from: 7,
            }),
        }
    );
    assert_eq!(
        h.request(3, "terminal.read", json!({"id":"t_9f2c1a00","lines":5})),
        Action::Terminal {
            id: 3,
            op: TermOp::Read(TerminalRead {
                id: id.clone(),
                lines: Some(5),
            }),
        }
    );
    let target = TerminalTarget { id: id.clone() };
    assert_eq!(
        h.request(4, "terminal.kill", json!({"id":"t_9f2c1a00","signal":"HUP"})),
        Action::Terminal {
            id: 4,
            op: TermOp::Kill(target.clone()),
        }
    );
    assert_eq!(
        h.request(4, "terminal.resume", json!({"id":"t_9f2c1a00"})),
        Action::Terminal {
            id: 4,
            op: TermOp::Resume(target),
        }
    );
    assert_eq!(
        h.request(4, "core.resume_all", json!({"x":1})),
        Action::Terminal {
            id: 4,
            op: TermOp::ResumeAll,
        }
    );
    assert_eq!(
        h.request(4, "core.linger", json!({"x":1})),
        Action::Terminal {
            id: 4,
            op: TermOp::Linger,
        }
    );
    assert_eq!(
        h.request(5, "terminal.close", json!({"id":"t_9f2c1a00","force":true})),
        Action::Terminal {
            id: 5,
            op: TermOp::Close(TerminalClose {
                id: id.clone(),
                force: true,
            }),
        }
    );
    assert_eq!(
        h.request(
            6,
            "terminal.attach",
            json!({"id":"t_9f2c1a00","cols":130,"rows":48,"owner":true})
        ),
        Action::Terminal {
            id: 6,
            op: TermOp::Attach(TerminalAttach {
                id,
                cols: 130,
                rows: 48,
                owner: true,
            }),
        }
    );
    assert_eq!(
        h.request(7, "terminal.update", json!({"id":"t_9f2c1a00","order":2})),
        Action::Terminal {
            id: 7,
            op: TermOp::Update(
                TerminalUpdate {
                    id: TerminalId::from_u32(0x9f2c_1a00),
                    worktree: None,
                    order: Some(2),
                    title: None,
                    seen: None,
                    pinned: None,
                    icon: None,
                    color: None,
                },
                Caller {
                    terminal: Some(TerminalId::from_u32(0x9f2c_1a00)),
                    cwd: Some("/w".to_owned()),
                },
            ),
        }
    );
    assert_eq!(
        h.request(8, "terminal.update", json!({"id":"t_9f2c1a00","title":"logs"})),
        Action::Terminal {
            id: 8,
            op: TermOp::Update(
                TerminalUpdate {
                    id: TerminalId::from_u32(0x9f2c_1a00),
                    worktree: None,
                    order: None,
                    title: Some("logs".to_owned()),
                    seen: None,
                    pinned: None,
                    icon: None,
                    color: None,
                },
                Caller {
                    terminal: Some(TerminalId::from_u32(0x9f2c_1a00)),
                    cwd: Some("/w".to_owned()),
                },
            ),
        }
    );
    for (n, m) in [
        "terminal.new",
        "terminal.read",
        "terminal.kill",
        "terminal.close",
        "terminal.attach",
        "terminal.update",
    ]
    .into_iter()
    .enumerate()
    {
        let id = 10 + n as u64;
        let e = err(&h.request(id, m, json!({"id":"x_1","argv":"sh"})), id);
        assert_eq!(e.code, ErrorCode::BadRequest, "{m}");
    }
    h.draining = true;
    assert_eq!(err(&h.request(20, "terminal.new", json!({})), 20).code, ErrorCode::Busy);
}

#[test]
fn error_methods_decode() {
    let mut h = Harness::new();
    h.hello(PROTO, "app");
    let errors = |id, op| Action::Errors { id, op };
    assert_eq!(h.request(2, "errors.list", json!({})), errors(2, ErrorsOp::List));
    assert_eq!(h.request(3, "errors.clear", json!({})), errors(3, ErrorsOp::Clear));
    assert_eq!(
        h.request(4, "errors.app", json!({"errors": []})),
        errors(4, ErrorsOp::App(Default::default()))
    );
    let e = err(&h.request(5, "errors.app", json!({"errors": 1})), 5);
    assert_eq!(e.code, ErrorCode::BadRequest);
    // Another client reads and clears them, but does not speak for the app.
    let mut h = Harness::new();
    h.hello(PROTO, "cli");
    let e = err(&h.request(2, "errors.app", json!({"errors": []})), 2);
    assert_eq!(e.message, "errors.app is accepted only on an app connection");
    assert_eq!(h.request(3, "errors.list", json!({})), errors(3, ErrorsOp::List));
}

#[test]
fn setup_methods_decode_their_harness_and_answer() {
    use zookeepr_proto::setup::Answer;

    use crate::agent::harness::Harness as Agent;
    use crate::core::dispatch::SetupOp;

    let mut h = Harness::new();
    h.hello(PROTO, "cli");
    let setup = |id, op| Action::Setup { id, op };
    assert_eq!(h.request(2, "setup.status", json!({})), setup(2, SetupOp::Status));
    assert_eq!(
        h.request(3, "setup.install", json!({})),
        setup(3, SetupOp::Install(None))
    );
    assert_eq!(
        h.request(4, "setup.install", json!({"harnesses":["codex"]})),
        setup(4, SetupOp::Install(Some(vec![Agent::Codex])))
    );
    assert_eq!(
        h.request(5, "setup.remove", json!({"harness":"pi"})),
        setup(5, SetupOp::Remove(Agent::Pi.mark()))
    );
    assert_eq!(
        h.request(6, "setup.answer", json!({"answer":"choose"})),
        setup(6, SetupOp::Answer(Answer::Choose))
    );
    for (m, p) in [
        ("setup.install", json!({"harnesses":["codex","gemini"]})),
        ("setup.remove", json!({"harness":"gemini"})),
        ("setup.remove", json!({})),
        ("setup.answer", json!({"answer":"later"})),
        ("setup.answer", json!({})),
    ] {
        assert_eq!(
            err(&h.request(7, m, p.clone()), 7).code,
            ErrorCode::BadRequest,
            "{m} {p}"
        );
    }
}

#[test]
fn skill_methods_decode_their_target() {
    use zookeepr_proto::skill::SkillTarget::{Agents, Claude};

    use crate::skill::Op;

    let mut h = Harness::new();
    h.hello(PROTO, "cli");
    let skill = |id, op| Action::Skill { id, op };
    assert_eq!(h.request(2, "skill.status", json!({})), skill(2, Op::Status));
    assert_eq!(h.request(3, "skill.install", json!({})), skill(3, Op::Install(None)));
    assert_eq!(
        h.request(4, "skill.install", json!({"target":"claude"})),
        skill(4, Op::Install(Some(Claude)))
    );
    assert_eq!(h.request(5, "skill.remove", json!({})), skill(5, Op::Remove(None)));
    assert_eq!(
        h.request(6, "skill.remove", json!({"target":"agents"})),
        skill(6, Op::Remove(Some(Agents)))
    );
    for m in ["skill.install", "skill.remove"] {
        for target in [json!("codex"), json!(""), json!(1)] {
            let e = err(&h.request(7, m, json!({ "target": target })), 7);
            assert_eq!(e.code, ErrorCode::BadRequest, "{m} {target}");
        }
    }
}

#[test]
fn the_word_on_an_update_names_its_rounds() {
    use crate::agent::harness::Harness::{Claude, Pi};
    let mut h = Harness::new();
    h.hello(PROTO, "app");
    let mut say = |p: Value| h.request(1, "agent.session_update", p);
    let of = json!([{"harness": "pi", "round": 7}, {"harness": "claude"}]);
    let Action::SessionUpdate(1, op, rounds) = say(json!({"op": "cancel", "harnesses": of})) else {
        panic!("not decoded");
    };
    assert_eq!((op, rounds), (SessionUpdateOp::Cancel, vec![(Pi, 7), (Claude, 0)]));
    for bad in [
        json!({"op": "zz_future", "harnesses": of}),
        json!({"op": "start", "harnesses": [{"harness": "bash"}]}),
        json!({"harnesses": of}),
    ] {
        assert_eq!(err(&say(bad), 1).code, ErrorCode::BadRequest);
    }
}

#[test]
fn a_question_for_the_app_is_carried_and_only_an_app_answers() {
    use zookeepr_proto::app_ask::{AppAnswer, AppOp};

    let mut cli = Harness::new();
    cli.hello(PROTO, "cli");
    let ask = cli.request(
        1,
        "app.ask",
        json!({"op": {"do": "env_connect", "env": "ssh:box"}, "timeout_s": 5000}),
    );
    let op = AppOp::EnvConnect { env: "ssh:box".into() };
    let by = Some("t_9f2c1a00".parse().unwrap());
    let wait = std::time::Duration::from_secs(600);
    let Action::Ask(
        1,
        AskOp::Ask {
            by: from,
            op: asked,
            wait: for_how_long,
            caller,
        },
    ) = ask
    else {
        panic!("{ask:?}");
    };
    // A worktree the question names is resolved where the caller is.
    assert_eq!((&from, asked, for_how_long), (&by, op, wait));
    assert_eq!(caller.terminal, by);
    let newer = cli.request(2, "app.ask", json!({"op": {"do": "zz_future"}}));
    assert_eq!(err(&newer, 2).code, ErrorCode::BadRequest);

    let answer = json!({"ask": 7, "ok": []});
    let refused = err(&cli.request(3, "app.answer", answer.clone()), 3);
    assert!(refused.message.contains("app connection"), "{}", refused.message);
    let mut app = Harness::new();
    app.hello(PROTO, "app");
    let answered = AskOp::Answer(AppAnswer::new(7, Ok(json!([]))));
    assert_eq!(app.request(4, "app.answer", answer), Action::Ask(4, answered));
}
