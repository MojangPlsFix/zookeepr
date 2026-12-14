//! Real-PTY tests of the shell integration scripts (M1.T12; AC-SHELL-01 … 14, 16): each shell that is installed
//! runs interactively on a PTY with the integration the spawn plan builds, and the raw output is checked for
//! OSC 7 and OSC 133 and for the user's own hooks. Shells that are not installed are covered by the
//! script-content unit tests in `env/shell_integration.rs`; the Windows-only rows (cmd, Windows PowerShell,
//! pwsh UTF-8 console) need the ConPTY runner.
//!
//! Every test runs on a temp `HOME`; the scripts go to a temp core dir. A step ends when the next prompt is on
//! screen (the next `133;B`), so nothing waits on the clock.
#![cfg(target_os = "linux")]

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant};

use zookeepr::env::shell_integration;
use zookeepr::pty::{Exit, Pty, Size, Spawn};
use zookeepr::term::spawn::{self, EnvFacts, Lookup, Os, Program, ShellFacts};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::EnvId;
use zookeepr_vt::{Hooks, Terminal};

const SIZE: Size = Size { cols: 120, rows: 24 };
const PATIENCE: Duration = Duration::from_secs(5);
const BUILD_DIR: &str = "0.0.0-test0000";

/// A per-test directory: `HOME`, the core dir and the terminal's `bin` dir.
struct Temp(PathBuf);

