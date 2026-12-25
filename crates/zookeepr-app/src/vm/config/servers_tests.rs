use super::*;
use crate::vm::config::{check, edit::EditError};

fn server(key: &str, address: &str, name: Option<&str>) -> Server {
    Server {
        key: ServerKey::new(key).unwrap(),
        destination: Destination::new(address).unwrap(),
        name: name.map(str::to_owned),
    }
}

fn read(text: &str) -> (Vec<Server>, Vec<String>) {
    let checked = check(text, &Config::default(), &[]).unwrap();
    let problems = checked.problems.iter().map(ToString::to_string).collect();
    (checked.config.servers(), problems)
}

/// `text` after `edit`, which has to go through.
fn after(text: &str, edit: impl Fn(&Listed) -> Result<Vec<Step>, String>) -> String {
    let config = check(text, &Config::default(), &[]).unwrap().config;
    let steps = edit(&config.listed(text)).unwrap();
    apply(text, &steps, &config.environments).unwrap()
}

/// AC-SSH-39: a wrong entry is a problem with its line and is left out alone; what it says is not repeated, since it may
/// be a password.
#[test]
fn a_wrong_entry_is_told_and_the_others_work() {
    let text = "[servers.build]\ndestination = \" dev@build.example \"\nname = \"Build box\"\n\
                [servers.Shop]\ndestination = \"shop\"\n\
                [servers.dash]\ndestination = \"-oProxyCommand=x\"\n\
                [servers.none]\nname = \"n\"\n\
                [servers.number]\ndestination = 7\n\
                [servers.secret]\ndestination = \"dev:hunter2@h\"\n\
                [servers.odd]\ndestination = \"odd\"\nname = 5\npassword = \"hunter2\"\n\
                [servers]\nflat = \"hunter2\"\n";
    let (servers, problems) = read(text);
    assert_eq!(
        servers,
        [
            server("build", "dev@build.example", Some("Build box")),
            server("odd", "odd", None)
        ]
    );
    let line = |n: usize, rest: &str| format!("config.toml, line {n}: {rest}");
    assert_eq!(
        problems,
        [
            line(
                4,
                "\"Shop\" cannot be the key of a server: 1 to 32 of a-z, 0-9 and - can. It is not connected."
            ),
            line(
                6,
                "[servers.dash] has a wrong destination (A server cannot start with a dash). It is not connected."
            ),
            line(8, "[servers.none] has no destination. It is not connected."),
            line(
                10,
                "[servers.number] needs its destination in quotes. It is not connected."
            ),
            line(
                12,
                "[servers.secret] has a wrong destination (Leave out the password. ssh asks for it when it connects). \
                 It is not connected."
            ),
            line(16, "name of [servers.odd] must be a text in quotes. It is ignored."),
            line(17, "there is no setting password in [servers.odd]. It is ignored."),
            line(19, "flat must be a section [servers.flat]. It is not connected."),
        ]
    );
    assert!(!problems.concat().contains("hunter2"));
}

#[test]
fn an_address_may_have_a_port_and_never_a_password() {
    for (text, saved) in [
        ("dev@build.example", "dev@build.example"),
        ("build:2222", "ssh://build:2222"),
        ("dev@build.example:2222", "ssh://dev@build.example:2222"),
        ("ssh://dev@build.example:2222", "ssh://dev@build.example:2222"),
        ("dev@[2001:db8::1]:2222", "ssh://dev@[2001:db8::1]:2222"),
        ("dev@2001:db8::1", "dev@2001:db8::1"),
        ("dev@h:65535", "ssh://dev@h:65535"),
    ] {
        assert_eq!(destination(text).as_ref().map(Destination::as_str), Ok(saved));
    }
    for (text, why) in [
        ("dev@h:0", "port"),
        ("dev@h:65536", "port"),
        ("dev@h:", "port"),
        ("dev@h:+2", "port"),
        ("ssh://h:x", "port"),
        ("dev:pw@h", "password"),
        ("ssh://dev:pw@h:22", "password"),
        ("dev@", "Type a server"),
        ("@h", "Type a server"),
        ("ssh://", "Type a server"),
        ("-v", "dash"),
    ] {
        let told = destination(text).unwrap_err();
        assert!(told.contains(why), "{text}: {told}");
    }
    for (address, root) in [
        ("root@build", true),
        ("ssh://root@build:2222", true),
        ("dev@root", false),
        ("root", false),
    ] {
        assert_eq!(is_root(&Destination::new(address).unwrap()), root, "{address}");
    }
}

/// AC-SSH-39, AC-SSH-41: the key comes from the host and is free, also of wrong entries' keys; another user is another
/// server, the same one is not added twice.
#[test]
fn a_new_server_gets_a_free_key_and_a_name_that_tells_it_apart() {
    let mut listed = Listed::default();
    let mut add = |address: &str, name: &str| {
        let steps = listed.add(address, name, None)?;
        let [Step::Put(server)] = steps.as_slice() else {
            panic!("{steps:?}")
        };
        listed.taken.insert(server.key.to_string());
        listed.servers.push(server.clone());
        Ok((server.key.to_string(), server.name().to_owned()))
    };
    let long = "a".repeat(40);
    for (address, name, key, shown) in [
        ("dev@build.example", "", "build", "build"),
        ("root@build.example", "", "build-2", "root@build.example"),
        ("build.other", "", "build-3", "build.other"),
        ("My_Box", "", "my-box", "My_Box"),
        ("dev@192.0.2.7", "", "192-0-2-7", "192.0.2.7"),
        ("dev@[2001:db8::1]:2222", " Six ", "2001-db8-1", "Six"),
        ("büro", "", "b-ro", "büro"),
        ("ü", "", "server", "ü"),
        (&long, "x", &long[..32], "x"),
        (&format!("dev@{long}"), "y", &format!("{}-2", &long[..30]), "y"),
    ] {
        assert_eq!(add(address, name), Ok((key.to_owned(), shown.to_owned())), "{address}");
    }
    for again in ["dev@BUILD.example", "ssh://dev@build.example"] {
        assert_eq!(add(again, ""), Err("This server is there already: build.".to_owned()));
    }
    // Another port may be another machine.
    assert_eq!(
        add("dev@build.example:23", "").map(|(key, _)| key),
        Ok("build-4".to_owned())
    );
}

