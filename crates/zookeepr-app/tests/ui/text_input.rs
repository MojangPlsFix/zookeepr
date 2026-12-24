//! M1.U18 `TextInput` through the harness: typing, editing keys, selection paint, clipboard, IME entry points,
//! mouse focus and horizontal scrolling, on a headless window with scripted input (TEST-PLAN §3.4).

use std::{cell::Cell, rc::Rc};

use gpui::{
    AppContext as _, Context, Entity, EntityInputHandler as _, Focusable as _, IntoElement, ParentElement as _, Render,
    Styled as _, Window, div, font, px, rgb,
};
use zookeepr_app::ui::{
    test_ids::ui_id,
    text_input::{TextInput, TextInputEvent, TextInputStyle, bind_keys},
};

use crate::harness::{
    Backend, Spec, case,
    render::{Driver, new_context},
    scenario::Fixture,
};

const WINDOW: (f32, f32) = (400.0, 80.0);
const PAD: f32 = 20.0;

fn token(name: &str) -> gpui::Rgba {
    let [r, g, b] = Spec::get().color(name).0;
    rgb(u32::from_be_bytes([0, r, g, b]))
}

struct Host {
    input: Entity<TextInput>,
    width: f32,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .p(px(PAD))
            .bg(token("bg"))
            .font(font(Spec::get().type_.ui.clone()))
            .text_size(px(15.0))
            .line_height(px(20.0))
            .child(ui_id(div().w(px(self.width)).child(self.input.clone()), "test.input"))
    }
}

struct Opened {
    driver: Driver,
    input: Entity<TextInput>,
    /// `TextInputEvent::Changed` count.
    changes: Rc<Cell<u32>>,
}

impl Opened {
    fn text(&mut self) -> String {
        let input = self.input.clone();
        self.driver.cx.update(|cx| input.read(cx).text().to_string())
    }

    fn selection(&mut self) -> std::ops::Range<usize> {
        let input = self.input.clone();
        self.driver.cx.update(|cx| input.read(cx).edit().selection())
    }

    /// Runs `f` on the input as the platform's IME would, inside the window.
    fn ime<R>(&mut self, f: impl FnOnce(&mut TextInput, &mut Window, &mut Context<TextInput>) -> R) -> R {
        let input = self.input.clone();
        let window = self.driver.window;
        self.driver
            .cx
            .update_window(window, |_, window, cx| {
                input.update(cx, |input, cx| f(input, window, cx))
            })
            .unwrap_or_else(|e| panic!("update window: {e:#}"))
    }
}

fn open(width: f32, scale: f32) -> Opened {
    let backend = Backend::selected();
    let (mut cx, missing) = new_context(backend);
    cx.update(|cx| bind_keys(cx).unwrap_or_else(|e| panic!("bind_keys: {e:?}")));
    let changes = Rc::new(Cell::new(0));
    let mut input = None;
    let notifies = Rc::new(Cell::new(0));
    let window = Driver::open_view(&mut cx, WINDOW, notifies.clone(), |window, cx| {
        let entity = cx.new(|cx| TextInput::new("Filter projects", TextInputStyle::field(), cx));
        window.focus(&entity.focus_handle(cx), cx);
        input = Some(entity.clone());
        cx.new(|_| Host { input: entity, width })
    });
    let input = input.unwrap_or_else(|| panic!("input view was not built"));
    let counter = changes.clone();
    cx.update(|cx| {
        cx.subscribe(&input, move |_, event: &TextInputEvent, _| {
            assert_eq!(*event, TextInputEvent::Changed);
            counter.set(counter.get() + 1);
        })
        .detach();
    });
    let fixture = Fixture {
        id: "text-input".into(),
        available: "M1".into(),
        base: None,
        scene: "text-input".into(),
        size: Some([WINDOW.0, WINDOW.1]),
        scales: vec![scale],
        clock: String::new(),
        config: String::new(),
        step: Vec::new(),
    };
    let mut driver = Driver::from_parts(cx, window, backend, &fixture, scale, WINDOW, missing, notifies);
    // The input handler is registered while painting the focused field.
    driver.capture();
    Opened { driver, input, changes }
}

