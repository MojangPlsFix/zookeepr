//! M3.U1 Agents list, M3.U2 Attention strip, M3.U13 section splitters and M3.U11 the search through the root
//! against FakeCore (statuses seeded as OSC 7501 reports): section order and gaps, the stable Agents order, the
//! `+N` and `+n idle` entries, rows that jump to their tab, `Ctrl+Shift+A`, `Ctrl+Shift+O`, the
//! splitter drags with double-click and palette resets, and the short window.

use gpui::{MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, Point, px};
use zookeepr_app::{ui::root::RootView, vm::palette::Mode};

use crate::harness::{Backend, Scenario, case, fake_core::real_id, render::Driver, scenario::Fixture};
use crate::tree::root_of;

fn open(id: &str) -> (Driver, String) {
    let key = Fixture::load(id).core_key().expect("an app-root scenario");
    (Scenario::new(id).backend(Backend::NoGpu).open(), key)
}

fn att(key: &str, tab: &str) -> String {
    format!("panel.attention.row:{}", real_id(key, tab))
}

fn agent(key: &str, tab: &str) -> String {
    format!("panel.agents.row:{}", real_id(key, tab))
}

/// The search's row key of fixture tab `tab` (FakeCore's environment is the selected one).
fn session_key(driver: &mut Driver, key: &str, tab: &str) -> String {
    let root = root_of(driver);
    let env = driver
        .cx
        .update(|cx| root.read(cx).selected_env().map(str::to_owned))
        .expect("connected");
    format!("session:{env}/{}", real_id(key, tab))
}

fn mode(driver: &mut Driver) -> Option<Mode> {
    let root = root_of(driver);
    driver
        .cx
        .update(|cx| root.read(cx).palette().map(|p| p.read(cx).palette().mode().clone()))
}

/// The keys of the open palette's listed rows.
fn palette_keys(driver: &mut Driver) -> Vec<String> {
    let root = root_of(driver);
    driver.cx.update(|cx| {
        root.read(cx).palette().map_or_else(Vec::new, |p| {
            let p = p.read(cx).palette();
            p.results().iter().map(|r| p.items()[r.index].id.to_string()).collect()
        })
    })
}

fn active(driver: &mut Driver) -> Option<String> {
    let root = root_of(driver);
    driver.cx.update(|cx| root.read(cx).active_tab().map(str::to_owned))
}

fn caps(driver: &mut Driver) -> (Option<u32>, Option<u32>) {
    let root = root_of(driver);
    driver.cx.update(|cx| {
        let panel = root.read(cx).ui_state().panel;
        (panel.attention_height, panel.agents_height)
    })
}

fn run(driver: &mut Driver, id: &str) {
    let root = root_of(driver);
    driver
        .cx
        .update_window(driver.window, |_, window, cx| {
            root.update(cx, |root: &mut RootView, cx| root.run_action(id, window, cx))
        })
        .expect("window open");
    driver.cx.run_until_parked();
}

fn dispatch(driver: &mut Driver, event: PlatformInput) {
    driver
        .cx
        .update_window(driver.window, |_, window, cx| window.dispatch_event(event, cx))
        .expect("window open");
    driver.cx.run_until_parked();
}

fn at(x: f32, y: f32) -> Point<gpui::Pixels> {
    Point { x: px(x), y: px(y) }
}

/// `drag <id> dy = <dy>`: press the band's centre, move in four steps, release.
fn drag(driver: &mut Driver, id: &str, dy: f32) {
    let (x, y) = driver.bounds_now(id).center();
    let down = |click_count| MouseDownEvent {
        button: MouseButton::Left,
        position: at(x, y),
        click_count,
        ..Default::default()
    };
    dispatch(driver, PlatformInput::MouseDown(down(1)));
    for step in 1..=4 {
        dispatch(
            driver,
            PlatformInput::MouseMove(MouseMoveEvent {
                position: at(x, y + dy * step as f32 / 4.0),
                pressed_button: Some(MouseButton::Left),
                ..Default::default()
            }),
        );
    }
    dispatch(
        driver,
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position: at(x, y + dy),
            click_count: 1,
            ..Default::default()
        }),
    );
}

fn double_click(driver: &mut Driver, id: &str) {
    let (x, y) = driver.bounds_now(id).center();
    for click_count in [1, 2] {
        dispatch(
            driver,
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: at(x, y),
                click_count,
                ..Default::default()
            }),
        );
        dispatch(
            driver,
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position: at(x, y),
                click_count,
                ..Default::default()
            }),
        );
    }
}

