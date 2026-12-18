//! The Windows rows of M5.X5 beyond M1.X2 (`just perf-budget` on Windows): the app's private memory with visible
//! terminals (shown through `terminal.new {focus:true}`, D44), tray-only after `WM_CLOSE` and from `--background`
//! after PLAN's settle, an unfocused window with usage readings (checked against the foreground window), the CLI round
//! trip and the binary sizes.

use std::process::Child;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde_json::json;
use zookeepr_testkit::{Hold, Instance, Must, PATIENCE, TestApp, TestHome, sys_windows, wait_for};

use super::budget::{
    MemRun, binary_rows, cli_rows, common_pending, focus_scene, fps_row, frame_rates, last_activation, memory_rows,
    redraw_ui_json, seed_usage, unfocused_rows,
};
use super::windows::{
    CAT_LIMIT, GPUI_WINDOW, bridges_of, cmd_steps, launch_app, memory, path_str, sample, show_only, stop_app,
};
use super::*;

/// `terminal.new` of a terminal that fills the scrollback to its cap, prints `ZKFULL` and stays open, in the home's
/// project; with `focus` the attached app is asked to show it (D44), which the reply confirms.
fn full_terminal(app: &mut TestApp, home: &TestHome, seed: u32, focus: bool) {
    let emit = path_str(&home.helper("zk-emit"));
    let block = path_str(&home.helper("zk-test-block"));
    let line = format!("{emit} --ansi-mix {FILL_BYTES} --seed {seed} & {emit} --text \\r\\n\\e[0mZKFULL & {block}");
    let comspec = std::env::var("ComSpec").unwrap_or_else(|_| r"C:\Windows\System32\cmd.exe".to_owned());
    let made = app.ok(
        "terminal.new",
        json!({"argv": [comspec, "/d", "/c", line], "cwd": home.project(), "focus": focus,
               "cols": COLS, "rows": ROWS}),
    );
    assert_eq!(made["focused"], json!(focus), "terminal.new focus:{focus}: {made}");
    let id = made["id"].as_str().must("terminal.new id").to_owned();
    wait_screen(app, &id, "ZKFULL");
}

/// Waits for the first frame of the app's launch `nth` and its `core connect`; returns the bridge.
fn app_up(home: &TestHome, child: &mut Child, nth: usize) -> u32 {
    let spawned = SystemTime::now();
    let exited = || child.try_wait().ok().flatten().map(|s| s.to_string());
    first_frame_ms(home, exited, nth, spawned);
    let pid = child.id();
    wait_for("the app's `core connect`", PATIENCE, || {
        bridges_of(pid).first().copied()
    })
}

fn app_memory_run(k: &Knobs) -> MemRun {
    let inst = Instance::builder().test_name("perf_app_mem").build();
    show_only(&inst, None);
    let mut setup = TestApp::connect(&inst);
    let daemon = inst.daemon().pid;
    let mut child = launch_app(&inst, &[]);
    let pid = child.id();
    let bridge = app_up(&inst, &mut child, 0);
    full_terminal(&mut setup, &inst, 31, true);
    window(k.settle);
    let one = memory(pid);
    full_terminal(&mut setup, &inst, 32, true);
    full_terminal(&mut setup, &inst, 33, true);
    full_terminal(&mut setup, &inst, 34, false);
    window(k.settle);
    let (four, core, link) = (memory(pid), memory(daemon), memory(bridge));
    assert!(
        sys_windows::close_windows(pid, GPUI_WINDOW) > 0,
        "the app has no visible window to close"
    );
    wait_for("the window to close", PATIENCE, || {
        sys_windows::top_windows(pid, GPUI_WINDOW).is_empty().then_some(())
    });
    window(k.settle);
    assert!(
        child.try_wait().ok().flatten().is_none(),
        "the app exited when its window closed; with a tray host it stays (D12)"
    );
    let closed = memory(pid);
    stop_app(child);
    let child = launch_app(&inst, &["--background"]);
    let pid = child.id();
    wait_for("the tray-only app's `core connect`", PATIENCE, || {
        bridges_of(pid).first().copied()
    });
    window(k.settle);
    assert!(
        sys_windows::top_windows(pid, GPUI_WINDOW).is_empty(),
        "`--background` opened a window"
    );
    let background = Ok(memory(pid));
    stop_app(child);
    setup.close(PATIENCE);
    MemRun {
        one,
        four,
        daemon: core,
        bridge: link,
        closed: Some(closed),
        background,
    }
}

