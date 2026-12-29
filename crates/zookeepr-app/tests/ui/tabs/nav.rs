//! AC-TABS-45: back and forward, by the arrows of the strip, by action and by the side buttons of the mouse.

use gpui::NavigationDirection::{Back, Forward};
use zookeepr_app::icons::Icon;
use zookeepr_app::vm::tabs::{ICON_SMALL, NAV_WIDTH};

use crate::agents::core_key;
use crate::harness::{
    Backend, Scenario, Spec, case,
    fake_core::real_id,
    render::{Driver, Shot},
};
use crate::tree::root_of;

const BACK: &str = "tabs.back";
const FORWARD: &str = "tabs.forward";

fn open(id: &str) -> Driver {
    Scenario::new(id).backend(Backend::NoGpu).open()
}

fn real(id: &str) -> String {
    real_id(&core_key("c3-main"), id)
}

fn tab(id: &str) -> String {
    format!("tabs.tab:{}", real(id))
}

fn active(d: &mut Driver) -> Option<String> {
    d.settle_cores();
    let root = root_of(d);
    d.cx.update(|cx| root.read(cx).active_tab().map(str::to_owned))
}

/// Whether back and forward lead somewhere. The one that does not is announced as disabled and takes no click.
fn open_ways(d: &mut Driver) -> [bool; 2] {
    d.settle_cores();
    let shot = d.layout();
    [BACK, FORWARD].map(|id| {
        let arrow = shot.ids_matching(id)[0].clone();
        assert_eq!(arrow.click, !arrow.disabled, "{id}");
        !arrow.disabled
    })
}

fn says(d: &mut Driver, id: &str, tip: &str) {
    d.hover("term");
    d.hover(id);
    d.advance(std::time::Duration::from_secs(2));
    assert!(d.layout().has_id("tooltip"), "{id} has a tooltip");
    let told = d.text_dump();
    assert!(told.has(tip), "{id} does not say {tip:?}: {:?}", told.strings());
}

/// `Tab` until `id` has the focus.
fn focus(d: &mut Driver, id: &str) {
    for _ in 0..40 {
        if d.layout().focus() == Some(id) {
            return;
        }
        d.keys("tab");
    }
    panic!("{id} is no stop");
}

fn stop_after(d: &mut Driver, id: &str) -> String {
    focus(d, id);
    d.keys("tab");
    d.layout().focus().unwrap_or_default().to_owned()
}

#[test]
fn ac_tabs_45_back_and_forward_over_tabs_and_worktrees() {
    case(
        "ac_tabs_45_back_and_forward_over_tabs_and_worktrees",
        Some("AC-TABS-45"),
        "c3-main",
        "interact",
        || {
            let mut d = open("c3-main");
            assert_eq!(open_ways(&mut d), [false, false]);
            let first = active(&mut d);
            // One that leads nowhere does nothing, and is no stop.
            d.click(BACK);
            assert_eq!(active(&mut d), first);
            says(&mut d, BACK, "Nowhere to go back to");
            says(&mut d, FORWARD, "Nowhere to go forward to");

            d.click(&tab("t_zsh"));
            assert_eq!(open_ways(&mut d), [true, false]);
            d.click(&format!("panel.tree.row:{}", real("w_login")));
            let login = active(&mut d);
            assert_eq!(login, Some(real("t_login_codex")));
            // In another worktree the name says which.
            says(&mut d, BACK, "Back to zsh · ui-mockups");
            // From the keyboard: they stand before the tabs, and the terminal has the focus afterwards.
            d.keys("ctrl-shift-a");
            assert_eq!(
                stop_after(&mut d, BACK),
                "tabs.tab:".to_owned() + &real("t_login_codex")
            );
            focus(&mut d, BACK);
            d.keys("enter");
            assert_eq!(active(&mut d), Some(real("t_zsh")));
            assert_eq!(open_ways(&mut d), [true, true]);
            says(&mut d, BACK, "Back to Update UI plan");
            d.click(BACK);
            assert_eq!(active(&mut d), first);
            assert_eq!(open_ways(&mut d), [false, true], "nothing was passed on the way");
            d.click(FORWARD).click(FORWARD);
            assert_eq!(active(&mut d), login);
            assert_eq!(open_ways(&mut d), [true, false]);

            // Somewhere new cuts off what was ahead.
            d.click(BACK);
            assert_eq!(active(&mut d), Some(real("t_zsh")));
            d.click(&tab("t_nvim"));
            assert_eq!(open_ways(&mut d), [true, false]);

            // The settings are no place: back from them is where he was before.
            d.click("rail.config");
            d.settle_cores();
            d.side_button("rail", Back);
            assert_eq!(active(&mut d), Some(real("t_zsh")));
            assert!(!d.layout().has_id("settings"));
        },
    );
}

