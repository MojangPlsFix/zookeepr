//! The app invariants (testing/E2E.md §2.6, the catalogue I1–I26 of §2.14): what holds in every settled state of
//! the real app, whatever a journey did to get there. [`crate::app_driver::AppDriver`] checks them after each step
//! that changes the app's state, on the app's `$.facts` (`zookeepr-app/src/ui/root/e2e_facts.rs`):
//!
//! - I1: the rail, the tree and the tab strip show one environment, the selected one; the tree lists exactly its
//!   projects and only its worktrees;
//! - I2, I3: every tab is a terminal of that environment in one of its project worktrees, the selected one's
//!   while a worktree is selected, and every terminal of that worktree has its tab: no tab outside a project;
//! - I4: the visible tab, while its program runs, its environment is connected and the window open, is attached,
//!   has a mirror, holds no input and shows something (the input probe,
//!   [`crate::app_driver::AppDriver::check_invariants`], adds that it echoes);
//! - I5, I16: at most 3 attachments with the window open (the visible tab and an LRU of 2), none tray-only;
//! - I6: with the window open exactly the selected environment's last `app.view` is visible, naming the visible
//!   tab; tray-only none is;
//! - I8: an open dialog, palette step or notice belongs to the selected environment: its target lives there and
//!   it opened there; a dialog acts on something the window shows now;
//! - I9: every drawn dialog or modal button lies inside the window;
//! - I10: the window title's count is the sum of the rail badges (a disconnected environment shows none);
//! - I11: an Attention row of the selected environment names one of its terminals.
//!
//! I12 (a toast click lands on its environment and tab) is checked by
//! [`crate::app_driver::AppDriver::toast_activate`]; the others need a journey's own steps.
//!
//! [`violations`] is pure; the driver polls it until it is empty, so a state the app passes through on its way
//! (a reply before its turn of work) is no violation, and one it stays in is.

use serde_json::Value;

