//! Pictures in the VT (AC-VT-24): a program's graphics commands never reach libghostty, whatever way they are written; the
//! stamps that stand for them move, crop and go with the text, come back with a repaint and end up in the frame.

mod common;

use std::time::Instant;

use zookeepr_proto::picture::{self, PictureKey, Place, Stamp};
use zookeepr_vt::render::{Picture, RenderState};
use zookeepr_vt::{Hooks, Output, Terminal, Unfinished};

fn term(cols: u16, rows: u16) -> Terminal {
    let mut term = Terminal::new(cols, rows, Hooks::new()).unwrap();
    term.enable_pictures().unwrap();
    term.resize(cols, rows, 10, 20).unwrap();
    term
}

/// What `write_program` gives out for `bytes`, in pieces of `step` bytes: the text it took joined, and the commands.
fn split(bytes: &[u8], step: usize, max: usize) -> (Vec<u8>, Vec<Output<'static>>) {
    let mut term = term(20, 4);
    let (mut text, mut commands) = (Vec::new(), Vec::new());
    for part in bytes.chunks(step) {
        term.write_program(part, max, &mut |_, output| match output {
            Output::Text(bytes) => text.extend_from_slice(bytes),
            Output::Graphics(command) => commands.push(Output::Graphics(command)),
            Output::TooLong(start) => commands.push(Output::TooLong(start)),
        });
    }
    // What was given out is what the terminal has: another that parses it stands the same.
    let mut other = Terminal::new(20, 4, Hooks::new()).unwrap();
    other.write(&text);
    assert_eq!(
        other.read_text(9).unwrap(),
        term.read_text(9).unwrap(),
        "{step} at a time"
    );
    assert_eq!(other.cursor().unwrap(), term.cursor().unwrap());
    assert_eq!(term.stamps().unwrap(), []);
    (text, commands)
}

fn graphics(commands: &[&str]) -> Vec<Output<'static>> {
    commands
        .iter()
        .map(|c| Output::Graphics(c.as_bytes().to_vec()))
        .collect()
}

#[test]
fn a_programs_commands_are_taken_out_at_every_split() {
    let cases: [(&[u8], &[u8], &[&str]); 10] = [
        (b"a\x1b_Ga=T,i=1;QUJD\x1b\\b", b"a\x1b_\x1b\\b", &["a=T,i=1;QUJD"]),
        // Every other way libghostty's parser has into the same string.
        (b"a\x1bXGa=T\x1b\\b", b"a\x1bX\x1b\\b", &["a=T"]),
        (b"a\x1b^Ga=T\x1b\\b", b"a\x1b^\x1b\\b", &["a=T"]),
        (b"a\x1b[\x9fGa=T\x9cb", b"a\x1b[\x9f\x9cb", &["a=T"]),
        (b"a\x1b_\x98\x9e\xffGa=T\x1b\\b", b"a\x1b_\x1b\\b", &["a=T"]),
        // Given up: by CAN, by another escape sequence. Two in a row.
        (b"a\x1b_Ga=T\x18b", b"a\x1b_\x18b", &[]),
        (b"a\x1b_Ga=T\x1b[1mb", b"a\x1b_\x1b[1mb", &[]),
        (b"a\x1b_Ga=T\x1b_Ga=q\x1b\\b", b"a\x1b_\x1b_\x1b\\b", &["a=q"]),
        // Other strings of the kind stay the terminal's, whatever they hold.
        (b"a\x1b_xGa=T\x1b\\b", b"a\x1b_xGa=T\x1b\\b", &[]),
        (b"a\x1b]0;\x9fGa=T\x07b", b"a\x1b]0;\x9fGa=T\x07b", &[]),
    ];
    for (bytes, text, commands) in cases {
        for step in 1..=bytes.len() {
            let (got, taken) = split(bytes, step, 100);
            assert_eq!(
                taken,
                graphics(commands),
                "{:?} by {step}",
                String::from_utf8_lossy(bytes)
            );
            assert_eq!(got, text, "{:?} by {step}", String::from_utf8_lossy(bytes));
        }
    }
}

