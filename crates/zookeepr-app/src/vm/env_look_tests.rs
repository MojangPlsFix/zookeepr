use zookeepr_proto::model::{EnvPath, ServerKey};

use super::*;
use crate::vm::config::servers::{Step, apply};
use crate::vm::config::{TEMPLATE, check};

const FILE: &str = "\
# mine
[environments]
hidden = [\"wsl:Old\"] # gone

[servers.build] # the big one
destination = \"dev@build\"

[log]
level = \"warn\"
";

fn config(text: &str) -> Config {
    let checked = check(text, &Config::default(), &[]).expect("the file");
    assert_eq!(checked.problems, []);
    checked.config
}

fn told(text: &str) -> Vec<String> {
    let checked = check(text, &Config::default(), &[]).expect("the file");
    checked.problems.iter().map(ToString::to_string).collect()
}

fn icon(text: &str) -> Option<Choice<Icon>> {
    Some(Choice::Set(Icon::Nf(text.into())))
}

/// `text` after `change` of environment `id`, and what the file says of it then.
#[track_caller]
fn changed(text: &str, id: &str, change: &EnvEdit) -> (String, Look) {
    let now = config(text);
    let steps = now.listed(text).change(id, change).expect("a change");
    let text = apply(text, &steps, &now.environments).expect("a file");
    let look = config(&text).look(id);
    (text, look)
}

#[test]
fn an_environment_gets_a_section_and_loses_it_with_its_last_key() {
    let all = EnvEdit {
        name: Some(Some(" Work ".into())),
        icon: icon("U+F03D2"),
        color: Some(Choice::Set("teal".into())),
        address: None,
    };
    let none = EnvEdit {
        name: Some(None),
        icon: Some(Choice::Clear),
        color: Some(Choice::Clear),
        address: None,
    };
    let look = Look {
        name: Some("Work".into()),
        icon: Some("U+F03D2".into()),
        color: Some("teal".into()),
    };
    for (id, header) in [
        ("native", "[environments.native]"),
        // A distro's name may hold dots, blanks and quotes.
        ("wsl:Ubuntu-22.04", "[environments.\"wsl:Ubuntu-22.04\"]"),
        ("wsl:My \"own\" one", "[environments.'wsl:My \"own\" one']"),
    ] {
        for file in [FILE, TEMPLATE] {
            let (text, now) = changed(file, id, &all);
            assert_eq!(now, look, "{text}");
            assert_eq!(
                text,
                format!("{file}\n{header}\nname = \"Work\"\nicon = \"U+F03D2\"\ncolor = \"teal\"\n")
            );
            assert_eq!(changed(&text, id, &none), (file.to_owned(), Look::default()));
        }
    }
}

#[test]
fn one_key_changes_and_the_rest_of_the_file_stays() {
    let file = "[environments.\"WSL:ubuntu\"]\r\n# why\r\nname = \"Work\" # here\r\ncolor = \"teal\"\r\n";
    let rename = EnvEdit {
        name: Some(Some("Home".into())),
        ..EnvEdit::default()
    };
    // The distro's name in another case is the same distro.
    let file = file.replace("WSL:", "wsl:");
    let (text, look) = changed(&file, "wsl:Ubuntu", &rename);
    assert_eq!(text, file.replace("Work", "Home"));
    assert_eq!(look.color.as_deref(), Some("teal"));
    // A comment in a section of the user's keeps nobody from going back.
    let clear = EnvEdit {
        name: Some(None),
        ..EnvEdit::default()
    };
    assert_eq!(changed(&file, "wsl:Ubuntu", &clear).1.name, None);
}

#[test]
fn a_server_keeps_its_look_in_its_entry() {
    let dress = EnvEdit {
        icon: Some(Choice::Set(Icon::Image(EnvPath("C:\\pics\\bee.png".into())))),
        color: Some(Choice::Set("#7fb4ca".into())),
        ..EnvEdit::default()
    };
    let (text, look) = changed(FILE, "ssh:build", &dress);
    assert_eq!(look.icon(), Some(Icon::Image(EnvPath("C:\\pics\\bee.png".into()))));
    assert!(
        text.contains("[servers.build] # the big one\ndestination = \"dev@build\"\nicon = "),
        "{text}"
    );
    // Another address and name leave the icon.
    let moved = EnvEdit {
        name: Some(Some("Hive".into())),
        address: Some("dev@build:2222".into()),
        ..EnvEdit::default()
    };
    let (text, now) = changed(&text, "ssh:build", &moved);
    assert_eq!((now.icon.is_some(), now.name.as_deref()), (true, Some("Hive")));
    assert!(text.contains("destination = \"ssh://dev@build:2222\""), "{text}");
    // It goes with the entry.
    let now = config(&text);
    let gone = [Step::Remove(ServerKey::new("build").expect("a key"))];
    let text = apply(&text, &gone, &now.environments).expect("a file");
    assert_eq!(config(&text).look("ssh:build"), Look::default());
}

#[test]
fn what_cannot_be_is_refused() {
    let listed = config(FILE).listed(FILE);
    let to = |address: &str| EnvEdit {
        address: Some(address.into()),
        ..EnvEdit::default()
    };
    for (id, change, why) in [
        ("wsl:Arch", to("dev@x"), "Only a server has an address."),
        ("ssh:gone", to("dev@x"), "This server is not in config.toml any more."),
        ("ssh:build", to("-x"), "A server cannot start with a dash."),
        (
            "native",
            EnvEdit {
                icon: icon("md-no_such_glyph"),
                ..EnvEdit::default()
            },
            "The icon must be a glyph such as \"md-owl\" or \"U+F03D2\", or a .png or .svg file.",
        ),
        ("docker:x", EnvEdit::default(), "There is no environment docker:x."),
    ] {
        assert_eq!(listed.change(id, &change), Err(why.to_owned()), "{id}");
    }
}

#[test]
fn a_wrong_value_is_told_and_costs_only_itself() {
    let file = "\
[environments]
hidden = [\"wsl:Old\"]
[environments.\"wsl:Arch\"]
name = 3
icon = \"nonsense-glyph\"
color = \"teal\"
size = 4
[environments.\"wsl:arch\"]
name = \"Other\"
[environments.Ubuntu]
name = \"U\"
[environments.\"ssh:b\"]
name = \"B\"
[servers.b]
destination = \"dev@b\"
icon = \"bee.png\"
color = \"mauve\"
";
    let what = told(file);
    let expected = [
        "line 4: name of [environments.wsl:Arch] must be a text in quotes",
        "line 5: icon of [environments.wsl:Arch] must be a glyph such as \"md-owl\" or \"U+F03D2\", or a .png or .svg file",
        "line 7: there is no setting size in [environments.wsl:Arch]",
        "line 8: [environments] has \"wsl:Arch\" and \"wsl:arch\", which are one",
        "line 10: \"Ubuntu\" is no environment: native or \"wsl:Ubuntu\", in quotes",
        "line 12: the look of a server belongs in [servers.b]",
        "line 16: icon of [servers.b] must be the full path of a picture",
        "line 17: color of [servers.b] must be a colour such as \"teal\" or \"#7fb4ca\"",
    ];
    assert_eq!(what.len(), expected.len(), "{what:#?}");
    for (told, expected) in what.iter().zip(expected) {
        assert!(told.contains(expected), "{told}\n{expected}");
    }
    let config = check(file, &Config::default(), &[]).expect("the file").config;
    let teal = Look {
        color: Some("teal".into()),
        ..Look::default()
    };
    assert_eq!(config.look("wsl:Arch"), teal);
    assert_eq!(config.environments.hidden, ["wsl:Old"]);
    assert_eq!(config.servers().len(), 1);
}

#[test]
fn every_kind_of_look_stands_in_the_file() {
    let file = "\
[environments]
native = { name = \" Desk \" }
[environments.\"wsl:Arch\"]
icon = '\\\\pc\\pics\\a.png'
[environments.\"wsl:Ubuntu\"]
icon = 'C:/pics/a.svg'
[servers.b]
destination = \"dev@b\"
icon = \"/pics/a.png\"
";
    let config = config(file);
    assert_eq!(config.name_of("native", "Linux"), "Desk");
    assert_eq!(config.name_of("wsl:Arch", "Arch"), "Arch");
    let icons = ["wsl:Arch", "wsl:Ubuntu", "ssh:b"].map(|id| config.look(id).icon.expect("an icon"));
    assert_eq!(icons, ["\\\\pc\\pics\\a.png", "C:/pics/a.svg", "/pics/a.png"]);
}

#[test]
fn a_look_is_drawn_by_name_codepoint_or_picture() {
    let draw = |icon: &str| {
        let look = Look {
            icon: Some(icon.into()),
            color: Some("teal".into()),
            ..Look::default()
        };
        look.draw(&[("teal", 0x76a7a7)])
    };
    assert_eq!(draw("md-owl").icon, Some(IconDraw::Glyph('\u{f03d2}')));
    assert_eq!(draw("U+F31B").icon, Some(IconDraw::Glyph('\u{f31b}')));
    assert_eq!(draw("/p/a.svg").icon, Some(IconDraw::Image("/p/a.svg".into())));
    assert_eq!(draw("md-owl").tint, Some(0x76a7a7));
    assert_eq!(Look::default().draw(&[]), Drawn::default());
}
