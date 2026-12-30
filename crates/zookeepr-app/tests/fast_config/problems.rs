//! What is wrong with a file, and what applies instead (AC-CONFIG-01, AC-CONFIG-02).

use zookeepr_app::vm::config::{Config, Notice, Problem, Show, check};

const ACTIONS: &[&str] = &["tab.new", "tab.close", "config.open"];

/// The problems of `text` read over `before`, as shown, and the settings in force then.
fn read_over(before: &Config, text: &str) -> (Config, Vec<String>) {
    let read = check(text, before, ACTIONS).expect("parses");
    (read.config, read.problems.iter().map(ToString::to_string).collect())
}

/// The settings `text` gives, which must be right.
fn good(text: &str) -> Config {
    let (config, problems) = read_over(&Config::default(), text);
    assert_eq!(problems, [""; 0]);
    config
}

/// Each wrong value alone: the line, what the key takes, what was found and the default that stands in.
#[test]
fn a_wrong_value_says_what_the_key_takes_and_what_applies() {
    let long = format!("[ui]\nreduce_motion = \"{}\"\n", "x".repeat(60));
    let cut = format!(
        "reduce_motion must be true or false, not \"{}…. Using false.",
        "x".repeat(39)
    );
    for (text, line, shown) in [
        (
            "[terminal]\n\n# big\nfont_size = \"big\"\n",
            4,
            "font_size must be a number, not \"big\". Using 13.",
        ),
        (
            "[terminal]\nfont_size = 13.5\n",
            2,
            "font_size must be a whole number, not 13.5. Using 13.",
        ),
        (
            "[terminal]\nfont_size = 0\n",
            2,
            "font_size must be from 6 to 96, not 0. Using 13.",
        ),
        (
            "[terminal]\nfont_size = 97\n",
            2,
            "font_size must be from 6 to 96, not 97. Using 13.",
        ),
        (
            "[terminal]\nfont_size = 99999999999999999999\n",
            2,
            "font_size must be from 6 to 96, not 99999999999999999999. Using 13.",
        ),
        (
            "[terminal]\nfont_size.px = 3\n",
            2,
            "font_size must be a number, not a section. Using 13.",
        ),
        (
            "[terminal]\nline_height = true\n",
            2,
            "line_height must be a number, not true. Using 1.0.",
        ),
        (
            "[usage.claude]\npoll = 'no'\n",
            2,
            "poll must be true or false, not 'no'. Using true.",
        ),
        (
            "[shell]\nunix = [\n  1,\n]\n",
            2,
            "unix must be \"auto\" or a path in quotes, not [ 1, ]. Using \"auto\".",
        ),
        (
            "[agents]\ncodex_no_daemon = \"maybe\"\n",
            2,
            "codex_no_daemon must be \"auto\", true or false, not \"maybe\". Using \"auto\".",
        ),
        (
            "[log]\nlevel = \"loud\"\n",
            2,
            "level must be \"error\", \"warn\", \"info\", \"debug\" or \"trace\", not \"loud\". Using \"info\".",
        ),
        (
            "[environments]\nhidden = [\"wsl:Arch\", 1]\n",
            2,
            "hidden must be a list such as [\"wsl:Arch\"], not [\"wsl:Arch\", 1]. Using [].",
        ),
        (
            "terminal = 3\n",
            1,
            "terminal must be a section, not 3. Its settings stay as they were.",
        ),
        (long.as_str(), 2, cut.as_str()),
    ] {
        let (config, problems) = read_over(&Config::default(), text);
        assert_eq!(problems, [format!("config.toml, line {line}: {shown}")], "{text}");
        assert_eq!(config, Config::default(), "{text}");
    }
}

