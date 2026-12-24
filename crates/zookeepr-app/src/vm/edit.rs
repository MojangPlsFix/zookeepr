//! The Edit modal (M2.U5; D31, R6, `layout-c3.html` c3-edit-*, c3-rename): edit a project or group (name, icon,
//! colour), rename a worktree, or create a group, then send P8's `project.rename`, `group.rename`,
//! `worktree.rename` or `group.create`.
//!
//! [`Edit`] holds what the modal shows and decides every key: the focus stop (name → icon grid → colour row →
//! [hex] → Cancel → primary, wrapping; AC-MODAL-11), the grid and colour cursors (arrows move, Enter or Space picks),
//! the Custom icon view (full-set glyph search, [`search`]), the custom colour picker ([`Hsv`], linked to the hex
//! field) and validation on save (AC-MODAL-22, AC-MODAL-24). The view feeds it the three text fields' contents and
//! performs the [`Outcome`]. A glyph icon is sent as its `U+XXXX` codepoint, so the tree draws exactly the chosen
//! glyph whatever its name; the curated folder means "no icon" (R8's default).

use std::ops::Range;
use std::sync::OnceLock;

use serde_json::{Value, json};
use zookeepr_proto::model::{Choice, EnvPath, Icon, NONE, ProjectView, Worktree};

use crate::vm::env_look::{EnvEdit, Look};
use crate::vm::filter::find;
use crate::vm::rail::EnvIcon;
use crate::vm::tree::{IconDraw, icon_draw, tint};

/// `copy.*` of the modal.
pub const EDIT_PROJECT: &str = "Edit project";
pub const EDIT_GROUP: &str = "Edit group";
pub const EDIT_ENVIRONMENT: &str = "Edit environment";
pub const RENAME_WORKTREE: &str = "Rename worktree";
pub const SAVE: &str = "Save";
pub const CREATE_GROUP: &str = "Create group";
/// Accepted defaults (DECISIONS 2026-12-16, delegated UX copy): the empty-name line (AC-MODAL-24), the reserved group
/// name, an invalid hex.
pub const EMPTY_NAME: &str = "Name can't be empty";
pub const RESERVED_GROUP: &str = "None is reserved for no group";
pub const BAD_HEX: &str = "Use six hex digits, like #7fb4ca";
/// Accepted default (DECISIONS 2026-12-16): the chooser returned a file that is no PNG or SVG (GPUI 0.3's chooser
/// cannot filter, AC-MODAL-16).
pub const NOT_IMAGE: &str = "Choose a PNG or SVG file";

/// `metrics.modal.icon_columns`.
pub const ICON_COLUMNS: usize = 10;
/// Glyph result rows shown at once (c3-edit-custom-icon draws five hits).
pub const GLYPH_ROWS: usize = 6;
/// Hits kept per search.
const MAX_HITS: usize = 200;
/// `metrics.picker.sv_width`, `sv_height`.
pub const SV_WIDTH: f32 = 200.0;
pub const SV_HEIGHT: f32 = 120.0;

/// What is being edited.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Project {
        id: String,
        name: String,
    },
    Group {
        project: String,
        name: String,
    },
    Worktree {
        id: String,
        dir: String,
    },
    NewGroup {
        project: String,
    },
    /// `own` and `icon` are what it is called and looks like by itself.
    Env {
        id: String,
        own: String,
        icon: EnvIcon,
    },
}

/// The line under the name (AC-MODAL-04, AC-MODAL-20).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Info {
    /// A project's root, `~`-shortened, in mono.
    Path(String),
    /// A worktree's branch, after `icons.branch_info`.
    Branch(String),
    /// What an environment is, whatever it is called.
    Text(String),
}

/// The icon in effect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IconPick {
    /// No icon: the default folder (R8), or an environment's own icon.
    Folder,
    Glyph(char),
    /// A PNG or SVG file, drawn untinted.
    Image(String),
}

/// The colour in effect: index into the swatches, or a custom `0xRRGGBB`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorPick {
    None,
    Swatch(usize),
    Custom(u32),
}

/// A focus stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// A server's address.
    Address,
    Name,
    Icons,
    /// The Custom icon search field (the hits move with ↑/↓ from it).
    Glyphs,
    Colors,
    Hex,
    Cancel,
    Primary,
}

/// A key the open modal handles; everything else goes to the focused field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModalKey {
    Next,
    Prev,
    Up,
    Down,
    Left,
    Right,
    Enter,
    Space,
    Escape,
}

/// A daemon request.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub method: &'static str,
    pub params: Value,
}

