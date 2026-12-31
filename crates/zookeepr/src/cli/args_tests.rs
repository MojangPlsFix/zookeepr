use std::path::Path;

use clap::CommandFactory;
use clap::error::ErrorKind;
use serde_json::json;

use super::*;

/// The caller's cwd and an absolute path outside it, in the host's own path syntax: the CLI sends the paths of
/// its own environment, so a Windows CLI sends Windows paths.
#[cfg(not(windows))]
const CWD: &str = "/home/u/src";
#[cfg(windows)]
const CWD: &str = r"C:\home\u\src";
#[cfg(not(windows))]
const SRV: &str = "/srv";
#[cfg(windows)]
const SRV: &str = r"C:\srv";

/// `rel` joined onto the cwd the way the CLI joins it.
fn under(rel: &str) -> String {
    Path::new(CWD).join(rel).to_string_lossy().into_owned()
}

/// `rel` under the absolute directory outside the cwd.
fn srv(rel: &str) -> String {
    Path::new(SRV).join(rel).to_string_lossy().into_owned()
}

fn parse(argv: &[&str]) -> Result<Noun, clap::Error> {
    Cli::try_parse_from(std::iter::once("zookeepr").chain(argv.iter().copied())).map(|cli| cli.noun)
}

fn planned(argv: &[&str]) -> Plan {
    plan(
        parse(argv).unwrap_or_else(|err| panic!("{argv:?}: {err}")),
        Path::new(CWD),
    )
}

fn wired(argv: &[&str]) -> (&'static str, Value) {
    match planned(argv) {
        Plan::Wire(Call { method, params }) => (method, params),
        other => panic!("{argv:?} planned {other:?}"),
    }
}

#[test]
fn bare_skill_is_the_daemon_free_guide() {
    // AC-CLI-34: the guide is never a request.
    assert_eq!(planned(&["skill"]), Plan::Guide);
}

#[test]
fn absolute_joins_only_relative_paths() {
    assert_eq!(absolute(Path::new(CWD), "app"), under("app"));
    let ab = Path::new("a").join("b").to_string_lossy().into_owned();
    assert_eq!(absolute(Path::new(CWD), "./a/./b"), under(&ab));
    assert_eq!(absolute(Path::new(CWD), "."), CWD);
    assert_eq!(absolute(Path::new(CWD), &srv("x")), srv("x"));
}

#[test]
fn project_verbs_map_to_their_requests() {
    assert_eq!(
        wired(&["project", "add", "app", "--folder"]),
        ("project.add", json!({"path":under("app"),"folder":true,"focus":false}))
    );
    assert_eq!(
        wired(&["project", "add", "--folder", &srv("app"), "--name", "App", "--focus"]),
        (
            "project.add",
            json!({"path":srv("app"),"name":"App","folder":true,"focus":true})
        )
    );
    assert_eq!(
        wired(&["project", "add", &srv("repo")]),
        ("project.add", json!({"path":srv("repo"),"folder":false,"focus":false}))
    );
    assert_eq!(
        wired(&["project", "clone", "github.com/o/zoo"]),
        (
            "project.clone",
            json!({"address":"github.com/o/zoo","path":CWD,"into":true,"focus":false})
        )
    );
    assert_eq!(
        wired(&["project", "clone", "git@h.example:zoo", "app", "--focus"]),
        (
            "project.clone",
            json!({"address":"git@h.example:zoo","path":under("app"),"focus":true})
        )
    );
    assert_eq!(
        wired(&["project", "clone-cancel", "op_1"]),
        ("project.clone_cancel", json!({"op":"op_1"}))
    );
    assert_eq!(wired(&["project", "list"]), ("project.list", json!({})));
    assert_eq!(
        wired(&["project", "remove", "p_1"]),
        ("project.remove", json!({"id":"p_1","force":false}))
    );
    assert_eq!(
        wired(&["project", "remove", "app", "--force"]),
        ("project.remove", json!({"id":"app","force":true}))
    );
    assert_eq!(
        wired(&["project", "rename", "p_1", "X"]),
        ("project.rename", json!({"id":"p_1","name":"X"}))
    );
    assert_eq!(
        wired(&["project", "rename", "p_1", "--icon", "none", "--color", "#ff0000"]),
        ("project.rename", json!({"id":"p_1","icon":"none","color":"#ff0000"}))
    );
}

