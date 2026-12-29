use serde_json::{Value, json};
use zookeepr_proto::msg::{DaemonMsg, Event, EventBody, RecordKind};

use super::super::tests::{last_request, live, ok};
use super::super::{EnvConn, Item, Update};

fn terminal(id: &str) -> Value {
    json!({"id": id, "title": "x", "env": "native", "cwd": "/mnt/c/w", "kind": "shell", "running": true,
           "persistence": "durable"})
}

fn project(id: &str) -> Value {
    json!({"env": "native", "id": id, "name": "app", "root": "/mnt/c/app", "kind": "git", "order": 0})
}

fn worktree(id: &str) -> Value {
    json!({"id": id, "project": "p_0000000a", "env": "native", "name": "fix", "path": "/mnt/c/fix", "main": false,
           "order": 0})
}

fn upsert(kind: RecordKind, value: Value) -> Item {
    Item::Msg(DaemonMsg::Event(Event {
        seq: 1,
        body: EventBody::Upsert { kind, value },
    }))
}

/// Every environment `c` keeps a record of.
fn envs(c: &EnvConn) -> Vec<String> {
    let terminals = c.terminals.iter().map(|t| t.env.clone());
    let projects = c.projects().iter().map(|p| p.env.to_string());
    let worktrees = c.listed_worktrees();
    let worktrees = worktrees.iter().map(|w| w.env.to_string());
    let usage = c.usage.readings().iter().map(|r| r.env.to_string());
    terminals.chain(projects).chain(worktrees).chain(usage).collect()
}

/// A core on a server calls itself `native`: what it lists, tells and answers is the server's all the same, so nobody takes
/// its paths for this computer's. A record of an id that this build cannot read is no loss either.
#[test]
fn a_record_is_the_connections_whatever_env_it_names() {
    for named in ["native", "wsl:Ubuntu", "ssh:other", "vm:x"] {
        let (mut c, rx, link) = live();
        c.spec.id = "ssh:build".to_owned();
        let of = |mut record: Value| {
            record["env"] = named.into();
            record
        };
        c.set_terminals(json!([of(terminal("t_00000001")), of(terminal("t_00000002"))]), 0);
        for (kind, value) in [
            (RecordKind::Terminal, terminal("t_00000003")),
            (RecordKind::Project, project("p_0000000a")),
            (RecordKind::Worktree, worktree("w_00000001")),
        ] {
            assert_ne!(c.on_item(link, upsert(kind, of(value)), 2), [], "{named} {kind:?}");
        }
        assert!(c.new_terminal(Some("/w"), &[], None).is_some());
        let answer = ok(last_request(&rx).id, of(terminal("t_00000004")));
        assert!(matches!(
            c.on_item(link, answer, 3)[..],
            [_, Update::TerminalCreated { .. }]
        ));
        assert!(c.create_worktree("p_0000000a", "b", None, false));
        let done = json!({"worktree": of(worktree("w_00000002")), "created": true, "branch_created": true, "base": null,
                          "fetched": false, "persistence": "durable", "focused": false});
        let answer = ok(last_request(&rx).id, done);
        match &c.on_item(link, answer, 4)[..] {
            [_, Update::WorktreeCreated { worktree, .. }] => assert_eq!(worktree.env.to_string(), "ssh:build"),
            other => panic!("{named}: {other:?}"),
        }
        let usage = json!({"provider": "claude", "env": named, "windows": [], "status": "ok", "source": "claude_oauth",
                           "observed_at_ms": 5, "checked_at_ms": 6});
        let changed = json!({"seq": 9, "ev": "usage.changed", "env": named, "readings": [usage]});
        let changed = Item::Msg(DaemonMsg::Event(serde_json::from_value(changed).unwrap()));
        assert_eq!(c.on_item(link, changed, 4), [Update::Usage]);
        assert_eq!(envs(&c), vec!["ssh:build"; 8], "{named}");
        // A git project under `/mnt/c` of a server is on no Windows drive.
        assert!(c.add_project("/mnt/c/app"));
        let updates = c.on_item(link, ok(last_request(&rx).id, of(project("p_0000000b"))), 5);
        assert!(
            !updates.iter().any(|u| matches!(u, Update::ProjectNotice(_))),
            "{named}: {updates:?}"
        );
    }
}

