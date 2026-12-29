//! What the root does for the terminal in front beyond keys and paste: clearing it, the files its text names, the menu of a
//! link, and the word that something was copied.

use gpui::{ClipboardItem, Context, Window};
use zookeepr_proto::terminal::LocatedFile;

use super::RootView;
use crate::vm::links::{self, Opens};
use crate::vm::palette::{Group, Line, Mode, Palette, PaletteItem};

/// `terminal.clear`, `Ctrl+Shift+L`.
pub(super) const TERMINAL_CLEAR: &str = "terminal.clear";

/// The rows of a link's menu: what a click does, and the copy.
const OPEN_ADDRESS: &str = "link:open:";
const COPY_ADDRESS: &str = "link:copy:";
const OPEN_FILE: &str = "link:file:";
const COPY_PATH: &str = "link:path:";

/// The menu of what `opens`: each row's id carries what it is about.
fn menu(opens: &Opens) -> [PaletteItem; 2] {
    let row = |id: String, title: &'static str| PaletteItem::new(id, title).group(Group::Choices);
    let told = |text: String| Line {
        mono: std::iter::once(0..text.len()).collect(),
        text: text.into(),
    };
    let (mut open, copy, leads) = match opens {
        Opens::Address(url) => (
            row(format!("{OPEN_ADDRESS}{url}"), "Open link"),
            row(format!("{COPY_ADDRESS}{url}"), "Copy link"),
            links::told(url),
        ),
        Opens::File { path, line } => {
            let line = line.unwrap_or_default();
            let place = if line > 0 {
                format!("{path}:{line}")
            } else {
                path.clone()
            };
            (
                row(format!("{OPEN_FILE}{line}:{path}"), "Open file"),
                row(format!("{COPY_PATH}{path}"), "Copy path of file"),
                place,
            )
        }
    };
    open.second = Some(told(leads));
    [open, copy]
}

impl RootView {
    /// The running terminal in front, which a page may cover.
    fn clear_target(&self) -> Option<&str> {
        let s = self.session.as_ref().filter(|s| s.env().clears())?;
        let id = s.active.as_deref().filter(|_| !self.terminal_covered())?;
        let info = s.env().terminals.iter().find(|t| t.id.as_str() == id)?;
        info.running.then_some(id)
    }

    pub(super) fn can_clear(&self) -> bool {
        self.clear_target().is_some()
    }

    /// The core takes the history away and what stands above the prompt; every window that shows the terminal follows.
    pub(super) fn clear_terminal(&mut self, cx: &mut Context<Self>) {
        let id = self.clear_target().map(str::to_owned);
        if let Some(view) = id.as_deref().and_then(|id| self.terminal_view(id)) {
            view.update(cx, |view, cx| view.deselect(cx));
        }
        if let Some((id, s)) = id.zip(self.session.as_mut()) {
            let at = s.selected;
            s.envs[at].clear(&id);
        }
    }

    /// Terminal `tab` shows `names`: its core is asked which file one of them stands for.
    pub(super) fn locate(&mut self, tab: &str, names: Vec<String>) {
        let conns = self.session.iter_mut().flat_map(|s| s.envs.iter_mut());
        let mut of_tab = conns.filter(|conn| conn.shows_files() && conn.terminals.iter().any(|t| t.id.as_str() == tab));
        if let Some(conn) = of_tab.next() {
            conn.locate(tab, names);
        }
    }

    pub(super) fn located(&self, tab: &str, names: Vec<String>, file: Option<LocatedFile>, cx: &mut Context<Self>) {
        if let Some(view) = self.terminal_view(tab) {
            view.update(cx, |view, cx| view.located(names, file, cx));
        }
    }

    pub(super) fn open_link_menu(&mut self, opens: &Opens, window: &mut Window, cx: &mut Context<Self>) {
        let title = match opens {
            Opens::Address(_) => "Link",
            Opens::File { .. } => "File",
        };
        self.open_palette(Palette::open(Mode::Pick(title), menu(opens).into()), window, cx);
    }

    /// A row of [`RootView::open_link_menu`]; false for any other.
    pub(super) fn link_pick(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(url) = key.strip_prefix(OPEN_ADDRESS) {
            cx.open_url(url);
        } else if let Some(url) = key.strip_prefix(COPY_ADDRESS) {
            self.copy_text(url.to_owned(), cx);
        } else if let Some((line, path)) = key.strip_prefix(OPEN_FILE).and_then(|rest| rest.split_once(':')) {
            let line = line.parse().ok().filter(|line| *line > 0);
            self.open_file(path, line, true, window, cx);
        } else if let Some(path) = key.strip_prefix(COPY_PATH) {
            let whole = self.whole_path(path, cx).map(|(_, whole)| whole);
            self.copy_text(whole.unwrap_or_else(|| path.to_owned()), cx);
        } else {
            return false;
        }
        true
    }

    /// `text` is on the clipboard, and the pill says so.
    fn copy_text(&mut self, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.show_copied(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_menu_opens_and_copies_and_says_where_it_leads() {
        let rows = |opens: Opens| {
            menu(&opens).map(|row| {
                (
                    row.title.to_string(),
                    row.id.to_string(),
                    row.second.map(|line| line.text.to_string()),
                )
            })
        };
        let row =
            |title: &str, id: &str, second: Option<&str>| (title.to_owned(), id.to_owned(), second.map(str::to_owned));
        let url = "https://a.example/x";
        assert_eq!(
            rows(Opens::Address(url.into())),
            [
                row("Open link", "link:open:https://a.example/x", Some(url)),
                row("Copy link", "link:copy:https://a.example/x", None)
            ]
        );
        let file = |line| Opens::File {
            path: "src/a.rs".into(),
            line,
        };
        assert_eq!(
            rows(file(Some(12))),
            [
                row("Open file", "link:file:12:src/a.rs", Some("src/a.rs:12")),
                row("Copy path of file", "link:path:src/a.rs", None)
            ]
        );
        assert_eq!(
            rows(file(None))[0],
            row("Open file", "link:file:0:src/a.rs", Some("src/a.rs"))
        );
    }
}
