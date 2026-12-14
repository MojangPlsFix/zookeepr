//! Windows only: puts the bundled ConPTY (`third_party/conpty/`, from `just fetch`) where a built `zookeepr.exe`
//! loads it from, `conpty\` beside the executable (`target/<profile>/conpty/`, M1.T6), and names that source dir
//! in `ZOOKEEPR_CONPTY_DEV_DIR` for debug builds whose executable has no `conpty\` beside it (test binaries, which
//! the build-dir layout puts in per-unit dirs). Releases get it from `ci/stage-win.ps1`. A file already equal is
//! not rewritten, so a process holding `conpty.dll` open never fails the build. Other targets do nothing.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

const FILES: [&str; 2] = ["conpty.dll", "x64/OpenConsole.exe"];

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let manifest = PathBuf::from(var("CARGO_MANIFEST_DIR"));
    let source = manifest
        .ancestors()
        .nth(2)
        .expect("crates/zookeepr sits two levels below the workspace")
        .join("third_party")
        .join("conpty");
    for file in FILES {
        let path = source.join(file);
        println!("cargo::rerun-if-changed={}", path.display());
        assert!(
            path.is_file(),
            "zookeepr: {} is missing: run `just fetch`",
            path.display()
        );
    }
    let out = PathBuf::from(var("OUT_DIR"));
    // OUT_DIR is `<target>/<profile>/build/zookeepr-<hash>/out`.
    let profile = out
        .ancestors()
        .find(|dir| dir.file_name().is_some_and(|name| name == "build"))
        .and_then(Path::parent)
        .expect("OUT_DIR lies under <target>/<profile>/build");
    for file in FILES {
        copy(&source.join(file), &profile.join("conpty").join(file));
    }
    println!("cargo::rustc-env=ZOOKEEPR_CONPTY_DEV_DIR={}", source.display());
}

fn copy(from: &Path, to: &Path) {
    let bytes = fs::read(from).unwrap_or_else(|e| panic!("zookeepr: cannot read {}: {e}", from.display()));
    if fs::read(to).is_ok_and(|old| old == bytes) {
        return;
    }
    if let Some(dir) = to.parent() {
        fs::create_dir_all(dir).unwrap_or_else(|e| panic!("zookeepr: cannot create {}: {e}", dir.display()));
    }
    fs::write(to, bytes).unwrap_or_else(|e| panic!("zookeepr: cannot write {}: {e}", to.display()));
}

fn var(key: &str) -> String {
    env::var(key).unwrap_or_else(|_| panic!("cargo did not set {key}"))
}
