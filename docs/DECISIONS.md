# zookeepr — Decision record

Status: **planning**, 2026-12-13. This file is authoritative. If a research doc in `docs/research/` disagrees with it, this file wins.
`PLAN.md` explains the design and `ROADMAP.md` lists the work. Both follow these decisions.
Tags: **[user]** means the user decided it explicitly. **[default]** means a recommended default the user can still override.

## Product

| # | Decision |
|---|---|
| D1 | zookeepr is a local, terminal-first multiplexer for coding agents, inspired by Herdr (Rust/GPUI/libghostty) with selected Orca features (worktrees, usage). **[user]** |
| D2 | Non-goals for v1: chat view, ACP, remoting (SSH machines, mobile, cloud, bots), MCP server, split panes, mods or plugins, an in-app diff/review UI, $-cost estimates, automatic worktree cleanup. **[user]** |
| D3 | Platforms: Windows 10 22H2 / 11 x64 with WSL2, and Linux x86_64 with glibc ≥ 2.35 on X11 and Wayland. macOS is untested; don't design it out. arm64 comes later. **[user]**/**[default]** |
| D4 | Harnesses: Claude Code, Codex, OhMyPi (`omp`), Pi (`pi`), plus a plain shell. **[user]** |
| D5 | Priorities, in order: correctness, then minimal/maintainable, then performance on weak hardware. "Runs on any potato." **[user]** |

## Process model and topology

| # | Decision |
|---|---|
| D6 | **Terminals survive closing the app.** Each environment runs a persistent **core daemon** (`zookeepr core serve`). The GUI (`zookeepr-app`) is only a client. **[user]** |
| D7 | Environments are `native` (the Windows host or the Linux host) and `wsl:<distro>`, one daemon each. A WSL daemon runs **inside its distro** as a static-musl Linux binary. The app reaches it through `wsl.exe -d <distro> --exec <deployed>/zookeepr core connect`, a stdio⇄socket pump. A hidden, detached `zookeepr core keepalive` process per distro keeps the distro running exactly as long as its daemon. **The keepalive is the daemon's job, not the app's.** A WSL daemon started headless (by the CLI, with no app) launches its own Windows-side keeper through WSL interop (`wsl.exe -d <distro> --exec … core keepalive`, detached on the Windows side) before it reports a terminal as durable. If interop is unavailable, results carry `persistence: "degraded"` and the UI shows it. |
| D8 | The daemon owns: PTYs, the **authoritative libghostty-vt screen** for every terminal (it answers DA/DSR/OSC queries even with no GUI attached), the workspace model for its environment (projects, worktrees, terminal tabs), agent status, and usage readings for its environment. The app attaches only to terminals it shows (the visible tab plus an LRU of 2). On attach the daemon sends a VT repaint, then live bytes, and the app re-parses them for rendering. |
| D9 | The app owns: the environment list and order, the selection, window geometry and UI prefs (`ui.json`), fonts, rendering, and `config.toml`. It also keeps a cached last snapshot per environment (`envs/native.json`, `envs/wsl-<hash8 of registration GUID, else of name>.json`; the logical id `wsl:<distro>` and its last-known name are stored inside the file, because `:` is not a valid Windows filename character), which it uses to draw stopped environments, the cross-environment AGENTS list, and the D42 boot rule. It pushes daemon-relevant settings, plus the known environment list, to each daemon on connect. Only one `zookeepr-app` instance runs at a time (`app.lock`). A second launch asks the running app, through the native core, to focus its window, then exits. |
| D10 | Daemon lifecycle: any client autostarts the daemon detached (guarded by `spawn.lock`, then `core.lock`). It exits after **60 s with no live terminals and no clients**. Connections that identify as `keepalive` or `reporter` in the handshake don't count as clients; the roles exist for lifecycle accounting, not security. On Windows, terminal children run in a kill-on-close Job Object, so they never outlive the daemon as orphans. The app's own bridge job is `KILL_ON_JOB_CLOSE | BREAKAWAY_OK`. The daemon is always spawned detached with explicit breakaway, and its job membership is checked after launch. Falling back into the app's kill job is never accepted. On Linux, a `systemd-run --user` transient service gets an explicit, allowlisted bootstrap env (instance paths, env id) via `--setenv` and an instance-namespaced unit name. It keeps systemd's default cgroup cleanup; no `KillMode=process`. Crash-loop markers and lifecycle changes that affect resume eligibility are committed **synchronously, before any recovery spawn**; only cosmetic metadata is debounced. There are no holder processes and no live handover: a daemon crash or upgrade ends its terminals, and they are **auto-resumed**. **[user: auto-resume]** |
| D11 | Upgrades: the daemon runs from a versioned copy (`…/zookeepr/core/<ver>-<hash8>/`). The app requires an **exact protocol match** (no N−1 support in v1; scope review). On a mismatch it offers "Restart core". An outdated core with 0 live terminals restarts silently, through an atomic daemon-side `restart_if_idle`. That call stops admitting new work first, then returns `busy` if any terminal, pending recovery, pending launch or mutation exists. With live terminals the app shows "Restart core (N terminals; agents resume)" and never restarts silently. `hello`, `core status` and `core stop/restart` use a small **stable management envelope** that every protocol version accepts, so a client of any version can still stop or restart a mismatched core. |
| D12 | **Runs in the background, like Spotify.** **[user]** Closing the window hides `zookeepr-app` to the **system tray** (Windows notification area; Linux StatusNotifierItem). The window and its GPU resources are destroyed, and the process stays as a small tray client that keeps receiving daemon events. The tray menu has Open, Quit (the app exits, the cores keep running) and "Quit and stop all terminals" (also a palette action). The app **starts at login in the background** by default (tray only, toggle `app.start_at_login`; a Windows `HKCU\…\Run` entry or Linux `~/.config/autostart/zookeepr.desktop`). After a reboot this resumes agents without opening the window (D41/D42). If no tray host exists (a bare Linux WM), closing the window quits the app as before, and the cores keep running. Closing a tab kills that terminal, after a confirmation if its agent is working or blocked. |

