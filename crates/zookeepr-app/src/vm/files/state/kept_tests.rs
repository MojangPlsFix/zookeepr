use super::*;
use crate::vm::files::ask::Call;

/// A file he opened that is gone is not offered again.
#[test]
fn a_file_that_cannot_be_read_is_no_recent_one() {
    let mut files = Files::with("w1", Kept::default());
    files.set_live(true, 0);
    for path in ["a", "gone"] {
        files.opened(path, 5);
        files.open_file(path, None, 0);
    }
    let asks = files.take_asks();
    let read = asks
        .iter()
        .find(|ask| ask.call == Call::Read("gone".into()))
        .expect("it");
    files.answer(read, Err("no such file".into()), 1);
    let left: Vec<&str> = files.recent().iter().map(|opened| opened.path.as_str()).collect();
    assert_eq!(left, ["a"]);
}
