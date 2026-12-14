//! M0.S3 GPUI spike: the scene (black window, Geist UI text, static 200x60 JetBrains Mono grid,
//! Symbols Nerd Font fixture row), embedded fonts, a log sink that captures the wgpu adapter line,
//! and /proc helpers. Shared by the windowed binary and the headless tests.

use std::{
    borrow::Cow,
    cell::RefCell,
    fmt::Write as _,
    rc::Rc,
    sync::{LazyLock, Mutex},
    time::Instant,
};

pub mod fixture;

use gpui::{
    App, Context, Font, FontFallbacks, HighlightStyle, IntoElement, ParentElement, Render, SharedString,
    Styled, StyledText, Window, canvas, div, px, rgb,
};

pub const COLS: usize = 200;
pub const ROWS: usize = 60;
pub const GRID_FONT: &str = "JetBrains Mono";
pub const UI_FONT: &str = "Geist";
pub const SYMBOLS_FONT: &str = "Symbols Nerd Font Mono";
pub const GRID_FONT_SIZE: f32 = 13.0;
pub const GRID_LINE_HEIGHT: f32 = 16.0;
pub const WINDOW_W: f32 = 1640.0;
pub const WINDOW_H: f32 = 1080.0;

/// Fonts embedded from `fonts/` (fetched by `fetch-fonts.sh` from the upstream releases).
pub fn embedded_fonts() -> Vec<Cow<'static, [u8]>> {
    vec![
        Cow::Borrowed(include_bytes!("../fonts/Geist-Regular.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../fonts/Geist-Medium.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../fonts/Geist-SemiBold.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../fonts/JetBrainsMono-Regular.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../fonts/JetBrainsMono-Italic.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../fonts/SymbolsNerdFontMono-Regular.ttf").as_slice()),
    ]
}

/// Font-fixture row: harness icons (cod-claude U+EC82, cod-openai U+EC81, cod-terminal U+EA85,
/// cod-robot U+EC20, cod-copilot U+EC1E), powerline, box drawing, blocks, braille, and other PUA
/// glyphs including a plane-15 one (md-language_rust U+F1617).
pub const FIXTURE: &str = "\u{ec82} claude  \u{ec81} codex  \u{ea85} shell  \u{ec20} omp  \u{ec1e} pi  \
\u{e0b0}\u{e0b1}\u{e0b2}\u{e0b3}  \u{f418} \u{e702} \u{f07b} \u{e68b} \u{f1617}  \
─│┌┐└┘├┤┬┴┼═║╔╗╚╝  ▀▄█▌▐░▒▓  ⠁⠃⠇⡇⣿⣀  ✓✗●○";

const PALETTE: [u32; 8] = [
    0xd4d4d4, 0xf14c4c, 0x23d18b, 0xf5f543, 0x3b8eea, 0xd670d6, 0x29b8db, 0x8a8a8a,
];

/// One grid row of exactly `COLS` single-cell ASCII characters; `frame` shifts the content so a
/// changing frame forces every row to be reshaped (full redraw).
pub fn grid_row(row: usize, frame: u64) -> SharedString {
    const CHARSET: &[u8] =
        b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789{}[]()<>=+-*/_.,;:!?#$%&@~|^";
    let mut s = String::with_capacity(COLS);
    let base = row * 7 + frame as usize;
    for col in 0..COLS {
        s.push(CHARSET[(base + col * 3) % CHARSET.len()] as char);
    }
    s.into()
}

fn row_highlights(row: usize, frame: u64) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    const RUN: usize = COLS / 8;
    (0..8)
        .map(|i| {
            let color = PALETTE[(i + row + frame as usize) % PALETTE.len()];
            (
                i * RUN..(i + 1) * RUN,
                HighlightStyle {
                    color: Some(rgb(color).into()),
                    ..Default::default()
                },
            )
        })
        .collect()
}

/// Per-frame paint timestamps, recorded by a canvas painted last in the scene.
#[derive(Default)]
pub struct FrameLog {
    pub paints: Vec<Instant>,
}

pub struct SpikeView {
    pub title: SharedString,
    pub subtitle: SharedString,
    pub animate: bool,
    pub frame: u64,
    static_rows: Vec<SharedString>,
    pub frames: Rc<RefCell<FrameLog>>,
}

