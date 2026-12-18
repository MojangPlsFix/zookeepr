//! M5.X5 rows any platform measures the same way: the unfocused scene with usage readings, the app memory runs, the
//! CLI round trip, the binary sizes, and the rows no automated run here can measure.

use std::fs;
use std::process::Stdio;
use std::time::{Instant, UNIX_EPOCH};

use serde_json::{Value, json};
use zookeepr_testkit::{Must, TestHome, bin_dir};

use super::*;

/// The app's record of a window activation change (`ui/root/tray_life.rs`).
const ACTIVATION: &str = "zookeepr::perf: window activation";

/// `usage.json` readings whose windows reset in 2 h 13 min and in 3 days: the popover counts down to them while the
/// window is focused (AC-USAGE-08).
fn usage_file() -> Value {
    let now = i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH).must("clock").as_millis()).must("ms");
    let reading = |provider: &str, source: &str| {
        json!({
            "provider": provider, "env": "native", "account_label": "perf@example.invalid",
            "windows": [
                {"kind": "five_hour", "used_pct": 42, "window_min": 300, "resets_at_ms": now + 133 * 60_000},
                {"kind": "weekly", "used_pct": 18, "window_min": 10_080, "resets_at_ms": now + 3 * 86_400_000},
            ],
            "status": "ok", "source": source, "observed_at_ms": now, "checked_at_ms": now,
        })
    };
    json!({"version": 1, "env": "native", "backoff": [],
           "readings": [reading("claude", "claude_oauth"), reading("codex", "codex_http")]})
}

/// Seeds `home`'s `usage.json`, then starts its core through a subscribed client and checks that it serves them.
pub(super) fn seed_usage(home: &TestHome) -> TestApp {
    fs::create_dir_all(home.state()).must("create the state dir");
    fs::write(home.state().join("usage.json"), usage_file().to_string()).must("write usage.json");
    let mut app = TestApp::connect(home);
    let snapshot = app.subscribe();
    let resets = snapshot.to_string().matches("resets_at_ms").count();
    assert!(resets >= 4, "the core serves no seeded readings: {snapshot}");
    app
}

/// The last `window activation` record of `home`'s `app.log`: `Some(true)` focused, `Some(false)` not.
pub(super) fn last_activation(home: &TestHome) -> Option<bool> {
    let log = fs::read_to_string(home.state().join("app.log")).unwrap_or_default();
    let line = log.lines().rev().find(|l| l.contains(ACTIVATION))?;
    Some(line.contains("active=true"))
}

/// What the unfocused scene's last activation record says.
pub(super) fn focus_scene(focus: Option<bool>) -> &'static str {
    match focus {
        Some(false) => "window unfocused (its last activation record: active=false), usage readings with resets",
        Some(true) => "the window was FOCUSED (last activation record: active=true): the scene did not hold",
        None => "no activation record: the window was never focused or unfocused",
    }
}

/// The idle-wakeup rows of the unfocused scene: `rates` per window of daemon, bridge and app; they pass only when
/// `focus` is `Some(false)`, which `scene` explains.
pub(super) fn unfocused_rows(rates: &[Vec<f64>], focus: Option<bool>, scene: &str, k: &Knobs) -> Vec<Row> {
    [("Daemon", 0.1), ("Bridge `core connect`", 0.1), ("App", 1.0)]
        .into_iter()
        .zip(rates)
        .map(|((label, limit), r)| {
            let worst = r.iter().copied().fold(0.0, f64::max);
            let each: Vec<String> = r.iter().map(|x| format!("{x:.2}")).collect();
            row(
                &format!("{label} idle wakeups, app window unfocused showing usage readings (AC-BUD-02, AC-BUD-03)"),
                &format!("≤ {limit}/s"),
                format!(
                    "max {worst:.2}/s ({} per {} s window)",
                    each.join(" / "),
                    k.idle.as_secs()
                ),
                gate(worst <= limit && focus == Some(false)),
                &format!(
                    "{scene}; the rail shows the readings; the popover with the countdown texts needs a click (its \
                     timer is the AC-BUD-03 code-property row)"
                ),
            )
        })
        .collect()
}

/// One run of the app memory scene (private memory, total beside it).
pub(super) struct MemRun {
    /// 1 visible terminal at full scrollback (AC-BUD-06).
    pub one: (f64, f64),
    /// 1 visible + LRU 2 + 1 detached (AC-BUD-07).
    pub four: (f64, f64),
    /// The daemon and the app's bridge with those 4 terminals.
    pub daemon: (f64, f64),
    pub bridge: (f64, f64),
    /// Tray-only after the window closed (`None`: the platform cannot close it from outside).
    pub closed: Option<(f64, f64)>,
    /// Tray-only from `--background`, or why there is none (no tray host: the app opens its window instead, D12).
    pub background: Result<(f64, f64), String>,
}

