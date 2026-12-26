//! What `terminal.list` says runs in a shell (AC-PTY-14), over the instance's own shell: the program in front, the jobs behind
//! it, and not what a prompt keeps running for itself.
//! Testkit-instance tests: `test-hooks` builds only, run by `just test-int` after `just e2e-build`.
#![cfg(all(feature = "test-hooks", any(target_os = "linux", windows)))]

use serde_json::{Value, json};
use zookeepr_testkit::{Instance, PATIENCE, TestApp, eventually};

/// Its streams are its starter's alone, as those of `gitstatusd` (Powerlevel10k) and `oh-my-posh serve`; then it says so.
const HELPER: &str = if cfg!(windows) {
    "$p=[Diagnostics.ProcessStartInfo]::new('findstr','x');$p.UseShellExecute=$false;$p.RedirectStandardInput=$true;\
     $p.RedirectStandardOutput=$true;$p.RedirectStandardError=$true;$h=[Diagnostics.Process]::Start($p);\
     'help'+'er is up'"
} else {
    "sleep 6161 </dev/null 2>/dev/null | cat >/dev/null 2>&1 & echo 'help'er is up"
};
const JOB: &str = if cfg!(windows) {
    "Start-Process -NoNewWindow ping -ArgumentList '-n','300','127.0.0.1' -RedirectStandardOutput job.log"
} else {
    "sleep 5151 >job.log 2>&1 &"
};
/// A second one: on Windows on a console of its own, elsewhere with nothing of it on the terminal.
const LEFT: &str = if cfg!(windows) {
    "Start-Process waitfor -ArgumentList '/t','300','zkjob' -WindowStyle Hidden"
} else {
    "sleep 5252 </dev/null >left.log 2>&1 &"
};
/// It waits for the keyboard.
const FRONT: &str = if cfg!(windows) { "findstr y" } else { "cat" };

#[test]
fn a_list_names_the_jobs_of_a_shell_and_no_helper_of_its_prompt() {
    let inst = Instance::builder().build();
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    let mut cli = TestApp::connect_as(&inst, "cli");
    let id = cli.ok("terminal.new", json!({"cwd": dir}))["id"].clone();
    let mut send = |line: &str| cli.ok("terminal.send", json!({"id": id, "text": line, "enter": true}));
    send(HELPER);
    let mut cli = TestApp::connect_as(&inst, "cli");
    eventually("the helper", PATIENCE, || {
        let read = cli.ok("terminal.read", json!({"id": id}));
        read["text"].as_str().is_some_and(|text| text.contains("helper is up"))
    });
    let mut runs = || {
        let list = cli.ok("terminal.list", json!({}));
        let name = |name: &Value| name.as_str().map(str::to_lowercase);
        let jobs = list[0]["jobs"].as_array().cloned().unwrap_or_default();
        (
            name(&list[0]["foreground"]),
            jobs.iter().filter_map(name).collect::<Vec<_>>(),
        )
    };
    eventually("the prompt", PATIENCE, || runs() == (None, Vec::new()));

    send(JOB);
    send(LEFT);
    send(FRONT);
    let front = FRONT.split(' ').next().map(str::to_owned);
    let jobs = if cfg!(windows) {
        ["ping", "waitfor"]
    } else {
        ["sleep", "sleep"]
    };
    eventually("the jobs behind the program in front", PATIENCE, || {
        runs() == (front.clone(), jobs.map(str::to_owned).to_vec())
    });
}
