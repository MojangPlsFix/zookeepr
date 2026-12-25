//! What becomes of a core and its terminals when the last login of its user ends (docs/spikes/f-ssh.md §2), over real
//! logins: `sshd` with PAM, logind and user managers, which the testkit's own `Sshd` has not. Each test signs in to a server
//! of `ZOOKEEPR_TEST_SSH_SERVER` (`ci/ssh-server.sh`, testing/E2E.md §5.3a), starts the static core there from an own `HOME`,
//! leaves, and looks again after the time a user manager lives on.
#![cfg(target_os = "linux")]

use std::fs;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::Duration;

use serde_json::{Value, json};
use zookeepr_proto::frame::{Frame, Kind, Origin, read_frame};
use zookeepr_testkit::{Must as _, bin_dir, skip_without};

/// logind stops a user's manager 10 s after the last logout (`UserStopDelaySec`).
const AFTER_LOGOUT: Duration = Duration::from_secs(14);

/// How the last login ends.
#[derive(Clone, Copy)]
enum Leave {
    /// The client closes the connection.
    Closed,
    /// The client is killed.
    Killed,
}

/// A folder on the server that is `$HOME` of everything this test runs there; removed with what runs from it.
struct Server {
    config: PathBuf,
    user: &'static str,
    home: String,
}

/// The core and the program of a terminal, as the server's process table has them.
#[derive(Debug, PartialEq, Eq)]
struct Running {
    core: bool,
    program: bool,
}

impl Server {
    /// The server for `user`'s part of the table, with the core in place.
    fn start(user: &'static str) -> Result<Server, String> {
        let dir =
            std::env::var_os("ZOOKEEPR_TEST_SSH_SERVER").ok_or("ZOOKEEPR_TEST_SSH_SERVER names no real server")?;
        let server = Server {
            config: PathBuf::from(dir).join("config"),
            user,
            home: format!("zk-lifetime-{}", std::process::id()),
        };
        server.sh(&format!("mkdir -p {}/project", server.home));
        let core = bin_dir().join("linux/zookeepr");
        let core = fs::File::open(&core).must(format!("{}: run `just e2e-build-wsl`", core.display()));
        let put = format!("cat >{0}/zookeepr && chmod 755 {0}/zookeepr", server.home);
        let out = server.ssh(&put).stdin(core).output().must("run ssh");
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        Ok(server)
    }

    fn ssh(&self, command: &str) -> Command {
        let mut cmd = Command::new("ssh");
        cmd.arg("-F").arg(&self.config);
        cmd.args([
            "-T",
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=15",
            "--",
            self.user,
            command,
        ]);
        cmd.stdin(Stdio::null());
        cmd
    }

    /// One login that runs `script`; what it printed.
    #[track_caller]
    fn sh(&self, script: &str) -> String {
        let out = self.ssh(script).output().must("run ssh");
        let err = String::from_utf8_lossy(&out.stderr);
        let printed = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{}: `{script}`: {err}{printed}", self.user);
        printed.trim().to_owned()
    }

    /// `zookeepr <args>` with the server's own `HOME`, for a login's command line.
    fn zookeepr(&self, args: &str) -> String {
        format!(
            "cd {} && export HOME=$PWD && cd project && ../zookeepr {args}",
            self.home
        )
    }

    /// The result of a CLI command.
    #[track_caller]
    fn cli(&self, args: &str) -> Value {
        let printed = self.sh(&self.zookeepr(args));
        let reply: Value = serde_json::from_str(&printed).must(format!("`{args}` prints JSON: {printed}"));
        reply["result"].clone()
    }

    /// A login with a bridge, which starts the core. The one with linger names root's runtime dir, as a server does whose
    /// `/etc/environment` sets one for everybody (AC-SSH-86).
    fn bridge(&self) -> Child {
        let named = if self.user == "linger" {
            "export XDG_RUNTIME_DIR=/run/user/0; "
        } else {
            ""
        };
        let mut bridge = self.ssh(&format!("{named}{}", self.zookeepr("core connect")));
        bridge
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .must("start ssh")
    }

    /// Whether `core` and `program` (pid and start time each) still run.
    fn running(&self, core: &str, program: &str) -> Running {
        let alive = |process: &str| {
            self.sh(&format!(
                "{IDENTITY}; test \"$(id_of {process})\" = '{process}' && echo y || echo n"
            ))
        };
        Running {
            core: alive(core) == "y",
            program: alive(program) == "y",
        }
    }
}

/// `id_of <pid> …`: the pid and the start time of a process, nothing once it is gone.
const IDENTITY: &str =
    r#"id_of() { test -r /proc/$1/stat && echo "$1 $(sed 's/.*) //' /proc/$1/stat | cut -d' ' -f20)"; }"#;

