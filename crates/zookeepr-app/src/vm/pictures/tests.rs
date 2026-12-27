use zookeepr_proto::picture::PictureFormat;

use super::*;

const SIZE: Size = (10, 10);

/// The rules do not depend on the size: a file that is some MiB in the app is as many KiB here.
const KIB: usize = 1 << 10;

fn small() -> Pictures<u32> {
    let limits = Limits {
        files: 32 * KIB,
        needed: 48 * KIB,
    };
    Pictures {
        limits,
        ..Pictures::default()
    }
}

#[test]
fn the_limits_are_the_ones_decided() {
    let decided = Limits {
        files: 33_554_432,
        needed: 50_331_648,
    };
    assert_eq!(Pictures::<u32>::default().limits, decided);
    assert_eq!(PIXELS_MAX, 100_663_296);
}

fn key(n: u8) -> PictureKey {
    PictureKey([n; 16])
}

/// Picture `n` at a place of its own.
fn alone(n: u8, size: Size) -> Want {
    let spot = ([n.into(); 4], 0);
    Want {
        key: key(n),
        size,
        spot,
    }
}

/// Picture `n` where all of these are.
fn stacked(n: u8) -> Want {
    let spot = ([0; 4], 0);
    Want { spot, ..alone(n, SIZE) }
}

/// `wants` of terminal `t` in environments, the highest first, as one paint.
fn paint_wants(pictures: &mut Pictures<u32>, wants: &[(usize, Want)]) -> Vec<Option<u32>> {
    let before = pictures.begin_paint();
    let want = |(env, want): &(usize, Want)| pictures.want(*env, "t", *want, false, &before);
    wants.iter().map(want).collect()
}

fn part(all: usize, data: &[u8]) -> PicturePart {
    PicturePart {
        format: PictureFormat::Rgba,
        width: 10,
        height: 10,
        size: all as u32,
        data: base64::encode(data),
    }
}

/// What a view of terminal `t` in environment `env` paints.
fn paint(pictures: &mut Pictures<u32>, env: usize, wants: &[(u8, Size)]) -> Vec<Option<u32>> {
    let wants: Vec<(usize, Want)> = wants.iter().map(|&(n, size)| (env, alone(n, size))).collect();
    paint_wants(pictures, &wants)
}

fn asked(pictures: &mut Pictures<u32>, now: Instant) -> Vec<(usize, u8, u32)> {
    let asks = pictures.asks(now);
    asks.iter().map(|ask| (ask.env, ask.key.0[0], ask.from)).collect()
}

/// Paints picture `n` until the store has its pixels as `image`.
fn show(pictures: &mut Pictures<u32>, n: u8, size: Size, image: u32) -> Vec<u32> {
    let now = Instant::now();
    paint(pictures, 0, &[(n, size)]);
    if !pictures.asks(now).is_empty() {
        pictures.arrived(0, key(n), Some(&part(4, &[n; 4])), now);
    }
    let job = pictures.next_job().expect("a job");
    assert_eq!((job.id.key, job.size, &job.file.data), (key(n), size, &vec![n; 4]));
    pictures.made(&job, Some(image))
}

