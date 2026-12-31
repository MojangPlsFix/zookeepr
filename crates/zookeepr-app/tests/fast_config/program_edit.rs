//! One entry of `[[programs]]` changed in the text of `config.toml` or through the loader, every other byte kept
//! (AC-CONFIG-26).

use zookeepr_app::vm::config::{ChangeError, Program, ProgramEdit, TEMPLATE, Trigger, change_program};

use zookeepr_app::vm::env_look::Look;

use super::{FakeFs, file, started};

fn typed(name: &str, line: &str) -> Program {
    Program::typed(name, line).expect("a program")
}

fn add(name: &str, line: &str) -> ProgramEdit {
    ProgramEdit::Add(typed(name, line))
}

fn to(old: &str, name: &str, line: &str) -> ProgramEdit {
    ProgramEdit::Change {
        name: old.to_owned(),
        to: typed(name, line),
    }
}

fn remove(name: &str) -> ProgramEdit {
    ProgramEdit::Remove(name.to_owned())
}

/// `before` after `edit` must be `after`, to the byte, and with other line endings and a byte order mark too.
fn edits(before: &str, edit: &ProgramEdit, after: &str) {
    assert_eq!(change_program(before, edit).as_deref(), Ok(after), "{edit:?}\n{before}");
    if !before.contains('\n') {
        return;
    }
    let windows = |text: &str| format!("\u{feff}{}", text.replace('\n', "\r\n"));
    let edited = change_program(&windows(before), edit);
    assert_eq!(edited, Ok(windows(after)), "CRLF: {edit:?}\n{before}");
}

const TWO: &str = "# mine\n[[programs]] # git\nname = \"lazygit\" # the best\ncommand = \"lazygit\" # as it is\nx = nan\n\n\
                   # the server\n[[programs]]\ncommand = [\n  \"npm\", # node\n  \"run\",\n  \"dev\", # mode\n]\nname = 'Dev'\n\n\
                   [keys]\n\"program.Dev\" = \"Ctrl+Shift+6\" # quick\n\"tab.new\" = \"none\"\n";

#[test]
fn a_program_is_added_below_the_others() {
    edits(
        "",
        &add("top", "top -d 'a b'"),
        "[[programs]]\nname = \"top\"\ncommand = 'top -d \"a b\"'\n",
    );
    let top = "[[programs]]\nname = \"top\"\ncommand = \"top\"\n";
    let new = add("top", "top");
    edits("[terminal]", &new, &format!("[terminal]\n\n{top}"));
    edits("[terminal]\n", &new, &format!("[terminal]\n\n{top}"));
    edits(
        TWO,
        &new,
        &TWO.replace("name = 'Dev'\n", &format!("name = 'Dev'\n\n{top}")),
    );
    edits(TEMPLATE, &new, &format!("{TEMPLATE}\n{top}"));
    let item = "{ name = \"top\", command = \"top\" }";
    edits("programs = []\n", &new, &format!("programs = [{item}]\n"));
    let one = "{ name = \"a\", command = \"a\" }";
    edits(
        &format!("programs = [{one}]\n"),
        &new,
        &format!("programs = [{one}, {item}]\n"),
    );
}

/// The place, the comments and the form of the command stay, and the shortcut goes along with the name.
#[test]
fn a_program_is_changed_at_its_place() {
    edits(
        TWO,
        &to("lazygit", "Git", "lazygit --all"),
        &TWO.replace("name = \"lazygit\"", "name = \"Git\"")
            .replace("command = \"lazygit\"", "command = \"lazygit --all\""),
    );
    edits(TWO, &to("Dev", "Dev", "npm run dev"), TWO);
    edits(
        TWO,
        &to("Dev", "Dev server", "npm start dev --open"),
        &TWO.replace("'Dev'", "\"Dev server\"")
            .replace("\"program.Dev\"", "\"program.Dev server\"")
            .replace("\"run\"", "\"start\"")
            .replace("\"dev\", # mode\n", "\"dev\", # mode\n  \"--open\",\n"),
    );
    edits(
        TWO,
        &to("Dev", "Dev", "npm"),
        &TWO.replace("  \"run\",\n  \"dev\", # mode\n", ""),
    );
    let inline = "programs = [{ command = [\"a\", \"b\"], name = \"a\" }]\nkeys = { \"program.a\" = \"F6\", x = 1 }\n";
    edits(
        inline,
        &to("a", "b", "a c d"),
        "programs = [{ command = [\"a\", \"c\", \"d\"], name = \"b\" }]\nkeys = { \"program.b\" = \"F6\", x = 1 }\n",
    );
    // What was left under the new name gives way to the program's own.
    let left = "[[programs]]\nname = \"a\"\ncommand = \"a\"\n[keys]\n\"program.b\" = \"F5\"\n\"program.a\" = \"F6\"\n";
    let now = "[[programs]]\nname = \"b\"\ncommand = \"a\"\n[keys]\n\"program.b\" = \"F6\"\n";
    edits(left, &to("a", "b", "a"), now);
    let gone = |text: &str, line: &str| text.replace(line, "");
    let alone = gone(left, "\"program.a\" = \"F6\"\n");
    edits(&alone, &to("a", "b", "a"), &gone(now, "\"program.b\" = \"F6\"\n"));
}

