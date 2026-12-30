//! A PDF on the page. Its bytes come in parts and are drawn elsewhere, from [`Files::paper_data`]; here is what of them is
//! there, why there is nothing to see, and where he reads ([`Pages`]).

use std::sync::Arc;

use super::{Files, Page};
use crate::vm::files::ask::Call;
use crate::vm::files::block::EMPTY;
use crate::vm::files::pages::Pages;
use crate::vm::files::reply::Piece;

/// The largest that is read: all of it is in the memory while it is on the page.
const SIZE_MAX: u64 = 100 << 20;

#[derive(Clone, Debug, Default)]
pub struct Paper {
    pub pages: Pages,
    /// The whole file.
    data: Option<Arc<Vec<u8>>>,
    /// What the core calls the state of the file that is here, or that was refused, and how large it is.
    stamp: String,
    size: u64,
    /// What came so far of a newer one, and of how much.
    coming: Vec<u8>,
    coming_of: Option<(String, u64)>,
    /// It has no pages to show.
    failed: bool,
}

/// Whether the file `path` is shown as pages.
pub fn is_paper(path: &str) -> bool {
    let ending = path.len().checked_sub(4).and_then(|at| path.get(at..));
    ending.is_some_and(|ending| ending.eq_ignore_ascii_case(".pdf"))
}

impl Paper {
    /// Nobody looks at it: what takes memory goes, and the place stays.
    pub(super) fn rest(&mut self) {
        let pages = std::mem::take(&mut self.pages);
        *self = Paper {
            pages,
            ..Paper::default()
        };
    }

    /// The question for what is missing of the file `path`, or for whether it changed.
    pub(super) fn call(&self, path: String) -> Call {
        let (from, stamp) = match &self.coming_of {
            Some((stamp, _)) => (self.coming.len() as u64, stamp.clone()),
            None => (self.size, self.stamp.clone()),
        };
        Call::Part { path, from, stamp }
    }

    /// Takes `piece`: true when the file is here whole, and another than before.
    fn take(&mut self, piece: Piece) -> bool {
        if self.coming_of.is_none() && !self.stamp.is_empty() && piece.stamp == self.stamp {
            return false;
        }
        if piece.from != self.coming.len() as u64 {
            // It was written meanwhile, and begins anew.
            self.coming.clear();
            if piece.from != 0 {
                self.coming_of = None;
                return false;
            }
        }
        let ends = piece.data.is_empty();
        if self.coming.is_empty() && piece.size <= SIZE_MAX {
            // Else it is copied over and over while it grows.
            self.coming.reserve_exact(piece.size as usize);
        }
        self.coming.extend(piece.data);
        let whole = ends || self.coming.len() as u64 >= piece.size;
        if !whole && piece.size <= SIZE_MAX {
            self.coming_of = Some((piece.stamp, piece.size));
            return false;
        }
        (self.stamp, self.size) = (piece.stamp, piece.size);
        self.coming_of = None;
        self.data = Some(Arc::new(std::mem::take(&mut self.coming)));
        true
    }
}

impl Files {
    /// The PDF on the page, while there is none of its pages to show too.
    pub fn paper(&self) -> Option<&Paper> {
        matches!(self.page(), Some(Page::File(path)) if is_paper(path)).then_some(&self.paper)
    }

    /// The pages in the place of code.
    pub fn pages(&self) -> Option<&Pages> {
        let paper = self.paper().filter(|paper| !paper.failed)?;
        Some(&paper.pages)
    }

    pub fn pages_mut(&mut self) -> Option<&mut Pages> {
        self.pages()?;
        Some(&mut self.paper.pages)
    }

    /// The PDF that is to be drawn: the one on the screen.
    pub fn paper_data(&self) -> Option<&Arc<Vec<u8>>> {
        let paper = self.paper().filter(|_| self.showing().page)?;
        paper.data.as_ref()
    }

    /// The PDF on the page cannot be shown.
    pub fn paper_failed(&self) -> bool {
        self.paper().is_some_and(|paper| paper.failed)
    }

    /// What came of a large one, and its size, in bytes.
    pub fn paper_comes(&self) -> Option<(u64, u64)> {
        let paper = self.paper()?;
        let (_, size) = paper.coming_of.as_ref()?;
        Some((paper.coming.len() as u64, *size))
    }

