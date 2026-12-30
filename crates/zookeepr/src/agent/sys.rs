//! IO shell of agent launches (M3.A4–A6): the harness lookup over this environment's `PATH` and files, the
//! cached `codex --help` run, and fresh session ids. The decisions live in [`super::launch`], [`super::probe`]
//! and [`super::prompt`].

use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use zookeepr_proto::msg::{AutoBool, ClaudeUsage};

use super::harness::{self, Harness, Options};
use super::hooks::Roots;
use super::launch::{self, Access, Fence, Kind, LaunchError, Plan, Resolved, Target};
use super::own_sys::Own;
use super::probe::CodexProbe;
use crate::env::Probe;
use crate::exec::{self, ExecRequest};
use crate::pty::{self, win_plan};
use crate::term::spawn::Os;

/// Bound on `codex --help`.
pub const HELP_TIMEOUT: Duration = Duration::from_secs(5);

/// What a list that the app waits for gives a program to say who it is; one that is needed gets as long as it takes.
const SOON: Duration = Duration::from_millis(150);
const LONG: Duration = Duration::from_secs(21);

/// The agent launch facts of this daemon's environment.
#[derive(Debug)]
pub struct Agents {
    /// `core serve`'s start-time probe (`$SHELL`, login `PATH`); `None` for other servers.
    probe: Option<Arc<Probe>>,
    /// A WSL daemon's Windows drive root (`/mnt/`), skipped in the `PATH` search.
    skip: Option<String>,
    /// What an isolated instance keeps out of the search (D52). Resolved on first use: it canonicalises `$HOME`,
    /// which an isolated instance's audit forbids until a harness file is actually checked.
    fence: LazyLock<Fence>,
    codex: CodexProbe,
    own: Own,
}

/// Where harnesses are looked up.
struct Search {
    path: String,
    pathext: String,
    /// Unix: the harness install folders appended to the user's `PATH` ([`launch::unix_install_dirs`]).
    installs: Vec<String>,
}

/// An installed program, to run outside a terminal.
#[derive(Clone, Debug)]
pub struct Located {
    program: String,
    target: Target,
    /// The `PATH` it was found on.
    path: String,
}

impl Located {
    /// The program `file` found on `path`, launched without a login shell of its own.
    #[cfg(all(test, unix))]
    pub(super) fn at(harness: Harness, file: &Path, path: &str) -> Located {
        Located {
            program: harness.program().to_owned(),
            target: Target::Unix {
                program: file.to_string_lossy().into_owned(),
                shell: None,
                tail: String::new(),
            },
            path: path.to_owned(),
        }
    }

    /// The file that is run (Windows: the entry script node runs).
    pub fn file(&self) -> &str {
        match &self.target {
            Target::Unix { program, .. } => program,
            Target::Windows(Resolved::Exe(file) | Resolved::Shim(file)) => file,
            Target::Windows(Resolved::Node { entry, .. }) => entry,
        }
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    /// `<program> <args>` itself, to be run on [`Located::path`] (for a node shebang), so no shell startup file adds
    /// to its output.
    pub fn direct(&self, args: &[&str]) -> Vec<String> {
        let argv = std::iter::once(self.program.as_str())
            .chain(args.iter().copied())
            .map(str::to_owned)
            .collect();
        launch::typed_resume(argv, &self.target)
    }

    /// `<program> <args>` as an agent launch runs it: on Unix through the user's login shell.
    pub fn launched(&self, args: &[&str]) -> Vec<String> {
        self.launched_without(&[], args)
    }

    /// [`Located::launched`] without the variables `unset`, which that shell may set; on Windows, where there is none, the
    /// caller leaves them out of the environment.
    pub fn launched_without(&self, unset: &[&str], args: &[&str]) -> Vec<String> {
        let mut argv = self.direct(args);
        match &self.target {
            Target::Unix { shell, tail, .. } => {
                if !unset.is_empty() {
                    let env = unset.iter().flat_map(|name| ["-u", *name]);
                    argv.splice(0..0, ["env"].into_iter().chain(env).map(str::to_owned));
                }
                launch::unix_wrap(shell.as_deref(), tail, argv)
            }
            Target::Windows(_) => argv,
        }
    }
}

/// One agent launch request.
#[derive(Clone, Copy, Debug)]
pub struct Request<'a> {
    pub harness: Harness,
    pub kind: Kind<'a>,
    /// `[agents] codex_no_daemon`.
    pub codex_no_daemon: AutoBool,
    /// Claude's `--settings` (M4 statusline).
    pub settings: Option<&'a str>,
    pub extra: &'a [String],
}

