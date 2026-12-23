//! The search through the root (D26, D30b as amended 2026-12-22): the panel's search row, the rail's button while the
//! panel is hidden, what a query finds over all environments, and going to a tab, project or worktree of the shown, of
//! another and of a stopped environment. AC-PANEL-45, AC-RAIL-20, AC-RAIL-22, AC-PAL-18, AC-PAL-19, AC-PAL-24.

use std::time::{Duration, Instant};

use gpui::{px, size};
use zookeepr_app::vm::palette::{Mode, SEARCH_PLACEHOLDER};
use zookeepr_app::vm::rail::{Distro, EnvState};
use zookeepr_proto::model::{ProjectView, Worktree};

use crate::conn::Home;
use crate::env_snapshot;
use crate::harness::{
    Backend, Scenario, Spec, case,
    fake_core::{config, config_with, real_id, settle},
    ids::Rect,
    render::Driver,
};
use crate::layout::metric;
use crate::pal::{current, overlays, palette, terminal_focused};
use crate::panel::state_dir;
use crate::tree::{has_ink, root_of};

const ROW: &str = "panel.search";
const RAIL: &str = "rail.search";

fn copy(key: &str) -> &'static str {
    Spec::get().raw["copy"][key].as_str().expect("a copy string")
}

fn open(scenario: &str) -> Driver {
    Scenario::new(scenario).backend(Backend::NoGpu).open()
}

/// Whether the open palette is the search and the only overlay.
fn searching(d: &mut Driver) -> bool {
    palette(d).is_some_and(|p| *p.mode() == Mode::Search) && overlays(d) == (true, false, false)
}

/// The listed rows' keys.
fn found(d: &mut Driver) -> Vec<String> {
    let p = palette(d).expect("the search is open");
    p.results().iter().map(|r| p.items()[r.index].id.to_string()).collect()
}

fn env(d: &mut Driver) -> Option<String> {
    let root = root_of(d);
    d.cx.update(|cx| root.read(cx).selected_env().map(str::to_owned))
}

/// The id base-c3's cores gave fixture row `id`.
fn id(id: &str) -> String {
    real_id("base-c3", id)
}

/// AC-PANEL-45, AC-PANEL-03: the row stands on top of the panel above every section, a `muted` magnifier and
/// `copy.search_placeholder` over one `line` hairline, no box; the rail has no magnifier.
#[test]
fn ac_panel_03_45_a_the_search_row_on_top_of_the_panel() {
    case(
        "ac_panel_03_45_a_the_search_row_on_top_of_the_panel",
        Some("AC-PANEL-45"),
        "c3-main",
        "layout, probe",
        || {
            let shot = Scenario::new("c3-main").render();
            let row = shot.bounds_of(ROW);
            let margin = metric("panel", "search_margin_x");
            assert_eq!(
                row,
                Rect {
                    x: metric("rail", "width") + 1.0 + margin,
                    y: metric("panel", "head_height") + metric("panel", "search_margin_top"),
                    w: metric("panel", "width") - 1.0 - 2.0 * margin,
                    h: metric("panel", "search_height"),
                }
            );
            let attention = shot.bounds_of("panel.attention");
            assert_eq!(attention.y, row.bottom() + metric("panel", "search_margin_bottom"));
            shot.assert_absent(RAIL);
            assert_eq!(copy("search_placeholder"), SEARCH_PLACEHOLDER);
            assert!(shot.text().has(SEARCH_PLACEHOLDER));
            if !shot.backend.has_pixels() {
                return zookeepr_testkit::skip_without("pixels", "the backend draws no pixels");
            }
            let spec = Spec::get();
            let cx = row.center().0 as u32;
            assert_eq!(shot.pixel(cx, (row.bottom() - 0.5) as u32), spec.color("line"));
            assert_eq!(shot.pixel(cx, (row.y + 2.0) as u32), spec.color("bg"), "no box or fill");
            assert!(has_ink(&shot, shot.bounds_of("panel.search.icon"), spec.color("muted")));
            assert!(!has_ink(&shot, row, spec.color("fg")), "placeholder in muted");
        },
    );
}

