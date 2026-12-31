//! Backends, the deterministic driver and `Shot` (TEST-PLAN §2.5).

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use gpui::{
    AnyWindowHandle, App, Bounds, DevicePixels, Entity, Font, FontId, Global, HeadlessAppContext, HeadlessAtlas,
    PlatformAtlas, PlatformHeadlessRenderer, Render, RenderGlyphParams, ScaledPixels, Scene, Size, SpriteAnimationId,
    Window, px, size,
};
use image::RgbaImage;
use zookeepr_app::ui::test_ids::{UiIconRecord, UiIdRecord, UiIds};

use super::{
    env_var,
    ids::{IconBox, IdBox, Rect},
    logger,
    scenario::Fixture,
    scenes,
};

/// `ZOOKEEPR_TEST_UI_BACKEND=auto|gpu-headless|gpu-native-hidden|no-gpu`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Backend {
    /// `HeadlessAppContext` + [`headless_renderer`] (wgpu: Linux, lavapipe/llvmpipe in CI; Windows, D3D12 or
    /// Vulkan, only when chosen explicitly).
    GpuHeadless,
    /// Real platform window, `show: false` (Windows WARP / macOS). Not available on Linux.
    GpuNativeHidden,
    /// No renderer: layout, interact, text, a11y and perf run; pixel methods report `skipped(backend)`.
    NoGpu,
}

impl Backend {
    pub fn name(self) -> &'static str {
        match self {
            Backend::GpuHeadless => "gpu-headless",
            Backend::GpuNativeHidden => "gpu-native-hidden",
            Backend::NoGpu => "no-gpu",
        }
    }

    pub fn parse(value: &str) -> Option<Option<Backend>> {
        match value {
            "auto" => Some(None),
            "gpu-headless" => Some(Some(Backend::GpuHeadless)),
            "gpu-native-hidden" => Some(Some(Backend::GpuNativeHidden)),
            "no-gpu" => Some(Some(Backend::NoGpu)),
            _ => None,
        }
    }

    pub fn has_pixels(self) -> bool {
        self != Backend::NoGpu
    }

    /// The backend for this run: the variable when set, else `auto` (a GPU headless renderer when one can be
    /// created, else `no-gpu`). Decided once per test binary.
    pub fn selected() -> Backend {
        static SELECTED: LazyLock<Backend> = LazyLock::new(|| {
            // The `auto` probe creates the cached GPU device, which logs the adapter line once.
            logger::init();
            let value = env_var("ZOOKEEPR_TEST_UI_BACKEND").unwrap_or_else(|| "auto".into());
            let choice = Backend::parse(&value).unwrap_or_else(|| {
                panic!("ZOOKEEPR_TEST_UI_BACKEND={value}: expected auto|gpu-headless|gpu-native-hidden|no-gpu")
            });
            choice.unwrap_or_else(|| match gpui_platform::current_headless_renderer() {
                Ok(Some(_)) => Backend::GpuHeadless,
                Ok(None) | Err(_) => Backend::NoGpu,
            })
        });
        *SELECTED
    }
}

/// A `gpu-headless` renderer, kept across contexts by its [`Kit`].
type Renderer = Box<dyn PlatformHeadlessRenderer + Send>;

/// The `gpu-headless` renderer: wgpu's headless renderer, which is GPUI's for Linux. GPUI has none for Windows,
/// where the harness builds the same one, so `ZOOKEEPR_TEST_UI_BACKEND=gpu-headless` runs the pixel probes natively
/// there (DirectWrite text); `auto` stays `no-gpu` on Windows, as CI runs it.
fn headless_renderer() -> gpui::Result<Renderer> {
    #[cfg(any(target_os = "linux", windows))]
    {
        Ok(Box::new(gpui_renderer_wgpu::WgpuHeadlessRenderer::new()?))
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        Err(std::io::Error::other("gpu-headless: the harness renders with wgpu on Linux and Windows only").into())
    }
}

