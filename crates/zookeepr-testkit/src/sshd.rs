//! `Sshd` (testing/E2E.md §2.15): a Linux server for the SSH tests, on this machine and without a network: the
//! system's own `sshd`, run by the test's user on 127.0.0.1 with a home, a host key and a client of its own.
//!
//! - **The client** is [`Sshd::client_dir`]: a directory with an `ssh` to put first on a program's `PATH`. It is the
//!   system's `ssh` with a config, key and `known_hosts` in the server's root, so nothing reads or writes the user's
//!   `~/.ssh`. The server is [`HOST`] to it.
//! - **The login** has [`Sshd::home`] as `HOME`, a `PATH` of the system's directories and the shell of
//!   [`Sshd::shell`], started as sshd starts one (`<shell> -c "<command>"`).
//! - **Each connection** has an `sshd -i` of its own, as with systemd's `sshd.socket`: every change holds from the next
//!   connection on.
//! - **Not here**: passwords and second factors (sshd without root cannot check them), and logind, so nothing ends a
//!   login's processes. Those need a real server (`ci/ssh-server.sh`).
//!
//! `sshd` is a capability: a test that gets an error from [`Sshd::start`] ends with
//! `return skip_without("sshd", &why)`.

use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::os::fd::OwnedFd;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;

use crate::instance::{TMP_ROOTS, live, unique_base_in};
use crate::remove::remove_tree;
use crate::{Must, PATIENCE, eventually, procs, sh_quote, workspace_target};

/// What the client calls the server: the `<destination>` of `ssh`.
pub const HOST: &str = "box";

/// The `PATH` of a login.
const LOGIN_PATH: &str = "/usr/local/bin:/usr/bin:/bin";

pub struct Sshd {
    /// Everything of this server, its client included. Short, for the socket paths of a core on the server.
    root: PathBuf,
    keygen: PathBuf,
    user: String,
    at: SocketAddr,
    /// Where the client goes.
    via: SocketAddr,
    shell: PathBuf,
    env: Vec<(String, String)>,
    server: Arc<Server>,
    listening: Option<JoinHandle<()>>,
}

struct Server {
    program: PathBuf,
    root: PathBuf,
    off: AtomicBool,
    /// The connections' `sshd`s: pid and start time.
    sessions: Mutex<Vec<(u32, u64)>>,
}

impl Sshd {
    /// A server that listens, trusts the client's key and is known to the client. The error says what is missing.
    pub fn start() -> Result<Sshd, String> {
        if rustix::process::geteuid().is_root() {
            return Err("the test sshd runs as a normal user, and this is root".to_owned());
        }
        let fetched = workspace_target().join("sshd");
        let dirs = [
            Path::new("/usr/sbin"),
            Path::new("/usr/local/sbin"),
            Path::new("/usr/bin"),
            &fetched.join("usr/sbin"),
            &fetched.join("usr/bin"),
        ];
        let program = dirs
            .iter()
            .map(|dir| dir.join("sshd"))
            .find(|p| p.is_file())
            .ok_or("no sshd: install openssh-server, or run ci/fetch-sshd.sh (no sudo)")?;
        let (ssh, keygen) = (client_program("ssh")?, client_program("ssh-keygen")?);
        let user = printed(Command::new("id").arg("-un"))?;
        let version = printed(Command::new(&program).arg("-V"))?;
        let version =
            parse_version(&version).ok_or_else(|| format!("{}: no version in {version:?}", program.display()))?;

        let root = unique_base_in(Path::new(TMP_ROOTS));
        live().push(root.clone());
        for dir in ["home", "nobody", "server", "client"] {
            fs::create_dir(root.join(dir)).must(format!("create the server's {dir}"));
        }
        let at = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
        let mut sshd = Sshd {
            keygen,
            user,
            at,
            via: at,
            shell: PathBuf::from("/bin/bash"),
            env: Vec::new(),
            server: Arc::new(Server {
                program: program.clone(),
                root: root.clone(),
                off: AtomicBool::new(true),
                sessions: Mutex::default(),
            }),
            listening: None,
            root,
        };
        sshd.new_key("server/host_key");
        sshd.new_key("client/key");
        fs::copy(
            sshd.root.join("client/key.pub"),
            sshd.root.join("server/authorized_keys"),
        )
        .must("trust the key");
        fs::write(
            sshd.root.join("server/config"),
            server_config(&sshd.root, version, &helpers(&program)),
        )
        .must("write the sshd config");
        let config = sshd.root.join("client/config");
        script(
            &sshd.root.join("client/ssh"),
            &format!("exec {} -F {} \"$@\"\n", quote(&ssh), quote(&config)),
        );
        sshd.write_login();
        sshd.trust_host();
        sshd.power_on();
        Ok(sshd)
    }

