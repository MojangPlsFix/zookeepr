//! M1.U19 palette core through the harness (TEST-PLAN §3.4): a host plays the root dispatcher over a fake
//! terminal (`s-palette-empty`, `s-palette-nomatch` analogues, `s-rail-settings` rows).
//! AC-PAL-01, 02, 04, 05, 06, 10, 11, 12, 21; AC-KEY-04, 05, 07 (palette part).

use std::collections::BTreeMap;

use gpui::{
    AppContext as _, Context, Entity, FocusHandle, Focusable as _, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, Window, div,
};
use zookeepr_app::{
    ui::{
        actions::{self, chord_from_keystroke},
        palette::{COMMAND_PLACEHOLDER, NO_MATCHES, PaletteView},
        test_ids::ui_id,
        text_input::bind_keys,
        theme,
    },
    vm::{
        keymap::{Chord, Focus, Keymap, Route, dispatch},
        palette::{Mode, Outcome, Palette},
    },
};

use crate::harness::{
    Backend, Spec, case,
    probe::Edge,
    render::{Driver, new_context},
    scenario::Fixture,
};

const WINDOW: (f32, f32) = (1280.0, 800.0);

/// The root: palette → global → focused list → terminal, recording what each key did.
struct Host {
    keymap: Keymap,
    terminal: FocusHandle,
    palette: Option<Entity<PaletteView>>,
    /// Chords that reached the fake PTY.
    pty: Vec<Chord>,
    /// Actions run (global chords or palette Enter).
    ran: Vec<String>,
}

impl Host {
    fn open_palette(&mut self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.new(|cx| PaletteView::new(palette, cx));
        window.focus(&view.focus_handle(cx), cx);
        self.palette = Some(view);
        cx.notify();
    }

    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette = None;
        window.focus(&self.terminal, cx);
        cx.notify();
    }

    fn run(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.ran.push(id.to_owned());
        if id == actions::PALETTE_OPEN {
            self.open_palette(
                Palette::open(Mode::Commands, actions::command_items(&self.keymap, &|_| true)),
                window,
                cx,
            );
        }
    }

    fn on_key(&mut self, event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chord) = chord_from_keystroke(&event.keystroke) else {
            return;
        };
        match dispatch(&self.keymap, self.palette.is_some(), Focus::Terminal, chord) {
            Route::Palette(key) => {
                let Some(view) = self.palette.clone() else { return };
                match view.update(cx, |view, cx| view.handle_key(key, window, cx)) {
                    Outcome::Close => self.close_palette(window, cx),
                    Outcome::Run(id) => {
                        self.close_palette(window, cx);
                        self.run(&id, window, cx);
                    }
                    _ => {}
                }
            }
            Route::Global(id) => self.run(id, window, cx),
            Route::Terminal => self.pty.push(chord),
            Route::PaletteQuery | Route::Field | Route::List(_) | Route::Ignore => return,
        }
        cx.stop_propagation();
    }
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .bg(theme::BG)
            .capture_key_down(cx.listener(Self::on_key))
            .child(ui_id(div().size_full().track_focus(&self.terminal), "term"))
            .children(self.palette.clone())
    }
}

struct Opened {
    driver: Driver,
    host: Entity<Host>,
}

impl Opened {
    fn read<R>(&mut self, f: impl FnOnce(&Host, &gpui::App) -> R) -> R {
        let host = self.host.clone();
        self.driver.cx.update(|cx| f(host.read(cx), cx))
    }

    fn palette(&mut self) -> Option<Palette> {
        self.read(|h, cx| h.palette.as_ref().map(|p| p.read(cx).palette().clone()))
    }

    /// Visible row ids in order.
    fn rows(&mut self) -> Vec<String> {
        self.palette()
            .map(|p| p.results().iter().map(|r| p.items()[r.index].id.to_string()).collect())
            .unwrap_or_default()
    }