#[test]
fn a_command_over_the_limit_keeps_its_start() {
    let long = [&b"\x1b_Ga=T,i=7;"[..], &[b'A'; 5000], b"\x1b\\ok"].concat();
    for step in [1, 7, 6000] {
        let (text, commands) = split(&long, step, 4096);
        assert_eq!(text, b"\x1b_\x1b\\ok");
        let [Output::TooLong(start)] = &commands[..] else {
            panic!("{commands:?}")
        };
        assert!(start.len() <= 1024 && start.starts_with(b"a=T,i=7;AAA"));
    }
}

#[test]
fn write_lets_only_stamps_in() {
    let mut term = term(20, 4);
    term.write(b"\x1b_Ga=T,f=24,s=1,v=1,i=5;AAAA\x1b\\\x1b_Ga=t,f=24,s=1,v=1,o=z,i=6;eJxjYGAAAAADAAE=\x1b\\");
    assert_eq!(term.memory_usage().unwrap().image_bytes, 0);
    term.write(&shown(9, 2, 1));
    assert_eq!(term.stamps().unwrap().len(), 1);
}

fn stamp(rows: u32) -> Stamp {
    Stamp {
        key: PictureKey([rows as u8; 16]),
        width: 100,
        height: 50,
        source: [0, 0, 100, 50],
        size: [2 * 1024, rows * 1024],
        offset: [512, 256],
        rows,
    }
}

/// Image `id` on `cols` × `rows` cells at the cursor, which moves past it.
fn shown(id: u32, cols: u32, rows: u32) -> Vec<u8> {
    let place = Place::Cursor { z: 0, crop: None };
    let past = format!("{}\x1b[{cols}C", "\x1bD".repeat(rows as usize - 1));
    [
        picture::store(id, &stamp(rows).pixels()),
        picture::place(id, 1, cols, rows, place),
        past.into_bytes(),
    ]
    .concat()
}

/// Whatever a core sends, or a program through an older one: what is out of reach goes, and there is an end to the places.
/// libghostty would keep all of it and walk through all of it for each new one.
#[test]
fn stamps_do_not_pile_up() {
    let mut t = Terminal::with_scrollback(20, 4, Hooks::new(), 10, 1 << 20).unwrap();
    t.enable_pictures().unwrap();
    for id in 1..=20_000 {
        t.write(&shown(id, 1, 1));
        t.write(b"\r\n\n\n");
    }
    let stamps = t.stamps().unwrap();
    assert!(stamps.len() < 1100, "{}", stamps.len());
    assert!(stamps.iter().filter(|stamp| stamp.at.is_some()).count() > 1);
    assert!(stamps.iter().any(|stamp| stamp.image == 20_000));

    // Each screen for itself, also when most of them come on the other one.
    for id in 30_000..40_000 {
        let store = picture::store(id, &stamp(1).pixels());
        t.write(&store);
        if id % 1000 == 0 {
            t.write(b"\x1b[?1047h");
            t.write(&store);
            t.write(b"\x1b[?1047l");
        }
    }
    let images = t.memory_usage().unwrap().image_bytes;
    assert!(images < 2000 * 60, "{images}");
}

/// A program that draws an animation leaves every frame under the next one: the newest is on top, for one that attaches too.
#[test]
fn of_pictures_over_one_another_the_newest_is_on_top() {
    let mut t = term(20, 6);
    let key = |n: u32| PictureKey(std::array::from_fn(|at| n.to_be_bytes()[at % 4]));
    let put = |id: u32, z: i32| {
        let stamp = Stamp {
            key: key(id),
            ..stamp(2)
        };
        let place = Place::Cursor { z, crop: None };
        [picture::store(id, &stamp.pixels()), picture::place(id, 1, 2, 2, place)].concat()
    };
    for id in 1000..1100 {
        t.write(&put(id, 0));
        let keys: Vec<PictureKey> = pictures(&mut t).iter().map(|picture| picture.key).collect();
        assert_eq!(keys, (1000..=id).map(key).collect::<Vec<_>>());
    }
    t.write(&put(1, 5));
    t.write(&put(2, -5));
    let keys: Vec<PictureKey> = pictures(&mut t).iter().map(|picture| picture.key).collect();
    assert_eq!(
        (keys[0], keys[1], keys[101]),
        (key(2), key(1000), key(1)),
        "z comes first"
    );
    assert_eq!(pictures(&mut repainted(&t, usize::MAX)), pictures(&mut t));
}

