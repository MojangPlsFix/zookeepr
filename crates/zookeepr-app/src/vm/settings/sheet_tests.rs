use super::*;
use crate::vm::config::sheets::change_sheet;
use crate::vm::config::{ChangeError, Config, check};
use crate::vm::programs;
use zookeepr_proto::variables::Place;

#[path = "sheet_walk_tests.rs"]
mod walk;

/// A `config.toml` and the page over it: what is written, the page reads again.
struct File {
    text: String,
    spots: Vec<Spot>,
    at: usize,
    kind: Kind,
    /// The file cannot be written.
    stuck: bool,
    sheet: Sheet,
}

const SHOP: &str = "[project_variables.\"wsl:Ubuntu:/shop\"]";

fn spots(windows: bool) -> Vec<Spot> {
    let spot = |id: &str, project: Option<&str>, worktree: Option<&str>| Spot {
        id: id.to_owned(),
        env: "wsl:Ubuntu".to_owned(),
        project: "shop".to_owned(),
        worktree: "login".to_owned(),
        place: Place {
            project: project.map(str::to_owned),
            worktree: worktree.map(str::to_owned),
        },
        windows,
    };
    vec![
        spot("", None, None),
        spot("p", Some("/shop"), None),
        spot("w", Some("/shop"), Some("/login")),
    ]
}

fn read(text: &str) -> Config {
    check(text, &Config::default(), &[]).expect("a file that reads").config
}

impl File {
    fn open(text: &str, kind: Kind, at: usize) -> File {
        let mut file = File {
            text: text.to_owned(),
            spots: spots(false),
            at,
            kind,
            stuck: false,
            sheet: Sheet::default(),
        };
        file.sheet = Sheet::new(file.data(), Drafts::new());
        file
    }

    /// The project's own `API_TOKEN`, `PORT` and `URL`, and `EDITOR` of all terminals.
    fn new() -> File {
        let own = "API_TOKEN = \"hunter2\"\nPORT = \"3000\"\nURL = \"http://a\"\n";
        let text = format!("[variables]\nEDITOR = \"nvim\"\n\n{SHOP}\n{own}");
        File::open(&text, Kind::Variables, 1)
    }

    fn data(&self) -> Data {
        let config = read(&self.text);
        match self.kind {
            Kind::Variables => {
                let spot = &self.spots[self.at];
                spot.data(&config.variables_of(&spot.env), false)
            }
            Kind::Programs => programs::data(&config.programs, false),
        }
    }

    fn sync(&mut self) {
        let data = self.data();
        self.sheet.set(data);
    }

    /// The write is made, if there is one.
    fn write(&mut self, write: Option<Write>) {
        let Some(write) = write else { return };
        let made = if self.stuck {
            Err(ChangeError::NotSaved("the disk is full".to_owned()))
        } else {
            change_sheet(&self.text, &read(&self.text), &write)
        };
        let result = made.map(|(text, done)| {
            self.text = text;
            done
        });
        self.sync();
        self.sheet.written(&write, result.map_err(|err| format!("{err:?}")));
    }

    fn edit(&mut self, from: &str, to: &str) {
        assert!(self.text.contains(from), "{from} in {}", self.text);
        self.text = self.text.replace(from, to);
        self.sync();
    }

    fn names(&self) -> Vec<String> {
        (0..self.sheet.len())
            .map(|at| self.sheet.label(at).to_owned())
            .collect()
    }

    fn chosen(&self) -> (String, String) {
        let fields = self.sheet.fields().expect("a chosen one");
        (fields.name.to_owned(), fields.value.to_owned())
    }

    fn wrong(&self) -> Option<(Field, String)> {
        let wrong = self.sheet.fields().and_then(|fields| fields.wrong);
        wrong.map(|(field, why)| (field, why.to_owned()))
    }

    fn choose(&mut self, name: &str) {
        let at = self.names().iter().position(|known| known == name);
        let write = self.sheet.go(at.unwrap_or_else(|| panic!("no {name}")));
        self.write(write);
    }

