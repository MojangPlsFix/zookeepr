//! `zookeepr app-update check|fetch` (D55; AC-PKG-30, AC-PKG-31) against a stand-in for GitHub: what it finds, what it
//! sends, and that a bad download leaves nothing behind.
#![cfg(any(target_os = "linux", windows))]

use std::path::PathBuf;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use zookeepr_proto::release::MARK;
use zookeepr_testkit::Instance;
use zookeepr_testkit::release_server::{ReleaseServer, URL_VAR};

const RUNNING: &str = env!("CARGO_PKG_VERSION");
const NEXT: &str = "99.0.0-alpha.1";

/// `zookeepr update <args>` looking at `url`: its exit code, stdout and stderr.
fn update(inst: &Instance, url: Option<&str>, args: &[&str]) -> (i32, String, String) {
    let mut cmd = inst.command(inst.zookeepr());
    cmd.arg("app-update").args(args);
    if let Some(url) = url {
        cmd.env(URL_VAR, url);
    }
    let out = cmd.output().expect("zookeepr update runs");
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    (
        out.status.code().expect("an exit code"),
        text(&out.stdout),
        text(&out.stderr),
    )
}

/// The app of alpha 5 is still open and the program beside it is this one already: `update fetch` downloads, and
/// `update check`, which a user has too, answers it as alpha 5 did. Delete after alpha 7.
#[cfg(target_os = "linux")]
#[test]
fn an_open_app_of_alpha_5_finds_and_downloads_the_release() {
    let inst = Instance::builder().build();
    let server = ReleaseServer::start();
    server.list(&json!([{"tag_name": format!("v{NEXT}"), "body": "### In short\n\n- Faster.\n"}]));
    // Its process, whose file an install took away.
    let app = inst.home().root().join("zookeepr-app");
    std::fs::copy("/bin/sh", &app).expect("a stand-in");
    let from_app = |args: &str| {
        let mut cmd = inst.command(&app);
        let script = format!("rm -f \"$0\"; \"$1\" update {args}; exit $?");
        cmd.args(["-c", &script]).arg(&app).arg(inst.zookeepr());
        let out = cmd.env(URL_VAR, server.url()).output().expect("it runs");
        std::fs::copy("/bin/sh", &app).expect("a stand-in");
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };
    let (code, out, err) = from_app("check");
    assert_eq!((code, err.as_str()), (Some(0), ""), "{out}");
    let answer: Value = serde_json::from_str(&out).expect("the answer is JSON");
    assert_eq!(answer["newer"], json!({"version": NEXT, "in_short": ["Faster."]}));

    let dir = inst.home().root().join("update");
    let (code, _, err) = from_app(&format!("fetch {NEXT} '{}'", dir.display()));
    assert_eq!(code, Some(1), "the server has no files: {err}");
    assert!(!err.contains("--help") && err.contains("SHA256SUMS"), "{err}");

    // A user's is asked of the app.
    let mut cmd = inst.command(inst.zookeepr());
    let out = cmd
        .args(["update", "check"])
        .env(URL_VAR, server.url())
        .output()
        .expect("it runs");
    let told: Value = serde_json::from_slice(&out.stdout).expect("an envelope");
    assert_eq!(told["error"]["code"], "not_available", "{told}");
}

fn check(inst: &Instance, server: &ReleaseServer) -> Value {
    let (code, out, err) = update(inst, Some(&server.url()), &["check"]);
    assert_eq!((code, err.as_str()), (0, ""), "{out}");
    let printed: Value = serde_json::from_str(&out).expect("the answer is JSON");
    printed["listed"].clone()
}

