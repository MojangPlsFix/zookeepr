//! A server that was restarted (AC-SSH-11): an instance reached only over `ssh`, whose processes all end and whose next
//! boot begins. Nothing of zookeepr runs there until the next connection, which brings the terminals back.
#![cfg(target_os = "linux")]

use serde_json::{Value, json};
use zookeepr_testkit::fake_harness::launch_argv;
use zookeepr_testkit::sshd::HOST;
use zookeepr_testkit::{Instance, Must as _, PATIENCE, Sshd, TestApp, sh_quote, skip_without, wait_for};

/// The app's bridge to the core of `inst`, over `ssh`.
fn connect(sshd: &Sshd, inst: &Instance) -> TestApp {
    let mut ssh = sshd.ssh();
    let zookeepr = inst.zookeepr().display().to_string();
    let command = format!("exec {} core connect", sh_quote(&zookeepr));
    ssh.args(["-T", "-o", "BatchMode=yes", "--", HOST, &command]);
    TestApp::connect_with(inst, ssh, "app")
}

/// How often `marker` was run.
fn runs(marker: &std::path::Path) -> usize {
    std::fs::read_to_string(marker).unwrap_or_default().lines().count()
}

#[test]
fn a_restarted_server_waits_for_the_connection_and_then_resumes() {
    let mut sshd = match Sshd::start() {
        Ok(sshd) => sshd,
        Err(why) => return skip_without("sshd", &why),
    };
    let inst = Instance::builder().boot_id("A").fake_harnesses(&["claude"]).build();
    inst.fake().plan("[default]\nscript = \"wait.zkfake\"\n");
    inst.fake().script("wait.zkfake", "wait ctl\n");
    for (key, value) in inst.env() {
        sshd.env(key, value);
    }

    let mut app = connect(&sshd, &inst);
    app.set_up_agents();
    let project = inst.project();
    let cwd = project.display().to_string();
    let cli = |args: &[&str]| inst.cli().args(args.iter().copied()).run().assert_ok().clone();
    let shell = cli(&["terminal", "new", "--cwd", &cwd])["id"]
        .as_str()
        .must("the shell's id")
        .to_owned();
    let marker = inst.path("test/ran");
    let script = format!(
        "echo once >>{}; exec sleep 1000000",
        sh_quote(&marker.display().to_string())
    );
    let command = app.terminal(&["/bin/sh", "-c", &script], Some(&project));
    let spawned = cli(&["agent", "spawn", "claude", "--cwd", &cwd]);
    let agent = spawned["terminal"]["id"]
        .as_str()
        .must("the agent's terminal")
        .to_owned();
    inst.fake().wait_launches(1);
    wait_for("the command to run", PATIENCE, || (runs(&marker) == 1).then_some(()));

    // The server goes down with everything on it, and comes up again.
    sshd.power_off();
    inst.simulate_reboot();
    sshd.power_on();
    assert!(app.wait_closed(PATIENCE).is_some(), "the app's ssh has ended");
    // A login that is not the app's starts nothing either.
    assert!(sshd.run("true").status.success());
    assert!(inst.serve_processes().is_empty(), "no core before the app connects");
    assert_eq!(inst.fake().launches().len(), 1, "no agent before the app connects");

    let app = connect(&sshd, &inst);
    let status = inst.daemon().core_status();
    assert_eq!(
        (&status["start_class"], &status["safe_mode"]),
        (&json!("reboot"), &json!(false)),
        "{status}"
    );
    let launches = inst.fake().wait_launches(2);
    let session = spawned["session_id"].as_str().must("a session id");
    assert_eq!(launch_argv(&launches[1]), ["--resume", session], "{}", launches[1]);
    wait_for("all three terminals to run", PATIENCE, || {
        let kept = inst.workspace_json()?;
        let running = |id: &str| {
            kept["terminals"]
                .as_array()
                .is_some_and(|ts| ts.iter().any(|t| t["id"] == id && t["state"]["type"] == "running"))
        };
        [&shell, &command, &agent].iter().all(|id| running(id)).then_some(())
    });
    assert_eq!(runs(&marker), 1, "the command is not run again");
    assert_ne!(app.welcome, Value::Null);
}