#[test]
fn places_have_an_end() {
    let mut t = term(20, 4);
    t.write(&picture::store(7, &stamp(1).pixels()));
    let place = Place::Cursor { z: 0, crop: None };
    for _ in 0..20_000 {
        t.write(b"\x1b_Ga=p,i=7,c=1,r=1\x1b\\");
    }
    let full = t.stamps().unwrap().len();
    assert!((16384..16384 + 1024).contains(&full), "{full}");
    // There is room again once they are gone.
    t.write(&picture::delete(7));
    t.write(&picture::store(8, &stamp(1).pixels()));
    for placement in 1..=1100 {
        t.write(&picture::place(8, placement, 1, 1, place));
    }
    let again = t.stamps().unwrap().len();
    assert!((70..=1100).contains(&again), "{again}");

    // One stored just before the look at them all has its place yet to come.
    for before in 0..2100 {
        let id = 100 + before;
        t.write(&picture::store(id, &stamp(1).pixels()));
        t.write(b"\x1b[1m");
        t.write(&picture::place(id, 1, 1, 1, Place::Text));
        assert!(t.stamps().unwrap().iter().any(|stamp| stamp.image == id), "{before}");
        t.write(&picture::delete(id - 5));
    }
}

fn pictures(term: &mut Terminal) -> Vec<Picture> {
    let mut render = RenderState::new().unwrap();
    render.render(term, Instant::now()).unwrap().pictures.to_vec()
}

/// The cells of the pictures and where their areas start.
fn at(term: &mut Terminal) -> Vec<([i32; 4], [f32; 2])> {
    pictures(term)
        .iter()
        .map(|p| (p.cells, [p.area[0], p.area[1]]))
        .collect()
}

#[test]
fn a_picture_moves_with_its_row_and_is_cropped_by_a_scroll_region() {
    let mut t = term(20, 6);
    t.write(b"one\r\n  ");
    t.write(&shown(9, 2, 3));
    assert_eq!(t.cursor().unwrap(), (4, 3), "beside its last row");
    let [picture] = pictures(&mut t)[..] else { panic!() };
    assert_eq!(picture.cells, [2, 1, 2, 3]);
    assert_eq!(picture.area, [2.5, 1.25, 2.0, 3.0]);
    assert_eq!(
        (picture.key, picture.source, picture.fit),
        (stamp(3).key, [0, 0, 100, 50], false)
    );

    // Out of the screen by two rows, back by scrolling up in the history.
    t.write(b"\r\n\n\n\n\n");
    assert_eq!(at(&mut t), [([2, -2, 2, 3], [2.5, -1.75])]);
    t.scroll_viewport(zookeepr_vt::text::Scroll::Top).unwrap();
    assert_eq!(at(&mut t), [([2, 1, 2, 3], [2.5, 1.25])]);

    // In a scroll region it loses the rows that leave it.
    let mut t = term(20, 6);
    t.write(b"\x1b[2;5r\x1b[2;1H");
    t.write(&shown(9, 2, 3));
    t.write(b"\x1b[5;1H\n\n");
    assert_eq!(at(&mut t), [([0, 1, 2, 1], [0.5, -0.75])]);
    let again = repainted(&t, usize::MAX);
    assert_eq!(at(&mut { again }), [([0, 1, 2, 1], [0.5, -0.75])]);

    t.write(b"\x1b[2J");
    assert_eq!(at(&mut t), []);
}

