//! M5.X5 (`just perf-budget`): one dated report per platform and release under `docs/perf/`, with a verdict for every
//! row of PLAN §Performance budgets. The measured rows come from this run; the code-property rows from the tests the
//! recipe ran first (`ZOOKEEPR_PERF_CODE_ROWS`); a row no run here can measure is `human-pending` with its reason, and
//! a PLAN row nothing covered fails as "not measured".

use std::fs;
use std::path::Path;

use zookeepr_testkit::Must;

pub(super) use super::budget_rows::*;
use super::*;

/// One row of PLAN §Performance budgets: its metric, its target, and the criteria whose rows measure it.
pub(super) struct PlanRow {
    pub metric: &'static str,
    pub target: &'static str,
    pub ids: &'static [&'static str],
}

const fn plan(metric: &'static str, target: &'static str, ids: &'static [&'static str]) -> PlanRow {
    PlanRow { metric, target, ids }
}

/// PLAN §Performance budgets, in its order. The working indicator has no AC-BUD id: its rows are AC-PERF-02 to -04.
pub(super) const PLAN: [PlanRow; 17] = [
    plan(
        "App-owned timers while idle",
        "0 timers/animation frames in app, daemon, bridge, keeper; window unfocused or hidden",
        &["AC-BUD-01", "AC-BUD-03"],
    ),
    plan(
        "Working indicator",
        "GPU rotation ≤ 60 presents/s, no redraw or timer, only while visible in a shown window; static under reduced motion",
        &["AC-PERF-02", "AC-PERF-03", "AC-PERF-04"],
    ),
    plan(
        "Observed idle wakeups",
        "daemon, bridge, keeper ≤ 0.1/s each; app ≤ 1/s",
        &["AC-BUD-02"],
    ),
    plan(
        "First frame after launch",
        "p95 < 300 ms warm, < 1 s cold",
        &["AC-BUD-04"],
    ),
    plan("App private memory, tray-only, zero windows", "≤ 40 MB", &["AC-BUD-05"]),
    plan(
        "App private memory, 1 env, 1 visible terminal (10k lines)",
        "≤ 120 MB",
        &["AC-BUD-06"],
    ),
    plan(
        "App private memory, 4 terminals (1 visible + LRU 2 + 1 detached)",
        "< 150 MB",
        &["AC-BUD-07"],
    ),
    plan("Daemon RSS", "≤ 15 MB idle + ≤ 10 MB per terminal", &["AC-BUD-08"]),
    plan("Bridge / keeper RSS", "≤ 5 MB each", &["AC-BUD-09"]),
    plan(
        "Product total: native + 1 WSL env, 4 terminals each, 2 busy hidden LRU tabs",
        "≤ 280 MB summed",
        &["AC-BUD-10"],
    ),
    plan(
        "Attach paint (10k lines)",
        "p95 < 50 ms native, < 150 ms over `wsl.exe`",
        &["AC-BUD-11"],
    ),
    plan(
        "Throughput `cat` 100 MB",
        "≥ 75 % of the bare-PTY ceiling; UI ≥ 30 fps meanwhile",
        &["AC-BUD-12"],
    ),
    plan(
        "Keypress → photon",
        "p50 ≤ 1 frame, p95 ≤ 2 frames at 60 Hz",
        &["AC-BUD-18"],
    ),
    plan(
        "CLI round trip `zookeepr status`",
        "p95 ≤ 5 ms Linux/WSL, ≤ 10 ms Windows",
        &["AC-BUD-14", "AC-BUD-23"],
    ),
    plan(
        "Full redraw 200×60 on P2 (WARP, llvmpipe)",
        "≥ 30 fps p5",
        &["AC-BUD-15"],
    ),
    plan(
        "Binaries",
        "`zookeepr` musl ≤ 10 MB; `zookeepr-app` ≤ 25 MB incl. fonts",
        &["AC-BUD-16"],
    ),
    plan(
        "Auto-resume of 6 agents on P1",
        "no UI frame > 100 ms; ≤ 2 agent spawns concurrent",
        &["AC-BUD-17"],
    ),
];

/// Whether `metric` names criterion `id` (`AC-BUD-01` never matches `AC-BUD-010`).
fn names(metric: &str, id: &str) -> bool {
    metric.match_indices(id).any(|(at, _)| {
        !metric[at + id.len()..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit())
    })
}

