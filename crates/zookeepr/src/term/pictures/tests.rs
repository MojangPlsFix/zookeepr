use std::time::Instant;

use proptest::prelude::*;
use zookeepr_vt::Hooks;
use zookeepr_vt::render::{self, RenderState};

use super::command::tests::png;
use super::*;

/// A terminal of 20 × 8 cells of 10 × 20 pixels with its pictures, and a viewer that gets what a viewer gets.
struct Rig {
    vt: Terminal,
    pictures: Pictures,
    viewer: Terminal,
    answers: Vec<String>,
}

fn terminal() -> Terminal {
    let mut vt = Terminal::new(20, 8, Hooks::new()).expect("a terminal");
    vt.enable_pictures().expect("pictures");
    vt.resize(20, 8, 10, 20).expect("a size");
    vt
}

fn drawn(vt: &mut Terminal) -> Vec<render::Picture> {
    let mut render = RenderState::new().expect("a render state");
    render.render(vt, Instant::now()).expect("a frame").pictures.to_vec()
}

impl Rig {
    fn new() -> Rig {
        let mut pictures = Pictures::new();
        pictures.set_cell((10, 20));
        Rig {
            vt: terminal(),
            pictures,
            viewer: terminal(),
            answers: Vec::new(),
        }
    }

    fn feed(&mut self, bytes: &[u8]) {
        let answers = &mut self.answers;
        let mut reply = |answer: &[u8]| answers.push(String::from_utf8_lossy(answer).into_owned());
        let out = self.pictures.feed(&mut self.vt, bytes, &mut reply);
        self.viewer.write(&out);
    }

    /// Sends a command and returns its answers, without the string around them.
    fn send(&mut self, keys: &str, data: &[u8]) -> Vec<String> {
        self.answers.clear();
        self.feed(format!("\x1b_G{keys};{}\x1b\\", base64::encode(data)).as_bytes());
        let inside = |answer: &String| {
            let inside = answer
                .strip_prefix("\x1b_G")
                .and_then(|rest| rest.strip_suffix("\x1b\\"));
            inside.expect("an answer").to_owned()
        };
        self.answers.iter().map(inside).collect()
    }

    /// The pictures on the screen by width in pixels, with their cells; the viewer has the same.
    fn drawn(&mut self) -> Vec<(u32, [i32; 4])> {
        let drawn = drawn(&mut self.vt);
        assert_eq!(self::drawn(&mut self.viewer), drawn);
        drawn.iter().map(|picture| (picture.width, picture.cells)).collect()
    }

    fn widths(&mut self) -> Vec<u32> {
        let mut widths: Vec<u32> = self.drawn().into_iter().map(|(width, _)| width).collect();
        widths.sort_unstable();
        widths
    }

    /// The pictures kept for it.
    fn kept(&self) -> usize {
        store().of(self.pictures.terminal).count()
    }
}

#[test]
fn a_picture_is_shown_at_the_cursor_and_answered() {
    let mut rig = Rig::new();
    rig.feed(b"text\r\n");
    // 25 x 30 pixels, 5 of a cell in: three cells wide, two high.
    assert_eq!(rig.send("a=T,f=100,i=7,X=5", &png(25, 30)), ["i=7;OK"]);
    let [picture] = drawn(&mut rig.vt)[..] else {
        panic!("one picture")
    };
    assert_eq!(picture.cells, [0, 1, 3, 2]);
    let near = |got: [f32; 4], want: [f32; 4]| got.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.002);
    assert!(near(picture.area, [0.5, 1.0, 2.5, 1.5]), "{:?}", picture.area);
    assert_eq!(
        (picture.width, picture.height, picture.source),
        (25, 30, [0, 0, 25, 30])
    );
    assert_eq!(rig.vt.cursor().expect("a cursor"), (3, 2), "after its last row");
    assert_eq!(rig.widths(), [25]);
    let part = rig.pictures.part(picture.key, 0).expect("its bytes");
    assert_eq!(part.format, zookeepr_proto::picture::PictureFormat::Png);
    assert_eq!(base64::decode(&part.data), Some(png(25, 30)));
}

#[test]
fn a_picture_comes_byte_by_byte() {
    let mut rig = Rig::new();
    let command = format!("\x1b_Ga=T,f=100,i=7;{}\x1b\\on", base64::encode(&png(30, 20)));
    for byte in command.as_bytes() {
        rig.feed(&[*byte]);
    }
    assert_eq!(rig.widths(), [30]);
    assert_eq!(rig.viewer.read_text(9).expect("text"), "   on");
}

