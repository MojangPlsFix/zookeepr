//! Linux: the player that comes with the desktop's sound server. zookeepr brings no sound library along for a third of a second.

use std::path::PathBuf;
use std::process::{Command, Stdio};

use zbus::{Variant, connection};

use crate::vm::notices::AWAY_MS;

/// The players, with what makes each quiet about it: PipeWire's, PulseAudio's, ALSA's, and the one of GNOME's sounds.
const PLAYERS: &[(&str, &[&str])] = &[
    ("pw-play", &[]),
    ("paplay", &[]),
    ("aplay", &["-q"]),
    ("canberra-gtk-play", &["-f"]),
];

pub struct Player {
    /// Those left: one that does not work here is not tried again, unless none does.
    players: &'static [(&'static str, &'static [&'static str])],
    dir: PathBuf,
}

impl Default for Player {
    fn default() -> Self {
        Self {
            players: PLAYERS,
            dir: std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from),
        }
    }
}

impl Player {
    /// Plays `wav` to its end.
    pub fn play(&mut self, wav: Vec<u8>) {
        let file = self.dir.join(format!("zookeepr-sound-{}.wav", std::process::id()));
        if let Err(error) = std::fs::write(&file, wav) {
            tracing::warn!("a sound is not played: {}: {error}", file.display());
            return;
        }
        let works = self.players.iter().position(|(program, args)| {
            let mut command = Command::new(program);
            command.args(*args).arg(&file);
            command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            command.status().is_ok_and(|status| status.success())
        });
        match works {
            Some(at) => self.players = &self.players[at..],
            None => {
                tracing::warn!("no sound is played: none of pw-play, paplay, aplay and canberra-gtk-play works here");
            }
        }
        // Left behind it is overwritten by the next.
        let _ = std::fs::remove_file(&file);
    }
}

/// Whether the desktop shows notifications now.
pub fn free() -> bool {
    !inhibited(connection::Builder::session())
}

pub fn away() -> bool {
    is_away(connection::Builder::session())
}

/// Whether the desktop on `bus` says that its screen is locked, or for how long nothing was typed or moved: KDE says both
/// (the second under X11 alone), GNOME both in words of its own. One that says nothing has its user there.
fn is_away(bus: connection::Builder<'_>) -> bool {
    const SCREEN: (&str, &str) = ("org.freedesktop.ScreenSaver", "/org/freedesktop/ScreenSaver");
    const GNOME: (&str, &str) = ("org.gnome.ScreenSaver", "/org/gnome/ScreenSaver");
    const IDLE: (&str, &str) = ("org.gnome.Mutter.IdleMonitor", "/org/gnome/Mutter/IdleMonitor/Core");
    zbus::block_on(async {
        let Ok(bus) = bus.build().await else { return false };
        for (name, path) in [SCREEN, GNOME] {
            let reply = bus.call_method(Some(name), path, Some(name), "GetActive", &()).await;
            if reply.is_ok_and(|reply| reply.body().deserialize().unwrap_or(false)) {
                return true;
            }
        }
        let (name, path) = SCREEN;
        let reply = bus
            .call_method(Some(name), path, Some(name), "GetSessionIdleTime", &())
            .await;
        // In ms, whatever its description says.
        let kde = reply.ok().and_then(|reply| reply.body().deserialize::<u32>().ok());
        let (name, path) = IDLE;
        let reply = bus.call_method(Some(name), path, Some(name), "GetIdletime", &()).await;
        let gnome = reply.ok().and_then(|reply| reply.body().deserialize::<u64>().ok());
        kde.map(u64::from).max(gnome).is_some_and(|idle| idle >= AWAY_MS)
    })
}

