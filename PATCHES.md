# Vendored crate patches

D25 ledger. Each patched crate is a full copy of the crates.io release under `vendor/<crate>-<version>/`. It is wired in with `[patch.crates-io]`, and its diff against the published source is in `vendor/<crate>-<version>.diff`.

The workspace root `Cargo.toml` applies these patches through `[patch.crates-io]`; the M0.S3 spike (`spikes/s3-gpui/Cargo.toml`) applies the first two. S3's Linux half passed with these fixes (user signed off 2026-12-14, D25a). The copies live in `vendor/`, the location PLAN's tree reserves.

Measurements are in `docs/spikes/b-gpui.md` ("Fallback rerun").

Rules:
- Drop a patch as soon as an upstream release contains the fix. Then delete the copy, the diff and the entry here.
- Every vendored line that differs from upstream carries a `zookeepr patch` comment.

## blocking 1.7.0: idle pool threads never exit

| | |
|---|---|
| Upstream | `blocking` 1.7.0 (crates.io, checksum `a70e4329df6cb94385eed412ec92375c3cdd8a6e502493d1229b6414e4036dfa`) |
| Copy / diff | `vendor/blocking-1.7.0/` / `vendor/blocking-1.7.0.diff` (1 hunk in `src/lib.rs`, +7 / −5) |
| Upstream issue | https://github.com/smol-rs/blocking/issues/83 (closed) |
| Upstream fix | https://github.com/smol-rs/blocking/pull/84, merged; no release yet (crates.io latest is still 1.7.0) |
| Pulled in by | zbus (`accesskit_unix`, ashpd portal), smol and oo7 in `gpui_platform_linux` |

