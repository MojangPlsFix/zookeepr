//! The root's side of the sounds (AC-NOTIF-25, AC-CONFIG-23): the one of a notice that was raised, and the step of the
//! settings page that chooses one, where each is heard as it is chosen. The decisions are `vm/sounds.rs`; what plays them is installed as the [`Sounds`]
//! global. Without it (the UI suite, the e2e app) nothing is heard.

use std::path::PathBuf;

use gpui::{App, BorrowAppContext as _, Context, Global, PathPromptOptions, Window};
use toml::Value;

use super::RootView;
use crate::ui::window::AppConfig;
use crate::vm::attention::Kind;
use crate::vm::palette::Mode;
use crate::vm::sounds::{self, Moment, Pace, Play, Row, items};

/// What plays the sounds, and when a notice was heard last.
pub struct Sounds {
    pace: Pace,
    play: Box<dyn Fn(Play)>,
}

impl Global for Sounds {}

impl Sounds {
    pub fn install(cx: &mut App, play: Box<dyn Fn(Play)>) {
        cx.set_global(Sounds {
            pace: Pace::default(),
            play,
        });
    }
}

impl RootView {
    /// A notice of `kind` was raised at `now`.
    pub(super) fn sound(kind: Kind, now: u64, cx: &mut App) {
        let notify = &AppConfig::get(cx).config().notify;
        if !notify.sound || !cx.has_global::<Sounds>() {
            return;
        }
        let sound = notify.sound_for(Moment::of(kind));
        if let Some(play) = sounds::play(sound, notify.sound_volume, false) {
            cx.update_global::<Sounds, _>(|sounds, _| {
                if sounds.pace.may(now) {
                    (sounds.play)(play);
                }
            });
        }
    }

    /// The user hears the sound for `moment` as it is now, whether the sounds are on or not.
    pub(super) fn try_sound(moment: Moment, cx: &App) {
        let notify = &AppConfig::get(cx).config().notify;
        let play = sounds::play(notify.sound_for(moment), notify.sound_volume, true);
        if let (Some(play), Some(sounds)) = (play, cx.try_global::<Sounds>()) {
            (sounds.play)(play);
        }
    }

    /// The step of the sound for `moment`.
    pub(super) fn choose_sound(&mut self, moment: Moment, window: &mut Window, cx: &mut Context<Self>) {
        let palette = sounds::palette(moment, AppConfig::get(cx).config().notify.sound_for(moment));
        self.open_palette(palette, window, cx);
    }

    /// The row `key` of the step for `moment` was chosen: it is used and heard, and the step stays; for a file of his own the
    /// system asks.
    pub(super) fn sound_chosen(&mut self, moment: Moment, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        match sounds::of_row(key) {
            Some(Row::Value(value)) => {
                self.set_sound(moment, value, cx);
                let rows = items(moment, AppConfig::get(cx).config().notify.sound_for(moment));
                if let Some(view) = &self.palette {
                    view.update(cx, |view, cx| view.replace_chooser(&Mode::Sound(moment), rows, cx));
                }
            }
            Some(Row::Own) => {
                self.close_palette(window, cx);
                Self::choose_sound_file(moment, cx);
            }
            None => {}
        }
    }

    fn set_sound(&mut self, moment: Moment, value: &str, cx: &mut Context<Self>) {
        self.change_setting(moment.path(), Some(&Value::String(value.to_owned())), cx);
        if AppConfig::get(cx).config().notify.sound_for(moment) == value {
            Self::try_sound(moment, cx);
        }
    }

    /// The system's chooser.
    fn choose_sound_file(moment: Moment, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            // The app may be gone by now.
            let _ = this.update(cx, |_, cx| Self::take_sound_file(moment, path, cx));
        })
        .detach();
    }

    /// The user chose the file at `path`. It is read once before it is taken, off the UI thread.
    pub fn take_sound_file(moment: Moment, path: PathBuf, cx: &mut Context<Self>) {
        let read = cx.background_executor().spawn(async move {
            let name = path.to_string_lossy().into_owned();
            let wav = crate::sound_sys::read(&path)?;
            sounds::wav::at_volume(&wav, 100)?;
            Ok::<_, String>(name)
        });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            // The app may be gone by now.
            let _ = this.update(cx, |root, cx| match read {
                Ok(path) => root.set_sound(moment, &path, cx),
                Err(why) => root.refuse_setting(moment.path(), format!("Not taken: {why}."), cx),
            });
        })
        .detach();
    }
}