    fn selected(&mut self) -> Option<String> {
        self.palette().and_then(|p| p.selected().map(|i| i.id.to_string()))
    }

    fn terminal_focused(&mut self) -> bool {
        let host = self.host.clone();
        let window = self.driver.window;
        self.driver
            .cx
            .update_window(window, |_, window, cx| host.read(cx).terminal.is_focused(window))
            .unwrap_or(false)
    }
}

fn open(keys: &[(&str, &str)]) -> Opened {
    let backend = Backend::selected();
    let (mut cx, missing) = new_context(backend);
    cx.update(|cx| bind_keys(cx).unwrap_or_else(|e| panic!("bind_keys: {e:?}")));
    let config: BTreeMap<String, String> = keys.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
    let (keymap, warnings) = Keymap::from_config(&config, actions::ids());
    assert!(warnings.is_empty(), "{warnings:?}");
    let notifies = std::rc::Rc::new(std::cell::Cell::new(0));
    let mut host = None;
    let window = Driver::open_view(&mut cx, WINDOW, notifies.clone(), |window, cx| {
        let terminal = cx.focus_handle();
        window.focus(&terminal, cx);
        let entity = cx.new(|_| Host {
            keymap,
            terminal,
            palette: None,
            pty: Vec::new(),
            ran: Vec::new(),
        });
        host = Some(entity.clone());
        entity
    });
    let host = host.unwrap_or_else(|| panic!("host view was not built"));
    let fixture = Fixture {
        id: "s-palette-empty".into(),
        available: "M1".into(),
        base: None,
        scene: "palette".into(),
        size: Some([WINDOW.0, WINDOW.1]),
        scales: vec![1.0],
        clock: String::new(),
        config: String::new(),
        step: Vec::new(),
    };
    let mut driver = Driver::from_parts(cx, window, backend, &fixture, 1.0, WINDOW, missing, notifies);
    driver.capture();
    Opened { driver, host }
}

fn metric(name: &str) -> f32 {
    let palette = Spec::get().raw["metrics"]["palette"]
        .as_table()
        .expect("[metrics.palette]");
    palette[name]
        .as_float()
        .or_else(|| palette[name].as_integer().map(|i| i as f32 as f64))
        .expect(name) as f32
}

#[test]
fn ac_pal_12_open_type_select_confirm() {
    case(
        "ac_pal_12_open_type_select_confirm",
        Some("AC-PAL-12"),
        "s-palette-empty",
        "interact",
        || {
            let mut t = open(&[]);
            assert!(t.terminal_focused(), "AC-TERM-08: the terminal has focus at launch");
            t.driver.keys("ctrl-shift-p");
            let rows = t.rows();
            assert_eq!(rows.first().map(String::as_str), Some("tab.new"));
            assert!(!rows.iter().any(|r| r == "palette.open"));
            assert!(rows.iter().any(|r| r == "project.add"));
            // The host runs every action, so every registry action is listed (AC-PAL-12).
            assert!(rows.iter().any(|id| id == "worktree.create"), "{rows:?}");
            assert_eq!(t.palette().map(|p| p.query().to_string()), Some(String::new()));
            // Typing reaches the query, not the terminal; ranking follows.
            t.driver.type_text("tab");
            assert_eq!(&t.rows()[..3], ["tab.new", "tab.new_shell", "tab.new_claude"]);
            assert_eq!(t.selected().as_deref(), Some("tab.new"));
            // ↓ ↓ ↓ ↑ then Enter runs the third row and focus returns to the terminal (AC-PAL-11).
            t.driver.keys("down down down up");
            assert_eq!(t.selected().as_deref(), Some("tab.new_claude"));
            t.driver.keys("enter");
            assert!(t.palette().is_none());
            assert_eq!(t.read(|h, _| h.ran.clone()), ["palette.open", "tab.new_claude"]);
            assert!(t.terminal_focused());
            assert!(t.read(|h, _| h.pty.is_empty()), "no key leaked to the PTY");
            // Escape closes and restores the invoker (AC-KEY-07).
            t.driver.keys("ctrl-shift-p");
            t.driver.type_text("qqq");
            assert!(t.rows().is_empty());
            t.driver.keys("escape");
            assert!(t.palette().is_none());
            assert!(t.terminal_focused());
            assert!(t.read(|h, _| h.pty.is_empty()));
        },
    );
}

