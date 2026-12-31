//! Unit tests of the launch plan (M3.A4): the Unix wrapper per shell, the `PATH` search, the Windows resolution
//! order (AC-AGENT-36/37 decision parts) and the plan's session id and prompt checks.

use std::collections::HashMap;

use super::*;

const U: &str = "550e8400-e29b-41d4-a716-446655440000";

fn s(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn bash_and_zsh_run_the_posix_script_login_interactive() {
    for shell in ["/bin/bash", "/usr/bin/zsh", "bash"] {
        assert_eq!(
            unix_wrap(Some(shell), "", s(&["claude", "x y"])),
            s(&[shell, "-lic", POSIX_SCRIPT, "zookeepr", "claude", "x y"])
        );
    }
}

#[test]
fn fish_gets_its_own_script() {
    assert_eq!(
        unix_wrap(Some("/usr/bin/fish"), "", s(&["omp"])),
        s(&["/usr/bin/fish", "-lic", FISH_SCRIPT, "omp"])
    );
}

/// A tail ([`unix_tail`]) goes to the tail form of each script as its first argument.
#[test]
fn a_path_tail_is_the_first_argument_of_the_tail_script() {
    assert_eq!(
        unix_wrap(Some("/bin/zsh"), "/h/a:/h/b", s(&["/h/a/pi"])),
        s(&[
            "/bin/zsh",
            "-lic",
            POSIX_TAIL_SCRIPT,
            "zookeepr",
            "/h/a:/h/b",
            "/h/a/pi"
        ])
    );
    assert_eq!(
        unix_wrap(Some("/usr/bin/fish"), "/h/a", s(&["/h/a/pi"])),
        s(&["/usr/bin/fish", "-lic", FISH_TAIL_SCRIPT, "/h/a", "/h/a/pi"])
    );
    assert_eq!(
        unix_wrap(None, "/h/a", s(&["/h/a/pi"])),
        s(&["/bin/sh", "-c", POSIX_TAIL_SCRIPT, "zookeepr", "/h/a", "/h/a/pi"])
    );
    let target = Target::Unix {
        program: "/h/a/pi".to_owned(),
        shell: None,
        tail: "/h/a".to_owned(),
    };
    let continued = plan(Harness::Pi, Kind::Continue, None, &Options::default(), &target);
    assert_eq!(
        continued.map(|plan| plan.argv),
        Ok(s(&[
            "/bin/sh",
            "-c",
            POSIX_TAIL_SCRIPT,
            "zookeepr",
            "/h/a",
            "/h/a/pi",
            "--continue"
        ]))
    );
}

/// A harness found in an install folder appends all of them; one the login `PATH` found appends none.
#[test]
fn only_a_harness_found_in_an_install_folder_gets_the_path_tail() {
    let installs = unix_install_dirs("/h", &s(&["v22.1.0"]));
    let all = installs.join(":");
    assert_eq!(unix_tail("/h/.nvm/versions/node/v22.1.0/bin/pi", &installs), all);
    assert_eq!(unix_tail("/h/.npm-global/bin/pi", &installs), all);
    assert_eq!(unix_tail("/usr/bin/pi", &installs), "");
    assert_eq!(unix_tail("/h/.nvm/versions/node/v22.1.0/bin/sub/pi", &installs), "");
    assert_eq!(unix_tail("pi", &installs), "");
}

#[test]
fn other_shells_fall_back_to_bin_sh() {
    for shell in [Some("/usr/bin/nu"), Some("/opt/bashful"), Some("/bin/sh"), None] {
        assert_eq!(
            unix_wrap(shell, "", s(&["pi"])),
            s(&["/bin/sh", "-c", POSIX_SCRIPT, "zookeepr", "pi"]),
            "{shell:?}"
        );
    }
}

#[test]
fn unix_find_walks_path_in_order_skipping_empty_relative_and_windows_dirs() {
    let files = [
        "/claude",
        "/b/claude",
        "/c/claude",
        "/mnt/c/bin/claude",
        "rel/claude",
        "./claude",
    ];
    let is_file = |f: &str| files.contains(&f);
    assert_eq!(
        unix_find("claude", ":/x:/b/:/c", None, is_file).as_deref(),
        Some("/b/claude")
    );
    assert_eq!(
        unix_find("claude", "rel:.:/c", None, is_file).as_deref(),
        Some("/c/claude")
    );
    assert_eq!(
        unix_find("claude", "/mnt/c/bin:/c", Some("/mnt/"), is_file).as_deref(),
        Some("/c/claude")
    );
    assert_eq!(
        unix_find("claude", "/mnt/c/bin:/c", None, is_file).as_deref(),
        Some("/mnt/c/bin/claude")
    );
    // `root = /` in wsl.conf: the drives are `/c`, `/d`, and nothing else is of Windows.
    assert_eq!(
        unix_find("claude", "/c:/mnt/c/bin", Some("/"), is_file).as_deref(),
        Some("/mnt/c/bin/claude")
    );
    assert_eq!(unix_find("claude", "/x", None, is_file), None);
    // Below the automount root only the one-letter folders are Windows drives: WSL's own and a disk of Linux stay.
    for kept in ["/mnt/wsl/bin", "/mnt/data/bin"] {
        let program = format!("{kept}/claude");
        let found = unix_find("claude", kept, Some("/mnt/"), |file| file == program);
        assert_eq!(found.as_deref(), Some(program.as_str()));
    }
}

/// The install folders come after the login PATH, so its own order wins; nvm versions newest first by number,
/// not by text (`v9` before `v10` lexically).
#[test]
fn the_unix_search_adds_install_folders_after_the_login_path() {
    let installs = unix_install_dirs("/h", &[]).join(":");
    assert!(
        installs.starts_with("/h/.local/bin:/h/.bun/bin:/h/.npm-global/bin"),
        "{installs}"
    );
    assert_eq!(
        unix_search_path("/usr/bin:/bin", &unix_install_dirs("/h", &[])),
        format!("/usr/bin:/bin:{installs}")
    );
    assert_eq!(unix_search_path("", &unix_install_dirs("/h/", &[])), installs);
    let nvm = s(&["v9.11.2", "v26.15.0", "v26.4.1", "v10.0.0", "system"]);
    assert_eq!(
        unix_search_path("/bin", &unix_install_dirs("/h", &nvm)),
        format!(
            "/bin:{installs}:/h/.nvm/versions/node/v26.15.0/bin:/h/.nvm/versions/node/v26.4.1/bin:\
             /h/.nvm/versions/node/v10.0.0/bin:/h/.nvm/versions/node/v9.11.2/bin:/h/.nvm/versions/node/system/bin"
        )
    );
    let files = [
        "/h/.bun/bin/omp",
        "/usr/bin/omp",
        "/h/.nvm/versions/node/v26.15.0/bin/codex",
    ];
    let is_file = |f: &str| files.contains(&f);
    let path = unix_search_path("/usr/bin", &unix_install_dirs("/h", &nvm));
    assert_eq!(unix_find("omp", &path, None, is_file).as_deref(), Some("/usr/bin/omp"));
    assert_eq!(
        unix_find("codex", &path, None, is_file).as_deref(),
        Some("/h/.nvm/versions/node/v26.15.0/bin/codex")
    );
}

#[test]
fn the_windows_search_adds_the_fresh_path_after_the_daemons() {
    assert_eq!(windows_path(r"C:\a", Some(r"C:\b;C:\c")), r"C:\a;C:\b;C:\c");
    assert_eq!(windows_path(r"C:\a", Some("")), r"C:\a");
    assert_eq!(windows_path(r"C:\a", None), r"C:\a");
}

#[test]
fn an_open_fence_allows_everything_without_resolving() {
    let fence = Fence::default();
    assert!(fence.is_open());
    assert!(fence.allows(|| panic!("an open fence resolves nothing")));
    assert_eq!(fence.access(true, || panic!("unresolved")), Access::Usable);
    assert_eq!(fence.access(false, || panic!("unresolved")), Access::Missing);
}

/// An isolated instance whose home cannot be established keeps everything out (fails closed).
#[test]
fn an_isolated_fence_without_a_home_allows_nothing() {
    let fence = Fence::isolated(None, Some(PathBuf::from("/tmp/zk")));
    assert!(!fence.is_open());
    assert!(!fence.allows(|| Some(PathBuf::from("/usr/bin/claude"))));
    assert!(!fence.allows(|| Some(PathBuf::from("/tmp/zk/fakebin/claude"))));
    assert_eq!(
        Fence::isolated(Some(PathBuf::from("/home/u")), None),
        Fence::new(PathBuf::from("/home/u"), None)
    );
}

#[test]
fn access_tells_missing_files_from_forbidden_ones() {
    let fence = Fence::new(PathBuf::from("/home/u"), None);
    let at = |path: &'static str| move || Some(PathBuf::from(path));
    assert_eq!(fence.access(true, at("/usr/bin/claude")), Access::Usable);
    assert_eq!(fence.access(true, at("/home/u/bin/claude")), Access::Forbidden);
    assert_eq!(fence.access(true, || None), Access::Forbidden);
    assert_eq!(
        fence.access(false, || panic!("a missing file is not resolved")),
        Access::Missing
    );
}

#[test]
fn a_fence_keeps_out_the_home_but_not_an_instance_inside_it() {
    let p = PathBuf::from;
    let some = |path: &'static str| move || Some(PathBuf::from(path));
    let fence = Fence::new(p("/home/u"), Some(p("/home/u/zk-dev")));
    assert!(!fence.is_open());
    assert!(!fence.allows(some("/home/u/.local/bin/claude")));
    assert!(!fence.allows(some("/home/u")));
    assert!(fence.allows(some("/home/u/zk-dev/bin/claude")));
    assert!(fence.allows(some("/home/user2/bin/claude")), "whole components only");
    assert!(fence.allows(some("/usr/bin/claude")));
    assert!(!fence.allows(|| None), "an unresolvable file is not used");
    // An instance holding the home (the test layout `<h>` with `HOME=<h>/home`), equal to it or elsewhere lets
    // nothing of the home through.
    for instance in ["/home", "/home/u", "/tmp/zk"] {
        let fence = Fence::new(p("/home/u"), Some(p(instance)));
        assert!(!fence.allows(some("/home/u/.local/bin/claude")), "{instance}");
        assert!(fence.allows(some("/tmp/zk/fakebin/claude")), "{instance}");
    }
    let fence = Fence::new(p("/home/u"), None);
    assert!(!fence.allows(some("/home/u/zk-dev/bin/claude")));
    assert!(fence.allows(some("/opt/claude")));
}

/// A fake Windows file system: paths (case-insensitive, as on NTFS) and file texts.
struct Fs(HashMap<&'static str, &'static str>);

impl Fs {
    fn get(&self, file: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(file))
            .map(|(_, text)| *text)
    }

    fn find(&self, path: &str) -> Option<Resolved> {
        self.find_fenced(path, &[])
    }

    /// [`Fs::find`] with the files `fenced` resolving into the home (through a junction, say): they exist, and the
    /// fence keeps them out.
    fn find_fenced(&self, path: &str, fenced: &[&str]) -> Option<Resolved> {
        let access = |f: &str| match self.get(f) {
            None => Access::Missing,
            Some(_) if fenced.iter().any(|fenced| fenced.eq_ignore_ascii_case(f)) => Access::Forbidden,
            Some(_) => Access::Usable,
        };
        let read = |f: &str| self.get(f).map(str::to_owned);
        windows_find("claude", path, ".com;.exe;.bat;.cmd", &access, &read)
    }
}

