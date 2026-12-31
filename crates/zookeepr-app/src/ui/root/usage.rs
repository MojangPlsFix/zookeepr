//! Usage in the root (M4.U2, M4.U3, M4.U6; D49–D51): the rail's usage buttons come from the selected
//! environment's readings only; a button opens that provider's detail popover anchored to it, switches an open one
//! to it or closes its own; ↻ and the palette's `Reload usage` send `usage.refresh` to the selected environment's
//! core.
//!
//! The popover's texts depend on the clock (`3m ago`, `resets in 38m`): while it is open and the window is
//! focused, one timer waits for the next text change ([`usage_vm::next_change_ms`]); unfocused, none is armed and
//! the texts catch up on focus (AC-USAGE-08).

use std::time::Duration;

use gpui::{AppContext as _, Context, Entity, FocusHandle, Focusable as _, Pixels, Point, Subscription, Task, Window};
use zookeepr_proto::usage::Provider;

use super::RootView;
use super::front::ByItself as _;
use crate::ui::clock;
use crate::ui::rail::usage_button_height;
use crate::ui::usage_popover::{PopoverEvent, UsagePopover};
use crate::ui::window::AppConfig;
use crate::vm::rail::{Stop, UsageInput};
use crate::vm::usage::{self as usage_vm, Popover, UsageStore};

/// The open usage popover.
pub(super) struct OpenUsage {
    /// The rail button it was opened from: its anchor, filled while open.
    provider: Provider,
    /// What had the keys before the popover, or before the one it took the place of.
    invoker: Option<FocusHandle>,
    view: Entity<UsagePopover>,
    /// The next repaint of its clock texts; only while the window is focused.
    tick: Option<Task<()>>,
    _subs: [Subscription; 3],
}

impl RootView {
    /// The selected environment's readings, as the core last reported them.
    pub fn usage_store(&self) -> Option<&UsageStore> {
        self.session.as_ref().map(|s| &s.env().usage)
    }

    /// The open usage popover.
    pub fn usage_popover(&self) -> Option<&Entity<UsagePopover>> {
        self.usage.as_ref().map(|u| &u.view)
    }

    /// The rail button that has keyboard focus.
    pub fn rail_focus(&self, window: &Window, cx: &gpui::App) -> Option<Stop> {
        self.session.as_ref()?.rail.read(cx).focused_stop(window)
    }

    /// The rail's usage buttons: the selected environment's readings, the open popover's trigger filled.
    pub(crate) fn usage_inputs(&self, cx: &gpui::App) -> Vec<UsageInput> {
        let Some(store) = self.usage_store() else {
            return Vec::new();
        };
        let open = self.usage.as_ref().map(|u| u.provider);
        usage_vm::rail_inputs(store.readings(), open, show_remaining(cx))
    }

    /// `usage.refresh` to the selected environment's core (↻, palette `Reload usage`, AC-USAGE-07).
    pub(super) fn reload_usage(&mut self, cx: &mut Context<Self>) {
        if let Some(s) = self.session.as_mut() {
            let env = s.selected;
            let sent = s.envs[env].usage_refresh();
            self.tell_unsent(env, sent, "reload the usage", cx);
        }
    }

    /// Environment `env`'s readings changed or its reload was answered.
    pub(super) fn usage_changed(&mut self, env: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.session.as_ref().is_some_and(|s| s.selected == env) {
            self.refresh_rail(cx);
            self.sync_usage(window, cx);
        }
    }

    /// A click or `Enter` on `provider`'s rail button: closes its own popover, else opens it (in place of another
    /// provider's).
    pub(super) fn toggle_usage(&mut self, provider: Provider, window: &mut Window, cx: &mut Context<Self>) {
        if self.usage.as_ref().is_some_and(|u| u.provider == provider) {
            self.close_usage(window, cx);
        } else {
            self.open_usage(provider, window, cx);
        }
    }