/// Ctrl+V is `edit.paste`'s global chord (D29 exception), yet in the palette query it pastes into the query: the
/// field's own binding runs before the root dispatcher sees the key, and the palette stays open.
#[test]
fn ctrl_v_in_the_palette_query_pastes_into_the_query() {
    case(
        "ctrl_v_in_the_palette_query_pastes_into_the_query",
        Some("AC-KEY-05"),
        "s-palette-empty",
        "interact",
        || {
            let mut t = open(&[]);
            t.driver.keys("ctrl-shift-p");
            t.driver
                .cx
                .update(|cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("tab".into())));
            t.driver.keys("ctrl-v");
            assert_eq!(t.palette().map(|p| p.query().to_string()), Some("tab".to_string()));
            assert_eq!(t.read(|h, _| h.ran.clone()), ["palette.open"]);
            assert!(t.read(|h, _| h.pty.is_empty()));
        },
    );
}

#[test]
fn ac_key_05_dispatch_order_palette_global_terminal() {
    case(
        "ac_key_05_dispatch_order_palette_global_terminal",
        Some("AC-KEY-05"),
        "s-palette-empty",
        "interact",
        || {
            let mut t = open(&[]);
            // Closed palette: ↑/Escape/Ctrl+P reach the terminal; a global chord runs its action.
            t.driver.keys("up escape ctrl-p alt-1 f5 shift-tab");
            assert_eq!(t.read(|h, _| h.pty.len()), 6);
            assert!(t.read(|h, _| h.ran.is_empty()));
            t.driver.keys("ctrl-shift-]");
            assert_eq!(t.read(|h, _| h.ran.clone()), ["worktree.next"]);
            // Open palette: ↑/↓ go to it; a global chord still runs; nothing reaches the PTY.
            t.driver.keys("ctrl-shift-p down ctrl-shift-[");
            assert_eq!(t.selected().as_deref(), Some("tab.new_shell"));
            assert_eq!(
                t.read(|h, _| h.ran.clone()),
                ["worktree.next", "palette.open", "worktree.prev"]
            );
            assert_eq!(t.read(|h, _| h.pty.len()), 6);
        },
    );
}

#[test]
fn ac_key_04_rebind_and_none_reach_the_terminal() {
    case(
        "ac_key_04_rebind_and_none_reach_the_terminal",
        Some("AC-KEY-04"),
        "s-palette-empty",
        "interact",
        || {
            // Pi's collision: the palette moves to Ctrl+Shift+Y and Go to session is disabled.
            let mut t = open(&[
                ("palette.open", "Ctrl+Shift+Y"),
                ("session.goto", "none"),
                ("tab.new", "none"),
            ]);
            t.driver.keys("ctrl-shift-p ctrl-shift-o");
            assert_eq!(
                t.read(|h, _| h.pty.iter().map(ToString::to_string).collect::<Vec<_>>()),
                ["Ctrl+Shift+P", "Ctrl+Shift+O"]
            );
            assert!(t.palette().is_none());
            t.driver.keys("ctrl-shift-y");
            assert!(t.palette().is_some());
            // AC-PAL-07: the disabled action shows no chord.
            let shot = t.driver.capture();
            assert!(!shot.has_id("palette.row.chord:tab.new"));
            assert!(shot.has_id("palette.row.chord:tab.close"));
        },
    );
}

