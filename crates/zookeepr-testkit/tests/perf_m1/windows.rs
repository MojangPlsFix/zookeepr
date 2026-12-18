//! The Windows half of M1.X2: the bundled and the inbox ConPTY against a bare ConPTY ceiling, attach paint,
//! `PrivateUsage` of the daemon, the bridge and the app (window open and tray-only), first frame and idle wakeups
//! from `SystemProcessInformation`, and the same app rows on WARP when `ZOOKEEPR_PERF_WARP_APP` names a build that
//! renders on it. Written between the Windows markers of `docs/perf.md`.

use std::fs;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

use serde_json::json;
use zookeepr_testkit::sys_windows::{self, ProcCounters};
use zookeepr_testkit::{Hold, Instance, Must, PATIENCE, TestApp, TestHome, bin_dir, procs, wait_for};

use super::*;

const BEGIN: &str = "<!-- perf:windows:begin (written by `just perf` on Windows; edit outside the markers) -->";
const END: &str = "<!-- perf:windows:end -->";
/// D25a: the tray-only budget holds 12 s after the window closes.
const TRAY_SETTLE: Duration = Duration::from_secs(12);
/// The window class of a GPUI window on Windows.
pub(super) const GPUI_WINDOW: &str = "Zed::Window";
/// `cat` runs per ConPTY flavour: ConPTY's rate varies more between runs than a Linux PTY's.
const WIN_CAT_RUNS: usize = 5;
/// A 100 MB `cat` through ConPTY takes longer than [`PATIENCE`] on a slow console host.
pub(super) const CAT_LIMIT: Duration = Duration::from_secs(300);
/// D3D11 user-mode drivers by vendor: which one the app loaded names the adapter it renders on.
const DRIVERS: [(&str, &str); 5] = [
    ("nvwgf2umx.dll", "NVIDIA"),
    ("amdxx64.dll", "AMD"),
    ("atidxx64.dll", "AMD"),
    ("igd10iumd64.dll", "Intel"),
    ("igd12umd64.dll", "Intel"),
];

pub(super) fn mb(bytes: u64) -> f64 {
    bytes as f64 / 1e6
}

fn counters_of(all: &[ProcCounters], pid: u32) -> ProcCounters {
    all.iter()
        .find(|p| p.pid == pid)
        .cloned()
        .must(format!("process {pid} in the process table"))
}

/// `PrivateUsage` and the working set of `pid`, in MB.
pub(super) fn memory(pid: u32) -> (f64, f64) {
    let c = counters_of(&sys_windows::process_counters(), pid);
    (mb(c.private_bytes), mb(c.working_set))
}

pub(super) fn show_memory((private, ws): (f64, f64)) -> String {
    format!("{private:.1} MB PrivateUsage ({ws:.1} MB working set)")
}

/// Whether a thread starting in `module` belongs to a GPU user-mode driver (a vendor's D3D11 driver or WARP).
/// Their wakeups are recorded apart and not gated (2026-12-15, D25a): an NVIDIA driver thread wakes at about the
/// refresh rate for as long as a D3D11 device or a present involving the NVIDIA adapter exists.
fn driver_module(module: &str) -> bool {
    module == "d3d10warp.dll" || DRIVERS.iter().any(|(dll, _)| *dll == module)
}

/// Per process of `pids`, from one snapshot: the context switches of its own threads, its CPU time (100 ns), and
/// the context switches of GPU driver threads (by the module holding each thread's start address).
pub(super) fn sample(pids: &[u32]) -> Vec<(u64, u64, u64)> {
    let all = sys_windows::process_counters();
    pids.iter()
        .map(|&p| {
            let c = counters_of(&all, p);
            let tids: Vec<u32> = c.threads.iter().map(|t| t.0).collect();
            let driver: u64 = sys_windows::thread_start_modules(p, &tids)
                .iter()
                .zip(&c.threads)
                .filter(|(module, _)| module.as_deref().is_some_and(driver_module))
                .map(|(_, t)| t.1)
                .sum();
            (c.switches - driver, c.cpu_100ns, driver)
        })
        .collect()
}

pub(super) fn path_str(p: &Path) -> String {
    p.to_str().must("UTF-8 path").to_owned()
}

