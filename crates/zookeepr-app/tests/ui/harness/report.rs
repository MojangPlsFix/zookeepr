//! Results, timings and the HTML report (TEST-PLAN §6): `target/ui-report/{index.html,results.json}` when
//! `ZOOKEEPR_TEST_UI_REPORT=1`, shot dumps for `just ui-shots`, and per-test timings for `just ui-test`.
//!
//! Each test body runs inside [`case`], which times it, enforces `limits.max_test_ms`, records the result and
//! turns a `skipped(backend)` panic into a recorded skip. libtest has no suite teardown, so the recipes build
//! `index.html` afterwards with the ignored `ui_report_index` test, which also writes `compare/<scenario>.png`:
//! the render at scale 1 left of its mockup, for every scenario with a `docs/mockups/png/<scenario>.png`.

use std::{
    cell::RefCell,
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    path::{Path, PathBuf},
    sync::Once,
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use super::{
    env_var,
    golden::Diff,
    platform,
    render::{Backend, Shot},
    repo_root,
    scenario::{Fixture, Scenario},
    spec::Spec,
    target_dir,
};

pub fn report_enabled() -> bool {
    env_var("ZOOKEEPR_TEST_UI_REPORT").is_some_and(|v| v != "0")
}

pub fn report_dir() -> PathBuf {
    target_dir().join("ui-report")
}

/// `target/ui-timings/`: one file per test plus `adapter.txt`, read by `just ui-test`.
pub fn timings_dir() -> PathBuf {
    target_dir().join("ui-timings")
}

/// `target/ui-shots/<platform>/` (`just ui-shots`).
pub fn shots_dir() -> PathBuf {
    target_dir().join("ui-shots").join(platform())
}

#[derive(Default)]
struct CaseState {
    advisories: Vec<String>,
    images: Vec<(String, String)>,
    /// Time in [`untimed`] sections, not counted against the budget.
    untimed: Duration,
}

thread_local! {
    static CURRENT: RefCell<Option<CaseState>> = const { RefCell::new(None) };
}

fn with_case(f: impl FnOnce(&mut CaseState)) {
    CURRENT.with(|current| {
        if let Some(state) = current.borrow_mut().as_mut() {
            f(state);
        }
    });
}

/// Runs `f` outside the case's time budget (TEST-PLAN §8): only for one-time setup every case of the process
/// shares (a data base's FakeCore, seeded and started once) and for waiting while another case holds a shared
/// resource (a FakeCore's one connected app, a real core's turn) or while the cores run `git` on their own
/// (`Driver::settle_cores`). The case's own work stays timed.
pub fn untimed<T>(f: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let out = f();
    with_case(|state| state.untimed += start.elapsed());
    out
}

fn ensure_parent(path: &Path) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap_or_else(|e| panic!("create {}: {e}", parent.display()));
    }
}

fn write(path: &Path, bytes: &[u8]) {
    ensure_parent(path);
    std::fs::write(path, bytes).unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
}

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
        .unwrap_or_else(|| "panic".into())
}

/// Runs one UI test body: `name` is the test function, `ac` its criterion (or `None` for harness self-tests).
pub fn case(name: &str, ac: Option<&str>, scenario: &str, method: &str, body: impl FnOnce()) {
    CURRENT.with(|current| *current.borrow_mut() = Some(CaseState::default()));
    let started = Instant::now();
    let outcome = catch_unwind(AssertUnwindSafe(body));
    let state = CURRENT.with(|current| current.borrow_mut().take()).unwrap_or_default();
    let ms = started.elapsed().saturating_sub(state.untimed).as_millis() as u64;
    // The limit is that of the optimized build `ui-linux` makes. The everyday build is not, and shares its machine.
    let slack = if cfg!(unoptimized) { 3 } else { 1 };
    let budget = Spec::get().limits.max_test_ms * slack;
    let (panic, payload) = match outcome {
        Ok(()) => (None, None),
        Err(payload) => (Some(panic_message(payload.as_ref())), Some(payload)),
    };
    let (result, message) = classify(ms, budget, panic.as_deref(), &state.advisories);
    let payload = payload.filter(|_| result == "fail" && panic.is_some());
    write(&timings_dir().join(name), format!("{ms} {name}\n").as_bytes());
    if report_enabled() {
        let record = json!({
            "test": name, "ac": ac, "scenario": scenario, "method": method,
            "result": result, "message": message, "ms": ms,
            "images": state.images.iter().map(|(kind, path)| json!({"kind": kind, "path": path})).collect::<Vec<_>>(),
        });
        let text = serde_json::to_string_pretty(&record).unwrap_or_default();
        write(
            &report_dir().join("cases").join(format!("{name}.json")),
            text.as_bytes(),
        );
    }
    if let Some(payload) = payload {
        resume_unwind(payload);
    }
    assert!(result != "fail", "{name}: {message} (TEST-PLAN §8)");
}

