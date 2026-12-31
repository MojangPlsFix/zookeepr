//! Who joins late has what is in force in the terminal, not only which modes read as set (AC-VT-04): of a program's mouse
//! modes the last one counts, whatever their numbers.

use std::sync::{Arc, Mutex};

use zookeepr_vt::input::{
    Key, KeyEncoder, KeyEvent, Mods, MouseAction, MouseButton, MouseEncoder, MouseEvent, MouseGeometry,
};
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

/// Everything of a program's that a repaint has to carry, by what sets it. Not a character set for the next character alone
/// (SS2, SS3).
const STEPS: &[&str] = &[
    "\x1b[?9h",
    "\x1b[?1000h",
    "\x1b[?1002h",
    "\x1b[?1003h",
    "\x1b[?1002l",
    "\x1b[?1003l",
    "\x1b[?1005h",
    "\x1b[?1006h",
    "\x1b[?1015h",
    "\x1b[?1016h",
    "\x1b[?1006l",
    "\x1b[?1015l",
    "\x1b[?1000s",
    "\x1b[?1002s",
    "\x1b[?1006s",
    "\x1b[?1002r",
    "\x1b[?1006r",
    "\x1b[?1000r",
    "\x1b[?47h",
    "\x1b[?47l",
    "\x1b[?1047h",
    "\x1b[?1047l",
    "\x1b[?1049h",
    "\x1b[?1049l",
    "\x1b[?1048h",
    "\x1b[?1048l",
    "\x1b[?1h",
    "\x1b[?1l",
    "\x1b[?1s",
    "\x1b[?1r",
    "\x1b[?66h",
    "\x1b[?66l",
    "\x1b=",
    "\x1b>",
    "\x1b[?67h",
    "\x1b[?1004h",
    "\x1b[?1004l",
    "\x1b[?2004h",
    "\x1b[?2004l",
    "\x1b[?2004s",
    "\x1b[?2004r",
    "\x1b[?1007l",
    "\x1b[?1007h",
    "\x1b[?25l",
    "\x1b[?25h",
    "\x1b[?25s",
    "\x1b[?25r",
    "\x1b[?12h",
    "\x1b[?12l",
    "\x1b[?5h",
    "\x1b[20h",
    "\x1b[4h",
    "\x1b[4l",
    "\x1b[?7l",
    "\x1b[?7h",
    "\x1b[?45h",
    "\x1b[?1035l",
    "\x1b[?1036l",
    "\x1b[?1039h",
    "\x1b[?9001h",
    "\x1b[?9001l",
    "\x1b[?2027h",
    "\x1b[?2031h",
    "\x1b[>1u",
    "\x1b[>5u",
    "\x1b[>31u",
    "\x1b[<u",
    "\x1b[<2u",
    "\x1b[=2;1u",
    "\x1b[=4;2u",
    "\x1b[=1;3u",
    "\x1b[>4;2m",
    "\x1b[>4;0m",
    "\x1b[>1s",
    "\x1b[>0s",
    "\x1b[1 q",
    "\x1b[2 q",
    "\x1b[3 q",
    "\x1b[4 q",
    "\x1b[5 q",
    "\x1b[6 q",
    "\x1b[0 q",
    "\x1b(0",
    "\x1b(B",
    "\x1b)0",
    "\x1b*0",
    "\x1b(A",
    "\x0e",
    "\x0f",
    "\x1bn",
    "\x1b[3;7r",
    "\x1b[r",
    "\x1b[?6h",
    "\x1b[?6l",
    "\x1b[?69h",
    "\x1b[?69l",
    "\x1b[5;20s",
    "\x1b[1;5H",
    "\x1b[4;30H",
    "\x1b[9;1H",
    "\n",
    "\r",
    "\t",
    "lqk",
    "word ",
    "\x1b7",
    "\x1b8",
    "\x1b[31m",
    "\x1b[1;4m",
    "\x1b[0m",
    "\x1b[1\"q",
    "\x1b[0\"q",
    "\x1bH",
    "\x1b[3g",
    "\x1b[g",
    "\x1b[!p",
];

const SEEDS: u64 = 400;

/// What a program, the user and an encoder can tell of a terminal.
#[derive(Debug, PartialEq, Eq)]
struct Told {
    mouse: Vec<String>,
    keys: Vec<String>,
    replies: String,
    alt: bool,
    cells: Vec<String>,
}

