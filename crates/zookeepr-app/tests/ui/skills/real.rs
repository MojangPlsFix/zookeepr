//! The Agents page on the real root, over FakeCore's environments: the opening from the palette and the settings
//! page, `setup.*` to a real core, focus back to the invoker, the goldens, and the generic audits of the two scenarios (AC-COPY-01…11).

use std::time::Duration;

use gpui::Entity;
use zookeepr_app::vm::skills::{Body, Page};
use zookeepr_proto::setup::SetupState;

use crate::copy::{copy_audit, one_state_per_frame};
use crate::harness::{Scenario, case, render::Driver};

fn root_of(driver: &mut Driver) -> Entity<zookeepr_app::ui::root::RootView> {
    crate::tree::root_of(driver)
}

pub(super) fn page_of(driver: &mut Driver) -> Option<Page> {
    let root = root_of(driver);
    driver.cx.update(|cx| root.read(cx).skills_page(cx))
}

/// Draws until the open page has its answers (no section reading, no action in flight).
pub(super) fn settled_page(driver: &mut Driver) -> Page {
    let start = std::time::Instant::now();
    loop {
        driver.frame();
        if let Some(page) = page_of(driver)
            && page.sections().iter().all(|s| {
                !s.versions.asking
                    && match &s.body {
                        Body::Loading => false,
                        Body::Rows(rows) => rows.iter().all(|r| !r.busy),
                        _ => true,
                    }
            })
        {
            return page;
        }
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "the skills page never settled"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Harness and state of each row of section `env`.
fn states(page: &Page, env: &str) -> Vec<(String, SetupState)> {
    match &page.sections().iter().find(|s| s.env == env).expect("a section").body {
        Body::Rows(rows) => rows.iter().map(|r| (r.key.clone(), r.state)).collect(),
        other => panic!("{env}: {other:?}"),
    }
}

#[test]
fn ac_panel_34_36_real_root_palette_and_status() {
    case(
        "ac_panel_34_36_real_root_palette_and_status",
        Some("AC-PANEL-36"),
        "s4-skills",
        "interact",
        || {
            // The scenario's own steps opened the page: `palette.open`, `open agents page`, Enter.
            let mut d = Scenario::new("s4-skills").open();
            let page = settled_page(&mut d);
            // A section per environment of the rail (FIXTURES §7.12), native first; its rows come from its real core.
            let envs: Vec<&str> = page.sections().iter().map(|s| s.env.as_str()).collect();
            assert_eq!(envs, ["native", "wsl:Ubuntu", "wsl:Arch"]);
            let of = |claude, codex| [("claude".to_owned(), claude), ("codex".to_owned(), codex)];
            use SetupState::{Installed, Modified, NotInstalled, UpdateAvailable};
            assert_eq!(states(&page, "native"), of(Installed, NotInstalled));
            assert_eq!(states(&page, "wsl:Ubuntu"), of(UpdateAvailable, Modified));
            assert_eq!(page.focused().map(|s| s.id()).as_deref(), Some("skills.close"));
            assert!(
                crate::pal::palette(&mut d).is_none(),
                "the palette closed when the page opened"
            );
            // Escape closes the page and focus returns to the terminal.
            d.keys("escape");
            assert!(page_of(&mut d).is_none());
            assert!(crate::pal::terminal_focused(&mut d));
        },
    );
}

#[test]
fn ac_panel_36_real_root_installs_and_removes() {
    case(
        "ac_panel_36_real_root_installs_and_removes",
        Some("AC-PANEL-36"),
        "s4-skills",
        "interact",
        || {
            let mut d = Scenario::new("s4-skills").open();
            settled_page(&mut d);
            let of = |claude, codex| [("claude".to_owned(), claude), ("codex".to_owned(), codex)];
            use SetupState::{Installed, NotInstalled};
            // Install over the wire to the core: the row shows the reply, its action is now Remove.
            d.click("skills.row.action:native:codex");
            assert_eq!(states(&settled_page(&mut d), "native"), of(Installed, Installed));
            // Another Enter does not take it away again; the keyboard is on the row, and comes to its button from beside it.
            d.keys("enter");
            assert_eq!(states(&settled_page(&mut d), "native"), of(Installed, Installed));
            d.keys("up down enter");
            assert_eq!(states(&settled_page(&mut d), "native"), of(Installed, NotInstalled));
        },
    );
}

#[test]
fn ac_panel_34_real_root_from_the_settings_page() {
    case(
        "ac_panel_34_real_root_from_the_settings_page",
        Some("AC-PANEL-34"),
        "s-rail-settings",
        "interact",
        || {
            let mut d = Scenario::new("s-rail-settings").open();
            assert!(page_of(&mut d).is_none());
            d.click("settings.category:Agents");
            d.click("settings.control:skills.open");
            let page = settled_page(&mut d);
            assert_eq!(page.sections()[0].env, "native");
            assert!(d.capture().has_id("skills.page"));
            d.keys("escape");
            assert!(page_of(&mut d).is_none());
            // The invoker (AC-TERM-08): the button on the settings page, which is still open.
            assert_eq!(d.capture().focus(), Some("settings.control:skills.open"));
        },
    );
}

#[test]
fn ac_panel_40_golden_s4_skills() {
    case(
        "ac_panel_40_golden_s4_skills",
        Some("AC-PANEL-40"),
        "s4-skills",
        "golden",
        || {
            let shot = Scenario::new("s4-skills").render();
            assert!(shot.has_id("skills.page"));
            shot.golden();
        },
    );
}

#[test]
fn ac_panel_41_golden_s4_skills_installed() {
    case(
        "ac_panel_41_golden_s4_skills_installed",
        Some("AC-PANEL-41"),
        "s4-skills-installed",
        "golden",
        || {
            let shot = Scenario::new("s4-skills-installed").render();
            assert!(shot.has_id("skills.page"));
            shot.golden();
        },
    );
}

#[test]
fn ac_copy_01_02_04_05_06_07_10_s4_skills() {
    copy_audit("ac_copy_01_02_04_05_06_07_10_s4_skills", "s4-skills");
}

#[test]
fn ac_copy_01_02_04_05_06_07_10_s4_skills_installed() {
    copy_audit(
        "ac_copy_01_02_04_05_06_07_10_s4_skills_installed",
        "s4-skills-installed",
    );
}

#[test]
fn ac_copy_11_s4_skills() {
    one_state_per_frame("ac_copy_11_s4_skills", "s4-skills");
}

#[test]
fn ac_copy_11_s4_skills_installed() {
    one_state_per_frame("ac_copy_11_s4_skills_installed", "s4-skills-installed");
}
