//! How each environment's bridge starts: which program with which arguments, and what has to happen before it (a distro's
//! deploy, a server's connection). [`super::Link::spawn`] runs it and speaks the protocol with what it started.

use std::ffi::OsString;
use std::io::{BufRead as _, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Arc;
use std::thread;

use super::{BUILD, THREAD_STACK, distro_running};
use crate::ssh_deploy::{self, Session, Ssh};
use crate::vm::server::{End, Server};
use crate::wsl_deploy::{Deploy, FileMemo};

/// The build a native link's bridge starts: `<ver>+<hash8>` of `zookeepr`, the key its launcher names the
/// versioned copy after (D11), hashed once per file version for the app's life. `None` (logged) when it cannot be
/// read.
pub(super) fn native_build(zookeepr: &Path) -> Option<String> {
    static BUILDS: FileMemo<String> = FileMemo::new();
    BUILDS
        .get(zookeepr, |path| crate::wsl_deploy::core_build_of(path, BUILD))
        .inspect_err(|err| tracing::warn!(target: "bridge", "cannot read {} for its build: {err}", zookeepr.display()))
        .ok()
}

/// The `zookeepr` executable's file name on this OS.
pub fn bin_name() -> &'static str {
    if cfg!(windows) { "zookeepr.exe" } else { "zookeepr" }
}

/// The `zookeepr` binary: next to the app's executable, else the first on `path` (`PATH`).
pub fn locate_zookeepr(app_exe: Option<&Path>, path: Option<OsString>) -> Option<PathBuf> {
    let beside = app_exe
        .and_then(Path::parent)
        .map(|dir| dir.join(bin_name()))
        .filter(|p| p.is_file());
    beside.or_else(|| {
        path.and_then(|path| {
            std::env::split_paths(&path)
                .map(|dir| dir.join(bin_name()))
                .find(|p| p.is_file())
        })
    })
}

/// A distro's launch (M1.W2): deploy the bundled `linux/zookeepr` beside this executable, then bridge. With
/// `ZOOKEEPR_HOME` set, under the distro's isolated instance root for that (absolute) home (D52).
pub fn wsl_launch(distro: &str) -> Launch {
    let exe = std::env::current_exe().ok();
    wsl_launch_in(distro, exe.as_deref(), std::env::var_os("ZOOKEEPR_HOME"))
}

/// [`wsl_launch`] of the app at `exe` run with `ZOOKEEPR_HOME` = `home`.
fn wsl_launch_in(distro: &str, exe: Option<&Path>, home: Option<OsString>) -> Launch {
    Launch::wsl(Deploy::wsl(
        distro,
        crate::wsl_deploy::bundled_core(exe),
        absolute_home(home).as_deref(),
    ))
}

/// The `ZOOKEEPR_HOME` = `home` that isolates an instance; `None` when it is not set.
fn absolute_home(home: Option<OsString>) -> Option<String> {
    let home = home.filter(|h| !h.is_empty())?;
    let home = std::path::absolute(&home).unwrap_or_else(|_| PathBuf::from(home));
    Some(home.to_string_lossy().into_owned())
}

/// What has to happen before the bridge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Before {
    /// A distro's deploy (M1.W2); `program` then runs with its bridge argv.
    Distro(Deploy),
    /// A server: one `ssh` signs in, puts the program there and is the bridge.
    Server(Ssh),
}

/// How to start one environment's bridge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    /// The environment's name in `app.log` (`bridge[<label>]`): `native`, the distro or `ssh:<key>`.
    pub label: String,
    pub program: PathBuf,
    pub args: Vec<OsString>,
    /// Variables set on top of (or, with `clear_env`, instead of) the app's environment.
    pub env: Vec<(OsString, OsString)>,
    pub clear_env: bool,
    /// `None`: `program` with `args` is the bridge.
    pub deploy: Option<Before>,
    /// Native: the `zookeepr` the bridge runs, whose build its core's `welcome.build` is held against (M5.D1).
    /// `None` for a bridge that is no `zookeepr` (a test's stand-in): no build is known, so never a restart.
    pub zookeepr: Option<PathBuf>,
}

