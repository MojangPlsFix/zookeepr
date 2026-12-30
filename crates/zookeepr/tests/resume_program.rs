//! Programs that resume themselves through OSC 7577 (the Program Resume Protocol), against real daemons
//! (DECISIONS 2026-12-20 "Programs resume through OSC 7577", AC-RESUME-32, AC-RESUME-33): a program in a shell tab
//! reports its command with the tab's own token, the record is saved privately at once, and after a loss (the core
//! and its PTY holder killed) the fresh core relaunches exactly that argv in the reported cwd inside the shell; a
//! spawned agent comes back as its reported command. Forged reports (a bad mac, another token, a stale time, an
//! owner that is not below the tab's first process) are ignored. No session hook is installed (no provider dir), so
//! nothing but 7577 can bring a program back. Helpers come from `just e2e-build`.
#![cfg(all(feature = "test-hooks", target_os = "linux"))]

use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use zookeepr_testkit::script::{base64, registration};
use zookeepr_testkit::{Instance, PATIENCE, TestApp, wait_for};

const U: &str = "0b4c5c1e-1111-4222-8333-444455556666";

#[track_caller]
fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

/// The fake's launches from terminal `t`, in order (`--help` runs aside).
fn launches(inst: &Instance, t: &str) -> Vec<Value> {
    inst.fake()
        .launches()
        .into_iter()
        .filter(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t && l["mode"] != "help")
        .collect()
}

fn running(inst: &Instance, t: &str) -> bool {
    ok(inst, &["terminal", "list"])
        .as_array()
        .unwrap()
        .iter()
        .any(|x| x["id"] == t && x["running"] == true)
}

/// Waits until terminal `t` shows `marker`: every byte before it has been parsed.
fn shown(inst: &Instance, t: &str, marker: &str) {
    wait_for(&format!("{marker} in {t}"), PATIENCE, || {
        let read = ok(inst, &["terminal", "read", t]);
        read["text"].as_str().unwrap().contains(marker).then_some(())
    });
}

/// The shell of `t` answers a command. A resume runs from the shell's startup and holds the terminal, so it is
/// over, or never happens, once this returns.
#[track_caller]
fn answers(inst: &Instance, t: &str) {
    ok(inst, &["terminal", "send", t, "echo back-$((6*7))"]);
    shown(inst, t, "back-42");
}

/// A loss the terminals do not survive (the core and its PTY holder killed, as in a reboot), then a fresh core.
fn lose(inst: &Instance) {
    let mut daemon = inst.daemon();
    daemon.kill9_with_holders();
    daemon.wait_exit(PATIENCE);
    inst.start_daemon_direct();
}

/// A report of `argv` run in `cwd`, with the fake's `{pid}`, `{time}`, `{mac}` and an element `{uuid}` filled in
/// when it emits it.
fn fixture(argv: &[&str], cwd: &str, pid: &str, time: &str, mac: &str) -> String {
    let argv: Vec<String> = argv
        .iter()
        .map(|a| {
            if *a == "{uuid}" {
                "{uuid64}".to_owned()
            } else {
                base64(a.as_bytes())
            }
        })
        .collect();
    format!(
        "pid={pid}:time={time}:argv={}:cwd={}:mac={mac}",
        argv.join(","),
        base64(cwd.as_bytes())
    )
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs()
}

