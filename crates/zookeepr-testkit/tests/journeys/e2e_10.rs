//! E2E-10 · Usage from fixture HTTP to auth hold (M4.X1). The daemon of each instance answers usage requests from
//! the `test-hooks` fixture transport (`<h>/test/http.json`, its requests logged to `http-requests.jsonl`); the
//! credential fixtures under `<h>/providers/` carry the sentinel token; the daemon runs on the virtual clock.
//!
//! - `e2e_10_watched_polling_to_auth_hold` drives the app: first fetch, cadence, the watch, `Retry-After`, the
//!   manual throttle, the Codex auth hold, the Claude statusline, leaks and persistence (steps 1–6, 8, 9). Copilot
//!   (a fake `gh` first on the daemon's `PATH`) joins on Unix.
//! - `e2e_10_reload_joins_a_held_fetch` holds the automatic fetch (`ZOOKEEPR_TEST_HOLD=usage.fetch`) while a manual
//!   reload joins it (step 5), and shows both providers' requests under way at once.
//! - `e2e_10_switches_hidden_window_and_parallel_fetches` is the wire side of step 7: provider switches, a manual
//!   reload with the window hidden, parallel fetches bounded by the shortened HTTP timeout.

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use zookeepr_proto::msg::{EventBody, Reply};
use zookeepr_testkit::app_driver::{AppDriver, shown};
use zookeepr_testkit::usage::{
    CLAUDE_URL, CODEX_URL, SENTINEL, claude_200, claude_credentials, codex_200, codex_credentials, http_calls,
    http_requests, http_script,
};
use zookeepr_testkit::wire::RawConn;
use zookeepr_testkit::{Instance, Must, PATIENCE, TestApp, eventually, wait_for, zk_journey};

use super::app_steps::connected;
use super::git_steps::until;

/// The scheduler logs each watch transition; a test waits for it before it moves the clock.
fn watch_lines(inst: &Instance, verb: &str) -> usize {
    inst.core_log()
        .matches(&format!("usage: the app {verb} this environment"))
        .count()
}

fn wait_watch(inst: &Instance, verb: &str, n: usize) {
    eventually(&format!("the core saw watch transition {verb} #{n}"), PATIENCE, || {
        watch_lines(inst, verb) >= n
    });
}

/// The calls to `url` reach `n` and stay there once the scheduler has handled the clock.
fn calls_reach(inst: &Instance, url: &str, n: usize) {
    eventually(&format!("{n} call(s) to {url}"), PATIENCE, || {
        http_calls(inst, url) >= n
    });
    inst.clock().advance(Duration::ZERO);
    assert_eq!(http_calls(inst, url), n, "exactly {n} call(s) to {url}");
}

/// The rail entry of `provider` in the app's usage state.
fn rail(state: &Value, provider: &str) -> Option<Value> {
    state["usage"]["rail"]
        .as_array()?
        .iter()
        .find(|r| r["provider"] == provider)
        .cloned()
}

fn rail_value(app: &mut AppDriver, provider: &str, value: &str) -> Value {
    until(app, &format!("the rail shows {provider} {value}"), |s| {
        rail(s, provider).filter(|r| r["value"] == value)
    })
}

/// ↻ in the usage popover (opened from the first rail usage button when closed); returns the app's state once the
/// reload is answered.
fn reload(app: &mut AppDriver) -> Value {
    let state = app.query();
    let answers = state["usage"]["answers"].as_u64().unwrap_or(0);
    if !shown(&state, "usage.popover.refresh") {
        let first = state["usage"]["rail"][0]["provider"]
            .as_str()
            .must("a provider on the rail")
            .to_owned();
        app.click_shown(&format!("rail.usage:{first}"));
    }
    app.click_shown("usage.popover.refresh");
    until(app, "the reload is answered", |s| {
        (s["usage"]["answers"].as_u64().unwrap_or(0) > answers).then(|| s.clone())
    })
}