/// The verdict of a PLAN row over the rows naming one of `ids`: a failure fails it, then a pending row leaves it
/// pending, then a pass passes it; only recorded rows record it; `None` when no row names it.
fn summary(rows: &[Row], ids: &[&str]) -> Option<Verdict> {
    let found: Vec<Verdict> = rows
        .iter()
        .filter(|r| ids.iter().any(|id| names(&r.metric, id)))
        .map(|r| r.verdict)
        .collect();
    [Verdict::Fail, Verdict::Pending, Verdict::Pass, Verdict::Record]
        .into_iter()
        .find(|v| found.contains(v))
}

/// The code-property rows the recipe recorded, one per line: `ids<TAB>PASS|FAIL<TAB>metric<TAB>budget<TAB>evidence`.
fn parse_code_rows(text: &str) -> Result<Vec<Row>, String> {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            let [ids, verdict, metric, budget, evidence] = f[..] else {
                return Err(format!("not 5 tab-separated fields: {l:?}"));
            };
            let verdict = match verdict {
                "PASS" => Verdict::Pass,
                "FAIL" => Verdict::Fail,
                other => return Err(format!("verdict {other:?} is neither PASS nor FAIL: {l:?}")),
            };
            Ok(row(
                &format!("{metric} ({ids})"),
                budget,
                format!("{} (debug test build, fake time)", verdict_text(verdict)),
                verdict,
                evidence,
            ))
        })
        .collect()
}

/// The rows of `ZOOKEEPR_PERF_CODE_ROWS`, or one failed row saying why there are none.
pub(super) fn code_rows() -> Vec<Row> {
    let failed = |why: String| {
        vec![row(
            "Code-property rows (AC-BUD-01, AC-BUD-03, AC-PERF-02, AC-PERF-03, AC-PERF-04)",
            "the timer and frame tests pass",
            why,
            Verdict::Fail,
            "`just perf-budget` runs them before the release run",
        )]
    };
    let Some(path) = std::env::var_os("ZOOKEEPR_PERF_CODE_ROWS").filter(|v| !v.is_empty()) else {
        return failed("not run: `ZOOKEEPR_PERF_CODE_ROWS` is unset".to_owned());
    };
    match fs::read_to_string(&path)
        .map_err(|e| e.to_string())
        .and_then(|t| parse_code_rows(&t))
    {
        Ok(rows) => rows,
        Err(e) => failed(format!("{}: {e}", Path::new(&path).display())),
    }
}

// ---- timed waits (`/proc/<pid>/task/<tid>/syscall`) --------------------------------------------------------------

/// What a thread's `/proc/<pid>/task/<tid>/syscall` line says about its wait (x86-64 syscall numbers).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Wait {
    /// On a CPU or between system calls.
    Running,
    /// Blocked with no deadline (or in a call that cannot carry one), by system call number.
    Untimed(u64),
    /// Blocked until a deadline: an armed timer, by system call name.
    Timed(&'static str),
}

/// Classifies one `syscall` line: `running`, `-1 sp pc`, or `nr arg0 … arg5 sp pc` with hex arguments.
pub(super) fn wait_of(line: &str) -> Wait {
    let mut parts = line.split_whitespace();
    let Some(Ok(nr)) = parts.next().map(str::parse::<u64>) else {
        return Wait::Running;
    };
    let args: Vec<u64> = parts
        .take(6)
        .map(|a| u64::from_str_radix(a.trim_start_matches("0x"), 16).unwrap_or(0))
        .collect();
    let arg = |i: usize| args.get(i).copied().unwrap_or(0);
    // A millisecond timeout argument is a C `int`: the low 32 bits, -1 for none.
    let ms = |i: usize| arg(i) as u32 as i32;
    let timed = match nr {
        // futex: FUTEX_WAIT, _LOCK_PI, _WAIT_BITSET, _WAIT_REQUEUE_PI, _LOCK_PI2 with a timeout pointer.
        202 => matches!(arg(1) & 0x7f, 0 | 6 | 9 | 11 | 13) && arg(3) != 0,
        // futex_waitv, ppoll, epoll_pwait2, select, pselect6, rt_sigtimedwait: a timeout pointer.
        449 | 441 => arg(3) != 0,
        271 | 128 => arg(2) != 0,
        23 | 270 => arg(4) != 0,
        7 => ms(2) > 0,
        232 | 281 => ms(3) > 0,
        35 | 230 => true,
        _ => false,
    };
    let name = match nr {
        202 => "futex",
        449 => "futex_waitv",
        441 => "epoll_pwait2",
        271 => "ppoll",
        128 => "rt_sigtimedwait",
        23 => "select",
        270 => "pselect6",
        7 => "poll",
        232 => "epoll_wait",
        281 => "epoll_pwait",
        _ => "nanosleep",
    };
    if timed { Wait::Timed(name) } else { Wait::Untimed(nr) }
}

