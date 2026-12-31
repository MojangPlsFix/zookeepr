//! Palette rows (M2.U2; R14, f3:76-79): kind groups and their headings, the lead slot, mono and muted spans, a
//! detail, a second line and end text, and how a row's text splits into runs of one face.

#![allow(
    clippy::single_range_in_vec_init,
    reason = "span lists (mono, muted, matched) often hold one range"
)]

use std::borrow::Cow;

use zookeepr_proto::model::Style;

use crate::icons::Icon;
use crate::vm::keymap::Chord;
use crate::vm::tabs::TabStatus;

/// A byte range of a row's text.
pub type Span = std::ops::Range<usize>;

/// The kind of a row. Rows sort by kind first (in this order), and a kind's heading is drawn only when the
/// visible rows mix kinds (AC-PAL-08); [`Group::Choices`] never has one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Group {
    /// What was chosen last in the command list, on top of it while nothing is typed (AC-PAL-28).
    LastUsed,
    /// Create rows, harness rows, path completions, refs, projects: the step's own choices.
    Choices,
    Actions,
    Worktrees,
    /// Local branches of the new-worktree step.
    Local,
    /// Remote branches of the new-worktree step.
    Remote,
}

impl Group {
    /// The heading (`copy.group_*`); `None` for [`Group::Choices`].
    pub const fn heading(self) -> Option<&'static str> {
        match self {
            Group::LastUsed => Some("Last used"),
            Group::Choices => None,
            Group::Actions => Some("Actions"),
            Group::Worktrees => Some("Worktrees"),
            Group::Local => Some("Local branches"),
            Group::Remote => Some("Remote branches"),
        }
    }

    /// The `palette.group:<slug>` id.
    pub const fn slug(self) -> &'static str {
        match self {
            Group::LastUsed => "last_used",
            Group::Choices => "choices",
            Group::Actions => "actions",
            Group::Worktrees => "worktrees",
            Group::Local => "local",
            Group::Remote => "remote",
        }
    }
}

/// The lead slot left of a row's title.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Lead {
    /// No slot: the title starts at the row padding (actions).
    None,
    /// An empty slot, so titles of the kind line up (a worktree without an agent: no glyph, D27).
    Blank,
    /// A `colors.muted` kind icon (`icons.add`, `icons.branch`, a harness icon, the default folder).
    Icon(Icon),
    /// A worktree's roll-up status glyph in the status slot (f3-palette's Worktrees rows).
    Status(TabStatus),
    /// A tab or a group: the user's icon, else the one it has by itself (its program's, the folder), in the user's colour,
    /// else `colors.muted`.
    Own(Icon, Style),
    /// A row of the search (AC-PAL-25): its status glyph slot (empty without a status), then the icon of a tab as for
    /// [`Lead::Own`], or the `colors.muted` one of a project or worktree.
    Found {
        status: Option<TabStatus>,
        icon: Icon,
        style: Style,
    },
}

/// A row's second line (`metrics.palette.row_height_two_line`): `type.roles.secondary`, with `mono` spans in the
/// `type.roles.path` face.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub text: Cow<'static, str>,
    pub mono: Vec<Span>,
}

