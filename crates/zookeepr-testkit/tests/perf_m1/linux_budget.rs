//! The Linux rows of M5.X5 beyond M1.X2 (`just perf-budget`): armed timers read from `/proc/<pid>/task/*/syscall`,
//! the cold first frame (`drop_caches` through `sudo -n`), the app's private memory with visible terminals (shown
//! through `terminal.new {focus:true}`, D44) and tray-only, the native product total, an unfocused window with usage
//! readings, the CLI round trip and the binary sizes.

use std::fs;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::time::{Duration, Instant, SystemTime};

use serde_json::json;
use zookeepr_testkit::{BlockHandle, Instance, Must, PATIENCE, TestApp, TestHome, emit, sh_quote, wait_for};

use super::budget::{
    MemRun, binary_rows, cli_rows, common_pending, focus_scene, fps_row, frame_rates, last_activation, memory_rows,
    redraw_ui_json, seed_usage, unfocused_rows,
};
use super::linux::{bridges_of, holds_open, launch_app, launch_app_without, memory, stop_app, switches};
use super::timers::{Allowed, Look, Timers, timer_row, watched_link};
use super::*;

// ---- armed timers ------------------------------------------------------------------------------------------------

/// One [`Look`] at `pid`: every thread's `syscall` line, and the fdinfo of each timerfd and epoll instance it holds.
fn look(pid: u32) -> Look {
    let tasks = fs::read_dir(format!("/proc/{pid}/task")).must(format!("list /proc/{pid}/task"));
    let threads = tasks
        .flatten()
        .filter_map(|t| {
            let name = fs::read_to_string(t.path().join("comm")).ok()?;
            let line = fs::read_to_string(t.path().join("syscall")).ok()?;
            Some((name.trim().to_owned(), line.trim().to_owned()))
        })
        .collect();
    let fds = fs::read_dir(format!("/proc/{pid}/fd"))
        .must(format!("list /proc/{pid}/fd"))
        .flatten()
        .filter_map(|f| {
            let link = fs::read_link(f.path()).ok()?;
            if !watched_link(&link.to_string_lossy()) {
                return None;
            }
            let fd: u64 = f.file_name().to_str()?.parse().ok()?;
            Some((fd, fs::read_to_string(format!("/proc/{pid}/fdinfo/{fd}")).ok()?))
        })
        .collect();
    Look { threads, fds }
}

/// AC-BUD-01's "once every event-coalescing deadline has drained": waits until each of `procs` has held no more than
/// it may (no timed wait, no armed timerfd but the focused window's minute tick) for 2 s, at most 6 min (the
/// daemon's longest coalescing deadline, the `usage.json` save debounce, is 5 min). Returns the seconds it waited.
pub(super) fn quiesce(procs: &[(u32, Allowed)]) -> f64 {
    let start = Instant::now();
    let mut quiet_since = Instant::now();
    while start.elapsed() < Duration::from_secs(360) {
        if procs
            .iter()
            .any(|&(pid, allowed)| !Timers::of(&[look(pid)]).within(allowed))
        {
            quiet_since = Instant::now();
        } else if quiet_since.elapsed() >= Duration::from_secs(2) {
            break;
        }
        window(Duration::from_millis(100));
    }
    start.elapsed().as_secs_f64()
}

/// AC-BUD-01 on the release processes: 10 looks 100 ms apart at each `(label, pid, allowed)`
/// (`timers::Timers`: timed waits and armed timerfds).
pub(super) fn timed_rows(procs: &[(&str, u32, Allowed)], scene: &str) -> Vec<Row> {
    let mut looks = vec![Vec::new(); procs.len()];
    for _ in 0..10 {
        for (i, &(_, pid, _)) in procs.iter().enumerate() {
            looks[i].push(look(pid));
        }
        window(Duration::from_millis(100));
    }
    procs
        .iter()
        .zip(looks)
        .map(|(&(label, _, allowed), l)| {
            timer_row(
                label,
                &Timers::of(&l),
                allowed,
                &format!(
                    "`/proc/<pid>/task/*/syscall` of every thread and `/proc/<pid>/fdinfo` of every timerfd, 10 looks \
                     100 ms apart after the idle windows; {scene}"
                ),
            )
        })
        .collect()
}

// ---- first frame, cold -------------------------------------------------------------------------------------------