/// The throttle of `provider` in the last reload's answer.
fn throttled(state: &Value, provider: &str) -> Option<Value> {
    state["usage"]["throttled"]
        .as_array()?
        .iter()
        .find(|t| t["provider"] == provider)
        .cloned()
}

/// What a reading shows: everything but its times, percentages rounded (the `usage.changed` rule, AC-USE-38).
fn view(readings: &Value) -> Value {
    let mut readings = readings.clone();
    for r in readings.as_array_mut().into_iter().flatten() {
        let Some(r) = r.as_object_mut() else { continue };
        for key in ["observed_at_ms", "checked_at_ms", "retry_at_ms"] {
            r.remove(key);
        }
        for w in r.get_mut("windows").and_then(Value::as_array_mut).into_iter().flatten() {
            let pct = w["used_pct"].as_f64().unwrap_or_default();
            w["used_pct"] = json!(pct.round());
        }
    }
    readings
}

/// The `usage.changed` readings `sub` received so far.
fn changes(sub: &mut TestApp) -> Vec<Value> {
    sub.drain_for(Duration::from_millis(50));
    sub.events
        .iter()
        .filter_map(|e| match &e.body {
            EventBody::UsageChanged { readings, .. } => Some(readings.clone()),
            _ => None,
        })
        .collect()
}

fn file_facts(path: &std::path::Path) -> (Vec<u8>, std::time::SystemTime) {
    let meta = std::fs::metadata(path).must(format!("stat {}", path.display()));
    (std::fs::read(path).must("read"), meta.modified().must("mtime"))
}

/// Above the OAuth readings of the same windows, so the post shows whichever reading wins a window.
const STATUSLINE: &str = r#"{"rate_limits":{"five_hour":{"used_percentage":63.0,"resets_at":4102444800},"seven_day":{"used_percentage":41.2,"resets_at":4102444800}}}"#;

