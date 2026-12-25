//! Two environments that lead to one core: a server listed under two addresses, or an entry that leads to a distro of this
//! computer or to the computer itself. The core tells it by itself (its process, start and home), so one of the links ends
//! before anything of the core is listed twice.

use zookeepr_proto::handshake::Welcome;

use super::{EnvConn, Update};
use crate::conn::Before;
use crate::vm::server::{Destination, End};

/// The core that last answered an environment, and the address it did so at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Led {
    core: Core,
    at: Option<Destination>,
}

/// What tells one running core from every other.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Core {
    pid: u32,
    started_ms: u64,
    uid: Option<u32>,
    home: String,
}

impl Core {
    fn of(welcome: &Welcome) -> Core {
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
        let theirs = other.led.as_ref().map(|led| &led.core);
        self.welcome.is_some() && self.led.as_ref().map(|led| &led.core) == theirs
    }

    /// The core of `welcome` answers here.
    pub(super) fn lead_to(&mut self, welcome: &Welcome) {
        self.led = Some(Led {
            core: Core::of(welcome),
            at: self.address(),
        });
        self.was_at = self.address();
    }

    /// The address of a server.
    pub(super) fn address(&self) -> Option<Destination> {
        match self.spec.launch.as_ref()?.deploy.as_ref()? {
            Before::Server(ssh) => Some(ssh.destination.clone()),
            Before::Distro(_) => None,
        }
    }

    /// Whether this entry got another address since a core last answered it: what it listed is that core's, and where it
    /// leads now is not known.
    fn moved(&self) -> bool {
        let led = self.led.as_ref().and_then(|led| led.at.as_ref());
        led.zip(self.address()).is_some_and(|(at, now)| *at != now)
    }

    /// Nothing of the core stays listed here, since environment `id`, called `name`, has it; the link to it ends.
    pub fn yield_to(&mut self, id: String, name: String, now: u64) -> Vec<Update> {
        let mut updates = Vec::new();
        if self.moved() {
            self.led = None;
        } else {
            self.state.ended_by(End::Same { id, name });
            updates = self.end_link(now);
        }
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
    use zookeepr_proto::model::ServerKey;
    use zookeepr_proto::msg::DaemonMsg;

    use super::super::Item;
    use super::super::tests::{conn, live, welcome};
    use super::*;
    use crate::conn::Launch;
    use crate::vm::conn_state::Phase;
    use crate::vm::server::Server;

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

    /// AC-SSH-73: an entry that got another address gives up what it listed of the core it led to, and nothing else: it is
    /// not taken for that core any more. One that is only disconnected is.
    #[test]
    fn an_entry_with_a_new_address_leads_elsewhere() {
        let to = |address: &str| {
            let server = Server {
                key: ServerKey::new("b").expect("a key"),
                destination: Destination::new(address).expect("an address"),
                name: None,
            };
            Some(Launch::server(&server, false))
        };
        for (now, moved) in [("dev@new", true), ("dev@old", false)] {
            let (mut c, _rx, link) = conn();
            c.spec.id = "ssh:b".to_owned();
            c.spec.launch = to("dev@old");
            c.on_item(link, welcome(Persistence::Durable), 1);
            let listed = serde_json::json!([{"id": "t_1", "title": "sh", "env": "native", "cwd": "/", "kind": "shell",
                "running": true, "persistence": "durable"}]);
            c.terminals = serde_json::from_value(listed).expect("a terminal");
            c.set_launch(None, 2);
            c.set_launch(to(now), 3);
            let updates = c.yield_to("ssh:a".into(), "A".into(), 4);
            assert!(updates.contains(&Update::Terminals) && c.terminals.is_empty());
            assert_eq!(c.twin().is_none(), moved, "{now}");
            assert_eq!(c.state.phase() == Phase::Starting, moved);
        }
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