    fn typed(&mut self, field: Field, text: &str) {
        self.sheet.typed(field, text);
    }

    fn leave(&mut self, how: Leave) {
        let write = self.sheet.take(how);
        self.write(write);
    }

    fn act(&mut self) {
        self.sheet.aim();
        let write = self.sheet.act();
        self.write(write);
    }

    fn add(&mut self) {
        let write = self.sheet.add();
        self.write(write);
    }

    fn paste(&mut self, text: &str) {
        let write = self.sheet.paste(Some(text));
        self.write(write);
    }

    fn undo(&mut self) -> bool {
        let serial = self.sheet.told().and_then(|told| told.undo);
        let write = serial.and_then(|serial| self.sheet.undo(serial));
        let any = write.is_some();
        self.write(write);
        any
    }

    fn told(&self) -> String {
        self.sheet.told().map(|told| told.text).unwrap_or_default()
    }
}

fn pair(name: &str, value: &str) -> (String, String) {
    (name.to_owned(), value.to_owned())
}

#[test]
fn a_search_looks_into_names_and_values_but_the_hidden_ones() {
    // AC-CONFIG-27
    let mut file = File::new();
    assert_eq!(file.sheet.count(), "4 variables");
    for (text, found) in [
        ("po", &["PORT"][..]),
        ("HTTP", &["URL"]),
        ("hunter", &[]),
        ("token", &["API_TOKEN"]),
        (" ", &["API_TOKEN", "EDITOR", "PORT", "URL"]),
    ] {
        file.sheet.search(text);
        assert_eq!(file.names(), found, "{text}");
    }
    file.sheet.search("po");
    assert_eq!(file.sheet.count(), "1 of 4 variables");
    assert_eq!(file.sheet.at(), None, "the chosen one is not among them");
    assert_eq!(file.chosen().0, "API_TOKEN", "and stays chosen");
}

#[test]
fn what_is_typed_is_written_when_the_fields_are_left() {
    let mut file = File::new();
    file.choose("PORT");
    let before = file.text.clone();
    file.leave(Leave::Away);
    file.typed(Field::Value, "3001");
    file.typed(Field::Value, "3000");
    assert!(!file.sheet.is_typed(), "as it was");
    file.leave(Leave::Away);
    assert_eq!(file.text, before);
    file.typed(Field::Value, "3001");
    file.leave(Leave::Away);
    assert_eq!(
        (file.chosen(), file.told()),
        (pair("PORT", "3001"), "PORT changed.".to_owned())
    );
    // Another name takes the place of the old one.
    file.typed(Field::Name, "WEB_PORT");
    file.leave(Leave::Enter);
    assert_eq!(file.names(), ["API_TOKEN", "EDITOR", "URL", "WEB_PORT"]);
    assert_eq!(
        (file.chosen(), file.told()),
        (pair("WEB_PORT", "3001"), "PORT is now WEB_PORT.".to_owned())
    );
    file.typed(Field::Value, "9");
    assert!(file.sheet.take_back() && !file.sheet.take_back());
    assert_eq!(file.chosen(), pair("WEB_PORT", "3001"));
    // All of it can be taken back, one after the other.
    assert!(file.undo());
    assert_eq!(file.told(), "Taken back. Before that: PORT changed.");
    assert!(file.undo() && !file.undo());
    assert_eq!(
        (read(&file.text), file.told()),
        (read(&before), "Taken back.".to_owned())
    );
}