zk_journey! {
    id = "E2E-10", milestone = "M4", platforms = "linux,windows", tier = "fast",
    fn e2e_10_watched_polling_to_auth_hold(j) {
        let inst = j.instance(|b| b.virtual_clock().fake_harnesses(&["claude"]));
        let claude_file = claude_credentials(&inst);
        http_script(&inst, &json!({
            "claude": [claude_200(42.0, 18.0), claude_200(42.2, 18.0), {"status": 429, "retry_after": "120"},
                       claude_200(50.0, 20.0)],
            "codex": [{"status": 401}, {"status": 401}, {"status": 401}, {"status": 401}, codex_200(10.0, 5.0)],
        }));
        #[cfg(unix)]
        zookeepr_testkit::usage::copilot_with_fake_gh(&inst, "octo", 25.0);
        let gh = || zookeepr_testkit::usage::gh_calls(&inst).len();
        let claude_before = file_facts(&claude_file);
        let clock = inst.clock();
        // Usage alone: the agents' version check runs `claude --version` (`crates/zookeepr/tests/agent_update.rs`).
        let config = &inst.layout().config;
        std::fs::create_dir_all(config).must("the config dir");
        std::fs::write(config.join("config.toml"), "[agents]\ncheck_updates = false\n").must("write config.toml");
        let mut app = AppDriver::launch(&inst);
        connected(&mut app);
        let mut sub = TestApp::connect_as(&inst, "cli");
        sub.subscribe();

        j.step("the first fetch is 1 s after the watch begins; the rail and the popover show it", &[
            "AC-USE-27", "AC-USE-38",
        ], || {
            wait_watch(&inst, "watches", 1);
            clock.advance(Duration::from_millis(999));
            assert_eq!(http_calls(&inst, CLAUDE_URL), 0, "nothing before +1 s");
            clock.advance(Duration::from_millis(1));
            calls_reach(&inst, CLAUDE_URL, 1);
            let claude = rail_value(&mut app, "claude", "42%");
            assert_eq!(claude["short"], "5h 42% · wk 18%", "{claude}");
            // Each provider's first reading may add a rail button, moving the bottom-anchored ones: a click
            // whose press and release straddle that is no click.
            until(&mut app, "a reading of every provider", |s| {
                (s["usage"]["readings"].as_array()?.len() == 3).then_some(())
            });
            app.click_shown("rail.usage:claude");
            let state = until(&mut app, "the popover lists Claude", |s| {
                let popover = &s["usage"]["popover"];
                (popover["provider"] == "claude").then(|| popover.clone())
            });
            let values: Vec<&Value> = state["lines"].as_array().must("lines").iter().map(|l| &l["value"]).collect();
            assert_eq!(values, [&json!("42%"), &json!("18%")], "{state}");
            assert_eq!(state["account"], "claude@example.com", "{state}");
            if cfg!(unix) {
                eventually("one gh call", PATIENCE, || gh() == 1);
                rail_value(&mut app, "copilot", "25%");
            }
            assert!(!changes(&mut sub).is_empty(), "usage.changed for the first readings");
        });

        j.step("while watched each provider is fetched once per 15 min; an unchanged reading sends no event", &[
            "AC-USE-26", "AC-USE-38",
        ], || {
            let events = changes(&mut sub).len();
            clock.advance(Duration::from_secs(15 * 60 - 1));
            assert_eq!(http_calls(&inst, CLAUDE_URL), 1, "not before the cadence");
            clock.advance(Duration::from_secs(1));
            calls_reach(&inst, CLAUDE_URL, 2);
            if cfg!(unix) {
                eventually("the second gh call", PATIENCE, || gh() == 2);
            }
            // 42.2 % rounds to the 42 % already held: the fetch emits nothing (later steps check every event).
            assert_eq!(changes(&mut sub).len(), events, "an unchanged reading is no usage.changed");
        });

        j.step("unwatched: no call; a refocus fetches only data at least 5 min old", &["AC-USE-25", "AC-USE-27"], || {
            app.window_focus(false);
            wait_watch(&inst, "stopped watching", 1);
            clock.advance(Duration::from_secs(4 * 60 + 59));
            app.window_focus(true);
            wait_watch(&inst, "watches", 2);
            clock.advance(Duration::from_secs(1));
            calls_reach(&inst, CLAUDE_URL, 2);
            app.window_focus(false);
            wait_watch(&inst, "stopped watching", 2);
            clock.advance(Duration::from_secs(30 * 60));
            calls_reach(&inst, CLAUDE_URL, 2);
            if cfg!(unix) {
                assert_eq!(gh(), 2, "no gh call while unwatched");
            }
            app.window_focus(true);
            wait_watch(&inst, "watches", 3);
            clock.advance(Duration::from_millis(999));
            assert_eq!(http_calls(&inst, CLAUDE_URL), 2);
            clock.advance(Duration::from_millis(1));
            calls_reach(&inst, CLAUDE_URL, 3);
        });

        j.step("the 429's Retry-After binds ↻ and the poll for 120 s; then ↻ sends", &["AC-USE-30"], || {
            let at = clock.now_ms();
            let state = reload(&mut app);
            let throttle = throttled(&state, "claude").must("claude is throttled");
            assert_eq!(throttle["reason"], "retry_after", "{throttle}");
            assert_eq!(throttle["until_ms"], at + 120_000, "{throttle}");
            assert_eq!(http_calls(&inst, CLAUDE_URL), 3, "no call inside the Retry-After");
            clock.advance(Duration::from_secs(119));
            assert_eq!(http_calls(&inst, CLAUDE_URL), 3, "no automatic call inside the Retry-After");
            clock.advance(Duration::from_secs(1));
            calls_reach(&inst, CLAUDE_URL, 4);
            rail_value(&mut app, "claude", "50%");
            let state = reload(&mut app);
            assert_eq!(throttled(&state, "claude"), None, "{:#}", state["usage"]);
            calls_reach(&inst, CLAUDE_URL, 5);
        });

        j.step("a second ↻ within 30 s sends nothing: min_interval", &["AC-USE-32", "AC-USAGE-07"], || {
            let sent = clock.now_ms();
            clock.advance(Duration::from_secs(29));
            let state = reload(&mut app);
            let throttle = throttled(&state, "claude").must("claude is throttled");
            assert_eq!(throttle["reason"], "min_interval", "{throttle}");
            assert_eq!(throttle["until_ms"], sent + 30_000, "{throttle}");
            calls_reach(&inst, CLAUDE_URL, 5);
        });

        let codex_file = j.step("three Codex 401s hold it; one manual retry, then auth_hold; a credential change clears it", &[
            "AC-USE-35", "AC-USAGE-10",
        ], || {
            codex_credentials(&inst, "acct-1");
            clock.advance(Duration::ZERO);
            calls_reach(&inst, CODEX_URL, 1);
            clock.advance(Duration::from_secs(30));
            calls_reach(&inst, CODEX_URL, 2);
            clock.advance(Duration::from_secs(60));
            calls_reach(&inst, CODEX_URL, 3);
            clock.advance(Duration::from_secs(30 * 60));
            calls_reach(&inst, CODEX_URL, 3);
            let state = reload(&mut app);
            assert_eq!(throttled(&state, "codex"), None, "the one manual retry: {:#}", state["usage"]);
            calls_reach(&inst, CODEX_URL, 4);
            clock.advance(Duration::from_secs(30));
            let state = reload(&mut app);
            let throttle = throttled(&state, "codex").must("codex is held");
            assert_eq!(throttle["reason"], "auth_hold", "{throttle}");
            calls_reach(&inst, CODEX_URL, 4);
            let codex = until(&mut app, "the rail shows Codex in error", |s| rail(s, "codex"));
            assert_eq!(codex["value"], Value::Null, "an error hides the value: {codex}");
            // Its button switches an open popover to it and would close its own.
            if app.query()["usage"]["popover"]["provider"] != "codex" {
                app.click_shown("rail.usage:codex");
            }
            let block = until(&mut app, "the popover gives Codex's reason", |s| {
                let popover = &s["usage"]["popover"];
                (popover["provider"] == "codex").then(|| popover.clone())
            });
            assert!(block["lines"].is_null(), "no values: {block}");
            assert!(block["reason"].as_str().is_some_and(|r| r.contains("Codex")), "{block}");
            let file = codex_credentials(&inst, "acct-22");
            clock.advance(Duration::ZERO);
            calls_reach(&inst, CODEX_URL, 5);
            rail_value(&mut app, "codex", "10%");
            assert!(inst.fake().launches().is_empty(), "usage started no harness");
            file
        });
        let codex_before = file_facts(&codex_file);

        j.step("a fake claude's injected statusline posts its rate limits; the OAuth poll waits while it is fresh", &[
            "AC-USE-01", "AC-USE-06", "AC-USE-15",
        ], || {
            let cwd = inst.project();
            let made = inst.cli().args(["agent", "spawn", "claude", "--cwd", cwd.to_str().must("UTF-8")]).run();
            let t = made.assert_ok()["terminal"]["id"].as_str().must("terminal id").to_owned();
            let launch = wait_for("the fake claude's launch", PATIENCE, || {
                inst.fake().launches().into_iter().find(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == t.as_str() && l["mode"] != "help")
            });
            let argv: Vec<String> = serde_json::from_value(launch["argv"].clone()).must("argv");
            let at = argv.iter().position(|a| a == "--settings").must("--settings in the argv");
            let settings: Value = serde_json::from_str(&argv[at + 1]).must("--settings JSON");
            let command = settings["statusLine"]["command"].as_str().must("statusLine.command");
            assert_eq!(settings["statusLine"]["type"], "command", "{settings}");
            let exe = command.strip_suffix(" usage report-claude").must(format!("the reporter command: {command}"));
            // Outlives an upgrade with the terminal: whichever core serves, its own `zookeepr` (AC-UPG-15).
            let serving = inst.layout().state.join("terminal-bin").join(format!("zookeepr{}", std::env::consts::EXE_SUFFIX));
            assert_eq!(std::path::Path::new(exe), serving);
            assert!(!argv.iter().any(|a| a.contains("--chain")), "{argv:?}");
            let oauth = http_calls(&inst, CLAUDE_URL);
            // Claude runs its statusline with the terminal's environment and the session JSON on stdin.
            let mut cmd = inst.command(exe);
            cmd.args(["usage", "report-claude"])
                .env("ZOOKEEPR_TERMINAL_ID", &t)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped());
            if let Some(socket) = launch["env"]["ZOOKEEPR_SOCKET"].as_str() {
                cmd.env("ZOOKEEPR_SOCKET", socket);
            }
            let mut child = cmd.spawn().must("run the statusline");
            std::io::Write::write_all(&mut child.stdin.take().must("stdin"), STATUSLINE.as_bytes()).must("post");
            let out = child.wait_with_output().must("the reporter ends");
            assert!(out.status.success() && out.stdout.is_empty() && out.stderr.is_empty(), "{out:?}");
            let posted = wait_for("usage.changed from the statusline", PATIENCE, || {
                changes(&mut sub).into_iter().rev().find(|r| r.to_string().contains("claude_statusline"))
            });
            assert!(posted.to_string().contains("\"five_hour\""), "{posted}");
            rail_value(&mut app, "claude", "63%");
            clock.advance(Duration::from_secs(4 * 60 + 59));
            calls_reach(&inst, CLAUDE_URL, oauth);
            clock.advance(Duration::from_secs(1));
            calls_reach(&inst, CLAUDE_URL, oauth + 1);
        });

        j.step("no token leaves the daemon; credentials untouched, never refreshed; readings survive a restart", &[
            "AC-USE-22", "AC-USE-23", "AC-USE-44", "AC-USE-38",
        ], || {
            let views: Vec<Value> = changes(&mut sub).iter().map(view).collect();
            for pair in views.windows(2) {
                assert_ne!(pair[0], pair[1], "usage.changed without a change");
            }
            let calls = http_requests(&inst).len();
            let old = inst.daemon();
            inst.cli().args(["core", "restart"]).run().assert_ok();
            eventually("a new core serves", PATIENCE, || inst.try_daemon().is_some_and(|d| !d.same_process(&old)));
            let mut fresh = TestApp::connect_as(&inst, "cli");
            let snapshot = fresh.subscribe();
            // The old core flushed usage.json on its clean stop; the new one serves what it holds.
            let saved: Value = serde_json::from_str(&std::fs::read_to_string(inst.state().join("usage.json")).must("usage.json"))
                .must("usage.json is JSON");
            let order = |v: &Value| {
                let mut v = view(v);
                v.as_array_mut().must("readings").sort_by_key(|r| r["provider"].to_string());
                v
            };
            let after = order(&snapshot["usage"]);
            assert_eq!(after, order(&saved["readings"]), "the snapshot is usage.json's readings");
            let providers: Vec<&Value> = after.as_array().must("readings").iter().map(|r| &r["provider"]).collect();
            assert!(providers.contains(&&json!("claude")) && providers.contains(&&json!("codex")), "{after}");
            assert!(after.to_string().contains("used_pct"), "values came back: {after}");
            assert_eq!(http_requests(&inst).len(), calls, "a restart calls nothing before the clock moves");

            let mut haystacks = vec![
                ("core.log".to_owned(), inst.core_log()),
                ("usage.json".to_owned(), std::fs::read_to_string(inst.state().join("usage.json")).must("usage.json")),
                ("events".to_owned(), format!("{:?}{:?}{snapshot}", sub.events, fresh.events)),
            ];
            for entry in std::fs::read_dir(inst.path("artifacts")).must("artifacts").flatten() {
                haystacks.push((entry.path().display().to_string(), String::from_utf8_lossy(&std::fs::read(entry.path()).must("read")).into_owned()));
            }
            for (name, text) in haystacks {
                assert!(!text.contains(SENTINEL) && !text.contains("Bearer "), "a token in {name}");
            }
            let requests = http_requests(&inst);
            assert!(requests.iter().all(|r| r["url"] == CLAUDE_URL || r["url"] == CODEX_URL), "only the usage URLs: {requests:?}");
            assert!(requests.iter().any(|r| r.to_string().contains(SENTINEL)), "the provider's own view carries it");
            assert_eq!(file_facts(&claude_file), claude_before, "Claude's credentials are byte-identical");
            assert_eq!(file_facts(&codex_file), codex_before, "Codex's credentials are byte-identical");
            app.tray("quit");
            assert!(app.wait_exit(PATIENCE).is_some_and(|s| s.success()));
        });
    }
}