/// Environment that changes glyph rasterization or adapter choice; it must be unset (TEST-PLAN §1.2 rule 3).
/// The `just ui-*` recipes unset it; a direct `cargo test` with any of them set fails here.
pub const PINNED_ENV: [&str; 4] = [
    "GPUI_FONTS_GAMMA",
    "GPUI_FONTS_GRAYSCALE_ENHANCED_CONTRAST",
    "GPUI_FONTS_SUBPIXEL_ENHANCED_CONTRAST",
    "GPUI_DEVICE_ID",
];

/// Set by `just ui-frames`: its frame times are taken on the adapter `GPUI_DEVICE_ID` names (WARP on Windows), not
/// compared with goldens, so that one pinned variable may choose the adapter.
static DEVICE_CHOICE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Lets `GPUI_DEVICE_ID` choose the adapter in this process ([`DEVICE_CHOICE`]).
pub fn allow_device_choice() {
    DEVICE_CHOICE.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// The family `.SystemUIFont` names in a text system without system fonts.
const EMBEDDED_UI_FONT: &str = "Geist";

/// The embedded fonts alone; under [`super::text::with_system_fonts`] the production text system instead, with
/// system font discovery on (as `gpui_platform_linux` builds it), for AC-TYPE-07.
#[cfg(target_os = "linux")]
pub fn platform_text_system() -> Arc<dyn gpui::PlatformTextSystem> {
    if super::text::system_fonts() {
        return Arc::new(gpui_renderer_wgpu::CosmicTextSystem::new("IBM Plex Sans"));
    }
    Arc::new(gpui_renderer_wgpu::CosmicTextSystem::new_without_system_fonts(
        EMBEDDED_UI_FONT,
    ))
}

/// The headless Windows platform has a no-op text system (fixed advances, no missing glyphs): DirectWrite over the
/// embedded fonts alone instead (a `PATCHES.md` patch). Under [`super::text::with_system_fonts`], the production
/// platform's DirectWrite with the system collection.
#[cfg(windows)]
pub fn platform_text_system() -> Arc<dyn gpui::PlatformTextSystem> {
    if super::text::system_fonts() {
        return gpui_platform::current_platform(false).text_system();
    }
    Arc::new(
        gpui_platform_windows::DirectWriteTextSystem::new_without_system_fonts(EMBEDDED_UI_FONT)
            .unwrap_or_else(|e| panic!("DirectWrite text system: {e:#}")),
    )
}

#[cfg(not(any(target_os = "linux", windows)))]
pub fn platform_text_system() -> Arc<dyn gpui::PlatformTextSystem> {
    gpui_platform::current_platform(true).text_system()
}

/// A text system, its fonts loaded, with the renderers and the `no-gpu` atlas built on it, which one context after
/// another reuses (TEST-PLAN §8 budgets): a fresh context would parse every font again and build a renderer's
/// pipelines per window (tens of ms on lavapipe). An atlas keys its glyphs by the text system's font ids, so a
/// kit's renderers and atlas serve only contexts on the kit's own text system; one context holds a kit at a time,
/// so missing-glyph reports never reach another context.
struct Kit {
    text: Arc<dyn gpui::PlatformTextSystem>,
    /// Built under [`super::text::with_system_fonts`].
    system_fonts: bool,
    /// Renderers of dropped windows, their pipelines built.
    renderers: Arc<Mutex<Vec<Renderer>>>,
    /// The atlas of every window without a renderer (`no-gpu` rasterises the glyphs all the same): it keeps them,
    /// since nothing is drawn from it.
    atlas: Arc<HeadlessAtlas>,
    /// Every descriptor the text system resolved to each font id, in any context.
    fonts: Mutex<HashMap<FontId, Vec<Font>>>,
    /// The raster bounds and the raster of every glyph drawn in any context: the text system hints and rasterises a
    /// glyph for either, and a fresh context, whose own caches are empty, asks for each one again.
    glyph_bounds: Glyphs<Bounds<DevicePixels>>,
    glyph_rasters: Glyphs<(Size<DevicePixels>, Vec<u8>)>,
}

/// What a text system worked out per glyph.
type Glyphs<T> = Mutex<HashMap<RenderGlyphParams, T>>;

/// The entry of `params`, `make` the first time.
fn once<T: Clone>(
    glyphs: &Glyphs<T>,
    params: &RenderGlyphParams,
    make: impl FnOnce() -> gpui::Result<T>,
) -> gpui::Result<T> {
    if let Some(made) = lock(glyphs).get(params) {
        return Ok(made.clone());
    }
    let made = make()?;
    lock(glyphs).insert(params.clone(), made.clone());
    Ok(made)
}

/// Kits no context holds.
static KITS: Mutex<Vec<Kit>> = Mutex::new(Vec::new());

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A context's [`Kit`], idle again once the context's text system is dropped.
pub struct Lease(Option<Kit>);

impl Lease {
    /// An idle kit of this thread's font set (embedded only, or the system's too), or a new one.
    pub fn take() -> Lease {
        let system_fonts = super::text::system_fonts();
        let idle = {
            let mut kits = lock(&KITS);
            let at = kits.iter().position(|kit| kit.system_fonts == system_fonts);
            at.map(|at| kits.swap_remove(at))
        };
        let kit = idle.unwrap_or_else(|| {
            let text = platform_text_system();
            text.add_fonts(super::fonts::embedded())
                .unwrap_or_else(|e| panic!("embedded fonts: {e}"));
            Kit {
                text,
                system_fonts,
                renderers: Arc::default(),
                atlas: Arc::default(),
                fonts: Mutex::default(),
                glyph_bounds: Mutex::default(),
                glyph_rasters: Mutex::default(),
            }
        });
        // The context taking it installs its own sink.
        kit.text.set_missing_glyph_sink(None);
        Lease(Some(kit))
    }

    fn kit(&self) -> &Kit {
        self.0.as_ref().expect("a lease holds its kit until dropped")
    }

    /// Every descriptor the kit's text system resolved to each font id (the `text` method's recorder logs them).
    pub fn fonts(&self) -> MutexGuard<'_, HashMap<FontId, Vec<Font>>> {
        lock(&self.kit().fonts)
    }

    /// The raster bounds of a glyph, measured once per kit.
    pub fn glyph_bounds(&self, params: &RenderGlyphParams) -> gpui::Result<Bounds<DevicePixels>> {
        let kit = self.kit();
        once(&kit.glyph_bounds, params, || kit.text.glyph_raster_bounds(params))
    }

    /// A glyph's raster over its own [`Lease::glyph_bounds`], made once per kit.
    pub fn glyph_raster(
        &self,
        params: &RenderGlyphParams,
        bounds: Bounds<DevicePixels>,
    ) -> gpui::Result<(Size<DevicePixels>, Vec<u8>)> {
        let kit = self.kit();
        once(&kit.glyph_rasters, params, || kit.text.rasterize_glyph(params, bounds))
    }

    /// The family a descriptor resolves to: `.SystemUIFont` is [`EMBEDDED_UI_FONT`] in a kit without system
    /// fonts. (With them it is the platform's UI font, which the app never requests by name.)
    pub fn family<'f>(&self, font: &'f Font) -> &'f str {
        match font.family.as_ref() {
            ".SystemUIFont" if !self.kit().system_fonts => EMBEDDED_UI_FONT,
            family => family,
        }
    }
}

