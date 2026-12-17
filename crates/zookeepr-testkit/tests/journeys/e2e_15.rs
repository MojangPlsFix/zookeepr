//! E2E-15 · Attention across environments: the real app with `native` and the pseudo distro `wsl:Fake` (a second
//! instance's daemon, `ZOOKEEPR_TEST_ENVS`), fake `claude` agents in both. Blocked agents in both environments give
//! the title `(2) zookeepr` and a badge of 1 on each rail button; the Attention block orders both environments'
//! items oldest first and overflows into `+N`; the distro's toast and an Attention row switch environment, worktree
//! and tab; an error seen in native drops the title to `(1)`; the distro's daemon killed and kept down drops its
//! count and rows, and once it is back every surface agrees with each daemon's `agent list` again (I10, I11).

use std::fs::File;

use serde_json::{Value, json};
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::fake::Ctl;
use zookeepr_testkit::journey::Journey;
use zookeepr_testkit::{GitFixture, Instance, Must, PATIENCE, wait_for, zk_journey};

use crate::app_steps::{connected, shows};
use crate::env_steps::{FAKE, TwoEnvs, fake_claude, launch_two, live_shell, main_worktree, open_worktree, repo};
use crate::envs2_steps::{advance_until, env_facts, kill_core, rail, running};
use crate::git_steps::{ok, results, s, until};

/// [`crate::env_steps::two_envs`] with the fake `claude` in both environments and `app` a project of native too.
fn two_envs_with_agents(j: &mut Journey) -> TwoEnvs {
    let a = j.instance(|b| b.git_fixture().fake_harnesses(&["claude"]));
    let b = j.instance(|b| b.git_fixture().fake_harnesses(&["claude"]));
    fake_claude(&a);
    fake_claude(&b);
    let repo_a = repo(&a, "app");
    let repo_b = repo(&b, "lib");
    ok(&a, &["project", "add", s(&repo_a.root)]);
    ok(&b, &["project", "add", s(&repo_b.root)]);
    TwoEnvs { a, b, repo_a }
}

/// A fake `claude` spawned without `--focus` through `inst`'s CLI in `project`'s main checkout; its terminal id and
/// control channel, on which [`report`] sends its status.
#[track_caller]
fn agent(inst: &Instance, project: &str) -> (String, Ctl) {
    let listed = ok(inst, &["worktree", "list", "--project", project]);
    let main = listed
        .as_array()
        .and_then(|ws| ws.iter().find(|w| w["main"] == true))
        .must("main worktree");
    let spawned = ok(
        inst,
        &["agent", "spawn", "claude", "--cwd", main["path"].as_str().must("path")],
    );
    let tab = spawned["terminal"]["id"].as_str().must("terminal id").to_owned();
    let launch = wait_for("the fake launch", PATIENCE, || {
        inst.fake()
            .launches()
            .into_iter()
            .find(|l| l["env"]["ZOOKEEPR_TERMINAL_ID"] == tab.as_str())
    });
    let ctl = inst.fake().ctl(launch["pid"].as_u64().must("pid"));
    (tab, ctl)
}

/// The agent behind `ctl` reports `word` (`blocked`, `done`, `error`, `working`); returns once `inst`'s
/// `agent list` shows terminal `tab` in that state (an unseen error shows `blocked`, D39).
#[track_caller]
fn report(inst: &Instance, ctl: &Ctl, tab: &str, word: &str) {
    ctl.send(&format!("emit 7501 state={word} app=claude msg=\"zk {word}\""));
    let shown = if word == "error" { "blocked" } else { word };
    wait_for(&format!("{tab} {word}"), PATIENCE, || {
        (agent_listed(inst, tab)["state"] == shown).then_some(())
    });
}

/// `inst`'s `agent list` row of terminal `tab` (`null` when not listed).
fn agent_listed(inst: &Instance, tab: &str) -> Value {
    ok(inst, &["agent", "list"])
        .as_array()
        .and_then(|a| a.iter().find(|r| r["terminal"] == tab).cloned())
        .unwrap_or(Value::Null)
}

/// Holds `inst`'s `spawn.lock`, so no core of it can start (a killed daemon stays down) until it is dropped.
fn hold_spawn_lock(inst: &Instance) -> File {
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(inst.layout().spawn_lock())
        .must("open spawn.lock");
    lock.lock().must("hold spawn.lock");
    lock
}