/// `zk-emit` writing `bytes` of the seeded ANSI mix, held before its first byte at `pipe` (generation done).
fn emitter(home: &TestHome, bytes: usize, seed: u32, pipe: &str) -> Vec<String> {
    let emit = path_str(&home.helper("zk-emit"));
    [
        emit.as_str(),
        "--ansi-mix",
        &bytes.to_string(),
        "--seed",
        &seed.to_string(),
    ]
    .into_iter()
    .chain(["--hold-at", "0", "--release", pipe])
    .map(str::to_owned)
    .collect()
}

/// `cmd.exe /d /c` running `steps` in order: a hold first (so a brief owner attach sizes the terminal before any
/// output), the steps, then `zk-test-block` with no pipe (the terminal stays open, silent).
pub(super) fn cmd_steps(home: &TestHome, pipe: &str, steps: &[String]) -> Vec<String> {
    let emit = path_str(&home.helper("zk-emit"));
    let block = path_str(&home.helper("zk-test-block"));
    let mut line = format!("{emit} --text \\e[0m --hold-at 0 --release {pipe}");
    for step in steps {
        line += &format!(" & {emit} {step}");
    }
    line += &format!(" & {block}");
    let comspec = std::env::var("ComSpec").unwrap_or_else(|_| r"C:\Windows\System32\cmd.exe".to_owned());
    vec![comspec, "/d".to_owned(), "/c".to_owned(), line]
}

/// A terminal running `argv(pipe)` held at a [`Hold`] until released, sized 130×48 by a brief owner attach; the
/// hold has been reached when this returns.
fn held(app: &mut TestApp, home: &TestHome, argv: impl FnOnce(&str) -> Vec<String>) -> (String, Hold) {
    let mut hold = Hold::new(home);
    let argv = argv(&hold.arg());
    let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
    let id = app.terminal(&refs, None);
    let s = app.attach(&id, COLS, ROWS, true);
    app.until_painted(s);
    app.detach(s);
    hold.wait_reached();
    (id, hold)
}

/// MB/s of the 100 MB emitter on a bare pseudoconsole (`conpty_dir` = the bundle, `None` = inbox) drained by this
/// process with no parse: the ceiling of every ConPTY row of that flavour.
fn conpty_ceiling(home: &TestHome, conpty_dir: Option<&Path>) -> f64 {
    let mut hold = Hold::new(home);
    let line = emitter(home, CAT_BYTES, 100, &hold.arg())
        .iter()
        .map(|a| format!("\"{a}\""))
        .collect::<Vec<_>>()
        .join(" ");
    let cols = i16::try_from(COLS).must("cols");
    let rows = i16::try_from(ROWS).must("rows");
    let (took, _) = sys_windows::conpty_drain(conpty_dir, &line, cols, rows, || {
        hold.wait_reached();
        hold.release();
    })
    .must("the bare ConPTY run");
    CAT_BYTES as f64 / 1e6 / took.as_secs_f64()
}