/// Empties the page cache (`sync; echo 3 > /proc/sys/vm/drop_caches`) through a password-less `sudo`.
fn drop_caches() -> Result<(), String> {
    let out = Command::new("sudo")
        .args(["-n", "sh", "-c", "sync; echo 3 > /proc/sys/vm/drop_caches"])
        .output()
        .map_err(|e| format!("sudo: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
    }
}

/// The regular files `pid` maps (its binary, shared libraries, GPU drivers): what a cold launch reads from disk.
fn mapped_files(pid: u32) -> Vec<PathBuf> {
    let maps = fs::read_to_string(format!("/proc/{pid}/maps")).must(format!("read /proc/{pid}/maps"));
    let mut files: Vec<PathBuf> = maps
        .lines()
        .filter_map(|l| l.split_whitespace().nth(5))
        .filter(|p| p.starts_with('/'))
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .collect();
    files.sort();
    files.dedup();
    files
}

/// Drops `files` from the page cache (`POSIX_FADV_DONTNEED`): an unprivileged cold start for them. Pages another
/// running process maps stay.
fn evict(files: &[PathBuf]) {
    use rustix::fs::{Advice, fadvise};
    for file in files {
        if let Ok(f) = fs::File::open(file) {
            let _ = fadvise(&f, 0, None, Advice::DontNeed);
        }
    }
}

/// AC-BUD-04 cold: each launch right after the page cache was dropped (`drop_caches` through `sudo -n`, else the
/// app's mapped files evicted one by one); launch 0 (fresh home) is dropped, as warm.
fn first_frame_cold(k: &Knobs) -> Vec<Row> {
    let root = drop_caches();
    let inst = Instance::builder().test_name("perf_cold").build();
    let mut setup = TestApp::connect(&inst);
    for _ in 0..4 {
        setup.terminal(&["cat"], None);
    }
    setup.close(PATIENCE);
    let (mut frames, mut mains, mut files) = (Vec::new(), Vec::new(), Vec::new());
    for i in 0..=k.samples {
        match &root {
            Ok(()) => drop_caches().must("drop_caches"),
            Err(_) => evict(&files),
        }
        let spawned = SystemTime::now();
        let mut child = launch_app(&inst, &[]);
        let exited = || child.try_wait().ok().flatten().map(|s| s.to_string());
        let (frame, main) = first_frame_ms(&inst, exited, i, spawned);
        if i == 0 {
            files = mapped_files(child.id());
        } else {
            frames.push(frame);
            mains.extend(main);
        }
        stop_app(&inst, child);
        window(LAUNCH_GAP);
    }
    let (frames, mains) = (sorted(frames), sorted(mains));
    let how = match root {
        Ok(()) => "each launch right after `sync; echo 3 > /proc/sys/vm/drop_caches` (the distro's page cache; the WSL disk may still sit in the Windows file cache)".to_owned(),
        Err(why) => format!(
            "each launch right after the {} files the app maps (binary, libraries, GPU drivers) were evicted with `POSIX_FADV_DONTNEED`, pages other processes map excepted (`drop_caches` needs root: {why})",
            files.len()
        ),
    };
    let mut r = first_frame_row(
        "First frame after launch, cold (AC-BUD-04)",
        &frames,
        &mains,
        &format!("as the warm row; {how}"),
    );
    r.budget = "p95 < 1 s".to_owned();
    r.verdict = gate(percentile(&frames, 95) < 1000.0);
    vec![r]
}

// ---- the app with visible terminals ------------------------------------------------------------------------------

/// `terminal.new` of a terminal that fills the scrollback to its cap, prints `ZKFULL` and waits, in the home's
/// project; with `focus` the attached app is asked to show it (D44), which the reply confirms.
fn full_terminal(app: &mut TestApp, home: &TestHome, seed: u32, focus: bool) {
    let fakebin = home.path("fakebin");
    let line = format!(
        "PATH={}:\"$PATH\"; zk-emit --ansi-mix {FILL_BYTES} --seed {seed}; printf '\\r\\n\\033[0mZKFULL'; exec cat",
        sh_quote(fakebin.to_str().must("UTF-8"))
    );
    let made = app.ok(
        "terminal.new",
        json!({"argv": ["sh", "-c", line], "cwd": home.project(), "focus": focus, "cols": COLS, "rows": ROWS}),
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
    stop_app(&inst, child);
    let child = launch_app(&inst, &["--background"]);
    let pid = child.id();
    wait_for("the tray-only app's `core connect`", PATIENCE, || {
        bridges_of(pid).first().copied()
    });
    window(k.settle);
    let log = fs::read_to_string(inst.state().join("app.log")).unwrap_or_default();
    // Without a tray host the app opens its window (AC-PKG-20, D12): there is no tray-only state to measure.
    let background = if log.matches(FIRST_FRAME).count() > 1 {
        Err("`--background` opened a window: this session has no StatusNotifierItem host (WSLg has none)".to_owned())
    } else {
        Ok(memory(pid))
    };
    stop_app(&inst, child);
    setup.close(PATIENCE);
    MemRun {
        one,
        four,
        daemon: core,
        bridge: link,
        closed: None,
        background,
    }
}

// ---- an unfocused window with usage readings ---------------------------------------------------------------------

/// AC-BUD-03 (observed half): the app showing usage readings, its window unfocused by a second app's window, 4 quiet
/// terminals; wakeups over the idle windows and armed timers after them.
fn unfocused_usage(k: &Knobs) -> Vec<Row> {
    let inst = Instance::builder().test_name("perf_unfocused").build();
    let mut setup = seed_usage(&inst);
    for _ in 0..4 {
        setup.terminal(&["cat"], None);
    }
    setup.close(PATIENCE);
    let daemon = inst.daemon().pid;
    let mut child = launch_app(&inst, &[]);
    let pid = child.id();
    let bridge = app_up(&inst, &mut child, 0);
    // A second app, in its own home, opens its window last: the compositor focuses it.
    let thief = Instance::builder().test_name("perf_focus_thief").build();
    let mut other = launch_app(&thief, &[]);
    app_up(&thief, &mut other, 0);

    window(k.settle);
    let pids = [daemon, bridge, pid];
    let drained = quiesce(&pids.map(|p| (p, Allowed::Nothing)));
    settle_quiet(&pids, |ps| ps.iter().map(|&p| switches(p)).collect());
    let mut rates = vec![Vec::new(); pids.len()];
    for _ in 0..IDLE_WINDOWS {
        let before: Vec<u64> = pids.iter().map(|&p| switches(p)).collect();
        window(k.idle);
        for (i, &p) in pids.iter().enumerate() {
            rates[i].push(switches(p).saturating_sub(before[i]) as f64 / k.idle.as_secs_f64());
        }
    }
    let focus = last_activation(&inst);
    let mut rows = timed_rows(
        &[
            ("Daemon", daemon, Allowed::Nothing),
            ("Bridge `core connect`", bridge, Allowed::Nothing),
            ("App, unfocused, usage readings (AC-BUD-03)", pid, Allowed::Nothing),
        ],
        &format!("{}; timers drained {drained:.0} s after the settle", focus_scene(focus)),
    );
    stop_app(&thief, other);
    stop_app(&inst, child);
    rows.extend(unfocused_rows(&rates, focus, focus_scene(focus), k));
    rows
}

// ---- frame rates -------------------------------------------------------------------------------------------------

/// The renderer the shared objects mapped into the app name (`/proc/<pid>/maps`).
fn gpu_backend(files: &[String]) -> String {
    let has = |part: &str| {
        files
            .iter()
            .any(|f| f.rsplit('/').next().is_some_and(|n| n.contains(part)))
    };
    let found: Vec<&str> = [
        ("libvulkan_lvp", "lavapipe (llvmpipe Vulkan, CPU)"),
        ("libvulkan_dzn", "Dozen (Vulkan on D3D12)"),
        ("libvulkan_radeon", "RADV (AMD Vulkan)"),
        ("libvulkan_intel", "ANV (Intel Vulkan)"),
        ("libnvidia-glcore", "NVIDIA"),
        ("libEGL_mesa", "Mesa EGL (GL)"),
        ("swrast_dri", "llvmpipe GL (CPU)"),
    ]
    .into_iter()
    .filter(|(part, _)| has(part))
    .map(|(_, name)| name)
    .collect();
    if found.is_empty() {
        "unknown (no GPU driver library mapped)".to_owned()
    } else {
        found.join(", ")
    }
}

fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .must("clock")
        .as_secs_f64()
        * 1000.0
}

/// A terminal shown in the app (`terminal.new {focus:true}`) that runs `then` once its gate is released; returns its
/// id and the gate, which its `zk-test-block` holds open.
fn shown_gated(app: &mut TestApp, home: &TestHome, then: &str) -> (String, BlockHandle) {
    let gate = BlockHandle::new(home);
    let fakebin = home.path("fakebin");
    let line = format!(
        "PATH={}:\"$PATH\"; zk-test-block {} || exit 97; {then}",
        sh_quote(fakebin.to_str().must("UTF-8")),
        sh_quote(&gate.arg())
    );
    let made = app.ok(
        "terminal.new",
        json!({"argv": ["sh", "-c", line], "cwd": home.project(), "focus": true}),
    );
    assert_eq!(made["focused"], json!(true), "terminal.new focus:true: {made}");
    let id = made["id"].as_str().must("terminal.new id").to_owned();
    wait_for(&format!("zk-test-block of {id} to open its gate"), PATIENCE, || {
        holds_open(gate.path()).then_some(())
    });
    (id, gate)
}

/// The full-screen redraw: every cell rewritten in a new glyph and colour each pass, as fast as the terminal takes it.
const REDRAW: &str = r#"set -- $(stty size); echo "$2x$1" > "$ZK_GRID"; exec awk -v r="$1" -v c="$2" 'BEGIN {
  for (f = 0; ; f++) { s = "\033[H"; for (y = 0; y < r; y++) { ch = sprintf("%c", 33 + (f + y) % 90); l = "";
    for (x = 0; x < c; x++) l = l ch; s = s sprintf("\033[3%dm%s", (f + y) % 8, l); if (y < r - 1) s = s "\r\n" }
    printf "%s", s; fflush() } }'"#;