/// One palette row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaletteItem {
    /// The item key (TEST-PLAN §item keys): an action id (`worktree.create`), `wt:<id>`, `project:<env>/<id>`,
    /// `harness:<kind>`, `path:<path>`, `create:<branch>`, `create_from:<branch>`, `branch:<name>`, `ref:<name>`,
    /// or [`CANCEL`].
    pub id: Cow<'static, str>,
    pub title: Cow<'static, str>,
    /// Right-aligned chord (AC-PAL-06); `None` when unbound (AC-PAL-07).
    pub chord: Option<Chord>,
    pub group: Group,
    pub lead: Lead,
    /// Spans of `title` in the mono face (branch names, R0).
    pub mono: Vec<Span>,
    /// Spans of `title` painted `colors.muted` (`type.roles.ancestor`: the `env ›` of a jump row).
    pub muted: Vec<Span>,
    /// `type.roles.branch` text after the title (a worktree's branch); matched like the title.
    pub detail: Option<Cow<'static, str>>,
    pub second: Option<Line>,
    /// Right-aligned `type.roles.time` text when there is no chord (project name, `Open worktree`, age).
    pub end: Option<Cow<'static, str>>,
    /// Whether `end` has the counters of a branch, which are coloured ([`crate::vm::ahead`]).
    pub counted: bool,
    /// Of rows of which one is in force: whether it is this one, which has a check at its end.
    pub checked: Option<bool>,
    /// Listed for every query, before the ranked rows of its group and without a highlight (the Create rows).
    pub fixed: bool,
    /// Matched but not drawn (a session's harness names).
    pub keywords: Option<Cow<'static, str>>,
    /// The search lists it only once something is typed (projects, worktrees).
    pub typed_only: bool,
}

impl PaletteItem {
    /// An action-like row: group [`Group::Actions`], no lead, no chord.
    pub fn new(id: impl Into<Cow<'static, str>>, title: impl Into<Cow<'static, str>>) -> PaletteItem {
        PaletteItem {
            id: id.into(),
            title: title.into(),
            chord: None,
            group: Group::Actions,
            lead: Lead::None,
            mono: Vec::new(),
            muted: Vec::new(),
            detail: None,
            second: None,
            end: None,
            counted: false,
            checked: None,
            fixed: false,
            keywords: None,
            typed_only: false,
        }
    }

    pub fn keywords(mut self, keywords: impl Into<Cow<'static, str>>) -> PaletteItem {
        self.keywords = Some(keywords.into());
        self
    }

    pub fn chord(mut self, chord: Option<Chord>) -> PaletteItem {
        self.chord = chord;
        self
    }

    pub fn group(mut self, group: Group) -> PaletteItem {
        self.group = group;
        self
    }

    pub fn lead(mut self, lead: Lead) -> PaletteItem {
        self.lead = lead;
        self
    }

    pub fn mono(mut self, mono: Vec<Span>) -> PaletteItem {
        self.mono = mono;
        self
    }

    pub fn muted(mut self, muted: Vec<Span>) -> PaletteItem {
        self.muted = muted;
        self
    }

    pub fn detail(mut self, detail: impl Into<Cow<'static, str>>) -> PaletteItem {
        self.detail = Some(detail.into());
        self
    }

    pub fn second(mut self, text: impl Into<Cow<'static, str>>, mono: Vec<Span>) -> PaletteItem {
        self.second = Some(Line {
            text: text.into(),
            mono,
        });
        self
    }

    /// An end text with the counters of a branch in it.
    pub fn counted_end(self, end: impl Into<Cow<'static, str>>) -> PaletteItem {
        PaletteItem {
            counted: true,
            ..self.end(end)
        }
    }

    pub fn end(mut self, end: impl Into<Cow<'static, str>>) -> PaletteItem {
        self.counted = false;
        self.end = Some(end.into());
        self
    }

    pub fn fixed(mut self) -> PaletteItem {
        self.fixed = true;
        self
    }

    pub fn typed_only(mut self) -> PaletteItem {
        self.typed_only = true;
        self
    }
}

/// How a span of a row's text is painted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Face {
    Plain,
    /// The mono face (`type.roles.branch`, `type.roles.path`).
    Mono,
    /// `colors.muted` (`type.roles.ancestor`).
    Muted,
}

