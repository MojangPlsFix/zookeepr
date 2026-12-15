//! Real git repositories for FakeCore (TEST-PLAN §2.3, FIXTURES §2): a fixture project's main checkout, its linked
//! worktrees, and each worktree's `git = { dirty, ahead, behind }` as real commits and refs, so the core reads
//! every counter from `git` itself. One `git fast-import` writes every commit: per branch the shared first commit,
//! `ahead` local commits on `refs/heads/<branch>` and `behind` commits on its upstream `refs/remotes/origin/<branch>`
//! (the remote is configured but never fetched, D36); a dirty worktree has a modified tracked file. Git runs with no
//! user or system config and fixed commit dates, so the repositories are the same on every run, and with few
//! processes, so seeding stays inside the UI suite's time budget.

use std::{
    fmt::Write as _,
    io::Write as _,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use serde::Deserialize;

/// `git = { dirty, ahead, behind }` of a fixture worktree; absent means clean and even.
#[derive(Clone, Copy, Debug, Default, Deserialize)]
pub struct State {
    #[serde(default)]
    pub dirty: bool,
    #[serde(default)]
    pub ahead: u32,
    #[serde(default)]
    pub behind: u32,
}

/// One checkout to create: where, on which branch, in which state.
pub struct Checkout {
    pub path: PathBuf,
    pub branch: String,
    pub state: State,
}

/// The `git` command line of the fixtures: `HOME` is the fake home, no global or system config is read.
pub struct Git {
    home: PathBuf,
}

/// Every fixture commit's time: 2026-12-13 12:00 UTC (base-c3 `[clock] now` is 14:32 the same day).
const TIME: &str = "1797163200 +0000";
const AUTHOR: &str = "Nia Okafor <n.okafor@fastmail.com>";

/// A `data` command of a fast-import stream.
fn data(out: &mut String, text: &str) {
    let _ = write!(out, "data {}\n{text}\n", text.len());
}

/// A commit on `branch_ref` (on top of its tip in the stream) that writes `file` = `text`.
fn commit(out: &mut String, branch_ref: &str, file: &str, text: &str) {
    let _ = writeln!(out, "commit {branch_ref}\ncommitter {AUTHOR} {TIME}");
    data(out, text.trim_end());
    let _ = writeln!(out, "M 644 inline {file}");
    data(out, text);
}

impl Git {
    pub fn new(home: &Path) -> Git {
        Git { home: home.to_owned() }
    }

    fn command(&self, dir: &Path, args: &[&str]) -> Command {
        let mut command = Command::new("git");
        command
            .current_dir(dir)
            .args(args)
            .env("HOME", &self.home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null");
        command
    }

    fn run(&self, dir: &Path, args: &[&str]) {
        let out = self
            .command(dir, args)
            .output()
            .unwrap_or_else(|e| panic!("git {args:?} in {}: {e}", dir.display()));
        assert!(
            out.status.success(),
            "git {args:?} in {}: {}",
            dir.display(),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn fast_import(&self, dir: &Path, stream: &str) {
        let mut child = self
            .command(dir, &["fast-import", "--quiet"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap_or_else(|e| panic!("git fast-import in {}: {e}", dir.display()));
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(stream.as_bytes())
                .unwrap_or_else(|e| panic!("git fast-import stream: {e}"));
        }
        let status = child.wait().unwrap_or_else(|e| panic!("git fast-import: {e}"));
        assert!(status.success(), "git fast-import in {}: {status}", dir.display());
    }

    /// The repository of `main` (its working tree checked out) with the `linked` worktrees and every checkout's
    /// state; `origin` is the configured upstream's URL.
    pub fn repo(&self, origin: &Path, main: &Checkout, linked: &[Checkout]) {
        let dir = main.path.as_path();
        std::fs::create_dir_all(dir).unwrap_or_else(|e| panic!("create {}: {e}", dir.display()));
        self.run(dir, &["init", "-q", "-b", &main.branch]);

        let mut stream = String::new();
        let main_ref = format!("refs/heads/{}", main.branch);
        let _ = writeln!(stream, "commit {main_ref}\nmark :1\ncommitter {AUTHOR} {TIME}");
        data(&mut stream, "fixture");
        stream.push_str("M 644 inline README.md\n");
        data(&mut stream, "fixture\n");
        let mut config = format!(
            "[remote \"origin\"]\n\turl = {}\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n",
            origin.display()
        );
        for checkout in std::iter::once(main).chain(linked) {
            let branch = &checkout.branch;
            for (refname, count, file) in [
                (format!("refs/heads/{branch}"), checkout.state.ahead, "local.txt"),
                (
                    format!("refs/remotes/origin/{branch}"),
                    checkout.state.behind,
                    "upstream.txt",
                ),
            ] {
                let _ = writeln!(stream, "reset {refname}\nfrom :1");
                let mut text = String::new();
                for i in 0..count {
                    let _ = writeln!(text, "{branch} {i}");
                    commit(&mut stream, &refname, file, &text);
                }
            }
            let _ = write!(
                config,
                "[branch \"{branch}\"]\n\tremote = origin\n\tmerge = refs/heads/{branch}\n"
            );
        }
        self.fast_import(dir, &stream);
        let path = dir.join(".git/config");
        let text = std::fs::read_to_string(&path).unwrap_or_default() + &config;
        std::fs::write(&path, text).unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
        self.run(dir, &["reset", "-q", "--hard"]);
        for checkout in linked {
            let path = checkout.path.to_string_lossy().into_owned();
            self.run(dir, &["worktree", "add", "-q", &path, &checkout.branch]);
        }
        for checkout in std::iter::once(main).chain(linked) {
            if checkout.state.dirty {
                let readme = checkout.path.join("README.md");
                std::fs::write(&readme, "fixture\nwork in progress\n")
                    .unwrap_or_else(|e| panic!("write {}: {e}", readme.display()));
            }
        }
    }
}
