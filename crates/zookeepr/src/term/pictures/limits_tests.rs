//! What a program can make of the limits: every size and count it chooses, as often as it likes.

use super::*;
use crate::core::holder_proto::{self, MAX_PAYLOAD};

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
    for _ in 0..STAMP_PLACES_MAX + 10 {
        rig.feed(b"\x1b_Ga=p,i=1029,q=2,C=1;\x1b\\");
    }
    assert_eq!(rig.pictures.state.screens[0].stamps.len(), STAMP_PLACES_MAX);
    assert_eq!(rig.vt.stamps().expect("stamps").len(), STAMP_PLACES_MAX);
    assert_eq!(rig.widths(), [1029; STAMP_PLACES_MAX]);
    // The places in the text count with them, and the oldest goes, whatever its number.
    for n in 0..STAMP_PLACES_MAX as u32 {
        rig.feed(format!("\x1b_Ga=p,U=1,c=1,r=1,i=1029,q=2,p={};\x1b\\", 9999 - n).as_bytes());
    }
    let on = |rig: &Rig| {
        let on = &rig.pictures.state.screens[0];
        let ends = [on.in_text.first(), on.in_text.last()].map(|place| place.expect("a place").placement);
        (on.stamps.len(), on.in_text.len(), ends)
    };
    assert_eq!(on(&rig), (0, STAMP_PLACES_MAX, [9999, 5904]));
    rig.feed(b"\x1b_Ga=p,U=1,c=1,r=1,i=1029,q=2,p=9999\x1b\\");
    assert_eq!(on(&rig), (0, STAMP_PLACES_MAX, [9998, 9999]), "again is not one more");
    rig.feed(b"\x1b_Ga=p,i=1029,q=2,C=1\x1b\\");
    assert_eq!(on(&rig), (1, STAMP_PLACES_MAX - 1, [9997, 9999]));
    assert_eq!(rig.vt.stamps().expect("stamps").len(), STAMP_PLACES_MAX);
    assert_eq!(rig.viewer.stamps().expect("stamps").len(), STAMP_PLACES_MAX);
}

/// A few bytes ask for a place of 2,000 rows, whose stamp has thousands: what a repaint takes of them has its limit.
#[test]
fn the_stamps_of_a_screen_have_a_size() {
    let mut rig = Rig::new();
    rig.send("a=t,f=100,q=2,i=1", &png(30, 30));
    let bare = rig.vt.repaint_final(0).expect("a repaint").bytes.len();
    let taken = |rig: &Rig| rig.vt.repaint_final(0).expect("a repaint").bytes.len() - bare;
    for n in 0..400 {
        rig.feed(format!("\x1b_Ga=p,i=1,q=2,C=1,r=2000,c=9,z=-{n}\x1b\\").as_bytes());
    }
    let (tall, bytes) = (rig.widths().len(), taken(&rig));
    assert!(
        tall > 100 && bytes < STAMP_BYTES_MAX && bytes > STAMP_BYTES_MAX * 9 / 10,
        "{tall} in {bytes}"
    );
    // As many of the ordinary ones as there may be fit.
    for _ in 0..STAMP_PLACES_MAX {
        rig.feed(b"\x1b_Ga=p,i=1,q=2,C=1,c=1000,r=1,z=-2147483648\x1b\\");
    }
    assert_eq!(rig.widths().len(), STAMP_PLACES_MAX);
    assert!(taken(&rig) < STAMP_BYTES_MAX);
}

/// Bytes on their way are no way around the limits: they count, in parts and in one command, and they go for older pictures.
#[test]
fn a_picture_on_its_way_counts() {
    let mut rig = Rig::new();
    let coming = |rig: &Rig| {
        let store = store();
        let kept = store.of(rig.pictures.terminal);
        let kept: usize = kept.map(|(_, picture)| picture.data.len() + 256).sum();
        store.total() - kept
    };
    let others = coming(&rig);
    rig.send("a=t,f=24,s=1000,v=8000,i=1", &vec![0; 24_000_000]);
    assert_eq!((rig.kept(), coming(&rig) - others), (1, 0));
    rig.send("a=t,f=24,s=1000,v=8000,i=2,m=1", &vec![0; 6_000_000]);
    assert_eq!((rig.kept(), coming(&rig) - others), (1, 6_000_000));
    rig.feed(b"\x1b_Gm=1;");
    rig.feed(&vec![b'A'; 4_000_000]);
    assert_eq!((rig.kept(), coming(&rig) - others), (0, 10_000_004));
    // With the parts it is one picture on its way, no more.
    rig.feed(&vec![b'A'; COMMAND_MAX - 10_000_000]);
    assert!(coming(&rig) - others < 6_002_000, "given up");
    rig.feed(b"\x1b\\");
    assert_eq!(rig.answers, ["\x1b_Gi=2;EFBIG: the picture is too large\x1b\\"]);
    rig.send("a=d", b"");
    assert_eq!(coming(&rig) - others, 0);
}

