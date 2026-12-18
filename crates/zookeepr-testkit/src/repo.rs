//! `Repo`, the git fixture builder (testing/E2E.md §2.3; the `repo` fixture of projects-git.md §Conventions,
//! generalised):
//!
//! ```ignore
//! let inst = j.instance(|b| b.git_fixture());
//! let repo = Repo::builder(&inst)
//!     .origin("app", |o| o.commits("main", 2).branch("hotfix/login-fix", 1)) // bare <h>/src/origin/app.git
//!     .clone("app")                                                         // <h>/src/app
//!     .local_branch("feat/local", "main", 1)                                // only in the clones
//!     .linked_elsewhere("feat/y", "elsewhere/y")                            // plain `git worktree add`
//!     .build();
//! ```
//!
//! - **Isolation.** Every git of the test runs with `GIT_CONFIG_GLOBAL=<h>/gitconfig` (identity, `main` as the
//!   default branch, no autocrlf, no signing) and `GIT_CONFIG_NOSYSTEM=1`, none of the test process's `GIT_*`
//!   variables, `LC_ALL=C` and no optional locks. The daemon's git gets the same through
//!   [`GitFixture::git_fixture`]: its `git` is `git-shim`, which points `GIT_CONFIG_GLOBAL` at `<h>/gitconfig`
//!   (a bootstrap entry cannot name `<h>` before it exists).
//! - **Stable SHAs.** Fixture commits are written by `git fast-import` with a fixed identity and dates, test-side
//!   commits with fixed `GIT_AUTHOR_DATE`/`GIT_COMMITTER_DATE`, so commit SHAs and ages are the same on every run.
//! - **Speed.** The origin and its clone are built once per test process and spec ([`template`]), then copied
//!   per test; only the clone's `remote.origin.url` names a path, and it is rewritten in the copy.
//! - **Git version.** The fixture records the `git --version` that built it ([`Repo::git_version`], and on the
//!   journey's timeline).

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{LazyLock, Mutex};
use std::{fmt, fs};

use serde_json::json;

use crate::instance::{InstanceBuilder, TestHome};
use crate::{Must, fnv64, journey, procs, workspace_target};

/// `<h>/gitconfig`: the isolated global git config of the test and (through `git-shim`) of the daemon.
pub const GITCONFIG: &str = "gitconfig";
/// The bootstrap entry that makes `git-shim` point the daemon's git at `<h>/<GITCONFIG>`.
pub const SHIM_GIT_CONFIG: &str = "SHIM_GIT_CONFIG";
/// The fixture identity.
pub const NAME: &str = "N. Okafor";
pub const EMAIL: &str = "n.okafor@fastmail.com";
/// The first fixture commit's time: 2026-12-13 12:00 UTC (seconds); later ones follow a minute apart.
pub const EPOCH: u64 = 1_797_163_200;
/// The time of every commit the test itself makes ([`Repo::commit`]).
pub const TEST_COMMIT_TIME: u64 = EPOCH + 86_400;

/// The isolated global config.
pub const CONFIG: &str = "[user]\n\tname = N. Okafor\n\temail = n.okafor@fastmail.com\n[init]\n\tdefaultBranch = main\n\
[core]\n\tautocrlf = false\n\tlongpaths = true\n[commit]\n\tgpgsign = false\n[advice]\n\tdetachedHead = false\n";

/// The template clone's origin URL, replaced by the copy's own origin.
const TEMPLATE_URL: &str = "zk-template-origin";

/// The daemon side of the fixture's isolation.
pub trait GitFixture {
    /// The daemon's git is `git-shim` ([`InstanceBuilder::git_shim`]) with `GIT_CONFIG_NOSYSTEM=1` and
    /// `GIT_CONFIG_GLOBAL=<h>/gitconfig`. [`Repo::builder`] requires it.
    fn git_fixture(self) -> Self;
}

impl GitFixture for InstanceBuilder {
    fn git_fixture(self) -> Self {
        self.git_shim()
            .bootstrap_env("GIT_CONFIG_NOSYSTEM", "1")
            .bootstrap_env(SHIM_GIT_CONFIG, GITCONFIG)
    }
}

/// The branches of the bare origin: `(branch, from, commits)`; the first has no `from` and is the default.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Origin {
    lines: Vec<(String, Option<String>, u32)>,
}

