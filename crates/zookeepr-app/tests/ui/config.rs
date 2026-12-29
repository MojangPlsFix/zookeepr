//! CONFIG area on the real root: the banner about problems in `config.toml` (AC-CONFIG-01).

use zookeepr_app::ui::window::AppConfig;
use zookeepr_app::vm::config::Trigger;

use crate::harness::{Scenario, case, config::MemConfig, render::Driver};
use crate::state_banner::assert_banner_layout;

const BANNER: &str = "term.banner:config";
const TEXT: &str = "config.toml, line 2: font_size must be a number, not \"big\". Using 13. And 1 more.";

/// The scene's `config.toml`.
pub(crate) fn file(d: &mut Driver) -> MemConfig {
    d.cx.update(|cx| cx.global::<MemConfig>().clone())
}

/// An edit from outside the app, seen as a window focus sees it.
pub(crate) fn edit(d: &mut Driver, text: &str) {
    file(d).put(text);
    d.cx.update(|cx| AppConfig::reload(cx, Trigger::Focus));
    d.cx.run_until_parked();
    d.frame();
}

fn banner(d: &mut Driver) -> Option<String> {
    let root = crate::tree::root_of(d);
    let text = d.cx.update(|cx| root.read(cx).config_problem(cx));
    assert_eq!(d.capture().has_id(BANNER), text.is_some());
    text
}

#[test]
fn ac_config_01_the_banner_names_the_problem_until_it_is_fixed_or_dismissed() {
    case(
        "ac_config_01_the_banner_names_the_problem_until_it_is_fixed_or_dismissed",
        Some("AC-CONFIG-01"),
        "s-config-problem",
        "probe, interact",
        || {
            let mut d = Scenario::new("s-config-problem").open();
            let (dump, shot) = (d.text_dump(), d.capture());
            assert_banner_layout(
                &shot,
                &dump,
                "config",
                TEXT,
                &["Open config file".to_owned(), "Dismiss".to_owned()],
            );

            d.click("term.banner.action:Open config file");
            assert!(banner(&mut d).is_some(), "opening the file does not hide its problem");
            d.click("term.banner.action:Dismiss");
            assert_eq!(banner(&mut d), None);
            // One of the two fixed: nothing new to say. A third: only that one.
            edit(&mut d, "[notify]\nos_toast = false\n");
            assert_eq!(banner(&mut d), None);
            edit(&mut d, "[notify]\nos_toast = false\n[keys]\n\"tab.new\" = \"Alt+1\"\n");
            let text = banner(&mut d).expect("a different problem");
            assert!(
                text.starts_with("config.toml, line 4: Alt+1 cannot be the shortcut"),
                "{text}"
            );
            edit(&mut d, "[notify]\nos_toasts = false\n");
            assert_eq!(banner(&mut d), None, "gone with the fix");
            // A file that does not parse.
            edit(&mut d, "[notify\n");
            let text = banner(&mut d).expect("unusable");
            assert!(text.ends_with("The settings from before stay."), "{text}");
        },
    );
}

#[test]
fn ac_config_06_golden_s_config_problem() {
    case(
        "ac_config_06_golden_s_config_problem",
        Some("AC-CONFIG-06"),
        "s-config-problem",
        "golden",
        || {
            Scenario::new("s-config-problem").render().golden();
        },
    );
}
