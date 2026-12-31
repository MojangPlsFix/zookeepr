//! Random walks through the window over the lists of the settings (AC-CONFIG-27, AC-CONFIG-28): the mouse, keys pressed and held,
//! other places, environments and pages, a file that somebody else changes or that cannot be written. After each step every
//! change of `config.toml` must come from what was typed, pasted, added, removed or undone, in the variable and place that were
//! on the screen, the focus must be on something that is drawn, and no frame may have shown a secret whose field he was not in. What exactly a change is, is walked in `vm/settings/sheet_walk_tests.rs`. `ZOOKEEPR_TEST_WALKS=<walks>` runs longer.

use std::collections::{BTreeMap, BTreeSet};

use gpui::ClipboardItem;
use zookeepr_app::ui::window::AppConfig;
use zookeepr_app::vm::config::{Config, Program, check};
use zookeepr_app::vm::settings::sheet::{Identity, Kind, Sheet};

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

/// What he sees.
#[derive(Clone, Debug, PartialEq)]
struct Seen {
    about: Identity,
    /// The table of the place shown, in the file.
    table: String,
    name: String,
    value: String,
    typed: bool,
}

fn sheet<R>(d: &mut Driver, kind: Kind, f: impl FnOnce(&Sheet, &AppConfig) -> R) -> R {
    read(d, |root, cx| {
        f(
            root.settings().expect("the page").read(cx).sheet(kind),
            cx.global::<AppConfig>(),
        )
    })
}

