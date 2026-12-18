//! The Linux half of M1.X2: `/proc` counters, a bare PTY for the `cat` ceiling, the app under WSLg or a native
//! session. Written between the Linux markers of `docs/perf.md`.

use std::fs;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

use serde_json::json;
use zookeepr_testkit::{
    BlockHandle, Instance, Must, PATIENCE, TestApp, TestHome, bin_dir, emit, procs, sh_quote, wait_for,
};

use super::timers::Allowed;
use super::*;

const BEGIN: &str = "<!-- perf:linux:begin (written by `just perf`; edit outside the markers) -->";
const END: &str = "<!-- perf:linux:end -->";
/// What the app needs from the session to open a window and reach the tray host.
const SESSION_VARS: [&str; 10] = [
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "XDG_RUNTIME_DIR",
    "XDG_SESSION_TYPE",
    "DBUS_SESSION_BUS_ADDRESS",
    "WSL_DISTRO_NAME",
    "LIBGL_ALWAYS_SOFTWARE",
    "VK_LOADER_DRIVERS_DISABLE",
    "VK_LOADER_DRIVERS_SELECT",
    "VK_ICD_FILENAMES",
];

// ---- /proc ------------------------------------------------------------------------------------------------------

/// A `/proc/<pid>/status` field in KiB.
fn status_kib(pid: u32, key: &str) -> u64 {
    let text = fs::read_to_string(format!("/proc/{pid}/status")).must(format!("read /proc/{pid}/status"));
    text.lines()
        .find_map(|l| l.strip_prefix(key)?.strip_prefix(':'))
        .and_then(|v| v.split_whitespace().next()?.parse().ok())
        .must(format!("{key} of /proc/{pid}/status"))
}

/// `RssAnon` and `VmRSS` in MB (10^6 bytes; `/proc` counts KiB).
pub(super) fn memory(pid: u32) -> (f64, f64) {
    let mb = |kib: u64| kib as f64 * 1024.0 / 1e6;
    (mb(status_kib(pid, "RssAnon")), mb(status_kib(pid, "VmRSS")))
}

/// Voluntary plus involuntary context switches summed over every thread of `pid`.
pub(super) fn switches(pid: u32) -> u64 {
    let tasks = fs::read_dir(format!("/proc/{pid}/task")).must(format!("list /proc/{pid}/task"));
    tasks
        .flatten()
        .filter_map(|t| fs::read_to_string(t.path().join("status")).ok())
        .flat_map(|s| {
            s.lines()
                .filter_map(|l| {
                    let v = l
                        .strip_prefix("voluntary_ctxt_switches:")
                        .or_else(|| l.strip_prefix("nonvoluntary_ctxt_switches:"))?;
                    v.trim().parse::<u64>().ok()
                })
                .collect::<Vec<_>>()
        })
        .sum()
}

// ---- terminals --------------------------------------------------------------------------------------------------

/// A terminal held at `zk-test-block` until the returned gate is released, sized 130×48 by a brief owner attach.
/// The release daemon reads no test bootstrap, so the helpers' `fakebin/` goes on `PATH` here.
fn gated(app: &mut TestApp, home: &TestHome, script: &str) -> (String, BlockHandle) {
    let gate = BlockHandle::new(home);
    let fakebin = home.path("fakebin");
    let line = format!(
        "PATH={}:\"$PATH\"; zk-test-block {} || exit 97; {script}",
        sh_quote(fakebin.to_str().must("UTF-8")),
        sh_quote(&gate.arg())
    );
    let id = app.terminal(&["sh", "-c", &line], None);
    let s = app.attach(&id, COLS, ROWS, true);
    app.until_painted(s);
    app.detach(s);
    // Released before `zk-test-block` opened the FIFO, the open would block forever: wait for that open.
    wait_for(&format!("zk-test-block of {id} to open its gate"), PATIENCE, || {
        holds_open(gate.path()).then_some(())
    });
    (id, gate)
}