    /// `$HOME` of whoever signs in.
    pub fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    /// The directory of the `ssh` that knows this server.
    pub fn client_dir(&self) -> PathBuf {
        self.root.join("client")
    }

    /// That `ssh`, without the test's environment.
    pub fn ssh(&self) -> Command {
        let mut cmd = Command::new(self.client_dir().join("ssh"));
        cmd.env_clear().env("PATH", LOGIN_PATH);
        cmd
    }

    /// Runs `command` on the server, with nothing on its stdin and no question asked.
    pub fn run(&self, command: &str) -> Output {
        self.ssh()
            .args(["-T", "-o", "BatchMode=yes", "--", HOST, command])
            .stdin(Stdio::null())
            .output()
            .must("run ssh")
    }

    /// Where the server listens: the target of a [`crate::relay::Relay`].
    pub fn addr(&self) -> SocketAddr {
        self.at
    }

    /// The client goes to `at` from now on: a relay's address.
    pub fn via(&mut self, at: SocketAddr) {
        self.via = at;
        self.write_client();
    }

    /// The login shell.
    pub fn shell(&mut self, shell: impl Into<PathBuf>) {
        self.shell = shell.into();
        self.write_login();
    }

    /// A variable of every login.
    pub fn env(&mut self, key: &str, value: &str) {
        self.env.push((key.to_owned(), value.to_owned()));
        self.write_login();
    }

    /// One more line of `sshd_config`; the first line for a keyword counts, and those of the kit come first.
    pub fn option(&self, line: &str) {
        let config = self.root.join("server/config");
        let text = fs::read_to_string(&config).must("read the sshd config");
        fs::write(&config, format!("{text}{line}\n")).must("write the sshd config");
    }

    /// The client no longer knows the server: `ssh` asks whether to trust it.
    pub fn forget_host(&self) {
        fs::write(self.known_hosts(), "").must("empty known_hosts");
    }

    /// The server has another host key than the client knows: `ssh` refuses.
    pub fn change_host_key(&self) {
        for file in ["server/host_key", "server/host_key.pub"] {
            fs::remove_file(self.root.join(file)).must("remove the host key");
        }
        self.new_key("server/host_key");
    }

    /// The fingerprint `ssh` shows for the server, `SHA256:…`.
    pub fn fingerprint(&self) -> String {
        let shown = printed(
            Command::new(&self.keygen)
                .arg("-lf")
                .arg(self.root.join("server/host_key.pub")),
        );
        let shown = shown.must("read the fingerprint");
        shown.split(' ').nth(1).must("a fingerprint").to_owned()
    }

    /// What `ssh` knows of servers.
    pub fn known_hosts(&self) -> PathBuf {
        self.root.join("client/known_hosts")
    }

    /// The client's key gets a passphrase: `ssh` asks for it.
    pub fn lock_key(&self, passphrase: &str) {
        let mut cmd = Command::new(&self.keygen);
        cmd.args(["-q", "-p", "-P", "", "-N", passphrase, "-f"]);
        printed(cmd.arg(self.root.join("client/key"))).must("lock the client's key");
    }

    /// The server no longer accepts the client's key: the sign-in fails.
    pub fn refuse_key(&self) {
        fs::write(self.root.join("server/authorized_keys"), "").must("empty authorized_keys");
    }

    /// The server's log: every connection and why one failed.
    pub fn log(&self) -> String {
        fs::read_to_string(self.root.join("server/log")).unwrap_or_default()
    }

    /// Kills the `sshd`s of every open connection; what the logins started goes on.
    pub fn kill_connections(&self) {
        let ppids = procs::ppids();
        let sessions = std::mem::take(&mut *self.server.sessions());
        // The one started here, and the one it forks for the user, which holds the connection.
        let of_a_session = |pid: u32| {
            sessions
                .iter()
                .any(|&(s, _)| s == pid || procs::descends(&ppids, pid, s))
        };
        let sshds: Vec<(u32, u64)> = ppids
            .keys()
            .filter(|&&pid| of_a_session(pid) && is_sshd(pid))
            .filter_map(|&pid| Some((pid, procs::start_time(pid)?)))
            .collect();
        for (pid, start) in sshds {
            procs::kill9(pid, start);
        }
    }

