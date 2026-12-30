//! USAGE area and the rail's usage buttons on the app root (M4.U2, M4.U3, M4.U6; D49–D51): the fixture readings
//! reach the root as FakeCore's `usage.changed` (`harness::usage_fixture`), so the buttons, their tooltips and
//! the popover come through the app's real store, rail and popover. `real`: the reload and the environment switch
//! against REAL cores whose `usage.json` holds readings (AC-USAGE-07, AC-RAIL-09).

use std::time::Duration;

use zookeepr_app::vm::rail::Stop;
use zookeepr_app::vm::usage::{Body, popover};
use zookeepr_proto::usage::Provider;

use crate::harness::{
    Scenario, Spec, case,
    ids::Rect,
    render::{Driver, Shot, fixture_now},
    spec::Rgb,
    usage_fixture,
};
use crate::pal::{terminal_focused, walk_to};
use crate::stat::{assert_glyph, focus, peak, status, token};
use crate::tree::root_of;

mod real;

const PROVIDERS: [&str; 3] = ["claude", "codex", "copilot"];

fn popover_metric(key: &str) -> f32 {
    num(&Spec::get().raw["metrics"]["popover"][key])
}

fn rail_metric(key: &str) -> f32 {
    num(&Spec::get().raw["metrics"]["rail"][key])
}

fn num(value: &toml::Value) -> f32 {
    value
        .as_float()
        .map(|f| f as f32)
        .or_else(|| value.as_integer().map(|i| i as f32))
        .unwrap_or_else(|| panic!("not a number: {value}"))
}

fn copy(key: &str) -> String {
    Spec::get().raw["copy"][key]
        .as_str()
        .unwrap_or_else(|| panic!("ui-spec [copy] {key}"))
        .to_owned()
}

fn near(shot: &Shot, what: &str, got: f32, want: f32) {
    let tol = shot.layout_tolerance();
    assert!(
        (got - want).abs() <= tol,
        "{}: {what}: {got} != {want} ±{tol}",
        shot.scenario
    );
}

fn assert_ink(shot: &Shot, id: &str, bg: Rgb, ink: Rgb) {
    let got = peak(shot, shot.bounds_of(id), bg);
    let tol = Spec::get().limits.text_fit_residual;
    assert!(
        got.max_channel_delta(ink) <= tol,
        "{id}: peak ink {got} != {ink} ±{tol} on {bg}"
    );
}

fn shot_of(scenario: &str) -> std::sync::Arc<Shot> {
    Scenario::new(scenario).render()
}

fn popover_open(d: &mut Driver) -> bool {
    let root = root_of(d);
    d.cx.update(|cx| root.read(cx).usage_popover().is_some())
}

fn refresh_focused(d: &mut Driver) -> bool {
    let root = root_of(d);
    d.cx.update_window(d.window, |_, window, cx| {
        root.read(cx)
            .usage_popover()
            .is_some_and(|p| p.read(cx).refresh_focused(window))
    })
    .expect("window open")
}

fn rail_focus(d: &mut Driver) -> Option<Stop> {
    let root = root_of(d);
    d.cx.update_window(d.window, |_, window, cx| root.read(cx).rail_focus(window, cx))
        .expect("window open")
}

fn ago(d: &mut Driver) -> Option<String> {
    let root = root_of(d);
    d.cx.update(|cx| root.read(cx).usage_popover().map(|p| p.read(cx).model().ago.clone()))
}

/// Hovers `id` until its tooltip shows and asserts it paints the line `text` exactly.
fn assert_tooltip(d: &mut Driver, id: &str, text: &str) {
    d.hover(id);
    d.advance(Duration::from_millis(600));
    let shot = d.capture();
    assert!(shot.has_id("tooltip"), "no tooltip after hovering {id}");
    let dump = d.text_dump();
    assert!(
        dump.has(text),
        "{id}: tooltip line {text:?} not painted: {:?}",
        dump.strings()
    );
}

/// The colour at logical point `p`, edges included (the probes keep off edges).
fn px_at(shot: &Shot, p: (f32, f32)) -> Rgb {
    let (x, y) = shot.device_point(p);
    shot.pixel(x, y)
}