## Binaries, crates, toolchain

| # | Decision |
|---|---|
| D13 | Two binaries. **`zookeepr`** is the CLI plus the `core serve\|connect\|keepalive\|stop\|restart\|status` modes. On Linux it is static musl with libghostty-vt linked statically; on Windows it links libghostty-vt as decided in D16. **`zookeepr-app`** is the GUI and uses the Windows GUI subsystem. The CLI name is `zookeepr` (not `zk`). **[user]** |
| D14 | Cargo workspace with five crates: `ghostty-vt-sys` (FFI, committed bindings), `zookeepr-vt` (safe wrapper, the only FFI user), `zookeepr-proto` (frame codec plus message types; no I/O deps), `zookeepr` (bin: CLI + daemon; modules `pty`, `env`, `git`, `worktree`, `agent`, `usage`, `store`, `ipc`), `zookeepr-app` (bin: GUI; gpui-free view-model code in `src/vm/`, rendering in `src/ui/`). There is also a sixth, **test-only** crate, `zookeepr-testkit` (D18b), used as a dev-dependency only and never linked into a release binary. The app never depends on the `zookeepr` crate. **The app reaches every environment, the native one included, by spawning `zookeepr core connect` (a stdio frame pump; `wsl.exe -d <distro> --exec …` for WSL).** So endpoint resolution, autostart and the versioned-copy launcher exist only in the `zookeepr` crate, and the app has no socket code. |
| D15 | Threads and channels, **no tokio**. Each PTY gets a blocking reader thread that feeds that terminal's VT under a short per-terminal lock. The daemon has a small worker pool for git and HTTP. The app's UI thread owns the model and pulls dirty-row snapshots on coalesced wakeups. No work happens when idle. |
| D16 | Toolchain: Rust **1.100.1** pinned in `rust-toolchain.toml`, edition 2024; libghostty-vt **1.1.0**; Zig **0.17.x**, pinned exactly in M0 after the build spike (candidate pin **0.17.1**, confirmed or replaced by S1). Linux builds libghostty-vt from source with `-Dcpu=baseline` (glibc for the app, musl for `zookeepr`). On Windows, M0 decides between the official prebuilt DLL + import lib (MSVC can't link the GNU static lib) and a Zig-built MSVC static lib; the default is the DLL beside both exes. |
| D17 | Windows builds use the **native MSVC toolchain** on the Windows side, driven from WSL through interop, plus GitHub Actions. `cargo-xwin` is for `cargo check` only. **[user: most standard/compatible]** |
| D18 | CI: GitHub Actions on `ubuntu-24.04` runners (ubuntu-22.04 hosted runners retire 2027-04-17), building the glibc app inside a pinned Ubuntu 22.04 container so the glibc 2.35 baseline holds, plus a clean 22.04 smoke test; and `windows-2022`. Steps: fmt, clippy `-D warnings`, tests, `cargo-deny`, notices check. Release profile: `lto = "fat"`, `codegen-units = 1`, `strip = true`. |
| D18a | **Mutation testing** checks that the tests are good, not just green. **[user]** It uses `cargo-mutants` **27.1.0** with `cargo-nextest` **0.9.152** (M0.B10 pins, re-checked when B10 runs). **Scope:** `zookeepr-proto`, the pure logic modules of `zookeepr` (state machines, classification, retry/backoff, status and completion generations, git porcelain parsing, path and socket resolution, usage scheduling, CLI envelope and error mapping) and the app's gpui-free logic modules (the view models `src/vm/*.rs`, including `vm/attention.rs`, the reconnect backoff `vm/reconnect.rs` and the mirror LRU policy `vm/mirror_lru.rs`). `mutants.toml` excludes FFI (`ghostty-vt-sys`, the `zookeepr-vt` glue), platform syscalls, GPUI rendering code (covered by the UI pixel tests) and generated bindings. **Gates:** every PR runs `cargo mutants --in-diff` on Linux, and any *missed* mutant in changed code fails it (a *timeout* counts as caught). A nightly full run (sharded) keeps the caught ratio for in-scope code at or above 90 %, published as a report. Survivors may be silenced only with `#[mutants::skip]` plus a one-line reason comment, and every skip is listed in the report. **Self-validation:** the implementation agent runs `just mutants-diff` before calling a task done and treats a missed mutant like a failing test. The fix is a new or stronger test, never weaker code or a skip without a reason. |
| D18b | **End-to-end and complex integration tests** are a first-class suite. **[user]** **Integration tests** check one subsystem against real dependencies: real git repos, real PTYs, a real daemon process, real sockets and the filesystem under an isolated `ZOOKEEPR_HOME`, with fake harnesses (scripted programs that emit OSC 7501 and session ids) instead of real agents. **E2E tests** drive whole user journeys across process boundaries: `zookeepr-app` (headless test window), the per-environment daemons, `core connect` bridges, and the `zookeepr` CLI as called from inside a managed terminal. They cover daemon crash or restart with auto-resume, app close and reopen with live terminals, upgrades, and on Windows the native + WSL topology. A journey catalogue (`docs/testing/E2E.md`) maps every journey to its acceptance criteria. They run per PR on Linux (fast tier) and Windows, and nightly in full, including a self-hosted Windows + WSL2 runner for the WSL journeys. Flaky tests are quarantined with an issue link, never retried silently. |
| D19 | License **Apache-2.0**, so Herdr code can be copied with attribution. `THIRD-PARTY-NOTICES` is generated by `cargo-about`, plus a `licenses/` folder for the fonts, libghostty-vt and ConPTY. **[user]** |

## Terminal

| # | Decision |
|---|---|
| D20 | PTY layer is our own small module, not `portable-pty`. Linux uses `rustix` (openpt/grantpt/unlockpt, setsid + TIOCSCTTY). Windows calls ConPTY directly through `windows-sys`. We **bundle and hash-pin Microsoft's redistributable ConPTY** (`conpty.dll` + `OpenConsole.exe`). The version is chosen in M0 from 1.24.260710001 (Herdr's tested pin) or newer, after a test that OSC 7/133/7501 and their replies pass through. Falling back to the inbox ConPTY shows "status degraded". |
| D21 | Shell integration is on by default (one global switch, `[shell_integration] enabled`): OSC 7 (cwd) and OSC 133 (prompt/command) for bash, zsh, fish and pwsh, plus a cwd prompt for cmd. Existing prompt hooks are preserved. |
| D22 | Terminal env: `TERM=xterm-256color`, `COLORTERM=truecolor`, `TERM_PROGRAM=zookeepr`, `TERM_PROGRAM_VERSION`, plus `ZOOKEEPR_TERMINAL_ID`, `ZOOKEEPR_ENV`, `ZOOKEEPR_SOCKET`, `ZOOKEEPR_BIN_DIR` (prepended to PATH). No worktree path variables; `zookeepr worktree current` answers that. Stale `TERM_PROGRAM*`, `TMUX*`, `WT_SESSION`, `WT_PROFILE_ID`, `VTE_VERSION`, `KITTY_*` and `GHOSTTY_*` are stripped. |
| D23 | Defaults for weak machines: scrollback 10,000 lines / 8 MiB per terminal (in the daemon), kitty graphics off, no cursor blink, no ligatures, 64 KiB read buffer. A viewer that falls more than 4 MiB of live output behind gets a fresh repaint, not the backlog. Scrollback stays **in memory only**; screens are never written to disk. **[default]** |
| D24 | Default Windows shell: pwsh 7 if installed, else Windows PowerShell. Default WSL/Linux shell: the user's login shell. **[default]** |

