//! The Edit modal (M2.U5; D31, R6, `layout-c3.html` c3-edit-*, c3-rename): edit the name, icon and colour of a project,
//! group, worktree or tab, or create a group, then send P8's `project.rename`, `group.rename`, `worktree.rename`,
//! `terminal.update` or `group.create`.
//!
//! [`Edit`] holds what the modal shows and decides every key: the focus stop (name → icon grid → colour row →
//! [hex] → Cancel → primary, wrapping; AC-MODAL-11), the grid and colour cursors (arrows move, Enter or Space picks),
//! the Custom icon view (full-set glyph search, [`search`]), the custom colour picker ([`Hsv`], linked to the hex
//! field) and validation on save (AC-MODAL-22, AC-MODAL-24). The view feeds it the three text fields' contents and
//! performs the [`Outcome`]. A glyph icon is sent as its `U+XXXX` codepoint, so the tree draws exactly the chosen
//! glyph whatever its name; the curated folder means "no icon" (R8's default), and where a thing has another look by itself
//! ([`Own`]), a first cell of its own does.

use std::ops::Range;

use serde::Serialize;
use serde_json::Value;
use zookeepr_proto::model::{Icon, ProjectView, Worktree};
use zookeepr_proto::msg::TerminalInfo;

use crate::vm::close::Subject;
use crate::vm::config::Program;
use crate::vm::env_look::{EnvEdit, Look};
use crate::vm::rail::EnvIcon;
use crate::vm::settings::sheet::steps::Write;
use crate::vm::tabs::sanitize_title;
use crate::vm::tree::{IconDraw, icon_draw, tint};
use crate::vm::variables::Spot;

mod colour;
mod glyphs;
mod own;
mod save;

pub use colour::{Hsv, hex, parse_hex};
pub use glyphs::{GLYPHS, GlyphTable, Hit, glyph, search};
pub use own::{ADD_PROGRAM, ADD_VARIABLE, EDIT_PROGRAM, EDIT_VARIABLE, ProgramSave, Second};

/// `copy.*` of the modal.
pub const EDIT_PROJECT: &str = "Edit project";
pub const EDIT_GROUP: &str = "Edit group";
pub const EDIT_ENVIRONMENT: &str = "Edit environment";
pub const EDIT_WORKTREE: &str = "Edit worktree";
pub const EDIT_TAB: &str = "Edit tab";
pub const SAVE: &str = "Save";
pub const ADD: &str = "Add";
pub const CREATE_GROUP: &str = "Create group";
/// Accepted defaults (DECISIONS 2026-12-16, delegated UX copy): the empty-name line (AC-MODAL-24), the reserved group
/// name, an invalid hex.
pub const EMPTY_NAME: &str = "Type a name.";
pub const RESERVED_GROUP: &str = "None is reserved for no group.";
pub const BAD_HEX: &str = "Use six hex digits, like #7fb4ca.";
/// Accepted default (DECISIONS 2026-12-16): the chooser returned a file that is no PNG or SVG (GPUI 0.3's chooser
/// cannot filter, AC-MODAL-16).
pub const NOT_IMAGE: &str = "Choose a PNG or SVG file";

/// `metrics.modal.icon_columns`.
pub const ICON_COLUMNS: usize = 10;
/// Glyph result rows shown at once (c3-edit-custom-icon draws five hits).
pub const GLYPH_ROWS: usize = 6;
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
    /// `icon` is its program's.
    Tab {
        id: String,
        icon: crate::icons::Icon,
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
    /// A variable of the place `spot`: the one called `of`, or a new one. `far`: it is of a wider place, and only read.
    Variable {
        spot: Spot,
        of: Option<String>,
        far: bool,
    },
    /// One of the user's own programs, or a new one.
    Program(Option<Program>),
}

/// How a thing that is no folder looks without an icon of the user's: the first cell of its grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Own {
    Env(EnvIcon),
    /// A tab's program or agent.
    Program(crate::icons::Icon),
    /// A worktree has no icon then.
    Nothing,
}

/// The line under the name (AC-MODAL-04, AC-MODAL-20).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Info {
    /// A project's root or the folder a tab is in, `~`-shortened, in mono.
    Path(String),
    /// A worktree's branch, after `icons.branch`.
    Branch(String),
    /// What an environment is, whatever it is called.
    Text(String),
}

/// The icon in effect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IconPick {
    /// No icon: the default folder (R8), or what [`Edit::own_icon`] says.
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
    /// The text below the name ([`Second`]).
    Second,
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
    /// The primary button, from wherever the focus is.
    Save,
}

/// A daemon request.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub method: &'static str,
    pub params: Value,
}

impl Request {
    pub fn new(method: &'static str, params: &impl Serialize) -> Request {
        let params = serde_json::to_value(params).unwrap_or(Value::Null);
        Request { method, params }
    }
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
    /// This is to be written; the modal closes once it is.
    Write(Write),
    SaveProgram(ProgramSave),
    /// Open the platform file chooser for a PNG or SVG (AC-MODAL-16).
    ChooseImage,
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
    second: Option<Second>,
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
    /// Whether it has the Icon and Colour rows.
    styled: bool,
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
    #[allow(clippy::too_many_arguments, reason = "one constructor for every kind")]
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
            second: None,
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
            styled: true,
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

    /// The same without `Choose image…`: a server cannot read this computer's images, and an
    /// older core cannot show its own.
    pub fn without_images(mut self) -> Edit {
        self.images = false;
        self
    }

    /// Whether `Choose image…` is offered.
    pub fn images(&self) -> bool {
        self.images
    }

    /// The name alone, for a core that keeps no icon and colour of it.
    pub fn without_style(mut self) -> Edit {
        self.styled = false;
        self
    }