impl Temp {
    fn new() -> Temp {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("zk-shint-{}-{n}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        let temp = Temp(fs::canonicalize(path).unwrap());
        fs::create_dir_all(temp.home()).unwrap();
        fs::create_dir_all(temp.bin_dir()).unwrap();
        let cli = temp.bin_dir().join("zookeepr");
        fs::write(&cli, "#!/bin/sh\necho zookeepr\n").unwrap();
        fs::set_permissions(&cli, fs::Permissions::from_mode(0o755)).unwrap();
        temp
    }

    fn home(&self) -> PathBuf {
        self.0.join("home")
    }

    fn bin_dir(&self) -> PathBuf {
        self.0.join("bin")
    }

    fn core(&self) -> PathBuf {
        self.0.join("zk-home").join("core").join(BUILD_DIR)
    }

    fn shell_dir(&self) -> PathBuf {
        shell_integration::shell_dir(&self.core())
    }

    /// Writes `name` under `HOME`.
    fn write_home(&self, name: &str, content: &str) {
        let path = self.home().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    /// Every regular file under `HOME`, with its bytes.
    fn home_files(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        fn walk(dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(&path, out);
                } else {
                    out.insert(path.clone(), fs::read(&path).unwrap());
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(&self.home(), &mut out);
        out
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct RealFs;

impl Lookup for RealFs {
    fn is_file(&self, path: &Path) -> bool {
        path.is_file()
    }

    fn find(&self, _: &str) -> Option<PathBuf> {
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shell {
    Bash,
    Zsh,
    Fish,
    Pwsh,
}

const ALL: [Shell; 4] = [Shell::Bash, Shell::Zsh, Shell::Fish, Shell::Pwsh];

impl Shell {
    fn name(self) -> &'static str {
        match self {
            Shell::Bash => "bash",
            Shell::Zsh => "zsh",
            Shell::Fish => "fish",
            Shell::Pwsh => "pwsh",
        }
    }

    /// The installed program, if any.
    fn path(self) -> Option<PathBuf> {
        std::env::split_paths(&std::env::var_os("PATH")?)
            .map(|dir| dir.join(self.name()))
            .find(|path| path.is_file())
    }

    fn cd(self, dir: &Path) -> String {
        match self {
            Shell::Pwsh => format!("Set-Location '{}'", dir.display()),
            _ => format!("cd '{}'", dir.display()),
        }
    }

    fn ok(self) -> &'static str {
        match self {
            Shell::Pwsh => "$true",
            _ => "true",
        }
    }

    fn fail(self) -> &'static str {
        match self {
            Shell::Pwsh => "/bin/sh -c 'exit 3'",
            _ => "false",
        }
    }

    fn fail_code(self) -> &'static str {
        match self {
            Shell::Pwsh => "D3",
            _ => "D1",
        }
    }

    /// Prints `FIRST=<first PATH entry> CMD=<where zookeepr resolves>`.
    fn path_probe(self) -> &'static str {
        match self {
            Shell::Bash | Shell::Zsh => "echo FIRST=${PATH%%:*} CMD=$(command -v zookeepr)",
            Shell::Fish => "echo FIRST=$PATH[1] CMD=(command -v zookeepr)",
            Shell::Pwsh => "\"FIRST=$($env:PATH.Split(':')[0]) CMD=$((Get-Command zookeepr).Source)\"",
        }
    }
}

/// What the terminal printed, as raw bytes.
#[derive(Default)]
struct Output {
    bytes: Mutex<Vec<u8>>,
    grew: Condvar,
}

impl Output {
    fn push(&self, chunk: &[u8]) {
        self.bytes.lock().unwrap().extend_from_slice(chunk);
        self.grew.notify_all();
    }

    /// Waits until the bytes from `from` on satisfy `done`; returns them.
    fn wait(&self, from: usize, what: &str, done: impl Fn(&[u8]) -> bool) -> Vec<u8> {
        let deadline = Instant::now() + PATIENCE;
        let mut bytes = self.bytes.lock().unwrap();
        loop {
            if done(&bytes[from..]) {
                return bytes[from..].to_vec();
            }
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(
                !left.is_zero(),
                "no {what} within {PATIENCE:?}; got {:?}",
                String::from_utf8_lossy(&bytes[from..])
            );
            bytes = self.grew.wait_timeout(bytes, left).unwrap().0;
        }
    }
}

/// The OSC 7 and OSC 133 sequences in `bytes`, in order, as short tokens: `A`, `B`, `C`, `D<code>`, `cwd:<decoded
/// path>`.
fn marks(bytes: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < bytes.len() {
        if bytes[i] != 0x1b || bytes[i + 1] != b']' {
            i += 1;
            continue;
        }
        let start = i + 2;
        let Some(len) = bytes[start..].iter().position(|b| *b == 0x07 || *b == 0x1b) else {
            break;
        };
        let payload = String::from_utf8_lossy(&bytes[start..start + len]).into_owned();
        i = start + len;
        if let Some(mark) = payload.strip_prefix("133;") {
            // Parameters after the mark (fish 4 sends `A;click_events=1`, `C;cmdline_url=…`) are not ours.
            out.push(match mark.split_once(';') {
                Some(("D", code)) => format!("D{code}"),
                Some((mark, _)) => mark.to_owned(),
                None => mark.to_owned(),
            });
        } else if let Some(uri) = payload.strip_prefix("7;file://") {
            let path = &uri[uri.find('/').expect("OSC 7 without a path")..];
            out.push(format!("cwd:{}", percent_decode(path)));
        }
    }
    out
}

fn percent_decode(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            out.push(u8::from_str_radix(&path[i + 1..i + 3], 16).expect("hex escape"));
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).expect("UTF-8 path")
}

/// `needles` appear in `tokens` in this order (other tokens may be between).
fn assert_in_order(tokens: &[String], needles: &[&str]) {
    let mut rest = tokens.iter();
    for needle in needles {
        assert!(
            rest.any(|token| token == needle),
            "{needle} missing or out of order in {tokens:?} (wanted {needles:?})"
        );
    }
}

fn count(haystack: &[u8], needle: &str) -> usize {
    String::from_utf8_lossy(haystack).matches(needle).count()
}

fn position(haystack: &[u8], needle: &str) -> usize {
    String::from_utf8_lossy(haystack)
        .find(needle)
        .unwrap_or_else(|| panic!("{needle:?} not in {:?}", String::from_utf8_lossy(haystack)))
}

/// How a terminal is started.
struct Options {
    shell: PathBuf,
    /// The shell integration switch.
    integrated: bool,
    /// A login shell (the default and configured shell on Unix).
    login: bool,
    /// Extra variables of the daemon's environment.
    daemon_env: Vec<(&'static str, String)>,
}

impl Options {
    fn new(shell: PathBuf) -> Options {
        Options {
            shell,
            integrated: true,
            login: true,
            daemon_env: Vec::new(),
        }
    }
}

struct Rig {
    temp: Temp,
    pty: Option<Pty>,
    output: Arc<Output>,
    exit: mpsc::Receiver<Exit>,
    input: mpsc::Sender<Vec<u8>>,
    pub argv: Vec<OsString>,
    pub env: Vec<(OsString, OsString)>,
    /// How much output the last step consumed.
    cursor: usize,
}

impl Rig {
    fn start(temp: Temp, options: &Options) -> Rig {
        let terminal = TerminalId::from_u32(1);
        let socket = temp.0.join("zk.sock");
        let bin_dir = temp.bin_dir();
        let facts = EnvFacts {
            os: Os::Unix,
            terminal: &terminal,
            env: &EnvId::Native,
            socket: &socket,
            bin_dir: &bin_dir,
        };
        let mut base: Vec<(OsString, OsString)> = vec![
            ("PATH".into(), std::env::var_os("PATH").unwrap()),
            ("HOME".into(), temp.home().into()),
            ("LANG".into(), "C.UTF-8".into()),
        ];
        base.extend(options.daemon_env.iter().map(|(k, v)| (k.into(), v.into())));
        let mut env = spawn::env(base, &facts);
        let shell_dir = options.integrated.then(|| {
            let dir = temp.shell_dir();
            shell_integration::ensure(&dir).unwrap();
            dir
        });
        let shell_facts = ShellFacts {
            os: Os::Unix,
            configured: Some(&options.shell),
            passwd_shell: None,
        };
        let argv = if options.login {
            spawn::launch_integrated(Program::Shell, &shell_facts, &RealFs, shell_dir.as_deref(), &mut env)
                .unwrap()
                .argv
        } else {
            // Not a plan the daemon makes on Unix: a non-login shell of a kind with an integration.
            let argv = vec![options.shell.clone().into_os_string()];
            match (
                shell_dir.as_deref(),
                shell_integration::kind_of(Os::Unix, argv[0].as_os_str()),
            ) {
                (Some(dir), Some(kind)) => shell_integration::inject(kind, Os::Unix, false, dir, argv, &mut env),
                _ => argv,
            }
        };
        let output = Arc::new(Output::default());
        let (exit_tx, exit) = mpsc::channel();
        let (input, queued) = mpsc::channel::<Vec<u8>>();
        let sink = Arc::clone(&output);
        // Like the daemon's VT: it answers the queries a shell sends at startup (fish 4 waits for the DA reply).
        let replies = input.clone();
        let mut vt = Terminal::new(
            SIZE.cols,
            SIZE.rows,
            Hooks::new().on_write_pty(move |bytes| {
                let _ = replies.send(bytes.to_vec());
            }),
        )
        .unwrap();
        let spec = Spawn {
            argv: argv.clone(),
            cwd: temp.home(),
            env: env.clone(),
            size: SIZE,
        };
        let pty = Pty::spawn(
            &spec,
            move |chunk: &[u8]| {
                vt.write(chunk);
                sink.push(chunk);
            },
            move |exit| {
                let _ = exit_tx.send(exit);
            },
            queued,
        )
        .unwrap();
        Rig {
            temp,
            pty: Some(pty),
            output,
            exit,
            input,
            argv,
            env,
            cursor: 0,
        }
    }

