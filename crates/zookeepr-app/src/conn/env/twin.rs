//! Two environments that lead to one core: a server listed under two addresses, or an entry that leads to a distro of this
//! computer or to the computer itself. The core tells it by itself (its process, start and home), so one of the links ends
//! before anything of the core is listed twice.

use zookeepr_proto::handshake::Welcome;

use super::{EnvConn, Update};
use crate::vm::server::End;

/// What tells one running core from every other.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Core {
    pid: u32,
    started_ms: u64,
    uid: Option<u32>,
    home: String,
}

impl Core {
    pub(super) fn of(welcome: &Welcome) -> Core {
        Core {
            pid: welcome.pid,
            started_ms: welcome.started_ms,
            uid: welcome.env.uid,
            home: welcome.env.home.clone(),
        }
    }
}

impl EnvConn {
    /// Whether the core that answers this environment is the one that last answered `other`.
    pub fn leads_to_core_of(&self, other: &EnvConn) -> bool {
        self.welcome.is_some() && self.core == other.core
    }

    /// The link ends and nothing of the core stays listed here, since environment `id`, called `name`, has it.
    pub fn yield_to(&mut self, id: String, name: String, now: u64) -> Vec<Update> {
        self.state.ended_by(End::Same { id, name });
        let mut updates = self.end_link(now);
        self.terminals.clear();
        self.projects.clear();
        self.worktrees.clear();
        updates.extend([Update::Terminals, Update::Projects]);
        updates
    }

    /// The environment whose core this one leads to.
    pub fn twin(&self) -> Option<(&str, &str)> {
        match self.state.end()? {
            End::Same { id, name } => Some((id, name)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use zookeepr_proto::handshake::Persistence;
    use zookeepr_proto::msg::DaemonMsg;

    use super::super::Item;
    use super::super::tests::{conn, live, welcome};
    use super::*;
    use crate::vm::conn_state::Phase;

    /// AC-SSH-73: one core is told by its process, start, home and user, also after the other's link ended.
    #[test]
    fn a_core_is_told_from_every_other() {
        let (first, ..) = live();
        let (second, ..) = live();
        assert!(first.leads_to_core_of(&second));
        let (mut away, ..) = live();
        away.end_link(2);
        assert!(first.leads_to_core_of(&away) && !away.leads_to_core_of(&first));
        let (never, ..) = conn();
        assert!(!first.leads_to_core_of(&never) && !never.leads_to_core_of(&never));
        for change in [
            |w: &mut Welcome| w.pid += 1,
            |w: &mut Welcome| w.started_ms += 1,
            |w: &mut Welcome| w.env.uid = Some(0),
            |w: &mut Welcome| w.env.home.push('x'),
        ] {
            let (mut other, _rx, link) = conn();
            let Item::Msg(DaemonMsg::Welcome(mut told)) = welcome(Persistence::Durable) else {
                panic!("a welcome");
            };
            change(&mut told);
            other.on_item(link, Item::Msg(DaemonMsg::Welcome(told)), 1);
            assert!(!first.leads_to_core_of(&other));
        }
    }

    /// AC-SSH-73: an entry that got another address leads to no core before one answers it there: what it led to is not
    /// taken for it.
    #[test]
    fn a_new_address_leads_to_no_core_yet() {
        let (mut moved, ..) = live();
        let (other, ..) = live();
        assert!(other.leads_to_core_of(&moved));
        moved.set_launch(moved.spec.launch.clone(), 2);
        assert!(!other.leads_to_core_of(&moved));
    }

    /// AC-SSH-73: the one that yields has no link and no lists, waits for nobody, and says whose the core is.
    #[test]
    fn who_yields_keeps_nothing() {
        let (mut c, ..) = live();
        c.spec.id = "ssh:b".to_owned();
        c.projects = serde_json::from_value(serde_json::json!([{
            "env": "native", "id": "p_00000001", "name": "a", "root": "/a", "kind": "folder", "order": 1,
            "groups": [], "worktrees": [],
        }]))
        .expect("a project");
        assert_eq!(c.twin(), None);
        let updates = c.yield_to("ssh:a".into(), "A".into(), 9);
        assert!(updates.contains(&Update::Phase) && updates.contains(&Update::Projects));
        assert!(updates.contains(&Update::Terminals) && c.projects.is_empty());
        assert_eq!(c.twin(), Some(("ssh:a", "A")));
        assert_eq!(
            (c.state.phase(), c.state.retry_at(9)),
            (Phase::Disconnected { since: 9 }, None)
        );
        c.state.forget_end();
        assert_eq!((c.twin(), c.state.end(), c.state.reason()), (None, None, None));
        c.state.ended_by(End::Lost);
        assert_eq!(c.twin(), None);
    }
}
