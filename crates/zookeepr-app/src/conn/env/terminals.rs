//! An environment's terminals: the list as its core lists them and as its events change them, and what the app asks of
//! them.

use serde_json::{Value, json};
use zookeepr_proto::agent::{AGENT_SPAWN, AgentSpawn};
use zookeepr_proto::msg::{TERMINAL_CLOSE, TERMINAL_LIST, TERMINAL_NEW, TERMINAL_READ, TERMINAL_RESUME, TerminalInfo};
use zookeepr_proto::terminal::{TERMINAL_TO_WORKTREE, TERMINAL_UPDATE};

use super::{EnvConn, Pending, Place, Update};
use crate::vm::close::Subject;
use crate::vm::close_others::Beside;
use crate::vm::tabs::{PAGE, PEEK_ASKED};

/// How the user has one of his own programs: what `terminal.new` is told of its tab.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Dress {
    pub name: Option<String>,
    pub icon: Option<String>,
    pub color: Option<String>,
}

impl EnvConn {
    /// Whether `subject` is in none of its lists.
    pub fn lacks(&self, subject: Subject<'_>) -> bool {
        subject.gone(
            |id| id == PAGE || self.terminals.iter().any(|t| t.id.as_str() == id),
            |id| self.worktrees.iter().any(|w| w.id.as_str() == id),
            |id| self.projects.iter().any(|p| p.project.id.as_str() == id),
        )
    }

    /// Lists `info`: nothing to tell for a record that arrives equal. A terminal that was not running and now is, under
    /// the same id (a retried or resumed program), is relaunched: the daemon dropped the old program's streams, so
    /// nothing is attached to it.
    pub(super) fn upsert_terminal(&mut self, mut info: TerminalInfo, now: u64) -> Vec<Update> {
        // The record is whole and newer than any status held for it.
        self.pace.forget(info.id.as_str());
        self.commands.told(&info, now);
        let mut updates = vec![Update::Terminals];
        let known = self.terminals.iter_mut().find(|t| t.id == info.id);
        // An event does not tell the program in front: what the last list said of it holds until the next one.
        if let Some(slot) = known.as_ref().filter(|slot| slot.running && info.running) {
            info.foreground = info.foreground.or_else(|| slot.foreground.clone());
            if info.jobs.is_empty() {
                info.jobs.clone_from(&slot.jobs);
            }
            info.resumable |= slot.resumable;
        }
        match known {
            Some(slot) if *slot == info => return Vec::new(),
            Some(slot) => {
                let pin = (slot.pinned != info.pinned).then(|| info.id.as_str().to_owned());
                if !slot.running && info.running {
                    updates.push(Update::Relaunched(info.id.as_str().to_owned()));
                }
                *slot = info;
                if let Some(id) = pin {
                    pin_moved(&mut self.terminals, &id);
                }
            }
            None => {
                let pin = info.pinned.then(|| info.id.as_str().to_owned());
                self.terminals.push(info);
                if let Some(id) = pin {
                    pin_moved(&mut self.terminals, &id);
                }
            }
        }
        updates.extend(self.commands.next_due().map(Update::StatusDue));
        updates
    }

    /// The terminals as the core listed them: nothing held for the old list applies any more.
    pub(super) fn set_terminals(&mut self, list: Value, now: u64) -> Vec<Update> {
        self.pace.clear();
        if let Some(terminals) = self.records("terminal", list) {
            self.terminals = terminals;
            self.terminals_listed = true;
            self.reads_programs = false;
            self.commands.listed(&self.terminals, now);
        }
        let due = self.commands.next_due().map(Update::StatusDue);
        std::iter::once(Update::Terminals).chain(due).collect()
    }

    /// `terminal.new` of `argv` (empty: the default shell) in `cwd`, started at `grid` (cols, rows: the area it will
    /// show in, so it is not resized at once); the request id its answer names, `None` when nothing was sent.
    pub fn new_terminal(&mut self, cwd: Option<&str>, argv: &[String], grid: Option<(u16, u16)>) -> Option<u64> {
        self.new_program_terminal(cwd, argv, &Dress::default(), grid)
    }

