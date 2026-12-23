use std::path::PathBuf;

use zookeepr_proto::layout::{Env, Inputs, resolve};

use super::*;
use crate::layout::{RealFacts, current_platform};

struct Home {
    root: PathBuf,
    layout: Layout,
}

impl Home {
    fn new(what: &str) -> Home {
        let root = std::env::temp_dir().join(format!("zk-cli-errors-{what}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let layout = resolve(&Inputs {
            platform: current_platform(),
            env: &Env::new().with("ZOOKEEPR_HOME", root.to_str().unwrap()),
            cwd: root.to_str().unwrap(),
            facts: &RealFacts::new(),
        })
        .unwrap();
        Home { root, layout }
    }

    fn keep(&self, file: &str, error: KeptError) {
        fs::create_dir_all(&self.layout.state).unwrap();
        Files::new(&self.layout.state)
            .change(file, |kept| kept.errors.push(error))
            .unwrap();
    }

    fn text(&self, clears: bool) -> String {
        match run(&self.layout, false, clears) {
            Ok(Printed::Text(text)) => text,
            _ => panic!("a text"),
        }
    }

    fn json(&self, clears: bool) -> Value {
        match run(&self.layout, true, clears) {
            Ok(Printed::Json(value)) => value,
            _ => panic!("a result"),
        }
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn error(message: &str, last_ms: u64) -> KeptError {
    KeptError {
        message: message.into(),
        crash: false,
        place: "crates/zookeepr/src/a.rs:1".into(),
        count: 3,
        first_ms: 1_738_324_800_000,
        last_ms,
        build: "1.0+ab12cd34".into(),
        system: "Linux (x86_64)".into(),
        shown: false,
    }
}

/// AC-ERR-03: both programs' errors, the latest first, each with its log, whatever part of it that is in.
#[test]
fn the_errors_come_with_their_log() {
    let home = Home::new("list");
    assert_eq!(home.text(false), "No errors.\n");
    assert_eq!(home.json(false), json!({"errors": []}));
    assert!(!home.root.exists(), "reading writes nothing");

    let core = error("cannot write", 1_738_324_860_000);
    let app = KeptError {
        crash: true,
        count: 1,
        place: String::new(),
        ..error("it ended", 1_738_324_920_000)
    };
    home.keep(CORE_FILE, core);
    home.keep(APP_FILE, app);
    let state = &home.layout.state;
    let line = |at: &str, level: &str, text: &str| format!("2025-01-31T12:0{at}.000000Z {level:>5} main x: {text}\n");
    fs::write(state.join("core.log.1"), line("0:59", "INFO", "before")).unwrap();
    let socket = home.layout.state.join("workspace.json");
    let failed = format!("cannot write file={} dir=/srv/acme", socket.display());
    fs::write(state.join("core.log"), line("1:00", "ERROR", &failed)).unwrap();

    let json = home.json(false);
    let errors = json["errors"].as_array().unwrap();
    assert_eq!(errors.len(), 2);
    assert_eq!(errors[0]["program"], "app");
    assert_eq!(errors[0]["crash"], true);
    assert_eq!(errors[0]["log"], json!([]), "no app.log");
    assert_eq!(
        errors[1],
        json!({
            "program": "core",
            "message": "cannot write",
            "place": "crates/zookeepr/src/a.rs:1",
            "count": 3,
            "first_ms": 1_738_324_800_000_u64,
            "last_ms": 1_738_324_860_000_u64,
            "build": "1.0+ab12cd34",
            "system": "Linux (x86_64)",
            "log": [
                "2025-01-31T12:00:59.000000Z  INFO main x: before",
                "2025-01-31T12:01:00.000000Z ERROR main x: cannot write file=<state>/workspace.json dir=<path>",
            ],
        })
    );
    assert_eq!(
        home.text(false),
        "2 errors, the latest first. They are kept on this computer only; `zookeepr errors --clear` empties the list.\n\
         \n1. crash: it ended\n   app, once: 2025-01-31 12:02 UTC\n   build 1.0+ab12cd34, Linux (x86_64)\n\
         \n2. cannot write\n   core, 3 times: 2025-01-31 12:00 UTC to 2025-01-31 12:01 UTC\n   \
         build 1.0+ab12cd34, Linux (x86_64)\n   at crates/zookeepr/src/a.rs:1\n   log:\n     \
         2025-01-31T12:00:59.000000Z  INFO main x: before\n     \
         2025-01-31T12:01:00.000000Z ERROR main x: cannot write file=<state>/workspace.json dir=<path>\n"
    );
}

/// AC-ERR-04: whoever wrote the files and the log, nothing in them moves the cursor, sets the title or hides text.
#[test]
fn nothing_kept_controls_the_terminal() {
    let home = Home::new("controls");
    let evil = "\u{1b}]0;title\u{7}\u{9b}2J\r\nnext\u{202e}";
    for file in [CORE_FILE, APP_FILE] {
        home.keep(
            file,
            KeptError {
                place: evil.into(),
                build: evil.into(),
                system: evil.into(),
                ..error(evil, 1_738_324_860_000)
            },
        );
        let log = format!("2025-01-31T12:01:00.000000Z ERROR main x: {evil}\n");
        let name = if file == CORE_FILE { "core.log" } else { "app.log" };
        fs::write(home.layout.state.join(name), log).unwrap();
    }
    let raw = fs::read_to_string(home.layout.state.join(APP_FILE)).unwrap();
    assert!(raw.contains('\u{9b}'), "it is in the file: {raw}");
    for printed in [home.text(false), home.json(false).to_string()] {
        assert!(printed.contains("title"), "{printed}");
        let acts = |c: char| c.is_control() && c != '\n' || c == '\u{202e}';
        assert!(!printed.contains(acts), "{printed:?}");
    }
    // Its line breaks are gone too: none of it looks like an entry of its own.
    assert!(home.text(false).lines().all(|line| !line.starts_with("next")));
}

/// AC-ERR-03: `--clear` empties the list also when no core runs.
#[test]
fn clearing_works_without_a_core() {
    let home = Home::new("clear");
    assert_eq!(home.text(true), "Cleared 0 errors.\n");
    home.keep(CORE_FILE, error("a", 1));
    assert_eq!(home.text(true), "Cleared 1 error.\n");
    home.keep(APP_FILE, error("a", 1));
    home.keep(APP_FILE, error("b", 1));
    assert_eq!(home.json(true), json!({"cleared": 2}));
    assert_eq!(home.text(false), "No errors.\n");
}