/// What a key or click did.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Stay,
    /// Close; nothing is sent (Escape, Cancel, a save that changes nothing).
    Close,
    /// Close and send.
    Save(Request),
    /// The environment `id` changes so; the modal closes once that is saved.
    SaveEnv(String, EnvEdit),
    /// Open the platform file chooser for a PNG or SVG (AC-MODAL-16).
    ChooseImage,
}

/// One full-set search hit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub name: String,
    pub glyph: char,
    /// The matched characters of `name` (R4).
    pub matched: Option<Range<usize>>,
}

/// The Symbols Nerd Font glyph-name table (`ci/glyph-table.py`): raw DEFLATE of `name<TAB>hex<LF>` lines, inflated on
/// first use and kept for the session (AC-MODAL-15).
pub struct GlyphTable {
    packed: &'static [u8],
    names: OnceLock<String>,
}

impl GlyphTable {
    pub const fn new(packed: &'static [u8]) -> GlyphTable {
        GlyphTable {
            packed,
            names: OnceLock::new(),
        }
    }

    /// Whether the table was inflated.
    pub fn is_loaded(&self) -> bool {
        self.names.get().is_some()
    }

    /// The compressed size in bytes.
    pub fn packed_len(&self) -> usize {
        self.packed.len()
    }

    /// The lines, inflating them on the first call; a corrupt table reads as empty.
    pub fn lines(&self) -> &str {
        self.names.get_or_init(|| {
            miniz_oxide::inflate::decompress_to_vec(self.packed)
                .ok()
                .and_then(|bytes| String::from_utf8(bytes).ok())
                .unwrap_or_default()
        })
    }
}

/// The bundled table (Symbols Nerd Font 3.5.1).
pub static GLYPHS: GlyphTable = GlyphTable::new(include_bytes!("../../assets/glyphnames.deflate"));

/// `name<TAB>hex` → (name, glyph).
fn entry(line: &str) -> Option<(&str, char)> {
    let (name, hex) = line.split_once('\t')?;
    Some((name, char::from_u32(u32::from_str_radix(hex, 16).ok()?)?))
}

/// The glyph called exactly `name` in `lines`.
pub fn glyph_named(lines: &str, name: &str) -> Option<char> {
    let mut entries = lines.lines().filter_map(entry);
    entries.find(|(known, _)| *known == name).map(|(_, glyph)| glyph)
}

/// The codepoint a query names: `U+F1617`, `u+f1617` or `f1617` (4–6 hex digits).
fn codepoint(query: &str) -> Option<char> {
    let hex = query
        .strip_prefix("U+")
        .or_else(|| query.strip_prefix("u+"))
        .unwrap_or(query);
    let digits = (4..=6).contains(&hex.len()) && hex.bytes().all(|b| b.is_ascii_hexdigit());
    digits
        .then(|| char::from_u32(u32::from_str_radix(hex, 16).ok()?))
        .flatten()
}

/// Full-set glyph search (AC-MODAL-14): a pasted codepoint first lists the glyphs at it; then names containing the
/// query, those whose part after the prefix is the query first, then those where it starts a word (after `-` or
/// `_`), then the rest, each tier in name order. At most [`MAX_HITS`].
pub fn search(lines: &str, query: &str) -> Vec<Hit> {
    let query = query.trim();
    if query.is_empty() {
        return Vec::new();
    }
    let at = codepoint(query);
    let mut hits: Vec<(u8, Hit)> = Vec::new();
    for (name, glyph) in lines.lines().filter_map(entry) {
        if Some(glyph) == at {
            hits.push((
                0,
                Hit {
                    name: name.to_owned(),
                    glyph,
                    matched: None,
                },
            ));
            continue;
        }
        let Some(matched) = find(name, query) else { continue };
        let rest = name.split_once('-').map_or(name, |(_, rest)| rest);
        let tier = if rest.eq_ignore_ascii_case(query) {
            1
        } else if matched.start == 0 || matches!(name.as_bytes()[matched.start - 1], b'-' | b'_') {
            2
        } else {
            3
        };
        hits.push((
            tier,
            Hit {
                name: name.to_owned(),
                glyph,
                matched: Some(matched),
            },
        ));
    }
    hits.sort_by_key(|(tier, _)| *tier);
    hits.into_iter().take(MAX_HITS).map(|(_, hit)| hit).collect()
}

/// Hue (degrees, 0–360), saturation and value (0–1) of the custom colour picker.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hsv {
    pub h: f32,
    pub s: f32,
    pub v: f32,
}

