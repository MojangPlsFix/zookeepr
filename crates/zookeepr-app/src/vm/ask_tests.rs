use super::*;

const PRINT: &str = "SHA256:8k3+Zx/abc0123456789";

/// The question of `ssh` 9.5; 10 writes the fingerprint's line in another way.
fn unknown(host: &str, print_line: &str) -> String {
    format!(
        "The authenticity of host '{host}' can't be established.\n{print_line}\nThis key is not known by any other names.\n\
         Are you sure you want to continue connecting (yes/no/[fingerprint])? "
    )
}

fn text(asks: &Asks) -> Sheet {
    asks.sheet().expect("a sheet").1
}

/// `[copy]` of ui-spec.toml with the server's name in it: a text, or the `at`th of several.
fn copy(key: &str, at: usize) -> String {
    let spec: toml::Table = toml::from_str(include_str!("../../../../docs/ui/ui-spec.toml")).unwrap();
    let value = &spec["copy"][key];
    let text = value.as_str().or_else(|| value[at].as_str()).expect(key);
    text.replace("{name}", "Build box")
}

/// Each sheet has the words of the spec.
#[test]
fn the_sheets_say_what_the_spec_says() {
    let of = |prompt: &str| {
        let mut asks = Asks::new("Build box");
        asks.asked(1, prompt, None);
        text(&asks)
    };
    let action = |at| copy("ask_actions", at);
    let (cont, trust, close) = (action(0), action(1), action(3));
    assert_eq!((AGAIN, COPY), (copy("ask_again", 0).as_str(), action(2).as_str()));

    let host = of(&unknown(
        "build (192.0.2.7)",
        &format!("RSA key fingerprint is {PRINT}."),
    ));
    let names: Vec<String> = (0..4).map(|at| copy("ask_host_facts", at)).collect();
    assert_eq!(host.facts.iter().map(|(name, _)| *name).collect::<Vec<_>>(), names);
    let cases = [
        (
            of("Enter passphrase for key '/k': "),
            "ask_passphrase_title",
            "ask_passphrase_body",
            Some(&cont),
        ),
        (host, "ask_host_title", "ask_host_body", Some(&trust)),
        (of("(dev@build) Code: "), "ask_title", "ask_server_text", Some(&cont)),
    ];
    for (sheet, title, body, confirm) in cases {
        assert_eq!((sheet.title, sheet.body), (copy(title, 0), copy(body, 0)));
        assert_eq!((sheet.confirm, sheet.cancel), (confirm.map(String::as_str), CANCEL));
    }
    let password = of("dev@build's password: ");
    assert_eq!((password.title, password.body), (copy("ask_title", 0), String::new()));
    let mut notice = Asks::new("Build box");
    notice.asked(1, "Confirm user presence for key ED25519-SK", Some("none"));
    let notice = text(&notice);
    assert_eq!((notice.title, notice.cancel), (copy("ask_title", 0), CANCEL));
    assert_eq!(
        notice.quote.as_deref(),
        Some("Confirm user presence for key ED25519-SK")
    );

    let mut asks = Asks::new("Build box");
    asks.host_changed(ChangedHost {
        fingerprint: None,
        forget: Some("x".into()),
    });
    let changed = text(&asks);
    let body = format!("{} {}", copy("ask_changed_body", 0), copy("ask_changed_forget", 0));
    assert_eq!((changed.title, changed.body), (copy("ask_changed_title", 0), body));
    assert_eq!(changed.cancel, close);
    let over = over("Build box");
    assert_eq!(
        (over.title, over.body),
        (copy("ask_over_title", 0), copy("ask_over_body", 0))
    );
    assert_eq!(over.cancel, close);
}

#[test]
fn a_fingerprint_is_one_whole_word_of_a_known_kind() {
    for (text, print) in [
        (" SHA256:ab+/9.", Some("SHA256:ab+/9")),
        (": MD5:aa:bb", Some("MD5:aa:bb")),
        (" SHA256:.", None),
        (" SHA1:ab", None),
        (" SHA256:ab;id", None),
        (" gone", None),
        ("", None),
    ] {
        assert_eq!(fingerprint_in(text).as_deref(), print, "{text:?}");
    }
    let whole = "x\n".repeat(LINES_MAX);
    assert_eq!(shown(&whole).lines().count(), LINES_MAX, "just as many as fit");
}