#[test]
fn ac_usage_01_popover_box_and_anchor() {
    case(
        "ac_usage_01_popover_box_and_anchor",
        Some("AC-USAGE-01"),
        "c3-usage",
        "layout, probe",
        || {
            let shot = shot_of("c3-usage");
            let pop = shot.bounds_of("usage.popover");
            let trigger = shot.bounds_of("rail.usage:claude");
            near(&shot, "width", pop.w, popover_metric("usage_width"));
            near(
                &shot,
                "left",
                pop.x,
                rail_metric("width") + 1.0 + rail_metric("popover_gap"),
            );
            near(&shot, "bottom", pop.bottom(), trigger.bottom());
            // Padding inside the 1 px edge: the title and the provider blocks start there.
            let pad = popover_metric("padding");
            near(
                &shot,
                "icon left",
                shot.bounds_of("usage.popover.icon:claude").x,
                pop.x + 1.0 + pad,
            );
            let claude = shot.bounds_of("usage.popover.provider:claude");
            near(&shot, "content left", claude.x, pop.x + 1.0 + pad);
            near(&shot, "content right", claude.right(), pop.right() - 1.0 - pad);
            near(&shot, "bottom padding", pop.bottom() - 1.0 - claude.bottom(), pad);
            // A line_strong edge, a bg interior, corners no rounder than radius_max (2 px).
            let mid = pop.center().1;
            let edge = token("line_strong");
            for (what, p) in [
                ("left edge", (pop.x + 0.5, mid)),
                ("right edge", (pop.right() - 0.5, mid)),
                ("bottom edge", (pop.center().0, pop.bottom() - 0.5)),
                ("top edge 2 px from the corner", (pop.x + 2.5, pop.y + 0.5)),
                ("left edge 2 px from the corner", (pop.x + 0.5, pop.bottom() - 2.5)),
            ] {
                assert_eq!(px_at(&shot, p), edge, "{what} at {p:?}");
            }
            assert_eq!(px_at(&shot, (pop.x + 4.0, mid)), token("bg"), "interior");
            // The trigger is the open one (AC-RAIL-12).
            shot.probe_px((trigger.x + 5.0, trigger.y + 5.0), token("fill_selected"));
        },
    );
}

#[test]
fn ac_usage_02_head_reads_icon_name_age_and_refresh() {
    case(
        "ac_usage_02_head_reads_icon_name_age_and_refresh",
        Some("AC-USAGE-02"),
        "c3-usage",
        "probe, unit",
        || {
            let mut d = Scenario::new("c3-usage").open();
            let shot = d.capture();
            let text = d.text_dump();
            assert!(text.has("Claude"), "name");
            assert!(text.has(&copy("usage_ago_fixture")), "age");
            let bg = token("bg");
            assert_ink(&shot, "usage.popover.name:claude", bg, token("fg_strong"));
            assert_ink(&shot, "usage.popover.ago", bg, token("muted"));
            assert_ink(&shot, "usage.popover.refresh", bg, token("muted"));
            near(
                &shot,
                "header height",
                shot.bounds_of("usage.popover.refresh").h,
                popover_metric("header_height"),
            );
            let (icon, name, ago, refresh) = (
                shot.bounds_of("usage.popover.icon:claude"),
                shot.bounds_of("usage.popover.name:claude"),
                shot.bounds_of("usage.popover.ago"),
                shot.bounds_of("usage.popover.refresh"),
            );
            assert!(
                icon.right() < name.x && name.right() < ago.x && ago.right() < refresh.x,
                "icon · name · age · reload"
            );
            near(
                &shot,
                "head → content",
                shot.bounds_of("usage.popover.provider:claude").y - refresh.bottom(),
                popover_metric("section_gap"),
            );
            assert_tooltip(&mut d, "usage.popover.refresh", &copy("tooltip_refresh"));
        },
    );
}

