use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{AnyElement, AppContext as _, Context, Entity, Focusable as _, IntoElement as _, Subscription, Window};

use zookeepr_proto::picture::{PictureKey, PicturePart};

use super::RootView;
use crate::conn::mirror::{MirrorFeed, Port, StreamPort, StreamSink};
use crate::conn::{StreamFrame, Wire};
use crate::ui::pictures::PictureStore;
use crate::ui::terminal_view::{InputOwner, TerminalEvent, TerminalView, Vt};
use crate::vm::attach_plan::AttachPlan;
use crate::vm::keymap::Keymap;
use crate::vm::metrics::{TerminalFont, ZoomStep};
use crate::vm::paste::PasteTarget;

struct Mirror {
    env: usize,
    port: Port,
    view: Entity<TerminalView>,
    /// The tab id the view's events and paste target name (a pending tab's key, then its terminal's id).
    tab: Rc<RefCell<String>>,
    /// The view's events: `Ctrl+wheel` zoom and the paste ones.
    _events: Subscription,
}

/// What each terminal's paste needs to know, by tab id ([`Mirrors::set_targets`]); the views read it at each paste.
type Targets = Rc<RefCell<HashMap<String, PasteTarget>>>;

/// The mirrors by tab id, which of their views owns text input (the focused tab's), and the paste targets.
#[derive(Default)]
pub struct Mirrors(HashMap<String, Mirror>, InputOwner, Targets, Option<Shown>);

