//! The PTY holder against real daemons (PLAN §PTY holder; user decision "PTY holder now", 2026-12-19): a shell and a
//! long-running program keep running, with the same process, across `core restart` and a `kill -9` of the core;
//! what they print while no core runs reaches the screen, and input works afterwards (AC-CORE-55, AC-CORE-56). A
//! holder that dies leaves its terminals lost, and auto-resume brings them back (D41, AC-CORE-57). `core stop`
//! ends the held terminals even with the core gone (AC-CORE-58), and so does removing the run dir, which leaves the
//! holder unreachable (AC-CORE-60). Helpers come from `just e2e-build`.
#![cfg(feature = "test-hooks")]

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};
use zookeepr_testkit::remove::remove_tree;
use zookeepr_testkit::{Instance, PATIENCE, procs, wait_for};

#[track_caller]
fn ok(inst: &Instance, args: &[&str]) -> Value {
    inst.cli().args(args.iter().copied()).run().assert_ok().clone()
}

fn s(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// A program that prints its pid, then a numbered tick every 100 ms, forever.
fn ticker() -> Vec<&'static str> {
    if cfg!(windows) {
        vec![
            "powershell.exe",
            "-NoProfile",
            "-Command",
            "Write-Output \"PID=$PID\"; $i = 0; while ($true) { $i++; Write-Output \"tick $i\"; Start-Sleep -Milliseconds 100 }",
        ]
    } else {
        vec![
            "sh",
            "-c",
            "echo PID=$$; i=0; while :; do i=$((i+1)); echo tick $i; sleep 0.1; done",
        ]
    }
}

/// An instance with a started daemon and a folder project; returns the project dir.
fn instance() -> (Instance, String) {
    let inst = Instance::builder().build();
    inst.start_daemon_direct();
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    (inst, s(&dir))
}

fn new_terminal(inst: &Instance, cwd: &str, argv: &[&str]) -> String {
    let mut args = vec!["terminal", "new", "--cwd", cwd];
    if !argv.is_empty() {
        args.push("--");
        args.extend_from_slice(argv);
    }
    ok(inst, &args)["id"].as_str().unwrap().to_owned()
}

