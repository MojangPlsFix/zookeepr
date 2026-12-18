//! The Windows harness lookup on a real file system (D52): a link into the real home is seen through, so an
//! isolated instance never runs what lies there, even behind an allowed npm shim.

use std::fs;
use std::path::{Path, PathBuf};

use super::*;
use crate::agent::launch::Resolved;

/// A scratch directory, removed on drop (a junction inside is removed as itself, never followed).
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir(self.0.join("npm").join("node_modules").join("x"));
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn junction(link: &Path, target: &Path) {
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .unwrap();
    assert!(made.status.success(), "mklink /J: {made:?}");
}

#[test]
fn a_shim_entry_through_a_junction_into_the_home_is_never_run() {
    let root = Scratch(std::env::temp_dir().join(format!("zk-agent-fence-{}", std::process::id())));
    let _ = fs::remove_dir_all(&root.0);
    let (home, npm) = (root.0.join("home"), root.0.join("npm"));
    fs::create_dir_all(home.join("pkg")).unwrap();
    fs::create_dir_all(npm.join("node_modules")).unwrap();
    fs::write(home.join("pkg").join("cli.js"), "").unwrap();
    junction(&npm.join("node_modules").join("x"), &home.join("pkg"));
    fs::write(
        npm.join("claude.cmd"),
        "@echo off\r\n\"%dp0%\\node_modules\\x\\cli.js\" %*\r\n",
    )
    .unwrap();
    fs::write(npm.join("node.exe"), "").unwrap();
    let path = npm.to_str().unwrap();
    let read = |file: &str| fs::read_to_string(file).ok();
    let find = |fence: &Fence| launch::windows_find("claude", path, ".EXE;.CMD", &|file| access(fence, file), &read);

    let fenced = Fence::new(fs::canonicalize(&home).unwrap(), None);
    let entry = npm.join(r"node_modules\x\cli.js");
    assert_eq!(access(&fenced, entry.to_str().unwrap()), Access::Forbidden);
    assert_eq!(find(&fenced), None, "the shim would run the entry in the home");
    assert_eq!(find(&Fence::Shut), None);
    assert_eq!(
        find(&Fence::Open),
        Some(Resolved::Node {
            node: format!(r"{path}\node.exe"),
            entry: format!(r"{path}\node_modules\x\cli.js"),
        })
    );
}