#[test]
fn a_console_host_gets_an_answer_as_keys() {
    assert_eq!(typed(b"\x1b_", false), &b"\x1b_"[..]);
    let keys = b"\x1b[0;0;27;1;0;1_\x1b[0;0;27;0;0;1_\x1b[0;0;95;1;0;1_\x1b[0;0;95;0;0;1_";
    assert_eq!(typed(b"\x1b_", true), &keys[..]);
}

#[test]
fn a_picture_comes_in_parts_of_its_bytes() {
    let mut rig = Rig::new();
    let data: Vec<u8> = (0..PICTURE_PART_MAX + 999).map(|n| n as u8).collect();
    let pixels = data.len() / 3;
    rig.send(&format!("a=T,f=24,i=1,s={},v=101,c=1,r=1", pixels / 101), &data);
    let key = drawn(&mut rig.vt)[0].key;
    let first = rig.pictures.part(key, 0).expect("a part");
    let got = base64::decode(&first.data).expect("base64");
    assert_eq!(got.len(), PICTURE_PART_MAX);
    let rest = rig.pictures.part(key, got.len() as u32).expect("the rest");
    let size = pixels / 101 * 101 * 3;
    assert_eq!((first.size, rest.size), (size as u32, size as u32));
    assert_eq!(
        [got, base64::decode(&rest.data).expect("base64")].concat(),
        data[..size]
    );
    assert_eq!(rig.pictures.part(key, size as u32).expect("the end").data, "");
    assert!(rig.pictures.part(key, size as u32 + 1).is_err());
    assert!(Pictures::new().part(key, 0).is_err(), "another terminal's");
}

#[test]
fn the_cells_a_picture_takes() {
    // 100 x 60 pixels: the keys, the cells, and the size in cells.
    for (keys, cells, size) in [
        ("", [10, 3], [10.0, 3.0]),
        ("c=5", [5, 2], [5.0, 1.5]),
        ("r=2", [7, 2], [6.6, 2.0]),
        ("c=4,r=4", [4, 4], [4.0, 4.0]),
        ("c=4,r=4,X=9,Y=30", [4, 4], [3.1, 3.05]),
        ("x=10,y=10,w=35,h=25", [4, 2], [3.5, 1.25]),
        ("x=90,w=50", [1, 3], [1.0, 3.0]),
        ("w=1,h=60,r=1", [1, 1], [0.1, 1.0]),
        ("w=0,h=0", [10, 3], [10.0, 3.0]),
        ("X=9,Y=19", [11, 4], [10.0, 3.0]),
        ("c=2000,r=1", [2000, 1], [2000.0, 1.0]),
    ] {
        let mut rig = Rig::new();
        rig.send(&format!("a=T,f=100,i=1,{keys}"), &png(100, 60));
        let picture = drawn(&mut rig.vt)[0];
        assert_eq!(picture.cells, [0, 0, cells[0], cells[1]], "{keys}");
        for (got, want) in picture.area[2..].iter().zip(size) {
            assert!((got - want).abs() < 0.002, "{keys}: {:?}", picture.area);
        }
    }
    let mut rig = Rig::new();
    rig.send("a=t,f=100,i=1", &png(100, 60));
    for (keys, refusal) in [
        ("x=100", "EINVAL"),
        ("y=60", "EINVAL"),
        ("c=2001", "EFBIG"),
        ("r=4294967295", "EFBIG"),
        ("P=1", "EINVAL"),
        ("i=9", "ENOENT"),
        ("I=9", "EINVAL"),
    ] {
        let answer = rig.send(&format!("a=p,i=1,{keys}"), b"");
        assert!(answer[0].contains(refusal), "{keys}: {answer:?}");
    }
    assert_eq!(rig.widths(), [0; 0]);
}

