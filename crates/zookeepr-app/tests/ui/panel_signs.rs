//! What the panel says at a glance: what waits in a folded project (AC-TREE-25), the last words of an agent (AC-PANEL-62), and
//! `Mark everything as read` (AC-PANEL-61); the lines and
//! commits git counts on a worktree's row (AC-TREE-28, AC-TREE-30); and the menu that copies its path and branch (AC-TREE-29).

use zookeepr_proto::model::LineCount;

use crate::{
    agents::core_key,
    conn::{App, Home},
    harness::{Backend, Scenario, Spec, case, contrast::contrast_ratio, fake_core::real_id, render::Driver, spec::Rgb},
    tree::{c3, c3_app, feed, has_ink, part},
};

/// AC-TREE-25 (c3-main): folded, zookeepr shows its asking agent as a number and its unseen result as the done glyph; open, its
/// worktrees say it, and herdr, where nothing waits, shows neither.
#[test]
fn ac_tree_25_a_folded_project_shows_that_something_inside_is_done() {
    case(
        "ac_tree_25_a_folded_project_shows_that_something_inside_is_done",
        Some("AC-TREE-25"),
        "c3-main",
        "interact",
        || {
            let mut d = Scenario::new("c3-main").open();
            let core = core_key("c3-main");
            let sign = |part: &str, project: &str| format!("panel.tree.row.{part}:{}", real_id(&core, project));
            assert!(d.layout().ids_matching("panel.tree.row.done:").is_empty());
            for project in ["p_zookeepr", "p_herdr_app"] {
                d.click(&format!("panel.tree.row:{}", real_id(&core, project)));
            }
            let shot = d.layout();
            let (count, done) = (sign("count", "p_zookeepr"), sign("done", "p_zookeepr"));
            assert!(shot.has_id(&count) && shot.has_id(&done));
            assert!(shot.bounds_of(&count).right() <= shot.bounds_of(&done).x);
            assert!(!shot.has_id(&sign("done", "p_herdr_app")));
        },
    );
}

/// AC-PANEL-62: the last words of an agent at rest stand under its name where the panel has room for them in every row, and
/// nowhere when it has not.
#[test]
fn ac_panel_62_the_last_words_of_an_agent_stand_under_its_name() {
    case(
        "ac_panel_62_the_last_words_of_an_agent_stand_under_its_name",
        Some("AC-PANEL-62"),
        "c3-main",
        "interact",
        || {
            for (scenario, room) in [("c3-main", true), ("s-agents-overflow", false)] {
                let mut d = Scenario::new(scenario).open();
                let extra = d.add_agent("t_dot_pi", "Login", &[("idle", "Login works. Tests are green.")]);
                let (row, words) = (
                    format!("panel.agents.row:{}", extra.id),
                    format!("panel.agents.row.words:{}", extra.id),
                );
                d.settle_cores();
                let shot = d.layout();
                assert_eq!(shot.has_id(&words), room, "{scenario}");
                if room {
                    let (row, words) = (shot.bounds_of(&row), shot.bounds_of(&words));
                    assert!(
                        words.y > row.y + 12.0 && words.bottom() <= row.bottom(),
                        "{words:?} in {row:?}"
                    );
                    let working = format!(
                        "panel.agents.row.words:{}",
                        real_id(&core_key("c3-main"), "t_login_codex")
                    );
                    assert!(!shot.has_id(&working), "one at work has its glyph");
                }
            }
        },
    );
}

/// AC-PANEL-61: the button on Attention's header takes every unseen result out at once, and stays away while only questions are
/// left, which are answered, not read.
#[test]
fn ac_panel_61_mark_everything_as_read() {
    let mut home = Home::new();
    let mut app = App::open(&home);
    app.connected(&mut home);
    // They report once another tab is in front.
    let go = home.state().join("go");
    for state in ["done", "blocked"] {
        let go = go.display();
        let (wait, report) = if cfg!(windows) {
            (
                format!("while (-not (Test-Path '{go}')) {{ Start-Sleep -Milliseconds 100 }}"),
                format!("[Console]::Write(\"$([char]27)]7501;state={state}$([char]7)\"); [void][Console]::ReadLine()"),
            )
        } else {
            (
                format!("until [ -e {go} ]; do sleep 0.1; done"),
                format!("printf '\\033]7501;state={state}\\033\\\\'; read x"),
            )
        };
        app.new_tab_and_run(&format!("echo up; {wait}; {report}"), "up");
    }
    app.new_tab_and_run("echo front", "front");
    std::fs::write(&go, "").expect("the go");
    let waiting = |a: &mut App| a.driver.layout().ids_matching("panel.attention.row:").len();
    app.wait("both that wait", |a| waiting(a) == 2);
    app.driver.hover("panel.attention.header").click("panel.attention.read");
    app.wait("only the question to stay", |a| {
        // A status shows at most so often on the clock the test moves (AC-STAT-13).
        a.driver.advance(std::time::Duration::from_millis(250));
        waiting(a) == 1
    });
    app.driver.hover("panel.attention.header");
    assert!(!app.driver.layout().has_id("panel.attention.read"));
}