impl Agents {
    /// Facts over `probe`.
    pub fn new(probe: Option<Arc<Probe>>, wsl: bool) -> Agents {
        let skip = wsl.then(|| probe.as_ref().map(|p| p.automount_root.clone())).flatten();
        Agents {
            probe,
            skip,
            fence: LazyLock::new(fence),
            codex: CodexProbe::default(),
            own: Own::default(),
        }
    }

    /// Awaits the login shell on a thread of its own and looks for the harnesses once, so the `harnesses` lists of
    /// `welcome`/`core.status`, which hardly wait, use the login `PATH` and know each program as soon as that can be.
    pub fn warm(self: &Arc<Self>) {
        if self.probe.is_none() {
            return;
        }
        let agents = Arc::clone(self);
        let warm = std::thread::Builder::new()
            .name("zk-login-path".to_owned())
            .spawn(move || agents.found());
        if let Err(err) = warm {
            tracing::warn!(%err, "cannot await the login shell early; harness lists use the daemon's PATH");
        }
    }

    /// The `PATH` and `PATHEXT` harnesses are looked up on. Unix: the login shell's `PATH` (waiting for it when
    /// `wait`), else the daemon's, then the harness install folders of the home ([`launch::unix_search_path`])
    /// unless the instance is isolated (its fence keeps them out anyway). Windows: the daemon's, then, unless the
    /// instance is isolated (the registry is the real user's), the `PATH` and `PATHEXT` a new terminal gets
    /// ([`pty::base_env`]).
    fn search(&self, wait: bool) -> Search {
        let own = |key: &str| std::env::var(key).ok();
        let pathext = || own("PATHEXT").unwrap_or_else(|| win_plan::DEFAULT_PATHEXT.to_owned());
        match Os::HOST {
            Os::Unix => {
                let login = self.probe.as_deref().and_then(|probe| {
                    if wait {
                        probe.login_path()
                    } else {
                        probe.login_path_ready()
                    }
                });
                let path = login.map_or_else(|| own("PATH").unwrap_or_default(), str::to_owned);
                let home = self
                    .probe
                    .as_deref()
                    .map_or_else(crate::env::sys::home, |probe| probe.home.clone())
                    .filter(|home| self.fence.is_open() && home.is_absolute());
                let installs = home
                    .as_deref()
                    .and_then(Path::to_str)
                    .map(|home| launch::unix_install_dirs(home, &nvm_versions(Path::new(home))))
                    .unwrap_or_default();
                Search {
                    path: launch::unix_search_path(&path, &installs),
                    pathext: pathext(),
                    installs,
                }
            }
            Os::Windows if self.fence.is_open() => {
                let fresh = pty::base_env();
                let var = |key: &str| {
                    fresh
                        .iter()
                        .find(|(name, _)| name.eq_ignore_ascii_case(key))
                        .and_then(|(_, value)| value.to_str())
                };
                Search {
                    path: launch::windows_path(&own("PATH").unwrap_or_default(), var("PATH")),
                    pathext: var("PATHEXT").map_or_else(pathext, str::to_owned),
                    installs: Vec::new(),
                }
            }
            Os::Windows => Search {
                path: own("PATH").unwrap_or_default(),
                pathext: pathext(),
                installs: Vec::new(),
            },
        }
    }

    /// The login shell's `PATH`, waited for; none where the instance is isolated or the shell gave none.
    pub fn users_path(&self) -> Option<&str> {
        self.probe.as_deref().filter(|_| self.fence.is_open())?.login_path()
    }

    /// The login shell's value of `name`, one of [`crate::env::probe::vars`]; without `wait` only once it is known.
    pub fn login_var(&self, name: &str, wait: bool) -> Option<&str> {
        let probe = self.probe.as_deref().filter(|_| self.fence.is_open())?;
        (wait || probe.login_done()).then(|| probe.login_var(name))?
    }

    /// The `PATH` a new Windows terminal gets, unless the instance is isolated.
    pub fn terminal_path(&self) -> Option<String> {
        let fresh = self.fence.is_open().then(pty::base_env)?;
        let path = fresh.into_iter().find(|(name, _)| name.eq_ignore_ascii_case("PATH"))?;
        path.1.into_string().ok()
    }

    /// Where `program` is installed, if anywhere: an executable file the fence allows, found where a typed
    /// command would be. A Unix one found in an install folder appends those folders to its launch's `PATH`
    /// ([`launch::unix_tail`]).
    fn find(&self, program: &str, search: &Search) -> Option<Target> {
        let access = |file: &str| access(&self.fence, file);
        match Os::HOST {
            Os::Unix => launch::unix_find(program, &search.path, self.skip.as_deref(), |file| {
                access(file) == Access::Usable
            })
            .map(|program| {
                let shell = self
                    .probe
                    .as_deref()
                    .and_then(|p| p.shell.as_deref()?.to_str().map(str::to_owned));
                let tail = launch::unix_tail(&program, &search.installs);
                Target::Unix { program, shell, tail }
            }),
            Os::Windows => {
                let read = |file: &str| std::fs::read_to_string(file).ok();
                launch::windows_find(program, &search.path, &search.pathext, &access, &read).map(Target::Windows)
            }
        }
    }