impl Drop for Server {
    fn drop(&mut self) {
        // Core and holders by the path of their program, which only this test has.
        let script = format!(
            "cd {} || exit; for p in /proc/[0-9]*; do case $(readlink $p/exe) in $PWD/*) kill -9 ${{p#/proc/}};; esac; done; \
             kill -9 $(cat program); cd; rm -rf {0}",
            self.home
        );
        let _ = self.ssh(&script).output();
    }
}

/// Starts a core and a terminal's program over a bridge as `user`, leaves, and says what runs after the last logout. Then
/// checks that the next login finds the same core, whatever run dir its own environment gives.
fn after_the_last_logout(user: &'static str, leave: Leave) -> Result<(Running, Value, String), String> {
    let server = Server::start(user)?;
    let mut bridge = server.bridge();
    let status = zookeepr_testkit::wait_for("the core", Duration::from_secs(30), || {
        let status = server.cli("core status");
        (status["running"] == true).then_some(status)
    });
    server.cli("project add --folder .");
    server
        .cli("terminal new -- /bin/sh -c 'echo $$ >../program.tmp; mv ../program.tmp ../program; exec sleep 1000000'");
    let core = server.sh(&format!("{IDENTITY}; id_of {}", status["pid"]));
    let program = zookeepr_testkit::wait_for("the terminal's program", Duration::from_secs(30), || {
        let id = server.sh(&format!(
            "{IDENTITY}; cd {}; test -f program && id_of $(cat program) || :",
            server.home
        ));
        (!id.is_empty()).then_some(id)
    });
    let unit = server.sh(&format!("cat /proc/{}/cgroup", status["pid"]));
    assert_eq!(
        server.running(&core, &program),
        Running {
            core: true,
            program: true
        }
    );

    match leave {
        Leave::Closed => drop(bridge.stdin.take()),
        Leave::Killed => bridge.kill().must("kill ssh"),
    }
    bridge.wait().must("the bridge's ssh");
    // sleep: the observation itself, nothing on the server says that it is over.
    std::thread::sleep(AFTER_LOGOUT);
    let running = server.running(&core, &program);
    if running.core {
        let later = server.cli("core status");
        assert_eq!(later["pid"], status["pid"], "a later login finds the core: {later}");
        assert_eq!(later["paths"]["run"], status["paths"]["run"]);
    }
    Ok((running, status, unit))
}

// One test per user: another test's login would be a later "last" one.

const ALIVE: Running = Running {
    core: true,
    program: true,
};

macro_rules! after_the_last_logout {
    ($user:literal, $leave:expr) => {
        match after_the_last_logout($user, $leave) {
            Ok(seen) => seen,
            Err(why) => return skip_without("ssh-server", &why),
        }
    };
}

#[track_caller]
fn assert_durable(status: &Value) {
    assert_eq!(status["persistence"], "durable", "{status}");
    assert_eq!(status["warnings"], serde_json::json!([]), "{status}");
}

#[test]
fn with_linger_the_core_is_a_user_unit_that_stays() {
    let (running, status, unit) = after_the_last_logout!("linger", Leave::Killed);
    assert_eq!(running, ALIVE);
    assert_durable(&status);
    assert!(unit.contains("user@") && unit.contains("zookeepr-core-"), "{unit}");
    let run = status["paths"]["run"].as_str().must("the run dir");
    assert!(run.starts_with("/run/user/"), "{run}");
}

/// The core stays in the login's session, and its socket where no logout removes it.
#[track_caller]
fn assert_in_the_session(status: &Value, unit: &str) {
    assert!(unit.contains("session-"), "{unit}");
    let state = status["paths"]["state"].as_str().must("the state dir");
    assert_eq!(status["paths"]["run"], format!("{state}/run"));
}

#[test]
fn without_linger_the_core_outlives_a_killed_connection() {
    let (running, status, unit) = after_the_last_logout!("plain", Leave::Killed);
    assert_eq!(running, ALIVE);
    assert_durable(&status);
    assert_in_the_session(&status, &unit);
}

#[test]
fn for_root_the_core_outlives_a_closed_connection() {
    let (running, status, unit) = after_the_last_logout!("root", Leave::Closed);
    assert_eq!(running, ALIVE);
    assert_durable(&status);
    assert_in_the_session(&status, &unit);
}

#[test]
fn where_logind_ends_a_users_processes_the_core_says_so() {
    let (running, status, _) = after_the_last_logout!("killed", Leave::Closed);
    assert_eq!(status["persistence"], "degraded", "{status}");
    assert_eq!(
        status["warnings"],
        serde_json::json!(["logout_ends_terminals"]),
        "{status}"
    );
    // The warning is true: this is what it warns of.
    assert_eq!(
        running,
        Running {
            core: false,
            program: false
        }
    );
}

/// The app's own connection, for what only it asks.
struct App {
    ssh: Child,
    stdin: ChildStdin,
    stdout: ChildStdout,
}

