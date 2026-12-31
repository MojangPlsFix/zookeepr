//! Random walks over the page against a plain model of the file: after each step the file holds what the model says, no more
//! and no less. The model knows only what the user typed and saw, and none of the code. `ZOOKEEPR_TEST_WALKS=<walks>` runs longer.

use super::*;

type Values = BTreeMap<String, String>;

/// Texts for the fields. The first ones are names that can be set.
const NAMES: [&str; 12] = [
    "A", "B", "PORT", "MY_TOKEN", "url", "N_1", "port", "PATH", "1x", "", "a b", "TERM",
];
const GOOD: usize = 7;
const VALUES: [&str; 9] = [
    "",
    "1",
    "two words",
    "é\u{4e2d}",
    "a\nb",
    "it's \"so\"",
    "$HOME # no",
    "\\t",
    "x=y",
];
/// What only a file or a paste can bring.
const ODD: [&str; 5] = ["\u{1b}[1m", "a\tb", "c\r\nd", "\u{7}", "\u{2028}"];
const COMMANDS: [&str; 6] = ["lazygit", "npm run dev", "a 'b c'", "a \"b", "", "x \"\""];

/// A small generator, the same for the same seed.
pub(super) struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 >> 8).unwrap_or(0) % sides
    }

    fn one<'a, T: ?Sized>(&mut self, of: &[&'a T]) -> &'a T {
        of[self.roll(of.len())]
    }
}

/// What he typed for one, by the field.
type Typed = (Option<String>, Option<String>);

/// One change of his: the names with their values before and after, and whether another one of that name came into force.
type Change = Vec<(String, Option<String>, Option<String>, bool)>;

/// The last steps, for a message.
fn last(log: &[String]) -> String {
    log[log.len().saturating_sub(16)..].join("; ")
}

struct Model {
    kind: Kind,
    /// The places are on Windows: there a name in capitals is the same as in small letters, but for those of all terminals.
    windows: bool,
    /// The command of a second program called `A`, while the first one is in force.
    second: Option<String>,
    /// The file, by place.
    file: Vec<Values>,
    drafts: BTreeMap<(usize, Option<String>), Typed>,
    changes: Vec<Vec<(Change, bool)>>,
    /// The last value of each that was there, as the fields go on showing it.
    was: BTreeMap<(usize, String), String>,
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

    /// The value of `name`, while the page has a line for it.
    fn line(&self, at: usize, name: &str) -> Option<&String> {
        let first = self.spelled(at, name).into_iter().next()?;
        (first == name).then(|| &self.file[at][name])
    }

    /// Whether `name` and `value` can be in the file for the one that is `of`.
    fn right(&self, at: usize, of: Option<&str>, name: &str, value: &str) -> bool {
        let free = self
            .spelled(at, name)
            .iter()
            .all(|known| of.is_some_and(|of| self.same(at, known, of)));
        free && match self.kind {
            Kind::Variables => NAMES[..GOOD].contains(&name),
            Kind::Programs => !name.is_empty() && !value.is_empty() && value != "a \"b",
        }
    }

    fn change(&mut self, at: usize, set: Vec<(String, Option<String>)>, paste: bool) {
        let mut change = Change::new();
        for (name, value) in set {
            // The command as one line, whatever quotes were typed.
            let value = value.map(|value| {
                if value == "a 'b c'" {
                    "a \"b c\"".to_owned()
                } else {
                    value
                }
            });
            let old = self.file[at].get(&name).cloned();
            if old != value {
                match &value {
                    Some(value) => drop(self.file[at].insert(name.clone(), value.clone())),
                    None => drop(self.file[at].remove(&name)),
                }
                let second = self.second.take_if(|_| name == "A" && value.is_none());
                if let Some(second) = &second {
                    self.file[at].insert(name.clone(), second.clone());
                }
                let came = second.is_some();
                change.push((name, old, second.or(value), came));
            }
        }
        if !change.is_empty() {
            self.changes[at].push((change, paste));
        }
    }

