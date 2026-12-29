//! Chrome icons as SVG (D28 as amended 2026-12-17): every icon the chrome draws is an SVG that GPUI's `svg()`
//! rasterizes at the window's device scale and tints with a colour token, never a text glyph.
//!
//! The assets (`assets/icons/<key>.svg`, `<key>` = the `ui-spec [icons]` key) are the outlines of the Symbols Nerd
//! Font Mono glyphs the spec names (codicons, devicons, Font Logos, Font Awesome, Material Design; licences in
//! `licenses/symbols-nerd-font/`), exported by [`glyph_svg`], so their shapes and placement are those of the
//! codepoints: the view box is the font's 2048-unit em square with the baseline at the ascent, which is where the
//! glyph sat in an `icon` px line box. The marks of most agents (`vm::tabs`, their table) are in no font, nor is today's of
//! Windows: their assets are drawings of their own. A glyph the user picks for a project or group (D31: the curated set or the
//! Custom search) is drawn the same way from the embedded font at runtime ([`glyph_path`]). The font itself stays
//! the fallback only for text programs produce (terminal cells, titles). No GPUI here: `ui::icons` serves these
//! bytes as GPUI's asset source and paints them.

use std::{borrow::Cow, fmt::Write as _};

use ttf_parser::OutlineBuilder;

use crate::font_files::{FontFile, pua_glyph};
use crate::vm::tabs::agents;

