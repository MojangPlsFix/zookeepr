use super::*;

const NOW: u64 = 1_800_000_000_000;
const MIN: u64 = 60_000;

fn error(message: &str, last_ms: u64) -> KeptError {
    KeptError {
        message: message.into(),
        crash: false,
        place: String::new(),
        count: 1,
        first_ms: last_ms,
        last_ms,
        build: "0.1.0".into(),
        system: "Linux (x86_64)".into(),
        shown: false,
    }
}

fn file(errors: Vec<KeptError>, seen: &[(&str, u64)]) -> ErrorsFile {
    ErrorsFile {
        errors,
        seen: seen.iter().map(|&(id, at)| (id.to_owned(), at)).collect(),
        ..ErrorsFile::default()
    }
}

/// AC-ERR-05: the count is of what happened in the background and was not seen; looking takes it away, the same error
/// again brings it back.
#[test]
fn the_count_is_of_unseen_background_errors() {
    let mut kept = Kept::default();
    assert_eq!((kept.unseen(), kept.see()), (0, None));
    let told = KeptError {
        shown: true,
        ..error("told", 30)
    };
    kept.set_app(file(vec![error("old", 10), error("new", 20), told], &[(APP, 10)]));
    kept.set_env("wsl:Work", "WSL · Work", vec![error("core", 5)]);
    kept.set_env("native", "Linux", Vec::new());
    assert_eq!(kept.unseen(), 2, "`new` and `core`");

    let seen = kept.see().expect("something to store");
    assert_eq!(
        seen.into_iter().collect::<Vec<_>>(),
        [(APP.into(), 30), ("wsl:Work".into(), 5)]
    );
    assert_eq!((kept.unseen(), kept.see()), (0, None));

    // The file is read again with what was stored.
    kept.set_app(file(vec![error("new", 31)], &[(APP, 30), ("wsl:Work", 5)]));
    assert_eq!(kept.unseen(), 1);
    kept.set_env("wsl:Work", "WSL · Work", vec![error("core", 6)]);
    assert_eq!(kept.unseen(), 2);
    kept.clear();
    assert_eq!((kept.unseen(), kept.rows(NOW).len(), kept.app().len()), (0, 0, 0));
    // Nothing listed: what was seen stays seen.
    assert_eq!(kept.see(), None);
}

/// AC-ERR-06: a row says what, whose, how often, when, and which build and system.
#[test]
fn a_row_says_it_all() {
    let mut kept = Kept::default();
    let often = KeptError {
        count: 3,
        ..error("cannot write", NOW - 5 * MIN)
    };
    kept.set_env(
        "wsl:Work",
        "WSL · Work",
        vec![error("older", NOW - 60 * MIN), often.clone()],
    );
    let crash = KeptError {
        crash: true,
        ..error("it ended", NOW - 1)
    };
    kept.set_app(file(vec![crash.clone()], &[]));
    assert_eq!(kept.app(), std::slice::from_ref(&crash));
    let rows = kept.rows(NOW);
    let details: Vec<_> = rows
        .iter()
        .map(|row| (row.message.as_str(), row.detail.as_str()))
        .collect();
    assert_eq!(
        details,
        [
            ("it ended", "App · just now · 0.1.0 · Linux (x86_64)"),
            (
                "cannot write",
                "Core · WSL · Work · 3 times, last 5m ago · 0.1.0 · Linux (x86_64)"
            ),
            ("older", "Core · WSL · Work · 1h ago · 0.1.0 · Linux (x86_64)"),
        ]
    );
    assert!(rows[0].crash && !rows[1].crash);
    assert_eq!(rows[0].report, issue_url("app", &crash));
    // A distro's name is the user's: the report does not carry it.
    assert_eq!(rows[1].report, issue_url("core", &often));
    assert!(!rows[1].report.contains("Work"));
}

fn page(count: usize) -> Page {
    let mut kept = Kept::default();
    kept.set_app(file(
        (0..count).map(|i| error(&format!("e{i}"), NOW - i as u64)).collect(),
        &[],
    ));
    Page::new(kept.rows(NOW))
}

#[test]
fn copy_matches_the_spec() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
    let spec: toml::Table =
        toml::from_str(&std::fs::read_to_string(path).expect("read ui-spec.toml")).expect("parse ui-spec.toml");
    let copy = |key: &str| spec["copy"][key].as_str().unwrap_or_default().to_owned();
    for (key, ours) in [
        ("errors_title", TITLE),
        ("errors_about", ABOUT),
        ("errors_none", NONE),
        ("errors_report", REPORT),
        ("errors_clear", CLEAR),
        ("errors_logs", LOGS),
        ("tooltip_errors_one", &count_tooltip(1)),
    ] {
        assert_eq!(copy(key), ours, "copy.{key}");
    }
    assert_eq!(copy("tooltip_errors").replace("{count}", "12"), count_tooltip(12));
}

/// AC-ERR-06: every button is reached and used with the keyboard.
#[test]
fn the_keyboard_walks_every_button() {
    let mut page = page(2);
    let mut walked = vec![page.focused()];
    for _ in 0..4 {
        assert_eq!(page.key(PageKey::Next), None);
        walked.push(page.focused());
    }
    assert_eq!(
        walked,
        [
            Stop::Report(0),
            Stop::Report(1),
            Stop::Clear,
            Stop::Logs,
            Stop::Report(0)
        ]
    );
    assert_eq!(page.key(PageKey::Prev), None);
    assert_eq!(page.focused(), Stop::Logs);
    assert_eq!(page.key(PageKey::Activate), Some(Command::Logs));
    page.key(PageKey::Prev);
    assert_eq!(page.key(PageKey::Activate), Some(Command::Clear));
    let report = page.rows()[1].report.clone();
    assert_eq!(page.activate(Stop::Report(1)), Some(Command::Report(report)));
    assert_eq!(page.focused(), Stop::Report(1), "a click takes the focus");
    assert_eq!(page.activate(Stop::Report(2)), None);
    assert_eq!(page.key(PageKey::Close), Some(Command::Close));
    assert_eq!(
        [Stop::Report(4), Stop::Clear, Stop::Logs].map(Stop::id),
        ["errors.report:4", "errors.clear", "errors.logs"]
    );
}

#[test]
fn the_focus_survives_a_change_of_the_list() {
    let mut open = page(3);
    open.activate(Stop::Report(2));
    open.set_rows(page(2).rows().to_vec());
    assert_eq!(open.focused(), Stop::Report(1));
    open.set_rows(page(3).rows().to_vec());
    assert_eq!(open.focused(), Stop::Report(1));
    open.set_rows(Vec::new());
    assert_eq!((open.focused(), open.stops()), (Stop::Logs, vec![Stop::Logs]));
    open.set_rows(page(1).rows().to_vec());
    assert_eq!(open.focused(), Stop::Logs);
    open.activate(Stop::Clear);
    open.set_rows(page(2).rows().to_vec());
    assert_eq!(open.focused(), Stop::Clear);
    assert_eq!(page(0).focused(), Stop::Logs);
}

#[test]
fn the_count_has_a_name() {
    assert_eq!(count_tooltip(1), "1 new error");
    assert_eq!(count_tooltip(12), "12 new errors");
}
