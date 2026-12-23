//! One key changed in the text of `config.toml`, every other byte kept (AC-CONFIG-08).

use toml::Value;
use zookeepr_app::vm::config::{Config, EditError, Key, TEMPLATE, change, keys};

fn key<'a>(table: &'a str, name: &'a str) -> Key<'a> {
    Key { table, name }
}

fn value(text: &str) -> Value {
    format!("v = {text}")
        .parse::<toml::Table>()
        .expect("a value")
        .remove("v")
        .expect("v")
}

/// `before` with `table.name` set to `to` (none: reset) must be `after`, to the byte, and with other line endings and a
/// byte order mark too.
fn edits(before: &str, (table, name): (&str, &str), to: Option<&str>, after: &str) {
    let to = to.map(value);
    let edited = |text: &str| change(text, key(table, name), to.as_ref());
    assert_eq!(edited(before).as_deref(), Ok(after), "{before}");
    // A text without a line break says nothing about its line endings.
    if !before.contains('\n') {
        return;
    }
    let windows = |text: &str| format!("\u{feff}{}", text.replace('\n', "\r\n"));
    assert_eq!(edited(&windows(before)), Ok(windows(after)), "CRLF: {before}");
}

const FONT: (&str, &str) = ("terminal", "font_size");
const POLL: (&str, &str) = ("usage.claude", "poll");
const HIDDEN: (&str, &str) = ("environments", "hidden");

#[test]
fn a_set_key_changes_its_value_alone() {
    edits(
        "# mine\n\n[terminal]   # look\n  font_size=15  # big\nwhat = 1\n\n[x]\ny = nan\n",
        FONT,
        Some("16"),
        "# mine\n\n[terminal]   # look\n  font_size=16  # big\nwhat = 1\n\n[x]\ny = nan\n",
    );
    edits(
        "terminal.font_size = 15\n",
        FONT,
        Some("16"),
        "terminal.font_size = 16\n",
    );
    edits(
        "terminal = { font_size = 15 }\n",
        FONT,
        Some("16"),
        "terminal = { font_size = 16 }\n",
    );
    edits(
        "usage = { claude = { poll = true, x = 1 } }",
        POLL,
        Some("false"),
        "usage = { claude = { poll = false, x = 1 } }",
    );
}

#[test]
fn a_new_key_goes_below_the_others_of_its_section() {
    edits(
        "[terminal]\nline_height = 1.2 # tall\n\n# about y\n[x]\ny = 1\n",
        FONT,
        Some("16"),
        "[terminal]\nline_height = 1.2 # tall\nfont_size = 16\n\n# about y\n[x]\ny = 1\n",
    );
    // Directly below the comments that belong to the header.
    edits(
        "[terminal]\n# big ones\n\n# about x\n[x]\n",
        FONT,
        Some("16"),
        "[terminal]\n# big ones\nfont_size = 16\n\n# about x\n[x]\n",
    );
    edits("[terminal]", FONT, Some("16"), "[terminal]\nfont_size = 16");
    edits(
        "[terminal]\nx = 1",
        FONT,
        Some("16"),
        "[terminal]\nx = 1\nfont_size = 16",
    );
    edits(
        "[usage]\nclaude.enabled = false\ncodex.enabled = true\n",
        POLL,
        Some("false"),
        "[usage]\nclaude.enabled = false\nclaude.poll = false\ncodex.enabled = true\n",
    );
    edits(
        "[usage]\nclaude.enabled = false\n[x]\n",
        ("usage", "show_remaining"),
        Some("true"),
        "[usage]\nclaude.enabled = false\nshow_remaining = true\n[x]\n",
    );
    edits("terminal = {}\n", FONT, Some("16"), "terminal = { font_size = 16 }\n");
    edits(
        "terminal = { line_height = 2 }\n",
        FONT,
        Some("16"),
        "terminal = { line_height = 2, font_size = 16 }\n",
    );
    // An action id needs its quotes.
    edits(
        "[keys]\n\"tab.close\" = \"none\"\n",
        ("keys", "tab.new"),
        Some("\"Ctrl+Shift+Y\""),
        "[keys]\n\"tab.close\" = \"none\"\n\"tab.new\" = \"Ctrl+Shift+Y\"\n",
    );
}

#[test]
fn a_new_section_goes_to_the_end() {
    edits("", FONT, Some("16"), "[terminal]\nfont_size = 16\n");
    edits(
        "[x]\ny = 1",
        FONT,
        Some("16"),
        "[x]\ny = 1\n\n[terminal]\nfont_size = 16\n",
    );
    // Only a part of it has a header yet.
    edits(
        "[usage.claude]\npoll = true\n",
        ("usage", "show_remaining"),
        Some("true"),
        "[usage.claude]\npoll = true\n\n[usage]\nshow_remaining = true\n",
    );
}

