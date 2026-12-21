# M0.S3 (b) GPUI 0.3.0 gate: Linux / WSLg half

The spike code (`spikes/s3-gpui`, with its scripts and raw `out/` logs) has been removed; this report is the evidence.
Paths and commands below refer to commit c46c8be8, the last that has them: [spikes/s3-gpui](https://github.com/MojangPlsFix/zookeepr/tree/c46c8be8/spikes/s3-gpui).
`fetch-egl.sh` lives on as `ci/fetch-egl.sh` (extracts into `target/egl`).

Run on 2026-12-14. Covers the WSLg Wayland, WSLg X11 and llvmpipe columns of the S3 gate row (ROADMAP §M0), the headless checks of `ui/TEST-PLAN.md` §12, the `AppDriver` question (`testing/E2E.md` §2.6) and the M0.S7 accessibility investigation. The Windows native, Windows WARP and IME/dead-key rows are **NOT-RUN**: the Windows side has no MSVC Build Tools, and the IME/dead-key checks are manual.

Spike: `spikes/s3-gpui/`, a standalone cargo project (the root workspace has `exclude = ["spikes"]`).

## Verdict

**Linux half: PASS with fallback (user signed off 2026-12-14)**

Decisions recorded in DECISIONS D25a and D28 (details in [§9.7](#97-decisions-signed-off-by-the-user)):
1. X11 idle fix: the 69-line `gpui_platform_linux` patch is accepted (same design as upstream zed#67766), logged in `PATCHES.md`.
2. Memory budget follows Herdr: private memory (`RssAnon` on Linux, `PrivateUsage` on Windows, `ri_phys_footprint` on macOS), not total RSS. Budgets: ≤ 120 MB with a window, ≤ 40 MB tray-only after settling.
3. No `malloc_trim`. The llvmpipe-GL tray-only case (41.7 MiB `RssAnon`) is an accepted exception for the software-rendering P2 profile; default and hardware paths keep 40 MB.
4. Fonts: ship static Geist Regular 400, Medium 500 and SemiBold 600 (GPUI 0.3.0 ignores variable-font weights).
5. Dozen: keep the app's WSL-only self re-exec with `VK_LOADER_DRIVERS_DISABLE='*dzn*'` (≈ 2 ms, no `unsafe`).
6. Patch location: `vendor/` (moved from `patches/`).

The Windows native, WARP and IME rows stay NOT-RUN (blocked on MSVC Build Tools).

> **Rerun with fixes (same day):** see [§9 Fallback rerun](#9-fallback-rerun). With the Dozen re-exec, the `blocking` patch and the X11 refresh patch, the Linux half passes every measured item except total-RSS. Under the private-memory budget adopted in D25a, the RSS items pass too. The tables below are the "before" state.

**Linux half: FAIL as measured.** Three gate items fail: idle wakeups, RSS (window and tray-only), and first-frame time in the default WSLg environment. Rendering, redraw fps, tray-mode behaviour, headless readback and the `AppDriver` pump all pass.

Every failure has an identified root cause (§4). Two of them have a small fix of the kind the gate's fallback column allows ("a small documented backend fix (feature flag or a patch logged in `PATCHES.md`), rerun"):
- Disable the Dozen Vulkan ICD for the app process.
- Patch the `blocking` crate's idle pool loop.

The X11 refresh loop and the RSS budgets need a GPUI patch or a budget decision. Main and the user must decide this before any `M1.U*` work.

| Gate item (S3 row) | WSLg Wayland | WSLg X11 (`WAYLAND_DISPLAY=`) | llvmpipe (`wslg-soft`, GL) |
|---|---|---|---|
| Exact pins `gpui =0.3.0`, `gpui_platform =0.3.0`, explicit `x11` + `wayland` | PASS | PASS | PASS |
| Logs compositor, selected adapter, wgpu backend, RSS, fps | PASS | PASS | PASS |
| `#000` window, Geist text, static 200×60 JetBrains Mono grid | PASS | PASS | PASS |
| Renders the font fixture correctly | PASS (spike subset, §3.4); full B9 fixture NOT-RUN | same | same |
| 0 app-owned timers idle unfocused | PASS (none in the spike) | PASS | PASS |
| Observed app wakeups ≤ 1/s, 3 × 60 s unfocused | **FAIL** 103.3/s | **FAIL** 163.3/s | **FAIL** 4.08/s |
| First frame p95 < 300 ms warm | **FAIL** 750 ms | **FAIL** 526 ms | PASS 175 ms |
| No white flash | NOT-RUN (no screen capture on WSLg, §6) | NOT-RUN | NOT-RUN |
| RSS ≤ 120 MB | **FAIL** 250 MiB | **FAIL** 243 MiB | **FAIL** 183 MiB |
| Zero-window tray-only mode: process stays alive, window and GPU resources destroyed, events received | PASS (GPU device dropped; Dozen leaks one `/dev/dxg` fd) | PASS (same) | PASS |
| Tray-only RSS ≤ 40 MB after settling | **FAIL** 138 MiB | **FAIL** 131 MiB | **FAIL** 100 MiB |
| Full redraw 200×60 ≥ 30 fps (p5) | PASS 56.1 | PASS 58.3 | PASS 58.6 (P2) |
| Dead keys (US-Intl, DE) commit text | NOT-RUN (manual) | NOT-RUN (manual) | n/a |
| Windows native, Windows WARP, CJK IME rows | NOT-RUN (blocked: no MSVC / manual) | | |

The RSS and wakeup figures are measured after 3 min idle.

Headless and `AppDriver` checks (S3 also owns these):

| Item | Result |
|---|---|
| Headless readback on lavapipe (Vulkan, this host) | PASS: exact pixel asserts. Same result with the Dozen ICD present. |
| Headless readback on llvmpipe GL with no display at all (TEST-PLAN §12.2) | PASS. EGL works without a display, so no Xvfb is needed. Output is byte-identical to the lavapipe PNG. Needs libEGL (§4.5). |
| Headless readback on lavapipe in `ubuntu:22.04` (§12.1) | NOT-RUN: the Docker Desktop engine is not running (`npipe dockerDesktopLinuxEngine` missing). |
| Headless readback on WARP (§12.3) | NOT-RUN (Windows) |
| `AppDriver`: headless window pumped by a real external thread | **PASS (yes)**, with the conditions listed in §5 |
| AccessKit tree JSON: names, roles, focus (§12.6) | PASS |

## 1. Pins and environment

Crates (from `spikes/s3-gpui/Cargo.lock`):

| Crate | Version | Checksum |
|---|---|---|
| `gpui` | =0.3.0 | `92c8921628e3982138048a3f759d156040a440ca299c99977a8472e4c311035c` |
| `gpui_platform` | =0.3.0 | `7efcdfacb024cdf0e542353fb81900d74208ccf616cae844d9e7442a106d42d1` |
| `gpui_platform_linux` | 0.3.0 | `661f1ddbc3dd778f083f4bdffc931dfc13ad02c6d4c1b6b434c4b85dbcf12f51` |
| `gpui_renderer_wgpu` | 0.3.0 | `4e18c61ed6fc8c58788a14d847138a601f80e35298c7a51c03e5063624ab1a60` |
| `wgpu` / `wgpu-hal` | 31.0.1 | `317ad732…a9b4cf` / `97ba5a34…55e2db` |
| `accesskit` / `accesskit_unix` | 0.24.1 / 0.22.1 | |
| `blocking` | 1.7.0 | `a70e4329df6cb94385eed412ec92375c3cdd8a6e502493d1229b6414e4036dfa` |

Notes on the pins:
- crates.io has `gpui 0.3.0` (published 2026-12-09) and `gpui_platform 0.3.0` (2026-12-09), so no substitution was needed.
- herdr-app uses the `gpui-pre` fork (`=0.3.14`), which is not what D25 pins.
- `gpui_platform`'s default features are only `["multithreaded"]`. `x11` and `wayland` must be listed explicitly, as the gate requires; the spike uses `default-features = false, features = ["x11", "wayland"]`.
- `gpui` uses `default-features = false, features = ["font-kit"]`.

Spike fonts are downloaded by `fetch-fonts.sh` and SHA-256-checked. They are not committed; M0.B9 owns licence clearance.
- Geist v1.10.0: `Geist-{Regular,Medium,SemiBold}.ttf` from https://github.com/vercel/geist-font/releases/download/v1.10.0/geist-font-v1.10.0.zip
- JetBrains Mono 2.304: Regular + Italic from https://github.com/JetBrains/JetBrainsMono/releases/download/v2.304/JetBrainsMono-2.304.zip
- Symbols Nerd Font Mono v3.5.1: from https://github.com/ryanoasis/nerd-fonts/releases/download/v3.5.1/NerdFontsSymbolsOnly.zip

Host:
- Fedora 45 on WSL2 with WSLg 1.0.79 (Weston 9.0.0, XWayland), 16 threads, NVIDIA RTX 5080.
- Mesa 26.2.8. The Vulkan ICDs are lavapipe and Dozen (D3D12); GL is llvmpipe.
- The display reports scale 1. The window is 1640×1080 logical.

What GPUI 0.3.0 selects on WSLg:

| Config | Compositor (`App::compositor_name`) | Selected adapter (wgpu log) | Backend | `GpuSpecs.is_software_emulated` |
|---|---|---|---|---|
| WSLg Wayland | `Wayland` (Weston 9.0.0) | `llvmpipe (LLVM 23.1.5, 256 bits)` | Vulkan (lavapipe) | true |
| WSLg X11 | `X11` (XWayland) | `llvmpipe (LLVM 23.1.5, 256 bits)` | Vulkan (lavapipe) | true |
| llvmpipe `wslg-soft` | `Wayland` | `llvmpipe (LLVM 23.1.5, 256 bits)` | Gl | true |

GPUI never gets GPU acceleration on WSLg, for two reasons:
- `vulkaninfo` lists Dozen on the RTX 5080, but its `conformanceVersion` is 0.0.0, and wgpu-hal 31 hides non-conformant adapters (`vulkan/adapter.rs:2572`) unless `InstanceFlags::ALLOW_UNDERLYING_NONCOMPLIANT_ADAPTER` is set. GPUI builds its instance with `InstanceFlags::default()` (= `from_build_config`, no env override; `gpui_renderer_wgpu/src/wgpu_context.rs:492-498`).
- Fedora's GL stack is llvmpipe.

So every WSLg run is CPU rendering.

## 2. Reproduce

```sh
cd spikes/s3-gpui
./fetch-fonts.sh                      # fonts/ (SHA-256 verified)
./fetch-egl.sh                        # only if libEGL.so.1 is missing (see §4.5): extracts mesa-libEGL + libglvnd-egl into .egl/
. ~/.cargo/env
cargo build --release                 # own target dir: spikes/s3-gpui/target
./measure.sh                          # default configs: wayland x11 soft -> out/<cfg>.log (+ .stderr); before-logs in out/before/
./measure.sh soft                     # one config; WARM_RUNS / IDLE_SECS / BENCH_SECS override 10 / 60 / 10
TIMING_ONLY=1 ./measure.sh wayland    # first-frame + bench only -> out/<cfg>-timing.log (load-sensitive; run on an idle machine)
cargo test --release -- --test-threads=1 --nocapture                                     # headless, default env
VK_LOADER_DRIVERS_SELECT='*lvp*' S3_SHOT_LABEL=lavapipe-vulkan cargo test --release -- --test-threads=1 --nocapture
env -u WAYLAND_DISPLAY -u DISPLAY LIBGL_ALWAYS_SOFTWARE=1 VK_LOADER_DRIVERS_DISABLE='*' \
  LD_LIBRARY_PATH=$PWD/.egl/usr/lib64 __EGL_VENDOR_LIBRARY_DIRS=$PWD/.egl/usr/share/glvnd/egl_vendor.d \
  S3_SHOT_LABEL=llvmpipe-gl cargo test --release -- --test-threads=1 --nocapture
```

Configs (environment set by `measure.sh`):
- `wayland`: the default WSLg session.
- `x11`: `WAYLAND_DISPLAY=`.
- `soft`: `LIBGL_ALWAYS_SOFTWARE=1 VK_LOADER_DRIVERS_DISABLE='*'` (the `just wslg-soft` recipe), plus the local EGL.
- `wayland-lvp` / `x11-lvp` (diagnostic): `VK_LOADER_DRIVERS_SELECT='*lvp*'`, so the Dozen ICD is never loaded.

`s3-gpui` modes:
- `first-frame`
- `idle --secs N` (three windows of N s)
- `bench --secs N`
- `tray --idle-secs N`
- `thief --secs N`: a small focused window in a second process, so the measured window is unfocused. WSLg focuses new windows even with `WindowOptions::focus: false`, and `App::activate` is not implemented on Linux.

`S3_NO_A11Y=1` builds the app with `Application::new_inaccessible`.

Methodology:
- **First frame.** Measured from a realtime stamp the runner takes just before `exec` (`$EPOCHREALTIME`) to the second next-frame callback, which runs when the platform asks for the frame after the first present. `painted_ms` is when the last element of the first frame was painted. There are 10 warm runs after 1 cold run.
- **Wakeups.** The sum of `voluntary_ctxt_switches + nonvoluntary_ctxt_switches` over `/proc/self/task/*`, sampled by a one-shot timer at the start and end of each 60 s window. `pidstat` and `perf` are not installed. The sampling itself costs about 5 switches per window (`Timer:2`, one main-thread wake, two executor workers), i.e. 0.08/s.
- **RSS.** `VmRSS`, split into `RssAnon` and `RssFile`. 1 MiB = 1024 KiB.
- **fps.** Every frame shifts all 12,000 cells, so all 60 rows are reshaped and repainted. Intervals are taken between paint timestamps for 10 s after a 1 s warm-up. `inactive_frame_interval: None`, because GPUI otherwise caps inactive windows at about 30 fps.

## 3. Measurements

### 3.1 First frame (warm, n = 10)

| Config | p50 presented | p95 presented | p95 painted | Cold |
|---|---|---|---|---|
| wayland | 544.5 ms | **750.4 ms** | 675.4 ms | 732.5 ms |
| x11 | 514.6 ms | **526.3 ms** | 496.3 ms | 550.8 ms |
| soft (GL) | 160.9 ms | 174.9 ms | 109.8 ms | 142.9 ms |
| wayland-lvp | 139.9 ms | 151.8 ms | 96.5 ms | 152.8 ms |
| x11-lvp | 124.3 ms | 137.0 ms | 105.1 ms | 131.0 ms |

The extra ~400 ms in `wayland`/`x11` is the Vulkan loader loading Dozen. Dozen then fails `ID3D12DeviceFactory::CreateDevice` ("MESA: error" in `out/*.stderr`) before wgpu settles on lavapipe.

### 3.2 RSS (MiB)

| Config | After first frame (total / anon / file) | After 3 min idle (total / anon) | During bench |
|---|---|---|---|
| wayland | 234 / 60 / 153 | **250** / 60 | 259 |
| x11 | 234 / 59 / 154 | **243** / 60 | 251 |
| soft | 176 / 79 / 90 | **183** / 79 | 184 |
| wayland-lvp | 149 / 45 / 83 | **171** / 45 | 172 |
| x11-lvp | 149 / 45 / 83 | **157** / 46 | 165 |

`smaps` breakdown of a `wayland` window process (KiB):

| Mapping | KiB |
|---|---|
| `libLLVM.so.23.1` (lavapipe/llvmpipe JIT) | 49,940 |
| `libnvidia-gpucomp.so` (loaded by the Dozen probe) | 48,960 |
| `[heap]` | 37,804 |
| `libnvwgf2umx.so` (NVIDIA D3D12 UMD, Dozen probe) | 24,404 |
| `s3-gpui` binary (314 MB on disk, mostly debuginfo; 20 MB resident) | 19,716 |
| `memfd:allocation` + `memfd:mesa-shared` (lavapipe swapchain/staging) | 16,096 + 13,912 |

The anonymous footprint (45–81 MiB) fits the budget. File-backed driver code does not.

### 3.3 Idle wakeups, unfocused (3 × 60 s, `active=false`, 0 frames painted)

| Config | Window 1 / 2 / 3 (per s) | Busiest threads (per 60 s) |
|---|---|---|
| wayland | 103.32 / 103.37 / 103.35 | main 5,944 · `blocking-1` 120 · `blocking-2` 120 |
| x11 | 163.30 / 163.30 / 163.32 | main 5,944 · X11 refresh 3,599 · `blocking-1` 120 · `blocking-2` 120 |
| soft | 4.08 / 4.08 / 4.08 | `blocking-1` 120 · `blocking-2` 120 · `Timer` 2 |
| wayland-lvp | 4.08 / 4.08 / 4.08 | `blocking-1` 120 · `blocking-2` 120 · `Timer` 2 |
| x11-lvp | 64.05 / 64.05 / 64.17 | main (X11 refresh) 3,599 · `blocking-1` 120 · `blocking-2` 120 |

With `BLOCKING_MAX_THREADS=1`, `wayland` with `VK_LOADER_DRIVERS_DISABLE='*dzn*'` measures 2.50/s over 10 s windows, all of it from one `blocking-1` thread plus sampling. Without the pool, the residual over 60 s windows is the ~0.08/s sampling cost.

### 3.4 Rendering and font fixture

- The windowed app shows a `#000` background, Geist 14 px UI text (semibold title + regular subtitle), and a static 200×60 JetBrains Mono 13/16 px grid with 8 ANSI-coloured runs per row.
- Above the grid is a fixture row in JetBrains Mono with Symbols Nerd Font Mono as the `FontFallbacks`:
  - cod-claude U+EC82, cod-openai U+EC81, cod-terminal U+EA85, cod-robot U+EC20, cod-copilot U+EC1E;
  - powerline U+E0B0–E0B3, oct/dev/fa/seti icons, and plane-15 md-language_rust U+F1617;
  - box drawing, blocks, Braille, ✓✗●○.
- Windowed: `missing_glyphs=0` in every config. The platform `CosmicTextSystem` also loads system fonts, so the missing Braille glyphs silently fell back to a system font.
- Headless with `CosmicTextSystem::new_without_system_fonts("Geist")` + embedded fonts (TEST-PLAN §12.4):
  - Every NF icon, powerline, box and block glyph resolves.
  - The only `on_missing_glyphs` reports are the six Braille graphemes. Neither JetBrains Mono 2.304 nor Symbols Nerd Font Mono 3.5.1 has U+2800–28FF.
  - This is consistent with D28, which says Braille is drawn as sprites. The app must not rely on system-font fallback for it.
- Screenshots: `out/headless-lavapipe-vulkan.png` and `out/headless-llvmpipe-gl.png`. They are GPUI readbacks of the same scene and byte-identical across backends; the default environment, with Dozen loaded, also produced an identical file. A live Linux window cannot be read back in 0.3.0 (§6).

### 3.5 Full redraw, 200×60 (10 s)

| Config | Mean fps | p5 fps | p50 / p95 / max frame (ms) |
|---|---|---|---|
| wayland | 59.1 | 56.1 | 17.06 / 17.81 / 20.86 |
| x11 | 60.0 | 58.3 | 16.68 / 17.17 / 17.41 |
| soft (GL, P2) | 60.3 | 58.6 | 16.55 / 17.06 / 17.63 |
| wayland-lvp | 58.7 | 56.3 | 17.12 / 17.75 / 18.77 |
| x11-lvp | 60.0 | 57.9 | 16.68 / 17.26 / 20.88 |

Every config is capped by vsync (`PresentMode::Fifo`), so headroom above 60 fps was not measured.

### 3.6 Zero-window tray-only mode

Sequence (`tray` mode, `QuitMode::Explicit`):
1. Open the window.
2. `Window::remove_window`.
3. `App::request_windowing(WindowingRequest::Headless)`: the platform drops the display connection, and `compositor_name()` becomes `headless`.
4. A real OS thread sends 3 events on a futures channel; a foreground task receives them.
5. Settle 12 s, then `malloc_trim(0)`.
6. Idle 60 s.
7. `request_windowing(Windowed(GraphicalEnvironment::detect()))` and reopen the window.

| Config | Windowed | Window closed | Headless settled (total / anon, threads) | After `malloc_trim` (total / anon / file) | Idle wakeups | Events | Reopen |
|---|---|---|---|---|---|---|---|
| wayland | 244 | 219 | 172 / 55, 66→26 | **138** / 21 / 117 | 4.08/s | 3/3 | ok |
| x11 | 235 | 218 | 171 / 55, 69→26 | **131** / 14 / 117 | 4.08/s | 3/3 | ok |
| soft | 182 | 162 | 132 / 42, 59→26 | **100** / 11 / 90 | 4.08/s | 3/3 | ok |
| wayland-lvp | 157 | 127 | 113 / 31, 60→26 | **92** / 10 / 82 | 4.08/s | 3/3 | ok |
| x11-lvp | 149 | 126 | 114 / 32, 61→26 | **92** / 10 / 82 | 4.08/s | 3/3 | ok |

Results:
- The window and the GPU device are destroyed: the llvmpipe worker threads exit (to 26 threads) and anon memory drops to 10–21 MiB. With Dozen loaded, one `/dev/dxg` fd stays open.
- The process stays alive and receives events.
- The budget misses because loaded driver libraries (`libLLVM`, plus the NVIDIA UMD with Dozen) and the binary stay mapped.
- Without `malloc_trim`, another ~32 MiB of freed heap stays resident.

## 4. Root causes and candidate fixes

1. **Dozen ICD side effects (WSLg default environment).** Mesa's Dozen ICD is installed with `mesa-vulkan-drivers`. It is loaded and probed, it fails, and wgpu hides it anyway. The probe costs:
   - about 400 ms of first frame;
   - 72 MiB of NVIDIA user-mode driver mappings;
   - one leaked `/dev/dxg` fd;
   - about 99 main-thread wakeups per second while a window exists.

   The fix is to disable it for the app process (`VK_LOADER_DRIVERS_DISABLE='*dzn*'`). The `*-lvp` rows show the effect: p95 first frame 152/137 ms, 149 MiB, 4.08 wakeups/s. On WSL this must be in the environment before the Vulkan loader runs. Two options:
   - the launcher, desktop entry, or `wslg` recipe sets it;
   - the app sets it at the top of `main` before any thread starts. `std::env::set_var` is `unsafe` in edition 2024, which the workspace's `unsafe_code = "deny"` forbids, so this option needs an exception.

   Decision needed (Main).
2. **`blocking` 1.7.0 idle pool, 4 wakeups/s in every config, windowed and tray.** In `blocking-1.7.0/src/lib.rs:295-308`, an idle pool thread waits with `cvar.wait_timeout(500 ms)`. It exits only when `thread_count > thread_limit` (default 500) **and** the wait timed out, so pool threads never retire and each wakes 2×/s forever. Two such threads exist, from zbus (accesskit_unix, ashpd portal), smol and oo7 in `gpui_platform_linux`. Fixes:
   - a one-line patch (retire on timeout when idle), vendored and logged in `PATCHES.md`, or an upstream fix;
   - `BLOCKING_MAX_THREADS=1` only halves the rate.
3. **X11 refresh loop, 60 wakeups/s while any X11 window exists, idle or not.** `gpui_platform_linux-0.3.0/src/linux/x11/client.rs:2057-2094` (`start_refresh_loop`) re-arms a calloop timer every refresh interval unconditionally. Wayland is driven by frame callbacks and does not do this. A fix needs a GPUI patch that pauses the timer while the window is clean. Without it, WSLg X11 cannot meet ≤ 1/s.
4. **RSS budgets (120 MB windowed / 40 MB tray).** With software rendering, about 50 MiB of `libLLVM` plus the binary are mapped and stay mapped after the GPU device is dropped. The best measured config is 149–171 MiB windowed and 92 MiB tray-only. Anonymous memory alone is 45 MiB and 10 MiB.

   Meeting 40 MB tray-only on llvmpipe would need one of:
   - a separate tray process;
   - re-exec into a GPU-free tray process;
   - a budget measured as anon/PSS rather than RSS.

   These are D25/D12 decisions, not backend flags. [INFERENCE] On a hardware GPU (Windows D3D11, native Linux) the LLVM mapping is absent and the numbers will differ. They were not measured here.
5. **libEGL missing on this Fedora image.** `mesa-libEGL` and `libglvnd-egl` are not installed. wgpu's GL backend then fails with `unable to open libEGL` → "Failed to create surface for any enabled backend: {}", so `just wslg-soft` (M0.B4) cannot open a window here. `fetch-egl.sh` extracts the two RPMs locally (no sudo) for the measurements. The real fix is `sudo dnf install mesa-libEGL libglvnd-egl`, a user action. CI images for the GL job need `libegl1`/`libegl-mesa0` likewise.

## 5. `AppDriver` question (E2E §2.6, M1.X8)

**Answer: yes, `HeadlessAppContext` can be pumped by wake-ups from real external threads. The `weston --backend=headless` / hidden-window fallback is not needed on Linux.**

Experiment (`tests/headless.rs`, `appdriver_external_thread_pumps_headless_window`):
1. `HeadlessAppContext::with_platform(CosmicTextSystem::new_without_system_fonts, (), current_headless_renderer)`.
2. A 64×64 window whose background colour is model state.
3. A foreground task (`cx.spawn`) awaiting a `futures::channel::mpsc` receiver.
4. A real `std::thread` ("fake-connection") sending 6 colours 60 ms apart with real sleeps.
5. The driver loop:

   ```text
   loop { run_until_parked(); if a new message was applied { draw; render_to_image; assert pixel == colour } else { std::thread::park_timeout(2 s) } }
   ```

Result on lavapipe (Vulkan) and on llvmpipe (GL, no display):
- 6/6 messages applied and rendered, with exact pixel asserts;
- 7 parks, **0 park timeouts** (every wake unparked the driver);
- max send→apply latency **0.06–0.08 ms**.

How it works:
- `TestScheduler::schedule_local` and `schedule_background_with_priority` set `unparked` and call `thread.unpark()` on the thread that created the context (`gpui_scheduler-0.3.0/src/test_scheduler.rs:608-659`).
- A waker fired from a foreign thread therefore both queues the runnable and wakes a driver blocked in `std::thread::park`.

Conditions for M1.X8:
- **Call `HeadlessAppContext::allow_parking()`.**
  - Without it, the pump still works (`appdriver_pump_without_allow_parking`, 0 timeouts).
  - However, every foreign-thread wake runs `assert_correct_thread`, which captures a symbolized backtrace for a "not deterministic" error. That measured 221–247 ms per wake with debuginfo. `#[gpui::test]`'s `end_test` would panic on it; `HeadlessAppContext` never calls `end_test`.
- **Block in the driver's own `std::thread::park`/`park_timeout`, never in the scheduler's `block`.** The scheduler's `park()` has a hard 15 s panic ("Test timed out after 15 seconds while parking"), which an idle E2E journey would hit.
- **Real IO must run on real threads** (std threads or `PlatformDispatcher::spawn_realtime`) and feed channels.
  - Under `TestDispatcher`, `background_executor().spawn` runs on the driver thread during `run_until_parked`, so a blocking read there stalls the UI loop.
  - The app's `CoreTransport` reader threads already fit this model (D14).
- **Timers use the fake clock.**
  - `BackgroundExecutor::timer` fires only on `advance_clock` / `advance_clock_to_next_timer`, or while the scheduler itself parks with parking allowed.
  - The control protocol's `advance <ms>` maps onto this.
  - Any app timer that must elapse in real time during a journey needs the driver to advance the clock by real elapsed time between pumps.
- `TestScheduler` randomizes runnable order (`SEED`, default 0). Journeys must not depend on the order of independent tasks.
- With no adapter at all, `current_headless_renderer()` returns `Err`, and `open_window` then fails (`VK_LOADER_DRIVERS_DISABLE='*'` without libEGL → 3 tests panic in `open_window`). The `no-gpu` backend must pass `|| Ok(None)` explicitly, as TEST-PLAN §2.5 already says.

## 6. Other observations

- **No live-window readback on Linux.** `PlatformWindow::render_to_image` keeps the default "not implemented for this platform" body (`gpui-0.3.0/src/platform.rs:1552`); only `TestWindow` implements it. `grim` and ImageMagick `import` are not installed, so the screenshots are headless readbacks of the same scene.
- **No white flash: NOT-RUN.** This needs a frame capture of the compositor. X11 windows are created without a background pixel, and Wayland surfaces have no buffer before the first frame, so a white flash is not expected from GPUI itself [INFERENCE]. Verify by eye or with a capture tool.
- **WSLg focus.** WSLg activates every new window even with `focus: false`, and `App::activate` logs "activate is not implemented on Linux". The unfocused runs used the `thief` window; `active=false` was confirmed in every idle window.
- **Cursor theme.** Wayland logs `Unable to fallback on default cursor icon 'left_ptr' for theme 'default'` on this image.
- **AT-SPI bus.** zbus warns `Could not activate remote peer 'org.a11y.Bus'` (§7) and continues.
- **Inactive frame cap.** `WindowOptions::inactive_frame_interval` defaults to about 30 fps for inactive windows. `low_power_frame_interval` defaults to about 30 fps, and `thermal_frame_interval` to about 60 fps.
- **Live mode switching.** GPUI 0.3.0 can switch windowing modes at runtime (`App::request_windowing`, `WindowingModes`, `GraphicalEnvironment`; `examples/toggle_headless.rs`). This is the mechanism the tray-only mode uses. A switch fails while any window is open.

## 7. M0.S7 accessibility (GPUI 0.3.0 source)

Architecture:
- GPUI builds an AccessKit `TreeUpdate` every frame while assistive technology is connected (`src/window/a11y.rs`).
- The platform adapters are:
  - **Linux:** `accesskit_unix` 0.22.1 (AT-SPI over D-Bus), wired into both the Wayland and the X11 window (`gpui_platform_linux/src/linux/{wayland,x11}/window.rs`, `a11y_tree_update`);
  - **Windows:** `accesskit_windows` (UI Automation), in `gpui_platform_windows/src/window.rs:1113-1170`.
- `Application::new_inaccessible` turns all of it into no-ops.

Supported APIs:

| Area | API | Notes |
|---|---|---|
| Accessible name / description | `.aria_label`, `.aria_description` on `StatefulInteractiveElement` (element needs an `id`) | Text elements export their text as the node value |
| Role | `.role(accesskit::Role)` | A node is produced only for elements with an id **and** a role; `GenericContainer` is filtered out |
| Automation id | `.accessibility_id(..)` | Maps to UIA `AutomationId` and AT-SPI `AccessibleId` where the adapter supports it |
| Shortcuts | `.aria_keyshortcuts(..)` | Announced only; it does not create a keymap |
| States / values | `.aria_selected/expanded/toggled`, numeric value/min/max/step, `.aria_value`, `.aria_placeholder`, orientation, level, position/size in set, row/column index/count | |
| Keyboard focus | `FocusHandle`, `.track_focus`, `window.focus`, `focus_next/prev`, tab groups | The a11y tree reports GPUI focus (`gpui_focus`) |
| Composite widgets | `.aria_active_descendant()` | Honoured only while an ancestor has focus |
| Actions from AT | `.on_a11y_action(AccessibleAction::…)`, `Window::on_a11y_action` | Focus is wired automatically for focusable nodes |
| Custom content | `.a11y_synthetic_children(|b| …)` with raw `accesskit::Node`s, `Element::write_a11y_info` | This is the route for terminal text runs |
| Runtime state | `Window::is_a11y_enabled/is_a11y_active` | Skip a11y-only work when no AT is connected |
| Tests | `Window::debug_a11y_tree_json`, `VisualTestContext::simulate_accessibility_activation` (TestAppContext only) | |
| Reduced motion | `App::reduce_motion/set_reduce_motion` | No platform crate reads the OS setting (TEST-PLAN §1.1) |

Verified (`a11y_tree_exposes_names_roles_and_focus`, tree in `out/a11y-tree.json`):
- After activation the tree has `Application "zookeepr"` → `Button "New session"` (shortcut `Control+Shift+N`), `Button "Settings"`, `Label "2 agents need attention"`.
- `gpui_focus` follows `window.focus(&settings)`.
- `focus_prev` moves to New session.

Limitations and gotchas:
- **Tab order lives on the `FocusHandle`.** `.tab_stop(true)` / `.tab_index(n)` on the element did not register a tab stop for a tracked handle (`tab_stop_count: 0`, and `focus_prev` did nothing). `TabStopMap::insert` reads `FocusHandle::tab_stop` / `tab_index` (`src/tab_stop.rs:71`), so create handles with `cx.focus_handle().tab_index(n).tab_stop(true)`.
- **No first-class live-region or announcement API.** Toasts and attention changes would need a synthetic node with `accesskit::Node::set_live` [INFERENCE: untested].
- **`simulate_accessibility_activation` is unreachable from `HeadlessAppContext`.** It exists only on `VisualTestContext`, because `test_window` is `pub(crate)`. The UI harness's `a11y` method must use `TestAppContext`/`VisualTestContext`, or the `AppDriver` build must activate a11y another way.
- **Live screen-reader check on WSLg: NOT-RUN.** `org.a11y.Bus` is activatable but its startup job fails (`at-spi2-core` is not installed; no sudo), so no AT-SPI registry exists to connect to. Orca on native Linux and NVDA/Narrator on Windows remain manual (MAN-SR). This inputs to M5.U3.
- Focus rings are app-drawn (D30a). GPUI provides focus state but no default ring.

## 8. Gaps

- **Windows** native, WARP, CJK IME and dead keys (US-Intl, DE) on all platforms: NOT-RUN.
- **No white flash:** NOT-RUN (no capture tool).
- **`ubuntu:22.04` lavapipe container (§12.1):** NOT-RUN (Docker engine down).
- **Fixture:** done in §9.5. The real B9 fixture is rendered with `assets/fonts/`.
- **Out of scope here:** the TEST-PLAN UI harness and `just ui-*` recipes (§12.5 `Tracked` bounds vs `debug_bounds`).
- **Fix verification:** done in §9. The fixes are now implemented and measured.

## 9. Fallback rerun

Also run on 2026-12-14. This follows the ROADMAP S3 fail action: "first a small documented backend fix (feature flag or a patch logged in `PATCHES.md`), rerun".
- Fixes: three backend fixes (§9.1–9.3), applied in `spikes/s3-gpui`. The two crate patches are vendored under `vendor/` and logged in the root `PATCHES.md`.
- Matrix: the same as §3, on WSLg Wayland, WSLg X11 and llvmpipe (`soft`).
- Load:
  - The full `./measure.sh` pass (`out/{wayland,x11,soft}.log`) ran while other agents were building, at loadavg 15–38. Idle wakeups, RSS and the fixture runs do not depend on load.
  - First-frame and fps come from a second `TIMING_ONLY=1` pass on a quiet machine, at loadavg 1.5–3.1 (`out/*-timing.log`).
  - The loaded timing pass is kept in `out/timing-loaded/` (wayland p95 317 ms, p5 fps 31–35) to show how load-sensitive these two items are.
- The before logs are in `out/before/`.

### Before / after

Before is §3 (default environment, Dozen loaded). After is with all three fixes. Idle and RSS values are after 3 min idle.

| Gate item | Gate | WSLg Wayland before → after | WSLg X11 before → after | llvmpipe `soft` before → after |
|---|---|---|---|---|
| Idle wakeups, 3 × 60 s unfocused (per window, /s) | ≤ 1/s | 103.3 → **0.10 / 0.08 / 0.10** | 163.3 → **0.13 / 0.10 / 0.15** | 4.08 → **0.10 / 0.18 / 0.12** |
| Tray-only idle wakeups (/s) | ≤ 1/s | 4.08 → **0.15** | 4.08 → **0.12** | 4.08 → **0.20** |
| First frame p95, warm n = 10 (p50) | < 300 ms | 750.4 → **172.6** (154.5) | 526.3 → **140.2** (134.2) | 174.9 → **168.2** (154.2) |
| Full redraw 200×60, p5 fps (mean) | ≥ 30 | 56.1 → **56.6** (58.8) | 58.3 → **58.3** (60.0) | 58.6 → **58.4** (60.1) |
| RSS (VmRSS) with window, MiB | ≤ 120 MB (114.4 MiB) | 250 → **165.5** FAIL | 243 → **157.8** FAIL | 183 → **183.5** FAIL |
| Tray-only RSS after settling + `malloc_trim`, MiB | ≤ 40 MB (38.1 MiB) | 138 → **82.7** FAIL | 131 → **82.5** FAIL | 100 → **101.2** FAIL |
| Proposed budget: anonymous memory with window, MiB (§9.4) | ≤ 120 MB | 60 → **45.7** PASS | 60 → **45.7** PASS | 79 → **79.6** PASS |
| Proposed budget: tray-only anonymous memory, settled → trimmed, MiB | ≤ 40 MB | 55 → 21 → **30.1 → 9.1** PASS | 55 → 14 → **30.5 → 9.2** PASS | 42 → 11 → **41.7 → 11.1** (PASS only after trim) |
| `/dev/dxg` fds left in tray mode | 0 | 1 → **0** | 1 → **0** | 0 → 0 |
| B9 font fixture (§9.5) | renders correctly | spike row only → **PASS** | → **PASS** | → **PASS** |

Same-session check of the Dozen fix: `wayland-dzn` (`S3_NO_REEXEC=1`, Dozen kept) measured first frame p95 565.9 ms (p50 548.7), against 172.6 ms with the re-exec, under the same quiet load.

### 9.1 Dozen ICD: self re-exec on WSL. PASS

`reexec_without_dozen()` is the first statement of `main` (`spikes/s3-gpui/src/main.rs`). It runs before any thread exists:
- **When it fires.** Only on WSL, detected by `WSL_DISTRO_NAME` or `/proc/sys/fs/binfmt_misc/WSLInterop`. It does nothing on a native Linux host.
- **What it does.** It calls `Command::new(current_exe()).arg0(argv0).args(rest).env("VK_LOADER_DRIVERS_DISABLE", "*dzn*").exec()`. `exec` keeps the PID, stdio and every other environment variable. No `unsafe` is needed; `std::env::set_var` would need it in edition 2024.
- **When it does not fire.** Any user-set loader filter wins: if `VK_LOADER_DRIVERS_DISABLE`, `VK_LOADER_DRIVERS_SELECT`, `VK_DRIVER_FILES` or `VK_ICD_FILENAMES` is set, there is no re-exec. `just wslg-soft` (`VK_LOADER_DRIVERS_DISABLE='*'`) therefore keeps its own setting.
- **If exec fails.** The app logs it and continues with Dozen loaded.

Cost, measured from the runner's pre-exec timestamp to the second exec:
- quiet machine: p50 2.1 ms, p95 2.4 ms (Wayland); p50 2.07 ms, p95 2.15 ms (X11);
- second exec to `main`: about 1.6–2 ms;
- under load 15–38: p95 10–18 ms.

The fix removes about 400 ms of first frame, about 72 MiB of NVIDIA D3D12 user-mode-driver mappings and the leaked `/dev/dxg` fd.

No cleaner API exists in 0.3.0:
- `gpui_renderer_wgpu` creates the wgpu instance itself, with `Backends::VULKAN | Backends::GL` and `InstanceFlags::default()` (`wgpu_context.rs:492-498`). GPUI exposes no instance or adapter hook.
- wgpu has no per-ICD filter.
- The Dozen probe happens inside the Vulkan loader, at instance and physical-device enumeration, before wgpu sees any adapter. Only a loader environment variable that is present when the loader initialises avoids it.

### 9.2 `blocking` 1.7.0 idle pool: patched. PASS

- **Patch.** `vendor/blocking-1.7.0` is the `main_loop` hunk of upstream smol-rs/blocking#84 (merged, unreleased; fixes issue #83), +7/−5 lines. See `PATCHES.md`.
- **Result.** No `blocking-*` thread remains at idle, in windowed or tray-only mode, on any config. The remaining 5–12 switches per 60 s window are the sampler (`Timer` 2, one main-thread wake, executor workers).

### 9.3 X11 60 Hz refresh timer: patched. PASS, with a size caveat

- **Patch.** `vendor/gpui_platform_linux-0.3.0`: the X11 backend now implements `PlatformWindow::schedule_frame` and `frame_waker`, the hooks Wayland already uses. The refresh timer parks after a tick with no frame demand, and a calloop `Ping` restarts it. Design and diff are in `PATCHES.md`.
- **Result.** X11 idle unfocused fell to 0.10–0.15/s with 0 frames painted. Animation still runs at vsync: 60.0 fps mean, 58.3 p5. Tray-mode switching and window reopen still work, and the first frame is 140 ms p95.
- **Size.** The patch is +75/−2 lines, 69 of them code. That is over the "~50 lines" guideline in the assignment, mostly because of rustfmt line breaks and plumbing; the logic is about 25 lines.
- **Upstream.** Two Zed PRs implement the same design: zed-industries/zed#66449 (closed unmerged) and #67766 (open). This is therefore a carry-until-upstream patch, not a fork-only change.

**Decision (user): accept this patch for the X11 column, or record WSLg X11 idle wakeups as FAIL.**

### 9.4 RSS analysis

Breakdown from `/proc/self/smaps`, grouped by mapping, plus `smaps_rollup`, in KiB. The app emits `S3 smaps` and `S3 smaps-top` lines at `idle-done`, `tray-settled` and `tray-trimmed` (`smaps_report` in `src/lib.rs`). Each `anon` figure in the logs is the anonymous pages inside that group.

| Origin | Wayland window | X11 window | `soft` window | Wayland tray (trimmed) | `soft` tray (trimmed) |
|---|---|---|---|---|---|
| Anonymous mappings (`[heap]`, `[anon]`, stacks) | 43,400 | 43,360 | 76,900 | 6,272 | 6,292 |
| GPU shared memory: `memfd:mesa-shared`/`allocation` (swapchain, staging, textures of the CPU device) | 36,964 | 30,004 | 13,840 | 0 | 0 |
| `libLLVM.so.23.1` (llvmpipe/lavapipe JIT) | 49,832 | 49,832 | 54,064 | **49,896** | **54,064** |
| Mesa driver (`libvulkan_lvp` / `libgallium`) | 8,668 | 8,668 | 13,044 | 0 | 12,992 |
| `s3-gpui` binary (code, rodata) | 20,800 | 20,008 | 19,752 | 20,300 | 20,136 |
| Other shared libraries (libc, libstdc++, xkbcommon, fonts …) | 9,528 | 9,484 | 10,272 | 7,800 | 9,696 |
| **Total RSS** | **169,440** | **161,608** | **187,872** | **84,640** | **103,624** |
| `RssAnon` (all private anonymous pages) | 46,828 | 46,792 | 81,492 | 9,316 | 11,328 |
| PSS (shmem is shared with the compositor) | 115,670 | 118,223 | 133,889 | 81,509 | 100,419 |

Observations:
- **LLVM stays mapped after the GPU device is dropped.** In tray mode `libvulkan_lvp` is unloaded but `libLLVM` (50–54 MiB) is not. With GL, `libgallium` (12.7 MiB) also stays. On llvmpipe this alone puts tray-only RSS above 40 MB, whatever the app does.
- **`Private_Clean + Private_Dirty` is no app metric.** File pages that only this process maps count as private, so the tray process shows 81 MiB "private".
- **The `soft` (GL) anonymous figure includes llvmpipe's CPU-side textures.** That is 79.6 MiB windowed, against 45.7 MiB on lavapipe.

**RSS on a real GPU driver.** Remove what exists only because rendering happens on the CPU: `libLLVM`, the lavapipe/gallium driver, and the memfd GPU buffers, which a hardware driver keeps in VRAM. The results:
- Windowed: **72.2 MiB** (Wayland), **71.4 MiB** (X11), 104.4 MiB (`soft`; its anon heap still holds GL CPU textures).
- Tray-only after trim: **33.9 / 33.8 / 35.7 MiB**. Without the trim: 55.0 / 55.1 / 66.4 MiB.

[INFERENCE] A hardware driver adds its own user-mode-driver mappings on top:
- The Dozen probe on this host mapped 72 MiB of NVIDIA D3D12 UMD (`libnvidia-gpucomp` + `libnvwgf2umx`, §3.2).
- Native NVIDIA's `libnvidia-glcore` is of the same order.
- Mesa radv/anv are 10–20 MiB and load no LLVM.

So total RSS with a window on NVIDIA could still exceed 120 MB. Windows (D3D11/WARP) was not measured.

**Proposed budget wording** (replaces "RSS ≤ 120 MB" and "RSS ≤ 40 MB" in the S3 row and in PLAN's budget matrix):

> **App memory** is the process's private anonymous memory: `RssAnon` in `/proc/<pid>/status` on Linux, and the private-bytes/commit equivalent on Windows. It covers heap, stacks and anonymous mappings, including allocations made by the GPU driver on the app's behalf. Limits: ≤ 120 MB with a window open after 3 min idle, and ≤ 40 MB in zero-window tray-only mode, 12 s after the window closes. Total RSS, file-backed mappings (the app binary, shared libraries, GPU driver code such as libLLVM) and GPU shared memory (`RssShmem`) are logged on every run but not budgeted. A run also fails if the app binary's resident text exceeds 30 MB.

Measured under that wording:
- With a window: **45.7 / 45.7 / 79.6 MiB → PASS** on all three configs.
- Tray-only, 12 s after close, without trim: **30.1 / 30.5 MiB → PASS** on Wayland/X11 (Vulkan). On `soft` (GL) it is **41.7 MiB (43.8 MB) → FAIL by about 4 MB**.
- Tray-only after `malloc_trim(0)`: **9.1 / 9.2 / 11.1 MiB → PASS** everywhere.
- Binary resident text: 19.8–20.8 MiB → PASS.

### 9.5 B9 font fixture with `assets/fonts/`: PASS

The spike renders the real `crates/zookeepr-testkit/fixtures/fonts/` fixture (`font-fixture.vt` and `manifest.toml`), reading both at runtime. Fonts are the four `assets/fonts/` files named in the manifest; their SHA-256 hashes match it. Code is `src/fixture.rs`:
- **VT replay.** A small VT-subset replay (CUP, ED 2, SGR 0/1/3/30–37/40–47/38;2) builds the 80×25 grid.
- **Per-cell painting.** Each cell is shaped on its own at its cell origin.
- **Icons (`icon-fit`).** Icons are scaled to `min(cells × cell_w, line_h) − 1 device px` and centred on a whole device pixel. Tight icons take 1 cell, spaced icons 2.
- **Sprites.** Box drawing (including the arcs and the double lines), blocks, Braille and powerline are drawn as sprites from quads and paths.
- **Cell size.** Cell width and line height are snapped to device pixels: `round(nominal × scale)`.

Two checks ran:
- **Headless.** `tests/headless.rs::b9_font_fixture_all_scales`: no system fonts, 1280×800 device px, at 100/125/150/200 %, on lavapipe (Vulkan) and on llvmpipe (GL) with no display. The two backends produce byte-identical PNGs (`out/b9-fixture-*`, `out/b9-chrome-*`).
- **Windowed.** `s3-gpui fixture` on Wayland, X11 and `soft`.

| Check (manifest `[checks]`) | Result |
|---|---|
| Every `[[glyph]]`/`[[text]]` cell, render kind and width matches the replayed grid | 0 mismatches at every scale and in every windowed config (`cells_independent_of_scale`) |
| `no_notdef` + `no_system_fonts` | 0 missing-glyph reports in the headless test (embedded fonts only) and windowed |
| `sprites_edge_to_edge` | PASS: the full block lights every device pixel of its cell; `─` touches both side edges and `│` both ends |
| `icon_ink_inside_cells` | PASS at every scale, rendering icons only: ink inside the 1- or 2-cell box, none in the neighbouring cells. Without the 1-device-px inset, ink spilled into the next cell at 125 % |
| `no_ligatures` | PASS by construction (per-cell shaping). Shaping `->` as one run **does** ligate with JetBrains Mono (`arrow_run_ligated=true`), so the terminal painter must never shape runs, or must disable `calt` |
| Snapped cell, device px (manifest nominal) | 8×15 (7.8×14.95), 10×19 (9.75×18.69), 12×22 (11.7×22.43), 16×30 (15.6×29.9); shaped advance 7.800 px = 0.6 em |

Findings for M1.U1 and M1.U9:
- **Variable-font weights are ignored by GPUI 0.3.0 on Linux.**
  - `CosmicTextSystem::load_family` loads every face with `get_font(id, Weight::NORMAL)` (`gpui_renderer_wgpu/src/cosmic_text_system.rs:411`), and a variable file is a single face.
  - Geist 400/500/600 therefore render identically: same ink per line in `out/b9-chrome-*.png`. SGR-bold JetBrains Mono is not bolder.
  - The B9 assets are all variable files.
  - **Decision (user):** ship static weight instances (Geist Regular/Medium/SemiBold, JetBrains Mono Bold), or patch `gpui_renderer_wgpu` to apply `wght`.
- **Symbols Nerd Font Mono cannot be a primary font.** `load_family` drops faces that have no `m` glyph (`cosmic_text_system.rs:428`), so icons must use `Font { fallbacks: [Symbols Nerd Font Mono], ..JetBrains Mono }`, as the spike does. That works for both grid and chrome icons.
- **Sprites need no font glyph.** Braille, blocks, box drawing and powerline drawn from GPUI quads and paths need nothing from the fonts. This also removes the §3.4 Braille gap.

### 9.6 Per-item verdicts (Linux/WSLg half, after the fixes)

| Item | Verdict |
|---|---|
| Dozen re-exec (WSL only, no `unsafe`, ~2 ms) | PASS. Adopt in the app's `main` (M1.U3) |
| `blocking` patch | PASS. Drop when upstream releases #84 |
| X11 refresh patch | PASS. 69 code lines, over the ~50 guideline; accepted by the user |
| Idle wakeups ≤ 1/s (window and tray), all three configs | PASS (≤ 0.20/s) |
| First frame p95 < 300 ms warm | PASS (140–173 ms on a quiet machine). Load-sensitive: 317 ms at loadavg 4–9 |
| Redraw ≥ 30 fps p5 | PASS (56.6–58.4) |
| RSS ≤ 120 MB / tray ≤ 40 MB as total RSS (superseded metric) | FAIL on llvmpipe (158–184 / 83–101 MiB), mostly LLVM and the binary. Estimated ~72 / ~34 MiB without the software rasteriser |
| Private memory (`RssAnon`), the adopted metric | PASS (45.7–79.6 / 9.1–11.1 MiB). The llvmpipe-GL tray is 41.7 MiB untrimmed: accepted exception, no `malloc_trim` |
| B9 font fixture | PASS (with the font findings above) |
| White flash, dead keys, Windows rows | Unchanged: NOT-RUN |

### 9.7 Decisions signed off by the user

Signed off 2026-12-14, recorded in DECISIONS D25a (1–3, 5, 6) and D28 (4):

1. **X11 patch: accepted.** The 69-line `gpui_platform_linux` patch (same design as upstream zed#67766) is vendored and logged in `PATCHES.md`.
2. **Memory budget: private memory, following Herdr.** Herdr's FPS HUD measures `RssAnon` (`/proc/self/status`) on Linux, `PrivateUsage` on Windows and `ri_phys_footprint` on macOS, because total RSS counts shared-library code the app cannot release. Budgets: ≤ 120 MB with a window, ≤ 40 MB tray-only after settling. PLAN's budget matrix, ROADMAP's S3 row and AC-BUD-05/06/07, AC-PERF-07 and `ui-spec.toml` use this metric.
3. **No `malloc_trim`**, as in Herdr. The llvmpipe-GL tray-only case (41.7 MiB `RssAnon`) is an accepted exception for the software-rendering P2 profile. Default and hardware paths keep 40 MB.
4. **Fonts: static Geist.** Ship Regular 400, Medium 500 and SemiBold 600 files; no `gpui_renderer_wgpu` patch.
5. **Dozen: keep the app's WSL-only self re-exec** with `VK_LOADER_DRIVERS_DISABLE='*dzn*'` (≈ 2 ms, no `unsafe`).
6. **Patch location: `vendor/`**, as PLAN's tree says.

Still open from §4.5: installing `mesa-libEGL` and `libglvnd-egl` is a user action. The Windows half remains NOT-RUN.

## 10. Windows half (2026-12-15)

Measured on the production app, not this spike; numbers and method in `docs/perf.md` §Windows and "Windows S3 fixes"
(04:10 UTC rerun). Verdict: **PASS on WARP; NVIDIA PASS except the first content frame** (p95 371 ms, p50 344 ms;
`D3D11CreateDevice` alone 200–250 ms), a measured hardware exception awaiting user review (D25a (8)).

| Row | NVIDIA (RTX 5080) | WARP |
|---|---|---|
| Window visible (black), p95 (p50) | 190 ms (176) | 173 ms (155) |
| First content frame, p95 (p50) | **371 ms (344), exception** | 274 ms (236) |
| App idle wakeups, own threads, per 10 s window | 2.80 / 3.20 / 0.00 | 4.40 / 4.60 / 0.00 |
| GPU driver threads idle wakeups (not gated, D25a) | 66–77/s | 0.00/s |
| Window PrivateUsage | 80.0 MB | 32.3 MB |
| Tray-only after closing the window | 17.6 MB | 12.8 MB |
| Tray-only from `--background` (no D3D11 device) | 10.8 MB | 10.8 MB |

Fixes since the first Windows run (00:20 UTC: idle 776/s NVIDIA and 723/s WARP from the per-vblank `VSyncProvider`
loop; first frame p95 518 ms; tray-only 64.5 MB; the app quit on window close; Nerd Font icons drew as missing glyphs):
vendored `gpui_platform_windows` (demand-driven vsync thread, GPU device created on a thread with the window shown black
first, bundled fallback fonts; `PATCHES.md`) and a headless tray-only mode in the app. Nerd Font icons now render, and
a frame capture shows the window black until the first frame (no white flash). Still open: the app's own threads wake
2.8–4.6/s in the first ~30 s after launch (source not found yet), and the manual DPI/IME/dead-key rows below.

### MANUAL steps (IME, dead keys, DPI)

Start the app with an isolated home: `$env:ZOOKEEPR_HOME="$env:TEMP\zk-s3"; & "$env:LOCALAPPDATA\zookeepr-dev\zookeepr-app.exe"` (after `just win`), open a tab running `pwsh`.

1. **Dead keys, US-International:** Settings → Time & language → Language & region → English (US) → Keyboard → add
   "United States-International"; switch with Win+Space. In the tab type `'` then `e` → expect `é`; `"` then `u` →
   `ü`; `'` then Space → `'`; `` ` `` then `a` → `à`. Pass: each character appears once, nothing extra.
2. **Dead keys, German:** add "German" keyboard; type `^` then `a` → `â`, `´` then `e` → `é`, `^` then Space → `^`.
3. **CJK IME:** add Japanese (Microsoft IME); switch to Hiragana (Alt+`). Type `nihon`, press Space to convert,
   Enter to commit → expect `日本` in the shell line once; the composition window sits at the cursor. Repeat with
   Microsoft Pinyin: `zhongwen`, Space → `中文`.
4. **DPI 125/150/200 %:** Settings → System → Display → Scale, for the monitor the window is on; at each value check
   the chrome, Geist text and terminal grid are sharp, the window keeps its size in logical pixels, and moving the
   window to a 100 % monitor rescales it. Restore the scale afterwards.
