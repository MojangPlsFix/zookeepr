//! One block after the other: where its text, its boxes and its pictures go.

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    Bounds, Font, Hsla, Pixels, Rgba, SharedString, StrikethroughStyle, TextRun, UnderlineStyle, Window, point, px,
    size,
};

use super::line::{Line, shift};
use super::scene::{Boxed, Laid, Placed, Scene, Wide};
use super::{Look, Shown, look};
use crate::icons::Icon;
use crate::ui::fonts::{mono_text_font, tabular_font, ui_font};
use crate::ui::theme::{self, Color};
use crate::vm::drawn::Drawn;
use crate::vm::markdown::table::widths;
use crate::vm::markdown::view::{Measure, Room, View};
use crate::vm::markdown::{Alert, Align, Block, Frame, Inks, Kind, Length, Marker, Page, Picture, Style};
use crate::vm::syntax::Ink;

const REGULAR: u16 = 400;
const MEDIUM: u16 = 500;
const BOLD: u16 = 600;

/// How the plain text of a block is written.
#[derive(Clone, Copy)]
struct Base {
    size: f32,
    line: f32,
    weight: u16,
    color: Color,
}

/// Where a part of a block goes.
#[derive(Clone, Copy)]
struct Place {
    x: f32,
    y: f32,
    width: f32,
    align: Align,
}

pub(super) struct Shaper<'a> {
    page: Arc<Page>,
    inks: Arc<Inks>,
    look: &'a Look<'a>,
    /// The width of the text and where it begins.
    width: f32,
    x: f32,
    tables: &'a mut HashMap<u32, Rc<[f32]>>,
    left: HashMap<usize, f32>,
    window: &'a Window,
    laid: HashMap<usize, Rc<Laid>>,
    wanted: Vec<(Arc<str>, f32)>,
    ready: usize,
}

pub(super) fn alert_color(alert: Alert, ink: fn(Ink) -> Color) -> Color {
    // The colours code has, of which each is one of the page's few.
    ink(match alert {
        Alert::Note => Ink::Type,
        Alert::Tip => Ink::Text,
        Alert::Important => Ink::Keyword,
        Alert::Warning => Ink::Constant,
        Alert::Caution => return theme::ERROR.color,
    })
}

fn rect(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
    Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
}