#[test]
fn answers_go_out_as_the_program_wants_them() {
    let mut rig = Rig::new();
    let picture = png(1, 1);
    assert_eq!(
        rig.send("a=q,i=31,s=1,v=1,f=24", b"AAA"),
        ["i=31;OK"],
        "the usual question"
    );
    assert_eq!(rig.kept(), 0);
    assert_eq!(
        rig.send("a=t,f=100,I=5,p=3", &picture),
        ["i=1,I=5,p=3;OK"],
        "it is told its id"
    );
    assert_eq!(rig.send("a=t,f=100,I=5", &picture), ["i=2,I=5;OK"]);
    assert_eq!(rig.send("a=t,f=100,i=8", &picture), ["i=8;OK"]);
    assert_eq!(rig.send("a=p,I=5", b""), ["i=2,I=5;OK"], "the newest of the number");
    assert_eq!(rig.send("a=t,f=100", &picture), [""; 0], "nobody could tell whose");
    assert_eq!(rig.send("a=t,f=100,i=3,q=1", &picture), [""; 0]);
    assert_eq!(rig.send("a=t,f=100,i=3,q=1", b"no"), ["i=3;EINVAL: invalid image data"]);
    assert_eq!(rig.send("a=t,f=100,i=3,q=2", b"no"), [""; 0]);
    assert_eq!(
        rig.send("a=t,f=100,i=3,I=4", &picture),
        [format!("i=3,I=4;{}", command::BOTH_IDS)]
    );
    // No path is opened, whatever stands there.
    for medium in ["f", "t", "s"] {
        for action in ["q", "T"] {
            let answer = rig.send(&format!("a={action},f=100,i=4,t={medium}"), b"/etc/passwd");
            assert_eq!(answer, [format!("i=4;{}", command::MEDIUM)]);
        }
    }
    assert_eq!(
        rig.send("a=f,i=1,s=1,v=1", b"AAAA"),
        [format!("i=1;{}", command::ANIMATION)]
    );
    assert_eq!(rig.send("a=p,i=1", b""), ["i=1;OK"], "its first picture stays");
    assert_eq!(rig.send("a=c,i=1", b""), [format!("i=1;{}", command::ANIMATION)]);
    assert_eq!(rig.send("a=a,i=1,s=3", b""), [""; 0]);
    assert_eq!(rig.send("i=xx", b""), [""; 0]);
    rig.feed(b"\x1b_Ga=q,i=1,s=1,v=1,f=24;!!!!\x1b\\");
    assert_eq!(rig.answers, ["\x1b_Gi=1;EINVAL: invalid image data\x1b\\"]);
}

#[test]
fn a_picture_in_parts_is_one_answered_once() {
    let mut rig = Rig::new();
    let data = png(30, 20);
    assert_eq!(rig.send("a=T,f=100,i=7,m=1", &data[..9]), [""; 0]);
    assert_eq!(rig.send("m=1", &data[9..30]), [""; 0]);
    rig.feed(b"and text between");
    assert_eq!(rig.send("m=0", &data[30..]), ["i=7;OK"]);
    assert_eq!(rig.drawn(), [(30, [16, 0, 3, 1])]);

    // Quiet from any part on; one that says all its keys again is still the same.
    rig.send("a=T,f=100,i=8,m=1", &data[..9]);
    assert_eq!(rig.send("a=T,f=100,i=8,q=2,m=0", &data[9..]), [""; 0]);
    assert_eq!(rig.widths(), [30, 30]);

    // Given up by a program that ended, by a deletion, by a file.
    for next in ["a=T,f=100,i=9", "a=d,d=i,i=99", "a=q,i=9,t=f"] {
        let mut rig = Rig::new();
        rig.send("a=T,f=100,i=7,m=1", &data[..9]);
        rig.send(next, &data);
        assert_eq!(
            rig.send("m=0", &data[9..]).len(),
            usize::from(next.contains("a=q")),
            "{next}"
        );
    }
    let mut rig = Rig::new();
    rig.send("a=T,f=100,i=7,m=1", &data[..9]);
    assert_eq!(
        rig.send("a=T,f=100,i=7,t=f", b"x"),
        [format!("i=7;{}", command::MEDIUM)]
    );
    // One that failed takes the rest of its parts with it and answers at the end.
    let mut rig = Rig::new();
    assert_eq!(rig.send("a=T,f=100,i=7,t=f,m=1", b"x"), [""; 0]);
    assert_eq!(rig.send("m=1", b"x"), [""; 0]);
    assert_eq!(rig.send("m=0", b"x"), [format!("i=7;{}", command::MEDIUM)]);
}

#[test]
fn parts_without_end_stop_being_kept() {
    let mut rig = Rig::new();
    let part = vec![0; PICTURE_MAX_BYTES / 2];
    rig.send("a=T,i=7,s=9,v=9,m=1", &part);
    rig.send("m=1", &part);
    let bytes = |rig: &Rig| rig.pictures.state.loading.as_ref().map(|loading| loading.data.len());
    assert_eq!(bytes(&rig), Some(PICTURE_MAX_BYTES));
    rig.send("m=1", b"x");
    assert_eq!(bytes(&rig), Some(0));
    assert_eq!(rig.send("m=0", b""), [format!("i=7;{}", command::TOO_LARGE)]);
}

#[test]
fn a_command_that_is_too_long_is_answered() {
    let mut rig = Rig::new();
    rig.feed(b"\x1b_Ga=T,i=7,f=32;");
    for _ in 0..=COMMAND_MAX >> 20 {
        rig.feed(&vec![b'A'; 1 << 20]);
    }
    rig.feed(b"\x1b\\on");
    assert_eq!(rig.answers, [format!("\x1b_Gi=7;{}\x1b\\", command::TOO_LARGE)]);
    assert_eq!(rig.vt.read_text(9).expect("text"), "on");
}

