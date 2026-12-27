//! What a program can make of the limits: every size and count it chooses, as often as it likes.

use zookeepr_proto::picture::{LAYERS_MAX, OFFER_MAX, PICTURE_MAX_BYTES};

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
    let all: String = (0..STAMP_PLACES_MAX + 10)
        .map(|z| format!("\x1b_Ga=p,i=1029,q=2,C=1,z={z};\x1b\\"))
        .collect();
    rig.feed(all.as_bytes());
    assert_eq!(rig.pictures.state.screens[0].stamps.len(), STAMP_PLACES_MAX);
    assert_eq!(rig.vt.stamps().expect("stamps").len(), STAMP_PLACES_MAX);
    assert_eq!(rig.widths(), [1029; STAMP_PLACES_MAX]);
    // The places in the text count with them, and the oldest goes, whatever its number.
    let all: String = (0..STAMP_PLACES_MAX)
        .map(|n| format!("\x1b_Ga=p,U=1,c=1,r=1,i=1029,q=2,p={};\x1b\\", 9999 - n))
        .collect();
    rig.feed(all.as_bytes());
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
    rig.feed(b"\x1b_Ga=p,U=1,c=1,r=1,i=1029,q=2,p=1\x1b\\");
    let newest = [9996, 1];
    assert_eq!(
        on(&rig),
        (1, STAMP_PLACES_MAX - 1, newest),
        "the one at a cell came later"
    );
    assert_eq!(rig.vt.stamps().expect("stamps").len(), STAMP_PLACES_MAX);
    assert_eq!(rig.viewer.stamps().expect("stamps").len(), STAMP_PLACES_MAX);
}

/// Exactly as much goes as must, and whichever came first of both kinds.
#[test]
fn the_oldest_places_go_until_there_is_room() {
    let screen = |at_cells: u32, in_text: u32| {
        let mut on = Screen::default();
        // At cells the odd ones, in the text the even ones, as long as there are both.
        for n in 0..at_cells {
            let shown = Shown {
                image: 1,
                placement: 0,
                order: u64::from(2 * n + 1),
                bytes: 1000,
            };
            on.stamps.insert(100 + n, shown);
        }
        on.in_text.extend((0..in_text).map(|n| InText {
            image: 2,
            placement: 100 + n,
            order: u64::from(2 * n + 2),
        }));
        on
    };
    let left = |on: &Screen| (on.stamps.len(), on.in_text.len());
    let taken = 10 * (1000 + IN_TEXT_BYTES);
    let mut on = screen(10, 10);
    assert_eq!(on.make_room(STAMP_BYTES_MAX - taken), [[0u8; 0]; 0], "just enough");
    let gone = on.make_room(STAMP_BYTES_MAX - taken + 1);
    assert_eq!((gone, left(&on)), (vec![picture::delete(100)], (9, 10)));
    let gone = on.make_room(STAMP_BYTES_MAX - taken + 1000 + 1);
    assert_eq!((gone, left(&on)), (vec![picture::delete_placement(2, 100)], (9, 9)));
    let gone = on.make_room(STAMP_BYTES_MAX - taken + 1000 + IN_TEXT_BYTES + 1000 + IN_TEXT_BYTES + 1);
    let three = vec![
        picture::delete(101),
        picture::delete_placement(2, 101),
        picture::delete(102),
    ];
    assert_eq!((gone, left(&on)), (three, (7, 8)));

    // By their number.
    let mut on = screen(0, STAMP_PLACES_MAX as u32 - 1);
    assert_eq!(on.make_room(1), [[0u8; 0]; 0]);
    let mut on = screen(1, STAMP_PLACES_MAX as u32 - 1);
    assert_eq!(on.make_room(1), [picture::delete(100)]);
}

