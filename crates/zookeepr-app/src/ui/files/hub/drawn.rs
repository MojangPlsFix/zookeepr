//! What is drawn of the file on the page when it is shown as more than its code: a Markdown text is read, an SVG and the
//! pictures of a text are made, all on background threads.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{Context, RenderImage, Task};

use super::*;
use crate::vm::files::doc::Doc;
use crate::vm::files::reply::Content;
use crate::vm::files::state::Page;
use crate::vm::markdown;
use crate::vm::markdown::view::View;

/// A text that is not read by then is shown as its code.
const READING_MAX: Duration = Duration::from_secs(5);
/// A picture is made in another size this long after that last changed: not in every frame of a window that is resized.
const SETTLED: Duration = Duration::from_millis(150);

#[derive(Default)]
pub(in crate::ui::files) struct Drawn {
    /// The kinds of files he looks at as code, in every worktree.
    pub(super) as_code: Vec<Kind>,
    pictures: Pictures,
    /// The file they are of.
    of: Option<(Place, String)>,
    wanted: Vec<(String, Want)>,
    settling: Option<Task<()>>,
}

/// Reads the Markdown `doc`; whatever it does to the reader, the app goes on.
fn read(doc: &Doc) -> Result<Arc<markdown::Page>, String> {
    if doc.more {
        return Err("it is too large".to_owned());
    }
    let started = Instant::now();
    let read = || markdown::read(doc.whole(), &|| started.elapsed() > READING_MAX);
    match catch_unwind(AssertUnwindSafe(read)) {
        Ok(page) => page.map(Arc::new).map_err(str::to_owned),
        Err(_) => Err("it cannot be read".to_owned()),
    }
}

impl Hub {
    /// The kinds of files he looks at as code, as he left them.
    pub fn set_as_code(&mut self, kinds: &[Kind]) {
        self.drawn.as_code = kinds.to_vec();
        self.files.set_as_code(kinds);
    }

    /// Turns the file on the page between its code and what that is for: the kinds that are code now.
    pub fn turn_look(&mut self, cx: &mut Context<Self>) -> Vec<Kind> {
        self.act(cx, |files, _| files.turn_look());
        self.drawn.as_code = self.files.as_code().to_vec();
        self.drawn.as_code.clone()
    }

    /// Lays out the Markdown text on the page, with what there is of its pictures.
    pub(in crate::ui::files) fn lay_out_text<R>(
        &mut self,
        act: impl FnOnce(&mut View, &dyn Fn(&str) -> Shown) -> R,
    ) -> R {
        let pictures = &self.drawn.pictures;
        act(&mut self.files.shown.text, &|path| pictures.shown(path))
    }

    /// The pages of the PDF on the page, to be laid out in the frame that draws them.
    pub(in crate::ui::files) fn lay_out_pages(&mut self) -> Option<&mut crate::vm::files::pages::Pages> {
        self.files.pages_mut()
    }

    pub(in crate::ui::files) fn shown_picture(&self, path: &str) -> Shown {
        self.drawn.pictures.shown(path)
    }

    /// The pictures in sight, and how wide.
    pub(in crate::ui::files) fn want_pictures(&mut self, wanted: Vec<(String, Want)>, cx: &mut Context<Self>) {
        if self.drawn.wanted == wanted {
            return;
        }
        self.drawn.wanted.clone_from(&wanted);
        let (asks, gone) = self.drawn.pictures.want(wanted);
        drop_images(gone, cx);
        // An SVG on the page is here already, or on its way.
        if self.files.kind() != Some(Kind::Svg) {
            asks.iter().for_each(|path| self.files.want_picture(path));
        }
        self.settle(cx);
    }

    pub(super) fn picture_came(&mut self, path: &str, reply: Result<Reply, String>, cx: &mut Context<Self>) {
        if !self.files.waits_for_picture(path) {
            return;
        }
        let source = match reply {
            Ok(Reply::Read(Content::Picture(file))) => Some(Source::File(file)),
            Ok(Reply::Read(Content::Text(doc))) if !doc.more => Some(Source::Svg(doc)),
            _ => None,
        };
        if !self.drawn.pictures.came(path, source) {
            self.files.pictured(path);
        }
        self.settle(cx);
        cx.notify();
    }

