> Non-authoritative research. Superseded by docs/DECISIONS.md wherever they conflict.

# UI stack & visual design system

> **Research input, not authoritative.** This was written during planning on 2026-12-13. Where it disagrees with [`../DECISIONS.md`](../DECISIONS.md), the decision record wins. Superseded topics include: PTYs in the GUI process, the `zk`/`ZK_*` names, the `zk guest`/`zk-host` relay, passive-only usage, the right agent panel and `~/.cache` deploy paths. See [`../PLAN.md`](../PLAN.md) for the current design.

Scope: GUI framework, terminal-grid rendering, fonts, OLED theme, window layout, keyboard model, and how to develop/test the UI from WSL. Rendering of the terminal *contents* (libghostty-vt wrapper, PTYs) belongs to the terminal-core chunk; this doc covers how the UI draws what the terminal core provides.

Date of research: 2026-12-13. Reference checkouts: `herdr-app` (Apache-2.0), `orca` (MIT).

---

## TL;DR recommendation

1. **Framework: GPUI, the official `gpui` 0.3.x crate** (Apache-2.0, now in its own repo `zed-industries/gpui`, first standalone release 0.3.0 on 2026-12-09) with `gpui_platform` 0.3.0. Herdr ships the same kind of app (a libghostty terminal multiplexer for Windows, Linux and WSL) on a GPUI snapshot (`gpui-pre` 0.3.14), so we can port its terminal painter and sprites. Its Windows renderer is Direct3D 11 (feature level 10.1+). DXGI falls back to WARP when no GPU driver is present, which makes it the best option for weak hardware on Windows. Linux uses wgpu with Vulkan and GL backends. In an independent 2026 benchmark it had the lowest RSS (98 MiB).
2. **Pin GPUI exactly (`=0.3.x`) and start without patches.** Herdr carries about 40 vendor patches (`herdr-app/vendor/PATCHES.md`). Most exist for its JS mod system, screenshots and macOS, and zookeepr needs none of those. Vendor a crate only when a bug actually bites. The likely candidates are dead keys (Herdr Win1, L3), the WSLg clipboard (L8) and the dark first frame (L4). Keep a `PATCHES.md` ledger in Herdr's style.
3. **M0 gate:** a spike that renders a 200×60 grid must pass these budgets before we commit to GPUI: idle CPU about 0 (no periodic wakeups), first frame under 300 ms, RSS under 120 MB, and smooth output on WSLg, Linux X11 with llvmpipe, and Windows with WARP. An article reports GPUI idle cost at 743 ms CPU per minute, so this has to be measured, not assumed. **Fallback if the gate fails:** `winit` 0.30 + `wgpu` 31 (GL backend allowed) + `glyphon` 0.12 / `cosmic-text` 0.19 / `swash`, with hand-written chrome. The UI is small enough for that to be practical, and the row-ops terminal painter ports over.
4. **Reject** iced (no automatic software fallback, it panicked on lavapipe, release cadence is slow), egui (redraws the whole UI each frame, terminal would be a custom mesh, weaker shaping), Slint (no low-level drawing for a cell grid, licence terms, CPU outlier in the benchmark), Xilem/Vello (alpha, needs compute shaders, 495 MiB RSS) and Tauri (webview RAM; contradicts the Rust/performance goal).
5. **Fonts are embedded with `include_bytes!` and registered via `add_fonts`, about 3.3 MB in total:** `Geist-Variable.ttf` (UI), `JetBrainsMono-Variable.ttf` + `-Italic-Variable.ttf` (terminal) and `SymbolsNerdFontMono-Regular.ttf` (icons, used as a fallback for both). Herdr and Orca do the same. It looks identical to "JetBrains Mono Nerd Font" and costs about half the bytes. Fonts are not subset or modified, which avoids OFL renaming obligations.
6. **Box drawing, blocks, braille and powerline glyphs are drawn as sprites**, not taken from the font: port `herdr-app/src/sprites.rs` (Ghostty-style geometry, gaplessly aligned to the cell). Nerd Font PUA icons come from the bundled symbols font and are fitted to the cell, using Herdr's `icon_glyph`/`fallback_icon` method.
7. **OLED theme:** pure `#000` everywhere (window, terminal, sidebars). Chrome is separated by 1 px hairlines and a few near-black surfaces. Colour is used only for state: working = amber, blocked = coral, done = blue, idle = grey, always together with a distinct glyph so it works for colour-blind users. There are no gradients, shadows, rounded cards, spinners, animations or cursor blink, so idle redraws are zero.
8. **Layout:** a single top bar inside the custom titlebar (environment group, project tabs, usage meters), a left sidebar (worktrees → terminals), one terminal view, and an optional right panel listing agents sorted by urgency. **No splits in v1.** There is a **minimal command palette** (`Ctrl+Shift+P`) that doubles as the prompt for "new worktree" and similar actions. There are no menus, context menus or settings UI; configuration lives in a config file with an "Open config" action.
9. **Keyboard-first:** one action registry whose action IDs are shared with the CLI/socket (`worktree.create`, `terminal.new`, `agent.next_blocked`, …). Global chords use only `Ctrl+Shift+<key>` and `Alt+<digit>`; every other key goes to the terminal.
10. **Dev loop from WSL:** run the Linux build under WSLg. Build and run the Windows build with the native Windows toolchain, invoked from WSL through interop on a Windows-side checkout. GPUI release builds for Windows need `fxc.exe`, so `cargo-xwin` is only good for `cargo check`. CI uses `windows-latest` and `ubuntu-22.04` runners.

---

## How Herdr does it

**Stack** (`herdr-app/Cargo.toml`):
- `gpui = { package = "gpui-pre", version = "=0.3.14" }`, `gpui_platform = { package = "gpui-pre-platform", features = ["font-kit","x11","wayland","runtime_shaders"] }`, plus per-OS `gpui-pre-linux`, `gpui-pre-windows` and `gpui-pre-macos`.
- `gpui-pre` is a crates.io snapshot of Zed's GPUI ("gpui-pre snapshot of zed@…"), now at 0.3.16. It predates the official standalone `gpui` 0.3.0.
- All of these are `[patch.crates-io]`'d to local copies under `vendor/`.
- It also vendors `gpui-kit` (`gpui-base`), QuickJS-JIT and XIM crates.
- `crates/herdr-shell` is 35k lines: a JS/QuickJS "mods" host that draws the sidebar, tabs, agents list and worktree UI from `defaults/mods/*/main.js`.

**Vendor patches** (`herdr-app/vendor/PATCHES.md`): gpui-pre 13, wgpu 5, linux 8, apple 5, macos 9, windows 6, plus gpui-base 27. The ones relevant to us:

| Patch | Problem | Does zookeepr need it? |
|---|---|---|
| Win1 / L3 / L6 | Dead-key composition on Windows; dead keys and XIM (CJK) on Linux | **Probably.** Test early with US-Intl / DE layouts. |
| L8 | WSLg has no primary selection, so middle-click paste fails | Dev convenience only. Can be handled in the app instead. |
| L4 | White first frame on dark Linux desktops | Yes for OLED. Alternative: create the window hidden or with a black background. |
| L7 | `dlopen` libxkbcommon-x11 so Wayland-only distros start | Packaging (M5). |
| L1 | Wayland snap from maximized keeps the old size | Nice to have. |
| G9 / W5 / Win5 | `font_table` for exact Ghostty cell metrics | **Avoidable.** We bundle the font, so we can parse its metrics with `ttf-parser` from our own bytes. |
| Win4 | DirectWrite returns `.notdef` instead of `None` | **Avoidable.** Check coverage with `ttf-parser` cmap on the bundled bytes, as Herdr's `icon_glyph` already does. |
| Win7 | Tiny plain-quad shader for WARP performance | Partly upstream in 0.3.14. Re-measure on WARP. |
| G1/W1/L2/Win2/M*, G4/W2/Win3, G5–G7, G12, G13, quickjs, gpui-base | Screenshots, SVG hot reload, mod hooks, macOS, tooltips | **No.** |

