# zookeepr UI test plan

Status: planning, 2026-12-14. This plan turns `ACCEPTANCE.md` (the criteria) into automated tests that the implementation agent runs on its own work.
Order of authority: `docs/DECISIONS.md` → `docs/mockups/DESIGN-NOTES.md` → `docs/ui/ACCEPTANCE.md` / `docs/ui/ui-spec.toml` → this file → `docs/ui/FIXTURES.md`.

- **What is tested.** Every criterion `AC-<AREA>-<nn>` in `ACCEPTANCE.md` has one primary verification method (and at most one secondary). This file says how each method works, where its test lives, how strict it is, and how it runs in CI.
- **Values.** Tests never hard-code a colour, size, weight, timing or limit. They load them from `docs/ui/ui-spec.toml` (tables `[colors] [status] [swatches] [metrics] [type] [motion] [keys] [limits] [a11y] [icons] [copy]`). Harness tolerances live there too (`[limits]`, see §4).
- **Fixtures.** Every scenario is an ID from `FIXTURES.md`: a mockup PNG basename (`c3-main`, `f3-reuse`, …) or an extra `s-*` scenario. Each runs on the deterministic fixture defined there:
  - the mockups' sample data;
  - fixed clock `2026-12-13T14:32:00`, offset `+00:00`;
  - 1280×800 logical px at scale 1 unless stated;
  - a fake daemon: no real PTY, socket, network or home.

---

## 1. Research: testing GPUI 0.3 headlessly and deterministically

Sources were read on 2026-12-14.
- Crate sources were downloaded from crates.io and read locally: `gpui-0.3.0`, `gpui_platform-0.3.0`, `gpui_renderer_wgpu-0.3.0`, `gpui_renderer_d3d11-0.3.0`, `gpui_platform_windows-0.3.0`, `gpui_platform_linux-0.3.0`. File paths below are relative to each crate root.
- docs.rs builds `gpui` without `test-support`, so none of the test APIs appear there.

### 1.1 What official `gpui 0.3.0` provides (feature `test-support`)

