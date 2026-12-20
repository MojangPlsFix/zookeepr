use super::*;

fn os(v: &[&str]) -> Vec<OsString> {
    v.iter().map(OsString::from).collect()
}

fn vars(v: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
    v.iter().map(|(k, v)| (OsString::from(k), OsString::from(v))).collect()
}

fn start<'a>(os_: Os, launch: &'a [OsString], plain: &[(&str, &str)], env: &[(&str, &str)]) -> Start<'a> {
    Start {
        os: os_,
        launch,
        login: os_ == Os::Unix,
        integrated: true,
        plain_env: vars(plain),
        env: vars(env),
        helper: "/opt/zk/zookeepr",
        file: OsStr::new("/s/resume/t1-ab.json"),
    }
}

fn strings(argv: &[OsString]) -> Vec<String> {
    argv.iter().map(|a| a.to_string_lossy().into_owned()).collect()
}

#[test]
fn bash_runs_the_helper_from_a_login_interactive_shell_then_its_integrated_self() {
    let launch = os(&["/bin/bash", "--rcfile", "/zk/shell/zookeepr.bash", "-i"]);
    let plain = [("PATH", "/usr/bin"), ("HOME", "/h")];
    let env = [("PATH", "/usr/bin"), ("HOME", "/h"), ("ZOOKEEPR_SHELL_LOGIN", "1")];
    let wrapped = wrap(start(Os::Unix, &launch, &plain, &env)).unwrap();
    assert_eq!(
        strings(&wrapped.argv),
        [
            "/bin/bash",
            "-lic",
            "\"$1\" __resume; unset ZOOKEEPR_RESUME; shift; export ZOOKEEPR_SHELL_LOGIN='1'; exec \"$@\"",
            "/bin/bash",
            "/opt/zk/zookeepr",
            "/bin/bash",
            "--rcfile",
            "/zk/shell/zookeepr.bash",
            "-i",
        ]
    );
    // The wrapper keeps the integrated environment; the launch file is named in it.
    assert_eq!(
        wrapped.env,
        vars(&[
            ("PATH", "/usr/bin"),
            ("HOME", "/h"),
            ("ZOOKEEPR_SHELL_LOGIN", "1"),
            (ENV, "/s/resume/t1-ab.json")
        ])
    );
}

#[test]
fn zsh_gets_its_integration_back_only_for_the_shell_after_the_agent() {
    let launch = os(&["/usr/bin/zsh", "-l"]);
    let plain = [("ZDOTDIR", "/h/z it's"), ("GONE", "x")];
    let env = [("ZDOTDIR", "/zk/shell/zsh"), ("ZOOKEEPR_USER_ZDOTDIR", "/h/z it's")];
    let wrapped = wrap(start(Os::Unix, &launch, &plain, &env)).unwrap();
    let script = strings(&wrapped.argv)[2].clone();
    assert_eq!(
        script,
        "\"$1\" __resume; unset ZOOKEEPR_RESUME; shift; unset GONE; export ZDOTDIR='/zk/shell/zsh'; \
         export ZOOKEEPR_USER_ZDOTDIR='/h/z it'\\''s'; exec \"$@\""
    );
    assert!(
        wrapped
            .env
            .contains(&(OsString::from("ZDOTDIR"), OsString::from("/zk/shell/zsh")))
    );
    assert_eq!(&strings(&wrapped.argv)[4..], ["/opt/zk/zookeepr", "/usr/bin/zsh", "-l"]);
}

#[test]
fn a_shell_that_is_not_a_login_shell_is_not_made_one() {
    let launch = os(&["/bin/sh"]);
    let mut s = start(Os::Unix, &launch, &[], &[]);
    s.login = false;
    let wrapped = wrap(s).unwrap();
    assert_eq!(strings(&wrapped.argv)[1], "-ic");
    for shell in ["/bin/dash", "/bin/sh", "/usr/local/bin/zsh"] {
        let launch = os(&[shell, "-l"]);
        assert_eq!(
            strings(&wrap(start(Os::Unix, &launch, &[], &[])).unwrap().argv)[0],
            shell
        );
    }
}