macro_rules! icons {
    (@source) => { None };
    (@source $cp:literal) => { Some($cp) };
    // The agents' marks of their table, then the rest.
    (
        agents {$(
            $(#[$doc:meta])*
            $agent:ident = $key:literal, $name:literal, skill $skill:ident, keys [$($chord:literal)*] $(, glyph $cp:literal)?;
        )*}
        $($rest:tt)*
    ) => {
        icons! { $($(#[$doc])* $agent = $key $(, $cp)?;)* $($rest)* }
    };
    ($($(#[$doc:meta])* $variant:ident = $key:literal $(, $cp:literal)?;)*) => {
        /// One chrome icon asset.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Icon {
            $($(#[$doc])* $variant,)*
        }

        impl Icon {
            /// Every asset, in `ui-spec [icons]` order.
            pub const ALL: &[Icon] = &[$(Icon::$variant,)*];

            /// The `ui-spec [icons]` key, which is also the asset's file stem.
            pub const fn key(self) -> &'static str {
                match self {
                    $(Icon::$variant => $key,)*
                }
            }

            /// The Symbols Nerd Font Mono codepoint the asset is exported from (the `[icons]` value); `None`: the asset
            /// is its own source.
            pub const fn source(self) -> Option<char> {
                match self {
                    $(Icon::$variant => icons!(@source $($cp)?),)*
                }
            }

            /// The asset path `ui::icons` serves to `svg().path()`.
            pub const fn path(self) -> &'static str {
                match self {
                    $(Icon::$variant => concat!("icons/", $key, ".svg"),)*
                }
            }

            /// The line the outline is flipped about (`y' = flip − y`, font units): the ascent, so the glyph sits
            /// where the codepoint did, except for the working arc, whose ring centre (1024, 140) goes onto the box
            /// centre so it turns in place (DECISIONS 2026-12-16, "Working spinner geometry and stillness").
            pub const fn flip(self) -> Option<f32> {
                match self {
                    Icon::Loading => Some(1164.0),
                    _ => None,
                }
            }

            /// The embedded SVG.
            pub const fn svg(self) -> &'static [u8] {
                match self {
                    $(Icon::$variant => include_bytes!(concat!("../assets/icons/", $key, ".svg")),)*
                }
            }
        }
    };
}

agents! { icons
    /// cod-claude: the usage of Claude, an Anthropic account's, whether zookeepr has the agent or not.
    ClaudeUsage = "claude", '\u{ec82}';
    /// cod-openai: the usage of Codex, which is an OpenAI account's.
    OpenAi = "openai", '\u{ec81}';
    /// cod-terminal: a shell tab.
    Shell = "shell", '\u{ea85}';
    /// The Copilot usage provider.
    Copilot = "copilot", '\u{ec1e}';
    /// Windows' mark since Windows 11, four squares; the font has the slanted one before it.
    EnvWindows = "env_windows";
    EnvUbuntu = "env_ubuntu", '\u{f31b}';
    EnvLinux = "env_linux", '\u{f17c}';
    EnvArch = "env_arch", '\u{f303}';
    /// The search (panel and rail) and the Custom icon search field.
    Search = "search", '\u{ea6d}';
    /// The panel filter field.
    Filter = "filter", '\u{eaf1}';
    /// The rail's settings button.
    Config = "config", '\u{eb51}';
    /// Hide/Show panel.
    PanelToggle = "panel_toggle", '\u{ebf3}';
    /// Opens and closes the sidebar "Files and changes".
    FilesToggle = "files_toggle", '\u{ebf4}';
    /// The tab of a file, and of the changes.
    File = "file", '\u{ea7b}';
    Diff = "diff", '\u{eae1}';
    /// Out of the next commit.
    Remove = "remove", '\u{eb3b}';
    /// Comments on the changes; the text of one is changed.
    Comment = "comment", '\u{ea6b}';
    Edit = "edit", '\u{ea73}';
    /// The old lines beside the new ones; spacing changes hidden.
    SplitView = "split_view", '\u{eb56}';
    Whitespace = "whitespace", '\u{eb7d}';
    /// The code of a file that is shown as what it is for.
    Code = "code", '\u{eac4}';
    ChevronDown = "chevron_down", '\u{eab4}';
    /// The older match of the find line.
    ChevronUp = "chevron_up", '\u{eab7}';
    ChevronRight = "chevron_right", '\u{eab6}';
    ChevronLeft = "chevron_left", '\u{eab5}';
    /// Back and forward in the strip.
    ArrowLeft = "arrow_left", '\u{ea9b}';
    ArrowRight = "arrow_right", '\u{ea9c}';
    /// Tab, toast and dialog `×`.
    Close = "close", '\u{ea76}';
    /// Tab `+`, row `+` and Create branch rows.
    Add = "add", '\u{ea60}';
    /// What the user pinned, in the Agents list.
    Pinned = "pinned", '\u{eba0}';
    /// R2's row action `⋯`.
    More = "more", '\u{ea7c}';
    Minimize = "minimize", '\u{eaba}';
    Maximize = "maximize", '\u{eab9}';
    WindowClose = "window_close", '\u{eab8}';
    /// Usage refresh and the resuming status glyph.
    Refresh = "refresh", '\u{eb37}';
    Branch = "branch", '\u{f418}';
    Image = "image", '\u{eaea}';
    /// Colour None.
    NoneColor = "none", '\u{eabd}';
    Disconnected = "disconnected", '\u{ead0}';
    /// The default project and group icon (`default_project_icon`, md-folder).
    Folder = "folder", '\u{f0256}';
    /// The working status glyph (`status.working.glyph`), turned by the spinner.
    Loading = "loading", '\u{eb19}';
    /// Done (`status.done.glyph`), a checked option, an installed skill.
    Check = "check", '\u{eab2}';
    /// A tab's command runs (`command.runs`).
    CommandRuns = "command_runs", '\u{f04b}';
    /// cod-play, an outline: plays a sound (settings).
    Play = "play", '\u{eb2c}';
    /// Everything counts as read (the Attention header).
    CheckAll = "check_all", '\u{ebb1}';
    /// Idle (`status.idle.glyph`).
    Circle = "circle", '\u{ebb5}';
    /// Error (`status.error.glyph`).
    Error = "error", '\u{ea87}';
    /// A skill with an update available.
    Update = "update", '\u{ebff}';
    /// A modified skill.
    Modified = "modified", '\u{ea73}';
}

/// The asset path of a user-picked glyph `c` (D31), which [`load`] exports from the embedded font.
pub fn glyph_path(c: char) -> String {
    format!("glyph/{:x}.svg", u32::from(c))
}

/// The bytes behind an asset path: an [`Icon`] (`icons/<key>.svg`) or a user glyph ([`glyph_path`]); `None` for
/// any other path or a codepoint the font lacks.
pub fn load(path: &str) -> Option<Cow<'static, [u8]>> {
    let path = path.strip_suffix(".svg")?;
    if let Some(key) = path.strip_prefix("icons/") {
        return Icon::ALL
            .iter()
            .find(|icon| icon.key() == key)
            .map(|icon| Cow::Borrowed(icon.svg()));
    }
    let hex = path.strip_prefix("glyph/")?;
    let c = char::from_u32(u32::from_str_radix(hex, 16).ok()?)?;
    glyph_svg(c).map(|svg| Cow::Owned(svg.into_bytes()))
}

/// The outline of Symbols Nerd Font Mono's glyph for the PUA codepoint `c` as an SVG over the font's em square,
/// flipped so the baseline sits at the ascent; `None` outside the PUA or when the font lacks `c`.
pub fn glyph_svg(c: char) -> Option<String> {
    glyph_svg_flipped(c, None)
}

/// [`glyph_svg`] flipped about `flip` instead of the ascent ([`Icon::flip`]).
pub fn glyph_svg_flipped(c: char, flip: Option<f32>) -> Option<String> {
    let face = FontFile::Icons.face()?;
    let glyph = pua_glyph(c)?;
    let em = face.units_per_em();
    let mut path = SvgPath {
        d: String::new(),
        ascent: flip.unwrap_or(f32::from(face.ascender())),
    };
    face.outline_glyph(glyph, &mut path)?;
    Some(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {em} {em}\"><path d=\"{}\"/></svg>\n",
        path.d
    ))
}

/// SVG path data in font units, y flipped about the ascent.
struct SvgPath {
    d: String,
    ascent: f32,
}

impl SvgPath {
    fn point(&mut self, x: f32, y: f32) {
        let _ = write!(self.d, "{x} {}", self.ascent - y);
    }
}

impl OutlineBuilder for SvgPath {
    fn move_to(&mut self, x: f32, y: f32) {
        self.d.push('M');
        self.point(x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.d.push('L');
        self.point(x, y);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.d.push('Q');
        self.point(x1, y1);
        self.d.push(' ');
        self.point(x, y);
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.d.push('C');
        self.point(x1, y1);
        self.d.push(' ');
        self.point(x2, y2);
        self.d.push(' ');
        self.point(x, y);
    }

    fn close(&mut self) {
        self.d.push('Z');
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo(path: &str) -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(path)
    }

    fn spec() -> toml::Table {
        let text = std::fs::read_to_string(repo("docs/ui/ui-spec.toml")).expect("read ui-spec.toml");
        toml::from_str(&text).expect("parse ui-spec.toml")
    }

    fn codepoint(value: &toml::Value) -> char {
        let hex = value.as_str().expect("hex codepoint");
        char::from_u32(u32::from_str_radix(hex, 16).expect("hex codepoint")).expect("valid codepoint")
    }

    /// Every asset is its `[icons]` codepoint's outline, byte for byte, so a changed spec value or font shows up
    /// here. `ZOOKEEPR_WRITE_ICONS=1` (`just chrome-icons`) rewrites the assets from the font instead.
    #[test]
    fn assets_are_the_spec_glyph_outlines() {
        let spec = spec();
        let icons = spec["icons"].as_table().expect("[icons]");
        let write = std::env::var_os("ZOOKEEPR_WRITE_ICONS").is_some();
        let mut stale = Vec::new();
        for icon in Icon::ALL {
            let key = icon.key();
            let Some(source) = icon.source() else {
                assert_eq!(icons[key].as_bool(), Some(false), "[icons] {key}: from no font");
                continue;
            };
            assert_eq!(icons.get(key).map(codepoint), Some(source), "[icons] {key}");
            let want = glyph_svg_flipped(source, icon.flip()).unwrap_or_else(|| panic!("{key}: no outline"));
            if write {
                let file = repo(&format!("crates/zookeepr-app/assets/{}", icon.path()));
                std::fs::write(&file, &want).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
            } else if icon.svg() != want.as_bytes() {
                stale.push(key);
            }
        }
        assert!(
            stale.is_empty(),
            "stale icon assets (run `just chrome-icons`): {stale:?}"
        );
        // The status glyphs name their assets' codepoints.
        for (state, icon) in [
            ("working", Icon::Loading),
            ("done", Icon::Check),
            ("idle", Icon::Circle),
            ("error", Icon::Error),
            ("resuming", Icon::Refresh),
        ] {
            assert_eq!(
                Some(codepoint(&spec["status"][state]["glyph"])),
                icon.source(),
                "status.{state}"
            );
        }
        let default = icons["default_project_icon"].as_str().expect("default_project_icon");
        let curated = icons["curated"].as_array().expect("icons.curated");
        let folder = curated
            .iter()
            .find(|e| e["name"].as_str() == Some(default))
            .expect("default icon");
        assert_eq!(Some(codepoint(&folder["cp"])), Icon::Folder.source());
    }

    /// The em square is the glyph's line box: one em advance, ascent + descent = one em.
    #[test]
    fn the_em_square_is_the_icon_box() {
        let m = FontFile::Icons.metrics().expect("metrics");
        assert_eq!(
            i32::from(m.ascender) - i32::from(m.descender),
            i32::from(m.units_per_em)
        );
        for (icon, source) in Icon::ALL.iter().filter_map(|icon| Some((icon, icon.source()?))) {
            assert_eq!(FontFile::Icons.advance(source), Some(m.units_per_em), "{}", icon.key());
        }
    }

    #[test]
    fn load_serves_assets_and_user_glyphs() {
        for icon in Icon::ALL {
            assert_eq!(load(icon.path()).as_deref(), Some(icon.svg()), "{}", icon.key());
        }
        // md-owl, a curated glyph, from the font.
        assert_eq!(glyph_path('\u{f03d2}'), "glyph/f03d2.svg");
        let owl = load("glyph/f03d2.svg").expect("owl");
        assert_eq!(owl.as_ref(), glyph_svg('\u{f03d2}').expect("outline").as_bytes());
        assert!(owl.starts_with(b"<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 2048 2048\"><path d=\"M"));
        assert!(owl.ends_with(b"Z\"/></svg>\n"));
        for bad in [
            "icons/nope.svg",
            "icons/claude",
            "glyph/zz.svg",
            "glyph/61.svg",
            "glyph/d800.svg",
            "claude.svg",
        ] {
            assert!(load(bad).is_none(), "{bad}");
        }
    }

    /// The flip: the outline's top is above the baseline, so its smallest y is under the ascent.
    #[test]
    fn outlines_are_flipped_about_the_ascent() {
        let mut path = SvgPath {
            d: String::new(),
            ascent: 1638.0,
        };
        path.move_to(0.0, 1638.0);
        path.line_to(2048.0, 0.5);
        path.quad_to(1.0, 2.0, 3.0, -410.0);
        path.curve_to(1.0, 2.0, 3.0, 4.0, 5.0, 6.0);
        path.close();
        assert_eq!(path.d, "M0 0L2048 1637.5Q1 1636 3 2048C1 1636 3 1634 5 1632Z");
    }
}
