//! List replies keep the order of the events (AC-PROTO-47). A list is built outside the registry lock (the lock
//! order never takes a terminal's locks under it), so an event published meanwhile reaches the client first and
//! would then be overwritten by the older row. A [`Watch`] sees the events that touch the list while it is built:
//! none, and the reply is queued as it is; some, and it is built again. A core that publishes all the time must not
//! starve a list, so build [`LIST_BUILDS`] is queued whatever came in, followed at once by the touching events
//! published since the build before it ended, under new `seq`s: applied in order, they end at the newest values.
//!
//! A reply carrying one record the client upserts ([`RecordReply`]) keeps the order the same way: the record is read
//! again when the reply is queued, under the watch of what changes it.

use std::sync::{Mutex, PoisonError};

use serde_json::Value;
use zookeepr_proto::msg::{EventBody, RecordKind};

use super::dispatch::ProjectOp;

/// The most times one list reply is built.
pub const LIST_BUILDS: u32 = 3;

/// A reply made of rows that events also carry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum List {
    /// `terminal.list`.
    Terminals,
    /// `agent.list`: terminals with their project and worktree.
    Agents,
    /// `project.list`: projects with their worktrees' metadata.
    Projects,
    /// `worktree.list`: worktrees with their terminals.
    Worktrees,
    /// `usage.show`.
    Usage,
}

impl List {
    /// Whether `body` changes what a row of this list holds. The other events (`activity`, `notify`, the `core`
    /// banner, …) carry nothing a row does.
    fn touched_by(self, body: &EventBody) -> bool {
        match body {
            EventBody::Upsert { kind, .. } | EventBody::Remove { kind, .. } => match self {
                List::Terminals => *kind == RecordKind::Terminal,
                List::Projects => *kind != RecordKind::Terminal,
                List::Agents | List::Worktrees => true,
                List::Usage => false,
            },
            EventBody::Status { .. } => matches!(self, List::Terminals | List::Agents),
            EventBody::UsageChanged { .. } => self == List::Usage,
            _ => false,
        }
    }
}

/// A reply whose `ok` value holds a record the client upserts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordReply {
    /// `terminal.new`: the value is the terminal.
    NewTerminal,
    /// `agent.spawn`: its `terminal`.
    SpawnedAgent,
    /// `project.add` and `project.clone`: the value is the project.
    AddedProject,
    /// `worktree.create` (its reply and its `op.done`): its `worktree`.
    CreatedWorktree,
    /// `worktree.hide`: the value is the worktree.
    HiddenWorktree,
}

impl RecordReply {
    /// The record reply a `project.*` / `worktree.*` request has, if any.
    pub fn of(op: &ProjectOp) -> Option<RecordReply> {
        match op {
            ProjectOp::Add(_) => Some(RecordReply::AddedProject),
            ProjectOp::WorktreeHide(..) => Some(RecordReply::HiddenWorktree),
            _ => None,
        }
    }

    pub fn kind(self) -> RecordKind {
        match self {
            RecordReply::NewTerminal | RecordReply::SpawnedAgent => RecordKind::Terminal,
            RecordReply::AddedProject => RecordKind::Project,
            RecordReply::CreatedWorktree | RecordReply::HiddenWorktree => RecordKind::Worktree,
        }
    }

    /// The JSON pointer to the record in the `ok` value.
    pub fn pointer(self) -> &'static str {
        match self {
            RecordReply::SpawnedAgent => "/terminal",
            RecordReply::CreatedWorktree => "/worktree",
            RecordReply::NewTerminal | RecordReply::AddedProject | RecordReply::HiddenWorktree => "",
        }
    }

    /// The test hold point between the reply being made and queued: the name of the method, or of the event that
    /// repeats the reply (`worktree.create` already holds before it touches git).
    pub fn hold(self) -> &'static str {
        match self {
            RecordReply::NewTerminal => "terminal.new",
            RecordReply::SpawnedAgent => "agent.spawn",
            RecordReply::AddedProject => "project.add",
            RecordReply::CreatedWorktree => "op.done",
            RecordReply::HiddenWorktree => "worktree.hide",
        }
    }

    /// What is watched while the record is read: the events that change it.
    pub fn watched(self) -> List {
        match self {
            RecordReply::NewTerminal | RecordReply::SpawnedAgent => List::Terminals,
            RecordReply::AddedProject | RecordReply::CreatedWorktree | RecordReply::HiddenWorktree => List::Projects,
        }
    }
}

/// Puts the record `now` in a reply's `slot`, keeping `focused`, `focus` and `cloned`, what a reply adds to its record.
pub fn splice(slot: &mut Value, mut now: Value) {
    if let Some(fields) = now.as_object_mut() {
        for key in ["focused", "focus", "cloned"] {
            if let Some(added) = slot.get(key) {
                fields.insert(key.to_owned(), added.clone());
            }
        }
    }
    *slot = now;
}

/// One list being built: the events that touched it since its last build.
pub struct Watch {
    list: List,
    missed: Mutex<Vec<EventBody>>,
}

impl Watch {
    pub fn new(list: List) -> Watch {
        Watch {
            list,
            missed: Mutex::default(),
        }
    }

    /// `body` was published.
    pub fn saw(&self, body: &EventBody) {
        if self.list.touched_by(body) {
            self.lock().push(body.clone());
        }
    }