impl std::ops::Deref for Lease {
    type Target = dyn gpui::PlatformTextSystem;

    fn deref(&self) -> &Self::Target {
        &*self.kit().text
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(kit) = self.0.take() {
            lock(&KITS).push(kit);
        }
    }
}

/// A deterministic app context with one open window.
pub struct Driver {
    pub cx: HeadlessAppContext,
    pub window: AnyWindowHandle,
    pub backend: Backend,
    pub scenario: String,
    pub scale: f32,
    pub logical: (f32, f32),
    /// Graphemes reported by `on_missing_glyphs`.
    pub missing: Rc<RefCell<Vec<String>>>,
    /// `cx.notify()` calls on the root view (TEST-PLAN §3.7 render counter).
    pub root_notifies: Rc<Cell<u64>>,
    /// The FakeCore the root is connected to (scenarios on `app-root` with a data base).
    pub core: Option<super::fake_core::Connected>,
    /// What moves is seen frame by frame, not at its end ([`Driver::slides`]).
    pub by_frame: bool,
}

/// The fixtures' `[clock] now`: 2026-12-13T14:32:00Z.
pub fn fixture_now() -> std::time::SystemTime {
    std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_797_172_320)
}

/// A glyph a frame drew: its device-px bounds (the platform's raster bounds where the window placed them) and
/// whether it is a colour glyph (an emoji, drawn in its own colours).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphSprite {
    pub bounds: Bounds<ScaledPixels>,
    pub colour: bool,
    /// The window moves the sprite before each present (`Svg::with_timed_transformation`) without a redraw.
    pub animated: bool,
}