#[test]
fn an_edit_keeps_the_key_and_a_retry_takes_the_place_of_the_failed_one() {
    let listed = Listed {
        looks: BTreeMap::new(),
        servers: vec![server("build", "dev@biuld", None), server("web", "web", None)],
        taken: ["build".to_owned(), "web".to_owned()].into(),
    };
    let build = ServerKey::new("build").unwrap();
    assert_eq!(
        listed.edit(&build, "dev@other", "Box"),
        Ok(vec![Step::Put(server("build", "dev@other", Some("Box")))])
    );
    assert_eq!(
        listed.edit(&build, "dev@biuld", " "),
        Ok(vec![Step::Put(server("build", "dev@biuld", None))])
    );
    assert!(listed.edit(&build, "web", "").is_err(), "that is another server");
    assert!(listed.edit(&ServerKey::new("gone").unwrap(), "x", "").is_err());
    assert_eq!(
        listed.add("dev@build", "", Some(&build)),
        Ok(vec![
            Step::Remove(build.clone()),
            Step::Put(server("build", "dev@build", None))
        ])
    );
}

/// AC-CONFIG-08 for entries: every other byte stays, and removing what was added gives the file back.
#[test]
fn entries_come_and_go_without_touching_the_rest() {
    for nl in ["\n", "\r\n"] {
        let file = |text: &str| text.replace('\n', nl);
        let before = file("# mine\n[terminal]\nfont_size = 15 # big\n");
        let added = after(&before, |listed| listed.add("dev@build.example", "Build \"box\"", None));
        assert_eq!(
            added,
            file(
                "# mine\n[terminal]\nfont_size = 15 # big\n\n[servers.build]\ndestination = \"dev@build.example\"\n\
                 name = 'Build \"box\"'\n"
            )
        );
        let key = ServerKey::new("build").unwrap();
        let renamed = after(&added, |listed| listed.edit(&key, "dev@build.example", ""));
        assert_eq!(read(&renamed).0, [server("build", "dev@build.example", None)]);
        assert_eq!(after(&renamed, |_| Ok(vec![Step::Remove(key.clone())])), before);
    }
}

#[test]
fn a_removed_entry_leaves_its_neighbours_and_is_not_hidden_any_more() {
    let text = "[environments]\nhidden = [\"wsl:Arch\", \"ssh:a\"]\n# first\n[servers.a]\ndestination = \"a\"\n\
                port = 1 # wrong\n# second\n[servers.b]\ndestination = \"b\"\n";
    let gone = |text: &str, key: &str| {
        let steps = [Step::Remove(ServerKey::new(key).unwrap())];
        let hidden = check(text, &Config::default(), &[]).unwrap().config.environments;
        apply(text, &steps, &hidden)
    };
    assert_eq!(
        gone(text, "a").unwrap(),
        "[environments]\nhidden = [\"wsl:Arch\"]\n# first\n# second\n[servers.b]\ndestination = \"b\"\n"
    );
    // The empty line goes with the section only where another one follows.
    let three = "x = 1\n\n[servers.a]\ndestination = \"a\"\n[servers.b]\ndestination = \"b\"\n\n[log]\n";
    assert_eq!(
        gone(three, "a").unwrap(),
        "x = 1\n\n[servers.b]\ndestination = \"b\"\n\n[log]\n"
    );
    let parted = "x = 1\n[servers.a]\ndestination = \"a\"\n\n[log]\n";
    assert_eq!(gone(parted, "a").unwrap(), "x = 1\n\n[log]\n");
    let hidden = "[environments]\nhidden = [\"ssh:a\", \"ssh:b\"]\n[servers.a]\ndestination = \"a\"\n\
                  [servers.b]\ndestination = \"b\"\n";
    let both = |_: &Listed| {
        Ok(["a", "b"]
            .map(|key| Step::Remove(ServerKey::new(key).unwrap()))
            .to_vec())
    };
    assert_eq!(after(hidden, both), "[environments]\nhidden = []\n");
    let top = "[servers.a]\ndestination = \"a\"\n\n[log]\n";
    assert_eq!(gone(top, "a").unwrap(), "[log]\n");
    let written = "[servers]\na = { destination = \"a\" }\nb.destination = \"b\"\n";
    assert_eq!(gone(written, "a").unwrap(), "[servers]\nb.destination = \"b\"\n");
    assert_eq!(gone(written, "b"), Err(EditError::ByHand));
    assert_eq!(gone("[servers.a.x]\ny = 1\n", "a"), Err(EditError::ByHand));
    assert_eq!(
        gone("\u{feff}[servers.a]\ndestination = \"a\"\n", "a").unwrap(),
        "\u{feff}"
    );
    // A comment without a value below its header goes with it, not the next section.
    assert_eq!(gone("[servers.a]\n[log]\n", "a").unwrap(), "[log]\n");
}
