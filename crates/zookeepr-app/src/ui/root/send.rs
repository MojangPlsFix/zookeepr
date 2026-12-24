//! Pasted pictures and pasted or dropped files for a terminal on a server (AC-SSH-58): read and encoded off the UI thread, sent part by part
//! over the server's connection (`terminal.put_part`), and their paths there pasted once all are. `vm/paste/send.rs`
//! decides what may go, how large the parts are and the words. A server gets one paste after the other.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui::{AppContext as _, Context, Task};
use zookeepr_proto::terminal::PUT_FILE_MAX;

use super::RootView;
use crate::conn::env::EnvConn;
use crate::conn::local_files;
use crate::ui::terminal_view::ClipImage;
use crate::vm::paste::send::{self, Outgoing, Pace, Part, Refusal};
use crate::vm::paste::{self, IMAGE_NAME};
use crate::vm::remove::{Notice, NoticeKind};

/// How long a paste is sent before its progress shows.
const TELL_AFTER: Duration = Duration::from_secs(1);
const NOT_CONNECTED: &str = "it is not connected";
const LINK_ENDED: &str = "the connection ended";

enum Load {
    Files(Vec<PathBuf>),
    Image(ClipImage),
}

impl Load {
    /// Opens the files, or makes the picture's PNG.
    fn open(self) -> Result<Outgoing, String> {
        match self {
            Load::Files(paths) => local_files::open(&paths).map_err(|refusal| refusal.to_string()),
            Load::Image(image) => {
                let png = paste::png_bytes(image.format, image.bytes, PUT_FILE_MAX).map_err(|err| err.to_string())?;
                let len = png.len() as u64;
                Ok(Outgoing::new(vec![(
                    IMAGE_NAME.to_owned(),
                    len,
                    Box::new(std::io::Cursor::new(png)),
                )]))
            }
        }
    }
}

/// One paste or drop.
struct Sending {
    tab: String,
    /// What the notices call it.
    what: String,
    /// Copied or dropped files rather than a picture.
    files: bool,
    /// Until its turn.
    load: Option<Load>,
    /// Between two parts; a part being read has it.
    out: Option<Outgoing>,
    pace: Pace,
    since: Instant,
    /// When the part that waits for its answer went out, and whether it was the last.
    asked: Option<(Instant, bool)>,
    percent: u64,
    /// Reads the next part.
    work: Option<Task<()>>,
    /// Shows the progress of a paste whose first part takes long.
    _tell: Option<Task<()>>,
}

/// The pastes on their way, by environment id; the first of each is being sent.
#[derive(Default)]
pub(super) struct Sends {
    queues: HashMap<String, VecDeque<Sending>>,
    /// The progress in the notice bar.
    shown: Option<String>,
}

impl Sends {
    fn front(&mut self, env: &str) -> Option<&mut Sending> {
        self.queues.get_mut(env)?.front_mut()
    }
}

impl RootView {
    /// Files of this computer for tab `tab`'s server.
    pub(super) fn send_files(&mut self, tab: &str, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let names: Vec<String> = paths.iter().map(|path| local_files::name(path)).collect();
        self.send(tab, send::what(&names), Load::Files(paths), cx);
    }

    /// The clipboard's picture for tab `tab`'s server.
    pub(super) fn send_picture(&mut self, tab: &str, image: ClipImage, cx: &mut Context<Self>) {
        self.send(tab, "the picture".to_owned(), Load::Image(image), cx);
    }

    fn send(&mut self, tab: &str, what: String, load: Load, cx: &mut Context<Self>) {
        let found = self.session.as_ref().and_then(|s| {
            let lists = |conn: &&EnvConn| conn.terminals.iter().any(|t| t.id.as_str() == tab);
            // One that no environment lists yet is the selected one's.
            s.envs.iter().find(lists).or(Some(s.env()))
        });
        let Some(conn) = found else { return };
        let why = if !conn.state.accepts_input() {
            Some(NOT_CONNECTED)
        } else {
            // A tab whose terminal is still being made.
            let listed = conn.terminals.iter().any(|t| t.id.as_str() == tab);
            (!listed).then_some("the terminal is still starting")
        };
        if let Some(why) = why {
            let text = send::not_sent(&what, &conn.spec.name, why);
            return self.paste_notice(NoticeKind::Error, text, cx);
        }
        let env = conn.spec.id.clone();
        let queue = self.sends.queues.entry(env.clone()).or_default();
        queue.push_back(Sending {
            tab: tab.to_owned(),
            what,
            files: matches!(load, Load::Files(_)),
            load: Some(load),
            out: None,
            pace: Pace::default(),
            since: Instant::now(),
            asked: None,
            percent: 0,
            work: None,
            _tell: None,
        });
        if queue.len() == 1 {
            self.start_sending(env, cx);
        }
    }