/// The threads of one process caught in a timed wait in any of the samples: `(thread name, system call)` lines,
/// sorted and deduplicated. `samples` holds, per sample, `(thread name, syscall line)` of every thread.
pub(super) fn timed_threads(samples: &[Vec<(String, String)>]) -> Vec<String> {
    let mut out: Vec<String> = samples
        .iter()
        .flatten()
        .filter_map(|(name, line)| match wait_of(line) {
            Wait::Timed(call) => Some(format!("{name} ({call})")),
            _ => None,
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The AC-BUD-01 row of one process from [`timed_threads`]: `threads` is how many it has.
pub(super) fn timed_row(label: &str, timed: &[String], threads: usize, note: &str) -> Row {
    let measured = if timed.is_empty() {
        format!("0 of {threads} threads in a timed wait")
    } else {
        format!(
            "{} of {threads} threads in a timed wait: {}",
            timed.len(),
            timed.join(", ")
        )
    };
    row(
        &format!("{label}: timers armed while idle (AC-BUD-01)"),
        "0",
        measured,
        gate(timed.is_empty()),
        note,
    )
}

// ---- the report ----------------------------------------------------------------------------------------------------

/// Adds a failed "not measured" row for every PLAN row nothing in `rows` names.
fn cover(mut rows: Vec<Row>) -> Vec<Row> {
    for p in &PLAN {
        if summary(&rows, p.ids).is_none() {
            rows.push(row(
                &format!("{} ({})", p.metric, p.ids.join(", ")),
                p.target,
                "not measured".to_owned(),
                Verdict::Fail,
                "no row of this run or of the pending list covers it",
            ));
        }
    }
    rows
}

fn summary_table(rows: &[Row]) -> String {
    let mut out = "| PLAN row | Target | Criteria | Verdict |\n|---|---|---|---|\n".to_owned();
    for p in &PLAN {
        let verdict = summary(rows, p.ids).map_or("not measured", verdict_text);
        out += &format!("| {} | {} | {} | {verdict} |\n", p.metric, p.target, p.ids.join(", "));
    }
    out
}

/// Writes the dated report of `rows` (plus `pending`) to `path`, then fails on any failed row.
pub(super) fn write_report(
    path: &Path,
    platform: &str,
    machine: &[(&str, String)],
    rows: Vec<Row>,
    pending: Vec<Row>,
    k: &Knobs,
) {
    let mut rows = rows;
    rows.extend(code_rows());
    rows.extend(pending);
    let rows = cover(rows);
    let detail = render(platform, machine, &rows, k);
    let doc = format!(
        "# Budget verification, {platform}\n\n\
         Written by `just perf-budget` (M5.X5) on the release build; the method of each measured row is in\n\
         [`docs/perf.md`](../perf.md), the budgets are PLAN §Performance budgets. Conditions: terminal 130×48, the\n\
         seeded ANSI mix filling the scrollback to its cap, memory read after a {settle} s settle (max of {runs}\n\
         runs), idle over {IDLE_WINDOWS} × {idle} s windows, latencies over {samples} samples (p50, p95; pass on\n\
         p95). `human-pending` rows need hardware or hands this run does not have.\n\n\
         ## Summary\n\n{summary}\n## Rows\n\n{detail}",
        settle = k.settle.as_secs(),
        runs = k.runs,
        idle = k.idle.as_secs(),
        samples = k.samples,
        summary = summary_table(&rows),
    );
    println!("{doc}");
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).must(format!("create {}", dir.display()));
    }
    fs::write(path, doc).must(format!("write {}", path.display()));
    let failed: Vec<String> = rows
        .iter()
        .filter(|r| r.verdict == Verdict::Fail)
        .map(|r| format!("- {}: {} (budget {})", r.metric, r.measured, r.budget))
        .collect();
    assert!(
        failed.is_empty(),
        "over budget or not measured ({} written):\n{}",
        path.display(),
        failed.join("\n")
    );
}

#[test]
fn a_plan_row_takes_the_worst_verdict_of_the_rows_naming_it() {
    let r = |metric: &str, v| row(metric, "b", String::new(), v, "n");
    let rows = [
        r("a (AC-BUD-01)", Verdict::Pass),
        r("b (AC-BUD-01, AC-BUD-03)", Verdict::Pending),
        r("c (AC-BUD-02)", Verdict::Pass),
        r("d (AC-BUD-02)", Verdict::Record),
        r("e (D25a, AC-BUD-05)", Verdict::Record),
        r("f (AC-BUD-10)", Verdict::Fail),
        r("g (AC-BUD-10)", Verdict::Pass),
    ];
    assert_eq!(summary(&rows, &["AC-BUD-01"]), Some(Verdict::Pending));
    assert_eq!(summary(&rows, &["AC-BUD-03"]), Some(Verdict::Pending));
    assert_eq!(summary(&rows, &["AC-BUD-02"]), Some(Verdict::Pass));
    assert_eq!(summary(&rows, &["AC-BUD-05"]), Some(Verdict::Record));
    assert_eq!(summary(&rows, &["AC-BUD-10"]), Some(Verdict::Fail));
    assert_eq!(summary(&rows, &["AC-BUD-1"]), None, "AC-BUD-1 is not AC-BUD-10");
    assert_eq!(summary(&rows, &["AC-BUD-04", "AC-BUD-02"]), Some(Verdict::Pass));
    assert_eq!(summary(&rows, &["AC-BUD-04"]), None);
}

#[test]
fn every_uncovered_plan_row_fails_as_not_measured() {
    let rows = cover(vec![row("x (AC-BUD-04)", "b", String::new(), Verdict::Pass, "n")]);
    assert_eq!(rows.len(), PLAN.len());
    let failed = rows.iter().filter(|r| r.verdict == Verdict::Fail).count();
    assert_eq!(failed, PLAN.len() - 1);
    assert!(
        rows.iter()
            .any(|r| r.metric == "Keypress → photon (AC-BUD-18)" && r.measured == "not measured")
    );
}

#[test]
fn code_rows_parse_or_say_what_is_wrong() {
    let rows =
        parse_code_rows("AC-BUD-03\tPASS\tUnfocused usage\t0 timers\tac_usage_08\n\nAC-PERF-02\tFAIL\tSpin\tnone\tt\n")
            .must("parsed");
    assert_eq!(rows.len(), 2);
    assert_eq!(
        (
            rows[0].metric.as_str(),
            rows[0].budget.as_str(),
            rows[0].verdict,
            rows[0].note.as_str()
        ),
        ("Unfocused usage (AC-BUD-03)", "0 timers", Verdict::Pass, "ac_usage_08")
    );
    assert_eq!(rows[1].verdict, Verdict::Fail);
    assert!(parse_code_rows("AC-BUD-01\tOK\tm\tb\te").is_err());
    assert!(parse_code_rows("AC-BUD-01\tPASS\tm\tb").is_err());
}

#[test]
fn syscall_lines_classify_timed_and_untimed_waits() {
    let line = |nr: u64, args: [u64; 6]| {
        let a: Vec<String> = args.iter().map(|a| format!("{a:#x}")).collect();
        format!("{nr} {} 0x7ffc 0x7f00", a.join(" "))
    };
    assert_eq!(wait_of("running"), Wait::Running);
    assert_eq!(wait_of("-1 0x7ffc 0x7f00"), Wait::Running);
    // futex: FUTEX_WAIT_BITSET|PRIVATE without and with a timeout; FUTEX_WAIT|PRIVATE|CLOCK_REALTIME timed;
    // FUTEX_WAKE never waits.
    assert_eq!(
        wait_of(&line(202, [1, 0x89, 0, 0, 0, u64::from(u32::MAX)])),
        Wait::Untimed(202)
    );
    assert_eq!(wait_of(&line(202, [1, 0x89, 0, 0x7ff0, 0, 0])), Wait::Timed("futex"));
    assert_eq!(wait_of(&line(202, [1, 0x180, 0, 0x7ff0, 0, 0])), Wait::Timed("futex"));
    for op in [6, 11, 13] {
        assert_eq!(
            wait_of(&line(202, [1, op, 0, 0x7ff0, 0, 0])),
            Wait::Timed("futex"),
            "op {op}"
        );
    }
    assert_eq!(wait_of(&line(202, [1, 0x81, 1, 0x7ff0, 0, 0])), Wait::Untimed(202));
    // Millisecond timeouts: -1 (none, as 32 or 64 bits) and 0 (no wait) are untimed.
    for nr in [232, 281] {
        assert_eq!(wait_of(&line(nr, [3, 0x7ff0, 8, u64::MAX, 0, 0])), Wait::Untimed(nr));
        assert_eq!(wait_of(&line(nr, [3, 0x7ff0, 8, 0xffff_ffff, 0, 0])), Wait::Untimed(nr));
        assert_eq!(wait_of(&line(nr, [3, 0x7ff0, 8, 0, 0, 0])), Wait::Untimed(nr));
        assert!(matches!(wait_of(&line(nr, [3, 0x7ff0, 8, 16, 0, 0])), Wait::Timed(_)));
    }
    assert_eq!(wait_of(&line(7, [0x7ff0, 2, u64::MAX, 0, 0, 0])), Wait::Untimed(7));
    assert_eq!(wait_of(&line(7, [0x7ff0, 2, 0, 0, 0, 0])), Wait::Untimed(7));
    assert_eq!(wait_of(&line(7, [0x7ff0, 2, 100, 0, 0, 0])), Wait::Timed("poll"));
    // Timeout pointers, each at its own argument.
    for (nr, at, name) in [
        (449, 3, "futex_waitv"),
        (441, 3, "epoll_pwait2"),
        (271, 2, "ppoll"),
        (128, 2, "rt_sigtimedwait"),
        (23, 4, "select"),
        (270, 4, "pselect6"),
    ] {
        let mut args = [9u64; 6];
        args[at] = 0;
        assert_eq!(wait_of(&line(nr, args)), Wait::Untimed(nr), "{name} without a timeout");
        args[at] = 0x7ff0;
        assert_eq!(wait_of(&line(nr, args)), Wait::Timed(name));
    }
    assert_eq!(wait_of(&line(35, [0x7ff0, 0, 0, 0, 0, 0])), Wait::Timed("nanosleep"));
    assert_eq!(wait_of(&line(230, [0; 6])), Wait::Timed("nanosleep"));
    assert_eq!(wait_of(&line(0, [3, 0x7ff0, 65536, 0, 0, 0])), Wait::Untimed(0));
}

#[test]
fn timed_threads_name_each_timed_thread_once() {
    let s = |rows: &[(&str, &str)]| -> Vec<(String, String)> {
        rows.iter().map(|(n, l)| ((*n).to_owned(), (*l).to_owned())).collect()
    };
    let samples = [
        s(&[
            ("main", "232 0x3 0x7ff0 0x8 0xffffffff 0x0 0x0 0x1 0x2"),
            ("pool", "230 0x1 0x0 0x7ff0 0x0 0x0 0x0 0x1 0x2"),
        ]),
        s(&[("main", "running"), ("pool", "230 0x1 0x0 0x7ff0 0x0 0x0 0x0 0x1 0x2")]),
        s(&[("io", "202 0x1 0x89 0x0 0x7ff0 0x0 0x0 0x1 0x2")]),
    ];
    let timed = timed_threads(&samples);
    assert_eq!(timed, ["io (futex)", "pool (nanosleep)"]);
    assert_eq!(timed_row("Daemon", &[], 4, "n").verdict, Verdict::Pass);
    let r = timed_row("App", &timed, 9, "n");
    assert_eq!(
        (r.verdict, r.measured.as_str()),
        (
            Verdict::Fail,
            "2 of 9 threads in a timed wait: io (futex), pool (nanosleep)"
        )
    );
}