/// A case's recorded result (ACCEPTANCE §Status classes) and message. A test over `max_test_ms` fails as
/// "slow" (AC-PERF-11, TEST-PLAN §8); a `skipped(backend)` panic is a per-job note, not a failure.
pub fn classify(ms: u64, budget: u64, panic: Option<&str>, advisories: &[String]) -> (&'static str, String) {
    match panic {
        Some(message) if message.starts_with("skipped(backend)") => ("skipped(backend)", message.to_string()),
        Some(message) => ("fail", message.to_string()),
        None if ms > budget => ("fail", format!("slow: {ms} ms > max_test_ms {budget}")),
        None if !advisories.is_empty() => ("advisory", advisories.join("; ")),
        None => ("pass", String::new()),
    }
}

/// Marks the current case advisory (an unapproved golden) unless it fails.
pub fn advisory(message: &str) {
    with_case(|state| state.advisories.push(message.to_string()));
}

/// A newly rendered shot: dumped for `just ui-shots` and into the report.
pub fn shot_rendered(shot: &Shot) {
    if env_var("ZOOKEEPR_TEST_UI_SHOTS").is_some() {
        shot.save(&shots_dir());
    }
    if report_enabled() {
        shot.save(&report_dir().join("shots"));
    }
}

/// Attaches a (possibly cached) shot to the current case's report entry.
pub fn attach_shot(shot: &Shot) {
    if report_enabled() && shot.image.is_some() {
        with_case(|state| {
            state
                .images
                .push(("render".into(), format!("shots/{}", shot.file_name())))
        });
    }
}

/// The backend/adapter line, written once per test binary.
pub fn record_adapter(backend: Backend, adapter: &str) {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let line = format!(
            "backend={} adapter={}\n",
            backend.name(),
            if adapter.is_empty() { "none" } else { adapter }
        );
        write(&timings_dir().join("adapter.txt"), line.as_bytes());
    });
}

/// Scan failures as a red heat-map over the dimmed shot.
pub fn scan_heatmap(shot: &Shot, points: &[(u32, u32)]) {
    if !report_enabled() || points.is_empty() {
        return;
    }
    let Some(image) = &shot.image else { return };
    let mut map = image.clone();
    for p in map.pixels_mut() {
        p.0 = [p.0[0] / 4, p.0[1] / 4, p.0[2] / 4, 255];
    }
    for &(x, y) in points {
        map.put_pixel(x, y, image::Rgba([255, 0, 0, 255]));
    }
    let name = format!("heatmaps/{}", shot.file_name());
    let path = report_dir().join(&name);
    ensure_parent(&path);
    map.save(&path)
        .unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
    with_case(|state| state.images.push(("heatmap".into(), name)));
}

pub fn golden_diff(shot: &Shot, diff: &Diff) {
    if !report_enabled() {
        return;
    }
    let name = format!("diffs/{}", shot.file_name());
    let path = report_dir().join(&name);
    ensure_parent(&path);
    diff.image
        .save(&path)
        .unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
    with_case(|state| state.images.push(("diff".into(), name)));
}