impl Origin {
    /// `n` commits on `branch`. The first branch named is the default (`origin/HEAD`); a later one starts at the
    /// default branch's tip, like [`Origin::branch`].
    pub fn commits(mut self, branch: &str, n: u32) -> Self {
        let from = self.lines.first().map(|(b, _, _)| b.clone());
        self.lines.push((branch.to_owned(), from, n));
        self
    }

    /// `branch` off the default branch's tip with `n` commits of its own.
    #[track_caller]
    pub fn branch(self, branch: &str, n: u32) -> Self {
        assert!(
            !self.lines.is_empty(),
            "Origin::branch {branch}: name the default branch first (commits)"
        );
        self.commits(branch, n)
    }

    fn default_branch(&self) -> Option<&str> {
        self.lines.first().map(|(b, _, _)| b.as_str())
    }
}

/// How the fixture is set up; [`RepoBuilder::build`] makes it.
pub struct RepoBuilder {
    home: TestHome,
    name: Option<String>,
    origin: Origin,
    clones: Vec<String>,
    local: Vec<(String, String, u32)>,
    linked: Vec<(String, String)>,
}

impl RepoBuilder {
    /// The bare origin `<h>/src/origin/<name>.git` with the branches `f` declares.
    pub fn origin(mut self, name: &str, f: impl FnOnce(Origin) -> Origin) -> Self {
        self.name = Some(name.to_owned());
        self.origin = f(Origin::default());
        self
    }

    /// A clone at `<h>/src/<rel>`; the first one is [`Repo::root`].
    pub fn clone(mut self, rel: &str) -> Self {
        self.clones.push(rel.to_owned());
        self
    }

    /// A local branch of every clone, `n` commits on top of the local `from`, never pushed.
    pub fn local_branch(mut self, branch: &str, from: &str, n: u32) -> Self {
        self.local.push((branch.to_owned(), from.to_owned(), n));
        self
    }

    /// `branch` checked out by a plain `git worktree add <h>/<rel>` of the first clone, outside
    /// `<repo>.worktrees/` (created from `HEAD` unless the branch exists locally or on the origin).
    pub fn linked_elsewhere(mut self, branch: &str, rel: &str) -> Self {
        self.linked.push((branch.to_owned(), rel.to_owned()));
        self
    }

    /// Copies the template into `<h>/src/` and adds the linked worktrees.
    #[track_caller]
    pub fn build(self) -> Repo {
        let name = self.name.must("Repo::builder needs .origin(name, …)");
        let default = self
            .origin
            .default_branch()
            .must("the origin needs a default branch")
            .to_owned();
        assert!(!self.clones.is_empty(), "Repo::builder needs at least one .clone(…)");
        let home = self.home;
        let config = home.path(GITCONFIG);
        fs::write(&config, CONFIG).must("write <h>/gitconfig");
        let tpl = template(&self.origin, &self.local);
        let src = home.path("src");
        let origin = src.join("origin").join(format!("{name}.git"));
        copy_tree(&tpl.join("origin.git"), &origin);
        let url = slashed(&origin);
        let mut clones = Vec::new();
        for rel in &self.clones {
            let dir = src.join(rel);
            copy_tree(&tpl.join("clone"), &dir);
            let path = dir.join(".git").join("config");
            let text = fs::read_to_string(&path).must("read the clone's config");
            let fixed = text.replace(&format!("url = {TEMPLATE_URL}"), &format!("url = {url}"));
            assert_ne!(fixed, text, "the template clone names its origin");
            fs::write(&path, fixed).must("write the clone's config");
            clones.push(dir);
        }
        let repo = Repo {
            ceiling: home.base().parent().must("the roots' parent").to_owned(),
            home,
            config,
            origin,
            root: clones[0].clone(),
            clones,
            default_branch: default,
            git_version: git_version().to_owned(),
            upstream: AtomicU32::new(0),
        };
        for (branch, rel) in &self.linked {
            repo.linked(branch, &repo.home.path(rel));
        }
        journey::record(
            "repo",
            json!({"git": repo.git_version, "origin": repo.origin, "clones": repo.clones}),
        );
        repo
    }
}

/// The dirt [`Repo::make_dirty`] writes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Dirty {
    pub staged: u32,
    pub unstaged: u32,
    pub untracked: u32,
    pub conflicted: u32,
}