zk_journey! {
    id = "E2E-10", milestone = "M4", platforms = "linux,windows", tier = "fast",
    fn e2e_10_reload_joins_a_held_fetch(j) {
        let inst = j.instance(|b| b.virtual_clock().bootstrap_env("ZOOKEEPR_TEST_HOLD", "usage.fetch"));
        claude_credentials(&inst);
        codex_credentials(&inst, "acct-1");
        http_script(&inst, &json!({"claude": [claude_200(42.0, 18.0)], "codex": [codex_200(10.0, 5.0)]}));
        let mut app = TestApp::connect(&inst);
        app.subscribe();

        j.step("a manual reload during a held automatic fetch joins it: one call, the same readings", &["AC-USE-33", "AC-USE-37"], || {
            app.ok("app.view", json!({"visible": true, "focused": true}));
            wait_watch(&inst, "watches", 1);
            inst.clock().advance(Duration::from_secs(1));
            eventually("the automatic fetch is held", PATIENCE, || {
                inst.core_log().contains("test hold: usage.fetch waits for its release")
            });
            // No answer comes before the release: one after the other, the second would never ask.
            eventually("both providers are asked at once", PATIENCE, || {
                (http_calls(&inst, CLAUDE_URL), http_calls(&inst, CODEX_URL)) == (1, 1)
            });
            let socket = inst.socket().to_path_buf();
            let log = inst.layout().core_log();
            let releaser = std::thread::spawn(move || {
                eventually("the reload joined the held fetch", PATIENCE, || {
                    std::fs::read_to_string(&log).unwrap_or_default().contains("a reload joins the fetch already running")
                });
                let mut conn = RawConn::connect_as(&socket, "cli").must("cli connection");
                conn.call("test.release", json!({"point": "usage.fetch"})).must("test.release")
            });
            let (op, reply) = app.call_op("usage.refresh", json!({}));
            assert!(op.is_some(), "an op frame first");
            let released = releaser.join().must("the releaser");
            assert_eq!(released, Reply::Ok(json!({"released": true})));
            let Reply::Ok(result) = reply else { panic!("usage.refresh: {reply:?}") };
            assert_eq!(http_calls(&inst, CLAUDE_URL), 1, "one call for both");
            let shown = app.ok("usage.show", json!({}));
            assert_eq!(result["readings"], shown["readings"], "both callers see the same readings");
            assert!(result["readings"].to_string().contains("\"claude\""), "{result}");
        });
    }
}