    /// [`Self::new_terminal`] of one of the user's own programs.
    pub fn new_program_terminal(
        &mut self,
        cwd: Option<&str>,
        argv: &[String],
        dress: &Dress,
        grid: Option<(u16, u16)>,
    ) -> Option<u64> {
        let mut params = json!({});
        let given = [("icon", &dress.icon), ("color", &dress.color), ("program", &dress.name)];
        for (key, chosen) in given {
            if let Some(chosen) = chosen {
                params[key] = json!(chosen);
            }
        }
        if let Some(cwd) = cwd {
            params["cwd"] = json!(cwd);
        }
        if !argv.is_empty() {
            params["argv"] = json!(argv);
        }
        if let Some((cols, rows)) = grid {
            params["cols"] = json!(cols);
            params["rows"] = json!(rows);
        }
        let request = self.next_id;
        self.live_request(TERMINAL_NEW, params, Pending::TerminalNew { request })
            .then_some(request)
    }

    /// `terminal.list` before closing tab `id`: the answer refreshes every tab's foreground program and ends in
    /// [`Update::CloseChecked`], where the close confirmation is decided.
    pub fn check_close(&mut self, id: &str) -> bool {
        self.live_request(TERMINAL_LIST, json!({}), Pending::CloseCheck(id.to_owned()))
    }

    /// The last lines of terminal `id`, which end in [`Update::Peeked`].
    pub fn peek(&mut self, id: &str) {
        let params = json!({"id": id, "lines": PEEK_ASKED});
        self.live_request(TERMINAL_READ, params, Pending::Peek(id.to_owned()));
    }

    /// [`Self::check_close`] before the tabs beside one close; it ends in [`Update::OthersChecked`].
    pub fn check_close_others(&mut self, beside: Beside) -> bool {
        self.live_request(TERMINAL_LIST, json!({}), Pending::OthersCheck(beside))
    }

    /// Whether the core moves tabs to other worktrees: an older one would drop the wish in silence.
    pub fn moves_tabs(&self) -> bool {
        self.has_feature(TERMINAL_TO_WORKTREE)
    }

    /// `terminal.update {id, worktree}`; the core's `upsert` shows it there. False without a live connection.
    pub fn move_to_worktree(&mut self, terminal: &str, worktree: &str) -> bool {
        let params = json!({ "id": terminal, "worktree": worktree });
        self.live_request(TERMINAL_UPDATE, params, Pending::Fire(TERMINAL_UPDATE))
    }

    /// The new terminal `id` takes its place behind `beside`, here at once and in the core.
    pub fn place_beside(&mut self, id: &str, beside: &str) {
        if let Some(order) = place_beside(&mut self.terminals, id, beside) {
            let params = json!({ "id": id, "order": order });
            self.live_request(TERMINAL_UPDATE, params, Pending::Fire(TERMINAL_UPDATE));
        }
    }

    /// `terminal.close` as the user confirmed it (or for a program that ended): forced past the daemon's
    /// busy-agent guard (D44, AC-CLI-25). Kills the program and removes the tab.
    pub fn close_terminal(&mut self, id: &str) -> bool {
        self.live_request(
            TERMINAL_CLOSE,
            json!({ "id": id, "force": true }),
            Pending::Fire(TERMINAL_CLOSE),
        )
    }

    /// An unconfirmed `terminal.close`: the daemon refuses it while the tab's agent is busy.
    pub fn try_close(&mut self, id: &str) -> bool {
        let pending = Pending::Close {
            terminal: id.to_owned(),
        };
        self.live_request(TERMINAL_CLOSE, json!({ "id": id, "force": false }), pending)
    }

    /// `terminal.resume {id}`: the terminal's program starts again; its record follows as an upsert.
    pub fn resume_terminal(&mut self, id: &str) -> bool {
        self.live_request(TERMINAL_RESUME, json!({ "id": id }), Pending::Fire(TERMINAL_RESUME))
    }

    /// `agent.spawn` of `harness` in `place` (the core's default without one): a new agent tab the app shows
    /// itself, behind a pending tab; the request id its answer ([`Update::TerminalCreated`] or
    /// [`Update::TerminalNewFailed`]) names, `None` when nothing was sent.
    pub fn spawn_agent(&mut self, harness: &str, place: Option<Place<'_>>) -> Option<u64> {
        let mut params = AgentSpawn {
            harness: harness.to_owned(),
            ..AgentSpawn::default()
        };
        match place {
            Some(Place::Worktree(id)) => params.worktree = Some(id.to_owned()),
            Some(Place::Cwd(cwd)) => params.cwd = Some(cwd.to_owned()),
            None => {}
        }
        let params = serde_json::to_value(params).unwrap_or(Value::Null);
        let request = self.next_id;
        self.live_request(AGENT_SPAWN, params, Pending::AgentSpawn { request })
            .then_some(request)
    }
}