const NPM_SHIM: &str = "@ECHO off\r\nGOTO start\r\n:find_dp0\r\nSET dp0=%~dp0\r\nEXIT /b\r\n:start\r\nSETLOCAL\r\n\
CALL :find_dp0\r\n\r\nIF EXIST \"%dp0%\\node.exe\" (\r\n  SET \"_prog=%dp0%\\node.exe\"\r\n) ELSE (\r\n  SET \
\"_prog=node\"\r\n  SET PATHEXT=%PATHEXT:;.JS;=;%\r\n)\r\n\r\nendLocal & goto #_undefined_# 2>NUL || title \
%COMSPEC% & \"%_prog%\"  \"%dp0%\\node_modules\\@anthropic-ai\\claude-code\\cli.js\" %*\r\n";
const ENTRY: &str = r"C:\npm\node_modules\@anthropic-ai\claude-code\cli.js";

#[test]
fn a_real_exe_wins_over_an_earlier_shim() {
    let fs = Fs(HashMap::from([
        (r"C:\a\claude.cmd", NPM_SHIM),
        (r"C:\b\claude.exe", ""),
    ]));
    assert_eq!(
        fs.find(r"C:\a;C:\b"),
        Some(Resolved::Exe(r"C:\b\claude.exe".to_owned()))
    );
}