/// AC-PANEL-45: a click, Enter and Space on the row open the search. Escape returns focus to where it was: the terminal
/// after a click, the row after a key.
#[test]
fn ac_panel_45_b_the_row_opens_the_search_and_takes_focus_back() {
    case(
        "ac_panel_45_b_the_row_opens_the_search_and_takes_focus_back",
        Some("AC-PANEL-45"),
        "c3-main",
        "interact",
        || {
            let mut d = open("c3-main");
            d.hover(ROW).advance(Duration::from_millis(600));
            let text = d.text_dump();
            assert!(text.has(copy("tooltip_search")), "{:?}", text.strings());
            d.click(ROW);
            assert!(searching(&mut d));
            d.keys("escape");
            assert!(terminal_focused(&mut d), "a click never took the terminal's focus");
            // The stop before Attention, itself before the tree.
            d.keys("ctrl-shift-e shift-tab shift-tab");
            for key in ["enter", "space"] {
                assert_eq!(d.capture().focus(), Some(ROW));
                d.keys(key);
                assert!(searching(&mut d), "{key}");
                d.keys("escape");
            }
            assert_eq!(d.capture().focus(), Some(ROW));
        },
    );
}

/// AC-RAIL-20: with the panel hidden, by the user or by a narrow window, the search stands on top of the rail; with the
/// panel back it goes. It opens the same search, and Escape returns focus to it.
#[test]
fn ac_rail_20_the_rail_has_the_search_while_the_panel_is_hidden() {
    case(
        "ac_rail_20_the_rail_has_the_search_while_the_panel_is_hidden",
        Some("AC-RAIL-20"),
        "c3-collapsed",
        "interact, layout",
        || {
            let mut d = open("c3-main");
            let shown = d.capture();
            shown.assert_absent(RAIL);
            d.keys("ctrl-shift-b");
            let hidden = d.capture();
            hidden.assert_absent(ROW);
            assert_eq!(hidden.bounds_of(RAIL), shown.bounds_of("rail.env:native"));
            hidden.assert_vertical_order(&[RAIL, "rail.env:native"]);
            for same in ["rail.usage:claude", "rail.config"] {
                assert_eq!(hidden.bounds_of(same), shown.bounds_of(same), "{same} stays");
            }
            d.hover(RAIL).advance(Duration::from_millis(600));
            let text = d.text_dump();
            assert!(text.has(copy("tooltip_search")), "{:?}", text.strings());
            d.click(RAIL);
            assert!(searching(&mut d));
            d.keys("escape");
            assert_eq!(d.capture().focus(), Some(RAIL));
            d.keys("enter");
            assert!(searching(&mut d));
            d.keys("escape ctrl-shift-b");
            d.capture().assert_absent(RAIL);

            // A window too narrow for the panel hides it too.
            for (width, rail) in [(300.0, true), (1280.0, false)] {
                d.cx.update_window(d.window, |_, window, _| window.resize(size(px(width), px(800.0))))
                    .expect("window open");
                let scale = d.scale;
                d.cx.simulate_window_scale_factor_change(d.window, scale);
                settle(&mut d);
                let shot = d.capture();
                assert_eq!((shot.has_id(RAIL), shot.has_id(ROW)), (rail, !rail), "{width}");
            }
        },
    );
}

/// AC-PAL-19 (s-search-places): `log` finds the worktrees it names, by name and by branch, in the tree's order, then the
/// tabs in one of them; Enter makes the chosen worktree current, with the terminal focused.
#[test]
fn ac_pal_19_a_worktrees_by_name_and_branch() {
    case(
        "ac_pal_19_a_worktrees_by_name_and_branch",
        Some("AC-PAL-19"),
        "s-search-places",
        "interact",
        || {
            let mut d = open("s-search-places");
            let wt = |w: &str| format!("wt:wsl:Ubuntu/{}", id(w));
            assert_eq!(
                found(&mut d),
                [
                    wt("w_login"),
                    wt("w_log_replay"),
                    wt("w_scrollback_log"),
                    format!("session:wsl:Ubuntu/{}", id("t_login_codex")),
                ]
            );
            d.keys("down down enter");
            assert!(palette(&mut d).is_none());
            assert_eq!(current(&mut d), Some(id("w_scrollback_log")));
            assert_eq!(env(&mut d).as_deref(), Some("wsl:Ubuntu"));
        },
    );
}