    pub(super) fn draw(&mut self, cx: &mut Context<Self>) {
        let of = match (&self.place, self.files.page()) {
            (Some(place), Some(Page::File(path))) => Some((place.clone(), path.clone())),
            _ => None,
        };
        if self.drawn.of != of {
            self.drawn.of = of;
            self.drawn.wanted.clear();
            drop_images(self.drawn.pictures.clear(), cx);
        }
        if let Some((Kind::Markdown, doc)) = self.files.undrawn() {
            self.read_text(doc, cx);
        }
        if let (Some(doc), Some((_, path))) = (self.files.svg().cloned(), &self.drawn.of) {
            self.drawn.pictures.came(path, Some(Source::Svg(Arc::clone(&doc))));
            // It may be the same again, which is not drawn twice.
            let end = self.drawn.pictures.end(path).filter(|_| !self.files.is_drawn());
            if let Some(why) = end {
                self.files.svg_drawn(path, &doc, why);
            }
        }
        self.make_picture(false, cx);
    }

    fn read_text(&mut self, doc: Arc<Doc>, cx: &mut Context<Self>) {
        let place = self.place.clone();
        cx.spawn(async move |hub, cx| {
            let of = Arc::clone(&doc);
            let page = cx.background_executor().spawn(async move { read(&of) }).await;
            let drawn = page.clone();
            let _ = hub.update(cx, |hub, cx| {
                let Some(files) = hub.files_of(place.as_ref()) else {
                    return;
                };
                files.drawn(&doc, drawn.map(Some));
                // What it names may be another picture by now.
                hub.drawn.pictures.outdate();
                hub.drawn.wanted.clear();
                hub.settle(cx);
                cx.notify();
            });
            // Its code is plain until then.
            let Ok(page) = page.map_err(drop) else { return };
            let of = Arc::clone(&page);
            let inks = cx.background_executor().spawn(async move { of.inks() }).await;
            let _ = hub.update(cx, |hub, cx| {
                if let Some(files) = hub.files_of(place.as_ref()) {
                    files.shown.text.dress(&page, inks);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The files of `place`, which may not be the current one any more.
    fn files_of(&mut self, place: Option<&Place>) -> Option<&mut Files> {
        if self.place.as_ref() == place {
            return Some(&mut self.files);
        }
        let away = self.away.iter_mut().find(|(away, _)| Some(away) == place);
        away.map(|(_, files)| files)
    }

    /// Makes the next picture; `settled`: also one that is there in another size.
    fn make_picture(&mut self, settled: bool, cx: &mut Context<Self>) {
        let Some(job) = self.drawn.pictures.next(settled) else {
            if !self.drawn.pictures.is_busy() && self.drawn.pictures.unsettled() {
                self.drawn.settling = Some(cx.spawn(async move |hub, cx| {
                    cx.background_executor().timer(SETTLED).await;
                    let _ = hub.update(cx, |hub, cx| hub.make_picture(true, cx));
                }));
            }
            return;
        };
        let place = self.place.clone();
        cx.spawn(async move |hub, cx| {
            let (job, made) = cx
                .background_executor()
                .spawn(async move {
                    let made = job.run();
                    (job, made)
                })
                .await;
            let _ = hub.update(cx, |hub, cx| {
                let why = made.as_ref().err().cloned();
                let old = hub.drawn.pictures.made(&job, made);
                drop_images(old, cx);
                if let Some(files) = hub.files_of(place.as_ref()) {
                    files.pictured(&job.path);
                    if let Some(doc) = job.doc() {
                        files.svg_drawn(&job.path, doc, why);
                    }
                }
                hub.settle(cx);
                cx.notify();
            });
        })
        .detach();
    }
}

fn drop_images(images: impl IntoIterator<Item = Arc<RenderImage>>, cx: &mut Context<Hub>) {
    images.into_iter().for_each(|image| cx.drop_image(image, None));
}
