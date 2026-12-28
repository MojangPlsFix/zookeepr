//! The upgrade flow of one link's core (M5.D1; D11, RA-F6, PLAN §Upgrades). Pure; `conn::env` sends what it
//! decides (its tests through a connection are `conn/upgrade.rs`).
//!
//! - **Update pending** (`welcome.build` ≠ the build the link's bridge starts, `<ver>+<hash8>` of the `zookeepr` it
//!   runs, so another binary of the same version is another build; same protocol): the first and only request is the
//!   guarded `core.restart {if_idle:true}`, whatever the core's live-terminal count; the app never decides from a
//!   snapshot, the core does, atomically. `ok`: the core drains and exits, and the link's end reconnects to the app's
//!   own build. `busy {live_terminals, pending}`: the app connects as usual and shows the update banner; it never
//!   restarts silently, and only the user's confirmation sends the unguarded `core.restart {if_idle:false}`, once.
//! - **On a server** ([`Upgrade::server_welcome`]) only an older core is one to replace: other computers may use it too, with
//!   newer versions, and two of them would restart each other's core at every connect.
//! - **On Windows** a core that a login over the network started and one of the desktop differ in what their programs can use,
//!   and each kind of login finds the other's. A core of the other kind stays ([`Upgrade::others_welcome`]): replacing it
//!   would change its kind, which only the user does, and two apps of different versions would do it to each other for ever.
//! - **Mismatch** (`refused`, another protocol): only the stable management envelope (`core.status`, `core.stop`,
//!   `core.restart`) goes to that core: no `events.subscribe`, no `terminal.attach`, nothing else.

use zookeepr_proto::error::{Busy, ErrorBody, ErrorCode};
use zookeepr_proto::mgmt::is_management;
use zookeepr_proto::release::Version;

/// Where one link's core stands against this app's build.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Upgrade {
    /// The core runs this app's build, or the link's handshake is not answered yet.
    #[default]
    Current,
    /// The core runs another build: the guarded restart is out, and nothing but the envelope goes until its answer.
    Guarded,
    /// The core took a restart (the guarded one, or the user's): it drains and exits; the link's end reconnects.
    Restarting,
    /// The core refused the silent restart: the update banner shows until the user confirms.
    Pending(Busy),
    /// The core refused the handshake (another protocol): only the management envelope.
    Mismatch,
}

/// What follows a `welcome`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Welcomed {
    /// The usual connect sequence (`core.settings`, `display.set`, `events.subscribe`).
    Connect,
    /// The guarded `core.restart {if_idle:true}`, alone.
    RestartIfIdle,
}

impl Upgrade {
    /// The `welcome` of a core of `build` on a link whose bridge starts `expected` (`None`: not known, as for a
    /// `zookeepr` the app could not read; never a reason to restart).
    pub fn welcome(build: &str, expected: Option<&str>) -> (Upgrade, Welcomed) {
        match expected {
            Some(expected) if expected != build => (Upgrade::Guarded, Welcomed::RestartIfIdle),
            _ => (Upgrade::Current, Welcomed::Connect),
        }
    }

    /// [`Upgrade::welcome`] of a server's core: one of a newer version stays, and so does one whose version cannot be read.
    /// Another binary of the same version is replaced as everywhere: releases have one, so only a developer has two.
    pub fn server_welcome(build: &str, expected: Option<&str>) -> (Upgrade, Welcomed) {
        let version = |build: &str| Version::parse(build.split_once('+').map_or(build, |(version, _)| version));
        let ours =
            expected.filter(|ours| matches!((version(build), version(ours)), (Some(core), Some(app)) if core <= app));
        Upgrade::welcome(build, ours)
    }

    /// The `welcome` of a core that the other kind of login started: of whatever build, it stays.
    pub fn others_welcome() -> (Upgrade, Welcomed) {
        (Upgrade::Current, Welcomed::Connect)
    }

    /// Whether a core of `build` is newer than `ours`, or one of them cannot be read: this app must not start its own in
    /// that one's place, which could not read what it saved.
    pub fn is_newer(build: &str, ours: Option<&str>) -> bool {
        ours.is_some_and(|ours| build != ours && Upgrade::server_welcome(build, Some(ours)).1 == Welcomed::Connect)
    }

    /// The answer to the guarded restart (`Ok`: accepted) of a core that welcomed with `live_terminals`: the next
    /// state, and whether the usual connect sequence follows.
    pub fn guarded(reply: Result<(), &ErrorBody>, live_terminals: u32) -> (Upgrade, bool) {
        match reply {
            Ok(()) => (Upgrade::Restarting, false),
            Err(err) => match (err.code, err.busy) {
                (ErrorCode::Busy, Some(busy)) => (Upgrade::Pending(busy), true),
                // Admission was already closed (the core is stopping): its end reconnects.
                (ErrorCode::Busy, None) => (Upgrade::Restarting, false),
                // Any other refusal: never restart silently; offer it.
                _ => (
                    Upgrade::Pending(Busy {
                        live_terminals,
                        pending: 0,
                    }),
                    true,
                ),
            },
        }
    }

    /// The user confirmed the update banner's "Restart core": whether the unguarded `core.restart {if_idle:false}`
    /// goes out now. Only from the banner, and once.
    pub fn confirm(&mut self) -> bool {
        let pending = matches!(self, Upgrade::Pending(_));
        if pending {
            *self = Upgrade::Restarting;
        }
        pending
    }

    /// The update banner's counts, while it shows.
    pub fn banner(self) -> Option<Busy> {
        match self {
            Upgrade::Pending(busy) => Some(busy),
            _ => None,
        }
    }

