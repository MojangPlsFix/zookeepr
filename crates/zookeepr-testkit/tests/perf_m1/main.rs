//! M1.X2 (`just perf`, `#[ignore]`): PLAN's M1 budget rows on release binaries in isolated homes, written into
//! `docs/perf.md` between the markers of the platform (`linux.rs`, `windows.rs`); over-budget rows then fail.
//! M5.X5 (`just perf-budget`, `budget.rs`): with `ZOOKEEPR_PERF_REPORT` set, the same run adds the rows of the rest
//! of PLAN's table and writes a dated report of every row there instead.
//! Knobs: `ZOOKEEPR_PERF_OUT`, `_IDLE_S` (10), `_SETTLE_S` (5), `_SAMPLES` (30), `_RUNS` (1), `_REPORT`,
//! `_CODE_ROWS`, `_PROFILE`, `_BUILD`, and on Windows `_WARP_APP` (all `ZOOKEEPR_PERF_*`).

#![cfg(any(target_os = "linux", windows))]

mod budget;
mod budget_rows;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
mod linux_budget;
mod timers;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
mod windows_budget;
#[cfg(windows)]
mod wsl;

use std::any::Any;
use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use zookeepr_proto::msg::{EventBody, RecordKind};
use zookeepr_testkit::{Must, PATIENCE, TestApp, TestHome, wait_for, workspace_target};

/// PLAN's measurement content: a 130×48 terminal.
const COLS: u16 = 130;
const ROWS: u16 = 48;
/// The `cat` fixture: 100 MB (10^6 bytes per MB) of the seeded ANSI mix.
const CAT_BYTES: usize = 100_000_000;
const CAT_RUNS: usize = 3;
/// AC-BUD-12 (user, 2026-12-14): the daemon path reaches this share of the bare-PTY ceiling of the same run.
const CAT_SHARE: f64 = 0.75;
/// Bytes of ANSI mix that fill the scrollback (10 000 lines / 8 MiB, whichever binds first) at 130 columns.
const FILL_BYTES: usize = 12_000_000;
/// Idle windows per process (PLAN: 3 × 60 s).
const IDLE_WINDOWS: usize = 3;
const FIRST_FRAME: &str = "zookeepr::perf: first frame presented";
/// The app's first `app.log` record of a launch (`zookeepr-app <version> started`).
const STARTED: &str = "zookeepr_app: zookeepr-app ";
/// Between launches: right after the SIGKILL a relaunch took 1.5–3 s on WSLg, 3 s later 0.1–0.4 s (docs/perf.md).
const LAUNCH_GAP: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    Pass,
    Fail,
    /// Recorded, no budget of its own.
    Record,
    /// Not measurable by this run (other hardware, a camera, a reboot): a person records it (`human-pending`).
    Pending,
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
    /// Independent runs of a memory row, whose max is reported (PLAN: 5).
    runs: usize,
    /// M5.X5: the dated report to write instead of the `docs/perf.md` block.
    report: Option<PathBuf>,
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
            runs: usize::try_from(num("ZOOKEEPR_PERF_RUNS", 1).max(1)).must("runs"),
            report: std::env::var_os("ZOOKEEPR_PERF_REPORT")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
        }
    }
}

/// The run of `runs` whose private memory (the first of the pair) is highest, and how many runs there were.
fn max_run(runs: &[(f64, f64)]) -> ((f64, f64), usize) {
    let worst = runs
        .iter()
        .copied()
        .fold((0.0, 0.0), |a, b| if b.0 > a.0 { b } else { a });
    (worst, runs.len())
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

/// `median (min, max; n)` of ascending MB/s samples.
fn show_rates(xs: &[f64]) -> String {
    format!(
        "median {:.0} MB/s (min {:.0}, max {:.0}; n = {})",
        xs[xs.len() / 2],
        xs[0],
        xs[xs.len() - 1],
        xs.len()
    )
}

/// `p95 …, p50 … (n = …)` of ascending latency samples in ms.
fn show_latency(ms: &[f64], extra: &str) -> String {
    format!(
        "p95 {:.1} ms, p50 {:.1} ms (n = {}{extra})",
        percentile(ms, 95),
        percentile(ms, 50),
        ms.len()
    )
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

/// Now as `YYYY-MM-DD HH:MM UTC`.
fn utc_now() -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).must("clock").as_secs();
    let (y, m, d) = civil_from_days(i64::try_from(now / 86_400).must("days"));
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02} UTC",
        now % 86_400 / 3_600,
        now % 3_600 / 60
    )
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