**Terminal grid painting** (`herdr-app/src/terminal.rs`, 6,733 lines):
- `TerminalView` renders a `canvas(...)` whose paint closure calls `paint_grid(bounds, grid, focused, frame, window, cx)` (`terminal.rs:2890`, `:3443`).
- `paint_grid` works as follows:
  - It paints one background quad, then per-row ops built by `row_ops()` (`terminal.rs:2594`). `RowOp` is `Bg{from,to,color}` (merged background runs), `Sprite{x,text,color}`, `Icon{x,offset,font,glyph,size,color}`, `Text{x, ShapedLine}` (runs of identical style shaped with `shape_line(...).with_cell_positions(...)`, which is the G9 patch) and `Decoration`.
  - **Row cache:** `keep_rows()` (`terminal.rs:2573`) keys painted rows by `Rc::as_ptr(row)` plus the cursor column. `Vt::frame()` keeps the same `Rc` for unchanged rows (even when they scroll), so a spinner line rebuilds one row, not the screen. This is the single most important performance idea to copy.
  - Edges snap to device pixels (`snap`, `snap_box`) so adjacent cells don't show seams.
  - Alt-screen padding is painted in the program's edge colours (`padding_runs`, `terminal.rs:2829`).
  - Kitty images are painted in three layers.
- Output pacing: `OUTPUT_TIME_PER_TURN = 6ms` (`terminal.rs:24`). The UI drains PTY output for at most 6 ms per turn, then paints.
- No cursor blink code exists, so an idle window does not wake up.
- Cell metrics: `cell_metrics` / `font_cell_metrics` / `glyph_x` (`terminal.rs:2196-2330`) mirror Ghostty's cell sizing and glyph centring.
- Icons: `icon_glyph()` (`terminal.rs:1950`) reads the glyph id and bounds straight from the bundled `SymbolsNerdFont-Regular.ttf` via `ttf-parser`, bypassing shaping because system fonts may shadow PUA code points. `row_ops` fits the icon to 1 cell, or 2 cells if followed by a space.
- Keys and mouse: `key_bytes`/`map_key` (`terminal.rs:2018-2170`) go through libghostty's key encoder, `mouse_mods`/`scroll_mouse_bytes` through its mouse encoder, and `EntityInputHandler for TerminalView` (`terminal.rs:3217`) handles IME preedit.
- RTL/bidi, link detection, search, image paste and screenshots make up a large part of the file. **We cut all of that for v1.**

**Sprites** (`herdr-app/src/sprites.rs`, 516 lines):
- Covers box drawing U+2500–257F (light/heavy/double tables, arcs `╭╮╯╰`, dashes), block elements, braille, and powerline U+E0B0… .
- Draws with `paint_quad` (batched, cheap) and `PathBuilder` + `paint_path` for arcs, diagonals and powerline triangles.
- Its header says "as Ghostty does". The geometry originates from Ghostty (MIT).

**Fonts** (`herdr-app/src/settings.rs:1070-1087`, `herdr-app/assets/fonts/`):
- `include_bytes!` of `Geist.ttf` (126 KB), `GeistMono-*`, `JetBrainsMono-Variable.ttf` (303 KB), `JetBrainsMono-Italic-Variable.ttf` (309 KB) and `SymbolsNerdFont-Regular.ttf` (2.53 MB).
- Registered with `cx.text_system().add_fonts(...)` (`main.rs:212`).
- Defaults: terminal font `"JetBrains Mono"`, UI font `"Geist"` at 13 px.
- Licences: `OFL.txt`, `OFL-JetBrainsMono.txt` and `LICENSE-SymbolsNerdFont.txt` (MIT), all in `THIRD-PARTY-NOTICES`.
- GPUI's `Font.fallbacks: Option<FontFallbacks>` is wired to `IDWriteFontFallbackBuilder` on Windows (`vendor/gpui-pre-windows/src/direct_write.rs:312`) and to a cosmic-text user fallback chain on Linux (`vendor/gpui-pre-wgpu/src/cosmic_text_system.rs`).

**Theme** (`herdr-app/src/settings.rs:17-95`):
- A `Palette { background, foreground, selection, cursor, ansi[16], status[3] }`.
- Presets `graphite`, `ink`, `moss` and `paper`. Chrome colours are derived from the palette.
- Status colours for dark themes: working `#e5c07b`, blocked `#f0705f`, done `#76a8ff`, idle grey.
- None of the presets is true black: graphite's background is `#17191d`.

**Chrome:**
- The sidebar, tabs, agents list and worktrees are JS mods: `defaults/mods/agents/main.js` (474 lines), `tabs` (157), `spaces` (573) and `worktree` (411). They run on herdr-shell and gpui-kit.
- The agents list sorts by `RANK = { blocked: 4, done: 3, working: 2, idle: 1 }` into the sections "Needs you / Done / Working / Idle" (`agents/main.js:53-67`).
- "Done" turns into "idle" once the user has looked at it.
- Working shows a spinning SVG (`.spin(900)`). zookeepr uses a static glyph instead.
- Window titlebar: `herdr-app/src/window/titlebar.rs` (290 lines).
  - Windows: the system titlebar is always hidden and the app draws a strip with Windows' own caption buttons, so snap layouts keep working.
  - Linux: decorations are requested from the compositor. When it refuses (GNOME), the app draws the buttons and resizes from the window edges.
- Views are cached with `view.cached(...)` (`window.rs:5974`) so chrome updates don't rebuild terminals.

**GPU backends:**
- Windows (`vendor/gpui-pre-windows/src/directx_devices.rs`): D3D11 with feature levels 11.1, 11.0 and 10.1. It walks all DXGI adapters, which includes the "Microsoft Basic Render Driver" (WARP) on driverless machines. Herdr comments that plain shaders must stay tiny because WARP runs them on the CPU (`directx_renderer.rs:2188`).
- Linux (`vendor/gpui-pre-wgpu/src/wgpu_context.rs:494`): `Backends::VULKAN | GL`. Adapters are sorted by device type, then backend, and each is tried against the surface; CPU adapters are ranked last. `ZED_DEVICE_ID` overrides the choice.
- Herdr's README still says "Linux needs … a working Vulkan driver". Treat GL fallback as **unverified**.

**Reuse estimate (Apache-2.0, attribution + NOTICE + "modified" marks required):**

| Herdr source | Lines | Reuse in zookeepr |
|---|---:|---|
| `src/sprites.rs` | 516 | About 90%, ported almost verbatim |
| `src/terminal.rs` row ops, row cache, `paint_grid`, cell metrics, icon fit, key/mouse encoding, IME handler | ~1,300–1,600 of 6,733 | Port with cuts (no bidi, links, images, search or mods) |
| `src/win32_keys.rs`, parts of `src/keys.rs` | ~56 + ~200 | Key parsing and Windows quirks |
| `src/window/titlebar.rs` | 290 | Windows caption strip and Linux CSD buttons |
| `src/window.rs`, `crates/herdr-shell`, `defaults/mods/*` | 10.5k + 35k + JS | **Do not reuse.** Rewrite the chrome in plain GPUI Rust (est. 1–1.5k lines) |
| `src/vt.rs` (libghostty wrapper) | 3,413 | Terminal-core chunk's decision |

