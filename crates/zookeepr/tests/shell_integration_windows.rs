//! Windows half of INT-07 (M1.T12; AC-SHELL-04, 05, 17): pwsh 7 and Windows PowerShell 5.1 started with the
//! integration's `-NoLogo -NoExit -EncodedCommand`, and cmd with its `PROMPT`, each on the bundled ConPTY. Every
//! test builds the terminal the way the daemon does (`spawn::env` and `spawn::launch_integrated`) and reads the
//! raw output for OSC 9;9 / OSC 7 and OSC 133. A shell that is not installed fails its test: the `windows` shell
//! matrix runs on a runner that has them all.
#![cfg(windows)]

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use zookeepr::env::shell_integration;
use zookeepr::pty::{Exit, Pty, Size, Spawn};
use zookeepr::term::spawn::{self, EnvFacts, Lookup, Os, Program, ShellFacts};
use zookeepr::term::{Drawer, Session, Sink, VtEvent};
use zookeepr_proto::ids::TerminalId;
use zookeepr_proto::model::EnvId;
use zookeepr_proto::msg::{InputRejected, Scrollback, Settings};
use zookeepr_testkit::profile;
use zookeepr_vt::Hooks;

const SIZE: Size = Size::new(120, 30);
const PATIENCE: Duration = Duration::from_secs(30);
const DA1: &[u8] = b"\x1b[c";
const DA1_REPLY: &[u8] = b"\x1b[?62;22c";
const BUILD_DIR: &str = "0.0.0-test0000";

struct Temp(PathBuf);

impl Temp {
    fn new() -> Temp {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("zk-shint-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Temp(path)
    }

    fn shell_dir(&self) -> PathBuf {
        shell_integration::shell_dir(&self.0.join("zk-home").join("core").join(BUILD_DIR))
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        zookeepr_testkit::remove::remove_left(&self.0);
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

/// The OSC 133 marks (`A`, `B`, `C`, `D<code>`) and the working directories (`cwd:<path>` from OSC 9;9 and OSC 7)
/// in `bytes`, in order.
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
            out.push(match mark.split_once(';') {
                Some(("D", code)) => format!("D{code}"),
                Some((mark, _)) => mark.to_owned(),
                None => mark.to_owned(),
            });
        } else if let Some(path) = payload.strip_prefix("9;9;") {
            out.push(format!("cwd:{path}"));
        }
    }
    out
}

fn assert_in_order(tokens: &[String], needles: &[&str]) {
    let mut rest = tokens.iter();
    for needle in needles {
        assert!(
            rest.any(|token| token == needle),
            "{needle} missing or out of order in {tokens:?} (wanted {needles:?})"
        );
    }
}

fn last_cwd(tokens: &[String]) -> Option<&str> {
    tokens.iter().rev().find_map(|token| token.strip_prefix("cwd:"))
}

/// How the daemon would start the default-or-configured shell `shell`, with the integration on and `daemon_env` added to
/// its environment.
fn spec(shell: &Path, daemon_env: &[(&str, &str)]) -> (Temp, Spawn) {
    assert!(shell.is_file(), "{} is not installed", shell.display());
    let temp = Temp::new();
    let terminal = TerminalId::from_u32(1);
    let socket = temp.0.join("zk.sock");
    let bin_dir = temp.0.join("bin");
    fs::create_dir_all(&bin_dir).unwrap();
    let facts = EnvFacts {
        os: Os::Windows,
        terminal: &terminal,
        env: &EnvId::Native,
        socket: &socket,
        bin_dir: &bin_dir,
    };
    let mut base: Vec<(OsString, OsString)> = std::env::vars_os().collect();
    // The daemon's variables replace the ones it inherited (names ignore case on Windows).
    let profile = profile::vars(&temp.0);
    let own = profile.iter().map(|(key, value)| (*key, value.as_str()));
    for (key, value) in own.chain(daemon_env.iter().copied()) {
        base.retain(|(name, _)| !name.eq_ignore_ascii_case(key));
        base.push((OsString::from(key), OsString::from(value)));
    }
    let mut env = spawn::env(base, &facts);
    let shell_dir = temp.shell_dir();
    shell_integration::ensure(&shell_dir).unwrap();
    let shell_facts = ShellFacts {
        os: Os::Windows,
        configured: Some(shell),
        passwd_shell: None,
    };
    let argv = spawn::launch_integrated(Program::Shell, &shell_facts, &RealFs, Some(&shell_dir), &mut env)
        .unwrap()
        .argv;
    let cwd = temp.0.clone();
    (
        temp,
        Spawn {
            argv,
            cwd,
            env,
            size: SIZE,
        },
    )
}

