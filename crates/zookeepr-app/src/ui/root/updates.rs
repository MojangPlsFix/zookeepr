//! The app's own update in the root (D55): the release check at the start, every hour and by hand (`update.check`), the
//! rail's button, the card and the row on the settings page, and "Update now" up to the restart. The decisions are `vm::update`; the check, the download and
//! the installer run on threads of their own (`update_sys`) and report here.
//!
//! Between two checks one timer sleeps for the whole hour (D15); a window that gains focus catches up on a failed one.
//! An instance with its own `ZOOKEEPR_HOME` has none of this unless a test server is configured (`Source::of`).

use std::hash::{BuildHasher as _, Hasher as _, RandomState};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, AppContext as _, Context, Entity, FocusHandle, Subscription, Task, Window};
use zookeepr_proto::app_ask::UpdateChecked;
use zookeepr_proto::release::{Checked, Source, Version};

use super::front::ByItself as _;
use super::{RootEvent, RootView};
use crate::ui::rail::usage_button_height;
use crate::ui::tray::Mailbox;
use crate::ui::update_card::{CardEvent, UpdateCard};
use crate::ui::window::{AppConfig, native_launch, state_dir};
use crate::ui::{about, clock};
use crate::update_sys;
use crate::vm::notice::{Notice, NoticeKind};
use crate::vm::rail::{BUTTON, UpdateButton};
use crate::vm::settings::VERSION_ROW;
use crate::vm::update::{
    Action, CHECK_FAILED, CHECKING, COMMAND, Line, NONE, TITLE, Unanswered, Updates, told_development,
};
use crate::vm::usage::{moment_text, on_trigger};

type Job<A, R, E = String> = Arc<dyn Fn(A) -> Result<R, E> + Send + Sync>;

/// The three jobs, each run on a thread of its own.
#[derive(Clone)]
pub struct Jobs {
    /// Of an app that knows all about this release ([`Updates::known`]).
    pub check: Job<Option<Version>, Checked, Unanswered>,
    pub fetch: Job<Version, ()>,
    /// `Ok`: the app quits now, and the new one starts.
    pub install: Job<(), ()>,
}