#[test]
fn fish_uses_its_argv_list() {
    let launch = os(&["/usr/bin/fish", "-l"]);
    let plain = [("XDG_DATA_DIRS", "/usr/share")];
    let env = [("XDG_DATA_DIRS", r"/zk/shell:/usr/sh\are's")];
    let wrapped = wrap(start(Os::Unix, &launch, &plain, &env)).unwrap();
    assert_eq!(
        strings(&wrapped.argv),
        [
            "/usr/bin/fish",
            "-lic",
            r#""$argv[1]" __resume; set -e ZOOKEEPR_RESUME; set -gx XDG_DATA_DIRS '/zk/shell:/usr/sh\\are\'s'; exec $argv[2..-1]"#,
            "/opt/zk/zookeepr",
            "/usr/bin/fish",
            "-l",
        ]
    );
    assert_eq!(
        wrapped.env,
        vars(&[
            ("XDG_DATA_DIRS", r"/zk/shell:/usr/sh\are's"),
            (ENV, "/s/resume/t1-ab.json")
        ])
    );
}

#[test]
fn another_unix_shell_runs_the_helper_from_sh_without_startup_files() {
    let launch = os(&["/usr/bin/nu"]);
    let wrapped = wrap(start(Os::Unix, &launch, &[], &[])).unwrap();
    assert_eq!(
        strings(&wrapped.argv),
        [
            "/bin/sh",
            "-c",
            "\"$1\" __resume; unset ZOOKEEPR_RESUME; shift; exec \"$@\"",
            "sh",
            "/opt/zk/zookeepr",
            "/usr/bin/nu",
        ]
    );
}

#[test]
fn powershell_runs_the_helper_after_its_integration_and_stays() {
    let launch = os(&[r"C:\pwsh\pwsh.exe", "-NoLogo", "-NoExit", "-EncodedCommand", "X"]);
    let mut s = start(Os::Windows, &launch, &[], &[("Path", r"C:\zk")]);
    s.helper = r"C:\Users\O'Neil\zk\zookeepr.exe";
    let wrapped = wrap(s).unwrap();
    let call = "& 'C:\\Users\\O''Neil\\zk\\zookeepr.exe' __resume; Remove-Item Env:ZOOKEEPR_RESUME -ErrorAction Ignore";
    assert_eq!(
        strings(&wrapped.argv),
        [
            r"C:\pwsh\pwsh.exe",
            "-NoLogo",
            "-NoExit",
            "-EncodedCommand",
            shell_integration::pwsh_command_then(call).as_str(),
        ]
    );
    // PowerShell keeps the integrated environment.
    assert_eq!(wrapped.env, vars(&[("Path", r"C:\zk"), (ENV, "/s/resume/t1-ab.json")]));

    let plain = os(&["powershell.exe"]);
    let mut s = start(Os::Windows, &plain, &[], &[]);
    s.integrated = false;
    assert_eq!(
        strings(&wrap(s).unwrap().argv),
        [
            "powershell.exe",
            "-NoExit",
            "-Command",
            "& '/opt/zk/zookeepr' __resume; Remove-Item Env:ZOOKEEPR_RESUME -ErrorAction Ignore"
        ]
    );
}