/// A fresh terminal with `t`'s repaint.
fn repainted(t: &Terminal, history: usize) -> Terminal {
    let paint = t.repaint(history).unwrap().unwrap();
    let mut fresh = term(paint.cols, paint.rows);
    fresh.write(&paint.bytes);
    fresh
}

/// Text and pictures of the whole scrollback, row by row from the top.
fn whole(t: &mut Terminal) -> (String, Vec<[i32; 4]>) {
    let mut found = Vec::new();
    let mut render = RenderState::new().unwrap();
    let total = t.scrollback_rows().unwrap();
    for row in 0..=total {
        t.scroll_viewport(zookeepr_vt::text::Scroll::Row(row)).unwrap();
        for picture in render.render(t, Instant::now()).unwrap().pictures.iter() {
            let [x, y, w, h] = picture.cells;
            let cells = [x, y + row as i32, w, h];
            if !found.contains(&cells) {
                found.push(cells);
            }
        }
    }
    t.scroll_viewport(zookeepr_vt::text::Scroll::Bottom).unwrap();
    (t.read_text(1000).unwrap(), found)
}

#[test]
fn a_repaint_has_the_pictures_of_the_scrollback_where_they_were() {
    let mut t = term(12, 5);
    // A picture alone in rows, one within a long line that wraps over rows, one that reaches into the screen, and one in it.
    t.write(b"first\r\n");
    t.write(&shown(11, 3, 2));
    t.write(b"\r\nabcdefghijkl");
    t.write(b"mnop");
    t.write(&shown(12, 2, 1));
    t.write(b"qrstuvwxyzABCDEFGHIJKLMNOP\r\nnext\r\n");
    for line in 0..4 {
        t.write(format!("line {line}\r\n").as_bytes());
    }
    t.write(b"    ");
    t.write(&shown(13, 4, 4));
    t.write(b"\r\nx\r\ny");
    t.write(&shown(14, 1, 1));
    let (text, found) = whole(&mut t);
    assert_eq!(found.len(), 4, "{found:?}");
    let mut again = repainted(&t, usize::MAX);
    assert_eq!(whole(&mut again), (text, found));
    assert_eq!(again.cursor().unwrap(), t.cursor().unwrap());
    // Its wraps are still wraps.
    for t in [&mut t, &mut again] {
        t.resize(40, 5, 10, 20).unwrap();
    }
    assert_eq!(whole(&mut again), whole(&mut t));

    // Without history: what reaches into the screen, less its rows above.
    let mut t = term(12, 5);
    t.write(&shown(13, 4, 4));
    t.write(b"\r\na\r\nb\r\nc");
    assert_eq!(at(&mut t), [([0, -2, 4, 4], [0.5, -1.75])]);
    assert_eq!(at(&mut repainted(&t, 0)), [([0, 0, 4, 2], [0.5, -1.75])]);
}

#[test]
fn both_screens_keep_their_pictures_in_a_repaint() {
    let mut t = term(12, 5);
    t.write(b"main ");
    t.write(&shown(11, 2, 2));
    t.write(b"\x1b[?1049h\x1b[H\r\n");
    t.write(&shown(11, 3, 1));
    let mut again = repainted(&t, usize::MAX);
    assert_eq!(at(&mut again), at(&mut t));
    assert_eq!(at(&mut t)[0].0, [0, 1, 3, 1]);
    for t in [&mut t, &mut again] {
        t.write(b"\x1b[?1049l");
        assert_eq!(at(t)[0].0, [5, 0, 2, 2]);
    }
}

