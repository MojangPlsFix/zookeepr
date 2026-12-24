//! What becomes of a core and its terminals when the last login of its user ends (docs/spikes/f-ssh.md §2), over real
//! logins: `sshd` with PAM, logind and user managers, which the testkit's own `Sshd` has not. Each test signs in to a server
//! of `ZOOKEEPR_TEST_SSH_SERVER` (`ci/ssh-server.sh`, testing/E2E.md §5.3a), starts the static core there from an own `HOME`,
//! leaves, and looks again after the time a user manager lives on.
#![cfg(target_os = "linux")]

use std::fs;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use serde_json::Value;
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
        assert!(out.status.success(), "{}: `{script}`: {err}", self.user);
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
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

    /// A login with a bridge, which starts the core.
    fn bridge(&self) -> Child {
        let mut bridge = self.ssh(&self.zookeepr("core connect"));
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