fn throughput() -> Vec<Row> {
    let rate = |d: Duration| CAT_BYTES as f64 / 1e6 / d.as_secs_f64();
    let mut rows = Vec::new();
    for (flavour, bundled) in [("bundled", true), ("inbox", false)] {
        let inst = Instance::builder().test_name(&format!("perf_cat_{flavour}")).build();
        if !bundled {
            // The daemon falls back to kernel32's ConPTY when no `conpty\` sits beside its executable (D20).
            fs::remove_dir_all(inst.root().join("install").join("conpty")).must("remove install\\conpty");
        }
        let bundle = bin_dir().join("conpty");
        let mut app = TestApp::connect(&inst);
        app.subscribe();
        let (mut ceiling, mut detached, mut visible) = (Vec::new(), Vec::new(), Vec::new());
        // Interleaved, so a ceiling and the daemon runs it bounds share the machine's state (ConPTY's rate swings
        // between runs on a busy desktop).
        for _ in 0..WIN_CAT_RUNS {
            ceiling.push(conpty_ceiling(&inst, bundled.then_some(bundle.as_path())));
            let (id, hold) = held(&mut app, &inst, |pipe| emitter(&inst, CAT_BYTES, 100, pipe));
            let start = Instant::now();
            hold.release();
            app.until_within("the detached cat to exit", CAT_LIMIT, |a| exited(a, &id));
            detached.push(rate(start.elapsed()));
            app.ok("terminal.close", json!({"id": id}));
            if !bundled {
                continue;
            }
            let (id, hold) = held(&mut app, &inst, |pipe| emitter(&inst, CAT_BYTES, 100, pipe));
            let s = app.attach(&id, COLS, ROWS, true);
            app.until_painted(s);
            let start = Instant::now();
            hold.release();
            app.until_within("the visible cat to end", CAT_LIMIT, |a| a.mirror(s).closed.is_some());
            visible.push(rate(start.elapsed()));
            app.mirrors.remove(&s);
            app.ok("terminal.close", json!({"id": id}));
        }
        let inbox_logged = inst.core_log().contains("using the inbox ConPTY");
        assert_eq!(
            inbox_logged, !bundled,
            "the {flavour} run's daemon must run on the {flavour} ConPTY (core.log)"
        );
        let (ceiling, detached) = (sorted(ceiling), sorted(detached));
        let share = detached[WIN_CAT_RUNS / 2] / ceiling[WIN_CAT_RUNS / 2];
        rows.push(row(
            &format!("`cat` 100 MB, daemon parse, detached, {flavour} ConPTY (AC-BUD-12)"),
            &format!("≥ 75 % of the bare {flavour} ConPTY ceiling"),
            format!("{}; {:.0} % of the ceiling", show_rates(&detached), share * 100.0),
            gate(share >= CAT_SHARE),
            "gate release → the terminal's exit event; `zk-emit` writes the seeded mix from memory as the `cat`",
        ));
        rows.push(row(
            &format!("`cat` 100 MB into a bare {flavour} ConPTY, no parse (this machine's ceiling)"),
            "record",
            show_rates(&ceiling),
            Verdict::Record,
            "this process hosts the pseudoconsole and drains its output pipe in 64 KiB reads; ends at the pipe's EOF",
        ));
        if bundled {
            rows.push(row(
                "`cat` 100 MB in a visible tab, bundled ConPTY: daemon → bridge → mirror",
                "record",
                show_rates(&sorted(visible)),
                Verdict::Record,
                "owner attach with crediting; ends at `CLOSE`; the mirror parses in the test process",
            ));
        }
    }
    rows
}

fn attach_paint(k: &Knobs) -> Vec<Row> {
    let inst = Instance::builder().test_name("perf_attach").build();
    let mut app = TestApp::connect(&inst);
    let fill = [
        format!("--ansi-mix {FILL_BYTES} --seed 11"),
        "--text \\r\\n\\e[0mZKFULL".to_owned(),
    ];
    let alt = [
        "--text \\e[?1049h".to_owned(),
        "--ansi-mix 20000 --seed 12".to_owned(),
        "--text \\e[H\\e[0mZKALT".to_owned(),
    ];
    let mut measure = |steps: &[String], marker: &str| {
        let (id, hold) = held(&mut app, &inst, |pipe| cmd_steps(&inst, pipe, steps));
        hold.release();
        wait_screen(&mut app, &id, marker);
        let (mut ms, mut lines, mut bytes) = (Vec::new(), 0, 0);
        for i in 0..k.samples {
            let start = Instant::now();
            let s = app.attach(&id, COLS, ROWS, false);
            app.until_painted(s);
            ms.push(start.elapsed().as_secs_f64() * 1000.0);
            if i == 0 {
                lines = app.mirror(s).text().lines().count();
                bytes = app.mirror(s).paint_bytes;
            }
            app.detach(s);
        }
        let ms = sorted(ms);
        let shown = show_latency(&ms, &format!("; {lines} lines, {} KiB painted", bytes / 1024));
        (percentile(&ms, 95), shown)
    };
    let (p95, history) = measure(&fill, "ZKFULL");
    let (_, alt) = measure(&alt, "ZKALT");
    vec![
        row(
            "Attach paint, full scrollback (the 10k-line row), native (AC-BUD-11)",
            "p95 < 50 ms",
            history,
            gate(p95 < 50.0),
            "`terminal.attach` sent → `PAINT_END` fed into the mirror; 12 MB of the seeded ANSI mix through ConPTY fill the scrollback",
        ),
        row(
            "Attach paint, alt-screen agent fixture",
            "record",
            alt,
            Verdict::Record,
            "a full alternate screen of the ANSI mix",
        ),
    ]
}