#[test]
fn a_reset_takes_the_key_and_leaves_the_comments() {
    edits(
        "[terminal]\n# why\nfont_size = 15\nx = 1\n",
        FONT,
        None,
        "[terminal]\n# why\nx = 1\n",
    );
    edits("[terminal]\nfont_size = 15 # big\n", FONT, None, "[terminal]\n# big\n");
    edits("terminal.font_size = 15\nx = 1\n", FONT, None, "x = 1\n");
    edits("terminal = { font_size = 15 }\n", FONT, None, "terminal = {  }\n");
    edits(
        "terminal = { font_size = 15, x = 1 }\n",
        FONT,
        None,
        "terminal = { x = 1 }\n",
    );
    edits(
        "terminal = { x = 1, font_size = 15 }\n",
        FONT,
        None,
        "terminal = { x = 1 }\n",
    );
    for unset in [
        "[terminal]\nx = 1\n",
        "[x]\n",
        "terminal = { x = 1 }\n",
        "terminal.x = 1\n",
    ] {
        edits(unset, FONT, None, unset);
    }
}

/// The page's list changes by one environment; what else stands in the brackets stays.
#[test]
fn a_list_changes_by_an_item() {
    for (before, to, after) in [
        ("hidden = []", "[\"wsl:A\"]", "hidden = [\"wsl:A\"]"),
        (
            "hidden = [\"wsl:A\"]",
            "[\"wsl:A\", \"wsl:B\"]",
            "hidden = [\"wsl:A\", \"wsl:B\"]",
        ),
        ("hidden = ['wsl:A', 'b', 'c']", "[\"b\", \"c\"]", "hidden = ['b', 'c']"),
        (
            "hidden = ['wsl:A', 'b', 'c']",
            "[\"wsl:A\", \"b\"]",
            "hidden = ['wsl:A', 'b']",
        ),
        ("hidden = ['wsl:A']", "[]", "hidden = []"),
        (
            "hidden = [\n  'a', # one\n  'b'  # two\n]",
            "[\"a\", \"b\", \"c\"]",
            "hidden = [\n  'a', # one\n  'b',  # two\n  \"c\",\n]",
        ),
        (
            "hidden = [\n  'a', # one\n  'b', # two\n]",
            "[\"b\"]",
            "hidden = [\n  'b', # two\n]",
        ),
        (
            "hidden = [\n  'a', # one\n  'b', # two\n]",
            "[\"a\"]",
            "hidden = [\n  'a', # one\n]",
        ),
        // Two on a line of several.
        ("hidden = [\n  'a', 'b',\n]", "[\"b\"]", "hidden = [\n  'b',\n]"),
        ("hidden = [\n  'a', 'b',\n]", "[\"a\"]", "hidden = [\n  'a',\n]"),
        // With a comma behind the last one, also when nothing is left.
        ("hidden = ['a',]", "[]", "hidden = []"),
        ("hidden = [ 'a' , ]", "[]", "hidden = [ ]"),
        ("hidden = ['a', 'b',]", "[\"a\"]", "hidden = ['a',]"),
        // The comments between two items stay, whichever goes.
        (
            "hidden = ['a', # one\n  # two, b\n  'b']",
            "[\"b\"]",
            "hidden = [ # one\n  # two, b\n  'b']",
        ),
        (
            "hidden = ['a',\n  # two\n  'b',\n]",
            "[\"b\"]",
            "hidden = [\n  # two\n  'b',\n]",
        ),
        ("hidden = ['a', # one\n  'b']", "[\"a\"]", "hidden = ['a', # one\n  ]"),
        ("hidden = ['a',\n  'b']", "[\"a\"]", "hidden = ['a']"),
        // Every one that is gone, the rest as it was.
        ("hidden = ['a', 'a', 'b']", "[\"b\"]", "hidden = ['b']"),
        (
            "hidden = [\n  'a', # one\n  'b', # two\n  'a',\n  # end\n]",
            "[\"b\"]",
            "hidden = [\n  'b', # two\n  # end\n]",
        ),
        ("hidden = ['a', 'b']", "[\"a\", \"b\"]", "hidden = ['a', 'b']"),
        ("hidden = ['a', 'b']", "[\"b\", \"a\"]", "hidden = [\"b\", \"a\"]"),
        // The first one: nothing in the brackets goes.
        ("hidden = [ ]", "[\"a\"]", "hidden = [\"a\"]"),
        ("hidden = [\n]", "[\"a\"]", "hidden = [\n  \"a\",\n]"),
        (
            "hidden = [\n    # none, 'yet'\n\n  ]",
            "[\"a\"]",
            "hidden = [\n    # none, 'yet'\n\n    \"a\",\n  ]",
        ),
        (
            "  hidden = [ # none\n  ]",
            "[\"a\"]",
            "  hidden = [ # none\n    \"a\",\n  ]",
        ),
        (
            "hidden = ['a']",
            "[\"a\", \"b\", \"c\"]",
            "hidden = [\"a\", \"b\", \"c\"]",
        ),
        // Not a list yet, or more than one new: written anew.
        ("hidden = 'a'", "[\"b\"]", "hidden = [\"b\"]"),
        ("hidden = ['a']", "[\"b\"]", "hidden = [\"b\"]"),
    ] {
        let section = |line: &str| format!("[environments]\n{line}\nx = 1\n");
        edits(&section(before), HIDDEN, Some(to), &section(after));
    }
}

