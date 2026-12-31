//! Panel sections (M3.U1, M3.U2, M3.U13; D26; user 2026-12-14; AC-PANEL-21, AC-PANEL-26, AC-PANEL-28,
//! AC-PANEL-42, AC-PANEL-43): how tall Attention and Agents are drawn, and the splitters that set their caps.
//!
//! The panel body below the filter holds Pinned (when something is, AC-PANEL-59) and Attention (when it has items), each with a
//! `section_gap` below, Projects (which takes the
//! rest) and Agents (when there are agents). Without a stored cap Attention draws at most
//! `limits.attention_max_rows` items plus a `+N` row and Agents at most `limits.agents_max_height_fraction` of the
//! panel; a stored cap (`ui.json` `panel.attention_height` / `panel.agents_height`, logical px) replaces that
//! default. Attention with less content stays content-sized and past its cap draws the items that fit plus `+N`;
//! Agents by default is content-sized and past its cap folds its idle rows and scrolls, while a stored Agents cap is
//! its height, also past its rows (user 2026-12-17: the Agents section is freely resizable). Projects keeps its
//! header plus `limits.projects_min_visible_rows` rows under the default caps, and only its header once a splitter
//! has stored a cap. When the window is too short, Agents shrinks first, then Attention, never below its header plus
//! `limits.section_min_rows` rows, and the stored caps stay as they are. Below that the panel scrolls
//! (AC-PANEL-28). What the agents said last stands under their names only where every row fits with it: in a full panel each
//! is one line (AC-PANEL-62).

/// `limits.attention_max_rows`.
pub const ATTENTION_MAX_ROWS: usize = 2;
/// `limits.pinned_max_rows`: more pinned rows scroll.
pub const PINNED_MAX_ROWS: usize = 6;
/// `limits.agents_max_height_fraction`.
pub const AGENTS_MAX_FRACTION: f32 = 0.40;
/// `limits.projects_min_visible_rows`.
pub const PROJECTS_MIN_ROWS: usize = 3;
/// `limits.section_min_rows`.
pub const SECTION_MIN_ROWS: usize = 1;
/// `metrics.panel.section_gap`: below Attention, above the Projects header.
pub const SECTION_GAP: f32 = 12.0;
/// `metrics.panel.agents_padding_top`, `agents_padding_bottom`, and the Agents top hairline.
pub const AGENTS_PADDING_TOP: f32 = 4.0;
pub const AGENTS_PADDING_BOTTOM: f32 = 8.0;
pub const HAIRLINE: f32 = 1.0;
/// `metrics.panel.resize_hit`: the splitters' band on each side of their line.
pub const RESIZE_HIT: f32 = 4.0;

/// The zoomed heights the sections are laid out with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    /// `metrics.panel.section_header_height`.
    pub header: f32,
    /// `metrics.row_height`: a tree or Agents row, and the `+N` entry.
    pub row: f32,
}

/// What the sections hold.
#[derive(Clone, Debug, PartialEq)]
pub struct Content {
    /// The panel body's height below the filter.
    pub height: f32,
    /// The panel's height, of which Agents takes at most [`AGENTS_MAX_FRACTION`] by default.
    pub panel: f32,
    /// Pinned rows; 0: no Pinned section.
    pub pinned: usize,
    /// Each Attention item's height, in order; empty: no Attention section.
    pub attention: Vec<f32>,
    /// Agents rows with every agent listed, and with the idle ones folded into one row; 0: no Agents section.
    pub agents: usize,
    pub agents_folded: usize,
    /// What the lines under the agents' names add when they are drawn.
    pub words: f32,
}

/// The stored caps (`ui.json`); `None` is the default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Caps {
    pub attention: Option<u32>,
    pub agents: Option<u32>,
}

/// How the sections are drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Layout {
    /// The Pinned section's height with its header (0: not drawn), not counting the gap below it; more rows scroll.
    pub pinned: f32,
    /// Attention's height with its header (0: not drawn), not counting the gap below it.
    pub attention: f32,
    /// Attention items drawn; the rest is the `+N` entry.
    pub attention_rows: usize,
    pub attention_more: usize,
    /// Agents' height with its hairline and padding (0: not drawn).
    pub agents: f32,
    /// The idle agents are folded into `+n idle`.
    pub folded: bool,
    /// The lines under the agents' names are drawn (AC-PANEL-62): all of them, where every row fits with them.
    pub words: bool,
    /// The smallest body height that shows everything at its minimum; past it the panel scrolls.
    pub min_body: f32,
}

