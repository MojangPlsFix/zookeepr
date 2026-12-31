//! The UI pixel suite (docs/ui/TEST-PLAN.md): one test binary, one shared GPU device. Run with `just ui-test`.
//!
//! Test names carry their AC id (`ac_<area>_<nn>_…`) once an area lands; harness self-tests are `harness_*`,
//! M0.S3 gate scenes are `smoke_*`. The `#[ignore]` tests below are recipe entry points, not tests.

mod harness;

mod a11y;
mod agent_programs;
mod agents;
mod answers;
mod app_asks;
mod ask;
mod asked_from;
mod away;
#[cfg(unix)]
mod begins;
mod close;
mod command_notice;
mod config;
mod conn;
mod copy;
mod dev_mark;
mod distro_add;
mod edit_modal;
mod env_edit;
mod env_snapshot;
mod env_switch;
mod errors;
mod files;
mod filter;
mod find;
mod frames;
mod grid;
mod harness_selftest;
mod hostile_server;
mod hover;
mod key;
mod key_focus;
mod launch;
mod layout;
mod lost_focus;
mod menus;
mod motion;
mod narrow;
mod notices;
mod one_look;
mod own_icons;
mod pal;
mod pal_steps;
mod palette;
mod palette_modes;
mod panel;
mod panel_header;
mod panel_order;
mod panel_pinned;
mod panel_signs;
mod panes;
mod perf;
mod press;
mod programs;
mod projects;
mod quit_stop;
mod rail;
mod redraws;
mod resume;
mod root_wiring;
mod scale;
mod scroll;
mod scrollbars;
mod search;
#[cfg(unix)]
mod server_admin;
mod server_files;
mod server_state;
mod servers;
mod settings;
mod setup;
mod skills;
mod smoke;
mod splitter;
mod stat;
mod state;
mod state_banner;
mod state_config;
mod state_update;
mod stopped_distro;
mod tab_menu;
mod tab_page;
mod tab_peek;
mod tab_pins;
mod tab_signs;
mod tabs;
mod targets;
mod taskbar;
mod term;
mod term_view;
mod terminal_hands;
mod text_input;
mod tok;
mod tray;
mod tray_login;
mod tree;
mod tree_actions;
mod two_apps;
mod type_;
mod undo;
mod update;
mod update_first;
mod usage;
mod variables;
mod ways;
mod words;
mod wt;
mod zoom;
mod zoom_indicator;

use harness::{Scenario, golden, report, scenario::Fixture};

/// Scenario ids selected by a comma list (`all` selects every fixture).
fn selected(list: &str) -> Vec<Fixture> {
    let ids: Vec<&str> = list.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
    let all = Fixture::all();
    if ids.iter().any(|id| *id == "all" || *id == "--all") {
        return all;
    }
    ids.iter().map(|id| Fixture::load(id)).collect()
}

/// `just ui-shots [scenario…]`: renders scenarios at every fixture scale to target/ui-shots/<platform>/.
/// `ZOOKEEPR_TEST_UI_SHOTS_SCALE=2` renders them at that one scale instead (`just site-assets`).
#[test]
#[ignore = "recipe entry point: just ui-shots"]
fn ui_shots() {
    let list = harness::env_var("ZOOKEEPR_TEST_UI_SHOTS").unwrap_or_else(|| "all".into());
    let only: Option<f32> = harness::env_var("ZOOKEEPR_TEST_UI_SHOTS_SCALE").map(|s| {
        s.parse()
            .unwrap_or_else(|e| panic!("ZOOKEEPR_TEST_UI_SHOTS_SCALE={s}: {e}"))
    });
    for fixture in selected(&list) {
        let scales = only.map_or_else(|| fixture.scales.clone(), |s| vec![s]);
        for &scale in &scales {
            let shot = Scenario::new(&fixture.id).scale(scale).render();
            match shot.save(&report::shots_dir()) {
                Some(path) => println!("{}", path.display()),
                // not-a-skip: the render tool lists the scenes this backend cannot draw
                None => println!("{}@{scale}: skipped(backend) {}", fixture.id, shot.backend.name()),
            }
        }
    }
}

/// `just ui-golden-update <scenario…|--all>`: writes candidates to tests/ui/golden/pending/<platform>/.
#[test]
#[ignore = "recipe entry point: just ui-golden-update"]
fn ui_golden_update() {
    let list = harness::env_var("ZOOKEEPR_TEST_UI_GOLDEN_UPDATE").expect("ZOOKEEPR_TEST_UI_GOLDEN_UPDATE=<ids|all>");
    for fixture in selected(&list) {
        // A tray-only scene has no app frame to approve (`f3-tray-toast`: the OS draws its surfaces).
        if !fixture.visible() {
            // not-a-skip: the golden tool names the scenes it writes no candidate for
            println!("{}: skipped, no app window", fixture.id);
            continue;
        }
        if let Some(why) = golden::not_approvable(&fixture.id) {
            // not-a-skip: the golden tool names the scenes it writes no candidate for
            println!("{}: skipped, not approvable yet: {why}", fixture.id);
            continue;
        }
        for &scale in &fixture.scales {
            let shot = Scenario::new(&fixture.id).scale(scale).render();
            let outcome = shot.golden();
            println!(
                "{}: {outcome:?}",
                golden::golden_dir()
                    .join("pending")
                    .join(harness::platform())
                    .join(shot.file_name())
                    .display()
            );
        }
    }
}

/// `just ui-report`: merges the recorded cases into target/ui-report/{results.json,index.html}.
#[test]
#[ignore = "recipe entry point: just ui-report"]
fn ui_report_index() {
    println!("{}", report::build_index().display());
}
