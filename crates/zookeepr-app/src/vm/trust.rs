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
    Show,
    /// Its tab gets a mark: the focus would catch what the user types elsewhere.
    Mark,
}

/// How often a server shows a tab: in between, the user types in any other in peace.
pub const SHOW_EVERY_MS: u64 = 30_000;

/// Where the user is when a program asks to be shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    /// The program's environment is selected.
    pub selected: bool,
    /// Something is open over the terminal: a question of `ssh`, a dialog, the palette, a page.
    pub covered: bool,
}

/// When a server last showed one of its tabs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shows(Option<u64>);

impl Shows {
    /// Whether a server would be shown its tab now: it is selected, nothing is open and it did not show one lately.
    fn free(&self, place: Place, now_ms: u64) -> bool {
        let lately = self.0.is_some_and(|at| now_ms.saturating_sub(at) < SHOW_EVERY_MS);
        place.selected && !place.covered && !lately
    }

    /// Whether a program of an environment, a `server` or not, may be considered for the front at all: a server's that
    /// only gets a mark never waits for the user to stop typing, so it takes nobody's place there.
    pub fn may_wait(&self, server: bool, place: Place, now_ms: u64) -> bool {
        !server || self.free(place, now_ms)
    }

    /// A program of an environment, a `server` or not, asks to be shown at `now_ms` while the user is at `place`.
    pub fn asked(&mut self, server: bool, place: Place, now_ms: u64) -> Asked {
        if !server {
            return Asked::Show;
        }
        if !self.free(place, now_ms) {
            return Asked::Mark;
        }
        self.0 = Some(now_ms);
        Asked::Show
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

/// The time (Unix ms) a server gave under `key`, as it is taken at `now_ms`: nothing has happened after now.
pub fn time(key: &str, claimed: u64, now_ms: u64) -> u64 {
    match key {
        "since_ms" | "last_active_ms" | "first_ms" | "last_ms" | "checked_ms" | "checked_at_ms" | "observed_at_ms" => {
            claimed.min(now_ms)
        }
        _ => claimed,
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
    /// When server `env` may raise the next one: at once, or when the first of those it has raised no longer counts.
    pub fn next(&self, env: &str) -> u64 {
        self.0
            .get(env)
            .filter(|(left, _)| *left == 0)
            .map_or(0, |(_, since)| since + RATE_LIMIT_MS)
    }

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
/// native core, whose git would open it and sign in there. One that runs `windows` has drive paths, and never a share: its
/// core completes none.
pub fn own_path(path: &str, windows: bool) -> bool {
    if windows {
        let rest = match path.as_bytes() {
            [drive, b':', b'\\' | b'/', rest @ ..] if drive.is_ascii_alphabetic() => rest,
            [b'~', rest @ ..] => rest,
            _ => return false,
        };
        return !rest.contains(&b':') && !path.contains(char::is_control);
    }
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

    /// The focus catches what the user types: a server gets it only where the user is on that server with nothing open,
    /// and not again while he may be typing in another of its tabs.
    #[test]
    fn a_server_shows_a_tab_only_where_the_user_is_and_not_all_the_time() {
        let at = |selected, covered| Place { selected, covered };
        let (here, away) = (at(true, false), at(false, false));
        let mut shows = Shows::default();
        for place in [here, away, at(true, true)] {
            assert_eq!(shows.asked(false, place, 0), Asked::Show, "this computer's own");
            assert_eq!(shows.asked(false, place, 1), Asked::Show);
        }
        assert_eq!(shows.asked(true, away, 5), Asked::Mark);
        assert_eq!(shows.asked(true, at(true, true), 6), Asked::Mark);
        assert_eq!(
            shows.asked(true, here, 10),
            Asked::Show,
            "what was refused does not count"
        );
        assert_eq!(shows.asked(true, here, 10 + SHOW_EVERY_MS - 1), Asked::Mark);
        assert_eq!(shows.asked(true, here, 10 + SHOW_EVERY_MS), Asked::Show);
    }

    /// One tab waits for the user to stop typing. A server's that would only be marked does not take that place from a tab
    /// of this computer; asking whether it may wait shows nothing.
    #[test]
    fn a_server_waits_for_the_front_only_where_it_would_be_shown() {
        let at = |selected, covered| Place { selected, covered };
        let here = at(true, false);
        let mut shows = Shows::default();
        for place in [here, at(false, false), at(true, true)] {
            assert!(shows.may_wait(false, place, 0), "this computer's own: {place:?}");
            assert_eq!(shows.may_wait(true, place, 0), place == here, "a server's: {place:?}");
        }
        assert_eq!(shows.asked(true, here, 0), Asked::Show);
        assert!(!shows.may_wait(true, here, SHOW_EVERY_MS - 1));
        assert!(shows.may_wait(true, here, SHOW_EVERY_MS));
        assert!(shows.may_wait(false, here, 1));
    }

    #[test]
    fn nothing_a_server_tells_happened_after_now() {
        for key in [
            "since_ms",
            "last_active_ms",
            "first_ms",
            "last_ms",
            "checked_ms",
            "checked_at_ms",
            "observed_at_ms",
        ] {
            assert_eq!((time(key, 7, 200), time(key, 201, 200)), (7, 200), "{key}");
        }
        for key in ["resets_at_ms", "seq"] {
            assert_eq!(time(key, 900, 200), 900, "{key}");
        }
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
            assert!(own_path(own, false), "{own}");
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
            assert!(!own_path(not, false), "{not:?}");
        }
        for own in [r"C:\Users\u", "d:/src", "~", r"~\src", "~/src"] {
            assert!(own_path(own, true), "{own}");
        }
        for not in [
            r"\\evil\share",
            "//evil/share",
            r"\??\UNC\evil",
            "/home/u",
            "1:/x",
            "C:",
            "C:x",
            r"C:\a:b",
            "C:\\a\nb",
            "src",
            "",
        ] {
            assert!(!own_path(not, true), "{not:?}");
        }
    }
}