/// The invariants `state` (a `query` reply) breaks, one sentence each; empty when every one holds or the app has no
/// session yet.
pub fn violations(state: &Value) -> Vec<String> {
    let f = &state["facts"];
    if f.is_null() {
        return Vec::new();
    }
    let env = f["env"].as_str().unwrap_or_default();
    let strs = |key: &str| -> Vec<&str> {
        f[key]
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default()
    };
    let mut out = Vec::new();
    let window_open = state["window_open"] != false;
    let rail = strs("rail_selected");
    // The rail and the strip are the window's: tray-only (a login start draws neither) they show nothing.
    if window_open && rail != [env] {
        out.push(format!("the rail selects {rail:?} while the window shows {env}"));
    }
    let strip = strs("strip");
    let tree_worktrees = strs("tree_worktrees");
    let tree_projects = strs("tree_projects");
    belongs(f, env, &mut out);
    attachments(f, env, window_open, &mut out);
    buttons_inside(state, &mut out);
    title_count(state, &mut out);
    if let Some(dialog) = f["dialog"].as_object() {
        let target = dialog.get("target").and_then(Value::as_str).unwrap_or_default();
        let (shown, place) = match dialog.get("kind").and_then(Value::as_str).unwrap_or_default() {
            "close_tab" => (strip.contains(&target), "tab strip"),
            "remove_worktree" | "hide_worktree" => (tree_worktrees.contains(&target), "tree's worktrees"),
            "remove_project" => (tree_projects.contains(&target), "tree's projects"),
            _ => (true, ""),
        };
        if !shown {
            out.push(format!(
                "the open dialog acts on {target}, which the {place} of {env} no longer shows"
            ));
        }
    }
    // The lists below are compared with the core's once it answered; a cached snapshot or a lost link may lag.
    if f["phase"] != "connected" || f["stale"] != false {
        return out;
    }
    let env_projects = strs("env_projects");
    let env_worktrees: Vec<(&str, &str)> = f["env_worktrees"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|w| Some((w["id"].as_str()?, w["path"].as_str()?)))
                .collect()
        })
        .unwrap_or_default();
    for p in tree_projects.iter().filter(|p| !env_projects.contains(p)) {
        out.push(format!("the tree lists project {p}, which {env} does not have"));
    }
    for p in env_projects.iter().filter(|p| !tree_projects.contains(p)) {
        out.push(format!("the tree misses project {p} of {env}"));
    }
    for w in tree_worktrees
        .iter()
        .filter(|w| !env_worktrees.iter().any(|(id, _)| id == *w))
    {
        out.push(format!("the tree lists worktree {w}, which {env} does not have"));
    }
    let terminals = f["terminals"].as_array().map(Vec::as_slice).unwrap_or_default();
    let terminal = |id: &str| terminals.iter().find(|t| t["id"] == id);
    let pending = strs("pending");
    let selected = f["tree_selected"].as_str();
    let selected_path = selected.and_then(|s| env_worktrees.iter().find(|(id, _)| *id == s).map(|(_, p)| *p));
    if window_open && selected.is_some() && f["strip_worktree"].as_str() != selected {
        out.push(format!(
            "the tab strip shows worktree {}, the tree selects {}",
            f["strip_worktree"],
            selected.unwrap_or_default()
        ));
    }
    for tab in &strip {
        if pending.contains(tab) {
            continue;
        }
        let Some(t) = terminal(tab) else {
            out.push(format!("tab {tab} is not a terminal of {env}"));
            continue;
        };
        let worktree = t["worktree"].as_str().unwrap_or_default();
        if !env_worktrees.iter().any(|(_, path)| *path == worktree) {
            out.push(format!(
                "tab {tab} ({worktree}) belongs to no project worktree of {env}"
            ));
        } else if selected_path.is_some_and(|p| p != worktree) {
            out.push(format!(
                "tab {tab} ({worktree}) is in the strip of worktree {}",
                selected.unwrap_or_default()
            ));
        }
    }
    if let Some(path) = selected_path.filter(|_| window_open) {
        for t in terminals.iter().filter(|t| t["worktree"] == path) {
            let id = t["id"].as_str().unwrap_or_default();
            if !strip.contains(&id) {
                out.push(format!(
                    "terminal {id} of the selected worktree has no tab in the strip"
                ));
            }
        }
    }
    let ids: Vec<&str> = terminals.iter().filter_map(|t| t["id"].as_str()).collect();
    for row in f["attention"].as_array().map(Vec::as_slice).unwrap_or_default() {
        let tab = row["tab"].as_str().unwrap_or_default();
        if row["env"] == env && !ids.contains(&tab) {
            out.push(format!("the Attention row {tab} names no terminal of {env}"));
        }
    }
    let active = &f["active"];
    if let Some(id) = active["id"].as_str() {
        if !strip.contains(&id) {
            out.push(format!("the visible tab {id} is not in the tab strip"));
        }
        // Tray-only, no tab is visible: the window's mirrors are gone with it.
        let running = terminal(id).is_some_and(|t| t["running"] == true) && window_open;
        // One that another app shows says so instead.
        if active["pending"] == false && running && active["taken"] != true {
            if active["attached"] != true || active["mirror"] != true {
                out.push(format!(
                    "the visible tab {id} has no live stream (attached {}, mirror {})",
                    active["attached"], active["mirror"]
                ));
            } else if state["input_held"] == true {
                out.push(format!("the visible tab {id} holds its input: its paint never ended"));
            } else if terminal(id).is_some_and(|t| t["kind"] == "shell") && !shows_text(&state["screen"]) {
                // A shell prints its prompt; a command may rightly print nothing.
                out.push(format!("the visible tab {id} is attached but shows nothing"));
            }
        }
    }
    app_views(f, env, window_open, &mut out);
    out
}