    /// As a server that is switched off: every process of it is gone, and nobody listens.
    pub fn power_off(&mut self) {
        self.server.off.store(true, Ordering::Release);
        // Ends the accept loop; it owns the listener.
        let _ = TcpStream::connect(self.at);
        if let Some(listening) = self.listening.take() {
            let _ = listening.join();
        }
        self.kill_connections();
        eventually("the server's processes to end", PATIENCE, || {
            procs::reap_orphans();
            let left = procs::scan(&self.root, false);
            for p in &left {
                procs::kill9(p.pid, p.stat.start);
            }
            left.iter().all(|p| !procs::alive(p.pid, p.stat.start))
        });
    }

    /// The server listens again, where it did before.
    pub fn power_on(&mut self) {
        let listener = TcpListener::bind(self.at).must("bind the server's port");
        let at = listener.local_addr().must("the server's address");
        if self.via == self.at {
            self.via = at;
        }
        self.at = at;
        self.write_client();
        self.server.off.store(false, Ordering::Release);
        let server = self.server.clone();
        self.listening = Some(std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                if server.off.load(Ordering::Acquire) {
                    break;
                }
                server.serve(stream);
            }
        }));
    }

    fn new_key(&self, name: &str) {
        let mut cmd = Command::new(&self.keygen);
        cmd.args(["-q", "-t", "ed25519", "-N", "", "-C", "zookeepr-testkit", "-f"]);
        printed(cmd.arg(self.root.join(name))).must("make a key");
    }

    fn trust_host(&self) {
        let key = fs::read_to_string(self.root.join("server/host_key.pub")).must("read the host key");
        fs::write(self.known_hosts(), format!("{HOST} {key}")).must("write known_hosts");
    }

    fn write_client(&self) {
        let dir = self.client_dir();
        let config = format!(
            "Host {HOST}\n  HostName {}\n  Port {}\n  User {}\n  HostKeyAlias {HOST}\n\
             Host *\n  IdentityFile {dir}/key\n  IdentitiesOnly yes\n  IdentityAgent none\n  UpdateHostKeys no\n  \
             UserKnownHostsFile {dir}/known_hosts\n  GlobalKnownHostsFile /dev/null\n",
            self.via.ip(),
            self.via.port(),
            self.user,
            dir = dir.display(),
        );
        fs::write(dir.join("config"), config).must("write the client's config");
    }

    /// What sshd runs for every login in place of the user's own shell, which is not the test's to choose.
    fn write_login(&self) {
        let mut text = String::from("unset SHLVL OLDPWD\n");
        for (key, value) in [
            ("HOME", self.home().display().to_string()),
            ("PATH", LOGIN_PATH.to_owned()),
        ]
        .into_iter()
        .chain([("SHELL", self.shell.display().to_string())])
        {
            text.push_str(&format!("export {key}={}\n", sh_quote(&value)));
        }
        for (key, value) in &self.env {
            text.push_str(&format!("export {key}={}\n", sh_quote(value)));
        }
        text.push_str(
            "cd \"$HOME\" || exit 1\n\
             [ -n \"${SSH_ORIGINAL_COMMAND+x}\" ] || exec \"$SHELL\" -l\n\
             command=$SSH_ORIGINAL_COMMAND\nunset SSH_ORIGINAL_COMMAND\nexec \"$SHELL\" -c \"$command\"\n",
        );
        script(&self.root.join("server/login"), &text);
    }
}

impl Drop for Sshd {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("sshd log:\n{}", self.log());
        }
        self.power_off();
        live().retain(|base| *base != self.root);
        remove_tree(&self.root);
    }
}

impl Server {
    fn sessions(&self) -> std::sync::MutexGuard<'_, Vec<(u32, u64)>> {
        self.sessions.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// One connection: `sshd -i` with the socket as stdin and stdout.
    fn serve(self: &Arc<Server>, stream: TcpStream) {
        let dir = self.root.join("server");
        let log = OpenOptions::new().create(true).append(true).open(dir.join("log"));
        let log = log.must("open the sshd log");
        let back = stream.try_clone().must("clone the connection");
        let mut cmd = Command::new(&self.program);
        cmd.args(["-i", "-e", "-f"])
            .arg(dir.join("config"))
            .env_clear()
            .env("PATH", LOGIN_PATH)
            .stdin(OwnedFd::from(stream))
            .stdout(OwnedFd::from(back))
            .stderr(log);
        let mut child = procs::spawn_owned(&mut cmd).must("start sshd -i");
        // The test holds no end of the connection: only sshd's exit closes it.
        drop(cmd);
        let session = (child.id(), procs::start_time(child.id()).unwrap_or_default());
        self.sessions().push(session);
        let server = self.clone();
        std::thread::spawn(move || {
            let _ = child.wait();
            procs::disown(child.id());
            server.sessions().retain(|s| *s != session);
        });
    }
}

