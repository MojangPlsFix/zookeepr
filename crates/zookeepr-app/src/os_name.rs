//! The operating system's name and version as the settings page tells it; the words are `vm::about`'s.

use std::sync::LazyLock;

use crate::vm::about;

static NAME: LazyLock<String> = LazyLock::new(read);

/// `Windows 11 26100`, `Ubuntu 24.04 in WSL`: read once.
pub fn name() -> &'static str {
    &NAME
}

#[cfg(windows)]
fn read() -> String {
    about::windows_text(crate::wsl::windows_build().as_deref())
}

#[cfg(not(windows))]
fn read() -> String {
    let release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    about::linux_text(&release, std::env::var_os("WSL_DISTRO_NAME").is_some())
}
