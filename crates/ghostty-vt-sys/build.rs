//! Links libghostty-vt 1.1.0 statically (D16, PLAN §libghostty-vt binding and build).
//!
//! The bindings are committed (`src/bindings_linux.rs`, regenerated with `just bindgen`), so this script needs
//! neither libclang nor bindgen, and it never touches the network.
//!
//! Linux: links `target/ghostty-vt/<zig-target>/lib/libghostty-vt.a` when `just vt-lib <zig-target>` already built
//! it; otherwise runs the same offline `zig build` (`--system` deps from `third_party/`) into `OUT_DIR`. Only the
//! static archive is ever linked.
//!
//! Windows (MSVC, spike S2 / D16 DLL mode): links the import lib `lib/ghostty-vt.lib` from the official prebuilt
//! zip `third_party/ghostty-vt-<v>-x86_64-windows-gnu/` (`just fetch`) and copies `bin/ghostty-vt.dll` into the
//! profile directory (`target/<profile>/`) and its `deps/` and `examples/`, so built exes, tests and examples find
//! it beside them. `GHOSTTY_VT_WIN_DIR` points at an unpacked zip elsewhere (scratch copies of the tree).
//!
//! Other targets link nothing and the crate exposes no bindings.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

const GHOSTTY_VT_VERSION: &str = "1.1.0";

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-env-changed=ZIG");
    println!("cargo::rerun-if-env-changed=GHOSTTY_VT_LIB_DIR");
    println!("cargo::rerun-if-env-changed=GHOSTTY_VT_WIN_DIR");
    match var("CARGO_CFG_TARGET_OS").as_str() {
        "linux" => link_linux(),
        "windows" => link_windows(),
        _ => {}
    }
}