/// I8: the open dialog, palette step and notice live in, and opened in, the selected environment `env`.
fn belongs(f: &Value, env: &str, out: &mut Vec<String>) {
    for what in ["dialog", "palette"] {
        if let Some(owner) = f[what]["env"].as_str()
            && owner != env
        {
            out.push(format!(
                "the open {what} acts on {} of {owner} while {env} is shown",
                f[what]["target"]
            ));
        }
    }
    if let Some(opened) = f["opened_in"].as_object() {
        for (what, owner) in opened {
            if let Some(owner) = owner.as_str()
                && owner != env
            {
                out.push(format!(
                    "the {what} opened in {owner} is still open while {env} is shown"
                ));
            }
        }
    }
}

/// I5, I16: the visible tab and an LRU of 2 with the window open, nothing tray-only.
fn attachments(f: &Value, env: &str, window_open: bool, out: &mut Vec<String>) {
    let attached: Vec<String> = f["envs"]
        .as_array()
        .map(|envs| {
            envs.iter()
                .flat_map(|e| {
                    let id = e["id"].as_str().unwrap_or_default().to_owned();
                    e["attached"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(move |t| Some(format!("{id}/{}", t.as_str()?)))
                })
                .collect()
        })
        .unwrap_or_default();
    let most = if window_open { 3 } else { 0 };
    if attached.len() > most {
        out.push(format!(
            "{} attachments {attached:?} (at most {most} with the window {}; {env} is shown)",
            attached.len(),
            if window_open { "open" } else { "closed" }
        ));
    }
}

/// I6: exactly the selected environment's last `app.view` is visible (window open), naming the visible tab, or none
/// while a page (the settings, the Agents page, the errors) covers it or another app shows it.
fn app_views(f: &Value, env: &str, window_open: bool, out: &mut Vec<String>) {
    let visible_tab = f["active"]["id"]
        .as_str()
        .filter(|_| f["active"]["pending"] != true && f["active"]["taken"] != true && f["covered"] != true);
    for e in f["envs"].as_array().map(Vec::as_slice).unwrap_or_default() {
        let view = &e["app_view"];
        if view.is_null() {
            continue;
        }
        let id = e["id"].as_str().unwrap_or_default();
        let shown = window_open && id == env;
        if view["visible"] != shown {
            out.push(format!(
                "{id}'s last app.view says visible {} ({env} is shown)",
                view["visible"]
            ));
        } else if shown && view["visible_terminal"].as_str() != visible_tab {
            out.push(format!(
                "{id}'s last app.view names tab {}, the window shows {visible_tab:?}",
                view["visible_terminal"]
            ));
        }
    }
}

/// I9: every drawn dialog and modal button lies inside the window.
fn buttons_inside(state: &Value, out: &mut Vec<String>) {
    let size = &state["window"]["size"];
    let (Some(w), Some(h)) = (size[0].as_f64(), size[1].as_f64()) else {
        return;
    };
    for id in state["ids"].as_array().map(Vec::as_slice).unwrap_or_default() {
        let name = id["id"].as_str().unwrap_or_default();
        if id["visible"] != true || !(name.starts_with("dialog.btn:") || name.starts_with("modal.btn:")) {
            continue;
        }
        let r = |k: &str| id[k].as_f64().unwrap_or(f64::NAN);
        let (x, y, bw, bh) = (r("x"), r("y"), r("w"), r("h"));
        if !(x >= 0.0 && y >= 0.0 && x + bw <= w && y + bh <= h && bw > 0.0 && bh > 0.0) {
            out.push(format!(
                "{name} at ({x}, {y}, {bw}×{bh}) is not inside the {w}×{h} window"
            ));
        }
    }
}

/// I10: the count of the title `(N) zookeepr` (`zookeepr`: none) is the sum of the rail badges; a `9+` badge stands
/// for more than nine. The reconnecting title carries no count.
fn title_count(state: &Value, out: &mut Vec<String>) {
    let Some(title) = state["title"].as_str() else { return };
    let count = match title.strip_prefix('(').and_then(|t| t.split_once(") zookeepr")) {
        Some((n, "")) => match n.parse::<u64>() {
            Ok(n) => n,
            Err(_) => return,
        },
        _ if title == "zookeepr" => 0,
        _ => return,
    };
    let badges: Vec<&str> = state["rail"]
        .as_array()
        .map(|rail| rail.iter().filter_map(|b| b["badge"].as_str()).collect())
        .unwrap_or_default();
    let (sum, overflow) = badges
        .iter()
        .fold((0u64, false), |(sum, over), b| match b.parse::<u64>() {
            Ok(n) => (sum + n, over),
            // `9+`: at least ten.
            Err(_) => (sum + 10, true),
        });
    if if overflow { count < sum } else { count != sum } {
        out.push(format!(
            "the title {title:?} counts {count}, the rail badges {badges:?} sum to {sum}"
        ));
    }
}

/// Whether `$.screen` has a non-blank line.
fn shows_text(screen: &Value) -> bool {
    screen
        .as_array()
        .is_some_and(|lines| lines.iter().any(|l| l.as_str().is_some_and(|l| !l.trim().is_empty())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A settled window: native selected everywhere, worktree w1 of project p1 with its shell t1 visible.
    fn good() -> Value {
        json!({
            "screen": ["$ "],
            "facts": {
                "env": "native", "phase": "connected", "stale": false,
                "rail_selected": ["native"],
                "env_projects": ["p1"],
                "env_worktrees": [{"id": "w1", "path": "/src/app"}, {"id": "w2", "path": "/src/app.worktrees/b"}],
                "tree_projects": ["p1"], "tree_worktrees": ["w1", "w2"], "tree_selected": "w1",
                "strip_worktree": "w1", "strip": ["t1", "pending:1"], "pending": ["pending:1"],
                "terminals": [
                    {"id": "t1", "worktree": "/src/app", "kind": "shell", "running": true},
                    {"id": "t2", "worktree": "/src/app.worktrees/b", "kind": "shell", "running": true},
                ],
                "active": {"id": "t1", "pending": false, "attached": true, "mirror": true},
                "dialog": null,
            }
        })
    }

    fn broken(edit: impl FnOnce(&mut Value)) -> Vec<String> {
        let mut state = good();
        edit(&mut state);
        violations(&state)
    }

    #[test]
    fn the_title_counts_the_rail_badges() {
        let with = |title: &str, badges: Value| {
            broken(|s| {
                s["title"] = json!(title);
                s["rail"] = badges;
            })
        };
        let rail = |a: Value, b: Value| json!([{"id": "native", "badge": a}, {"id": "wsl:Fake", "badge": b}]);
        assert_eq!(with("(2) zookeepr", rail(json!("1"), json!("1"))), Vec::<String>::new());
        assert_eq!(with("zookeepr", rail(Value::Null, Value::Null)), Vec::<String>::new());
        assert_eq!(
            with("(12) zookeepr", rail(json!("9+"), json!("1"))),
            Vec::<String>::new()
        );
        assert_eq!(
            with("Reconnecting… zookeepr", rail(json!("1"), Value::Null)),
            Vec::<String>::new()
        );
        assert_eq!(
            with("(1) zookeepr", rail(json!("1"), json!("1"))),
            ["the title \"(1) zookeepr\" counts 1, the rail badges [\"1\", \"1\"] sum to 2"]
        );
        assert_eq!(
            with("zookeepr", rail(Value::Null, json!("1"))).len(),
            1,
            "a badge the title misses"
        );
        assert_eq!(
            with("(3) zookeepr", rail(json!("1"), Value::Null)).len(),
            1,
            "a count no badge shows"
        );
        assert_eq!(
            with("(10) zookeepr", rail(json!("9+"), json!("1"))).len(),
            1,
            "9+ and 1 are at least 11"
        );
    }

    #[test]
    fn a_settled_window_breaks_nothing() {
        assert_eq!(violations(&good()), Vec::<String>::new());
        assert_eq!(violations(&json!({"facts": null})), Vec::<String>::new());
    }

    #[test]
    fn every_part_shows_the_selected_environment() {
        let v = broken(|s| s["facts"]["rail_selected"] = json!(["wsl:Fake"]));
        assert_eq!(v, ["the rail selects [\"wsl:Fake\"] while the window shows native"]);
        let v = broken(|s| s["facts"]["rail_selected"] = json!([]));
        assert_eq!(v.len(), 1, "{v:?}");
        let v = broken(|s| s["facts"]["tree_projects"] = json!(["p1", "q9"]));
        assert_eq!(v, ["the tree lists project q9, which native does not have"]);
        let v = broken(|s| s["facts"]["tree_worktrees"] = json!(["w1", "x9"]));
        assert_eq!(v, ["the tree lists worktree x9, which native does not have"]);
        let v = broken(|s| s["facts"]["strip"] = json!(["t1", "t9"]));
        assert_eq!(v, ["tab t9 is not a terminal of native"]);
        let v = broken(|s| s["facts"]["strip_worktree"] = json!("w2"));
        assert_eq!(v, ["the tab strip shows worktree \"w2\", the tree selects w1"]);
    }

    #[test]
    fn tray_only_shows_no_rail_and_no_strip() {
        // A login start before any window: no rail selection and no strip, while the tree has its selection.
        let tray_only = |s: &mut Value| {
            s["window_open"] = json!(false);
            s["facts"]["rail_selected"] = json!([]);
            s["facts"]["strip_worktree"] = Value::Null;
            s["facts"]["strip"] = json!([]);
            s["facts"]["active"] = Value::Null;
        };
        assert_eq!(broken(tray_only), Vec::<String>::new());
        let v = broken(|s| {
            tray_only(s);
            s["window_open"] = json!(true);
        });
        assert_eq!(
            v,
            [
                "the rail selects [] while the window shows native",
                "the tab strip shows worktree null, the tree selects w1",
                "terminal t1 of the selected worktree has no tab in the strip",
            ]
        );
    }

    #[test]
    fn no_tab_outside_a_project_or_its_worktree() {
        let v = broken(|s| s["facts"]["terminals"][0]["worktree"] = json!("/home/u"));
        assert_eq!(v, ["tab t1 (/home/u) belongs to no project worktree of native"]);
        let v = broken(|s| s["facts"]["strip"] = json!(["t1", "t2"]));
        assert_eq!(v, ["tab t2 (/src/app.worktrees/b) is in the strip of worktree w1"]);
        // No worktree selected (no project): a tab still needs one.
        let v = broken(|s| {
            s["facts"]["tree_selected"] = Value::Null;
            s["facts"]["terminals"][0]["worktree"] = json!("/home/u");
        });
        assert_eq!(v, ["tab t1 (/home/u) belongs to no project worktree of native"]);
    }

    #[test]
    fn the_visible_tab_is_live() {
        let v = broken(|s| s["facts"]["active"]["attached"] = json!(false));
        assert_eq!(
            v,
            ["the visible tab t1 has no live stream (attached false, mirror true)"]
        );
        let v = broken(|s| {
            s["facts"]["active"]["attached"] = json!(false);
            s["facts"]["active"]["taken"] = json!(true);
        });
        assert_eq!(v, [""; 0]);
        let v = broken(|s| s["facts"]["active"]["mirror"] = json!(false));
        assert_eq!(
            v,
            ["the visible tab t1 has no live stream (attached true, mirror false)"]
        );
        let v = broken(|s| s["screen"] = json!(["", "  "]));
        assert_eq!(v, ["the visible tab t1 is attached but shows nothing"]);
        let v = broken(|s| s["screen"] = Value::Null);
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(
            broken(|s| {
                s["screen"] = json!([]);
                s["facts"]["terminals"][0]["kind"] = json!("command");
            })
            .is_empty(),
            "a silent command"
        );
        let v = broken(|s| s["facts"]["active"]["id"] = json!("t2"));
        assert!(
            v.contains(&"the visible tab t2 is not in the tab strip".to_owned()),
            "{v:?}"
        );
        // An exited program, a pending tab, a closed window: nothing to stream.
        assert!(
            broken(|s| {
                s["window_open"] = json!(false);
                s["facts"]["active"]["mirror"] = json!(false);
            })
            .is_empty()
        );
        assert!(
            broken(|s| {
                s["facts"]["terminals"][0]["running"] = json!(false);
                s["facts"]["active"]["attached"] = json!(false);
            })
            .is_empty()
        );
        assert!(
            broken(|s| {
                s["facts"]["active"] = json!({"id": "pending:1", "pending": true, "attached": false, "mirror": true});
                s["screen"] = json!([]);
            })
            .is_empty()
        );
    }

    #[test]
    fn the_tree_strip_and_attention_cover_the_environment() {
        let v = broken(|s| s["facts"]["tree_projects"] = json!([]));
        assert_eq!(v, ["the tree misses project p1 of native"]);
        let v = broken(|s| s["facts"]["strip"] = json!(["pending:1"]));
        assert!(
            v.contains(&"terminal t1 of the selected worktree has no tab in the strip".to_owned()),
            "{v:?}"
        );
        let v = broken(|s| {
            s["facts"]["attention"] = json!([{"env": "native", "tab": "t9"}, {"env": "wsl:X", "tab": "t8"}])
        });
        assert_eq!(v, ["the Attention row t9 names no terminal of native"]);
        assert!(broken(|s| s["facts"]["attention"] = json!([{"env": "native", "tab": "t2"}])).is_empty());
        let v = broken(|s| s["input_held"] = json!(true));
        assert_eq!(v, ["the visible tab t1 holds its input: its paint never ended"]);
    }

    #[test]
    fn overlays_belong_to_the_shown_environment() {
        let v = broken(|s| s["facts"]["dialog"] = json!({"kind": "close_tab", "target": "t1", "env": "wsl:Fake"}));
        assert_eq!(v, ["the open dialog acts on \"t1\" of wsl:Fake while native is shown"]);
        let v = broken(|s| s["facts"]["palette"] = json!({"target": "p7", "env": "wsl:Fake"}));
        assert_eq!(v, ["the open palette acts on \"p7\" of wsl:Fake while native is shown"]);
        assert!(broken(|s| s["facts"]["palette"] = json!({"target": null, "env": null})).is_empty());
        let v =
            broken(|s| s["facts"]["opened_in"] = json!({"notice": "wsl:Fake", "dialog": null, "palette": "native"}));
        assert_eq!(v, ["the notice opened in wsl:Fake is still open while native is shown"]);
    }

    #[test]
    fn attachments_and_app_views_follow_the_window() {
        let envs = |a: Value, b: Value| {
            json!([
                {"id": "native", "attached": a, "app_view": {"visible": true, "visible_terminal": "t1"}},
                {"id": "wsl:Fake", "attached": b, "app_view": {"visible": false, "visible_terminal": null}},
            ])
        };
        assert!(broken(|s| s["facts"]["envs"] = envs(json!(["t1", "t2"]), json!(["u1"]))).is_empty());
        let v = broken(|s| s["facts"]["envs"] = envs(json!(["t1", "t2"]), json!(["u1", "u2"])));
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].starts_with("4 attachments"), "{v:?}");
        let v = broken(|s| {
            s["window_open"] = json!(false);
            s["facts"]["envs"] = json!([{"id": "native", "attached": ["t1"], "app_view": null}]);
        });
        assert_eq!(
            v,
            ["1 attachments [\"native/t1\"] (at most 0 with the window closed; native is shown)"]
        );
        let v = broken(|s| {
            s["facts"]["envs"] = envs(json!(["t1"]), json!([]));
            s["facts"]["envs"][1]["app_view"]["visible"] = json!(true);
        });
        assert_eq!(v, ["wsl:Fake's last app.view says visible true (native is shown)"]);
        let v = broken(|s| {
            s["facts"]["envs"] = envs(json!(["t1"]), json!([]));
            s["facts"]["envs"][0]["app_view"]["visible_terminal"] = json!("t2");
        });
        assert_eq!(
            v,
            ["native's last app.view names tab \"t2\", the window shows Some(\"t1\")"]
        );
        // Under a page nobody sees the tab: a view that still names it is wrong, one that names none is right.
        let covered = |named: Value| {
            broken(|s| {
                s["facts"]["covered"] = json!(true);
                s["facts"]["envs"] = envs(json!(["t1"]), json!([]));
                s["facts"]["envs"][0]["app_view"]["visible_terminal"] = named;
            })
        };
        assert!(covered(Value::Null).is_empty());
        // The same once another app shows it.
        let taken = |named: Value| {
            broken(|s| {
                s["facts"]["active"]["taken"] = json!(true);
                s["facts"]["envs"] = envs(json!(["t1"]), json!([]));
                s["facts"]["envs"][0]["app_view"]["visible_terminal"] = named;
            })
        };
        assert_eq!((taken(Value::Null).len(), taken(json!("t1")).len()), (0, 1));
        assert_eq!(
            covered(json!("t1")),
            ["native's last app.view names tab \"t1\", the window shows None"]
        );
        let v = broken(|s| {
            s["window_open"] = json!(false);
            s["facts"]["envs"] = envs(json!([]), json!([]));
        });
        assert_eq!(v, ["native's last app.view says visible true (native is shown)"]);
    }

    #[test]
    fn dialog_buttons_lie_inside_the_window() {
        let at = |x: f64, w: f64| {
            broken(|s| {
                s["window"] = json!({"size": [800.0, 600.0]});
                s["ids"] = json!([
                    {"id": "dialog.btn:action", "x": x, "y": 100.0, "w": w, "h": 28.0, "visible": true},
                    {"id": "tabs.add", "x": -50.0, "y": 0.0, "w": 10.0, "h": 10.0, "visible": true},
                    {"id": "modal.btn:cancel", "x": 900.0, "y": 0.0, "w": 10.0, "h": 10.0, "visible": false},
                ]);
            })
        };
        assert!(at(700.0, 100.0).is_empty());
        assert_eq!(at(701.0, 100.0).len(), 1);
        assert_eq!(at(-1.0, 100.0).len(), 1);
        assert_eq!(at(10.0, 0.0).len(), 1);
    }

    #[test]
    fn a_lagging_link_skips_the_core_comparisons_only() {
        let lagging = |s: &mut Value| {
            s["facts"]["strip"] = json!(["t9"]);
            s["facts"]["active"]["attached"] = json!(false);
        };
        for (key, value) in [("phase", json!("disconnected")), ("stale", json!(true))] {
            assert!(
                broken(|s| {
                    lagging(s);
                    s["facts"][key] = value.clone();
                })
                .is_empty()
            );
            let v = broken(|s| {
                s["facts"][key] = value;
                s["facts"]["rail_selected"] = json!(["wsl:Fake"]);
            });
            assert_eq!(v.len(), 1, "the rail is still compared: {v:?}");
        }
    }

    #[test]
    fn a_dialog_belongs_to_what_the_window_shows() {
        let dialog =
            |kind: &str, target: &str| broken(|s| s["facts"]["dialog"] = json!({"kind": kind, "target": target}));
        assert!(dialog("close_tab", "t1").is_empty());
        assert_eq!(
            dialog("close_tab", "t2"),
            ["the open dialog acts on t2, which the tab strip of native no longer shows"]
        );
        assert!(dialog("remove_worktree", "w2").is_empty());
        assert_eq!(dialog("remove_worktree", "w9").len(), 1);
        assert!(dialog("hide_worktree", "w1").is_empty());
        assert_eq!(dialog("hide_worktree", "w9").len(), 1);
        assert!(dialog("remove_project", "p1").is_empty());
        assert_eq!(
            dialog("remove_project", "p9"),
            ["the open dialog acts on p9, which the tree's projects of native no longer shows"]
        );
        assert!(broken(|s| s["facts"]["dialog"] = json!({"kind": "quit_and_stop", "target": null})).is_empty());
        // Checked before the link settles: a switch to a stopped distro still drops another env's dialog.
        let v = broken(|s| {
            s["facts"]["phase"] = json!("starting");
            s["facts"]["dialog"] = json!({"kind": "close_tab", "target": "t7"});
        });
        assert_eq!(v.len(), 1, "{v:?}");
    }
}