    /// The fields about `of` are left; `enter`: with that key.
    fn leave(&mut self, at: usize, of: Option<String>, enter: bool) {
        let key = (at, of.clone());
        let Some((name, value)) = self.drafts.get(&key).cloned() else {
            return;
        };
        let line = of
            .as_ref()
            .and_then(|of| Some((of.clone(), self.line(at, of)?.clone())));
        if of.is_none() && name.as_deref().unwrap_or("").is_empty() && value.as_deref().unwrap_or("").is_empty() {
            self.drafts.remove(&key);
            return;
        }
        if of.is_some() && line.is_none() && !enter {
            return;
        }
        let there = line.as_ref().map(|(name, _)| name.clone());
        let gone = || {
            of.as_ref()
                .and_then(|of| Some((of.clone(), self.was.get(&(at, of.clone()))?.clone())))
        };
        let (old_name, old_value) = line.or_else(gone).unwrap_or_default();
        let (name, value) = (name.unwrap_or(old_name), value.unwrap_or(old_value));
        let name = if self.kind == Kind::Programs {
            name.trim().to_owned()
        } else {
            name
        };
        if self.right(at, there.as_deref(), &name, &value) {
            let gone = there.filter(|there| *there != name);
            let gone = gone.map(|there| self.spelled(at, &there)).unwrap_or_default();
            let gone = gone.into_iter().filter(|gone| *gone != name).map(|gone| (gone, None));
            let mut set: Vec<_> = gone.collect();
            set.push((name, Some(value)));
            self.drafts.remove(&key);
            self.change(at, set, false);
        }
    }

    fn undo(&mut self, at: usize) {
        let Some((change, paste)) = self.changes[at].pop() else {
            return;
        };
        let same = |(name, _, new, _): &(String, Option<String>, Option<String>, bool)| {
            self.file[at].get(name) == new.as_ref()
        };
        let (mine, others): (Change, Change) = change.into_iter().partition(same);
        if paste || others.is_empty() {
            for (name, old, new, second) in mine {
                if second {
                    self.second = new;
                }
                match old {
                    Some(old) => drop(self.file[at].insert(name, old)),
                    None => drop(self.file[at].remove(&name)),
                }
            }
        }
    }
}

fn values(file: &File) -> Vec<Values> {
    let config = read(&file.text);
    if file.kind == Kind::Programs {
        let lines = config
            .programs
            .iter()
            .map(|program| (program.name.clone(), program.line()));
        return vec![lines.collect()];
    }
    let named = file
        .spots
        .iter()
        .map(|spot| spot.own(&config).cloned().unwrap_or_default());
    named
        .map(|named| {
            named
                .into_iter()
                .map(|(name, value)| (name, value.reveal().to_owned()))
                .collect()
        })
        .collect()
}

