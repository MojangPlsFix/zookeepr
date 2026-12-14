//! Links the prebuilt `libghostty-vt.a` from `just vt-lib <zig-target>` (target/ghostty-vt/<zig-target>/lib).

use std::path::PathBuf;

fn main() {
    let target = std::env::var("TARGET").expect("TARGET");
    let zig_target = match target.as_str() {
        "x86_64-unknown-linux-gnu" => "x86_64-linux-gnu",
        "x86_64-unknown-linux-musl" => "x86_64-linux-musl",
        other => panic!("s1-ghostty only covers x86_64 Linux gnu/musl, not {other}"),
    };
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let lib_dir = root.join("../../target/ghostty-vt").join(zig_target).join("lib");
    let archive = lib_dir.join("libghostty-vt.a");
    assert!(archive.is_file(), "{} is missing: run `just vt-lib {zig_target}`", archive.display());
    println!("cargo::rerun-if-changed={}", archive.display());
    println!("cargo::rustc-link-search=native={}", lib_dir.display());
    println!("cargo::rustc-link-lib=static=ghostty-vt");
}
