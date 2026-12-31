//! What is drawn of the file on the page when it is shown as more than its code: a Markdown text is read, an SVG and the
//! pictures of a text are made, all on background threads.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{Context, RenderImage, Task};

use super::*;
use crate::svg::Art;
use crate::vm::files::compare::Of;
use crate::vm::files::doc::Doc;
use crate::vm::files::reply::Content;
use crate::vm::files::state::Page;
use crate::vm::markdown;
use crate::vm::markdown::view::View;
use crate::vm::table::view::TableView;
use crate::vm::table::{Table, separator};

/// A text that is not read by then is shown as its code.
const READING_MAX: Duration = Duration::from_secs(5);
/// The core sends no more than the beginning of it.
const TOO_LARGE: &str = "it is too large";
/// What a picture says whose making failed.
const CANNOT_DRAW: &str = "it cannot be drawn";
/// A picture is made in another size this long after that last changed: not in every frame of a window that is resized.
const SETTLED: Duration = Duration::from_millis(150);

#[derive(Default)]
pub(in crate::ui::files) struct Drawn {
    /// The kinds of files he looks at as code, in every worktree.
    pub(super) as_code: Vec<Kind>,
    /// The changed files stand as a list, in every worktree.
    pub(super) as_list: bool,
    pictures: Pictures,
    /// The page they are of.
    of: Option<(Place, Page)>,
    wanted: Vec<(Of, Want)>,
    settling: Option<Task<()>>,
    /// When the pictures of a text are read again with it.
    again: u64,
}

/// Reads the Markdown or the diagram `doc`.
fn read(kind: Kind, doc: &Doc) -> Result<Arc<markdown::Page>, String> {
    if doc.more {
        return Err(TOO_LARGE.to_owned());
    }
    let started = Instant::now();
    let page = match kind {
        Kind::Diagram => markdown::diagram(doc.whole()),
        _ => markdown::read(doc.whole(), &|| started.elapsed() > READING_MAX),
    };
    page.map(Arc::new).map_err(str::to_owned)
}

impl Hub {
    /// The kinds of files he looks at as code, as he left them.
    pub fn set_as_code(&mut self, kinds: &[Kind]) {
        self.drawn.as_code = kinds.to_vec();
        self.files.set_as_code(kinds);
    }

    /// The changed files of every worktree as a list, or as a tree.
    pub fn set_as_list(&mut self, as_list: bool) {
        self.drawn.as_list = as_list;
        self.files.list.set_as_list(as_list);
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
        act: impl FnOnce(&mut View, &dyn Fn(&Of) -> (Shown, Option<String>)) -> R,
    ) -> R {
        let pictures = &self.drawn.pictures;
        act(&mut self.files.shown.text, &|of| {
            (pictures.shown(of), pictures.end(of).flatten())
        })
    }

    /// The pages of the PDF on the page, to be laid out in the frame that draws them.
    pub(in crate::ui::files) fn lay_out_pages(&mut self) -> Option<&mut crate::vm::files::pages::Pages> {
        self.files.pages_mut()
    }

    pub(in crate::ui::files) fn shown_picture(&self, of: &Of) -> Shown {
        self.drawn.pictures.shown(of)
    }

    /// The bytes of the file of the picture `of`, 0 while it is not here.
    pub(in crate::ui::files) fn picture_bytes(&self, of: &Of) -> u64 {
        self.drawn.pictures.bytes(of)
    }

    /// The pictures in sight, and how wide.
    pub(in crate::ui::files) fn want_pictures(&mut self, wanted: Vec<(Of, Want)>, cx: &mut Context<Self>) {
        if self.drawn.wanted == wanted {
            return;
        }
        self.drawn.wanted.clone_from(&wanted);
        let (asks, gone) = self.drawn.pictures.want(wanted);
        drop_images(gone, cx);
        for of in &asks {
            if let Of::Diagram(number) = of {
                let diagram = self.files.shown.text.diagrams().numbered(*number);
                let source = diagram.map(|diagram| {
                    let doc = Doc::plain(&diagram.text, false);
                    Source::Text(Art::Diagram, Arc::new(doc))
                });
                self.drawn.pictures.came(of, source, 0);
            } else if self.files.kind() != Some(Kind::Svg) {
                // One that is the page itself is here already, or on its way.
                self.files.want_picture(of);
            }
        }
        let pictures = &self.drawn.pictures;
        let undone = |of: &Of| matches!(of, Of::Diagram(_)) && pictures.end(of).is_none();
        let wanted = self.drawn.wanted.iter().map(|(of, _)| of);
        self.files.wait_for_diagrams(wanted.filter(|of| undone(of)).cloned());
        self.settle(cx);
    }

    pub(super) fn picture_came(&mut self, of: &Of, reply: Result<Reply, String>, cx: &mut Context<Self>) {
        if !self.files.waits_for_picture(of) {
            return;
        }
        let (content, bytes) = match reply {
            Ok(Reply::Read(content)) => (Some(content), 0),
            Ok(Reply::Version(content, bytes)) => (Some(content), bytes),
            _ => (None, 0),
        };
        let source = match content {
            Some(Content::Picture(file)) => Some(Source::File(file)),
            Some(Content::Text(doc)) if !doc.more => Some(Source::Text(Art::Svg, doc)),
            _ => None,
        };
        if !self.drawn.pictures.came(of, source, bytes) {
            self.files.pictured(of);
        }
        self.settle(cx);
        cx.notify();
    }