#[test]
fn ac_usage_03_a_popover_holds_its_own_provider_only() {
    case(
        "ac_usage_03_a_popover_holds_its_own_provider_only",
        Some("AC-USAGE-03"),
        "c3-usage",
        "interact",
        || {
            let mut d = Scenario::new("c3-main").open();
            for p in PROVIDERS {
                // One click switches an open popover to the clicked provider.
                d.click(&format!("rail.usage:{p}"));
                let shot = d.capture();
                let blocks: Vec<String> = shot
                    .ids_matching("usage.popover.provider:")
                    .iter()
                    .map(|b| b.id.to_string())
                    .collect();
                assert_eq!(blocks, [format!("usage.popover.provider:{p}")]);
                assert!(popover_open(&mut d) && refresh_focused(&mut d), "{p}: ↻ focused");
                let trigger = shot.bounds_of(&format!("rail.usage:{p}"));
                near(&shot, p, shot.bounds_of("usage.popover").bottom(), trigger.bottom());
                shot.probe_px((trigger.x + 5.0, trigger.y + 5.0), token("fill_selected"));
            }
        },
    );
}

#[test]
fn ac_usage_04_account_and_window_columns() {
    case(
        "ac_usage_04_account_and_window_columns",
        Some("AC-USAGE-04"),
        "c3-usage",
        "layout",
        || {
            let shot = shot_of("c3-usage");
            let row = popover_metric("line_height");
            let indent = popover_metric("line_indent");
            let reset_col = popover_metric("reset_column");
            let bg = token("bg");
            let block = shot.bounds_of("usage.popover.provider:claude");
            let name = shot.bounds_of("usage.popover.name:claude");
            let account = shot.bounds_of("usage.popover.account:claude");
            near(&shot, "account under the name", account.x + indent, name.x);
            near(&shot, "account at the top", account.y, block.y);
            assert_ink(&shot, "usage.popover.account:claude", bg, token("muted"));
            let lines: Vec<Rect> = shot
                .ids_matching("usage.popover.line:claude:")
                .iter()
                .map(|b| b.bounds)
                .collect();
            assert_eq!(lines.len(), 3);
            for (i, line) in lines.into_iter().enumerate() {
                near(&shot, "line height", line.h, row);
                let label = shot.bounds_of(&format!("usage.popover.label:claude:{i}"));
                let value = shot.bounds_of(&format!("usage.popover.value:claude:{i}"));
                let reset = shot.bounds_of(&format!("usage.popover.reset:claude:{i}"));
                near(&shot, "label indent", label.x, block.x + indent);
                near(
                    &shot,
                    "value column right edge",
                    value.right(),
                    line.right() - reset_col,
                );
                near(&shot, "reset column right edge", reset.right(), line.right());
                assert_ink(&shot, &format!("usage.popover.label:claude:{i}"), bg, token("muted"));
                assert_ink(&shot, &format!("usage.popover.reset:claude:{i}"), bg, token("muted"));
            }
        },
    );
}

#[test]
fn ac_usage_05_values_take_the_threshold_colours() {
    case(
        "ac_usage_05_values_take_the_threshold_colours",
        Some("AC-USAGE-05"),
        "c3-usage",
        "probe",
        || {
            let mut d = Scenario::new("c3-main").open();
            let bg = token("bg");
            for (p, inks) in [
                ("claude", &["fg", "fg", "fg"][..]),
                ("codex", &["blocked", "fg"]),
                ("copilot", &["error"]),
            ] {
                d.click(&format!("rail.usage:{p}"));
                let shot = d.capture();
                for (i, ink) in inks.iter().enumerate() {
                    let ink = match *ink {
                        "fg" => token("fg"),
                        other => status(other),
                    };
                    assert_ink(&shot, &format!("usage.popover.value:{p}:{i}"), bg, ink);
                }
            }
        },
    );
}