impl Hsv {
    pub fn from_rgb(rgb: u32) -> Hsv {
        let [r, g, b] = [16, 8, 0].map(|shift| ((rgb >> shift) & 0xff) as f32 / 255.0);
        let max = r.max(g).max(b);
        let d = max - r.min(g).min(b);
        let h = if d == 0.0 {
            0.0
        } else if max == r {
            60.0 * ((g - b) / d).rem_euclid(6.0)
        } else if max == g {
            60.0 * ((b - r) / d + 2.0)
        } else {
            60.0 * ((r - g) / d + 4.0)
        };
        let s = if max == 0.0 { 0.0 } else { d / max };
        Hsv { h, s, v: max }
    }

    pub fn to_rgb(self) -> u32 {
        let c = self.v * self.s;
        let x = c * (1.0 - ((self.h / 60.0).rem_euclid(2.0) - 1.0).abs());
        let (r, g, b) = match (self.h.rem_euclid(360.0) / 60.0) as u32 {
            0 => (c, x, 0.0),
            1 => (x, c, 0.0),
            2 => (0.0, c, x),
            3 => (0.0, x, c),
            4 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        let m = self.v - c;
        let byte = |f: f32| ((f + m) * 255.0).round().clamp(0.0, 255.0) as u32;
        byte(r) * 0x1_0000 + byte(g) * 0x100 + byte(b)
    }

    /// The SV ring's centre in the `SV_WIDTH`×`SV_HEIGHT` square.
    pub fn ring(self) -> (f32, f32) {
        (self.s * SV_WIDTH, (1.0 - self.v) * SV_HEIGHT)
    }

    /// The hue bar's centre on the strip, `SV_WIDTH` wide.
    pub fn bar(self) -> f32 {
        self.h / 360.0 * SV_WIDTH
    }
}

/// `#rrggbb` (lower case).
pub fn hex(rgb: u32) -> String {
    format!("#{rgb:06x}")
}

/// `#rrggbb` or `rrggbb`, any case.
pub fn parse_hex(text: &str) -> Option<u32> {
    let digits = text.trim().strip_prefix('#').unwrap_or(text.trim());
    (digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(digits, 16).ok())
        .flatten()
}

/// The open modal.
#[derive(Clone, Debug)]
pub struct Edit {
    kind: Kind,
    title: String,
    info: Option<Info>,
    /// A server's, and the one it had.
    address: Option<(String, String)>,
    address_error: Option<String>,
    /// Sibling group names a group may not take.
    taken: Vec<String>,
    initial_name: String,
    name: String,
    initial_icon: IconPick,
    icon: IconPick,
    initial_color: ColorPick,
    color: ColorPick,
    curated: &'static [(&'static str, char)],
    swatches: &'static [(&'static str, u32)],
    focus: Stop,
    /// The focused icon cell; `curated.len()` is Custom….
    grid: usize,
    /// The focused colour cell: 0 None, 1–8 the swatches, 9 Custom.
    swatch: usize,
    /// Whether an image of this computer can be the icon (`Choose image…`).
    images: bool,
    /// The Custom icon view: its hits and the selected row (`hits.len()` is Choose image…, with [`Edit::images`]).
    glyphs: Option<(Vec<Hit>, usize)>,
    /// The custom colour picker, open.
    picker: Option<Hsv>,
    hex: String,
    error: Option<String>,
    hex_error: Option<String>,
}

