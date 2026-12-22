//! E2E-35 · Update now (D55): the app as `install.sh` installed it finds a release on a stand-in for GitHub, refuses a
//! damaged download, then replaces itself while a terminal runs. The release holds the binaries under test with their
//! version raised in place, so what starts is a real app of another version and build.

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};
use zookeepr_testkit::app_driver::AppDriver;
use zookeepr_testkit::release_server::{ReleaseServer, URL_VAR};
use zookeepr_testkit::{Instance, Must, PATIENCE, eventually, procs, wait_for, zk_journey};

use super::app_steps::{connected, copy, new_shell_tab};

const BINARIES: [&str; 2] = ["zookeepr-app", "zookeepr"];

fn run(cmd: &mut Command) -> String {
    let out = cmd.output().must(format!("run {cmd:?}"));
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{cmd:?}: {said}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// The version `zookeepr` prints, without its build.
fn version_of(inst: &Instance, zookeepr: &Path) -> String {
    let printed = run(inst.command(zookeepr).arg("--version"));
    let version = printed.trim().trim_start_matches("zookeepr ");
    version.split('+').next().must("a version").to_owned()
}

/// A newer version as long as `version`: its last character raised (`9` becomes `a`, which semver puts after numbers).
fn raised(version: &str) -> String {
    let (rest, last) = version.split_at(version.len() - 1);
    let next = match last.as_bytes()[0] {
        b'9' => 'a',
        c => char::from(c + 1),
    };
    format!("{rest}{next}")
}

/// `bytes` with every `from` replaced by `to`, which is as long.
fn replaced(mut bytes: Vec<u8>, from: &str, to: &str) -> Vec<u8> {
    let (from, to) = (from.as_bytes(), to.as_bytes());
    let mut found = 0;
    let mut at = 0;
    while let Some(next) = bytes[at..].windows(from.len()).position(|w| w == from) {
        bytes[at + next..][..to.len()].copy_from_slice(to);
        at += next + to.len();
        found += 1;
    }
    assert!(found > 0, "the binary does not name its version");
    bytes
}

/// The unpacked release of the binaries under test, as `ci/dist.sh` lays it out, naming `to` where they name `from`.
fn release_tree(inst: &Instance, from: &str, to: &str) -> PathBuf {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let tree = inst.path(&format!("test/zookeepr-{to}-linux-x86_64"));
    for dir in ["bin", "share/applications", "share/icons"] {
        fs::create_dir_all(tree.join(dir)).must(dir);
    }
    for name in BINARIES {
        let file = tree.join("bin").join(name);
        // Without debug information, as a release is; without `strip`, only larger.
        let stripped = Command::new("strip")
            .arg("-o")
            .arg(&file)
            .arg(inst.path("install").join(name))
            .status();
        if !stripped.is_ok_and(|status| status.success()) {
            fs::copy(inst.path("install").join(name), &file).must(name);
        }
        if from != to {
            let bytes = replaced(fs::read(&file).must(name), from, to);
            fs::write(&file, bytes).must(name);
        }
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).must(name);
    }
    fs::copy(
        repo.join("dist/zookeepr.desktop"),
        tree.join("share/applications/zookeepr.desktop"),
    )
    .must("desktop file");
    run(Command::new("cp")
        .arg("-R")
        .arg(repo.join("assets/icons/hicolor"))
        .arg(tree.join("share/icons/")));
    fs::copy(repo.join("dist/install.sh"), tree.join("install.sh")).must("install.sh");
    tree
}

/// Publishes the release in `tree` as `version`, its notes with one point.
fn publish(server: &ReleaseServer, tree: &Path, version: &str) {
    let name = tree.file_name().must("a name").to_str().must("UTF-8").to_owned();
    let dir = tree.parent().must("a parent");
    let archive = format!("{name}.tar.gz");
    run(Command::new("tar")
        .current_dir(dir)
        .env("GZIP", "-1")
        .args(["-czf", &archive, &name]));
    fs::copy(tree.join("install.sh"), dir.join("install.sh")).must("install.sh");
    let sums = run(Command::new("sha256sum")
        .current_dir(dir)
        .args([&archive, "install.sh"]));
    server.file(version, "SHA256SUMS", sums);
    for file in [archive.as_str(), "install.sh"] {
        server.file(version, file, fs::read(dir.join(file)).must(file));
    }
    server.list(&json!([{"tag_name": format!("v{version}"), "body": "### In short\n\n- It flies.\n"}]));
}

fn update(state: &Value) -> &Value {
    &state["update"]
}

fn update_toasts(state: &Value) -> usize {
    let toasts = state["toasts"].as_array().must("toasts");
    toasts.iter().filter(|toast| toast["kind"] == "update").count()
}