    /// Where `harness` itself is installed, not another program of its name ([`Own`]).
    fn installed(&self, harness: Harness, search: &Search, patience: Duration) -> Option<Located> {
        let located = Located {
            program: harness.program().to_owned(),
            target: self.find(harness.program(), search)?,
            path: search.path.clone(),
        };
        self.own.is(harness, &located, patience).then_some(located)
    }

    /// `welcome` / `core.status` `harnesses`: the harnesses installed now. Never waits for the login shell.
    pub fn harnesses(&self) -> Vec<String> {
        let search = self.search(false);
        harness::available(|h| self.installed(h, &search, SOON).is_some())
    }

    /// Where `harness` is installed now, for a run outside a terminal (it may wait for the login shell's `PATH`).
    pub fn locate(&self, harness: Harness) -> Option<Located> {
        self.installed(harness, &self.search(true), LONG)
    }

    /// Where a program that is no harness is installed, as [`Agents::locate`] looks.
    pub fn locate_program(&self, program: &str) -> Option<Located> {
        let search = self.search(true);
        Some(Located {
            program: program.to_owned(),
            target: self.find(program, &search)?,
            path: search.path,
        })
    }

    /// `harness` was updated: what was read from the old version is read again.
    pub fn updated(&self, harness: Harness) {
        if harness.spec().shared_daemon {
            self.codex.forget();
        }
    }

    /// The harnesses installed now, looked up on the login shell's `PATH` even while that has to be waited for.
    pub fn found(&self) -> Vec<Harness> {
        let search = self.search(true);
        harness::supported()
            .filter(|h| self.installed(*h, &search, LONG).is_some())
            .collect()
    }

    /// The PTY argv of an agent terminal that resumes the command `argv` its OSC 7577 record reported: on Unix
    /// through the login shell, which `exec`s it (a bare name found on the login `PATH`, never parsed); on Windows
    /// as it is (the spawn looks a bare name up on `PATH`).
    pub fn reported(&self, argv: Vec<String>) -> Vec<String> {
        match Os::HOST {
            Os::Unix => {
                let shell = self
                    .probe
                    .as_deref()
                    .and_then(|p| p.shell.as_deref()?.to_str().map(str::to_owned));
                launch::unix_wrap(shell.as_deref(), "", argv)
            }
            Os::Windows => argv,
        }
    }

    /// The table resume `argv` of a hand-typed `harness` session ([`launch::typed_resume`]) at the program a typed
    /// command would find; `None` when the harness is not installed.
    pub fn typed_resume(&self, harness: Harness, argv: Vec<String>) -> Option<Vec<String>> {
        Some(launch::typed_resume(argv, &self.locate(harness)?.target))
    }

    /// The launch of `req`, or why there is none (no terminal may be created then).
    pub fn plan(&self, req: &Request<'_>) -> Result<Plan, LaunchError> {
        let located = self.locate(req.harness).ok_or(LaunchError::NotFound(req.harness))?;
        let codex_no_daemon =
            req.harness.spec().shared_daemon && self.codex.no_daemon(req.codex_no_daemon, || daemon_help(&located));
        let session = match req.kind {
            Kind::New { .. } if req.harness.owns_session_id() => Some(new_session_id()?),
            _ => None,
        };
        let opts = Options {
            codex_no_daemon,
            settings: req.settings,
            extra: req.extra,
        };
        launch::plan(req.harness, req.kind, session.as_deref(), &opts, &located.target)
    }
}