impl Edit {
    #[allow(clippy::too_many_arguments, reason = "one constructor for the four kinds")]
    fn new(
        kind: Kind,
        title: String,
        name: &str,
        info: Option<Info>,
        icon: Option<&Icon>,
        color: Option<&str>,
        curated: &'static [(&'static str, char)],
        swatches: &'static [(&'static str, u32)],
    ) -> Edit {
        let icon = match icon_draw(icon, curated) {
            Some(IconDraw::Glyph(c)) => IconPick::Glyph(c),
            Some(IconDraw::Image(path)) => IconPick::Image(path),
            None => IconPick::Folder,
        };
        let color = match (
            color.and_then(|c| swatches.iter().position(|(n, _)| *n == c)),
            tint(color, swatches),
        ) {
            (Some(at), _) => ColorPick::Swatch(at),
            (None, Some(rgb)) => ColorPick::Custom(rgb),
            (None, None) => ColorPick::None,
        };
        let mut edit = Edit {
            kind,
            title,
            info,
            address: None,
            address_error: None,
            taken: Vec::new(),
            initial_name: name.to_owned(),
            name: name.to_owned(),
            initial_icon: icon.clone(),
            icon,
            initial_color: color,
            color,
            curated,
            swatches,
            focus: Stop::Name,
            grid: 0,
            swatch: 0,
            images: true,
            glyphs: None,
            picker: None,
            hex: String::new(),
            error: None,
            hex_error: None,
        };
        if let ColorPick::Custom(rgb) = color {
            edit.open_picker(rgb);
        }
        edit
    }

    /// Edit project: its alias (else name), icon and colour; `path` is its root as shown.
    pub fn project(
        project: &ProjectView,
        path: String,
        curated: &'static [(&'static str, char)],
        swatches: &'static [(&'static str, u32)],
    ) -> Edit {
        let p = &project.project;
        let kind = Kind::Project {
            id: p.id.as_str().to_owned(),
            name: p.name.clone(),
        };
        let shown = p.alias.as_deref().unwrap_or(&p.name);
        let (icon, color) = (p.icon.as_ref(), p.color.as_deref());
        Edit::new(
            kind,
            EDIT_PROJECT.into(),
            shown,
            Some(Info::Path(path)),
            icon,
            color,
            curated,
            swatches,
        )
    }

    /// Edit group `name` of `project`; `None` when it has no such group.
    pub fn group(
        project: &ProjectView,
        name: &str,
        curated: &'static [(&'static str, char)],
        swatches: &'static [(&'static str, u32)],
    ) -> Option<Edit> {
        let group = project.project.groups.iter().find(|g| g.name == name)?;
        let kind = Kind::Group {
            project: project.project.id.as_str().to_owned(),
            name: name.to_owned(),
        };
        let (icon, color) = (group.icon.as_ref(), group.color.as_deref());
        let mut edit = Edit::new(kind, EDIT_GROUP.into(), name, None, icon, color, curated, swatches);
        edit.taken = siblings(project, Some(name));
        Some(edit)
    }

    /// The same without `Choose image…`: a server cannot read this computer's images.
    pub fn without_images(mut self) -> Edit {
        self.images = false;
        self
    }

    /// Whether `Choose image…` is offered.
    pub fn images(&self) -> bool {
        self.images
    }

    /// Rename worktree: its shown name, selected (AC-MODAL-20); the branch on the info line.
    pub fn worktree(worktree: &Worktree) -> Edit {
        let path = worktree.path.as_str().trim_end_matches(['/', '\\']);
        let dir = path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned();
        let kind = Kind::Worktree {
            id: worktree.id.as_str().to_owned(),
            dir,
        };
        let head = worktree.branch.clone().or_else(|| worktree.detached.clone());
        let info = head.map(Info::Branch);
        let name = worktree.display_name();
        Edit::new(kind, RENAME_WORKTREE.into(), name, info, None, None, &[], &[])
    }

    /// New group in `project` (`copy.modal_new_group`).
    pub fn new_group(
        project: &ProjectView,
        curated: &'static [(&'static str, char)],
        swatches: &'static [(&'static str, u32)],
    ) -> Edit {
        let p = &project.project;
        let title = format!("New group in {}", p.alias.as_deref().unwrap_or(&p.name));
        let kind = Kind::NewGroup {
            project: p.id.as_str().to_owned(),
        };
        let mut edit = Edit::new(kind, title, "", None, None, None, curated, swatches);
        edit.taken = siblings(project, None);
        edit
    }

    /// Edit environment `id`, called `shown`: its name, `look` and, for a server, its `address`. `own` and `icon` are what
    /// it has without them.
    #[allow(clippy::too_many_arguments, reason = "what one environment is")]
    pub fn environment(
        id: &str,
        own: &str,
        shown: &str,
        icon: EnvIcon,
        look: &Look,
        address: Option<&str>,
        info: Option<String>,
        curated: &'static [(&'static str, char)],
        swatches: &'static [(&'static str, u32)],
    ) -> Edit {
        let kind = Kind::Env {
            id: id.to_owned(),
            own: own.to_owned(),
            icon,
        };
        let (title, info) = (EDIT_ENVIRONMENT.into(), info.map(Info::Text));
        let mut edit = Edit::new(kind, title, shown, info, None, look.color.as_deref(), curated, swatches);
        edit.icon = match look.draw(swatches).icon {
            Some(IconDraw::Glyph(c)) => IconPick::Glyph(c),
            Some(IconDraw::Image(path)) => IconPick::Image(path),
            None => IconPick::Folder,
        };
        edit.initial_icon = edit.icon.clone();
        edit.address = address.map(|address| (address.to_owned(), address.to_owned()));
        edit
    }

    pub fn kind(&self) -> &Kind {
        &self.kind
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    /// The primary button: `Create group` for a new group, else `Save`.
    pub fn primary(&self) -> &'static str {
        match self.kind {
            Kind::NewGroup { .. } => CREATE_GROUP,
            _ => SAVE,
        }
    }

    /// The name the field starts with.
    pub fn initial_name(&self) -> &str {
        &self.initial_name
    }

    /// A server's address, as it is typed.
    pub fn address(&self) -> Option<&str> {
        self.address.as_ref().map(|(_, now)| now.as_str())
    }

    pub fn address_error(&self) -> Option<&str> {
        self.address_error.as_deref()
    }

    pub fn set_address(&mut self, text: &str) {
        if let Some((_, now)) = &mut self.address
            && now != text
        {
            text.clone_into(now);
            self.address_error = None;
        }
    }

    /// The change was not saved because of `why`: what was typed stays.
    pub fn refuse(&mut self, why: String) {
        if self.address.as_ref().is_some_and(|(before, now)| before != now) {
            self.address_error = Some(why);
            self.focus = Stop::Address;
        } else {
            self.error = Some(why);
            self.focus = Stop::Name;
        }
    }

    /// The icon an environment has by itself.
    pub fn own_icon(&self) -> Option<EnvIcon> {
        match self.kind {
            Kind::Env { icon, .. } => Some(icon),
            _ => None,
        }
    }

    /// The icons of the grid.
    pub fn curated(&self) -> &'static [(&'static str, char)] {
        self.curated
    }

    /// Whether the field opens with its text selected (Rename worktree, AC-MODAL-20).
    pub fn selects_name(&self) -> bool {
        matches!(self.kind, Kind::Worktree { .. })
    }

    pub fn info(&self) -> Option<&Info> {
        self.info.as_ref()
    }

    /// Projects and groups have the icon and colour rows (D31).
    pub fn styled(&self) -> bool {
        !matches!(self.kind, Kind::Worktree { .. })
    }

    pub fn icon(&self) -> &IconPick {
        &self.icon
    }

    pub fn color(&self) -> ColorPick {
        self.color
    }

    /// The ink of a glyph icon: the colour in effect, `None` for none (muted).
    pub fn tint(&self) -> Option<u32> {
        match self.color {
            ColorPick::None => None,
            ColorPick::Swatch(at) => self.swatches.get(at).map(|(_, rgb)| *rgb),
            ColorPick::Custom(rgb) => Some(rgb),
        }
    }

    pub fn focus(&self) -> Stop {
        self.focus
    }

    /// The focused icon cell; [`Edit::custom_cell`] is Custom….
    pub fn grid_cursor(&self) -> usize {
        self.grid
    }

    /// The index of the Custom… cell.
    pub fn custom_cell(&self) -> usize {
        self.curated.len()
    }

    /// The cell outlined as the current icon (AC-MODAL-07): its curated glyph, the folder for none, else Custom….
    pub fn current_cell(&self) -> usize {
        let glyph = match &self.icon {
            IconPick::Folder => self.curated.iter().position(|(n, _)| no_icon(n)),
            IconPick::Glyph(c) => self.curated.iter().position(|(_, g)| g == c),
            IconPick::Image(_) => None,
        };
        glyph.unwrap_or(self.custom_cell())
    }

    /// The focused colour cell: 0 None, 1–8 the swatches, 9 Custom.
    pub fn swatch_cursor(&self) -> usize {
        self.swatch
    }

    /// The colour cell outlined as current.
    pub fn current_swatch(&self) -> usize {
        match self.color {
            ColorPick::None => 0,
            ColorPick::Swatch(at) => at + 1,
            ColorPick::Custom(_) => self.swatches.len() + 1,
        }
    }

    /// The Custom icon view's hits and selected row, while it is open.
    pub fn glyphs(&self) -> Option<(&[Hit], usize)> {
        self.glyphs.as_ref().map(|(hits, at)| (hits.as_slice(), *at))
    }

    /// The hit rows shown: [`GLYPH_ROWS`] around the selection.
    pub fn glyph_window(&self) -> Range<usize> {
        let Some((hits, at)) = &self.glyphs else { return 0..0 };
        let start = (*at + 1)
            .saturating_sub(GLYPH_ROWS)
            .min(hits.len().saturating_sub(GLYPH_ROWS));
        start..(start + GLYPH_ROWS).min(hits.len())
    }

    pub fn picker(&self) -> Option<Hsv> {
        self.picker
    }

    /// The hex field's text.
    pub fn hex(&self) -> &str {
        &self.hex
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn hex_error(&self) -> Option<&str> {
        self.hex_error.as_deref()
    }

    /// The name field changed; its error goes.
    pub fn set_name(&mut self, name: &str) {
        name.clone_into(&mut self.name);
        self.error = None;
    }

    /// The glyph search changed: new hits from `lines`, the first selected.
    pub fn set_query(&mut self, lines: &str, query: &str) {
        if self.glyphs.is_some() {
            self.glyphs = Some((search(lines, query), 0));
        }
    }

    /// The hex field changed: a valid colour takes effect at once (AC-MODAL-17); its error goes.
    pub fn set_hex(&mut self, text: &str) {
        text.clone_into(&mut self.hex);
        self.hex_error = None;
        if let Some(rgb) = parse_hex(text) {
            self.color = ColorPick::Custom(rgb);
            self.picker = Some(Hsv::from_rgb(rgb));
        }
    }

    /// A drag in the SV square or the hue strip: the colour and the hex text follow.
    pub fn set_hsv(&mut self, hsv: Hsv) {
        let rgb = hsv.to_rgb();
        self.color = ColorPick::Custom(rgb);
        self.picker = Some(hsv);
        self.hex = hex(rgb);
        self.hex_error = None;
    }

    /// The file chooser's answer: a PNG or SVG becomes the icon and the grid shows again; any other file leaves
    /// everything as it was and says so on the error line.
    pub fn set_image(&mut self, path: &str) {
        let lower = path.to_ascii_lowercase();
        if lower.ends_with(".png") || lower.ends_with(".svg") {
            self.icon = IconPick::Image(path.to_owned());
            self.error = None;
            self.close_glyphs();
        } else {
            self.error = Some(NOT_IMAGE.to_owned());
        }
    }

    /// A click on a stop (a field, a button).
    pub fn set_focus(&mut self, stop: Stop) {
        self.enter(stop);
    }

    /// A click on icon cell `at`.
    pub fn click_icon(&mut self, at: usize) -> Outcome {
        self.grid = at.min(self.custom_cell());
        self.focus = Stop::Icons;
        self.pick_icon()
    }

    /// A click on colour cell `at`.
    pub fn click_color(&mut self, at: usize) {
        self.swatch = at.min(self.swatches.len() + 1);
        self.focus = Stop::Colors;
        self.pick_color();
    }

    /// A click on hit row `at` (`hits.len()` is Choose image…).
    pub fn click_glyph(&mut self, at: usize) -> Outcome {
        if let Some((_, selected)) = &mut self.glyphs {
            *selected = at;
        }
        self.pick_glyph()
    }

    /// The back chevron: the icon grid again.
    pub fn back(&mut self) {
        self.close_glyphs();
    }

    fn close_glyphs(&mut self) {
        if self.glyphs.take().is_some() {
            self.focus = Stop::Icons;
            self.grid = self.custom_cell();
        }
    }

    fn open_picker(&mut self, rgb: u32) {
        self.picker = Some(Hsv::from_rgb(rgb));
        self.hex = hex(rgb);
    }

    /// The stops in Tab order.
    fn stops(&self) -> Vec<Stop> {
        let mut stops: Vec<Stop> = self.address.iter().map(|_| Stop::Address).collect();
        stops.push(Stop::Name);
        if self.styled() {
            stops.push(if self.glyphs.is_some() {
                Stop::Glyphs
            } else {
                Stop::Icons
            });
            stops.push(Stop::Colors);
            if self.picker.is_some() {
                stops.push(Stop::Hex);
            }
        }
        stops.extend([Stop::Cancel, Stop::Primary]);
        stops
    }

    /// Focus moves to `stop`; entering the grid or the colour row puts its cursor on the current choice.
    fn enter(&mut self, stop: Stop) {
        if stop == Stop::Icons {
            self.grid = self.current_cell();
        }
        if stop == Stop::Colors {
            self.swatch = self.current_swatch();
        }
        self.focus = stop;
    }

    fn tab(&mut self, forward: bool) {
        if self.focus == Stop::Hex && parse_hex(&self.hex).is_none() {
            self.hex_error = Some(BAD_HEX.to_owned());
        }
        let stops = self.stops();
        let at = stops.iter().position(|s| *s == self.focus).unwrap_or(0);
        let len = stops.len();
        let next = if forward { (at + 1) % len } else { (at + len - 1) % len };
        self.enter(stops[next]);
    }

    /// One key of the open modal.
    pub fn handle(&mut self, key: ModalKey) -> Outcome {
        match key {
            ModalKey::Escape => return Outcome::Close,
            ModalKey::Next => self.tab(true),
            ModalKey::Prev => self.tab(false),
            _ => return self.key_in(key),
        }
        Outcome::Stay
    }

    fn key_in(&mut self, key: ModalKey) -> Outcome {
        let activate = matches!(key, ModalKey::Enter | ModalKey::Space);
        match self.focus {
            Stop::Address | Stop::Name | Stop::Hex if key == ModalKey::Enter => self.save(),
            Stop::Icons if activate => self.pick_icon(),
            Stop::Icons => {
                self.grid = grid_step(self.grid, self.custom_cell(), key);
                Outcome::Stay
            }
            Stop::Colors if activate => {
                self.pick_color();
                Outcome::Stay
            }
            Stop::Colors => {
                let last = self.swatches.len() + 1;
                self.swatch = match key {
                    ModalKey::Left => self.swatch.saturating_sub(1),
                    ModalKey::Right => (self.swatch + 1).min(last),
                    _ => self.swatch,
                };
                Outcome::Stay
            }
            Stop::Glyphs if key == ModalKey::Enter => self.pick_glyph(),
            Stop::Glyphs => {
                let rows = usize::from(self.images);
                if let Some((hits, at)) = &mut self.glyphs {
                    *at = match key {
                        ModalKey::Up => at.saturating_sub(1),
                        ModalKey::Down => (*at + 1).min((hits.len() + rows).saturating_sub(1)),
                        _ => *at,
                    };
                }
                Outcome::Stay
            }
            Stop::Cancel if activate => Outcome::Close,
            Stop::Primary if activate => self.save(),
            _ => Outcome::Stay,
        }
    }

    /// Enter or Space on the focused icon cell: a curated glyph (the folder clears the icon), or the Custom icon
    /// view with its search focused.
    fn pick_icon(&mut self) -> Outcome {
        match self.curated.get(self.grid) {
            Some((name, _)) if no_icon(name) => self.icon = IconPick::Folder,
            Some((_, glyph)) => self.icon = IconPick::Glyph(*glyph),
            None => {
                self.glyphs = Some((Vec::new(), 0));
                self.focus = Stop::Glyphs;
            }
        }
        Outcome::Stay
    }

    /// Enter on the selected hit: that glyph, back on the grid; on Choose image…, the file chooser.
    fn pick_glyph(&mut self) -> Outcome {
        let Some((hits, at)) = &self.glyphs else {
            return Outcome::Stay;
        };
        match hits.get(*at) {
            Some(hit) => {
                self.icon = IconPick::Glyph(hit.glyph);
                self.close_glyphs();
                Outcome::Stay
            }
            None if self.images => Outcome::ChooseImage,
            None => Outcome::Stay,
        }
    }

    /// Enter or Space on the focused colour cell; Custom opens the picker (from the colour in effect) and focuses
    /// its hex field.
    fn pick_color(&mut self) {
        let custom = self.swatches.len() + 1;
        if self.swatch == 0 {
            self.color = ColorPick::None;
        } else if self.swatch < custom {
            self.color = ColorPick::Swatch(self.swatch - 1);
        } else {
            let rgb = self.tint().unwrap_or(0x7f7f7f);
            self.color = ColorPick::Custom(rgb);
            self.open_picker(rgb);
            self.focus = Stop::Hex;
        }
    }

    /// Validates and builds the request (AC-MODAL-09, AC-MODAL-22, AC-MODAL-24); `Close` when nothing changed.
    fn save(&mut self) -> Outcome {
        if self.picker.is_some() && self.focus == Stop::Hex && parse_hex(&self.hex).is_none() {
            self.hex_error = Some(BAD_HEX.to_owned());
            return Outcome::Stay;
        }
        if let Kind::Env { id, own, .. } = &self.kind {
            let change = self.env_edit(own);
            return if change == EnvEdit::default() {
                Outcome::Close
            } else {
                Outcome::SaveEnv(id.clone(), change)
            };
        }
        let name = self.name.trim().to_owned();
        if name.is_empty() {
            self.error = Some(EMPTY_NAME.to_owned());
            return Outcome::Stay;
        }
        let group = matches!(self.kind, Kind::Group { .. } | Kind::NewGroup { .. });
        if group && name.eq_ignore_ascii_case(NONE) {
            self.error = Some(RESERVED_GROUP.to_owned());
            return Outcome::Stay;
        }
        if group && self.taken.contains(&name) {
            self.error = Some(format!("{name} already exists"));
            return Outcome::Stay;
        }
        let renamed = name != self.initial_name;
        let mut params = serde_json::Map::new();
        let method = match &self.kind {
            Kind::Project { id, name: own } => {
                params.insert("id".into(), json!(id));
                if renamed {
                    let alias = if name == *own { "" } else { name.as_str() };
                    params.insert("name".into(), json!(alias));
                }
                "project.rename"
            }
            Kind::Group { project, name: own } => {
                params.insert("project".into(), json!(project));
                params.insert("group".into(), json!(own));
                if renamed {
                    params.insert("name".into(), json!(name));
                }
                "group.rename"
            }
            Kind::Worktree { id, dir } => {
                if !renamed {
                    return Outcome::Close;
                }
                let alias = if name == *dir { "" } else { name.as_str() };
                let params = json!({ "id": id, "name": alias });
                return Outcome::Save(Request {
                    method: "worktree.rename",
                    params,
                });
            }
            Kind::NewGroup { project } => {
                params.insert("project".into(), json!(project));
                params.insert("name".into(), json!(name));
                "group.create"
            }
            // Saved above.
            Kind::Env { .. } => return Outcome::Close,
        };
        let creating = matches!(self.kind, Kind::NewGroup { .. });
        if self.icon != self.initial_icon {
            params.insert("icon".into(), json!(icon_param(&self.icon)));
        }
        if self.color != self.initial_color {
            params.insert("color".into(), json!(self.color_param()));
        }
        // An edit sends its id plus what changed; a new group always goes out.
        let changed = params.len() > if group { 2 } else { 1 };
        if !creating && !changed {
            return Outcome::Close;
        }
        Outcome::Save(Request {
            method,
            params: Value::Object(params),
        })
    }

    /// What changed. No name, or the environment's own one, is no name of the user's.
    fn env_edit(&self, own: &str) -> EnvEdit {
        let name = self.name.trim();
        let clear = |text: String| {
            if text == NONE { Choice::Clear } else { Choice::Set(text) }
        };
        EnvEdit {
            name: (name != self.initial_name)
                .then(|| Some(name.to_owned()).filter(|name| !name.is_empty() && name != own)),
            icon: (self.icon != self.initial_icon).then(|| match &self.icon {
                IconPick::Folder => Choice::Clear,
                IconPick::Glyph(_) => Choice::Set(Icon::Nf(icon_param(&self.icon))),
                IconPick::Image(path) => Choice::Set(Icon::Image(EnvPath(path.clone()))),
            }),
            color: (self.color != self.initial_color).then(|| clear(self.color_param())),
            address: self
                .address
                .as_ref()
                .filter(|(before, now)| before != now)
                .map(|(_, now)| now.clone()),
        }
    }

    fn color_param(&self) -> String {
        match self.color {
            ColorPick::None => NONE.to_owned(),
            ColorPick::Swatch(at) => self.swatches.get(at).map_or(NONE, |(n, _)| n).to_owned(),
            ColorPick::Custom(rgb) => hex(rgb),
        }
    }
}

