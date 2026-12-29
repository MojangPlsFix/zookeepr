//! OLED theme tokens, state colours and glyphs, terminal palette (M1.U2, D27).
//!
//! Fixed values (PLAN §Theme tokens): there is no `[theme]`, icon or font override, so every token is a `const`.
//! The values equal `docs/ui/ui-spec.toml` (`[colors]`, `[colors.ansi]`, `[status]`, `[metrics]`) and
//! `docs/mockups/shared/tokens.css`; the unit tests parse the spec and compare.

use gpui::{Background, Div, Fill, Hsla, ParentElement, Pixels, Rgba, Styled, Window, div, px};
use zookeepr_proto::msg::{Display, Rgb};

use crate::icons::Icon;

/// An opaque sRGB colour, `0xRRGGBB`. Converts into the GPUI colour types the styling methods take.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Color(u32);

impl Color {
    pub const fn hex(rgb: u32) -> Color {
        Color(rgb & 0x00ff_ffff)
    }

    /// `[r, g, b]` channels.
    pub const fn rgb(self) -> [u8; 3] {
        let [_, r, g, b] = self.0.to_be_bytes();
        [r, g, b]
    }

    pub const fn to_u32(self) -> u32 {
        self.0
    }

    /// This colour at `alpha` (0.0–1.0): the scrim, the disconnected dim.
    pub fn alpha(self, alpha: f32) -> Hsla {
        Hsla {
            a: alpha,
            ..Hsla::from(self)
        }
    }
}

impl From<Color> for Rgba {
    fn from(color: Color) -> Rgba {
        gpui::rgb(color.0)
    }
}

impl From<Color> for Hsla {
    fn from(color: Color) -> Hsla {
        Rgba::from(color).into()
    }
}

impl From<Color> for Background {
    fn from(color: Color) -> Background {
        Rgba::from(color).into()
    }
}

impl From<Color> for Fill {
    fn from(color: Color) -> Fill {
        Rgba::from(color).into()
    }
}

// Chrome tokens (DESIGN-NOTES R0). The only non-status chrome colours.

/// D27 "true #000 everywhere": window, panel, rail, strip, terminal default background.
pub const BG: Color = Color::hex(0x000000);
/// 1 px hairlines between regions.
pub const LINE: Color = Color::hex(0x1c1c1c);
/// Popover, dialog and control edges.
pub const LINE_STRONG: Color = Color::hex(0x3a3a3a);
/// Row hover (R2).
pub const FILL_HOVER: Color = Color::hex(0x0f0f0f);
/// Current row and active rail button (R1, R11).
pub const FILL_SELECTED: Color = Color::hex(0x1a1a1a);
/// Text selection inside inputs.
pub const INPUT_SELECTION: Color = Color::hex(0x3a3a3a);
/// Current row, active tab, matched characters.
pub const FG_STRONG: Color = Color::hex(0xf0f0f0);
/// Text.
pub const FG: Color = Color::hex(0xd0d0d0);
/// Meaningful secondary text; the keyboard-cursor outline (R3).
pub const MUTED: Color = Color::hex(0x8a8a8a);
/// Icons and stopped states only, never text.
pub const FAINT: Color = Color::hex(0x6b6b6b);
/// The sign of a button that cannot do anything now ([`crate::ui::button::off`]), as dark as a control's edge: it is
/// exempt from the contrast minimum, which is for what can be used.
pub const DISABLED: Color = LINE_STRONG;
/// Terminal scroll indicator.
pub const SCROLL_THUMB: Color = Color::hex(0x2a2a2a);
/// The 1 px input caret (R5): `fg_strong`.
pub const CARET: Color = Color::hex(0xf0f0f0);
/// Custom colour picker ring and hue bar borders, only inside the picker.
pub const PICKER_HANDLE: Color = Color::hex(0xffffff);
/// Modal and palette scrim (D27, R14), drawn at [`SCRIM_OPACITY`].
pub const SCRIM: Color = Color::hex(0x000000);
pub const SCRIM_OPACITY: f32 = 0.60;
/// PLAN §States: frozen frames of a disconnected environment are dimmed by this much.
pub const DISCONNECTED_DIM_OPACITY: f32 = 0.60;

