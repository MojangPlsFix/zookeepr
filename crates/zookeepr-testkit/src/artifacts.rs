//! Artefacts of a failing test (testing/E2E.md §2.11): an instance's daemon state, logs, transcripts and process
//! snapshot, copied out of `<h>` before it is removed.

use std::fs;
use std::path::Path;

use crate::instance::TestHome;

/// Whether a state-dir file is collected: the core's and the app's logs (the app's holds its bridges' stderr), the
/// JSON state with its backups and quarantined copies.
pub fn wanted_state_file(name: &str) -> bool {
    name.starts_with("core.log")
        || name.starts_with("app.log")
        || ["core.json", "workspace.json", "usage.json", "ui.json", "config.toml"]
            .iter()
            .any(|base| {
                name == *base
                    || name.starts_with(&format!("{base}.bak"))
                    || name.starts_with(&format!("{base}.corrupt-"))
            })
}

fn copy_dir(from: &Path, to: &Path, keep: &dyn Fn(&str) -> bool) {
    for entry in fs::read_dir(from).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            copy_dir(&path, &to.join(&name), keep);
        } else if entry.file_type().is_ok_and(|t| t.is_file()) && keep(&name) {
            let _ = fs::create_dir_all(to);
            let _ = fs::copy(&path, to.join(&name));
        }
    }
}

/// Copies what E2E.md §2.11 lists from `home` into `dest`; `snapshot` is the process listing taken at failure and
/// `leak` the leak-check result.
pub fn collect(home: &TestHome, dest: &Path, snapshot: Option<&str>, leak: Option<&str>) {
    collect_from(home.root(), home.state(), dest, snapshot, leak);
}

/// [`collect`] for the home `root` whose state dir is `state`.
/// Never panics: it runs from `Drop`, possibly while a test already panics.
pub fn collect_from(root: &Path, state: &Path, dest: &Path, snapshot: Option<&str>, leak: Option<&str>) {
    if let Err(err) = fs::create_dir_all(dest) {
        eprintln!(
            "zookeepr-testkit: no artefacts: cannot create {}: {err}",
            dest.display()
        );
        return;
    }
    for entry in fs::read_dir(state).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.file_type().is_ok_and(|t| t.is_file()) && wanted_state_file(&name) {
            let _ = fs::copy(entry.path(), dest.join(&name));
        }
    }
    copy_dir(&state.join("envs"), &dest.join("envs"), &|_| true);
    copy_dir(&root.join("artifacts"), dest, &|_| true);
    copy_dir(&root.join("test"), &dest.join("test"), &|n| {
        n.ends_with(".log") || n.ends_with(".jsonl") || n.ends_with(".toml") || n.ends_with(".json")
    });
    copy_dir(&root.join("fake"), &dest.join("fake"), &|n| {
        n.ends_with(".jsonl") || n.ends_with(".log")
    });
    let _ = fs::copy(root.join("fake.log"), dest.join("fake.log"));
    if let Some(snapshot) = snapshot {
        let _ = fs::write(dest.join("processes.txt"), snapshot);
    }
    let _ = fs::write(dest.join("leak-check.txt"), leak.unwrap_or("no leaked processes\n"));
    let _ = fs::write(dest.join("home.txt"), format!("{}\n", root.display()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collect_copies_the_listed_files_only() {
        let base = std::env::temp_dir().join(format!("zk-collect-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (root, dest) = (base.join("h"), base.join("out"));
        let state = root.join("state");
        let files = [
            "state/core.log",
            "state/core.lock",
            "state/envs/native.json",
            "state/envs/deep/x.json",
            "artifacts/cli.jsonl",
            "artifacts/wire-1.jsonl",
            "test/serve-1.log",
            "test/http-requests.jsonl",
            "test/bootstrap.toml",
            "test/clock.json",
            "test/block-1.pipe",
            "test/sh-1.out",
            "fake/1.cli.jsonl",
            "fake/x.log",
            "fake/plan.toml",
            "fake.log",
        ];
        for f in files {
            let path = root.join(f);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, f).unwrap();
        }
        fs::create_dir_all(state.join("core.json.d")).unwrap();
        collect_from(&root, &state, &dest, Some("PID …"), None);
        let mut got = Vec::new();
        fn walk(dir: &Path, root: &Path, got: &mut Vec<String>) {
            for e in fs::read_dir(dir).unwrap().flatten() {
                if e.file_type().unwrap().is_dir() {
                    walk(&e.path(), root, got);
                } else {
                    got.push(
                        e.path()
                            .strip_prefix(root)
                            .unwrap()
                            .display()
                            .to_string()
                            .replace('\\', "/"),
                    );
                }
            }
        }
        walk(&dest, &dest, &mut got);
        got.sort();
        assert_eq!(
            got,
            [
                "cli.jsonl",
                "core.log",
                "envs/deep/x.json",
                "envs/native.json",
                "fake.log",
                "fake/1.cli.jsonl",
                "fake/x.log",
                "home.txt",
                "leak-check.txt",
                "processes.txt",
                "test/bootstrap.toml",
                "test/clock.json",
                "test/http-requests.jsonl",
                "test/serve-1.log",
                "wire-1.jsonl",
            ]
        );
        assert_eq!(fs::read_to_string(dest.join("core.log")).unwrap(), "state/core.log");
        assert_eq!(
            fs::read_to_string(dest.join("leak-check.txt")).unwrap(),
            "no leaked processes\n"
        );
        assert_eq!(fs::read_to_string(dest.join("processes.txt")).unwrap(), "PID …");
        assert_eq!(
            fs::read_to_string(dest.join("home.txt")).unwrap(),
            format!("{}\n", root.display())
        );
        collect_from(&root, &state, &dest, None, Some("leaked processes: 1\n"));
        assert_eq!(
            fs::read_to_string(dest.join("leak-check.txt")).unwrap(),
            "leaked processes: 1\n"
        );
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn state_files_collected() {
        for name in [
            "core.log",
            "core.log.1",
            "app.log",
            "app.log.1",
            "core.json",
            "workspace.json",
            "workspace.json.bak",
            "workspace.json.corrupt-1765612300",
            "usage.json",
            "ui.json",
            "config.toml",
        ] {
            assert!(wanted_state_file(name), "{name}");
        }
        for name in [
            "core.lock",
            "spawn.lock",
            "app.lock",
            "workspace.json.tmp",
            "other.json",
        ] {
            assert!(!wanted_state_file(name), "{name}");
        }
    }
}
