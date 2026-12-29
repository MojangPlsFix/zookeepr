//! The terminal view's clipboard: copy, paste chords, middle-click paste, dropped files and the image paste's path.
//! The decisions are `vm/paste.rs`'s: what the clipboard pastes, the text's safety, the paths' quoting and WSL
//! translation, and the image route per harness.
//!
//! Derived from herdr-app src/terminal.rs (`copy`, `paste`, `paste_image`, `dropped`, `paste_paths`), Apache-2.0;
//! modified (see `ui/terminal_view.rs`).

use std::rc::Rc;

use gpui::{ClipboardEntry, ClipboardItem, Context, ExternalPaths, ImageFormat as GpuiFormat, Window};
use zookeepr_vt::input::{self, BRACKETED_PASTE, PasteError};

use super::{TerminalEvent, TerminalView, report};
use crate::ui::files::DraggedFile;
use crate::vm::input_hold::HeldInput;
use crate::vm::paste::{self, Clip, ImageFormat, ImageRoute, PasteKind, PasteTarget, ShellKind};

/// What the host says about the terminal a view shows, asked at each paste (the tab's harness and its core's
/// features change while it lives).
pub type TargetFn = Rc<dyn Fn() -> Option<PasteTarget>>;

/// A clipboard image the host is to put on the terminal's machine ([`TerminalEvent::PasteImage`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipImage {
    pub format: ImageFormat,
    pub bytes: Vec<u8>,
}

fn image_format(format: GpuiFormat) -> ImageFormat {
    match format {
        GpuiFormat::Png => ImageFormat::Png,
        GpuiFormat::Jpeg => ImageFormat::Jpeg,
        GpuiFormat::Gif => ImageFormat::Gif,
        GpuiFormat::Webp => ImageFormat::Webp,
        GpuiFormat::Bmp => ImageFormat::Bmp,
        GpuiFormat::Tiff => ImageFormat::Tiff,
        _ => ImageFormat::Other,
    }
}

/// The paths of `paths` as strings (a non-UTF-8 path loses its odd bytes; the paste refuses nothing for it).
fn path_strings(paths: &ExternalPaths) -> Vec<String> {
    paths.paths().iter().map(|p| p.to_string_lossy().into_owned()).collect()
}

impl TerminalView {
    /// The host's [`TargetFn`]; without one a paste targets this machine's shell and keeps images to the program.
    pub fn set_paste_target(&mut self, target: TargetFn) {
        self.paste_target = Some(target);
    }

    pub(super) fn target(&self) -> PasteTarget {
        self.paste_target.as_ref().and_then(|f| f()).unwrap_or_else(|| {
            let shell = if cfg!(windows) {
                ShellKind::PowerShell
            } else {
                ShellKind::Posix
            };
            PasteTarget {
                shell,
                wsl: None,
                server: None,
                harness: None,
                takes_files: false,
            }
        })
    }