/// One fixture: a bare origin, its clones and what the test does with git.
pub struct Repo {
    home: TestHome,
    config: PathBuf,
    ceiling: PathBuf,
    /// `<h>/src/origin/<name>.git`.
    pub origin: PathBuf,
    /// The first clone, the main checkout.
    pub root: PathBuf,
    /// Every clone, [`Repo::root`] first.
    pub clones: Vec<PathBuf>,
    pub default_branch: String,
    /// `git --version` of the git that built the fixture.
    pub git_version: String,
    upstream: AtomicU32,
}

impl Repo {
    /// The builder over `home`, which must have been built with [`GitFixture::git_fixture`]: the daemon's git
    /// goes through `git-shim` with the isolated config, or the fixture fails here.
    #[track_caller]
    pub fn builder(home: &TestHome) -> RepoBuilder {
        assert_routed_through_shim(home);
        RepoBuilder {
            home: home.clone(),
            name: None,
            origin: Origin::default(),
            clones: Vec::new(),
            local: Vec::new(),
            linked: Vec::new(),
        }
    }

    /// `<h>/gitconfig`.
    pub fn gitconfig(&self) -> &Path {
        &self.config
    }

    /// `git -C dir args…` with the isolated config, not yet run.
    pub fn command(&self, dir: &Path, args: &[&str]) -> Command {
        let mut cmd = git_command(&self.config, &self.ceiling);
        cmd.arg("-C").arg(dir).args(args);
        cmd
    }

    /// Runs git in `dir`; its output, whatever the exit.
    pub fn try_git(&self, dir: &Path, args: &[&str]) -> Output {
        run(&mut self.command(dir, args), None)
    }

    /// Runs git in `dir`, which must succeed; its stdout.
    #[track_caller]
    pub fn git(&self, dir: &Path, args: &[&str]) -> String {
        stdout(&self.try_git(dir, args), args, dir)
    }

    /// `git worktree add` of `branch` at `path`, run by the test (zookeepr does not know it): the local branch,
    /// else the origin's (a tracking branch), else a new branch from `HEAD`.
    #[track_caller]
    pub fn linked(&self, branch: &str, path: &Path) {
        let p = path.to_str().must("UTF-8 path");
        if self.has_ref(&format!("refs/heads/{branch}")) || self.has_ref(&format!("refs/remotes/origin/{branch}")) {
            self.git(&self.root, &["worktree", "add", "-q", p, branch]);
        } else {
            self.git(&self.root, &["worktree", "add", "-q", "-b", branch, p]);
        }
    }

    /// Whether `reference` resolves in the main checkout.
    pub fn has_ref(&self, reference: &str) -> bool {
        self.try_git(&self.root, &["rev-parse", "--verify", "--quiet", reference])
            .status
            .success()
    }

    /// The commit `reference` names in `dir`.
    #[track_caller]
    pub fn rev(&self, dir: &Path, reference: &str) -> String {
        self.git(dir, &["rev-parse", reference]).trim().to_owned()
    }

    /// Local branches and their tips.
    pub fn branches(&self) -> BTreeMap<String, String> {
        self.git(
            &self.root,
            &["for-each-ref", "--format=%(refname:short) %(objectname)", "refs/heads"],
        )
        .lines()
        .filter_map(|l| l.split_once(' '))
        .map(|(b, sha)| (b.to_owned(), sha.to_owned()))
        .collect()
    }

    /// A commit on `dir`'s branch adding `file`, made by the test (fixed identity and date).
    #[track_caller]
    pub fn commit(&self, dir: &Path, file: &str) -> String {
        fs::write(dir.join(file), format!("{file}\n")).must(format!("write {file}"));
        self.git(dir, &["add", "--", file]);
        self.git(dir, &["commit", "-q", "-m", file]);
        self.rev(dir, "HEAD")
    }

    /// A new commit on the origin's `branch` that no clone has fetched; its SHA.
    #[track_caller]
    pub fn push_upstream_commit(&self, branch: &str) -> String {
        let n = self.upstream.fetch_add(1, Ordering::Relaxed) + 1;
        let mut stream = String::new();
        let file = format!("upstream-{n}.txt");
        commit(
            &mut stream,
            &format!("refs/heads/{branch}"),
            EPOCH + 3_600 * u64::from(n),
            &file,
            &format!("upstream {n}"),
            Some(&format!("refs/heads/{branch}^0")),
        );
        fast_import(&mut git_command(&self.config, &self.ceiling), &self.origin, &stream);
        self.rev(&self.origin, &format!("refs/heads/{branch}"))
    }