/// AC-BUD-15 on one display path, and on the default one AC-BUD-12's UI frame rate while `cat` runs: the window
/// sized for a 200×60 grid (`ui.json`), the frame trace read back from `app.log`.
fn frame_rows(k: &Knobs, label: &str, unset: &[&str], with_cat: bool) -> Vec<Row> {
    let inst = Instance::builder().test_name("perf_frames").build();
    fs::create_dir_all(inst.state()).must("create the state dir");
    fs::write(inst.state().join("ui.json"), redraw_ui_json()).must("write ui.json");
    let mut setup = TestApp::connect(&inst);
    let mut child = launch_app_without(&inst, &[], unset, &[]);
    let pid = child.id();
    app_up(&inst, &mut child, 0);
    let maps: Vec<String> = mapped_files(pid).iter().map(|p| p.display().to_string()).collect();
    let backend = gpu_backend(&maps);
    let log = || fs::read_to_string(inst.state().join("app.log")).unwrap_or_default();

    let grid_file = inst.path("test/grid");
    let script = format!(
        "ZK_GRID={}; export ZK_GRID; {REDRAW}",
        sh_quote(grid_file.to_str().must("UTF-8"))
    );
    let (id, gate) = shown_gated(&mut setup, &inst, &script);
    window(k.settle.min(Duration::from_secs(5)));
    gate.release();
    let start = now_ms();
    window(Duration::from_secs(11));
    let end = now_ms();
    setup.ok("terminal.close", json!({"id": id}));
    let grid = fs::read_to_string(&grid_file).unwrap_or_else(|_| "?".to_owned());
    let mut rows = vec![
        row(
            &format!("GPU backend, {label}"),
            "record",
            backend.clone(),
            Verdict::Record,
            "the Vulkan/GL driver libraries mapped into the app (`/proc/<pid>/maps`)",
        ),
        fps_row(
            &format!("Full redraw, {} grid, {label}: {backend} (AC-BUD-15)", grid.trim()),
            &frame_rates(&log(), start + 1000.0, end),
            30.0,
            "every cell rewritten each pass (awk) in the visible tab, 10 s after a 1 s warm-up; the terminal's paint windows (`zookeepr::perf::frames`)",
        ),
    ];
    if with_cat {
        let file = inst.path("test/cat-100mb.ansi");
        fs::write(&file, emit::ansi_mix(CAT_BYTES, 100)).must("write the 100 MB fixture");
        let f = sh_quote(file.to_str().must("UTF-8"));
        let (id, gate) = shown_gated(
            &mut setup,
            &inst,
            &format!("cat {f} {f} {f}; printf '\\r\\n\\033[0mZKDONE'; exec cat"),
        );
        window(k.settle.min(Duration::from_secs(5)));
        gate.release();
        let start = now_ms();
        wait_screen(&mut setup, &id, "ZKDONE");
        let end = now_ms();
        let mbs = 3.0 * CAT_BYTES as f64 / 1e6 / ((end - start) / 1000.0);
        rows.push(fps_row(
            &format!("UI frame rate while `cat` 3 × 100 MB runs in the visible tab, {label} (AC-BUD-12)"),
            &frame_rates(&log(), start, end + 1000.0),
            30.0,
            &format!("the terminal's paint windows (`zookeepr::perf::frames`) from the gate release to `ZKDONE`; {mbs:.0} MB/s through the app"),
        ));
    }
    stop_app(&inst, child);
    setup.close(PATIENCE);
    rows
}

