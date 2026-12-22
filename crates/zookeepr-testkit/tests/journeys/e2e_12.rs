//! E2E-12 · Agents page through the real app (`AppDriver`): nothing written before the question is answered, `Choose`
//! to the page, one setup per agent installed, updated and removed there, the skill Codex and Pi share, a skill the
//! user edited never touched, "Install all", an unwritable root failing only its agent, and the repository untouched
//! throughout.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use zookeepr_proto::layout::hash8;
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::{GitFixture, Instance, Must, PATIENCE, Repo, tree_digest, wait_for, zk_journey};

use crate::app_steps::connected;
use crate::git_steps::{ok, s};

/// An earlier build's stub: the marker and an intact seal over different content.
const EARLIER: &str = "---\nname: zookeepr\ndescription: an earlier stub\n---\n<!-- zookeepr:managed v1 -->\nold\n";

fn sealed(source: &str) -> String {
    format!("{source}<!-- zookeepr:digest {} -->\n", hash8(source))
}

fn stub(inst: &Instance, root: &str) -> PathBuf {
    inst.path("skills").join(root).join("zookeepr").join("SKILL.md")
}

/// The page's row of `harness` in the native section, once it reads `status`.
fn row(app: &mut AppDriver, harness: &str, status: &str) -> Value {
    wait_for(&format!("{harness} reads {status}"), PATIENCE, || {
        let state = app.query();
        let rows = state["skills"][0]["rows"].as_array()?.clone();
        rows.into_iter()
            .find(|r| r["harness"] == harness && r["status"] == status)
    })
}

fn act(app: &mut AppDriver, harness: &str) {
    app.click(&format!("skills.row.action:native:{harness}"));
}

/// Opens the page again, which reads every status anew.
fn reopen(app: &mut AppDriver) {
    app.keys("escape");
    app.action("skills.open");
}

/// Every file under `dir`.
fn files(dir: &Path) -> Vec<PathBuf> {
    let mut open = vec![dir.to_path_buf()];
    let mut files = Vec::new();
    while let Some(dir) = open.pop() {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                open.push(path)
            } else {
                files.push(path)
            }
        }
    }
    files
}

fn names_hook(path: &Path) -> bool {
    std::fs::read_to_string(path).is_ok_and(|text| text.contains("report-session"))
}