#[test]
fn what_is_wrong_is_kept_and_said_and_not_written() {
    let mut file = File::new();
    file.choose("PORT");
    let before = file.text.clone();
    for (name, why) in [
        ("URL", "URL is here already."),
        ("PATH", "PATH is put together by your shell"),
        ("", "This is no name for a variable"),
        ("A B", "A B is no name for a variable"),
    ] {
        file.typed(Field::Name, name);
        assert_eq!(file.wrong(), None, "not while he types");
        file.leave(Leave::Away);
        let (field, said) = file.wrong().expect(name);
        assert!(field == Field::Name && said.starts_with(why), "{said}");
    }
    // Another row, another place and back: it is all there.
    file.choose("URL");
    assert_eq!(file.chosen(), pair("URL", "http://a"));
    file.at = 0;
    file.sync();
    assert_eq!(file.chosen(), pair("EDITOR", "nvim"));
    file.at = 1;
    file.sync();
    file.choose("PORT");
    assert_eq!(file.chosen(), pair("A B", "3000"));
    // It outlives the page.
    let drafts = std::mem::take(&mut file.sheet).drafts();
    file.sheet = Sheet::new(file.data(), drafts);
    file.choose("PORT");
    assert_eq!(file.text, before);
    file.typed(Field::Name, "PORT_2");
    // Changed from outside meanwhile: only the name was typed, so only that is changed.
    file.edit("\"3000\"", "\"3005\"");
    file.leave(Leave::Away);
    assert_eq!(file.chosen(), pair("PORT_2", "3005"));
    // One too long for the system would keep every terminal from starting.
    file.typed(Field::Value, &"x".repeat(128 * 1024));
    file.leave(Leave::Enter);
    let (field, why) = file.wrong().expect("too long");
    assert!(
        field == Field::Value && why.starts_with("The value is too long: Linux"),
        "{why}"
    );
}

/// Round 6, 1: nobody typed anything, so nothing is written, whatever the values hold.
#[test]
fn a_value_a_field_would_change_is_only_read() {
    let odd = "\"\\t\\u001b[1m\\r\\n\\u2028\"";
    let mut file = File::open(
        &format!("[variables]\nA = {odd}\nB = \"x\\ny\"\nTAB = \"1\\t2\"\n"),
        Kind::Variables,
        0,
    );
    let before = file.text.clone();
    for (name, what) in [("A", Some("a tab")), ("B", None), ("TAB", Some("a tab"))] {
        file.choose(name);
        let fields = file.sheet.fields().expect(name);
        assert_eq!(
            (fields.odd, fields.takes(Field::Value)),
            ([None, what], what.is_none()),
            "{name}"
        );
        file.typed(Field::Value, "x");
        assert_eq!(file.sheet.is_typed(), what.is_none());
        file.sheet.take_back();
        file.leave(Leave::Away);
    }
    assert_eq!(file.text, before);
    // Its name can be changed, and the value goes along as it is.
    file.typed(Field::Name, "TABS");
    file.leave(Leave::Away);
    assert!(
        file.text.contains("TABS = \"1\\t2\"") && !file.text.contains("TAB ="),
        "{}",
        file.text
    );
    assert!(file.undo());
    file.choose("TAB");
    assert_eq!(spelled_out("1\t\u{1b}\n\u{2028}", true), "1\\t\\u{1b}\n\\u{2028}");
    // It can go, and comes back as it was.
    file.act();
    assert!(!file.text.contains("TAB"));
    assert!(file.undo());
    assert_eq!(read(&file.text), read(&before));
    // It says so of exactly the texts a field changes.
    for c in (0..0x2100).filter_map(char::from_u32) {
        let text = format!("a{c}b");
        for lines in [false, true] {
            let mut edit = if lines {
                crate::vm::text_edit::TextEdit::with_lines()
            } else {
                crate::vm::text_edit::TextEdit::default()
            };
            edit.set_text(&text);
            assert_eq!(
                edit.content() == text,
                super::odd(&text, lines).is_none(),
                "{c:?} {lines}"
            );
        }
    }
}

