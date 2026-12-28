//! What stands in the code's place: a picture, or a line that says why there is none.

use super::*;
use crate::ui::animation;

impl FilesPage {
    /// [`FilesPage::said`], where a note about a file stands: a whole sentence of git's may be longer than one line.
    pub(super) fn said_line(&self, m: &Measure, note: f32, zoom: ZoomStep, cx: &App) -> Option<AnyElement> {
        let line = div()
            .absolute()
            .top_0()
            .left(px(m.code))
            .right(px(look::PADDING))
            .min_h(px(note))
            .flex()
            .items_center()
            .text_size(px(zoom.scaled(look::SMALL_TEXT)))
            .text_color(theme::MUTED)
            .child(div().min_w_0().child(self.said(cx)?));
        Some(ui_id(line, "page.said").into_any_element())
    }

    /// The line that stands where the code would begin when there is none.
    fn said(&self, cx: &App) -> Option<String> {
        let hub = self.hub.read(cx);
        match hub.files().page()? {
            Page::File(_) => hub.picture_failed().then(|| CANNOT_SHOW.to_owned()),
            Page::Changes => hub.files().no_changes().map(|(text, _)| plain(&text).to_string()),
        }
    }

    /// The picture that stands in the code's place.
    pub(super) fn instead(&self, cx: &App) -> Option<AnyElement> {
        let hub = self.hub.read(cx);
        let files = hub.files();
        match files.page()? {
            Page::File(_) => {
                let picture = hub.picture()?;
                if hub.picture_failed() {
                    return None;
                }
                let shown = picture.map(|picture| {
                    let picture = match hub.moving_picture() {
                        Some(moving) => animation::element(moving).into_any_element(),
                        None => img(picture.clone())
                            .max_w_full()
                            .max_h_full()
                            .object_fit(ObjectFit::ScaleDown)
                            .into_any_element(),
                    };
                    ui_id(picture, "page.picture")
                });
                let frame = div()
                    .size_full()
                    .p(px(look::PADDING))
                    .flex()
                    .items_center()
                    .justify_center();
                Some(frame.children(shown).into_any_element())
            }
            Page::Changes => None,
        }
    }
}