/// The glyph sprites of the last frame read back, on every backend (`no-gpu` too: the glyphs are rasterised for
/// the scene whether or not a GPU draws it).
#[derive(Clone, Default)]
struct GlyphLog(Rc<RefCell<Vec<GlyphSprite>>>);

impl Global for GlyphLog {}

/// The backend's renderer (`None` on `no-gpu`) behind a recorder of each read-back scene's glyph sprites.
struct GlyphRecorder {
    inner: Option<Renderer>,
    /// Where `inner` goes back when the window is dropped: its kit's idle renderers.
    idle: Arc<Mutex<Vec<Renderer>>>,
    /// The atlas a window without a renderer gets.
    atlas: Arc<dyn PlatformAtlas>,
    log: GlyphLog,
}

impl Drop for GlyphRecorder {
    fn drop(&mut self) {
        if let Some(inner) = self.inner.take() {
            lock(&self.idle).push(inner);
        }
    }
}

impl PlatformHeadlessRenderer for GlyphRecorder {
    fn render_scene_to_image(&mut self, scene: &Scene, size: Size<DevicePixels>) -> gpui::Result<RgbaImage> {
        let mono = scene
            .monochrome_sprites
            .iter()
            .map(|s| (s.bounds, false, s.animation != SpriteAnimationId::NONE));
        let subpixel = scene.subpixel_sprites.iter().map(|s| (s.bounds, false, false));
        let colour = scene.polychrome_sprites.iter().map(|s| (s.bounds, true, false));
        *self.log.0.borrow_mut() = mono
            .chain(subpixel)
            .chain(colour)
            .map(|(bounds, colour, animated)| GlyphSprite {
                bounds,
                colour,
                animated,
            })
            .collect();
        match &mut self.inner {
            Some(inner) => inner.render_scene_to_image(scene, size),
            None => Err(std::io::Error::other("no-gpu: no renderer").into()),
        }
    }

    /// A frame whose pixels nobody reads is not rasterized: what a test sees of pixels comes from
    /// `render_scene_to_image`. On a software renderer each such frame cost some 15 ms of every core.
    fn render_scene(&mut self, _scene: &Scene, _size: Size<DevicePixels>) -> gpui::Result<()> {
        Ok(())
    }

    fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        match &self.inner {
            Some(inner) => inner.sprite_atlas(),
            None => self.atlas.clone(),
        }
    }
}

