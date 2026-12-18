//! E2E-12 · Agent skills page through the real app (`AppDriver`): nothing written by default, the page opened from
//! the settings palette, Install, Update of an earlier stub, a file modified by the user never touched, Remove, an
//! unwritable root failing only its target, and the repository untouched throughout.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use zookeepr_proto::layout::hash8;
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::{GitFixture, Instance, Must, PATIENCE, Repo, tree_digest, wait_for, zk_journey};

use crate::app_steps::connected;
use crate::git_steps::{ok, s};

const MARKER: &str = "<!-- zookeepr:managed v1 -->";
/// An earlier build's stub: the marker and an intact seal over different content.
const EARLIER: &str = "---\nname: zookeepr\ndescription: an earlier stub\n---\n<!-- zookeepr:managed v1 -->\nold\n";

fn sealed(source: &str) -> String {
    format!("{source}<!-- zookeepr:digest {} -->\n", hash8(source))
}

fn stub(inst: &Instance, target: &str) -> PathBuf {
    inst.path("skills").join(target).join("zookeepr").join("SKILL.md")
}

/// The page's row of `target` in the native section, once its status is in.
fn row(app: &mut AppDriver, target: &str, status: &str) -> Value {
    wait_for(&format!("{target} reads {status}"), PATIENCE, || {
        let state = app.query();
        let rows = state["skills"][0]["rows"].as_array()?.clone();
        rows.into_iter()
            .find(|r| r["target"] == target && r["status"] == status)
    })
}

fn wire(inst: &Instance, method: &str, params: Value) -> zookeepr_proto::msg::Reply {
    zookeepr_testkit::wire::RawConn::connect(inst.socket())
        .must("connect")
        .call(method, params)
        .must(method)
}

fn names(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .map(|d| {
            d.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

zk_journey! {
    id = "E2E-12", milestone = "M3", platforms = "linux,windows", tier = "fast",
    fn e2e_12_agent_skills_page(j) {
        let inst = j.instance(|b| b.git_fixture().fake_harnesses(&["claude"]));
        inst.fake().plan("[default]\nscript = \"turn.zkfake\"\n");
        inst.fake().script("turn.zkfake", "emit 7501 state=working app=claude\nemit 7501 state=done app=claude\nwait ctl\n");
        let repo = Repo::builder(&inst).origin("app", |o| o.commits("main", 2)).clone("app").build();
        let mut app = AppDriver::launch(&inst);
        connected(&mut app);

        j.step("nothing is written by default: settings, a project, a worktree with an agent", &["AC-SKILL-11"], || {
            ok(&inst, &["project", "add", s(&repo.root)]);
            let made = ok(&inst, &["worktree", "create", "wt", "--project", "app", "--agent", "claude"]);
            let t = made["agent_terminal"].as_str().must("agent").to_owned();
            wait_for("the agent's turn", PATIENCE, || {
                let list = ok(&inst, &["agent", "list"]);
                list.as_array()?.iter().any(|a| a["terminal"] == t.as_str() && a["state"] == "done").then_some(())
            });
            ok(&inst, &["core", "restart"]);
            connected(&mut app);
            assert!(names(&inst.path("skills")).iter().all(|n| names(&inst.path("skills").join(n)).is_empty()));
            for dir in [".claude", ".agents"] {
                assert!(!inst.path("home").join(dir).join("skills").join("zookeepr").exists(), "{dir}");
            }
        });

        // From here on (the skill steps) the repository and its worktree change no more.
        let repo_before = tree_digest(&repo.root);
        j.step("the page from the settings palette: both targets Not installed; skill.status has the wire shape", &[
            "AC-SKILL-12", "AC-SKILL-18", "AC-SKILL-20",
        ], || {
            app.action("skills.open");
            for target in ["claude", "agents"] {
                let r = row(&mut app, target, "Not installed");
                assert_eq!(r["action"], "Install", "{r}");
            }
            let zookeepr_proto::msg::Reply::Ok(status) = wire(&inst, "skill.status", json!({})) else { panic!("skill.status") };
            let targets = status["targets"].as_array().must("targets");
            assert_eq!(targets.len(), 2, "{status}");
            for t in targets {
                assert!(t["path"].is_string() && t["state"] == "not_installed", "{t}");
            }
        });

        j.step("Install writes the marked stub; a second Install is a no-op", &["AC-SKILL-13", "AC-SKILL-03"], || {
            app.click("skills.row.action:native:claude");
            assert_eq!(row(&mut app, "claude", "Installed")["action"], "Remove");
            let text = std::fs::read_to_string(stub(&inst, "claude")).must("SKILL.md");
            assert!(text.lines().any(|l| l == MARKER), "{text}");
            for word in ["worktree", "terminal", "ZOOKEEPR_TERMINAL_ID", "zookeepr skill", "escalated"] {
                assert!(text.contains(word), "the stub mentions {word}");
            }
            assert!(!stub(&inst, "agents").exists(), "only the claude target");
            let out = inst.cli().args(["skill", "install", "--target", "claude"]).run();
            assert_eq!(out.assert_ok()["targets"][0]["state"], "installed");
            assert_eq!(std::fs::read_to_string(stub(&inst, "claude")).must("SKILL.md"), text, "unchanged");
        });

        j.step("an earlier stub reads Update available; Update makes it current", &["AC-SKILL-14"], || {
            std::fs::write(stub(&inst, "claude"), sealed(EARLIER)).must("write the earlier stub");
            app.action("skills.open");
            app.keys("escape");
            app.action("skills.open");
            assert_eq!(row(&mut app, "claude", "Update available")["action"], "Update");
            app.click("skills.row.action:native:claude");
            row(&mut app, "claude", "Installed");
            let dir = stub(&inst, "claude");
            let dir = dir.parent().must("dir");
            assert!(names(dir).iter().all(|n| !n.contains(".tmp")), "{:?}", names(dir));
        });

        j.step("a file modified by the user: no action, conflict from the CLI, the file untouched", &[
            "AC-SKILL-16", "AC-SKILL-17",
        ], || {
            let file = stub(&inst, "claude");
            let mine = format!("{}mine\n", std::fs::read_to_string(&file).must("SKILL.md"));
            std::fs::write(&file, &mine).must("edit SKILL.md");
            app.keys("escape");
            app.action("skills.open");
            assert_eq!(row(&mut app, "claude", "Modified by you")["action"], Value::Null);
            for verb in ["install", "remove"] {
                inst.cli().args(["skill", verb, "--target", "claude"]).run().assert_err("conflict");
            }
            assert_eq!(std::fs::read_to_string(&file).must("SKILL.md"), mine, "byte-identical");
        });

        j.step("Remove on the installed agents target deletes only the managed file", &["AC-SKILL-15"], || {
            app.click("skills.row.action:native:agents");
            row(&mut app, "agents", "Installed");
            app.click("skills.row.action:native:agents");
            row(&mut app, "agents", "Not installed");
            assert!(!stub(&inst, "agents").exists());
            assert!(stub(&inst, "claude").exists(), "the modified claude file stays");
        });

        #[cfg(unix)]
        j.step("an unwritable root fails only its target", &["AC-SKILL-21"], || {
            use std::os::unix::fs::PermissionsExt;
            let root = inst.path("skills").join("claude");
            std::fs::remove_dir_all(root.join("zookeepr")).must("remove the modified stub");
            std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o500)).must("chmod 500");
            let out = inst.cli().args(["skill", "install"]).run();
            std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).must("chmod 700");
            assert_eq!(out.exit, 1, "{out:?}");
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
