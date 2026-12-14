//! M1.X2, Linux half: the rows of PLAN §Performance budgets that exist by M1, measured on release binaries in
//! isolated `ZOOKEEPR_HOME`s (`just perf`). The results go into `docs/perf.md` between the Linux markers. Rows
//! over budget fail after the document has been written.
//!
//! `#[ignore]`, so normal suites never run it. Knobs: `ZOOKEEPR_TEST_BIN_DIR` (set by `just perf`),
//! `ZOOKEEPR_PERF_OUT` (default `docs/perf.md`), `ZOOKEEPR_PERF_IDLE_S` (each of the 3 idle windows, default 10),
//! `ZOOKEEPR_PERF_SETTLE_S` (settle before idle and memory reads, default 5), `ZOOKEEPR_PERF_SAMPLES` (latency
//! samples, default 30), `ZOOKEEPR_PERF_PROFILE` and `ZOOKEEPR_PERF_BUILD` (recorded as given).

#![cfg(target_os = "linux")]

use std::any::Any;
use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::json;
use zookeepr_proto::msg::{EventBody, RecordKind};
use zookeepr_testkit::{
    BlockHandle, Instance, Must, PATIENCE, TestApp, TestHome, bin_dir, emit, procs, sh_quote, wait_for,
    workspace_target,
};

/// PLAN's measurement content: a 130×48 terminal.
const COLS: u16 = 130;
const ROWS: u16 = 48;
/// The `cat` fixture: 100 MB (10^6 bytes per MB) of the seeded ANSI mix.
const CAT_BYTES: usize = 100_000_000;
const CAT_RUNS: usize = 3;
/// Bytes of ANSI mix that fill the scrollback (10 000 lines / 8 MiB, whichever binds first) at 130 columns.
const FILL_BYTES: usize = 12_000_000;
/// Idle windows per process (PLAN: 3 × 60 s).
const IDLE_WINDOWS: usize = 3;
const FIRST_FRAME: &str = "zookeepr::perf: first frame presented";
/// The app's first `app.log` record of a launch (`zookeepr-app <version> started`).
const STARTED: &str = "zookeepr_app: zookeepr-app ";
/// Between launches: right after the SIGKILL a relaunch took 1.5–3 s on WSLg, 3 s later 0.1–0.4 s (docs/perf.md).
const LAUNCH_GAP: Duration = Duration::from_secs(3);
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    Pass,
    Fail,
    /// Recorded, no budget of its own.
    Record,
    /// Not measured here; the note says why.
    NotRun,
}

struct Row {
    metric: String,
    budget: String,
    measured: String,
    verdict: Verdict,
    note: String,
}

fn row(metric: &str, budget: &str, measured: String, verdict: Verdict, note: &str) -> Row {
    Row {
        metric: metric.to_owned(),
        budget: budget.to_owned(),
        measured,
        verdict,
        note: note.to_owned(),
    }
}

fn gate(ok: bool) -> Verdict {
    if ok { Verdict::Pass } else { Verdict::Fail }
}

struct Knobs {
    idle: Duration,
    settle: Duration,
    samples: usize,
}

impl Knobs {
    fn from_env() -> Knobs {
        let num = |key: &str, default: u64| {
            std::env::var(key).ok().filter(|v| !v.is_empty()).map_or(default, |v| {
                v.parse().must(format!("{key}={v:?} is not a whole number"))
            })
        };
        Knobs {
            idle: Duration::from_secs(num("ZOOKEEPR_PERF_IDLE_S", 10)),
            settle: Duration::from_secs(num("ZOOKEEPR_PERF_SETTLE_S", 5)),
            samples: usize::try_from(num("ZOOKEEPR_PERF_SAMPLES", 30)).must("samples"),
        }
    }
}

// ---- pure helpers ------------------------------------------------------------------------------------------------

/// Nearest-rank percentile of ascending `sorted` (`p` in 0..=100).
fn percentile(sorted: &[f64], p: usize) -> f64 {
    let rank = (p * sorted.len()).div_ceil(100).max(1);
    sorted[rank - 1]
}

fn sorted(mut xs: Vec<f64>) -> Vec<f64> {
    xs.sort_by(f64::total_cmp);
    xs
}

/// Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's `days_from_civil`).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// `(year, month, day)` of days since 1970-01-01.
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// Milliseconds since the epoch of a log record's leading RFC 3339 UTC stamp (`2026-12-14T10:00:00.123456Z …`).
fn log_time_ms(line: &str) -> Option<f64> {
    let stamp = line.split_whitespace().next()?.strip_suffix('Z')?;
    let (date, time) = stamp.split_once('T')?;
    let mut ymd = date.splitn(3, '-').map(|p| p.parse::<i64>().ok());
    let (y, mo, d) = (ymd.next()??, ymd.next()??, ymd.next()??);
    let mut hms = time.splitn(3, ':');
    let h: i64 = hms.next()?.parse().ok()?;
    let mi: i64 = hms.next()?.parse().ok()?;
    let s: f64 = hms.next()?.parse().ok()?;
    let whole = (days_from_civil(y, mo, d) * 86_400 + h * 3_600 + mi * 60) as f64;
    Some((whole + s) * 1000.0)
}

/// `doc` with the text between the Linux markers replaced by `block`.
fn splice(doc: &str, block: &str) -> Result<String, String> {
    let start = doc.find(BEGIN).ok_or("no Linux begin marker")? + BEGIN.len();
    let end = doc[start..]
        .find(END)
        .ok_or("no Linux end marker after the begin marker")?
        + start;
    Ok(format!("{}\n{block}\n{}", &doc[..start], &doc[end..]))
}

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
fn memory(pid: u32) -> (f64, f64) {
    let mb = |kib: u64| kib as f64 * 1024.0 / 1e6;
    (mb(status_kib(pid, "RssAnon")), mb(status_kib(pid, "VmRSS")))
}