    /// The first paste of `env`'s queue has its turn.
    fn start_sending(&mut self, env: String, cx: &mut Context<Self>) {
        let Some(sending) = self.sends.front(&env) else { return };
        let Some(load) = sending.load.take() else { return };
        sending.since = Instant::now();
        let of = env.clone();
        sending._tell = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TELL_AFTER).await;
            let _ = this.update(cx, |root, cx| root.tell_sending(&of, true, cx));
        }));
        let open = cx.background_spawn(async move { load.open() });
        sending.work = Some(cx.spawn(async move |this, cx| {
            let opened = open.await;
            let _ = this.update(cx, |root, cx| match opened {
                Ok(out) => root.read_part(env, out, cx),
                Err(why) => root.not_sent(&env, &why, cx),
            });
        }));
    }

    /// Reads the next part of `out`, which `env` is being sent.
    fn read_part(&mut self, env: String, mut out: Outgoing, cx: &mut Context<Self>) {
        let Some(sending) = self.sends.front(&env) else { return };
        let size = sending.pace.size();
        let read = cx.background_spawn(async move {
            let part = out.next(size);
            (out, part)
        });
        sending.work = Some(cx.spawn(async move |this, cx| {
            let (out, part) = read.await;
            let _ = this.update(cx, |root, cx| root.send_part(&env, out, part, cx));
        }));
    }

    fn send_part(&mut self, env: &str, out: Outgoing, part: Result<Part, Refusal>, cx: &mut Context<Self>) {
        let Some(sending) = self.sends.front(env) else { return };
        let part = match part {
            Ok(part) => part,
            Err(refusal) => return self.not_sent(env, &refusal.to_string(), cx),
        };
        let begun = part.total.is_none();
        sending.percent = out.percent();
        sending.out = Some(out);
        sending.asked = Some((Instant::now(), part.last));
        let tab = sending.tab.clone();
        let conn = self
            .session
            .as_mut()
            .and_then(|s| s.envs.iter_mut().find(|conn| conn.spec.id == env));
        if !conn.is_some_and(|conn| conn.put_part(&tab, part)) {
            // The link may have ended while the part was read.
            self.not_sent(env, if begun { LINK_ENDED } else { NOT_CONNECTED }, cx);
        }
    }

    /// The core of environment `env` answered a part for `terminal`: the next one goes, or the paths are pasted.
    pub(super) fn part_put(
        &mut self,
        env: usize,
        terminal: &str,
        result: Result<Vec<String>, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(env) = self.session.as_ref().map(|s| s.envs[env].spec.id.clone()) else {
            return;
        };
        let Some(sending) = self.sends.front(&env).filter(|s| s.tab == terminal) else {
            return;
        };
        let Some((asked, last)) = sending.asked.take() else {
            return;
        };
        let paths = match result {
            Ok(paths) => paths,
            Err(why) => return self.not_sent(&env, &why, cx),
        };
        if last {
            return self.sent(&env, &paths, cx);
        }
        sending.pace.answered(asked.elapsed());
        if let Some(out) = sending.out.take() {
            self.read_part(env.clone(), out, cx);
        }
        self.tell_sending(&env, false, cx);
    }

    /// Everything arrived: `paths` are where it is.
    fn sent(&mut self, env: &str, paths: &[String], cx: &mut Context<Self>) {
        let Some(done) = self.end_sending(env, cx) else { return };
        let view = self.session.as_ref().and_then(|s| s.mirrors.view(&done.tab));
        match (view, paths) {
            (Some(view), [path]) if !done.files => view.update(cx, |v, cx| v.paste_image_path(path, cx)),
            (Some(view), paths) => view.update(cx, |v, cx| v.paste_sent_files(paths, cx)),
            (None, paths) => {
                if let Some(server) = self.server_of(env, &done.tab) {
                    let text = send::sent_unseen(&done.what, &server, &send::shown(&paths.join(" ")));
                    self.paste_notice(NoticeKind::Info, text, cx);
                }
            }
        }
    }

    /// The paste that is being sent to `env` ends for the reason `why`: nothing is pasted.
    fn not_sent(&mut self, env: &str, why: &str, cx: &mut Context<Self>) {
        let Some(over) = self.end_sending(env, cx) else { return };
        // A tab the user closed meanwhile needs no word.
        if let Some(server) = self.server_of(env, &over.tab) {
            let text = send::not_sent(&over.what, &server, &send::shown(why));
            self.paste_notice(NoticeKind::Error, text, cx);
        }
    }

    /// Takes the first paste of `env`'s queue out, with its progress, and starts the next.
    fn end_sending(&mut self, env: &str, cx: &mut Context<Self>) -> Option<Sending> {
        let over = self.sends.queues.get_mut(env)?.pop_front()?;
        if self.shows_sending() {
            self.notice = None;
            cx.notify();
        }
        self.start_sending(env.to_owned(), cx);
        Some(over)
    }

    /// The name of environment `env` while it lists terminal `tab`.
    fn server_of(&self, env: &str, tab: &str) -> Option<String> {
        let conn = self.session.as_ref()?.envs.iter().find(|conn| conn.spec.id == env)?;
        let lists = conn.terminals.iter().any(|t| t.id.as_str() == tab);
        lists.then(|| conn.spec.name.clone())
    }

    /// Whether the notice bar shows a paste's progress.
    fn shows_sending(&self) -> bool {
        self.notice.as_ref().map(|n| &n.text) == self.sends.shown.as_ref()
    }

    /// Shows how far the paste to `env` is, once it takes long and while that environment is the one shown. `first`: in
    /// place of any other notice.
    fn tell_sending(&mut self, env: &str, first: bool, cx: &mut Context<Self>) {
        if !self.session.as_ref().is_some_and(|s| s.env().spec.id == env) {
            return;
        }
        let free = first || self.notice.is_none() || self.shows_sending();
        let Some(sending) = self.sends.front(env) else { return };
        if !free || sending.since.elapsed() < TELL_AFTER {
            return;
        }
        let (what, tab, percent) = (sending.what.clone(), sending.tab.clone(), sending.percent);
        let Some(server) = self.server_of(env, &tab) else {
            return;
        };
        let text = send::sending(&what, &server, percent);
        self.sends.shown = Some(text.clone());
        self.notice = Some(Notice::new(NoticeKind::Progress, text));
        cx.notify();
    }
}