#[test]
fn ac_usage_14_each_window_has_a_bar_of_its_share_in_its_tone() {
    case(
        "ac_usage_14_each_window_has_a_bar_of_its_share_in_its_tone",
        Some("AC-USAGE-14"),
        "c3-usage",
        "layout, probe",
        || {
            let mut d = Scenario::new("c3-main").open();
            for (p, windows) in [
                ("claude", &[(42.0, "muted"), (18.0, "muted"), (31.0, "muted")][..]),
                ("codex", &[(82.0, "blocked"), (47.0, "muted")]),
                ("copilot", &[(93.0, "error")]),
            ] {
                d.click(&format!("rail.usage:{p}"));
                let shot = d.capture();
                for (i, (pct, tone)) in windows.iter().enumerate() {
                    let line = shot.bounds_of(&format!("usage.popover.line:{p}:{i}"));
                    let bar = shot.bounds_of(&format!("usage.popover.bar:{p}:{i}"));
                    let fill = shot.bounds_of(&format!("usage.popover.fill:{p}:{i}"));
                    near(&shot, "bar height", bar.h, popover_metric("bar_height"));
                    near(&shot, "bar under its line", bar.y, line.bottom());
                    near(&shot, "bar left", bar.x, line.x);
                    near(&shot, "bar right", bar.right(), line.right());
                    near(&shot, "fill width", fill.w, bar.w * pct / 100.0);
                    let ink = match *tone {
                        "muted" => token("muted"),
                        other => status(other),
                    };
                    assert_eq!(px_at(&shot, fill.center()), ink, "{p}:{i} fill");
                    assert_eq!(
                        px_at(&shot, (bar.right() - 4.0, bar.center().1)),
                        token("line"),
                        "track"
                    );
                }
            }
        },
    );
}

#[test]
fn ac_usage_06_content_matches_the_fixture() {
    case(
        "ac_usage_06_content_matches_the_fixture",
        Some("AC-USAGE-06"),
        "c3-usage",
        "unit",
        || {
            let readings = usage_fixture::selected("c3-usage");
            let now = fixture_now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as i64)
                .expect("clock");
            let model = |p| popover(&readings, p, now, &|_| 0, false).expect("the fixture's readings show");
            let models = [Provider::Claude, Provider::Codex, Provider::Copilot].map(model);
            let accounts: Vec<Option<&str>> = models.iter().map(|m| m.account.as_deref()).collect();
            assert_eq!(
                accounts,
                [Some("you@example.com"), Some("you@example.com"), Some("mojangplsfix")]
            );
            let rows: Vec<String> = Spec::get().raw["copy"]["usage_rows"]
                .as_array()
                .expect("copy.usage_rows")
                .iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect();
            let mut resets = Vec::new();
            for model in &models {
                let Body::Lines(lines) = &model.body else {
                    panic!("{:?} shows no values", model.provider)
                };
                for line in lines {
                    assert!(
                        rows.contains(&line.label),
                        "{} is not a copy.usage_rows label",
                        line.label
                    );
                    resets.extend(line.reset.clone());
                }
            }
            assert_eq!(
                resets,
                [
                    "resets in 2h 13m",
                    "resets Thu 09:00",
                    "resets Thu 09:00",
                    "resets in 38m",
                    "resets Mon 14:20",
                    "resets Jan 1"
                ]
            );
            // And the root paints exactly these, each provider in its own popover.
            let mut d = Scenario::new("c3-main").open();
            let mut painted = Vec::new();
            for p in PROVIDERS {
                d.click(&format!("rail.usage:{p}"));
                d.capture();
                painted.extend(d.text_dump().strings().iter().map(|s| s.to_string()));
            }
            for text in resets
                .iter()
                .chain(rows.iter())
                .chain(["mojangplsfix".to_owned()].iter())
            {
                assert!(painted.iter().any(|s| s == text), "{text:?} is not painted");
            }
        },
    );
}

