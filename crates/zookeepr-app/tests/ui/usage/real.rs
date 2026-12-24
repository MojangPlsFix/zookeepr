//! The reload and the environment switch against REAL cores (M4.U1, M4.U3; D49, D50): each home's `usage.json`
//! holds readings that its core loads at start (no network) and serves in its `events.subscribe` snapshot. Like
//! `conn.rs` these wait on process start-up: plain waits with deadlines.

use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use zookeepr_app::vm::rail::{Distro, EnvState};
use zookeepr_proto::msg::{ClaudeUsage, Settings, UsageSwitches};
use zookeepr_proto::usage::{Provider, ThrottleReason};

use crate::conn::{App, Home};
use crate::harness::fake_core::config;
use crate::harness::{Spec, case, report::untimed};

const FAKE: &str = "wsl:Fake";

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// A reading as a core saves it: windows without a reset time, so the core's clock never expires them.
fn reading(provider: &str, windows: &[(Value, u32)]) -> Value {
    let windows: Vec<Value> = windows
        .iter()
        .map(|(kind, pct)| json!({"kind": kind, "used_pct": pct, "window_min": 0}))
        .collect();
    json!({
        "provider": provider, "env": "native", "account_label": "n.okafor@fastmail.com", "windows": windows,
        "status": "ok", "source": "claude_oauth", "observed_at_ms": now_ms(), "checked_at_ms": now_ms(),
    })
}

/// Writes `readings` as the home's `usage.json` before its core starts.
fn seed(home: &Home, readings: Vec<Value>) {
    let state = home.state();
    std::fs::create_dir_all(&state).expect("state dir");
    let file = json!({"version": 1, "env": "native", "readings": readings, "backoff": []});
    std::fs::write(state.join("usage.json"), file.to_string()).expect("usage.json");
}

/// FIXTURES base-c3 `native`: Claude 5-hour 12 %, weekly 18 %.
fn native_readings() -> Vec<Value> {
    vec![reading("claude", &[(json!("five_hour"), 12), (json!("weekly"), 18)])]
}

/// FIXTURES base-c3 `wsl:Ubuntu`: Claude 42 %, Codex 82 %, Copilot 93 %.
fn ubuntu_readings() -> Vec<Value> {
    vec![
        reading("claude", &[(json!("five_hour"), 42), (json!("weekly"), 18)]),
        reading("codex", &[(json!("five_hour"), 82), (json!("weekly"), 47)]),
        reading("copilot", &[(json!({"bucket": "AIC"}), 93)]),
    ]
}

/// The usage buttons the rail draws now and their painted values.
fn shown(app: &mut App) -> (Vec<String>, Vec<String>) {
    let shot = app.driver.capture();
    let buttons = ["claude", "codex", "copilot"]
        .into_iter()
        .filter(|p| shot.has_id(&format!("rail.usage:{p}")))
        .map(str::to_owned)
        .collect();
    let dump = app.driver.text_dump();
    let values = ["12%", "18%", "42%", "82%", "93%"]
        .into_iter()
        .filter(|v| dump.has(v))
        .map(str::to_owned)
        .collect();
    (buttons, values)
}

fn switch(app: &mut App, env: &str) {
    app.driver.click(&format!("rail.env:{env}"));
    assert_eq!(
        app.read(|r, _| r.selected_env().map(str::to_owned)).as_deref(),
        Some(env)
    );
}

/// Native's core with its reading on screen and a second environment whose core holds three more. The app comes first,
/// so it goes before the homes its cores run in.
struct TwoCores {
    app: App,
    _native: Home,
    fake: Home,
}

fn two_cores() -> TwoCores {
    let mut native = Home::new();
    let fake = Home::beside(&native);
    seed(&native, native_readings());
    seed(&fake, ubuntu_readings());
    let distros = vec![Distro {
        name: "Fake".into(),
        state: EnvState::Connected,
        guid: None,
    }];
    let specs = vec![native.spec(), fake.spec_as(FAKE, "Fake")];
    let mut app = App::open_envs(specs, Some(config(distros)));
    untimed(|| {
        app.connected(&mut native);
        app.wait("native's reading", |a| shown(a).0 == ["claude"]);
    });
    TwoCores {
        app,
        _native: native,
        fake,
    }
}

