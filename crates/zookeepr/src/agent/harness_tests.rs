//! Unit tests of the harness table (AC-AGENT-20, AC-AGENT-28, AC-RESUME-02): what holds for every entry, and what the
//! tests of each one, in its own file, share. A test here names none, so that an entry goes with its file alone.

use super::*;

pub(super) const U: &str = "550e8400-e29b-41d4-a716-446655440000";

/// A start with its options, and the arguments behind the program.
pub(super) type Case<'a> = (Start<'a>, &'a Options<'a>, &'a [&'a str]);

pub(super) fn s(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

pub(super) fn new(session: Option<&'static str>, prompt: Option<&'static str>) -> Start<'static> {
    Start::New { session, prompt }
}

/// The options of a hand-typed `harness` that come back, where the folders `/a`, `../b` and `/c` are there.
pub(super) fn kept(harness: Harness, args: &[&str]) -> Vec<String> {
    let folders = |value: &str| matches!(value, "/a" | "../b" | "/c");
    crate::agent::options::keep(harness, &s(args), &folders)
}

/// A program's file as npm installs it.
pub(super) const NPM_FILE: &str = "/home/u/.npm-global/lib/node_modules/@x/y/cli.js";

/// Where `harness`, installed as `file` with the version `installed`, looks for its newest one.
pub(super) fn source(
    harness: Harness,
    file: &str,
    installed: &str,
    settings: Option<&str>,
) -> (String, Option<&'static str>) {
    let version = crate::agent::update::version::find(installed);
    let setup = Setup {
        file,
        version: version.as_ref(),
        settings,
    };
    let published = (harness.spec().updates.unwrap().source)(&setup);
    (published.url.to_owned(), published.field)
}

/// What `harness`'s composer shows at every step of a recorded case (`user_line` plays them): it is empty only without
/// text of the user's.
pub(super) fn plays(harness: Harness, recording: &str) {
    use zookeepr_testkit::composer::Recording;

    use crate::term::look::{Around, Look};
    let composer = harness.spec().composer.unwrap();
    let recording = Recording::parse(recording).unwrap();
    for (n, case) in recording.cases.iter().enumerate() {
        for step in 0..=case.steps.len() {
            let mut vt = zookeepr_vt::Terminal::new(recording.cols, recording.rows, zookeepr_vt::Hooks::new()).unwrap();
            vt.write(&recording.paint(n, step));
            let look = composer(&Around::of(&vt).unwrap());
            let what = format!("{}, {}, step {step}: {look:?}", recording.version, case.name);
            assert_eq!(look == Look::Empty, recording.is_empty(n, step), "{what}");
            if step == case.steps.len() {
                assert_eq!(look != Look::Empty, case.text, "{what}");
            }
        }
    }
}

/// The approved order and names of the new-tab chooser (`ui-spec [copy] harness_names`), the shell aside.
#[test]
fn the_table_has_the_approved_names_in_the_approved_order() {
    let spec = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/ui/ui-spec.toml");
    let spec: toml_edit::DocumentMut = std::fs::read_to_string(spec).unwrap().parse().unwrap();
    let approved = spec["copy"]["harness_names"].as_array().unwrap();
    let approved: Vec<&str> = approved.iter().skip(1).filter_map(|name| name.as_str()).collect();
    assert_eq!(supported().map(Harness::name).collect::<Vec<_>>(), approved);
}

#[test]
fn keys_and_reports_name_one_harness_each() {
    for h in supported() {
        assert_eq!(Harness::from_key(h.key()), Some(h));
        assert_eq!(h.program(), h.key());
        assert!(!h.app_ids().is_empty(), "{h:?}");
        for app in h.app_ids() {
            assert_eq!(Harness::from_app(app), Some(h), "{app}");
        }
    }
    for other in ["vim", "", "claude-code", "Codex"] {
        assert_eq!(Harness::from_key(other), None, "{other:?}");
    }
    for other in ["vim", "", "Codex"] {
        assert_eq!(Harness::from_app(other), None, "{other:?}");
    }
    // A program the table does not know is taken by its word, and names no session.
    assert!(reports_done(None) && reports_done(Some("vim")) && !captures_session("vim"));
}

/// The app names tabs from these, and offers what is [`available`].
#[test]
fn a_retired_harness_is_named_and_nothing_else() {
    let gone = Harness::Test.key();
    assert!(!supported().any(|h| h.key() == gone));
    assert_eq!((Harness::from_key(gone), Harness::from_app(gone)), (None, None));
    assert!(!available(|_| true).iter().any(|key| key == gone));
    assert!(retired().any(|mark| mark.key == gone));
    assert!(descriptors().iter().any(|d| d.key == gone && d.name == "Test Harness"));
    assert_eq!(no_longer(gone), "zookeepr no longer supports Test Harness");
    let refused = |key: &str| Harness::named(key).unwrap_err().message;
    assert_eq!(refused(gone), no_longer(gone));
    // One that only a newer release knows is called by its key.
    assert_eq!(no_longer("later"), "zookeepr no longer supports later");
    assert_eq!(refused("later"), "unknown harness later");
}

