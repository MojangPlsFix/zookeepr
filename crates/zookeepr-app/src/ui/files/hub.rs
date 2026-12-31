//! What the window knows of the current worktree's files ([`Files`]) and the threads and timers around it. The root gives
//! it the worktree and the core's answers and does what [`HubEvent`] says; the sidebar and the page draw it.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{ClickEvent, Context, EventEmitter, RenderImage, Task};
use serde_json::Value;
use zookeepr_proto::files::ChangeId;

use super::pictures::{Pictures, Source, Want};
use crate::ui::animation::{self, Moving};
use crate::ui::guard::aside;
use crate::ui::markdown::Shown;
use crate::ui::picture;
use crate::ui::press::is_second;
use crate::vm::files::ask::{self, Ask, Call};
use crate::vm::files::code::Dress;
use crate::vm::files::compare::Of;
use crate::vm::files::goes::Goes;
use crate::vm::files::reply::Reply;
use crate::vm::files::state::kept::Kept;
use crate::vm::files::state::shown::Kind;
use crate::vm::files::state::{Files, Side, Status};
use crate::vm::files::view::CodeView;
use crate::vm::notice::could_not;

/// Worktrees whose files are kept while another is current: with a file or the changes in their tab, where they were.
pub(super) const AWAY_MAX: usize = 8;

mod drawn;
mod paper;

/// Why nothing but the code of a file is shown whose reader failed.
const CANNOT_READ: &str = "it cannot be read";

const UNSENT: &str = "Not sent: the core stopped before the agent was done. Send it again.";