    pub(super) fn paper_came(&mut self, piece: Result<Piece, String>, now: u64) {
        let piece = match piece {
            Ok(piece) => piece,
            Err(why) => {
                // The next answer counts, also when the file is as it was before it could not be read.
                self.paper.rest();
                return self.refuse_paper(why);
            }
        };
        if !self.paper.take(piece) {
            if self.paper.coming_of.is_some() || self.paper.stamp.is_empty() {
                self.want_file(now);
            }
            return;
        }
        match self.paper.size {
            0 => self.refuse_paper(EMPTY.to_owned()),
            1..=SIZE_MAX => {}
            _ => self.refuse_paper(told("it is larger than 100 MB")),
        }
    }

    fn refuse_paper(&mut self, line: String) {
        (self.paper.data, self.paper.failed) = (None, true);
        self.file.read(Err(line));
    }

    /// Its pages could not be laid out.
    pub(super) fn paper_broke(&mut self) {
        self.refuse_paper(told("it cannot be laid out"));
    }

    /// The PDF `data` was opened: the sizes of its pages, or why not.
    pub fn paper_opened(&mut self, data: &Arc<Vec<u8>>, opened: Result<Vec<(f32, f32)>, String>) {
        if !self.paper.data.as_ref().is_some_and(|of| Arc::ptr_eq(of, data)) {
            return;
        }
        match opened {
            Ok(sizes) => {
                self.paper.failed = false;
                self.paper.pages.read(sizes);
            }
            Err(why) => self.refuse_paper(told(&why)),
        }
    }
}

fn told(why: &str) -> String {
    format!("This PDF cannot be shown: {why}")
}

#[cfg(test)]
mod tests {
    use super::super::{Showing, Status};
    use super::*;
    use crate::vm::files::reply::Reply;

    fn open() -> Files {
        let mut files = Files::new("w", []);
        files.set_status(Status::default(), 0);
        files.set_live(true, 0);
        files.show(Showing { list: None, page: true }, 0);
        files.open_file("docs/a.PDF", None, 0);
        files
    }

    /// Answers the question that is on its way, which has to be for the bytes from `from` on of `stamp`.
    fn answer(files: &mut Files, asked: (u64, &str), piece: Piece) {
        let ask = files.take_asks().pop().expect("asked");
        let Call::Part { path, from, stamp } = &ask.call else {
            panic!("{ask:?}")
        };
        assert_eq!((path.as_str(), *from, stamp.as_str()), ("docs/a.PDF", asked.0, asked.1));
        files.answer(&ask, Ok(Reply::Part(piece)), 0);
    }

    fn piece(stamp: &str, size: u64, from: u64, data: &[u8]) -> Piece {
        Piece {
            stamp: stamp.into(),
            size,
            from,
            data: data.to_vec(),
        }
    }

    #[test]
    fn a_pdf_is_one_by_its_name() {
        for (path, is) in [
            ("a.pdf", true),
            ("a/B.PDF", true),
            (".pdf", true),
            ("pdf", false),
            ("ä.pdfx", false),
            ("€df", false),
        ] {
            assert_eq!(is_paper(path), is, "{path}");
        }
    }

    #[test]
    fn it_comes_in_parts_and_is_not_asked_for_again_while_it_is_the_same() {
        let mut files = open();
        answer(&mut files, (0, ""), piece("s1", 5, 0, b"abc"));
        assert_eq!((files.paper_comes(), files.paper_data()), (Some((3, 5)), None));
        answer(&mut files, (3, "s1"), piece("s1", 5, 3, b"de"));
        let data = files.paper_data().expect("whole").clone();
        assert_eq!((&**data, files.paper_comes()), (&b"abcde"[..], None));
        assert!(files.take_asks().is_empty());
        files.paper_opened(&data, Ok(vec![(600.0, 800.0); 9]));
        assert_eq!(files.pages().map(Pages::count), Some(9));

        files.refresh(0);
        answer(&mut files, (5, "s1"), piece("s1", 5, 5, b""));
        assert!(Arc::ptr_eq(files.paper_data().expect("still"), &data));
        // Written anew: what is shown stays until the new one is open.
        files.refresh(0);
        answer(&mut files, (5, "s1"), piece("s2", 3, 0, b"xyz"));
        assert_eq!(files.pages().map(Pages::count), Some(9));
        files.paper_opened(&data, Ok(Vec::new()));
        assert_eq!(files.pages().map(Pages::count), Some(9), "that was the old one");
        let new = files.paper_data().expect("new").clone();
        files.paper_opened(&new, Ok(vec![(600.0, 800.0)]));
        assert_eq!(files.pages().map(Pages::count), Some(1));
    }