#[test]
fn a_picture_comes_part_by_part_and_is_made_once() {
    let (mut pictures, now) = (Pictures::default(), Instant::now());
    assert_eq!(paint(&mut pictures, 3, &[(1, SIZE), (1, SIZE), (2, SIZE)]), [None; 3]);
    let ask = Ask {
        env: 3,
        terminal: "t".to_owned(),
        key: key(1),
        from: 0,
    };
    assert_eq!(pictures.asks(now), [ask]);
    assert_eq!(asked(&mut pictures, now), [], "one at a time");
    pictures.arrived(3, key(1), Some(&part(6, &[1, 2, 3, 4])), now);
    assert!(pictures.next_job().is_none());
    assert_eq!(asked(&mut pictures, now), [(3, 1, 4)]);
    pictures.arrived(3, key(1), Some(&part(6, &[5, 6])), now);
    assert_eq!(asked(&mut pictures, now), [(3, 2, 0)], "the next one");

    let job = pictures.next_job().expect("a job");
    let file = File {
        format: PictureFormat::Rgba,
        size: SIZE,
        data: vec![1, 2, 3, 4, 5, 6],
    };
    assert_eq!((&*job.file, job.size), (&file, SIZE));
    assert!(pictures.next_job().is_none(), "one at a time");
    assert_eq!(pictures.made(&job, Some(77)), [0; 0]);
    assert!(pictures.next_job().is_none(), "it is made");
    assert_eq!(paint(&mut pictures, 3, &[(1, SIZE), (2, SIZE)]), [Some(77), None]);
    assert_eq!(pictures.pixel_bytes(), PIXELS_MIN, "a small one counts too");
    // Nothing is left to do for a paint that has it all.
    assert_eq!(paint(&mut pictures, 3, &[(1, SIZE)]), [Some(77)]);
    pictures.arrived(3, key(2), None, now);
    assert_eq!(asked(&mut pictures, now), []);
    // The same picture of another core is another.
    assert_eq!(paint(&mut pictures, 4, &[(1, SIZE)]), [None]);
}

#[test]
fn another_size_stands_in_until_its_own_is_made() {
    let mut pictures = Pictures::default();
    show(&mut pictures, 1, (10, 10), 10);
    assert_eq!(paint(&mut pictures, 0, &[(1, (20, 20))]), [Some(10)]);
    assert_eq!(asked(&mut pictures, Instant::now()), [], "its file is here");
    assert_eq!(show(&mut pictures, 1, (20, 20), 20), [10], "the stand-in goes");
    // Two sizes at once stay both.
    let both = [(1, (20, 20)), (1, (5, 5))];
    assert_eq!(paint(&mut pictures, 0, &both), [Some(20), Some(20)]);
    let job = pictures.next_job().expect("a job");
    assert_eq!(pictures.made(&job, Some(5)), [0; 0]);
    assert_eq!(paint(&mut pictures, 0, &both), [Some(20), Some(5)]);
}

#[test]
fn what_the_core_does_not_have_is_asked_for_again_later() {
    let (mut pictures, now) = (Pictures::default(), Instant::now());
    paint(&mut pictures, 0, &[(1, SIZE), (2, SIZE)]);
    assert_eq!(asked(&mut pictures, now), [(0, 1, 0)]);
    pictures.arrived(0, key(1), None, now);
    assert_eq!(asked(&mut pictures, now), [(0, 2, 0)]);
    pictures.arrived(0, key(2), None, now);
    let almost = now + ASK_AGAIN - Duration::from_millis(1);
    assert_eq!(asked(&mut pictures, almost), []);
    assert_eq!(asked(&mut pictures, now + ASK_AGAIN), [(0, 1, 0)]);
    // An answer nobody waits for changes nothing.
    pictures.arrived(0, key(9), Some(&part(1, &[1])), now);
    assert_eq!(asked(&mut pictures, now + ASK_AGAIN), []);
}

#[test]
fn an_answer_that_does_not_add_up_ends_it() {
    let now = Instant::now();
    let mut bad = part(4, &[1]);
    bad.data = "~".to_owned();
    for (what, answer) in [
        ("more than it is", part(4, &[1; 5])),
        ("nothing", part(4, &[])),
        ("no base64", bad),
        ("too large", part(PICTURE_MAX_BYTES + 1, &[1])),
    ] {
        let mut pictures: Pictures<u32> = Pictures::default();
        paint(&mut pictures, 0, &[(1, SIZE)]);
        pictures.asks(now);
        pictures.arrived(0, key(1), Some(&answer), now);
        assert_eq!(asked(&mut pictures, now + ASK_AGAIN), [], "{what}");
        assert!(pictures.next_job().is_none(), "{what}");
    }
    // The same for one that cannot be read.
    let mut pictures: Pictures<u32> = Pictures::default();
    paint(&mut pictures, 0, &[(1, SIZE)]);
    pictures.asks(now);
    pictures.arrived(0, key(1), Some(&part(1, &[1])), now);
    let job = pictures.next_job().expect("a job");
    assert_eq!(pictures.made(&job, None), [0; 0]);
    assert!(pictures.next_job().is_none());
    assert_eq!(asked(&mut pictures, now + ASK_AGAIN), []);
}

