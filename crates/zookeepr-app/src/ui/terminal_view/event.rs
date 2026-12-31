//! What a terminal view asks of the window it is in.

use std::path::PathBuf;

use super::ClipImage;
use crate::vm::links::Opens;

/// What the view tells its host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalEvent {
    /// A paste the safety check refused (line breaks without bracketed paste); nothing was sent. The host may
    /// confirm it with [`super::TerminalView::paste_confirmed`].
    PasteRefused(String),
    /// A clipboard image to put on the terminal's machine; the host pastes the path it gets back with
    /// [`super::TerminalView::paste_image_path`].
    PasteImage(ClipImage),
    /// Copied or dropped files of this computer for a terminal on a server; the host sends them and pastes their paths
    /// there with [`super::TerminalView::paste_sent_files`].
    SendFiles(Vec<PathBuf>),
    /// What was asked for and does not happen, to show with its reason: a dropped file another distro holds, a link to the
    /// server the terminal is on.
    Refused(String),
    /// A click with Ctrl on this `http` or `https` address: the host opens it in the browser.
    OpenLink(String),
    /// Text of the terminal is on the clipboard, or another program kept that.
    Copied(bool),
    /// Which file one of these texts stands for, the most likely first; [`super::TerminalView::located`] takes the answer.
    Locate(Vec<String>),
    /// A click with Ctrl on the name of a file of the worktree, with the line that stands with it.
    OpenFile { path: String, line: Option<u32> },
    /// A right click on a link.
    LinkMenu(Opens),
    /// A file of the worktree was dropped here.
    DropFile(String),
    /// `Ctrl+wheel`: this many terminal zoom steps (positive zooms in); the host owns the level.
    Zoom(i32),
}
