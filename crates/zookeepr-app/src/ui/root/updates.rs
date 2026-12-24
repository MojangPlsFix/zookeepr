//! The app's own update in the root (D55): the release check at the start and once a day, its notification, the rail's
//! button and the card, and "Update now" up to the restart. The decisions are `vm::update`; the check, the download and
//! the installer run on threads of their own (`update_sys`) and report here.
//!
//! Between two checks one timer sleeps for the whole day (D15); a window that gains focus catches up on a failed one.
//! An instance with its own `ZOOKEEPR_HOME` has none of this unless a test server is configured (`Source::of`).

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    App, AppContext as _, BorrowAppContext as _, ClipboardItem, Context, Entity, FocusHandle, Subscription, Task,
    Window,
};
use zookeepr_proto::release::{Answer, Source, Version};

use super::{RootEvent, RootView, Toasts};
use crate::ui::rail::usage_button_height;
use crate::ui::tray::Mailbox;
use crate::ui::update_card::{CardEvent, UpdateCard};
use crate::ui::window::{AppConfig, native_launch, state_dir};
use crate::update_sys;
use crate::vm::rail::{BUTTON, UpdateButton};
use crate::vm::update::{Action, CHECK_EVERY_MS, COMMAND, TITLE, TOAST_BODY, Updates};
use crate::vm::usage::on_trigger;

type Job<A, R> = Arc<dyn Fn(A) -> Result<R, String> + Send + Sync>;

/// The three jobs, each run on a thread of its own.
#[derive(Clone)]
pub struct Jobs {
    pub check: Job<(), Answer>,
    pub fetch: Job<Version, ()>,
    /// `Ok`: the app quits now, and the new one starts.
    pub install: Job<(), ()>,
}

enum Event {
    /// The check of this number answered.
    Checked(u64, Result<Answer, String>),
    Stepped(Result<(), String>),
}

struct OpenCard {
    view: Entity<UpdateCard>,
    /// What had the keys when it took them.
    invoker: Option<FocusHandle>,
    _events: Subscription,
}

/// The root's update state.
pub(super) struct UpdateNotice {
    vm: Updates,
    jobs: Jobs,
    events: Mailbox<Event>,
    /// The number of the latest check: the answer of one it replaced is not news.
    check: u64,
    /// Sleeps until the next check.
    next: Option<Task<()>>,
    card: Option<OpenCard>,
    _pump: Task<()>,
}

/// Starts the update notice of `root`, for an app that looks for updates.
pub fn follow_updates(root: &Entity<RootView>, cx: &mut App) {
    if Source::of(|key| std::env::var(key).ok()).is_none() {
        return;
    }
    let (Ok(state), Some(running)) = (state_dir(), Version::parse(env!("CARGO_PKG_VERSION"))) else {
        return;
    };
    let dir: Arc<Path> = state.join(update_sys::DIR).into();
    let failure = update_sys::take_failure(&dir);
    if let Some(why) = &failure {
        tracing::error!(shown = true, detail = why, "the update failed");
    }
    let at = update_sys::installation();
    let replaceable = at.is_some();
    let zookeepr: Arc<Path> = native_launch().program.into();
    let jobs = Jobs {
        check: {
            let zookeepr = zookeepr.clone();
            Arc::new(move |()| update_sys::check(&zookeepr))
        },
        fetch: {
            let dir = dir.clone();
            Arc::new(move |version| update_sys::fetch(&zookeepr, &version, &dir))
        },
        install: Arc::new(move |()| match &at {
            Some(at) => update_sys::install(at, &dir),
            None => Err("no installer made this installation".to_owned()),
        }),
    };
    root.update(cx, |root, cx| {
        root.start_updates(running, replaceable, failure, jobs, cx)
    });
}

fn wanted(cx: &App) -> bool {
    cx.try_global::<AppConfig>()
        .is_none_or(|config| config.config().app.check_updates)
}

impl RootView {
    /// The notice of an app of version `running`, which asks for the first time now.
    pub fn start_updates(
        &mut self,
        running: Version,
        replaceable: bool,
        failure: Option<String>,
        jobs: Jobs,
        cx: &mut Context<Self>,
    ) {
        let vm = Updates::new(running, self.ui.updates.clone(), wanted(cx), replaceable, failure);
        let events: Mailbox<Event> = Mailbox::default();
        let inbox = events.clone();
        let pump = cx.spawn(async move |this, cx| {
            loop {
                let events = inbox.next().await;
                crate::ui::press::released(cx).await;
                for event in events {
                    if this.update(cx, |this, cx| this.update_event(event, cx)).is_err() {
                        return;
                    }
                }
            }
        });
        self.updates = Some(UpdateNotice {
            vm,
            jobs,
            events,
            check: 0,
            next: None,
            card: None,
            _pump: pump,
        });
        self.updates_changed(cx);
        self.show_unseen_update(cx);
        self.check_updates(cx);
    }