/// Whether a process other than this one has `path` open.
pub(super) fn holds_open(path: &Path) -> bool {
    let me = std::process::id();
    fs::read_dir("/proc").into_iter().flatten().flatten().any(|e| {
        e.file_name()
            .to_str()
            .and_then(|n| n.parse::<u32>().ok())
            .is_some_and(|pid| pid != me)
            && fs::read_dir(e.path().join("fd"))
                .into_iter()
                .flatten()
                .flatten()
                .any(|fd| fs::read_link(fd.path()).is_ok_and(|p| p == path))
    })
}

// ---- the app ----------------------------------------------------------------------------------------------------

pub(super) fn launch_app(home: &TestHome, args: &[&str]) -> Child {
    launch_app_without(home, args, &[], &[])
}

/// [`launch_app`] without the session variables `unset` and with `set` added (a renderer or display choice).
pub(super) fn launch_app_without(home: &TestHome, args: &[&str], unset: &[&str], set: &[(&str, &str)]) -> Child {
    let exe = home.root().join("install").join("zookeepr-app");
    assert!(
        exe.is_file(),
        "{} is missing: `just perf` stages zookeepr-app",
        exe.display()
    );
    let stderr = fs::File::create(home.path(&format!("artifacts/app-{}.stderr", home.next_id()))).must("app stderr");
    // The kit's fake HOME has read-only `.config`/`.local` sentinels; a user's HOME is writable.
    let app_home = home.path("app-home");
    fs::create_dir_all(&app_home).must("create the app's HOME");
    let mut cmd = home.command(exe);
    cmd.args(args)
        .env("HOME", app_home)
        .env("ZOOKEEPR_LOG", super::budget::LOG_FILTER);
    for key in SESSION_VARS.iter().filter(|k| !unset.contains(k)) {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    cmd.envs(set.iter().copied());
    let child = cmd
        .stdout(Stdio::null())
        .stderr(stderr)
        .spawn()
        .must("spawn zookeepr-app");
    procs::own(child.id());
    child
}

/// SIGKILLs the app and waits until nothing holds its `app.lock` (the next launch must be the primary instance).
pub(super) fn stop_app(home: &TestHome, mut child: Child) {
    let _ = child.kill();
    let _ = child.wait();
    procs::disown(child.id());
    let lock = home.state().join("app.lock");
    wait_for("app.lock to be released", PATIENCE, || {
        (!holds_open(&lock)).then_some(())
    });
}

/// The app's `core connect` children.
pub(super) fn bridges_of(app: u32) -> Vec<u32> {
    fs::read_dir("/proc")
        .must("list /proc")
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
        .filter(|&pid| procs::stat(pid).is_some_and(|s| s.ppid == app))
        .filter(|&pid| {
            fs::read(format!("/proc/{pid}/cmdline")).is_ok_and(|c| c.windows(13).any(|w| w == b"core\0connect\0"))
        })
        .collect()
}

// ---- measurements -----------------------------------------------------------------------------------------------

/// MB/s of `cat file` into a bare PTY drained by this process in 64 KiB reads: the kernel's ceiling, no parse.
fn pty_ceiling(file: &Path) -> f64 {
    use rustix::pty::{OpenptFlags, grantpt, ioctl_tiocgptpeer, openpt, unlockpt};
    use std::io::Read;
    let flags = OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC;
    let master = openpt(flags).must("openpt");
    grantpt(&master).must("grantpt");
    unlockpt(&master).must("unlockpt");
    let slave = fs::File::from(ioctl_tiocgptpeer(&master, flags).must("open the PTY peer"));
    let start = Instant::now();
    let mut child = Command::new("cat")
        .arg(file)
        .stdin(Stdio::null())
        .stdout(slave)
        .stderr(Stdio::null())
        .spawn()
        .must("spawn cat on a PTY");
    let mut master = fs::File::from(master);
    let mut buf = vec![0u8; 64 << 10];
    loop {
        match master.read(&mut buf) {
            Ok(0) => break,
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            // EIO: every slave descriptor is closed and the buffer is drained.
            Err(_) => break,
        }
    }
    let elapsed = start.elapsed();
    child.wait().must("wait for cat");
    CAT_BYTES as f64 / 1e6 / elapsed.as_secs_f64()
}

fn throughput() -> Vec<Row> {
    let inst = Instance::builder().test_name("perf_cat").build();
    let file = inst.path("test/cat-100mb.ansi");
    fs::write(&file, emit::ansi_mix(CAT_BYTES, 100)).must("write the 100 MB fixture");
    let cat = format!("exec cat {}", sh_quote(file.to_str().must("UTF-8")));
    let rate = |d: Duration| CAT_BYTES as f64 / 1e6 / d.as_secs_f64();
    let ceiling = sorted((0..CAT_RUNS).map(|_| pty_ceiling(&file)).collect());
    let mut app = TestApp::connect(&inst);
    app.subscribe();
    let (mut detached, mut visible) = (Vec::new(), Vec::new());
    for _ in 0..CAT_RUNS {
        let (id, gate) = gated(&mut app, &inst, &cat);
        let start = Instant::now();
        gate.release();
        app.until("the detached cat to exit", |a| exited(a, &id));
        detached.push(rate(start.elapsed()));
        app.ok("terminal.close", json!({"id": id}));

        let (id, gate) = gated(&mut app, &inst, &cat);
        let s = app.attach(&id, COLS, ROWS, true);
        app.until_painted(s);
        let start = Instant::now();
        gate.release();
        app.until("the visible cat to end", |a| a.mirror(s).closed.is_some());
        visible.push(rate(start.elapsed()));
        app.mirrors.remove(&s);
        app.ok("terminal.close", json!({"id": id}));
    }
    let (detached, visible) = (sorted(detached), sorted(visible));
    let show = show_rates;
    let share = detached[CAT_RUNS / 2] / ceiling[CAT_RUNS / 2];
    vec![
        row(
            "`cat` 100 MB, daemon parse, detached (AC-BUD-12)",
            "≥ 75 % of the bare-PTY ceiling (100 MB/s reported for the reference CI machine)",
            format!("{}; {:.0} % of the ceiling", show(&detached), share * 100.0),
            gate(share >= CAT_SHARE),
            "gate release → the terminal's exit event (the reader drains before it); medians of the same run",
        ),
        row(
            "`cat` 100 MB into a bare PTY, no parse (this machine's ceiling)",
            "record",
            show(&ceiling),
            Verdict::Record,
            "the test process drains the master in 64 KiB reads; bounds every PTY row above",
        ),
        row(
            "`cat` 100 MB in a visible tab: daemon → bridge → mirror",
            "record",
            show(&visible),
            Verdict::Record,
            "owner attach with crediting; ends at `CLOSE`; the mirror parses in the test process",
        ),
    ]
}

fn attach_paint(k: &Knobs) -> Vec<Row> {
    let inst = Instance::builder().test_name("perf_attach").build();
    let mut app = TestApp::connect(&inst);
    let fill = format!("zk-emit --ansi-mix {FILL_BYTES} --seed 11; printf '\\r\\n\\033[0mZKFULL'; exec cat");
    let alt = "printf '\\033[?1049h'; zk-emit --ansi-mix 20000 --seed 12; printf '\\033[H\\033[0mZKALT'; exec cat";
    let mut measure = |script: &str, marker: &str| {
        let (id, gate) = gated(&mut app, &inst, script);
        gate.release();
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
    let (_, alt) = measure(alt, "ZKALT");
    vec![
        row(
            "Attach paint, full scrollback (the 10k-line row), native (AC-BUD-11)",
            "p95 < 50 ms",
            history,
            gate(p95 < 50.0),
            "`terminal.attach` sent → `PAINT_END` fed into the mirror; 12 MB of the seeded ANSI mix fill the scrollback",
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
        let script = format!(
            "zk-emit --ansi-mix {FILL_BYTES} --seed {}; printf '\\r\\n\\033[0mZKFULL'; exec cat",
            20 + n
        );
        let (id, gate) = gated(&mut app, &inst, &script);
        gate.release();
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
    let show = |(m, n): ((f64, f64), usize)| format!("{:.1} MB RssAnon ({:.1} MB VmRSS); max of {n} run(s)", m.0, m.1);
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
                "gated on RssAnon (private memory, D25a); libghostty `MEMORY_USAGE` is not exposed yet",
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

/// First frame (warm), then the idle scenario with the last app left running.
fn app_rows(k: &Knobs) -> Vec<Row> {
    let inst = Instance::builder().test_name("perf_app").build();
    let mut setup = TestApp::connect(&inst);
    for _ in 0..4 {
        setup.terminal(&["cat"], None);
    }
    setup.close(PATIENCE);
    let daemon = inst.daemon().pid;

    // Launch 0 is the cold-ish one (fresh home, first `ui.json`); PLAN's warm run is the second launch on.
    let (mut frames, mut mains) = (Vec::new(), Vec::new());
    let mut app = None;
    for i in 0..=k.samples {
        let spawned = SystemTime::now();
        let mut child = launch_app(&inst, &[]);
        let exited = || child.try_wait().ok().flatten().map(|s| s.to_string());
        let (frame, main) = first_frame_ms(&inst, exited, i, spawned);
        if i > 0 {
            frames.push(frame);
            mains.extend(main);
        }
        if i == k.samples {
            app = Some(child);
        } else {
            stop_app(&inst, child);
            window(LAUNCH_GAP);
        }
    }
    let (frames, mains) = (sorted(frames), sorted(mains));
    let child = app.must("the last app");
    let pid = child.id();
    let bridge = wait_for("the app's `core connect`", PATIENCE, || {
        bridges_of(pid).first().copied()
    });

    window(k.settle);
    // A focused window keeps the Agents minute tick (M5.U2); anything else holds no timer.
    let app_allowed = |focus: Option<bool>| {
        if focus == Some(true) {
            Allowed::MinuteTick
        } else {
            Allowed::Nothing
        }
    };
    let allowed = app_allowed(super::budget::last_activation(&inst));
    let drained =
        super::linux_budget::quiesce(&[(daemon, Allowed::Nothing), (bridge, Allowed::Nothing), (pid, allowed)]);
    settle_quiet(&[daemon, bridge, pid], |ps| ps.iter().map(|&p| switches(p)).collect());
    let pids = [daemon, bridge, pid];
    let mut rates = vec![Vec::new(); pids.len()];
    for _ in 0..IDLE_WINDOWS {
        let before: Vec<u64> = pids.iter().map(|&p| switches(p)).collect();
        window(k.idle);
        for (i, &p) in pids.iter().enumerate() {
            let delta = switches(p).saturating_sub(before[i]);
            rates[i].push(delta as f64 / k.idle.as_secs_f64());
        }
    }
    let app_mem = memory(pid);
    let focus = super::budget::last_activation(&inst);
    let scene = match focus {
        Some(true) => "window focused as the compositor left it (its last activation record: active=true)",
        Some(false) => "window unfocused as the compositor left it (its last activation record: active=false)",
        None => "no activation record: the window was never focused or unfocused",
    };
    let timed = super::linux_budget::timed_rows(
        &[
            ("Daemon", daemon, Allowed::Nothing),
            ("Bridge `core connect`", bridge, Allowed::Nothing),
            ("App", pid, app_allowed(focus)),
        ],
        &format!("{scene}; timers drained {drained:.0} s after the settle"),
    );
    stop_app(&inst, child);

    let mut rows = vec![first_frame_row(
        "First frame after launch, warm (AC-BUD-04)",
        &frames,
        &mains,
        "spawn → `zookeepr::perf: first frame presented` stamp in `app.log` (second next-frame callback); launches 3 s apart",
    )];
    rows.extend(idle_rows(
        &[("Daemon", 0.1), ("Bridge `core connect`", 0.1), ("App", 1.0)],
        &rates,
        k,
        &format!("voluntary + involuntary context switches over every thread; {scene}"),
    ));
    rows.push(row(
        "App private memory, window open, 4 quiet terminals",
        "record",
        format!("{:.1} MB RssAnon ({:.1} MB VmRSS)", app_mem.0, app_mem.1),
        Verdict::Record,
        "after the idle windows; no tab is driven from outside the app",
    ));
    rows.extend(timed);
    rows
}

fn machine(root: &Path) -> Vec<(&'static str, String)> {
    let read = |p: &str| fs::read_to_string(p).unwrap_or_default();
    let field = |text: &str, key: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(key))
            .map(|v| {
                v.trim_start_matches([' ', '\t', ':', '='])
                    .trim_matches('"')
                    .trim()
                    .to_owned()
            })
            .unwrap_or_else(|| "?".to_owned())
    };
    let mem_kib: f64 = field(&read("/proc/meminfo"), "MemTotal")
        .trim_end_matches(" kB")
        .parse()
        .unwrap_or(0.0);
    let var = |k: &str| std::env::var(k).unwrap_or_default();
    let threads = std::thread::available_parallelism().map_or(0, usize::from);
    vec![
        ("Date", utc_now()),
        ("Commit", commit(root)),
        (
            "Profile",
            std::env::var("ZOOKEEPR_PERF_PROFILE")
                .unwrap_or_else(|_| "P3 dev box (reference only; PLAN judges on P1)".to_owned()),
        ),
        (
            "CPU",
            format!("{} ({threads} threads)", field(&read("/proc/cpuinfo"), "model name")),
        ),
        ("RAM", format!("{:.1} GiB", mem_kib / 1024.0 / 1024.0)),
        (
            "OS",
            format!(
                "{} (kernel {})",
                field(&read("/etc/os-release"), "PRETTY_NAME"),
                read("/proc/sys/kernel/osrelease").trim()
            ),
        ),
        ("WSL distro", var("WSL_DISTRO_NAME")),
        (
            "Display",
            format!("WAYLAND_DISPLAY={} DISPLAY={}", var("WAYLAND_DISPLAY"), var("DISPLAY")),
        ),
        (
            "Build",
            std::env::var("ZOOKEEPR_PERF_BUILD").unwrap_or_else(|_| "unknown (run `just perf`)".to_owned()),
        ),
        ("Binaries", bin_dir().display().to_string()),
        (
            "Load average at start (1/5/15 min)",
            read("/proc/loadavg")
                .split_whitespace()
                .take(3)
                .collect::<Vec<_>>()
                .join(" / "),
        ),
    ]
}

#[test]
#[ignore = "perf: release binaries and minutes of wall time; run `just perf`"]
fn perf_m1_linux() {
    let k = Knobs::from_env();
    let facts = machine(&workspace_root());
    let mut rows = guarded("`cat` 100 MB (AC-BUD-12)", throughput);
    rows.extend(guarded("Attach paint (AC-BUD-11)", || attach_paint(&k)));
    rows.extend(guarded("Daemon and bridge memory (AC-BUD-08, AC-BUD-09)", || {
        daemon_memory(&k)
    }));
    rows.extend(guarded(
        "First frame and idle wakeups (AC-BUD-04, AC-BUD-02, AC-BUD-01)",
        || app_rows(&k),
    ));
    match k.report.clone() {
        Some(report) => {
            rows.extend(super::linux_budget::rows(&k));
            let pending = super::linux_budget::pending();
            super::budget::write_report(&report, "Linux", &facts, rows, pending, &k);
        }
        None => publish(BEGIN, END, &render("Linux", &facts, &rows, &k), &rows),
    }
}
