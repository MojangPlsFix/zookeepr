//! Paste routing through the window (DECISIONS 2026-12-19, AC-TERM-10): every paste chord pastes text, copied files
//! or (where the core takes files) the clipboard image's path; files dropped on the terminal paste like copied ones;
//! a middle click pastes unless the program takes the mouse.

use std::rc::Rc;

use gpui::{ExternalPaths, FileDropEvent, Image, ImageFormat, Modifiers, MouseButton, PlatformInput};
use zookeepr_app::{
    ui::terminal_view::{ClipImage, TerminalEvent},
    vm::{paste::ImageFormat as Format, paste::PasteTarget, tabs::Harness},
};

use super::*;

/// A terminal in WSL distro `Ubuntu` (drives under `/mnt/`) whose core does or does not take files.
pub fn wsl(takes_files: bool) -> PasteTarget {
    PasteTarget::new(
        "wsl:Ubuntu",
        "/bin/bash",
        true,
        Some("/mnt/"),
        Some(Harness::Claude),
        takes_files,
    )
}

impl Term {
    pub fn set_target(&mut self, target: PasteTarget) {
        self.update(|v, _| v.set_paste_target(Rc::new(move || Some(target.clone()))));
    }

    /// Drags `paths` over cell (`col`, `row`) and drops them there.
    fn drop_files(&mut self, paths: &[&str], col: usize, row: usize) {
        let position = self.at(col, row);
        let paths = ExternalPaths(paths.iter().map(PathBuf::from).collect());
        self.dispatch(PlatformInput::FileDrop(FileDropEvent::Entered { position, paths }));
        self.dispatch(PlatformInput::FileDrop(FileDropEvent::Pending { position }));
        self.dispatch(PlatformInput::FileDrop(FileDropEvent::Submit { position }));
    }

    /// The press of `keystroke` without its release; `is_held` marks the platform's auto-repeat of a held key.
    fn key_down(&mut self, keystroke: &'static str, is_held: bool) {
        let keystroke = gpui::Keystroke::parse(keystroke).expect("keystroke");
        self.dispatch(PlatformInput::KeyDown(gpui::KeyDownEvent {
            keystroke,
            is_held,
            prefer_character_input: false,
        }));
    }

    /// The release of `keystroke`.
    fn key_up(&mut self, keystroke: &'static str) {
        let keystroke = gpui::Keystroke::parse(keystroke).expect("keystroke");
        self.dispatch(PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke }));
    }

    fn take_events(&mut self) -> Vec<TerminalEvent> {
        std::mem::take(&mut *self.events.borrow_mut())
    }
}

fn png() -> ClipboardItem {
    ClipboardItem::new_image(&Image::from_bytes(ImageFormat::Png, b"\x89PNG\r\n\x1a\n".to_vec()))
}

#[test]
fn ac_term_10_every_paste_chord_puts_an_image_and_pastes_its_path() {
    case(
        "ac_term_10_every_paste_chord_puts_an_image_and_pastes_its_path",
        Some("AC-TERM-10"),
        "term-view",
        "interact",
        || {
            let mut t = open();
            t.feed("\x1b[?2004h");
            t.set_target(wsl(true));
            t.set_clipboard_item(png());
            let image = TerminalEvent::PasteImage(ClipImage {
                format: Format::Png,
                bytes: b"\x89PNG\r\n\x1a\n".to_vec(),
            });
            for chord in ["ctrl-v", "ctrl-shift-v", "shift-insert"] {
                t.driver.keys(chord);
                assert!(
                    t.take_sent().is_empty(),
                    "{chord}: nothing typed before the core answers"
                );
                assert_eq!(t.take_events(), std::slice::from_ref(&image), "{chord}");
            }
            assert!(t.take_propagated().is_empty(), "the chords are the terminal's");
            // The core wrote it: its path is bracket-pasted, without Enter.
            t.update(|v, cx| v.paste_image_path("/home/u/.local/state/zookeepr/files/t_1/image.png", cx));
            assert_eq!(
                t.take_sent(),
                [b"\x1b[200~/home/u/.local/state/zookeepr/files/t_1/image.png\x1b[201~".to_vec()]
            );
            t.update(|v, cx| v.paste_image_path("/home/a b/files/t_1/image.png", cx));
            // Behind the first path, so a space keeps them apart.
            let escaped = "\x1b[200~ /home/a\\ b/files/t_1/image.png\x1b[201~";
            assert_eq!(
                t.take_sent(),
                [escaped.as_bytes().to_vec()],
                "a space is backslash-escaped"
            );
            // Text still wins over an image, and nothing at all still goes to the program.
            t.set_clipboard("text");
            t.driver.keys("ctrl-v");
            assert_eq!(t.take_sent(), [b"\x1b[200~text\x1b[201~".to_vec()]);
            t.set_clipboard_item(ClipboardItem { entries: Vec::new() });
            t.driver.keys("ctrl-v");
            assert_eq!(
                t.take_sent(),
                [b"\x16".to_vec()],
                "an empty clipboard: Ctrl+V is the program's"
            );
            assert!(t.take_events().is_empty());
        },
    );
}