#[test]
fn cmd_runs_the_helper_from_its_own_dir() {
    let launch = os(&[r"C:\Windows\System32\cmd.exe"]);
    let mut s = start(Os::Windows, &launch, &[], &[("PROMPT", "$P$G")]);
    s.helper = r"C:\Users\Jo Smith (x)\zk\zookeepr.exe";
    let wrapped = wrap(s).unwrap();
    // Never a `zookeepr` the worktree holds: cmd looks in the current directory first.
    assert_eq!(
        strings(&wrapped.argv),
        [
            r"C:\Windows\System32\cmd.exe",
            "/K",
            r"pushd C:\Users\Jo Smith (x)\zk && zookeepr.exe __resume & popd & set ZOOKEEPR_RESUME="
        ]
    );
    // A dir cmd would parse resumes the shell alone.
    for helper in [r"C:\R&D\zookeepr.exe", r"C:\100%\zookeepr.exe", r"C:\a^b\zookeepr.exe"] {
        let mut s = start(Os::Windows, &launch, &[], &[]);
        s.helper = helper;
        assert_eq!(wrap(s), None, "{helper}");
    }
    // A stale value (any case on Windows) is replaced, never doubled.
    let stale = [("Zookeepr_Resume", "old")];
    let wrapped = wrap(start(Os::Windows, &launch, &[], &stale)).unwrap();
    assert_eq!(wrapped.env, vars(&[(ENV, "/s/resume/t1-ab.json")]));
}

#[test]
fn an_unknown_windows_shell_resumes_without_its_agent() {
    let launch = os(&[r"C:\tools\nu.exe"]);
    assert_eq!(wrap(start(Os::Windows, &launch, &[], &[])), None);
    assert_eq!(wrap(start(Os::Unix, &[], &[], &[])), None);
}

#[test]
fn shells_are_known_by_file_name() {
    for (os_, name, shell) in [
        (Os::Unix, "/bin/BASH", Some(Shell::Posix)),
        (Os::Unix, "/bin/bash", Some(Shell::Posix)),
        (Os::Unix, "/usr/bin/pwsh", Some(Shell::Pwsh)),
        (Os::Unix, "/usr/bin/powershell", Some(Shell::Other)),
        (Os::Unix, "fish", Some(Shell::Fish)),
        (Os::Windows, r"C:\x\PwSh.EXE", Some(Shell::Pwsh)),
        (Os::Windows, "C:/x/powershell.exe", Some(Shell::Pwsh)),
        (Os::Windows, r"C:\x\CMD.exe", Some(Shell::Cmd)),
        (Os::Windows, r"C:\x\bash.exe", None),
    ] {
        assert_eq!(Shell::of(os_, OsStr::new(name)), shell, "{name}");
    }
}

#[test]
fn variables_that_are_no_identifiers_are_left_alone() {
    let launch = os(&["/bin/bash", "-l"]);
    let env = [("A-B", "1"), ("9X", "1"), ("_ok", "1")];
    let script = strings(&wrap(start(Os::Unix, &launch, &[], &env)).unwrap().argv)[2].clone();
    assert!(script.contains("export _ok='1';"), "{script}");
    assert!(!script.contains("A-B") && !script.contains("9X"), "{script}");
}

#[test]
fn a_launch_file_is_runnable_only_when_clean() {
    let file = |argv: &[&str], cwd: &str| LaunchFile {
        argv: argv.iter().map(|s| (*s).to_owned()).collect(),
        cwd: cwd.to_owned(),
    };
    assert!(file(&["claude", "--resume", "u"], "/w").runnable());
    assert!(file(&["a"; 64], "/w").runnable());
    assert!(!file(&["a"; 65], "/w").runnable());
    assert!(!file(&[], "/w").runnable());
    assert!(!file(&[""], "/w").runnable());
    assert!(!file(&["claude", "x\ny"], "/w").runnable());
    assert!(!file(&["claude"], "").runnable());
    assert!(!file(&["claude"], "/w\u{7}").runnable());
}

#[test]
fn quoting_round_trips_the_awkward_characters() {
    assert_eq!(posix_word("it's"), r"'it'\''s'");
    assert_eq!(fish_word(r"a\b'c"), r"'a\\b\'c'");
    assert_eq!(pwsh_word("a'b\u{2019}c"), "'a''b\u{2019}\u{2019}c'");
}