/// Creates the deterministic context: embedded fonts only, a missing-glyph sink, the backend's renderer (behind
/// the glyph recorder), all on a [`Kit`] it holds until dropped, and the app clock at [`fixture_now`].
pub fn new_context(backend: Backend) -> (HeadlessAppContext, Rc<RefCell<Vec<String>>>) {
    logger::init();
    // The app starts itself to draw an SVG or a PDF; here that is another program.
    zookeepr_app::apart::set_program(env!("CARGO_BIN_EXE_zookeepr-app").into());
    let chosen = DEVICE_CHOICE.load(std::sync::atomic::Ordering::Relaxed);
    let set: Vec<&str> = PINNED_ENV
        .iter()
        .copied()
        .filter(|key| std::env::var_os(key).is_some() && !(chosen && *key == "GPUI_DEVICE_ID"))
        .collect();
    assert!(
        set.is_empty(),
        "unset {set:?} before running the UI suite (TEST-PLAN §1.2 rule 3; `just ui-test` does)"
    );
    let gpu = match backend {
        Backend::GpuHeadless => true,
        Backend::NoGpu => false,
        Backend::GpuNativeHidden => panic!(
            "gpu-native-hidden is the Windows/macOS pixel backend (TEST-PLAN §1.1 fallback 1, MAN-WARP); \
             use gpu-headless or no-gpu on {}",
            std::env::consts::OS
        ),
    };
    let lease = Lease::take();
    let (idle, atlas) = (lease.kit().renderers.clone(), lease.kit().atlas.clone());
    // Every shaped line goes through the recorder of the `text` method (TEST-PLAN §3.8).
    let recorder = Arc::new(super::text::Recorder::new(lease));
    let text_system: Arc<dyn gpui::PlatformTextSystem> = recorder.clone();
    let log = GlyphLog::default();
    let glyphs = log.clone();
    let mut cx = HeadlessAppContext::with_platform(text_system, Arc::new(zookeepr_app::ui::icons::Assets), move || {
        let inner = if gpu {
            let reused = lock(&idle).pop();
            Some(match reused {
                // A window's frame starts from an empty atlas, as a new renderer's does: a rotated sprite samples
                // past its tile, so the tiles of earlier windows would bleed into it.
                Some(renderer) => {
                    renderer.sprite_atlas().remove_where(&mut |_| true);
                    renderer
                }
                None => headless_renderer()?,
            })
        } else {
            None
        };
        Ok(Some(Box::new(GlyphRecorder {
            inner,
            idle: idle.clone(),
            atlas: atlas.clone(),
            log: glyphs.clone(),
        })))
    });
    // Real threads wake the app's tasks (the cores' readers, the connect watchdogs, the test-block bridges). On a
    // scheduler that never allowed parking, each such wake symbolizes a backtrace while holding the scheduler's lock
    // (for a "not deterministic" note only `#[gpui::test]` reads), and the test thread waits for that lock: on
    // Windows this cost the suite a sixth of its time. Parking itself stays forbidden: idle time still jumps to the
    // next timer.
    cx.allow_parking();
    cx.forbid_parking();
    let missing: Rc<RefCell<Vec<String>>> = Rc::default();
    let sink = missing.clone();
    cx.update(move |cx: &mut App| {
        cx.set_global(super::text::TextLog(recorder));
        cx.set_global(log);
        // The app's injected clock starts at the fixtures' `[clock] now`, so every age reads as in FIXTURES.
        assert!(
            zookeepr_app::ui::clock::WallClock::set_test_now(cx, fixture_now()),
            "the harness runs on the test dispatcher"
        );
        // The fixtures' reset times read in UTC ("resets Thu 09:00"), whatever the machine's zone.
        zookeepr_app::ui::clock::set_test_zone(cx, 0);
        // The version on the settings page: no picture follows the version, the build or the computer.
        zookeepr_app::ui::about::set_test_own(
            cx,
            zookeepr_app::vm::about::Own {
                version: "0.1.0-alpha.3".into(),
                build: Some("583a4657".into()),
                system: zookeepr_app::vm::about::windows(Some("26100")),
            },
        );
        cx.on_missing_glyphs(move |glyphs, _| {
            sink.borrow_mut()
                .extend(glyphs.iter().map(|g| g.grapheme().to_string()));
        })
        .detach();
    });
    (cx, missing)
}

