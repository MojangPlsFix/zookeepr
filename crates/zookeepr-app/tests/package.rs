//! The program for distros and servers is found from each release archive's own layout (AC-SSH-72): the entries are the ones
//! `just dist` checks its archives against, on both systems, whatever this one is.

use std::path::Path;
use std::process::Command;

use zookeepr_app::wsl_deploy::bundled_core_of;

/// What the archive for `platform` holds.
fn entries(platform: &str) -> Vec<String> {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ci/dist-manifest.py");
    let python = if cfg!(windows) { "python" } else { "python3" };
    let out = Command::new(python)
        .arg(script)
        .args(["--expect", platform])
        .output()
        .expect("run python");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8(out.stdout).expect("UTF-8");
    text.lines().map(str::to_owned).collect()
}

#[test]
fn each_package_has_the_program_the_app_looks_for() {
    for (platform, app, program) in [
        ("linux", "bin/zookeepr-app", "bin/zookeepr"),
        ("windows", "zookeepr-app.exe", "linux/zookeepr"),
    ] {
        let root = std::env::temp_dir().join(format!("zk-package-{platform}-{}", std::process::id()));
        let entries = entries(platform);
        for entry in &entries {
            let file = root.join(entry);
            std::fs::create_dir_all(file.parent().expect("a folder")).expect("create the folder");
            std::fs::write(file, entry).expect("write the entry");
        }
        assert!(entries.iter().any(|entry| entry == app), "{entries:?}");
        let found = bundled_core_of(platform == "windows", Some(&root.join(app)));
        let text = std::fs::read_to_string(&found);
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(text.ok().as_deref(), Some(program), "{platform}: {}", found.display());
    }
}
