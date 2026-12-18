//! Windows: embeds `assets/icons/zookeepr.ico` (M5.B5) as resource 1 of `zookeepr-app.exe`: Explorer, the taskbar
//! and Alt-Tab show it, and GPUI's Windows platform loads resource 1 as its window class icon.

fn main() {
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=../../assets/icons/zookeepr.ico");
        embed_resource::compile_for("zookeepr-app.rc", ["zookeepr-app"], embed_resource::NONE)
            .manifest_required()
            .expect("embed the app icon");
    }
}