/// The store of the pictures, and what asks the cores for them.
struct Shown(Entity<PictureStore>, #[allow(dead_code)] Subscription);

impl Mirrors {
    /// The picture `ask`ed for came from environment `env`, or none (`part`).
    pub fn picture(&self, env: usize, key: PictureKey, part: Option<&PicturePart>, cx: &mut Context<RootView>) {
        if let Some(Shown(store, _)) = &self.3 {
            store.update(cx, |store, cx| store.arrived(env, key, part, cx));
        }
    }

    /// The link of environment `env` ended.
    pub fn pictures_lost(&self, env: usize, cx: &mut Context<RootView>) {
        if let Some(Shown(store, _)) = &self.3 {
            store.update(cx, |store, _| store.link_lost(env));
        }
    }

    /// A mirror for `id` of environment `env` with `font` at terminal zoom `zoom`, created when missing (before its attach is sent);
    /// `open` is whether its environment takes input now, `console_host` whether its core's terminals run behind one.
    #[allow(clippy::too_many_arguments)]
    pub fn ensure(
        &mut self,
        id: &str,
        env: usize,
        keymap: &Keymap,
        font: TerminalFont,
        zoom: ZoomStep,
        open: bool,
        console_host: bool,
        window: &mut Window,
        cx: &mut Context<RootView>,
    ) {
        if self.0.contains_key(id) {
            return;
        }
        let vt = match Vt::new(console_host) {
            Ok(vt) => vt,
            Err(error) => {
                tracing::error!(%error, "a terminal has no mirror to draw from");
                return;
            }
        };
        let port = StreamPort::new();
        let (source, sink) = (MirrorFeed(port.clone()), StreamSink(port.clone()));
        let keymap = keymap.clone();
        let view = cx.new(|cx| {
            let mut view = TerminalView::with_vt(vt, Box::new(source), Box::new(sink), keymap, window, cx);
            view.set_font(font, zoom, cx);
            // Its attach goes out next: keys typed until its paint ends wait for it.
            view.hold_input();
            view.set_input_gated(!open);
            view.set_input_owner(self.1.clone());
            view
        });
        let tab = Rc::new(RefCell::new(id.to_owned()));
        let Shown(pictures, _) = self.3.get_or_insert_with(|| {
            let store = cx.new(|_| PictureStore::default());
            let asks = cx.subscribe(&store, |root, _, ask, cx| root.ask_picture(ask, cx));
            Shown(store, asks)
        });
        view.update(cx, |v, cx| v.set_pictures(pictures.clone(), env, Rc::clone(&tab), cx));
        let (targets, target_tab) = (Rc::clone(&self.2), Rc::clone(&tab));
        view.update(cx, |v, _| {
            v.set_paste_target(Rc::new(move || targets.borrow().get(&*target_tab.borrow()).cloned()));
        });
        let event_tab = Rc::clone(&tab);
        let events = cx.subscribe_in(&view, window, move |root, _, event: &TerminalEvent, window, cx| {
            let tab = event_tab.borrow().clone();
            root.terminal_event(&tab, event, window, cx);
        });
        self.0.insert(
            id.to_owned(),
            Mirror {
                env,
                port,
                view,
                tab,
                _events: events,
            },
        );
    }

    /// Every mirror's font: `font` at terminal zoom `zoom`.
    pub fn set_font(&mut self, font: TerminalFont, zoom: ZoomStep, cx: &mut Context<RootView>) {
        for m in self.0.values() {
            m.view.update(cx, |v, cx| v.set_font(font, zoom, cx));
        }
    }

    /// The paste targets of the terminals, in place of the last ones.
    pub fn set_targets(&self, targets: HashMap<String, PasteTarget>) {
        if *self.2.borrow() != targets {
            *self.2.borrow_mut() = targets;
        }
    }

    /// The paste target of tab `id`.
    pub fn target(&self, id: &str) -> Option<PasteTarget> {
        self.2.borrow().get(id).cloned()
    }

    pub fn drop_ids(&mut self, ids: &[String]) {
        for id in ids {
            self.0.remove(id);
        }
    }

    /// A pending tab's mirror becomes its terminal's, with its view, focus and held input.
    pub fn rename(&mut self, from: &str, to: &str) {
        if let Some(m) = self.0.remove(from) {
            *m.tab.borrow_mut() = to.to_owned();
            self.0.insert(to.to_owned(), m);
        }
    }

    /// Keeps only mirrors whose tab still exists.
    pub fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        self.0.retain(|id, _| keep(id));
    }

    pub fn attached(&mut self, id: &str, wire: Wire, stream: u32, open: bool) {
        if let Some(m) = self.0.get(id) {
            let mut port = m.port.borrow_mut();
            port.attached(wire, stream);
            port.set_open(open);
        }
    }

    pub fn frame(&mut self, id: &str, frame: StreamFrame, cx: &mut Context<RootView>) {
        let Some(m) = self.0.get(id) else { return };
        match frame {
            StreamFrame::PaintBegin(paint) => {
                m.port.borrow_mut().paint_begin();
                let begun = m.view.update(cx, |v, cx| v.begin_paint(paint.cols, paint.rows, cx));
                if let Err(e) = begun {
                    tracing::error!(error = %e, "a terminal's paint did not start");
                }
            }
            // The mirror gets it at the end of the batch.
            StreamFrame::Data(bytes) => m.port.borrow_mut().data(bytes),
            StreamFrame::PaintEnd => {
                m.port.borrow_mut().paint_end();
                m.view.update(cx, |v, cx| v.end_paint(cx));
            }
            // The view already fits its own bounds; the marker only orders the bytes around it.
            StreamFrame::SizeApplied(_) => {}
            StreamFrame::Close(_) => m.port.borrow_mut().detached(),
        }
    }

    /// The bytes of output of environment `env` that the views have not parsed yet.
    pub fn waiting(&self, env: usize) -> usize {
        let of = self.0.values().filter(|m| m.env == env);
        of.map(|m| m.port.borrow().waiting()).sum()
    }

    /// The end of a batch: the mirrors take the output it brought.
    pub fn feed(&self, cx: &mut Context<RootView>) {
        for m in self.0.values() {
            if m.port.borrow().has_output() {
                m.view.update(cx, |v, cx| v.take_output(cx));
            }
        }
    }

    /// Tab `id`'s attach goes out: keys typed until its paint ends wait for it.
    pub fn hold(&mut self, id: &str, cx: &mut Context<RootView>) {
        if let Some(m) = self.0.get(id) {
            m.view.update(cx, |v, _| v.hold_input());
        }
    }

    pub fn detached(&mut self, id: &str) {
        if let Some(m) = self.0.get(id) {
            m.port.borrow_mut().detached();
        }
    }

    /// Whether something typed waits to go into tab `id`.
    pub fn waits(&self, id: &str, cx: &gpui::App) -> bool {
        self.0.get(id).is_some_and(|m| m.view.read(cx).input_waits())
    }

    /// The tabs that something typed waits to go into, each with its environment.
    pub fn all_waiting(&self, cx: &gpui::App) -> impl Iterator<Item = (usize, &str)> {
        let waiting = self.0.iter().filter(|(_, m)| m.view.read(cx).input_waits());
        waiting.map(|(id, m)| (m.env, id.as_str()))
    }

    /// The environment of tab `id`.
    pub fn env_of(&self, id: &str) -> Option<usize> {
        self.0.get(id).map(|m| m.env)
    }

    /// The link of environment `env` ended: nothing is sent until the next attach, whose paint releases what is typed after the
    /// reconnect.
    pub fn lost_all(&mut self, env: usize, cx: &mut Context<RootView>) {
        for m in self.0.values().filter(|m| m.env == env) {
            m.port.borrow_mut().detached();
            m.view.update(cx, |v, _| v.hold_input());
        }
    }

    /// Input flows only while environment `env` is connected; typed while disconnected, it is dropped.
    pub fn set_open(&mut self, env: usize, open: bool, cx: &mut Context<RootView>) {
        for m in self.0.values().filter(|m| m.env == env) {
            {
                let mut port = m.port.borrow_mut();
                let attached = port.is_attached();
                port.set_open(open && attached);
            }
            m.view.update(cx, |v, _| v.set_input_gated(!open));
        }
    }

    /// The visible tab paints and owns the size; the others keep parsing.
    pub fn show(&mut self, plan: &AttachPlan, cx: &mut Context<RootView>) {
        for (id, m) in &self.0 {
            let visible = plan.may_resize(id);
            m.port.borrow_mut().set_owner(visible);
            m.view.update(cx, |v, cx| v.set_visible(visible, cx));
        }
    }

    /// Focuses tab `id`'s view; it owns text input from now on, before any frame draws it. False without one.
    pub fn focus(&self, id: &str, window: &mut Window, cx: &mut Context<RootView>) -> bool {
        let Some(m) = self.0.get(id) else { return false };
        *self.1.borrow_mut() = Some(m.view.downgrade());
        let handle = m.view.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        true
    }

    /// What is typed now was not meant for tab `id`.
    pub fn drop_strays(&self, id: &str, cx: &mut Context<RootView>) {
        if let Some(m) = self.0.get(id) {
            m.view.update(cx, |view, cx| view.drop_strays(cx));
        }
    }

    /// What is typed from now on is meant for tab `id`.
    pub fn hear(&self, id: &str, cx: &mut Context<RootView>) {
        if let Some(m) = self.0.get(id) {
            m.view.update(cx, |view, _| view.hear());
        }
    }

    /// Whether what is typed into tab `id` is dropped now.
    pub fn is_deaf(&self, id: &str, cx: &gpui::App) -> bool {
        self.0.get(id).is_some_and(|m| m.view.read(cx).is_deaf(cx))
    }

    /// Whether tab `id`'s view has the focus.
    pub fn is_focused(&self, id: &str, window: &Window, cx: &gpui::App) -> bool {
        let view = self.0.get(id).map(|m| m.view.read(cx));
        view.is_some_and(|view| view.focus_handle(cx).is_focused(window))
    }

    /// `event` to tab `id`'s view while it has the focus (`text`: take text keys too); true when taken.
    pub fn key(
        &self,
        id: &str,
        event: &gpui::KeyDownEvent,
        text: bool,
        window: &Window,
        cx: &mut Context<RootView>,
    ) -> bool {
        let Some(m) = self.0.get(id).filter(|_| self.is_focused(id, window, cx)) else {
            return false;
        };
        m.view.update(cx, |v, cx| v.host_key(event, text, cx))
    }

    /// A key release to tab `id`'s view while it has the focus; true when taken.
    pub fn key_up(&self, id: &str, event: &gpui::KeyUpEvent, window: &Window, cx: &mut Context<RootView>) -> bool {
        let Some(m) = self.0.get(id).filter(|_| self.is_focused(id, window, cx)) else {
            return false;
        };
        m.view.update(cx, |v, _| v.host_key_up(event))
    }

    pub fn element(&self, id: &str) -> Option<AnyElement> {
        self.0.get(id).map(|m| m.view.clone().into_any_element())
    }

    /// The view of tab `id`.
    pub fn view(&self, id: &str) -> Option<Entity<TerminalView>> {
        self.0.get(id).map(|m| m.view.clone())
    }

    pub fn set_keymap(&mut self, keymap: &Keymap, cx: &mut Context<RootView>) {
        for m in self.0.values() {
            m.view.update(cx, |v, _| v.set_keymap(keymap.clone()));
        }
    }
}