#[test]
fn a_file_that_cannot_be_written_loses_nothing() {
    let mut file = File::new();
    file.choose("URL");
    file.act();
    file.stuck = true;
    assert!(file.undo());
    let told = file.sheet.told().expect("told");
    assert!(told.error && told.undo.is_some(), "it can be tried again: {told:?}");
    file.stuck = false;
    assert!(file.undo());
    assert_eq!(file.chosen(), pair("URL", "http://a"));
    file.stuck = true;
    file.typed(Field::Value, "x");
    file.leave(Leave::Away);
    assert!(file.wrong().is_some());
    file.choose("PORT");
    file.stuck = false;
    file.choose("URL");
    assert_eq!(file.chosen(), pair("URL", "x"));
    file.leave(Leave::Enter);
    assert!(!file.sheet.is_typed() && file.text.contains("URL = \"x\""));
    // An unusable file leaves the fields to read.
    file.typed(Field::Value, "xy");
    let locked = Data {
        locked: true,
        ..file.data()
    };
    file.sheet.set(locked);
    file.sheet.aim();
    assert!(file.sheet.take(Leave::Enter).is_none() && file.sheet.act().is_none());
    assert!(file.sheet.paste(Some("A=1")).is_none());
    assert_eq!(file.chosen(), pair("URL", "xy"));
    assert!(!file.sheet.fields().expect("fields").open);
}

#[test]
fn a_new_one_is_written_once_it_has_a_name() {
    let mut file = File::new();
    let before = file.text.clone();
    file.add();
    assert_eq!((file.sheet.at(), file.sheet.len()), (Some(0), 5));
    file.leave(Leave::Name);
    assert!(file.sheet.is_new(), "on to the value");
    file.typed(Field::Value, "1");
    file.leave(Leave::Away);
    assert!(file.wrong().is_some(), "a value without a name is kept");
    file.choose("URL");
    file.add();
    assert_eq!(file.chosen(), pair("", "1"), "there is one at a time");
    file.typed(Field::Name, "NEW");
    file.leave(Leave::Away);
    assert_eq!((file.chosen(), file.sheet.len()), (pair("NEW", "1"), 5));
    assert!(file.undo());
    assert_eq!(file.text, before);
    // Without anything in it there is none.
    file.add();
    file.leave(Leave::Away);
    assert_eq!((file.sheet.len(), file.chosen().0.as_str()), (4, "API_TOKEN"));
    // `Remove` was pressed for the new one, which leaving it took away: not for the one that is chosen then.
    file.add();
    file.sheet.aim();
    file.leave(Leave::Away);
    let write = file.sheet.act();
    assert_eq!(write, None);
    file.add();
    file.typed(Field::Name, "X");
    file.act();
    assert_eq!((file.sheet.len(), file.text.clone()), (4, before));
}

#[test]
fn one_of_a_wider_place_becomes_one_of_this_place() {
    let mut file = File::new();
    let before = file.text.clone();
    file.choose("EDITOR");
    let fields = file.sheet.fields().expect("fields");
    assert!(!fields.open && fields.whose == Some("all terminals"));
    file.typed(Field::Value, "x");
    assert_eq!(file.chosen(), pair("EDITOR", "nvim"));
    file.act();
    assert!(file.sheet.fields().is_some_and(|f| f.open && f.whose.is_none()));
    file.typed(Field::Value, "vi");
    file.leave(Leave::Away);
    file.act();
    assert_eq!(
        (file.told().as_str(), file.chosen()),
        ("EDITOR removed.", pair("EDITOR", "nvim"))
    );
    while file.undo() {}
    assert_eq!(read(&file.text), read(&before));
}

