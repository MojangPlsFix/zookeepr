//! Tray and close-to-tray decisions (M1.U23, D12; PLAN §Tray and login lifecycle).
//!
//! Decisions only; `ui/tray.rs` performs them and `tray_sys/` talks to the platform tray:
//!
//! - [`MENU`] is the tray menu model: Open (the default item), a separator, Quit, Quit and stop all terminals
//!   (AC-TRAY-02). [`menu_id`] / [`command_for`] map its items to the ids the platform menu carries.
//! - [`Lifecycle`] is the app's window/tray state machine (AC-CORE-40): closing the window with a tray host keeps
//!   the app as a tray client on the same connections; Open recreates the window; Quit exits without stopping a
//!   core; Quit and stop all terminals confirms in the window, then stops every core ([`crate::vm::close`]); with
//!   no tray host, closing the window quits (AC-TRAY-04).
//! - [`ICON_16`] is the Huddle tray mark rasterized from its hand-drawn 16 px SVG (AC-TRAY-05), in the white or
//!   black variant ([`variant_for`], AC-TRAY-10). A dev build's ([`DevMark`]) is the same mark cut out of a solid
//!   tile ([`icon_grid`]).

use crate::vm::close::{TrayCommand, TrayHost, TrayStep, on_tray, on_window_close};
use crate::vm::dev_mark::DevMark;

/// `copy.tray_open`.
pub const OPEN: &str = "Open zookeepr";
/// `copy.tray_quit`.
pub const QUIT: &str = "Quit";
/// `copy.tray_quit_stop`.
pub const QUIT_STOP: &str = "Quit and stop all terminals";
/// The tray tooltip and SNI title (`copy.window_title`).
pub const TITLE: &str = "zookeepr";

/// One row of the tray menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuItem {
    Command {
        command: TrayCommand,
        label: &'static str,
        /// The default item (bold; what a left click does).
        default: bool,
    },
    Separator,
}

/// The tray menu, top to bottom (AC-TRAY-02).
pub const MENU: [MenuItem; 4] = [
    MenuItem::Command {
        command: TrayCommand::Open,
        label: OPEN,
        default: true,
    },
    MenuItem::Separator,
    MenuItem::Command {
        command: TrayCommand::Quit,
        label: QUIT,
        default: false,
    },
    MenuItem::Command {
        command: TrayCommand::QuitAndStop,
        label: QUIT_STOP,
        default: false,
    },
];

/// The platform menu id of row `index` of [`MENU`]: 1-based, 0 being the menu root in `com.canonical.dbusmenu`.
pub fn menu_id(index: usize) -> i32 {
    i32::try_from(index).map_or(i32::MAX, |i| i.saturating_add(1))
}

/// The command a clicked platform menu id stands for; `None` for the root, the separator or an unknown id.
pub fn command_for(id: i32) -> Option<TrayCommand> {
    let index = usize::try_from(id.checked_sub(1)?).ok()?;
    match MENU.get(index)? {
        MenuItem::Command { command, .. } => Some(*command),
        MenuItem::Separator => None,
    }
}

/// What the app does next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Create the main window on the existing connections (no new `events.subscribe`).
    OpenWindow,
    /// The window exists: raise and focus it.
    RaiseWindow,
    /// The window is gone: drop its views and mirrors, keep every connection, send
    /// `app.view{visible:false,focused:false}`.
    ReleaseWindow,
    /// Show the Quit-and-stop confirmation in the window; confirming stops every core, then exits.
    ConfirmQuitStop,
    /// Exit the app; no core is stopped.
    Exit,
}

/// What happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// The main window was closed (caption close, `Alt+F4`, the window manager).
    WindowClosed,
    /// A tray menu item or the icon's activation.
    Tray(TrayCommand),
    /// `app.activate` (a second launch) or `focus_requested`: show the window.
    Activate,
    /// The tray host appeared or went away.
    Host(TrayHost),
}

/// The app's window/tray state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lifecycle {
    host: TrayHost,
    window: bool,
}