/// The core puts a tab that was pinned, is no more, or comes back pinned behind the pinned ones of its worktree; it does not
/// tell.
fn pin_moved(list: &mut Vec<TerminalInfo>, id: &str) {
    let Some(from) = list.iter().position(|t| t.id.as_str() == id) else {
        return;
    };
    let tab = list.remove(from);
    let here = |t: &TerminalInfo| t.worktree == tab.worktree;
    let behind = list.iter().rposition(|t| here(t) && t.pinned).map(|at| at + 1);
    let to = behind.or_else(|| list.iter().position(here)).unwrap_or(from);
    list.insert(to, tab);
}

/// Puts tab `id` behind `beside` in `list`, one that is not pinned behind the pinned ones in any case. Its new place among the tabs of its worktree, `None` where it has that place
/// already, or `beside` is of another worktree.
fn place_beside(list: &mut Vec<TerminalInfo>, id: &str, beside: &str) -> Option<usize> {
    let find = |list: &[TerminalInfo], id: &str| list.iter().position(|t| t.id.as_str() == id);
    let (from, to) = (find(list, id)?, find(list, beside)?);
    let worktree = list[from].worktree.clone();
    if from == to || list[to].worktree != worktree {
        return None;
    }
    let here = |list: &[TerminalInfo], id: &str| {
        let mut tabs = list.iter().filter(|t| t.worktree == worktree);
        tabs.position(|t| t.id.as_str() == id)
    };
    let before = here(list, id);
    let tab = list.remove(from);
    let behind = list.iter().rposition(|t| t.worktree == worktree && t.pinned);
    let to = find(list, beside)?.max(behind.filter(|_| !tab.pinned).unwrap_or(0));
    list.insert(to + 1, tab);
    here(list, id).filter(|order| Some(*order) != before)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_tab_goes_behind_the_one_it_was_opened_from() {
        // AC-TABS-38
        let tab = |id: u32, worktree: &str| -> TerminalInfo {
            serde_json::from_value(json!({
                "id": format!("t_{id:08x}"), "title": "sh", "env": "native", "cwd": worktree, "worktree": worktree,
                "kind": "shell", "running": true, "persistence": "durable",
            }))
            .expect("a terminal")
        };
        let list = || vec![tab(1, "/a"), tab(9, "/b"), tab(2, "/a"), tab(3, "/a"), tab(4, "/a")];
        let ids =
            |list: &[TerminalInfo]| -> Vec<char> { list.iter().filter_map(|t| t.id.as_str().chars().last()).collect() };
        let mut tabs = list();
        assert_eq!(place_beside(&mut tabs, "t_00000004", "t_00000001"), Some(1));
        assert_eq!(ids(&tabs), ['1', '4', '9', '2', '3']);
        let mut tabs = list();
        assert_eq!(place_beside(&mut tabs, "t_00000004", "t_00000003"), None, "it is there");
        assert_eq!(
            place_beside(&mut tabs, "t_00000004", "t_00000009"),
            None,
            "another worktree"
        );
        assert_eq!(place_beside(&mut tabs, "t_00000004", "t_00000077"), None);
        assert_eq!(ids(&tabs), ['1', '9', '2', '3', '4']);

        // AC-TABS-43: pinned to the front of its worktree, the next one behind it, and back behind the pinned ones.
        let pin = |tabs: &mut Vec<TerminalInfo>, id: &str, pinned| {
            let tab = tabs.iter_mut().find(|t| t.id.as_str() == id).expect("listed");
            tab.pinned = pinned;
            pin_moved(tabs, id);
        };
        pin(&mut tabs, "t_00000003", true);
        assert_eq!(ids(&tabs), ['3', '1', '9', '2', '4']);
        pin(&mut tabs, "t_00000004", true);
        assert_eq!(ids(&tabs), ['3', '4', '1', '9', '2']);
        pin(&mut tabs, "t_00000003", false);
        assert_eq!(ids(&tabs), ['4', '3', '1', '9', '2']);
        // One opened from a pinned tab stands behind them all.
        pin(&mut tabs, "t_00000003", true);
        assert_eq!(place_beside(&mut tabs, "t_00000002", "t_00000004"), Some(2));
        assert_eq!(ids(&tabs), ['4', '3', '2', '1', '9']);
    }
}