/// AC-PANEL-63 (c3-main): under the pointer a row in Agents and Attention shows its menu button, and nothing of the time that
/// stood there, however long it is.
#[test]
fn ac_panel_63_a_rows_menu_button_takes_the_place_of_its_time() {
    case(
        "ac_panel_63_a_rows_menu_button_takes_the_place_of_its_time",
        Some("AC-PANEL-63"),
        "c3-main",
        "probe",
        || {
            let mut d = Scenario::new("c3-main").open();
            let tab = real_id(&core_key("c3-main"), "t_zk_codex");
            for list in ["agents", "attention"] {
                let shot = d.hover(&format!("panel.{list}.row:{tab}")).capture();
                let more = shot.bounds_of(&format!("panel.{list}.row.more:{tab}"));
                let time = shot.bounds_of(&format!("panel.{list}.row.time:{tab}"));
                assert!(time.x < more.x, "the time is the wider one: {time:?} {more:?}");
                let left = crate::harness::ids::Rect {
                    w: more.x - time.x,
                    ..time
                };
                if shot.backend.has_pixels() {
                    let fill = crate::harness::Spec::get().color("fill_hover");
                    shot.probe_region(left, fill);
                }
            }
        },
    );
}

/// AC-TREE-29 (c3-main): a worktree's menu copies its path and its branch.
#[test]
fn ac_tree_29_a_worktrees_path_and_branch_are_copied() {
    case(
        "ac_tree_29_a_worktrees_path_and_branch_are_copied",
        Some("AC-TREE-29"),
        "c3-main",
        "interact",
        || {
            let mut d = Scenario::new("c3-main").open();
            let row = format!("panel.tree.row:{}", real_id(&core_key("c3-main"), "w_ui_mockups"));
            let mut copied = |action: &str| {
                d.right_click(&row).click(&format!("palette.row:{action}"));
                // AC-COPY-15.
                assert!(d.layout().has_id("term.copied"), "{action}");
                let item = d.cx.update(|cx| cx.read_from_clipboard());
                item.and_then(|item| item.text()).unwrap_or_default()
            };
            let path = copied("worktree.copy_path");
            // Of the computer the core runs on, as its shells take it.
            let there = std::path::Path::new(&path);
            assert!(
                there.is_absolute() && there.ends_with("ui-mockups") && there.is_dir(),
                "{path}"
            );
            assert_eq!(copied("worktree.copy_branch"), "ui-mockups");
        },
    );
}

/// AC-TREE-28: a row shows the lines the core counted, beside what git says of its branch, and the plain `*` where they would
/// cut the name.
#[test]
fn ac_tree_28_a_worktrees_row_shows_its_changed_lines() {
    case(
        "ac_tree_28_a_worktrees_row_shows_its_changed_lines",
        Some("AC-TREE-28"),
        "c3-main",
        "unit, layout",
        || {
            let mut app = c3_app(Backend::NoGpu, "ac-tree-28");
            let (projects, mut worktrees) = c3();
            let status = worktrees[3].status.as_mut().expect("Login rework has changes");
            status.lines = Some(LineCount {
                added: 214,
                removed: 31,
            });
            feed(&mut app, &projects, &worktrees);
            let id = worktrees[3].id.to_string();
            let widths = |d: &mut Driver| {
                let shot = d.layout();
                ["name", "git"].map(|cell| shot.bounds_of(&part(cell, &id)).w)
            };
            let [name, lines] = widths(&mut app.driver);
            let dump = app.driver.text_dump();
            assert!(dump.has("+214") && dump.has("−31") && dump.has("↑2"));

            worktrees[3].alias = Some("Login rework of the shop, all of it".into());
            worktrees[3].name = worktrees[3].alias.clone().unwrap_or_default();
            feed(&mut app, &projects, &worktrees);
            let [long, plain] = widths(&mut app.driver);
            assert!(long > name && plain < lines, "{long} {plain}");
            assert!(app.driver.text_dump().has("* ↑2"));
        },
    );
}

/// AC-TREE-30: `↑2` has the ink of added lines and `↓1` that of removed ones, on the selected row too, and what stands beside
/// them none; the branches of `New worktree ›` the same, whose age stays muted.
#[test]
fn ac_tree_30_ahead_is_green_and_behind_is_red() {
    case(
        "ac_tree_30_ahead_is_green_and_behind_is_red",
        Some("AC-TREE-30"),
        "c3-main, s-new-worktree-from",
        "probe",
        || {
            let code = |name: &str| {
                let value = Spec::get().raw["colors"]["code"][name].as_str();
                Rgb::parse(value.expect("a colour")).expect("a hex colour")
            };
            let (ahead, behind) = (code("plus"), code("minus"));
            for on in ["bg", "fill_selected"] {
                for ink in [ahead, behind] {
                    assert!(contrast_ratio(ink, Spec::get().color(on)) >= 4.5, "{ink} on {on}");
                }
            }
            let shot = Scenario::new("c3-main").render();
            let core = core_key("c3-main");
            // Clean files: the selected row has both, the others one each.
            for (worktree, up, down) in [
                ("w_ui_mockups", true, true),
                ("w_log_replay", true, false),
                ("w_fix_pty", false, true),
            ] {
                let cell = shot.bounds_of(&part("git", &real_id(&core, worktree)));
                assert_eq!(has_ink(&shot, cell, ahead), up, "{worktree}");
                assert_eq!(has_ink(&shot, cell, behind), down, "{worktree}");
            }
            let shot = Scenario::new("s-new-worktree-from").render();
            let end = shot.bounds_of("palette.row.end:ref:feat/login-sso");
            assert!(has_ink(&shot, end, behind) && has_ink(&shot, end, Spec::get().color("muted")));
        },
    );
}