    /// As if version `seen` had run here before.
    #[cfg(feature = "ui-test")]
    pub fn remember_seen_version(&mut self, seen: &str) {
        self.ui.updates.seen = Version::parse(seen);
    }

    /// The update notice's state, for the control channel and tests.
    pub fn updates(&self) -> Option<&Updates> {
        self.updates.as_ref().map(|u| &u.vm)
    }

    /// Whether the card has something to say on its own ([`Updates::unseen`]).
    pub fn update_unseen(&self) -> bool {
        self.updates.as_ref().is_some_and(|u| u.vm.unseen())
    }

    /// The open update card.
    pub fn update_card(&self) -> Option<&Entity<UpdateCard>> {
        self.updates.as_ref()?.card.as_ref().map(|card| &card.view)
    }

    /// Asks now, unless `[app] check_updates` is off.
    fn check_updates(&mut self, cx: &mut Context<Self>) {
        if !wanted(cx) {
            return;
        }
        let now = self.clock.unix_ms();
        let Some(updates) = self.updates.as_mut() else { return };
        updates.next = None;
        updates.vm.asked(now);
        updates.check += 1;
        let (number, check, events) = (updates.check, updates.jobs.check.clone(), updates.events.clone());
        std::thread::spawn(move || events.push(Event::Checked(number, check(()))));
    }

    /// A window gained focus: asks again when the last check failed or the timer slept through the day.
    pub fn check_updates_when_due(&mut self, cx: &mut Context<Self>) {
        let now = self.clock.unix_ms();
        if self.updates.as_ref().is_some_and(|u| u.vm.due(now)) {
            self.check_updates(cx);
        }
    }

    /// `[app] check_updates` may have changed.
    pub(super) fn updates_config_changed(&mut self, cx: &mut Context<Self>) {
        let on = wanted(cx);
        let Some(updates) = self.updates.as_mut() else { return };
        let ask = updates.vm.enable(on);
        if !on {
            updates.next = None;
        }
        self.updates_changed(cx);
        if ask {
            self.check_updates(cx);
        }
    }

    fn update_event(&mut self, event: Event, cx: &mut Context<Self>) {
        let Some(updates) = self.updates.as_mut() else { return };
        match event {
            Event::Checked(number, _) if number != updates.check => return,
            Event::Checked(_, checked) => {
                let told = match checked {
                    Ok(answer) => updates.vm.answered(answer),
                    // Offline is no news: only the log says so.
                    Err(why) => {
                        tracing::info!("the update check failed: {why}");
                        updates.vm.unanswered();
                        None
                    }
                };
                updates.next = wanted(cx).then(|| {
                    cx.spawn(async move |this, cx| {
                        let day = Duration::from_millis(CHECK_EVERY_MS);
                        cx.background_executor().timer(day).await;
                        let _ = this.update(cx, |this, cx| this.check_updates(cx));
                    })
                });
                if let Some(version) = told {
                    self.raise_update_toast(&version, cx);
                }
            }
            Event::Stepped(done) => {
                if let Err(why) = &done {
                    tracing::error!(shown = true, detail = why, "the update failed");
                }
                let installed = *updates.vm.stage() == crate::vm::update::Stage::Installing;
                if updates.vm.stepped(done) {
                    if installed {
                        self.flush(cx);
                        cx.emit(RootEvent::Quit);
                        return;
                    }
                    let (install, events) = (updates.jobs.install.clone(), updates.events.clone());
                    std::thread::spawn(move || events.push(Event::Stepped(install(()))));
                }
            }
        }
        self.updates_changed(cx);
        self.show_unseen_update(cx);
    }

    fn raise_update_toast(&self, version: &Version, cx: &mut Context<Self>) {
        let enabled = cx
            .try_global::<AppConfig>()
            .is_none_or(|config| config.config().notify.os_toasts);
        if !enabled || !cx.has_global::<Toasts>() {
            return;
        }
        let title = TITLE.replace("{version}", &version.to_string());
        let now_ms = self.now_ms(cx);
        cx.update_global::<Toasts, _>(|toasts, _| toasts.raise_update(title, TOAST_BODY, now_ms));
    }

    /// What the rail, the card and `ui.json` show of the state.
    fn updates_changed(&mut self, cx: &mut Context<Self>) {
        let bottom = self.update_inset(cx);
        let Some(updates) = self.updates.as_mut() else { return };
        match (updates.vm.card(), &updates.card) {
            (Some(card), Some(open)) => {
                open.view.update(cx, |view, cx| view.update(card, bottom, cx));
                // Whatever it says is on screen.
                updates.vm.card_opened();
            }
            (None, _) => updates.card = None,
            _ => {}
        }
        if self.ui.updates != *updates.vm.memory() {
            self.ui.updates = updates.vm.memory().clone();
            self.changed(cx);
        }
        self.refresh_rail(cx);
        cx.notify();
    }