impl Driver {
    /// Opens the fixture's scene at `scale`.
    pub fn open(fixture: &Fixture, scale: f32, size: Option<(f32, f32)>, backend: Backend) -> Driver {
        let t = std::time::Instant::now();
        let (mut cx, missing) = new_context(backend);
        eprintln!("PERF context {:?}", t.elapsed());
        let logical = scenes::logical_size(fixture, size, &cx);
        let root_notifies = Rc::new(Cell::new(0));
        let window = scenes::open(fixture, logical, &mut cx, root_notifies.clone());
        eprintln!("PERF scene {:?}", t.elapsed());
        Driver::from_parts(cx, window, backend, fixture, scale, logical, missing, root_notifies)
    }

    /// A driver over a context and window opened by the caller (harness self-tests open their own scenes).
    /// Sets the window's scale: the TestWindow default is 2.0 (TEST-PLAN §1.2 rule 2).
    #[allow(clippy::too_many_arguments)]
    pub fn from_parts(
        mut cx: HeadlessAppContext,
        window: AnyWindowHandle,
        backend: Backend,
        fixture: &Fixture,
        scale: f32,
        logical: (f32, f32),
        missing: Rc<RefCell<Vec<String>>>,
        root_notifies: Rc<Cell<u64>>,
    ) -> Driver {
        cx.simulate_window_scale_factor_change(window, scale);
        cx.run_until_parked();
        Driver {
            cx,
            window,
            backend,
            scenario: fixture.id.clone(),
            scale,
            logical,
            missing,
            root_notifies,
            core: None,
            by_frame: false,
        }
    }