## How Orca does it

Orca is **Electron 45 + React + Tailwind**, not Rust: `orca/package.json` has `"electron": "45.6.1"` and `@tailwindcss/vite`. The terminal is xterm.js with the WebGL addon (`@xterm/addon-webgl` 0.20 beta). The only Rust is native helpers under `orca/native/*` (e.g. `orca-terminal-host`, `orca-sidecar`, `windows-*`), and none of them is UI. `src/main/ghostty/*` only imports Ghostty *config/themes*; Orca does not render through libghostty. **Nothing in Orca is reusable as UI code for zookeepr.** What we take from it is design guidance:

- `orca/docs/STYLEGUIDE.md`: "monochrome and quiet; neutral greys carry the chrome, colour is reserved for state". It uses Geist for the UI and mono for anything literal or path-like, and hairline separators instead of frames. zookeepr adopts the same principles.
- Fonts (`orca/src/renderer/src/assets/fonts/`): `Geist-Variable.woff2` (70 KB) + `SymbolsNerdFontMono-Regular.woff2` (1.18 MB) as an icon fallback. This is the same split we recommend (we use TTF because GPUI's DirectWrite and cosmic-text loaders take sfnt bytes).
- Agent tokens (`orca/src/renderer/src/assets/main.css:392-398, 583-585`): `--agent-working` (yellow) and `--agent-question` (orange). The status semantics match Herdr's.

---

## Options & tradeoffs

Versions are from crates.io on 2026-12-13: gpui 0.3.0 (2026-12-09), gpui-pre 0.3.16, gpui-fast 0.1.22, iced 0.14.0 (2025-12-07, no newer release), egui/eframe 0.38.0, slint 1.19.1, xilem 0.5.0, vello 0.12.1, wgpu 31.0.1, winit 0.30.13, glyphon 0.12.0, cosmic-text 0.19.0, swash 0.2.10, softbuffer 0.4.8.

Empirical numbers come from the GoldStrikeArch "Rust desktop GUI ecosystem" study (2026; 80 apps; Linux software-GPU and Windows rounds): https://github.com/GoldStrikeArch/rust-gui-desktop-ecosystem-state (reports `10-empirical-results.md`, `18-linux-reality-results.md`, `21-windows-reality-results.md`). They measured gpui 0.2.2, which predates the wgpu Linux backend.

| Criterion | **GPUI 0.3** | winit+wgpu+glyphon (custom) | iced 0.14 | egui 0.38 | Slint 1.19 | Xilem 0.5 / Vello | Tauri 2 |
|---|---|---|---|---|---|---|---|
| Windows | D3D11 FL10.1+, WARP adapter fallback | DX12 → Vulkan → GL (WGL), backend-dependent | wgpu or tiny-skia | wgpu or glow | FemtoVG GL / Skia / software | wgpu (compute) | WebView2 |
| Linux X11 + Wayland | Both (wgpu Vulkan or GL) | Both (winit) | Both | Both | Both | Both | WebKitGTK |
| WSLg (dev) | Works for Herdr (L8 patch exists for it); Vulkan via dzn is flaky, GL via d3d12 Mesa | Same wgpu story | Same | glow works well | Good (GL/software) | GL only | OK |
| Weak / old GPU | **Best on Windows** (DX10.1 class + WARP); Linux needs Vulkan or GL3.3 class [INFERENCE] | GL backend reaches GL3.3/GLES3; DX12 path needs FL11 + WDDM2 | tiny-skia CPU fallback exists but **no auto-fallback** (panicked on lavapipe) | glow GL2+/ES2: very broad | Software renderer: broadest | Needs compute shaders: **poor** | Webview, heavy |
| Idle CPU | Demand-driven, but an audit reports 743 ms CPU per idle minute → **measure** (M0) | Fully under our control (0) | Reactive rendering since 0.14 | Reactive mode is 0 when idle; redraws everything on any change | CPU outlier (15.8% avg on dashboard, Windows) | n/a | WebView helpers |
| RAM | **98 MiB max RSS** (dashboard, Windows, lowest of 10) | Lowest possible [INFERENCE ~40–70 MB] | Moderate | Moderate | Moderate | 495 MiB | 489 MiB + 6 helpers |
| Startup | Audit: ~231 ms to first frame (vs 40 ms for a lean engine) | Fast | Fast | Fast | Fast | Slow | Slow |
| Stripped binary, todo app | 4.3 MB | ~5–8 MB [INFERENCE] | 8.5 MB | 10.5 MB | 13.2 MB | 9.7 MB | 6.4 MB + runtime |
| Crates / clean build | 391 / 56 s (M4 Pro) | ~150 / fast | 140 / 22 s | 156 / 27 s | 302 / 42 s | 143 / 28 s | 204 / 36 s |
| Text shaping & quality | DirectWrite on Windows (native fallback); cosmic-text on Linux | cosmic-text + swash (grayscale); fallback via fontdb, weaker on Windows | cosmic-text | epaint (own); limited shaping | Own + platform | parley | Browser (excellent) |
| Font fallback for NF icons | `Font.fallbacks` on both OSes | Manual | cosmic-text | Manual font list | Limited | parley/fontique | CSS |
| IME / dead keys | Yes (`EntityInputHandler`); dead-key bugs patched by Herdr | winit IME events, we write preedit UI | Yes | Yes | Yes | Partial | Browser |
| 200×60 grid @120 fps | Proven by Herdr and Zed: shaped runs + glyph atlas + row cache | Proven by Rio/WezTerm-style renderers; we write it | Custom shader widget needed | Custom mesh each frame | Must render to an image (CPU) or GL underlay: **awkward** | Overkill | xterm.js WebGL |
| Widgets we'd use | None built in; a few divs + one text input (about 400 lines) | Everything by hand (layout, focus, input, clipboard, DPI) | Rich | Rich | Rich | Some | HTML |
| Maintenance risk | Pre-1.0 churn (0.3.0 shipped breaking crate renames); repo days old; Zed-governed. Mitigate with exact pin + ledger | Many small deps, but stable APIs (winit 0.30, wgpu yearly majors) | Slow releases (1 per year) | Stable, frequent | Stable; GPLv3 / royalty-free-with-attribution / commercial | Alpha | Stable |
| Windows build from Linux | **Release needs `fxc.exe`** (build script gated on *host*, gpui-component#3902); build on Windows | `cargo-xwin` works (WGSL compiled at runtime by naga) | xwin OK | xwin OK | xwin OK | xwin OK | Must build MSI on Windows |
| Reuse from Herdr | **High** (painter, sprites, keys, titlebar) | Low (port the painter's logic) | Low | Low | None | None | None |

**Why GPUI wins for zookeepr despite its weight:**
- The hardest part of this product is a correct, fast, Ghostty-faithful terminal grid with IME, dead keys, Nerd Font icons and box drawing on Windows, Linux and WSLg. Herdr has already solved that on GPUI, and the code is Apache-2.0.
- GPUI's Windows path (D3D11 down to FL10.1, plus WARP) reaches older hardware than any wgpu-based option.
- Zookeepr's own chrome is tiny: tabs, two lists, a palette and meters. GPUI's lack of widgets therefore costs little.
- We deliberately avoid gpui-component/gpui-kit. It pins `gpui-pre` exactly, adds many dependencies, and we need only one text input.

**When to fall back to the custom winit+wgpu stack:**
- The M0 spike shows non-zero idle wakeups that can't be fixed with a small patch.
- GL fallback on Linux/WSLg doesn't work, or WSLg rendering is broken.
- The GPUI API churns faster than one upgrade per quarter that we can absorb.

The fallback keeps the same structure: the row-ops painter, sprites, theme tokens and action registry are framework-agnostic data. Only the view and widget layer gets rewritten (est. 3–5k lines for layout, focus, input, IME and the renderer).

**Which GPUI crate:**
- **Official `gpui` / `gpui_platform` 0.3.x**, not `gpui-pre` and not `gpui-fast`.
- The official crate has an owner (Zed), a repo with `RELEASE_NOTES.md`, and is what Zed and Delta track.
- `gpui-pre` is a snapshot republisher. `gpui-fast` is Longbridge's fork; it claims −88% idle CPU and fixed the host-gated `fxc` cross-build (gpui-fast#203), but it is a second fork to trust.
- Note the renames sitting in `RELEASE_NOTES.md` "Unreleased" (`gpui_windows` → `gpui_platform_windows`, `gpui_d3d11` → `gpui_renderer_d3d11`, `gpui_wgpu` → `gpui_renderer_wgpu`). The crates.io 0.3.0 tree already exposes `gpui_platform_windows`, `gpui_platform_linux` and `gpui_renderer_wgpu`.
- If the M0 idle measurement fails and gpui-fast fixes it, switching to gpui-fast is a one-line `[patch]` decision.

---

## Recommended design for zookeepr

### 1. Process & threading (UI side)
- One process and one GPUI app with one main window. A second window is not needed in v1.
- The UI thread owns the model entities (environments → projects → worktrees → terminals → agent state) and every `Vt`. libghostty-vt is not thread-safe, which is the same reason Herdr keeps it on the UI thread.
- Background threads (PTY readers, git, usage polling, control socket) never touch UI state. They send messages over `async-channel`, and the UI task drains them.
- **Output pacing** (copied from Herdr):
  - Drain PTY bytes for at most 6 ms per turn, feed `vt.feed(bytes)`, mark the terminal dirty, then `cx.notify()` its view.
  - GPUI coalesces notifications to the next vsync, so a flood of output produces at most one frame per refresh.
- **Visible-only painting:** only the focused worktree's visible terminal is in the element tree. Hidden terminals keep parsing but are never painted.
- **Cached views:** `TerminalView` is wrapped in `.cached(...)` (as in `herdr-app/src/window.rs:5974`). Agent-status or usage changes then repaint only the chrome views, and the terminal's row-ops cache stays intact.
- **No timers in the UI:**
  - The cursor does not blink (default off; optional setting).
  - Nothing animates; the "working" glyph is static.
  - The "time since" labels in the agent panel recompute only when something else repaints. An optional 60 s coarse tick runs only while the window is focused.
  - Usage refresh cadence is owned by the usage chunk (minutes, off the UI thread).

### 2. Terminal grid painting (port of Herdr)
```rust
// grid_paint.rs — framework-facing; inputs are plain data from terminal core
pub enum RowOp {
    Bg { from: u16, to: u16, color: Rgba, selected: bool },     // merged runs
    Text { x: u16, line: ShapedLine },                           // same-style run, cell-positioned
    Sprite { x: u16, ch: char, color: Rgba },                    // box/block/braille/powerline
    Icon { x: u16, glyph: GlyphId, size: Px, offset: Point, color: Rgba }, // NF PUA from bundled symbols font
    Deco { from: u16, to: u16, underline: Option<(UnderlineStyle, Rgba)>, strike: Option<Rgba> },
}
struct PaintedRow { row: Rc<Row>, cursor_col: Option<u16>, ops: Vec<RowOp> }
// keep_rows(): reuse ops when Rc::ptr_eq(row) && same cursor column (Herdr terminal.rs:2573)
// invalidate all rows when font size / cell metrics / palette / scale factor change
```
- Paint order:
  1. Pane background quad (`#000`, or the terminal's own default background).
  2. Background runs.
  3. Text runs.
  4. Sprites and icons.
  5. Decorations.
  6. Cursor: a block with the cell text redrawn in the background colour, a bar, or an underline. A hollow block is used when unfocused.
  7. IME preedit, drawn inline at the cursor.
  8. Scroll indicator, a 3 px thumb shown only when the viewport is not at the bottom.
- Snap every edge to device pixels (Herdr `snap` / `snap_box`).
- **Cell metrics come from our bundled font bytes** via `ttf-parser`: advance of `M`, ascender, descender, line gap, underline position and thickness. Herdr's G9/Win5/W5 `font_table` patches are therefore unnecessary. Line height is a `1.0`–`1.3` multiplier (default 1.15) and is rounded to device pixels.
- **Ligatures: off by default.** This avoids Herdr's cursor-cell split logic and the extra shaping; it is a setting for M5.
- **Throughput estimate for 200×60:**
  - A worst-case full redraw is 60 rows × about 3–8 runs, i.e. ≤500 `shape_line` calls. GPUI's line-layout cache hits on repeated text.
  - Up to 12k glyph sprites go into the atlas in a handful of instanced draws. Trivial for any D3D10.1 / GL3.3 GPU.
  - On WARP or llvmpipe a full redraw is expected at 30–60 fps [INFERENCE]. The row cache keeps typical agent output (spinner and status lines) to 1–3 rebuilt rows per frame.
- What is **cut** compared with Herdr: bidi/RTL, link detection and hover, search UI, kitty images (could return in M5 if wanted), image paste, screenshot capture and mod hooks.

### 3. Sprites vs font for special glyphs
| Range | Source | Why |
|---|---|---|
| U+2500–257F box drawing, U+2580–259F blocks, U+2800–28FF braille, U+E0B0–E0BF (+E0D2/E0D4) powerline, U+1FB00–1FBFF legacy computing (subset) | **Sprites** (`sprites.rs` port: quads; paths for arcs, diagonals and triangles) | Font glyphs never span the cell exactly, which leaves gaps in TUIs and agent boxes. Ghostty does the same. |
| Nerd Font PUA U+E000–F8FF, U+F0000–10FFFD | Bundled `SymbolsNerdFontMono-Regular.ttf`, looked up by glyph id via `ttf-parser`, fitted to 1 or 2 cells | Deterministic: no system font can shadow the code points (Herdr `terminal.rs:1950`) |
| Everything else | JetBrains Mono → platform fallback (DirectWrite system fallback; fontconfig/fontdb on Linux) | CJK and emoji come from system fonts |

M5 optimisation if WARP profiling shows path cost: rasterise sprite glyphs once per `(char, cell_size)` into an atlas with `tiny-skia` and draw them as monochrome sprites.

### 4. Fonts: bundling plan
| File (upstream) | Licence | Size | Use |
|---|---|---:|---|
| `Geist[wght].ttf` (vercel/geist-font) | OFL-1.1 | ~126 KB | All UI text; weights 400/500/600 from one variable file |
| `JetBrainsMono[wght].ttf` (JetBrains/JetBrainsMono) | OFL-1.1 | ~303 KB | Terminal regular and bold (wght 400/700) |
| `JetBrainsMono-Italic[wght].ttf` | OFL-1.1 | ~309 KB | Terminal italic (agents use italic for thinking and dim text) |
| `SymbolsNerdFontMono-Regular.ttf` (ryanoasis/nerd-fonts v3.5.x) | MIT (Nerd Fonts) + upstream icon-set licences (Font Awesome OFL/CC-BY, Material Design Apache-2.0, Codicons CC-BY-4.0, Octicons MIT, …) | ~2.5 MB | Icons for terminal and UI |
| **Total** | | **~3.25 MB** | Raw in the binary; the installer compresses it |

- Embed with `include_bytes!` and register once at startup: `cx.text_system().add_fonts(vec![Cow::Borrowed(GEIST), Cow::Borrowed(JBM), Cow::Borrowed(JBM_I), Cow::Borrowed(SYMBOLS)])`. Static `Cow::Borrowed` means no copy on our side; the pages are mapped lazily from the executable.
- **No subsetting and no modification.** Icon sets used by agent statuslines and prompts (starship, oh-my-posh, `omp` themes) are unpredictable. Leaving the files unmodified also avoids OFL "Reserved Font Name" questions.
- Ship `licenses/` with `OFL-Geist.txt`, `OFL-JetBrainsMono.txt` and `LICENSE-NerdFonts.txt`, and list them in `THIRD-PARTY-NOTICES`.
- **Why not the patched "JetBrainsMono Nerd Font Mono" files?**
  - Regular, Bold and Italic would each embed the full ~2.4 MB icon set, about 7 MB in total, and the variable weight axis is lost.
  - The rendered result is the same, because the patched font is JetBrains Mono plus these symbols.
  - Users who prefer a system-installed `JetBrainsMono Nerd Font` can set `terminal.font_family` to it. The bundled symbols fallback stays active and is harmless.
- **Fallback chains** (GPUI `Font { family, fallbacks: Some(FontFallbacks(...)) }`):
  - Terminal: `JetBrains Mono` → `Symbols Nerd Font Mono` → system. Icons are resolved via glyph id, as described above.
  - UI: `Geist` → `Symbols Nerd Font Mono` → system (Segoe UI / Noto).
  - **Tabs use Geist.** Icons in chrome are emitted as **their own span** in `Symbols Nerd Font Mono` with a fixed square box, not left to implicit fallback, so baseline and centring are identical on DirectWrite and cosmic-text. This meets the "tabs can render Nerd Font icons" requirement without a monospace UI.
- **Sizes:**
  - Terminal 13 px (config `terminal.font_size`; zoom with `Ctrl+=` / `Ctrl+-` / `Ctrl+0`).
  - UI 13 px with a 12 px secondary line; 11 px uppercase section labels with 0.05em tracking (Orca convention).
- **Antialiasing:** **grayscale** everywhere. Subpixel (ClearType) AA produces colour fringes on QD-OLED (triangular) and WOLED (RWBG) subpixel layouts. Verify which DirectWrite mode GPUI uses; patching to `DWRITE_TEXT_ANTIALIAS_MODE_GRAYSCALE` is a small, contained change if needed [INFERENCE: GPUI's current mode unverified].

### 5. OLED theme tokens
Principles:
- True black canvas, hairline separation and no large bright areas.
- Default chrome text is *muted*; only the active item is bright. This limits static bright pixels and therefore burn-in.
- Colour means state and nothing else.
- No gradients, shadows, blur, transparency, rounded cards or animations. Radius is 0 everywhere; the palette overlay may use 2 px.

**Chrome tokens** (`theme.rs`, `const` struct; overridable from config):

| Token | Hex | Contrast on #000 | Use |
|---|---|---:|---|
| `bg` | `#000000` | — | Window, sidebars, terminal default bg, titlebar |
| `surface` | `#0c0c0c` | — | Transient overlays only (palette, prompt) |
| `surface_hi` | `#161616` | — | Selected row / active tab background (small areas) |
| `border` | `#1c1c1c` | — | 1 px hairlines between regions |
| `border_focus` | `#3a3a3a` | — | Focused pane outline, palette border, input underline |
| `fg` | `#d0d0d0` | 13.6:1 | Primary text (active items, terminal fg) |
| `fg_strong` | `#f0f0f0` | 18.4:1 | Active tab label, palette query text (tiny areas only) |
| `muted` | `#8a8a8a` | 6.1:1 | Inactive tabs, secondary labels, paths, usage text |
| `faint` | `#4a4a4a` | 2.4:1 | Disabled items, separators drawn as text (`·`, `│`) |
| `accent` | `= fg_strong` | — | Monochrome accent: active tab underline (1 px), focus caret |
| `working` | `#e5c07b` | 12.2:1 | Status glyph `●` (static) |
| `blocked` | `#f0705f` | 7.2:1 | Status glyph `!` and "needs input" label; title badge |
| `done` | `#76a8ff` | 8.8:1 | Status glyph `✓` |
| `idle` | `#5c5c5c` | 3.1:1 | Status glyph `○` |
| `warn` | `#e5c07b` | 12.2:1 | Usage ≥ 80% |
| `crit` | `#f0705f` | 7.2:1 | Usage ≥ 95%, errors |
| `selection_bg` | `#26344a` | — | Terminal and list selection |
| `scroll_thumb` | `#2a2a2a` | — | Terminal scroll indicator (3 px, only when scrolled) |

Status is always **glyph + colour**: `!` blocked, `●` working, `✓` done, `○` idle. Herdr's yellow/red/blue triad was chosen over green for "done" because red and green collide for deuteranopes.

**Terminal palette "zookeepr-oled"** (One Dark–derived, lifted for a pure black background; colour 0 is not `#000`, so black-on-default text stays visible):

| # | Name | Hex | # | Name | Hex |
|---|---|---|---|---|---|
| 0 | black | `#1e1e1e` | 8 | bright black | `#6b6b6b` |
| 1 | red | `#e06c75` | 9 | bright red | `#ff8b8b` |
| 2 | green | `#98c379` | 10 | bright green | `#b5e08f` |
| 3 | yellow | `#e5c07b` | 11 | bright yellow | `#f5d59a` |
| 4 | blue | `#61afef` | 12 | bright blue | `#8cc4ff` |
| 5 | magenta | `#c678dd` | 13 | bright magenta | `#dda0f0` |
| 6 | cyan | `#56b6c2` | 14 | bright cyan | `#7fd3dc` |
| 7 | white | `#c8c8c8` | 15 | bright white | `#f0f0f0` |

- `foreground #d0d0d0`, `background #000000`, `cursor #d0d0d0` (cursor text `#000000`), `selection_bg #26344a`, `selection_fg` unchanged.
- Bright black `#6b6b6b` gives 3.9:1. Agents render dim and secondary text with it, so it must stay readable.
- The faint/dim SGR attribute renders at 60% opacity, as in Herdr's `cell_color`.
- Ask the terminal core to apply a **minimum-contrast** rule only when fg ≈ bg, as Herdr's `readable()` in `vt.rs:74` does, with a threshold of about 1.5. This rescues programs that print black-on-black.

### 6. Window layout (default, ≥ 1280 px wide)
```
┌ titlebar = top bar (28px, drag region) ─────────────────────────────────────────────────────────────────┐
│ WIN  WSL·Ubuntu  WSL·Arch │ zookeepr  herdr-app  dotfiles  +        cc 5h 42% · 7d 18%  cx 31%  gh 120/300  ─ □ × │
├──────────────────────┬──────────────────────────────────────────────────────────────┬────────────────────────┤
│ WORKTREES        ⌃⇧N │ claude · feat/ui-stack · ~/p/zookeepr.wt/ui-stack            │ AGENTS          ⌃⇧A    │
│▌main              ●  │                                                              │ NEEDS YOU              │
│ feat/ui-stack     !  │ $ claude                                                     │ ! claude  ui-stack 2m  │
│ fix/pty           ✓  │ ╭──────────────────────────────────────────────────────╮     │ WORKING                │
│ + new worktree       │ │ ✻ Welcome to Claude Code                             │     │ ● codex   main     14m │
│                      │ ╰──────────────────────────────────────────────────────╯     │ DONE                   │
│ TERMINALS        ⌃⇧T │                                                              │ ✓ pi      fix/pty   1h │
│▌1 claude          !  │ > Create the ui-stack doc                                    │ IDLE                   │
│ 2 shell              │                                                              │ ○ omp     docs         │
│ 3 codex           ●  │                                                              │                        │
│                      │                                                              │                        │
├──────────────────────┴──────────────────────────────────────────────────────────────┴────────────────────────┤
│ (no status bar in v1: path/branch live in the terminal header line; keys are discoverable via ⌃⇧P)          │
└────────────────────────────────────────────────────────────────────────────────────────────────────────────┘
  ▌ = 2px fg_strong marker on the selected row (no filled highlight beyond surface_hi)
```
- **Top bar (titlebar row, 28 px)**, left to right:
  - **Environment group:** `WIN`, `WSL·<distro>` for each distro, or a single `LOCAL` on the Linux build. The active environment is shown in `fg_strong`, the others in `muted`.
  - A `│` separator.
  - **Project tabs for the active environment.** The active tab gets a 1 px underline; each tab shows a small aggregated status glyph if one of its agents is blocked.
  - `+` opens the "open project" palette.
  - Right side: **usage meters** as compact muted text (`cc` Claude, `cx` Codex, `gh` Copilot), switching to `warn`/`crit` at the thresholds. Hovering, or the palette action `usage.details`, shows reset times.
  - Window caption buttons.
  - On Windows the strip uses GPUI's window-control areas so Win11 snap layouts work (port `herdr-app/src/window/titlebar.rs`).
  - On Linux, server-side decorations are requested. When the compositor refuses (GNOME), the app draws the same three buttons and an edge-resize band.
- **Left sidebar (default 240 px, `Ctrl+Shift+B` toggles):**
  - **Worktrees** of the active project, with the branch name, an aggregated agent glyph, and `+ new worktree`.
  - Below it, the **terminals** of the selected worktree: index, title (agent harness name or shell), glyph.
  - This replaces both a terminal tab bar and splits.
- **Centre:** one terminal.
  - A one-line header in `muted` above it shows `<agent|shell> · <branch> · <cwd>`. It replaces a status bar.
  - Terminal padding is 6 px.
- **Right agent panel (default 260 px, `Ctrl+Shift+A` focuses it):**
  - Covers **all agents across all environments and projects**, sectioned *Needs you / Working / Done / Idle* (Herdr rank).
  - Each row shows: glyph, harness, worktree, and time since the last state change.
  - Enter jumps to that agent's terminal. Viewing a *Done* agent demotes it to *Idle* (Herdr semantics).
  - Below 1280 px the panel collapses into a `! 2` count badge in the top bar.
- **Command palette** (overlay, 560 px wide, top-centred, `surface` background with a `border_focus` 1 px border):
  ```
  ┌──────────────────────────────────────────────────────┐
  │ > new wor_                                           │
  ├──────────────────────────────────────────────────────┤
  │▌Worktree: New…                         Ctrl+Shift+N  │
  │ Worktree: Remove…                                    │
  │ Jump: zookeepr / feat/ui-stack / 1 claude            │
  └──────────────────────────────────────────────────────┘
  ```
  - It is needed for three reasons: it is the only discoverability surface in a menu-less keyboard-first app, it doubles as the **prompt** for actions that need text (worktree name, branch, project path), and it lists jump targets.
  - Fuzzy matching is a small subsequence scorer, about 100 lines. A dependency is not worth it.
- **Splits: none in v1.** Herdr's layout tree (`layout.rs` 1,298 + `layout_sync.rs` 420 + `pane_size*.rs`) is a large source of complexity. Agents run one per terminal, and switching with `Ctrl+Tab` / `Alt+digit` plus the sidebar covers the workflow. A single two-pane split is an M5 candidate (see open questions).
- **No settings UI, no context menus, no native menus in v1.**
  - Config lives in a file (format and ownership belong to the architecture chunk) and is hot-reloaded.
  - The palette has an "Open config" action.
  - Right-click in the terminal pastes or copies, following the Windows Terminal convention, with a setting.

### 7. Keyboard model
- **Action registry:** `struct ActionDef { id: &'static str, title: &'static str, keys: &'static [&'static str], ctx: Ctx /* Global | Terminal | Palette | List */ }`. The same `id` strings are used by the CLI/socket (AgentsControl chunk), so "create worktree" is a single code path for user, palette and agent.
- **Default bindings:**

| Action | Keys |
|---|---|
| `palette.open` | `Ctrl+Shift+P` |
| `terminal.new` | `Ctrl+Shift+T` |
| `terminal.close` | `Ctrl+Shift+W` |
| `terminal.next` / `terminal.prev` | `Ctrl+Tab` / `Ctrl+Shift+Tab` |
| `project.select_n` | `Alt+1…9` |
| `project.next` / `project.prev` | `Ctrl+Shift+]` / `Ctrl+Shift+[` |
| `env.next` | `Ctrl+Shift+E` |
| `worktree.create` | `Ctrl+Shift+N` |
| `agent.next_blocked` | `Ctrl+Shift+J` (jump to the most urgent agent) |
| `panel.agents` | `Ctrl+Shift+A` |
| `sidebar.toggle` | `Ctrl+Shift+B` |
| `edit.copy` / `edit.paste` | `Ctrl+Shift+C` / `Ctrl+Shift+V` |
| `zoom.in` / `zoom.out` / `zoom.reset` | `Ctrl+=` / `Ctrl+-` / `Ctrl+0` |

- **Dispatch order:** palette (when open) → global bindings → focused list → terminal.
- The terminal receives every unbound key through libghostty's key encoder, including kitty keyboard protocol and `Ctrl+Shift` chords that aren't bound.
- Avoid GPUI's `KeyBinding::load` keyboard-mapper pitfall on Windows (Herdr G11): match `Keystroke` ourselves in one `on_key_down` handler at the root.
- **Attention when an agent becomes blocked:**
  - The window title becomes `(N) zookeepr`.
  - The taskbar flashes or the urgency hint is set, if GPUI exposes it; otherwise `FlashWindowEx` via `windows-sys` and the X11 `_NET_WM_STATE_DEMANDS_ATTENTION` / xdg-activation [INFERENCE: check the GPUI 0.3 API].
  - No sound by default.

### 8. Module sketch (UI crate)
```
src/ui/
  mod.rs            AppView (root): layout composition, key dispatch, focus routing
  theme.rs          Tokens + TermPalette consts; config overrides
  fonts.rs          include_bytes!, register, family/fallback constants, ttf-parser metrics + PUA lookup
  titlebar.rs       env group, project tabs, usage meters, caption buttons (port of herdr titlebar.rs)
  sidebar.rs        worktree list + terminal list (uniform_list for long lists)
  agents_panel.rs   urgency-sorted agent list
  palette.rs        overlay: actions/jump/prompt modes, fuzzy scorer
  text_input.rs     single-line input with IME (EntityInputHandler), ~400 lines (gpui `input` example as base, Apache-2.0)
  terminal_view.rs  focus, keys→encoder, mouse→encoder, selection, scroll, IME preedit, cached view
  grid_paint.rs     RowOp, keep_rows, paint_grid (Herdr port)
  sprites.rs        Herdr port
  actions.rs        ActionDef registry + default keymap + config keymap merge
```
UI-only persisted state (persisted by the persistence owner):
`{ active_env, active_project_per_env, active_worktree_per_project, active_terminal_per_worktree, sidebar_w, agents_w, sidebar_visible, agents_visible, zoom, window_bounds }`.

### 9. Performance budgets (verified in the M0 spike and again in M5)
| Metric | Budget |
|---|---|
| Idle CPU, window unfocused, 4 terminals quiet | ~0%: no periodic frames (measure with `perf stat` / Windows Performance Monitor over 60 s) |
| First frame after launch | < 300 ms (window shows `#000` from the first frame; no white flash) |
| RSS, 4 terminals with 10k-line scrollback | < 150 MB (UI share < 100 MB) |
| `cat` of a 50 MB file at 200×60 | No input lag above 1 frame; UI stays responsive |
| Keypress to photon | 1 frame at 60 Hz on iGPU |
| Release binary (stripped) | < 20 MB including fonts and libghostty-vt |

### 10. Developing and testing the UI from WSL
- **Linux build in WSLg:**
  - `cargo run` inside WSL opens a window through WSLg. GPUI picks Wayland when `WAYLAND_DISPLAY` is set; run with `WAYLAND_DISPLAY= cargo run` to test the XWayland/X11 path.
  - WSLg quirks: no primary selection (Herdr L8), coarse fractional scaling, RDP-RAIL window frames.
  - GPU: GL via Mesa d3d12 (`GALLIUM_DRIVER=d3d12`). Vulkan via Mesa "dzn" is non-conformant and crashes on some NVIDIA setups (microsoft/wslg#1492). If rendering breaks, force GL by hiding the Vulkan drivers: `VK_LOADER_DRIVERS_DISABLE='*' cargo run`.
  - **Weak-hardware simulation:** `LIBGL_ALWAYS_SOFTWARE=1 VK_LOADER_DRIVERS_DISABLE='*'` gives llvmpipe GL; with Vulkan allowed you get lavapipe. Both must render (the ecosystem study saw a gpui 0.2 black window on lavapipe/X11, though that was before the wgpu backend).
  - On the Linux build the environment group shows `LOCAL` only. WSL/Windows environment switching is exercised only on the Windows build.
- **Windows build (the real target):**
  1. *Recommended:* install rustup + MSVC Build Tools + the Windows SDK (which provides `fxc.exe`) on Windows. Keep a Windows-side clone (e.g. `C:\dev\zookeepr`, synced via `git push/pull` from WSL to a local remote). Build and run from WSL with interop: `cmd.exe /c "cd /d C:\dev\zookeepr && cargo run"`, wrapped in a `just win` recipe. Never build on `\\wsl$\…` or `/mnt/c` with Linux cargo: 9P is slow and file watching is broken.
  2. `cargo xwin check --target x86_64-pc-windows-msvc` from WSL is useful for fast type-checking. GPUI's Windows shader build is host-gated (gpui-component#3902). Release builds need `fxc.exe`, and debug cross-builds compile HLSL at runtime from the build host's source path, so they don't run on Windows. Do not plan on shipping cross-compiled builds unless upstream adopts gpui-fast's fix (target-based gating plus `GPUI_FXC_PATH`).
  3. CI: a GitHub Actions matrix with `windows-latest` (MSVC) and `ubuntu-22.04`. Release artifacts are built there.
  - **WARP testing:** run the Windows build in a Hyper-V VM without GPU-PV. DXGI then offers only the "Microsoft Basic Render Driver", which exercises the software-rendering path.

---

## Interfaces to other chunks

**Needs from terminal core:**
- A `Vt` frame API in the shape of Herdr's `vt::Frame`: `rows: Vec<Rc<Row>>` with **pointer-stable unchanged rows** (or per-row dirty flags/generations from libghostty-vt's render state), `cursor {x, y, shape, visible}`, `default_bg/fg`, `alt_screen`, `palette`, selection spans and scrollback viewport info.
- **A compact cell representation.** Herdr stores `text: String` per cell, which is about 12k heap strings per full frame. Prefer `char` plus an optional grapheme-table index, `fg/bg: Rgb`, and `flags: u16` (bold, italic, faint, underline style, strike, inverse, wide, spacer).
- Encoders for keys (kitty protocol), mouse and focus; a paste encoder (bracketed paste); `resize(cols, rows, cell_w_px, cell_h_px)`.
- A wake signal (channel) and the 6 ms drain contract; a minimum-contrast option.
- The scrollback memory cap, which feeds into the RSS budget.

**Needs from projects/worktrees (ProjectsWorktrees):**
- The model tree `Environment { id, kind: Windows|Wsl{distro}|Local, label } → Project { id, name, root } → Worktree { id, branch, path, is_main } → Terminal { id, title, harness: Option<Harness> }`.
- Change notifications as GPUI entity updates.
- Operations for the palette and prompts: `create_worktree(project, name, base)`, `remove_worktree`, `open_project(env, path)`.
- The ordering of environments and projects.

**Needs from agents/control (AgentsControl):**
- Per-terminal `AgentState { harness: Claude|Codex|Omp|Pi, status: Working|Blocked|Done|Idle, since: Instant, seen: bool }` and an aggregate per worktree/project (most urgent wins).
- **Provides to them:** the action registry IDs and UI-level commands (`ui.focus_terminal`, `ui.select_project`, …), so CLI and UI share one code path.

**Needs from usage (UsageTracking):**
- `UsageSnapshot { provider: Claude|Codex|Copilot, windows: Vec<{label: "5h"|"7d"|"month", used_pct: f32, resets_at}>, stale: bool, error: Option<String> }`, pushed when it changes.
- The UI only formats it (`cc 5h 42%`) and colours it by threshold.

**Provides to architecture (Main):**
- The GPUI app bootstrap (`gpui_platform::application()`), font registration, theme tokens, the window and the UI-only persisted state struct.
- Crate choice and exact pins, the patch-ledger policy, and the CI build matrix requirements: Windows host builds and `fxc` availability.

---

## Risks & unknowns

1. **GPUI idle cost and cold start.**
   - A third-party audit of gpui 0.3.0 reports ~743 ms CPU per idle minute and ~231 ms to first frame (https://www.solosoft.dev/post/gpui-standalone-release-audit). Longbridge's `gpui-fast` fork claims −88% idle CPU.
   - Unknown per platform. **Mitigation:** the M0 gate measurements. If needed, carry a small idle-parking patch or switch to gpui-fast via `[patch]`. As a last resort, switch to the winit+wgpu fallback.
2. **Linux/WSLg GPU path.**
   - Herdr's README says Linux needs Vulkan, while the wgpu context also lists GL. The fallback path is unverified for GPUI on real potato GPUs (Sandy Bridge-class iGPUs have no Vulkan).
   - WSLg's dzn Vulkan is flaky.
   - **Mitigation:** test `VK_LOADER_DRIVERS_DISABLE='*'` and llvmpipe in M0. `ZED_DEVICE_ID` exists for adapter override.
3. **Young official repo and API churn.**
   - gpui 0.3.0 is days old, its release notes have no 0.3.0 section yet, and there are breaking crate renames in "Unreleased".
   - Herdr's code targets `gpui-pre` 0.3.14, so expect a port of medium size.
   - **Mitigation:** exact pins, deliberate quarterly upgrades, a vendor ledger, and keeping UI code thin over plain data.
4. **Dead keys and IME.** Herdr needed patches on both Windows and Linux (Win1, L3, L6). European layouts are likely relevant for this user. Test in M1; vendoring `gpui_platform_windows` and/or `_linux` may be needed.
5. **Windows release builds require a Windows host** (`fxc.exe`). Dev-loop friction from WSL is mitigated by the interop recipe and CI.
6. **Text rendering on OLED.** The DirectWrite AA mode (grayscale vs ClearType) and the gamma for light-on-black text in GPUI are unverified, and Zed on Windows has had "blurry/thin text" complaints [INFERENCE]. Fallback glyph alignment differs between DirectWrite and cosmic-text; mitigated by explicit icon spans in chrome.
7. **Build times on weak dev hardware:** 391 crates and about 1 minute clean on an M4 Pro. Mitigate with `[profile.dev.package."*"] opt-level = 2` as Herdr does, `sccache`, and the `mold`/`lld` linkers.
8. **WARP / llvmpipe frame cost for full-screen redraws** and path-heavy sprites (powerline-heavy prompts). Measure; optimise with the sprite atlas in M5 if needed.

---

## Open questions for the user

1. **Splits in v1?** Recommended default: **no**. One terminal at a time, with fast switching (sidebar, `Ctrl+Tab`, `Alt+digit`). Possibly a single two-pane split in M5.
2. **Environment and project tabs in one row or two?** Default: **one row** in the titlebar, as `WIN WSL·Ubuntu │ project tabs`. This saves 28 px of terminal height. Two rows is the alternative if you want the environments more prominent.
3. **Terminal font packaging:** bundled JetBrains Mono plus the Symbols Nerd Font Mono fallback (~3.1 MB, looks identical), or the literal patched "JetBrainsMono Nerd Font Mono" files (~7 MB)? Default: **the former**.
4. **"Done" colour:** blue (colour-blind-safe, Herdr's choice) or green? Default: **blue `#76a8ff`**.
5. **Agent panel:** a right panel visible by default at ≥ 1280 px, or folded into the left sidebar? Default: **right panel, collapsible.**
6. **Custom titlebar** (tabs inside the window caption, Windows snap layouts preserved) or native OS titlebar plus a separate tab row? Default: **custom on Windows; native/SSD on Linux where available.**
7. **Cursor blink and ligatures:** default **both off** (zero idle wakeups, simpler shaping). Each can be turned on in config.

---

## Work items

- [ ] Spike: minimal GPUI 0.3 window (`#000`, Geist text, a static 200×60 grid of JetBrains Mono text runs). Measure idle CPU, first frame, RSS and full-redraw fps on Windows native, Windows WARP (Hyper-V), WSLg (Wayland and X11), and llvmpipe. Write up go/no-go against the budgets **(M0, M)**
- [ ] Decide the final GPUI crate (official `gpui` vs `gpui-fast`) from the spike numbers; pin exact versions; create `vendor/PATCHES.md` ledger stub **(M0, S)**
- [ ] `fonts.rs`: vendor the 4 font files plus licence texts; `include_bytes!` and `add_fonts`; `ttf-parser` metrics and PUA glyph lookup helpers; family/fallback constants **(M0, S)**
- [ ] `theme.rs`: chrome tokens and the `zookeepr-oled` terminal palette as consts, with config overrides (hex parse) **(M0, S)**
- [ ] Window bootstrap with a black first frame (no white flash on Windows or Linux); persisted window bounds **(M0, S)**
- [ ] Root `AppView` layout skeleton: top bar, left sidebar, centre, right panel; resizable sidebars with persisted widths; collapse rules below 1280 px **(M0, M)**
- [ ] Port `sprites.rs` from Herdr (Apache-2.0 header and attribution, mark it modified) **(M1, S)**
- [ ] `grid_paint.rs`: port `RowOp`, `row_ops`, `keep_rows` and `paint_grid` without bidi, links, images or search; device-pixel snapping; cursor styles; scroll indicator **(M1, L)**
- [ ] Cell metrics from bundled font bytes (ascent, descent, advance, underline); line-height multiplier; zoom **(M1, M)**
- [ ] Nerd Font icon fitting (1 or 2 cells) via the bundled symbols font **(M1, S)**
- [ ] `terminal_view.rs`: focus, key → libghostty encoder, mouse/scroll → encoder, selection plus copy/paste (bracketed), IME preedit via `EntityInputHandler`, cached view, visible-only painting, 6 ms drain pacing **(M1, L)**
- [ ] Dead-key and IME test matrix (US-Intl, DE, a CJK IME) on Windows, X11 and Wayland/WSLg; vendor-patch only if broken (reference Herdr Win1/L3/L6) **(M1, M)**
- [ ] Titlebar: Windows caption strip with snap-layout control areas; Linux SSD request with a CSD fallback (buttons plus edge resize); port of Herdr `titlebar.rs` **(M2, M)**
- [ ] Environment group and project tabs (aggregated status glyph, `+` → palette open-project) **(M2, M)**
- [ ] Sidebar: worktree list and terminal list with keyboard navigation, `▌` selection marker and status glyphs **(M2, M)**
- [ ] `text_input.rs`: single-line input with IME, selection and clipboard (based on the gpui `input` example) **(M2, M)**
- [ ] `palette.rs`: action, jump and prompt modes; fuzzy scorer; wire `worktree.create` / `project.open` prompts **(M2, M)**
- [ ] `actions.rs`: action registry with IDs shared with the CLI/socket; default keymap; config keymap merge; root key dispatcher (no `KeyBinding::load` mapper) **(M2, M)**
- [ ] Agents panel: urgency sections, time-since labels, jump-on-enter, done → idle on view, `agent.next_blocked` **(M3, M)**
- [ ] Attention: title badge `(N)`, taskbar flash / urgency hint on blocked **(M3, S)**
- [ ] Usage meters in the top bar with thresholds and a details popover/palette entry **(M4, S)**
- [ ] OLED/AA verification on Windows: grayscale AA, gamma for light-on-black; patch the DirectWrite mode if needed **(M5, M)**
- [ ] Performance pass: WARP/llvmpipe full-redraw profiling; optional sprite atlas via `tiny-skia`; confirm the budgets table **(M5, M)**
- [ ] Optional: a single two-pane split, ligatures toggle, cursor blink toggle (only if requested) **(M5, M)**
- [ ] Packaging notes: `THIRD-PARTY-NOTICES` (GPUI, Herdr-derived files, fonts, Nerd Fonts icon sets); Linux `dlopen` of libxkbcommon-x11 (Herdr L7) if needed for Wayland-only distros **(M5, S)**
- [ ] Dev tooling: `just win` (interop build on the Windows-side clone), `just wslg-soft` (llvmpipe run), and a CI matrix with `windows-latest` and `ubuntu-22.04` **(M0, S)**