/// A worktree: its environment's id and its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub env: String,
    pub worktree: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HubEvent {
    /// To be asked of the core of the first, whose answers go to [`Hub::answered`].
    Ask(String, Vec<Ask>),
    /// What is to be remembered of the files of this worktree over a restart.
    Keep(Place, Box<Kept>),
    /// A message went to its agent.
    Went,
    /// The user has to be told, about the environment of the first.
    Say(String, String),
    /// Something the user is told that is no refusal.
    Tell(&'static str),
    /// What he selected is on the clipboard, or another program kept that.
    Copied(bool),
    /// A link in the file on the page was pressed.
    Follow(Goes),
    /// A file was opened to be read, at a line when one was named, or a change in the list was.
    OpenFile(String, Option<u32>),
    OpenChange(ChangeId),
    Side(Side),
    /// The focus goes back to what is beside the sidebar.
    Leave,
    /// The terminal comes back in front of the tab.
    Back,
    /// The menu of a file, and of the changes.
    Menu(String),
    PageMenu,
    /// The menu of the list of changes.
    ListMenu,
    /// An action of the registry.
    Run(&'static str),
}

/// The decoded picture of the page; `None` inside while it is decoded, then whether it can be shown, and whether it moves.
type Picture = (Arc<[u8]>, Option<Result<(Arc<RenderImage>, bool), ()>>);

pub struct Hub {
    place: Option<Place>,
    files: Files,
    away: Vec<(Place, Files)>,
    /// The next poll and when it is due.
    poll: Option<(u64, Task<()>)>,
    /// What of the current worktree is remembered.
    kept: Kept,
    picture: Option<Picture>,
    /// A picture is being decoded.
    decoding: bool,
    pub(super) drawn: drawn::Drawn,
    paper: paper::Paper,
    epoch: Instant,
    /// Without a window nobody hears what is said: the last of it, for the next one.
    unheard: Option<Option<(String, String)>>,
    /// The methods asked for, for the UI harness.
    #[cfg(feature = "ui-test")]
    asked: std::cell::RefCell<Vec<&'static str>>,
}

impl EventEmitter<HubEvent> for Hub {}

impl Hub {
    pub fn new(cx: &Context<Self>) -> Hub {
        Hub {
            place: None,
            files: Files::default(),
            away: Vec::new(),
            poll: None,
            kept: Kept::default(),
            picture: None,
            decoding: false,
            drawn: drawn::Drawn::default(),
            paper: paper::Paper::default(),
            epoch: cx.background_executor().now(),
            unheard: None,
            #[cfg(feature = "ui-test")]
            asked: Default::default(),
        }
    }

    /// The window is gone.
    pub fn close(&mut self) {
        self.unheard = Some(None);
    }

    /// There is a window: what is still to be told in it.
    pub fn open(&mut self) -> Option<(String, String)> {
        self.unheard.take().flatten()
    }

    /// What was asked of the core since the last call.
    #[cfg(feature = "ui-test")]
    pub fn take_asked(&self) -> Vec<&'static str> {
        self.asked.take()
    }

    /// Tells him `why` something came to nothing in environment `env`.
    fn say(&mut self, env: &str, why: String, cx: &mut Context<Self>) {
        let env = env.to_owned();
        match &mut self.unheard {
            Some(unheard) => *unheard = Some((env, why)),
            None => cx.emit(HubEvent::Say(env, why)),
        }
    }

    pub fn place(&self) -> Option<&Place> {
        self.place.as_ref()
    }

    pub fn files(&self) -> &Files {
        &self.files
    }

    pub fn picture(&self) -> Option<Option<&Arc<RenderImage>>> {
        let (_, decoded) = self.picture.as_ref()?;
        Some(
            decoded
                .as_ref()
                .and_then(|decoded| decoded.as_ref().ok())
                .map(|(image, _)| image),
        )
    }

    /// The picture of the page, when it moves.
    pub(super) fn moving_picture(&self) -> Option<Moving> {
        match &self.picture {
            Some((file, Some(Ok((still, true))))) => Some(Moving {
                file: Arc::clone(file),
                still: Arc::clone(still),
            }),
            _ => None,
        }
    }

    fn now(&self, cx: &Context<Self>) -> u64 {
        let elapsed = cx.background_executor().now().saturating_duration_since(self.epoch);
        elapsed.as_millis() as u64
    }

    /// The current worktree, with what is `kept` of it when it was not here in this run, and what its core says.
    pub fn go(
        &mut self,
        place: Option<Place>,
        kept: impl FnOnce(&Place) -> Kept,
        status: Status,
        live: bool,
        cx: &mut Context<Self>,
    ) {
        let now = self.now(cx);
        if self.place != place {
            let mut left = std::mem::take(&mut self.files);
            if let Some(was) = self.place.take() {
                // What is on its way there is not heard any more; it is asked again when the user comes back.
                left.rest();
                left.leave();
                self.away.insert(0, (was, left));
            }
            if let Some(place) = &place {
                let away = self.away.iter().position(|(away, _)| away == place);
                self.files = match away {
                    Some(at) => self.away.remove(at).1,
                    None => Files::with(&place.worktree, kept(place)),
                };
                self.kept = self.files.kept();
            }
            // Not before: the one he comes back to may be the oldest.
            self.forget_oldest();
            self.place = place;
            self.files.set_as_code(&self.drawn.as_code);
            self.files.list.set_as_list(self.drawn.as_list);
            cx.notify();
        }
        if self.files.is_gone() != status.gone {
            cx.notify();
        }
        self.files.set_status(status, now);
        self.files.set_live(live, now);
        self.settle(cx);
    }

    /// Changes what is known of the files of `place`, the current worktree or another: what that asks for goes out when it is
    /// the current one.
    pub fn act_on(
        &mut self,
        place: Place,
        kept: impl FnOnce(&Place) -> Kept,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut Files, u64),
    ) {
        if self.place.as_ref() == Some(&place) {
            self.act(cx, act);
            return;
        }
        let at = self.away.iter().position(|(away, _)| *away == place);
        let (_, mut files) = match at {
            Some(at) => self.away.remove(at),
            None => (place.clone(), Files::with(&place.worktree, kept(&place))),
        };
        act(&mut files, self.now(cx));
        self.away.insert(0, (place, files));
        self.forget_oldest();
    }

    /// Of the worktrees left the [`AWAY_MAX`] last stay, and every one with words of his that are nowhere else.
    fn forget_oldest(&mut self) {
        let mut at = 0;
        self.away.retain(|(_, files)| {
            at += 1;
            at <= AWAY_MAX || files.comments.has_unsaved()
        });
    }

    /// Environment `env` is gone, or worktrees of it that `listed` does not know. One may be listed again, so what he wrote
    /// there and did not save stays.
    pub fn forget(&mut self, env: &str, listed: impl Fn(&str) -> bool) {
        self.away
            .retain(|(place, files)| place.env != env || listed(&place.worktree) || files.comments.has_unsaved());
    }

    /// The core of `env` is gone. A message that waited there for the end of an agent's turn went with it, which he has to
    /// know: he may have gone on in the belief that the agent gets it.
    pub fn lost(&mut self, env: &str, cx: &mut Context<Self>) {
        let here = self.place.as_ref().is_some_and(|place| place.env == env);
        let mut lost = here && self.files.lose_message();
        for (_, files) in self.away.iter_mut().filter(|(place, _)| place.env == env) {
            lost |= files.lose_message();
        }
        if lost {
            self.say(env, UNSENT.to_owned(), cx);
        }
    }

    /// Changes what is known of the files at the present time, then does what follows from it.
    pub fn act<R>(&mut self, cx: &mut Context<Self>, act: impl FnOnce(&mut Files, u64) -> R) -> R {
        let now = self.now(cx);
        let result = act(&mut self.files, now);
        self.settle(cx);
        cx.notify();
        result
    }

    /// Takes `paths` into the next commit, or out of it.
    pub fn stage(&mut self, paths: Vec<String>, stage: bool, cx: &mut Context<Self>) {
        if let Some(why) = self.act(cx, |files, _| files.stage(paths, stage)) {
            let env = self.place.as_ref().map(|place| place.env.clone()).unwrap_or_default();
            cx.emit(HubEvent::Say(env, why.to_owned()));
        }
    }

    /// Whether the press on a stage button means what is under it now ([`Files::means`]). The second of a double click never
    /// does: it would take back what the first did.
    pub fn means(&mut self, press: &ClickEvent, cx: &mut Context<Self>) -> bool {
        if is_second(press.click_count()) {
            return false;
        }
        let at = press.position();
        self.act(cx, |files, now| files.means((f32::from(at.x), f32::from(at.y)), now))
    }

    /// Changes how the page's view is laid out, in the frame that draws it, and asks for what came near by that.
    pub fn lay_out(&mut self, cx: &mut Context<Self>, act: impl FnOnce(&mut CodeView)) {
        if let Some(view) = self.files.view_mut() {
            act(view);
        }
        self.settle(cx);
    }

    /// The core of `env` answered `ask`.
    pub fn answered(&mut self, env: &str, ask: Ask, answer: Result<Value, String>, cx: &mut Context<Self>) {
        let env = env.to_owned();
        // Of megabytes maybe: read off this thread. Nothing is lost when another answer overtakes it: every one names its
        // question.
        if answer.is_ok()
            && matches!(
                ask.call,
                Call::Diff { .. }
                    | Call::Read(_)
                    | Call::Part { .. }
                    | Call::Picture(_)
                    | Call::Stands { .. }
                    | Call::Version { .. }
            )
        {
            cx.spawn(async move |hub, cx| {
                let ask = Arc::new(ask);
                let of = Arc::clone(&ask);
                let reply = aside(cx.background_executor(), "answer", move || Reply::of(&of, answer)).await;
                let reply = reply.unwrap_or_else(|| Err(CANNOT_READ.to_owned()));
                let _ = hub.update(cx, |hub, cx| hub.heard(&env, &ask, reply, cx));
            })
            .detach();
            return;
        }
        let reply = Reply::of(&ask, answer);
        self.heard(&env, &ask, reply, cx);
    }

    /// What he asked for with `ask` came to nothing.
    fn refused(&mut self, env: &str, ask: &Ask, why: String, cx: &mut Context<Self>) {
        let said = match ask::wanted(&ask.call) {
            Some(what) => could_not(&what, &why).text,
            None => why,
        };
        self.say(env, said, cx);
    }

    fn heard(&mut self, env: &str, ask: &Ask, reply: Result<Reply, String>, cx: &mut Context<Self>) {
        let now = self.now(cx);
        let here = self.place.as_ref();
        if !here.is_some_and(|place| place.env == env && place.worktree == ask.worktree) {
            // He looks at another worktree by now: what he did there is on its way no more, and may have been refused.
            let message = matches!(ask.call, Call::Send { .. });
            match &reply {
                Err(why) if message || ask::wanted(&ask.call).is_some() => self.refused(env, ask, why.clone(), cx),
                Ok(_) if message => cx.emit(HubEvent::Went),
                _ => {}
            }
            let left = |(place, _): &&mut (Place, Files)| place.env == env && place.worktree == ask.worktree;
            if let Some((_, files)) = self.away.iter_mut().find(left) {
                files.answer_away(ask, reply);
                let asks = files.take_asks();
                if !asks.is_empty() {
                    cx.emit(HubEvent::Ask(env.to_owned(), asks));
                }
            }
            return;
        }
        match &ask.call {
            Call::Picture(path) => return self.picture_came(&Of::Path(path.clone()), reply, cx),
            Call::Version { id, old, of, .. } => {
                let of = Of::Version {
                    id: id.clone(),
                    old: *old,
                    of: *of,
                };
                return self.picture_came(&of, reply, cx);
            }
            _ => {}
        }
        let went = matches!(ask.call, Call::Send { .. }) && reply.is_ok();
        if let Some(say) = self.files.answer(ask, reply, now) {
            self.refused(env, ask, say, cx);
        } else if went {
            cx.emit(HubEvent::Went);
        }
        if matches!(ask.call, Call::Read(_)) {
            self.read_pictures(now);
        }
        self.settle(cx);
        cx.notify();
    }

    /// After every change: what it asks goes out, the poll is armed, the open folders are remembered and what has no
    /// colours yet gets them.
    fn settle(&mut self, cx: &mut Context<Self>) {
        self.files.pump();
        let asks = self.files.take_asks();
        if let Some(place) = &self.place {
            #[cfg(feature = "ui-test")]
            self.asked.borrow_mut().extend(asks.iter().map(Ask::method));
            if !asks.is_empty() {
                cx.emit(HubEvent::Ask(place.env.clone(), asks));
            }
            if !self.files.keeps(&self.kept) {
                self.kept = self.files.kept();
                cx.emit(HubEvent::Keep(place.clone(), Box::new(self.kept.clone())));
            }
        }
        self.arm(cx);
        self.dress(cx);
        self.decode(cx);
        self.draw(cx);
        self.draw_paper(cx);
    }

    fn arm(&mut self, cx: &mut Context<Self>) {
        let due = self.files.due();
        if self.poll.as_ref().map(|(at, _)| *at) == due {
            return;
        }
        let now = self.now(cx);
        self.poll = due.map(|due| {
            let wait = Duration::from_millis(due.saturating_sub(now));
            let task = cx.spawn(async move |hub, cx| {
                cx.background_executor().timer(wait).await;
                let _ = hub.update(cx, |hub, cx| {
                    // Not to be dropped by the next arming: it runs here.
                    if let Some((_, task)) = hub.poll.take() {
                        task.detach();
                    }
                    let now = hub.now(cx).max(due);
                    hub.files.poll(now);
                    hub.settle(cx);
                });
            });
            (due, task)
        });
    }

    /// The colours of one file after the other, on a background thread: until then its code is plain.
    fn dress(&mut self, cx: &mut Context<Self>) {
        let Some((page, key, doc)) = self.files.undressed() else {
            return;
        };
        let path = key.path().to_owned();
        let place = self.place.clone();
        cx.spawn(async move |hub, cx| {
            let of = Arc::clone(&doc);
            let dress = aside(cx.background_executor(), "colours", move || Dress::of(&path, &of)).await;
            // Without colours, and not asked for again.
            let dress = dress.unwrap_or_default();
            let _ = hub.update(cx, |hub, cx| {
                if hub.place == place {
                    hub.files.dressed(&page, &key, &doc, dress);
                    hub.settle(cx);
                    cx.notify();
                } else if let Some((_, files)) = hub.away.iter_mut().find(|(away, _)| Some(away) == place.as_ref()) {
                    files.dressed(&page, &key, &doc, dress);
                }
            });
        })
        .detach();
    }

    fn decode(&mut self, cx: &mut Context<Self>) {
        let data = self.files.picture();
        // Read again every few seconds while an agent works, and mostly the same.
        let same = |(shown, _): &(Arc<[u8]>, _)| data.is_some_and(|data| Arc::ptr_eq(shown, data) || shown == data);
        if self.decoding || self.picture.as_ref().map_or(data.is_none(), same) {
            return;
        }
        if let Some((_, Some(Ok((old, _))))) = self.picture.take() {
            cx.drop_image(old, None);
        }
        let Some(data) = data.cloned() else { return };
        self.picture = Some((Arc::clone(&data), None));
        // One at a time: it takes memory. What came meanwhile is looked at after it.
        self.decoding = true;
        cx.spawn(async move |hub, cx| {
            let of = Arc::clone(&data);
            let decode = move || picture::decode(&of).map(|image| (image, animation::moves(&of)));
            let decoded = aside(cx.background_executor(), "picture", decode).await.flatten();
            let _ = hub.update(cx, |hub, cx| {
                hub.decoding = false;
                if let Some((now, shown)) = &mut hub.picture
                    && Arc::ptr_eq(now, &data)
                {
                    *shown = Some(decoded.ok_or(()));
                    cx.notify();
                }
                hub.decode(cx);
            });
        })
        .detach();
    }

    /// Whether the page's picture could not be read.
    pub fn picture_failed(&self) -> bool {
        matches!(self.picture, Some((_, Some(Err(())))))
    }
}
