use super::*;

fn at(ms: u64) -> Instant {
    // A fixed origin per test run; only differences matter.
    static ORIGIN: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
    *ORIGIN + Duration::from_millis(ms)
}

#[test]
fn hold_captures_when_not_synchronized() {
    let mut h = Hold::default();
    assert_eq!(h.step(false, true, at(0)), HoldStep::Capture);
    assert_eq!(h.deadline(), None);
}

#[test]
fn hold_keeps_the_frame_until_the_cap_then_releases_once() {
    let mut h = Hold::default();
    assert_eq!(h.step(true, true, at(100)), HoldStep::Hold);
    assert_eq!(h.deadline(), Some(at(1100)));
    assert_eq!(h.step(true, true, at(1099)), HoldStep::Hold);
    assert_eq!(h.step(true, true, at(1100)), HoldStep::Release);
    assert_eq!(h.deadline(), None);
    // The program sets the mode again: a fresh cap starts.
    assert_eq!(h.step(true, true, at(1200)), HoldStep::Hold);
    assert_eq!(h.deadline(), Some(at(2200)));
}

#[test]
fn hold_ends_when_the_program_releases_it() {
    let mut h = Hold::default();
    assert_eq!(h.step(true, true, at(0)), HoldStep::Hold);
    assert_eq!(h.step(false, true, at(10)), HoldStep::Capture);
    assert_eq!(h.deadline(), None);
    // A later hold gets a full cap again, not the remainder.
    assert_eq!(h.step(true, true, at(5000)), HoldStep::Hold);
    assert_eq!(h.step(true, true, at(5999)), HoldStep::Hold);
}

#[test]
fn hold_without_a_frame_to_keep_captures() {
    let mut h = Hold::default();
    assert_eq!(h.step(true, false, at(0)), HoldStep::Capture);
    assert_eq!(h.deadline(), None);
}

#[test]
fn attrs_follow_the_style_flag_bits() {
    let a = Attrs::from_style_flags(GHOSTTY_STYLE_FLAG_BOLD as u16 | GHOSTTY_STYLE_FLAG_OVERLINE as u16);
    assert!(a.contains(Attrs::BOLD) && a.contains(Attrs::OVERLINE));
    assert!(!a.contains(Attrs::ITALIC) && !a.is_empty());
    assert_eq!(Attrs::from_style_flags(0x0100), Attrs::default());
    for (flag, attr) in [
        (GHOSTTY_STYLE_FLAG_ITALIC, Attrs::ITALIC),
        (GHOSTTY_STYLE_FLAG_FAINT, Attrs::FAINT),
        (GHOSTTY_STYLE_FLAG_BLINK, Attrs::BLINK),
        (GHOSTTY_STYLE_FLAG_INVERSE, Attrs::INVERSE),
        (GHOSTTY_STYLE_FLAG_INVISIBLE, Attrs::INVISIBLE),
        (GHOSTTY_STYLE_FLAG_STRIKETHROUGH, Attrs::STRIKETHROUGH),
    ] {
        assert_eq!(Attrs::from_style_flags(flag as u16), attr);
    }
}