zk_journey! {
    id = "E2E-10", milestone = "M4", platforms = "linux,windows", tier = "fast",
    fn e2e_10_switches_hidden_window_and_parallel_fetches(j) {
        const TIMEOUT_MS: u64 = 200;
        let inst = j.instance(|b| {
            b.virtual_clock().bootstrap_env("ZOOKEEPR_TEST_HTTP_TIMEOUT_MS", &TIMEOUT_MS.to_string())
        });
        claude_credentials(&inst);
        codex_credentials(&inst, "acct-1");
        http_script(&inst, &json!({"claude": [claude_200(42.0, 18.0)], "codex": [codex_200(10.0, 5.0)]}));
        let mut app = TestApp::connect(&inst);
        app.subscribe();
        app.ok("app.view", json!({"visible": false, "focused": false}));
        let codex_off = json!({"usage": {"codex": {"enabled": false}}});

        j.step("a disabled provider is refused and skipped; no master switch exists", &["AC-USE-34"], || {
            app.ok("core.settings", codex_off.clone());
            let (_, reply) = app.call_op("usage.refresh", json!({"provider": "codex"}));
            let Reply::Err(err) = reply else { panic!("usage.refresh codex: {reply:?}") };
            assert_eq!(serde_json::to_value(err.code).must("code"), "usage_disabled", "{err:?}");
            assert_eq!(http_calls(&inst, CODEX_URL), 0);
            // Unknown keys change nothing: Codex stays off.
            let mut pushed = codex_off.clone();
            pushed["usage"]["enabled"] = json!(true);
            pushed["usage"]["network"] = json!(true);
            app.ok("core.settings", pushed);
            let (_, reply) = app.call_op("usage.refresh", json!({"provider": "codex"}));
            assert!(matches!(reply, Reply::Err(_)), "{reply:?}");
            assert_eq!(http_calls(&inst, CODEX_URL), 0, "then or later");
        });

        j.step("with the window hidden a manual reload calls every enabled provider; the poll stays off", &["AC-USE-31", "AC-USE-34"], || {
            let (_, reply) = app.call_op("usage.refresh", json!({}));
            let Reply::Ok(result) = reply else { panic!("usage.refresh: {reply:?}") };
            assert_eq!(result["throttled"], json!([]), "{result}");
            assert_eq!(result["disabled"], json!(["codex"]), "{result}");
            assert!(result["readings"].to_string().contains("\"claude\""), "{result}");
            assert_eq!((http_calls(&inst, CLAUDE_URL), http_calls(&inst, CODEX_URL)), (1, 0));
            inst.clock().advance(Duration::from_secs(30 * 60));
            assert_eq!(http_calls(&inst, CLAUDE_URL), 1, "no automatic call while hidden");
        });

        j.step("providers are fetched in parallel; a hanging one ends with network after the timeout", &["AC-USE-37"], || {
            app.ok("core.settings", json!({}));
            http_script(&inst, &json!({
                "claude": [claude_200(42.0, 18.0), claude_200(42.0, 18.0), {"hang": true}],
                "codex": [{"hang": true}],
            }));
            let started = Instant::now();
            let (op, reply) = app.call_op("usage.refresh", json!({}));
            let took = started.elapsed();
            assert!(op.is_some(), "the op frame comes first");
            let Reply::Ok(result) = reply else { panic!("usage.refresh: {reply:?}") };
            let readings = result["readings"].as_array().must("readings");
            let of = |p: &str| readings.iter().find(|r| r["provider"] == p).cloned().unwrap_or_default();
            assert_eq!(of("codex")["failure"], "network", "{result}");
            assert_eq!(of("claude")["status"], "ok", "the others are returned: {result}");
            assert!(took >= Duration::from_millis(TIMEOUT_MS), "{took:?}");
            inst.clock().advance(Duration::from_secs(30));
            let (_, reply) = app.call_op("usage.refresh", json!({}));
            let Reply::Ok(result) = reply else { panic!("usage.refresh: {reply:?}") };
            let readings = result["readings"].as_array().must("readings");
            for p in ["claude", "codex"] {
                let r = readings.iter().find(|r| r["provider"] == p).must(p);
                assert_eq!(r["failure"], "network", "{result}");
            }
            assert_eq!((http_calls(&inst, CLAUDE_URL), http_calls(&inst, CODEX_URL)), (3, 2));
        });
    }
}
