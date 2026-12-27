//! The screen after the window grew (AC-PTY-35).

use super::*;

/// AC-PTY-35: after the window grew, the next command stands on its prompt right below the old output, in the shell
/// that repaints nothing (`cmd.exe`) and in one that does, whether the window grew once, several times, in both
/// directions, or shrank before.
#[test]
fn a_command_after_the_window_grew_is_not_drawn_over_old_output() {
    let cmd = (&["cmd", "/d"][..], "for /L %i in (1,1,60) do @echo F%i\r");
    let pwsh = (&["pwsh", "-NoLogo", "-NoProfile"][..], "1..60 | % { \"F$_\" }\r");
    let cases: [(_, &[(u16, u16)]); 5] = [
        (cmd, &[(80, 40)]),
        (cmd, &[(80, 28), (80, 45)]),
        (cmd, &[(120, 40)]),
        (cmd, &[(80, 16), (80, 40)]),
        (pwsh, &[(80, 40)]),
    ];
    for ((argv, fill), sizes) in cases {
        let temp = Temp::new();
        let terms = terminals(&temp);
        let new = TerminalNew {
            // Short, so that the prompt and what is typed fit one row.
            cwd: Some("C:\\".to_owned()),
            argv: argv.iter().map(|arg| (*arg).to_owned()).collect(),
            ..TerminalNew::default()
        };
        let id = terms.create(new, Creator::App, &Settings::default(), None).unwrap().id;
        let mut stream = 0;
        let attach = TerminalAttach {
            id: id.clone(),
            cols: 80,
            rows: 24,
            owner: true,
        };
        terms
            .attach(
                1,
                Some(Role::App),
                Arc::new(Collect::default()),
                &attach,
                (8, 16),
                |r| {
                    stream = r.stream;
                    true
                },
            )
            .unwrap();
        let lines = || -> Vec<String> {
            let read = TerminalRead {
                id: id.clone(),
                lines: Some(500),
            };
            let text = terms.read(&read).unwrap().text;
            text.lines().map(|line| line.trim_end().to_owned()).collect()
        };
        let key_in = |text: &str| terms.frame(1, Frame::new(stream, Kind::Data, text.into()).unwrap(), (8, 16));
        let prompt = if argv[0] == "cmd" { "C:\\>" } else { "PS C:\\>" };
        let ready = |lines: &[String]| lines.last().is_some_and(|line| line == prompt);
        eventually("the first prompt", || ready(&lines()));
        key_in(fill);
        eventually("60 lines and a prompt", || {
            let lines = lines();
            lines.iter().any(|line| line == "F60") && ready(&lines)
        });
        for (seq, &(cols, rows)) in (1..).zip(sizes) {
            terms.frame(1, Frame::resize(stream, SizeMsg { seq, cols, rows }), (8, 16));
        }
        key_in("echo zk-after\r");
        eventually("the echo and a prompt", || {
            let lines = lines();
            lines
                .iter()
                .any(|line| line.ends_with("zk-after") && !line.contains("echo"))
                && ready(&lines)
        });
        let text = lines();
        let shown: Vec<&str> = text
            .iter()
            .map(String::as_str)
            .filter(|line| !line.is_empty())
            .skip_while(|line| *line != "F1")
            .collect();
        let output: Vec<String> = (1..=60).map(|n| format!("F{n}")).collect();
        let blank = if prompt.starts_with("PS") { " " } else { "" };
        let command = format!("{prompt}{blank}echo zk-after");
        let mut want: Vec<&str> = output.iter().map(String::as_str).collect();
        want.extend([command.as_str(), "zk-after", prompt]);
        assert_eq!(shown, want, "{argv:?} resized to {sizes:?}");
        terms.close(&TerminalTarget { id }).unwrap();
    }
}
