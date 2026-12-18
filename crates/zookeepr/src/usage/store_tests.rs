use serde_json::{Value, json};
use zookeepr_proto::usage::{AccountKey, Source, Status, WinKind, Window};

use super::*;
use crate::store::{Parsed, parse, to_bytes};

const NOW: i64 = 1_700_000_000_000;

fn reading(provider: Provider) -> Reading {
    Reading {
        provider,
        env: EnvId::Native,
        account: Some(AccountKey("acct".into())),
        account_label: Some("me@example.com".into()),
        plan: Some("max".into()),
        windows: vec![Window {
            kind: WinKind::Weekly,
            used_pct: 12.0,
            window_min: 10_080,
            resets_at_ms: Some(NOW + 1_000_000),
        }],
        status: Status::Ok,
        failure: None,
        message: None,
        source: Source::ClaudeOauth,
        observed_at_ms: NOW,
        checked_at_ms: NOW,
        retry_at_ms: None,
    }
}

#[test]
fn file_round_trips_through_the_store_codec() {
    let mut state = UsageState::new(EnvId::Native);
    state.ingest(reading(Provider::Claude), NOW);
    state.set_backoff(
        Provider::Codex,
        Backoff {
            fail_streak: 3,
            retry_at_ms: Some(NOW + 500),
        },
    );
    let file = UsageFile::of(&state);
    let bytes = to_bytes(&file).unwrap();
    let Parsed::Ok { value, migrated, .. } = parse::<UsageFile>(&bytes, &SCHEMA) else {
        panic!("a file this build wrote must parse");
    };
    assert_eq!(migrated, None);
    assert_eq!(value, file);
    assert_eq!(value.into_state(&EnvId::Native, NOW), state);
}

#[test]
fn file_has_no_credential_field_names() {
    let mut state = UsageState::new(EnvId::Native);
    for p in Provider::ALL {
        state.ingest(reading(p), NOW);
    }
    let json: Value = serde_json::to_value(UsageFile::of(&state)).unwrap();
    let text = json.to_string().to_lowercase();
    for word in ["token", "secret", "authorization", "bearer", "password", "credential"] {
        assert!(!text.contains(word), "{word} must not appear in usage.json: {text}");
    }
}

#[test]
fn backoff_is_flat_in_the_file() {
    let rec = BackoffRec {
        provider: Provider::Codex,
        backoff: Backoff {
            fail_streak: 2,
            retry_at_ms: Some(9),
        },
    };
    assert_eq!(
        serde_json::to_value(rec).unwrap(),
        json!({"provider": "codex", "fail_streak": 2, "retry_at_ms": 9})
    );
    let bare: BackoffRec = serde_json::from_value(json!({"provider": "claude", "fail_streak": 1})).unwrap();
    assert_eq!(bare.backoff.retry_at_ms, None);
}

#[test]
fn missing_lists_default_and_other_environment_loads_empty() {
    let file: UsageFile = serde_json::from_value(json!({"version": 1, "env": "native"})).unwrap();
    assert!(file.readings.is_empty() && file.backoff.is_empty());
    let mut state = UsageState::new(EnvId::Native);
    state.ingest(reading(Provider::Claude), NOW);
    let loaded = UsageFile::of(&state).into_state(&EnvId::Wsl("Ubuntu".into()), NOW);
    assert_eq!(loaded, UsageState::new(EnvId::Wsl("Ubuntu".into())));
}

#[test]
fn loading_ages_the_readings() {
    let mut state = UsageState::new(EnvId::Native);
    state.ingest(reading(Provider::Claude), NOW);
    let loaded = UsageFile::of(&state).into_state(&EnvId::Native, NOW + 1_000_000);
    assert!(loaded.reading(Provider::Claude).unwrap().windows.is_empty());
}

#[test]
fn save_waits_five_minutes_from_the_first_change() {
    let mut save = SavePolicy::default();
    assert!(!save.is_dirty());
    assert_eq!(save.deadline_ms(), None);
    assert!(!save.is_due(u64::MAX));
    save.mark(1_000);
    save.mark(200_000);
    assert!(save.is_dirty());
    assert_eq!(
        save.deadline_ms(),
        Some(1_000 + SAVE_INTERVAL_MS),
        "a later change does not push it out"
    );
    assert!(!save.is_due(1_000 + SAVE_INTERVAL_MS - 1));
    assert!(save.is_due(1_000 + SAVE_INTERVAL_MS));
    save.clear();
    assert!(!save.is_dirty() && !save.is_due(u64::MAX));
    save.mark(900_000);
    assert_eq!(save.deadline_ms(), Some(900_000 + SAVE_INTERVAL_MS));
}

#[test]
fn usage_json_contents_and_debounce() {
    // Contents: the last reading per provider and the backoff, no credential-shaped field.
    file_has_no_credential_field_names();
    let mut state = UsageState::new(EnvId::Native);
    for p in Provider::ALL {
        state.ingest(reading(p), NOW);
    }
    state.set_backoff(
        Provider::Codex,
        Backoff {
            fail_streak: 1,
            retry_at_ms: Some(NOW + 1),
        },
    );
    let json = serde_json::to_value(UsageFile::of(&state)).unwrap();
    assert_eq!(json["readings"].as_array().unwrap().len(), 3);
    assert_eq!(json["backoff"].as_array().unwrap().len(), 1);
    assert_eq!(json["version"], 1);
    let mut keys: Vec<&String> = json.as_object().unwrap().keys().collect();
    keys.sort();
    assert_eq!(keys, ["backoff", "env", "readings", "version"]);
    // Debounce: five minutes after the first unsaved change.
    save_waits_five_minutes_from_the_first_change();
}

#[test]
fn save_interval_is_five_minutes() {
    assert_eq!(SAVE_INTERVAL_MS, 300_000);
}
