//! Usage in the root (M4.U2, M4.U3, M4.U6; D49–D51): the rail's usage buttons come from the selected
//! environment's readings only; a button opens the detail popover anchored to it; ↻ and the palette's
//! `Reload usage` send `usage.refresh` to the selected environment's core.
//!
//! The popover's texts depend on the clock (`3m ago`, `resets in 38m`): while it is open and the window is
//! focused, one timer waits for the next text change ([`usage_vm::next_change_ms`]); unfocused, none is armed and
//! the texts catch up on focus (AC-USAGE-08).

use std::time::Duration;

use gpui::{AppContext as _, Context, Entity, Subscription, Task, Window};
use zookeepr_proto::usage::Provider;

use super::RootView;
use crate::ui::clock;
use crate::ui::rail::usage_button_height;
use crate::ui::usage_popover::{PopoverEvent, UsagePopover};
use crate::vm::rail::{Stop, UsageInput};
use crate::vm::usage::{self as usage_vm, Popover, UsageStore};

/// The open usage popover.
pub(super) struct OpenUsage {
    /// The rail button it was opened from: its anchor, filled while open, and where focus returns.
    provider: Provider,
    view: Entity<UsagePopover>,
    /// The next repaint of its clock texts; only while the window is focused.
    tick: Option<Task<()>>,
    _subs: [Subscription; 2],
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
    pub(super) fn usage_inputs(&self) -> Vec<UsageInput> {
        let Some(store) = self.usage_store() else {
            return Vec::new();
        };
        usage_vm::rail_inputs(store.readings(), self.usage.as_ref().map(|u| u.provider))
    }

    /// `usage.refresh` to the selected environment's core (↻, palette `Reload usage`, AC-USAGE-07).
    pub(super) fn reload_usage(&mut self) {
        if let Some(s) = self.session.as_mut() {
            s.envs[s.selected].usage_refresh();
        }
    }

    /// Environment `env`'s readings changed or its reload was answered.
    pub(super) fn usage_changed(&mut self, env: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.session.as_ref().is_some_and(|s| s.selected == env) {
            self.refresh_rail(cx);
            self.sync_usage(window, cx);
        }
    }

    /// The popover of `provider`'s button, focus on its ↻ (AC-USAGE-09).
    pub(super) fn open_usage(&mut self, provider: Provider, window: &mut Window, cx: &mut Context<Self>) {
        let Some((model, bottom)) = self.usage_view_state(provider, cx) else {
            return;
        };
        let view = cx.new(|cx| UsagePopover::new(model, bottom, cx));
        let subs = [
            cx.subscribe_in(&view, window, |this, _, event: &PopoverEvent, window, cx| match event {
                PopoverEvent::Refresh => this.reload_usage(),
                PopoverEvent::Dismiss => this.close_usage(window, cx),
            }),
            cx.observe_window_activation(window, |this, window, cx| this.sync_usage(window, cx)),
        ];
        view.update(cx, |view, cx| view.focus_refresh(window, cx));
        self.usage = Some(OpenUsage {
            provider,
            view,
            tick: None,
            _subs: subs,
        });
        self.refresh_rail(cx);
        self.sync_usage(window, cx);
    }

    /// Escape or a click outside: the popover goes and focus returns to its trigger.
    pub(super) fn close_usage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.usage.take() else { return };
        self.refresh_rail(cx);
        let stop = Stop::Usage(open.provider);
        let rail = self.session.as_ref().map(|s| s.rail.clone());
        let refocused = rail.is_some_and(|rail| rail.update(cx, |rail, cx| rail.focus_stop(&stop, window, cx)));
        if !refocused {
            self.focus_terminal(window, cx);
        }
        cx.notify();
    }

    /// The popover's rows at the clock's now and its anchor (the rail as last built); `None` when its trigger is
    /// gone.
    fn usage_view_state(&self, provider: Provider, cx: &Context<Self>) -> Option<(Popover, f32)> {
        let s = self.session.as_ref()?;
        let bottom = s
            .rail
            .read(cx)
            .model()
            .usage_bottom_inset(provider, usage_button_height(cx))?;
        let now = i64::try_from(self.clock.unix_ms()).unwrap_or(i64::MAX);
        let model = usage_vm::popover(s.env().usage.readings(), now, &|at| clock::utc_offset_s(cx, at))?;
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
            Duration::from_millis(usage_vm::next_change_ms(readings, now))
        });
        let Some(open) = self.usage.as_mut() else { return };
        open.view.update(cx, |view, cx| view.update(model, bottom, cx));
        open.tick = wait.map(|wait| {
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(wait).await;
                let _ = this.update_in(cx, |this, window, cx| this.sync_usage(window, cx));
            })
        });
    }
}
