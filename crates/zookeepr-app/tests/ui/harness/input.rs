//! Scripted input (TEST-PLAN §3.4): keystrokes in GPUI syntax and mouse events on elements ([`Driver::aim`]), dispatched
//! through the window so the root dispatcher sees them as in production. Each call runs until parked. Every key is
//! pressed and released, as a keyboard does: win32-input mode (ConPTY) reads an unreleased press followed by a
//! press of the same key as more than one keystroke.

use gpui::{
    KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    NavigationDirection, OperatingSystem, PlatformInput, Point, ScrollDelta, ScrollEvent, px,
};

use super::{ids::Rect, render::Driver};

fn host_os() -> OperatingSystem {
    if cfg!(windows) {
        OperatingSystem::Windows
    } else if cfg!(target_os = "macos") {
        OperatingSystem::Mac
    } else {
        OperatingSystem::Linux
    }
}

impl Driver {
    /// `keys("ctrl-shift-p")`, or several space-separated keystrokes (`"ctrl-k down enter"`): each once what the one before
    /// moved has come to rest. What [`Driver::type_text`] types comes at once, while that still moves.
    pub fn keys(&mut self, chords: &str) -> &mut Self {
        for chord in chords.split_whitespace() {
            let keystroke =
                Keystroke::parse_with_os(chord, host_os()).unwrap_or_else(|e| panic!("keystroke {chord:?}: {e}"));
            self.rest();
            self.press(keystroke, chord);
            self.cx.run_until_parked();
        }
        self
    }

    /// Presses and releases `keystroke`; the release comes once the press is handled, as a keyboard's does.
    fn press(&mut self, keystroke: Keystroke, what: &str) {
        self.cx
            .update_window(self.window, |_, window, cx| {
                window.dispatch_keystroke(keystroke.clone(), cx)
            })
            .unwrap_or_else(|e| panic!("dispatch {what:?}: {e:#}"));
        self.cx.run_until_parked();
        self.cx
            .update_window(self.window, |_, window, cx| {
                window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
            })
            .unwrap_or_else(|e| panic!("release {what:?}: {e:#}"));
    }

    /// `chord` goes down, repeats `repeats` times and comes up, as a keyboard's does that is held: a repeat that nothing takes
    /// types its character where the caret is by then.
    pub fn hold_key(&mut self, chord: &str, repeats: usize) -> &mut Self {
        self.held(Some(chord), chord, repeats)
    }

    /// Likewise when its press never came here, as an input method took it.
    pub fn repeat_key(&mut self, chord: &str, repeats: usize) -> &mut Self {
        self.held(None, chord, repeats)
    }

    /// Likewise when `chord` repeats as `then`, the modifiers let go before the key.
    pub fn hold_key_on(&mut self, chord: &str, then: &str, repeats: usize) -> &mut Self {
        self.held(Some(chord), then, repeats)
    }

    fn held(&mut self, pressed: Option<&str>, chord: &str, repeats: usize) -> &mut Self {
        let parsed = |chord: &str| {
            Keystroke::parse_with_os(chord, host_os()).unwrap_or_else(|e| panic!("keystroke {chord:?}: {e}"))
        };
        let keystroke = parsed(chord);
        let mut to_window = |down: Option<&str>| {
            let down = down.map(parsed);
            let keystroke = down.as_ref().unwrap_or(&keystroke).clone().with_simulated_ime();
            self.cx
                .update_window(self.window, |_, window, cx| {
                    if down.is_some() {
                        window.dispatch_keystroke(keystroke, cx);
                        return;
                    }
                    let text = keystroke.key_char.clone();
                    let event = KeyDownEvent {
                        keystroke,
                        is_held: true,
                        prefer_character_input: false,
                    };
                    let left = window.dispatch_event(PlatformInput::KeyDown(event), cx).propagate;
                    if let Some(text) = text.filter(|_| left) {
                        // GPUI hands a text to the caret only along with a key: with one that means nothing.
                        let typed = Keystroke {
                            modifiers: Modifiers::default(),
                            key: "unidentified".to_owned(),
                            key_char: Some(text),
                        };
                        window.dispatch_keystroke(typed, cx);
                    }
                })
                .unwrap_or_else(|e| panic!("hold {chord:?}: {e:#}"));
            self.cx.run_until_parked();
        };
        if pressed.is_some() {
            to_window(pressed);
        }
        (0..repeats).for_each(|_| to_window(None));
        self.send(PlatformInput::KeyUp(KeyUpEvent { keystroke }));
        self.cx.run_until_parked();
        self
    }

