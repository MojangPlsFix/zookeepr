//! Windows: `PlaySoundW` from memory, and what Windows says of a moment to disturb the user.

#![allow(unsafe_code)]

use windows::UI::Notifications::{NotificationSetting, ToastNotificationManager, ToastNotificationMode};
use windows::core::HSTRING;
use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
use windows_sys::Win32::UI::Shell::SHQueryUserNotificationState;
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

use crate::vm::attention::AUMID;
use crate::vm::sounds::Presence;

#[derive(Default)]
pub struct Player {
    /// What plays now, read by Windows until the next call.
    playing: Vec<u8>,
}

impl Player {
    /// Starts `wav`, in place of what still plays.
    pub fn play(&mut self, wav: Vec<u8>) {
        self.stop();
        self.playing = wav;
        // SAFETY: with SND_MEMORY the pointer is to a whole WAV (`vm/sounds/wav.rs` wrote it), which stays in `self` and
        // unchanged until `stop` has ended its playing.
        let started = unsafe {
            PlaySoundW(
                self.playing.as_ptr().cast(),
                std::ptr::null_mut(),
                SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
            )
        };
        if started == 0 {
            tracing::warn!("Windows plays no sound (no device for it?)");
        }
    }

    fn stop(&self) {
        // SAFETY: a null name ends the sound of this process and returns once it reads no memory any more.
        unsafe { PlaySoundW(std::ptr::null(), std::ptr::null_mut(), 0) };
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop();
    }
}

fn presence() -> Presence {
    let mut state = 0;
    // SAFETY: `state` is a valid out pointer for the call.
    let asked = unsafe { SHQueryUserNotificationState(&mut state) };
    Presence::of(if asked >= 0 { state } else { 0 })
}

/// Whether the window in front is of this process.
fn ours_in_front() -> bool {
    let mut process = 0;
    // SAFETY: both take any window handle, a null one too; `process` is a valid out pointer.
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut process) };
    process == std::process::id()
}

/// Whether do not disturb is on (Windows 11; an older one does not say), or the user switched zookeepr's notifications off
/// in Windows.
fn disturbs_not() -> bool {
    let mode = ToastNotificationManager::GetDefault().and_then(|user| user.NotificationMode());
    let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(AUMID));
    let setting = notifier.and_then(|notifier| notifier.Setting());
    mode.is_ok_and(|mode| mode != ToastNotificationMode::Unrestricted)
        || setting.is_ok_and(|setting| setting != NotificationSetting::Enabled)
}

/// Whether a notice may be heard now.
pub fn may_be_heard() -> bool {
    presence().hears(ours_in_front(), disturbs_not())
}
