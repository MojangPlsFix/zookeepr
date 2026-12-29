//! A server that runs Windows (`docs/spikes/g-win-server.md`): the app's own code and a real core against Windows' own `sshd`
//! on this machine, which `ci/ssh-windows.ps1` prepared (capability `ssh-windows`, testing/E2E.md §5.3b). Every test has a
//! folder of its own in the profile of the user it signs in as.
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use serde_json::{Value, json};
use zookeepr_app::conn::{Before, Inbox, Item, Launch, Link};
use zookeepr_app::ssh_deploy::Ssh;
use zookeepr_app::ssh_remove::Removal;
use zookeepr_app::vm::server::{Destination, End, Server};
use zookeepr_app::vm::ssh_remove::Kept;
use zookeepr_app::vm::windows_setup::{public_key, text};
use zookeepr_app::wsl_deploy;
use zookeepr_proto::base64;
use zookeepr_proto::handshake::Welcome;
use zookeepr_proto::model::ServerKey;
use zookeepr_proto::msg::{DaemonMsg, Reply};
use zookeepr_testkit::{PATIENCE, bin_dir, eventually, skip_without};

const PLAIN: &str = "plain";
const ADMIN: &str = "admin";

/// One folder of a user there; the core in it is stopped at the end.
struct Pc {
    config: PathBuf,
    login: &'static str,
    /// Below the user's home; empty: where zookeepr belongs.
    root: String,
    /// The app was connected there before and only connects again.
    known: bool,
    /// Stands for the program for Linux, which goes nowhere.
    linux: PathBuf,
    /// The folder of the program for Windows.
    program: PathBuf,
}

impl Pc {
    fn new(login: &'static str, case: &str) -> Option<Pc> {
        let config = PathBuf::from(std::env::var_os("ZOOKEEPR_TEST_SSH_WINDOWS")?).join("config");
        let linux = std::env::temp_dir().join(format!("zk-linux-{}-{case}", std::process::id()));
        std::fs::write(&linux, "linux").expect("a stand-in");
        Some(Pc {
            config,
            login,
            root: format!(".zookeepr-home/zt{}{case}", std::process::id()),
            known: false,
            linux,
            program: bin_dir(),
        })
    }

    fn launch(&self) -> Launch {
        let server = Server {
            key: ServerKey::new("pc").expect("a key"),
            destination: Destination::new(self.login).expect("a destination"),
            name: None,
        };
        let mut launch = Launch::server(&server, false);
        let Some(Before::Server(ssh)) = launch.deploy.as_mut() else {
            panic!("a server's launch: {launch:?}")
        };
        *ssh = Ssh {
            options: vec!["-F".into(), self.config.clone().into()],
            bundle: self.linux.clone(),
            windows: Some(self.program.join("zookeepr.exe")),
            root: self.root.clone(),
            isolated: !self.root.is_empty(),
            known: self.known,
            agreed: !self.known,
            ..ssh.clone()
        };
        launch
    }

    /// Its folder, as this elevated test sees it.
    fn home(&self) -> PathBuf {
        let user = PathBuf::from(format!(r"C:\Users\zk{}", self.login));
        user.join(match self.root.as_str() {
            "" => r"AppData\Local\zookeepr".to_owned(),
            root => root.replace('/', "\\"),
        })
    }

    fn core_names(&self) -> Vec<String> {
        names(&self.home().join("core"))
    }

    /// `zookeepr.exe`'s folder there.
    fn key(&self) -> String {
        let program = self.program.join("zookeepr.exe");
        wsl_deploy::bundle(&program).expect("hash the program").key
    }

    fn connect(&self) -> App {
        App::connect(&self.launch()).unwrap_or_else(|end| {
            let program = self.home().join("core").join(self.key());
            panic!("{end:?}; {:?} in {:?}", names(&program), self.core_names())
        })
    }
}

impl Drop for Pc {
    fn drop(&mut self) {
        self.known = false;
        if self.home().join("run").exists()
            && let Ok(mut app) = App::connect(&self.launch())
        {
            app.stop();
        }
        let _ = std::fs::remove_file(&self.linux);
    }
}

macro_rules! pc {
    ($login:expr, $case:expr) => {
        match Pc::new($login, $case) {
            Some(pc) => pc,
            None => return skip_without("ssh-windows", "ZOOKEEPR_TEST_SSH_WINDOWS names no Windows server"),
        }
    };
}