#[test]
fn a_paste_is_one_write_and_can_be_taken_back() {
    let mut file = File::new();
    let before = file.text.clone();
    let text = "PORT=1\r\nURL=http://a\r\nA=2\r\nEDITOR=code\r\nno\r\nB='3'\r\n";
    file.paste(text);
    assert_eq!(file.told(), "3 added, 1 replaced. Left out: line 5.");
    assert_eq!(file.names(), ["A", "API_TOKEN", "B", "EDITOR", "PORT", "URL"]);
    // Round 6, 3: the same again changes nothing, and the way back stays.
    file.paste(text);
    let told = "Nothing new. Left out: line 5. Before that: 3 added, 1 replaced. Left out: line 5.";
    assert_eq!(file.told(), told);
    // What somebody else has changed since is not his.
    file.edit("A = \"2\"", "A = \"agent\"");
    assert!(file.undo());
    assert_eq!(file.told(), "Taken back. A was changed since and stays as it is.");
    assert_eq!(file.text.replace("A = \"agent\"\n", ""), before);
    for (text, said) in [
        ("PORT=3000\n", "Nothing new."),
        ("a\nb\nc", "Nothing new. Left out: lines 1, 2 and 3."),
        (
            "a\n\n\n\n\n\nb\nc\nd\ne\nf\ng\nh\ni\nj",
            "Nothing new. Left out: lines 1, 7, 8, 9, 10, 11, 12, 13 and 2 more.",
        ),
    ] {
        file.paste(text);
        assert_eq!(file.told(), said);
    }
    for text in [None, Some(" \n")] {
        assert_eq!(file.sheet.paste(text), None);
        assert_eq!(file.told(), NO_TEXT);
    }
    file.paste(&format!("\nLONG={}\nC=1", "x".repeat(200_000)));
    assert_eq!(file.told(), "1 added. Left out: line 2.");
}

/// The press on `Undo` leaves a field first: what that writes for the same one is the later step.
#[test]
fn a_step_waits_for_the_later_one_of_the_same() {
    let mut file = File::new();
    file.choose("PORT");
    file.typed(Field::Value, "1");
    file.leave(Leave::Away);
    let first = file.sheet.told().and_then(|told| told.undo).expect("a step");
    file.typed(Field::Value, "2");
    file.leave(Leave::Away);
    assert_eq!(file.sheet.undo(first), None);
    file.choose("URL");
    file.act();
    let write = file.sheet.undo(first + 1);
    file.write(write);
    assert!(
        file.text.contains("PORT = \"1\"") && !file.text.contains("URL"),
        "another one is no matter"
    );
    assert!(file.undo() && file.undo() && !file.undo());
    assert_eq!(file.names().len(), 4);
}

/// Round 6, 5: the section that is there is the one that is changed, however its folder and environment are written.
#[test]
fn the_section_of_the_file_is_the_one_that_is_changed() {
    for (header, windows) in [
        ("[project_variables.\"wsl:Ubuntu:/shop/\"]", false),
        ("[project_variables.\"wsl:ubuntu:/shop\"]", false),
        ("[project_variables.\"wsl:Ubuntu:/SHOP/\"]", true),
    ] {
        let mut file = File::open(&format!("{header} # mine\nA = \"1\"\nB = \"2\"\n"), Kind::Variables, 1);
        file.spots = spots(windows);
        file.sync();
        assert_eq!(file.names(), ["A", "B"], "{header}");
        file.typed(Field::Value, "3");
        file.leave(Leave::Away);
        file.choose("B");
        file.act();
        assert_eq!(file.text, format!("{header} # mine\nA = \"3\"\n"));
        file.act();
        assert!(file.undo() && file.undo());
        assert_eq!(
            (file.names().len(), file.text.matches('[').count()),
            (2, 1),
            "{}",
            file.text
        );
    }
}

/// What the page cannot show it does not write over.
#[test]
fn what_is_no_variable_in_the_file_is_not_replaced() {
    let text = format!("{SHOP}\nA = 1.5\nB = \"2\"\n");
    let mut file = File::open(&text, Kind::Variables, 1);
    assert_eq!(file.names(), ["B"]);
    file.add();
    file.typed(Field::Name, "A");
    file.leave(Leave::Away);
    assert!(
        file.wrong()
            .is_some_and(|(_, why)| why.contains("can only be changed there"))
    );
    file.paste("A=2");
    assert!(file.sheet.told().is_some_and(|told| told.error));
    assert_eq!(file.text, text);
    // On Windows one variable can stand there twice; both go, and both come back.
    let mut file = File::open(&format!("{SHOP}\nPORT = \"1\"\nport = \"2\"\n"), Kind::Variables, 1);
    file.spots = spots(true);
    file.sync();
    let before = file.text.clone();
    assert_eq!(file.names(), ["PORT"]);
    file.act();
    assert_eq!(file.text, format!("{SHOP}\n"));
    assert!(file.undo());
    assert_eq!(read(&file.text), read(&before));
}