    /// Whether the link serves the app (events, lists, attaches, every request), not just the envelope.
    pub fn connects(self) -> bool {
        matches!(self, Upgrade::Current | Upgrade::Pending(_))
    }

    /// Whether a request for `method` may go to this core.
    pub fn sends(self, method: &str) -> bool {
        self.connects() || is_management(method)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: &str = "0.0.1+0ld0ld00";

    #[test]
    fn only_a_build_that_is_older_or_the_same_is_replaced_by_this_one() {
        const APP: &str = "0.1.0-alpha.7+32be7311";
        for (core, newer) in [
            ("0.0.1+0ld0ld00", false),
            (APP, false),
            ("99.0.0+00000000", true),
            ("?", true),
        ] {
            assert_eq!(Upgrade::is_newer(core, Some(APP)), newer, "{core}");
        }
        assert!(!Upgrade::is_newer("99.0.0+00000000", None));
        assert_eq!(Upgrade::others_welcome(), (Upgrade::Current, Welcomed::Connect));
    }

    fn busy(live_terminals: u32, pending: u32) -> Busy {
        Busy {
            live_terminals,
            pending,
        }
    }

    fn err(code: ErrorCode, busy: Option<Busy>) -> ErrorBody {
        let mut err = ErrorBody::new(code, "refused");
        err.busy = busy;
        err
    }

    #[test]
    fn a_welcome_of_another_build_asks_the_guarded_restart_alone() {
        const APP: &str = "0.1.0+32be7311";
        assert_eq!(Upgrade::welcome(APP, Some(APP)), (Upgrade::Current, Welcomed::Connect));
        // Another version, the same version of another binary (the user's WSL core of 2026-12-17), a core older than
        // builds with a hash.
        for old in [OLD, "0.1.0+47de1fda", "0.1.0"] {
            assert_eq!(
                Upgrade::welcome(old, Some(APP)),
                (Upgrade::Guarded, Welcomed::RestartIfIdle),
                "{old}"
            );
        }
        // A bridge whose build is not known never restarts the core.
        assert_eq!(Upgrade::welcome(OLD, None), (Upgrade::Current, Welcomed::Connect));
    }

    /// AC-SSH-25: two computers with different versions use one server.
    #[test]
    fn an_older_app_leaves_a_servers_core_alone() {
        const APP: &str = "0.1.0-alpha.6+32be7311";
        for core in [
            "0.1.0-alpha.7+47de1fda",
            "0.1.0+47de1fda",
            "0.2.0-alpha.1",
            "next+47de1fda",
            "",
            APP,
        ] {
            assert_eq!(
                Upgrade::server_welcome(core, Some(APP)),
                (Upgrade::Current, Welcomed::Connect),
                "{core:?}"
            );
        }
        for core in ["0.1.0-alpha.5+47de1fda", "0.0.9", "0.1.0-alpha.6+47de1fda"] {
            assert_eq!(
                Upgrade::server_welcome(core, Some(APP)),
                (Upgrade::Guarded, Welcomed::RestartIfIdle),
                "{core:?}"
            );
        }
        assert_eq!(
            Upgrade::server_welcome("0.0.9", None),
            (Upgrade::Current, Welcomed::Connect)
        );
    }

    #[test]
    fn the_guarded_answer_restarts_or_offers() {
        assert_eq!(Upgrade::guarded(Ok(()), 4), (Upgrade::Restarting, false));
        let refused = err(ErrorCode::Busy, Some(busy(0, 1)));
        assert_eq!(Upgrade::guarded(Err(&refused), 4), (Upgrade::Pending(busy(0, 1)), true));
        // A core already stopping refuses without counts: its end reconnects.
        let stopping = err(ErrorCode::Busy, None);
        assert_eq!(Upgrade::guarded(Err(&stopping), 4), (Upgrade::Restarting, false));
        // Anything else is never a silent restart: it is offered with the welcome's count.
        let failed = err(ErrorCode::Internal, None);
        assert_eq!(Upgrade::guarded(Err(&failed), 4), (Upgrade::Pending(busy(4, 0)), true));
    }

    #[test]
    fn only_the_banner_confirms_and_only_once() {
        for state in [
            Upgrade::Current,
            Upgrade::Guarded,
            Upgrade::Restarting,
            Upgrade::Mismatch,
        ] {
            let mut s = state;
            assert!(!s.confirm(), "{state:?}");
            assert_eq!((s, s.banner()), (state, None), "{state:?}");
        }
        let mut s = Upgrade::Pending(busy(7, 0));
        assert_eq!(s.banner(), Some(busy(7, 0)));
        assert!(s.confirm());
        assert_eq!((s, s.banner()), (Upgrade::Restarting, None));
        assert!(!s.confirm(), "a second confirmation sends nothing");
    }

    #[test]
    fn what_each_state_sends() {
        for (state, connects) in [
            (Upgrade::Current, true),
            (Upgrade::Pending(busy(1, 0)), true),
            (Upgrade::Guarded, false),
            (Upgrade::Restarting, false),
            (Upgrade::Mismatch, false),
        ] {
            assert_eq!(state.connects(), connects, "{state:?}");
            for method in ["core.status", "core.stop", "core.restart"] {
                assert!(state.sends(method), "{state:?} {method}");
            }
            for method in [
                "events.subscribe",
                "terminal.attach",
                "terminal.new",
                "status",
                "app.view",
            ] {
                assert_eq!(state.sends(method), connects, "{state:?} {method}");
            }
        }
    }
}