    /// Dirties the worktree `wt`: new staged files, changed tracked files, untracked files and unmerged paths
    /// (stages 1–3 in the index, conflict markers in the file).
    #[track_caller]
    pub fn make_dirty(&self, wt: &Path, dirty: Dirty) {
        let write = |name: &str, text: &str| fs::write(wt.join(name), text).must(format!("write {name}"));
        let tracked: Vec<String> = self
            .git(wt, &["ls-files"])
            .lines()
            .filter(|f| *f != ".gitignore")
            .map(str::to_owned)
            .collect();
        assert!(
            tracked.len() >= dirty.unstaged as usize,
            "{} tracked files for {} unstaged",
            tracked.len(),
            dirty.unstaged
        );
        for file in tracked.iter().take(dirty.unstaged as usize) {
            let mut text = fs::read_to_string(wt.join(file)).must(format!("read {file}"));
            text.push_str("dirty\n");
            write(file, &text);
        }
        let staged: Vec<String> = (1..=dirty.staged).map(|i| format!("staged-{i}.txt")).collect();
        for file in &staged {
            write(file, "staged\n");
        }
        if !staged.is_empty() {
            let mut args = vec!["add", "--"];
            args.extend(staged.iter().map(String::as_str));
            self.git(wt, &args);
        }
        for i in 1..=dirty.untracked {
            write(&format!("untracked-{i}.txt"), "untracked\n");
        }
        if dirty.conflicted > 0 {
            write("conflict.blob", "base\n");
            let blob = self.git(wt, &["hash-object", "-w", "conflict.blob"]).trim().to_owned();
            fs::remove_file(wt.join("conflict.blob")).must("remove conflict.blob");
            let mut info = String::new();
            for i in 1..=dirty.conflicted {
                let file = format!("conflicted-{i}.txt");
                write(&file, "<<<<<<< ours\nours\n=======\ntheirs\n>>>>>>> theirs\n");
                for stage in 1..=3 {
                    let _ = writeln!(info, "100644 {blob} {stage}\t{file}");
                }
            }
            let mut cmd = self.command(wt, &["update-index", "--index-info"]);
            let out = run(&mut cmd, Some(info.as_bytes()));
            stdout(&out, &["update-index", "--index-info"], wt);
        }
    }

    /// `git worktree lock --reason <reason> <wt>`.
    #[track_caller]
    pub fn lock(&self, wt: &Path, reason: &str) {
        let p = wt.to_str().must("UTF-8 path");
        self.git(&self.root, &["worktree", "lock", "--reason", reason, p]);
    }

    /// The administrative directory of the linked worktree `wt` (`.git/worktrees/<id>`), from its `.git` file.
    #[track_caller]
    pub fn admin_dir(&self, wt: &Path) -> PathBuf {
        let text = fs::read_to_string(wt.join(".git")).must(format!("read {}/.git", wt.display()));
        let dir = text
            .trim()
            .strip_prefix("gitdir: ")
            .must(format!("a gitdir line: {text:?}"));
        PathBuf::from(dir)
    }

    /// `git config --list --show-origin` in the main checkout.
    #[track_caller]
    pub fn config_list(&self) -> String {
        self.git(&self.root, &["config", "--list", "--show-origin"])
    }

    /// [`tree_digest`] of `path`.
    pub fn tree_digest(&self, path: &Path) -> TreeDigest {
        tree_digest(path)
    }
}

/// The arguments of a `git-shim.log` line after the global options (`-c k=v`, `-C dir`, `--no-optional-locks`):
/// the subcommand first.
pub fn shim_args(line: &serde_json::Value) -> Vec<String> {
    let argv: Vec<&str> = line["argv"]
        .as_array()
        .map(|a| a.iter().skip(1).filter_map(serde_json::Value::as_str).collect())
        .unwrap_or_default();
    let mut i = 0;
    while i < argv.len() {
        match argv[i] {
            "-c" | "-C" => i += 2,
            "--no-optional-locks" => i += 1,
            _ => break,
        }
    }
    argv[i.min(argv.len())..].iter().map(|a| (*a).to_owned()).collect()
}

