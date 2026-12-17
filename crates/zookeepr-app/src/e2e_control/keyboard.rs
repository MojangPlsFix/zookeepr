//! The keyboard layout of an E2E run (`ZOOKEEPR_TEST_KEYBOARD_LAYOUT`) and the `press` request: key presses by the
//! US key at their place, delivered as the layout's platform would (testing/E2E.md §2.6, E2E-34).

use gpui::{KeyDownEvent, Modifiers};

use super::*;
use crate::ui::actions;
use crate::vm::e2e_control::{Delivery, type_keystroke};

impl Driver {
    /// The keyboard of `layout`: the app matches its chords as that layout delivers them, as it does on the
    /// platform's keyboard mapper (PLAN §Keybindings, layout rule), and `press` requests type on it.
    pub(super) fn set_layout(&mut self, layout: Layout) {
        self.layout = Some(layout);
        let windows = cfg!(windows);
        let arrivals = actions::key_layout(|written| {
            layout
                .arrival(&written.unparse(OperatingSystem::Linux), windows)
                .and_then(|arrival| Keystroke::parse(arrival).ok())
                .unwrap_or(written)
        });
        let root = self.root();
        self.cx
            .update(|cx| root.update(cx, |root, cx| root.set_key_layout(arrivals, cx)));
    }

    /// `keys`: space-separated keystrokes in GPUI syntax, pressed and released in turn.
    pub(super) fn keys(&mut self, keys: &str) -> Result<Value, String> {
        let window = self.need_window()?;
        for (i, chord) in keys.split_whitespace().enumerate() {
            let keystroke = parse_keystroke(chord)?;
            // The chord before the next one is handled and drawn: focus and key contexts come from the frame.
            if i > 0 {
                self.pump();
            }
            self.dispatch_key(window, keystroke)?;
        }
        // The reply does not wait for a turn of work: the next request's turn handles what the keys started, as a
        // real event loop handles input before its queued work.
        Ok(Value::Null)
    }

    /// `type`: `text` one character at a time.
    pub(super) fn type_text(&mut self, text: &str) -> Result<Value, String> {
        let window = self.need_window()?;
        for ch in text.chars() {
            let (source, shift) = type_keystroke(ch);
            let keystroke = parse_keystroke(&source)?;
            let modifiers = Modifiers {
                shift: shift || keystroke.modifiers.shift,
                ..keystroke.modifiers
            };
            self.dispatch_key(window, Keystroke { modifiers, ..keystroke })?;
        }
        self.pump();
        Ok(Value::Null)
    }

    /// `press`: each key press of `keys` on the layout's keyboard, as the window receives it.
    pub(super) fn press(&mut self, keys: &str) -> Result<Value, String> {
        let layout = self.layout.ok_or_else(|| format!("press needs {KEYBOARD_LAYOUT}"))?;
        let window = self.need_window()?;
        for (i, delivery) in layout.press(keys, cfg!(windows))?.into_iter().enumerate() {
            if i > 0 {
                self.pump();
            }
            match delivery {
                Delivery::Key(source) => self.dispatch_key(window, parse_keystroke(&source)?)?,
                Delivery::AltGr { down, text } => {
                    let down = parse_keystroke(&down)?;
                    self.dispatch_prefer_text(window, down.clone())?;
                    self.dispatch_key(window, parse_keystroke(&text)?)?;
                    self.dispatch_release(window, down)?;
                }
            }
        }
        Ok(Value::Null)
    }

    /// A key press the platform leaves to its text input (Windows AltGr and dead keys): `prefer_character_input`.
    fn dispatch_prefer_text(&mut self, window: AnyWindowHandle, keystroke: Keystroke) -> Result<(), String> {
        self.cx
            .update_window(window, |_, window, cx| {
                window.dispatch_event(
                    PlatformInput::KeyDown(KeyDownEvent {
                        keystroke,
                        is_held: false,
                        prefer_character_input: true,
                    }),
                    cx,
                );
            })
            .map_err(|e| format!("dispatch: {e:#}"))
    }

    fn dispatch_release(&mut self, window: AnyWindowHandle, keystroke: Keystroke) -> Result<(), String> {
        self.cx
            .update_window(window, |_, window, cx| {
                window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
            })
            .map_err(|e| format!("dispatch: {e:#}"))
    }
}

fn parse_keystroke(source: &str) -> Result<Keystroke, String> {
    Keystroke::parse_with_os(source, host_os()).map_err(|e| format!("keystroke {source:?}: {e}"))
}
