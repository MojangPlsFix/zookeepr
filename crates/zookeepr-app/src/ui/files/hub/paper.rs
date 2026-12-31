//! The pages of the PDF on the screen: drawn one at a time in a process of their own ([`crate::pdf_sys`]), which is there as
//! long as the file is looked at. Only the pages in sight and the next one have pixels.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use gpui::{Context, RenderImage, Task};
use image::{Frame, RgbaImage};

use super::*;
use crate::apart::End;
use crate::pdf::Drawn;
use crate::pdf_sys::Reader;
use crate::vm::files::state::Page;

/// A page is drawn in another size this long after that last changed: not in every frame of a window that is resized.
const SETTLED: Duration = Duration::from_millis(150);

type Data = Arc<Vec<u8>>;

/// Ends the process, also one that is about to start.
#[derive(Clone, Default)]
struct Stop(Arc<Mutex<(bool, Option<End>)>>);

impl Stop {
    fn started(&self, end: End) {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if held.0 {
            end.now();
        }
        held.1 = Some(end);
    }

    fn now(&self) {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        held.0 = true;
        if let Some(end) = held.1.take() {
            end.now();
        }
    }
}

/// A page as it was drawn last, or why it was not.
struct Sheet {
    image: Result<Arc<RenderImage>, String>,
    width: u32,
    /// Of which reading of the file ([`Paper::turn`]).
    turn: u64,
}

#[derive(Default)]
pub(in crate::ui::files) struct Paper {
    of: Option<(Place, String)>,
    data: Option<Data>,
    /// Counts the processes: what comes from one that was ended is not heard.
    turn: u64,
    stop: Stop,
    /// The process, while it has nothing to do.
    reader: Option<Reader>,
    busy: bool,
    sheets: HashMap<usize, Sheet>,
    /// The pages that are to be there and how wide, in device pixels, the first ones first.
    wanted: Vec<(usize, u32)>,
    /// Those widths have not changed for a moment.
    settled: bool,
    settling: Option<Task<()>>,
}

impl Paper {
    /// Ends the process, whatever it does.
    fn end(&mut self, cx: &Context<Hub>) {
        std::mem::take(&mut self.stop).now();
        self.turn += 1;
        self.busy = false;
        bury(self.reader.take(), cx);
    }

    fn drop_sheets(&mut self, keep: impl Fn(usize) -> bool, cx: &mut Context<Hub>) {
        self.sheets.retain(|page, sheet| {
            let keep = keep(*page);
            if let (false, Ok(image)) = (keep, &sheet.image) {
                cx.drop_image(Arc::clone(image), None);
            }
            keep
        });
    }

    /// The next page to be drawn: one that is not there, then one that is there in another size.
    fn next(&self, settled: bool) -> Option<(usize, u32)> {
        let is = |sharp: bool| {
            let mut wanted = self.wanted.iter();
            wanted.find(|(page, width)| match self.sheets.get(page) {
                Some(sheet) if sheet.turn == self.turn => sharp && sheet.image.is_ok() && sheet.width != *width,
                _ => true,
            })
        };
        is(false).or_else(|| is(true).filter(|_| settled)).copied()
    }
}

/// Waits for the end of the process on another thread.
fn bury(reader: Option<Reader>, cx: &Context<Hub>) {
    if let Some(reader) = reader {
        cx.background_executor().spawn(async move { drop(reader) }).detach();
    }
}

fn image(drawn: Drawn) -> Result<Arc<RenderImage>, String> {
    let pixels = RgbaImage::from_raw(drawn.width, drawn.height, drawn.pixels);
    let pixels = pixels.ok_or_else(|| crate::svg_sys::FAILED.to_owned())?;
    Ok(Arc::new(RenderImage::new([Frame::new(pixels)])))
}

impl Hub {
    /// Page `page` as it was drawn last; `Err` with the reason when it cannot be.
    pub(in crate::ui::files) fn sheet(&self, page: usize) -> Option<Result<Arc<RenderImage>, String>> {
        self.paper.sheets.get(&page).map(|sheet| sheet.image.clone())
    }

    /// The pages in sight and the next one, and how wide they are, in device pixels.
    pub(in crate::ui::files) fn want_sheets(&mut self, wanted: Vec<(usize, u32)>, cx: &mut Context<Self>) {
        if self.paper.wanted == wanted {
            return;
        }
        self.paper
            .drop_sheets(|page| wanted.iter().any(|(of, _)| *of == page), cx);
        (self.paper.wanted, self.paper.settled) = (wanted, false);
        self.paper.settling = Some(cx.spawn(async move |hub, cx| {
            cx.background_executor().timer(SETTLED).await;
            let _ = hub.update(cx, |hub, cx| {
                hub.paper.settled = true;
                hub.draw_paper(cx);
            });
        }));
        self.draw_paper(cx);
    }