#[test]
fn ac_usage_08_clock_texts_tick_only_while_focused() {
    case(
        "ac_usage_08_clock_texts_tick_only_while_focused",
        Some("AC-USAGE-08"),
        "s-unfocused",
        "perf",
        || {
            let mut d = Scenario::new("s-unfocused").open();
            d.click("rail.usage:claude");
            // The pointer rests on the trigger: its tooltip's hover delay passes first.
            d.advance(Duration::from_millis(600));
            assert!(popover_open(&mut d), "the popover opens");
            assert!(!d.window_active(), "s-unfocused needs an unfocused window");
            // Unfocused: no countdown timer is armed, and a minute later the age has not moved.
            d.assert_idle_quiescent(60);
            assert_eq!(ago(&mut d).as_deref(), Some("3m ago"));
            // c3-main's working glyph holds still from here (reduced motion): focused, its steps (8 a second,
            // AC-STAT-05) would redraw the window 480 times over the minute below, none of them for the clock texts.
            d.cx.update(|cx| cx.set_reduce_motion(true));
            // Focused: the texts catch up at once, and the next change arrives on its minute.
            focus(&mut d);
            assert_eq!(ago(&mut d).as_deref(), Some("4m ago"));
            d.advance(Duration::from_secs(60));
            assert_eq!(ago(&mut d).as_deref(), Some("5m ago"));
        },
    );
}

/// AC-TRAY-01: the popover goes with its window, and does not stand there when that comes back from the tray.
#[test]
fn ac_tray_01_a_window_close_drops_the_popover() {
    case(
        "ac_tray_01_a_window_close_drops_the_popover",
        Some("AC-TRAY-01"),
        "c3-usage",
        "interact",
        || {
            let mut d = Scenario::new("c3-main").backend(crate::harness::Backend::NoGpu).open();
            d.click("rail.usage:claude");
            assert!(popover_open(&mut d));
            let root = root_of(&mut d);
            d.cx.update(|cx| root.update(cx, |r, cx| r.detach_window(cx)));
            d.cx.update_window(d.window, |_, window, cx| {
                root.update(cx, |r, cx| r.attach_window(window, cx))
            })
            .expect("window open");
            assert!(!popover_open(&mut d) && !d.layout().has_id("usage.popover"));
        },
    );
}

#[test]
fn ac_usage_09_open_dismiss_and_focus_return() {
    case(
        "ac_usage_09_open_dismiss_and_focus_return",
        Some("AC-USAGE-09"),
        "c3-usage",
        "interact",
        || {
            let mut d = Scenario::new("c3-main").open();
            d.click("rail.usage:claude");
            assert!(
                popover_open(&mut d) && refresh_focused(&mut d),
                "click opens it, ↻ focused"
            );
            d.keys("escape");
            assert!(!popover_open(&mut d), "Escape dismisses it");
            assert!(
                terminal_focused(&mut d),
                "opened with the pointer: the keys are the terminal's"
            );
            walk_to(&mut d, "rail.usage:claude");
            d.keys("enter");
            assert!(
                popover_open(&mut d) && refresh_focused(&mut d),
                "Enter on the trigger opens it"
            );
            d.keys("escape");
            assert_eq!(
                rail_focus(&mut d),
                Some(Stop::Usage(Provider::Claude)),
                "opened with the keyboard: focus back on the trigger"
            );
            // The same icon again closes it.
            d.keys("ctrl-shift-e escape");
            assert!(terminal_focused(&mut d));
            d.click("rail.usage:claude");
            d.click("rail.usage:claude");
            assert!(!popover_open(&mut d), "a second click closes it");
            assert!(terminal_focused(&mut d));
            // Switched to another provider, Escape still returns to the terminal.
            d.click("rail.usage:claude");
            d.click("rail.usage:codex");
            assert!(popover_open(&mut d) && refresh_focused(&mut d), "switched in one click");
            d.keys("escape");
            assert!(terminal_focused(&mut d));
            d.click("rail.usage:claude");
            // An outside click on the rail's empty middle.
            d.click_at((22.0, 300.0));
            assert!(!popover_open(&mut d), "an outside click dismisses it");
            assert!(terminal_focused(&mut d));
        },
    );
}

#[test]
fn ac_usage_10_an_error_shows_its_reason_instead_of_values() {
    case(
        "ac_usage_10_an_error_shows_its_reason_instead_of_values",
        Some("AC-USAGE-10"),
        "s-usage-error",
        "probe, unit",
        || {
            let mut d = Scenario::new("s-usage-error").open();
            d.click("rail.usage:codex");
            let shot = d.capture();
            assert!(shot.has_id("usage.popover.reason:codex"));
            for part in ["value", "bar"] {
                assert!(
                    shot.ids_matching(&format!("usage.popover.{part}:codex:")).is_empty(),
                    "no Codex {part}"
                );
            }
            assert!(d.text_dump().has("updates the next time Codex runs"));
            assert_ink(&shot, "usage.popover.reason:codex", token("bg"), token("muted"));
        },
    );
}