    #[test]
    fn one_that_is_written_while_it_comes_begins_anew() {
        let mut files = open();
        answer(&mut files, (0, ""), piece("s1", 5, 0, b"abc"));
        answer(&mut files, (3, "s1"), piece("s2", 4, 0, b"xy"));
        answer(&mut files, (2, "s2"), piece("s2", 4, 2, b"zz"));
        assert_eq!(files.paper_data().map(|data| data.as_slice()), Some(&b"xyzz"[..]));
        // It became shorter than it said.
        files.refresh(0);
        answer(&mut files, (4, "s2"), piece("s3", 9, 0, b"ab"));
        answer(&mut files, (2, "s3"), piece("s3", 9, 2, b""));
        assert_eq!(files.paper_data().map(|data| data.as_slice()), Some(&b"ab"[..]));
    }

    #[test]
    fn what_cannot_be_shown_says_why_and_is_not_read_again() {
        let line = |files: &Files| files.file.blocks[0].notes.concat();
        let mut files = open();
        answer(&mut files, (0, ""), piece("s1", SIZE_MAX + 1, 0, b"abc"));
        assert!(files.paper_failed() && files.pages().is_none() && files.paper_data().is_none());
        assert_eq!(line(&files), "This PDF cannot be shown: it is larger than 100 MB");
        assert!(files.take_asks().is_empty());
        files.refresh(0);
        answer(
            &mut files,
            (SIZE_MAX + 1, "s1"),
            piece("s1", SIZE_MAX + 1, SIZE_MAX + 1, b""),
        );
        assert!(files.paper_failed());

        files.refresh(0);
        answer(&mut files, (SIZE_MAX + 1, "s1"), piece("s2", 1, 0, b"x"));
        let data = files.paper_data().expect("whole").clone();
        files.paper_opened(&data, Err("it has a password".into()));
        assert_eq!(line(&files), "This PDF cannot be shown: it has a password");
        // Mended.
        files.refresh(0);
        answer(&mut files, (1, "s2"), piece("s3", 1, 0, b"y"));
        let data = files.paper_data().expect("whole").clone();
        files.paper_opened(&data, Ok(vec![(1.0, 1.0)]));
        assert!(files.pages().is_some());
        files.refresh(0);
        answer(&mut files, (1, "s3"), piece("s4", 0, 0, b""));
        assert_eq!(line(&files), EMPTY);
    }

    /// The connection broke, or another program had the file for itself: it is read once more although it is the same.
    #[test]
    fn one_that_could_not_be_read_once_is_read_again() {
        let mut files = open();
        answer(&mut files, (0, ""), piece("s1", 1, 0, b"x"));
        files.refresh(0);
        let ask = files.take_asks().pop().expect("asked");
        files.answer(&ask, Err("it is busy".into()), 0);
        assert!(files.paper_failed());
        files.refresh(0);
        answer(&mut files, (0, ""), piece("s1", 1, 0, b"x"));
        let data = files.paper_data().expect("whole").clone();
        files.paper_opened(&data, Ok(vec![(1.0, 1.0)]));
        assert!(files.pages().is_some());
    }

    /// Of a worktree he left only the place is kept.
    #[test]
    fn it_is_read_anew_when_he_comes_back() {
        let mut files = open();
        answer(&mut files, (0, ""), piece("s1", 1, 0, b"x"));
        let data = files.paper_data().expect("whole").clone();
        files.paper_opened(&data, Ok(vec![(600.0, 800.0); 9]));
        files.pages_mut().expect("pages").set_room(648.0, 600.0);
        files.pages_mut().expect("pages").scroll_to(3_000.0);
        files.rest();
        files.leave(0);
        files.set_live(true, 0);
        files.show(Showing { list: None, page: true }, 0);
        assert_eq!(
            (files.paper_data(), files.pages().map(Pages::position)),
            (None, Some(3_000.0))
        );
        answer(&mut files, (0, ""), piece("s1", 1, 0, b"x"));
        assert!(files.paper_data().is_some());
        files.open_file("b.pdf", None, 0);
        assert_eq!(files.pages().map(Pages::count), Some(0));
    }
}
