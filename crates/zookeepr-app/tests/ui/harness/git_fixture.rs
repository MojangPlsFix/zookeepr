//! Real git repositories for FakeCore (TEST-PLAN §2.3, FIXTURES §2): a fixture project's main checkout, its linked
//! worktrees, and each worktree's `git = { dirty, ahead, behind }` as real commits and refs, so the core reads
//! every counter from `git` itself. One `git fast-import` writes every commit: per branch the shared first commit,
//! `ahead` local commits on `refs/heads/<branch>` and `behind` commits on its upstream `refs/remotes/origin/<branch>`
//! (the remote is configured but never fetched, D36); a dirty worktree has a modified tracked file. Git runs with no
//! user or system config and fixed commit dates, so the repositories are the same on every run, and with few
//! processes, so seeding stays inside the UI suite's time budget. The fixture's other `[[branch]]` refs (a local
//! branch nobody checked out, an `origin` branch) are dated `last_commit` exactly: the app's injected clock reads
//! `[clock] now` under the harness, so their ages read as in FIXTURES.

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
    /// A folder with the trees `main` (in the first commit, which every branch has), `branch` (a commit of this one),
    /// `staged` and `work` (in the index, and in the files alone), each over the one before. `gitignore` is the file
    /// with the dot; an empty `<file>.deleted` deletes the file.
    pub files: Option<PathBuf>,
}

/// Every file below `dir` with its path in it, in order.
fn tree(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut files = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return files;
    };
    for entry in entries {
        let path = entry.unwrap_or_else(|e| panic!("read {}: {e}", dir.display())).path();
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if path.is_dir() {
            files.extend(
                tree(&path)
                    .into_iter()
                    .map(|(below, file)| (format!("{name}/{below}"), file)),
            );
        } else {
            files.push((name.replace("gitignore", ".gitignore"), path));
        }
    }
    files.sort();
    files
}

fn write(path: &Path, bytes: &[u8]) {
    let dir = path.parent().unwrap_or(path);
    std::fs::create_dir_all(dir).unwrap_or_else(|e| panic!("create {}: {e}", dir.display()));
    std::fs::write(path, bytes).unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
}

/// Puts the tree `from` over the checkout `to`.
fn lay_over(from: &Path, to: &Path) {
    for (name, file) in tree(from) {
        match name.strip_suffix(".deleted") {
            Some(gone) => std::fs::remove_file(to.join(gone)).unwrap_or_else(|e| panic!("delete {gone}: {e}")),
            None => write(
                &to.join(name),
                &std::fs::read(&file).unwrap_or_else(|e| panic!("read {}: {e}", file.display())),
            ),
        }
    }
}

/// A fixture `[[branch]]` ref no checkout made: `name` is `origin/<b>` for a remote, else a local branch `behind`
/// its `origin` upstream; `last_commit` is its RFC 3339 tip date at `[clock] now`.
pub struct Ref {
    pub name: String,
    pub remote: bool,
    pub behind: u32,
    pub last_commit: Option<String>,
}

/// The `git` command line of the fixtures: `HOME` is the fake home, no global or system config is read.
pub struct Git {
    home: PathBuf,
}

/// Every fixture commit's time: 2026-12-13 12:00 UTC (base-c3 `[clock] now` is 14:32 the same day).
const TIME: &str = "1797163200 +0000";
const AUTHOR: &str = "Nia Okafor <n.okafor@fastmail.com>";

/// Unix seconds of a UTC RFC 3339 time (`2026-12-08T11:40:00+00:00`), the only form the fixtures use.
fn unix(time: &str) -> i64 {
    let utc = time
        .strip_suffix("+00:00")
        .or_else(|| time.strip_suffix('Z'))
        .unwrap_or_else(|| panic!("{time}: not UTC"));
    let field = |range: std::ops::Range<usize>| -> i64 {
        utc.get(range)
            .and_then(|f| f.parse().ok())
            .unwrap_or_else(|| panic!("{time}: not RFC 3339"))
    };
    let (y, m, d) = (field(0..4), field(5..7), field(8..10));
    // Days from 1970-01-01 to y-m-d (Howard Hinnant's days_from_civil).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    days * 86_400 + field(11..13) * 3_600 + field(14..16) * 60 + field(17..19)
}

