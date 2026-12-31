//! Random walks through the window over the lists of the settings (AC-CONFIG-27, AC-CONFIG-28): the mouse, keys pressed and held,
//! other places, environments and pages, a file that somebody else changes or that cannot be written, with the Edit window open
//! or not. The file changes only by the button of the window, `Remove`, `Paste .env` and `Undo`, in the place they are for; after
//! each step the focus is on something that is drawn, and no frame has shown a secret whose field he was not in. What exactly a
//! change is, is walked in `vm/settings/sheet_walk_tests.rs`. `ZOOKEEPR_TEST_WALKS=<walks>` runs longer.

use std::collections::BTreeMap;

use gpui::ClipboardItem;
use zookeepr_app::ui::window::AppConfig;
use zookeepr_app::vm::config::{Config, check};
use zookeepr_app::vm::settings::sheet::{Kind, Sheet};

use super::variables::{ADD, CANCEL, window};
use super::{open, read, scene};
use crate::config::{edit, file};
use crate::harness::{case, env_var, render::Driver};

/// The variables and programs of the file: by table and name.
type Held = BTreeMap<(String, String), String>;

const CONFIG: &str = r#"# mine
[variables]
ALPHA = "1"
MY_TOKEN = "hunter2"
TABBED = "a\tb\u001b[1m\r\nc"
[project_variables."wsl:Ubuntu:{root}/"]
BETA = "2"
PORT = "3000"
[[programs]]
name = "ALPHA"
command = "one"
[[programs]]
name = "BETA"
command = ["two", "a\tb"]
[keys]
"program.ALPHA" = "Ctrl+Shift+6"
"#;

/// The same with what a file by hand can have: two variables that Windows takes for one, two programs with one name, and a
/// shortcut for a program that is not there yet.
fn by_hand(config: &str) -> String {
    let twins = "ALPHA = \"1\"\nHTTP_PROXY = \"up\"\nhttp_proxy = \"down\"\n";
    let second = "[[programs]]\nname = \"ALPHA\"\ncommand = \"second\"\n[keys]\n\"program.NEW\" = \"Ctrl+Shift+7\"\n";
    config
        .replacen("ALPHA = \"1\"\n", twins, 1)
        .replacen("[keys]\n", second, 1)
}