    /// Opens `build`'s view in a window of `logical` size and counts its notifies.
    pub fn open_view<V: Render + 'static>(
        cx: &mut HeadlessAppContext,
        logical: (f32, f32),
        notifies: Rc<Cell<u64>>,
        build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
    ) -> AnyWindowHandle {
        let mut root = None;
        let handle = cx
            .open_window(size(px(logical.0), px(logical.1)), |window, cx| {
                let entity = build(window, cx);
                root = Some(entity.clone());
                entity
            })
            .unwrap_or_else(|e| panic!("open_window: {e:#}"));
        if let Some(root) = root {
            cx.update(|cx| {
                cx.observe(&root, move |_, _| notifies.set(notifies.get() + 1)).detach();
            });
        }
        handle.into()
    }

    /// Moves the fake clock (timers due by then become ready) and runs until parked.
    pub fn advance(&mut self, by: Duration) {
        self.cx.advance_clock(by);
        self.cx.run_until_parked();
    }

    /// Advances the fake clock to the next pending timer; false when no timer is armed.
    pub fn advance_to_next_timer(&mut self) -> bool {
        let fired = self
            .cx
            .background_executor()
            .dispatcher()
            .as_test()
            .map(|dispatcher| dispatcher.advance_clock_to_next_timer())
            .unwrap_or(false);
        self.cx.run_until_parked();
        fired
    }

    /// Open windows in this context.
    pub fn window_count(&mut self) -> usize {
        self.cx.update(|cx| cx.windows().len())
    }

    /// Closes the scenario window the way the caption × does (`Window::remove_window`).
    pub fn close_window(&mut self) {
        // The window may already be gone; a closed window is the state this step asks for.
        let _ = self
            .cx
            .update_window(self.window, |_, window, _| window.remove_window());
        self.cx.run_until_parked();
    }

    fn device_size(&self) -> (u32, u32) {
        (
            (self.logical.0 * self.scale).round() as u32,
            (self.logical.1 * self.scale).round() as u32,
        )
    }

    /// The glyphs of a frame drawn now ([`GlyphSprite`]), on every backend.
    pub fn glyph_sprites(&mut self) -> Vec<GlyphSprite> {
        self.cx.run_until_parked();
        self.cx
            .update_window(self.window, |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
                // `no-gpu` has nothing to read back; the recorder saw the scene before saying so.
                let _ = window.render_to_image();
            })
            .unwrap_or_else(|e| panic!("draw {}: {e:#}", self.scenario));
        self.cx.update(|cx| cx.global::<GlyphLog>().0.borrow().clone())
    }

    /// Runs until parked and lays out and paints one frame without reading it back (lets views fit their bounds).
    pub fn frame(&mut self) {
        self.cx.run_until_parked();
        self.draw(false);
    }

    fn draw(&mut self, readback: bool) -> (Vec<UiIdRecord>, Vec<UiIconRecord>, Option<RgbaImage>) {
        let pixels = readback && self.backend.has_pixels();
        self.cx
            .update_window(self.window, |_, window, cx| {
                UiIds::clear(cx);
                window.refresh();
                window.draw(cx).clear(cx);
                let ids = UiIds::take(cx);
                let icons = UiIds::take_icons(cx);
                let image = pixels.then(|| {
                    window
                        .render_to_image()
                        .unwrap_or_else(|e| panic!("render_to_image: {e:#}"))
                });
                (ids, icons, image)
            })
            .unwrap_or_else(|e| panic!("draw {}: {e:#}", self.scenario))
    }

    /// The frame the app drew last, read back without drawing one: what the window shows until the app itself asks
    /// for a redraw (the test platform draws a dirty window as soon as its effects settle).
    pub fn presented(&mut self) -> RgbaImage {
        self.cx.run_until_parked();
        assert!(
            self.backend.has_pixels(),
            "skipped(backend): {} has no pixels on {}",
            self.scenario,
            self.backend.name()
        );
        self.cx
            .update_window(self.window, |_, window, _| window.render_to_image())
            .unwrap_or_else(|e| panic!("presented {}: {e:#}", self.scenario))
            .unwrap_or_else(|e| panic!("render_to_image: {e:#}"))
    }

    /// The elements of a frame drawn now, none of its pixels: a [`Shot`] without an image. The software renderer
    /// takes tens of milliseconds of a case's budget for a frame nobody looks at.
    pub fn layout(&mut self) -> Shot {
        self.rest();
        let (records, icons, _) = self.draw(false);
        self.cx.run_until_parked();
        self.shot(records, icons, None, String::new())
    }

    /// [`Driver::layout`] with nothing run after the frame: what the app knows is what is drawn, whatever a real core sends
    /// meanwhile.
    pub fn layout_as_known(&mut self) -> Shot {
        self.rest();
        let (records, icons, _) = self.draw(false);
        self.shot(records, icons, None, String::new())
    }

    /// Where the pointer goes for `id`: its centre in a frame drawn now, before anything can move it.
    pub(super) fn aim(&mut self, id: &str) -> (f32, f32) {
        self.layout_as_known().bounds_of(id).center()
    }

    /// Runs until parked, draws one frame and reads it back (TEST-PLAN §2.5 steps 3-6).
    pub fn capture(&mut self) -> Shot {
        self.rest();
        let want = self.device_size();
        let (mut records, mut icons, mut image) = self.draw(true);
        // 0.3.0 has no rendered-frame-size guard: redraw once if the readback has a stale size.
        if image.as_ref().is_some_and(|image| image.dimensions() != want) {
            (records, icons, image) = self.draw(true);
        }
        if let Some(image) = &image {
            assert_eq!(
                image.dimensions(),
                want,
                "{}: readback size != round(logical × scale)",
                self.scenario
            );
        }
        // Missing-glyph reports arrive on the foreground executor.
        self.cx.run_until_parked();
        let adapter = if self.backend.has_pixels() {
            logger::adapter().unwrap_or_default()
        } else {
            String::new()
        };
        if let (Some(expected), true) = (env_var("ZOOKEEPR_TEST_UI_ADAPTER"), self.backend.has_pixels()) {
            assert!(
                logger::adapter_matches(&adapter, &expected),
                "adapter {adapter:?} does not match ZOOKEEPR_TEST_UI_ADAPTER={expected:?}"
            );
        }
        super::report::record_adapter(self.backend, &adapter);
        self.shot(records, icons, image, adapter)
    }

    fn shot(
        &mut self,
        records: Vec<UiIdRecord>,
        icons: Vec<UiIconRecord>,
        image: Option<RgbaImage>,
        adapter: String,
    ) -> Shot {
        let ids = IdBox::from_records(&self.scenario, records);
        let sprites = match image {
            Some(_) => self.cx.update(|cx| cx.global::<GlyphLog>().0.borrow().clone()),
            None => Vec::new(),
        };
        Shot {
            scenario: self.scenario.clone(),
            scale: self.scale,
            logical: self.logical,
            image,
            ids,
            icons: icons.into_iter().map(IconBox::from_record).collect(),
            sprites,
            missing_glyphs: self.missing.borrow().clone(),
            adapter,
            backend: self.backend,
            text: None,
            variant: String::new(),
        }
    }
}

