//! How long zookeepr's own notifications stand, how many and where (AC-NOTIF-27, AC-NOTIF-28).

use super::*;
use crate::vm::attention::{Card, Kind, Route};
use crate::vm::tabs::Harness;

pub(crate) fn toast(id: u64) -> Toast {
    Toast {
        id,
        kind: Kind::Notify,
        env: "native".into(),
        terminal: None,
        title: "t".into(),
        body: "b".into(),
        attribution: None,
        route: Route::FdoAppIcon,
        silent: true,
        card: Card {
            sign: None,
            program: Harness::Shell,
            style: Default::default(),
            title: "t".into(),
            body: "b".into(),
            place: None,
        },
    }
}

fn ids(stack: &Stack) -> Vec<u64> {
    stack.notices().iter().map(|notice| notice.toast.id).collect()
}

/// A stack with `count` notifications that came at 0.
fn standing(count: u64) -> Stack {
    let mut stack = Stack::default();
    for id in 1..=count {
        stack.add(toast(id), 0, 0);
    }
    stack
}

#[test]
fn the_numbers_are_those_of_the_spec() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
    let spec: toml::Table = std::fs::read_to_string(path).expect("ui-spec").parse().expect("parses");
    let limit = |key: &str| spec["limits"][key].as_integer().expect("a limit") as u64;
    assert_eq!(limit("notices"), MOST as u64);
    assert_eq!(limit("notice_life_s") * 1_000, LIFE_MS);
    assert_eq!(limit("notice_away_s") * 1_000, AWAY_MS);
    assert_eq!(limit("notice_message_lines"), MESSAGE_LINES as u64);
    assert_eq!(limit("notify_settle_s") * 1_000, crate::vm::attention::SETTLE_MS);
    let size = |key: &str| spec["metrics"]["notice"][key].as_integer().expect("a length") as f32;
    for (key, ours) in [
        ("width", WIDTH),
        ("gap", GAP),
        ("margin", MARGIN),
        ("padding", PADDING),
        ("line_height", LINE),
        ("line_gap", LINE_GAP),
        ("sign_box", SIGN),
        ("part_gap", PART_GAP),
    ] {
        assert_eq!(size(key), ours, "{key}");
    }
}

/// Each has its own eight seconds; a fourth takes the place of the oldest.
#[test]
fn three_stand_and_each_goes_when_its_time_is_over() {
    let mut stack = Stack::default();
    assert_eq!(stack.next_look(), None);
    for (id, at) in [(1, 0), (2, 1_000), (3, 3_000)] {
        stack.add(toast(id), at, 0);
    }
    assert_eq!(stack.next_look(), Some(5_000));
    assert!(!stack.look(false, 7_999));
    assert_eq!((stack.look(false, 8_000), ids(&stack)), (true, vec![2, 3]));
    assert_eq!(stack.next_look(), Some(1_000));
    stack.add(toast(4), 8_000, 0);
    stack.add(toast(5), 8_000, 0);
    assert_eq!(ids(&stack), [3, 4, 5]);
    assert!(stack.look(false, 16_000) && stack.is_empty());
    assert_eq!(stack.next_look(), None, "nothing runs without one");
}

/// Under the pointer no time passes, for none of them, and nothing looks again until it leaves.
#[test]
fn the_time_stands_still_under_the_pointer() {
    let mut stack = standing(2);
    assert!(!stack.is_empty() && !stack.pointed());
    assert!(stack.point(true, 6_000) && !stack.point(true, 6_000));
    assert!(stack.pointed());
    assert_eq!(stack.next_look(), None);
    assert!(!stack.look(false, 600_000));
    stack.point(false, 600_000);
    assert_eq!(stack.next_look(), Some(2_000));
    // It clicked the last one away: the next one's time passes.
    stack.point(true, 600_000);
    assert!(stack.take(&[1, 2]));
    assert!(stack.is_empty());
    stack.add(toast(3), 700_000, 0);
    assert_eq!(stack.next_look(), Some(LIFE_MS));
}

/// Where no window comes those that stood are gone, and one that is still asked about comes with its answer.
#[test]
fn what_is_asked_about_outlives_those_that_stood() {
    let mut stack = standing(2);
    stack.ask(9);
    stack.clear_standing();
    assert!(stack.is_empty());
    assert!(stack.answered(9));
}

/// Without a window no time passes, whatever was known of the pointer and of him, and it goes on with the next window.
#[test]
fn the_time_stands_still_without_a_window() {
    let mut stack = standing(1);
    stack.point(true, 1_000);
    stack.hide(true, 2_000);
    assert!(!stack.pointed());
    assert_eq!(stack.next_look(), None);
    assert!(!stack.look(false, 600_000));
    stack.hide(false, 600_000);
    assert_eq!(stack.next_look(), Some(LIFE_MS - 1_000));
}

/// While he is away the time does not start, and one that ended as he had just left has it whole again.
#[test]
fn it_waits_for_a_user_who_is_away() {
    let mut stack = standing(1);
    assert!(!stack.look(true, 0));
    assert_eq!(stack.next_look(), Some(LOOK_MS));
    assert!(!stack.look(true, 3_600_000));
    assert!(!stack.look(false, 3_601_000));
    assert_eq!(stack.next_look(), Some(LIFE_MS));

    assert!(!stack.look(true, 3_601_000 + LIFE_MS), "he left meanwhile");
    assert!(!stack.look(false, 3_700_000));
    assert_eq!(stack.next_look(), Some(LIFE_MS));
    assert!(stack.look(false, 3_700_000 + LIFE_MS));
}

/// One that was taken back while the computer was asked whether anything may be shown never comes.
#[test]
fn one_taken_back_before_it_came_never_comes() {
    let mut stack = Stack::default();
    stack.ask(1);
    stack.ask(2);
    assert!(!stack.take(&[1]), "none stood");
    assert!(!stack.answered(1));
    assert!(stack.answered(2));
    assert!(!stack.answered(2), "once");
    stack.ask(3);
    stack.add(toast(4), 0, 0);
    stack.clear();
    assert!(stack.is_empty() && !stack.answered(3));
}

/// The window is as large as what stands in it, in the lower right corner of what the taskbar leaves free, wherever the
/// taskbar and the screen are.
#[test]
fn it_stands_in_the_corner_of_the_work_area() {
    // As in the approved picture: two hairlines, the padding, and three lines of 20 px with 4 px between them.
    assert_eq!(height(1, true), 94.0);
    // Beside the message: the hairlines, the padding, the sign and the gap behind it.
    assert_eq!(message_width(WIDTH), 382.0);
    let whole = height(2, true);
    assert_eq!(whole - height(1, true), LINE);
    assert_eq!(height(1, true) - height(0, true), LINE + LINE_GAP);
    assert_eq!(height(1, true) - height(1, false), LINE + LINE_GAP);
    let size = window_size(&[whole, height(1, false)], 1_920.0);
    assert_eq!(size, (WIDTH, whole + GAP + height(1, false)));
    for area in [
        [0.0, 0.0, 1_920.0, 1_040.0],
        [0.0, 40.0, 1_920.0, 1_080.0],
        [60.0, 0.0, 1_920.0, 1_080.0],
        [0.0, 0.0, 1_860.0, 1_080.0],
        [-2_560.0, -200.0, 0.0, 1_200.0],
    ] {
        let (x, y) = origin(area, size);
        assert_eq!((x + size.0, y + size.1), (area[2] - MARGIN, area[3] - MARGIN));
    }
    let (narrow, _) = window_size(&[whole], 300.0);
    assert_eq!(narrow, 300.0 - 2.0 * MARGIN);
}