| Need | API in 0.3.0 | Where |
|---|---|---|
| Deterministic app with **real GPU rendering** and readback | `HeadlessAppContext::with_platform(text_system, assets, renderer_factory)`; `open_window(size, …)`; `capture_screenshot(window) -> RgbaImage`; `update_window`; `run_until_parked`; `advance_clock`; `simulate_window_scale_factor_change` | `gpui-0.3.0/src/app/headless_app_context.rs` (gated `cfg(any(test, feature = "test-support"))` in `src/app.rs:74-75`) |
| Frame readback | `Window::render_to_image() -> anyhow::Result<RgbaImage>` (renders the last frame's `Scene` offscreen and does not present it) | `gpui-0.3.0/src/window.rs:3553-3557`, gated `test-support` |
| Painted primitives without rasterizing | `Window::painted_quads()`, `Window::painted_underlines()` | `gpui-0.3.0/src/window.rs:3570-3579` |
| Headless renderer factory | `gpui_platform::current_headless_renderer()`: wgpu on Linux, Metal on macOS, **`Ok(None)` on Windows** | `gpui_platform-0.3.0/src/gpui_platform.rs:109-128` |
| Keyboard and mouse input | `TestAppContext`/`VisualTestContext::simulate_keystrokes("ctrl-shift-p")`, `simulate_input`, `simulate_click`, `simulate_mouse_move`, `dispatch_action`; `TestApp` has the same helpers; on any window, `Window::dispatch_keystroke(Keystroke, cx)` and `Window::dispatch_event(PlatformInput, cx)` are public | `src/app/test_context.rs:634-1075`, `src/app/test_app.rs:404-510`, `src/window.rs:6563,6605` |
| Element bounds | `.debug_selector(|| id)` on interactive elements plus `VisualTestContext::debug_bounds(selector)`. Recorded only in debug builds with `test-support`; the map is `pub(crate)` on `Window`, so it can't be reached from `HeadlessAppContext` | `src/elements/div.rs:908-923`, `src/app/test_context.rs:1060-1065`, `src/window.rs:1069` |
| Real text shaping in a test platform | `TestAppContext::build_with_text_system(dispatcher, name, text_system)`; `HeadlessAppContext` always takes a text system | `src/app/test_context.rs:160-181` |
| Text system with **no system fonts** (Linux) | `gpui_renderer_wgpu::CosmicTextSystem::new_without_system_fonts(fallback)` (empty `fontdb`), then `add_fonts(embedded bytes)` | `gpui_renderer_wgpu-0.3.0/src/cosmic_text_system.rs:147-165`; docs: https://docs.rs/gpui_renderer_wgpu/0.3.0/gpui_renderer_wgpu/struct.CosmicTextSystem.html |
| Missing-glyph detection | `App::on_missing_glyphs(callback)` (a platform text-system sink) | `gpui-0.3.0/src/app.rs:2769`, `src/platform.rs:1674` |
| Fake time | `TestDispatcher` (seeded by `SEED`, default 0): `advance_clock`, `advance_clock_to_next_timer() -> bool`, `run_until_parked`, `tick` | `src/platform/test/dispatcher.rs:56-80`, `src/executor.rs:215-232` |
| Reduced motion | `App::reduce_motion()`, `App::set_reduce_motion(bool)` (refreshes windows). **No 0.3.0 platform crate reads the OS setting**, so zookeepr reads it and calls this setter | `src/app.rs:1518-1529`; grep of `gpui_platform_linux-0.3.0` / `gpui_platform_windows-0.3.0` finds no reduced-motion source |
| Accessibility tree | AccessKit: `.role(..)`, `.aria_label(..)`, `.accessibility_id(..)`, `.aria_keyshortcuts(..)`; `Window::debug_a11y_tree_json()`; `VisualTestContext::simulate_accessibility_activation()` | `src/elements/div.rs:1356-1400`, `src/window.rs:8027-8055`, `src/app/test_context.rs:1068`; guide: https://gpui.rs/docs/app/accessibility/ (AccessKit adapters for UIA on Windows and AT-SPI on Linux) |
| Scale factor | `TestWindow` starts at **scale 2.0**. Tests must set it explicitly | `src/platform/test/window.rs:166,283` |
| macOS-only visual context | `VisualTestAppContext` (real Metal and off-screen windows), `cfg(target_os = "macos")` only | `src/app.rs:80-81`, `src/app/visual_test_context.rs` |

**Conclusion.**
- **Linux needs no fork and no patch.** It uses `HeadlessAppContext` + `current_headless_renderer()` (a wgpu offscreen target; `Rgba8Unorm`/`Bgra8Unorm`, swizzled on readback) + `render_to_image()`.
- **Herdr's `render-to-image` feature and `render_current_to_image` exist only in its `gpui-pre` fork.** Herdr's `vendor/PATCHES.md` (G1, W1, L2) adds them to capture **live production windows** in release builds; tests don't need that.
- Herdr's `tests/shot_pixels.rs` uses exactly the official pattern above, which is our model:
  - `HeadlessAppContext::with_platform(current_platform(true).text_system(), Arc::new(()), current_headless_renderer)`;
  - `window.draw(cx)`, then `window.render_to_image()`;
  - exact pixel asserts at `(x * scale, y * scale)`.

  Its sprite tests (`src/sprites.rs:385-430`) and terminal tests (`src/terminal.rs:5000-5060`) compute probe coordinates from cell geometry the same way.

**Windows gap and fallback.** In 0.3.0, `current_headless_renderer()` returns `Ok(None)` on Windows.
- The real Windows window still implements `render_to_image` under `test-support`: `gpui_platform_windows-0.3.0/src/window.rs:1072-1077` → `gpui_renderer_d3d11-0.3.0/src/directx_renderer.rs:518`, which renders into the render target, copies it to a `D3D11_USAGE_STAGING` texture, maps it and converts BGRA→RGBA without presenting. It runs on whatever DXGI adapter is enumerated. On a GPU-less runner that is WARP ("Microsoft Basic Render Driver"); see https://learn.microsoft.com/en-us/windows/win32/direct3darticles/directx-warp.
- Upstream `main` (after the v0.3.0 tag) added `gpui_platform_windows::D3D11HeadlessRenderer` and returns it from `current_headless_renderer()`: https://github.com/zed-industries/gpui/blob/main/crates/gpui_platform/src/gpui_platform.rs (lines 118-130). Upstream's `crates/gpui_platform/tests/renderer.rs` reads pixels back on all three platforms with a channel `TOLERANCE` of 3.
- Order of fallbacks for the Windows pixel path. M0.S3 picks the first that works and records it in `docs/spikes/b-gpui.md`:
  1. **Native hidden window, no patch.** Open a real `WindowsPlatform` window with `show: false, focus: false` and capture with `Window::render_to_image()`. This is Herdr's `native()` path in `tests/shot_pixels.rs`. It runs the real event loop, so it is driven by our own fake clock (§2.4), not `TestDispatcher`.
  2. **A newer exact `gpui 0.3.y` pin** whose `current_headless_renderer()` returns `D3D11HeadlessRenderer`. This changes the D25 pin, so it needs a DECISIONS update.
  3. **Dev-only vendored backport** of `D3D11HeadlessRenderer` into `gpui_platform_windows`, recorded in root `PATCHES.md` as required by D25.

  If none works in CI (Herdr notes "Windows runners lack an interactive desktop" in `.github/workflows/ci.yml:161`), the Windows CI job runs every non-pixel method (§3) and the pixel methods run in the manual WARP VM checklist (§10, MAN-WARP).

**Linux software rendering in CI.**
- Herdr's CI installs `libvulkan-dev mesa-vulkan-drivers` and runs `shot_pixels` on hosted Ubuntu runners with no GPU. That is Mesa **lavapipe** (Vulkan on llvmpipe); see `/home/mojangplsfix/projects/_refs/herdr-app/.github/workflows/ci.yml:96-103,137-151`.
- `gpui_renderer_wgpu` creates its instance with `Backends::VULKAN | Backends::GL` (`src/wgpu_context.rs:492-498`). It logs `Selected GPU adapter: "<name>" (<backend>)` at info level (`:306`), and `GPUI_DEVICE_ID` filters adapters (`:327`).
- To force the GL path, disable Vulkan drivers with `VK_LOADER_DRIVERS_DISABLE='*'`, the same as `just wslg-soft` in ROADMAP M0.B4, and set `LIBGL_ALWAYS_SOFTWARE=1`. Mesa documents both env vars at https://docs.mesa3d.org/envvars.html, and llvmpipe at https://docs.mesa3d.org/drivers/llvmpipe.html.
- [INFERENCE] wgpu's GL backend can run headless through EGL surfaceless on Mesa. M0.S3 verifies it; if it can't, the GL job runs under Xvfb.

**Zed's own screenshot tests.**
- `crates/zed/src/visual_test_runner.rs` is macOS-only. It uses `VisualTestAppContext` and direct Metal texture readback, takes `UPDATE_BASELINE=1` to rewrite baselines, and passes when ≥ 99 % of pixels are "similar" (`MATCH_THRESHOLD = 0.99`, `compare_images`). It writes `<test>_diff.png` with mismatching pixels in red: https://github.com/zed-industries/zed/blob/main/crates/zed/src/visual_test_runner.rs.
- Zed later took visual tests out of CI behind a `visual-tests` feature (PR #53408, https://github.com/zed-industries/zed/pull/53408).

  Lessons we apply:
  - Whole-screen goldens are brittle as a gate. We gate on **probe/scan/layout** and keep goldens advisory until the user approves a baseline.
  - We use a much stricter golden threshold than 99 % (§4.6), because we compare against our own renders on a pinned software rasterizer, not across machines.

**Perceptual diff.** The golden method uses the pixelmatch algorithm: a YIQ colour delta with a threshold plus anti-aliasing detection (https://github.com/mapbox/pixelmatch, ISC). The ~150-line port lives in the harness, because PLAN asks for no new dependency without a stated reason.

**Contrast math.** WCAG 2.1 relative luminance and contrast ratio: https://www.w3.org/TR/WCAG21/#dfn-contrast-ratio. Targets: 1.4.3 for text, 1.4.11 for UI component boundaries and focus indicators.

### 1.2 Determinism rules (all scenarios)

1. **Fonts.** Only the embedded fonts: Geist, JetBrains Mono regular + italic, Symbols Nerd Font Mono.
   - Linux: `CosmicTextSystem::new_without_system_fonts("Geist")` + `add_fonts(fonts::EMBEDDED)`, through the same `fonts::register` function the app uses.
   - Windows: the native DirectWrite text system plus `add_fonts`, the same as the app.
   - The harness installs `cx.on_missing_glyphs(..)`. Any missing glyph fails the test, which proves no fallback font was used.
2. **Scale.** The harness always calls `simulate_window_scale_factor_change(window, scenario.scale)`, because the TestWindow default is 2.0. Default scale is 1.0; `s-scale-*` use 1.25, 1.5 and 2.0.
3. **Gamma and contrast env.** The harness clears `GPUI_FONTS_GAMMA`, `GPUI_FONTS_GRAYSCALE_ENHANCED_CONTRAST`, `GPUI_FONTS_SUBPIXEL_ENHANCED_CONTRAST` and `GPUI_DEVICE_ID` before the first context is created, and records them in the report.
4. **Scheduler.** `SEED=0` unless a test sweeps seeds. No real sleeps: the ROADMAP rule (no sleep over 100 ms) applies to test synchronization, and the UI harness synchronizes only through `run_until_parked()` and the fake clock, so it sleeps not at all. Real-time measurements are `bench` checks in the release `just perf` harness (§3.9), never UI tests.
5. **Clock.** Every time-dependent string ("2m", "3m ago", "resets in 2h 13m", spinner step) reads the injected `Clock` (§2.4), never `SystemTime::now()`.
6. **Isolation.** Each scenario gets a temp `ZOOKEEPR_HOME`: `ui.json` and `config.toml` come from the fixture, and nothing outside the temp dir is touched (D52).
7. **Data structures.** Anything rendered from a map iterates in a defined order (`BTreeMap` or an explicit sort key), so frames never depend on hash order.
8. **Adapter recorded.** The selected adapter and backend from the renderer log are in every report. Each CI job asserts its expected backend: `Vulkan` + `llvmpipe` (lavapipe), `Gl` + `llvmpipe`, or the WARP adapter name.

---

## 2. Harness architecture

### 2.1 Crate and module layout

```
crates/zookeepr-app/
├─ Cargo.toml
│    [features] ui-test = ["gpui/test-support", "gpui_platform/test-support"]
│    [[test]] name = "ui", path = "tests/ui/main.rs", required-features = ["ui-test"]
│    [target.'cfg(target_os = "linux")'.dev-dependencies] gpui_renderer_wgpu = { version = "=0.3.0", features = ["test-support"] }
├─ src/
│  ├─ ui/test_ids.rs        # ui_id() wrapper + id constructors (compiled always; records only with ui-test)
│  ├─ vm/*.rs               # pure view-models (tree rows, tab labels, usage text, ages, palette ranking; also attention.rs, reconnect.rs, mirror_lru.rs) → `unit` tests inline. In mutation scope, unlike `src/ui/**`
│  ├─ clock.rs              # Clock trait (SystemClock in prod)
│  ├─ platform_services.rs  # PlatformServices trait: tray, toasts, autostart, OS reduced motion, taskbar theme, title
│  ├─ timers.rs             # AppTimers facade: every app-owned timer/animation goes through it; counters under ui-test
│  └─ conn/transport.rs     # CoreTransport trait: `core connect` child in prod, in-memory pipe in tests
└─ tests/ui/
   ├─ main.rs               # declares modules; one test binary = one shared GPU device
   ├─ harness/
   │  ├─ mod.rs             # re-exports; Shot cache
   │  ├─ spec.rs            # Spec::load() → typed ui-spec.toml (colors, metrics, type, motion, keys, limits, a11y, icons, copy)
   │  ├─ fixture.rs         # FIXTURES → FakeCore state; loads tests/ui/fixtures/*.toml
   │  ├─ fake_core.rs       # FakeCore: scripted daemon per environment (§2.3)
   │  ├─ clock.rs           # FakeClock bound to TestDispatcher (§2.4)
   │  ├─ fake_platform.rs   # FakePlatformServices: records tray/toast/autostart/title calls
   │  ├─ scenario.rs        # Scenario builder (§2.2)
   │  ├─ render.rs          # render(&Scenario) -> Shot; backend selection (§2.5)
   │  ├─ ids.rs             # bounds_of(), ids_matching(), center_of()
   │  ├─ probe.rs           # probe_px, probe_rect, probe_text, probe_hairline
   │  ├─ text.rs            # RecordingTextSystem (wraps the platform text system), TextRun capture, shaped-line matching (§3.8)
   │  ├─ scan.rs            # scan_region(allowed), detectors (accent bar, hue, gradient, shadow)
   │  ├─ input.rs           # keys("ctrl-shift-p"), type_text, click(id), hover(id), wheel
   │  ├─ golden.rs          # golden(name, tol), pixelmatch port, cluster analysis
   │  ├─ contrast.rs        # WCAG luminance/contrast; measured contrast from a Shot
   │  ├─ a11y.rs            # a11y tree JSON parse; focus order walk
   │  ├─ perf.rs            # FrameCounter, TimerCounter, wakeup budget assertions
   │  └─ report.rs          # results.json + images for target/ui-report
   ├─ fixtures/             # base-c3.toml, base-f3.toml, scenarios/<id>.toml, screens/*.vt, icons/*.png|svg
   ├─ golden/
   │  ├─ linux/<scenario>@<scale>.png     # approved baselines (lavapipe), locked
   │  ├─ windows/<scenario>@<scale>.png   # optional, advisory
   │  ├─ pending/<platform>/…             # candidates from `just ui-golden-update` (gitignored)
   │  └─ APPROVALS.toml                   # scenario, platform, sha256, approved_by, date, decision ref
   ├─ QUARANTINE.toml       # empty by default (§8)
   └─ tok.rs type_.rs rail.rs panel.rs tree.rs tabs.rs term.rs stat.rs usage.rs
      pal.rs wt.rs modal.rs tray.rs key.rs a11y.rs state.rs perf.rs copy.rs smoke.rs
```

- **One test file per AC area.** Area → file: `TOK`→`tok.rs`, `TYPE`→`type_.rs`, `RAIL`→`rail.rs`, `PANEL`→`panel.rs`, `TREE`→`tree.rs`, `TABS`→`tabs.rs`, `TERM`→`term.rs`, `STAT`→`stat.rs`, `USAGE`→`usage.rs`, `PAL`→`pal.rs`, `WT`→`wt.rs`, `MODAL`→`modal.rs`, `TRAY`→`tray.rs`, `KEY`→`key.rs`, `A11Y`→`a11y.rs`, `STATE`→`state.rs`, `PERF`→`perf.rs`, `COPY`→`copy.rs`. `smoke.rs` holds the M0.S3 gate scenes.
- **Test names carry the AC id:** `fn ac_rail_03_selected_env_fill()`. One AC can have several test functions (`ac_rail_03_a…`, `ac_rail_03_b…`). One test function never covers two ACs.
- **Pure logic stays next to its code.**
  - View-models, age formatting, usage text, palette ranking, the notification rate limiter and keymap parsing are `unit` tests in `src/**` under `#[cfg(test)]`.
  - They are named the same way (`ac_usage_04_reset_text`) and are found by the coverage lint (§6).
- **Seams the implementation must provide** (they are the only test hooks; production code paths are otherwise the same):
  1. `Clock` (§2.4).
  2. `CoreTransport` per environment.
  3. `PlatformServices`.
  4. `AppTimers`.
  5. `fonts::register(&dyn PlatformTextSystem)`.
  6. `ui_id()` on every element named in §2.6.
  7. Pure `vm` functions.
  8. `ui_text(id, role, string)`: every chrome text run goes through it. It resolves the role from `[type.roles]` and paints with the role's family, size, weight and colour token. Under `ui-test` it records the run (§3.8); otherwise it is a plain styled text element.
  9. App-owned resource counters under `ui-test`: live windows, renderer handles and sprite/glyph atlases (AC-TRAY-01's model check).

  Without `ui-test`, `ui_id` adds a `debug_selector` in debug builds only and records nothing.

### 2.2 `Scenario` builder

```rust
let shot = Scenario::new("c3-filter")           // loads fixtures/base-c3.toml + scenarios/c3-filter.toml
    .size(1280., 800.).scale(1.0)                // defaults; FIXTURES may override
    .at("2026-12-13T14:32:00+00:00")             // FakeClock start (default from fixture)
    .focus(Focus::PanelFilter)                   // initial focus from fixture; explicit override allowed
    .step(|s| s.keys("ctrl-shift-s").type_text("log"))   // scripted input runs before capture
    .render();                                   // -> Shot (memoized by scenario id + steps hash)

shot.probe_px(shot.center_of("panel.tree.row:w_login"), spec.colors.bg);
shot.bounds_of("panel.filter").assert_height(spec.metrics.panel_filter_height);
shot.golden("c3-filter", Tol::from_spec(&spec));
```

- `Scenario::new(id)` refuses an id that has no fixture in `tests/ui/fixtures/scenarios/` (FIXTURES.md is the source).
- `.step()` runs inside the deterministic context. After each step the harness calls `run_until_parked()` and draws a frame.
- `Shot` holds:
  - `image: Option<RgbaImage>` (device px; `None` on no-GPU backends);
  - `scale`, `logical_size`;
  - `ids: UiIds` (id → logical bounds, z-order index, visible flag);
  - `a11y: Option<String>` (`debug_a11y_tree_json()` after `simulate_accessibility_activation()`);
  - `focus: FocusPath` (the focused `ui_id` chain);
  - `title: String` (window title);
  - `core_log: Vec<CoreRequest>` (FakeCore requests seen);
  - `platform_log: Vec<PlatformCall>` (FakePlatform calls);
  - `perf: PerfCounters`;
  - `text_runs: Vec<TextRun>`: every chrome run recorded by `ui_text` in the captured frame: `{ id, role, string, family, size, weight, color_token, bounds, visible }` (§3.8);
  - `shaped: Vec<ShapedLine>`: every line the `RecordingTextSystem` shaped for that frame: `{ text, font_family, weight, style, size_px }`;
  - `base: Option<Box<Shot>>`: the frame captured just before the step that opened an overlay (palette, Edit modal, dialog, popover), used as the matched base render of `no_shadow` (§3.2);
  - `adapter: String`.
- Shots are cached in a process-wide map keyed by `(scenario, steps hash, scale, backend)`, so ten probe ACs on `c3-main` render once.

### 2.3 Fake daemon (`FakeCore`)

- One `FakeCore` per environment in the fixture (`native`, `wsl:Ubuntu`, `wsl:Arch`). It plugs into `CoreTransport` as an in-memory frame pipe.
  - The app's real `zookeepr-proto` codec, handshake and model code run unchanged.
  - No `core connect` child, no socket, no PTY, no `wsl.exe`.
- **On connect** it replies `welcome` with the fixture's protocol version and features, then the snapshot:
  - projects, groups, worktrees with git info, terminals and agent status;
  - usage readings;
  - settings echo.

  Every event carries a monotonic `seq`. A stopped environment (`wsl:Arch`) never connects; the app draws it from the cached `envs/wsl-<hash8>.json` that the fixture writes into the temp `ZOOKEEPR_HOME`.
- **On attach** of a terminal it sends `PAINT_BEGIN` and the repaint bytes of the fixture screen (`fixtures/screens/<name>.vt`, generated from FIXTURES.md §Screens), then `PAINT_END`. These go through the real `zookeepr-vt` mirror.
- **Scripting.**
  - `core.emit(event)` sends at once; `core.at(t, event)` sends when the FakeClock reaches `t`.
  - `core.fail(kind)` injects a fault: `disconnect`, `refused { proto }`, `persistence_degraded`, `crash_loop`, `update_pending { terminals }`, `outer_kill_job { launcher }` (degraded persistence with the warning `outer_kill_job`).
  - `core.requests()` returns everything the app sent (`terminal.close`, `worktree.create`, `usage.refresh`, `app.view`, `terminal.send`, …) for `interact` asserts.
- **Usage.** Readings are fixture data, already token-free. FakeCore never fetches.

### 2.4 Clock and timers

- `trait Clock { fn now_utc(&self) -> OffsetDateTime; fn local_offset(&self) -> UtcOffset; fn monotonic(&self) -> Duration; }`.
- `FakeClock` starts at the scenario instant. The harness method `s.advance(d)` moves both clocks together, so app timers fire exactly when their deadline passes and age strings change at the same moment:
  - `FakeClock += d`;
  - `cx.advance_clock(d)` on the `TestDispatcher`.
- `AppTimers` is the only way app code arms a timer, an animation frame request or a periodic tick. Under `ui-test` it counts: `armed`, `fired`, `active_now`, and per-purpose counts (`age_tick`, `usage_countdown`, `reconnect`, `toast_rate_limit`, …).
- The spinner has no timer (DECISIONS 2026-12-17): GPUI paints the working arc once as an animated sprite (`Svg::with_timed_transformation`) and turns it on its own animation clock before each present. The harness cannot advance that pose (it is private to GPUI), so a capture shows the arc at `motion.spinner_static_deg`; tests read the frame's animated sprites from the scene the renderer receives (`GlyphSprite::animated`) and compare the app's turn with the spec's.

### 2.5 Rendering backends

| Backend | When | Context | Pixels |
|---|---|---|---|
| `gpu-headless` | Linux (lavapipe or llvmpipe GL, or a real GPU locally); Windows only when set explicitly (the same wgpu headless renderer on D3D12 or Vulkan, local runs; `auto` is `no-gpu` there) | `HeadlessAppContext::with_platform(text, assets, gpui_platform::current_headless_renderer)` | `render_to_image()` |
| `gpu-native-hidden` | Windows (fallback 1 of §1.1), macOS dev boxes | real platform `Application`, window `show: false, focus: false`, driven by FakeClock | `render_to_image()` (D3D11/WARP, Metal) |
| `no-gpu` | any OS where no renderer is available; `unit`/`layout`/`interact`/`a11y`/`perf` | `HeadlessAppContext::with_platform(text, assets, \|\| Ok(None))` | none: pixel methods report **skipped(backend)**, never pass |

- `render(&Scenario) -> Shot`:
  1. Open a window of `logical_size` and set the scale.
  2. Build the app root with the fixture.
  3. Run the steps, run until parked, draw.
  4. Capture `render_to_image()`.
  5. Assert `image.dimensions() == round(logical × scale)`, as Herdr does.
  6. Collect ids, a11y, focus, title and logs.
- A capture is taken only after `run_until_parked()` and a draw. Gpui 0.3.0 has no `rendered_frame_size` guard (Herdr adds one in its fork, G1), so the harness checks the size itself and redraws once if it doesn't match.
- `ZOOKEEPR_TEST_UI_BACKEND=auto|gpu-headless|gpu-native-hidden|no-gpu` overrides the choice. CI sets it explicitly per job. It exists only with the `ui-test` feature.

### 2.6 Stable element IDs

Grammar: `<region>.<part>[.<sub>…][:<key>]`, lower-case ASCII, `.` between parts. The key is everything after the **first** `:` and may contain `:` (env ids). Keys are stable model ids from the fixture, never list positions. Ids are unique per frame; the harness fails a frame with duplicates.

| Region | Ids |
|---|---|
| Window | `window.root`, `tooltip` |
| Rail | `rail`, `rail.env:<env-id>` (`native`, `wsl:Ubuntu`, `wsl:Arch`), `rail.env.badge:<env-id>`, `rail.search` (panel hidden), `rail.usage:<claude\|codex\|copilot>`, `rail.usage.value:<provider>`, `rail.errors`, `rail.errors.count`, `rail.config` |
| Panel | `panel`, `panel.head`, `panel.head.more`, `panel.head.hide`, `panel.search`, `panel.tree.header.filter`, `panel.filter`, `panel.filter.input`, `panel.attention`, `panel.attention.row:<t-id>`, `panel.attention.row.lead:<t-id>`, `panel.attention.row.glyph:<t-id>`, `panel.attention.row.time:<t-id>`, `panel.attention.more`, `panel.tree`, `panel.tree.row:<p-\|g-\|w-id>`, `panel.tree.row.chevron:<id>`, `panel.tree.row.icon:<p-\|g-id>`, `panel.tree.row.glyph:<w-id>`, `panel.tree.row.name:<id>`, `panel.tree.row.branch:<w-id>`, `panel.tree.row.git:<w-id>`, `panel.tree.row.actions:<id>`, `panel.tree.empty`, `panel.tree.add_project`, `panel.agents`, `panel.agents.row:<t-id>`, `panel.agents.row.lead:<t-id>`, `panel.agents.row.glyph:<t-id>`, `panel.agents.row.time:<t-id>`, `panel.agents.more`, `panel.notice:<kind>` |
| Section headers | `panel.attention.header`, `panel.tree.header`, `panel.agents.header` |
| Tab strip | `tabs`, `tabs.worktree` (collapsed panel), `tabs.show_panel`, `tabs.tab:<t-id>`, `tabs.tab.icon:<t-id>`, `tabs.tab.title:<t-id>`, `tabs.tab.glyph:<t-id>`, `tabs.tab.close:<t-id>`, `tabs.tab.pin:<t-id>`, `tabs.pinned`, `tooltip.peek`, `tabs.add`, `tabs.page`, `tabs.page.close`, `tabs.files`, `tabs.drag`, `tabs.ctl:<min\|max\|close>` |
| Terminal | `term`, `term.grid`, `term.banner:<disconnected\|reconnect_failed\|degraded\|update\|safe_mode\|resume_failed\|config>`, `term.notice` (e.g. no tabs), `term.exited` |
| Palette | `palette`, `palette.scrim`, `palette.query`, `palette.query.path`, `palette.query.input`, `palette.group:<slug>`, `palette.row:<item-key>`, `palette.row.chord:<item-key>`, `palette.row.end:<item-key>`, `palette.empty` |
| Palette item keys | an action id (`worktree.create`), `wt:<w-id>`, in the search `session:<env-id>/<t-id>`, `project:<env-id>/<p-id>` and `wt:<env-id>/<w-id>`, `create:<branch>`, `create_from:<branch>`, `branch:<name>`, `harness:<claude\|codex\|omp\|pi\|shell>`, `ref:<name>` |
| Edit modal | `modal`, `modal.scrim`, `modal.title`, `modal.name`, `modal.name.icon`, `modal.error`, `modal.info`, `modal.icons`, `modal.icon:<name>`, `modal.icon.custom`, `modal.colors`, `modal.color:<none\|clay\|sand\|olive\|sage\|teal\|slate\|iris\|rose\|custom>`, `modal.glyph_search`, `modal.glyph:<codepoint-hex>`, `modal.glyph.image`, `modal.picker.sv`, `modal.picker.hue`, `modal.picker.hex`, `modal.btn:<cancel\|primary>` |
| Dialog | `dialog`, `dialog.scrim`, `dialog.title`, `dialog.body`, `dialog.btn:<cancel\|action>` |
| Usage | `usage.popover`, `usage.popover.ago`, `usage.popover.refresh`, `usage.provider:<p>`, `usage.line:<p>.<window>` (`five_hour`, `weekly`, `weekly_sonnet`, `premium`) |
| Files and changes | `files`, `files.head`, `files.side.<files\|changes>`, `files.comments`, `files.lines`, `files.resize`, `files.find`, `files.find.input`, `files.found:<path>`, `files.last` (the files opened last), `files.tree`, `files.tree.row:<path>`, `files.tree.note:<folder>/`, `changes.list`, `changes.not_committed`, `changes.against`, `changes.menu`, `changes.row:<group>/<path>` (a folder ends in `/`) with `.stage` and `.more` behind the key |
| Page of files | `page`, `page.bar`, `page.title`, `page.count`, `page.lines`, `page.more`, `page.prev`, `page.next`, `page.spacing`, `page.split`, `page.moved`, `page.code`, `page.find` with `.icon`, `.input`, `.count`, `.prev` and `.next`, `page.file:<group>/<path>` with `.fold`, `.folded` (why) and `.stage`, `page.gap:<group>/<path>:<n>`, `page.note:<group>/<path>:<n>`, `page.change:<group>/<path>:<row>` (stages or takes back one change), `page.said`, `page.picture`, `page.look` (rendered or code), `page.text` with `page.text.block:<n>`, `page.text.link:<n>` and `page.text.picture:<alt>`, `page.sheets` with `page.sheet:<n>` (a PDF's pages, from 1), `page.number`, `page.open`, `page.comment_add`, `page.comment:<id>` (one not saved: `box<n>`) with `.edit`, `.done`, `.remove`, `.save` and `.discard`, `page.send`, `page.sending`, `page.menu` |
| Panel resize | `panel.resize` (the drag handle over the panel's right hairline; not a focus stop), `panel.split:<attention\|agents>` (the section splitters: the band in the gap above the Projects header and the Agents top hairline; not focus stops) |
| Errors | `errors.page`, `errors.row:<n>`, `errors.report:<n>`, `errors.clear`, `errors.logs`, `errors.none` |
| Settings page | `settings.page`, `settings.title`, `settings.close`, `settings.search`, `settings.categories`, `settings.category:<title>`, `settings.broken`, `settings.body`, `settings.no_matches`, `settings.section:<title>`, `settings.row:<path>`, `settings.control:<path>`, `settings.choice.<n>:<path>`, `settings.unbind:<path>`, `settings.group:<title>`, `settings.reset:<path>`, `settings.error:<path>`; `<path>` is the key's (`terminal.font_size`, `keys.tab.new`), for a distro `environments.hidden:<env-id>`, for a row that runs an action its id (`errors.open`), for the app's version `app.check_updates:version`, whose `Update now` is `settings.update:<path>`; whose `What's new` is `settings.news:<path>`; `settings.about` (the version below the categories) |
| Agents page and setup | `skills.page`, `skills.env:<env-id>`, `skills.row:<env-id>:<harness>`, `skills.row.status:<env-id>:<harness>`, `skills.row.action:<env-id>:<harness>`, `skills.row.version:<env-id>:<harness>`, `skills.row.update:<env-id>:<harness>`, `skills.row.version.note:<env-id>:<harness>:<n>`, `skills.row.command:<env-id>:<harness>`, `skills.row.copy:<env-id>:<harness>`, `skills.notice:<env-id>` (stopped environment), `skills.update_all`, `skills.install_all`, `skills.summary`; the question is `dialog` with `dialog.btn:cancel` (Not now), `dialog.btn:alternate` (Choose), `dialog.btn:action` (Set up all); the bar `term.setup`, `term.setup.action:<label>` |

- Implementation: `fn ui_id<E: IntoElement>(el: E, id: impl Into<SharedString>) -> impl IntoElement` returns `Tracked<E>`, a thin `Element` that delegates `request_layout`/`prepaint`/`paint` to the child.
  - In `prepaint` it records `(id, bounds, paint order, content-mask visibility)` into the window-scoped `UiIds` global, cleared at frame start.
  - It also applies `debug_selector(id)`, so `VisualTestContext::debug_bounds` works in `no-gpu` interaction tests.
- The same string is set as `accessibility_id` on focusable controls, so A11Y tests and layout tests use the same names.

---

## 3. Verification methods

| Method | Runs on backend | Input | Assertion | Tolerance (ui-spec `[limits]`) |
|---|---|---|---|---|
| `unit` | none (plain `#[test]`) | `vm` functions, `Spec`, fixture structs | equality on values/strings/orders | exact |
| `probe` | gpu-* | `Shot.image` + coordinates from `bounds_of` × scale | pixel = token | `probe_channel_tolerance` (±1 per channel) |
| `scan` | gpu-* | a region (`bounds_of(id)` or whole image) | every pixel ∈ allowed set or their blends; detectors find no forbidden pattern | `scan_blend_distance`, `chroma_neutral_max` |
| `layout` | any (no-gpu ok) | `Shot.ids` | bounds/sizes/order/visibility equal spec | `layout_tolerance_px` |
| `interact` | any; pixel follow-ups need gpu-* | scripted keys/mouse/core events | state (focus path, selection, core requests, platform calls, title) and/or a follow-up probe/layout | exact |
| `golden` | gpu-* | full `Shot.image` | perceptual diff vs approved baseline | `golden_yiq_threshold`, `golden_max_diff_fraction`, `golden_max_cluster_px` |
| `a11y` | any (contrast-measured needs gpu-*) | token pairs, a11y tree, focus walk | WCAG ratios, every focusable has a name/role, tab order, element-ID coverage | `[a11y]` minimums |
| `text` | any (no-gpu ok) | `Shot.text_runs` + `Shot.shaped` of a rendered scenario | strings, roles, families, sizes, weights, colour tokens of painted runs (§3.8) | exact |
| `perf` | any | `PerfCounters` while advancing FakeClock | counts of timers/frames/wakeups; short and deterministic | `[motion]` + `[limits]` counts |
| `bench` | release build, real clock (`just perf`, not the UI suite) | trace log, OS counters, real presentation | PLAN budget rows, recorded as AC-BUD rows in `docs/perf.md` (§3.9) | PLAN budget rows |
| `manual` | human | checklist in §10 | the listed observation | n/a |

**Result statuses** (ACCEPTANCE §Status classes). A criterion's recorded result is `pass`, `fail`, `human-pending` (a `manual` criterion whose MAN-* evidence is not recorded yet; required before the milestone's release gate) or `advisory` (a golden without an approved baseline). `skipped(backend)` is a per-job note only: the criterion's result comes from the gating job that runs it, and a criterion skipped on every gating job is `fail`.

### 3.1 `probe`

- **`probe_px(p, token)`.** Checks one device pixel. `p` is a logical point converted with `(p × scale).floor()`.
  - Allowed only where the pixel is a **solid fill interior**: at least 2 device px from any element edge in `Shot.ids` and from any glyph box, which the harness checks itself.
  - Pass if `|actual[c] − token[c]| ≤ probe_channel_tolerance` for R, G and B, with alpha 255.
- **`probe_rect(id, token)`.** Samples the fill interior of an element: centre plus four points inset by 3 device px. Use it for `fill_selected`, `fill_hover`, the rail selected square and the scrim.
- **`probe_hairline(id, edge, token)`.** Checks a 1 px border on `edge` (top/right/bottom/left) with the one snapping rule `metrics.hairline_snap` (AC-TOK-07):
  - at every scale the hairline is a solid run of round(scale) device px (1 at 1.0 and 1.25, 2 at 1.5 and 2.0) at a device-pixel-snapped position, each pixel equal to `token ± tolerance`;
  - the pixels immediately outside the run on both sides are not partial blends (each is within tolerance of the neighbouring fill), so summed coverage `Σα` across the edge equals round(scale) ± 0.1;
  - it also asserts the **absence** of a hairline (e.g. the active tab's bottom edge): coverage below 0.1.
- **`probe_text(id, token)`.** Checks the text colour of a glyph run despite anti-aliasing. Neutral tokens (`muted`, `fg`, `fg_strong`) are collinear with black, so a free fit of `α` cannot tell them apart; the check therefore has two parts:
  1. **Paint token.** The run's `Shot.text_runs` entry for `id` has `color_token == token` (exact).
  2. **Known coverage mask.** The harness renders the same string with the same family, size, weight and position offset (sub-pixel phase included) in a hidden calibration window, white on black, and takes the per-pixel coverage `α_ref = value / 255`. The expected pixel is `bg + α_ref · (token − bg)`, with `bg` the fill probed beside the run (scrim-dimmed where a scrim applies). Pass if ≥ 95 % of pixels with `α_ref > 0.1` are within `text_fit_residual` per channel of the expected value, and the maximum `α_ref ≥ text_min_coverage`. A fully covered pixel of `#d0d0d0` where `#f0f0f0` is expected misses by 32 per channel, so `fg` and `fg_strong` (and `muted`) are distinguished.
- **`probe_weight(id, expected)`.** Weight-600 matched characters vs weight-400 neighbours, compared on equal text (same string and size, from a reference render of the same glyphs at both weights in a hidden calibration window). The run's ink mass must be closer to the expected weight's reference.
- **`probe_glyph(id, codepoint, token)`.** The icon or status glyph in its box.
  - Ink colour by the `probe_text` fit.
  - The ink mask matches a reference raster of that icon's SVG asset (`[icons]`, the outline of that codepoint) at the same size: IoU ≥ 0.9.
  - The spinner checks that the arc's ink stays on its ring inside the box at each 15° pose of a test view.

### 3.2 `scan`

- **`scan_region(region, allowed: &[Rgb])`.** Every pixel must be either:
  - an allowed colour ± tolerance, or
  - within `scan_blend_distance` of the segment between two allowed colours, which covers anti-aliased glyphs over a fill.

  Failures return the first 20 offending pixels and a heat-map in the report.
- **Classification order** (ACCEPTANCE Conventions, Regions). Swatch masks (`modal.color:*` cells, the `modal.picker.hex` preview dot) are excluded first. Then each pixel is matched against allowed colours, then documented blends (anti-aliasing between two allowed colours, `scrim_opacity` or `disconnected_dim_opacity` applied to an allowed colour). Only unblended flat fills that nothing documented explains (a run of ≥ 3×3 device px of one colour outside glyph boxes) are compared with `colors.forbidden`, so a scrim-dimmed `line` (≈ `#0b0b0b`) never reports as the forbidden `#0c0c0c`.
- **Detectors**, each a scan helper:
  - `no_accent_bar(row_id)`: no vertical run ≥ 2 px wide and ≥ 50 % of the row height whose colour differs from the row fill, within 6 px of the row's left or right edge (R1, D27).
  - `no_hue(region, except_ids)`: max−min channel ≤ `chroma_neutral_max` everywhere except status-glyph boxes, usage values, swatches, the colour picker and user-tinted icons (D27 "colour only marks state").
  - `no_gradient(region)`: no horizontal or vertical run longer than 16 px with ≥ 4 distinct monotonic values outside glyph boxes and the colour picker.
  - `no_shadow(id)`: compares the 12 px band outside a popover/dialog/palette edge with the **matched base render** `Shot.base` at the same device coordinates. Expected pixel = base pixel × (1 − `scrim_opacity`) for scrimmed overlays (palette, Edit modal, dialog) and = base pixel for `usage.popover`; each pixel must match within `probe_channel_tolerance`. The bounds of the overlay's trigger and of the element that lost focus are excluded, since their state legitimately changes. Only the 1 px `line_strong` edge belongs to the overlay (R12, R13). Uniformity of the band is not assumed, so text and hairlines under it are handled.
  - `no_fill_behind_match(id)`: behind matched characters the background equals the row fill (R4).
  - `only_tokens(region)`: the allowed set is `[colors]` + `[status]` + the region's documented extras.

### 3.3 `layout`

- `bounds_of(id)` returns logical `Bounds`. Asserts compare with `layout_tolerance_px` at scale 1, and with ±1 device px at fractional scales.
- Typical checks:
  - widths and heights from `[metrics]`;
  - x-alignment (the tab strip bottom and the panel head bottom are the same y, R0);
  - order (tree rows top-to-bottom equal the fixture's expected order);
  - presence or absence (`×` only on the active and hovered tab; the Attention section absent when empty);
  - truncation (the text's measured width ≤ the slot width, and the label ends in `…`).
- Ids that are off-screen or clipped by a content mask are reported with `visible = false`.

### 3.4 `interact`

- `keys("ctrl-shift-p")` takes GPUI keystroke syntax (`ctrl-shift-]`, `ctrl-tab`, `ctrl-shift-tab`, `escape`, `enter`, `down`) and dispatches through the window, so the root `on_key_down` dispatcher sees it as in production.
  - `HeadlessAppContext`: `Window::dispatch_keystroke(Keystroke::parse(..)?)`.
  - `VisualTestContext`: `simulate_keystrokes`.
  - Chords come from `spec.keys` (`keys(spec.keys.palette_open)`), never literals, so `[keys]` rebinding tests reuse the same code.
- `type_text("log")` → `simulate_input`. `click(id)` / `hover(id)` / `wheel(id, dy)` dispatch `PlatformInput` mouse events at `aim_at(id)`: the middle of what is in sight of it.
- After each input: `run_until_parked()`, then assert on any of:
  - `Shot.focus`;
  - selection in the app model;
  - `core.requests()`;
  - `platform_log`;
  - window title;
  - a follow-up probe/layout.
- Focus rules (D44): CLI-created tabs never steal focus; `focus_requested` moves focus. Both are tested by asserting focus and selection before and after a FakeCore event.
- Focus restore (AC-TERM-08): the harness records the invoker (the focused id when the first overlay of a chain opens). Cancelling asserts focus returns to it; a navigation asserts focus on the destination tab's terminal; dismissing a popover asserts focus on its trigger. `s-invoker-tree` covers non-terminal invokers.

### 3.5 `golden`

- `golden(name, tol)` compares `Shot.image` with `golden/<platform>/<name>@<scale>.png`.
  - **pixelmatch:** YIQ delta > `golden_yiq_threshold` = different, with anti-aliasing detection on.
  - **Pass** if `diff_pixels / total ≤ golden_max_diff_fraction` **and** the largest 8-connected cluster of different pixels ≤ `golden_max_cluster_px`. The cluster rule catches a moved icon or one wrong row while ignoring scattered AA noise.
- **Advisory until approved.** With no approved baseline (no `APPROVALS.toml` entry whose sha256 matches the file), the result is `advisory`: it never fails, and the report shows the render for review.
- After approval, a failure is a real failure on the job whose backend matches the baseline's platform (`linux` = lavapipe). Other backends compare against the linux baseline and report advisory only.
- **No mockup comparison gates.** The mockup PNG is shown beside the render for human review, because browser text rendering and the mockup frame border differ by design. The report computes an informational "mockup delta" (the same pixelmatch numbers) and never fails on it.

### 3.6 `a11y`

- **Token contrast (unit).**
  - Every text token pair the UI uses on `bg` and on `fill_selected` meets `a11y` minimums: ≥ 4.5:1 for text (WCAG 1.4.3) and ≥ 3:1 for focus rings and control edges (1.4.11).
  - The `faint` token is checked to appear only on icons (scan + a11y): its 3.9:1 is allowed only for non-text.
- **Measured contrast (gpu).** For each probed text run, the contrast between the darkest fully covered background pixel and the brightest ink pixel ≥ the minimum, which catches a wrong fill under text.
- **Accessible names and roles.** The harness calls `simulate_accessibility_activation()`, parses `debug_a11y_tree_json()`, and asserts every focusable `ui_id` has a non-empty name (from `[copy]`) and the expected role.
- **Focus order and element-ID coverage.** A keyboard walk (`s-keyboard-walk`, and its segments `s-walk-tree`, `s-walk-modal`; the `s4-skills` page walk) records `Shot.focus` after each step. Two asserts:
  - the recorded sequence equals the expected focus ids listed step by step in FIXTURES §7.2 (or §7.12);
  - the **set** of focused ids covers every id in the fixture's `expect.focus_ids` list (rail buttons, search row, filter, attention and tree rows, agents rows, tabs, add, caption buttons, usage popover, palette rows, modal fields, grid cells, swatches, modal and dialog buttons). A missing id fails with its name, so a walk that never reaches a control cannot pass.

  Each focused element shows a 1 px ring, checked by `probe_hairline` with `muted` for rows and cells, `fg` for inputs, `fg_strong` for buttons.
- Screen-reader speech itself is manual (MAN-SR).

### 3.7 `perf`

`PerfCounters` come from `AppTimers`, a root-view render counter, the frame's animated sprites, and FakeCore/transport wakeup counts. Standard assertions:
- **Idle with no app-owned timers.** `idle_quiescent(s)` in `s-unfocused` and `s-tray-only`:
  - after `run_until_parked()`, `AppTimers.active_now == 0` and `advance_clock_to_next_timer()` returns `false`;
  - advancing 60 s of fake time produces 0 renders.
- **Spinner cost.** With a working agent visible in a shown window, focused or not, the working arcs are the frame's only animated sprites, presented at most `spec.motion.spinner_fps` times a second, and 2 s of fake time bring 0 root redraws and 0 timer fires. With `reduce_motion`, minimized, hidden or no working glyph on screen: no animated sprite.
- **Focused ticks only.** The age tick runs at 60 s only while focused (M3.U1, M5.U2). The usage countdown runs only while visible and focused (PLAN §Usage).
- **First frame.** The first frame the app renders is all `bg` (`probe` on the whole image, `s-first-frame`, captured before FakeCore sends the snapshot). The harness renders offscreen (`render_to_image` does not present), so presentation and its timing are `bench` checks (§3.9, AC-BUD-04).
- **Window close (tray-only).** After the close step, the app's resource counters (seam 9) read 0 windows, 0 renderer handles and 0 atlases, and FakeCore events still reach the handler. GPU device destruction is not observable with the fake platform; it is the `bench` trace of AC-BUD-05.
- **Animation captures.** AC-STAT-06/15 capture at +0, +62, +125, +250, +333, +500, +750, +1000, +1500 and +2000 ms: off-period offsets catch any animation whose period divides 1 s; the only animated sprites are status glyph arcs, and no timer fires within the 2 s.
- **Budget.** Every `perf` test advances fake time only; 180 s of fake time costs no wall time. A `perf` test never measures real time, RSS or presentation.

### 3.8 `text`

- **Capture.** The harness wraps the platform text system in `RecordingTextSystem` (same `fonts::register` path, so embedded fonts only). For each frame it records every shaped line: text, resolved font family, weight, style and size in px (`Shot.shaped`). `ui_text` (seam 8) records `{ id, role, string, family, size, weight, color_token, bounds, visible }` for every chrome run (`Shot.text_runs`); `visible` is false when the bounds are empty or clipped by a content mask.
- **Painted text.** A run counts as painted when it is visible and a shaped line with the same text, family, weight and size exists in the same frame. A recorded run without a matching shaped line fails the test ("declared but not shaped"), and a shaped chrome line without a recorded run fails it too ("shaped outside `ui_text`"), so the dump and the real output cannot drift apart. Terminal-grid lines are excluded (they go through `grid_paint`).
- **Assertions.** Copy, typography and chord checks (`AC-TYPE-01–04`, `AC-COPY-*`, `AC-KEY-14`, …) read the painted runs. Colours are asserted as tokens here; the pixel side of a colour claim is `probe_text` (§3.1).
- **Backends.** Shaping happens in layout/prepaint, so `text` runs on every backend including `no-gpu`. Tests live in `tests/ui/<area>.rs`, not in `src/**` unit tests, because they render.

### 3.9 `bench`

- `bench` checks are real-time measurements on release builds: idle wakeups over 3 × 60 s, first-frame p95 from the trace, settled RSS, flood fps, resume frame times and the 200×60 software redraw on `s-gate-grid`. They run in the release `just perf` harness (`crates/zookeepr-app/tests/perf_budgets.rs`, `#[ignore]` in `cargo test`) and are recorded as the AC-BUD rows of `docs/acceptance/usage-build.md` in `docs/perf.md`.
- They are not part of `just ui-test`, the suite budget (§8) or any UI CI job. The UI criteria that carry `bench` (AC-TOK-16 and AC-TRAY-01 secondary; AC-PERF-05–07, 09, 10) take their result from that record.

---

## 4. Tolerances (all read from `ui-spec.toml [limits]`)

| Key | Value proposed | Used by |
|---|---|---|
| `probe_channel_tolerance` | 1 | probe |
| `text_fit_residual` | 2 | probe_text |
| `text_min_coverage` | 0.6 | probe_text |
| `layout_tolerance_px` | 0.5 (logical, scale 1) | layout |
| `scan_blend_distance` | 2.5 (RGB euclidean) | scan |
| `chroma_neutral_max` | 8 | scan `no_hue` |
| `golden_yiq_threshold` | 0.10 | golden |
| `golden_max_diff_fraction` | 0.001 (0.1 %) | golden |
| `golden_max_cluster_px` | 64 | golden |
| `max_test_ms` | 2000 | runtime |
| `area_budget_s` | 15 | runtime |
| `suite_budget_s` | 120 | runtime |

Changing any of these is a spec change (§9): it needs the user's approval and a note in `ACCEPTANCE.md`.

---

## 5. Golden baseline lifecycle

1. **Generate.** `just ui-golden-update <scenario…|--all>` renders on the current backend and writes candidates to `tests/ui/golden/pending/<platform>/`. That directory is gitignored. Approved baselines are never touched.
2. **Review (user, once per scenario).** `just ui-report` puts each candidate beside its mockup PNG (`docs/mockups/png/<id>.png` when one exists) and the diff. The user looks at them on one page in his browser (user, 2026-12-31: "always via the website"): the skill `idea-deck`, one candidate per page as it is, one plain sentence of what is new, `Looks good` or `Change something`, a comment. For a changed picture the sentence says what changed.
3. **Approve (user only).** `just ui-golden-approve <scenario…>`:
   - moves the candidates into `golden/<platform>/`;
   - appends to `APPROVALS.toml`: `{ scenario, platform, scale, sha256, approved_by = "user", date, decision }`, where `decision` is `"initial"` or a D/R reference.
4. **Locked.** CI job `golden-guard` fails a PR if:
   - any `golden/<platform>/*.png` differs from its `APPROVALS.toml` sha256;
   - an approval entry was added or changed without a `Decision:` trailer in the commit message;
   - `ui-spec.toml` or `ACCEPTANCE.md` changed without `DECISIONS.md`, `DESIGN-NOTES.md` or a user-approved `Decision:` trailer in the same PR.
5. **Update after a decided design change.** Change DECISIONS/DESIGN-NOTES first, then `ui-spec.toml`/ACCEPTANCE, then `ui-golden-update` and user approval. The implementation agent may run `ui-golden-update` and show the report, but **never** `ui-golden-approve`.
6. **Missing baseline.** The golden AC reports `advisory: unapproved`. Every other method still gates.

---

## 6. Commands (justfile recipes, added by M1.U0)

| Command | Does |
|---|---|
| `just ui-test [area…]` | `cargo test -p zookeepr-app --features ui-test --test ui -- <area filter>` (area = `tok`, `type`, `rail`, … or an AC id like `ac_rail_03`), plus the `unit` ACs in `src/` (`cargo test -p zookeepr-app --lib ac_`), then, from M2, `just ui-coverage`. Exit ≠ 0 on any failure. Prints the backend/adapter line and the 10 slowest tests. |
| `just ui-coverage` (M2) | Lint: every AC id in `ACCEPTANCE.md` whose primary method isn't `manual` or `bench` has at least one `fn ac_<area>_<nn>…` test, and no test names an unknown AC. Availability lint: every scenario id used by a criterion exists in both ACCEPTANCE §Scenarios and `tests/ui/fixtures/scenarios/`, the fixture's `available` equals ACCEPTANCE's `Avail.`, and every criterion lists at least one scenario available at its own milestone. Enforced per task: criteria of earlier milestones are always due; in the milestone in progress (the highest with a ticked ROADMAP task) a criterion is due once every task of that milestone it names in its Source column (e.g. `M3.A8, M3.U5`) is ticked, and one naming no task of that milestone once all of its tasks are ticked; a scenario fixture is needed when a due criterion names it and its `Avail.` milestone is due by the same rule (`--milestone Mn` lints as if Mn were in progress). Prints missing ids and mismatches. The gaps present when the lint was introduced (M2.X5) are listed in `ci/ui-coverage-allow.txt`, which only shrinks (`ci/ui-coverage.py`). |
| `just ui-acs <task\|area\|milestone>` | Lists the ACs in scope (from ACCEPTANCE.md's Milestone/Area fields and §11's task map) with their scenario and method. For a milestone M it also lists, for every generic criterion ("all mockup scenarios"), the scenarios with `Avail.` ≤ M that it runs on; scenarios available later are skipped for that milestone, not failed. |
| `just ui-shots [scenario…]` | Renders scenarios to `target/ui-shots/<platform>/<scenario>@<scale>.png` (no asserts). |
| `just ui-report [area…]` | Runs `ui-test` with `ZOOKEEPR_TEST_UI_REPORT=1` and writes `target/ui-report/index.html` + `results.json`. Prints the path. |
| `just ui-golden-update <scenario…\|--all>` | Writes candidates to `tests/ui/golden/pending/<platform>/`. |
| `just ui-golden-approve <scenario…>` | **User only.** Promotes pending → approved; appends `APPROVALS.toml`. |
| `just ui-soft-vk` / `just ui-soft-gl` | Local runs forcing lavapipe (`VK_DRIVER_FILES=<lvp_icd json>`) or llvmpipe GL (`VK_LOADER_DRIVERS_DISABLE='*' LIBGL_ALWAYS_SOFTWARE=1`). |

**Report contents** (`target/ui-report/`):
- `index.html`: one section per scenario with three images side by side: mockup PNG ←→ app render ←→ diff (vs approved golden, else vs mockup, labelled "informational").
- Toggles: an element-bounds overlay drawn from `Shot.ids`, and a scan heat-map.
- A table of every AC on that scenario: id, method, result (`pass` / `fail` / `human-pending` / `advisory`, plus the per-job note `skipped(backend)`) and message. `human-pending` rows name their MAN-* checklist.
- The header lists OS, backend, adapter, scale, git rev and the ui-spec hash.
- `results.json` has the same data, machine-readable, so an agent reads it without opening HTML.

---

## 7. CI matrix

| Job | Runner / container | Renderer | Runs | Gating |
|---|---|---|---|---|
| `ui-linux` | `ubuntu-24.04`, same pinned `ubuntu:22.04` container as `linux` (D18), apt `mesa-vulkan-drivers libvulkan1 libegl1 libgl1-mesa-dri` | lavapipe (Vulkan), asserted from the adapter log | all methods; goldens vs `golden/linux` | yes, all (goldens only once approved) |
| `ui-linux-gl` | same container, `VK_LOADER_DRIVERS_DISABLE='*' LIBGL_ALWAYS_SOFTWARE=1` (headless EGL; Xvfb if M0.S3 finds surfaceless unsupported) | llvmpipe (GL) | all methods; goldens advisory | yes, except golden |
| `ui-windows` | `windows-2025` | WARP via `gpu-native-hidden` if M0.S3 confirms a window can be created on the runner; else `no-gpu` (today: `no-gpu`, asserted; FakeCore's cores run over ConPTY) | unit, layout, interact, a11y, perf always; probe/scan when pixels are available; goldens vs `golden/windows` advisory | yes, for what runs; pixel methods `skipped(backend)` are listed in the job summary |
| `golden-guard` | `ubuntu-24.04` | none | §5 checks | yes |
| `smoke-2204` (existing) | clean `ubuntu:22.04` | Xvfb | `zookeepr-app --smoke` (M5.B4) | yes |

Each job uploads `target/ui-report/` as an artifact on failure and on `workflow_dispatch`.

---

## 8. Runtime budget and flake policy

**Runtime.**
- The full UI suite takes < `suite_budget_s` (120 s) on `ui-linux`, not counting compilation. `bench` checks (§3.9) are not part of the suite. One area takes < `area_budget_s` (15 s). One test takes < `max_test_ms` (2 s) in `ui-linux`'s optimized build, three times that in an unoptimized one (`just ui-test` on a PC, `ui-windows`). CI fails a test that exceeds its budget with "slow", which is not a retry.
- How the budget is met:
  - one test binary shares one wgpu device (`WgpuContext::new_headless` caches it, `src/wgpu_context.rs:188-204`);
  - shots are memoized (§2.2);
  - libtest runs with `--test-threads 8` on Linux, twice the runner's cores: most cases wait for a core's process or for their turn on a FakeCore (4 on Windows);
  - one app is connected to a FakeCore at a time, so a data base many cases wait for gets up to three copies (`fake_core/pool.rs`); a case stays on one copy, whose ids it looks up;
  - the text system, its glyph bounds and rasters, and the renderers' pipelines are kept from one context to the next (`render.rs`, `Kit`);
  - the binaries the suite starts are stripped: every core start hashes and copies its own;
  - `ui-linux` builds the workspace crates with `opt-level = 1`; elsewhere the suite uses the everyday build, a few seconds slower to run and minutes faster to compile;
  - a frame is read back only where its pixels are looked at: waits and element lookups lay out and paint;
  - 200 % scale renders are limited to the `s-scale-*` scenarios.

**Flakes.**
- Every source of variance is pinned (§1.2), so a UI test that fails sometimes is a bug, not noise.
- There are **no automatic retries**.
- Reproduce with `just ui-test <ac> -- --repeat 20` and with `SEED=0..19`, then fix the nondeterminism.
- **Quarantine** is a `QUARANTINE.toml` entry: AC id, reason, issue link, owner, expiry ≤ 14 days, `approved_by = "user"`. A quarantined test still runs and shows in the report; it doesn't gate. Token-colour `probe`/`scan` ACs and `no_accent_bar`/`no_hue` detectors can never be quarantined.
- Tolerances are never raised to make a flaky test pass (§4).

---

## 9. Self-validation loop for the implementation agent

Before you say a UI task is done:

1. **Scope.** `just ui-acs <task-id>` (e.g. `M2.U1`) lists every AC in scope: the task's areas and milestone, plus ACs in other areas whose scenario the change touches.
2. **Tests first-class.**
   - Add or extend the test file(s) for each in-scope AC, as named in §11.
   - Use the scenario ids and fixtures from `FIXTURES.md`, and values only from `ui-spec.toml`.
   - Add every `ui_id` you render that an AC names.
3. **Run.** `just ui-test <areas>` until green, then the full `just ui-test` once (< 120 s). From M2, `just ui-coverage` must report no missing ids for your scope.
4. **Look.**
   - Run `just ui-report <areas>`.
   - Read `target/ui-report/results.json`.
   - For every scenario in scope, open the three images (mockup, render, diff) and write down every visible difference from the mockup.
   - A difference not explained by a listed mockup conflict (FIXTURES.md §0) is a bug or a question.
5. **Check every AC in scope.** Each is `pass`, or `advisory` only because its golden is unapproved, or `human-pending` (listed with its MAN-* checklist id for the user; the agent never records a manual check as passed). None is `fail`, `skipped` on the Linux job, or missing. `bench` parts are reported from the latest `just perf` record, not run here.
6. **Hand-off message.** Include:
   - the report path (`target/ui-report/index.html`);
   - the AC ids with results;
   - the goldens generated as pending for user approval;
   - the MAN-* checklists the user should run;
   - any spec question raised.
7. **Never, to make a test pass:**
   - edit approved goldens, `APPROVALS.toml`, `ui-spec.toml`, `ACCEPTANCE.md`, `FIXTURES.md`, tolerances or `QUARANTINE.toml`;
   - weaken or delete an assertion;
   - special-case the fixture in app code;
   - run `ui-golden-approve`.

   If the spec, a fixture or the mockups conflict with DECISIONS, or a criterion seems wrong, stop and ask Main/the user. Name the decision needed and the AC ids it touches.

---

## 10. Manual checklists (only what automation can't reach)

Every `manual` AC references one of these ids. Its result is `human-pending` until a person records the outcome in `docs/checklists/release-evidence.md` (checklist id, AC ids, OS build, compositor, scale, date, who ran it, pass/fail, notes). That record is required before the release gate of the AC's milestone; a PR comment alone does not count.
Setup for all of them:
- a release build;
- a dev `ZOOKEEPR_HOME`;
- the `s-*` fixture data loaded through `zookeepr-app --fixture <scenario>`. This dev-only flag exists only with the `ui-test` feature (release builds never have it; the `just no-test-hooks` check lists `--fixture`, the `ui-test` feature and the `ZOOKEEPR_TEST_UI_*` variables). It drives the real platform with FakeCore so the screen shows the fixture state.

**MAN-TRAY-WIN (Windows 10 22H2 and 11, light and dark taskbar)**
1. Start the app with fixture `c3-main` and close the window with the caption ×. Expect: the window disappears; the process keeps running in Task Manager; the "Huddle" icon is in the notification area (overflow allowed).
2. Switch Settings → Personalization → Colors → "Choose your default Windows mode" to Light, then Dark. Expect: the 16 px tray icon is the black variant on light and the white variant on dark, pixel-sharp with no blur (compare at 100 %, 125 %, 150 %, 200 % display scale).
3. Right-click the tray icon, with an agent that needs you, one that works and none. Expect: the menu of AC-TRAY-02, "Open zookeepr" bold, text as sharp as other menus at each scale; the dot on the icon and the counts in the tooltip only while they apply. Click an agent's row with the window closed: its tab opens.
4. Click "Open zookeepr". Expect: the window reopens with the same selection.
5. In a terminal run `ping localhost` (Windows: `ping -t localhost`), close the window with ✕ and end `zookeepr-app` in the Task Manager (Linux: `kill -9`). Expect: `zookeepr core status` still lists the cores running. Relaunch: the program is still there.
6. Tray → "Quit zookeepr (stops terminals)". Expect: the question names the program (fixture `s-confirm-quit-stop-all` copy). "Quit" exits the app and `core status` shows no cores; the next start brings the tabs back.
7. With only idle agents and shells at their prompt, quit again. Expect: no question.
8. Windows: the tray menu and the window's own menu (Alt+Space) are dark in dark mode; switch "Choose your default app mode" while zookeepr runs. Expect: the next menu follows (AC-TRAY-33).
9. Windows, at 100, 125, 150 and 200 %: let an agent ask, then a second one. Expect: `1` and `2` in the amber disc on the taskbar's button, sharp; none once both are answered. End `explorer.exe` in the Task Manager and start it again with an agent asking, and close the window to the tray and open it again. Expect: the number is there each time (AC-TRAY-34).

**MAN-TRAY-LINUX (KDE Plasma 6 Wayland; GNOME 46 with the AppIndicator extension; a bare WM without an SNI host, e.g. i3 on X11)**
1. Repeat steps 1, 3, 4, 5 and 6 of MAN-TRAY-WIN on KDE and GNOME. Expect the same.
2. On the bare WM, close the window. Expect: the app exits (no tray host) and the cores keep running (D12).

**MAN-TOAST-WIN (installed build: `install.ps1` created the Start-menu shortcut with the AUMID; Settings, Notifications: `System`)**
1. Run fixture `s-notify` and close the window to the tray.
2. Run `zookeepr-app --fixture-emit s-notify:blocked`. Expect within 2 s: a toast whose header shows the Huddle icon and "zookeepr", the title "ui-mockups waits for you", the body "Allow edit to docs/PLAN.md?" and the attribution "Claude Code · zookeepr · WSL · Ubuntu". This is the same content as `f3-tray-toast`. Record which icon route the app logged (`aumid_icon_uri` when the registry `IconUri` was verified, else `app_logo_override`; AC-TRAY-19) and that the header icon is Huddle either way.
3. Run step 2's emit command twice within 3 s. Expect: exactly one toast.
4. Click the toast. Expect: the window opens on WSL · Ubuntu › zookeepr › ui-mockups with the "Update UI plan" tab active.
5. Choose `Off` and repeat step 2. Expect: no toast, and nothing is heard.
6. Choose `Only sound`, then a sound for each of the three. Expect: each is heard as it is chosen. Repeat step 2. Expect: one sound, nothing is shown; none with do not disturb on, in a full-screen game, in a full-screen video or with a presentation running, and one with zookeepr itself in full screen (F11) in another tab (AC-NOTIF-25).
7. In PowerShell run `Start-Sleep 31` and go to another tab. Expect: a toast `✓ Start-Sleep 31`, `Worked, took 31 s` (AC-NOTIF-23).

**MAN-TOAST-LINUX (GNOME and KDE; `org.freedesktop.Notifications`)** Steps 1–7 of MAN-TOAST-WIN (GNOME does not tell whether do not disturb is on). Also expect: the notification's `app_icon` is the Huddle mark (route `fdo_app_icon`, AC-TRAY-19).

**MAN-NOTICE (zookeepr's own notifications: Windows with two screens of different scale; KDE and Sway or Hyprland on Wayland; X11; GNOME on Wayland)**
1. Choose `zookeepr` and let an agent ask while you type in another program. Expect: the notification in the lower right corner above the taskbar, on the screen where you type, also with zookeepr on the other one; what you type goes on into your program, and neither Alt+Tab nor the taskbar lists it.
2. Click its cross, then let an agent ask again and click the notification. Expect: the first closes and your program keeps the focus; the second opens that tab, from the tray too.
3. Let four agents ask. Expect: three stand, with nothing drawn between them, and the oldest is gone. Rest the pointer on one for 10 s, then take it away. Expect: they stay, and go after what was left of 8 s.
4. Lock the screen, let an agent ask, unlock after a minute. Expect: it was heard, and still stands for 8 s.
5. While one stands, click into a program on the other screen. Expect: it stays. Let another agent ask. Expect: both stand on that screen, sharp at its scale. Click the desktop of the first screen and let a third one ask. Expect: all are where the pointer is. Move the taskbar to another edge. Expect: the next one is in the corner of what is free (AC-NOTIF-27). On Wayland they stay together where the first one came.
6. Repeat step 1 in a full-screen game, a full-screen video, with a presentation running and with do not disturb on. Expect: nothing, then or later (AC-NOTIF-29).
7. GNOME on Wayland: GNOME's own notification with zookeepr's sound, and Settings says so.
8. While one stands: unplug its screen or let it sleep, change the resolution, connect by remote desktop. Expect: it stands in the corner of a screen that is there, at once or when one is back, and goes after what was left of 8 s (AC-NOTIF-27, 28).
9. KDE, with `Start at login` on: restart the computer and log in with several programs that start with it. Expect: zookeepr's tray icon and no window. A tray that takes more than 2 s to answer is not waited for: then the window opens, and there is no icon for that session. Write down if that happens.

**MAN-LOGIN**
1. Windows: turn `Start at login` on, confirm `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` has the zookeepr entry, sign out and back in. Expect: tray icon only, no window.
2. Linux: turn `Start at login` on, confirm `~/.config/autostart/zookeepr.desktop` exists, log out and back in. Expect: tray icon only.
3. Set `app.start_at_login = false`. Expect: the entry or file is removed.

**MAN-IME (Windows 11, GNOME Wayland, X11)** WSLg is a known limitation for IME. The CJK IME check (step 3) runs on a native Linux host or VM as manual `human-pending` evidence recorded in `docs/checklists/release-evidence.md`.
1. US-International: in the terminal and in the project filter, type `'` then `e`. Expect: `é`.
2. German layout: dead key `^` then `a`. Expect: `â`.
3. Japanese IME (Microsoft IME / ibus-mozc): type `nihon`, convert, commit. Expect: the preedit is drawn inline at the caret, the candidate window is anchored at the caret, and the committed text is `日本`.

**MAN-CARET (Windows 11, more than one display, one of them at another scale if there is one)**
1. Copy two texts. In a terminal, then in an agent, the palette, the project filter and a comment on a line: press `Win+V`. Expect: the clipboard history opens beside the text cursor, on zookeepr's display. Choose the older text. Expect: it arrives there once.
2. The same with `Win+.` (an emoji arrives) and `Win+H` (the bar of voice typing).
3. Move the window to another display and press `Win+V` again; then switch the tab, zoom and scroll back, each time with `Win+V`. Expect: beside the text cursor each time (AC-TERM-39).
4. Do MAN-IME step 3 again. Expect: as before.

**MAN-SR (NVDA 2025 on Windows 11, Narrator, Orca on GNOME)**
1. With fixture `c3-main`, move focus with `Ctrl+Shift+E` and the arrow keys. Expect: each tree row is announced with its name and status (e.g. "ui-mockups, blocked").
2. Open the palette. Expect: "Command palette" and the query field announced; moving the selection announces the row title and chord.
3. Open the Edit modal (`c3-edit-project`). Expect: the dialog title "Edit project" and the "Name" field announced.
4. Record in `docs/spikes/b-gpui.md` (M0.S7) and M5.U3 every element that isn't announced. These are known GPUI limitations, not failures, unless an automated a11y AC also fails.

**MAN-RM (OS reduced motion)**
1. Windows: Settings → Accessibility → Visual effects → Animation effects Off. GNOME: Settings → Accessibility → Reduce Animation On. KDE: Animation speed "Instant".
2. Run `c3-main` with a working agent visible. Expect: the working glyph is static and doesn't rotate. Turn the setting back on. Expect: it rotates again within 1 s, without restarting the app.

**MAN-SNAP (Windows 11)** Hover the maximize caption button. Expect: the Snap Layouts flyout. Drag in a tab-strip gap. Expect: the window moves. Double-click a gap. Expect: maximize/restore.

**MAN-OLED (Windows 11, light-on-black text; M5.U1)** At 100 % and 150 %, compare the panel text and the terminal text with Windows Terminal's grayscale AA. Expect: no colour fringes and no visibly thinner strokes than the Linux render.

**MAN-WARP (GPU-less Hyper-V VM, Windows 11; runs the Windows pixel ACs if CI can't)** In the VM, run `just ui-test` with `ZOOKEEPR_TEST_UI_BACKEND=gpu-native-hidden`. Expect: all probe/scan ACs pass and the report header shows the "Microsoft Basic Render Driver" adapter.

**MAN-DPI** Move the window between a 100 % and a 150 % monitor. Expect: a crisp re-render at each scale, every hairline a solid run of round(scale) device pixels with no partial neighbours (`metrics.hairline_snap`, AC-TOK-07), and the layout sizes match `s-scale-150` within ±1 device px.

**MAN-PHOTON (PLAN keypress → photon)** Use a high-speed camera, 30 presses (P1 profile). Expect: p50 ≤ 1 frame and p95 ≤ 2 frames.

---

## 11. ROADMAP tasks → test files they add

"Adds" means the task's PR creates or extends these tests and the fixtures they need. A task isn't done until `just ui-acs <task>` shows every in-scope AC passing or advisory.

| Task | Test files (areas) | Scenarios first needed | Notes |
|---|---|---|---|
| **M0.S3** GPUI gate | spike code only (not the harness) | `s-gate-grid`, `s-font-fixture`, `s-tray-only` | Gate measurements only. Proves `gpu-headless` rendering on lavapipe and llvmpipe GL; picks the Windows fallback (§1.1); answers whether the headless window can be pumped by external IO (the `AppDriver` question); runs the S7 AccessKit check; records results in `docs/spikes/b-gpui.md`. The 200×60 redraw (AC-PERF-10) is measured on the `s-gate-grid` window, sized to hold the whole grid. |
| **M1.U0** UI test harness (M) ⟵ S3 | `harness/*` (render, probe, scan, layout, text, perf, report), `smoke.rs`, `perf.rs` (idle, tray-only); `perf_budgets.rs` (`bench`, `just perf`) | `s-gate-grid`, `s-font-fixture`, `s-tray-only` | Owns every helper in this plan and the `ui-*` just recipes (§6). Builds the CI jobs of §7 (`ui-coverage` joins in M2). |
| M0.S7 | `a11y.rs` (tree availability; file lands with M1.U0) | `c3-main` | AccessKit coverage is recorded by the S3 spike. |
| M0.B9 | `type_.rs` (font fixture) | `s-font-fixture` @ 1/1.25/1.5/2 | |
| M1.U1 fonts | `type_.rs`, `src/font_files.rs` unit | `s-font-fixture` | Missing-glyph hook, harness-glyph presence. |
| M1.U2 theme | `tok.rs`, `src/ui/theme.rs` unit | `c3-main` | Tokens equal ui-spec; no theme, icon or font overrides exist. |
| M1.U3 window | `tok.rs`, `perf.rs` | `c3-main` step 0 | First frame all bg. |
| M1.U4 layout | `rail.rs`, `panel.rs`, `tabs.rs` (layout) | `c3-main`, `c3-collapsed`, `s-narrow`, `s-panel-resize` | Panel drag-resize clamps and persistence; palette Reset panel width. |
| M1.U5 titlebar | `tabs.rs` | `c3-main`, `s-linux-ssd` | Caption buttons and drag region. |
| M1.U6–U9 sprites, grid, metrics, icon fit | `term.rs`, `type_.rs` | `s-font-fixture`, `c3-main` (screen), `s-scale-*` | Herdr-style cell probes. |
| M1.U10 terminal view | `term.rs`, `key.rs` | `c3-main` | Keys reach FakeCore as bytes; global chords don't. |
| M1.U11 IME | — | — | MAN-IME. |
| M1.U13 tab strip | `tabs.rs` | `c3-main`, `s-hover-tab`, `s-tab-overflow`, `s-tab-edges`, `s-tab-edges-narrow`, `s-tab-pinned`, `s-tab-page`, `s-tab-long-title`, `s-no-tabs`, `s-rename-tab` | Overflow scrolls (AC-TABS-22) and counts what is out of sight (AC-TABS-35), Edit tab (AC-TABS-23), Move tab (AC-TABS-24). |
| M1.U14 close semantics | `tabs.rs`, `modal.rs`, `tray.rs` | `f3-confirm`, `s-confirm-shell-child`, `s-exited-tab`, `s-confirm-quit-stop-all` | |
| M1.U15 connection states | `state.rs` | `s-disconnected`, `s-disconnected-30s`, `s-degraded` | |
| M1.U16 rail | `rail.rs` | `c3-main`, `s-env-native`, `s-env-starting`, `s-hidden-distro` | Hidden distros (AC-RAIL-22). |
| M1.U17 env chooser/stopped | `state.rs`, `pal.rs` | `s-wsl-stopped`, `s-env-starting` | Asserts no `wsl.exe` request in `platform_log`. |
| M1.U18 text input | `panel.rs`, `modal.rs`, `key.rs` | `s-filter-focus-empty`, `c3-edit-worktree` | Caret, selection colour, no box. |
| M1.U19 palette core | `pal.rs`, `key.rs` | `s-palette-empty`, `s-palette-nomatch`, `f3-palette` | |
| M1.U20 config | `key.rs` (`[keys]`), `stat.rs` (`ui.reduce_motion`), `type_.rs` (`[terminal] line_height`) | `s-reduced-motion`, `s-config-reload`, `s-line-height` | Reload on focus and Reload config (AC-STATE-26); cell metrics follow `[terminal] font_size` and `line_height` (AC-TYPE-10, M1.U8). |
| Config problems (alpha 3) | `config.rs`, `tray/config.rs`, `tests/fast_config/problems.rs` | `s-config-problem` | The banner, what a broken file at the start leaves alone, saves while the window has focus (AC-CONFIG-01 to 06). |
| Agent versions on the Agents page (alpha 3) | `skills/versions.rs`, `skills/tray.rs` | `s-agent-updates`, `s-agent-updates-small`, `s-agent-updating` | Real cores with fake harnesses, publishers and updaters for `Update agents`; the row's states over fake daemons (AC-PANEL-53 to 56). No golden. |
| Agents updated with their sessions (alpha 4) | `update_first.rs`, `skills/sessions.rs` | `s-update-first`, `s-agent-sessions` | The `core` events are delivered by the tests; real cores, a real loss and a fake updater are E2E-37 (AC-MODAL-39, AC-PANEL-57, AC-STATE-28). |
| Settings page (alpha 3) | `settings.rs`, `settings/shown.rs`, `settings/version.rs`, `settings/sounds.rs`, `settings/variables.rs`, `settings/programs.rs`, `settings/walk.rs`, `tray/config.rs`, `stat/seen.rs`, `tests/fast_settings.rs`, `tests/fast_config/{edit,change}.rs` | `s-rail-settings`, `s-settings`, `s-settings-search`, `s-settings-small`, `s-settings-broken`, `s-settings-record`, `s-settings-update`, `s-settings-notifications`, `s-settings-sounds`, `s-settings-variables`, `s-settings-variable`, `s-settings-programs`, `s-settings-program` | The byte-exact edits, links and permissions are unit tests; the UI tests write to a `config.toml` in memory (AC-RAIL-15, AC-CONFIG-07 to 16, 18, 19, 23, 25, 27, 28). |
| Links and find in the terminal (alpha 4) | `term_view/links.rs`, `term_view/find.rs`, `find.rs`, `zookeepr-vt/tests/find.rs` | `s-link`, `s-link-hover`, `s-find` | The work of a search is counted in turns and matches per turn, never timed. |
| Own programs (alpha 6) | `programs.rs`, `tests/fast_config/programs.rs`, `tests/fast_config/program_edit.rs` | `s-own-programs` | A real core starts the commands and refuses one that is not there (AC-TABS-29, AC-CONFIG-17). |
| OpenCode (alpha 7) | `palette_modes.rs` | `s-opencode` | The chooser's row, mark and shortcut are the app's; launch, status and resume are the core's tests (AC-TABS-31, 32). |
| Files and changes (alpha 7) | `files.rs`, `files/live.rs`, `files/talk.rs`, `files/hands.rs`, `frames.rs` | `s-files`, `s-changes`, `s-changes-split`, `s-file`, `s-files-narrow`, `s-comments`, `s-comments-box`, `s-comments-send`, `s-changes-none`, `s-changes-bases`, `s-changes-old-base`, `s-changes-menu` | What git and the CLI do is asked of a real core over a repository of the case's own; order, places, selection and stale answers are unit tests of `vm/files/` (AC-FILES-01 to 37). |
| Markdown and SVG (alpha 8) | `files/rendered.rs`, `frames.rs`, `tests/svg_process.rs` | `s-markdown`, `s-markdown-narrow`, `s-svg` | What a text becomes, its limits, its places and its plain text are unit tests of `vm/markdown/`; what an SVG may read is asked of the real parser, its limits of the real process (AC-FILES-42 to 54). |
| Changed pictures, tables, log colours, GIFs (alpha 8) | `files/pictured.rs`, `files/tabled.rs`, `files/logged.rs`, `files/moving.rs` | `s-changes-pictures`, `s-table`, `s-log` | Which files are pictured and what is asked for them are unit tests of `vm/files/`; what git gives of either side is `zookeepr`'s `git_files.rs` (AC-FILES-55 to 66). |
| Diagrams (alpha 8) | `files/diagrams.rs`, `tests/svg_process.rs` | `s-diagrams` | Which drawing is of which block is a unit test of `vm/markdown/diagrams.rs`; that words fit their boxes and that a diagram changes neither theme nor limits is asked of the real SVG (`svg.rs`), every kind and hostile ones of the real process (AC-FILES-78 to 83). |
| Small things for the files (alpha 8) | `files/sought.rs`, `files/kept.rs`, `files/folds.rs` | `s-changes-find`, `s-file-last` | What is found and folded and where he then is are unit tests of `vm/files/`, `vm/markdown/` and `vm/table/` (AC-FILES-84 to 95). |
| PDF (alpha 8) | `files/papers.rs`, `frames.rs`, `tests/pdf_process.rs` | `s-pdf` | Where the pages stand and how the file comes in parts are unit tests of `vm/files/`; broken and hostile files are given to the real process, cut and changed at random too (AC-FILES-70 to 75). |
| M1.U21 single instance | `key.rs` | `s-second-launch` | `focus_requested` handling is asserted from M3 (`s-focus-requested`, AC-KEY-12). |
| M1.U22 minimal list | `tree.rs` | `f3-empty` | |
| M1.U23 tray | `tray.rs` (unit: menu model, close → window, renderer and atlas handles dropped) | `s-tray-only`, `s-tray-dark`, `s-tray-light` | MAN-TRAY-*. Device destruction is the `bench` trace of AC-BUD-05. |
| M1.U24 start at login | `tray.rs` (unit: registration calls) | — | MAN-LOGIN. |
| M2.U1 tree | `tree.rs`, `key.rs`, `panel_order.rs` | `c3-main`, `c3-keyboard`, `s-hover-row`, `s-hover-project`, `s-mouse-click-row`, `s-long-names`, `s-walk-tree`, `s-invoker-tree`, `s-branch-families` | Reorder sends `project.update`/`worktree.update {id, order}`, by chord and by palette (AC-TREE-24). |
| M2.U2 palette modes | `pal.rs` | `f3-palette`, `s-go-to-project`, `s-new-worktree-from` | Add-project path completion (AC-STATE-24). |
| M2.U3 flows | `wt.rs`, `modal.rs` | `f3-new-worktree`, `s-new-worktree-shell`, `f3-reuse`, `s-new-worktree-from`, `s-confirm-remove-worktree` | A create opens one shell tab; no program or prompt step (AC-WT-05, AC-WT-06). |
| M2.U4 search | `panel.rs`, `pal.rs` | `c3-filter`, `s-filter-nomatch`, `s-filter-project`, `s-search-places` | |
| M2.U5 edit modal | `modal.rs` | `c3-edit-project`, `c3-edit-custom-icon`, `c3-edit-custom-color`, `c3-edit-worktree`, `c3-rename`, `s-edit-tab`, `s-own-icons`, `s-edit-group`, `s-edit-empty-name`, `s-glyph-codepoint`, `s-image-icon`, `s-choose-image`, `s-walk-modal` | |
| Small menus (user, 2026-12-29) | `menus.rs`, `tab_menu.rs`, `hover.rs`, `env_edit.rs` | `c3-main`, `c3-keyboard`, `s-own-programs` | At the pointer, at the row, under a button; `menus.rs` has the helpers every test of a menu uses. |
| M3.U1 agents list | `panel.rs`, `agents.rs`, `tab_menu.rs`, `panel_pinned.rs`, `panel_signs.rs` | `c3-main`, `s-agents-overflow`, `s-pinned` | |
| M3.U2 attention | `panel.rs` | `c3-main`, `s-attention-overflow`, `s-attention-empty`, `s-short-window` | |
| M3.U3 badges | `rail.rs`, `tree.rs` | `c3-main`, `s-all-statuses` | |
| M3.U4 tab status | `tabs.rs`, `stat.rs` | `c3-main`, `s-all-statuses`, `s-hover-status` | Agent message in the glyph tooltip (AC-STAT-16). |
| M3.U5 resume UI | `state.rs`, `stat.rs` | `s-resuming`, `s-resume-failed`, `s-safe-mode` | |
| M3.U6 window attention | `tray.rs` (window title count) | `s-notify`, `s-unfocused` | Title count only: no flash or urgency hint (AC-TRAY-23). |
| M3.U7 agent actions | `key.rs`, `tabs.rs` | `c3-main`, `s-new-tab-chooser`, `s-quick-launch` | Chooser lists only programs on PATH, with chords (AC-TABS-21); quick-launch chords (AC-TABS-25). |
| M3.U13 section splitters | `panel.rs` | `s-panel-sections` | Drag, clamps, caps in `ui.json`, reset (AC-PANEL-42, AC-PANEL-43). |
| Alpha 8 own notifications | `notices.rs` (who shows and plays each choice, the window, its time), `tray/notices.rs` (from the tray with a real core), `tests/notify_window.rs` (the real window) | `s-notices` | MAN-NOTICE |
| M3.U9 notifications | `tray.rs` (unit: triggers, 5 s rate limit, payload templates, platform icon route, click → focus) | `s-notify` and `s-notify-no-toasts` (FIXTURES §7.11), `f3-tray-toast` | MAN-TOAST-*. |
| M3.A14 skill install (UI: Agents page, D47) | `panel.rs` (PANEL-34–41) | `s4-skills`, `s4-skills-installed` | Element ids and goldens are provisional until `docs/mockups/skills-page.html` is final. |
| M3.U10 animated status | `stat.rs`, `perf.rs` | `s-spinner-steps`, `s-reduced-motion`, `s-os-reduced-motion`, `s-unfocused`, `s-minimized`, `s-tray-only` | MAN-RM. |
| M3.U11 search (was Go to session) | `pal.rs` | `f3-go-to-session`, `s-go-to-session-message` | Search matches the agent message (AC-PAL-26). |
| M4.U1 watched gate | `usage.rs` (interact: `app.view` requests) | `s-unfocused`, `s-env-native` | |
| M4.U2 rail usage | `usage.rs` | `c3-main`, `s-usage-thresholds`, `s-usage-error`, `s-usage-none`, `s-usage-accounts` | |
| M4.U3 usage action | `usage.rs`, `pal.rs` | `c3-usage` | |
| M4.U4 collapsed | `panel.rs`, `tabs.rs` | `c3-collapsed` | |
| M4.U6 popover | `usage.rs` | `c3-usage` | |
| M5.U1 OLED AA | `type_.rs` on the Windows job | `c3-main` | MAN-OLED. |
| M5.U2 perf + layout | `perf.rs`, all `layout` ACs at `s-scale-*`, `s-narrow`, `s-short-window` | | |
| M5.U3 a11y | `a11y.rs` complete | `s-keyboard-walk` (element-ID coverage), `s-ui-zoom` | MAN-SR, MAN-RM. |
| M5.B4 UI smoke | CI `smoke-2204` | | |
| M5.B5 icon assets | `tray.rs` (unit: 16 px rasters equal the hand-drawn SVGs pixel for pixel; light/dark variants; shipped asset set, AC-TRAY-26) | `s-tray-light`, `s-tray-dark`, `f3-tray-toast` | |
| M5.D1 upgrade flow | `state.rs` | `s-update-pending`, `s-update-pending-idle`, `s-update-pending-work`, `s-update-refused` | The guarded `core.restart {if_idle:true}` is always sent first. |
| M5.X5 budgets | `perf.rs` (code-property rows); `perf_budgets.rs` (`bench`) | `s-gate-grid`, `s-first-frame`, `s-tray-only`, `c3-main` | Timing, RSS and presentation rows are `bench` (§3.9), recorded as AC-BUD rows. |

---

## 12. Things M0.S3 must confirm (assumptions in this plan)

1. lavapipe in the pinned `ubuntu:22.04` container selects a Vulkan adapter, and `render_to_image` returns exact quad colours (Herdr does this on hosted Ubuntu; the 22.04 Mesa version is unverified).
2. [INFERENCE] wgpu GL renders headless on llvmpipe through EGL surfaceless; otherwise `ui-linux-gl` runs under Xvfb.
3. Which Windows pixel fallback works (§1.1) on `windows-2025` and in the WARP VM.
4. `CosmicTextSystem::new_without_system_fonts` + the embedded fonts render Geist, JetBrains Mono and every Symbols NF codepoint in `ui-spec [icons]` without missing-glyph reports.
5. `Tracked` element bounds equal `debug_bounds` for the same id (the harness self-test in `smoke.rs`, built in M1.U0).
6. AccessKit's tree JSON exposes names and roles for `div`-based controls on the TestPlatform after `simulate_accessibility_activation()`.

## Sources

- GPUI 0.3.0 crates: https://crates.io/crates/gpui/0.3.0, https://crates.io/crates/gpui_platform/0.3.0 (features list: no `render-to-image`; `test-support`, `bench-support`, `inspector`), sources read locally as cited in §1.1.
- Upstream GPUI repo after 0.3.0: https://github.com/zed-industries/gpui/blob/main/crates/gpui_platform/src/gpui_platform.rs, https://github.com/zed-industries/gpui/blob/main/crates/gpui_platform/tests/renderer.rs.
- Herdr: `/home/mojangplsfix/projects/_refs/herdr-app/tests/shot_pixels.rs`, `src/sprites.rs:385-430`, `src/terminal.rs:5000-5060`, `Cargo.toml:20-21,41-58`, `vendor/PATCHES.md` (G1, W1, L2), `.github/workflows/ci.yml:96-161`.
- Zed: https://github.com/zed-industries/zed/blob/main/crates/zed/src/visual_test_runner.rs, https://github.com/zed-industries/zed/pull/53408.
- WARP: https://learn.microsoft.com/en-us/windows/win32/direct3darticles/directx-warp. Mesa: https://docs.mesa3d.org/drivers/llvmpipe.html, https://docs.mesa3d.org/envvars.html.
- GPUI accessibility guide: https://gpui.rs/docs/app/accessibility/. WCAG 2.1: https://www.w3.org/TR/WCAG21/#dfn-contrast-ratio.
- pixelmatch: https://github.com/mapbox/pixelmatch.