#[test]
fn an_id_used_again_is_a_new_picture() {
    let mut rig = Rig::new();
    rig.send("a=T,f=100,i=7", &png(10, 20));
    rig.send("a=p,i=7,p=2", b"");
    assert_eq!(rig.widths(), [10, 10]);
    rig.send("a=t,f=100,i=7", &png(11, 20));
    assert_eq!(
        (rig.widths(), rig.kept()),
        (vec![], 1),
        "the places go with the old one"
    );
    rig.send("a=p,i=7", b"");
    assert_eq!(rig.widths(), [11]);
    // Also when the new one is nothing.
    rig.send("a=t,f=100,i=7", b"no");
    assert_eq!((rig.widths(), rig.kept()), (vec![], 0));
}

/// An app of alpha 5 takes no picture: its text and cursor stand where they stand in the core all the same.
#[test]
fn a_viewer_without_pictures_has_the_text_in_its_rows() {
    // The cell it is placed at, its keys, and the cursor after it.
    for (at, keys, after) in [
        ("1;1", "c=3,r=4", (3, 3)),
        ("2;5", "c=3,r=1", (7, 1)),
        ("1;1", "c=3,r=4,C=1", (0, 0)),
        ("1;18", "c=2,r=2", (19, 1)),
        ("1;18", "c=3,r=2", (0, 2)),
        ("7;1", "c=1,r=5", (1, 7)),
        ("8;18", "c=9,r=1", (0, 7)),
        ("3;1", "c=1,r=2000", (1, 7)),
    ] {
        let mut rig = Rig::new();
        rig.viewer = Terminal::new(20, 8, Hooks::new()).expect("a terminal");
        rig.feed(format!("one\r\ntwo\r\nthree\x1b[{at}H").as_bytes());
        rig.send(&format!("a=T,f=100,i=1,{keys}"), &png(30, 30));
        let cursors = [&rig.vt, &rig.viewer].map(|vt| vt.cursor().expect("a cursor"));
        assert_eq!(cursors, [after; 2], "{at} {keys}");
        rig.feed(b"next");
        let text = [&rig.vt, &rig.viewer].map(|vt| vt.read_text(99).expect("text"));
        assert_eq!(text[0], text[1], "{at} {keys}");
        // The last one, which is taller than the screen: a screen's rows.
        assert!(rig.vt.scrollback_rows().expect("rows") <= 8, "{at} {keys}");
    }
}

#[test]
fn a_named_place_moves() {
    let mut rig = Rig::new();
    rig.send("a=T,f=100,i=7,p=3", &png(10, 20));
    rig.feed(b"\x1b[4;5H");
    rig.send("a=p,i=7,p=3", b"");
    assert_eq!(rig.drawn(), [(10, [4, 3, 1, 1])]);
    rig.send("a=p,i=7,p=4,C=1", b"");
    rig.send("a=p,i=7", b"");
    assert_eq!(rig.widths().len(), 3);
}

