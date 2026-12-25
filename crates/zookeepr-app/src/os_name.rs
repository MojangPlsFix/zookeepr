//! The operating system's name and version as the settings page tells it; the words are `vm::about`'s.

use std::sync::LazyLock;

use crate::vm::about::{self, System};

static SYSTEM: LazyLock<System> = LazyLock::new(read);

/// Read once.
pub fn system() -> &'static System {
    &SYSTEM
}

#[cfg(windows)]
fn read() -> System {
    about::windows(crate::wsl::windows_build().as_deref())
}

#[cfg(not(windows))]
fn read() -> System {
    let release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    about::linux(&release, std::env::var_os("WSL_DISTRO_NAME").is_some())
}
