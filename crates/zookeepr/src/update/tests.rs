//! Which release is offered, its "In short", and the checksum check (AC-PKG-30, AC-PKG-31).

use serde_json::json;

use super::*;

fn version(text: &str) -> Version {
    Version::parse(text).unwrap()
}

fn newer(list: &Value, running: &str) -> Option<String> {
    let answer = answer(list.to_string().as_bytes(), &version(running)).unwrap();
    answer.newer.map(|release| release.version.to_string())
}

#[test]
fn the_newest_release_this_build_may_get_is_offered() {
    let list = json!([
        {"tag_name": "v0.2.0-alpha.1", "prerelease": false},
        {"tag_name": "v0.1.1"},
        {"tag_name": "v0.1.2", "draft": true},
        {"tag_name": "v0.1.3", "prerelease": true},
        {"tag_name": "nightly"},
        {"name": "no tag"},
        "no release",
        {"tag_name": "v0.1.0", "body": null},
    ]);
    // A pre-release takes the newest of all; a finished version never a pre-release, however it is marked.
    assert_eq!(newer(&list, "0.1.0-alpha.3").as_deref(), Some("0.2.0-alpha.1"));
    assert_eq!(newer(&list, "0.1.0").as_deref(), Some("0.1.1"));
    for running in ["0.1.1", "0.2.0-alpha.1", "0.2.0-alpha.2", "1.0.0"] {
        assert_eq!(newer(&list, running), None, "{running}");
    }
    assert_eq!(newer(&json!([]), "0.1.0"), None);
}

#[test]
fn the_running_release_is_found_with_its_points() {
    let list = json!([
        {"tag_name": "v0.1.0-alpha.4", "body": "### In short\n\n- Four.\n"},
        {"tag_name": "v0.1.0-alpha.3", "body": "### In short\r\n\r\n- Three.\r\n\r\n### New\r\n\r\n- more\r\n"},
    ]);
    let answer = answer(list.to_string().as_bytes(), &version("0.1.0-alpha.3")).unwrap();
    assert_eq!(answer.running.unwrap().in_short, ["Three."]);
    assert_eq!(answer.newer.unwrap().in_short, ["Four."]);
}

#[test]
fn the_latest_release_is_read_from_where_its_page_leads() {
    let page = "https://github.com/MojangPlsFix/zookeepr/releases";
    assert_eq!(latest_url(&Source::GitHub), format!("{page}/latest"));
    let tag = format!("{page}/tag/v0.1.0-alpha.7");
    assert_eq!(latest_of(&tag), Some(version("0.1.0-alpha.7")));
    for location in [
        page,
        "",
        &format!("{page}/tag/nightly"),
        &format!("{tag}/x"),
        &format!("{tag}?x"),
    ] {
        assert_eq!(latest_of(location), None, "{location:?}");
    }
}

/// AC-PKG-30: a refusal lasts as long as it says, by either way GitHub says it.
#[test]
fn a_refusal_says_how_long_it_lasts() {
    const NOW: i64 = 1_800_000_000_500;
    let limits = |retry_after, remaining, reset| Limits {
        retry_after,
        remaining,
        reset,
    };
    let none = limits(None, None, None);
    let reset = limits(None, Some("0"), Some("1800000600"));
    for (status, limits, wait) in [
        (429, limits(Some("90"), None, None), Some(90)),
        (403, limits(Some("90"), Some("0"), Some("1800000600")), Some(90)),
        (429, reset, Some(601)),
        (403, reset, Some(601)),
        (403, limits(None, Some("0"), Some("1799999999")), Some(0)),
        (403, limits(None, Some("0"), Some("9999999999")), Some(86_400)),
        // Not used up, so the 403 is about something else.
        (403, limits(None, Some("12"), Some("1800000600")), None),
        (403, limits(None, Some("0"), Some("soon")), None),
        (403, none, None),
        (429, none, Some(60)),
        (200, reset, None),
        (503, limits(Some("90"), None, None), None),
    ] {
        assert_eq!(refusal(status, limits, NOW), wait, "{status} {limits:?}");
    }
}

