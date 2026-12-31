//! The usage providers registered in a real daemon (M4.Q4, U1, U5; AC-USE-27): with a fixture transport and fake
//! credential files, an enabled provider is fetched and served by `usage.show` only while the app watches the
//! environment (`app.view` visible and focused) and its `[usage]` switch is on.
#![cfg(target_os = "linux")]

mod attach_client;

use std::fs;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use attach_client::{Client, Home, eventually};
use serde_json::{Value, json};
use zookeepr::usage::http::{Fixture, Response, Transport};
use zookeepr::usage::wire::{Plan, providers};

/// Longer than the first automatic fetch after a watch starts (+1 s).
const SETTLE: Duration = Duration::from_millis(1800);

fn creds(home: &Home) {
    let root = &home.layout.providers.claude;
    fs::create_dir_all(root).unwrap();
    let oauth = json!({"claudeAiOauth": {
        "accessToken": "sentinel-token", "refreshToken": "r", "expiresAt": 4_102_444_800_000_i64,
        "subscriptionType": "max", "rateLimitTier": "default_claude_max_5x"
    }});
    fs::write(root.join(".credentials.json"), oauth.to_string()).unwrap();
    let account = json!({"oauthAccount": {"accountUuid": "acc-1", "emailAddress": "a@example.com"}});
    fs::write(root.join(".claude.json"), account.to_string()).unwrap();
}

fn reply() -> Response {
    Response::new(
        200,
        json!({"five_hour": {"utilization": 42.0, "resets_at": 4_102_444_800_i64},
               "seven_day": {"utilization": 18.0, "resets_at": 4_102_444_800_i64}})
        .to_string(),
    )
}

fn readings(app: &mut Client) -> Vec<Value> {
    app.ok("usage.show", json!({}))["readings"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

fn claude_calls(fixture: &Fixture) -> usize {
    fixture
        .requests()
        .iter()
        .filter(|r| r.endpoint.url().contains("api.anthropic.com"))
        .count()
}

#[test]
fn readings_are_served_only_for_an_enabled_provider_while_watched() {
    let home = Home::new();
    creds(&home);
    let fixture = Arc::new((0..20).fold(Fixture::new(), |f, _| f.reply(Ok(reply()))));
    let server = home.serve_daemon();
    // Isolated mode keeps outbound calls off unless `ZOOKEEPR_ALLOW_NETWORK=1`: its providers watch no credential.
    let off = Plan::of(&home.layout, false, None);
    let transport: Arc<dyn Transport> = fixture.clone();
    let offline = providers(&off, &transport, server.agents(), &Arc::default());
    assert_eq!(offline.len(), 3);
    assert!(offline.iter().all(|p| p.credential_files().is_empty()));
    let plan = Plan::of(&home.layout, false, Some("1"));
    server.register_usage(providers(&plan, &transport, server.agents(), &Arc::default()));

    let mut app = Client::connect(&home, "app");
    assert_eq!(
        app.ok("core.settings", json!({"usage": {"claude": {"enabled": false}}})),
        json!({})
    );

    // Watched, but the provider is switched off: nothing is fetched.
    app.ok("app.view", json!({"visible": true, "focused": true}));
    // sleep: proves an absence on the real core's wall clock (no fetch within the first-fetch delay).
    thread::sleep(SETTLE);
    assert_eq!(claude_calls(&fixture), 0);
    assert!(readings(&mut app).iter().all(|r| r["provider"] != "claude"));

    // On again and watched: the fetch happens and the reading is served.
    app.ok("core.settings", json!({}));
    eventually("the Claude reading", || {
        readings(&mut app).iter().any(|r| r["provider"] == "claude")
    });
    let list = readings(&mut app);
    let claude = list.iter().find(|r| r["provider"] == "claude").unwrap();
    assert_eq!(claude["status"], "ok");
    assert_eq!(claude["plan"], "max_5x");
    assert!(claude_calls(&fixture) >= 1);

    // Unwatched: no further automatic fetch.
    app.ok("app.view", json!({"visible": false, "focused": false}));
    // sleep: lets a fetch already in flight land before the count is taken.
    thread::sleep(Duration::from_millis(300));
    let seen = claude_calls(&fixture);
    // sleep: proves an absence on the real core's wall clock (no fetch within the first-fetch delay).
    thread::sleep(SETTLE);
    assert_eq!(claude_calls(&fixture), seen);
}