/// The paths asked for so far, each of whose requests says nothing about the user.
fn asked(server: &ReleaseServer) -> Vec<String> {
    let requests = server.requests();
    let paths = requests.iter().map(|request| {
        let mut lines = request.lines().filter(|line| !line.is_empty());
        let path = lines
            .next()
            .and_then(|line| line.strip_prefix("GET ")?.strip_suffix(" HTTP/1.1"));
        for line in lines {
            let (name, value) = line.split_once(':').expect("a header");
            match name.to_ascii_lowercase().as_str() {
                "host" | "accept" | "accept-encoding" => {}
                "user-agent" => assert_eq!(value.trim(), format!("zookeepr/{RUNNING}")),
                _ => panic!("the check sends {line:?}"),
            }
        }
        path.expect("a GET").to_owned()
    });
    paths.collect()
}

const LIST: &str = "/releases?per_page=20";
const LATEST: &str = "/releases/latest";

/// AC-PKG-30: newer, same and older releases, and no trace of the user in the request.
#[test]
fn the_check_finds_a_newer_release_and_says_nothing_about_the_user() {
    let inst = Instance::builder().build();
    let server = ReleaseServer::start();
    server.list(&json!([
        {"tag_name": format!("v{NEXT}"), "body": "### In short\n\n- Faster.\n"},
        {"tag_name": format!("v{RUNNING}"), "body": "### In short\n\n- This one.\n"},
    ]));
    let answer = check(&inst, &server);
    assert_eq!(answer["newer"], json!({"version": NEXT, "in_short": ["Faster."]}));
    assert_eq!(answer["running"]["in_short"], json!(["This one."]));
    for tag in [RUNNING, "0.0.1"] {
        server.list(&json!([{"tag_name": format!("v{tag}")}]));
        assert_eq!(check(&inst, &server)["newer"], Value::Null, "{tag}");
    }
    assert_eq!(asked(&server), [LIST; 3]);
}

/// AC-PKG-30: an app that knows the latest release asks one page that is no part of GitHub's API; the list only when
/// that is another one, or says nothing.
#[test]
fn a_check_reads_the_list_only_for_another_release() {
    let inst = Instance::builder().build();
    let server = ReleaseServer::start();
    server.list(&json!([{"tag_name": format!("v{NEXT}")}]));
    let known = |known: &str| {
        let before = asked(&server).len();
        let (code, out, err) = update(&inst, Some(&server.url()), &["check", known]);
        assert_eq!((code, err.as_str()), (0, ""), "{out}");
        let printed: Value = serde_json::from_str(&out).expect("the answer is JSON");
        (printed, asked(&server).split_off(before))
    };
    server.latest(NEXT);
    assert_eq!(known(NEXT), (json!("unchanged"), vec![LATEST.to_owned()]));
    let (printed, paths) = known(RUNNING);
    assert_eq!(printed["listed"]["newer"]["version"], NEXT);
    assert_eq!(paths, [LATEST, LIST]);
    // A repository without a release leads to its empty list; a server of the user's may have no such page.
    server.answer_with(LATEST, 302, &[("location", &format!("{}/releases", server.url()))], "");
    assert_eq!(known(NEXT).1, [LATEST, LIST]);
    server.answer(LATEST, 404, "");
    assert_eq!(known(NEXT).1, [LATEST, LIST]);
}