/// The tabs of the Attention block, in its order, as `env/tab`.
fn attention(state: &Value) -> Vec<String> {
    state["attention"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .map(|r| {
                    format!(
                        "{}/{}",
                        r["env"].as_str().unwrap_or_default(),
                        r["tab"].as_str().unwrap_or_default()
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The title and the two rail badges: `(title, native badge, distro badge)`.
fn counts(state: &Value) -> (Value, Value, Value) {
    (
        state["title"].clone(),
        rail(state, "native")["badge"].clone(),
        rail(state, FAKE)["badge"].clone(),
    )
}

/// The title `(n) zookeepr`, `zookeepr` for none (AC-NOTIF-10).
fn title(n: usize) -> Value {
    json!(if n == 0 {
        "zookeepr".to_owned()
    } else {
        format!("({n}) zookeepr")
    })
}

/// The row of tab `tab` in the query list `list` (`agents`, `strip`).
fn row<'a>(state: &'a Value, list: &str, tab: &str) -> Option<&'a Value> {
    let key = if list == "strip" { "id" } else { "tab" };
    state[list].as_array()?.iter().find(|r| r[key] == tab)
}

/// Every agent of `inst`'s `agent list` is in the app's Agents list under `env` with the state it lists (an unseen
/// error lists `blocked` and draws as `error`, D39) (AC-AGENT-19, AC-PANEL-25); the number it lists blocked.
fn agrees(state: &Value, env: &str, inst: &Instance) -> Option<usize> {
    let listed = ok(inst, &["agent", "list"]);
    let mut blocked = 0;
    for agent in listed.as_array()? {
        let tab = agent["terminal"].as_str()?;
        let shown = state["agents"]
            .as_array()?
            .iter()
            .find(|r| r["env"] == env && r["tab"] == tab)?;
        let fits = match agent["state"].as_str() {
            Some("blocked") => {
                blocked += 1;
                shown["status"] == "blocked" || shown["status"] == "error"
            }
            Some(word) => shown["status"] == word,
            None => shown["status"].is_null(),
        };
        if !fits {
            return None;
        }
    }
    Some(blocked)
}

/// The recorded toast of terminal `tab`.
fn toast_of(state: &Value, tab: &str) -> Option<Value> {
    state["toasts"]
        .as_array()?
        .iter()
        .find(|t| t["terminal"] == tab)
        .cloned()
}

/// Clicks tab `tab` of the strip and waits until it is the visible tab.
fn show_tab(app: &mut AppDriver, tab: &str) {
    app.click_shown(&format!("tabs.tab:{tab}"));
    app.wait(json!({"path": "$.active_tab", "eq": tab}));
}

zk_journey! {
    id = "E2E-15", milestone = "M3", platforms = "linux,wsl", tier = "fast",
    fn e2e_15_attention_across_envs(j) {
        let t = two_envs_with_agents(j);
        let mut app = launch_two(&t);
        connected(&mut app);
        let (wt_a, wt_b) = (main_worktree(&t.a, "app"), main_worktree(&t.b, "lib"));
        open_worktree(&mut app, &wt_a);
        let shell_a = live_shell(&mut app);
        let (b1, ctl_b1) = agent(&t.b, "lib");
        let (a1, ctl_a1) = agent(&t.a, "app");
        let (a2, ctl_a2) = agent(&t.a, "app");
        until(&mut app, "native's agents in its strip, the shell still shown", |state| {
            (row(state, "strip", &a1).is_some() && row(state, "strip", &a2).is_some() && state["active_tab"] == shell_a.as_str())
                .then_some(())
        });
        let (n_b1, n_a1, n_a2) = (format!("{FAKE}/{b1}"), format!("native/{a1}"), format!("native/{a2}"));

        j.step("blocked in both environments: the title (2), badges 1 and 1, Attention oldest first", &[
            "AC-PANEL-20", "AC-RAIL-07", "AC-NOTIF-10", "AC-TRAY-23",
        ], || {
            report(&t.b, &ctl_b1, &b1, "blocked");
            report(&t.a, &ctl_a1, &a1, "blocked");
            report(&t.a, &ctl_a2, &a2, "done");
            let state = until(&mut app, "two blocked, one done-unseen", |state| {
                (attention(state) == [n_b1.clone(), n_a1.clone(), n_a2.clone()]).then(|| state.clone())
            });
            assert_eq!(counts(&state), (title(2), json!("1"), json!("1")), "{state:#}");
        });
        j.step("the distro's blocked agent raised a toast while native is shown and focused", &["AC-NOTIF-13"], || {
            let state = until(&mut app, "the distro's toast", |state| toast_of(state, &b1));
            assert_eq!((&state["env"], &state["kind"]), (&json!(FAKE), &json!("blocked")), "{state}");
        });
        j.step("Attention draws 2 rows and +1; +1 lists the third item in the palette", &["AC-PANEL-21"], || {
            let state = app.query();
            for tab in [&b1, &a1] {
                assert!(shows(&state, &format!("panel.attention.row:{tab}")), "{tab} drawn: {state:#}");
            }
            assert!(!shows(&state, &format!("panel.attention.row:{a2}")), "the third is behind +1: {state:#}");
            app.click_shown("panel.attention.more");
            let rows = until(&mut app, "the rest of Attention in the palette", |state| {
                let rows = results(state);
                (!rows.is_empty()).then_some(rows)
            });
            assert_eq!(rows, [format!("session:{n_a2}")]);
            app.keys("escape");
            app.wait(json!({"path": "$.palette", "exists": false}));
        });
        j.step("every surface agrees per terminal and with each daemon's agent list; Agents lists both", &[
            "AC-STAT-14", "AC-AGENT-19", "AC-PANEL-25",
        ], || {
            let state = until(&mut app, "the app agrees with both daemons", |state| {
                (agrees(state, "native", &t.a)? == 1 && agrees(state, FAKE, &t.b)? == 1).then(|| state.clone())
            });
            let strip: Vec<&Value> = [&a1, &a2].iter().map(|tab| &row(&state, "strip", tab).must("in the strip")["status"]).collect();
            assert_eq!(strip, [&json!("blocked"), &json!("done")], "{state:#}");
            let tree = state["worktrees"].as_array().and_then(|ws| ws.iter().find(|w| w["id"] == wt_a.as_str())).must("tree row");
            assert_eq!(tree["status"], "blocked", "the worktree shows its most urgent agent: {state:#}");
        });
        j.step("the distro's toast, clicked, switches to its environment, worktree and tab", &["AC-NOTIF-13"], || {
            let toast = toast_of(&app.query(), &b1).must("the distro's toast")["id"].as_str().must("toast id").to_owned();
            app.toast_activate(&toast).must("toast activate");
            let state = app.check_invariants();
            assert_eq!(
                (&state["facts"]["env"], &state["selected_worktree"], &state["active_tab"]),
                (&json!(FAKE), &json!(wt_b), &json!(b1)),
                "{state:#}"
            );
            assert_eq!(counts(&state).0, title(2), "a blocked agent stays blocked when shown: {state:#}");
        });
        j.step("a click on native's Attention row: native, its worktree and that tab", &["AC-PANEL-22"], || {
            app.click_shown(&format!("panel.attention.row:{a1}"));
            let state = until(&mut app, "native's agent shown", |state| {
                (state["facts"]["env"] == "native" && state["active_tab"] == a1.as_str()).then(|| state.clone())
            });
            assert_eq!(state["selected_worktree"], wt_a.as_str(), "{state:#}");
            app.check_invariants();
        });
        j.step("an error in native's hidden tab counts as blocked; seen, the title drops to (1)", &[
            "AC-NOTIF-10", "AC-TRAY-23", "AC-RAIL-07", "AC-STAT-14",
        ], || {
            show_tab(&mut app, &shell_a);
            report(&t.a, &ctl_a1, &a1, "error");
            let state = until(&mut app, "the unseen error", |state| {
                (row(state, "strip", &a1)?["status"] == "error").then(|| state.clone())
            });
            assert_eq!(counts(&state), (title(2), json!("1"), json!("1")), "{state:#}");
            for tab in [&a1, &a2] {
                show_tab(&mut app, tab);
            }
            let state = until(&mut app, "native's results seen", |state| {
                (attention(state) == [n_b1.clone()]).then(|| state.clone())
            });
            assert_eq!(counts(&state), (title(1), Value::Null, json!("1")), "{state:#}");
            for tab in [&a1, &a2] {
                assert_eq!(agent_listed(&t.a, tab)["seen"], true, "seen lives in the daemon: {tab}");
            }
        });
        let lock = hold_spawn_lock(&t.b);
        j.step("the distro's daemon killed and kept down: its count leaves the title and its badge, its rows Attention", &[
            "AC-NOTIF-10", "AC-TRAY-23", "AC-RAIL-07", "AC-PANEL-20", "AC-PANEL-25",
        ], || {
            kill_core(&t.b);
            until(&mut app, "the distro disconnected", |state| {
                (env_facts(state, FAKE)["phase"] != "connected").then_some(())
            });
            app.wait(json!({"path": "$.title", "eq": title(0)}));
            // Its state is unknown while it is not connected: no badge (DECISIONS 2026-12-16), title = Σ badges (I10).
            let state = until(&mut app, "the distro's badge gone", |state| {
                rail(state, FAKE)["badge"].is_null().then(|| state.clone())
            });
            assert_eq!(counts(&state), (title(0), Value::Null, Value::Null), "{state:#}");
            assert_eq!(attention(&state), Vec::<String>::new(), "{state:#}");
            assert!(row(&state, "agents", &b1).is_some(), "Agents keeps the distro's cached agent: {state:#}");
            app.check_invariants();
        });
        j.step("the distro's daemon back: its agent resumed, the lists recomputed, every surface as its daemon says", &[
            "AC-AGENT-19", "AC-PANEL-20", "AC-NOTIF-10",
        ], || {
            drop(lock);
            advance_until(&mut app, "the distro reconnected", |state| env_facts(state, FAKE)["phase"] == "connected");
            until(&mut app, "the distro's agent resumed", |_| running(&t.b, &b1).then_some(()));
            let state = until(&mut app, "the app agrees with both daemons again", |state| {
                let blocked = agrees(state, "native", &t.a)? + agrees(state, FAKE, &t.b)?;
                (state["title"] == title(blocked)).then(|| state.clone())
            });
            let rows = attention(&state);
            let mut unique = rows.clone();
            unique.sort();
            unique.dedup();
            assert_eq!(rows.len(), unique.len(), "no duplicate Attention rows: {state:#}");
            app.check_invariants();
        });
    }
}