    /// Build number `built` (from 1) is done, for a client that gets events or not (`subscribed`: one that gets
    /// none has no order to keep). `None`: build again. `Some(events)`: queue this build, then `events`.
    pub fn settle(&self, built: u32, subscribed: bool) -> Option<Vec<EventBody>> {
        let missed = std::mem::take(&mut *self.lock());
        if !subscribed {
            return Some(Vec::new());
        }
        (missed.is_empty() || built >= LIST_BUILDS).then_some(missed)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<EventBody>> {
        self.missed.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use zookeepr_proto::ids::TerminalId;

    use super::*;

    const ALL: [List; 5] = [
        List::Terminals,
        List::Agents,
        List::Projects,
        List::Worktrees,
        List::Usage,
    ];

    #[test]
    fn each_event_touches_the_lists_whose_rows_it_changes() {
        use List::{Agents, Projects, Terminals, Usage, Worktrees};
        let upsert = |kind| EventBody::Upsert {
            kind,
            value: Value::Null,
        };
        let remove = |kind| EventBody::Remove {
            kind,
            id: String::new(),
        };
        let terminal = TerminalId::from_u32(1);
        let status = EventBody::Status {
            terminal: terminal.clone(),
            status: Value::Null,
        };
        let usage = EventBody::UsageChanged {
            env: String::new(),
            readings: Value::Null,
        };
        let cases: [(EventBody, &[List]); 9] = [
            (upsert(RecordKind::Terminal), &[Terminals, Agents, Worktrees]),
            (remove(RecordKind::Terminal), &[Terminals, Agents, Worktrees]),
            (upsert(RecordKind::Project), &[Agents, Projects, Worktrees]),
            (remove(RecordKind::Project), &[Agents, Projects, Worktrees]),
            (upsert(RecordKind::Worktree), &[Agents, Projects, Worktrees]),
            (remove(RecordKind::Worktree), &[Agents, Projects, Worktrees]),
            (status, &[Terminals, Agents]),
            (usage, &[Usage]),
            (EventBody::Activity { terminal }, &[]),
        ];
        for (body, touched) in cases {
            for list in ALL {
                assert_eq!(list.touched_by(&body), touched.contains(&list), "{list:?} {body:?}");
            }
        }
    }

    fn removed(id: &str) -> EventBody {
        EventBody::Remove {
            kind: RecordKind::Terminal,
            id: id.to_owned(),
        }
    }

    #[test]
    fn a_touched_build_is_built_again_until_the_last() {
        let watch = Watch::new(List::Terminals);
        assert_eq!(watch.settle(1, true), Some(Vec::new()), "nothing came in");
        for built in 1..LIST_BUILDS {
            watch.saw(&removed("t_1"));
            assert_eq!(watch.settle(built, true), None, "build {built}");
        }
        // Only what came in since the build before ended follows the last one, in order.
        watch.saw(&removed("t_2"));
        watch.saw(&removed("t_3"));
        assert_eq!(
            watch.settle(LIST_BUILDS, true),
            Some(vec![removed("t_2"), removed("t_3")])
        );
    }

    #[test]
    fn a_client_without_events_gets_the_first_build() {
        let watch = Watch::new(List::Terminals);
        watch.saw(&removed("t_1"));
        assert_eq!(watch.settle(1, false), Some(Vec::new()));
    }

    #[test]
    fn each_record_reply_names_its_record_and_what_changes_it() {
        use RecordReply::{AddedProject, CreatedWorktree, HiddenWorktree, NewTerminal, SpawnedAgent};
        let table = [
            (NewTerminal, RecordKind::Terminal, "", "terminal.new", List::Terminals),
            (
                SpawnedAgent,
                RecordKind::Terminal,
                "/terminal",
                "agent.spawn",
                List::Terminals,
            ),
            (AddedProject, RecordKind::Project, "", "project.add", List::Projects),
            (
                CreatedWorktree,
                RecordKind::Worktree,
                "/worktree",
                "op.done",
                List::Projects,
            ),
            (
                HiddenWorktree,
                RecordKind::Worktree,
                "",
                "worktree.hide",
                List::Projects,
            ),
        ];
        for (reply, kind, pointer, hold, watched) in table {
            assert_eq!(
                (reply.kind(), reply.pointer(), reply.hold(), reply.watched()),
                (kind, pointer, hold, watched),
                "{reply:?}"
            );
        }
        let add = ProjectOp::Add(serde_json::from_value(json!({"path": "/p"})).unwrap());
        let hide = ProjectOp::WorktreeHide(
            serde_json::from_value(json!({"id": "w_1"})).unwrap(),
            Default::default(),
        );
        assert_eq!(RecordReply::of(&add), Some(AddedProject));
        assert_eq!(RecordReply::of(&hide), Some(HiddenWorktree));
        assert_eq!(RecordReply::of(&ProjectOp::List), None);
    }

    #[test]
    fn a_newer_record_replaces_the_old_one_but_keeps_focused() {
        // A field the newer record no longer has goes with the old one.
        let mut slot = json!({"id": "a", "title": "old", "state": "pending", "focused": true});
        splice(&mut slot, json!({"id": "a", "title": "new"}));
        assert_eq!(slot, json!({"id": "a", "title": "new", "focused": true}));
        splice(&mut slot, json!({"id": "a"}));
        assert_eq!(slot, json!({"id": "a", "focused": true}));
        let mut asked = json!({"id": "a", "focused": false, "focus": "waits"});
        splice(&mut asked, json!({"id": "a"}));
        assert_eq!(asked, json!({"id": "a", "focused": false, "focus": "waits"}));
        let mut plain = json!({"id": "a"});
        splice(&mut plain, json!({"id": "b"}));
        assert_eq!(plain, json!({"id": "b"}));
    }
}
