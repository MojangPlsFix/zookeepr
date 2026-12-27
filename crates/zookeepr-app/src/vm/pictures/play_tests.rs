//! Animations and stills on links and computers of every speed, played through: a core that keeps what
//! [`zookeepr_proto::picture::layers_gone`] says, the store of this module, and the time a question takes there and back.

use std::collections::{BTreeMap, BTreeSet};

use zookeepr_proto::picture::{Layer, Read, layers_gone};

use super::*;

const PART: usize = 6;

/// How a link and what is on the screen behave; times in ms.
#[derive(Clone, Copy, Debug)]
struct Play {
    /// Between two frames.
    every: u64,
    /// A question there and back.
    trip: u64,
    /// Parts of a frame.
    parts: usize,
    /// Above the stills, each over the one before: those have the first look at everything.
    animations: usize,
    /// Pictures that stay, half of them each under another one.
    stills: usize,
    /// How long a picture takes to make.
    making: u64,
}

impl Play {
    /// How long one picture takes to come and be made.
    fn fetch(&self) -> u64 {
        self.trip * self.parts as u64 + self.making
    }

    /// How many wait for one another: places, and what lies under a picture.
    fn places(&self) -> u64 {
        (2 * self.animations + self.stills + self.stills.div_ceil(2)) as u64
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Event {
    Frame,
    /// The app has the screen as it was then.
    Screen(usize),
    Question(PictureKey, u32),
    Answer(PictureKey, u32, bool),
    Made,
}

/// Number `n` at place `at`.
fn name(at: usize, n: u64) -> PictureKey {
    let mut key = [0; 16];
    key[0] = at as u8;
    key[8..].copy_from_slice(&n.to_be_bytes());
    PictureKey(key)
}

/// What a play came to.
#[derive(Debug, Default)]
struct Seen {
    /// When each animation first showed something.
    first: Vec<Option<u64>>,
    /// Paints of an animation without a picture after that.
    blank: u32,
    /// How many frames behind the core's newest one shown was, at most.
    behind: u64,
    /// When the last still came.
    stills: Option<u64>,
    /// The most pictures on one place.
    layers: usize,
    /// The frame each animation shows at the end.
    end: Vec<Option<u64>>,
}

/// Plays `play`: the frames stop after `stop` ms, and the end is once nothing happens any more.
fn run(play: Play, stop: u64) -> Seen {
    let mut events: BTreeSet<(u64, u64, Event)> = BTreeSet::new();
    let mut count = 0;
    let mut at = |events: &mut BTreeSet<_>, time: u64, event: Event| {
        count += 1;
        events.insert((time, count, event));
    };
    let start = Instant::now();
    let mut pictures: Pictures<u64> = Pictures::default();
    // The core's: the places from low to high, each with its pictures from old to new.
    let mut places: Vec<Vec<u64>> = vec![Vec::new(); play.animations];
    places.extend((0..play.stills).map(|n| if n % 2 == 0 { vec![0, 1] } else { vec![0] }));
    let mut read: BTreeMap<PictureKey, Read> = BTreeMap::new();
    let mut screens: Vec<Vec<Vec<u64>>> = Vec::new();
    let mut shows: Vec<Vec<u64>> = Vec::new();
    let mut making = None;
    let mut frame = 0;
    let mut seen = Seen {
        first: vec![None; play.animations],
        ..Seen::default()
    };
    at(&mut events, 0, Event::Frame);
    while let Some((now, _, event)) = events.pop_first() {
        let paints = match event {
            Event::Frame => {
                frame += 1;
                for (n, place) in places.iter_mut().take(play.animations).enumerate() {
                    let layer = |&order: &u64| Layer {
                        order,
                        read: read.get(&name(n, order)).copied(),
                    };
                    let layers: Vec<Layer> = place.iter().map(layer).collect();
                    for gone in layers_gone(&layers, frame).into_iter().rev() {
                        place.remove(gone);
                    }
                    place.push(frame);
                    seen.layers = seen.layers.max(place.len());
                }
                screens.push(places.clone());
                at(&mut events, now + play.trip / 2, Event::Screen(screens.len() - 1));
                if now + play.every <= stop {
                    at(&mut events, now + play.every, Event::Frame);
                }
                continue;
            }
            Event::Question(key, from) => {
                let n = u64::from_be_bytes(key.0[8..].try_into().expect("8 bytes"));
                let there = places[usize::from(key.0[0])].contains(&n);
                if there {
                    let last = from as usize + PART >= play.parts * PART;
                    let reads = if last { Read::Done } else { Read::Begun };
                    let was = read.entry(key).or_insert(reads);
                    *was = if *was == Read::Done { Read::Done } else { reads };
                }
                at(
                    &mut events,
                    now + play.trip - play.trip / 2,
                    Event::Answer(key, from, there),
                );
                continue;
            }
            Event::Screen(n) => {
                shows.clone_from(&screens[n]);
                true
            }
            Event::Answer(key, _, there) => {
                let part = part(play.parts * PART, &[1; PART]);
                pictures.arrived(0, key, there.then_some(&part), start + Duration::from_millis(now));
                false
            }
            Event::Made => {
                let job: Job = making.take().expect("a job");
                let n = u64::from_be_bytes(job.id.key.0[8..].try_into().expect("8 bytes"));
                pictures.made(&job, Some(n));
                true
            }
        };
        if paints {
            // Each place lies elsewhere.
            let on = |(place, all): (usize, &Vec<u64>)| -> Vec<Want> {
                let spot = ([place as u32; 4], 0);
                let want = |&n: &u64| Want {
                    key: name(place, n),
                    size: SIZE,
                    spot,
                };
                all.iter().map(want).collect()
            };
            let wants: Vec<Vec<Want>> = shows.iter().enumerate().map(on).collect();
            let there = pictures.paint(0, "t", wants.iter().rev().flatten().copied());
            let mut there = there.into_iter();
            seen.end = vec![None; play.animations];
            let mut left = 0;
            for (place, all) in wants.iter().enumerate().rev() {
                let here: Vec<Option<u64>> = there.by_ref().take(all.len()).collect();
                if place >= play.animations {
                    left += here.iter().filter(|one| one.is_none()).count();
                    continue;
                }
                let top = here.iter().rev().flatten().next().copied();
                seen.end[place] = top;
                match (top, seen.first[place]) {
                    (Some(_), None) => seen.first[place] = Some(now),
                    (None, Some(_)) => seen.blank += 1,
                    _ => {}
                }
                seen.behind = seen.behind.max(top.map_or(0, |top| frame - top));
            }
            if left == 0 {
                seen.stills.get_or_insert(now);
            }
        }
        for ask in pictures.asks(start + Duration::from_millis(now)) {
            at(&mut events, now + play.trip / 2, Event::Question(ask.key, ask.from));
        }
        if making.is_none()
            && let Some(job) = pictures.next_job()
        {
            making = Some(job);
            at(&mut events, now + play.making, Event::Made);
        }
    }
    seen
}

fn plays() -> Vec<Play> {
    let mut plays = Vec::new();
    for (animations, stills) in [(1, 6), (2, 2), (4, 2)] {
        for (trip, parts) in [(2, 1), (2, 9), (30, 3), (60, 5), (400, 1)] {
            for making in [1, 17, 90] {
                for every in [16, 150, 3000] {
                    plays.push(Play {
                        every,
                        trip,
                        parts,
                        animations,
                        stills,
                        making,
                    });
                }
            }
        }
    }
    plays
}

/// Whatever the time between two frames, the way there and back, the parts of a frame and the time to make its pixels: every
/// animation shows something soon and from then on, never far behind; every picture that stays comes, also one under another; and the end of an
/// animation is its last frame.
#[test]
fn animations_show_and_stills_arrive_at_any_speed() {
    for play in plays() {
        // One turn: a question for nothing, and a picture.
        let turn = play.trip + play.fetch();
        let stop = 2 * turn * (play.places() + 1) + 10 * play.every;
        let seen = run(play, stop);
        let told = format!("{play:?}: {seen:?}");
        for first in &seen.first {
            let first = first.unwrap_or(u64::MAX);
            assert!(first <= 2 * (play.places() + 1) * turn + 2 * play.every, "first {told}");
        }
        assert_eq!(seen.blank, 0, "{told}");
        let bound = 8 + 3 * (play.places() + 1) * turn / play.every;
        assert!(seen.behind <= bound, "{bound}, {told}");
        assert!(seen.stills.is_some_and(|stills| stills <= stop), "{told}");
        assert!(seen.layers <= 9, "{told}");
        let last = stop / play.every + 1;
        assert!(seen.end.iter().all(|end| *end == Some(last)), "{last}, {told}");
    }
}