/// AC-PAL-18, AC-PAL-19 (c3-main): from Ubuntu, a project, a worktree and a tab of Windows each show Windows with that
/// place current.
#[test]
fn ac_pal_18_19_b_every_kind_goes_to_another_environment() {
    case(
        "ac_pal_18_19_b_every_kind_goes_to_another_environment",
        Some("AC-PAL-18"),
        "c3-main",
        "interact",
        || {
            let mut d = open("c3-main");
            let project = format!("project:native/{}", id("p_mc_modpack"));
            let worktree = format!("wt:native/{}", id("w_mc_main"));
            let tab = format!("session:native/{}", id("t_mc_pwsh"));
            for (query, key) in [("modpack", project), ("main", worktree), ("pwsh", tab)] {
                d.keys("ctrl-shift-o").type_text(query);
                let at = found(&mut d).iter().position(|row| *row == key);
                for _ in 0..at.unwrap_or_else(|| panic!("{key} for {query}")) {
                    d.keys("down");
                }
                d.keys("enter");
                settle(&mut d);
                assert_eq!(env(&mut d).as_deref(), Some("native"), "{key}");
                assert_eq!(current(&mut d), Some(id("w_mc_main")), "{key}");
                assert!(terminal_focused(&mut d), "{key}");
                d.click("rail.env:wsl:Ubuntu");
                settle(&mut d);
            }
        },
    );
}

/// The open app over `home`'s core as `wsl:Arch`, which is stopped and listed from its snapshot, and `home`'s two
/// projects in it.
fn stopped_arch(home: &Home, name: &str, hidden: bool) -> Driver {
    let list = |what: &str| home.cli(&[what, "list"], &[]);
    let projects: Vec<ProjectView> = serde_json::from_value(list("project")).expect("projects");
    let worktrees: Vec<Worktree> = serde_json::from_value(list("worktree")).expect("worktrees");
    let dir = state_dir(name);
    env_snapshot::seed_arch(&dir, (projects, worktrees, Vec::new()));
    let distros = vec![Distro {
        name: "Arch".into(),
        state: EnvState::Stopped,
        guid: None,
    }];
    let config = if hidden {
        config_with("[environments]\nhidden = [\"wsl:Arch\"]\n", distros)
    } else {
        config(distros)
    };
    let (mut d, root) = env_snapshot::open(Backend::NoGpu, &dir, Some(config));
    let mut arch = home.spec_as("wsl:Arch", "Arch");
    arch.launch.as_mut().expect("launch").label = "Arch".into();
    env_snapshot::connect(&mut d, &root, vec![env_snapshot::spec("native", "native", None), arch]);
    d
}

