use super::*;

fn file(name: &str, content: &'static [u8]) -> (String, u64, Box<dyn Read + Send>) {
    (name.to_owned(), content.len() as u64, Box::new(content))
}

fn part(total: Option<u64>, name: Option<&str>, data: &[u8], last: bool) -> Part {
    Part {
        total,
        name: name.map(str::to_owned),
        data: base64::encode(data),
        last,
    }
}

/// AC-SSH-58: what cannot be sent is refused whole, before a byte of it goes, and the reason names it.
#[test]
fn what_cannot_be_sent_is_refused_with_its_reason() {
    let max = PUT_FILE_MAX as u64;
    let named = |kinds: &[Kind]| -> Vec<(String, Kind)> {
        kinds
            .iter()
            .enumerate()
            .map(|(i, kind)| (format!("f{i}"), *kind))
            .collect()
    };
    let why = |kinds: &[Kind]| check(&named(kinds)).err().map(|refusal| refusal.to_string());
    let small = Kind::File(1);
    assert_eq!(why(&[Kind::File(max), Kind::File(0)]), None);
    assert_eq!(why(&[small; 32]), None);
    assert_eq!(why(&[small; 33]).as_deref(), Some("at most 32 files go at once"));
    assert_eq!(
        why(&[small, Kind::File(max + 1)]).as_deref(),
        Some("f1 is larger than 8 MiB")
    );
    assert_eq!(
        why(&[small, Kind::Folder]).as_deref(),
        Some("f1 is a folder, and only files can be sent")
    );
    assert_eq!(why(&[Kind::Other]).as_deref(), Some("f0 is not a file"));
    assert_eq!(why(&[Kind::File(max); 8]), None);
    let mut over = vec![Kind::File(max); 8];
    over.push(small);
    assert_eq!(why(&over).as_deref(), Some("together they are larger than 64 MiB"));
}

#[test]
fn files_go_in_parts_of_one_file_each() {
    let mut out = Outgoing::new(vec![file("a", b"abcde"), file("empty", b""), file("b", b"xy")]);
    assert_eq!(out.percent(), 0);
    let mut next = |max| out.next(max).map(|part| (part, out.percent())).expect("part");
    assert_eq!(next(3), (part(Some(7), Some("a"), b"abc", false), 42));
    assert_eq!(next(3), (part(None, None, b"de", false), 71));
    assert_eq!(next(3), (part(None, Some("empty"), b"", false), 71));
    assert_eq!(next(1), (part(None, Some("b"), b"x", false), 85));
    assert_eq!(next(1), (part(None, None, b"y", true), 100));
    let mut one = Outgoing::new(vec![file("a", b"")]);
    assert_eq!(one.next(9).expect("part"), part(Some(0), Some("a"), b"", true));
}

/// A file that changes while it is sent: one that grew arrives as it was, one that shrank is an error, never a hole.
#[test]
fn a_file_that_changes_is_never_sent_wrong() {
    let mut grown = Outgoing::new(vec![("log".into(), 2, Box::new(&b"abc"[..]))]);
    assert_eq!(grown.next(9).expect("part"), part(Some(2), Some("log"), b"ab", true));
    let mut shrunk = Outgoing::new(vec![("log".into(), 4, Box::new(&b"abc"[..]))]);
    let why = shrunk.next(9).expect_err("shrunk").to_string();
    assert!(why.starts_with("log cannot be read: "), "{why}");
}

/// A connection of `rate` bytes a second and `way` there and back, over `parts` parts: the last part's size and how long
/// it keeps the connection.
fn settled(rate: u64, way: u64, parts: usize) -> (usize, Duration) {
    let mut pace = Pace::default();
    let took = |size: usize| Duration::from_micros(size as u64 * 1_000_000 / rate);
    for _ in 0..parts {
        pace.answered(took(pace.size()) + Duration::from_millis(way));
    }
    (pace.size(), took(pace.size()))
}

/// What the user types waits behind one part, so a part is as large as the connection carries in a moment.
#[test]
fn a_part_never_keeps_a_slow_connection_long() {
    for way in [1, 50, 300] {
        // 2 and 10 Mbit/s; what runs over the wire is a third more than the file.
        for rate in [187_000, 937_000] {
            for parts in 3..12 {
                let (size, kept) = settled(rate, way, parts);
                assert!(
                    kept <= SLOT && kept >= SLOT / 8,
                    "{rate} B/s, {way} ms, {parts} parts: {size} in {kept:?}"
                );
            }
        }
        assert_eq!(settled(100_000_000, way, 4).0, LARGEST);
    }
}

#[test]
fn a_part_shrinks_when_the_connection_gets_slow_and_grows_again() {
    let ms = Duration::from_millis;
    let mut pace = Pace::default();
    let mut sizes = Vec::new();
    for took in [10, 59, 60, 109, 110, 210, 211, 10, 10, 10, 10, 10] {
        pace.answered(ms(took));
        sizes.push(pace.size() >> 10);
    }
    assert_eq!(sizes, [16, 64, 128, 256, 256, 256, 128, 512, 512, 512, 512, 512]);
    for _ in 0..12 {
        pace.answered(ms(500));
    }
    assert_eq!(pace.size(), FIRST);
}

#[test]
fn the_user_reads_what_goes_where() {
    let names = ["a b.png".to_owned(), "x\u{202e}gnp\n.exe".to_owned()];
    assert_eq!(what(&names[..1]), "a b.png");
    assert_eq!(what(&names[1..]), "xgnp.exe");
    assert_eq!(what(&names), "2 files");
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
    let spec: toml::Table = toml::from_str(&std::fs::read_to_string(path).expect("spec")).expect("toml");
    let copy = |key: &str, with: &[(&str, &str)]| {
        let text = spec["copy"][key].as_str().expect(key).to_owned();
        with.iter()
            .fold(text, |text, (name, value)| text.replace(&format!("{{{name}}}"), value))
    };
    let to = [
        ("what", "a.png"),
        ("server", "Build box"),
        ("percent", "40"),
        ("reason", "no"),
        ("paths", "/x"),
    ];
    assert_eq!(sending("a.png", "Build box", 40), copy("notice_sending", &to));
    assert_eq!(not_sent("a.png", "Build box", "no"), copy("notice_not_sent", &to));
    assert_eq!(
        not_sent("a", "B", "a is a folder"),
        "Could not send a to B: it is a folder"
    );
    assert_eq!(
        not_sent("a", "B", "ab is a folder"),
        "Could not send a to B: ab is a folder"
    );
    assert_eq!(sent_unseen("a.png", "Build box", "/x"), copy("notice_sent_unseen", &to));
    let refused = |url| crate::vm::links::refused(url, "Build box").expect("refused");
    assert_eq!(refused("http://localhost"), copy("link_on_server", &to));
    assert_eq!(refused("file:///x"), copy("link_file_on_server", &to));
}