    /// Types `text` one character at a time as key events carrying the character.
    pub fn type_text(&mut self, text: &str) -> &mut Self {
        for ch in text.chars() {
            let source = if ch == ' ' {
                "space".to_string()
            } else {
                format!("{}->{ch}", ch.to_lowercase())
            };
            let keystroke =
                Keystroke::parse_with_os(&source, host_os()).unwrap_or_else(|e| panic!("keystroke {source:?}: {e}"));
            let keystroke = if ch.is_uppercase() {
                Keystroke {
                    modifiers: Modifiers {
                        shift: true,
                        ..keystroke.modifiers
                    },
                    ..keystroke
                }
            } else {
                keystroke
            };
            self.press(keystroke, &source);
        }
        self.cx.run_until_parked();
        self
    }

    pub fn dispatch(&mut self, event: PlatformInput) {
        self.send(event);
        self.cx.run_until_parked();
    }

    fn send(&mut self, event: PlatformInput) {
        self.cx
            .update_window(self.window, |_, window, cx| {
                window.dispatch_event(event, cx);
            })
            .unwrap_or_else(|e| panic!("dispatch mouse event: {e:#}"));
    }

    /// A click of the middle button on `id`.
    pub fn middle_click(&mut self, id: &str) -> &mut Self {
        let (x, y) = self.bounds_now(id).center();
        let (button, position) = (MouseButton::Middle, Point { x: px(x), y: px(y) });
        self.point_at(position);
        self.send(PlatformInput::MouseDown(MouseDownEvent {
            button,
            position,
            click_count: 1,
            ..Default::default()
        }));
        self.dispatch(PlatformInput::MouseUp(MouseUpEvent {
            button,
            position,
            click_count: 1,
            ..Default::default()
        }));
        self
    }

    /// The pointer moves to `position`, for a press in the same frame.
    fn point_at(&mut self, position: Point<gpui::Pixels>) {
        self.send(PlatformInput::MouseMove(MouseMoveEvent {
            position,
            ..Default::default()
        }));
    }

    /// Logical bounds of `id` in the current frame (draws one frame to record ids).
    pub fn bounds_now(&mut self, id: &str) -> Rect {
        self.layout().bounds_of(id)
    }

    fn point(&mut self, id: &str) -> Point<gpui::Pixels> {
        let (x, y) = self.aim(id);
        Point { x: px(x), y: px(y) }
    }

    pub fn hover(&mut self, id: &str) -> &mut Self {
        let position = self.point(id);
        self.dispatch(PlatformInput::MouseMove(MouseMoveEvent {
            position,
            ..Default::default()
        }));
        self
    }

    /// Ctrl is held with the pointer on cell (`col`, `row`) of the visible terminal.
    pub fn ctrl_hover(&mut self, col: u16, row: u16) -> &mut Self {
        self.cell_hover(col, row, Modifiers::control())
    }

    /// The pointer is on cell (`col`, `row`) of the visible terminal while `modifiers` are held.
    pub fn cell_hover(&mut self, col: u16, row: u16, modifiers: Modifiers) -> &mut Self {
        self.capture();
        let position = self.cell_at(col, row);
        self.dispatch(PlatformInput::MouseMove(MouseMoveEvent {
            position,
            modifiers,
            ..Default::default()
        }));
        self
    }

    /// The centre of cell (`col`, `row`) of the visible terminal.
    pub fn cell_at(&mut self, col: u16, row: u16) -> Point<gpui::Pixels> {
        use zookeepr_app::ui::root::RootView;
        self.cx
            .update_window(self.window, |view, _, cx| {
                let root = view.downcast::<RootView>().expect("the scene's root is a RootView");
                let root = root.read(cx);
                let view = root.active_tab().and_then(|id| root.terminal_view(id));
                let view = view.expect("a visible terminal").read(cx);
                let (w, h) = view.cell_size().expect("the terminal painted");
                let at = |cells: u16, size: f32| px((f32::from(cells) + 0.5) * size);
                view.grid_origin() + gpui::point(at(col, w), at(row, h))
            })
            .expect("window open")
    }

    pub fn click(&mut self, id: &str) -> &mut Self {
        let at = self.aim(id);
        self.click_at(at)
    }

    /// A left click at logical point `(x, y)`.
    pub fn click_at(&mut self, at: (f32, f32)) -> &mut Self {
        self.press_at(at, MouseButton::Left)
    }

    /// A right click on `id`.
    pub fn right_click(&mut self, id: &str) -> &mut Self {
        let at = self.aim(id);
        self.press_at(at, MouseButton::Right)
    }

    /// The pointer moves to logical point `(x, y)`, then `button` goes down and up there.
    fn press_at(&mut self, (x, y): (f32, f32), button: MouseButton) -> &mut Self {
        let position = Point { x: px(x), y: px(y) };
        self.point_at(position);
        self.down_up(position, button)
    }