    fn env_var(&self, name: &str) -> Option<String> {
        self.env
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.to_string_lossy().into_owned())
    }

    /// Waits for the first prompt; returns everything printed before it ended.
    fn first_prompt(&mut self) -> Vec<u8> {
        self.step_from(0, "first prompt", |bytes| marks(bytes).iter().any(|m| m == "B"))
    }

    fn step_from(&mut self, from: usize, what: &str, done: impl Fn(&[u8]) -> bool) -> Vec<u8> {
        let out = self.output.wait(from, what, done);
        self.cursor = from + out.len();
        out
    }

    /// Types `line` and waits for the prompt that follows its output; returns what was printed meanwhile.
    fn run(&mut self, line: &str) -> Vec<u8> {
        let from = self.cursor;
        self.input.send(format!("{line}\r").into_bytes()).unwrap();
        // The echo of the line, then everything up to the prompt after it.
        self.step_from(from, line, |bytes| {
            let tokens = marks(bytes);
            tokens.iter().position(|t| t == "C" || t.starts_with('D')).is_some()
                && tokens.last().is_some_and(|t| t == "B")
                && tokens.iter().filter(|t| *t == "B").count() >= 1
                && tokens.iter().rposition(|t| t == "A") > tokens.iter().position(|t| t == "C" || t.starts_with('D'))
        })
    }