/// AC-CONFIG-02: two wrong values fall back alone, to the values before; every other key of the file applies.
#[test]
fn wrong_values_fall_back_alone_to_the_values_before() {
    let before =
        good("[terminal]\nfont_size = 15\nscrollback_lines = 7\n[log]\nlevel = \"debug\"\n[shell]\nunix = \"/a\"\n");
    let text =
        "[terminal]\nfont_size = \"big\"\nscrollback_lines = 9\n[log]\nlevel = \"loud\"\n[notify]\nshow = \"off\"\n";
    let (config, problems) = read_over(&before, text);
    assert_eq!(problems.len(), 2, "{problems:?}");
    assert!(problems[0].ends_with("Using 15."), "{problems:?}");
    assert!(problems[1].ends_with("Using \"debug\"."), "{problems:?}");
    let want =
        good("[terminal]\nfont_size = 15\nscrollback_lines = 9\n[log]\nlevel = \"debug\"\n[notify]\nshow = \"off\"\n");
    assert_eq!(config, want, "what the file no longer sets is the default again");

    let (config, _) = read_over(&before, "terminal = 3\n");
    assert_eq!(config.terminal, before.terminal);
    assert_eq!(config.shell, Config::default().shell);
}

/// A shortcut that is none, that D29 does not allow or that two actions want.
#[test]
fn bad_and_clashing_shortcuts() {
    let before = good("[keys]\n\"tab.close\" = \"Ctrl+Shift+Y\"\n");
    for (line, shown, chord) in [
        (
            "\"tab.close\" = \"Ctrl+Hyper+J\"",
            "\"Ctrl+Hyper+J\" is not a shortcut for \"tab.close\". Using Ctrl+Shift+Y.",
            Some("Ctrl+Shift+Y"),
        ),
        (
            "\"tab.new\" = \"Alt+1\"",
            "Alt+1 cannot be the shortcut for \"tab.new\": only Ctrl+Shift with a key, Ctrl+Tab, F11 and the zoom keys can. \
             Using Ctrl+Shift+T.",
            None,
        ),
        (
            "\"tab.new\" = 3",
            "\"tab.new\" must be a shortcut such as \"Ctrl+Shift+Y\", not 3. Using Ctrl+Shift+T.",
            None,
        ),
        (
            "\"config.open\" = \"F5\"",
            "F5 cannot be the shortcut for \"config.open\": only Ctrl+Shift with a key, Ctrl+Tab, F11 and the zoom keys can. \
             It is ignored.",
            None,
        ),
        (
            "tab.new = \"Ctrl+Shift+Y\"",
            "an action needs quotes, such as \"tab.new\". It is ignored.",
            None,
        ),
        (
            "\"tab.nwe\" = \"Ctrl+Shift+Y\"",
            "there is no action \"tab.nwe\". It is ignored.",
            Some("Ctrl+Shift+Y"),
        ),
        (
            "\"tab.new\" = \"Ctrl+Shift+W\"",
            "Ctrl+Shift+W is wanted by both \"tab.new\" and \"tab.close\". \"tab.new\" has it.",
            Some("Ctrl+Shift+W"),
        ),
    ] {
        let (config, problems) = read_over(&before, &format!("[keys]\n{line}\n"));
        assert_eq!(problems, [format!("config.toml, line 2: {shown}")]);
        assert_eq!(config.keys.values().next().map(String::as_str), chord, "{line}");
    }
    // Two of the user's own: the line named is the one without effect.
    let both = "[keys]\n\"tab.close\" = \"Ctrl+Shift+Y\"\n\"tab.new\" = \"Ctrl+Shift+Y\"\n";
    let (_, problems) = read_over(&before, both);
    assert_eq!(
        problems,
        ["config.toml, line 3: Ctrl+Shift+Y is wanted by both \"tab.close\" and \"tab.new\". \"tab.close\" has it."]
    );
    // Freed first, the default's chord is no clash; unbinding is no problem.
    good("[keys]\n\"tab.new\" = \"Ctrl+Shift+W\"\n\"tab.close\" = \"none\"\n");
}

/// The keys a file sets and the key each problem is about, by dotted path.
#[test]
fn set_keys_and_problems_carry_their_path() {
    let text = "\u{feff}[usage.claude]\r\npoll = false\r\n[terminal]\r\nfont_size = \"x\"\r\nwhat = 1\r\n[keys]\r\n\"tab.new\" = \"none\"\r\n\"tab.close\" = \"F5\"\r\n";
    let read = check(text, &Config::default(), ACTIONS).expect("a byte order mark is no error");
    let set: Vec<&str> = read.set.iter().map(String::as_str).collect();
    assert_eq!(
        set,
        [
            "keys.tab.close",
            "keys.tab.new",
            "terminal.font_size",
            "usage.claude.poll"
        ]
    );
    let about: Vec<_> = read.problems.iter().map(|p| (p.line, p.key.as_deref())).collect();
    assert_eq!(
        about,
        [
            (Some(4), Some("terminal.font_size")),
            (Some(5), None),
            (Some(8), Some("keys.tab.close"))
        ]
    );
}

