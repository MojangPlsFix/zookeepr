//! Windows toasts (M3.U9, D30, D28a): `ToastNotificationManager` under the app's AppUserModelID. At start the app
//! registers the AUMID in `HKCU\Software\Classes\AppUserModelId\<AUMID>` (`DisplayName` "zookeepr", `IconUri` the
//! Huddle image), which lets an unpackaged build without a Start-menu shortcut show toasts, and reads the `IconUri`
//! back to pick the route (`vm::attention::icon_uri_verified`). A click raises the toast's `Activated` event while
//! the app runs, which reports the toast. A toast carries its id as the tag and its instance's group, by which it is taken
//! out of the Action Center again. What an earlier run left there is cleared at the start: its clicks reach nobody.
//!
//! IO shell: one thread owns the notifier and the shown toasts (a toast's `Activated` handler lives as long as its
//! object), in the implicit multithreaded apartment the `windows` crate joins on first use. The XML is
//! `vm::toast::toast_xml`.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::mpsc;

use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{
    ToastNotification, ToastNotificationHistory, ToastNotificationManager, ToastNotifier,
};
use windows::core::{HSTRING, IInspectable};

use super::{Clicks, Handle, Task};
use crate::tray_sys::windows::{hkcu_string, set_hkcu_string};
use crate::vm::attention::{
    APP_NAME, AUMID, AUMID_KEY, KEPT, Order, Toast, icon_uri_verified, registers_aumid, windows_route,
};
use crate::vm::toast::{file_uri, toast_xml};

/// Registers the AUMID with `icon` (the Huddle PNG) when this instance may ([`registers_aumid`], `own_home`: it has its
/// own `ZOOKEEPR_HOME`) and starts the toast thread, whose toasts are of `group`. A click on toast `id` calls `clicks(id)`
/// on a WinRT thread.
pub fn start(icon: &Path, own_home: bool, group: &str, clicks: Clicks) -> Result<Handle, String> {
    let icon = icon.to_string_lossy().into_owned();
    let read = || hkcu_string(AUMID_KEY, "IconUri").ok().flatten();
    let there = read().is_some_and(|icon| Path::new(&icon).is_file());
    if registers_aumid(own_home, there) {
        let registered = set_hkcu_string(AUMID_KEY, "DisplayName", APP_NAME)
            .and_then(|()| set_hkcu_string(AUMID_KEY, "IconUri", &icon));
        if let Err(e) = registered {
            tracing::warn!("registering the toast AppUserModelID {AUMID}: {e}");
        }
    }
    let read = read();
    let route = windows_route(icon_uri_verified(read.as_deref(), &icon, Path::new(&icon).is_file()));
    tracing::info!("toast icon route {}", route.name());
    let logo = file_uri(&icon);
    let (orders, queue) = mpsc::channel::<Task>();
    let group = HSTRING::from(group);
    std::thread::Builder::new()
        .name("toasts".into())
        .spawn(move || {
            let notifier = match ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(AUMID)) {
                Ok(notifier) => notifier,
                Err(e) => {
                    tracing::warn!("no toast notifier for {AUMID}: {e}");
                    return;
                }
            };
            let past = Past::new(group);
            past.clear();
            let mut shown: VecDeque<(u64, ToastNotification)> = VecDeque::with_capacity(KEPT);
            for (order, done) in queue {
                match order {
                    Order::Show(toast) => match show(&notifier, &toast, &logo, &past.group, &clicks) {
                        Ok(shown_toast) => {
                            if shown.len() == KEPT {
                                shown.pop_front();
                            }
                            shown.push_back((toast.id, shown_toast));
                        }
                        Err(e) => tracing::warn!("toast {}: {e}", toast.id),
                    },
                    Order::Withdraw(ids) => {
                        for id in ids {
                            let at = shown.iter().position(|(of, _)| *of == id);
                            if let Some((_, toast)) = at.and_then(|at| shown.remove(at)) {
                                hide(&notifier, &toast);
                            }
                            past.remove(id);
                        }
                    }
                    Order::WithdrawAll => {
                        for (_, toast) in shown.drain(..) {
                            hide(&notifier, &toast);
                        }
                        past.clear();
                        // Nobody may wait any more.
                        let _ = done.map(|done| done.send(()));
                    }
                }
            }
        })
        .map_err(|e| format!("toast thread: {e}"))?;
    Ok(Handle { orders, route })
}

/// Takes `toast` off the screen; one that left it already gives an error that changes nothing.
fn hide(notifier: &ToastNotifier, toast: &ToastNotification) {
    if let Err(e) = notifier.Hide(toast) {
        tracing::debug!("hiding a toast: {e}");
    }
}

/// This instance's toasts in the Action Center.
struct Past {
    /// `None` (logged) where Windows gives none: the toasts then stay until the user clears them.
    history: Option<ToastNotificationHistory>,
    app: HSTRING,
    group: HSTRING,
}

impl Past {
    fn new(group: HSTRING) -> Past {
        let history = ToastNotificationManager::History()
            .map_err(|e| tracing::warn!("no toast history: {e}"))
            .ok();
        Past {
            history,
            app: HSTRING::from(AUMID),
            group,
        }
    }

    fn remove(&self, toast: u64) {
        if let Some(history) = &self.history
            && let Err(e) = history.RemoveGroupedTagWithId(&tag(toast), &self.group, &self.app)
        {
            tracing::debug!("toast {toast} is gone already: {e}");
        }
    }

    fn clear(&self) {
        if let Some(history) = &self.history
            && let Err(e) = history.RemoveGroupWithId(&self.group, &self.app)
        {
            tracing::debug!("clearing the past toasts: {e}");
        }
    }
}

/// The tag of toast `id`.
fn tag(id: u64) -> HSTRING {
    HSTRING::from(id.to_string())
}

/// Shows one toast; returns it, to keep its `Activated` handler alive.
fn show(
    notifier: &ToastNotifier,
    toast: &Toast,
    logo: &str,
    group: &HSTRING,
    clicks: &Clicks,
) -> windows::core::Result<ToastNotification> {
    let document = XmlDocument::new()?;
    document.LoadXml(&HSTRING::from(toast_xml(toast, logo)))?;
    let shown = ToastNotification::CreateToastNotification(&document)?;
    let id = toast.id;
    shown.SetTag(&tag(id))?;
    shown.SetGroup(group)?;
    let clicks = clicks.clone();
    shown.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(
        move |_, _| {
            clicks(id);
            Ok(())
        },
    ))?;
    notifier.Show(&shown)?;
    Ok(shown)
}