/// AC-SSH-32: a field for a secret shows bullets to the screen, to assistive technology and to the input method, copies
/// nothing, and hands its text out once.
#[test]
fn a_masked_field_shows_and_copies_nothing() {
    let mut t = open(300.0, 1.0);
    t.ime(|input, _, cx| {
        let style = TextInputStyle::field();
        *input = TextInput::new("", style, cx).named("Password").masked();
        cx.notify();
    });
    let window = t.driver.window;
    let input = t.input.clone();
    t.driver
        .cx
        .update_window(window, |_, window, cx| window.focus(&input.focus_handle(cx), cx))
        .expect("focus");
    t.driver.capture();
    t.driver.type_text("Hü 2");
    t.driver
        .cx
        .update(|cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("before".into())));
    t.driver.keys("secondary-a secondary-c secondary-x");
    assert_eq!(
        t.driver
            .cx
            .update(|cx| cx.read_from_clipboard())
            .and_then(|item| item.text())
            .as_deref(),
        Some("before")
    );
    assert_eq!(t.text(), "Hü 2", "cut takes nothing away");
    let mut actual = None;
    let told = t.ime(|input, window, cx| input.text_for_range(0..4, &mut actual, window, cx));
    assert_eq!(told.as_deref(), Some("••••"));
    let bounds = gpui::Bounds::new(gpui::point(px(0.0), px(0.0)), gpui::size(px(300.0), px(20.0)));
    let x = |t: &mut Opened, at: usize| {
        let at = t.ime(|input, window, cx| input.bounds_for_range(at..at, bounds, window, cx));
        f32::from(at.expect("drawn").left())
    };
    let steps: Vec<f32> = (0..=4).map(|at| x(&mut t, at)).collect();
    assert!(
        steps.windows(2).all(|w| (w[1] - w[0] - steps[1]).abs() < 0.01),
        "one bullet each: {steps:?}"
    );
    let taken = t.ime(|input, _, cx| input.take(cx));
    assert_eq!(taken.reveal(), "Hü 2");
    assert_eq!(t.text(), "");
}

#[test]
fn text_input_typing_and_editing_keys() {
    case(
        "text_input_typing_and_editing_keys",
        None,
        "text-input",
        "interact",
        || {
            let mut t = open(300.0, 1.0);
            t.driver.type_text("hello world");
            assert_eq!(t.text(), "hello world");
            assert_eq!(t.changes.get(), 11);
            t.driver.keys("backspace");
            assert_eq!(t.text(), "hello worl");
            t.driver.keys("ctrl-left");
            t.driver.type_text("big ");
            assert_eq!(t.text(), "hello big worl");
            t.driver.keys("home delete");
            assert_eq!(t.text(), "ello big worl");
            t.driver.keys("end left left shift-left");
            assert_eq!(t.selection(), 10..11);
            t.driver.keys("ctrl-shift-left");
            assert_eq!(t.selection(), 9..11);
            t.driver.keys("left ctrl-backspace");
            assert_eq!(t.text(), "ello worl");
            t.driver.keys("ctrl-delete");
            assert_eq!(t.text(), "ello ");
            // Navigation keys do not report a text change.
            let before = t.changes.get();
            t.driver.keys("home right shift-end");
            assert_eq!(t.changes.get(), before);
            assert_eq!(t.selection(), 1..5);
            // Typing replaces the selection; Enter and Escape are left to the host (no text, no change).
            t.driver.type_text("X");
            assert_eq!(t.text(), "eX");
            t.driver.keys("enter escape");
            assert_eq!(t.text(), "eX");
        },
    );
}

#[test]
fn text_input_graphemes_move_and_delete_as_one() {
    case(
        "text_input_graphemes_move_and_delete_as_one",
        None,
        "text-input",
        "interact",
        || {
            let mut t = open(300.0, 1.0);
            t.ime(|input, window, cx| input.replace_text_in_range(None, "a👨\u{200d}👩\u{200d}👧b", window, cx));
            t.driver.keys("left left");
            assert_eq!(t.selection(), 1..1);
            t.driver.keys("right delete");
            assert_eq!(t.text(), "a👨\u{200d}👩\u{200d}👧");
            t.driver.keys("backspace");
            assert_eq!(t.text(), "a");
        },
    );
}