/// Whatever room there is, a handover keeps to it.
#[test]
fn a_handover_keeps_to_its_room() {
    let mut rig = Rig::new();
    rig.send("a=t,f=100,i=1", &png(10, 20));
    rig.send("a=T,f=100,i=9,m=1", &[7; 900]);
    rig.feed(format!("\x1b_Gm=1;{}", "A".repeat(3000)).as_bytes());
    let all = rig.pictures.hand_over(&rig.vt, usize::MAX).len();
    let mut lengths: Vec<usize> = (0..all)
        .step_by(16)
        .chain([all])
        .map(|max| {
            let len = rig.pictures.hand_over(&rig.vt, max).len();
            assert!(len <= max, "{len} in {max}");
            len
        })
        .collect();
    lengths.dedup();
    // Nothing; the command's keys; with what is known; and the picture; then with all that came, and the picture.
    assert_eq!(lengths.len(), 6, "{lengths:?}");
    assert!(lengths.is_sorted());
    for len in lengths {
        assert_eq!(rig.pictures.hand_over(&rig.vt, len).len(), len, "with just enough");
    }
}

/// omp places its pictures in the text again with every redraw: that costs a viewer one short command.
#[test]
fn a_place_in_the_text_again_sends_no_stamp_again() {
    let mut rig = Rig::new();
    rig.send("a=t,f=100,q=2,i=1", &png(30, 30));
    let mut place = |keys: &str| {
        let bytes = format!("\x1b_Ga={keys},i=1,q=2\x1b\\");
        let out = rig.pictures.feed(&mut rig.vt, bytes.as_bytes(), &mut |_| {});
        let out = String::from_utf8_lossy(&out).into_owned();
        let left = rig.pictures.state.screens[0].in_text.len();
        assert_eq!(rig.vt.stamps().expect("stamps").len(), left);
        (["a=t", "a=p", "a=d"].map(|command| out.matches(command).count()), left)
    };
    assert_eq!(place("p,U=1,c=2,r=1,p=5"), ([1, 1, 0], 1));
    assert_eq!(place("p,U=1,c=2,r=1,p=5"), ([0, 1, 0], 1));
    assert_eq!(place("p,U=1,c=2,r=1,p=6"), ([0, 1, 0], 2));
    assert_eq!(place("d,d=i,p=7"), ([0, 0, 0], 2));
    assert_eq!(place("d,d=i,p=5"), ([0, 0, 1], 1));
    assert_eq!(place("d,d=i,p=6"), ([0, 0, 1], 0));
}

/// chafa draws every frame of an animation over the last one and deletes none: the newest is on top, and only a few are left
/// under it. What a program lays over another picture shows with it.
#[test]
fn an_animation_leaves_a_few_frames() {
    let mut rig = Rig::new();
    rig.feed(b"text\r\n");
    for n in 1..=300 {
        rig.send("a=T,f=100,q=2,c=3,r=2,C=1", &png(n, 9));
        let widths: Vec<u32> = rig.drawn().iter().map(|(width, _)| *width).collect();
        // The newest, and one on offer for as long as it may wait.
        let first = n.saturating_sub(LAYERS_MAX as u32 - 1).max(1);
        let offer = if n > 1 + OFFER_MAX as u32 {
            OFFER_MAX as u32 - 2
        } else {
            1
        };
        let mut left: Vec<u32> = (first..=n).collect();
        if !left.contains(&offer) {
            left.insert(0, offer);
        }
        assert_eq!(widths, left);
    }
    assert_eq!(
        (rig.kept(), rig.vt.stamps().expect("stamps").len()),
        (LAYERS_MAX + 1, LAYERS_MAX + 1)
    );
    // Others: of another z, size or place, within the cells too.
    for (n, keys) in ["z=1,c=3,r=2", "c=3,r=3", "c=2,r=2", "c=3,r=2,X=2", "c=3,r=2,Y=2"]
        .iter()
        .enumerate()
    {
        rig.send(&format!("a=T,f=100,q=2,C=1,{keys}"), &png(400, 9));
        assert_eq!(rig.widths().len(), LAYERS_MAX + 2 + n, "{keys}");
    }
    rig.feed(b"\x1b[C");
    rig.send("a=T,f=100,q=2,c=3,r=2,C=1", &png(400, 9));
    rig.feed(b"\x1b[D\x1b[A");
    rig.send("a=T,f=100,q=2,c=3,r=2,C=1", &png(400, 9));
    assert_eq!(rig.widths().len(), LAYERS_MAX + 8);
    // Still there once the text went up into the scrollback; the next ones are elsewhere then.
    rig.feed(b"\x1b[8;1H\r\n\r\n\x1b[H\x1b[B");
    rig.send("a=T,f=100,q=2,c=3,r=2,C=1", &png(500, 9));
    assert_eq!(rig.vt.stamps().expect("stamps").len(), LAYERS_MAX + 9);
}