/// The shortcuts of programs in the file.
fn shortcuts(text: &str) -> BTreeMap<String, String> {
    let read = check(text, &Config::default(), &[]).expect("a file that reads");
    let keys = read.config.keys.into_iter();
    keys.filter(|(id, _)| id.starts_with("program.")).collect()
}

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 >> 8).unwrap_or(0) % sides
    }

    fn one(&mut self, of: &[&'static str]) -> &'static str {
        of[self.roll(of.len())]
    }
}

fn held(text: &str) -> Held {
    let file: toml::Table = text.parse().expect("a file that reads");
    let mut held = Held::new();
    let take = |held: &mut Held, table: String, named: &toml::Value| {
        for (name, value) in named.as_table().into_iter().flatten() {
            if let Some(value) = value.as_str() {
                held.insert((table.clone(), name.clone()), value.to_owned());
            }
        }
    };
    for (section, value) in &file {
        match section.as_str() {
            "variables" => take(&mut held, section.clone(), value),
            "project_variables" | "worktree_variables" => {
                for (place, named) in value.as_table().into_iter().flatten() {
                    take(&mut held, format!("{section}.{place}"), named);
                }
            }
            _ => {}
        }
    }
    let read = check(text, &Config::default(), &[]).expect("a file that reads");
    for program in read.config.programs {
        held.insert(("programs".to_owned(), program.name.clone()), program.line());
    }
    held
}

fn sheet<R>(d: &mut Driver, kind: Kind, f: impl FnOnce(&Sheet, &AppConfig) -> R) -> R {
    read(d, |root, cx| {
        let page = root.settings().expect("the page").read(cx);
        f(page.sheet(kind), cx.global::<AppConfig>())
    })
}

/// The table of the place shown, in the file.
fn shown_table(d: &mut Driver, kind: Kind) -> String {
    sheet(d, kind, |sheet, config| match kind {
        Kind::Variables => sheet.data().spot.table(config.config()),
        Kind::Programs => "programs".to_owned(),
    })
}

fn page(d: &mut Driver, kind: Kind) {
    if !open(d) {
        d.click("rail.config");
    }
    d.click(&format!("settings.category:{}", kind.words().title));
}

/// The keyboard is on something that is drawn: from nothing no shortcut works.
fn assert_stands(d: &mut Driver, log: &[String]) {
    d.frame();
    let stands = d.cx.update_window(d.window, |_, window, cx| {
        window.focused(cx).is_some_and(|at| at.is_rendered(window))
    });
    assert!(
        stands.expect("the window"),
        "the focus is on nothing: {}",
        log[log.len().saturating_sub(14)..].join("; ")
    );
}

/// The names that differ between two files, with their tables.
fn changed(was: &Held, now: &Held) -> Vec<(String, String)> {
    let keys = was.keys().chain(now.keys().filter(|key| !was.contains_key(*key)));
    keys.filter(|key| was.get(*key) != now.get(*key)).cloned().collect()
}

/// `others`: somebody else changes the file, and the page is closed and opened.
fn walk(kind: Kind, seed: u64, steps: usize, others: bool) {
    let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let mut d = scene("s-rail-settings");
    let config = file(&mut d);
    let root = read(&mut d, |root, cx| {
        let tree = root.projects().read(cx).tree();
        let main = tree.projects().iter().find(|p| p.project.name == "zookeepr");
        main.expect("a project").project.root.as_str().replace('\\', "\\\\")
    });
    let config_text = CONFIG.replace("{root}", &root);
    edit(
        &mut d,
        &if seed % 4 < 2 {
            by_hand(&config_text)
        } else {
            config_text
        },
    );
    page(&mut d, kind);
    let id = |part: &str| kind.id(part);
    // The file and the shortcuts before the last `Remove` or paste, while that can be taken back.
    let mut step: Option<(String, Held, BTreeMap<String, String>)> = None;
    let mut of: Option<(String, Option<String>)> = None;
    let mut log: Vec<String> = Vec::new();
    for _ in 0..steps {
        let text = config.text();
        let (was, keys) = (held(&text), shortcuts(&text));
        let table = shown_table(&mut d, kind);
        let shot = d.layout();
        let focus = shot.focus().unwrap_or_default().to_owned();
        let has = |part: &str| shot.has_id(&id(part));
        let rows: Vec<String> = shot
            .ids_matching(&id("row:"))
            .iter()
            .map(|row| row.id.clone())
            .collect();
        let is_open = window(&mut d);
        let (mut saves, mut writes, mut undoes, mut outside) = (false, false, false, false);
        log.push(match dice.roll(if others { 19 } else { 15 }) {
            at @ 0..=9 if is_open.is_some() => match at {
                0..=2 => {
                    let part = dice.one(&["modal.name", "modal.second"]);
                    d.click(part);
                    format!("click {part}")
                }
                3..=5 if focus.starts_with("modal.name") || focus == "modal.second" => {
                    d.keys(dice.one(&["ctrl-a", "end"]));
                    let text = dice.one(&["x", "NEW", "a b", "\"", "ALPHA", "hunter3", "PATH"]);
                    d.type_text(text);
                    format!("type {text}")
                }
                6 => {
                    let key = dice.one(&["tab", "shift-tab", "down", "backspace"]);
                    d.keys(key);
                    format!("key {key} in the window")
                }
                7 | 8 => {
                    saves = true;
                    match dice.roll(4) {
                        0 => drop(d.keys("ctrl-enter")),
                        1 => drop(d.hold_key("ctrl-enter", 3)),
                        2 => drop(d.double_click(ADD)),
                        _ => drop(d.click(ADD)),
                    }
                    "save".to_owned()
                }
                _ => {
                    let how = dice.one(&[CANCEL, "escape"]);
                    if how == CANCEL {
                        d.click(CANCEL)
                    } else {
                        d.keys(how)
                    };
                    format!("closed by {how}")
                }
            },
            0..=3 if is_open.is_none() && !rows.is_empty() => {
                let row = rows[dice.roll(rows.len())].clone();
                let way = dice.roll(4);
                match way {
                    0 => drop(d.click(&row)),
                    1 => drop(d.click(&row).hold_key("enter", 3)),
                    2 => {
                        d.right_click(&row);
                        crate::menus::choose(&mut d, "entry.edit");
                    }
                    _ => drop(d.double_click(&row)),
                }
                if let Some([_, shown, _]) = window(&mut d) {
                    assert_eq!(row, id(&format!("row:{shown}")), "seed {seed}: {}", log.join("; "));
                    of = Some((table.clone(), Some(shown)));
                }
                format!("open {row} by way {way}")
            }
            4 if is_open.is_none() => {
                let id = id("add");
                d.click(&id);
                of = Some((table.clone(), None));
                "add".to_owned()
            }
            5 | 6 if is_open.is_none() && !rows.is_empty() => {
                writes = true;
                let row = rows[dice.roll(rows.len())].clone();
                d.click(&row).hold_key("delete", 3);
                format!("remove {row}")
            }
            7 | 8 if is_open.is_none() && has("undo") => {
                undoes = true;
                let id = id("undo");
                d.double_click(&id);
                "undo".to_owned()
            }
            9 if is_open.is_none() && has("paste") => {
                writes = true;
                let mut text = String::new();
                for _ in 0..dice.roll(4) {
                    let (name, value) = (dice.one(&["ALPHA", "URL", "PORT"]), dice.one(&["p", "q\\tr", "s t"]));
                    text += &format!("{name}=\"{value}\"\r\n");
                }
                let item = ClipboardItem::new_string(text.clone());
                d.cx.update(|cx| cx.write_to_clipboard(item));
                let id = id("paste");
                d.click(&id);
                format!("paste {text:?}")
            }
            10 | 11 if is_open.is_none() && kind == Kind::Variables => {
                let to = dice.roll(3);
                super::variables::choose_place(&mut d, to);
                format!("place {to}")
            }
            12 if is_open.is_none() => {
                let text = dice.one(&["a", "hunter", "zz", ""]);
                let id = id("find");
                d.click(&id).keys("ctrl-a backspace");
                d.type_text(text);
                format!("search {text}")
            }
            13 | 14 if is_open.is_none() && focus.starts_with(&id("")) => {
                let key = dice.one(&["up", "down", "home", "end"]);
                d.hold_key(key, 2);
                format!("key {key}")
            }
            15 | 16 => {
                outside = true;
                let texts = [
                    ("ALPHA = \"1\"\n", ""),
                    ("PORT = \"3000\"", "PORT = \"agent\\t\""),
                    ("command = \"one\"", "command = \"agent\""),
                    ("MY_TOKEN = \"hunter2\"\n", ""),
                ];
                let (from, to) = texts[dice.roll(texts.len())];
                let new = text.replacen(from, to, 1);
                // Seen at once, or only once something else happens.
                if dice.roll(3) == 0 {
                    config.put(&new)
                } else {
                    edit(&mut d, &new)
                }
                if dice.roll(3) == 0 {
                    // A mistake in the file for a while: nothing can be changed, and the keyboard still goes somewhere.
                    edit(&mut d, &format!("{new}\n[[["));
                    assert_stands(&mut d, &log);
                    d.keys(dice.one(&["enter", "delete", "down"]));
                    assert_stands(&mut d, &log);
                    assert_eq!(config.text(), format!("{new}\n[[["));
                    edit(&mut d, &new);
                    // That key may have been one for the categories.
                    if window(&mut d).is_none() {
                        page(&mut d, kind);
                    }
                }
                format!("outside {to:?}")
            }
            17 if is_open.is_some() => {
                config.set_read_only(true);
                d.keys("ctrl-enter");
                config.set_read_only(false);
                "read-only save".to_owned()
            }
            18 if is_open.is_none() => {
                d.click(dice.one(&["rail.env:native", "rail.env:wsl:Ubuntu", "rail.config"]));
                page(&mut d, kind);
                step = None;
                "another environment or page".to_owned()
            }
            _ => continue,
        });
        let trace = || format!("seed {seed}: {}", log[log.len().saturating_sub(16)..].join("; "));
        assert_stands(&mut d, &log);
        let now_text = config.text();
        let now = held(&now_text);
        let differ = changed(&was, &now);
        if saves {
            let (table, old) = of.clone().unwrap_or_default();
            let [_, new, _] = is_open.expect("the window");
            for (at, name) in &differ {
                let mine = *at == table && (Some(name) == old.as_ref() || *name == new.trim());
                assert!(mine, "{at} {name}: {}", trace());
            }
        } else if writes {
            assert!(differ.iter().all(|(at, _)| *at == table), "{differ:?}: {}", trace());
            if !differ.is_empty() {
                step = Some((table, was.clone(), keys));
            }
        } else if undoes {
            let (at, before, before_keys) = step.take().unwrap_or_else(|| panic!("{}", trace()));
            assert_eq!(at, table, "{}", trace());
            if !others && !log.iter().any(|step| step == "save") {
                assert_eq!((now, shortcuts(&now_text)), (before, before_keys), "{}", trace());
            }
        } else if !outside {
            assert_eq!(text, now_text, "{}", trace());
        }
        // The value of a secret is only where he is in its field; one of the pasted or renamed is none.
        let plain = |held: &Held| {
            held.iter()
                .any(|((_, name), value)| value.contains("hunter2") && !name.contains("TOKEN"))
        };
        let entered = focus == "modal.second" || d.layout().focus() == Some("modal.second");
        let known = plain(&was) || plain(&held(&now_text));
        assert!(
            entered || known || !d.was_drawn("hunter2"),
            "a secret was drawn: {}",
            trace()
        );
        // This begins the log anew for the next step.
        let seen_now = d.text_dump().has("hunter2");
        assert!(
            d.layout().focus() == Some("modal.second") || known || !seen_now,
            "a secret is seen: {}",
            trace()
        );
    }
}

fn walks(kind: Kind) {
    let more = env_var("ZOOKEEPR_TEST_WALKS").and_then(|walks| walks.parse().ok());
    let walks: u64 = more.unwrap_or(2);
    for seed in 1..=walks {
        walk(kind, seed, 30, seed % 2 == 0);
    }
}

#[test]
fn ac_config_27_a_walk_changes_only_what_he_changes() {
    let run = || walks(Kind::Variables);
    if env_var("ZOOKEEPR_TEST_WALKS").is_some() {
        return run();
    }
    case(
        "ac_config_27_a_walk_changes_only_what_he_changes",
        Some("AC-CONFIG-27"),
        "s-rail-settings",
        "interact, probe",
        run,
    );
}

#[test]
fn ac_config_28_a_walk_changes_only_what_he_changes() {
    let run = || walks(Kind::Programs);
    if env_var("ZOOKEEPR_TEST_WALKS").is_some() {
        return run();
    }
    case(
        "ac_config_28_a_walk_changes_only_what_he_changes",
        Some("AC-CONFIG-28"),
        "s-rail-settings",
        "interact, probe",
        run,
    );
}