impl Launch {
    /// For a distro's launch (one that deploys), whether that distro runs now (one `wsl.exe -l --running -q`, which
    /// boots nothing); `None` for any other launch or when the query fails. Asked off the UI thread when the bridge
    /// ended, so a terminated distro is not booted again by the reconnect (D37).
    pub fn distro_running(&self) -> Option<bool> {
        match self.deploy.as_ref()? {
            Before::Distro(deploy) => distro_running(&deploy.label),
            Before::Server(_) => None,
        }
    }

    /// Whether the link itself gives up an attempt on which nothing moves. Signing in and sending the program take as long
    /// as they take, so no fixed deadline fits a server.
    pub(super) fn times_itself(&self) -> bool {
        matches!(self.deploy, Some(Before::Server(_)))
    }

    /// Whether its `ssh` may ask the user, who started it then.
    pub(super) fn asks(&self) -> bool {
        matches!(&self.deploy, Some(Before::Server(ssh)) if ssh.asking)
    }

    /// `<zookeepr> core connect` for the native environment.
    pub fn native(zookeepr: PathBuf) -> Launch {
        Launch {
            label: "native".to_owned(),
            program: zookeepr.clone(),
            args: vec!["core".into(), "connect".into()],
            env: Vec::new(),
            clear_env: false,
            deploy: None,
            zookeepr: Some(zookeepr),
        }
    }

    /// A distro's bridge: `deploy` runs first (check, deploy when needed), then `wsl.exe -d <distro> --exec
    /// [env ZOOKEEPR_HOME=<root>] <root>/core/<ver>-<hash8>/zookeepr core connect`.
    pub fn wsl(deploy: Deploy) -> Launch {
        Launch {
            label: deploy.label.clone(),
            program: deploy.program.clone(),
            args: Vec::new(),
            env: Vec::new(),
            clear_env: false,
            deploy: Some(Before::Distro(deploy)),
            zookeepr: None,
        }
    }

    /// `server`'s connection. Unless `asking`, `ssh` fails where it needs an answer; else it asks through the `SSH_ASKPASS`
    /// that the caller puts into [`Launch::env`] (with `SSH_ASKPASS_REQUIRE=force`, or it looks for a terminal).
    pub fn server(server: &Server, asking: bool) -> Launch {
        let exe = std::env::current_exe().ok();
        let bundle = crate::wsl_deploy::bundled_core(exe.as_deref());
        let home = absolute_home(std::env::var_os("ZOOKEEPR_HOME"));
        Launch::ssh(server, Ssh::new(server, asking, bundle, home.as_deref()))
    }

    fn ssh(server: &Server, ssh: Ssh) -> Launch {
        Launch {
            label: server.env_id().to_string(),
            program: ssh_deploy::ssh_program(),
            args: Vec::new(),
            env: Vec::new(),
            clear_env: false,
            deploy: Some(Before::Server(ssh)),
            zookeepr: None,
        }
    }

    /// Everything before the bridge, then the bridge. It takes as long as that does, so it runs on the link's own thread.
    /// `session` is a server's `ssh`, and `installing` gets the percentage while the program is sent to it.
    pub(super) fn open(&self, session: &Arc<Session>, installing: impl FnMut(u8)) -> Result<Opened, Failed> {
        match &self.deploy {
            None => Err(Failed::from("nothing to do before the bridge".to_owned())),
            Some(Before::Distro(deploy)) => self.open_distro(deploy).map_err(Failed::from),
            Some(Before::Server(ssh)) => {
                let launch = |args| {
                    let mut launch = self.clone();
                    launch.args = args;
                    launch.command()
                };
                let bridge = session
                    .connect(ssh, &self.program, launch, installing)
                    .map_err(|end| Failed {
                        text: format!("bridge[{}] {end:?}", self.label),
                        end: Some(end),
                    })?;
                Ok(Opened {
                    stdin: bridge.stdin,
                    stdout: bridge.stdout,
                    process: Process::Ssh(Arc::clone(session)),
                    build: bridge.build,
                })
            }
        }
    }

    fn open_distro(&self, deploy: &Deploy) -> Result<Opened, String> {
        let outcome = deploy.ensure()?;
        let bridge = Launch {
            args: deploy.bridge_args(&outcome),
            ..self.clone()
        };
        let (stdin, stdout, process) = bridge
            .start()
            .and_then(Process::of)
            .map_err(|e| format!("cannot start {}: {e}", bridge.program.display()))?;
        Ok(Opened {
            stdin,
            stdout,
            process,
            build: outcome.build,
        })
    }