    /// [`Files::at_rest`], and everything of a PDF that is in sight is drawn.
    #[cfg(feature = "ui-test")]
    pub fn at_rest(&self) -> bool {
        let done = self.paper.reader.is_some() && self.paper.next(true).is_none();
        self.files.at_rest() && (self.files.paper_data().is_none() || done)
    }

    /// The pages that have pixels, for the UI harness.
    #[cfg(feature = "ui-test")]
    pub fn sheets(&self) -> Vec<usize> {
        let mut pages: Vec<usize> = self.paper.sheets.keys().copied().collect();
        pages.sort_unstable();
        pages
    }

    /// How many pixels wide page `page` was drawn, for the UI harness.
    #[cfg(feature = "ui-test")]
    pub fn sheet_width(&self, page: usize) -> Option<u32> {
        self.paper.sheets.get(&page).map(|sheet| sheet.width)
    }

    /// Whether a process draws or waits to, for the UI harness.
    #[cfg(feature = "ui-test")]
    pub fn reads_paper(&self) -> bool {
        self.paper.reader.is_some() || self.paper.busy
    }

    pub(super) fn draw_paper(&mut self, cx: &mut Context<Self>) {
        let of = match (&self.place, self.files.page(), self.files.paper()) {
            (Some(place), Some(Page::File(path)), Some(_)) => Some((place.clone(), path.clone())),
            _ => None,
        };
        let data = self.files.paper_data().cloned();
        let paper = &mut self.paper;
        let same = match (&paper.data, &data) {
            (Some(was), Some(now)) => Arc::ptr_eq(was, now),
            (None, None) => true,
            _ => false,
        };
        if of != paper.of || !same {
            // Written anew: the old pages stay until the new ones are there.
            if of != paper.of || data.is_none() {
                paper.drop_sheets(|_| false, cx);
                paper.wanted.clear();
            }
            paper.end(cx);
            (paper.of, paper.data) = (of, data);
        }
        let Some(data) = paper.data.clone().filter(|_| !paper.busy) else {
            return;
        };
        let turn = paper.turn;
        match paper.reader.take() {
            None => {
                let stop = paper.stop.clone();
                paper.busy = true;
                cx.spawn(async move |hub, cx| {
                    let of = Arc::clone(&data);
                    let open = move || Reader::open(&of, |end| stop.started(end));
                    let opened = aside(cx.background_executor(), "pages", open).await;
                    let opened = opened.unwrap_or_else(|| Err(crate::svg_sys::FAILED.to_owned()));
                    let _ = hub.update(cx, |hub, cx| {
                        let (reader, sizes) = match opened {
                            Ok((reader, sizes)) => (Some(reader), Ok(sizes)),
                            Err(why) => (None, Err(why)),
                        };
                        if hub.paper.turn != turn {
                            return bury(reader, cx);
                        }
                        (hub.paper.busy, hub.paper.reader) = (false, reader);
                        hub.files.paper_opened(&data, sizes);
                        hub.settle(cx);
                        cx.notify();
                    });
                })
                .detach();
            }
            Some(mut reader) => {
                let Some((page, width)) = paper.next(paper.settled) else {
                    paper.reader = Some(reader);
                    return;
                };
                paper.busy = true;
                cx.spawn(async move |hub, cx| {
                    let draw = move || {
                        let drawn = reader.draw(page as u32, width);
                        let gone = drawn.as_ref().is_err_and(|failure| failure.gone);
                        let image = drawn.map_err(|failure| failure.why).and_then(image);
                        // One that ended is waited for here.
                        ((!gone).then_some(reader), image)
                    };
                    let drawn = aside(cx.background_executor(), "page", draw).await;
                    let (reader, image) = drawn.unwrap_or_else(|| (None, Err(crate::svg_sys::FAILED.to_owned())));
                    let _ = hub.update(cx, |hub, cx| hub.drawn_paper(turn, reader, page, width, image, cx));
                })
                .detach();
            }
        }
    }

    fn drawn_paper(
        &mut self,
        turn: u64,
        reader: Option<Reader>,
        page: usize,
        width: u32,
        image: Result<Arc<RenderImage>, String>,
        cx: &mut Context<Self>,
    ) {
        let paper = &mut self.paper;
        if paper.turn != turn {
            return bury(reader, cx);
        }
        // Without one the next page gets a new process: one that cannot be drawn takes no other along.
        (paper.busy, paper.reader) = (false, reader);
        if paper.wanted.iter().any(|(of, _)| *of == page) {
            let sheet = Sheet { image, width, turn };
            if let Some(Sheet { image: Ok(old), .. }) = paper.sheets.insert(page, sheet) {
                cx.drop_image(old, None);
            }
            cx.notify();
        }
        self.draw_paper(cx);
    }
}