#[test]
fn text_input_selection_is_painted_in_input_selection() {
    case(
        "text_input_selection_is_painted_in_input_selection",
        None,
        "text-input",
        "interact, probe",
        || {
            let mut t = open(300.0, 1.0);
            t.driver.type_text("ab");
            let spec = Spec::get();
            let shot = t.driver.capture();
            let field = shot.bounds_of("test.input");
            if shot.backend.has_pixels() {
                // No selection yet: the top-left corner of the field is the page background.
                shot.probe_px((field.x + 4.0, field.y + 4.0), spec.color("bg"));
            }
            t.driver.keys("ctrl-a");
            assert_eq!(t.selection(), 0..2);
            let shot = t.driver.capture();
            if shot.backend.has_pixels() {
                // Above the x-height of "ab" the selection rect is a flat input_selection fill.
                shot.probe_px((field.x + 4.0, field.y + 4.0), spec.color("input_selection"));
                // Past the selected text the field is background again.
                shot.probe_px((field.x + 120.0, field.y + 4.0), spec.color("bg"));
            }
            t.driver.type_text("X");
            assert_eq!(t.text(), "X");
            let shot = t.driver.capture();
            if shot.backend.has_pixels() {
                shot.probe_px((field.x + 4.0, field.y + 4.0), spec.color("bg"));
            }
        },
    );
}

#[test]
fn text_input_clipboard_copy_cut_paste() {
    case(
        "text_input_clipboard_copy_cut_paste",
        None,
        "text-input",
        "interact",
        || {
            let mut t = open(300.0, 1.0);
            t.driver.type_text("one two");
            t.driver.keys("ctrl-a ctrl-c end");
            t.driver.keys("ctrl-v");
            assert_eq!(t.text(), "one twoone two");
            t.driver.keys("ctrl-shift-left ctrl-x");
            assert_eq!(t.text(), "one twoone ");
            t.driver.keys("home ctrl-v");
            assert_eq!(t.text(), "twoone twoone ");
            // Shift-Insert pastes, Ctrl-Insert copies; a multi-line clipboard becomes one line.
            t.driver.keys("ctrl-a ctrl-insert end");
            t.driver.keys("shift-insert");
            assert_eq!(t.text(), "twoone twoone twoone twoone ");
            t.driver.cx.update(|cx| {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string("a\nb".into()));
            });
            t.driver.keys("ctrl-a ctrl-v");
            assert_eq!(t.text(), "a b");
        },
    );
}

#[test]
fn text_input_ime_composition_and_commit() {
    case(
        "text_input_ime_composition_and_commit",
        None,
        "text-input",
        "interact",
        || {
            let mut t = open(300.0, 1.0);
            t.driver.type_text("x");
            t.ime(|input, window, cx| input.replace_and_mark_text_in_range(None, "ni", None, window, cx));
            assert_eq!(t.text(), "xni");
            let marked = t.ime(|input, window, cx| input.marked_text_range(window, cx));
            assert_eq!(marked, Some(1..3));
            let changes = t.changes.get();
            // The marked text is underlined: the frame still renders and paints ink for it.
            let shot = t.driver.capture();
            assert!(shot.missing_glyphs.is_empty(), "{:?}", shot.missing_glyphs);
            t.ime(|input, window, cx| input.replace_and_mark_text_in_range(None, "你", None, window, cx));
            assert_eq!(t.text(), "x你");
            t.ime(|input, window, cx| input.replace_text_in_range(None, "你", window, cx));
            assert_eq!(t.text(), "x你");
            assert_eq!(t.ime(|input, window, cx| input.marked_text_range(window, cx)), None);
            assert_eq!(t.selection(), 4..4);
            assert_eq!(
                t.changes.get(),
                changes + 1,
                "the commit of identical text is not a change"
            );
            // Platform queries use UTF-16 units.
            let (len, selection) = t.ime(|input, window, cx| {
                (
                    input.text_length_utf16(window, cx),
                    input.selected_text_range(false, window, cx).map(|s| s.range),
                )
            });
            assert_eq!((len, selection), (Some(2), Some(2..2)));
            t.ime(|input, window, cx| input.set_selected_text_range(0..1, window, cx));
            assert_eq!(t.selection(), 0..1);
            let mut actual = None;
            let text = t.ime(|input, window, cx| input.text_for_range(0..2, &mut actual, window, cx));
            assert_eq!((text.as_deref(), actual), (Some("x你"), Some(0..2)));
        },
    );
}