#[test]
fn a_lost_link_starts_over() {
    let (mut pictures, now) = (Pictures::default(), Instant::now());
    paint_wants(
        &mut pictures,
        &[(0, 1), (1, 1), (0, 2)].map(|(env, n)| (env, alone(n, SIZE))),
    );
    pictures.asks(now);
    pictures.arrived(0, key(1), Some(&part(4, &[1, 2])), now);
    pictures.arrived(1, key(1), Some(&part(4, &[1, 2])), now);
    pictures.asks(now);
    pictures.link_lost(0);
    assert_eq!(asked(&mut pictures, now), [(0, 2, 0)], "the other link goes on");
    pictures.arrived(1, key(1), Some(&part(4, &[3, 4])), now);
    let job = pictures.next_job().expect("the other link's");
    assert_eq!((job.id.env, &job.file.data[..]), (1, &[1, 2, 3, 4][..]));
    pictures.link_lost(1);
    pictures.made(&job, None);
    // Late: its answer came with the old link.
    pictures.link_lost(0);
    pictures.arrived(0, key(1), Some(&part(2, &[1, 2])), now);
    assert!(pictures.next_job().is_none());
}

#[test]
fn pixels_used_longest_ago_go_first() {
    let mut pictures = Pictures::default();
    // Three fit, the fourth does not.
    let size = (2000, 4000);
    for n in 1..=3 {
        assert_eq!(show(&mut pictures, n, size, u32::from(n)), [0; 0]);
    }
    paint(&mut pictures, 0, &[(1, size)]);
    assert_eq!(show(&mut pictures, 4, size, 4), [2]);
    assert_eq!(pictures.pixel_bytes(), 3 * 2002 * 4002 * 4);
    assert!(pictures.pixel_bytes() <= PIXELS_MAX);
}

#[test]
fn as_many_go_as_must() {
    let mut pictures = Pictures::default();
    show(&mut pictures, 1, (2000, 2500), 1);
    show(&mut pictures, 2, (2000, 2500), 2);
    show(&mut pictures, 3, (2000, 4000), 3);
    assert_eq!(show(&mut pictures, 4, (2000, 6500), 4), [1, 2]);
}

/// A file that is here stays when the link goes.
#[test]
fn a_lost_link_keeps_what_came() {
    let mut pictures = Pictures::default();
    show(&mut pictures, 1, SIZE, 1);
    pictures.link_lost(0);
    paint(&mut pictures, 0, &[(1, (5, 5))]);
    assert_eq!(asked(&mut pictures, Instant::now()), []);
    assert!(pictures.next_job().is_some());
}

/// More than fits at once: what does not is left out, and nothing is made and dropped in turns.
#[test]
fn what_the_last_paint_needs_stays() {
    let mut pictures = Pictures::default();
    let size = (2000, 4000);
    let all: Vec<(u8, Size)> = (1..=4).map(|n| (n, size)).collect();
    let now = Instant::now();
    for _ in 0..8 {
        paint(&mut pictures, 0, &all);
        for ask in pictures.asks(now) {
            pictures.arrived(0, ask.key, Some(&part(1, &[1])), now);
        }
        if let Some(job) = pictures.next_job() {
            let n = u32::from(job.id.key.0[0]);
            assert_eq!(pictures.made(&job, Some(n)), [0; 0]);
        }
    }
    assert_eq!(paint(&mut pictures, 0, &all), [Some(1), Some(2), Some(3), None]);
    assert!(pictures.next_job().is_none());
    // Alone it has its turn, and only then it is fetched.
    assert_eq!(asked(&mut pictures, now), []);
    assert_eq!(paint(&mut pictures, 0, &all[3..]), [None]);
    assert_eq!(asked(&mut pictures, now), [(0, 4, 0)]);
    pictures.arrived(0, key(4), Some(&part(1, &[1])), now);
    let job = pictures.next_job().expect("a job");
    assert_eq!(pictures.made(&job, Some(4)).len(), 1);
}