// Metrics that belong to the look rather than to one view (logical px at scale 1).

/// D27 "1 px hairlines"; edges snap to `round(scale)` device px (AC-TOK-07): draw them [`hairline`] wide.
pub const HAIRLINE: f32 = 1.0;
/// R12: no radius beyond 2 px.
pub const RADIUS_MAX: f32 = 2.0;
/// R3: the keyboard cursor / focus ring is a 1 px inset outline, drawn [`hairline`] wide.
pub const FOCUS_OUTLINE: f32 = 1.0;
/// R5: the caret is a 1 px bar.
pub const CARET_WIDTH: f32 = 1.0;

/// How a list row shows selection, hover and the keyboard cursor (R1-R3). Selection and hover are fills, the
/// cursor is an outline, so a row can carry the cursor together with either fill.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RowState {
    /// The current row (R1): the worktree shown in the work column, the palette's selected result.
    pub selected: bool,
    pub hovered: bool,
    /// The keyboard cursor (R3), drawn only while the list has keyboard focus.
    pub cursor: bool,
}

impl RowState {
    /// Full-bleed fill: `fill_selected` for the current row (hover adds nothing), else `fill_hover` while hovered.
    pub const fn fill(self) -> Option<Color> {
        if self.selected {
            Some(FILL_SELECTED)
        } else if self.hovered {
            Some(FILL_HOVER)
        } else {
            None
        }
    }

    /// The [`FOCUS_OUTLINE`] px inset outline colour of the keyboard cursor.
    pub const fn outline(self) -> Option<Color> {
        if self.cursor { Some(MUTED) } else { None }
    }

    /// Label colour: `fg_strong` on the current row (no weight change, R1), else `fg`.
    pub const fn label(self) -> Color {
        if self.selected { FG_STRONG } else { FG }
    }
}

/// The width of every 1 px stroke in `window` (hairlines, focus rings, control edges): `round(scale)` whole device
/// px (AC-TOK-07, `metrics.hairline_snap`).
pub fn hairline(window: &Window) -> Pixels {
    px(crate::vm::metrics::hairline(window.scale_factor()))
}

/// The sides of a box that carry a hairline ([`edge_lines`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sides {
    pub top: bool,
    pub right: bool,
    pub bottom: bool,
    pub left: bool,
}

impl Sides {
    pub const ALL: Sides = Sides {
        top: true,
        right: true,
        bottom: true,
        left: true,
    };
    pub const TOP: Sides = Sides {
        top: true,
        right: false,
        bottom: false,
        left: false,
    };
    pub const RIGHT: Sides = Sides {
        top: false,
        right: true,
        bottom: false,
        left: false,
    };
    pub const BOTTOM: Sides = Sides {
        top: false,
        right: false,
        bottom: true,
        left: false,
    };
    pub const LEFT: Sides = Sides {
        top: false,
        right: false,
        bottom: false,
        left: true,
    };
}

/// The hairlines of an in-flow box (a panel, the strip, a field, a dialog): its 1 px border on `sides` stays in the
/// layout, uncoloured, and [`edge_lines`] draws the strokes over it, so a 2 px stroke at 150 % takes no room from the
/// content and the layout is the same at every scale (AC-A11Y-10, AC-TOK-07). Call it after the box's last child: a
/// child painted after the lines would cover their inner part. Rings and lines that are overlays already (absolute
/// boxes) take [`hairline`] as their own border width instead.
pub trait Hairlines: Styled + ParentElement + Sized {
    fn hairlines(self, sides: Sides, color: Color, window: &Window) -> Self {
        let mut el = self;
        if sides.top {
            el = el.border_t(px(HAIRLINE));
        }
        if sides.right {
            el = el.border_r(px(HAIRLINE));
        }
        if sides.bottom {
            el = el.border_b(px(HAIRLINE));
        }
        if sides.left {
            el = el.border_l(px(HAIRLINE));
        }
        el.child(edge_lines(sides, color, window))
    }