/// The rows of the app memory runs; `metric` names the private-memory counter (`RssAnon`, `PrivateUsage`), `total`
/// the counter beside it.
pub(super) fn memory_rows(runs: &[MemRun], k: &Knobs, metric: &str, total: &str) -> Vec<Row> {
    let show =
        |(m, n): ((f64, f64), usize)| format!("{:.1} MB {metric} ({:.1} MB {total}); max of {n} run(s)", m.0, m.1);
    let settle = format!("read after a {} s settle", k.settle.as_secs());
    let take = |f: &dyn Fn(&MemRun) -> (f64, f64)| max_run(&runs.iter().map(f).collect::<Vec<_>>());
    let mut rows = Vec::new();
    type Pick = fn(&MemRun) -> (f64, f64);
    let scenes: [(Pick, &str, &str, f64, bool, &str); 4] = [
        (
            |r| r.one,
            "App private memory, 1 env, 1 visible terminal at full scrollback (AC-BUD-06)",
            "≤ 120 MB",
            120.0,
            false,
            "shown by `terminal.new {focus:true}` (D44); the app sizes it to its window",
        ),
        (
            |r| r.four,
            "App private memory, 4 terminals: 1 visible + LRU 2 + 1 detached (AC-BUD-07)",
            "< 150 MB",
            150.0,
            true,
            "three shown in turn by `terminal.new {focus:true}`, the fourth never shown; each at full scrollback",
        ),
        (
            |r| r.daemon,
            "Daemon memory, the 4 terminals of AC-BUD-07 (AC-BUD-08)",
            "≤ 55 MB",
            55.0,
            false,
            "while the app holds 3 of them",
        ),
        (
            |r| r.bridge,
            "Bridge `core connect` memory, the app's (AC-BUD-09)",
            "≤ 5 MB",
            5.0,
            false,
            "the app's own bridge, carrying the 3 shown terminals",
        ),
    ];
    for (f, label, budget, limit, below, note) in scenes {
        let m = take(&f);
        let ok = if below { m.0.0 < limit } else { m.0.0 <= limit };
        rows.push(row(label, budget, show(m), gate(ok), &format!("{note}; {settle}")));
    }
    let background: Result<Vec<(f64, f64)>, String> = runs.iter().map(|r| r.background.clone()).collect();
    rows.push(match background {
        Ok(taken) => {
            let m = max_run(&taken);
            row(
                "App private memory, tray-only from `--background` (AC-BUD-05)",
                "≤ 40 MB",
                show(m),
                gate(m.0.0 <= 40.0),
                &format!("no window ever opened, the bridge connected; {settle}"),
            )
        }
        Err(why) => row(
            "App private memory, tray-only from `--background` (AC-BUD-05)",
            "≤ 40 MB",
            format!("not measured: {why}"),
            Verdict::Pending,
            "needs a session with a tray host (a StatusNotifierItem host on Linux)",
        ),
    });
    let closed: Vec<(f64, f64)> = runs.iter().filter_map(|r| r.closed).collect();
    rows.push(if closed.is_empty() {
        row(
            "App private memory, tray-only after the window closed (AC-BUD-05)",
            "≤ 40 MB",
            "not measured here: a Wayland client cannot close another client's window".to_owned(),
            Verdict::Pending,
            "the Windows report closes it with `WM_CLOSE`; the `--background` row is this platform's tray-only row",
        )
    } else {
        let m = max_run(&closed);
        row(
            "App private memory, tray-only after the window closed (AC-BUD-05)",
            "≤ 40 MB",
            show(m),
            gate(m.0.0 <= 40.0),
            &format!("`WM_CLOSE` to the window (its close button) after the 4-terminal reading; {settle}"),
        )
    });
    let sum = runs
        .iter()
        .map(|r| r.four.0 + r.daemon.0 + r.bridge.0)
        .fold(0.0, f64::max);
    rows.push(row(
        "Product total, native part: app + daemon + bridge, 4 terminals (AC-BUD-10)",
        "record (≤ 280 MB with the WSL env)",
        format!("{sum:.1} MB {metric} summed; max of {} run(s)", runs.len()),
        Verdict::Record,
        "the native environment alone; the WSL half (busy hidden tabs, `wsl.exe`, keeper) is the Windows WSL rows",
    ));
    rows
}

