//! Windows toasts (M3.U9, D30, D28a): `ToastNotificationManager` under the app's AppUserModelID. At start the app
//! registers the AUMID in `HKCU\Software\Classes\AppUserModelId\<AUMID>` (`DisplayName` "zookeepr", `IconUri` the
//! Huddle image), which lets an unpackaged build without a Start-menu shortcut show toasts, and reads the `IconUri`
//! back to pick the route (`vm::attention::icon_uri_verified`). A click raises the toast's `Activated` event while
//! the app runs, which reports the toast.
//!
//! IO shell: one thread owns the notifier and the shown toasts (a toast's `Activated` handler lives as long as its
//! object), in the implicit multithreaded apartment the `windows` crate joins on first use. The XML is
//! `vm::toast::toast_xml`.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::mpsc;

use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager, ToastNotifier};
use windows::core::{HSTRING, IInspectable};

use super::Clicks;
use crate::tray_sys::windows::{hkcu_string, set_hkcu_string};
use crate::vm::attention::{
    APP_NAME, AUMID, AUMID_KEY, KEPT, Route, Toast, icon_uri_verified, registers_aumid, windows_route,
};
use crate::vm::toast::{file_uri, toast_xml};

/// Shows toasts from its own thread, which parks for the life of the app.
pub struct Notifier {
    send: mpsc::Sender<Toast>,
    route: Route,
}

impl Notifier {
    pub fn route(&self) -> Route {
        self.route
    }

    /// Queues `toast` for the toast thread.
    pub fn show(&self, toast: &Toast) {
        // The toast thread only ends when the notifier cannot be created, which it logged.
        let _ = self.send.send(toast.clone());
    }
}

/// Registers the AUMID with `icon` (the Huddle PNG) when this instance may ([`registers_aumid`], `own_home`: it has its
/// own `ZOOKEEPR_HOME`) and starts the toast thread. A click on toast `id` calls `clicks(id)` on a WinRT thread.
pub fn start(icon: &Path, own_home: bool, clicks: Clicks) -> Result<Notifier, String> {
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
    let (send, queue) = mpsc::channel::<Toast>();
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
            let mut shown = VecDeque::with_capacity(KEPT);
            for toast in queue {
                match show(&notifier, &toast, &logo, &clicks) {
                    Ok(shown_toast) => {
                        if shown.len() == KEPT {
                            shown.pop_front();
                        }
                        shown.push_back(shown_toast);
                    }
                    Err(e) => tracing::warn!("toast {}: {e}", toast.id),
                }
            }
        })
        .map_err(|e| format!("toast thread: {e}"))?;
    Ok(Notifier { send, route })
}

/// Shows one toast; returns it, to keep its `Activated` handler alive.
fn show(
    notifier: &ToastNotifier,
    toast: &Toast,
    logo: &str,
    clicks: &Clicks,
) -> windows::core::Result<ToastNotification> {
    let document = XmlDocument::new()?;
    document.LoadXml(&HSTRING::from(toast_xml(toast, logo)))?;
    let shown = ToastNotification::CreateToastNotification(&document)?;
    let id = toast.id;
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
