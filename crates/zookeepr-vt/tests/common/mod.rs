//! Shared helpers: a terminal whose hooks record every effect, in order, as owned events.
#![allow(dead_code)]

use std::sync::{Arc, Mutex};
use zookeepr_vt::{Hooks, OscTerminator, PromptKind, ReportedCwd, SemanticPrompt, StatusKind, StatusState, Terminal};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Pty(Vec<u8>),
    Title(String),
    Cwd(ReportedCwd),
    Prompt(Prompt),
    Status(Status),
    Notify {
        title: String,
        body: String,
    },
    UnknownOsc {
        code: u32,
        payload: Vec<u8>,
        terminator: OscTerminator,
    },
    Reset,
    Clipboard(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Prompt {
    Start(PromptKind),
    Input,
    Output(String),
    End(Option<i32>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub state: StatusState,
    pub kind: Option<StatusKind>,
    pub progress: Option<u8>,
    pub id: String,
    pub app: String,
    pub title: String,
    pub message: String,
}

#[derive(Clone, Default)]
pub struct Recorder(Arc<Mutex<Vec<Event>>>);

impl Recorder {
    pub fn push(&self, e: Event) {
        self.0.lock().unwrap().push(e);
    }

    /// Every event since the last call.
    pub fn take(&self) -> Vec<Event> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }

    /// Only the PTY replies since the last call (other events are dropped).
    pub fn take_pty(&self) -> Vec<Vec<u8>> {
        self.take()
            .into_iter()
            .filter_map(|e| match e {
                Event::Pty(b) => Some(b),
                _ => None,
            })
            .collect()
    }

    /// Every hook, each recording into this recorder.
    pub fn hooks(&self) -> Hooks {
        let r = self.clone();
        let pty = move |b: &[u8]| r.push(Event::Pty(b.to_vec()));
        let r = self.clone();
        let title = move |t: &str| r.push(Event::Title(t.to_owned()));
        let r = self.clone();
        let cwd = move |c: ReportedCwd| r.push(Event::Cwd(c));
        let r = self.clone();
        let prompt = move |p: SemanticPrompt<'_>| {
            r.push(Event::Prompt(match p {
                SemanticPrompt::PromptStart(k) => Prompt::Start(k),
                SemanticPrompt::InputStart => Prompt::Input,
                SemanticPrompt::OutputStart { command } => Prompt::Output(command.into_owned()),
                SemanticPrompt::CommandEnd { exit_code } => Prompt::End(exit_code),
            }))
        };
        let r = self.clone();
        let status = move |s: zookeepr_vt::ProgramStatus<'_>| {
            r.push(Event::Status(Status {
                state: s.state,
                kind: s.kind,
                progress: s.progress,
                id: s.id.into_owned(),
                app: s.app.into_owned(),
                title: s.title.into_owned(),
                message: s.message.into_owned(),
            }))
        };
        let r = self.clone();
        let notify = move |n: zookeepr_vt::Notification<'_>| {
            r.push(Event::Notify {
                title: n.title.into_owned(),
                body: n.body.into_owned(),
            })
        };
        let r = self.clone();
        let unknown = move |o: zookeepr_vt::UnknownOsc<'_>| {
            r.push(Event::UnknownOsc {
                code: o.code,
                payload: o.payload.to_vec(),
                terminator: o.terminator,
            })
        };
        let r = self.clone();
        let reset = move || r.push(Event::Reset);
        let r = self.clone();
        let clipboard = move |text: &str| r.push(Event::Clipboard(text.to_owned()));
        Hooks::new()
            .on_write_pty(pty)
            .on_title(title)
            .on_cwd(cwd)
            .on_semantic_prompt(prompt)
            .on_program_status(status)
            .on_notification(notify)
            .on_unknown_osc(unknown)
            .on_reset(reset)
            .on_clipboard(clipboard)
    }
}

/// An 80×24 terminal with every hook recording.
pub fn recorded() -> (Terminal, Recorder) {
    let rec = Recorder::default();
    let t = Terminal::new(80, 24, rec.hooks()).unwrap();
    (t, rec)
}

/// The text of row `y`, columns `0..cols`, blanks as spaces, trailing blanks trimmed.
pub fn row_text(t: &Terminal, y: u32) -> String {
    let (cols, _) = t.size().unwrap();
    let mut s = String::new();
    for x in 0..cols {
        let c = t.cell(x, y).unwrap();
        if c.width == zookeepr_vt::CellWidth::SpacerTail {
            continue;
        }
        if c.text.is_empty() {
            s.push(' ');
        } else {
            s.push_str(&c.text);
        }
    }
    s.trim_end().to_owned()
}