/// Pictures with a name are the program's to delete: however many it lays over one another, each stays.
#[test]
fn named_pictures_on_one_place_all_stay() {
    let mut rig = Rig::new();
    for n in 1..=9 {
        rig.send(&format!("a=T,f=100,q=2,c=3,r=2,C=1,i={n}"), &png(n, 9));
    }
    assert_eq!(rig.widths(), (1..=9).collect::<Vec<_>>());
    // Frames without one between them go, and one shown again and again.
    for n in 20..50 {
        rig.send("a=T,f=100,q=2,c=3,r=2,C=1", &png(n, 9));
        rig.send("a=p,q=2,c=3,r=2,C=1,i=5", b"");
    }
    let widths = rig.widths();
    assert!(
        (1..=9).all(|n| widths.contains(&n)) && widths.contains(&49),
        "{widths:?}"
    );
    assert!(widths.len() <= 9 + 2 * (LAYERS_MAX + 1), "{widths:?}");
}

/// What a viewer reads of an animation stays until it has it, however many frames come meanwhile, and what it shows until two
/// newer ones were read.
#[test]
fn a_frame_that_is_read_stays() {
    let mut rig = Rig::new();
    // Each has two parts.
    let frame = |rig: &mut Rig, n: u32| {
        rig.send(
            &format!("a=T,f=24,q=2,c=3,r=2,C=1,s={n},v=100"),
            &vec![0; n as usize * 300],
        );
    };
    let mut read: Vec<u32> = Vec::new();
    for round in 0..4 {
        let first = 220 + 50 * round;
        frame(&mut rig, first);
        let one = drawn(&mut rig.vt).last().expect("a frame").key;
        rig.pictures.part(one, 0).expect("the first part");
        for later in 1..20 {
            frame(&mut rig, first + later);
            let widths = rig.widths();
            let shown = &read[read.len().saturating_sub(2)..];
            assert!(
                shown.iter().chain([&first]).all(|n| widths.contains(n)),
                "{first} after {later}"
            );
        }
        rig.pictures.part(one, PICTURE_PART_MAX as u32).expect("the rest");
        read.push(first);
        frame(&mut rig, first + 20);
        let widths = rig.widths();
        let left: Vec<u32> = read.iter().copied().filter(|n| widths.contains(n)).collect();
        assert_eq!(left, read[read.len().saturating_sub(2)..]);
        assert!(widths.len() <= LAYERS_MAX + 4, "{widths:?}");
    }
}

/// The frames under a new one are found while other pictures come between, up to a number of them.
#[test]
fn frames_are_found_among_others() {
    for (between, stay) in [(LAYERS_AMONG, LAYERS_MAX + 1), (LAYERS_AMONG + 1, LAYERS_MAX + 2)] {
        let mut rig = Rig::new();
        rig.send("a=t,f=100,q=2,i=1", &png(10, 20));
        for _ in 0..=LAYERS_MAX {
            rig.send("a=p,i=1,q=2,C=1", b"");
        }
        for z in 1..=between {
            rig.send(&format!("a=p,i=1,q=2,C=1,z={z}"), b"");
        }
        rig.send("a=p,i=1,q=2,C=1", b"");
        assert_eq!(rig.widths().len(), between + stay);
    }
}

