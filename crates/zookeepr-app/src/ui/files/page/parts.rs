//! `+` and `−` on the changes themselves: the button at the end of the change the pointer or the keyboard is on, and the
//! keys, which take the selected lines where there are some.

use std::ops::Range;

use gpui::{
    AnyElement, App, ClickEvent, Context, InteractiveElement as _, IntoElement as _, ParentElement as _, Pixels, Point,
    Role, SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use zookeepr_proto::files::ChangeId;

use super::super::{look, tick};
use super::{FOLD_KEY, FilesPage, Measure, ui_key};
use crate::icons::Icon;
use crate::ui::files::code;
use crate::ui::icons::icon;
use crate::ui::scrollbar::Scrolled as _;
use crate::ui::tabs::tooltip;
use crate::ui::test_ids::ui_id;
use crate::ui::theme;
use crate::vm::files::doc::{Row, Side};
use crate::vm::files::state::Page;
use crate::vm::files::view::{CodeView, Hit};

const STAGE: &str = "Stage this change";
const UNSTAGE: &str = "Unstage this change";

impl FilesPage {
    /// The file of the changes he means: the one under the pointer, else the one he went to while it is in sight, else the
    /// one at the top.
    pub fn file_meant(&self, cx: &App) -> Option<String> {
        let view = self.hub.read(cx).files().view()?;
        let top = self.scroll.viewport().top();
        let under = self.pointer.and_then(|at| view.hit(f32::from(at.y - top)));
        let under = under.map(|(Hit::Header(at) | Hit::Row(at, _))| at);
        let in_sight = |at: &usize| view.seen().iter().any(|seen| seen.block == *at);
        let at = under
            .or_else(|| view.gone_to().filter(in_sight))
            .or(view.sticky().map(|(at, _)| at))?;
        Some(view.blocks.get(at)?.path().to_owned())
    }

    /// The changed file the keys are about: the one he went to while it is in sight, else the one at the top. Not the one under
    /// the pointer, which rests while the files move past it.
    pub(super) fn file_read(&self, cx: &App) -> Option<usize> {
        let files = self.hub.read(cx).files();
        let view = files.view().filter(|_| files.page() == Some(&Page::Changes))?;
        let in_sight = |at: &usize| view.seen().iter().any(|seen| seen.block == *at);
        view.gone_to()
            .filter(in_sight)
            .or(view.sticky().map(|(at, _)| at))
            .filter(|at| view.blocks[*at].id().is_some())
    }

    /// The same by its name.
    pub fn change_read(&self, cx: &App) -> Option<ChangeId> {
        let at = self.file_read(cx)?;
        self.hub.read(cx).files().changes.blocks[at].id().cloned()
    }

    /// The keys that fold the file he reads and tick it; false for any other.
    pub(super) fn file_key(&self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(at) = self.file_read(cx).filter(|_| matches!(key, FOLD_KEY | tick::KEY)) else {
            return false;
        };
        self.hub.update(cx, |hub, cx| {
            hub.act(cx, |files, now| match key {
                FOLD_KEY => files.changes.turn_fold(at),
                _ => files.tick_and_go_on(at, now),
            });
        });
        true
    }

    /// The change under the pointer.
    fn pointed(&self, view: &CodeView) -> Option<(usize, Range<usize>)> {
        let y = f32::from(self.pointer?.y - self.scroll.viewport().origin.y);
        let Some(Hit::Row(at, row)) = view.hit(y) else {
            return None;
        };
        Some((at, view.change_at(at, row)?))
    }

    pub(super) fn point(&mut self, at: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        // The change, and the line for a comment.
        let on = |page: &Self| {
            let view = page.hub.read(cx).files().view()?;
            let y = f32::from(page.pointer?.y - page.scroll.viewport().origin.y);
            Some((page.pointed(view), view.hit(y), page.side_under(view)))
        };
        let before = on(self);
        self.pointer = at;
        if on(self) != before {
            cx.notify();
        }
    }

    /// The buttons of the change under the pointer and of the one the user went to.
    pub(super) fn part_buttons(&self, view: &CodeView, m: &Measure, cx: &Context<Self>) -> Vec<AnyElement> {
        let (pointed, current) = (self.pointed(view), view.current());
        let current = current.filter(|current| Some(current) != pointed.as_ref());
        let of = |(at, rows): (usize, Range<usize>)| self.part_button(view, at, rows, m, cx);
        pointed.into_iter().chain(current).filter_map(of).collect()
    }

    fn part_button(
        &self,
        view: &CodeView,
        at: usize,
        rows: Range<usize>,
        m: &Measure,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let stage = view.takes(at)?;
        let block = &view.blocks[at];
        let seen = view.seen().into_iter().find(|seen| seen.block == at)?;
        // At its first line, or at the first one in sight below the header.
        let under = view
            .sticky()
            .filter(|(sticky, _)| *sticky == at)
            .map_or(0.0, |(_, up)| view.metrics().header + up);
        let y = seen.y + block.top(rows.start, view.metrics());
        let last = seen.y + block.top(rows.end - 1, view.metrics());
        if last < under - m.line || y > view.height() {
            return None;
        }
        // Side by side a change that only took lines out ends in the left column.
        let old = matches!(block.rows[rows.start], Row::Both(Some(_), None));
        let side = if old { Side::Old } else { Side::New };
        let right = if m.split && old { m.column } else { 0.0 };
        let (label, glyph) = if stage {
            (STAGE, Icon::Add)
        } else {
            (UNSTAGE, Icon::Remove)
        };
        let key = if stage { "+" } else { "−" };
        let id = format!("page.change:{}:{}", ui_key(&block.key), rows.start);
        let button = div()
            .id(SharedString::from(id.clone()))
            .role(Role::Button)
            .aria_label(label)
            .absolute()
            .top(px(y.max(under).min(last.max(under))))
            .right(px(right + look::PADDING))
            .w(px(look::TOOL))
            .h(px(m.line))
            .flex()
            .items_center()
            .justify_center()
            // Over the line, so it has a fill of its own.
            .bg(theme::FILL_HOVER)
            .hover(|s| s.bg(theme::FILL_SELECTED))
            .occlude()
            // A line that reaches here ends before the button.
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(-look::PADDING))
                    .w(px(look::PADDING))
                    .bg(block.line(rows.start, side).map_or(theme::BG, code::behind)),
            )
            .child(icon(glyph, look::ICON_SMALL, theme::MUTED))
            .tooltip(move |_, cx| tooltip(&format!("{label}  {key}"), cx))
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                this.hub.update(cx, |hub, cx| {
                    if !hub.means(event, cx) {
                        return;
                    }
                    hub.act(cx, |files, _| {
                        let spacing = files.ignore_spacing();
                        if let Some(taken) = files.changes.take(at, rows.clone(), spacing) {
                            files.stage_part(taken, stage);
                        }
                    });
                });
            }));
        Some(ui_id(button, id).into_any_element())
    }

    /// The selected lines, or the change the user went to; false when there is none to take.
    pub fn stage_chosen(&self, stage: bool, cx: &mut Context<Self>) -> bool {
        self.hub.update(cx, |hub, cx| {
            hub.act(cx, |files, _| {
                let chosen = files.changes.chosen(stage, files.ignore_spacing());
                let any = !chosen.is_empty();
                files.changes.deselect();
                chosen.into_iter().for_each(|taken| files.stage_part(taken, stage));
                any
            })
        })
    }
}