/// Round 6, 4: somebody takes one out of the file while it is typed in.
#[test]
fn one_that_is_gone_keeps_what_was_typed_for_it() {
    let mut file = File::new();
    file.choose("PORT");
    let about = file.sheet.identity();
    file.typed(Field::Value, "3001");
    file.edit("PORT = \"3000\"\n", "");
    assert_eq!((file.sheet.identity(), file.chosen()), (about, pair("PORT", "3001")));
    assert_eq!(file.wrong(), Some((Field::Name, GONE.to_owned())));
    file.choose("URL");
    assert!(!file.text.contains("PORT"), "not put back by itself");
    file.choose("PORT");
    file.leave(Leave::Enter);
    assert!(file.text.contains("PORT = \"3001\"") && file.names().len() == 4);
    // Without anything typed another one is chosen, which the view hears from its identity.
    let about = file.sheet.identity();
    file.edit("PORT = \"3001\"\n", "");
    assert_ne!(file.sheet.identity(), about);
    // Taken out where the page has not seen it yet: his change does not bring it back either.
    file.choose("URL");
    file.typed(Field::Value, "x");
    file.text = file.text.replace("URL = \"http://a\"\n", "");
    file.leave(Leave::Enter);
    assert!(!file.text.contains("URL") && file.chosen() == pair("URL", "x"));
}

#[test]
fn a_program_is_a_name_and_a_command_that_reads() {
    // AC-CONFIG-28
    let text = "[[programs]]\nname = \"lazygit\"\ncommand = \"lazygit\"\n\n[[programs]]\nname = \"Dev server\"\ncommand = [\"npm\", \"run dev\"]\n\n[keys]\n\"program.lazygit\" = \"Ctrl+Shift+6\"\n";
    let mut file = File::open(text, Kind::Programs, 0);
    assert_eq!(
        (file.sheet.count().as_str(), file.sheet.label(1)),
        ("2 programs", "Dev server")
    );
    file.typed(Field::Name, " Dev server ");
    file.leave(Leave::Away);
    assert_eq!(
        file.wrong(),
        Some((Field::Name, "Dev server is here already.".to_owned()))
    );
    file.typed(Field::Name, "git token");
    file.typed(Field::Value, "lazygit 'x");
    file.leave(Leave::Away);
    let open = "The command has a quote that is not closed.";
    assert_eq!(file.wrong(), Some((Field::Value, open.to_owned())));
    assert!(
        !file.sheet.fields().expect("fields").hidden,
        "its name is no variable's"
    );
    assert_eq!(file.text, text);
    file.typed(Field::Value, "lazygit 'x y'");
    file.leave(Leave::Away);
    assert!(file.text.contains("\"program.git token\" = \"Ctrl+Shift+6\""));
    file.act();
    assert!(!file.text.contains("Ctrl+Shift+6") && file.sheet.len() == 1);
    file.add();
    file.typed(Field::Name, "x");
    file.leave(Leave::Name);
    assert_eq!(file.wrong(), None, "its command comes next");
    file.leave(Leave::Away);
    assert_eq!(
        file.wrong(),
        Some((Field::Value, "The program needs a command.".to_owned()))
    );
    file.act();
    assert_eq!(file.sheet.paste(Some("A=1")), None);
    assert!(file.undo() && file.undo() && !file.undo());
    let (now, was) = (read(&file.text), read(text));
    assert_eq!(now.keys, was.keys);
    assert_eq!(
        now.programs
            .iter()
            .filter(|program| was.programs.contains(program))
            .count(),
        2
    );
    // A shortcut that has another use by now stays there.
    file.choose("lazygit");
    file.act();
    file.text.push_str("\"program.Dev server\" = \"Ctrl+Shift+6\"\n");
    file.sync();
    assert!(file.undo());
    assert_eq!(read(&file.text).keys.len(), 1);
}

