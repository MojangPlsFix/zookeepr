//! WSL only: re-executes the app with the Dozen (D3D12) Vulkan ICD disabled, before any thread exists (D25a).
//!
//! GPUI cannot use Dozen (wgpu hides it as non-conformant), but the Vulkan loader still loads and probes it:
//! ~400 ms of first frame, ~72 MiB of NVIDIA driver mappings and ~99 main-loop wakeups/s (docs/spikes/b-gpui.md
//! §9.1). `std::env::set_var` is `unsafe` in edition 2024, so the variable goes into a fresh `exec` instead,
//! which keeps the PID, stdio and every other variable. Any user-set loader driver filter wins and skips it;
//! the re-executed process has `VK_LOADER_DRIVERS_DISABLE` set, so it never re-executes again.
//!
//! Derived from the M0.S3 spike `spikes/s3-gpui/src/main.rs` (`reexec_without_dozen`).

/// Loader variables that select or filter Vulkan drivers; any of them set means the user (or a recipe such as
/// `just wslg-soft`) already chose, so the app leaves the loader alone.
const LOADER_FILTERS: [&str; 4] = [
    "VK_LOADER_DRIVERS_DISABLE",
    "VK_LOADER_DRIVERS_SELECT",
    "VK_DRIVER_FILES",
    "VK_ICD_FILENAMES",
];

/// The loader filter the re-executed process gets.
pub const DOZEN_FILTER: &str = "*dzn*";

/// Whether to re-execute: only on WSL, and only while no loader filter is set.
pub fn should_reexec(on_wsl: bool, is_set: impl Fn(&str) -> bool) -> bool {
    on_wsl && !LOADER_FILTERS.iter().any(|key| is_set(key))
}

/// Re-executes the current binary without Dozen when [`should_reexec`] says so. Returns only when it did not
/// (not WSL, a filter is set, or the exec failed, which is logged and leaves Dozen loaded).
pub fn reexec_without_dozen() {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt as _;

        let on_wsl = std::env::var_os("WSL_DISTRO_NAME").is_some()
            || std::path::Path::new("/proc/sys/fs/binfmt_misc/WSLInterop").exists();
        if !should_reexec(on_wsl, |key| std::env::var_os(key).is_some()) {
            return;
        }
        let exe = match std::env::current_exe() {
            Ok(exe) => exe,
            Err(error) => return eprintln!("zookeepr-app: no current_exe, keeping Dozen: {error}"),
        };
        let mut args = std::env::args_os();
        let error = std::process::Command::new(exe)
            .arg0(args.next().unwrap_or_default())
            .args(args)
            .env("VK_LOADER_DRIVERS_DISABLE", DOZEN_FILTER)
            .exec();
        eprintln!("zookeepr-app: re-exec without Dozen failed, keeping it: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reexecs_only_on_wsl_without_a_loader_filter() {
        assert!(should_reexec(true, |_| false));
        assert!(!should_reexec(false, |_| false));
        for filter in LOADER_FILTERS {
            assert!(!should_reexec(true, |key| key == filter), "{filter} must win");
        }
        assert!(should_reexec(true, |key| key == "VK_LOADER_DEBUG"));
    }
}