/// AC-PANEL-17, AC-PANEL-19, AC-PANEL-24 (c3-main): Attention under the search with its blocked then done row, a
/// `section_gap` above the Projects header; Agents at the bottom in environment → project → worktree → tab order,
/// each row glyph · harness icon · label · time.
#[test]
fn ac_panel_17_19_24_c3_main_sections() {
    case(
        "ac_panel_17_19_24_c3_main_sections",
        Some("AC-PANEL-24"),
        "c3-main",
        "layout",
        || {
            let (mut driver, key) = open("c3-main");
            let shot = driver.capture();
            let (plan, zk) = (att(&key, "t_update_ui_plan"), att(&key, "t_zk_codex"));
            shot.assert_vertical_order(&[
                "panel.search",
                "panel.attention.header",
                &plan,
                &zk,
                "panel.tree.header",
            ]);
            let gap = shot.bounds_of("panel.tree.header").y - shot.bounds_of("panel.attention").bottom();
            assert!((gap - 12.0).abs() <= 1.0, "section gap {gap}");
            let rows = [
                "t_zk_codex",
                "t_update_ui_plan",
                "t_login_codex",
                "t_herdr_omp",
                "t_dot_pi",
            ]
            .map(|t| agent(&key, t));
            let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
            let mut order = vec!["panel.agents.header"];
            order.extend(&rows);
            shot.assert_vertical_order(&order);
            shot.assert_inside(rows[0], "panel.agents");
            let panel = shot.bounds_of("panel");
            assert!((shot.bounds_of("panel.agents").bottom() - panel.bottom()).abs() <= 1.0);
            let time = format!("panel.agents.row.time:{}", real_id(&key, "t_zk_codex"));
            assert!(shot.bounds_of(&time).right() <= shot.bounds_of(rows[0]).right());
        },
    );
}

/// AC-PANEL-18 (s-attention-empty): no blocked or done-unseen agent, so no Attention header or rows; the Projects
/// header takes the place the Attention header has in c3-main, right under the search.
#[test]
fn ac_panel_18_no_attention_moves_projects_up() {
    case(
        "ac_panel_18_no_attention_moves_projects_up",
        Some("AC-PANEL-18"),
        "s-attention-empty",
        "layout",
        || {
            let (mut driver, _) = open("s-attention-empty");
            let shot = driver.capture();
            assert!(
                shot.ids_matching("panel.attention").is_empty(),
                "{:?}",
                shot.ids_matching("panel.attention")
            );
            shot.assert_vertical_order(&["panel.search", "panel.tree.header"]);
            // One connected app at a time.
            drop(driver);
            let (mut main, _) = open("c3-main");
            let main = main.capture();
            let (got, want) = (
                shot.bounds_of("panel.tree.header").y,
                main.bounds_of("panel.attention.header").y,
            );
            assert!(
                (got - want).abs() <= shot.layout_tolerance(),
                "Projects header at {got}, Attention's at {want}"
            );
        },
    );
}

/// AC-PANEL-21 (s-attention-overflow): two rows, then `+2`, which opens the search on the other two items.
#[test]
fn ac_panel_21_two_rows_and_more() {
    case(
        "ac_panel_21_two_rows_and_more",
        Some("AC-PANEL-21"),
        "s-attention-overflow",
        "interact",
        || {
            let (mut driver, key) = open("s-attention-overflow");
            let shot = driver.capture();
            shot.assert_vertical_order(&[
                &att(&key, "t_fix_claude"),
                &att(&key, "t_update_ui_plan"),
                "panel.attention.more",
            ]);
            shot.assert_absent(&att(&key, "t_zk_codex"));
            driver.click("panel.attention.more");
            assert_eq!(mode(&mut driver), Some(Mode::Search));
            let keys = palette_keys(&mut driver);
            let want = ["t_zk_codex", "t_herdr_omp"].map(|t| session_key(&mut driver, &key, t));
            assert_eq!(keys, want);
        },
    );
}

/// AC-PANEL-22 (c3-main): a click on an Attention row shows its tab in its worktree.
#[test]
fn ac_panel_22_attention_row_opens_its_tab() {
    case(
        "ac_panel_22_attention_row_opens_its_tab",
        Some("AC-PANEL-22"),
        "c3-main",
        "interact",
        || {
            let (mut driver, key) = open("c3-main");
            driver.click(&att(&key, "t_zk_codex"));
            assert_eq!(active(&mut driver), Some(real_id(&key, "t_zk_codex")));
        },
    );
}