    /// The card stands beside its button, which the count of new errors moves up.
    pub(super) fn place_update_card(&self, cx: &mut Context<Self>) {
        if let Some(view) = self.update_card() {
            let bottom = self.update_inset(cx);
            view.update(cx, |view, cx| view.place(bottom, cx));
        }
    }

    fn update_inset(&self, cx: &gpui::App) -> f32 {
        self.session.as_ref().map_or(0.0, |s| {
            s.rail.read(cx).model().update_bottom_inset(usage_button_height(cx))
        })
    }

    /// The rail's update button.
    pub(super) fn rail_update(&self) -> Option<UpdateButton> {
        let updates = self.updates.as_ref()?;
        Some(UpdateButton {
            tooltip: updates.vm.card()?.title,
            open: updates.card.is_some(),
        })
    }

    /// News of the running version and a failed update open the card on their own, without taking the focus, once there
    /// is a window with nothing else open: `Set up your agents?` comes first.
    pub(super) fn show_unseen_update(&mut self, cx: &mut Context<Self>) {
        if self.update_unseen() && !self.covered() {
            self.open_update(cx);
        }
    }

    fn open_update(&mut self, cx: &mut Context<Self>) {
        let bottom = self.update_inset(cx);
        let (Some(updates), Some(handle)) = (self.updates.as_mut(), self.window) else {
            return;
        };
        let Some(card) = updates.vm.card() else { return };
        updates.vm.card_opened();
        let view = cx.new(|cx| UpdateCard::new(card, bottom, cx));
        let events = cx.subscribe(&view, move |_, _, event: &CardEvent, cx| {
            let (root, event) = (cx.weak_entity(), *event);
            cx.defer(move |cx| {
                // The window may be gone, and the card with it.
                let _ = cx.update_window(handle, |_, window, cx| {
                    root.update(cx, |root, cx| root.card_event(event, window, cx))
                });
            });
        });
        updates.card = Some(OpenCard {
            view,
            invoker: None,
            _events: events,
        });
        self.updates_changed(cx);
    }

    /// A click or `Enter` on the rail's update button.
    pub(super) fn toggle_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.update_card().is_some() {
            self.close_update(window, cx);
            return;
        }
        let invoker = self.chrome_focus(window, cx);
        self.open_update(cx);
        if let Some(card) = self.updates.as_mut().and_then(|updates| updates.card.as_mut()) {
            card.invoker = invoker;
            let view = card.view.clone();
            view.update(cx, |view, cx| view.focus_button(window, cx));
        }
    }

    /// The notification was clicked: the card opens, or stays open.
    pub(super) fn open_update_card(&mut self, cx: &mut Context<Self>) {
        if self.update_card().is_none() {
            self.open_update(cx);
        }
    }

    fn card_event(&mut self, event: CardEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            CardEvent::Run(Action::Update) => self.update_now(cx),
            CardEvent::Run(Action::Copy) => cx.write_to_clipboard(ClipboardItem::new_string(COMMAND.to_owned())),
            CardEvent::Run(Action::Close) | CardEvent::Dismiss => self.close_update(window, cx),
            CardEvent::PressedOutside(at) => {
                // A press on the button closes the card by its own click.
                let at = (f32::from(at.x), f32::from(at.y));
                let height = f32::from(window.viewport_size().height);
                if !on_trigger(at, height, [self.update_inset(cx)], BUTTON) {
                    self.close_update(window, cx);
                }
            }
        }
    }

    fn update_now(&mut self, cx: &mut Context<Self>) {
        let Some(updates) = self.updates.as_mut() else { return };
        let Some(version) = updates.vm.start() else { return };
        let (fetch, events) = (updates.jobs.fetch.clone(), updates.events.clone());
        std::thread::spawn(move || events.push(Event::Stepped(fetch(version))));
        self.updates_changed(cx);
    }

    /// The card goes; news on it were seen. Focus it held goes back to where it was.
    fn close_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(updates) = self.updates.as_mut() else { return };
        let Some(open) = updates.card.take() else { return };
        let focused = open.view.read(cx).focused(window);
        updates.vm.card_closed();
        self.updates_changed(cx);
        if focused {
            self.refocus(open.invoker, window, cx);
        }
    }

    /// The window is gone, and the card with it.
    pub(super) fn drop_update_card(&mut self) {
        if let Some(updates) = self.updates.as_mut()
            && updates.card.take().is_some()
        {
            updates.vm.card_closed();
        }
    }
}