    /// [`Hairlines::hairlines`] on all four sides of a box with [`RADIUS_MAX`] corners (dialogs, buttons, tooltips).
    fn hairline_frame(self, color: Color, window: &Window) -> Self {
        self.border(px(HAIRLINE))
            .child(edge_lines(Sides::ALL, color, window).rounded(px(RADIUS_MAX)))
    }
}

impl<E: Styled + ParentElement> Hairlines for E {}

/// The strokes of [`Hairlines`]: an overlay of the `relative` parent on `sides`, [`hairline`] wide from the parent's
/// outer edge inward (the parent's 1 px border on those sides is outside its padding box, where an absolute child
/// starts).
pub fn edge_lines(sides: Sides, color: Color, window: &Window) -> Div {
    let width = hairline(window);
    let inset = |on: bool| if on { px(-HAIRLINE) } else { px(0.0) };
    let stroke = |on: bool| if on { width } else { px(0.0) };
    div()
        .absolute()
        .top(inset(sides.top))
        .right(inset(sides.right))
        .bottom(inset(sides.bottom))
        .left(inset(sides.left))
        .border_t(stroke(sides.top))
        .border_r(stroke(sides.right))
        .border_b(stroke(sides.bottom))
        .border_l(stroke(sides.left))
        .border_color(color)
}

/// A vertical hairline along the right edge of its `relative` parent, [`hairline`] wide: a 1 px layout slot keeps
/// its place, and the line covers whole device px whatever the slot's fractional position.
pub fn right_hairline(window: &Window) -> Div {
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .right_0()
        .w(hairline(window))
        .bg(LINE)
}

/// Dims what is under it, its (`relative`) parent, to base × (1 − `colors.disconnected_dim_opacity`). Only for what is of the
/// past, never over something that can be used (AC-STATE-36).
pub fn dim() -> Div {
    div().absolute().inset_0().bg(BG.alpha(DISCONNECTED_DIM_OPACITY))
}

/// The R3 keyboard ring of a focused icon button, tab or row: a [`FOCUS_OUTLINE`] px inset `muted` outline over
/// its (`relative`) parent, the one focus treatment (AC-A11Y-04, AC-A11Y-05).
pub fn focus_ring(window: &Window) -> Div {
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .border(hairline(window))
        .border_color(MUTED)
}

// State colours and glyphs (D27 "Signal" palette, R10).

/// What a status draws in its 14 px box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusGlyph {
    /// An icon asset (`status.<state>.glyph` is its source codepoint).
    Icon(Icon),
    /// Text in the UI font at [`BLOCKED_TEXT_SIZE`] / [`BLOCKED_TEXT_WEIGHT`] (blocked's "!").
    Text(&'static str),
}

/// Colour, glyph and animation of one agent state. A worktree with no agent draws no glyph at all (D27).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StateStyle {
    pub color: Color,
    pub glyph: StatusGlyph,
    /// Only `working` animates: 8 steps per second while visible, static under reduced motion (D27).
    pub animated: bool,
}