zk_journey! {
    id = "E2E-35", milestone = "M5", platforms = "linux", tier = "fast",
    fn e2e_35_update_with_an_open_terminal(j) {
        let inst = j.instance(|b| b);
        let old = version_of(&inst, &inst.zookeepr());
        let new = raised(&old);
        let data = inst.path("test/share");
        let bin = data.join("zookeepr/bin");
        let server = ReleaseServer::start();
        let env = [(URL_VAR.to_owned(), server.url())];
        let new_tree = release_tree(&inst, &old, &new);
        let install = release_tree(&inst, &old, &old).join("install.sh");
        run(inst.command("bash").arg(install).env("XDG_DATA_HOME", &data));
        assert_eq!(version_of(&inst, &bin.join("zookeepr")), old);
        publish(&server, &new_tree, &new);
        let archive = format!("zookeepr-{new}-linux-x86_64.tar.gz");
        server.cut_short(&new, &archive);

        let mut app = AppDriver::launch_exe(&inst, &bin.join("zookeepr-app"), &[], &env);
        connected(&mut app);
        let offered = copy("update_title").replace("{version}", &new);
        let tab = new_shell_tab(&mut app);

        j.step("a newer release is told once and offered on the rail", &["AC-PKG-30", "AC-RAIL-24"], || {
            let state = app.wait(json!({"path": "$.update.title", "eq": offered}));
            assert_eq!(update(&state)["open"], false, "nothing opens on its own: {state:#}");
            assert_eq!(update(&state)["points"], json!(["It flies."]));
            assert_eq!(update_toasts(&state), 1, "{state:#}");
        });

        j.step("a broken download changes nothing and says why", &["AC-PKG-31", "AC-STATE-27"], || {
            app.click_shown("rail.update");
            app.click_shown("update.action");
            let state = app.wait(json!({"path": "$.update.note", "contains": "The update failed"}));
            assert!(update(&state)["note"].as_str().must("a note").contains(&archive), "{state:#}");
            assert_eq!(version_of(&inst, &bin.join("zookeepr")), old);
            assert!(!inst.state().join("update").exists(), "the download was left behind");
        });

        // A press on the terminal closes the card and gives the terminal the focus.
        app.click_shown("term");
        app.wait(json!({"path": "$.update.open", "eq": false}));
        app.type_text("echo pid=$$\n");
        let shell = |state: &Value| -> Option<u32> {
            state["screen"].as_array()?.iter().rev().find_map(|line| line.as_str()?.strip_prefix("pid=")?.parse().ok())
        };
        let pid = wait_for("the shell's pid", PATIENCE, || shell(&app.query()));
        let started = procs::start_time(pid).must("the shell runs");
        let core = inst.daemon();

        j.step("Update now: the new version runs, the core and the terminal never stopped", &["AC-PKG-31", "AC-PKG-32"], || {
            publish(&server, &new_tree, &new);
            app.click_shown("rail.update");
            app.click_shown("update.action");
            let now = app.wait_replaced();
            let exe = fs::read_link(format!("/proc/{now}/exe")).must("the new app runs");
            assert_eq!(exe, bin.join("zookeepr-app"));
            for name in BINARIES {
                let installed = fs::read(bin.join(name)).must(name);
                assert!(installed == fs::read(new_tree.join("bin").join(name)).must(name), "{name} is not the release's");
            }
            assert_eq!(version_of(&inst, &bin.join("zookeepr")), new);
            assert!(inst.daemon().same_process(&core), "the core was restarted");
            assert!(procs::alive(pid, started), "the terminal's shell died");
            connected(&mut app);
            app.wait(json!({"path": "$.active_tab", "eq": tab}));
            app.wait(json!({"path": "$.input_held", "eq": false}));
            app.type_text("echo still=$((40+2)) $$\n");
            app.wait(json!({"path": "$.screen", "contains": format!("still=42 {pid}")}));
        });

        j.step("the new version shows its In short once", &["AC-STATE-27"], || {
            let title = copy("update_news_title").replace("{version}", &new);
            let state = app.wait(json!({"path": "$.update.title", "eq": title}));
            assert_eq!((&update(&state)["open"], update_toasts(&state)), (&json!(true), 0), "{state:#}");
            app.click_shown("update.action");
            app.wait(json!({"path": "$.update.title", "exists": false}));
            app.tray("quit");
            app.wait_replacement_exit();
            let mut again = AppDriver::launch_exe(&inst, &bin.join("zookeepr-app"), &[], &env);
            connected(&mut again);
            eventually("the third check", PATIENCE, || {
                server.requests().iter().filter(|r| r.starts_with("GET /releases")).count() >= 3
            });
            let state = again.query();
            assert_eq!(update(&state)["title"], Value::Null, "{state:#}");
            again.tray("quit");
            assert!(again.wait_exit(PATIENCE).is_some_and(|status| status.success()));
            assert!(procs::alive(pid, started), "the terminal's shell died");
        });
    }
}