fn see(d: &mut Driver, kind: Kind) -> Seen {
    sheet(d, kind, |sheet, config| {
        let fields = sheet.fields();
        Seen {
            about: sheet.identity(),
            table: match kind {
                Kind::Variables => sheet.data().spot.table(config.config()),
                Kind::Programs => "programs".to_owned(),
            },
            name: fields.map(|fields| fields.name.to_owned()).unwrap_or_default(),
            value: fields.map(|fields| fields.value.to_owned()).unwrap_or_default(),
            typed: sheet.is_typed(),
        }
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
    let odd = seed % 4 < 2;
    edit(&mut d, &if odd { by_hand(&config_text) } else { config_text });
    page(&mut d, kind);
    let id = |part: &str| kind.id(part);
    let start = held(&config.text());
    let first_keys = shortcuts(&config.text());
    // Every value each one had, for `Undo`.
    let mut had: BTreeMap<(String, String), BTreeSet<Option<String>>> = BTreeMap::new();
    for (key, value) in &start {
        had.entry(key.clone()).or_default().insert(Some(value.clone()));
    }
    // What was typed for each, by the last look at it.
    let mut drafts: BTreeMap<(String, Option<String>), (String, String)> = BTreeMap::new();
    let mut log: Vec<String> = Vec::new();
    for _ in 0..steps {
        let was = held(&config.text());
        let seen = see(&mut d, kind);
        let shot = d.layout();
        let focus = shot.focus().unwrap_or_default().to_owned();
        let focus_before = focus.clone();
        let in_field = focus == id("name") || focus == id("value");
        let has = |part: &str| shot.has_id(&id(part));
        let mut pasted: Vec<(String, String)> = Vec::new();
        let (mut typing, mut outside, mut undoing, mut removing) = (false, false, false, false);
        let step = match dice.roll(if others { 34 } else { 27 }) {
            0..=2 if in_field => {
                let text = dice.one(&["x", "NEW", "a b", "\"", "7", "hunter3"]);
                d.type_text(text);
                typing = true;
                format!("type {text}")
            }
            3 if in_field => {
                d.keys("ctrl-a");
                let text = dice.one(&["NEW", "URL", "ALPHA", "PATH", "npm start"]);
                d.type_text(text);
                typing = true;
                format!("type over {text}")
            }
            4 if in_field => {
                d.keys("backspace");
                typing = true;
                "backspace".to_owned()
            }
            0..=2 | 5..=8 => {
                let part = if dice.roll(2) == 0 { "name" } else { "value" };
                if has(part) {
                    let id = id(part);
                    d.click(&id);
                }
                format!("click {part}")
            }
            3 | 4 | 9..=11 => {
                let rows = shot.ids_matching(&id("row:"));
                if rows.is_empty() {
                    continue;
                }
                let row = rows[dice.roll(rows.len())].id.clone();
                if dice.roll(3) > 0 {
                    d.click(&row);
                    format!("click {row}")
                } else {
                    d.double_click(&row);
                    // It opens the one that was there as he pressed, wherever the first press moved it.
                    let about = see(&mut d, kind).about.and_then(|(_, name, _)| name);
                    let focus = d.layout().focus().unwrap_or_default().to_owned();
                    // Its name as he typed it, if that was the one he left.
                    let was_in = seen.about.as_ref().and_then(|(_, name, _)| name.as_deref());
                    let renamed = seen.typed && was_in.is_some_and(|name| row == id(&format!("row:{name}")));
                    if (focus == id("name") || focus == id("value")) && !renamed {
                        let about = about.map(|name| id(&format!("row:{name}")));
                        assert_eq!(about, Some(row.clone()), "seed {seed}: {log:?}");
                    }
                    format!("double click {row}")
                }
            }
            12 | 13 if has("add") => {
                let id = id("add");
                d.click(&id);
                "add".to_owned()
            }
            14 | 15 if has("act") => {
                removing = true;
                let id = id("act");
                if dice.roll(2) == 0 {
                    d.click(&id);
                } else {
                    d.double_click(&id);
                }
                "act".to_owned()
            }
            16 | 17 if has("undo") => {
                undoing = true;
                let id = id("undo");
                d.click(&id);
                "undo".to_owned()
            }
            18 if has("paste") => {
                let mut text = String::new();
                for _ in 0..dice.roll(4) {
                    let (name, value) = (dice.one(&["ALPHA", "URL", "PORT"]), dice.one(&["p", "q\\tr", "s t"]));
                    text += &format!("{name}=\"{value}\"\r\n");
                    pasted.push((name.to_owned(), value.replace("\\t", "\t")));
                }
                let item = ClipboardItem::new_string(text.clone());
                d.cx.update(|cx| cx.write_to_clipboard(item));
                let id = id("paste");
                d.click(&id);
                format!("paste {text:?}")
            }
            19..=22 if focus.starts_with(&id("")) => {
                let keys: &[&str] = &[
                    "enter",
                    "escape",
                    "up",
                    "down",
                    "home",
                    "end",
                    "delete",
                    "tab",
                    "shift-tab",
                ];
                let key = dice.one(keys);
                removing = key == "delete" && !in_field || key == "enter" && focus == id("act");
                undoing = key == "enter" && focus == id("undo");
                typing = key == "delete" && in_field;
                // Not a key for the rest of the page, and not the one that closes it and takes every `Undo` along.
                if !in_field && (matches!(key, "tab" | "shift-tab") || key == "escape" && !others) {
                    continue;
                }
                d.keys(key);
                format!("key {key} on {focus}")
            }
            23 | 24 if focus.starts_with(&id("")) && !in_field => {
                let key = dice.one(&["enter", "delete", "space", "down"]);
                // The repeats of a press that led into a field do nothing there.
                removing = key == "delete" && focus == id("list") || key != "down" && focus == id("act");
                undoing = matches!(key, "enter" | "space") && focus == id("undo");
                let repeats = 1 + dice.roll(4);
                d.hold_key(key, repeats);
                format!("held {key} on {focus}")
            }
            25 if kind == Kind::Variables => {
                d.click("settings.control:variables");
                let to = dice.roll(3);
                d.click(&format!("settings.option:{to}"));
                format!("place {to}")
            }
            26 => {
                let text = dice.one(&["a", "hunter", "zz", ""]);
                let id = id("find");
                d.click(&id).keys("ctrl-a backspace");
                d.type_text(text);
                format!("search {text}")
            }
            27 | 28 => {
                outside = true;
                let texts = [
                    ("ALPHA = \"1\"\n", ""),
                    ("[variables]\n", "[variables]\nBETA = \"agent\"\n"),
                    ("PORT = \"3000\"", "PORT = \"agent\\t\""),
                    ("command = \"one\"", "command = \"agent\""),
                ];
                let (from, to) = texts[dice.roll(texts.len())];
                let text = config.text();
                let twice = to.contains("BETA") && was.contains_key(&("variables".to_owned(), "BETA".to_owned()));
                if !twice {
                    let text = text.replacen(from, to, 1);
                    // Seen at once, or only once something else happens.
                    if dice.roll(3) == 0 {
                        config.put(&text)
                    } else {
                        edit(&mut d, &text)
                    }
                }
                if dice.roll(4) == 0 {
                    // A mistake in the file for a while: nothing can be changed, and the keyboard still goes somewhere.
                    let text = config.text();
                    edit(&mut d, &format!("{text}\n[[["));
                    assert_stands(&mut d, &log);
                    d.keys(dice.one(&["enter", "space", "delete", "down"]));
                    assert_stands(&mut d, &log);
                    edit(&mut d, &text);
                    // That key may have been one for the categories.
                    page(&mut d, kind);
                }
                format!("outside {to:?}")
            }
            29 => {
                config.set_read_only(true);
                let part = dice.one(&["add", "act", "undo", "find"]);
                if has(part) {
                    let id = id(part);
                    d.click(&id);
                }
                config.set_read_only(false);
                assert_eq!(held(&config.text()), was);
                format!("read-only {part}")
            }
            30 => {
                d.click("rail.config");
                assert!(!open(&mut d));
                page(&mut d, kind);
                "closed and opened".to_owned()
            }
            31 | 32 => {
                let to = dice.one(&["rail.env:native", "rail.env:wsl:Ubuntu"]);
                d.click(to);
                page(&mut d, kind);
                format!("click {to}")
            }
            33 => {
                // A worktree that is not in front goes, or comes back.
                let gone = dice.roll(2) == 0;
                let root = crate::tree::root_of(&mut d);
                d.cx.update(|cx| {
                    let projects = root.read(cx).projects().clone();
                    projects.update(cx, |view, cx| {
                        let all = view.tree().projects().to_vec();
                        let mut left = view.tree().worktrees().to_vec();
                        if gone && left.len() > 2 {
                            left.pop();
                        }
                        view.refresh(&all, &left, cx);
                    });
                });
                let text = config.text();
                edit(&mut d, &text);
                "a worktree went".to_owned()
            }
            _ => continue,
        };
        log.push(step);
        if !open(&mut d) {
            page(&mut d, kind);
        }
        d.frame();
        let trace = || format!("seed {seed}: {}", log[log.len().saturating_sub(14)..].join("; "));
        let now = held(&config.text());
        let next = see(&mut d, kind);
        if seen.typed {
            // Written by leaving the field, and removed or replaced again by the same press.
            let value = match Program::typed(&seen.name, &seen.value) {
                Ok(program) if kind == Kind::Programs => program.line(),
                _ => seen.value.clone(),
            };
            if let Some((_, Some(old), _)) = &seen.about {
                let key = (seen.table.clone(), old.clone());
                had.entry(key).or_default().insert(None);
            }
            let key = (seen.table.clone(), seen.name.trim().to_owned());
            had.entry(key).or_default().extend([None, Some(value)]);
        }
        if typing {
            assert_eq!(was, now, "typing writes nothing: {}", trace());
            assert_eq!(seen.about, next.about, "{}", trace());
        }
        for key in was.keys().chain(now.keys()).collect::<BTreeSet<_>>() {
            let (old, new) = (was.get(key), now.get(key));
            if old == new {
                continue;
            }
            let (table, name) = key;
            let say = || format!("{key:?} {old:?} {new:?} {seen:?} {drafts:?}: {}", trace());
            if !outside {
                assert_eq!(*table, seen.table, "in the place he saw: {}", say());
                let of = seen.about.as_ref().and_then(|(_, name, _)| name.clone());
                let typed = seen.typed && drafts.contains_key(&(table.clone(), of.clone()));
                let renamed = typed && seen.name.trim() != of.as_deref().unwrap_or_default();
                let had_it = |value: &Option<String>| had.get(key).is_some_and(|had| had.contains(value));
                let mine = match new {
                    // One that had it behind it in the file comes into force.
                    Some(new) if kind == Kind::Programs && renamed && of.as_ref() == Some(name) => new == "second",
                    None => (removing || renamed) && of.as_ref() == Some(name) || undoing && had_it(&None),
                    Some(new) => {
                        let value = |value: &str| kind == Kind::Programs || value == new;
                        typed && seen.name.trim() == name && value(&seen.value)
                            || pasted.contains(&(name.clone(), new.clone()))
                            || removing && of.as_ref() == Some(name) && value(&seen.value)
                            || undoing && had_it(&Some(new.clone()))
                    }
                };
                assert!(mine, "{}", say());
            }
            had.entry(key.clone()).or_default().extend([old.cloned(), new.cloned()]);
        }
        // Only typing makes something typed.
        if next.typed {
            let key = (next.table.clone(), next.about.clone().and_then(|(_, name, _)| name));
            let fields = (next.name.clone(), next.value.clone());
            if typing {
                drafts.insert(key, fields);
            } else {
                assert!(drafts.contains_key(&key), "{next:?}: {}", trace());
            }
        }
        let focus = d.layout().focus().unwrap_or_default().to_owned();
        assert_stands(&mut d, &log);
        let in_value = |focus: &str, seen: &Seen| focus == id("value") && seen.value.contains("hunter2");
        // What he typed over it may give way to it once more as the page goes.
        let of = seen.about.as_ref().and_then(|(_, name, _)| name.clone());
        let over = of.and_then(|name| was.get(&(seen.table.clone(), name)));
        let left = focus_before == id("value") && over.is_some_and(|value| value.contains("hunter2"));
        // `Change it here` puts the caret into the new one, also when a second press goes back to the button.
        let own = removing && seen.about.as_ref().is_some_and(|(.., wider)| *wider) && seen.value.contains("hunter2");
        let entered = own || left || in_value(&focus_before, &seen) || in_value(&focus, &next);
        // Under a name that says nothing it is no secret any more.
        let known = was
            .iter()
            .chain(&now)
            .any(|((_, name), value)| value.contains("hunter2") && !name.contains("TOKEN"));
        // Nor while it has such a name between two steps of one press: written as its field was left, and then removed.
        let known = known || seen.typed && seen.value.contains("hunter2") && !seen.name.contains("TOKEN");
        assert!(
            entered || known || !d.was_drawn("hunter2"),
            "a secret was drawn: {}",
            trace()
        );
        // This begins the log anew for the next step.
        let seen_now = d.text_dump().has("hunter2");
        assert!(
            focus == id("value") || known || !seen_now,
            "a secret is seen: {}",
            trace()
        );
        assert!(config.text().starts_with("# mine\n"));
    }
    if !others {
        // Nobody else was at it, and the page is still the same: everything can be taken back.
        for at in 0..if kind == Kind::Variables { 3 } else { 1 } {
            if kind == Kind::Variables {
                d.click("settings.control:variables");
                d.click(&format!("settings.option:{at}"));
            }
            d.click(&id("find"));
            for _ in 0..steps {
                if !d.layout().has_id(&id("undo")) {
                    break;
                }
                d.click(&id("undo"));
            }
            assert!(!d.layout().has_id(&id("undo")), "seed {seed}");
        }
        assert_eq!(held(&config.text()), start, "seed {seed}: {log:?}");
        assert_eq!(shortcuts(&config.text()), first_keys, "seed {seed}: {log:?}");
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