/// The core keeps the newest four frames of an animation, which are all there when one comes to its tab. A frame that takes a
/// frame's time to come is shown at the next one.
#[test]
fn an_animation_shows_while_it_plays() {
    let (mut pictures, now) = (Pictures::<u32>::default(), Instant::now());
    let mut shown = 0;
    for frame in 0..100u8 {
        let stack = (frame..=frame + 3).map(stacked);
        let there = pictures.paint(0, "t", stack);
        shown += usize::from(there.iter().any(Option::is_some));
        for ask in pictures.asks(now) {
            pictures.arrived(0, ask.key, Some(&part(1, &[1])), now);
        }
        if let Some(job) = pictures.next_job() {
            pictures.made(&job, Some(u32::from(frame)));
        }
    }
    assert_eq!(shown, 99);
}

/// What lies under another picture comes too, after it, and the answers are in the order of the paint.
#[test]
fn the_highest_comes_first_and_the_others_follow() {
    let (mut pictures, now) = (Pictures::<u32>::default(), Instant::now());
    let all = [1, 2, 3].map(stacked);
    for n in [3, 2, 1] {
        pictures.paint(0, "t", all.into_iter());
        assert_eq!(asked(&mut pictures, now), [(0, n, 0)]);
        pictures.arrived(0, key(n), Some(&part(1, &[1])), now);
        let job = pictures.next_job().expect("a job");
        pictures.made(&job, Some(n.into()));
    }
    assert_eq!(pictures.paint(0, "t", all.into_iter()), [Some(1), Some(2), Some(3)]);
}

/// More pixels than there is room for: the one that cannot be made does not keep a smaller one from coming.
#[test]
fn one_that_cannot_be_made_holds_up_no_other() {
    let (mut pictures, now) = (small(), Instant::now());
    let large = (4096, 4096);
    paint(&mut pictures, 0, &[(1, large), (2, large), (3, SIZE)]);
    for n in [1, 2] {
        assert_eq!(asked(&mut pictures, now), [(0, n, 0)]);
        pictures.arrived(0, key(n), Some(&part(15 * KIB, &vec![0; 15 * KIB])), now);
    }
    let job = pictures.next_job().expect("the first");
    pictures.made(&job, Some(1));
    assert!(pictures.next_job().is_none(), "no room for the second");
    for from in [0, 10 << 10] {
        assert_eq!(asked(&mut pictures, now), [(0, 3, from)]);
        pictures.arrived(0, key(3), Some(&part(20 * KIB, &vec![0; 10 * KIB])), now);
    }
    assert_eq!(pictures.next_job().expect("the third").id.key, key(3));

    // One that takes all the room there is comes, and one a row larger does not.
    for (size, comes) in [((4094, 6142), true), ((4094, 6143), false)] {
        let mut pictures = small();
        paint(&mut pictures, 0, &[(1, size)]);
        assert_eq!(!asked(&mut pictures, now).is_empty(), comes, "{size:?}");
    }
}

#[test]
fn what_no_paint_needs_goes_after_a_rest() {
    let mut pictures = Pictures::default();
    show(&mut pictures, 1, SIZE, 1);
    show(&mut pictures, 2, SIZE, 2);
    assert!(pictures.idle());
    assert_eq!(pictures.rest(), [1]);
    assert!(!pictures.idle());
    assert_eq!(paint(&mut pictures, 0, &[(1, SIZE), (2, SIZE)]), [None, Some(2)]);
    assert_eq!(asked(&mut pictures, Instant::now()), [], "its file is still here");
    paint(&mut pictures, 0, &[]);
    assert!(pictures.idle());
    assert_eq!(pictures.rest(), [2]);
    assert_eq!(pictures.pixel_bytes(), 0);
}