impl SpikeView {
    pub fn new(title: impl Into<SharedString>, subtitle: impl Into<SharedString>, animate: bool) -> Self {
        Self {
            title: title.into(),
            subtitle: subtitle.into(),
            animate,
            frame: 0,
            static_rows: (0..ROWS).map(|row| grid_row(row, 0)).collect(),
            frames: Rc::default(),
        }
    }
}

/// JetBrains Mono with Symbols Nerd Font Mono as the only fallback.
fn grid_font() -> Font {
    Font {
        fallbacks: Some(FontFallbacks::from_fonts(vec![SYMBOLS_FONT.to_string()])),
        ..gpui::font(GRID_FONT)
    }
}

impl Render for SpikeView {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        if self.animate {
            self.frame += 1;
            window.request_animation_frame();
        }
        let frame = self.frame;
        let rows = (0..ROWS).map(|row| {
            let text = if self.animate {
                grid_row(row, frame)
            } else {
                self.static_rows[row].clone()
            };
            div()
                .h(px(GRID_LINE_HEIGHT))
                .child(StyledText::new(text).with_highlights(row_highlights(row, frame)))
        });
        let frames = self.frames.clone();
        div()
            .size_full()
            .bg(rgb(0x000000))
            .text_color(rgb(0xe6e6e6))
            .flex()
            .flex_col()
            .child(
                div()
                    .px_3()
                    .py_2()
                    .font_family(UI_FONT)
                    .text_size(px(14.))
                    .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(self.title.clone()))
                    .child(div().text_color(rgb(0x9a9a9a)).child(self.subtitle.clone())),
            )
            .child(
                div()
                    .px_3()
                    .h(px(22.))
                    .font(grid_font())
                    .text_size(px(GRID_FONT_SIZE))
                    .child(FIXTURE),
            )
            .child(
                div()
                    .px_3()
                    .font(grid_font())
                    .text_size(px(GRID_FONT_SIZE))
                    .line_height(px(GRID_LINE_HEIGHT))
                    .children(rows),
            )
            .child(
                canvas(|_, _, _| {}, move |_, _, _, _| frames.borrow_mut().paints.push(Instant::now()))
                    .size_0(),
            )
    }
}

/// Registers the embedded fonts and a missing-glyph reporter that logs every report and collects
/// the unresolved graphemes.
pub fn install_fonts(cx: &mut App) -> Rc<RefCell<Vec<String>>> {
    install_font_set(embedded_fonts(), cx)
}

/// `install_fonts` with an explicit font set (the B9 fixture uses `assets/fonts/`).
pub fn install_font_set(fonts: Vec<Cow<'static, [u8]>>, cx: &mut App) -> Rc<RefCell<Vec<String>>> {
    cx.text_system().add_fonts(fonts).expect("fonts load");
    let missing: Rc<RefCell<Vec<String>>> = Rc::default();
    let sink = missing.clone();
    cx.on_missing_glyphs(move |glyphs, _| {
        for glyph in glyphs {
            log::warn!("S3 missing glyph: {glyph:?}");
            sink.borrow_mut().push(glyph.grapheme().to_string());
        }
    })
    .detach();
    missing
}

/// stderr logger with ms timestamps; remembers the wgpu "Selected GPU adapter" line.
struct SpikeLogger {
    start: Instant,
    level: log::LevelFilter,
}

static ADAPTER: Mutex<Option<String>> = Mutex::new(None);
static LOGGER: LazyLock<SpikeLogger> = LazyLock::new(|| SpikeLogger {
    start: Instant::now(),
    level: match std::env::var("S3_LOG").as_deref() {
        Ok("trace") => log::LevelFilter::Trace,
        Ok("debug") => log::LevelFilter::Debug,
        Ok("info") => log::LevelFilter::Info,
        _ => log::LevelFilter::Warn,
    },
});

impl log::Log for SpikeLogger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= self.level
            || (metadata.level() <= log::Level::Info && metadata.target().starts_with("gpui_renderer_wgpu"))
    }

    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let message = record.args().to_string();
        if let Some(adapter) = message.strip_prefix("Selected GPU adapter: ") {
            *ADAPTER.lock().unwrap() = Some(adapter.to_string());
        }
        eprintln!(
            "[{:>8.1}ms {:<5} {}] {}",
            self.start.elapsed().as_secs_f64() * 1e3,
            record.level(),
            record.target(),
            message
        );
    }

    fn flush(&self) {}
}