fn names(dir: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut names: Vec<String> = entries
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// A connection with a core that answered.
struct App {
    link: Link,
    inbox: Inbox,
    installing: Vec<u8>,
    welcome: Box<Welcome>,
    next: u64,
}

impl App {
    fn connect(launch: &Launch) -> Result<App, End> {
        let start = Instant::now();
        let inbox = Inbox::default();
        let link = Link::spawn(launch, &inbox, 0, 1).expect("start the link");
        link.wire.hello_app("ssh:pc");
        let mut installing = Vec::new();
        loop {
            assert!(start.elapsed() < PATIENCE, "no welcome after {installing:?}");
            for incoming in inbox.drain() {
                match incoming.item {
                    Item::Installing(percent) => installing.push(percent),
                    Item::Why(end) => return Err(end),
                    Item::Msg(DaemonMsg::Welcome(welcome)) => {
                        eprintln!("welcome after {:?}", start.elapsed());
                        return Ok(App {
                            link,
                            inbox,
                            installing,
                            welcome,
                            next: 1,
                        });
                    }
                    _ => {}
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    fn ask(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        self.link.wire.request(self.next, method, params);
        let start = Instant::now();
        loop {
            for incoming in self.inbox.drain() {
                match incoming.item {
                    Item::Msg(DaemonMsg::Response(answer)) if answer.id == self.next => match answer.reply {
                        Reply::Ok(result) => return result,
                        other => panic!("{method}: {other:?}"),
                    },
                    Item::Ended(why) => panic!("{method}: the link ended: {why}"),
                    _ => {}
                }
            }
            assert!(start.elapsed() < PATIENCE, "no answer to {method}");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    /// A terminal that runs `argv` in the user's folder there; its id.
    fn run(&mut self, pc: &Pc, argv: &[&str]) -> String {
        let cwd = pc.home();
        self.ask("project.add", json!({"path": cwd, "folder": true}));
        let created = self.ask("terminal.new", json!({"cwd": cwd, "argv": argv}));
        created["id"].as_str().expect("an id").to_owned()
    }

    fn stop(&mut self) {
        self.link.wire.request(0, "core.stop", json!({"force": true}));
        eventually("the core to end", PATIENCE, || {
            self.inbox
                .drain()
                .into_iter()
                .any(|incoming| matches!(incoming.item, Item::Ended(_)))
        });
    }
}

/// AC-SSH-93: installed once and whole, and the core and what runs in it outlive the connection.
#[test]
fn a_windows_pc_gets_the_program_once_and_keeps_what_runs() {
    let pc = pc!(PLAIN, "a");
    let mut app = pc.connect();
    assert_eq!((app.installing.first(), app.installing.last()), (Some(&0), Some(&100)));
    assert_eq!(pc.core_names(), [pc.key()]);
    let terminal = app.run(&pc, &["ping", "-n", "900", "127.0.0.1"]);
    let pid = app.welcome.pid;
    // AC-SSH-99.
    assert!(
        app.welcome.warnings.iter().any(|w| w == "network_login"),
        "{:?}",
        app.welcome
    );
    drop(app);

    let mut again = pc.connect();
    assert_eq!(again.installing, [0; 0], "nothing is sent again");
    assert!(!again.link.administrator());
    assert_eq!(again.welcome.pid, pid, "the same core");
    let listed = again.ask("terminal.list", json!({}));
    let kept = listed
        .as_array()
        .and_then(|all| all.iter().find(|t| t["id"] == json!(terminal)));
    assert_eq!(kept.map(|t| &t["running"]), Some(&json!(true)), "{listed}");
    again.ask("terminal.close", json!({"id": terminal, "force": true}));
}

/// AC-SSH-93: a program that arrives damaged, or whose connection breaks, never gets its place.
#[test]
fn a_damaged_or_cut_program_gets_no_place() {
    let mut pc = pc!(PLAIN, "b");
    // The hashes are read once, so a byte that changes afterwards is one that changed on its way.
    let program = pc.linux.with_extension("program");
    copy_program(&pc.program, &program);
    pc.program = program.clone();
    let other = format!("{}x", pc.root);
    let root = std::mem::replace(&mut pc.root, other);
    pc.connect().stop();
    pc.root = root;
    let library = program.join("ghostty-vt.dll");
    let mut bytes = std::fs::read(&library).expect("the library");
    let middle = bytes.len() / 2;
    bytes[middle] ^= 1;
    std::fs::write(&library, &bytes).expect("a flipped bit");
    let Err(End::NotInstalled(why)) = App::connect(&pc.launch()) else {
        panic!("damaged, yet connected")
    };
    assert!(why.contains("damaged"), "{why}");
    assert_eq!(pc.core_names(), [""; 0]);
    bytes[middle] ^= 1;
    std::fs::write(&library, &bytes).expect("the library again");

    let inbox = Inbox::default();
    let link = Link::spawn(&pc.launch(), &inbox, 0, 1).expect("start the link");
    eventually("a part of the program", PATIENCE, || {
        let mut items = inbox.drain().into_iter().map(|incoming| incoming.item);
        items.any(|item| matches!(item, Item::Installing(percent) if percent >= 5))
    });
    drop(link);
    assert!(!pc.home().join("core").join(pc.key()).exists());
    let mut app = pc.connect();
    assert_eq!(app.installing.last(), Some(&100));
    app.stop();

    // Damaged where it lies: sent again. Windows lets go of it a moment after the last program ended.
    let installed = pc.home().join("core").join(pc.key()).join("ghostty-vt.dll");
    eventually("the stopped program to be free", PATIENCE, || {
        std::fs::write(&installed, "junk").is_ok()
    });
    assert_eq!(pc.connect().installing.last(), Some(&100));
    assert_eq!(std::fs::read(&installed).expect("the library there"), bytes);
    drop(pc);
    let _ = std::fs::remove_dir_all(program);
}

fn copy_program(from: &Path, to: &Path) {
    std::fs::create_dir_all(to.join("conpty/x64")).expect("a folder");
    for file in [
        "zookeepr.exe",
        "ghostty-vt.dll",
        "conpty/conpty.dll",
        "conpty/x64/OpenConsole.exe",
    ] {
        std::fs::copy(from.join(file), to.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
    }
}

/// AC-SSH-93: without a test's folder of its own it goes where an installed zookeepr has its copies, too.
#[test]
fn it_goes_into_the_users_own_programs() {
    let mut pc = pc!(PLAIN, "e");
    pc.root = String::new();
    let mut app = pc.connect();
    assert_eq!(pc.core_names(), [pc.key()]);
    app.stop();
}

/// AC-SSH-83, AC-SSH-25: what was removed there stays away until the user connects, and an older app runs the newer program.
#[test]
fn a_removed_program_stays_away_and_a_newer_one_stays() {
    let mut pc = pc!(PLAIN, "f");
    pc.known = true;
    assert_eq!(App::connect(&pc.launch()).err(), Some(End::Gone));
    assert!(!pc.home().exists());
    pc.known = false;
    pc.connect().stop();

    // A newer one, which the app at that computer may have put there, too. This app's own program is the bridge to it.
    let core = pc.home().join("core");
    let newer = "99.0.0-rc.1-0123abcd";
    copy_program(&core.join(pc.key()), &core.join(newer));
    // Names that no version has count for nothing.
    for other in ["100.0.0-RC.1-0123abcd", "100.0.0-0123ABCD", "100.0.0"] {
        std::fs::create_dir_all(core.join(other)).expect("a folder");
        std::fs::write(core.join(other).join("zookeepr.exe"), "no program").expect("a file");
    }
    let mut app = pc.connect();
    assert_eq!(app.installing, [0; 0]);
    let running = Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            &format!("(Get-Process -Id {}).Path", app.welcome.pid),
        ])
        .output()
        .expect("the core's program");
    let running = String::from_utf8_lossy(&running.stdout).into_owned();
    assert!(running.contains(newer), "{running}");
    app.stop();
}

/// AC-SSH-102: what lies beside the program, where Windows would load it from, never runs with it.
#[test]
fn a_planted_library_is_not_loaded() {
    let pc = pc!(ADMIN, "j");
    pc.connect().stop();
    let program = pc.home().join("core").join(pc.key());
    std::fs::write(program.join("version.dll"), "planted").expect("a library");
    let mut app = pc.connect();
    assert_eq!(app.installing.last(), Some(&100), "another folder takes its place");
    let there = names(&program);
    assert_eq!(there, ["conpty", "ghostty-vt.dll", "zookeepr.exe"]);
    // Nobody changes the program while it carries the connection.
    assert!(std::fs::write(program.join("ghostty-vt.dll"), "changed").is_err());
    app.stop();
}

/// AC-SSH-96, AC-SSH-97: files that are pasted, and folders that are typed, have the server's own paths.
#[test]
fn files_and_folders_are_its_own() {
    let pc = pc!(PLAIN, "g");
    let mut app = pc.connect();
    let terminal = app.run(&pc, &["ping", "-n", "900", "127.0.0.1"]);
    let part = json!({"id": terminal, "name": "a b.txt", "data": base64::encode(b"hello"), "total": 5, "last": true});
    let put = app.ask("terminal.put_part", part);
    let path = put["paths"][0].as_str().unwrap_or_else(|| panic!("{put}"));
    assert!(
        path.starts_with(r"C:\Users\zkplain\") && path.ends_with(".txt"),
        "{path}"
    );
    // It is the user's alone, so a program of his reads it.
    assert!(std::fs::read(path).is_err());
    let reads = format!("type {path} & ping -n 900 127.0.0.1 >nul");
    let reader = app.run(&pc, &["cmd", "/c", &reads]);
    let mut text = String::new();
    let start = Instant::now();
    while !text.contains("hello") {
        assert!(start.elapsed() < PATIENCE, "{text}");
        text = app.ask("terminal.read", json!({"id": reader})).to_string();
        std::thread::sleep(std::time::Duration::from_millis(50));
    }

    let folder = pc.home().join("Straße").join("zookeepr app");
    std::fs::create_dir_all(&folder).expect("a folder there");
    let typed = pc.home().join("stra").display().to_string();
    let answer = app.ask("fs.complete", json!({"prefix": typed}));
    assert_eq!(answer, json!([pc.home().join("Straße").display().to_string()]));
    let added = app.ask("project.add", json!({"path": folder, "folder": true}));
    assert_eq!(added["root"], json!(folder));
}

/// AC-SSH-98: zookeepr leaves with all it brought, also for an administrator, and an installed one stays.
#[test]
fn zookeepr_leaves_a_windows_pc() {
    for (login, case) in [(PLAIN, "h"), (ADMIN, "")] {
        let mut pc = pc!(login, case);
        if case.is_empty() {
            pc.root = String::new();
        }
        let near = pc.home().with_file_name("theirs.txt");
        let mut app = pc.connect();
        std::fs::write(&near, "mine").expect("a file beside it");
        app.run(&pc, &["ping", "-n", "900", "127.0.0.1"]);
        assert_eq!(Removal::default().run(&pc.launch()), Ok(()), "{login}");
        assert!(!pc.home().exists(), "{:?}", names(&pc.home()));
        assert_eq!(std::fs::read_to_string(&near).expect("the file beside it"), "mine");
        drop(app);
        pc.known = true;
        assert_eq!(App::connect(&pc.launch()).err(), Some(End::Gone));
        assert_eq!(Removal::default().run(&pc.launch()), Ok(()), "nothing there is fine");
        if case.is_empty() {
            let installed = pc.home().with_file_name("Programs").join("zookeepr");
            std::fs::create_dir_all(&installed).expect("an installation");
            std::fs::write(installed.join("zookeepr-app.exe"), "").expect("its program");
            assert_eq!(Removal::default().run(&pc.launch()), Err(Kept::Own));
            assert!(installed.join("zookeepr-app.exe").exists());
            std::fs::remove_dir_all(installed).expect("no installation");
            // One that runs from an unpacked folder keeps its history here.
            std::fs::create_dir_all(pc.home()).expect("its state");
            std::fs::write(pc.home().join("app.lock"), "").expect("its lock");
            assert_eq!(Removal::default().run(&pc.launch()), Err(Kept::Own));
            std::fs::remove_dir_all(pc.home()).expect("no state");
        }
    }
}

/// AC-SSH-101: the text that the user pastes, run by Windows PowerShell as he would, twice. This machine has the server, and
/// its users of the other tests have keys of their own.
#[test]
fn the_setup_lets_the_key_in_once() {
    let Some(pc) = Pc::new(ADMIN, "i") else {
        return skip_without("ssh-windows", "ZOOKEEPR_TEST_SSH_WINDOWS names no Windows server");
    };
    let file = std::fs::read_to_string(pc.config.with_file_name("key.pub")).expect("the public key");
    let key = public_key(&file).expect("a key");
    let keys = Path::new(r"C:\ProgramData\ssh\administrators_authorized_keys");
    let rule = || {
        let asked = Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                "(Get-NetFirewallRule -Name OpenSSH-Server-In-TCP).Profile",
            ])
            .output()
            .expect("the firewall rule");
        String::from_utf8_lossy(&asked.stdout).trim().to_owned()
    };
    // `ci/ssh-windows.ps1` left the service at a manual start, so the first run sets it up.
    let before = rule();
    for round in 0..2 {
        let run = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", "-"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn();
        let mut run = run.expect("PowerShell");
        let mut stdin = run.stdin.take().expect("its input");
        std::io::Write::write_all(&mut stdin, format!("{}\n\n", text(Some(&key))).as_bytes()).expect("the text");
        drop(stdin);
        let done = run.wait_with_output().expect("its end");
        let said = String::from_utf8_lossy(&done.stdout).into_owned();
        assert!(
            said.contains("Ready. Add this server")
                && said.contains("shows this fingerprint when it first connects: SHA256:"),
            "{said} {}",
            String::from_utf8_lossy(&done.stderr)
        );
        eprintln!("the rule was for {before}:\n{said}");
        assert_eq!(rule(), "Private");
        let narrowed = said.contains("now lets others in from private networks only");
        assert_eq!(narrowed, round == 0 && before != "Private", "{said}");
        assert!(
            said.contains("with the password of every account") && said.contains("as every administrator"),
            "{said}"
        );
        let there = std::fs::read_to_string(keys).expect("the keys");
        assert_eq!(there.matches(&key).count(), 1, "{there}");
    }
    let owner = Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            "(Get-Acl $env:ProgramData\\ssh\\administrators_authorized_keys).Sddl",
        ])
        .output()
        .expect("the owner");
    let owner = String::from_utf8_lossy(&owner.stdout).into_owned();
    assert!(
        owner.starts_with("O:BA") && owner.matches("(A;").count() == 2,
        "{owner}"
    );
}

/// AC-SSH-92: whatever shell `sshd` starts there. The setting is the machine's, so this is one test.
#[test]
fn every_default_shell_takes_the_command() {
    let pc = pc!(PLAIN, "c");
    const KEY: &str = r"HKLM\SOFTWARE\OpenSSH";
    let reg = |args: &[&str]| Command::new("reg").args(args).output().expect("reg").status.success();
    let shells = [
        r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
        r"C:\Program Files\PowerShell\7\pwsh.exe",
        r"C:\Program Files\Git\bin\bash.exe",
    ];
    let mut failed = Vec::new();
    for shell in shells {
        assert!(Path::new(shell).is_file(), "{shell}");
        assert!(reg(&["add", KEY, "/v", "DefaultShell", "/d", shell, "/f"]));
        if let Err(end) = App::connect(&pc.launch()) {
            failed.push((shell, end));
        }
    }
    assert!(reg(&["delete", KEY, "/v", "DefaultShell", "/f"]));
    assert!(failed.is_empty(), "{failed:?}");
}

/// AC-SSH-94: an administrator's login over SSH has all his rights. The core it starts has none of them, nor has what runs in
/// it, and the next such login finds that core.
#[test]
fn a_core_never_runs_with_administrator_rights() {
    let pc = pc!(ADMIN, "d");
    let mut app = pc.connect();
    let pid = app.welcome.pid;
    assert!(
        app.welcome.warnings.iter().any(|w| w == "network_login"),
        "{:?}",
        app.welcome
    );
    // The integrity level: 8192 is any program's, 12288 an administrator's.
    let levels = "whoami /groups | findstr S-1-16- & ping -n 900 127.0.0.1 >nul";
    let terminal = app.run(&pc, &["cmd", "/c", levels]);
    let mut text = String::new();
    eventually("the groups of a program in it", PATIENCE, || {
        text = app.ask("terminal.read", json!({"id": terminal})).to_string();
        text.contains("S-1-16-")
    });
    assert!(text.contains("S-1-16-8192"), "{text}");
    // AC-SSH-102.
    assert!(app.link.administrator());
    drop(app);

    let mut again = pc.connect();
    assert_eq!(again.welcome.pid, pid, "the same core");
    // One that starts now, for a login with all rights.
    let terminal = again.run(&pc, &["cmd", "/c", "net session & ping -n 900 127.0.0.1 >nul"]);
    eventually("the answer to what only an administrator may ask", PATIENCE, || {
        let text = again.ask("terminal.read", json!({"id": terminal})).to_string();
        // `net` answers in the system's language; the number of the error is the same in all.
        text.contains("System error 5")
    });
}