/// One captured frame (TEST-PLAN §2.2).
#[derive(Clone, Debug)]
pub struct Shot {
    pub scenario: String,
    pub scale: f32,
    pub logical: (f32, f32),
    /// Device pixels; `None` on `no-gpu`.
    pub image: Option<RgbaImage>,
    pub ids: Vec<IdBox>,
    /// The chrome icons painted in the frame (`ui_icon`), in paint order.
    pub icons: Vec<IconBox>,
    /// The frame's glyph and icon sprites ([`GlyphSprite`]), where it painted text and icon ink; empty on `no-gpu`.
    pub sprites: Vec<GlyphSprite>,
    pub missing_glyphs: Vec<String>,
    pub adapter: String,
    pub backend: Backend,
    /// The frame's painted text (`text` method, TEST-PLAN §3.8); `Scenario::render` records it.
    pub text: Option<Arc<super::text::TextDump>>,
    /// Empty for the fixture's own frame; `~<size>`/`~<steps>` for a render at another window size or after
    /// scripted steps, so its dump never takes the place of the frame the report compares with the mockup.
    pub variant: String,
}

impl Shot {
    /// The image, or a panic that names the backend; pixel methods call it.
    pub fn pixels(&self) -> &RgbaImage {
        self.image.as_ref().unwrap_or_else(|| {
            panic!(
                "skipped(backend): {} has no pixels on {}",
                self.scenario,
                self.backend.name()
            )
        })
    }

    /// `<scenario><variant>@<scale>.png`, the name goldens and shot dumps use.
    pub fn file_name(&self) -> String {
        format!("{}{}@{}.png", self.scenario, self.variant, scale_label(self.scale))
    }

    /// Writes the image into `dir` and returns the path; `None` without pixels.
    pub fn save(&self, dir: &Path) -> Option<PathBuf> {
        let image = self.image.as_ref()?;
        std::fs::create_dir_all(dir).unwrap_or_else(|e| panic!("create {}: {e}", dir.display()));
        let path = dir.join(self.file_name());
        image
            .save(&path)
            .unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
        Some(path)
    }

    /// Logical rect → device-pixel rect `(x0, y0, x1, y1)` (exclusive), clamped to the image.
    pub fn device_rect(&self, rect: Rect) -> (u32, u32, u32, u32) {
        let (w, h) = (
            (self.logical.0 * self.scale).round() as u32,
            (self.logical.1 * self.scale).round() as u32,
        );
        let clamp = |v: f32, max: u32| (v.max(0.0) as u32).min(max);
        (
            clamp((rect.x * self.scale).floor(), w),
            clamp((rect.y * self.scale).floor(), h),
            clamp(((rect.x + rect.w) * self.scale).ceil(), w),
            clamp(((rect.y + rect.h) * self.scale).ceil(), h),
        )
    }

    /// The whole window as a logical rect.
    pub fn window_rect(&self) -> Rect {
        Rect {
            x: 0.0,
            y: 0.0,
            w: self.logical.0,
            h: self.logical.1,
        }
    }
}

/// `1`, `1.25`, `1.5`, `2`.
pub fn scale_label(scale: f32) -> String {
    let text = format!("{scale:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}