fn new_shell(inst: &Instance, cwd: &str) -> String {
    ok(inst, &["terminal", "new", "--cwd", cwd])["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn a_reported_program_comes_back_and_forged_reports_change_nothing() {
    // AC-RESUME-32, AC-RESUME-33
    let inst = Instance::builder().fake_harnesses(&["pi", "codex"]).build();
    let (shell_dir, reported_dir) = (inst.path("src/w"), inst.path("src/elsewhere"));
    std::fs::create_dir_all(&reported_dir).unwrap();
    let (cwd, there) = (
        shell_dir.to_string_lossy().into_owned(),
        reported_dir.to_string_lossy().into_owned(),
    );
    let pi = inst.path("fakebin/pi").to_string_lossy().into_owned();
    let codex = inst.path("fakebin/codex").to_string_lossy().into_owned();
    let legit = |argv: &[&str]| fixture(argv, &there, "{pid}", "{time}", "{mac}");
    inst.fake().plan(
        "[default]\nscript = \"hold.zkfake\"\n\
         [[launch]]\nharness = \"pi\"\nargv = []\nscript = \"typed.zkfake\"\ntimes = 1\n\
         [[launch]]\nharness = \"pi\"\nargv = []\nscript = \"forged.zkfake\"\ntimes = 1\n\
         [[launch]]\nharness = \"codex\"\nscript = \"agent.zkfake\"\ntimes = 1\n",
    );
    inst.fake().script("hold.zkfake", "print resumed\nwait ctl\n");
    inst.fake()
        .script("typed.zkfake", &format!("emit 7577 {U}\nprint reported\nwait ctl\n"));
    inst.fake().script("forged.zkfake", "print forging\nwait ctl\n");
    inst.fake()
        .script("agent.zkfake", &format!("emit 7577 {U}\nprint reported\nwait ctl\n"));
    inst.start_daemon_direct();
    inst.add_folder(&shell_dir);

    // A program typed into a shell tab reports its command with the tab's token.
    inst.fake()
        .script("7577.fixture", &legit(&[&pi, "--session", "{uuid}"]));
    let typed = new_shell(&inst, &cwd);
    ok(&inst, &["terminal", "send", &typed, &pi]);
    shown(&inst, &typed, "reported");
    let first = &launches(&inst, &typed)[0];
    let token = first["env"]["OSC7577_TOKEN"].as_str().unwrap().to_owned();
    assert!(token.len() >= 22, "{token}");
    let file = inst.state().join(format!("resume/programs/{typed}.json"));
    let saved = std::fs::read_to_string(&file).unwrap();
    assert!(saved.contains(&token) && saved.contains("--session"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    }
    assert!(!inst.workspace_json().unwrap().to_string().contains(&token));

    // Another tab's program sends forgeries only: each is ignored.
    let forged = new_shell(&inst, &cwd);
    ok(&inst, &["terminal", "send", &forged, &pi]);
    shown(&inst, &forged, "forging");
    let launch = launches(&inst, &forged)[0].clone();
    let (own, pid) = (
        launch["env"]["OSC7577_TOKEN"].as_str().unwrap().to_owned(),
        u32::try_from(launch["pid"].as_u64().unwrap()).unwrap(),
    );
    let evil = |pid: u32, time: u64, token: &str| {
        registration(
            &fixture(&[&pi, "--evil"], &there, "{pid}", "{time}", "{mac}"),
            U,
            pid,
            time,
            Some(token),
        )
        .unwrap()
    };
    let forgeries = [
        fixture(
            &[&pi, "--evil"],
            &there,
            &pid.to_string(),
            &now().to_string(),
            &"0".repeat(64),
        ),
        evil(pid, now(), &token),
        evil(pid, now() - 3600, &own),
        evil(std::process::id(), now(), &own),
    ];
    let ctl = inst.fake().ctl(u64::from(pid));
    for report in &forgeries {
        ctl.send(&format!("emit raw \\e]7577;{report}\\e\\\\"));
    }
    ctl.send("print forged");
    shown(&inst, &forged, "forged");

    // A spawned agent's record names its command too (and, for Codex, its session id).
    inst.fake()
        .script("7577.fixture", &legit(&[&codex, "resume", "{uuid}", "--from-7577"]));
    let restricted = ["agent", "spawn", "codex", "--cwd", &cwd, "--", "--sandbox", "read-only"];
    let spawned = ok(&inst, &restricted)["terminal"]["id"].as_str().unwrap().to_owned();
    shown(&inst, &spawned, "reported");

    lose(&inst);
    let resumed = wait_for("the reported program back", PATIENCE, || {
        launches(&inst, &typed).get(1).cloned()
    });
    assert_eq!(resumed["name"], "pi");
    assert_eq!(zookeepr_testkit::fake_harness::launch_argv(&resumed), ["--session", U]);
    assert_eq!(resumed["cwd"], there.as_str());
    assert_ne!(
        resumed["env"]["OSC7577_TOKEN"],
        token.as_str(),
        "a new token for the new start"
    );
    let agent = wait_for("the agent back", PATIENCE, || launches(&inst, &spawned).get(1).cloned());
    assert_eq!(
        zookeepr_testkit::fake_harness::launch_argv(&agent),
        ["resume", U, "--from-7577", "--sandbox", "read-only"],
        "with what it was started with (AC-RESUME-47)"
    );
    assert_eq!(agent["cwd"], there.as_str());
    wait_for("the forged tab back", PATIENCE, || {
        running(&inst, &forged).then_some(())
    });
    answers(&inst, &forged);
    assert_eq!(launches(&inst, &forged).len(), 1, "no forgery was resumed");
    assert!(running(&inst, &typed));
}

#[test]
fn a_reported_program_comes_back_after_a_stop() {
    // AC-RESUME-39: the end the stop itself causes does not take the record away.
    comes_back_after(|inst| {
        let mut daemon = inst.daemon();
        let stopped = TestApp::connect(inst).ok("core.stop", json!({"resume": true}));
        assert_eq!(stopped["stopped"], true);
        daemon.wait_exit(PATIENCE);
    });
}

#[test]
fn a_reported_program_comes_back_after_a_boot() {
    // AC-RESUME-32
    comes_back_after(|inst| {
        inst.simulate_reboot();
    });
}

/// A program a shell reported comes back at the start after `end`.
fn comes_back_after(end: impl Fn(&Instance)) {
    let inst = Instance::builder().fake_harnesses(&["pi"]).boot_id("A").build();
    let dir = inst.path("src/w");
    let pi = inst.path("fakebin/pi").to_string_lossy().into_owned();
    inst.fake().plan(
        "[default]\nscript = \"hold.zkfake\"\n\
         [[launch]]\nharness = \"pi\"\nargv = []\nscript = \"typed.zkfake\"\ntimes = 1\n",
    );
    inst.fake().script("hold.zkfake", "print resumed\nwait ctl\n");
    inst.fake()
        .script("typed.zkfake", &format!("emit 7577 {U}\nprint reported\nwait ctl\n"));
    let cwd = dir.to_string_lossy().into_owned();
    inst.fake().script(
        "7577.fixture",
        &fixture(&[&pi, "--session", "{uuid}"], &cwd, "{pid}", "{time}", "{mac}"),
    );
    inst.start_daemon_direct();
    inst.add_folder(&dir);
    let t = new_shell(&inst, &cwd);
    ok(&inst, &["terminal", "send", &t, &pi]);
    shown(&inst, &t, "reported");

    end(&inst);
    inst.start_daemon_direct();
    let resumed = wait_for("the reported program back", PATIENCE, || {
        launches(&inst, &t).get(1).cloned()
    });
    assert_eq!(zookeepr_testkit::fake_harness::launch_argv(&resumed), ["--session", U]);
}

#[test]
fn a_program_that_clears_or_whose_cwd_is_gone_is_not_resumed() {
    // AC-RESUME-32
    let inst = Instance::builder().fake_harnesses(&["pi"]).build();
    let shell_dir = inst.path("src/w");
    let gone = inst.path("src/gone");
    std::fs::create_dir_all(&gone).unwrap();
    let cwd = shell_dir.to_string_lossy().into_owned();
    let pi = inst.path("fakebin/pi").to_string_lossy().into_owned();
    inst.fake().plan(
        "[default]\nscript = \"hold.zkfake\"\n\
         [[launch]]\nharness = \"pi\"\nargv = []\nscript = \"report.zkfake\"\n",
    );
    inst.fake().script("hold.zkfake", "print resumed\nwait ctl\n");
    inst.fake()
        .script("report.zkfake", &format!("emit 7577 {U}\nprint reported\nwait ctl\n"));
    let report_in = |dir: &std::path::Path| {
        inst.fake().script(
            "7577.fixture",
            &fixture(
                &[&pi, "--session", "{uuid}"],
                &dir.to_string_lossy(),
                "{pid}",
                "{time}",
                "{mac}",
            ),
        );
    };
    inst.start_daemon_direct();
    inst.add_folder(&shell_dir);
    let (cleared, moved) = (new_shell(&inst, &cwd), new_shell(&inst, &cwd));
    for (t, dir) in [(&cleared, &shell_dir), (&moved, &gone)] {
        report_in(dir);
        ok(&inst, &["terminal", "send", t, &pi]);
        shown(&inst, t, "reported");
    }
    // The first program sends `clear` (the user quit it on purpose).
    let launch = launches(&inst, &cleared)[0].clone();
    let pid = u32::try_from(launch["pid"].as_u64().unwrap()).unwrap();
    let token = launch["env"]["OSC7577_TOKEN"].as_str().unwrap().to_owned();
    let clear = registration("pid={pid}:time={time}:clear=1:mac={mac}", U, pid, now(), Some(&token)).unwrap();
    let ctl = inst.fake().ctl(u64::from(pid));
    ctl.send(&format!("emit raw \\e]7577;{clear}\\e\\\\"));
    ctl.send("print cleared");
    shown(&inst, &cleared, "cleared");
    // The second one's reported cwd is gone by the loss.
    std::fs::remove_dir(&gone).unwrap();
    lose(&inst);
    for t in [&cleared, &moved] {
        wait_for("the shell back", PATIENCE, || running(&inst, t).then_some(()));
        answers(&inst, t);
        assert_eq!(launches(&inst, t).len(), 1, "{t} came back as a plain shell");
    }
}