#[test]
fn what_each_deletion_takes() {
    // Image 1 (10 wide) at (0, 0) as place 5 and at (4, 3), image 2 (20 wide, two rows, z 9) at (8, 2), image 3 stored.
    let scene = || {
        let mut rig = Rig::new();
        rig.send("a=T,f=100,i=1,p=5,I=0", &png(10, 20));
        rig.feed(b"\x1b[4;5H");
        rig.send("a=p,i=1", b"");
        rig.feed(b"\x1b[3;9H");
        rig.send("a=T,f=100,i=2,z=9,C=1", &png(20, 40));
        rig.send("a=t,f=100,i=3", &png(30, 20));
        rig
    };
    // The deletion, what still shows, and how many pictures are still kept.
    for (keys, shows, kept) in [
        ("", vec![], 3),
        ("d=a", vec![], 3),
        ("d=A", vec![], 1),
        ("d=i,i=1", vec![20], 3),
        ("d=I,i=1", vec![20], 2),
        ("d=i,i=1,p=5", vec![10, 20], 3),
        ("d=I,i=1,p=5", vec![10, 20], 3),
        ("d=I,i=3", vec![10, 10, 20], 2),
        ("d=c", vec![10, 10], 3),
        ("d=C", vec![10, 10], 2),
        ("d=P,x=10,y=4", vec![10, 10], 2),
        ("d=p,x=10,y=5", vec![10, 10, 20], 3),
        ("d=q,x=9,y=3,z=8", vec![10, 10, 20], 3),
        ("d=q,x=9,y=3,z=9", vec![10, 10], 3),
        ("d=X,x=1", vec![10, 20], 3),
        ("d=Y,y=4", vec![10], 2),
        ("d=z,z=9", vec![10, 10], 3),
        ("d=z,z=0", vec![20], 3),
        ("d=R,x=1,y=2", vec![], 1),
        ("d=r,x=2,y=9", vec![10, 10], 3),
        ("d=r,x=9,y=2", vec![10, 10, 20], 3),
        ("d=n,I=1", vec![10, 10, 20], 3),
        ("d=n", vec![10, 10, 20], 3),
        ("d=f,i=1", vec![10, 10, 20], 3),
    ] {
        let mut rig = scene();
        assert_eq!(rig.send(&format!("a=d,{keys}"), b""), [""; 0]);
        assert_eq!((rig.widths(), rig.kept()), (shows, kept), "{keys}");
    }
    let mut rig = Rig::new();
    rig.send("a=T,f=100,I=6", &png(10, 20));
    rig.send("a=T,f=100,I=6", &png(20, 20));
    rig.send("a=d,d=N,I=6", b"");
    assert_eq!((rig.widths(), rig.kept()), (vec![10], 1), "the newest of the number");
    rig.send("a=d,d=I,I=6", b"");
    assert_eq!(rig.kept(), 1, "a number is no id");
    // The newest is not the one with the highest id.
    rig.send("a=T,f=100,I=6", &png(20, 20));
    rig.send("a=d,d=I,i=1", b"");
    rig.send("a=T,f=100,I=6", &png(30, 20));
    rig.send("a=d,d=N,I=6", b"");
    assert_eq!(rig.widths(), [20]);
}

#[test]
fn a_picture_without_a_name_goes_with_its_place() {
    let mut rig = Rig::new();
    rig.send("a=T,f=100", &png(10, 20));
    assert_eq!((rig.widths(), rig.kept()), (vec![10], 1));
    rig.feed(b"\x1b[2J");
    assert_eq!((rig.widths(), rig.kept()), (vec![], 0));
    // One with a name can be shown again.
    rig.send("a=T,f=100,i=4", &png(10, 20));
    rig.feed(b"\x1b[2J");
    assert_eq!((rig.widths(), rig.kept()), (vec![], 1));
    rig.send("a=p,i=4", b"");
    assert_eq!(rig.widths(), [10]);
    rig.feed(b"\x1bc");
    assert_eq!((rig.widths(), rig.kept()), (vec![], 0), "a full reset takes all");
}

#[test]
fn each_screen_has_its_own() {
    let mut rig = Rig::new();
    rig.send("a=T,f=100,i=4", &png(10, 20));
    rig.feed(b"\x1b[?1049h");
    assert_eq!(rig.widths(), [0; 0]);
    assert!(rig.send("a=p,i=4", b"")[0].contains("ENOENT"));
    rig.send("a=T,f=100,i=4", &png(20, 20));
    assert_eq!(rig.widths(), [20]);
    rig.send("a=d,d=I,i=4", b"");
    rig.feed(b"\x1b[?1049l");
    assert_eq!((rig.widths(), rig.kept()), (vec![10], 1));
    rig.feed(b"\x1b[?1049h");
    rig.send("a=T,f=100,i=4", &png(10, 20));
    rig.send("a=d,d=I,i=4", b"");
    assert_eq!(rig.kept(), 1, "the main screen has the same picture");
}

fn placeholders(id: u32, cells: usize) -> String {
    format!("\x1b[38;5;{id}m{}\x1b[39m", "\u{10EEEE}\u{305}".repeat(cells))
}

#[test]
fn placeholders_show_an_image_in_text() {
    let mut rig = Rig::new();
    rig.send("a=t,f=100,i=42", &png(100, 60));
    assert_eq!(rig.send("a=p,U=1,i=42,c=5,r=2,x=50", b""), ["i=42;OK"]);
    rig.feed(placeholders(42, 5).as_bytes());
    let [picture] = drawn(&mut rig.vt)[..] else {
        panic!("one picture")
    };
    assert_eq!(
        (picture.cells, picture.area, picture.fit),
        ([0, 0, 5, 1], [0.0, 0.0, 5.0, 2.0], true)
    );
    assert_eq!(
        picture.source,
        [0, 0, 100, 60],
        "the whole picture, whatever part was named"
    );
    assert_eq!(rig.widths(), [100]);
    // Its size again, the old one forgotten.
    rig.send("a=p,U=1,i=42,c=4,r=1", b"");
    assert_eq!(drawn(&mut rig.vt)[0].area, [0.0, 0.0, 4.0, 1.0]);
    // Clearing the screen leaves it to be shown again.
    rig.feed(format!("\x1b[2J\x1b[H{}", placeholders(42, 2)).as_bytes());
    assert_eq!(rig.widths(), [100]);
    rig.send("a=d,d=a", b"");
    assert_eq!(rig.widths(), [100], "not a place on the screen");
    rig.send("a=p,U=1,i=42,p=2,c=3,r=1", b"");
    rig.send("a=d,d=i,i=42,p=2", b"");
    assert_eq!(
        (rig.widths(), rig.pictures.state.screens[0].in_text.len()),
        (vec![100], 1)
    );
    rig.send("a=d,d=I,i=42", b"");
    assert_eq!((rig.widths(), rig.kept()), (vec![], 0));
}

