use super::*;

fn w(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn text(units: &[u16]) -> String {
    String::from_utf16_lossy(units)
}

fn args(list: &[&str]) -> Vec<Vec<u16>> {
    list.iter().map(|arg| w(arg)).collect()
}

fn files(list: &'static [&'static str]) -> impl Fn(&str) -> bool {
    move |path| list.iter().any(|file| file.eq_ignore_ascii_case(path))
}

#[test]
fn a_bare_name_takes_the_first_path_dir_with_a_pathext_match_never_the_extensionless_shim() {
    let on_disk = files(&[r"C:\b\claude", r"C:\b\claude.cmd", r"C:\c\claude.exe"]);
    assert_eq!(
        resolve("claude", r"C:\a;C:\b\;C:\c", DEFAULT_PATHEXT, &on_disk).as_deref(),
        Some(r"C:\b\claude.CMD")
    );
    let both = files(&[r"C:\a\x.cmd", r"C:\a\x.exe"]);
    assert_eq!(
        resolve("x", r"C:\a", DEFAULT_PATHEXT, &both).as_deref(),
        Some(r"C:\a\x.EXE")
    );
    assert_eq!(
        resolve("x", r"C:\a", ".CMD;.EXE", &both).as_deref(),
        Some(r"C:\a\x.CMD")
    );
    assert_eq!(resolve("missing", r"C:\a;C:\b", DEFAULT_PATHEXT, &on_disk), None);
}

#[test]
fn a_name_with_an_extension_is_tried_as_is_first_then_with_pathext() {
    let on_disk = files(&[r"C:\a\node.exe", r"C:\a\python3.12.exe", r"C:\a\.profile", r"C:\a\a."]);
    assert_eq!(
        resolve("node.exe", r"C:\a", DEFAULT_PATHEXT, &on_disk).as_deref(),
        Some(r"C:\a\node.exe")
    );
    assert_eq!(
        resolve("python3.12", r"C:\a", ".EXE", &on_disk).as_deref(),
        Some(r"C:\a\python3.12.EXE")
    );
    // A leading dot or a trailing one is no extension.
    assert_eq!(resolve(".profile", r"C:\a", ".EXE", &on_disk), None);
    assert_eq!(resolve("a.", r"C:\a", ".EXE", &on_disk), None);
    // Only the file name's dot counts, not a directory's.
    let dotted_dir = files(&[r"C:\x.d\tool", r"C:\x.d\tool.EXE"]);
    assert_eq!(
        resolve(r"C:\x.d\tool", "", ".EXE", &dotted_dir).as_deref(),
        Some(r"C:\x.d\tool.EXE")
    );
}

#[test]
fn a_name_with_a_directory_or_drive_skips_path() {
    let on_disk = files(&[r"C:\tools\run.bat", "sub/tool.exe", r"C:\a\sub/tool.exe", "D:run.cmd"]);
    assert_eq!(
        resolve(r"C:\tools\run", r"C:\a", DEFAULT_PATHEXT, &on_disk).as_deref(),
        Some(r"C:\tools\run.BAT")
    );
    assert_eq!(
        resolve("sub/tool.exe", r"C:\a", DEFAULT_PATHEXT, &on_disk).as_deref(),
        Some("sub/tool.exe")
    );
    assert_eq!(
        resolve("D:run", r"C:\a", DEFAULT_PATHEXT, &on_disk).as_deref(),
        Some("D:run.CMD")
    );
}

