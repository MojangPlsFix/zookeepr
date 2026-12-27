//! A real repository in a temporary folder for the `files.*` and `changes.*` tests, with its own git configuration.
#![allow(dead_code)]

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use zookeepr::exec::{self, ExecError, ExecOutput, ExecRequest};
use zookeepr::git::view::View;

type Run = Box<dyn Fn(ExecRequest) -> Result<ExecOutput, ExecError> + Sync>;

pub struct Repo {
    tmp: PathBuf,
    /// The main checkout.
    pub root: String,
    run: Run,
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.tmp);
    }
}

/// Sorted by path, then what [`Repo::digest`] saw of it.
pub type Digest = Vec<(PathBuf, Vec<u8>)>;

impl Repo {
    /// A repository on `main` without a commit.
    pub fn unborn() -> Repo {
        static N: AtomicU32 = AtomicU32::new(0);
        let tmp = std::env::temp_dir().join(format!(
            "zk-view-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&tmp);
        let root = tmp.join("app");
        fs::create_dir_all(&root).unwrap();
        fs::write(
            tmp.join("gitconfig"),
            "[user]\n\tname = t\n\temail = t@t\n[init]\n\tdefaultBranch = main\n[core]\n\tautocrlf = false\n",
        )
        .unwrap();
        let config = tmp.join("gitconfig").to_string_lossy().into_owned();
        let run: Run = Box::new(move |req: ExecRequest| {
            exec::run(req.env("GIT_CONFIG_GLOBAL", &config).env("GIT_CONFIG_NOSYSTEM", "1"))
        });
        let root = root.to_str().unwrap().to_owned();
        let repo = Repo { tmp, root, run };
        repo.git(&["init", "-q"]);
        repo
    }

    /// A repository with `files` committed on `main`.
    pub fn with(files: &[(&str, &str)]) -> Repo {
        let repo = Repo::unborn();
        for (path, text) in files {
            repo.write(path, text);
        }
        repo.commit("first");
        repo
    }

    pub fn path(&self, rel: &str) -> PathBuf {
        PathBuf::from(&self.root).join(rel)
    }

    /// A path beside the repository, removed with it.
    pub fn beside(&self, name: &str) -> PathBuf {
        self.tmp.join(name)
    }

    pub fn write(&self, rel: &str, bytes: impl AsRef<[u8]>) {
        let path = self.path(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new("git");
        command
            .arg("-C")
            .arg(&self.root)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", self.tmp.join("gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("LC_ALL", "C");
        command
    }

    /// git in the main checkout, which must succeed.
    #[track_caller]
    pub fn git(&self, args: &[&str]) -> String {
        let out = self.command(args).output().unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// The bytes git prints in the main checkout.
    #[track_caller]
    pub fn bytes(&self, args: &[&str]) -> Vec<u8> {
        let out = self.command(args).output().unwrap();
        assert!(out.status.success(), "git {args:?}");
        out.stdout
    }

    /// git that may fail, like a merge that stops.
    pub fn try_git(&self, args: &[&str]) -> bool {
        self.command(args).output().unwrap().status.success()
    }

    #[track_caller]
    pub fn commit(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "--allow-empty", "-m", message]);
    }

    /// git as the core asks it about this worktree.
    pub fn view(&self) -> View<'_> {
        View {
            run: &*self.run,
            root: &self.root,
            until: Instant::now() + Duration::from_secs(60),
        }
    }

    /// Every file of the worktree but git's own, with its bytes.
    pub fn digest(&self) -> Digest {
        let mut found = Vec::new();
        let mut dirs = vec![PathBuf::from(&self.root)];
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(dir).unwrap().map(Result::unwrap) {
                if entry.file_name() == ".git" {
                    continue;
                }
                let path = entry.path();
                let kind = entry.file_type().unwrap();
                if kind.is_dir() {
                    dirs.push(path);
                } else if kind.is_symlink() {
                    let target = fs::read_link(&path).unwrap();
                    found.push((path, target.to_string_lossy().into_owned().into_bytes()));
                } else {
                    let bytes = fs::read(&path).unwrap();
                    found.push((path, bytes));
                }
            }
        }
        found.sort();
        found
    }
}