fn text(inst: &Instance, t: &str) -> String {
    ok(inst, &["terminal", "read", t, "--lines", "2000"])["text"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// The pid the ticker printed.
fn ticker_pid(screen: &str) -> u32 {
    screen
        .lines()
        .find_map(|line| line.trim().strip_prefix("PID="))
        .and_then(|pid| pid.trim().parse().ok())
        .unwrap_or_else(|| panic!("no PID line in {screen:?}"))
}

/// The tick numbers on the screen, in order.
fn ticks(screen: &str) -> Vec<u64> {
    screen
        .lines()
        .filter_map(|line| line.trim().strip_prefix("tick "))
        .filter_map(|n| n.trim().parse().ok())
        .collect()
}

/// Waits until the ticker printed past `n`; returns the screen.
#[track_caller]
fn wait_ticks(inst: &Instance, t: &str, n: u64) -> String {
    wait_for(&format!("{t} past tick {n}"), PATIENCE, || {
        let screen = text(inst, t);
        (ticks(&screen).last().is_some_and(|last| *last > n)).then_some(screen)
    })
}

/// Every tick from the first on the screen to the last, none missing or repeated.
#[track_caller]
fn assert_consecutive(screen: &str) {
    let ticks = ticks(screen);
    assert!(!ticks.is_empty(), "{screen:?}");
    for pair in ticks.windows(2) {
        assert_eq!(pair[1], pair[0] + 1, "a gap or a repeat in the output: {ticks:?}");
    }
}

/// What the PTY holders of `inst` said (`<state>/holder.log`).
fn holder_log(inst: &Instance) -> String {
    std::fs::read_to_string(inst.layout().state.join("holder.log")).unwrap_or_default()
}

fn state(inst: &Instance, t: &str) -> Value {
    ok(inst, &["terminal", "list"])
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == t)
        .map(|x| match (&x["running"], &x["state"]["type"]) {
            (Value::Bool(true), _) => json!("running"),
            // Its record already says running while its program starts.
            (_, state) if state == "running" => json!("starting"),
            (_, state) => state.clone(),
        })
        .unwrap_or(Value::Null)
}

/// Types a line into shell `t` (sh, or pwsh on Windows: both expand `$((6*7))`) and waits for its output.
#[track_caller]
fn echo_works(inst: &Instance, t: &str, word: &str) {
    ok(inst, &["terminal", "send", t, &format!("echo {word}-$((6*7))")]);
    let want = format!("{word}-42");
    wait_for(&format!("{want} in {t}"), PATIENCE, || {
        text(inst, t).lines().any(|line| line.trim() == want).then_some(())
    });
}

/// Waits until `t`'s program runs. Nothing is typed: a PowerShell that only starts takes a line key by key, on a busy
/// machine for longer than any wait here.
#[track_caller]
fn runs(inst: &Instance, t: &str) {
    wait_for(&format!("{t} running"), PATIENCE, || {
        (state(inst, t) == "running").then_some(())
    });
}

#[test]
fn a_planned_restart_keeps_every_program_and_its_exact_screen() {
    // AC-CORE-55.
    let (inst, cwd) = instance();
    let ticker_t = new_terminal(&inst, &cwd, &ticker());
    let shell = new_terminal(&inst, &cwd, &[]);
    let before = wait_ticks(&inst, &ticker_t, 3);
    let pid = ticker_pid(&before);
    echo_works(&inst, &shell, "before");
    let mut old = inst.daemon();
    let restarted = ok(&inst, &["core", "restart"]);
    assert_eq!(restarted, json!({"restarted": true, "terminals": 2}));
    old.wait_exit(PATIENCE);
    let new = inst.daemon();
    assert!(!new.same_process(&old));
    assert_eq!(state(&inst, &ticker_t), "running");
    assert_eq!(state(&inst, &shell), "running");
    let last = *ticks(&before).last().unwrap();
    let after = wait_ticks(&inst, &ticker_t, last + 5);
    assert_eq!(ticker_pid(&after), pid, "the same program runs on");
    assert_consecutive(&after);
    assert_eq!(ticks(&after)[0], 1, "the whole screen came back");
    echo_works(&inst, &shell, "after");
    assert!(
        inst.home().core_log().contains("previous=Handover"),
        "{}",
        inst.home().core_log()
    );
}

#[test]
fn a_killed_core_leaves_the_programs_running_and_their_output_kept() {
    // AC-CORE-56.
    let (inst, cwd) = instance();
    let ticker_t = new_terminal(&inst, &cwd, &ticker());
    let shell = new_terminal(&inst, &cwd, &[]);
    let before = wait_ticks(&inst, &ticker_t, 3);
    let pid = ticker_pid(&before);
    let mut daemon = inst.daemon();
    daemon.kill9();
    daemon.wait_exit(PATIENCE);
    // Output while no core runs lands in the holder's tail.
    std::thread::sleep(Duration::from_millis(100));
    inst.start_daemon_direct();
    let last = *ticks(&before).last().unwrap();
    let after = wait_ticks(&inst, &ticker_t, last + 5);
    assert_eq!(ticker_pid(&after), pid, "the same program runs on");
    assert_consecutive(&after);
    assert!(ticks(&after)[0] <= last, "the output before the crash is kept");
    echo_works(&inst, &shell, "after");
    let log = inst.home().core_log();
    assert!(log.contains("previous=Crash") && log.contains("class=Crash"), "{log}");
}

/// AC-CORE-63: a picture and its number are there for the next core, one that takes over and one after a crash: a program
/// that places it again is told `OK`. Its own pixels are in the output the holder keeps.
#[cfg(unix)]
#[test]
fn the_next_core_knows_the_pictures() {
    let (inst, cwd) = instance();
    let script = r"stty raw -echo
printf '\033_Ga=T,f=24,s=1,v=1,i=7,q=2;AAAA\033\\shown\r\n'
for n in 1 2; do
    head -c 1 >/dev/null
    printf '\033_Ga=p,i=7\033\\'
    answer=$(head -c 11 | tr -cd 'A-Z')
    printf 'told %s %s\r\n' $n $answer
done
exec sleep 1000";
    let t = new_terminal(&inst, &cwd, &["sh", "-c", script]);
    let wait = |line: &str| {
        wait_for(line, PATIENCE, || {
            text(&inst, &t).lines().any(|l| l.trim() == line).then_some(())
        });
    };
    wait("shown");
    ok(&inst, &["core", "restart"]);
    ok(&inst, &["terminal", "send", &t, "x", "--no-enter"]);
    wait("told 1 GOK");
    let mut daemon = inst.daemon();
    daemon.kill9();
    daemon.wait_exit(PATIENCE);
    inst.start_daemon_direct();
    ok(&inst, &["terminal", "send", &t, "x", "--no-enter"]);
    wait("told 2 GOK");
}

/// Starts `core restart` while the holder of `inst` stands still, so the handover waits for it.
#[cfg(target_os = "linux")]
fn restarting(inst: &Instance) -> (procs::ProcInfo, std::thread::JoinHandle<Value>) {
    let holder = inst.home().holder_processes().remove(0);
    assert!(procs::signal(
        holder.pid,
        holder.stat.start,
        rustix::process::Signal::STOP
    ));
    let cli = inst.cli();
    let restart = std::thread::spawn(move || cli.args(["core", "restart"]).run().assert_ok().clone());
    wait_for("the handover", PATIENCE, || {
        inst.home().core_log().contains("core serve draining").then_some(())
    });
    (holder, restart)
}

/// AC-CORE-64: the holder's connection to the core breaks off in the middle of a planned restart, and the holder lives.
#[cfg(target_os = "linux")]
#[test]
fn a_link_cut_in_the_handover_keeps_the_programs() {
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;

    use zookeepr::core::holder_proto as proto;

    let (inst, cwd) = instance();
    let (t, pid, _) = held_ticker(&inst, &cwd);
    let shell = new_terminal(&inst, &cwd, &[]);
    echo_works(&inst, &shell, "before");
    let run = inst.layout().run.clone();
    let (holder, restart) = restarting(&inst);
    // The holder cuts its controller off for another one, which leaves without a handover.
    let record = std::fs::read_dir(&run).unwrap().flatten().map(|e| e.path());
    let record = record
        .into_iter()
        .find(|p| p.extension().is_some_and(|e| e == "json"))
        .unwrap();
    let token = serde_json::from_slice::<Value>(&std::fs::read(&record).unwrap()).unwrap()["token"].clone();
    let mut other = UnixStream::connect(record.with_extension("")).unwrap();
    let hello = json!({"version": proto::VERSION, "token": token});
    other.write_all(&proto::json(proto::HELLO, 0, &hello)).unwrap();
    assert!(procs::signal(
        holder.pid,
        holder.stat.start,
        rustix::process::Signal::CONT
    ));
    other.read_exact(&mut [0; 1]).unwrap();
    drop(other);
    assert_eq!(restart.join().unwrap()["restarted"], true);
    let last = *ticks(&wait_ticks(&inst, &t, 1)).last().unwrap();
    let screen = wait_ticks(&inst, &t, last + 2);
    assert_eq!(ticker_pid(&screen), pid, "the same program runs on");
    assert_consecutive(&screen);
    echo_works(&inst, &shell, "after");
}

/// AC-CORE-64: the holder dies in the middle of a planned restart: nothing is left to adopt, and the shell resumes.
#[cfg(target_os = "linux")]
#[test]
fn a_holder_killed_in_the_handover_loses_its_terminals_and_they_resume() {
    let (inst, cwd) = instance();
    let shell = new_terminal(&inst, &cwd, &[]);
    echo_works(&inst, &shell, "before");
    let (holder, restart) = restarting(&inst);
    assert!(procs::kill9(holder.pid, holder.stat.start));
    assert_eq!(restart.join().unwrap()["restarted"], true);
    wait_for("the shell resumed", PATIENCE, || {
        (state(&inst, &shell) == "running").then_some(())
    });
    assert_ne!(inst.home().holder_processes().remove(0).pid, holder.pid);
    echo_works(&inst, &shell, "after");
}

#[test]
fn a_restart_keeps_the_launch_file_an_adopted_shell_still_needs() {
    // A resumed shell whose rc file has not run `zookeepr __resume` yet survives the restart with its program: its
    // launch file stays, while one of a terminal nobody runs any more goes.
    let (inst, cwd) = instance();
    let shell = new_terminal(&inst, &cwd, &[]);
    runs(&inst, &shell);
    let dir = inst.layout().state.join("resume");
    std::fs::create_dir_all(&dir).unwrap();
    let kept = dir.join(format!("{shell}-00aa.json"));
    let stale = dir.join("t_gone-00bb.json");
    std::fs::write(&kept, "{}").unwrap();
    std::fs::write(&stale, "{}").unwrap();
    let mut old = inst.daemon();
    assert_eq!(ok(&inst, &["core", "restart"])["restarted"], true);
    old.wait_exit(PATIENCE);
    assert!(!inst.daemon().same_process(&old));
    assert_eq!(state(&inst, &shell), "running");
    assert!(kept.exists(), "the adopted shell's launch file was swept");
    assert!(!stale.exists(), "an abandoned launch file was kept");
}

/// The kind `terminal list` tells for `t`.
fn kind(inst: &Instance, t: &str) -> Value {
    let list = ok(inst, &["terminal", "list"]);
    list.as_array().unwrap().iter().find(|x| x["id"] == t).unwrap()["kind"].clone()
}

#[test]
fn a_shell_that_came_back_for_a_command_is_still_a_shell_after_a_restart() {
    let (inst, cwd) = instance();
    let t = new_terminal(&inst, &cwd, &ticker());
    wait_ticks(&inst, &t, 1);
    ok(&inst, &["core", "restart"]);
    assert_eq!(kind(&inst, &t), "command", "one that runs on is the command");

    // Both gone, the command is lost, and its tab comes back as a shell.
    let holder = inst.home().holder_processes().remove(0);
    let mut daemon = inst.daemon();
    daemon.kill9();
    daemon.wait_exit(PATIENCE);
    assert!(procs::kill9(holder.pid, holder.stat.start));
    wait_for("the holder gone", PATIENCE, || {
        inst.home().holder_processes().is_empty().then_some(())
    });
    inst.start_daemon_direct();
    wait_for("the shell resumed", PATIENCE, || {
        (state(&inst, &t) == "running").then_some(())
    });
    assert_eq!(kind(&inst, &t), "shell");
    ok(&inst, &["core", "restart"]);
    assert_eq!(kind(&inst, &t), "shell", "an adopted shell is no command");
}

#[test]
fn a_holder_notices_its_killed_core() {
    // AC-CORE-56: a holder whose controller is gone and that runs nothing exits, so the loss must reach it (the
    // end of the connection when the core is killed) on every platform.
    let (inst, cwd) = instance();
    let shell = new_terminal(&inst, &cwd, &[]);
    runs(&inst, &shell);
    assert_eq!(ok(&inst, &["terminal", "close", &shell]), json!({"closed": true}));
    wait_for("the shell released", PATIENCE, || {
        holder_log(&inst).contains(" released").then_some(())
    });
    let holders = inst.home().holder_processes();
    assert_eq!(holders.len(), 1, "its controller keeps the idle holder: {holders:?}");
    let mut daemon = inst.daemon();
    daemon.kill9();
    daemon.wait_exit(PATIENCE);
    wait_for("the holder gone", PATIENCE, || {
        inst.home().holder_processes().is_empty().then_some(())
    });
    assert!(!inst.home().holder_records());
    assert!(
        holder_log(&inst).contains("controller 1 left (Crash)"),
        "{}",
        holder_log(&inst)
    );
}

/// A ticker in a new terminal of `inst`: its terminal, pid and start time.
fn held_ticker(inst: &Instance, cwd: &str) -> (String, u32, u64) {
    let t = new_terminal(inst, cwd, &ticker());
    let pid = ticker_pid(&wait_ticks(inst, &t, 1));
    let start = procs::start_time(pid).expect("the ticker runs");
    (t, pid, start)
}

/// Waits until the holder of `inst` and the program `pid` (started at `start`) are gone.
#[track_caller]
fn assert_holder_ends(inst: &Instance, pid: u32, start: u64) {
    wait_for("the holder gone", PATIENCE, || {
        inst.home().holder_processes().is_empty().then_some(())
    });
    wait_for("the ticker gone", PATIENCE, || {
        (!procs::alive(pid, start)).then_some(())
    });
    let log = holder_log(inst);
    assert!(log.contains("its record or socket is gone"), "{log}");
}

#[test]
fn a_holder_no_core_can_reach_ends_its_programs() {
    // AC-CORE-60: the core was killed, then the run dir (as with the whole home) is removed.
    let (inst, cwd) = instance();
    let (_, pid, start) = held_ticker(&inst, &cwd);
    let mut daemon = inst.daemon();
    daemon.kill9();
    daemon.wait_exit(PATIENCE);
    assert_eq!(
        inst.home().holder_processes().len(),
        1,
        "a reachable holder waits for the next core"
    );
    remove_tree(&inst.layout().run);
    assert_holder_ends(&inst, pid, start);
}

#[test]
fn a_holder_whose_run_dir_went_ends_when_its_core_leaves() {
    // AC-CORE-60: a connected core still runs the holder after the run dir went; its leave ends it.
    let (inst, cwd) = instance();
    let (_, pid, start) = held_ticker(&inst, &cwd);
    let mut daemon = inst.daemon();
    remove_tree(&inst.layout().run);
    assert_eq!(inst.home().holder_processes().len(), 1);
    daemon.kill9();
    daemon.wait_exit(PATIENCE);
    assert_holder_ends(&inst, pid, start);
}

/// How many inotify instances the holder of `inst` has.
#[cfg(target_os = "linux")]
fn watches(inst: &Instance) -> usize {
    let holder = inst.home().holder_processes().remove(0);
    let fds = std::fs::read_dir(format!("/proc/{}/fd", holder.pid)).unwrap().flatten();
    fds.filter_map(|fd| std::fs::read_link(fd.path()).ok())
        .filter(|target| target.to_string_lossy().contains("inotify"))
        .count()
}

#[cfg(target_os = "linux")]
#[test]
fn a_holder_watches_its_run_dir_only_between_cores() {
    // AC-CORE-60: a user has 128 inotify instances on many systems, and every program of his shares them.
    let (inst, cwd) = instance();
    let (_, pid, start) = held_ticker(&inst, &cwd);
    for _ in 0..2 {
        wait_for("no watch beside the core", PATIENCE, || {
            (watches(&inst) == 0).then_some(())
        });
        let mut daemon = inst.daemon();
        daemon.kill9();
        daemon.wait_exit(PATIENCE);
        wait_for("the watch", PATIENCE, || (watches(&inst) == 1).then_some(()));
        inst.start_daemon_direct();
    }
    let mut daemon = inst.daemon();
    daemon.kill9();
    daemon.wait_exit(PATIENCE);
    remove_tree(&inst.layout().run);
    assert_holder_ends(&inst, pid, start);
}

#[test]
fn a_dead_holder_loses_its_terminals_and_they_resume() {
    // AC-CORE-57: the holder dies under a running core.
    let (inst, cwd) = instance();
    let shell = new_terminal(&inst, &cwd, &[]);
    wait_for("the shell's holder", PATIENCE, || {
        (!inst.home().holder_processes().is_empty()).then_some(())
    });
    let old_holder: Vec<u32> = inst.home().holder_processes().iter().map(|p| p.pid).collect();
    inst.home().kill_holders();
    wait_for("the shell resumed in a new holder", PATIENCE, || {
        let holders = inst.home().holder_processes();
        (state(&inst, &shell) == "running" && holders.iter().any(|p| !old_holder.contains(&p.pid))).then_some(())
    });
    let log = inst.home().core_log();
    assert!(
        log.contains("PTY holder lost") && log.contains("terminals lost with their holder planned"),
        "{log}"
    );
    echo_works(&inst, &shell, "resumed");
}

#[test]
fn a_reboot_like_loss_resumes_at_the_next_start() {
    // AC-CORE-57: the core and its holder are both gone (a reboot, a crash of both).
    let (inst, cwd) = instance();
    let shell = new_terminal(&inst, &cwd, &[]);
    let mut daemon = inst.daemon();
    daemon.kill9_with_holders();
    daemon.wait_exit(PATIENCE);
    inst.start_daemon_direct();
    wait_for("the shell resumed", PATIENCE, || {
        (state(&inst, &shell) == "running").then_some(())
    });
    assert!(inst.home().core_log().contains("holder gone; forgetting its record"));
}

#[test]
fn core_stop_ends_held_terminals_even_without_a_core() {
    // AC-CORE-58.
    let (inst, cwd) = instance();
    let ticker_t = new_terminal(&inst, &cwd, &ticker());
    let pid = ticker_pid(&wait_ticks(&inst, &ticker_t, 1));
    let start = zookeepr_testkit::procs::start_time(pid).expect("the ticker runs");
    let mut daemon = inst.daemon();
    daemon.kill9();
    daemon.wait_exit(PATIENCE);
    let stopped = ok(&inst, &["core", "stop", "--no-resume"]);
    assert_eq!(stopped["stopped"], true);
    wait_for("the holder gone", PATIENCE, || {
        inst.home().holder_processes().is_empty().then_some(())
    });
    assert!(!inst.home().holder_records());
    wait_for("the ticker gone", PATIENCE, || {
        (!zookeepr_testkit::procs::alive(pid, start)).then_some(())
    });
    let rec = inst.workspace_json().unwrap()["terminals"][0]["state"].clone();
    assert_eq!(rec, json!({"type":"stopped","reason":"user"}));
}

/// A program that floods its terminal with numbered lines, forever.
fn flood() -> Vec<&'static str> {
    if cfg!(windows) {
        vec![
            "powershell.exe",
            "-NoProfile",
            "-Command",
            "$i = 0; while ($true) { $s = New-Object Text.StringBuilder; foreach ($n in 1..200) { $i++; [void]$s.Append(\"tick $i`n\") }; [Console]::Out.Write($s) }",
        ]
    } else {
        vec![
            "sh",
            "-c",
            "i=0; while :; do s=; n=0; while [ $n -lt 200 ]; do i=$((i+1)); n=$((n+1)); s=\"${s}tick $i\n\"; done; printf %s \"$s\"; done",
        ]
    }
}

