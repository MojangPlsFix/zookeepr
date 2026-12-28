//! The pictures of the file on the page: an SVG itself, and those a Markdown text names. Each is made as wide as it is drawn,
//! one at a time on a background thread, and made anew when that changed for good.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::RenderImage;

use crate::svg::Fit;
use crate::ui::markdown::Shown;
use crate::ui::picture::{self, Made};
use crate::vm::files::doc::Doc;

/// What the pictures out of sight may take of the memory, in bytes.
const KEPT_MAX: usize = 64 << 20;

/// What a picture is made of.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Source {
    Svg(Arc<Doc>),
    File(Arc<[u8]>),
}

/// How wide it is to be, in device pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Want {
    /// Its own size at this scale, in this room: until that is known.
    Own(Fit),
    Width(u32),
}

struct Entry {
    source: Option<Source>,
    made: Option<Made>,
    /// What it was made for, or could not be.
    done: Option<Want>,
    failed: Option<String>,
    want: Want,
    /// It was in sight in the last frame.
    seen: bool,
    /// The file may be another by now.
    stale: bool,
}

/// A picture to be made: [`Job::run`] on a background thread, then [`Pictures::made`].
pub(super) struct Job {
    pub(super) path: String,
    source: Source,
    want: Want,
}

#[derive(Default)]
pub(super) struct Pictures {
    entries: HashMap<String, Entry>,
    busy: bool,
}

impl Job {
    /// The SVG it is made of.
    pub(super) fn doc(&self) -> Option<&Arc<Doc>> {
        match &self.source {
            Source::Svg(doc) => Some(doc),
            Source::File(_) => None,
        }
    }

    pub(super) fn run(&self) -> Result<Made, String> {
        let nothing = || "it cannot be drawn".to_owned();
        match &self.source {
            Source::Svg(doc) => {
                let fit = match self.want {
                    Want::Own(fit) => fit,
                    Want::Width(width) => Fit {
                        scale: f32::MAX,
                        width,
                        height: u32::MAX,
                    },
                };
                picture::drawn(crate::svg_sys::drawn(doc.whole(), &fit)?).ok_or_else(nothing)
            }
            Source::File(file) => {
                let width = match self.want {
                    Want::Own(fit) => fit.width,
                    Want::Width(width) => width,
                };
                picture::decode_to(file, width).ok_or_else(nothing)
            }
        }
    }
}

impl Entry {
    fn size(&self) -> usize {
        let pixels = self
            .made
            .as_ref()
            .and_then(|made| made.image.as_bytes(0))
            .map_or(0, <[u8]>::len);
        let file = match &self.source {
            Some(Source::File(file)) => file.len(),
            _ => 0,
        };
        pixels + file
    }

    /// Whether it has to be made for what is wanted now.
    fn is_due(&self) -> bool {
        if self.source.is_none() || self.failed.is_some() || self.done == Some(self.want) {
            return false;
        }
        if self.done.is_none() {
            return true;
        }
        match (&self.made, self.want) {
            (Some(made), Want::Width(width)) => {
                let now = made.image.size(0).width.0 as u32;
                let whole = matches!(self.source, Some(Source::File(_))) && now as f32 >= made.size.0;
                now != width && !(whole && width > now)
            }
            (Some(_), Want::Own(_)) => false,
            (None, _) => true,
        }
    }
}

impl Pictures {
    /// What there is of the picture at `path`.
    pub(super) fn shown(&self, path: &str) -> Shown {
        match self.entries.get(path) {
            Some(Entry { made: Some(made), .. }) => Shown::Ready {
                image: Arc::clone(&made.image),
                size: made.size,
                ground: made.ground,
            },
            Some(Entry { failed: Some(_), .. }) => Shown::Missing,
            _ => Shown::Waiting,
        }
    }

    /// The pictures in sight and how they are wanted. The paths returned are to be asked of the core, and the pictures are
    /// not needed any more.
    pub(super) fn want(&mut self, wanted: Vec<(String, Want)>) -> (Vec<String>, Vec<Arc<RenderImage>>) {
        self.entries.values_mut().for_each(|entry| entry.seen = false);
        let mut asks = Vec::new();
        for (path, want) in wanted {
            let entry = self.entries.entry(path.clone()).or_insert_with(|| Entry {
                source: None,
                made: None,
                done: None,
                failed: None,
                want,
                seen: true,
                stale: true,
            });
            (entry.want, entry.seen) = (want, true);
            if entry.stale {
                asks.push(path);
            }
        }
        let kept: usize = self.entries.values().map(Entry::size).sum();
        let mut gone = Vec::new();
        if kept > KEPT_MAX {
            self.entries.retain(|_, entry| {
                if !entry.seen {
                    gone.extend(entry.made.take().map(|made| made.image));
                }
                entry.seen
            });
        }
        (asks, gone)
    }

    /// What the picture at `path` is made of; `None` when there is none. True when it is to be made of that.
    pub(super) fn came(&mut self, path: &str, source: Option<Source>) -> bool {
        let Some(entry) = self.entries.get_mut(path) else {
            return false;
        };
        entry.stale = false;
        if entry.source.is_none() || entry.source != source {
            entry.failed = source.is_none().then(String::new);
            entry.source = source;
            entry.done = None;
        }
        entry.is_due()
    }

    /// How it went with the picture at `path` as it is now, once it was made: why it could not be.
    pub(super) fn end(&self, path: &str) -> Option<Option<String>> {
        let entry = self.entries.get(path)?;
        entry.done.map(|_| entry.failed.clone())
    }

    /// The file on the page changed: its pictures may have, too.
    pub(super) fn outdate(&mut self) {
        self.entries.values_mut().for_each(|entry| entry.stale = true);
    }

    /// Another file: the pictures that are not needed any more.
    pub(super) fn clear(&mut self) -> Vec<Arc<RenderImage>> {
        let made = self.entries.drain().filter_map(|(_, entry)| entry.made);
        made.map(|made| made.image).collect()
    }

    /// The next picture to be made. `settled`: how wide they are has not changed for a moment, or one that is there stays as
    /// it is.
    pub(super) fn next(&mut self, settled: bool) -> Option<Job> {
        if self.busy {
            return None;
        }
        let due =
            |entry: &Entry| entry.seen && entry.is_due() && (settled || entry.made.is_none() || entry.done.is_none());
        let (path, entry) = self.entries.iter().find(|(_, entry)| due(entry))?;
        self.busy = true;
        Some(Job {
            path: path.clone(),
            source: entry.source.clone()?,
            want: entry.want,
        })
    }

    /// Whether one that is there is wanted in another size.
    pub(super) fn unsettled(&self) -> bool {
        self.entries.values().any(|entry| entry.seen && entry.is_due())
    }

    pub(super) fn is_busy(&self) -> bool {
        self.busy
    }

    /// `job` is done: the picture it takes the place of.
    pub(super) fn made(&mut self, job: &Job, made: Result<Made, String>) -> Option<Arc<RenderImage>> {
        self.busy = false;
        let entry = self
            .entries
            .get_mut(&job.path)
            .filter(|entry| entry.source.as_ref() == Some(&job.source));
        let Some(entry) = entry else {
            return made.ok().map(|made| made.image);
        };
        entry.done = Some(job.want);
        entry.failed = made.as_ref().err().cloned();
        let old = std::mem::replace(&mut entry.made, made.ok());
        old.map(|old| old.image)
    }
}