    /// Like [`Rig::run`] for a line that prints `marker` and for shells without integration: waits for `marker`
    /// in the output.
    fn run_until(&mut self, line: &str, marker: &str) -> Vec<u8> {
        let from = self.cursor;
        self.input.send(format!("{line}\r").into_bytes()).unwrap();
        self.step_from(from, marker, |bytes| {
            count(bytes, marker) > count(line.as_bytes(), marker)
        })
    }

    fn exit(&mut self) -> Exit {
        self.input.send(b"exit 0\r".to_vec()).unwrap();
        let exit = self.exit.recv_timeout(PATIENCE).expect("the shell did not exit");
        self.pty.take();
        exit
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        if let Some(pty) = self.pty.take() {
            let mut kill = pty.kill(Instant::now());
            kill.poll(kill.deadline());
        }
    }
}

fn start(shell: Shell, setup: impl FnOnce(&Temp)) -> Option<(Rig, Shell)> {
    let path = shell.path()?;
    let temp = Temp::new();
    if shell == Shell::Zsh {
        // Without any startup file zsh offers its new-user menu.
        temp.write_home(".zshrc", "# zsh rc\n");
    }
    setup(&temp);
    Some((Rig::start(temp, &Options::new(path)), shell))
}

/// fish 4.0 and later send OSC 7 and OSC 133 themselves.
fn fish_marks_itself(shell: Shell) -> bool {
    if shell != Shell::Fish {
        return false;
    }
    let out = std::process::Command::new(shell.path().unwrap())
        .arg("--version")
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    text.rsplit(' ')
        .next()
        .and_then(|version| version.split('.').next())
        .and_then(|major| major.trim().parse::<u32>().ok())
        .is_some_and(|major| major >= 4)
}

fn installed() -> Vec<Shell> {
    ALL.into_iter().filter(|shell| shell.path().is_some()).collect()
}

/// The marks of one shell through the whole cycle (AC-SHELL-01 … 04).
fn osc7_133(shell: Shell) {
    let Some((mut rig, _)) = start(shell, |_| {}) else {
        return;
    };
    let first = marks(&rig.first_prompt());
    assert_in_order(&first, &["A", "B"]);
    assert_eq!(
        first.iter().rev().find(|t| t.starts_with("cwd:")),
        Some(&format!("cwd:{}", rig.temp.home().display()))
    );

    let tokens = marks(&rig.run(&shell.cd(Path::new("/tmp"))));
    assert_in_order(&tokens, &["C", "D0", "A", "B"]);
    assert_eq!(
        tokens.iter().rev().find(|t| t.starts_with("cwd:")).map(String::as_str),
        Some("cwd:/tmp"),
        "{tokens:?}"
    );

    let tokens = marks(&rig.run(shell.ok()));
    assert_eq!(
        tokens.iter().filter(|t| t.starts_with('D')).collect::<Vec<_>>(),
        ["D0"],
        "{tokens:?}"
    );
    assert_in_order(&tokens, &["C", "D0", "A", "B"]);

    let tokens = marks(&rig.run(shell.fail()));
    assert_in_order(&tokens, &["C", shell.fail_code(), "A", "B"]);
    assert_eq!(rig.exit().code, Some(0));
}

/// AC-SHELL-01.
#[test]
fn bash_osc7_133() {
    let temp_for_argv = Temp::new();
    let path = Shell::Bash.path().expect("bash is required");
    let mut env = Vec::new();
    let argv = spawn::launch_integrated(
        Program::Shell,
        &ShellFacts {
            os: Os::Unix,
            configured: Some(&path),
            passwd_shell: None,
        },
        &RealFs,
        Some(&temp_for_argv.shell_dir()),
        &mut env,
    )
    .unwrap()
    .argv;
    let rcfile = temp_for_argv.shell_dir().join("zookeepr.bash");
    assert!(
        argv.windows(2)
            .any(|pair| pair[0] == "--rcfile" && pair[1] == rcfile.as_os_str()),
        "{argv:?}"
    );
    osc7_133(Shell::Bash);
}

/// AC-SHELL-02.
#[test]
fn zsh_osc7_133() {
    let Some((rig, _)) = start(Shell::Zsh, |temp| temp.write_home("zdot/.zshrc", "")) else {
        return;
    };
    let shell_dir = rig.temp.shell_dir();
    assert_eq!(rig.env_var("ZDOTDIR").as_deref(), shell_dir.join("zsh").to_str());
    assert_eq!(
        rig.env_var("ZOOKEEPR_USER_ZDOTDIR").as_deref(),
        Some(""),
        "no user ZDOTDIR"
    );
    drop(rig);
    osc7_133(Shell::Zsh);
}

/// AC-SHELL-03 (when fish is installed).
#[test]
fn fish_osc7_133() {
    osc7_133(Shell::Fish);
}

/// AC-SHELL-04, pwsh on Linux (when installed).
#[test]
fn pwsh_osc7_133() {
    osc7_133(Shell::Pwsh);
}

/// AC-SHELL-06: a cwd with non-ASCII characters and spaces arrives exactly.
#[test]
fn non_ascii_cwd_all_shells() {
    for shell in installed() {
        let (mut rig, _) = start(shell, |_| {}).unwrap();
        let dir = rig.temp.0.join("zk-ü 空 白");
        fs::create_dir_all(&dir).unwrap();
        rig.first_prompt();
        let tokens = marks(&rig.run(&shell.cd(&dir)));
        assert_eq!(
            tokens.iter().rev().find(|t| t.starts_with("cwd:")),
            Some(&format!("cwd:{}", dir.display())),
            "{shell:?}: {tokens:?}"
        );
    }
}

fn bash_has_array_prompt_command() -> bool {
    let out = std::process::Command::new(Shell::Bash.path().unwrap())
        .args(["-c", "echo ${BASH_VERSINFO[0]} ${BASH_VERSINFO[1]}"])
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    let mut parts = text.split_whitespace().map(|n| n.parse::<u32>().unwrap());
    (parts.next().unwrap(), parts.next().unwrap()) >= (5, 1)
}

/// AC-SHELL-07: the user's `PROMPT_COMMAND` (string or array) and `PS1` survive.
#[test]
fn bash_user_prompt_command_preserved() {
    let mut forms = vec!["PROMPT_COMMAND='echo USERHOOK'"];
    if bash_has_array_prompt_command() {
        forms.push("PROMPT_COMMAND=('echo USERHOOK')");
    }
    for form in forms {
        let (mut rig, _) = start(Shell::Bash, |temp| {
            temp.write_home(".bashrc", &format!("{form}\nPS1='USERPS1$ '\n"));
            temp.write_home(".bash_profile", "[ -f ~/.bashrc ] && . ~/.bashrc\n");
        })
        .unwrap();
        let first = rig.first_prompt();
        assert_eq!(count(&first, "USERHOOK"), 1, "{form}: {first:?}");
        for line in ["true", "false"] {
            let out = rig.run(line);
            assert_eq!(count(&out, "USERHOOK"), 1, "{form}: {out:?}");
            assert_eq!(count(&out, "USERPS1$ "), 1, "{form}: {out:?}");
            let tokens = marks(&out);
            assert_in_order(
                &tokens,
                &["C", "D0", "A", "B"].map(|t| if line == "false" && t == "D0" { "D1" } else { t }),
            );
            assert!(
                position(&out, "USERHOOK") < position(&out, "\x1b]133;A"),
                "{form}: the user's hook runs before the prompt"
            );
            assert!(position(&out, "\x1b]133;A") < position(&out, "USERPS1$ "), "{form}");
            assert!(position(&out, "USERPS1$ ") < position(&out, "\x1b]133;B"), "{form}");
        }
        // The user's hook still sees the exit status of the command before it.
        assert_eq!(rig.exit().code, Some(0));
    }
}

/// AC-SHELL-08: the user's `ZDOTDIR` and hooks.
#[test]
fn zsh_user_zdotdir_and_hooks_preserved() {
    let Some(zsh) = Shell::Zsh.path() else {
        return;
    };
    let temp = Temp::new();
    let zdot = temp.home().join("zdot");
    temp.write_home("zdot/.zshenv", "echo MARK_ZSHENV\n");
    temp.write_home("zdot/.zprofile", "echo MARK_ZPROFILE\n");
    temp.write_home(
        "zdot/.zshrc",
        "echo MARK_ZSHRC\nprecmd() { print USERHOOK }\nautoload -Uz add-zsh-hook\nmy_chpwd() { print CHPWD_HOOK }\nadd-zsh-hook chpwd my_chpwd\n",
    );
    let mut options = Options::new(zsh.clone());
    let zdot_str = zdot.to_str().unwrap().to_owned();
    options.daemon_env = vec![("ZDOTDIR", zdot_str.clone())];
    let mut rig = Rig::start(temp, &options);
    assert_eq!(rig.env_var("ZOOKEEPR_USER_ZDOTDIR").as_deref(), Some(zdot_str.as_str()));
    let first = rig.first_prompt();
    for marker in ["MARK_ZSHENV", "MARK_ZPROFILE", "MARK_ZSHRC"] {
        assert_eq!(
            count(&first, marker),
            1,
            "{marker}: {:?}",
            String::from_utf8_lossy(&first)
        );
    }
    assert_eq!(count(&first, "USERHOOK"), 1);
    let out = rig.run("cd /tmp");
    assert_eq!(count(&out, "CHPWD_HOOK"), 1, "{:?}", String::from_utf8_lossy(&out));
    assert_eq!(count(&out, "USERHOOK"), 1);
    let out = rig.run_until("echo ZD=$ZDOTDIR", &format!("ZD={zdot_str}"));
    assert_eq!(count(&out, &format!("ZD={zdot_str}")), 1);
    rig.exit();

    // Without a user ZDOTDIR the variable is gone again and $HOME/.zshrc runs once.
    let temp = Temp::new();
    temp.write_home(".zshrc", "echo MARK_HOME_ZSHRC\n");
    let mut rig = Rig::start(temp, &Options::new(zsh));
    let first = rig.first_prompt();
    assert_eq!(count(&first, "MARK_HOME_ZSHRC"), 1);
    let out = rig.run_until("echo Z=${+ZDOTDIR}", "Z=0");
    assert_eq!(count(&out, "Z=0"), 1);
    rig.exit();
}

/// AC-SHELL-09 (when fish is installed).
#[test]
fn fish_user_prompt_preserved() {
    let Some(fish) = Shell::Fish.path() else {
        return;
    };
    let temp = Temp::new();
    temp.write_home(
        ".config/fish/config.fish",
        "function fish_prompt; echo -n 'USERPROMPT> '; end\n",
    );
    let mut options = Options::new(fish);
    options.daemon_env = vec![("XDG_DATA_DIRS", "/zk-a:/zk-b".to_owned())];
    let mut rig = Rig::start(temp, &options);
    let first = rig.first_prompt();
    assert!(position(&first, "\x1b]133;A") < position(&first, "USERPROMPT> "));
    assert!(position(&first, "USERPROMPT> ") < position(&first, "\x1b]133;B"));
    let out = rig.run("cd /tmp");
    assert_eq!(
        marks(&out)
            .iter()
            .rev()
            .find(|t| t.starts_with("cwd:"))
            .map(String::as_str),
        Some("cwd:/tmp")
    );
    let dirs = format!("{}:/zk-a:/zk-b", rig.temp.shell_dir().display());
    let out = rig.run_until("echo DIRS=$XDG_DATA_DIRS", &format!("DIRS={dirs}"));
    assert!(count(&out, &format!("DIRS={dirs}")) >= 1);
}

/// AC-SHELL-10, pwsh on Linux (when installed).
#[test]
fn pwsh_user_prompt_preserved() {
    let Some(pwsh) = Shell::Pwsh.path() else {
        return;
    };
    let temp = Temp::new();
    temp.write_home(
        ".config/powershell/Microsoft.PowerShell_profile.ps1",
        "function prompt { 'USERPROMPT> ' }\n",
    );
    let mut rig = Rig::start(temp, &Options::new(pwsh));
    let first = rig.first_prompt();
    assert!(position(&first, "\x1b]133;A") < position(&first, "USERPROMPT> "));
    assert!(position(&first, "USERPROMPT> ") < position(&first, "\x1b]133;B"));
    let out = rig.run("Set-Location /tmp");
    assert_eq!(
        marks(&out)
            .iter()
            .rev()
            .find(|t| t.starts_with("cwd:"))
            .map(String::as_str),
        Some("cwd:/tmp")
    );
}

/// The files a first interactive start of `shell` leaves under a temp `HOME` that has `existing`, relative to it.
/// Shells write some on their own (history, completion caches and dumps, fish's `config.fish` and
/// `fish_variables`); which ones depends on the version, so the plain run is the baseline.
fn files_after_start(shell: Shell, integrated: bool) -> (Rig, std::collections::BTreeSet<PathBuf>) {
    let temp = Temp::new();
    temp.write_home("existing.txt", "keep me\n");
    if shell == Shell::Zsh {
        temp.write_home(".zshenv", "# existing\n");
        temp.write_home(".zshrc", "# existing\n");
    }
    let mut options = Options::new(shell.path().unwrap());
    options.integrated = integrated;
    let mut rig = Rig::start(temp, &options);
    if integrated {
        rig.first_prompt();
    } else {
        rig.run_until("echo READY_42", "READY_42");
    }
    assert_eq!(rig.exit().code, Some(0));
    let home = rig.temp.home();
    let files = rig
        .temp
        .home_files()
        .into_keys()
        .map(|path| path.strip_prefix(&home).unwrap().to_owned())
        .collect();
    (rig, files)
}

/// AC-SHELL-11: scripts in the versioned dir, user files untouched.
#[test]
fn scripts_in_versioned_dir_rc_untouched() {
    for shell in installed() {
        let (_plain, baseline) = files_after_start(shell, false);
        let (rig, after) = files_after_start(shell, true);
        let shell_dir = rig.temp.shell_dir();
        for script in shell_integration::SCRIPTS {
            assert_eq!(
                fs::read_to_string(shell_dir.join(script.path)).unwrap(),
                script.content,
                "{shell:?}: {}",
                script.path
            );
        }
        assert!(shell_dir.starts_with(rig.temp.core()));
        // The pre-existing files are byte-identical.
        let home = rig.temp.home();
        assert_eq!(fs::read_to_string(home.join("existing.txt")).unwrap(), "keep me\n");
        if shell == Shell::Zsh {
            assert_eq!(fs::read_to_string(home.join(".zshenv")).unwrap(), "# existing\n");
            assert_eq!(fs::read_to_string(home.join(".zshrc")).unwrap(), "# existing\n");
        }
        // Nothing appears that the same shell does not write by itself: no rc file, no cache entry of ours.
        let extra: Vec<&PathBuf> = after.difference(&baseline).collect();
        assert_eq!(
            extra,
            Vec::<&PathBuf>::new(),
            "{shell:?}: files created because of the integration"
        );
        let ours: Vec<&PathBuf> = after
            .iter()
            .filter(|path| path.to_string_lossy().contains("zookeepr"))
            .collect();
        assert_eq!(
            ours,
            Vec::<&PathBuf>::new(),
            "{shell:?}: nothing of ours under HOME (cache dirs included)"
        );
    }
}

/// AC-SHELL-12: bash sources the login files, or `.bashrc`, once.
#[test]
fn bash_login_and_nonlogin_sourcing() {
    let bash = Shell::Bash.path().expect("bash is required");
    let setup = |files: &[&str]| {
        let temp = Temp::new();
        for file in files {
            temp.write_home(
                file,
                &format!("echo MARK_{}\n", file.trim_start_matches('.').to_uppercase()),
            );
        }
        temp
    };
    let login = |files: &[&str], login: bool| {
        let temp = setup(files);
        let mut options = Options::new(bash.clone());
        options.login = login;
        let mut rig = Rig::start(temp, &options);
        let first = rig.first_prompt();
        String::from_utf8_lossy(&first).into_owned()
    };
    let out = login(&[".bash_profile", ".bash_login", ".profile", ".bashrc"], true);
    assert_eq!(out.matches("MARK_BASH_PROFILE").count(), 1, "{out:?}");
    for other in ["MARK_BASH_LOGIN", "MARK_PROFILE", "MARK_BASHRC"] {
        assert_eq!(out.matches(other).count(), 0, "{other}: {out:?}");
    }
    let out = login(&[".bash_login", ".profile"], true);
    assert_eq!(out.matches("MARK_BASH_LOGIN").count(), 1, "{out:?}");
    assert_eq!(out.matches("MARK_PROFILE").count(), 0);
    let out = login(&[".profile"], true);
    assert_eq!(out.matches("MARK_PROFILE").count(), 1, "{out:?}");
    let out = login(&[".bash_profile", ".bash_login", ".profile", ".bashrc"], false);
    assert_eq!(out.matches("MARK_BASHRC").count(), 1, "{out:?}");
    for other in ["MARK_BASH_PROFILE", "MARK_BASH_LOGIN", "MARK_PROFILE"] {
        assert_eq!(out.matches(other).count(), 0, "{other}: {out:?}");
    }
}

/// AC-SHELL-13: a profile that resets `PATH` does not demote `ZOOKEEPR_BIN_DIR`.
#[test]
fn bin_dir_reprepended_after_rc() {
    for shell in installed() {
        let (mut rig, _) = start(shell, |temp| match shell {
            Shell::Bash => temp.write_home(".bash_profile", "export PATH=/usr/bin:/bin\n"),
            Shell::Zsh => temp.write_home(".zprofile", "export PATH=/usr/bin:/bin\n"),
            Shell::Fish => temp.write_home(".config/fish/config.fish", "set -gx PATH /usr/bin /bin\n"),
            Shell::Pwsh => temp.write_home(
                ".config/powershell/Microsoft.PowerShell_profile.ps1",
                "$env:PATH = '/usr/bin:/bin'\n",
            ),
        })
        .unwrap();
        rig.first_prompt();
        let bin = rig.temp.bin_dir();
        let expected = format!("FIRST={} CMD={}/zookeepr", bin.display(), bin.display());
        let out = rig.run_until(shell.path_probe(), &expected);
        assert_eq!(
            count(&out, &expected),
            1,
            "{shell:?}: {:?}",
            String::from_utf8_lossy(&out)
        );
    }
}

/// AC-SHELL-14 (terminal half): with the switch off nothing is injected and no OSC 7 or 133 appears.
#[test]
fn global_opt_out_no_injection() {
    for shell in installed() {
        let path = shell.path().unwrap();
        let temp = Temp::new();
        if shell == Shell::Zsh {
            temp.write_home(".zshrc", "# zsh rc\n");
        }
        let mut options = Options::new(path);
        options.integrated = false;
        let mut rig = Rig::start(temp, &options);
        let argv: Vec<String> = rig.argv.iter().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(
            argv.iter().all(|a| a != "--rcfile" && a != "-EncodedCommand"),
            "{argv:?}"
        );
        assert_eq!(rig.env_var("ZDOTDIR"), None);
        assert_eq!(rig.env_var("ZOOKEEPR_USER_ZDOTDIR"), None);
        assert_eq!(rig.env_var("XDG_DATA_DIRS"), None);
        assert_eq!(rig.env_var("ZOOKEEPR_SHELL_LOGIN"), None);
        // Everything the shell printed up to here: its own prompts, the echo and the `cd`.
        rig.run_until("echo READY_42", "READY_42");
        rig.run_until(&shell.cd(Path::new("/tmp")), "");
        let all = rig.output.wait(0, "output", |_| true);
        // fish 4 marks prompts and reports its cwd on its own, whatever we do.
        if !fish_marks_itself(shell) {
            assert_eq!(count(&all, "\x1b]7;"), 0, "{shell:?}");
            assert_eq!(count(&all, "\x1b]133;"), 0, "{shell:?}");
        }
    }
}

/// AC-SHELL-16: a shell without an integration starts as a plain login shell.
#[test]
fn unsupported_shell_plain_login() {
    let temp = Temp::new();
    let sh = PathBuf::from("/bin/sh");
    let mut rig = Rig::start(temp, &Options::new(sh.clone()));
    assert_eq!(rig.argv, [OsString::from(&sh), OsString::from("-l")]);
    for name in [
        "ZDOTDIR",
        "ZOOKEEPR_USER_ZDOTDIR",
        "XDG_DATA_DIRS",
        "ZOOKEEPR_SHELL_LOGIN",
        "PROMPT",
    ] {
        assert_eq!(rig.env_var(name), None, "{name}");
    }
    let out = rig.run_until("echo ok_$((40+2))", "ok_42");
    assert_eq!(count(&out, "\x1b]133;"), 0);
    rig.exit();
}
