//! List replies keep the order of the events (AC-PROTO-47). A list is built outside the registry lock (the lock
//! order never takes a terminal's locks under it), so an event published meanwhile reaches the client first and
//! would then be overwritten by the older row. A [`Watch`] sees the events that touch the list while it is built:
//! none, and the reply is queued as it is; some, and it is built again. A core that publishes all the time must not
//! starve a list, so build [`LIST_BUILDS`] is queued whatever came in, followed at once by the touching events
//! published since the build before it ended, under new `seq`s: applied in order, they end at the newest values.

use std::sync::{Mutex, PoisonError};

use zookeepr_proto::msg::{EventBody, RecordKind};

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
    use serde_json::Value;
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
}
