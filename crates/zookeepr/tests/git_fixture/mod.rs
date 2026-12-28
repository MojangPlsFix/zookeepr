//! The `repo` fixture of projects-git.md §Conventions for the git suites (M2.G6): a bare `origin.git` with `main`
//! (2 commits) and `origin/HEAD → main`, cloned to `<base>/src/app`, with git's user config isolated
//! (`GIT_CONFIG_GLOBAL=<base>/gitconfig`, `GIT_CONFIG_NOSYSTEM=1`) for every git the test runs. Helpers: plain-git
//! linked worktrees, `tree_digest`, and the daemon side's `git-shim.log` views.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

/// Builds the instance and starts its daemon directly under the harness, so no autostart has to break away
/// from the test's job (a Windows test runner's job may forbid it).
pub fn serve(builder: zookeepr_testkit::InstanceBuilder) -> zookeepr_testkit::Instance {
    let inst = builder.build();
    inst.start_daemon_direct();
    inst
}

/// A temp tree owned by one test.
pub struct Repo {
    pub base: PathBuf,
    /// `<base>/src/app`, the main checkout.
    pub root: PathBuf,
}

/// `path` as UTF-8.
pub fn s(path: &Path) -> String {
    path.to_str().expect("UTF-8 path").to_owned()
}

/// Runs `cmd` to completion. Its pid is the kit's own meanwhile, so the orphan reaper of a parallel test never
/// reaps it (which would fail the wait with `ECHILD`).
pub fn output(cmd: &mut Command) -> std::process::Output {
    let child = zookeepr_testkit::procs::spawn_owned(
        cmd.stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped()),
    )
    .expect("spawn");
    let pid = child.id();
    let out = child.wait_with_output().expect("wait");
    zookeepr_testkit::procs::disown(pid);
    out
}

/// git with the isolated config in `dir`, not yet run.
pub fn git_command(base: &Path, dir: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", base.join("gitconfig"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("LC_ALL", "C");
    cmd
}

/// Runs git with the isolated config in `dir`; returns stdout.
pub fn git(base: &Path, dir: &Path, args: &[&str]) -> String {
    let out = output(&mut git_command(base, dir, args));
    assert!(
        out.status.success(),
        "git {args:?} in {}: {}",
        dir.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("UTF-8 git output")
}

impl Repo {
    /// The fixture under `base` (created; must be new), the clone at `<base>/<rel>` (`src/app` by default).
    pub fn at(base: &Path, rel: &str) -> Repo {
        fs::create_dir_all(base).expect("create base");
        fs::write(
            base.join("gitconfig"),
            "[user]\n\tname = zk\n\temail = zk@example.invalid\n[init]\n\tdefaultBranch = main\n[core]\n\tautocrlf = false\n\tlongpaths = true\n[commit]\n\tgpgsign = false\n",
        )
        .expect("write gitconfig");
        git(base, base, &["init", "-q", "--bare", "origin.git"]);
        let seed = base.join("seed");
        fs::create_dir_all(&seed).expect("seed dir");
        git(base, &seed, &["init", "-q"]);
        for n in 1..=2 {
            fs::write(seed.join("f.txt"), format!("{n}\n")).expect("write f.txt");
            git(base, &seed, &["add", "f.txt"]);
            git(base, &seed, &["commit", "-q", "-m", &format!("c{n}")]);
        }
        git(base, &seed, &["push", "-q", "../origin.git", "main"]);
        let root = base.join(rel);
        fs::create_dir_all(root.parent().expect("parent")).expect("clone parent");
        git(base, base, &["clone", "-q", "origin.git", &s(&root)]);
        fs::remove_dir_all(&seed).expect("remove seed");
        Repo {
            base: base.to_owned(),
            root,
        }
    }

    pub fn new(base: &Path) -> Repo {
        Repo::at(base, &Path::new("src").join("app").to_string_lossy())
    }

    /// git in `dir` with this fixture's config.
    pub fn git(&self, dir: &Path, args: &[&str]) -> String {
        git(&self.base, dir, args)
    }

    /// `git worktree add -b <branch> <path>` run by the test, not by zookeepr.
    pub fn linked(&self, path: &Path, branch: &str) {
        self.git(&self.root, &["worktree", "add", "-q", "-b", branch, &s(path)]);
    }

    /// A commit on `dir`'s branch.
    pub fn commit(&self, dir: &Path, file: &str) {
        fs::write(dir.join(file), file).expect("write file");
        self.git(dir, &["add", file]);
        self.git(dir, &["commit", "-q", "-m", file]);
    }
}

/// SHA-256-free stand-in for `tree_digest`: the sorted relative paths, permissions and contents of every file under
/// `path` (`.git` included), compared byte for byte.
pub fn tree_digest(path: &Path) -> BTreeMap<String, (bool, Vec<u8>)> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, (bool, Vec<u8>)>) {
        let mut entries: Vec<_> = fs::read_dir(dir).expect("read dir").flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let path = entry.path();
            let meta = fs::symlink_metadata(&path).expect("metadata");
            let rel = path
                .strip_prefix(root)
                .expect("under root")
                .to_string_lossy()
                .into_owned();
            if meta.is_dir() {
                out.insert(format!("{rel}/"), (meta.permissions().readonly(), Vec::new()));
                walk(root, &path, out);
            } else {
                let bytes = if meta.is_file() {
                    fs::read(&path).expect("read file")
                } else {
                    Vec::new()
                };
                out.insert(rel, (meta.permissions().readonly(), bytes));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(path, path, &mut out);
    out
}

/// The git subcommand of a shim line: the first argument after the global options (`-c k=v`, `-C dir`,
/// `--no-optional-locks`).
pub fn subcommand(line: &Value) -> String {
    let argv: Vec<&str> = line["argv"]
        .as_array()
        .expect("argv")
        .iter()
        .skip(1)
        .map(|a| a.as_str().expect("argv text"))
        .collect();
    let mut i = 0;
    while i < argv.len() {
        match argv[i] {
            "-c" | "-C" => i += 2,
            "--no-optional-locks" | "--literal-pathspecs" => i += 1,
            sub => return sub.to_owned(),
        }
    }
    String::new()
}

/// Whether a shim line ran in `dir` or below it (its `-C` argument, else its cwd).
pub fn touches(line: &Value, dir: &Path) -> bool {
    let argv: Vec<&str> = line["argv"]
        .as_array()
        .expect("argv")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let at = argv
        .windows(2)
        .find(|w| w[0] == "-C")
        .map_or_else(|| line["cwd"].as_str().unwrap_or_default(), |w| w[1]);
    Path::new(at).starts_with(dir)
}
