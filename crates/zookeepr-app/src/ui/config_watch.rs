//! Applies a saved `config.toml` while a window is open, focused or not (AC-CONFIG-04): the file's folders are watched
//! ([`Watch`]), a burst of changes is left to settle, then the file is checked as on a focus. Tray-only nothing is
//! watched. No timer runs while the file rests (D15).

use std::future::poll_fn;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Poll, Waker};
use std::time::Duration;

use gpui::{Context, Task};

use crate::ui::tray::TrayApp;
use crate::vm::config::{Trigger, watched_dirs};
use crate::watch_sys::Watch;

/// How long the folder must rest before the file is read: an editor that truncates and writes, or removes and
/// renames, is done by then.
pub const SETTLE: Duration = Duration::from_millis(100);
/// The most rests waited for while the folder keeps changing.
const SETTLE_ROUNDS: usize = 20;

/// "Something changed", from the watch's thread to the UI thread.
#[derive(Clone, Default)]
struct Signal(Arc<Mutex<(bool, Option<Waker>)>>);

impl Signal {
    fn set(&self) {
        let waker = {
            let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            state.0 = true;
            state.1.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    /// Whether it was set since the last take.
    fn take(&self) -> bool {
        std::mem::take(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner).0)
    }

    async fn next(&self) {
        poll_fn(|cx| {
            let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            if std::mem::take(&mut state.0) {
                Poll::Ready(())
            } else {
                state.1 = Some(cx.waker().clone());
                Poll::Pending
            }
        })
        .await
    }
}

/// Watches `file` for `app` until the returned task is dropped.
pub fn watch(file: PathBuf, cx: &mut Context<TrayApp>) -> Task<()> {
    cx.spawn(async move |app, cx| {
        let signal = Signal::default();
        let mut watched: Option<(Vec<PathBuf>, Watch)> = None;
        loop {
            // The way to the file may lead through other folders since the last save (a link was replaced).
            let dirs = watched_dirs(&file, |path| std::fs::read_link(path).ok());
            if watched.as_ref().is_none_or(|(now, _)| *now != dirs) {
                let changed = signal.clone();
                watched = match Watch::start(&dirs, move || changed.set()) {
                    Ok(watch) => Some((dirs, watch)),
                    Err(e) => {
                        tracing::warn!("{} is not watched, a focus applies it: {e}", file.display());
                        None
                    }
                };
            }
            // What changed before the folders were watched counts too.
            if app.update(cx, |app, cx| app.check_config(Trigger::Change, cx)).is_err() {
                return;
            }
            signal.next().await;
            for _ in 0..SETTLE_ROUNDS {
                cx.background_executor().timer(SETTLE).await;
                if !signal.take() {
                    break;
                }
            }
        }
    })
}
