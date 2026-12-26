//! What the user detached from a terminal (`nohup`, `setsid`) under a real user manager of systemd, where the PTY holder is a
//! unit that takes everything started in it along: it outlives its tab, a holder without terminals and a restart of the core,
//! is told as what ends with Quit, and ends with `core stop`, which names it (AC-PTY-38). It needs the `systemd-user`
//! capability (testing/E2E.md §2.7).
#![cfg(all(feature = "test-hooks", target_os = "linux"))]

use std::path::Path;

use serde_json::json;
use zookeepr_testkit::wire::RawConn;
use zookeepr_testkit::{Instance, PATIENCE, eventually};

/// Whether a `sleep` of `seconds`, a number of this test's own, runs.
fn sleeps(seconds: u32) -> bool {
    let want = format!("sleep\0{seconds}\0");
    let mut dir = std::fs::read_dir("/proc").unwrap().flatten();
    dir.any(|entry| std::fs::read(entry.path().join("cmdline")).is_ok_and(|line| line == want.as_bytes()))
}

#[test]
fn what_is_detached_ends_only_with_a_stop_that_names_it() {
    let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap_or_default();
    if runtime.is_empty() || !Path::new(&runtime).join("systemd/private").exists() {
        return zookeepr_testkit::skip_without("systemd-user", "no user systemd manager");
    }
    let inst = Instance::builder().build();
    let cli = |args: &[&str]| {
        let run = inst.cli().args(args.iter().copied());
        run.env("XDG_RUNTIME_DIR", runtime.as_str()).run().assert_ok().clone()
    };
    let ask = |method: &str| {
        let mut conn = RawConn::connect_as(inst.socket(), "cli").expect("a connection");
        match conn.call(method, json!({})).expect(method) {
            zookeepr_proto::msg::Reply::Ok(told) => told,
            other => panic!("{method}: {other:?}"),
        }
    };
    let dir = inst.path("src/w");
    std::fs::create_dir_all(&dir).unwrap();
    let cwd = dir.to_string_lossy().into_owned();
    cli(&["project", "add", "--folder", &cwd]);
    let id = cli(&["terminal", "new", "--cwd", &cwd])["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let [job, nohup, setsid] = [1, 2, 3].map(|n| 10 * std::process::id() + n);
    for line in [
        format!("sleep {job} </dev/null >j.log 2>&1 &"),
        format!("nohup sleep {nohup} </dev/null >n.log 2>&1 &"),
        format!("setsid -f sleep {setsid} </dev/null >s.log 2>&1"),
    ] {
        cli(&["terminal", "send", &id, &line]);
    }
    let two = json!({"programs": ["sleep", "sleep"]});
    eventually("one job and two detached programs", PATIENCE, || {
        ask("terminal.list")[0]["jobs"] == json!(["sleep"]) && ask("terminal.detached") == two
    });

    cli(&["terminal", "close", &id]);
    eventually("the job ends with its tab", PATIENCE, || !sleeps(job));
    cli(&["core", "restart"]);
    let log = inst.layout().state.join("holder.log");
    eventually("the holder stays without a terminal", PATIENCE, || {
        std::fs::read_to_string(&log).is_ok_and(|log| log.contains("stays for"))
    });
    assert!(sleeps(nohup) && sleeps(setsid), "{}", inst.core_log());
    assert_eq!(ask("terminal.list"), json!([]));
    assert_eq!(ask("terminal.detached"), two);

    let stopped = cli(&["core", "stop"]);
    assert_eq!(stopped["ended"], json!(["sleep", "sleep"]), "{stopped}");
    eventually("the stop ends them", PATIENCE, || !sleeps(nohup) && !sleeps(setsid));
}
