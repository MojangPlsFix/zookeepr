//! OpenCode against a real core with the fake one: what of it no other harness has (AC-AGENT-56, AC-RESUME-41). The rest is
//! its rows in `resume_typed.rs` and `user_line/agents.rs`, and its unit tests in `agent/harness/opencode.rs`. Helpers come
//! from `just e2e-build`.
#![cfg(all(feature = "test-hooks", target_os = "linux"))]

use std::fs;

use serde_json::{Value, json};
use zookeepr_testkit::{Instance, PATIENCE, TestApp, wait_for};

const KEY: &str = "opencode";

fn instance() -> (Instance, String) {
    let inst = Instance::builder().fake_harnesses(&[KEY]).build();
    inst.fake().plan("[default]\nscript = \"hold.zkfake\"\n");
    inst.fake().script("hold.zkfake", "wait ctl\n");
    let dir = inst.path("src/w");
    let cwd = dir.to_string_lossy().into_owned();
    (inst, cwd)
}

fn spawn(inst: &Instance, args: &[&str]) -> Value {
    let cli = inst.cli().args(["agent", "spawn", KEY]);
    cli.args(args.iter().copied()).run().assert_ok().clone()
}

/// The `n`th launch in the terminal of `spawned`, by the fake's own record.
fn launch(inst: &Instance, spawned: &Value, n: usize) -> Value {
    wait_for("the launch", PATIENCE, || {
        let of = |l: &Value| l["env"]["ZOOKEEPR_TERMINAL_ID"] == spawned["terminal"]["id"] && l["mode"] != "help";
        inst.fake().launches().into_iter().filter(of).nth(n - 1)
    })
}

/// It gets its prompt as an option, since its operand is a folder, and picks its session itself; a prompt that looks like
/// an option or a subcommand stays one.
#[test]
fn it_gets_its_prompt_as_an_option() {
    let (inst, cwd) = instance();
    inst.start_daemon_direct();
    inst.add_folder(&inst.path("src/w"));
    let r = spawn(&inst, &["--cwd", &cwd, "--prompt", "P q", "--", "--model", "m"]);
    assert!(r.get("session_id").is_none(), "{r}");
    assert_eq!((&r["prompt"], &r["terminal"]["title"]), (&json!("argv"), &json!(KEY)));
    assert_eq!(launch(&inst, &r, 1)["argv"], json!(["--model", "m", "--prompt=P q"]));
    for prompt in ["--help", "upgrade"] {
        let launch = launch(&inst, &spawn(&inst, &["--cwd", &cwd, &format!("--prompt={prompt}")]), 1);
        assert_eq!(
            (&launch["mode"], &launch["prompt"]),
            (&json!("new"), &json!(prompt)),
            "{launch}"
        );
    }
}

/// Its plugin goes beside the user's own once they set it up, and reports the session a tab shows: after `Quit zookeepr` that
/// one comes back. One that no message was sent to has no session, and guesses none.
#[test]
fn it_comes_back_with_the_session_its_plugin_reported() {
    // AC-AGENT-16, AC-RESUME-40, AC-RESUME-41
    let (inst, cwd) = instance();
    let config = inst.path("providers/opencode");
    fs::create_dir_all(&config).unwrap();
    let theirs = "{\n  \"plugin\": [\"theirs\"]\n}\n";
    let settings = || fs::read_to_string(config.join("tui.jsonc")).unwrap();
    fs::write(config.join("tui.jsonc"), theirs).unwrap();
    let mut daemon = inst.start_daemon_direct();
    inst.add_folder(&inst.path("src/w"));
    let shown = spawn(&inst, &["--cwd", &cwd]);
    let unsent = spawn(&inst, &["--cwd", &cwd, "--prompt", "once"]);
    let pid = launch(&inst, &shown, 1)["pid"].as_u64().unwrap();
    launch(&inst, &unsent, 1);
    let written = || fs::read_dir(&config).unwrap().count();
    assert_eq!((settings().as_str(), written()), (theirs, 1), "before the user agreed");

    let mut app = TestApp::connect(&inst);
    app.set_up_agents();
    assert!(
        settings().contains("\"theirs\"") && settings().contains("zookeepr-session"),
        "{}",
        settings()
    );
    assert_eq!(written(), 2, "its settings and the folder of plugins");
    inst.fake().ctl(pid).send("session hook ses_0a1B2c resume");
    wait_for("the session on the record", PATIENCE, || {
        let workspace = inst.workspace_json()?;
        let mut records = workspace["terminals"].as_array()?.iter();
        let record = records.find(|r| r["id"] == shown["terminal"]["id"])?;
        (record["typed_agent"]["session_id"] == "ses_0a1B2c").then_some(())
    });
    app.ok("core.stop", json!({"resume": true}));
    daemon.wait_exit(PATIENCE);
    let _daemon = inst.start_daemon_direct();
    assert_eq!(launch(&inst, &shown, 2)["argv"], json!(["--session", "ses_0a1B2c"]));
    assert_eq!(
        launch(&inst, &unsent, 2)["argv"],
        json!([]),
        "a new session, without the prompt"
    );
}