    /// The command, with piped stdio.
    pub fn command(&self) -> Command {
        let mut cmd = Command::new(&self.program);
        cmd.args(&self.args);
        if self.clear_env {
            cmd.env_clear();
        }
        // A core started through the bridge, or a distro's Windows programs, would inherit the modules of the
        // PowerShell that started the app (`zookeepr`'s `term::spawn::is_stripped`).
        cmd.env_remove("PSModulePath");
        cmd.envs(self.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd
    }

    /// Starts the bridge: windowless in the app's bridge job on Windows (M1.T13), its stderr forwarded line by line
    /// to `app.log` as `bridge[<label>]` until the bridge (and every process holding its stderr) is gone.
    pub fn start(&self) -> std::io::Result<Child> {
        let mut cmd = self.command();
        #[cfg(windows)]
        let mut child = crate::win_job::spawn(&mut cmd)?;
        #[cfg(not(windows))]
        let mut child = cmd.spawn()?;
        if let Some(stderr) = child.stderr.take() {
            let label = self.label.clone();
            let forwarded = thread::Builder::new()
                .name(format!("zk-conn-e-{label}"))
                .stack_size(THREAD_STACK)
                .spawn(move || forward_stderr(&label, stderr));
            if let Err(err) = forwarded {
                let _ = child.kill();
                let _ = child.wait();
                return Err(err);
            }
        }
        Ok(child)
    }
}

/// What [`Launch::open`] started.
pub(super) struct Opened {
    /// The bridge's: the next byte each way is the protocol's.
    pub(super) stdin: ChildStdin,
    pub(super) stdout: ChildStdout,
    pub(super) process: Process,
    /// The build of the core that was put in place (`<ver>+<hash8>`).
    pub(super) build: String,
}

/// Why [`Launch::open`] started nothing.
pub(super) struct Failed {
    pub(super) text: String,
    /// A server's reason.
    pub(super) end: Option<End>,
}

impl From<String> for Failed {
    fn from(text: String) -> Failed {
        Failed { text, end: None }
    }
}

/// The process of a running bridge.
pub(super) enum Process {
    Child(Child),
    Ssh(Arc<Session>),
}

impl Process {
    /// `child`'s stdin, stdout and itself.
    pub(super) fn of(mut child: Child) -> std::io::Result<(ChildStdin, ChildStdout, Process)> {
        let pipes = (child.stdin.take(), child.stdout.take());
        let mut process = Process::Child(child);
        match pipes {
            (Some(stdin), Some(stdout)) => Ok((stdin, stdout, process)),
            _ => {
                process.end();
                Err(std::io::Error::other("the bridge has no stdio pipes"))
            }
        }
    }

    pub(super) fn pid(&self) -> Option<u32> {
        match self {
            Process::Child(child) => Some(child.id()),
            Process::Ssh(session) => session.pid(),
        }
    }

    /// The core sent its first frame.
    pub(super) fn answered(&self) {
        if let Process::Ssh(session) = self {
            session.connected();
        }
    }