/// AC-SSH-33: an icon that is a file is loaded without a click, from this computer's disk or a share that asks for the
/// user's sign-in. A server's is none; a glyph stays, and so does the image of the other environments.
#[test]
fn a_servers_image_icon_is_never_loaded_here() {
    let image = json!({"image": r"\\evil\share\x.png"});
    let glyph = json!({"nf": "nf-fa-star"});
    let with = |icon: &Value, group: &Value| {
        let mut record = project("p_0000000a");
        record["icon"] = icon.clone();
        record["groups"] = json!([{"name": "g", "icon": group}, {"name": "h"}]);
        record
    };
    for (env, kept) in [
        ("ssh:build", false),
        ("vm:x", false),
        ("native", true),
        ("wsl:Ubuntu", true),
    ] {
        let (mut c, rx, link) = live();
        c.spec.id = env.to_owned();
        if env == "vm:x" {
            // No connection has such an id; its record would not even be read.
            assert_eq!(super::owned(with(&image, &image), env)["icon"], Value::Null);
            continue;
        }
        let shown = |c: &EnvConn| {
            let project = &c.projects().last().expect("a project").project;
            (project.icon.is_some(), project.groups[0].icon.is_some())
        };
        c.on_item(link, upsert(RecordKind::Project, with(&image, &image)), 2);
        assert_eq!(shown(&c), (kept, kept), "{env}: told");
        c.on_item(link, upsert(RecordKind::Project, with(&glyph, &image)), 2);
        assert_eq!(shown(&c), (true, kept), "{env}: a glyph");
        assert!(c.add_project("/srv/app"));
        c.on_item(link, ok(last_request(&rx).id, with(&image, &glyph)), 3);
        assert_eq!(shown(&c), (kept, true), "{env}: answered");
        let listed = super::owned(json!([with(&image, &image)]), env);
        assert_eq!(listed[0]["icon"].is_null(), !kept, "{env}: listed");
    }
}

/// AC-FILES-40: a core that has just started tells of a worktree before git told it the branch, in a list or by a status that
/// came first: the branch the app knows stays until git says another.
#[test]
fn a_branch_that_is_known_stays_until_git_names_one() {
    let (mut c, _, link) = live();
    let told = |branch: Option<&str>, unstaged: Option<u32>| {
        let mut record = worktree("w_00000001");
        record["branch"] = json!(branch);
        if let Some(unstaged) = unstaged {
            record["status"] = json!({ "unstaged": unstaged });
        }
        record
    };
    let known: zookeepr_proto::model::Worktree = serde_json::from_value(told(Some("fix"), None)).expect("a worktree");
    c.seed(Vec::new(), vec![known], Vec::new());
    let is = |c: &EnvConn| {
        let worktree = &c.worktrees()[0];
        (
            worktree.branch.clone(),
            worktree.status.as_ref().map(|status| status.unstaged),
        )
    };
    assert!(
        c.read_worktrees(json!([told(None, None)])).expect("a list")[0]
            .branch
            .as_deref()
            == Some("fix")
    );
    c.on_item(link, upsert(RecordKind::Worktree, told(None, Some(2))), 2);
    assert_eq!(is(&c), (Some("fix".to_owned()), Some(2)));
    c.on_item(link, upsert(RecordKind::Worktree, told(Some("other"), Some(2))), 3);
    assert_eq!(is(&c), (Some("other".to_owned()), Some(2)));
    let mut detached = told(None, Some(2));
    detached["detached"] = json!("0123456");
    c.on_item(link, upsert(RecordKind::Worktree, detached), 4);
    assert_eq!(is(&c), (None, Some(2)), "at a commit it is on no branch");
}
