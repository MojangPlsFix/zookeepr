//! Scene builders named by a fixture's `scene` key: the app's own root, or a synthetic gate scene from FIXTURES.md.
//!
//! App scenes open `RootView`: `app-fixture` with nothing persisted before the first snapshot (the all-`bg` first
//! frame) and `app-root` after it. An `app-root` scenario with a data base starts from that base's `ui.json` and
//! `config.toml` and then connects the root to its FakeCore (`scenario.rs`, `fake_core.rs`); without one the root
//! keeps its unconnected layout.

use std::{cell::Cell, rc::Rc, sync::Arc};

use gpui::{
    AnyWindowHandle, AppContext as _, Context, Entity, Font, FontWeight, HeadlessAppContext, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Window, div, px, rgb,
};
use zookeepr_app::{
    ui::{
        notices::{self, Desk, Notices},
        root::RootView,
        test_ids::ui_id,
    },
    vm::{
        attention::{Card, Kind, Route, Toast},
        tabs::{Harness, TabStatus},
        ui_state::UiState,
    },
};
use zookeepr_proto::model::Style;

use super::{render::Driver, scenario::Fixture, spec::Spec};

pub const SCENES: [&str; 5] = ["app-fixture", "app-root", "gate-grid", "font-fixture", "notices"];

fn hex(token: &str) -> gpui::Rgba {
    let [r, g, b] = Spec::get().color(token).0;
    rgb(u32::from_be_bytes([0, r, g, b]))
}

/// `s-gate-grid` geometry (FIXTURES.md): title at (16, 16), a 200×60 grid at (16, 40), 16 px margins.
pub mod gate {
    pub const COLS: usize = 200;
    pub const ROWS: usize = 60;
    pub const MARGIN: f32 = 16.0;
    pub const GRID_TOP: f32 = 40.0;
    pub const FILL: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
}

/// The app's terminal font: JetBrains Mono with Symbols Nerd Font Mono as its only fallback (D28; Symbols NF
/// cannot be a primary font) and no ligatures (D23).
pub fn mono_font() -> Font {
    zookeepr_app::ui::fonts::mono_font(false)
}

/// The cell advance of the terminal font at `type.terminal_size`, logical px.
pub fn cell_width(cx: &HeadlessAppContext) -> f32 {
    let text = cx.text_system();
    let font_id = text.resolve_font(&mono_font());
    let advance = text
        .advance(font_id, px(Spec::get().type_.terminal_size), 'm')
        .unwrap_or_else(|e| panic!("terminal font advance: {e}"));
    f32::from(advance.width)
}

/// The logical window size for `fixture`: an explicit override, the fixture's size, or the scene's own.
pub fn logical_size(fixture: &Fixture, size: Option<(f32, f32)>, cx: &HeadlessAppContext) -> (f32, f32) {
    if let Some(size) = size {
        return size;
    }
    match fixture.scene.as_str() {
        "gate-grid" => {
            let line = Spec::get().terminal_line_px();
            let width = gate::MARGIN + gate::COLS as f32 * cell_width(cx) + gate::MARGIN;
            (width.ceil(), gate::GRID_TOP + gate::ROWS as f32 * line + gate::MARGIN)
        }
        other => panic!("{}: scene {other} needs a `size`", fixture.id),
    }
}

/// Opens the fixture's scene; `notifies` counts root-view notifications.
pub fn open(
    fixture: &Fixture,
    logical: (f32, f32),
    cx: &mut HeadlessAppContext,
    notifies: Rc<Cell<u64>>,
) -> AnyWindowHandle {
    let id = fixture.id.clone();
    let root = |snapshot: bool, ui: UiState| {
        move |window: &mut Window, cx: &mut gpui::App| {
            cx.new(|cx| {
                let mut root = RootView::new(ui, None, window, cx);
                if snapshot {
                    root.show_layout(cx);
                }
                root
            })
        }
    };
    match fixture.scene.as_str() {
        "app-fixture" => Driver::open_view(cx, logical, notifies, root(false, UiState::default())),
        "app-root" => {
            let mut ui = fixture.core_key().map_or_else(UiState::default, |key| {
                super::fake_core::prepare(cx, &key, &fixture.config)
            });
            if let Some(side) = fixture.files_side() {
                (ui.files.visible, ui.files.side) = (true, side);
            }
            let client = fixture.client_decorations();
            cx.update(|cx| zookeepr_app::ui::titlebar::set_test_client_decorations(cx, client));
            Driver::open_view(cx, logical, notifies, root(true, ui))
        }
        "gate-grid" => Driver::open_view(cx, logical, notifies, |_, cx| cx.new(|_| GateGrid::new())),
        "notices" => {
            let notices = notices(cx);
            Driver::open_view(cx, logical, notifies, move |_, _| notices)
        }
        "font-fixture" => Driver::open_view(cx, logical, notifies, |_, cx| cx.new(|_| FontFixture)),
        other => panic!("{id}: unknown scene {other:?}; known: {SCENES:?}"),
    }
}