impl App {
    fn connect(server: &Server) -> App {
        let mut ssh = server.ssh(&server.zookeepr("core connect"));
        let mut ssh = ssh
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .must("start ssh");
        let mut app = App {
            stdin: ssh.stdin.take().must("stdin"),
            stdout: ssh.stdout.take().must("stdout"),
            ssh,
        };
        app.send(&json!({"hello": {"proto": zookeepr_proto::handshake::PROTO, "client": "app", "build": "t"}}));
        assert!(app.until(|msg| msg.get("welcome").is_some())["welcome"].is_object());
        app
    }

    fn send(&mut self, msg: &Value) {
        let frame = Frame::new(0, Kind::Msg, msg.to_string().into_bytes()).must("a frame");
        self.stdin.write_all(&frame.to_bytes()).must("send");
    }

    /// The next message that `wanted` picks.
    fn until(&mut self, wanted: impl Fn(&Value) -> bool) -> Value {
        loop {
            let frame = read_frame(&mut self.stdout, Origin::Daemon)
                .must("read")
                .must("a message");
            let msg = serde_json::from_slice(frame.payload()).must("JSON");
            if wanted(&msg) {
                return msg;
            }
        }
    }

    fn ask(&mut self, m: &str) -> Value {
        self.send(&json!({"id": 1, "m": m, "p": {}}));
        self.until(|msg| msg["id"] == 1)["ok"].clone()
    }

    fn leave(mut self) {
        drop(self.stdin);
        self.ssh.wait().must("the bridge's ssh");
    }
}

/// Turns linger off again for the user of the `core.linger` test, whatever became of it.
struct LingerOff<'a>(&'a Server);

impl LingerOff<'_> {
    fn root(&self, command: &str) {
        let mut ssh = self.0.ssh(&format!("loginctl {command} zk-ssh-asks"));
        let args: Vec<_> = ssh
            .get_args()
            .map(|arg| {
                if arg == self.0.user {
                    "root".into()
                } else {
                    arg.to_owned()
                }
            })
            .collect();
        ssh = Command::new("ssh");
        let out = ssh.args(args).stdin(Stdio::null()).output().must("run ssh");
        assert!(
            out.status.success(),
            "{command}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

impl Drop for LingerOff<'_> {
    fn drop(&mut self) {
        self.root("disable-linger");
    }
}

/// AC-SSH-62, AC-SSH-63: the one click of a user whose programs logind ends. The core and the program that run are the ones
/// that stay: nothing is started again.
#[test]
fn one_request_keeps_what_runs_from_ending_at_logout() {
    let server = match Server::start("asks") {
        Ok(server) => server,
        Err(why) => return skip_without("ssh-server", &why),
    };
    let warned = json!(["logout_ends_terminals"]);

    // Started by somebody at the server: true for him as ever, and for the app that came over SSH it says what is. A server
    // may name one runtime dir for everybody (`/etc/environment` of GitHub's runners); his is the one logind made.
    let local = server.sh(&format!(
        "unset SSH_CONNECTION; export XDG_RUNTIME_DIR=/run/user/$(id -u); {}",
        server.zookeepr("project add --folder .")
    ));
    assert!(local.contains("\"ok\":true"), "{local}");
    let mut app = App::connect(&server);
    let status = zookeepr_testkit::wait_for("the warning", Duration::from_secs(10), || {
        let status = app.ask("core.status");
        (status["persistence"] == "degraded").then_some(status)
    });
    assert_eq!(status["warnings"], warned);
    app.leave();
    server.cli("core stop");

    let mut app = App::connect(&server);
    server
        .cli("terminal new -- /bin/sh -c 'echo $$ >../program.tmp; mv ../program.tmp ../program; exec sleep 1000000'");
    let before = app.ask("core.status");
    assert_eq!(
        (&before["persistence"], &before["warnings"]),
        (&json!("degraded"), &warned)
    );
    let core = server.sh(&format!("{IDENTITY}; id_of {}", before["pid"]));
    let program = zookeepr_testkit::wait_for("the terminal's program", Duration::from_secs(30), || {
        let look = format!(
            "{IDENTITY}; cd {}; test -f program && id_of $(cat program) || :",
            server.home
        );
        Some(server.sh(&look)).filter(|id| !id.is_empty())
    });

    let root = LingerOff(&server);
    let mut answer = app.ask("core.linger");
    if answer["state"] == "not_allowed" {
        // No polkit there: the user has an administrator type it, and asks again.
        assert_eq!(answer, json!({"state": "not_allowed"}));
        assert_eq!(app.ask("core.status")["persistence"], "degraded");
        root.root("enable-linger");
        answer = app.ask("core.linger");
    }
    assert_eq!(answer, json!({"state": "kept"}));
    assert_durable(&app.ask("core.status"));
    app.leave();
    // sleep: the observation itself, as above.
    std::thread::sleep(AFTER_LOGOUT);
    assert_eq!(server.running(&core, &program), ALIVE);
    assert_durable(&server.cli("core status"));
}