/// Whether a `git-shim.log` line ran `words` (consecutive, anywhere after the global options).
pub fn ran(line: &serde_json::Value, words: &[&str]) -> bool {
    shim_args(line).windows(words.len()).any(|w| w == words)
}

/// Fails unless the daemon's git of `home` is `git-shim` with the fixture's isolated config.
#[track_caller]
pub fn assert_routed_through_shim(home: &TestHome) {
    let entry = |key: &str| home.bootstrap().iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
    let gitbin = home.path("gitbin");
    let shim = gitbin.join(format!("git{}", std::env::consts::EXE_SUFFIX));
    let first = entry("PATH").and_then(|p| std::env::split_paths(p).next());
    assert!(
        shim.is_file()
            && first.as_deref() == Some(gitbin.as_path())
            && entry(SHIM_GIT_CONFIG) == Some(GITCONFIG)
            && entry("GIT_CONFIG_NOSYSTEM") == Some("1"),
        "the daemon's git must go through git-shim with the isolated config: build the instance with \
         `.git_fixture()` (repo::GitFixture)"
    );
}

/// A tree's content: every path under it (`.git` included) with its mode and bytes. Equal digests mean nothing
/// changed byte for byte; [`TreeDigest::assert_same`] names what did.
#[derive(Clone, PartialEq, Eq)]
pub struct TreeDigest(BTreeMap<String, (u32, Vec<u8>)>);

impl TreeDigest {
    /// The paths that differ between `self` and `other`.
    pub fn changed(&self, other: &TreeDigest) -> Vec<String> {
        let mut out: Vec<String> = self
            .0
            .iter()
            .filter(|(path, entry)| other.0.get(*path) != Some(*entry))
            .map(|(path, _)| path.clone())
            .collect();
        out.extend(other.0.keys().filter(|p| !self.0.contains_key(*p)).cloned());
        out.sort();
        out
    }

    /// Panics naming the changed paths unless `after` equals `self`.
    #[track_caller]
    pub fn assert_same(&self, after: &TreeDigest, what: &str) {
        let changed = self.changed(after);
        assert!(changed.is_empty(), "{what}: the tree changed at {changed:?}");
    }
}

impl fmt::Debug for TreeDigest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut acc = Vec::new();
        for (path, (mode, bytes)) in &self.0 {
            acc.extend_from_slice(path.as_bytes());
            acc.extend_from_slice(&mode.to_le_bytes());
            acc.extend_from_slice(&fnv64(bytes).to_le_bytes());
        }
        write!(f, "TreeDigest({} entries, {:016x})", self.0.len(), fnv64(&acc))
    }
}

/// The relative path, mode and content of every entry under `path`, `.git` included (directories end in `/`).
#[track_caller]
pub fn tree_digest(path: &Path) -> TreeDigest {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, (u32, Vec<u8>)>) {
        let mut entries: Vec<_> = fs::read_dir(dir)
            .must(format!("read {}", dir.display()))
            .flatten()
            .collect();
        entries.sort_by_key(fs::DirEntry::file_name);
        for entry in entries {
            let path = entry.path();
            let meta = fs::symlink_metadata(&path).must(format!("metadata of {}", path.display()));
            let rel = path
                .strip_prefix(root)
                .must("under the root")
                .to_string_lossy()
                .replace('\\', "/");
            if meta.is_dir() {
                out.insert(format!("{rel}/"), (mode(&meta), Vec::new()));
                walk(root, &path, out);
            } else if meta.is_file() {
                out.insert(
                    rel,
                    (mode(&meta), fs::read(&path).must(format!("read {}", path.display()))),
                );
            } else {
                let target = fs::read_link(&path)
                    .map(|t| t.to_string_lossy().into_owned())
                    .unwrap_or_default();
                out.insert(rel, (mode(&meta), target.into_bytes()));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(path, path, &mut out);
    TreeDigest(out)
}

#[cfg(unix)]
fn mode(meta: &fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt as _;
    meta.permissions().mode()
}

#[cfg(not(unix))]
fn mode(meta: &fs::Metadata) -> u32 {
    u32::from(meta.permissions().readonly())
}

/// `path` with `/` separators (a git config value needs no escaping then; git for Windows takes `C:/…`).
fn slashed(path: &Path) -> String {
    path.to_str().must("UTF-8 path").replace('\\', "/")
}

/// git with `config` as its only config, none of the test process's `GIT_*` variables, and repository
/// discovery stopping at `ceiling`.
fn git_command(config: &Path, ceiling: &Path) -> Command {
    let mut cmd = Command::new("git");
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("GIT_") {
            cmd.env_remove(key);
        }
    }
    let date = format!("@{TEST_COMMIT_TIME} +0000");
    cmd.env("GIT_CONFIG_GLOBAL", config)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CEILING_DIRECTORIES", ceiling)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_AUTHOR_DATE", &date)
        .env("GIT_COMMITTER_DATE", &date)
        .env("LC_ALL", "C")
        .stdin(Stdio::null());
    cmd
}

