# zookeepr — Plan

> **No longer kept up since 2026-12-25.** This was written before the code; [`DECISIONS.md`](DECISIONS.md) and the code are ahead of
> it. Nobody has to update it. Only its [performance budgets](#performance-budgets) are still in force: change them here.

zookeepr is a local, terminal-first multiplexer for coding agents (Claude Code, Codex, omp, pi) on Windows + WSL2 and Linux. Each environment runs a persistent **core daemon** (`zookeepr core serve`) that owns PTYs, an authoritative libghostty-vt screen per terminal, the project/worktree model, agent status and usage. The GPUI app `zookeepr-app` is a client; agents drive everything through the `zookeepr` CLI, with or without the window.

| Doc | Role |
|---|---|
| [`DECISIONS.md`](DECISIONS.md) | Authoritative decision record, cited here as `D<n>`. Where this plan and it disagree, DECISIONS wins. |
| `PLAN.md` (this) | The technical design as first planned (D1–D55), no longer kept up. |
| [`ROADMAP.md`](ROADMAP.md) | Milestones M0–M5 and tasks. Milestone tags in this doc (M0…M5) refer to it. |
| [`testing/E2E.md`](testing/E2E.md) | End-to-end and complex integration test plan (D18b): tiers, the `zookeepr-testkit` harness, journey catalogue, CI jobs, flake policy. [Testing strategy](#testing-strategy) summarises it. |
| [`research/`](research/) | Non-authoritative inputs, cited as `research/<file>.md §section`. Newest and aligned: `core-daemon.md`, `ui-layout-v2.md`, `usage-orca-parity.md`, `other-ades.md`. Older chunk docs predate the daemon decision; where they say `zk`, `zk guest`, `zk host`, `ZK_*`, `state.json` or `~/.cache` deploy paths, read `zookeepr`, `zookeepr core connect`, `ZOOKEEPR_*`, `workspace.json`/`core.json`/`ui.json` and `~/.local/share/zookeepr/core/…` (renamed per D13, D22, D52, D54). |

---

## Goals and non-goals

### User goals → where they are addressed

| # | Goal (planning brief) | Decisions | Section |
|---|---|---|---|
| G1 | Terminal multiplexer for coding agents, Herdr-inspired, with selected Orca features | D1 | [Architecture](#architecture-overview), [What we take](#what-we-take-from-herdr--orca--other-ades-and-what-we-cut) |
| G2 | Windows (native + WSL) and Linux; macOS not designed out | D3, D7, D37 | [Core daemon › WSL](#wsl-deploy-connect-keepalive) |
| G3 | Rust + libghostty-vt | D14, D16 | [Terminal subsystem](#terminal-subsystem) |
| G4 | GPUI UI | D25 | [UI](#ui) |
| G5 | Minimal OLED-black look; Geist + JetBrains Mono + Nerd Font icons in tabs | D27, D28 | [UI › Theme](#theme-tokens), [Fonts](#fonts) |
| G6 | Harnesses Claude Code, Codex, omp, pi (+ shell) | D4, D40 | [Agents › Harness table](#harness-table) |
| G7 | Reliable agent status (working/blocked/done/idle) | D38, D39 | [Agents › Status](#status-pipeline-and-lifecycle) |
| G8 | Projects + git worktrees grouped per environment; environment rail | D26, D31–D37 | [Projects & worktrees](#projects--worktrees) |
| G9 | Agents can drive the app (create worktrees, start agents, read/send) | D43–D47 | [Agent control CLI](#agent-control-cli) |
| G10 | Usage display "like Orca" plus manual reload | D48–D51 | [Usage](#usage) |
| G11 | Terminals survive closing the app; agents auto-resume | D6, D10, D41, D42 | [Core daemon](#core-daemon) |
| G12 | No splits: one terminal, tabs per worktree | D26 | [UI › Layout](#layout) |
| G13 | Terminal-only: no chat, ACP, MCP; remoting only to Linux servers over SSH (alpha 6) | D2, D47 | [Non-goals](#non-goals-d2) |
| G14 | Correctness > minimal/maintainable > potato performance | D5, D15, D23 | [Performance budgets](#performance-budgets) |
| G15 | CLI named `zookeepr`; two binaries | D13 | [Repository layout](#repository-layout) |
| G16 | Sibling worktree location | D33 | [Worktree create flow](#create-flow) |
| G17 | Standard Windows build (native MSVC) | D17 | [Build](#build-ci-packaging-dev-setup) |
| G18 | Apache-2.0, Herdr code reusable | D19 | [Repository layout](#repository-layout) |
| G19 | Keyboard-first: the palette for what is typed, small menus for what is picked | D29 | [Keybindings](#keybindings) |
| G20 | Survey other ADEs before deciding | — | [What we take](#what-we-take-from-herdr--orca--other-ades-and-what-we-cut) (`research/other-ades.md`) |

### Non-goals (D2)

Chat view, ACP, remoting (mobile, cloud, bots; Linux servers over SSH come in alpha 6), MCP server, split panes, mods/plugins, in-app diff/review, $-cost estimates, automatic worktree cleanup. Also out of v1: arm64 (D3), signing and package managers (D55), and everything in [Deferred past v1](#deferred-past-v1).

### Priorities (D5)

Correctness first (authoritative daemon VT, typed model, atomic state, safe removal), then minimal code (one daemon kind, one protocol integer, threads not tokio, no fs watchers), then potato performance (zero idle wakeups, attach-only-visible, capped scrollback). Size target: daemon + CLI ≈ 5–7 kLOC excluding git/agents/usage (`research/core-daemon.md §TL;DR 10`).

---

## Architecture overview

### Processes

```mermaid
flowchart LR
  subgraph WIN["Windows host"]
    APP["zookeepr-app.exe (GUI, mirror VT per attached tab, ui.json)"]
    BRN["zookeepr.exe core connect (stdio pump)"]
    WD["zookeepr.exe core serve (native daemon, versioned copy, ConPTY, Job Objects)"]
    WCLI["zookeepr.exe CLI (agents in Windows tabs)"]
    BRW["wsl.exe -d Ubuntu --exec .../zookeepr core connect"]
    KA["wsl.exe -d Ubuntu --exec .../zookeepr core keepalive (hidden, detached; launched by the WSL daemon via interop)"]
  end
  subgraph WSL["WSL distro Ubuntu"]
    LD["zookeepr core serve (static musl, systemd-run --user or setsid)"]
    LCLI["zookeepr CLI (agents in WSL tabs)"]
  end
  APP -->|"stdio frames"| BRN
  BRN -->|"AF_UNIX core.sock"| WD
  WCLI -->|"AF_UNIX core.sock"| WD
  APP -->|"stdio frames"| BRW
  BRW -->|"unix socket"| LD
  LD -.->|"launches via interop"| KA
  KA -.->|"keeps distro running while daemon lives"| LD
  LCLI -->|"ZOOKEEPR_SOCKET"| LD
  WD --> WPTY["ConPTY: pwsh, cmd, agents"]
  LD --> LPTY["Linux PTYs: bash, zsh, fish, claude, codex, pi, omp"]
```

- One daemon per environment (`native`, `wsl:<distro>`, `ssh:<key>`), identical code everywhere (D6, D7). Native Linux is the left half only: app → `zookeepr core connect` → `$XDG_RUNTIME_DIR/zookeepr/core.sock` → daemon; no keepalive.
- The app reaches **every** daemon, native included, through a `zookeepr core connect` child process speaking the framed protocol on stdio (Herdr's `hc connect` shape, `research/core-daemon.md §How Herdr does it`; `wsl.exe -d <distro> --exec …` for WSL, the system's `ssh` for a server, [below](#linux-servers-over-ssh)). Endpoint resolution, autostart, lock handling, the versioned-copy launcher and `uds_windows` live **only** in `zookeepr::ipc`; the app has no socket code and never depends on the `zookeepr` crate (D14).
- The CLI talks directly to its own environment's socket (D43, D45). Inside a terminal, `PATH` starts with `<state>/terminal-bin`, whose `zookeepr` runs the serving core's build, so CLI and daemon builds match also after an upgrade (D11, D22; [Upgrades](#upgrades-and-versioned-copies-d11)).
- Terminal children run in the environment's **PTY holder** ([PTY holder](#pty-holder)), not in `core serve`: they outlive a core restart, upgrade or crash, and end with their holder (a reboot, a holder crash, `core stop`), after which they are auto-resumed (D10, D41). Windows: per-terminal kill-on-close jobs (a hard guarantee). A packaged app's children (pwsh from the Store) start outside every job, even one that forbids breakaway; while a terminal's own program is packaged, the daemon puts them into its job within 250 ms (only a daemon that dies inside that window leaves one behind), and a tab close puts back the rest first. Linux under systemd: the transient service's cgroup is cleaned up by systemd (default `KillMode`). Linux without systemd: SIGHUP on master close plus `killpg`, which a process that ignores SIGHUP or changes session can escape; before auto-resuming an agent the daemon checks that the recorded pid/start time is gone, and otherwise marks it `Stopped{still_running}` instead of starting a duplicate.

### State ownership

| State | Owner | Persisted in | Notes |
|---|---|---|---|
| PTYs, child processes, Job Objects | daemon | — | die with the daemon (D10) |
| Authoritative VT screen + scrollback | daemon | — | answers DA/DSR/OSC with no GUI (D8) |
| Title, cwd (OSC 7), OSC 133 marks, OSC 7501 status, notify | daemon | `last_cwd` | sent as events |
| Terminal records (kind, argv, harness, session id, cwd, order, size, state, exit) | daemon | `workspace.json` | drives resume (D41) |
| Projects, groups, icon and colour choices, worktree metadata and tab order | daemon | `workspace.json` | worktree list re-read from git (D31) |
| Agent status, completion generation, seen generation | daemon | `workspace.json` (seen) | D38, D39 |
| App view (`visible`, `focused`, `selected_project`, `visible_terminal`) | app → daemon (`app.view`) | — (connection-scoped, cleared on EOF) | D36, D50 |
| Usage readings (token-free) | daemon | `usage.json` | D49 |
| Display facts (fg/bg/cursor colour, cell px, last grid) | app → daemon | `core.json` | used for query replies while headless |
| Daemon settings (shell, scrollback, resume, agents, per-provider usage switches) | app → daemon (`core.settings`) | `core.json` | D9, D50 |
| Environment list (servers, hidden envs; the WSL distros the user added), order | app | `config.toml`; `ui.json` | D9, D37 |
| Selection, collapse, panel width, window geometry | app | `ui.json` | D9, D52 |
| Single-instance lock | app | `app.lock` | D9 |
| Cached per-env snapshot (projects, agent rows, live-agent flag) for stopped distros | app | `envs/native.json`, `envs/wsl-<hash8>.json`, `envs/ssh-<key>.json` | lazy connect, D42 boot rule (D9) |
| Mirror VTs, render state, fonts | app | — | visible tab + LRU 2 (D8) |
| `config.toml` | user; the app's settings page changes one key at a time | `config.toml` | D29, D52 |

### Tray and login lifecycle (D12, D42)

Closing the window destroys the window and GPU resources but leaves `zookeepr-app` running as a tray client connected to daemon events. Open recreates the window; Quit exits the app without stopping cores; Quit and stop all terminals says how many agents and terminals end, stops the cores and exits; the next start resumes what it stopped. The latter is also a palette action. Above them the menu names the agents that need the user, the counts and the usage limits (`vm/tray/menu.rs`; DECISIONS "The tray menu tells what is going on"). Windows uses `Shell_NotifyIconW` through `windows-sys`; Linux implements StatusNotifierItem over D-Bus with `ksni`, assessing its transitive dependency and runtime cost without introducing a second async runtime. If no Linux tray host exists, close quits the app and cores keep running. GPUI must keep its event loop alive with zero windows; M0 S3 gates this and the tray-only private-memory budget (D25a).

`app.start_at_login` defaults to false (DECISIONS 2026-12-29). Turned on, it registers a Windows `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` entry or Linux `~/.config/autostart/zookeepr.desktop` to launch the app in the background without opening a window. On startup, including login, the app boots only those of the added WSL distros whose cached snapshots had live agent terminals, plus the selected environment; daemons never register themselves for autostart. Disabling the setting removes the registration.

### Threading model (D15)

No tokio anywhere. Threads block; channels are `std::sync::mpsc`. Idle means every thread is parked: zero wakeups.

| Process | Thread | Count | Blocks on |
|---|---|---|---|
| daemon | accept | 1 | `accept()` |
| daemon | client reader / writer | 2 per client | socket read / bounded queue (8 MiB cap → disconnect; socket `shutdown` unblocks a stuck writer) |
| daemon | PTY reader (feeds that terminal's VT under a short per-terminal mutex) | 1 per terminal | Unix: `poll(master, cancel_fd)` then nonblocking `read()`; Windows: blocking `ReadFile`; 64 KiB buffer |
| daemon | PTY writer | 1 per terminal | input queue (8 MiB; logical inputs admitted all-or-nothing, D46); Unix waits on `poll(master POLLOUT, cancel_fd)` |
| daemon | child waiter | 1 per terminal | Windows `WaitForSingleObject`; Unix `waitpid` on the direct child, independent of PTY EOF |
| daemon | worker pool (git, HTTP, fs copy, the internal subprocess runner) | 2 | job channel |
| daemon | usage scheduler + ≤3 short-lived fetch threads | 1 (+3) | `recv_timeout(next_deadline)`; plain `recv()` when the automatic predicate is false |
| daemon | persistence writer (cosmetic writes debounced 300–500 ms; lifecycle writes synchronous on the caller) | 1 | channel |
| daemon | timer (backoff, idle exit, event coalescing, wait deadlines) | 1 | sleep-until-next-deadline |
| bridge (`core connect`) | stdin→socket / socket→stdout | 2 | blocking read; either side's EOF shuts down both directions and exits |
| WSL keeper (`core keepalive`) | main | 1 | blocking read until daemon EOF |
| app | GPUI main/UI thread: model, layout, paint | 1 | event loop |
| app | env connection reader (demux; feeds attached mirror VTs, sets dirty, one coalesced wake) | 1 per env | bridge stdout |
| app | env connection writer | 1 per env | queue |
| app | misc (WSL discovery, deploy) | pool of 2 | jobs |

All stacks are 128 KiB except the UI thread. A panic in a reader ends only its terminal (`panic = "unwind"`).

---

## Repository layout

```
zookeepr/
├─ Cargo.toml              # workspace: resolver 3, edition 2024, lints, release profile (D18)
├─ Cargo.lock
├─ rust-toolchain.toml     # 1.100.1, targets x86_64-unknown-linux-{gnu,musl}, x86_64-pc-windows-msvc (D16)
├─ rustfmt.toml            # max_width 120, style_edition 2024
├─ .cargo/config.toml      # +crt-static for windows-msvc
├─ deny.toml               # cargo-deny: advisories, license allowlist, crates.io-only sources
├─ about.toml, about.hbs   # cargo-about → THIRD-PARTY-NOTICES (D19)
├─ THIRD-PARTY-NOTICES     # generated; CI checks freshness
├─ LICENSE                 # Apache-2.0
├─ licenses/               # Geist OFL, JetBrains Mono OFL, Nerd Fonts (audited), libghostty-vt MIT + deps, ConPTY MIT
├─ justfile                # every recipe, with its owning ROADMAP task, is in the canonical table under Build/CI › Recipes
├─ ci/                     # test-hook-names.txt (M1.X7, read by `just no-test-hooks`), mutants-gate.sh (M0.B10), images, wsl provisioning, lint fixtures
├─ AGENTS.md               # contributor + coding-agent rules; CLAUDE.md = "@AGENTS.md"
├─ .agents/skills/         # procedures as skills; .claude/skills links to them
├─ CHANGELOG.md
├─ PATCHES.md              # created only when a vendored crate patch is needed (D25)
├─ assets/fonts/           # Geist[wght].ttf, JetBrainsMono[wght].ttf, JetBrainsMono-Italic[wght].ttf, SymbolsNerdFontMono-Regular.ttf (≥ v3.5.1)
├─ assets/icons/           # selected zookeepr mark and platform icon assets (D28a)
├─ dist/                   # install.sh, install.ps1, zookeepr.desktop
├─ third_party/            # gitignored; `just fetch` drops sha-pinned ghostty tarballs/zip + ConPTY nupkg here
├─ vendor/                 # only if PATCHES.md has entries
├─ .github/workflows/      # ci.yml, mutants-weekly.yml, e2e-nightly.yml, test-weekly.yml, release.yml
├─ docs/                   # DECISIONS.md, PLAN.md, ROADMAP.md, security.md, testing/E2E.md, research/
└─ crates/
   ├─ ghostty-vt-sys/      # links="ghostty-vt"; build.rs only links; committed bindings per target
   ├─ zookeepr-vt/         # safe wrapper; the ONLY crate using ghostty-vt-sys
   ├─ zookeepr-proto/      # frames + message/record types, serde only, no I/O deps
   ├─ zookeepr/            # bin: CLI + core serve|connect|keepalive|stop|restart|status
   ├─ zookeepr-app/        # bin: GUI (windows subsystem); src/vm/ = gpui-free view models, src/ui/ = GPUI rendering (D14)
   └─ zookeepr-testkit/    # TEST-ONLY harness (publish = false): dev-dependency only, never linked into a release binary (D14, D18b)
```

| Crate | Key modules | Responsibility |
|---|---|---|
| `ghostty-vt-sys` | `build.rs`, `bindings_linux.rs`, `bindings_windows.rs` | Link libghostty-vt 1.1.0 (static on Linux, per-M0 on Windows). Bindings regenerated by `just bindgen` (maintainer-only, libclang) and committed; normal builds need no libclang. |
| `zookeepr-vt` | `terminal.rs` (new/resize/write/options), `callbacks.rs` (WRITE_PTY, TITLE, PWD, SEMANTIC_PROMPT, PROGRAM_STATUS, DESKTOP_NOTIFICATION, SIZE, COLOR_SCHEME, XTVERSION, RENDER_HOLD, RESET), `paint.rs` (port of Herdr `paint_with_reflow` + continuation export; mode 9001 read from ghostty's own mode state), `render.rs` (RenderState rows/cells, dirty bits, row ids), `input.rs` (key/mouse/focus/paste encoders incl. win32-input), `text.rs` (plain formatter for `read`, selection) | Safe API used by daemon (authoritative VT) and app (mirror). |
| `zookeepr-proto` | `frame.rs` (codec, 16 MiB cap), `msg.rs` (management envelope, hello/welcome, requests, events), `model.rs` (`EnvId`, `ProjectId`, `WorktreeId`, `TermId`, records), `status.rs`, `usage.rs`, `error.rs` | Shared by CLI, daemon and app. Pure types + codec over byte slices: no I/O deps and no optional I/O feature (CI check). |
| `zookeepr` | `cli/` (clap verbs), `ipc/` (server, client, endpoint resolution, autostart launcher, versioned copy, bridge, keepalive, systemd-run / detached spawn), `pty/` (`unix.rs` rustix, `conpty.rs`, `job.rs`), `env/` (shell detection, terminal env, shell integration), `git/` (git spawner and parsers), `worktree/` (create/remove, groups and aliases), `agent/` (status, harnesses, wait, skill + `GUIDE.md`), `usage/` (scheduler, providers, HTTP), `store/` (atomic state), `core/` (lifecycle, idle exit, `restart_if_idle`), `resume/` (auto-resume plan, schedule, retries) | D14 modules plus `cli` and `core`. Platform `#[cfg]` only in `pty/`, `ipc/platform/`. |
| `zookeepr-app` | `conn/` (**gpui-free** client engine, in mutation scope but for its IO shell: per-env connection over a `core connect` child for every env, connection IO and WSL deploy over the `wsl.exe` pipe), `wsl.rs` (registry discovery, UNC↔Linux path strings), `mirror.rs` (attach IO), `vm/` (**gpui-free** view models and app logic, every file `src/vm/*.rs`: tree order, tab strip, `attention.rs` (attention queue), `reconnect.rs` (reconnect backoff), `mirror_lru.rs` (attach/LRU-2 policy), palette ranking, usage text; no `gpui` import, checked; in mutation scope), `ui/` (**GPUI rendering only**: `root.rs`, `topbar.rs`, `tabs.rs`, `sidebar/{envs,attention,tree,agents,usage}.rs`, `palette.rs`, `text_input.rs`, `terminal_view.rs`, `grid_paint.rs`, `sprites.rs`, `theme.rs`, `actions.rs`; excluded from mutation, covered by the UI pixel suite), `font_files.rs` (embedded font bytes), `config.rs`, `ui_state.rs` (`ui.json`, `envs/*.json`, `app.lock`), `notify.rs`; cargo features `ui-test` (headless window) and `test-hooks` (e.g. `--e2e-control stdio`), neither in release builds | GUI only. Never depends on `zookeepr`; no socket code (D14). |
| `zookeepr-testkit` | `instance.rs`, `daemon.rs`, `wire.rs` (`TestApp`), `mirror.rs`, `repo.rs`, `fake.rs`, `cli.rs`, `app.rs` (`AppDriver`), `clock.rs`, `journey.rs`, `procs.rs`, `wsl.rs`; helper bins `zk-fake-harness`, `zk-test-block`, `zk-probe`, `zk-emit`, `git-shim`; `tests/e2e_*.rs`, `tests/int_storms.rs` (details: `testing/E2E.md §2.1`) | **Test-only**, `publish = false`. Depends on `zookeepr-proto` and `zookeepr-vt`; drives the `zookeepr` and `zookeepr-app` **binaries**, never their crates. Only a `[dev-dependencies]` entry; no async runtime. |

Dependency rules (CI-enforced with `cargo tree`): `zookeepr-app` ↛ `zookeepr`; `zookeepr-proto` ↛ `ghostty-vt-sys`/`zookeepr-vt`/`ureq`; only `zookeepr-vt` uses `ghostty-vt-sys`; `zookeepr-testkit` appears in no `[dependencies]` table and in no normal or build edge (`cargo tree --workspace -e normal,build -i zookeepr-testkit` prints nothing), so no release dependency graph contains it; `zookeepr-app/src/vm/` and `src/conn/` import no `gpui`. Copied Herdr files carry "Derived from herdr-… <path>, Apache-2.0; modified" headers (D19). `AGENTS.md` carries Herdr-core's rules: deciding code separate from IO, platform code only in `platform/`, no abstraction before a second caller, files < 32 KB, tests isolated via `ZOOKEEPR_HOME`, no tokio, no new dependency without a stated reason (`research/architecture.md §12`).

---

## Core daemon

### Lifecycle

```mermaid
stateDiagram-v2
  [*] --> Spawning: client finds no socket and holds spawn.lock
  Spawning --> Starting: process runs from versioned dir
  Starting --> [*]: core.lock busy, another daemon serves
  Starting --> Classifying: core.lock held, previous core.json and workspace.json read
  Classifying --> Committed: start class, unclean marker and crash window written synchronously
  Committed --> SafeMode: 3 unclean starts in 5 min
  Committed --> Resuming: otherwise, socket bound
  Resuming --> Serving: shells spawned, agents queued 2 at a time
  SafeMode --> Serving: socket bound, nothing resumed
  Serving --> Serving: Resume all or per-terminal Resume
  Serving --> Idle: 0 live terminals, 0 pending work, 0 counted clients
  Idle --> Serving: client connects or terminal spawns
  Idle --> Exited: 60 s elapsed
  Serving --> Draining: core.stop, core.restart, restart_if_idle accepted, SIGTERM
  Draining --> Exited: admission closed, terminals handed over to the PTY holder (stop: ended), state flushed, clean flag set
  Serving --> Crashed: panic, kill, VM shutdown or logoff
  Crashed --> [*]: next client autostarts; Classifying sees an unclean previous run
  Exited --> [*]
```

### Autostart, locks, idle exit (D10)

1. A client (`core connect` or the CLI; the statusline reporter never autostarts) resolves the endpoint in `zookeepr::ipc` and connects. Inside a managed terminal (`ZOOKEEPR_SOCKET` set), the CLI never autostarts. `ENOENT`, `ECONNREFUSED`, `EACCES` and `EPERM` all exit 3 with `sandbox_denied` and nothing is spawned (D43). On Windows a missing or stale socket is `ConnectionRefused` (10061), never `NotFound`, and `bind` over an existing socket file is `AddrInUse` (10048): the launcher treats both (delete a stale file only after a failed connect and the lock check). For unmanaged callers, on `ENOENT`/`ECONNREFUSED`: take `spawn.lock` (blocking, 15 s), retry connect, ensure the versioned copy, spawn `core serve` detached ([Detaching per OS](#detaching-per-os)), wait ≤ 15 s for the socket (the app's WSL hello timeout is 45 s to cover a cold VM, `research/core-daemon.md §Start, connect, stop`). `core status` and `core stop` never autostart; `core restart` autostarts only the new build after the old one exits.
2. `core serve` takes `core.lock` with `File::try_lock`. Busy → exit 0. Only the lock holder may unlink a stale socket and bind (Orca's rule).
3. Startup order (crash-loop protection must be durable before anything can crash again):
   1. Read the previous `core.json` and `workspace.json` (with `.bak` recovery, [Atomic writes](#atomic-writes-d53)), and take over every PTY holder still running ([PTY holder](#pty-holder), Adoption). One that lives and cannot be taken over stops the start here, before anything is written.
   2. Classify the start ([table](#persistence-and-auto-resume-d41)).
   3. **Synchronously** commit the new `core.json`: pid, build, proto, boot id, start time, `clean_exit=false`, and the updated `unclean_starts_ms` window. Nothing is spawned before this write (and its directory fsync) returns.
   4. Reconcile every persisted terminal state explicitly: a `Running` terminal a holder still runs stays `Running` (adopted at bind); other `Running`, `Pending` and `Backoff` from the previous run become `Lost` (or `Stopped{…}` if not resumable); `Exited` and `Stopped` stay.
   5. Bind the socket, then resume (unless safe mode), then serve.
4. Idle exit: 0 live terminals **and** 0 pending recoveries/launches/mutations **and** 0 counted clients for 60 s → clean exit. Connections whose handshake `client` is `keepalive` or `reporter` are not counted; the roles exist for lifecycle accounting, not security (D10).
5. Shutdown: `core.stop` → terminals marked `Stopped{user}` (no resume), or `Lost` with `resume:true` ("Quit and stop all terminals": the next start resumes them), and the PTY holders end their programs and exit. `core.restart`, an accepted `restart_if_idle`, SIGTERM and logout first **hand every terminal over** to its holder ([PTY holder](#pty-holder)): a terminal the holder keeps stays `Running`. Before the holder (and for what no holder keeps): `core.restart`, an accepted `restart_if_idle`, SIGTERM and logout are **planned resumable shutdowns** → terminals marked `Lost`. All paths first close admission (new requests get `busy`), hang up PTYs (close jobs on Windows), flush state synchronously, set `clean_exit=true`, exit; the socket file is left for the next lock holder.
6. Crash: no handler. Lifecycle state that affects resume eligibility was already committed synchronously; only cosmetic metadata (titles, cwd, seen) can be ≤ 500 ms stale. The app sees EOF, reconnects with backoff 0, 1, 2, 5, 10, 30 s, capped at 5 attempts per rolling 60 s (the cap wins: attempts at 0, 1, 3, 8, 18, 60 s); reconnecting autostarts.

### Detaching per OS

- **Windows.** The process chain is **GUI → jobbed bridge → detached daemon**. The app creates one Job Object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_BREAKAWAY_OK` and puts only bridges (`core connect`, `wsl.exe` bridges) and disposable helpers in it, so they die with the app. The bridge's launcher spawns `core serve` with `CreateProcessW(DETACHED_PROCESS | CREATE_BREAKAWAY_FROM_JOB | CREATE_SUSPENDED)` (`CREATE_NO_WINDOW` is ignored with `DETACHED_PROCESS`), a `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` of NUL + log handle only, and **no** new process group (it would disable Ctrl+C for children). Before resuming the suspended daemon, the launcher checks membership with `IsProcessInJob(child, app_job)`: if the daemon is in our kill job it is terminated and the start fails with `breakaway_denied`. Falling back into the app's kill job is never accepted. If the launcher's **own** (innermost) job forbids breakaway (a CLI or bridge started directly inside a restrictive job, with no app job between), the spawn fails with `ERROR_ACCESS_DENIED` and the start fails with `breakaway_denied` (only a CLI or bridge started directly inside such a job hits this; the app's own bridge job allows breakaway). An **outer** launcher job above the app's job does **not** make the spawn fail (S5, `docs/spikes/d-wsl.md` P4): with nested jobs `CREATE_BREAKAWAY_FROM_JOB` leaves only the jobs that allow it, so a daemon under an outer job without `BREAKAWAY_OK` leaves the app's job and lands in the outer one. That is accepted; on start the daemon checks its own job (`IsProcessInJob(self, NULL)`, then `QueryInformationJobObject(NULL, …)`), and when that job has `KILL_ON_JOB_CLOSE` it reports `persistence:"degraded"` with the warning `outer_kill_job` ("terminals won't survive closing <launcher>"; the app shows `copy.outer_kill_job`, §States) in `welcome`, `status` and every terminal-creating result. Measured launchers: Explorer runs apps in a `BREAKAWAY_OK` job, Windows Terminal 1.25 and VS Code 1.146 terminals in no job, so all three end with the daemon in no job. Each terminal runs in its **own** kill-on-close Job Object whose only handle the daemon holds: closing a tab terminates that tree; daemon death closes every handle and kills everything, so a resume never duplicates a live `claude --resume` (D10). Child env is rebuilt per spawn from the registry (`CreateEnvironmentBlock`) so PATH changes appear without a daemon restart. The daemon refuses to run elevated unless `ZOOKEEPR_ALLOW_ELEVATED=1`. M0.S5 exercises this exact chain from Explorer, Windows Terminal and VS Code (herdr-core `platform/windows.rs:771-860`).
- **Linux / WSL with systemd** (`/run/user/$UID/systemd/private` exists; tested at that path, never under `$XDG_RUNTIME_DIR`, which older WSLg setups point at `/mnt/wslg/runtime-dir` even while the user manager runs, so the launcher would silently fall back to `setsid`; `systemctl` and `systemd-run` are run with `XDG_RUNTIME_DIR=/run/user/$UID`): a transient **service**, never `--scope`:

  ```sh
  systemd-run --user --collect --quiet \
    --unit "zookeepr-core-<instance8>-<ver>-<hash8>" \
    -p OOMPolicy=continue \
    --setenv=ZOOKEEPR_HOME=<resolved, if set> \
    --setenv=ZOOKEEPR_STATE_DIR=<resolved state dir> \
    --setenv=ZOOKEEPR_SOCKET=<resolved socket path> \
    --setenv=ZOOKEEPR_ENV=<native|wsl:<distro>> \
    --setenv=XDG_RUNTIME_DIR=… --setenv=HOME=… --setenv=WSL_DISTRO_NAME=… --setenv=WSL_INTEROP=… \
    <versioned bin> core serve
  ```

  The env is an explicit **allowlist** resolved by the launcher (instance paths, env id, and the session facts the daemon needs: `HOME`, `USER`, `SHELL`, `XDG_RUNTIME_DIR`, `LANG`, `WSL_DISTRO_NAME`, `WSL_INTEROP`); the caller's environment is never copied wholesale. A caller's `WSL_INTEROP` becomes `/run/WSL/1_interop` where that socket accepts a connection, so that Windows programs started in terminals outlive the app whose bridge started the core (DECISIONS 2026-12-24). Test builds only (`test-hooks` cargo feature) also pass through an explicit bootstrap file `<h>/test/bootstrap.toml`; release builds ignore it, and a release-build test proves the allowlist. `<instance8>` is a hash of the resolved instance root, so two isolated `ZOOKEEPR_HOME`s of the same build get different units. No `KillMode=process`: the default control-group cleanup ends every descendant when the service stops, and the launcher waits for an old unit to be inactive before a replacement recovers. The daemon verifies on start that the socket path it was given equals the one it resolves; a mismatch exits with an error rather than serving the wrong instance.
- **Linux / WSL without systemd:** double-fork + `setsid`, stdio → `/dev/null` + `core.log`, same allowlisted env. Weaker cleanup guarantee (see [Architecture](#processes)).
- No env capture on Unix: shells are login shells and agents run through a login-shell wrapper (D40). Linger is documented, never enabled by us. The daemon's one environment probe (M1.W6) runs the user's shell once at start: bash, zsh and fish interactive and login (`-i -l -c`, as the wrapper's `-lic`, so `.bashrc`/`.zshrc` PATH additions count), in a session of its own with stdin `/dev/null` and `ZOOKEEPR_RESOLVING_ENVIRONMENT=1`, the PATH read between markers, 10 s bound; a plain `-l -c` run only when that gives no PATH (Agent decisions 2026-12-20).

### WSL deploy, connect, keepalive

Discovery (app): registry `HKCU\Software\Microsoft\Windows\CurrentVersion\Lxss\{GUID}` (`DistributionName`, `Version`, `DefaultDistribution`), never boots WSL or triggers the installer; fallback `wsl.exe -l -q` with `WSL_UTF8=1` + UTF-16LE detection; `docker-desktop*` filtered; running state via `wsl.exe -l --running -q` at app start and when the switcher opens, never polled (D37, `research/terminal-core.md §E`).

While the app runs it watches `HKCU\…\Lxss` (a registry change notification; its parent key while WSL was never used) and reads the registrations again after each change (`wsl::watch_app`, `vm/distro_list.rs`): registrations installing or uninstalling (`State` 3 or 4) are not listed; a new one is only offered behind `+`; an added one in its first-run setup (`RunOOBE` 1) is asked whether it runs once that ends; a gone one is dropped with its lists.

A distro is an environment once the user added it, behind `+` or on the settings page (`ui.json` `distros`, by registration GUID; DECISIONS "A distro is added by the user"); of the others only the names are known.

Connect sequence for `wsl:<D>`, one of those the user added, run only when the distro is already running (`wsl.exe -l --running -q` never boots), the user selects or starts it, or at app start its cached snapshot had live agent terminals (D42):

1. Check (D54): `wsl.exe -d D --exec /bin/sh -c '<deploy script>' sh check <root> <ver>-<hash8> <N> <S>` (`CREATE_NO_WINDOW`, 45 s timeout, nothing on stdin), where `N` and `S` are the byte length and SHA-256 of the bundled `linux/zookeepr`, `<bin>` = `<root>/core/<ver>-<hash8>/zookeepr`, `<link>` = `<root>/bin/zookeepr`, `<root>` = `$HOME/.local/share/zookeepr` (or the isolated instance root, below; a relative `<root>` is taken under `$HOME`). It prints `ok` when `<bin>` is a regular executable file of exactly `N` bytes whose SHA-256 is `S` (and then reconciles the link), else `missing` or `corrupt`. Every app start and reconnect runs it: a same-size corrupt binary that still executes is caught, which neither `test -x` nor a `core --version` handshake does. S5 measured ≈ 100 ms per call, of which `sha256sum` of the 5 MB binary is ≈ 5 ms.
2. On `missing` or `corrupt`, the same script with `deploy` instead of `check` reads exactly `N` bytes from stdin (a second `wsl.exe` call; the deploy part of the script):

   ```sh
   set -eu
   d="$root/core/<ver>-<hash8>"; b="$d/zookeepr"; mkdir -p "$d" "$root/bin"
   find "$d" -maxdepth 1 -name '.z.*' -mmin +10 -delete  # temps of a SIGKILLed deploy
   t=$(mktemp "$d/.z.XXXXXX"); trap 'rm -f "$t"' EXIT; trap 'exit 1' HUP INT TERM PIPE
   head -c "$N" >"$t"; chmod 755 "$t"
   test "$(wc -c <"$t")" -eq "$N"
   test "$(sha256sum "$t" | cut -d" " -f1)" = "$S"
   mv -f "$t" "$b"; trap - EXIT
   ```

   Then, **always** (in both calls, also when the binary already existed; not beside an `.install-manifest` or where `bin/zookeepr` is a file), reconcile the stable link: `mkdir -p "$root/bin"; ln -sfn "$b" "$root/bin/zookeepr.tmp"; mv -Tf "$root/bin/zookeepr.tmp" "$root/bin/zookeepr"`. The signal traps make a `wsl.exe` killed mid-pipe leave no temp file (S5); only SIGKILL can, and the age-limited sweep removes those without touching a concurrent deploy's temp (AC-WSL-28). The tested prototype is [`spikes/s5-wsl/deploy.sh`](https://github.com/MojangPlsFix/zookeepr/blob/c46c8be8/spikes/s5-wsl/deploy.sh) (it sweeps every `.z.*`; the product keeps the age limit). Never `/mnt/c`, never cache dirs. GC keeps the newest two dirs not in use.
3. Bridge: `wsl.exe -d D --exec <bin> core connect` (absolute path; `--exec` avoids `$` expansion and `--cd` pitfalls). stderr lines → app log `bridge[D]`. The bridge is a dumb byte pump; the handshake is end-to-end app↔daemon, so a newer bridge can talk to an older daemon.
4. Keepalive (D7) is **the daemon's job**, the same whether the first client was the app or a headless CLI. On start, the WSL daemon launches its Windows-side keeper through the **distro init's interop server**: `WSL_INTEROP=/run/WSL/1_interop <wsl.exe> -d "$WSL_DISTRO_NAME" --exec <bin> core keepalive` with stdio on `/dev/null`, detached from the daemon's session so it survives the CLI's shell. `zookeepr` detaches it itself (double fork + `setsid()`, as the launcher does), never through a distro tool: busybox distros (Alpine) have no util-linux `setsid -f`. Never with the daemon's inherited `WSL_INTEROP`: a session's interop socket is served by that session's `wsl.exe`, so the keeper would become its child (inside the app's kill job when the session is a bridge, dying with the app) and the socket disappears with the session, so no relaunch can work (S5 measured both). `/run/WSL/1_interop` (a link to init's socket; `2_interop` under systemd) is served by `wslhost.exe` under `wslservice.exe` for the instance's lifetime, outside every user job; the keeper runs there without a window. `<wsl.exe>` is found as `wslpath -u 'C:\Windows\System32\wsl.exe'`, i.e. under the automount root from the environment probe (M1.W6), never a hard-coded `/mnt/c`. The keeper connects back as `client:"keepalive"` (S5: ≈ 100 ms after launch), blocks, and exits on daemon EOF; the daemon accepts one and refuses a second with `refused{already}`. If the keeper disconnects while the daemon lives, the daemon relaunches it with backoff 0, 1, 2, 5, 10, 30 s. Persistence: when `WSL_INTEROP` is unset in the daemon's environment, interop is off (`[interop] enabled=false`) and the daemon reports `persistence:"degraded"` without launching anything (the `WSLInterop` binfmt entry stays registered and enabled VM-wide, so it is no signal); otherwise it is `degraded` until a keeper's `hello` is accepted, and a launch whose keeper has not connected within 30 s counts as failed (with interop off through `1_interop`, the launched `wsl.exe` hangs instead of failing). `degraded` appears in `welcome`, `status` and every terminal-creating result (`terminal new`, `agent spawn`, `worktree create`); the UI shows `⚠ not durable` on the environment segment. A terminal is reported durable only after the keeper is connected; the daemon never reports `durable` by default. Effect: the distro lives exactly as long as its daemon; after idle exit the keeper exits on EOF and the distro stops ~15 s later (S5: 15.3–15.9 s), the VM ~60 s later (`instanceIdleTimeout`/`vmIdleTimeout` defaults). Without a keeper, closing the last WSL window stops the distro within ~15 s and kills the daemon, with or without systemd (S5).
5. Isolated instances: when the Windows app runs with `ZOOKEEPR_HOME=<h>`, the WSL-side instance root is `$HOME/.zookeepr-home/<hash8 of the full normalized Windows path of h>`, passed as `ZOOKEEPR_HOME` via `--exec env …` to deploy, connect and (through the daemon) keepalive alike (D52). Two Windows dev homes with the same basename never share WSL state.

Headless D42: the app is the only writer of `envs/*.json`, so a WSL agent created while the app is closed only triggers the post-reboot boot rule if the app saw it before shutdown. This limitation remains if the app was quit or never saw the agent; `zookeepr status` inside the distro and the reconnect snapshot show everything that did resume.

### Linux servers over SSH

From alpha 6 (DECISIONS "Linux servers over SSH"; proof, measurements and the remote script: `docs/spikes/f-ssh.md`; criteria: `docs/acceptance/servers.md`). A server is the environment `ssh:<key>`, an entry `[servers.<key>]` of `config.toml`. It runs the same static core as a distro, which calls itself `native`; the app puts the connection's id on everything it receives.

**Connect.** One `ssh` child per server: `%SystemRoot%\System32\OpenSSH\ssh.exe` on Windows, the first `ssh` on `PATH` on Linux, 8.5 or newer. One sign-in covers all of it:

1. `ssh <fixed options> [-o BatchMode=yes] -- <destination> <one-line sh start>`. The options switch off what a user's config may add and a bridge cannot bear: a terminal, a remote command, forwarded agents and ports, a shared connection. Keys, jump hosts and known hosts stay the user's.
2. The app sends the script (`assets/ssh-connect.sh`) on stdin. It checks the installed core by SHA-256 (by `cksum` where there is no `sha256sum`) and answers a line that starts with this connection's nonce; what a login shell prints before that line is skipped, up to 64 KiB.
3. On `missing` the app sends the binary, which is checked, tried and put into place. Where a newer version was ever installed (`core/newest`), the script runs that one instead and asks for nothing.
4. The script becomes `zookeepr core connect` with the same stdin and stdout, and the app sends `hello`.

The app sends nothing before the answer to the step before. Installing times out 45 s after the last progress, not after its start.

**Questions.** `ssh` asks through `SSH_ASKPASS`, which is `zookeepr` itself; it reaches the window over an owner-only socket of a `zookeepr ssh-ask` child, since the app has no socket code (D14). Only a click connects without `BatchMode=yes`.

**Why a connection ended** is one value (`vm/server.rs` `End`), and it decides what follows: `Unreachable` and `Lost` are tried again with the usual backoff (0, 1, 2, 5, 10, 30 s), once they have been away for 10 min every 5 min, and at once when the user comes back to the window; a refused sign-in, an unknown or changed host key, a system without a core, a failed installation, an unusable `ssh` here and a newer core of another protocol wait for the user, because servers lock out an address that keeps failing. `ServerAliveInterval` and `ServerAliveCountMax` end a dead connection within 20 s.

**One connection per app.** `hello.app` is the id of the app instance and its environment. A new `hello` with the same id first closes that app's older connection, so input and requests from before a cut are dropped with it. Another id closes nothing: two computers can use one server. A terminal is attached in one of them at a time, by the last who asked; the other says so and takes it back only when the user wants it. What tells something goes to both, what asks for a window to the one the user looked at last.

**Lifetime.** A server has no keeper. A core started by a login over SSH (`SSH_CONNECTION`) outlives that login:

| On the server | Core and PTY holders | Run dir | `persistence` |
|---|---|---|---|
| linger is on for the user | user unit, as on a desktop | `$XDG_RUNTIME_DIR/zookeepr` | `durable` |
| no linger, or no systemd | `setsid`, in the login's session | `<state>/run` | `durable` |
| no linger, and logind ends the user's processes at logout | as above | `<state>/run` | `degraded`, warning `logout_ends_terminals` |

A login shell on a desktop keeps its present start rule. After a restart of the server nothing runs until the app connects.

**Versions.** Two computers with different versions can share a server, so an app never replaces a newer core there: the same protocol connects, a newer protocol says that zookeepr on this computer needs the update.

**Limits on a core.** What waits for the app from one connection is limited in bytes: beyond that its reader waits, and the core with it. Paths, focus requests, ids, names and notifications of a server are bound by the rules of `docs/security.md` "Servers over SSH".

### Upgrades and versioned copies (D11)

- Daemons only run from `…/zookeepr/core/<ver>-<hash8>/` (Windows `%LOCALAPPDATA%\zookeepr\core\<ver>-<hash8>\{zookeepr.exe, conpty\, ghostty-vt.dll}`, Linux `$XDG_DATA_HOME/zookeepr/core/<ver>-<hash8>/zookeepr`, WSL per D54). The launcher in `zookeepr::ipc` copies from the install dir (tmp + rename, idempotent). This sidesteps Windows exe/DLL locks and Linux `ETXTBSY` during app updates.
- Terminals outlive upgrades, so they never name a versioned dir: their `ZOOKEEPR_BIN_DIR`, first on `PATH`, is `<state>/terminal-bin` (owner-only; no install layout uses that name), and the session hooks and the injected statusline run the `zookeepr` there. That executable (with `ghostty-vt.dll` and `conpty\` on Windows) is published once, together with `serving`, by renaming a complete, uniquely named sibling dir into place, and never replaced (a running Windows exe cannot be overwritten). The core only replaces or adopts a `terminal-bin` that holds `serving` or is empty; with anything else there it refuses to start and deletes nothing. Before it serves, every core atomically replaces `<state>/terminal-bin/serving` with its own executable's path, and the `zookeepr` in that private `terminal-bin` hands over to the named one (Unix `exec`; Windows runs it and waits, ignoring Ctrl+C, and a kill-on-close job that allows breakaway ends it with the copy). When the named build is missing or cannot be run, the copy serves nothing itself: it names the path on stderr and exits 3, a JSON command also answering with the `unavailable` envelope; daemon modes and the hooks' and reporters' verbs write nothing to stdout. An installed or unpacked `zookeepr` never reads a `serving` file beside it. So the CLI, the hook, the reporter and `core restart` typed in an old terminal are the serving build's; the version GC keeps the dir the file names. The format of `serving` (one UTF-8 path) is frozen: each instance keeps the first copy.
- **Stable management envelope.** `hello`/`welcome`/`refused`, `core.status`, `core.stop` and `core.restart` use a small envelope that every protocol version accepts and that never changes shape ([Protocol](#handshake-and-versioning)). A client of any version can therefore stop or restart a mismatched core.
- Handshake outcomes in the app (exact protocol match only, no N−1 support, D11): daemon proto = N → connected; if daemon build ≠ app build, mark "core update pending". The app then calls **`core.restart {if_idle:true}`** (`restart_if_idle`), an atomic daemon-side transition: the daemon first stops admitting new work (new spawns/mutations get `busy`), then returns `busy` (and reopens admission) if any live terminal, pending recovery, pending launch or in-flight mutation exists; otherwise it acknowledges and drains. The app never decides from a `live_terminals` snapshot. On `busy`: banner **"Restart core (N terminals keep running)"**, never automatic; the user's confirmation sends `core.restart {if_idle:false}`. Daemon proto ≠ N → `mismatch` state with the same banner; the restart goes through the management envelope; nothing else works until then.
- Terminals outlive the core's restart through the PTY holder ([PTY holder](#pty-holder), user decision 2026-12-19), not through descriptor passing.

### PTY holder

User decision "PTY holder now" (2026-12-19), after Herdr's `holder.rs` and Orca's `orca-terminal-host`. Code: `ipc/holder/` (IO), `core/holder.rs` and `core/holder_proto.rs` (decisions, wire).

- **What it is.** `zookeepr core holder <key>`: a small, rarely-changing process per environment that owns every terminal's PTY master (Unix) or pseudo console and kill-on-close job (Windows), is every program's parent, reaps it, and keeps the last 1 MiB of each terminal's output (the *tail*). It never parses output and decides nothing; `core serve` keeps the VTs, the records and everything else. The core starts it from its own versioned copy, detached like a core (its own `systemd-run --user` unit `zookeepr-holder-<instance8>-<key>`, else the double fork / breakaway `CreateProcessW`), so neither the core's exit nor its unit's cleanup reaches it. Its socket is `<run>/h-<key>` and its record `<run>/h-<key>.json` holds a random token a controller presents in `hello`; the run dir is owner-only and does not survive a reboot, and neither does a holder.
- **Wire.** `[kind u8][terminal u32 LE][len u32 LE][payload]`: terminal bytes raw, control messages JSON. Core → holder: `hello{version, token, build, window}`, `spawn{name, argv, cwd, env, cols, rows}`, `input`, `resize`, `kill` (hangup now, kill after the grace), `release` (the core recorded the end), `goodbye{handover|shutdown}`, `screen`, `done`, `drain`, `credit` (it is done with this much of a terminal's output). Holder → core: `welcome{build, pid, previous, draining, terminals}` then a `tail` (and a `screen`) per terminal, `output`, `spawned`/`spawn_failed`, `exited` (after the last output), `written` (an input was written whole: the core's writer sends one input at a time, so a program that stops reading fills the core's input queue as before, D46), `bye`, `stored`. The wire only grows (new fields default), so a core reads a holder of any build.
- **One controller.** The newest `hello` with the right token claims the holder; the previous controller is cut off. Output goes to the tails always and, while a controller is connected and not leaving, from there to its socket, which one writer thread alone touches (`core/holder_lane.rs`, `serve/out.rs`): the terminals take turns of at most 4 KiB, one that had nothing to send goes before the round, answers go first. A terminal the controller is 256 KiB behind with makes its own PTY reader wait, and one the core gave no `credit` for up to its `window` gets no turn; neither holds up another terminal nor anyone holding the holder's lock. In the core, each terminal's output and end reach its session through its own delivery thread (as a PTY reader did), and its input queue keeps its writer thread.
- **Planned restart** (`core.restart`, `restart_if_idle`, SIGTERM): admission closes, the core sends `goodbye{handover}`; the holder notes where each terminal's output stands and seals the controller's output with `bye`. The core parses everything before `bye`, writes its queued input and VT replies, sends each terminal's exact screen (the VT repaint with its whole history) and `done`; the holder keeps the screens in memory (D23: never on disk) and answers `stored`. Records the holder keeps stay `running`; the core exits without hanging them up. The next core claims the holder (`previous=handover`), rebuilds each screen from its repaint, then parses the output the holder read since (live: its replies and reports are due). A handover that fails (no `bye` or `stored` within 5 s) still leaves the programs running: the next core rebuilds those screens from the tail.
- **Crash** (`kill -9`, a panic): the holder notes `previous=crash`. The next core rebuilds each screen from the tail quietly (no replies, no status, notification or mark events; title and cwd only) and nudges the size (a row less, then back) so full-screen programs repaint; the screen is inexact. In safe mode no tail is replayed (it may be what crashed the core): a blank screen and the nudge.
- **Adoption.** At its start, before it writes anything, the core takes over every holder whose record answers (a record whose socket refuses or is missing is forgotten). A holder whose connection breaks off is looked at again for up to a second, as one that is dying stops listening last. A holder that may still live and cannot be taken over (no welcome, a failed thread, an unreadable record) fails the start with an error naming it, and so does a holder still listening under the run dir the last start used (`core.json.run_dir`; `XDG_RUNTIME_DIR` differs): going ahead would mark its terminals lost and run their programs a second time. A held program that cannot be adopted (its session cannot start) likewise stops the start and stays in its holder. A held terminal's record without `pid_start` takes the held program's identity. A held terminal whose record is `running` is adopted as a live session with its pid, size and title; one whose record ended, was stopped or closed, or is missing, is killed and released. A held terminal that exited while no core ran is adopted and its exit recorded at once.
- **Versions.** A holder of the core's own build, not draining, becomes current: new terminals start there. Any other holder (another build, a second one) gets `drain`: it takes no new terminal and exits once its last one is released. A new build never ends an old holder; an upgrade's new core adopts the old holder's terminals and starts a new holder for new ones.
- **Exits.** A holder exits when it holds nothing and drains or has no controller (an idle core that exited, a core that left with nothing running), when no controller came within 30 s of its start, and after `goodbye{shutdown}` (every program hung up, killed after the grace, at most 1.5 s, then `bye`).
- **Loss.** A holder that dies takes its programs with it (Unix: the masters close; Windows: its job). Under a running core, that core marks their records `lost` first, then ends their sessions, then plans them as at a start (D41: shells first, agents `max_parallel_agents` at a time; nothing in safe mode). With no core running, the next core finds no holder for them and they are lost at reconcile. So auto-resume now applies only to real losses (a reboot, a dead holder) and to what "Quit and stop all terminals" ended.
- **`core stop` with no core** while a holder still answers starts a core, which adopts and stops the held terminals (`stopped{user}`). With no holder either it starts none: under `spawn.lock` and `core.lock` it marks what the next start would bring back `stopped{user}` itself (2026-12-24).
- **WSL keeper.** A `core keepalive` whose core went away keeps the distro up for up to 15 s while a holder of the instance answers, and connects to the next core (which then has its keeper, or refuses this one as `already`).
- **Not done.** No supervision of a crashed core by the holder (clients autostart cores); a failed handover does not keep the old core running (the programs run on either way); no descriptor passing.

### Persistence and auto-resume (D41)

Start classification from the previous `core.json` (read before anything is written):

| Class | Condition | Resume? |
|---|---|---|
| `clean` | previous run set `clean_exit=true` (planned restart/stop, SIGTERM) | `Lost` terminals yes; `Stopped` no |
| `reboot` | boot id changed: Linux `/proc/sys/kernel/random/boot_id`; Windows a stable boot identifier (`LastBootUpTime` from WMI / the registry boot id), never `GetTickCount64` arithmetic; the rolling crash window does not depend on boot-id equality | yes |
| `crash` | unclean, same boot | yes |
| `crash_loop` | ≥ 3 entries in `unclean_starts_ms` within the last 5 min | **safe mode**: nothing resumes; UI banner "crashed repeatedly — Resume all" |

The crash-loop window is a rolling list of wall-clock start times of unclean starts and does not depend on boot-id equality, so a misclassified reboot cannot hide a crash loop; a `reboot` only clears entries older than the boot.

**Write discipline.** Synchronous (temp + fsync + replace, before the call returns or the next spawn): the startup marker and crash window, terminal creation, every terminal state transition that changes resume eligibility (`Running`, `Exited`, `Stopped`, `Lost`, backoff counters, retry eligibility), session-id capture, project add/remove. Debounced 300–500 ms: titles, cwd, order, statuses with their results and what was seen, display facts; an agent's message alone up to 60 s (`status::same_turn`).

```mermaid
stateDiagram-v2
  [*] --> Pending: spawn or resume scheduled
  Pending --> Running: process started
  Pending --> Backoff: spawn failed
  Running --> Backoff: resume attempt failed early (non-zero exit or signal under 10 s, no user stop)
  Backoff --> Pending: delay 1.5, 3, 6, 12, 30, 60 s
  Backoff --> Stopped: 5 consecutive failures (resume_failed)
  Running --> Exited: program exited (any code, any time) or killed by user; a spawned agent only when not 0
  Running --> Pending: a spawned agent exited 0 (the user quit it): it comes back as a login shell in its tab
  Running --> Lost: daemon restart, crash, reboot
  Lost --> Pending: next start, not safe mode
  Lost --> Stopped: safe mode, resume disabled, worktree missing or old process still running
  Pending --> Removed: tab closed or worktree removed
  Backoff --> Removed: tab closed or worktree removed
  Stopped --> Pending: user Resume
  Exited --> Pending: user Resume
  Exited --> Removed: tab closed
  Removed --> [*]
```

Retry rules (D41): only **spawn failures** and **unsuccessful early resume exits** (non-zero exit or signal within 10 s of a resume launch, with no user stop or close) enter `Backoff`. A clean exit (code 0), an explicit close, a user stop/kill or a worktree removal ends retries at any elapsed time and cancels the pending timer. Retry eligibility and the failure count are persisted synchronously, so a daemon crash mid-backoff neither loses nor resets them.

**Program-reported resume first** (OSC 7577, User decisions 2026-12-20 "Programs resume through OSC 7577"): a lost
terminal whose program left an authenticated 7577 record (`<state>/resume/programs/<terminal>.json`) runs the
reported argv before the rules below: a shell or command tab as its login shell running it from the launch file, an
agent terminal as its program through the login-shell wrapper; in the reported cwd (gone: no 7577 resume, the rules
below apply), else the owner's cwd, else the kind's cwd chain. A 7577 record wins over `typed_agent`. A record belongs
to one run of its terminal: it resumes only while its `root` is the `pid_start` of the terminal record. A core that
cannot replace the file (a newer build wrote it) leaves it as it is and records its own run's `pid_start`, so neither
it nor a newer core later resumes the earlier run's command.

| Kind | Respawned as | cwd |
|---|---|---|
| `shell` | login shell with shell integration; a shell whose record holds a hand-typed agent (`typed_agent`, User decisions 2026-12-18, 2026-12-19) first runs that harness's table resume argv from a private launch file (`zookeepr __resume`), queued with the agents | `last_cwd` → start cwd → home |
| `agent` | harness resume argv with the session the tab showed last (`typed_agent` once its hook reported another one than the one it was started with, 2026-12-24), else the stored id, via login-shell wrapper; resume argv comes **only** from the built-in harness table (D41) | worktree path (Codex resume is cwd-scoped) |
| `command` | fresh login shell with a `colors.muted` line "Previous command … ended; not re-run" (`copy.resumed_command_note`) | `last_cwd` |

**Hand-typed agents** (D41, User decisions 2026-12-18, 2026-12-19 and 2026-12-22). A shell tab's record keeps `typed_agent {harness, session_id, path, seq}` while an agent the user typed runs in it, as the harness's own session hook reported it: where the user set the agent up ([Agent setup](#agent-setup-d47)), each environment's `core serve` keeps a `SessionStart` hook in Claude Code's `settings.json` and Codex's `hooks.json` (trusted in its `config.toml`), an extension in omp's and Pi's `extensions/` dir, a plugin in OpenCode's `plugins/` dir with its entry in `tui.jsonc`, and a file in Copilot's `hooks/` dir, in the config dirs the user's login environment names (an isolated instance only under `<h>/providers/`; a removal also covers every dir on the instance's record and the harnesses' default ones, and names each); each runs `zookeepr agent report-session <harness>` from the terminal's `ZOOKEEPR_BIN_DIR`, which sends `agent.report_session` on a reporter connection. A valid report (canonical UUID for Claude Code and Codex, a plain word or a clean absolute session file for omp and Pi, a plain word for OpenCode, a `seq` above the last) replaces the record at once (durably: `/clear` and forks follow); the prompt's return (OSC 133 A) clears it, a loss keeps it. `[resume] harness_hooks = false` removes the hooks and lets none in. On resume the shell runs `zookeepr __resume`, which claims the private launch file `{argv, cwd}` named by `ZOOKEEPR_RESUME` once and becomes the harness table's resume argv (`claude --resume <id>`, `codex resume <id>`, `omp --resume=<file>`, `pi --session <file>`); quitting the agent leaves the shell, integrated as usual. A record that no longer validates, whose session file is gone, that was relaunched and lost again within 10 s, or whose session another shell of the same start resumes, comes back as a plain shell. An agent tab's record gets a `typed_agent` in the same way once its agent shows another session than the one it was started with (`/clear`, `/resume`; 2026-12-24).

Order: all shells, then agents (and shells with a hand-typed agent) most-recently-active first, `max_parallel_agents = 2` at once; the next starts after the previous emits output or after 3 s. A missing worktree → `Stopped{worktree_missing}`. Only `Lost` terminals resume; `Exited` never auto-resume (D41). Agents spawned from the CLI while no app is attached use the last grid the app reported for that env (`core.json` `display.grid`), else 120×32 (M3.A10); other CLI terminals follow §Spawn size.

### Security

- Same OS user only (D45). Unix: socket dir 0700 + owner check, `SO_PEERCRED` uid must equal ours; reject otherwise. Windows: `%LOCALAPPDATA%\zookeepr\run\` created with an explicit owner-only DACL (do not rely on inheritance), and the socket file's own ACL is checked too; M0 tests that a second local user is denied (`research/_factcheck-stack.md`).
- Never TCP, no token. **Trust model, stated plainly in `docs/security.md`:** access to the socket is **full terminal control**: anything running as you (including every agent in every tab) can create terminals, type into any terminal, read any screen and run commands as you. Agents are **not isolated from each other**: one agent can read or drive another's terminal. The `client` role in the handshake is lifecycle accounting, not authentication. `workspace.json` contains argv/cwd/status text; scrollback stays in memory and is never written to disk (D23).
- **A server over SSH is trusted less than a distro**: what it sends is shown and decides nothing on this computer. The threat model, with the criterion of each rule, is `docs/security.md` "Servers over SSH".
- Tokens never leave the daemon process or get logged (D51). zookeepr never runs commands from a repository (D34). Resume argv never comes from repo or user strings, nor from unauthenticated terminal output; the one exception is an OSC 7577 record authenticated by the terminal's own token, from an owner of this user below the terminal's first process (`argv[0]` absolute or a bare name run without shell parsing, no control characters, ≤ 64 elements, an existing reported cwd; User decisions 2026-12-20); terminal env is never persisted. OSC 52 clipboard **writes** and reads are disabled in v1 (D44).

---

## Protocol

Crate `zookeepr-proto`; one protocol for the app, the CLI, the keepalive and the statusline reporter (D46); the `core connect` bridge is a transparent pump, not a protocol role. **This section and the [CLI command table](#command-table) are the canonical implementation contract**; research docs are background only.

### Frames

`[u32 stream LE][u8 kind][u32 len LE][payload]`, payload ≤ 16 MiB, live DATA chunks ≤ 64 KiB.

| kind | name | dir | stream | payload |
|---|---|---|---|---|
| 0 | MSG | both | 0 only | one JSON message (request, response, event) |
| 1 | DATA | both | ≠ 0 | daemon→app: paint body or live PTY bytes; app→daemon: **one logical input** (a key/mouse/focus encoding or a whole bracketed paste incl. its brackets), ≤ 1 MiB |
| 2 | CREDIT | app→daemon | ≠ 0 | `u32` live bytes consumed (paint bytes are not credited) |
| 3 | CLOSE | both | ≠ 0 | app: detach (empty); daemon: `{"reason":"exited","code":0}` \| `lost` \| `killed` \| `superseded` |
| 4 | RESIZE | app→daemon | ≠ 0 | `u32 seq, u16 cols, u16 rows`; only from the size owner |
| 5 | FOCUS | app→daemon | ≠ 0 | `u8`; daemon emits `CSI I`/`CSI O` if mode 1004 is set |
| 6 | PAINT_BEGIN | daemon→app | ≠ 0 | `{paint_seq, cols, rows, history_lines, recovery:bool}` |
| 7 | PAINT_END | daemon→app | ≠ 0 | `{paint_seq}`; input to this stream is accepted again after it |
| 8 | SIZE_APPLIED | daemon→app | ≠ 0 | `u32 seq, u16 cols, u16 rows`; ordered before any post-resize DATA |
| 9 | WHEEL | app→daemon | ≠ 0 | bytes for the program that are not the user's typing: the wheel as arrow keys |

### Handshake and versioning

```json
→ {"hello":{"proto":4,"client":"app|cli|keepalive|reporter","build":"0.4.0+1a2b3c4d","caller":{"terminal":"t_9f2c1a00","cwd":"/home/u/app"}}}
← {"welcome":{"proto":4,"build":"0.4.0+1a2b3c4d","pid":4242,"started_ms":1765612345123,
   "env":{"id":"wsl:Ubuntu","kind":"wsl","home":"/home/u","shell":"/bin/zsh","uid":1000},
   "ghostty":"1.1.0","features":[],"safe_mode":false,"live_terminals":5,"persistence":"durable","warnings":[],
   "harnesses":["claude","codex","omp"]}}
← {"refused":{"code":"proto_mismatch","have":2,"build":"0.3.1+…","live_terminals":5}}
```

- **Stable management envelope (D11).** `hello`, `welcome`, `refused` and the three management requests `core.status`, `core.stop {resume}` and `core.restart {if_idle}` have a frozen shape: they are accepted by every daemon regardless of negotiated `proto`, even after `refused`. Only fields are ever added. This is how a client of any version stops or restarts a mismatched core.
- `harnesses` (also in `core.status`) lists the harness kinds the daemon's launch lookup (D40, M3.A4) finds in its environment (Unix: the login probe's `PATH`, then the harness install folders `~/.local/bin`, `~/.bun/bin`, `~/.npm-global/bin`, nvm's versions; AC-AGENT-47); the app offers only these, plus the shell (§Tab strip). The daemon re-resolves on each `core.status`, which the app sends when the new-tab chooser opens.
- A daemon speaks exactly one `proto`. Every client sends its single `"proto": N` and requires an exact match (D11), with no range; in-terminal CLIs always match (they run the serving core's build, §Upgrades), the `zookeepr` of the user's other terminals may not — then exit 3 with hint "run `zookeepr core restart`". Only the management envelope works across a mismatch.
- Within a `proto`, changes are additive: `#[serde(default)]`, unknown fields ignored, optional behaviour behind `features`. Breaking change → bump `proto`. There is no N−1 support and no compat CI job in v1: a mismatch shows "Restart core", and only the management envelope works across it.

### Attach, repaint, resize, input (D8, D23, D46)

```mermaid
sequenceDiagram
  participant A as zookeepr-app
  participant D as core daemon
  A->>D: MSG terminal.attach id t_1 cols 130 rows 50 owner true
  D->>D: resize PTY and VT to 130x50 (owner only)
  D-->>A: MSG ok stream 7
  D-->>A: PAINT_BEGIN 7 paint_seq 1, history up to 10k lines
  D-->>A: DATA 7 paint body, then parser continuation last
  D-->>A: PAINT_END 7 paint_seq 1
  D-->>A: DATA 7 live PTY bytes (from the same byte boundary)
  A->>D: CREDIT 7 consumed live bytes
  Note over A,D: live window 1 MiB. More than 4 MiB behind: backlog dropped, recovery paint with no history
  A->>D: RESIZE 7 seq 4 cols 120 rows 50
  D-->>A: SIZE_APPLIED 7 seq 4, then post-resize DATA
  A->>D: CLOSE 7 on detach (tab left the LRU)
```

- **Repaint is a first-class ordered operation.** On `PAINT_BEGIN` the app discards the stream's mirror and creates a fresh one at the given size; everything until `PAINT_END` is the paint. Initial attach paints include history; **recovery** paints (after overflow) have none. At most one repaint is outstanding per stream; live bytes produced meanwhile are buffered daemon-side (bounded by the same 4 MiB; overflow restarts the pending paint only after it completes). Paint bytes are not credited and never count toward the live-backlog limit, so a slow viewer can always finish a paint.
- **Continuation tracking.** The daemon enables libghostty-vt's bounded continuation tracking on every terminal before the first PTY write. A paint captures the screen and the parser continuation (a split CSI/OSC/DCS or UTF-8 prefix) at the same byte boundary under the terminal lock, appends the continuation last, and live DATA resumes from exactly that boundary, so an orphaned suffix (`mHello`) can never reach the mirror. If a continuation is unavailable (over the bound), the daemon waits for the next recoverable boundary before starting the paint.
- **Input gating.** App→daemon DATA on a stream is held by the app from `PAINT_BEGIN` until `PAINT_END`, because encoder modes (DECCKM, bracketed paste, kitty keys, win32-input 9001) come from the mirror and are only authoritative after the paint.
- **Size owner.** Only the active GUI attachment (`owner:true`, the visible tab) sets a terminal's size. Hidden LRU attachments and headless terminals keep their last valid geometry; CLI reads never resize. A newer attachment from a new app connection supersedes a stale one (`CLOSE superseded`). The daemon serializes `RESIZE` with VT writes under the terminal lock and emits `SIZE_APPLIED{seq}` before any DATA parsed at the new size; the app resizes its mirror only at that marker, never on its own window resize.
- **Spawn size.** A terminal starts at the size it will show at: the app's `terminal.new` carries `cols`/`rows`, the grid its terminal area fits at the current zoom, and the daemon creates the PTY (ConPTY) and the VT at it. The attach as size owner then finds the size unchanged, so a shell or TUI never starts at a default size and gets a resize while it starts up. Without them (the CLI): the app's last grid for that env, else 80×24 (an agent: 120×32, M3.A10).
- **Logical input is all-or-nothing.** Each app→daemon DATA frame, and each `terminal.send`/`agent.send`, is one logical input admitted whole into the PTY writer queue or rejected whole (cap 1 MiB per input, 8 MiB per queue). A rejected raw input produces an `input_rejected {terminal, stream, bytes, reason:"overflow"|"too_large"|"not_running"}` event on stream 0; `send` gets `input_overflow`. A bracketed paste is therefore never cut between its start and end markers. Reply capacity on stream 0 is reserved separately from input.
- **Bridge EOF semantics.** When either end of a `core connect` bridge closes (app stdin EOF, app death, daemon socket EOF), the bridge `shutdown`s the socket in both directions, closes its inherited handles and exits; the daemon sees EOF and drops the client from the idle count. The daemon `shutdown`s client sockets it drops, which unblocks a writer stuck on a full pipe.

The app creates a fresh mirror VT per paint, registers **no** `WRITE_PTY` callback (its replies are dropped; only the daemon answers queries), attaches the visible tab and keeps an LRU of 2 attached; others are detached and cost the app nothing.

### Requests (stream 0)

`{"id":7,"m":"worktree.create","p":{…}}` → `{"id":7,"ok":{…}}` or `{"id":7,"err":{"code":"dirty_worktree","message":"…","hint":"…"}}`. CLI verbs map to methods (`zookeepr worktree create` ⇔ `worktree.create`) and to palette action ids (D29); the exceptions are listed in the [command table](#command-table). There is **no generic `exec` method**: git and helper subprocesses run only through the daemon-internal runner.

**Long operations.** `worktree.create`, `worktree.remove`, `usage.refresh` and `core.restart` return an operation id immediately on request (`{"id":7,"op":"op_3f1a"}` progress frame) and their final result later on the same request id. The operation continues if the client disconnects; its final result is kept for 10 min and can be fetched with `op.result {op}` (also emitted as an `op.done` event), so a CLI that timed out reports `timeout` with the op id in `hint` instead of encouraging a blind retry.

| Method | Params → result | Used by |
|---|---|---|
| `status` | `{}` → the CLI `status` shape (see the [command table](#command-table)): `{core, caller, app?, ops}`. A distinct request from `core.status`, **outside** the management envelope: a client of a mismatched `proto` cannot use it. `core` is the `core.status` result; `caller` comes from the handshake; `app` from the attached app's `app.view`; `ops` = long operations of the last 10 min | CLI `status`, tests |
| `core.status` | management envelope → `{running:true, build, proto, pid, env, started_ms, start_class, safe_mode, live_terminals, persistence, app_attached, warnings, paths}` | app, `core status` |
| `core.stop` | management envelope: `{resume?, for_good?, removed?}` → `{stopped, terminals, ended?}` (`for_good`: the other apps get `core.stopped`; `removed`: the same, and that zookeepr leaves this computer, sent by the hidden `core stop --removed` of the removal script; `fresh_ms`: refused with `timeout` when it comes later than that after this connection's last `core.status`; terminals `Stopped{user}`; `Lost`, so resumed at the next start, with `resume:true`, which `welcome.features` announces as `core.stop.resume`) | `core stop`, "Quit and stop all terminals" (D12) |
| `core.restart` | management envelope, `{if_idle}` → ok (draining; terminals `Lost`) \| `busy {live_terminals, pending}` | app upgrade flow (`if_idle:true`), `core restart`, restart banner (`if_idle:false`) (D11) |
| `core.settings` | `{shell, shell_integration, scrollback, resume, agents, usage}` → ok | app on connect and on change (D9, D50) |
| `skill.status` | `{}` → `{targets:[{target:"claude"\|"agents", path, state:"not_installed"\|"installed"\|"update_available"\|"modified"}]}` for the daemon's own environment; read-only | `skill install\|remove`; the Agents page with a core that has no `setup.status` (D47) |
| `skill.install` | `{target?:"claude"\|"agents"}` (omitted = both) → the `skill.status` shape after the write; installs or updates; `conflict` for a `modified` target | `skill install`; as `skill.status` (D47) |
| `skill.remove` | `{target?}` → the `skill.status` shape after the delete; removes only marker-managed files, `conflict` for a `modified` target | `skill remove`; as `skill.status` (D47) |
| `setup.status` | `{}` → `{harnesses:[{harness, name, state, action?, note?, paths, outcome?, offer?}], answered, hooks_off}`: the skill and the session hook of each harness found in the daemon's own environment as one setup; read-only. Listed in `welcome.features` as `setup.status`, for all four | Agents page, the question and the bar (D47) |
| `setup.install` | `{harnesses?:[key]}` (omitted = every incomplete one) → the `setup.status` shape afterwards, with the `outcome` of each harness it changed or tried; `harness_not_found` for one that is not here, `conflict` while a newer build's record is there | Set up, Update setup, Set up all |
| `setup.remove` | `{harness}` → the `setup.status` shape afterwards | Remove |
| `setup.answer` | `{answer:"choose"\|"not_now"}` → the `setup.status` shape; records that the user saw the offer | the question, the bar, opening the page |
| `errors.list` | `{}` → `{errors:[…]}`, the core's kept errors. A core that keeps them lists the method in `welcome.features` | the app's list |
| `errors.clear` | `{}` → `{cleared}`: empties `errors.json` and `app-errors.json` of the environment; clients get the event `errors {cleared:true}` (`{cleared:false}` after a new error) | the app's list, `zookeepr errors --clear` |
| `errors.app` | `{errors:[…]}` → ok: the Windows app's errors, stored as `app-errors.json` of a WSL distro, each text cut to 300 characters and without control characters; `bad_request` from a connection that is no app | app |
| `core.resume_all` | → ok, leaves safe mode, resumes every `Lost`/`Stopped{safe_mode}` terminal | app banner, `agent resume --all` |
| `op.result` | `{op}` → final result or `pending` | CLI after a timeout |
| `display.set` | `{fg, bg, cursor, palette, cell:[w,h], grid:[cols,rows]}` → ok | app on connect / theme / font change |
| `events.subscribe` | → `{seq, projects, worktrees, terminals, agents, usage, core}`; events follow. `projects`, `worktrees`, `terminals` and `agents` are empty (filling them waits for the browser client): the app reads them with `terminal.list`, `project.list` and `worktree.list` | app |
| `app.view` | `{visible, focused, selected_project?, visible_terminal?}` → ok; `visible` is true only on the connection of the **selected** environment while the window is shown; connection-scoped, cleared on EOF | app on every change (git refresh D36, seen D39, usage predicate D50) |
| `app.activate` | `{project?, worktree?, terminal?}` → `{shown:bool}` | second `zookeepr-app` launch, via the native core (D9) |
| `app.ask` | `{op:{do, …}, timeout_s?}` → what the app answers; `do` is `env_list`, `env_add {address, name?}`, `env_edit {env, name?, icon?, color?, address?}`, `env_remove {env, uninstall, force}`, `env_connect {env}`, `env_disconnect {env, force}`, `env_show {env, shown, force}`, `env_move {env, order}`, `program {name}`, `program_list`, `program_add {name, command, icon?, color?}`, `program_edit {name, new_name?, command?, icon?, color?}`, `program_remove {name}` (these four with the feature `app.programs`) or `update_check`. The core sends the event `app.asked` to the newest subscribed app with `app.asked` in `hello.features`, to the next one after `not_available`, and waits 8 s or `timeout_s` (at most 600); `not_available` without an app | CLI `env …`, `program …`, `terminal new --program` |
| `app.answer` | `{ask, ok\|err}` → ok: the answer to `app.asked`, only from the app connection that was asked | app |
| `fs.complete` | `{prefix}` → `[path]`: the folders matching the text as typed; `~`, `~/…`, a relative path and an empty prefix start at the environment's home, and the answers keep the typed spelling (`~/src` → `~/src/app`); UNC prefixes are refused | palette add-project prompt |
| `project.add` / `project.list` / `project.remove` / `project.rename` / `project.update` | see CLI; `rename` accepts optional name, icon and color; `update` = order | CLI, app |
| `project.undo_remove` | `{id}` → `{}`: what `project.remove` or `worktree.hide` took off the list, back in its place with its tabs opened again (AC-PROJ-42); feature of the same name | app |
| `project.clone_plan` | `{address, path}` → `{address, name, path, exists?}`: where a clone would go for the folder `path` the user chose: in it, or it when it is not there; `exists`: a checkout of that repository is there. Nothing is cloned. A core that takes the three `project.clone*` lists `project.clone` in `welcome.features` | app Add project step |
| `project.clone` | `{address, path, into?, focus?}`: exactly to `path`, or with `into` under its own name in it → `op`, then the `project.add` answer with `cloned` (false: the checkout was there); an `err` with `detail: "folder"` is the folder's fault, not the address's. The same clone asked for again waits for the one that runs | app, `project clone` |
| `project.clone_cancel` | `{op}` → `{cancelled}`; the clone's end is an `err` with `detail: "cancelled"` | app Cancel, `project clone-cancel` |
| `worktree.list` / `worktree.current` / `worktree.create` / `worktree.rename` / `worktree.move` / `worktree.remove` / `worktree.update` | see CLI; `update` = order (`worktree move --order`, app) | CLI, app |
| `worktree.branches` | `{project}` → `{base, branches:[{name, remote, worktree?, upstream?, ahead, behind, committed_ms?}]}`: local then `origin` branches, newest first; `base` is the default base a new branch starts at (no fetch) | app new-worktree step (D33a) |
| `group.create` / `group.rename` / `group.remove` | see CLI; `create` and `rename` accept icon and color; `rename` accepts optional name | CLI, app |
| `git.refresh` | `{project?, worktree?}` → ok (status events follow) | app focus / triggers (D36) |
| `terminal.new` / `terminal.list` / `terminal.send` / `terminal.read` / `terminal.close` | see CLI; a list alone carries `foreground`, `jobs` (what a shell runs in its background; feature `terminal.jobs`) and `resumable`; the record of a command's tab names its `program` | CLI, app |
| `terminal.detached` | `{}` → `{programs}`: what outlives its terminal and ends with the PTY holders (feature `terminal.jobs`) | app |
| `terminal.attach` | `{id, cols, rows, owner}` → `{stream}` | app |
| `terminal.update` | `{id, title?, order?, seen?}` → `{}` | app (rename, reorder, seen), `terminal rename`, `terminal move` |
| `agent.mark_unread` | `{id}` → ok; the agent's seen result is unseen again until its tab is left and entered (D39); `conflict` without a finished turn. A core that takes it lists it in `welcome.features` | app |
| `agent.versions` | `{harnesses?}` → `{harnesses:[{harness, name, installed?, latest?, checked_ms?, state:"current"\|"newer"\|"unknown", updatable, manual?:{reason, command?}, updating?, running?:[{terminal, title, busy?, returns?, empty?, in_shell?}], warning?}], check}`: the installed harnesses; asks a publisher whose answer is a day old first. A core that takes it lists `agent.update` in `welcome.features` | Agents page, `agent update --check` |
| `agent.update` | `{harnesses}` or `{all:true}` → `op`, then `{results:[{harness, name, outcome:"updated"\|"current"\|"manual"\|"refused"\|"failed", from?, to?, manual?, running?, error?, log?}]}`; one harness after the other ([Agent versions and updates](#agent-versions-and-updates)) | Agents page, `agent update` |
| `agent.session_update` | `{op, harnesses:[{harness, round}]}` → `{}`: the user's word. `start` ends the open sessions of each, once idle, updates it and resumes them; `update` and `resume` answer the question of that `round` about lost sessions, `cancel` ends its wait, `read` drops its failure. A round that is over or further on is left as it is. The state comes with `core` `updates`. A core that takes it lists the method in `welcome.features` | the question, Agents page |
| `terminal.resume` | `{id}` of an agent → record (`conflict` if running, `not_an_agent` for a shell or command) | app Resume button, `agent resume <id>` |
| `terminal.kill` | `{id, signal}` → ok (record → Exited, tab stays) | app |
| `agent.spawn` / `agent.list` / `agent.send` / `agent.output` / `agent.wait` | see CLI | CLI, app |
| `notify` | `{title?, body}` → `{shown}`; routed to every attached app as a `notify` event tagged with the caller's terminal; `shown:false` (dropped) with no app | CLI |
| `changes.send_notes` / `changes.explain` | `{worktree, terminal, when:"now"\|"idle"}` → `{notes:[ids]}` / `{}` (`explain` also `against`): the user's draft notes as one message, or the request to leave notes, typed into the agent; `idle` waits for the end of its turn, at most 600 s. Notes become `sent` once delivered. `prompt_unencodable` (several lines into a terminal without bracketed paste), `target_blocked`, `not_an_agent`, `not_running`, `timeout` | app |
| `usage.show` / `usage.refresh` | `show` = cached readings; `refresh` = long operation, throttled | app (↻, palette), no CLI verb |
| `usage.claude_statusline` | `{terminal, config_dir?, five_hour?, seven_day?}` → ok | reporter (D48) |

Requests that create entities accept `focus:bool`; on success with `focus:true` the daemon routes a `focus_requested` event to the current app: the attached one whose window had the focus last, else the newest.

### Events (stream 0, no `id`, monotonically increasing `seq`)

List replies (`terminal.list`, `agent.list`, `project.list`, `worktree.list`, `usage.show`) keep their place in this order (AC-PROTO-47): a client that applies replies and events as they arrive never ends at an older row. A list is built without the registry lock and built again while events touch it, at most three times; the last build is followed by the events it missed, under new `seq`s. The replies whose record a client upserts (`terminal.new`, `agent.spawn`, `project.add`, `worktree.create`, `worktree.hide`) keep it the same way: the record is read again when the reply is queued, a record gone meanwhile is followed by its `remove`, and a created worktree's `op.done` follows its reply with the same record.

| `ev` | Data | Notes |
|---|---|---|
| `upsert` | `{kind:"project"\|"worktree"\|"terminal", value}` | full record; title/cwd/state coalesced ≤ 4 Hz per terminal; never implies focus |
| `remove` | `{kind, id}` | |
| `status` | `{terminal, status}` | OSC 7501 root record + display state + generations (D38, D39) |
| `activity` | `{terminal}` | unseen output, ≤ 1 Hz |
| `notify` | `{terminal?, title?, body}` | OSC 9/777, `zookeepr notify` |
| `attention` | `{terminal, reason:"blocked"\|"error"\|"done"}` | an agent entered blocked, or has a new result (`completion_gen` advanced), while its terminal is not watched (visible in a focused window per `app.view`); at most one per terminal per 5 s; sent to every app connection, dropped when none is attached (M3.A11). The app's OS notifications follow it (D30) |
| `focus_requested` | `{env, project?, worktree?, terminal?}` | sent only to the current app connection; dropped (result `shown:false`) when no app is attached, never queued for later |
| `app.activate` | `{project?, worktree?, terminal?}` | native core → attached app: raise and focus the window |
| `core.stopped` | `{removed?}` | another app ended everything here on purpose (`core.stop {for_good}`): sent to the apps that did not ask, before the connection ends; they connect again only when the user says so. `removed`: zookeepr was taken off this computer |
| `taken_off` | `{id, what:"project"\|"worktree"\|"group", name, tabs, by?}` | a command, and no app, took it off the list; sent to every app before the records go; `project.undo_remove {id}` puts it back |
| `app.asked` | `{ask, by?, op}` | a terminal asks the app (`app.ask`); to one app connection. The app refuses it by the link when the core is on a server |
| `input_rejected` | `{terminal, stream, bytes, reason}` | raw input refused whole (D46) |
| `op.done` | `{op, ok\|err}` | final result of a long operation |
| `usage.changed` | `{env, readings}` | only on change (1 % rounding) |
| `notes` | `{worktree}`: its notes changed; read them with `changes.notes` | to apps |
| `core` | `{safe_mode, resuming:[ids], persistence, warnings, updates?:[{harness, name, round, phase:"checking"\|"asking"\|"waiting"\|"updating"\|"failed", from?, to?, sessions?, waiting_for?:[{terminal, title, busy?, returns?, empty?, in_shell?}], error?}], clones?:[{op, name, address, path, step:"connecting"\|"receiving"\|"unpacking"\|"writing", percent?, error?}]}`; `updates`: the harnesses updated together with their sessions; `clones`: those a window asked for | banners; `Update agents before they resume?`; Agents page |

### Errors and backpressure

- Error: `{code, message, hint?}`; codes are stable snake_case strings (list in [CLI › Errors](#error-codes)). The CLI wraps them as `{"ok":false,"error":{…}}` (D43).
- PTY reader → daemon VT is never blocked by clients. Per-attach live credit window 1 MiB; > 4 MiB behind → backlog dropped + recovery paint (D23, D46). Stream-0 outbound queue > 8 MiB → daemon shuts down and closes that client; the app reconnects and resubscribes (snapshot). Input is admitted per logical input (above); nothing accepted is dropped silently.

---

## Terminal subsystem

### libghostty-vt binding and build (D16)

| Target | Artifact | Build |
|---|---|---|
| Linux app (`x86_64-unknown-linux-gnu`) | `libghostty-vt.a` | `zig build -Demit-lib-vt -Doptimize=ReleaseFast -Dtarget=x86_64-linux-gnu -Dcpu=baseline --system <deps>` from the sha-pinned 1.1.0 source + deps tarballs in `third_party/` |
| Linux/WSL `zookeepr` (`x86_64-unknown-linux-musl`) | `libghostty-vt.a` (musl) | same with `-Dtarget=x86_64-linux-musl`; fully static binary (herdr-core ships this shape with Zig 0.16). `ring` (rustls provider) C code compiled with `CC_x86_64_unknown_linux_musl="zig cc -target x86_64-linux-musl"` |
| Windows (`x86_64-pc-windows-msvc`), **chosen (S2, D16)** | official `ghostty-vt-1.1.0-x86_64-windows-gnu.zip`: link the **import lib** with `+crt-static`, ship `ghostty-vt.dll` beside both exes and in the versioned core dir | no Zig on Windows. MSVC `link.exe` cannot link the GNU static lib (lib.ghostty.org/vt/installing.html). The DLL imports only OS DLLs (UCRT API sets), so no VC++ redistributable. `build.rs` copies the DLL into `OUT_DIR` and `target/<profile>/` and relies on cargo's `PATH` for test binaries |

- `build.rs` never downloads; missing `third_party/` → "run `just fetch`". Zig version in the CI cache key. `-Dcpu=baseline` always (potatoes; SIMD dispatches at runtime). `rerun-if-env-changed=ZIG`.
- OSC 7501 is confirmed in the pinned version: the 1.1.0 header defines `GHOSTTY_TERMINAL_OPT_PROGRAM_STATUS` (47) and documents the `OSC 7501;?` probe reply through `WRITE_PTY`. 1.1.0 also tracks DEC mode 9001 itself and exports parser continuations. M0 verified the integration (S1: callback fires and the probe reply reaches the PTY; S4: both directions through bundled ConPTY), not just the API's presence.

### `zookeepr-vt` usage

| Use | Daemon (authoritative) | App (mirror) |
|---|---|---|
| Options | scrollback 10,000 lines / 8 MiB, kitty image storage for stamps only (DECISIONS "Pictures in the terminals"), mode 2027 default on, `#000` bg, **continuation tracking on** (bounded) before the first write | same scrollback cap (paint never exceeds it) |
| `WRITE_PTY` | registered: DA1/DA2, DSR, XTVERSION `zookeepr <ver>`, OSC 10/11 (from display facts), CSI 14/16/18 t, mode 2048, `OSC 7501;?` | **not registered** (replies dropped) |
| Callbacks | TITLE, PWD (OSC 7, 9;9, 1337 CurrentDir), SEMANTIC_PROMPT (133 + exit code), PROGRAM_STATUS, DESKTOP_NOTIFICATION (9/777), RESET, bounded unknown-OSC callback for OSC 7577 (Program Resume Protocol, every terminal; User decisions 2026-12-20); CLIPBOARD_WRITE and CLIPBOARD_READ **denied** (OSC 52 off in v1, D44) | none needed |
| Output | paint (`paint_with_reflow` port) + continuation appended last, plain formatter for `terminal.read` | RenderState rows/cells, selection, key/mouse/focus/paste encoders |
| Mode 9001 (win32-input) | tracked by ghostty | read from the mirror's ghostty mode state; because `ghostty_key_encoder_set_from_terminal` resets the win32-input option, the app re-applies it explicitly after every `set_from_terminal`; no separate mode scanner or second 7501 parser |

### PTY layer (D20)

- **Linux/WSL** (`pty/unix.rs`, ~300 lines): `rustix::pty::openpt(RDWR|NOCTTY|CLOEXEC)`, `grantpt`, `unlockpt`, `ptsname`; slave opened `O_RDWR|O_NOCTTY|O_CLOEXEC`; `IUTF8`; `TIOCSWINSZ`; spawn via `Command::pre_exec(setsid; ioctl(0, TIOCSCTTY))`. Descriptor model: **one nonblocking master** (flags are shared by `dup`s, so both sides are nonblocking by design) plus a per-terminal cancel `eventfd`/pipe. The reader blocks in `poll([master POLLIN, cancel])`, then reads until `EAGAIN`; the writer blocks in `poll([master POLLOUT, cancel])` when the kernel buffer is full. Idle terminals cost zero wakeups; `EAGAIN` is never treated as failure. **Reaping is independent of EOF**: the waiter thread `waitpid`s the direct child; on its exit the reader drains for up to 200 ms (bounded final output), then the terminal is closed and the exit event sent, even if a background descendant still holds the slave open (that descendant gets `SIGHUP` via `killpg`). Kill = `killpg(SIGHUP)` + foreground group, `SIGKILL` after 500 ms. Foreground/cwd on demand via `tcgetpgrp` + `/proc/<pgid>/{comm,cwd}`; never polled.
- **Windows** (`pty/conpty.rs`, ~350 lines): load `CreatePseudoConsole`/`ResizePseudoConsole`/`ClosePseudoConsole` from the bundled `conpty\conpty.dll` by **full path** (`LoadLibraryExW`), `OpenConsole.exe` at `conpty\x64\`; fallback kernel32 → `welcome.warnings += "conpty_inbox"` (status degraded). `dwFlags = 0` (no `INHERIT_CURSOR` hang). Child: `EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | CREATE_SUSPENDED`, `STARTF_USESTDHANDLES` with invalid handles, assign to the terminal's job, resume. `PATH`+`PATHEXT` resolution, agents per [Harness table](#harness-table) (real `.exe` or node entry before any shim); `.cmd`/`.bat` via `cmd.exe /d /s /c` using std's BatBadBut-safe escaping. Close order: waiter calls `ClosePseudoConsole` while the reader keeps draining. Ctrl+C = byte `0x03`; hard kill = `TerminateJobObject`. All non-PTY helpers (`git.exe`, `wsl.exe`) use `CREATE_NO_WINDOW`.
- **Bundled ConPTY**: `Microsoft.Windows.Console.ConPTY` **1.25.261221001** nupkg (OSC 7/133/7501/9 and the DA1/DSR/CPR/`OSC 7501;?` replies pass both ways); sha256-pinned in `just fetch`. Inbox ConPTY fails the round trip (conhost answers DA1/DSR/CPR itself and drops the `OSC 7501;?` reply), hence "status degraded". `conpty.dll` silently falls back to inbox conhost without `x64\OpenConsole.exe`, so check that file exists before loading. OpenConsole sends DA1 at start, so `WRITE_PTY` is wired before the first read.

### Shell integration (D21)

Scripts are embedded in `zookeepr` and written to the versioned core dir (`…/core/<ver>-<hash8>/shell/`). Never edits user rc files; existing hooks preserved (prepend, never overwrite `PROMPT_COMMAND`).

| Shell | Injection | Emits |
|---|---|---|
| bash ≥ 4.4 | `bash --rcfile <dir>/zookeepr.bash -i`; for login, the script first sources `/etc/profile` and the first of `~/.bash_profile`/`~/.bash_login`/`~/.profile` | OSC 7, 133 A/B/C/D |
| zsh | `ZDOTDIR=<dir>/zsh`, user's saved in `ZOOKEEPR_USER_ZDOTDIR`; our `.zshenv` restores it and adds `precmd`/`preexec` via `add-zsh-hook` | 7, 133 |
| fish ≥ 3.1 | prepend `<dir>/fish` to `XDG_DATA_DIRS`; `vendor_conf.d/zookeepr.fish` | 7, 133 |
| pwsh / Windows PowerShell | `-NoLogo -NoExit -EncodedCommand <b64>` wrapping `prompt` after profiles load; UTF-8 console (works under Restricted policy) | 7, 133 |
| cmd | `PROMPT=$e]133;A$e\$e]9;9;$P$e\$P$G$e]133;B$e\` | OSC 9;9 cwd, OSC 133 A and B |

One global switch (`shell_integration.enabled`) turns it off; there is no per-environment opt-out. `ZOOKEEPR_BIN_DIR` is re-prepended to `PATH` after rc files (some `/etc/profile`s reset PATH).

### Terminal environment (D22, D24)

Set: `TERM=xterm-256color`, `COLORTERM=truecolor`, `TERM_PROGRAM=zookeepr`, `TERM_PROGRAM_VERSION`, `ZOOKEEPR_TERMINAL_ID`, `ZOOKEEPR_ENV` (`native` \| `wsl:<distro>`), `ZOOKEEPR_SOCKET`, `ZOOKEEPR_BIN_DIR` (prepended to PATH), and unless the user set them `PI_FORCE_IMAGE_PROTOCOL=kitty`, `PI_KITTY_PLACEHOLDERS=1`, `PI_IMAGE_PROTOCOL=kitty` (DECISIONS "Pictures in the terminals"), `PI_NO_DESKTOP_NOTIFY=1` (omp would notify beside us); no worktree path variables (`zookeepr worktree current` answers that, D22). Stripped: `TERM_PROGRAM*`, `TMUX*`, `WT_SESSION`, `WT_PROFILE_ID`, `VTE_VERSION`, `KITTY_*`, `GHOSTTY_*`, `OSC7577_TOKEN` (every terminal's first process gets a fresh token of its own, User decisions 2026-12-20). Default shell: Windows pwsh 7 if found, else Windows PowerShell; Unix login shell from passwd. Non-terminal vars: `ZOOKEEPR_HOME` (isolation, D52), `ZOOKEEPR_LOG` (filter), `ZOOKEEPR_ALLOW_ELEVATED`; `ZOOKEEPR_RESOLVING_ENVIRONMENT=1` is set only in the login-shell probe's environment, for rc files.

### Rendering pipeline (app)

1. Env reader thread receives DATA for stream s → locks that mirror VT (≤ one 64 KiB chunk) → `vt_write` → `dirty.swap(true)`; on false→true it wakes GPUI once (coalesced).
2. UI thread, at most once per vsync and only for the visible tab: `render_state.update` under the lock, release, iterate rows; rebuild `RowOp`s only for rows whose `ROW_DATA_DIRTY` is set or whose id changed (cache keyed by `ROW_DATA_ID`); render hold (mode 2026) capped at 1 s.
3. `grid_paint.rs` (Herdr port): background runs → text runs (shaped per style run, cell-positioned) → sprites (box drawing U+2500–259F, braille U+2800–28FF, powerline U+E0B0–E0BF, legacy computing subset; port of Herdr `sprites.rs`) → Nerd Font PUA icons from the bundled symbols font by glyph id, fitted to 1–2 cells → decorations → cursor (no blink) → IME preedit → 3 px scroll thumb only when scrolled. Edges snapped to device pixels.
4. Cell metrics come from the bundled font bytes via `ttf-parser`, as Ghostty computes them (`src/font/Metrics.zig`, also ported by Herdr): ascent, descent and line gap from hhea, or OS/2 typo metrics when `USE_TYPO_METRICS` is set; cell height = round(ascent − descent + line gap), cell width = round(advance), baseline = cell height − round(half line gap − descent − (cell height − face height) / 2). `[terminal] line_height` (default 1.0, clamped 0.8–2.0) multiplies the rounded cell height (rounded again; the extra pixels split above and below the face, the odd one on the side that best centres it, as Ghostty's `adjust-cell-height`). Bundled JetBrains Mono (1000 units/em, ascender 1020, descender −300, line gap 0, advance 600) at the default 13 px: face 17.16 px, **cell 8 × 17 px**, baseline 13 px below the cell top. Metrics are recomputed for each font size, terminal zoom step and scale factor (from the em size in device pixels, size × zoom × scale), and on a config reload. On a US layout GPUI reports `Ctrl+Shift+<digit>` as `Ctrl+<shifted symbol>` (`Ctrl+!`); the keymap maps the US digit row back, so the quick-launch chords work there, and other layouts rebind them under `[keys]`. Grayscale AA (subpixel fringes on OLED subpixel layouts). Invalidate all rows on font/scale/palette change. Tabs outside the visible + LRU 2 set are detached (no mirror) and cost the app nothing; LRU tabs keep parsing but are never painted.

### Performance defaults (D23)

Scrollback 10,000 lines / 8 MiB per terminal in the daemon; pictures within the limits of DECISIONS "Pictures in the terminals"; no cursor blink; no ligatures (fixed, not configurable); 64 KiB read buffer; 1 MiB credit window; repaint past 4 MiB; 128 KiB thread stacks; 60 fps cap (fixed).

---

## UI

### Layout

Layout C · Rail (D26): see [`mockups/layout-c3.html`](mockups/layout-c3.html). A persistent 44 px environment rail contains environment icon buttons and attention badges, with stopped environments dimmed; search, settings and usage icons sit at the bottom. Beside it, a collapsible, resizable panel (default 220 px, min 180, max 400; dragged at its right edge; width persisted in `ui.json`) holds search, Attention, PROJECTS and AGENTS. The work column has boxed tabs (option 02) over one terminal, or the settings page in its place (AC-CONFIG-07); on Windows the tab strip doubles as titlebar. No splits. At its right edge the sidebar "Files and changes" opens over the full height below the strip (below). Panel width and visibility are persisted; the rail remains when the panel collapses.

### Files and changes (DECISIONS 2026-12-27)

The button at the right end of the strip (`+13 −6`, `Ctrl+Shift+G`) opens a sidebar right of the terminal, 320 px (300–640, dragged at its left edge; width, side and open folders in `ui.json`). In a window without room for the panel, 304 px of terminal and it, it is gone until there is. Its sides are **Files** (a tree read folder by folder, `Find a file`) and **Changes** (not committed: Staged and Not staged; or against a branch). What is read, a file or all changes in one scroll, stands in one tab, last in the strip, that is no terminal: the core never hears of it, and while it is in front no terminal counts as seen or gets a key.

`vm/files/` decides everything without gpui: what to ask (`ask.rs`), when again (`pace.rs`), the tree, the list, a diff's rows (`doc.rs`), the scroll with its headers, selection and steps (`view.rs`), colours (`code.rs`: `syntect` on a background thread, per file, up to 20,000 lines) and changed words (`words.rs`: `similar`). `ui/files/hub.rs` holds it for the current worktree and carries questions to its core (`files.*`, `changes.*`); one question of a kind is on its way at a time, and an answer to a replaced one is dropped. `ui/files/code.rs` paints the lines in sight; the place is kept by the line at the top, so what changes above does not move it. Small comparisons are asked for whole, so that moved lines are found among all files; from 100 files or 5,000 lines on, eight files near the view at a time.

Comments are the core's notes (`changes.*_note`), read again when it says they changed. `vm/files/comments.rs` says where each stands: under its line only while the line reads as the note's code, else at the top of its file with the reason. In a diff a comment and the open box are rows of their own height, measured by the painter (`view/remarks.rs`, `ui/files/page/talk.rs`); `state/talk.rs` holds what is written, sent and not yet saved, which lives as long as the window. The keys for comments are the page's own, none is global. `Send` and `Ask an agent to explain` are a choice in the palette (`root/comment_actions.rs`).

### Panel and rail (D26, D30b, D31)

The search row on top opens the search over all environments (D30b); the project filter, a line under the Projects header opened from its glyph or with `Ctrl+Shift+S`, filters projects, groups and worktrees by name, alias or branch. With the panel hidden the rail has the search on top. Attention shows blocked and done-unseen agents, with click or Enter jumping to the target. PROJECTS is a keyboard-navigable virtualized tree: projects contain optional manual folders, one level deep, and worktrees. Rows show alias or name, status glyph, branch, dirty and ahead/behind information. Project and worktree order is user-controlled and persisted. AGENTS lists terminal agents across environments in stable order, including cached stopped-environment data, with urgency in Attention. The panel's right edge is a drag handle: width is clamped to 180–400 px, defaults to 220 px, is written to `ui.json` (`panel.width`) on drag end and restored at start; double-click on the handle resets it to 220. The panel sections are split the same way (user, 2026-12-14): the space between Attention and Projects and the hairline between Projects and Agents are drag handles (hit area the gap's centre line or the hairline ± 4 px, row-resize cursor, nothing drawn, not focus stops). Dragging sets that section's height cap, stored in `ui.json` (`panel.attention_height`, `panel.agents_height`, logical px, `null` = default) on drag end and restored at start; a section stays content-sized up to its cap. Defaults: Attention shows at most 2 rows plus a `+N` entry, Agents at most 40 % of the panel height. A section is never dragged below its header plus one row, and Projects never below its header plus 3 rows; when the window shrinks, Agents gives way first, then Attention, and the stored caps are kept for when there is room again. Double-click on a splitter, or the palette action "Reset panel sections", restores the defaults. A splitter exists only between two visible sections (Attention hidden when empty, Agents folded). The rail's selected-environment usage icons open detail popovers. The rail's settings button and the palette action "Manage agents" open the **Agents page** (D47): per environment one row for each harness found there, with the one status and the one action of its setup ([Agent setup](#agent-setup-d47)), and `Set up all`. A stopped WSL environment has only the line that offers to start it; the page never boots a distro. Before the first answer the app asks `Set up your agents?`; what appears later is offered in a bar above the terminal. At short heights preserve accessible search and project navigation, and scroll the panel rather than hiding controls.

### Edit modal (D31; design notes R6)

`Edit…` on a project, group, worktree or tab opens a small Edit modal, not an inline editor. Focus starts in the name field; Enter saves, Esc cancels, and validation errors appear beneath the field. It has separate labelled icon and colour rows. Icons include 48 curated Symbols Nerd Font glyphs (30 animals, then 18 general) and custom choices: any glyph via full-set name search or a pasted codepoint, or a PNG/SVG image displayed untinted at 16 px. Colours include eight muted swatches, none and a custom colour chosen with a compact picker (saturation/value square plus hue strip) linked to a hex field. The curated icons lead with animals (each project is an animal in your zoo). Colour tints only a glyph icon, never an image, text, status glyph or row background. Worktrees have a name field only. New groups use the same modal pattern.

Embed a compressed glyph-name-to-codepoint table generated from the exact bundled Symbols Nerd Font release; decompress it lazily when full-set search is first opened and reuse it for that session. Budget approximately 100–300 KiB compressed in the app binary, an estimate to measure against the selected font metadata in M2; the font itself is already bundled. No network lookup is needed.

### Logo (D28a)

Logo (D28a, chosen): **"On the terminal"** (`mockups/logo/zookeepr-mark.svg` with the hand-drawn `zookeepr-mark-16.svg`) is the app icon, Start-menu/`.desktop` icon, installer and README mark. **"Huddle"** (`zookeepr-tray.svg` with `zookeepr-tray-16.svg`) is the tray icon and the toast app icon. Windows toast route: a registry AUMID `IconUri` set to Huddle is tried first (verified in M3); otherwise Huddle goes in as `appLogoOverride` (`icons\zookeepr-toast.png`), and the header keeps the shortcut icon. Linux uses Huddle as `app_icon`. Both are monochrome. The tray icon has a white variant for dark taskbars and a black one for light. Ship Windows ICO (16–256) and PNG assets and Linux hicolor sizes. The 16 px sizes use the hand-drawn pixel versions, never downscales.

### Tab strip

32 px, boxed option 02; on Windows also the custom titlebar: 46×32 caption buttons with GPUI window-control areas (Snap Layouts), drag in gaps (port of Herdr `titlebar.rs`); Linux requests SSD, CSD fallback draws buttons. Tab = harness icon (14 px Symbols NF span) · title (user rename > sanitized OSC title without spinner glyphs, ≤ 40 chars > harness/shell name) · status glyph · `✕` on hover/active. Hovering a tab shows its whole title (≤ 200 chars, same cleaning) over `project › worktree`. Width 88–200 px; overflow scrolls horizontally, keeping the active tab in view (the search reaches the rest). `+` (`Ctrl+Shift+T`) opens the new-tab chooser in the palette: Shell, Claude Code, Codex, omp, Pi, OpenCode, Copilot, in that order, each with its quick-launch chord right-aligned; programs the environment's daemon does not report in `harnesses` (not on PATH) are not listed at all (user, 2026-12-14); the last-used kind is preselected, else Shell. **Quick launch** (user, 2026-12-14): `tab.new_shell`, `tab.new_claude`, `tab.new_codex`, `tab.new_omp` and `tab.new_pi` (`Ctrl+Shift+1` … `Ctrl+Shift+5`, also palette actions "New shell tab", "New Claude Code tab" …) open that program in a new tab of the current worktree at once, focused, with no palette step; the chord is fixed per program, so hiding one never moves the others, and a chord for a hidden program opens the chooser instead. A new worktree opens with one shell tab; agents start from here. Reorder by drag or `tab.move_left/right`; order lives in the daemon. Close (`✕`, middle-click, `Ctrl+Shift+W`) kills the terminal; confirmation only for an agent in working/blocked or a shell with a foreground child (D12). Exit 0 closes the tab; non-zero keeps `[exited N] · Enter restart · Ctrl+Shift+W close`.

### Palette and action registry (D29)

`Ctrl+Shift+P`, 560 px, top-centred, with a black modal scrim: actions (with key hints), jump (`env › project › worktree › tab`, agents, attention items), prompts (new worktree source and name, add project with path completion via `fs.complete`, rename tab, start stopped distro), usage details, reorder project/worktree, `Open settings`, `Open config file`, `Reload config`, `Open logs folder`, `Quit and stop all terminals`. Registry: `struct ActionDef { id: &'static str, title, keys: &'static [&'static str], ctx: Global|Terminal|List|Palette }`; ids equal CLI method names where a CLI verb exists (`worktree.create`, `agent.wait`, `usage.refresh`); keys rebindable or `"none"` in `[keys]`. Dispatch: palette → global → focused list → terminal; one root `on_key_down` matcher (avoid GPUI keymap pitfalls, Herdr G11).

**The small menu** (user, 2026-12-29; AC-MENU-01 to 06): where one only picks, `ui/menu.rs` opens at the pointer, at the row of the keyboard or under a button, as wide as its rows and without a scrim. A view says what a menu belongs to (`menu::from`, `menu::under`) in the event that asks for it; the root (`ui/root/menus.rs`) opens it, and the thing draws itself as held and tells where it stands. Its list is that of the select boxes (`ui/pick_list.rs`, `vm/pick_list.rs`).

**Search (D30b):** one palette mode over all environments the rail shows. Nothing typed: the open tabs by recency. A query matches tabs by title, harness, worktree or agent status message, projects by name or alias, and worktrees by name, alias or branch; rows it names come before tabs found only by place or message, and tabs before projects and worktrees. `Ctrl+Shift+O` opens it; `Ctrl+Shift+S` opens the project filter. The palette and new-worktree flow expose new, local and remote branch sources and reuse existing checkouts.

### Keybindings

This table is the canonical keymap. Only `Ctrl+Shift+<key>`, `Ctrl+Tab`/`Ctrl+Shift+Tab`, the zoom chords (`Ctrl+=`/`Ctrl++`, `Ctrl+-`, `Ctrl+0`) `Ctrl+V` (paste) and `F11` (full screen) are global (D29 exceptions); never other bare `Ctrl+<key>`, `Alt+<letter>`, `Esc`, `Shift+Tab`, other F-keys or `Ctrl+Shift+-` (= `Ctrl+_` undo). Every chord is rebindable or disabled (`"none"`) under `[keys]` (D29).

**Known harness collisions.** Pi on native Linux uses `Ctrl+Shift+P` and `Ctrl+Shift+O`, which are zookeepr's palette and search shortcuts. Rebind the affected action under `[keys]`; that is the only fix. Claude's `Shift+Tab` and `Ctrl+_` undo, readline digit arguments and Codex/omp defaults are checked in M1/M3 manual tests. With legacy key encoding, `Ctrl+Shift+2` on US layouts is `Ctrl+@` (NUL, an Emacs set-mark key); quick launch takes it, so users who need it rebind `tab.new_claude`.

**Keyboard layouts.** GPUI reports the character a key types, drops Shift from a symbol and carries no physical key. The keymap matches each chord as follows; `[keys]` values follow the same rule, and labels keep the US names:
- **Letters by character.** `Ctrl+Shift+Z` is the key labelled Z, also on German QWERTZ, where it sits at the US `Y`.
- **Zoom by character.** `Ctrl++` is any key that types `+`: the German `+` key, the keypad `+` or US `Shift+=`. `Ctrl+=` is any key that types `=`, which is `Ctrl+Shift+0` on German. `Ctrl+-` and `Ctrl+0` work the same way, including the keypad `-`.
- **`Ctrl+Shift+` a digit or punctuation key by position.** The chord names the key at that place on a US keyboard, whatever the layout prints on it. Quick launch is therefore the digit row everywhere: `Ctrl+Shift+1…5` on German, and on French AZERTY, where the digits are the row's shifted characters, the same keys (`&é"'(`). `Ctrl+Shift+[`/`]` are the two keys right of P, which is `Ctrl+Shift+Ü`/`Ctrl+Shift++` on German.
- **How positions are found.** The app asks the platform's keyboard mapper how each positional chord arrives on the active layout, and asks again on every layout switch (vendored GPUI patches, `PATCHES.md`). When a positional chord arrives as another bound chord, the positional binding wins and a warning is logged. For example, a `Ctrl+Shift+0` binding takes German `Ctrl+=` from zoom in, which keeps `Ctrl++`.
- **AltGr and dead keys.** AltGr characters are text, never chords: Windows reports AltGr as `Ctrl+Alt`, and no global chord has Alt. Dead keys compose (`^` then `e` is `ê`). The manual matrix is `checklists/u11-dead-keys.md`.

| Action | Keys | Notes |
|---|---|---|
| `palette.open` | `Ctrl+Shift+P` | |
| `tab.new` | `Ctrl+Shift+T` | chooser; Enter = last kind |
| `tab.new_shell` / `tab.new_claude` / `tab.new_codex` / `tab.new_omp` / `tab.new_pi` | `Ctrl+Shift+1` / `2` / `3` / `4` / `5` | quick launch in the current worktree; only programs on PATH (user, 2026-12-14); the digit row on any layout |
| `tab.new_opencode` | — | the same for OpenCode; `Ctrl+Shift+6` stays the program's (`Ctrl+^` in Vim) |
| `tab.new_copilot` | — | the same for Copilot |
| `program.<name>` | none | a tab of the `[[programs]]` entry of that name (AC-TABS-29) |
| `tab.close` | `Ctrl+Shift+W` | D12 confirmation rule |
| `tab.reopen` | `Ctrl+Shift+R` | opens the last closed tab again; `tab.closed` (palette) lists them |
| `tab.next` / `tab.prev` | `Ctrl+Tab` / `Ctrl+Shift+Tab` | positional, left to right within the worktree, like a browser (D29); no MRU, no second scheme |
| `nav.back` / `nav.forward` | none; the arrows of the strip, the mouse's side buttons, palette | through the places the user was at, over worktrees and environments (user, 2026-12-29); `Alt+Left` stays the program's |
| `tab.move_left` / `tab.move_right` | palette; drag in the strip | persisted tab order (daemon) |
| `worktree.next` / `worktree.prev` | `Ctrl+Shift+]` / `Ctrl+Shift+[` | visible tree order; German `Ctrl+Shift++` / `Ctrl+Shift+Ü` |
| `worktree.create` | `Ctrl+Shift+N` | palette prompt |
| `project.add` | palette only | path prompt with completion |
| `panel.search` | `Ctrl+Shift+S` | open the PROJECTS filter |
| `session.goto` | `Ctrl+Shift+O` | search over all environments: tabs, projects, worktrees |
| `sidebar.focus` / `agents.focus` | `Ctrl+Shift+E` / `Ctrl+Shift+A` | list keys: ↑↓ ←→ Enter Esc, `[`/`]` env, Delete remove |
| `sidebar.toggle` | `Ctrl+Shift+B` | layout C |
| `agent.next_blocked` | `Ctrl+Shift+J` | user, 2026-12-29: the next agent that needs the user, finished ones too, in Attention's order |
| `window.full_screen` | `F11` | user, 2026-12-29: D29 exception; `"none"` gives `F11` to the programs |
| `project.move_up` / `project.move_down`, `worktree.move_up` / `worktree.move_down` | `Ctrl+Shift+↑` / `Ctrl+Shift+↓` in a focused list | persisted user order (D26) |
| `files.toggle` | `Ctrl+Shift+G` | user, 2026-12-27: opens the sidebar "Files and changes" with the keyboard in it, and closes it |
| `change.next` / `change.prev` | `Ctrl+Shift+.` / `Ctrl+Shift+,` | the next change and the one before; from a terminal they show the changes first |
| `edit.copy` / `edit.paste` | `Ctrl+Shift+C` / `Ctrl+Shift+V` (also `Ctrl+V`) | no right-click copy/paste; `Shift+Insert`/`Ctrl+Insert` follow the actions; `Ctrl+V` is a D29 exception (user, 2026-12-18) like Windows Terminal: `"edit.paste" = "none"` or `"Ctrl+Shift+V"` gives `^V` back to programs; a paste chord pastes text, else copied files (quoted, WSL paths translated), else the image as a file put on the terminal's core and its path pasted (`^V` with nothing pasteable or an older core); dropped files paste like copied ones; a middle click pastes when the program does not take the mouse (DECISIONS 2026-12-19) |
| `scroll.page_up` / `scroll.page_down` / `scroll.top` / `scroll.bottom` | `Ctrl+Shift+PageUp` / `PageDown` / `Home` / `End` | the visible terminal's scrollback by a page (height less one line) or to an end; nothing is sent to the program. The alternate screen has no scrollback: its program gets plain `PageUp` / `PageDown` / `Ctrl+Home` / `Ctrl+End`. Rebind or `"none"` to give a program the chord itself |
| `scroll.prompt_prev` / `scroll.prompt_next` | palette only | the previous / next OSC 133 prompt |
| `edit.find` | `Ctrl+Shift+F` | the line that finds in the visible terminal: `Enter` or `Up` older, `Shift+Enter` or `Down` newer, `Escape` closes (DECISIONS 2026-12-23, 2026-12-24) |
| `zoom.in/out/reset` | `Ctrl+=` (also `Ctrl++`) / `Ctrl+-` / `Ctrl+0`; `Ctrl+wheel` over the terminal; palette | terminal font zoom, like Windows Terminal; D29 exception (user, 2026-12-14): global, rebindable, `"none"` gives `Ctrl+-` back to programs. Palette rows `Zoom: N %` (terminal) and `UI zoom: N %` (rail, panel and tab strip text) pick a step of 50–300 % (browser set); both levels persist in `ui.json` |

### Theme tokens

OLED, true `#000`, 1 px hairlines, no gradients or shadows (D27). The theme, harness icons, font families and terminal rendering features are fixed: no `[theme]`, icon or font-family overrides. The terminal's `[terminal] font_size` and `line_height` are the only typography settings (user, 2026-12-14). Follow `docs/mockups/DESIGN-NOTES.md` for interaction styles: no left accent bars or tinted highlight blocks, including in input editors; use restrained outlines and text contrast. Palette and modals dim the background with a black scrim. Working is the only animation: the codicon loading arc advances in eight steps per second only while visible, respecting OS reduced motion and `ui.reduce_motion`.

| Token | Hex | Use |
|---|---|---|
| `bg` | `#000000` | everything |
| `line` / `line_strong` | `#1c1c1c` / `#3a3a3a` | hairlines / popover, dialog and control edges |
| `fill_hover` / `fill_selected` | `#0f0f0f` / `#1a1a1a` | row hover / current row (no accent bar, no hue) |
| `input_selection` | `#3a3a3a` | text selection inside inputs |
| `fg` / `fg_strong` | `#d0d0d0` / `#f0f0f0` | text / current row, active tab, matched characters (weight 600) |
| `muted` / `faint` | `#8a8a8a` / `#6b6b6b` | meaningful secondary text / icons and stopped states only |
| `disabled` | `#3a3a3a` | the sign of a button that cannot do anything now |
| `working` | `#55c7ff` | smoothly spinning arc (one turn/s) |
| `blocked` | `#ffc044` | blocked glyph and count |
| `error` | `#ff727c` | error glyph |
| `done` | `#65de9a` | done glyph |
| `idle` | `#a4a4a4` | idle glyph: the thin circle U+EBB5 (D27) |
| `resuming` | `#c89aff` | resuming glyph |
| (usage thresholds) | `blocked` / `error` | usage ≥ 80 % / ≥ 90 % (D51); no extra warn/crit colours |
| `scroll_thumb` | `#2a2a2a` | scroll indicator |

Status is always glyph + distinct Signal colour; resuming uses a static `↻` glyph. A worktree with no agent shows no status glyph (D27). Terminal palette "zookeepr-oled" (One Dark-derived, colour 0 = `#1e1e1e`, bright black `#6b6b6b`) per `research/ui-stack.md §5`. Metrics: all exact values (24 px rows, section headers in sentence case Geist 12/500 `muted` in 24 px rows (user, 2026-12-14), tab 32 px, text sizes, paddings) live in `docs/ui/ui-spec.toml`; tests and code read them from there.

### Accessibility (D30a)

Meet WCAG AA text contrast on black, draw a visible 1 px focus ring on every focusable element, and support keyboard access throughout. Status is never colour alone. UI and terminal font sizes are adjustable; honour OS reduced motion and `ui.reduce_motion`. Give controls accessible names where the toolkit exposes them. M0 S3 checks GPUI screen-reader support; M5 verifies the complete experience.

### Fonts

Embedded unmodified with `include_bytes!` and registered via `add_fonts` (D28): Geist static Regular 400, Medium 500 and SemiBold 600 files (UI, tabs; GPUI 0.3.0 ignores variable-font weights, D28), JetBrains Mono variable regular + italic (terminal), Symbols Nerd Font Mono ≥ v3.5.1 (`cod-claude` U+EC82, `cod-openai` U+EC81 exist since 3.5.1; the fallback for text programs produce). Chrome icons are SVG assets (`assets/icons/<key>.svg`, the outlines of the `ui-spec [icons]` codepoints) drawn with `svg()` in a 14 px box and tinted by the colour tokens (D28 as amended 2026-12-17). Debug builds assert the harness glyph ids exist. ≈ 3.3 MB total. The split (unpatched JetBrains Mono + Symbols Nerd Font Mono instead of the patched JetBrainsMono Nerd Font) is the user's choice in D28. A font fixture (claude/codex/omp/pi/shell icons, powerline, box drawing, PUA at 1- and 2-cell widths, 100–200 % scale) is a snapshot test. **License gate (M0, before the font files are committed)**: audit the exact Symbols file's glyph sets; Nerd Fonts is an aggregate (CC-BY, OFL, Apache, MIT and an unlicensed Font Logos set, `research/_factcheck-stack.md §Fonts`). If clearance fails, ship a font build without the uncleared sets.

### States

| State | UI |
|---|---|
| Empty | panel shows `Projects` (no count), the `muted` line `No projects added.` and the text action `Add project…`, which opens the palette's add-project path prompt; no search row, Attention or Agents; the work column stays black (R16, user 2026-12-14) |
| Worktree without tabs | strip shows `+`; centre `New tab Ctrl+Shift+T` |
| WSL distro stopped | rail icon dimmed; cached tree from `envs/wsl-<hash8>.json` uses accessible muted text, no git counts; banner `Ubuntu is stopped` with `Start Ubuntu`. Nothing boots implicitly (D37, D42) |
| Persistence degraded | segment tooltip and banner `⚠ terminals in Ubuntu won't survive closing WSL windows (no keepalive: interop unavailable)` (D7) |
| Daemon disconnected | frames frozen, dimmed 60 %, input gated; tab-row banner `⚠ core disconnected — reconnecting` (`crit`, U+EAD0); title `zookeepr — reconnecting`; after 30 s `core not running · Enter: restart · see logs` |
| Core update pending / mismatch | banner `Restart core (N terminals keep running)` (D11) |
| Safe mode | banner `core crashed repeatedly — Resume all` (D41) |
| Resuming / resume failed | tab glyph `↻`, title `claude (resuming)`; failure line `could not resume — Enter: start fresh · Ctrl+Shift+W: close` |
| ConPTY degraded | `muted` `Status degraded (inbox ConPTY)` on the Windows segment tooltip and in `zookeepr status` (D20) |
| Launcher job (native) | the core started inside an outer kill-on-close launcher job reports `persistence:"degraded"` with the warning `outer_kill_job`; segment tooltip and banner `Closing the program that started zookeepr interrupts your terminals. They resume on the next start.` (D10, S5 P4). The app never shows a "can't start" banner: its bridge job allows breakaway, so `breakaway_denied` reaches only a CLI started directly inside a restrictive job, as its JSON error |
| Second launch | a second `zookeepr-app` sends `app.activate` through the native core and exits; the running app raises its window (D9) |

### Attention and notifications (D30)

Window title `(N) zookeepr` (N = blocked agents across connected envs); rail badges are a plain number in the state colour (`1` … `9`, then `9+`; no plate, user 2026-12-14). The taskbar's button has the same number (AC-TRAY-34). There is no taskbar flash or urgency hint (D30). `focus_requested` (CLI `--focus`) and `app.activate` select the target and raise the window; ordinary `upsert`s never move focus. BEL never raises attention (D30). The app raises notifications by default, its own or the system's (`notify.show`, user 2026-12-30), including in tray-only mode: on entering blocked or error, or finishing while the tab is not focused, limited to one per terminal per 5 s; clicking opens the exact tab. Windows' own notifications require an AppUserModelID (AUMID) on the Start-menu shortcut created by `install.ps1`; an uninstalled dev build without that shortcut may not show toasts, so use a dev shortcut with the same AUMID to test. Linux uses `org.freedesktop.Notifications`. When the app is quit, daemons do not raise OS notifications. The AUMID is `zookeepr.app`: the app registers it for the current user (`HKCU\Software\Classes\AppUserModelId\zookeepr.app`, `DisplayName` and `IconUri` = the Huddle PNG), so a build without the shortcut also shows toasts, and `install.ps1`'s shortcut carries the same id. The Huddle PNG (the 16 px grid at 4×, white on `#000`) is `icons\zookeepr-toast.png` beside the exe when shipped, else written to the app state dir; Linux passes it as a `file://` `app_icon` and, lacking an attribution field, puts the attribution on the body's last line.

---

## Projects & worktrees

### Data model (daemon, `zookeepr-proto::model` for wire records)

```rust
pub enum EnvId { Native, Wsl(String), Ssh(ServerKey) }     // "native" | "wsl:<distro>" | "ssh:<key>" (D7); a server's core says "native"
pub struct EnvPath(pub String);                            // env-native syntax; Linux paths in WSL (D53)
pub struct Project {
    pub id: ProjectId,                                     // "p_<8 hex>", random
    pub name: String,                                      // unique in env; "-2" on clash
    pub alias: Option<String>,                             // custom display name (D31)
    pub icon: Option<Icon>, pub color: Option<String>,     // swatch name or #rrggbb
    pub groups: Vec<Group>,                                // manual folders, one level
    pub root: EnvPath,                                     // main checkout or folder
    pub kind: ProjectKind,                                 // Git | Folder (D37)
    pub waits_for: Option<WaitsFor>,                       // a folder's: Repository | Git | NewerGit
    pub order: u32,
    pub worktrees: Vec<WorktreeMeta>,                      // metadata only, keyed by path
}
pub enum Icon { Nf(String), Image(EnvPath) }               // JSON: {"nf": "..."} | {"image": "..."}
pub struct Group { pub name: String, pub icon: Option<Icon>, pub color: Option<String> }
pub struct WorktreeMeta {
    pub path: EnvPath, pub alias: Option<String>, pub group: Option<String>,
    pub tab_order: Vec<TermId>,
}
pub struct Worktree {                                      // runtime, rebuilt from `git worktree list --porcelain` (D31)
    pub id: WorktreeId,                                    // "w_<8 hex>" = fnv1a32(env + path): stable across re-lists
    pub path: EnvPath, pub is_main: bool, pub head: Head,  // Branch | Detached(sha) | Unborn
    pub locked: Option<String>, pub prunable: Option<String>,
    pub status: Option<GitStatus>,                         // upstream ahead/behind, staged/unstaged/untracked/conflicted, checked_at
}                                                          // display name (tree, palette, CLI): alias; else the main checkout's branch, then its 7-digit detached commit; else the directory name
pub struct TerminalRec {
    pub id: TermId,                                        // "t_<8 hex>" = ZOOKEEPR_TERMINAL_ID
    pub worktree: EnvPath, pub kind: TermKind,             // Shell | Agent{harness, session_id} | Command{argv}
    pub argv: Vec<String>, pub start_cwd: EnvPath, pub last_cwd: Option<EnvPath>,
    pub title_user: Option<String>, pub size: (u16, u16),
    pub state: TermState,                                  // Pending | Running | Backoff | Exited{code} | Lost | Stopped{reason}
    pub quiet: bool, pub unread_hold: bool,               // `agent spawn --quiet`; a held "unread" mark (D39)
    pub status: AgentStatus, pub created_by: Creator,      // App | Cli{caller: Option<TermId>}
    pub pid_start: Option<(u32, u64)>,                     // the run's direct child pid + start time: duplicate check, and whose 7577 record resumes
    pub retry: Option<Retry>,                              // { failures, next_at_ms, eligible } (D41), persisted synchronously
}
```


Project and worktree aliases, manual groups and assignments, and optional project/group icon and colour choices are stored in the environment's `workspace.json`, those of worktrees and tabs in `marks.json`. An icon is `{"nf":"<name or U+XXXX>"}` or `{"image":"<path>"}`; image paths use the environment's native path syntax. A colour is a swatch name or `#rrggbb`. Manual folders are one level deep; there is no automatic grouping. The branch remains visible alongside an alias. `WorktreeMeta` entries whose path git no longer lists are dropped on the next successful listing (their terminals close); worktrees created outside zookeepr just appear. Folder projects have one pseudo-worktree and never call git.

### Git command table (D32)

All git runs in the daemon's own environment through one function (`git/`): `git.exe` with `CREATE_NO_WINDOW` and `-c core.longpaths=true` on Windows, `git` on Linux/WSL; env `LC_ALL=C GIT_TERMINAL_PROMPT=0 GIT_OPTIONAL_LOCKS=0`; null stdin; hard timeout with tree kill; ≤ 2 concurrent git processes, 1 mutation per project at a time. Never Windows git on `\\wsl$`, never gix/libgit2. Minimum git 2.31 (`--path-format`); `worktree list -z` only on ≥ 2.36.

| # | Operation | Command (after `git`) | When | Timeout |
|---|---|---|---|---|
| G1 | version | `--version` | env probe | 10 s |
| G2 | resolve repo | `-C <p> rev-parse --path-format=absolute --show-toplevel --git-common-dir --is-bare-repository` | `project add`, `worktree current` | 10 s |
| G3 | list worktrees | `-C <root> worktree list --porcelain [-z]` | load, refresh, after mutations | 10 s |
| G4 | branches | `-C <root> for-each-ref --format=%(refname)%00%(upstream:short)%00%(upstream:track,nobracket)%00%(committerdate:unix) refs/heads refs/remotes/origin` | with G3 | 10 s |
| G5 | status | `-C <wt> --no-optional-locks status --porcelain=v2 --branch -z [--untracked-files=no]` | refresh triggers; > 1.5 s → project switches to `-uno` for 20 times as long (30 s to 10 min), then is tried again | 10 s |
| G8 | default branch | `-C <root> for-each-ref --format=%(refname)%00%(symref) refs/remotes/origin/HEAD refs/remotes/origin/main refs/remotes/origin/master refs/heads/main refs/heads/master` | create | 5 s |
| G9 | validate branch | `check-ref-format --branch <b>` | create | 5 s |
| G10 | fetch base | `-C <root> fetch --quiet --no-tags origin <default>` | create, best-effort, fixed 10 s timeout (D33) | 10 s |
| G11 | add | new: `worktree add --no-track -b <b> <path> <base>` (no git config is written, D33); local: `worktree add <path> <b>`; remote-only: `worktree add --track -b <b> <path> origin/<b>` | create | 600 s |
| G12 | dirty | `-C <wt> --no-optional-locks status --porcelain -z` | remove | 30 s |
| G13 | unpushed | `-C <wt> rev-list --count HEAD --not --remotes` (warning only) | remove | 10 s |
| G14 | remove | `-C <root> worktree remove [--force] <path>` | remove | 600 s |
| G15 | delete branch | `-C <root> branch -d <b>` (safe; refused for the default branch) | `--delete-branch` | 10 s |

On Linux/WSL a project refresh is one `sh -s` exec running G3+G4+G5 for all worktrees with RS-separated sections (`research/projects-worktrees.md §3`); Windows runs per-worktree `git.exe` calls only for triggered worktrees. Index-lock collisions with agents: retry once after 500 ms, then `git_failed`.

### Create flow

1. Resolve the project and take its mutation lock.
2. Choose a new branch (`--branch`), existing local branch, or remote branch (`--existing`). A remote `origin/x` creates tracking branch `x`; validate the local branch with G9.
3. Re-read G3: if the selected branch is checked out anywhere, including outside the sibling `<repo>.worktrees` directory, add that worktree if unknown and open it (`created:false`). Otherwise sanitize the name into a slug (NFC, `[\p{L}\p{M}\p{N}._-]` kept, others → `-`; escape Windows device names and trailing dots/spaces) and use `<repo-parent>/<repo>.worktrees/<slug>` (no override setting); an unrelated existing path returns `path_exists`.
4. For a new branch, use `--from <ref>` if given; otherwise best-effort G10 fetch (10 s), then `origin/<default>`, local default or `HEAD`.
5. G11 creates the worktree; release the lock, refresh and emit `upsert`. Nothing is written to git config.
6. Start any requested agent immediately with `--agent` and optional `--prompt` (CLI). Focus only with `--focus`; what the UI creates it brings to the front itself, where the user still is (D34, D44). The UI's New worktree never passes an agent: after the result it opens one shell tab (`terminal.new`) in the new worktree and focuses it (user, 2026-12-14); agents start by quick launch (§Tab strip).

### Remove flow (D35)

1. Refuse: main checkout (`is_main_worktree`), locked (`locked_worktree`), caller's own worktree (`caller_inside`, from `ZOOKEEPR_TERMINAL_ID`/cwd), dirty without `--force` (`dirty_worktree` with counts).
2. G13 warning (branch is kept, so never blocking).
3. Under the project's mutation lock and once steps 1–2 pass: `busy` while an agent in the worktree displays `working` or `blocked`, unless `stop_busy` (the CLI's `--force` sets both `force` and `stop_busy`; the app sets `stop_busy` once the user confirmed stopping the agent). The check and the set of terminals to stop are chosen in one model lock; then close those terminals and wait ≤ 10 s for exit (Windows can't delete an in-use cwd). A refusal in steps 1–3 stops nothing.
4. G14 (`--force` only if forced). Branch kept unless `--delete-branch` → G15 (`-d` only; failure reported as `branch_kept_reason:"not_merged"`).
5. Refresh and save. Directory left behind (AV/editor locks) → `leftover_path`, no retry loop. Nothing is ever removed automatically.

### Refresh policy (D36)

| Trigger | Scope | Debounce |
|---|---|---|
| OSC 133 D (command finished) | that terminal's worktree | 300 ms |
| OSC 7 cwd change | that worktree; re-list if cwd left all known worktrees | 300 ms |
| agent state change | agent's worktree | 300 ms |
| any create/remove | whole project | none |
| window focus (`app.view` focused, or `git.refresh` from app) | selected project | ≥ 5 s apart |
| fallback while `app.view` says visible + focused | `app.view.selected_project` only | every 60 s; timer cleared when unfocused or on app EOF |
| unfocused / minimized / stopped distro | nothing | — |

Single-flight per project; no fs watchers.

### Repository policy (D34)

There is no per-repository configuration file or execution of repository-provided commands in v1.

---

## Agents

### Status pipeline and lifecycle

```mermaid
flowchart LR
  P["agent writes OSC 7501 to PTY"] --> V["daemon libghostty-vt PROGRAM_STATUS callback"]
  Q["agent probes OSC 7501 ?"] --> V
  V -->|"probe reply via WRITE_PTY"| P
  V --> S["status store: root record only, child ids ignored"]
  X["process exit or OSC 133 A"] --> S
  S --> E["event status to app and waiters"]
  S --> W["workspace.json completion and seen generations"]
  E --> U["app: glyphs, Attention strip, title count"]
  E --> C["CLI agent wait and agent list"]
```

- Source: **OSC 7501 only** (D38), parsed in the daemon; no hooks, no screen scraping, no process inspection. (The one exception is not status: a hand-typed agent's session for resume comes from the session hook of the agent's setup, [Persistence](#persistence-and-auto-resume-d41).) libghostty answers `OSC 7501;?` because the callback is registered (needed by Claude and pi).
- Record: `AgentStatus { word: Option<Word /*idle|working|done|blocked|error*/>, kind: Option<Kind /*permission|question|auth*/>, app: Option<SmolStr>, msg: Option<String /*≤ 2 KiB, bidi/invisible chars stripped*/>, seq: u64, completion_gen: u32, completion: Option<Completion /*done|error|idle_after_working*/>, seen_gen: u32, last_reason: Option<Reason>, since_ms: u64 }`.
  - `seq` advances on every accepted report (change sequence).
  - `completion_gen` advances **only on an actual result** (D38): `done`; `error`; or `idle` after `working` for harnesses that never report `done` (a per-harness flag in the harness table). It does **not** advance on `working → blocked`, `blocked → working`, a repeated identical report, or `working → idle` from a harness that does report `done` (that is an **interruption**).
  - `last_reason` ∈ `done | error | interrupted | blocked | exited`, the reason of the latest turn-ending transition.
- Lifetime (spec + D38): `working`/`blocked` cleared on process exit or OSC 133 A; `done`/`error` survive until seen; `state=clear` with no id clears root. An omp-only 133 exemption is added only if M3 testing shows omp's own prompt marks wipe `working`.
- Display (D39): `working` → working; `blocked` → blocked; `error` with `completion_gen > seen_gen` → blocked (counted as blocked, drawn as the error glyph `✗` in the `error` colour; user, 2026-12-14); `done` (or `idle_after_working` for no-done harnesses) with `completion_gen > seen_gen` → done; everything else, including an interrupted run and a **seen** `done`/`error`, → idle (thin circle U+EBB5, D27); `None` → no badge (a worktree with no agent shows no glyph). Seen (`seen_gen = completion_gen`) is set by the daemon when `app.view` reports the tab visible in a focused window (or `terminal.update {seen}`), so CLI and app agree. The palette's `Mark as unread` (`agent.mark_unread`) puts `seen_gen` behind `completion_gen` again; a mark on the visible tab is held (the record's `unread_hold`) until an `app.view` no longer shows that tab, and a new turn ends it (user, 2026-12-22). There is no "Clear status" action (D39).
- `agent wait --until turn-end` waits until `completion_gen` advances past its value at call time, **or** the agent becomes blocked, is interrupted, or exits, and returns `{reason}` (`done`, `error`, `interrupted`, `blocked`, `exited`) so a supervising agent can tell a permission prompt from a completed turn. `turn-end` is the only mode (D44). The daemon judges every status and record change published after the call, in order, so a transition already over when the waiter looks (a short blocked spell, an exit followed by a resume) still ends the wait, and an earlier interrupt or clear the record still names never does; a record waiting to be resumed (`pending`, `backoff`) has not exited. A waiter whose client disconnects is dropped. Tested with recorded real transitions for all four harnesses, incl. `working → blocked → working → done`, `blocked → done` after the blocked state was seen, cancellation, seen error and repeated identical reports.
- 7501 `app` → harness for hand-typed agents: `claude-code`→claude, `codex`→codex, `pi`→pi, `omp`/`oh-my-pi`→omp, `opencode`→opencode, `copilot`→copilot; others shown as generic.

### Harness table

The table is code (`agent/harness.rs`), not config; one that is retired is DECISIONS "A harness is one entry". Session ids are generated by zookeepr (UUIDv4, lowercase). The prompt always follows `--` (OpenCode takes it as the one word `--prompt=<prompt>`, Copilot as `--interactive=<prompt>`), so no prompt is read as an option or as a Codex/omp subcommand; a prompt a harness would still not read as text fails closed with `prompt_unencodable`: a Claude prompt that is exactly a Claude subcommand or alias (`mcp`, `update`, …; commander runs a subcommand named by the first operand even after `--`; the list is in the harness table) and a Pi prompt starting with `@` (Pi attaches it as a file) and a Copilot prompt starting with `!` (Copilot runs it in a shell without a question; the others take it as text). A leading `/` is the harness's own command, as in its own prompt. The harness runs at the path the lookup found (an executable file; in an isolated instance not under the real home), never by its name again.

| Harness | Launch argv | Session id | Resume argv | Prompt | Icon | Notes |
|---|---|---|---|---|---|---|
| Claude Code | `claude --session-id <uuid> [--settings <statusline json>] [-- <prompt>]` | ours | `claude --resume <uuid> [--settings …]` | positional | `cod-claude` U+EC82 | ≥ 2.1.295 for 7501 (needs probe). No status inside tmux or with `CLAUDE_CODE_DISABLE_TERMINAL_TITLE=1`. Workspace-trust dialog on fresh worktrees shows only if Claude reports blocked. `--settings` statusline injection per D48 |
| Codex | `codex [--no-daemon] [-- <prompt>]` | captured from Codex's authenticated per-pane **OSC 7577** saved-chat registration (openai/codex#66383) where the installed version emits it | `codex [--no-daemon] resume <uuid>`; otherwise `codex [--no-daemon] resume --last` in the worktree cwd, labelled `session_ambiguous` | positional | own mark (`assets/icons/codex.svg`); its usage has OpenAI's, `cod-openai` U+EC81 | 7501 without probe, no `kind`; whether it reports `done` or only `idle` after a turn is verified in M3 and sets the harness's no-done flag. `--no-daemon` if `codex --help` lists it (probed once per env). OSC 7577 (Codex ≥ 0.176.0, eligible Unix launches only) arrives through libghostty's bounded unknown-OSC callback and is taken like any program's (User decisions 2026-12-20): the session id is the validated UUID of the chosen record's `codex resume <uuid>`, and a loss resumes the reported argv in the reported cwd (gone: the table resume below). An in-session chat switch updates the id. No rollout-file scanning; two panes are never bound to the same guessed id (D40) |
| omp | `omp --session-id <uuid> [-- <prompt>]` | ours | `omp --session-id <uuid>` (open-or-create) | positional | own mark (`assets/icons/omp.svg`) | 7501 without probe, kinds permission/question; emits OSC 133 marks (see lifetime). Reads `~/.agents/skills` only |
| Pi | `pi --session-id <uuid> [-- <prompt>]` | ours | `pi --session-id <uuid>` (open-or-create) | positional | own mark (`assets/icons/pi.svg`) | ≥ 1.1.0, probe required; never force `PI_PROGRAM_STATUS` |
| OpenCode 1 and 2 | `opencode [--prompt=<prompt>]` | reported by the plugin of its setup (`ses_…`); without one a fresh start | `opencode --session <id>` | option | own mark (`assets/icons/opencode.svg`) | ≥ 1.15.0 or ≥ 2.1.0. 2 reports 7501 itself (needs probe), 1 through the plugin; never `done`: `idle` ends a turn. 2's shared service is left as the user has it |
| Copilot | `copilot --session-id <uuid> [--interactive=<prompt>]` | ours | `copilot --session-id <uuid>` (open-or-create); `copilot --resume=<uuid>` by its own OSC 7577 | option | own mark, `cod-copilot` U+EC1E, that of its usage | ≥ 1.0.107: 7501 with `done` and the kinds permission/question; OSC 7577 from 1.0.119. The question whether it may trust a new folder shows as `idle` |
| shell | login shell (pwsh 7 / Windows PowerShell / passwd shell) | — | login shell in `last_cwd`, then the hand-typed agent's resume line if its record holds one (session source: Claude only, `<config dir>/sessions/<pid>.json`) | — | `cod-terminal` U+EA85; pwsh U+EBC7; cmd U+EBC4 | shell integration (D21) |

- Wrapper (D40): Unix/WSL agents are the PTY's direct program via `$SHELL -lic 'PATH="$ZOOKEEPR_BIN_DIR:$PATH"; exec "$@"' zookeepr <argv…>` (fish: `exec $argv`; unknown shells: `/bin/sh -c 'exec "$@"'`). Agent exit = terminal exit = end of status.
- Windows resolution (D40), in order: (1) a real `<harness>.exe` on PATH; (2) for npm-installed harnesses, the **node entry point** behind the shim (parse the npm `.cmd` shim for its `node_modules/…/<entry>.js` and run `node.exe <entry> …` directly; an entry that is an `.exe`, as OpenCode's, runs itself); (3) only then the `.cmd` shim via `cmd.exe /d /s /c` with std's escaping.
- Prompt: argv only, never typed into a terminal that may not be ready (D40). If only a shim is usable and the command line would exceed cmd.exe's 8191-char limit → `prompt_too_long` (hint: put the text in a file and reference it); if std refuses to escape it → `prompt_unencodable`. There is **no paste fallback**: the prompt never becomes keystrokes.
- Never add permission-bypass flags (`--dangerously-skip-permissions` etc.) by default (`research/other-ades.md §Anti-patterns 7`).

### Auto-resume specifics

Agents resume through the harness resume argv with the id of the conversation their tab showed last (D41, 2026-12-24), each conversation in one tab (`stopped{session_open}` for another agent tab), with the statusline `--settings` re-applied (a hand-typed agent's resume inside its shell carries none). When a Claude Code transcript cannot be established, a dedicated agent starts fresh and a hand-typed agent leaves a shell. A spawned agent that exits 0 becomes a login shell in the same tab and cwd, with its status and session cleared. A nonzero exit retains the exited agent and its actions; an early failed resume still follows backoff (AC-STATE-16). A tab close or user stop ends it immediately. `agent resume <id>` (`terminal.resume`) and `agent resume --all` (`core.resume_all`) are the CLI forms of the Resume buttons. WSL after reboot: the app boots only distros whose cached snapshot had live agent terminals, plus the selected environment (D42).

### Agent setup (D47)

- **One setup per agent** (User decisions 2026-12-22): the skill, with which it can run zookeepr commands, and the session hook, with which one typed by hand comes back after a restart ([Persistence](#persistence-and-auto-resume-d41)). `agent/setup.rs` decides, pure, from the record, the harnesses found on the login shell's `PATH` and the state of both files, the one status (`not_installed`, `installed`, `update_available`: one part missing or of an earlier build, `modified`: the user edited the skill, `failed` with the reason) and the one action of each harness; `agent/setup/sys.rs` does the IO. A harness that is not found has no row.
- **Nothing is written before the user agrees.** While no connected environment was ever answered for, the app asks `Set up your agents?` once, with `Set up all`, `Choose` (the Agents page) and `Not now`, for every environment connected then; never without a window and never over an open dialog, page or palette. What appears later is offered in a bar with the same answers. The choice is `setup.json` of each environment's state dir ([State files](#state-files)); an install of alpha 2 has none, so its hooks stay as they are and it is asked too.
- **What is set up follows the build** at the core's start, both parts, and nothing else is written then; removed stays removed. An edited skill is never overwritten while its hook is still updated. Codex, Pi, omp, OpenCode and Copilot read one skill, which goes with the last of them that is set up. `[resume] harness_hooks = false`: no hooks at all, the setup is the skill.
- **Set up all** covers the environments whose core is connected, starts no distro, and ends with one line: what was set up, what was skipped and why, what failed and why.
- **The skill alone** is `zookeepr skill install|remove [--target claude|agents]` (`skill.install`, `skill.remove`) on the caller's environment, and that choice holds too. The daemon writes the files for **its own** environment: a marker-managed stub at `~/.claude/skills/zookeepr/SKILL.md` (respecting `$CLAUDE_CONFIG_DIR/skills` when set; Claude Code target) and `~/.agents/skills/zookeepr/SKILL.md` (Codex / Pi / omp / OpenCode / Copilot target) in that environment's home. With `ZOOKEEPR_HOME` set these roots resolve under the instance layout (`<h>/skills/{claude,agents}/…`, D52) and the real homes are never touched. `skill.status` classifies each target: `not_installed` (no file), `installed` (marker present, content equals the current stub), `update_available` (marker present, content equals an earlier shipped stub), `modified` (no marker, or marker with unrecognised content). Install writes a missing file or updates an `update_available` one (temp + rename; idempotent, an `installed` target is not rewritten); Remove deletes only marker-managed files that are not `modified` (idempotent on a missing file). A `modified` target is never overwritten or deleted and returns `conflict`; with both targets selected, each is processed independently (the other is still written or removed) and the call then returns `conflict`. A target whose directory cannot be written fails with `internal` (`hint` names the path) without affecting the other. `skill.status` never writes. Repos are never touched. WSL homes are handled by their own daemons, so nothing boots a distro: a stopped WSL environment cannot be managed until it is started.
- Stub: name/description frontmatter (mentions worktrees, terminals, starting/checking agents, `ZOOKEEPR_TERMINAL_ID`), then: if `ZOOKEEPR_TERMINAL_ID` is unset, say you are not inside zookeepr; run `zookeepr skill` once and follow it; on `sandbox_denied`, re-run with escalated permissions.
- `zookeepr skill` prints `agent/GUIDE.md` (`include_str!`, ~120 lines, version-matched): concepts, inspect-first commands, flows below, rules (no focus unless asked, never answer another agent's permission prompt, `agent wait` not sleep loops, close/remove only what you created, prompt via `--prompt`), error codes, WSL note (paths are in your own environment).

---

## Agent control CLI

### Agent versions and updates

`agent/update/` decides, `agent/update/sys.rs` does the IO, `ipc/agent_update.rs` connects both to the terminals (User decisions 2026-12-22).

- **Installed:** the first `x.y.z[-pre]` that `<harness> --version` prints (10 s, no shell startup files). Ordered as semver, so a pre-release is older than its release. A version below the table's `min_version` carries a warning; `core.log` adds `zookeepr agent update <harness>`.
- **Published:** `Spec::updates.source` picks a fixed address from the install (npm or not), its version and its channel setting. One `GET` through the usage transport (its host rules, 10 s, 256 KiB, no redirects, `User-Agent` only), at most daily per harness, kept in `agent-versions.json`; off with `[agents] check_updates = false` and in an isolated instance without `ZOOKEEPR_ALLOW_NETWORK=1`. Due answers are fetched by `agent.versions`, `agent.update` and, in the background, an `app.view` that shows the environment.
- **Update:** the harness's gate is taken, then the running agents are read (a start holds the same gate until its terminal is listed, so neither slips past the other; a read of `--version` holds it too, and during an update the last one read is told). The updater runs as an agent launch does (login shell, its `PATH`), without a terminal's variables, a terminal or input, for at most 10 min, in a session (Unix) or Job Object (Windows) of its own that ends with it, with the core's stop too. Its last 8 lines are kept without escape sequences and secrets, in the order they were read from its two pipes. Then the version is read again.
- **Managed installs** (`install.rs`): Homebrew, Nix, Scoop, WinGet, Chocolatey, mise, asdf, Volta, npm under a system prefix, a distro package, or anything whose file or folder is not the user's own: text, never a run.
- The updater is not run for a harness being started, and a start is refused while it runs; a due auto-resume is postponed by 1 s until the update is done.
- **With its sessions** (User decisions 2026-12-22). `agent/update/rounds.rs` is a pure state machine per harness: lost sessions wait for a `--version`, the user's word and the updater; open ones for their agents to be idle (10 min, with an app attached), their end and the updater; every branch ends in "resume". `ipc/resumer/rounds.rs` does its steps on threads of their own and tells the state in the `core` event; `resume/sched.rs` holds the waiting terminals, which stay `pending` in `workspace.json` throughout. `agent/update/sessions.rs` decides which agents may be ended, `Terminals::suspend` once more under the terminal's lock. An agent nobody has written to yet has no session: `resume/returns.rs` says so (`empty`), it ends with the others, and the fresh start of any lost agent puts a new one in its tab, with the user's flags (`agent/launch.rs` `empty_start`). A terminal's `sessions` counts the sessions its record has held, so the app reads again whether an agent comes back when it takes up another. `vm/session_updates.rs` holds the app's words and its one question.
- **Agents page:** `conn/env/harnesses.rs` sends the requests, one update at a time per core; `vm/harness_versions.rs` keeps the answers and decides what a row says and offers (AC-PANEL-53 to 56).

### Conventions (D43, D44)

- Form `zookeepr <noun> <verb>`; transport = framed protocol to `$ZOOKEEPR_SOCKET` (else the D45 default). Addresses only the caller's own environment; works with the window closed; inside WSL it talks to the in-distro daemon directly.
- Output: JSON on stdout for everything except `skill` and `--help`: `{"ok":true,"result":…}` / `{"ok":false,"error":{"code","message","hint"?}}`. Pretty when stdout is a TTY.
- Exit codes: 0 ok · 1 command error (including a method deadline, `timeout`) · 2 usage error (clap) · 3 transport error (no socket, refused, **connect timeout**, `sandbox_denied`).
- IDs opaque `p_…`, `w_…`, `t_…`. Selectors: `<project>` = id \| name; `<worktree>` = id \| `<project>/<branch-or-slug>` \| path \| `current`; `<terminal>` = id \| `current`. Omitted project/worktree default from `ZOOKEEPR_TERMINAL_ID`. Paths are in the caller's environment syntax, relative to its cwd.
- CLI-created tabs never take focus unless `--focus` (D44); `--focus` asks the attached app (`app.ask` with the core's own `show`) and the result says what it did: `focused` and `focus` = `shown`, `waits` (the user types) or `marked`. An app that cannot answer is sent `focus_requested`; without `focus` in the result (also one that took over 2 s), `focused` only says that the app was asked. With no app attached it is a no-op (`focused:false`). A server is told nothing of what becomes of it (AC-SSH-74); `files open` and `changes open` answer `{}`.
- Deadlines are **per method** and cover the daemon's full bounded execution: 10 s default; 120 s for what may wait for the login shell (20 s) and then for git: `project add`, `worktree list|rename|move`, `terminal new|list`, `agent spawn|list`, `files` and `changes`; `worktree create` 900 s (fetch 10 s + add 600 s and margin); `worktree remove` 760 s (dirty check 30 s + terminal exit 10 s + remove 600 s + branch 10 s, plus margin); `core restart` 30 s; `agent wait` and `terminal wait` = `--timeout` + 5 s; `terminal send|send-key` and `agent send` 70 s (60 s of waiting for the user's line). Long operations return an op id first (see [Protocol › Requests](#requests-stream-0)); if the CLI deadline passes, it exits 1 with `timeout` and `hint:"op op_…: zookeepr status shows the result"` while the daemon finishes the operation.

### Command table

For `project rename` and `group rename`, at least one of the name, `--icon` or `--color` is required. Omitted fields are unchanged; `--icon none` and `--color none` clear the respective choice. `--icon` accepts a Symbols Nerd Font glyph name, `U+XXXX` codepoint or PNG/SVG path; `--color` accepts a swatch name or `#rrggbb`. Invalid choices are rejected with `invalid_name`. The corresponding wire methods carry the same optional fields and clearing semantics.


| Command | Args | Result (`result`) | Errors |
|---|---|---|---|
| `status` | — | `{core:{running, build, proto, pid, env, started_ms, start_class, safe_mode, live_terminals, persistence, app_attached, warnings}, caller:{terminal?, worktree?, project?}, app:{visible_terminal?, focused}?, ops:[{op, method, state, result?}]}` (`app` from the attached app's `app.view`; `ops` = long operations of the last 10 min) | — |
| `project add <path>` | `[--name N] [--folder] [--focus]`; the CLI sends an absolute path (relative to its cwd), the app sends the Add project text as typed and the daemon reads it as a shell would: `~`, `~/…`, a relative path and an empty text start at the environment's home, a Windows daemon also takes `C:\…` and `/`, a Linux or WSL daemon only Linux paths | `Project {id, name, env, root, kind, default_branch?}`; idempotent on root; path inside a linked worktree resolves to main; without a usable git a folder project with `waits_for` | `not_a_repo` (hint `--folder`), `path_not_found` |
| `project clone <address> [<path>]` | `[--focus]`; the path is the clone's folder; without it the clone goes into the current one under its own name, as with `git clone`. Waits without a limit of its own | as `project add`, with `cloned` | `bad_request` (no address, or one with a password), `path_exists`, `conflict` (another clone goes there), `needs_user` (sign-in), `not_connected`, `git_missing`, `git_failed`, `timeout` (silent for minutes) |
| `project clone-cancel <op>` | — | `{cancelled}` | — |
| `project list` | — | `[Project]` in user order | — |
| `project remove <project>` | `[--force]` | `{removed, terminals_closed:[t]}`; forgets only, no disk changes | `project_not_found`, `busy` (agents working, needs `--force`) |
| `project rename <project> [<name>]` | `[--icon <name\|U+XXXX\|path>] [--color <swatch\|#rrggbb>]` | updated project alias and/or icon and colour | `project_not_found`, `invalid_name` |
| `project move <project> <order>` | — | `{}`; 0 is the top | `project_not_found` |
| `worktree list` | `[--project P] [--refresh]` | `[Worktree {id, project, env, name, path, main, branch, detached?, locked?, prunable?, status:{upstream, ahead, behind, staged, unstaged, untracked?, conflicted, age_ms}, terminals:[{id, kind, harness?, agent_state?}]}]` | `project_not_found` |
| `worktree current` | — | `Worktree` | `not_in_worktree` |
| `worktree create <name>` | `[--project P] [--branch BRANCH \| --existing BRANCH] [--from REF] [--agent claude\|codex\|omp\|pi\|opencode\|copilot] [--prompt TEXT] [--focus]` | `{created, branch_created, base, fetched, worktree, agent_terminal?, persistence, focused}`; an existing checkout is reused (`created:false`) | `invalid_name`, `invalid_branch`, `path_exists`, `git_failed`, `timeout`, `harness_not_found`, `prompt_too_long`, `prompt_unencodable` |
| `worktree rename <worktree> [<name>]` | `[--icon <name\|U+XXXX\|path>] [--color <swatch\|#rrggbb>]` | updated worktree alias and/or icon and colour | `worktree_not_found`, `invalid_name` |
| `worktree move <worktree>` | `--group NAME \| --order N` | updated manual group assignment; `{}` for a place among the worktrees of the project, where 0 is the main checkout's | `worktree_not_found`, `group_not_found`, `is_main_worktree` |
| `group create <name>` | `[--project P] [--icon <name\|U+XXXX\|path>] [--color <swatch\|#rrggbb>]` | created manual group | `project_not_found`, `invalid_name` |
| `group rename <group> [<name>]` | `[--project P] [--icon <name\|U+XXXX\|path>] [--color <swatch\|#rrggbb>]` | updated manual group name and/or icon and colour | `group_not_found`, `invalid_name` |
| `group remove <group>` | `[--project P]` | removes folder, not worktrees; members become unassigned | `group_not_found` |
| `worktree remove <worktree>` | `[--force] [--delete-branch]` | `{removed, terminals_closed, branch, branch_deleted, branch_kept_reason?, warnings:[], leftover_path?}` | `is_main_worktree`, `locked_worktree`, `caller_inside`, `dirty_worktree`, `busy`, `git_failed` |
| `worktree.hide` (wire only; app "Remove from list", user 2026-12-15) | `{id, hidden=true}` | the `Worktree` record (`hidden`); its terminals end; git and disk untouched | `is_main_worktree`, `worktree_not_found` |
| `env list` | — | `[Env {id, name, kind:"native"\|"wsl"\|"server", state:"connected"\|"connecting"\|"away"\|"stopped", reason?, address?, shown, order?, icon?, color?}]` in rail order, then the hidden ones, then the distros that are not added. All of `env` is answered by the app (`app.ask`) | `not_available` (no app, or a core on a server) |
| `env add <address>` | `[--name N] [--timeout S=110]` | the new `Env`, once connected. It stays in the list when it was not | `bad_request`, `needs_user` (sign-in, fingerprint, changed identity; `wsl:<distro>`: only the user adds one), `not_connected`, `timeout` |
| `env edit <env>` | `[--name N] [--icon I] [--color C] [--address A]`, at least one | the `Env`; an empty name and `none` bring the default back | `env_not_found`, `ambiguous`, `bad_request` |
| `env remove <env>` | `[--uninstall] [--force] [--timeout S=110]` | `{removed, uninstalled}` | `busy` (terminals run there), `not_connected`, `needs_user`, `conflict`, `caller_inside`; `bad_request` for `--uninstall` of a distro |
| `env connect <env>` | `[--timeout S=110]` | the `Env`, once connected | as `env add`; `conflict` (hidden) |
| `env disconnect <env>` / `env hide <env>` | `[--force]` | the `Env` | `busy` (its terminals would end with the connection), `caller_inside` (hiding the caller's own) |
| `env show <env>` / `env move <env> <order>` | — | the `Env` | `env_not_found` |
| `files list [<dir>]` | `[--worktree W]` (the caller's when omitted, for every `files` and `changes` verb; paths are from its root) | `files.list` → `{entries:[{name, kind:"dir"\|"file"\|"other", ignored?}], more?}`: one folder, folders first, without `.git` | `path_not_found`, `bad_request` (out of the worktree) |
| `files find <text>` | `[--worktree W]` | `files.find` → `{paths, partial?}`, at most 100, the best first: tracked and new files by git, a bounded walk without it | — |
| `files open <path>` | `[--line N] [--focus] [--worktree W]` | `{}` from the app (`app.ask`), which shows the file | `path_not_found`, `not_available` |
| `changes list` | `[--against BRANCH] [--ignore-spacing] [--worktree W]` | `changes.list` → `{files:[{group:"staged"\|"unstaged"\|"branch", path, old_path?, kind, added?, removed?, endings?}], more?}` | `not_a_repo`, `bad_request` (no such branch) |
| `changes show [<path>…]` | `[--against BRANCH] [--ignore-spacing] [--context N] [--worktree W]` | `changes.list`, then `changes.diff` of what the paths name → `[{id:{group, path}, hunks, binary?, more?}]` | `bad_request` (nothing changed at a path), `not_a_repo` |
| `changes bases` | `[--worktree W]` | `changes.bases` → `{usual?, branches}` | `not_a_repo` |
| `changes stage <path>…` / `changes unstage <path>…` | `[--hunk N]… [--worktree W]` | `changes.stage` → `{}`; whole files or folders, `git add -A` / `git reset`; with `--hunk` blocks of one file (`changes.diff`, then `git apply --cached` of those lines); no file on disk changes; the status is refreshed first | `bad_request` (nothing changed at a path, or lines that cannot be taken alone), `conflict` (`stale_diff`: the file changed), `not_a_repo`, `git_failed` |
| `changes open [<path>]` | `[--against BRANCH] [--focus] [--worktree W]` | `{}` from the app (`app.ask`), which shows the changes | `not_a_repo`, `bad_request`, `not_available` |
| `changes comment <path>:<line>[-<last>] <text>…` (`note` and its kin still work) | `[--old] [--staged \| --against BRANCH] [--worktree W]` | `changes.note_add` → the note `{id, path, group, side, first, last, code, text, author, state, at}`; the core reads the lines. Through the app it is the user's `draft`; from an agent's terminal the agent's, from any other command "by a command", both `sent` and never part of the user's message | `bad_request` (no such lines, empty or too long text, 200 notes), `path_not_found`, `not_a_repo` |
| `changes comments` | `[--worktree W]` | `changes.notes` → `{notes:[…]}` by file and line, `at` where the lines are now, absent when gone | `not_a_repo` |
| `changes comment-edit <id> <text>…` / `changes comment-remove <id>` / `changes comment-done <id>` | `[--worktree W]` | `changes.note_edit` / `changes.note_remove` / `changes.note_mark` → `{}`; a command (an agent's or another) edits and removes its own only, and marks the user's `done` | `bad_request` (no such note), `conflict` (not the agent's) |
| `terminal new` | `[--worktree W \| --cwd DIR] [--title T] [--focus] [--program NAME \| -- argv…]` | `Terminal {id, title, env, project?, worktree?, cwd, kind, harness?, running, exit_code?, persistence, focused}` (no argv = shell) | `worktree_not_found`, `spawn_failed` |
| `terminal list` | `[--project P \| --worktree W]` | `[Terminal]` in tab order | — |
| `terminal send <t> <text>` | `[--no-enter] [--force]` | `{sent:bytes, taken?}`; bracketed paste if mode 2004, Enter 100 ms after the text reached the PTY (≥ 50 ms as the program sees it; 50 ms for delivery and scheduler jitter under load) . With Enter it waits while the user has an unfinished line in that terminal (at most 60 s; the app's own sends never wait) | `busy` (his line stayed unfinished; `--force` sends at once), `terminal_not_found`, `target_blocked` (needs `--force`), `not_running`, `input_overflow` |
| `terminal send-key <t> <key>…` | `[--force]` | `{sent:bytes}`; `ctrl+c`, `esc`, arrows, `enter`, `tab`, `backspace`, `pageup`/`pagedown`, `home`/`end`, `f1`…`f24`, one character, each with `ctrl+`/`alt+`/`shift+`; encoded by the terminal's modes (DECCKM, kitty, `modifyOtherKeys`, win32-input). An `enter` waits for the user's line as `terminal send` does | `terminal_not_found`, `bad_request` (no such key), `target_blocked`, `not_running`, `busy` |
| `terminal wait <t>` | `[--for TEXT] [--timeout S=110]` (at most 600) | `{terminal, reason?:"command"\|"idle"\|"exit"\|"text", exit_code?, signal?, timed_out}`; without `--for`: the end of the running command (shell integration: OSC 133) with its code, `idle` with the last code at an empty prompt, else the program's end; with `--for`: the text on the screen already or in later output, or the program's end | `terminal_not_found`, `not_running`, `bad_request` |
| `terminal read <t>` | `[--lines N=60, max 2000]` | `{terminal, cols, rows, alt_screen, cursor:[x,y], text}` from the daemon VT | `terminal_not_found` |
| `terminal rename <t> <name>` / `terminal move <t> <order>` | — | `{}`; an empty name brings the program's title back; the order counts within the worktree | `terminal_not_found` |
| `terminal close <t>` | `[--force]` | `{closed}` (kills the process tree, removes the tab) | `busy` (agent working/blocked, needs `--force`) |
| `agent spawn <harness>` | `[--worktree W \| --project P \| --cwd DIR] [--prompt TEXT \| --prompt-file F] [--title T] [--focus] [--quiet] [-- extra…]` | `{terminal:Terminal, harness, session_id?, prompt:"argv"\|"none", persistence}`; success = process started; `--quiet`: no notification when its turn is done | `harness_not_found`, `prompt_too_long`, `prompt_unencodable` |
| `agent list` | `[--project P \| --worktree W] [--state working\|blocked\|done\|idle]` | `[Agent {terminal, harness, app?, state, word?, kind?, msg?, since_ms, seq, completion_gen, seen_gen, last_reason?, seen, session_id?, quiet?, project, worktree}]` | — |
| `agent send <t> <text>` | `[--no-enter] [--force]` | as `terminal send`; target must be an agent | + `not_an_agent` |
| `agent output <t>` | `[--lines N]` | as `terminal read` | + `not_an_agent` |
| `agent wait <t>…` | `--until turn-end` (the only mode) `[--timeout S=110]` (at most 600; a larger value is cut to it) | `{terminal, state, reason?:"done"\|"error"\|"interrupted"\|"blocked"\|"exited", msg?, completion_gen, timed_out}`; conditions per [Status](#status-pipeline-and-lifecycle); first match wins; 110 s stays under Claude's 2-min Bash default; `timed_out` is a check-in, not a failure | `terminal_not_found` |
| `agent resume <t>` / `agent resume --all` | — | `<t>` → `terminal.resume` → `Terminal`; `--all` → `core.resume_all` → `{resumed:[t]}` (leaves safe mode) | `conflict` (running), `not_an_agent`, `worktree_not_found`, `busy` (its harness is being updated) |
| `agent update` / `agent update --check [<harness>…]` | — | `agent.versions` | — |
| `agent update <harness>…` / `agent update --all` | — | `agent.update`; when one was refused or failed, the error envelope also carries `result` | `busy` (an agent of it runs, or another update), `update_failed`, `timeout`, `harness_not_found` |
| `update check` | — | `{installed, state:"current"\|"newer"\|"unknown", newest?, checked_ms?, reason?}` from the app (`app.ask`); it installs nothing | `not_available`, `timeout` |
| `program list` | — | `[{name, icon?, color?}]` from the app (`app.ask`), in the order of the menu; no command, it may hold a token | `not_available` |
| `program add <name> -- <command>…` / `program edit <name>` / `program remove <name>` | `[--icon I] [--color C]`; edit: also `[--name NEW] [-- <command>…]`, one of them | `{name, icon?, color?}`, for `remove` `{removed}`; changes `[[programs]]` of `config.toml` and starts nothing; the user reads it in the window | `bad_request` (taken, not there, no command), `conflict` (the file has a mistake), `not_available` |
| `notify <text>` | `[--title T]` | `{shown:bool}`; app attention row tagged with the caller; no app → false | — |
| `errors` | `[--json] [--clear]` | plain text (not JSON): the kept errors of the environment's core and of the app, the latest first, each with the log lines around it. `--json` → `{errors:[{program, message, crash?, place?, count, first_ms, last_ms, build, system, log}]}`; `--clear` → `{cleared}`. Reads the state files, never starts a core; `--clear` goes through a running one | `internal` (a file cannot be read or written) |
| `skill` | — | guide text (not JSON); never contacts the daemon | — |
| `skill install` | `[--target claude\|agents]` | `skill.install` → `{targets:[{target, path, state}]}` for the caller's environment, the skill alone; both targets when omitted | `conflict` (target `modified`) |
| `skill remove` | `[--target claude\|agents]` | `skill.remove` → `{targets:[{target, path, state}]}` | `conflict` (target `modified`) |
| `core serve` | — | (daemon; internal) | — |
| `core connect` | — | (stdio⇄socket pump; autostarts) | exit 3 |
| `core keepalive` | — | (blocks until daemon EOF) | exit 3 |
| `core stop` | — | `{stopped, terminals}`; terminals marked Stopped (no auto-resume); management envelope | exit 3 if not running |
| `core restart` | `[--if-idle]` | `{restarted, terminals}` → `core.restart {if_idle}` via the management envelope, then autostarts the CLI's own build; terminals `Lost` and auto-resumed; `--if-idle` returns `busy` instead | `busy`; exit 3 if not running |
| `core status` | — | running: as `status.core` with `running:true`; no daemon: **exactly** `{"ok":true,"result":{"running":false}}`, exit 0, never autostarts | — |

Hidden internal: `zookeepr usage report-claude [--chain <b64 cmd>]`, the statusline reporter (D44, D48): reads stdin, forwards `rate_limits` to the daemon as `client:"reporter"`, prints the chained statusline. Not listed in `--help` or the skill guide. `zookeepr agent hooks remove`, for the uninstallers: takes the whole agent setup of the instance, session hooks and unedited skills, and its record, and names what it changed or could not change.

### Error codes

`bad_request`, `not_found` family (`project_not_found`, `worktree_not_found`, `group_not_found`, `terminal_not_found`, `not_in_worktree`, `not_in_project`), `ambiguous` (`hint` lists candidates), `conflict`, `busy`, `target_blocked`, `not_running`, `not_an_agent`, `not_a_repo`, `path_not_found`, `path_exists`, `invalid_name`, `invalid_branch`, `dirty_worktree`, `locked_worktree`, `is_main_worktree`, `caller_inside`, `git_missing`, `git_too_old`, `git_failed` (stderr ≤ 4 KiB in `message`), `harness_not_found`, `prompt_too_long`, `prompt_unencodable`, `spawn_failed`, `input_overflow`, `usage_disabled`, `update_failed`, `not_available`, `env_not_found`, `not_connected`, `needs_user`, `timeout` (with op id in `hint` for long operations), `proto_mismatch`, `breakaway_denied`, `internal`; client-side: `unavailable` (no daemon and autostart failed), `sandbox_denied` (`ENOENT`, `ECONNREFUSED`, `EACCES` or `EPERM` on connect inside a managed terminal, D43; exit 3; hint: re-run with escalated permissions).

### Examples

```sh
# "Create worktree login-fix in project app and start Claude with a prompt"
zookeepr worktree create login-fix --project app --agent claude \
  --prompt "Fix the login redirect bug and add a regression test; run cargo test."
# → {"ok":true,"result":{"created":true,"worktree":{"id":"w_5d1c9a07","path":"/home/u/src/app.worktrees/login-fix",…},
#     "agent_terminal":"t_7a01c3e2"}}

zookeepr agent wait t_7a01c3e2 --until turn-end      # repeat while timed_out:true
zookeepr agent output t_7a01c3e2 --lines 80
zookeepr agent send t_7a01c3e2 "Also cover the logout path."
zookeepr agent spawn codex --worktree app/login-fix --prompt "Review the diff on this branch."
zookeepr worktree remove app/login-fix                # refuses if dirty; branch kept
```

### From WSL and with the window closed

```mermaid
sequenceDiagram
  participant A as Agent in a WSL tab
  participant C as zookeepr CLI in WSL
  participant D as WSL core daemon
  participant G as git in WSL
  Note over D: app window closed, keepalive still holds the distro
  A->>C: zookeepr worktree create login-fix --agent claude --prompt TEXT
  C->>D: hello client=cli via ZOOKEEPR_SOCKET
  D-->>C: welcome
  C->>D: worktree.create
  D->>G: fetch origin main, 10 s best effort
  D->>G: worktree add -b login-fix ../app.worktrees/login-fix origin/main
  D->>D: spawn claude --session-id uuid with prompt argv
  D-->>C: ok, agent started, persistence durable
  C-->>A: JSON result, exit 0
  Note over D: next app attach sees new tabs via terminal.list after events.subscribe
```

If the daemon was autostarted by this CLI call, it first launches its own Windows-side keeper; without interop the result says `persistence:"degraded"`. No relay through Windows and no TCP; the CLI itself never uses interop. A Windows-tab agent does the same against `%LOCALAPPDATA%\zookeepr\run\core.sock`. Agents in Codex/Claude sandboxes may be denied `connect()`; they get `sandbox_denied` and the skill tells them to escalate.

---

## Usage

Orca parity plus manual reload (D48), run per environment daemon on that environment's credentials (D49), only token-free readings leave the daemon. Details and Orca file references: `research/usage-orca-parity.md`.

### Sources and priority

| Provider | 1st | 2nd | Never |
|---|---|---|---|
| Claude | live `rate_limits` from a launch-scoped statusline: `--settings '{"statusLine":{"type":"command","command":"<bin> usage report-claude [--chain <b64>]"}}'` on every launch and resume. zookeepr only chains a statusline from **user-scoped** settings (`~/.claude/settings.json`). If project or local settings in the repo define a statusLine, zookeepr does **not** inject `--settings` (it never runs repo-defined commands, D34) and Claude usage for that project falls back to polling. When the user-scoped settings define one, the reporter **chains** it: same stdin in, the user's command's stdout passed through (D48). Reporter: stdin ≤ 1 MiB, no `"rate_limits"` → no send; 15 s per-terminal throttle (stamp file `<h>/run/sl-<terminal>`, in the resolved run dir of the instance layout); `usage.claude_statusline` with 200 ms connect timeout, errors ignored | `GET https://api.anthropic.com/api/oauth/usage` with `Authorization: Bearer <claudeAiOauth.accessToken>` from `$CLAUDE_CONFIG_DIR`/`~/.claude/.credentials.json`, `anthropic-beta: oauth-2025-04-20`, 10 s. Skipped automatically while a statusline reading is < 5 min old; not sent when `expiresAt` is past (`stale_token`, "updates the next time Claude runs"). Maps `five_hour`, `seven_day`, every `limits[]` `weekly_scoped` | PTY `/usage` scraping, log token counting |
| Codex | `GET https://chatgpt.com/backend-api/wham/usage` (`Authorization`, `ChatGPT-Account-Id`, `OpenAI-Beta: codex-1`, `originator: zookeepr`) when `auth.json` has a ChatGPT token with `exp > now+60 s` and no `profile`/custom `chatgpt_base_url` override. Windows classified by duration (300/10080 min), plus monthly `individual_limit`. Expired, keyring-only or overridden credentials → `stale_token`/`unavailable` ("updates the next time Codex runs") | — (deliberately no `codex app-server`: it may refresh tokens, which D51 forbids; D48) | `codex app-server`, rollout `rate_limits` |
| Copilot | the Copilot CLI itself: `copilot --headless --stdio` (1.0.82 or later, the version the user gets, 30 s), requests `account.getQuota` for each account it is signed in to, then `account.getCurrentAuth` | `gh api --hostname <host> /copilot_internal/user` (8 s, `GH_HOST` unset) when `.login` matches the Copilot CLI login; then its `copilot-user-cache.json` (same login/host, < 7 days, reset in future) | `account.getAllUsers` (answers with tokens) |

Buckets: Claude 5h/weekly/model-weekly; Codex 5h/weekly/monthly; Copilot `AIC` (headline), `Chat`, `Completions` (unlimited or entitlement 0 → no bucket). Copilot's other accounts are in `others`; where nothing can be read, `message` says why.

### Scheduler and triggers (D50)

A poll's answer replaces the held windows, lower or not (usage can go down inside a window: a limit reset). A status
line may only raise a value while Claude can be polled.

**Automatic predicate.** An automatic network fetch for provider *p* happens only when **all** hold: `usage.<p>.enabled` (and `usage.claude.poll` for the Claude OAuth source), an app connection whose `app.view` is `visible && focused` with **this env selected**, and *p* is not inside a backoff/`Retry-After`/auth hold. Polling is on by default (D50): there is no master switch, no `usage.network` and no disclosure notice. The watch is connection-scoped: app EOF or `visible/focused:false` clears it and drops the timer.

| Trigger | Behaviour |
|---|---|
| daemon start | load `usage.json`; no network |
| predicate becomes true | after 1 s fetch providers without readings; then fetch where last check ≥ 5 min or a retry is due |
| credential file signature (len, mtime) changed | invalidate the cached reading for that provider, reset backoff and auth hold; fetch **only if the predicate holds** (else at the next time it does) |
| regular | every 15 min while the predicate holds; no timer otherwise |
| failure | per provider 30 s × 2^(n−1) up to 15 min; never before `Retry-After` (≤ 24 h); none for `missing_scope`, `no_subscription`, `unavailable` |
| statusline post | ingested anytime (local, free); what a terminal only repeats is nothing new; it raises values, and a lower one asks for one poll, 30 s after the last request at the earliest (DECISIONS "The provider's answer is the usage") |
| manual (↻, palette `usage.refresh`; no CLI verb) | always allowed: bypasses the visible/focused watch, **not** the provider switches (→ `usage_disabled`), the ≥ 30 s per-provider minimum (inside → re-read local sources, return `throttled:[{provider,until_ms,reason}]`) or `Retry-After`; joins an in-flight fetch; one send per held token after a 401 |

### Display spec

For each selected-environment account, show its provider icon and the percentage of its most constrained window. When space permits, show a short line such as `5h 42% · wk 18%` instead. Clicking a provider's icon opens a popover of that provider alone: account, every window with its reset time and a bar, last update and ↻ reload; another icon switches to it, the same one closes it. Warn at ≥ 80 %, critical at ≥ 90 %. Errors hide the value and explain the reason in the tooltip. Keep-through-error: 30 min, or 24 h for `rate_limited`/`stale_token`; `unavailable`/signed-out clears. Never substitute another environment's readings. Countdown updates run only while visible and focused (D49–D51).

### Data structs (`zookeepr-proto::usage`)

```rust
pub enum Provider { Claude, Codex, Copilot }
pub enum Source { ClaudeStatusline, ClaudeOAuth, CodexHttp, CopilotCli, CopilotGh, CopilotCache }
pub enum Status { Fetching, Ok, Error, Unavailable }
pub enum Failure { MissingCredentials, StaleToken, MissingScope, NoSubscription, RateLimited,
                   Network, Server, Parse, CliUnavailable, Unavailable }
pub enum WinKind { FiveHour, Weekly, Monthly, ModelWeekly(Box<str>), Bucket(Box<str>) }
pub struct Window { pub kind: WinKind, pub used_pct: f32, pub window_min: u32, pub resets_at_ms: Option<i64> }
pub struct AccountKey(pub Box<str>);   // Claude accountUuid, Codex account_id, Copilot "host:login"
pub struct Reading {
    pub provider: Provider, pub env: EnvId, pub account: Option<AccountKey>,
    pub account_label: Option<Box<str>>, pub plan: Option<Box<str>>, pub windows: Vec<Window>,
    pub status: Status, pub failure: Option<Failure>, pub message: Option<Box<str>>, pub source: Source,
    pub observed_at_ms: i64, pub checked_at_ms: i64, pub retry_at_ms: Option<i64>,
}
// daemon-private, never serialized: ProviderSlot { reading, in_flight, fail_streak, last_manual_send_ms,
//   cred_sig: Option<(u64, i64)>, hold: Option<AuthHold { token_fp: [u8;32] /*HMAC, per-process key*/, strikes, manual_retry_used }> }
```

### Security and ToS risk handling (D51)

- Tokens are read per request into `Zeroizing<String>`, never refreshed, stored, logged or sent to the app. Destinations are `const` hosts (`api.anthropic.com`, `chatgpt.com`); `gh` does its own auth. `ureq` 3 with `rustls` + **ring** (`rustls-no-provider`, platform verifier), `max_redirects(0)`, 10 s timeout, 256 KiB body cap, env `HTTPS_PROXY`, `User-Agent: zookeepr/<ver>`.
- Credential roots and the reporter's stamp files (`<state>/run/sl-<terminal>`, never a shared `$TMPDIR`) come from the resolved instance layout (D52). In isolated mode (`ZOOKEEPR_HOME` set) providers read fixture roots under `<h>/providers/` and outbound usage calls are off unless `ZOOKEEPR_ALLOW_NETWORK=1` is set for a manual dev run.
- Anthropic's endpoint is undocumented, per-IP throttled (observed `Retry-After` 257–2202 s) and Anthropic's terms forbid third parties intermediating Claude.ai credentials; local read-only use is grey. Mitigations: statusline first, skip poll while fresh, one watched poller, Retry-After binding even for manual reload, 3-strike auth hold, per-provider off switches. If the honest User-Agent is rejected, fall back to statusline-only for Claude rather than impersonate .

---

## Configuration & persistence

### Paths

| Item | Linux native | WSL distro | Windows | `ZOOKEEPR_HOME=<h>` |
|---|---|---|---|---|
| `config.toml` (app) | `$XDG_CONFIG_HOME/zookeepr/` | — | `%APPDATA%\zookeepr\` | `<h>/config/` |
| `ui.json`, `app-errors.json`, `app.lock`, `envs/native.json`, `envs/wsl-<hash8>.json`, `envs/ssh-<key>.json`, `app.log` | `$XDG_STATE_HOME/zookeepr/` | — | `%LOCALAPPDATA%\zookeepr\` | `<h>/state/` |
| `workspace.json` (+`.bak`), `core.json` (+`.bak`), `usage.json`, `errors.json`, `notes.json`, `setup.json`, `core.log` (5 MiB, 1 rotation), `core.lock`, `spawn.lock`, `errors.lock`, `bin/` (the terminals' `zookeepr`, §Upgrades) | `$XDG_STATE_HOME/zookeepr/` | same, inside the distro | `%LOCALAPPDATA%\zookeepr\` | `<h>/state/` |
| `core.sock`, reporter stamps `sl-<terminal>` | `$ZOOKEEPR_SOCKET` › `$XDG_RUNTIME_DIR/zookeepr/` (owned by us, 0700, **not under `/mnt/wslg`**) › `$XDG_STATE_HOME/zookeepr/run/` (owner-checked 0700); a running core or PTY holder keeps the instance in the run dir it was started with (`core.json.run_dir`) | same rule; anything under `/mnt/wslg` is rejected even if owner/mode checks pass (D45) | `%LOCALAPPDATA%\zookeepr\run\` | `<h>/run/` |
| versioned core | `$XDG_DATA_HOME/zookeepr/core/<ver>-<hash8>/` | `~/.local/share/zookeepr/core/<ver>-<hash8>/` + `bin/zookeepr` link (D54) | `%LOCALAPPDATA%\zookeepr\core\<ver>-<hash8>\` | `<h>/core/` (WSL: `$HOME/.zookeepr-home/<hash8 of full Windows path>/core/`) |
| skill stubs (D47) | `~/.claude/skills/zookeepr/`, `~/.agents/skills/zookeepr/` | same, distro home | `%USERPROFILE%\.claude\…`, `%USERPROFILE%\.agents\…` | `<h>/skills/{claude,agents}/` |
| provider credential roots (D49) | `~/.claude`, `$CODEX_HOME`/`~/.codex`, `gh`/Copilot dirs | same, distro home | `%USERPROFILE%\…` | `<h>/providers/` fixtures |
| systemd unit | `zookeepr-core-<instance8>-<ver>-<hash8>` | same | — | `<instance8>` = hash of `<h>` |

`ZOOKEEPR_HOME` resolves **one instance layout**, defined once as pure functions in `zookeepr-proto::layout` (inputs: env-var values and OS facts; no I/O) and used by every process (app, CLI, daemon, bridge, keeper, reporter): state, sockets, systemd unit name, WSL deploy dir, skill roots, reporter stamps and provider credential roots (D52). In isolated mode, real-home harness discovery and outbound usage calls are off unless explicitly enabled (`ZOOKEEPR_ALLOW_NETWORK=1`, `ZOOKEEPR_ALLOW_REAL_HOME=1`) for a manual dev run; automated tests never set them. A sentinel test runs a full daemon with two isolated homes (incl. two same-basename Windows homes) and asserts nothing outside them is read or written.

Sockets never on drvfs. The socket path must be **at most 106 encoded bytes plus the terminating NUL** (UTF-8; a conservative margin under `uds_windows =1.2.1`'s ≥ 108 rejection, so the measured limit is 107 bytes); longer paths fail loudly at resolution. On Windows the longest supported `%LOCALAPPDATA%` is **84 bytes** (83 under the margin; standard layout: user name ≤ 61 bytes, 60 under the margin), because `\zookeepr\run\core.sock` adds 23. `envs/` filenames never contain the logical id (`:` is invalid on Windows): `native.json`, or `wsl-<hash8 of the registration GUID, else of the name>.json`, with the logical id `wsl:<distro>` and last-known name stored inside. Paths stored in their own environment's syntax (D53).

### `config.toml` (all keys, defaults shown)

```toml
# Read by zookeepr-app; a save applies at once while a window is open (its folders are watched), else on the
# next window focus, and via "Reload config".
# Daemon-relevant keys are pushed to every core with core.settings (D9).

[terminal]
font_size = 13                     # px (JetBrains Mono, bundled and fixed); cell 8 × 17 px at 13 px
line_height = 1.0                  # × the font's natural line height (Ghostty/Herdr rule), 0.8–2.0
scrollback_lines = 10000           # D23 (enforced in the daemon)
scrollback_max_bytes = 8388608     # 8 MiB, D23

[shell]
windows = "auto"                   # auto = pwsh 7, else Windows PowerShell (D24); or a path
unix = "auto"                      # auto = login shell from passwd (D24); or a path

[shell_integration]                # D21
enabled = true                     # the one global switch

[environments]
hidden = []                        # env ids not shown; docker-desktop* always hidden (D37)

[[programs]]                       # none by default: own entries of the new-tab menu and the palette (AC-CONFIG-17, AC-TABS-29)
name = "lazygit"
command = "lazygit"                # a line split without a shell, or a list: ["npm", "run", "dev"]

[resume]
enabled = true                     # D41
max_parallel_agents = 2            # D41
harness_hooks = true               # User decisions 2026-12-19: false = no session hooks, whatever is set up

[agents]
codex_no_daemon = "auto"           # D40: "auto" probes `codex --help`; true | false
check_updates = true               # User decisions 2026-12-22: ask the harnesses' publishers daily for their newest version
update_before_resume = "ask"       # User decisions 2026-12-22: "ask" | "always" | "never": update an outdated harness before its lost sessions resume

[app]
start_at_login = false             # D12: background tray client at login
check_updates = true               # D55: ask GitHub for a newer zookeepr at the start and every hour

[notify]
show = "zookeepr"                  # user, 2026-12-30: "zookeepr" | "system" | "sound" | "off"
asks = true                        # which of them (user, 2026-12-29); also done, failed, commands
sound_asks = "owl"                 # also sound_done, sound_failed, and sound_volume for all

[usage]                            # D48–D51
show_remaining = false             # used % by default
[usage.claude]
enabled = true
poll = true                        # OAuth endpoint
statusline = true                  # --settings injection (chained)
[usage.codex]
enabled = true
[usage.copilot]
enabled = true

[ui]
reduce_motion = false              # D27: also honour OS reduced-motion setting

[keys]                             # action id = chord | "none" (D29), e.g. "tab.close" = "none";
                                   # Pi on Linux: rebind "palette.open" and "session.goto" as needed

[log]
level = "info"                     # app.log only; overridden by ZOOKEEPR_LOG
```

A wrong value falls back alone, to the one in force before; it and an unknown key show in a banner (AC-CONFIG-01, 02). Missing keys default (`#[serde(default)]`). A file that is unusable at the app's start sends nothing to the cores (AC-CONFIG-03). The app writes a commented template once on first run. After that only the settings page writes to the file, one key at a time, everything else in it kept to the byte (AC-CONFIG-08, 09).

### State shapes

```jsonc
// workspace.json (per env, daemon-owned, D52)
{ "version": 3, "env": "wsl:Ubuntu",
  "projects": [ { "id": "p_9f0c11aa", "name": "app", "alias": "My app", "root": "/home/u/src/app", "kind": "git", "order": 0,
                  "groups": [ { "name": "Features" } ],
                  "worktrees": [ { "path": "/home/u/src/app.worktrees/login-fix", "alias": "Login rework", "group": "Features",
                                   "tab_order": ["t_7a01c3e2", "t_0b2f6c1e"] } ] } ],
  "terminals": [ { "id": "t_7a01c3e2", "worktree": "/home/u/src/app.worktrees/login-fix",
                   "kind": { "type": "agent", "harness": "claude", "session_id": "550e8400-…" },
                   "argv": ["claude", "--session-id", "550e8400-…"], "start_cwd": "/home/u/src/app.worktrees/login-fix",
                   "last_cwd": null, "title_user": null, "size": [130, 48],
                   "state": { "type": "running" }, "pid_start": [31337, 1765612340000], "retry": null,
                   "status": { "word": "blocked", "kind": "permission", "msg": "approve Bash: cargo test",
                               "seq": 41, "completion_gen": 3, "seen_gen": 2, "last_reason": "blocked",
                               "since_ms": 1765612345123 },
                   "created_by": { "type": "cli", "caller": "t_0b2f6c1e" } } ] }

// core.json (per env, daemon-owned)
{ "version": 1, "pid": 4242, "build": "0.4.0+1a2b3c4d", "proto": 4, "started_ms": 1765612300000,
  "boot_id": "0b5c…", "boot_time_ms": 1765500000000, "clean_exit": false, "unclean_starts_ms": [1765612000000],
  "run_dir": "/run/user/1000/zookeepr",
  "settings": { "shell": "auto", "scrollback_lines": 10000, "resume": { "enabled": true, "max_parallel_agents": 2 },
                "shell_integration": true,
                "agents": { "codex_no_daemon": "auto", "check_updates": true, "update_before_resume": "ask" },
                "usage": { "claude": { "poll": true } } },
  "display": { "fg": "#d0d0d0", "bg": "#000000", "cursor": "#d0d0d0", "cell": [8, 17], "grid": [130, 48] } }

// ui.json (app, D9)
{ "version": 3, "window": { "x": 120, "y": 80, "w": 1280, "h": 800, "maximized": false },
  "panel": { "width": 220, "visible": true, "agents_collapsed": false, "attention_height": null, "agents_height": null },
  "files": { "width": 320, "visible": true, "side": "changes", "split": false, "open": { "wsl:Ubuntu": { "w_5d1c9a07": ["src"] } } },
  "env_order": ["native", "wsl:Ubuntu", "wsl:Arch"], "selected_env": "wsl:Ubuntu",
  "selection": { "wsl:Ubuntu": { "project": "p_9f0c11aa", "worktree": "w_5d1c9a07",
                                 "tab_per_worktree": { "w_5d1c9a07": "t_7a01c3e2" } } },
  "collapsed_projects": ["p_1c2d3e4f"],
  "zoom": 0, "terminal_zoom": 0, "last_new_tab_kind": "claude",
  "updates": { "offer": { "version": "0.4.1", "in_short": ["…"] }, "seen": "0.4.0" } }
```

`envs/wsl-<hash8>.json` (app): `{ "version": 1, "env": "wsl:Ubuntu", "name": "Ubuntu", "guid": "{…}", "saved_ms": …, "had_live_agents": true, "projects": […], "agents": […] }`.

### State files

Every file zookeepr writes and reads back as state. The versions and the pure load rules are `zookeepr_proto::statefile`, used by the core's store and the app's; each side does its own IO. Paths are those of [Paths](#paths), the same on every platform. Each has a fixture per version (`crates/zookeepr/tests/fixtures/state/`, `crates/zookeepr-app/tests/fixtures/state/`).

| File | Version | Written by → read by | An older build meets a newer file | A newer build meets an older file |
|---|---|---|---|---|
| `workspace.json` (+`.bak`) | 3 | core → core | the core refuses to start; both files untouched | the ladder (1 → 2 → 3) migrates it and publishes it, the old bytes in `.bak` |
| `core.json` (+`.bak`) | 1 | core → next core | refuses to start on a higher version or unknown value; unknown top-level keys (another feature's) are carried over, and under `settings` and `display` a push replaces only what it changes: keys and words this build does not know stay, at any depth | ladder |
| `usage.json` (+`.bak`) | 1 | core → next core | starts without readings and never writes the file | ladder |
| `agent-versions.json` (+`.bak`) | 2 | core → next core | starts without answers, keeps new ones in memory and never writes the file | ladder (1 → 2: no installed versions and no running updaters known) |
| `setup.json` | 1 | core → next core | the page shows the state and offers nothing; every change is refused (`conflict`), and the start writes nothing | ladder |
| `resume/programs/<terminal>.json` | 1 (none: 1) | core → the same core, or one adopting the terminal | not read and not replaced: that run keeps its records in memory; the start sweep removes it once no record names the terminal | ladder |
| `<default state dir>/hooks/<instance8>.json` | 1 (none: 1) | core → every instance of the user, of any build | counts as keeping every config dir while its `home` exists (every version keeps `home`); the same instance's older build does not write over it; that instance's own opt-out removes it, or keeps in it the dirs it could not change | ladder |
| `<run>/h-<key>.json` | 1 (none: 1) | the core that starts a holder → the holder and every later core | reads `token`, which never changes, and ignores the rest; never rewrites | the same |
| `errors.json` (+`.bak`) | 1 | core → core, `zookeepr errors` | keeps new errors in the log only and never writes the file; `zookeepr errors` says it cannot read it | ladder |
| `app-errors.json` (+`.bak`) | 1 | app (in a distro: its core, for the app) → app, `zookeepr errors` | as `errors.json` | ladder |
| `notes.json` (+`.bak`) | 1 | core → next core | starts without notes and says so in the error list; the file is left as it is until a note is written, then kept beside the new one | ladder |
| `tabs.json` (+`.bak`) | 1 | core → next core | starts without closed tabs and typed options and says so in the error list; the file is left as it is until one of them changes, then kept beside the new one | ladder |
| `clones.json` (+`.bak`) | 1 | core → next core | clones all the same, keeps its notes in memory and never writes the file | ladder |
| `marks.json` (+`.bak`) | 1 | core → next core | starts without pins, the icons and colours of worktrees and tabs, the names of the user's own programs in them and the harness folders their agents were started with, and says so in the error list; the file is left as it is until one of them changes, then kept beside the new one | ladder |
| `ui.json` (+`.bak`) | 11 | app → app | runs on defaults and never saves | the ladder migrates it in memory; the next save writes it, the old bytes in `.bak` |
| `envs/native.json`, `envs/wsl-<hash8>.json`, `envs/ssh-<key>.json` (+`.bak`) | 2 | app → app | draws nothing cached for that environment and never saves it | as `ui.json` |

**A newer file** has a higher `version`, or, at the reader's own version, an enum value the reader does not have, or a key or value that reading it and writing it back would drop. It is never renamed, rewritten or replaced with defaults, as the primary or as the `.bak`, but for the files beside `workspace.json` that the user's own changes go into (`tabs.json`, `marks.json`, `notes.json`): the core runs without what they hold, so the first change moves the file and its `.bak` aside as `<file>.corrupt-<unix>`, bytes unchanged, and writes a new one (`Writer::over_unread`). Refusing rather than carrying unknown records along is what loses nothing when two builds take turns: a build that cannot interpret a record would still prune, reorder or reconcile the records around it. So **every change of what a file holds raises its version**, adds the ladder rung and a new fixture, and leaves the old fixtures; the unknown-value and unknown-key rules only catch a change that forgot to.

Other files zookeepr writes and reads back carry no state across builds, so they have no version:

| File | What different builds do with it |
|---|---|
| `resume/<terminal>-<nonce>.json` (launch file, 0600) | written by a core, read once and removed by the `__resume` helper of the same executable |
| `core.lock`, `spawn.lock`, `app.lock`, `hooks/lock` | OS locks; the contents are not read |
| `sl-<terminal>` stamps | only their mtime |
| `core/<ver>-<hash8>/` (the binary and shell-integration scripts), WSL `bin/zookeepr` | one directory per build; no build rewrites another's |
| skill stubs (`SKILL.md`: `v1` marker and digest) | an unedited stub of another build reads as outdated; the start of a core whose user set it up, or an install, replaces it with the running build's; an edited one is never touched |
| harness hook entries, `zookeepr-session.ts`, OpenCode's `zookeepr-session/tui.js` and Copilot's `hooks/zookeepr-session.json` | each build writes its own form at start where the agent is set up; only our entry is replaced, the rest of the user's file is kept |
| `zookeepr-toast.png`, `zookeepr.desktop` / `zookeepr.run`, `HKCU` `Run` and `AppUserModelId` values | rewritten to the running build's |
| `config.toml` | the user's; the app writes the template once, then only the key changed on its settings page; unknown keys show in a banner |

Logs and `files/` copies are written and never read back by zookeepr.

### Atomic writes (D53)

Timing: lifecycle/resume-relevant writes are synchronous ([write discipline](#persistence-and-auto-resume-d41)); cosmetic changes are debounced 300–500 ms, but titles, statuses and activity in `envs/*.json` and the messages of working agents in `workspace.json` up to 60 s; `usage.json` 5 min; everything flushes on clean exit. The app writes `ui.json` and `envs/*.json` off its UI thread, each file by one writer at a time.

Publication procedure (the canonical file always exists):

1. `create_new <file>.tmp.<pid>` in the same directory → write → `sync_all`.
2. **Copy** the current file to `<file>.bak` (temp + fsync + rename of the backup itself); the current file is never removed or renamed away.
3. Replace: Unix `rename(tmp, file)` (atomic over the existing destination) followed by an fsync of the parent directory; Windows `std::fs::rename` (a superseding `MoveFileExW(MOVEFILE_REPLACE_EXISTING)`, POSIX-semantics `FileRenameInfoEx` when the destination is open), retried every 5 ms for up to 40 attempts on `ERROR_ACCESS_DENIED` / `ERROR_SHARING_VIOLATION` (another process, typically an antivirus scan, holds the temp or the destination without `FILE_SHARE_DELETE`). Not `ReplaceFileW`: while it replaces, readers opening the name get `ERROR_FILE_NOT_FOUND` or `ERROR_SHARING_VIOLATION`. The core's store and the app's (`ui.json`, `envs/`) share the retry (`zookeepr_proto::atomic`).
4. On any failure the temp file is deleted.

Load: a **missing** or unparsable primary → recover from `.bak` (a populated workspace is never mistaken for a new install when `.bak` exists); if the primary was unparsable it is first renamed to `<file>.corrupt-<unix>` (quarantined, never overwritten); both unusable → start empty and log loudly. A newer file ([State files](#state-files)) is refused instead. `version` bump → one-shot migration ladder. Fault injection at each step is part of the store tests.

---

## Build, CI, packaging, dev setup

### Toolchain pins

| Item | Pin | Where |
|---|---|---|
| Rust | 1.100.1, edition 2024 (D16) | `rust-toolchain.toml` (components rustfmt, clippy; targets gnu, musl, msvc) |
| libghostty-vt | 1.1.0 source + deps tarballs, Windows GNU zip; sha256 (+ minisign when available) | `justfile fetch` → `third_party/` |
| Zig | **0.17.1** (confirmed by S1; Linux builds only, no Zig on Windows) | CI env `ZIG_VERSION`, `AGENTS.md` |
| GPUI | `gpui = "=0.3.0"` and `gpui_platform = { version = "=0.3.0", features = ["x11", "wayland"] }` (the published crate enables neither Linux backend by default) (D25) | `Cargo.toml` |
| ConPTY | `Microsoft.Windows.Console.ConPTY` **1.25.261221001** (D20), sha256 | `justfile fetch` |
| Fonts | exact upstream files + sha256; Symbols NF ≥ v3.5.1 | `assets/fonts/`, `licenses/` |
| Key crates | `rustix`, `windows-sys`, `uds_windows =1.2.1`, `ureq 3` + `rustls 0.23` (aws-lc-rs), `serde`, `serde_json`, `toml`, `clap`, `tracing`, `ttf-parser` | `Cargo.lock`, `--locked` |
| Mutation testing (D18a) | `cargo-mutants` 27.1.0 and `cargo-nextest` 0.9.154 (M0.B10 pins), installed with `cargo install --locked <crate>@=<pin>`; the tiny `mutants` crate (≥ 0.0.3) for `#[mutants::skip]` | `justfile` (`CARGO_MUTANTS_VERSION`, `NEXTEST_VERSION`), `DECISIONS.md`, `Cargo.lock` |

Release profile: `lto = "fat"`, `codegen-units = 1`, `strip = true`, `panic = "unwind"`; `[profile.dev.package."*"] opt-level = 2`; never `target-cpu=native` (D18). Windows `+crt-static`.

### Linux build

`just fetch` → `cargo build --release -p zookeepr-app` (glibc; release builds run inside a pinned Ubuntu 22.04 container so the glibc 2.35 baseline holds, D3, D18) and `cargo build --release --target x86_64-unknown-linux-musl -p zookeepr` (mandatory fully static on Linux; `CC_x86_64_unknown_linux_musl` = `zig cc` wrapper). `just dev` runs the app under WSLg with `ZOOKEEPR_HOME=$PWD/.dev-home`.

### Windows build (D17)

Native MSVC on the Windows side, driven from WSL (D17). Rust MSVC toolchain + Visual Studio 2026 Build Tools 18.x (`Microsoft.VisualStudio.BuildTools`: the VC tools workload and the Windows 11 SDK 26100 component, which provides `fxc.exe` for GPUI's D3D11 shaders; located with `vswhere`, never by a year-named path). `just win` does, in order:

1. **Preflight** (`just win-preflight`): through `/mnt/c/Windows/System32/cmd.exe` (absolute path: `appendWindowsPath` may be off) check that `cargo`, `rustup` (with `1.100.1-x86_64-pc-windows-msvc`), `just`, `git`, the Windows SDK and `fxc.exe` (via `vswhere` + the SDK bin dir), and `pwsh` 7 (needed by `install.ps1` tests) resolve **on the Windows side**; print exactly what is missing.
2. **Sync**: the Windows-side clone `C:\dev\zookeepr` (never built through `\\wsl$`, `/mnt/c` or a `\\wsl.localhost` clone) is updated to the **current WSL revision** through a bare remote created once from WSL (`git init --bare -b wip/win-sync /mnt/c/dev/zookeepr.git`, `git remote add win /mnt/c/dev/zookeepr.git`, first push, then `git clone C:\dev\zookeepr.git C:\dev\zookeepr` on Windows): `git push win <sha>:refs/heads/wip/win-sync` (the current `HEAD`, or a temporary commit holding uncommitted WSL changes), then `git -C C:\dev\zookeepr fetch origin` and `git -C C:\dev\zookeepr checkout --force <sha>` via `cmd.exe`. Files are never copied.
3. **Linux artifact**: build `linux/zookeepr` (musl, static) in WSL and copy it to `C:\dev\zookeepr\target\stage\linux\zookeepr`, because the Windows zip and the WSL deploy need it and MSVC can't build it.
4. **Build**: `cmd.exe /c "cd /d C:\dev\zookeepr && just build-win"`; the `build-win` recipe (defined in the justfile, Windows-only) runs `just fetch` on the Windows side (ghostty zip, ConPTY nupkg), `cargo build --release --target x86_64-pc-windows-msvc`, and stages `zookeepr-app.exe`, `zookeepr.exe`, `ghostty-vt.dll`, `conpty\`, `linux\zookeepr` into `%LOCALAPPDATA%\zookeepr-dev\`.
5. **Launch** with a dev `ZOOKEEPR_HOME` (whose WSL instance root is hashed from its full path, D52).

`just win-check` = `cargo xwin clippy --target x86_64-pc-windows-msvc` for fast checks only (D17); xwin release builds would need a version-matched `GPUI_SHADERS_DIR` and are not used.

### Recipes (`justfile`)

The **one canonical recipe table**: every `just` recipe, what it does and the ROADMAP task that creates it. Other docs name recipes but never assign an owner; a later task that extends a recipe says so in its own text. `ci-lint` fails when a recipe used by a workflow is missing here.

| Recipe | Does | Owner |
|---|---|---|
| `fetch` | libghostty-vt source + deps tarballs, Windows zip, ConPTY nupkg into `third_party/`, every SHA-256 pinned; fails on a wrong hash | M0.B4 |
| `fetch-selftest` | proves `fetch` rejects a tampered artifact (AC-BUILD-04) | M0.B4 |
| `dev`, `build`, `test`, `lint` | run the app under WSLg with `ZOOKEEPR_HOME=$PWD/.dev-home`; workspace build; `cargo test --locked --workspace`; fmt + clippy `-D warnings` | M0.B4 |
| `win-preflight`, `win`, `build-win`, `win-check` | Windows-side toolchain check; sync + build + stage + launch (D17); the Windows-only MSVC build; `cargo xwin clippy` | M0.B4 |
| `wslg-soft` | llvmpipe run: `LIBGL_ALWAYS_SOFTWARE=1 VK_LOADER_DRIVERS_DISABLE='*'` | M0.B4 |
| `bindgen` | regenerate the committed `bindings_*.rs` (maintainer-only, needs libclang); the Linux file is committed by M0.B5a, the Windows file by M0.B5b | M0.B4 |
| `perf`, `perf-win` | run the `#[ignore]` `perf_budgets` and `perf_parse` targets in release mode on Linux, and on the Windows side through the `win` sync; the spikes (S1, S3, S5), M1.X2 and M5.X5 add the measurements, results go to `docs/perf.md` or the spike docs | M0.B4 |
| `perf-budget` | every row of the budget table on the release build with PLAN's statistics, the code-property rows first; writes the dated report `docs/perf/<date>-<platform>.md` (AC-BUD-22), fails on a failed row | M5.X5 |
| `notices`, `notices-check`, `licenses-check` | regenerate `THIRD-PARTY-NOTICES`; fail when `Cargo.lock` changed without it; licence texts and hashes present and matching (LIC rules; M4.O1 adds the Orca rule, M5.B3 the final set) | M0.B7 |
| `boundary-check` | the `cargo tree` rules (app ↛ `zookeepr`, proto has no I/O/ghostty/`ureq`, only `zookeepr-vt` uses `ghostty-vt-sys`); M1.X7 adds the testkit rule | M0.B6 |
| `ci-lint` | workflow-shape lints for `ci.yml` and later workflows; rules added by M0.B10 (`mutants-pr-shape`), M1.B1 (the E2E jobs), M2.X2 (`mutants-weekly-shape`), M5.X6 (`release-mutation-gate`) | M0.B6 |
| `mutants-diff` | the PR gate, here: `cargo mutants --in-diff` on the working tree's changes in `ci/mutants-critical.txt` | M0.B10 |
| `mutants-file` | every mutant of the given files | alpha 7 |
| `mutants`, `mutants-report`, `mutants-skips-check`, `mutants-scope-check`, `mutants-filter-check`, `mutants-canary` | full local run, the 90 % report, the skip-reason grep, the scope and filter checks, the seeded-mutant fixture | M2.X2 |
| `test-unit`, `test-int`, `e2e`, `e2e-build`, `e2e-acs`, `e2e-artifacts` | the test entry points of `testing/E2E.md` §6 | M1.X7 |
| `no-test-hooks` | fails if a release build or source tree contains any name in `ci/test-hook-names.txt` (all `ZOOKEEPR_TEST_` names, the `test-hooks` and `ui-test` features, `--fixture`, `test.clock`, `test.release`, `test.screen_dump`, `--e2e-control`, `test/bootstrap.toml`); AC-ENV-18, AC-BUILD-19 and `release.yml` all run it | M1.X7 |
| `win-test-int`, `win-e2e` | the Windows-side int and E2E runs through the `win` sync | M1.B1 |
| `e2e-coverage`, `ui-coverage` | the traceability lints for journeys and UI criteria | M2.X5 |
| `git-fixtures-record` | re-record the INT-06 porcelain fixtures with the current git | M2.X1 |
| `e2e-wsl` | the WSL1 journeys on `windows-2025` (fresh WSL1 distros; nightly and on WSL-relevant PRs); the WSL2-only tests run locally (`just win-e2e-wsl2`, DECISIONS 2026-12-17) | M3.B2 |
| `ui-test`, `ui-shots`, `ui-report`, `ui-golden-update`, `ui-golden-approve`, `ui-acs`, `ui-soft-vk`, `ui-soft-gl` | the UI test harness of `ui/TEST-PLAN.md` §6 (`ui-test` runs `ui-coverage` once M2.X5 adds it); `ui-golden-approve` is user-only | M1.U0 |
| `icons-check` | icon assets present, sizes and 16 px hand-drawn sources (PKG rules) | M5.B5 |
| `dist` | build the release archives (what `release.yml` runs) | M5.B1 |

### CI matrix (D18)

Hosted `ubuntu-22.04` runners retire on 2027-04-17, so every Linux job runs on `ubuntu-24.04`; the glibc artifact is built **inside a pinned Ubuntu 22.04 container** (image digest pinned) so the runtime baseline stays glibc 2.35 (D3, D18).

| Job | Runner | Steps |
|---|---|---|
| `deny` | ubuntu-24.04 | `cargo deny check` (advisories, licenses, bans, sources) |
| `linux` | ubuntu-24.04, container `ubuntu:22.04@sha256:…` | setup Zig, rust-cache (key + Zig + ghostty versions), `just fetch`, apt deps, `cargo fmt --check`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, `cargo test --locked --workspace`, musl `zookeepr` build, `just boundary-check` (`cargo tree`: app ↛ `zookeepr`, proto ↛ ghostty/ureq/any I/O crate), `just notices-check`, bindings-freshness check |
| `smoke-2204` | ubuntu-24.04, clean `ubuntu:22.04` container with only runtime libs | unpack the built tarball, `zookeepr --version`, `zookeepr-app --smoke` under Xvfb, `ldd` shows no symbol newer than glibc 2.35 |
| `windows` | windows-2025 | `just fetch` (ghostty zip + ConPTY), clippy `-D warnings`, tests (real ConPTY with the bundled DLL), build |
| `mutants-pr-checks`, `mutants-pr-plan`, `mutants-pr-shard`, `mutants-pr` (D18a) | ubuntu-24.04, `pull_request` only | checkout with `fetch-depth: 0`; Zig and apt deps as in `linux` (checks and shards); the pinned `cargo-mutants` + `cargo-nextest` (`cargo install --locked`, cached on the pins); `just fetch`. `mutants-pr-checks`: `just mutants-skips-check mutants-scope-check mutants-filter-check mutants-selftest`. `mutants-pr-plan`: diffs against the PR's base commit once (artifact `mutants-pr-diff`) and sizes the matrix from the mutant count (`ci/mutants-pr-plan.sh`: ⌈count / 40⌉ shards, 1 to 8). `mutants-pr-shard` (`fail-fast: false`): `ci/mutants-gate.sh pr <diff> --shard k/n --sharding round-robin --no-shuffle`, i.e. `cargo mutants --in-diff … --jobs 2` under the test memory cap, uploading `mutants-pr-shard-k`. `mutants-pr` is the gate (`if: always()`): `ci/mutants-pr-merge.sh` over the shard results, and any needed job that did not succeed fails it. **Any missed mutant in changed code fails the gate**; a timeout counts as caught. `ci-passed` needs all four |
| `mutants-canary` (D18a; added by **M2.X2**, not in M0) | ubuntu-24.04, when `ci/`, `justfile`, `.cargo/mutants.toml`, `.config/nextest.toml` or a workflow changes, and weekly | `just mutants-canary`: a seeded untested function must turn the gate red, its tested version green, and a hang-prone fixture must count as caught |
| `int-e2e-linux` (D18b) | ubuntu-24.04, linux's image (lavapipe, `dbus-daemon`) | `just test-int` at `ZOOKEEPR_TEST_SCALE=pr`, then `just e2e --tier fast` (the Linux fast tier: E2E-01 … E2E-12, E2E-14 at 10 MB, E2E-15 pseudo-WSL, E2E-16, E2E-17), as user `zk`, reusing the nextest archive built by `linux` (`just e2e-build`, `test-hooks` binaries). Required |
| `int-e2e-windows` (D18b) | windows-2025 | the Windows int suites (INT-16 and the Windows parts of INT-03/05/07/11) at `pr` scale, then the Windows fast subset (E2E-03, E2E-04 (one crash), E2E-11, E2E-13 (a, c, e)), reusing the archive built by `windows`. Required |
| `test-policy` (D18b) | ubuntu-24.04 | the no-retry check, `just no-test-hooks`, the testkit boundary rule (`just boundary-check`), and from M2 `just e2e-coverage`, `just ui-coverage` and the quarantine checks (M2.X5, M2.B1), and "no `fast_*` target imports the testkit". Required |

Actions pinned by SHA; concurrency cancel-in-progress.

What runs is decided by the job `changes` (`ci/affected.py`): on a draft PR what the change can break, everything on a PR that is ready for review and on `main` (DECISIONS 2026-12-25 "Development speed").

The D18b jobs share one build: `linux` and `windows` additionally run `just test-unit`, `just e2e-build` (the `test-hooks` binaries, the app with `ui-test,test-hooks`, the testkit helpers) and `cargo nextest archive`, and upload the archive (`test-bins-linux`, `test-bins-windows`, 1 day) for `int-e2e-linux` and `int-e2e-windows`. A job over its runtime budget fails with `budget exceeded`, not a retry. Journeys join the fast tier as their milestone lands: M1 runs E2E-03, E2E-04 step 1 and E2E-11 at wire level (`TestApp`/`Mirror`/`Cli`); E2E-06, E2E-13, E2E-14, E2E-16, E2E-17, E2E-20 and E2E-21 arrive in M2 with `AppDriver` (M2.X3, M2.X4).

**Nightly E2E workflow** (`e2e-nightly.yml`, D18b; full job list in `testing/E2E.md §5.1`): `schedule` (daily 02:30 UTC) + `workflow_dispatch` on `main`. Jobs: `int-linux-full` and `e2e-linux-full` (4 shards each, `ZOOKEEPR_TEST_SCALE=nightly`, E2E-14 at 100 MB), `systemd-linux`, `offline-guard`, `git-matrix` (git 2.31.8 / 2.36.6 / distro / latest), `shell-matrix`, `int-windows-full`, `e2e-windows-full` (every journey with a Windows column, E2E-13 complete), `flake-hunt` (fast tier × 5 seeds) and `e2e-wsl` on `windows-2025` with WSL1 distros (the `wsl` tests of E2E-20 … E2E-23 and the WSL variants of E2E-03/04/14/15). `test-weekly.yml` builds the flake review and checks the size budgets on release builds (`ci/size-check.py`). `release.yml` gains `e2e-gate`: the tagged commit's `e2e-linux-full`, `e2e-windows-full` and `e2e-wsl` results must be green, and a stable tag needs the passing local WSL2 record of the commit (`just win-e2e-wsl2`, DECISIONS 2026-12-17).

**Weekly mutation workflow** (`mutants-weekly.yml`, D18a, delivered by M2.X2; details in [Mutation testing](#mutation-testing-d18a)): `schedule` (Saturdays) + `workflow_dispatch` on `main`; a `shard` matrix job runs its fourteenth of the week's mutants (`ci/mutants-gate.sh shard --shard k/14 --part p/3`) on ubuntu-24.04 and uploads each shard's `mutants.out`; a `report` job merges them, publishes `mutants-report.md` + `mutants-report.html` (job summary and artifact), and fails when the caught ratio is below 90 %. `release.yml` requires a passing report, the last weekly one or the tagged commit's (M5.X6).

### Release artifacts (D55)

`release.yml` on tag `v*`: Linux job → `zookeepr-<ver>-linux-x86_64.tar.gz` (`bin/zookeepr-app`, `bin/zookeepr` musl, `share/applications/zookeepr.desktop`, icon, `install.sh`, LICENSE, THIRD-PARTY-NOTICES, `licenses/`) and the `linux/zookeepr` artifact; Windows job → `zookeepr-<ver>-windows-x86_64.zip` (`zookeepr-app.exe`, `zookeepr.exe`, `ghostty-vt.dll`, `conpty\conpty.dll`, `conpty\x64\OpenConsole.exe`, `linux\zookeepr`, `icons\` (`zookeepr.ico` 16–256 "On the terminal", `tray-dark.png` and `tray-light.png` Huddle 16/20/24/32, `zookeepr-toast.png`), notices, `install.ps1`). Smoke: `zookeepr --version`, `zookeepr-app --smoke`, no `vcruntime140` import. `install.ps1`, `install.sh` and `SHA256SUMS` as release assets too, GitHub Release marked latest. Unsigned (SmartScreen documented for the zip; the one-line installs `irm …/releases/latest/download/install.ps1 | iex` and `curl … | bash` download, verify and install the latest release, User decisions 2026-12-20). `install.ps1` → `%LOCALAPPDATA%\Programs\zookeepr`, Start-menu shortcut, an Installed apps entry whose uninstall also stops the cores and removes the session hooks (natively and in WSL), no PATH change unless `-AddToPath`; `install.sh` → `~/.local/share/zookeepr` + `.desktop`, `~/.local/bin` symlink only with `--global` (D55).

### Dev setup from scratch (this box: Fedora 45 on WSL2, systemd on, WSLg)

Bootstrap order matters: the toolchain must exist before any `cargo` command, and the repo skeleton (with `rust-toolchain.toml` and the `justfile`) must be committed before the Windows clone is created.

```sh
# 1. Rust: install the pinned toolchain explicitly (works before rust-toolchain.toml exists)
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --default-toolchain 1.100.1 --profile minimal
. "$HOME/.cargo/env"   # ~/.cargo/bin is not on PATH in non-login shells (agent tools, scripts): start every command batch with this line
rustup component add rustfmt clippy && rustup target add x86_64-unknown-linux-musl x86_64-pc-windows-msvc
cd ~/projects/zookeepr && rustup show   # once rust-toolchain.toml exists, it selects the same 1.100.1

# 2. Zig 0.17.x (distro zig may be another minor; libghostty-vt refuses it)
v=0.17.1   # pinned; confirmed by S1
curl -LO https://ziglang.org/download/$v/zig-x86_64-linux-$v.tar.xz   # verify sha256 from download/index.json
mkdir -p ~/.local/opt ~/.local/bin && tar -xJf zig-x86_64-linux-$v.tar.xz -C ~/.local/opt
ln -sf ~/.local/opt/zig-x86_64-linux-$v/zig ~/.local/bin/zig && zig version

# 3a. System packages, Fedora (this box)
sudo dnf install -y gcc clang lld llvm pkgconf-pkg-config git just \
  libxkbcommon-devel libxkbcommon-x11-devel wayland-devel libX11-devel libxcb-devel \
  vulkan-loader-devel mesa-vulkan-drivers mesa-dri-drivers fontconfig-devel freetype-devel \
  glx-utils vulkan-tools google-noto-sans-cjk-fonts google-noto-emoji-fonts \
  perf sysstat hyperfine fish dbus-daemon weston xorg-x11-server-Xvfb strace xz qemu-user
# perf + sysstat: S3 idle wakeups (`perf stat`, `pidstat -w`); hyperfine: CLI round-trip budget; fish: M1 OSC 7 test;
# dbus-daemon: FakeSessionBus (M2.X3); weston + Xvfb: `--smoke` and the AppDriver fallback; strace, xz, qemu-user: CI parity
# 3b. Same on Ubuntu 22.04 / CI
sudo apt-get install -y build-essential clang lld pkg-config git libxcb1-dev libxkbcommon-dev \
  libxkbcommon-x11-dev libwayland-dev libvulkan-dev mesa-vulkan-drivers libfontconfig-dev \
  libfreetype-dev mesa-utils vulkan-tools fonts-noto-cjk fonts-noto-color-emoji \
  linux-tools-generic sysstat fish dbus weston xvfb strace xz-utils qemu-user   # hyperfine: `cargo install --locked hyperfine`

# 4. Cargo tools (needs step 1's toolchain on PATH)
cargo install --locked cargo-deny cargo-about cargo-xwin
cargo install --locked cargo-nextest@=0.9.154 cargo-mutants@=27.1.0   # M0.B10 pins, also in the justfile

# 5. Fetch pinned artifacts, build, run under WSLg
just fetch && just dev

# 6. Windows side, only after the skeleton (rust-toolchain.toml, justfile with build-win) is committed:
just win-preflight && just win
```

WSLg checks: `echo $WAYLAND_DISPLAY $DISPLAY` → `wayland-0 :0`; `glxinfo -B` → `D3D12 (<GPU>)` (llvmpipe = software, still usable and a good potato test). Force X11 with `WAYLAND_DISPLAY= just dev`; force GL with `VK_LOADER_DRIVERS_DISABLE='*'`; software with `LIBGL_ALWAYS_SOFTWARE=1`. Windows clone (once, after the skeleton commit): from WSL create the bare remote (`git init --bare -b wip/win-sync /mnt/c/dev/zookeepr.git`, `git remote add win /mnt/c/dev/zookeepr.git`, `git push win HEAD:refs/heads/wip/win-sync`), then on Windows `git clone C:\dev\zookeepr.git C:\dev\zookeepr`; `just win` keeps it current. Windows side (once): `winget install Rustlang.Rustup Microsoft.VisualStudio.BuildTools Git.Git Casey.Just Microsoft.PowerShell` (Visual Studio 2026 Build Tools 18.x; add `Microsoft.VisualStudio.Workload.VCTools` and `Microsoft.VisualStudio.Component.Windows11SDK.26100`) with the "Desktop development with C++" workload (MSVC + Windows SDK, incl. `fxc.exe`), then `rustup toolchain install 1.100.1`. Zig on Windows is installed **temporarily for the M0 S2 spike** when testing the static-lib option, and kept only if M0 picks it.

### Testing strategy

| Layer | What | How |
|---|---|---|
| `zookeepr-proto` | frame codec (split/partial frames, 16 MiB cap), serde round-trips, exact-match handshake and `refused`, management envelope frozen-shape fixtures, layout resolution (two same-basename homes, socket length < 108 bytes, `/mnt/wslg` rejection, `envs/` filenames) | unit |
| daemon logic | start classification (incl. Windows boot-time tolerance), crash window, safe mode, reconcile of `Running`/`Pending`/`Backoff`, retry rules, resume ordering, `restart_if_idle` vs concurrent spawn, completion/seen generations and wait reasons, usage predicate timeline | pure unit tests (deciding code separate from IO) |
| `store/` | atomic publication with fault injection at every step; missing primary → `.bak`; quarantine | unit + temp dirs |
| `git/`, `worktree/` | porcelain parsers (fixtures), create/reuse/remove flows, guards and CLI deadlines | integration with real `git` in temp dirs |
| `pty/` | spawn `sh -c 'printf hi; exit 3'`, resize, kill, exit code; idle terminal (no wakeups), blocked writer, background descendant holding the slave (exit still reported); Windows `cmd /c echo` through bundled ConPTY | integration (Linux + windows-2025) |
| daemon e2e | survive client exit, crash → resume, repeated immediate startup crashes → safe mode, normal exit then immediate daemon kill → not resumed, idle exit at 60 s (on the virtual clock), attach paint + credit + repeated overflow while output continues, split UTF-8/CSI/OSC/alt-screen across the paint boundary, resize ordering, large paste rejection, slow reader / XOFF, abrupt GUI death (bridge exits, client uncounted), raw-mode DA/DSR/7501 probe helper (canonical mode off, reads to the protocol terminator, exactly one reply detached and attached) | isolated `ZOOKEEPR_HOME`, real PTYs, never a real instance socket |
| `zookeepr-vt` | recorded byte streams (claude, codex, pi, omp, vim, htop) → screen text/attrs; paint + continuation → re-parse equals screen; mode 9001 survives repaint and `set_from_terminal`; font fixture | `insta` snapshots |
| UI | `zookeepr-app --smoke` renders one frame and exits 0 | Linux under headless weston/Xvfb, Windows runner |
| mutation (D18a) | whether the unit tests above would notice a change in the logic they cover | `cargo-mutants` over the fast suites only (§Mutation testing); PR gate on changed code, nightly ratio ≥ 90 % |
| manual per release | harness × {Linux, WSL, Windows} status (working/blocked/done/interrupted); shortcut collisions incl. Pi `Ctrl+Shift+P/O`, Claude `Shift+Tab`, positional `Ctrl+Tab`, readline digit args; IME/dead keys (US-Intl, DE, CJK) on Windows/X11/Wayland; WARP in a GPU-less Hyper-V VM; WSL fresh-home deploy, truncated deploy, link repair, headless CLI start with every WSL window closed, `wsl --shutdown` → resume; Windows GUI → bridge → daemon chain from Explorer/WT/VS Code; sandboxed agents | evidence in `docs/checklists/release-evidence.md` (created by M5) |

Rules: every test sets `ZOOKEEPR_HOME` and never touches real harness homes or credentials; suite runs in seconds; no sleeps > 100 ms; real-agent tests are manual (they cost money). In-scope logic tests assert exact values at both sides of every boundary, because mutation testing (below) judges them.

#### Test tiers, E2E and integration (D18b)

The table above lists what is tested; `testing/E2E.md` is the plan for the tests that cross process boundaries and is authoritative for their design. A test lives in the lowest tier that can observe the failure; a bug first found by a journey gets a unit or `fast_*` regression test in the same fix, so mutation testing sees it.

| Tier | What | Build | Where it runs |
|---|---|---|---|
| unit + integration-fast (`fast_*`) | injected `Clock`, fakes, no process/socket/PTY/git; whole tier ≤ 60 s | default features | every PR job; the only tier mutation testing runs |
| int | one subsystem against real dependencies: a real `zookeepr core serve` in a temp `ZOOKEEPR_HOME`, real PTYs, real git, real sockets, `core connect`, fake harnesses; INT-01 … INT-17; test ≤ 10 s | `test-hooks` | PR (`int-e2e-linux`, `int-e2e-windows`, `pr` scale); nightly (`nightly` scale, matrices) |
| e2e | journeys E2E-01 … E2E-17 across `zookeepr-app` (headless, through `AppDriver`), bridges, daemons and the CLI called from managed terminals; crash, restart, upgrade, reboot simulation; ≤ 90 s per journey on PR | `test-hooks`; app also `ui-test` | PR fast tier on Linux and Windows; nightly full |
| e2e (WSL) | E2E-20 … E2E-23 and WSL variants: real native + WSL topology | `test-hooks`; musl `linux/zookeepr` with `test-hooks` | `windows-2025` with WSL1 distros, nightly and on WSL-relevant PRs; the WSL2-only tests locally before each release (`just win-e2e-wsl2`) |
| real server | `ssh_lifetime`: what outlives the last logout, over logins that logind manages | `test-hooks`, musl | nightly (`systemd-linux`, `ci/ssh-server.sh`); by hand against another distro |
| manual | real harnesses, real reboots, real WSL idle timeouts as evidence, Explorer/WT/VS Code launch, IME | release build | per release (M5.X3, M5.X4) |

- **Harness.** All helpers live in the test-only crate `zookeepr-testkit` (`Instance`, `TestApp`, `Mirror`, `Repo`, `Cli`, `AppDriver`, `Clock`, `Journey`, and the binaries `zk-fake-harness`, `zk-test-block`, `zk-probe`, `zk-emit`, `git-shim`). `just e2e-build` builds the binaries under test into `target/e2e/bin/`; a missing one fails, never skips.
- **Servers over SSH.** `Sshd` is the system's own `sshd`, run by the test's user on localhost with a client of its own, and `Relay` a slow, narrow or cut network in front of it (`testing/E2E.md` §2.15). Neither needs a network, root or the user's `~/.ssh`.
- **Fake harnesses.** `claude`, `codex`, `pi` and `omp` are one Rust binary, `zk-fake-harness`, driven by `.zkfake` scripts and a control channel; it replaces POSIX-sh fakes so it also runs on Windows. Real harnesses are never used in automated tests.
- **`AppDriver`** launches the real `zookeepr-app` headless (`ui-test` + `test-hooks`, `--e2e-control stdio`) with the production `CoreTransport`. It is built in M2.X3 and depends on M0.S3 confirming that the headless window can be pumped by external IO; until then M1 journeys use the wire-level `TestApp`/`Mirror`; fallback: a hidden window (Windows) or `weston --backend=headless` (Linux) with the same control protocol.
- **Scale and determinism.** `ZOOKEEPR_TEST_SCALE=pr|nightly` sets iteration counts; product timers run on virtual time; seeds come from `ZOOKEEPR_TEST_SEED`; nextest `retries = 0`; flaky tests are quarantined only with an issue link and the user's approval (cap 2 %), never retried.
- **Runtime budgets.** PR fast tier: push to green on the required Linux checks ≤ 10 min warm; Windows PR ≤ 15 min.
- **Test hooks.** Every hook exists only behind the cargo feature `test-hooks`, which release builds never enable; the release check `just no-test-hooks` (AC-ENV-18, AC-BUILD-19 and `release.yml` all run it) searches for every name in `ci/test-hook-names.txt`, the single list created in M1.X7: every `ZOOKEEPR_TEST_` name, the `test-hooks` and `ui-test` features, `--fixture`, `test.clock`, `test.release`, `test.screen_dump`, `--e2e-control` and `test/bootstrap.toml`. A task that adds a hook appends its name to that file in the same PR.
  - Existing (acceptance files): the bootstrap file `<h>/test/bootstrap.toml` with direct `core serve`; `ZOOKEEPR_TEST_FAULT=<point>` (points include `connect.eperm`, the CLI's injected `EPERM` on connect, and `proto.reject`, the forced rejection), `ZOOKEEPR_TEST_CLIENT_QUEUE_CAP`, `ZOOKEEPR_TEST_PROTO` (there is no `ZOOKEEPR_TEST_IDLE_MS`: the virtual clock below covers idle exit); wire `test.screen_dump`; the fixture HTTP transport (`<h>/test/http.json`, `http-requests.jsonl`, `ZOOKEEPR_TEST_HTTP_TIMEOUT_MS` for the shortened timeout, HOLD point `usage.after_provider` for the hold after provider completion); `ZOOKEEPR_TEST_INTEROP_LAUNCHER` (fake interop launcher), `ZOOKEEPR_TEST_REGISTRY_FILE` (registry reader), `ZOOKEEPR_TEST_SPAWN_LOG` (spawn recorder) and `ZOOKEEPR_TEST_PROC_ROOT` (`/proc` read counter).
  - Adopted for D18b (eight): `ZOOKEEPR_TEST_CLOCK=virtual` + wire `test.clock {advance_ms}` (virtual time for every daemon timer, through the `Clock` seam); `ZOOKEEPR_TEST_BOOT_ID_FILE` (boot identity, for reboot simulation); `ZOOKEEPR_TEST_BUILD=<ver+hash>` (reported build and versioned-dir name, so an "old core" needs no old binary); `ZOOKEEPR_TEST_HOLD=<point>` + wire `test.release {point}` (holds `worktree.create`, `worktree.remove.wait_exit`, `usage.fetch`, `usage.after_provider`, `resume.spawn` open); `ZOOKEEPR_TEST_CONPTY=inbox` (forces the inbox ConPTY); `ZOOKEEPR_TEST_JOB=<name>` (Windows: the daemon joins a named test job after its breakaway check, for cleanup); the app's `--e2e-control stdio`; the app's `ZOOKEEPR_TEST_ENVS=<json>` (extra pseudo environments on Linux).
  - UI test variables (only with the app's `ui-test` feature): `ZOOKEEPR_TEST_UI_BACKEND`, `ZOOKEEPR_TEST_UI_REPORT` and the app's `--fixture`. The random walks over the lists of the settings, there and in the unit tests, take their number from `ZOOKEEPR_TEST_WALKS`.
  - Testkit-only knobs: `ZOOKEEPR_TEST_SCALE`, `_SEED`, `_CAPS`, `_KEEP_ARTIFACTS`, `_BIN_DIR`, `_SSH_SERVER`, `_WSL_DISTRO`, `_ALLOW_WSL_SHUTDOWN` and the sentinels `ZOOKEEPR_TEST_REG_SENTINEL`, `ZOOKEEPR_TEST_CALLER_ONLY`, `ZOOKEEPR_TEST_SECRET_SENTINEL`. The testkit reads them and never passes them to the daemon unless a hook above explicitly says so.
  - Hooks are thin IO-side switches outside the mutation scope; a decision that needs one (the virtual clock) goes through the existing `Clock` seam, so unit tests mutate the same code.

### Mutation testing (D18a)

Green tests show the code runs; mutation testing shows the assertions would notice a change. `cargo-mutants` rewrites one expression at a time in in-scope functions (a return value, an operator, a match arm, a call) and reruns the fast suites. A mutant that fails no test is *missed*. The implementation agent's self-check and the PR gate are the same command, so a task is not done while its changed code has a missed mutant.

**Tools.** `cargo-mutants` and `cargo-nextest`, pinned in M0.B10 at `cargo-mutants` 27.1.0 and `cargo-nextest` 0.9.154 (checked on 2026-12-14; M0.B10 re-checks and records the pins in `DECISIONS.md`). `cargo install --locked cargo-mutants@=<pin> cargo-nextest@=<pin>` on the dev box and in every job that runs mutants; the installed binaries are cached on the pins. `#[mutants::skip]` needs the `mutants` crate (≥ 0.0.3, a regular dependency, no effect on compiled code) in each in-scope crate; `deny.toml`, the notices and the `zookeepr-proto` boundary check (no I/O dependency) allow it.

**`.cargo/mutants.toml`** (the path cargo-mutants reads by default; D18a calls it `mutants.toml`). Every entry carries a `#` reason, checked by `just mutants-skips-check`. M0.B10 ships this file; each task that adds a logic module adds its glob in the same PR.

```toml
test_tool = "nextest"                  # fail-fast, one process per test; filtered to the fast suites by profile `mutants`
additional_cargo_args = ["--locked"]
additional_cargo_test_args = ["--profile=mutants"]   # the nextest profile in .config/nextest.toml; test-only args, so build invocations never see `--profile` (M0.B10 verifies this with cargo-mutants 27.1.0)
timeout_multiplier = 3.0               # test timeout = 3 x the baseline test time; the floor is CARGO_MUTANTS_MINIMUM_TEST_TIMEOUT=10 (set by the justfile)

examine_globs = [                      # in scope: pure logic (deciding code, not IO shells)
  "crates/zookeepr-proto/src/**/*.rs",     # frame codec, layout/path/socket resolution, envelope shapes, usage/status types
  "crates/zookeepr/src/core/**/*.rs",      # start classification, crash window, safe mode, reconcile, retry/backoff, resume order, idle exit
  "crates/zookeepr/src/agent/**/*.rs",     # status machine, completion/seen generations, wait reasons, harness table
  "crates/zookeepr/src/usage/**/*.rs",     # scheduler, merge/stale policy, backoff, provider mapping
  "crates/zookeepr/src/git/**/*.rs",       # porcelain parsers, command table
  "crates/zookeepr/src/worktree/**/*.rs",  # create/reuse/remove decisions
  "crates/zookeepr/src/cli/**/*.rs",       # envelope and error mapping
  "crates/zookeepr/src/store/**/*.rs",     # atomic publication order, `.bak` recovery, quarantine, migration ladder
  "crates/zookeepr/src/env/**/*.rs",       # terminal env and strip list, shell detection, shell-integration selection
  "crates/zookeepr-app/src/vm/**/*.rs",    # app logic and view models, all `src/vm/*.rs`: tree order, tabs, `attention.rs`, `reconnect.rs` backoff, `mirror_lru.rs` LRU policy, palette ranking, usage text (no `gpui` import)
]
exclude_globs = [                      # out of scope (D18a); exclusion wins over examine_globs
  "crates/ghostty-vt-sys/**",              # FFI
  "crates/zookeepr-vt/**",                 # glue over the C API; covered by recorded-stream snapshots
  "crates/zookeepr/src/pty/**",            # platform syscalls (rustix, ConPTY, job objects)
  "crates/zookeepr/src/ipc/platform/**",   # platform syscalls (sockets, peer credentials, detach)
  "crates/zookeepr/src/store/sys.rs",      # platform syscalls inside an examined directory (fsync, rename)
  "crates/zookeepr/src/env/sys.rs",        # platform syscalls inside an examined directory (registry, environment blocks)
  "crates/zookeepr-app/src/ui/**",         # GPUI rendering; covered by the UI pixel tests
  "**/bindings_*.rs",                      # generated bindings
  "**/build.rs",                           # build scripts
  "crates/*/src/main.rs",                  # entry points hand off to modules
]
exclude_re = [                         # out-of-scope code inside in-scope files
  "<impl Debug for .*>::fmt",              # formatting only, no behaviour contract
  "replace sys_[a-z0-9_]+ ",               # thin syscall wrappers named `sys_*` (platform code is otherwise confined to pty/ and ipc/platform/)
]
```

The app keeps its view-model logic in `vm/` (no `gpui` import, checked) and its painting in `ui/`, so the rendering exclusion is a directory and the logic stays in scope. IO shells that sit beside deciding code in an examined directory are excluded file by file in the same list, each with a reason. `just mutants-scope-check` compares `cargo mutants --list-files --json` with `ci/mutants-scope.toml` (`must_include` and `must_exclude` globs; a top-level module of an in-scope crate that is in neither list fails), so a logic module cannot be dropped from scope and an out-of-scope one cannot sneak in.

**Keeping runs fast.** Each mutant costs an incremental build plus one run of the suite, so the suite must be small and deterministic:
- Deciding code is pure and unit-tested in `src/` (`#[cfg(test)]`) with an injected `Clock` and fakes (`HttpTransport`, `Runner`); the logic modules open no real PTY, socket or network. Timeouts are deadlines on bounded waits, never sleeps.
- The mutation suite is nextest profile `mutants` in `.config/nextest.toml`: `default-filter = "kind(lib) | kind(bin) | binary(/^fast_/)"` and `fail-fast = true`, with a per-test `slow-timeout` (`terminate-after`) so a hang fails the test. It runs unit tests plus integration targets named `fast_*` (pure, in-memory, no spawn). **E2e, real-PTY, git/worktree integration, perf and UI pixel suites are not in it**, because a name not starting with `fast_` is excluded by default and the UI target has `required-features = ["ui-test"]`, which the mutation run never enables. Mutants therefore run only the fast suites. A `test-hooks` or `ui-test` feature is never added to `additional_cargo_args` or `additional_cargo_test_args`.
- Budget: the profile's suite (build excluded) runs in at most 60 s, target ≤ 15 s on ubuntu-24.04; `just mutants-filter-check` fails above 60 s. M2.X2 records the real number.
- No behaviour is asserted only in a doctest in an in-scope crate (nextest does not run doctests).
- Each mutant is tested by its own package's suite (cargo-mutants' default), so `zookeepr-proto` must pin its contract with its own tests; a downstream crate's test does not count.
- `--jobs 2` locally and in the PR job (one build tree per job; cargo-mutants warns above 8). Tests are parallel-safe: each sets its own temp `ZOOKEEPR_HOME` and binds no fixed port. Trees are copied with `third_party/` (cargo-mutants' `gitignore` default is off), and a shared `ZIG_GLOBAL_CACHE_DIR` keeps `ghostty-vt-sys` from redoing the Zig dependency fetch per tree.

**Recipes** (`justfile`; scripts in `ci/`; `mutants-diff` ships in M0.B10 and every other row in M2.X2, see the canonical [recipe table](#recipes-justfile)):

| Recipe | Does |
|---|---|
| `just mutants-diff [base=origin/main]` | The self-check. `git add -N .` (so new files appear), then `ci/mutants-gate.sh pr <(ci/mutants-critical-diff.sh $(git merge-base <base> HEAD))`, i.e. `cargo mutants --in-diff … --jobs 2` on the working tree. Exit 0 = no missed mutant in changed code |
| `just mutants [cargo-mutants args…]` | Full local run, `--jobs 2`; accepts `--shard k/n` or `--package` to narrow it; `just mutants-file <path>` for files |
| `just mutants-report [dirs…]` | `ci/mutants-report.sh`: merge `mutants.out*` dirs, print the ratio, write `report.md` + `report.html` |
| `just mutants-skips-check` | the skip-reason grep (below) |
| `just mutants-scope-check`, `just mutants-filter-check` | the scope manifest and the test-filter checks above |
| `just mutants-canary` | the seeded-mutant fixture: red / green / timeout cases |

**Gate script exit rules** (`ci/mutants-gate.sh`, built on cargo-mutants' exit codes 0 clean, 2 missed, 3 timeouts only, 4 baseline failing, 5/6 bad diff, 1/70 usage or internal): `pr` mode passes on 0 and 3 when `outcomes.json` shows no missed mutant, so a timeout counts as caught; it fails on 2, 4, 5, 6, 1 and 70. A diff with no mutants (docs, tests, excluded code) exits 0. `shard` mode (nightly) passes on 0, 2 and 3 so that results are published, and fails on the rest.

**CI.**
- **PR** (`mutants-pr-checks`, `-plan`, `-shard` and `mutants-pr` in `ci.yml`, ubuntu-24.04): `cargo mutants --in-diff <diff> --shard k/n --sharding round-robin --no-shuffle --jobs 2` via the gate script, with n = ⌈mutants in the diff / 40⌉ (1 to 8), so the shards end with the PR's other jobs. They run once the PR is ready for review. The diff is `git diff <PR base sha>...HEAD` cut to the modules of `ci/mutants-critical.txt` (`ci/mutants-critical-diff.sh`; DECISIONS 2026-12-25), computed once by the plan job and shared as an artifact; `mutants-pr` merges the shard results and fails on any missed mutant or any job that did not succeed. Only changed code is tested, so the cost scales with the PR.
- **Weekly** (`mutants-weekly.yml`, M2.X2; nightly until 2026-12-25): `ci/mutants-gate.sh shard --shard k/14 --part p/3` for k = 0..13 (`fail-fast: false`, identical arguments in every shard; p from the week). `ci/mutants-plan.py` chooses every mutant of `ci/mutants-critical.txt` and `ci/mutants-weekly.txt` and a third of the others and cuts them into shards of equal time (DECISIONS 2026-12-27); each shard uploads its `mutants.out` with its plan as `mutants-shard-k`. The baseline is not skipped, because `timeout_multiplier` needs it. A `report` job (`if: always()`) downloads the shards, runs `ci/mutants-report.sh`, appends `report.md` to the job summary, uploads `mutants-report` (`report.md`, `report.html`, merged `outcomes`), and fails below 90 %.
- **Release** (M5): `release.yml` job `mutation-gate` takes the shards of a run of the tagged commit, or of the last green weekly run of an ancestor at most 10 days old (dispatching the workflow if there is neither), and requires ≥ 90 %.

**The 90 % threshold** is computed only in `ci/mutants-report.sh`, over the mutants of all shards, for the critical modules and for the week's part of the others on its own (the part with a margin for its size): `ratio = (caught + timeout) / (caught + timeout + missed)`. A timeout counts as caught (the mutation hung or looped, which a test would also notice), and unviable mutants (they do not compile) are excluded from both sides. Pass is `ratio ≥ 0.90`, checked in integers (`100 × (caught + timeout) ≥ 90 × (caught + timeout + missed)`); zero mutants is a pass with the ratio shown as n/a. The report also lists every missed mutant with its diff file and every skip with its reason (D18a).

**Skips need a reason.** `#[mutants::skip]` (also inside `cfg_attr`, also `#![mutants::skip]` and `#[mutants::exclude_re(...)]`) is allowed only for a hang-prone function, a provably equivalent mutant, or code that cannot be tested in-process; a missed mutant is otherwise fixed by a better test. `just mutants-skips-check` greps `crates/**/*.rs` for those attributes and fails unless the line directly above each is `// mutants: <reason>` (reason ≥ 10 characters), and it fails on an `exclude_globs`/`exclude_re` entry in `.cargo/mutants.toml` without a `#` reason. `mutants-pr` runs it, and the report lists every skip with `file:line` and reason.

**Writing tests that kill mutants.** Table-driven tests with the exact expected value; both sides of each boundary (a 29 s and a 31 s backoff, not only "grows"); each operand of `&&`/`||` flipped on its own; every `match` arm reached; return values asserted, never only `is_ok()`; state-machine tests assert the resulting state and emitted event, not "did not panic". A surviving mutant that looks equivalent is first treated as dead or redundant code and removed.

---

## Performance budgets

This is the **one canonical budget matrix**; M0 measures the GPUI-dependent rows (D25), M1 measures the mirror/attach rows on the production mirror, and M5 re-checks all of them with the same method. Research docs' older budgets are superseded.

**Measurement conditions.**

| Item | Fixed value |
|---|---|
| Profiles | **P1 potato**: 2-core/4-thread x86-64 laptop CPU (≈ i5-7200U class), 8 GB RAM, Intel UHD 620-class iGPU, Windows 11 + WSL2 (Fedora/Ubuntu), 1080p 60 Hz. **P2 software**: GPU-less Hyper-V VM, 4 vCPU / 8 GB, Windows 11 on WARP; and Linux llvmpipe (`LIBGL_ALWAYS_SOFTWARE=1`) under X11 and Wayland. **P3 dev box**: recorded for reference, never the pass/fail profile. The log records CPU, RAM, compositor, selected GPU adapter and backend. |
| Build | release profile (D18), dist artifacts, no debug logging (`ZOOKEEPR_LOG=info`) |
| Content | terminal 130×48 at 13 px; fixtures: recorded Claude session replayed to fill 10,000 scrollback lines; `cat` of a fixed 100 MB mixed ANSI file; 200×60 full-screen redraw script |
| Runs | **warm** = second launch, caches hot; **cold** = after reboot (Windows) / `echo 3 > drop_caches` (Linux); private memory (`RssAnon` / `PrivateUsage`) read after 60 s settle |
| Statistics | latencies: ≥ 30 samples, report p50 and p95, pass on p95; memory/size: 5 runs, report max; idle: 3 × 60 s windows |
| Processes | measured **separately and summed**: `zookeepr-app`, each daemon, each `core connect` bridge (`zookeepr.exe` / `wsl.exe` + in-distro `zookeepr`), WSL keeper (`wsl.exe` + in-distro `core keepalive`) |

| Metric | Target (P1 unless stated) | How measured |
|---|---|---|
| App-owned timers while idle | **0** registered timers/animation frames in app, daemon, bridge, keeper when no output and window unfocused or hidden; no working-animation timer when unfocused, hidden, reduced motion is enabled, or no working agents are visible | trace instrumentation of every timer/`recv_timeout` arm; this is a pass/fail code property |
| Working indicator | GPU rotation, ≤ 60 presents/s and no redraw or timer, only while a working glyph is visible in a shown window (focused or not); static under reduced motion | frame/timer traces across visibility, focus and reduced-motion transitions |
| Observed idle wakeups (same scenario) | daemon, bridge, keeper: ≤ 0.1/s each; app: ≤ 1/s incl. GPUI, compositor and driver wakeups, reported separately | `perf stat -e sched:sched_switch` / `pidstat -w`; Windows ETW CSwitch |
| First frame after launch | p95 < 300 ms warm, < 1 s cold; black from the first frame | process start → first present (trace log) |
| App private memory, tray-only, zero windows | ≤ 40 MB | `RssAnon` (`/proc/self/status`) on Linux, `PrivateUsage` on Windows; after window and GPU resources are destroyed. Not total RSS, which counts shared-library code the app cannot release (D25a). **Accepted exception:** Linux llvmpipe-GL on the software-rendering P2 profile measured 41.7 MiB; no `malloc_trim`. Default and hardware paths keep 40 MB |
| App private memory, 1 env, 1 visible terminal (10k lines) | ≤ 120 MB | same metric as above (`RssAnon` / `PrivateUsage`) |
| App private memory, 4 terminals (1 visible + LRU 2 + 1 detached) | < 150 MB | same |
| Daemon RSS | ≤ 15 MB idle + ≤ 10 MB per terminal at full scrollback | libghostty `MEMORY_USAGE` + RSS |
| Bridge / keeper RSS | ≤ 5 MB each (our process; `wsl.exe` reported separately) | same |
| Product total: native + 1 WSL env, 4 terminals each, 2 busy hidden LRU tabs | ≤ 280 MB summed; CPU of the busy-hidden case reported per process | sum of the above |
| Attach paint (10k lines) | p95 < 50 ms native, < 150 ms over `wsl.exe` | trace spans `terminal.attach` → `PAINT_END` fed |
| Throughput `cat` 100 MB | daemon path ≥ 75 % of the bare-PTY ceiling measured on the same machine in the same run; absolute MB/s reported, 100 MB/s Linux reported for the reference CI machine (no failure on it); UI keeps ≥ 30 fps while it runs (hardware-relative: user, 2026-12-14) | timed `cat` in a visible tab, and `cat` into a bare PTY drained with no parser |
| Keypress → photon | p50 ≤ 1 frame, p95 ≤ 2 frames at 60 Hz | high-speed capture, 30 presses (manual) |
| CLI round trip `zookeepr status` | p95 ≤ 5 ms Linux/WSL, ≤ 10 ms Windows | `hyperfine -N --runs 50` |
| Full redraw 200×60 on P2 (WARP, llvmpipe) | **≥ 30 fps** p5 frame rate — a gate, not a record | spike benchmark |
| Binaries | `zookeepr` musl ≤ 11 MB; `zookeepr-app` ≤ 54 MB on Windows, ≤ 62 MB on Linux, incl. fonts (DECISIONS 2026-12-28) | `ci/size-check.py` in `release.yml` and `test-weekly.yml` |
| Auto-resume of 6 agents on P1 | no UI frame > 100 ms; ≤ 2 agent spawns concurrent | trace |

---

## Open questions

- Allow terminals outside projects (a scratch shell)? Default: **no**; add `~` as a plain-folder project instead.

## Risks

Ranked by impact × likelihood.

| # | Risk | Impact | Mitigation | Retired by |
|---|---|---|---|---|
| 0d | GPUI screen-reader support is incomplete | Medium: accessible names or navigation unavailable to assistive technology | M0 S3 investigates exposed accessibility APIs and screen-reader behaviour; record limitations and address supported controls in M5 | M0 S3 + M5 |
| 0a | GPUI exits or retains GPU resources with zero windows | High: tray-only mode fails or wastes memory | M0 S3 verifies the event loop remains alive, window and GPU resources are destroyed, and tray-only private memory is ≤ 40 MB; fallback must pass the same gate | M0 S3 |
| 0b | Linux has no StatusNotifierItem host | Medium: tray would be inaccessible | Detect no host and quit on close; cores keep running | M1 |
| 0c | Windows toast AUMID or Start-menu shortcut missing | Medium: notifications fail | Install shortcut with matching AUMID; test installed and dev-shortcut paths, document uninstalled dev behavior | M3 + M5 |
| 1 | GPUI fails the gate: idle wakeups (one audit: 743 ms CPU/idle min), no guaranteed WARP adapter (D3D11 path doesn't request WARP explicitly), WSLg/llvmpipe glitches | High: UI stack swap | explicit `x11` + `wayland` features; the spike logs compositor, adapter/backend and private memory and must meet the [budget matrix](#performance-budgets) incl. ≥ 30 fps on P2; prefer a small documented backend fix in `PATCHES.md`; the winit + wgpu + glyphon fallback (D25) shares GPUI's wgpu paths, so it is adopted only after it passes the same gate on the failing configuration | M0 GPUI spike |
| 2 | OSC 7501 status breaks in transport or integration (callback wiring, probe reply path, ConPTY passthrough) although the 1.1.0 API exists | High: no status | M0 S1 callback + probe test on Linux; M0 S4 bidirectional ConPTY test; recorded harness streams in CI | M0 build + ConPTY spikes |
| 3 | Zig 0.17 static musl and Windows MSVC builds unproven (Herdr used 0.16); `aws-lc-sys` cross-C for musl; musl malloc slows parsing | High: no daemon binary | spike both targets; prebuilt DLL on Windows; `zig cc` for ring; measure and add an allocator if needed. **M0 outcome:** S1 and S2 passed (musl 321–325 MB/s, no allocator needed; Windows DLL mode links with `+crt-static`) | M0 build spike (done) |
| 4 | ConPTY drops OSC 7/133/7501 or their replies (inbox certainly; bundled version-dependent) | High for Windows-native status | test 1.24.260710001 vs newest 1.25.x both directions; pin + hash; degraded banner on inbox fallback (D20). **M0 outcome:** bundled 1.24.260710001 passes, inbox fails the round trip | M0 ConPTY spike (done) |
| 5 | Detached daemon lands in the GUI's kill job, or an outer launcher job forbids breakaway | High: closing the app (or the launcher) kills every terminal | `BREAKAWAY_OK` on our bridge job, explicit breakaway, post-launch membership check, never accept the app's kill job (`breakaway_denied`); an outer kill-on-close job is accepted and reported as `persistence:"degraded"` (S5: it does not fail the spawn). S5 passed the real GUI → bridge → daemon chain from Explorer, WT and VS Code (`docs/spikes/d-wsl.md`) | M0 detach spike (done) |
| 5a | WSL keeper launched via interop is not detached on the Windows side, or interop is missing (`WSL_INTEROP` unset) | High: headless WSL agents die with the last WSL window | daemon-owned keeper launched through `/run/WSL/1_interop`, relaunch with backoff, `persistence:"degraded"` surfaced everywhere; S5 headless test passed (every WSL window closed, 200 s past idle, same daemon and PTY) | M0 keepalive spike (done) |
| 5b | `systemd-run` service starts against the wrong instance (env not inherited) or collides between isolated homes | High: dev/test runs touch real workspaces | allowlisted `--setenv`, instance-namespaced unit, socket-path self-check, two-home coexistence test | M0 S5 |
| 5c | A server's core or terminals end with the last login although the core says `durable` | High: agents die when the user disconnects | start rule by linger, logind's settings and `SSH_CONNECTION`; proven over real logins, by hand on two distros and nightly on Ubuntu | `ssh_lifetime`, nightly |
| 5d | A server that was taken over attacks this computer through the app | High: opened paths, stolen focus or sign-in | the rule and the table of `docs/security.md` "Servers over SSH"; a fake hostile core in the tests; security review before alpha 6 | Alpha 6 |
| 6 | Daemon crash kills all terminals (no holder) | Medium-High: lost builds/dev servers | panic isolation per thread, fuzz/soak PTY→VT path, auto-resume for agents/shells, holder seam kept | M1 + M5 soak |
| 6a | Crash loop resumes the crashing terminal forever, or resumes a normally exited one | Medium-High | synchronous marker + crash window before recovery; synchronous lifecycle writes; repeated-crash and exit-then-kill tests | M1 |
| 6b | Mirror corruption across repaint/resize (orphaned escape suffix, old-width bytes parsed at new width) | Medium-High: garbled screens | `PAINT_BEGIN/END`, continuation tracking, size owner + `SIZE_APPLIED`, input gating; split-sequence and resize tests | M1 |
| 6c | Non-systemd Linux: descendants that ignore SIGHUP outlive the daemon; resume duplicates a live agent | Medium | `killpg`, pid/start-time duplicate check before resume (`Stopped{still_running}`), documented weaker guarantee | M3 |
| 7 | Claude OAuth endpoint 429s / ToS; honest UA rejected | Medium: Claude usage missing, account risk perception | statusline primary, skip when fresh, single watched poller, Retry-After binding, per-provider switches; statusline-only fallback | M4 |
| 8 | Codex OSC 7577 not emitted (older versions, non-eligible launches incl. Windows); `resume --last` picks the wrong session | Medium: wrong conversation resumed | authenticated 7577 where available; otherwise labelled `session_ambiguous`, never two panes on one guessed id; backoff to Stopped | M3 |
| 9 | Nerd Font licensing (aggregate incl. unlicensed Font Logos) | Medium: ship blocker | audit exact file; build without uncleared sets; `licenses/` | M0 audit, M5 notices |
| 10 | IME / dead keys broken in GPUI (Herdr patches Win1, L3, L6) | Medium: unusable for non-US users | test matrix; vendor + `PATCHES.md` only when bitten | M1 |
| 11 | Sandboxed agents (Claude bwrap, Codex workspace-write) can't `connect()` to the socket | Medium: CLI unusable inside sandboxes | `sandbox_denied` + skill hint to escalate; test Codex in WSL early | M3 |
| 12 | Resume storm on weak PCs (several Node agents) | Medium | shells first, 2 agents at a time, output-or-3 s gating, backoff | M3 |
| 13 | Old daemon / new app protocol drift during update windows; silent restart races a new spawn | Medium | one `proto` integer, additive-only within it, exact match required, stable management envelope for any version, atomic `restart_if_idle` | M1 |
| 14 | AF_UNIX on Windows: ACL inheritance, AV/EDR, long or non-ASCII `%LOCALAPPDATA%` paths (≥ 108 bytes) | Low-Medium | explicit owner DACL + socket ACL check + second-user denial test; < 108-byte check; named pipe fallback (overlapped I/O) only if needed | M0 AF_UNIX spike |
| 15 | Windows `.cmd` shims: 8191-char prompt limit, escaping | Low-Medium | real `.exe`, then node entry point; `prompt_too_long`/`prompt_unencodable` (no paste fallback, D40) | M3 |
| 15a | Hosted runner retirement (ubuntu-22.04 on 2027-04-17) silently raises the glibc baseline | Low-Medium | `ubuntu-24.04` runners + pinned 22.04 build container + clean 22.04 smoke job | CI setup |
| 15b | Default chords collide with harness shortcuts (Pi `Ctrl+Shift+P/O`) | Low-Medium | `[keys]` rebinding, documented collisions, manual checks per harness | M1 + M3 |
| 15c | Same-user socket grants full terminal control; agents can drive each other | Low-Medium (accepted trust model) | owner-only socket, no elevated daemon by default, explicit `docs/security.md` | M5 docs |
| 16 | Double parse (daemon + mirror) memory/CPU | Low | attach visible + LRU 2 only; measure paint cost and two busy hidden LRU tabs; reduce hidden attachment if the budget fails | M1 measurement |
| 17 | GPUI Windows release needs `fxc.exe` on a Windows host | Low | native MSVC (D17); CI `windows-2025` (Visual Studio 2026, MSVC 14.52) | M0 |
| 19 | Git version spread (Ubuntu 20.04 git 2.25) | Low | `git_too_old` below 2.31; newline porcelain below 2.36 | M2 |
| 20 | WSL registry discovery incomplete or WSL not installed | Low | `wsl -l -q` fallback after confirming the WSL service exists (no installer launch) | M1 |

---

## What we take from Herdr / Orca / other ADEs, and what we cut

| Source | Take | Cut |
|---|---|---|
| Herdr core (`hc`) | framing `wire.rs`; lock/autostart dance (`client.rs`, `server.rs`); detached spawn (`platform/windows.rs:778-860`); PTY code shape incl. the cancellable poll over master + stop fd (`platform/unix.rs`, `windows_pty.rs`, `windows_env.rs`); `paint_with_reflow` + continuation appended outside the painter, zero-history recovery paints (`viewers.rs`); 7501 status store (`status.rs`, but with a completion generation instead of "any departure from working"); restart backoff (`kept.rs`); bundled ConPTY pin; static musl release | holder processes, tails, adoption, DRAIN; machines/SSH/iroh; templates, notes, parent/child; `hc attach` multi-viewer; query stripping relay; stitch; file put/edit; labels/doc CAS; (OSC 7577 resume is taken: `resume/osc7577.rs`, `resume/program.rs`, `pty/windows/process.rs`, User decisions 2026-12-20); separate 9001 mode scanner (ghostty 1.1.0 tracks it); sweeps; env capture/handoff; 2 Hz foreground polling; sessions; OpenRPC/plain mode; self-update; tokio |
| Herdr app | GPUI terminal painter (`RowOp`, `keep_rows`), sprites, Windows titlebar, sidebar arrangement (`defaults/layouts/main.json`), blocked > done > working > idle ranking, "seen" turn tracking, `hc connect` child-bridge pattern, `write_atomic` | ~40 vendored GPUI patches (start with none), QuickJS mods, right files panel, split layouts, one-global-distro WSL, keep-awake forever |
| Orca | worktree base probe order; no focus steal from CLI; skill-stub pattern (`orca skills get`); `--no-daemon` for Codex; `sandbox_denied` hint; usage sources, polling and backoff rules, stopped-distro "never boot" rule; Job Object + `dwFlags = 0`; endpoint locking | Electron/xterm.js, TS daemon + live handover, hooks into agent configs, UNC credential reads, extra providers, spend/credits, bottom status bar, kanban, repository scripts |
| Conductor | fetch-then-branch from `origin/<default>` | Mac-only chat app, bundle size |
| Paradev | "Quit and stop all terminals" vs window close (D12) | Clear Status, hooks/wrappers for status |
| Claude Code agent view / cmux | needs-input-first attention, show the question text (7501 `msg`) | LLM summaries, hook-based status |
| Zed | — | BEL attention, MRU `Ctrl+Tab` (scope review) |
| VS Code | sibling `<repo>.worktrees/<name>` default (D33) | — |
| Cursor/Grok Build | — | repository scripts and count-based auto-deletion ignoring git status |
| workmux / agent-deck | small CLI surface, `agent send/output` naming | tmux dependence, screen scraping |
| Ecosystem-wide anti-patterns | — | worktrees in temp dirs or inside the repo, telemetry, permission-bypass defaults, chatty WSL probing, one web renderer per terminal |

---

## Deferred past v1

Not v1 work (DECISIONS "Deferred past v1"); each needs its own decision to come back:

- Debug overlay.
- Bare-repository worktree layouts.
- Navigation history (`nav.back`).
- Cross-environment usage substitution.
- Saved screens on disk (scrollback stays memory-only).
- Harness hook fallbacks for status.
- A generic `exec` RPC (the subprocess runner stays daemon-internal).
- Holder processes and live daemon handover.
- `.worktreeinclude` copying of ignored files and `ZOOKEEPR_PORT` port blocks (D34).