#[test]
fn ac_rail_15_settings_rows() {
    case(
        "ac_rail_15_settings_rows",
        Some("AC-RAIL-15"),
        "s-rail-settings",
        "interact",
        || {
            let mut t = open(&[]);
            let items = t.read(|h, _| actions::settings_items(&h.keymap, &|_| true));
            let host = t.host.clone();
            let window = t.driver.window;
            t.driver
                .cx
                .update_window(window, |_, window, cx| {
                    host.update(cx, |h, cx| {
                        h.open_palette(Palette::open(Mode::Settings, items), window, cx)
                    })
                })
                .unwrap_or_else(|e| panic!("open settings: {e:#}"));
            t.driver.cx.run_until_parked();
            let titles: Vec<String> = t
                .palette()
                .map(|p| p.items().iter().map(|i| i.title.to_string()).collect())
                .unwrap_or_default();
            assert_eq!(titles, ["Open config", "Manage agent skills", "Open logs folder"]);
            t.driver.keys("down down enter");
            assert_eq!(t.read(|h, _| h.ran.clone()), ["logs.open"]);
        },
    );
}

#[test]
fn ac_pal_01_layout_and_paint() {
    case(
        "ac_pal_01_layout_and_paint",
        Some("AC-PAL-01"),
        "s-palette-empty",
        "layout, probe",
        || {
            let spec = Spec::get();
            let mut t = open(&[]);
            t.driver.keys("ctrl-shift-p");
            let shot = t.driver.capture();
            // AC-PAL-01: width, top, centred.
            let pal = shot.bounds_of("palette");
            assert_eq!(pal.w, metric("width"));
            assert_eq!(pal.y, metric("top"));
            assert_eq!(pal.x, (WINDOW.0 - pal.w) / 2.0);
            // AC-PAL-02 / AC-PAL-04: query and row heights; rows sit inside the palette.
            shot.assert_height("palette.query", metric("query_height"));
            shot.assert_height("palette.row:tab.new", metric("row_height"));
            shot.assert_width("palette.row:tab.new", metric("width") - 2.0);
            shot.assert_inside("palette.row:tab.new", "palette");
            shot.assert_vertical_order(&["palette.query", "palette.row:tab.new", "palette.row:tab.close"]);
            // AC-PAL-06: the chord is right-aligned in its row.
            let row = shot.bounds_of("palette.row:tab.new");
            let chord = shot.bounds_of("palette.row.chord:tab.new");
            assert!(
                (row.right() - metric("row_padding_x") - chord.right()).abs() < 1.0,
                "{row:?} {chord:?}"
            );
            assert!(!shot.has_id("palette.empty"));
            if shot.backend.has_pixels() {
                // AC-PAL-05: the selected row fill starts at its left edge (no bar); others stay bg.
                shot.probe_px((row.x + 4.0, row.y + 4.0), spec.color("fill_selected"));
                let next = shot.bounds_of("palette.row:tab.close");
                shot.probe_px((next.x + 4.0, next.y + 4.0), spec.color("bg"));
                // AC-PAL-01: line_strong edge; AC-PAL-02: fg hairline under the focused query.
                shot.probe_hairline("palette", Edge::Left, spec.color("line_strong"));
                shot.probe_hairline("palette.query", Edge::Bottom, spec.color("fg"));
            }
            // AC-PAL-21 / AC-PAL-10: placeholder and the one empty line.
            assert_eq!(
                COMMAND_PLACEHOLDER,
                spec.raw["copy"]["palette_command_placeholder"]
                    .as_str()
                    .unwrap_or_default()
            );
            assert_eq!(NO_MATCHES, spec.raw["copy"]["no_matches"].as_str().unwrap_or_default());
            t.driver.type_text("qqq");
            let shot = t.driver.capture();
            assert!(shot.has_id("palette.empty"));
            assert!(shot.ids_matching("palette.row:").is_empty());
            shot.assert_height("palette.empty", metric("row_height"));
        },
    );
}