#[test]
fn path_entries_may_be_quoted_or_empty_and_pathext_entries_padded() {
    let on_disk = files(&[r"C:\q d\x.CMD"]);
    assert_eq!(
        resolve("x", r#";"C:\q d"; ;"#, " .EXE ; ;.CMD", &on_disk).as_deref(),
        Some(r"C:\q d\x.CMD")
    );
}

#[test]
fn only_cmd_and_bat_are_batch_files() {
    for file in [r"C:\a\x.CMD", "x.cmd", "y.Bat"] {
        assert!(is_batch(file), "{file}");
    }
    for file in ["x.exe", "cmd", "x.cmd.exe", "bat"] {
        assert!(!is_batch(file), "{file}");
    }
}

#[test]
fn command_line_quotes_as_the_crt_reads_it_back() {
    let list = [
        "plain",
        "two words",
        "",
        "tab\there",
        r"a\b",
        r#"x"y"#,
        r#"x\"y"#,
        r"dir with space\",
        r"end\\",
    ];
    let line = command_line(&w(r"C:\p q\a.exe"), &args(&list)).unwrap();
    assert_eq!(
        text(&line),
        r#""C:\p q\a.exe" plain "two words" "" "tab	here" a\b x\"y x\\\"y "dir with space\\" end\\"#
    );
    let mut expected = vec![r"C:\p q\a.exe".to_owned()];
    expected.extend(list.iter().map(|arg| (*arg).to_owned()));
    assert_eq!(split(&line), expected);
}

#[test]
fn command_line_refuses_a_quote_in_the_program_and_any_nul() {
    assert_eq!(
        command_line(&w(r#"C:\a"b.exe"#), &[]).unwrap_err().kind(),
        io::ErrorKind::InvalidInput
    );
    assert!(command_line(&w("C:\\a\0.exe"), &[]).is_err());
    assert!(command_line(&w(r"C:\a.exe"), &args(&["x\0y"])).is_err());
}

const CMD: &str = r"C:\Windows\system32\cmd.exe";

#[test]
fn batch_arguments_cannot_break_out_of_cmd() {
    let list = [
        "plain",
        "a b",
        "&calc",
        r#"x"y"#,
        r#"a\"b"#,
        "100%",
        "%PATH%",
        r"end\",
        "",
        "ü",
        "a^b",
        r"a#$*+-./:?@\_z",
        "(x)|y<z>",
    ];
    let line = batch_line(&w(CMD), &w(r"C:\npm\claude.cmd"), &args(&list)).unwrap();
    assert_eq!(
        text(&line),
        concat!(
            r#""C:\Windows\system32\cmd.exe" /e:ON /v:OFF /d /s /c ""C:\npm\claude.cmd" plain "a b" "&calc" "#,
            r#""x""y" "a\\""b" "100%%cd:~,%" "%%cd:~,%PATH%%cd:~,%" "end\\" "" ü "a^b" a#$*+-./:?@\_z "(x)|y<z>"""#
        )
    );
}

#[test]
fn batch_controls_are_quoted_and_a_lone_surrogate_is_text() {
    let line = batch_line(&w(CMD), &w(r"C:\x.cmd"), &args(&["a\u{85}b"])).unwrap();
    assert!(text(&line).ends_with("\"a\u{85}b\"\""), "{}", text(&line));
    let lone = vec![u16::from(b'a'), 0xD800];
    let line = batch_line(&w(CMD), &w(r"C:\x.cmd"), std::slice::from_ref(&lone)).unwrap();
    let mut tail = vec![u16::from(b' ')];
    tail.extend(&lone);
    tail.push(u16::from(b'"'));
    assert!(line.ends_with(&tail));
}

#[test]
fn batch_refuses_line_breaks_nul_and_bad_file_names() {
    let script = w(r"C:\x.cmd");
    for bad in ["a\nb", "a\rb", "a\0b"] {
        let error = batch_line(&w(CMD), &script, &args(&[bad])).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{bad:?}");
    }
    assert!(batch_line(&w(CMD), &w(r#"C:\"x.cmd"#), &[]).is_err());
    assert!(batch_line(&w(CMD), &w(r"C:\x\"), &[]).is_err());
    assert!(batch_line(&w(CMD), &w("C:\\x\0.cmd"), &[]).is_err());
    assert!(batch_line(&w(r#"C:\"cmd.exe"#), &script, &[]).is_err());
    assert!(batch_line(&w("C:\\cmd\0.exe"), &script, &[]).is_err());
}

#[test]
fn split_follows_command_line_to_argv() {
    let line = w(r#""C:\Program Files\x.exe" a "b c" d\\"e f" g\"h "" "x""y" k\\l  m   "#);
    assert_eq!(
        split(&line),
        [
            r"C:\Program Files\x.exe",
            "a",
            "b c",
            r"d\e f",
            r#"g"h"#,
            "",
            r#"x"y"#,
            r"k\\l",
            "m"
        ]
    );
    assert_eq!(split(&w("prog.exe  a")), ["prog.exe", "a"]);
    assert_eq!(split(&w("prog.exe")), ["prog.exe"]);
    assert_eq!(split(&w(r#""unterminated"#)), ["unterminated"]);
    assert_eq!(split(&w(r#""a b"c"#)), ["a b", "c"]);
    assert!(split(&[]).is_empty());
}

#[test]
fn env_block_sorts_ignoring_case_and_keeps_the_last_of_a_name() {
    let env: Vec<(Vec<u16>, Vec<u16>)> = [
        ("Path", "a"),
        ("ZED", "z"),
        ("_x", "u"),
        ("alpha", "1"),
        ("z", "small"),
        ("PATH", "b"),
        ("=C:", r"C:\"),
    ]
    .iter()
    .map(|(name, value)| (w(name), w(value)))
    .collect();
    assert_eq!(
        text(&env_block(&env).unwrap()),
        "=C:=C:\\\0alpha=1\0PATH=b\0z=small\0ZED=z\0_x=u\0\0"
    );
    assert_eq!(env_block(&[]).unwrap(), [0, 0]);
}

#[test]
fn env_block_refuses_bad_names_and_nul() {
    for (name, value) in [("", "v"), ("A=B", "v"), ("A\0", "v"), ("A", "v\0")] {
        let error = env_block(&[(w(name), w(value))]).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{name:?}={value:?}");
    }
}

#[test]
fn the_registry_refresh_replaces_by_name_and_keeps_process_variables() {
    let pairs = |list: &[(&str, &str)]| -> Vec<(OsString, OsString)> {
        list.iter()
            .map(|(name, value)| ((*name).into(), (*value).into()))
            .collect()
    };
    let base = pairs(&[("Path", "old"), ("ZOOKEEPR_HOME", "h"), ("TEMP", "t")]);
    let fresh = pairs(&[("PATH", "new"), ("TEMP", "t2")]);
    assert_eq!(
        refresh_env(base, fresh),
        pairs(&[("ZOOKEEPR_HOME", "h"), ("PATH", "new"), ("TEMP", "t2")])
    );
}

#[test]
fn the_registry_refresh_keeps_the_daemons_profile() {
    let pairs = |list: &[(&str, &str)]| -> Vec<(OsString, OsString)> {
        list.iter()
            .map(|(name, value)| ((*name).into(), (*value).into()))
            .collect()
    };
    // A daemon started on an isolated profile: the logon's profile does not replace it; what it lacks comes in.
    let base = pairs(&[("UserProfile", r"C:\h\home"), ("APPDATA", r"C:\h\home\AppData\Roaming")]);
    let fresh = pairs(&[
        ("USERPROFILE", r"C:\Users\u"),
        ("APPDATA", r"C:\Users\u\AppData\Roaming"),
        ("HOMEPATH", r"\Users\u"),
        ("Path", "new"),
    ]);
    assert_eq!(
        refresh_env(base, fresh),
        pairs(&[
            ("UserProfile", r"C:\h\home"),
            ("APPDATA", r"C:\h\home\AppData\Roaming"),
            ("HOMEPATH", r"\Users\u"),
            ("Path", "new"),
        ])
    );
}

fn proc(pid: u32, parent: u32, started: u64, name: &str) -> ProcInfo {
    ProcInfo {
        pid,
        parent,
        started,
        name: name.into(),
        helper: false,
    }
}

#[test]
fn what_a_shell_runs_beside_the_program_in_front_is_behind_it() {
    let helper = ProcInfo {
        helper: true,
        ..proc(14, 10, 9, "oh-my-posh.exe")
    };
    let procs = [
        proc(10, 1, 1, "pwsh.exe"),
        proc(12, 10, 3, "ping.exe"),
        proc(11, 10, 2, "node.exe"),
        proc(13, 10, 4, "claude.exe"),
        proc(15, 10, 5, "conhost.exe"),
        proc(16, 13, 6, "bash.exe"),
        helper.clone(),
    ];
    assert_eq!(in_front(10, &procs), 13, "a helper is never in front");
    assert_eq!(behind(10, &procs, None), ["node", "ping"]);
    assert_eq!(behind(10, &procs, Some(11)), ["ping"]);
    // `cmd /c start /b server`: its starter ended, and a later process has that id.
    let left = [
        proc(10, 1, 1, "pwsh.exe"),
        proc(20, 19, 3, "server.exe"),
        proc(21, 20, 4, "worker.exe"),
        proc(19, 10, 5, "claude.exe"),
        proc(22, 18, 6, "conhost.exe"),
    ];
    assert_eq!(
        (in_front(10, &left), behind(10, &left, None)),
        (19, vec!["server".to_owned()])
    );
    // At the prompt, with the helper alone.
    let idle = [proc(10, 1, 1, "pwsh.exe"), helper];
    assert_eq!((in_front(10, &idle), behind(10, &idle, None)), (10, Vec::new()));
}

#[test]
fn a_child_is_younger_than_the_process_that_has_its_parents_id() {
    for (child, parent, is) in [
        ((11, 10, 6), (10, 5), true),
        ((11, 10, 5), (10, 5), true),
        ((11, 10, 4), (10, 5), false),
        ((11, 12, 6), (10, 5), false),
        ((10, 10, 5), (10, 5), false),
        ((4, 0, 0), (10, 5), false),
    ] {
        assert_eq!(is_child(child, parent), is, "{child:?} of {parent:?}");
    }
}

/// `csrss` names the ended process that started it, and the new shell has got that number: neither it nor what it started
/// is the shell's, and nobody is asked about it.
#[test]
fn a_system_process_whose_parents_id_the_shell_got_is_not_its_child() {
    let shell = || proc(10, 1, 50, "powershell.exe");
    let csrss = || proc(11, 10, 2, "csrss.exe");
    let idle = family(shell(), [shell(), csrss(), proc(12, 10, 3, "wininit.exe")]);
    assert_eq!(idle, [shell()]);
    assert_eq!((in_front(10, &idle), behind(10, &idle, None)), (10, Vec::new()));
    let busy = family(
        shell(),
        [csrss(), proc(13, 10, 60, "ping.exe"), proc(14, 10, 70, "node.exe")],
    );
    assert_eq!(
        (in_front(10, &busy), behind(10, &busy, None)),
        (14, vec!["ping".to_owned()])
    );
    // Nor is it, or what is below it, ever put into the terminal's job, which would end it.
    let started = |pid| {
        [(11, 2), (15, 90), (13, 60)]
            .iter()
            .find(|(p, _)| *p == pid)
            .map(|(_, at)| *at)
    };
    let entries = [(11, 10), (15, 11), (13, 10)];
    assert_eq!(strays(&[(10, 50)], &[10], &entries, started), [(13, 60)]);
}

#[test]
fn a_helper_has_all_its_streams_from_its_starter() {
    let shell = [4, 8, 12];
    assert!(is_helper(true, [100, 104, 108], shell));
    assert!(
        !is_helper(false, [100, 104, 108], shell),
        "a program with a window has none"
    );
    // `$log = npm run build`: only its output is read.
    assert!(!is_helper(true, [4, 104, 12], shell));
    assert!(!is_helper(true, shell, shell));
}

#[test]
fn the_newest_program_a_shell_started_is_in_front() {
    assert_eq!(in_front(10, &[proc(10, 1, 1, "powershell.exe")]), 10, "only the shell");
    let procs = [
        proc(10, 1, 1, "powershell.exe"),
        proc(11, 10, 2, "node.exe"),
        proc(12, 10, 3, "claude.exe"),
        proc(13, 10, 4, "conhost.exe"),
        proc(15, 10, 6, "OpenConsole.exe"),
        proc(14, 12, 5, "node.exe"),
    ];
    assert_eq!(in_front(10, &procs), 12);
    let reused = [
        proc(10, 1, 5, "cmd.exe"),
        proc(11, 10, 4, "ping.exe"),
        proc(12, 10, 6, "node.exe"),
    ];
    assert_eq!(
        in_front(10, &reused),
        12,
        "a child of an earlier pid 10 is not the shell's"
    );
    assert_eq!(in_front(10, &reused[..2]), 10);
    let same_tick = [proc(10, 1, 5, "cmd.exe"), proc(11, 10, 5, "ping.exe")];
    assert_eq!(in_front(10, &same_tick), 11, "started in the shell's clock tick");
    let hosts_only = [proc(10, 1, 1, "cmd.exe"), proc(13, 10, 4, "CONHOST.EXE")];
    assert_eq!(in_front(10, &hosts_only), 10);
}

#[test]
fn a_direct_program_keeps_its_place_and_a_gone_root_stays_the_answer() {
    assert_eq!(
        in_front(10, &[proc(10, 1, 1, "node.exe"), proc(11, 10, 2, "ping.exe")]),
        10
    );
    for shell in ["cmd.exe", "PwSh.EXE", "powershell.exe", "nu.exe", "bash", "sh.exe"] {
        assert_eq!(
            in_front(10, &[proc(10, 1, 1, shell), proc(11, 10, 2, "node.exe")]),
            11,
            "{shell}"
        );
    }
    assert_eq!(in_front(10, &[proc(11, 10, 2, "node.exe")]), 10);
}

#[test]
fn program_names_drop_the_directory_and_exe() {
    assert_eq!(program_name(r"C:\x\pwsh.exe"), "pwsh");
    assert_eq!(program_name("C:/x/PwSh.EXE"), "PwSh");
    assert_eq!(program_name("node"), "node");
    assert_eq!(program_name("a.ex"), "a.ex");
    assert_eq!(program_name("exe"), "exe");
    assert_eq!(program_name("x.cmd"), "x.cmd");
    assert_eq!(program_name("€€"), "€€");
}

#[test]
fn a_cwd_loses_its_trailing_backslash_except_at_a_root() {
    assert_eq!(trim_cwd(r"C:\work\"), r"C:\work");
    assert_eq!(trim_cwd(r"C:\"), r"C:\");
    assert_eq!(trim_cwd(r"C:\work"), r"C:\work");
    assert_eq!(trim_cwd(r"\\srv\share\"), r"\\srv\share");
    assert_eq!(trim_cwd(r"\"), r"\");
}

#[test]
fn strays_are_what_packaged_members_started_and_their_descendants() {
    let starts = [(20, 5), (21, 6), (22, 1), (23, 7), (24, 8), (25, 9)];
    let started = |pid: u32| starts.iter().find(|(p, _)| *p == pid).map(|(_, at)| *at);
    // 10: packaged pwsh (start 5), in the job with 11 (a non-packaged member).
    let entries = [
        (24, 21), // the stray's child, listed before its parent
        (20, 10), // pwsh's child: stray
        (21, 20), // its child: stray
        (22, 10), // "child" older than pwsh: an earlier pid 10's
        (11, 10), // already a member
        (23, 11), // child of a non-packaged member: left on purpose
        (25, 23), // and its child
        (26, 10), // gone before its start time was read
    ];
    let mut out = strays(&[(10, 5)], &[10, 11], &entries, started);
    out.sort_unstable();
    assert_eq!(out, [(20, 5), (21, 6), (24, 8)]);
    assert!(
        strays(&[], &[10, 11], &entries, started).is_empty(),
        "no packaged member"
    );
    assert_eq!(
        strays(&[(10, 6)], &[10], &[(20, 10)], started),
        Vec::<(u32, u64)>::new(),
        "started before"
    );
    assert_eq!(
        strays(&[(10, 5)], &[10], &[(20, 10)], started),
        [(20, 5)],
        "started in the same tick"
    );
}

#[test]
fn a_child_started_before_its_adopted_parent_joined_is_adopted_next_round() {
    let started = |pid: u32| {
        [(20, 5), (21, 6), (30, 7)]
            .iter()
            .find(|(p, _)| *p == pid)
            .map(|(_, at)| *at)
    };
    // 20 joined the job last round; 21 is its child, started before 20 joined. 30 is a non-adopted member's child.
    let entries = [(20, 10), (21, 20), (30, 11)];
    let mut adopted = vec![(20, 5)];
    keep_adopted(&mut adopted, &[10, 11, 20], started);
    assert_eq!(adopted, [(20, 5)]);
    let mut roots = vec![(10, 4)];
    roots.extend_from_slice(&adopted);
    assert_eq!(strays(&roots, &[10, 11, 20], &entries, started), [(21, 6)]);
}

#[test]
fn adopted_processes_that_left_or_whose_pid_was_reused_are_dropped() {
    let started = |pid: u32| {
        [(20, 5), (21, 9), (22, 7)]
            .iter()
            .find(|(p, _)| *p == pid)
            .map(|(_, at)| *at)
    };
    let mut adopted = vec![(20, 5), (21, 6), (22, 7), (23, 8)];
    // 21's pid is another process now; 22 left the job; 23 is gone.
    keep_adopted(&mut adopted, &[20, 21, 23], started);
    assert_eq!(adopted, [(20, 5)]);
}

#[test]
fn the_warden_runs_only_while_a_packaged_terminal_lives() {
    let live = |t: &Option<u32>| *t;
    let mut warden = Warden::new();
    assert!(
        !warden.watch(Some(1), false),
        "a terminal whose program is not packaged"
    );
    assert_eq!(warden.round(live), None, "nothing to look after: it stops");
    assert!(warden.watch(Some(2), true), "the first packaged terminal starts it");
    assert!(!warden.watch(Some(3), true), "already running");
    assert_eq!(warden.round(live), Some(vec![2, 3]));
    let mut warden = Warden::new();
    warden.watch(None, true);
    warden.watch(Some(4), true);
    assert_eq!(warden.round(live), Some(vec![4]), "a gone terminal is dropped");
    let mut warden = Warden::new();
    warden.watch(None, true);
    assert_eq!(warden.round(live), None, "the last one gone: it stops");
    assert!(warden.watch(Some(5), true), "and starts again for the next");
}