#[test]
fn ac_usage_16_copilot_says_what_is_missing() {
    case(
        "ac_usage_16_copilot_says_what_is_missing",
        Some("AC-USAGE-16"),
        "s-usage-accounts",
        "probe, unit",
        || {
            let mut d = Scenario::new("s-usage-accounts").open();
            let signed_out = usage_fixture::of("s-usage-accounts", "wsl:Ubuntu", "usage_b");
            d.deliver(usage_fixture::changed(&signed_out));
            d.cx.run_until_parked();
            d.capture().assert_absent("rail.usage.value:copilot");
            d.click("rail.usage:copilot");
            assert!(d.capture().has_id("usage.popover.reason:copilot"));
            assert!(d.text_dump().has("not signed in here; run copilot login"));
        },
    );
}

#[test]
fn ac_usage_17_the_other_accounts_stand_below_the_one_in_use() {
    case(
        "ac_usage_17_the_other_accounts_stand_below_the_one_in_use",
        Some("AC-USAGE-17"),
        "s-usage-accounts",
        "layout, probe, unit",
        || {
            let mut d = Scenario::new("s-usage-accounts").open();
            let bg = token("bg");
            // The rail is the account in use: 36 %, and in its colour although the other has used 91 %.
            assert_glyph(&d.capture(), "rail.usage.value:copilot", bg, token("muted"));
            d.click("rail.usage:copilot");
            let shot = d.capture();
            let dump = d.text_dump();
            for text in ["octo-made-up", "36%", "mona-made-up", "2h ago", "0%", "91%"] {
                assert!(dump.has(text), "{text}");
            }
            let at = |part: &str| shot.bounds_of(&format!("usage.popover.{part}"));
            let (used, other) = (at("account:copilot"), at("account:copilot.0"));
            assert_eq!((used.x, used.h), (other.x, other.h));
            let (value, other_value) = (at("value:copilot:0"), at("value:copilot.0:0"));
            assert_eq!(value.right(), other_value.right());
            assert!(at("bar:copilot:0").bottom() < other.y, "one block below the other");
            assert_glyph(&shot, "usage.popover.value:copilot.0:1", bg, status("error"));
        },
    );
}

#[test]
fn ac_usage_18_accounts_that_do_not_fit_scroll() {
    case(
        "ac_usage_18_accounts_that_do_not_fit_scroll",
        Some("AC-USAGE-18"),
        "s-usage-accounts",
        "layout, probe",
        || {
            let mut d = Scenario::new("s-usage-accounts").size(800.0, 500.0).open();
            let mut many = usage_fixture::of("s-usage-accounts", "wsl:Ubuntu", "usage");
            let copilot = many.iter_mut().find(|reading| !reading.others.is_empty()).unwrap();
            copilot.others = vec![copilot.others[0].clone(); 12];
            d.deliver(usage_fixture::changed(&many));
            d.cx.run_until_parked();
            d.click("rail.usage:copilot");
            let shot = d.capture();
            shot.assert_inside("usage.popover", "window.root");
            shot.assert_inside("usage.popover.refresh", "usage.popover");
            let before = shot.bounds_of("usage.popover.account:copilot").y;
            d.wheel("usage.popover.account:copilot", -5000.0);
            let shot = d.capture();
            shot.assert_inside("usage.popover.bar:copilot.11:1", "usage.popover");
            shot.assert_inside("usage.popover.refresh", "usage.popover");
            assert!(
                !shot.has_id("usage.popover.account:copilot")
                    || shot.bounds_of("usage.popover.account:copilot").y < before
            );
        },
    );
}

#[test]
fn ac_usage_13_c3_usage_golden() {
    case(
        "ac_usage_13_c3_usage_golden",
        Some("AC-USAGE-13"),
        "c3-usage",
        "golden",
        || {
            let shot = shot_of("c3-usage");
            assert!(shot.has_id("usage.popover"), "the popover is what the golden shows");
            shot.golden();
        },
    );
}