fn git_rev() -> String {
    std::process::Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .current_dir(repo_root())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_else(|| "unknown".into())
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn mockup_path(scenario: &str) -> PathBuf {
    repo_root().join("docs/mockups/png").join(format!("{scenario}.png"))
}

/// Gap between the render and the mockup in a comparison, filled with `colors.line_strong`.
const COMPARE_GAP: u32 = 16;

/// `compare/<scenario>.png` for every fixture with a mockup: its render at scale 1 (the run's shot, else rendered
/// now), a gap, then the mockup. Skipped without pixels.
fn build_comparisons(dir: &Path) {
    for fixture in Fixture::all() {
        let mockup = mockup_path(&fixture.id);
        // A tray-only scene's mockup draws OS surfaces, not an app frame.
        if !mockup.is_file() || !fixture.visible() {
            continue;
        }
        let shot_path = dir.join("shots").join(format!("{}@1.png", fixture.id));
        if !shot_path.is_file() {
            let shot = Scenario::new(&fixture.id).scale(1.0).render();
            if shot.save(&dir.join("shots")).is_none() {
                continue;
            }
        }
        let open = |path: &Path| {
            image::open(path)
                .unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
                .to_rgba8()
        };
        let (render, mockup) = (open(&shot_path), open(&mockup));
        let [r, g, b] = Spec::get().color("line_strong").0;
        let mut out = image::RgbaImage::from_pixel(
            render.width() + COMPARE_GAP + mockup.width(),
            render.height().max(mockup.height()),
            image::Rgba([r, g, b, 255]),
        );
        image::imageops::replace(&mut out, &render, 0, 0);
        image::imageops::replace(&mut out, &mockup, i64::from(render.width() + COMPARE_GAP), 0);
        let path = dir.join("compare").join(format!("{}.png", fixture.id));
        ensure_parent(&path);
        out.save(&path)
            .unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
    }
}

/// Merges `cases/*.json` into `results.json` and `index.html` and writes the comparisons; returns the index path.
pub fn build_index() -> PathBuf {
    let dir = report_dir();
    build_comparisons(&dir);
    let mut cases: Vec<Value> = std::fs::read_dir(dir.join("cases"))
        .map(|entries| {
            entries
                .filter_map(|e| std::fs::read_to_string(e.ok()?.path()).ok())
                .filter_map(|text| serde_json::from_str(&text).ok())
                .collect()
        })
        .unwrap_or_default();
    cases.sort_by(|a, b| {
        (a["scenario"].as_str(), a["test"].as_str()).cmp(&(b["scenario"].as_str(), b["test"].as_str()))
    });
    let adapter = std::fs::read_to_string(timings_dir().join("adapter.txt"))
        .unwrap_or_default()
        .trim()
        .to_string();
    let header = json!({
        "os": std::env::consts::OS, "platform": platform(), "backend_adapter": adapter,
        "git_rev": git_rev(), "ui_spec_sha256": Spec::get().sha256,
    });
    let results = json!({ "header": header, "cases": cases });
    write(
        &dir.join("results.json"),
        serde_json::to_string_pretty(&results).unwrap_or_default().as_bytes(),
    );

    let mut html = String::from(
        "<!doctype html><meta charset=utf-8><title>zookeepr UI report</title><style>\
         body{background:#111;color:#ddd;font:13px system-ui;margin:24px}img{max-width:32vw;border:1px solid #333}\
         td,th{padding:2px 8px;text-align:left}.pass{color:#6c6}.fail{color:#f66}.advisory{color:#fc6}\
         section{margin:24px 0}figure{display:inline-block;margin:0 8px 0 0}</style>",
    );
    html.push_str(&format!(
        "<h1>zookeepr UI report</h1><p>{}</p>",
        escape(&header.to_string())
    ));
    let mut scenarios: Vec<&str> = cases.iter().filter_map(|c| c["scenario"].as_str()).collect();
    scenarios.dedup();
    for scenario in scenarios {
        html.push_str(&format!("<section><h2>{}</h2>", escape(scenario)));
        let mockup = mockup_path(scenario);
        if mockup.exists() {
            html.push_str(&format!(
                "<figure><img src=\"{}\"><figcaption>mockup</figcaption></figure>",
                escape(&mockup.display().to_string())
            ));
        }
        let mut seen = Vec::new();
        for case in cases.iter().filter(|c| c["scenario"] == scenario) {
            for image in case["images"].as_array().into_iter().flatten() {
                let path = image["path"].as_str().unwrap_or_default();
                if !seen.contains(&path) {
                    seen.push(path);
                    html.push_str(&format!(
                        "<figure><img src=\"{}\"><figcaption>{} {}</figcaption></figure>",
                        escape(path),
                        escape(image["kind"].as_str().unwrap_or_default()),
                        escape(path)
                    ));
                }
            }
        }
        html.push_str(
            "<table><tr><th>test</th><th>AC</th><th>method</th><th>result</th><th>ms</th><th>message</th></tr>",
        );
        for case in cases.iter().filter(|c| c["scenario"] == scenario) {
            let result = case["result"].as_str().unwrap_or_default();
            html.push_str(&format!(
                "<tr><td>{}</td><td>{}</td><td>{}</td><td class=\"{}\">{}</td><td>{}</td><td>{}</td></tr>",
                escape(case["test"].as_str().unwrap_or_default()),
                escape(case["ac"].as_str().unwrap_or("—")),
                escape(case["method"].as_str().unwrap_or_default()),
                escape(result.split('(').next().unwrap_or(result)),
                escape(result),
                case["ms"],
                escape(case["message"].as_str().unwrap_or_default()),
            ));
        }
        html.push_str("</table></section>");
    }
    let index = dir.join("index.html");
    write(&index, html.as_bytes());
    index
}

#[cfg(test)]
mod tests {
    use super::classify;

    #[test]
    fn ac_perf_11_slow_test_fails_and_skips_do_not() {
        assert_eq!(classify(2001, 2000, None, &[]).0, "fail");
        assert!(classify(2001, 2000, None, &[]).1.starts_with("slow"));
        assert_eq!(classify(2000, 2000, None, &[]).0, "pass");
        assert_eq!(classify(10, 2000, None, &["unapproved".into()]).0, "advisory");
        assert_eq!(
            classify(10, 2000, Some("skipped(backend): no pixels"), &[]).0,
            "skipped(backend)"
        );
        assert_eq!(classify(10, 2000, Some("assertion failed"), &[]).0, "fail");
        // A slow failing test reports its failure, not the budget.
        assert_eq!(classify(5000, 2000, Some("boom"), &[]).1, "boom");
    }
}