    /// Edit worktree: its shown name, selected (AC-MODAL-20), icon and colour; the branch on the info line.
    pub fn worktree(
        worktree: &Worktree,
        curated: &'static [(&'static str, char)],
        swatches: &'static [(&'static str, u32)],
    ) -> Edit {
        let path = worktree.path.as_str().trim_end_matches(['/', '\\']);
        let dir = path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned();
        let kind = Kind::Worktree {
            id: worktree.id.as_str().to_owned(),
            dir,
        };
        let head = worktree.branch.clone().or_else(|| worktree.detached.clone());
        let info = head.map(Info::Branch);
        let (name, style) = (worktree.display_name(), &worktree.style);
        let (icon, color) = (style.icon.as_ref(), style.color.as_deref());
        Edit::new(kind, EDIT_WORKTREE.into(), name, info, icon, color, curated, swatches)
    }

    /// Edit tab: its shown title, selected, icon and colour; `icon` is its program's, `folder` the one it is in, as shown.
    pub fn terminal(
        tab: &TerminalInfo,
        icon: crate::icons::Icon,
        folder: String,
        curated: &'static [(&'static str, char)],
        swatches: &'static [(&'static str, u32)],
    ) -> Edit {
        let id = tab.id.as_str().to_owned();
        let (kind, info) = (Kind::Tab { id, icon }, Some(Info::Path(folder)));
        let (title, style) = (sanitize_title(&tab.title), &tab.style);
        let (icon, color) = (style.icon.as_ref(), style.color.as_deref());
        Edit::new(kind, EDIT_TAB.into(), &title, info, icon, color, curated, swatches)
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
        edit.set_look_icon(look);
        edit.address = address.map(|address| (address.to_owned(), address.to_owned()));
        edit
    }

    /// The icon that `config.toml` has for it.
    fn set_look_icon(&mut self, look: &Look) {
        self.icon = match look.draw(self.swatches).icon {
            Some(IconDraw::Glyph(c)) => IconPick::Glyph(c),
            Some(IconDraw::Image(path)) => IconPick::Image(path),
            None => IconPick::Folder,
        };
        self.initial_icon = self.icon.clone();
    }

    pub fn kind(&self) -> &Kind {
        &self.kind
    }

    /// What it changes: once that is gone there is nothing to save it for.
    pub fn subject(&self) -> Subject<'_> {
        match &self.kind {
            Kind::Project { id, .. } => Subject::Project(id),
            Kind::Group { project, .. } | Kind::NewGroup { project } => Subject::Project(project),
            Kind::Worktree { id, .. } => Subject::Worktree(id),
            Kind::Tab { id, .. } => Subject::Tab(id),
            Kind::Env { .. } | Kind::Variable { .. } | Kind::Program(_) => Subject::App,
        }
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    /// The primary button.
    pub fn primary(&self) -> &'static str {
        match self.kind {
            Kind::NewGroup { .. } => CREATE_GROUP,
            _ => self.own_primary().unwrap_or(SAVE),
        }
    }

    /// The name as it is typed so far.
    pub fn name(&self) -> &str {
        &self.name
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

    /// What it has without an icon of the user's; `None` for the folder of a project or group.
    pub fn own_icon(&self) -> Option<Own> {
        match self.kind {
            Kind::Env { icon, .. } => Some(Own::Env(icon)),
            Kind::Tab { icon, .. } => Some(Own::Program(icon)),
            Kind::Worktree { .. } | Kind::Variable { .. } => Some(Own::Nothing),
            Kind::Program(_) => Some(Own::Program(crate::icons::Icon::Shell)),
            Kind::Project { .. } | Kind::Group { .. } | Kind::NewGroup { .. } => None,
        }
    }

    /// Whether an icon stands before the name: not where there is none to show.
    pub fn shows_icon(&self) -> bool {
        self.styled && !(self.icon == IconPick::Folder && self.own_icon() == Some(Own::Nothing))
    }

    /// The icons of the grid.
    pub fn curated(&self) -> &'static [(&'static str, char)] {
        self.curated
    }

    /// Whether the field opens with its text selected (AC-MODAL-20, AC-TABS-23).
    pub fn selects_name(&self) -> bool {
        matches!(self.kind, Kind::Worktree { .. } | Kind::Tab { .. })
    }

    pub fn info(&self) -> Option<&Info> {
        self.info.as_ref()
    }

    /// Whether it has the icon and colour rows (D31).
    pub fn styled(&self) -> bool {
        self.styled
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

    /// The file that is chosen as the icon.
    pub fn picture(&self) -> Option<&str> {
        match &self.icon {
            IconPick::Image(path) => Some(path),
            _ => None,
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
        if !self.is_far() {
            stops.push(Stop::Name);
        }
        if self.second.as_ref().is_some_and(|second| !second.fixed) {
            stops.push(Stop::Second);
        }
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
            ModalKey::Save => return self.save(),
            ModalKey::Next => self.tab(true),
            ModalKey::Prev => self.tab(false),
            _ => return self.key_in(key),
        }
        Outcome::Stay
    }

    fn key_in(&mut self, key: ModalKey) -> Outcome {
        let activate = matches!(key, ModalKey::Enter | ModalKey::Space);
        match self.focus {
            Stop::Name if key == ModalKey::Enter && self.goes_on() => {
                self.focus = Stop::Second;
                Outcome::Stay
            }
            Stop::Address | Stop::Name | Stop::Second | Stop::Hex if key == ModalKey::Enter => self.save(),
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
}

/// Whether the curated cell `name` stands for no icon of the user's.
pub fn no_icon(name: &str) -> bool {
    matches!(name, "folder" | "default")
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