/// Four floods and, once each has printed for a while, a ticker beside them.
fn flooded(inst: &Instance, cwd: &str) -> (Vec<String>, String) {
    let floods: Vec<String> = (0..4).map(|_| new_terminal(inst, cwd, &flood())).collect();
    for t in &floods {
        wait_ticks(inst, t, 2000);
    }
    let ticker_t = new_terminal(inst, cwd, &ticker());
    wait_ticks(inst, &ticker_t, 3);
    (floods, ticker_t)
}

/// The floods run on past what they had printed, each in its order; the ticker lost and repeated nothing.
#[track_caller]
fn assert_flooded(inst: &Instance, floods: &[String], printed: &[u64], ticker_t: &str) {
    for (t, printed) in floods.iter().zip(printed) {
        let screen = wait_ticks(inst, t, printed + 5000);
        let all = ticks(&screen);
        let (last, whole) = all.split_last().unwrap();
        for pair in whole.windows(2) {
            assert_eq!(pair[1], pair[0] + 1, "a gap or a repeat in the output: {whole:?}");
        }
        // The line it is printing just now may stop inside its number.
        let next = (whole.last().unwrap() + 1).to_string();
        assert!(next.starts_with(&last.to_string()), "{last} instead of {next}");
    }
    let last = *ticks(&text(inst, ticker_t)).last().unwrap();
    let screen = wait_ticks(inst, ticker_t, last + 3);
    assert_eq!(ticks(&screen)[0], 1, "{screen:?}");
    assert_consecutive(&screen);
}