/// Wall milliseconds of `runs` `zookeepr <args>` calls against the home's running daemon, each spawned directly (no
/// shell, as `hyperfine -N`), after 3 unmeasured ones.
fn cli_ms(home: &TestHome, args: &[&str], runs: usize) -> Vec<f64> {
    let mut ms = Vec::with_capacity(runs);
    for i in 0..runs + 3 {
        let start = Instant::now();
        let status = home
            .command(home.zookeepr())
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .must(format!("run zookeepr {}", args.join(" ")));
        let took = start.elapsed().as_secs_f64() * 1000.0;
        assert!(status.success(), "zookeepr {} failed: {status}", args.join(" "));
        if i >= 3 {
            ms.push(took);
        }
    }
    sorted(ms)
}

/// AC-BUD-14 and AC-BUD-23: 50 runs each of `zookeepr core status` and `zookeepr status` against a running daemon.
pub(super) fn cli_rows(limit_ms: f64) -> Vec<Row> {
    let inst = zookeepr_testkit::Instance::builder().test_name("perf_cli").build();
    let mut app = TestApp::connect(&inst);
    // `zk-test-block` with no pipe: a quiet program on every platform (Windows has no `cat`).
    let block = inst.helper("zk-test-block");
    app.terminal(&[block.to_str().must("UTF-8 path")], None);
    let rows = [(&["core", "status"][..], "AC-BUD-14"), (&["status"][..], "AC-BUD-23")]
        .into_iter()
        .map(|(args, id)| {
            let ms = cli_ms(&inst, args, 50);
            row(
                &format!("CLI round trip `zookeepr {}` ({id})", args.join(" ")),
                &format!("p95 ≤ {limit_ms:.0} ms"),
                show_latency(&ms, ""),
                gate(percentile(&ms, 95) <= limit_ms),
                "process spawn → exit, no shell (`hyperfine -N`), 3 unmeasured runs first; 1 quiet terminal",
            )
        })
        .collect();
    app.close(PATIENCE);
    rows
}

/// AC-BUD-16: the staged release binaries, MB = 10^6 bytes. `core` names the `zookeepr` the budget applies to (the
/// static musl one) and the label of any other `zookeepr` recorded beside it.
pub(super) fn binary_rows(core: &[(&str, bool)]) -> Vec<Row> {
    let size = |name: &str| fs::metadata(bin_dir().join(name)).map(|m| m.len() as f64 / 1e6);
    let mut rows = Vec::new();
    for &(name, gated) in core {
        rows.push(match size(name) {
            Ok(mb) if gated => row(
                &format!("Binary size `{name}`, static musl (AC-BUD-16)"),
                "≤ 10 MB",
                format!("{mb:.2} MB"),
                gate(mb <= 10.0),
                "the staged release binary",
            ),
            Ok(mb) => row(
                &format!("Binary size `{name}`"),
                "record",
                format!("{mb:.2} MB"),
                Verdict::Record,
                "the staged release binary; PLAN's 10 MB is the musl build's",
            ),
            Err(e) => row(
                &format!("Binary size `{name}` (AC-BUD-16)"),
                "≤ 10 MB",
                format!("not staged: {e}"),
                Verdict::Fail,
                "the recipe stages it",
            ),
        });
    }
    let app = format!("zookeepr-app{}", std::env::consts::EXE_SUFFIX);
    // DECISIONS 2026-12-18: GPUI's Linux platform links zbus, accesskit_unix, ashpd and both Wayland and X11.
    let (limit, limit_text) = if cfg!(windows) {
        (25.0, "≤ 25 MB")
    } else {
        (40.0, "≤ 40 MB")
    };
    rows.push(match size(&app) {
        Ok(mb) => row(
            &format!("Binary size `{app}`, fonts embedded (AC-BUD-16)"),
            limit_text,
            format!("{mb:.2} MB"),
            gate(mb <= limit),
            "the staged release binary; the fonts are compiled in",
        ),
        Err(e) => row(
            &format!("Binary size `{app}` (AC-BUD-16)"),
            limit_text,
            format!("not staged: {e}"),
            Verdict::Fail,
            "the recipe stages it",
        ),
    });
    rows
}

// ---- the frame trace -----------------------------------------------------------------------------------------------

/// The app's frame-trace record (`vm::frame_rate`), on with `ZOOKEEPR_LOG=info,zookeepr::perf::frames=debug`.
pub(super) const FRAMES: &str = "zookeepr::perf::frames: terminal frames";
/// The log filter the perf launches give the app: `info` (PLAN's profile) plus the frame trace.
pub(super) const LOG_FILTER: &str = "info,zookeepr::perf::frames=debug";

/// A `ui.json` whose window holds PLAN's 200×60 redraw grid at 100 % scale: 45 px rail, 220 px panel, 16 px
/// padding each side and 8 px cells across (1900 = 45 + 221 + 32 + 1600 + 2); the tab strip, 12 px padding each
/// side and 17 px rows down (1090 ≈ 42 + 24 + 1020 + 4). The rows record the grid the program saw.
pub(super) fn redraw_ui_json() -> String {
    json!({"version": 1, "window": {"x": 40, "y": 40, "w": 1900, "h": 1090, "maximized": false}}).to_string()
}