/// The commit time of a ref dated `last_commit`: that date, exactly (the app's clock reads `[clock] now`).
fn aged(last_commit: Option<&str>) -> String {
    let Some(time) = last_commit else {
        return TIME.to_owned();
    };
    format!("{} +0000", unix(time))
}

/// A `data` command of a fast-import stream.
fn data(out: &mut String, text: &str) {
    let _ = write!(out, "data {}\n{text}\n", text.len());
}

/// A commit on `branch_ref` (on top of its tip in the stream) that writes `file` = `text`.
fn commit(out: &mut String, branch_ref: &str, file: &str, text: &str) {
    commit_at(out, branch_ref, file, text, TIME);
}

/// [`commit`] at `time` (`<unix> <offset>`).
fn commit_at(out: &mut String, branch_ref: &str, file: &str, text: &str, time: &str) {
    let _ = writeln!(out, "commit {branch_ref}\ncommitter {AUTHOR} {time}");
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
    /// state, and the `refs` no checkout made; `origin` is the configured upstream's URL.
    pub fn repo(&self, origin: &Path, main: &Checkout, linked: &[Checkout], refs: &[Ref]) {
        let dir = main.path.as_path();
        std::fs::create_dir_all(dir).unwrap_or_else(|e| panic!("create {}: {e}", dir.display()));
        self.run(dir, &["init", "-q", "-b", &main.branch]);

        let mut stream = String::new();
        let main_ref = format!("refs/heads/{}", main.branch);
        let _ = writeln!(stream, "commit {main_ref}\nmark :1\ncommitter {AUTHOR} {TIME}");
        data(&mut stream, "fixture");
        stream.push_str("M 644 inline README.md\n");
        data(&mut stream, "fixture\n");
        for files in std::iter::once(main).chain(linked).filter_map(|c| c.files.as_ref()) {
            for (name, file) in tree(&files.join("main")) {
                let text = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("read {}: {e}", file.display()));
                let _ = writeln!(stream, "M 644 inline {name}");
                data(&mut stream, &text.replace("\r\n", "\n"));
            }
        }
        // A config value escapes `\`: a Windows path is written with `/`, which git takes as well.
        let mut config = format!(
            "[remote \"origin\"]\n\turl = {}\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n",
            origin.display().to_string().replace('\\', "/")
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
        let made: Vec<String> = std::iter::once(main)
            .chain(linked)
            .map(|c| format!("origin/{}", c.branch))
            .collect();
        for r in refs.iter().filter(|r| !made.contains(&r.name)) {
            let time = aged(r.last_commit.as_deref());
            let tip = match r.name.strip_prefix("origin/").filter(|_| r.remote) {
                Some(branch) => format!("refs/remotes/origin/{branch}"),
                None => format!("refs/heads/{}", r.name),
            };
            let _ = writeln!(stream, "reset {tip}\nfrom :1");
            commit_at(&mut stream, &tip, "branch.txt", &format!("{}\n", r.name), &time);
            if !r.remote {
                let upstream = format!("refs/remotes/origin/{}", r.name);
                // The upstream starts at the local tip, so the branch is `behind` only.
                let _ = writeln!(stream, "reset {upstream}\nfrom {tip}");
                let mut text = String::new();
                for i in 0..r.behind {
                    let _ = writeln!(text, "{} {i}", r.name);
                    commit_at(&mut stream, &upstream, "upstream.txt", &text, &time);
                }
                let _ = write!(
                    config,
                    "[branch \"{0}\"]\n\tremote = origin\n\tmerge = refs/heads/{0}\n",
                    r.name
                );
            }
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
            if let Some(files) = &checkout.files {
                let dir = checkout.path.as_path();
                let of = ["-c", "user.name=Nia Okafor", "-c", "user.email=n.okafor@fastmail.com"];
                lay_over(&files.join("branch"), dir);
                self.run(dir, &["add", "-A"]);
                self.run(dir, &[&of[..], &["commit", "-q", "-m", "Promo codes"]].concat());
                lay_over(&files.join("staged"), dir);
                self.run(dir, &["add", "-A"]);
                lay_over(&files.join("work"), dir);
                // What git ignores.
                write(&dir.join("node_modules/react/index.js"), b"");
                write(&dir.join(".env"), b"PORT=3000\n");
            }
        }
    }
}