struct Rig {
    temp: Temp,
    pty: Option<Pty>,
    output: Arc<Output>,
    input: Sender<Vec<u8>>,
    argv: Vec<OsString>,
    env: Vec<(OsString, OsString)>,
    cursor: usize,
}

impl Rig {
    /// Starts [`spec`].
    fn start(shell: &Path, daemon_env: &[(&str, &str)]) -> Rig {
        let (temp, spec) = spec(shell, daemon_env);
        Rig::run_spec(temp, spec)
    }

    fn run_spec(temp: Temp, spec: Spawn) -> Rig {
        let output = Arc::new(Output::default());
        let (input, queued) = mpsc::channel::<Vec<u8>>();
        let sink = Arc::clone(&output);
        let replies = input.clone();
        let pty = Pty::spawn(
            &spec,
            move |chunk: &[u8]| {
                // What the daemon's VT does: ConPTY asks for the device attributes at startup.
                if chunk.windows(DA1.len()).any(|window| window == DA1) {
                    let _ = replies.send(DA1_REPLY.to_vec());
                }
                sink.push(chunk);
            },
            |_: Exit| {},
            queued,
        )
        .unwrap();
        Rig {
            temp,
            pty: Some(pty),
            output,
            input,
            argv: spec.argv,
            env: spec.env,
            cursor: 0,
        }
    }

    fn env_var(&self, name: &str) -> Option<String> {
        self.env
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.to_string_lossy().into_owned())
    }

    fn step_from(&mut self, from: usize, what: &str, done: impl Fn(&[u8]) -> bool) -> Vec<u8> {
        let out = self.output.wait(from, what, done);
        self.cursor = from + out.len();
        out
    }

    /// Waits for the first prompt (`133;B`).
    fn first_prompt(&mut self) -> Vec<u8> {
        self.step_from(0, "first prompt", |bytes| marks(bytes).iter().any(|m| m == "B"))
    }

    /// Types `line`, waits for the prompt after its output and returns what was printed meanwhile.
    fn run(&mut self, line: &str) -> Vec<u8> {
        let from = self.cursor;
        self.input.send(format!("{line}\r").into_bytes()).unwrap();
        self.step_from(from, line, |bytes| {
            let tokens = marks(bytes);
            let ended = tokens.iter().position(|t| t == "C" || t.starts_with('D'));
            ended.is_some() && tokens.last().is_some_and(|t| t == "B") && tokens.iter().rposition(|t| t == "A") > ended
        })
    }

    /// Types `line` and waits for `done` on what follows.
    fn run_until(&mut self, line: &str, what: &str, done: impl Fn(&[u8]) -> bool) -> Vec<u8> {
        let from = self.cursor;
        self.input.send(format!("{line}\r").into_bytes()).unwrap();
        self.step_from(from, what, done)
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

fn find_on_path(name: &str) -> PathBuf {
    let path = std::env::var_os("PATH").unwrap();
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
        .unwrap_or_else(|| panic!("{name} is not on PATH"))
}

fn system32(relative: &str) -> PathBuf {
    PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into()))
        .join("System32")
        .join(relative)
}

fn pwsh7() -> PathBuf {
    find_on_path("pwsh.exe")
}

fn windows_powershell() -> PathBuf {
    system32(r"WindowsPowerShell\v1.0\powershell.exe")
}

/// The path (`(Get-Location).Path`) a line printed between `PWD<` and `>`. The echo of the typed line has a quote
/// right after `PWD<`, so it never matches.
fn printed_path(out: &[u8]) -> String {
    let text = String::from_utf8_lossy(out);
    let mut rest = text.as_ref();
    while let Some(i) = rest.find("PWD<") {
        let tail = &rest[i + 4..];
        if let Some(end) = tail.find('>') {
            let candidate = &tail[..end];
            if !candidate.is_empty() && !candidate.contains(['\'', '<', '\x1b', '\r', '\n']) {
                return candidate.to_owned();
            }
        }
        rest = tail;
    }
    panic!("no PWD<path> in {text:?}");
}

fn powershell_osc_133(shell: &Path, daemon_env: &[(&str, &str)]) {
    let rig = Rig::start(shell, daemon_env);
    assert!(
        rig.argv[1..4]
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .eq(["-NoLogo", "-NoExit", "-EncodedCommand"].map(String::from)),
        "{:?}",
        rig.argv
    );
    powershell_marks(rig);
}

