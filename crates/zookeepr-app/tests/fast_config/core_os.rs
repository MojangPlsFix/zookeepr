//! Which OS the core of an environment runs on.

use zookeepr_app::vm::config::CoreOs;
use zookeepr_app::vm::rail::NativeOs;

/// Only the native environment of a Windows computer has a Windows core.
#[test]
fn a_core_runs_on_the_os_of_its_environment() {
    for (env, native, os) in [
        ("native", NativeOs::Windows, CoreOs::Windows),
        ("native", NativeOs::Linux, CoreOs::Unix),
        ("wsl:Ubuntu", NativeOs::Windows, CoreOs::Unix),
        ("ssh:build", NativeOs::Windows, CoreOs::Server),
        ("ssh:build", NativeOs::Linux, CoreOs::Server),
    ] {
        assert_eq!(CoreOs::of(env, native), os, "{env} on {native:?}");
    }
}