/// AC-PANEL-27 (c3-main): `Ctrl+Shift+A` focuses the Agents list on its first row; Enter shows that agent's tab.
#[test]
fn ac_panel_27_ctrl_shift_a_then_enter() {
    case(
        "ac_panel_27_ctrl_shift_a_then_enter",
        Some("AC-PANEL-27"),
        "c3-main",
        "interact",
        || {
            let (mut driver, key) = open("c3-main");
            driver.keys("ctrl-shift-a enter");
            assert_eq!(active(&mut driver), Some(real_id(&key, "t_zk_codex")));
        },
    );
}

/// AC-KEY-15, AC-PAL-24 (search half): `Ctrl+Shift+O` opens the search as a palette step, from the terminal and from
/// the focused tree.
#[test]
fn ac_key_15_ctrl_shift_o_opens_the_search() {
    case(
        "ac_key_15_ctrl_shift_o_opens_the_search",
        Some("AC-KEY-15"),
        "c3-main",
        "interact",
        || {
            let (mut driver, key) = open("c3-main");
            driver.keys("ctrl-shift-o");
            assert_eq!(mode(&mut driver), Some(Mode::Search));
            // Every terminal of the connected environments: WSL · Ubuntu's seven and Windows' `pwsh`.
            let keys = palette_keys(&mut driver);
            assert_eq!(keys.len(), 8, "{keys:?}");
            assert!(keys.contains(&session_key(&mut driver, &key, "t_nvim")));
            assert!(keys.contains(&format!("session:native/{}", real_id(&key, "t_mc_pwsh"))));
            driver.keys("escape");
            assert_eq!(mode(&mut driver), None);
            // From the focused tree too.
            driver.keys("ctrl-shift-e ctrl-shift-o");
            assert_eq!(mode(&mut driver), Some(Mode::Search));
        },
    );
}

/// AC-PAL-18 (running part), AC-PAL-26 (s-go-to-session-message): `token refresh` lists `t_login_codex`; Enter
/// shows it.
#[test]
fn ac_pal_18_26_choosing_a_session_shows_it() {
    case(
        "ac_pal_18_26_choosing_a_session_shows_it",
        Some("AC-PAL-26"),
        "s-go-to-session-message",
        "interact",
        || {
            let (mut driver, key) = open("s-go-to-session-message");
            let root = root_of(&mut driver);
            let results = driver.cx.update(|cx| {
                root.read(cx)
                    .palette()
                    .map_or(0, |p| p.read(cx).palette().results().len())
            });
            assert_eq!(results, 1);
            driver.keys("enter");
            assert_eq!(active(&mut driver), Some(real_id(&key, "t_login_codex")));
        },
    );
}

/// AC-PANEL-26 (s-agents-overflow): past 40 % of the panel the idle agents fold into `+6 idle`.
#[test]
fn ac_panel_26_cap_and_idle_fold() {
    case(
        "ac_panel_26_cap_and_idle_fold",
        Some("AC-PANEL-26"),
        "s-agents-overflow",
        "layout",
        || {
            let (mut driver, key) = open("s-agents-overflow");
            let shot = driver.capture();
            let (agents, panel) = (shot.bounds_of("panel.agents"), shot.bounds_of("panel"));
            assert!(agents.h <= (panel.h - 32.0) * 0.4 + 1.0, "{agents:?} in {panel:?}");
            assert!(shot.has_id("panel.agents.more"));
            shot.assert_absent(&agent(&key, "t_dot_pi"));
            // Opening the fold lists every agent; the list scrolls.
            driver.click("panel.agents.more");
            driver.capture().assert_absent("panel.agents.more");
        },
    );
}

/// AC-PANEL-59: pinned rows stand on top of the Agents list in the list's own order, a plain terminal too; the idle one does
/// not fold, none has a second row, and they stay when the list below them scrolls. One that asks keeps its row, as every
/// agent does.
#[test]
fn ac_panel_59_pinned_rows_stay_on_top() {
    case(
        "ac_panel_59_pinned_rows_stay_on_top",
        Some("AC-PANEL-59"),
        "s-agents-pinned",
        "layout",
        || {
            let (mut driver, key) = open("s-agents-pinned");
            let pinned = ["t_update_ui_plan", "t_nvim", "t_dot_pi"].map(|tab| agent(&key, tab));
            let rows = |driver: &mut Driver| {
                let shot = driver.layout();
                let mut rows: Vec<(f32, String)> = shot
                    .ids_matching("panel.agents.row:")
                    .iter()
                    .map(|row| (row.bounds.y, row.id.clone()))
                    .collect();
                rows.sort_by(|a, b| a.0.total_cmp(&b.0));
                rows
            };
            let shown = rows(&mut driver);
            let ids: Vec<&String> = shown.iter().map(|(_, id)| id).collect();
            assert_eq!(ids[..3], pinned.each_ref());
            for id in &pinned {
                assert_eq!(ids.iter().filter(|row| **row == id).count(), 1, "{id}");
            }
            let shot = driver.layout();
            assert!(shot.has_id("panel.agents.more"), "the other idle ones fold");
            assert!(shot.has_id(&att(&key, "t_update_ui_plan")));

            driver.click("panel.agents.more");
            let moving = agent(&key, "t_login_codex");
            let before = rows(&mut driver);
            driver.wheel(&moving, -40.0);
            let scrolled = rows(&mut driver);
            let y = |rows: &[(f32, String)], id: &str| rows.iter().find(|(_, row)| row == id).map(|(y, _)| *y);
            for id in &pinned {
                assert_eq!(y(&scrolled, id), y(&before, id), "{id}");
            }
            assert!(y(&scrolled, &moving) < y(&before, &moving), "the rest scrolls");
        },
    );
}

