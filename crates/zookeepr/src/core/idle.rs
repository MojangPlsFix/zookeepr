//! Idle exit (D10, PLAN §Autostart 4): the daemon exits cleanly 60 s after the moment it last became idle —
//! 0 live terminals, 0 pending work and 0 counted clients. Connections whose handshake role is `keepalive` or
//! `reporter` are not counted (lifecycle accounting, not security). Pure: the hub feeds it the load and a
//! monotonic time on every change, and arms the timer thread with the deadline it returns.

use zookeepr_proto::handshake::Role;

/// How long the daemon stays up once idle.
pub const IDLE_EXIT_MS: u64 = 60_000;

/// Whether a connection holds the daemon up. A connection before (or refused at) its handshake counts: it is
/// about to become a client, and a refused one is closed by its peer.
pub fn counted(role: Option<Role>) -> bool {
    !matches!(role, Some(Role::Keepalive | Role::Reporter))
}

/// What keeps the daemon from being idle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Load {
    pub live_terminals: u32,
    /// Pending/backoff records, queued resumes, admitted spawns and in-flight long operations.
    pub pending: u32,
    /// Connections that [`counted`] accepts.
    pub clients: u32,
}

impl Load {
    pub fn is_idle(&self) -> bool {
        self.live_terminals == 0 && self.pending == 0 && self.clients == 0
    }
}

/// The idle clock: when the daemon last became idle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IdleTimer {
    idle_since: Option<u64>,
}

impl IdleTimer {
    /// A daemon that starts at `now_ms` with nothing to do is idle from then on.
    pub fn new(load: Load, now_ms: u64) -> Self {
        Self {
            idle_since: load.is_idle().then_some(now_ms),
        }
    }

    /// Records the load after a change and returns the exit deadline: `None` while busy; while idle, 60 s after
    /// the moment it became idle (a change that keeps it idle does not move the deadline).
    pub fn observe(&mut self, load: Load, now_ms: u64) -> Option<u64> {
        if load.is_idle() {
            self.idle_since.get_or_insert(now_ms);
        } else {
            self.idle_since = None;
        }
        self.deadline()
    }

    pub fn deadline(&self) -> Option<u64> {
        self.idle_since.map(|since| since.saturating_add(IDLE_EXIT_MS))
    }

    /// Whether the daemon should exit now.
    pub fn expired(&self, now_ms: u64) -> bool {
        self.deadline().is_some_and(|at| now_ms >= at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDLE: Load = Load {
        live_terminals: 0,
        pending: 0,
        clients: 0,
    };

    fn clients(n: u32) -> Load {
        Load { clients: n, ..IDLE }
    }

    #[test]
    fn exit_exactly_60s_after_last_activity() {
        // AC-CORE-10.
        let idle = IdleTimer::new(IDLE, 0);
        assert_eq!(idle.deadline(), Some(60_000));
        assert!(!idle.expired(59_999));
        assert!(idle.expired(60_000));

        // A counted client from 30 s to 40 s moves the exit to 100 s.
        let mut idle = IdleTimer::new(IDLE, 0);
        assert_eq!(idle.observe(clients(1), 30_000), None);
        assert!(!idle.expired(60_000));
        assert_eq!(idle.observe(IDLE, 40_000), Some(100_000));
        assert!(!idle.expired(99_999));
        assert!(idle.expired(100_000));

        // A terminal spawned and exited in between resets it the same way.
        let mut idle = IdleTimer::new(IDLE, 0);
        let terminal = Load {
            live_terminals: 1,
            ..IDLE
        };
        assert_eq!(idle.observe(terminal, 30_000), None);
        assert_eq!(idle.observe(IDLE, 40_000), Some(100_000));
        // Further idle observations do not move the deadline.
        assert_eq!(idle.observe(IDLE, 70_000), Some(100_000));

        // A daemon that starts busy has no deadline until it becomes idle.
        let mut idle = IdleTimer::new(clients(1), 0);
        assert_eq!(idle.deadline(), None);
        assert!(!idle.expired(u64::MAX));
        assert_eq!(idle.observe(IDLE, 5), Some(60_005));
    }

    #[test]
    fn keepalive_and_reporter_not_counted() {
        // AC-CORE-11 (table-driven).
        let table = [
            (Some(Role::App), true),
            (Some(Role::Cli), true),
            (Some(Role::Keepalive), false),
            (Some(Role::Reporter), false),
            (Some(Role::Unknown), true),
            (None, true),
        ];
        for (role, want) in table {
            assert_eq!(counted(role), want, "{role:?}");
        }
        // Only counted connections enter the load: with a keeper and a reporter the timer runs and fires.
        let roles = [Some(Role::Keepalive), Some(Role::Reporter)];
        let n = u32::try_from(roles.into_iter().filter(|r| counted(*r)).count()).unwrap();
        let mut idle = IdleTimer::new(clients(n), 0);
        assert!(idle.expired(60_000));
        // An app or cli connection holds it up for as long as it stays.
        for role in [Role::App, Role::Cli] {
            let n = u32::from(counted(Some(role)));
            assert_eq!(idle.observe(clients(n), 10), None, "{role:?}");
            assert!(!idle.expired(1_000_000));
            idle = IdleTimer::new(IDLE, 0);
        }
    }

    #[test]
    fn pending_work_blocks_idle_exit() {
        // AC-CORE-13: pending/backoff records, queued resumes, long operations and admitted spawns all count as
        // `pending`; the exit comes 60 s after the last of them clears.
        let mut idle = IdleTimer::new(IDLE, 0);
        for pending in [1, 3] {
            assert_eq!(idle.observe(Load { pending, ..IDLE }, 10_000), None);
            assert!(!idle.expired(10_000 + 120_000));
        }
        assert_eq!(idle.observe(Load { pending: 1, ..IDLE }, 50_000), None);
        assert_eq!(idle.observe(IDLE, 80_000), Some(140_000));
        assert!(!idle.expired(139_999));
        assert!(idle.expired(140_000));
        assert!(!Load { pending: 1, ..IDLE }.is_idle());
        assert!(
            !Load {
                live_terminals: 1,
                ..IDLE
            }
            .is_idle()
        );
        assert!(!clients(1).is_idle());
        assert!(IDLE.is_idle());
        assert_eq!(IdleTimer::new(IDLE, u64::MAX).deadline(), Some(u64::MAX));
    }
}
