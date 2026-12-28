//! The line in the shells of a Windows PC, on ConPTY, which draws what they show anew at every size: Windows PowerShell
//! 5.1, PowerShell 7 and cmd, with the keys as the app sends them.

use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use zookeepr::term::keys;
use zookeepr_testkit::{Instance, PATIENCE, TestApp};

use crate::rig::*;

/// Something the user does, and what the screen shows then: the end of its last row where it starts with `>`, a text
/// anywhere on it else. `<name` is a key as `send-key` names it, `#cols` another width, anything else is typed.
type Step = (&'static str, &'static str);

struct Case {
    steps: &'static [Step],
    /// Something of his is left.
    held: bool,
}

const fn held(steps: &'static [Step]) -> Case {
    Case { steps, held: true }
}

const fn over(steps: &'static [Step]) -> Case {
    Case { steps, held: false }
}

struct Shell {
    inst: Instance,
    app: TestApp,
    stream: u32,
    t: String,
    resizes: u32,
}

fn system(name: &str) -> PathBuf {
    let root = std::env::var_os("SystemRoot").unwrap();
    PathBuf::from(root).join("System32").join(name)
}

fn powershell() -> PathBuf {
    system(r"WindowsPowerShell\v1.0\powershell.exe")
}

fn pwsh() -> PathBuf {
    zookeepr_testkit::instance::pwsh()
}

/// `name` as the app encodes it for a ConPTY, which asks for Windows' own key records.
fn key(name: &str) -> Vec<u8> {
    let mut vt = zookeepr_vt::Terminal::new(80, 24, zookeepr_vt::Hooks::new()).unwrap();
    vt.write(b"\x1b[?9001h");
    let presses = keys::parse_all(&[name.to_owned()]).unwrap();
    keys::encode(&vt, &presses).unwrap().concat()
}

fn stands(screen: &str, text: &str) -> bool {
    if !text.starts_with('>') {
        return screen.contains(text);
    }
    let last = screen.lines().rev().find(|row| !row.trim().is_empty());
    let last = last.unwrap_or_default().trim_end();
    // A bare prompt, not that of a line that goes on.
    last.ends_with(text) && (text != ">" || !last.ends_with(">>"))
}

impl Shell {
    fn start(shell: PathBuf) -> Shell {
        let inst = Instance::builder()
            .virtual_clock()
            .bootstrap_env("ZOOKEEPR_LOG", "info,zookeepr::ipc::term_waits=debug")
            .build();
        inst.start_daemon_direct();
        for name in ["zz-one", "zz-two"] {
            std::fs::write(inst.project().join(name), "").unwrap();
        }
        TestApp::connect(&inst).ok("core.settings", json!({"shell": shell}));
        let t = new_terminal(&inst);
        let (app, stream) = user(&inst, &t);
        let shell = Shell {
            inst,
            app,
            stream,
            t,
            resizes: 0,
        };
        shell.shows(">");
        shell
    }