#[test]
fn ac_panel_60_golden_s_agents_pinned() {
    case(
        "ac_panel_60_golden_s_agents_pinned",
        Some("AC-PANEL-60"),
        "s-agents-pinned",
        "golden",
        || {
            Scenario::new("s-agents-pinned").render().golden();
        },
    );
}

/// AC-PANEL-26, AC-PANEL-27 (s-agents-overflow): the keyboard follows the rows the list draws. With the idle agents
/// folded, `Ctrl+Shift+A` puts the cursor on the first row shown and Enter shows that agent; Down walks the shown
/// rows to `+n idle`, where Enter opens the fold.
#[test]
fn ac_panel_26_27_keyboard_follows_the_drawn_rows() {
    case(
        "ac_panel_26_27_keyboard_follows_the_drawn_rows",
        Some("AC-PANEL-27"),
        "s-agents-overflow",
        "interact",
        || {
            const ROW: &str = "panel.agents.row:";
            let drawn = |driver: &mut Driver| -> Vec<String> {
                let shot = driver.capture();
                let mut rows = shot.ids_matching(ROW);
                rows.sort_by(|a, b| a.bounds.y.total_cmp(&b.bounds.y));
                rows.iter()
                    .filter(|b| b.visible)
                    .map(|b| b.id.trim_start_matches(ROW).to_owned())
                    .collect()
            };
            let (mut driver, key) = open("s-agents-overflow");
            assert!(
                driver.capture().has_id("panel.agents.more"),
                "the idle agents are folded"
            );
            let shown = drawn(&mut driver);
            assert!(!shown.is_empty());
            let hidden_first = real_id(&key, "t_a2");
            assert!(!shown.contains(&hidden_first), "an idle agent is folded away");

            driver.keys("ctrl-shift-a enter");
            assert_eq!(active(&mut driver), Some(shown[0].clone()), "the first drawn row opens");

            driver.keys("ctrl-shift-a");
            for _ in 0..shown.len() {
                driver.keys("down");
            }
            driver.keys("enter");
            let shot = driver.capture();
            shot.assert_absent("panel.agents.more");
            assert!(drawn(&mut driver).len() > shown.len(), "the fold opened");
        },
    );
}

/// AC-PANEL-28 (s-short-window): the filter, the Projects header and three rows stay; Attention ≤ 2 rows.
#[test]
fn ac_panel_28_short_window() {
    case(
        "ac_panel_28_short_window",
        Some("AC-PANEL-28"),
        "s-short-window",
        "layout",
        || {
            let (mut driver, _) = open("s-short-window");
            let shot = driver.capture();
            assert!(shot.has_id("panel.search") && shot.has_id("panel.tree.header"));
            assert!(shot.ids_matching("panel.attention.row:").len() <= 2);
            assert!(shot.ids_matching("panel.tree.row:").len() >= 3);
        },
    );
}

/// AC-PANEL-42, AC-PANEL-43 (s-panel-sections): the Agents splitter grows the list by the drag and stops at its
/// header plus one row; the Attention splitter shows every item once its cap is larger; caps are stored on release,
/// a double-click resets one, the palette action both.
#[test]
fn ac_panel_42_43_splitters() {
    case(
        "ac_panel_42_43_splitters",
        Some("AC-PANEL-42"),
        "s-panel-sections",
        "interact",
        || {
            let (mut driver, key) = open("s-panel-sections");
            let before = driver.bounds_now("panel.agents").h;
            drag(&mut driver, "panel.split:agents", -120.0);
            let up = driver.bounds_now("panel.agents").h;
            assert!((up - before - 120.0).abs() <= 1.0, "{before} → {up}");
            assert_eq!(caps(&mut driver).1, Some(up.round() as u32));
            // Down past its minimum (the release stays inside the window).
            drag(&mut driver, "panel.split:agents", 350.0);
            let min = driver.bounds_now("panel.agents").h;
            assert!(
                (min - 61.0).abs() <= 1.0,
                "agents at {min}, caps {:?}",
                caps(&mut driver)
            );
            drag(&mut driver, "panel.split:attention", 400.0);
            let shot = driver.capture();
            assert!(shot.has_id(&att(&key, "t_herdr_omp")));
            shot.assert_absent("panel.attention.more");
            assert!(caps(&mut driver).0.is_some());
            double_click(&mut driver, "panel.split:agents");
            assert_eq!(caps(&mut driver).1, None);
            run(&mut driver, "panel.reset_sections");
            assert_eq!(caps(&mut driver), (None, None));
        },
    );
}