#[test]
fn an_npm_shim_resolves_to_node_and_its_entry() {
    let beside = Fs(HashMap::from([
        (r"C:\npm\claude.cmd", NPM_SHIM),
        (ENTRY, ""),
        (r"C:\npm\node.exe", ""),
        (r"C:\n\node.exe", ""),
    ]));
    let node = |node: &str| Resolved::Node {
        node: node.to_owned(),
        entry: ENTRY.to_owned(),
    };
    assert_eq!(beside.find(r"C:\n;C:\npm"), Some(node(r"C:\npm\node.exe")));
    let on_path = Fs(HashMap::from([
        (r"C:\npm\claude.cmd", NPM_SHIM),
        (ENTRY, ""),
        (r"C:\n\node.exe", ""),
    ]));
    assert_eq!(on_path.find(r"C:\npm;C:\n"), Some(node(r"C:\n\node.exe")));
}

#[test]
fn a_shim_without_node_entry_or_node_runs_as_a_shim() {
    let shim = Some(Resolved::Shim(r"C:\npm\claude.cmd".to_owned()));
    let no_node = Fs(HashMap::from([(r"C:\npm\claude.cmd", NPM_SHIM), (ENTRY, "")]));
    assert_eq!(no_node.find(r"C:\npm"), shim);
    let no_entry = Fs(HashMap::from([
        (r"C:\npm\claude.cmd", NPM_SHIM),
        (r"C:\npm\node.exe", ""),
    ]));
    assert_eq!(no_entry.find(r"C:\npm"), shim);
    let opaque = Fs(HashMap::from([
        (r"C:\npm\claude.cmd", "@echo off\r\nreal.bat %*\r\n"),
        (r"C:\npm\node.exe", ""),
    ]));
    assert_eq!(opaque.find(r"C:\npm"), shim);
}

