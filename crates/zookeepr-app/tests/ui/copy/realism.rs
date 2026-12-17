//! COPY fixture strings are realistic (AC-COPY-07).

use super::*;

use crate::harness::ui_dir;

fn walk_fixture(
    value: &toml::Value,
    key: &str,
    file: &str,
    now: Option<i64>,
    round_checked: bool,
    bad: &mut Vec<String>,
) {
    let markers = copy_list("realism_forbidden");
    match value {
        toml::Value::String(s) => {
            let lower = s.to_lowercase();
            bad.extend(
                markers
                    .iter()
                    .filter(|m| lower.contains(m.as_str()))
                    .map(|m| format!("{file}: {key} {s:?} has {m:?}")),
            );
            if key == "account" && !copy_list("fixture_accounts").contains(s) {
                bad.push(format!("{file}: account {s:?} is not a copy.fixture_accounts entry"));
            }
            if round_checked
                && key == "since"
                && let (Some(now), Some(then)) = (now, minutes(s))
            {
                let age = now - then;
                if (10..60).contains(&age) && age % 10 == 0 {
                    bad.push(format!("{file}: since {s:?} shows a round {age}m"));
                }
            }
        }
        toml::Value::Integer(n) if round_checked && ["used_pct", "ahead", "behind"].contains(&key) => {
            if *n >= 10 && n % 10 == 0 {
                bad.push(format!("{file}: {key} = {n} is a multiple of 10"));
            }
        }
        toml::Value::Array(items) => items
            .iter()
            .for_each(|v| walk_fixture(v, key, file, now, round_checked, bad)),
        toml::Value::Table(t) => t
            .iter()
            .for_each(|(k, v)| walk_fixture(v, k, file, now, round_checked, bad)),
        _ => {}
    }
}

#[test]
fn ac_copy_07_fixture_strings_are_realistic() {
    case(
        "ac_copy_07_fixture_strings_are_realistic",
        Some("AC-COPY-07"),
        "c3-main",
        "unit",
        || {
            let dir = ui_dir().join("fixtures");
            let mut files: Vec<std::path::PathBuf> = std::fs::read_dir(&dir)
                .expect("fixtures")
                .chain(std::fs::read_dir(dir.join("scenarios")).expect("scenarios"))
                .filter_map(|e| Some(e.ok()?.path()))
                .filter(|p| p.extension().is_some_and(|e| e == "toml"))
                .collect();
            files.sort();
            assert!(files.len() > 3, "no fixture files under {}", dir.display());
            let mut bad = Vec::new();
            for path in files {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
                let table: toml::Table = toml::from_str(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
                let now = table
                    .get("clock")
                    .and_then(|c| c.get("now"))
                    .and_then(|n| n.as_str())
                    .and_then(minutes)
                    .or_else(|| minutes("2026-12-13T14:32:00+00:00"));
                // `s-usage-thresholds` sits on the 80 % / 90 % boundaries by design.
                let round_checked = name != "s-usage-thresholds.toml";
                walk_fixture(&toml::Value::Table(table), "", &name, now, round_checked, &mut bad);
            }
            assert!(bad.is_empty(), "fixture realism (AC-COPY-07): {bad:#?}");
        },
    );
}
