//! System notifications.
// zookeepr patch: not built in. zookeepr sends its own over the zbus it links anyway, and `notify-rust` brought a second
// zbus into the program.

use gpui::{ForegroundExecutor, SystemNotification, SystemNotificationResponse};

pub(crate) struct SystemNotificationState;

impl SystemNotificationState {
    pub(crate) fn new() -> Self {
        Self
    }

    pub(crate) fn show(&self, _app_name: Option<&str>, _notification: SystemNotification) {
        log::warn!("GPUI's system notifications are not built in (zookeepr patch)");
    }

    pub(crate) fn dismiss(&self, _tag: &str) {}

    pub(crate) fn on_response(
        &mut self,
        _executor: &ForegroundExecutor,
        _callback: Box<dyn FnMut(SystemNotificationResponse)>,
    ) {
    }
}