fn link_windows() {
    let abi = var("CARGO_CFG_TARGET_ENV");
    let arch = var("CARGO_CFG_TARGET_ARCH");
    assert!(
        abi == "msvc" && arch == "x86_64",
        "ghostty-vt-sys: unsupported Windows target {arch}-{abi} (x86_64-pc-windows-msvc only)"
    );
    let zip_dir = match env::var("GHOSTTY_VT_WIN_DIR") {
        Ok(dir) => PathBuf::from(dir),
        Err(_) => PathBuf::from(var("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .expect("crates/ghostty-vt-sys sits two levels below the workspace")
            .join(format!(
                "third_party/ghostty-vt-{GHOSTTY_VT_VERSION}-x86_64-windows-gnu"
            )),
    };
    let lib_dir = zip_dir.join("lib");
    let dll = zip_dir.join("bin").join("ghostty-vt.dll");
    if !lib_dir.join("ghostty-vt.lib").is_file() || !dll.is_file() {
        panic!(
            "ghostty-vt-sys: {} has no lib\\ghostty-vt.lib and bin\\ghostty-vt.dll: run `just fetch`",
            zip_dir.display()
        );
    }
    println!("cargo::rerun-if-changed={}", dll.display());
    println!("cargo::rustc-link-search=native={}", lib_dir.display());
    println!("cargo::rustc-link-lib=dylib=ghostty-vt");

    // OUT_DIR is `<target>/<profile>/build/ghostty-vt-sys-<hash>/out`.
    let out = PathBuf::from(var("OUT_DIR"));
    let profile_dir = out
        .ancestors()
        .nth(3)
        .expect("OUT_DIR sits three levels below the profile directory");
    for dir in [
        profile_dir.to_path_buf(),
        profile_dir.join("deps"),
        profile_dir.join("examples"),
    ] {
        std::fs::create_dir_all(&dir)
            .and_then(|()| std::fs::copy(&dll, dir.join("ghostty-vt.dll")))
            .unwrap_or_else(|e| {
                panic!(
                    "ghostty-vt-sys: cannot stage ghostty-vt.dll into {}: {e}",
                    dir.display()
                )
            });
    }
}

fn var(key: &str) -> String {
    env::var(key).unwrap_or_else(|_| panic!("cargo did not set {key}"))
}

fn link_linux() {
    let arch = var("CARGO_CFG_TARGET_ARCH");
    let abi = var("CARGO_CFG_TARGET_ENV");
    assert!(
        abi == "gnu" || abi == "musl",
        "ghostty-vt-sys: unsupported Linux target env `{abi}` (gnu or musl)"
    );
    let zig_target = format!("{arch}-linux-{abi}");
    // Scratch copies of the tree (cargo-mutants) carry no `third_party/` or `target/`: they point here instead.
    if let Ok(dir) = env::var("GHOSTTY_VT_LIB_DIR") {
        let dir = PathBuf::from(dir).join(&zig_target).join("lib");
        assert!(
            dir.join("libghostty-vt.a").is_file(),
            "GHOSTTY_VT_LIB_DIR: {} has no libghostty-vt.a",
            dir.display()
        );
        println!("cargo::rustc-link-search=native={}", dir.display());
        println!("cargo::rustc-link-lib=static=ghostty-vt");
        return;
    }
    let manifest_dir = PathBuf::from(var("CARGO_MANIFEST_DIR"));
    let root = manifest_dir
        .ancestors()
        .nth(2)
        .expect("crates/ghostty-vt-sys sits two levels below the workspace");

    let prebuilt = root.join("target/ghostty-vt").join(&zig_target).join("lib");
    let lib_dir = if prebuilt.join("libghostty-vt.a").is_file() {
        println!("cargo::rerun-if-changed={}", prebuilt.join("libghostty-vt.a").display());
        prebuilt
    } else {
        zig_build(root, &zig_target)
    };
    println!("cargo::rustc-link-search=native={}", lib_dir.display());
    println!("cargo::rustc-link-lib=static=ghostty-vt");
}

/// `zig build -Demit-lib-vt -Doptimize=ReleaseFast -Dcpu=baseline` for `zig_target` into `OUT_DIR`, offline.
fn zig_build(root: &Path, zig_target: &str) -> PathBuf {
    let src = root.join(format!("third_party/libghostty-vt-{GHOSTTY_VT_VERSION}"));
    let deps = root.join(format!("third_party/libghostty-vt-{GHOSTTY_VT_VERSION}-deps"));
    if !src.join("LIB_VERSION").is_file() || !deps.is_dir() {
        panic!(
            "ghostty-vt-sys: {} and {} are missing: run `just fetch`",
            src.display(),
            deps.display()
        );
    }
    println!("cargo::rerun-if-changed={}", src.join("LIB_VERSION").display());

    let out = PathBuf::from(var("OUT_DIR"));
    let prefix = out.join("ghostty-vt");
    let zig = env::var("ZIG").unwrap_or_else(|_| "zig".to_owned());
    let status = Command::new(&zig)
        .current_dir(&src)
        // A global cache only this build fills: Zig 0.17's `--system` mode crashes on stray archives in a
        // shared one (PACKAGING-LIBGHOSTTY.md), and nothing outside OUT_DIR is written.
        .env("ZIG_GLOBAL_CACHE_DIR", out.join("zig-global-cache"))
        .arg("build")
        .arg("--prefix")
        .arg(&prefix)
        .arg("--cache-dir")
        .arg(out.join("zig-cache"))
        .arg("--system")
        .arg(&deps)
        .args(["-Demit-lib-vt", "-Doptimize=ReleaseFast", "-Dcpu=baseline"])
        .arg(format!("-Dtarget={zig_target}"))
        .status()
        .unwrap_or_else(|e| {
            panic!(
                "ghostty-vt-sys: cannot run `{zig}` ({e}): install the pinned Zig (PLAN §Dev setup), set ZIG, \
                 or prebuild with `just vt-lib {zig_target}`"
            )
        });
    assert!(
        status.success(),
        "ghostty-vt-sys: `{zig} build` for {zig_target} failed ({status})"
    );
    let lib_dir = prefix.join("lib");
    assert!(
        lib_dir.join("libghostty-vt.a").is_file(),
        "ghostty-vt-sys: `{zig} build` produced no {}",
        lib_dir.join("libghostty-vt.a").display()
    );
    lib_dir
}
