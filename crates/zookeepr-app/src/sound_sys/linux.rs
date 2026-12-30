//! Linux: the player that comes with the desktop's sound server. zookeepr brings no sound library along for a third of a second.

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use zbus::{Connection, Variant, connection};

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
    /// How long one may take: the longest sound, and a moment to begin.
    limit: Duration,
}

impl Default for Player {
    fn default() -> Self {
        Self {
            players: PLAYERS,
            dir: std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from),
            limit: Duration::from_secs(15),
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
        let mut stuck = false;
        let works = self.players.iter().position(|(program, args)| {
            let mut command = Command::new(program);
            command.args(*args).arg(&file);
            command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            let played = command.spawn().map(|child| ended(child, self.limit));
            // The next one would be heard long after what it is about.
            stuck = matches!(played, Ok(None));
            stuck || matches!(played, Ok(Some(true)))
        });
        match works {
            Some(at) if stuck => {
                tracing::warn!("{} does not end, and is not asked again", self.players[at].0);
                self.players = &self.players[at + 1..];
            }
            Some(at) => self.players = &self.players[at..],
            None => {
                tracing::warn!("no sound is played: none of pw-play, paplay, aplay and canberra-gtk-play works here");
            }
        }
        // Left behind it is overwritten by the next.
        let _ = std::fs::remove_file(&file);
    }
}

/// Whether `player` ended well; none when it was still there after `limit` and was ended.
fn ended(mut player: Child, limit: Duration) -> Option<bool> {
    let start = Instant::now();
    loop {
        match player.try_wait() {
            Ok(None) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                let _ = player.kill();
                let _ = player.wait();
                return None;
            }
            ended => return Some(ended.is_ok_and(|status| status.is_some_and(|status| status.success()))),
        }
    }
}

/// The connection for the questions below, which are asked again and again while a notification waits for him.
static BUS: Mutex<Option<Connection>> = Mutex::new(None);

/// A service that does not answer for so long says nothing. None of them has to think.
const ANSWER: Duration = Duration::from_millis(500);

fn connect(bus: connection::Builder<'_>) -> zbus::Result<Connection> {
    zbus::block_on(bus.method_timeout(ANSWER).build())
}

/// What `question` says on the session bus. Not while the bus is held, which one that waits for an answer would do.
fn ask(question: fn(&Connection) -> zbus::Result<bool>) -> bool {
    let held = || BUS.lock().unwrap_or_else(PoisonError::into_inner);
    let bus = held().clone();
    let bus = match bus.map_or_else(|| connect(connection::Builder::session()), Ok) {
        Ok(bus) => held().insert(bus).clone(),
        Err(_) => return false,
    };
    question(&bus).unwrap_or_else(|_| {
        // It may be the bus that is gone.
        *held() = None;
        false
    })
}

/// Whether the desktop shows notifications now.
pub fn free() -> bool {
    !ask(inhibited)
}

pub fn away() -> bool {
    ask(is_away)
}

/// What the method `name.method` says; none from a service that is not there or knows no such method, an error from one that
/// does not answer.
async fn told<T>(bus: &Connection, (name, path): (&str, &str), method: &str) -> zbus::Result<Option<T>>
where
    T: for<'d> serde::Deserialize<'d> + zbus::Type,
{
    match bus.call_method(Some(name), path, Some(name), method, &()).await {
        Ok(reply) => Ok(reply.body().deserialize().ok()),
        Err(error @ zbus::Error::InputOutput(_)) => Err(error),
        Err(_) => Ok(None),
    }
}

/// Whether the desktop on `bus` says that its screen is locked, or for how long nothing was typed or moved: KDE says both
/// (the second under X11 alone), GNOME both in words of its own. One that says nothing has its user there.
fn is_away(bus: &Connection) -> zbus::Result<bool> {
    const SCREEN: (&str, &str) = ("org.freedesktop.ScreenSaver", "/org/freedesktop/ScreenSaver");
    const GNOME: (&str, &str) = ("org.gnome.ScreenSaver", "/org/gnome/ScreenSaver");
    const IDLE: (&str, &str) = ("org.gnome.Mutter.IdleMonitor", "/org/gnome/Mutter/IdleMonitor/Core");
    zbus::block_on(async {
        for screen in [SCREEN, GNOME] {
            if told::<bool>(bus, screen, "GetActive").await? == Some(true) {
                return Ok(true);
            }
        }
        // In ms, whatever its description says.
        let kde = told::<u32>(bus, SCREEN, "GetSessionIdleTime").await?;
        let gnome = told::<u64>(bus, IDLE, "GetIdletime").await?;
        Ok(kde.map(u64::from).max(gnome).is_some_and(|idle| idle >= AWAY_MS))
    })
}