    /// Reaps the bridge, which exits on its own once either side closed; a server's says why it ended.
    pub(super) fn end(&mut self) -> Option<End> {
        match self {
            Process::Child(child) => {
                let _ = child.kill();
                let _ = child.wait();
                None
            }
            Process::Ssh(session) => Some(session.end()),
        }
    }
}

/// Logs each line of a bridge's stderr (lossy UTF-8) at `warn` under the `bridge` target.
fn forward_stderr(label: &str, stderr: std::process::ChildStderr) {
    let mut reader = BufReader::new(stderr);
    let mut line = Vec::new();
    while matches!(reader.read_until(b'\n', &mut line), Ok(n) if n > 0) {
        if let Some(text) = crate::applog::bridge_line(label, &String::from_utf8_lossy(&line)) {
            tracing::warn!(target: "bridge", "{text}");
        }
        line.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locate_prefers_the_binary_beside_the_app() {
        let root = std::env::temp_dir().join(format!("zk-locate-{}", std::process::id()));
        let (app_dir, path_dir) = (root.join("app"), root.join("path"));
        std::fs::create_dir_all(&app_dir).unwrap();
        std::fs::create_dir_all(&path_dir).unwrap();
        let exe = app_dir.join("zookeepr-app");
        let path = std::env::join_paths([root.join("missing"), path_dir.clone()]).unwrap();
        assert_eq!(locate_zookeepr(Some(&exe), Some(path.clone())), None);
        std::fs::write(path_dir.join(bin_name()), b"").unwrap();
        assert_eq!(
            locate_zookeepr(Some(&exe), Some(path.clone())),
            Some(path_dir.join(bin_name()))
        );
        std::fs::write(app_dir.join(bin_name()), b"").unwrap();
        assert_eq!(locate_zookeepr(Some(&exe), Some(path)), Some(app_dir.join(bin_name())));
        assert_eq!(locate_zookeepr(None, None), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_distro_launch_is_isolated_only_under_a_set_zookeepr_home() {
        let exe = Path::new("/app/zookeepr-app");
        let bundled = crate::wsl_deploy::bundled_core(Some(exe));
        let home = std::env::temp_dir().join("zk-home");
        for (set, isolated) in [
            (None, None),
            (Some(OsString::new()), None),
            (Some(home.clone().into_os_string()), Some(home.to_string_lossy())),
        ] {
            assert_eq!(
                wsl_launch_in("Ubuntu", Some(exe), set),
                Launch::wsl(Deploy::wsl("Ubuntu", bundled.clone(), isolated.as_deref()))
            );
        }
    }

    /// AC-SSH-24: a server's link has no fixed deadline, and no `wsl.exe` is asked about it.
    #[test]
    fn a_server_launch_times_itself_and_is_no_distro() {
        let server = Server {
            key: zookeepr_proto::model::ServerKey::new("build").unwrap(),
            destination: crate::vm::server::Destination::new("dev@build.example").unwrap(),
            name: Some("Build box".into()),
        };
        let bundle = PathBuf::from("/app/linux/zookeepr");
        let ssh = Ssh::new(&server, true, bundle.clone(), Some("/home/u/zk"));
        assert!(ssh.asking && ssh.isolated && ssh.root.starts_with(".zookeepr-home/"));
        let plain = Ssh::new(&server, false, bundle.clone(), None);
        assert!(!plain.asking && !plain.isolated);
        assert_eq!(
            (plain.root.as_str(), &plain.bundle),
            (crate::vm::deploy::DEFAULT_ROOT, &bundle)
        );
        let launch = Launch::ssh(&server, plain);
        assert_eq!(launch.label, "ssh:build");
        assert!(launch.times_itself() && launch.distro_running().is_none() && !launch.asks());
        assert!(Launch::ssh(&server, ssh).asks() && !Launch::native("/z".into()).asks());
        let distro = Launch::wsl(Deploy::wsl("Ubuntu", bundle, None));
        assert!(!distro.times_itself() && !Launch::native("/z".into()).times_itself());
    }

    #[test]
    fn a_native_bridge_build_names_the_binary_it_runs() {
        assert_eq!(bin_name(), if cfg!(windows) { "zookeepr.exe" } else { "zookeepr" });
        let file = std::env::temp_dir().join(format!("zk-build-{}", std::process::id()));
        std::fs::write(&file, b"core").unwrap();
        let build = native_build(&file).expect("a readable binary");
        assert!(build.starts_with(&format!("{BUILD}+")), "{build}");
        assert_eq!(native_build(&file.join("missing")), None);
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn wsl_launch_execs_the_deployed_core() {
        let deploy = Deploy::wsl("Ubuntu", "/app/linux/zookeepr".into(), None);
        let launch = Launch::wsl(deploy.clone());
        assert_eq!(launch.label, "Ubuntu");
        assert_eq!(launch.program, crate::wsl_deploy::wsl_exe());
        assert_eq!(launch.deploy, Some(Before::Distro(deploy.clone())));
        let outcome = crate::wsl_deploy::Outcome {
            root: "/home/u/.local/share/zookeepr".into(),
            key: "0.1.0-af6482d3".into(),
            build: "0.1.0+af6482d3".into(),
            deployed: false,
        };
        assert_eq!(
            deploy.bridge_args(&outcome),
            [
                "-d",
                "Ubuntu",
                "--exec",
                "/home/u/.local/share/zookeepr/core/0.1.0-af6482d3/zookeepr",
                "core",
                "connect"
            ]
            .map(OsString::from)
        );
        assert_eq!(Launch::native("/z".into()).deploy, None);
        assert_eq!(
            Launch::native("/z".into()).args,
            ["core", "connect"].map(OsString::from)
        );
    }
}