/// The prompt marks, the cwd and the exit codes of one PowerShell (AC-SHELL-04).
fn powershell_marks(mut rig: Rig) {
    let first = marks(&rig.first_prompt());
    assert_in_order(&first, &["A", "B"]);
    assert!(
        last_cwd(&first).is_some(),
        "the first prompt reports the cwd: {first:?}"
    );

    let dir = rig.temp.0.clone();
    let out = rig.run(&format!(
        "Set-Location '{}'; 'PWD<' + (Get-Location).Path + '>'",
        dir.display()
    ));
    let tokens = marks(&out);
    assert_in_order(&tokens, &["C", "D0", "A", "B"]);
    assert_eq!(
        last_cwd(&tokens),
        Some(printed_path(&out).as_str()),
        "the cwd event equals (Get-Location).Path: {tokens:?}"
    );

    let tokens = marks(&rig.run("$true"));
    assert_in_order(&tokens, &["C", "D0", "A", "B"]);
    let tokens = marks(&rig.run("cmd /c exit 3"));
    assert_in_order(&tokens, &["C"]);
    let code = tokens
        .iter()
        .find(|t| t.starts_with('D'))
        .unwrap_or_else(|| panic!("no D in {tokens:?}"));
    assert_ne!(code, "D0", "a failed command ends with its failure code: {tokens:?}");
    assert_in_order(&tokens, &["D3", "A", "B"]);
    // A cmdlet has no code of its own, and not that of the program before it.
    let tokens = marks(&rig.run("Get-Item C:\\no-such-file"));
    assert_in_order(&tokens, &["C", "D1", "A", "B"]);
    let tokens = marks(&rig.run("cmd /c exit 3"));
    assert_in_order(&tokens, &["C", "D3", "A", "B"]);
    profile::assert_history_stays_in(&rig.temp.0, &format!("Set-Location '{}'", dir.display()));
}

/// AC-SHELL-04: pwsh 7.
#[test]
fn pwsh_osc7_133() {
    powershell_osc_133(&pwsh7(), &[]);
}

/// AC-SHELL-04: Windows PowerShell 5.1 with a Restricted execution policy; the script is inline in the command.
#[test]
fn windows_powershell_restricted_policy() {
    powershell_osc_133(&windows_powershell(), &[("PSExecutionPolicyPreference", "Restricted")]);
}

/// AC-SHELL-04: a profile that asks for the strictest rules, where a name that was never set and an entry that is not there
/// are errors, leaves the prompt with its marks.
#[test]
fn powershell_under_strict_rules() {
    for (shell, folder) in [(pwsh7(), "PowerShell"), (windows_powershell(), "WindowsPowerShell")] {
        let (temp, spec) = spec(&shell, &[("PSExecutionPolicyPreference", "Bypass")]);
        let folder = temp.0.join("Documents").join(folder);
        fs::create_dir_all(&folder).unwrap();
        fs::write(
            folder.join("Microsoft.PowerShell_profile.ps1"),
            "Set-StrictMode -Version Latest\n$global:zk_profile = 'ran'\n",
        )
        .unwrap();
        let mut rig = Rig::run_spec(temp, spec);
        rig.first_prompt();
        let out = rig.run("\"the profile $zk_profile\"");
        assert!(String::from_utf8_lossy(&out).contains("the profile ran"));
        powershell_marks(rig);
    }
}

/// AC-SHELL-17: the console is UTF-8.
#[test]
fn pwsh_utf8_console() {
    let mut rig = Rig::start(&pwsh7(), &[]);
    rig.first_prompt();
    // The line is ASCII: the web name and the characters come from the output alone.
    let out =
        rig.run("[Console]::OutputEncoding.WebName; Write-Output ([string][char]0xFC + [char]0x7A7A + [char]0x767D)");
    assert!(
        String::from_utf8_lossy(&out).contains("utf-8"),
        "{:?}",
        String::from_utf8_lossy(&out)
    );
    let expected = "ü空白".as_bytes();
    assert!(
        out.windows(expected.len()).any(|window| window == expected),
        "no UTF-8 bytes in {:?}",
        String::from_utf8_lossy(&out)
    );
}

