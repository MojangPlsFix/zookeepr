//! What a tab is called while the shell in it runs programs.

use zookeepr_proto::terminal::TerminalSend;

use super::*;

/// Each shell puts back the title it was started with after a program, which Windows makes the path of the shell where it
/// was given none. What is set in the shell stays.
#[test]
fn a_tab_keeps_its_name_after_a_program_ran() {
    let cmd = ("cmd", "echo zk^-ran", "title zk-mine& echo zk^-set");
    let powershell = (
        "powershell",
        "'zk' + '-ran'",
        "$Host.UI.RawUI.WindowTitle = 'zk-mine'; 'zk' + '-set'",
    );
    for ((shell, ran, set), entry) in [(cmd, None), (powershell, None), (cmd, Some("Dev server"))] {
        let temp = Temp::new();
        let terms = terminals(&temp);
        let new = TerminalNew {
            cwd: Some(temp.path().to_string_lossy().into_owned()),
            argv: vec![shell.to_owned()],
            program: entry.map(str::to_owned),
            ..TerminalNew::default()
        };
        let id = terms.create(new, Creator::App, &settings(&temp), None).unwrap().id;
        let shows = |what: &str| {
            eventually(what, || {
                let read = TerminalRead {
                    id: id.clone(),
                    lines: None,
                };
                terms.read(&read).unwrap().text.contains(what)
            });
        };
        let enter = |line: &str| {
            let send = TerminalSend {
                id: id.clone(),
                text: line.to_owned(),
                enter: true,
                force: false,
            };
            terms.send(&send).unwrap();
        };
        let title = || {
            terms.flush(1);
            terms.list().remove(0).title
        };
        shows(">");
        enter("hostname");
        enter(ran);
        shows("zk-ran");
        let name = entry.unwrap_or(shell);
        // `cmd` names a command in its title while it runs.
        eventually(name, || title() == name);
        enter(set);
        shows("zk-set");
        // An elevated `cmd` writes `Administrator:  zk-mine`, with two blanks.
        eventually("the title zk-mine", || {
            let title = title();
            let before = title.strip_suffix("zk-mine");
            before.is_some_and(|before| before.is_empty() || before.trim_end().ends_with(':'))
        });
    }
}