#[test]
fn ac_term_10_dropped_files_paste_their_paths_in_the_distro() {
    case(
        "ac_term_10_dropped_files_paste_their_paths_in_the_distro",
        Some("AC-TERM-10"),
        "term-view",
        "interact",
        || {
            let mut t = open();
            t.set_target(wsl(true));
            t.drop_files(
                &[r"C:\Users\me\a b.png", r"\\wsl.localhost\Ubuntu\home\me\it's.txt"],
                2,
                1,
            );
            // Unbracketed: no line break, so no confirmation; a trailing space, no Enter. Claude is in front: every
            // path in the agent form.
            assert_eq!(
                t.take_sent(),
                [br"/mnt/c/Users/me/a\ b.png /home/me/it\'s.txt ".to_vec()]
            );
            t.feed("\x1b[?2004h");
            t.drop_files(&[r"C:\x.txt"], 0, 0);
            assert_eq!(t.take_sent(), [b"\x1b[200~/mnt/c/x.txt \x1b[201~".to_vec()]);
            // Another distro's file is refused with a notice, and nothing is typed.
            t.drop_files(&[r"\\wsl$\Debian\home\x"], 0, 0);
            assert!(t.take_sent().is_empty());
            assert_eq!(
                t.take_events(),
                [TerminalEvent::Refused(
                    "Cannot paste a file from Debian into a terminal in Ubuntu.".into()
                )]
            );
            // A native PowerShell terminal's shell quotes its own way, images and `$( )` included.
            t.set_target(PasteTarget::new("native", "powershell.exe", true, None, None, true));
            t.drop_files(&[r"C:\a b\c.txt", r"C:\$(x).png"], 0, 0);
            let quoted = "\x1b[200~'C:\\a b\\c.txt' 'C:\\$(x).png' \x1b[201~";
            assert_eq!(t.take_sent(), [quoted.as_bytes().to_vec()]);
            // cmd cannot be given `%VAR%` literally: refused with a notice.
            t.set_target(PasteTarget::new("native", "cmd.exe", true, None, None, true));
            t.drop_files(&[r"C:\%PATH%.txt"], 0, 0);
            assert!(t.take_sent().is_empty());
            assert_eq!(
                t.take_events(),
                [TerminalEvent::Refused(
                    r#"Cannot paste C:\%PATH%.txt into cmd: it would change its % ! ^ or "."#.into()
                )]
            );
        },
    );
}

/// AC-SSH-58: a server has none of this computer's files: a drop and a picture go to the host with their real paths, whatever the
/// core takes, and the paths there are pasted in the form the program in front reads.
#[test]
fn a_drop_on_a_server_is_sent_not_typed() {
    case(
        "a_drop_on_a_server_is_sent_not_typed",
        None,
        "term-view",
        "interact",
        || {
            let mut t = open();
            t.feed("\x1b[?2004h");
            t.set_target(PasteTarget::new(
                "ssh:build",
                "/bin/tcsh",
                false,
                None,
                Some(Harness::Claude),
                false,
            ));
            let dropped = [r"C:\Users\me\a b.png", r"\\nas\x"];
            t.drop_files(&dropped, 2, 1);
            t.set_clipboard_item(png());
            t.driver.keys("ctrl-v");
            assert!(t.take_sent().is_empty());
            let events = t.take_events();
            let [TerminalEvent::SendFiles(sent), TerminalEvent::PasteImage(_)] = &events[..] else {
                panic!("{events:?}");
            };
            assert_eq!(*sent, dropped.map(PathBuf::from));
            t.update(|v, cx| v.paste_sent_files(&["/h/it's.png".to_owned(), "/h/b".to_owned()], cx));
            assert_eq!(t.take_sent(), [b"\x1b[200~/h/it\\'s.png /h/b \x1b[201~".to_vec()]);
        },
    );
}