impl Lifecycle {
    /// The app starts: `background` is the login launch (`--background`), which starts tray-only when a tray host
    /// exists. Without one there would be no way back to the app, so the window opens.
    pub fn start(background: bool, host: TrayHost) -> (Lifecycle, Vec<Effect>) {
        let window = !background || host == TrayHost::Absent;
        let effects = if window { vec![Effect::OpenWindow] } else { Vec::new() };
        (Lifecycle { host, window }, effects)
    }

    pub fn window_open(&self) -> bool {
        self.window
    }

    pub fn host(&self) -> TrayHost {
        self.host
    }

    pub fn on(&mut self, event: Event) -> Vec<Effect> {
        match event {
            Event::WindowClosed => {
                self.window = false;
                if on_window_close(self.host).exit_app {
                    vec![Effect::Exit]
                } else {
                    vec![Effect::ReleaseWindow]
                }
            }
            Event::Activate => self.show(),
            Event::Tray(command) => match on_tray(command, self.window) {
                TrayStep::ShowWindow => self.show(),
                TrayStep::Exit => vec![Effect::Exit],
                TrayStep::Confirm { show_window, .. } => {
                    let mut effects = if show_window { self.show() } else { Vec::new() };
                    effects.push(Effect::ConfirmQuitStop);
                    effects
                }
            },
            Event::Host(host) => {
                self.host = host;
                // Tray-only with the host gone: nothing is left to reach the app by, so it quits like a close
                // without a host (the cores keep running).
                if host == TrayHost::Absent && !self.window {
                    vec![Effect::Exit]
                } else {
                    Vec::new()
                }
            }
        }
    }

    fn show(&mut self) -> Vec<Effect> {
        if self.window {
            vec![Effect::RaiseWindow]
        } else {
            self.window = true;
            vec![Effect::OpenWindow]
        }
    }
}

// The tray icon.

/// The hand-drawn 16 px Huddle tray mark (`metrics.logo.tray_16`, D28a).
pub const TRAY_16_SVG: &str = include_str!("../../../../docs/mockups/logo/zookeepr-tray-16.svg");
/// `metrics.logo.hand_drawn_size`.
pub const ICON_SIZE: usize = 16;

/// The opaque cells of a 16 px mark, row-major.
pub type Grid = [[bool; ICON_SIZE]; ICON_SIZE];

/// `metrics.logo.tray_variants`: white for dark taskbars, black for light ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    White,
    Black,
}

impl Variant {
    fn rgb(self) -> u8 {
        match self {
            Variant::White => 0xff,
            Variant::Black => 0x00,
        }
    }
}

/// The Windows tray variant from `HKCU\…\Themes\Personalize\SystemUsesLightTheme` (AC-TRAY-10): black on a light
/// taskbar, white on a dark one; an absent value is the default dark taskbar.
pub fn variant_for(system_uses_light_theme: Option<u32>) -> Variant {
    match system_uses_light_theme {
        Some(v) if v != 0 => Variant::Black,
        _ => Variant::White,
    }
}

/// The opaque cells of a hand-drawn pixel SVG: every `<rect x y width height/>` in a 16×16 view box is a block of
/// opaque pixels (AC-TRAY-08). Anything that is not such a grid is an error, never a guess.
pub fn parse_grid(svg: &str) -> Result<Grid, String> {
    if !svg.contains("viewBox=\"0 0 16 16\"") {
        return Err("not a 16x16 view box".into());
    }
    let mut grid = [[false; ICON_SIZE]; ICON_SIZE];
    for rect in svg.split("<rect").skip(1) {
        let attr = |name: &str| -> Result<usize, String> {
            let key = format!(" {name}=\"");
            let start = rect.find(&key).ok_or_else(|| format!("rect without {name}"))? + key.len();
            let len = rect[start..].find('"').ok_or_else(|| format!("unterminated {name}"))?;
            rect[start..start + len]
                .parse()
                .map_err(|_| format!("{name} is not a whole pixel"))
        };
        let (x, y, w, h) = (attr("x")?, attr("y")?, attr("width")?, attr("height")?);
        let fits = |at: usize, len: usize| at.checked_add(len).is_some_and(|end| end <= ICON_SIZE);
        if !fits(x, w) || !fits(y, h) {
            return Err(format!("rect {x},{y} {w}x{h} leaves the 16 px grid"));
        }
        for row in &mut grid[y..y + h] {
            for cell in &mut row[x..x + w] {
                *cell = true;
            }
        }
    }
    Ok(grid)
}