/// Whether the notification server on `bus` says that it keeps quiet; KDE's does, GNOME's does not tell.
fn inhibited(bus: &Connection) -> zbus::Result<bool> {
    const SERVER: &str = "org.freedesktop.Notifications";
    const PATH: &str = "/org/freedesktop/Notifications";
    zbus::block_on(async {
        let asked = &(SERVER, "Inhibited");
        let of = Some("org.freedesktop.DBus.Properties");
        match bus.call_method(Some(SERVER), PATH, of, "Get", asked).await {
            Ok(reply) => Ok(reply
                .body()
                .deserialize::<Variant<'_>>()
                .is_ok_and(|quiet| bool::try_from(&quiet).unwrap_or(false))),
            Err(error @ zbus::Error::InputOutput(_)) => Err(error),
            Err(_) => Ok(false),
        }
    })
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
            limit: Duration::from_secs(20),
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
        let conn = connect(connection::Builder::address(bus.address())).expect("the bus");
        let quiet = || inhibited(&conn).expect("an answer");
        assert!(!quiet());
        bus.set_inhibited(true);
        assert!(quiet());
        assert!(
            connect(connection::Builder::address("unix:path=/nowhere")).is_err(),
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
        let conn = connect(at()).expect("the bus");
        let away = || is_away(&conn).expect("an answer");
        assert!(!away(), "a desktop that does not say");
        for (locked, idle_ms, gone) in [(false, 59_999, false), (false, 60_000, true), (true, 0, true)] {
            let served = zbus::block_on(async {
                let desktop = Desktop { locked, idle_ms };
                let served = at().name(SAVER).serve_at("/org/freedesktop/ScreenSaver", desktop);
                served.build().await
            });
            let _kde = served.expect("a desktop");
            assert_eq!(away(), gone, "KDE: locked {locked}, idle {idle_ms}");
        }
        for (idle_ms, gone) in [(59_999, false), (60_000, true)] {
            let served = zbus::block_on(async {
                let path = "/org/gnome/Mutter/IdleMonitor/Core";
                at().name(IDLE).serve_at(path, Mutter(idle_ms)).build().await
            });
            let _gnome = served.expect("a desktop");
            assert_eq!(away(), gone, "GNOME: idle {idle_ms}");
        }
    }
    /// A desktop that hangs: it has the names and answers nothing.
    struct Frozen;

    #[zbus::interface(name = "org.freedesktop.ScreenSaver")]
    impl Frozen {
        async fn get_active(&self) -> bool {
            std::future::pending().await
        }
    }

    /// AC-NOTIF-28: a desktop that hangs holds no notification up: after a moment he counts as there.
    #[test]
    fn a_desktop_that_hangs_is_not_waited_for() {
        let bus = match FakeSessionBus::start() {
            Ok(bus) => bus,
            Err(why) => return skip_without("dbus", &why),
        };
        let at = || connection::Builder::address(bus.address());
        let frozen = at()
            .name("org.freedesktop.ScreenSaver")
            .serve_at("/org/freedesktop/ScreenSaver", Frozen);
        let _frozen = zbus::block_on(frozen.build()).expect("a desktop");
        let conn = connect(at()).expect("the bus");
        let start = Instant::now();
        assert!(is_away(&conn).is_err());
        // One question, not one after the other.
        assert!(start.elapsed() < 2 * ANSWER, "{:?}", start.elapsed());
    }

    /// AC-NOTIF-25: a player that never ends is ended, and not asked again; the next sound is heard by the next one.
    #[test]
    fn a_player_that_hangs_holds_no_later_sound_up() {
        let dir = std::env::temp_dir().join(format!("zk-player-hangs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        const NEXT: (&str, &[&str]) = ("sh", &["-c", "touch \"$0.heard\""]);
        let heard = || {
            let files = std::fs::read_dir(&dir).expect("the folder");
            files
                .flatten()
                .any(|file| file.path().extension().is_some_and(|end| end == "heard"))
        };
        let mut player = Player {
            players: &[("sh", &["-c", "exec sleep 60"]), NEXT],
            dir: dir.clone(),
            limit: Duration::from_millis(200),
        };
        let start = Instant::now();
        player.play(b"one".to_vec());
        assert!(start.elapsed() < Duration::from_secs(20), "{:?}", start.elapsed());
        assert!(!heard(), "long after what it is about");
        player.play(b"two".to_vec());
        assert!(heard());
        std::fs::remove_dir_all(dir).expect("the folder goes");
    }
}