#[test]
fn a_programs_number_that_is_one_of_ours_is_its_own() {
    let mut rig = Rig::new();
    rig.send("a=T,f=100,i=1", &png(10, 20));
    let ours = *STAMP_IDS.start();
    rig.send(&format!("a=t,f=100,i={ours}"), &png(20, 20));
    rig.send(&format!("a=p,U=1,i={ours},c=2,r=1"), b"");
    assert_eq!(rig.widths(), [0; 0]);
    rig.feed(format!("\x1b[38;5;0m\u{10EEEE}\u{305}\u{305}{}", mark(ours >> 24)).as_bytes());
    assert_eq!(rig.widths(), [20]);
    rig.pictures.state.next_stamp = ours;
    rig.send("a=p,i=1", b"");
    assert_eq!(rig.widths(), [10, 20]);
    let stamp = *rig.pictures.state.screens[0].stamps.keys().next().expect("a stamp");
    rig.send(&format!("a=d,d=I,i={stamp}"), b"");
    assert_eq!(rig.widths(), [10, 20], "a stamp's number is none of the program's");
    rig.pictures.state.next_stamp = *STAMP_IDS.end();
    rig.send("a=p,i=1", b"");
    rig.send("a=p,i=1", b"");
    assert_eq!(rig.widths(), [10, 10, 10, 20], "the numbers start again");
}

/// The mark for the high byte 0xe0 of an id.
fn mark(high: u32) -> char {
    assert_eq!(high, 0xe0);
    '\u{2deb}'
}

#[test]
fn a_flood_leaves_the_newest() {
    let mut rig = Rig::new();
    for n in 1..=IMAGES_MAX as u32 + 5 {
        rig.send(&format!("a=t,f=100,q=2,i={n}"), &png(n, 1));
        if n == 1 {
            rig.send("a=p,i=1", b"");
        }
    }
    let images = &rig.pictures.state.screens[0].images;
    assert_eq!(images.len(), IMAGES_MAX);
    assert!(
        images.contains_key(&1) && !images.contains_key(&6) && images.contains_key(&7),
        "what shows stays longer"
    );
    for _ in 0..PLACES_MAX + 10 {
        rig.feed(b"\x1b_Ga=p,i=1029,q=2,C=1;\x1b\\");
    }
    assert_eq!(rig.pictures.state.screens[0].stamps.len(), PLACES_MAX);
    assert_eq!(rig.vt.stamps().expect("stamps").len(), PLACES_MAX);
    assert_eq!(rig.widths(), [1029; PLACES_MAX]);
    for n in 0..PLACES_MAX + 10 {
        rig.feed(format!("\x1b_Ga=p,U=1,c=1,r=1,i=1029,q=2,p={};\x1b\\", n + 1).as_bytes());
    }
    assert_eq!(rig.pictures.state.screens[0].in_text.len(), PLACES_MAX);
}

/// What scrolls out of the scrollback is gone, without a word from the program.
#[test]
fn places_go_with_the_scrollback() {
    let mut rig = Rig {
        vt: Terminal::with_scrollback(20, 8, Hooks::new(), 10, 1 << 20).expect("a terminal"),
        ..Rig::new()
    };
    rig.vt.enable_pictures().expect("pictures");
    for _ in 0..40 {
        rig.send("a=T,f=100,q=2", &png(10, 20));
        rig.feed("\r\n".repeat(200).as_bytes());
    }
    for _ in 0..ASK_AFTER {
        rig.send("a=T,f=100,q=2,C=1", &png(20, 20));
    }
    let on = &rig.pictures.state.screens[0];
    assert!(on.stamps.len() < ASK_AFTER as usize + 20, "{}", on.stamps.len());
}

