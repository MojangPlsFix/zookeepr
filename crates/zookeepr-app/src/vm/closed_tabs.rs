//! The rows of `Reopen closed tab…`: the closed tabs a core keeps, the last closed first.

use zookeepr_proto::closed::ClosedTab;
use zookeepr_proto::ids::TerminalId;

use crate::vm::new_worktree::age;
use crate::vm::notice::{Notice, NoticeKind};
use crate::vm::palette::{Group, Lead, Line, PaletteItem};
use crate::vm::tabs::Harness;

/// What a row's key starts with; the closed tab's id follows.
const ROW: &str = "closed:";
/// What the window says when there is nothing to list.
pub const NOTHING: &str = "There is no closed tab to reopen.";

/// What it says of a tab opened again in the folder `worktree`, which does not show.
pub fn open_in(worktree: &str) -> String {
    let name = worktree.rsplit(['/', '\\']).next().unwrap_or(worktree);
    format!("The closed tab is open again in {name}.")
}

/// What it says when the list came while the user was at something else.
pub const NOT_SHOWN: &str = "The closed tabs were not listed, because you are at something else.";

/// The notice for a tab the core did not open again.
pub fn refused(message: &str) -> Notice {
    Notice::new(NoticeKind::Error, format!("Could not reopen the tab: {message}"))
}

/// The rows of `tabs` at `now_ms`: the tab's title, its folder below, and how long ago it was closed.
pub fn items(tabs: &[ClosedTab], now_ms: u64) -> Vec<PaletteItem> {
    let row = |tab: &ClosedTab| {
        let mut item = PaletteItem::new(format!("{ROW}{}", tab.id.as_str()), tab.title.clone());
        item.group = Group::Choices;
        let harness = tab.harness.as_deref().map(Harness::of_key);
        item.lead = Lead::Own(harness.unwrap_or(Harness::Shell).icon(), tab.style.clone());
        item.second = Some(Line {
            mono: std::iter::once(0..tab.cwd.len()).collect(),
            text: tab.cwd.clone().into(),
        });
        item.end = Some(age(now_ms, tab.closed_ms).into());
        item
    };
    tabs.iter().map(row).collect()
}

/// The tab a row's key names.
pub fn of_row(key: &str) -> Option<TerminalId> {
    key.strip_prefix(ROW)?.parse().ok()
}

#[cfg(test)]
mod tests {
    use zookeepr_proto::model::Style;

    use super::*;

    #[test]
    fn a_tab_opened_elsewhere_names_its_folder() {
        for path in ["/home/me/shop", "C:\\work\\shop", "shop"] {
            assert_eq!(open_in(path), "The closed tab is open again in shop.");
        }
    }

    #[test]
    fn a_row_names_its_tab_and_says_when_it_was_closed() {
        // AC-TABS-33
        let tab = |id: u32, harness: Option<&str>| ClosedTab {
            id: TerminalId::from_u32(id),
            title: "api".into(),
            cwd: "/w/api".into(),
            worktree: "/w".into(),
            harness: harness.map(str::to_owned),
            closed_ms: 1_000,
            off_list: false,
            style: Style::default(),
        };
        let rows = items(&[tab(1, Some("claude")), tab(2, None)], 1_000 + 7_200_000);
        assert_eq!(of_row(&rows[0].id), Some(TerminalId::from_u32(1)));
        assert_eq!(rows[0].end.as_deref(), Some("2h"));
        assert_eq!(rows[0].lead, Lead::Own(Harness::Claude.icon(), Style::default()));
        assert_eq!(rows[1].lead, Lead::Own(Harness::Shell.icon(), Style::default()));
        assert_eq!(of_row("wt:w_1"), None);
    }
}
