# zookeepr — Decision record

Status: **planning**, 2026-12-13. This file is authoritative. If a research doc in `docs/research/` disagrees with it, this file wins.
`ROADMAP.md` lists the work and follows these decisions. `PLAN.md` is the first design and is no longer kept up.
Tags: **[user]** means the user decided it explicitly. **[default]** means a recommended default the user can still override.

## Product

| # | Decision |
|---|---|
| D1 | zookeepr is a local, terminal-first multiplexer for coding agents, inspired by Herdr (Rust/GPUI/libghostty) with selected Orca features (worktrees, usage). **[user]** |
| D2 | Non-goals for v1: chat view, ACP, remoting (mobile, cloud, bots; Linux servers over SSH come in alpha 6, user 2026-12-24, "Linux servers over SSH"), MCP server, split panes, mods or plugins, an in-app diff/review UI, $-cost estimates, automatic worktree cleanup. **[user]** |
| D3 | Platforms: Windows 10 22H2 / 11 x64 with WSL2, and Linux x86_64 with glibc ≥ 2.35 on X11 and Wayland. macOS is untested; don't design it out. arm64 comes later. **[user]**/**[default]** |
| D4 | Harnesses: Claude Code, Codex, OhMyPi (`omp`), Pi (`pi`), plus a plain shell. **[user]** |
| D5 | Priorities, in order: correctness, then minimal/maintainable, then performance on weak hardware. "Runs on any potato." **[user]** |

## Process model and topology

| # | Decision |
|---|---|
| D6 | **Terminals survive closing the app.** Each environment runs a persistent **core daemon** (`zookeepr core serve`). The GUI (`zookeepr-app`) is only a client. **[user]** |
| D7 | Environments are `native` (the Windows host or the Linux host), `wsl:<distro>`, and since 2026-12-24 `ssh:<key>` (a Linux server, "Linux servers over SSH"), one daemon each. A WSL daemon runs **inside its distro** as a static-musl Linux binary. The app reaches it through `wsl.exe -d <distro> --exec <deployed>/zookeepr core connect`, a stdio⇄socket pump. A hidden, detached `zookeepr core keepalive` process per distro keeps the distro running exactly as long as its daemon. **The keepalive is the daemon's job, not the app's.** A WSL daemon started headless (by the CLI, with no app) launches its own Windows-side keeper through WSL interop (`wsl.exe -d <distro> --exec … core keepalive`, detached on the Windows side) before it reports a terminal as durable. If interop is unavailable, results carry `persistence: "degraded"` and the UI shows it. **[user, 2026-12-14, S5]** The keeper is launched through the distro init's interop server (`WSL_INTEROP=/run/WSL/1_interop`), never the daemon's inherited session `WSL_INTEROP`: a session socket is served by that session's `wsl.exe`, so the keeper would join the app's kill job and could not be relaunched once the session ends. `WSL_INTEROP` unset in the daemon's environment means interop is off (`degraded` at once); otherwise persistence is `degraded` until the keeper connects. See `docs/spikes/d-wsl.md` (P1, P2). |
| D8 | The daemon owns: PTYs, the **authoritative libghostty-vt screen** for every terminal (it answers DA/DSR/OSC queries even with no GUI attached), the workspace model for its environment (projects, worktrees, terminal tabs), agent status, and usage readings for its environment. The app attaches only to terminals it shows (the visible tab plus an LRU of 2). On attach the daemon sends a VT repaint, then live bytes, and the app re-parses them for rendering. |
| D9 | The app owns: the environment list and order, the selection, window geometry and UI prefs (`ui.json`), fonts, rendering, and `config.toml`. It also keeps a cached last snapshot per environment (`envs/native.json`, `envs/wsl-<hash8 of registration GUID, else of name>.json`, `envs/ssh-<key>.json`; the logical id and its last-known name are stored inside the file, because `:` is not a valid Windows filename character), which it uses to draw stopped environments, the cross-environment AGENTS list, and the D42 boot rule. It pushes daemon-relevant settings, plus the known environment list, to each daemon on connect. Only one `zookeepr-app` instance runs at a time (`app.lock`). A second launch asks the running app, through the native core, to focus its window, then exits. |
| D10 | Daemon lifecycle: any client autostarts the daemon detached (guarded by `spawn.lock`, then `core.lock`). It exits after **60 s with no live terminals and no clients**. Connections that identify as `keepalive` or `reporter` in the handshake don't count as clients; the roles exist for lifecycle accounting, not security. On Windows, terminal children run in a kill-on-close Job Object, so they never outlive their PTY holder (the daemon before 2026-12-19) as orphans. The app's own bridge job is `KILL_ON_JOB_CLOSE | BREAKAWAY_OK`. The daemon is always spawned detached with explicit breakaway, and its job membership is checked after launch. Falling back into the app's kill job is never accepted. On Linux, a `systemd-run --user` transient service gets an explicit, allowlisted bootstrap env (instance paths, env id) via `--setenv` and an instance-namespaced unit name (not from an SSH login without linger, whose end would end it: 2026-12-24 "Linux servers over SSH"). It keeps systemd's default cgroup cleanup; no `KillMode=process`. Crash-loop markers and lifecycle changes that affect resume eligibility are committed **synchronously, before any recovery spawn**; only cosmetic metadata is debounced. Terminals run in a PTY holder that outlives a core crash or upgrade (amended 2026-12-19, "PTY holder now"; was: no holder processes, no live handover); a terminal lost with its holder or a reboot is **auto-resumed**. **[user: auto-resume]** **[user, 2026-12-14, S5]** An outer launcher job that denies breakaway does not make the spawn fail: the daemon leaves the app's job and lands in the outer job. That is accepted; a daemon whose own job has `KILL_ON_JOB_CLOSE` reports `persistence: "degraded"` with the warning "terminals won't survive closing <launcher>". The app's own kill job is still never accepted (`breakaway_denied`), and neither is a launcher whose own job refuses breakaway. See `docs/spikes/d-wsl.md` (P4). |
| D11 | Upgrades (terminals keep running across a restart since 2026-12-19, see "PTY holder now"): the daemon runs from a versioned copy (`…/zookeepr/core/<ver>-<hash8>/`). The app requires an **exact protocol match** (no N−1 support in v1; scope review). On a mismatch it offers "Restart core" (not for a newer core on a server, 2026-12-24). An outdated core with 0 live terminals restarts silently, through an atomic daemon-side `restart_if_idle`. That call stops admitting new work first, then returns `busy` if any terminal, pending recovery, pending launch or mutation exists. With live terminals the app shows "Restart core (N terminals keep running)" (amended 2026-12-19, "PTY holder now"; was "…; agents resume") and never restarts silently. `hello`, `core status` and `core stop/restart` use a small **stable management envelope** that every protocol version accepts, so a client of any version can still stop or restart a mismatched core. |
| D12 | **Runs in the background, like Spotify.** **[user]** Closing the window hides `zookeepr-app` to the **system tray** (Windows notification area; Linux StatusNotifierItem). The window and its GPU resources are destroyed, and the process stays as a small tray client that keeps receiving daemon events. Whatever ends or closes the UI leaves the cores and their terminals running, except the one `Quit zookeepr` (also a palette action): see "One Quit, which stops and comes back" (2026-12-26). What else the tray menu tells is "The tray menu tells what is going on" (2026-12-22). The app can **start at login in the background** (tray only, off unless `app.start_at_login` is turned on, see "Not started at login" (2026-12-29); a Windows `HKCU\…\Run` entry or Linux `~/.config/autostart/zookeepr.desktop`). After a reboot this resumes agents without opening the window (D41/D42). If no tray host exists (a bare Linux WM), closing the window quits the app as before, and the cores keep running. Closing a tab kills that terminal, after a confirmation if its agent is working or blocked. |

## Binaries, crates, toolchain

| # | Decision |
|---|---|
| D13 | Two binaries. **`zookeepr`** is the CLI plus the `core serve\|connect\|keepalive\|stop\|restart\|status` modes. On Linux it is static musl with libghostty-vt linked statically; on Windows it links libghostty-vt as decided in D16. **`zookeepr-app`** is the GUI and uses the Windows GUI subsystem. The CLI name is `zookeepr` (not `zk`). **[user]** |
| D14 | Cargo workspace with five crates: `ghostty-vt-sys` (FFI, committed bindings), `zookeepr-vt` (safe wrapper, the only FFI user), `zookeepr-proto` (frame codec plus message types; no I/O deps), `zookeepr` (bin: CLI + daemon; modules `pty`, `env`, `git`, `worktree`, `agent`, `usage`, `store`, `ipc`), `zookeepr-app` (bin: GUI; gpui-free view-model code in `src/vm/`, rendering in `src/ui/`). There is also a sixth, **test-only** crate, `zookeepr-testkit` (D18b), used as a dev-dependency only and never linked into a release binary. The app never depends on the `zookeepr` crate. **The app reaches every environment, the native one included, by spawning `zookeepr core connect` (a stdio frame pump; `wsl.exe -d <distro> --exec …` for WSL, the system's `ssh` for a server).** So endpoint resolution, autostart and the versioned-copy launcher exist only in the `zookeepr` crate, and the app has no socket code. |
| D15 | Threads and channels, **no tokio**. Each PTY gets a blocking reader thread that feeds that terminal's VT under a short per-terminal lock. The daemon has a small worker pool for git and HTTP. The app's UI thread owns the model and pulls dirty-row snapshots on coalesced wakeups. No work happens when idle. |
| D16 | Toolchain: Rust **1.100.1** pinned in `rust-toolchain.toml`, edition 2024; libghostty-vt **1.1.0**; Zig **0.17.1** (pinned exactly; confirmed by S1). Linux builds libghostty-vt from source with `-Dcpu=baseline` (glibc for the app, musl for `zookeepr`). On Windows, libghostty-vt is the **official prebuilt `ghostty-vt.dll` plus its import lib** (`ghostty-vt-1.1.0-x86_64-windows-gnu.zip`), linked by MSVC with `+crt-static`, and the DLL ships beside both exes (S2 passed with this mode, so no Zig-built MSVC static lib and no Zig on Windows; MSVC can't link the GNU static lib). No VC++ redistributable is needed: the exes link the CRT statically and the DLL imports only OS DLLs (UCRT API sets). See `docs/spikes/a-ghostty.md#s2-windows`. |
| D17 | Windows builds use the **native MSVC toolchain** on the Windows side, driven from WSL through interop, plus GitHub Actions. `cargo-xwin` is for `cargo check` only. **[user: most standard/compatible]** **[user, 2026-12-14]: Visual Studio 2026 everywhere**: the local toolchain is VS 2026 Build Tools 18.x (MSVC 14.5x, Windows 11 SDK 26100), and CI uses `windows-2025`, which carries VS 18 / MSVC 14.52 (runner-images#15373). Preflight finds the install with `vswhere`. |
| D18 | CI: GitHub Actions on `ubuntu-24.04` runners (ubuntu-22.04 hosted runners retire 2027-04-17), building the glibc app inside a pinned Ubuntu 22.04 container so the glibc 2.35 baseline holds, plus a clean 22.04 smoke test; and `windows-2025` (Visual Studio 2026, MSVC 14.52; **[user, 2026-12-14]** VS 2026 everywhere, see D17; it replaced `windows-2022`). Steps: fmt, clippy `-D warnings`, tests, `cargo-deny`, notices check. Release profile: `lto = "fat"`, `codegen-units = 1`, `strip = true`. |
| D18a | **Mutation testing** checks that the tests are good, not just green. **[user]** It uses `cargo-mutants` **27.1.0** with `cargo-nextest` **0.9.154** (M0.B10 pins; `just deps-check` before every release, [below](#dependencies-before-every-release-user-2026-12-25)). **Scope:** `zookeepr-proto`, the pure logic modules of `zookeepr` (state machines, classification, retry/backoff, status and completion generations, git porcelain parsing, path and socket resolution, usage scheduling, CLI envelope and error mapping) and the app's gpui-free logic modules (the view models `src/vm/*.rs`, including `vm/attention.rs`, the reconnect backoff `vm/reconnect.rs` and the mirror LRU policy `vm/mirror_lru.rs`). `mutants.toml` excludes FFI (`ghostty-vt-sys`, the `zookeepr-vt` glue), platform syscalls, GPUI rendering code (covered by the UI pixel tests) and generated bindings. **Gates** (since 2026-12-25, "Development speed"): a PR that is ready for review runs `cargo mutants --in-diff` on Linux over the modules of `ci/mutants-critical.txt`, and any *missed* mutant in their changed code fails it (a *timeout* counts as caught). A weekly run on `main` (sharded) keeps the caught ratio for in-scope code at or above 90 %, published as a report; a release uses the last good one. Since 2026-12-27 it tests every mutant of those modules, of terminals, connections and updates, and a third of the others, the next third each week (["A shorter mutation run"](#a-shorter-mutation-run-user-and-agent-2026-12-27)). Survivors may be silenced only with `#[mutants::skip]` plus a one-line reason comment, and every skip is listed in the report. **Self-validation:** whoever changes a module of that list runs `just mutants-diff` and treats a missed mutant like a failing test. The fix is a new or stronger test, never weaker code or a skip without a reason. |
| D18b | **End-to-end and complex integration tests** are a first-class suite. **[user]** **Integration tests** check one subsystem against real dependencies: real git repos, real PTYs, a real daemon process, real sockets and the filesystem under an isolated `ZOOKEEPR_HOME`, with fake harnesses (scripted programs that emit OSC 7501 and session ids) instead of real agents. **E2E tests** drive whole user journeys across process boundaries: `zookeepr-app` (headless test window), the per-environment daemons, `core connect` bridges, and the `zookeepr` CLI as called from inside a managed terminal. They cover daemon crash or restart with auto-resume, app close and reopen with live terminals, upgrades, and on Windows the native + WSL topology. A journey catalogue (`docs/testing/E2E.md`) maps every journey to its acceptance criteria. They run per PR on Linux (fast tier) and Windows, and nightly in full, including the WSL journeys on GitHub's Windows runner under WSL1, with the WSL2-only steps run locally before each release (2026-12-17). Flaky tests are quarantined with an issue link, never retried silently. |
| D19 | License **Apache-2.0**, so Herdr code can be copied with attribution. `THIRD-PARTY-NOTICES` is generated by `cargo-about`, plus a `licenses/` folder for the fonts, libghostty-vt and ConPTY. **[user]** |

## Terminal

| # | Decision |
|---|---|
| D20 | PTY layer is our own small module, not `portable-pty`. Linux uses `rustix` (openpt/grantpt/unlockpt, setsid + TIOCSCTTY). Windows calls ConPTY directly through `windows-sys`. We **bundle and hash-pin Microsoft's redistributable ConPTY** (`conpty.dll` + `OpenConsole.exe`). The version is **`Microsoft.Windows.Console.ConPTY` 1.25.261221001** (since 2026-12-23, [below](#agent-decision-2026-12-23-conpty-125); before it 1.24.260710001, Herdr's tested pin, confirmed by S4): OSC 7/133/7501/9 and the DA1, DSR, CPR and `OSC 7501;?` replies pass both ways with pwsh 7. Inbox ConPTY fails the probe round trip (conhost answers DA1/DSR/CPR itself and drops the `OSC 7501;?` reply), so falling back to it shows "status degraded". See `docs/spikes/c-conpty.md`. |
| D21 | Shell integration is on by default (one global switch, `[shell_integration] enabled`): OSC 7 (cwd) and OSC 133 (prompt/command) for bash, zsh, fish and pwsh, plus a prompt for cmd that says the cwd and marks itself; cmd has nothing to say when a command starts, or its code. Existing prompt hooks are preserved. |
| D22 | Terminal env: `TERM=xterm-256color`, `COLORTERM=truecolor`, `TERM_PROGRAM=zookeepr`, `TERM_PROGRAM_VERSION`, plus `ZOOKEEPR_TERMINAL_ID`, `ZOOKEEPR_ENV`, `ZOOKEEPR_SOCKET`, `ZOOKEEPR_BIN_DIR` (prepended to PATH), and the three `PI_*` variables of "Pictures in the terminals" (2026-12-25). No worktree path variables; `zookeepr worktree current` answers that. Stale `TERM_PROGRAM*`, `TMUX*`, `WT_SESSION`, `WT_PROFILE_ID`, `VTE_VERSION`, `KITTY_*` and `GHOSTTY_*` are stripped. |
| D23 | Defaults for weak machines: scrollback 10,000 lines / 8 MiB per terminal (in the daemon), kitty graphics off (amended 2026-12-25: on, see "Pictures in the terminals"), no cursor blink, no ligatures, 64 KiB read buffer. A viewer that falls more than 4 MiB of live output behind gets a fresh repaint, not the backlog. Scrollback stays **in memory only**; screens are never written to disk. **[default]** |
| D24 | Default Windows shell: pwsh 7 if installed, else Windows PowerShell. Default WSL/Linux shell: the user's login shell. **[default]** |

## UI

| # | Decision |
|---|---|
| D25 | UI framework: **GPUI**, the official `gpui`/`gpui_platform` pinned exactly, with no vendored patches until a bug forces one (then record it in `PATCHES.md`; see D25a). This depends on the **M0 gate**: idle with no app-owned wakeups; first frame < 300 ms; RSS targets measured; it renders on WSLg, Linux llvmpipe and Windows without a GPU driver (WARP). If the gate fails, fall back to winit + wgpu + glyphon/cosmic-text/swash with hand-written chrome. |
| D25a | **GPUI gate outcome (M0.S3, Linux/WSLg half: PASS with fallback, user signed off 2026-12-14).** **[user]** (1) **Pins:** `gpui =0.3.0` and `gpui_platform =0.3.0` with explicit `x11` and `wayland` features (the published crate enables neither Linux backend by default). (2) **Three backend fixes**, two of them vendored crate patches under `vendor/` (`[patch.crates-io]`, logged in `PATCHES.md`): `blocking` 1.7.0 (idle pool threads never exit; upstream smol-rs/blocking#84, merged, unreleased) and `gpui_platform_linux` 0.3.0 (demand-driven X11 refresh loop, 69 code lines, same design as upstream zed#67766); the third is the re-exec in (3). Each patch is dropped once an upstream release contains the fix. (3) **Dozen:** the app re-execs itself once, on WSL only, with `VK_LOADER_DRIVERS_DISABLE='*dzn*'` (≈ 2 ms, no `unsafe`). (4) **Memory metric:** private memory, as in Herdr's FPS HUD: Linux `RssAnon` (`/proc/self/status`), Windows `PrivateUsage`, macOS `ri_phys_footprint`, never total RSS, which counts shared-library code the app cannot release. Budgets: ≤ 120 MB with a window, ≤ 40 MB tray-only after settling. (5) **No `malloc_trim`.** The llvmpipe-GL tray-only case (41.7 MiB `RssAnon`) is an accepted exception for the software-rendering P2 profile; default and hardware paths keep 40 MB. **(2026-12-15, orchestrator; S3 Windows)** (6) **Windows patches:** vendored `gpui_platform_windows` 0.3.0 (`PATCHES.md`): demand-driven vsync thread (idle wakeups 776/s → 0 on the app's threads once settled); the GPU device is created on a thread at a windowed start, and the first window is shown black (class brush) before the device is ready; fallback fonts resolve in the app's registered fonts. Tray-only runs GPUI headless, so it holds no D3D device (10.8 MB from `--background`). The adapter stays upstream's (primary output): the minimum-power iGPU was measured and reverted, because cross-adapter presents made it worse. (7) **Idle-wakeup gate counts the app's own threads.** GPU driver threads, identified by the start-address module (`nvwgf2umx.dll`, `d3d10warp.dll` …), are a separate ungated `docs/perf.md` row; the NVIDIA one wakes 66–77/s while a device exists. The app's own threads measure max 0.10/s (NVIDIA) and 0.00/s (WARP). (8) **Measured hardware exception, for user review:** the first content frame on the dev box's RTX 5080 is p95 356 ms against 300 ms. `D3D11CreateDevice` alone takes 200–250 ms there. The window is visible and black at p95 189 ms, and WARP's content frame passes at 273 ms. The gate is unchanged and that row stays FAIL until the user accepts or rejects the exception. The Windows IME and dead-key rows are still open. |
| D26 | Layout **C · Rail** (`docs/mockups/layout-c3.html`), chosen by the user from four mockups. **[user]** From left to right: a 44 px **environment rail** (one icon button per environment with an attention badge; stopped environments dimmed; at the bottom, settings and the usage icons; on top, the search while the panel is hidden, user 2026-12-22), then a **resizable panel** (default 220 px, dragged by its edge, width persisted in `ui.json`) **[user]** for the selected environment, then the work column. The panel holds the search row, the Attention block, the PROJECTS tree and a compact AGENTS list. The work column is a **boxed tab strip** (option 02; on Windows it doubles as the titlebar) over **one terminal**. No splits, no right panel. The panel collapses; the rail stays. Mockup v2 reflects the user's second-round feedback. |
| D27 | Theme: OLED, true `#000` everywhere, 1 px hairlines. Colour only marks state, always paired with a codicon glyph (set 01). **[user]** The status colours use the **"Signal" palette** **[user]**: working `#55c7ff`, blocked `#ffc044`, done `#65de9a`, idle `#a4a4a4`, error `#ff727c`, resuming `#c89aff`. Each is ≥ 7.9:1 on black, and every state is also distinguishable by its glyph. The idle glyph is the **thin circle** (U+EBB5). Worktrees with no agent show **no status glyph**. **[user]** **Working is animated** **[user]**: a **smoothly spinning arc** (codicon `loading`, one turn per second; amended 2026-12-17 **[user]**, was 8 positions per second). It turns only while visible, so a hidden or minimized window costs nothing. It respects the OS reduced-motion setting and `ui.reduce_motion`, and it is the only animation (amended 2026-12-17 **[user]**: plus minimal slides, see User decisions 2026-12-17). Otherwise: no gradients, shadows or decorative motion. Modals and the palette **dim the background** (a black scrim). **[user]** No left accent bars on selected rows and no tinted block highlights in inputs or search results. **[user]** Selection and match styles follow `docs/mockups/DESIGN-NOTES.md`. |
| D28a | **Logo.** **[user]** A very minimal black-and-white mark (zebra or zookeeper theme). It must stay legible as a 16 px monochrome tray icon on dark and light taskbars, and it is also used for the app icon, the toast's app icon and the `.desktop` icon. **Chosen** **[user]**: **"On the terminal"** (giraffe, elephant and zebra standing on a terminal window with `>_`) is **the logo itself**: the app icon, `.desktop`/Start-menu icon, installer and README (`docs/mockups/logo/zookeepr-mark.svg`, plus the hand-drawn 16 px version `zookeepr-mark-16.svg`). **"Huddle"** (the three animals as a group portrait) is the **contextual mark**: the tray icon and the toast app icon (`zookeepr-tray.svg`, `zookeepr-tray-16.svg`). On Windows, the toast header icon comes from the AUMID registration. M3 verifies whether a registry AUMID `IconUri` can set Huddle while the Start-menu shortcut keeps "On the terminal". If it can't, Huddle is sent as the toast's `appLogoOverride` image (`icons\zookeepr-toast.png`). On Linux, Huddle is the notification `app_icon`. Other concepts (zebra Herd/Striped head/Zoo sign, Ark) were not chosen. Object marks (key, lantern, birdcage) were rejected: "they don't feel like a zoo". **[user]** The mark must read as zoo **animals**, with zebra the favoured element. The preferred idea **[user]**: the zoo as a metaphor for the app, many agents and projects kept in one place like animals in a zoo. The curated project and group icon set leads with an **animal** section (Nerd Font `md-*` animals), so each project can be "an animal in your zoo". |
| D28 | Fonts, embedded and unmodified: **Geist** for UI and tabs as **static** weight files (Regular 400, Medium 500, SemiBold 600; GPUI 0.3.0 ignores variable-font weights), **JetBrains Mono** regular + italic for the terminal (*amended 2026-12-29* **[user]**: bold and bold italic too), **Symbols Nerd Font Mono** (≥ v3.5.1, which has the claude/openai codicons) as the icon fallback for both (*amended 2026-12-17* **[user]**: chrome icons are SVG assets, and the font is only the fallback for text programs produce; see User decisions 2026-12-17). The user picked this over the patched JetBrainsMono Nerd Font files; it gives the same glyphs at about half the size. Box-drawing, block, braille and powerline glyphs are drawn as sprites (ported from Herdr). The license of the exact Nerd Font file is cleared in M0, before fonts are committed. **[user]** |
| D29 | Keyboard-first. Global chords are limited to `Ctrl+Shift+<key>` and `Ctrl+Tab`/`Ctrl+Shift+Tab` (**positional**, left to right like a browser; no MRU and no second tab-switch scheme); everything else goes to the terminal. **Exception [user, 2026-12-14]:** the zoom chords `Ctrl+=` (and `Ctrl++`), `Ctrl+-` and `Ctrl+0` are app-global like in any app, zoom the terminal font, and can be rebound or unbound (`"none"`) under `[keys]` for programs that need them; `Ctrl+Shift+-` stays the terminal's. **Exception [user, 2026-12-18]:** `Ctrl+V` pastes (`edit.paste`, beside `Ctrl+Shift+V`), like Windows Terminal; see User decisions (2026-12-18). **No `Alt+<digit>` bindings in v1.** **[user]** (Amended 2026-12-29: where one only picks, a small menu opens at the thing; see "A small menu where one only picks".) A command palette (`Ctrl+Shift+P`) is the only menu, prompt and chooser. Its action IDs match CLI verbs. Settings live in `config.toml`, opened with "Open config"; there is no settings UI in v1. Every chord can be rebound under `[keys]`; that is the only fix for harness collisions (e.g. Pi uses `Ctrl+Shift+P`/`O` on Linux). Worktree next/previous on `Ctrl+Shift+]` / `[`. No "jump to most urgent agent" chord. Settings are limited to what the plan needs; there are no theme, harness-icon, font-family, cursor-blink, ligature, kitty-graphics, line-height or fps switches. `config.toml` is opened with "Open config" and reloaded on window focus; "Open logs folder" is a palette action. |
| D30a | **Accessibility, minimal but real.** **[user]** Text contrast meets WCAG AA on `#000`. A visible 1 px focus ring is drawn on every focusable element. Everything is reachable by keyboard. Status is never shown by colour alone. UI and terminal font sizes are adjustable (zoom). Reduced-motion is respected. Controls have accessible names where the UI toolkit exposes them; GPUI's screen-reader support is a known risk, checked in M0 S3. |
| D30b | **Search.** **[user]** One search over all environments (amended 2026-12-22, see its end): open tabs (agents and plain terminals, matched by title, harness, worktree or the agent's status message), projects and worktrees (name, alias, branch). The row on top of the panel, the rail's magnifier while the panel is hidden, and `Ctrl+Shift+O` (`session.goto`; rebindable; Pi collision per D29) open it in the palette. The PROJECTS tree has its own filter (projects, groups, worktrees, by name, alias or branch), opened from the Projects header or with `Ctrl+Shift+S` (`Ctrl+Shift+F` until 2026-12-24, which now finds in the terminal **[user]**). |
| D30 | Attention: window title `(N) zookeepr` (on Windows the custom titlebar shows nothing, but the count still appears in the taskbar and Alt-Tab title), badges, and **notifications on by default** (`notify.show`, who shows them: "One setting for notifications, and our own", 2026-12-30). There is no taskbar flash or urgency hint, and BEL does not raise attention (scope review). **[user]** Notifications are raised by the app process, including while it sits in the tray with no window. They fire when an agent enters blocked or error, or finishes while its tab isn't focused. They are rate-limited to one per terminal per 5 s, and clicking one opens that exact tab. Windows uses toast notifications with an AppUserModelID (set via the Start-menu shortcut that `install.ps1` creates); Linux uses `org.freedesktop.Notifications`. |

## Projects and worktrees

| # | Decision |
|---|---|
| D31 | Model: Environment → Project (a git main checkout or a plain folder) → **Group** (optional folder) → Worktree (the main checkout plus linked worktrees, **always re-read from `git worktree list --porcelain`**) → Terminal tabs. **[user]** Groups are folders inside a project for organizing worktrees. They are **manual only** **[user]**: the user creates, renames and deletes them, one level deep, and moving a worktree into a group is a UI and CLI action. There is no automatic grouping. Every worktree and project can have a **custom display name** (an alias; the branch stays visible as git info). **Renaming happens in a small modal**, not inline. **[user]** One "Edit" modal per project, group or worktree holds the name field plus, for projects and groups, an **icon and colour** picker (*amended 2026-12-29* **[user]**: for worktrees and tabs too, "One window to edit a project, group, worktree or tab"). **[user]** In the modal, **icons and colours sit in separate, labelled rows**. **[user]** Icons: a curated set of 48 Symbols Nerd Font glyphs (30 animals, then 18 general; **[user, 2026-12-14]**), plus **custom icons**. **[user]** A custom icon is either any Symbols Nerd Font glyph (search the full set by name, or paste a codepoint), or a small image file (PNG or SVG, shown at 16 px and not tinted). Colours: 8 muted swatches, "none", and a **custom colour**, chosen with a compact **colour picker** (saturation/value square plus hue strip) linked to a hex field. **[user]** The colour tints only the project or group icon, never text or status glyphs, so status colours keep their meaning. Worktree rows always show name, status glyph and git info: branch if aliased, dirty `*`, ahead/behind. Groups and aliases are zookeepr metadata in `workspace.json`, never written to git. |
| D32 | Git means the **`git` CLI, run by the daemon inside its own environment**: `git.exe` with `CREATE_NO_WINDOW` on Windows, `git` in Linux/WSL. Never Windows git on `\\wsl$` paths, never gix/libgit2. Always pass `--no-optional-locks` for status. |
| D33a | **New worktree sources.** **[user]** Create from a **new branch** (based on `origin/<default>` by default, any ref selectable), an **existing local branch**, or a **remote branch** (`origin/x` checks out a tracking branch `x`). If the chosen branch is **already checked out in a worktree anywhere** (including outside `<repo>.worktrees/`), zookeepr **opens that worktree** instead of failing, adding it to the project if it was unknown. |
| D33 | Location: **sibling `<repo-parent>/<repo>.worktrees/<slug>`** (the same as VS Code's default), with no override setting. No branch prefix. zookeepr **never writes git config**; rows show ahead/behind against the upstream only. Before creating a worktree, run a best-effort `git fetch origin <default>` (fixed ~10 s timeout, no config keys) and base it on `origin/<default>` if that exists. **[user: sibling]** |
| D34 | **No per-repo setup scripts and no repo config file in v1.** **[user]** zookeepr never runs commands from a repository. A new worktree is created, and an agent requested at creation (CLI `--agent`) starts right away. **[user, 2026-12-14]** From the UI a new worktree opens one shell tab; agents start by quick launch from the tab strip. `.worktreeinclude` copying and per-worktree port blocks are deferred. |
| D35 | Removal is safe. Refuse to remove the main checkout, locked worktrees, the caller's own worktree, or a dirty worktree without `--force`. Close the worktree's terminals and wait for them to exit, then `git worktree remove`. **Keep the branch** unless `--delete-branch` (safe `-d`). Nothing is ever cleaned up automatically. |
| D36 | Status refresh is event-driven: OSC 133 D, OSC 7, agent state changes, mutations, window focus. Fallback: poll the active project every 60 s while the window is focused. No fs watchers. |
| D37 | Plain (non-git) folders can be projects. WSL distros shown: those the user added (user 2026-12-29, "A distro is added by the user"; until then all registered ones); `+` offers the other registered ones except `docker-desktop*`. Discovery never boots a distro. |

## Agents

| # | Decision |
|---|---|
| D38 | Status comes from **OSC 7501 (Program Status Protocol) only**, parsed by libghostty-vt in the daemon, with the `OSC 7501;?` probe answered. No hooks are installed in v1 for status (**[user, 2026-12-19]** session hooks that only report a hand-typed agent's session for resume are installed; see User decisions 2026-12-19). Lifecycle follows the spec: working and blocked are cleared on process exit or OSC 133 A; done and error stay until seen (**[agent, 2026-12-20]** a shell tab's agent that ended, and a program lost with its terminal, take the rest of their status along; see Agent decisions 2026-12-20). An omp-specific OSC 133 deviation is allowed only if M3 testing proves it necessary. Only root records are shown; child `id` records are ignored. The sanitized `msg` is kept for tooltips and attention rows. The daemon tracks a **completion generation**, which advances only on an actual result (`done`, `error`, or `idle` after `working` from harnesses that never report done). It does not advance on `working → blocked`. `agent wait --until turn-end` waits on that generation and returns the reason (`done`, `error`, `interrupted`, `blocked`, `exited`). |
| D39 | Display states are working, blocked (blocked, or error not yet seen), done (unseen), and idle. An interrupted run (`working → idle`) shows idle, never done. Seen `done` and `error` become idle. "Seen" is stored in the daemon. An unseen result stays when its session is resumed (agent, 2026-12-23, "An unseen result outlives a resume"). There is no "Clear status" action. |
| D40 | Agents run as the PTY's direct program, through a login-shell wrapper on Unix/WSL so PATH and env match. On Windows, zookeepr resolves the real `.exe` (or the node entry point) instead of a `.cmd` shim. If only a shim exists and the prompt exceeds cmd.exe limits or can't be encoded, the spawn fails with `prompt_too_long` / `prompt_unencodable`. zookeepr generates session IDs: `claude --session-id <uuid>` / `--resume <uuid>`, and `pi`/`omp --session-id <id>` (open-or-create). For Codex, the thread id is taken from Codex's own per-pane OSC 7577 saved-chat registration where the installed version emits it (openai/codex#66383; verify in M3). Only the validated UUID is extracted; reported argv and cwd are never executed (**[user, 2026-12-20]** amended: an authenticated OSC 7577 record of any program, Codex included, resumes its terminal with the reported argv and cwd, and the Codex id comes from that record's `codex resume <uuid>`; see User decisions 2026-12-20 "Programs resume through OSC 7577"). Otherwise it resumes with `codex resume --last` in that worktree, labelled ambiguous, and two panes are never bound to the same guessed id. Codex gets `--no-daemon` if supported. The initial prompt is passed as argv, never typed into a terminal that may not be ready. |
| D41 | **Auto-resume** (amended 2026-12-23: agents whose harness has a newer version may be updated first, see "Agents are updated before their sessions come back") happens on daemon start for terminals that were lost (reboot, a PTY holder that died, `Quit zookeepr` and `zookeepr core stop` since 2026-12-26; since 2026-12-19 a core crash, restart or upgrade keeps them running, see "PTY holder now"), never for ones that exited normally. Shells come back as a login shell in their last cwd. Agents come back with the harness resume argv and the stored id. **[user, 2026-12-18]** A shell whose foreground program was a harness agent the user typed, with a known session id, comes back as a login shell in its last cwd that then runs that harness's resume argv (`claude --resume <id>`); quitting the agent returns to the shell. **[user, 2026-12-19]** The session comes from the harness's own session hook or extension, installed automatically for Claude Code, Codex, omp and Pi; the resumed shell runs the agent from a private launch file, never a typed line (User decisions 2026-12-19). An agent that had exited before the loss is not resumed; see User decisions (2026-12-18). Other commands come back as a fresh shell and are never re-run. Shells start first, then agents 2 at a time. Backoff retries only spawn failures and unsuccessful early resume exits. A clean exit, an explicit close or a user stop ends retries at any elapsed time. **Safe mode**: 3 unclean starts within 5 min means nothing auto-resumes. The resume argv comes only from the built-in harness table. **[user: auto-resume]** **[user, 2026-12-20]** A terminal whose program reported an authenticated OSC 7577 record resumes that command first, before the table and the hand-typed agent (User decisions 2026-12-20 "Programs resume through OSC 7577"). |
| D42 | WSL after a reboot: when the app starts (at login in the tray for who turned that on, D12), of the distros the user added ("A distro is added by the user", 2026-12-29) it boots only those that had live agent terminals, plus the selected environment. The daemons themselves are never registered to autostart; the tray app starts them. **[default]** |

## Agent control (agents drive the app)

| # | Decision |
|---|---|
| D43 | The `zookeepr <noun> <verb>` CLI talks JSON over the **local socket of its own environment's daemon**, so it works with the window closed. Inside WSL it talks to the in-distro daemon directly, with no relay. v1 commands address only the caller's own environment. Responses: `{ok:true,result}` / `{ok:false,error:{code,message,hint?}}`. Exit codes: 0 ok, 1 command error, 2 usage error, 3 transport error. IDs are opaque `p_…`, `w_…` and `t_…`. Inside a managed terminal (`ZOOKEEPR_SOCKET` is set), the CLI **never autostarts a daemon**. If the socket is unreachable (`ENOENT`, `ECONNREFUSED`, `EACCES` or `EPERM`, as a sandbox would cause), it exits 3 with `sandbox_denied` and a hint to retry with escalated permissions. This stops a sandboxed agent from starting a second daemon. |
| D44 | v1 commands: `status`, `project add\|list\|remove\|rename`, `worktree list\|current\|create\|remove\|rename\|move`, `group create\|rename\|remove`, `terminal new\|list\|send\|read\|close`, `agent spawn\|list\|send\|output\|wait\|resume [<id>\|--all]\|update [--check] [<harness>…\|--all]` (`wait` has one mode: `--until turn-end`, which returns the reason), `notify`, the hidden internal `usage report-claude` (the statusline reporter: reads stdin, forwards to the daemon, prints the chained statusline), `skill`, and `core serve\|connect\|keepalive\|stop\|restart\|status`. CLI-created tabs never steal focus unless `--focus` is given. `worktree create` takes `--branch` (new), `--from <ref>`, `--existing <local|remote branch>`, `--agent` and `--prompt`. It returns at once. If the branch is already checked out somewhere, it returns that worktree (D33a). Cross-process UI requests (`app.activate`, `focus_requested`) go through the native core to the attached app and are dropped if none is attached. **OSC 52 clipboard writes are disabled in v1.** |
| D45 | Socket (a core started from an SSH login without linger takes the state dir, 2026-12-24 "Linux servers over SSH"): Linux/WSL uses `$ZOOKEEPR_SOCKET`; else `$XDG_RUNTIME_DIR/zookeepr/core.sock`, but only if that dir is owned by us, mode 0700, and **not under `/mnt/wslg`** (WSLg shares it across distros); else an owner-checked 0700 dir under `$XDG_STATE_HOME/zookeepr/run/`. Windows uses AF_UNIX via `uds_windows =1.2.1` (confirmed by S6) at `%LOCALAPPDATA%\zookeepr\run\core.sock`. The longest supported `%LOCALAPPDATA%` is **84 bytes** (83 under the 106-byte path margin). On Windows a missing or stale socket file returns `ConnectionRefused` (10061, never `NotFound`), and binding over an existing file returns `AddrInUse` (10048); M1.D5 must handle both. Trust is same-user only (0700 dir + `SO_PEERCRED` on Unix, user-only ACL on Windows created with the directory and compared by SID), never TCP, no token. See `docs/spikes/e-uds.md`. |
| D46 | Wire frame `[u32 stream LE][u8 kind][u32 len LE][payload]` (Herdr's), payload ≤ 16 MiB. Stream 0 carries JSON messages and events; attach streams carry DATA with byte credits. Protocol version goes in the handshake. A repaint is a **first-class ordered operation** (`PAINT_BEGIN` … `PAINT_END`). The mirror is replaced fresh, and input is held until `PAINT_END`. A recovery repaint has no history. Only one repaint is outstanding at a time, and it doesn't count toward the live-backlog limit. The daemon enables libghostty-vt **continuation tracking**, captures the repaint and parser continuation at the same byte boundary, and appends the continuation last, so a split escape or UTF-8 sequence is never orphaned. **Only the active GUI attachment sets a terminal's size.** A resize is serialized with VT writes and followed by an ordered size-applied marker before any post-resize DATA. CLI reads never resize. Logical input (paste, `terminal send`) is admitted all-or-nothing up to a size cap, with an explicit rejection event. When either end of a bridge closes, the bridge shuts down both directions. |
| D47 | Agents learn the commands from a stub `SKILL.md` in `~/.claude/skills/zookeepr/` and `~/.agents/skills/zookeepr/`. **Nothing is written before the user agrees.** **[user, 2026-12-22]** The stub and the session hook (User decisions 2026-12-19) are one setup per agent: the **Agents page** (opened from the rail's settings button or the palette action "Manage agents"; the settings button opens the palette filtered to settings actions: Open config, Manage agents, Open logs folder) lists, per environment, each harness found there with one status (Not set up / Set up / Setup outdated / Edited by you / Setup failed) and one action, Set up, Update setup or Remove; see "Skill and session hook are one thing" in User decisions 2026-12-22. Each environment's daemon writes its files (marker-managed), and files it didn't write are never overwritten. CLI: `zookeepr skill install\|remove [--target claude\|agents]` acts on the caller's environment. The stub tells the agent to run `zookeepr skill`, which prints the version-matched guide. Repos are never touched. No MCP. |

## Usage

| # | Decision |
|---|---|
| D48 | **Match Orca, plus a manual reload.** **[user]** Sources: Claude uses the live `rate_limits` from a launch-scoped statusline injected via `--settings`. It chains only a **user-scoped** statusline. If the repo's project or local settings define one, zookeepr doesn't inject (it never runs repo commands, D34), and polling covers that project. plus `GET api.anthropic.com/api/oauth/usage`. Codex uses `GET chatgpt.com/backend-api/wham/usage` with the existing token. We deliberately differ from Orca here: no automatic `codex app-server` fallback, because app-server may refresh tokens, which would break D51. Copilot uses `gh api /copilot_internal/user`, falling back to Copilot CLI's `copilot-user-cache.json`. |
| D49 | Usage runs in **each environment's daemon**, which reads that environment's credentials locally, so no UNC paths are used. Only token-free readings reach the app. The app shows the selected environment's accounts. |
| D50 | Network polling is **on by default** (Orca parity), with per-provider switches only: no master switch and no disclosure notice (scope review). A manual refresh is always allowed. Polls run every 15 min and only while the window is visible and focused. On focus, refetch if the data is ≥ 5 min old. Backoff runs 30 s → 15 min and honours `Retry-After`. Manual reload (↻ or the palette action) needs ≥ 30 s between requests, joins any fetch in flight, and honours `Retry-After`. The version check of the installed agents is a separate daily request with its own switch (User decisions 2026-12-22). The app's own release check is a separate request with its own switch (D55, "Update notice", 2026-12-22; every hour, 2026-12-24). |
| D51 | Tokens are never refreshed, stored or logged. Credentials only go to hard-coded provider hosts, with redirects off and an honest `User-Agent: zookeepr/<ver>`. Errors hide the value; details go in the tooltip. **Display like Orca** **[user]**: each provider shows its icon and a percentage (the most constrained window). Clicking opens a detail popover with all windows, reset times, account, last update and ↻ reload. Where there is space, a short text line (`5h 42% · wk 18%`) is shown instead of just the percentage. Thresholds: warn at ≥ 80 %, critical at ≥ 90 %. HTTP uses `ureq` 3 with rustls and the aws-lc-rs provider (since 2026-12-23, [below](#agent-decision-2026-12-23-tls-on-aws-lc)); before it ring. |

## Persistence and paths

| # | Decision |
|---|---|
| D52 | `config.toml` is edited by the user and read by the app (`%APPDATA%\zookeepr\` / `~/.config/zookeepr/`). App view state: `ui.json`, `app.lock` and `envs/*.json` (D9 naming) in `%LOCALAPPDATA%\zookeepr\` / `~/.local/state/zookeepr/`. Daemon state, per environment, lives in that environment's state dir: `workspace.json` (+`.bak`), `core.json`, `core.log` (5 MiB, one rotation). `ZOOKEEPR_HOME` isolates **everything** for dev and tests through one resolved instance layout: state, sockets, systemd unit name, WSL deploy dir, skill roots, reporter stamps and provider credential roots. In isolated mode, real-home harness discovery and outbound usage calls are off unless explicitly enabled. On Windows, the WSL-side instance root is derived from a hash of the full normalized Windows path, not its basename. |
| D53 | State writes are atomic: write and fsync a temp file, copy the current file to `.bak` **without removing it**, then rename over it (Unix, plus a parent-dir fsync; Windows a superseding rename retried briefly while another process's handle blocks it, not `ReplaceFileW`, which leaves the name briefly missing to readers). Cosmetic writes are debounced; resume-relevant writes are synchronous (D10). On load, a missing or unparsable primary is recovered from `.bak`, and a bad file is quarantined, never overwritten. Paths are stored in their own environment's syntax (Linux paths for WSL). |
| D54 | WSL deploy path: `~/.local/share/zookeepr/core/<ver>-<hash8>/zookeepr`, deployed lazily over the `wsl.exe` pipe. Never under `/mnt/c`, and never under cache dirs. Deploy creates every needed dir (including `~/.local/share/zookeepr/bin`), checks byte length and SHA-256 before publishing the temp file, deletes temp files on failure, and **always reconciles** the `bin/zookeepr` link even when the binary already exists. In the isolated WSL instance root `$HOME/.zookeepr-home/<hash8>` (D52), `hash8` is the first 8 lowercase hex digits of FNV-1a 32 over the UTF-8 bytes of the case-folded, normalized full Windows path. **[user, 2026-12-14, S5]** Every app start runs a `check` call that verifies the existing binary's byte length and SHA-256 (≈ 5 ms inside a ≈ 100 ms `wsl.exe` round trip) and reconciles the link; a second `deploy` call pipes the binary only when it is missing or differs. A `wsl.exe` killed mid-pipe leaves no temp file (signal traps); temps of a SIGKILLed deploy are swept by age. See `docs/spikes/d-wsl.md` (P3). |

## Packaging

| # | Decision |
|---|---|
| D55 | v1 ships unsigned; the one-line installs, the Installed apps entry and the uninstall's cleanup are User decisions (2026-12-20). Windows: a portable zip (`zookeepr-app.exe`, `zookeepr.exe`, `ghostty-vt.dll` (beside both exes; no VC++ redistributable needed), `conpty.dll` + `OpenConsole.exe`, `linux/zookeepr` static musl, `icons\` (app ICO, tray icons, `zookeepr-toast.png`), notices) plus `install.ps1`. Linux: a tarball plus `install.sh` and a `.desktop` file. winget, scoop, AppImage, .deb and signing come later. `zookeepr` is a command in every terminal, not only the managed ones, unless the user leaves it out (user, 2026-12-28, "`zookeepr` in every terminal"; before that only on request). The app looks for a newer release and updates itself on a click, never by itself ("Update notice", 2026-12-22). |

## Deferred past v1 (scope discipline)

These are out of v1 so the core stays small. Each can come back as a separate decision:
- Debug overlay.
- Bare-repository worktree layouts.
- Navigation history (`nav.back`).
- Cross-environment usage substitution.
- Saved screens on disk.
- Harness hook fallbacks.
- A generic `exec` RPC. The subprocess runner stays internal to the daemon.
- Holder processes and live daemon handover.
- `.worktreeinclude` copying of ignored files into new worktrees, and `ZOOKEEPR_PORT` port blocks.

## Resolved by the user (2026-12-13, second round)

- Keep running in the tray like Spotify (D12); start at login too, until 2026-12-29. OS notifications on (D30). No `Alt+<digit>` (D29). Claude usage polling on, like Orca (D50).

## Resolved by the user (2026-12-14)

- No terminals outside projects; add `~` as a plain-folder project instead.
- Resizable panel (D26). Thin idle circle, and no glyph on worktrees without an agent (D27).
- The Attention block lists blocked and done-unseen agents. Rail usage values are muted below 80 %.
- Status messages in sentence case with action buttons (`docs/ui/ACCEPTANCE.md` §State copy) are approved.
- Agent skills page instead of automatic writes (D47). Rejected mockup rounds deleted.
- Visual Studio 2026 everywhere (D17, D18): local Build Tools 18.x and the `windows-2025` CI runner (MSVC 14.52).

## User decisions (2026-12-14)

- **Copy approved** (now accepted defaults, no longer PROPOSED): the close titles "Close a running program?" and "Close a blocked agent?"; the quit-and-stop dialog: title "Quit and stop all terminals?", body "Every terminal in every environment stops and its program ends." (replaced 2026-12-24), button "Stop all terminals"; the rail settings tooltip "Settings"; the rail attention badge reads "9+" above 9.
- **Zoom works like a normal app** (D30a). `Ctrl+=`/`Ctrl++` zoom in, `Ctrl+-` zooms out, `Ctrl+0` resets, plus `Ctrl+wheel`; as in Windows Terminal these zoom the terminal font. There is no slider: the palette lists every level as "Zoom: N %" (terminal) and "UI zoom: N %" (rail, panel and tab strip text). Steps are the familiar browser set 50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200, 250, 300 %. Both levels persist in `ui.json`. The three chords are an explicit exception to D29 (app-global although not `Ctrl+Shift+<key>`); `[keys]` can rebind or unbind them (`"none"`) for users whose terminal programs need `Ctrl+-`.

- **Throughput budget is hardware-relative** (AC-BUD-12). `cat` of 100 MB through the daemon passes at ≥ 75 % of the
  bare-PTY throughput measured on the same machine in the same run; absolute MB/s are reported, and 100 MB/s is a
  reported figure for the reference CI machine, never a failure. Reason: WSL2's PTY alone tops out near 69 MB/s here.
- **Budgets are judged on weak hardware** (user, 2026-12-15: "my work laptop only has an Intel iGPU"). The reference
  for GPU-bound budget rows (first frame, idle wakeups, window and tray memory) is an integrated GPU, with WARP as the
  CI and no-GPU proxy. A discrete GPU that misses a row only because of its driver (the RTX 5080's 200–250 ms
  `D3D11CreateDevice`, first content frame p95 371 ms) is recorded in `docs/perf.md`, not a failure. The user's Intel
  iGPU laptop gets a manual `just perf-win` run before the first alpha.
- **Worktree removal has two meanings** (user, 2026-12-15). The dialog offers **Remove from list**, which hides the
  worktree in zookeepr: folder, git worktree and branch stay, and its terminals close. It also offers **Delete
  worktree**, which runs `git worktree remove`: the folder goes, the branch is kept unless "Also delete branch" is
  checked. A hidden worktree comes back when it's picked as an existing checkout in the new-worktree step (M2.P9
  reuse). Projects already work like "Remove from list" (nothing on disk changes).
- **`main` is protected Orca-style:** changes land only through a PR whose `ci-passed` check (the aggregate of every
  CI job) is green; 0 approvals; force pushes and deletion blocked; no bypass, admins included.

UI conflicts answered by the user (`docs/ui/ACCEPTANCE.md` §Conflicts and gaps), 2026-12-14:

- **Rail attention badge** (no preference; kept as chosen): a plain number in the state colour (`1` … `9`, then `9+`), no plate and no `!n`.
- **Terminal line height follows the font, as Ghostty and Herdr do, and is configurable.** Research: Ghostty's cell height is the face's own line height, round(ascent − descent + line gap) from the hhea / OS/2 metrics (`src/font/Metrics.zig`), and `adjust-cell-height` adds px or % on top; Herdr computes the same metrics (`font_cell_metrics`) and multiplies the cell by `terminal_line_height` (default 1.0, clamped 0.8–2.0). The bundled JetBrains Mono has 1000 units/em, ascender 1020, descender −300, line gap 0 (USE_TYPO_METRICS set; hhea and typo agree) and a 600-unit advance, so at 13 px the face is 17.16 px tall: the default cell is **8 × 17 px** with the baseline 13 px below the cell top. `config.toml` gets `[terminal] line_height = 1.0` (a multiplier on that natural cell height, Herdr's name and 0.8–2.0 range; extra pixels split above and below the face as in Ghostty) beside the existing `[terminal] font_size = 13`. This replaces the fixed ×1.15 (≈ 15 px) and reverses the scope-review cut of `line_height`; the mockups' 18 px lines stay reference only.
- **Section headers stay sentence case, Geist 12/500, `muted`, 24 px rows** (user: "research what's nice"). Research: Zed `ListHeader` is 28 px, muted, regular weight, sentence case (`ListSubHeader` 20 px at 12 px); Linear's sidebar headers are 13 px / 510, muted, sentence case, in 28 px rows like its items; Orca's `SidebarSectionHeader` is 12 px / 600, muted, sentence case, 32 px; Herdr's "Spaces" and "Agents" headers are 11.5 px, dim, sentence case, 31 px. Only VS Code differs (22 px, 11 px bold, uppercase). The header height equals our 24 px row height, as Linear's does, and 500 keeps 600 free for matches.
- **Empty project list: the mockup version** (`f3-empty`, R16): the panel shows `Projects` with no count, the muted line "No projects added." and the text action "Add project…" (opens the palette's add-project prompt); the work column stays black. Research: Herdr puts a "+ New space there" row where the empty list would be; Orca centres one line ("Add a project to get started.") over an "Add project" button. Both offer one direct action. Ours puts it where the list will appear, as Herdr does, without a landing card in the terminal area. PLAN's `PROJECTS +` / `No projects` / "use the palette" version is dropped.
- **A new worktree opens a shell tab; no agent-and-prompt step (rejected).** After the branch step the palette closes, the worktree is created and one shell tab opens in it with focus; mockup `f3-new-worktree-agent` is superseded. Agents start from the tab strip instead, by **quick launch**. Research: Orca's tab-bar `+` menu lists Terminal plus the agents detected on the workspace's host, each with its shortcut shown on the row; `tab.newTerminal` is `Mod+T`, "New agent tab (default agent)" is bound only on macOS (`Cmd+Alt+T`, because Ctrl+Alt is AltGr on Windows and opens a terminal on Linux desktops), and per-agent "New <agent> tab" actions ship unbound. Herdr's `+` menu has a Terminal row, then "Start an agent" with the installed agents, where digits 1–9 start them. Windows Terminal binds `Ctrl+Shift+1` … `Ctrl+Shift+9` to new tabs of its profiles. Chosen: the `+` chooser (`Ctrl+Shift+T`) lists Shell, Claude Code, Codex, omp, Pi with each program's chord right-aligned, and the actions `tab.new_shell`, `tab.new_claude`, `tab.new_codex`, `tab.new_omp`, `tab.new_pi` default to `Ctrl+Shift+1` … `Ctrl+Shift+5` (fixed per program, never by visible position, so a hidden program never shifts the others; D29 `Ctrl+Shift+<key>` pattern; rebindable or `"none"`). The CLI keeps `worktree create --agent --prompt` for agents.
- **Program order approved** (Shell, Claude Code, Codex, omp, Pi), and **programs that are not on PATH in the environment are hidden**, not shown faint: the chooser, the palette and the quick-launch chords offer only programs the daemon's launch lookup (D40) finds; a chord for a hidden program opens the chooser. Orca does the same (its New Tab menu lists an agent once its executable exists on the host); Herdr's menu instead shows up to two uninstalled agents disabled with "not installed".
- **Minimum Projects rows approved** (`limits.projects_min_visible_rows` = 3), plus **resizable splitters** between the panel sections (Attention / Projects / Agents), as the panel edge (D26): drag hit area of the gap or hairline ± 4 px, a section never smaller than its header plus one row (Projects: plus 3 rows), the dragged height stored as that section's cap in `ui.json` (`panel.attention_height`, `panel.agents_height`), double-click or the palette action "Reset panel sections" restores the defaults (Attention 2 rows plus `+N`, Agents 40 %). Research: Orca's Bots / Projects seam stores the Bots cap (default content-sized up to 40 %), keeps about three project rows, uses an 8 px hit band and resets on double-click; VS Code's pane sashes are 4 px.
- **Approved as chosen:** an unseen error counts as blocked but draws the red ✗ (`status.error`); the Agents list keeps the stable environment → project → worktree → tab order; the curated icon set has 48 entries (30 animals, 18 general), not "about 60" (D31).
- **Launcher-job copy:** the breakaway banner "Can't start a persistent core from inside <launcher>…" is obsolete (S5 P4: an outer launcher job no longer stops the core from starting). The app shows the core's `outer_kill_job` warning as "Closing the program that started zookeepr interrupts your terminals. They resume on the next start."

## User decisions (2026-12-17)

- **Minimal slides** **[user]** (amends D27, from the 2026-12-17 Windows test: "a bit of sliding is ok, so it's still
  minimal but not clunky"): the side panel slides when it collapses or expands (how, since 2026-12-30: "Both side
  panes move with what stands beside them"), and the palette (the row
  `⋯` menu is the palette) and the dialogs (close/remove confirmation, Edit modal, Agent skills page) come in from
  `motion.open_slide_px` = 6 px above over `motion.open_slide_ms` = 120 when they open over nothing. Closing slides
  too (refined below); a palette step replacing an open palette does not slide. Hover, focus, tab switches, the usage popover
  and terminal content never animate (`motion.transition_ms` stays 0). No fades. The OS reduced-motion setting and
  `ui.reduce_motion` turn every slide off. A slide asks for the display's next frame only while it lasts (until
  2026-12-30 a timer did, at `motion.max_fps`) and for none once it ends, so the idle budget (AC-PERF-01) is unchanged; AC-STAT-06 counts only animation without input.
- **Terminal zoom indicator** **[user]** (extends D30a and the 2026-12-14 zoom decision; 2026-12-17: "an indicator of
  the current terminal zoom level"). The user asked for it; the details are accepted defaults. (1) *Label:* while the
  terminal zoom is not 100 %, the tab strip's right end, left of the caption buttons, shows the level (`120%`,
  `copy.zoom_label`) in `muted` at the tab title size (`metrics.strip.zoom_label_padding_x` = 8). Under the pointer it
  turns `fg_strong`; its tooltip is "Reset zoom  Ctrl+0" (`copy.tooltip_reset_zoom`, the chord after two spaces like
  every R15 tooltip); a click or `Enter`/`Space` resets the terminal zoom to 100 %, and the label is gone at 100 %. It
  is a focus stop of the strip (after `+`, before the caption buttons) with the 1 px ring. (2) *Pill:* after every change
  of the terminal level (chord, `Ctrl+wheel`, a palette row, the label) a pill `Zoom 120%` (`copy.zoom_pill`) shows
  centred `metrics.zoom_pill.top` = 8 px below the top of the terminal area, on the overlay surface (`bg`, 1 px
  `line_strong` edge, `radius_max`) with `fg` text, for `motion.zoom_pill_ms` = 1200. One one-shot timer ends it and each
  change re-arms it; no timer exists while no pill shows, so AC-PERF-01 and AC-PERF-05 are unchanged. A UI zoom change
  shows no pill. The pill comes in with the open slide (`motion.open_slide_*`; re-arming does not restart it) and
  reduced motion drops only that slide: the pill still shows. (3) *Screen readers:* the label is a button named
  `Zoom 120%` (its value) with the description "Reset zoom" and the shortcut `Ctrl+0`. AC-TABS-26, AC-TERM-12.
- **Closing slides too** **[user]** (refines the slides entry above, from the 2026-12-17 Windows retest: "closing
  feels a bit clunky … smooth then abruptly stopped"): the palette (and so the row `⋯` menu), the dialogs, the Edit
  modal and the Agent skills page slide back up `motion.open_slide_px` over `motion.close_slide_ms` = 80 when they
  close (ease-out cubic like every slide), then go. The app has them closed at once: the scrim goes with the close,
  so the pointer and the keys reach the app under it; the leaving box is paint-only (no hit area, hover or cursor of
  its own), so a click on what lies under it acts. The panel's own way out is superseded by 2026-12-30. Reduced motion
  closes at once, and a close slide asks for frames only while it lasts.
- **The Agents section is freely resizable** **[user]** (refines the 2026-12-14 section splitters, from the
  2026-12-17 Windows retest: "I can't add more space to the Agents splitter area"): the Agents splitter moves the
  boundary with the pointer in both directions, limited only by the other sections and the panel height. A stored
  Agents cap is the section's height, also taller than its rows (the room stays empty below them); only the default
  (no cap) stays content-sized up to `limits.agents_max_height_fraction`. Projects, which gives and takes the space,
  gives down to its header row once a splitter has stored a cap; `limits.projects_min_visible_rows` stays its floor
  under the default caps (AC-PANEL-28). Attention keeps its own rules (content-sized, header plus one item minimum)
  and is not pushed by the Agents drag. A window too short for the stored caps takes the Projects rows first, then
  shrinks Agents, then Attention (AC-PANEL-43).
- **Overlay scrollbars on the chrome's lists** (accepted default, awaiting user review; Main, 2026-12-17, from the
  Windows retest: a small panel section overflowed with no scrollbar): every scrollable list (the Projects tree, the
  Agents list, the palette's results and the Agent skills page; Attention never scrolls, it draws the rows that fit
  plus `+N`) shows a thin overlay thumb whenever its content overflows, and keeps it while it does: no fade-out
  timer, so nothing ticks while idle. The thumb is `metrics.scrollbar.thumb_width` = 4 px wide, `inset` = 2 px from
  the right edge, at least `min_thumb` = 20 px long, `line_strong` at rest and `muted` while hovered or dragged (no
  `fg_muted` token exists; `muted` is the R0 secondary grey). No track fill, no arrows. The thumb drags, a press on
  the track (the 8 px band at the right edge) jumps a page towards it, the wheel is unchanged; the track takes the
  pointer from the rows under it, and where a panel list's track lies under the panel edge's resize band (its inner
  `resize_hit` px, AC-PANEL-32) the press goes to the scrollbar. The terminal keeps its own indicator (out of scope).
  AC-PANEL-44.
- **Narrow windows keep the caption buttons** (accepted default, awaiting user review; Main, 2026-12-17, from the
  Windows retest: narrowing the window pushed the caption buttons and the tab strip off its right edge): the caption
  buttons are always visible and never clipped (Windows' custom title bar and Linux CSD); the work column keeps at
  least the caption buttons, the drag gap (the window stays movable), `+` and one `tab_min_width` tab, and the
  collapsed-panel label in the strip gives way first. As the window narrows the panel narrows to
  `metrics.panel.width_min`, then collapses on its own as if toggled, without changing the saved preference
  (`ui.json` keeps `panel.visible` and `panel.width`), and comes back when there is room again; while it is
  collapsed that way the strip's label has no show-panel tool and `sidebar.toggle`, `sidebar.focus`, `panel.search`
  and `agents.focus` do nothing. The window's minimum size is `metrics.window.min_width` = 349, since 2026-12-29 460 (rail, hairline and
  the work column's 304, then 415: "Back and forward") × `min_height` = 360, so the OS stops a resize there. In a narrow strip the zoom label
  gives way like the collapsed-panel label (before it). AC-TABS-27.

## User decisions (2026-12-16)

- **App icon on a tile** (accepted default, awaiting user review; Main, 2026-12-17): the app icon is the white "On the
  terminal" mark on a black rounded-square tile (OLED-black brand; legible on light and dark taskbars and Start menus).
  It applies to the `.ico`, the hicolor PNGs, the scalable SVG, the README image and the toast image; 16 px sizes are the
  hand-drawn pixel mark inverted onto the tile. Tray icons keep their white (dark taskbar) and black (light taskbar)
  variants, drawn from the Huddle marks. Generated by `ci/icons.py`.
- **Terminals need a project** (consistency fix: the daemon enforces the 2026-12-14 decision): `terminal.new` and
  `agent.spawn` place the terminal in `--worktree`, else the caller's own worktree (a managed terminal), else the
  worktree holding the caller's cwd; otherwise they fail with `not_in_project` (exit 1, hint `zookeepr project add <path>`).
- **Remove dialogs approved:** the remove-worktree, remove-from-list-while-running, discard-and-delete and
  remove-project copy in ui-spec `[copy]` are accepted defaults, no longer PROPOSED.
- **Row action icon:** worktree rows' `⋯` action uses the codicon ellipsis (`[icons] more`).
- **Review council per wave** and subagent models by task (`.agents/skills/zk-parallel-agents`).
- **CI layout** (consistency with D18/D18b, no gate removed): the int and e2e jobs run as one job per OS
  (`int-e2e-linux`, `int-e2e-windows`), doctests run inside `linux`/`windows`, the Linux jobs use the pinned ghcr image
  built from `ci/images/linux/Dockerfile`, doc-only PRs skip the build and test jobs, and mutant builds compile only
  the targets the mutants profile runs (AC-BUILD-10 updated accordingly).
- **AC-SKILL-18 follows the UI criteria** (consistency fix, no decision change): the skills page shows one action
  per row and only a start line for a stopped environment (AC-PANEL-35/38, already decided); status is read again
  after a refused write and when an environment connects.
- **AC-USE-46 follows D48** (consistency fix, no decision change): a project/local statusLine suppresses injection, also when the user defines one.
- **AC-PERSIST-26 follows D41 safe mode** (consistency fix, no decision change): 50 `kill -9`s in a row are a crash
  loop, so after the third unclean start the kept records are `stopped{safe_mode}` (AC-RESUME-20), not `lost`.
- **Shift+Insert pastes and Ctrl+Insert copies in a terminal** (implementer default under the delegation below, found
  from a WSL report where a paste chord typed `2~` into zsh, the shell's reading of the `ESC[2;2~` it was sent): beside
  `edit.paste` (`Ctrl+Shift+V`) and `edit.copy` (`Ctrl+Shift+C`), the terminal treats the classic Windows-terminal and
  xterm chords as the same actions. They are not keymap entries (the defaults still equal ui-spec `[keys]`) and follow
  the actions: with `edit.paste` or `edit.copy` set to `none` its alias is off and the key goes to the program.
  Plain Insert and the other modifier combinations still reach the program.
- **Standard UI/UX choices are delegated** (user, 2026-12-16): copy, labels, error lines, icons and similar details that
  follow common platform conventions (Windows/GNOME HIG, VS Code, Windows Terminal) are decided by the implementer and
  recorded as accepted defaults; only product direction, real tradeoffs and things that need the user's machine,
  accounts or taste go to the user. Accepted on that basis: the edit-dialog lines "Name can't be empty",
  "None is reserved for no group", "Use six hex digits, like #7fb4ca", "Choose a PNG or SVG file"; the group row
  "No group"; the palette step placeholder "Move to group".
- **Add project path input follows a shell and file dialogs** (implementer default under the delegation above, found
  from a WSL report where `test` was refused with `"test" is not an absolute path`): `~` and `~/…` expand to the
  environment's home folder; a plain name or relative path (`test`, `src/app`) resolves against that home; an empty
  field lists home's folders and completions list the folders under home while typing, spelled as typed. A missing
  folder gets the usual `… is not an existing directory` error with the resolved path. A Windows environment also
  takes `C:\…`, `C:/…` and forward slashes; a Linux or WSL one takes Linux paths only (`C:\x` is refused as a
  Windows path). The daemon of the environment resolves the text (it knows its home), so `fs.complete` and
  `project.add` accept it unresolved; the CLI still sends absolute paths.
- **Removing a worktree asks for working/blocked agents like closing a tab** (consistency fix, AC-TABS-20/AC-PROJ-10):
  Remove from list and Delete worktree stop the worktree's tabs, so either one first asks the close-tab question for
  the most urgent tab (a blocked agent, then a working agent, then a program in front of a shell), and its confirm
  forces past the guard. The daemon refuses `worktree.hide` and `worktree.remove` with `busy` while an agent in the
  worktree displays `working` or `blocked`, unless `force` (`worktree.remove`: `stop_busy`, checked after git's guards; `worktree remove --force` sets it and also discards changes).
- **Titles drop status glyphs; closing a tab picks a neighbour** (implementer defaults under the delegation above, from
  the user's Windows test): every list that shows a terminal's title (tabs, Attention, Agents, Go to session) shows the
  sanitized OSC title, which drops the harness spinner glyphs (`✢ ✳ ✶ ✻ ✽`, Braille, a leading `·`). Closing the visible
  tab shows the tab that took its place (the right neighbour), else the left one, not the first.
- **Clicks on the tab strip leave the keyboard focus where it was** (accepted default under the delegation above):
  clicking a tab, `+` or a caption button acts but does not move focus; only Tab/Shift+Tab focuses the strip (as
  `:focus-visible` buttons in browsers). A chooser closed by clicking outside returns focus to the terminal.
- **Working spinner geometry and stillness** (accepted defaults under the delegation above, from the user's report
  that the spinner "looks unstable and laggy"; D27 and `motion.*` unchanged): the `loading` arc turns about its own
  ring centre, placed on the 14 px box centre as the codicon draws it (VS Code's spinning `codicon-loading`), so
  every pose is the same arc on one circle inside the box; the mockups' `rotate()` of the font glyph turned it about
  its ink box and swung it 3 px around. Only the spinner timer moves the glyph: while the timer is off (unfocused
  window, AC-PERF-04) the glyph holds its last pose rather than taking the clock's step at each redraw. (The timer
  and the unfocused stillness are superseded by the 2026-12-17 smooth spinner.)
- **Panel drags own the pointer** (accepted default under the delegation above; AC-PANEL-32/42 unchanged): while the
  panel edge or a section splitter is dragged, the whole window shows the resize cursor and nothing under the
  pointer hovers or receives mouse input until the release (Orca's drag overlay). The bands stay undrawn, as
  AC-PANEL-42 says; the cursor is the only cue, as in Orca.
- **Badges of an environment that is not connected** (accepted default under the delegation above): a disconnected
  or stopped environment shows no attention badge, since the state of its cached agents is unknown; the window
  title's count is the sum of the rail badges (AC-RAIL-07, AC-NOTIF-10).
- **Usage display details** (accepted defaults under the delegation above, M4.U2/U3/U6, D51): a provider has no
  rail button while it is not set up in the environment (`unavailable`, or the failures `missing_credentials`,
  `no_subscription`, `cli_unavailable`); any other error shows its icon alone, the tooltip `<Provider>: <reason>`
  (`updates the next time Codex runs` for `stale_token`; sign in again, rate limiting, unreachable, server failure,
  unreadable answer for the others) and the reason on its popover line instead of values. The tooltip and the short
  line name the account-wide windows only (5-hour, weekly, monthly, premium requests: `Claude: 5-hour 42% · weekly
  18%`, `5h 42% · wk 18%`); per-model limits and other buckets are popover-only. Values round to whole percent and
  the 80/90 tones follow the rounded value. Reset texts read `resets in 2h 13m` within 12 hours, `resets Thu 09:00`
  (local time) within a week, else `resets Jan 1`; the last update reads `just now` under a minute, else `3m ago`.
  The palette action is `Reload usage`.
- **Hover states and the row menu** (accepted defaults under the delegation above, from the 2026-12-17 Windows user
  test): every clickable row (tree, Attention, Agents, `+N`, `+n idle`, palette, icon picker) fills `fill_hover`
  under the pointer unless it carries `fill_selected`; icon buttons (strip `+`, panel toggle, show-panel, skills close)
  and bordered dialog buttons fill `fill_hover` too, as the rail and caption buttons already did. Where a fill is not
  allowed the ink brightens: an inactive tab reads `fg` (AC-TABS-05 keeps tabs unfilled), text actions (`New tab`,
  banner actions) and the tab `×` read `fg_strong`. Row actions have no hover state of their own (moving within a row
  repaints nothing, AC-PERF-08). The row `⋯` click target is the row's full height and 30 px wide, running through
  `padding_right` to the row's end, and `+` takes the rest of the strip, so no click on the actions folds a project.
  The actions also show on the keyboard cursor row, and a right-click on a tree row opens the same menu as its `⋯`.
- **AC-SKILL-16 on Windows** (consistency fix, no decision change; D47): Windows has no move-aside that keeps
  `SKILL.md` present (AC-SKILL-14), so an update holds the verified file open against writers and renames over it
  only while it is still that file. An editor that renames its own file over `SKILL.md` in the microseconds between
  that check and the rename is the one window left; the AC names the mechanism.
- **AC-BUILD-12's Wayland smoke runs weston nested in the Xvfb** (consistency fix, no decision change; D18): weston's
  headless backend offers no `wl_seat` and GPUI cannot start without one, so the CI smoke starts weston's X11 backend
  inside the job's Xvfb; it is still a display-less runner.

## User decisions (2026-12-17)

- **WSL is tested on GitHub's hosted Windows runner under WSL1; no self-hosted runner** **[user]** (replaces M3.B2's
  self-hosted Windows + WSL2 runner and the alpha-tag waiver of 2026-12-16). As Orca does
  (`.github/workflows/windows-wsl-e2e.yml`, `setup-wsl-test-runtime`): the `e2e-wsl` job runs on `windows-2025`,
  imports Ubuntu's WSL image (pinned by SHA-256) fresh with `wsl --import … --version 1`, because hosted runners cannot
  run WSL2, and runs every WSL journey step that WSL1 can carry: deploy, bridge, mixed environments, terminate and
  restart of a distro, the D42 boot rule, interop off, the WSL variants of E2E-03/04/14/15 and int_wsl_deploy. It runs
  nightly and on pull requests that change WSL-relevant code. **WSL2-only behaviour** (the VM idle shutdown and the D7
  keeper keeping a distro alive across it, `wsl --shutdown` and its `reboot` recovery, systemd, WSLg) runs on the
  user's PC through `ci/win.sh` before each release: `just win-e2e-wsl2` runs the WSL journeys including the WSL2-only
  tests against freshly imported WSL2 distros and records the result for the commit (`refs/notes/e2e-wsl2`, pushed with
  the tag), plus the manual checklist M5.X4. The `e2e-gate` requires a green `e2e-wsl` for every tag and, for a stable
  tag, a passing WSL2 record of the tagged commit; a pre-release without one publishes with a warning in its release
  notes. A failed record blocks every tag. The e2e report went into the release body until 2026-12-22 (user): one line
  with a link and the warning replaces it.
- **Chrome icons are SVG, not icon-font glyphs** **[user]** (amends D28): the rail's Windows and Tux icons looked
  pixelated at 125–150 % display scaling because icon-font glyphs went through text rasterization. Every icon the
  chrome draws is an SVG asset painted with GPUI `svg()`, which rasterizes it at the device scale (anti-aliased),
  and tinted by its colour token: the rail environments, rail search and settings, the harness icons in tabs, rows
  and the palette, the tree's folder and chevrons, `⋯`, `+`, `×`, Hide/Show panel, the caption buttons, the usage
  provider icons, and with them the other `ui-spec [icons]` entries (filter, refresh, branch, image, None,
  disconnected) and the status glyphs. The assets are `crates/zookeepr-app/assets/icons/<key>.svg`, one per
  `[icons]` key, and are the outlines of the bundled Symbols Nerd Font Mono glyphs the spec names (codicons,
  devicons, Font Logos, Font Awesome, Material Design Icons), exported by `just chrome-icons` and kept equal by a unit
  test: the shapes, sizes and placement in the icon box stay exactly those of the glyphs, and no new asset source or
  licence enters (`licenses/symbols-nerd-font/`). A project or group glyph the user picks (D31: curated or Custom) is
  drawn the same way from the font's outline. Symbols Nerd Font Mono stays embedded only as the fallback for text
  programs produce (terminal cells, titles). `ui-spec [icons]`, DESIGN-NOTES and AC-TYPE-01 follow.
- **The working spinner turns smoothly** **[user]** (amends D27's "stepped arc, 8 positions per second"): the
  `loading` arc turns clockwise at a constant rate, one turn per `motion.spinner_period_ms` (1 s). GPUI paints it
  once as an animated sprite and the window turns it before each present, at most `motion.spinner_fps` (60) times a
  second while nothing else changes: no app timer and no view redraw (`motion.spinner_steps`, `spinner_step_ms` and
  `spinner_step_deg` are gone; `max_animation_fps` = 60). It turns whenever the window is shown and motion is
  allowed, **focused or not**: the user saw it "just stop while testing" when focus went to another app, from the
  old rule that stopped the spinner timer in an unfocused window (AC-PERF-04). Hidden, minimized or closed to the
  tray, or under reduced motion (OS or `ui.reduce_motion`), the glyph is static at `motion.spinner_static_deg`. With
  no working glyph on screen there is no animated sprite, so the spinner costs no frames
  (AC-STAT-05/06/15, AC-PERF-01–04).

## User decisions (2026-12-18)

- **Ctrl+V pastes in the terminal** **[user]** (retest 2: "why doesn't it occur in Windows Terminal or Orca? If they
  just support Ctrl+V then add it"; extends D29): `Ctrl+V` is a default chord of `edit.paste`, after `Ctrl+Shift+V`
  (the chord the palette row shows) and beside `Shift+Insert`, and a D29 exception like the zoom chords
  (`keys.rules.global_exceptions`). It pastes the clipboard as one paste, in bracketed-paste markers when the program
  enabled them, exactly like `Ctrl+Shift+V`. `[keys]` gives it back to programs that read `Ctrl+V` (Vim's block
  selection, a literal-next key): `"edit.paste" = "none"` unbinds both chords (and the `Shift+Insert` alias), and
  `"edit.paste" = "Ctrl+Shift+V"` keeps only that one; the program then reads `^V` (0x16). Text fields (palette query,
  filter, Edit modal) keep their own `Ctrl+V` paste. Claude Code's image paste on Windows is `Alt+V`, so it is
  unaffected; on Linux and WSL, Claude Code reads images from `Ctrl+V`, which then pastes the clipboard's text instead
  unless `edit.paste` is rebound (a clipboard without text: see the agent decision "`Ctrl+V` without text on the
  clipboard goes to the program" below). AC-KEY-02, AC-TERM-10.
- **The rail shows when an agent in another environment is done** **[user]** (retest 2: viewing the Windows
  environment while Claude in WSL finished, only the OS toast said so; the badge counts blocked agents only). Accepted
  default, amending AC-RAIL-07: an environment with agents in the done-unseen display state and no blocked agent shows
  a dot instead of the badge, `metrics.rail.done_dot` (6 px) round in `status.done.color` (`#65de9a`), at the badge's
  corner and offsets (bottom-right, `metrics.rail.badge_right`/`badge_bottom`). The blocked count badge takes
  precedence; the dot goes once every done agent is seen (the next status event); a disconnected, starting or stopped
  environment shows neither, as for the badge. The environment's tooltip names the count on its muted second line
  (`copy.tooltip_env_done_one` "1 agent done", `copy.tooltip_env_done` "{n} agents done"), above any other note,
  whenever the environment is connected with done-unseen agents, also while the badge shows. The window title keeps
  counting blocked agents only.
- **Hand-typed agents resume inside their shell** **[user]** (after "Restart core (4 terminals; agents resume)" every
  Claude session typed into a shell tab came back as a bare shell; amends D41, PLAN §Persistence and auto-resume,
  AC-RESUME-08 and AC-AGENT-21, adds AC-RESUME-27): a lost shell terminal whose foreground program was a detected
  harness agent with a known session id comes back as a login shell in its last cwd (then start cwd, then home)
  that then runs the harness's resume argv from the built-in table, so the conversation continues and quitting the
  agent returns to the shell. It is queued like a spawned agent: shells first, then agents and these shells
  most-recently-active first, `max_parallel_agents` at a time, with the same backoff and safe-mode rules (the
  retried program is the shell; a resume the harness itself refuses leaves the shell). The terminal record keeps
  `typed_agent {harness, session_id}` from the moment the agent is detected and its session read (durably, with the
  terminal state) and clears it when the agent ends (the shell's prompt returns, OSC 133 A); an agent that had
  exited before the loss is not resumed. The resume line is typed at the resumed shell's first prompt (at once for a
  shell without prompt marks), quoted for its language (POSIX, fish, PowerShell's `& '…'`, cmd), with the program
  at the path the harness lookup finds and no statusline `--settings` (the user's own run had none); a harness no
  longer installed leaves a plain shell. Best effort, never an error: an unknown harness, a missing or unreadable
  session record, an unknown format or an id that is not a canonical UUID leaves a plain shell. **Session source**
  (Main, amends D38's "no hooks, no process inspection" for this one read): zookeepr installs no Claude hooks, and
  OSC 7501 carries no session id, so the harness table names a per-harness session source. Claude Code records
  each running session in `<config dir>/sessions/<pid>.json` (`pid`, `sessionId`, `procStart`; `$CLAUDE_CONFIG_DIR`
  or `~/.claude`, the isolated instance's `providers/claude`); the daemon reads the file of the program in front of
  the shell (the foreground process group's leader on Unix, the shell's newest child on Windows) only on a
  7501 report naming the harness that changed the status or the tab's harness, never by polling, and takes the id
  only when the file's `pid` (and, on Linux, `procStart` against `/proc`) is that process's. Codex (its OSC 7577
  token goes to Codex agents only), omp (sessions keyed by tty name) and Pi (no per-process record) have no reliable
  per-process mapping yet: they come back as plain shells. Copy unchanged: the Restart core banner's "agents
  resume" now holds for hand-typed agents too.

## User decisions (2026-12-19)

- **Harness session hooks, installed automatically** **[user]** (installed only after the user's agreement, with the
  skill, and without the one-time notice since 2026-12-22, "Skill and session hook are one thing"; after sessions typed
  into shell tabs kept coming back as bare shells: the daemon read Claude Code's `sessions/<pid>.json` in the instance's config dir, which under the
  dev launcher's isolated `ZOOKEEPR_HOME` was never Claude's; amends D38 "no hooks in v1", D41 and the 2026-12-18
  hand-typed decision, whose session source and typed resume line it replaces; like Herdr TUI). Each environment's
  `core serve` keeps one session hook per harness in that environment's config dirs, from the user's login
  environment (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `PI_CODING_AGENT_DIR`, `PI_CONFIG_DIR`, else `~/.claude`,
  `~/.codex`, `~/.omp/agent`, `~/.pi/agent`), only where the dir exists: Claude Code a `SessionStart` handler in
  `settings.json` (matcher `^(startup|resume|clear|compact|fork)$`, timeout 10 s; `"shell": "powershell"` on
  Windows); Codex the same in `hooks.json`, recorded as trusted in `config.toml` (`[hooks.state."<hooks.json
  path>:session_start:<g>:<h>"] trusted_hash`, Codex's hash of the hook, verified against Codex 0.177.4; Codex runs
  no untrusted user hook; the path as Codex names it: `CODEX_HOME` canonicalized, `~/.codex` as written, Windows
  without `\\?\`) with `[features] hooks = true` unless the user set it; omp and Pi an extension
  `zookeepr-session.ts` in their `extensions/` dir (omp: not when it shares Pi's dir). Every hook runs `zookeepr
  agent report-session <harness>` from the terminal's own `ZOOKEEPR_BIN_DIR` (outside a zookeepr terminal it does
  nothing), so it never changes across upgrades and reaches the daemon of the tab it runs in; on Windows through
  PowerShell, `zookeepr.exe` inheriting the hook's stdin (piping `$input` re-encodes it). The command checks
  `ZOOKEEPR_TERMINAL_ID` and `ZOOKEEPR_SOCKET` before reading stdin, reads at most 64 KiB until 0.5 s idle, skips
  subagents (Claude `agent_id`, a Codex inside another Codex, a nested omp, Pi outside its TUI), sends
  `agent.report_session {terminal, harness, session_id, path, source, seq}` on a reporter connection within 0.5 s
  and always exits 0 silently. The daemon accepts it for a running shell tab when the id is valid for the harness
  (Claude Code and Codex canonical UUIDs; omp and Pi a plain word), a path is clean and absolute, and `seq` is above
  the last one: `typed_agent {harness, session_id, path, seq}` is stored at once (durably); a new session (`/clear`,
  a fork, compaction) replaces it; the prompt's return (OSC 133 A) clears it; a loss keeps it (agent tabs too since 2026-12-24, "An agent tab comes back with the conversation it showed last"). Edits keep the rest
  of each file byte for byte (JSON with comments, TOML layout) and remove only our entries. Isolated instances
  (`ZOOKEEPR_HOME` without `ZOOKEEPR_ALLOW_REAL_HOME=1`) install only into `<h>/providers/<harness>`; the app
  forwards `ZOOKEEPR_ALLOW_REAL_HOME` and `ZOOKEEPR_ALLOW_NETWORK` to an isolated WSL instance's bridge and the
  launcher keeps them for an isolated daemon; `ci/win.sh launch` sets `ZOOKEEPR_ALLOW_REAL_HOME=1` (the dev app is
  the user's real test install). The `sessions/<pid>.json` read is removed: every harness has a hook or extension.
  Accepted defaults (Main, awaiting user review): the opt-out is `[resume] harness_hooks = true` (`false` removes our
  entries); the one-time notice per environment, shown as a notification to the first app that views the
  environment once hooks are in place, is titled "Session hooks added" and says "zookeepr added a session hook to
  {Claude Code, Codex, omp and Pi} so agents you start in a terminal come back in the same conversation after a
  restart. To remove it, set harness_hooks = false under [resume] in zookeepr's config.toml." AC-RESUME-27, 28.
- **Hand-typed agents resume from a launch file** (accepted default, Main; like herdr-core `resume/launch.rs`;
  replaces the typed resume line of 2026-12-18): the lost shell starts as the user's shell so its startup files run
  (bash, zsh, sh, dash: `-lic`; fish: `-lic` with `$argv`; other Unix shells: `/bin/sh -c` without startup files;
  PowerShell: `-NoExit` after its integration script; cmd: `/K pushd <helper dir> && zookeepr.exe __resume & popd`,
  since cmd looks in the worktree before `PATH` and its command line cannot carry a quoted program; a helper path
  with `% & | < > ^ "` resumes the shell alone), which runs `zookeepr __resume`; the helper claims
  the private launch file `<state>/resume/<terminal>-<nonce>.json` (`{argv, cwd}`, mode 0600 in a 0700 dir, named by
  `ZOOKEEPR_RESUME`) once, changes to its cwd and becomes the agent (Windows: runs it and waits); when the agent ends
  the user is in the shell as it would have started (shell integration on), and a failure prints one line and
  leaves the shell. Leftover launch files are swept at the daemon start. The argv comes only from the harness table:
  `claude --resume <id>`, `codex resume <id>`, `omp --resume=<session file or id>`, `pi --session <session file or
  id>`; a reported session file that no longer exists (an agent quit before its first message) leaves a plain shell,
  which forgets it (as does any record that cannot resume).
  A resumed agent lost again within 10 s of its launch drops its record (no relaunch loop); one session
  (harness, id, file, cwd) resumes in one shell only (the most recently active; the others come back as plain
  shells and forget it); agent launches are at least 250 ms apart (`SPACING_MS`), besides the `max_parallel_agents`
  gate. AC-RESUME-27, 29.
- **PTY holder now** **[user]** (2026-12-19: "a separate PTY holder process keeps every terminal running across
  core restarts/updates, done now, before the alpha"; amends D6, D8, D10, D11 and D41, PLAN §PTY holder, AC-CORE-18
  to AC-CORE-20, AC-PERSIST-26, AC-RESUME-08 and AC-RESUME-27, adds AC-CORE-55 to AC-CORE-59): every terminal's
  program runs in the environment's PTY holder, `zookeepr core holder <key>`, a small process `core serve` starts
  from its versioned copy, detached like a core (its own `systemd-run --user` unit, else the double fork /
  breakaway start). The holder owns the PTY masters (Windows: the pseudo consoles and the kill-on-close job, so
  programs end with the holder, never orphaned), is every program's parent, reaps it and keeps the last 1 MiB of
  each terminal's output; it parses nothing and decides nothing. It speaks a private wire (socket `<run>/h-<key>`,
  owner-only, plus a random token from its record `<run>/h-<key>.json`) to exactly one controller, the newest core
  that said `hello`. The core keeps the VTs, records and everything else (D8 otherwise unchanged). A planned restart
  (`core.restart`, `restart_if_idle`, SIGTERM) hands over: the holder seals the core's output, the core parses it,
  writes its pending input and VT replies, and sends every exact screen, which the holder keeps in memory (D23:
  screens still never touch the disk) for the next core; the records stay `running`; the next core adopts the same
  processes, rebuilds the screens and parses the output that came in the gap. After a core crash the next core
  rebuilds each screen from the tail, quietly and marked inexact, then nudges the size so full-screen programs
  repaint; in safe mode it replays no tail (a blank screen). A new build never ends an old holder: the old one
  drains (no new terminals; it exits after its last one ends) and new terminals go to a holder of the new build.
  D41's auto-resume now applies only to real losses (a reboot, a holder that died): a holder dying under a running
  core makes its terminals `lost` and the core resumes them at once, as at a start. `core stop` ends the held
  programs too, and with no core running starts one to do so. A WSL keeper bridges a core restart for up to 15 s
  while a holder runs, so the distro stays up for the next core. **Banner copy** (accepted default, agent): D11's
  "Restart core (N terminals; agents resume)" becomes **"Restart core (N terminals keep running)"**
  (`copy.restart_core_action`). **Pre-holder cores** (Main, accepted default, 2026-12-19, review council Sol-1): a
  core older than the holder owns its PTYs, so restarting it ends its terminals. A daemon with the holder lists
  `pty_holder` in the `features` of its `welcome` and `refused`; for a core without it the banner's action reads
  **"Restart core (ends N terminals)"** (`copy.restart_core_ends_action`). A holder of another wire version
  cannot be taken over: it answers `mismatch` with the names of its terminals and drains; the core shows those
  records `stopped{old_holder}` and never auto-resumes them beside the running originals. **Not done** (agent,
  recorded so nobody assumes it): the holder does not restart a
  crashed core (clients autostart cores, as before); a handover that the holder does not confirm within 5 s does not
  keep the old core running, since the programs run on either way and only the next screens are inexact (Orca's
  "old daemon keeps running" needs two cores at once, which `core.lock` forbids); no descriptor passing (Unix-only,
  Herdr TUI keeps it experimental). Codex panes adopted after a restart keep their recorded session id but get no new
  OSC 7577 registrations until they are relaunched (the token lives in the program's environment, set at spawn;
  superseded 2026-12-20: the token is saved privately with the terminal's records, so an adopted terminal keeps
  taking its reports, see "Programs resume through OSC 7577").

## User decisions (2026-12-20)

- **One-line install, Herdr style; Installed apps entry; purge prompt** **[user]** (amends D55; a per-user Inno
  Setup `setup.exe` was considered and dropped for less new code and no new tool): Windows installs with
  `irm https://github.com/MojangPlsFix/zookeepr/releases/latest/download/install.ps1 | iex`. Piped (no script folder),
  `install.ps1` downloads the release's `SHA256SUMS` and zip itself (the latest release, whose `SHA256SUMS` names the
  zip, or `$env:ZOOKEEPR_VERSION`; `& ([scriptblock]::Create((irm …))) -Version <v>` takes parameters;
  `$env:ZOOKEEPR_RELEASE_URL` points elsewhere, for tests and CI), verifies the hash and installs as before; it runs
  in a scope of its own, so the caller's session keeps its preferences. Nothing PowerShell fetches carries a Mark of
  the Web, so there is no SmartScreen prompt; run from an extracted zip it works as before. Linux gets the same with
  `curl -fsSL …/releases/latest/download/install.sh | bash`. `install.ps1` and `install.sh` are release assets listed
  in `SHA256SUMS` (AC-PKG-06: five assets). The install registers HKCU
  `Software\Microsoft\Windows\CurrentVersion\Uninstall\zookeepr` (DisplayName, DisplayVersion, Publisher,
  InstallLocation, DisplayIcon, EstimatedSize, NoModify, NoRepair, and UninstallString / QuietUninstallString running
  the installed copy of `install.ps1 -Uninstall`, `-Quiet` for the quiet one), so zookeepr shows under "Installed
  apps". Uninstall (the entry or `install.ps1 -Uninstall`): stops `zookeepr-app.exe` from the install dir (asking
  first when someone can answer; an install still refuses while it runs, AC-PKG-11), runs `zookeepr core stop`
  (cores and PTY holders) and `zookeepr agent hooks remove` natively, and in each WSL distro whose instance root
  (`~/.local/share/zookeepr`, or `~/.zookeepr-home/<hash8>` for an isolated `ZOOKEEPR_HOME`, D52, D54) holds a
  deployed `bin/zookeepr`, the same two through `wsl.exe -d <distro> --exec /bin/sh` (best effort, bounded); then
  removes the install dir, the Start-menu shortcut, the Installed apps entry, the PATH entry, the HKCU Run value and
  the toast registration. Then it asks **"Also delete settings and history? [y/N]"** (No by default; the quiet
  uninstall and runs without a console never ask and keep the data unless `-Purge`): Yes deletes
  `%APPDATA%\zookeepr`, `%LOCALAPPDATA%\zookeepr` and, in those distros, the isolated root or the core dir, state and
  config dirs of the real one. `zookeepr agent hooks remove` (hidden, like `report-session`) removes the instance's
  hooks from the dirs its `core serve` keeps them in, as `harness_hooks = false` does (D41, User decisions
  2026-12-19); a running core with the setting on would put them back, hence the order. Signing stays deferred
  (D55). AC-PKG-05, 06, 11, 13, 24, 27, 28.
- **Releases are marked latest, not prerelease** (Main, accepted default): GitHub's `/releases/latest/` never resolves
  to a prerelease, so every tag, alphas included, publishes with `gh release create --latest`; the version's `-`
  suffix still makes it a pre-release for the e2e gate's WSL2 waiver (2026-12-17). Revisited once a stable 1.0 exists:
  alphas and betas then go back to prerelease, and the one-line installs keep pointing at the newest stable.
- **Programs resume through OSC 7577** **[user, 2026-12-20; refined by Main]** (the user: "restore for every
  harness, as Herdr does"; amends D34's rule that resume argv never comes from terminal output (PLAN §Security), D38,
  D40, D41, the user decisions of 2026-12-19 and "PTY holder now"; adds AC-RESUME-32, AC-RESUME-33): zookeepr
  implements the Program Resume Protocol (OSC 7577, rev 0.6, superlogical.com/rex/docs/build/program-resume) for every
  terminal, shells, commands and agents alike, as herdr-core does (`resume.rs`, `resume/protocol.rs`,
  `platform/windows_resume.rs`, derived). **Token**: each start of a terminal's program gets a fresh random token
  (128 bits, 32 hex digits) in `OSC7577_TOKEN` for its first process, never one from the daemon's environment; it is
  saved only with the terminal's records (below), never logged, never in `workspace.json`, never on the wire. A core
  running as root (Linux) or elevated (Windows) gives no token and takes no report. **Acceptance**: a report counts
  only with the right `mac` and a `time` within 60 s of the daemon's clock (else it is ignored), not earlier than its
  owner's last accepted one; it is parsed strictly (a malformed pair, a repeated key, an unknown `need`, bad base64,
  a control character, more than 64 elements, a relative cwd, an `argv[0]` that is neither an absolute path nor a
  bare name rejects it, which removes the owner's record); its owner (`pid`) must run as the core's user (Linux uid,
  Windows SID) and descend from the terminal's first process, each parent started no later than its child (a reused
  pid breaks the chain). A sequence over 8 KiB is ignored (the spec's minimums: 2048 bytes, 64 elements). **Records**:
  per owner; an ancestor's record wins over its descendant's, else the newest; an owner seen gone (checked when the
  prompt returns, and once more after the grace) keeps its record for 2 s, so a program that ends just before its
  terminal still comes back; `clear` removes it; each change is saved at once to
  `<state>/resume/programs/<terminal>.json` (0600 in a 0700 dir; Windows a DACL for the user alone) with the token
  and the first process's identity, so a core that adopts the terminal from its PTY holder checks that identity and
  keeps taking its reports (reports in old output replayed quietly after a crash are not taken twice). The file goes
  when the terminal exits normally or is closed, and at the start for terminals without a record. **Resume**: a lost
  terminal with a record runs its command before anything else: a shell or command tab as the login shell that runs
  the reported argv through the launch file of 2026-12-19 (`zookeepr __resume`; quitting the program leaves the
  shell, also when the shell itself had reported), an agent terminal as its own program through its login-shell
  wrapper (Unix: `exec "$@"`) or directly (Windows); in the reported cwd, else the owner's cwd when the report was
  accepted, else the usual cwd chain. A reported cwd that no longer exists means no 7577 resume: the terminal comes
  back as it would without a record (a spawned agent through the table, a shell with its hand-typed agent or plain).
  Resumes queue as agents (`max_parallel_agents`, spacing); a resume lost again within its early window (10 s)
  resumes no 7577 record and drops its hand-typed agent; a failed start is retried without the record (the attempt
  started with a fresh, empty one). Safe mode, `[resume] enabled = false`, the backoff and the duplicate guard are
  unchanged. **Security** (amends D34 / PLAN §Security): resume argv still never comes from unauthenticated terminal
  output; the token-authenticated 7577 record is the one exception: `argv[0]` an absolute path or a bare name looked
  up on the resumed shell's `PATH` after its startup files (the helper `exec`s it: no alias, function, builtin or
  shell parsing of any element), no control character anywhere, at most 64 elements, and a reported cwd that is gone
  resumes nothing. **Sources**: OSC 7577 wherever the program emits it: omp ≥ 19.4.1, Pi ≥ 1.7.0, Codex ≥ 0.176.0
  (openai/codex#66383; Unix launches only), and any other program. The session hooks and extension of 2026-12-19 stay
  as the fallback for all four harnesses and nothing is removed: the supported minimums (omp 18.10.3, Pi 1.1.0, Codex
  0.163.0) predate 7577, Codex on Windows and Claude Code (anthropics/claude-code#112408) emit none. With both a 7577
  record and a hook-reported `typed_agent`, the 7577 record wins (the program's own words). A spawned Codex agent's
  session id comes from its record's `codex resume <uuid>` (the generic parser replaces the Codex-only one). **Not
  done**: a shell without prompt marks (no shell integration) drops a record only by the program's `clear`, its own
  next report, or the terminal's end; records are not shown in the UI.

## Agent decisions (2026-12-18)
- **`Ctrl+V` without text on the clipboard goes to the program** **[Main, 2026-12-18]** (accepted default; user
  report: a screenshot pasted into Claude Code in a WSL tab sent nothing; amends the user decision "Ctrl+V pastes in
  the terminal", AC-TERM-10 and AC-KEY-02): a paste chord pastes the clipboard's text. Without text it pastes copied
  files' paths (Explorer `Ctrl+C`, `CF_HDROP`) as Windows Terminal does, separated by spaces and each in double quotes
  when it holds a space (Windows Terminal pastes the first one only, unquoted). With neither (an image only, or an
  empty clipboard) the chord goes to the program as its own key: `Ctrl+V` as `^V` (0x16, or its kitty encoding, then
  its release when the program asked for releases), while the `Shift+Insert` alias sends nothing (never `ESC[2;2~`).
  Claude Code on Linux and in WSL (`chat:imagePaste` is `Ctrl+V` there; in WSL it reads the Windows clipboard through
  `powershell.exe`) and Codex read the image from the clipboard on that key. `Alt+V`, Claude Code's image key on
  native Windows, is bound to nothing and always reaches the program. Windows Terminal 1.24+ (microsoft/terminal#20037),
  GNOME Terminal and VS Code send an empty bracketed paste (`ESC[200~ESC[201~`) for a clipboard without text instead;
  Claude Code takes that as an image paste only on macOS and in WSL (anthropics/claude-code#101869), whereas `^V` also
  reaches its image paste on native Linux, so zookeepr sends the key. The cost: a shell gets `^V` (readline's quoted
  insert) where Windows Terminal sends nothing. The decision is `vm::terminal_input::clipboard_text`.
- **`zookeepr-app` size budget: 25 MB on Windows, 40 MB on Linux** (raised on 2026-12-27; Main, user delegated: "do what is best";
  amends PLAN §Performance budgets "Binaries" and AC-BUD-16): the Linux release binary measured 36.3 MB with fat LTO,
  one codegen unit, strip and no debug info; Windows measured 21.5 MB. No single crate dominates (`std` 2.9 MiB, `zbus`
  2.1, `gpui` 1.5, `naga` 1.3, fonts 3.8 MB); GPUI's Linux platform hard-links zbus, accesskit_unix, ashpd and both
  Wayland and X11 backends. Getting under 25 MB needs `panic = "abort"` (breaks PLAN's per-terminal panic isolation)
  plus two vendored crates, which costs more than the bytes are worth. `zookeepr` musl stays ≤ 10 MB.

- **A git project on a Windows drive in a WSL environment gets a notice** (M5.X3, agent): AC-GIT-21 and the roadmap row
  "repo in WSL `/mnt/c` (warning shown)" expect a warning for it, but no copy or spec existed ("covered in
  `docs/ui/`" pointed at nothing). `project.add` in a `wsl:<distro>` environment of a git project whose root is
  `/mnt/<letter>` or below shows the notice `{name} is on a Windows drive, which is slow in WSL. Prefer the Windows
  environment.` in the existing notice bar (`term.notice`, dismissable), added as `copy.notice_drvfs` in `ui-spec.toml`.
  The project is added as usual and the distro's own git runs on it (D32). Folder projects are not warned about (no git
  runs over them), and only the default automount root `/mnt/` is recognised (the add flow has no `wsl.conf` probe).
  The core, the CLI envelope and the wire do not change.

- **Per-release budget reports are dated files in `docs/perf/`** **[M5.X5 assignment]** (amends AC-BUD-22's
  "`docs/perf.md` has one entry per row"): `just perf-budget` writes `docs/perf/<YYYY-MM-DD>-<linux|windows>.md` with
  a verdict for every row of PLAN's budget table (measured, code property, or `human-pending` with its reason; a row
  nothing covers fails as "not measured"), and the file is committed with each release. `docs/perf.md` keeps the
  methods and the M1.X2 blocks `just perf` writes. "No app-owned timers" (AC-BUD-01) on the release processes is
  read from outside: a thread blocked in a system call with a deadline (a timed futex, `epoll_wait`/`poll` with a
  timeout, a sleep) holds an armed timer (`/proc/<pid>/task/*/syscall`, Linux and the WSL distro), and so does an
  armed `timerfd` (`it_value` non-zero in `/proc/<pid>/fdinfo/<fd>`; 2026-12-18 amendment: calloop and `polling`,
  GPUI's timer thread among them, put deadlines on a timerfd and wait in `epoll_wait` without a timeout). A focused
  window may hold the Agents minute tick (M5.U2), one one-shot deadline at most 60 s away; everything else reads 0.
  The app's own timer counters stay the UI suite's fake-time tests, which the recipe runs first.

- **f3-palette lists Move worktree up/down** **[Main, 2026-12-18]** (consistency fix, amends AC-PAL-09): AC-TREE-24's
  palette actions `worktree.move_up`/`worktree.move_down` (`Move worktree up`/`down`) match `work` too, so query `work`
  lists them after `Remove worktree…` and before the `wt:w_login` jump row. AC-PAL-09 names them; FIXTURES' f3-palette
  row list predates AC-TREE-24.
- **s4 goldens wait for the skills mockup** **[Main, 2026-12-18]** (D47, AC-PANEL-40/41): until
  `docs/mockups/skills-page.html` is final, `s4-skills` and `s4-skills-installed` are not approvable: their golden
  reports advisory "not approvable" and `just ui-golden-update` writes no candidate for them, so
  `just ui-golden-approve` has nothing to promote. Their frames stay machine-independent meanwhile: FakeCore's fake
  `HOME` is the core's `ZOOKEEPR_HOME`, so the isolated core's stubs read `~/skills/claude/zookeepr/` (the real
  `~/.claude/skills/zookeepr/` is never written by tests). `just ui-golden-update` also skips windowless scenes
  (`f3-tray-toast`, drawn by the OS).

- **E2E-14's Ctrl+C step runs in cmd.exe on Windows** **[Main, 2026-12-18]** (accepted default, AC-PERF-09):
  pwsh 7.6/7.7 can crash on Ctrl+C when the program it interrupts ends at that moment
  (PowerShell/PowerShell#28299: `ObjectDisposedException` in `PipelineProcessor.Stop` from
  `ConsoleHost.HandleBreak`); under CPU load E2E-14 hit it about once in 20 runs. The step tests the terminal's
  interrupt path (app → core → ConPTY → the program), not pwsh, so on Windows the interrupted run is typed into
  `cmd.exe` started in the tab; the rest of E2E-14 stays on the default shell. Revisit once upstream fixes #28299.

- **Windows goldens stay advisory for now** **[Main, 2026-12-19]** (the user delegated: "idc"): the Linux goldens
  the user approved on 2026-12-18 are the approved baseline. The Windows side-by-side report is clean
  (2026-12-18, gpu-headless) but CI's `ui-windows` renders on `no-gpu`, so Windows goldens approved from a local GPU
  render could fail on CI for reasons unrelated to the UI. Windows UI scenes keep running against the mockups
  (advisory) until goldens are generated on CI's backend and approved.

## Agent decisions (2026-12-19): paste, image paste and drops

Accepted defaults under the delegation of standard UI/UX choices, from the clipboard research (Windows Terminal,
Herdr, Orca); they amend the agent decision "`Ctrl+V` without text on the clipboard goes to the program", the user
decision "Ctrl+V pastes in the terminal", AC-TERM-10 and PLAN §Keybindings.

- **Paste, image paste and drops** (Main, accepted default): every paste chord (`Ctrl+V`, `Ctrl+Shift+V`,
  `Shift+Insert`, a platform paste) pastes the clipboard's text, else its copied files, else its image; with nothing
  pasteable `Ctrl+V` still goes to the program as `^V`. **Image:** the app re-encodes a non-PNG clipboard image
  (Windows `CF_DIB` arrives as BMP, TIFF, JPEG, GIF, WebP) as PNG off the UI thread and sends it to the terminal's
  core with the new `terminal.put_file {id, name, data}` (base64, at most 8 MiB decoded; the core lists the request in
  `welcome.features`); the core writes `<state>/files/<terminal>/<name>` on its own machine (a WSL core gives a Linux
  path) under a `[A-Za-z0-9._-]` name made unique (`image.png`, `image-2.png`), removes the directory with the
  terminal and, at each start, those of terminals it no longer has (Herdr's `put`). The app pastes the returned path,
  bracketed when the program enabled mode 2004 and without Enter, quoted for what reads it like a copied file's path
  (below). "Sending image…" shows when the put takes over a second; a failure shows a
  notice and pastes nothing. A core without the request (an older build) leaves the image to the program: `Ctrl+V`
  as `^V`, as before. **Copied files and drops** (GPUI's external-path drop) paste one way: each path quoted for what
  reads it, joined by spaces, a trailing space, bracketed when mode 2004 is on, never Enter. A shell (no harness in
  front) gets shell words: POSIX `'…'` with `'\''`; PowerShell `'…'` with every single quote doubled, ‘ ’ ‚ ‛ included
  (never `"…"`, which expands `$`, `$( )` and backticks); cmd `"…"`, and a path holding `%` `!` `^` or `"`, which cmd
  changes even in quotes, is refused with a notice (review council 2026-12-19). A harness in front gets the agent
  form (Orca's rule, because Claude Code strips only one pair of quotes and Codex shlex-splits a spaced path): raw
  when every character is literal, else backslash-escaped (also a POSIX word), a Windows path double-quoted unless a
  double-quoted string would expand it, then the shell's form, so a stale harness (its reported app outlives it at
  the prompt) never makes a shell expand a path. A WSL terminal gets its distro's
  Linux paths: `\\wsl.localhost\<distro>\x` and `\\wsl$\<distro>\x` of its distro become `/x`, drive paths go under
  the distro's real automount root (the WSL core reports it in `welcome.env.automount_root`; `/mnt/` from an older
  core), and another distro's or a network share's path is refused with a notice, as is any path with a control
  character (Herdr). **Text:** ESC becomes U+241B (Orca), so no pasted sequence, nested `ESC[20ESC[201~1~` included,
  can end the bracketed paste; other C0/C1 controls but Tab and line breaks are dropped (Windows Terminal); CRLF
  becomes LF, and unbracketed LF becomes CR; an unbracketed paste whose only line break is trailing whitespace is
  trimmed (Windows Terminal's `TrimPaste`); an unbracketed multi-line paste still asks first ("Paste N lines?",
  `Paste` sends it). **Middle click** pastes when the program does not take the mouse (or with Shift): Linux's
  primary selection, else the clipboard (WSLg, Windows), as Herdr does. Right click still does nothing (scope
  review). **`Ctrl+C` copies a selection** **[user, via Main: "copy/paste like Windows Terminal"]**: with text
  selected it copies it and clears the selection (Windows Terminal, Orca, Herdr's `copy_key`), else it is the
  program's `^C`; it follows `edit.copy` (unbound, `Ctrl+C` is always `^C`). `Ctrl+Shift+C` and `Ctrl+Insert` keep
  copying without clearing. **OSC 52** stays
  off in both directions (D44), stricter than every audit point (write-only, capped, non-empty UTF-8, no queries,
  coalesced, ignored during replay), so no setting is added. (Writing is allowed since alpha 7: "Programs may write
  the clipboard".) The decisions are `vm::paste`.
- **Image paste per harness** (Main, user requirement "image paste works in every harness"): the route is chosen from
  the tab's harness (the agent tab's own, else its OSC 7501 `app`), and every supported harness takes the pasted path,
  so the path is the route wherever the core can hold the file (`vm::paste::image_route`):

  | Harness | A pasted image path | Its own clipboard read | Route |
  |---|---|---|---|
  | Claude Code | attaches it (its drag-and-drop, code.claude.com/docs/en/common-workflows "Work with images") | `Ctrl+V` (Linux, WSL), `Alt+V` (Windows, WSL); WSLg's BMP fails to convert (anthropics/claude-code#61609) | path |
  | Codex | attaches a single image path, shlex-unquoted, Windows paths mapped in WSL (codex-rs/tui `paste_input.rs` `copy_pasted_image_path`, `clipboard_paste.rs` `normalize_pasted_path`) | arboard, PowerShell fallback in WSL (`clipboard_paste.rs`) | path |
  | omp | attaches pasted image paths, quoted or backslash-escaped (#3506; `custom-editor.ts` `extractImagePastePathsFromText`) | `Ctrl+V` (+ `Alt+V` on Windows), PowerShell in WSL | path |
  | Pi | inserts the path itself: its `Ctrl+V` saves the image and pastes the path, which the model reads with `read` (earendil-works/pi#11215, `clipboard-image.ts`) | wl-paste/xclip, PowerShell in WSL | path |
  | a shell, anything else | a usable argument | — | path |

  Without `terminal.put_file` on the core every row falls back to the program's own key (`^V`).

## Agent decisions (2026-12-19): session hook and resume hardening

From the wave20 review council; they refine the user decisions "Harness session hooks, installed automatically" and
"Hand-typed agents resume from a launch file" without changing what the user sees.

- **A symlinked harness config is rewritten where it points** (agent): `settings.json`, `hooks.json`,
  `config.toml` or an extension file that is a symlink (stow, chezmoi, home-manager) is resolved and its target
  rewritten through a temp file beside the target, so the link stays; a link to nothing, or a target that cannot be
  written (a Nix store), fails that harness with a log line and changes nothing. Chosen over skipping symlinks with
  a notice: the user made the link to keep that file as their config, writing through it is what their editor
  does, and skipping would leave the hand-typed resume silently off for every dotfile-manager user. The temp file
  is created private (Unix 0600, Windows a DACL for the user alone) and takes the replaced file's mode and, where
  the user may, its group before the rename; on Windows `ReplaceFileW` keeps the replaced file's ACL and
  attributes. A file zookeepr creates stays private.
- **Codex trust follows the handler** (agent): Codex keys trust by position (`<hooks.json>:session_start:<g>:<h>`).
  An outdated group of ours alone is replaced where it is; any other edit keeps the order of everyone else's
  handlers, and each one an edit moved takes its `hooks.state` entry (all of it) to its new key, so the user's
  hooks keep running after an install, update or removal of ours.
- **Comments stay**: inserting into an empty object or array keeps the comments inside it, and a container ours
  emptied but that holds a comment of the user's stays (empty but for the comment) instead of being removed.
- **One worker applies `harness_hooks`** (agent): the daemon applies the switch on one thread in the order it was
  set, skipping a value a later one replaced, so an opt-out made while the startup install waits for the login
  environment always ends with the hooks removed.
- **The launch file is checked on the handle that is read** (agent): `__resume` claims a file only in a private dir
  (opened without following a link: this user's, Unix no group or other bits, Windows a DACL allowing no one but
  the user, `SYSTEM` and the Administrators, and owned by the user), opens the claimed file without following a link
  and without blocking on a FIFO, and checks that same handle: a regular file of this user, private, one name, at
  most 64 KiB. Windows creates the resume dir with a protected DACL for the user alone, which its files inherit. An
  elevated process also makes the user the owner of what it makes private (its token would give it to the
  Administrators); a normal one keeps the owner as created, since setting it made non-elevated cores fail to bind.
- **report-session is not bound to its terminal; accepted risk** (agent): any process of the user that can reach
  the owner-only socket may report a session for another of that user's shell tabs. A per-terminal token in the
  environment (Herdr's `OSC7577_TOKEN`) would not make this a boundary: the same user reads any of their processes'
  environments (`/proc/<pid>/environ`, the Windows PEB), and the token would have to survive core restarts in the
  records. The report can only select a validated session id or a clean absolute path for the harness table's own
  resume argv, so the worst case is the wrong conversation resuming in that tab.

## Agent decisions (2026-12-20): PTY holder lifetime

- **A holder no core can reach ends its terminals** (accepted default, agent; amends "PTY holder now", adds
  AC-CORE-60): a holder runs on between cores by design, but one whose record (`<run>/h-<key>.json`) or socket
  (`<run>/h-<key>`) is gone while no core is connected can never be found or reached by any core again: its run dir
  or the whole instance home was removed (a deleted `ZOOKEEPR_HOME`, a cleaned runtime dir), or a core forgot it
  after a failed connect and resumed its terminals elsewhere. It hangs every program up as `core stop` does (killed
  after the kill grace) and exits, instead of keeping a process and a PTY per program forever. A connected core
  keeps running it, and the check repeats when that core leaves. The holder notices through one watch of its own
  private run dir (inotify on Linux, a change notification on Windows), which costs nothing while idle (D15) and
  watches no project or worktree, so D36's "no fs watchers" (status refresh) is untouched. It watches only while no core is
  connected (agent, 2026-12-26): Linux gives a user 128 inotify instances for all his programs together, and one per
  holder left none for the settings file of an app when three test suites ran. Where the watch cannot start, the holder
  runs as before and tries again when the next core leaves. **Not done**: a reachable holder never times out (it waits for the next core,
  however long), and a home moved elsewhere is not noticed.
- **Test runs audit their PTY holders** (agent): `just test-unit`, `just test-int` and `just e2e` end with
  `ci/holder-audit.sh` (`zk-holder-audit`, testkit). A holder started during the run whose test home is gone, or
  whose test process is (a test killed before its cleanup), gets 3 s to end on its own; then it is listed, killed
  and the run fails. Holders left by older runs are listed as a warning only.

## Agent decisions (2026-12-20): harness lookup environment

- **The login probe reads the interactive startup files** (agent; amends D40's lookup environment and M1.W6's
  login-shell PATH, adds AC-AGENT-47; from a WSL bug: Fedora with zsh, `claude`, `codex` and `omp` installed in
  `~/.local/bin` and `~/.bun/bin`, which `~/.zshrc` adds to `PATH`, and the new-tab chooser offered only Shell). The
  probe ran `<shell> -l -c`, and a non-interactive login zsh never reads `.zshrc` (nor bash a `.bashrc` behind the
  usual "not interactive: return" guard), so the lookup found no harness and the chooser hid them all, while a
  terminal, being interactive, found them. The probe now runs bash, zsh and fish as the launch wrapper starts them:
  interactive and login, `<shell> -i -l -c <script>`, with stdin `/dev/null`, `ZOOKEEPR_RESOLVING_ENVIRONMENT=1` (an
  rc can skip what only a person's terminal needs, like VS Code's `VSCODE_RESOLVING_ENVIRONMENT`) and the PATH read
  between markers, so rc output is ignored; each run is killed after 10 s. When it times out or prints no marker (an
  rc that hangs or `exec`s a multiplexer), one plain `-l -c` run answers; other shells get only that run. Every
  child of the daemon's runner now leads a session of its own: an interactive shell that can reach a controlling
  terminal stops on taking it over, so the probe has none (VS Code and Orca start theirs detached too). The login
  PATH also becomes the terminals' starting PATH (D22), as before. Research: VS Code resolves the environment with
  `-i -l -c`, a marker and a 10 s timeout; Orca probes `-ilc` (bash, zsh in WSL), detached, stdin ignored, with
  markers; Herdr checks installed agents with `-lic` on macOS and WSL.
- **Harness install folders after the login PATH** (agent; amends D40, AC-AGENT-47): a non-isolated instance's Unix
  lookup also searches `~/.local/bin` (Claude Code's and Codex's installers), `~/.bun/bin` (omp and pi through bun),
  `~/.npm-global/bin` and nvm's `~/.nvm/versions/node/*/bin` (newest version first) after the login `PATH`, so a
  harness is still found when its startup file cannot be probed. They come last, so the user's own `PATH` order
  wins; an isolated instance adds none (its fence keeps the home out anyway, D52). A harness found only there gets
  them appended to its launch's `PATH` too, after the login shell's, so an nvm launcher's `#!/usr/bin/env node`
  finds the node beside it. As Orca's lookup does (its WSL
  agent detection appends these folders behind the login PATH); VS Code and Herdr add none. **Not done**: nvm's
  default alias is not resolved (any installed version may answer, newest first), and Windows keeps its registry
  PATH lookup unchanged.

## Agent decisions (2026-12-20): status of an agent that is gone

- **A shell tab's agent takes its status along when it ends** (accepted default, agent; amends D38's lifecycle
  for shell tabs, which only cleared working and blocked; adds AC-AGENT-48; after the user saw Claude and omp
  listed as idle "2d" agents in tabs that were plain shells). A hand-typed agent ends when its shell's prompt
  returns (OSC 133 A), the same moment that already ended its harness on the record and its `typed_agent`: in a
  shell tab, everything it reported then goes (`word`, `kind`, `app` and `msg`; `last_reason="cleared"`,
  `since_ms` now; `seq`, `completion_gen` and `seen_gen` never go back, so `agent wait` and status ordering hold),
  and the tab's icon and the Agents panel show the shell. A result not yet seen stays (D39: done and error stay
  until seen); once it is seen, a shell tab that no longer runs the harness its status names drops it the same
  way. Agent terminals (`agent spawn`, commands) keep D38 unchanged: their idle and seen records stay. Without
  prompt marks (shell integration off, an unknown shell) the end is not seen, as for `typed_agent`: no process
  inspection is added (D38). The app treats a status record with no word, `app` or `msg` as none: such a tab
  lists as a shell, aged by its last activity.
- **A terminal that comes back as a fresh program starts with no status** (accepted default, agent; amends D41;
  adds AC-RESUME-30): a shell resumed after a loss, plain or running its hand-typed agent's resume launch, and a
  command resumed as a shell, start with the status cleared as above; the relaunched harness reports again. An
  unseen result is dropped too (marked seen): D39 keeps a result until the user can look at it, and after a loss
  its program and screen are gone, so there is nothing left to see. Amended (agent, 2026-12-23): not when the shell's
  agent comes back with it, see "An unseen result outlives a resume". A resumed agent terminal (`claude --resume`)
  keeps its status as before, and an adopted terminal (PTY holder) keeps its program and so its status.
- **Records left by older cores clear at the next core start** (accepted default, agent): a shell the next core
  adopts with no hand-typed agent session on its record runs no harness, as the adoption already decides for its
  harness, so a status naming a harness from the table goes then (unless a turn runs or a result is unseen; that
  one goes when seen), with no user action. Chosen over waiting for the next prompt, which in an idle shell needs
  the user to press Enter in each tab. The cost: an agent typed into a shell whose session hook did not report
  (`[resume] harness_hooks = false`) and that sits idle across a core restart drops from the panel until it next
  reports. Stale records of lost shells clear when they resume (the rule above).

## Agent decisions (2026-12-20): dogfooding

zookeepr is developed inside zookeepr terminals of the released alpha (the daily driver; `docs/dogfooding.md`).
Accepted defaults:

- **Dev commands never inherit the hosting terminal's instance** (agent): every `just` recipe runs without
  `ZOOKEEPR_SOCKET`, `ZOOKEEPR_TERMINAL_ID`, `ZOOKEEPR_ENV` and `ZOOKEEPR_BIN_DIR`, with every `PATH` entry equal to that
  bin dir removed (`unexport` in the justfile); `ci/win.sh launch` starts the dev app through `ci/dev-launch.ps1`,
  which does the same. Test helpers that start `zookeepr` or `zookeepr-app` without the testkit's cleared environment
  drop them too (`zookeepr_testkit::outside_terminal`). The product keeps preferring an explicit `ZOOKEEPR_SOCKET`
  over `ZOOKEEPR_HOME` (AC-ENV-04); the fix is in what dev tooling passes on. `just dev` builds the `zookeepr` the app
  runs beside it first, and takes `ZK_DEV_HOME` (another dev home) and `ZK_DEV_APP` (a prebuilt app).
- **`core stop` refuses to end the terminal it runs in** (agent): inside a terminal (`ZOOKEEPR_TERMINAL_ID` set) whose
  socket the CLI took from `ZOOKEEPR_SOCKET`, `core stop` exits 1 with `caller_inside` and a hint naming `--force`;
  `--force` stops it. A hand-set `ZOOKEEPR_SOCKET` inside a terminal also needs `--force` (the CLI cannot tell it from
  the inherited one). `core restart` is never refused: the PTY holder keeps every terminal. No prompt: agents run
  without a TTY, and a refusal is the same for both. `install.sh --uninstall --purge` inside a terminal of that install
  (`ZOOKEEPR_BIN_DIR` under its `core/`) is refused without `--force`; `install.ps1 -Uninstall` stops the app first
  (asking when interactive). Both run their `core stop` (and `install.ps1` its hook removal) without the terminal's
  variables, so they reach the installed instance, never the instance of the terminal they run in.
- **One shared session hook, kept while any instance wants it** (agent): the daily driver and a dev build run with
  `ZOOKEEPR_ALLOW_REAL_HOME=1` keep the same hook entry in the same harness config files; it runs the terminal's own
  `zookeepr` (`ZOOKEEPR_BIN_DIR`), whose report goes to the terminal's `ZOOKEEPR_SOCKET`, so each terminal reports to
  its own instance. Each instance using the real home records that it keeps the hook in the user's default state dir,
  `hooks/<instance8>.json` (`$XDG_STATE_HOME` or `~/.local/state`, `%LOCALAPPDATA%` on Windows, plus `zookeepr`),
  naming its home and config dirs; it writes the record on every install and deletes it on opt-out and on
  `zookeepr agent hooks remove` (the uninstall's). Either removes the entry only from config dirs no other record
  keeps; a record whose home is gone is stale. One file lock in that dir (`hooks/lock`) covers an instance's record
  change, keeper check and hook edits, so an opt-out racing another instance's install never removes the entry that
  instance keeps. **Not done**: while
  another instance keeps the entry, the opted-out instance's terminals still run it and report to it; an instance from
  before this rule has no record, so another instance's opt-out may remove its entry until its next core start
  reinstalls it; purging the default instance's state deletes the records too.
- **`just dogfood-check` is the proof** (agent): a canary instance (own home, core, PTY holder, one shell terminal),
  then a unit slice, `just test-int core`, one journey, a dev app launch and the holder audit with the canary
  terminal's variables; the canary must keep its processes, terminal, state and hook files and see no connection
  (its core logs each accepted connection at debug, `zookeepr::ipc::conn`). CI runs it from the test bundles on Linux
  and native Windows.

## Agent decisions (2026-12-21): installer review

- **The Windows uninstall targets the installed instance** (agent; amends User decisions 2026-12-20, AC-PKG-13, 29):
  the instance is what the installed Start-menu shortcut and login entry start: `ZOOKEEPR_HOME`,
  `ZOOKEEPR_STATE_DIR`, `ZOOKEEPR_ALLOW_REAL_HOME` and `ZOOKEEPR_ALLOW_NETWORK` from the user's environment in the
  registry (else the machine's), a relative path against the install dir, never `install.ps1`'s own process
  environment, which in a zookeepr terminal names that terminal's (a dev build's) instance. The native `core stop`,
  the hook removal, the WSL root (the WSL script also unsets what `WSLENV` may carry in), the app the install starts
  and `-Purge` all use it. `-Purge` of an isolated instance deletes its `ZOOKEEPR_HOME` and leaves
  `%APPDATA%\zookeepr` and `%LOCALAPPDATA%\zookeepr` (another instance's) alone; otherwise it deletes those and a
  `ZOOKEEPR_STATE_DIR` of the instance's own. Read at uninstall, not recorded at install, so a home set after
  installing is the one uninstalled, as it is the one the shortcut runs.
- **`install.sh --uninstall --purge --force` finishes detached** (agent; amends Agent decisions 2026-12-20,
  dogfooding): in a terminal of the install, stopping its core hangs that terminal up (SIGHUP, the kill grace's
  SIGKILL, and with systemd the end of the PTY holder's unit and its control group). After removing the links,
  the core stop and the removal run as one worker with `SIGHUP` ignored from before the fork: a transient
  `systemd-run --user` unit where `$XDG_RUNTIME_DIR/systemd/private` exists (the cores' own test), else `setsid`;
  its output goes to `$TMPDIR/zookeepr-uninstall.XXXXXX`, which the installer names before the terminal ends.
- **The Installed apps entry runs the installing script** (agent; amends User decisions 2026-12-20, AC-PKG-27): the
  install writes its own text (the file, the `irm | iex` input or the scriptblock's) as `install.ps1` in the install
  dir, replacing the zip's copy, so an older zip (`-Version`, `-Archive`) never registers an uninstaller without
  `-Quiet` or the entry removal.
- **The one-line installs run the script before any check** (accepted risk; User decisions 2026-12-20, D55):
  `irm | iex` and `curl | bash` execute the installer as downloaded; it verifies the archive against `SHA256SUMS`,
  but nothing verifies the script itself. README documents a download, compare and run alternative; it guards
  against a damaged or swapped download, not a compromised release, since `SHA256SUMS` comes from the same release.
  A trusted digest or signature waits for signing (D55).

## User decisions (2026-12-21): agent exit and resume

- A UI-launched agent that exits successfully leaves the tab open in a login shell in the same directory, clearing
  its agent status and resume records on Windows, WSL and Linux. Nonzero exits keep D41's exited-agent behavior,
  including early-resume backoff.
- If a hand-typed Claude session has no available transcript, restore a shell instead. A dedicated Claude tab with
  a known missing transcript starts a fresh session; an unknown store still lets Claude resolve its own session.
  OSC 7577 keeps its priority.
- Returning to a zsh prompt clears a hand-typed agent's stale status and icon, including when a theme replaces the
  first prompt.

## User decision (2026-12-21): project skills

- `AGENTS.md` loads in every agent session, so it holds only what every task needs, in at most 120 lines. Procedures
  (verifying, writing rules, parallel agents, releasing) are project skills in `.agents/skills/zk-*`, loaded on demand.
- One copy of each skill: omp and Codex read `.agents/skills`, and `.claude/skills` links to it for Claude Code.
  `just agent-docs` checks the budget, the frontmatter, the links and the recipes and paths they name.

## Agent decision (2026-12-21): what the alpha freezes

From the Fable review of the refactoring phase, which the user asked for. An installed alpha is the old side of every later
upgrade, so three things are gates for its tag (ROADMAP Phase 1): terminals that outlive an upgrade use the serving core's
build, old readers tolerate new values, and state files are versioned with fixtures of what the alpha writes. D11's exact
protocol match stays: no N-1 support. Support for several clients at once waits for the browser companion.

## Agent decision (2026-12-21): terminals run the serving core's build

First gate of "what the alpha freezes". Amends where D11's and D22's `ZOOKEEPR_BIN_DIR` points. Amended on
2026-12-22 (below): the directory is `<state>/terminal-bin`, not `<state>/bin`, and its copy refuses what it cannot
hand over.

- A terminal's `ZOOKEEPR_BIN_DIR` and first `PATH` entry are `<state>/bin`, not the versioned dir of the core that
  started it; the session hooks and the injected statusline run the `zookeepr` there.
- `<state>/bin/serving` holds the absolute UTF-8 path of the serving core's executable, replaced atomically by every
  core before it serves. The `zookeepr` beside it hands over to that executable. The copy in `bin` is published once
  and never replaced: Windows cannot overwrite a running exe, and renaming it aside would leave a moment without one.
  The file's format is frozen, because an instance keeps the copy its first core made.
- The version GC keeps the dir the file names.
- Re-running the serving build only after a protocol refusal was rejected: every in-terminal caller would need the
  rule, and `core restart` would still start the old build when the protocol matches.

## Agent decision (2026-12-21): the CI budget counts work, not queues

- `ci/budget.sh` leaves out the time a job waits for a runner (testing/E2E.md §1.3). A nightly started beside a `main` run
  held `int-e2e-linux` in the queue for 210 s and failed it at 688 s, with 478 s of work. The limits stay the same.

## Agent decisions (2026-12-21): commit rules

From the user's request for commit rules "so things like lint do not fail on GitHub", following pstack's `/correct`
(fix recurring mistakes at the highest level that works; pair each rule with its enforcer). The ledger is `docs/RULES.md`.

- **Git hooks** (agent; AC-BUILD-27): `just hooks`, `just install-tools`, `ci/agent.sh new` and other Linux recipes
  install `.githooks/` when no hook path is configured. Pre-commit and pre-merge check staged format, file sizes,
  acceptance ids, byte-exact line endings, and affected workflow changes. Pre-push runs `just precheck`. The hooks
  drop inherited `ZOOKEEPR_*` variables and the terminal's bin directory from `PATH`. `SKIP_ZK_HOOKS=1` skips a
  local run but does not bypass CI.
- **Pre-push parity** (agent): `just precheck` runs lint, traceability, licence, notice, boundary, mutation-scope
  and test-policy checks, plus Linux and Windows clippy. The hook checks the outgoing commit, not changes in
  another branch or uncommitted tracked edits; check out each outgoing commit before pushing it.
  CI remains authoritative for integration and UI tests.
  When CI lint requires actionlint, it also requires shellcheck so `run:` scripts are checked locally and on CI.
- **Acceptance ids** (agent; AC-BUILD-28): `just ac-next AREA` suggests an id above the highest one in the checkout
  and local and remote-tracking branches. A duplicate fails at commit, merge, or CI.
- **Recurring failures** (agent; AC-BUILD-29): `just ci-failures` flags an uncovered failure class that came back after
  a green run. A pull request that stays red until its mistake is fixed made it once; hosting infrastructure failures
  are not actionable, and a class with 15 green runs since its last failure has stopped. The agent that prepares a
  release runs it. Whoever hits a recurring class adds its enforcer and a ledger row in the same PR.
- **No workflow opens or comments on an issue** (user, 2026-12-31: "make sure we don't spam my issues so much"). Until
  then `ci-failures.yml` filed one for each class seen in two runs (14 on 2026-12-21, 45 on 2026-12-28, all for failures
  already fixed), and the nightly run would have for each flaky test. What fails is in the run's summary and reports; an
  issue is for what a person has to decide.
- **Test policy** (agent): unit tests that expect a permission failure need to account for root. Test code may not
  add a literal or constant sleep over 100 ms; existing deliberate exceptions carry a reason beside the code.

## Agent decisions (2026-12-21): tagline

- **The catchphrase is "Agents run wild. You hold the keys."** (agent, from five candidates; user asked for a cheeky
  line in the spirit of "Your client to keep them animals in check"): the landing page's small line under the H1, its
  `<title>`, meta description and `og:description`, and the README line under the logo. The others: "Feed the agents.
  Keep the keys.", "Every agent in its own enclosure.", "The zoo is loud. zookeepr says who is screaming.", "Your
  client to keep the animals in check."

## User direction (2026-12-21): desktop and browser companion

- Keep the native desktop app and plan a browser client that can be hosted on the same machine and used alongside
  it. Both clients use the same zookeepr cores, terminals, projects, worktrees and agent sessions. Do not fork the
  daemon or duplicate its persistence and lifecycle rules for the web.
- Keep the current Cargo workspace. Share the protocol and pure client behavior where there are two actual
  callers; keep GPUI rendering, browser rendering and their platform affordances separate. Add no new crate or
  generic service layer just to anticipate a browser client.
- **Order:** first complete the [cleanup and refactoring phase](ROADMAP.md#phase-1-before-the-first-published-alpha-cleanup-refactoring-and-extensibility),
  so terminal recovery, WSL policy, OS adapters and harness extensions have stable shared contracts. The next release
  attempt waits for it too (user, 2026-12-21, later the same day: `v0.1.0-alpha.1` was never published). An Apple
  Silicon macOS spike and a fake additional harness exercise those seams without changing D3 or the supported
  harness list. Only then start [new feature work](ROADMAP.md#phase-2-after-alpha-new-features) for the browser
  companion and shipping macOS support. [Additional harness support](ROADMAP.md#parallel-workstream-additional-harness-support)
  is a separate workstream that can proceed when its adapter contract is ready; it does not block either phase.
- The browser companion is follow-on direction, not an alpha or v1 release gate. D2 still excludes remoting from v1, and D45's
  same-user local core socket stays unchanged. Start with a single-user loopback companion; private remote
  hosting requires a separate security decision. See [the browser roadmap](ROADMAP.md#browser-companion).
- **One web app for the browser and the phone, no APK or other native app first** (user, 2026-12-25). It follows alpha 7;
  Windows machines as servers come after it. A device signs in by a QR code that zookeepr shows, as Orca pairs a phone,
  and each device's access can be taken back.
- **No cloud** (user, 2026-12-25): no relay, account or server of ours. zookeepr serves the app itself, off until the
  user turns it on. Away from home the user brings an own VPN (Tailscale, WireGuard); the guide says how.
- **What was planned as alpha 7 ships in alpha 6** (user, 2026-12-25): one release instead of two in a day. Where a section of that day
  says "alpha 7", it means alpha 6; the web app is the next one.
- **The page is built with SolidJS and TypeScript** (user, 2026-12-25: "maybe we should use some framework", "ok plan that in"),
  not by hand as in the trial of `spikes/w-web.md`, whose other findings stand: libghostty on the PC sends rows of text, no
  xterm.js. (Agent) Vite builds it into the program, so a user needs nothing; no Tailwind, colours and sizes come from
  `ui-spec.toml`; few packages, pinned, none younger than 7 days.
- **Planned until the user says otherwise before it is built** (agent's proposals, told to him on 2026-12-25): a signed-in phone may
  answer agents; at home without a VPN the page says that it is safe from listeners, not from an attacker in the Wi-Fi;
  notifications through Google's or Apple's service only when he turns them on; it works while the PC runs.

## Scope review (user, 2026-12-14)

The user reviewed every feature the planners added (`docs/research/_scope-audit.md`).

**Kept:**
- Window-title count.
- Per-model weekly windows.
- Manual reordering of projects, worktrees and tabs.
- Tab rename.
- Worktree next/previous keys.
- Hiding chosen distros.
- Fetch before create.
- Warning about unpushed commits on remove.
- `--delete-branch`.
- Project aliases and plain-folder projects.
- CLI verbs for groups, rename and move.
- `agent send` / `agent output`.
- `notify`.
- No focus steal from CLI-created tabs, plus `--focus`.
- Close-tab confirmation.
- Palette as the only menu.
- `config.toml` with Open config, reload on focus and Open logs folder.
- Agent message in tooltips and search.
- Custom Windows titlebar.
- Path completion in Add project.
- Last-used harness preselected in the new-tab chooser.

**Cut:**
- "Jump to most urgent agent" (`Ctrl+Shift+J`).
- Taskbar flash.
- BEL attention.
- Clear status.
- The "no status" tooltip.
- The usage disclosure notice and the usage master switches.
- The `usage show/refresh` CLI.
- Protocol N−1 compatibility.
- The `+N` tab chip.
- MRU `Ctrl+Tab` and the second tab-switch scheme.
- "Send next chord to terminal".
- Theme, icon, font and terminal-feature switches.
- Right-click copy/paste (still out; on a link it opens a menu since 2026-12-29).
- Per-environment shell-integration opt-out.
- `root_override`.
- Writing `branch.<b>.base` into git config, and base ahead/behind.
- `worktree prune`.
- `env list`.
- `agent wait` modes other than turn-end.
- `agent clear`.
- The `ZOOKEEPR_ROOT_PATH` / `ZOOKEEPR_WORKTREE_*` variables.

Cut items get no tasks and no acceptance criteria.

## Remaining open questions

None.

## Agent decision (2026-12-21): the core socket may inherit its ACE

- **AC-WSL-17: `<h>/run` has a protected DACL with explicit ACEs for the current user only, and `core.sock` grants the
  current user only, explicitly or inherited from `<h>/run`** (agent). The socket's only ACE is inherited from the
  protected run directory, which gives the same protection as an explicit one (docs/spikes/e-uds.md).

## User decision (2026-12-22): SSH servers are planned after the alpha

- **Remote servers over SSH are planned for after the first alpha, before the browser companion; Windows machines follow
  Linux servers and start with a spike** (user). D2 still holds for the alpha: no remoting ships in it. (Since 2026-12-24
  they are planned for alpha 6, "Linux servers over SSH".)

## Agent decision (2026-12-22): every nightly test job gates a tag

(agent; tightens the `e2e-gate` of 2026-12-17): besides `e2e-linux-full`, `e2e-windows-full` and `e2e-wsl`, a tag
needs the nightly run's `int-linux-full`, `int-windows-full`, `systemd-linux`, `offline-guard`, `git-matrix` and
`shell-matrix` jobs green for the tagged commit, not `flake-hunt` or `report`. A red int, systemd, offline, git or shell
job blocks the release.

## Agent decision (2026-12-22): the terminals' zookeepr has a directory of its own

(agent; from the reviews of the alpha branch. Amends "terminals run the serving core's build" of 2026-12-21.)

- **The directory is `<state>/terminal-bin`,** a name no install layout uses; `<state>/bin` is never touched. With
  `XDG_STATE_HOME` equal to `XDG_DATA_HOME`, `<state>/bin` was the installer's `bin`. No migration: no release shipped
  the old name.
- **The core only replaces or adopts a `terminal-bin` that is zookeepr's own** (its `serving` file is in it, or it is
  empty). With anything else there it refuses to start, names the path and deletes nothing. It fills a uniquely named
  sibling and renames it into place; what a crashed publish left is removed only when both its name and its content are
  a publish's.
- **Only that copy forwards.** `zookeepr` reads `serving` only in a directory named `terminal-bin` that is private to
  the user, and hands over only to an absolute path of an existing file. An installed or unpacked `zookeepr` never
  reads a `serving` file beside it.
- **The copy never serves a call itself when `serving` names another build it cannot run:** every command prints an
  error naming that path on stderr and exits 3, and a public JSON command also prints the `unavailable` envelope on
  stdout (D43); daemon modes and the hooks' and reporters' verbs write nothing there. The copy is the build that first
  made it, so `core restart` typed in an open terminal would otherwise start an old build as the core.
- **Windows: the program the copy hands over to ends with the copy,** through a kill-on-close job that allows
  breakaway, so a core or keeper it starts still outlives both.

## Agent decision (2026-12-22): distros shown again, and stops that cannot be sent

(agent; from the reviews of the alpha branch. Refines D37 and D12.)

- **A distro a config reload shows again is asked whether it runs** and connected only on a positive answer. Hidden,
  nothing watched it: the state found at app start does not count, and a failed query never boots it. Until the answer
  it is drawn stopped.
- **The rail draws an environment connected only while its core has welcomed the app's link.**
- **Quit and stop all terminals never waits for a stop that was not sent:** that environment counts as not stopped,
  and the app stays open.

## Agent decision (2026-12-22): a start or an uninstall never guesses about programs that may run

(agent; from the second review of the alpha branch. Amends "PTY holder now" and D55.)

- **A PTY holder that may live and cannot be taken over fails the core's start,** with an error naming it, before
  anything is written: no welcome, a failed thread, an unreadable record, or a holder still listening under the run
  dir of the last start (`XDG_RUNTIME_DIR` differs). Only a refused or missing socket says a holder is gone. A held
  program that cannot be adopted stays in its holder and fails the start too. Going ahead would mark those terminals
  lost and run their programs a second time. For the run dir check, `core.json` records `run_dir`; it is part of what
  the alpha writes as version 1 (no release wrote a `core.json` fixture without it).
- **Uninstall is refused in a terminal of the core it would stop,** told by that terminal's socket as well as by its
  `ZOOKEEPR_BIN_DIR`, on Windows too (no `--force` there: run it from Settings › Apps).
- **The app quits before its core is stopped,** or it starts the core again. On Linux there is no request to quit it:
  `install.sh --uninstall` is refused while it runs, and `--force` ends it with SIGTERM. Windows keeps asking first
  when it can, then ends it.

## Agent decision (2026-12-22): a running instance keeps its run dir, and installs from an administrator's shell

(agent; from the third review of the alpha branch. Amends D45 and D55.)

- **While a core or a PTY holder runs, its instance stays in the run dir it was started with** (`core.json.run_dir`,
  if it still passes the owner and mode check), whatever `XDG_RUNTIME_DIR` says now. A WSL distro whose user session was
  not up at the first launch, `su`, or a login without a runtime dir would otherwise look for the core elsewhere, find
  none, and be kept from starting one by `core.lock`. `ZOOKEEPR_SOCKET` and `ZOOKEEPR_HOME` stay exact. The start's own
  refusal to leave holders behind stays, for a core whose socket was named.
- **`install.sh --uninstall` removes nothing while `core.lock` is held** after its `core stop`.
- **`install.ps1` does not start the app from an administrator's PowerShell;** it says to use the Start menu. The app
  would be elevated, and its core refuses to run (D45). Starting it with normal rights from there would need the
  desktop shell's help, which is not worth it for one click.
- **The terminals' `zookeepr` never takes itself for another build** when the OS does not tell it its own path, and on
  Windows runs the serving build without a job when the caller's job allows none inside it.

## User decisions (2026-12-22)

- **Release notes are short** **[user]**: they start with "In short", at most six plain bullets, then one line per change
  (AC-BUILD-30, AC-PKG-06). Changes collect as one file each in `changes/`, so parallel branches never conflict in
  `CHANGELOG.md` (agent). The test report is no longer part of the notes; a pre-release still says what was not tested.
- **Claude usage stays as it is** **[user]**: status line first, plus polling with the saved login, on by default as in Orca
  (confirms D48, D50, D51). Checked 2026-12-22: https://code.claude.com/docs/en/legal-and-compliance says developers may not
  "collect, store, or intermediate" Claude sign-ins, and `/api/oauth/usage` is undocumented, so this is a grey area; no
  report of a ban for reading usage was found. `[usage.claude] poll = false` stops it, the reload button included. The
  alternative, asking the installed Claude Code (`IDEAS.md`), was tried and not taken.
- **The keyboard scrolls the visible terminal** (extends D29). `Ctrl+Shift+PageUp`/`PageDown` by a page,
  `Ctrl+Shift+Home`/`End` to the top and bottom; `Previous prompt` and `Next prompt` (OSC 133) are palette actions
  without a chord. On the alternate screen there is no scrollback, so the program scrolls itself: it gets the plain
  `PageUp`, `PageDown`, `Ctrl+Home` or `Ctrl+End`, which fullscreen Claude Code and omp scroll by (first built to do
  nothing there; the user found it broken in the test version, 2026-12-22). Prompt jumps do nothing there. Rebinding
  or `"none"` under `[keys]` gives the program the chord itself. (agent) A page is the height less one line,
  at least one. A program that tracks the mouse gets the wheel but not these chords: they scroll the scrollback and
  send nothing, the only way to read it there. The selection stays. Prompt marks are not part of a repaint, so the
  jumps reach the prompts written since the terminal was last attached.
- **A dev build is recognizable** (amends D30 for such an instance, D52). An app running with its own
  `ZOOKEEPR_HOME` (`just dev`, `ci/win.sh launch`) puts `DEV · ` before its window title, `zookeepr DEV` in the tray,
  a mark on the tray icon and `DEV` in the panel head after the environment name. An installed app in its normal home
  never does. Single instance and notifications are unchanged. On Windows the taskbar icon is marked too **[user]**: the
  app icon inverted, built into the program by `just build-win` only (agent), so it goes by the build, not the home.
  (agent) The tray mark is the normal mark cut out of a
  solid tile, in the same white or black; the label uses the secondary text role. The app's own start decides it,
  so test harnesses with isolated homes are unmarked.
- **Problems in `config.toml` show in the window** **[user]** (AC-CONFIG-01 to 06; amends D52): a banner under the tabs in
  the dress of AC-STATE-20 names the first one with its line, what is wrong and what applies instead, then `+N more`, with
  `Open config` and `Dismiss`. It goes when the file is right; dismissed, only a different problem brings it back.
  - A wrong value falls back alone, to the value in force before; only a file that does not parse keeps everything.
  - A file that is unusable when the app starts sends no `core.settings` and leaves start at login alone. Once fixed, all
    of it applies.
  - A saved change applies while the window has focus: the file's folders are watched while a window is open (inotify,
    `FindFirstChangeNotificationW`), no timer runs while the file rests (D15). Tray-only nothing is watched, as before.
  - `[log] level` works, for `app.log` and also on a reload; `ZOOKEEPR_LOG` wins over it.
  - Details (agent): a clash of two shortcuts the user wrote is a problem too; one of his own that takes another action's
    default is none (his has it, and lines we show as examples stay quiet; 2026-12-30). Numbers have
    limits (`font_size` 6 to 96), `line_height` stays clamped; the folder rests 100 ms before the file is read; a file that
    is gone or empty counts only on a focus or `Reload config`, since an editor may be saving; the banner's text wraps
    instead of being cut; `core.log` does not follow `[log] level`.
- **A settings page** **[user]** (AC-CONFIG-07 to 16, AC-RAIL-15; amends D9, D26, D29, D47, D52 and PLAN's non-goals): the
  rail's gear opens it in the work column, in the terminal's place, no longer the palette with three actions. Every key of
  `config.toml` is on it in sections, with what it does, its default and a reset; the config file, Agents, the errors
  and the logs folder open from it. `config.toml` stays the only store and can be edited by hand as before.
  - Categories at the side, and a search (user, 2026-12-23: "why can't I search settings?"; the row of links under the title
    "looks bad. That feels like categories and not actions, maybe on the side?"). The sections are categories in a list at
    the page's left, one in view at a time; a search field above it finds settings of all of them. The row of links is
    gone: what it opened are rows with a button in the category where they belong.
  - Details (agent, 2026-12-23): `Config file` is the last row of General, `Agents page` the first of Agents, `Errors` and
    `Logs folder` the last of Log. Opened again, also after the window was closed, the page starts at the category last
    shown, until the app ends. The list is one Tab stop and its arrows show the next category at once. The search matches
    as the project filter does, by title, explanation, category and a shortcut's keys; while it finds something no category
    is marked, and choosing one ends it. A row it found stays while a change made there takes the text out of it. What is
    not saved, and a key with a new problem, bring their category into view, the latter not while the user types,
    records or searches: the banner names the problem anyway. Escape first empties the search, wherever the focus is.
    Where a row's controls would no longer fit beside its name, the list is a wrapping line above the rows.
  - A change writes its own key and keeps every other byte; the file is read again first; the write is atomic, goes behind a
    symbolic link and keeps the permissions. A file that does not parse is never written: the page is read-only and says why.
  - Shortcuts are recorded by pressing them, only those D29 allows; a clash names the other action and saves nothing.
  - `[usage.claude] poll` says that it asks Anthropic with the saved Claude login; its default stays on.
  - Details (agent): `toml_edit` says where a key stands and the text is cut there, since printing its document would change
    line endings; what was written is read again, and refused when more than the one key changed. The page is not modal and
    goes when a tab, a worktree or an environment is shown; results under it do not count as seen. `Open settings`
    (`settings.open`) is a palette action without a default chord. `Reset` shows while the value is not the default or is
    wrong. Memory is in MiB. Leaving a field saves a right value. A clash is refused, not swapped: the other action is set
    to `None` first (since 2026-12-27: its shortcut is removed first).
  - What a control asks for is worked out on the file as it is at the write, and again when another program saves in
    between, also while Windows waits for one that holds the file (agent): hiding a distro changes the list as it is then,
    a clash of shortcuts is looked for there, and an edit from outside applies even when the page's own is refused. Distros
    in `hidden` match in any case, as in the rail. The first one hidden goes below the comments in an empty list. The write
    stays on the UI thread: a program that holds the file can keep it waiting for 195 ms, which is rare and costs less
    than a queue of edits behind the page.
  - (agent) One answer to "which terminal does the user see" (`ui/root/view.rs`) decides what counts as seen and which
    tab raises no notification. A tab under the settings page, the Agents page or the error list is not seen: they stand
    in its place or over most of it. Dialogs, the palette and the popovers leave it readable, so it is. `app.view` goes out
    once a change of place is complete, never for a tab on the way. A click on a notification closes the Agents page and
    the error list, which would hide the tab it opens.
  - (agent) A value being typed is saved when the page goes for any reason, a chord or the closed window too, like leaving
    its field. When it cannot be saved then, the notice bar says why.
  - (agent) Taking an item out of a list keeps the comments between it and its neighbours: one about the next item must
    not go, and one about the item itself on the same line then stays too.

## User decisions (2026-12-22): mark as unread, quiet helpers

(user; amends D30, D39, D44 and D53's `workspace.json`.)

- **Mark as unread.** An agent whose latest turn ended done or failed, and was seen, can be marked unread: palette
  action `agent.mark_unread` (`Mark as unread`, no default chord) on the focused Attention or Agents row, else on
  the visible tab's agent. It returns to Attention and the badges, and stays until its tab is left and entered
  again, also while its tab is still the visible one. A new turn ends the mark. Marking raises no notification.
  The core owns it, as it owns "seen": `agent.mark_unread {id}` (`conflict` while there is no finished turn), and
  the mark survives a core restart. (agent) The mark is `seen_gen` behind `completion_gen`; only a mark made on
  the app's visible tab is stored besides (`unread_hold`). "Left" is an `app.view` that no longer shows the tab
  (another tab or environment, or the window closed to the tray); losing and regaining focus is not. A core
  without the feature (`welcome.features`) is not offered the action.
- **Quiet helpers.** `agent spawn --quiet`: no notification when that agent's turn is done; blocked and failed
  still notify, and Attention, badges, the Agents list and `agent wait` are unchanged. The flag is on the
  terminal's record, survives a restart and a resume, and `agent list` shows `quiet: true`. (agent) It goes when
  the agent quits to a shell.
- (agent) Both are `workspace.json` fields, so the file is version 3: an older core refuses it and leaves it
  untouched (PLAN §State files).
- **WSL distros installed or unregistered while the app runs appear in or leave the rail** **[user]** (a new one no longer appears: it is behind `+`, 2026-12-29, "A distro is added by the user"), without a
  restart and without being booted by the check (D37). The app watches the registration
  (`HKCU\…\Lxss`) with a registry change notification, which costs nothing while idle (D15) (agent). A new distro
  behaves as one a config reload shows again: asked whether it runs, connected only on a positive answer. A gone one
  takes its cached tree, tabs and agent rows with it; its `envs/` file stays on disk, unused, and a name registered
  again has a new GUID and starts empty (agent). Registrations still installing or uninstalling are not listed, also
  at app start. One whose first-run setup of `wsl --install` has not ended is listed stopped and asked once the setup
  ends, so its core is never started as root (agent); the app's start does not connect it either, and a start asked for
  by hand only says so.
- **Uninstall finds the session hook in the user's own folders** **[user]**: run from a terminal that names another
  `CODEX_HOME` (Orca does), `zookeepr agent hooks remove` and the uninstall left the hook in the user's real Codex
  folder and said nothing. An instance's record (`hooks/<instance8>.json`, same version) now keeps every folder it put
  the hook into, those of earlier starts while the hook is still there; a removal (the opt-out too) covers those, the
  current ones and the harnesses' default ones, and names each folder it changed, could not change, or left to another
  instance; a folder it could not change stays on record for the next run (agent). A read-only config file is not
  rewritten, at install or removal (agent).
- **One provider per usage popover, with bars** **[user]** (amends D51, AC-USAGE-01 to 13): a provider's rail icon
  opens its popover alone (icon, name, age, ↻, then account and windows; no "Usage" title); another icon switches to it,
  the same one closes it. Each window has a 4 px bar: `colors.line` track, `muted` fill below 80 %, the blocked colour
  from 80 %, the error colour from 90 %; an error shows no bar; no animation. With `[usage] show_remaining` bars and
  numbers show what is left, in the tone of the used share (agent: the account gets its own line; the rail, its tooltip
  and short line follow `show_remaining` too, which nothing did before). AC-USAGE-14, 15.
- **Tab tooltip** **[user]**: hovering a tab (not its glyph or close button) shows the whole title, cleaned as in the
  strip but cut at 200 characters, over `project › worktree`; the strip is unchanged (agent: wraps at 360 px).
  AC-TABS-28.
- **One search on top, the filter at its list** **[user]** (amends D26, D30b; AC-PANEL-03, AC-PANEL-45, AC-PANEL-46,
  AC-RAIL-20, AC-PAL-15 to 19, AC-PAL-27). The row on top of the panel reads `Search everything` and opens the one search
  over the open tabs, projects and worktrees of every environment; "Go to project…" and "Go to session…" are gone as
  separate modes. The action id stays `session.goto`; `project.goto` is removed. The project filter is a line under the
  Projects header, opened from the header's glyph or with `Ctrl+Shift+S` (since 2026-12-24). The rail's magnifier stands on top of the rail,
  only while the panel is hidden. The mockups are not redrawn. Details (agent):
  - Order: rows the query names (a tab's title or harness, a project's or worktree's name, alias or branch), then tabs
    found only by their place or message; within each, tabs by recency, then projects, each followed by its worktrees.
    A project's name does not list all its worktrees, and a folder project is one row.
  - Choosing a project or worktree of a stopped distro asks to start it first, as a tab there does; Go to project only
    showed the cached tree.
  - The filter line shows while it has focus or a text; left empty in any way, a palette opened from it included, it
    closes. A second click on the glyph closes an empty line and never drops a text. The glyph is not repeated in it.
  - The search row is drawn once any environment has a project or a tab; the very first run keeps its plain empty panel
    (R16) and has no magnifier either.
  - The Attention `+N` entry opens the search listing the items not shown; typing searches everything.
  - A click on the search row leaves the focus in the terminal, so Escape goes back there.
- **Terminals on Windows do not inherit `PSModulePath`** (agent; amends D22). Started from PowerShell 7, as the one-line
  install does, the app passed that version's module path to every program: Windows PowerShell then found neither
  `Get-FileHash` nor a PSReadLine it can load, so zookeepr's prompt marks failed there too.
- **Skill and session hook are one thing** **[user]** (amends D47, "Harness session hooks, installed automatically" of
  2026-12-19 and AC-PANEL-34 to 41). An agent has one setup: the skill, with which it can use zookeepr commands, and the
  session hook, with which one typed by hand comes back after a restart. The `Agents` page has one row per harness found
  in each environment, with one status and one action. Install writes both parts, Remove takes both and removed stays
  removed, a set-up agent follows the running build at the core's start, and an edited skill is never overwritten while
  its hook is still updated. "Install all" (now `Set up all`, see the words below) covers every connected
  environment, starts no distro, and says what it did, skipped and why. Nothing is written before the user agrees, once: `Set up your agents?` with Install all, Choose and
  Not now names both uses. An install of alpha 2 keeps its hooks and is asked the same once.
  AC-SKILL-22 to 27, AC-PANEL-48 to 52. Details (agent):
  - The core keeps the choice in `setup.json` of its state dir: the answer, what was offered, and per harness and per
    skill root whether it is set up or removed. What it does not list was never chosen, so it is left as it is. A newer
    build's record is not changed; the page shows the state and refuses a change.
  - `setup.status`, `setup.install`, `setup.remove` and `setup.answer` are new on the wire, listed as `setup.status` in
    `welcome.features`. With an alpha 2 core the page shows the two skill folders under a line that says so, nothing is
    offered for it, and `Set up all` skips it.
  - The question is asked while no connected environment was ever answered for, only with a window and with nothing else
    open; it covers every environment connected then. What appears later (an environment, a harness) is offered in a bar
    above the terminal with the same three answers. `Not now` holds until the page is opened.
  - An environment whose core cannot tell its setup is not waited for; the others are offered without it.
  - Its focus starts on `Choose`, which writes nothing, so a key meant for the terminal agrees to nothing. Escape and a
    click beside it are `Not now`.
  - A setup with a part missing reads `Setup outdated` with a line that says what is missing. A hook that another
    instance keeps in a shared config folder is not this one's: the row reads `Not set up` and says so.
  - Install creates the config folder of a harness that is on `PATH` but never ran. A file of a set-up agent that was
    deleted by hand comes back at the core's next start; Remove is the way to take it away.
  - `[resume] harness_hooks = false` still means no hooks at all: the setup is then the skill alone, and the page says so.
    The bar then names no restart (`copy.setup_bar_no_hooks`), like the question.
  - `zookeepr skill install|remove` act on the skill alone, and that choice holds across restarts.
    `zookeepr agent hooks remove` (the uninstaller's) takes the whole setup but an edited skill, and the record, so a
    reinstall asks again.
  - Without `ZOOKEEPR_HOME` Claude Code's skill folder follows the login shell's `CLAUDE_CONFIG_DIR`, as its hook does.
    `setup.json` keeps every such folder, so Remove and the uninstall find the skill of an earlier start too.
  - "Install all" puts a setup an earlier build completed on record without writing it, so it follows the running build
    too. Installing one harness by name decides nothing for the others.
- **Agent versions and updates in one place** **[user]** (amends D44, D50 and `docs/security.md`; AC-AGENT-51 to 53,
  AC-CLI-46, AC-SEC-18, AC-PERSIST-29). Each environment's core reads the installed version of every harness, asks its
  publisher for the newest one, and runs the harness's own updater when the user asks (`agent.versions`, `agent.update`,
  `zookeepr agent update`). It never replaces a harness's files itself.
  - One table entry per harness (`Spec::updates`): the published source, the settings file that names its channel, the
    updater's arguments. `None`: neither check nor update. The source is the one the harness's updater reads
    (`docs/research/agents.md` §Updates), so nothing is offered that the updater does not install.
  - The check is on by default (`[agents] check_updates`, user): one HTTPS request per installed harness, at most daily,
    without anything about the user. An app that shows the environment starts it; there is no timer, and no stopped
    distro is started for it. (agent) A publisher that did not answer is asked again after an hour at the earliest; the
    last answer stays. With the key off nothing is asked, by `--check` neither, and an update still runs; (agent) an
    answer from before does not count then, neither for a row nor for what `--all` leaves alone.
  - **No update while an agent of that harness runs in that environment**, typed ones included; the answer names the
    terminals. (Since 2026-12-23 the Agents page can end idle ones, update and bring them back: "Agents are updated before
    their sessions come back".) (agent) One zookeepr cannot see (outside its terminals, or typed, started by `node`, and reporting neither
    status nor session) does not count.
  - (agent) A spawn, `worktree create --agent` and `agent resume` **fail** with `busy` while their harness is updated
    instead of waiting: an update may take ten minutes, a caller gives up after ten seconds, and the agent would then
    start when nobody expects it. An automatic resume has no caller: it waits, without counting as a failed attempt.
  - (agent) A changed version is an update, whatever the exit code; an unchanged one is an error when a newer version is
    published or the updater failed. An updater has 10 min, no terminal and no input, and all it started ends with it.
    `--all` leaves alone what the day's answer calls current; a named harness always runs its updater.
  - (agent) While a harness is updated its `--version` is not run, since that starts the files being replaced: it is
    told as it was last read, with `updating`. An update waits for the reads already under way.
  - An install of root or a package manager is recognised from the resolved path and gets the command as text; when in
    doubt, text. (agent) That is outcome `manual` and not a failure (exit 0). When one update failed or was refused, the
    envelope is the error with the rows beside it in `result` (exit 1). New error code `update_failed`.
  - On the Agents page a row shows the version behind the harness's name, `Update` beside it, and `Update agents` stands
    beside `Set up all` (AC-PANEL-53 to 56). Details (agent, 2026-12-23):
    - **The setup's words speak of the setup only.** Beside a version, `Codex 0.179.0 · Not installed` contradicted itself
      and `Update` stood twice in one row for two things. The states are `Set up`, `Not set up`, `Setup outdated`, `Edited
      by you` and `Setup failed`; the actions `Set up`, `Update setup` and `Remove`. The user's "Install all" is the same
      function under a clearer word: `Set up all` on the page, the question and the bar, `Set up all agents` in the palette
      and the settings. `Update` and `Update agents` are the versions'. CLI, wire and action ids keep their names.
    - **The button names what it updates** (user, 2026-12-23: "why is there an update all even though the skills are
      installed"). Next to agents that are set up, `Update all` read as an update of the setup. It is `Update agents`: the
      programs. It is there only while one of them is behind or being updated.
    - **What `Set up all` did does not stay for ever** (user, 2026-12-23: "the message is not going away"). (agent,
      2026-12-23) A line that names neither a failure nor something skipped goes after 6 s, on the page and in the notice
      bar. Any other stays: on the page until something else is started there, in the bar until it is dismissed, like
      other notices with something to read. `Copy` starts nothing, so the line stays while a command is copied. The page
      takes its line with it when it closes. The 6 s run only while the line is there (D15).
    - The setup keeps the row's one framed button; `Update` is a word without a frame next to the version it changes. It
      comes after the setup's action in the keyboard walk, so an answer that arrives late never moves the focus.
    - **What a core told under another preference is void** the moment `harness_hooks` or `[agents] check_updates` changes,
      an answer still on its way too. The open question closes unanswered and is asked anew from the core's next status;
      the page's rows offer nothing until then. The question also closes, unanswered, when an environment that was
      answered for joins: the bar then offers what is left.
    - **A core that is asked to restart into the app's build counts as starting** on the page and for `Set up all`, since
      it takes no request yet. The page reads it once it serves, also when it was busy and stays as it is.
    - `Update` is not offered while an agent of the harness is known to run that zookeepr cannot bring back: the row names
      those terminals by their titles instead, and what helps (2026-12-23). With others it is `Update and resume` (2026-12-23). The open page reads the versions again when an agent starts or ends. It compares the terminals' records
      with what they were when it asked, not with the answer: the core also finds agents typed into a shell that report
      no status, which no record shows. Such an agent's end shows when the page opens again.
    - The app asks one core for one update after the other, because two updaters may use one package manager; the later
      rows read `Waiting…`, and the versions are read again once, after the last one. An update asked for
      elsewhere (the CLI) is followed by reading the versions every 5 s, only while it runs and the page is open: its end
      or closing the page ends that, and nothing else reads them on a timer.
    - A failure stays on the row until the next try, also when the page was closed meanwhile, and when the updater left
      no harness behind: the row then has the state `Unknown` and no action. A success is said until the page opens
      again. The updater's last lines are in the tooltip.
    - The page closes with its window when the app goes to the tray, as the settings do: open, it would answer the setup
      question of an environment that connects meanwhile.
    - The core's warning about a version that is too old no longer names the CLI command: the page has its button, and
      `core.log` still names it.
    - The page now fits the smallest window: narrower than its 736 px it puts a row's status and action below the name.
- **Update notice** **[user]** (amends D55, D50's network rule and `docs/security.md`; AC-PKG-30 to 32, AC-PKG-08,
  AC-RAIL-24, AC-STATE-27). The app asks GitHub for the newest release at its start and every hour (2026-12-24; a day before), shows a newer one
  on the rail until it runs (never as a notification, user, 2026-12-25), with the release's "In short" and **Update now**.
  Nothing is installed without that click; after an update the app shows "In short" once. `[app] check_updates = false`
  (`Check for updates` on the settings page) turns the check, and with it the notice, off.
  - (When it asks, and what: amended by "The update check every hour and by hand", 2026-12-24.) The request is a plain `GET` of the public release list with `User-Agent: zookeepr/<version>`: no account, no id,
    nothing about the machine. It is silent when it fails. The next one is 24 hours after the last answer: one timer, no
    polling in between (D15). (agent) A window that gains focus asks as well when the last check failed at least 5 minutes
    ago (an app started at login is often there before the network) or the timer slept through the day. A pre-release
    is offered only to a pre-release.
  - An instance with its own `ZOOKEEPR_HOME` never asks, unless `ZOOKEEPR_UPDATE_URL` names a server (tests, trying a
    release before it is published); that variable also replaces GitHub for an installed app.
  - **What `SHA256SUMS` proves.** It comes from the same release as the files, so it catches a damaged or incomplete
    download, not a release published by somebody else. An update trusts the GitHub account as the first install did; a
    signature waits for signing (D55).
  - (agent) **The release's own installer does the work** (`install.sh --update DIR`, `install.ps1 -Update DIR`), as in an
    update by hand, so there is one place that knows the layout. The app only downloads and checks, through
    `zookeepr app-update check|fetch` (hidden): the HTTP client stays in the `zookeepr` crate (D14).
  - (agent) **Linux installs before the app quits**: running files can be replaced, so a failure shows in the window that
    asked, and the app then restarts itself. `install.sh` now copies every file beside its target first and renames them
    only once all are there, so a full disk leaves the old version whole; an update also refuses programs that do not
    start on this system. The replaced files keep a second name until the last rename, the manifest's, and are put back
    when one fails.
  - (agent) **Windows installs after the app has quit**: `install.ps1` checks and unpacks the release while the app is
    open, waits for it to quit, swaps the folder, and starts the app that is there then, the old one after a failure,
    which shows the reason. It runs as text, not as a script file, so an execution policy that forbids those does not
    leave the user without an app.
  - (agent) **Whatever step fails, a version that works is installed and runs again.** On Windows the new programs must
    answer `--version` before the app is told to quit, and the old folder is deleted only after the new app has run for
    10 seconds or was quit; one that ends with an error in that time is an update that failed. A shortcut or Installed
    apps entry that cannot be written fails the update too, instead of leaving half of a new version. If the old folder
    cannot be put back, the app starts from where it is. A report that cannot be written does not keep the app closed.
    An app whose window does not open ends with exit code 1, so Windows takes it back. Linux replaces the files while the
    app is open and keeps no old version, so `install.sh --update` asks first: on a display it runs the new app's
    `--smoke`, which shows its window for one frame.
  - (agent) **The updater deletes only a folder it made**: the download goes to `update` in the state dir, which may be a
    folder of the user's (`ZOOKEEPR_STATE_DIR`). The file `.zookeepr-update` in it says it is ours. With a foreign
    `update` there, an update fails and says so. `install.ps1` leaves its reason in the folder it was given, but marks
    only an empty one.
  - (agent) **Only an installation one of our installers made is replaced**: `install.sh`'s manifest, and on Windows a new
    `install-options.json` in the install dir with the Start-menu folder and registry root it used, which an update keeps.
    Everything else (a package, an unpacked archive, a folder without write access) gets the install command to copy.
  - (agent) The notice's memory (the release found, the version told, the version whose "In short" was seen) is in
    `ui.json`, so it stays visible offline. A release withdrawn from GitHub goes at the next check. The running version's
    own release stays until there is a newer one: a new version that ran for a moment may be taken back, and the old one
    then says why on that release's card. A first install shows no
    "In short"; neither does the first version with this feature.
  - (agent) "In short" and the reason of a failed update open the card on their own, without the focus, and only while
    nothing else is open: `Set up your agents?` and the card take turns. With the check off there is no "In short", also
    not one found before, and turning the check on again brings none back.
- **The window buttons have no tooltips** **[user, 2026-12-23]** (amends R15 for `tabs.ctl:*`). Over maximize Windows opens
  its snap layouts, and the tooltip lay on top of them. Minimize and close lose theirs too (agent), on Linux as well: the
  three signs are known. The names stay for screen readers.
- **The UI suite's time goes down by doing less, not by a larger budget** (agent). The recipes build the workspace crates
  with `opt-level = 1`, FakeCore seeds its environments side by side, element lookups read no pixels, and
  AC-A11Y-06 has one case per keyboard path. `--test-threads` stays 4: with 8, cases exceeded `max_test_ms` on a busy
  machine. A real core's test home ends its processes with `core stop`, which also ends the PTY holders of a core the
  case killed.

## Agent decision (2026-12-22): how errors are kept, shown and reported

(agent; carries out "Errors are seen and can be worked through" of the Alpha 3 roadmap. Amends D43, D44, D53 and
`docs/security.md`.)

- **`zookeepr errors` prints text**, like `skill`: it is read, by a user or an agent. `--json` gives the envelope;
  failures always do. It reads the state files itself, so it also works when the core is what is broken, and starts none.
  `--clear` goes through a running core, which then tells the app.
- **Two files, one per writer**: `errors.json` (core) and `app-errors.json` (app). Every change is a read and an atomic
  write under `errors.lock`, as the CLI and, in a distro, the core change the app's file too. At most 100 errors of 300
  characters each.
- **What is kept is a short allowlist**: the event's message and the few fields zookeepr itself fills with a reason
  (`err`, `error`, `problem`, `step`, `ended`), then cleaned: paths, addresses, quoted values, long tokens and the account
  name go. Text of git, an agent, another program or the user is logged as `detail`, which is never kept and is cut from
  the shown log lines. A list of what to remove would miss the next secret; this one has to name what may stay.
- **The files are not trusted when they are printed.** Any process of the user can write them, so control and hidden
  characters go and each text is cut to 300 characters when they are read, and when `errors.app` stores the app's, which
  only an app connection may send. The core does not clean the app's text of secrets a second time: the app did, and a
  second pass would take out what stands for the first one's finds (`<state>/core.json`).
- **Equal** means the same message; numbers of six digits and more (times, process ids) may differ.
- **A refusal is no error.** A dirty worktree or a busy agent is a warning in the log and a notice in the window. An
  `internal` answer, or any failure of what the app does on its own, is an error. One already told in a notice is in the
  list but raises no count.
- **A crash** is a run whose note is still in `app-errors.json` at the next start, in the same login session and build. A
  shutdown, a logout or an update that ends the app is therefore none. A panic also says where it was.
- **The count is its own button above the gear**, there only while something is new, so the gear keeps its one meaning. A
  look at the list marks its errors seen, and that is stored. Without a new error the settings page and the palette
  lead to the list.
- **The WSL side**: the Windows app sends its errors to the core of each connected distro, else an agent in WSL would
  only ever see half of them. Clearing the list there empties the app's own. A distro that cannot keep its copy is a
  warning: as an error it would be sent to that distro at once, and refused again.
- **A report is a prefilled URL** of at most 2000 bytes, which Windows can still open; a longer text is cut. It does not
  name the distro.
- **`print_stderr` and `print_stdout` of clippy** keep the app from printing instead of logging; a rule of our own in
  `ci/test-policy.py` would say the same.
- **A dev build or a test leaves the installed app's notification entry alone** (agent, 2026-12-23; amends D28a). The
  Windows registration of the AppUserModelID is one per user, and every instance wrote its own icon path there; a deleted
  test home left the installed app's notifications without an icon. An instance with its own `ZOOKEEPR_HOME` now writes it
  only where none is, and sends its icon with each notification.

## Agent decision (2026-12-23): what the cores send costs only what it changes

(agent, 2026-12-23; carries out findings 1 to 3 of the performance review of alpha 3. Amends D53 and PLAN §Atomic writes for
the app's own files.)

- **The window is drawn again only for what it shows.** A record or status that arrives equal is no update, a list or view
  that would draw the same asks for no frame, and the lists are rebuilt once per batch of events. `activity`, the output of
  hidden tabs and the titles of tabs in other worktrees draw nothing.
- **Output of the visible terminal is parsed with its batch** when the terminal was quiet for a frame's time, for at most
  the 6 ms of one turn, so the one frame that follows shows it. In a flow of output, and for what is left, it waits for turns
  of its own as before, and input and painting come between two batches. A typed key asks for no frame unless it ends a
  selection or leaves the scrollback: that frame came before the echo and held it up.
- **`ui.json` and `envs/*.json` are written off the UI thread**, one writer at a time for each file, always the newest state.
  A renamed distro keeps its registration and so its file: the new name takes over the writer and what it had not written yet.
  Quitting and the restart into an update write what is left on the UI thread, after a write still under way.
- **A snapshot waits up to 60 s for what the next start does not need**: a tab's title, status, directory and last activity,
  which the core tells again on connect. Everything else in it (projects, worktrees, tabs, whether a terminal runs, its
  harness) is still written within 400 ms and takes the waiting changes with it. Losing the core, closing to the tray and
  quitting write at once, so only a crash of the app loses anything: at most that minute of titles and statuses, seen only
  while a core does not answer. These writes hold the newest status, also one the strip was still to show (AC-STAT-13).
- **Cached agents are old news until the core has listed its terminals**: listed projects alone say nothing about them. Until
  then none is in Attention or counted on the rail and in the title, and a jump to a tab waits.

## Without a project the hidden panel leaves a way on (user report, 2026-12-23)

With no project and the panel hidden the window was black, and the button that shows the panel was missing. The button
now stands in the strip without a worktree name too, and while the panel is hidden the work column says `No projects added.`
with `Add project…` (agent). With the panel shown it stays black, as the user chose on 2026-12-14. The settings row of the
Agents page names the skill and the session hook, so that a search for "skill" finds it (user: "where is the skills in
settings now?").

**A line between the usage and the buttons below it** (user, 2026-12-23): the usage tells something, the gear, the update and
the errors are pressed. It stands in the space that was there, so nothing moves.

## Links and find in the terminal (user, 2026-12-23)

The user moved both into alpha 4 (user, 2026-12-23); they leave "Deferred past v1". Acceptance: AC-TERM-14 to 21.

**Ctrl+click opens a link** (user, 2026-12-22): "Holding Ctrl over an address underlines it, a click opens it in the
browser: OSC 8 links and plain URLs, also across wrapped rows, `http` and `https` only." Whatever program runs, also one
that has the mouse, and a link whose text shows another address tells its target first (user, 2026-12-23).

**A link shows that it is one before Ctrl is held** (user, 2026-12-24; amends the sentence above): the pointer over it underlines
it, with the hint `Ctrl+click to open`. Only Ctrl+click opens it, a plain click stays the terminal's or the program's, and
the pointer becomes the hand only with Ctrl. Where the address must be told, the same tooltip tells the address and the hint.
Hovering costs no redraw within one link or over plain text and does not flicker under heavy output. There is no hint while
text is selected or a button is down. A program that has the mouse still gets its moves.

- **The hint and the address are the same with Ctrl and without** (agent, 2026-12-24), so pressing Ctrl over a shown hint
  changes the pointer and nothing else, and the address was told before the hand that opens it appears.
- **Ctrl alone opens no hint** (agent, 2026-12-24, review): where none shows, Ctrl underlines the link and brings the hand,
  as before. Ctrl+C with the pointer parked on an address would put a tooltip over the prompt each time. Only a pointer
  that moves onto a link shows the hint; a link that has to tell its address tells it however it was found.
- **Output alone shows no hint** (agent, 2026-12-24). Without Ctrl a link appears when the pointer moves onto it, and stays
  while each frame shows the same link in the same place. When output puts something else under a resting pointer, the
  hint goes and waits for the next move: a log full of addresses that runs by would flash at every frame otherwise. With
  Ctrl held the link under the pointer follows the output, as before, without a hint.
- **What ends the hint** (agent, 2026-12-24): any press, the click that opens included until its release; typing, as it ends every
  hover in the app; the pointer leaving the terminal or the window; something opening over the terminal.
- **The tooltip stands above a link near the bottom of the window** (agent, 2026-12-24): moved up into the window it would cover
  the link, and prompts and status lines are down there.

- **What tells its address** (agent, 2026-12-23): every OSC 8 link whose text is not its address, `PR #212` as well as
  `https://good.example`, and an address that goes on out of view or under the find line. Guessing which text looks like
  an address would be the hole. Only a lone slash after the host makes no difference. A long address is cut after its
  host, never in it.
- **A click opens what the screen shows** (agent, 2026-12-23, review): the link the last frame underlined, with its
  tooltip. Output not painted yet, or held back by synchronized output, neither opens nor changes a link; a click before
  the first such frame opens nothing, and the next one does. The link and its tooltip are read from the painted frame
  and stay with it while the frame is held. Text the user cannot see there is no part of an address: concealed, or under a
  contrast of 2:1 in the colours it is painted with, whichever way the program set them. Our darkest text, faint
  `#6b6b6b`, has just more.
- **What is painted over a cell counts too** (agent, 2026-12-24, review): the selection, the marks of find and a block
  cursor. While anything floats over the terminal, or text is composed in it, every address tells itself.
- **Ctrl alone opens** (agent, 2026-12-23). Shift selects over a program that has the mouse, and AltGr is Ctrl+Alt on Windows.
  The program gets every other click.
- **What does not open** (agent, 2026-12-23): another scheme, also when the text of that link shows an `https` address; an
  address with a name before its host (`https://good.example@evil.example`), a quote, a backslash, white space or a hidden
  character; an OSC 8 one that is not encoded; one over 4096 bytes. The browser gets the address as one argument through
  the way the error page's report opens, never through a shell.
- **Rows a program broke by itself are not joined** (agent, 2026-12-23), only soft-wrapped ones: joining by guess could open
  an address nobody wrote. Where the program sets OSC 8, every piece carries the whole address.

**Find in the terminal** (user, 2026-12-22): one line over the terminal steps through matches in the screen and the history.
Large histories never block typing; a full-screen program has no history, so its screen is searched and the line says so
(user, 2026-12-23).

- **`Ctrl+Shift+F` finds, `Ctrl+Shift+S` filters the projects** (user, 2026-12-24; extends D29, amends D30b), as in Windows
  Terminal and GNOME Terminal. No release had find on `Ctrl+Shift+S`; the filter had `Ctrl+Shift+F` up to alpha 4. Both can be rebound; an entry in
  `[keys]` for either wins over the other's default (agent: the other then has no shortcut until it is given one, and stays
  in the palette). `Ctrl+F` and `Ctrl+S` stay the program's. In the palette it is `Find in terminal`.
- **Typing marks, Enter moves** (agent, 2026-12-23). `Enter` goes up to older output, where a search from the prompt looks;
  `Shift+Enter` comes back. The count starts at the newest match.
- **Two buttons and the arrow keys** (user, 2026-12-24). An up and a down button beside the count step to the older and the newer
  match, with tooltips that name the keys, disabled without matches and reachable by keyboard. In the field `Up` and `Down`
  do the same, beside `Enter` and `Shift+Enter`. A click on a button keeps the focus in the field.
  - (agent, 2026-12-24) `Tab` goes from the field to the buttons; a disabled one is no stop. On a button `Enter` and `Space` press
    it, the arrows step as in the field, and `Escape` closes the line. A click takes the focus from nowhere, so with the
    focus in the terminal it stays there.
- **The line covers a corner, not a row of its own** (agent, 2026-12-23): taking a row would resize the program, and agents
  redraw everything then. At the very top of the history a match under that corner stays covered until the line closes.
- **libghostty's search, owned by the terminal it searches** (agent, 2026-12-23), so it cannot outlive it. One page of rows
  is read per turn; at 50,000 matches it stops and the count ends in `+`, since every frame with new output checks every
  match found. Output that brings 50,000 more starts the search over, and the match stepped to is let go. Of a full-screen
  program only its screen is read, never the history behind it. It compares bytes: `a` finds `A`, but `ü` does not find `Ü`.

## Agents are updated before their sessions come back (user decisions, 2026-12-22 and 2026-12-23)

Amends D41 and "Agent versions and updates in one place" (2026-12-22). AC-RESUME-37, AC-RESUME-38, AC-AGENT-54, AC-PANEL-57,
AC-MODAL-39, AC-STATE-28; E2E-37.

- **Ask before the restore** (user, 2026-12-22). After a restart of the PC no agent runs, the safe moment to update. When lost
  sessions are about to resume and a stored check says that their harness has a newer version, the app asks once per start:
  `Update and resume` or `Resume without updating`, the Agents page's words (user, 2026-12-23), naming harnesses, versions and
  environments. The sessions then come back as always.
  - **Only the agents of such a harness wait** (user, 2026-12-22). Shells and all other agents start at once, and the start
    never waits for the network. (agent, 2026-12-23) The versions read last are kept with the published ones
    (`agent-versions.json`, version 2), so a core whose harnesses are current runs and asks nothing. When the store says that
    one is outdated, its `--version` is read in the background first: an update made elsewhere asks nothing either.
  - **A setting** (user, 2026-12-22): `[agents] update_before_resume = "ask"`, `"always"` or `"never"`.
  - **Every way out ends in resumed sessions** (user, 2026-12-22): declined, failed, hanging past its 10 minutes, no app, the
    app closed while it asks, the core restarted or killed at any point. No session is lost, resumed twice, or resumed while its
    updater replaces the program.
  - (agent, 2026-12-23) No app for 15 s: they resume without updating. While one is attached the question has no time limit,
    also in the tray without a window: an answer the user did not give must not be guessed, and everything else runs. An app
    that cannot ask (alpha 3) sends no `update_before_resume`, and its core then never waits. `always` updates without an app.
  - (agent, 2026-12-23) One question covers all environments. It waits at most 8 s for one that is still starting, and for
    the versions a connected core still reads (`checking`, each at most 10 s), so an answer is not followed by another
    question. It never
    opens over something else that is open, follows what changes while it is open, and closes unanswered when nothing waits any
    more. Escape and a click beside it mean `Resume without updating`, which is focused at first: a stray key ends no wait
    with a download.
  - (agent, 2026-12-23) Resuming a session by hand while it waits starts it; `agent resume --all` answers "without
    updating", also for a question still to come.
  - (agent, 2026-12-23, reviews of alpha 4) **The answer is for the lost sessions alone.** Each round has a number, which no other core gives out, and a word
    names the round and what it is (`update`, `resume`, `cancel`, `read`; `start` begins one from the Agents page). One that
    comes after its round is over does nothing: before, a late yes began an update that ends open sessions, which nobody had
    been asked about. If an agent of the harness runs again when the update would begin, it is not ended and not waited for:
    the update is not done, the others come back, and the user is told why. The Agents page can then end it, after saying so.
- **Update with sessions open** (user, 2026-12-22). For a harness whose agents are all idle or done, `Update and resume` on
  the Agents page ends them, updates, and resumes them in the same tabs. The row says how many (user, 2026-12-23). A working
  or blocked agent is never interrupted: the update waits for it, says for whom, and `Cancel` calls it off.
  - (agent, 2026-12-23) All of them must have been idle for 5 s, right after the click as well as after a wait: an agent that
    stops for a moment between two tool calls is not done.
  - (agent, 2026-12-23) A wait ends after 10 minutes, or as soon as no app is attached: nobody expects its end much later. The
    same holds up to the moment the first session ends, also when an agent begins to work again just then. No session has
    ended then, and the row says why the update was not done.
  - (agent, 2026-12-23) The row says before the click what is lost: unsent text, earlier output, and for an agent typed into a
    shell whatever else runs in that tab, since its shell starts anew too. There is no second question.
  - (agent, 2026-12-23) Once the updater runs there is no `Cancel`, and the row says that the sessions come back when
    it ends and that the updater is stopped after 10 minutes (reading the version before and after comes on top). npm, pnpm and bun replace a package in place, and Claude Code, Codex, omp and Pi can all be installed so:
    an updater stopped half-way can leave no program to resume with.
  - (agent, 2026-12-23) Nothing is ended that zookeepr could not bring back: an agent without a known session (but see the
    next point), or one that does not tell what it does, keeps the update from starting. The row names the tabs that stand in the way, no others, and
    what helps: a message, which gives a new agent its session, or closing the tab. Whether it comes back is the
    resume's own answer (`resume/returns.rs` asks `resume/plan.rs` as if it were lost now, then for its transcript): a Claude
    session without a transcript, a worktree that is gone, a session two shells hold and `[resume] enabled = false` all keep it
    open, and so does a shell that could not start a typed agent again. It is asked when the page reads, and again at the
    moment each one ends, while nothing it reports can change the answer.
  - (agent, 2026-12-24; proposed to the user) **An agent nobody has written to yet does not stand in the way.** It has no
    session to come back to, so it ends with the others and a new, empty one of its harness takes its place, in the same tab
    and folder and with the user's flags; the row names it (`“notes” starts empty.`). Only when zookeepr is sure
    (`resume/returns.rs`): it started the agent with a session id of its own and that session's file is not there; no turn of
    the agent ever began (it only rested, or asked something first, as Claude Code does about a new folder); its hook named
    no other session (`/clear`, `/resume`); and it was started without a prompt
    and with no flags but those that `agent/harness/claude.rs` lists as opening an empty session. A missing file alone proves
    nothing: it may have been deleted or be kept elsewhere.
    - Everything else stands in the way as before, with the same row text: no session id (Codex, until it has told one), an
      agent that works or asks, and every agent typed into a shell: zookeepr does not record the words it was started with,
      and a typed one without its session comes back as a shell (user, 2026-12-21). A spawned agent whose file cannot be
      looked at still comes back with its id, and omp and Pi with theirs, which they open or create.
    - One that gets its first message between the click and its end is a used one: the update waits for it, also in the moment
      in which it works and its session is not written yet, and it comes back with that session. Nothing notes that it
      starts empty: its record keeps the old id, and the file is looked for again when it starts, by whichever core does.
    - Every fresh start of such a tab, after a loss too, repeats the user's flags. They are taken from the recorded launch;
      the program and all that zookeepr adds still come from the harness table (D41).
  - (agent, 2026-12-23) All sessions of the harness in that environment end, because agents may share files or a helper
    process (omp does): replacing them under one that runs breaks it. `Update agents` never ends a session.
  - (agent, 2026-12-23) `zookeepr agent update` still refuses while sessions are open and says where to update instead: an
    agent that ran it would end itself with the others.
- **How no session is lost or doubled** (agent, 2026-12-23). The core decides everything in one state machine
  (`agent/update/rounds.rs`); the app only asks and shows. Before a session is ended, `workspace.json` says on disk that it is to
  be resumed, so a core killed at any later point finds it as a lost one. The updater's process is recorded before it may run
  (`agent-versions.json`). A core that finds the updater of the one before it alive starts nothing of that harness until it
  ends or its 10 minutes are over; then it is stopped, and once nothing of it runs any more the sessions resume. It was that
  start's update, so nobody is asked again, whether or not it installed anything, and however early it ends.
  **An updater is its session**, the processes it started that did not leave it. That is what is waited for and stopped:
  npm, `claude update` and the others replace files in the foreground, and what leaves the session has made itself a daemon,
  as it would from a terminal. While the updater lives, everything in its session is its own, since a session is
  joined by birth alone. Once it is gone, its number may name somebody else's session, so only a process with its mark
  (`ZOOKEEPR_UPDATER` in the environment) is stopped; one without is left alone and, after the 10 minutes, no longer waited
  for. A core that
  stops while it waits keeps the record for the next one, and one that cannot write the record (a file of a newer build) runs
  no updater. On Windows the updater ends with its core, so nothing is recorded.
- **One harness once per environment, different ones at the same time** (user, 2026-12-22); each harness's sessions come back
  when its own update is done. `Update agents` still takes turns, as before.
- **A failure is said once** (agent, 2026-12-23): in the notice bar with its reason, or on the row when the page is open, where
  it stays until the next try. The sessions are back on the installed version by then.

## The tray menu tells what is going on (user, 2026-12-22)

Amends D12, AC-TRAY-02 and AC-TRAY-20: the menu held only Open, Quit and Quit and stop all (AC-TRAY-28 to AC-TRAY-31).

- **Top to bottom** (user, 2026-12-22): the agents that need the user, at most three, longest waiting first, then `+N more`,
  each with its name, project and worktree; a click opens that tab, as a toast does. One line of counts, such as
  `3 working · 1 done`. One line with each provider's tightest limit (`Claude 42 % · Codex 82 %`) from the readings already
  there: opening the menu asks nobody. Then Open zookeepr, Settings and `Update to <version>…` when there is one, then
  `Quit (terminals keep running)` and `Quit and stop all terminals (N)`, so the difference is in the words (one `Quit zookeepr
  (stops terminals)` since 2026-12-26).
- **The icon** gets a small mark while an agent needs the user, and its tooltip the counts (user, 2026-12-22). Agents of every
  connected environment count, as the rail's badges do. Never by a timer; names follow the rule for hidden characters.
- **An agent's name is its program's**, as in a toast's last line: `Claude Code · zookeepr › ui-mockups` (agent, 2026-12-23).
  Outside every project the folder stands for both. Each of the three names is cut at 32 characters.
- **Agents that wait for the answer to "Update agents before they resume?"** are the first row, `2 agents wait for your
  answer` (agent, 2026-12-23; AC-TRAY-32). They need the user as a blocked one does, so they put the dot on the icon and
  come first in the tooltip; before, the menu called them `resuming`, which nobody has to do anything about. It is one row
  for all, since one question asks about all. A click opens the window and closes what covers the question there (a page,
  a palette, the update card). The question about the agents' setup closes unanswered, waits while sessions wait for this
  one, and comes back after its answer. Once answered they count as `resuming`.
- **Idle agents are not mentioned** (agent, 2026-12-23): they are the normal state, the rail does not count them either, and with
  only idle agents there is no line. An agent that is coming back counts as `resuming`. The blocked ones, unseen errors
  included, are the rows above the line, so only the tooltip counts them: `zookeepr · 2 blocked · 3 working · 1 done`.
- **The limits are those of the environment shown last**, as on the rail (D49), and follow `show_remaining`. A provider in error
  has no number and is left out (agent, 2026-12-23).
- **`+N more` opens the window**, whose Attention section lists them all. `Update to <version>…` opens the update card and does
  not start the update: that ends the app, and the card says what is new. Settings from the tray closes a palette or dialog
  that is open in the window as Cancel, as going to another environment does (agent, 2026-12-23). A question about the
  agents (their setup, their update before they resume) closes unanswered and is asked again once the page closes: over the
  page it would take its keys (agent, 2026-12-23).
- **N is the number of running terminals** of the connected environments, which are what the item stops; without one the item
  has no number (agent, 2026-12-23).
- **The mark is a dot in `status.blocked.color`** in the top left corner, the one the Huddle leaves free (agent, 2026-12-23;
  amends D28a and AC-TRAY-07 for the dot alone). First it had the icon's own white or black, but at 16 px, the size of a
  taskbar at 100 %, it read as a part of the elephant. The rail shows the same state in the same colour, and the tooltip and
  the menu say it in words, so colour is not alone. It is 4/16 of the icon wide, so that at 16 px the animals keep every
  pixel, with at least one whole pixel of clear ground on every side. On the dev build's tile that ground is cut out of the
  tile: amber on a white tile is hard to see.
- **What costs something** (agent, 2026-12-23): the menu's text is made again with the lists it is read from, and handed to the
  icon only when a row, a count or the dot differs. Windows makes the menu itself when it is opened; Linux announces what
  changed and the desktop reads it when it needs it. A row keeps its id as long as its tab is there, so a click in a menu
  that was open while the agents changed opens the tab it named.
- **Sharp at every scale** (agent, 2026-12-23): the Windows tray thread is per-monitor DPI aware, so the system draws the menu
  at the taskbar's scale, and the icon is the shipped raster of that size (16, 20, 24 or 32 px; one in between is shrunk from
  the next larger). Before, it was the 16 px mark stretched.

## An unseen result outlives a resume (agent, 2026-12-23)

Amends D39 and "Agent decisions (2026-12-20): status of an agent that is gone" (AC-AGENT-55, AC-AGENT-09, AC-RESUME-30).

- **A finished or failed turn nobody has seen stays what the tab shows** when its session comes back, after an update with
  open sessions, a restart of the PC or `agent resume`. The program that comes back reports `idle`, which says that it runs,
  not that somebody looked. Before, that report took the mark away and the tab left Attention.
- **It ends as before**: it is seen, or the agent works again. A turn interrupted since shows idle, as D39 says. After it was
  seen it can be marked unread again, also when the agent has come back meanwhile.
- **Its age stays that of the result**, so Attention keeps its order.
- **It is told once.** A notification needs a new result; the `idle` of a program that comes back is none.
- **In a shell tab** the result stays only when the agent (or the program of an OSC 7577 record) comes back in it: its session
  shows what it did. A shell that comes back alone has nothing left to see and still starts without a status, also when
  it was to bring its agent back and could not (its launch file not written, a shell that cannot run it).

## Agent decision (2026-12-23): ConPTY 1.25

(user, 2026-12-23: newer versions of the libraries; the rest agent, 2026-12-23. Amends D20.)

- **1.25.261221001 of Windows Terminal v1.25.3551.0 replaces 1.24.260710001.** 1.25.261218001, three days older and still
  the newest on nuget.org, is not taken: its Terminal release was withdrawn from the Store for its AVX instructions.
- **Checked against a second source.** The nupkg has the hash GitHub's release API states, `OpenConsole.exe` is
  byte-identical to the one in the release's Terminal zip, and both files carry a valid Microsoft signature. The licence texts
  are the same.
- **What changes for a terminal**: the console host asks for the cursor's real place after a resize and after a sequence it
  does not know, so programs using the console API (PowerShell) no longer draw at an old one; the start does not wait for the DA1
  answer; scrolling through the console API and newlines after LNM are translated correctly; a wide character at a narrow edge no
  longer hangs the host. Flags stay 0. Kitty keyboard sequences are not translated by the host under ConPTY.
- **What it costs**: PowerShell waits for one more answer of the core per line that holds an unknown sequence such as OSC 7501
  (about 0.1 ms). A core that does not answer delays that line by up to 0.5 s.
- Every native suite passes on both, and start, echo, memory and throughput are the same (`docs/spikes/c-conpty.md`,
  "1.24 against 1.25").
- **A new pin reaches an existing Windows build.** `ci/fetch.ps1` kept the dates of the nupkg, older than the last build, so cargo
  left the previous host beside the binaries and tests ran on it. The unpacked files now get the current date.

## Agent decision (2026-12-23): TLS on aws-lc

(user, 2026-12-23: newer versions of the libraries; the rest agent, 2026-12-23. Amends D51.)

- **`rustls` 0.23.49 with the aws-lc-rs provider and `ureq` 3.6.0** replace 0.23.46 with ring and 3.5.0. rustls deprecated its
  ring provider for lacking post-quantum key exchange; aws-lc offers X25519MLKEM768 first. ureq also keeps the deadline now
  while it connects through a proxy.
- **Unchanged**: the hard-coded hosts, no redirects, the `User-Agent`, the size and time limits, and certificates checked by the
  platform's verifier. Both shipped binaries reach the hosts of D51 and refuse a self-signed, expired, wrong-name and
  untrusted-root certificate as before.
- **aws-lc is built small** (`opt-level = "s"` for `aws-lc-sys` alone, which upstream turns into `OPENSSL_SMALL` without AVX-512).
  The full build adds 2.27 MB to the Linux core, more than it is worth for a few requests an hour. Development builds use the
  same setting, so the tests run the code that ships.

  | | ring | aws-lc, full | aws-lc, small |
  |---|---|---|---|
  | Linux core (musl) | 10.08 MB | 12.36 MB | 10.83 MB |
  | Windows core, as packaged | 9.15 MB | not built | 9.58 MB |

- **No new build tool.** The musl core builds through `zig cc` and the Windows one with MSVC on machines without CMake and NASM: the
  crate compiles with `cc`, and rustls turns on its prebuilt NASM objects, which on Windows keep the AVX-512 code.
- **AWS-LC's licence ships as its own file**: `cargo-about` puts only templates without the authors into the notices.
- **What would change this**: a build that needs CMake or NASM after an update, or a core more than about 2 MB larger than with ring.
- **No other dependency goes.** Without ring the core holds one `getrandom` less. The other duplicates come through GPUI. clap's
  colours would save 8 KB and eight crates, but they set the headings of `--help` in bold.

## Leftovers of the alpha 3 reviews in the core (agent, 2026-12-23)

(The user put the two roadmap items into alpha 4, 2026-12-23; the details are the agent's. Amends "PTY holder now", D53's
`workspace.json`, "what the cores send costs only what it changes" and AC-PERSIST-17.)

- **Each terminal has its own way out of the PTY holder.** Its output is kept once, in its tail, with the position up to
  which the core was given it; its reader takes no lock another terminal takes, but for a moment when it had nothing under
  way. The holder's one writer sends the terminals in turn, at most 4 KiB each. One that had nothing to send goes before
  the round, once, so what a shell prints never waits behind a flood, and no flood can stop the round that way. Answers
  (`written`, `spawned`, `stored`) go before any output.
  - Measured on a quiet machine: with 8 floods an echo's p95 fell from 5.2 to 3.0 ms and its p50 from 1.7 to 0.8 ms; with
    0 and 1 floods it is as before, with 4 within the spread, and the throughput is no lower. What is left is the CPU: every hop is a thread that has to
    be scheduled among the floods.
  - A terminal's reader waits when the core is 256 KiB behind with it, alone; before, all waited at 4 MiB together.
  - The core gives **credit** (`credit`, and `window` in `hello`): a terminal it parses slower than the terminal prints gets
    no turn past 256 KiB, so the core's one reader of the socket never waits for one terminal. The wire keeps version 1: a
    holder of alpha 3 ignores both, and a core of alpha 3, which names no window, is sent everything as before.
  - About 32 KiB wait in the socket (Unix; Windows keeps its default), since what is in there comes in order.
  - A handover seals each terminal's rest and end before `bye`; a new core gets the tail and what comes after it. Nothing is
    lost or doubled in either (AC-CORE-62).
- **`workspace.json` is not rewritten for what an agent says while it works.** A change of its message alone (and the `seq`
  that counts it) waits up to 60 s, and goes along with any other write and with a clean end. Everything else in a status is
  written within 400 ms as before: the word, what it waits for, a result, whether it was seen, the reason and the time. A
  core that crashes needs them: resume orders by the time, and a `done` counts as a result only after another word. The
  document is neither copied nor serialized for a status any more, only once a write is due. No schema change.
  - **One rule: `workspace.json` holds what the core accepted, or a deadline runs for it**, whatever fails or races. The
    writer keeps that deadline and no bytes; they are made from the model when they are written, so no copy can miss a
    change. A write that fails or never happens puts the deadline back. So does a refused durable change; when its bytes
    may have reached the file before it failed, the file is written again with what the core kept. The timer is armed as
    the model's lock is released, for every caller alike.
  - Not taken: statuses in a file of their own without `fsync`. A reboot would then lose results of the last minute.
- **A save writes only the snapshots whose own time has come** (`envs/*.json`): each environment has its own time, and a save
  of `ui.json` or of another environment no longer takes along what may wait 60 s. Losing a core, closing to the tray and
  quitting still write everything.
- **A core that refuses the confirmed `Restart core`** is as it was before the click: the banner offers it again with the
  terminals it has now, and it gets the settings and the view it missed. One that is stopping refuses without counts; its end
  reconnects.
- **A native core of another protocol cannot tell whether the user was asked** about the agents' setup, so the question of
  the other environments does not wait for it (AC-PANEL-48).
- **An updater that fails and leaves no harness behind** takes the row's version and its Update away at once, not when the
  last queued update ended. One that leaves the old version can be tried again.
- **The notification icon** (Windows) is registered anew by any instance when the registered file is gone. An instance with
  its own `ZOOKEEPR_HOME` leaves one that works; the installed app may have such a home too, set for the whole user.
- **An updater's last lines** stand in the order they were read. The two pipes are read side by side so that a line of one
  never lands inside the other's, and what was printed on both within a moment may change places. One pipe for both would
  keep the order and mix half lines, which also hides less: a secret is known by the name before it.
- **A child left suspended when its parent is killed** (Windows) stays possible in the app alone. What the core and the PTY
  holder start is born in their own kill-on-close job and ends with them, also before it has a job of its own. The app cannot
  have such a job: a browser it opens would end with it. Starting its bridges unsuspended would not help, because Windows
  itself starts every process suspended inside `CreateProcessW` and a parent killed there leaves the same. Only
  `PROC_THREAD_ATTRIBUTE_JOB_LIST` closes it: about 150 lines of `CreateProcessW` in the app's `win_job.rs` (pipes, quoting,
  environment block, an own child type), or std's `spawn_with_attributes` once it is stable.

## Quit and stop all terminals says what ends, and it comes back (user, 2026-12-24)

(There is one Quit since 2026-12-26, which asks less: "One Quit, which stops and comes back". What is said here of how a stop
comes back still holds.)

Amends D12, D41 and the copy of 2026-12-14. AC-MODAL-40, AC-RESUME-39, AC-TRAY-03, AC-CORE-43. The user had picked the item where
he wanted `Quit`, confirmed, and his agents did not come back: the dialog only said that every terminal stops.

- **The dialog says what is at stake** (user, 2026-12-24): how many agents and how many other terminals end, which agents
  work, that agents come back with their conversation at the next start, and that everything else running in a terminal is
  lost. The counts are those of the connected environments and follow what changes while it is open.
- **It offers the harmless way out** (user, 2026-12-24): `Cancel`, which has the focus, `Quit, keep them running`, which is the
  plain Quit, and `Stop all terminals`.
- **What it stopped comes back at the next start** (user, 2026-12-24), by the rules that hold after a restart of the PC (D41):
  the same tabs, agents with their session, hand-typed ones inside their shell, shells as shells, `[resume]` and the question
  about updates respected. `zookeepr core stop` (until 2026-12-26), the uninstallers, a tab the user closes and an agent he ends stay as they
  are: nothing of theirs comes back by itself.
- **How** (agent, 2026-12-24): the app sends `core.stop {resume: true}`, a field added to the frozen envelope. Its core records
  the terminals as `lost` instead of `stopped{user}` before it answers, then ends them and their PTY holders. `lost` is what a
  restart of the PC leaves, so no second set of rules exists, and an older core that reads such a file resumes too. A core
  killed before it ended them leaves programs whose records are `lost`: the next one ends those first, as before.
- **On Windows too, the next core waits for a program it has just ended** (agent, 2026-12-24): up to 2 s, by its pid and start time,
  as on Linux. Before, it relied on the kill-on-close job, which ends a program with its holder, but this holder lives on and gives a
  program half a second to end by itself: its session could run twice for that long.
- **No promise that is not kept** (agent, 2026-12-24). A core that knows the field says so (`core.stop.resume` in `features`). An
  agent is counted as coming back only with such a core, with `[resume] enabled`, and when zookeepr knows its session (one typed
  into a shell without the agents' setup has none). Otherwise the dialog says that the agents do not come back by themselves, or
  how many do. An older core ignores the field and stops as it always did; an older app sends none, and nothing comes back.
- **Without a running terminal it does not ask** (agent, 2026-12-24): nothing would be lost, so it quits and stops the cores
  at once, from the tray without opening a window. When the last terminal ends while the dialog is open, it stays and says so.
- **A core that has not listed its terminals yet** makes the counts unknown: the dialog then keeps the sentence it had. So it
  does while the only one is still being connected. Beside connected ones, one that is not connected yet is not counted, since
  it is not stopped either.

## Questions and dialogs are always found (agent, 2026-12-24)

- **One place opens what waits.** The question about updates and the one about the setup wait while something covers the
  window. The root now looks at that after each change of its own and opens them when nothing covers it any more. The
  single ways to close something do not know of it; the usage popover and the Edit modal had been forgotten.
- **"Quit and stop all terminals" in the tray raises an open window** like every other row that shows something: its question
  opened unseen in a minimized one.
- **Dialogs and the Edit modal fit the smallest window** (349 × 360): they were 420 px wide in any window, which cut their
  buttons off. They keep their width where there is room; buttons that do not fit take a second line in the same order.
  The Edit modal is also higher than such a window, so its rows scroll between the title and the buttons. The usage popover and
  the update card (320 px beside the rail) become narrower as well.
- **The Agents page under an older core** (alpha 3 and 4 do not tell which sessions come back) says where the harness runs and
  names "Restart core", which the bar above the terminal offers; without that offer it says to quit the agent, as alpha 4
  did. It had claimed that no agent had a session.

## An agent tab comes back with the conversation it showed last (user, 2026-12-24)

(The user approved it after the last review before alpha 5; the details are the agent's. Amends D41 and "Harness session hooks,
installed automatically" (2026-12-19), which decided the same for agents typed into a shell. AC-RESUME-40, AC-RESUME-07, AC-RESUME-35, AC-AGENT-54.)

- **After `/clear` or `/resume` a tab comes back with what it showed**, not with the conversation it was started with, after a
  restart of the PC, a lost PTY holder, "Quit and stop all terminals", `Update and resume` and the manual `Resume` alike. It holds
  for every harness whose hook reports the session: Claude Code, Codex, omp and Pi.
- **The same record and the same checks as for a typed agent** (agent): `agent.report_session` stores `typed_agent` on the agent
  tab's record once it shows another session than its own, and it is validated again before anything is launched. The session's id
  goes on the record's `kind` too, in the same write ("Older and newer cores" below); the flags of the launch are found in the
  recorded launch itself. `agent/typed.rs` (`session`) is the one place
  that says which session a tab has; the resume plan, the update rounds, the duplicate guards, `agent resume` and `agent list` ask it. The resume argv is the
  harness table's; omp and Pi get the file their hook named, since `--session-id` takes only ids like zookeepr's.
- **An OSC 7577 record still wins** (2026-12-20). When it names another Codex thread than the hook did, what the hook said is over.
- **A reported session whose file is not there starts a new, empty one** (agent), with the user's flags where AC-RESUME-35
  repeats them. That is what the tab showed: nobody had written to it. The left
  conversation is not brought back in its place: the user might go on in it by mistake, and `/resume` still
  lists it. A file that cannot be looked at (no permission, a drive that is away) is no missing one: the harness is asked to resume it, and
  a failure is retried and then shown, as ever.
  - `Update and resume` still does not end a tab that was cleared and not written to since, and names it: a missing file alone does not prove that
    nothing was written.
- **What Claude Code does** (agent; 2.1.357 run without a login in a config dir of its own, against a stand-in for its API):
  - After `/clear` the file is there at once, and `--resume` opens it, empty as it was. A session started and never written to
    has none and is refused, as before.
  - A conversation of another worktree chosen in `/resume`, or one moved with `/cd`, stays in or goes to **that** folder's directory
    under `projects/`, while the hook names the file it would have in the tab's folder, which is not there. `--resume <id>` finds it from
    the tab's folder all the same. So a file that is not where it was named is looked for in the other
    folders' directories before the session counts as empty, for a shown session, for a tab's own and for one typed into a shell; the tab still
    starts in its own folder. A conversation of an unrelated project cannot be chosen in `/resume`: it copies a `cd` command instead.
  - `--resume <id>` is refused for a session whose file is there in one case only: copies of it in two or more unrelated folders and none
    in the tab's repository. Claude Code makes no such copies itself, so nothing is done about it: the tab says `Could not resume`.
- **One conversation comes back in one tab** (agent). When several show it, the one used last gets it. Another agent tab ends
  `stopped{session_open}` with `Resume`, `Shell` and `Close tab`, and keeps its record; another shell comes back alone, as
  before. Not taken: the conversation it was started with, which it did not show, or an empty one, which would lose its record.
  - The same holds against tabs that run or are about to: a retry, a lost holder and `Resume` open nothing a second time, and `Resume`
    names the terminal that has it. Two shells in which the user typed the same resume are left as they are (2026-12-19).
- **An agent inside the agent does not change the tab** (agent): a `claude -p` that Claude Code runs in its shell inherits the
  terminal and runs the same hook. The tab's own agent starts up once, with zookeepr's id, so a `startup` report with another id is
  refused. One that resumes a session inside another agent is not told apart: Claude Code gives its hooks nothing that would.
- **Older and newer cores** (agent): a record of 0.1.0-alpha.4 has no reported session and resumes the one it was started with; so does
  an agent that was cleared under that core, until its next report. That version ignores the report on an agent tab but resumes the id
  on its `kind`, so it goes on with what the tab showed. When it puts another id there, the report is over: it counts only while both name one session.
  - Not taken: a new field that the older core would drop with its first write. alpha.4 refuses a `workspace.json` with a field it does not
    know (D53) and would not start at all.
  - Left as it is: an id that is no UUID cannot go on the `kind` (alpha.4 would refuse it), so such a report stays valid after that core went
    on. Claude Code, Codex and omp use UUIDs. Two tabs that show one conversation both open it under alpha.4, which has no guard for it.
- **`zookeepr core stop --no-resume` without a core** (agent; the flag is of 2026-12-26) marks what the next start would bring back as `stopped{user}`: after "Quit and
  stop all terminals", and so after an uninstall and a reinstall, nothing comes back by itself (AC-RESUME-07). That covers records a
  crash or a reboot left as `running` too. It holds `spawn.lock` and `core.lock` meanwhile, as a launcher and a core do: it waits up to 15 s for a
  core that starts or still ends, and stops one that serves by then. It starts none, and the answer and exit code stay
  (`no core is running`, 3), which the uninstallers read. Where no core ever ran it creates nothing. When it cannot change the records
  (a newer build's), it says on a line of its own that the next start may bring terminals back, and both uninstallers pass that on.

## Windows programs of WSL terminals outlive the app (user report, 2026-12-24)

(The user reported that `explorer.exe`, `code` or `Start-Process` from a WSL terminal ends when the app quits or updates; the
details are the agent's. Amends D7 and D10; AC-WSL-60.)

- **Cause**: `WSL_INTEROP` names the session whose `wsl.exe` starts a distro's Windows programs. The core inherited the one of
  the app's bridge, so everything started in a terminal was born in the app's kill-on-close job.
- **A core and a PTY holder get `WSL_INTEROP=/run/WSL/1_interop`**, the server of the distro's own init, which the keeper uses
  already (D7). It is set in one place, the environment of everything started detached (`detach::daemon_env`); terminals,
  agents, updaters and git inherit it. Such a program is a child of WSL's `wslhost.exe`. Input, output, exit code, folder,
  window and Ctrl+C are as before.
- **Where that socket is missing or refuses a connection**, the caller's value stays: programs start, and end with the app as
  before. A server that accepts and then starts nothing is not noticed here; the keeper goes the same way, and the terminals then
  say that they are not durable. With and without systemd the path is the same (a link to `2_interop` with it).
- **Interop off, and WSL1**: nothing is set where the caller has no `WSL_INTEROP`, since that is how the core knows that interop
  is off (D7), and the init's socket exists there all the same. WSL1 has no such variable and ignores it when set: there a
  Windows program still ends with the app.
- **An elevated `wsl.exe`** is a session like any other: a core started from it, or a terminal opened from it, does not start
  Windows programs with its rights. They get the rights of whatever started the WSL VM, as for every process that uses the
  init's server (read in WSL's source, not tried). So with a VM first started by an elevated program they are elevated; the
  server is open to every process of the distro, so zookeepr opens nothing new there.
- **What still ends such a program**: the end of the WSL VM (`wsl --shutdown`, or its idle stop after the last distro stopped),
  because WSL keeps `wslhost.exe` in a kill-on-close job of the VM that allows no breakaway. Not the end of one distro. A
  program started there also has the Windows environment of the VM's start: a `PATH` changed later shows after the next one.
- **Terminals already running keep their old variable** until they are closed, also across the update: what they start still ends
  with the app whose bridge started their core. Once that app is gone, so is its socket, and WSL itself goes to the init's.
  A terminal opened after the core restarted has the new variable.

## Linux servers over SSH (user and agent, 2026-12-24)

(The user: Linux servers over SSH come in alpha 6, and work starts now. Everything below is the agent's, 2026-12-24, and the
user sees it before alpha 6. Amends D2, D7, D9, D10, D11, D14 and D45. Proof and measurements: `docs/spikes/f-ssh.md`.)

- **An environment can be a Linux x86_64 server**, id `ssh:<key>`. The key is the entry's name in `config.toml`
  (`[servers.<key>]`): 1 to 32 of `a-z`, `0-9` and `-`, made once and never changed, so a new address or name keeps its order,
  selection and snapshot. `[shell]` is not sent to a server, whose core finds its shell itself.
- **The connection says which environment something belongs to, never the core** (AC-ENV-24). A core on a server calls itself
  `native`. An id this build does not know is no environment, and is never taken for this computer.
- **The system's `ssh` makes the connection**, one per server, for deploy and bridge together: `ssh.exe` of Windows by its
  absolute path, the first `ssh` on `PATH` on Linux, 8.5 or newer. Keys, agent, config, jump hosts and known hosts are its own.
  zookeepr stores no password, passphrase or key and writes no `known_hosts`.
- **No SSH agent and no port is forwarded**, also where the user's config asks for it. A forwarded agent lets a server use the
  user's keys as long as he is connected; `git push` there needs a login of its own.
- **Only a click may ask.** Automatic connects use `BatchMode=yes`. Questions come through `SSH_ASKPASS`. An unknown host is
  accepted only by the user, by its fingerprint; a changed one is never accepted from the window. A refused sign-in is not
  repeated.
- **A core started from an SSH login outlives it**: with linger as a user unit, else by `setsid` with its run dir in the state
  dir, its PTY holders the same way. Where the server ends a user's processes at logout, the core says `degraded`, and the app
  offers to turn linger on. That changes a setting of the server, so it happens only on that click; where it is not allowed,
  the command is shown.
  (Agent, slice A:) "From an SSH login" is `SSH_CONNECTION`, on Linux and not in WSL. The core and its terminals carry it on as
  `ZOOKEEPR_SSH_LOGIN=1`, without the client's address, so holders and a `core restart` typed in a terminal start the same
  way; a caller inside a unit of the user's manager starts a unit, since a `setsid` child would end with the caller's.
  - *A run dir moves only when nothing runs in it*: whoever comes finds the core, or the holders of a dead one, where they are,
    and a starting core accepts either of its instance's two run dirs.
  - *A state dir on a file system other hosts may share* (NFS, SMB, AFS, Ceph, Lustre, GPFS, BeeGFS, FUSE), or too deep for a
    socket, holds no run dir: `$XDG_RUNTIME_DIR` does, which the core's session keeps. Two servers that share one home still
    share one state, so only one of them runs a core at a time.
  - *A core somebody at the server started* keeps its unit. When the app comes to it over SSH and there is no linger, the bridge
    leaves a `core keepalive` in its login's session, which keeps the manager until the core ends. Where logind ends that too,
    the core says `degraded` while such an app is there; a native app at that computer then sees it as well.
  - *The click is one request, `core.linger`* (feature flag of the same name): the core runs `loginctl enable-linger` for its own
    user, opens a scope in the user's manager and has systemd move itself, its holders and their programs there. Nothing is
    stopped or resumed, so no session is lost or doubled; the earlier plan (linger, stop, start again) would have ended every
    command. Every step may be repeated: refused, it answers with the command to type, and the same click finishes the job. A
    program run with `sudo` belongs to root and stays in the session. When logind does not answer, the core says `degraded`.
  - *Linger turned on by hand alone* helps what starts after it; the same click moves what already runs.
- **After a restart of the server its agents wait until zookeepr connects.** Starting by themselves would need linger and a
  service on every server, and they would work with nobody watching.
- **A new `hello` of the same app closes its older connection**, so nothing typed before a cut arrives after it. (Agent:) the
  app is one run of it and one of its environments, a random id in `Hello.app`, so neither two computers nor two entries
  that reach the same core close each other's (slice E); a `hello` that
  itself arrives late does not replace a newer connection. A refused connection is replaced too: it can still stop the core.
  An app that is quit and started again during a cut has a new id, so what its earlier run typed may still arrive. Accepted: it
  takes a cut, a quit and a start within the minutes the dead run's system keeps sending; a tab the new run attaches drops
  the old input anyway, and a request that still runs is one the user made. An id kept in a file would close that gap, but two
  computers with a copied state folder or disk image would close each other's connection for ever.
- **What a server sends is shown and decides nothing on this computer**: none of its paths is opened or loaded here (AC-ENV-25),
  it gets none of the app's errors (AC-ERR-07), and what waits for the app is limited. A program there raises the window or
  changes the tab only while that server is selected, else its tab gets a mark: the focus catches what the user types.
  (agent, 2026-12-24, slice D:)
  - What waits from one link is limited to about 32 MiB, and its reader waits beyond that, whichever core it is: a core that
    keeps to its windows never has more than a few MiB here. Waiting ends no link and loses nothing.
  - A server's items have their turn only as long as a frame allows and while its output is parsed; the native core and the
    distros go on as before.
  - A terminal id belongs to one environment: the native core and the distros come first, then whoever has it.
  - A server raises ten notifications at once, then one in 5 s.
  - It shows a tab of its own, and raises the window, once in 30 s at most, and only while it is selected and nothing is open
    over the terminal: a question of `ssh` is this computer's, and keeps the keys. Any other request is a mark.
  - In the order of Attention an agent there has waited since this run of the app first heard from its server at most, so
    none is first by claiming an old time. The age the user reads is the one the server gives; a time after now is now.
  - The mark of a tab that asked for the focus is the glyph of a finished agent, until the tab is seen.
  - A question that takes the keys (`Set up your agents?`, `Update agents before they resume?`) comes for a server only while
    it is selected. A server neither clears the app's own errors nor activates the app.
  - Records, texts, requests on their way and unread input have limits ten times over what a busy core reaches (AC-SSH-65).
- **An older app never replaces a server's core**: with the same protocol it connects, with another it says that zookeepr on this
  computer needs the update. Two computers can use one server.
  Where a newer version was ever installed, an older app starts that one also when no core runs (`core/newest` on the server):
  an older core cannot read a newer one's state, and two apps would otherwise replace each other's core after every restart.
  Another binary of the same version is replaced as in a distro, since only a developer has two. (agent)
- **How the connection is made** (agent, slice B): `/bin/sh` on the server runs `assets/ssh-connect.sh`, a readable script that
  the app sends each time, so its text and the program share one sign-in. It writes only below `~/.local/share/zookeepr`,
  and the one link `~/.local/bin/zookeepr` (user, 2026-12-28, "`zookeepr` in every terminal"). A
  dead network ends a connection 12 to 18 s after its last sign of life (`ServerAliveInterval=6`, `ServerAliveCountMax=2`), and
  `LogLevel` is set, since the reason of a failure is read from what `ssh` says (`DEBUG1` since alpha 7: it also names the server's SSH program, which tells Windows). Where `sha256sum` is missing, POSIX
  `cksum` finds a damaged copy; the connection itself protects it on its way. The three options `ssh` knows since 8.7 are left
  out for an older one. `ZOOKEEPR_SSH_CONFIG=<file>` makes `ssh` use that config instead of the user's, for tests and trials.
- **While a server is away** (agent, slice F):
  - *One text and one button over the terminal*, with the next sensible step; the panel says "Not connected" and has a button
    only where no banner tells why. An attempt of the app's own that needs an answer says "*name* needs you to sign in.", not
    that a sign-in failed: nobody tried one.
  - *The last reason stays until the server is connected.* The app's own attempts change neither the text nor the rail, or both
    would flicker every few seconds; only an attempt the user started shows that it runs.
  - *After 10 min it is tried every 5 min* instead of every 30 s, since each attempt is a new `ssh`. When the window gets the
    focus or another environment is selected, a server that would wait longer than 5 s is tried at once and the waits start
    again: that covers a PC that slept and a laptop without its network, without listening to the system for either. Measured
    on Linux (release build, one server away, no window focus): at most 70 ms of CPU in 2 min for the app and its `ssh` while it
    is tried every 30 s, then 10 to 30 ms for each attempt, and not one wake-up between two of them.
  - *Nothing waits for a server*: not the start, not the questions about setting up agents or updating them, and not
    `Quit zookeepr`, which stops none (2026-12-26).
  - *What did not stop is a question* (user, 2026-12-24; since 2026-12-26 only about this computer, as servers are not stopped):
    "*name* did not confirm the stop. What runs there may go on.", with `Quit` (focused) and `Keep zookeepr open`. Until the answer
    nothing that stopped is started again, since a core that starts resumes the agents the user has just stopped. `Quit` ends the
    app; keeping it open, also by closing the question or the window, connects everything again as after any loss. An environment
    that fails to stop is named with its reason in the same question. (Agent:) without a window one opens for the question; a late
    answer that leaves nothing running quits the app.
  - *The offer after a logout warning* is one banner with "Keep them running". Where only an administrator may change it, it shows
    the command, "Copy command" and "Try again", as the same request finishes the job.
  - *The keys never go with a button that disappears.* A button that is gone after its click left the window without a focus, so no
    shortcut worked until the next click; the terminal gets it now, in every environment.
- **Files and links of a server** (agent, 2026-12-24, slice G):
  - Pasted or dropped files and a pasted picture are sent to the server over its connection, and their paths there are pasted
    as for a file dropped there. All of them or none: one that cannot go stops the paste, and the notice names it.
  - Limits: 32 files, 1 GiB together (one file may be all of it), and 4 GiB of files for one terminal. (Raised 2026-12-27 from
    8 MiB each and 64 MiB together, once there was progress and Cancel.) Only a part is in memory at a time, here and there, so
    what is left as a bound is time and the server's disk. A clipboard picture is in memory as a whole: 64 MiB. Folders are refused.
  - They go in parts (`terminal.put_part {id, total?, name?, data, last?}`), one at a time and one paste after the other per
    server. A part starts at 1 KiB and grows to 512 KiB, or as far as it keeps the connection for 60 ms (200 ms until
    2026-12-27), because a key typed meanwhile waits behind it. Its time is told apart from the way there and back by comparing
    parts of two sizes. Several parts under way would use a long connection better, but the core carries out requests in no fixed
    order. This computer's core and WSL keep `terminal.put_file` in one piece.
  - The files of an upload become the terminal's with the last part, `0600` in a `0700` dir. The core drops an unfinished one
    with its connection, its terminal or a refusal, so a cut leaves nothing. It is not resumed; the user pastes again.
  - *The line over the terminal* (user: progress and cancel; how, agent, 2026-12-27). Half a second after a paste it says which
    file goes, how many there are and the percentage of all, with `Cancel`. It lies over the top right corner like the find line,
    so the program keeps its size. It belongs to the tab: another tab does not show it, and a paste that waits for its turn says
    so. The keys stay with the terminal; Tab from the panel reaches the button, and only there Escape cancels.
  - *Cancel* takes the line away at once and types nothing. The core drops an upload with any refusal, so the app sends a part
    that is no base64: that works with every core that takes parts, and needs no new request. The next paste waits for the answers
    that are still out. If the last part was already on its way, the files are complete there and go with the terminal.
  - *A cut or a refusal in the middle* is told by the same line, until `Dismiss` or the next paste. What never began, and a tab
    that is not in front, has the notice bar as before. A closed tab says nothing. Without a window an upload goes on, and its
    paths are told when there is one again.
  - `Cancel` is also on the banner while zookeepr itself is installed on a server; the dialog that adds one had it.
  - Names keep the core's `[A-Za-z0-9._-]`, so `a b.png` arrives as `a_b.png`: safe in every shell and locale there.
  - When the tab is not shown any more once the files are there, the notice says their paths instead of typing into it.
  - A link to the server itself (`localhost`, `127.*`, `0.0.0.0`, `[::1]`, `[::]`) and a `file://` address, in a server's terminal
    only, say in the tooltip and on a click that they are there, not on this PC. Nothing is opened or forwarded.
  - "Open in Explorer" and `Choose image…` are not listed for a server, rather than listed and refused.
- **Signing in as root is allowed**, and said once: agents there can change everything on that server.
- **How it is tested** (agent, slice H). The system's own `sshd` runs as the tests' user on localhost, one `sshd -i` for each
  connection, with a client that never reads or writes the user's `~/.ssh`; a relay in front of it cuts, delays and narrows. Without
  `sshd` such a test is reported as skipped on a developer's machine and fails in CI, whose int jobs declare the capability. What
  only logind decides, a core after the last logout, runs every night over real logins to the runner itself (`ci/ssh-server.sh`).
  Criteria are the area SSH (`docs/acceptance/servers.md`), the threat model is `docs/security.md` "Servers over SSH".

- **Servers in the window** (agent, slice E):
  - *`+` on the rail opens a dialog with one field.* Add writes the entry first and connects then, so the server is there as soon as
    it answers. Cancel, or another address after a failure, takes the entry back in one write; a closed window keeps it.
  - *A server's icon is two letters in a frame*: a picture of a server would be the same for all of them, and colour only marks
    states. Letters stay when another server is hidden.
  - *The app connects every server that is not hidden at its start*, without a question. Disconnect lasts until Connect or the next
    start; hiding is what keeps a server off for good.
  - *Whoever edits the file by hand* gets the same without a question. An entry taken out there ends the connection and keeps the
    snapshot, since the line may come back; Remove in the window deletes order, selection and snapshot.
  - *An address is saved as it was typed*, and `ssh` gets `user@host` and `-p`: it takes no IPv6 address in an `ssh://` one, and no
    user name with an `@`. Entries that have one go on working. One with a password is refused, and what a wrong entry says is
    not repeated on the settings page.
  - *One core, one connection.* A core is told from every other by its pid, start and home in `welcome`; that needs no new field, and
    another server cannot know them. A second entry for it ends its own link and names the first. This computer's own
    environments come first, and of two servers the connected one: moving a tab the user types in to the other entry would be
    worse than an order that depends on who came first. An entry waits for the other's end, so two addresses of one server
    (at home and through a VPN) work. After a restart of the server a disconnected entry's old list still keeps its terminals'
    ids, until that entry is connected or removed.
  - *The program for servers* is `linux/zookeepr` beside the app, and in the Linux package the app's own static `zookeepr`: one
    file more would have been the same 11 MB again. `ci/dist-manifest.py` checks that it is static.
  - *What is not zookeepr's stays*: a `bin/zookeepr` that is no link into `core/`, or an `.install-manifest`, makes removal refuse.
  - *Taking zookeepr off the server* is a tick that is off at first, not offered while the server is away, and a second `ssh`
    with a short script. It touches only zookeepr's folder, state, command link and what the agent setup added. An installation of
    the server's own (`install.sh` was there) stays, and so does everything when the core does not end or the agents' files
    cannot be cleaned; the entry stays then too, and the window says why.

- **A script may arrive in part, and then it does nothing** (agent, 2026-12-26). A login script on the server that reads standard
  input eats the start of what the app sends, and a connection can end in the middle.
  - The command line, which `ssh` passes on whole, holds the length and the POSIX `cksum` of the script. The server's `sh` runs the
    text only when both are right, else it says that a login script may read standard input.
  - All of `ssh-remove.sh`, `ssh-connect.sh` and `install.sh` is functions, and the last line calls them. So a part does nothing
    even without that check, which the installer (`curl … | bash`) does not have.
  - One function deletes folders, `drop`, the last one before that call. It looks at the path right before `rm`: `HOME` is a home
    folder, there is no `..`, and the path is a folder in a place where only zookeepr makes one, or a name that zookeepr gives.
    The text of these rules is the same in `ssh-remove.sh`, `install.sh` and the script `install.ps1` runs in a distro, and a test
    compares them. The tests run every script without each part of its start and of its end, without each line and without 200
    other parts, in a home full of files, with every variable of the script set to that home.
- **Where a link or a variable leads, only zookeepr's names go** (agent, 2026-12-26): `~/.local/state/zookeepr` as a link to a big
  disk, `XDG_STATE_HOME`, `ZOOKEEPR_HOME` on Windows. The folder there may hold the user's own files, or be a project of his that is
  called zookeepr. The link goes, and the folder too when nothing else is in it. "Removed" and "purged" are said only of what is
  gone. A new state file needs its name in these rules, or a removal leaves it in such a folder.
  - Beside `state` and `config` in a `ZOOKEEPR_HOME` only `core`, `run`, `bin` and `autostart` are looked at: zookeepr writes nothing
    else there.
  - On a server the core's own copy in `$XDG_DATA_HOME/zookeepr/core` goes too. An installation there (`.install-manifest`) is the
    user's own, as one below the home is.
  - A link is a junction or a symbolic link. A folder in OneDrive is a reparse point as well, and is none.
- **The app leaves a zookeepr alone that was installed in a distro** (agent, 2026-12-26): beside an `.install-manifest`, or where
  `bin/zookeepr` is a file, the deployment makes no link. A link to somewhere else is still replaced (AC-WSL-05).
- **`~/.config/autostart` goes when the app made it and nothing else is in it** (agent, 2026-12-26): the app notes in its entry that it
  made the folder (`X-Zookeepr-Made-Folder=true`). One from before has no note, and its folder stays.
- **`install.ps1` takes no folder of the user's as its own** (agent, 2026-12-26). `-InstallDir`, and the `.old` and `.new` beside it,
  must be missing, empty, or a zookeepr; anything else is refused before something changes. Before, such a folder was moved aside
  and deleted.
- **A removal holds for all computers** (agent, 2026-12-26). The script stops the core with `core stop --removed`, and the other apps
  hear it (`core.stopped {removed:true}`). They say that zookeepr was removed, and do not connect. An app that was closed then tells
  the script that it was connected at this address before (`known`), whenever it connects by itself. The script finds no zookeepr,
  answers `gone` and installs nothing. The button "Install again" and every other click on Connect do install it. An agent's
  `env connect` counts as the app's own attempt.
- **The question before a server leaves the list knows about a logout** (agent, 2026-12-26). Where the server ends everything of a user
  who disconnects, it says "Programs on *name* end when you disconnect." as the banner does, and promises nothing.

- **Two computers on one server are a supported use** (user, 2026-12-25; how, agent). The same holds for two installations on one
  computer.
  - *A terminal is shown in one app*, the last that opened it, as its size can only fit one window. The other says "This terminal was
    opened on another computer." over the dimmed screen, with "Show it here"; Enter does the same. The window's focus and a new
    connection do not take it back, or two open apps would take it from each other. Choosing the tab or its environment does.
  - *What tells something goes to every app*: notifications, an agent's question or result, the errors. An answer on one leaves the
    notification on the other. A tab counts as seen while any app shows it in a focused window, and one that another app took is
    not shown. *What asks for a window* (`--focus`, a second start of the app) goes to the app whose window had the focus last.
  - *A computer that sleeps looks at nothing.* Its connection stays for many minutes, and with it its last `app.view`. So the core
    takes a tab out of that view when another app opens it, and passes over an app that has left live output unanswered for
    10 s: a healthy one credits it within a frame. The first thing heard from it shows its window again. No timer and no question to
    the app: a terminal that prints nothing asks for no answer, so an app that froze less than 10 s before the result still
    counts, and so does one whose agent printed nothing between the freeze and the result.
  - *A stop on purpose holds for all of them* (amended 2026-12-26). `core.stop {for_good:true}`, which `zookeepr core stop` and
    `Quit zookeepr` send, makes the core tell the other apps (`core.stopped`) before it goes. They say that everything was stopped
    from outside, with "Start again", and wait for that. Any other end connects again as before: a restart, an update, a signal.
    An older app does not know the event and starts the core again, as today; an older core does not send it. The next start of any
    app starts the core, too.
- **A core that cannot start says why** (agent, 2026-12-25): who starts it reads the line it leaves in `core.log` and ends at once,
  instead of after 15 s with "did not answer". The terminals' own program (`state/terminal-bin`) is a hard link to the core's where
  both lie on one Linux file system: a versioned program is never written again, only removed, and a link outlives that. Windows
  keeps the copy, as it removes no name of a program that runs.

## Questions of a server's ssh (agent, 2026-12-24)

(Part of "Linux servers over SSH"; the choices of its slice C.)

- **One listener for one sign-in.** For a connection the user starts, the app runs the `zookeepr` of this computer's own
  bridge as `zookeepr ssh-ask`. It binds a socket of its own in the run dir (`ask-<5 letters>`, as long as `core.sock`, the
  user's alone like that one), makes a random token, and speaks JSON lines on stdio. It ends, and its socket goes, when the core
  answers or the link ends, so there is no way in while a server is merely connected. A socket that a killed listener left is
  removed by the next one after a minute.
- **`zookeepr` is also the askpass program.** With `ZOOKEEPR_ASK_SOCKET` and `ZOOKEEPR_ASK_TOKEN` set and one argument, that
  argument is a question and never a command. Only the environment of that `ssh` has these variables. They hold no secret of the
  user: whoever can read them runs as the user already.
- **An answer is a type without a text for logs** (`Secret`), wiped when dropped. It exists in the field, on two pipes and the
  socket. The field shows bullets, also to assistive technology and the input method, and copies nothing. What the window
  system, the clipboard it was pasted from and `ssh` keep is theirs.
- **An answer belongs to one question id**, which is never used again. A question that ends while the user has it in front of
  him turns into "*name* is no longer waiting" with a Close button, so what he types on reaches no other question.
- **A question shows only while its server is the selected environment**, or over the settings page (2026-12-27), and nothing else is open; it waits otherwise, also
  while the window is closed to the tray. A dialog that came over another server or terminal would take keys meant for that one.
  Several servers can ask at once, each on its own page.
- **Cancel ends the connection**: `ssh` is killed before it could send an empty password, and nothing is tried again. A wrong
  answer is asked again as often as `ssh` does (`NumberOfPasswordPrompts`), with "That was not accepted."
- **The window's own words are only for `ssh`'s own two questions**, a key's passphrase and an unknown host. OpenSSH puts
  `(user@host)` in front of whatever a server writes, so a prompt that starts with a bracket is never one of them. Everything else
  stands in a box under "*name* asks:", and under "The server wrote this text." when a server did.
- **Trusting a host sends its fingerprint**, not `yes`, and Cancel has the focus first.
- **Refused without asking**: a host that is known by a key of another type, where `ssh` asks (10.6 refuses it by
  itself): a known server that suddenly has only another key looks the same as an interception, a key that differs from the one known for the address, a
  host question whose fingerprint cannot be read, and learning further host keys (`UpdateHostKeys ask`). The first three show the
  text of a changed host.
- **Everything on the connection's stderr may be the server's** (security review, 2026-12-24): its banner and the login shell write
  there too, so a server account could forge "The identity of … has changed" with a command of its choice, or a fault of the
  user's config. So:
  - `ssh -G`, which does not connect, is the only source for host, port, alias, known-hosts file and config faults. It runs once
    after a failure that waits for the user, or after a failed connect that he started; never for an attempt the app repeats, and
    never when a connection succeeds. It takes about 50 ms on Linux and 130 to 200 ms on Windows (measured on a busy PC).
  - The command for a changed host is made of that, only of a plain host name and file name. Through a jump host nobody can tell
    whose key changed, so there is none, and the text says what to do.
  - What the stream said is quoted as "The connection to *name* says: …".
- **`ssh` must be 8.5 or newer**, not 8.4: only since then a server's question starts with `(user@host)`.
- **No command that the user may copy is a server's word.** The app makes `sudo loginctl enable-linger <user>` itself, with the
  user of the address or `"$USER"`; the answer to `core.linger` has no command. How to update an agent that zookeepr does not manage
  is shown for a server as "*name* suggests: …", without Copy.
- **The state dir is the user's alone** on Linux, on his PC as on a server: `workspace.json` holds command lines. It is made with
  mode `0700` whatever the umask is, and an older one is closed at the next start of the core or the app. A folder the user names
  with `ZOOKEEPR_STATE_DIR` or links keeps its mode, and so do `XDG_STATE_HOME` and `ZOOKEEPR_HOME` themselves.
- **A login over SSH that names another user's runtime dir gets its own** (agent, 2026-12-27). `/etc/environment` of a server may set
  `XDG_RUNTIME_DIR` for everybody, and PAM reads it after logind has set the right one. GitHub's Ubuntu 24.04 image does. Then a core
  of a user with linger started in the login's session, not as a unit: with logind as it comes it stayed, but with
  `KillUserProcesses=yes` it ended at logout, and the advice to turn linger on could not help. `/run/user/<uid>` is taken when it is
  there and the user's; a start on the computer itself keeps what its environment says.
- **`bin/zookeepr` on a server** is left alone beside an own installation (`.install-manifest`) and where it is no link of ours.

## The focus never ends nowhere (user and agent, 2026-12-24)

(The user: shortcuts must work after the first project is added with the mouse, and in every other window without a focused
view. How is the agent's.)

- GPUI sends keys to the window's root only through a focused view that is drawn. `RootView::focus_shown`
  (`ui/root/keyboard.rs`) is the one place that says where the focus belongs: the topmost thing open, else the settings page,
  else the visible terminal, else the window itself. GPUI calls it once the focused view is not drawn any more, and whatever
  closes or shows something without a place of its own for the focus calls it too.
- So news from a core (a new worktree, another tab) no longer take the keys from an open dialog or palette, and a palette
  opened over the error list returns to it.
- **No press in the rail, the panel, the strip or a banner takes the keys** (`ui::tabs::keep_focus`, put on the rail and
  the panel as a whole, so that a new button there has it), but for a text field and a row of the tree that folds. What it
  opened gives them back to where they were. Before, `+`, Escape and `git status` added a server called `status`, and `⋯`,
  Escape and `cd dist` could disconnect one. A button reached with the keyboard gets them back.
- **A press that ends where it began is a click**, however far it travelled: GPUI makes a drag of one that moves 2 px, so the
  rail and the strip select what is dropped on its own place. Released beside it, nothing happens.

## Own programs in the new-tab menu (user and agent, 2026-12-24)

(The user, 2026-12-22: `[[programs]]` in `config.toml`, a name and a command, adds entries behind the built-in ones to the
new-tab menu and the palette; small and simple; no harness and no resume command, D4. The rest is the agent's.)

- **An entry is `name` and `command`, nothing else.** The command is a list, or a line split at white space with single or double
  quotes around a part. No shell reads either: `$`, `~`, `|` and `\` are themselves, so a Windows path needs no escape beyond
  TOML's. Who wants a shell writes `["sh", "-c", "…"]`.
- **It starts like the shell tab does**, `terminal.new` with that `argv` in the current worktree of the selected environment, on
  Windows, in WSL and on a server alike. The core finds the program on the `PATH` its terminals have.
- **An entry shows in every environment**, installed there or not. The core tells only which harnesses it has, and a second
  lookup for this is not small. One that is missing gives its tab up and the notice says `Could not open the terminal: lazygit:
  command not found`, as for every tab that cannot start. No key limits an entry to some environments.
- **With an entry `+` always opens the menu**, also where the shell was the only choice and opened at once. The program started
  last from the menu is chosen the next time, like a built-in one.
- **Its action is `program.<name>`**, so `[keys]` gives it a shortcut as it does any action, and it has its row under Keyboard
  shortcuts on the settings page. There is no default one. The entries themselves are changed on the settings
  page, in the file, or by an agent ("An agent may change the own programs").
- **A tab is called what every command's tab is**: the title the program sets, else the program's name, not the entry's, which
  would hide a title for good.
- **After a restart it is a command like any other** (D41): a fresh shell that says the command was not run again, unless the
  program reports how to resume itself (OSC 7577). `Restart` below a program that failed opens a shell too, as for any command.
- **A wrong entry is left out alone** and named in the banner with its line; of two with one name the first counts. What a
  command says is not repeated there or in the log, since it may hold a token.
- **A page of the settings** **[user, 2026-12-31]**, with the same parts as that of the environment variables, so that nobody has to write TOML for a menu entry. The rest is by the agent: the list has the order of the
  file and so of the menu; it is changed in the file, as dragging would need a move of whole entries with their comments. `Undo` brings a removed one back with its icon, colour and shortcut, but at the end. Added and edited in the window the variables have, with its icon and colour **[user]**.

## A Windows terminal that grows (agent, 2026-12-24)

(The user put the roadmap item "`cmd.exe` after the window grows" into alpha 6. Amends D20 and "ConPTY 1.25".)

- **A resize brings no scrollback back in a terminal behind ConPTY.** The console host has a screen and no scrollback: it adds
  rows below and leaves the cursor and every line where they are, and tells nobody. Our VT pulled scrollback down, so the
  next thing `cmd.exe` printed at an absolute position landed on old output. libghostty has a switch for this
  (`RESIZE_PULL_SCROLLBACK`), which is off in such terminals. It also covers a wider window that unwraps long lines.
- **What the user sees**: a window that grows shows empty rows below the prompt of a Windows shell, not older output. The
  scrollback keeps everything. Terminals of WSL, servers and Linux still bring older output down.
- **The core and the app each set it.** The app resizes its mirror itself, before the core answers, so it goes by the core's
  OS: on for the native environment of a Windows computer. No protocol change. An app beside an older core shows the right
  screen until the next attach paints the core's.
- **Measured** on Windows with the bundled host (1.25), reading the host's own screen buffer after two commands, in `cmd.exe`,
  Windows PowerShell and pwsh 7. 21 cases each: growing once, four times, slowly and at once, during output, columns and rows
  together, wrapped lines, shrinking, and Git's `less`.
  - *Before*, 12 of 21 differed from the host in every shell. PowerShell asks for the cursor first and went on at the right place, but
    the rows above were others than the host's.
  - *After*, none does, but for one thing we show better: when a line starts above the screen, a wider window shows it whole, where the
    host has only its rest.
  - Growing within the last lines of an output, at 24 moments: 21 wrong before, none after.
- **A terminal taken over** by a new core is right after `core restart`, also from a holder of alpha 4. Where an older core had already
  moved the screen before the update, the first command after it can still land on old output.
- **Not changed**: after a core *crashed*, the screen is rebuilt from the output's tail at the last size and may differ from the
  host's, in `cmd.exe` until it has scrolled through (as in alpha 4).

## The update check every hour and by hand (user and agent, 2026-12-24)

(The user: waiting a day for a new version is annoying; every hour, as VS Code and Zed do, and a manual check in the settings.
On 2026-12-25, after a Windows notification of a new version: annoying. Amends "Update notice" and D50's network rule. AC-PKG-30, AC-CONFIG-18, AC-RAIL-24. The rest is the agent's.)

- **No notification of an update** **[user, 2026-12-25]** (replaces that part of "Update notice"): a newer zookeepr raises none of the
  operating system's, on no system, focused or not, nothing that covers something in the window, no sound, taskbar flash or
  Attention entry. It is told quietly: the rail's button, the version's row on the settings page and `Update to <version>…` in the
  tray menu, each until it is installed. Agents' updates never raised one, and do not. `ui.json` no longer keeps which version
  was told; an older file's `notified` is dropped at the next write.
- **The clock**: at the start, then an hour after each answer or failure plus up to 5 minutes by chance, so that apps started
  together drift apart. It is one timer that sleeps (D15), in the tray too. It stands still while a PC sleeps; a window that gains
  focus asks when the last answer is an hour old, or the last failure 5 minutes as before, and that restarts the timer: one check.
- **One check at a time.** Whoever asks while one runs, the user or the switch turned off and on, gets the answer of that one.
- **It asks `github.com/…/releases/latest` first**, not the API. GitHub allows an address without a login 60 API requests an hour,
  shared by everybody behind it, and counts a `304` too. That page is a redirect without a body whose address names the version;
  measured, three of them left the API's count as it was, and one takes 0.24 s against 0.34 s and 40 KB for the list. It has no
  "In short", so the API's list is read only when the latest release is not the one the app knows, or its own "In short" is missing
  after an update. This relies on every release being marked latest, as the one-line installs do (2026-12-20).
- **A refusal waits as long as it says** (`Retry-After`, else `X-RateLimit-Reset`; a day at most, 60 s when it says nothing) and is
  no error: the clock's shows only on the version's row. A 403 without a word about a limit is a proxy's, a failure like any other.
- **By hand** is `Check now` on the version's row below `Check for updates`, and `Check for updates` in the palette. It asks during
  a refusal too, once per click. With the page closed a newer release opens its card, which is how one the user closed comes back,
  but without the focus: he may be typing. The clock never opens it.
- **With the switch off** a release found by hand shows like any other, until the app ends or the switch is turned off
  again. The row offers a release the app knows of in any case.
- **An instance that never asks** (its own `ZOOKEEPR_HOME`) is what the row calls a development build.
- The agents' version check stays daily.

## The settings page says which zookeepr this is (user and agent, 2026-12-24)

(The user: a footer with the version info, in gray, as other apps have. AC-CONFIG-19. The rest is the agent's.)

- **Its place** is below the list of pages since 2026-12-27 ("The settings page has a grid"), no longer the foot of the page.
- **Its shape** **[user, 2026-12-25]** ("new footer looks shit", of a line below the rows with an underlined link, which grew with
  every core of another version): as in Discord, two small quiet lines at the foot of the categories' column, `zookeepr <version>` and
  `<build> · <system>`, and nothing else. A click copies the whole text as before. `What's new` is a quiet button in the version's
  row, and a core of another version is told in its environment's row.
- **In a narrow page** **[user, 2026-12-25]** one centred line ends the scrolled rows, so it takes no room from them. ↑/↓ and `End` stay
  among the rows; `Tab` reaches it after them in both shapes.
- (agent) The lines are `colors.muted`: `colors.faint` is for icons and has too little contrast for text. `What's new` gives way to
  `Update now`, beside which it would seem to be about the newer release. This computer's own core has no row there; the banner above
  its terminals tells it, and the copied text.
- **The build is the hash of `zookeepr --version`**, known once the native environment's link has started. Windows 11 calls itself
  Windows 10 in the registry, so its build number decides.
- **What is copied names nobody**: a distro and a server can be called after a person or a company, so the text has only their kind.
  A core's version is its own word, a server's too, so anything that is no version is left out.
- **A report of an error does not use this line**: it carries the build and system the program had when the error happened, which may
  be older than the one that shows the list.

## Agents and the environments (user and agent, 2026-12-25)

(The user, 2026-12-24: "make sure any new UI features can also be controlled by an agent; if possible it should be able to add an
SSH server". What follows is the agent's. Amends D43, whose commands all acted on the caller's own environment, and D44.)

- **`zookeepr env`** lists the environments of the window and adds, edits, connects, disconnects, shows, hides, moves and removes
  them. `config.toml` and the connections are the app's, and a terminal reaches only its own core (D43), so the core passes the
  question on: `app.ask` from the CLI, the event `app.asked`, `app.answer` from the app. One method with a typed `op` for all of it,
  since the core only carries it. Without an app it is `not_available`; the core does not edit the file itself, or there would be two
  ways to do each of these things.
- **The app does it with the functions of its dialogs**, with a window or in the tray. It keeps showing what it showed.
- **Only this computer's cores may ask**, native and WSL. The app refuses a core behind SSH everything, `list` included, by the link
  the question came over and not by what the core says it is. The refusal is the same text for every question.
- **Several apps on one core** (another computer's, over SSH): the newest is asked first, and the next one when it answers
  `not_available`, which the app of another computer does.
- **An agent answers no question.** Its connections are `BatchMode`, as the app's own. What only the user can do is `needs_user`,
  with a sentence that says what: sign in, confirm a fingerprint, decide about a changed identity. The command that would forget a
  changed key is not in it, nor is linger offered.
- **What an agent reads of a server holds no word the server may have written.** The window shows the user "The connection to *name*
  says: …"; to an agent that would be a line a server can put in front of it. It reads that the user can see the reason.
- **After a refused sign-in the next attempt waits 30 s**; an earlier one gets the same answer without an attempt. Servers lock out
  an address that fails too often, and that would hit the user.
- **A server that could not be connected stays in the list**, unlike in the dialog, whose Cancel takes it back: the user's next click
  on it is what the agent waits for. The error names the command that removes it.
- **The user reads who did it**: a notice in the window names the terminal by its title when a server was added or removed or got
  another address. The last one because the user might type his password there. Each line stays until he dismisses it, with the
  number of those behind it, so that no later change hides one. The terminal is what `ZOOKEEPR_TERMINAL_ID` says, which a command
  can set: `docs/security.md` says that the address in the sign-in question counts, not the name. Titles and names lose their
  quotes there, or one could end the sentence and begin another.
- **An app says that it answers** (agent, 2026-12-25): `app.asked` in `hello.features`. The core asks no other app and refuses at
  once when there is only an older one, which would never answer.
- **`--force`** is needed to remove a server while terminals run there, and to disconnect or hide an environment whose terminals end
  with the connection. `remove` counts what runs also when it would go on, since it leaves the user's view.
- **Only a server is connected and disconnected.** A stopped distro is booted by the user alone (D37); this computer cannot be hidden.
- **Waiting is limited** to `--timeout` seconds, 110 by default as for `agent wait`, for the same reason. There is no operation id: what
  goes on after that is what `env list` shows.
- **`terminal new --program NAME`** starts one of the user's `[[programs]]`. The CLI asks the app for the command and then makes the
  terminal, so the command, which may hold a token, is in no core's settings. On a server it is refused with the rest.
- **The rule**: every action of the app has its line in `ci/agent-commands.txt`, a command or the reason why there is none, and
  `just test-policy` fails without it. It knows the actions alone; a new setting or button is for the reviewer.
- **`zookeepr update check`** (agent, 2026-12-25) is another `op`: the app holds the update state and the memory of it. It asks also
  with `check_updates = false`, which is about asking unbidden, as **Check now** does. It opens nothing in the window, and it does
  not ask again within a minute or while GitHub refuses: everybody behind one address shares its limit. No answer is no error of
  the command: `state` is `unknown`, or what was known before, and `reason` says why. Installing stays the user's click. The hidden
  command with which the app makes the requests had this name and is `zookeepr app-update` now.
- **Names and places** (agent, 2026-12-25): `terminal rename`, `terminal move`, `project move` and `worktree move --order` send the
  requests the app sends. `worktree.update` takes a selector like the other worktree requests. The open window takes the tabs'
  order from the project's record, also for a move on another computer; while a move of its own strip is unanswered it keeps that.
- **What an agent still cannot do**: update an agent program with open sessions. `agent.session_update` answers before anything happened and its outcome comes as an event for the window, so the
  command could not say whether it worked. It also ends sessions only once none of them works, and an agent that waits for the
  command is working. It needs no search in a terminal: it reads the text.

## Agents and the settings (user and agent, 2026-12-28)

(The user wants every UI feature controllable by an agent: "make the font bigger", also from a WSL terminal. What follows is the
agent's.)

- **`zookeepr config list|get|set|reset`** asks the app (`app.ask`), as `zookeepr env` does: only this computer's cores, refused by
  the link. Keys are those of `config.toml`. The app changes the file as its settings page does, with the same limits; comments
  stay, an open page and the cores follow. A value is written as in the file, a word also without quotes.
- **Whose a setting is stands in one table** (`vm/settings/agent.rs`). An agent changes looks and amounts: font, line height,
  scrollback, shell integration, how many agents resume at once, system notifications, used or left, reduced motion and the log's
  detail. The user's alone is what makes zookeepr start programs by itself or says how (`shell.*`, start at login, resuming, Codex's daemon), what is
  written into agent programs' settings (hooks, status line), what uses a login (`usage.*.enabled`, `usage.claude.poll`), what
  goes to the internet (both `check_updates`) and what answers a question for him (`update_before_resume`). That is `needs_user`,
  with where he changes it. `reset` is a change too.
- **A key without a class is the user's**, and a test fails until it has one.
- **`environments.hidden` is refused** and names `zookeepr env hide`, which looks after the terminals that would end. Servers and
  looks are no settings here, and neither is `[[programs]]`, which has `zookeepr program`; the command of a program, which may hold a
  token, is not shown.
- **Shortcuts are an agent's to change** (`keys.<action>`), as on the page: no chord another action has, only those D29 allows. Not
  the shortcut of one of the user's own programs, which would start it. They are listed only with `config list keys`.
- **The user reads each change** with the old value, in the notice of `zookeepr env`, which stays until he dismisses it. Undoing it
  is `reset` or setting the old value.
- **It is no wall.** A program that runs as the user can edit the file. The table keeps an agent that follows its guide from doing
  what the user did not ask for, and lets him see the rest.

## An environment can be edited like a project (user and agent, 2026-12-25)

- **[user]** "add a way to edit/remove the servers afterwards like with my projects", "also an icon", "same for my other ones".
  The rest is the agent's.
- **The menu is the one a project has**: the palette with the actions that apply. It opens with a right click in the rail, the
  menu key or `Shift+F10`, and `⋯` in the panel's head. It is about the environment it was opened on and selects nothing.
  The tree took the menu key too, which it lacked.
- **This computer cannot be hidden.** It is what the window shows when another environment goes. A hidden one comes back in
  Settings, which the line after hiding says.
- **One modal for every environment**, the projects' own. A server's address stands above its name; the server dialog only adds
  now, so the names of `~/.ssh/config` are offered there and not when an address is changed.
- **Where it is kept**: `name`, `icon` and `color` in `[servers.<key>]`, and for the others in `[environments."wsl:Ubuntu"]` and
  `[environments.native]`, beside `hidden`. A section with nothing left goes. An older app names them in its config banner and
  goes on. An icon is a glyph by name or codepoint, or the full path of a picture on this computer, which is only drawn here
  and never sent.
- **A picture is scaled down once**, when it is loaded, to the device pixels it takes (Lanczos, by its alpha), for projects and
  the modal too. GPUI samples a big one with a few of its pixels, and only its outline was left at 16 px.
- **The colour shows while the environment is connected**; dimmed it says "not connected" as before, and a picture turns pale.
- **The name replaces the old one wherever the app names the environment.** Only the rail has icons for environments, so the
  icon shows there and in the modal. `WSL · ` and `SSH · ` stay in front, and Settings adds which distro it is. What `wsl.exe`,
  the snapshots and the ids use stays the distro's own.
- **`RootView::edit_env` and `RootView::show_env_in_rail` do it without a window**, for `zookeepr env`.

## OpenCode 1 and 2 (agent, 2026-12-25)

(User, 2026-12-25: "let's just do OpenCode 1+2 for now", like Claude Code; no special handling that Herdr and Orca do not have.
Amends D38, D40 and D41. What the programs do and its sources: `research/agents.md` §2b.)

- **One agent, `opencode`, for both.** A user has one of the two on the `PATH`, and both take the same arguments. The oldest
  versions are told per major, 1.15.0 and 2.1.0; the published version is asked by the installed one, and an update never
  goes from 1 to 2.
- **The session comes from the plugin alone.** Version 2 would create a session with an id of ours and 1 refuses one, so
  none is chosen at the start. A tab whose agent reported none starts fresh: without the setup we do not know its session,
  and `--continue` could show another tab's.
- **One small plugin in the process of the interface**, as Herdr has it, since that is the terminal's own process. For
  version 1 it needs an entry in `tui.jsonc`; `tui.json` is left alone. It is our code, credited to Herdr's idea.
- **Version 1 gets its status from that plugin, as OSC 7501** (amends D38). D38 stands otherwise: the core reads
  status from the terminal's output only, and nothing on a socket or from the screen. Without the setup version 1 shows none.
- **`idle` after `working` is a result** (`Spec::reports_done`, the no-done rule of D39): neither version tells a finished turn
  from an interrupted one.
- **The shared service of version 2 is left as the user has it**: no `--standalone`, no setting changed. It keeps the
  terminals' variables apart. Its MCP servers have those of the terminal that started it first; Herdr lives with that too.
- **The prompt is the one word `--prompt=<text>`** (amends D40), since an operand is the folder to open.
- **No default shortcut.** `Ctrl+Shift+6` is `Ctrl+^` to every program and may already be one of the user's own programs.
  The action `tab.new_opencode` takes one.
- **Its mark is drawn by us**, after its logo, since the symbol font has none.
- **Left out**: choice of model or agent, older sessions, accounts, and the resume of a session shown on the web.

## PLAN.md is no longer kept up (agent, 2026-12-25)

([refactor-2026-12.md](research/refactor-2026-12.md) N6.) `PLAN.md` was written before the code, and 65 of
283 product commits had edited it while this file wins over it anyway. It stays as the first design, with a line on top that
says so, since the code cites its sections. New decisions stand here, how something works stands in the code. **Its performance
budgets stay in force** and are changed there: `perf.md` and `just perf-budget` measure against that table.

## Development speed (user, 2026-12-25)

- **[user]** "everything takes too long to develop; optimize so we don't run any non-affected tests, and only the full suite at
  PR and release". The rest is the agent's; measurements, sources and what alpha 6's findings would have needed are in
  `docs/research/dev-speed.md`.
- **What runs when**: after its last edit an agent runs `just test-affected`, the tests of what it changed. The push hook runs
  `just precheck`. A **draft** pull request runs the affected tests on Linux, and Windows only for platform code. Marked ready
  for review, it runs everything, and only that run and `main`'s report the required check `ci-passed`
  (a draft's is `ci-draft`; one started by hand has no mutation gate and is `ci-dispatch`). `main`
  runs everything, and a release the nightly's jobs for the tagged commit (2026-12-22), unchanged.
- **By crate, not by module** (amended the same day; `ci/affected.py`, for the command and for CI). The first map had a rule per
  module, and a review found that it missed the test of 6 of 15 fixes, one of them with the bug put back in: names of files do not
  say what they reach. Now a change to the app runs every Linux test but those of the core's own package, which never see the
  app, and a change to any other crate or to the build runs all of them, the UI suite included, since that runs real cores. One
  test that cuts the server scripts at every byte runs only for those scripts. A hand-off costs one to three minutes
  instead of 30 to 50 seconds. A change to the build, the toolchain, CI or the packages is a full run on a draft too.
- **Windows**: the draft's Windows jobs, or `ci/win.sh`, once per merge for platform code, not once per agent.
- **Mutation tests** (amends D18a, the nightly run and the release gate of M5.X6): the pull request's gate covers the modules
  where a wrong decision deletes, breaks a state file or the protocol, resumes the wrong thing or lets somebody in
  (`ci/mutants-critical.txt`). In alpha 6 the gate over every module took 25 to 35 minutes of 41 and found missing assertions, no
  bug a user could see. The whole tree runs on Saturdays on `main` (since 2026-12-27 a part of it, see "A shorter mutation run"). A release takes
  the last one, if its report is green, it is of an ancestor of the tagged commit and at most 10 days old; otherwise it runs the
  whole tree for the tagged commit, as before.
- **The newest verdict counts**, in both release gates: a green run does not outvote a newer red one, of the same commit or, for
  the mutation run, of an ancestor. A cancelled run and one that ended at once say nothing. A run that was red by chance is made
  green by running its failed jobs again.
- **Scheduled runs give way** (Main, 2026-12-25, after both had held every hosted runner for over an hour on a commit already
  tested while a release PR waited): the nightly and the weekly run end at once when a green run covered the same commit, wait
  for one in progress instead of cancelling it, and take 10 and 6 runners of the account's 20. Started by hand they run in full.
- **One build**: every test recipe, `just e2e-build` and CI's bundle compile the workspace with all features, so nothing is compiled
  once per recipe. Plain unit tests no longer run without `test-hooks` outside the mutation suite; the release checks
  (`just no-test-hooks`, `just release-allowlist`) are unchanged. Dev builds carry line tables only.
  The UI suite uses that build too, unoptimized, with three times the time limit per test; `ui-linux` keeps `opt-level = 1`
  and the 2 s of AC-PERF-11.
- **The toolchain's own linker** (`rust-lld`) stays: mold and Wild link one binary 0.1 to 0.4 s faster, not worth a tool to install.

## Dependencies before every release (user, 2026-12-25)

- **[user]** "always an update check before a release so we update any dependencies". `just deps-check` lists what is
  pinned and has a newer release; updating it is a step of every release (zk-release skill). No bot, no cloud service.
- **Nothing younger than 7 days** (supply chain), and nothing yanked. For crates cargo enforces it
  (`global-min-publish-age` in `.cargo/config.toml`, cargo 1.100), so a `cargo update` also takes back a locked version
  that is younger. For everything else the check says so.

## Several apps on one core: what follows whom (agent, 2026-12-25)

(Continues "Two computers on one server are a supported use"; amends D9, D36 and D39 where they say "the app". Also what the web
app needs of the core, research/refactor-2026-12.md W3.)

- **Git state is kept fresh for every app** whose window has the focus, each for the project it shows. Two windows at one project
  ask once.
- **An app of the core's own computer always sets** the settings and display facts of its native core and its WSL distros, as before:
  as soon as it is there, in the tray too, and also while another computer's window is at that core. It says so with `app.local` in
  `hello.features`, and one at a server says `app.over_ssh`: `Hello.app` is a random id that tells neither the environment nor
  the installation.
- **An app that says neither is older**, on whichever computer. While it is the only app it sets too, so that one of this computer is
  not stuck after a downgrade with the settings of an app that is gone. Beside another app it counts as one over SSH.
- **Between apps over SSH they are those of the app the user is at**: the one whose window had the focus last, as for `--focus`.
  Before, the last push won, so a laptop that merely connected again changed the shell, the scrollback, the usage switches and the
  session hooks of whoever sat at the desk. Each app's values are kept with its connection and come into force when he goes there.
  While no window has the focus (every app in the tray, or at another environment) what is in force stays, whichever app connects,
  leaves or comes back first after a restart of the core. The first app ever sets them, and the app whose values they are can
  change them from there. The price: what is changed on a computer he is not at, or while its app is closed, takes effect on
  a server only once he looks at that server there. That is so for the only app too: of two that come back after a restart of
  the core one is first, and it would change everything until the other is there.
- **A terminal's size in pixels is told with the cells of the app that shows it**, whoever's settings are in force.
- **Seen by the user is seen**, on whichever screen. So there is one state in the core and none per app: a result to read twice
  would be the same work twice. A mark he sets himself ends when he goes to the tab, on either computer, and not because the other
  window moved.
- **`focused:true` promises a window.** An app that never sent an `app.view` has said of none, so the answer is `false` and any app
  that did is asked before it. It is still sent the event: an app before its first view opens its window for it. An app in the tray
  sends its (empty) view, and is `true` as before.
- **Only an app may push settings and colours**; any other connection is refused, as for `app.view`. Nothing but the app ever sent
  them. A client without a window that is to change neither leaves them out, and marks what was read with `terminal.update {seen}`.
- **Old and new mix**: the words `app.local` and `app.over_ssh` are all that is new on the wire, and an older core ignores them. An older core takes the last push as before.

## Pictures in the terminals (user, 2026-12-25)

(Amends D22 and D23, "kitty graphics off".)

- **[user]** "I don't see the image you just now posted in zookeepr", of omp in a WSL terminal, and "make sure in alpha 6 we will display
  these images in zookeepr, this is a grave bug". So a program's pictures show: the kitty graphics protocol, which omp, Pi, yazi,
  `kitten icat` and others speak, at the cursor and as Unicode placeholders in the text; PNG, RGB and RGBA, packed or not, whole or
  in parts. Everything below is an agent's decision.
- **The core reads the commands, not libghostty.** libghostty would unpack every picture in the core, keep it as pixels and
  send it again in every repaint. The core keeps a picture as the program sent it and puts a **stamp** in its place: an image of
  libghostty one pixel wide, about 60 bytes long, that says which picture it is and how it stands. libghostty then moves it with
  the text, through scrollback, reflow, clears and the alternate screen, and the live stream and a repaint carry stamps only. So a picture
  of 5 MB is 200 bytes to a viewer, and never the reason for a fresh repaint (D23).
- **An app of alpha 5 on this core** (after a downgrade, while programs keep the core running) takes no picture and shows the empty place:
  a stamp leaves the cursor alone and plain sequences beside it move it, so the text is in its rows there too (tried with that app).
- **The app asks for the picture** (`terminal.picture`), 64 KiB at a time, one part per connection, so what the user types passes between
  them. It makes the pixels on a background thread, one picture at a time and row by row, in the size it shows them.
- **No setting.** A user has no reason to turn it off: without pictures nothing is kept and nothing costs more.
- **Limits.** What is over one is refused with the protocol's error, or the oldest goes.
  - A picture: 32 MiB as sent, 10,000 pixels a side, 40 million pixels, 2,000 cells a side.
  - A screen: 1,024 pictures, 4,096 places and 1 MiB of stamps, the oldest first. A place of 2,000 rows is a command of 33 bytes and a stamp of
    8 KB, and a repaint, an attach and a handover have all of them.
  - A core: 32 MiB a terminal and 128 MiB in all, the least recently shown first; its place then stays empty. What came so far of a picture
    counts with them and goes for older ones. One terminal has up to 48 MiB on its way (a picture of 32 MiB in one command is 45 MiB of text), and
    for the moment in which it is decoded both forms are there: measured, 88 MB for the largest. What is on its way in all terminals together
    stays under the 128 MiB too; a picture over it is refused as too large.
  - libghostty keeps an image whose row left the scrollback, and walks all places for each new one. So `zookeepr-vt` deletes what shows nowhere
    every 1,024 stamps and takes no more than about 17,000 places a screen, whatever a core sends. That is far above the core's 4,096: the app's
    mirror has 10,000 lines of scrollback, and what a shorter one of the core dropped still has its place there.
  - Pictures of one z show in the order they came. chafa draws each frame of an animation over the last and deletes none, so of those that show at
    exactly the same place the newest four without a name stay, so what shines through stays right; one with an id or a number is the program's to
    delete and stays (2026-12-27). A frame often takes longer to fetch than to show, and may be gone
    before the app's question arrives; so beside them stay the frame being read, the last two that were read, and one on offer (`layers_gone`). The app
    finishes what it began and gives each place its turn. So an animation shows something on a link of any speed, and every still picture comes.
  - The app: 32 MiB of files, whole or not (48 MiB while the screen waits for more than fit), and 96 MiB of pixels, for all terminals. A picture
    that does not fit beside those waiting to be drawn comes after them. What the screen needs is never dropped for something else on it,
    so nothing is made and dropped in turns. Pixels nobody sees go after 30 seconds.
  - Measured (Linux, debug build, software rendering, so textures count too): core 4.9 MB before, 11 MB with a picture of 4 MB, 42 MB after 60
    of them; app 80 MB before, 87 MB with one, at most 307 MB in a flood.
- **Refused**: pictures from a file, a temporary file or shared memory (`t=f`, `t=t`, `t=s`). A path in a terminal's output is
  anybody's text (a log, a README, a server), and over SSH or from WSL it names a file of another computer. Programs then send the
  picture itself. Also refused: animations, whose first picture stays, and places relative to another picture.
- **omp and Pi go by the names of the terminals they know** and do not ask, so ours is told in their own variables:
  `PI_FORCE_IMAGE_PROTOCOL=kitty`, `PI_KITTY_PLACEHOLDERS=1` and `PI_IMAGE_PROTOCOL=kitty`, unless the user set them. The price: a tmux
  inside zookeepr inherits them and shows an empty place where omp would have written text, unless tmux passes pictures on
  (README). So does an editor or terminal started from our shell (`code .`), where omp's own list would have said no. omp has nothing that holds
  for our terminals alone: it reads `TERM_PROGRAM` against a fixed list, and its override beats everything (README has the way out). To call ourselves another terminal (`TERM_PROGRAM=ghostty`) would have reached more programs, but it is untrue and
  they would expect the rest of that terminal too.
- **Programs hear how large a cell is**, in device pixels: from the kernel, `CSI 14 t`, `16 t` and `18 t`, and again when the zoom or the display changes.
- **Native Windows too**: the bundled ConPTY passes the commands on as they are (tested). It drops an answer that comes as text, so
  answers go to it as key input. Its own idea of the cursor does not know a picture: a program that shows one at the cursor and
  goes on without moving it can write over it. omp's pictures in the text have no such trouble.
- **A handover fits the holder's frame** (64 MiB), for every terminal. A cell in colour takes up to 80 bytes in a repaint, so a scrollback of the
  default 8 MiB can be 68 MB of it without any picture, and `scrollback_max_bytes` allows far more. The core measures and leaves out the oldest lines;
  pictures take what is left, the last shown first; a picture cut in the middle that does not fit is read past, not printed.
- **A planned restart of the core hands the pictures over** with the screen. After a crash the next core has the last 1 MiB of a
  terminal's output (AC-CORE-56), with the pictures in it; a larger one is gone, with no trace of its bytes on the screen.
- **A program that prints more than that 1 MiB while a planned restart is under way** keeps its scrollback (2026-12-27): the next core shows the
  screen that was handed over and then the newest output; what came between is not there. A repaint also keeps the marks of a shell's prompts
  (OSC 133), so the jumps from prompt to prompt work after a restart and in every new view.
## The end of the computer or the login is no error (agent, 2026-12-26)

(Main's task after the user's PC was shut down on 2026-12-25 and both cores showed `PTY holder lost` the next morning. Extends
"how errors are kept, shown and reported" of 2026-12-22 from the app to the cores; amends D7, D41 and "PTY holder now".)

- **Facts decide, not a delay.** What ends the computer, the WSL VM, the distro or the login ends the PTY holder, its programs
  and the core in any order, and may leave none of them the time for a word. A core that sees its holder go marks the
  terminals lost, logs a warning and notes the loss in `core.json` with the boot, the start of process 1, on Windows the logon
  session, and on Linux the holder's login (the cgroup of its user manager or session). Then:
  - *The system says that it stops* (`systemctl is-system-running`, the user's manager only where the core runs in it): no error.
  - *The next start finds another boot or login*, or the holder's login gone: no error.
  - *The core outlives its holder by 10 s*, or the next start is in the same login: it was a crash, and an error with the time
    and the log lines of the loss. Its terminals came back at once, as before.
- **An older holder that ends after its last terminal is no loss.** After an update the old holder drains and exits, which every
  core until alpha 5 called an error. That was the one on Windows: the shutdown ended the terminal first.
- **Nothing starts while the system stops**: the terminals stay `lost` for the next start, and no keeper is launched, whose `wsl.exe`
  could boot again the distro that `wsl --terminate` stops.
- **What else fails while the system stops is only in the log**, in the core and in the app (Windows: `SM_SHUTTINGDOWN`).
- **A program that ends with the core is lost, not exited**, so its terminal comes back with the session it had. A shutdown and a
  logout tell every process at about the same time, and an agent that quits at once, with 0 or an error, may be gone before the
  core hears of it. Its end is recorded as it looks; when the core gets its own `SIGTERM` within 1 s, that is taken back, also
  for an agent typed into a shell whose prompt returned, and from then on nothing counts as an end or as a failed attempt. An
  agent the user quit earlier than that stays away. This asks nobody, so it holds without systemd, for an SSH login's core and for
  terminals an older version started. In 25 stops of a real user manager
  (`shutdown_systemd.rs`) an agent's end was counted once before this; in another run it did not come back after 21.
  Not taken: Herdr's third systemd unit that orders the other two. It only works where both are units.
- **Windows sends the core no signal.** Three things stand in for it: the core asks to be ended before its terminals
  (`SetProcessShutdownParameters`, as Chrome does for its processes), so it sees none of them end; while `SM_SHUTTINGDOWN` is set an
  end counts as the system's, also that of an agent that takes the console's end as a goodbye and leaves with 0; and so does the
  exit code `0x40010004`, which Windows gives the programs it ends. An agent of the user's ended so on 2026-12-25 and its tab did
  not come back. While the core lives on such a tab offers `Resume`: nothing starts by itself.
- **Errors older versions kept this way go at the first start** where the log of that core proves it: the holder had drained and
  held no terminal, or a signal ended the core within 2 s of it. What the log does not explain stays.
- Not taken: every error held back until its login is known to go on (one shown late helps nobody), and a list of its own beside
  `errors.json` (`core.json` already says which boot it is of, and an older build carries the key along).

## The website (user, 2026-12-25)

- **[user]** "the weird benchmarks are back with 0.0ms": **no benchmark figures on the website.** They say nothing to a visitor.
  The page says in words what the app is and links to `docs/perf.md`.
- **[user]** "maybe let's think how we can simplify the page a bit, currently very much text?": six features of at most two short
  sentences with a picture each, and a few lines for each tool like ours. The rest is in the README, resume commands and shortcuts included. No film: it told the same as the window at the top.
- **[user]** (2026-12-27) "for a potential user this info is completely useless … in the README we can be technical": **no technical
  requirements and no list of what does not work on the page.** They stand in the README, and an installer says in one sentence what
  the system lacks (AC-PKG-33): before it changes anything where zookeepr can never run, in the end where only the window lacks something. "alpha" stays as one word beside the name.
- **[user]** (2026-12-27) "same about features. I saw we say that we support images, like duh obviously. We want to show real
  features that not an out-of-the-box terminal has": a feature is on the page only if somebody would leave their terminal for it.
  Which agent needs you, its changes and the answer on the line, work that survives, one window for all systems, agents that use
  zookeepr, and the limits of the plans. The README's first screen follows the same rule.
- **[user]** (2026-12-27) "maybe add rex instead of tmux, since herdr is already tmux with agent support? … feels like a dick measuring
  contest. maybe like an homage to them and what differs them to us": a thank you, not a comparison. It first said for
  each what we learned and what our way is; the user found that odd, so it is **plain thanks** to Herdr, Orca, Rex, Ghostty and
  tmux, and nothing about us. Herdr, Orca and Rex stand with their logos, unchanged and small. **Ghostty's logo is never used**: its maintainers
  allow it to nobody (<https://github.com/ghostty-org/ghostty/discussions/10272>). Sources: `checklists/release-evidence.md`. The README says the same.
- **[user]** (2026-12-27) "the page is too long, maybe we can show the features too in like a presentation style … more interactive, like
  simulating it": **one window that can be used, with six points**, instead of a list of features. It plays by itself
  once, an agent that asks, and then waits. It shows nothing the app cannot do, in the app's own words, icons and colours.
- **[user]** (2026-12-27) After two versions side by side: "Maybe we can keep the plain style from my old page. But the interactive demo without
  needing to click the key is pretty nice if we improve upon the clunkyness": **the calm look stays, and the window is a model, not a slide
  show.** One state (`site/demo-model.js`) that every click changes, drawn without replacing what stands (`demo-view.js`); the points only bring
  the window to the right place (`demo.js`). What has a pointer does something, and what is not built has none. The raw look (marker,
  dots, loose windows) was tried and left: commit `754eabef`.
- **[user]** (2026-12-27) "it should at least hint better what to click? also the tabs should be able to move? Like a clickthrough.":
  **a guide that never locks anything.** One ring marks the next useful thing to press, the line above says it in words, and each point is
  a story of a few clicks that ends with `Next`. Nothing moves on by itself. After a detour the ring waits and then marks the way back.
- **[user]** (2026-12-29) "for all of our changes now keep our website and the interactive demo in mind": **the window on the page shows the app as it
  is**, and `ci/test-policy.py` (rule `site-demo`) compares its words, colours, lengths and signs with the spec by name. Where things stand and how they behave it does not see: that is
  looked at against the renders. What the page cannot do has no row in its menus (another program, groups, taking a project off the list); search and settings are dimmed. `Copy path` says
  `Copied` and leaves the visitor's clipboard alone. The seventh point, `Make it yours`, is alpha 8's: the menu of a tab and the Edit window (agent).
- **[user]** (2026-12-27) The header has the name and `Star on GitHub`, no chapters: the page is too short for them. No count of stars, no request.
- (agent, 2026-12-27) **An agent can install zookeepr**: one sentence to copy, and the README tells the agent what to run and to ask first.
- **Invented accounts are `you@example.com`** (agent, 2026-12-27): the address under a real mail provider could be somebody's. AC-COPY-07 allows
  this one address, and it and AC-COPY-06 no longer refuse `example.com`; `alex`, `user@` and the like stay refused.
- **[user]** "icons are missing": the page works opened from disk, so its icons are in the page and not in a file of their own.

## One Quit, which stops and comes back (user, 2026-12-26)

Amends D12, D41, "The tray menu tells what is going on" (2026-12-22), "Quit and stop all terminals says what ends, and it comes
back" (2026-12-24) and "Two computers on one server are a supported use" (2026-12-25). AC-TRAY-02, AC-TRAY-03, AC-MODAL-40,
AC-CORE-42, AC-CORE-43, AC-RESUME-07, AC-RESUME-39, AC-SSH-56, AC-SSH-77; AC-SSH-78 is gone.

- **[user]** "Please let's merge the close of zookeepr in tray. I feel like it should be stopped/restored like rex or like herdr.
  'herdr server stop' stops it and if I start again it's here again? Or is it not?"
- **[user]** "If I close the ui then everything should still run, I mean the server/backend part". The firm rule beside the one
  Quit: closing the window, a system without a tray, an update of the app, a crash and an end from the Task Manager leave the cores,
  the PTY holders and the terminals running. Only `Quit zookeepr`, after its question if there is one, and `zookeepr core stop`
  stop them.
  - *"End process tree"* (agent) ended the core of the app's own system on Windows, being a grandchild of the app. Now the process
    that starts a core ends at once (`core detach`, as Unix does it by forking twice), so the tree ends at the app's bridges.
- **What the others do** (agent; their public docs, read 2026-12-26). `herdr server stop` ends the processes and the next start
  restores workspaces, tabs and folders, and agents whose session is known (herdr.dev/docs/session-state). Rex keeps its state in a
  server: a client that restarts finds the sessions as they were, `rex server stop` saves them for the next start, and `rex server
  stop --discard` deletes them (superlogical.com/rex/docs/features/session-restore). So closing keeps running and a stop comes
  back in both, as here.
- **`Quit zookeepr (stops terminals)`** in the tray and the palette (words: agent). It stops the connected cores of this computer
  (Windows and its WSL distros, or the local Linux) with `core.stop {resume:true, for_good:true}` and exits; the next start brings
  everything back by the rules of a restart of the PC (D41). The way to keep things running is to close the window; the question
  offers it too, as `Quit, keep them running`.
- **Servers run on.** Their point is that they go on without the PC, so Quit neither asks nor waits for them. With that went the
  sign of life and the time limit of a stop (`fresh_ms`), which only a server needed; no release had them. What stops everything
  on a server is `zookeepr core stop --force` in one of its terminals, or `Remove server…` with the tick that takes zookeepr off it.
- **It asks only when something would be lost** (what counts, agent): an agent in the middle of a turn, also one that waits for an
  answer in it; one that never reported a status, so may be in one; an agent that does not come back by itself; a program in a
  shell or a command tab that does not. A program that told how it is resumed (OSC 7577) comes back, and so does an agent without a
  known session where the harness table says that its latest one is resumed (Codex, not OpenCode): `terminal.list` says so
  (`resumable`). Before it judges, the app reads the lists again, since no event tells which program runs, and waits at most 2 s. A
  core that has not told by then, or refuses to, makes it ask, whatever it said before.
  - *Background jobs of a shell* (`npm run dev &`) are programs too, for Quit, for closing the tab and for removing its worktree,
    also behind an agent or another program in the same shell; `terminal.list` names them (`jobs`). On Linux a job is a process group
    of the shell's session beside the shell's own and the one in front that no program talks to: fd 0 to 2 of its processes are a
    terminal, a file or `/dev/null` (one on the terminal is enough). Every prompt keeps helpers, and a question on every tab is
    worse than a job missed. Measured (2026-12-26, Linux): gitstatus of Powerlevel10k lives as long as the shell in a group of its
    own, on a fifo and a pipe (what a job starts in its turn may have pipes as it likes); `oh-my-posh serve` stays in the shell's group; `ssh-agent` and `gpg-agent` leave the session;
    oh-my-posh in bash and fish starts programs for a moment, on pipes; pure, zsh-autosuggestions, starship, ble.sh, hydro, direnv
    and fish by itself keep nothing in the session outside the shell's group. *The limit:* a pipeline of which no part has the
    terminal is taken for a helper. A job whose streams cannot be read (`sudo`) counts: the user started it, and no prompt's
    helper is somebody else's. On Windows it is what the shell itself started, beside the newest, which is the one in front, and
    what is left in the terminal's job of a program that ended (`cmd /c start /b`; the job has a name the core finds it by, not
    from a holder of alpha 5, nor below a packaged PowerShell, whose children Windows starts outside of it); not what was given three streams of its own, as PowerShell gives `oh-my-posh serve`. A suspended
    program that comes back (OSC 7577, the typed agent) is no job. An older core does not tell (`terminal.jobs`), and then the
    question says so.
  - *What the user detached* (`nohup`, `setsid -f`, `ssh -f`, a tmux server with all its sessions) outlives its tab, and so closing
    one does not ask. Quit ends it: the PTY holder is a systemd unit, whose end takes along everything ever started in it. That is
    what "stops what runs on this computer" means, but it is asked: `terminal.detached` names it, for Quit only. It is a job of
    which every process ignores the hangup (one that hears it ends with the tab, which is asked about) or that is not the shell's, and outside the terminals each process of the holders' units whose starter is gone:
    a server once, whatever it runs, and nothing that a program in a terminal started. Passed over are agents that start again when
    they are needed (`ssh-agent`, `gpg-agent`, `dirmngr`, dbus, clipboard holders, `adb`, git's credential cache, the
    daemons of Gradle, Kotlin, .NET and Bazel, a shared `ssh` connection; the list with its reasons is in `linux_jobs.rs`), the shared
    daemons of
    harnesses (`omp daemon`, Codex) and relays of Windows programs, which stay open. *Without a unit* (no user systemd) the
    holder's end reaches only its terminals: nothing detached ends with it, and nothing is named. In WSL it then goes on only as
    long as something else keeps the distro running. A client of tmux or screen in a tab is no program that is lost: what runs in
    it is its server's, and that is named by itself where it ends. *On Windows* the end of a tab and Quit
    are the same: the job of the terminal ends all that is in it.
  - *`zookeepr core stop`* cannot ask, so its answer names the agents and programs that ended and do not come back (`ended`). It and
    the question go by one rule (`TerminalInfo::lost`): an agent without a session the core knows does not come back.
  - *Nothing but a stop ends what is detached* (agent; found with it): a holder without terminals ended as soon as its core left or
    an update replaced it, 60 s after the app was closed at the latest, and took a tmux server along. It now stays while something
    detached runs, and looks once a minute. In WSL the core stays too, since only its keeper holds the distro.
  - *A command tab counts as a program even when its command is a shell*: it comes back as another one.
  - *A core of this computer that hangs* holds up the quit for 5 s, as a server did before; then the app asks whether to go on. The
    stop is sent only to a core that has just answered a `core.status`. One that waits at a core that hangs could not be taken back
    and would end everything after the user chose to stay. This needs nothing from the core, so it holds for older ones.
    A core whose link ends before it got the stop (it restarts for an update) counts as one that did not confirm it.
- **`zookeepr core stop` means the same**, and an open app shows the environment as stopped with "Start again" instead of starting
  the core at once. **`--no-resume`** ends everything for good. Rex calls that `--discard`; ours keeps the tabs, so it says what it
  does. Both are refused inside a terminal of that core without `--force`, as before, so an agent ends no more than it could.
  An older core that cannot bring anything back is said on a line of its own.
- **The uninstallers use `--no-resume`**, so that a reinstall brings nothing back. A program from before the flag refuses it with
  exit 2 and is asked again without it, which meant the same there. `core stop --removed` (servers) implies it. Accepted: an
  uninstaller saved from an earlier version that meets a newer program lets sessions come back after a reinstall.
- **On the wire** a `core.stop` without fields still ends everything for good, as an older `zookeepr` means it.

## The tray menu follows the dark mode of Windows (user, 2026-12-26)

**[user]** "also the tray menu, why is it not dark mode like I have activated in Windows?" AC-TRAY-33.

- **Win32 draws every menu light until the process allows dark ones** (agent). There is no documented call, so the app does what
  Chromium does (`base/win/dark_mode_support.cc`): `SetPreferredAppMode(AllowDark)` and `FlushMenuThemes`, ordinals 135 and 136 of
  `uxtheme.dll`, looked up at run time and only from build 18362 on, before which 135 is another function. Where one is missing the
  menu stays light. It is allowed before the first menu, and the menus' colours are dropped at every `WM_SETTINGCHANGE`, so the next
  one has the theme of now. `AllowDark` follows the theme for apps; nothing is forced.
- It counts for the whole process: the window's own menu (`Alt+Space`) follows as well. Nothing else of the app is drawn by Windows.
- On Linux the desktop draws the menu (StatusNotifierItem), in its own theme.
## The menus of the project list create a worktree (user, 2026-12-26)

"If I right click on project I can't create a worktree but have to press the plus." And of the worktrees: "shouldn't I also be able to do the
action that the plus does?" `New worktree…` is the first row of the menu of a project, a group and a worktree (right click, `⋯`, menu key) and
does what the row's `+` does: it is about the clicked row's project, not the current worktree's; `Ctrl+Shift+N` stays the current one's.
Amends AC-TREE-12, which left it to the `+`.

## The terminal's margins are 8 px (user, 2026-12-26)

"Is the big margin between terminal and ui needed?" It is half of what the mockups drew (16 px at the sides, 12 above and below):
8 px on every side, one cell at the default size, as Windows Terminal has. Not 0: text at the very line reads badly, and a selection from
the first column gets fiddly. On the right up to a cell less a pixel is left over, since the grid holds whole cells. Notices and bars above
the terminal keep its left edge. Amends the values of AC-TERM-01.
## A program of another boot (agent, 2026-12-26)

- **After a start of the computer or the distro no old program still runs.** The duplicate guard knows a program by its pid and
  start time. Both begin again with a boot, so another program could have both, and the tab stayed `stopped{still_running}`. The
  core compares its boot id with that of the core before it; when they differ, it remembers which runs it found in the records that no
  holder keeps (terminal, pid and start time), and the guard passes over those alone. What runs since is guarded as in every core. A
  core without a known boot id goes by pid and start time as before. The updaters' record has held its boot from the start.
- **The records keep their `pid_start`.** Clearing it would be simpler, but an OSC 7577 command comes back only in the run its record
  names, so every boot would lose it, after a rollback too. The price: what the first core of a boot leaves unstarted (safe mode) goes
  by pid and start time again in the next one.

## What we take from Rex, Pi roam and Herdr (user, 2026-12-26)

He went through the 13 ideas of `research/ideas-overview.html`. Amends the order of 2026-12-25 (web app next) and, when they are built, what
stands against ideas 7 and 11.

- **Yes:** keys into other terminals (1), waiting for a program or a text (2), messages wait while he types (3), agents come back with their
  options (4), a closed tab opens again (7), servers back at once after sleep (9), Windows PCs as servers (10), programs may
  write to the clipboard, never read it (11), quiet tabs take less memory (12), the four rules for the web app (13).
- **Later:** a session taken to another computer (5), omp goes on after a crash (6), a server's `localhost` links (8: "really later, currently no
  forwarding").
- **Windows PCs as servers come before the web app** ("I think this takes prio to the webapp").
  The other PC runs Windows 11 or a Windows Server that Microsoft still supports.
- **Two screens on one terminal** (on 13): nobody is blocked. The PC keeps the size, the phone wraps the text for itself, and only "Fit" takes the
  size, which the PC can take back. He had seen the other screen being locked in Orca ("if it works then even better").
- **A closed tab is kept** as a note of its session or folder, not as a program: the last 20, at most 7 days, over a restart too. Both numbers are
  settings ("yes, also maybe add options for the user to decide").

## A failed handover ends no program (agent, 2026-12-26)

- **What went wrong:** one screen over the 64 MiB of a holder frame made the holder drop the core in the middle of a planned restart. The core
  then took every terminal of that holder for lost, and the next one ended their programs because no record said that they run.
- **Now a failed handover costs screens, never programs.** The core sends no screen over the limit, and a holder skips one. When the
  connection breaks off, the core asks for up to a second whether the holder still listens: if so, its terminals stay running for the next
  core, which rebuilds them from the output tail as after a crash; if not, they are lost and resume.
- **Not done:** a lost record does not take back a program that still runs in a holder. `core stop` and Quit leave the same record when the core
  dies before it ended the programs, and those are to end.

## Windows PCs as servers: like Herdr, but never with administrator rights (user, 2026-12-27)

After the spike ([`spikes/g-win-server.md`](spikes/g-win-server.md)) he was asked its five questions on a page, and wanted to know how Herdr does each
([`research/ideas-herdr.md`](research/ideas-herdr.md), section 7): "let's do it like herdr except the admin rights stuff".

- **Agents never run with administrator rights**, also when the login is an administrator's (user). Herdr's terminal program runs them elevated.
- **Joining, not moving:** a login over SSH joins the core that runs there, and the app at that desktop joins one that was started from
  outside. No core moves by itself. Where a login kept by Windows is missing for that reason, a hint says so, with a button.
- **Setting up the other PC is the user's** (user: "that's not for us to do, we just provide the connection via terminal + agent"): working `ssh`,
  keys and logins. A button that prepares Windows' SSH server is welcome, last.
- The dialog and the settings say "Servers" and "A server or PC you reach with SSH" (agent; were "Linux servers").
- **From Linux too**, as Herdr: the app fetches Windows' program from the release and sends it. After the first version, which is Windows to
  Windows.

## The settings page has a grid (user and agent, 2026-12-27)

(The user, with a picture of the shortcuts in a wide window: margins and footer are ugly, "think how we can improve it"; the version needs
a better place; "the hover effect is weird"; "if I connect in settings to a server I get moved away from the settings page". The values
are the agent's. AC-CONFIG-12, 13, 19 to 21, AC-SSH-91. Amends "The settings page says which zookeepr this is".)

- **One grid for every page:** a list of 176 px, 32 px of room, and a content of at most 600 px, centred together. Fills and the search
  field's line are as wide as the list and start 8 px before its text, so title, search, pages and version have one left edge. All values
  end on one line, below the close button. What takes a value away (`Reset`, `Remove`, a shortcut's cross) hangs in the margin behind
  that line, whose room is always there, so nothing moves when it comes.
- **In a smaller window** first the outer margins go, then the content narrows to 440 px, then the list goes above it, as before. There
  a control stays beside its name while it fits.
- **The version** **[user]** no longer stands at the window's foot but directly below the list, after 16 px and a hairline, and moves with
  it. A window too low for both scrolls the column; the smallest one is not. In a narrow page it still ends the rows.
- **Shortcuts in groups** **[user]**: Tabs, Worktrees, Projects and groups, Agents and attention, Panel, Terminal, Environments and servers, App,
  Your programs. The order is a table in `vm/settings/shortcuts.rs`; a test fails for an action without a place. A search finds a group's
  name too.
- **One frame around the keys, no keycaps:** three small boxes in each of sixty rows are more to look at than one. `None` has no frame. The
  second word `None`, which removed the shortcut, is a cross with the name "Remove shortcut of …"; it shows with the pointer or the focus on
  its row.
- **Hover is a fill and nothing else** **[user]**, as on the panel's rows. The page also turned texts white, and GPUI decides that by the last
  move of the pointer: after a click or a scroll a text stayed white that nobody pointed at. What is chosen has the stronger fill, under
  the pointer too.
- **What is done to a server on the page leaves the user on the page** **[user]**, with the focus where it was. Its row tells the progress and
  the end in the words of the banner. The questions of `ssh` open over the page for every server, since the user started them there. Only
  the rail, the palette and `Show it` go to the server. That a hidden or removed environment was the shown one no longer closes the page
  either. Nothing else on it did: distros are only shown and hidden there, and an update tells in its row.
## A read on Windows sees the end (agent, 2026-12-27)

- **What went wrong:** a `recv` on an `AF_UNIX` socket of Windows can miss the end of its connection. When the peer shuts down or closes just as
  the `recv` begins to wait, it sometimes never returns, though the socket knows. On a busy Windows 11 that was 1 of 100 shutdowns and 1 of 1,000
  closes. A core could so miss that a PTY holder died, and a bridge that its core went. Linux has no such gap.
- **Now a read first waits with the socket driver's poll** (`IOCTL_AFD_POLL`, what `WSAPoll`, libuv and mio use) and calls `recv` only when it
  returns at once. `WSAPoll` itself misses no end, but a shutdown of the own side does not wake it; looking once more after the `recv` began
  still missed 1 of some 10,000. It costs nothing while idle (D15).
- **A handover's write to a holder that no longer reads ends after 5 s** (3 s for a stop): the core cuts the connection, and the holder keeps its programs.
- **Not done:** a starting core waits without an end for the welcome of a holder that listens and does not answer. No such holder was ever seen.
## Git is no prerequisite (user, 2026-12-27)

"git doesn't need to be a prerequisite. If the folder is not a git folder then we just can't do the worktrees." Found on his server, which has
no git: nothing could be added there. Refines D37; amends AC-GIT-05, AC-GIT-06 and AC-TREE-12. All below is by the agent.

- **As in Herdr**, which reads `.git` itself and leaves the worktree actions out of the menus of a folder. Ours goes on asking git where there is
  one. Without one the core looks for `.git` in the directory and above it, and lists no directory, so a huge home costs nothing.
- **A folder project says what it lacks** (`waits_for`: a repository, git, or a newer git), and it becomes a git project under its id, with its
  terminals, when that is there. Until then the core only looks whether the folder has a `.git`; git still never runs for a plain
  folder. No watcher: it looks after a command in the folder's terminals, when a window gets the focus, and at `worktree create`.
- **What was added as a folder before, or a repository with `--folder`, stays one**: the core cannot tell which of them somebody wanted so.
  Adding it again without `--folder` makes a repository a git project.
- **`project add` in scripts:** with git, a directory in no repository is refused as before (`not_a_repo`), since a script may rely on
  getting a repository or an error. Without git it is added: until now that always failed, so no script relies on it, and `kind` and `waits_for`
  tell what came of it. The window needs no flag in either case.
- **A home folder that is a repository** (dotfiles) is not the project of what lies in it: `~/notes` is added as itself, where before all
  of home was. `~` itself is a git project then. A bare repository for dotfiles elsewhere leaves `~` a plain folder.
- **What the system said** ("os error 2") goes to the log only. Beside worktrees only cloning needs git ("Clone in Add project").
- **The core's git is that of the user's terminals** (round 6). A Linux core is started without a `PATH`, so it called git from Homebrew, Nix or
  `/usr/local` not installed. It uses the login shell's `PATH` now, which the terminals have too, then its own. In WSL the folders of the
  Windows drives are left out; on Windows the `PATH` of a new terminal counts when the core's own has no git. The login shell may be slow
  or hang (up to 20 s): a git the core finds itself does until then, and only without one, or with one that is too old, `project add`
  waits. The list of the worktrees never does. `Probe::git`, which nothing used, is gone.
- **Git's first worktree is not always a checkout.** For a submodule and `--separate-git-dir` it is the git directory; the project's top
  takes its place in every listing. A project that an older version made at `.git/modules/…` stays until it is removed.

## A repaint of a line with a gap (agent, 2026-12-27)

- **A row goes on with the one above only where the text does**: that one is full to its edge and this one starts with text. The
  formatter of libghostty-vt 1.1.0 joins every row the terminal once marked, also after a program erased a part (`CSI 2 K` in the
  second row of a long line). Then a letter was lost or the text moved, in a new window and after a restart of the core. Such rows
  are formatted apart (`zookeepr-vt/src/wraps.rs`), since we link that library as it is released. The price: such a line does not
  become one again when the window gets wider.
- **Insert mode is painted last**, as no wrapping is: it changes what the text before it does.

## Files and changes in a sidebar (user, 2026-12-27)

He wanted to see the files of the open folder and what changed in them, "simple, fast, not too much bloat", with "real UI", not a
terminal editor. Planned with a clickable draft; he chose layout A. Amends D2 (no in-app diff) and D26 (no right panel). Comes in alpha 7,
before Windows PCs as servers are released, together with what alpha 7 had already.

- **A sidebar on the right (user)** beside the terminal, opened and closed by one button in the strip that shows `+13 −6`. Its two sides are
  **Files** and **Changes**. A click opens a file in **one** tab of the strip that is used again; Esc goes back to the terminal.
- **View only (user).** No editing, commit, push, discarding, history or pull requests: the agent or the user's editor does those.
- **Files** works in every folder, with or without git: folders are read when opened, a file is found by its name, pictures show as pictures.
  Marks of changed files and grey ignored ones need git. A file's menu copies the path, opens it in the editor, shows it in the file
  manager, or gives it to the agent.
- **Changes** needs git. Either **what is not committed**, in the groups Staged and Not staged (user), or **against a branch**: from where the
  branch left it, so what others added to `main` since does not count. `+` and `−` stage a file (user) and, in a second step, one block.
- **Reading:** one long scroll of all files, one column or side by side (user: a button), changed words, moved code in its own colour,
  "Hide spacing changes", next and previous change, copying without `+` and `−`, current by itself while an agent works.
- **Line endings** are neither hidden nor 500 red and green lines (user asked): a file that differs in them alone says so in one line, and
  one that differs in more shows the rest with a note. Nothing repairs them.
- **Comments in both directions (user), as the third step** (the idea is Orca's, which writes them on the lines too): his go to the agent together as one message, the agent's stand beside the code. A message that waits for the end of the agent's turn takes the comments of the click, as they read when it goes, none written later.
  Nothing is sent to an agent that asks something, and nothing without his click.
- **Agents** do all of it by command too (`zookeepr files`, `zookeepr changes`).
- (agent, 2026-12-27) **The button's count comes with the status:** the refresh also counts lines, read-only, for the dirty worktree the user has selected in a focused window. (Since 2026-12-29 the
  others are counted after it, in "The small things of the panel".)
- (agent) **Git compares, the core reads its answer** where the files are, so WSL and servers work alike, and the app draws. No tool of its own, no
  external diff, text conversion or file monitor a repository names runs for it. No file watcher (D36): the list follows the status refresh, and
  while it shows and an agent works there, a slow poll.
- (agent) **Parts of GPUI Component's diff view are taken over** (Apache-2.0), not the package: that was 5.1 MB in a trial, 6.4 with `syntect`.
  `similar` finds changed words, `syntect` colours code.

## The programs back under their size budget (agent, 2026-12-27)

(The user, 2026-12-26: find what grew; only he raises a budget. Keeps the budgets of 2026-12-18. Numbers and what was measured:
[`perf.md`](perf.md) "Binary sizes".)

- **What runs now and then is built for size**, by crate, in `Cargo.toml`: HTTPS, the command line, JSON, settings, logs, D-Bus,
  icons and pictures from the clipboard, and the core itself, whose work is done by libghostty-vt and the system. libghostty-vt, GPUI,
  what it shapes and paints with, `png` and the app's own crate stay at the highest level. Against alpha 6 a
  flood of output costs 3 % more CPU time in the core, at the same throughput, and full redraws 3.5 % more in the app (measured in the
  review, 2026-12-27; an earlier measurement here said one percent and none). Without that the core would be 0.4 MB larger.
- **GPUI's keyring and system notifications are left out** of the vendored Linux platform crate. zookeepr never called them, and they
  brought a second D-Bus library. The bug rule of D25 stays: this changes a crate that is patched already.
  - **The KDE blur protocol too** (2026-12-30): its description is under the LGPL, which `deny.toml` does not allow, and the crate that
    ships it says MIT. zookeepr never asks for a blurred window.
- **Unwinding stays** (`panic = "unwind"`, the tables, the backtraces): 1 MB in the core and 3 in the app. Only the C code of aws-lc has no
  tables any more; it calls no Rust.
- **A check holds the budgets** (`ci/size-check.py`): in `release.yml` on what it packs, and on Mondays in `test-weekly.yml` on a build
  with the same profile, for a pull request builds without it. With the files and changes of alpha 7 in them the Linux core has
  0.04 MB left, the Linux app 0.05.
- **New budgets (user, 2026-12-27, "yes"):** the musl core 11 MB (was 10), the Linux app 42 (was 40), the Windows app 32 (was 25). Amends
  2026-12-18. With the sidebar and its comments in them the three have 9.98, 39.97 and 29.98 MB. Building the app's own crate for size too
  takes 3.3 MB off it, for 4 % more work per full redraw of a terminal: not done, speed comes first.
- (agent, 2026-12-30) **One copy of what is generic**: pictures are decoded in one place of the app (`raster.rs`), the messages of a core
  read in the protocol's crate (`json.rs`), which is built for size. Before, three crates each had every decoder and encoder of `image`.
  OpenEXR, which only GPUI asks for, is no longer among what the file page shows; no browser shows it either.

## An agent typed by hand comes back with its options (agent, 2026-12-27)

The user's choice 4 of "What we take from Rex, Pi roam and Herdr". The values are the agent's.

- **What comes back** is what the harness table lists for each program: model, effort, profile, added folders that are
  still there and permission settings, as typed. A permission bypass the user typed comes back too; zookeepr adds none
  (AC-AGENT-28 stands for the table's own argv). A restriction of the tools is kept: without it the agent would have more
  access than the user gave it.
- **Never** a prompt, what picks a session or runs once, an option the table does not list, or a value that looks like a
  key or password.
- **Read from the process in front** of the shell when its hook reports the session, not from what was typed.
- **A program that says how it is resumed** (OSC 7577) still comes back by its own words.

## A server is back when the computer is (agent, 2026-12-27)

The user's choice 9 of "What we take from Rex, Pi roam and Herdr".

- **A wake-up or a new network address** tries every server that waits more than 5 s for its next attempt, once; the
  backoff's steps then follow from the start, and the cap of 5 attempts a minute holds. A server that is connected is left
  alone: `ssh`'s own keep-alive ends a dead link within seconds, and the first reconnect waits nothing.
- **What the system says** is read, nothing is polled: Windows tells the tray's window; Linux cancels a timer on the wall
  clock when it jumps and reports addresses over netlink.

## Programs may write the clipboard (agent, 2026-12-27)

The user's choice 11 of "What we take from Rex, Pi roam and Herdr": write, never read. Amends D44 and the audit point of
2026-12-18 on OSC 52. The values are the agent's.

- **Write only.** `OSC 52 ; c` (and the kitty protocol's write) with 1 byte to 1 MiB of UTF-8. A query is never answered;
  the other selections, an empty write and a longer one are ignored. No notice.
- **From every tab**, also a background one, to the app whose window had the focus last: the core sends it, not the view.
  After a quiet spell it goes at once, further writes of that terminal at most 4 times a second, the last one winning. A
  replay after a restart of the core writes nothing.
- **A setting** `[terminal] clipboard_write`, default on; an agent cannot change it. The risk, that any output can
  replace what is in the clipboard, is in `docs/security.md`.
- **A server's text is not cut** to 4096 bytes as its other texts are: a shortened copy is worse than none.

## A closed tab can be opened again (agent, 2026-12-27)

Asked for with "What was chosen from Rex and Herdr". Decided while building:

- **A note, not the program**: the core keeps the closed tab's record in `workspace.json`, written with the close
  itself, so closing is not slower. A command line is kept only for an agent started without a prompt; status, message
  and process are not kept. (2026-12-30: of one started with a prompt its options are kept, never the prompt. Without
  them it came back with more access than it had.)
- **How many**: the last 20, for at most 7 days; `[terminal] closed_tabs` (0 to 100) and `closed_tab_days` (1 to 365).
- **What comes back**: an agent resumes its conversation as after a restart; a shell, and a tab that ran a command,
  opens a shell in its folder, else in its worktree's. The tab has a new id. A tab whose worktree is gone is not
  offered, and removing a worktree notes nothing.
- **A tab whose program ended by itself** and was closed for it is noted too.
- **Keys**: `Ctrl+Shift+R` opens the last closed tab (a letter, so every layout has it); `Reopen closed tab…` in the
  palette lists them. For agents: `zookeepr terminal closed` and `terminal reopen`.

## `ssh` compression stays the user's setting (agent, 2026-12-27)

zookeepr does not ask `ssh` for compression; `Compression yes` in the user's `ssh_config` switches it on, for one host
or all.

- **It cannot be a default that he can overrule**: an option on the command line beats every `ssh_config` line, so
  `-o Compression=yes` would also override his `Compression no` (checked with `ssh -G`).
- **What it would save** (zlib level 6, flushed as `ssh` does, on captured data): twelve seconds of `top` output 124 KB
  to 6 KB, a diff 321 KB to 84 KB (77 MB/s of CPU), `rg` output 5 times, `ls` 7.6 times, screen paints 2 to 5 times in
  under 0.1 ms, history paints 4 to 8 times in 1 to 3 ms. A one-byte key echo grows to about 7 bytes, which the packet
  around it dwarfs. So it pays on a slow link.
- **Not measured**: throughput and echo time over a real fast network with it on; the test containers did not answer.

## The history of quiet tabs is compressed (agent, 2026-12-27)

The roadmap asked for a measurement first. Built, because it pays for the core and cannot be felt.

- **Memory of the core** with tabs full of history (12,000 lines of `ls -laR` in colour each), Linux, resident size:

  | tabs | empty core | full | quiet |
  |---|---|---|---|
  | 1 | 19 MB | 27 MB | 22 MB |
  | 10 | 19 MB | 89 MB | 30 MB |
  | 30 | 18 MB | 224 MB | 50 MB |

  History was four fifths of the core's memory at ten tabs, 6 to 8 MB a tab, and about a tenth of that compressed.
- **The app** is not concerned: it keeps the history of at most three tabs (the visible one and two hidden), however
  many there are. Its memory was not measured.
- **How**: libghostty's own page compression, lossless and undone by reading, so no crate and no format of ours. The
  core looks every 30 s; a terminal that did nothing since the last look is compressed, a step of at most about 1 ms
  at a time (2.5 to 5 ms for a full tab). A core without terminals is not woken for it.
- **What it costs on return**: reading a whole full history takes 1 to 5 ms longer (a paint of 10 ms became 11 ms at
  80 columns, 4.5 ms became 10 ms at 200).
- Not measured on Windows; where the library cannot give memory back it does nothing.

## A shorter mutation run (user and agent, 2026-12-27)

(The user: "3h long mutant build? is this really ok?" He agreed the same day to the full amount for the risky parts (terminals, updates,
saving, connections) and a sample of the rest, for more than half the time saved. How is the agent's. Amends D18a, "Development
speed", AC-BUILD-25.)

- **Every mutant of the critical modules, a third of the others.** Critical are those that gate a pull request (`ci/mutants-critical.txt`)
  and the rest of what the user named: terminals, connections, updates (`ci/mutants-weekly.txt`). The next third follows each week, so each mutant is
  tested at least every three weeks. Its third comes from what it changes, not from its line, so edits above it move nothing.
- **The unit tests of the changed module run first**, before anything else is compiled, then the crate's other unit tests, then the `fast_*`
  target with the module's name, and only then the rest is built and run (`ci/mutants-cargo.sh`). Of 13,963 caught mutants of the last full run a unit test of the crate caught 88 %, one of the same module 68 %. The verdict is
  the same: all 7,639 mutants of run 52108335417 came out as in the full run before it, one of them as a timeout instead of a failed test.
- **Shards of equal time, not of equal number**: fourteen (twelve until the first full run) instead of sixteen, neighbours together, nearly always one crate per shard, a worker per
  CPU. The first compile of the dependencies is shared within a shard (sccache).
- **The gate says no less than before.** At least 90 % must be caught, a run counts for 10 days, every shard needs a green baseline. New: the
  critical modules and the others are judged apart, so neither covers for the other; the sampled part must beat 90 % by three standard
  deviations (about 91.6 %), so that a tree below 90 % passes by luck once in 700 runs; and every planned mutant must have a result.
- **No kind of mutant is left out.** Those that do not compile cost 3 % of the time. Of the six kinds five had a missed one, and the sixth (a
  match arm deleted) costs 4 %.
- **Measured** on the same code: 1 h 55 instead of 3 h 35 from start to end, 12 hours of runner time instead of about 45. Eleven of the twelve shards took
  40 to 74 minutes, one 114, because it held `usage/http.rs`, which no unit test covers. Since then such files weigh more in the cut and
  the target named after them is built first. Replayed with the measured times, and with the modules added since, the shards take 57 to 79 minutes on
  an average runner; the first full run on `main`
  (52146992706) took 54 to 116, the longest on a runner 1.45 times slower than the median. Weighed with its times and cut in fourteen, the same mutants would take 52 to
  76 on the median runner, 109 at most on that slow one. The limit stays at 120.
- **What would change this**: a missed mutant in the two thirds of a week that let a real bug through.

## Majors that stay out (agent, 2026-12-27)

- **A new major is not taken for its number.** It stays out if the tree would then hold a second version of the crate, or if a program grows by
  it. The reason stands in `ci/deps-held.toml`; `just deps-check` lists it beside the version and says when an entry holds nothing back.
- Out for this: `jiff` 1, `windows` 0.101 and `x11rb` 0.14: GPUI 0.3.0 uses the older line of each. They come with the next GPUI. `zbus` 6 is in
  all the same, for a fix (next section).
- In: `miniz_oxide` 0.9 and `windows-sys` 0.101, whose lines were in the tree already. Their older lines stay for `png` and for `rustix`
  and others.

## A second D-Bus library for a fix (agent, 2026-12-27)

- **RUSTSEC-2026-0724**: zbus before 6.9.0 stops reading at a message with an unknown header field, so any program of the same user can cut
  another off the bus. No data and no rights are at risk. Without the bus our tray icon ignores clicks and no notification appears until
  the app is started again.
- **Our own use is on zbus 6.9.0**, one day after its release and against the seven days: only the fix of a named flaw may be taken early,
  after its diff was read, and it stands in `ci/deps-held.toml` until it is old enough. A bare `cargo update` stops at it until 2027-01-02;
  `cargo update <crate>` works.
- **zbus 5 stays beside it** for GPUI's accesskit, atspi and ashpd: screen readers, the desktop's dark mode, file dialogs. There is no 5.x with the
  fix. `deny.toml` ignores the advisory for them with that reason, to be looked at again by 2027-01-31. A fork was not made.
- **It costs 0.8 MB in the Linux app**, which had 0.8 left. The code for Wayland and X11 messages is now built for size too, and 0.05 MB are left.
- zbus 6 has no blocking calls any more: ours go through `zbus::block_on`, and a helper thread of zbus serves the tray's calls while nobody is in there.
- **Windows** (native, 10 tabs): the core's physical memory (private working set) goes from 73 MB to 16 MB, its
  working set from 98 MB to 41 MB. Its committed memory (private bytes) does not shrink: 76 MB full, 85 MB quiet. The
  pages are handed back as unused, not decommitted, and the compressed copy is new.

## Going back to the release before keeps working (agent, 2026-12-27)

The review found that alpha 6 did not start on alpha 7's state once a tab had been closed: `workspace.json` held fields
it does not know, at an unchanged version, and it refuses such a file.

- **`workspace.json` stays version 3 as alpha 6 writes it.** Closed tabs and the options of agents typed by hand are in
  `tabs.json` beside it, as the notes are in `notes.json`. Alpha 6 leaves both alone; going forward again they are
  there. Options count only while the record still holds the session they belong to.
- **`ui.json` is version 3** (the files sidebar). Alpha 6's app starts with its default view, says that the file is
  newer and does not write over it (read in its code, not run).
- **Checked nightly**: `tests/going_back.rs` runs the released core on a home this build filled. A later field that
  alpha 6, or whatever was released last, cannot read fails there.
- A home written by an unreleased build of 2026-12-27 that has closed tabs inside `workspace.json` is refused; it was
  never released.
- **From alpha 8 to alpha 7 with a zsh or fish that runs on and has a right prompt**: alpha 7 takes the mark before that
  prompt (`133;D;-133`) for the end of a command, so `terminal wait` there may report exit code -133. A new shell ends it.
- **From alpha 8 to alpha 7, the app's own files** (seen on Windows 11, 2026-12-31): `ui.json` (version 11) and the kept
  project lists under `envs/` (version 2) are newer than alpha 7 reads. It shows 4 errors, starts its window from the
  defaults and saves no window state; projects, tabs, settings and the pinned tab are there again on alpha 8. The README
  says so where it says how to pick a version.

## What a terminal shows back is no answer, and the wheel is no typing (agent, 2026-12-27)

From the review of this wave.

- **The wheel** as arrow keys (a full-screen program without mouse tracking) travels as its own frame kind, so it never
  makes the user's line unfinished.
- **`terminal wait --for TEXT`** ignores TEXT where it is part of what `terminal send` entered last; it then looks at
  the screen only, without that line.
- **`terminal wait`** for a command still ends with the first command that ends. Telling a second command sent ahead
  from an answer to a running program is not possible from shell marks, and a guess could hang.
- **`send-key ctrl+j`** counts as Enter.

## The editor for files (user, 2026-12-27)

- **`[files] editor`**, on the settings page under "Files and changes", because code in Notepad helps nobody. Empty is automatic: VS Code,
  Cursor, Zed or Sublime Text, whichever is installed first in this order; without one, documents open in their own program and
  the rest in the plain text editor, as before. On Linux `$VISUAL` and `$EDITOR` come first when they name a program with a window.
- **A program with arguments, never a shell.** On Windows `code` is a batch file, which reads a file's name as commands, so
  `Code.exe` behind it is started; a batch file with no known program behind it is refused with the advice to name its `.exe`.
- **Not from a repository**: no relative folder of `PATH`, nothing inside the worktree the file is in.
- A file or folder whose name holds a colon opens without its line: the editors would read a number behind it as one.
- Pictures, PDFs and Office files keep their own program (agent): an editor for text shows nothing of them.
- It starts a program, so it is the user's alone to change.
- What is opened goes on when the app ends (agent): the job that ends the app's helpers would have closed the plain editor too.
## A new app on the core of the release before (agent, 2026-12-27)

After an update the core runs on until it is restarted. A wheel frame it did not know ended the connection.

- **What the app sends that alpha 6 does not have** is listed in `zookeepr_proto::since` with the feature of
  `welcome.features` it needs: files and changes, comments, closed tabs, the wheel frame. Without the feature it is not
  sent and not offered; the wheel goes as plain input, as alpha 6's app sent it.
- **Checked nightly** against the released binary: every method it does not know must be in that list or be the
  command line's alone, a new frame kind fails a test, and the app's connection is run on the released core.

## A restriction is repeated whole or not at all (agent, 2026-12-27)

From the review. Where a value of an option that takes access away (claude `--disallowedTools` and `--tools`, pi and omp
`--tools`, `-t`, `-xt`, a codex sandbox or approval option) cannot be kept, because it reads like a key or there are too
many, the agent typed by hand is not started by itself: the shell comes back and says so. Also: a stop the user asked for
within ten seconds of a resume does not count as that resume being lost.

## What ends asks, whatever its tab was opened for (agent, 2026-12-31)

Closing the tab of btop or a dev server from `[[programs]]` ended it without a word, and `Close other tabs` all of them, while Quit asked (review).

- **One rule says what is lost with a terminal** (`TerminalInfo::lost_program`): the program in front of a shell, or the one the tab was opened for while it runs. Close, close others, removing a worktree or project and Quit go by it. A tab opened for tmux or
  screen loses nothing: its sessions go on.
- **The question names the program**, not the title it gives its tab: by the name of its entry in `[[programs]]` (Main), which the tab has too until the program sets a title, else by its file. The title that Windows gives a console at its start, and a shell puts back after each command, is not one the program set. The core keeps that name in `marks.json` and tells it (`program`).
  Of an older core it is the title. A shell opened that way (`terminal new -- fish`) counts as a program: its tab does not come back.
- **Removing a project asks a second time** where something runs in it, as removing a worktree does.

## A paint carries what is in force (agent, 2026-12-31)

btop as an added program heard nothing of the mouse (user). A paint wrote the modes by their numbers, and of the mouse's modes the last one set counts.

- **What a program can come back to is painted too**: its saved modes and cursor, the kitty key flags below those in force, each screen's cursor shape, the alternate screen by the mode it was entered with. libghostty tells most of
  that only by going back, so a copy of the terminal without its history does, for under 2 ms.
- **Not painted**: the text a program left on the alternate screen (47 alone shows it again), and a character set chosen for one character.
- `paint_modes.rs` compares a program that goes on in its own terminal with one that goes on in a painted one, by what the encoders send and what it is answered.

## Whose keys they are (user and agent, 2026-12-27)

From the second review: what an agent brought to the front took the user's next command, and typing right after a click on a notification was lost.

- **One rule**: keys are dropped only when something else changed the terminal in front while the user was typing. In doubt they go through: losing his words is as bad as sending them to the wrong place.
- **What a command brings to the front waits** until he has not typed for a second, his Enter included. After 10 s it does not come any more; its tab has a mark. So a page of the files or a password field never gets half a sentence, and nothing needs to be dropped there.
- **While something of his is open** (palette, search, a dialog or its password field, the settings, the find line, a comment, a filter) a command
  takes nothing away and brings nothing: its tab has the mark. He may think for longer than a second in the middle of a name (third review).
- **What cannot wait** (a tab that is closed, a worktree that is removed) takes no keys for a second and until he stops, and says so.
- A click on a notification or in the tray, a second start of the app and going to its window are his doing like a click inside it.
- **A second start always brings the window**, also with something of his open, which stays as it is (fourth review: it did nothing then).
- **A comment is on the lines he saw** (fourth review: it was saved on others when an agent changed the file while he wrote). `changes.note_add`
  carries how they read and the two lines on each side; the core finds them by that, and a line that reads like others only with something of
  what stood beside it. When they are gone the comment is outdated from the start, with the old code: never on whatever stands at the number.
  - Fifth review, measured on the last 400 commits here: a line that says nothing (`}`, an empty one) is no company; more than half of the up
    to three telling lines on each side must be there; the same number alone is no proof, as a twin may have moved there. So 5 of 10,981
    changed and 11 of 77,930 untouched lines near a change end on another line, and 2 % are outdated though they stayed (5 to 7 % of those
    right beside a change, sixth review): in doubt he is told.
  - Whether the code stood once in the file is kept too; the app reads the file for it when a box opens on a comparison.
  - The core keeps what he saw, neighbours included, and never what stands there when he saves.
- **Every worktree has its own words** (sixth review: the page has one field for all, and a box was told from another by a number that each
  worktree counted from 1, so one text replaced another). Numbers of boxes and of questions to a core are of the whole app now.
- **Over another file the box has its own room** above it and names the file it is about; a picture stays in sight.
- A comment over another file takes at most half of the page and is scrolled then.
- Known and left: a file renamed and committed between two looks says `cannot read` under the box; the text stays, and once saved the comment
  is on the new name. A note on a file over 64 MB is refused with `there is no file` on that side. The tooltip of a row keeps the branch it had
  until the pointer comes back. A branch switched outside while the app was away has its old name until its project is looked at.
- **Explorer gets every path in quotes**: it takes a comma for the end of a path, and what stands before one may be a program.
- A list of more than 5,000 changed files has no line count anywhere: a part of it was shown as the whole.

## Pi and omp have their own marks (user, 2026-12-27)

Both stood under the icon font's general π (`md-pi`, `md-pi_box`), which neither uses. Their assets are now drawn after the marks on
https://pi.dev and https://omp.sh, in one colour like every chrome icon, as OpenCode's is; amends D28. The website uses the same outlines.
All other marks were then held against the originals: Windows had the slanted one from before Windows 11 and is drawn as four squares now.
Claude, OpenAI, Copilot, OpenCode, Ubuntu, Arch and Tux were right. Codex as an agent (tabs, lists, choosers) has its own mark, the cloud with
`>_`; its usage keeps OpenAI's, which people know as the account that the limits belong to.

## Which forms of a restriction count (agent, 2026-12-27)

Second review. Besides the tool and sandbox flags: codex `-c`/`--config` of a permission key (`sandbox_mode`,
`approval_policy`, `permissions.*`, `features.*`, `mcp_servers.*` and the like), its `--disable`, profiles, and short
options with the value in the same word; claude `--settings`, `--setting-sources`, `--strict-mcp-config`, `--safe-mode`,
`--bare`, `--permission-mode`; pi and omp `--no-tools`, `--no-mcp`, `--no-extensions`, extensions and hooks (one may be
the gate), omp `--config` and `--only-mcp`. All are repeated as typed, or the agent is not resumed. Not seen, and so not
repeated: environment variables set in front of the command (`OPENCODE_PERMISSION=…`, `CODEX_HOME=…`) and settings in
files the program reads by itself. A shell alias is seen, as the program gets its arguments.

## A restart or crash of the core, for lines and waits (agent, 2026-12-27)

- After a crash the half-typed line is read from the restored screen (text in the shell's marked input area), so a
  message still waits for it. Known and left: without shell integration and in an agent's own input nothing says it.
- `terminal wait` and `agent wait` whose core went away ask the next one again for the time left, for up to 30 s of
  looking; they start no core, so after `Quit zookeepr` they end with `unavailable`.

## The user's line and a command's end: the rules (agent, 2026-12-28)

Four rounds of review each fixed one key and opened the next hole: a key that usually empties a line does not always
(Ctrl+C leaves a completion menu, Ctrl+U takes only what is before the cursor, Enter continues an open quote, Esc twice
does something else in each agent). So no key ends a line.

**The line.** Any key of the user's begins one, in every program. It ends only by proof; without one a message waits,
and ends `busy` after a minute. The proofs:

1. A shell that marks its prompts runs something (`C`), which takes what his last Enter sent, not what he typed behind it:
   the mark comes later than the key, and a paste of several lines into PowerShell is several Enters. Text typed behind it
   is there until the screen has shown it, or the shell has answered another key at its next prompt. omp and Pi mark
   their own messages (`A B C`, omp also `D`) each time they draw them: those are no shell's (`Spec::zones`), so they end
   neither a line nor a wait, nor the agent typed there by hand. A shell that resumes its agent while it starts says no `D`
   behind it: there a prompt that stands at the end of a piece of output counts.
2. The screen shows an empty input. At a marked prompt (`B`) that is its input area. An agent keeps the cursor in its
   composer, and how that looks empty is known per harness (`Spec::composer`). In any other program (a REPL, tmux, ssh,
   powerlevel10k, which draws its own prompt) it is the prompt the line began at, standing again with nothing behind it.
   Behind an Enter, the last key, it may be another one: with the same start and the same last sign (`cd`), or one that
   ends in `$ `, `# ` or `% ` (a shell behind a password). Not `> `, `quote> ` or psql's `db-# `, which ask for the rest.
   It counts once no key came for 2 s, for a program also no output, and not while text he typed may still be unread: that
   is until the screen has shown it, or the program wrote something after it and a second passed (omp stands still for
   seconds now and then, and first writes something else). What a program that marks nothing does not show (a password)
   stays unread. No look counts in the middle of a frame (mode 2026).
   In a shell a bare Esc holds until the next key: the shell reads the message as the rest of that key. When he clicks that
   his line is empty, zookeepr presses Ctrl+C there first (tried in bash, zsh and fish, in their vi modes too; Ctrl+G does not
   do in bash's), where the marks show a shell at an empty input. Anywhere else nothing goes in, and he is told to press it.
   The Ctrl+C goes 600 ms after the click: bash's vi mode swallows one that comes while it still waits for the rest of the Esc (500 ms), and
   would take the message for commands. On a slow machine it may do so all the same: then another click presses Ctrl+C again, and only
   an empty input on the screen lets the message in, no longer his word.
   The button does what it said when it was drawn: a second click of a double click and any click in the half second after
   it came do nothing (last look: the second click on `Show it` sent a message into his line).
3. An agent reports that a turn began, within 5 s behind an Enter that was his last key. This serves the versions whose
   composer looks different.

**An agent's composer holds without proof too**, begun or not (review, round 6): anything in it but an empty first row is
text, wherever in it the cursor stands, since it may come from before the update, from before a crash, or from the agent
(Claude puts a stashed draft back). So does whatever stands where a composer was that zookeepr knows: a menu or a pager
would read the message. `send-key` is for menus and does go in there. What stays certain, since an agent nobody typed in
must not wait, the whole night through:

- An agent idle, at work or with a queue shows an empty composer, and a message goes in at once. Measured with nobody
  typing, at two window sizes, 56 messages to Claude, Codex, omp and Pi, at rest and at work: each went in within half a
  second. omp shows its next suggestion for half a second before that can be told from text: so long one can wait.
- Where a composer never looked as expected (a new version, one of an extension's), a message goes in once the agent has
  started: it took a turn, or shows text and was still for 5 s.
- What a command typed is not the user's until the agent took it: a message to an agent that is still starting may stay in
  its input, and the next one does not wait for it.
- omp's suggestion is known by its colour, that of omp's mark (`π`) in the status line. Without that mark or without
  colours it holds only where he typed, or after a core that said nothing of the line.
- After an update from alpha 6 or a crash no core says what he typed: an agent that shows no empty composer then (a draft,
  a question, a menu, an omp in an extension's shape) holds until it shows one. A planned restart hands over, for
  each terminal, whether he had a line there.

Keys that answer an agent's question begin none.

**Held though empty is harmless.** The app says that a message waits, also for a tab that is not shown, and one click
("My line is empty: send it") lets it in. An agent has no command for that: only the user knows.

**`ok` means that it went in.** (For an agent's first message see "A message answers no question that is the user's".) Behind a message into an empty composer, `terminal send` and `agent send` watch it for up
to 3 s: `taken:true` when the agent took it, the error `not_taken` when text still stands there, and neither where the
screen does not say.

What the five agents do with 28 key sequences is recorded from the real programs, with their versions, in
`crates/zookeepr/tests/fixtures/composers`, for omp in each of its shapes; `user_line` plays it. Record it again when a
version looks different, with the environment of our terminals and its answers to queries (`COLORTERM`, the background): without
them Copilot looks different. The others were checked so on 2026-12-30. `user_line` also presses random keys in the shells, whose own word is the truth of what is in the
line, and walks at random through the recordings; the message of a failure has the seed.

**`terminal wait`.**

1. `C` then `D`: the command ran; its code is known.
2. A prompt without `C` ends a wait only when no `C` follows: a prompt drawn anew (a resize, a wrapped line or a
   transient prompt on Enter, a slow part that arrived, the prompt of the command before) has its `C` behind it; an
   empty line or a syntax error has none. Behind an Enter on an empty line it has to stand 0.4 s; behind one that sent
   text, 3 s, since a loaded machine starts a command late and such a prompt is nearly always a redraw. The cost: a
   line that runs nothing (a syntax error), in a shell that says no `D` for it, is answered after 3 s.
3. A prompt that stands 0.4 s without `B` takes input (powerlevel10k puts its own `PS1` over ours).
4. `--for` looks from where the last text was sent: libghostty remembers that row (the first one of a marked prompt) through
   scrolling and new sizes. A cleared screen begins anew at its top. The alternate screen is looked at whole. The line
   before was searched for, which a clock at the right of the prompt hid. While the shell has not begun the command, what
   it shows may be its suggestion and does not count; one that never says when it begins (cmd) gets a second. In an agent,
   and a program with a screen of its own when the text was sent, it is what stands below that text, as before.

Known and left: "Known and left" in ROADMAP.md.

## The provider's answer is the usage (user, 2026-12-27)

A limit reset in Claude gives usage back inside a running window, and zookeepr kept the older, higher number until the
window ended, the reload button included: it assumed that usage only grows inside a window. It does not (Claude and
Codex both give resets). Amends D48, D50, PLAN §Usage, AC-USE-11 and AC-USE-15.

- **A poll is the truth** (user): a newer answer replaces the held windows, lower or not, whatever they came from, and a
  limit it no longer names goes. A cached answer (Copilot CLI) older than a held poll is ignored. So the reload button
  always shows what the provider says now.
- **A Claude status line may only raise a value** (agent). Several sessions post it, and one that has not asked anything
  repeats its old numbers. What a terminal only repeats says nothing. A lower value in the same window asks for one poll,
  as an automatic one (watched, polls on, no backoff or `Retry-After`), 30 s after the last request at the earliest, and
  is shown only if the poll agrees. A later reset time is a new window and is taken. After a poll has lowered a window,
  status lines do not raise it to the old number again until a poll shows as much.
- **Without polls** (`usage.claude.poll = false`, or the last poll failed), the status line is all there is: what a
  session newly says is shown, lower or higher. A reset then shows with the next answer of any running session.
- **The model week** (Fable) is in no status line: it follows with the poll that the lower five hours ask for.
- **Every environment's core reads for itself** (D49, unchanged): the app shows the selected environment's reading and
  never mixes them. Another core may still hold the number from before a reset until it polls, when its environment is
  selected and its reading is 5 min old, or with the reload button.

## Going back after a restart with a half-typed line (agent, 2026-12-27)

The word that a terminal's line is half typed at a hand-over is kept in `tabs.json`, not in `workspace.json`: the
release before refuses a record with a field it does not know and does not start. Next to it is that a terminal has no such
line: a terminal in neither list was left by a core that did not know, or crashed. `tests/going_back.rs` hands its
terminals over to the released core, not only stops and starts it. The app's own files are not part of it.

## A worktree shows its branch when its name does not say it (user, 2026-12-28)

"Maybe add the real branch name there so I know it, in some dimm text … so I know that s5 is basically the next branch."
Dim behind the name, as an aliased worktree had it: in the tree, the Agents rows, `Go to session` and the worktree rows
of the palette. Not where the name is the branch, also as `worktree create` makes it fit for a folder. Attention rows are
too narrow and do not show it; their tooltip does. The changes page names no worktree. A tab's tooltip has it in brackets
behind the worktree ("the branch name you added, if you hover I don't see it there too").

## The start with the sidebar open (user, 2026-12-28)

From the user: "diff is still not working at the start. I needed to click a branch first even though it was selected. Also the branches were not loaded at first."

- **The cause**, since the sidebar exists: to a core of another build the app says one thing first, whether it can restart, and sends nothing
  else until that is answered. The sidebar took it for connected and asked at once; the app itself refused these questions, and nobody asked
  again. So it was after every update with terminals open. It asks now once the core takes requests.
- **From the first frame** the sidebar shows what the user left, of a core of this computer that is still to answer too, and says that it loads.
- **What he looks at comes first**: the status of his worktree before those of the others, and beside the two git processes that refresh
  projects two more for what somebody waits for. Two slow repositories held back every question of the sidebar.
- The app does not wait for git to list its projects: it has the lists of its last run. The branches in them stay until git names others.

## Clone in Add project (user, 2026-12-28)

"If I wanna add a project but I didn't clone the repo yet I wanna do it in the add screen."

Of the first version, which offered `Clone to <folder>` beside the project added last: "nah I don't want a default location? like if I add project and it
is a git repo then the clone another folder is always. So basically. It should behave like opening a folder but in that case I specify it". And: "I select
repoA then I have a location selector. There I chose ~/somefolder and there the clone should happen that is then opened".

- **Cloning asks where, always.** An address gets one row, `Clone <name>…`. Enter goes on to `Clone <name> to ›`, a step like adding a folder: empty,
  with the home's folders, Enter on a row goes into it. No folder is suggested or remembered, not even the last one.
- **What he chooses is the folder it goes into**: `~/somefolder` gives `~/somefolder/repoA`, an empty folder too. One that is not there is the
  repository's own. The first row says the whole result before Enter, and one Enter after typing takes it. The same repository is only
  added, whether he chose it or the folder around it; anything else that is there stays, and the clone gets the next free name (`zoo-2`).
  When it is done it opens like a project added by hand.
- **Escape goes back to the address**, and so does Backspace in the empty field (agent).
- **The command line does what git does**: `project clone <address>` clones into the current folder, `project clone <address> <path>` to exactly
  that path, which must be free or empty (agent; before, a separator at the end meant "into").
- **The core judges, the window only hints** (agent). Both read addresses with the same pure function (`zookeepr-proto/src/repo_address.rs`), and
  the core reads again what it gets. It alone knows its disk. `owner/repo` stays a folder: it is one as often.
- **An address with a password or a token is refused**, with a sentence that does not repeat it (agent). Passed on, it would stand in `ps`, in the
  repository's config and in what git says when it fails. Git's own sign-in does without. A plain user name is fine; what a copied address
  has behind `?` or `#` is cut. The user of an SSH address may be long and random, as AWS CodeCommit has them: it is an account, and the key
  signs in (agent, 2026-12-30).
- **No checkout is or lies in a Git directory** (agent, 2026-12-30). What a repository brings along would be the configuration git reads for the folder
  around it, and that runs commands. An address whose folder would be `.git` is none, in every spelling some system takes for it: another case,
  dots and spaces at the end, `git~1`, a stream (`.git::$INDEX_ALLOCATION`). A chosen folder is refused where its path, with links followed, has such a
  part or lies in a bare repository; looked at when it is chosen and again when the folder is made.
- **Signing in is git's** (D51). Measured on his machine, a private repository fails over `https` in WSL and works over SSH, so an `http(s)` address
  that wants a sign-in is tried over SSH by itself, and `origin` is what worked. `ssh` may ask nothing there (`BatchMode`), so an unknown host
  fails; zookeepr never accepts a host key. A user's own `core.sshCommand`, `GIT_SSH_COMMAND` or `GIT_SSH` runs as he wrote it. On Windows
  the credential manager may open its window. Where GitHub knows the user but he has no access, it says "not found" and not "sign in": then
  SSH is not tried, because every mistyped address would be.
- **Nothing half looks whole** (agent). Git works in a folder of the clone's own beside the target, which gets the target's name when git is done;
  in an empty folder that is there, inside it, and `.git` is moved last. A cancel, a failure or a stop deletes that folder and the parents made
  for it, nothing else. `clones.json` names them, so the core after one that was killed cleans up too. In there the checkout has a name of ours,
  whatever the repository is called. Windows moves no folder with an open file in it, so the move is tried for 2 s (agent, 2026-12-30).
- **A restart of the core ends a clone** within 3 s; the user who presses the button wants the restart. The silent one after an update waits, as for
  any pending work.
- **No total limit, but silence has one** (agent): 15 minutes until the server's first word, since a sign-in window waits for a person, then 5.
- **No submodules, no code of the repository's** (D34): `--no-recurse-submodules`, and git may speak `https` and `ssh` only, `http` only for an `http`
  address, redirects included.
- **Failures are one sentence**; git's words are in the core's log. The step the fault is about opens again, the folder's (no space, not writable, taken
  meanwhile) or the address's, with what he had entered, but not under the hands of somebody who has
  typed in a terminal since (agent): his keys would go into the field. Then the next `Add project…` does it.
- **A clone belongs to its core**, not to the window: it goes on when the window closes, and any window shows it. One that `zookeepr project clone`
  started is not shown in the window; its command tells how it ends. `project clone-cancel` is there because an agent can do what the
  window can.
- **An older core** (alpha 7 runs on after the update) is asked nothing: the row says that it cannot clone yet and that `Restart core` helps.
## PDF in the file page, and a bigger app (user, 2026-12-28)

Asked for with Markdown and SVG ("also pdf"). To the size it costs: "yeah just make it bigger i think we can live with that".

- **New budgets:** the Linux app 48 MB (was 42), the Windows app 38 (was 32); the core stays at 11. Amends the budgets of 2026-12-27.
- **The engine is `hayro`** (Rust without `unsafe`, Apache-2.0 or MIT). Measured before as a program of its own, built for size: 4.8 MB, 5.6 with
  the fonts and Asian tables it can embed; 1 to 16 ms a page. PDFium would be a C++ library to ship per system, MuPDF is AGPL.
- First pages, scrolling and zoom; selecting text comes later, if at all. So there is no search, no link that can be clicked and no form either.

Chosen for him by the agent when it was built:

- **Both the fonts and the Asian tables are embedded** (0.6 MB). Without them a PDF that names Helvetica shows no text, and one that names a
  Japanese encoding neither. The characters of a Chinese, Japanese or Korean font that is not in the file come from this system: one that has
  none (this PC has no Japanese one) shows nothing there. With one, tried by hand, the test page reads well.
- **One process per open PDF** (`--draw-pdf`), told the file once and asked page by page, with 1 GiB of memory and 10 s a page. It ends when
  the page is left. A page that breaks it says so, and the next one gets a new process.
- **The file comes in parts of 64 KiB** (`files.part`, a feature of its own; 4 MiB until 2026-12-30), 100 MB at most, for all of it is in the app's memory while it is the page
  of the worktree. The same question tells whether it changed. A core before alpha 8 cannot give it: one line says what helps.
- **100 % is 1.5 px a point**, 893 px for A4, or what the window has room for. A page has 12 million pixels at most and is blurred beyond.
- **The keys of the terminal's zoom zoom the pages** while they stand in its place. The zoom is forgotten with the file.

## Diagrams in Markdown (user, 2026-12-28)

"What about the diagrams like mermaid? how are they rendered? also can they do darkmode?" They were shown as code. He wants something well known ("no stars on
github" was scary) and takes the size for it ("ok if they are not that fast or not that small as long as they're still fast and lightweight").

- **The engine is `merman`** (MIT or Apache-2.0; Zed uses it, 617,000 downloads), with seven kinds: flowchart, sequence, state, class, ER, Gantt, pie. Any other
  kind and one with a mistake stay code. Tried with 18 diagrams, 10 of them ours, on this PC, each engine built for size:

  | Engine | Drawn | Look | Time each | Adds |
  |---|---|---|---|---|
  | `merman` 0.14.0, seven kinds | all valid | clean | 1 to 29 ms | 14.0 MB (22.4 with all kinds) |
  | `mermaid-rs-renderer` 0.3.1 | all, one with a mistake too | labels and boxes overlap | up to 384 ms | 3.5 MB |
  | `fermaid` 0.5.2 | all valid | clean | under 1 ms | 3.1 MB |
  | `mermaid-svg` 0.8.0 | all valid | texts cut off | up to 5 ms | 2.2 MB |

  `oxmaid` adds 15.6 MB and needs HTML labels. `fermaid` is a port of Obsidian's `pele`, which Orca uses, by one person and two months old: the one to look at
  again if it gets known. The engine stands behind one function, text in and SVG out, so that it can be changed.
- **In zookeepr's colours**, its fonts, hairlines and corners, on black; a colour that the file names stays.
- **New budgets:** the Linux app 62 MB (was 48), the Windows app 54 (was 38). He was told 60 and 51 as an estimate.

How it was built (agent, 2026-12-29):

- **`merman` 0.13.1, not 0.14.0**, which was three days old: nothing younger than 7 days is taken ("Dependencies before every release"). It draws every valid diagram
  of the trial. Without its feature `native-compact`, which changes no byte of them and is 1 MB; without `layout-shoal` 12 of 17 fail.
- **The words are measured with the app's own fonts** (`diagram.rs`). The engine guesses, too narrow for Geist: a note stood out of its box.
- **A diagram wider than the text** is made smaller down to 75 %, where its words can still be read, and scrolled to the side from there, as wide code is. Not a
  click that shows it large: ours are up to 4,700 px wide, so it would have to be scrolled there too.
- **What is wrong is said below the code**, with the line within the block. The last good drawing stays with that line under it, also when nobody is writing any
  more: no timer guesses when an agent is done. Opened anew, it is the code.
- **`init` changes nothing** but what the engine needs to read the text: the theme, the letters and the limits are ours. `style` and `classDef` keep their colours.
- **A `.mmd` file is a page with that one diagram**, not a picture fitted to the window as an SVG is: a wide one was too small to be read.
- **`ui.json` is version 7**, for diagrams among the kinds shown as code.

## Markdown closer to the app (user, 2026-12-28)

"same for markdown rendering itself btw if it is possible to behave more like our style". It was as large as on GitHub, beside an app of 13 px.

- **Text 13 on lines of 20** (was 14 on 22), headings 18, 16, 14 and three times 13 (were 24, 20, 17, 15, 14, 14) in weight 500, 24 above them (was 32). The other
  gaps went along: 12 between paragraphs, 8 below a heading, 20 for a list. A line is 680 px at most (was 720), which are as many letters as before.
- **Bold text and the heads of tables are 500 too** (were 600), or they would be louder than the headings: 600 is for matched characters and dialog titles alone (R0).
- Levels 4 and 5 look the same and level 6 is `muted`; their size is that of the text, so the space above and `fg_strong` tell them from it.

## Not started at login (user, 2026-12-29)

"start at login is auto enabled? please don't". `app.start_at_login` is off by default; amends D12. Up to alpha 7 the app registered itself with nobody asked.

- **An update takes that registration away** at the app's next start, for everybody who never set the switch: what the default had made goes with it. Who has set it
  in the settings or in `config.toml` keeps it.
- After a reboot the agents come back when zookeepr is opened, not at login (D41, D42 as before otherwise).

## A distro that was stopped (user, 2026-12-28)

WSL was stopped under the open app at 20:51 and ran again from 21:53, but not for zookeepr. "zookeepr command is not working on wsl and local installation
looks like this … even the most left bar is dim, second why won't it start up again?" The panel had a dim `Start FedoraLinux-45`; the banner said `Core
not running` with a bright `Restart core`, which did nothing. Refines D37 and D54; amends "Restart core", AC-STATE-06, AC-STATE-08 and AC-PANEL-38. The
faults are the user's, how they are solved is by the agent.

- **One place starts it: the banner over the terminal**, `FedoraLinux-45 is stopped` with `Start FedoraLinux-45`, as a server's reason and next step are
  there. The panel says the same without a button. From the click on both say `Starting …`, until that attempt has ended.
- **The click is the user's word** (D37), so no second question follows it, nor after the line on the Agents page, which names the start too. The palette's
  question stays for one case: he chose a tab, a project or a worktree of a stopped distro in the search. That names a place, not a start,
  and a boot takes memory and seconds he may not want.
- **No button of a connection may do nothing.** `Restart core` and `Start again` try at once, also when the minute's five attempts are used: that limit is
  for the app's own. The banner then counts from the click and says that it connects.
- **A distro that runs again is connected when the user is back:** when the window gets the focus, and when he selects an environment. One
  `wsl.exe -l --running -q` answers for all stopped ones, off the UI thread; it boots none, and an answer that fails connects none. Without a
  stopped distro nothing is asked, and no timer asks. Left alone: a hidden one, one in its first setup, and one whose core was
  stopped on purpose. A distro that never ran since the app started counts too: at the app's start it would have been connected as well.
- **Only what is of the past is dim:** the terminal's last frame, the tree's rows, the files, and the glyphs of agents whose environment is not
  connected. The dimming lay over the whole panel, its head, the search and the notice included. The rail was never under it; what was
  dim there was the icon of the selected distro. The selected environment's icon is now always at full strength. An unselected one
  that is not connected stays faint, as in the approved picture `c3-main`.
- **`zookeepr` in every terminal of the distro:** the next section.

## `zookeepr` in every terminal (user, 2026-12-28)

The command worked only in zookeepr's own terminals, and the user found it missing in his others: "zookeepr command is not working on wsl". Asked what to do
where a shell does not look for it: "yeah sure idk whats the industry standard maybe just a notice?" So it is done as Herdr, uv and zoxide do it. Amends D55;
D22 stands: inside zookeepr's terminals `<state>/terminal-bin` is first on `PATH`, so their `zookeepr` is the one of the core that serves them.

- **Where it is put:** on Linux `install.sh` links `zookeepr` and `zookeepr-app` into `~/.local/bin`. In a distro and on a Linux server the app's deploy links
  `zookeepr` there, making the folder where it is missing. On Windows `install.ps1` adds the program's folder to the user's `Path`, written through the registry with its
  type and every other entry as they were (`setx` cuts at 1024 characters and expands variables), and tells the open programs.
- **The way out:** `--no-link` and `-NoPath`, which also take away what an install before made, and which the app's updates remember. A plain install
  makes it again. `--global` and `-AddToPath` stay accepted and do nothing more, since written instructions have them. (agent)
- **An update brings it** to those who have zookeepr already: the app runs the new release's installer (agent).
- **One notice, and nothing else.** No file of a shell is ever changed. `install.sh` prints the line to add. For a distro or a server the core asks the login
  shell's `PATH` anyway (D40): where the app's link is there and no folder on it has a `zookeepr`, `welcome`, `core.status` and the `core` event say
  `command_hidden`, and the app says it once for each environment, in the notice bar, when that environment is looked at and nothing else is told. It stays until it is
  read, and `ui.json` remembers it. Ubuntu's login shell adds `~/.local/bin` once the folder exists. The deploy makes it before the core starts, so nothing is
  told there, and a new terminal is enough. (agent)
- **What is not ours stays:** a file, a folder or any other link with the name is left, and only our own link or entry is taken away, by the uninstall and by
  removing zookeepr from a server. A link of the app that the user deletes comes back with the next connection to a distro.
- **zookeepr installed in a distro or on a server by its own installer wins** (agent). The deploy sees its manifest and touches neither its command nor its
  links, so the bare name is the installed one. The app runs its own versioned copy beside it, and the terminals have the copy of their core. Where the
  installed command and the running core are of builds with another protocol, the command exits 3 with the hint to run `zookeepr core restart`;
  with the same protocol both work. When that zookeepr is uninstalled, the app's next connection to the distro links its own.
- **On Windows an install waits for the command too:** a `zookeepr` that runs from the install folder, `zookeepr agent wait` in another terminal say, keeps its
  files in use. An install then names it and changes nothing, as before; it is only likelier now. A core is no obstacle, it runs from its own copy. (agent)
- **Not on a Windows PC used as a server.** `ssh-connect.ps1` promises to change no setting there, its program lies in a folder of each version, and `Path` is a
  setting of that user's whole desktop. Who wants the command there installs zookeepr. (agent)

## Markdown and SVG in the file page (user, 2026-12-28)

From the user: "File Viewer should be able to show: Markdown rendered and SVGs rendered". Chosen for him by the agent:

- **Rendered at first**, with one button, a key (`v`) and a palette entry to the code and back. The choice is kept per kind of file, for all
  worktrees. The page keeps its place when it turns. What names a line (a comment, `n`, `file.md:12`, `--line`) shows the code of that
  file once and chooses nothing.
- **Text is 720 px wide at most**, in the middle, in Geist at the size of the code. Geist has no italic: Linux shows it upright and Windows
  bends it, so emphasis is weight 500 on both. `<details>` is always open, for a page that is read has nothing to fold.
- **Links** to the web open with `Ctrl` as those in the terminal, with the address in a tooltip: a text can say one address and mean another.
  A file of the worktree and a heading open by a click; nothing else opens.
- **Reading tells nobody.** No picture is loaded from the internet, it is a link with its text. Pictures of the worktree come through the
  core, which refuses for them what a symlink leads to outside (`files.read` with `own`). A core older than alpha 8 does not know that word
  and follows the link, as it does when the file is opened by hand; it goes with that core.
- **An SVG is drawn in a process of its own**, the app started with `--draw-svg`. Only that ends a hostile file for sure: a parser that
  overflows its stack takes its whole process along, and nothing in a thread can be stopped. It has 8 s and 1 GiB, one at a time.
  Of all that a drawing can name only what is embedded in it is read; the default of the library opens any path, on Windows `\\server\share` too,
  which would sign the user in at a stranger's server.
- **A light ground** (`#f0f0f0` with 16 px around) under a drawing whose lines would be lost on black, decided from its pixels; all others stand on
  black. A drawing without a size is 320 px on its longer side; nothing is blown up beyond its own.
- **Limits of a text:** nesting 40, 200,000 blocks, 100,000 cells, 128 columns, 5 s. Past one the code is shown and one line says why.
- **Its own blocks and its own painter**, not GPUI elements per block: only what is in sight is laid out, and a place is a block and the
  pixels above it, so nothing jumps when what is above changes or was guessed wrong.
- **No file ends the app or holds its window** (review of alpha 8, 2026-12-30). A README with an ordinary HTML table did the one, 40 KB of code
  spans in a cell the other. What holds for every kind of file on the page:
  - **A panic while it is laid out or drawn ends there** (`ui/guard.rs`, called once around the page and once around each painter): from the
    next frame on the file is its code, a log its plain lines, with `Shown as code: it cannot be laid out` over it. Where the code is what
    failed there is a line and no file. It stays so until the file is another.
  - **So does one on a background thread** (round 2 of that review): whatever reads, colours or tables a file, or decodes, draws or pages a
    picture, an icon from a distro or a server too, is started by one function (`aside`). An uncaught panic there ends the app; on Windows it would leave a callback of the system.
    The file is then its code without colours, or a line that says it cannot be read or shown, and its next version is read as ever.
  - **A frame costs what is in sight.** Whatever is laid out as a whole has a bound: a paragraph and a piece of code are cut, a row of a table has
    64 KB and a diagram 5,000 lines, past which it is code. Marks (code, keys, links, matches, the selection) are looked up, never
    gone through once for each other. The UI suite counts that work for the worst files known and draws random ones; it measures no time.
- **A picture beside a text is read again with the text**, at 100 KB a second for all in sight at most: a core far away gives them over the
  connection the terminals use. So a large one may be some seconds old.
- **`ui.json` is version 4**, for the kinds shown as code. As with version 3, the app of the release before starts with its default view, says
  that the file is newer and does not write over it.
- `pulldown-cmark` reads the Markdown (small, no dependencies of its own but `unicase`); `resvg` is what GPUI has in the app already.

## More kinds of files in the file page (user, 2026-12-28)

To a list of suggestions he said "small and easy things sure gifs too": changed pictures side by side, CSV as a table, logs with their
colours, GIFs that move. Chosen for him by the agent:

- **Changed pictures** (PNG, JPEG, GIF, WebP, SVG) stand where `Binary file` stood: the old one and the new one with their sizes in px and
  bytes. The core has a new method, `changes.file`, that gives either side as the comparison names it (index and file, commit and index,
  merge base and file), within the limits of pictures; a core without it leaves `Binary file`. The sides are asked for when their row is
  in sight and read again with the file's diff. An SVG turns to its lines by a button in its header, `v` or the palette, which is the
  choice kept for every SVG; a file with comments shows its lines.
- **A CSV or TSV file** is a table of the terminal's monospace, with the head at the top, rows of one height, columns as wide as their
  content up to 40 characters and numbers at the right (of a column: when most of its cells are numbers, so that one `n/a` does not turn
  it). The separator is the most frequent of `,`, `;` and tab in the first row. A selection is a rectangle of cells, copied with tabs as
  spreadsheets paste it; nothing is computed. A cut file leaves out its broken last row and says so below the rows.
- **A text with colour codes**, whatever its name, is the same page of lines without them: comments, named lines and `n` work there, and a
  comment quotes the file as written. A link or a `--line` therefore keeps the colours, unlike for the other kinds. Every other escape
  sequence is dropped; none reaches past its line. Italic, faint, reverse, underline and strikethrough are drawn too.
- **A GIF or animated WebP** plays on the page, in a Markdown text and among the changes while it is painted and the window is shown, and
  loops whatever its file says. A click stops and starts it; with less motion it stands until a click. A picture inside a link is opened by
  a click and cannot be stopped. A frame may have 4 million pixels and all that play at once 8 million; past that a picture shows its first
  frame. One thread per playing picture decodes one frame ahead and ends with it; no timer is armed for a picture that stands.
- **Copied cells end where their row does:** a file with one wide row among many short ones gave megabytes of tabs (2026-12-30).
- **A file that is empty, binary or gone is its line** (`Empty file`), whatever its kind, and there is nothing to turn to.
- **`ui.json` is version 5**, for tables and logs among the kinds shown as code.

## Notifications go by themselves (user, 2026-12-29)

Of a list of small improvements the user took four: "2,3,6,8 are pretty simple and improve it a lot no?" This one he was told as "Once you've looked at
the agent, the Windows notification goes away too." It extends D30. Chosen for him by the agent:

- **Looked at** is what it is for the cores (`app.view`): the tab in front, nothing over it, in the window that has the focus, once a way there of
  several steps has ended. The notification then leaves the screen and the desktop's list of past ones (the Action Center, GNOME's tray).
- **Or the agent goes on:** a "needs input" goes when the agent is no longer blocked, a "done" or "hit an error" when its next turn begins or the
  result was seen on another computer, any of them when the tab is closed. What a program told by `zookeepr notify` waits for the look alone,
  as nothing says when it is over. A lost connection takes nothing back: it says nothing about the agent.
- **Each by itself:** the notifications of other agents stay, and one that was taken back does not return by `Mark as unread`.
- **All go when the app goes**, for a click on one would lead nowhere. It waits half a second at most for a desktop that does not answer. After
  a crash the next start clears what is left on Windows, where they are found by a group named after the state folder, so
  that a dev build and the installed app never clear each other's. On Linux a notification is known only by a number that another
  program's may have after the desktop started again, so there the desktop's own rule holds after a crash. Notifications of alpha 7 and before have no
  group and go as Windows lets them, after three days.
- The app keeps 64 of them. The oldest beyond that goes too, as a click on it would open nothing.

## A hint that a branch is old (user, 2026-12-29)

The second of the four, told as "A small hint when your local `main` is far behind GitHub." On 2026-12-28 an old `main` had made merged work look new.
Chosen for him by the agent:

- **Under the choice in Changes**, only while such a branch is compared with: `main is 400 behind origin/main`, muted, one line. Pressed, it compares with
  `origin/main`. For every branch that follows one, not for `main` alone; without an upstream the branch of the same name at `origin` counts.
- **From 10 commits on.** A few are everyday and a line that always stands there is read by nobody. The rows of the choosers go on
  counting from one: there the number stands beside others.
- **In `New worktree › from ›`** such a branch ends in `400 behind origin/main`. The default base was never the problem: it is `origin/main`,
  fetched just before (D33).
- **No fetch by itself.** The number is as old as the last fetch, which the user, his agents and each new worktree make. It costs one `git rev-list --count`
  with the list of branches (`changes.bases`, which now takes the branch compared with; `zookeepr changes bases --against main`).

## Pinned tabs (user, 2026-12-29)

The third of the four, told as "Pin an agent: it always stays on top." The first form put the pins on top of the `Agents` list. The user on that: "pin tab is
shit why is it in agents tab? and not just on top???" What is not marked is by the agent.

- **A section `Pinned` of its own on top of the panel** **[user]**, below the search row and above `Attention`. It is there only while something is pinned.
- **One row each, agents and plain terminals alike** (a dev server, a log): the sign, the name, the pin. A click goes there. No time and no second line: it is a place to
  go to, not a report.
- **A pin changes nothing anywhere else.** A pinned agent has its row in `Agents` in that list's order and folds there as every idle one, and one that asks shows its sign in
  `Pinned` and stands in `Attention` as every other. A plain terminal is in neither.
- **In his order.** A row is dragged to its place, or moved with `Ctrl+Shift+↑`/`↓` when it has the keyboard; a new pin comes last. The order is the app's, in `ui.json` (version 9), as the
  pins of several environments stand in one list and no core knows the others' tabs.
- **Six rows at most, then it scrolls**, and in a short window it gives way down to one before the other sections go below their least.
- **It belongs to the tab, in the core:** every app sees it, it survives restarts, and a closed tab that is opened again has it. A core older than this
  one is not asked to, and there the action is not listed.
- **From the menu of the tab and of its row** in the panel. A tab had none: a right-click opens it now, or the menu key, as a palette like the menus of a project and
  an environment, with what there is to do with one tab (close, rename, pin, mark as unread). It is about that tab and does not bring it to the front.
- An agent can pin too (`zookeepr terminal pin`); the guide tells it to do so only when the user asks.

## Tabs out of sight (user, 2026-12-29)

The last of the four, told as "`+4` at the edge when not all tabs fit." It takes back the cut of the `+N` chip in the scope review. Chosen for him by the agent:

- **At each edge that tabs are beyond**, over the strip's end, so that the tabs do not move when it comes or goes; the active tab stands clear of it.
  A tab that is only cut is in sight, one without its icon is not.
- **One that asks shows there**, by the sign of its state before the number, not by colour alone. The number stays the number of tabs, as a count of those that ask
  stands in the rail already.
- **A press scrolls, it does not switch:** to the tab that asks, else to the nearest hidden one, with as many more as fit. The terminal in front is left alone;
  a list of the hidden tabs would be a second search.
- **Not in a strip with room for one tab only**, where two numbers would leave nothing of it.
## A distro is added by the user (user, 2026-12-29)

"any way on initial setup we only show windows. But via + it is either an regocnized wsl or ssh? so we don't just install ourselves like a worm without askin". Until now
every registered distro stood in the rail, and one that ran when the app started was connected, which put zookeepr's program into it. Amends D37 and D42, and
"WSL distros installed or unregistered while the app runs" (2026-12-22). What is not marked is by the agent.

- **The principle** **[user]**: "yes nothing is auto installed. I think that feels sneaky". Nothing is installed, and nothing is written into other programs' settings, before the user
  has said yes, and where he says it stands everything that lands outside zookeepr's own folders. The skill and the session hook have a yes of their own
  (`Set up your agents?`, D47): adding a distro is no answer to that question.
- **A new installation shows this computer and `+`** **[user]**. Discovery goes on reading the registry only. A distro that is not added has no launch, no connection and no
  file of ours on either side.
- **`+` offers the distros that are not in the rail and a server** **[user]**, in the palette as every choice of the app: name, `Running`, `Stopped` or `Hidden`, and last
  `Server over SSH…`. Whether they run is one `wsl.exe -l --running -q` when the step opens; until it answers no state is shown. With no distro to add, and on Linux, `+` opens the
  server dialog at once. The palette's own action is `Add WSL distro…`, beside `Add server…`. A hidden distro is in the step too, since it is not in the rail either; choosing it shows it.
- **The question comes with the choice** (user, 2026-12-29, after he had tried it: "for + why the text? just say when connecting that it needs to be setup?"). The step behind `+` and the
  server dialog have no text about it. Before zookeepr is put anywhere for the first time stands `Set up zookeepr in Ubuntu?` with one line in plain words and `Set up`; while it works it says
  `Setting up Ubuntu`. Where zookeepr is, nothing is asked: a folder `core` of ours says so. A newer version is not asked about, it is the same yes. The paths are in the README.
- **A stopped distro is asked about even when it has zookeepr**: looking would start it. The question says that it is started, and a yes changes nothing where zookeepr is.
- **A server** says first that nothing is there and writes nothing until it hears the yes, over the same `ssh`, so nobody signs in twice. What the user did not begin (the app's start, an entry
  written by hand into `config.toml`) asks nothing and shows `Set up…` over that server.
- **A command never says yes for him** **[user]** ("nothing is auto installed"): `zookeepr env add` and `env connect` get the same question in the window, with who wants it, and wait for it. That
  question starts on `Cancel`, because it comes while he may be typing. In the tray the command says who has to answer.
- **What prepares a Windows PC is on the settings page** (user, 2026-12-29: "also whats this set up this pc as server?"), under Environments: `Reach this PC from another one` and `Reach another
  Windows PC from here`, each with one sentence. Somebody who adds a server looks for neither.
- **Whoever has zookeepr loses nothing** **[user]**. Which distros are added is a list in `ui.json` (D9: the environments are the app's), by the GUID of the registration, so that a renamed distro
  stays and another one under its name does not come in. The first start without that list makes it from what the app before kept on the Windows side. A distro stays when its snapshot
  (`envs/wsl-<hash8>.json`) has a project or a tab, which only a core can have told, or when there is a snapshot and it was the selected environment, had something selected in it, was looked at
  while connected (`command_told`) or got a name, icon or colour. Older apps kept a snapshot of every distro they knew, so without one it is a registration they never met.
- **Of a distro that was only connected nothing tells**: its snapshot is as empty as that of one that never ran. It goes behind `+`: he never used it there, and that zookeepr went into it
  unasked is what he objects to. What is in it stays, and one click brings it back.
- **`ui.json` is version 6.** As before, the app of the release before starts with its default view, does not write over it, and connects every running distro again as it always did. Going forward
  again the list counts as it was.
- **A distro installed later is behind `+`** **[user]**. An unregistered one goes with its lists, and from the list of the added ones.
- **`Remove WSL distro…`** **[user]** is in a distro's menu and on the settings page, with one question that says what still runs and what stays there. Its link ends, and the app forgets its place, its
  selection and its snapshot; name, icon and colour stay in `config.toml`. **Nothing in the distro changes.** The removal of a server with everything on it runs a script over `ssh`, made and
  tested for that connection; a distro needs its own, for the keeper on the Windows side too. The uninstaller of the Windows app takes zookeepr out of every distro that has it, also of removed ones.
- **`zookeepr env`**: `list` names the distros that are not added, with the sentence that only the user adds them. Every other command on one of them is `needs_user`. `env remove` takes a distro out as a
  server; the terminals that run there and `--force` count as for servers, the caller's own is `caller_inside`, and the user reads who did it.

## What a tab can do and tell (user, 2026-12-29)

Picked by him from what other terminal managers have. In his words where quoted; the rest is by the agent.

- **The menu of a tab** **[user]**: "rename, close others, copy path", "but still able to rename". `Close other tabs` asks once, for all together, and only where a program or an
  agent works in one; pinned tabs stay, as a pin says that one is to be kept.
  What closes stands last, in this and every menu: the first row is chosen when a menu opens, and a right-click and `Enter` closed the tab.
- **To another worktree** **[user]**: from the menu, the palette and `zookeepr terminal move --worktree`. The program goes on in the folder it is in: a running program cannot be
  told to change it, and a silent `cd` would type into it. Not by a drag, which would be a second way for something rare.
- **A new tab beside the current one** **[user]**, done by the app with the `order` the core has long had, so it works with an older core. What an agent or a script opens
  goes to the end: it does not push itself between what the user looks at.
- **Runs, worked, failed, for every command** **[user]**, from the marks our shell integration sets (OSC 133). Only in tabs without an agent, whose own state says more. How it looks he decided a day
  later, below: exactly as an agent does. Not after `Ctrl+C`: the user knows. A program's own tab says by being there that it runs, so it has only its end. In cmd and in shells
  without our integration there is no sign rather than a guessed one.

- **A small picture on hover** **[user]**, "depends on the effort and performance": the last eight lines as text in the tooltip that is there anyway, not a drawing of the
  screen. Measured on his PC: 0.2 ms in the core once per tooltip, and 0.2 ms more in the one frame that draws it. Nothing is asked before it comes or while it stands there.

**The signs of a terminal's tab** (user, 2026-12-29). He saw a filled blue triangle for a command that runs and a white dot for new output side by side: "new info + play button looks really shit.
I am very sad to see that even with our existing ui you don't understand it at all". Neither was anywhere else in the app.

- **A tab has one sign at most, and it is one the agents have** **[user]** ("like our agents so A man inconsistencies", chosen from a picture): their arc while a command runs, then their tick or their error
  sign. It is the same component (`ui/status.rs`): size, place, colour, movement, tooltip. The second line of the error's tooltip is `Exit code 3`, where an agent has its message.
- **It behaves like theirs too.** The tick and the error go when he has seen the tab in the window that has the focus; what ends before his eyes shows neither. At the edge of the strip the number of the tabs
  out of sight has the sign of a command that ended, as of an agent. What is news is the app's to know, in memory: after a restart of the app there is none.
- **The arc comes after 1 s** (agent). The agents have no such rule, as none is done in a moment; `ls` is, and would flash.
- **The dot for new output is gone** **[user]**, with the one more word of the core at the end of a terminal's output that was made for it. `activity` is the pulse it was before.
- **The set of signs is closed** **[user]**. A new sign, a dot or a filled shape is shown to him in a picture first and built after his yes. `[signs]` in the spec has them all, and the rule `one-look` refuses
  others.

**The strip**, after he saw it with a file open ("also that looks weird: file and tabs open?? man check that") and pinned a tab ("pin tab is shit why is it in agents tab? and not just on
top???"). Amends "Files and changes in a sidebar", "Pinned tabs" and "Tabs out of sight":

- **The tab of a file is a tab like all others** **[user]**, beside the one it was opened from. It stood fixed behind the strip's end, with its cross always there, so that two tabs looked open.
- **It is one to the hands too** **[user]** (2026-12-29: "why is the file tab always last? Can't I move it? shouldn't it behave like a normal tab?"). It was last for good in two cases: when it was opened with no
  terminal in the worktree, and as soon as the terminal it stood beside was closed. Every new terminal then came before it. Now it is dragged, moved and passed as the others, and stays where it is put, also
  over a restart, for which the tab itself comes back (`ui.json` is version 11). It does not come in front then: a start shows the terminal.
- **Its place is the app's** (agent). The core's order is what the panel, the command and other windows show, and it knows no files. So `ui.json` keeps the terminals left and right of it, and it stands where the
  fewest of them changed sides. That holds whoever moves, pins or closes them.
- **Another file takes its place** and does not go beside the terminal it was opened from: there is one such tab, and he put it there. Several at a time is a question he was asked.
- **`Ctrl+Shift+R` brings it back** where it stood, if no terminal was closed after it. The list `Reopen closed tab…` is the core's and has none; the files opened last are in the search of the sidebar.
- **It cannot be pinned** (agent). A pin is kept by the core, on a terminal, and orders its list. One for this tab would be the app's own: a flag beside its place, and a place among the pinned ones.
- **Pinned tabs stand first and do not scroll** **[user]**, with a small pin in the place of the cross, which takes the pin away. The order is the core's, so the panel and every app agree.
- **The number of tabs out of sight is at the edge, never between tabs** **[user]**. With pinned tabs the left edge is between them and the others, so there is one number then, at the right.

## Your own variables (user, 2026-12-29)

"global ones and project/worktree specifics with overrides". The rest is by the agent.

- **Worktree over project over all** **[user]**, for new terminals and agents. What runs keeps what it began with, as every program does.
- **They are the app's, in `config.toml`**, as every setting: one place for all environments, to read and to change by hand. Never in the repository: a file there would be shared with
  others, and an opened project could set variables for the user's programs without being asked. A project is known by its environment and its folder, not by an id only we know.
- **Values may be secrets.** They are plain text in `config.toml` and, for terminals opened while no app runs, in the own folder of every core that was given them (this
  computer's, and those of the distros and servers that are connected), which only the user can read; the page says where one is set, and `docs/security.md` the rest; the app takes other users' right to read the file. A keyring was not taken: none is there in WSL and on servers. No log, error or banner has a value.
- **Every value is shown as it is** **[user, 2026-12-31]** ("I said we drop that secret stuff"): no guess by the name, in the list, the search or the window. Until then a name with `TOKEN`, `KEY` and the like read `hidden`.
- **A value too long for the system is refused, and left out where the file has one** (review round 6): Linux starts no program at all with more than 128 KB in one variable, Windows takes 32,767 characters, so one such value would stop every
  terminal. The banner about the file names it once; one that only becomes too long with the home for its `~`, or by all of them together (1 MB on Linux), is named in the core's log.
- **A section by hand counts as it is written**: with a slash at the end, or a distro in other letters. The page changes that one and makes no second.
- **`PATH` is refused** beside zookeepr's own names. It would replace the one of the user's shell and nothing would be found; no `$NAME` in a value is replaced either.
- **`~` at the start of a value is the user's home** (Main, 2026-12-30), alone or before a slash (on Windows a backslash too), on the machine where the terminal starts, as a shell reads an assignment: Claude Code does not read it and made a folder named `~`
  in the repository. Nowhere else in a value, not for `~name`, and not in quotes, which are part of the value. The file and the lists keep what was typed; a terminal gets the path, and its agent's conversations are looked for there.
- **In the menu of a project and a worktree too** **[user, 2026-12-30]** ("why are these not directly per right click?"): `Environment variables…` beside `Edit…`, for the one that was clicked and not the current one,
  and nothing else comes to the front.
- **A page of the settings instead of a list in the palette** **[user, 2026-12-31]**, from a picture: choose the place, find, read, change and paste a whole `.env` in one place. The palette list and its steps are gone;
  its entry and the menu open the page. The rest is by the agent:
  - **Added and edited in a window** **[user, 2026-12-31]**: "Completely unintuitive since it auto adds it". The first version had the fields below the list and wrote each when it was left, as every setting is; a new one stood in the
    list before it had a value. Now nothing exists before `Add` and nothing changes before `Save`. It is the Edit window that names and colours a project already has, so keys, buttons and the way back are the same.
    What was typed is not kept anywhere: `Cancel` and `Escape` drop it.
  - **The file changes only by `Add`, `Save`, `Remove`, `Paste .env` and `Undo`**, by one press each, only the variable and the place it is for. A window that is open while the file changes writes to the one it was opened for or
    says that it is gone. What he left as it was follows the file: a new name alone does not bring an old value back. A value a field cannot hold as it is (a tab, an escape character, a carriage return) is only read, with where to
    change it. Random walks against a plain model of the file prove it.
  - **`Undo` is one step** **[user]**, for `Remove` and a paste, which happen without a window. It leaves alone what somebody else has changed since. A line that was not understood is told by its number only, as it may be a secret.
    `$NAME` in a pasted value stays as it is: what it stood for in the project's own tools is not ours to guess.
    Nor is `PASS=#abc`: some readers take it as a comment, others as the value. It is left out and named as a line that needs quotes **[Main, after review round 8]**.
  - **For all terminals `HTTP_PROXY` and `http_proxy` are two** **[Main, after review round 8]**, also when the page is seen from Windows, which knows only one: WSL and servers get both. The page says which one Windows uses.
  - **`Change it here` copies a wider one** into a new one of this place, which counts from `Add` on. To type into a grey one could mean either place, so it says which.
- **No command for agents:** they see their own variables, and the others are none of their business.

## One press, one thing (Main, after review rounds 8 and 9, 2026-12-31)

- **A press does what it always does, everywhere.** Nothing is swallowed by default: the first rule did that and listed exceptions, and each one that was missing cost the user something (fast clicks on the crosses of tabs, a double click on a word in a dialog).
- **Only where rows move under the pointer by themselves** once one is chosen, the second press of a double click belongs to the row the first one chose (`ui/press.rs`): the lists of the settings, Attention, Pinned, Agents and the tree
  below them, the palette with its steps, found files. When the first press chose nothing there, a shaky one that became a drag for instance, the second one counts.
- **Every press on the cross of a tab closes one**, as in every browser. Only the cross that takes the place of a pin does nothing at the second press.
- **The repeats of a held key do nothing in a field or a terminal into which its own press moved the keyboard**, until the next press (`RootView::strays`). Keys that go from one thing to the next (`Tab`, arrows, `Home`, `End`, pages) repeat as before,
  and so does a key whose press an input method took.
- **No row of the settings moves while the button is down on one** (review round 11): the reason under a field and under a shortcut, and what others change in `config.toml`, wait for the release (`press::postponed`). A click on a control ends the typing first, then does what it does.
- **The keyboard is never on a part that is not drawn.** The page draws and focuses by the same question (`SheetView::draws`).

## A thing has a window, a setting applies at once (user, 2026-12-31)

- **Making or editing a thing** (a project, a server, a variable, a program) **is a window with `Cancel` and a button.** Nothing exists or changes before the button.
- **A single setting** (a switch, a choice, a field) **applies at once and has `Reset`.**
- **Nothing he typed goes away without a word.** A wrong value stays in its field with the reason when he goes elsewhere, and holds nothing: the setting keeps its old value until a right one, `Escape`, `Reset` or the end of the page.
  Another category is not the end: the text is there when he comes back (agent).

## `Tab` completes zookeepr's commands (user, 2026-12-29)

- **In our terminals only, by the shell integration** that is there already. Nothing is written into the user's shell files or completion folders ("nothing is auto installed. I think that
  feels sneaky"), so other terminals have none.
- **The program answers itself** from its own grammar (`zookeepr core complete`, hidden), so that no list in four languages falls behind it. It asks no core: names of tabs and
  worktrees are not offered, and the shell offers files there as before.
## The hands on the terminal (user, 2026-12-29)

He picked these from pictures; what is not marked is by the agent. Amends D28 (bold), D29 and AC-TERM-10 (the right click), D27 (one more movement).

- **Bold text is bold** **[user]**. Until now only its colour told it. JetBrains Mono Bold and Bold Italic of the release that is bundled already, 558 KB. Weight 700, which a program that asks for bold means;
  the 600 of the app is for its own text.
- **Clear everything** **[user]**: `Ctrl+Shift+L`, as `Ctrl+L` clears in a shell, and in the palette. The core does it, so that every window and the next start show the same. The prompt with what is typed there stays, as nobody
  draws it again. An agent draws its screen by its own memory of it, so there only the history goes. On Windows the console keeps a screen of its own that is cleared too, down to the
  row of the cursor. PowerShell and cmd draw their line at a row they remember, so at their prompt they draw it anew at the top: PowerShell when it gets `F24`, a key no keyboard has, which the shell integration binds; cmd when the
  console is as high as its line for a moment. cmd does not say when a command begins: there a line break behind the prompt tells it, not the program in front, as one of `start /b` leaves the prompt as it is. Another program that has the console read a line (`Read-Host`, `set /p`, cmd's own `More?`) goes on where that line was until its end. Not in the CLI: only the user deletes what a terminal shows, and `clear` does it from within.
- **A button to the newest line** **[user]**, there only while that is out of sight. **The thumb can be dragged** **[user]**: at rest nothing changed (3 px, only while scrolled back), under the pointer it is the thumb of
  the app's other scrollbars, in the padding, so it takes no cell from a program.
- **Scrolling is smooth** **[user]**: 120 ms for a turn of the wheel, the finger's own way on a touchpad, off with `Reduce motion`. Frames are drawn only while it moves. A program that takes the wheel still gets
  lines; the protocol has nothing finer. While a program holds its frame the picture stands still, and shows where the view went when the hold ends. A zoom goes to whole rows.
- **Selected text is copied at once**: a switch, off **[user]**, `[terminal] copy_on_select`, on the settings page as `Copy when selecting`.
- **A double click takes the whole path or address, three clicks a command's whole output** **[user]**. The number of a line stays out, since a path is mostly pasted where it would not work.
  Three clicks need a shell that marks its commands (the shell integration does); in an agent's tab they take the line, as its marks are not commands' output, and so they do behind an agent in a shell
  without marks.
- **A short "Copied"** **[user]**: the word of the settings page, in the pill of the zoom level.
- **No line breaks from the window's edge** **[user]**: it was so already, and is held by a test now.
- **File names are links** **[user]**, only what exists. The core looks, as it knows the shell's folder and is where the files are; the app asks when the pointer rests on a text (60 ms) or `Ctrl` is held. Only files of the
  terminal's worktree, as the file page shows no others; a path that leads out of it, a UNC path among them, is refused before any disk is touched, so that no output makes a computer sign in elsewhere.
- **A right click on a link** **[user]** opens a menu as every menu of the app is, a palette: open, copy. Beside a link it still does nothing; copy and paste by right click stay out.
## The small things of the panel (user, 2026-12-29)

Chosen by the user from an idea deck with a picture for each. How each is built is by the agent.

- **A folded project shows that something inside is done**: the `done` glyph beside the number of those that ask, which it had. A folded group shows both too, as it hides
  its worktrees the same way. The number of results stands in the tooltip: one sign is enough to unfold it.
- **The last words of an agent stand under its name** in `Agents`. The panel must not get restless or taller than good, so: only for an agent at rest, as the line of one at work
  changes all the time; not for one in `Attention`, which has its words there; and only when every row of the list has room for its line, else none. They are the status message the
  agent's own hook reports. A program that reports none with its end (omp does not) has no line; reading its conversation files for one was not done.
- **Added and removed lines on every worktree's row**, in place of the `*` that said only that something changed. In the green and red of the same numbers at the button for
  the changes. In a narrow panel the name goes first: where it would be cut, the `*` stays. The core counts them one after another while a window
  is focused, each at most every 10 s and all of them in at most a tenth of the time, so that thirty worktrees cost what three do; a number may be that old.
- **`Ctrl+Shift+J` goes to the next agent that needs him, finished ones too**, in the order of `Attention`, so that the key and the list agree. The action keeps its id
  `agent.next_blocked`, which was bound to nothing: who has a chord for it in `[keys]` keeps it. `J` was free and stands under the hand.
- **`Mark everything as read`**: a button at the header of `Attention` under the pointer, and in the palette. It takes the results and errors out. A question stays: it is answered, not read,
  and hidden it would wait forever.
- **`Last used` on top of the palette**, five actions, until something is typed. The deck's picture had ages beside them; the chords stay there, which is what one looks for in that place. Only
  what was run from the palette counts, as a chord needs no help. `core.stop` never stands there: Enter on a fresh palette runs the first row.
- **The project's name stays on top while its rows scroll**, as its own row with all it does, not as a copy.
- **Full screen with `F11`**, the browsers' key, a further exception to D29 beside zoom and paste; `"none"` gives it to the programs. The rail, the panel and the strip stay: they are what the app is
  for. The caption buttons go, as Windows does not answer them in full screen; `F11` or the palette leads out.
- **Projects and worktrees are dragged into order**, a worktree within its project or group: another place is a choice with consequences and has its own action (`Move worktree to group…`).
- **`Undo` after `Remove from list` and `Remove project…`**, in the notice above the terminal for 10 s and as `Undo last removal` in the palette after that. All comes back: the place, the names, the
  groups, and the tabs as closed ones do, an agent with its conversation and a shell in its folder; what ran in a shell is over, which the question before the removal says. The core keeps the last ten
  removals while it runs. `Delete worktree` has no undo: its folder is gone. All tabs come back however few closed ones are kept, and the comments on the changes; a project whose name another one has by now gets the next (`zoo-2`)
  (agent, 2026-12-30).
- **`Copy path of worktree`, `Copy branch of worktree`** in its menu and in the palette. The path as the environment writes it, which is what a terminal there takes.

## Git's counters have a colour (user, 2026-12-29)

"see the git diffs? can you color them", with a picture of the branches in `New worktree ›` (`↓955 5d`, `↑1 1w`, grey). What is not marked is by the agent.

- **`↑` is green and `↓` is red** **[user]**, as `git status -sb` shows them, and with the tokens the changes use for `+n` and `−n`. So there are two inks for all that git counts, also on a worktree's row that has
  both (`+214 −31 ↑2 ↓1`), and none of them is that of an agent's state in its place: a state is a glyph before the name.
- **Everywhere the app says it**: the worktrees' rows, the branch rows of `New worktree ›`, `from ›` and `Compare with` (there `400 behind`, the word with its number), and the line under the choice in Changes.
- **What stands beside them stays muted**: the age, the branch it is compared with, the `*`. The arrow, the sign and the word say it without the colour.
- Amends D27 and R8 (`type.roles.git_counters`: muted), which wanted no hue in a row but its glyph.
## Small things for the files (user, 2026-12-29)

Seven of the 44 he picked in a page of pictures. The words after each name are those he saw there; the rest is by the agent.

- **Search starts with the selected text** **[user]**: "Mark a word, press Ctrl+F, done". In the terminal and on the page. What goes over lines is no text to look for, so the line keeps the one it
  had, and pressed again while he is in it, it changes nothing. In a terminal the chord stays `Ctrl+Shift+F`: `Ctrl+F` is the program's there (2026-12-23).
- **Search in files and changes** **[user]**: "Ctrl+F works there too". One line for both, drawn by the same code, and `Ctrl+Shift+F` opens it on the page as well. It looks through a file, a rendered
  Markdown text (what is read, not its signs: `**to**tal` is found by `total`), a table's cells, a log in colours and the changes. Unlike the terminal's it goes to the first match from where he reads while
  he types, as in a browser, and `Enter` goes down, as a file is read. The changes are read whole for it, folded files too, whose match opens them: "no match" is never said of what was not
  looked at, and a file of which only the beginning is here ends the count in `+`. Lines left out between two changes are not looked through. A file over 2 MB comes cut, so this
  runs on the window's thread (`docs/perf.md`). Closed, the match he was at is selected.
  The matches are marked as in the terminal (`colors.input_selection`, the one gone to outlined), not yellow as in the picture he chose from: "make sure we don't get inconsistencies with colors or any ui/ux" **[user]**.
- **Not in PDFs**: a page is a picture that another process draws, and its words would need a question and an answer of their own there. The notice says it. Pictures have none.
- **`Find a file` shows the last opened ones first** **[user]**. In the empty field up to five of them stand over the tree with their time, the one on the page left out; the tree stays below, so that a click into the field
  takes nothing away. Typed, they come first among files that fit *equally* well: `main.rs` stays the first for `main.rs`. The 20 last of each worktree are remembered in `ui.json`; one that cannot be read
  is forgotten.
- **It understands `main.rs:42`** **[user]**: "Opens the file right at line 42", also `:42:7` as compilers write it, and `./` before it. The row says `line 42`.
- **Fold single files** **[user]**: "Huge files fold by themselves". A press on the header or `F`; from 2,000 changed lines on, and by name what a tool writes (lock files, `.min.js`, source maps, code from
  `protoc` and the like), with the reason in the header. No setting and no `.gitattributes`: a wrong guess costs one press. A folded file is not asked of the core. Its row in the list, a comment in it, a search
  that finds something in it and the box he writes in open it; one in conflict and one with comments that wait never fold by themselves.
- **No ticks for files one has seen** **[user]**: he had picked them, saw them in the changes and said "let's scrap that just add fold" (2026-12-29). The boxes, the count, the key and what the core told for them are
  gone. `ui.json` is version 10: versions 8 and 9 had them, only builds between two releases wrote those, and what they kept of the ticks is dropped.
- **Drag a file from the list into the terminal** **[user]**: "Its path is typed for you". The whole path, quoted as a dropped file's is, never Enter. The list and the terminal are on one machine, so nothing is translated or sent, in a
  distro and on a server too. From the tree, the search, the files opened last and the changes; a folder as well. While a file's page covers the terminal there is nothing to drop it on.
- "basially not too much programm interaction. Since for example I can open vs code easily in the terminal anyway" **[user]**: nothing here opens another program.
## A harness is one entry, and one that goes leaves nothing (user, 2026-12-29)

"ok so no hardcoded stuff and that is pluggable? so for example. Harness x is now bad person and we remove it, then we can just do that? You know robust Software Architecture", then
"ok do the claenup". Pluggable for us in the source: there are still no plugins that a user loads (D2). The rest is the agent's.

- **One entry in the core, one row in the app.** The core's `Spec` (`agent/harness/<name>.rs`) has every fact; the app's row (`vm/tabs/harness.rs`) has the mark and the default chord, and the
  enum, icon, quick launch, title, place on the settings page and the text for an older core come from it. The app's row repeats the key and the display name, since the actions are named before any
  core answers; `ci/test-policy.py` compares both, and the order, with the core's. Look and order did not change; only the row that a core of alpha 2 gets for its shared skill now lists the agents in the
  chooser's order, as its icons did.
- **Retiring takes two releases.** First the entry says `retired` and the app's row goes: the harness is neither offered nor started, its sessions do not resume, and all that zookeepr wrote for it is still
  known. Later its file is deleted, and one row stays in `agent/harness/gone.rs`: key, name, how its hook was installed and where, and the skill root it read. That is all a removal needs. The row
  stays for good, since a user may come from any release.
- **The update takes the hook out by itself** where the user had set the agent up, and says so. It was zookeepr's own text, nothing listens to it any more, and it would start zookeepr at every session of a
  program zookeepr has nothing to do with. Another zookeepr on the system that still keeps it is respected. The Agents page keeps a row for the harness: `zookeepr no longer supports <name>. It took its
  session hook out.`, with `Remove`, which takes the rest and ends the row.
- **The skill stays until `Remove` or the uninstall.** It still works for whoever runs that program in a shell, and other agents read the same file.
- **Old tabs say it in words**: `zookeepr no longer supports <name>`, with `Shell` and `Close tab`; `agent spawn`, `agent resume` and `terminal reopen` answer the same, and a shell whose hand-typed agent does not
  come back says it in a line. The same holds for a harness this build never knew, because a newer release was here before: it is called by its key.
- **Going back loses nothing.** Neither the tab's record nor the choice in `setup.json` is changed: the state `harness_unsupported` is told, never stored. The release before resumes the tab and puts the hook back.
- A shortcut the user gave a retired agent's quick launch is then an unknown action in `config.toml`, which is told as any other and not changed.


## Notices, sounds and a restart of an agent (user, 2026-12-29)

Part of the small things the user picked from a page with pictures: `A sound` ("Off until you turn it on"; "make it configurbale which sound. also let's plan some sounds that I can choose from"),
`Choose which`, `Command ended`, `Number on the taskbar`, `Restart, same chat` ("After an update or new skills"; "like we said not too much for now. most of this stuff is done by the harness and that
should stay so"). What is not marked is by the agent.

- **Restart agent** **[user]** is one entry in the menu of an agent's tab and in the palette, and `zookeepr agent restart`. The agent ends and comes back in the same tab with the conversation it showed, as an
  update brings the open ones back; the place, the name and the pin stay. It is offered only where a conversation is known.
- **It asks if the agent works or waits** **[user]**, and if something runs in the background of the shell it was typed into, which would end too. The core decides that, since it knows last.
- **An agent tab keeps the options it was started with**, by the rules of an agent typed by hand (2026-12-27), and so on every resume, not only here: until now a tab that `agent spawn` started with
  `--model` or a restriction of its tools came back without them. Where a restriction cannot be repeated whole, a restart is refused instead of giving the agent more access; what comes back after a restart
  of the PC did so without the options. Since 2026-12-30 it does not come back at all then, and says so ("A restriction never goes without a word").
  - (agent, 2026-12-30, first review of alpha 8) **In whichever way the session is named**: by its id, by the file of the one shown since `/resume` (Pi, omp), in a new session in place of one that is gone, in a closed tab opened again, and by an
    OSC 7577 command. That command is run as reported, with the options of the tab's launch behind it that it does not name itself; its own word on one counts, unless it allows more. A command of another program cannot take them: with a restriction among them the tab
    comes back by its harness's own resume.
  - **A command that cannot be read counts as a restriction that cannot be repeated**: nobody knows what it held. npm's `.cmd` and `.bat` on Windows are read. One typed by hand is read from its process, also behind an OSC 7577
    command, which gets the restrictions it leaves out from there. Where the command line holds nothing any more, what the agent told of itself counts in the same way.
  - `Update and resume` ends such an agent as little as one without a session, and the Agents page says that it keeps running as it is because its limits cannot be set again.
- **A command ended** **[user]**: a notification with the command, how long it ran and whether it worked. On at first, since he picked it, with rules that keep it rare: only a command he typed himself, that ran
  for 30 s or longer, in a tab he is not looking at (the rule of D30); none for one he stopped with `Ctrl+C`, for what an agent or a program started, or in a shell without the integration. The core decides, and says it
  once, as an event that is never stored: the text of a command is in no list of terminals, words that look like a secret are left out, and it ends after 80 characters. So a command that ran while the core was restarted is not told
  (agent, 2026-12-30): when it began, and that he typed it, went with the core.
- **Choose which** **[user]**: a switch each for an agent that asks, is done or failed and for a command that ended, below the one for all of them, in a category of its own, `Notifications`; in `config.toml` they stand in
  `[notify]`. What a program says by itself (`zookeepr notify`, OSC 9) goes with the switch for all.
- **A sound** **[user]**, off at first (on since 2026-12-30), made for zookeepr by `ci/sounds.py`: sixteen, each a third of a second, that he chose by ear from several rounds. Asks: Owl; done: Zookeeper's keys; failed: Turtle. Any of the sixteen can be
  chosen for each of the three, or none, or a WAV file of his own, and choosing one plays it. One volume for all.
- **A sound is chosen in its row** **[user]** ("sound isn't done via settings? do we always need an modal for that can't we add a select box with also a test sound button?"): in Settings a value of a fixed list is chosen from a
  small list at its field, never in the palette. This replaces, for Settings alone, the rule that the palette is the only chooser (AC-PAL-13). Only the three sounds had such a step; the few words of the other choices stay in their rows, numbers and
  paths stay fields. The box is the field that was there with the panel's chevron, the list has the palette's rows; nothing in it is a new sign. The button beside a sound plays the one in use, also while the sounds are off, and moving through the list
  with the keys plays nothing. The list shows the names alone; what each sounds like is told to a screen reader.
- **The app plays it**, never the core, so agents in WSL and on servers are heard on the computer he sits at. It comes with a notification and never without one: what is switched off or not shown makes no sound. The notification itself is then silent, so that
  Windows does not add its own (since 2026-12-30 one choice says who shows and who is heard). Two within 2 s are one.
- **Quiet when it should be** **[user]**: nothing is heard while do not disturb is on, a game or another program fills the screen, or a presentation runs. zookeepr itself filling the screen is no reason. While the screen is locked it is heard: he may be in the next
  room. On Linux only KDE says whether do not disturb is on; GNOME does not tell a program.
- **No sound library** **[user]**: Windows plays it with a function of its own, Linux with the first of `pw-play`, `paplay`, `aplay` and `canberra-gtk-play` that works, and stays silent without one. That is why an own file is a WAV file, of at most 10 s. A path
  is the user's to set, not an agent's: a file on another computer would be fetched with his sign-in.
- **The number on the taskbar's button** **[user]** is that of the window's title: the agents that need him. It is black on a disc in the colour of the tray icon's dot, since the rail's plain number would be lost on an icon, and goes when
  nobody waits. Windows, and on Linux the taskbars that take it from the icon of the installed app (KDE's, Ubuntu's dock); GNOME's own dash shows none. The tray icon stays as it is. No flash, as before (D30).

## One look for one thing (user, 2026-12-29)

The user wants zookeepr to look and behave the same everywhere: one meaning for a colour, one look for a thing, one word for it. An audit found 64 places that did not; he left the choices below to the agent.

- **An agent that needs an answer "waits for you"**, in the dialog, the notification, the tray, the tooltips, the palette and the help of the command. `blocked` stays the name of the state in the protocol and
  in what the CLI prints, since programs read it. `Next agent that needs you` keeps its words: it goes to finished ones too.
- **Yellow means an agent that waits**, and besides only the usage from 80 % and the letter `M` of a changed file, as in git. A setup that is out of date and an agent that is too old are told in the text's own colour. Red is what
  failed, what deletes, a wrong value and what a change took away; green what is done or new; blue what works.
- **A bar's sign says what it is about** (AC-STATE-38). Before, everything had the red plug: a server being set up looked like one that is lost.
- **One button** (`ui/button.rs`, `metrics.button`): a frame, the main one in weight 500, `Cancel` as bright as the others, and lighter under the pointer. A sign alone takes a click on 24 px, however small it is drawn.
- **`…` stands on what asks for more and on work that goes on.** `42%` has no space. Every bar and notice ends in a full stop.
- **`Remove group` acts at once and offers `Undo`**, like the other removals from a list. It asks nothing, since its worktrees stay.
- **Names stand without quotes**, save titles and names that programs and agents give, so that nobody takes their words for zookeepr's.
- **What removes something is last in every menu**, and a fresh menu never has it chosen.
- **The letter of a changed file is left of its name** in Files as in Changes.
- **`zookeepr changes comment`** is the command for what the window calls a comment; `note` and its kin still work.
- **`Copied`** answers everything the user copies (AC-COPY-15).
- **A tab keeps its width and its name under the pointer**, and its signs too: the cross comes over the padding at its end. A tooltip of the strip stands below the strip, not over the tabs beside the one it is about.
- **A program's name goes without `.exe`**, so a plain tab is `powershell` on Windows as it is `zsh` on Linux. What the user or a program called it stays.
- **What has no word says it in a tooltip** (AC-A11Y-13), and nothing that opens is wider than the window (AC-MODAL-44).
- **Checks hold it**: `ci/test-policy.py` (rule `one-look`) reads the words the app does not say from `[words]` in the spec and knows the files that own a colour, a sign and a button's frame, and `[signs]`, the closed set of signs; the scenes are walked for the rest.
- Left for a task of its own: the UI zoom does not reach dialogs, the palette and the settings.

## A small menu where one only picks (user, 2026-12-29)

**[user]** "about the modal I think do we need that always? aren't there places where just a context menu would suffice?", then a picture of it: "looks gucci". What is not marked is by the agent. It replaces "the palette is the only
chooser" (AC-PAL-13, AC-PAL-24, DD7, R13 and that part of D29).

- **Where one types, the palette; where one only picks, a small menu at the pointer** **[user]**. The menu is for tabs, projects, worktrees, groups, agents, files, changes, links, environments, the programs of `+`, the branches of `Against…`, and which
  agent gets the comments, the file or the question. The palette stays for the search, all commands and what has a field.
- **A long list that is searched stays in the palette** although one only picks there: the worktrees and groups something can move to, closed tabs, the variables, and the environments that can be added, since typing follows. So does the question whether a stopped
  distro starts, which a click on something else leads to.
- **What began in the palette goes on there.** `Compare changes with…` chosen from the command palette is a step of it, since the hands are on the keyboard; from a button or a menu it is a menu in the same place.
- **It dims nothing and does not move** **[user]**: frame, rows and shortcuts are the palette's. It opens at the pointer, at the row for the keyboard, and turns at the edges of the window. What it belongs to keeps its fill, so that one sees what is meant.
- **Few words** **[user]**, because one sees what was clicked: `Edit…`, `Copy path`, `Pin`, `Close`. In the palette the long names stay. A worktree and a file say `Show in Explorer` (Linux: `Show in file manager`) alike, as both open the same program.
- **No moves in the menus** **[user]**, by the picture: dragging, `Ctrl+Shift+↑`/`↓` and the palette do that.
- **The first row is marked** **[user]**, by the picture, and it never removes anything. Letting the right button go where it went down chooses nothing.
- **One list** for the menus and the select boxes of Settings (`vm/pick_list.rs`, `ui/pick_list.rs`), so that they cannot drift apart.
## One window to edit a project, group, worktree or tab (user, 2026-12-29)

The user on `Rename tab…`: "instead of just rename shouldn't it support the features of the edit project so custom icon+color?", and on the tabs of agents: "maybe we allow to override it for agents just not in
agents tab". He approved it on a picture. Amends D31 (icons for projects and groups alone), "Pinned tabs" and "Going back to the release before keeps working". What is not marked is by the agent.

- **The Edit window for all four** **[user]**: name, icon and colour, `Edit project`, `Edit group`, `Edit worktree`, `Edit tab`. The palette's step `Rename tab ›` is gone. The actions keep their ids (`tab.rename`,
  `worktree.rename`), so a shortcut the user set goes on working, and the palette finds them by `rename` too.
- **The first cell is how the thing looks by itself**: `None` for a worktree, `Default` with the program's icon or the agent's logo for a tab, as the window of an environment has it. The folder, which says "no icon" for a
  project and a group, is not in their grid: a worktree would show nothing for it.
- **A tab's own icon stands where its program's does** **[user]**, in the strip, in `Pinned` and in the palette's rows. **`Agents` and `Attention` always show the agent's own logo** **[user]**: there one looks for who it is.
- **A colour tints the icon that stands there, whichever it is; without an icon it shows nothing.** So the terminal's icon and an agent's logo take it, and the folder of a project or group does too, which was grey in the tree
  and tinted in the window. The icons in `Move worktree to group…` have the colours of the tree. The colour stays on a tab that is not in front, as a project's stays on a row that is not chosen.
- **A worktree's icon goes with the worktree**; a tab's survives the core, a move to another worktree, and closing and opening again.
- **A picture in a distro or on a server comes over the connection** (`files.icon`, AC-PROJ-44; Main asked for it, 2026-12-30). The core keeps its path alone, which Windows cannot open; on a server it was left out. The app asks the core there for the file,
  64 KiB at a time so that typing passes, keeps it 128 px wide, and never opens such a path here. `Choose image…` stays away for a server: the file would have to be put there first.
- **By the command too**: `zookeepr worktree rename` and `zookeepr terminal rename` take `--icon` and `--color` as `project rename` does. The guide tells an agent to do so only when the user asks.
- **`marks.json` holds them, and the pins**, beside `workspace.json`. Alpha 7 refuses a `workspace.json` with a key it does not know, and a pin was such a key: one pinned tab, and the core of alpha 7 did not start. No release
  had written it, but development builds had: their pins are read from there and from `tabs.json` once and moved. `tests/going_back.rs` now pins, styles and moves tabs, sets a variable and undoes a removal before it starts the
  released core, and finds all of it again after going forward.
- **`envs/*.json` is version 2.** Alpha 7's app does not read it and shows nothing of an environment that is not connected; it had refused most of them already, for the state of a shell's last command in them.
## Back and forward (user, 2026-12-29)

- **Two arrows at the start of the tab strip** **[user]**, picked from pictures, with the side buttons of the mouse. They go through the places he was at, over worktrees and environments. They are the arrows of the icon set, in the `+`'s size and colour, and
  always stand there: before the pinned tabs, without a tab too, so that no tab moves when a way opens.
- **A place is a tab**: a terminal or an agent, a file, or the changes, each in its worktree. The settings, a page and the palette are none, so back from the settings is where he was before. Not the line in a file. What closed is skipped, somewhere new drops what was ahead, 50 are kept, and nothing is saved.
- **No key by default.** `Alt+Left` and `Alt+Right` move by a word in shells and editors, and `Ctrl+Shift+Left` and `Right` select one. The two actions are in the palette and the settings, where he can give them keys.
- **The side buttons are always zookeepr's**, wherever the pointer is, also where the program in the terminal asked for the mouse, with or without `Ctrl` and `Shift`. The rule for clicks is another one, since a program that asked for them gets them; but no
  program ever got these two from zookeepr, so nothing is taken away, and back that works everywhere but over some terminals would be no back.
- **In a narrow window the panel gives way** for them, down to its minimum, then it collapses; at 640 px it is 180 px wide instead of 220. Then the free part of the strip, by which the window is dragged, goes from 46 to 24 px. The tab in front keeps its sign, a short name and its cross, and the number of the others stands beside it. The smallest
  window is 460 px wide for that, before 349.
- **A button that cannot do anything now looks like it** **[user]**: "nowhere to go yet shouldn't we indicate that better? Feels like we need clickable and disabled state". Its sign was `faint` beside `muted`, which nobody tells apart. It is now `disabled`,
  the value of `line_strong`, without a fill, a press or a stop of `Tab`, announced as disabled, and its tooltip still says what it is. The same for every button that is a sign alone (`ui::button::off`, held by the rule `one-look`): those of the page of the
  files, of the line that finds and of a sound set to none, too. `faint` stays for icons that say something, as a stopped environment.
- **It is exempt from the contrast minimum** (AC-A11Y-02), as WCAG 1.4.11 exempts what cannot be used: the limit stays 3:1 for everything else.
## Three clicks and the whole output (user, 2026-12-29)

"3 clicks doesn't copy the whole output only visible". The same output, copied in the Windows app from a core in WSL with his shell's settings, came whole every time; found on the way (agent):

- **A selected output goes on with its command.** It ended where the output stood at the third click, so `Ctrl+C` a moment later missed the rest.
- **A window that fell more than 4 MiB behind gets the history afterwards** (amends D46). It kept the screen alone until the tab was opened again: scrolling back ended there, and so did every selection. The core
  paints it once more, with the history, when the window has taken everything; at most one such paint for each 4 MiB dropped. Where the program ended before, that paint is the last thing it sends (agent, 2026-12-30).
- **`Copied` is true.** Windows gives the clipboard to one program at a time and says nothing about what is lost, so the text is read back there, tried again for a moment, and then refused with a notice.
- **The log has a line for each copy from a terminal**: how many rows were selected, how many lines and bytes were copied, how many rows the window holds. Never the text.
## One setting for notifications, and our own (user, 2026-12-30)

He had chosen sounds and heard Windows': "notifications don't work I only getting windows sounds". The switch above them was off, and the rows below looked active. He asked "any way we can not use windows notifications, but our own + sound? Since for example nerdfonts are not shown there", and "maybe instead of 2 sound+system we have one select box?
since they basically contradict themselves". He approved both on pictures. Amends D30 and "Notices, sounds and a restart of an agent". What is not marked is by the agent.

- **One choice, `notify.show`** **[user]**: `zookeepr` shows them itself with its own sounds, `System` leaves both to the system, `Only sound` ("can we turn that off so just sound is playing") and `Off`. So no two switches can contradict each other. The switch `notify.sound`, never released, is gone.
- **`zookeepr` is the default** **[user]** ("ok let's do that"), with sounds. **Who had them off keeps silence**: `os_toasts = false` of alpha 7 is read as `off` while the file has no `show`, without a warning, since he did nothing wrong. Settings writes `show`, and `Reset` takes the old key away too.
- **Settings shows only what counts for the choice** **[user]**: no volume and no sound where the system is heard, nothing below `Off`. An event is one row with its sound and its switch, `Reset` gives back both.
- **Our notification is drawn with the panel's parts** **[user]** (sign, logo, title, time, cross, message, place), and with its fonts, so the symbols of a Nerd Font are there. A tab's own icon stands on it as on the tab. No sign for what a program says or a command that does not tell how it ended.
- **All stand in one window**, which exists while one does and changes its size at a kept corner. One window each would be three surfaces, and would jump when one goes. Three at most **[user]**. It comes and goes at once: the app has no motion for such a thing.
- **It stands on the display he works on now** **[user]**, not on zookeepr's: with it on another screen he did not see them ("the notification is show where my windows was an not where I am now working"). That is the display of the window that has the
  keyboard, the desktop and the taskbar aside, else that of the pointer, else the primary one, asked for each new one; those that stand go there with it, and nothing moves without a new one. The window is opened anew there instead of being moved, so
  that it has that display's scale and work area from its first frame. A Wayland compositor tells a program none of this and chooses itself: Sway and Hyprland the focused screen, KDE the active one. There those that stand stay until the last one went.
- **It never has the focus** **[user]**, and is not in Alt+Tab or the taskbar. On Windows it is a bare window that no click activates; on X11 one the window manager has no say in; on Wayland a layer above the windows, below what fills the screen.
- **Eight seconds** **[user]**, standing still for all while the pointer is on one, and not begun while he is away: screen locked, or nothing typed or moved for a minute. One whose time runs out while he is away has all of it again when he is back.
- **None while he is not to be disturbed** **[user]**, by the rule of the sounds, and not later: Attention has what is open. **That notifications of zookeepr are off in Windows no longer counts**: that switch is about what Windows shows, and would have silenced the default without a word.
- **A second of patience.** The core tells of an agent that waits or is done at once, and some states flip back within the second. The app waits that long and tells only what still stands; an error, an ended command and what a program says come at once. No setting, as herdr has one.
- **GNOME on Wayland shows them itself**, silent and with our sounds: it has no way for a program to place a window. The line of the choice says so there. On Linux only KDE tells of do not disturb, and an idle time is known under X11 and GNOME; elsewhere the locked screen alone counts.
- **Whoever waits for good is told, whatever came before** (review, 2026-12-30). An agent that paused for a moment and asked 3 s later was never told of: the pause had used up the core's one event in 5 s, the app dropped it because the agent went on, and the core was silent
  about the real one. Now the app alone decides, by the state: an event only says which terminal to look at, for as long as the core may be silent; what stands is told after its second, or once the limit is over. So the limit puts off and drops nothing that still stands,
  for the servers' limit too. The core stays as it was, so an older one on a server or in a distro is told of as well. It says `quiet` of a terminal now; from an older one, a quiet agent that asked and was done within those seconds is told of as done.
- **None is lost with its window.** The system can take the window: a display that goes takes it along. Those that stand come back in another after a second, their time standing still until then, and are placed anew when the displays change. Where three
  windows in a row do not last five seconds, the desktop shows them. The same when the display cannot be reached; the app then stays in the tray and tries again with the next window. Without a session bus ours is shown as ever.
- **Nobody waits for a desktop that hangs**: half a second for whether he is there and may be disturbed, then he is and may; two for the tray, five for the desktop's notification. A player that does not end is ended after 15 s, a sound being ten at most.
- **A Store app in front keeps no notification back.** Windows says `QUNS_APP` for it, and already for an open Start menu (https://github.com/flexits/HotCornersWin/issues/14), while an app that fills the screen is `QUNS_BUSY` there.
- **Why not more of the system's**: Windows' notification takes neither our fonts nor our icons, and its sound is one of its own list. `System` stays for who wants them in the Action Center, and for who has a screen reader: GPUI cannot announce anything, so ours is
  heard but not spoken (`docs/accessibility.md`).
## Copilot's usage, wherever he is signed in (user, 2026-12-30)

"I installed copilot cli it doesn't show up the usage in wsl or the cli in new tab", and "I am authed in on wsl and it doesn't work". Of two accounts there: "why not show both?". Amends D48, AC-USE-19 and AC-USE-20. What is not marked is by the agent.

- **Why there was nothing**: the reader expected the cache of the Copilot CLI one level higher than it is, found no entry, had no `gh` to ask, and the app keeps still about what is not there. Three more faults lay behind it: Copilot rewrites its config at each
  fetch, which counted as a new sign-in and dropped the numbers; `gh` ran without the login shell's `PATH` and variables; and a reset in the past emptied an account without a word.
- **Copilot itself is asked first**, by the server mode its own SDK uses. It answers with its own sign-in, so no token comes near zookeepr, and nothing else has to be installed. Then `gh` with the same login, then the cache. No session is started and nothing is asked of a model.
  Not a version whose answer has the token in it (before 1.0.82).
- **It says what is missing.** A Copilot that is there and gives no numbers has its button, and the popover says in one sentence which step failed. Where there is none at all nothing is shown, as before.
- **Every account it knows is in the popover** **[user]**, the one in use first, each with its own numbers, and with their age where they are not of now. The rail follows the one in use alone. zookeepr never switches the account to ask, and never shows numbers under a name they do not belong to.
- **The numbers have their own age, and come from the version he uses** (review, 2026-12-30). Copilot answers from a copy for up to an hour, which read as "just now". It is asked to renew it, and the popover shows the age of what came. It also runs newer versions than the
  installed one; zookeepr asks the one he gets.
- **A sign-in that is gone is said at once** (review, 2026-12-30), and neither older numbers nor `gh` hide it. zookeepr goes on asking at its usual pace: nothing shows it that the same account signed in again. So the numbers come back without a restart.
- **AWS's `copilot` is not it** (review, 2026-12-30), here or among the agents. npm's package is known by its folder; any other `copilot` is asked for its version, once for each file. Until it has answered it counts as Copilot, since AWS's answers at once and GitHub's can take seconds.
- **What has no limit has no bar.** It stood there as 0 %, which reads as "nothing used" and says nothing. An account with no limit at all says so.

## An action means what was seen (agent, 2026-12-30)

A review found four actions that hit something else than the user had before him: `Close` in a tab's menu closed the file in front, `Close other tabs` emptied the worktree he had gone to meanwhile, and the palette took the
row of the tree pressed last, which nothing shows, or the terminal behind a file.

- **The target is fixed when he chooses**, and goes along to the end, over a question and over an answer of the core: the tab, the row or the environment of the menu; else the row the keyboard is on; else what is in front. A
  row that was only pressed is none. What is gone by then is left alone; nothing else takes its place.
- **`Close other tabs` keeps the list of that moment.** Going elsewhere before the core has answered changes neither which tabs close nor what he looks at. From a row in the panel it is about that tab's worktree.
- **With a file in front the palette has no `Pin tab`, `Edit tab…`, `Copy path of tab`, `Move tab to worktree…` or `Restart agent`**: they are the terminal's, which he does not see.
- **What is open stays while what it is about does.** When the current worktree or the tab in front goes by itself (a removal that ends, a program that exits), the palette's list of commands and a menu of what was current close: their
  rows were about it. The menu of a row, a file, a tab or an environment, a step of the palette and the Edit window stay, with what was typed, unless their own thing went. A terminal that ends behind a file was not in front, so nothing closes. Going somewhere closes them as before.
- **An answer of a core belongs to its environment, wherever the user is by then**: at another worktree or environment, or without a window. One rule for all of them (`ui/root/answers.rs`):
  - What he asked for is done where he asked for it.
  - What would ask him first is not done while he cannot be asked, and a notice says what keeps it (`Linux: Could not close the tab: npm is still running in main.`). A question about another environment would take the keys from what he does now.
  - Every end he waits for is told: a refusal, a request that could not be sent, a connection that ended before the answer. The core may have done it all the same; the lists show that once it is back.
  - Only what comes to the front comes where he is. A worktree made elsewhere is what shows when he goes there, with its shell, and a notice says that it is ready. The app no longer asks the core to bring it to the front, which pulled him out of the environment he had gone to.
  - **What he does meanwhile stays.** His is whatever is open over the window (a step, the Edit window, the palette, a menu, the error list, the Agents page), the settings and a find line he has opened since he asked, and a field he has written in since, by keys, by pasting or cutting, or by an
    input method. Nothing that comes by itself takes the front or the keyboard from it: an answer, an event, a command, a timer. A worktree that gets ready stands in the tree with its shell, a question does not open, and a notice says so. That a field merely has the
    keyboard is nothing: it gets it back when the step he asked in closes. Nor are the settings or a find line he asked from and has not touched since; a press or a key on the page touches it.
    - **One door.** The root knows whether he does something just now (`RootView::by_hand`), and what moves the front or the keyboard asks there (`may_come`, `may_ask`, `may_question`, `focus_shown`), so that no caller chooses. Only what hears him says that he does something: a key, a press or release of the pointer anywhere in the window (eighth review: the root alone does not hear one on a menu or a step that lies over it), an input method, a click on a notification or in the tray, a second start, the way to the window. Whatever says
      nothing is taken for what comes by itself, so that forgetting it takes nothing from him (seventh review: it was the other way round, and a timer opened a question over his filter). `front-door` in `ci/test-policy.py`
      keeps others from going around it. What waited for an answer and is his all the same, an Enter in a step or `Quit`, says so (`as_his`).
    - **A question that comes by itself** never opens over a field he has written in, whatever led there: a timer, or a step he closed. A notice says that it waits, and it opens once he leaves the field. The notice goes when nobody asks any more. The questions of a server's `ssh` that he connected himself since are what he waits for.
    - The settings stay when the current worktree goes away; behind them the next one is current.
    - A jump to a tab, from the search, the lists, a notification or the tray, that waits for its environment ends when he goes elsewhere, is at something else when the place is there, or the environment does not come. A server that is away is connected for it, as by
      `Connect`; the questions of its `ssh` belong to the wait, and its first failure ends it, which the banner tells. What cannot start on this computer (`ssh`, or what asks for it) is such a failure, and is not tried again by itself.
    - What he asks to be done where it is, such as closing another tab, does not give up what he wrote since he asked for something that comes to the front.
    - A worktree is not deleted while an agent works in its folder whose tab was moved elsewhere. The refusal names the tab and where it is. The app offers no way to force it, for he does not see that agent there.
  - **A tab that begins belongs to its worktree.** It took the keys of any other one he went to, so that a command ran in the wrong folder. It comes to the front only where he waits in it. The keys typed into it still reach it when he has gone on: it is
    attached behind the visible tab, or from another environment until it has them. Only with the window or the connection gone are they lost, and he reads that. However
    many begin at once, none is detached before it has its keys. The release of a key is nothing typed, and what is pressed in a tab whose program has ended is not lost for anyone.
  - **Lines that a program would run one by one ask only in front.** The question about a paste belongs to its tab. Where he is elsewhere by the time it is known, or at something else, the lines are not sent and a notice says so; he pastes them there again.
  - **A closed tab that opens again in another worktree** takes him there only while he waits for it. Otherwise a notice names the folder it is in.
  - A clone that failed elsewhere is told when he comes back, as before, since its step opens again with what was typed.
- **Pinned tabs first is a rule of the core's model**, for every way a tab comes, moves or returns, and for a file that a build without pins wrote. An index on the other side is the nearest place, no error, as one past the end has always been.
- **A tab opened again is in the worktree it was in.** It went by its shell's folder, so that one moved to another worktree, or whose shell stood elsewhere, came back somewhere else or in no list at all.
- **What cannot be sent is not lost.** The Edit window stays with what was typed, and `Undo` can be done later.

## Copilot is an agent (user, 2026-12-30)

"also yes add copilot cli": GitHub's Copilot CLI has what the others have. The rest is by the agent, tried with 1.0.129 (`docs/research/agents.md` §2c).

- **Last in the list, without a shortcut**, as OpenCode: nobody's keys move. It is called `Copilot`, as its usage is, with the same mark.
- **Its status is its own word.** It writes OSC 7501, `done` too, and says of a question whether it is for permission or an answer. One gap: while it asks whether it may trust a folder that it does not know it says `idle`, so nothing notifies. A message is refused there all the same ("A message answers no question that is the user's").
- **Its hook is a file of ours** beside the user's in its `hooks` folder, set up only after his yes. It says which session a tab shows after `/new` and for one typed by hand. Copilot also tells how it resumes (OSC 7577), but not for a config in another folder.
- **What gives more access never comes back by itself**: no `--allow-…`, `--yolo` or `--autopilot`, also when the command it reports for its own resume names it, as it does with what was allowed "for this session". It asks once more instead. What takes access away comes back whole, or the agent is not started again.
- **Its updates are those of its repository**, which its own updater reads, for every kind of install.
## Both side panes move with what stands beside them (user, 2026-12-30)

"can you make the close pane animation for files and project view more smooth? Feels blocky". Measured on Windows before: the panel's 150 ms were 6 frames about 30 ms apart, the terminal and the tabs jumped the whole 220 px in the first of them,
and the sidebar of the files had no movement at all. Amends "Minimal slides" and "Closing slides too" (2026-12-17). How is by the agent.

- **Both panes open and close by one rule, mirrored**: the pane slides whole behind its moving edge, and the tabs, the terminal or the page take the room up to that edge in the same frame. Before, the work column had its new place at once.
- **The display's own frames draw it**, one per refresh, as the smooth scrolling has it; so do the palette, the dialogs and the pill now. The timer that did it was coarser on Windows than a frame. At rest nothing is asked for.
- **200 ms, slowing down evenly** (ease-out quadratic; 150 ms cubic before). The cubic one went 30 % of the way in its first frame at 60 Hz, this one 16 %. No fade and no new look.
- **A terminal gets one new size for each opening or closing: with the first frame of a pane that closes, with the last of one that opens.** So it is as wide as it gets all the way. The other way round there would be an empty strip beside the moving edge, and its lines
  would break while everything moves; now they do once, where nothing has moved yet or nothing moves any more. The same holds for the lines of a page, the pages of a PDF and the settings. What stands in the middle stays in the middle.
- **The frame with the new size does not count.** A long history takes a while to wrap, and by the clock the next frame would jump by that much.
- **A second press turns the pane round where it is.** A window that changes its size, another worktree or tab, and a press on a pane's edge end the way at once, as does a window too narrow for the pane.
- **Where the window has room for only one of them** the sidebar goes as the panel comes, and comes as it goes, in step; that is one new size for the terminal too.
- **In the strip the worktree's name grows as the panel goes**, and the button of the files goes from the sidebar's edge to its place beside the caption buttons, which stand still.
- **In the rail the search button comes down from the top as the panel goes**, and the environments move along with it by the panel's own progress; before, they dropped at once. A click hits what is seen there in every frame.

## A full rail scrolls its environments (agent, 2026-12-30)

Many environments in a low window pushed the settings button out of it. The environments scroll now, with `+` at their end
and the same scrollbar as the other lists; the search, the usage and the settings stay in their places.

## A restriction never goes without a word (Main and agent, 2026-12-30)

Found by the review of Copilot: a tab with six deny rules had none of them after a few comebacks and one restart of the PC. Copilot names every rule by itself, zookeepr took them for others and added its own again each time, until they were too many to
repeat; then all were left out in silence. Amends "An agent typed by hand comes back with its options" and "Restart agent". It holds for every agent of the table.

- **Values are compared one by one**, so a rule that is named is not added again, and the command stays as it is.
- **An agent tab whose restrictions cannot be repeated whole does not come back without them**: too many, one that reads like a key, or a command that nobody can read. The tab stays, says so, and offers a shell. Before, only `Restart agent` was refused, while a restart of the PC started it with more access. A closed tab says it when it is opened again.
- **One typed by hand keeps them behind the command it reports** (OSC 7577). zookeepr reads the options of the program that reports, once, when it does, and keeps them beside that command in the same private file; so it needs no hook. Where they cannot be repeated the shell comes back alone and says so.
- **What a reported command allows beyond that was for one session** and is taken out: `--allow-…`, `--yolo` and the like, added folders, and a sandbox, an approval or a permission mode looser than the one the agent was started with. What its user typed at the start comes back as before, where the table lists it.
- **Not seen**: what stands in environment variables or in a program's own settings, as before.
- **Options that nobody could read are "unknown", not "none"** (Main, 2026-12-30; before, this was a known gap and silent). That is an agent typed by hand whose command line is empty and which told nothing, or one behind a script; every one typed by hand
  when `tabs.json` cannot be read; and a tab whose agent was closed under alpha 7, which kept no word of its options. `Restart agent` refuses the first. After a restart of the PC, or opened again, the agent comes back all the same, since it waits for the user
  anyway and else every such tab would be a plain shell. It has its usual options, and a line above it in its terminal says that zookeepr does not know the ones it was started with. What was typed under alpha 7 without a readable command line is not told apart
  from one without options: alpha 7 wrote down neither.
## Windows finds the text cursor (user, 2026-12-30)

"When I openup windows + v for clipboard manager the manager opens on some other monitor. In windows terminal this works just fine." zookeepr draws its cursor itself and told Windows of it only while an input method composed. How is by the agent.

- **A system caret stands where our cursor is**, in the terminal and in every field, never shown. Which source the clipboard history reads is written down nowhere, and it cannot be watched on a desktop nobody sees. What speaks for this one: Windows' `InputService.dll` and
  `msctf.dll` call `GetGUIThreadInfo`, which gives that caret, and Uno does the same for `Win+.` and `Win+V` in a text box it draws itself (`Win32ImeCaretManager.cs`). Accessibility gets it from Windows without more, and the Magnifier can follow it.
- **The input method's place moves along**, as Uno has it, but for the time something is composed: then its windows stay where the text began.
- **It moves with the frame that moved the cursor, and only then.** After each frame the place is compared; output that leaves the cursor and one that blinks cost no call to Windows, and nothing runs at rest.
- **A hidden cursor has its place too**, since agents hide it. In a terminal scrolled back it is the cell on the screen the program writes to, where the next text goes.
- **No text provider of UI Automation**: much more code, and nothing says that these panels need it.
## What the second review of alpha 8 changed (agent, 2026-12-30)

- **An agent tells its own arguments where its command line no longer does.** Pi writes `pi` over it (Node's `process.title`), which read like a Pi without options: `Restart agent` gave it the tools back that `--no-tools` had taken. Now a command line
  whose words are all gone counts as one that cannot be read, for every harness, and the restart is refused. So that no Pi is refused for nothing, our extension for Pi and omp tells `process.argv`; only the options that a resume repeats leave the
  reporting command, in a variable and not in an argument, since the `zookeepr` of alpha 7 refuses an argument it does not know. What the process shows still comes first. It is noted that the agent said it itself, also when it had none.
- **Whose program is gone keeps running.** `Restart agent` looks for the program before it ends anything, also for an agent typed by hand and for the command one reported, and says `harness_not_found`. `Update and resume` ends such an agent as little.
- **What is said of a tab while its program starts is kept**: a change of its name, pin, icon, colour or worktree waits for a start under way, also where the tab of the run before still stands there.
- **The command asks an older core for nothing it cannot do.** After an update the app's rule (`zookeepr_proto::since`) holds for the command too: every method and every parameter that came later has a feature, and where the core does not list it the
  answer is `not_available` with `zookeepr core restart`. Before, `terminal pin` on the core of alpha 7 answered ok and did nothing.
- **An unread `tabs.json`, `marks.json` or `notes.json` stops nothing and loses nothing.** Until now the core started without it and never wrote it, so a pin set afterwards answered ok and was gone at the next start. Now the file waits untouched for
  the first change to what it holds and is then kept beside the new one; the error list says once what is missing. `workspace.json` still stops the start: without it nothing would be right.
- **A tab closed while its resume is being watched is no error**, so the error list has none.
## Nothing in a repository makes Windows ask another computer (agent, 2026-12-30)

Windows opens `\\server\share` like any other path and signs the user in there by itself, so whoever wrote a repository with a link to his own server learns who opened it and gets something to guess the password from. Folder lists and
files were checked first; the review after it asked for the rest of the core.

- **One way to such a path**: `files::here`. `Here` is a path whose links were all followed by their text and end on this computer, `Entry` what stands at a path itself, a link included, with the folders above it checked. Only they look at the
  disk, so a path that was not checked cannot be opened by mistake. The rule `whose-path` of `just test-policy` holds the core to it: every other file that looks at the disk says whose paths those are.
- **It covers** the files and changes of a worktree, taking lines into the index (git is never given a link to read), notes, names in a terminal, icons, prompt files, a project's `.claude` settings, and the `.git` of a folder where no git
  is installed.
- **A folder that a text reports is not taken when it is on a share.** Any printed file can report one (OSC 9;9), without a link or by one, and the next terminal would have started in it. A disk of this computer that is mounted in a folder is no share. A long path with a `..` counts as a share: `\\?\C:\..\UNC\server` climbs out of the disk to one. Each folder is looked at once, not at every prompt. For one on a share zookeepr then asks the system where the program is. A shell that
  goes to a share itself starts its next terminal in the last folder on this computer.
- **What the user names himself is his**: a project, an icon or a prompt file on a share works by its own path. An icon or a prompt file behind a link to a share does not, his own link too: whose it is cannot be told.
- **Not covered**: what git, an agent or another program does with the repository by itself, and what the app opens on this computer, such as an icon that became a link after it was chosen.

## What he wrote and what he takes stay as he meant them (agent, 2026-12-30)

The second round of the review of alpha 8 found words lost and files left behind on the page of the changes.

- **Text of a comment that is not saved is dropped by no limit**, neither in an open box nor `Not saved`, for as long as the app runs. The files of eight worktrees are kept beside the current one; one with such text is kept beyond that, and
  also while its environment does not list it.
- **Words added while a comment is being saved change the comment that was saved** (round 3). The box knows the text that went to the core. It is done with once the core has that; whatever he wrote since stays in it as a change of the comment, and
  goes there by itself when he saved it. So no comment is saved twice.
- **Whether a text was saved is told by the answer, wherever he is by then**, by a list that has the new comment before that, and after a lost connection by the comments of the core. Until then it goes on reading `Saving…`, unless nobody will tell: the window says that the core does not run, or the core
  refuses the list.
- **A second press asks again once the first is over**: refused, wherever he was by then, or gone with the connection. While it is on its way it means the same lines and asks nothing.
- **What is refused in a worktree he has left is told all the same** **[user]**, by the rule of "An action means what was seen": a file for the next commit, a comment that was to be saved, removed or marked. The notice names what it was, and the
  environment while another one shows.
- **An answer nobody waits for is asked again.** Opening unchanged lines puts the question about that file first; the files of the comparison it overtook are asked for after it. A seeded walk over the state of the page, with answers that
  cross, fail and get lost, holds that every file ends up as it is on disk.
- **A last line that differs in its newline alone is one line for `+` and `−` too.** git has it as removed and as added, all removed lines first, so that a line taken alone landed behind it in the index and not before it, and one of several
  lines with the same text could be taken for it. The lines around it are now put in the order of the view first; its newline is a change of its own.
- **Lines are taken as the view shows them or not at all** (round 3). Where git, with the endings, holds other lines for the ones that stayed than the view does, `+` and `−` refuse and say to take the whole file. Before, a part was taken and
  the rest left without a word. A seeded walk against real git compares the index with the view.

## An agent comes back in the folders it was started with (agent, 2026-12-30)

The third review: with `CLAUDE_CONFIG_DIR` among the user's own variables every Claude tab came back as a new, empty session after a restart of the PC. The program had the variable, the look for its conversation had not.

- **Each terminal has the folder variables of its harness written down** at its start (`TerminalRec::folders`, in `marks.json`), and what brings its agent back sets the same ones again. So an account of its own per project works, and a variable that is
  changed or taken away while agents run takes no conversation from them: each stays where it began, and new tabs have the new folder. A shell that comes back without an agent has the variables of now, one that brings its agent back those it had.
- **One place finds them**: `resumer/folders.rs` for a terminal that comes back, `Setup::terminal_roots` for the folders that a set of variables means. It looks in the folders of the start, then in those of now, then in the login shell's: `.zshrc` may
  set the same variable and has the last word there. Which variables count is in the harness table (`Spec::folder_vars`), from the programs' own code; a test holds the table against the code that reads them, and another starts every harness with them.
- **No empty session by mistake**: when the folder it was started with is not there at all (another disk), the harness is asked to resume and says itself what it misses; the tab then stops with that.
- **What else looks into such a folder**, checked one by one:
  - The status line was wrong too: zookeepr's passed on the user's own from the usual folder. It is the one of the agent's folder now.
  - Usage is that of the login's account. What Claude tells from another folder was left out already, so two accounts are never mixed; the other one's numbers are not shown.
  - Versions and updates read the release channel in the usual folder: the program is one for all of them. Titles come from the terminal and need no folder.
- **The setup (session hook, plugin, Claude's skill) goes to the usual folder alone** and never by itself into one from a variable. There, without it: the state is shown as always, but for OpenCode 1, whose plugin tells it; an agent's own tab comes back
  with the conversation it was started with, or with the one the agent told itself (Codex, Copilot, omp, Pi). What is missing: after `/clear` or `/resume` a Claude tab comes back with the conversation before that, an OpenCode of a tab of its own starts anew, a Claude or OpenCode typed by hand leaves
  its shell alone, and Claude does not know zookeepr's commands unless told. Who wants them copies the `SessionStart` entry of `settings.json`, or `plugins/zookeepr-session`, and `skills/zookeepr` over; zookeepr does not update or remove such a copy.

## A message answers no question that is the user's (Main and agent, 2026-12-30)

Found by the third review: `agent send` typed into Copilot's question whether it may trust the folder, and the Enter behind it picked "1. Yes". Tried then with the real programs, in a throwaway home without a sign-in. What was typed before the
question came was as bad: Pi trusted the folder and Claude ended. Codex shows its composer first, asks 50 ms later (seconds later on a loaded
machine), and trusted the folder by the Enter of a message that went into that first frame (round 5).

| | Its first question | What it reports there |
|---|---|---|
| Claude Code 2.1.358 | trust the folder; use an API key it found | `blocked`; nothing for the key |
| Codex 0.180.0 | trust the folder; how to sign in | `blocked` where zookeepr started it, nothing where it was typed by hand; not seen for the sign-in |
| Copilot 1.0.129 | trust the folder | `idle` |
| omp 19.9.0 | six steps of setup, the sign-in first | `idle` |
| Pi 1.12.0 | trust the folder, where that has settings for Pi | `blocked` |
| OpenCode 2.7.0 | none | |

- **An agent that shows a question before its first composer takes no message**, whatever it reports: `busy`, at once, and it says that the agent asks something first. zookeepr reads that from the screen: a mark before one of the answers, and below it which keys pick it. All of them draw
  it so, or number the answers (Claude's sign-in), or say that Enter goes on. `--force` answers it no more than another; `send-key` stays, which is for menus.
- **Each key is looked at right before it goes**: the text, and 100 ms later its Enter. A question there, the agent `blocked`, or its composer gone for a second: nothing more is typed. Before the text the sender hears `busy`; behind it `not_taken`, that the text was typed and not sent off.
  The Enter also waits up to 8 s for the text to show: Codex takes an Enter that it reads together with the text for a part of that. Where a long text fills a low window, so that nothing else of the composer is left, its end at the cursor will do. This second look is what keeps the promise; the waiting below only makes it rare.
- **A message waits until the agent has started**: it took a turn (`working`; that it asks something is none), or its composer has stood for a second. Where zookeepr does not know the composer, it is when the agent takes pastes, text stands there and nothing was written for 5 s. With `--force` too. A blank screen is
  no start, however long: under load a program needs longer than that for its first text.
- **After its first turn, or his click that the line is empty, nothing on the screen counts as such a question.** Text of a conversation can look like one.
- **One message at a time**: while nothing of the last one was seen yet, or its text stands in the agent's input and its sender still waits for the answer, the next waits. The keys of three senders to a starting agent were recorded on a loaded machine: Codex and Claude read all of them at once and made one turn of several.
  Text sent with `--no-enter` still takes the next message behind it.
- **A text that stands blocks nobody for long** (round 8; before, every later message waited a minute until somebody acted). It gets one more Enter after 1.5 s, where it alone stands there. Then its sender hears `not_taken`, and whoever sends next hears at once `busy`, with what stands there and that `send-key <terminal> enter` sends it off, or `ctrl+c` takes it away (Codex keeps a `/command` it does not know). A message right behind such a key waits for it.
- **A message to an agent ends in a blank**, but for commands (`/model`). Enter picked what the agent offered for the last word: `@file` and `$skill` in Codex, `:smile` in Claude, which turned it into a picture; a `\` at the end became a new line in Claude, Pi and Copilot and was gone. With the blank all of them were sent off as they were written. The agents take it off again.
- **An agent that nothing else names is known by what it shows** (typed into a shell, or `terminal new -- codex`), so `terminal send` keeps to all of this there too: a program of its name with its composer or its first question. For its first 5 s the name will do, since what is typed then may answer that question. After that it is a program like any other, as `codex exec`.
  Nothing is read from a command line. Who is in front is looked at half a second after the last Enter of a command, unless the shell is at its prompt again: Pi trusted the folder by a message that came 50 ms behind `pi`, before its process was there. A slower machine can still miss it. The keys of `send-key` are never held: they are what answers one.
- **A core that hands over says what it knew of each agent**: that it took a turn, showed its composer, and that the text there is a command's. It stands in `marks.json`, which alpha 7 does not read, and counts only while the status of the agent is the same. After a crash the status says the first of these. Only a line that the user began is his.
- **When the core goes away over a message**, its sender hears that it may have gone in.
- **`!…` is refused as a message of a command** (`prompt_unencodable`), and `$ …` for omp, which is Python, unless omp itself takes it for a line copied from a shell (`$ cargo test`): Claude, Codex, omp, Pi and Copilot run it without a question, omp, Pi and Copilot also behind blanks. Codex runs a prompt that begins so too, so `--prompt` refuses it. `--force` has it run; what the user sends from the app is his own.
- **Proven with the real programs**, in throwaway homes, each sent to at 0 to 2 s after its start, on a free and on a loaded machine (300 messages to Claude, Codex, Copilot, omp and Pi):
  no folder trusted, and every sender told. In trusted folders each of 98 arrived.
- **The first message is followed for 8 s, not 3**, until the agent works or asks: Codex under load takes one, asks, and has the text back in its composer. The sender hears `not_taken` then, as for a message of which nothing is to be seen.
- **A menu he opened later holds as before**: the message waits up to a minute and goes in when he closes it.
- **Known gap**: the status of Copilot and omp stays `idle` there, so nothing notifies.
## Smaller things of the third review of alpha 8 (agent, 2026-12-30)

- **Three more options take access away** and come back: `--untrusted-project` (omp), `--pure` (OpenCode 1) and `--sync-session` (Copilot). The `--help` of all six was compared with the tables; no other was missing.
- **`terminal move --worktree` names a worktree as every other command does**, from where the caller is: `current` and `.` too. Until now it was read as from the tab that moves, so `current` answered ok and moved nothing.
- **A worktree is not removed under an agent at work whose tab was moved away**: its program stays in the folder that goes, so the removal is refused as if the tab were there still. With `--force` the worktree goes and the agent is left alone: it is not that
  worktree's any more. Taking a worktree or project off the list deletes no folder and asks nothing of it.

## An agent may change the own programs (user and agent, 2026-12-31)

(The user wants his own programs as a page in the settings, and "also make sure an agent can do it on their own". What follows is the agent's.)

- **`zookeepr program list|add|edit|remove`** asks the app (`app.ask`), as `zookeepr env` and `config` do: only this computer's cores. This amends "Agents and the settings": the entries of `[[programs]]` are an agent's to change, though they say what runs.
- **Adding starts nothing.** The program stands in the `+` menu and the palette, and runs when the user picks it or somebody calls `terminal new --program`. An agent can run any command with `terminal new -- …` already, so it gains no way to run something; what it
  gains is a place in the user's menu. So the user reads the whole change: who, the name and the command, for a changed one what it was. It stands in quotes that nothing in it can end. Of a long one he reads the first 200 characters and how many more there are.
- **An answer never holds a command**, `list` has the names alone: a command may hold a token. The one way to get it stays `terminal new --program`, inside the command line. The notice shows it to the user, also the old one, so that he can put it back.
- **The shortcut stays the user's.** It goes along with a new name and is taken away with the program, or `config.toml` would have a mistake. An agent can change what stands behind a key he gave; the notice is what tells him.
- **The command comes behind `--`, word for word**, as for `terminal new`. No shell reads it.
- **Variables stay without a command** (user, 2026-12-31).
- **An older core** does not know the questions and would answer `bad_request`: it lists `app.programs`, and the command asks no core without it (`zookeepr_proto::since::ASKS`).

## The time the UI suite may take (user, 2026-12-31)

- **`suite_budget_s` is 120, it was 60**: 1,300 tests instead of 1,000 take about 70 s on a desktop and 100 s on GitHub's four cores. The limit of a single test stays.
## An own program has a look (user and agent, 2026-12-31)

(The user chose the picture of a window with name, command, icon and colour. What follows is the agent's.)

- **`icon` and `color` stand beside the command** in the entry of `[[programs]]`, with the values, checks and words of an environment's look. This amends "Own programs in the new-tab menu": an entry had a name and a command only.
- **A tab keeps the look it was started with**, and does not follow the entry. A project's look stands with the project and a tab's with the tab: the core of its environment writes it down, so it is there after a restart, on another computer that shows
  the same server, and after the entry is gone. A tab that followed would lose the look the user gave it by hand, or need to know which of the two is his. Who changes the entry sees it in the menu at once and on the next tab.
- **After a restart of the computer the tab is a shell with that look**, as a tab the user dressed himself is one with his.
- **The palette shows a sign only where there is a look.** The built-in actions there have none.
- **A picture is a file of this computer.** A distro reads it over its mounted drives; a server cannot, so its tab has the sign of a shell in the colour.
- **A look never stops a program**: a picture that was deleted is left out when the tab opens.
- **The user reads that an agent changed the look**, not from what to what: he sees it in the menu.
## Changes as a tree or as a list (user, 2026-12-31)

- **[user]** "I thought the changes are in a tree, but they are not really no? Look how vscode displays it. Either a list of files or a tree with branches like a file system." Until now each folder stood by its whole path in one flat row.
- **The tree is what one sees first**, the list a choice (approved by picture). Folders that hold nothing but one folder share its row, as VS Code's compact folders. A folder folded once stays folded when its row splits or joins because files came or went.
- **Both have one order**, that of the tree: folders first, then files, by name as the core sorts `Files`. So the page of changes and the keys through it follow the side in either, and switching moves nothing on the page.
- **The list shows the last two folders of a file**, more where another file of that name would read the same, and fewer where the row is too narrow; the whole path is in the tooltip.
- **The choice is the user's look, not a setting**: `⋯` at the right of `Against main`, or the palette; kept in `ui.json` for all worktrees. `⋯` keeps its place: a long name of a branch is cut before it.
- **(agent)** A folder row has the menu of a folder now, with `Stage` or `Unstage` for all of its files in that group. Files under the row of the line endings have their folder behind them in the tree too: no folder row is above them.
- **(review)** The bar over the changes gives up the number of files first, then the lines, never a button. The second press of a double click on `+` or `−` does nothing, however slow: it took back what the first did.

## Ignored signals stop at the core (agent, 2026-12-31)

- **A child gets the signals of a fresh login.** An ignored signal stays ignored in everything a process starts. With `nohup`, a script's `&` or some autostarts at the beginning, `Ctrl+C` ended nothing in a terminal, and a program outlived its closed tab.
- **They are reset in three places**: when a core or PTY holder is started apart from its caller, for each program of a terminal, and for what the core runs itself (git, the login shell). Blocked signals are let through again there too. Rust's standard library resets `SIGPIPE`.
- **`core serve` started by hand keeps what it was given**, so `nohup zookeepr core serve` outlives its terminal; its programs do not inherit that.
- **`SIGCHLD` is reset in `zookeepr` itself.** A caller that ignores it kept the core from starting at all ("No child processes").
- **Terminals that run already stay as they are.** The holder of the release before goes on with them after an update; new ones start in a new holder. Closing such a tab and opening it again is enough.
- **The app resets `SIGCHLD` too.** Started by a caller that ignores it, it took every played sound for a failure and played it again with the next player.

## A closed tab hangs its program up once (review and agent, 2026-12-31)

- **A shell ends its own background programs**, as it knows which of them were taken off it with `disown` or `nohup`. zookeepr does not hang up the whole session for that reason.
- **It gets one hangup and its terminal for as long as it takes, up to the 500 ms after which it is killed.** Closing sent the hangup up to three times within a millisecond and closed the terminal at once. bash ends on the spot at a second signal, and `sleep 1000 &` then went on without a tab.

## A shortcut for an agent never opens a menu that nobody asked for (Main and agent, 2026-12-31)

- **Until a new core knows the login shell's `PATH`, a shortcut starts its agent without a look at the list.** The core answers the app before it has asked the login shell, so its first list of agents may be empty. The `+` menu opened then, and the letters of the task acted in it: another agent
  started with the rest of the sentence. The core itself waits for the `PATH` before it starts an agent, so the tab opens at once and holds what is typed.
- **The app asks for the list again** once the core has told what is set up: it looked for the agents with the full `PATH` for that. Only an answer to that second question counts as the whole list.
- **An agent that is not installed says so in the notice** in that time, and not with the menu, since the user is typing already.
## The projects list follows what is in front (review, 2026-12-31)

- With more projects than fit, one added, found or gone to by a shortcut stayed out of sight, and nothing named where one was. **Whatever comes to the front from elsewhere has its row in sight now** (AC-TREE-33), also when it was current already and only scrolled away.
- **One place does it**, `ui/projects/follow.rs`: every way to a worktree makes it current there. What the front door keeps back never gets there, and a changed list of projects (`restore`) moves nothing.
- **Nothing unfolds**: no click on a row unfolds one by itself, and he folded it. The row of the folded project or group stands for what is in it.

## The first round on a real Windows (Main, 2026-12-31)

- **A window the user asked for takes the keyboard**, also the first one of a process that Windows never had in front: from the tray, from a notification, by a second start. One that a program asks for (`--focus`) opens without it.
- **What reads a path decides its quotes**: the tab's own program where it is a shell (`TerminalInfo::file`), else the default shell.
- **A command's tab that came back is a shell**, so an agent typed into it has its session listed and is resumed. The record still names the command, which is said again while no agent comes back.
- **`Ctrl+Enter` saves a comment too**, as in the windows of the settings; `Enter` stays.
- **A click on a notification of Windows itself shows the tab without the keyboard.** Windows grants the front only to a process that the click starts: that takes a registered COM activator or an own link protocol, with its clean-up at the uninstall. Our own notifications, the default, are not concerned.
## What a command takes off the list can be undone (review, 2026-12-31)

An agent's `project remove` closed seven tabs of idle agents. The window said nothing, and nothing brought them back, though the core had kept all it needs.

- **The same `Undo` as for the user's own removal**, also for `group remove`. The notice says which terminal did it and how many tabs went; like every notice about what an agent changed it stays until he dismisses it, and it takes no focus. `Undo last removal` does it too.
- **The core tells the apps** (`taken_off`) before the records go, so that a terminal that removed its own project can still be named. What an app removes is told to nobody: its user has his own notice.
- **`terminal closed` lists the tabs that went**, marked `off_list`. They open again once the project is back, by `Undo` or added again; before that `terminal reopen` says so. `Ctrl+Shift+R` passes them by and `Reopen closed tab…` does not list them: a tab outside the list would be nowhere. This is kept while the core runs, as the removal is.
- **`worktree remove` stays without an undo**: it deletes the folder, as `Delete worktree` does. So does what is refused without `--force`: an agent that works or waits, not one that is idle.
- **The Agents page starts on its close button.** It started on the first `Remove`, and Enter took a setup away. After a setup or an update the keyboard stands on the row, not on the `Remove` that has come there.
- **The Quit question names the agents that do not come back**, by their tabs' titles, as it names programs.
## A line sent while the agent starts (review round 12, 2026-12-31)

- Tried with the real programs: Claude Code 2.1.358 and Codex 0.180.0 read what was typed before they were ready in one piece with its Enter, take that for part of the text, and it stands in the composer unsent. A second Enter sends it. omp 19.9.0 sends it at once.
- **The core presses Enter once more** (`term/signals_early.rs`) where the user's last key was an Enter that sent a line before the agent had started, the composer has stood for a second, text stands in it and nothing moved for half a second. His keys go in at once as before: nothing is held back.
- **Not where the agent asks something**, as whether it may trust the folder, not once it works or its composer is empty, and not once he pressed another key: then the line is in his hands.
- Without a connection a shortcut for an agent starts nothing later: the notice says why, and what he types for it goes to nobody, as in a tab that gave way.
