//! AC-TABS-16 through the app root on c3-main (base-c3's FakeCore): `Ctrl+Tab` / `Ctrl+Shift+Tab` step through the
//! worktree's tabs positionally and wrap, with no MRU order and no overlay; `Ctrl+Shift+PageUp`/`PageDown` switch no
//! tab (they scroll, AC-KEY-16); the chords are the `[keys]` defaults of `tab.next` / `tab.prev` and follow a rebinding.

use std::collections::BTreeMap;

use zookeepr_app::{
    ui::actions,
    vm::keymap::{Chord, Keymap},
};

use crate::harness::{Backend, Scenario, Spec, case, render::Driver};
use crate::tree::root_of;

fn active(driver: &mut Driver) -> String {
    let root = root_of(driver);
    driver
        .cx
        .update(|cx| root.read(cx).active_tab().map(str::to_owned))
        .expect("c3-main has an active tab")
}

/// Presses `keys` and returns the active tab after it.
fn after(driver: &mut Driver, keys: &str) -> String {
    driver.keys(keys);
    active(driver)
}

#[test]
fn ac_tabs_16_ctrl_tab_cycles_positionally_and_wraps() {
    case(
        "ac_tabs_16_ctrl_tab_cycles_positionally_and_wraps",
        Some("AC-TABS-16"),
        "c3-main",
        "interact",
        || {
            let spec = &Spec::get().raw["keys"];
            assert_eq!(spec["tab.next"].as_str(), Some("Ctrl+Tab"));
            assert_eq!(spec["tab.prev"].as_str(), Some("Ctrl+Shift+Tab"));
            let defaults = Keymap::defaults();
            for chord in ["Ctrl+Shift+PageUp", "Ctrl+Shift+PageDown"] {
                let chord = Chord::parse(chord).expect("chord");
                let action = defaults.action_for(chord).expect("bound");
                assert!(action.starts_with("scroll."), "{chord} switches no tab: {action}");
            }

            let mut driver = Scenario::new("c3-main").backend(Backend::NoGpu).open();
            let root = root_of(&mut driver);
            let ids = driver.cx.update(|cx| root.read(cx).tab_ids(cx));
            assert_eq!(ids.len(), 3, "c3-main's worktree has three tabs: {ids:?}");
            let start = active(&mut driver);
            let at = ids.iter().position(|id| *id == start).expect("active tab listed");
            let nth = |k: usize| ids[(at + k) % ids.len()].clone();

            // Left to right; after visiting the next tab, the one after it (not the previous, as MRU would).
            assert_eq!(after(&mut driver, "ctrl-tab"), nth(1));
            assert_eq!(after(&mut driver, "ctrl-tab"), nth(2));
            assert_eq!(after(&mut driver, "ctrl-tab"), nth(0), "wraps at the end");
            assert_eq!(after(&mut driver, "ctrl-shift-tab"), nth(2), "wraps at the start");
            assert_eq!(after(&mut driver, "ctrl-shift-tab"), nth(1));
            // A click elsewhere does not seed an MRU order: the next step is still positional.
            driver.click(&format!("tabs.tab:{}", nth(0)));
            assert_eq!(active(&mut driver), nth(0));
            assert_eq!(after(&mut driver, "ctrl-shift-tab"), nth(2));
            // No switcher overlay, palette or dialog while Ctrl is held or after.
            let shot = driver.capture();
            for prefix in ["palette", "menu", "dialog", "modal", "tabs.switcher", "overlay"] {
                assert!(shot.ids_matching(prefix).is_empty(), "no {prefix} element");
            }
            // PageUp/PageDown chords do not switch.
            assert_eq!(after(&mut driver, "ctrl-shift-pageup"), nth(2));
            assert_eq!(after(&mut driver, "ctrl-shift-pagedown"), nth(2));

            // Rebound under [keys]: the new chords switch, the old ones no longer do.
            let keys = BTreeMap::from([
                ("tab.next".to_owned(), "Ctrl+Shift+Y".to_owned()),
                ("tab.prev".to_owned(), "Ctrl+Shift+K".to_owned()),
            ]);
            let (keymap, warnings) = Keymap::from_config(&keys, actions::ACTIONS.iter().map(|a| a.id));
            assert!(warnings.is_empty(), "{warnings:?}");
            driver.cx.update(|cx| root.update(cx, |r, cx| r.set_keymap(keymap, cx)));
            driver.cx.run_until_parked();
            assert_eq!(after(&mut driver, "ctrl-shift-y"), nth(0));
            assert_eq!(after(&mut driver, "ctrl-shift-k"), nth(2));
            assert_eq!(after(&mut driver, "ctrl-tab"), nth(2), "Ctrl+Tab is unbound now");
            assert_eq!(after(&mut driver, "ctrl-shift-tab"), nth(2));
        },
    );
}