    /// A left click at logical point `(x, y)` with no pointer move before it, as the first click into a window
    /// that was not active, or one under a pointer that stood still while the frame below it changed.
    pub fn click_still(&mut self, (x, y): (f32, f32)) -> &mut Self {
        self.down_up(Point { x: px(x), y: px(y) }, MouseButton::Left)
    }

    /// A double click on `id`: the second one comes at the same place, whatever stands there by then.
    pub fn double_click(&mut self, id: &str) -> &mut Self {
        let at = self.aim(id);
        self.double_click_at(at)
    }

    pub fn double_click_at(&mut self, (x, y): (f32, f32)) -> &mut Self {
        self.click_at((x, y));
        self.second_click_at((x, y))
    }

    /// The second one of a double click at `(x, y)`.
    pub fn second_click_at(&mut self, at: (f32, f32)) -> &mut Self {
        self.click_on_at(at, 2)
    }

    /// The click number `click_count` of a row of fast ones at `(x, y)`, with the pointer standing still.
    pub fn click_on_at(&mut self, (x, y): (f32, f32), click_count: usize) -> &mut Self {
        let (position, button) = (Point { x: px(x), y: px(y) }, MouseButton::Left);
        self.dispatch(PlatformInput::MouseDown(MouseDownEvent {
            button,
            position,
            click_count,
            ..Default::default()
        }));
        self.dispatch(PlatformInput::MouseUp(MouseUpEvent {
            button,
            position,
            click_count,
            ..Default::default()
        }));
        self
    }

    fn down_up(&mut self, position: Point<gpui::Pixels>, button: MouseButton) -> &mut Self {
        self.down(position, button);
        self.up(position, button)
    }

    /// A press of a side button of the mouse over `id`.
    pub fn side_button(&mut self, id: &str, to: NavigationDirection) -> &mut Self {
        let position = self.point(id);
        self.point_at(position);
        self.down_up(position, MouseButton::Navigate(to))
    }

    fn down(&mut self, position: Point<gpui::Pixels>, button: MouseButton) {
        self.dispatch(PlatformInput::MouseDown(MouseDownEvent {
            button,
            position,
            click_count: 1,
            ..Default::default()
        }));
    }

    fn up(&mut self, position: Point<gpui::Pixels>, button: MouseButton) -> &mut Self {
        self.dispatch(PlatformInput::MouseUp(MouseUpEvent {
            button,
            position,
            click_count: 1,
            ..Default::default()
        }));
        self
    }

    /// The left button goes down on `id` and stays down; returns where.
    pub fn hold(&mut self, id: &str) -> (f32, f32) {
        let position = self.point(id);
        self.point_at(position);
        self.down(position, MouseButton::Left);
        (f32::from(position.x), f32::from(position.y))
    }

    /// The left button goes down at `(x, y)` and stays down.
    pub fn hold_at(&mut self, (x, y): (f32, f32)) -> &mut Self {
        let position = Point { x: px(x), y: px(y) };
        self.point_at(position);
        self.down(position, MouseButton::Left);
        self
    }

    /// `button` goes down at `(x, y)` and up far from it, which is a press that runs nothing.
    pub fn press_and_slide_off(&mut self, at: (f32, f32), button: MouseButton) -> &mut Self {
        self.press_and_slide(at, (800.0, 500.0), button)
    }

    /// `button` goes down at `(x, y)`, moves to `to` and up there.
    pub fn press_and_slide(&mut self, (x, y): (f32, f32), to: (f32, f32), button: MouseButton) -> &mut Self {
        let position = Point { x: px(x), y: px(y) };
        self.point_at(position);
        self.down(position, button);
        let off = Point {
            x: px(to.0),
            y: px(to.1),
        };
        self.dispatch(PlatformInput::MouseMove(MouseMoveEvent {
            position: off,
            pressed_button: Some(button),
            ..Default::default()
        }));
        self.up(off, button)
    }

    /// The pointer moves to `(x, y)` with the left button down.
    pub fn drag_to(&mut self, (x, y): (f32, f32)) -> &mut Self {
        self.dispatch(PlatformInput::MouseMove(MouseMoveEvent {
            position: Point { x: px(x), y: px(y) },
            pressed_button: Some(MouseButton::Left),
            ..Default::default()
        }));
        self
    }

    /// The left button goes up at `(x, y)`.
    pub fn release(&mut self, (x, y): (f32, f32)) -> &mut Self {
        self.up(Point { x: px(x), y: px(y) }, MouseButton::Left)
    }

    /// A pixel-precise wheel scroll of `dy` logical px over `id`.
    pub fn wheel(&mut self, id: &str, dy: f32) -> &mut Self {
        let position = self.point(id);
        self.dispatch(PlatformInput::Scroll(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(Point { x: px(0.0), y: px(dy) }),
            ..Default::default()
        }));
        self
    }
}