/// `rows` rows of `cols` placeholders for image 0x010203, placement 4, each cell numbered.
fn placeholders(cols: u32, rows: u32) -> String {
    const MARKS: [char; 5] = ['\u{305}', '\u{30d}', '\u{30e}', '\u{310}', '\u{312}'];
    let row = |y: u32| {
        let cells: String = (0..cols)
            .map(|x| format!("\u{10EEEE}{}{}", MARKS[y as usize], MARKS[x as usize]))
            .collect();
        format!("\x1b[38;2;1;2;3m\x1b[58:2::0:0:4m{cells}\x1b[39;59m")
    };
    (0..rows).map(row).collect::<Vec<_>>().join("\r\n")
}

#[test]
fn placeholders_show_their_piece_and_read_as_blanks() {
    let mut t = term(12, 6);
    t.write(&picture::store(0x10203, &stamp(0).pixels()));
    t.write(&picture::place(0x10203, 4, 5, 3, Place::Text));
    t.write(b"a\r\n");
    t.write(placeholders(5, 3).as_bytes());
    let whole = Picture {
        key: stamp(0).key,
        width: 100,
        height: 50,
        source: [0, 0, 100, 50],
        area: [0.0, 1.0, 5.0, 3.0],
        fit: true,
        cells: [0, 1, 5, 3],
        z: -1,
    };
    assert_eq!(pictures(&mut t), [whole]);
    let mut again = repainted(&t, usize::MAX);
    assert_eq!(pictures(&mut again), [whole]);
    assert_eq!(t.read_text(9).unwrap(), "a");

    // Overwritten in the middle: what is left on both sides.
    t.write(b"\x1b[3;3HX");
    let cells: Vec<_> = pictures(&mut t).iter().map(|p| (p.cells, p.area)).collect();
    let area = whole.area;
    assert_eq!(
        cells,
        [
            ([0, 1, 5, 1], area),
            ([0, 2, 2, 1], area),
            ([3, 2, 2, 1], area),
            ([0, 3, 5, 1], area)
        ]
    );
    assert_eq!(t.read_text(9).unwrap(), "a\n\n  X");

    // Without its image nothing is drawn, and no cell shows the character.
    t.write(&picture::delete(0x10203));
    let mut render = RenderState::new().unwrap();
    let frame = render.render(&mut t, Instant::now()).unwrap();
    assert!(frame.pictures.is_empty());
    let cells = frame.rows.iter().flat_map(|row| row.cells.iter());
    assert_eq!(cells.map(|cell| cell.text.as_str()).collect::<String>(), "aX");
}

/// A picture that stands still costs a frame nothing: the same list again.
#[test]
fn a_picture_that_stands_still_is_the_same_list() {
    let mut t = term(12, 6);
    let mut render = RenderState::new().unwrap();
    let mut frame = |t: &mut Terminal| render.render(t, Instant::now()).unwrap().pictures;
    let none = frame(&mut t);
    t.write(&shown(9, 2, 1));
    let first = frame(&mut t);
    assert!(none.is_empty() && first.len() == 1);
    t.write(b"text");
    assert!(std::sync::Arc::ptr_eq(&frame(&mut t), &first));
    t.write(b"\x1bc");
    assert!(frame(&mut t).is_empty());
    assert_eq!(t.stamps_generation(), 0);
}

/// A terminal that takes over in the middle of a command goes on with it.
#[test]
fn an_unfinished_command_goes_over() {
    for cut in 0..=12 {
        let bytes = b"\x1b_Ga=q;QUJD\x1b\\z";
        let mut first = term(12, 5);
        let mut commands = Vec::new();
        let mut take = |output: Output<'_>| {
            if let Output::Graphics(command) = output {
                commands.push(command);
            }
        };
        first.write_program(&bytes[..cut], 100, &mut |_, output| take(output));
        let mut second = repainted(&first, 0);
        if let Some(unfinished) = first.unfinished() {
            second.resume_unfinished(Unfinished::clone(unfinished));
        }
        second.write_program(&bytes[cut..], 100, &mut |_, output| take(output));
        assert_eq!(commands, [b"a=q;QUJD".to_vec()], "cut at {cut}");
        assert_eq!(second.read_text(9).unwrap(), "z", "cut at {cut}");
    }
}