/// Every key of the template becomes real at its place and a comment again, on Windows line endings too.
#[test]
fn a_template_line_becomes_the_key_at_its_place_and_back() {
    let defaults = toml::Table::try_from(Config::default()).expect("defaults");
    for setting in keys::SETTINGS {
        let (table, name) = setting.path.rsplit_once('.').expect("a section");
        let default = setting
            .path
            .split('.')
            .fold(Value::Table(defaults.clone()), |value, part| value[part].clone());
        for text in [
            TEMPLATE.to_owned(),
            format!("\u{feff}{}", TEMPLATE.replace('\n', "\r\n")),
        ] {
            let set = change(&text, key(table, name), Some(&default)).expect(setting.path);
            // The template's line, without its `#`: one byte less, nothing else.
            assert_eq!(set.len() + 1, text.len(), "{}", setting.path);
            let at = set
                .bytes()
                .zip(text.bytes())
                .position(|(a, b)| a != b)
                .expect("a change");
            assert_eq!(&text[at..at + 1], "#", "{}", setting.path);
            assert_eq!(set[at..], text[at + 1..], "{}", setting.path);
            assert_eq!(change(&set, key(table, name), None), Ok(text), "{}", setting.path);
        }
    }
}

#[test]
fn only_an_untouched_template_line_is_taken_or_restored() {
    let first = TEMPLATE.lines().next().expect("a first line");
    // The next section, whatever its kind, is not this one's.
    edits(
        "[terminal]\n[[x]]\n#font_size = 13\n",
        FONT,
        Some("16"),
        "[terminal]\nfont_size = 16\n[[x]]\n#font_size = 13\n",
    );
    // The user's own note, and a line of a text that only looks like the template's.
    edits(
        &format!("{first}\n[terminal]\n#font_size = 14\n"),
        FONT,
        Some("16"),
        &format!("{first}\n[terminal]\n#font_size = 14\nfont_size = 16\n"),
    );
    let text = "[terminal]\nx = \"\"\"\n#font_size = 13\n\"\"\"\n";
    assert_eq!(
        change(text, key("terminal", "font_size"), Some(&value("16"))),
        Ok(format!("{text}font_size = 16\n"))
    );
    // A comment behind the template's line stays behind the key.
    edits(
        "[terminal]\n#font_size = 13  # px\n",
        FONT,
        Some("16"),
        "[terminal]\nfont_size = 16  # px\n",
    );
    edits(
        &format!("{first}\n[terminal]\nfont_size = 16  # px\n"),
        FONT,
        None,
        &format!("{first}\n[terminal]\n#font_size = 13  # px\n"),
    );
    // The default is still there: no second one. In another section it does not count.
    edits(
        &format!("{first}\n[terminal]\n#font_size = 13\nfont_size = 16\n"),
        FONT,
        None,
        &format!("{first}\n[terminal]\n#font_size = 13\n"),
    );
    edits(
        &format!("{first}\n[terminal]\nfont_size = 16\n[x]\n#font_size = 13\n"),
        FONT,
        None,
        &format!("{first}\n[terminal]\n#font_size = 13\n[x]\n#font_size = 13\n"),
    );
}

#[test]
fn a_file_that_does_not_parse_or_place_the_key_is_not_changed() {
    let sixteen = value("16");
    let set = |text| change(text, key("terminal", "font_size"), Some(&sixteen));
    let Err(EditError::Unparsable(why)) = set("[x]\n[terminal\n") else {
        panic!("a broken file")
    };
    assert_eq!(why.line, Some(2));
    // The section is a number, or a list of sections, or its keys are in a form the edit would break.
    for text in ["terminal = 3\n", "[[terminal]]\nx = 1\n", "terminal.a.b = 1\n"] {
        assert_eq!(set(text), Err(EditError::ByHand), "{text}");
    }
    // What is left would not parse: a comma first.
    let one = value("[\"b\"]");
    let list = "[environments]\nhidden = [\n  'a'\n  , 'b'\n]\n";
    let hidden = key("environments", "hidden");
    assert_eq!(change(list, hidden, Some(&one)), Err(EditError::ByHand));
    let poll = |text| change(text, key("usage.claude", "poll"), Some(&Value::Boolean(false)));
    for text in ["usage = { x = 1 }\n", "usage.claude = 1\n"] {
        assert_eq!(poll(text), Err(EditError::ByHand), "{text}");
    }
}