#[test]
fn files_used_longest_ago_go_first() {
    let (mut pictures, now) = (small(), Instant::now());
    let data = vec![0; 16 * KIB];
    let mut fetch = |n: u8| {
        paint(&mut pictures, 0, &[(n, SIZE)]);
        let asked = !pictures.asks(now).is_empty();
        if asked {
            pictures.arrived(0, key(n), Some(&part(data.len(), &data)), now);
        }
        asked
    };
    assert!(fetch(1) && fetch(2) && !fetch(1), "both fit");
    assert!(fetch(3) && !fetch(1) && !fetch(3), "the second went");
    assert!(fetch(2));
    // One as large as all of them together is there all the same.
    let all = vec![0; 32 * KIB];
    paint(&mut pictures, 0, &[(9, SIZE)]);
    pictures.asks(now);
    pictures.arrived(0, key(9), Some(&part(all.len(), &all)), now);
    assert!(pictures.next_job().is_some());
    let here = pictures.files.values().filter(|file| matches!(file, Kept::Here { .. }));
    assert_eq!(here.count(), 1);
}

/// The parts of pictures that are shown no more count as whole ones do; the one the paint waits for stays.
#[test]
fn parts_of_pictures_have_a_limit() {
    let (mut pictures, now) = (small(), Instant::now());
    let third = vec![0; 10 * KIB];
    let bytes = |pictures: &Pictures<u32>| -> usize {
        let coming = pictures.files.values().map(|file| match file {
            Kept::Coming { data, .. } => data.len(),
            _ => 0,
        });
        coming.sum()
    };
    for n in 1..=8 {
        paint(&mut pictures, 0, &[(n, SIZE)]);
        assert_eq!(asked(&mut pictures, now), [(0, n, 0)]);
        pictures.arrived(0, key(n), Some(&part(30 * KIB, &third)), now);
        assert!(bytes(&pictures) <= 32 * KIB, "{n}");
    }
    // Back at one of a moment ago it goes on where it was.
    paint(&mut pictures, 0, &[(7, SIZE)]);
    assert_eq!(asked(&mut pictures, now), [(0, 7, 10 << 10)]);
    pictures.arrived(0, key(7), Some(&part(30 * KIB, &third)), now);
    // Two at once are more than there is room for: neither starts over.
    paint_wants(&mut pictures, &[(0, alone(7, SIZE)), (1, alone(1, SIZE))]);
    assert_eq!(asked(&mut pictures, now), [(0, 7, 20 << 10), (1, 1, 0)]);
    pictures.arrived(1, key(1), Some(&part(30 * KIB, &third)), now);
    assert_eq!(asked(&mut pictures, now), [(1, 1, 10 << 10)]);
    pictures.arrived(1, key(1), Some(&part(30 * KIB, &third)), now);
    assert_eq!(pictures.files.len(), 2);
    pictures.arrived(0, key(7), Some(&part(30 * KIB, &third)), now);
    assert!(pictures.next_job().is_some());
}

/// Pictures that all stay on the screen, each new one above the others: the one that is on its way goes on, so there are never
/// parts of many.
#[test]
fn a_picture_that_is_on_its_way_goes_on() {
    let (mut pictures, now) = (small(), Instant::now());
    let third = part(30 * KIB, &vec![0; 10 * KIB]);
    for (parts, n) in (1..=9).enumerate() {
        let wants: Vec<(u8, Size)> = (1..=n).rev().map(|n| (n, SIZE)).collect();
        paint(&mut pictures, 0, &wants);
        // The first; then the highest of those that came by then; then of those that wait longer than the new ones.
        let one = [1, 4, 3][parts / 3];
        assert_eq!(asked(&mut pictures, now), [(0, one, (parts as u32 % 3) * (10 << 10))]);
        pictures.arrived(0, key(one), Some(&third), now);
        if let Some(job) = pictures.next_job() {
            pictures.made(&job, Some(1));
        }
    }
}