/// `by_hand`: the file has two of one name, a shortcut for a program that is not there, and the places are on Windows.
fn walk(kind: Kind, seed: u64, steps: usize, by_hand: bool) {
    let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let text = match kind {
        Kind::Variables => format!(
            "# mine\n[app]\nstart_at_login = false # so\n\n[variables]\nA = \"1\" # first\nMY_TOKEN = \"hunter2\"\n\n{}\nB = '''two\nlines'''\nPORT = \"x\\ty\"\n",
            dice.one(&[SHOP, "[project_variables.\"wsl:ubuntu:/shop/\"]"]),
        ),
        Kind::Programs => "# mine\n[[programs]]\nname = \"A\"\ncommand = [\"a\", \"b c\"]\n\n[[programs]]\nname = \"B\"\ncommand = \"b\"\n\n[keys]\n\"program.A\" = \"Ctrl+Shift+6\"\n".to_owned(),
    };
    let text = match kind {
        _ if !by_hand => text,
        Kind::Variables => text
            .replace("MY_TOKEN =", "port = \"low\"\nPORT = \"up\"\nMY_TOKEN =")
            .replace("PORT = \"x\\ty\"\n", "PORT = \"x\\ty\"\nport = \"low\"\n"),
        Kind::Programs => text.replace(
            "[keys]\n",
            "[[programs]]\nname = \"A\" # again\ncommand = \"second\"\n\n[keys]\n\"program.url\" = \"Ctrl+Shift+7\"\n",
        ),
    };
    let mut keys = read(&text).keys;
    let mut file = File::open(&text, kind, 0);
    file.spots = spots(by_hand);
    file.sync();
    let start = values(&file);
    let mut model = Model {
        kind,
        windows: by_hand,
        second: (by_hand && kind == Kind::Programs).then(|| "second".to_owned()),
        changes: vec![Vec::new(); start.len()],
        file: start,
        drafts: BTreeMap::new(),
        was: BTreeMap::new(),
    };
    let mut others = false;
    let mut log = Vec::new();
    for _ in 0..steps {
        let at = file.at;
        for (at, values) in model.file.iter().enumerate() {
            let now = values.iter().map(|(name, value)| ((at, name.clone()), value.clone()));
            model.was.extend(now);
        }
        // What he sees: the one the fields are about.
        let about = file.sheet.identity();
        let own = about
            .as_ref()
            .filter(|(.., wider)| !wider)
            .map(|(_, name, _)| name.clone());
        let step = dice.roll(18);
        file.stuck = matches!(step, 3..=9) && dice.roll(8) == 0;
        // A write that fails is made again by Enter, with nothing lost and nothing changed.
        let failing = file.stuck;
        let before = (
            model.file.clone(),
            model.drafts.clone(),
            model.changes.clone(),
            model.second.clone(),
        );
        match step {
            0..=2 => {
                let (field, text) = if dice.roll(2) == 0 {
                    (Field::Name, dice.one(&NAMES))
                } else {
                    (
                        Field::Value,
                        dice.one(if kind == Kind::Variables { &VALUES } else { &COMMANDS }),
                    )
                };
                log.push(format!("type {field:?} {text:?}"));
                let open = file.sheet.fields().is_some_and(|fields| fields.takes(field));
                file.typed(field, text);
                if let Some(key) = own.filter(|_| open) {
                    let line = key
                        .as_ref()
                        .and_then(|name| Some((name.clone(), model.line(at, name)?.clone())));
                    let draft = model.drafts.entry((at, key.clone())).or_default();
                    match field {
                        Field::Name => {
                            draft.0 = Some(text.to_owned()).filter(|text| line.as_ref().is_none_or(|l| l.0 != *text))
                        }
                        Field::Value => {
                            draft.1 = Some(text.to_owned()).filter(|text| line.as_ref().is_none_or(|l| l.1 != *text))
                        }
                    }
                    if line.is_some() && *draft == (None, None) {
                        model.drafts.remove(&(at, key));
                    }
                }
            }
            3 | 4 => {
                let how = if step == 3 { Leave::Enter } else { Leave::Away };
                log.push(format!("leave {how:?}"));
                file.leave(how);
                if let Some(key) = own {
                    model.leave(at, key, step == 3);
                }
            }
            5 | 6 if !file.sheet.is_empty() => {
                let to = dice.roll(file.sheet.len());
                log.push(format!("row {to} {:?}", file.sheet.label(to)));
                let write = file.sheet.go(to);
                let moved = file.sheet.identity() != about;
                file.write(write);
                if let Some(key) = own.filter(|_| moved) {
                    model.leave(at, key, false);
                }
            }
            7 => {
                log.push("add".to_owned());
                let new = file.sheet.is_new();
                file.add();
                if let Some(key) = own.filter(|_| !new) {
                    model.leave(at, key, false);
                }
                model.drafts.entry((at, None)).or_default();
            }
            8 => {
                log.push("remove or own".to_owned());
                let line = file
                    .sheet
                    .chosen_line()
                    .map(|line| (line.name.clone(), line.value.reveal().to_owned()));
                file.act();
                match (own, line) {
                    (Some(key), None) => drop(model.drafts.remove(&(at, key))),
                    (Some(key), Some(_)) => {
                        let name = key.clone().unwrap_or_default();
                        model.drafts.remove(&(at, key));
                        let all = model.spelled(at, &name).into_iter();
                        model.change(at, all.map(|name| (name, None)).collect(), false);
                    }
                    (None, Some((name, value))) => model.change(at, vec![(name, Some(value))], false),
                    (None, None) => {}
                }
            }
            9 | 10 => {
                log.push("undo".to_owned());
                if file.undo() {
                    model.undo(at);
                }
            }
            11 if kind == Kind::Variables => {
                let mut pasted = Vec::new();
                let mut text = String::new();
                for _ in 0..dice.roll(4) {
                    let (name, value) = (dice.one(&NAMES[..GOOD]), dice.one(&["1", "p q", "a\tb"]));
                    text += &format!("export {name}=\"{value}\"\r\n");
                    // One that is there keeps the way it is written, as does the first of two in the text.
                    let known = model.spelled(at, name).into_iter().next();
                    let name = known.unwrap_or_else(|| name.to_owned());
                    match pasted
                        .iter_mut()
                        .find(|(known, _): &&mut (String, _)| model.same(at, known, &name))
                    {
                        Some(known) => known.1 = Some(value.to_owned()),
                        None => pasted.push((name, Some(value.to_owned()))),
                    }
                }
                log.push(format!("paste {text:?}"));
                file.paste(&text);
                model.change(at, pasted, true);
            }
            12 => {
                file.at = dice.roll(model.file.len());
                log.push(format!("place {}", file.at));
                if file.at != at {
                    let write = file.sheet.take(Leave::Away);
                    file.sync();
                    file.write(write);
                    if let Some(key) = own {
                        model.leave(at, key, false);
                    }
                }
            }
            13 => {
                let text = dice.one(&["", "a", "hunter", "2"]);
                log.push(format!("search {text:?}"));
                file.sheet.search(text);
            }
            14 => {
                log.push("close and open".to_owned());
                let write = file.sheet.take(Leave::Away);
                file.write(write);
                let drafts = std::mem::take(&mut file.sheet).drafts();
                file.sheet = Sheet::new(file.data(), drafts);
                if let Some(key) = own {
                    model.leave(at, key, false);
                }
                model.changes = vec![Vec::new(); model.file.len()];
                keys = read(&file.text).keys;
            }
            15 => {
                log.push("escape".to_owned());
                file.sheet.take_back();
                if let Some(key) = own {
                    let blank = |typed: &Typed| {
                        typed.0.as_deref().unwrap_or("").is_empty() && typed.1.as_deref().unwrap_or("").is_empty()
                    };
                    if !(key.is_none() && model.drafts.get(&(at, None)).is_some_and(blank)) {
                        model.drafts.remove(&(at, key));
                    }
                }
            }
            16 | 17 => {
                // Somebody else, by hand or with a command; the page may hear of it only later.
                let place = dice.roll(model.file.len());
                let name = dice.one(&NAMES[..GOOD]).to_owned();
                let old = model.line(place, &name).cloned();
                if old.is_none() && !model.spelled(place, &name).is_empty() {
                    continue;
                }
                let value = match kind {
                    Kind::Variables if dice.roll(3) == 0 => dice.one(&ODD).to_owned(),
                    Kind::Variables => dice.one(&VALUES).to_owned(),
                    Kind::Programs => dice.one(&["lazygit", "z \"b c\""]).to_owned(),
                };
                let value = (dice.roll(3) > 0).then_some(value);
                log.push(format!("outside {place} {name} {value:?}"));
                others = true;
                let mut other = File::open(&file.text, kind, place);
                other.spots.clone_from(&file.spots);
                other.sync();
                let secret = value.as_ref().map(Secret::new);
                let of = match (&old, secret) {
                    (_, None) => For::Remove(name.clone()),
                    (old, value) => For::Fields {
                        draft: None,
                        of: old.as_ref().map(|_| name.clone()),
                        name: name.clone(),
                        value,
                    },
                };
                let write = other.sheet.write(of);
                other.write(Some(write));
                file.text = other.text;
                match value {
                    Some(value) => drop(model.file[place].insert(name, value)),
                    None => {
                        for name in model.spelled(place, &name) {
                            model.file[place].remove(&name);
                            if let Some(second) = model.second.take_if(|_| name == "A") {
                                model.file[place].insert(name, second);
                            }
                        }
                    }
                }
                file.sync();
            }
            _ => {}
        }
        if failing {
            assert_eq!(values(&file), before.0, "{}", last(&log));
            // What was typed is still there, and `Undo` too; what goes without a write went.
            file.stuck = false;
            (model.file, model.changes, model.second) = (before.0, before.2, before.3);
            for (key, typed) in before.1 {
                let kept = file
                    .sheet
                    .drafts
                    .contains_key(&(file.spots[key.0].id.clone(), key.1.clone()));
                if kept {
                    model.drafts.insert(key, typed);
                }
            }
            model.drafts.retain(|key, _| {
                file.sheet
                    .drafts
                    .contains_key(&(file.spots[key.0].id.clone(), key.1.clone()))
            });
        }
        assert_eq!(values(&file), model.file, "seed {seed}: {}\n{}", last(&log), file.text);
        let drafts: Vec<_> = file.sheet.drafts.keys().cloned().collect();
        let known = model
            .drafts
            .keys()
            .map(|(at, name)| (file.spots[*at].id.clone(), name.clone()));
        assert_eq!(drafts, known.collect::<Vec<_>>(), "seed {seed}: {}", last(&log));
        assert!(
            file.text.contains("# mine\n") && (kind == Kind::Programs || file.text.contains("# so")),
            "{}",
            file.text
        );
        for at in 0..file.sheet.len() {
            assert!(file.sheet.row(at).is_some());
        }
        assert!(
            file.sheet.fields().is_some() || file.sheet.is_empty() || !file.sheet.query().is_empty(),
            "seed {seed}: {} {:?}",
            last(&log),
            file.sheet
        );
        assert!(!format!("{:?} {}", file.sheet, file.told()).contains("hunter2"));
    }
    if !others && model.changes.iter().any(|changes| !changes.is_empty()) {
        // Nobody else was at it: everything since the page opened can be taken back.
        for at in 0..model.file.len() {
            file.at = at;
            file.sheet.search("");
            file.sync();
            while file.undo() {
                model.undo(at);
            }
            assert!(model.changes[at].is_empty());
        }
        assert_eq!(values(&file), model.file, "seed {seed}: {}", last(&log));
        assert_eq!(read(&file.text).keys, keys, "seed {seed}: {}", last(&log));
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
        walk(Kind::Variables, seed, 60, seed % 2 == 0);
    }
}

/// AC-CONFIG-28
#[test]
fn a_walk_over_the_programs_changes_what_he_changes() {
    for seed in 1..=walks() {
        walk(Kind::Programs, seed, 60, seed % 2 == 0);
    }
}