    #[track_caller]
    fn shows(&self, text: &str) {
        let start = Instant::now();
        while !stands(&screen(&self.inst, &self.t), text) {
            assert!(
                start.elapsed() < PATIENCE,
                "no {text:?} on:\n{}",
                screen(&self.inst, &self.t)
            );
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn step(&mut self, (what, shown): Step) {
        if let Some(name) = what.strip_prefix('<') {
            press(&mut self.app, self.stream, &key(name));
        } else if let Some(cols) = what.strip_prefix('#') {
            self.resizes += 1;
            self.app.resize(self.stream, self.resizes, cols.parse().unwrap(), 30);
        } else {
            press(&mut self.app, self.stream, what.as_bytes());
        }
        self.shows(shown);
    }

    /// What a `held` case left is thrown away, a list first; the user says so.
    fn empty(&mut self) {
        let start = Instant::now();
        for name in ["esc", "ctrl+c"].iter().cycle() {
            press(&mut self.app, self.stream, &key(name));
            thread::sleep(Duration::from_millis(100));
            if *name == "ctrl+c" && stands(&screen(&self.inst, &self.t), ">") {
                break;
            }
            assert!(start.elapsed() < PATIENCE, "{}", screen(&self.inst, &self.t));
        }
        self.app.ok("terminal.line_empty", json!({"id": self.t}));
    }

    fn run(&mut self, cases: &[Case]) {
        for (n, case) in cases.iter().enumerate() {
            eprintln!("{:?}", case.steps);
            for step in case.steps {
                self.step(*step);
            }
            if case.held {
                leave_alone(&self.inst);
                is_held(&self.inst, &self.t);
                self.empty();
            } else {
                goes_in(&self.inst, &["terminal", "send", &self.t, &format!("echo OK-{n}")]);
                self.shows(&format!("\nOK-{n}"));
                self.shows(">");
            }
        }
    }

    /// `terminal wait` with `seconds` to give up in, while the seconds pass.
    fn wait(&self, seconds: &str) -> Value {
        let args = ["terminal", "wait", &self.t, "--timeout", seconds];
        let cli = self.inst.cli().args(args);
        let call = thread::spawn(move || cli.run().envelope.unwrap());
        while !call.is_finished() {
            advance(&self.inst, 1_000);
            thread::sleep(Duration::from_millis(50));
        }
        call.join().unwrap()["result"].clone()
    }
}

/// Keys that empty the line, some of it, or nothing.
const KEYS: &[Case] = &[
    held(&[("half text", "> half text")]),
    over(&[("abc", "> abc"), ("\x7f\x7f\x7f", ">")]),
    over(&[("half", "> half"), ("\x03", ">")]),
    over(&[("half", "> half"), ("<esc", ">")]),
    over(&[("half text", "> half text"), ("<ctrl+home", ">")]),
    held(&[
        ("half text", "> half text"),
        ("<left", "half text"),
        ("<left", "half text"),
        ("<ctrl+home", "> xt"),
    ]),
    // PowerShell writes it.
    held(&[("half", "> half"), ("\x15", "> half^U")]),
    over(&[("<esc", ">")]),
];

/// The history, the menu of completions and a line over several rows.
const LISTS: &[Case] = &[
    over(&[("echo old\r", "\nold"), ("\r", ">")]),
    held(&[("<ctrl+r", "bck-i-search:"), ("ol", "echo old"), ("<esc", "> echo old")]),
    over(&[("<ctrl+r", "bck-i-search:"), ("ol", "echo old"), ("\x03", ">")]),
    held(&[("<up", "> echo OK-2")]),
    over(&[("<up", "> echo OK-2"), ("<down", ">")]),
    held(&[("cat zz", "> cat zz"), ("<ctrl+space", "zz-two")]),
    held(&[("cat zz", "> cat zz"), ("<ctrl+space", "zz-two"), ("<esc", "> cat zz")]),
    held(&[("cat zz", "> cat zz"), ("<ctrl+space", "zz-two"), ("\x03", "zz-")]),
    held(&[("cat zz", "> cat zz"), ("\t", r"> cat .\zz-one")]),
    held(&[("if (1) {\r", ">>"), ("half", ">> half")]),
    over(&[("if (1) {\r", ">>"), ("half", ">> half"), ("\x03", ">")]),
    held(&[("echo \"abc\r", ">>")]),
    // Pasted: the first line runs, the second one stands.
    held(&[("echo one\rtwo", "> two")]),
];

/// ConPTY draws the prompt anew, also over two rows in a narrow window, and typing goes on while a command runs.
const DRAWN_ANEW: &[Case] = &[
    over(&[("#70", ">"), ("abc", "> abc"), ("#95", "> abc"), ("\x7f\x7f\x7f", ">")]),
    held(&[("half", "> half"), ("#110", "> half")]),
    over(&[("half", "> half"), ("<esc", ">"), ("#80", ">")]),
    over(&[("half", "> half"), ("<esc", ">"), ("#40", ">"), ("#120", ">")]),
    held(&[("Start-Sleep 1; echo on\rahead", "\non"), ("", "> ahead")]),
    over(&[("cd ..\r", ">")]),
    // A shell inside marks nothing, and a prompt defined later replaces the marked one.
    held(&[("powershell -NoLogo -NoProfile\r", "NoProfile\n"), ("half", "> half")]),
    over(&[("half", "> half"), ("<esc", ">")]),
    over(&[("exit\r", ">"), ("\r", ">")]),
];

/// PSReadLine 2.2 shows what it thinks comes next, in grey or as a list.
const PREDICTIONS: &[Case] = &[
    over(&[("echo predicted\r", "\npredicted"), ("\r", ">")]),
    held(&[("echo pre", "> echo predicted")]),
    over(&[("echo pre", "> echo predicted"), ("<esc", ">")]),
    held(&[("<f2", ">"), ("echo pre", "[History]")]),
    held(&[("echo pre", "[History]"), ("<esc", "> echo pre")]),
    over(&[("echo pre", "[History]"), ("<esc", "> echo pre"), ("<esc", ">")]),
];

const CMD: &[Case] = &[
    held(&[("half text", ">half text")]),
    over(&[("abc", ">abc"), ("\x7f\x7f\x7f", ">")]),
    over(&[("half", ">half"), ("\x03", ">")]),
    over(&[("half", ">half"), ("<esc", ">")]),
    held(&[
        ("half text", ">half text"),
        ("<left", "half text"),
        ("<left", "half text"),
        ("<ctrl+home", ">xt"),
    ]),
    held(&[("type zz\t", ">type zz-one")]),
    held(&[("<up", ">echo OK-3")]),
    // The history as a list over the prompt.
    held(&[("<f7", ": echo OK-3")]),
    over(&[("<f7", ": echo OK-3"), ("<esc", ">")]),
    held(&[("echo a^\r", "More?")]),
    over(&[("half", ">half"), ("<esc", ">"), ("#80", ">")]),
    held(&[("half", ">half"), ("#110", ">half")]),
    over(&[("cd ..\r", ">")]),
];

/// A wait ends with the command it is for, with its code, also when ConPTY draws everything anew while it runs, and
/// answers at once when it comes late.
fn waits(shell: PathBuf, slow: &str, code: Option<i64>) {
    let mut shell = Shell::start(shell);
    assert_eq!(shell.wait("9")["reason"], "idle");
    let send = ["terminal", "send", &shell.t.clone(), slow];
    ok(&shell.inst, &send);
    let call = waiting(&shell.inst, &["terminal", "wait", &shell.t, "--timeout", "2"], WATCHING);
    shell.step(("#90", "started"));
    advance(&shell.inst, 2_000);
    let out = call.join().unwrap()["result"].clone();
    assert_eq!(out["timed_out"], true, "it runs: {out}");
    let out = shell.wait("600");
    assert_eq!(
        (out["reason"].as_str(), out["exit_code"].as_i64()),
        (Some("command"), code),
        "{out}\n{}",
        screen(&shell.inst, &shell.t)
    );
    shell.shows(">");
    let late = shell.wait("9");
    assert_eq!(
        (late["reason"].as_str(), late["exit_code"].as_i64()),
        (Some("idle"), code),
        "{late}"
    );
}

/// `Start-Sleep` first, so that the command still runs when the first wait gives up.
const SLOW: &str = "echo started; Start-Sleep 3; cmd /c exit 3";

#[test]
fn windows_powershell_keys() {
    Shell::start(powershell()).run(KEYS);
}

#[test]
fn windows_powershell_lists() {
    Shell::start(powershell()).run(LISTS);
}

#[test]
fn windows_powershell_drawn_anew() {
    Shell::start(powershell()).run(DRAWN_ANEW);
}

#[test]
fn windows_powershell_waits() {
    waits(powershell(), SLOW, Some(3));
}

#[test]
fn pwsh_keys() {
    Shell::start(pwsh()).run(KEYS);
}

#[test]
fn pwsh_lists() {
    Shell::start(pwsh()).run(LISTS);
}

#[test]
fn pwsh_drawn_anew() {
    Shell::start(pwsh()).run(DRAWN_ANEW);
}

#[test]
fn pwsh_predictions() {
    Shell::start(pwsh()).run(PREDICTIONS);
}

#[test]
fn pwsh_waits() {
    waits(pwsh(), SLOW, Some(3));
}

/// A prompt defined after the integration replaces the marked one: a command's end is still known, without its code.
#[test]
fn a_prompt_defined_later_ends_a_wait() {
    for shell in [powershell(), pwsh()] {
        let mut shell = Shell::start(shell);
        shell.step(("function prompt { 'mine> ' }\r", "mine>"));
        let send = ["terminal", "send", &shell.t.clone(), "echo done"];
        goes_in(&shell.inst, &send);
        let out = shell.wait("600");
        assert!(matches!(out["reason"].as_str(), Some("command" | "idle")), "{out}");
        shell.run(&[
            held(&[("half", "mine> half")]),
            over(&[("half", "mine> half"), ("<esc", ">")]),
        ]);
    }
}

#[test]
fn cmd_keys_and_lists() {
    Shell::start(system("cmd.exe")).run(CMD);
}

/// cmd says no code and no start.
#[test]
fn cmd_waits() {
    waits(system("cmd.exe"), "echo started& ping -n 4 127.0.0.1 >nul", None);
}