/// The shim of a package whose `bin` is a program itself (OpenCode) needs no node, and its prompt no `cmd.exe`.
#[test]
fn an_npm_shim_of_a_program_resolves_to_it() {
    const PROGRAM: &str = r"C:\npm\node_modules\@opencode\cli\bin\opencode.exe";
    const SHIM: &str = "@ECHO off\r\nGOTO start\r\n:find_dp0\r\nSET dp0=%~dp0\r\nEXIT /b\r\n:start\r\nSETLOCAL\r\n\
CALL :find_dp0\r\n\"%dp0%\\node_modules\\@opencode\\cli\\bin\\opencode.exe\"   %*\r\n";
    let found = |files: &[&'static str], forbidden: &[&str]| {
        let files = files
            .iter()
            .map(|file| (*file, ""))
            .chain([(r"C:\npm\claude.cmd", SHIM)]);
        Fs(files.collect()).find_fenced(r"C:\npm;C:\n", forbidden)
    };
    let program = Some(Resolved::Exe(PROGRAM.to_owned()));
    assert_eq!(found(&[PROGRAM], &[]), program);
    assert_eq!(found(&[PROGRAM, r"C:\n\node.exe"], &[r"C:\n\node.exe"]), program);
    assert_eq!(found(&[PROGRAM], &[PROGRAM]), None);
    // An install whose program is missing says so itself.
    assert_eq!(found(&[], &[]), Some(Resolved::Shim(r"C:\npm\claude.cmd".to_owned())));
}