/// Installs the logger once per process. `S3_LOG=debug|info|warn` (default warn; wgpu adapter info
/// lines always pass).
pub fn init_logging() {
    if log::set_logger(&*LOGGER).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

/// `"<adapter name>" (<backend>)` as logged by gpui_renderer_wgpu, once a renderer exists.
pub fn selected_adapter() -> Option<String> {
    ADAPTER.lock().unwrap().clone()
}

/// `VmRSS` of this process in KiB.
pub fn rss_kib() -> u64 {
    status_field("/proc/self/status", "VmRSS:").unwrap_or(0)
}

/// `rss_kib`, `anon_kib` (heap, GPU staging, atlases), `file_kib` (mapped binaries/libs touched).
pub fn mem_fields() -> [(&'static str, String); 3] {
    let field = |key| status_field("/proc/self/status", key).unwrap_or(0).to_string();
    [
        ("rss_kib", field("VmRSS:")),
        ("anon_kib", field("RssAnon:")),
        ("file_kib", field("RssFile:")),
    ]
}

pub fn status_field(path: &str, key: &str) -> Option<u64> {
    let status = std::fs::read_to_string(path).ok()?;
    status
        .lines()
        .find_map(|line| line.strip_prefix(key))
        .and_then(|rest| rest.split_whitespace().next()?.parse().ok())
}

/// Open file descriptors pointing at GPU device nodes (`/dev/dxg`, `/dev/dri/*`).
pub fn gpu_fds() -> usize {
    std::fs::read_dir("/proc/self/fd")
        .map(|dir| {
            dir.filter_map(|entry| std::fs::read_link(entry.ok()?.path()).ok())
                .filter(|target| {
                    let target = target.to_string_lossy();
                    target.starts_with("/dev/dxg") || target.starts_with("/dev/dri")
                })
                .count()
        })
        .unwrap_or(0)
}

/// Per-thread `(comm, voluntary + nonvoluntary context switches)` keyed by tid.
pub fn thread_switches() -> std::collections::BTreeMap<u32, (String, u64)> {
    let mut map = std::collections::BTreeMap::new();
    let Ok(dir) = std::fs::read_dir("/proc/self/task") else {
        return map;
    };
    for entry in dir.flatten() {
        let Some(tid) = entry.file_name().to_str().and_then(|s| s.parse().ok()) else {
            continue;
        };
        let base = entry.path();
        let status = base.join("status");
        let status = status.to_string_lossy();
        let switches = status_field(&status, "voluntary_ctxt_switches:").unwrap_or(0)
            + status_field(&status, "nonvoluntary_ctxt_switches:").unwrap_or(0);
        let comm = std::fs::read_to_string(base.join("comm")).unwrap_or_default();
        map.insert(tid, (comm.trim().replace(' ', "_"), switches));
    }
    map
}

/// Wakeups between two `thread_switches` samples: total, and the busiest threads as
/// `comm:count,...`. Threads created in between count from 0; threads that exited are not counted.
pub fn switch_delta(
    before: &std::collections::BTreeMap<u32, (String, u64)>,
    after: &std::collections::BTreeMap<u32, (String, u64)>,
) -> (u64, String) {
    let mut per: Vec<(String, u64)> = after
        .iter()
        .map(|(tid, (comm, n))| {
            let base = before.get(tid).map_or(0, |(_, b)| *b);
            (comm.clone(), n.saturating_sub(base))
        })
        .filter(|(_, n)| *n > 0)
        .collect();
    per.sort_by(|a, b| b.1.cmp(&a.1));
    let total = per.iter().map(|(_, n)| n).sum();
    let top = per
        .iter()
        .take(6)
        .map(|(comm, n)| format!("{comm}:{n}"))
        .collect::<Vec<_>>()
        .join(",");
    (total, if top.is_empty() { "-".into() } else { top })
}

pub fn thread_count() -> u64 {
    status_field("/proc/self/status", "Threads:").unwrap_or(0)
}

/// Returns unused heap pages to the OS (glibc), as a tray-only app would after closing its window.
pub fn malloc_trim() {
    // SAFETY: malloc_trim has no preconditions; it only releases free heap memory.
    unsafe {
        libc::malloc_trim(0);
    }
}

/// Percentile of `values` (sorted copy), `p` in 0..=100, nearest-rank.
pub fn percentile(values: &[f64], p: f64) -> f64 {
    if values.is_empty() {
        return f64::NAN;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let rank = ((p / 100.0) * sorted.len() as f64).ceil().max(1.0) as usize;
    sorted[rank.min(sorted.len()) - 1]
}

/// Where a mapping's resident pages come from (`/proc/self/smaps` pathname).
fn smaps_category(path: &str, exe: &str) -> &'static str {
    if path.is_empty() || path.starts_with('[') {
        "anon_maps" // heap, stacks, anonymous mmaps
    } else if path.contains("memfd:") || path.starts_with("/dev/shm") || path.starts_with("/SYSV") {
        "gpu_shm" // mesa-shared / allocation memfds: swapchain, staging and texture memory of the CPU device
    } else if path.contains("libLLVM") {
        "llvm"
    } else if path.contains("nvidia") || path.contains("libnvwgf") || path.contains("libdxcore") || path.contains("libd3d12") || path.starts_with("/usr/lib/wsl") || path.starts_with("/dev/dxg") {
        "nvidia_d3d12"
    } else if path.contains("libvulkan_") || path.contains("libgallium") || path.contains("/dri/") || path.contains("libEGL_mesa") || path.contains("libGLX_mesa") || path.contains("libglapi") {
        "mesa"
    } else if path == exe {
        "binary"
    } else {
        "libs"
    }
}

/// RSS by origin from `/proc/self/smaps` plus the `smaps_rollup` totals, in KiB: one
/// `S3 smaps` line (per category `rss/anon`) and one `S3 smaps-top` line (largest mappings).
pub fn smaps_report(phase: &str) {
    let exe = std::fs::read_link("/proc/self/exe").map(|p| p.display().to_string()).unwrap_or_default();
    let smaps = std::fs::read_to_string("/proc/self/smaps").unwrap_or_default();
    let mut categories: std::collections::BTreeMap<&str, (u64, u64)> = Default::default();
    let mut by_path: std::collections::HashMap<String, u64> = Default::default();
    let mut path = String::new();
    for line in smaps.lines() {
        let mut fields = line.split_whitespace();
        let Some(first) = fields.next() else { continue };
        if !first.ends_with(':') {
            // Mapping header: address perms offset dev inode [pathname...]
            path = fields.skip(4).collect::<Vec<_>>().join(" ");
            continue;
        }
        let value: u64 = fields.next().and_then(|v| v.parse().ok()).unwrap_or(0);
        let category = smaps_category(&path, &exe);
        match first {
            "Rss:" => {
                categories.entry(category).or_default().0 += value;
                let name = path.rsplit('/').next().unwrap_or("").to_string();
                *by_path.entry(if name.is_empty() { "[anon]".into() } else { name }).or_default() += value;
            }
            "Anonymous:" => categories.entry(category).or_default().1 += value,
            _ => {}
        }
    }
    let rollup = |key| status_field("/proc/self/smaps_rollup", key).unwrap_or(0).to_string();
    let mut fields: Vec<(&str, String)> = vec![
        ("phase", phase.to_string()),
        ("rss", rollup("Rss:")),
        ("pss", rollup("Pss:")),
        ("pss_anon", rollup("Pss_Anon:")),
        ("pss_file", rollup("Pss_File:")),
        ("pss_shmem", rollup("Pss_Shmem:")),
        ("private", (status_field("/proc/self/smaps_rollup", "Private_Clean:").unwrap_or(0) + status_field("/proc/self/smaps_rollup", "Private_Dirty:").unwrap_or(0)).to_string()),
        ("anon_total", rollup("Anonymous:")),
    ];
    for (category, (rss, anon)) in &categories {
        fields.push((category, format!("{rss}/{anon}")));
    }
    report("smaps", &fields);
    let mut top: Vec<_> = by_path.into_iter().collect();
    top.sort_by(|a, b| b.1.cmp(&a.1));
    let top = top.iter().take(10).map(|(name, kib)| format!("{}:{kib}", name.replace(' ', "_"))).collect::<Vec<_>>().join(",");
    report("smaps-top", &[("phase", phase.to_string()), ("top", top)]);
}

/// `report` with the RSS breakdown appended.
pub fn report_mem(kind: &str, fields: &[(&str, String)]) {
    let mut all = fields.to_vec();
    all.extend(mem_fields());
    report(kind, &all);
}

/// One `S3 key=value ...` line for the runner to grep.
pub fn report(kind: &str, fields: &[(&str, String)]) {
    let mut line = format!("S3 {kind}");
    for (key, value) in fields {
        let _ = write!(line, " {key}={value}");
    }
    println!("{line}");
}