/// Codicon `loading`, a smoothly spinning arc.
pub const WORKING: StateStyle = StateStyle {
    color: Color::hex(0x55c7ff),
    glyph: StatusGlyph::Icon(Icon::Loading),
    animated: true,
};
/// Geist "!" at regular weight (R10).
pub const BLOCKED: StateStyle = StateStyle {
    color: Color::hex(0xffc044),
    glyph: StatusGlyph::Text("!"),
    animated: false,
};
/// Codicon `check`.
pub const DONE: StateStyle = StateStyle {
    color: Color::hex(0x65de9a),
    glyph: StatusGlyph::Icon(Icon::Check),
    animated: false,
};
/// The thin circle U+EBB5 (D27).
pub const IDLE: StateStyle = StateStyle {
    color: Color::hex(0xa4a4a4),
    glyph: StatusGlyph::Icon(Icon::Circle),
    animated: false,
};
/// Codicon `error`.
pub const ERROR: StateStyle = StateStyle {
    color: Color::hex(0xff727c),
    glyph: StatusGlyph::Icon(Icon::Error),
    animated: false,
};
/// Codicon `refresh`, static (PLAN §Theme tokens).
pub const RESUMING: StateStyle = StateStyle {
    color: Color::hex(0xc89aff),
    glyph: StatusGlyph::Icon(Icon::Refresh),
    animated: false,
};

/// R10: one status glyph in a 14 px box.
pub const STATUS_GLYPH_BOX: f32 = 14.0;
/// The tree/agents lead slot that holds the glyph.
pub const STATUS_LEAD_SLOT: f32 = 16.0;
pub const BLOCKED_TEXT_SIZE: f32 = 14.0;
/// R10: the same weight as the codicons.
pub const BLOCKED_TEXT_WEIGHT: u16 = 400;

// Project and group icons (D31, R8).

/// The eight muted swatches a project or group colour names (`[swatches]`, picker order), `0xRRGGBB`. A colour
/// tints only a glyph icon.
pub const SWATCHES: [(&str, u32); 8] = [
    ("clay", 0xbe8874),
    ("sand", 0xb69d7c),
    ("olive", 0x9fa578),
    ("sage", 0x84a484),
    ("teal", 0x76a7a7),
    ("slate", 0x8696bb),
    ("iris", 0x9992bf),
    ("rose", 0xb889a1),
];

/// The curated icon set (`[icons] curated`, grid order: 30 animals, then general glyphs), Symbols Nerd Font
/// Material Design glyphs by their name without the `md-` prefix.
pub const CURATED_ICONS: [(&str, char); 48] = CURATED;

/// The glyph that says "no icon" for a project or group.
const FOLDER: char = '\u{f0256}';

/// The same for an environment, a tab or a worktree: how it looks by itself (`default`) first, and no folder.
pub const ICONS_WITH_DEFAULT: [(&str, char); 48] = {
    let mut icons = [("default", '\0'); 48];
    let (mut from, mut to) = (0, 1);
    while from < CURATED.len() {
        if CURATED[from].1 != FOLDER {
            icons[to] = CURATED[from];
            to += 1;
        }
        from += 1;
    }
    icons
};

const CURATED: [(&str, char); 48] = [
    ("owl", '\u{f03d2}'),
    ("horse", '\u{f15bf}'),
    ("cat", '\u{f011b}'),
    ("dog", '\u{f0a43}'),
    ("penguin", '\u{f0ec0}'),
    ("turtle", '\u{f0cd7}'),
    ("rabbit", '\u{f0907}'),
    ("elephant", '\u{f07c6}'),
    ("snake", '\u{f150e}'),
    ("bee", '\u{f0fa1}'),
    ("butterfly", '\u{f1589}'),
    ("duck", '\u{f01e5}'),
    ("fish", '\u{f023a}'),
    ("jellyfish", '\u{f0f01}'),
    ("kangaroo", '\u{f1558}'),
    ("spider", '\u{f11ea}'),
    ("bird", '\u{f15c6}'),
    ("unicorn", '\u{f15c2}'),
    ("koala", '\u{f173f}'),
    ("panda", '\u{f03da}'),
    ("pig", '\u{f0401}'),
    ("cow", '\u{f019a}'),
    ("sheep", '\u{f0cc6}'),
    ("dolphin", '\u{f18b4}'),
    ("shark", '\u{f18ba}'),
    ("bat", '\u{f0b5f}'),
    ("ladybug", '\u{f082d}'),
    ("snail", '\u{f1677}'),
    ("rodent", '\u{f1327}'),
    ("seal", '\u{f047a}'),
    ("folder", '\u{f0256}'),
    ("code", '\u{f0169}'),
    ("flask", '\u{f0096}'),
    ("globe", '\u{f01e7}'),
    ("terminal", '\u{f018d}'),
    ("rocket", '\u{f14df}'),
    ("package", '\u{f03d7}'),
    ("book", '\u{f14f7}'),
    ("database", '\u{f1632}'),
    ("server", '\u{f048b}'),
    ("cloud", '\u{f0163}'),
    ("home", '\u{f06a1}'),
    ("heart", '\u{f02d5}'),
    ("star", '\u{f04d2}'),
    ("lightbulb", '\u{f0336}'),
    ("key", '\u{f030b}'),
    ("palette", '\u{f0e0c}'),
    ("briefcase", '\u{f0814}'),
];