/// Voluntary plus involuntary context switches summed over every thread of `pid`.
fn switches(pid: u32) -> u64 {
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

/// A measurement window: the test process naps in ≤ 100 ms steps while the measured processes are left alone.
fn window(d: Duration) {
    let end = Instant::now() + d;
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        std::thread::sleep(left.min(Duration::from_millis(100)));
    }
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
fn holds_open(path: &Path) -> bool {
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

fn wait_screen(app: &mut TestApp, id: &str, marker: &str) {
    wait_for(&format!("{marker} on {id}'s screen"), PATIENCE, || {
        let read = app.read(id, u32::from(ROWS));
        read["text"].as_str().is_some_and(|t| t.contains(marker)).then_some(())
    });
}

fn exited(app: &TestApp, id: &str) -> bool {
    app.events.iter().rev().any(|e| {
        matches!(&e.body, EventBody::Upsert { kind: RecordKind::Terminal, value }
            if value["id"] == id && value["running"] == false)
    })
}

// ---- the app ----------------------------------------------------------------------------------------------------

fn launch_app(home: &TestHome) -> Child {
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
    cmd.env("HOME", app_home);
    for key in SESSION_VARS {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    let child = cmd
        .stdout(Stdio::null())
        .stderr(stderr)
        .spawn()
        .must("spawn zookeepr-app");
    procs::own(child.id());
    child
}

/// SIGKILLs the app and waits until nothing holds its `app.lock` (the next launch must be the primary instance).
fn stop_app(home: &TestHome, mut child: Child) {
    let _ = child.kill();
    let _ = child.wait();
    procs::disown(child.id());
    let lock = home.state().join("app.lock");
    wait_for("app.lock to be released", PATIENCE, || {
        (!holds_open(&lock)).then_some(())
    });
}

/// Milliseconds from `spawned` to the `before`-th (0-based) first-frame record of `app.log`, and to the matching
/// `started` record (the app's `main` after exec, linking and the WSL re-exec) when the log has it.
fn first_frame_ms(home: &TestHome, child: &mut Child, before: usize, spawned: SystemTime) -> (f64, Option<f64>) {
    let log = home.state().join("app.log");
    let what = format!(
        "`{FIRST_FRAME}` in {} (the app logger and the first-frame trace of M1)",
        log.display()
    );
    let line = wait_for(&what, PATIENCE, || {
        if let Ok(Some(status)) = child.try_wait() {
            panic!("zookeepr-app exited ({status}) before its first frame");
        }
        let text = fs::read_to_string(&log).ok()?;
        let frame = text.lines().filter(|l| l.contains(FIRST_FRAME)).nth(before)?;
        let main = text
            .lines()
            .filter(|l| l.contains(STARTED) && l.ends_with(" started"))
            .nth(before);
        Some((frame.to_owned(), main.map(str::to_owned)))
    });
    let t0 = spawned.duration_since(UNIX_EPOCH).must("clock").as_secs_f64() * 1000.0;
    let at = log_time_ms(&line.0).must(format!("no RFC 3339 stamp in {:?}", line.0));
    (at - t0, line.1.as_deref().and_then(log_time_ms).map(|main| main - t0))
}

/// The app's `core connect` children.
fn bridges_of(app: u32) -> Vec<u32> {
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
    let show = |xs: &[f64]| {
        format!(
            "median {:.0} MB/s (min {:.0}, max {:.0}; n = {CAT_RUNS})",
            xs[CAT_RUNS / 2],
            xs[0],
            xs[CAT_RUNS - 1]
        )
    };
    vec![
        row(
            "`cat` 100 MB, daemon parse, detached (AC-BUD-12)",
            "≥ 100 MB/s Linux",
            show(&detached),
            gate(detached[CAT_RUNS / 2] >= 100.0),
            "gate release → the terminal's exit event (the reader drains before it); includes the kernel PTY",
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
        row(
            "UI frame rate during `cat`",
            "≥ 30 fps",
            "—".to_owned(),
            Verdict::NotRun,
            "the app has no frame-rate trace yet",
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
        let shown = format!(
            "p95 {:.1} ms, p50 {:.1} ms (n = {}; {lines} lines, {} KiB painted)",
            percentile(&ms, 95),
            percentile(&ms, 50),
            ms.len(),
            bytes / 1024
        );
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

fn daemon_memory(k: &Knobs) -> Vec<Row> {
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
    let bridge = memory(app.pid());
    let show = |(anon, rss): (f64, f64)| format!("{anon:.1} MB RssAnon ({rss:.1} MB VmRSS)");
    let mut rows: Vec<Row> = [(0, 15.0), (1, 25.0), (4, 55.0)]
        .into_iter()
        .zip(&taken)
        .map(|((n, limit), &m)| {
            row(
                &match n {
                    0 => "Daemon memory, no terminal (AC-BUD-08)".to_owned(),
                    1 => "Daemon memory, 1 terminal at full scrollback (AC-BUD-08)".to_owned(),
                    _ => format!("Daemon memory, {n} terminals at full scrollback (AC-BUD-08)"),
                },
                &format!("≤ {limit:.0} MB"),
                show(m),
                gate(m.0 <= limit),
                "gated on RssAnon (private memory, D25a); libghostty `MEMORY_USAGE` is not exposed yet",
            )
        })
        .collect();
    rows.push(row(
        "Bridge `core connect` memory (AC-BUD-09)",
        "≤ 5 MB",
        show(bridge),
        gate(bridge.0 <= 5.0),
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
        let mut child = launch_app(&inst);
        let (frame, main) = first_frame_ms(&inst, &mut child, i, spawned);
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
    let watched = [
        ("Daemon", daemon, 0.1),
        ("Bridge `core connect`", bridge, 0.1),
        ("App", pid, 1.0),
    ];
    let mut rates = vec![Vec::new(); watched.len()];
    for _ in 0..IDLE_WINDOWS {
        let before: Vec<u64> = watched.iter().map(|w| switches(w.1)).collect();
        window(k.idle);
        for (i, w) in watched.iter().enumerate() {
            let delta = switches(w.1).saturating_sub(before[i]);
            rates[i].push(delta as f64 / k.idle.as_secs_f64());
        }
    }
    let app_mem = memory(pid);
    stop_app(&inst, child);

    let mut rows = vec![row(
        "First frame after launch, warm (AC-BUD-04)",
        "p95 < 300 ms",
        format!(
            "p95 {:.0} ms, p50 {:.0} ms (n = {}); spawn → `main` p50 {}",
            percentile(&frames, 95),
            percentile(&frames, 50),
            frames.len(),
            if mains.is_empty() {
                "—".to_owned()
            } else {
                format!("{:.0} ms", percentile(&mains, 50))
            }
        ),
        gate(percentile(&frames, 95) < 300.0),
        "spawn → `zookeepr::perf: first frame presented` stamp in `app.log` (second next-frame callback); launches 3 s apart",
    )];
    for (w, r) in watched.iter().zip(&rates) {
        let worst = r.iter().copied().fold(0.0, f64::max);
        let each: Vec<String> = r.iter().map(|x| format!("{x:.2}")).collect();
        rows.push(row(
            &format!("{} idle wakeups, 4 quiet terminals (AC-BUD-02)", w.0),
            &format!("≤ {}/s", w.2),
            format!(
                "max {worst:.2}/s ({} per {} s window)",
                each.join(" / "),
                k.idle.as_secs()
            ),
            gate(worst <= w.2),
            "voluntary + involuntary context switches over every thread; window focus as the compositor left it",
        ));
    }
    rows.push(row(
        "App private memory, window open, 4 quiet terminals",
        "record",
        format!("{:.1} MB RssAnon ({:.1} MB VmRSS)", app_mem.0, app_mem.1),
        Verdict::Record,
        "after the idle windows; no tab is driven from outside the app",
    ));
    rows
}

fn not_run() -> Vec<Row> {
    let nr = |metric: &str, budget: &str, why: &str| row(metric, budget, "—".to_owned(), Verdict::NotRun, why);
    vec![
        nr(
            "First frame after launch, cold (AC-BUD-04)",
            "p95 < 1 s",
            "needs `echo 3 > /proc/sys/vm/drop_caches` (root) between launches",
        ),
        nr(
            "App private memory, 1 visible terminal, 10k lines (AC-BUD-06)",
            "≤ 120 MB",
            "needs a visible tab driven inside the app; the M1 app cannot be driven from outside",
        ),
        nr(
            "App private memory, 4 terminals: 1 visible + LRU 2 + 1 detached (AC-BUD-07)",
            "< 150 MB",
            "same as AC-BUD-06",
        ),
        nr(
            "App idle timers (AC-BUD-01)",
            "0",
            "a code property checked by the UI `perf` area and the daemon idle-timer suite, not by this run",
        ),
    ]
}

// ---- the document -----------------------------------------------------------------------------------------------

fn sh_out(cmd: &mut Command) -> String {
    cmd.output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_default()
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
    let now = SystemTime::now().duration_since(UNIX_EPOCH).must("clock").as_secs();
    let (y, m, d) = civil_from_days(i64::try_from(now / 86_400).must("days"));
    let git = |args: &[&str]| sh_out(Command::new("git").arg("-C").arg(root).args(args));
    let dirty = if git(&["status", "--porcelain", "--untracked-files=no"]).is_empty() {
        ""
    } else {
        " + uncommitted changes"
    };
    let mem_kib: f64 = field(&read("/proc/meminfo"), "MemTotal")
        .trim_end_matches(" kB")
        .parse()
        .unwrap_or(0.0);
    let var = |k: &str| std::env::var(k).unwrap_or_default();
    let threads = std::thread::available_parallelism().map_or(0, usize::from);
    vec![
        (
            "Date",
            format!(
                "{y:04}-{m:02}-{d:02} {:02}:{:02} UTC",
                now % 86_400 / 3_600,
                now % 3_600 / 60
            ),
        ),
        ("Commit", format!("{}{dirty}", git(&["rev-parse", "--short=7", "HEAD"]))),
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

fn render(machine: &[(&str, String)], rows: &[Row], k: &Knobs) -> String {
    let mut out = String::from("### Linux\n\n| Machine | |\n|---|---|\n");
    for (key, value) in machine {
        out += &format!("| {key} | {} |\n", if value.is_empty() { "—" } else { value });
    }
    out += &format!(
        "\nIdle: {IDLE_WINDOWS} × {} s windows after {} s settle; latencies: {} samples.\n\n",
        k.idle.as_secs(),
        k.settle.as_secs(),
        k.samples
    );
    out += "| Row | Budget | Measured | Result | Method / note |\n|---|---|---|---|---|\n";
    for r in rows {
        let verdict = match r.verdict {
            Verdict::Pass => "PASS",
            Verdict::Fail => "**FAIL**",
            Verdict::Record => "record",
            Verdict::NotRun => "NOT-RUN",
        };
        let cell = |s: &str| s.replace('|', "\\|").replace('\n', " ");
        out += &format!(
            "| {} | {} | {} | {verdict} | {} |\n",
            cell(&r.metric),
            cell(&r.budget),
            cell(&r.measured),
            cell(&r.note)
        );
    }
    out
}

fn panic_text(err: &(dyn Any + Send)) -> String {
    err.downcast_ref::<String>()
        .cloned()
        .or_else(|| err.downcast_ref::<&str>().map(|s| (*s).to_owned()))
        .unwrap_or_else(|| "panic".to_owned())
}

/// The rows of `f`, or one failed row naming the panic that stopped it.
fn guarded(label: &str, f: impl FnOnce() -> Vec<Row>) -> Vec<Row> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|err| {
        vec![row(
            label,
            "—",
            format!("error: {}", panic_text(&*err)),
            Verdict::Fail,
            "the measurement stopped",
        )]
    })
}

#[test]
#[ignore = "perf: release binaries and minutes of wall time; run `just perf`"]
fn perf_m1_linux() {
    let k = Knobs::from_env();
    let root: PathBuf = workspace_target().parent().must("workspace root").to_path_buf();
    let out = std::env::var_os("ZOOKEEPR_PERF_OUT").map_or_else(|| root.join("docs/perf.md"), PathBuf::from);
    let facts = machine(&root);
    let mut rows = guarded("`cat` 100 MB (AC-BUD-12)", throughput);
    rows.extend(guarded("Attach paint (AC-BUD-11)", || attach_paint(&k)));
    rows.extend(guarded("Daemon and bridge memory (AC-BUD-08, -09)", || {
        daemon_memory(&k)
    }));
    rows.extend(guarded("First frame and idle wakeups (AC-BUD-04, -02)", || {
        app_rows(&k)
    }));
    rows.extend(not_run());

    let block = render(&facts, &rows, &k);
    println!("{block}");
    let doc = fs::read_to_string(&out).must(format!("read {}", out.display()));
    let doc = splice(&doc, &block).unwrap_or_else(|e| panic!("{}: {e}", out.display()));
    fs::write(&out, doc).must(format!("write {}", out.display()));

    let failed: Vec<String> = rows
        .iter()
        .filter(|r| r.verdict == Verdict::Fail)
        .map(|r| format!("- {}: {} (budget {})", r.metric, r.measured, r.budget))
        .collect();
    assert!(
        failed.is_empty(),
        "over budget or not measured ({} written):\n{}",
        out.display(),
        failed.join("\n")
    );
}

#[test]
fn log_stamps_and_dates_convert() {
    assert_eq!(log_time_ms("1970-01-01T00:00:01.250000Z  INFO main x: y"), Some(1250.0));
    let ms = log_time_ms("2026-12-14T10:00:00.123456Z  INFO main zookeepr::perf: first frame presented");
    assert!((ms.must("parsed") - 1_797_242_400_123.456).abs() < 0.01, "{ms:?}");
    assert_eq!(log_time_ms("no stamp"), None);
    assert_eq!(civil_from_days(days_from_civil(2024, 2, 29)), (2024, 2, 29));
    assert_eq!(civil_from_days(days_from_civil(2026, 12, 14)), (2026, 12, 14));
    assert_eq!(days_from_civil(1970, 1, 1), 0);
}

#[test]
fn percentiles_are_nearest_rank_and_splice_keeps_the_rest() {
    let xs: Vec<f64> = (1..=30).map(f64::from).collect();
    assert_eq!(
        (percentile(&xs, 50), percentile(&xs, 95), percentile(&xs, 100)),
        (15.0, 29.0, 30.0)
    );
    assert_eq!(percentile(&[7.0], 95), 7.0);
    let doc = format!("head\n{BEGIN}\nold\n{END}\ntail\n");
    assert_eq!(
        splice(&doc, "new").must("splice"),
        format!("head\n{BEGIN}\nnew\n{END}\ntail\n")
    );
    assert!(splice("no markers", "x").is_err());
}