zk_journey! {
    id = "E2E-12", milestone = "M3", platforms = "linux,windows", tier = "fast",
    fn e2e_12_agents_page(j) {
        let inst = j.instance(|b| b.git_fixture().fake_harnesses(&["claude", "codex", "pi"]));
        inst.fake().plan("[default]\nscript = \"turn.zkfake\"\n");
        inst.fake().script("turn.zkfake", "emit 7501 state=working app=claude\nemit 7501 state=done app=claude\nwait ctl\n");
        let repo = Repo::builder(&inst).origin("app", |o| o.commits("main", 2)).clone("app").build();
        let mut app = AppDriver::launch_unasked(&inst);
        connected(&mut app);
        let (settings, codex_hook) = (inst.path("providers/claude/settings.json"), inst.path("providers/codex/hooks.json"));

        j.step("the first start asks; until the answer nothing is written, whatever runs", &[
            "AC-SKILL-11", "AC-SKILL-23", "AC-PANEL-48",
        ], || {
            app.wait(json!({"path": "$.dialog.title", "eq": "Set up your agents?"}));
            ok(&inst, &["project", "add", s(&repo.root)]);
            let made = ok(&inst, &["worktree", "create", "wt", "--project", "app", "--agent", "claude"]);
            let t = made["agent_terminal"].as_str().must("agent").to_owned();
            wait_for("the agent's turn", PATIENCE, || {
                let list = ok(&inst, &["agent", "list"]);
                list.as_array()?.iter().any(|a| a["terminal"] == t.as_str() && a["state"] == "done").then_some(())
            });
            ok(&inst, &["core", "restart"]);
            connected(&mut app);
            assert_eq!(files(&inst.path("skills")), Vec::<PathBuf>::new());
            inst.assert_sentinels_untouched();
            assert!(!names_hook(&settings) && !codex_hook.exists());
        });

        // From here on (the setup steps) the repository and its worktree change no more.
        let repo_before = tree_digest(&repo.root);
        j.step("Choose opens the page: a row per harness found, none for omp, all Not installed", &[
            "AC-SKILL-18", "AC-SKILL-22", "AC-PANEL-35", "AC-PANEL-48",
        ], || {
            app.wait(json!({"path": "$.dialog.title", "eq": "Set up your agents?"}));
            app.click("dialog.btn:alternate");
            for harness in ["claude", "codex", "pi"] {
                let r = row(&mut app, harness, "Not installed");
                assert_eq!(r["action"], "Install", "{r}");
            }
            assert_eq!(app.query()["skills"][0]["rows"].as_array().map(Vec::len), Some(3));
        });

        j.step("Install writes an agent's skill and session hook, and only its own", &["AC-SKILL-13", "AC-SKILL-22"], || {
            act(&mut app, "claude");
            assert_eq!(row(&mut app, "claude", "Installed")["action"], "Remove");
            assert!(stub(&inst, "claude").is_file() && names_hook(&settings));
            assert!(!stub(&inst, "agents").exists() && !codex_hook.exists());
            let text = std::fs::read_to_string(stub(&inst, "claude")).must("SKILL.md");
            let out = inst.cli().args(["skill", "install", "--target", "claude"]).run();
            assert_eq!(out.assert_ok()["targets"][0]["state"], "installed");
            assert_eq!(std::fs::read_to_string(stub(&inst, "claude")).must("SKILL.md"), text, "unchanged");
        });

        j.step("an earlier build's skill reads Update available; Update makes it current", &["AC-SKILL-14"], || {
            std::fs::write(stub(&inst, "claude"), sealed(EARLIER)).must("write the earlier stub");
            reopen(&mut app);
            assert_eq!(row(&mut app, "claude", "Update available")["action"], "Update");
            act(&mut app, "claude");
            row(&mut app, "claude", "Installed");
        });

        j.step("Install all, then Remove: the shared skill goes with the last agent that uses it", &[
            "AC-SKILL-15", "AC-SKILL-24", "AC-PANEL-51",
        ], || {
            app.click("skills.install_all");
            for harness in ["codex", "pi"] {
                row(&mut app, harness, "Installed");
            }
            act(&mut app, "codex");
            row(&mut app, "codex", "Not installed");
            assert!(stub(&inst, "agents").is_file() && !names_hook(&codex_hook));
            act(&mut app, "pi");
            row(&mut app, "pi", "Not installed");
            assert!(!stub(&inst, "agents").exists() && stub(&inst, "claude").is_file());
        });

        j.step("a skill edited by the user stays byte-identical; the session hook still goes and comes", &[
            "AC-SKILL-16", "AC-SKILL-17", "AC-SKILL-26",
        ], || {
            let file = stub(&inst, "claude");
            let mine = format!("{}mine\n", std::fs::read_to_string(&file).must("SKILL.md"));
            std::fs::write(&file, &mine).must("edit SKILL.md");
            reopen(&mut app);
            assert_eq!(row(&mut app, "claude", "Modified by you")["action"], "Remove");
            for verb in ["install", "remove"] {
                inst.cli().args(["skill", verb, "--target", "claude"]).run().assert_err("conflict");
            }
            act(&mut app, "claude");
            wait_for("the hook gone", PATIENCE, || (!names_hook(&settings)).then_some(()));
            wait_for("its Install", PATIENCE, || (row(&mut app, "claude", "Modified by you")["action"] == "Install").then_some(()));
            act(&mut app, "claude");
            wait_for("the hook back", PATIENCE, || names_hook(&settings).then_some(()));
            assert_eq!(std::fs::read_to_string(&file).must("SKILL.md"), mine, "byte-identical");
        });

        j.step("the next core and the next app keep it so and ask nothing", &["AC-SKILL-23", "AC-SKILL-24"], || {
            app.keys("escape");
            ok(&inst, &["core", "restart"]);
            connected(&mut app);
            app.action("skills.open");
            row(&mut app, "codex", "Not installed");
            row(&mut app, "pi", "Not installed");
            assert!(!stub(&inst, "agents").exists() && !names_hook(&codex_hook));
            assert_eq!(app.query()["dialog"], Value::Null);
        });

        #[cfg(unix)]
        j.step("an unwritable root fails only its agent, with the reason", &["AC-SKILL-21", "AC-SKILL-27"], || {
            use std::os::unix::fs::PermissionsExt;
            let root = inst.path("skills").join("claude");
            std::fs::remove_dir_all(root.join("zookeepr")).must("remove the edited skill");
            std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o500)).must("chmod 500");
            app.click("skills.install_all");
            let failed = row(&mut app, "claude", "Failed");
            row(&mut app, "codex", "Installed");
            std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).must("chmod 700");
            assert!(failed["note"].as_str().is_some_and(|note| !note.is_empty()), "{failed}");
            assert!(stub(&inst, "agents").exists(), "the agents root is still written");
            ok(&inst, &["status"]);
        });

        j.step("the repository is untouched", &["AC-SKILL-08"], || {
            repo_before.assert_same(&tree_digest(&repo.root), "the main checkout");
            for name in [".claude", ".agents", "AGENTS.md", "CLAUDE.md", "SKILL.md"] {
                assert!(!repo.root.join(name).exists(), "{name}");
            }
        });
    }
}
