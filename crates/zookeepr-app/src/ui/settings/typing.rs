//! A number or a path being typed in its row (AC-CONFIG-11). Enter and leaving the field save what is right. What is wrong stays in
//! its field with the reason, also when he goes elsewhere, until it is right, `Escape`, `Reset` or the end of the page.

use super::*;
use crate::ui::press;

/// A value being typed.
pub(super) struct Editing {
    path: &'static str,
    /// The field it is typed in.
    pub(super) stop: String,
    before: String,
    pub(super) input: Entity<TextInput>,
    /// Why it was refused.
    pub(super) wrong: Option<String>,
    /// He was elsewhere meanwhile: the arrows go on from here as from any control.
    again: bool,
}

impl Editing {
    /// The change it asks for, or what is wrong with it.
    fn entered(&self, cx: &gpui::App) -> Result<Option<Act>, String> {
        entered(self.path, &self.before, self.input.read(cx).text())
    }
}

impl SettingsView {
    pub(super) fn edit(
        &mut self,
        path: &'static str,
        stop: &str,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = self.page().cell(stop).map(|cell| cell.name.clone()).unwrap_or_default();
        let input = cx.new(|cx| TextInput::new("", TextInputStyle::field(), cx).named(name).tab_stop());
        input.update(cx, |input, cx| {
            input.set_text(&text, window, cx);
            input.select_all_text(window, cx);
        });
        let handle = input.focus_handle(cx);
        window.focus(&handle, cx);
        self.editing = Some(Editing {
            path,
            stop: stop.to_owned(),
            before: text,
            input,
            wrong: None,
            again: false,
        });
    }

    /// What is typed in the control `stop`, now or before he went elsewhere.
    pub(super) fn edit_in(&self, stop: &str) -> Option<&Editing> {
        self.editing.iter().chain(&self.left).find(|edit| edit.stop == stop)
    }

    /// Why what is typed in `row` was refused.
    pub(super) fn wrong_in(&self, row: &Row) -> Option<&String> {
        let mut edits = self.editing.iter().chain(&self.left);
        edits.find(|edit| row.holds(edit.path))?.wrong.as_ref()
    }

    /// The keys at `paths` get another value than the one typed.
    pub(super) fn drop_typed(&mut self, paths: &[&str]) {
        self.editing.take_if(|edit| paths.contains(&edit.path));
        self.left.retain(|edit| !paths.contains(&edit.path));
    }

    /// Ends the typing: with Enter, or by leaving the field. The focus stays where he went.
    pub(super) fn finish_edit(&mut self, with_enter: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut edit) = self.editing.take() else { return };
        self.refused = None;
        match edit.entered(cx) {
            Ok(act) => {
                if let Some(Act::Set { path, value }) = act {
                    cx.emit(SettingsEvent::Set { path, value });
                }
                if with_enter {
                    self.focus_stop(&edit.stop, window, cx);
                }
            }
            Err(why) => {
                let why = Some(format!("{why}."));
                if with_enter {
                    self.reveal = Some(edit.path.to_owned());
                    edit.wrong = why;
                    self.editing = Some(edit);
                } else {
                    let field = edit.input.entity_id();
                    self.left.push(edit);
                    // The line moves the rows below it: not away from under the press that left the field.
                    cx.spawn(async move |this, cx| {
                        press::released(cx).await;
                        this.update(cx, |this, cx| {
                            let mut edits = this.editing.iter_mut().chain(&mut this.left);
                            if let Some(edit) = edits.find(|edit| edit.input.entity_id() == field) {
                                edit.wrong = why;
                                cx.notify();
                            }
                        })
                        .ok();
                    })
                    .detach();
                }
            }
        }
        cx.notify();
    }

    /// The change that leaving the field being typed in makes: its key and value.
    pub fn typed(&self, cx: &gpui::App) -> Option<(String, Option<Value>)> {
        match self.editing.as_ref()?.entered(cx) {
            Ok(Some(Act::Set { path, value })) => Some((path, value)),
            _ => None,
        }
    }

    /// Whether the keyboard went on from the field, whose typing ends then.
    pub(super) fn leaves_field(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let edit = self.editing.as_ref();
        let leaves = edit.is_some_and(|edit| !edit.input.focus_handle(cx).is_focused(window));
        if leaves {
            cx.defer_in(window, |this, window, cx| this.finish_edit(false, window, cx));
        }
        leaves
    }

    /// A field he left is typed in again as soon as it has the keyboard.
    pub(super) fn take_up(&mut self, window: &Window, cx: &gpui::App) {
        let mut left = self.left.iter();
        let at = left.position(|edit| edit.input.focus_handle(cx).is_focused(window));
        if let Some(at) = at.filter(|_| self.editing.is_none()) {
            let edit = self.left.remove(at);
            self.editing = Some(Editing { again: true, ..edit });
        }
    }

    /// A key while a value is typed; every one is the field's then.
    pub(super) fn typing_key(&mut self, key: &str, plain: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(edit) = &self.editing else { return false };
        match key {
            "enter" if plain => self.finish_edit(true, window, cx),
            "escape" if plain => {
                let stop = edit.stop.clone();
                self.editing = None;
                self.refused = None;
                self.focus_stop(&stop, window, cx);
            }
            "up" | "down" if plain && edit.again => {
                let to = Step::parse(key, plain).and_then(|step| self.shown.moved(&edit.stop, step));
                if let Some(to) = to.map(str::to_owned) {
                    self.focus_stop(&to, window, cx);
                }
            }
            _ => return true,
        }
        cx.stop_propagation();
        cx.notify();
        true
    }
}