// ---- the report --------------------------------------------------------------------------------------------------

/// The Linux rows `just perf-budget` adds to the M1.X2 ones.
pub(super) fn rows(k: &Knobs) -> Vec<Row> {
    let mut rows = guarded("First frame, cold (AC-BUD-04)", || first_frame_cold(k));
    rows.extend(guarded(
        "App memory (AC-BUD-05, AC-BUD-06, AC-BUD-07, AC-BUD-10)",
        || {
            let runs: Vec<MemRun> = (0..k.runs).map(|_| app_memory_run(k)).collect();
            memory_rows(&runs, k, "RssAnon", "VmRSS")
        },
    ));
    rows.extend(guarded("Unfocused usage readings (AC-BUD-02, AC-BUD-03)", || {
        unfocused_usage(k)
    }));
    rows.extend(guarded("Frame rates, Wayland (AC-BUD-12, AC-BUD-15)", || {
        frame_rows(k, "WSLg Wayland", &[], true)
    }));
    rows.extend(guarded("Frame rates, X11 (AC-BUD-15)", || {
        frame_rows(k, "X11 (XWayland)", &["WAYLAND_DISPLAY"], false)
    }));
    rows.extend(guarded("CLI round trip (AC-BUD-14, AC-BUD-23)", || cli_rows(5.0)));
    rows.extend(binary_rows(&[("zookeepr", true)]));
    rows
}