/// A picture the store gave up is answered as missing, so the program sends it again.
#[test]
fn a_picture_given_up_is_missing() {
    let mut rig = Rig::new();
    rig.send("a=T,f=100,i=4", &png(10, 20));
    let key = drawn(&mut rig.vt)[0].key;
    store().remove(rig.pictures.terminal, key);
    assert!(rig.pictures.part(key, 0).is_err());
    assert_eq!(rig.widths(), [10], "its place stays");
    assert!(rig.send("a=p,i=4", b"")[0].contains("ENOENT"));
    rig.send("a=T,f=100,i=4", &png(10, 20));
    assert!(rig.pictures.part(key, 0).is_ok());
    assert_eq!(rig.widths(), [10]);
}

#[test]
fn a_terminal_that_ends_keeps_nothing() {
    let mut rig = Rig::new();
    rig.send("a=t,f=100,i=4", &png(10, 20));
    assert_eq!(rig.kept(), 1);
    let terminal = rig.pictures.terminal;
    drop(rig);
    assert_eq!(store().of(terminal).count(), 0);
}

#[test]
fn a_cell_of_no_size_is_not_known() {
    let mut rig = Rig::new();
    for unknown in [(0, 0), (0, 5), (5, 0)] {
        rig.pictures.set_cell(unknown);
        assert_eq!(rig.pictures.cell(), (10, 20));
    }
    rig.pictures.set_cell((20, 40));
    assert_eq!(rig.pictures.cell(), (20, 40));
}

#[test]
fn text_without_pictures_is_passed_on_as_it_is() {
    let mut rig = Rig::new();
    let bytes = b"text \x1b[1mbold\x1b]0;title\x07";
    let out = rig.pictures.feed(&mut rig.vt, bytes, &mut |_| {});
    assert!(matches!(out, Cow::Borrowed(same) if same.as_ptr() == bytes.as_ptr() && same.len() == bytes.len()));
}

/// `rig`'s terminal as the next core has it, handed over within `max` bytes.
fn handed_over(rig: &Rig, max: usize) -> Rig {
    let paint = rig.vt.repaint_final(usize::MAX).expect("a repaint");
    let bytes = [rig.pictures.hand_over(&rig.vt, max), paint.bytes].concat();
    let mut next = Rig::new();
    next.pictures.take_over(&mut next.vt, &bytes);
    next.viewer
        .write(&next.vt.repaint_final(usize::MAX).expect("a repaint").bytes);
    // A core that knows nothing of pictures shows the text.
    let mut old = Terminal::new(20, 8, Hooks::new()).expect("a terminal");
    old.write(&bytes);
    assert_eq!(old.read_text(99).expect("text"), next.vt.read_text(99).expect("text"));
    next
}

#[test]
fn the_next_core_goes_on_with_the_pictures() {
    let mut rig = Rig::new();
    rig.feed(b"main ");
    rig.send("a=T,f=100,i=4,p=2", &png(10, 20));
    rig.send("a=t,f=100,i=5", &png(20, 20));
    rig.feed(b"\x1b[?1049h");
    rig.send("a=T,f=100,I=6", &png(30, 20));
    let whole = png(40, 20);
    rig.send("a=T,f=100,i=9,m=1", &whole[..20]);
    rig.feed(&b"\x1b_Gm=0;"[..5]);

    let mut next = handed_over(&rig, usize::MAX);
    assert_eq!(next.pictures.state, rig.pictures.state);
    assert_eq!((next.widths(), next.kept()), (vec![30], 3));
    let rest = format!("m=0;{}\x1b\\\x1b[?1049l", base64::encode(&whole[20..]));
    next.feed(&rest.as_bytes()[2..]);
    assert_eq!(next.answers, ["\x1b_Gi=9;OK\x1b\\"]);
    assert_eq!(next.widths(), [10]);
    next.send("a=p,i=5", b"");
    next.send("a=d,d=i,i=4,p=2", b"");
    assert_eq!(next.widths(), [20]);
    let key = drawn(&mut next.vt)[0].key;
    assert_eq!(
        base64::decode(&next.pictures.part(key, 0).expect("bytes").data),
        Some(png(20, 20))
    );

    // Without room for a picture its place is still there.
    let mut rig = Rig::new();
    rig.send("a=T,f=100,i=4", &png(10, 20));
    let all = rig.pictures.hand_over(&rig.vt, usize::MAX).len();
    assert_eq!(handed_over(&rig, all).kept(), 1);
    let mut next = handed_over(&rig, all - 1);
    assert_eq!((next.widths(), next.kept()), (vec![10], 0));
    let state = rig.pictures.hand_over(&rig.vt, all - 1).len();
    assert_eq!(rig.pictures.hand_over(&rig.vt, state).len(), state);
    assert_eq!(rig.pictures.hand_over(&rig.vt, state - 1), b"");
    let mut next = handed_over(&rig, 9);
    assert_eq!((next.widths(), next.kept()), (vec![10], 0));
    assert_eq!(Rig::new().pictures.hand_over(&terminal(), 9999), b"");
}