#[test]
fn ac_tabs_45_the_side_buttons_work_everywhere() {
    case(
        "ac_tabs_45_the_side_buttons_work_everywhere",
        Some("AC-TABS-45"),
        "c3-main",
        "interact",
        || {
            let mut d = open("c3-main");
            let first = active(&mut d);
            d.click(&tab("t_zsh"));
            let zsh = active(&mut d);
            for over in ["term", "tabs", "panel.tree", "rail", BACK, "tabs.ctl:close"] {
                d.side_button(over, Back);
                assert_eq!(active(&mut d), first, "back over {over}");
                d.side_button(over, Forward);
                assert_eq!(active(&mut d), zsh, "forward over {over}");
            }
            // Not from under the palette.
            d.keys("ctrl-shift-p");
            d.side_button("term", Back);
            assert_eq!(active(&mut d), zsh);
            assert!(d.layout().has_id("palette"));
            // By its action, which stands there while there is a way.
            d.type_text("go back").keys("enter");
            assert_eq!(active(&mut d), first);
        },
    );
}

/// The arrows stand before the tabs, pinned ones too, and nothing moves when a way opens; without a tab they stand there as
/// well.
#[test]
fn ac_tabs_45_the_arrows_stand_still() {
    case(
        "ac_tabs_45_the_arrows_stand_still",
        Some("AC-TABS-45"),
        "s-pinned",
        "layout",
        || {
            for id in ["s-pinned", "c3-main"] {
                let mut d = open(id);
                let shot = d.layout();
                let (strip, back) = (shot.bounds_of("tabs"), shot.bounds_of(BACK));
                let forward = shot.bounds_of(FORWARD);
                let one = real_id(&core_key(id), "t_update_ui_plan");
                let one = format!("tabs.tab:{one}");
                assert!((back.x - strip.x).abs() < 0.5 && (forward.x - back.right()).abs() < 0.5);
                assert!((shot.bounds_of(&one).x - strip.x - NAV_WIDTH).abs() < 0.5, "{id}");
                let nvim = real_id(&core_key(id), "t_nvim");
                d.click(&format!("tabs.tab:{nvim}"));
                assert_eq!(open_ways(&mut d), [true, false]);
                let after = d.layout();
                assert_eq!((after.bounds_of(BACK), after.bounds_of(FORWARD)), (back, forward));
                assert_eq!(after.bounds_of(&one).x, shot.bounds_of(&one).x);
            }
        },
    );
}

/// AC-TABS-45 in a 640 × 360 window: the panel gives way, and the tab in front has its name, its cross and `+2` beside it.
#[test]
fn ac_tabs_45_a_narrow_window_keeps_the_tab_in_front() {
    case(
        "ac_tabs_45_a_narrow_window_keeps_the_tab_in_front",
        Some("AC-TABS-45"),
        "c3-main",
        "layout",
        || {
            let mut d = Scenario::new("c3-main")
                .size(640.0, 360.0)
                .backend(Backend::NoGpu)
                .open();
            let shot = d.layout();
            let least = Spec::get().raw["metrics"]["panel"]["width_min"].as_integer();
            assert_eq!(Some(shot.bounds_of("panel").w as i64), least);
            let front = active(&mut d).expect("a tab");
            let (view, cross) = (
                shot.bounds_of("tabs.viewport"),
                shot.bounds_of(&format!("tabs.tab.close:{front}")),
            );
            let more = shot.bounds_of("tabs.more.right");
            assert!(
                cross.x >= view.x && cross.right() <= more.x,
                "{cross:?} {more:?} {view:?}"
            );
            assert!(shot.bounds_of(FORWARD).right() <= view.x);
            assert!(d.text_dump().has("+2"));
        },
    );
}

#[test]
fn ac_tabs_45_no_key_by_default() {
    case(
        "ac_tabs_45_no_key_by_default",
        Some("AC-TABS-45"),
        "c3-main",
        "unit",
        || {
            let keys = &Spec::get().raw["keys"];
            for id in ["nav.back", "nav.forward"] {
                assert_eq!(keys[id].as_str(), Some("none"));
            }
        },
    );
}

/// AC-A11Y-14: an arrow that leads nowhere is darker, does not light up under the pointer and is no stop; once it leads
/// somewhere it is as any other.
#[test]
fn ac_a11y_14_a_disabled_button_looks_like_one() {
    case(
        "ac_a11y_14_a_disabled_button_looks_like_one",
        Some("AC-A11Y-14"),
        "c3-main",
        "probe, interact",
        || {
            let mut d = Scenario::new("c3-main").open();
            let looks =
                |shot: &Shot, id, sign, token| shot.icons_inked(&[(id, sign, ICON_SMALL)], Spec::get().color(token));
            let corner = |shot: &Shot, id: &str| {
                let at = shot.bounds_of(id);
                let (x, y) = shot.device_point((at.x + 4.0, at.y + 4.0));
                shot.pixel(x, y)
            };
            d.hover(BACK);
            let shot = d.capture();
            assert!(looks(&shot, BACK, Icon::ArrowLeft, "disabled"));
            assert_eq!(corner(&shot, BACK), Spec::get().color("bg"));
            d.click(&tab("t_zsh")).hover(BACK);
            d.settle_cores();
            let shot = d.capture();
            assert!(looks(&shot, BACK, Icon::ArrowLeft, "muted"));
            assert!(looks(&shot, FORWARD, Icon::ArrowRight, "disabled"));
            assert_eq!(corner(&shot, BACK), Spec::get().color("fill_hover"));
            d.keys("ctrl-shift-a");
            focus(&mut d, BACK);
            d.keys("tab");
            assert!(d.layout().focus().is_some_and(|id| id.starts_with("tabs.tab:")));
        },
    );
}