/// AC-CONFIG-29: the sheet shows no look and loses none.
#[test]
fn a_program_keeps_its_look_when_its_name_and_command_change() {
    let text = "[[programs]]\nname = \"git\"\ncommand = \"lazygit\"\nicon = \"md-git\"\ncolor = \"teal\"\n";
    let mut file = File::open(text, Kind::Programs, 0);
    file.choose("git");
    file.typed(Field::Name, "Git");
    file.leave(Leave::Away);
    let look = |file: &File| {
        let program = read(&file.text).programs[0].clone();
        (program.name.clone(), program.icon, program.color)
    };
    let teal = |name: &str| (name.to_owned(), Some("md-git".to_owned()), Some("teal".to_owned()));
    assert_eq!(look(&file), teal("Git"));
    assert!(file.undo());
    assert_eq!(look(&file), teal("git"));
}

#[test]
fn for_all_terminals_two_spellings_are_two_variables() {
    // AC-CONFIG-27: the page is seen from Windows, and other systems get both.
    let text = "[variables]\nHTTP_PROXY = \"up\"\nURL = \"u\"\nhttp_proxy = \"down\"\n";
    let mut file = File::open(text, Kind::Variables, 0);
    file.spots = spots(true);
    file.sync();
    assert_eq!(file.names(), ["HTTP_PROXY", "http_proxy", "URL"]);
    file.choose("HTTP_PROXY");
    assert_eq!(file.sheet.twin(), Some(("http_proxy", true)));
    file.choose("http_proxy");
    assert_eq!(file.sheet.twin(), Some(("HTTP_PROXY", false)));
    file.act();
    assert_eq!(file.text, text.replace("http_proxy = \"down\"\n", ""));
    assert_eq!(file.sheet.twin(), None);
    file.paste("url=v\nPASS=#abc\nURL=w");
    assert_eq!(file.told(), "1 added, 1 replaced. Left out, needs quotes: line 2.");
    // In a project's place there is one of them.
    file.at = 1;
    file.sync();
    file.paste("Port=1\nPORT=2\nport=3");
    assert_eq!((file.names()[1].as_str(), file.told().as_str()), ("Port", "1 added."));
    assert!(file.text.contains("Port = \"3\""));
}

#[test]
fn undo_brings_back_the_first_of_two_programs_with_one_name() {
    // AC-CONFIG-28: a mistake the banner names, and the first one counts.
    let first = "[[programs]]\nname = \"A\"\ncommand = \"one\"\n\n";
    let second = "# again\n[[programs]]\nname = \"A\"\ncommand = [\"two\"] # so\n";
    let text = format!("{first}{second}\n[keys]\n\"program.A\" = \"Ctrl+Shift+6\"\n");
    let mut file = File::open(&text, Kind::Programs, 0);
    file.act();
    assert_eq!(file.chosen(), pair("A", "two"));
    assert!(file.undo());
    assert_eq!(file.chosen(), pair("A", "one"));
    assert_eq!(file.told(), "Taken back.");
    assert!(file.text.contains("command = [\"two\"] # so\n") && file.text.contains("Ctrl+Shift+6"));
    // Likewise after another name.
    let before = file.text.clone();
    file.typed(Field::Name, "B");
    file.leave(Leave::Enter);
    assert_eq!(file.names(), ["B", "A"]);
    assert!(file.undo());
    assert_eq!(file.text, before);
}

#[test]
fn undo_leaves_a_shortcut_that_was_there_before() {
    let text = "[[programs]]\nname = \"A\"\ncommand = \"a\"\n\n[keys]\n\"program.git\" = \"Ctrl+Shift+6\" # mine\n";
    let mut file = File::open(text, Kind::Programs, 0);
    file.add();
    file.typed(Field::Name, "git");
    file.typed(Field::Value, "lazygit");
    file.leave(Leave::Enter);
    assert!(file.undo());
    assert_eq!(file.text, text);
    file.choose("A");
    file.typed(Field::Name, "git");
    file.leave(Leave::Enter);
    assert!(file.undo());
    assert_eq!(read(&file.text).keys, read(text).keys);
}
