use super::*;
use crate::vm::config::sheets::change_sheet;
use crate::vm::config::{ChangeError, Config, change_program, check};
use crate::vm::edit::{Edit, ModalKey, Outcome, Stop};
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
    fn open(text: &str, kind: Kind, at: usize, windows: bool) -> File {
        let mut file = File {
            text: text.to_owned(),
            spots: spots(windows),
            at,
            kind,
            stuck: false,
            sheet: Sheet::default(),
        };
        file.sheet = Sheet::new(file.data());
        file
    }

    /// The project's own `API_TOKEN`, `PORT` and `URL`, and `EDITOR` of all terminals.
    fn new() -> File {
        let own = "API_TOKEN = \"hunter2\"\nPORT = \"3000\"\nURL = \"http://a\"\n";
        let text = format!("[variables]\nEDITOR = \"nvim\"\n\n{SHOP}\n{own}");
        File::open(&text, Kind::Variables, 1, false)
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

    fn made(&mut self, made: Result<String, ChangeError>) -> Result<(), String> {
        let result = match made {
            Ok(_) if self.stuck => Err("the disk is full".to_owned()),
            Ok(text) => {
                self.text = text;
                Ok(())
            }
            Err(ChangeError::Refused(why) | ChangeError::NotSaved(why)) => Err(why),
        };
        self.sync();
        result
    }

    /// The write is made, if there is one.
    fn write(&mut self, write: Option<Write>) {
        let Some(write) = write else { return };
        let mut did = Done::default();
        let made = change_sheet(&self.text, &read(&self.text), &write).map(|(text, done)| {
            did = done;
            text
        });
        let result = self.made(made).map(|()| did);
        self.sheet.written(&write, result);
    }

    /// The Edit window of the one called `name`, or of a new one.
    fn window(&self, name: Option<&str>) -> Edit {
        match self.kind {
            Kind::Variables => {
                let data = self.data();
                let line = data.lines.iter().find(|line| Some(line.name.as_str()) == name);
                assert_eq!(line.is_some(), name.is_some());
                Edit::variable(&data, line)
            }
            Kind::Programs => {
                let programs = read(&self.text).programs;
                Edit::program(programs.iter().find(|p| Some(p.name.as_str()) == name), &[], &[])
            }
        }
    }

    /// Its button; whether the window closes.
    fn save(&mut self, edit: &mut Edit) -> bool {
        let result = match edit.handle(ModalKey::Save) {
            Outcome::Stay => return false,
            Outcome::Close => return true,
            Outcome::Write(write) => {
                let made = change_sheet(&self.text, &read(&self.text), &write);
                self.made(made.map(|(text, _)| text))
            }
            Outcome::SaveProgram(save) => {
                let change = save.over(&read(&self.text).programs);
                let made = match change.refusal(&read(&self.text).programs) {
                    Some(why) => Err(ChangeError::Refused(why)),
                    None => Ok(change_program(&self.text, &change).expect("a form that can be changed")),
                };
                self.made(made)
            }
            other => panic!("{other:?}"),
        };
        match result {
            Ok(()) => true,
            Err(why) => {
                edit.refuse(why);
                false
            }
        }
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

    fn remove(&mut self, name: &str) {
        let write = self.sheet.remove(name);
        self.write(write);
    }

    fn paste(&mut self, text: &str) {
        let write = self.sheet.paste(Some(text));
        self.write(write);
    }

    fn undo(&mut self) -> bool {
        let write = self.sheet.undo();
        let any = write.is_some();
        self.write(write);
        any
    }

    fn told(&self) -> String {
        self.sheet.told().map(|told| told.text).unwrap_or_default()
    }
}

fn errors(edit: &Edit) -> [Option<&str>; 2] {
    [edit.error(), edit.second().and_then(|second| second.error.as_deref())]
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
}

#[test]
fn nothing_is_written_before_the_button() {
    let mut file = File::new();
    let before = file.text.clone();
    let mut edit = file.window(None);
    assert_eq!(
        (edit.title(), edit.primary(), edit.focus()),
        ("Add variable", "Add", Stop::Name)
    );
    assert!(!file.save(&mut edit));
    assert!(errors(&edit)[0].is_some_and(|why| why.starts_with("This ")));
    // A blank that nobody sees is none of the name.
    edit.set_name(" NEW ");
    // Enter goes on to the value that is missing, then it is the button.
    assert_eq!(errors(&edit), [None, None]);
    assert_eq!(edit.handle(ModalKey::Enter), Outcome::Stay);
    assert_eq!(edit.focus(), Stop::Second);
    edit.set_second("1\n2");
    assert_eq!(file.text, before);
    assert!(file.save(&mut edit));
    assert_eq!(
        read(&file.text).project_variables["wsl:Ubuntu:/shop"]["NEW"].reveal(),
        "1\n2"
    );
    // Nothing typed, nothing written, whatever became of the file meanwhile.
    let mut edit = file.window(Some("PORT"));
    assert_eq!((edit.title(), edit.primary()), ("Edit variable", "Save"));
    file.edit("3000", "4000");
    assert!(file.save(&mut edit));
    assert!(file.text.contains("PORT = \"4000\""));
}

#[test]
fn the_window_writes_to_the_one_it_was_opened_for() {
    let mut file = File::new();
    // Another name alone takes the value along that the file has by then.
    let mut edit = file.window(Some("PORT"));
    edit.set_name("PORT_2");
    file.edit("3000", "4000");
    file.at = 0;
    file.sync();
    assert!(file.save(&mut edit));
    let own = |file: &File| read(&file.text).project_variables["wsl:Ubuntu:/shop"].clone();
    assert!(!own(&file).contains_key("PORT") && own(&file)["PORT_2"].reveal() == "4000");
    file.at = 1;
    file.sync();
    // Gone meanwhile, or its new name is taken: it says so, and what was typed stays.
    let mut edit = file.window(Some("URL"));
    edit.set_second("b");
    file.edit("URL = \"http://a\"\n", "");
    let before = file.text.clone();
    assert!(!file.save(&mut edit) && file.text == before);
    assert_eq!(errors(&edit)[0], Some("URL is no longer in config.toml"));
    assert_eq!(edit.second().map(|second| second.now.reveal()), Some("b"));
    let mut edit = file.window(Some("PORT_2"));
    edit.set_name("API_TOKEN");
    assert!(!file.save(&mut edit) && file.text == before);
    assert_eq!(errors(&edit)[0], Some("API_TOKEN is here already"));
    file.stuck = true;
    edit.set_name("P");
    assert!(!file.save(&mut edit));
    assert_eq!(errors(&edit)[0], Some("the disk is full"));
}

#[test]
fn what_is_wrong_is_said_at_its_field() {
    let mut file = File::new();
    let mut edit = file.window(None);
    for (name, value, at) in [
        ("PATH", "x", 0),
        ("a b", "x", 0),
        ("1x", "", 0),
        ("BIG", &"x".repeat(200_000), 1),
    ] {
        edit.set_name(name);
        edit.set_second(value);
        assert!(!file.save(&mut edit), "{name}");
        assert!(errors(&edit)[at].is_some() && errors(&edit)[1 - at].is_none(), "{name}");
        assert_eq!(edit.focus(), [Stop::Name, Stop::Second][at]);
        edit.set_name("x");
        edit.set_second("x");
        assert_eq!(errors(&edit), [None, None], "typed on");
    }
}

#[test]
fn a_value_a_field_would_change_is_only_read() {
    let mut file = File::new();
    file.edit("\"http://a\"", "\"a\\tb\\u001b[1m\"");
    let mut edit = file.window(Some("URL"));
    let second = edit.second().expect("the value");
    assert!(second.fixed && second.note.contains("a tab"), "{}", second.note);
    edit.set_second("typed");
    edit.set_name("LINK");
    assert!(file.save(&mut edit));
    let own = &read(&file.text).project_variables["wsl:Ubuntu:/shop"];
    assert_eq!(own["LINK"].reveal(), "a\tb\u{1b}[1m");
}

#[test]
fn one_of_a_wider_place_becomes_one_of_this_place() {
    let mut file = File::new();
    let before = file.text.clone();
    let mut edit = file.window(Some("EDITOR"));
    assert_eq!((edit.primary(), edit.focus()), ("Change it here", Stop::Primary));
    assert_eq!(edit.second().map(|s| s.note.as_str()), Some("Set for all terminals."));
    assert!(file.sheet.remove("EDITOR").is_none(), "it is not this place's");
    // It is another window now, and still nothing is written.
    assert!(!file.save(&mut edit));
    assert_eq!(
        (edit.title(), edit.primary(), edit.focus()),
        ("Add variable", "Add", Stop::Second)
    );
    assert_eq!(file.text, before);
    assert!(file.save(&mut edit));
    assert_eq!(file.text, format!("{before}EDITOR = \"nvim\"\n"));
    // Without a field for the value the keyboard is on the button.
    let mut file = File::new();
    file.edit("nvim", "a\\tb");
    let mut edit = file.window(Some("EDITOR"));
    assert!(!file.save(&mut edit));
    assert_eq!((edit.primary(), edit.focus()), ("Add", Stop::Primary));
    assert!(file.save(&mut edit) && file.text.ends_with("EDITOR = \"a\\tb\"\n"));
}

#[test]
fn a_paste_is_one_write_and_can_be_taken_back() {
    let mut file = File::new();
    let before = file.text.clone();
    file.paste("A=1\nexport PORT=2\n# said\nB='x y'\nnonsense\n");
    assert_eq!(file.told(), "2 added, 1 replaced. Left out: line 5.");
    // Somebody else changes one of them.
    file.edit("A = \"1\"", "A = \"mine\"");
    assert!(file.undo());
    assert_eq!(file.told(), "Taken back. A was changed since and stays as it is.");
    assert_eq!(file.text, format!("{before}A = \"mine\"\n"));
    assert!(!file.undo(), "one step");
    for (text, told) in [
        ("", "There is no text to paste."),
        ("PORT=3000", "Nothing new."),
        ("a\nb\nc", "Nothing new. Left out: lines 1, 2 and 3."),
        ("PASS=#abc", "Nothing new. Left out, needs quotes: line 1."),
        (
            &"x\n".repeat(10),
            "Nothing new. Left out: lines 1, 2, 3, 4, 5, 6, 7, 8 and 2 more.",
        ),
    ] {
        file.paste(text);
        assert_eq!(file.told(), told);
    }
}

#[test]
fn a_removed_one_comes_back() {
    let mut file = File::new();
    let before = read(&file.text);
    file.remove("PORT");
    assert_eq!((file.told().as_str(), file.names().len()), ("PORT removed.", 3));
    // The step is the place's.
    file.at = 0;
    file.sync();
    assert!(!file.undo() && file.told().is_empty());
    file.at = 1;
    file.sync();
    assert!(file.undo());
    assert_eq!(read(&file.text).project_variables, before.project_variables);
    assert_eq!(file.sheet.line().map(|line| line.name.as_str()), Some("PORT"));
}

#[test]
fn the_section_of_the_file_is_the_one_that_is_changed() {
    let text = "[project_variables.\"wsl:ubuntu:/shop/\"]\nA = \"1\"\n";
    let mut file = File::open(text, Kind::Variables, 1, false);
    let mut edit = file.window(Some("A"));
    edit.set_second("2");
    assert!(file.save(&mut edit));
    assert_eq!(file.text, text.replace('1', "2"));
}

#[test]
fn what_is_no_variable_in_the_file_is_not_replaced() {
    let text = "[variables]\nA = 1.5\n";
    let mut file = File::open(text, Kind::Variables, 0, false);
    let mut edit = file.window(None);
    edit.set_name("A");
    edit.set_second("2");
    assert!(!file.save(&mut edit));
    assert!(errors(&edit)[0].is_some_and(|why| why.contains("can only be changed there")));
    file.paste("A=2");
    assert_eq!(file.text, text);
}

#[test]
fn for_all_terminals_two_spellings_are_two_variables() {
    // AC-CONFIG-27: the page is seen from Windows, and other systems get both.
    let text = "[variables]\nHTTP_PROXY = \"up\"\nURL = \"u\"\nhttp_proxy = \"down\"\n";
    let mut file = File::open(text, Kind::Variables, 0, true);
    assert_eq!(file.names(), ["HTTP_PROXY", "http_proxy", "URL"]);
    let note = |file: &File, name| file.window(Some(name)).second().map(|second| second.note.clone());
    assert_eq!(
        note(&file, "HTTP_PROXY").as_deref(),
        Some("On Windows it is used in place of http_proxy.")
    );
    assert_eq!(
        note(&file, "http_proxy").as_deref(),
        Some("On Windows HTTP_PROXY is used in its place.")
    );
    file.remove("http_proxy");
    assert_eq!(file.text, text.replace("http_proxy = \"down\"\n", ""));
    // In a project's place there is one of them.
    file.at = 1;
    file.sync();
    file.paste("Port=1\nPORT=2\nport=3");
    assert_eq!((file.names()[1].as_str(), file.told().as_str()), ("Port", "1 added."));
    assert!(file.text.contains("Port = \"3\""));
}

const PROGRAMS_FILE: &str = "[[programs]]\nname = \"A\"\ncommand = [\"one\", \"b c\"] # so\nicon = \"U+F0001\"\ncolor = \"clay\"\n\n[[programs]]\nname = \"B\"\ncommand = \"b\"\n\n[keys]\n\"program.A\" = \"Ctrl+Shift+6\"\n";

#[test]
fn a_program_is_a_name_and_a_command_that_reads() {
    // AC-CONFIG-28
    let mut file = File::open(PROGRAMS_FILE, Kind::Programs, 0, false);
    let mut edit = file.window(None);
    assert_eq!((edit.title(), edit.primary()), ("Add program", "Add"));
    for (name, line, wrong) in [
        ("", "x", [Some("The program needs a name."), None]),
        ("C", "", [None, Some("The program needs a command.")]),
        (
            "C",
            "a \"b",
            [None, Some("The command has a quote that is not closed.")],
        ),
        ("B", "x", [Some("There is a program called B already"), None]),
    ] {
        edit.set_name(name);
        edit.set_second(line);
        assert!(!file.save(&mut edit));
        assert_eq!((errors(&edit), file.text.as_str()), (wrong, PROGRAMS_FILE));
    }
    edit.set_name(" C ");
    edit.set_second("npm run 'my dev'");
    assert!(file.save(&mut edit));
    assert_eq!(file.names(), ["A", "B", "C"]);
    // Another name keeps the form of the command, the look and the shortcut.
    let mut edit = file.window(Some("A"));
    edit.set_name("AA");
    assert!(file.save(&mut edit));
    assert!(
        file.text.starts_with(&PROGRAMS_FILE.replace("\"A\"", "\"AA\"")[..90]),
        "{}",
        file.text
    );
    assert!(file.text.contains("\"program.AA\" = \"Ctrl+Shift+6\""));
}

#[test]
fn a_removed_program_comes_back_with_all_it_had() {
    let mut file = File::open(PROGRAMS_FILE, Kind::Programs, 0, false);
    let before = read(&file.text);
    file.remove("A");
    assert!(!file.text.contains("program.A"));
    assert!(file.undo());
    let (now, was) = (read(&file.text), before);
    assert_eq!((&now.programs[1], &now.keys), (&was.programs[0], &was.keys));
    // Of two with one name, a mistake the banner names, the first counts, and does so again.
    let two = format!("[[programs]]\nname = \"B\"\ncommand = \"first\"\n\n{PROGRAMS_FILE}");
    let mut file = File::open(&two, Kind::Programs, 0, false);
    file.remove("B");
    assert!(file.undo());
    let first = |text: &str| read(text).programs.into_iter().find(|program| program.name == "B");
    assert_eq!(first(&file.text), first(&two));
    assert!(file.text.contains("command = \"b\""), "the other one is still there");
    // Somebody else has put one there.
    file.remove("B");
    file.edit("command = \"b\"", "command = \"mine\"");
    let before = file.text.clone();
    assert!(file.undo());
    assert_eq!(
        (file.told().as_str(), &file.text),
        ("B was changed since and stays as it is.", &before)
    );
}