/// An allowed shim never runs what the fence keeps out (D52): a forbidden entry script, a forbidden node beside it,
/// or a forbidden `node` the shim would find first on `PATH` rejects the shim, and the search goes on to the next
/// one. Node running the entry directly passes over a forbidden node on `PATH`.
#[test]
fn a_shim_that_would_run_a_forbidden_entry_or_node_is_passed_over() {
    let shim = || Some(Resolved::Shim(r"C:\npm\claude.cmd".to_owned()));
    let node = |node: &str| {
        Some(Resolved::Node {
            node: node.to_owned(),
            entry: ENTRY.to_owned(),
        })
    };
    let fs = Fs(HashMap::from([
        (r"C:\npm\claude.cmd", NPM_SHIM),
        (ENTRY, ""),
        (r"C:\npm\node.exe", ""),
        (r"C:\n\node.exe", ""),
        (r"C:\b\claude.cmd", "@echo off\r\nreal.bat %*\r\n"),
    ]));
    // The entry resolves into the home: the shim is not run; a later shim on `PATH` is.
    assert_eq!(fs.find_fenced(r"C:\npm", &[ENTRY]), None);
    assert_eq!(
        fs.find_fenced(r"C:\npm;C:\b", &[ENTRY]),
        Some(Resolved::Shim(r"C:\b\claude.cmd".to_owned()))
    );
    // The node beside the shim is forbidden: node from `PATH` runs the entry; without one, the shim (which would
    // pick the forbidden node) is not run.
    assert_eq!(
        fs.find_fenced(r"C:\npm;C:\n", &[r"C:\npm\node.exe"]),
        node(r"C:\n\node.exe")
    );
    assert_eq!(fs.find_fenced(r"C:\npm", &[r"C:\npm\node.exe"]), None);
    let no_beside = Fs(HashMap::from([
        (r"C:\npm\claude.cmd", NPM_SHIM),
        (ENTRY, ""),
        (r"C:\h\node.exe", ""),
        (r"C:\n\node.exe", ""),
    ]));
    assert_eq!(
        no_beside.find_fenced(r"C:\npm;C:\h;C:\n", &[r"C:\h\node.exe"]),
        node(r"C:\n\node.exe")
    );
    assert_eq!(no_beside.find_fenced(r"C:\npm;C:\h", &[r"C:\h\node.exe"]), None);
    // A missing entry: the shim runs unless the node it would pick is forbidden.
    let missing_entry = Fs(HashMap::from([
        (r"C:\npm\claude.cmd", NPM_SHIM),
        (r"C:\h\node.exe", ""),
    ]));
    assert_eq!(missing_entry.find_fenced(r"C:\npm;C:\h", &[]), shim());
    assert_eq!(missing_entry.find_fenced(r"C:\npm;C:\h", &[r"C:\h\node.exe"]), None);
    // A forbidden node later on `PATH` than the one the shim picks does not matter.
    let later = Fs(HashMap::from([
        (r"C:\npm\claude.cmd", NPM_SHIM),
        (r"C:\n\node.exe", ""),
        (r"C:\h\node.exe", ""),
    ]));
    assert_eq!(later.find_fenced(r"C:\npm;C:\n;C:\h", &[r"C:\h\node.exe"]), shim());
}

#[test]
fn other_pathext_programs_run_directly_and_missing_ones_are_none() {
    let com = Fs(HashMap::from([(r"C:\a\claude.com", "")]));
    assert_eq!(com.find(r"C:\a"), Some(Resolved::Exe(r"C:\a\claude.com".to_owned())));
    assert_eq!(Fs(HashMap::new()).find(r"C:\a"), None);
}