#[test]
fn image_icons_resolve_against_the_cwd() {
    // AC-PROJ-14: an image path is relative to the caller's cwd; glyphs, codepoints and `none` go as written.
    let rel = Path::new("img").join("zebra.svg").to_string_lossy().into_owned();
    let abs = srv("zebra.png");
    for (given, sent) in [
        (rel.as_str(), under(&rel)),
        (abs.as_str(), abs.clone()),
        ("zebra.gif", "zebra.gif".to_owned()),
        ("md-owl", "md-owl".to_owned()),
        ("u+f03d2", "u+f03d2".to_owned()),
        ("none", "none".to_owned()),
    ] {
        assert_eq!(
            wired(&["project", "rename", "p_1", "--icon", given]),
            ("project.rename", json!({"id":"p_1","icon":sent})),
            "{given}"
        );
        assert_eq!(
            wired(&["group", "create", "g", "--icon", given]),
            ("group.create", json!({"name":"g","icon":sent})),
            "{given}"
        );
        assert_eq!(
            wired(&["group", "rename", "g", "--icon", given]),
            ("group.rename", json!({"group":"g","icon":sent})),
            "{given}"
        );
    }
}

#[test]
fn status_notify_skill_and_core_map() {
    assert_eq!(wired(&["status"]), ("status", json!({})));
    assert_eq!(
        wired(&["notify", "build done"]),
        ("notify", json!({"body":"build done"}))
    );
    assert_eq!(
        wired(&["notify", "build done", "--title", "CI"]),
        ("notify", json!({"title":"CI","body":"build done"}))
    );
    assert_eq!(wired(&["skill", "install"]), ("skill.install", json!({})));
    assert_eq!(
        wired(&["skill", "install", "--target", "claude"]),
        ("skill.install", json!({"target":"claude"}))
    );
    assert_eq!(
        wired(&["skill", "remove", "--target", "agents"]),
        ("skill.remove", json!({"target":"agents"}))
    );
    assert_eq!(wired(&["skill", "remove"]), ("skill.remove", json!({})));
    assert_eq!(planned(&["core", "status"]), Plan::Core(CoreCmd::Status));
    for (args, force, then) in [
        (&["core", "stop"][..], false, Then::Resume),
        (&["core", "stop", "--force"], true, Then::Resume),
        (&["core", "stop", "--no-resume"], false, Then::Nothing),
        (&["core", "stop", "--removed"], false, Then::Removed),
        (&["core", "stop", "--no-resume", "--removed"], false, Then::Removed),
    ] {
        assert_eq!(planned(args), Plan::Stop { force, then });
    }
    assert_eq!(
        planned(&["core", "restart"]),
        Plan::Core(CoreCmd::Restart { if_idle: false })
    );
    assert_eq!(
        planned(&["core", "restart", "--if-idle"]),
        Plan::Core(CoreCmd::Restart { if_idle: true })
    );
}

#[test]
fn worktree_and_group_verbs_map() {
    assert_eq!(
        wired(&["worktree", "list"]),
        ("worktree.list", json!({"refresh":false}))
    );
    assert_eq!(
        wired(&["worktree", "list", "--project", "app", "--refresh"]),
        ("worktree.list", json!({"project":"app","refresh":true}))
    );
    assert_eq!(wired(&["worktree", "current"]), ("worktree.current", json!({})));
    assert_eq!(
        wired(&["worktree", "create", "fix"]),
        ("worktree.create", json!({"name":"fix","focus":false}))
    );
    assert_eq!(
        wired(&[
            "worktree",
            "create",
            "fix",
            "--project",
            "app",
            "--branch",
            "b",
            "--from",
            "main",
            "--agent",
            "codex",
            "--prompt",
            "go",
            "--focus",
        ]),
        (
            "worktree.create",
            json!({"name":"fix","project":"app","branch":"b","from":"main","agent":"codex","prompt":"go","focus":true})
        )
    );
    assert_eq!(
        wired(&["worktree", "create", "fix", "--existing", "origin/x"]),
        (
            "worktree.create",
            json!({"name":"fix","existing":"origin/x","focus":false})
        )
    );
    assert_eq!(
        wired(&["worktree", "rename", "w_1", "n"]),
        ("worktree.rename", json!({"id":"w_1","name":"n"}))
    );
    // As a project's and a group's: by the same words, and one of the three has to be there.
    let style = ["--icon", "img/z.svg", "--color", "none"];
    for (noun, id, method) in [
        ("worktree", "w_1", "worktree.rename"),
        ("terminal", "t_1", "terminal.update"),
    ] {
        let given = [&[noun, "rename", id], &style[..]].concat();
        let icon = icon_path("img/z.svg".into(), Path::new(CWD));
        assert_eq!(
            wired(&given),
            (method, json!({"id": id, "icon": icon, "color": "none"}))
        );
        assert!(Cli::try_parse_from(["zookeepr", noun, "rename", id]).is_err());
    }
    assert_eq!(
        wired(&["worktree", "move", "w_1", "--group", "g"]),
        ("worktree.move", json!({"id":"w_1","group":"g"}))
    );
    assert_eq!(
        wired(&["worktree", "move", "w_1", "--order", "2"]),
        ("worktree.update", json!({"id":"w_1","order":2}))
    );
    assert_eq!(
        wired(&["project", "move", "app", "0"]),
        ("project.update", json!({"id":"app","order":0}))
    );
    assert_eq!(
        wired(&["worktree", "remove", "w_1"]),
        (
            "worktree.remove",
            json!({"id":"w_1","force":false,"stop_busy":false,"delete_branch":false})
        )
    );
    assert_eq!(
        wired(&["worktree", "remove", "w_1", "--force", "--delete-branch"]),
        (
            "worktree.remove",
            json!({"id":"w_1","force":true,"stop_busy":true,"delete_branch":true})
        )
    );
    assert_eq!(
        wired(&[
            "group",
            "create",
            "g",
            "--project",
            "app",
            "--icon",
            "rocket",
            "--color",
            "red"
        ]),
        (
            "group.create",
            json!({"name":"g","project":"app","icon":"rocket","color":"red"})
        )
    );
    assert_eq!(wired(&["group", "create", "g"]), ("group.create", json!({"name":"g"})));
    assert_eq!(
        wired(&["group", "rename", "g", "h", "--project", "app"]),
        ("group.rename", json!({"group":"g","name":"h","project":"app"}))
    );
    assert_eq!(
        wired(&["group", "rename", "g", "--icon", "x", "--color", "blue"]),
        ("group.rename", json!({"group":"g","icon":"x","color":"blue"}))
    );
    assert_eq!(wired(&["group", "remove", "g"]), ("group.remove", json!({"group":"g"})));
    assert_eq!(
        wired(&["group", "remove", "g", "--project", "app"]),
        ("group.remove", json!({"group":"g","project":"app"}))
    );
}