/// `s-notices`: an agent that asks, one that is done and a command that failed, on a computer whose user is there.
fn notices(cx: &mut HeadlessAppContext) -> Entity<Notices> {
    let notices = cx.update(|cx| {
        notices::install(
            cx,
            Desk {
                free: Arc::new(|| true),
                away: Arc::new(|| false),
                desktop: Arc::new(|| None),
                click: Arc::new(|_| {}),
            },
        );
        notices::get(cx).expect("just installed")
    });
    for (id, (sign, program, title, body, place)) in [
        (
            TabStatus::Blocked,
            Harness::Claude,
            "ui-mockups waits for you",
            "Allow edit to docs/PLAN.md?",
            "zookeepr · WSL · Ubuntu",
        ),
        (
            TabStatus::Done,
            Harness::Omp,
            "zoo-showcase is done",
            "\u{f09b} \u{e0a0} WAIT: Wait 10 then ask something",
            "zoo-showcase · WSL · FedoraLinux-45",
        ),
        (
            TabStatus::Error,
            Harness::Shell,
            "cargo test failed",
            "After 1 min 38 s",
            "zookeepr · WSL · Ubuntu",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let toast = Toast {
            id: id as u64,
            kind: Kind::Notify,
            env: "native".into(),
            terminal: None,
            title: title.into(),
            body: body.into(),
            attribution: None,
            route: Route::FdoAppIcon,
            silent: true,
            card: Card {
                sign: Some(sign),
                program,
                style: Style::default(),
                title: title.into(),
                body: body.into(),
                place: Some(place.into()),
            },
        };
        cx.update(|cx| notices.update(cx, |notices, cx| notices.show(toast, cx)));
        cx.run_until_parked();
    }
    notices
}

/// `s-gate-grid`: the Geist 13 px line "zookeepr gate", then a static 200×60 JetBrains Mono grid.
pub struct GateGrid {
    rows: Vec<SharedString>,
}

impl GateGrid {
    pub fn new() -> Self {
        let fill = gate::FILL.as_bytes();
        let rows = (0..gate::ROWS)
            .map(|row| {
                (0..gate::COLS)
                    .map(|col| fill[(row * gate::COLS + col) % fill.len()] as char)
                    .collect::<String>()
                    .into()
            })
            .collect();
        Self { rows }
    }
}

impl Render for GateGrid {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let spec = Spec::get();
        let line = spec.terminal_line_px();
        let rows = self.rows.iter().map(|row| div().h(px(line)).child(row.clone()));
        div()
            .size_full()
            .relative()
            .bg(hex("bg"))
            .text_color(hex("fg"))
            .child(ui_id(
                div()
                    .absolute()
                    .left(px(gate::MARGIN))
                    .top(px(gate::MARGIN))
                    .font_family(spec.type_.ui.clone())
                    .text_size(px(13.0))
                    .child("zookeepr gate"),
                "gate.title",
            ))
            .child(ui_id(
                div()
                    .absolute()
                    .left(px(gate::MARGIN))
                    .top(px(gate::GRID_TOP))
                    .font(mono_font())
                    .text_size(px(spec.type_.terminal_size))
                    .line_height(px(line))
                    .children(rows),
                "gate.grid",
            ))
    }
}

/// `s-font-fixture` rows (1)-(9) of FIXTURES.md, drawn as text. Row ids: `font.row:<n>`.
pub struct FontFixture;

/// Rows of `s-font-fixture` that render in the terminal font; (7) and (8) are built separately.
pub const FONT_ROWS: [(&str, &str); 6] = [
    ("1", "\u{ec82} \u{ec81} \u{f0400} \u{f03ff} \u{ea85}"),
    ("2", "\u{e0b0}\u{e0b1}\u{e0b2}\u{e0b3}"),
    ("3", "─│┌┐└┘├┤┬┴┼╭╮╯╰═║╔╗╚╝"),
    ("4", "▀▄█▌▐░▒▓"),
    ("5", "⠁⠂⠄⡀⢀⣿"),
    ("6", "\u{f0256} \u{f03d2}"),
];

/// Row (9): ligature candidates, one glyph per cell (D23).
pub const LIGATURE_ROW: &str = "-> != == === <= >= =>";

impl Render for FontFixture {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let spec = Spec::get();
        let mono_size = px(spec.type_.terminal_size);
        let line = px(spec.terminal_line_px());
        let row = |id: &str, size, child: gpui::AnyElement| {
            ui_id(
                div().h(line * 1.5).text_size(size).child(child),
                format!("font.row:{id}"),
            )
        };
        let mono = |text: &str| div().font(mono_font()).child(text.to_string()).into_any_element();
        let geist = div()
            .flex()
            .flex_col()
            .font_family(spec.type_.ui.clone())
            .children(spec.type_.sizes.iter().map(|&size| {
                div().flex().gap_4().text_size(px(size)).children(
                    [FontWeight::NORMAL, FontWeight::MEDIUM, FontWeight::SEMIBOLD]
                        .map(|weight| div().font_weight(weight).child("Projects 3 · 42%")),
                )
            }));
        let italic = div()
            .flex()
            .gap_4()
            .font(mono_font())
            .child("feat/login ↑2 ↓1")
            .child(div().italic().child("feat/login ↑2 ↓1"));
        div()
            .size_full()
            .bg(hex("bg"))
            .text_color(hex("fg"))
            .p_4()
            .flex()
            .flex_col()
            .children(FONT_ROWS.iter().map(|(id, text)| {
                let size = if *id == "1" { px(14.0) } else { mono_size };
                row(id, size, mono(text))
            }))
            .child(ui_id(geist.text_color(hex("fg")), "font.row:7"))
            .child(row("8", mono_size, italic.into_any_element()))
            .child(row("9", mono_size, mono(LIGATURE_ROW)))
    }
}