/// Which file goes: one whose pixels are made before one that still waits for them, and never the one of which a part came.
#[test]
fn a_file_goes_once_its_pixels_are_made() {
    let now = Instant::now();
    let here = |pictures: &Pictures<u32>| {
        let mut here: Vec<u8> = pictures.files.keys().map(|id| id.key.0[0]).collect();
        here.sort_unstable();
        here
    };
    let come = |pictures: &mut Pictures<u32>, n: u8, kib: usize| {
        let ask = asked(pictures, now);
        assert_eq!(ask.len(), 1);
        assert_eq!((ask[0].1, ask[0].2), (n, 0));
        pictures.arrived(0, key(n), Some(&part(kib * KIB, &vec![0; kib * KIB])), now);
    };
    for again in [false, true] {
        let mut pictures = small();
        paint(&mut pictures, 0, &[(1, SIZE)]);
        come(&mut pictures, 1, 14);
        let job = pictures.next_job().expect("a job");
        pictures.made(&job, Some(1));
        let mut wants = vec![(1, SIZE), (2, SIZE), (3, SIZE)];
        if again {
            wants.push((1, (20, 20)));
        }
        paint(&mut pictures, 0, &wants);
        come(&mut pictures, 2, 10);
        assert_eq!(here(&pictures), [1, 2]);
        come(&mut pictures, 3, 20);
        // Needed in another size it waits for its pixels like the others.
        let left: &[u8] = if again { &[1, 2, 3] } else { &[2, 3] };
        assert_eq!(here(&pictures), left);
    }
    // Made since the last paint, which asked for it.
    let mut pictures = small();
    paint(&mut pictures, 0, &[(1, SIZE), (2, SIZE), (3, SIZE)]);
    come(&mut pictures, 1, 14);
    let job = pictures.next_job().expect("a job");
    pictures.made(&job, Some(1));
    come(&mut pictures, 2, 10);
    come(&mut pictures, 3, 20);
    assert_eq!(here(&pictures), [2, 3]);
    // Shown no more, but it is the one that comes.
    let mut pictures = small();
    paint(&mut pictures, 0, &[(2, SIZE)]);
    come(&mut pictures, 2, 20);
    let job = pictures.next_job().expect("a job");
    pictures.made(&job, Some(2));
    paint(&mut pictures, 0, &[(1, SIZE)]);
    assert_eq!(asked(&mut pictures, now), [(0, 1, 0)]);
    paint(&mut pictures, 0, &[(2, SIZE)]);
    pictures.arrived(0, key(1), Some(&part(15 * KIB, &vec![0; 14 * KIB])), now);
    assert_eq!(here(&pictures), [1]);
}

/// The next one goes on beside one that waits for its pixels, as long as both fit.
#[test]
fn two_that_just_fit_come_together() {
    let now = Instant::now();
    let half = 16 * KIB;
    for (size, goes_on) in [(half, true), (half + 1, false)] {
        let mut pictures = small();
        paint(&mut pictures, 0, &[(1, SIZE), (2, SIZE)]);
        pictures.asks(now);
        pictures.arrived(0, key(1), Some(&part(half, &vec![0; half])), now);
        assert_eq!(asked(&mut pictures, now), [(0, 2, 0)]);
        pictures.arrived(0, key(2), Some(&part(size, &[0; 9])), now);
        assert_eq!(!asked(&mut pictures, now).is_empty(), goes_on, "{size}");
    }
}

