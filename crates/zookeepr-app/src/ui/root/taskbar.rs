//! The number of agents that need the user on the taskbar's button (AC-TRAY-34): the window title's count. What shows it
//! is installed as the [`Taskbar`] global; without it (the UI suite, the e2e app) nothing does.

use gpui::{App, Global, Window};

use super::RootView;
use crate::vm::dev_mark::DevMark;

type Show = Box<dyn Fn(Option<&Window>, u32)>;

/// What shows a number on the button of a window; without a window it takes the number away.
pub struct Taskbar(Show);

impl Global for Taskbar {}

impl Taskbar {
    pub fn install(cx: &mut App, show: Show) {
        cx.set_global(Taskbar(show));
    }

    /// The taskbar of this system. On Linux the number stands on the icon of the installed app, which an app with a
    /// home of its own (`mark`) leaves alone.
    pub fn platform(mark: DevMark) -> Show {
        #[cfg(windows)]
        {
            let _ = mark;
            Box::new(crate::tray_sys::taskbar::show)
        }
        #[cfg(not(windows))]
        {
            let show = crate::tray_sys::launcher::shower(None);
            Box::new(move |window, count| {
                if !mark.0 {
                    show(if window.is_some() { count } else { 0 });
                }
            })
        }
    }
}

impl RootView {
    /// The number follows the title's; `None`: the window is gone.
    pub(super) fn refresh_taskbar(&mut self, window: Option<&Window>, cx: &App) {
        let count = window.map_or(0, |_| self.title_count());
        if self.taskbar_count != count
            && let Some(taskbar) = cx.try_global::<Taskbar>()
        {
            (taskbar.0)(window, count);
            self.taskbar_count = count;
        }
    }
}
