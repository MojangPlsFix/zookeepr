//! Random walks over the page and its Edit window against a plain model of the file: after each step the file holds what the
//! model says, no more and no less. It changes only by `Add`, `Save`, `Remove`, `Paste .env`, `Undo` and by others.
//! `ZOOKEEPR_TEST_WALKS=<walks>` runs longer.

use std::collections::BTreeMap;

use super::*;

type Values = BTreeMap<String, String>;

/// The first ones are names that can be set.
const NAMES: [&str; 11] = [
    "A", "B", "PORT", "MY_TOKEN", "url", "port", "PATH", "1x", "", "a b", "TERM",
];
const GOOD: usize = 6;
const VALUES: [&str; 8] = [
    "",
    "1",
    "two words",
    "é\u{4e2d}",
    "a\nb",
    "it's \"so\"",
    "$HOME # no",
    "\\t",
];
/// What only a file or a paste can bring.
const ODD: [&str; 4] = ["\u{1b}[1m", "a\tb", "c\r\nd", "\u{2028}"];
const COMMANDS: [&str; 5] = ["lazygit", "npm run dev", "a \"b", "", "x \"y z\""];

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 >> 8).unwrap_or(0) % sides
    }

    fn one<'a>(&mut self, of: &[&'a str]) -> &'a str {
        of[self.roll(of.len())]
    }
}

/// The names with their values before and after.
type Change = Vec<(String, Option<String>, Option<String>)>;

struct Model {
    windows: bool,
    /// The file, by place.
    file: Vec<Values>,
    /// What `Undo` takes back, and where.
    step: Option<(usize, Change)>,
}

impl Model {
    fn same(&self, at: usize, a: &str, b: &str) -> bool {
        a == b || self.windows && at > 0 && a.eq_ignore_ascii_case(b)
    }

    /// The names in the file that are `name` there. The first one is in force.
    fn spelled(&self, at: usize, name: &str) -> Vec<String> {
        let names = self.file[at].keys();
        names.filter(|known| self.same(at, known, name)).cloned().collect()
    }

    fn put(&mut self, at: usize, set: Vec<(String, Option<String>)>) -> Change {
        let mut change = Change::new();
        for (name, value) in set {
            let old = self.file[at].get(&name).cloned();
            if old != value {
                match &value {
                    Some(value) => drop(self.file[at].insert(name.clone(), value.clone())),
                    None => drop(self.file[at].remove(&name)),
                }
                change.push((name, old, value));
            }
        }
        change
    }
}

/// The open window: where, of which one, and what was typed.
struct Open {
    edit: Edit,
    at: usize,
    of: Option<String>,
    far: bool,
    name: Option<&'static str>,
    value: Option<&'static str>,
    shown: String,
}

fn values(file: &File) -> Vec<Values> {
    let config = read(&file.text);
    if file.kind == Kind::Programs {
        let lines = config.programs.iter().map(|p| (p.name.clone(), p.line()));
        return vec![lines.collect()];
    }
    let own = |spot: &Spot| spot.own(&config).cloned().unwrap_or_default();
    let plain = |(name, value): (String, Secret)| (name, value.reveal().to_owned());
    file.spots
        .iter()
        .map(|spot| own(spot).into_iter().map(plain).collect())
        .collect()
}