    /// `edit.copy`: the selection's text to the clipboard (and, on Linux, the primary selection).
    pub fn copy(&mut self, cx: &mut Context<Self>) {
        match self.term.selection_format_alloc() {
            Ok(Some(text)) => {
                // GPUI has a primary selection on Linux only.
                #[cfg(target_os = "linux")]
                cx.write_to_primary(ClipboardItem::new_string(text.clone()));
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            Ok(None) => {}
            Err(e) => report(Err(e)),
        }
    }

    /// `edit.paste`: the clipboard's text, its copied files, or its image ([`paste::clip`]); false when nothing
    /// was pasted, so the chord goes to the program.
    pub fn paste(&mut self, cx: &mut Context<Self>) -> bool {
        match cx.read_from_clipboard() {
            Some(item) => self.paste_item(&item, cx),
            None => false,
        }
    }

    /// Pastes `item` as a paste chord would; false when it holds nothing this terminal pastes.
    pub fn paste_item(&mut self, item: &ClipboardItem, cx: &mut Context<Self>) -> bool {
        let entries = item.entries();
        let texts = entries.iter().filter_map(|e| match e {
            ClipboardEntry::String(s) => Some(s.text().as_str()),
            _ => None,
        });
        let files = entries
            .iter()
            .find_map(|e| match e {
                ClipboardEntry::ExternalPaths(p) => Some(p),
                _ => None,
            })
            .filter(|p| !p.paths().is_empty());
        let image = entries.iter().find_map(|e| match e {
            ClipboardEntry::Image(image) => Some(image),
            _ => None,
        });
        match paste::clip(texts, files.is_some(), image.is_some()) {
            Clip::Text(text) => self.paste_text(text, PasteKind::Text, false, cx),
            Clip::Files => {
                if let Some(files) = files {
                    self.drop_paths(files, cx);
                }
            }
            Clip::Image => {
                let target = self.target();
                // For a server the host says why when it is not connected: the program there has no clipboard to read.
                let put = target.server.is_some()
                    || paste::image_route(target.harness, target.takes_files) == ImageRoute::PastePath;
                let Some(image) = image.filter(|_| put) else {
                    return false;
                };
                cx.emit(TerminalEvent::PasteImage(ClipImage {
                    format: image_format(image.format),
                    bytes: image.bytes.clone(),
                }));
            }
            Clip::Nothing => return false,
        }
        true
    }

    /// A middle click the program did not take: the primary selection on Linux (the clipboard when it is empty, as
    /// under WSLg), the clipboard elsewhere.
    pub(super) fn middle_paste(&mut self, cx: &mut Context<Self>) {
        #[cfg(target_os = "linux")]
        if let Some(item) = cx.read_from_primary()
            && self.paste_item(&item, cx)
        {
            return;
        }
        self.paste(cx);
    }

    pub(super) fn drop_external(&mut self, paths: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.drop_paths(paths, cx);
    }

    /// A file of the sidebar, which is on the terminal's machine: the host knows its whole path there.
    pub(super) fn drop_file(&mut self, file: &DraggedFile, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        cx.emit(TerminalEvent::DropFile(file.path.clone()));
    }

    /// Copied files, or files dropped on the terminal (GPUI's external drop): their paths, which a server gets once it has
    /// the files.
    pub(super) fn drop_paths(&mut self, paths: &ExternalPaths, cx: &mut Context<Self>) {
        let target = self.target();
        if target.server.is_some() {
            cx.emit(TerminalEvent::SendFiles(paths.paths().to_vec()));
            return;
        }
        match crate::conn::paste_path::paths_paste(&path_strings(paths), &target) {
            Ok(text) => self.paste_text(text, PasteKind::Paths, false, cx),
            Err(refusal) => cx.emit(TerminalEvent::Refused(refusal.to_string())),
        }
    }

    /// The core wrote a pasted clipboard image to `path` on its machine: the path is pasted, no Enter.
    pub fn paste_image_path(&mut self, path: &str, cx: &mut Context<Self>) {
        match paste::put_path_text(path, &self.target()) {
            Ok(text) => self.paste_text(text, PasteKind::Paths, false, cx),
            Err(refusal) => cx.emit(TerminalEvent::Refused(refusal.to_string())),
        }
    }

    /// The files of a [`TerminalEvent::SendFiles`] are at `paths` on the terminal's machine: pasted as if they were
    /// dropped there.
    pub fn paste_sent_files(&mut self, paths: &[String], cx: &mut Context<Self>) {
        match paste::paths_text(paths, &self.target()) {
            Ok(text) => self.paste_text(text, PasteKind::Paths, false, cx),
            Err(refusal) => cx.emit(TerminalEvent::Refused(refusal.to_string())),
        }
    }

    /// Sends `text` the safety check refused, after the user confirmed it.
    pub fn paste_confirmed(&mut self, text: String, cx: &mut Context<Self>) {
        self.paste_text(text, PasteKind::Text, true, cx);
    }

    /// One paste, held during a paint like typed input and encoded against the mirror's bracketed-paste mode.
    pub(super) fn paste_text(&mut self, text: String, kind: PasteKind, allow_unsafe: bool, cx: &mut Context<Self>) {
        let held = self.input_hold.admit(HeldInput::Paste {
            text,
            kind,
            confirmed: allow_unsafe,
        });
        let Some(HeldInput::Paste { text, kind, confirmed }) = held else {
            return;
        };
        let bracketed = match self.term.mode(BRACKETED_PASTE) {
            Ok(on) => on,
            Err(e) => return report(Err(e)),
        };
        let text = match kind {
            PasteKind::Text => paste::sanitize_text(&text, bracketed),
            // A path behind half a word would be one word with it.
            PasteKind::Paths if self.in_word => format!(" {text}"),
            PasteKind::Paths => text,
        };
        if text.is_empty() && !bracketed {
            return;
        }
        let mut data = text.clone().into_bytes();
        let mut out = Vec::new();
        match input::encode_paste(&mut data, bracketed, confirmed, &mut out) {
            Ok(_) => report(self.send_typed(&out, cx)),
            Err(PasteError::Unsafe) => cx.emit(TerminalEvent::PasteRefused(text)),
            Err(PasteError::Vt(e)) => report(Err(e)),
        }
    }
}
