//! Windows: embeds `assets/icons/zookeepr.ico` (M5.B5) as resource 1 of `zookeepr-app.exe`: Explorer, the taskbar
//! and Alt-Tab show it, and GPUI's Windows platform loads resource 1 as its window class icon. A test build
//! (`just build-win` sets `ZOOKEEPR_DEV_ICON`) gets the inverted icon instead (AC-TRAY-27).

fn main() {
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=zookeepr-app.rc");
        println!("cargo:rerun-if-changed=../../assets/icons/zookeepr.ico");
        println!("cargo:rerun-if-changed=../../assets/icons/zookeepr-dev.ico");
        println!("cargo:rerun-if-env-changed=ZOOKEEPR_DEV_ICON");
        let dev = std::env::var_os("ZOOKEEPR_DEV_ICON").is_some_and(|v| !v.is_empty());
        let macros: &[&str] = if dev { &["DEV_ICON"] } else { &[] };
        embed_resource::compile_for("zookeepr-app.rc", ["zookeepr-app"], macros)
            .manifest_required()
            .expect("embed the app icon");
    }
}