/// Splits `0..len` into runs of one face at every edge of the `mono` and `muted` spans (mono wins where both
/// cover a byte); neighbouring runs of the same face merge.
pub fn segments(len: usize, mono: &[Span], muted: &[Span]) -> Vec<(Span, Face)> {
    let mut cuts: Vec<usize> = mono
        .iter()
        .chain(muted)
        .flat_map(|s| [s.start, s.end])
        .map(|c| c.min(len))
        .chain([0, len])
        .collect();
    cuts.sort_unstable();
    cuts.dedup();
    let mut runs: Vec<(Span, Face)> = Vec::with_capacity(cuts.len());
    for pair in cuts.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        let face = if mono.iter().any(|s| s.contains(&start)) {
            Face::Mono
        } else if muted.iter().any(|s| s.contains(&start)) {
            Face::Muted
        } else {
            Face::Plain
        };
        match runs.last_mut() {
            Some((last, f)) if *f == face => last.end = end,
            _ => runs.push((start..end, face)),
        }
    }
    runs
}

/// The parts of `ranges` inside `within`, relative to its start.
pub fn clip(ranges: &[Span], within: &Span) -> Vec<Span> {
    ranges
        .iter()
        .filter_map(|r| {
            let start = r.start.max(within.start);
            let end = r.end.min(within.end);
            (start < end).then(|| start - within.start..end - within.start)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builder_sets_every_field() {
        let item = PaletteItem::new("k", "t")
            .chord(Some(Chord::parse("Ctrl+Shift+N").expect("chord")))
            .group(Group::Local)
            .lead(Lead::Icon(Icon::Add))
            .mono(vec![0..1])
            .muted(vec![0..1])
            .detail("d")
            .second("s", vec![0..1])
            .end("e")
            .fixed();
        assert_eq!(item.chord.map(|c| c.to_string()).as_deref(), Some("Ctrl+Shift+N"));
        assert_eq!((item.group, item.lead), (Group::Local, Lead::Icon(Icon::Add)));
        assert_eq!((item.mono.clone(), item.muted.clone()), (vec![0..1], vec![0..1]));
        assert_eq!(item.detail.as_deref(), Some("d"));
        assert_eq!(
            item.second,
            Some(Line {
                text: "s".into(),
                mono: vec![0..1]
            })
        );
        assert_eq!((item.end.as_deref(), item.fixed), (Some("e"), true));
        let plain = PaletteItem::new("k", "t");
        assert_eq!(
            (plain.group, plain.lead, plain.fixed),
            (Group::Actions, Lead::None, false)
        );
    }

    #[test]
    fn segments_split_at_face_edges() {
        assert_eq!(segments(10, &[], &[]), [(0..10, Face::Plain)]);
        assert_eq!(segments(0, &[], &[]), Vec::<(Span, Face)>::new());
        // `Create branch login-fix from origin/main`.
        assert_eq!(
            segments(40, &[14..23, 29..40], &[]),
            [
                (0..14, Face::Plain),
                (14..23, Face::Mono),
                (23..29, Face::Plain),
                (29..40, Face::Mono)
            ]
        );
        assert_eq!(segments(5, &[0..5], &[]), [(0..5, Face::Mono)]);
        assert_eq!(segments(8, &[], &[0..3]), [(0..3, Face::Muted), (3..8, Face::Plain)]);
        // Mono wins over muted; touching spans of one face merge; spans past the end are cut.
        assert_eq!(
            segments(9, &[2..4, 4..6], &[0..3, 7..12]),
            [
                (0..2, Face::Muted),
                (2..6, Face::Mono),
                (6..7, Face::Plain),
                (7..9, Face::Muted)
            ]
        );
    }

    #[test]
    fn clip_shifts_into_the_segment() {
        assert_eq!(clip(&[0..2, 4..8, 12..14], &(3..10)), [1..5]);
        assert_eq!(clip(&[0..3, 3..5], &(3..5)), [0..2]);
        assert_eq!(clip(&[0..3], &(3..5)), Vec::<Span>::new());
        assert_eq!(clip(&[5..9], &(3..5)), Vec::<Span>::new());
        assert_eq!(clip(&[1..9], &(3..5)), [0..2]);
    }
}
