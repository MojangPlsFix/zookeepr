//! The OS reduced-motion setting (D27, D30a; `motion.reduce_motion_sources`): GPUI 0.3.0's platforms never read it,
//! so the app does and hands it to `App::set_reduce_motion`; `vm::status::reduce_motion` combines it with
//! `ui.reduce_motion`.
//!
//! - Windows: "Animation effects" off, `SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION)` = FALSE.
//! - Linux: GNOME's `org.gnome.desktop.interface enable-animations` = `false`, read with `gsettings` (a desktop
//!   without it, or without the schema, reports no reduction).

#![cfg_attr(windows, allow(unsafe_code))]

/// Whether the OS asks for reduced motion. Blocking (Linux spawns `gsettings`): call it off the UI thread.
#[cfg(windows)]
pub fn os_reduced_motion() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW};
    let mut animate: windows_sys::core::BOOL = 1;
    // SAFETY: SPI_GETCLIENTAREAANIMATION writes one BOOL through `pvparam`, which points at a live local BOOL.
    let ok = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut animate).cast(), 0) };
    ok != 0 && animate == 0
}

/// Whether the OS asks for reduced motion. Blocking (Linux spawns `gsettings`): call it off the UI thread.
#[cfg(not(windows))]
pub fn os_reduced_motion() -> bool {
    std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "enable-animations"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .is_ok_and(|out| out.status.success() && out.stdout.trim_ascii() == b"false")
}