fn walk(kind: Kind, seed: u64, steps: usize) {
    let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let windows = seed.is_multiple_of(2);
    let text = match kind {
        Kind::Variables => format!(
            "# mine\n[app]\nstart_at_login = false # so\n\n[variables]\nA = \"1\" # first\nport = \"low\"\nPORT = \"up\"\nMY_TOKEN = \"hunter2\"\n\n{SHOP}\nB = \"\"\"two\nlines\"\"\"\nurl = \"x\\ty\"\n"
        ),
        Kind::Programs => PROGRAMS_FILE.replacen("[[", "# mine\n[[", 1),
    };
    let mut file = File::open(&text, kind, 0, windows);
    let mut model = Model {
        windows,
        file: values(&file),
        step: None,
    };
    let mut open: Option<Open> = None;
    let mut log: Vec<String> = Vec::new();
    for _ in 0..steps {
        let at = file.at;
        let typed = if kind == Kind::Variables {
            &VALUES[..]
        } else {
            &COMMANDS[..]
        };
        match dice.roll(12) {
            // The window is modal: while it is open only others do something, and he types in it.
            0..=4 if open.is_some() => {
                let Some(window) = &mut open else { continue };
                if dice.roll(2) == 0 {
                    let name = NAMES[dice.roll(NAMES.len())];
                    log.push(format!("name {name:?}"));
                    if !window.far {
                        window.edit.set_name(name);
                        window.name = Some(name);
                    }
                } else if window.edit.second().is_some_and(|second| !second.fixed) {
                    let value = typed[dice.roll(typed.len())];
                    log.push(format!("text {value:?}"));
                    window.edit.set_second(value);
                    // Typed back to what stood there, it is as he found it.
                    let before = window.edit.second().map(|second| second.before.reveal());
                    window.value = (before != Some(value)).then_some(value);
                }
            }
            5 | 6 if open.is_some() => {
                let Some(mut window) = open.take() else { continue };
                file.stuck = dice.roll(6) == 0;
                log.push(format!("save {:?} stuck {}", window.of, file.stuck));
                let closed = file.save(&mut window.edit);
                if window.far {
                    // `Change it here`: a new one for this place from here on.
                    assert!(!closed);
                    (window.far, window.name) = (false, None);
                    window.of = None;
                    file.stuck = false;
                    open = Some(window);
                } else {
                    let at = window.at;
                    let was = window
                        .of
                        .as_ref()
                        .map(|of| (of.clone(), model.file[at].get(of).cloned()));
                    let name = window.name.map_or(window.shown.clone(), |name| match kind {
                        Kind::Variables => name.to_owned(),
                        Kind::Programs => name.trim().to_owned(),
                    });
                    let new_of_shown = window.of.is_none() && window.value.is_none() && !window.shown.is_empty();
                    let text = window
                        .edit
                        .second()
                        .map(|s| s.now.reveal().to_owned())
                        .unwrap_or_default();
                    let value = match (&was, window.value) {
                        (Some((_, old)), None) => old.clone(),
                        _ if new_of_shown => Some(text),
                        (_, value) => Some(value.unwrap_or_default().to_owned()),
                    };
                    let untouched = window.of.as_ref() == Some(&name) && window.value.is_none();
                    let of = window.of.clone();
                    let free = model
                        .spelled(at, &name)
                        .iter()
                        .all(|k| of.as_ref().is_some_and(|of| model.same(at, k, of)));
                    let good = match kind {
                        Kind::Variables => NAMES[..GOOD].contains(&name.as_str()),
                        Kind::Programs => !name.is_empty() && !matches!(value.as_deref(), Some("" | "a \"b")),
                    };
                    let there = was.as_ref().is_none_or(|(_, old)| old.is_some());
                    let right = free && good && there && !file.stuck;
                    if right && !untouched {
                        let gone = of.iter().filter(|of| **of != name).flat_map(|of| model.spelled(at, of));
                        let mut set: Vec<_> = gone.filter(|k| *k != name).map(|k| (k, None)).collect();
                        set.push((name, value));
                        model.put(at, set);
                    }
                    let same = values(&file) == model.file;
                    assert!(same, "seed {seed}: {}\n{}", log.join("; "), file.text);
                    if right {
                        assert!(closed, "seed {seed}: {} {:?}", log.join("; "), errors(&window.edit));
                    } else if !closed {
                        open = Some(window);
                    }
                }
                file.stuck = false;
            }
            7 if open.is_some() => {
                log.push("cancel".to_owned());
                open = None;
            }
            0 | 1 if open.is_none() => {
                let line = file.sheet.row(dice.roll(file.sheet.len() + 1)).cloned();
                let name = line.as_ref().map(|line| line.name.clone());
                log.push(format!("open {name:?}"));
                open = Some(Open {
                    edit: file.window(name.as_deref()),
                    at,
                    far: line.is_some_and(|line| line.whose.is_some()),
                    shown: name.clone().unwrap_or_default(),
                    of: name,
                    name: None,
                    value: None,
                });
            }
            2 | 3 if open.is_none() => {
                let Some(line) = file.sheet.row(dice.roll(file.sheet.len().max(1))).cloned() else {
                    continue;
                };
                log.push(format!("remove {}", line.name));
                file.remove(&line.name);
                if line.whose.is_none() {
                    let set = model
                        .spelled(at, &line.name)
                        .into_iter()
                        .map(|name| (name, None))
                        .collect();
                    model.step = Some((at, model.put(at, set)));
                }
            }
            4 | 5 if open.is_none() => {
                let any = file.undo();
                log.push(format!("undo {any}"));
                assert_eq!(
                    any,
                    model.step.as_ref().is_some_and(|(place, _)| *place == at),
                    "seed {seed}: {}",
                    log.join("; ")
                );
                if let Some((_, change)) = model.step.take_if(|_| any) {
                    let now = &model.file[at];
                    let same =
                        |(name, _, new): &(String, Option<String>, Option<String>)| now.get(name) == new.as_ref();
                    let back = change
                        .into_iter()
                        .filter(same)
                        .map(|(name, old, _)| (name, old))
                        .collect();
                    model.put(at, back);
                }
            }
            6 if open.is_none() && kind == Kind::Variables => {
                let mut pasted: Vec<(String, Option<String>)> = Vec::new();
                let mut text = String::new();
                for _ in 0..dice.roll(4) {
                    let (name, value) = (dice.one(&NAMES[..GOOD]), dice.one(&["1", "p q", "a\tb"]));
                    text += &format!("export {name}=\"{value}\"\r\n");
                    let name = model
                        .spelled(at, name)
                        .into_iter()
                        .next()
                        .unwrap_or_else(|| name.to_owned());
                    match pasted.iter_mut().find(|(known, _)| model.same(at, known, &name)) {
                        Some(known) => known.1 = Some(value.to_owned()),
                        None => pasted.push((name, Some(value.to_owned()))),
                    }
                }
                log.push(format!("paste {text:?}"));
                file.paste(&text);
                let change = model.put(at, pasted);
                if !change.is_empty() {
                    model.step = Some((at, change));
                }
            }
            8 => {
                // Another place under an open window too: an agent's command, a worktree that goes.
                file.at = dice.roll(model.file.len());
                log.push(format!("place {}", file.at));
                file.sync();
            }
            9 | 10 => {
                let place = dice.roll(model.file.len());
                let name = dice.one(&NAMES[..GOOD]).to_owned();
                let values = [&VALUES[..], &ODD[..]].concat();
                let value = match kind {
                    Kind::Variables => dice.one(&values),
                    Kind::Programs => dice.one(&["lazygit", "z \"b c\""]),
                };
                let value = (dice.roll(3) > 0).then(|| value.to_owned());
                if model.spelled(place, &name).iter().any(|known| *known != name) {
                    continue;
                }
                log.push(format!("outside {place} {name} {value:?}"));
                let spot = file.spots[place].clone();
                let there = model.file[place].contains_key(&name);
                match (&value, kind) {
                    (Some(value), Kind::Variables) => {
                        let of = For::Put {
                            of: there.then(|| name.clone()),
                            name: name.clone(),
                            value: Some(Secret::new(value)),
                        };
                        let write = Write { kind, spot, of };
                        file.text = change_sheet(&file.text, &read(&file.text), &write).expect("made").0;
                    }
                    (Some(value), Kind::Programs) => {
                        let to = crate::vm::config::Program::typed(&name, value).expect("a program");
                        let edit = match there {
                            true => crate::vm::config::ProgramEdit::Change { name: name.clone(), to },
                            false => crate::vm::config::ProgramEdit::Add(to),
                        };
                        file.text = change_program(&file.text, &edit).expect("made");
                    }
                    (None, _) if there => {
                        let write = Write {
                            kind,
                            spot,
                            of: For::Remove(name.clone()),
                        };
                        file.text = change_sheet(&file.text, &read(&file.text), &write).expect("made").0;
                    }
                    (None, _) => {}
                }
                model.put(place, vec![(name, value)]);
                file.sync();
            }
            11 => {
                let text = dice.one(&["", "a", "hunter"]);
                log.push(format!("search {text:?}"));
                file.sheet.search(text);
            }
            _ => {}
        }
        assert_eq!(
            values(&file),
            model.file,
            "seed {seed}: {}\n{}",
            log.join("; "),
            file.text
        );
        assert!(file.text.contains("# mine\n") && (kind == Kind::Programs || file.text.contains("# so")));
        let said = format!(
            "{:?} {} {:?}",
            file.sheet,
            file.told(),
            open.as_ref().map(|open| &open.edit)
        );
        assert!(!said.contains("hunter2"), "a secret is told");
    }
}

fn walks() -> u64 {
    let more = std::env::var("ZOOKEEPR_TEST_WALKS").ok();
    more.and_then(|walks| walks.parse().ok()).unwrap_or(50)
}

/// AC-CONFIG-27: the file changes by what he does and by nothing else.
#[test]
fn a_walk_over_the_variables_changes_what_he_changes() {
    for seed in 1..=walks() {
        walk(Kind::Variables, seed, 60);
    }
}

/// AC-CONFIG-28
#[test]
fn a_walk_over_the_programs_changes_what_he_changes() {
    for seed in 1..=walks() {
        walk(Kind::Programs, seed, 60);
    }
}