/// AC-SSH-28.
#[test]
fn an_unknown_host_is_its_name_address_and_key() {
    let lines = [
        format!("ED25519 key fingerprint is {PRINT}."),
        format!("ED25519 key fingerprint is: {PRINT}"),
    ];
    for line in lines {
        let asked = question(&unknown("build (192.0.2.7)", &line), None);
        let Question::UnknownHost(key) = asked else {
            panic!("{asked:?}")
        };
        assert_eq!(
            (key.host.as_str(), key.address.as_deref()),
            ("build", Some("192.0.2.7"))
        );
        assert_eq!((key.kind.as_str(), key.fingerprint.as_str()), ("ED25519", PRINT));
    }
    let line = format!("RSA key fingerprint is {PRINT}.");
    let behind = question(&unknown("[b]:22 (<no hostip for proxy command>)", &line), None);
    assert!(
        matches!(behind, Question::UnknownHost(HostKey { address: None, .. })),
        "{behind:?}"
    );
}

/// A host key that may be a changed one is never offered.
#[test]
fn only_a_wholly_new_host_can_be_trusted() {
    let line = format!("ED25519 key fingerprint is {PRINT}.");
    let new = unknown("build (192.0.2.7)", &line);
    let other_type = new.replace(
        "established.",
        "established,\nbut keys of different type are already known for this host.",
    );
    let refused = [
        other_type,
        unknown("build (192.0.2.7)", "ED25519 key fingerprint is gone."),
        unknown("build (192.0.2.7)", "nothing"),
        "Are you sure you want to continue connecting (yes/no)? ".to_owned(),
    ];
    for prompt in refused {
        let mut asks = Asks::new("Build box");
        assert_eq!(asks.asked(1, &prompt, None), Some(ToAsk::Refuse { id: 1 }), "{prompt}");
        let (about, sheet) = asks.sheet().expect("it says why");
        assert_eq!(
            (about, sheet.confirm, sheet.field),
            (About::Changed, None, None),
            "{prompt}"
        );
        assert_eq!(asks.answer(1, Secret::new("yes".into())), None);
    }
    // What `ssh` asks besides is not for the user, and nothing shows.
    for prompt in [
        "Accept updated hostkeys? (yes/no): ",
        "Please type 'yes', 'no' or the fingerprint: ",
    ] {
        let mut asks = Asks::new("Build box");
        assert_eq!(asks.asked(1, prompt, None), Some(ToAsk::Refuse { id: 1 }));
        assert_eq!(asks.sheet(), None, "{prompt}");
    }
}

/// AC-SSH-30: a server's text comes with `(user@host)` in front and stays its own, whatever it imitates.
#[test]
fn a_servers_words_never_pass_for_ours() {
    for imitated in [
        "Enter passphrase for key '/home/u/.ssh/id': ".to_owned(),
        unknown("bank (192.0.2.7)", &format!("ED25519 key fingerprint is {PRINT}.")),
        "Accept updated hostkeys? (yes/no): ".to_owned(),
    ] {
        let mut asks = Asks::new("Build box");
        assert_eq!(asks.asked(1, &format!("(dev@build) {imitated}"), None), None);
        let sheet = text(&asks);
        assert_eq!(sheet.title, "Build box asks:");
        assert_eq!(sheet.body, "The server wrote this text.");
        assert!(sheet.quote.is_some_and(|quote| quote.starts_with("(dev@build) ")));
        assert!(sheet.facts.is_empty());
    }
    let own = question("Enter passphrase for key '/home/u/.ssh/id': ", None);
    assert_eq!(own, Question::Passphrase("/home/u/.ssh/id".into()));
    assert_eq!(
        sheet(&own, "Build box", false).facts,
        [("Key", "/home/u/.ssh/id".to_owned())]
    );

    let hidden = question("(d@b) a\u{1b}[31m\u{202e}b\r\n\n  code:\u{200b} \n\n", None);
    assert_eq!(hidden, Question::Text("(d@b) a [31mb\n\ncode:".into()));
    let endless = question(&"x\n".repeat(500), None);
    let Question::Text(endless) = endless else { panic!() };
    assert_eq!(endless.lines().count(), LINES_MAX + 1);
    assert!(endless.ends_with("\n…"));
}

/// AC-SSH-27: an answer goes to its question, once.
#[test]
fn an_answer_goes_only_to_the_question_shown() {
    let mut asks = Asks::new("Build box");
    assert_eq!(asks.sheet(), None);
    asks.asked(4, "dev@build's password: ", None);
    asks.asked(5, "(dev@build) Code: ", None);
    assert_eq!(asks.sheet().map(|(about, _)| about), Some(About::Question(4)));
    assert_eq!(asks.answer(5, Secret::new("x".into())), None, "not shown yet");
    let sent = asks.answer(4, Secret::new("hunter2".into()));
    assert_eq!(
        sent,
        Some(ToAsk::Answer {
            id: 4,
            text: Secret::new("hunter2".into())
        })
    );
    assert_eq!(asks.answer(4, Secret::new("hunter2".into())), None);
    let (about, sheet) = asks.sheet().expect("the next one");
    assert_eq!((about, sheet.again), (About::Question(5), false));
    assert!(!format!("{asks:?}").contains("hunter2"));
}