/// However many terminals take a picture at once.
#[test]
fn all_that_is_on_its_way_has_a_limit() {
    let mut rig = Rig::new();
    let other = u64::MAX;
    store().coming(other, store::ALL_MAX - 100_000);
    rig.send("a=t,f=24,s=1000,v=100,i=1,m=1", &[0; 90_000]);
    assert_eq!(rig.pictures.coming, 90_000);
    rig.send("m=1", &[0; 20_000]);
    assert_eq!(rig.pictures.coming, 0);
    assert_eq!(rig.send("m=0", &[0; 20_000]), ["i=1;EFBIG: the picture is too large"]);
    // One without a picture's bytes is read all the same.
    rig.send("a=t,f=24,s=1000,v=100,i=1,m=1", &[0; 90_000]);
    rig.feed(b"\x1b_Ga=p,i=77;");
    rig.feed(&[b'A'; 40_000]);
    rig.feed(b"\x1b\\");
    assert_eq!(rig.answers, ["\x1b_Gi=77;ENOENT: no such image\x1b\\"]);
    store().forget(other);
}

/// Without room for what came so far of a picture, the rest of it is not printed as text.
#[test]
fn a_picture_cut_in_the_middle_prints_nothing() {
    let data = base64::encode(&png(40, 20));
    let begun = format!("\x1b_Ga=T,f=100,i=9;{data}{}", "A".repeat(9000));
    for (first, more) in [
        ("", begun.as_str()),
        ("\x1b_Ga=T,f=100,i=9,m=1;QUJD\x1b\\", "\x1b_Gm=0;QUJD"),
    ] {
        let mut rig = Rig::new();
        rig.feed(b"before ");
        rig.send("a=t,f=100,i=1", &png(10, 20));
        rig.feed(first.as_bytes());
        rig.feed(more.as_bytes());
        for max in [9000, 3000, 60] {
            let mut next = handed_over(&rig, max);
            next.feed(b"QUJD\x1b\\after");
            assert_eq!(next.vt.read_text(9).expect("text"), "before after", "{max}");
            let known = next.pictures.state.screens[0].images.contains_key(&1);
            assert_eq!(known, max > 1000, "{max}");
        }
    }
}

/// The holder leaves a core that sends more than a frame takes, and the programs of all its terminals end with it. Colour
/// alone makes that much of a scrollback of the default size.
#[test]
fn a_handover_is_never_more_than_the_holder_takes() {
    let mut vt = Terminal::new(200, 50, Hooks::new()).expect("a terminal");
    vt.enable_pictures().expect("pictures");
    let mut pictures = Pictures::new();
    for row in 0..5000 {
        let mut line = format!("\r\n{row}");
        for cell in 0..190 {
            line += &format!(
                "\x1b[1;3;4;7;9;53;38;2;2{}5;{};222;48;2;200;199;211;58;2;101;102;103mx",
                cell % 2,
                100 + row % 100
            );
        }
        line += "\x1b[m";
        pictures.feed(&mut vt, line.as_bytes(), &mut |_| {});
    }
    let whole = vt.repaint_final(usize::MAX).expect("a repaint").bytes.len();
    assert!(whole > MAX_PAYLOAD, "{whole}");
    let picture = base64::encode(&vec![0; 30_000_000]);
    let command = format!("\x1b_Ga=T,f=24,s=1000,v=10000,q=2,c=2,r=2;{picture}\x1b\\end");
    pictures.feed(&mut vt, command.as_bytes(), &mut |_| {});

    let frame = holder_proto::frame(
        holder_proto::SCREEN,
        1,
        &screen(&vt, &pictures).expect("a screen").encode(),
    );
    let read = holder_proto::read(&mut &frame[..])
        .expect("a frame it takes")
        .expect("a frame");
    let paint = holder_proto::Screen::decode(&read.payload).expect("a screen").paint;
    assert!(frame.len() > MAX_PAYLOAD * 9 / 10, "as much as fits: {}", frame.len());
    let mut next = Terminal::new(200, 50, Hooks::new()).expect("a terminal");
    next.enable_pictures().expect("pictures");
    Pictures::new().take_over(&mut next, &paint);
    let last = |vt: &Terminal| vt.read_text(2000).expect("text");
    assert_eq!(last(&next), last(&vt));
    assert_eq!(
        next.stamps().expect("stamps").len(),
        1,
        "its place, without room for itself"
    );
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