/// AC-BUD-03 (observed half): the app showing usage readings, its window not the foreground one (a second app's
/// window opens after it), 4 quiet terminals; wakeups of its own threads over the idle windows.
fn unfocused_usage(k: &Knobs) -> Vec<Row> {
    let inst = Instance::builder().test_name("perf_unfocused").build();
    show_only(&inst, None);
    let mut setup = seed_usage(&inst);
    let block = path_str(&inst.helper("zk-test-block"));
    for _ in 0..4 {
        setup.terminal(&[block.as_str()], None);
    }
    setup.close(PATIENCE);
    let daemon = inst.daemon().pid;
    let mut child = launch_app(&inst, &[]);
    let pid = child.id();
    let bridge = app_up(&inst, &mut child, 0);
    let thief = Instance::builder().test_name("perf_focus_thief").build();
    show_only(&thief, None);
    let mut other = launch_app(&thief, &[]);
    app_up(&thief, &mut other, 0);

    window(k.settle);
    let pids = [daemon, bridge, pid];
    settle_quiet(&pids, |ps| sample(ps).into_iter().map(|s| s.0).collect());
    let mut rates = vec![Vec::new(); pids.len()];
    let started = Instant::now();
    for _ in 0..IDLE_WINDOWS {
        let before = sample(&pids);
        window(k.idle);
        let now = sample(&pids);
        for (i, n) in now.iter().enumerate() {
            rates[i].push(n.0.saturating_sub(before[i].0) as f64 / k.idle.as_secs_f64());
        }
    }
    // The foreground window is what Windows focuses; the app's log is what GPUI saw.
    let foreground = sys_windows::foreground_pid();
    let focus = Some(foreground == Some(pid));
    let logged = last_activation(&inst);
    stop_app(other);
    stop_app(child);
    let scene = if focus == Some(false) {
        "window not the foreground one (a second app's window opened after it), usage readings with resets"
    } else {
        "the app's window was the FOREGROUND window: the scene did not hold"
    };
    let mut rows = unfocused_rows(&rates, focus, scene, k);
    rows.push(row(
        "App window focus during the unfocused idle windows (AC-BUD-03)",
        "not the foreground window",
        format!(
            "foreground window's process after {:.0} s: {} (app {pid}); the app's log: {}",
            started.elapsed().as_secs_f64(),
            foreground.map_or("none".to_owned(), |p| p.to_string()),
            focus_scene(logged)
        ),
        gate(focus == Some(false)),
        "`GetForegroundWindow` and the app's last `window activation` record",
    ));
    rows
}

fn now_ms() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).must("clock").as_secs_f64() * 1000.0
}

