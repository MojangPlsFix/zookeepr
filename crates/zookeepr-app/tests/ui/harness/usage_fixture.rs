//! The usage readings a scenario shows (FIXTURES §2 `[[usage]]`, §7.7): its data base's rows, each replaced by a
//! row of the same environment and provider from the scenarios it extends (the farthest first, then its own), as
//! the selected environment's core reports them (`zookeepr_proto::usage::Reading`).
//!
//! A real core cannot hold them: it drops a window whose reset has passed by its wall clock, and the fixture
//! readings are dated at the fixtures' clock (2026-12-13). FakeCore therefore delivers them to the connected app as
//! its core's `usage.changed` event (`fake_core::connect`).
//!
//! Row fields: `env`, `provider`, `account`, `fetched_at` (the check and observation time), `windows` (`key`,
//! `label`, `used_pct`, `resets_at`), and for an error `status`, `failure` (snake case, as on the wire) and
//! `message`; `others`, the provider's accounts not in use (`account`, `fetched_at`, `windows`). A scenario's second state lives in `[[usage_b]]` rows (`s-usage-thresholds` state B).

use serde_json::{Value, json};
use zookeepr_app::vm::usage::window_label;
use zookeepr_proto::usage::{Reading, WinKind};

use super::{scenario::Fixture, ui_dir};

/// The window kind of a fixture row's `key`; panics on a key the fixtures do not use.
fn kind(key: &str) -> WinKind {
    match key {
        "five_hour" => WinKind::FiveHour,
        "weekly" => WinKind::Weekly,
        "monthly" => WinKind::Monthly,
        "premium" => WinKind::Bucket("AIC".into()),
        "chat" => WinKind::Bucket("Chat".into()),
        "completions" => WinKind::Bucket("Completions".into()),
        other => match other.strip_prefix("weekly_") {
            Some(model) => WinKind::ModelWeekly(model.into()),
            None => panic!("usage fixture: unknown window key {other:?}"),
        },
    }
}

/// Days from 1970-01-01 to a civil date (Howard Hinnant's `days_from_civil`).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Unix ms of an RFC 3339 stamp `YYYY-MM-DDTHH:MM:SS±HH:MM` (the fixtures' only form).
pub fn unix_ms(stamp: &str) -> i64 {
    let n = |range: std::ops::Range<usize>| -> i64 {
        stamp
            .get(range)
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(|| panic!("usage fixture: bad time {stamp:?}"))
    };
    let days = days_from_civil(n(0..4), n(5..7), n(8..10));
    let offset = (n(20..22) * 60 + n(23..25)) * if &stamp[19..20] == "-" { -1 } else { 1 };
    ((days * 86_400 + n(11..13) * 3600 + n(14..16) * 60 + n(17..19)) - offset * 60) * 1000
}

/// The windows of a fixture row or of one of its other accounts. A window's `label` must be what the app paints for its key (AC-USAGE-06).
fn windows(row: &toml::Table) -> Vec<Value> {
    row.get("windows")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .map(|w| {
            let field = |key: &str| {
                w.get(key)
                    .unwrap_or_else(|| panic!("usage fixture window without {key}"))
            };
            let kind = kind(field("key").as_str().unwrap_or_default());
            assert_eq!(
                field("label").as_str(),
                Some(window_label(&kind).as_str()),
                "usage fixture: the label of {kind:?}"
            );
            let mut window = json!({
                "kind": kind,
                "used_pct": field("used_pct").as_integer().unwrap_or_default(),
                "window_min": 0,
            });
            if let Some(at) = w.get("resets_at").and_then(toml::Value::as_str) {
                window["resets_at_ms"] = json!(unix_ms(at));
            }
            window
        })
        .collect()
}