/// `alpha`, a folder, and `beta`, a repository on branch `trunk`, in `home`'s core.
fn two_projects(home: &mut Home) {
    let git = |dir: &std::path::Path, args: &[&str]| {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "user.name=zk",
                "-c",
                "user.email=zk@localhost",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .expect("git");
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    let core =
        crate::harness::fake_core::Client::open(&home.spec().launch.expect("launch"), home.state().join("core.log"));
    home.pids.push(core.pid);
    for name in ["alpha", "beta"] {
        let dir = home.root.join("fakehome").join(name);
        std::fs::create_dir_all(&dir).expect("project dir");
        if name == "beta" {
            git(&dir, &["init", "-q", "-b", "trunk"]);
            git(&dir, &["commit", "-q", "--allow-empty", "-m", "first"]);
        }
        let dir = dir.to_str().expect("UTF-8");
        let kind: &[&str] = if name == "alpha" { &["--folder"] } else { &[] };
        home.cli(&[&["project", "add", dir], kind].concat(), &[]);
    }
}

/// AC-PAL-18 for a project and a worktree: a place in a stopped distro (listed from its snapshot) asks to start it
/// first; Escape starts nothing, and confirming goes there once the started core's lists arrive.
#[test]
fn ac_pal_18_c_a_place_in_a_stopped_distro_waits_for_its_start() {
    let mut home = Home::new();
    two_projects(&mut home);
    // `beta` names the project, `trunk` its main worktree.
    for (query, kind) in [("beta", "project:wsl:Arch/"), ("trunk", "wt:wsl:Arch/")] {
        let mut d = stopped_arch(&home, &format!("search-stopped-{query}"), false);
        let branch = |d: &mut Driver| {
            let root = root_of(d);
            d.cx.update(|cx| {
                root.read(cx)
                    .projects()
                    .read(cx)
                    .tree()
                    .selected()
                    .and_then(|w| w.branch.clone())
            })
        };
        let asked = |d: &mut Driver| matches!(palette(d).map(|p| p.mode().clone()), Some(Mode::Confirm { .. }));
        let choose = |d: &mut Driver| {
            d.keys("ctrl-shift-o").type_text(query);
            let rows = found(d);
            assert!(rows.len() == 1 && rows[0].starts_with(kind), "{query}: {rows:?}");
            d.keys("enter");
            assert_eq!(env(d).as_deref(), Some("wsl:Arch"));
            assert!(asked(d), "{query}: the start is asked first");
            assert_eq!(branch(d), None, "{query}: alpha is current until the jump");
        };
        choose(&mut d);
        d.keys("escape");
        d.capture();
        let root = root_of(&mut d);
        assert!(
            d.cx.update(|cx| root.read(cx).bridge_pids()).is_empty(),
            "nothing started"
        );
        choose(&mut d);
        d.keys("enter");
        let started = Instant::now();
        while branch(&mut d).as_deref() != Some("trunk") {
            assert!(started.elapsed() < Duration::from_secs(20), "{query}: never got there");
            d.frame();
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// AC-RAIL-23: a tab of a distro that was unregistered while the search was open goes nowhere: what is shown stays,
/// here the settings page over the native environment.
#[test]
fn ac_rail_23_an_open_search_goes_to_no_unregistered_distro() {
    let dir = state_dir("search-unregistered");
    let (w, t) = (["w_000000a1", "w_000000a2"], ["t_00000001", "t_00000002", "t_00000003"]);
    env_snapshot::seed_arch(&dir, env_snapshot::lists("wsl:Arch", "p_0000000a", w, t));
    let arch = Distro {
        name: "Arch".into(),
        state: EnvState::Stopped,
        guid: None,
    };
    let (mut d, root) = env_snapshot::open(Backend::NoGpu, &dir, Some(config(vec![arch])));
    let envs = vec![
        env_snapshot::spec("native", "native", None),
        env_snapshot::spec("wsl:Arch", "Arch", None),
    ];
    env_snapshot::connect(&mut d, &root, envs);
    d.capture();
    d.click("rail.config");
    d.keys("ctrl-shift-o").type_text(t[0]);
    assert_eq!(found(&mut d), [format!("session:wsl:Arch/{}", t[0])]);
    d.cx.update(|cx| root.update(cx, |r, cx| r.distros_registered(Vec::new(), cx)));
    d.cx.run_until_parked();
    d.keys("enter");
    assert_eq!(env(&mut d).as_deref(), Some("native"));
    assert!(d.cx.update(|cx| root.read(cx).settings().is_some()), "the page closed");
}

/// AC-RAIL-20, R16: with nothing to find the hidden panel leaves no magnifier on the rail; it comes with the first
/// project.
#[test]
fn ac_rail_20_no_magnifier_before_there_is_anything_to_find() {
    let mut home = Home::new();
    let mut app = crate::conn::App::open(&home);
    app.connected(&mut home);
    app.driver.keys("ctrl-shift-b");
    app.driver.capture().assert_absent(RAIL);
    crate::conn::add_work_project(&home.env());
    app.wait("the magnifier", |a| a.driver.capture().has_id(RAIL));
}

/// AC-RAIL-22: the projects and worktrees of a hidden environment are not found.
#[test]
fn ac_rail_22_a_hidden_environment_is_not_found() {
    let mut home = Home::new();
    two_projects(&mut home);
    for (hidden, rows) in [(false, 1), (true, 0)] {
        let mut d = stopped_arch(&home, &format!("search-hidden-{hidden}"), hidden);
        d.keys("ctrl-shift-o").type_text("beta");
        assert_eq!(found(&mut d).len(), rows, "hidden: {hidden}");
    }
}