#[test]
fn trusting_a_host_sends_its_fingerprint() {
    let mut asks = Asks::new("Build box");
    asks.asked(
        1,
        &unknown("build (192.0.2.7)", &format!("ED25519 key fingerprint is {PRINT}.")),
        None,
    );
    let sheet = text(&asks);
    assert_eq!(sheet.first(), Stop::Cancel, "trusting takes a step of its own");
    let shown: Vec<&str> = sheet.facts.iter().map(|(_, value)| value.as_str()).collect();
    assert_eq!(shown, ["build", "192.0.2.7", "ED25519", PRINT]);
    assert_eq!(
        asks.answer(1, Secret::new(String::new())),
        Some(ToAsk::Answer {
            id: 1,
            text: Secret::new(PRINT.into())
        })
    );
}

#[test]
fn the_same_question_again_says_that_the_answer_was_wrong() {
    let mut asks = Asks::new("Build box");
    for (id, again) in [(1, false), (2, true), (3, true)] {
        asks.asked(id, "dev@build's password: ", None);
        assert_eq!(text(&asks).again, again, "{id}");
        asks.answer(id, Secret::new("x".into()));
    }
    asks.asked(4, "(dev@build) Code: ", None);
    assert!(!text(&asks).again);
}

/// Who types an answer when its question ends must not type on into the next one.
#[test]
fn a_question_that_ends_under_the_user_says_so() {
    let mut asks = Asks::new("Build box");
    asks.asked(1, "dev@build's password: ", None);
    asks.shown();
    asks.asked(2, "(dev@build) Code: ", None);
    asks.gone(1);
    let (about, sheet) = asks.sheet().expect("a word about it");
    assert_eq!((about, sheet.field, sheet.confirm), (About::Over, None, None));
    assert_eq!(asks.answer(1, Secret::new("x".into())), None);
    assert_eq!(asks.dismiss(About::Over), None, "nothing left to give up");
    assert_eq!(asks.sheet().map(|(about, _)| about), Some(About::Question(2)));
    // One he never saw goes without a word, and so does a notice.
    asks.gone(2);
    asks.asked(3, "Confirm user presence for key ED25519-SK", Some("none"));
    let notice = text(&asks);
    assert_eq!((notice.field, notice.confirm), (None, None));
    asks.shown();
    asks.gone(3);
    assert_eq!(asks.sheet(), None);

    asks.asked(4, "dev@build's password: ", None);
    asks.shown();
    asks.asked(5, "(dev@build) Code: ", None);
    asks.ended();
    assert_eq!(asks.sheet().map(|(about, _)| about), Some(About::Over));
    asks.dismiss(About::Over);
    assert_eq!(asks.sheet(), None);
}

#[test]
fn an_answered_question_ends_quietly() {
    let mut asks = Asks::new("Build box");
    asks.asked(1, "dev@build's password: ", None);
    asks.shown();
    asks.answer(1, Secret::new("x".into()));
    asks.gone(1);
    asks.asked(2, "(dev@build) Code: ", None);
    asks.gone(2);
    assert_eq!(asks.sheet(), None, "the second was never seen");
}

#[test]
fn cancel_gives_the_connection_up() {
    for (prompt, why) in [
        ("dev@build's password: ".to_owned(), GivenUp::SignIn),
        (
            unknown("b (192.0.2.7)", &format!("ED25519 key fingerprint is {PRINT}.")),
            GivenUp::Host,
        ),
    ] {
        let mut asks = Asks::new("Build box");
        asks.asked(1, &prompt, None);
        asks.asked(2, "(dev@build) Code: ", None);
        assert_eq!(asks.dismiss(About::Question(9)), None);
        assert_eq!(asks.dismiss(About::Question(1)), Some(why));
        assert_eq!(asks.sheet(), None);
    }
}

fn lines(lines: &[&str]) -> Vec<String> {
    lines.iter().map(|&line| line.to_owned()).collect()
}