/// The app's mirror has the default scrollback, whatever the core's: places the core dropped with its own do not take the
/// room of new ones there.
#[test]
fn a_viewer_with_a_longer_scrollback_shows_the_new_ones() {
    let mut rig = Rig {
        vt: Terminal::with_scrollback(20, 8, Hooks::new(), 1000, 8 << 20).expect("a terminal"),
        ..Rig::new()
    };
    rig.vt.enable_pictures().expect("pictures");
    rig.vt.resize(20, 8, 10, 20).expect("a size");
    rig.send("a=t,f=100,q=2,i=1", &png(10, 20));
    for n in 0..5500 {
        rig.feed(b"\x1b_Ga=p,i=1,q=2,c=1,r=1\x1b\\\r\n");
        if n > 4500 && n % 100 == 0 {
            assert_eq!(rig.widths().len(), 7, "{n}");
        }
    }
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
    let all: String = (0..STAMP_PLACES_MAX)
        .map(|n| format!("\x1b_Ga=p,i=1,q=2,C=1,c=1000,r=1,z=-{}\x1b\\", 2_147_483_648 - n))
        .collect();
    rig.feed(all.as_bytes());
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
    let old = Picture {
        format: zookeepr_proto::picture::PictureFormat::Rgb,
        width: 1000,
        height: 8000,
        data: vec![0; 24_000_000],
    };
    store().put(rig.pictures.terminal, PictureKey([1; 16]), old);
    assert_eq!((rig.kept(), coming(&rig) - others), (1, 0));
    rig.send("a=t,f=24,s=1000,v=8000,i=2,m=1", b"");
    rig.pictures.state.loading.as_mut().expect("one").data = vec![0; 6_000_000];
    rig.feed(b"text");
    assert_eq!((rig.kept(), coming(&rig) - others), (1, 6_000_000));
    rig.feed(b"\x1b_Gm=1;");
    rig.feed(&[b'A'; 40_000]);
    assert_eq!((rig.kept(), coming(&rig) - others), (1, 6_040_004));
    // With the parts it is one picture on its way, no more.
    let parts = COMMAND_MAX - 100_000;
    rig.pictures.state.loading.as_mut().expect("one").data = vec![0; parts];
    rig.feed(&[b'A'; 40_000]);
    assert_eq!(
        (rig.kept(), coming(&rig) - others),
        (0, parts + 80_004),
        "older ones go"
    );
    rig.feed(&[b'A'; 40_000]);
    assert!(coming(&rig) - others < parts + 2000, "given up");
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
    let cells: String = (0..190)
        .map(|cell| {
            format!(
                "\x1b[1;3;4;7;9;53;38;2;2{}5;199;222;48;2;200;199;211;58;2;101;102;103mx",
                cell % 2
            )
        })
        .collect();
    let rows: String = (0..5000).map(|row| format!("\r\n{row}{cells}\x1b[m")).collect();
    pictures.feed(&mut vt, rows.as_bytes(), &mut |_| {});
    let whole = vt.repaint_final(usize::MAX).expect("a repaint").bytes.len();
    assert!(whole > MAX_PAYLOAD, "{whole}");
    let picture = base64::encode(&vec![0; 3_000_000]);
    let command = format!("\x1b_Ga=T,f=24,s=1000,v=1000,q=2,c=2,r=2;{picture}\x1b\\end");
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
    let mut taken = Pictures::new();
    taken.take_over(&mut next, &paint);
    assert_eq!(taken.state, pictures.state, "what is known of it");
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
    rig.send("a=T,i=7,s=9,v=9,m=1", b"");
    rig.pictures.state.loading.as_mut().expect("one").data = vec![0; PICTURE_MAX_BYTES - 3];
    rig.send("m=1", b"end");
    let bytes = |rig: &Rig| rig.pictures.state.loading.as_ref().map(|loading| loading.data.len());
    assert_eq!(bytes(&rig), Some(PICTURE_MAX_BYTES));
    rig.send("m=1", b"x");
    assert_eq!(bytes(&rig), Some(0));
    assert_eq!(rig.send("m=0", b""), [format!("i=7;{}", command::TOO_LARGE)]);
}
