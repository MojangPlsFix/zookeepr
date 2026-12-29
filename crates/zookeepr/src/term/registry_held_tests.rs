//! Unit tests of the adoption of held terminals: what a failed one leaves behind.

use super::super::held::still_in_front;
use super::*;
use crate::ipc::holder::link::tests::{held_terminal, report_exit, welcomed_terminal, with_failing_start};
use crate::pty::Foreground;

/// An adoption that fails after the holder said how the program ended, in its welcome or in a frame right after it,
/// records that end: nothing was lost, so nothing resumes a shell the user exited.
#[test]
fn a_failed_adoption_applies_the_end_the_holder_reported() {
    for welcomed in [true, false] {
        let rec = earlier(7, TermKind::Shell, &["sh"], TermState::Running);
        let f = fixture(vec![rec], None);
        let (held, _sockets) = welcomed_terminal(TerminalId::from_u32(7).as_str(), welcomed.then_some(3));
        if !welcomed {
            report_exit(&held, 3);
        }
        with_failing_start("pty-r-", || f.terms.adopt(held, &Settings::default(), None, false))
            .expect("nothing runs to adopt");
        let stored = f.book.terminals().remove(0);
        assert!(!f.terms.is_live(&stored.id));
        assert_eq!(
            stored.state,
            TermState::Exited { code: Some(3) },
            "welcomed: {welcomed}"
        );
        assert_eq!(f.terms.running.load(Ordering::Acquire), 0);
    }
}

/// An adoption that fails (here: its delivery thread cannot start) while the program runs stops the start: the
/// record stays `running` for the next start to adopt it, and is never `lost`, which auto-resume would run again.
#[test]
fn a_failed_adoption_of_a_running_program_stops_the_start() {
    let rec = earlier(7, TermKind::Shell, &["sh"], TermState::Running);
    let f = fixture(vec![rec], None);
    let (held, _sockets) = held_terminal(TerminalId::from_u32(7).as_str());
    let adopted = with_failing_start("pty-r-", || f.terms.adopt(held, &Settings::default(), None, false));
    assert!(adopted.is_err());
    let stored = f.book.terminals().remove(0);
    assert!(!f.terms.is_live(&stored.id));
    assert_eq!(stored.state, TermState::Running);
}

/// A record without its run's identity (an earlier Windows build kept none) takes the running program's at the
/// adoption, so what that program reports can resume it after a loss. One that has it, or whose program ended,
/// keeps what it has.
#[test]
fn an_adoption_records_the_running_programs_identity() {
    let me = std::process::id();
    let identity = program::run(me);
    assert!(identity.is_some());
    for (stored, ended, want) in [
        (None, false, identity),
        (Some((1, 2)), false, Some((1, 2))),
        (None, true, None),
    ] {
        let mut rec = earlier(7, TermKind::Shell, &["sh"], TermState::Running);
        rec.pid_start = stored;
        let f = fixture(vec![rec], None);
        let (mut held, _sockets) = welcomed_terminal(TerminalId::from_u32(7).as_str(), ended.then_some(0));
        held.pid = me;
        f.terms.adopt(held, &Settings::default(), None, false).expect("adopted");
        assert_eq!(
            f.book.terminals().remove(0).pid_start,
            want,
            "{stored:?} ended: {ended}"
        );
    }
}

/// An agent installed through npm runs as `node` (or `bun`): it is still the shell's agent after a restart of the
/// core. A status that names no agent asks for no process.
#[test]
fn an_agent_behind_an_npm_shim_is_still_in_front() {
    let status = |app: Option<&str>| AgentStatus {
        app: app.map(str::to_owned),
        ..AgentStatus::default()
    };
    let front = |comm: &str, args: &[&str]| {
        let front = Foreground {
            pid: 2,
            comm: comm.to_owned(),
            cmdline: args.iter().map(|arg| (*arg).to_owned()).collect(),
            cwd: std::path::PathBuf::new(),
        };
        move || Some(front)
    };
    let codex = status(Some("codex"));
    let script = "/usr/lib/node_modules/@openai/codex/bin/codex.js";
    assert_eq!(
        still_in_front(&codex, front("node", &["node", script])).as_deref(),
        Some("codex")
    );
    assert_eq!(
        still_in_front(&codex, front("codex", &["codex"])).as_deref(),
        Some("codex")
    );
    assert_eq!(still_in_front(&codex, front("node", &["node", "server.js"])), None);
    assert_eq!(still_in_front(&status(None), || panic!("read for no agent")), None);
}

/// AC-COPY-17: a plain tab is called `powershell` on Windows as it is `zsh` on Linux.
#[test]
fn a_programs_name_has_no_folder_and_no_exe() {
    let name = |program: &str| program_name(&[OsString::from(program), "-NoLogo".into()]);
    assert_eq!(
        name(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"),
        "powershell"
    );
    assert_eq!(name("PWSH.EXE"), "PWSH");
    assert_eq!(name("/usr/bin/zsh"), "zsh");
    assert_eq!(name("run.exe.sh"), "run.exe.sh");
    assert_eq!(program_name(&[]), "");
}