#[test]
fn a_tail_that_starts_in_a_picture_is_known() {
    for (tail, inside) in [
        (&b"QUJDRA==\x1b\\text"[..], true),
        (b"f=100,m=1;QUJD\x1b\\", true),
        (b"\x1b\\text", true),
        (b"some text\x1b\\", false),
        (b"text\x1b[1m", false),
        (b"QUJD", false),
        (b"", false),
        (&[b'A'; 4096], true),
    ] {
        assert_eq!(starts_inside(tail), inside, "{:?}", String::from_utf8_lossy(tail));
    }
}

/// Bytes a hostile program may send: commands of every kind with odd numbers, cut and joined, and other output.
fn hostile() -> impl Strategy<Value = Vec<u8>> {
    let number = prop_oneof![0u32..12, Just(u32::MAX), Just(0xe000_0000), any::<u32>()];
    let key = proptest::sample::select(b"iIpfsvtmxywhXYcrCUzPQqdoS".to_vec());
    let pair = (key, number).prop_map(|(key, value)| format!(",{}={value}", char::from(key)));
    let letters = proptest::sample::select(vec![
        ",d=A", ",d=i", ",d=C", ",d=x", ",d=r", ",t=f", ",o=z", ",U=1", ",f=100",
    ]);
    let keys = proptest::collection::vec(prop_oneof![3 => pair, 2 => letters.prop_map(str::to_owned)], 0..6);
    let data = prop_oneof![
        Just(png(30, 30)),
        Just(png(9, 200)),
        Just(vec![0; 48]),
        proptest::collection::vec(any::<u8>(), 0..40),
    ];
    let action = proptest::sample::select(b"tTTTpppdqfac".to_vec());
    let command = (action, keys, data).prop_map(|(action, keys, data)| {
        let text = format!(
            "\x1b_Ga={}{};{}\x1b\\",
            char::from(action),
            keys.concat(),
            base64::encode(&data)
        );
        text.into_bytes()
    });
    let other = proptest::sample::select(vec![
        &b"text "[..],
        b"\r\n\n\n",
        b"\x1b[2J",
        b"\x1b[3J",
        b"\x1b[?1049h",
        b"\x1b[?1049l",
        b"\x1b[3;6r",
        b"\x1b[r",
        b"\x1b[5T",
        b"\x1bM",
        b"\x1bc",
        b"\x1b[38;5;3m\xf4\x8e\xbb\xae\xcc\x85\xcc\x85",
        b"\x1b_G",
        b"\x1b_",
        b"\x1b",
        b"\x9f",
        b"\x9c",
        b"\x18",
        b"\x1bX",
    ]);
    let piece = prop_oneof![3 => command, 2 => other.prop_map(<[u8]>::to_vec), 1 => proptest::collection::vec(any::<u8>(), 0..9)];
    proptest::collection::vec(piece, 1..40).prop_map(|pieces| pieces.concat())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 400, failure_persistence: None, ..ProptestConfig::default() })]

    /// Whatever a program sends, in whatever pieces: a viewer sees what the core has, also one that comes later or has the
    /// next core; the numbers stay within their limits; and nothing is kept that no image is of.
    #[test]
    fn nothing_a_program_sends_gets_out_of_hand(bytes in hostile(), step in 1usize..200) {
        let mut rig = Rig::new();
        for part in bytes.chunks(step) {
            rig.feed(part);
        }
        let shown = rig.drawn();
        prop_assert_eq!(rig.viewer.read_text(99).expect("text"), rig.vt.read_text(99).expect("text"));
        let state = &rig.pictures.state;
        for screen in &state.screens {
            prop_assert!(screen.images.len() <= IMAGES_MAX && screen.stamps.len() <= PLACES_MAX);
        }
        let images: BTreeSet<PictureKey> =
            state.screens.iter().flat_map(|screen| screen.images.values()).map(|image| image.key).collect();
        prop_assert_eq!(rig.kept(), images.len());
        prop_assert!(rig.answers.iter().all(|answer| answer.starts_with("\x1b_G") && answer.ends_with("\x1b\\")));
        // The rest of a stream ends whatever is unfinished, for both.
        let mut next = handed_over(&rig, usize::MAX);
        prop_assert_eq!(next.drawn(), shown);
        rig.feed(b"\x18\x1b\\.");
        next.feed(b"\x18\x1b\\.");
        prop_assert_eq!(next.drawn(), rig.drawn());
    }
}