#[test]
fn a_check_that_fails_says_why() {
    let inst = Instance::builder().build();
    let server = ReleaseServer::start();
    let gone = {
        let gone = ReleaseServer::start();
        gone.url()
    };
    let failed = |url: &str, reason: &str, why: Value| {
        let (code, out, err) = update(&inst, Some(url), &["check", RUNNING]);
        assert_eq!(code, 1, "{err}");
        assert_eq!(
            serde_json::from_str::<Value>(&out).expect("the kind is JSON"),
            why,
            "{err}"
        );
        assert!(err.contains(reason) && err.lines().count() == 1, "{err}");
    };
    failed(&server.url(), "404", json!("unusable"));
    server.answer("/releases", 200, "<html>not a list</html>");
    failed(&server.url(), "unreadable", json!("unusable"));
    failed(&gone, "cannot reach 127.0.0.1", json!("unreachable"));
    // Refused by the list, then by the page before it, after which the list is not asked.
    let spent = [("x-ratelimit-remaining", "0"), ("x-ratelimit-reset", "4102444800")];
    server.answer_with("/releases", 403, &spent, "");
    failed(&server.url(), "403", json!({"refused": {"wait_s": 86_400}}));
    server.answer_with(LATEST, 429, &[("retry-after", "1800")], "");
    let before = asked(&server).len();
    failed(&server.url(), "429", json!({"refused": {"wait_s": 1800}}));
    assert_eq!(asked(&server)[before..], [LATEST]);
    // An instance with its own home asks nobody without a configured server.
    let (code, out, err) = update(&inst, None, &["check"]);
    assert_eq!((code, out.trim()), (1, "\"local\""));
    assert!(err.contains("does not look for updates"), "{err}");
}

const FILES: [&str; 2] = if cfg!(windows) {
    ["install.ps1", "zookeepr-99.0.0-alpha.1-windows-x86_64.zip"]
} else {
    ["install.sh", "zookeepr-99.0.0-alpha.1-linux-x86_64.tar.gz"]
};

/// Serves release [`NEXT`] with correct checksums.
fn publish(server: &ReleaseServer) {
    let mut sums = String::new();
    for file in FILES {
        let body = file.repeat(10_000);
        let hash: String = Sha256::digest(body.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        sums.push_str(&format!("{hash}  {file}\n"));
        server.file(NEXT, file, body);
    }
    server.file(NEXT, "SHA256SUMS", sums);
}

/// AC-PKG-31: only a whole release whose files have the listed checksums is left for the installer.
#[test]
fn a_download_is_whole_and_checked_or_gone() {
    let inst = Instance::builder().build();
    let server = ReleaseServer::start();
    let dir: PathBuf = inst.path("up/date");
    let fetch = || {
        let (code, _, err) = update(
            &inst,
            Some(&server.url()),
            &["fetch", NEXT, dir.to_str().expect("UTF-8")],
        );
        (code, err)
    };
    publish(&server);
    assert_eq!(fetch(), (0, String::new()));
    for file in FILES {
        assert_eq!(
            std::fs::read_to_string(dir.join(file)).expect(file),
            file.repeat(10_000)
        );
    }
    assert!(dir.join("SHA256SUMS").is_file());
    assert!(dir.join(MARK).is_file(), "the app would not know the folder as its own");

    // A folder that is there already is somebody's: nothing in it is replaced or deleted.
    std::fs::write(dir.join("SHA256SUMS"), "mine").expect("write");
    let (code, err) = fetch();
    assert!(code == 1 && err.contains("cannot create"), "{err}");
    assert_eq!(std::fs::read_to_string(dir.join("SHA256SUMS")).expect("kept"), "mine");
    std::fs::remove_dir_all(&dir).expect("remove");

    let refused = |reason: &str| {
        let (code, err) = fetch();
        assert_eq!(code, 1);
        assert!(err.contains(reason), "{reason:?}: {err}");
        assert!(!dir.exists(), "{reason}: something was left");
    };
    for file in FILES {
        publish(&server);
        server.file(NEXT, file, "something else");
        refused("damaged");
        publish(&server);
        server.cut_short(NEXT, file);
        refused(&format!("the download of {file} stopped"));
        publish(&server);
        server.answer(&format!("/download/v{NEXT}/{file}"), 503, "");
        refused("503");
    }
    publish(&server);
    server.file(NEXT, "SHA256SUMS", "");
    refused("no checksum");
    // A version is part of a path and an address.
    let (code, _, err) = update(
        &inst,
        Some(&server.url()),
        &["fetch", "../../x", dir.to_str().expect("UTF-8")],
    );
    assert!(code == 1 && err.contains("is no version"), "{err}");
}