#[test]
fn terminal_verbs_map() {
    assert_eq!(wired(&["terminal", "new"]), ("terminal.new", json!({"focus":false})));
    assert_eq!(
        wired(&[
            "terminal",
            "new",
            "--cwd",
            "sub",
            "--title",
            "T",
            "--focus",
            "--",
            "sh",
            "-c",
            "printf hi"
        ]),
        (
            "terminal.new",
            json!({"cwd":under("sub"),"title":"T","argv":["sh","-c","printf hi"],"focus":true})
        )
    );
    assert_eq!(
        wired(&["terminal", "new", "--worktree", "w_1"]),
        ("terminal.new", json!({"worktree":"w_1","focus":false}))
    );
    assert_eq!(wired(&["terminal", "list"]), ("terminal.list", json!({})));
    assert_eq!(
        wired(&["terminal", "list", "--project", "app"]),
        ("terminal.list", json!({"project":"app"}))
    );
    assert_eq!(
        wired(&["terminal", "list", "--worktree", "w_1"]),
        ("terminal.list", json!({"worktree":"w_1"}))
    );
    assert_eq!(
        wired(&["terminal", "send", "t_1", "hello"]),
        (
            "terminal.send",
            json!({"id":"t_1","text":"hello","enter":true,"force":false})
        )
    );
    assert_eq!(
        wired(&["terminal", "send", "t_1", "hello", "--no-enter", "--force"]),
        (
            "terminal.send",
            json!({"id":"t_1","text":"hello","enter":false,"force":true})
        )
    );
    assert_eq!(
        wired(&["terminal", "read", "t_1"]),
        ("terminal.read", json!({"id":"t_1"}))
    );
    assert_eq!(
        wired(&["terminal", "read", "t_1", "--lines", "2000"]),
        ("terminal.read", json!({"id":"t_1","lines":2000}))
    );
    assert_eq!(
        wired(&["terminal", "rename", "t_1", ""]),
        ("terminal.update", json!({"id":"t_1","title":""}))
    );
    for (verb, pinned) in [("pin", true), ("unpin", false)] {
        assert_eq!(
            wired(&["terminal", verb, "t_1"]),
            ("terminal.update", json!({"id":"t_1","pinned":pinned}))
        );
    }
    assert_eq!(
        wired(&["terminal", "move", "t_1", "3"]),
        ("terminal.update", json!({"id":"t_1","order":3}))
    );
    assert_eq!(
        wired(&["terminal", "move", "t_1", "--worktree", "fix"]),
        ("terminal.update", json!({"id":"t_1","worktree":"fix"}))
    );
    assert_eq!(
        wired(&["terminal", "close", "t_1"]),
        ("terminal.close", json!({"id":"t_1","force":false}))
    );
    assert_eq!(
        wired(&["terminal", "close", "t_1", "--force"]),
        ("terminal.close", json!({"id":"t_1","force":true}))
    );
}