/// Runs `cmd` to completion (with `input` on its stdin). Its pid is the kit's own meanwhile, so the orphan reaper
/// of a parallel test never reaps it.
#[track_caller]
fn run(cmd: &mut Command, input: Option<&[u8]>) -> Output {
    if input.is_some() {
        cmd.stdin(Stdio::piped());
    }
    let mut child = procs::spawn_owned(cmd.stdout(Stdio::piped()).stderr(Stdio::piped())).must("spawn git");
    let pid = child.id();
    if let (Some(bytes), Some(mut stdin)) = (input, child.stdin.take()) {
        stdin.write_all(bytes).must("write git's stdin");
    }
    let out = child.wait_with_output().must("wait for git");
    procs::disown(pid);
    out
}

#[track_caller]
fn stdout(out: &Output, args: &[&str], dir: &Path) -> String {
    assert!(
        out.status.success(),
        "git {args:?} in {}: {}",
        dir.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout.clone()).must("UTF-8 git output")
}

/// `git --version` of the test process's git, once.
fn git_version() -> &'static str {
    static VERSION: LazyLock<String> = LazyLock::new(|| {
        let out = run(Command::new("git").arg("--version").stdin(Stdio::null()), None);
        stdout(&out, &["--version"], Path::new(".")).trim().to_owned()
    });
    &VERSION
}

/// A `data` command of a fast-import stream.
fn data(out: &mut String, text: &str) {
    let _ = write!(out, "data {}\n{text}\n", text.len());
}

/// One commit on `reference` writing `file`; `from` starts it at an existing commit.
fn commit(out: &mut String, reference: &str, time: u64, file: &str, text: &str, from: Option<&str>) {
    let _ = writeln!(out, "commit {reference}");
    let _ = writeln!(out, "author {NAME} <{EMAIL}> {time} +0000");
    let _ = writeln!(out, "committer {NAME} <{EMAIL}> {time} +0000");
    data(out, text);
    if let Some(from) = from {
        let _ = writeln!(out, "from {from}");
    }
    let _ = writeln!(out, "M 100644 inline {file}");
    data(out, &format!("{text}\n"));
}

/// `branch` as a file-name part.
fn file_slug(branch: &str) -> String {
    branch.replace('/', "-")
}

/// The fast-import stream of `lines` (`(branch, from, n)`): a `from` branch is read from the stream itself, or
/// from the repository with `existing` (`^0`).
fn stream(lines: &[(String, Option<String>, u32)], existing: bool, time: &mut u64, root_extra: bool) -> String {
    let mut out = String::new();
    for (branch, from, n) in lines {
        let reference = format!("refs/heads/{branch}");
        match from {
            Some(from) => {
                let suffix = if existing { "^0" } else { "" };
                let _ = write!(out, "reset {reference}\nfrom refs/heads/{from}{suffix}\n\n");
            }
            None if root_extra => {
                let _ = writeln!(out, "commit {reference}");
                let _ = writeln!(out, "author {NAME} <{EMAIL}> {time} +0000");
                let _ = writeln!(out, "committer {NAME} <{EMAIL}> {time} +0000");
                data(&mut out, "gitignore");
                out.push_str("M 100644 inline .gitignore\n");
                data(&mut out, "node_modules/\n");
                *time += 60;
            }
            None => {}
        }
        for i in 1..=*n {
            let file = format!("{}-{i}.txt", file_slug(branch));
            commit(&mut out, &reference, *time, &file, &format!("{branch} {i}"), None);
            *time += 60;
        }
    }
    out
}