fn last_ticks(inst: &Instance, floods: &[String]) -> Vec<u64> {
    // The last whole line: the one after it may stop inside its number.
    let last = |t: &String| ticks(&text(inst, t)).into_iter().rev().nth(1).unwrap();
    floods.iter().map(last).collect()
}

#[test]
fn floods_keep_their_order_across_a_restart_and_a_killed_core() {
    // AC-CORE-62.
    let (inst, cwd) = instance();
    let (mut floods, ticker_t) = flooded(&inst, &cwd);
    let printed = last_ticks(&inst, &floods);
    assert_flooded(&inst, &floods, &printed, &ticker_t);

    let printed = last_ticks(&inst, &floods);
    let mut old = inst.daemon();
    let restarted = ok(&inst, &["core", "restart"]);
    assert_eq!(restarted, json!({"restarted": true, "terminals": 5}));
    old.wait_exit(PATIENCE);
    let _ = inst.daemon();
    assert_flooded(&inst, &floods, &printed, &ticker_t);
    let log = inst.home().core_log();
    assert!(log.contains("state=Stored"), "the handover was not confirmed: {log}");

    let printed = last_ticks(&inst, &floods);
    let mut daemon = inst.daemon();
    daemon.kill9();
    daemon.wait_exit(PATIENCE);
    inst.start_daemon_direct();
    assert_flooded(&inst, &floods, &printed, &ticker_t);

    // One of them ends in the middle of its flood; the others and the holder go on.
    let ended = floods.remove(0);
    let printed = last_ticks(&inst, &floods);
    assert_eq!(
        ok(&inst, &["terminal", "close", &ended, "--force"]),
        json!({"closed": true})
    );
    assert_flooded(&inst, &floods, &printed, &ticker_t);
}