fn switch_to_the_fake(cores: &mut TwoCores) {
    switch(&mut cores.app, FAKE);
    untimed(|| {
        cores.app.connected(&mut cores.fake);
        cores.app.wait("the other core's readings", |a| shown(a).0.len() == 3);
    });
}

#[test]
fn ac_rail_09_switching_environment_replaces_the_usage_buttons() {
    case(
        "ac_rail_09_switching_environment_replaces_the_usage_buttons",
        Some("AC-RAIL-09"),
        "s-env-native",
        "interact",
        || {
            let mut cores = two_cores();
            assert_eq!(
                shown(&mut cores.app),
                (vec!["claude".to_owned()], vec!["18%".to_owned()])
            );
            switch_to_the_fake(&mut cores);
            let (buttons, values) = shown(&mut cores.app);
            assert_eq!(buttons, ["claude", "codex", "copilot"]);
            assert_eq!(values, ["42%", "82%", "93%"], "never native's 18 %");
        },
    );
}

#[test]
fn ac_rail_09_switching_back_shows_the_first_environments_reading_at_once() {
    case(
        "ac_rail_09_switching_back_shows_the_first_environments_reading_at_once",
        Some("AC-RAIL-09"),
        "s-env-native",
        "interact",
        || {
            let mut cores = two_cores();
            switch_to_the_fake(&mut cores);
            switch(&mut cores.app, "native");
            assert_eq!(
                shown(&mut cores.app),
                (vec!["claude".to_owned()], vec!["18%".to_owned()]),
                "back on native: its own reading only, at once"
            );
        },
    );
}

fn answers(app: &mut App) -> u64 {
    app.read(|r, _| r.usage_store().map_or(0, |s| s.answers()))
}

fn throttled(app: &mut App) -> Vec<(Provider, ThrottleReason)> {
    app.read(|r, _| {
        r.usage_store()
            .map(|s| s.throttled().iter().map(|t| (t.provider, t.reason)).collect())
            .unwrap_or_default()
    })
}

#[test]
fn ac_usage_07_each_reload_sends_one_refresh_and_the_second_fetches_nothing() {
    case(
        "ac_usage_07_each_reload_sends_one_refresh_and_the_second_fetches_nothing",
        Some("AC-USAGE-07"),
        "c3-usage",
        "interact",
        || {
            let mut home = Home::new();
            seed(&home, ubuntu_readings());
            // Claude is switched off, so no fetch can change its reading under the popover (a reload skips it);
            // Codex and Copilot are fetched, then throttled.
            let settings = Settings {
                usage: UsageSwitches {
                    claude: ClaudeUsage {
                        enabled: false,
                        ..ClaudeUsage::default()
                    },
                    ..UsageSwitches::default()
                },
                ..Settings::default()
            };
            let mut app = App::open_envs_with(vec![home.spec()], None, settings);
            untimed(|| {
                app.connected(&mut home);
                app.wait("the readings", |a| shown(a).0.len() == 3);
            });
            app.driver.click("rail.usage:claude");
            assert!(app.read(|r, _| r.usage_popover().is_some()), "the popover opens");
            let mut count = 0;
            let mut reload = |app: &mut App, what: &str, act: &dyn Fn(&mut App)| {
                act(app);
                count += 1;
                untimed(|| app.wait(what, |a| answers(a) >= count));
                for _ in 0..5 {
                    app.driver.frame();
                }
                assert_eq!(answers(app), count, "{what}: one usage.refresh");
                throttled(app)
            };
            let first = reload(&mut app, "↻ click", &|a| {
                a.driver.click("usage.popover.refresh");
            });
            assert!(first.is_empty(), "the first reload fetches: {first:?}");
            let again = [
                (Provider::Codex, ThrottleReason::MinInterval),
                (Provider::Copilot, ThrottleReason::MinInterval),
            ];
            let enter = reload(&mut app, "Enter on ↻", &|a| {
                a.driver.keys("enter");
            });
            assert_eq!(enter, again, "within 30 s: no new fetch");
            let chord = Spec::get().raw["keys"]["palette.open"]
                .as_str()
                .expect("palette chord")
                .to_lowercase()
                .replace('+', "-");
            let palette = reload(&mut app, "palette Reload usage", &|a| {
                a.driver.keys(&chord).type_text("reload usage").keys("enter");
            });
            assert_eq!(palette, again, "within 30 s: no new fetch");
        },
    );
}
