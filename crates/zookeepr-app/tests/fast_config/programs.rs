//! `[[programs]]` (AC-CONFIG-17): the entries, their shortcuts and what is wrong with one.

use zookeepr_app::vm::config::{Config, Program, Section, check};

use super::parse;

fn program(name: &str, command: &[&str]) -> Program {
    Program {
        name: name.to_owned(),
        command: command.iter().map(|&word| word.to_owned()).collect(),
    }
}

/// `text` as the file: its programs and problems.
fn read(text: &str) -> (Vec<Program>, Vec<String>) {
    let (config, problems) = parse(text).expect("parses");
    (config.programs, problems.iter().map(ToString::to_string).collect())
}

#[test]
fn a_command_is_a_list_or_a_line() {
    let (programs, problems) = read(
        "[[programs]]\nname = \" lazygit \"\ncommand = \"lazygit --use-config-dir 'my dir'\"\n\n\
         [[programs]]\ncommand = [\"npm\", \"run\", \"a b\", \"\"]\nname = \"Dev server\"\n[terminal]\nfont_size = 15\n",
    );
    assert_eq!(problems, [""; 0]);
    assert_eq!(
        programs,
        [
            program("lazygit", &["lazygit", "--use-config-dir", "my dir"]),
            program("Dev server", &["npm", "run", "a b", ""]),
        ]
    );
    let inline = read("programs = [{ name = \"a\", command = \"a\" }]\n");
    assert_eq!(inline, (vec![program("a", &["a"])], Vec::new()));
}

/// Each mistake says its line, leaves out its own entry alone and repeats nothing of a command.
#[test]
fn a_wrong_entry_is_left_out_alone() {
    let good = "[[programs]]\nname = \"a\"\ncommand = \"a\"\n";
    for (entry, line, shown) in [
        ("command = \"b\"", 4, "a program has no name. It is not in the menu."),
        (
            "name = 3\ncommand = \"b\"",
            5,
            "the name of a program must be a text in quotes. It is not in the menu.",
        ),
        (
            "name = \" \"\ncommand = \"b\"",
            5,
            "the name of a program must be a text in quotes. It is not in the menu.",
        ),
        (
            "name = \"b\"",
            5,
            "the program \"b\" has no command. It is not in the menu.",
        ),
        (
            "command = \"b\"\nname = \"a\"",
            6,
            "two programs are called \"a\". The first one has the name.",
        ),
        (
            "name = \"b\"\ncommand = \"secret 'x\"",
            6,
            "the command of \"b\" has a quote that is not closed. It is not in the menu.",
        ),
        (
            "name = \"b\"\ncommand = \" \"",
            6,
            "the command of \"b\" names no program. It is not in the menu.",
        ),
        (
            "name = \"b\"\ncommand = []",
            6,
            "the command of \"b\" names no program. It is not in the menu.",
        ),
        (
            "name = \"b\"\ncommand = [\"\", \"x\"]",
            6,
            "the command of \"b\" names no program. It is not in the menu.",
        ),
        (
            "name = \"b\"\ncommand = [\"secret\", 1]",
            6,
            "the command of \"b\" must be a list of texts such as [\"npm\", \"run\", \"dev\"]. It is not in the menu.",
        ),
        (
            "name = \"b\"\ncommand = true",
            6,
            "the command of \"b\" must be a text or a list of texts in quotes. It is not in the menu.",
        ),
    ] {
        let last = "\n[[programs]]\nname = \"c\"\ncommand = \"c\"\n";
        let (programs, problems) = read(&format!("{good}[[programs]]\n{entry}{last}"));
        assert_eq!(problems, [format!("config.toml, line {line}: {shown}")], "{entry}");
        assert_eq!(programs, [program("a", &["a"]), program("c", &["c"])], "{entry}");
    }
    // An unknown key alone does not cost the entry.
    let (programs, problems) = read(&format!("{good}cwd = \"/\"\n"));
    assert_eq!(programs, [program("a", &["a"])]);
    assert_eq!(
        problems,
        ["config.toml, line 4: there is no setting cwd in [[programs]]. It is ignored."]
    );
    let two = "a program must be written as [[programs]], in two brackets. It is ignored.";
    for text in ["[programs]\nname = \"a\"\ncommand = \"a\"\n", "programs = \"a\"\n"] {
        assert_eq!(
            read(text),
            (Vec::new(), vec![format!("config.toml, line 1: {two}")]),
            "{text}"
        );
    }
    let (programs, problems) = read("programs = [\"a\"]\n");
    assert_eq!(programs, []);
    assert_eq!(
        problems,
        ["config.toml, line 1: a program has no name. It is not in the menu."]
    );
}

/// `[keys]` takes `program.<name>` of the file's own programs like any other action, wherever the entry stands.
#[test]
fn a_program_takes_a_shortcut() {
    let text = "[keys]\n\"program.Dev server\" = \"Ctrl+Shift+6\"\n\"program.gone\" = \"Ctrl+Shift+7\"\n\
                [[programs]]\nname = \"Dev server\"\ncommand = \"x\"\n";
    let read = check(text, &Config::default(), &["tab.new"]).expect("parses");
    assert_eq!(read.config.keys["program.Dev server"], "Ctrl+Shift+6");
    let problems: Vec<String> = read.problems.iter().map(ToString::to_string).collect();
    assert_eq!(
        problems,
        ["config.toml, line 3: there is no action \"program.gone\". It is ignored."]
    );
    assert_eq!(
        Config::default().diff(&read.config).changed,
        [Section::Programs, Section::Keys]
    );
}
