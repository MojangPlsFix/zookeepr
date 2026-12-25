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
    let max = MAX_BYTES;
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
        Some("f1 is larger than 1 GiB")
    );
    assert_eq!(
        why(&[small, Kind::Folder]).as_deref(),
        Some("f1 is a folder, and only files can be sent")
    );
    assert_eq!(why(&[Kind::Other]).as_deref(), Some("f0 is not a file"));
    assert_eq!(
        why(&[Kind::File(max), small]).as_deref(),
        Some("together they are larger than 1 GiB")
    );
    assert_eq!(MAX_BYTES * 4, zookeepr_proto::terminal::PUT_FILES_MAX);
}

#[test]
fn files_go_in_parts_of_one_file_each() {
    let mut out = Outgoing::new(vec![file("a", b"abcde"), file("empty", b""), file("b", b"xy")]);
    assert_eq!(out.percent(), 0);
    let mut next = |max| {
        let at = out.at();
        out.next(max).map(|part| (at, part, out.percent())).expect("part")
    };
    assert_eq!(next(3), (0, part(Some(7), Some("a"), b"abc", false), 42));
    assert_eq!(next(3), (0, part(None, None, b"de", false), 71));
    assert_eq!(next(3), (1, part(None, Some("empty"), b"", false), 71));
    assert_eq!(next(1), (2, part(None, Some("b"), b"x", false), 85));
    assert_eq!(next(1), (2, part(None, None, b"y", true), 100));
    assert_eq!(out.at(), 2);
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

/// AC-SSH-87: no core can read it as a part of the files.
#[test]
fn what_gives_an_upload_up_is_no_part() {
    let part = Part::give_up();
    assert_eq!(base64::decode(&part.data), None);
    assert_eq!((part.total, part.name), (None, None));
    let picture = crate::vm::paste::ImageError::TooLarge(MAX_PICTURE).to_string();
    assert_eq!(picture, "Can't paste the image: it is larger than 64 MiB.");
}

/// How long parts of `pace` keep a connection of `rate` bytes a second and `way` ms there and back, and their sizes.
fn runs(pace: &mut Pace, rate: u64, way: u64, parts: usize) -> Vec<(usize, Duration)> {
    (0..parts)
        .map(|_| {
            // What runs over the wire is a third more than the file.
            let size = pace.size();
            let kept = Duration::from_micros(size as u64 * 4 / 3 * 1_000_000 / rate);
            pace.answered(kept + Duration::from_millis(way));
            (size, kept)
        })
        .collect()
}

/// AC-SSH-64: what the user types waits behind one part, so none keeps the connection as long as he would notice, from the
/// first on, and the connection is used.
#[test]
fn no_part_keeps_a_connection_long() {
    for way in [1, 50, 300] {
        // 256 kbit/s, 1, 10 and 50 Mbit/s.
        for rate in [32_000, 125_000, 1_250_000, 6_250_000] {
            let all = runs(&mut Pace::default(), rate, way, 30);
            let most = all.iter().map(|(_, kept)| *kept).max().expect("parts");
            assert!(most < Duration::from_millis(90), "{rate} B/s, {way} ms: {most:?}");
            let (size, kept) = all[29];
            assert!(kept >= SLOT / 3, "{rate} B/s, {way} ms: {size} in {kept:?}");
        }
        let fast = runs(&mut Pace::default(), 1_000_000_000, way, 12);
        assert_eq!(fast[11].0, LARGEST, "{way} ms");
    }
}

/// A connection that gets slower, or whose way gets longer for good, is neither held up nor crept over.
#[test]
fn a_part_follows_the_connection() {
    let mut pace = Pace::default();
    runs(&mut pace, 1_250_000, 20, 10);
    let slower = runs(&mut pace, 125_000, 20, 10);
    assert!(slower[2].1 < SLOT * 2, "{slower:?}");
    assert!(slower[9].1 <= SLOT, "{slower:?}");
    let mut pace = Pace::default();
    let before = runs(&mut pace, 1_250_000, 20, 10)[9].0;
    let longer = runs(&mut pace, 1_250_000, 200, 40);
    let after = longer[39].0;
    assert!(after > before / 3, "{before} then {after}: {longer:?}");
    // Smaller than the fastest one was, and slow all the same: half of it, not more.
    let mut pace = Pace::default();
    let sizes = [10, 5, 4, 74, 74].map(|took| {
        pace.answered(Duration::from_millis(took));
        pace.size()
    });
    assert_eq!(sizes, [2048, 4096, 8192, 3510, 1755]);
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
        ("n", "2"),
        ("total", "2"),
        ("reason", "no"),
        ("paths", "/x"),
    ];
    let list = |key: &str, at: usize| spec["copy"][key][at].as_str().expect(key).to_owned();
    let fill = |text: String| {
        to.iter()
            .fold(text, |text, (name, value)| text.replace(&format!("{{{name}}}"), value))
    };
    let files = ["b".to_owned(), "a.png".to_owned()];
    assert_eq!(sending(&files[1..], 0, "Build box"), fill(list("sending", 0)));
    assert_eq!(sending(&files, 1, "Build box"), fill(list("sending", 1)));
    assert_eq!(waits("a.png", "Build box"), copy("sending_waits", &to));
    assert_eq!(DISMISS, copy("notice_dismiss", &[]));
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