/// Whether the curated cell `name` stands for no icon of the user's.
pub fn no_icon(name: &str) -> bool {
    matches!(name, "folder" | "default")
}

/// The wire form of an icon choice: `none`, `U+XXXX` or the image path.
fn icon_param(icon: &IconPick) -> String {
    match icon {
        IconPick::Folder => NONE.to_owned(),
        IconPick::Glyph(c) => format!("U+{:04X}", u32::from(*c)),
        IconPick::Image(path) => path.clone(),
    }
}

/// The group names of `project` other than `own`.
fn siblings(project: &ProjectView, own: Option<&str>) -> Vec<String> {
    let groups = project.project.groups.iter().map(|g| &g.name);
    groups.filter(|n| Some(n.as_str()) != own).cloned().collect()
}

/// An arrow in the icon grid of `custom + 1` cells, [`ICON_COLUMNS`] wide, where the last cell (Custom…) spans two
/// columns: ← → step, ↑ ↓ move a row, clamped to the grid.
fn grid_step(at: usize, custom: usize, key: ModalKey) -> usize {
    match key {
        ModalKey::Left => at.saturating_sub(1),
        ModalKey::Right => (at + 1).min(custom),
        ModalKey::Up => at.checked_sub(ICON_COLUMNS).unwrap_or(at),
        ModalKey::Down => (at + ICON_COLUMNS).min(custom),
        _ => at,
    }
}

#[cfg(test)]
mod tests;