#[test]
fn a_body_that_is_no_list_is_an_error() {
    for body in [
        "",
        "<html>",
        r#"{"message":"rate limited"}"#,
        r#"[{"tag_name":"v9.9.9"}"#,
    ] {
        assert!(answer(body.as_bytes(), &version("0.1.0")).is_err(), "{body}");
    }
}

#[test]
fn in_short_is_plain_text_of_its_own_section_only() {
    let notes = "Intro\n- not this\n### In short\n\n- Runs **Claude** and `codex`, see [the docs](https://x.y/a).\n\
                 - Wrapped\n  over two lines.\n* A star [bracket.\nno point\n- \u{202e}hid\u{200b}den\u{7}\n- \u{200b}\n\n\
                 ### Details\n- nor this\n";
    assert_eq!(
        in_short(notes),
        [
            "Runs Claude and codex, see the docs.",
            "Wrapped over two lines.",
            "A star [bracket.",
            "hidden",
        ]
    );
    assert!(in_short("### New\n- a\n").is_empty());
    let many = format!("### In short\n{}", "- p\n".repeat(POINTS + 1));
    assert_eq!(in_short(&many).len(), POINTS);
    let fits = "x".repeat(POINT_CHARS);
    assert_eq!(
        in_short(&format!("### In short\n- {fits}")),
        std::slice::from_ref(&fits)
    );
    assert_eq!(in_short(&format!("### In short\n- {fits}x")), [format!("{fits}…")]);
}

#[test]
fn a_file_passes_only_with_the_hash_listed_for_its_name() {
    let (a, b) = ("a".repeat(64), "B".repeat(64));
    let sums = format!("{a}  install.sh\n{b} *zookeepr-0.1.0-linux-x86_64.tar.gz\r\nshort  bad.sh\n");
    assert_eq!(verify(&sums, "install.sh", &a), Ok(()));
    assert_eq!(
        verify(&sums, "zookeepr-0.1.0-linux-x86_64.tar.gz", &b.to_lowercase()),
        Ok(())
    );
    assert!(
        verify(&sums, "install.sh", &b.to_lowercase())
            .unwrap_err()
            .contains("damaged")
    );
    for unlisted in ["install.ps1", "bad.sh", "nstall.sh", ""] {
        assert!(
            verify(&sums, unlisted, &a).unwrap_err().contains("no checksum"),
            "{unlisted}"
        );
    }
    let not_hex = format!("{}  x\n", "g".repeat(64));
    assert_eq!(listed_hash(&not_hex, "x"), None);
}

/// The names and addresses are those `just dist` and the release workflow publish (AC-PKG-05, AC-PKG-06).
#[test]
fn files_and_addresses_are_those_of_a_release() {
    let v = version("0.1.0-alpha.4");
    assert_eq!(
        files(false, &v),
        ["install.sh", "zookeepr-0.1.0-alpha.4-linux-x86_64.tar.gz"]
    );
    assert_eq!(
        files(true, &v),
        ["install.ps1", "zookeepr-0.1.0-alpha.4-windows-x86_64.zip"]
    );
    assert_eq!(
        list_url(&Source::GitHub),
        "https://api.github.com/repos/MojangPlsFix/zookeepr/releases?per_page=20"
    );
    assert_eq!(
        file_url(&Source::GitHub, &v, SUMS),
        "https://github.com/MojangPlsFix/zookeepr/releases/download/v0.1.0-alpha.4/SHA256SUMS"
    );
    let server = Source::Server("http://127.0.0.1:1".into());
    assert_eq!(list_url(&server), "http://127.0.0.1:1/releases?per_page=20");
    assert_eq!(
        file_url(&server, &v, "install.sh"),
        "http://127.0.0.1:1/download/v0.1.0-alpha.4/install.sh"
    );
}