/// A terminal colour scheme: ANSI 0-15, default foreground/background and the block cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalPalette {
    pub name: &'static str,
    /// Colours 0-7 then the bright 8-15; 16-255 are the standard xterm cube and grey ramp.
    pub ansi: [Color; 16],
    pub fg: Color,
    pub bg: Color,
    pub cursor: Color,
    /// Text under the block cursor.
    pub cursor_text: Color,
}

/// "zookeepr-oled" (PLAN §Theme tokens; research/ui-stack.md §5): One Dark lifted for pure black. Colour 0 is
/// not `#000`, so black-on-default text stays visible. 0-8 and the defaults follow `ui-spec [colors.ansi]`
/// (white `#d0d0d0` per tokens.css); 9-15 come from the research table.
pub const ZOOKEEPR_OLED: TerminalPalette = TerminalPalette {
    name: "zookeepr-oled",
    ansi: [
        Color::hex(0x1e1e1e), // black
        Color::hex(0xe06c75), // red
        Color::hex(0x98c379), // green
        Color::hex(0xe5c07b), // yellow
        Color::hex(0x61afef), // blue
        Color::hex(0xc678dd), // magenta
        Color::hex(0x56b6c2), // cyan
        Color::hex(0xd0d0d0), // white
        Color::hex(0x6b6b6b), // bright black
        Color::hex(0xff8b8b), // bright red
        Color::hex(0xb5e08f), // bright green
        Color::hex(0xf5d59a), // bright yellow
        Color::hex(0x8cc4ff), // bright blue
        Color::hex(0xdda0f0), // bright magenta
        Color::hex(0x7fd3dc), // bright cyan
        Color::hex(0xf0f0f0), // bright white
    ],
    fg: FG,
    bg: BG,
    cursor: FG,
    cursor_text: BG,
};