#[test]
fn text_input_click_focuses_and_places_the_caret() {
    case(
        "text_input_click_focuses_and_places_the_caret",
        None,
        "text-input",
        "interact",
        || {
            let mut t = open(300.0, 1.0);
            t.driver.type_text("hello");
            t.driver.keys("home");
            assert_eq!(t.selection(), 0..0);
            // The centre of a 300 px field is past the end of "hello": the caret goes to the end.
            t.driver.capture();
            t.driver.click("test.input");
            assert_eq!(t.selection(), 5..5);
            let focused = {
                let input = t.input.clone();
                let window = t.driver.window;
                t.driver
                    .cx
                    .update_window(window, |_, window, cx| input.focus_handle(cx).is_focused(window))
                    .unwrap_or(false)
            };
            assert!(focused);
        },
    );
}

#[test]
fn text_input_scrolls_to_keep_the_caret_visible() {
    case(
        "text_input_scrolls_to_keep_the_caret_visible",
        None,
        "text-input",
        "interact, layout",
        || {
            let mut t = open(60.0, 1.0);
            t.driver.type_text("a long line of text that overflows");
            let shot = t.driver.capture();
            let field = shot.bounds_of("test.input");
            assert_eq!(field.w, 60.0);
            let bounds = gpui::Bounds::from_corners(
                gpui::point(px(field.x), px(field.y)),
                gpui::point(px(field.x + field.w), px(field.y + field.h)),
            );
            let end = t.ime(|input, window, cx| {
                let len = input.text_length_utf16(window, cx).unwrap_or(0);
                input.bounds_for_range(len..len, bounds, window, cx)
            });
            let end = end.unwrap_or_else(|| panic!("no bounds for the caret"));
            let (left, right) = (f32::from(end.left()), f32::from(end.right()));
            assert!(
                left >= field.x && left <= field.x + field.w,
                "caret at {left} outside {}..{}",
                field.x,
                field.x + field.w
            );
            assert_eq!(left, right);
            // Home scrolls back to the start.
            t.driver.keys("home");
            t.driver.capture();
            let start = t.ime(|input, window, cx| input.bounds_for_range(0..0, bounds, window, cx));
            let start = start.unwrap_or_else(|| panic!("no bounds for the start"));
            assert_eq!(f32::from(start.left()), field.x);
        },
    );
}

#[test]
fn text_input_placeholder_shows_only_when_empty() {
    case(
        "text_input_placeholder_shows_only_when_empty",
        None,
        "text-input",
        "probe",
        || {
            let mut t = open(300.0, 1.0);
            let empty = t.driver.capture();
            if !empty.backend.has_pixels() {
                return zookeepr_testkit::skip_without("pixels", "the backend draws no pixels");
            }
            let field = empty.bounds_of("test.input");
            let ink = |shot: &crate::harness::render::Shot| -> usize {
                let (x0, y0, x1, y1) = shot.device_rect(field);
                let image = shot.pixels();
                (y0..y1)
                    .flat_map(|y| (x0..x1).map(move |x| (x, y)))
                    .filter(|&(x, y)| image.get_pixel(x, y).0[0] > 0x40)
                    .count()
            };
            assert!(ink(&empty) > 20, "placeholder and caret paint ink");
            t.driver.type_text("zz");
            let typed = t.driver.capture();
            t.driver.keys("backspace backspace");
            let again = t.driver.capture();
            assert_eq!(ink(&again), ink(&empty), "placeholder returns when the text is gone");
            assert_ne!(ink(&typed), ink(&empty));
        },
    );
}