impl<'a> Shaper<'a> {
    pub(super) fn new(
        page: &Arc<Page>,
        view: &View,
        room: Room,
        look: &'a Look<'a>,
        tables: &'a mut HashMap<u32, Rc<[f32]>>,
        window: &'a Window,
    ) -> Shaper<'a> {
        let scale = look.sizes.scale;
        let margin = (look::MARGIN * scale).min(room.width / 16.0);
        let width = (look::WIDTH * scale).min(room.width - 2.0 * margin).max(1.0);
        Shaper {
            page: Arc::clone(page),
            inks: Arc::clone(view.inks()),
            look,
            width,
            x: ((room.width - width) / 2.0).floor(),
            tables,
            left: view.all_left().collect(),
            window,
            laid: HashMap::new(),
            wanted: Vec::new(),
            ready: 0,
        }
    }

    /// The scene of the blocks `seen`, which were measured.
    pub(super) fn scene(mut self, seen: Vec<(usize, f32)>) -> Scene {
        let links = |at: &usize| {
            let spans = self.page.blocks[*at].spans.iter();
            spans
                .filter_map(|span| Some((span.range.clone(), span.link?)))
                .collect()
        };
        Scene {
            links: seen.iter().map(|(at, _)| links(at)).collect(),
            blocks: seen
                .into_iter()
                .filter_map(|(at, y)| Some((at, y, self.laid.remove(&at)?)))
                .collect(),
            x: self.x,
            wanted: self.wanted,
            ready: self.ready,
        }
    }

    fn px(&self, length: f32) -> f32 {
        length * self.look.sizes.scale
    }

    fn base(&self, block: &Block) -> Base {
        let (size, line, weight, color) = match block.kind {
            Kind::Heading(level) => {
                let size = look::HEADINGS[usize::from(level.clamp(1, 6)) - 1];
                let color = if level == 6 { theme::MUTED } else { theme::FG_STRONG };
                (size, (size * 1.35).round().max(look::LINE), BOLD, color)
            }
            Kind::Alert(alert) => (look::TEXT, look::LINE, BOLD, alert_color(alert, self.look.ink)),
            Kind::Row { head: true, .. } => (look::TEXT, look::LINE, BOLD, theme::FG_STRONG),
            _ => (look::TEXT, look::LINE, REGULAR, theme::FG),
        };
        Base {
            size: self.px(size),
            line: self.px(line),
            weight,
            color,
        }
    }

    /// The space above block `at`.
    fn gap(&self, at: usize) -> f32 {
        let block = &self.page.blocks[at];
        let Some(before) = at.checked_sub(1).map(|before| &self.page.blocks[before]) else {
            return self.px(look::TOP);
        };
        let list = |block: &Block| {
            block
                .within
                .iter()
                .find(|frame| matches!(frame, Frame::Item(_)))
                .copied()
        };
        self.px(match (before.kind, block.kind) {
            _ if block.joined => 0.0,
            _ if block.close_to(before) => look::GAP_TIGHT,
            (Kind::Alert(_), _) => look::GAP_TIGHT,
            (Kind::Rule, _) | (_, Kind::Rule | Kind::Notes) => look::GAP_HEADING,
            (Kind::Heading(_), _) => look::GAP_BELOW,
            (_, Kind::Heading(1 | 2)) => look::GAP_HEADING,
            (_, Kind::Heading(_)) => look::GAP + look::GAP / 2.0,
            _ if list(block).is_some() && list(block) == list(before) => look::GAP_BELOW,
            _ => look::GAP,
        })
    }

    // Text.

    fn run(&self, len: usize, base: &Base, style: Style, link: Option<u32>) -> TextRun {
        let weight = match style {
            Style { bold: true, .. } => BOLD,
            // Geist has no italic: Linux would show it upright and Windows bend it.
            Style { italic: true, .. } => base.weight.max(MEDIUM),
            _ => base.weight,
        };
        let font: Font = if style.code || style.key {
            mono_text_font(style.italic)
        } else {
            ui_font(weight)
        };
        let color = match style {
            Style { strike: true, .. } => theme::MUTED,
            Style { bold: true, .. } | Style { italic: true, .. } | Style { code: true, .. } => theme::FG_STRONG,
            _ if link.is_some() => theme::FG_STRONG,
            _ => base.color,
        };
        let hovered = link.is_some() && link == self.look.hovered;
        let line = |color: Color| UnderlineStyle {
            thickness: px(1.0),
            color: Some(Hsla::from(color)),
            wavy: false,
        };
        TextRun {
            len,
            font,
            color: Hsla::from(color),
            background_color: None,
            underline: link.map(|_| line(if hovered { theme::FG_STRONG } else { theme::FAINT })),
            strikethrough: style.strike.then(|| StrikethroughStyle {
                thickness: px(1.0),
                color: Some(Hsla::from(theme::MUTED)),
            }),
        }
    }

    /// The runs of the bytes `range` of `block`.
    fn runs(&self, block: &Block, range: &Range<usize>, base: &Base) -> Vec<TextRun> {
        let mut runs = Vec::new();
        let mut at = range.start;
        let first = block
            .spans
            .partition_point(|span| span.range.end as usize <= range.start);
        for span in &block.spans[first..] {
            let from = (span.range.start as usize).max(at);
            let to = (span.range.end as usize).min(range.end);
            if from >= range.end {
                break;
            }
            if from > at {
                runs.push(self.run(from - at, base, Style::default(), None));
            }
            runs.push(self.run(to - from, base, span.style, span.link));
            at = to;
        }
        if at < range.end {
            runs.push(self.run(range.end - at, base, Style::default(), None));
        }
        runs
    }

    /// Lays out the bytes `range` of `block` and says how high they are.
    fn text(&self, laid: &mut Laid, block: &Block, range: Range<usize>, base: &Base, place: Place) -> f32 {
        let runs = self.runs(block, &range, base);
        let text = SharedString::from(block.text[range.clone()].to_owned());
        let shaped = self
            .window
            .text_system()
            .shape_text(text, px(base.size), &runs, Some(px(place.width)), None);
        let (mut start, mut y) = (range.start, place.y);
        for shaped in shaped.unwrap_or_default() {
            let line = Line {
                start,
                len: shaped.len(),
                x: place.x,
                y,
                width: place.width,
                align: place.align,
                row: base.line,
                shaped,
                drawn: None,
                foreign: false,
            };
            start += line.len + 1;
            y += line.height();
            laid.lines.push(line);
        }
        y - place.y
    }

    /// The boxes behind code and keys in the text of `block`.
    fn grounds(&self, laid: &mut Laid, block: &Block) {
        let code = |style: &Style| style.code || style.key;
        for span in block.spans.iter().filter(|span| code(&span.style)) {
            let range = span.range.start as usize..span.range.end as usize;
            for line in &laid.lines {
                for of in line.boxes(&range) {
                    let room = f32::from(of.size.height);
                    let inset = (room * 0.09).round();
                    let around = self.px(3.0);
                    laid.boxes.push(Boxed {
                        bounds: rect(
                            f32::from(of.left()) - around,
                            f32::from(of.top()) + inset,
                            f32::from(of.size.width) + 2.0 * around,
                            room - 2.0 * inset,
                        ),
                        fill: Some(theme::FILL_SELECTED.into()),
                        line: span.style.key.then(|| Rgba::from(theme::LINE_STRONG)),
                        round: theme::RADIUS_MAX,
                        inside: true,
                    });
                }
            }
        }
    }

    // Pictures.

    /// The size `picture` is drawn in, of its own `size`, where it has `room`.
    fn picture_size(&self, picture: &Picture, (width, height): (f32, f32), room: f32) -> (f32, f32) {
        let length = |of: Option<Length>| match of? {
            Length::Px(px) => Some(self.px(px as f32)),
            Length::Percent(part) => Some(room * part.min(100) as f32 / 100.0),
        };
        let shape = height / width.max(1.0);
        let (wide, high) = match (length(picture.width), length(picture.height)) {
            (Some(wide), Some(high)) if !matches!(picture.height, Some(Length::Percent(_))) => (wide, high),
            (Some(wide), _) => (wide, wide * shape),
            (None, Some(high)) if !matches!(picture.height, Some(Length::Percent(_))) => (high / shape, high),
            _ => (self.px(width), self.px(height)),
        };
        let part = (room / wide.max(1.0)).min(1.0);
        ((wide * part).max(1.0), (high * part).max(1.0))
    }

    /// Lays out `pictures` beside each other, in more rows where they do not fit, and says how high they are.
    fn pictures(&mut self, laid: &mut Laid, pictures: &[(u32, Picture)], base: &Base, place: Place) -> f32 {
        let gap = self.px(look::PICTURE_GAP);
        let mut row: Vec<(f32, f32, &Picture, Option<Shown>)> = Vec::new();
        let mut y = place.y;
        let mut wide = 0.0;
        for (_, picture) in pictures {
            let shown = (self.look.picture)(picture);
            let around = match shown {
                Shown::Ready { ground: true, .. } => 2.0 * self.px(look::GROUND),
                _ => 0.0,
            };
            let (width, height) = match &shown {
                Shown::Ready { size, .. } => self.picture_size(picture, *size, place.width - around),
                // The room it will take, where the text says so.
                Shown::Waiting if picture.width.is_some() && picture.height.is_some() => {
                    self.picture_size(picture, (1.0, 1.0), place.width)
                }
                Shown::Waiting => (place.width.min(base.line), base.line),
                Shown::Missing => (place.width, base.line),
            };
            if !matches!(shown, Shown::Missing) {
                self.wanted.push((Arc::clone(&picture.src), width));
            }
            let (width, height) = (width + around, height + around);
            if !row.is_empty() && wide + gap + width > place.width {
                y += self.row(laid, &mut row, base, Place { y, ..place }) + gap;
                wide = 0.0;
            }
            wide += width + if row.is_empty() { 0.0 } else { gap };
            row.push((width, height, picture, Some(shown)));
        }
        y + self.row(laid, &mut row, base, Place { y, ..place }) - place.y
    }

    /// Puts a row of pictures at `place`, their lower edges in line.
    fn row(
        &mut self,
        laid: &mut Laid,
        row: &mut Vec<(f32, f32, &Picture, Option<Shown>)>,
        base: &Base,
        place: Place,
    ) -> f32 {
        let gap = self.px(look::PICTURE_GAP);
        let wide = row.iter().map(|(width, ..)| width + gap).sum::<f32>() - gap;
        let high = row.iter().map(|(_, height, ..)| *height).fold(0.0, f32::max);
        let mut x = place.x + shift(place.align, wide, place.width);
        for (width, height, picture, shown) in row.drain(..) {
            let bounds = rect(x, place.y + high - height, width, height);
            match shown {
                Some(Shown::Ready { image, ground, .. }) => {
                    self.ready += 1;
                    let inset = px(if ground { self.px(look::GROUND) } else { 0.0 });
                    laid.pictures.push(Placed {
                        bounds: bounds.extend(gpui::Edges::all(-inset)),
                        image,
                        ground: ground.then_some(bounds),
                        link: picture.link,
                        alt: Arc::clone(&picture.alt),
                    });
                }
                Some(Shown::Missing) => {
                    let name = if picture.alt.is_empty() {
                        &picture.src
                    } else {
                        &picture.alt
                    };
                    let color = Color::to_u32(theme::MUTED);
                    let run = self.run(
                        name.len(),
                        &Base {
                            color: Color::hex(color),
                            ..*base
                        },
                        Style::default(),
                        None,
                    );
                    let text = SharedString::from(name.replace('\n', " "));
                    let shaped =
                        self.window
                            .text_system()
                            .shape_text(text, px(base.size), &[run], Some(px(width)), Some(1));
                    laid.lines
                        .extend(shaped.unwrap_or_default().into_iter().map(|shaped| Line {
                            start: 0,
                            len: 0,
                            x,
                            y: place.y + high - height,
                            width,
                            align: place.align,
                            row: base.line,
                            shaped,
                            drawn: None,
                            foreign: true,
                        }));
                }
                _ => {}
            }
            x += width + gap;
        }
        high
    }

    /// Text and pictures of the bytes `range` of `block`, one below the other.
    fn flow(&mut self, laid: &mut Laid, block: &Block, range: Range<usize>, base: &Base, place: Place) -> f32 {
        let pictures = &block.pictures;
        let mut next = pictures.partition_point(|(before, _)| (*before as usize) < range.start);
        let (mut at, mut y) = (range.start, place.y);
        let mut any = false;
        loop {
            let picture = pictures.get(next).filter(|(before, _)| *before as usize <= range.end);
            let to = picture.map_or(range.end, |(before, _)| *before as usize);
            let text = &block.text[at..to];
            // A line break beside a picture is none more.
            let from = at + (text.len() - text.trim_start().len());
            let end = from + block.text[from..to.max(from)].trim_end().len();
            if end > from || (picture.is_none() && !any) {
                y += self.text(laid, block, from..end, base, Place { y, ..place });
                any = true;
            }
            if picture.is_none() {
                return y - place.y;
            }
            if any {
                y += self.px(look::PICTURE_GAP) / 2.0;
            }
            let mut last = next + 1;
            // Those with nothing but spaces between them are beside each other.
            while let Some((before, _)) = pictures.get(last).filter(|(before, _)| *before as usize <= range.end)
                && block.text[to..*before as usize].trim_matches(' ').is_empty()
            {
                last += 1;
            }
            y += self.pictures(laid, &pictures[next..last], base, Place { y, ..place });
            at = pictures[last - 1].0 as usize;
            next = last;
            any = true;
            if block.text[at..range.end].trim().is_empty()
                && pictures.get(next).is_none_or(|(at, _)| *at as usize > range.end)
            {
                return y - place.y;
            }
            y += self.px(look::PICTURE_GAP) / 2.0;
        }
    }

    // Blocks.

    fn code(&mut self, laid: &mut Laid, at: usize, block: &Block, place: Place) -> f32 {
        let sizes = self.look.sizes;
        let (from, last, code) = match block.kind {
            Kind::Code { code, from, last } => (from, last, Some(code as usize)),
            Kind::Meta { from, last } => (from, last, None),
            _ => return 0.0,
        };
        let around = self.px(look::CODE);
        let inks = code.and_then(|code| self.inks.get(code));
        let font = mono_text_font(false);
        let mut y = place.y + if from == 0 { around } else { 0.0 };
        let mut start = 0;
        for (number, text) in (from as usize..).zip(block.text.split('\n')) {
            let drawn = Drawn::of(text);
            let run = |len: usize, color: Color| TextRun {
                len,
                font: font.clone(),
                color: Hsla::from(color),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let plain = if code.is_some() { theme::FG } else { theme::MUTED };
            let mut runs = Vec::new();
            let mut done = 0;
            for (range, ink) in inks.and_then(|lines| lines.get(number)).into_iter().flatten() {
                let (from, to) = (drawn.place(range.start as usize), drawn.place(range.end as usize));
                if from < done || to <= from {
                    continue;
                }
                runs.push(run(from - done, plain));
                runs.push(run(to - from, (self.look.ink)(*ink)));
                done = to;
            }
            runs.push(run(drawn.text.len() - done, plain));
            let shaped = self.window.text_system().shape_text(
                SharedString::from(drawn.text.clone()),
                px(sizes.code),
                &runs,
                None,
                None,
            );
            if let Some(shaped) = shaped.unwrap_or_default().into_iter().next() {
                laid.lines.push(Line {
                    start,
                    len: text.len(),
                    x: place.x + around,
                    y,
                    width: place.width - 2.0 * around,
                    align: Align::Left,
                    row: sizes.code_line,
                    shaped,
                    drawn: Some(drawn),
                    foreign: false,
                });
            }
            start += text.len() + 1;
            y += sizes.code_line;
        }
        y += if last { around } else { 0.0 };
        laid.boxes.push(Boxed {
            bounds: rect(place.x, place.y, place.width, y - place.y),
            fill: Some(theme::FILL_HOVER.into()),
            line: None,
            round: 0.0,
            inside: false,
        });
        if let Some(code) = code.and_then(|code| self.page.codes.get(code)) {
            let whole = code.columns as f32 * sizes.advance;
            self.widen(
                laid,
                code.blocks.start as usize,
                place.x + around,
                place.width - 2.0 * around,
                whole,
            );
        } else {
            let whole = block.text.split('\n').map(crate::vm::drawn::columns).max().unwrap_or(0);
            self.widen(
                laid,
                at,
                place.x + around,
                place.width - 2.0 * around,
                whole as f32 * sizes.advance,
            );
        }
        y - place.y
    }

    /// Lets what begins with block `first` be scrolled to the side when it is `whole` px wide and has less room.
    fn widen(&self, laid: &mut Laid, first: usize, from: f32, room: f32, whole: f32) {
        let most = whole - room;
        if most > 1.0 {
            laid.wide = Some(Wide {
                first,
                from,
                to: from + room,
                most,
                left: self.left.get(&first).copied().unwrap_or(0.0).min(most),
            });
        }
    }

    /// How wide the columns of table `table` are in `room`.
    fn columns(&mut self, table: u32, room: f32) -> Rc<[f32]> {
        if let Some(known) = self.tables.get(&table) {
            return Rc::clone(known);
        }
        let page = Arc::clone(&self.page);
        let around = 2.0 * self.px(look::CELL_X);
        let (mut natural, mut least) = (Vec::new(), Vec::new());
        for column in &page.tables[table as usize].columns {
            let (mut whole, mut word) = (0.0f32, 0.0f32);
            for (at, cell) in &column.cells {
                let block = &page.blocks[*at as usize];
                let Some(cell) = block.cells.get(*cell as usize) else {
                    continue;
                };
                let range = cell.start as usize..cell.end as usize;
                let base = self.base(block);
                let runs = self.runs(block, &range, &base);
                let text = SharedString::from(block.text[range.clone()].to_owned());
                let system = self.window.text_system();
                let lines = system
                    .shape_text(text, px(base.size), &runs, None, None)
                    .unwrap_or_default();
                for line in &lines {
                    let layout = &line.unwrapped_layout;
                    whole = whole.max(f32::from(layout.width));
                    let mut from = 0;
                    for part in line.text.split(' ') {
                        let to = from + part.len();
                        let width = layout.x_for_index(to) - layout.x_for_index(from);
                        word = word.max(f32::from(width));
                        from = to + 1;
                    }
                }
                for (before, picture) in &block.pictures {
                    if (cell.start..=cell.end).contains(before)
                        && let Shown::Ready { size, .. } = (self.look.picture)(picture)
                    {
                        let (wide, _) = self.picture_size(picture, size, f32::MAX);
                        whole = whole.max(wide);
                        word = word.max(wide.min(self.px(look::WIDTH) / 8.0));
                    }
                }
            }
            // Rounded up, or its last word would not fit.
            natural.push(whole.ceil() + around + 1.0);
            // An address or a sum may be cut; a word is not.
            least.push(word.min(self.px(look::WIDTH) / 4.0).ceil() + around + 1.0);
        }
        let widths: Rc<[f32]> = widths(&natural, &least, room).into();
        self.tables.insert(table, Rc::clone(&widths));
        widths
    }

    fn table_row(&mut self, laid: &mut Laid, block: &Block, base: &Base, place: Place) -> f32 {
        let Kind::Row { table, head, last } = block.kind else {
            return 0.0;
        };
        let widths = self.columns(table, place.width);
        let (around, above) = (self.px(look::CELL_X), self.px(look::CELL_Y));
        let page = Arc::clone(&self.page);
        let table = &page.tables[table as usize];
        let (mut x, mut high) = (place.x, base.line);
        for (at, cell) in block.cells.iter().enumerate() {
            let width = widths.get(at).copied().unwrap_or(0.0);
            let place = Place {
                x: x + around,
                y: place.y + above,
                width: (width - 2.0 * around).max(1.0),
                align: table.columns.get(at).map_or(Align::Left, |column| column.align),
            };
            if cell.start < cell.end || block.pictures.iter().any(|(before, _)| *before == cell.start) {
                let height = self.flow(laid, block, cell.start as usize..cell.end as usize, base, place);
                high = high.max(height);
            }
            x += width;
        }
        let height = high + 2.0 * above;
        let line = crate::vm::metrics::hairline(self.window.scale_factor());
        let whole: f32 = widths.iter().sum();
        if !last {
            laid.boxes.push(Boxed {
                bounds: rect(place.x, place.y + height - line, whole.min(place.width), line),
                fill: Some(if head { theme::LINE_STRONG } else { theme::LINE }.into()),
                line: None,
                round: 0.0,
                inside: false,
            });
        }
        self.widen(laid, table.first as usize, place.x, place.width, whole);
        height
    }

    fn marker(&self, laid: &mut Laid, marker: Marker, base: &Base, x: f32, y: f32) {
        let text = match marker {
            Marker::Bullet(deep) => if deep % 2 == 0 { "•" } else { "◦" }.to_owned(),
            Marker::Number(number) => format!("{number}."),
            Marker::Task(done) => {
                let side = self.px(look::TASK).round();
                let at = rect(
                    x - self.px(look::ITEM) + self.px(2.0),
                    y + (base.line - side) / 2.0,
                    side,
                    side,
                );
                laid.boxes.push(Boxed {
                    bounds: at,
                    fill: done.then(|| Rgba::from(theme::FILL_SELECTED)),
                    line: Some(if done { theme::MUTED } else { theme::FAINT }.into()),
                    round: theme::RADIUS_MAX,
                    inside: false,
                });
                if done {
                    let mark = at.extend(gpui::Edges::all(px(-self.px(2.0))));
                    laid.icons
                        .push((mark, Icon::Check.path().into(), theme::FG_STRONG.into()));
                }
                return;
            }
        };
        let run = TextRun {
            len: text.len(),
            font: tabular_font(REGULAR),
            color: Hsla::from(theme::MUTED),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let system = self.window.text_system();
        let shaped = system.shape_text(text.into(), px(self.px(look::TEXT)), &[run], None, None);
        // A number ends where a bullet would, however long it is.
        let room = self.px(look::ITEM) - self.px(8.0);
        laid.marks
            .extend(shaped.unwrap_or_default().into_iter().map(|shaped| Line {
                start: 0,
                len: 0,
                x: x - self.px(8.0) - room.max(f32::from(shaped.unwrapped_layout.width)),
                y,
                width: room.max(f32::from(shaped.unwrapped_layout.width)),
                align: Align::Right,
                row: base.line,
                shaped,
                drawn: None,
                foreign: true,
            }));
    }

    fn lay_out(&mut self, at: usize) -> Laid {
        let page = Arc::clone(&self.page);
        let block = &page.blocks[at];
        let before = at.checked_sub(1).map(|before| &page.blocks[before]);
        let mut laid = Laid::default();
        let gap = self.gap(at);
        let base = self.base(block);
        let mut x = 0.0;
        let mut bars = Vec::new();
        for frame in &*block.within {
            match frame {
                Frame::Quote(_, alert) => {
                    let color = alert.map_or(theme::LINE_STRONG, |alert| alert_color(alert, self.look.ink));
                    let goes_on = before.is_some_and(|before| before.within.contains(frame));
                    bars.push((x, if goes_on { 0.0 } else { gap }, color));
                    x += self.px(look::QUOTE);
                }
                Frame::Item(_) => x += self.px(look::ITEM),
            }
        }
        let place = Place {
            x,
            y: gap,
            // However deep it stands, some words fit beside each other.
            width: (self.width - x).max(self.px(look::WIDTH) / 6.0),
            align: block.align,
        };
        if let Some(marker) = block.marker {
            let code = matches!(block.kind, Kind::Code { .. });
            let down = if code { self.px(look::CODE) } else { 0.0 };
            self.marker(&mut laid, marker, &base, x, gap + down);
        }
        let height = match block.kind {
            Kind::Code { .. } | Kind::Meta { .. } => self.code(&mut laid, at, block, place),
            Kind::Row { .. } => self.table_row(&mut laid, block, &base, place),
            Kind::Rule | Kind::Notes => {
                let line = crate::vm::metrics::hairline(self.window.scale_factor());
                laid.boxes.push(Boxed {
                    bounds: rect(x, gap, place.width, line),
                    fill: Some(theme::LINE_STRONG.into()),
                    line: None,
                    round: 0.0,
                    inside: false,
                });
                line
            }
            Kind::Text | Kind::Heading(_) | Kind::Alert(_) => {
                self.flow(&mut laid, block, 0..block.text.len(), &base, place)
            }
        };
        self.grounds(&mut laid, block);
        let end = gap + height;
        laid.boxes.extend(bars.into_iter().map(|(x, from, color)| Boxed {
            bounds: rect(x, from, self.px(look::BAR), end - from),
            fill: Some(color.into()),
            line: None,
            round: 0.0,
            inside: false,
        }));
        let last = at + 1 == page.blocks.len();
        laid.height = end + if last { self.px(look::BOTTOM) } else { 0.0 };
        laid
    }
}

impl Measure for Shaper<'_> {
    fn measure(&mut self, at: usize) -> f32 {
        if let Some(laid) = self.laid.get(&at) {
            return laid.height;
        }
        let laid = self.lay_out(at);
        let height = laid.height;
        self.laid.insert(at, Rc::new(laid));
        height
    }

    fn guess(&self, at: usize) -> f32 {
        let block = &self.page.blocks[at];
        let base = self.base(block);
        // Geist's letters are about half as wide as they are high.
        let rows = |chars: usize, width: f32| (chars as f32 * base.size * 0.52 / width.max(1.0)).ceil().max(1.0);
        let height = match block.kind {
            Kind::Code { from, last, .. } | Kind::Meta { from, last } => {
                let around = (u8::from(from == 0) + u8::from(last)) as f32 * self.px(look::CODE);
                block.text.split('\n').count() as f32 * self.look.sizes.code_line + around
            }
            Kind::Row { .. } => {
                let width = self.width / block.cells.len().max(1) as f32 - 2.0 * self.px(look::CELL_X);
                let longest = block.cells.iter().map(|cell| cell.len()).max().unwrap_or(0);
                rows(longest, width) * base.line + 2.0 * self.px(look::CELL_Y)
            }
            Kind::Rule | Kind::Notes => 1.0,
            _ => rows(block.text.len(), self.width) * base.line,
        };
        let last = at + 1 == self.page.blocks.len();
        self.gap(at) + height + if last { self.px(look::BOTTOM) } else { 0.0 }
    }
}
