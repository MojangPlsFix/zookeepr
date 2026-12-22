//! The Agent skills page on the real root, over FakeCore's environments: the opening from the palette and
//! the rail settings button, `skill.status` / `skill.install` / `skill.remove` to a real core, focus back to the
//! invoker, the goldens, and the generic audits of the two scenarios (AC-COPY-01…11).

use std::time::Duration;

use gpui::Entity;
use zookeepr_app::vm::skills::{Body, Page};
use zookeepr_proto::skill::{SkillState, SkillTarget};

use crate::copy::{copy_audit, one_state_per_frame};
use crate::harness::{Scenario, case, render::Driver};

fn root_of(driver: &mut Driver) -> Entity<zookeepr_app::ui::root::RootView> {
    crate::tree::root_of(driver)
}

fn page_of(driver: &mut Driver) -> Option<Page> {
    let root = root_of(driver);
    driver.cx.update(|cx| root.read(cx).skills_page(cx))
}

/// Draws until the open page has its answers (no section reading, no action in flight).
fn settled_page(driver: &mut Driver) -> Page {
    let start = std::time::Instant::now();
    loop {
        driver.frame();
        if let Some(page) = page_of(driver)
            && page.sections().iter().all(|s| match &s.body {
                Body::Loading => false,
                Body::Rows(rows) => rows.iter().all(|r| !r.busy),
                _ => true,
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

fn native_states(page: &Page) -> Vec<(SkillTarget, SkillState)> {
    match &page.sections()[0].body {
        Body::Rows(rows) => rows.iter().map(|r| (r.target, r.state)).collect(),
        other => panic!("native: {other:?}"),
    }
}

#[test]
fn ac_panel_34_36_real_root_palette_status_install_and_remove() {
    case(
        "ac_panel_34_36_real_root_palette_status_install_and_remove",
        Some("AC-PANEL-36"),
        "s4-skills",
        "interact",
        || {
            // The scenario's own steps opened the page: `palette.open`, `manage agent skills`, Enter.
            let mut d = Scenario::new("s4-skills").open();
            let page = settled_page(&mut d);
            // A section per environment of the rail (FIXTURES §7.12), native first; its rows come from its real core.
            let envs: Vec<&str> = page.sections().iter().map(|s| s.env.as_str()).collect();
            assert_eq!(envs, ["native", "wsl:Ubuntu", "wsl:Arch"]);
            assert_eq!(
                native_states(&page),
                [
                    (SkillTarget::Claude, SkillState::NotInstalled),
                    (SkillTarget::Agents, SkillState::NotInstalled)
                ],
                "a fresh core has nothing installed (AC-SKILL-11)"
            );
            assert_eq!(
                page.focused().map(|s| s.id()).as_deref(),
                Some("skills.row.action:native:claude")
            );
            assert!(
                crate::pal::palette(&mut d).is_none(),
                "the palette closed when the page opened"
            );
            // Install over the wire to the core: the row shows the reply, its action is now Remove.
            d.click("skills.row.action:native:agents");
            let page = settled_page(&mut d);
            assert_eq!(
                native_states(&page),
                [
                    (SkillTarget::Claude, SkillState::NotInstalled),
                    (SkillTarget::Agents, SkillState::Installed)
                ]
            );
            assert!(d.capture().has_id("skills.row.action:native:agents"));
            // Remove restores it, by the keyboard: focus is on the clicked action.
            d.keys("enter");
            let page = settled_page(&mut d);
            assert_eq!(native_states(&page)[1], (SkillTarget::Agents, SkillState::NotInstalled));
            // Escape closes the page and focus returns to the terminal.
            d.keys("escape");
            assert!(page_of(&mut d).is_none());
            assert!(crate::pal::terminal_focused(&mut d));
        },
    );
}

#[test]
fn ac_panel_34_real_root_from_the_rail_settings_button() {
    case(
        "ac_panel_34_real_root_from_the_rail_settings_button",
        Some("AC-PANEL-34"),
        "s-rail-settings",
        "interact",
        || {
            let mut d = Scenario::new("s-rail-settings").open();
            assert!(page_of(&mut d).is_none());
            // `Manage agent skills` is the settings palette's second row (`Open config` joins it with a config).
            let rows: Vec<String> = crate::pal::palette(&mut d)
                .map(|p| p.items().iter().map(|i| i.title.to_string()).collect())
                .unwrap_or_default();
            let at = rows.iter().position(|t| t == "Manage agent skills");
            let at = at.unwrap_or_else(|| panic!("settings rows {rows:?}"));
            d.keys(&"down ".repeat(at));
            d.keys("enter");
            let page = settled_page(&mut d);
            assert_eq!(page.sections()[0].env, "native");
            assert!(d.capture().has_id("skills.page"));
            assert!(crate::pal::palette(&mut d).is_none());
            d.keys("escape");
            assert!(page_of(&mut d).is_none());
            // The invoker of the chain (AC-TERM-08): the settings button the palette was opened from.
            assert_eq!(d.capture().focus(), Some("rail.config"));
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