    /// The text on the page was read again, also when it is the same: a picture beside it may be another by now.
    pub(super) fn read_pictures(&mut self, now: u64) {
        if self.files.kind() == Some(Kind::Markdown) && now >= self.drawn.again {
            self.drawn.again = now + self.drawn.pictures.read_again();
            self.drawn.wanted.clear();
        }
    }

    pub(super) fn draw(&mut self, cx: &mut Context<Self>) {
        let renewed = self.files.take_renewed();
        if !renewed.is_empty() {
            let is = |of: &Of| matches!(of, Of::Version { id, .. } if renewed.contains(id));
            self.drawn.pictures.outdate(is);
            self.drawn.wanted.clear();
        }
        let of = match (&self.place, self.files.page()) {
            (Some(place), Some(page)) => Some((place.clone(), page.clone())),
            _ => None,
        };
        if self.drawn.of != of {
            self.drawn.of = of;
            self.drawn.wanted.clear();
            self.drawn.again = 0;
            drop_images(self.drawn.pictures.clear(), cx);
        }
        match self.files.undrawn() {
            Some((kind @ (Kind::Markdown | Kind::Diagram), doc)) => self.read_text(kind, doc, cx),
            Some((Kind::Table, doc)) => self.read_table(doc, cx),
            // An SVG is drawn as the pictures are.
            _ => {}
        }
        if let (Some(doc), Some((_, Page::File(path)))) = (self.files.svg().cloned(), &self.drawn.of) {
            let of = Of::Path(path.clone());
            // It may be the same again, which is not drawn twice.
            let end = if doc.more {
                Some(Some(TOO_LARGE.to_owned()))
            } else {
                let source = Source::Text(Art::Svg, Arc::clone(&doc));
                self.drawn.pictures.came(&of, Some(source), 0);
                self.drawn.pictures.end(&of)
            };
            let end = end.filter(|_| !self.files.is_drawn());
            if let Some(why) = end {
                self.files.svg_drawn(path, &doc, why);
            }
        }
        self.make_picture(false, cx);
    }

    fn read_text(&mut self, kind: Kind, doc: Arc<Doc>, cx: &mut Context<Self>) {
        let place = self.place.clone();
        cx.spawn(async move |hub, cx| {
            let of = Arc::clone(&doc);
            let page = aside(cx.background_executor(), "text", move || read(kind, &of)).await;
            let page = page.unwrap_or_else(|| Err(CANNOT_READ.to_owned()));
            let drawn = page.clone();
            let _ = hub.update(cx, |hub, cx| {
                let Some(files) = hub.files_of(place.as_ref()) else {
                    return;
                };
                files.drawn(&doc, drawn.map(Some));
                // What it names may be another picture by now.
                hub.drawn.pictures.outdate(|_| true);
                hub.drawn.wanted.clear();
                hub.settle(cx);
                cx.notify();
            });
            // Its code is plain until then.
            let Ok(page) = page.map_err(drop) else { return };
            let of = Arc::clone(&page);
            let inks = aside(cx.background_executor(), "inks", move || of.inks()).await;
            let Some(inks) = inks else { return };
            let _ = hub.update(cx, |hub, cx| {
                if let Some(files) = hub.files_of(place.as_ref()) {
                    files.shown.text.dress(&page, inks);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn read_table(&mut self, doc: Arc<Doc>, cx: &mut Context<Self>) {
        let place = self.place.clone();
        let name = match self.files.page() {
            Some(Page::File(path)) => path.clone(),
            _ => return,
        };
        cx.spawn(async move |hub, cx| {
            let of = Arc::clone(&doc);
            let read = move || Table::read(of.whole(), separator(&name, of.whole()), of.more);
            let table = aside(cx.background_executor(), "table", read).await;
            let _ = hub.update(cx, |hub, cx| {
                if let Some(files) = hub.files_of(place.as_ref()) {
                    match table {
                        Some(table) => files.tabled(&doc, Arc::new(table)),
                        None => files.drawn(&doc, Err(CANNOT_READ.to_owned())),
                    }
                    hub.settle(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Changes what is known of the table on the page, in the frame that draws it.
    pub(in crate::ui::files) fn lay_out_table<R>(&mut self, act: impl FnOnce(&mut TableView) -> R) -> R {
        act(&mut self.files.shown.table)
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
            let job = Arc::new(job);
            let of = Arc::clone(&job);
            let made = aside(cx.background_executor(), "drawing", move || of.run()).await;
            let made = made.unwrap_or_else(|| Err(CANNOT_DRAW.to_owned()));
            let _ = hub.update(cx, |hub, cx| {
                let why = made.as_ref().err().cloned();
                let old = hub.drawn.pictures.made(&job, made);
                drop_images(old, cx);
                if let Some(files) = hub.files_of(place.as_ref()) {
                    files.pictured(&job.of);
                    if let (Some(doc), Of::Path(path)) = (job.doc(), &job.of) {
                        files.svg_drawn(path, doc, why);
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