/// Two that do not fit together wait for each other, and neither is asked for twice.
#[test]
fn two_large_pictures_come_once_each() {
    let (mut pictures, now) = (small(), Instant::now());
    let (size, first) = (20 * KIB, vec![0; KIB]);
    let rest = vec![0; size - KIB];
    paint(&mut pictures, 0, &[(1, SIZE), (2, SIZE), (3, SIZE)]);
    for (n, data) in [(1, &first), (1, &rest), (2, &first)] {
        let from = if data.len() == first.len() {
            0
        } else {
            first.len() as u32
        };
        assert_eq!(asked(&mut pictures, now), [(0, n, from)]);
        pictures.arrived(0, key(n), Some(&part(size, data)), now);
    }
    // The second waits until the first is made; a small one passes it.
    assert_eq!(asked(&mut pictures, now), [(0, 3, 0)]);
    pictures.arrived(0, key(3), Some(&part(3, &[0; 3])), now);
    assert_eq!(asked(&mut pictures, now), []);
    let job = pictures.next_job().expect("the first");
    assert_eq!(job.id.key, key(1));
    pictures.made(&job, Some(1));
    assert_eq!(
        asked(&mut pictures, now),
        [(0, 2, first.len() as u32)],
        "it goes on where it was"
    );
    pictures.arrived(0, key(2), Some(&part(size, &rest)), now);
    assert_eq!(asked(&mut pictures, now), []);
    for n in [2, 3] {
        let job = pictures.next_job().expect("a job");
        assert_eq!(job.id.key, key(n));
        pictures.made(&job, Some(n.into()));
    }
    assert_eq!(
        paint(&mut pictures, 0, &[(1, SIZE), (2, SIZE), (3, SIZE)]),
        [Some(1), Some(2), Some(3)]
    );
}

/// A great many tiny files have an end.
#[test]
fn small_files_count_too() {
    let (mut pictures, now) = (Pictures::<u32>::default(), Instant::now());
    for n in 0..(FILES_MAX / FILE_MIN + 50) as u32 {
        let id = Id {
            env: 0,
            key: PictureKey(std::array::from_fn(|at| n.to_le_bytes()[at % 4])),
        };
        let file = File {
            format: PictureFormat::Rgb,
            size: (1, 1),
            data: vec![0; 3],
        };
        let file = Arc::new(file);
        pictures.files.insert(id, Kept::Here { file, used: 0 });
    }
    paint(&mut pictures, 1, &[(1, SIZE)]);
    pictures.asks(now);
    pictures.arrived(1, key(1), Some(&part(3, &[0; 3])), now);
    assert_eq!(pictures.files.len(), FILES_MAX / FILE_MIN);
}

#[test]
fn a_flood_of_names_is_forgotten() {
    let (mut pictures, now) = (Pictures::<u32>::default(), Instant::now());
    let mut most = 0;
    let mut name = |pictures: &mut Pictures<u32>, n: u32, envs: usize| {
        let mut name = [0; 16];
        name[..4].copy_from_slice(&n.to_be_bytes());
        let want = Want {
            key: PictureKey(name),
            ..alone(0, SIZE)
        };
        paint_wants(pictures, &(0..envs).map(|env| (env, want)).collect::<Vec<_>>());
        pictures.asks(now);
        for env in 0..envs {
            pictures.arrived(env, PictureKey(name), None, now);
        }
        most = most.max(pictures.files.len());
        most
    };
    for n in 0..3 * KNOWN_MAX as u32 {
        name(&mut pictures, n, 1);
    }
    assert_eq!(name(&mut pictures, 0, 1), KNOWN_MAX + 1);
    // Two at a time from an odd number on.
    pictures.files.clear();
    name(&mut pictures, 0, 1);
    for n in 1..2 * KNOWN_MAX as u32 {
        assert!(name(&mut pictures, n, 2) <= KNOWN_MAX + 2);
    }
    let wants = (0..=255).flat_map(|n| [(0, alone(n, SIZE)), (0, alone(n, (1, 1)))]);
    paint_wants(&mut pictures, &wants.collect::<Vec<_>>());
    assert_eq!(pictures.wanted.len(), WANTED_MAX);
}

#[path = "play_tests.rs"]
mod play;
