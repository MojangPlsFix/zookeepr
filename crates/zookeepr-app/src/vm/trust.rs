//! What a core may bring about on this computer (DECISIONS "Linux servers over SSH"). The native core and a distro's
//! belong to the PC's user. A server may be shared, or taken over: what it sends is shown and decides nothing here.

use std::collections::HashMap;

use zookeepr_proto::model::EnvId;

use crate::vm::attention::RATE_LIMIT_MS;
use crate::vm::tabs::TabStatus;

/// Whether environment `env` is a server, or none this build knows: neither is ever taken for this computer.
pub fn is_server(env: &str) -> bool {
    !matches!(env.parse(), Ok(EnvId::Native | EnvId::Wsl(_)))
}

/// What a program's request to be shown (`focus_requested`) does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    /// The window comes to the front with its tab.
    Raise,
    /// Its tab shows, in the window as it is.
    Show,
    /// Its tab gets a mark: the focus would catch what the user types elsewhere.
    Mark,
}

/// When a server last raised the window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Raised(Option<u64>);

impl Raised {
    /// A program of an environment, a `server` or not and `selected` or not, asks to be shown at `now_ms`. A server
    /// raises the window once in [`RATE_LIMIT_MS`] at most, so that the user can always leave it.
    pub fn asked(&mut self, server: bool, selected: bool, now_ms: u64) -> Asked {
        if !server {
            return Asked::Raise;
        }
        if !selected {
            return Asked::Mark;
        }
        if self.0.is_some_and(|at| now_ms.saturating_sub(at) < RATE_LIMIT_MS) {
            return Asked::Show;
        }
        self.0 = Some(now_ms);
        Asked::Raise
    }
}

/// What the glyph of a tab shows that `asked` to be shown and was not seen since: a result to look at, unless its
/// agent already has something to say.
pub fn marked(status: Option<TabStatus>, asked: bool) -> Option<TabStatus> {
    match status {
        None | Some(TabStatus::Idle) if asked => Some(TabStatus::Done),
        status => status,
    }
}

/// How many notifications a server may raise at once; one more follows every [`RATE_LIMIT_MS`]. Ten agents that finish
/// together are all told, and nobody reads more than that.
pub const NOTIFY_BURST: u64 = 10;

/// The notifications each server may still raise. The limit per terminal is no limit for a server, which can invent
/// terminals.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NotifyBudget(HashMap<String, (u64, u64)>);

impl NotifyBudget {
    /// Whether server `env` may raise one at `now_ms`, which is then taken from what it has left.
    pub fn take(&mut self, env: &str, now_ms: u64) -> bool {
        let (left, since) = self.0.get(env).copied().unwrap_or((NOTIFY_BURST, now_ms));
        let more = now_ms.saturating_sub(since) / RATE_LIMIT_MS;
        let (left, since) = if left.saturating_add(more) >= NOTIFY_BURST {
            (NOTIFY_BURST, now_ms)
        } else {
            (left + more, since + more * RATE_LIMIT_MS)
        };
        self.0.insert(env.to_owned(), (left.saturating_sub(1), since));
        left > 0
    }
}

/// The largest grid a paint makes a mirror for: a cell of 4 x 4 pixels on an 8K screen. A mirror takes its memory at
/// once, for 65535 x 65535 cells more than any computer has.
pub const GRID_MAX: (u16, u16) = (2048, 1024);

/// The grid of a mirror for a paint of `cols` x `rows`.
pub fn grid(cols: u16, rows: u16) -> (u16, u16) {
    (cols.min(GRID_MAX.0), rows.min(GRID_MAX.1))
}

/// A folder a server names for the add-project step, as its own path. Typed here, a share or a drive path goes to the
/// native core, whose git would open it and sign in there.
pub fn own_path(path: &str) -> bool {
    let absolute = path.starts_with('/') && !path.starts_with("//");
    (absolute || path.starts_with('~')) && !path.contains(|c: char| c == '\\' || c.is_control())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_this_computers_cores_are_trusted() {
        assert!(!is_server("native") && !is_server("wsl:Ubuntu"));
        for id in ["ssh:build", "ssh:", "wsl:", "vm:x", ""] {
            assert!(is_server(id), "{id:?}");
        }
    }

    /// The focus catches what the user types: a server gets it only while the user is on that server.
    #[test]
    fn a_server_raises_the_window_only_while_it_is_selected() {
        let mut raised = Raised::default();
        for selected in [true, false] {
            assert_eq!(raised.asked(false, selected, 0), Asked::Raise, "this computer's own");
            assert_eq!(raised.asked(false, selected, 1), Asked::Raise);
        }
        assert_eq!(raised.asked(true, false, 5), Asked::Mark);
        assert_eq!(raised.asked(true, true, 10), Asked::Raise);
        assert_eq!(raised.asked(true, true, 10 + RATE_LIMIT_MS - 1), Asked::Show);
        assert_eq!(raised.asked(true, false, 10 + RATE_LIMIT_MS), Asked::Mark);
        assert_eq!(raised.asked(true, true, 10 + RATE_LIMIT_MS), Asked::Raise);
    }

    #[test]
    fn a_mark_hides_nothing_its_agent_says() {
        use TabStatus::*;
        for quiet in [None, Some(Idle)] {
            assert_eq!(marked(quiet, true), Some(Done));
            assert_eq!(marked(quiet, false), quiet);
        }
        for status in [Working, Blocked, Done, Error, Resuming] {
            assert_eq!(marked(Some(status), true), Some(status));
        }
    }

    #[test]
    fn a_server_has_ten_notifications_and_then_one_in_five_seconds() {
        let mut budget = NotifyBudget::default();
        let taken = |budget: &mut NotifyBudget, env: &str, now: u64| (0..50).filter(|_| budget.take(env, now)).count();
        assert_eq!(taken(&mut budget, "ssh:a", 1_000), 10);
        assert_eq!(taken(&mut budget, "ssh:b", 1_000), 10, "each server has its own");
        assert_eq!(taken(&mut budget, "ssh:a", 5_999), 0);
        assert_eq!(taken(&mut budget, "ssh:a", 6_000), 1);
        assert_eq!(taken(&mut budget, "ssh:a", 17_000), 2, "11 s: two");
        assert_eq!(
            taken(&mut budget, "ssh:a", 21_000),
            1,
            "and the second left over counts"
        );
        assert_eq!(taken(&mut budget, "ssh:a", 10_000_000), 10, "never more than at first");
    }

    #[test]
    fn a_paint_never_asks_for_more_than_a_screen_holds() {
        assert_eq!(grid(80, 24), (80, 24));
        assert_eq!(grid(u16::MAX, 24), (2048, 24));
        assert_eq!(grid(80, u16::MAX), (80, 1024));
    }

    #[test]
    fn a_server_completes_only_its_own_paths() {
        for own in ["/home/u", "/", "~/src", "~"] {
            assert!(own_path(own), "{own}");
        }
        for not in [
            r"\\evil\share",
            "//evil/share",
            r"C:\x",
            "C:/x",
            r"/\evil\share",
            "/a\nb",
            "src",
            "",
        ] {
            assert!(!own_path(not), "{not:?}");
        }
    }
}