/// The tray icon's cells: the hand-drawn mark, or for a dev build its negative, a solid tile (corners cut) with the
/// mark cut out. The tile's size tells them apart at 16 px in either variant.
pub fn icon_grid(mark: DevMark) -> Result<Grid, String> {
    let mut grid = parse_grid(TRAY_16_SVG)?;
    if mark.0 {
        for (y, row) in grid.iter_mut().enumerate() {
            for (x, cell) in row.iter_mut().enumerate() {
                let corner = (x == 0 || x == ICON_SIZE - 1) && (y == 0 || y == ICON_SIZE - 1);
                *cell = !*cell && !corner;
            }
        }
    }
    Ok(grid)
}

/// The 16 px mark as ARGB32 in network byte order (`A R G B` per pixel), the StatusNotifierItem `IconPixmap`.
pub fn argb(grid: &Grid, variant: Variant) -> Vec<u8> {
    let c = variant.rgb();
    grid.iter()
        .flatten()
        .flat_map(|&on| if on { [0xff, c, c, c] } else { [0; 4] })
        .collect()
}

/// The 16 px mark as premultiplied BGRA rows top to bottom, the 32-bit colour bitmap of a Windows `HICON`.
pub fn bgra(grid: &Grid, variant: Variant) -> Vec<u8> {
    let c = variant.rgb();
    grid.iter()
        .flatten()
        .flat_map(|&on| if on { [c, c, c, 0xff] } else { [0; 4] })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::close::TrayHost::{Absent, Present};

    fn spec_copy(key: &str) -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
        let spec: toml::Table = toml::from_str(&std::fs::read_to_string(path).expect("ui-spec")).expect("toml");
        spec["copy"][key].as_str().expect("copy string").to_owned()
    }

    /// AC-TRAY-02: Open (default), a separator, Quit, Quit and stop all terminals, with the `[copy]` strings.
    #[test]
    fn ac_tray_02_menu_model() {
        let labels: Vec<Option<(&str, bool)>> = MENU
            .iter()
            .map(|item| match item {
                MenuItem::Command { label, default, .. } => Some((*label, *default)),
                MenuItem::Separator => None,
            })
            .collect();
        let (open, quit, stop) = (
            spec_copy("tray_open"),
            spec_copy("tray_quit"),
            spec_copy("tray_quit_stop"),
        );
        assert_eq!(
            labels,
            [
                Some((open.as_str(), true)),
                None,
                Some((quit.as_str(), false)),
                Some((stop.as_str(), false))
            ]
        );
        assert_eq!(TITLE, spec_copy("window_title"));
    }

    #[test]
    fn menu_ids_round_trip_and_skip_root_and_separator() {
        assert_eq!((menu_id(0), menu_id(1), menu_id(3)), (1, 2, 4));
        assert_eq!(menu_id(usize::MAX), i32::MAX);
        assert_eq!(command_for(1), Some(TrayCommand::Open));
        assert_eq!(command_for(2), None, "separator");
        assert_eq!(command_for(3), Some(TrayCommand::Quit));
        assert_eq!(command_for(4), Some(TrayCommand::QuitAndStop));
        for id in [0, 5, -1, i32::MIN] {
            assert_eq!(command_for(id), None, "{id}");
        }
    }

    /// AC-CORE-40 (a)–(e), AC-TRAY-03, AC-TRAY-04.
    #[test]
    fn close_open_quit_rules() {
        // (a) close with a host: tray-only, the window released, connections kept.
        let (mut app, start) = Lifecycle::start(false, Present);
        assert_eq!(start, [Effect::OpenWindow]);
        assert!(app.window_open());
        assert_eq!(app.on(Event::WindowClosed), [Effect::ReleaseWindow]);
        assert!(!app.window_open());
        // (b) Open recreates the window; Open again only raises it.
        assert_eq!(app.on(Event::Tray(TrayCommand::Open)), [Effect::OpenWindow]);
        assert!(app.window_open());
        assert_eq!(app.on(Event::Tray(TrayCommand::Open)), [Effect::RaiseWindow]);
        // (c) Quit exits without a stop, with or without a window.
        assert_eq!(app.on(Event::Tray(TrayCommand::Quit)), [Effect::Exit]);
        app.on(Event::WindowClosed);
        assert_eq!(app.on(Event::Tray(TrayCommand::Quit)), [Effect::Exit]);
        // (d) Quit and stop all confirms in the window, opening it from tray-only first.
        assert_eq!(
            app.on(Event::Tray(TrayCommand::QuitAndStop)),
            [Effect::OpenWindow, Effect::ConfirmQuitStop]
        );
        assert_eq!(app.on(Event::Tray(TrayCommand::QuitAndStop)), [Effect::ConfirmQuitStop]);
        // (e) no host: closing the window quits.
        let (mut bare, _) = Lifecycle::start(false, Absent);
        assert_eq!(bare.on(Event::WindowClosed), [Effect::Exit]);
    }

    #[test]
    fn activate_shows_the_window() {
        let (mut app, _) = Lifecycle::start(true, Present);
        assert_eq!(app.on(Event::Activate), [Effect::OpenWindow]);
        assert_eq!(app.on(Event::Activate), [Effect::RaiseWindow]);
    }

    /// AC-PKG-20, AC-CORE-45: the login launch is tray-only; without a host it opens the window instead.
    #[test]
    fn background_start_is_tray_only_with_a_host() {
        let (app, effects) = Lifecycle::start(true, Present);
        assert_eq!(effects, []);
        assert!(!app.window_open());
        assert_eq!(app.host(), Present);
        let (app, effects) = Lifecycle::start(true, Absent);
        assert_eq!(effects, [Effect::OpenWindow]);
        assert!(app.window_open());
        assert_eq!(app.host(), Absent);
    }

    #[test]
    fn host_changes() {
        // Tray-only and the host goes away: the app quits.
        let (mut app, _) = Lifecycle::start(true, Present);
        assert_eq!(app.on(Event::Host(Absent)), [Effect::Exit]);
        // With a window it stays; a later close quits.
        let (mut app, _) = Lifecycle::start(false, Present);
        assert_eq!(app.on(Event::Host(Absent)), []);
        assert_eq!(app.host(), Absent);
        assert_eq!(app.on(Event::WindowClosed), [Effect::Exit]);
        // A host that appears makes close-to-tray possible again.
        let (mut app, _) = Lifecycle::start(false, Absent);
        assert_eq!(app.on(Event::Host(Present)), []);
        assert_eq!(app.on(Event::WindowClosed), [Effect::ReleaseWindow]);
        // A host that appears while tray-only changes nothing.
        let (mut app, _) = Lifecycle::start(true, Present);
        assert_eq!(app.on(Event::Host(Present)), []);
        assert!(!app.window_open());
    }

    /// AC-TRAY-10.
    #[test]
    fn ac_tray_10_variant_follows_the_taskbar() {
        assert_eq!(variant_for(Some(1)), Variant::Black);
        assert_eq!(variant_for(Some(7)), Variant::Black);
        assert_eq!(variant_for(Some(0)), Variant::White);
        assert_eq!(variant_for(None), Variant::White);
    }

    /// AC-TRAY-05: the tray icon is the hand-drawn 16 px Huddle grid, every `rect` cell opaque, everything else
    /// transparent, in the variant's single colour.
    #[test]
    fn ac_tray_05_icon_from_the_hand_drawn_svg() {
        let grid = parse_grid(TRAY_16_SVG).expect("tray_16 parses");
        let spec_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ui/ui-spec.toml");
        let spec: toml::Table = toml::from_str(&std::fs::read_to_string(spec_path).expect("spec")).expect("toml");
        let tray_16 = spec["metrics"]["logo"]["tray_16"].as_str().expect("tray_16");
        let from_disk = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(tray_16),
        )
        .expect("svg");
        assert_eq!(TRAY_16_SVG, from_disk);
        // Spot cells of the first rows: `x=11 y=0`, `x=13 y=0`, `x=9..16 y=2`.
        assert!(grid[0][11] && grid[0][13] && !grid[0][12] && !grid[0][0]);
        assert!((9..16).all(|x| grid[2][x]) && !grid[2][8]);
        let opaque = grid.iter().flatten().filter(|&&on| on).count();
        assert!(opaque > 0 && opaque < 256);
        let white = argb(&grid, Variant::White);
        assert_eq!(white.len(), 16 * 16 * 4);
        assert_eq!(&white[11 * 4..12 * 4], [0xff, 0xff, 0xff, 0xff]);
        assert_eq!(&white[12 * 4..13 * 4], [0, 0, 0, 0]);
        let black = argb(&grid, Variant::Black);
        assert_eq!(&black[11 * 4..12 * 4], [0xff, 0, 0, 0]);
        let bgra_white = bgra(&grid, Variant::White);
        assert_eq!(&bgra_white[11 * 4..12 * 4], [0xff, 0xff, 0xff, 0xff]);
        assert_eq!(&bgra_white[12 * 4..13 * 4], [0, 0, 0, 0]);
        assert_eq!(&bgra(&grid, Variant::Black)[11 * 4..12 * 4], [0, 0, 0, 0xff]);
        // Opaque counts match the grid, per pixel.
        let alpha_on = white.chunks(4).filter(|p| p[0] == 0xff).count();
        assert_eq!(alpha_on, opaque);
    }

    /// AC-TRAY-27: the dev icon is the mark cut out of a solid tile with cut corners, in either variant.
    #[test]
    fn ac_tray_27_dev_icon_is_the_negative_of_the_mark() {
        let normal = icon_grid(DevMark(false)).expect("icon");
        assert_eq!(normal, parse_grid(TRAY_16_SVG).expect("tray_16"));
        let dev = icon_grid(DevMark(true)).expect("icon");
        for y in 0..16 {
            for x in 0..16 {
                let corner = [0, 15].contains(&x) && [0, 15].contains(&y);
                assert_eq!(dev[y][x], !corner && !normal[y][x], "{x},{y}");
            }
        }
    }

    #[test]
    fn parse_grid_rejects_what_is_not_a_pixel_grid() {
        let svg = |body: &str| format!("<svg viewBox=\"0 0 16 16\">{body}</svg>");
        let one = parse_grid(&svg("<rect x=\"15\" y=\"15\" width=\"1\" height=\"1\"/>")).expect("corner");
        assert!(one[15][15]);
        assert_eq!(one.iter().flatten().filter(|&&c| c).count(), 1);
        let block = parse_grid(&svg("<rect x=\"1\" y=\"2\" width=\"2\" height=\"3\"/>")).expect("block");
        let cells: Vec<(usize, usize)> = (0..16)
            .flat_map(|y| (0..16).map(move |x| (y, x)))
            .filter(|&(y, x)| block[y][x])
            .collect();
        assert_eq!(cells, [(2, 1), (2, 2), (3, 1), (3, 2), (4, 1), (4, 2)]);
        assert!(parse_grid("<svg viewBox=\"0 0 24 24\"></svg>").is_err());
        assert!(parse_grid(&svg("<rect x=\"15\" y=\"0\" width=\"2\" height=\"1\"/>")).is_err());
        assert!(parse_grid(&svg("<rect x=\"0\" y=\"15\" width=\"1\" height=\"2\"/>")).is_err());
        assert!(parse_grid(&svg("<rect x=\"0.5\" y=\"0\" width=\"1\" height=\"1\"/>")).is_err());
        let huge = format!("<rect x=\"1\" y=\"0\" width=\"{}\" height=\"1\"/>", usize::MAX);
        assert!(parse_grid(&svg(&huge)).is_err());
        assert!(parse_grid(&svg("<rect y=\"0\" width=\"1\" height=\"1\"/>")).is_err());
        assert!(parse_grid(&svg("<rect x=\"0 y=0 width=1 height=1/>")).is_err());
        assert_eq!(parse_grid(&svg("")).expect("empty"), [[false; 16]; 16]);
    }
}

#[cfg(test)]
#[path = "tray_assets_tests.rs"]
mod assets_tests;