/// The folder names under nvm's `~/.nvm/versions/node` (none without nvm).
fn nvm_versions(home: &Path) -> Vec<String> {
    std::fs::read_dir(home.join(".nvm/versions/node"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect()
}

/// What a launch may do with `file`: an executable file there (links followed), judged by `fence` on its canonical
/// path.
fn access(fence: &Fence, file: &str) -> Access {
    fence.access(pty::executable(Path::new(file)), || std::fs::canonicalize(file).ok())
}

/// The search fence of this process's instance layout: open unless isolated without `ZOOKEEPR_ALLOW_REAL_HOME=1`;
/// closed around the user's home ([`crate::env::sys::home`]: `$HOME`, `%USERPROFILE%` on Windows) when the layout
/// cannot be resolved, and around everything when no absolute home can be established. Both roots are canonical,
/// as the files compared with them are.
fn fence() -> Fence {
    let canonical = |path: PathBuf| std::fs::canonicalize(&path).unwrap_or(path);
    let instance = match crate::layout::resolve_current() {
        Ok(layout) if layout.real_home => return Fence::Open,
        Ok(layout) => layout.home,
        Err(err) => {
            tracing::warn!(%err, "no instance layout; harnesses under the home are not looked up");
            None
        }
    };
    let home = crate::env::sys::home().filter(|home| home.is_absolute());
    if home.is_none() {
        tracing::warn!("no home directory; no harness is looked up");
    }
    Fence::isolated(home.map(canonical), instance.map(canonical))
}

/// `<harness> --help`'s stdout, run as the launch would run it (Unix: on the login `PATH`, for its node shebang).
fn daemon_help(located: &Located) -> Option<String> {
    let req = ExecRequest::new(located.direct(&["--help"]))
        .env("PATH", located.path())
        .timeout(HELP_TIMEOUT);
    exec::run(req)
        .inspect_err(|err| tracing::warn!(?err, "codex --help failed; launching Codex without --no-daemon"))
        .ok()
        .map(|out| out.stdout)
}

/// What a launch of `harness` in `cwd` gets as `--settings`: zookeepr's statusline, for the harness that takes it
/// (D48). `roots` are the folders the launch has: the user's own statusline is in one of them.
pub fn launch_settings(
    harness: Harness,
    usage: &ClaudeUsage,
    roots: Option<&Roots>,
    cwd: Option<&str>,
) -> Option<String> {
    harness
        .spec()
        .statusline
        .then(|| crate::usage::claude_settings(usage, &roots?.claude, cwd))
        .flatten()
}

/// A fresh lowercase UUIDv4 from the OS random source.
pub fn new_session_id() -> Result<String, LaunchError> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|err| LaunchError::NoRandom(err.to_string()))?;
    Ok(harness::uuid_v4(bytes))
}

#[cfg(all(test, windows))]
#[path = "sys_tests.rs"]
mod tests;

#[cfg(all(test, unix))]
mod unix_tests {
    use super::*;

    #[test]
    fn a_reported_command_runs_through_the_login_shell_which_execs_it() {
        let agents = Agents::new(None, false);
        let argv = agents.reported(vec!["omp".to_owned(), "--restore".to_owned()]);
        assert_eq!(
            argv,
            ["/bin/sh", "-c", launch::POSIX_SCRIPT, "zookeepr", "omp", "--restore"]
        );
    }

    /// A harness found only in an nvm version's `bin` (nvm absent from the login `PATH`) runs: its
    /// `#!/usr/bin/env <node>` launcher finds the node beside it on the launch's `PATH`, after the user's entries.
    #[test]
    fn a_launcher_found_in_nvm_finds_its_node() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = crate::agent::scratch::Scratch::new("nvm-launch");
        let home = tmp.path().to_str().unwrap();
        let bin = tmp.path().join(".nvm/versions/node/v22.1.0/bin");
        std::fs::create_dir_all(&bin).unwrap();
        // A node of its own name: the machine's real node must not stand in for it.
        for (name, text) in [
            ("zk-fake-node", "#!/bin/sh\necho \"node ran $PATH\"\n"),
            ("pi", "#!/usr/bin/env zk-fake-node\n"),
        ] {
            std::fs::write(bin.join(name), text).unwrap();
            std::fs::set_permissions(bin.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let installs = launch::unix_install_dirs(home, &nvm_versions(tmp.path()));
        let path = launch::unix_search_path("/usr/bin:/bin", &installs);
        let pi = launch::unix_find("pi", &path, None, |file| Path::new(file).is_file()).unwrap();
        let tail = launch::unix_tail(&pi, &installs);
        let run = |argv: &[String]| {
            let out = std::process::Command::new(&argv[0])
                .args(&argv[1..])
                .env_clear()
                .env("PATH", "/usr/bin:/bin")
                .env("ZOOKEEPR_BIN_DIR", "/zk/bin")
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).into_owned()
        };
        let want = format!("node ran /zk/bin:/usr/bin:/bin:{tail}\n");
        assert_eq!(run(&launch::unix_wrap(None, &tail, vec![pi.clone()])), want);
        // fish, when installed, without the user's config.
        let fish = launch::unix_wrap(Some("fish"), &tail, vec![pi]);
        if std::process::Command::new("fish").arg("--version").output().is_ok() {
            let argv: Vec<String> = ["fish", "--no-config", "-c"]
                .iter()
                .map(|s| (*s).to_owned())
                .chain(fish.into_iter().skip(2))
                .collect();
            assert_eq!(run(&argv), want);
        }
    }
}