/// Whether `pid` runs `sshd` or one of its helpers.
fn is_sshd(pid: u32) -> bool {
    let exe = fs::read_link(format!("/proc/{pid}/exe")).unwrap_or_default();
    exe.file_name()
        .is_some_and(|name| name.as_encoded_bytes().starts_with(b"sshd"))
}

/// `major.minor` of `OpenSSH_8.9p1 …`, wherever it stands: an sshd before 9.3 has no `-V` and prints it with its usage.
fn parse_version(text: &str) -> Option<(u32, u32)> {
    let (_, rest) = text.split_once("OpenSSH_")?;
    let (major, rest) = rest.split_once('.')?;
    let minor = rest.split(|c: char| !c.is_ascii_digit()).next()?;
    Some((major.parse().ok()?, minor.parse().ok()?))
}

/// The keyword and path of each program sshd calls that lies beside this sshd: one from an unpacked package would look
/// for them where the package installs them.
fn helpers(sshd: &Path) -> Vec<(&'static str, PathBuf)> {
    let prefix = sshd.ancestors().nth(2).unwrap_or(sshd);
    [("SshdSessionPath", "sshd-session"), ("SshdAuthPath", "sshd-auth")]
        .into_iter()
        .filter_map(|(keyword, name)| {
            let dirs = ["libexec/openssh", "lib/openssh", "lib/ssh"].iter();
            let found = dirs.map(|dir| prefix.join(dir).join(name)).find(|p| p.is_file())?;
            Some((keyword, found))
        })
        .collect()
}

fn server_config(root: &Path, version: (u32, u32), helpers: &[(&str, PathBuf)]) -> String {
    let dir = root.join("server");
    let dir = dir.display();
    // The user's own shell starts first and reads the files of the `HOME` it gets: an empty one.
    let mut config = format!(
        "HostKey {dir}/host_key\nAuthorizedKeysFile {dir}/authorized_keys\nForceCommand {dir}/login\n\
         SetEnv HOME={}\nPidFile none\nStrictModes no\nUsePAM no\nUseDNS no\nPermitUserRC no\nPrintMotd no\n\
         PasswordAuthentication no\nKbdInteractiveAuthentication no\nLogLevel VERBOSE\n",
        root.join("nobody").display()
    );
    // From 9.8 on, some failed sign-ins shut the client's address out for a while: all tests share one.
    if version >= (9, 8) {
        config.push_str("PerSourcePenalties no\n");
        for (keyword, path) in helpers {
            config.push_str(&format!("{keyword} {}\n", path.display()));
        }
    }
    config
}

/// `name` on the test's `PATH`.
fn client_program(name: &str) -> Result<PathBuf, String> {
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
        .ok_or_else(|| format!("no {name}: install openssh-client (openssh-clients)"))
}

/// What `cmd` prints on both streams, without the last newline; the error when it cannot run or prints nothing at all
/// and fails.
fn printed(cmd: &mut Command) -> Result<String, String> {
    let program = cmd.get_program().to_owned();
    let failed = |why: &dyn std::fmt::Display| format!("{}: {why}", OsStr::to_string_lossy(&program));
    let out = cmd.stdin(Stdio::null()).output().map_err(|e| failed(&e))?;
    let text = [out.stdout, out.stderr].concat();
    let text = String::from_utf8_lossy(&text).trim_end().to_owned();
    if out.status.success() || text.contains("OpenSSH_") {
        Ok(text)
    } else {
        Err(failed(&format_args!("{}: {text}", out.status)))
    }
}

fn quote(path: &Path) -> String {
    sh_quote(&path.display().to_string())
}

/// An executable `sh` script, replaced as a whole: a connection may be starting it.
fn script(path: &Path, body: &str) {
    use std::io::Write as _;
    let tmp = path.with_extension("tmp");
    let _ = fs::remove_file(&tmp);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o755)
        .open(&tmp)
        .must("create a script");
    file.write_all(format!("#!/bin/sh\n{body}").as_bytes())
        .must("write a script");
    drop(file);
    fs::rename(&tmp, path).must("publish a script");
}