#[test]
fn agent_verbs_map() {
    assert_eq!(
        wired(&["agent", "spawn", "claude"]),
        ("agent.spawn", json!({"harness":"claude","focus":false}))
    );
    assert_eq!(
        wired(&[
            "agent",
            "spawn",
            "pi",
            "--cwd",
            "d",
            "--prompt-file",
            "p.txt",
            "--title",
            "T",
            "--focus",
            "--quiet",
            "--",
            "-x",
        ]),
        (
            "agent.spawn",
            json!({"harness":"pi","cwd":under("d"),"prompt_file":under("p.txt"),"title":"T","focus":true,
                "quiet":true,"extra":["-x"]})
        )
    );
    assert_eq!(
        wired(&["agent", "spawn", "omp", "--project", "app", "--prompt", "go"]),
        (
            "agent.spawn",
            json!({"harness":"omp","project":"app","prompt":"go","focus":false})
        )
    );
    assert_eq!(
        wired(&["agent", "spawn", "codex", "--worktree", "w_1"]),
        ("agent.spawn", json!({"harness":"codex","worktree":"w_1","focus":false}))
    );
    assert_eq!(wired(&["agent", "list"]), ("agent.list", json!({})));
    assert_eq!(
        wired(&["agent", "list", "--worktree", "w_1", "--state", "blocked"]),
        ("agent.list", json!({"worktree":"w_1","state":"blocked"}))
    );
    assert_eq!(
        wired(&["agent", "list", "--project", "app"]),
        ("agent.list", json!({"project":"app"}))
    );
    assert_eq!(
        wired(&["agent", "send", "t_1", "more"]),
        (
            "agent.send",
            json!({"id":"t_1","text":"more","enter":true,"force":false})
        )
    );
    assert_eq!(
        wired(&["agent", "output", "t_1", "--lines", "80"]),
        ("agent.output", json!({"id":"t_1","lines":80}))
    );
    assert_eq!(
        wired(&["agent", "output", "t_1"]),
        ("agent.output", json!({"id":"t_1"}))
    );
    assert_eq!(
        wired(&["agent", "wait", "t_1", "t_2", "--until", "turn-end"]),
        (
            "agent.wait",
            json!({"ids":["t_1","t_2"],"until":"turn-end","timeout_s":110})
        )
    );
    assert_eq!(
        wired(&["agent", "wait", "t_1", "--timeout", "3"]),
        ("agent.wait", json!({"ids":["t_1"],"until":"turn-end","timeout_s":3}))
    );
    assert_eq!(
        wired(&["agent", "resume", "t_1"]),
        ("terminal.resume", json!({"id":"t_1"}))
    );
    assert_eq!(wired(&["agent", "resume", "--all"]), ("core.resume_all", json!({})));
    // Only names or `--all` update; without them, and with `--check`, nothing changes.
    for (argv, want) in [
        (&["agent", "update"][..], json!({})),
        (&["agent", "update", "--check", "--all"], json!({})),
        (&["agent", "update", "pi", "--check"], json!({"harnesses": ["pi"]})),
    ] {
        assert_eq!(wired(argv), ("agent.versions", want), "{argv:?}");
    }
    assert_eq!(
        wired(&["agent", "update", "claude", "pi"]),
        ("agent.update", json!({"harnesses": ["claude", "pi"]}))
    );
    assert_eq!(
        wired(&["agent", "update", "--all"]),
        ("agent.update", json!({"all": true}))
    );
}