struct Heard(Terminal, Arc<Mutex<Vec<u8>>>);

fn heard() -> Heard {
    let replies = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&replies);
    let hooks = Hooks::new().on_write_pty(move |bytes| kept.lock().unwrap().extend_from_slice(bytes));
    Heard(Terminal::new(COLS, ROWS, hooks).unwrap(), replies)
}

impl Heard {
    fn told(&mut self) -> Told {
        self.1.lock().unwrap().clear();
        let mut keys = Vec::new();
        let mut encoder = KeyEncoder::new().unwrap();
        encoder.set_from_terminal(&self.0).unwrap();
        for (key, mods, text, unshifted) in [
            (Key::ArrowUp, Mods::NONE, "", None),
            (Key::I, Mods::CTRL, "", Some('i')),
            (Key::A, Mods::ALT, "a", Some('a')),
            (Key::Backspace, Mods::NONE, "", None),
            (Key::Escape, Mods::NONE, "", None),
            (Key::Numpad5, Mods::NONE, "5", None),
        ] {
            let mut out = Vec::new();
            let press = KeyEvent {
                mods,
                text,
                unshifted,
                ..KeyEvent::press(key)
            };
            encoder.encode(&press, &mut out).unwrap();
            keys.push(out.escape_ascii().to_string());
        }
        for mode in [
            1, 5, 6, 7, 9, 12, 25, 45, 47, 66, 67, 69, 1000, 1002, 1003, 1004, 1005, 1006, 1007, 1015, 1016, 1035,
            1036, 1039, 1047, 1048, 1049, 2004, 2027, 2031, 9001,
        ] {
            self.0.write(format!("\x1b[?{mode}$p").as_bytes());
        }
        for ask in [
            "\x1b[4$p",
            "\x1b[20$p",
            "\x1b[?u",
            "\x1b[?4m",
            "\x1b[6n",
            "\x1bP$q q\x1b\\",
            "\x1bP$qr\x1b\\",
            "\x1bP$qs\x1b\\",
            "\x1bP$qm\x1b\\",
            "\x1bP$q\"q\x1b\\",
        ] {
            self.0.write(ask.as_bytes());
        }
        let replies = self.1.lock().unwrap().escape_ascii().to_string();
        let cell = |x, y| {
            let cell = self.0.cell(x, y).unwrap();
            if cell.text.is_empty() {
                " ".to_owned()
            } else {
                format!("{}{:?}", cell.text, cell.fg)
            }
        };
        let row = |y| (0..COLS).map(|x| cell(x, y)).collect::<String>().trim_end().to_owned();
        Told {
            mouse: mouse(&self.0),
            keys,
            replies,
            alt: self.0.is_alt_screen().unwrap(),
            cells: (0..u32::from(ROWS)).map(row).collect(),
        }
    }
}

/// `t` painted into a fresh one: for an app, or for the core that takes the terminal over.
fn painted(t: &Heard, handover: bool) -> Heard {
    let paint = if handover {
        t.0.repaint_within(1_000_000).unwrap()
    } else {
        t.0.repaint(100).unwrap()
    };
    let mut viewer = heard();
    viewer.0.write(&paint.expect("a paint").bytes);
    viewer
}

/// AC-VT-04: a program that goes on in a painted terminal finds there what it set, saved and pushed before, also after a
/// restart of the core and of the app, which is a paint of a paint.
#[test]
fn a_program_goes_on_in_a_painted_terminal_as_in_its_own() {
    for seed in 1..=SEEDS {
        let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut below = |n: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            usize::try_from(state % n as u64).unwrap()
        };
        let mut some = |most| -> Vec<&str> { (0..=below(most)).map(|_| STEPS[below(STEPS.len())]).collect() };
        let (before, mut after) = (some(12), some(6));
        // They show again what was left on the alternate screen, whose text is not painted.
        after.retain(|step| !["\x1b[?47h", "\x1b[?1047h"].contains(step));
        let mut source = heard();
        source.0.write(before.concat().as_bytes());
        let core = painted(&source, true);
        for mut viewer in [painted(&source, false), painted(&core, false), core] {
            let mut own = heard();
            own.0.write(before.concat().as_bytes());
            for t in [&mut own, &mut viewer] {
                t.0.write(after.concat().as_bytes());
            }
            assert_eq!(viewer.told(), own.told(), "seed {seed}: {before:?}, then {after:?}");
        }
    }
}