/// AC-SHELL-05: cmd reports its cwd with OSC 9;9, and the visible prompt stays `<cwd>>`.
#[test]
fn cmd_prompt_osc_9_9() {
    let cmd = system32("cmd.exe");
    let mut rig = Rig::start(&cmd, &[("PROMPT", "$P$G")]);
    assert_eq!(rig.argv, [OsString::from(&cmd)]);
    assert_eq!(rig.env_var("PROMPT").as_deref(), Some(shell_integration::CMD_PROMPT));
    assert_eq!(shell_integration::CMD_PROMPT, r"$e]133;A$e\$e]9;9;$P$e\$P$G$e]133;B$e\");
    let out = rig.run_until(r"cd /d C:\Windows", r"C:\Windows>", |bytes| {
        marks(bytes).iter().any(|t| t == r"cwd:C:\Windows") && String::from_utf8_lossy(bytes).contains(r"C:\Windows>")
    });
    let tokens = marks(&out);
    assert_eq!(last_cwd(&tokens), Some(r"C:\Windows"));
    assert_in_order(&tokens, &["A", r"cwd:C:\Windows", "B"]);
}

struct Deaf;

impl Sink for Deaf {
    fn input_rejected(&self, _: InputRejected) {}
    fn exited(&self, _: &TerminalId, _: Exit) {}
    fn event(&self, _: &TerminalId, _: VtEvent) {}
    fn flush_at(&self, _: &TerminalId, _: Instant) {}
}

/// A shell in a terminal of the daemon's, as its screen shows it.
struct Shown {
    session: Session,
    _temp: Temp,
}

impl Shown {
    fn start(shell: &Path) -> Shown {
        let (temp, spec) = spec(shell, &[("PROMPT", "$P$G")]);
        Shown::run(temp, &spec)
    }

    fn run(temp: Temp, spec: &Spawn) -> Shown {
        let limits: Scrollback = Settings::default().scrollback;
        let session = Session::spawn(TerminalId::from_u32(1), spec, limits, Hooks::default(), Arc::new(Deaf)).unwrap();
        Shown { session, _temp: temp }
    }

    fn text(&self) -> String {
        self.session.vt().read_text(500).unwrap()
    }

    fn until(&self, what: &str, done: impl Fn(&str) -> bool) -> String {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let text = self.text();
            if done(&text) {
                return text;
            }
            assert!(Instant::now() < deadline, "no {what} within {PATIENCE:?}:\n{text}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn cwd(&self) -> String {
        self.session.cwd(Path::new("")).unwrap()
    }

    fn types(&self, keys: &str) {
        self.session.send(keys.as_bytes().to_vec()).unwrap();
    }
}

/// AC-VT-15: a printed file cannot name a folder on another computer for the next terminal to start in, nor a link to one.
#[test]
fn a_share_that_a_text_reports_is_no_folder_of_the_terminal() {
    let shown = Shown::start(&system32("cmd.exe"));
    shown.until("prompt", |text| text.ends_with('>'));
    let own = shown.cwd();
    let far = r"\\localhost\zk-no-share";
    let link = shown._temp.0.join("link");
    std::os::windows::fs::symlink_dir(far, &link).unwrap();
    let link = link.to_str().unwrap();
    // A folder that leads to a disk of this computer by the name it has without a letter, as one it is mounted in does.
    let volume = Command::new("mountvol").args([r"C:\", "/L"]).output().unwrap().stdout;
    let volume = String::from_utf8(volume).unwrap();
    let target = shown._temp.0.join("target");
    fs::create_dir(&target).unwrap();
    let on_disk = target.to_str().unwrap().replace(r"C:\", volume.trim());
    let mounted = shown._temp.0.join("mounted");
    let mut makes = Command::new("cmd");
    let made = makes
        .args(["/C", "mklink", "/J"])
        .arg(&mounted)
        .arg(&on_disk)
        .output()
        .unwrap();
    assert!(made.status.success(), "{on_disk}: {made:?}");
    let mounted = mounted.to_str().unwrap();
    assert!(fs::read_link(mounted).unwrap().to_str().unwrap().contains("Volume{"));
    let reports = [r"C:\Windows", mounted, far, r"/\localhost\zk-no-share", link];
    for (at, report) in reports.iter().enumerate() {
        let text = format!("\x1b]9;9;{report}\x07printed {at}\r\n");
        fs::write(shown._temp.0.join("text"), text).unwrap();
        // No prompt behind it, which would report a folder itself. Not `pause`: it drops what was typed before it reads.
        shown.types("type text & set /p x=\r");
        shown.until("the text", |text| text.contains(&format!("\nprinted {at}")));
        let expected = if at < 2 { report } else { &*own };
        assert_eq!(Path::new(&shown.cwd()), Path::new(expected), "{report}");
        shown.types("\r");
        shown.until("prompt", |text| text.ends_with('>'));
    }
}

/// AC-VT-35: the terminal is cleared with text typed at the prompt. It goes to the top with its prompt, and what is typed next
/// stands behind it there, not where the prompt was.
fn typing_goes_on_behind_a_clear(shell: &Path) {
    let shown = Shown::start(shell);
    let drawer = Drawer::of(&shell.file_stem().unwrap().to_string_lossy());
    shown.until("prompt", |text| text.ends_with('>'));
    shown.types("cmd /c \"for /l %i in (1,1,60) do @echo row %i\"\r");
    shown.until("output", |text| text.contains("row 60\n") && text.ends_with('>'));
    // The second line goes over the edge of the window.
    let long = "x".repeat(150);
    for (typed, rest, printed) in [
        ("ec", "ho there", "there"),
        (&*format!("echo {long}"), "yy", &*format!("{long}yy")),
    ] {
        shown.types(typed);
        shown.until("typed text", |text| text.ends_with(typed));
        shown.session.clear(drawer).unwrap();
        shown.types(rest);
        let line = format!("{typed}{rest}");
        let text = shown.until("the rest of the line", |text| text.ends_with(&line));
        let prompt = text.strip_suffix(&line).unwrap().trim_end();
        assert!(prompt.ends_with('>') && !prompt.contains('\n'), "{typed}:\n{text}");
        shown.types("\r");
        let text = shown.until("the prompt behind the output", |text| {
            text.contains(&format!("\n{printed}\n")) && text.ends_with('>')
        });
        assert!(text.starts_with(prompt), "{typed}:\n{text}");
        assert_eq!(text.matches(printed).count(), 2, "{typed}:\n{text}");
    }
}

#[test]
fn windows_powershell_goes_on_typing_behind_a_clear() {
    typing_goes_on_behind_a_clear(&windows_powershell());
}

#[test]
fn pwsh_goes_on_typing_behind_a_clear() {
    typing_goes_on_behind_a_clear(&pwsh7());
}

#[test]
fn cmd_goes_on_typing_behind_a_clear() {
    typing_goes_on_behind_a_clear(&system32("cmd.exe"));
}

/// AC-VT-35: a program that runs in cmd loses what it printed, as cmd does not say that a command began, and goes on.
#[test]
fn a_program_in_cmd_is_cleared_and_goes_on() {
    let shown = Shown::start(&system32("cmd.exe"));
    shown.until("prompt", |text| text.ends_with('>'));
    for (rows, line) in [
        // One of its own commands, and a program; fewer rows than the window has, and more.
        (
            10,
            "(for /l %i in (1,1,10) do @echo row %i) & set /p x=ready? & echo done",
        ),
        (
            45,
            "cmd /c \"(for /l %i in (1,1,45) do @echo row %i) & set /p x=ready? & echo done\"",
        ),
    ] {
        shown.types(&format!("{line}\r"));
        // Not `pause`: it drops what was typed before it reads.
        let last = format!("\nrow {rows}\nready?");
        shown.until("the question", |text| text.contains(&last));
        shown.session.clear(Drawer::Cmd).unwrap();
        let text = shown.text();
        assert_eq!(text.trim(), "ready?", "{rows}");
        shown.types("\r");
        let text = shown.until("its end", |text| text.contains("\ndone") && text.ends_with('>'));
        assert!(!text.contains("row"), "{rows}:\n{text}");
    }
}

/// AC-VT-35: a program that cmd started beside itself does not make its prompt another one.
#[test]
fn cmd_goes_on_typing_beside_a_program() {
    let shown = Shown::start(&system32("cmd.exe"));
    shown.until("prompt", |text| text.ends_with('>'));
    shown.types("start /b ping -n 60 127.0.0.1 >nul\r");
    shown.until("the next prompt", |text| text.contains(">nul\n") && text.ends_with('>'));
    shown.types("echo th");
    shown.until("typed text", |text| text.ends_with("echo th"));
    shown.session.clear(Drawer::Cmd).unwrap();
    shown.types("ere");
    let text = shown.until("the rest of the line", |text| text.ends_with("echo there"));
    assert!(!text.contains('\n'), "{text}");
    shown.types("\r");
    shown.until("the output", |text| text.contains("\nthere\n") && text.ends_with('>'));
}