#[test]
fn ac_copy_13_last_update_reads_3m_ago() {
    case(
        "ac_copy_13_last_update_reads_3m_ago",
        Some("AC-COPY-13"),
        "c3-usage",
        "text",
        || {
            let shot = shot_of("c3-usage");
            assert!(shot.has_id("usage.popover.ago"));
            assert!(
                shot.text().has(&copy("usage_ago_fixture")),
                "{:?}",
                shot.text().strings()
            );
        },
    );
}

#[test]
fn ac_type_15_values_share_one_right_edge() {
    case(
        "ac_type_15_values_share_one_right_edge",
        Some("AC-TYPE-15"),
        "c3-usage",
        "layout",
        || {
            let shot = shot_of("c3-usage");
            let values = shot.ids_matching("usage.popover.value:");
            assert_eq!(values.len(), 3, "every window's value");
            let right = values[0].bounds.right();
            for value in &values {
                near(&shot, &value.id, value.bounds.right(), right);
            }
        },
    );
}

#[test]
fn ac_rail_18_claude_tooltip_reads_its_windows() {
    case(
        "ac_rail_18_claude_tooltip_reads_its_windows",
        Some("AC-RAIL-18"),
        "c3-main",
        "interact",
        || {
            let mut d = Scenario::new("c3-main").open();
            assert_tooltip(&mut d, "rail.usage:claude", "Claude: 5-hour 42% · weekly 18%");
            assert_tooltip(&mut d, "rail.usage:copilot", "Copilot: premium requests 93%");
        },
    );
}

#[test]
fn ac_rail_11_error_on_the_root_hides_the_value_and_explains() {
    case(
        "ac_rail_11_error_on_the_root_hides_the_value_and_explains",
        Some("AC-RAIL-11"),
        "s-usage-error",
        "probe",
        || {
            let mut d = Scenario::new("s-usage-error").open();
            let shot = d.capture();
            assert!(shot.has_id("rail.usage.icon:codex"));
            shot.assert_absent("rail.usage.value:codex");
            assert_tooltip(&mut d, "rail.usage:codex", "Codex: updates the next time Codex runs");
        },
    );
}

#[test]
fn ac_rail_10_no_reading_no_button() {
    case(
        "ac_rail_10_no_reading_no_button",
        Some("AC-RAIL-10"),
        "f3-empty",
        "unit",
        || {
            for scenario in ["f3-empty", "s-usage-none"] {
                let shot = shot_of(scenario);
                assert!(
                    shot.ids_matching("rail.usage:").is_empty(),
                    "{scenario}: no usage button"
                );
                assert!(shot.has_id("rail"), "{scenario}: the rail is drawn");
            }
        },
    );
}

#[test]
fn ac_stat_12_values_change_colour_at_80_and_90() {
    case(
        "ac_stat_12_values_change_colour_at_80_and_90",
        Some("AC-STAT-12"),
        "s-usage-thresholds",
        "probe",
        || {
            let mut d = Scenario::new("s-usage-thresholds").open();
            let bg = token("bg");
            // Hue and near-full coverage: a thin `0%` never reaches the full colour.
            let inks = |shot: &Shot, want: [Rgb; 3]| {
                for (p, ink) in PROVIDERS.iter().zip(want) {
                    assert_glyph(shot, &format!("rail.usage.value:{p}"), bg, ink);
                }
            };
            // A: 79 % muted, 80 % blocked, 89 % blocked.
            let a = d.capture();
            inks(&a, [token("muted"), status("blocked"), status("blocked")]);
            // B: 90 % error, 100 % error, 0 % muted.
            let b = usage_fixture::of("s-usage-thresholds", "wsl:Ubuntu", "usage_b");
            d.deliver(usage_fixture::changed(&b));
            d.cx.run_until_parked();
            let shot = d.capture();
            let dump = d.text_dump();
            assert!(dump.has("100%") && dump.has("0%"), "state B is shown");
            inks(&shot, [status("error"), status("error"), token("muted")]);
        },
    );
}