/// One run of the daemon rows: the daemon with 0, 1 and 4 terminals at full scrollback, then the bridge.
fn daemon_memory_run(k: &Knobs) -> (Vec<(f64, f64)>, (f64, f64)) {
    let inst = Instance::builder().test_name("perf_rss").build();
    let mut app = TestApp::connect(&inst);
    let daemon = inst.daemon().pid;
    window(k.settle);
    let mut taken = vec![memory(daemon)];
    for n in 0..4 {
        let steps = [
            format!("--ansi-mix {FILL_BYTES} --seed {}", 20 + n),
            "--text \\r\\n\\e[0mZKFULL".to_owned(),
        ];
        let (id, hold) = held(&mut app, &inst, |pipe| cmd_steps(&inst, pipe, &steps));
        hold.release();
        wait_screen(&mut app, &id, "ZKFULL");
        if n == 0 || n == 3 {
            window(k.settle);
            taken.push(memory(daemon));
        }
    }
    (taken, memory(app.pid()))
}

fn daemon_memory(k: &Knobs) -> Vec<Row> {
    let runs: Vec<_> = (0..k.runs).map(|_| daemon_memory_run(k)).collect();
    let show = |(m, n): ((f64, f64), usize)| format!("{}; max of {n} run(s)", show_memory(m));
    let col = |i: usize| max_run(&runs.iter().map(|r| r.0[i]).collect::<Vec<_>>());
    let bridge = max_run(&runs.iter().map(|r| r.1).collect::<Vec<_>>());
    let mut rows: Vec<Row> = [(0, 15.0), (1, 25.0), (4, 55.0)]
        .into_iter()
        .enumerate()
        .map(|(i, (n, limit))| {
            let m = col(i);
            row(
                &match n {
                    0 => "Daemon memory, no terminal (AC-BUD-08)".to_owned(),
                    1 => "Daemon memory, 1 terminal at full scrollback (AC-BUD-08)".to_owned(),
                    _ => format!("Daemon memory, {n} terminals at full scrollback (AC-BUD-08)"),
                },
                &format!("≤ {limit:.0} MB"),
                show(m),
                gate(m.0.0 <= limit),
                "gated on PrivateUsage (private memory, D25a); the per-terminal ConPTY hosts are their own processes",
            )
        })
        .collect();
    rows.push(row(
        "Bridge `core connect` memory (AC-BUD-09)",
        "≤ 5 MB",
        show(bridge),
        gate(bridge.0.0 <= 5.0),
        "after carrying the paints of the 4 terminals",
    ));
    rows
}

// ---- the app ----------------------------------------------------------------------------------------------------

pub(super) fn launch_app(home: &TestHome, args: &[&str]) -> Child {
    let exe = home.root().join("install").join("zookeepr-app.exe");
    assert!(
        exe.is_file(),
        "{} is missing: `just perf` stages zookeepr-app",
        exe.display()
    );
    let stderr = fs::File::create(home.path(&format!("artifacts/app-{}.stderr", home.next_id()))).must("app stderr");
    let child = home
        .command(exe)
        .args(args)
        .env("ZOOKEEPR_LOG", super::budget::LOG_FILTER)
        .stdout(Stdio::null())
        .stderr(stderr)
        .spawn()
        .must("spawn zookeepr-app");
    procs::own(child.id());
    child
}

/// The app's `core connect` children.
pub(super) fn bridges_of(app: u32) -> Vec<u32> {
    sys_windows::process_counters()
        .into_iter()
        .filter(|p| p.ppid == app && p.name.eq_ignore_ascii_case("zookeepr.exe"))
        .map(|p| p.pid)
        .collect()
}

