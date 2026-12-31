# Vendored crate patches

D25 ledger. Each patched crate is a full copy of the crates.io release under `vendor/<crate>-<version>/`. It is wired in with `[patch.crates-io]`, and its diff against the published source is in `vendor/<crate>-<version>.diff`.

The workspace root `Cargo.toml` applies these patches through `[patch.crates-io]`; the removed M0.S3 spike ([`spikes/s3-gpui/Cargo.toml`](https://github.com/MojangPlsFix/zookeepr/blob/c46c8be8/spikes/s3-gpui/Cargo.toml)) applied the first two. S3's Linux half passed with these fixes (user signed off 2026-12-14, D25a). The copies live in `vendor/`, the location PLAN's tree reserves.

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

## gpui_platform_windows 0.3.0: idle redraws, GPU device latency, bundled fallback fonts, embedded-fonts text system, glyph-run faces, face styles, side buttons over the caption, a pop-up without the focus, a system caret, no PNG copy of a picture

| | |
|---|---|
| Upstream | `gpui_platform_windows` 0.3.0 (crates.io, checksum `95287a8a84146797f782a341fabb59650cb433cb24c5b02711406c3a5b30b700`), a dependency of the pinned `gpui_platform =0.3.0` |
| Copy / diff | `vendor/gpui_platform_windows-0.3.0/` / `vendor/gpui_platform_windows-0.3.0.diff` (+997 / −127 in `src/{platform,vsync,window,events,direct_manipulation,direct_write,keyboard,clipboard,gpui_platform_windows}.rs` and `Cargo.toml`; eleven independent changes, below) |
| Upstream | No released fix for any of the six. (1) Same design as https://github.com/zed-industries/zed/pull/66796 (closed unmerged as a stale draft) and https://github.com/zed-industries/zed/pull/63182 (closed; "internal plans to refactor this"). (3) Same fix as https://github.com/zed-industries/zed/pull/66177 (open) and https://github.com/zed-industries/zed/pull/67787 (closed unmerged). (2) and (4) No upstream equivalent found. (5) None either: `zed-industries/gpui` main (checked 2026-12-18) still keys `DrawGlyphRun`'s faces by address; its #729 fixes the italic/oblique swap in `font_style_from_dwrite`, one cause of the lossy round trip below. (6) Port of `zed-industries/gpui` #729 (commit `5dbca35046`, unreleased) |

Measurements are in `docs/perf.md` §Windows, "Windows S3 fixes".

### 1. Demand-driven vsync thread (`platform.rs`, `vsync.rs`, `window.rs`, `events.rs`, `direct_manipulation.rs`)

**Why.** The `VSyncProvider` thread (`platform.rs` `begin_vsync_thread`) calls `DwmFlush` and `RedrawWindow(RDW_INVALIDATE)` on every window on every vblank. Each idle window therefore takes a `WM_PAINT` and a GPUI frame request per refresh. On the dev box's 74 Hz and 239 Hz monitors that measured 776 app wakeups/s, and 723/s on WARP, against ≤ 1/s. GPUI already has the hooks for demand-driven platforms (`PlatformWindow::schedule_frame`, `frame_waker`); Windows implemented neither.

**Diff.**
- `vsync.rs`:
  - `FrameWake` holds the current vsync thread's handle.
  - `FrameRequest` is one window's `wanted` flag plus the wake. `request()` sets the flag and unparks the thread on a false→true transition; `take()` consumes it.
  - `VSyncProvider::wait_for_vsync` keeps when its last wait ended (`last`). Upstream takes a `DwmFlush` that returns within 1 ms for a sleeping or unplugged monitor and sleeps a whole interval. After a park the wait starts at any point of the interval, so a real vblank often comes that soon. An early return an interval (less 1 ms) or more after the last wait is now a vblank and draws; a sooner one, and every failed wait, still sleeps, so a sleeping monitor gets at most one frame per interval. Before, 67 of 400 isolated waits slept on a 240 Hz desktop; now 0 of 400, and 0 of 400 back to back in both. `sleep` is injected for the tests.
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

**Effect.** Fixes 1–3 are measured with `just perf` on Windows (`docs/perf.md`):
- Idle wakeups went from 776/s to 69.5/s on NVIDIA; the remainder is an `nvwgf2umx.dll` driver thread, and the app's own threads are ≈ 0. On WARP they went from 723/s to 0.00/s in the settled window.
- First frame p95 went from 518 to 389 ms on NVIDIA and from 294 to 263 ms on WARP.
- The rail and chrome icons render.

### 4. Missing-glyph reports and an embedded-fonts-only DirectWrite text system (`direct_write.rs`, `gpui_platform_windows.rs`, `Cargo.toml`)

**Why.** The UI suite's Windows run failed `type_geist_weights_select_three_static_files` and `type_missing_glyph_hook_reports_a_glyph_no_embedded_font_has`. GPUI's headless Windows platform has only `NoopTextSystem`: every glyph advances 600 units and nothing is shaped. So Geist 400 measured 600 against the file's 650, and no missing glyph could be reported. DirectWrite itself resolved the three static Geist files correctly (checked natively: `P` advances 650/657/664). Two more gaps:
- `DirectWriteTextSystem` did not implement `set_missing_glyph_sink`, so `on_missing_glyphs` never fired on Windows.
- A harness needs a text system without installed fonts (TEST-PLAN §1.2 rule 1). Otherwise the system fallback draws, for example, braille from Segoe UI Symbol.

**Diff.**
- `set_missing_glyph_sink` is implemented. After `layout_line`, each grapheme cluster holding a `.notdef` glyph (id 0) is reported, with the spacing class (`IsMonospacedFont`) of its font run. This follows `CosmicTextSystem`.
- `DirectWriteTextSystem` is exported, with `pub fn new_without_system_fonts(system_ui_font)`.
  - Without system fonts there is no system collection, so families resolve only among `add_fonts` fonts and no font-collection refresh happens.
  - Fallback mappings name only added families, and the system fallback is not appended.
  - A layout whose font has no fallbacks gets an empty fallback.
  - `.SystemUIFont` maps to `system_ui_font`, as in `CosmicTextSystem::new_without_system_fonts`.
  - `new()` is unchanged in behaviour.
- `unicode-segmentation` (already in GPUI's tree) is a new dependency.
- The UI harness (`tests/ui/harness/render.rs`) builds `new_without_system_fonts("Geist")` on Windows, through an optional `gpui_platform_windows` dependency of `zookeepr-app`'s `ui-test` feature.

**Effect.** All six `type_` tests pass natively on Windows. The full UI suite on Windows: 248 passed, 2 failed (`conn::real_daemon_*`: a "Windows" degraded banner, not text).

### 5. Glyph runs name the face that drew them (`direct_write.rs`)

**Why.** The UI suite misattributed fonts in text dumps late in a run once contexts shared one DirectWrite text system (commit 3fb29ff, which therefore reuses only the system-font kit on Windows). `DrawGlyphRun` finds a run's font id by the address of the run's `IDWriteFontFace`. A face DirectWrite built for the layout (a fallback face, or a bold or oblique simulation of one) was resolved through `font_face_to_font` to the font id of its descriptor, and only its address was cached. Two faults follow, both in one text system as the app builds it (`new()` plus `add_fonts`):
- The face was freed with the layout. A later face built at the same address got that font id. Seen natively: braille from Segoe UI Symbol bold italic was named Segoe UI regular, which has no braille glyph (it drew glyph 1856 of the wrong font), and Segoe UI 700 italic runs were named 400, and the reverse.
- The descriptor round trip resolves another face than the one that drew. A simulated oblique Segoe UI (the regular file) read back as italic, which resolved the Segoe UI Italic file; `→` is glyph 2862 in one and 2344 in the other.

The app hits both whenever bold or italic text falls back to another family, for example terminal SGR bold or italic text with CJK, symbols or arrows. Faces do not depend on size, so zoom and font-size changes add no faces of their own.

**Diff.**
- On a cache miss, `DrawGlyphRun` resolves the descriptor as before for a template. When that resolution built this very face (DirectWrite serves a live face again), the run takes the template's id. Otherwise it adds a font id whose `FontInfo` holds the served face itself, with the template's family, collection, features and fallbacks, and caches the face's address for that id.
- Every cached address is now that of a face held in `fonts`, so no other face can be built there. DirectWrite serves a live face again, so the fonts stop growing: the test sees no new font ids after its second round.
- Test `glyph_runs_name_the_face_that_drew_them`: 20 fallback characters in Consolas, Bahnschrift and Segoe UI Symbol at regular, italic, bold, bold italic and oblique, 8 rounds, in one `new()` text system. Each drawn glyph must be the run's font's glyph for the character, every cached address must be its font's face, a face some descriptor resolved must be named by a descriptor's id, and the font count must be stable. Without the fix it fails in round 0 (`→` in Bahnschrift italic).

**Effect.** The UI suite on Windows: 600 passed, 0 failed. With every kit reused on Windows (the harness's Windows restriction lifted for the run), also 600 passed, 0 failed. The harness now reuses every kit on Windows too. The template-id case came with fix 6: once styles read back correctly, a template can be the served face itself, and a second id for that face, which no descriptor resolved, would make a text dump take the face's runs for fallback glyphs.

### 6. A face's style reads back unswapped (`direct_write.rs`)

**Why.** `font_style_from_dwrite` matched raw numbers and swapped `DWRITE_FONT_STYLE_OBLIQUE` (1) and `DWRITE_FONT_STYLE_ITALIC` (2). `font_face_to_font`, which reads back the descriptor of a face DirectWrite served (the template in fix 5), resolved the wrong face. Checked natively for Segoe UI, Consolas, Arial and Times New Roman: the italic file read back as oblique and resolved the regular file with an oblique simulation, and the reverse. Since fix 5, glyph runs keep the face that drew them, so this changed only the template (family, collection, features, fallbacks) and added a needless font id per miss.

**Diff.**
- `font_style_from_dwrite` matches the named constants, as upstream #729 does.
- Test `served_faces_read_back_as_their_own_style`: in Segoe UI, Consolas and Times New Roman, the italic file and an oblique simulation of the regular file each read back as their own style. The italic file resolves to an equal face reference (`IDWriteFontFaceReference::Equals`); the oblique simulation resolves to an oblique simulation, not the italic file. Without the fix, the italic file reads back as oblique.

**Effect.** The UI suite on Windows, with every kit reused: 600 passed, 0 failed. Other runs failed 3–14 text-dump tests in any build, af60751 included, depending on test order. The cause was the harness, not DirectWrite: two descriptors for one face (`Geist` and GPUI's default `.SystemUIFont`) share its glyph runs' id, and the text recorder took runs named by the `.SystemUIFont` id for fallback glyphs. The recorder now resolves `.SystemUIFont` to the kit's UI family; the suite then passed 3 runs in a row on Windows.

### 7. Runs of one font are as wide as one run (`direct_write.rs`)

**Why.** Every second run is laid out a hair larger (`next_up`) to keep ligatures from joining runs. `↑2 ↓1` in three coloured runs was 36.000004 px wide, in one run 36.0. GPUI rounds a text's width up, so the coloured one took 37 px, and the counters of a tree row stood one pixel off at 125 %.

**Diff.** `layout_line_without_separators` rounds the width to 1/1024 px.

**Effect.** `ac_a11y_10_the_layout_scales_proportionally_at_125` passes on Windows; the UI suite there: 1120 passed, 0 failed.

### 8. The side buttons over the caption (`events.rs`)

**Why.** Upstream handles `WM_XBUTTONDOWN` and `WM_XBUTTONUP`, but over what a window calls its caption Windows sends `WM_NCXBUTTONDOWN` and `WM_NCXBUTTONUP`. Our caption is the free part of the tab strip, so back and forward (AC-TABS-45) did nothing there.

**Diff.** The two messages, and `WM_NCXBUTTONDBLCLK` as a second press, go the way of the other buttons over the caption, with the button read as for `WM_XBUTTONDOWN`.

### 9. A pop-up without the focus (`window.rs`, `events.rs`)

**Why.** zookeepr's own notification (AC-NOTIF-27) opens as `WindowKind::PopUp` with `focus: false`. Upstream gives such a window a caption's frame, answers `WM_MOUSEACTIVATE` with `MA_ACTIVATE`, so that a click takes the keyboard from the user's program, and first creates it at a default place and moves it, after which Windows scales its size once more on a screen of another scale.

**Diff.** `passive` marks a pop-up opened without the focus. It is a bare `WS_POPUP` with `WS_EX_NOACTIVATE`, `WS_EX_TOOLWINDOW` and `WS_EX_TOPMOST`, created at its place in the scale of its screen and shown by `SetWindowPos` with `SWP_NOACTIVATE`. It answers `MA_NOACTIVATE`. A new size keeps its lower right corner and puts it above the other topmost windows again. Other windows behave as before.

**Effect.** `tests/notify_window.rs` reads the styles, the place, the answer and the focus of the real window, and closes it by its cross.

### 10. A system caret (`window.rs`, `events.rs`)

**Why.** Windows opens the clipboard history, the emoji panel and voice typing at the text cursor. Upstream tells it of the cursor only when an input method starts to compose, so they opened on another display (AC-TERM-39).

**Diff.** After each drawn frame `update_caret` asks the input handler for the place of its cursor and, when it changed, sets a caret there with `CreateCaret` and `SetCaretPos`, never `ShowCaret`; the IME's place goes along unless something is composed. `WM_KILLFOCUS` destroys it, `WM_SETFOCUS` asks for a frame. A test in `keyboard.rs` holds that a letter without a scan code is read.

**Effect.** `tests/caret_windows.rs` reads the caret of the real window from another process.

### 11. No PNG copy of a picture on the clipboard (`clipboard.rs`, size)

**Why.** Upstream puts a PNG beside a picture of another format. For that it calls `image` with a format known only at run time, so every decoder and encoder that GPUI asks for, OpenEXR and TIFF among them, was compiled into this crate once more: about 0.5 MB beside the copies in GPUI and in the app. zookeepr puts only text on the clipboard.

**Diff.** `write_image` writes the format the picture has; `convert_to_png` and `gpui_to_image_format` are gone. Reading pictures is as before.

**Effect.** With the app's own decoders in one place (`raster.rs`) the Windows app is smaller by what `docs/perf.md` "Binary sizes" says.

**Drop when.** For each fix separately: a `gpui_platform_windows` release has a demand-driven Windows frame loop (1), bundled fallback families (3), an early or async device creation (2), a missing-glyph sink and a system-font-free text system (4), glyph runs named by a held face or a stable face identity (5), upstream #729 (6), runs kept apart without a larger size (7), the side buttons over the caption (8), a pop-up that is never activated and keeps a corner (9), a system caret at the text cursor (10), or a clipboard that decodes with GPUI's own copy (11), and D25's exact pin moves to it.

## gpui_platform_linux 0.3.0 and gpui_platform_windows 0.3.0: key equivalents for non-US layouts (M1.U11)

| | |
|---|---|
| Upstream | The same two crates and checksums as above |
| Copy / diff | The same copies and diff files. Linux: `src/linux/{keyboard,platform,display_connection}.rs`, `src/linux/{x11,wayland}/client.rs`, +176 / −1 (60 of the added lines are tests). Windows: `src/keyboard.rs`, +118 / −1 (85 are tests) |
| Upstream | No released fix. GPUI 0.3.0 has a Linux `keyboard_mapper()` that is `DummyKeyboardMapper`, and a Windows `use_key_equivalents` that maps the US key's virtual-key code rather than its place |

**Why.** GPUI reports the character a key types and drops Shift from a symbol, and an event carries no physical key. On German, `Ctrl+Shift+1` arrives as `Ctrl+!`, `Ctrl+Shift+3` as `Ctrl+§` (Windows) or `Ctrl+Shift+section` (Linux), and `Ctrl+Shift+]` (the `+` key) as `Ctrl+*`. On French AZERTY, `Ctrl+Shift+1` arrives as `Ctrl+1`. Without the layout, the app cannot match its positional `Ctrl+Shift+<digit or punctuation>` chords (PLAN §Keybindings, layout rule). The quick-launch chords failed on German Linux and Windows, and `Ctrl+Shift+[`/`]` failed even on US.

**Diff.**
- Linux:
  - `keyboard.rs` adds `LinuxKeyboardMapper`. It keeps the xkb keymap and the effective layout.
  - With `use_key_equivalents`, a keystroke on one of the US layout's 21 digit and punctuation keys becomes the keystroke the key at that place delivers on the active layout. The mapper builds an xkb state with the keystroke's modifiers and runs it through `keystroke_from_xkb`, the conversion key events use, so mapped and real keystrokes match.
  - Other keystrokes, and every keystroke without `use_key_equivalents`, are unchanged.
  - `LinuxPlatform::keyboard_mapper` asks the connection. X11 and Wayland build the mapper from their xkb state. Wayland returns the dummy mapper until the compositor sends a keymap, and headless returns it always.
  - GPUI refreshes its cached mapper on every keyboard layout change callback, including the first Wayland keymap and a display-mode switch.
- Windows:
  - `WindowsKeyboardMapper::get_vkey_from_key` with `use_key_equivalents` turns the US key's virtual key into the US scan code. It then asks the active layout for the virtual key at that scan code (`MapVirtualKeyW(MAPVK_VSC_TO_VK)`). German has `VK_OEM_PLUS` where US has `VK_OEM_6`.
  - A letter at that place is not mapped, because the mapper's tables hold only digit and OEM keys (French `M` sits at the US `;`).
- Tests:
  - Linux: real `us`, `de` and `fr` keymaps compiled from xkeyboard-config.
  - Windows: the US, German and French layouts loaded on the test thread. The Windows test also pins what German keys deliver: `Ctrl+Shift+3` is `Ctrl+§`, and the keypad's `+` and `-` are `Ctrl++` and `Ctrl+-`.

**Effect.** `zookeepr-app` asks the mapper how each `Ctrl+Shift+<US digit or punctuation>` arrives (`ui::actions::platform_key_layout`) and matches its keymap on those arrivals. It follows layout switches. Quick launch works from the digit row on US, German and French on both OSes.

**Drop when.** A `gpui_platform_linux` release has a layout-aware keyboard mapper and a `gpui_platform_windows` release maps key equivalents by key position, and D25's exact pin moves to them.

## gpui_platform_linux 0.3.0: clipboard reads honour text > files > image (review council 2026-12-19)

| | |
|---|---|
| Upstream | The same crate and checksum as above |
| Copy / diff | The same copy and diff file: `src/linux/x11/clipboard.rs`, `src/linux/wayland/clipboard.rs`, `src/linux/platform.rs` |
| Upstream | No released fix. GPUI 0.3.0's X11 reader asks for images before text, and neither Linux reader reads `text/uri-list` from the clipboard |

**Why.** A paste chord pastes the clipboard's text, else its copied files, else its image (DECISIONS "Paste, image paste and drops"). The Linux backends return one entry and decide which: X11 asked for every image format before any text format, so an owner offering both (a browser's copied image with its alt text) pasted the image; and a file manager's copy that offers only `text/uri-list` read as nothing on X11 and Wayland, so copied files never pasted.

**Diff.**
- `platform.rs`: `clipboard_files` turns a `text/uri-list` into an `ExternalPaths` entry (comments, blank lines and non-file URIs skipped; nothing when no file is left), with a unit test.
- X11: the `URI_LIST` atom is interned. `read_order` asks for the text formats, then `text/uri-list`, then the images, and `first_offered` picks the first one TARGETS offers (unit-tested against owner-shaped TARGETS). A `text/uri-list` answer becomes the files.
- Wayland: `read_files` reads `text/uri-list` between text and image, for the clipboard and the primary selection.

**Effect.** On X11 an offer with text pastes the text, a file-only offer pastes the files' quoted paths, and an image-only offer pastes the image, as on Windows and macOS. Wayland pastes file-only offers too.

**Drop when.** A `gpui_platform_linux` release reads clipboard text before images on X11 and reads `text/uri-list` as files on both backends.

## gpui_platform_linux 0.3.0: X11 detectable autorepeat (review council 2026-12-19)

| | |
|---|---|
| Upstream | The same crate and checksum as above |
| Copy / diff | The same copy and diff file: `src/linux/x11/client.rs`, one XKB request at connection setup |
| Upstream | No released fix. GPUI 0.3.0 never asks for XKB detectable autorepeat |

**Why.** Without detectable autorepeat the X server sends a held key's repeats as release/press pairs, so a release can never mark the end of a press. `Ctrl+C` with a selection copies it and clears the selection; its repeats must stay the copy until the key is released, not reach the program as `^C` (`ui/terminal_view.rs` `copy_key_down`). Wayland and Windows already send repeats as presses alone.

**Diff.** After selecting XKB events, the client sends `XkbPerClientFlags` with `DETECTABLE_AUTO_REPEAT` for the core keyboard. A server that refuses it logs a warning and keeps the old pairs.

**Effect.** A held key on X11 arrives as one press, repeated presses and one release, as on Wayland and Windows. Repeats still type (each is a key down); the terminal's key-release reports (kitty protocol) no longer see a release per repeat.

**Drop when.** A `gpui_platform_linux` release enables detectable autorepeat on X11.

## gpui_platform_linux 0.3.0: a held key says so on X11 (review round 8, 2026-12-31)

| | |
|---|---|
| Upstream | The same crate and checksum as above |
| Copy / diff | The same copy and diff file: `src/linux/x11/client.rs`, a field and four lines |
| Upstream | No fix. `zed-industries/gpui` main still passes `is_held: false` for every press (checked 2026-12-31) |

**Why.** The X11 client gave every key press as a new one, so what counts a held key once (a removal, a switch, the recording of a shortcut) ran with every repeat: `Delete` held for 1.5 s on the settings page removed 27 variables. Wayland and Windows tell repeats apart.

**Diff.** The client remembers the key that went down last. A second press of it without a release between them, which detectable autorepeat makes sure of, has `is_held: true`. A release of that key and the loss of the focus forget it. Modifiers do not count: they do not repeat, and a held key goes on beside them.

**Effect.** `KeyDownEvent::is_held` means the same on X11 as on Wayland and Windows.

**Drop when.** A `gpui_platform_linux` release sets `is_held` on X11.

## gpui_platform_linux 0.3.0: no keyring and no `notify-rust` (size, 2026-12-27)

| | |
|---|---|
| Upstream | The same crate and checksum as above |
| Copy / diff | The same copy and diff file: `Cargo.toml`, `src/linux/system_notifications.rs`, the three `*_credentials` functions of `src/linux/platform.rs`; far more lines go than come |
| Upstream | Not reported: GPUI has no feature to leave them out |

**Why.** The Linux app was over its 40 MB (DECISIONS "The programs back under their size budget"). `oo7` (GPUI's credentials) and `notify-rust` (GPUI's system notifications) bring a second D-Bus library, zbus 6, beside the zbus 5 that the rest of the crate uses, a second `ashpd` and their own cryptography: 35 packages of `Cargo.lock`. zookeepr calls neither: it keeps no credentials, and its notifications are its own (`notify_sys/linux.rs`).

**Diff.** The two dependencies are gone. `write_credentials`, `read_credentials` and `delete_credentials` return an error, `show_system_notification` logs a warning and shows nothing.

**Effect.** The Linux app is 2.2 MB smaller. Windows is unchanged.

**Drop when.** `gpui_platform_linux` makes both optional, or uses one zbus for everything.

## gpui_platform_linux 0.3.0: no KDE blur protocol (licence, 2026-12-30)

| | |
|---|---|
| Upstream | The same crate and checksum as above |
| Copy / diff | The same copy and diff file: `Cargo.toml`, `src/linux/wayland/{client,window}.rs`; lines only go |
| Upstream | Not reported: GPUI has no feature to leave it out |

**Why.** The bindings for KDE's blur protocol are generated from `blur.xml`, which is under `LGPL-2.1-or-later`, a licence `deny.toml` does not allow, inside the crate `wayland-protocols-plasma`, which says MIT. zookeepr never asks for a blurred window.

**Diff.** The dependency is gone, and with it the fallback to `org_kde_kwin_blur`. A window that asks for a blurred background is blurred where the compositor has `ext-background-effect`, and else is as on a compositor without either.

**Effect.** No LGPL source goes into the Linux app.

**Drop when.** `wayland-protocols-plasma` is optional in a `gpui_platform_linux` release, or the description is under an allowed licence.

## gpui_platform_linux 0.3.0: a pop-up in a corner of the work area (own notifications, 2026-12-30)

| | |
|---|---|
| Upstream | The same crate and checksum as above |
| Copy / diff | The same copy and diff file: `src/linux/x11/window.rs`, `src/linux/wayland.rs`, `src/linux/wayland/client.rs`, `src/linux.rs`, `src/gpui_platform_linux.rs` |
| Upstream | No released fix |

**Why.** zookeepr's own notification (AC-NOTIF-27) stands in the lower right corner of a monitor, and changes its size there. On Wayland only a layer shell places a window, and the app has to know before it opens one whether there is one: without it the desktop shows the notification.

**Diff.**
- X11: a pop-up opens exactly where it is told to, without the 2 px that upstream adds, and a new size keeps its lower right corner and puts it above the others again.
- Wayland: `has_layer_shell()` says whether the compositor offers `zwlr_layer_shell_v1`.

**Effect.** `tests/notify_window.rs` opens the real window on Xvfb, with a panel's work area. Other windows open as before.

**Drop when.** A `gpui_platform_linux` release places pop-ups exactly, keeps their corner and says whether there is a layer shell.

## gpui_platform_linux 0.3.0: X11 tells of changed displays (own notifications, 2026-12-30)

| | |
|---|---|
| Upstream | As above; a dependency of the pinned `gpui_platform =0.3.0` |
| Copy / diff | The same copy and diff file: `src/linux/x11/{client,display}.rs`, +33 / −3 |

**Why.** On X11 GPUI never calls the app's `observe_displays`, and `X11Display` has the screen's size of when the app connected. A notification stayed where a monitor had been, and after a change of the resolution the next one was placed by the old size.

**Diff.** The client selects RandR's `SCREEN_CHANGE_NOTIFY` on the root window and calls the displays callback for each, as the Wayland client does for its outputs. `X11Display::new` asks for the root window's size now.

**Drop when.** A `gpui_platform_linux` release reports changed displays on X11.