/// Which splitter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Split {
    /// `panel.split:attention`: the gap between Attention and the Projects header.
    Attention,
    /// `panel.split:agents`: the Agents top hairline.
    Agents,
}

impl Split {
    pub const fn id(self) -> &'static str {
        match self {
            Split::Attention => "panel.split:attention",
            Split::Agents => "panel.split:agents",
        }
    }
}

fn attention_height(m: Metrics, items: &[f32], rows: usize) -> f32 {
    let more = if rows < items.len() { m.row } else { 0.0 };
    m.header + items.iter().take(rows).sum::<f32>() + more
}

/// The most items (at least one, at most `max`) whose section fits in `limit`.
fn attention_rows(m: Metrics, items: &[f32], max: usize, limit: f32) -> usize {
    (1..=max.min(items.len()))
        .rev()
        .find(|&rows| attention_height(m, items, rows) <= limit)
        .unwrap_or(SECTION_MIN_ROWS)
}

fn agents_height(m: Metrics, rows: usize) -> f32 {
    HAIRLINE + AGENTS_PADDING_TOP + m.header + rows as f32 * m.row + AGENTS_PADDING_BOTTOM
}

/// The Pinned section with `rows` rows.
fn pinned_height(m: Metrics, rows: usize) -> f32 {
    m.header + rows as f32 * m.row
}

/// What `height` px of a section take with the gap below them; nothing where it is not drawn.
fn with_gap(height: f32) -> f32 {
    if height > 0.0 { height + SECTION_GAP } else { 0.0 }
}

/// Attention at its smallest: the header and one item (with `+N` when there are more).
fn attention_min(m: Metrics, items: &[f32]) -> f32 {
    attention_height(m, items, SECTION_MIN_ROWS.min(items.len()))
}

/// Agents at its smallest: the header and one row.
fn agents_min(m: Metrics, rows: usize) -> f32 {
    agents_height(m, SECTION_MIN_ROWS.min(rows))
}

/// Projects at its smallest: the header and [`PROJECTS_MIN_ROWS`] rows.
pub fn projects_min(m: Metrics) -> f32 {
    m.header + PROJECTS_MIN_ROWS as f32 * m.row
}

/// What Projects keeps under `caps`: [`projects_min`] by default, its header alone once a splitter stored a cap
/// (the user gave the room away, user 2026-12-17).
fn projects_floor(m: Metrics, caps: Caps) -> f32 {
    if caps == Caps::default() {
        projects_min(m)
    } else {
        m.header
    }
}

/// The sections of `content` under `caps`.
pub fn layout(m: Metrics, content: &Content, caps: Caps) -> Layout {
    let items = &content.attention;
    let gap = if items.is_empty() { 0.0 } else { SECTION_GAP };
    let floor = projects_floor(m, caps);
    // Pinned has its rows first: the others keep their minimum below it.
    let pinned = if content.pinned == 0 {
        0.0
    } else {
        let smallest = |rows: usize| if rows == 0 { 0.0 } else { agents_min(m, rows) };
        let attention = if items.is_empty() { 0.0 } else { attention_min(m, items) };
        let others = attention + gap + floor + smallest(content.agents);
        let rows = content.pinned.min(PINNED_MAX_ROWS);
        (content.height - others - SECTION_GAP).clamp(pinned_height(m, SECTION_MIN_ROWS), pinned_height(m, rows))
    };
    let height = content.height - with_gap(pinned);
    // What each section asks for at its cap: by default a row count, else a height.
    let (attention_cap, max_rows) = match caps.attention {
        Some(cap) => (cap as f32, items.len()),
        None => (
            attention_height(m, items, ATTENTION_MAX_ROWS.min(items.len())),
            ATTENTION_MAX_ROWS,
        ),
    };
    let agents_cap = match caps.agents {
        Some(cap) => cap as f32,
        None => (content.panel * AGENTS_MAX_FRACTION).floor(),
    };
    let full = agents_height(m, content.agents);
    let folded = full > agents_cap && content.agents_folded < content.agents;
    let agents_rows = if folded { content.agents_folded } else { content.agents };
    let mut attention_limit = attention_cap.max(attention_min(m, items));
    // A short window: Agents gives way first, then Attention, each down to its minimum.
    let room = height - floor - gap;
    let wanted = |attention_limit: f32| {
        if items.is_empty() {
            0.0
        } else {
            attention_height(m, items, attention_rows(m, items, max_rows, attention_limit))
        }
    };
    let words = content.words > 0.0 && full + content.words <= agents_cap.min(room - wanted(attention_limit));
    let agents_content = agents_height(m, agents_rows) + if words { content.words } else { 0.0 };
    // A stored cap is the height the user dragged, past the rows too; the default stays content-sized.
    let mut agents = match caps.agents {
        _ if content.agents == 0 => 0.0,
        Some(_) => agents_cap.max(agents_min(m, agents_rows)),
        None => agents_content.min(agents_cap).max(agents_min(m, agents_rows)),
    };
    // Each only ever lowers its section (`min`), so with room to spare both stay as they are.
    agents = (room - wanted(attention_limit))
        .max(agents_min(m, agents_rows))
        .min(agents);
    attention_limit = (room - agents).max(attention_min(m, items)).min(attention_limit);
    let (attention, attention_rows) = if items.is_empty() {
        (0.0, 0)
    } else {
        let rows = attention_rows(m, items, max_rows, attention_limit);
        (attention_height(m, items, rows), rows)
    };
    Layout {
        pinned,
        attention,
        attention_rows,
        attention_more: items.len() - attention_rows,
        agents,
        folded,
        words,
        min_body: with_gap(pinned) + attention + gap + floor + agents,
    }
}

