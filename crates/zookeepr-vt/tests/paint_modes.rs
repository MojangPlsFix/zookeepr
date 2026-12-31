//! Who joins late has what is in force in the terminal, not only which modes read as set (AC-VT-04): of a program's mouse
//! modes the last one counts, whatever their numbers.

use zookeepr_vt::input::{Mods, MouseAction, MouseButton, MouseEncoder, MouseEvent, MouseGeometry};
use zookeepr_vt::{Hooks, Mode, Terminal};

const COLS: u16 = 200;
const ROWS: u16 = 10;

fn term() -> Terminal {
    Terminal::new(COLS, ROWS, Hooks::new()).unwrap()
}

/// A fresh terminal fed the repaint of `source`.
fn viewer(source: &Terminal) -> Terminal {
    let paint = source.repaint(100).unwrap().expect("continuation available");
    let mut viewer = term();
    viewer.write(&paint.bytes);
    viewer
}

/// What the program gets of a press, a drag, a release and a bare move, at a place that every format writes in its own way.
fn mouse(t: &Terminal) -> Vec<String> {
    let mut encoder = MouseEncoder::new().unwrap();
    encoder.set_from_terminal(t).unwrap();
    encoder
        .set_geometry(&MouseGeometry {
            screen_width: 2_000,
            screen_height: 100,
            cell_width: 10,
            cell_height: 10,
            padding_top: 0,
            padding_bottom: 0,
            padding_left: 0,
            padding_right: 0,
        })
        .unwrap();
    let left = Some(MouseButton::Left);
    let events = [
        (MouseAction::Press, left),
        (MouseAction::Motion, left),
        (MouseAction::Release, left),
        (MouseAction::Motion, None),
    ];
    let mut told = Vec::new();
    for (action, button) in events {
        encoder.set_any_button_pressed(button.is_some()).unwrap();
        encoder.reset().unwrap();
        let mut out = Vec::new();
        let (mods, x, y) = (Mods::NONE, 1_505.0, 25.0);
        encoder
            .encode(
                &MouseEvent {
                    action,
                    button,
                    mods,
                    x,
                    y,
                },
                &mut out,
            )
            .unwrap();
        told.push(out.escape_ascii().to_string());
    }
    told
}

const MOUSE: [u16; 8] = [9, 1000, 1002, 1003, 1005, 1006, 1015, 1016];

fn on(t: &Terminal) -> Vec<u16> {
    let on = |mode: &u16| t.mode(Mode::dec(*mode)).unwrap();
    MOUSE.into_iter().filter(on).collect()
}

/// btop sets the first of these: it hears nothing in the format of 1015.
#[test]
fn a_paint_keeps_the_mouse_modes_in_force() {
    for setup in [
        "\x1b[?1002h\x1b[?1015h\x1b[?1006h",
        "\x1b[?1003h\x1b[?1015h\x1b[?1006h",
        "\x1b[?1003h\x1b[?1002h\x1b[?1006h",
        "\x1b[?1003h\x1b[?1000h\x1b[?1016h\x1b[?1005h",
        "\x1b[?1002h\x1b[?9h\x1b[?1006h\x1b[?1015h",
        // None is in force once any of them goes off, though the others read as set.
        "\x1b[?1002h\x1b[?1003h\x1b[?1003l\x1b[?1006h",
        "\x1b[?1000h\x1b[?1006h\x1b[?1015h\x1b[?1015l",
        "\x1b[?1000h",
        "",
    ] {
        let mut source = term();
        source.write(setup.as_bytes());
        let mut viewer = viewer(&source);
        assert_eq!(mouse(&viewer), mouse(&source), "{setup:?}");
        assert_eq!(on(&viewer), on(&source), "{setup:?}");
        for off in ["\x1b[?1006l", "\x1b[?1002l"] {
            source.write(off.as_bytes());
            viewer.write(off.as_bytes());
            assert_eq!(mouse(&viewer), mouse(&source), "{setup:?} {off:?}");
        }
    }
    let mut btop = term();
    btop.write(b"\x1b[?1002h\x1b[?1015h\x1b[?1006h");
    assert_eq!(mouse(&viewer(&btop))[0], r"\x1b[<0;151;3M");
}