/// Terminates the app and waits until its bridge is gone (the next launch must be the only app).
pub(super) fn stop_app(mut child: Child) {
    let pid = child.id();
    let _ = child.kill();
    let _ = child.wait();
    procs::disown(pid);
    wait_for("the app's `core connect` to end", PATIENCE, || {
        bridges_of(pid).is_empty().then_some(())
    });
}

/// Hides every registered WSL distro but `visible` in the instance's `config.toml` (`[environments] hidden`): the
/// native rows measure the native environment alone, and the app never deploys into the user's distros.
pub(super) fn show_only(home: &TestHome, visible: Option<&str>) {
    // UTF-8 whatever the caller's environment says (as the app asks, `wsl_sys`): decoding a user's `WSL_UTF8=1`
    // output as UTF-16 hid nothing, so the app retried deploying into a running distro (idle wakeups for ~20 s).
    // A WSL too old for `WSL_UTF8` still answers in UTF-16LE: its ASCII names survive dropping the NULs.
    let out = Command::new("wsl.exe")
        .args(["-l", "-q"])
        .env("WSL_UTF8", "1")
        .output()
        .map(|o| o.stdout)
        .unwrap_or_default();
    let ids: Vec<String> = String::from_utf8_lossy(&out)
        .replace('\0', "")
        .lines()
        .map(|l| l.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}' || c == '\u{fffd}'))
        .filter(|l| !l.is_empty() && Some(*l) != visible)
        .map(|d| format!("\"wsl:{d}\""))
        .collect();
    let dir = &home.layout().config;
    fs::create_dir_all(dir).must("create the config dir");
    fs::write(
        dir.join("config.toml"),
        format!("[environments]\nhidden = [{}]\n", ids.join(", ")),
    )
    .must("write config.toml");
}

/// Which D3D11 driver `pid` loaded: a vendor's user-mode driver, or WARP when only `d3d10warp.dll` is there.
fn adapter(pid: u32) -> String {
    let loaded = sys_windows::modules(pid);
    let vendors: Vec<String> = DRIVERS
        .iter()
        .filter(|(dll, _)| loaded.iter().any(|m| m == dll))
        .map(|(dll, vendor)| format!("{vendor} ({dll})"))
        .collect();
    match (vendors.is_empty(), loaded.iter().any(|m| m == "d3d10warp.dll")) {
        (false, _) => format!("hardware: {}", vendors.join(", ")),
        (true, true) => "WARP (d3d10warp.dll; no vendor D3D11 driver loaded)".to_owned(),
        (true, false) => "unknown (no D3D11 driver module found)".to_owned(),
    }
}

