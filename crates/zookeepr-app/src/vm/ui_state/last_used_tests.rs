use super::*;

/// AC-PAL-28: the last five rows of the command palette, each once and the latest first, over a restart; quitting is none.
#[test]
fn the_last_five_are_remembered() {
    let mut s = UiState::default();
    let empty = serde_json::to_string(&s).expect("serialise");
    assert!(!empty.contains("last_used"), "{empty}");
    for id in ["a", "b", "c", "d", "e", "f"] {
        assert!(s.record_used(id));
    }
    assert!(!s.record_used("f"), "the latest already");
    assert!(!s.record_used("core.stop"));
    assert_eq!(s.last_used, ["f", "e", "d", "c", "b"]);
    assert!(s.record_used("d"));
    assert_eq!(s.last_used, ["d", "f", "e", "c", "b"]);
    let back: UiState = serde_json::from_str(&serde_json::to_string(&s).expect("serialise")).expect("parse");
    assert_eq!(back.last_used, s.last_used);
}
