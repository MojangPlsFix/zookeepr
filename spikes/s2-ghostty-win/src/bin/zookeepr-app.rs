//! GUI-subsystem stand-in for `zookeepr-app.exe` (D13).
#![windows_subsystem = "windows"]
fn main() {
    s2_ghostty_win::main_for("zookeepr-app.exe")
}