/// First frame (warm), the idle scenario, then the window's and the tray's private memory, for the app at `exe`
/// (the staged one when `None`); `label` names the renderer in the rows.
fn app_rows(k: &Knobs, exe: Option<&Path>, label: &str) -> Vec<Row> {
    let inst = Instance::builder().test_name("perf_app").build();
    if let Some(exe) = exe {
        let staged = inst.root().join("install").join("zookeepr-app.exe");
        let _ = fs::remove_file(&staged);
        fs::copy(exe, &staged).must(format!("copy {} into the install dir", exe.display()));
    }
    show_only(&inst, None);
    let mut setup = TestApp::connect(&inst);
    let block = path_str(&inst.helper("zk-test-block"));
    for _ in 0..4 {
        setup.terminal(&[block.as_str()], None);
    }
    setup.close(PATIENCE);
    let daemon = inst.daemon().pid;

    // Launch 0 is the cold-ish one (fresh home, first `ui.json`); PLAN's warm run is the second launch on.
    let (mut frames, mut mains, mut shown) = (Vec::new(), Vec::new(), Vec::new());
    let mut app = None;
    for i in 0..=k.samples {
        let spawned = Instant::now();
        let spawned_at = SystemTime::now();
        let mut child = launch_app(&inst, &[]);
        let pid = child.id();
        // The window is visible (black: class brush) before its GPU device exists (D25a, 2026-12-15).
        // `wait_for` polls too coarsely for this: check every ~1 ms.
        let visible = loop {
            if !sys_windows::top_windows(pid, GPUI_WINDOW).is_empty() {
                break spawned.elapsed().as_secs_f64() * 1000.0;
            }
            if let Ok(Some(status)) = child.try_wait() {
                panic!("zookeepr-app exited ({status}) before its window was visible");
            }
            assert!(
                spawned.elapsed() < PATIENCE,
                "timed out waiting for the app's window to be visible"
            );
            std::thread::sleep(Duration::from_millis(1));
        };
        let exited = || child.try_wait().ok().flatten().map(|s| s.to_string());
        let (frame, main) = first_frame_ms(&inst, exited, i, spawned_at);
        if i > 0 {
            frames.push(frame);
            mains.extend(main);
            shown.push(visible);
        }
        if i == k.samples {
            app = Some(child);
        } else {
            stop_app(child);
            window(LAUNCH_GAP);
        }
    }
    let (frames, mains, shown) = (sorted(frames), sorted(mains), sorted(shown));
    let mut child = app.must("the last app");
    let pid = child.id();
    let bridge = wait_for("the app's `core connect`", PATIENCE, || {
        bridges_of(pid).first().copied()
    });
    let renderer = adapter(pid);

    window(k.settle);
    let pids = [daemon, bridge, pid];
    settle_quiet(&pids, |ps| sample(ps).into_iter().map(|s| s.0).collect());
    let (mut rates, mut cpu) = (vec![Vec::new(); pids.len()], vec![0u64; pids.len()]);
    let mut driver_rates = Vec::new();
    for _ in 0..IDLE_WINDOWS {
        let before = sample(&pids);
        window(k.idle);
        let now = sample(&pids);
        for (i, n) in now.iter().enumerate() {
            rates[i].push(n.0.saturating_sub(before[i].0) as f64 / k.idle.as_secs_f64());
            cpu[i] += n.1.saturating_sub(before[i].1);
        }
        // The app is the last of `pids`; only it loads a GPU driver.
        let app = pids.len() - 1;
        driver_rates.push(now[app].2.saturating_sub(before[app].2) as f64 / k.idle.as_secs_f64());
    }
    let window_mem = memory(pid);

    assert!(
        sys_windows::close_windows(pid, GPUI_WINDOW) > 0,
        "the app has no visible window to close"
    );
    wait_for("the window to close", PATIENCE, || {
        sys_windows::top_windows(pid, GPUI_WINDOW).is_empty().then_some(())
    });
    window(TRAY_SETTLE);
    let after_close = match child.try_wait() {
        Ok(Some(status)) => Err(format!(
            "not measured: the app exited ({status}) when its window closed; with a tray host it must stay (D12)"
        )),
        _ => Ok(memory(pid)),
    };
    stop_app(child);
    let background = tray_only(&inst);

    let idle_s = k.idle.as_secs_f64() * IDLE_WINDOWS as f64;
    let cpu_ms = |i: usize| cpu[i] as f64 / 10_000.0 / idle_s;
    let mut rows = vec![
        row(
            &format!("D3D11 adapter{label}"),
            "record",
            renderer,
            Verdict::Record,
            "the D3D11 user-mode driver loaded in the app process (Toolhelp module list)",
        ),
        row(
            &format!("Window visible (black) after launch, warm{label}"),
            "record",
            format!(
                "p95 {:.0} ms, p50 {:.0} ms (n = {})",
                percentile(&shown, 95),
                percentile(&shown, 50),
                shown.len()
            ),
            Verdict::Record,
            "spawn → the GPUI window is visible (`IsWindowVisible`, polled every ~1 ms); painted with the black class brush before the GPU device exists",
        ),
        first_frame_row(
            &format!("First content frame after launch, warm{label} (AC-BUD-04)"),
            &frames,
            &mains,
            "spawn → `zookeepr::perf: first frame presented` stamp in `app.log` (second next-frame callback); launches 3 s apart",
        ),
    ];
    rows.extend(idle_rows(
        &[
            ("Daemon", 0.1),
            ("Bridge `core connect`", 0.1),
            (&format!("App{label}"), 1.0),
        ],
        &rates,
        k,
        "context switches over the process's own threads (`SystemProcessInformation`, the counter ETW's CSwitch events feed; GPU driver threads are the next row); the app window as Windows left it",
    ));
    let worst = driver_rates.iter().copied().fold(0.0, f64::max);
    let each: Vec<String> = driver_rates.iter().map(|x| format!("{x:.2}")).collect();
    rows.push(row(
        &format!("App GPU driver threads idle wakeups{label}"),
        "record",
        format!("max {worst:.2}/s ({} per {} s window)", each.join(" / "), k.idle.as_secs()),
        Verdict::Record,
        "threads whose start address is in a D3D11 user-mode driver (`nvwgf2umx.dll`, `amdxx64.dll`, `d3d10warp.dll` …): the driver's, not the app's, so not gated (D25a)",
    ));
    rows.push(row(
        &format!("Idle CPU, 4 quiet terminals{label}"),
        "record",
        format!(
            "daemon {:.2} ms/s, bridge {:.2} ms/s, app {:.2} ms/s",
            cpu_ms(0),
            cpu_ms(1),
            cpu_ms(2)
        ),
        Verdict::Record,
        "user + kernel time over the idle windows",
    ));
    rows.push(row(
        &format!("App private memory, window open, 4 quiet terminals{label} (D25a)"),
        "≤ 120 MB",
        show_memory(window_mem),
        gate(window_mem.0 <= 120.0),
        "after the idle windows; no tab is driven from outside the app",
    ));
    let tray_row = |metric: &str, mem: Result<(f64, f64), String>, note: &str| match mem {
        Ok(m) => row(metric, "≤ 40 MB", show_memory(m), gate(m.0 <= 40.0), note),
        Err(why) => row(metric, "≤ 40 MB", why, Verdict::Fail, note),
    };
    rows.push(tray_row(
        &format!("App private memory, tray-only after the window closed{label} (D25a, AC-BUD-05)"),
        after_close,
        "12 s after `WM_CLOSE` to the GPUI window (its close button)",
    ));
    rows.push(tray_row(
        &format!("App private memory, tray-only from `--background`{label} (D25a, AC-BUD-05)"),
        Ok(background.0),
        &format!(
            "12 s after a `--background` start (no window ever opened; the bridge is connected); D3D11 driver loaded: {}",
            background.1
        ),
    ));
    rows
}