## UI

| # | Decision |
|---|---|
| D25 | UI framework: **GPUI**, the official `gpui`/`gpui_platform` 0.3.x pinned exactly, with no vendored patches until a bug forces one (then record it in `PATCHES.md`). This depends on the **M0 gate**: idle with no app-owned wakeups; first frame < 300 ms; RSS targets measured; it renders on WSLg, Linux llvmpipe and Windows without a GPU driver (WARP). If the gate fails, fall back to winit + wgpu + glyphon/cosmic-text/swash with hand-written chrome. |
| D26 | Layout **C · Rail** (`docs/mockups/layout-c3.html`), chosen by the user from four mockups. **[user]** From left to right: a 44 px **environment rail** (one icon button per environment with an attention badge; stopped environments dimmed; at the bottom, search, settings and the usage icons), then a **resizable panel** (default 220 px, dragged by its edge, width persisted in `ui.json`) **[user]** for the selected environment, then the work column. The panel holds a search field, the Attention block, the PROJECTS tree and a compact AGENTS list. The work column is a **boxed tab strip** (option 02; on Windows it doubles as the titlebar) over **one terminal**. No splits, no right panel. The panel collapses; the rail stays. Mockup v2 reflects the user's second-round feedback. |
| D27 | Theme: OLED, true `#000` everywhere, 1 px hairlines. Colour only marks state, always paired with a codicon glyph (set 01). **[user]** The status colours use the **"Signal" palette** **[user]**: working `#55c7ff`, blocked `#ffc044`, done `#65de9a`, idle `#a4a4a4`, error `#ff727c`, resuming `#c89aff`. Each is ≥ 7.9:1 on black, and every state is also distinguishable by its glyph. The idle glyph is the **thin circle** (U+EBB5). Worktrees with no agent show **no status glyph**. **[user]** **Working is animated** **[user]**: a **stepped spinning arc** (codicon `loading`, 8 positions per second). It is drawn only while visible, so a hidden or minimized window costs nothing. It respects the OS reduced-motion setting and `ui.reduce_motion`, and it is the only animation. Otherwise: no gradients, shadows or decorative motion. Modals and the palette **dim the background** (a black scrim). **[user]** No left accent bars on selected rows and no tinted block highlights in inputs or search results. **[user]** Selection and match styles follow `docs/mockups/DESIGN-NOTES.md`. |
| D28a | **Logo.** **[user]** A very minimal black-and-white mark (zebra or zookeeper theme). It must stay legible as a 16 px monochrome tray icon on dark and light taskbars, and it is also used for the app icon, the toast's app icon and the `.desktop` icon. **Chosen** **[user]**: **"On the terminal"** (giraffe, elephant and zebra standing on a terminal window with `>_`) is **the logo itself**: the app icon, `.desktop`/Start-menu icon, installer and README (`docs/mockups/logo/zookeepr-mark.svg`, plus the hand-drawn 16 px version `zookeepr-mark-16.svg`). **"Huddle"** (the three animals as a group portrait) is the **contextual mark**: the tray icon and the toast app icon (`zookeepr-tray.svg`, `zookeepr-tray-16.svg`). On Windows, the toast header icon comes from the AUMID registration. M3 verifies whether a registry AUMID `IconUri` can set Huddle while the Start-menu shortcut keeps "On the terminal". If it can't, Huddle is sent as the toast's `appLogoOverride` image (`icons\zookeepr-toast.png`). On Linux, Huddle is the notification `app_icon`. Other concepts (zebra Herd/Striped head/Zoo sign, Ark) were not chosen. Object marks (key, lantern, birdcage) were rejected: "they don't feel like a zoo". **[user]** The mark must read as zoo **animals**, with zebra the favoured element. The preferred idea **[user]**: the zoo as a metaphor for the app, many agents and projects kept in one place like animals in a zoo. The curated project and group icon set leads with an **animal** section (Nerd Font `md-*` animals), so each project can be "an animal in your zoo". |
| D28 | Fonts, embedded and unmodified: **Geist** for UI and tabs, **JetBrains Mono** regular + italic for the terminal, **Symbols Nerd Font Mono** (≥ v3.5.1, which has the claude/openai codicons) as the icon fallback for both. The user picked this over the patched JetBrainsMono Nerd Font files; it gives the same glyphs at about half the size. Box-drawing, block, braille and powerline glyphs are drawn as sprites (ported from Herdr). The license of the exact Nerd Font file is cleared in M0, before fonts are committed. **[user]** |
| D29 | Keyboard-first. Global chords are limited to `Ctrl+Shift+<key>` and `Ctrl+Tab`/`Ctrl+Shift+Tab` (**positional**, left to right like a browser; no MRU and no second tab-switch scheme); everything else goes to the terminal. **No `Alt+<digit>` bindings in v1.** **[user]** A command palette (`Ctrl+Shift+P`) is the only menu, prompt and chooser. Its action IDs match CLI verbs. Settings live in `config.toml`, opened with "Open config"; there is no settings UI in v1. Every chord can be rebound under `[keys]`; that is the only fix for harness collisions (e.g. Pi uses `Ctrl+Shift+P`/`O` on Linux). Worktree next/previous on `Ctrl+Shift+]` / `[`. No "jump to most urgent agent" chord. Settings are limited to what the plan needs; there are no theme, harness-icon, font-family, cursor-blink, ligature, kitty-graphics, line-height or fps switches. `config.toml` is opened with "Open config" and reloaded on window focus; "Open logs folder" is a palette action. |
| D30a | **Accessibility, minimal but real.** **[user]** Text contrast meets WCAG AA on `#000`. A visible 1 px focus ring is drawn on every focusable element. Everything is reachable by keyboard. Status is never shown by colour alone. UI and terminal font sizes are adjustable (zoom). Reduced-motion is respected. Controls have accessible names where the UI toolkit exposes them; GPUI's screen-reader support is a known risk, checked in M0 S3. |
| D30b | **Search.** **[user]** The panel's search field filters the PROJECTS tree (projects, groups, worktrees, by name, alias or branch). The palette has "Go to project…" and "Go to session…": a session is any terminal or agent tab across all environments, matched by title, harness, worktree or the agent's status message. Keyboard: `Ctrl+Shift+F` focuses the panel search, `Ctrl+Shift+O` opens "Go to session" (rebindable; Pi collision per D29). |
| D30 | Attention: window title `(N) zookeepr` (on Windows the custom titlebar shows nothing, but the count still appears in the taskbar and Alt-Tab title), badges, and **OS notifications on by default** (`notify.os_toasts = true`). There is no taskbar flash or urgency hint, and BEL does not raise attention (scope review). **[user]** Notifications are raised by the app process, including while it sits in the tray with no window. They fire when an agent enters blocked or error, or finishes while its tab isn't focused. They are rate-limited to one per terminal per 5 s, and clicking one opens that exact tab. Windows uses toast notifications with an AppUserModelID (set via the Start-menu shortcut that `install.ps1` creates); Linux uses `org.freedesktop.Notifications`. |