/// Linux rows no run here measures.
pub(super) fn pending() -> Vec<Row> {
    let mut rows = common_pending();
    rows.extend([
        row(
            "WSL rows: keeper memory and wakeups, attach paint over `wsl.exe`, product total with a WSL env (AC-BUD-09, AC-BUD-10, AC-BUD-11)",
            "PLAN",
            "measured by the Windows report (the keeper and `wsl.exe` exist only there)".to_owned(),
            Verdict::Record,
            "`just perf-budget` on Windows with a throwaway distro",
        ),
        row(
            "Full redraw on llvmpipe GL (`LIBGL_ALWAYS_SOFTWARE=1`) (AC-BUD-15)",
            "≥ 30 fps p5",
            "not measured: this distro has no libEGL, so the app cannot take the GL path; the lavapipe rows above are the same LLVM rasterizer through Vulkan".to_owned(),
            Verdict::Pending,
            "install mesa-libEGL (or `EGL_DIR`, b-gpui.md §4.5) and rerun; the M0 S3 spike measured 58.6 fps p5 on llvmpipe GL",
        ),
    ]);
    rows
}

#[test]
fn the_backend_is_named_by_the_mapped_driver() {
    let maps = |names: &[&str]| -> Vec<String> { names.iter().map(|n| format!("/usr/lib64/{n}")).collect() };
    assert_eq!(
        gpu_backend(&maps(&["libc.so.6", "libvulkan_lvp.so"])),
        "lavapipe (llvmpipe Vulkan, CPU)"
    );
    assert_eq!(
        gpu_backend(&maps(&["libvulkan_dzn.so", "libvulkan_lvp.so"])),
        "lavapipe (llvmpipe Vulkan, CPU), Dozen (Vulkan on D3D12)"
    );
    assert_eq!(
        gpu_backend(&maps(&["libc.so.6"])),
        "unknown (no GPU driver library mapped)"
    );
    assert_eq!(
        gpu_backend(&["/opt/libvulkan_lvp/x.so".to_owned()]),
        "unknown (no GPU driver library mapped)"
    );
}