/// `PrivateUsage` of an app started with `--background` (tray-only, no window), 12 s after its bridge connected,
/// and the D3D11 driver it loaded all the same.
fn tray_only(home: &TestHome) -> ((f64, f64), String) {
    let child = launch_app(home, &["--background"]);
    let pid = child.id();
    wait_for("the tray-only app's `core connect`", PATIENCE, || {
        bridges_of(pid).first().copied()
    });
    window(TRAY_SETTLE);
    assert!(
        sys_windows::top_windows(pid, GPUI_WINDOW).is_empty(),
        "`--background` opened a window"
    );
    let mem = (memory(pid), adapter(pid));
    stop_app(child);
    mem
}

// ---- the document -----------------------------------------------------------------------------------------------

/// Machine facts from one PowerShell run (CIM and the per-monitor DPI), `key=value` lines.
fn machine(root: &Path) -> Vec<(&'static str, String)> {
    const SCRIPT: &str = r#"$ErrorActionPreference = 'SilentlyContinue'
$c = Get-CimInstance Win32_Processor | Select-Object -First 1
"cpu=$($c.Name.Trim()) ($($c.NumberOfLogicalProcessors) threads)"
"load=$($c.LoadPercentage) %"
$o = Get-CimInstance Win32_OperatingSystem
"os=$($o.Caption) $($o.Version)"
"ram=$([math]::Round($o.TotalVisibleMemorySize / 1MB, 1)) GiB"
"gpu=$((Get-CimInstance Win32_VideoController | ForEach-Object { "$($_.Name) (driver $($_.DriverVersion))" }) -join '; ')"
Add-Type -TypeDefinition @"
using System; using System.Runtime.InteropServices; using System.Collections.Generic;
public static class ZkDpi {
  [DllImport("user32.dll")] static extern bool SetProcessDpiAwarenessContext(IntPtr v);
  delegate bool Each(IntPtr h, IntPtr dc, IntPtr r, IntPtr d);
  [DllImport("user32.dll")] static extern bool EnumDisplayMonitors(IntPtr dc, IntPtr clip, Each f, IntPtr d);
  [DllImport("shcore.dll")] static extern int GetDpiForMonitor(IntPtr h, int t, out uint x, out uint y);
  public static string All() { var o = new List<string>(); SetProcessDpiAwarenessContext(new IntPtr(-4));
    EnumDisplayMonitors(IntPtr.Zero, IntPtr.Zero, (h, a, b, c) => { uint x, y; GetDpiForMonitor(h, 0, out x, out y);
      o.Add((x * 100 / 96) + " %"); return true; }, IntPtr.Zero); return string.Join(", ", o); } }
"@
"dpi=$([ZkDpi]::All())"
"#;
    let script = workspace_target().join("perf").join("machine.ps1");
    fs::create_dir_all(script.parent().must("target/perf")).must("create target/perf");
    fs::write(&script, SCRIPT).must("write machine.ps1");
    let out = Command::new("powershell.exe")
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(&script)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let fact = |key: &str| {
        out.lines()
            .find_map(|l| l.trim_end().strip_prefix(key)?.strip_prefix('='))
            .unwrap_or("?")
            .to_owned()
    };
    vec![
        ("Date", utc_now()),
        ("Commit", commit(root)),
        (
            "Profile",
            std::env::var("ZOOKEEPR_PERF_PROFILE")
                .unwrap_or_else(|_| "P3 dev box (reference only; PLAN judges on P1)".to_owned()),
        ),
        ("CPU", fact("cpu")),
        ("RAM", fact("ram")),
        ("OS", fact("os")),
        ("GPUs", fact("gpu")),
        ("Monitor scale (per-monitor DPI)", fact("dpi")),
        (
            "Build",
            std::env::var("ZOOKEEPR_PERF_BUILD").unwrap_or_else(|_| "unknown (run `just perf`)".to_owned()),
        ),
        ("Binaries", bin_dir().display().to_string()),
        ("CPU load at start", fact("load")),
    ]
}