/// `doc` with the text between the `begin` and `end` markers replaced by `block`.
fn splice(doc: &str, begin: &str, end: &str, block: &str) -> Result<String, String> {
    let start = doc.find(begin).ok_or("no begin marker")? + begin.len();
    let stop = doc[start..].find(end).ok_or("no end marker after the begin marker")? + start;
    Ok(format!("{}\n{block}\n{}", &doc[..start], &doc[stop..]))
}

// ---- waiting ----------------------------------------------------------------------------------------------------

/// A measurement window: the test process naps in ≤ 100 ms steps while the measured processes are left alone.
fn window(d: Duration) {
    let end = Instant::now() + d;
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        std::thread::sleep(left.min(Duration::from_millis(100)));
    }
}

/// Waits up to a minute for one second in which none of `pids` switched (start-up work over; AC-BUD-01);
/// `switches` gives the context-switch totals of `pids`.
fn settle_quiet(pids: &[u32], switches: impl Fn(&[u32]) -> Vec<u64>) {
    let end = Instant::now() + Duration::from_secs(60);
    while Instant::now() < end {
        let before = switches(pids);
        window(Duration::from_secs(1));
        if switches(pids) == before {
            return;
        }
    }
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

// ---- the app's log ----------------------------------------------------------------------------------------------

/// Milliseconds from `spawned` to the `before`-th (0-based) first-frame record of `app.log`, and to the matching
/// `started` record (the app's `main` after exec, linking and the WSL re-exec) when the log has it. `exited` says
/// whether the app is gone (then the wait fails at once).
fn first_frame_ms(
    home: &TestHome,
    mut exited: impl FnMut() -> Option<String>,
    before: usize,
    spawned: SystemTime,
) -> (f64, Option<f64>) {
    let log = home.state().join("app.log");
    let what = format!(
        "`{FIRST_FRAME}` in {} (the app logger and the first-frame trace of M1)",
        log.display()
    );
    let line = wait_for(&what, PATIENCE, || {
        if let Some(status) = exited() {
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

fn first_frame_row(metric: &str, frames: &[f64], mains: &[f64], note: &str) -> Row {
    row(
        metric,
        "p95 < 300 ms",
        format!(
            "p95 {:.0} ms, p50 {:.0} ms (n = {}); spawn → `main` p50 {}",
            percentile(frames, 95),
            percentile(frames, 50),
            frames.len(),
            if mains.is_empty() {
                "—".to_owned()
            } else {
                format!("{:.0} ms", percentile(mains, 50))
            }
        ),
        gate(percentile(frames, 95) < 300.0),
        note,
    )
}

/// One idle-wakeup row per watched process: `rates` are the per-window rates of `(label, limit)`.
fn idle_rows(watched: &[(&str, f64)], rates: &[Vec<f64>], k: &Knobs, note: &str) -> Vec<Row> {
    watched
        .iter()
        .zip(rates)
        .map(|(&(label, limit), r)| {
            let worst = r.iter().copied().fold(0.0, f64::max);
            let each: Vec<String> = r.iter().map(|x| format!("{x:.2}")).collect();
            row(
                &format!("{label} idle wakeups, 4 quiet terminals (AC-BUD-02)"),
                &format!("≤ {limit}/s"),
                format!(
                    "max {worst:.2}/s ({} per {} s window)",
                    each.join(" / "),
                    k.idle.as_secs()
                ),
                gate(worst <= limit),
                note,
            )
        })
        .collect()
}

/// The role of an in-distro process from its argv: `serve`, `connect` or `keepalive` for `zookeepr core <role>`,
/// `relay` for WSL's interop relay of a Windows program running one (a Windows program a Linux process starts runs
/// under `/init` as binfmt interpreter, which stays in the distro with the program's argv after its own: the
/// daemon's launch of the keeper's `wsl.exe … core keepalive` leaves one, which is not a second keeper), else `None`.
/// Used by the WSL rows (`wsl.rs`).
fn guest_role(argv: &[&str]) -> Option<&'static str> {
    let role = argv.windows(3).find_map(|w| match w {
        [bin, "core", role] if bin.rsplit('/').next() == Some("zookeepr") => match *role {
            "serve" => Some("serve"),
            "connect" => Some("connect"),
            "keepalive" => Some("keepalive"),
            _ => None,
        },
        _ => None,
    })?;
    Some(if argv.first() == Some(&"/init") { "relay" } else { role })
}

// ---- the document -----------------------------------------------------------------------------------------------

fn render(title: &str, machine: &[(&str, String)], rows: &[Row], k: &Knobs) -> String {
    let mut out = format!("### {title}\n\n| Machine | |\n|---|---|\n");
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
        let verdict = verdict_text(r.verdict);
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

fn verdict_text(v: Verdict) -> &'static str {
    match v {
        Verdict::Pass => "PASS",
        Verdict::Fail => "**FAIL**",
        Verdict::Record => "record",
        Verdict::Pending => "human-pending",
    }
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

/// The workspace root (`docs/perf.md` and git live there).
fn workspace_root() -> PathBuf {
    workspace_target().parent().must("workspace root").to_path_buf()
}

/// The git commit of `root`, with `+ uncommitted changes` when the tracked tree is dirty.
fn commit(root: &Path) -> String {
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .arg("-C")
            .arg(root)
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
            .unwrap_or_default()
    };
    let dirty = if git(&["status", "--porcelain", "--untracked-files=no"]).is_empty() {
        ""
    } else {
        " + uncommitted changes"
    };
    format!("{}{dirty}", git(&["rev-parse", "--short=7", "HEAD"]))
}

/// Writes `block` between the markers of `ZOOKEEPR_PERF_OUT` (default `docs/perf.md`), then fails on any failed row.
fn publish(begin: &str, end: &str, block: &str, rows: &[Row]) {
    println!("{block}");
    let out =
        std::env::var_os("ZOOKEEPR_PERF_OUT").map_or_else(|| workspace_root().join("docs/perf.md"), PathBuf::from);
    let doc = fs::read_to_string(&out).must(format!("read {}", out.display()));
    let doc = splice(&doc, begin, end, block).unwrap_or_else(|e| panic!("{}: {e}", out.display()));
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
fn keeper_relay_is_not_a_second_keeper() {
    // `ps` of a WSL2 distro with one daemon, its keeper and the app's bridge (2026-12-18).
    let wsl = "/mnt/c/Windows/System32/wsl.exe";
    let core = "/home/zk/zkh/core/0.1.0-f6efa153/zookeepr";
    let relay = [
        "/init",
        wsl,
        wsl,
        "-d",
        "zk",
        "--exec",
        "env",
        "ZOOKEEPR_HOME=/home/zk/zkh",
        core,
        "core",
        "keepalive",
    ];
    assert_eq!(guest_role(&relay), Some("relay"));
    assert_eq!(guest_role(&[core, "core", "keepalive"]), Some("keepalive"));
    assert_eq!(guest_role(&[core, "core", "serve"]), Some("serve"));
    assert_eq!(
        guest_role(&["/home/zk/zk/zookeepr", "core", "connect"]),
        Some("connect")
    );
    assert_eq!(guest_role(&["zookeepr", "core", "serve"]), Some("serve"));
    assert_eq!(guest_role(&["/init"]), None);
    assert_eq!(guest_role(&[core, "core", "status"]), None);
    assert_eq!(guest_role(&["/bin/zookeepr-app", "core", "serve"]), None);
    assert_eq!(guest_role(&["/bin/sh", "-c", "zookeepr\\ core\\ serve"]), None);
}

#[test]
fn percentiles_are_nearest_rank_and_splice_keeps_the_rest() {
    let xs: Vec<f64> = (1..=30).map(f64::from).collect();
    assert_eq!(
        (percentile(&xs, 50), percentile(&xs, 95), percentile(&xs, 100)),
        (15.0, 29.0, 30.0)
    );
    assert_eq!(percentile(&[7.0], 95), 7.0);
    let (b, e) = ("<!-- b -->", "<!-- e -->");
    let doc = format!("head\n{b}\nold\n{e}\nmid\n<!-- b2 -->\nkeep\n<!-- e2 -->\n");
    assert_eq!(
        splice(&doc, b, e, "new").must("splice"),
        format!("head\n{b}\nnew\n{e}\nmid\n<!-- b2 -->\nkeep\n<!-- e2 -->\n")
    );
    assert!(splice("no markers", b, e, "x").is_err());
}

#[test]
fn max_run_takes_the_highest_private_memory() {
    assert_eq!(max_run(&[(3.0, 9.0), (5.0, 1.0), (4.0, 20.0)]), ((5.0, 1.0), 3));
    assert_eq!(max_run(&[(2.5, 7.0)]), ((2.5, 7.0), 1));
}