## Projects and worktrees

| # | Decision |
|---|---|
| D31 | Model: Environment → Project (a git main checkout or a plain folder) → **Group** (optional folder) → Worktree (the main checkout plus linked worktrees, **always re-read from `git worktree list --porcelain`**) → Terminal tabs. **[user]** Groups are folders inside a project for organizing worktrees. They are **manual only** **[user]**: the user creates, renames and deletes them, one level deep, and moving a worktree into a group is a UI and CLI action. There is no automatic grouping. Every worktree and project can have a **custom display name** (an alias; the branch stays visible as git info). **Renaming happens in a small modal**, not inline. **[user]** One "Edit" modal per project, group or worktree holds the name field plus, for projects and groups, an **icon and colour** picker. **[user]** In the modal, **icons and colours sit in separate, labelled rows**. **[user]** Icons: a curated set of about 60 Symbols Nerd Font glyphs, plus **custom icons**. **[user]** A custom icon is either any Symbols Nerd Font glyph (search the full set by name, or paste a codepoint), or a small image file (PNG or SVG, shown at 16 px and not tinted). Colours: 8 muted swatches, "none", and a **custom colour**, chosen with a compact **colour picker** (saturation/value square plus hue strip) linked to a hex field. **[user]** The colour tints only the project or group icon, never text or status glyphs, so status colours keep their meaning. Worktree rows always show name, status glyph and git info: branch if aliased, dirty `*`, ahead/behind. Groups and aliases are zookeepr metadata in `workspace.json`, never written to git. |
| D32 | Git means the **`git` CLI, run by the daemon inside its own environment**: `git.exe` with `CREATE_NO_WINDOW` on Windows, `git` in Linux/WSL. Never Windows git on `\\wsl$` paths, never gix/libgit2. Always pass `--no-optional-locks` for status. |
| D33a | **New worktree sources.** **[user]** Create from a **new branch** (based on `origin/<default>` by default, any ref selectable), an **existing local branch**, or a **remote branch** (`origin/x` checks out a tracking branch `x`). If the chosen branch is **already checked out in a worktree anywhere** (including outside `<repo>.worktrees/`), zookeepr **opens that worktree** instead of failing, adding it to the project if it was unknown. |
| D33 | Location: **sibling `<repo-parent>/<repo>.worktrees/<slug>`** (the same as VS Code's default), with no override setting. No branch prefix. zookeepr **never writes git config**; rows show ahead/behind against the upstream only. Before creating a worktree, run a best-effort `git fetch origin <default>` (fixed ~10 s timeout, no config keys) and base it on `origin/<default>` if that exists. **[user: sibling]** |
| D34 | **No per-repo setup scripts and no repo config file in v1.** **[user]** zookeepr never runs commands from a repository. A new worktree is created, and an agent requested at creation starts right away. `.worktreeinclude` copying and per-worktree port blocks are deferred. |
| D35 | Removal is safe. Refuse to remove the main checkout, locked worktrees, the caller's own worktree, or a dirty worktree without `--force`. Close the worktree's terminals and wait for them to exit, then `git worktree remove`. **Keep the branch** unless `--delete-branch` (safe `-d`). Nothing is ever cleaned up automatically. |
| D36 | Status refresh is event-driven: OSC 133 D, OSC 7, agent state changes, mutations, window focus. Fallback: poll the active project every 60 s while the window is focused. No fs watchers. |
| D37 | Plain (non-git) folders can be projects. WSL distros shown: all registered user distros except `docker-desktop*`. Discovery never boots a distro. |

## Agents

| # | Decision |
|---|---|
| D38 | Status comes from **OSC 7501 (Program Status Protocol) only**, parsed by libghostty-vt in the daemon, with the `OSC 7501;?` probe answered. No hooks are installed in v1. Lifecycle follows the spec: working and blocked are cleared on process exit or OSC 133 A; done and error stay until seen. An omp-specific OSC 133 deviation is allowed only if M3 testing proves it necessary. Only root records are shown; child `id` records are ignored. The sanitized `msg` is kept for tooltips and attention rows. The daemon tracks a **completion generation**, which advances only on an actual result (`done`, `error`, or `idle` after `working` from harnesses that never report done). It does not advance on `working → blocked`. `agent wait --until turn-end` waits on that generation and returns the reason (`done`, `error`, `interrupted`, `blocked`, `exited`). |
| D39 | Display states are working, blocked (blocked, or error not yet seen), done (unseen), and idle. An interrupted run (`working → idle`) shows idle, never done. Seen `done` and `error` become idle. "Seen" is stored in the daemon. There is no "Clear status" action. |
| D40 | Agents run as the PTY's direct program, through a login-shell wrapper on Unix/WSL so PATH and env match. On Windows, zookeepr resolves the real `.exe` (or the node entry point) instead of a `.cmd` shim. If only a shim exists and the prompt exceeds cmd.exe limits or can't be encoded, the spawn fails with `prompt_too_long` / `prompt_unencodable`. zookeepr generates session IDs: `claude --session-id <uuid>` / `--resume <uuid>`, and `pi`/`omp --session-id <id>` (open-or-create). For Codex, the thread id is taken from Codex's own per-pane OSC 7577 saved-chat registration where the installed version emits it (openai/codex#66383; verify in M3). Only the validated UUID is extracted; reported argv and cwd are never executed. Otherwise it resumes with `codex resume --last` in that worktree, labelled ambiguous, and two panes are never bound to the same guessed id. Codex gets `--no-daemon` if supported. The initial prompt is passed as argv, never typed into a terminal that may not be ready. |
| D41 | **Auto-resume** happens on daemon start for terminals that were lost (reboot, crash, upgrade), never for ones that exited normally. Shells come back as a login shell in their last cwd. Agents come back with the harness resume argv and the stored id. Other commands come back as a fresh shell and are never re-run. Shells start first, then agents 2 at a time. Backoff retries only spawn failures and unsuccessful early resume exits. A clean exit, an explicit close or a user stop ends retries at any elapsed time. **Safe mode**: 3 unclean starts within 5 min means nothing auto-resumes. The resume argv comes only from the built-in harness table. **[user: auto-resume]** |
| D42 | WSL after a reboot: when the app starts (normally at login, in the tray, per D12), it boots only the distros that had live agent terminals, plus the selected environment. The daemons themselves are never registered to autostart; the tray app starts them. **[default]** |

## Agent control (agents drive the app)

| # | Decision |
|---|---|
| D43 | The `zookeepr <noun> <verb>` CLI talks JSON over the **local socket of its own environment's daemon**, so it works with the window closed. Inside WSL it talks to the in-distro daemon directly, with no relay. v1 commands address only the caller's own environment. Responses: `{ok:true,result}` / `{ok:false,error:{code,message,hint?}}`. Exit codes: 0 ok, 1 command error, 2 usage error, 3 transport error. IDs are opaque `p_…`, `w_…` and `t_…`. Inside a managed terminal (`ZOOKEEPR_SOCKET` is set), the CLI **never autostarts a daemon**. If the socket is unreachable (`ENOENT`, `ECONNREFUSED`, `EACCES` or `EPERM`, as a sandbox would cause), it exits 3 with `sandbox_denied` and a hint to retry with escalated permissions. This stops a sandboxed agent from starting a second daemon. |
| D44 | v1 commands: `status`, `project add\|list\|remove\|rename`, `worktree list\|current\|create\|remove\|rename\|move`, `group create\|rename\|remove`, `terminal new\|list\|send\|read\|close`, `agent spawn\|list\|send\|output\|wait\|resume [<id>\|--all]` (`wait` has one mode: `--until turn-end`, which returns the reason), `notify`, the hidden internal `usage report-claude` (the statusline reporter: reads stdin, forwards to the daemon, prints the chained statusline), `skill`, and `core serve\|connect\|keepalive\|stop\|restart\|status`. CLI-created tabs never steal focus unless `--focus` is given. `worktree create` takes `--branch` (new), `--from <ref>`, `--existing <local|remote branch>`, `--agent` and `--prompt`. It returns at once. If the branch is already checked out somewhere, it returns that worktree (D33a). Cross-process UI requests (`app.activate`, `focus_requested`) go through the native core to the attached app and are dropped if none is attached. **OSC 52 clipboard writes are disabled in v1.** |
| D45 | Socket: Linux/WSL uses `$ZOOKEEPR_SOCKET`; else `$XDG_RUNTIME_DIR/zookeepr/core.sock`, but only if that dir is owned by us, mode 0700, and **not under `/mnt/wslg`** (WSLg shares it across distros); else an owner-checked 0700 dir under `$XDG_STATE_HOME/zookeepr/run/`. Windows uses AF_UNIX via `uds_windows` at `%LOCALAPPDATA%\zookeepr\run\core.sock`. Trust is same-user only (0700 dir + `SO_PEERCRED` on Unix, user-only ACL on Windows), never TCP, no token. |
| D46 | Wire frame `[u32 stream LE][u8 kind][u32 len LE][payload]` (Herdr's), payload ≤ 16 MiB. Stream 0 carries JSON messages and events; attach streams carry DATA with byte credits. Protocol version goes in the handshake. A repaint is a **first-class ordered operation** (`PAINT_BEGIN` … `PAINT_END`). The mirror is replaced fresh, and input is held until `PAINT_END`. A recovery repaint has no history. Only one repaint is outstanding at a time, and it doesn't count toward the live-backlog limit. The daemon enables libghostty-vt **continuation tracking**, captures the repaint and parser continuation at the same byte boundary, and appends the continuation last, so a split escape or UTF-8 sequence is never orphaned. **Only the active GUI attachment sets a terminal's size.** A resize is serialized with VT writes and followed by an ordered size-applied marker before any post-resize DATA. CLI reads never resize. Logical input (paste, `terminal send`) is admitted all-or-nothing up to a size cap, with an explicit rejection event. When either end of a bridge closes, the bridge shuts down both directions. |
| D47 | Agents learn the commands from a stub `SKILL.md` in `~/.claude/skills/zookeepr/` and `~/.agents/skills/zookeepr/`. **Nothing is written automatically.** **[user]** An **Agent skills page** (Orca-style; opened from the rail's settings button or the palette action "Manage agent skills"; the settings button opens the palette filtered to settings actions: Open config, Manage agent skills, Open logs folder) lists, per environment, each target (Claude Code → `~/.claude/skills`, Codex / Pi / omp → `~/.agents/skills`). For each target it shows a status (Not installed / Installed / Update available / Modified by you) and Install / Update / Remove actions. The selected environment's daemon writes the files (marker-managed), and files it didn't write are never overwritten. CLI: `zookeepr skill install\|remove [--target claude\|agents]` acts on the caller's environment. The stub tells the agent to run `zookeepr skill`, which prints the version-matched guide. Repos are never touched. No MCP. |

## Usage

| # | Decision |
|---|---|
| D48 | **Match Orca, plus a manual reload.** **[user]** Sources: Claude uses the live `rate_limits` from a launch-scoped statusline injected via `--settings`. It chains only a **user-scoped** statusline. If the repo's project or local settings define one, zookeepr doesn't inject (it never runs repo commands, D34), and polling covers that project. plus `GET api.anthropic.com/api/oauth/usage`. Codex uses `GET chatgpt.com/backend-api/wham/usage` with the existing token. We deliberately differ from Orca here: no automatic `codex app-server` fallback, because app-server may refresh tokens, which would break D51. Copilot uses `gh api /copilot_internal/user`, falling back to Copilot CLI's `copilot-user-cache.json`. |
| D49 | Usage runs in **each environment's daemon**, which reads that environment's credentials locally, so no UNC paths are used. Only token-free readings reach the app. The app shows the selected environment's accounts. |
| D50 | Network polling is **on by default** (Orca parity), with per-provider switches only: no master switch and no disclosure notice (scope review). A manual refresh is always allowed. Polls run every 15 min and only while the window is visible and focused. On focus, refetch if the data is ≥ 5 min old. Backoff runs 30 s → 15 min and honours `Retry-After`. Manual reload (↻ or the palette action) needs ≥ 30 s between requests, joins any fetch in flight, and honours `Retry-After`. |
| D51 | Tokens are never refreshed, stored or logged. Credentials only go to hard-coded provider hosts, with redirects off and an honest `User-Agent: zookeepr/<ver>`. Errors hide the value; details go in the tooltip. **Display like Orca** **[user]**: each provider shows its icon and a percentage (the most constrained window). Clicking opens a detail popover with all windows, reset times, account, last update and ↻ reload. Where there is space, a short text line (`5h 42% · wk 18%`) is shown instead of just the percentage. Thresholds: warn at ≥ 80 %, critical at ≥ 90 %. HTTP uses `ureq` 3 with rustls and the ring provider. |

## Persistence and paths

| # | Decision |
|---|---|
| D52 | `config.toml` is edited by the user and read by the app (`%APPDATA%\zookeepr\` / `~/.config/zookeepr/`). App view state: `ui.json`, `app.lock` and `envs/*.json` (D9 naming) in `%LOCALAPPDATA%\zookeepr\` / `~/.local/state/zookeepr/`. Daemon state, per environment, lives in that environment's state dir: `workspace.json` (+`.bak`), `core.json`, `core.log` (5 MiB, one rotation). `ZOOKEEPR_HOME` isolates **everything** for dev and tests through one resolved instance layout: state, sockets, systemd unit name, WSL deploy dir, skill roots, reporter stamps and provider credential roots. In isolated mode, real-home harness discovery and outbound usage calls are off unless explicitly enabled. On Windows, the WSL-side instance root is derived from a hash of the full normalized Windows path, not its basename. |
| D53 | State writes are atomic: write and fsync a temp file, copy the current file to `.bak` **without removing it**, then rename over it (Unix, plus a parent-dir fsync) or use `ReplaceFileW` (Windows). Cosmetic writes are debounced; resume-relevant writes are synchronous (D10). On load, a missing or unparsable primary is recovered from `.bak`, and a bad file is quarantined, never overwritten. Paths are stored in their own environment's syntax (Linux paths for WSL). |
| D54 | WSL deploy path: `~/.local/share/zookeepr/core/<ver>-<hash8>/zookeepr`, deployed lazily over the `wsl.exe` pipe. Never under `/mnt/c`, and never under cache dirs. Deploy creates every needed dir (including `~/.local/share/zookeepr/bin`), checks byte length and SHA-256 before publishing the temp file, deletes temp files on failure, and **always reconciles** the `bin/zookeepr` link even when the binary already exists. |

## Packaging

| # | Decision |
|---|---|
| D55 | v1 ships unsigned. Windows: a portable zip (`zookeepr-app.exe`, `zookeepr.exe`, `ghostty-vt.dll` if used, `conpty.dll` + `OpenConsole.exe`, `linux/zookeepr` static musl, `icons\` (app ICO, tray icons, `zookeepr-toast.png`), notices) plus `install.ps1`. Linux: a tarball plus `install.sh` and a `.desktop` file. winget, scoop, AppImage, .deb and signing come later. `zookeepr` goes on PATH only inside managed terminals unless the user asks for global install. |

## Deferred past v1 (scope discipline)

These are out of v1 so the core stays small. Each can come back as a separate decision:
- Terminal scrollback search.
- Plain-URL detection and link opening (OSC 8 links are still parsed, but there is no click action).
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

- Start at login and keep running in the tray like Spotify (D12). OS notifications on (D30). No `Alt+<digit>` (D29). Claude usage polling on, like Orca (D50).

## Resolved by the user (2026-12-14)

- No terminals outside projects; add `~` as a plain-folder project instead.
- Resizable panel (D26). Thin idle circle, and no glyph on worktrees without an agent (D27).
- The Attention block lists blocked and done-unseen agents. Rail usage values are muted below 80 %.
- Status messages in sentence case with action buttons (`docs/ui/ACCEPTANCE.md` §State copy) are approved.
- Agent skills page instead of automatic writes (D47). Rejected mockup rounds deleted.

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
- Right-click copy/paste.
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