enum Event {
    Checked(Result<Checked, Unanswered>),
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
            Arc::new(move |known: Option<Version>| update_sys::check(&zookeepr, known.as_ref()))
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
    // his-hand: the app starts, and has no window yet.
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
                    if this.by_itself(cx, |this, cx| this.update_event(event, cx)).is_err() {
                        return;
                    }
                }
            }
        });
        self.updates = Some(UpdateNotice {
            vm,
            jobs,
            events,
            next: None,
            card: None,
            _pump: pump,
        });
        self.updates_changed(cx);
        self.show_unseen_update(cx);
        self.check_updates(false, cx);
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

    /// Asks now, unless a check runs already; for the clock (not `by_hand`) only while `[app] check_updates` is on.
    fn check_updates(&mut self, by_hand: bool, cx: &mut Context<Self>) {
        if by_hand || wanted(cx) {
            self.start_check(by_hand, cx);
        }
    }

    /// An agent asks: nothing opens in the window for it, and a last answer that
    /// still holds ([`Updates::answers`]) is not asked for again.
    pub(super) fn check_updates_for_agent(&mut self, cx: &mut Context<Self>) {
        let now = self.clock.unix_ms();
        if self.updates.as_ref().is_some_and(|updates| !updates.vm.answers(now)) {
            self.start_check(false, cx);
        }
    }

    /// What an agent is told of the app's version; `None` while a check runs.
    pub(super) fn update_told(&self, cx: &App) -> Option<UpdateChecked> {
        match &self.updates {
            Some(updates) => (!updates.vm.asking()).then(|| updates.vm.told(self.moment(cx))),
            None => Some(told_development(&about::own(cx, None).version)),
        }
    }

    fn start_check(&mut self, by_hand: bool, cx: &mut Context<Self>) {
        let Some(updates) = self.updates.as_mut() else { return };
        if !updates.vm.ask(by_hand) {
            return;
        }
        updates.next = None;
        let (known, check, events) = (updates.vm.known(), updates.jobs.check.clone(), updates.events.clone());
        std::thread::spawn(move || events.push(Event::Checked(check(known))));
        self.sync_settings(cx);
    }

    /// `update.check`: asks now. The version's row on the open settings page comes into view, else a notice says it.
    pub(super) fn check_updates_by_hand(&mut self, cx: &mut Context<Self>) {
        self.check_updates(true, cx);
        if let Some(view) = self.settings().cloned() {
            view.update(cx, |view, cx| view.show_row(VERSION_ROW, cx));
        } else {
            self.notice = Some(Notice::new(NoticeKind::Progress, CHECKING.to_owned()));
            cx.notify();
        }
    }

    /// What the check the user waited for brought, where the settings page does not say it: a newer release opens its
    /// card, everything else is a notice.
    fn tell_checked(&mut self, cx: &mut Context<Self>) {
        if self.notice.as_ref().is_some_and(|notice| notice.text == CHECKING) {
            self.notice = None;
        }
        cx.notify();
        if self.settings.is_some() {
            return;
        }
        let Some(updates) = self.updates.as_ref() else { return };
        let failed = updates.vm.why_unanswered(self.moment(cx));
        let offer = updates.vm.offer().map(|offer| offer.version.to_string());
        self.notice = Some(match (failed, offer) {
            (Some(why), _) => Notice::new(NoticeKind::Error, CHECK_FAILED.replace("{why}", &why)),
            (None, None) => Notice::new(NoticeKind::Done, NONE.to_owned()),
            // Not over what the user opened meanwhile.
            (None, Some(version)) if self.covered() => {
                Notice::new(NoticeKind::Info, TITLE.replace("{version}", &version))
            }
            (None, Some(_)) => return self.open_update(cx),
        });
    }

    /// A moment (Unix ms) as the user's clock shows it.
    fn moment<'a>(&self, cx: &'a App) -> impl Fn(u64) -> String + use<'a> {
        let ms = |at: u64| i64::try_from(at).unwrap_or(i64::MAX);
        let now = ms(self.clock.unix_ms());
        move |at| moment_text(now, ms(at), clock::utc_offset_s(cx, ms(at)))
    }

    /// What the settings page says about the app's version.
    pub(super) fn version_line(&self, cx: &App) -> Line {
        match &self.updates {
            Some(updates) => updates.vm.line(self.moment(cx)),
            None => Line::development(&about::own(cx, None).version),
        }
    }

    /// The button beside a newer release on the settings page.
    pub(super) fn run_update(&mut self, action: Action, cx: &mut Context<Self>) {
        match action {
            Action::Update => {
                let version = self.updates.as_mut().and_then(|updates| updates.vm.start_by_hand());
                self.fetch_update(version, cx);
            }
            Action::Copy => self.copy_text(COMMAND.to_owned(), cx),
            Action::Close => {}
        }
    }

    /// A window gained focus: asks again when the last check failed or the timer slept through the hour.
    pub fn check_updates_when_due(&mut self, cx: &mut Context<Self>) {
        let now = self.clock.unix_ms();
        if self.updates.as_ref().is_some_and(|u| u.vm.due(now)) {
            self.check_updates(false, cx);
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
            self.check_updates(false, cx);
        }
    }

    fn update_event(&mut self, event: Event, cx: &mut Context<Self>) {
        let now = self.clock.unix_ms();
        let Some(updates) = self.updates.as_mut() else { return };
        match event {
            Event::Checked(checked) => {
                let by_hand = updates.vm.asked_by_hand();
                match checked {
                    Ok(answer) => updates.vm.answered(answer, now),
                    // Offline is no news: only the log, and the settings page, say so.
                    Err(Unanswered { why, detail }) => {
                        tracing::info!("the update check failed: {detail}");
                        updates.vm.unanswered(why, now);
                    }
                }
                let chance = RandomState::new().build_hasher().finish();
                let wait = Duration::from_millis(updates.vm.next_ms(chance));
                updates.next = wanted(cx).then(|| {
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(wait).await;
                        let _ = this.by_itself(cx, |this, cx| this.check_updates(false, cx));
                    })
                });
                if by_hand {
                    self.tell_checked(cx);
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
                        cx.emit(RootEvent::Exit);
                        return;
                    }
                    let (install, events) = (updates.jobs.install.clone(), updates.events.clone());
                    std::thread::spawn(move || events.push(Event::Stepped(install(()))));
                }
            }
        }
        self.updates_changed(cx);
        self.show_unseen_update(cx);
        self.settle_app_asks(cx);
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
        self.sync_settings(cx);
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
                    // his-hand: he pressed it.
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

    /// The tray's row was clicked: the card opens, or stays open.
    pub(super) fn open_update_card(&mut self, cx: &mut Context<Self>) {
        if self.update_card().is_none() {
            self.open_update(cx);
        }
    }

    fn card_event(&mut self, event: CardEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            CardEvent::Run(Action::Update) => self.update_now(cx),
            CardEvent::Run(Action::Copy) => self.copy_text(COMMAND.to_owned(), cx),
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

    /// Whether a step of an update runs, on a thread of its own.
    #[cfg(feature = "ui-test")]
    pub fn update_runs(&self) -> bool {
        self.updates.as_ref().is_some_and(|updates| updates.vm.busy())
    }

    fn update_now(&mut self, cx: &mut Context<Self>) {
        let version = self.updates.as_mut().and_then(|updates| updates.vm.start());
        self.fetch_update(version, cx);
    }

    fn fetch_update(&mut self, version: Option<Version>, cx: &mut Context<Self>) {
        let (Some(updates), Some(version)) = (self.updates.as_mut(), version) else {
            return;
        };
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