/// Whether the notification server on `bus` says that it keeps quiet; KDE's does, GNOME's does not tell.
fn inhibited(bus: connection::Builder<'_>) -> bool {
    const SERVER: &str = "org.freedesktop.Notifications";
    const PATH: &str = "/org/freedesktop/Notifications";
    let quiet = zbus::block_on(async {
        let bus = bus.build().await?;
        let asked = &(SERVER, "Inhibited");
        let of = Some("org.freedesktop.DBus.Properties");
        let reply = bus.call_method(Some(SERVER), PATH, of, "Get", asked).await?;
        let body = reply.body();
        let quiet: Variant<'_> = body.deserialize()?;
        Ok::<_, zbus::Error>(bool::try_from(&quiet).unwrap_or(false))
    });
    quiet.unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use zookeepr_testkit::bus::FakeSessionBus;
    use zookeepr_testkit::skip_without;

    use super::*;

    /// AC-NOTIF-25: the first player that works gets the file, which is gone afterwards, and is the first one asked the
    /// next time; without any it is quiet.
    #[test]
    fn the_first_player_that_works_plays() {
        let dir = std::env::temp_dir().join(format!("zk-player-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let mut player = Player {
            // `cp` copies the file to the folder named before it.
            players: Vec::leak(vec![
                ("zookeepr-no-such-player", &[][..]),
                ("false", &[]),
                (
                    "cp",
                    Vec::leak(vec!["-t", dir.join("heard").to_str().expect("UTF-8").to_owned().leak()]),
                ),
                ("false", &[]),
            ]),
            dir: dir.clone(),
        };
        std::fs::create_dir_all(dir.join("heard")).expect("a folder");
        let name = format!("zookeepr-sound-{}.wav", std::process::id());
        for sound in [&b"one"[..], b"two"] {
            player.play(sound.to_vec());
            assert_eq!(
                std::fs::read(dir.join("heard").join(&name)).expect("it was heard"),
                sound
            );
            assert!(!dir.join(&name).exists());
            assert_eq!(player.players.len(), 2);
        }
        player.players = &[("false", &[])];
        player.play(b"three".to_vec());
        assert!(!dir.join(&name).exists());
        assert_eq!(player.players.len(), 1, "asked again the next time");
        std::fs::remove_dir_all(dir).expect("the folder goes");
    }

    /// AC-NOTIF-25: quiet while the notification server says it is.
    #[test]
    fn do_not_disturb_is_asked_for() {
        let bus = match FakeSessionBus::start() {
            Ok(bus) => bus,
            Err(why) => return skip_without("dbus", &why),
        };
        let quiet = || inhibited(connection::Builder::address(bus.address()));
        assert!(!quiet());
        bus.set_inhibited(true);
        assert!(quiet());
        assert!(
            !inhibited(connection::Builder::address("unix:path=/nowhere")),
            "without a bus"
        );
    }
    /// A desktop's lock and idle time, KDE's names or GNOME's.
    struct Desktop {
        locked: bool,
        idle_ms: u64,
    }

    #[zbus::interface(name = "org.freedesktop.ScreenSaver")]
    impl Desktop {
        fn get_active(&self) -> bool {
            self.locked
        }

        fn get_session_idle_time(&self) -> u32 {
            u32::try_from(self.idle_ms).expect("a short time")
        }
    }

    struct Mutter(u64);

    #[zbus::interface(name = "org.gnome.Mutter.IdleMonitor")]
    impl Mutter {
        fn get_idletime(&self) -> u64 {
            self.0
        }
    }

    /// AC-NOTIF-28: he is away while the screen is locked, or after a minute without input; a desktop that says neither has
    /// him there.
    #[test]
    fn a_locked_screen_or_a_minute_without_input_is_away() {
        const SAVER: &str = "org.freedesktop.ScreenSaver";
        const IDLE: &str = "org.gnome.Mutter.IdleMonitor";
        let bus = match FakeSessionBus::start() {
            Ok(bus) => bus,
            Err(why) => return skip_without("dbus", &why),
        };
        let at = || connection::Builder::address(bus.address());
        assert!(!is_away(at()), "a desktop that does not say");
        for (locked, idle_ms, gone) in [(false, 59_999, false), (false, 60_000, true), (true, 0, true)] {
            let served = zbus::block_on(async {
                let desktop = Desktop { locked, idle_ms };
                let served = at().name(SAVER).serve_at("/org/freedesktop/ScreenSaver", desktop);
                served.build().await
            });
            let _kde = served.expect("a desktop");
            assert_eq!(is_away(at()), gone, "KDE: locked {locked}, idle {idle_ms}");
        }
        for (idle_ms, gone) in [(59_999, false), (60_000, true)] {
            let served = zbus::block_on(async {
                let path = "/org/gnome/Mutter/IdleMonitor/Core";
                at().name(IDLE).serve_at(path, Mutter(idle_ms)).build().await
            });
            let _gnome = served.expect("a desktop");
            assert_eq!(is_away(at()), gone, "GNOME: idle {idle_ms}");
        }
    }
}
