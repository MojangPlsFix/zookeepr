#![cfg(any(target_os = "linux", target_os = "freebsd"))]
mod linux;

pub use linux::{current_platform, linux_platform};
// zookeepr patch: asked before a notification window is opened.
#[cfg(feature = "wayland")]
pub use linux::has_layer_shell;