/// AC-PANEL-42 as amended by the user 2026-12-17 (c3-main, a few agents): the Agents splitter grows the section past
/// its rows by the whole drag, the boundary stays with the pointer, and the height is kept after the release.
#[test]
fn ac_panel_42_agents_grow_past_their_rows() {
    case(
        "ac_panel_42_agents_grow_past_their_rows",
        Some("AC-PANEL-42"),
        "c3-main",
        "interact",
        || {
            let (mut driver, _) = open("c3-main");
            crate::harness::fake_core::settle(&mut driver);
            let before = driver.bounds_now("panel.agents");
            let rows = driver.capture().ids_matching("panel.agents.row:").len();
            drag(&mut driver, "panel.split:agents", -200.0);
            let after = driver.bounds_now("panel.agents");
            assert!((after.h - before.h - 200.0).abs() <= 1.0, "{} → {}", before.h, after.h);
            assert!(
                (after.bottom() - before.bottom()).abs() <= 0.5,
                "the section grows upward"
            );
            assert_eq!(caps(&mut driver).1, Some(after.h.round() as u32));
            assert_eq!(
                driver.capture().ids_matching("panel.agents.row:").len(),
                rows,
                "the same rows, with room below them"
            );
        },
    );
}

/// AC-TRAY-23 (c3-main, s-attention-empty): the window title is `(N) zookeepr` with N blocked agents (c3-main has
/// one, `t_update_ui_plan`), and `zookeepr` for none.
#[test]
fn ac_tray_23_window_title_counts_blocked_agents() {
    case(
        "ac_tray_23_window_title_counts_blocked_agents",
        Some("AC-TRAY-23"),
        "c3-main",
        "unit, text",
        || {
            let title = |id: &str| {
                let (mut driver, _) = open(id);
                crate::harness::fake_core::settle(&mut driver);
                let root = root_of(&mut driver);
                driver.cx.update(|cx| root.read(cx).title(cx))
            };
            assert_eq!(title("c3-main").as_deref(), Some("(1) zookeepr"));
            assert_eq!(title("s-attention-empty").as_deref(), Some("zookeepr"));
        },
    );
}

/// M3.U7 (c3-main): `agent.next_blocked` shows the oldest blocked agent, `t_update_ui_plan`, from another
/// worktree's tab, with its terminal focused; it is a palette action (no default chord) that sends nothing.
#[test]
fn next_blocked_shows_the_blocked_agent() {
    case(
        "next_blocked_shows_the_blocked_agent",
        Some("AC-PANEL-22"),
        "c3-main",
        "interact",
        || {
            let (mut driver, key) = open("c3-main");
            crate::harness::fake_core::settle(&mut driver);
            let root = root_of(&mut driver);
            let blocked = real_id(&key, "t_update_ui_plan");
            let active = |d: &mut Driver| d.cx.update(|cx| root.read(cx).active_tab().map(str::to_owned));
            let run = |d: &mut Driver, id: &str| {
                d.cx.update_window(d.window, |_, window, cx| {
                    root.update(cx, |r, cx| r.run_action(id, window, cx))
                })
                .expect("window open")
            };
            // c3-main opens on the blocked tab: move off it first.
            assert!(run(&mut driver, "tab.next"));
            assert_ne!(
                active(&mut driver).as_deref(),
                Some(blocked.as_str()),
                "it starts elsewhere"
            );
            assert!(run(&mut driver, "agent.next_blocked"), "the root owns the action");
            crate::harness::fake_core::settle(&mut driver);
            assert_eq!(active(&mut driver).as_deref(), Some(blocked.as_str()));
            assert!(
                zookeepr_app::vm::keymap::Keymap::defaults()
                    .chord_for("agent.next_blocked")
                    .is_none(),
                "unbound by default"
            );
        },
    );
}