    /// The popover of `provider`'s button, focus on its ↻ (AC-USAGE-09).
    fn open_usage(&mut self, provider: Provider, window: &mut Window, cx: &mut Context<Self>) {
        let Some((model, bottom)) = self.usage_view_state(provider, cx) else {
            return;
        };
        let view = cx.new(|cx| UsagePopover::new(model, bottom, cx));
        let subs = [
            cx.subscribe_in(&view, window, |this, _, event: &PopoverEvent, window, cx| match event {
                PopoverEvent::Refresh => this.reload_usage(cx),
                PopoverEvent::Dismiss => this.close_usage(window, cx),
                PopoverEvent::PressedOutside(at) => {
                    if !this.on_usage_button(*at, window, cx) {
                        this.close_usage(window, cx);
                    }
                }
            }),
            cx.observe_window_activation(window, |this, window, cx| this.sync_usage(window, cx)),
            cx.observe_global_in::<AppConfig>(window, |this, window, cx| this.sync_usage(window, cx)),
        ];
        let invoker = match self.usage.take() {
            Some(open) => open.invoker,
            None => self.chrome_focus(window, cx),
        };
        self.focus_opened(&view.focus_handle(cx), window, cx);
        self.usage = Some(OpenUsage {
            provider,
            invoker,
            view,
            tick: None,
            _subs: subs,
        });
        self.refresh_rail(cx);
        self.sync_usage(window, cx);
    }

    /// Whether `at` is on a rail usage button, whose own click then switches or closes the popover.
    fn on_usage_button(&self, at: Point<Pixels>, window: &Window, cx: &Context<Self>) -> bool {
        let Some(s) = self.session.as_ref() else { return false };
        let model = s.rail.read(cx).model();
        let height = usage_button_height(cx);
        let insets = model
            .usage
            .iter()
            .filter_map(|u| model.usage_bottom_inset(u.provider, height));
        let window_height = f32::from(window.viewport_size().height);
        usage_vm::on_trigger((f32::from(at.x), f32::from(at.y)), window_height, insets, height)
    }

    /// Escape, a click outside or on the trigger: the popover goes and focus returns to where it was.
    pub(super) fn close_usage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.usage.take() else { return };
        self.refresh_rail(cx);
        self.refocus(open.invoker, window, cx);
        cx.notify();
    }

    /// The popover goes with its window (AC-TRAY-01).
    pub(super) fn drop_usage(&mut self, cx: &mut Context<Self>) {
        if self.usage.take().is_some() {
            self.refresh_rail(cx);
        }
    }

    /// The popover's content at the clock's now and its anchor (the rail as last built); `None` when its trigger is
    /// gone.
    fn usage_view_state(&self, provider: Provider, cx: &Context<Self>) -> Option<(Popover, f32)> {
        let s = self.session.as_ref()?;
        let bottom = s
            .rail
            .read(cx)
            .model()
            .usage_bottom_inset(provider, usage_button_height(cx))?;
        let now = i64::try_from(self.clock.unix_ms()).unwrap_or(i64::MAX);
        let offset = |at| clock::utc_offset_s(cx, at);
        let model = usage_vm::popover(s.env().usage.readings(), provider, now, &offset, show_remaining(cx))?;
        Some((model, bottom))
    }

    /// The open popover follows the readings and the clock, and its tick follows window focus; it closes when
    /// its trigger is gone (the provider stopped showing).
    pub(super) fn sync_usage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(provider) = self.usage.as_ref().map(|u| u.provider) else {
            return;
        };
        let Some((model, bottom)) = self.usage_view_state(provider, cx) else {
            self.close_usage(window, cx);
            return;
        };
        let wait = window.is_window_active().then(|| {
            let now = i64::try_from(self.clock.unix_ms()).unwrap_or(i64::MAX);
            let readings = self.usage_store().map(UsageStore::readings).unwrap_or_default();
            Duration::from_millis(usage_vm::next_change_ms(readings, provider, now))
        });
        let Some(open) = self.usage.as_mut() else { return };
        open.view.update(cx, |view, cx| view.update(model, bottom, cx));
        open.tick = wait.map(|wait| {
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(wait).await;
                let _ = this.by_itself_in(cx, |this, window, cx| this.sync_usage(window, cx));
            })
        });
    }
}

/// `[usage] show_remaining`.
pub(super) fn show_remaining(cx: &gpui::App) -> bool {
    cx.try_global::<AppConfig>()
        .is_some_and(|c| c.config().usage.show_remaining)
}