/// The colours, cell and grid the app paints with (`display.set`), for query replies while no app is attached.
pub fn display(cell: (u16, u16), grid: (u16, u16)) -> Display {
    let rgb = |c: Color| Rgb(c.rgb());
    Display {
        fg: rgb(ZOOKEEPR_OLED.fg),
        bg: rgb(ZOOKEEPR_OLED.bg),
        cursor: rgb(ZOOKEEPR_OLED.cursor),
        palette: ZOOKEEPR_OLED.ansi.iter().map(|&c| rgb(c)).collect(),
        cell: [cell.0, cell.1],
        grid: [grid.0, grid.1],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> toml::Table {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
        let text = std::fs::read_to_string(&path).expect("read ui-spec.toml");
        toml::from_str(&text).expect("parse ui-spec.toml")
    }

    fn table<'a>(t: &'a toml::Table, path: &str) -> &'a toml::Table {
        path.split('.')
            .try_fold(t, |t, key| t.get(key)?.as_table())
            .unwrap_or_else(|| panic!("ui-spec has no [{path}]"))
    }

    fn hex(value: &toml::Value) -> Option<Color> {
        let s = value.as_str()?.strip_prefix('#')?;
        (s.len() == 6).then(|| u32::from_str_radix(s, 16).ok().map(Color::hex))?
    }

    fn float(t: &toml::Table, key: &str) -> f32 {
        match &t[key] {
            toml::Value::Float(f) => *f as f32,
            toml::Value::Integer(i) => *i as f32,
            other => panic!("{key}: {other:?}"),
        }
    }

    /// Every `#rrggbb` key of `table` mapped to its theme value, and no key left out.
    fn assert_colors(spec_table: &toml::Table, ours: &[(&str, Color)], what: &str) {
        let mut theirs: Vec<(&str, Color)> = spec_table
            .iter()
            .filter_map(|(k, v)| Some((k.as_str(), hex(v)?)))
            .collect();
        theirs.sort_by_key(|(k, _)| *k);
        let mut ours_sorted = ours.to_vec();
        ours_sorted.sort_by_key(|(k, _)| *k);
        assert_eq!(ours_sorted, theirs, "{what}: theme tokens differ from ui-spec");
    }

    #[test]
    fn chrome_tokens_equal_ui_spec() {
        let spec = spec();
        let colors = table(&spec, "colors");
        assert_colors(
            colors,
            &[
                ("bg", BG),
                ("line", LINE),
                ("line_strong", LINE_STRONG),
                ("fill_hover", FILL_HOVER),
                ("fill_selected", FILL_SELECTED),
                ("input_selection", INPUT_SELECTION),
                ("fg_strong", FG_STRONG),
                ("fg", FG),
                ("muted", MUTED),
                ("faint", FAINT),
                ("disabled", DISABLED),
                ("scroll_thumb", SCROLL_THUMB),
                ("caret", CARET),
                ("picker_handle", PICKER_HANDLE),
                ("scrim", SCRIM),
            ],
            "[colors]",
        );
        assert_eq!(BG.rgb(), [0, 0, 0], "D27 true #000");
        assert_eq!(float(colors, "scrim_opacity"), SCRIM_OPACITY);
        assert_eq!(float(colors, "disconnected_dim_opacity"), DISCONNECTED_DIM_OPACITY);
        let metrics = table(&spec, "metrics");
        assert_eq!(float(metrics, "hairline"), HAIRLINE);
        assert_eq!(float(metrics, "radius_max"), RADIUS_MAX);
        assert_eq!(float(metrics, "focus_outline"), FOCUS_OUTLINE);
        assert_eq!(float(metrics, "caret_width"), CARET_WIDTH);
    }

    #[test]
    fn icon_tokens_equal_ui_spec() {
        let spec = spec();
        let swatches = table(&spec, "swatches");
        let order: Vec<&str> = swatches["order"]
            .as_array()
            .expect("swatches.order")
            .iter()
            .filter_map(toml::Value::as_str)
            .collect();
        let ours: Vec<&str> = SWATCHES.iter().map(|(n, _)| *n).collect();
        assert_eq!(ours, order);
        for (name, rgb) in SWATCHES {
            assert_eq!(hex(&swatches[name]), Some(Color::hex(rgb)), "{name}");
        }
        let icons = table(&spec, "icons");
        let cp = |v: &toml::Value| {
            let hex = v.as_str().expect("codepoint");
            char::from_u32(u32::from_str_radix(hex, 16).expect("hex")).expect("char")
        };
        let curated: Vec<(&str, char)> = icons["curated"]
            .as_array()
            .expect("icons.curated")
            .iter()
            .map(|e| (e["name"].as_str().expect("name"), cp(&e["cp"])))
            .collect();
        assert_eq!(CURATED_ICONS.to_vec(), curated);
    }

    #[test]
    fn chrome_tokens_avoid_the_forbidden_colours() {
        let spec = spec();
        let forbidden: Vec<Color> = table(&spec, "colors")["forbidden"]
            .as_array()
            .expect("colors.forbidden")
            .iter()
            .map(|v| hex(v).expect("forbidden hex"))
            .collect();
        let chrome = [
            BG,
            LINE,
            LINE_STRONG,
            FILL_HOVER,
            FILL_SELECTED,
            INPUT_SELECTION,
            FG_STRONG,
            FG,
            MUTED,
            FAINT,
            SCROLL_THUMB,
            CARET,
            PICKER_HANDLE,
            SCRIM,
        ];
        let states = [WORKING, BLOCKED, DONE, IDLE, ERROR, RESUMING].map(|s| s.color);
        for color in chrome.iter().chain(&states) {
            assert!(!forbidden.contains(color), "{color:?} is forbidden in chrome");
        }
    }

    #[test]
    fn hover_cursor_split_follows_r1_to_r3() {
        let row = |selected, hovered, cursor| RowState {
            selected,
            hovered,
            cursor,
        };
        assert_eq!(row(false, false, false).fill(), None);
        assert_eq!(row(false, true, false).fill(), Some(FILL_HOVER));
        assert_eq!(row(true, false, false).fill(), Some(FILL_SELECTED));
        assert_eq!(row(true, true, false).fill(), Some(FILL_SELECTED));
        // The cursor is an outline only: it never changes the fill, and it shows with or without one.
        assert_eq!(row(false, false, true).fill(), None);
        assert_eq!(row(true, false, true).fill(), Some(FILL_SELECTED));
        assert_eq!(row(false, false, true).outline(), Some(MUTED));
        assert_eq!(row(true, true, true).outline(), Some(MUTED));
        assert_eq!(row(true, true, false).outline(), None);
        assert_eq!(row(true, false, false).label(), FG_STRONG);
        assert_eq!(row(false, true, true).label(), FG);
        assert_ne!(FILL_HOVER, FILL_SELECTED);
    }

    fn luminance(c: Color) -> f64 {
        let lin = |v: u8| {
            let s = f64::from(v) / 255.0;
            if s <= 0.04045 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        };
        let [r, g, b] = c.rgb();
        0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
    }

    #[test]
    fn state_colours_and_glyphs_equal_ui_spec() {
        let spec = spec();
        let status = table(&spec, "status");
        let min_contrast = f64::from(float(status, "min_contrast_on_bg"));
        let states = [
            ("working", WORKING),
            ("blocked", BLOCKED),
            ("done", DONE),
            ("idle", IDLE),
            ("error", ERROR),
            ("resuming", RESUMING),
        ];
        let mut names: Vec<&str> = status
            .iter()
            .filter(|(_, v)| v.is_table())
            .map(|(k, _)| k.as_str())
            .collect();
        names.sort_unstable();
        let mut ours: Vec<&str> = states.iter().map(|(k, _)| *k).collect();
        ours.sort_unstable();
        assert_eq!(ours, names, "one style per [status.*] table");
        for (name, style) in states {
            let s = table(status, name);
            assert_eq!(hex(&s["color"]), Some(style.color), "{name} color");
            match (style.glyph, s.get("glyph"), s.get("text")) {
                (StatusGlyph::Icon(icon), Some(cp), None) => {
                    let cp = u32::from_str_radix(cp.as_str().expect("glyph"), 16).expect("hex");
                    assert_eq!(icon.source().map(u32::from), Some(cp), "{name} glyph");
                }
                (StatusGlyph::Text(ours), None, Some(text)) => assert_eq!(Some(ours), text.as_str(), "{name} text"),
                other => panic!("{name}: glyph/text {other:?}"),
            }
            let animated = s.get("animated").and_then(toml::Value::as_bool).unwrap_or(false);
            assert_eq!(style.animated, animated, "{name} animated");
            let contrast = (luminance(style.color) + 0.05) / (luminance(BG) + 0.05);
            assert!(contrast >= min_contrast, "{name}: {contrast:.2}:1 < {min_contrast}");
        }
        assert_eq!(IDLE.glyph, StatusGlyph::Icon(Icon::Circle), "D27 thin circle");
        assert_eq!(Icon::Circle.source(), Some('\u{EBB5}'), "D27 thin circle");
        let blocked = table(status, "blocked");
        assert_eq!(float(blocked, "size"), BLOCKED_TEXT_SIZE);
        assert_eq!(float(blocked, "weight"), f32::from(BLOCKED_TEXT_WEIGHT));
        assert_eq!(blocked["font"].as_str(), Some("ui"));
        assert_eq!(float(status, "glyph_box"), STATUS_GLYPH_BOX);
        assert_eq!(float(status, "lead_slot"), STATUS_LEAD_SLOT);
        // D27 as amended 2026-12-17: the spinner (the only animated status) and the slides (closing too).
        let motion = table(&spec, "motion");
        let animations: Vec<&str> = motion["animations"]
            .as_array()
            .map(|a| a.iter().filter_map(toml::Value::as_str).collect())
            .unwrap_or_default();
        assert_eq!(
            animations,
            [
                "working_spinner",
                "panel_slide",
                "open_slide",
                "close_slide",
                "wheel_glide"
            ]
        );
        use crate::vm::motion::{CLOSE_SLIDE_MS, FRAME_MS, OPEN_SLIDE_MS, OPEN_SLIDE_PX, PANEL_SLIDE_MS};
        let max_fps = motion["max_fps"].as_integer().map(|fps| 1000 / fps as u64);
        assert_eq!(max_fps, Some(FRAME_MS), "a slide frame at motion.max_fps");
        assert_eq!(motion["panel_slide_ms"].as_integer(), Some(PANEL_SLIDE_MS as i64));
        assert_eq!(motion["open_slide_ms"].as_integer(), Some(OPEN_SLIDE_MS as i64));
        assert_eq!(motion["close_slide_ms"].as_integer(), Some(CLOSE_SLIDE_MS as i64));
        assert_eq!(float(motion, "open_slide_px"), OPEN_SLIDE_PX);
        assert_eq!(
            motion["transition_ms"].as_integer(),
            Some(0),
            "hover and state changes stay instant"
        );
    }

    /// AC-TERM-02 values: colour 0, bright black and the defaults equal `colors.ansi`.
    #[test]
    fn terminal_palette_equals_ui_spec() {
        let spec = spec();
        let p = ZOOKEEPR_OLED;
        let named = [
            "black",
            "red",
            "green",
            "yellow",
            "blue",
            "magenta",
            "cyan",
            "white",
            "bright_black",
        ];
        let mut ours: Vec<(&str, Color)> = named.iter().zip(p.ansi).map(|(k, c)| (*k, c)).collect();
        ours.extend([("default_fg", p.fg), ("default_bg", p.bg)]);
        assert_colors(table(&spec, "colors.ansi"), &ours, "[colors.ansi]");
        assert_eq!(p.name, "zookeepr-oled");
        assert_ne!(p.ansi[0], BG, "colour 0 is not #000");
        assert_eq!((p.cursor, p.cursor_text), (FG, BG));
        // Bright 9-15 are distinct from their normal colours and from each other.
        for i in 1..8 {
            assert_ne!(p.ansi[i], p.ansi[i + 8], "colour {i}");
        }
        let mut all = p.ansi.to_vec();
        all.sort_by_key(|c| c.to_u32());
        all.dedup();
        assert_eq!(all.len(), 16);
    }

    #[test]
    fn color_converts_exactly() {
        let c = Color::hex(0xff55_c7ff);
        assert_eq!(c.rgb(), [0x55, 0xc7, 0xff], "alpha byte dropped");
        let rgba = Rgba::from(c);
        let back = [rgba.r, rgba.g, rgba.b].map(|v| (v * 255.0).round() as u8);
        assert_eq!(back, c.rgb());
        assert_eq!(rgba.a, 1.0);
        assert_eq!(SCRIM.alpha(SCRIM_OPACITY).a, SCRIM_OPACITY);
        assert_eq!(Hsla::from(BG).l, 0.0);
    }
}
