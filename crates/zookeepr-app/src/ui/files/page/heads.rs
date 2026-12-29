//! What stands between the lines of the code: the headers of the files, gaps, notes and comments.

use super::*;
use crate::vm::files::compare::Picture;
use crate::vm::files::view::Folded;

impl FilesPage {
    /// The header of file `at`, `y` below the view's top.
    pub(super) fn header(
        &self,
        view: &CodeView,
        at: usize,
        y: f32,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let block = view.blocks.get(at)?;
        let zoom = UiZoom::get(cx);
        let (title, folder, lines) = match (&block.key, &block.change) {
            (Key::Endings(_), _) => (SharedString::from("Line endings"), None, LineCount::default()),
            (key, change) => {
                let path = key.path();
                let from = change.as_ref().and_then(|change| change.old_path.as_deref());
                let folder = match from {
                    Some(from) => format!("{}  from {}", plain(tree::parent(path)), plain(from)),
                    None => plain(tree::parent(path)).to_string(),
                };
                let lines = change.as_ref().map_or(LineCount::default(), |change| LineCount {
                    added: change.added.unwrap_or(0),
                    removed: change.removed.unwrap_or(0),
                });
                (plain(tree::name(path)), Some(folder.trim().to_owned()), lines)
            }
        };
        let id = format!("page.file:{}", ui_key(&block.key));
        let stage = match &block.key {
            Key::File(id) if id.group == ChangeGroup::Staged => Some((id.path.clone(), false, "Unstage", Icon::Remove)),
            Key::File(id) if id.group == ChangeGroup::Unstaged => Some((id.path.clone(), true, "Stage", Icon::Add)),
            _ => None,
        };
        let settled = |change: &Change| change.kind != ChangeKind::Conflicted;
        let stage = stage.filter(|_| block.change.as_ref().is_none_or(settled));
        let stage = stage.map(|(path, stage, label, glyph)| {
            let id = format!("{id}.stage");
            let button = div()
                .id(SharedString::from(id.clone()))
                .role(Role::Button)
                .aria_label(label)
                .size(px(look::TOOL))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .hover(|s| s.bg(theme::FILL_SELECTED))
                .child(icon(glyph, look::ICON_SMALL, theme::MUTED))
                .tooltip(move |_, cx| tooltip(label, cx))
                .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                    let paths = vec![path.clone()];
                    this.hub.update(cx, |hub, cx| {
                        if hub.means(event, cx) {
                            hub.stage(paths, stage, cx);
                        }
                    });
                }));
            ui_id(button, id)
        });
        let svg = matches!(&block.key, Key::File(id) if Picture::of(&id.path) == Some(Picture::Svg));
        let look = (svg && self.hub.read(cx).files().turns()).then(|| {
            let code = self.hub.read(cx).files().shows_code();
            let label = if code { "Show picture" } else { "Show lines" };
            let id = format!("{id}.look");
            let button = div()
                .id(SharedString::from(id.clone()))
                .role(Role::Button)
                .aria_label(label)
                .size(px(look::TOOL))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .hover(|s| s.bg(theme::FILL_SELECTED))
                .when(code, |d| d.bg(theme::FILL_SELECTED))
                .child(icon(Icon::Code, look::ICON_SMALL, theme::MUTED))
                .tooltip(move |_, cx| tooltip(label, cx))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.turn_look(cx)));
            ui_id(button, id)
        });
        let menu = matches!(block.key, Key::File(_)).then(|| block.path().to_owned());
        let files = self.hub.read(cx).files();
        let of = match &block.key {
            Key::File(of) => Some(of.clone()),
            _ => None,
        };
        let seen = of.as_ref().is_some_and(|of| view.is_seen(of));
        let page = cx.entity();
        let ticked = of.as_ref().and_then(|of| {
            tick::tick_box(files, of, &id, window, move |of, _, cx| {
                page.update(cx, |page, cx| {
                    page.hub
                        .update(cx, |hub, cx| hub.act(cx, |files, now| files.turn_tick(of, now)));
                });
            })
        });
        let folded = block.folded;
        let why = folded.and_then(Folded::told).map(|why| {
            let why = div().flex_none().text_color(theme::MUTED).child(why);
            ui_id(why.font(ui_font(400)), format!("{id}.folded"))
        });
        // Out of sight with its lines.
        let waits = folded.is_some() && files.comments.files().contains(block.path());
        // The file's name and all beside it folds and opens it.
        let fold = |part: &str| {
            let id = SharedString::from(format!("{id}.{part}"));
            let part = div().id(id).h_full().flex().items_center();
            match of.clone() {
                Some(of) => part.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.hub
                        .update(cx, |hub, cx| hub.act(cx, |files, _| files.turn_fold(&of)));
                })),
                None => part,
            }
        };
        let label = if folded.is_some() { "Unfold  F" } else { "Fold  F" };
        let turn = of.is_some().then(|| {
            let turn = fold("fold")
                .role(Role::Button)
                .aria_label(label.trim_end_matches("  F"))
                .aria_expanded(folded.is_none())
                .flex_none()
                .child(chevron(folded.is_none()))
                .tooltip(move |_, cx| tooltip(label, cx));
            ui_id(turn, format!("{id}.fold"))
        });
        let named = fold("name")
            .flex_1()
            .min_w_0()
            .gap(px(look::CODE_PADDING))
            .children(block.change.as_ref().map(|change| letter(change.kind)))
            .child(div().flex_none().child(title))
            .children(folder.map(|folder| name(folder.into()).font(ui_font(400)).text_color(theme::MUTED)))
            .children(why);
        let header = div()
            .id(SharedString::from(id.clone()))
            .role(Role::Heading)
            .aria_label(plain(block.path()))
            .absolute()
            .top(px(y))
            .left_0()
            .w_full()
            .h(px(view.metrics().header))
            .flex()
            .items_center()
            .gap(px(look::CODE_PADDING))
            .px(px(look::PADDING))
            .bg(theme::FILL_HOVER)
            .font(ui_font(TITLE_WEIGHT))
            .text_size(px(zoom.scaled(look::ROW_TEXT)))
            .text_color(if seen { theme::MUTED } else { theme::FG_STRONG })
            .occlude()
            .children(turn)
            .children(ticked)
            .child(named)
            .children(waits.then(comment_mark))
            .children(counts(lines, zoom))
            .children(look)
            .children(stage)
            .hairlines(theme::Sides::BOTTOM, theme::LINE, window)
            .when_some(menu, |d, path| {
                d.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                        let path = path.clone();
                        this.hub.update(cx, |_, cx| cx.emit(HubEvent::Menu(path)));
                    }),
                )
            });
        Some(ui_id(header, id).into_any_element())
    }

    /// The lines about the code that are in sight: gaps, which open, and notes.
    pub(super) fn notes(&self, view: &CodeView, m: &Measure, window: &Window, cx: &Context<Self>) -> Vec<AnyElement> {
        let files = self.hub.read(cx).files();
        let zoom = UiZoom::get(cx);
        let mut notes = Vec::new();
        for seen in view.seen() {
            let block = &view.blocks[seen.block];
            for row in seen.rows.clone() {
                let y = seen.y + block.top(row, view.metrics());
                let line = |text: SharedString| {
                    div()
                        .absolute()
                        .top(px(y))
                        .left(px(m.code))
                        .right_0()
                        .h(px(view.metrics().note))
                        .flex()
                        .items_center()
                        .gap(px(look::CODE_PADDING))
                        .text_size(px(zoom.scaled(look::SMALL_TEXT)))
                        .text_color(theme::MUTED)
                        .child(text)
                };
                match block.rows[row] {
                    Row::Gap(gap) => {
                        let lines = block.doc.as_ref().and_then(|doc| doc.gaps.get(gap as usize)?.lines);
                        let text = match lines {
                            Some(1) => "⋯  1 unchanged line".to_owned(),
                            Some(lines) => format!("⋯  {lines} unchanged lines"),
                            None => "⋯  Unchanged lines".to_owned(),
                        };
                        let id = format!("page.gap:{}:{gap}", ui_key(&block.key));
                        let at = seen.block;
                        let gap = line(text.clone().into())
                            .id(SharedString::from(id.clone()))
                            .role(Role::Button)
                            .aria_label(text)
                            .hover(|s| s.text_color(theme::FG_STRONG))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.hub.update(cx, |hub, cx| hub.act(cx, |files, _| files.widen(at)));
                            }));
                        notes.push(ui_id(gap, id).into_any_element());
                    }
                    Row::Note(note) => {
                        let text = block.notes.get(note as usize).cloned().unwrap_or_default();
                        let id = format!("page.note:{}:{note}", ui_key(&block.key));
                        notes.push(ui_id(line(text.into()), id).into_any_element());
                    }
                    Row::Remark(of) => {
                        let remark = &block.remarks[of as usize];
                        notes.extend(self.comment(files, remark, y, m, window, cx));
                    }
                    Row::Pictures => {
                        let width = if m.split { 2.0 * m.column } else { m.column };
                        notes.push(self.compared(block, y, width, view.metrics().note, cx));
                    }
                    Row::Line(_) | Row::Both(..) => {}
                }
            }
        }
        // The open box has the keyboard, wherever its row is: one that is not drawn would lose what he types.
        if let Some(open) = files.comments.open()
            && let Some((at, row)) = view.find_remark(&crate::vm::files::comments::Item::Writing(open.id))
            && !view
                .seen()
                .iter()
                .any(|seen| seen.block == at && seen.rows.contains(&row))
            && let Row::Remark(of) = view.blocks[at].rows[row]
        {
            let remark = &view.blocks[at].remarks[of as usize];
            notes.extend(self.comment(files, remark, view.row_top(at, row), m, window, cx));
        }
        notes
    }
}
