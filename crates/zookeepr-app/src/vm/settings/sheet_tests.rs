use super::*;

/// The file of the tests: what is written into it, the list has.
struct File {
    sheet: Sheet,
}

fn line(name: &str, value: &str, whose: Option<&str>) -> Line {
    Line {
        name: name.to_owned(),
        value: Secret::new(value),
        hidden: is_private(name),
        whose: whose.map(str::to_owned),
    }
}

fn data(place: &str, lines: &[(&str, &str, Option<&str>)]) -> Data {
    Data {
        place: place.to_owned(),
        lines: lines
            .iter()
            .map(|(name, value, whose)| line(name, value, *whose))
            .collect(),
        ..Data::default()
    }
}

impl File {
    fn new() -> File {
        let lines = [
            ("API_TOKEN", "hunter2", None),
            ("EDITOR", "nvim", Some("all terminals")),
            ("PORT", "3000", None),
            ("URL", "http://a", None),
        ];
        File {
            sheet: Sheet::new(data("p", &lines), Drafts::new()),
        }
    }

    fn write(&mut self, write: Option<Write>) {
        let write = write.expect("a write");
        let mut now = self.sheet.data().clone();
        assert_eq!(write.place, now.place);
        for (name, value) in &write.changes {
            now.lines.retain(|line| line.whose.is_some() || line.name != *name);
            if let Some(value) = value {
                now.lines.retain(|line| line.name != *name);
                now.lines.push(line(name, value.reveal(), None));
            }
        }
        now.lines.sort_by_key(|line| line.name.to_uppercase());
        self.sheet.set(now);
        self.sheet.written(write, Ok(()));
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

    fn choose(&mut self, name: &str) {
        let at = self.names().iter().position(|known| known == name);
        let write = self.sheet.go(at.unwrap_or_else(|| panic!("no {name}")));
        assert_eq!(write, None, "nothing to write");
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
    assert_eq!(file.sheet.take(false), None, "nothing was typed");
    file.sheet.typed(Field::Value, "3001");
    file.sheet.typed(Field::Value, "3000");
    assert!(!file.sheet.is_typed(), "as it was");
    file.sheet.typed(Field::Value, "3001");
    let write = file.sheet.take(false);
    file.write(write);
    assert_eq!(file.chosen(), pair("PORT", "3001"));
    assert!(!file.sheet.is_typed());
    // Another name takes the place of the old one.
    file.sheet.typed(Field::Name, "WEB_PORT");
    let write = file.sheet.take(false).expect("a write");
    assert_eq!(write.changes.len(), 2);
    file.write(Some(write));
    assert_eq!(file.names(), ["API_TOKEN", "EDITOR", "URL", "WEB_PORT"]);
    assert_eq!(file.chosen(), pair("WEB_PORT", "3001"));
    file.sheet.typed(Field::Value, "9");
    assert!(file.sheet.take_back());
    assert_eq!(file.chosen(), pair("WEB_PORT", "3001"));
    assert!(!file.sheet.take_back());
}

#[test]
fn what_is_wrong_is_kept_and_said_and_not_written() {
    let mut file = File::new();
    file.choose("PORT");
    for (name, why) in [
        ("URL", "URL is here already."),
        ("PATH", "PATH is put together by your shell"),
        ("", "This is no name for a variable"),
        ("A B", "A B is no name for a variable"),
    ] {
        file.sheet.typed(Field::Name, name);
        assert_eq!(file.sheet.fields().and_then(|f| f.wrong), None, "not while he types");
        assert_eq!(file.sheet.take(false), None);
        let (field, said) = file.sheet.fields().and_then(|f| f.wrong).expect(name);
        assert!(field == Field::Name && said.starts_with(why), "{said}");
    }
    // Another row, another place and back: it is all there.
    file.choose("URL");
    assert_eq!(file.chosen(), pair("URL", "http://a"));
    let here = file.sheet.data().clone();
    file.sheet.set(data("", &[("PORT", "1", None)]));
    assert_eq!(file.chosen(), pair("PORT", "1"), "the same name of another place");
    file.sheet.set(here);
    file.choose("PORT");
    assert_eq!(file.chosen(), pair("A B", "3000"));
    assert!(matches!(file.sheet.row(2), Some(Row::Line(_, Some(draft))) if draft.wrong.is_some()));
    // It outlives the page.
    let (here, drafts) = (file.sheet.data().clone(), file.sheet.drafts());
    file.sheet = Sheet::new(here, drafts);
    file.choose("PORT");
    file.sheet.typed(Field::Name, "PORT_2");
    let write = file.sheet.take(false);
    file.write(write);
    assert_eq!(file.chosen(), pair("PORT_2", "3000"));
}

#[test]
fn a_file_that_cannot_be_written_loses_nothing() {
    let mut file = File::new();
    file.choose("URL");
    file.sheet.typed(Field::Value, "x");
    let write = file.sheet.take(false).expect("a write");
    file.sheet.choose(2);
    file.sheet
        .written(write, Err("Not saved: the disk is full.".to_owned()));
    file.sheet.choose(3);
    assert_eq!(file.chosen(), pair("URL", "x"));
    let wrong = file.sheet.fields().and_then(|f| f.wrong);
    assert_eq!(wrong, Some((Field::Value, "Not saved: the disk is full.")));
    // Typed on while it was written.
    let write = file.sheet.take(false).expect("again");
    file.sheet.typed(Field::Value, "xy");
    file.write(Some(write));
    assert_eq!(file.chosen(), pair("URL", "xy"));
    assert!(file.sheet.is_typed());
    // An unusable file leaves the fields to read.
    let locked = Data {
        locked: true,
        ..file.sheet.data().clone()
    };
    file.sheet.set(locked);
    assert_eq!(file.sheet.take(false), None);
    assert_eq!(file.sheet.act(), None);
    assert_eq!(file.sheet.paste(Some("A=1")), None);
    assert_eq!(file.chosen(), pair("URL", "xy"));
    assert!(!file.sheet.fields().expect("fields").open);
}

#[test]
fn a_new_one_is_written_once_it_has_a_name() {
    let mut file = File::new();
    file.sheet.add();
    assert_eq!((file.sheet.at(), file.sheet.len()), (Some(0), 5));
    assert_eq!(file.sheet.take(true), None);
    assert!(file.sheet.is_new(), "on to the value");
    file.sheet.typed(Field::Value, "1");
    assert_eq!(file.sheet.take(false), None);
    assert!(
        file.sheet.fields().is_some_and(|f| f.wrong.is_some()),
        "a value without a name is kept"
    );
    file.choose("URL");
    file.sheet.add();
    assert_eq!(file.chosen(), pair("", "1"), "there is one at a time");
    file.sheet.typed(Field::Name, "NEW");
    let write = file.sheet.take(false);
    file.write(write);
    assert_eq!((file.chosen(), file.sheet.len()), (pair("NEW", "1"), 5));
    // Without anything in it there is none.
    file.sheet.add();
    assert_eq!(file.sheet.take(false), None);
    assert_eq!((file.sheet.len(), file.chosen().0.as_str()), (5, "API_TOKEN"));
    file.sheet.add();
    file.sheet.typed(Field::Name, "X");
    assert_eq!(file.sheet.act(), None, "removed before it was there");
    assert_eq!(file.sheet.len(), 5);
}

#[test]
fn one_of_a_wider_place_becomes_one_of_this_place() {
    let mut file = File::new();
    file.choose("EDITOR");
    let fields = file.sheet.fields().expect("fields");
    assert!(!fields.open && fields.whose == Some("all terminals"));
    file.sheet.typed(Field::Value, "x");
    assert_eq!(file.chosen(), pair("EDITOR", "nvim"));
    let write = file.sheet.act();
    file.write(write);
    assert!(file.sheet.fields().is_some_and(|f| f.open && f.whose.is_none()));
    let write = file.sheet.act();
    file.write(write);
    let told = file.sheet.told().expect("told");
    assert!(told.text == "EDITOR removed." && told.can_undo());
    assert_eq!(file.chosen().0, "PORT", "the next one");
    let write = file.sheet.undo();
    file.write(write);
    assert_eq!(file.names(), ["API_TOKEN", "EDITOR", "PORT", "URL"]);
    assert_eq!(file.sheet.told(), None);
}

#[test]
fn a_paste_is_one_write_and_can_be_taken_back() {
    let mut file = File::new();
    let before = file.sheet.data().lines.clone();
    let write = file
        .sheet
        .paste(Some("PORT=1\r\nURL=http://a\r\nA=2\r\nEDITOR=code\r\nno\r\nB='3'\r\n"));
    assert_eq!(
        write.as_ref().map(|write| write.changes.len()),
        Some(4),
        "one is the same"
    );
    file.write(write);
    assert_eq!(
        file.sheet.told().map(|t| t.text.as_str()),
        Some("3 added, 1 replaced. Left out: line 5.")
    );
    assert_eq!(file.names(), ["A", "API_TOKEN", "B", "EDITOR", "PORT", "URL"]);
    let write = file.sheet.undo();
    file.write(write);
    // The wider one shows again once the file is read; the file of this test knows only this place.
    let left = |lines: &[Line]| {
        lines
            .iter()
            .filter(|line| line.name != "EDITOR")
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(left(&file.sheet.data().lines), left(&before));

    for (text, said) in [
        (None, NO_TEXT),
        (Some(" \n"), NO_TEXT),
        (Some("PORT=3000\n"), "Nothing new."),
        (Some("a\nb\nc"), "Nothing new. Left out: lines 1, 2 and 3."),
        (
            Some("a\n\n\n\n\n\nb\nc\nd\ne\nf\ng\nh\ni\nj"),
            "Nothing new. Left out: lines 1, 7, 8, 9, 10, 11, 12, 13 and 2 more.",
        ),
    ] {
        assert_eq!(file.sheet.paste(text), None);
        assert_eq!(file.sheet.told().map(|told| told.text.as_str()), Some(said));
        assert_eq!(file.sheet.undo(), None);
    }
    // Where capitals do not count there is one of each.
    let mut any = file.sheet.data().clone();
    any.any_case = true;
    file.sheet.set(any);
    let write = file.sheet.paste(Some("port=5\nq=1\nQ=2")).expect("a write");
    let names: Vec<&str> = write.changes.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["PORT", "q"]);
}

#[test]
fn a_program_is_a_name_and_a_command_that_reads() {
    // AC-CONFIG-28
    let mut programs = data("", &[("lazygit", "lazygit", None), ("Dev server", "npm run dev", None)]);
    programs.kind = Kind::Programs;
    let mut sheet = Sheet::new(programs, Drafts::new());
    assert_eq!((sheet.count().as_str(), sheet.label(1)), ("2 programs", "Dev server"));
    sheet.typed(Field::Name, " Dev server ");
    sheet.take(false);
    let wrong = |sheet: &Sheet| {
        sheet
            .fields()
            .and_then(|f| f.wrong)
            .map(|(field, why)| (field, why.to_owned()))
    };
    assert_eq!(
        wrong(&sheet),
        Some((Field::Name, "Dev server is here already.".to_owned()))
    );
    sheet.typed(Field::Name, "git token");
    sheet.typed(Field::Value, "lazygit 'x");
    assert_eq!(sheet.take(false), None);
    let open = "The command has a quote that is not closed.";
    assert_eq!(wrong(&sheet), Some((Field::Value, open.to_owned())));
    assert!(!sheet.fields().expect("fields").hidden, "its name is no variable's");
    sheet.typed(Field::Value, "lazygit 'x y'");
    let write = sheet.take(false).expect("a write");
    let to = Program::typed("git token", "lazygit 'x y'").expect("right");
    let change = ProgramEdit::Change {
        name: "lazygit".to_owned(),
        to,
    };
    assert_eq!(write.programs(), Ok(vec![change]));
    sheet.add();
    sheet.typed(Field::Name, "x");
    sheet.take(true);
    assert_eq!(wrong(&sheet), None, "its command comes next");
    sheet.take(false);
    assert_eq!(
        wrong(&sheet),
        Some((Field::Value, "The program needs a command.".to_owned()))
    );
    assert_eq!(sheet.paste(Some("A=1")), None);
}