/// A fixture row as the core's reading.
fn reading(row: &toml::Table) -> Reading {
    let text = |key: &str| row.get(key).and_then(toml::Value::as_str);
    let fetched = text("fetched_at").map_or(0, unix_ms);
    let others: Vec<Value> = rows(row, "others")
        .iter()
        .map(|other| {
            let text = |key: &str| {
                let value = other.get(key).and_then(toml::Value::as_str);
                value.unwrap_or_else(|| panic!("usage fixture account without {key}"))
            };
            json!({
                "account": text("account"),
                "account_label": text("account"),
                "windows": windows(other),
                "observed_at_ms": unix_ms(text("fetched_at")),
            })
        })
        .collect();
    let mut value = json!({
        "provider": text("provider").expect("usage fixture row without provider"),
        "env": text("env").expect("usage fixture row without env"),
        "windows": windows(row),
        "others": others,
        "status": text("status").unwrap_or("ok"),
        "source": "claude_oauth",
        "observed_at_ms": fetched,
        "checked_at_ms": fetched,
    });
    if let Some(account) = text("account") {
        value["account"] = json!(account);
        value["account_label"] = json!(account);
    }
    if let Some(failure) = text("failure") {
        value["failure"] = json!(failure);
    }
    if let Some(message) = text("message") {
        value["message"] = json!(message);
    }
    serde_json::from_value(value).unwrap_or_else(|e| panic!("usage fixture row {row}: {e}"))
}

fn rows(table: &toml::Table, key: &str) -> Vec<toml::Table> {
    table
        .get(key)
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|row| row.as_table().cloned())
        .collect()
}

/// Replaces (or adds) each of `over`'s rows in `rows` by environment and provider.
fn overlay(rows: &mut Vec<toml::Table>, over: Vec<toml::Table>) {
    let key = |row: &toml::Table| (row.get("env").cloned(), row.get("provider").cloned());
    for row in over {
        match rows.iter().position(|r| key(r) == key(&row)) {
            Some(at) => rows[at] = row,
            None => rows.push(row),
        }
    }
}

/// The scenario's rows: its data base's, overlaid by each scenario of its chain (the farthest first).
fn chain_rows(id: &str, key: &str) -> Vec<toml::Table> {
    let fixture = Fixture::load(id);
    let mut rows = match fixture.base.as_deref() {
        Some(base) if ui_dir().join("fixtures").join(format!("{base}.toml")).is_file() => {
            let path = ui_dir().join("fixtures").join(format!("{base}.toml"));
            let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
            let table: toml::Table = toml::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            self::rows(&table, "usage")
        }
        Some(base) => chain_rows(base, "usage"),
        None => Vec::new(),
    };
    overlay(&mut rows, self::rows(&Fixture::raw(id), key));
    rows
}

/// The selected environment's readings of scenario `id` (its data base's `[app] selected_env`).
pub fn selected(id: &str) -> Vec<Reading> {
    of(id, &selected_env(id), "usage")
}

/// Environment `env`'s readings of scenario `id`, from its `[[<key>]]` rows over the chain's `[[usage]]`.
pub fn of(id: &str, env: &str, key: &str) -> Vec<Reading> {
    chain_rows(id, key)
        .iter()
        .filter(|row| row.get("env").and_then(toml::Value::as_str) == Some(env))
        .map(reading)
        .collect()
}

/// The data base's `[app] selected_env` of scenario `id`; empty without a data base.
pub fn selected_env(id: &str) -> String {
    let Some(base) = Fixture::load(id).data_base() else {
        return String::new();
    };
    let path = ui_dir().join("fixtures").join(format!("{base}.toml"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    let table: toml::Table = toml::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    table
        .get("app")
        .and_then(|app| app.get("selected_env"))
        .and_then(toml::Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// A `usage.changed` event carrying `readings`, as the selected core's link would deliver it.
pub fn changed(readings: &[Reading]) -> zookeepr_app::conn::Item {
    use zookeepr_proto::msg::{DaemonMsg, Event, EventBody};
    zookeepr_app::conn::Item::Msg(DaemonMsg::Event(Event {
        seq: 20_000,
        body: EventBody::UsageChanged {
            env: "native".into(),
            readings: serde_json::to_value(readings).expect("readings json"),
        },
    }))
}