#[test]
fn npm_entry_reads_dp0_relative_node_scripts() {
    let shim = r"C:\npm\x.cmd";
    assert_eq!(npm_entry(shim, NPM_SHIM).as_deref(), Some(ENTRY));
    assert_eq!(
        npm_entry(shim, r#""%~dp0\node_modules\@scope\pkg\bin\run.MJS" %*"#).as_deref(),
        Some(r"C:\npm\node_modules\@scope\pkg\bin\run.MJS")
    );
    assert_eq!(
        npm_entry(shim, r"node %dp0%/node_modules/p/i.cjs").as_deref(),
        Some(r"C:\npm\node_modules/p/i.cjs")
    );
    assert_eq!(npm_entry(shim, r#""%dp0%\node.exe""#), None);
    assert_eq!(npm_entry(shim, r#""%dp0%\lib\cli.js""#), None);
    assert_eq!(npm_entry(shim, r#""%dp0%\node_modules\p\package.json""#), None);
    assert_eq!(npm_entry(shim, r#""C:\node_modules\p\cli.js""#), None);
}

#[test]
fn resolved_replaces_the_program() {
    let argv = s(&["claude", "--session-id", U]);
    assert_eq!(
        Resolved::Exe("c.exe".to_owned()).argv(argv.clone()),
        s(&["c.exe", "--session-id", U])
    );
    assert_eq!(
        Resolved::Shim("c.cmd".to_owned()).argv(argv.clone()),
        s(&["c.cmd", "--session-id", U])
    );
    let node = Resolved::Node {
        node: "node.exe".to_owned(),
        entry: "cli.js".to_owned(),
    };
    assert_eq!(node.argv(argv), s(&["node.exe", "cli.js", "--session-id", U]));
}

fn bash() -> Target {
    Target::Unix {
        program: "/opt/bin/claude".to_owned(),
        shell: Some("/bin/bash".to_owned()),
        tail: String::new(),
    }
}

#[test]
fn a_new_session_carries_the_id_and_the_prompt_as_one_argument() {
    let plan = plan(
        Harness::Claude,
        Kind::New { prompt: Some("fix it") },
        Some(U),
        &Options::default(),
        &bash(),
    );
    let want = Plan {
        argv: s(&[
            "/bin/bash",
            "-lic",
            POSIX_SCRIPT,
            "zookeepr",
            "/opt/bin/claude",
            "--session-id",
            U,
            "--",
            "fix it",
        ]),
        session_id: Some(U.to_owned()),
        prompt: PromptDelivery::Argv,
    };
    assert_eq!(plan, Ok(want));
}

#[test]
fn prompts_a_harness_would_not_read_as_text_fail_the_plan() {
    let opts = Options::default();
    let refused = Err(LaunchError::Prompt(PromptError::NotText));
    let new = |h, prompt| plan(h, Kind::New { prompt: Some(prompt) }, Some(U), &opts, &bash());
    assert_eq!(new(Harness::Claude, "update"), refused);
    assert_eq!(new(Harness::Pi, "@/etc/passwd"), refused);
    let exe = Target::Windows(Resolved::Exe(r"C:\b\claude.exe".to_owned()));
    let windows = plan(
        Harness::Claude,
        Kind::New { prompt: Some("doctor") },
        Some(U),
        &opts,
        &exe,
    );
    assert_eq!(windows, refused);
    assert!(new(Harness::Codex, "resume").is_ok());
    assert!(new(Harness::Claude, "--help").is_ok());
}

#[test]
fn codex_gets_no_session_id_of_ours() {
    let plan = plan(
        Harness::Codex,
        Kind::New { prompt: None },
        Some(U),
        &Options::default(),
        &bash(),
    );
    let want = Plan {
        argv: s(&["/bin/bash", "-lic", POSIX_SCRIPT, "zookeepr", "/opt/bin/claude"]),
        session_id: None,
        prompt: PromptDelivery::None,
    };
    assert_eq!(plan, Ok(want));
}

#[test]
fn resume_and_continue_carry_no_prompt() {
    let opts = Options::default();
    let target = Target::Unix {
        program: "/x/pi".to_owned(),
        shell: None,
        tail: String::new(),
    };
    let resumed = plan(Harness::Pi, Kind::Resume(U), Some("other"), &opts, &target);
    assert_eq!(
        resumed,
        Ok(Plan {
            argv: s(&["/bin/sh", "-c", POSIX_SCRIPT, "zookeepr", "/x/pi", "--session-id", U]),
            session_id: Some(U.to_owned()),
            prompt: PromptDelivery::None,
        })
    );
    // A session omp named itself: `--session-id` takes only ids of zookeepr's kind. Its options come back all the same.
    let extra = s(&["--approval-mode", "write"]);
    let own = Options { extra: &extra, ..opts };
    let reported = plan(Harness::Omp, Kind::Reported("/h/s.jsonl"), Some("other"), &own, &target).unwrap();
    assert_eq!(
        reported.argv[4..],
        s(&["/x/pi", "--resume=/h/s.jsonl", "--approval-mode", "write"])
    );
    assert_eq!((reported.session_id, reported.prompt), (None, PromptDelivery::None));
    let continued = plan(Harness::Omp, Kind::Continue, Some("other"), &opts, &target);
    assert_eq!(
        continued.map(|p| (p.session_id, p.prompt)),
        Ok((None, PromptDelivery::None))
    );
}

#[test]
fn prompts_that_cannot_travel_as_argv_fail_the_plan() {
    let opts = Options::default();
    let nul = plan(Harness::Pi, Kind::New { prompt: Some("a\0") }, Some(U), &opts, &bash());
    assert_eq!(nul, Err(LaunchError::Prompt(PromptError::Unencodable)));
    let shim = Target::Windows(Resolved::Shim(r"C:\b\claude.cmd".to_owned()));
    let long = "x".repeat(9000);
    let too_long = plan(
        Harness::Claude,
        Kind::New { prompt: Some(&long) },
        Some(U),
        &opts,
        &shim,
    );
    assert_eq!(too_long, Err(LaunchError::Prompt(PromptError::TooLong)));
    let broken = plan(
        Harness::Claude,
        Kind::New { prompt: Some("a\nb") },
        Some(U),
        &opts,
        &shim,
    );
    assert_eq!(broken, Err(LaunchError::Prompt(PromptError::Unencodable)));
}

#[test]
fn windows_plans_run_the_resolved_program_and_check_only_prompts() {
    let extra = vec!["y".repeat(9000)];
    let opts = Options {
        extra: &extra,
        ..Options::default()
    };
    let shim = Target::Windows(Resolved::Shim(r"C:\b\claude.cmd".to_owned()));
    let plan = plan(Harness::Claude, Kind::New { prompt: None }, Some(U), &opts, &shim);
    let want = [r"C:\b\claude.cmd", "--session-id", U, extra[0].as_str()];
    assert_eq!(plan.map(|p| p.argv), Ok(s(&want)));
}

/// AC-AGENT-54: a launch that surely began an empty session, with the user's flags; anything not known to is not one.
#[test]
fn only_a_launch_without_a_prompt_and_with_plain_flags_began_an_empty_session() {
    let ours = r#"{"statusLine":{"type":"command","command":"/z/zookeepr usage report-claude --chain eA=="}}"#;
    let theirs = r#"{"statusLine":{"type":"command","command":"mine"}}"#;
    let launched = |harness, settings, extra: &[&str], prompt| {
        let extra = s(extra);
        let opts = Options {
            settings,
            extra: &extra,
            ..Options::default()
        };
        plan(harness, Kind::New { prompt }, Some(U), &opts, &bash())
            .unwrap()
            .argv
    };
    let flags = ["--model", "opus", "--verbose", "--permission-mode", "plan"];
    for settings in [None, Some(ours)] {
        for extra in [&flags[..], &[]] {
            let argv = launched(Harness::Claude, settings, extra, None);
            assert_eq!(empty_start(Harness::Claude, &argv, U), Some(&s(extra)[..]), "{argv:?}");
            assert_eq!(start_flags(Harness::Claude, &argv), Some(&s(extra)[..]), "{argv:?}");
        }
        let argv = launched(Harness::Claude, settings, &flags, Some("go"));
        assert_eq!(empty_start(Harness::Claude, &argv, U), None, "a prompt");
    }
    for extra in [
        &["--continue"][..],
        &["--model", "opus", "--resume", "x"],
        &["fix it"],
        &["--model"],
        &["--settings", theirs],
    ] {
        let argv = launched(Harness::Claude, None, extra, None);
        assert_eq!(empty_start(Harness::Claude, &argv, U), None, "{extra:?}");
    }
    let argv = launched(Harness::Claude, None, &[], None);
    assert_eq!(empty_start(Harness::Claude, &argv, "another"), None);
    let resumed = plan(Harness::Claude, Kind::Resume(U), None, &Options::default(), &bash());
    let resumed = resumed.unwrap().argv;
    assert_eq!(empty_start(Harness::Claude, &resumed, U), None);
    assert_eq!(start_flags(Harness::Claude, &resumed), None);
    let argv = launched(Harness::Pi, None, &[], None);
    assert_eq!(
        empty_start(Harness::Pi, &argv, U),
        None,
        "it opens the same session again"
    );
}

#[test]
fn launch_errors_map_to_wire_codes() {
    let code = |err: LaunchError| ErrorBody::from(err).code;
    assert_eq!(code(LaunchError::NotFound(Harness::Claude)), ErrorCode::HarnessNotFound);
    assert_eq!(
        code(LaunchError::Prompt(PromptError::TooLong)),
        ErrorCode::PromptTooLong
    );
    assert_eq!(code(LaunchError::NoRandom("x".to_owned())), ErrorCode::SpawnFailed);
    assert!(
        ErrorBody::from(LaunchError::NotFound(Harness::Pi))
            .message
            .contains("pi")
    );
}

#[test]
fn typed_resume_is_the_table_argv_at_the_found_program_unwrapped() {
    let unix = Target::Unix {
        program: "/opt/bin/claude".to_owned(),
        shell: Some("/bin/zsh".to_owned()),
        tail: "/opt/bin".to_owned(),
    };
    let claude =
        || crate::agent::harness::typed_argv(Harness::Claude, crate::agent::harness::SessionRef::Id(U)).unwrap();
    assert_eq!(typed_resume(claude(), &unix), s(&["/opt/bin/claude", "--resume", U]));
    let node = Target::Windows(Resolved::Node {
        node: r"C:\n\node.exe".to_owned(),
        entry: r"C:\n\cli.js".to_owned(),
    });
    assert_eq!(
        typed_resume(claude(), &node),
        s(&[r"C:\n\node.exe", r"C:\n\cli.js", "--resume", U])
    );
}