#[test]
#[ignore = "perf: release binaries and minutes of wall time; run `just perf` on Windows"]
fn perf_m1_windows() {
    let k = Knobs::from_env();
    let facts = machine(&workspace_root());
    let mut rows = guarded("`cat` 100 MB (AC-BUD-12)", throughput);
    rows.extend(guarded("Attach paint (AC-BUD-11)", || attach_paint(&k)));
    rows.extend(guarded("Daemon and bridge memory (AC-BUD-08, AC-BUD-09)", || {
        daemon_memory(&k)
    }));
    rows.extend(guarded(
        "First frame, idle and app memory (AC-BUD-04, AC-BUD-02, AC-BUD-05)",
        || app_rows(&k, None, ""),
    ));
    match std::env::var_os("ZOOKEEPR_PERF_WARP_APP").filter(|v| !v.is_empty()) {
        Some(warp) => rows.extend(guarded("WARP: first frame, idle and app memory", || {
            app_rows(&k, Some(Path::new(&warp)), " (WARP)")
        })),
        None => rows.push(row(
            "App rows on WARP",
            "—",
            "not run: `ZOOKEEPR_PERF_WARP_APP` is unset".to_owned(),
            Verdict::Record,
            "GPUI 0.3.0 has no WARP switch; see How the Windows rows are measured",
        )),
    }
    let distro = std::env::var("ZOOKEEPR_PERF_WSL_DISTRO").ok().filter(|v| !v.is_empty());
    match distro.as_deref() {
        Some(name) => rows.extend(guarded("WSL rows", || {
            super::wsl::rows(&k, &super::wsl::Distro::new(name))
        })),
        None => rows.push(row(
            "WSL rows",
            "—",
            "not run: `ZOOKEEPR_PERF_WSL_DISTRO` names no throwaway distro".to_owned(),
            Verdict::Record,
            "the run pipes a core into the distro and ends every `zookeepr` process in it",
        )),
    }
    match k.report.clone() {
        Some(report) => {
            rows.extend(super::windows_budget::rows(&k));
            let pending = super::windows_budget::pending(distro.is_some());
            super::budget::write_report(&report, "Windows", &facts, rows, pending, &k);
        }
        None => publish(BEGIN, END, &render("Windows", &facts, &rows, &k), &rows),
    }
}