/// AC-SSH-29: the new fingerprint, the command, and no way to accept.
#[test]
fn a_changed_host_is_explained_and_never_accepted() {
    let said = |file: &str, host: &str| {
        lines(&[
            "The fingerprint for the ED25519 key sent by the remote host is",
            &format!("{PRINT}.\r"),
            "Please contact your system administrator.",
            &format!("Offending ECDSA key in {file}:12\r"),
            &format!("Host key for {host} has changed and you have requested strict checking.\r"),
            "Host key verification failed.",
        ])
    };
    let own = ChangedHost::read(&said("/home/u/.ssh/known_hosts", "build"));
    assert_eq!(own.fingerprint.as_deref(), Some(PRINT));
    assert_eq!(own.forget.as_deref(), Some("ssh-keygen -R build"));
    let windows = ChangedHost::read(&said("C:\\Users\\A B/.ssh/known_hosts", "[build]:2222"));
    assert_eq!(windows.forget.as_deref(), Some("ssh-keygen -R \"[build]:2222\""));
    let elsewhere = ChangedHost::read(&said("C:\\my keys\\hosts", "build"));
    assert_eq!(
        elsewhere.forget.as_deref(),
        Some("ssh-keygen -f \"C:\\my keys\\hosts\" -R build")
    );
    // A jump host writes to the same stream.
    for (file, host) in [
        ("/home/u/.ssh/known_hosts", "x;id"),
        ("/home/u/.ssh/known_hosts", "-f"),
        ("/home/u/.ssh/known_hosts", ""),
        ("/tmp/$(id)", "build"),
        ("/tmp/a\"b", "build"),
    ] {
        assert_eq!(ChangedHost::read(&said(file, host)).forget, None, "{file} {host}");
    }
    assert_eq!(ChangedHost::read(&lines(&["REVOKED"])), ChangedHost::default());

    let mut asks = Asks::new("Build box");
    asks.host_changed(own);
    let (about, sheet) = asks.sheet().expect("it says so");
    assert_eq!((about, sheet.confirm, sheet.field), (About::Changed, None, None));
    assert_eq!(sheet.command.as_deref(), Some("ssh-keygen -R build"));
    assert!(sheet.body.contains("intercepting") && sheet.body.contains("run this command"));
    assert_eq!(sheet.facts, [("New fingerprint", PRINT.to_owned())]);
    assert!(!changed("b", &ChangedHost::default()).body.contains("command"));
    asks.dismiss(About::Changed);
    assert_eq!(asks.sheet(), None);
}

#[test]
fn an_empty_answer_is_one_only_where_a_server_may_want_it() {
    let field = |prompt: &str| sheet(&question(prompt, None), "b", false).field.expect("a field");
    assert!(!field("dev@build's password: ").may_be_empty);
    assert!(!field("Enter passphrase for key '/k': ").may_be_empty);
    assert!(field("(dev@build) Touch your key, then press Enter").may_be_empty);
    assert!(field("(dev@build) dev@build's password: ").may_be_empty);
}

#[test]
fn the_keyboard_reaches_every_part() {
    let password = sheet(&question("dev@build's password: ", None), "b", false);
    let walk = |sheet: &Sheet, key| {
        let mut at = sheet.first();
        let mut seen = vec![at];
        loop {
            let (next, outcome) = sheet.key(at, key, false);
            assert_eq!(outcome, Outcome::Stay);
            if next == sheet.first() {
                return seen;
            }
            seen.push(next);
            at = next;
        }
    };
    assert_eq!(
        walk(&password, AskKey::Next),
        [Stop::Field, Stop::Cancel, Stop::Confirm]
    );
    assert_eq!(
        walk(&password, AskKey::Prev),
        [Stop::Field, Stop::Confirm, Stop::Cancel]
    );
    let gone = changed(
        "b",
        &ChangedHost {
            fingerprint: None,
            forget: Some("x".into()),
        },
    );
    assert_eq!(walk(&gone, AskKey::Next), [Stop::Cancel, Stop::Copy]);

    for (focus, key, empty, want) in [
        (Stop::Field, AskKey::Enter, false, (Stop::Field, Outcome::Confirm)),
        (Stop::Field, AskKey::Enter, true, (Stop::Field, Outcome::Stay)),
        (Stop::Confirm, AskKey::Space, false, (Stop::Confirm, Outcome::Confirm)),
        (Stop::Confirm, AskKey::Enter, true, (Stop::Field, Outcome::Stay)),
        (Stop::Cancel, AskKey::Enter, false, (Stop::Cancel, Outcome::Cancel)),
        (Stop::Field, AskKey::Escape, false, (Stop::Field, Outcome::Cancel)),
    ] {
        assert_eq!(password.key(focus, key, empty), want, "{focus:?} {key:?} {empty}");
    }
    assert_eq!(gone.press(Stop::Copy, true), (Stop::Copy, Outcome::Copy));
    let host = sheet(
        &question(&unknown("b (::1)", &format!("RSA key fingerprint is {PRINT}.")), None),
        "b",
        false,
    );
    assert_eq!(host.press(Stop::Confirm, true).1, Outcome::Confirm);
    assert!(Sheet::takes(Stop::Cancel, AskKey::Space) && !Sheet::takes(Stop::Field, AskKey::Space));
    assert!(Sheet::takes(Stop::Field, AskKey::Enter));
}