**Why.** 1.7.0 (smol-rs/blocking#75) changed the idle exit condition in `Executor::main_loop` from "timed out with an empty queue" to "over the thread limit **and** timed out with an empty queue". The default limit is 500, so a pool thread never retires. Each idle `blocking-N` thread then wakes every 500 ms forever from `cvar.wait_timeout(500 ms)`. The spike measured two such threads at 4.08 wakeups/s in every configuration, windowed and tray-only, against a gate of ≤ 1/s.

**Diff.** This is the `main_loop` hunk of upstream PR #84, verbatim apart from the comment. A thread stops when the queue is empty and it either timed out or the pool is over its limit:
- `if (Some(thread_count) > limit) && (timed_out && queue.is_empty())` becomes
- `if queue.is_empty() && (timed_out || over_limit)`.

The PR's tests are not vendored.

**Effect.** No `blocking-*` thread is left once the app idles. Idle unfocused wakeups (3 × 60 s) went from 4.08/s to 0.08–0.18/s on WSLg Wayland, X11 and llvmpipe, and that remainder is the sampler itself.

**Drop when.** `blocking` ≥ 1.7.1 (or whatever release contains #84) is on crates.io and the lock file resolves to it.

## gpui_platform_linux 0.3.0: X11 refresh timer runs while the window is idle

| | |
|---|---|
| Upstream | `gpui_platform_linux` 0.3.0 (crates.io, checksum `661f1ddbc3dd778f083f4bdffc931dfc13ad02c6d4c1b6b434c4b85dbcf12f51`), accepted by the user on 2026-12-14 (D25a); a dependency of the pinned `gpui_platform =0.3.0` |
| Copy / diff | `vendor/gpui_platform_linux-0.3.0/` / `vendor/gpui_platform_linux-0.3.0.diff` (`src/linux/x11/{client,window}.rs`, +75 / −2; 69 added lines are code, not comments) |
| Upstream | No released fix. The same design is in two Zed PRs: https://github.com/zed-industries/zed/pull/66449 (closed unmerged; no X11 measurement) and https://github.com/zed-industries/zed/pull/67766 (open as of 2026-12-14) |

**Why.** `X11ClientState::start_refresh_loop` re-arms a calloop timer at the display rate (60 Hz on WSLg) for every visible window. It calls GPUI's frame callback even when nothing is dirty, and GPUI returns early. The spike measured 60 main-thread wakeups/s for an idle, unfocused, unchanged window (163/s with Dozen, 64/s without), against a gate of ≤ 1/s. Wayland does not have this problem: it is demand-driven through `PlatformWindow::schedule_frame`. The X11 backend implemented neither `schedule_frame` nor `frame_waker`, so GPUI had no way to tell it that nothing needs drawing.

**Diff.** The patch makes the X11 refresh loop demand-driven, the way the Wayland backend already works:
- `window.rs`:
  - A per-window `FrameDemand` with `requested` and `parked` cells and a clone of the client's calloop `Ping`.
  - `PlatformWindow::schedule_frame` and `frame_waker` call `FrameDemand::request`. This sets `requested`, and if the timer is parked it clears `parked` and pings.
  - `request` borrows no client or window state, so GPUI can call it inside any update.
- `client.rs`:
  - The client owns the `Ping`. It is created next to the XCB connection, and its source is registered with the client's other sources, so it is removed with them.
  - The ping handler calls the existing `update_refresh_loop` for windows that have `requested` set. For a visible window that restarts the timer.
  - Each timer tick clears `requested` before GPUI's frame callback. If no `schedule_frame` or waker call came during the tick, the tick sets `parked` and stores `RefreshState::Hidden { refresh_rate }`. A visible window in that state is restarted by the next ping, or by a visibility change as before. The tick then returns `TimeoutAction::Drop`.
  - Expose events still redraw directly, and hiding or showing a window behaves as before.

Compared with Zed PR #67766, this patch parks after 1 tick without demand instead of 4. It also reuses `Hidden` instead of adding a `Parked` state, which keeps the diff smaller.

**Size.** Accepted by the user although it is over the ~50-line guideline: 69 code lines, most of them rustfmt line breaks and the struct and registration plumbing. The logic itself is about 25 lines. It touches two files and changes no public API.

**Effect.** WSLg X11 idle unfocused (3 × 60 s) went from 163.3/s (64.1/s without Dozen) to 0.10–0.15/s with the sampler included. Full redraw still runs at vsync: 60.0 fps mean, 58.3 p5. Tray mode and window reopen behave as before.

**Drop when.** A `gpui_platform_linux` release has a demand-driven X11 refresh loop (Zed #67766 or equivalent), and D25's exact pin moves to that release.

## gpui_platform_windows 0.3.0: idle redraws, GPU device latency, bundled fallback fonts

| | |
|---|---|
| Upstream | `gpui_platform_windows` 0.3.0 (crates.io, checksum `95287a8a84146797f782a341fabb59650cb433cb24c5b02711406c3a5b30b700`), a dependency of the pinned `gpui_platform =0.3.0` |
| Copy / diff | `vendor/gpui_platform_windows-0.3.0/` / `vendor/gpui_platform_windows-0.3.0.diff` (+285 / −50 in `src/{platform,vsync,window,events,direct_manipulation,direct_write}.rs`; three independent fixes, below) |
| Upstream | No released fix for any of the three. (1) Same design as https://github.com/zed-industries/zed/pull/66796 (closed unmerged as a stale draft) and https://github.com/zed-industries/zed/pull/63182 (closed; "internal plans to refactor this"). (3) Same fix as https://github.com/zed-industries/zed/pull/66177 (open) and https://github.com/zed-industries/zed/pull/67787 (closed unmerged). (2) No upstream equivalent found |

Measurements are in `docs/perf.md` §Windows, "Windows S3 fixes".

### 1. Demand-driven vsync thread (`platform.rs`, `vsync.rs`, `window.rs`, `events.rs`, `direct_manipulation.rs`)

**Why.** The `VSyncProvider` thread (`platform.rs` `begin_vsync_thread`) calls `DwmFlush` and `RedrawWindow(RDW_INVALIDATE)` on every window on every vblank. Each idle window therefore takes a `WM_PAINT` and a GPUI frame request per refresh. On the dev box's 74 Hz and 239 Hz monitors that measured 776 app wakeups/s, and 723/s on WARP, against ≤ 1/s. GPUI already has the hooks for demand-driven platforms (`PlatformWindow::schedule_frame`, `frame_waker`); Windows implemented neither.

**Diff.**
- `vsync.rs`:
  - `FrameWake` holds the current vsync thread's handle.
  - `FrameRequest` is one window's `wanted` flag plus the wake. `request()` sets the flag and unparks the thread on a false→true transition; `take()` consumes it.
- `platform.rs`:
  - The vsync loop parks while no tracked window wants a frame. It then waits for the vblank as before and invalidates only the windows whose request it takes.
  - Presentability polling and the device-lost check run only while frames are requested.
  - `detach_gpu` wakes the thread so it sees `stop`.
  - The thread handle is published after spawn, followed by one wake.
  - A new window wakes the thread once it is tracked, because GPUI asks for the first frame while the window is still being created.
- `window.rs`:
  - `schedule_frame` and `frame_waker` call `FrameRequest::request`.
  - A failed `draw` (for example a lost device) requests a frame, so the device check runs.
- `events.rs` and `direct_manipulation.rs` request frames on the paths that relied on the per-vblank invalidation:
  - a draw deferred by `DrawCoordinator`;
  - restoring a minimized window, and every `WM_SIZE` (this also covers a failed swap-chain resize);
  - a Direct Manipulation contact, and every frame while its viewport is `RUNNING` or `INERTIA`.
- OS-initiated `WM_PAINT`, the size/move-loop timer and `WM_GPUI_FORCE_UPDATE_WINDOW` call `draw_window` directly, as before.

**Known difference.** A window that becomes cloaked or uncloaked while no frame is requested, for example on a virtual-desktop switch, reports its visibility change at the next requested frame, not at the next vblank.

### 2. GPU device created on a thread for an explicit windowed start (`platform.rs`)

**Why.** `connect_initially` → `attach_gpu` creates the D3D11 device synchronously in `Application::run`. On the RTX 5080, `D3D11CreateDevice` alone takes 240–250 ms (about 200 ms for each further device). The first frame therefore paid it after all of the app's own startup work: 518 ms p95 against < 300 ms.

**Diff.**
- `set_initial_windowing(Windowed(env))` on a platform that can show windows starts `GraphicsSession::new` on a `GpuDeviceInit` thread.
- `Headless`, or no call at all, keeps upstream behaviour.
- `connect_initially` leaves that device pending. `is_windowed` counts a pending device, and `detach_gpu` drops it.
- The first `open_window` creates and shows the window without a renderer. Such a window keeps its redirection bitmap (no `WS_EX_NOREDIRECTIONBITMAP`), so `UpdateWindow` paints it black with the class brush right away. Only then does `open_window` wait for the device (`ensure_gpu` → `attach_session`, which starts the vsync thread) and call `WindowsWindowInner::attach_renderer`, which sizes the renderer to the client area.
- `WindowsWindowState::renderer` is an `Option`; the window's renderer uses guard the `None` that can exist only during `open_window`. DirectComposition content presents over the black redirection surface: checked by screen capture, black until the first frame and then the UI.
- A thread panic or a creation error fails `open_window`, as a failed device used to fail startup.
- The app (`ui/window.rs`) creates GPUI with `with_windowing(Windowed(GraphicalEnvironment::detect()))` right after taking `app.lock`, before its own startup work. A tray-only start uses `Headless` and never creates a device.

### 3. Fallback fonts from the app's font collection (`direct_write.rs`)

**Why.** `generate_font_fallbacks` looked up `Font::fallbacks` families only in the system font collection and passed no collection to `IDWriteFontFallbackBuilder::AddMapping`. A family registered with `add_fonts` (the bundled Symbols Nerd Font Mono, the icons' only fallback) was skipped silently, so every icon drew as a missing glyph.

**Diff.**
- Each fallback family is looked up in the custom (`add_fonts`) collection first, then in the system one.
- The mapping names the collection the family was found in.
- `make_font_from_font_collection` passes both collections through.

**Effect.** All three fixes are measured with `just perf` on Windows (`docs/perf.md`):
- Idle wakeups went from 776/s to 69.5/s on NVIDIA; the remainder is an `nvwgf2umx.dll` driver thread, and the app's own threads are ≈ 0. On WARP they went from 723/s to 0.00/s in the settled window.
- First frame p95 went from 518 to 389 ms on NVIDIA and from 294 to 263 ms on WARP.
- The rail and chrome icons render.

**Drop when.** For each fix separately: a `gpui_platform_windows` release has a demand-driven Windows frame loop (1), bundled fallback families (3), or an early or async device creation (2), and D25's exact pin moves to it.