#[test]
fn a_program_goes_with_its_shortcut() {
    let without = TWO.replace("\"program.Dev\" = \"Ctrl+Shift+6\" # quick\n", "# quick\n");
    let entry = TWO.find("[[programs]]\ncommand").expect("the entry");
    let end = TWO.find("\n[keys]").expect("the end");
    let cut = without.replace(&TWO[entry..end], "");
    edits(TWO, &remove("Dev"), &cut);
    let one = "{ name = \"a\", command = \"a\" }";
    edits(&format!("programs = [{one}]\n"), &remove("a"), "programs = []\n");
    let last = "[[programs]]\nname = \"a\"\ncommand = \"a\"\n\n[keys]\n\"program.a\" = \"F6\"\n";
    edits(last, &remove("a"), "[keys]\n");
}

fn looks(program: Program, icon: Option<&str>, color: Option<&str>) -> Program {
    let own = |text: Option<&str>| text.map(str::to_owned);
    program.with_look(Look {
        name: None,
        icon: own(icon),
        color: own(color),
    })
}

/// AC-CONFIG-29: a look is written beside the command, and only what changed of it.
#[test]
fn a_look_comes_and_goes_with_its_program() {
    let looked = |icon, color| ProgramEdit::Change {
        name: "a".to_owned(),
        to: looks(typed("a", "a"), icon, color),
    };
    let rocket = looks(typed("a", "a"), Some("md-rocket"), Some("teal"));
    let bare = "[[programs]]\nname = \"a\"\ncommand = \"a\"\n";
    let both = format!("{bare}icon = \"md-rocket\"\ncolor = \"teal\"\n");
    edits("", &ProgramEdit::Add(rocket.clone()), &both);
    let behind = "\n[terminal]\nfont_size = 15\n";
    let (bare, both) = (format!("{bare}{behind}"), format!("{both}{behind}"));
    edits(&bare, &looked(Some("md-rocket"), Some("teal")), &both);
    edits(&both, &looked(None, None), &bare);
    edits(
        &both,
        &looked(Some("md-owl"), None),
        &bare.replace("\n\n[", "\nicon = \"md-owl\"\n\n["),
    );
    let one = "programs = [{ name = \"a\", command = \"a\" }]\n";
    let two = "programs = [{ name = \"a\", command = \"a\", icon = \"md-rocket\", color = \"teal\" }]\n";
    edits(one, &looked(Some("md-rocket"), Some("teal")), two);
    edits(two, &looked(None, None), one);
    edits("programs = []\n", &ProgramEdit::Add(rocket), two);
    // A wrong one is the user's to mend, unless he chose another.
    let wrong = bare.replace("\n\n[", "\nicon = \"nope!\" # mine\n\n[");
    edits(&wrong, &looked(None, None), &wrong);
    edits(&wrong, &looked(Some("md-owl"), None), &wrong.replace("nope!", "md-owl"));
}

/// A wrong entry above is stepped over, and one of the same name is not the one meant.
#[test]
fn the_entry_that_counts_is_the_one_changed() {
    let wrong = "[[programs]]\nname = \"a\"\n\n";
    let right = "[[programs]]\nname = \"a\"\ncommand = \"a\"\n";
    edits(
        &format!("{wrong}{right}\n{right}"),
        &to("a", "a", "b"),
        &format!(
            "{wrong}{}\n{right}",
            right.replace("command = \"a\"", "command = \"b\"")
        ),
    );
}

/// The loader refuses what does not go with the file as it is now, and what it writes reads back.
#[test]
fn a_program_is_changed_through_the_loader() {
    let fs = FakeFs::default();
    fs.put(&file(), 1, TWO);
    let (mut loader, _) = started(&fs);
    for (edit, why) in [
        (add("Dev", "x"), "There is a program called Dev already"),
        (to("Dev", "lazygit", "x"), "There is a program called lazygit already"),
        (to("gone", "new", "x"), "gone is no longer in config.toml"),
        (remove("gone"), "gone is no longer in config.toml"),
    ] {
        let refused = Err(ChangeError::Refused(why.to_owned()));
        assert_eq!(loader.change_program(&edit), refused, "{edit:?}");
    }
    for (icon, color, why) in [
        (Some("a.png"), None, "The icon must be the full path of a picture"),
        (
            None,
            Some("nope"),
            "The color must be a colour such as \"teal\" or \"#7fb4ca\"",
        ),
    ] {
        let edit = ProgramEdit::Add(looks(typed("new", "x"), icon, color));
        assert_eq!(loader.change_program(&edit), Err(ChangeError::Refused(why.to_owned())));
    }
    assert_eq!(fs.text(&file()).as_deref(), Some(TWO));
    assert_eq!(loader.change_program(&to("Dev", "Dev", "npm run dev")), Ok(false));
    let odd = typed("Odd", r#"sh -c "it's" 'a "b"' "" "'"'"' \srv"#);
    assert_eq!(loader.change_program(&ProgramEdit::Add(odd.clone())), Ok(true));
    loader.check(Trigger::Action);
    assert_eq!(loader.config().programs[2], odd);
    fs.put(&file(), 9, "[terminal\n");
    let refused = loader.change_program(&remove("Dev"));
    assert!(matches!(refused, Err(ChangeError::NotSaved(_))), "{refused:?}");
}

#[test]
fn a_typed_program_needs_a_name_and_a_command() {
    for (name, line, why) in [
        (" ", "x", "The program needs a name"),
        ("x", " ", "The program needs a command"),
        ("x", "''", "The program needs a command"),
        ("x", "a 'b", "The command has a quote that is not closed"),
    ] {
        assert_eq!(Program::typed(name, line), Err(why.to_owned()), "{name} {line}");
    }
    let program = typed(" a ", "npm  run 'a b'");
    assert_eq!(
        (program.name.as_str(), program.line().as_str()),
        ("a", "npm run \"a b\"")
    );
}