#[test]
fn a_file_that_does_not_parse_names_the_line() {
    for (text, line, what) in [
        ("[ui]\n[terminal\n", 2, "unclosed table"),
        (
            "[ui]\nreduce_motion = true\nreduce_motion = false\n",
            3,
            "duplicate key",
        ),
        ("[ui]\n\nreduce_motion = \n", 3, "value"),
    ] {
        let why = check(text, &Config::default(), ACTIONS).expect_err(text);
        assert_eq!(why.line, Some(line), "{text}");
        assert!(why.what.contains(what) && !why.what.contains('\n'), "{why:?}");
    }
}

fn problem(line: usize, what: &str) -> Problem {
    Problem {
        line: Some(line),
        key: None,
        what: what.into(),
        instead: "It is ignored".into(),
    }
}

/// AC-CONFIG-01: the banner names the first problem and how many more there are; dismissed, it returns only for a
/// different one, and for the same one after it was fixed in between.
#[test]
fn the_notice_shows_the_first_problem_until_dismissed() {
    let (a, b, c) = (problem(1, "a"), problem(2, "b"), problem(3, "c"));
    let mut notice = Notice::default();
    let text = |notice: &Notice, problems: &[Problem]| notice.text(problems);
    assert_eq!(text(&notice, &[]), None);
    assert_eq!(
        text(&notice, std::slice::from_ref(&a)).as_deref(),
        Some("config.toml, line 1: a. It is ignored.")
    );
    let both = [a, b];
    assert_eq!(
        text(&notice, &[both.as_slice(), std::slice::from_ref(&c)].concat()).as_deref(),
        Some("config.toml, line 1: a. It is ignored. And 2 more.")
    );
    notice.dismiss(&both);
    assert_eq!(text(&notice, &both), None);
    // The same mistake after a line was added above it, and one of the two fixed.
    let moved = [problem(9, "b")];
    notice.read_again(&moved);
    assert_eq!(text(&notice, &moved), None);
    // A different one shows, without the dismissed one.
    let new = [problem(9, "b"), c];
    notice.read_again(&new);
    assert_eq!(
        text(&notice, &new).as_deref(),
        Some("config.toml, line 3: c. It is ignored.")
    );
    // `a` was fixed meanwhile and is back.
    notice.read_again(&both);
    assert_eq!(
        text(&notice, &both).as_deref(),
        Some("config.toml, line 1: a. It is ignored.")
    );
}

/// AC-NOTIF-07: alpha 7 had `os_toasts`. Who switched them off there stays without, unless the file says who shows them, and
/// nobody is told of the old key; a value it never had is a mistake as any.
#[test]
fn the_switch_of_alpha_7_goes_on_deciding() {
    for (text, show, set) in [
        ("os_toasts = false", Show::Off, true),
        ("os_toasts = true", Show::Zookeepr, false),
        ("os_toasts = false\nshow = \"sound\"", Show::Sound, true),
        ("show = \"system\"\nos_toasts = false", Show::System, true),
    ] {
        let read = check(&format!("[notify]\n{text}\n"), &Config::default(), &[]).expect("parses");
        assert_eq!(read.config.notify.show, show, "{text}");
        assert_eq!(read.problems, [], "{text}");
        assert_eq!(read.set.contains("notify.show"), set, "{text}");
    }
    let (config, problems) = read_over(&Config::default(), "[notify]\nos_toasts = 1\nshow = \"loud\"\n");
    assert_eq!(config, Config::default());
    assert_eq!(
        problems,
        [
            "config.toml, line 2: there is no setting os_toasts in [notify]. It is ignored.",
            "config.toml, line 3: show must be \"zookeepr\", \"system\", \"sound\" or \"off\", not \"loud\". Using \"zookeepr\".",
        ]
    );
}
