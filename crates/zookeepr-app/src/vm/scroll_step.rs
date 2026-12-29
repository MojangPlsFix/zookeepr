//! Scrolling the visible terminal by keyboard or palette (AC-KEY-16, AC-TERM-13).

use crate::vm::keymap::Keymap;
use zookeepr_vt::{
    input::{Key, KeyEvent, Mods},
    text::Scroll,
};

/// `copy.term_newest`: the button to the newest line.
pub const NEWEST: &str = "Newest";

/// The button's tooltip, with the chord of the action it runs.
pub fn newest_tip(keymap: &Keymap) -> String {
    let tip = "Scroll to bottom";
    match keymap.chord_for("scroll.bottom") {
        Some(chord) => format!("{tip}  {chord}"),
        None => tip.to_owned(),
    }
}

/// A scroll of the visible terminal by keyboard or palette (`scroll.*` actions). Over the scrollback it moves the
/// mirror's viewport only and sends nothing, whatever modes the program set. The alternate screen has no scrollback:
/// the program there scrolls itself and gets [`ScrollStep::program_key`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollStep {
    PageUp,
    PageDown,
    Top,
    Bottom,
    PreviousPrompt,
    NextPrompt,
}

impl ScrollStep {
    /// The step action `id` stands for.
    pub fn from_action(id: &str) -> Option<ScrollStep> {
        Some(match id {
            "scroll.page_up" => ScrollStep::PageUp,
            "scroll.page_down" => ScrollStep::PageDown,
            "scroll.top" => ScrollStep::Top,
            "scroll.bottom" => ScrollStep::Bottom,
            "scroll.prompt_prev" => ScrollStep::PreviousPrompt,
            "scroll.prompt_next" => ScrollStep::NextPrompt,
            _ => return None,
        })
    }

    /// The viewport scroll on a terminal `rows` high. A page keeps one line of the page before in view.
    pub fn viewport(self, rows: u16) -> Scroll {
        let page = isize::try_from(rows.saturating_sub(1).max(1)).unwrap_or(isize::MAX);
        match self {
            ScrollStep::PageUp => Scroll::Delta(-page),
            ScrollStep::PageDown => Scroll::Delta(page),
            ScrollStep::Top => Scroll::Top,
            ScrollStep::Bottom => Scroll::Bottom,
            ScrollStep::PreviousPrompt => Scroll::Prompt(-1),
            ScrollStep::NextPrompt => Scroll::Prompt(1),
        }
    }

    /// The key a program on the alternate screen scrolls by: Claude Code and omp in fullscreen, vim and less all
    /// page by these. `None` for the prompt jumps, which no key stands for in every program.
    pub fn program_key(self) -> Option<KeyEvent<'static>> {
        let (key, mods) = match self {
            ScrollStep::PageUp => (Key::PageUp, Mods::NONE),
            ScrollStep::PageDown => (Key::PageDown, Mods::NONE),
            ScrollStep::Top => (Key::Home, Mods::CTRL),
            ScrollStep::Bottom => (Key::End, Mods::CTRL),
            ScrollStep::PreviousPrompt | ScrollStep::NextPrompt => return None,
        };
        Some(KeyEvent {
            mods,
            ..KeyEvent::press(key)
        })
    }
}
