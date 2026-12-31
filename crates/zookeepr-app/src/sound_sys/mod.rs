//! Plays a sound (AC-NOTIF-25): Windows' own `PlaySoundW` ([`windows`]), on Linux the player the desktop has ([`linux`]),
//! silent without one. On a thread of its own, which starts with the first sound. It also asks the system whether the user may
//! be told something now ([`free`]) and whether he is there ([`away`]). No decisions live here: what is played, and what keeps
//! zookeepr quiet, is `vm/sounds.rs`.

use std::cell::OnceCell;
use std::fs::File;
use std::io::Read as _;
use std::path::Path;
use std::sync::mpsc;

use crate::vm::sounds::wav::{MAX_BYTES, at_volume};
use crate::vm::sounds::{From, Play};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as platform;

/// What plays the sounds of this app.
pub fn player() -> Box<dyn Fn(Play)> {
    let orders = OnceCell::new();
    Box::new(move |play| {
        if let Some(orders) = orders.get_or_init(start) {
            // The thread lives as long as the app.
            let _ = mpsc::Sender::send(orders, play);
        }
    })
}

fn start() -> Option<mpsc::Sender<Play>> {
    let (orders, queue) = mpsc::channel::<Play>();
    let thread = std::thread::Builder::new().name("sounds".into()).spawn(move || {
        let mut player = platform::Player::default();
        while let Ok(mut play) = queue.recv() {
            // One tries the next before the last was heard.
            while let Ok(later) = queue.try_recv() {
                play = later;
            }
            if !play.tried && !free() {
                continue;
            }
            let wav = match &play.from {
                From::Ours(wav) => at_volume(wav, play.volume).map_err(str::to_owned),
                From::File(path) => read(path).and_then(|wav| Ok(at_volume(&wav, play.volume)?)),
            };
            match wav {
                Ok(wav) => player.play(wav),
                Err(error) => tracing::warn!("a sound is not played: {error}"),
            }
        }
    });
    match thread {
        Ok(_) => Some(orders),
        Err(error) => {
            tracing::error!(%error, "no thread for the sounds");
            None
        }
    }
}

/// Stands in for a desktop whose user is there and may be told: a hidden one of Windows says that it is busy
/// (testing/E2E.md §2.10).
#[cfg(feature = "test-hooks")]
const TEST_DESKTOP: &str = "ZOOKEEPR_TEST_DESKTOP";

/// Whether the user may be told something now, by a sound or a notification. Blocking: call it off the UI thread.
pub fn free() -> bool {
    #[cfg(feature = "test-hooks")]
    if std::env::var_os(TEST_DESKTOP).is_some() {
        return true;
    }
    platform::free()
}

/// Whether nobody sits at the computer: its screen is locked, or nothing was typed or moved for
/// [`crate::vm::notices::AWAY_MS`]. Blocking, as [`free`].
pub fn away() -> bool {
    #[cfg(feature = "test-hooks")]
    if std::env::var_os(TEST_DESKTOP).is_some() {
        return false;
    }
    platform::away()
}

/// The file at `path`, as much of it as may be heard; why not else.
pub fn read(path: &Path) -> Result<Vec<u8>, String> {
    let mut wav = Vec::new();
    let read = File::open(path).and_then(|file| file.take(MAX_BYTES).read_to_end(&mut wav));
    read.map(|_| wav).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use std::io::{Seek as _, SeekFrom, Write as _};

    use super::*;

    /// AC-NOTIF-25: of a long file its beginning is heard, however large it is.
    #[test]
    fn a_large_file_is_taken() {
        let path = std::env::temp_dir().join(format!("zk-large-{}.wav", std::process::id()));
        let mut head = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x02\0".to_vec();
        head.extend(44_100u32.to_le_bytes());
        head.extend(176_400u32.to_le_bytes());
        head.extend([4, 0, 16, 0]);
        head.extend(b"data");
        head.extend(20_000_000u32.to_le_bytes());
        let mut file = File::create(&path).expect("a file");
        file.write_all(&head).expect("a file");
        // Two minutes, without writing them.
        file.seek(SeekFrom::Start(20_000_043)).expect("a file");
        file.write_all(&[0]).expect("a file");
        let heard = read(&path).and_then(|wav| Ok(at_volume(&wav, 100)?));
        std::fs::remove_file(&path).expect("the file goes");
        assert_eq!(heard.expect("a sound").len(), 44 + 44_100 * 4 * 10);
    }
}