#[test]
fn usage_errors_are_rejected_by_the_grammar() {
    // AC-CLI-03, AC-CLI-10, AC-CLI-37 (parser half; the no-daemon-contact half is the integration test).
    let bad: &[&[&str]] = &[
        &[],
        &["project"],
        &["project", "frobnicate"],
        &["project", "add"],
        &["project", "remove"],
        &["project", "rename", "p_1"],
        &["project", "list", "--env", "native"],
        &["status", "--env", "wsl:Ubuntu"],
        &["usage", "report-claude"],
        &["core"],
        &["core", "frobnicate"],
        &["core", "restart", "--now"],
        &["agent", "spawn", "bash"],
        &["agent", "spawn", "claude", "--worktree", "w", "--cwd", "d"],
        &["agent", "spawn", "claude", "--project", "p", "--cwd", "d"],
        &["agent", "spawn", "claude", "--prompt", "a", "--prompt-file", "f"],
        &["terminal", "new", "--worktree", "w", "--cwd", "d"],
        &["terminal", "list", "--project", "p", "--worktree", "w"],
        &["terminal", "read", "t", "--lines", "2001"],
        &["terminal", "read", "t", "--lines", "0"],
        &["agent", "output", "t", "--lines", "2001"],
        &["agent", "wait", "--until", "turn-end"],
        &["agent", "wait", "t_1", "--until", "idle"],
        &["agent", "resume"],
        &["agent", "update", "bash"],
        &["agent", "update", "claude", "--all"],
        &["agent", "resume", "t_1", "--all"],
        &["worktree", "create", "x", "--branch", "a", "--existing", "b"],
        &["worktree", "create", "x", "--existing", "y", "--from", "z"],
        &["worktree", "create", "x", "--prompt", "p"],
        &["worktree", "move", "w_1"],
        &["worktree", "move", "w_1", "--group", "g", "--order", "1"],
        &["project", "move", "app"],
        &["terminal", "move", "t_1", "left"],
        &["terminal", "move", "t_1"],
        &["terminal", "rename", "t_1"],
        &["group", "rename", "g"],
        &["skill", "install", "--target", "codex"],
        &["skill", "install", "--target"],
    ];
    for argv in bad {
        let err = parse(argv).expect_err(&format!("{argv:?} parsed"));
        assert_eq!(err.exit_code(), 2, "{argv:?}: {err}");
    }
}

#[test]
fn help_and_version_are_not_usage_errors() {
    for argv in [&["--help"][..], &["project", "--help"], &["--version"]] {
        let err = parse(argv).unwrap_err();
        assert!(
            matches!(err.kind(), ErrorKind::DisplayHelp | ErrorKind::DisplayVersion),
            "{argv:?}"
        );
        assert_eq!(err.exit_code(), 0);
    }
    assert_eq!(Cli::command().get_version(), Some(VERSION));
}

#[test]
fn help_lists_every_public_noun_and_nothing_internal() {
    // AC-CLI-15 (text half).
    let help = Cli::command().render_long_help().to_string();
    for noun in [
        "status", "project", "worktree", "group", "terminal", "agent", "env", "config", "program", "update", "notify",
        "skill", "core",
    ] {
        assert!(
            help.lines().any(|line| line.trim_start().starts_with(noun)),
            "{noun} missing:\n{help}"
        );
    }
    for line in help.lines() {
        let word = line.trim_start();
        assert!(!word.starts_with("usage "), "{line}");
    }
    assert!(!help.contains("report-claude"));
}

/// A message that tells its reader to run a command names one there is.
#[test]
fn every_command_that_a_message_names_exists() {
    fn sources(folder: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                sources(&path, found);
            } else if path.extension().is_some_and(|end| end == "rs" || end == "md") {
                found.push(path);
            }
        }
    }
    let mut files = Vec::new();
    sources(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut files,
    );
    let root = Cli::command();
    let mut named = 0;
    for file in files {
        let text = std::fs::read_to_string(&file).unwrap();
        // Comments speak of the programs' own commands too, which nobody types.
        let told = text.lines().filter(|line| !line.trim_start().starts_with("//"));
        let text = told.collect::<Vec<_>>().join("\n");
        for quoted in text.split('`').skip(1).step_by(2) {
            let mut words = quoted.strip_prefix("zookeepr ").unwrap_or(quoted).split(' ');
            let (Some(group), Some(verb)) = (words.next(), words.next()) else {
                continue;
            };
            let group = root.find_subcommand(group).filter(|group| group.has_subcommands());
            let is_word = !verb.is_empty() && verb.chars().all(|c| c.is_ascii_lowercase() || c == '-');
            let Some(group) = group.filter(|_| is_word && !verb.starts_with('-')) else {
                continue;
            };
            assert!(group.find_subcommand(verb).is_some(), "{}: `{quoted}`", file.display());
            named += 1;
        }
    }
    assert!(named > 20, "{named}");
}

/// The two forms that the usage error names for a text that begins with `-`.
#[test]
fn a_text_with_a_dash_is_taken_in_the_forms_that_are_told() {
    for args in [
        ["agent", "spawn", "claude", "--prompt=- a"].as_slice(),
        &["terminal", "new", "--title=- a"],
        &["agent", "send", "t_00000001", "--", "- a"],
        &["agent", "send", "t_00000001", "--", "--force me"],
    ] {
        let parsed = Cli::try_parse_from(std::iter::once("zookeepr").chain(args.iter().copied()));
        assert!(parsed.is_ok(), "{args:?}");
    }
}