/// AC-BUD-12's UI half: 3 × 100 MB of the seeded mix through the bundled ConPTY into the tab the app shows (the
/// window of the redraw rows, `ui.json`), the frame trace read back from `app.log`.
fn ui_fps_cat(k: &Knobs) -> Vec<Row> {
    let inst = Instance::builder().test_name("perf_frames").build();
    show_only(&inst, None);
    std::fs::create_dir_all(inst.state()).must("create the state dir");
    std::fs::write(inst.state().join("ui.json"), redraw_ui_json()).must("write ui.json");
    let mut setup = TestApp::connect(&inst);
    let mut child = launch_app(&inst, &[]);
    app_up(&inst, &mut child, 0);
    let mut hold = Hold::new(&inst);
    let steps: Vec<String> = (0..3)
        .map(|i| format!("--ansi-mix {CAT_BYTES} --seed {}", 100 + i))
        .chain(["--text \\r\\n\\e[0mZKDONE".to_owned()])
        .collect();
    let argv = cmd_steps(&inst, &hold.arg(), &steps);
    let made = setup.ok(
        "terminal.new",
        json!({"argv": argv, "cwd": inst.project(), "focus": true}),
    );
    assert_eq!(made["focused"], json!(true), "terminal.new focus:true: {made}");
    let id = made["id"].as_str().must("terminal.new id").to_owned();
    hold.wait_reached();
    window(k.settle.min(std::time::Duration::from_secs(5)));
    hold.release();
    let start = now_ms();
    wait_for("ZKDONE on the shown tab", CAT_LIMIT, || {
        let read = setup.read(&id, u32::from(ROWS));
        read["text"]
            .as_str()
            .is_some_and(|t| t.contains("ZKDONE"))
            .then_some(())
    });
    let end = now_ms();
    let log = std::fs::read_to_string(inst.state().join("app.log")).unwrap_or_default();
    stop_app(child);
    setup.close(PATIENCE);
    // `zk-emit` generates each 100 MB before writing it: the rate includes that.
    let mbs = 3.0 * CAT_BYTES as f64 / 1e6 / ((end - start) / 1000.0);
    vec![fps_row(
        "UI frame rate while `cat` 3 × 100 MB runs in the visible tab, bundled ConPTY (AC-BUD-12)",
        &frame_rates(&log, start, end + 1000.0),
        30.0,
        &format!(
            "the terminal's paint windows (`zookeepr::perf::frames`) from the hold release to `ZKDONE`; {mbs:.0} MB/s through the app, `zk-emit` generating each 100 MB first"
        ),
    )]
}

/// The Windows rows `just perf-budget` adds to the M1.X2 ones.
pub(super) fn rows(k: &Knobs) -> Vec<Row> {
    let mut rows = guarded("App memory (AC-BUD-05, AC-BUD-06, AC-BUD-07, AC-BUD-10)", || {
        let runs: Vec<MemRun> = (0..k.runs).map(|_| app_memory_run(k)).collect();
        memory_rows(&runs, k, "PrivateUsage", "working set")
    });
    rows.extend(guarded("Unfocused usage readings (AC-BUD-02, AC-BUD-03)", || {
        unfocused_usage(k)
    }));
    rows.extend(guarded("UI frame rate during `cat` (AC-BUD-12)", || ui_fps_cat(k)));
    rows.extend(guarded("CLI round trip (AC-BUD-14, AC-BUD-23)", || cli_rows(10.0)));
    rows.extend(binary_rows(&[("zookeepr.exe", false), ("linux/zookeepr", true)]));
    rows
}

/// Windows rows no run here measures.
pub(super) fn pending(wsl_ran: bool) -> Vec<Row> {
    let mut rows = common_pending();
    rows.extend([
        row(
            "First frame after launch, cold (AC-BUD-04)",
            "p95 < 1 s",
            "not measured: PLAN's Windows cold run is the first launch after a reboot, 30 times".to_owned(),
            Verdict::Pending,
            "manual: reboot, launch, read the `first frame presented` stamp; the user's PC is not rebooted by a run",
        ),
        row(
            "Full redraw 200×60 on WARP in a GPU-less Hyper-V VM (AC-BUD-15)",
            "≥ 30 fps p5",
            "not measured: needs the P2 VM (Hyper-V, no GPU-PV) and a frame-rate trace in the app".to_owned(),
            Verdict::Pending,
            "the M0 S3 spike measured the Linux P2 rows; the WARP VM run is MANUAL",
        ),
        row(
            "Daemon and bridge armed timers on Windows (AC-BUD-01)",
            "0",
            "not inspected: Windows has no `/proc/<pid>/task/*/syscall`; the timer code is the Linux build's (`core/timer.rs`), which the Linux report reads, and the WSL rows read the in-distro processes".to_owned(),
            Verdict::Record,
            "the observed idle wakeups above are the Windows evidence",
        ),
    ]);
    if !wsl_ran {
        rows.push(row(
            "WSL rows: keeper, attach paint over `wsl.exe`, product total (AC-BUD-09, AC-BUD-10, AC-BUD-11)",
            "PLAN",
            "not measured: `ZOOKEEPR_PERF_WSL_DISTRO` names no throwaway distro".to_owned(),
            Verdict::Fail,
            "import one (`wsl --import`) and set the variable",
        ));
    }
    rows
}
