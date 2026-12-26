//! What a program that has ended left running in a terminal.

use zookeepr::pty::{Shell, jobs_of};

use super::*;

/// `cmd /c start /b` ends at once: nobody in the terminal is above what it started, but the terminal's job has it.
#[test]
fn what_an_ended_program_started_is_a_job() {
    let temp = Temp::new();
    let term = Term::start(&spec(temp.path(), &["cmd", "/q"], None));
    term.wait_text(">");
    let jobs = || {
        let shell = Shell {
            pid: term.pty().pid(),
            known: None,
        };
        let mut jobs = jobs_of(shell, Path::new(""), &Processes::default());
        jobs.iter_mut().for_each(|name| name.make_ascii_lowercase());
        jobs
    };
    assert_eq!(jobs(), [] as [&str; 0]);
    term.send(b"cmd /c start /b waitfor /t 60 zkleft\r");
    eventually("the program it left", || jobs() == ["waitfor"]);
    let mut kill = term.pty().kill(Instant::now());
    eventually("the kill", || kill.poll(Instant::now()));
    term.wait_exit();
}