/// A program that never stops prints more than the holder keeps while no core runs: what stood there before is still there, and
/// so is what it printed last.
#[cfg(unix)]
#[test]
fn a_busy_program_keeps_its_scrollback_across_a_restart() {
    // AC-CORE-66.
    let (inst, cwd) = instance();
    let busy = "seq -f 'before %g' 300; yes '| busy |' | tr '\\n' '\\r'";
    let t = new_terminal(&inst, &cwd, &["sh", "-c", busy]);
    wait_for("the bar", PATIENCE, || {
        text(&inst, &t).contains("| busy |").then_some(())
    });
    let mut old = inst.daemon();
    ok(&inst, &["core", "restart"]);
    old.wait_exit(PATIENCE);
    let _ = inst.daemon();
    let screen = text(&inst, &t);
    for line in ["before 1\n", "before 300\n", "| busy |"] {
        assert!(screen.contains(line), "{line:?} in {screen}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn the_first_core_of_a_boot_starts_nothing_beside_a_running_program() {
    // AC-RESUME-13: what the boot ended is known at the start; what runs since is looked at as in every core.
    let inst = Instance::builder().boot_id("A").build();
    inst.start_daemon_direct();
    let dir = inst.path("src/w");
    inst.add_folder(&dir);
    let shell = new_terminal(&inst, &s(&dir), &[]);
    inst.simulate_reboot();
    inst.start_daemon_direct();
    wait_for("the shell of the boot before", PATIENCE, || {
        (state(&inst, &shell) == "running").then_some(())
    });

    let stubborn = "trap '' HUP; echo PID=$$; i=0; while :; do i=$((i+1)); echo tick $i; sleep 0.1; done";
    let t = new_terminal(&inst, &s(&dir), &["sh", "-c", stubborn]);
    let pid = ticker_pid(&wait_ticks(&inst, &t, 1));
    let start = procs::start_time(pid).expect("the program runs");
    inst.home().kill_holders();
    wait_for("the lost program judged", PATIENCE, || {
        let workspace = inst.workspace_json()?;
        let mut records = workspace["terminals"].as_array()?.iter();
        let record = records.find(|rec| rec["id"] == t.as_str())?;
        (record["state"] == json!({"type": "stopped", "reason": "still_running"})).then_some(())
    });
    assert!(procs::kill9(pid, start), "the program of the lost holder still ran");
}
