//! The names of files as links (AC-TERM-37), and the right click on a link (AC-TERM-38).
//!
//! The text under a pointer that rests names files that may exist ([`file_links::names`]); the host asks the core which one
//! does ([`TerminalEvent::Locate`]) and only that is a link. What the core said is kept for a while, so going back over a
//! text asks nothing.

use std::time::{Duration, Instant};

use gpui::{Context, MouseDownEvent, Pixels, Point, Task};
use zookeepr_proto::terminal::LocatedFile;
use zookeepr_vt::link::Line;

use super::{TerminalEvent, TerminalView, report};
use crate::vm::file_links::{self, Named};
use crate::vm::links::{self, Link};
use crate::vm::terminal_input::{MOUSE_TRACKING, PressRoute, press_route};

/// How long the pointer rests on a text before the core is asked about it; with Ctrl it is asked at once.
const REST: Duration = Duration::from_millis(60);
/// How long an answer holds: files come and go.
const HOLDS: Duration = Duration::from_secs(5);
/// How many answers are kept.
const KEPT: usize = 32;

#[derive(Default)]
pub(super) struct Files {
    asked: Option<Asked>,
    known: Vec<Known>,
    /// A right click waits for the answer about these texts, which stand where it was.
    menu: Option<(Vec<String>, Point<Pixels>)>,
}

/// Texts to ask about once the pointer rested, or that the core was asked about.
struct Asked {
    names: Vec<String>,
    /// Waits for the pointer to rest; `None` once the core is asked.
    rests: Option<Task<()>>,
}

struct Known {
    names: Vec<String>,
    file: Option<LocatedFile>,
    at: Instant,
}

/// The names as the core is asked about them.
fn asked(names: &[Named]) -> Vec<String> {
    names.iter().map(|named| named.name.clone()).collect()
}

impl TerminalView {
    fn known(&self, names: &[String]) -> Option<&Known> {
        self.files.known.iter().find(|known| known.names == names)
    }

    /// The link to the file that `line` names at its place, if the core knows one.
    pub(super) fn known_file(&self, line: &Line) -> Option<Link> {
        let mut names = file_links::names(line);
        let file = self.known(&asked(&names))?.file.as_ref()?;
        let named = (file.name < names.len()).then(|| names.swap_remove(file.name))?;
        Some(links::to_file(
            &line.cells[named.cells],
            file.path.clone(),
            named.line,
            false,
        ))
    }

    /// The file that a program's link to `url` leads to, if the core knows it in the worktree.
    pub(super) fn known_address(&self, url: &str) -> Option<(String, Option<u32>)> {
        let (path, line) = file_links::of_address(url)?;
        let file = self.known(&[path])?.file.as_ref()?;
        Some((file.path.clone(), line))
    }

    /// The texts at `at` that may name a file.
    fn names_at(&self, at: Point<Pixels>) -> Vec<String> {
        let line = self.viewport_cell(at).map(|cell| self.read_line(cell));
        let line = line.and_then(|line| {
            line.unwrap_or_else(|e| {
                report(Err(e));
                None
            })
        });
        let Some(line) = line else { return Vec::new() };
        let on = &line.cells[line.at];
        match self.term.hyperlink((on.x, on.y), links::MAX_LEN) {
            Ok(Some(url)) => file_links::of_address(&url).map(|(path, _)| path).into_iter().collect(),
            _ => asked(&file_links::names(&line)),
        }
    }

    /// Asks which file stands at `at`, unless that is known or asked already; `now`: without waiting for the pointer to rest.
    pub(super) fn ask_file(&mut self, at: Point<Pixels>, now: bool, cx: &mut Context<Self>) {
        let names = self.names_at(at);
        let fresh = |known: &Known| known.at.elapsed() < HOLDS;
        if names.is_empty() || self.known(&names).is_some_and(fresh) {
            // The pointer went on: what it rested on before is not wanted any more.
            self.files.asked = None;
            return;
        }
        if let Some(asked) = &self.files.asked
            && asked.names == names
            && (asked.rests.is_none() || !now)
        {
            return;
        }
        let rests = (!now).then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(REST).await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(asked) = &mut this.files.asked {
                        cx.emit(TerminalEvent::Locate(asked.names.clone()));
                        asked.rests = None;
                    }
                });
            })
        });
        if now {
            cx.emit(TerminalEvent::Locate(names.clone()));
        }
        self.files.asked = Some(Asked { names, rests });
    }

    /// The core said which file one of `names` stands for.
    pub fn located(&mut self, names: Vec<String>, file: Option<LocatedFile>, cx: &mut Context<Self>) {
        if self.files.asked.as_ref().is_some_and(|asked| asked.names == names) {
            self.files.asked = None;
        }
        let clicked = self.files.menu.take_if(|(clicked, _)| *clicked == names);
        let known = &mut self.files.known;
        known.retain(|known| known.names != names);
        if known.len() == KEPT {
            known.remove(0);
        }
        let found = file.is_some();
        known.push(Known {
            names,
            file,
            at: Instant::now(),
        });
        if found {
            self.look_again(cx);
        }
        if let Some((_, at)) = clicked {
            self.open_menu(at, cx);
        }
    }

    /// A right click on a link asks the host for its menu; anywhere else, and where the program has the mouse, it is not ours.
    pub(super) fn press_menu(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) -> bool {
        let tracking = self.any_mode(&MOUSE_TRACKING).unwrap_or(true);
        if press_route(tracking, event.modifiers.shift, super::Button::Right) != PressRoute::Menu {
            return false;
        }
        if !self.open_menu(event.position, cx) {
            // It may be a file nobody asked about yet.
            self.ask_file(event.position, true, cx);
            let asked = self.files.asked.as_ref();
            self.files.menu = asked.map(|asked| (asked.names.clone(), event.position));
        }
        true
    }

    fn open_menu(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let link = self.find_link(at);
        let found = link.is_some();
        if let Some(link) = link {
            self.leave_link(cx);
            cx.emit(match link.refused(self.target().server.as_deref()) {
                Some(why) => TerminalEvent::Refused(why),
                None => TerminalEvent::LinkMenu(link.opens),
            });
        }
        found
    }
}