/// Pipes `stream` into `git fast-import` in `repo`.
#[track_caller]
fn fast_import(cmd: &mut Command, repo: &Path, stream: &str) {
    cmd.arg("-C").arg(repo).args(["fast-import", "--quiet"]);
    let out = run(cmd, Some(stream.as_bytes()));
    stdout(&out, &["fast-import"], repo);
}

/// The process's template directory: `target/zk/tpl-<8 hex>`, owned by this process like an instance root, so
/// a later test process prunes it once this one is gone.
fn template_root() -> &'static Path {
    static ROOT: LazyLock<PathBuf> = LazyLock::new(|| {
        let me = std::process::id();
        let parent = workspace_target().join(crate::instance::TARGET_ROOTS);
        fs::create_dir_all(&parent).must(format!("create {}", parent.display()));
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = parent.join(format!("tpl-{:08x}", fnv64(format!("{me}-{nanos}").as_bytes()) as u32));
        fs::create_dir(&dir).must(format!("create {}", dir.display()));
        let owner = format!("{me} {}\n", procs::start_time(me).unwrap_or_default());
        let tmp = dir.join(".owner.tmp");
        fs::write(&tmp, owner).must("write the template's owner");
        fs::rename(&tmp, dir.join(".owner")).must("record the template's owner");
        dir
    });
    &ROOT
}

/// The template of one spec, built once per process: `origin.git` (bare, `HEAD` → the default branch) and
/// `clone` (its clone with the local branches, origin URL [`TEMPLATE_URL`]).
#[track_caller]
pub fn template(origin: &Origin, local: &[(String, String, u32)]) -> PathBuf {
    static BUILT: LazyLock<Mutex<HashMap<String, PathBuf>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
    let key = format!("{origin:?}|{local:?}");
    let mut map = BUILT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(dir) = map.get(&key) {
        return dir.clone();
    }
    let dir = template_root().join(format!("{:016x}", fnv64(key.as_bytes())));
    fs::create_dir_all(&dir).must(format!("create {}", dir.display()));
    let config = dir.join(GITCONFIG);
    fs::write(&config, CONFIG).must("write the template's gitconfig");
    let git = || git_command(&config, &dir);
    let default = origin.default_branch().must("the origin needs a default branch");
    let bare = dir.join("origin.git");
    let run_ok = |mut cmd: Command, args: &[&str]| stdout(&run(cmd.args(args), None), args, &dir);
    run_ok(git(), &["init", "-q", "--bare", bare.to_str().must("UTF-8 path")]);
    fs::write(bare.join("HEAD"), format!("ref: refs/heads/{default}\n")).must("write origin HEAD");
    let mut time = EPOCH;
    fast_import(&mut git(), &bare, &stream(&origin.lines, false, &mut time, true));
    let clone = dir.join("clone");
    run_ok(
        git(),
        &[
            "clone",
            "-q",
            bare.to_str().must("UTF-8 path"),
            clone.to_str().must("UTF-8 path"),
        ],
    );
    if !local.is_empty() {
        let lines: Vec<(String, Option<String>, u32)> = local
            .iter()
            .map(|(b, from, n)| (b.clone(), Some(from.clone()), *n))
            .collect();
        fast_import(&mut git(), &clone, &stream(&lines, true, &mut time, false));
    }
    let path = clone.join(".git").join("config");
    let text = fs::read_to_string(&path).must("read the template clone's config");
    let mut fixed = String::with_capacity(text.len());
    for line in text.lines() {
        if line.trim_start().starts_with("url = ") {
            let _ = writeln!(fixed, "\turl = {TEMPLATE_URL}");
        } else {
            let _ = writeln!(fixed, "{line}");
        }
    }
    fs::write(&path, fixed).must("write the template clone's config");
    map.insert(key, dir.clone());
    dir
}

/// Copies the tree `from` to `to` (created; must not exist), keeping permissions.
#[track_caller]
pub fn copy_tree(from: &Path, to: &Path) {
    assert!(!to.exists(), "{} exists already", to.display());
    fs::create_dir_all(to).must(format!("create {}", to.display()));
    for entry in fs::read_dir(from).must(format!("read {}", from.display())).flatten() {
        let src = entry.path();
        let dst = to.join(entry.file_name());
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            copy_tree(&src, &dst);
        } else {
            fs::copy(&src, &dst).must(format!("copy {}", src.display()));
        }
    }
}