/// Frames per second of every frame-trace window of `log` that closed between `from_ms` and `to_ms` (Unix ms).
pub(super) fn frame_rates(log: &str, from_ms: f64, to_ms: f64) -> Vec<f64> {
    let field = |line: &str, key: &str| -> Option<f64> {
        line.split_whitespace()
            .find_map(|w| w.strip_prefix(key)?.strip_prefix('=')?.parse().ok())
    };
    log.lines()
        .filter(|l| l.contains(FRAMES))
        .filter(|l| log_time_ms(l).is_some_and(|t| t >= from_ms && t <= to_ms))
        .filter_map(|l| {
            let (frames, span) = (field(l, "frames")?, field(l, "span_ms")?);
            (span > 0.0).then(|| frames * 1000.0 / span)
        })
        .collect()
}

/// A frame-rate row gated on the p5 window (nearest rank) against `floor` fps.
pub(super) fn fps_row(metric: &str, fps: &[f64], floor: f64, note: &str) -> Row {
    if fps.is_empty() {
        return row(
            metric,
            &format!("≥ {floor:.0} fps"),
            "no frame-trace window closed while it ran".to_owned(),
            Verdict::Fail,
            note,
        );
    }
    let fps = sorted(fps.to_vec());
    let p5 = percentile(&fps, 5);
    row(
        metric,
        &format!("≥ {floor:.0} fps (p5 of 1 s windows)"),
        format!(
            "p5 {p5:.1} fps, median {:.1}, min {:.1} (n = {} windows)",
            percentile(&fps, 50),
            fps[0],
            fps.len()
        ),
        gate(p5 >= floor),
        note,
    )
}

/// Rows no automated run on this machine measures, whatever the platform.
pub(super) fn common_pending() -> Vec<Row> {
    vec![
        row(
            "Keypress → photon (AC-BUD-18)",
            "p50 ≤ 1 frame, p95 ≤ 2 frames at 60 Hz",
            "not measured: needs a ≥ 240 fps camera and 30 presses into `cat`".to_owned(),
            Verdict::Pending,
            "manual: `docs/checklists/release-evidence.md` keypress-photon",
        ),
        row(
            "Auto-resume of 6 agents on P1, UI frames (AC-BUD-17)",
            "no UI frame > 100 ms",
            "not measured: needs the P1 laptop and a frame trace of the resume".to_owned(),
            Verdict::Pending,
            "the ≤ 2 concurrent spawns half is the scheduler test in the code-property rows",
        ),
        row(
            "Every row on P1 (2-core i5-7200U class, 8 GB, Intel UHD 620 iGPU)",
            "PLAN's pass/fail profile",
            "not measured: this run is the P3 dev box; the Intel-iGPU laptop is not reachable".to_owned(),
            Verdict::Pending,
            "rerun `just perf-budget` on P1 with `ZOOKEEPR_PERF_PROFILE='P1 …'`",
        ),
    ]
}

#[test]
fn frame_rates_read_the_windows_in_range() {
    let log = "\
2026-12-18T10:00:00.500000Z DEBUG main zookeepr::perf::frames: terminal frames frames=59 span_ms=1000 worst_gap_ms=40
2026-12-18T10:00:01.500000Z DEBUG main zookeepr::perf::frames: terminal frames frames=30 span_ms=1200 worst_gap_ms=90
2026-12-18T10:00:02.000000Z  INFO main zookeepr::perf: first frame presented
2026-12-18T10:00:03.500000Z DEBUG main zookeepr::perf::frames: terminal frames frames=60 span_ms=0 worst_gap_ms=16
2026-12-18T10:00:09.000000Z DEBUG main zookeepr::perf::frames: terminal frames frames=10 span_ms=1000 worst_gap_ms=16
";
    let t = |s: &str| log_time_ms(&format!("{s} x")).must("stamp");
    let fps = frame_rates(log, t("2026-12-18T10:00:00.500000Z"), t("2026-12-18T10:00:05Z"));
    assert_eq!(fps, [59.0, 25.0], "in range, a zero span skipped");
    let r = fps_row("m", &[59.0, 25.0, 61.0], 30.0, "n");
    assert_eq!(
        (r.verdict, r.measured.as_str()),
        (Verdict::Fail, "p5 25.0 fps, median 59.0, min 25.0 (n = 3 windows)")
    );
    assert_eq!(fps_row("m", &[31.0, 60.0], 30.0, "n").verdict, Verdict::Pass);
    assert_eq!(fps_row("m", &[], 30.0, "n").verdict, Verdict::Fail);
}
