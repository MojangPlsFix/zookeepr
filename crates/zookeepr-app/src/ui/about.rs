//! This program and its system for the settings page. Under the UI harness both are fixed, so that a picture does not
//! change with every version, build and computer.

use gpui::{App, Global};

use crate::vm::about::Own;

#[derive(Clone)]
struct Fixed(Own);

impl Global for Fixed {}

/// The running program, whose `zookeepr` is the build `<version>+<hash>` once that is known.
pub fn own(cx: &App, build: Option<&str>) -> Own {
    if let Some(Fixed(own)) = cx.try_global::<Fixed>() {
        return own.clone();
    }
    Own {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        build: build.and_then(|build| Some(build.split_once('+')?.1.to_owned())),
        system: crate::os_name::name().to_owned(),
    }
}

/// The build `core` as [`own`] is to be held against: under the UI harness a core of the real version has the fixed one.
pub fn core_build(cx: &App, core: &str) -> String {
    match (cx.try_global::<Fixed>(), core.split_once('+')) {
        (Some(Fixed(own)), Some((env!("CARGO_PKG_VERSION"), hash))) => format!("{}+{hash}", own.version),
        _ => core.to_owned(),
    }
}

/// Under the UI harness: what [`own`] says.
#[cfg(feature = "ui-test")]
pub fn set_test_own(cx: &mut App, own: Own) {
    cx.set_global(Fixed(own));
}