/// Two marks of one key would hide one's hook from a removal: an entry that comes back takes its row out of `gone.rs`.
#[test]
fn no_harness_has_two_marks() {
    let keys: Vec<&str> = marks().map(|mark| mark.key).collect();
    for (at, key) in keys.iter().enumerate() {
        assert!(!keys[at + 1..].contains(key), "{key}");
    }
}

#[test]
fn option_and_subcommand_like_prompts_stay_prompts() {
    let opts = Options::default();
    for prompt in ["--help", "--dangerously-skip-permissions", "resume", "-c", "--"] {
        for h in supported() {
            let argv = argv(h, new(Some(U), Some(prompt)), &opts);
            // Behind the end of options, or one word with the option that takes it.
            let behind = argv.ends_with(&s(&["--", prompt]));
            let word = argv.last().and_then(|last| last.strip_suffix(prompt));
            let joined = word.is_some_and(|option| option.starts_with("--") && option.ends_with('='));
            assert!(behind || joined, "{h:?}: {argv:?}");
        }
    }
}

#[test]
fn no_permission_bypass_flags() {
    const BANNED: [&str; 5] = [
        "--dangerously-skip-permissions",
        "--dangerously-bypass-approvals-and-sandbox",
        "--yolo",
        "--full-auto",
        "--permission-mode",
    ];
    for h in supported() {
        for no_daemon in [false, true] {
            let opts = Options {
                codex_no_daemon: no_daemon,
                ..Options::default()
            };
            let starts = [
                new(Some(U), Some("fix it")),
                new(Some(U), None),
                Start::Resume(U),
                Start::Continue,
            ];
            for start in starts {
                let argv = argv(h, start, &opts);
                assert!(!argv.iter().any(|a| BANNED.contains(&a.as_str())), "{argv:?}");
            }
        }
    }
}

#[test]
fn every_newest_version_is_read_over_https() {
    for h in supported().filter(|h| h.spec().updates.is_some()) {
        assert!(source(h, NPM_FILE, "1.0.0", None).0.starts_with("https://"), "{h:?}");
    }
}

#[test]
fn only_a_harness_with_a_statusline_gets_the_settings() {
    let opts = Options {
        settings: Some("{}"),
        ..Options::default()
    };
    for h in supported() {
        let given = argv(h, Start::Resume(U), &opts).contains(&"--settings".to_owned());
        assert_eq!(given, h.spec().statusline, "{h:?}");
    }
}

#[test]
fn uuid_v4_sets_version_and_variant_bits() {
    assert_eq!(uuid_v4([0; 16]), "00000000-0000-4000-8000-000000000000");
    assert_eq!(uuid_v4([0xff; 16]), "ffffffff-ffff-4fff-bfff-ffffffffffff");
    let bytes = [
        0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc, 0xde, 0xf0, 0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc, 0xde, 0xf0,
    ];
    assert_eq!(uuid_v4(bytes), "12345678-9abc-4ef0-9234-56789abcdef0");
}

#[test]
fn available_lists_found_harnesses_in_chooser_order() {
    let every: Vec<Harness> = supported().collect();
    let keys = |harnesses: &[Harness]| harnesses.iter().map(|h| h.key().to_owned()).collect::<Vec<_>>();
    assert_eq!(available(|h| h != every[1]), keys(&[&every[..1], &every[2..]].concat()));
    assert!(available(|_| false).is_empty());
}

/// What an agent runs without a question, as tried with the programs; what omp takes for a copied shell line is text.
#[test]
fn what_an_agent_runs_is_no_message() {
    let all = [
        Harness::Claude,
        Harness::Codex,
        Harness::Copilot,
        Harness::Pi,
        Harness::Omp,
        Harness::OpenCode,
    ];
    let run = |text: &str| all.map(|harness| harness.runs(text));
    assert_eq!(run("!ls"), [true, true, true, true, true, false]);
    for blank in ["\n", " ", "\t", "\u{a0}", "\u{3000}", "\u{feff}"] {
        let runs = run(&format!("{blank}!ls"));
        assert_eq!(runs, [false, false, true, true, true, false], "{blank:?}");
    }
    assert_eq!(run("\u{1}!ls"), [false, true, true, true, true, false]);
    assert_eq!(run("look !here"), [false; 6]);
    for python in [
        "$ print(1)",
        " $\tx = 1",
        "$$ print(1)",
        "$$ cargo test",
        "$ pythonic",
        "$ echo a>b",
    ] {
        assert_eq!(run(python), [false, false, false, false, true, false], "{python:?}");
    }
    for text in [
        "$HOME is empty",
        "$",
        "$ cargo test\nerror: no such command",
        "$ ./run.sh",
        "$ ~/x",
        "$ python3 x.py",
        "$ echo a | wc",
        "$ x 2>&1",
        "costs 5 $ each",
    ] {
        assert_eq!(run(text), [false; 6], "{text:?}");
    }
}