#[test]
fn ac_term_10_a_middle_click_pastes_unless_the_program_takes_the_mouse() {
    case(
        "ac_term_10_a_middle_click_pastes_unless_the_program_takes_the_mouse",
        Some("AC-TERM-10"),
        "term-view",
        "interact",
        || {
            let mut t = open();
            t.set_clipboard("echo hi");
            t.click(MouseButton::Middle, 1, 1, 1);
            assert_eq!(
                t.take_sent(),
                [b"echo hi".to_vec()],
                "the clipboard (or Linux's primary selection)"
            );
            // A program that tracks the mouse gets the press instead; Shift keeps it the terminal's.
            t.feed("\x1b[?1000h\x1b[?1006h");
            t.click(MouseButton::Middle, 1, 1, 1);
            assert_eq!(t.take_sent(), [b"\x1b[<1;2;2M".to_vec(), b"\x1b[<1;2;2m".to_vec()]);
            let at = t.at(1, 1);
            t.press(MouseButton::Middle, at, 1, Modifiers::shift());
            assert_eq!(t.take_sent(), [b"echo hi".to_vec()]);
        },
    );
}

/// `Ctrl+C` with a selection copies it and clears it (Windows Terminal); without one it is the program's `^C`, and
/// `Ctrl+Shift+C` keeps copying (DECISIONS 2026-12-19).
#[test]
fn ac_term_10_ctrl_c_copies_a_selection_else_interrupts() {
    case(
        "ac_term_10_ctrl_c_copies_a_selection_else_interrupts",
        Some("AC-TERM-10"),
        "term-view",
        "interact",
        || {
            let mut t = open();
            t.feed("\x1b[?25lhello world");
            t.set_clipboard("before");
            t.driver.keys("ctrl-c");
            assert_eq!(t.take_sent(), [b"\x03".to_vec()], "no selection: ^C");
            assert_eq!(t.clipboard().as_deref(), Some("before"));
            super::select(&mut t, (0, 0), (4, 0));
            t.key_down("ctrl-c", false);
            assert!(t.take_sent().is_empty(), "a copy sends nothing");
            assert_eq!(t.clipboard().as_deref(), Some("hello"));
            // Held, the key repeats (Windows and Wayland flag it held, X11 with detectable autorepeat does not):
            // the copy cleared the selection, yet the repeats stay the copy until the key is released.
            t.key_down("ctrl-c", true);
            t.key_down("ctrl-c", false);
            assert!(t.take_sent().is_empty(), "a held copy never interrupts");
            t.key_up("ctrl-c");
            assert!(t.take_sent().is_empty(), "its release is swallowed too");
            // Released, the next Ctrl+C interrupts.
            t.driver.keys("ctrl-c");
            assert_eq!(t.take_sent(), [b"\x03".to_vec()]);
            super::select(&mut t, (6, 0), (10, 0));
            t.driver.keys("ctrl-shift-c");
            assert_eq!(t.clipboard().as_deref(), Some("world"));
            assert!(t.take_propagated().is_empty());
        },
    );
}

/// A path behind half a word stands apart from it, also where ConPTY takes keys as records (mode 9001).
#[test]
fn a_path_behind_a_word_has_a_space_before_it() {
    for mode in ["", "\x1b[?9001h"] {
        let mut t = open();
        t.feed(&format!("\x1b[?2004h{mode}"));
        let path = |t: &mut Term| {
            t.update(|v, cx| v.paste_image_path("/a.png", cx));
            t.take_sent().concat()
        };
        t.driver.keys("a t");
        t.take_sent();
        assert_eq!(path(&mut t), b"\x1b[200~ /a.png\x1b[201~", "{mode:?}");
        t.driver.keys("space");
        t.take_sent();
        assert_eq!(path(&mut t), b"\x1b[200~/a.png\x1b[201~", "{mode:?}");
    }
}