/// What a left press on a splitter did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Began,
    /// A double-click: the caller resets that section's cap and no drag runs.
    Reset,
}

/// The splitters' state: at most one drag, with the cap it shows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Drag {
    drag: Option<Running>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Running {
    split: Split,
    origin_y: f32,
    origin: f32,
    min: f32,
    max: f32,
    height: f32,
}

impl Drag {
    pub fn active(&self) -> bool {
        self.drag.is_some()
    }

    /// The caps the sections are laid out with: the running drag's for its section, else the stored ones.
    pub fn caps(&self, stored: Caps) -> Caps {
        let height = |d: &Running| Some(d.height.round() as u32);
        match &self.drag {
            Some(d) if d.split == Split::Attention => Caps {
                attention: height(d),
                ..stored
            },
            Some(d) => Caps {
                agents: height(d),
                ..stored
            },
            None => stored,
        }
    }

    /// A left press at window y `pointer_y` on `split`'s band, while `layout` of `content` is drawn.
    pub fn press(
        &mut self,
        split: Split,
        click_count: usize,
        pointer_y: f32,
        m: Metrics,
        content: &Content,
        layout: &Layout,
    ) -> Press {
        if click_count >= 2 {
            self.drag = None;
            return Press::Reset;
        }
        let gap = if content.attention.is_empty() { 0.0 } else { SECTION_GAP };
        // The drag stores a cap, so Projects gives down to its header.
        let room = content.height - with_gap(layout.pinned) - m.header - gap;
        let (origin, min, max) = match split {
            Split::Attention => (
                layout.attention,
                attention_min(m, &content.attention),
                room - layout.agents,
            ),
            Split::Agents => (layout.agents, agents_min(m, content.agents), room - layout.attention),
        };
        self.drag = Some(Running {
            split,
            origin_y: pointer_y,
            origin,
            min,
            max: max.max(min),
            height: origin,
        });
        Press::Began
    }

    /// The pointer moved to window y `pointer_y`: the boundary follows it (down grows Attention, up grows Agents),
    /// clamped to the section's minimum and to what Projects can give down to its header. Returns whether the cap changed.
    pub fn moved(&mut self, pointer_y: f32) -> bool {
        let Some(d) = &mut self.drag else { return false };
        let dy = pointer_y - d.origin_y;
        let grown = match d.split {
            Split::Attention => d.origin + dy,
            Split::Agents => d.origin - dy,
        };
        let height = grown.clamp(d.min, d.max).round();
        let changed = height != d.height;
        d.height = height;
        changed
    }

    /// The drag ended: the section and its cap to store, `None` when no drag ran.
    pub fn release(&mut self) -> Option<(Split, u32)> {
        let d = self.drag.take()?;
        Some((d.split, d.height.round() as u32))
    }

    /// Drops a running drag (the panel collapsed under it).
    pub fn cancel(&mut self) {
        self.drag = None;
    }
}

/// `caps` with `split`'s cap back to the default.
pub fn reset(caps: Caps, split: Split) -> Caps {
    match split {
        Split::Attention => Caps {
            attention: None,
            ..caps
        },
        Split::Agents => Caps { agents: None, ..caps },
    }
}

/// `caps` with `split`'s cap set to `height`.
pub fn store(caps: Caps, split: Split, height: u32) -> Caps {
    match split {
        Split::Attention => Caps {
            attention: Some(height),
            ..caps
        },
        Split::Agents => Caps {
            agents: Some(height),
            ..caps
        },
    }
}

#[cfg(test)]
#[path = "sections_tests.rs"]
mod tests;
