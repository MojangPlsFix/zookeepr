# zookeepr — Plan

zookeepr is a local, terminal-first multiplexer for coding agents (Claude Code, Codex, omp, pi) on Windows + WSL2 and Linux. Each environment runs a persistent **core daemon** (`zookeepr core serve`) that owns PTYs, an authoritative libghostty-vt screen per terminal, the project/worktree model, agent status and usage. The GPUI app `zookeepr-app` is a client; agents drive everything through the `zookeepr` CLI, with or without the window.

| Doc | Role |
|---|---|
| [`DECISIONS.md`](DECISIONS.md) | Authoritative decision record, cited here as `D<n>`. This plan follows it; where they disagree, DECISIONS wins. |
| `PLAN.md` (this) | Technical design: how D1–D55 are built. |
| [`ROADMAP.md`](ROADMAP.md) | Milestones M0–M5 and tasks. Milestone tags in this doc (M0…M5) refer to it. |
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
| G8 | Projects + git worktrees grouped per environment; env tabs in the sidebar | D26, D31–D37 | [Projects & worktrees](#projects--worktrees) |
| G9 | Agents can drive the app (create worktrees, start agents, read/send) | D43–D47 | [Agent control CLI](#agent-control-cli) |
| G10 | Usage display "like Orca" plus manual reload | D48–D51 | [Usage](#usage) |
| G11 | Terminals survive closing the app; agents auto-resume | D6, D10, D41, D42 | [Core daemon](#core-daemon) |
| G12 | No splits: one terminal, tabs per worktree | D26 | [UI › Layout](#layout) |
| G13 | Terminal-only: no chat, ACP, remoting, MCP | D2, D47 | [Non-goals](#non-goals-d2) |
| G14 | Correctness > minimal/maintainable > potato performance | D5, D15, D23 | [Performance budgets](#performance-budgets) |
| G15 | CLI named `zookeepr`; two binaries | D13 | [Repository layout](#repository-layout) |
| G16 | Sibling worktree location | D33 | [Worktree create flow](#create-flow) |
| G17 | Standard Windows build (native MSVC) | D17 | [Build](#build-ci-packaging-dev-setup) |
| G18 | Apache-2.0, Herdr code reusable | D19 | [Repository layout](#repository-layout) |
| G19 | Keyboard-first, palette instead of menus | D29 | [Keybindings](#keybindings) |
| G20 | Survey other ADEs before deciding | — | [What we take](#what-we-take-from-herdr--orca--other-ades-and-what-we-cut) (`research/other-ades.md`) |

### Non-goals (D2)

Chat view, ACP, remoting (SSH, mobile, cloud, bots), MCP server, split panes, mods/plugins, in-app diff/review, $-cost estimates, automatic worktree cleanup. Also out of v1: OS toasts by default (D30), settings UI (D29), arm64 (D3), signing and package managers (D55), and everything in [Deferred past v1](#deferred-past-v1).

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

- One daemon per environment (`native`, `wsl:<distro>`), identical code everywhere (D6, D7). Native Linux is the left half only: app → `zookeepr core connect` → `$XDG_RUNTIME_DIR/zookeepr/core.sock` → daemon; no keepalive.
- The app reaches **every** daemon, native included, through a `zookeepr core connect` child process speaking the framed protocol on stdio (Herdr's `hc connect` shape, `research/core-daemon.md §How Herdr does it`; `wsl.exe -d <distro> --exec …` for WSL). Endpoint resolution, autostart, lock handling, the versioned-copy launcher and `uds_windows` live **only** in `zookeepr::ipc`; the app has no socket code and never depends on the `zookeepr` crate (D14).
- The CLI talks directly to its own environment's socket (D43, D45). Inside a terminal, `PATH` starts with the daemon's versioned dir, so CLI and daemon builds always match (D11, D22).
- Terminal children end with their daemon and are auto-resumed on the next start (D10, D41). Windows: per-terminal kill-on-close jobs (a hard guarantee). Linux under systemd: the transient service's cgroup is cleaned up by systemd (default `KillMode`). Linux without systemd: SIGHUP on master close plus `killpg`, which a process that ignores SIGHUP or changes session can escape; before auto-resuming an agent the daemon checks that the recorded pid/start time is gone, and otherwise marks it `Stopped{still_running}` instead of starting a duplicate.

### State ownership

| State | Owner | Persisted in | Notes |
|---|---|---|---|
| PTYs, child processes, Job Objects | daemon | — | die with the daemon (D10) |
| Authoritative VT screen + scrollback | daemon | — | answers DA/DSR/OSC with no GUI (D8) |
| Title, cwd (OSC 7), OSC 133 marks, OSC 7501 status, bell, notify | daemon | `last_cwd` | sent as events |
| Terminal records (kind, argv, harness, session id, cwd, order, size, state, exit) | daemon | `workspace.json` | drives resume (D41) |
| Projects, worktree metadata (ports, setup approval), tab order | daemon | `workspace.json` | worktree list re-read from git (D31) |
| Agent status, completion generation, seen generation | daemon | `workspace.json` (seen) | D38, D39 |
| Pending setup approvals (`PendingSetup`) and their agent launch intent | daemon | `workspace.json` (synchronous) | D44 |
| App view (`visible`, `focused`, `selected_project`, `visible_terminal`) | app → daemon (`app.view`) | — (connection-scoped, cleared on EOF) | D36, D50 |
| Usage readings (token-free) | daemon | `usage.json` | D49 |
| Display facts (fg/bg/cursor colour, cell px, last grid) | app → daemon | `core.json` | used for query replies while headless |
| Daemon settings (shell, scrollback, resume, skills, worktrees, agents, usage switches + `usage.notice_shown`, known environments) | app → daemon (`core.settings`) | `core.json` | D9, D50 |
| Environment list, order, hidden envs | app | `config.toml`, `ui.json` | D9, D37 |
| Selection, collapse, sidebar width, window geometry, MRU, notices shown | app | `ui.json` | D9, D52 |
| Single-instance lock | app | `app.lock` | D9 |
| Cached per-env snapshot (projects, agent rows, live-agent flag) for stopped distros | app | `envs/native.json`, `envs/wsl-<hash8>.json` | lazy connect, D42 boot rule (D9) |
| Mirror VTs, render state, fonts | app | — | visible tab + LRU 2 (D8) |
| `config.toml` | user (app reads) | `config.toml` | D29, D52 |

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
├─ justfile                # fetch, dev, build, test, lint, win, win-check, win-preflight, build-win, bindgen, notices, notices-check, dist
├─ AGENTS.md               # contributor + coding-agent rules; CLAUDE.md = "@AGENTS.md"
├─ CHANGELOG.md
├─ PATCHES.md              # created only when a vendored crate patch is needed (D25)
├─ assets/fonts/           # Geist[wght].ttf, JetBrainsMono[wght].ttf, JetBrainsMono-Italic[wght].ttf, SymbolsNerdFontMono-Regular.ttf (≥ v3.5.1)
├─ assets/icons/           # zookeepr.svg, .ico
├─ dist/                   # install.sh, install.ps1, zookeepr.desktop
├─ third_party/            # gitignored; `just fetch` drops sha-pinned ghostty tarballs/zip + ConPTY nupkg here
├─ vendor/                 # only if PATCHES.md has entries
├─ .github/workflows/      # ci.yml, release.yml
├─ docs/                   # DECISIONS.md, PLAN.md, ROADMAP.md, security.md, research/
└─ crates/
   ├─ ghostty-vt-sys/      # links="ghostty-vt"; build.rs only links; committed bindings per target
   ├─ zookeepr-vt/         # safe wrapper; the ONLY crate using ghostty-vt-sys
   ├─ zookeepr-proto/      # frames + message/record types, serde only, no I/O deps
   ├─ zookeepr/            # bin: CLI + core serve|connect|keepalive|stop|restart|status
   └─ zookeepr-app/        # bin: GUI (windows subsystem)
```

| Crate | Key modules | Responsibility |
|---|---|---|
| `ghostty-vt-sys` | `build.rs`, `bindings_linux.rs`, `bindings_windows.rs` | Link libghostty-vt 1.1.0 (static on Linux, per-M0 on Windows). Bindings regenerated by `just bindgen` (maintainer-only, libclang) and committed; normal builds need no libclang. |
| `zookeepr-vt` | `terminal.rs` (new/resize/write/options), `callbacks.rs` (WRITE_PTY, TITLE, PWD, SEMANTIC_PROMPT, PROGRAM_STATUS, BELL, DESKTOP_NOTIFICATION, SIZE, COLOR_SCHEME, XTVERSION, RENDER_HOLD, RESET), `paint.rs` (port of Herdr `paint_with_reflow` + continuation export; mode 9001 read from ghostty's own mode state), `render.rs` (RenderState rows/cells, dirty bits, row ids), `input.rs` (key/mouse/focus/paste encoders incl. win32-input), `text.rs` (plain formatter for `read`, selection) | Safe API used by daemon (authoritative VT) and app (mirror). |
| `zookeepr-proto` | `frame.rs` (codec, 16 MiB cap), `msg.rs` (management envelope, hello/welcome, requests, events), `model.rs` (`EnvId`, `ProjectId`, `WorktreeId`, `TermId`, records), `status.rs`, `usage.rs`, `error.rs` | Shared by CLI, daemon and app. Pure types + codec over byte slices: no I/O deps and no optional I/O feature (CI check). |
| `zookeepr` | `cli/` (clap verbs), `ipc/` (server, client, endpoint resolution, autostart launcher, versioned copy, bridge, keepalive, systemd-run / detached spawn; the only place these exist), `pty/` (`unix.rs` rustix, `conpty.rs`, `job.rs`), `env/` (shell detection, terminal env, shell-integration scripts), `git/` (only spawner of git, parsers), `worktree/` (create/remove/prune, `.worktreeinclude`, setup/teardown, ports), `agent/` (status store, harness table, wait, skill + `GUIDE.md`), `usage/` (scheduler, claude/codex/copilot, http), `store/` (workspace.json, core.json, usage.json, atomic writes), `core/` (lifecycle, start classification, resume engine, pending setups, idle exit, `restart_if_idle`) | D14 modules plus `cli` and `core`. Platform `#[cfg]` only in `pty/`, `ipc/platform/`. |
| `zookeepr-app` | `conn/` (per-env connection over a `core connect` child for every env, reconnect backoff, WSL deploy over the `wsl.exe` pipe), `wsl.rs` (registry discovery, UNC↔Linux path strings), `mirror.rs` (attach/LRU 2), `ui/` (`root.rs`, `topbar.rs`, `tabs.rs`, `sidebar/{envs,attention,tree,agents,usage}.rs`, `palette.rs`, `text_input.rs`, `terminal_view.rs`, `grid_paint.rs`, `sprites.rs`, `fonts.rs`, `theme.rs`, `actions.rs`), `config.rs`, `ui_state.rs` (`ui.json`, `envs/*.json`, `app.lock`), `notify.rs` | GUI only. Never depends on `zookeepr`; no socket code (D14). |

Dependency rules (CI-enforced with `cargo tree`): `zookeepr-app` ↛ `zookeepr`; `zookeepr-proto` ↛ `ghostty-vt-sys`/`zookeepr-vt`/`ureq`; only `zookeepr-vt` uses `ghostty-vt-sys`. Copied Herdr files carry "Derived from herdr-… <path>, Apache-2.0; modified" headers (D19). `AGENTS.md` carries Herdr-core's rules: deciding code separate from IO, platform code only in `platform/`, no abstraction before a second caller, files < 32 KB, tests isolated via `ZOOKEEPR_HOME`, no tokio, no new dependency without a stated reason (`research/architecture.md §12`).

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
  Draining --> Exited: admission closed, PTYs hung up, state flushed, clean flag set
  Serving --> Crashed: panic, kill, VM shutdown or logoff
  Crashed --> [*]: next client autostarts; Classifying sees an unclean previous run
  Exited --> [*]
```

### Autostart, locks, idle exit (D10)

1. A client (`core connect` or the CLI; the statusline reporter never autostarts) resolves the endpoint in `zookeepr::ipc` and connects. On `ENOENT`/`ECONNREFUSED`: take `spawn.lock` (blocking, 15 s), retry connect, ensure the versioned copy, spawn `core serve` detached ([Detaching per OS](#detaching-per-os)), wait ≤ 15 s for the socket (the app's WSL hello timeout is 45 s to cover a cold VM, `research/core-daemon.md §Start, connect, stop`). `core status` and `core stop` never autostart; `core restart` autostarts only the new build after the old one exits.
2. `core serve` takes `core.lock` with `File::try_lock`. Busy → exit 0. Only the lock holder may unlink a stale socket and bind (Orca's rule).
3. Startup order (crash-loop protection must be durable before anything can crash again):
   1. Read the previous `core.json` and `workspace.json` (with `.bak` recovery, [Atomic writes](#atomic-writes-d53)).
   2. Classify the start ([table](#persistence-and-auto-resume-d41)).
   3. **Synchronously** commit the new `core.json`: pid, build, proto, boot id, start time, `clean_exit=false`, and the updated `unclean_starts_ms` window. Nothing is spawned before this write (and its directory fsync) returns.
   4. Reconcile every persisted terminal state explicitly: `Running`, `Pending` and `Backoff` from the previous run become `Lost` (or `Stopped{…}` if not resumable); `Exited` and `Stopped` stay. Reconcile `PendingSetup` records: `setup_running` becomes `setup_failed{interrupted}` (setup is never silently re-run); `agent_pending` re-queues its agent once.
   5. Bind the socket, then resume (unless safe mode), then serve.
4. Idle exit: 0 live terminals **and** 0 pending recoveries/launches/mutations **and** 0 counted clients for 60 s → clean exit. Connections whose handshake `client` is `keepalive` or `reporter` are not counted; the roles exist for lifecycle accounting, not security (D10). A `PendingSetup` in `needs_approval` does not keep the daemon alive: it is durable and reappears on the next start.
5. Shutdown: `core.stop` → terminals marked `Stopped{user}` (no resume). `core.restart`, an accepted `restart_if_idle`, SIGTERM and logout are **planned resumable shutdowns** → terminals marked `Lost`. All paths first close admission (new requests get `busy`), hang up PTYs (close jobs on Windows), flush state synchronously, set `clean_exit=true`, exit; the socket file is left for the next lock holder.
6. Crash: no handler. Lifecycle state that affects resume eligibility was already committed synchronously; only cosmetic metadata (titles, cwd, seen) can be ≤ 500 ms stale. The app sees EOF, reconnects with backoff 0, 1, 2, 5, 10, 30 s (≤ 5 attempts/60 s); reconnecting autostarts.

### Detaching per OS

- **Windows.** The process chain is **GUI → jobbed bridge → detached daemon**. The app creates one Job Object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_BREAKAWAY_OK` and puts only bridges (`core connect`, `wsl.exe` bridges) and disposable helpers in it, so they die with the app. The bridge's launcher spawns `core serve` with `CreateProcessW(DETACHED_PROCESS | CREATE_BREAKAWAY_FROM_JOB | CREATE_SUSPENDED)` (`CREATE_NO_WINDOW` is ignored with `DETACHED_PROCESS`), a `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` of NUL + log handle only, and **no** new process group (it would disable Ctrl+C for children). Before resuming the suspended daemon, the launcher checks membership with `IsProcessInJob(child, app_job)`: if the daemon is in our kill job it is terminated and the start fails with `breakaway_denied`. Falling back into the app's kill job is never accepted. If an **outer** launcher job (VS Code, some terminal hosts) forbids breakaway, the spawn fails with `ERROR_ACCESS_DENIED` and the start fails with `breakaway_denied` (UI: "can't start a persistent core from inside <launcher>; start zookeepr from the Start menu"). Each terminal runs in its **own** kill-on-close Job Object whose only handle the daemon holds: closing a tab terminates that tree; daemon death closes every handle and kills everything, so a resume never duplicates a live `claude --resume` (D10). Child env is rebuilt per spawn from the registry (`CreateEnvironmentBlock`) so PATH changes appear without a daemon restart. The daemon refuses to run elevated unless `ZOOKEEPR_ALLOW_ELEVATED=1`. M0.S5 exercises this exact chain from Explorer, Windows Terminal and VS Code (herdr-core `platform/windows.rs:771-860`).
- **Linux / WSL with systemd** (`/run/user/$UID/systemd/private` exists): a transient **service**, never `--scope`:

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

  The env is an explicit **allowlist** resolved by the launcher (instance paths, env id, and the session facts the daemon needs: `HOME`, `USER`, `SHELL`, `XDG_RUNTIME_DIR`, `LANG`, `WSL_DISTRO_NAME`, `WSL_INTEROP`); the caller's environment is never copied wholesale. `<instance8>` is a hash of the resolved instance root, so two isolated `ZOOKEEPR_HOME`s of the same build get different units. No `KillMode=process`: the default control-group cleanup ends every descendant when the service stops, and the launcher waits for an old unit to be inactive before a replacement recovers. The daemon verifies on start that the socket path it was given equals the one it resolves; a mismatch exits with an error rather than serving the wrong instance.
- **Linux / WSL without systemd:** double-fork + `setsid`, stdio → `/dev/null` + `core.log`, same allowlisted env. Weaker cleanup guarantee (see [Architecture](#processes)).
- No env capture on Unix: shells are login shells and agents run through a login-shell wrapper (D40). Linger is documented, never enabled by us.

### WSL deploy, connect, keepalive

Discovery (app): registry `HKCU\Software\Microsoft\Windows\CurrentVersion\Lxss\{GUID}` (`DistributionName`, `Version`, `DefaultDistribution`), never boots WSL or triggers the installer; fallback `wsl.exe -l -q` with `WSL_UTF8=1` + UTF-16LE detection; `docker-desktop*` filtered; running state via `wsl.exe -l --running -q` at app start and when the switcher opens, never polled (D37, `research/terminal-core.md §E`).

Connect sequence for `wsl:<D>`, run only when the distro is already running (`wsl.exe -l --running -q` never boots), the user selects or starts it, or at app start its cached snapshot had live agent terminals (D42):

1. Probe: `wsl.exe -d D --exec /bin/sh -c 'printf "%s\n" "$HOME"; test -x "$1" && test "$(readlink "$2")" = "$1"' sh <bin> <link>` (`CREATE_NO_WINDOW`, 45 s timeout), where `<bin>` = `<root>/core/<ver>-<hash8>/zookeepr`, `<link>` = `<root>/bin/zookeepr`, `<root>` = `$HOME/.local/share/zookeepr` (or the isolated instance root, below).
2. If the binary is missing, deploy by pipe (D54), with the expected length `N` and SHA-256 `S` of `linux/zookeepr` as arguments and the bytes on stdin:

   ```sh
   set -eu
   d="$root/core/<ver>-<hash8>"; mkdir -p "$d" "$root/bin"
   t=$(mktemp "$d/.z.XXXXXX"); trap 'rm -f "$t"' EXIT
   head -c "$N" >"$t"
   test "$(wc -c <"$t")" -eq "$N"
   test "$(sha256sum "$t" | cut -d" " -f1)" = "$S"
   chmod 755 "$t"; mv -f "$t" "$d/zookeepr"; trap - EXIT
   ```

   Then, **always** (also when the binary already existed), reconcile the stable link: `mkdir -p "$root/bin"; ln -sfn "$d/zookeepr" "$root/bin/zookeepr.tmp"; mv -Tf "$root/bin/zookeepr.tmp" "$root/bin/zookeepr"`. A corrupt existing binary (fails `core --version` handshake) is re-deployed. Never `/mnt/c`, never cache dirs. GC keeps the newest two dirs not in use.
3. Bridge: `wsl.exe -d D --exec <bin> core connect` (absolute path; `--exec` avoids `$` expansion and `--cd` pitfalls). stderr lines → app log `bridge[D]`. The bridge is a dumb byte pump; the handshake is end-to-end app↔daemon, so a newer bridge can talk to an older daemon.
4. Keepalive (D7) is **the daemon's job**, the same whether the first client was the app or a headless CLI. On start, the WSL daemon launches its Windows-side keeper through WSL interop: `setsid <wsl.exe via $WSL_INTEROP / /mnt/c/Windows/System32/wsl.exe> -d "$WSL_DISTRO_NAME" --exec <bin> core keepalive`, detached from the daemon's session so it survives the CLI's shell. The keeper connects back as `client:"keepalive"`, blocks, and exits on daemon EOF; the daemon accepts one and refuses a second with `refused{already}`. If the keeper disconnects while the daemon lives, the daemon relaunches it with backoff. Until a keeper is connected, and whenever interop is unavailable (`WSL_INTEROP` unset, binfmt lost), the daemon reports `persistence:"degraded"` in `welcome`, `status` and every terminal-creating result (`terminal new`, `agent spawn`, `worktree create`); the UI shows `⚠ not durable` on the environment segment. A terminal is reported durable only after the keeper is connected. Effect: the distro lives exactly as long as its daemon; after idle exit the distro stops ~15 s later, the VM ~60 s later (`instanceIdleTimeout`/`vmIdleTimeout` defaults). Windows-side detachment of the interop-launched `wsl.exe` is verified in M0.S5 (CLI start, close every WSL window, wait past the idle timeout, reconnect to the same PTY).
5. Isolated instances: when the Windows app runs with `ZOOKEEPR_HOME=<h>`, the WSL-side instance root is `$HOME/.zookeepr-home/<hash8 of the full normalized Windows path of h>`, passed as `ZOOKEEPR_HOME` via `--exec env …` to deploy, connect and (through the daemon) keepalive alike (D52). Two Windows dev homes with the same basename never share WSL state.

Headless D42: the app is the only writer of `envs/*.json`, so a WSL agent created while the app is closed only triggers the post-reboot boot rule if the app saw it before shutdown. This is accepted for v1 (no login autostart, open question 1); `zookeepr status` inside the distro and the reconnect snapshot show everything that did resume.

### Upgrades and versioned copies (D11)

- Daemons only run from `…/zookeepr/core/<ver>-<hash8>/` (Windows `%LOCALAPPDATA%\zookeepr\core\<ver>-<hash8>\{zookeepr.exe, conpty\, ghostty-vt.dll?}`, Linux `$XDG_DATA_HOME/zookeepr/core/<ver>-<hash8>/zookeepr`, WSL per D54). The launcher in `zookeepr::ipc` copies from the install dir (tmp + rename, idempotent). This sidesteps Windows exe/DLL locks and Linux `ETXTBSY` during app updates; terminals' `ZOOKEEPR_BIN_DIR` points into it.
- **Stable management envelope.** `hello`/`welcome`/`refused`, `core.status`, `core.stop` and `core.restart` use a small envelope that every protocol version accepts and that never changes shape ([Protocol](#handshake-and-versioning)). A client of any version can therefore stop or restart a mismatched core, even outside N/N−1.
- Handshake outcomes in the app: daemon proto ∈ {N−1, N} → connected; if daemon build ≠ app build, mark "core update pending". The app then calls **`core.restart {if_idle:true}`** (`restart_if_idle`), an atomic daemon-side transition: the daemon first stops admitting new work (new spawns/mutations get `busy`), then returns `busy` (and reopens admission) if any live terminal, pending recovery, pending launch or in-flight mutation exists; otherwise it acknowledges and drains. The app never decides from a `live_terminals` snapshot. On `busy`: banner **"Restart core (N terminals; agents resume)"**, never automatic; the user's confirmation sends `core.restart {if_idle:false}`. Daemon proto outside {N−1, N} → `mismatch` state with the same banner; the restart goes through the management envelope; nothing else works until then.
- No holder processes, no live handover (deferred). The PTY module sits behind a seam so a Herdr-style holder can be added later (`research/core-daemon.md §3`).

### Persistence and auto-resume (D41)

Start classification from the previous `core.json` (read before anything is written):

| Class | Condition | Resume? |
|---|---|---|
| `clean` | previous run set `clean_exit=true` (planned restart/stop, SIGTERM) | `Lost` terminals yes; `Stopped` no |
| `reboot` | boot id changed: Linux `/proc/sys/kernel/random/boot_id`; Windows the persisted boot time (`now − GetTickCount64()`) differs by more than 30 s, never exact equality | yes |
| `crash` | unclean, same boot | yes |
| `crash_loop` | ≥ 3 entries in `unclean_starts_ms` within the last 5 min | **safe mode**: nothing resumes; UI banner "crashed repeatedly — Resume all" |

The crash-loop window is a rolling list of wall-clock start times of unclean starts and does not depend on boot-id equality, so a misclassified reboot cannot hide a crash loop; a `reboot` only clears entries older than the boot.

**Write discipline.** Synchronous (temp + fsync + replace, before the call returns or the next spawn): the startup marker and crash window, terminal creation, every terminal state transition that changes resume eligibility (`Running`, `Exited`, `Stopped`, `Lost`, backoff counters, retry eligibility), session-id capture, `PendingSetup` transitions, project add/remove. Debounced 300–500 ms: titles, cwd, order, seen, display facts.

```mermaid
stateDiagram-v2
  [*] --> Pending: spawn or resume scheduled
  Pending --> Running: process started
  Pending --> Backoff: spawn failed
  Running --> Backoff: resume attempt failed early (non-zero exit or signal under 10 s, no user stop)
  Backoff --> Pending: delay 1.5, 3, 6, 12, 30, 60 s
  Backoff --> Stopped: 5 consecutive failures (resume_failed)
  Running --> Exited: program exited (any code, any time) or killed by user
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

| Kind | Respawned as | cwd |
|---|---|---|
| `shell` | login shell with shell integration | `last_cwd` → start cwd → home |
| `agent` | harness resume argv with stored session id, via login-shell wrapper; resume argv comes **only** from the built-in harness table (D41) | worktree path (Codex resume is cwd-scoped) |
| `command`, `setup` | fresh login shell with a dim line "previous command `…` ended; not re-run" | `last_cwd` |

Order: all shells, then agents most-recently-active first, `max_parallel_agents = 2` at once; the next starts after the previous emits output or after 3 s. A missing worktree → `Stopped{worktree_missing}`. Only `Lost` terminals resume; `Exited` never auto-resume (D41). CLI-spawned terminals while the app is closed use the last grid the app reported for that env, else 120×32.

### Security

- Same OS user only (D45). Unix: socket dir 0700 + owner check, `SO_PEERCRED` uid must equal ours; reject otherwise. Windows: `%LOCALAPPDATA%\zookeepr\run\` created with an explicit owner-only DACL (do not rely on inheritance), and the socket file's own ACL is checked too; M0 tests that a second local user is denied (`research/_factcheck-stack.md`).
- Never TCP, no token. **Trust model, stated plainly in `docs/security.md`:** access to the socket is **full terminal control**: anything running as you (including every agent in every tab) can create terminals, type into any terminal, read any screen and run commands as you. Agents are **not isolated from each other**: one agent can read or drive another's terminal. The `client` role in the handshake is lifecycle accounting, not authentication. `workspace.json` contains argv/cwd/status text; scrollback stays in memory and is never written to disk (D23).
- Tokens never leave the daemon process or get logged (D51). Repo-supplied commands need SHA-256 approval (D34). Resume argv never comes from repo or user strings, nor from terminal output (Codex OSC 7577 yields only a validated UUID); terminal env is never persisted. OSC 52 clipboard **writes** and reads are disabled in v1 (D44).

---

## Protocol

Crate `zookeepr-proto`; one protocol for app, bridge, keepalive, CLI and statusline reporter (D46). **This section and the [CLI command table](#command-table) are the canonical implementation contract**; research docs are background only.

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

### Handshake and versioning

```json
→ {"hello":{"proto_min":3,"proto_max":4,"client":"app|cli|bridge|keepalive|reporter","build":"0.4.0+1a2b3c4d","caller":{"terminal":"t_9f2c1a00","cwd":"/home/u/app"}}}
← {"welcome":{"proto":4,"build":"0.4.0+1a2b3c4d","pid":4242,"started_ms":1765612345123,
   "env":{"id":"wsl:Ubuntu","kind":"wsl","home":"/home/u","shell":"/bin/zsh","uid":1000},
   "ghostty":"1.1.0","features":[],"safe_mode":false,"live_terminals":5,"persistence":"durable","warnings":[]}}
← {"refused":{"code":"proto_mismatch","have":2,"build":"0.3.1+…","live_terminals":5}}
```

- **Stable management envelope (D11).** `hello`, `welcome`, `refused` and the three management requests `core.status`, `core.stop {}` and `core.restart {if_idle}` have a frozen shape: they are accepted by every daemon regardless of negotiated `proto`, even after `refused`. Only fields are ever added. This is how a client of any version stops or restarts a mismatched core.
- A daemon speaks exactly one `proto`. The app sends `[N−1, N]` and accepts either (D11); CLIs send their own `[N, N]` (in-terminal CLIs always match; a global install may not — then exit 3 with hint "run `zookeepr core restart`").
- Within a `proto`, changes are additive: `#[serde(default)]`, unknown fields ignored, optional behaviour behind `features`. Breaking change → bump `proto`. CI runs a pinned earlier-protocol daemon fixture (the previous release once one exists) against the new app, including an N−2 daemon driven only through the management envelope.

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
- **Logical input is all-or-nothing.** Each app→daemon DATA frame, and each `terminal.send`/`agent.send`, is one logical input admitted whole into the PTY writer queue or rejected whole (cap 1 MiB per input, 8 MiB per queue). A rejected raw input produces an `input_rejected {terminal, stream, bytes, reason:"overflow"|"too_large"|"not_running"}` event on stream 0; `send` gets `input_overflow`. A bracketed paste is therefore never cut between its start and end markers. Reply capacity on stream 0 is reserved separately from input.
- **Bridge EOF semantics.** When either end of a `core connect` bridge closes (app stdin EOF, app death, daemon socket EOF), the bridge `shutdown`s the socket in both directions, closes its inherited handles and exits; the daemon sees EOF and drops the client from the idle count. The daemon `shutdown`s client sockets it drops, which unblocks a writer stuck on a full pipe.

The app creates a fresh mirror VT per paint, registers **no** `WRITE_PTY` callback (its replies are dropped; only the daemon answers queries), attaches the visible tab and keeps an LRU of 2 attached; others are detached and cost the app nothing.

### Requests (stream 0)

`{"id":7,"m":"worktree.create","p":{…}}` → `{"id":7,"ok":{…}}` or `{"id":7,"err":{"code":"dirty_worktree","message":"…","hint":"…"}}`. CLI verbs map to methods (`zookeepr worktree create` ⇔ `worktree.create`) and to palette action ids (D29); the exceptions are listed in the [command table](#command-table). There is **no generic `exec` method**: git, setup/teardown and helper subprocesses run only through the daemon-internal runner.

**Long operations.** `worktree.create`, `worktree.remove`, `worktree.prune`, `usage.refresh` and `core.restart` return an operation id immediately on request (`{"id":7,"op":"op_3f1a"}` progress frame) and their final result later on the same request id. The operation continues if the client disconnects; its final result is kept for 10 min and can be fetched with `op.result {op}` (also emitted as an `op.done` event), so a CLI that timed out reports `timeout` with the op id in `hint` instead of encouraging a blind retry.

| Method | Params → result | Used by |
|---|---|---|
| `core.status` | management envelope → `{running:true, build, proto, pid, env, started_ms, start_class, safe_mode, live_terminals, persistence, app_attached, warnings, paths}` | app, `status`, `core status` |
| `core.stop` | management envelope → `{stopped, terminals}` (terminals `Stopped{user}`) | `core stop`, "Quit and stop all terminals" (D12) |
| `core.restart` | management envelope, `{if_idle}` → ok (draining; terminals `Lost`) \| `busy {live_terminals, pending}` | app upgrade flow (`if_idle:true`), `core restart`, restart banner (`if_idle:false`) (D11) |
| `core.settings` | `{shell, shell_integration, scrollback, resume, skills, worktrees, agents, usage:{…, notice_shown}, envs_known}` → ok | app on connect and on change (D9, D50) |
| `core.resume_all` | → ok, leaves safe mode, resumes every `Lost`/`Stopped{safe_mode}` terminal | app banner, `agent resume --all` |
| `op.result` | `{op}` → final result or `pending` | CLI after a timeout |
| `display.set` | `{fg, bg, cursor, palette, cell:[w,h], grid:[cols,rows]}` → ok | app on connect / theme / font change |
| `events.subscribe` | → `{seq, projects, worktrees, terminals, agents, pending_setups, usage, core}`; events follow | app |
| `app.view` | `{visible, focused, selected_project?, visible_terminal?}` → ok; `visible` is true only on the connection of the **selected** environment while the window is shown; connection-scoped, cleared on EOF | app on every change (git refresh D36, seen D39, usage predicate D50) |
| `app.activate` | `{project?, worktree?, terminal?}` → `{shown:bool}` | second `zookeepr-app` launch, via the native core (D9) |
| `env.list` | → `[Env]` (own env + `envs_known` last pushed by the app, marked `reachable:false`) | `env list` |
| `fs.complete` | `{prefix}` → `[path]` | palette add-project prompt |
| `project.add` / `project.list` / `project.remove` / `project.update` | see CLI; `update` = rename/order | CLI, app |
| `worktree.list` / `worktree.current` / `worktree.create` / `worktree.remove` / `worktree.prune` | see CLI | CLI, app |
| `worktree.approve_setup` | `{worktree, sha256}` → `PendingSetup`; hash revalidated against the current `.zookeepr.toml`, then setup and any agent intent run exactly once | app approval prompt (D34, D44) |
| `worktree.cancel_setup` | `{worktree}` → ok (record `completed{cancelled}`, agent intent dropped) | app approval prompt |
| `git.refresh` | `{project?, worktree?}` → ok (status events follow) | app focus / triggers (D36) |
| `terminal.new` / `terminal.list` / `terminal.send` / `terminal.read` / `terminal.close` | see CLI | CLI, app |
| `terminal.attach` | `{id, cols, rows, owner}` → `{stream}` | app |
| `terminal.update` | `{id, title?, order?, seen?}` → record | app (rename, reorder, seen) |
| `terminal.resume` | `{id}` → record (`conflict` if running) | app Resume button, `agent resume <id>` |
| `terminal.kill` | `{id, signal}` → ok (record → Exited, tab stays) | app |
| `agent.spawn` / `agent.list` / `agent.send` / `agent.output` / `agent.wait` / `agent.clear` | see CLI | CLI, app |
| `notify` | `{title?, body}` → `{shown}` | CLI |
| `usage.show` / `usage.refresh` | see CLI | CLI, app ↻ |
| `usage.claude_statusline` | `{terminal, config_dir?, five_hour?, seven_day?}` → ok | reporter (D48) |

Requests that create entities accept `focus:bool`; on success with `focus:true` the daemon routes a `focus_requested` event to the attached app.

### Events (stream 0, no `id`, monotonically increasing `seq`)

| `ev` | Data | Notes |
|---|---|---|
| `upsert` | `{kind:"project"\|"worktree"\|"terminal"\|"pending_setup", value}` | full record; title/cwd/state coalesced ≤ 4 Hz per terminal; never implies focus |
| `remove` | `{kind, id}` | |
| `status` | `{terminal, status}` | OSC 7501 root record + display state + generations (D38, D39) |
| `activity` | `{terminal}` | unseen output, ≤ 1 Hz |
| `bell` / `notify` | `{terminal?, title?, body}` | BEL, OSC 9/777, `zookeepr notify` |
| `focus_requested` | `{env, project?, worktree?, terminal?}` | sent only to the current app connection; dropped (result `shown:false`) when no app is attached, never queued for later |
| `app.activate` | `{project?, worktree?, terminal?}` | native core → attached app: raise and focus the window |
| `input_rejected` | `{terminal, stream, bytes, reason}` | raw input refused whole (D46) |
| `op.done` | `{op, ok\|err}` | final result of a long operation |
| `usage.changed` | `{env, readings}` | only on change (1 % rounding) |
| `core` | `{safe_mode, resuming:[ids], persistence, warnings}` | banners |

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
| Windows (`x86_64-pc-windows-msvc`), default | official `ghostty-vt-1.1.0-x86_64-windows-gnu.zip`: link the **import lib**, ship `ghostty-vt.dll` beside both exes and in the versioned core dir | no Zig on Windows. MSVC `link.exe` cannot link the GNU static lib (lib.ghostty.org/vt/installing.html) |
| Windows, M0 alternative | Zig-built `x86_64-windows-msvc` static lib (herdr-core `ghostty-sys/build.rs`) | adopted only if the M0 spike builds and passes tests with Zig 0.17.x |

- `build.rs` never downloads; missing `third_party/` → "run `just fetch`". Zig version in the CI cache key. `-Dcpu=baseline` always (potatoes; SIMD dispatches at runtime). `rerun-if-env-changed=ZIG`.
- OSC 7501 is confirmed in the pinned version: the 1.1.0 header defines `GHOSTTY_TERMINAL_OPT_PROGRAM_STATUS` (47) and documents the `OSC 7501;?` probe reply through `WRITE_PTY`. 1.1.0 also tracks DEC mode 9001 itself and exports parser continuations. M0 only verifies the integration (callback fires, probe reply reaches the PTY, both directions through bundled ConPTY), not the API's presence.

### `zookeepr-vt` usage

| Use | Daemon (authoritative) | App (mirror) |
|---|---|---|
| Options | scrollback 10,000 lines / 8 MiB, kitty image storage 0, mode 2027 default on, `#000` bg, **continuation tracking on** (bounded) before the first write | same scrollback cap (paint never exceeds it) |
| `WRITE_PTY` | registered: DA1/DA2, DSR, XTVERSION `zookeepr <ver>`, OSC 10/11 (from display facts), CSI 14/16/18 t, mode 2048, `OSC 7501;?` | **not registered** (replies dropped) |
| Callbacks | TITLE, PWD (OSC 7, 9;9, 1337 CurrentDir), SEMANTIC_PROMPT (133 + exit code), PROGRAM_STATUS, BELL, DESKTOP_NOTIFICATION (9/777), RESET, bounded unknown-OSC callback for Codex OSC 7577 (D40); CLIPBOARD_WRITE and CLIPBOARD_READ **denied** (OSC 52 off in v1, D44) | none needed |
| Output | paint (`paint_with_reflow` port) + continuation appended last, plain formatter for `terminal.read` | RenderState rows/cells, selection, key/mouse/focus/paste encoders |
| Mode 9001 (win32-input) | tracked by ghostty | read from the mirror's ghostty mode state; because `ghostty_key_encoder_set_from_terminal` resets the win32-input option, the app re-applies it explicitly after every `set_from_terminal`; no separate mode scanner or second 7501 parser |

### PTY layer (D20)

- **Linux/WSL** (`pty/unix.rs`, ~300 lines): `rustix::pty::openpt(RDWR|NOCTTY|CLOEXEC)`, `grantpt`, `unlockpt`, `ptsname`; slave opened `O_RDWR|O_NOCTTY|O_CLOEXEC`; `IUTF8`; `TIOCSWINSZ`; spawn via `Command::pre_exec(setsid; ioctl(0, TIOCSCTTY))`. Descriptor model: **one nonblocking master** (flags are shared by `dup`s, so both sides are nonblocking by design) plus a per-terminal cancel `eventfd`/pipe. The reader blocks in `poll([master POLLIN, cancel])`, then reads until `EAGAIN`; the writer blocks in `poll([master POLLOUT, cancel])` when the kernel buffer is full. Idle terminals cost zero wakeups; `EAGAIN` is never treated as failure. **Reaping is independent of EOF**: the waiter thread `waitpid`s the direct child; on its exit the reader drains for up to 200 ms (bounded final output), then the terminal is closed and the exit event sent, even if a background descendant still holds the slave open (that descendant gets `SIGHUP` via `killpg`). Kill = `killpg(SIGHUP)` + foreground group, `SIGKILL` after 500 ms. Foreground/cwd on demand via `tcgetpgrp` + `/proc/<pgid>/{comm,cwd}`; never polled.
- **Windows** (`pty/conpty.rs`, ~350 lines): load `CreatePseudoConsole`/`ResizePseudoConsole`/`ClosePseudoConsole` from the bundled `conpty\conpty.dll` by **full path** (`LoadLibraryExW`), `OpenConsole.exe` at `conpty\x64\`; fallback kernel32 → `welcome.warnings += "conpty_inbox"` (status degraded). `dwFlags = 0` (no `INHERIT_CURSOR` hang). Child: `EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | CREATE_SUSPENDED`, `STARTF_USESTDHANDLES` with invalid handles, assign to the terminal's job, resume. `PATH`+`PATHEXT` resolution, agents per [Harness table](#harness-table) (real `.exe` or node entry before any shim); `.cmd`/`.bat` via `cmd.exe /d /s /c` using std's BatBadBut-safe escaping. Close order: waiter calls `ClosePseudoConsole` while the reader keeps draining. Ctrl+C = byte `0x03`; hard kill = `TerminateJobObject`. All non-PTY helpers (`git.exe`, `wsl.exe`) use `CREATE_NO_WINDOW`.
- **Bundled ConPTY**: `Microsoft.Windows.Console.ConPTY` nupkg, version picked in M0 from 1.24.260710001 (Herdr's pin) or newer after verifying OSC 7/133/7501 and replies pass both ways; sha256-pinned in `just fetch`. OpenConsole sends DA1 at start, so `WRITE_PTY` is wired before the first read.

### Shell integration (D21)

Scripts are embedded in `zookeepr` and written to the versioned core dir (`…/core/<ver>-<hash8>/shell/`). Never edits user rc files; existing hooks preserved (prepend, never overwrite `PROMPT_COMMAND`).

| Shell | Injection | Emits |
|---|---|---|
| bash ≥ 4.4 | `bash --rcfile <dir>/zookeepr.bash -i`; for login, the script first sources `/etc/profile` and the first of `~/.bash_profile`/`~/.bash_login`/`~/.profile` | OSC 7, 133 A/B/C/D |
| zsh | `ZDOTDIR=<dir>/zsh`, user's saved in `ZOOKEEPR_USER_ZDOTDIR`; our `.zshenv` restores it and adds `precmd`/`preexec` via `add-zsh-hook` | 7, 133 |
| fish ≥ 3.1 | prepend `<dir>/fish` to `XDG_DATA_DIRS`; `vendor_conf.d/zookeepr.fish` | 7, 133 |
| pwsh / Windows PowerShell | `-NoLogo -NoExit -EncodedCommand <b64>` wrapping `prompt` after profiles load; UTF-8 console (works under Restricted policy) | 7, 133 |
| cmd | `PROMPT=$e]9;9;$P$e\$P$G` | OSC 9;9 cwd |

Per-environment opt-out: `shell_integration.disabled_envs`. `ZOOKEEPR_BIN_DIR` is re-prepended to `PATH` after rc files (some `/etc/profile`s reset PATH).

### Terminal environment (D22, D24)

Set: `TERM=xterm-256color`, `COLORTERM=truecolor`, `TERM_PROGRAM=zookeepr`, `TERM_PROGRAM_VERSION`, `ZOOKEEPR_TERMINAL_ID`, `ZOOKEEPR_ENV` (`native` \| `wsl:<distro>`), `ZOOKEEPR_SOCKET`, `ZOOKEEPR_BIN_DIR` (prepended to PATH), `ZOOKEEPR_ROOT_PATH`, `ZOOKEEPR_WORKTREE_PATH`, `ZOOKEEPR_WORKTREE_NAME`, `ZOOKEEPR_PORT`. Stripped: `TERM_PROGRAM*`, `TMUX*`, `WT_SESSION`, `WT_PROFILE_ID`, `VTE_VERSION`, `KITTY_*`, `GHOSTTY_*`. Default shell: Windows pwsh 7 if found, else Windows PowerShell; Unix login shell from passwd. Non-terminal vars: `ZOOKEEPR_HOME` (isolation, D52), `ZOOKEEPR_LOG` (filter), `ZOOKEEPR_ALLOW_ELEVATED`.

### Rendering pipeline (app)

1. Env reader thread receives DATA for stream s → locks that mirror VT (≤ one 64 KiB chunk) → `vt_write` → `dirty.swap(true)`; on false→true it wakes GPUI once (coalesced).
2. UI thread, at most once per vsync and only for the visible tab: `render_state.update` under the lock, release, iterate rows; rebuild `RowOp`s only for rows whose `ROW_DATA_DIRTY` is set or whose id changed (cache keyed by `ROW_DATA_ID`); render hold (mode 2026) capped at 1 s.
3. `grid_paint.rs` (Herdr port): background runs → text runs (shaped per style run, cell-positioned) → sprites (box drawing U+2500–259F, braille U+2800–28FF, powerline U+E0B0–E0BF, legacy computing subset; port of Herdr `sprites.rs`) → Nerd Font PUA icons from the bundled symbols font by glyph id, fitted to 1–2 cells → decorations → cursor (no blink) → IME preedit → 3 px scroll thumb only when scrolled. Edges snapped to device pixels.
4. Cell metrics come from the bundled font bytes via `ttf-parser`, line height ×1.15 rounded. Grayscale AA (subpixel fringes on OLED subpixel layouts). Invalidate all rows on font/scale/palette change. Tabs outside the visible + LRU 2 set are detached (no mirror) and cost the app nothing; LRU tabs keep parsing but are never painted.

### Performance defaults (D23)

Scrollback 10,000 lines / 8 MiB per terminal in the daemon; kitty graphics off; no cursor blink; no ligatures; 64 KiB read buffer; 1 MiB credit window; repaint past 4 MiB; 128 KiB thread stacks; `max_fps = 60`.

---

## UI

### Layout

One left sidebar, a terminal tab strip, one terminal; no splits, no right panel (D26; `research/ui-layout-v2.md §Mockups A`, Attention strip inserted per D26):

```
┌──────────────────────────────┬────────────────────────────────────────────────────────────────────────────────────────┐
│ ⊞ Win  │ ◆ Ubuntu !1 │ ◆ Arch │ C claude    ! │ $ pwsh       │ X codex     ● │ +                         ─   □   ✕ │ 32px: env segments | tab strip + caption buttons
│        ▔▔▔▔▔▔▔▔▔▔▔             │ ▔▔▔▔▔▔▔▔▔▔▔▔▔▔                                                                         │
├──────────────────────────────┼────────────────────────────────────────────────────────────────────────────────────────┤
│ ! C zookeepr/ui-layout   2m  │ ╭───────────────────────────────────────────────╮                                     │ Attention strip (hidden when empty)
│   approve Bash: cargo test   │ │ ✻ Welcome to Claude Code                      │                                     │
├──────────────────────────────┤ ╰───────────────────────────────────────────────╯                                     │
│ PROJECTS                   + │                                                                                        │
│ ▾ zookeepr                   │  Do you want to make this edit to ui-layout-v2.md?                                     │
│▌  ui-layout*  ↑2        ! ●  │  ❯ 1. Yes                                                                              │
│   main                    ✓  │    2. No                                                                               │
│   fix-pty        ↓1          │                                                                                        │
│ ▸ herdr-app               ●  │                         (terminal: ~130 cols × 48 rows)                               │
│ ▸ dotfiles                   │                                                                                        │
├──────────────────────────────┤                                                                                        │
│ AGENTS                     4 │                                                                                        │
│ ! C zookeepr/ui-layout   2m  │                                                                                        │
│ ✓ X zookeepr/main       41m  │                                                                                        │
│ ● Ω herdr-app/main  Arch 14m │                                                                                        │
│ ○ π dotfiles/main            │                                                                                        │
├──────────────────────────────┤                                                                                        │
│ USAGE                      ↻ │                                                                                        │
│ C  5h 42% · wk 18%   2h13m   │                                                                                        │
│ X  5h 12% · wk 48%   4d      │                                                                                        │
│ G  31%               18d     │                                                                                        │
└──────────────────────────────┴────────────────────────────────────────────────────────────────────────────────────────┘
  248 px sidebar + 1 px hairline | work column 1031 px.  C claude · X codex · π pi · Ω omp · $ shell (Nerd Font glyphs in the app)
```

Narrow (< 1024 px): sidebar 208 px, idle agents fold to `+n idle`, USAGE becomes one line `C 42 · X 12 · G 31 ↻`. < 720 px or `Ctrl+Shift+B`: sidebar hidden; the tab strip gains `≡`, a breadcrumb (click → jump palette), a `!n` chip when anything is blocked, and a usage chip only when a provider is ≥ 80 % (`research/ui-layout-v2.md §Mockups B, C`). Sidebar width drag 200–360 px, persisted.

### Sidebar sections (top → bottom, D26)

1. **Environment segmented control** (32 px, shares the top row): `icon label [!n]`; Windows `md-microsoft_windows` U+F05B3, WSL `linux-tux` U+F31A or distro logo; active = `fg_strong` + 1 px underline; stopped = `faint`; starting = `…`; hidden with one environment; overflow → icon-only, then active + `▾ n` (palette "Environment:" mode). Order: `Win`, then `wsl -l` order (D37).
2. **Attention strip**: blocked terminals oldest-first, then done-unseen; then pending setup approvals (`⚑ approve setup · project/branch`); row = glyph · harness icon · `project/branch` · age, second line the sanitized 7501 `msg` (≤ 1 line). Covers all connected environments. **Bounded to 2 visible alerts**; more → a third one-line row `+N more` that opens the palette filtered to attention items. Click/Enter jumps. Hidden when empty (`research/other-ades.md §Implications D7`).
3. **PROJECTS tree** (virtualized `uniform_list`): label row with `+` (`project.add`); project rows (chevron, name; collapsed rows show a roll-up glyph of the most urgent state); worktree rows indented 16 px: branch (short SHA if detached), `*` dirty, `↑n↓m` when non-zero (vs upstream, else base), right-aligned roll-up badges (`!n`, `✓n`, `●`), main checkout first. Order is the user's: the `project.move_up/down` and `worktree.move_up/down` actions (palette, or `Ctrl+Shift+↑/↓` while the list is focused) persist it through `project.update` / worktree metadata order; no drag-and-drop in v1. Selection `▌` 2 px marker, keyboard cursor `surface_hi`, hover `surface`. Non-git folders: no chevron, single pseudo-worktree (D37). PROJECTS always keeps a **minimum of 5 rows** (≈ 120 px); the other sections shrink first.
4. **AGENTS list**: every agent terminal across environments in **stable** tree order (env → project → worktree → tab), never re-sorted by urgency or recency, so positions don't jump under keyboard navigation; urgency lives in the Attention strip. Row: glyph, harness icon, `project/branch` (middle-truncated), `faint` env tag when not the active env, time since last change (recomputed on repaint or a 60 s tick while focused). Capped at 40 % height. Agents of unconnected environments come from the cached snapshot in `faint`.
5. **USAGE footer**: one 18 px JetBrains Mono row per account of the **selected** environment (D49), at most 3 rows; more accounts collapse into the palette usage mode. See [Usage › Display](#display-spec).

Height priority when the window is short: Attention (≤ 3 rows) and PROJECTS' minimum are kept; AGENTS shrinks to its header, then USAGE to one line, then the sidebar scrolls. Verified at short heights and 125–200 % scaling.

### Tab strip

32 px; on Windows also the custom titlebar: 46×32 caption buttons with GPUI window-control areas (Snap Layouts), drag in gaps (port of Herdr `titlebar.rs`); Linux requests SSD, CSD fallback draws buttons. Tab = harness icon (14 px Symbols NF span) · title (user rename > sanitized OSC title without spinner glyphs, ≤ 40 chars > harness/shell name) · status glyph · `✕` on hover/active. Width 88–200 px, overflow scrolls with a `+N` chip (palette filtered to this worktree). `+` opens the new-tab chooser (Shell, Claude Code, Codex, omp, Pi; last-used preselected; not-on-PATH entries `faint`). Reorder by drag or `tab.move_left/right`; order lives in the daemon. Close (`✕`, middle-click, `Ctrl+Shift+W`) kills the terminal; confirmation only for an agent in working/blocked or a shell with a foreground child (D12). Exit 0 closes the tab; non-zero keeps `[exited N] · Enter restart · Ctrl+Shift+W close`.

### Palette and action registry (D29)

`Ctrl+Shift+P`, 560 px, top-centred, the only overlay: actions (with key hints), jump (`env › project › worktree › tab`, agents, attention items), prompts (new worktree name/base, add project with path completion via `fs.complete`, rename tab, confirmations, start stopped distro, setup approval per pending worktree showing the command and its SHA-256, with Approve / Cancel), new-tab chooser, usage details, reorder project/worktree, `Send next chord to terminal` (`terminal.send_next_chord`), `Open config`, `Reload config`, `Open logs folder`, `Quit and stop all terminals`. Registry: `struct ActionDef { id: &'static str, title, keys: &'static [&'static str], ctx: Global|Terminal|List|Palette }`; ids equal CLI method names where a CLI verb exists (`worktree.create`, `agent.clear`, `usage.refresh`); keys rebindable or `"none"` in `[keys]`. Dispatch: palette → global → focused list → terminal; one root `on_key_down` matcher (avoid GPUI keymap pitfalls, Herdr G11).

### Keybindings

This table is the canonical keymap. Only `Ctrl+Shift+<key>`, `Ctrl+Tab`/`Ctrl+Shift+Tab` and `Alt+<digit>` are global; never bare `Ctrl+<key>`, `Alt+<letter>`, `Esc`, `Shift+Tab`, F-keys or `Ctrl+Shift+-` (= `Ctrl+_` undo). Every chord is rebindable or disabled (`"none"`) under `[keys]` (D29).

**Known harness collisions.** Pi on native Linux uses `Ctrl+Shift+P` (previous model) and `Ctrl+Shift+O` (reverse tree filter), which are zookeepr's `palette.open` and `project.add`. Remedies: the palette action **Send next chord to terminal** (the next chord bypasses global dispatch and goes to the focused terminal once), or rebinding, e.g. `[keys] "project.add" = "none"`. Claude's `Shift+Tab` and `Ctrl+_` undo, readline digit arguments (`Alt+<digit>`, open question 3) and Codex/omp defaults are checked against this table in M1/M3 manual tests.

| Action | Keys | Notes |
|---|---|---|
| `palette.open` | `Ctrl+Shift+P` | |
| `tab.new` | `Ctrl+Shift+T` | chooser; Enter = last kind |
| `tab.close` | `Ctrl+Shift+W` | D12 confirmation rule |
| `tab.mru_next` / `tab.mru_prev` | `Ctrl+Tab` / `Ctrl+Shift+Tab` | MRU across all tabs (D29), hold Ctrl to keep cycling |
| `tab.next` / `tab.prev` | `Ctrl+Shift+PageDown` / `Ctrl+Shift+PageUp` | positional, within the worktree |
| `tab.select_n` | `Alt+1…8`, `Alt+9` = last | rebindable (readline digit-argument clash, DECISIONS open question 3) |
| `worktree.next` / `worktree.prev` | `Ctrl+Shift+]` / `Ctrl+Shift+[` | visible tree order |
| `worktree.create` | `Ctrl+Shift+N` | palette prompt |
| `project.add` | `Ctrl+Shift+O` | path prompt with completion |
| `sidebar.focus` / `agents.focus` | `Ctrl+Shift+E` / `Ctrl+Shift+A` | list keys: ↑↓ ←→ Enter Esc, `[`/`]` env, Delete remove |
| `agent.next_attention` | `Ctrl+Shift+J` | blocked oldest-first, then done-unseen; independent of list order |
| `agent.clear` | `Ctrl+Shift+K` | Clear status (D39) |
| `sidebar.toggle` | `Ctrl+Shift+B` | layout C |
| `project.move_up` / `project.move_down`, `worktree.move_up` / `worktree.move_down` | `Ctrl+Shift+↑` / `Ctrl+Shift+↓` in a focused list | persisted user order (D26) |
| `terminal.send_next_chord` | palette only | next chord goes to the terminal (Pi collisions) |
| `edit.copy` / `edit.paste` | `Ctrl+Shift+C` / `Ctrl+Shift+V` | right-click copy/paste too |
| `zoom.in/out/reset` | `Ctrl+wheel`, palette | no chord |

### Theme tokens

OLED, true `#000`, 1 px hairlines, radius 0 (palette 2), no gradients/shadows/animations/spinners (D27):

| Token | Hex | Use |
|---|---|---|
| `bg` | `#000000` | everything |
| `surface` | `#0c0c0c` | palette, row hover |
| `surface_hi` | `#161616` | keyboard-cursor row only |
| `border` / `border_focus` | `#1c1c1c` / `#3a3a3a` | hairlines / palette border |
| `fg` / `fg_strong` | `#d0d0d0` / `#f0f0f0` | text / active tab, active segment, `▌`, `accent` |
| `muted` / `faint` | `#8a8a8a` / `#4a4a4a` | inactive, labels, times / ↑↓, separators, stale, stopped env |
| `working` | `#e5c07b` | `●` (U+EA71) |
| `blocked` | `#f0705f` | `!`, `✗` error (U+EA87), `!n`, title count |
| `done` | `#76a8ff` | `✓` (U+EAB2) |
| `idle` | `#5c5c5c` | `○` (U+EABC) |
| `warn` / `crit` | `#e5c07b` / `#f0705f` | usage ≥ 80 % / ≥ 90 % (D51); disconnected text |
| `selection_bg` / `scroll_thumb` | `#26344a` / `#2a2a2a` | |

Status is always glyph + colour; resuming = static `↻` (U+EA77) in `muted`. Terminal palette "zookeepr-oled" (One Dark-derived, colour 0 = `#1e1e1e`, bright black `#6b6b6b`) per `research/ui-stack.md §5`. Metrics: rows 24 px, labels 22 px (11 px Geist 500 uppercase), tab 32 px, UI text Geist 13/12 px, terminal JetBrains Mono 13 px, padding 6/4 px.

### Fonts

Embedded unmodified with `include_bytes!` and registered via `add_fonts` (D28): Geist variable (UI, tabs), JetBrains Mono variable regular + italic (terminal), Symbols Nerd Font Mono ≥ v3.5.1 (icon fallback for both; `cod-claude` U+EC82, `cod-openai` U+EC81 exist since 3.5.1). Chrome icons are explicit Symbols NF spans in a 14 px box. Debug builds assert the harness glyph ids exist. ≈ 3.3 MB total. The split (unpatched JetBrains Mono + Symbols Nerd Font Mono instead of the patched JetBrainsMono Nerd Font) is the user's choice in D28. A font fixture (claude/codex/omp/pi/shell icons, powerline, box drawing, PUA at 1- and 2-cell widths, 100–200 % scale) is a snapshot test. **License gate (M0, before the font files are committed)**: audit the exact Symbols file's glyph sets; Nerd Fonts is an aggregate (CC-BY, OFL, Apache, MIT and an unlicensed Font Logos set, `research/_factcheck-stack.md §Fonts`). If clearance fails, ship a font build without the uncleared sets.

### States

| State | UI |
|---|---|
| Empty | sidebar: switcher + `PROJECTS +` + `No projects — Ctrl+Shift+O`; centre: `Add project Ctrl+Shift+O`, `Command palette Ctrl+Shift+P`, `zookeepr --help (agents can drive the app)` |
| Worktree without tabs | strip shows `+`; centre `New tab Ctrl+Shift+T` |
| WSL distro stopped | segment `faint`; tree from `envs/wsl-<hash8>.json` in `faint`, no git counts; notice `Ubuntu is stopped · Enter to start`. Nothing boots implicitly (D37, D42) |
| Persistence degraded | segment tooltip and banner `⚠ terminals in Ubuntu won't survive closing WSL windows (no keepalive: interop unavailable)` (D7) |
| Setup awaiting approval | Attention row `⚑ approve setup`; worktree row `⚑`; shown again on every reconnect until approved or cancelled (D44) |
| Daemon disconnected | frames frozen, dimmed 60 %, input gated; tab-row banner `⚠ core disconnected — reconnecting` (`crit`, U+EAD0); title `zookeepr — reconnecting`; after 30 s `core not running · Enter: restart · see logs` |
| Core update pending / mismatch | banner `Restart core (N terminals; agents resume)` (D11) |
| Safe mode | banner `core crashed repeatedly — Resume all` (D41) |
| Resuming / resume failed | tab glyph `↻`, title `claude (resuming)`; failure line `could not resume — Enter: start fresh · Ctrl+Shift+W: close` |
| ConPTY degraded | `faint` `status degraded (inbox ConPTY)` on the Windows segment tooltip and in `zookeepr status` (D20) |
| Breakaway denied | banner `can't start a persistent core from inside <launcher> — start zookeepr from the Start menu`; the core is not started inside our own kill job (D10) |
| Second launch | a second `zookeepr-app` sends `app.activate` through the native core and exits; the running app raises its window (D9) |
| No 7501 status | known harness without a report after 30 s: tooltip "no status — update <harness> / not inside tmux" |

### Attention and notifications (D30)

Window title `(N) zookeepr` (N = blocked agents across connected envs); `FlashWindowEx(FLASHW_TRAY | FLASHW_TIMERNOFG)` / X11 urgency / xdg-activation once per newly blocked agent when the window is unfocused or the tab hidden; `!n` badges. `focus_requested` (CLI `--focus`) and `app.activate` select the target and raise the window; ordinary `upsert`s never move focus. BEL in an unfocused terminal with no 7501 status raises the same lightweight attention. OS toasts opt-in (`notify.os_toasts`, M5; Windows needs an AUMID). The daemon has no notifier while no GUI is attached (DECISIONS open question 2).

---

## Projects & worktrees

### Data model (daemon, `zookeepr-proto::model` for wire records)

```rust
pub enum EnvId { Native, Wsl(String) }                    // "native" | "wsl:<distro>" (D7)
pub struct EnvPath(pub String);                            // env-native syntax; Linux paths in WSL (D53)
pub struct Project {
    pub id: ProjectId,                                     // "p_<8 hex>", random
    pub name: String,                                      // unique in env; "-2" on clash
    pub root: EnvPath,                                     // main checkout or folder
    pub kind: ProjectKind,                                 // Git | Folder (D37)
    pub order: u32,
    pub setup_approved: Option<[u8; 32]>,                  // sha256 of .zookeepr.toml commands (D34)
    pub worktrees: Vec<WorktreeMeta>,                      // metadata only, keyed by path
}
pub struct WorktreeMeta { pub path: EnvPath, pub port_base: u16, pub tab_order: Vec<TermId> }
pub struct Worktree {                                      // runtime, rebuilt from `git worktree list --porcelain` (D31)
    pub id: WorktreeId,                                    // "w_<8 hex>" = fnv1a32(env + path): stable across re-lists
    pub path: EnvPath, pub is_main: bool, pub head: Head,  // Branch | Detached(sha) | Unborn
    pub locked: Option<String>, pub prunable: Option<String>,
    pub base: Option<String>,                              // git config branch.<b>.base (D33)
    pub status: Option<GitStatus>,                         // ahead/behind, staged/unstaged/untracked/conflicted, checked_at
}
pub struct TerminalRec {
    pub id: TermId,                                        // "t_<8 hex>" = ZOOKEEPR_TERMINAL_ID
    pub worktree: EnvPath, pub kind: TermKind,             // Shell | Agent{harness, session_id} | Command{argv} | Setup
    pub argv: Vec<String>, pub start_cwd: EnvPath, pub last_cwd: Option<EnvPath>,
    pub title_user: Option<String>, pub size: (u16, u16),
    pub state: TermState,                                  // Pending | Running | Backoff | Exited{code} | Lost | Stopped{reason}
    pub status: AgentStatus, pub created_by: Creator,      // App | Cli{caller: Option<TermId>}
    pub pid_start: Option<(u32, u64)>,                     // direct child pid + start time, for duplicate checks before resume
    pub retry: Option<Retry>,                              // { failures, next_at_ms, eligible } (D41), persisted synchronously
}
pub struct PendingSetup {                                  // durable, keyed by worktree (D44)
    pub worktree: EnvPath,
    pub sha256: [u8; 32],                                  // hash of the commands that need approval
    pub agent: Option<LaunchIntent>,                       // { harness, prompt, title, focus } requested at creation
    pub state: SetupState,                                 // NeedsApproval | SetupRunning{term} | SetupFailed{code|interrupted}
                                                           // | AgentPending | Completed{started|cancelled|stale}
    pub created_ms: i64,
}
```

`PendingSetup` rules: approval of a project hash (`Project.setup_approved`) is shared, but execution is per record. On `worktree.approve_setup {worktree, sha256}` the daemon re-reads `.zookeepr.toml`; if the hash changed it stays `NeedsApproval` with the new hash. A record is consumed exactly once (state transitions are synchronous writes); a crash during `SetupRunning` becomes `SetupFailed{interrupted}` and setup is never silently re-run. If the worktree disappears the record becomes `Completed{stale}`. Records survive idle exit and are in the `events.subscribe` snapshot, so the app shows them on reconnect.

`WorktreeMeta` entries whose path git no longer lists are dropped on the next successful listing (their terminals close); worktrees created outside zookeepr just appear. Folder projects have one pseudo-worktree and never call git.

### Git command table (D32)

All git runs in the daemon's own environment through one function (`git/`): `git.exe` with `CREATE_NO_WINDOW` and `-c core.longpaths=true` on Windows, `git` on Linux/WSL; env `LC_ALL=C GIT_TERMINAL_PROMPT=0 GIT_OPTIONAL_LOCKS=0`; null stdin; hard timeout with tree kill; ≤ 2 concurrent git processes, 1 mutation per project at a time. Never Windows git on `\\wsl$`, never gix/libgit2. Minimum git 2.31 (`--path-format`); `worktree list -z` only on ≥ 2.36.

| # | Operation | Command (after `git`) | When | Timeout |
|---|---|---|---|---|
| G1 | version | `--version` | env probe | 10 s |
| G2 | resolve repo | `-C <p> rev-parse --path-format=absolute --show-toplevel --git-common-dir --is-bare-repository` | `project add`, `worktree current` | 10 s |
| G3 | list worktrees | `-C <root> worktree list --porcelain [-z]` | load, refresh, after mutations | 10 s |
| G4 | branches | `-C <root> for-each-ref --format=%(refname)%00%(upstream:short)%00%(upstream:track,nobracket)%00%(committerdate:unix) refs/heads refs/remotes/origin` | with G3 | 10 s |
| G5 | status | `-C <wt> --no-optional-locks status --porcelain=v2 --branch -z [--untracked-files=no]` | refresh triggers; > 1.5 s → project switches to `-uno` | 10 s |
| G6 | base | `-C <wt> config --get branch.<b>.base` | with G5 | 5 s |
| G7 | vs base | `-C <wt> rev-list --left-right --count <base>...HEAD` | with G5 | 5 s |
| G8 | default branch | `-C <root> for-each-ref --format=%(refname)%00%(symref) refs/remotes/origin/HEAD refs/remotes/origin/main refs/remotes/origin/master refs/heads/main refs/heads/master` | create | 5 s |
| G9 | validate branch | `check-ref-format --branch <b>` | create | 5 s |
| G10 | fetch base | `-C <root> fetch --quiet --no-tags origin <default>` | create, best-effort (D33) | 10 s |
| G11 | add | new: `worktree add --no-track -b <b> <path> <base>` + `config branch.<b>.base <base>`; local: `worktree add <path> <b>`; remote-only: `worktree add --track -b <b> <path> origin/<b>` | create | 600 s |
| G12 | dirty | `-C <wt> --no-optional-locks status --porcelain -z` | remove | 30 s |
| G13 | unpushed | `-C <wt> rev-list --count HEAD --not --remotes` (warning only) | remove | 10 s |
| G14 | remove | `-C <root> worktree remove [--force] <path>` | remove | 600 s |
| G15 | delete branch | `-C <root> branch -d <b>` (safe; refused for the default branch) | `--delete-branch` | 10 s |
| G16 | prune | `-C <root> worktree prune [--dry-run] -v` | explicit only (D35) | 30 s |
| G17 | include list | `-C <main> ls-files --others --ignored --exclude-from=.worktreeinclude` ∩ `ls-files --others --ignored --exclude-standard` | create, if `.worktreeinclude` exists | 30 s |

On Linux/WSL a project refresh is one `sh -s` exec running G3+G4+G5–G7 for all worktrees with RS-separated sections (`research/projects-worktrees.md §3`); Windows runs per-worktree `git.exe` calls only for triggered worktrees. Index-lock collisions with agents: retry once after 500 ms, then `git_failed`.

### Create flow

1. Resolve project; take its mutation lock; read `.zookeepr.toml` and `.worktreeinclude` from the main checkout.
2. `slug = sanitize(name)` (Herdr rule: NFC, `[\p{L}\p{M}\p{N}._-]` kept, others → `-`, trimmed; native Windows also escapes device names and trailing dots/spaces); branch = name, no prefix (D33); validate with G9.
3. Path = `<repo-parent>/<repo>.worktrees/<slug>`, or `<worktrees.root_override>/<repo>/<slug>` (D33). Existing registered worktree on the same branch → idempotent success (`created:false`); other existing path → `path_exists`.
4. Base: `--base` → `.zookeepr.toml base` → G10 fetch (best-effort, 10 s; offline and remote-less repos fine) → `origin/<default>` if it exists → local default → `HEAD`.
5. G11 (new/local/remote-only), record `branch.<b>.base`.
6. Copy `.worktreeinclude` matches (G17) inside the env (`cp -a --parents` on Linux/WSL, `std::fs` on Windows); missing → `copy_missing`.
7. Allocate the port block; release the lock; refresh; emit `upsert`.
8. If `.zookeepr.toml` has `setup`/`setup_windows` (native Windows only): approved hash → spawn a visible `setup` tab (`$SHELL -lc '<setup>'` / `pwsh -Command`) with `ZOOKEEPR_ROOT_PATH`/`_WORKTREE_PATH`/`_WORKTREE_NAME`/`_PORT`; unapproved → write a `PendingSetup{NeedsApproval}` (with the agent intent, if any) synchronously and return `setup:"needs_approval"` immediately; the app shows the approval prompt (the CLI cannot self-approve; `worktree create` never blocks on approval).
9. Requested agent (`--agent`): starts only after setup exits 0 (D34). With unapproved setup the result is `agent:"needs_approval"` and the agent starts after approval and a successful setup; on setup failure the record is `SetupFailed` and the palette offers "Start agent anyway". `--skip-setup` skips setup for this worktree and starts the agent immediately (`setup:"skipped"`). Focus only with `--focus` (via `focus_requested`); UI-initiated creates always focus (D44).

### Remove flow (D35)

1. Refuse: main checkout (`is_main_worktree`), locked (`locked_worktree`), caller's own worktree (`caller_inside`, from `ZOOKEEPR_TERMINAL_ID`/cwd), dirty without `--force` (`dirty_worktree` with counts).
2. G13 warning (branch is kept, so never blocking).
3. Teardown (`teardown`/`teardown_windows`) if approved: headless, 60 s; failure → `teardown_failed` unless `--force`.
4. Close the worktree's terminals and wait ≤ 10 s for exit (Windows can't delete an in-use cwd).
5. G14 (`--force` only if forced). Branch kept unless `--delete-branch` → G15 (`-d` only; failure reported as `branch_kept_reason:"not_merged"`).
6. Free the port block, refresh, save. Directory left behind (AV/editor locks) → `leftover_path`, no retry loop. Nothing is ever removed automatically.

### Ports (D22)

`ZOOKEEPR_PORT` = base of a 10-port block: lowest free multiple of 10 ≥ 20000 among this daemon's worktrees, persisted in `WorktreeMeta.port_base`, freed on removal. Not probed against live sockets (documented).

### Refresh policy (D36)

| Trigger | Scope | Debounce |
|---|---|---|
| OSC 133 D (command finished) | that terminal's worktree | 300 ms |
| OSC 7 cwd change | that worktree; re-list if cwd left all known worktrees | 300 ms |
| agent state change | agent's worktree | 300 ms |
| any create/remove/prune | whole project | none |
| window focus (`app.view` focused, or `git.refresh` from app) | selected project | ≥ 5 s apart |
| fallback while `app.view` says visible + focused | `app.view.selected_project` only | every 60 s; timer cleared when unfocused or on app EOF |
| unfocused / minimized / stopped distro | nothing | — |

Single-flight per project; no fs watchers.

### Repo config files (D34)

- `.worktreeinclude` (repo root, gitignore syntax): files that match **and** are git-ignored are copied from the main checkout into new worktrees (Claude Code/Conductor convention).
- `.zookeepr.toml` (optional, committed):

```toml
base = "origin/main"                 # default base for new worktrees
setup = "pnpm install"               # Linux/WSL (and Windows if setup_windows is absent)
teardown = "docker compose down"
setup_windows = "pnpm install"       # native Windows env only
teardown_windows = "docker compose down"
```

Approval hash = `sha256(setup \0 teardown \0 setup_windows \0 teardown_windows)`, stored per project in `workspace.json`; any change re-prompts.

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
  E --> U["app: glyphs, Attention strip, title count, flash"]
  E --> C["CLI agent wait and agent list"]
```

- Source: **OSC 7501 only** (D38), parsed in the daemon; no hooks, no screen scraping, no process inspection. libghostty answers `OSC 7501;?` because the callback is registered (needed by Claude and pi).
- Record: `AgentStatus { word: Option<Word /*idle|working|done|blocked|error*/>, kind: Option<Kind /*permission|question|auth*/>, app: Option<SmolStr>, msg: Option<String /*≤ 2 KiB, bidi/invisible chars stripped*/>, seq: u64, completion_gen: u32, completion: Option<Completion /*done|error|idle_after_working*/>, seen_gen: u32, last_reason: Option<Reason>, since_ms: u64 }`.
  - `seq` advances on every accepted report (change sequence, used by `--until any`).
  - `completion_gen` advances **only on an actual result** (D38): `done`; `error`; or `idle` after `working` for harnesses that never report `done` (a per-harness flag in the harness table). It does **not** advance on `working → blocked`, `blocked → working`, a repeated identical report, or `working → idle` from a harness that does report `done` (that is an **interruption**).
  - `last_reason` ∈ `done | error | interrupted | blocked | exited | cleared`, the reason of the latest turn-ending transition.
- Lifetime (spec + D38): `working`/`blocked` cleared on process exit or OSC 133 A; `done`/`error` survive until seen; `state=clear` with no id clears root. An omp-only 133 exemption is added only if M3 testing shows omp's own prompt marks wipe `working`.
- Display (D39): `working` → working; `blocked` → blocked; `error` with `completion_gen > seen_gen` → blocked (glyph `✗`); `done` (or `idle_after_working` for no-done harnesses) with `completion_gen > seen_gen` → done; everything else, including an interrupted run and a **seen** `done`/`error`, → idle; `None` → no badge. Seen (`seen_gen = completion_gen`) is set by the daemon when `app.view` reports the tab visible in a focused window (or `terminal.update {seen}`), so CLI and app agree. `agent.clear` ("Clear status") sets word to `idle` and `seen_gen = completion_gen`.
- `agent wait --until turn-end` waits until `completion_gen` advances past its value at call time, **or** the agent becomes blocked, is interrupted, is cleared, or exits, and returns `{reason}` (`done`, `error`, `interrupted`, `blocked`, `exited`, `cleared`) so a supervising agent can tell a permission prompt from a completed turn. `--until done` requires reason `done`; `--until blocked` and `--until exit` match only those; `--until any` wakes on any `seq` change. Tested with recorded real transitions for all four harnesses, incl. `working → blocked → working → done`, `blocked → done` after the blocked state was seen, cancellation, seen error and repeated identical reports.
- 7501 `app` → harness for hand-typed agents: `claude-code`→claude, `codex`→codex, `pi`→pi, `omp`/`oh-my-pi`→omp; others shown as generic.

### Harness table

The table is code (`agent/harness.rs`), not config. Session ids are generated by zookeepr (UUIDv4, lowercase).

| Harness | Launch argv | Session id | Resume argv | Prompt | Icon | Notes |
|---|---|---|---|---|---|---|
| Claude Code | `claude --session-id <uuid> [--settings <statusline json>] [<prompt>]` | ours | `claude --resume <uuid> [--settings …]` | positional | `cod-claude` U+EC82 | ≥ 2.1.295 for 7501 (needs probe). No status inside tmux or with `CLAUDE_CODE_DISABLE_TERMINAL_TITLE=1`. Workspace-trust dialog on fresh worktrees shows only if Claude reports blocked. `--settings` statusline injection per D48 |
| Codex | `codex [--no-daemon] [<prompt>]` | captured from Codex's authenticated per-pane **OSC 7577** saved-chat registration (openai/codex#66383) where the installed version emits it | `codex [--no-daemon] resume <uuid>`; otherwise `codex [--no-daemon] resume --last` in the worktree cwd, labelled `session_ambiguous` | positional | `cod-openai` U+EC81 | 7501 without probe, no `kind`; whether it reports `done` or only `idle` after a turn is verified in M3 and sets the harness's no-done flag. `--no-daemon` if `codex --help` lists it (probed once per env). OSC 7577 arrives through libghostty's bounded unknown-OSC callback; the daemon authenticates it as coming from this pane's direct Codex process (per the upstream scheme; currently eligible Unix launches only), extracts **only** a validated UUID and never executes the reported argv or cwd; resume argv is rebuilt from this table. An in-session chat switch updates the id. No rollout-file scanning; two panes are never bound to the same guessed id (D40) |
| omp | `omp --session-id <uuid> [<prompt>]` | ours | `omp --session-id <uuid>` (open-or-create) | positional | `md-pi_box` U+F0400 | 7501 without probe, kinds permission/question; emits OSC 133 marks (see lifetime). Reads `~/.agents/skills` only |
| Pi | `pi --session-id <uuid> [<prompt>]` | ours | `pi --session-id <uuid>` (open-or-create) | positional | `md-pi` U+F03FF | ≥ 1.1.0, probe required; never force `PI_PROGRAM_STATUS` |
| shell | login shell (pwsh 7 / Windows PowerShell / passwd shell) | — | login shell in `last_cwd` | — | `cod-terminal` U+EA85; pwsh U+EBC7; cmd U+EBC4 | shell integration (D21) |

- Wrapper (D40): Unix/WSL agents are the PTY's direct program via `$SHELL -lic 'PATH="$ZOOKEEPR_BIN_DIR:$PATH"; exec "$@"' zookeepr <argv…>` (fish: `exec $argv`; unknown shells: `/bin/sh -c 'exec "$@"'`). Agent exit = terminal exit = end of status.
- Windows resolution (D40), in order: (1) a real `<harness>.exe` on PATH; (2) for npm-installed harnesses, the **node entry point** behind the shim (parse the npm `.cmd` shim for its `node_modules/…/<entry>.js` and run `node.exe <entry> …` directly); (3) only then the `.cmd` shim via `cmd.exe /d /s /c` with std's escaping.
- Prompt: argv only, never typed into a terminal that may not be ready (D40). If only a shim is usable and the command line would exceed cmd.exe's 8191-char limit → `prompt_too_long` (hint: put the text in a file and reference it); if std refuses to escape it → `prompt_unencodable`. There is **no paste fallback**: the prompt never becomes keystrokes.
- Never add permission-bypass flags (`--dangerously-skip-permissions` etc.) by default (`research/other-ades.md §Anti-patterns 7`).

### Auto-resume specifics

Agents resume through the harness resume argv with the stored id (D41), with the statusline `--settings` re-applied. Only a resume that **fails** early (non-zero exit or signal within 10 s, no user stop) goes through backoff and ends `Stopped{resume_failed}` (session pruned, Codex ambiguity) instead of looping; a clean exit, a tab close or a user stop ends it immediately as `Exited`/removed, whenever it happens ([retry rules](#persistence-and-auto-resume-d41)). `agent resume <id>` (`terminal.resume`) and `agent resume --all` (`core.resume_all`) are the CLI forms of the Resume buttons. WSL after reboot: the app boots only distros whose cached snapshot had live agent terminals, plus the selected environment (D42).

### Skill installation (D47)

- On each daemon start (and on `core.settings` changes), if `skills.install = true`, the daemon writes a marker-managed stub to `~/.claude/skills/zookeepr/SKILL.md` (respecting `$CLAUDE_CONFIG_DIR/skills` when set) and `~/.agents/skills/zookeepr/SKILL.md` in **its own** environment's home. With `ZOOKEEPR_HOME` set these roots resolve under the instance layout (`<h>/skills/{claude,agents}/…`, D52) and the real homes are never touched. Written only if missing or still carrying `<!-- zookeepr:managed v1 -->` with different content (temp + rename). A file whose marker was removed is never touched. Opt-out removes marked files. Repos are never touched; WSL homes are handled by their own daemons, so nothing boots a distro.
- Stub: name/description frontmatter (mentions worktrees, terminals, starting/checking agents, `ZOOKEEPR_TERMINAL_ID`), then: if `ZOOKEEPR_TERMINAL_ID` is unset, say you are not inside zookeepr; run `zookeepr skill` once and follow it; on `sandbox_denied`, re-run with escalated permissions.
- `zookeepr skill` prints `agent/GUIDE.md` (`include_str!`, ~120 lines, version-matched): concepts, inspect-first commands, flows below, rules (no focus unless asked, never answer another agent's permission prompt, `agent wait` not sleep loops, close/remove only what you created, prompt via `--prompt`), error codes, WSL note (paths are in your own environment).

---

## Agent control CLI

### Conventions (D43, D44)

- Form `zookeepr <noun> <verb>`; transport = framed protocol to `$ZOOKEEPR_SOCKET` (else the D45 default). Addresses only the caller's own environment; works with the window closed; inside WSL it talks to the in-distro daemon directly.
- Output: JSON on stdout for everything except `skill` and `--help`: `{"ok":true,"result":…}` / `{"ok":false,"error":{"code","message","hint"?}}`. Pretty when stdout is a TTY.
- Exit codes: 0 ok · 1 command error · 2 usage error (clap) · 3 transport error (no socket, refused, timeout, sandbox).
- IDs opaque `p_…`, `w_…`, `t_…`. Selectors: `<project>` = id \| name; `<worktree>` = id \| `<project>/<branch-or-slug>` \| path \| `current`; `<terminal>` = id \| `current`. Omitted project/worktree default from `ZOOKEEPR_TERMINAL_ID`. Paths are in the caller's environment syntax, relative to its cwd.
- CLI-created tabs never take focus unless `--focus` (D44); `--focus` sends `focus_requested` to the attached app, and is a no-op (`focused:false`) with no app attached.
- Deadlines are **per method** and cover the daemon's full bounded execution: 10 s default; `worktree create` 900 s (fetch 10 s + add 600 s + copy + setup spawn); `worktree remove` 760 s (dirty check 30 s + teardown 60 s + terminal exit 10 s + remove 600 s + branch 10 s, plus margin); `worktree prune` 60 s; `usage refresh` 30 s (HTTP 10 s per provider, providers in parallel); `core restart` 30 s; `agent wait` = `--timeout` + 5 s. Long operations return an op id first (see [Protocol › Requests](#requests-stream-0)); if the CLI deadline passes, it exits 1 with `timeout` and `hint:"op op_…: zookeepr status shows the result"` while the daemon finishes the operation.

### Command table

| Command | Args | Result (`result`) | Errors |
|---|---|---|---|
| `status` | — | `{core:{running, build, proto, pid, env, started_ms, start_class, safe_mode, live_terminals, persistence, app_attached, warnings}, caller:{terminal?, worktree?, project?}, app:{visible_terminal?, focused}?, ops:[{op, method, state, result?}]}` (`app` from the attached app's `app.view`; `ops` = long operations of the last 10 min) | — |
| `env list` | — | `[{id, kind, distro?, home?, shell?, self, reachable}]`: own env (`self:true`, `reachable:true`) plus the known environments last pushed by the app (`self:false`, `reachable:false`; v1 commands address only the own env) | — |
| `project add <path>` | `[--name N] [--folder] [--focus]` | `Project {id, name, env, root, kind, default_branch?}`; idempotent on root; path inside a linked worktree resolves to main | `not_a_repo` (hint `--folder`), `path_not_found`, `git_missing`, `git_too_old` |
| `project list` | — | `[Project]` in user order | — |
| `project remove <project>` | `[--force]` | `{removed, terminals_closed:[t]}`; forgets only, no disk changes | `project_not_found`, `busy` (agents working, needs `--force`) |
| `worktree list` | `[--project P] [--refresh]` | `[Worktree {id, project, env, name, path, main, branch, detached?, locked?, prunable?, base?, port_base, status:{upstream, ahead, behind, base_ahead, base_behind, staged, unstaged, untracked?, conflicted, age_ms}, terminals:[{id, kind, harness?, agent_state?}]}]` | `project_not_found` |
| `worktree current` | — | `Worktree` | `not_in_worktree` |
| `worktree create <name>` | `[--project P] [--base REF] [--no-fetch] [--agent claude\|codex\|omp\|pi] [--prompt TEXT \| --prompt-file F] [--skip-setup] [--focus]` | `{created, branch_created, base, fetched, worktree, copied:[], copy_missing:[], setup:"none"\|"started"\|"needs_approval"\|"skipped", setup_terminal?, agent_terminal?, agent:"started"\|"after_setup"\|"needs_approval"\|null, persistence, focused}` | `invalid_name`, `invalid_branch`, `path_exists`, `branch_checked_out`, `git_failed`, `timeout`, `harness_not_found` |
| `worktree remove <worktree>` | `[--force] [--delete-branch]` | `{removed, terminals_closed, teardown:"none"\|"ok"\|"skipped_unapproved", branch, branch_deleted, branch_kept_reason?, warnings:[], leftover_path?}` | `is_main_worktree`, `locked_worktree`, `caller_inside`, `dirty_worktree`, `teardown_failed`, `git_failed` |
| `worktree prune` | `[--project P] [--dry-run]` | `{pruned:[path]}` | — |
| `terminal new` | `[--worktree W \| --cwd DIR] [--title T] [--focus] [-- argv…]` | `Terminal {id, title, env, project?, worktree?, cwd, kind, harness?, running, exit_code?, persistence, focused}` (no argv = shell) | `worktree_not_found`, `spawn_failed` |
| `terminal list` | `[--project P \| --worktree W]` | `[Terminal]` in tab order | — |
| `terminal send <t> <text>` | `[--no-enter] [--force]` | `{sent:bytes}`; bracketed paste if mode 2004, Enter after 50 ms | `terminal_not_found`, `target_blocked` (needs `--force`), `not_running`, `input_overflow` |
| `terminal read <t>` | `[--lines N=60, max 2000]` | `{terminal, cols, rows, alt_screen, cursor:[x,y], text}` from the daemon VT | `terminal_not_found` |
| `terminal close <t>` | `[--force]` | `{closed}` (kills the process tree, removes the tab) | `busy` (agent working/blocked, needs `--force`) |
| `agent spawn <harness>` | `[--worktree W \| --project P \| --cwd DIR] [--prompt TEXT \| --prompt-file F] [--title T] [--focus] [-- extra…]` | `{terminal:Terminal, harness, session_id?, prompt:"argv"\|"none", persistence}`; success = process started | `harness_not_found`, `prompt_too_long`, `prompt_unencodable` |
| `agent list` | `[--project P \| --worktree W] [--state working\|blocked\|done\|idle]` | `[Agent {terminal, harness, app?, state, kind?, msg?, since_ms, seen, session_id?, project, worktree}]` | — |
| `agent send <t> <text>` | `[--no-enter] [--force]` | as `terminal send`; target must be an agent | + `not_an_agent` |
| `agent output <t>` | `[--lines N]` | as `terminal read` | + `not_an_agent` |
| `agent wait <t>…` | `[--until turn-end\|blocked\|done\|exit\|any] [--timeout S=110]` | `{terminal, state, reason?:"done"\|"error"\|"interrupted"\|"blocked"\|"exited"\|"cleared", msg?, completion_gen, timed_out}`; conditions per [Status](#status-pipeline-and-lifecycle); first match wins; 110 s stays under Claude's 2-min Bash default; `timed_out` is a check-in, not a failure | `terminal_not_found` |
| `agent clear <t>` | — | `{terminal, state:"idle"}` (D39) | `not_an_agent` |
| `agent resume <t>` / `agent resume --all` | — | `<t>` → `terminal.resume` → `Terminal`; `--all` → `core.resume_all` → `{resumed:[t]}` (leaves safe mode) | `conflict` (running), `not_an_agent`, `worktree_not_found` |
| `notify <text>` | `[--title T]` | `{shown:bool}`; app attention row tagged with the caller; no app → false | — |
| `usage show` | `[--provider claude\|codex\|copilot]` | `{env, readings:[Reading]}`; cached, no network | — |
| `usage refresh` | `[--provider …]` | `{readings, throttled:[{provider, until_ms, reason:"min_interval"\|"retry_after"\|"auth_hold"}]}` | `usage_disabled` |
| `skill` | — | guide text (not JSON) | — |
| `core serve` | — | (daemon; internal) | — |
| `core connect` | — | (stdio⇄socket pump; autostarts) | exit 3 |
| `core keepalive` | — | (blocks until daemon EOF) | exit 3 |
| `core stop` | — | `{stopped, terminals}`; terminals marked Stopped (no auto-resume); management envelope | exit 3 if not running |
| `core restart` | `[--if-idle]` | `{restarted, terminals}` → `core.restart {if_idle}` via the management envelope, then autostarts the CLI's own build; terminals `Lost` and auto-resumed; `--if-idle` returns `busy` instead | `busy`; exit 3 if not running |
| `core status` | — | running: as `status.core` with `running:true`; no daemon: **exactly** `{"ok":true,"result":{"running":false}}`, exit 0, never autostarts | — |

Hidden internal: `zookeepr usage report-claude [--chain <b64 cmd>]`, the statusline reporter (D44, D48): reads stdin, forwards `rate_limits` to the daemon as `client:"reporter"`, prints the chained statusline. Not listed in `--help` or the skill guide.

### Error codes

`bad_request`, `not_found` family (`project_not_found`, `worktree_not_found`, `terminal_not_found`, `not_in_worktree`), `ambiguous` (`hint` lists candidates), `conflict`, `busy`, `target_blocked`, `not_running`, `not_an_agent`, `not_a_repo`, `path_not_found`, `path_exists`, `invalid_name`, `invalid_branch`, `branch_checked_out`, `dirty_worktree`, `locked_worktree`, `is_main_worktree`, `caller_inside`, `teardown_failed`, `git_missing`, `git_too_old`, `git_failed` (stderr ≤ 4 KiB in `message`), `harness_not_found`, `prompt_too_long`, `prompt_unencodable`, `spawn_failed`, `input_overflow`, `usage_disabled`, `timeout` (with op id in `hint` for long operations), `proto_mismatch`, `breakaway_denied`, `internal`; client-side: `unavailable` (no daemon and autostart failed), `sandbox_denied` (`EACCES`/`EPERM` on connect; hint: re-run with escalated permissions).

### Examples

```sh
# "Create worktree login-fix in project app and start Claude with a prompt"
zookeepr worktree create login-fix --project app --agent claude \
  --prompt "Fix the login redirect bug and add a regression test; run cargo test."
# → {"ok":true,"result":{"created":true,"worktree":{"id":"w_5d1c9a07","path":"/home/u/src/app.worktrees/login-fix",…},
#     "setup":"started","agent_terminal":"t_7a01c3e2","agent":"after_setup"}}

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
  D->>D: copy .worktreeinclude matches, spawn setup tab
  D-->>C: ok, agent after_setup, persistence durable
  C-->>A: JSON result, exit 0
  D->>D: setup exits 0, spawn claude --session-id uuid with prompt argv
  Note over D: next app attach sees new tabs via events.subscribe snapshot
```

If the repo's setup is unapproved, the same call returns at once with `setup:"needs_approval", agent:"needs_approval"`; the `PendingSetup` survives the daemon's idle exit and both start after approval in the app. If the daemon was autostarted by this CLI call, it first launches its own Windows-side keeper; without interop the result says `persistence:"degraded"`. No relay through Windows and no TCP; the CLI itself never uses interop. A Windows-tab agent does the same against `%LOCALAPPDATA%\zookeepr\run\core.sock`. Agents in Codex/Claude sandboxes may be denied `connect()`; they get `sandbox_denied` and the skill tells them to escalate.

---

## Usage

Orca parity plus manual reload (D48), run per environment daemon on that environment's credentials (D49), only token-free readings leave the daemon. Details and Orca file references: `research/usage-orca-parity.md`.

### Sources and priority

| Provider | 1st | 2nd | Never |
|---|---|---|---|
| Claude | live `rate_limits` from a launch-scoped statusline: `--settings '{"statusLine":{"type":"command","command":"<bin> usage report-claude [--chain <b64>]"}}'` on every launch and resume. If the effective settings (user, project, local) already define a statusLine, the reporter **chains** it: same stdin in, the user's command's stdout passed through (D48). Reporter: stdin ≤ 1 MiB, no `"rate_limits"` → no send; 15 s per-terminal throttle (stamp file `<state>/run/sl-<terminal>` in the instance layout); `usage.claude_statusline` with 200 ms connect timeout, errors ignored | `GET https://api.anthropic.com/api/oauth/usage` with `Authorization: Bearer <claudeAiOauth.accessToken>` from `$CLAUDE_CONFIG_DIR`/`~/.claude/.credentials.json`, `anthropic-beta: oauth-2025-04-20`, 10 s. Skipped automatically while a statusline reading is < 5 min old; not sent when `expiresAt` is past (`stale_token`, "updates the next time Claude runs"). Maps `five_hour`, `seven_day`, every `limits[]` `weekly_scoped` | PTY `/usage` scraping, log token counting |
| Codex | `GET https://chatgpt.com/backend-api/wham/usage` (`Authorization`, `ChatGPT-Account-Id`, `OpenAI-Beta: codex-1`, `originator: zookeepr`) when `auth.json` has a ChatGPT token with `exp > now+60 s` and no `profile`/custom `chatgpt_base_url` override. Windows classified by duration (300/10080 min), plus monthly `individual_limit`. Expired, keyring-only or overridden credentials → `stale_token`/`unavailable` ("updates the next time Codex runs") | — (deliberately no `codex app-server`: it may refresh tokens, which D51 forbids; D48) | `codex app-server`, rollout `rate_limits` |
| Copilot | `gh api --hostname <host> /copilot_internal/user` (8 s, `GH_HOST` unset) when `gh` is on PATH in this env and `.login` matches the Copilot CLI login | Copilot CLI `copilot-user-cache.json` (same login/host, < 7 days, reset in future) | — |

Buckets: Claude 5h/weekly/model-weekly; Codex 5h/weekly/monthly; Copilot `AIC` (headline), `Chat`, `Completions` (unlimited → 0 %, entitlement 0 hidden).

### Scheduler and triggers (D50)

**Automatic predicate.** An automatic network fetch for provider *p* happens only when **all** hold: `usage.enabled`, `usage.network`, `usage.<p>.enabled` (and `usage.claude.poll` for the Claude OAuth source), **`usage.notice_shown`** (pushed in `core.settings`, default `false`), an app connection whose `app.view` is `visible && focused` with **this env selected**, and *p* is not inside a backoff/`Retry-After`/auth hold. The app sets `usage.notice_shown` only after it has displayed the one-time disclosure notice (persisted in `ui.json` and pushed to every daemon). The watch is connection-scoped: app EOF or `visible/focused:false` clears it and drops the timer.

| Trigger | Behaviour |
|---|---|
| daemon start | load `usage.json`; no network |
| predicate becomes true | after 1 s fetch providers without readings; then fetch where last check ≥ 5 min or a retry is due |
| credential file signature (len, mtime) changed | invalidate the cached reading for that provider, reset backoff and auth hold; fetch **only if the predicate holds** (else at the next time it does) |
| regular | every 15 min while the predicate holds; no timer otherwise |
| failure | per provider 30 s × 2^(n−1) up to 15 min; never before `Retry-After` (≤ 24 h); none for `missing_scope`, `no_subscription`, `unavailable` |
| statusline post | ingested anytime (local, free); dedupe identical within 30 s |
| manual (↻, palette `usage.refresh`, `zookeepr usage refresh`) | always allowed, including headless and before the disclosure: bypasses `notice_shown` and the visible/focused watch, **not** `usage.network`/provider switches (→ `usage_disabled`), the ≥ 30 s per-provider minimum (inside → re-read local sources, return `throttled_until`) or `Retry-After`; joins an in-flight fetch; one send per held token after a 401 |

### Display spec

USAGE footer rows for the selected environment's accounts, deduplicated by `AccountKey`: provider icon (U+EC82 / U+EC81 / `cod-copilot` U+EC1E), windows (`5h 42% · wk 18%`; Copilot `31%`), countdown to the next reset of the most-used window (`47m`, `3h54m`, `6d7h`), short account label when ≥ 2 accounts of one provider. Tone: `muted`, `warn` ≥ 80 %, `crit` ≥ 90 % (D51); stale dims to `faint`; windows past reset dropped; errors hide the value and put the reason in the tooltip (D51). `↻` turns `faint` while fetching (no spinner, D27); tooltip "updated 3m ago". Row click → palette usage mode (each window, exact reset time, source, age, per-provider refresh). Keep-through-error: 30 min, or 24 h for `rate_limited`/`stale_token`; `unavailable`/signed-out clears. Usage stays local to the selected environment (no cross-environment substitution). Countdown repaint only just past minute/hour boundaries while the window is visible **and focused**; the countdown tick is paused when unfocused or minimized and the text is recomputed on refocus.

### Data structs (`zookeepr-proto::usage`)

```rust
pub enum Provider { Claude, Codex, Copilot }
pub enum Source { ClaudeStatusline, ClaudeOAuth, CodexHttp, CopilotGh, CopilotCache }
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
- Anthropic's endpoint is undocumented, per-IP throttled (observed `Retry-After` 257–2202 s) and Anthropic's terms forbid third parties intermediating Claude.ai credentials; local read-only use is grey. Mitigations: statusline first, skip poll while fresh, one watched poller, Retry-After binding even for manual reload, 3-strike auth hold, disclosure gate, off switches. If the honest User-Agent is rejected, fall back to statusline-only for Claude rather than impersonate (related: DECISIONS open question 4).

---

## Configuration & persistence

### Paths

| Item | Linux native | WSL distro | Windows | `ZOOKEEPR_HOME=<h>` |
|---|---|---|---|---|
| `config.toml` (app) | `$XDG_CONFIG_HOME/zookeepr/` | — | `%APPDATA%\zookeepr\` | `<h>/config/` |
| `ui.json`, `app.lock`, `envs/native.json`, `envs/wsl-<hash8>.json`, `app.log` | `$XDG_STATE_HOME/zookeepr/` | — | `%LOCALAPPDATA%\zookeepr\` | `<h>/state/` |
| `workspace.json` (+`.bak`), `core.json` (+`.bak`), `usage.json`, `core.log` (5 MiB, 1 rotation), `core.lock`, `spawn.lock` | `$XDG_STATE_HOME/zookeepr/` | same, inside the distro | `%LOCALAPPDATA%\zookeepr\` | `<h>/state/` |
| `core.sock`, reporter stamps `sl-<terminal>` | `$ZOOKEEPR_SOCKET` › `$XDG_RUNTIME_DIR/zookeepr/` (owned by us, 0700, **not under `/mnt/wslg`**) › `$XDG_STATE_HOME/zookeepr/run/` (owner-checked 0700) | same rule; anything under `/mnt/wslg` is rejected even if owner/mode checks pass (D45) | `%LOCALAPPDATA%\zookeepr\run\` | `<h>/run/` |
| versioned core | `$XDG_DATA_HOME/zookeepr/core/<ver>-<hash8>/` | `~/.local/share/zookeepr/core/<ver>-<hash8>/` + `bin/zookeepr` link (D54) | `%LOCALAPPDATA%\zookeepr\core\<ver>-<hash8>\` | `<h>/core/` (WSL: `$HOME/.zookeepr-home/<hash8 of full Windows path>/core/`) |
| skill stubs (D47) | `~/.claude/skills/zookeepr/`, `~/.agents/skills/zookeepr/` | same, distro home | `%USERPROFILE%\.claude\…`, `%USERPROFILE%\.agents\…` | `<h>/skills/{claude,agents}/` |
| provider credential roots (D49) | `~/.claude`, `$CODEX_HOME`/`~/.codex`, `gh`/Copilot dirs | same, distro home | `%USERPROFILE%\…` | `<h>/providers/` fixtures |
| systemd unit | `zookeepr-core-<instance8>-<ver>-<hash8>` | same | — | `<instance8>` = hash of `<h>` |

`ZOOKEEPR_HOME` resolves **one instance layout**, defined once as pure functions in `zookeepr-proto::layout` (inputs: env-var values and OS facts; no I/O) and used by every process (app, CLI, daemon, bridge, keeper, reporter): state, sockets, systemd unit name, WSL deploy dir, skill roots, reporter stamps and provider credential roots (D52). In isolated mode, real-home harness discovery and outbound usage calls are off unless explicitly enabled (`ZOOKEEPR_ALLOW_NETWORK=1`, `ZOOKEEPR_ALLOW_REAL_HOME=1`) for a manual dev run; automated tests never set them. A sentinel test runs a full daemon with two isolated homes (incl. two same-basename Windows homes) and asserts nothing outside them is read or written.

Sockets never on drvfs. The socket path must be **< 108 encoded bytes** (UTF-8, leaving room for the terminating NUL; `uds_windows` rejects ≥ 108); longer paths fail loudly at resolution. `envs/` filenames never contain the logical id (`:` is invalid on Windows): `native.json`, or `wsl-<hash8 of the registration GUID, else of the name>.json`, with the logical id `wsl:<distro>` and last-known name stored inside. Paths stored in their own environment's syntax (D53).

### `config.toml` (all keys, defaults shown)

```toml
# Read by zookeepr-app; reloaded on window focus when mtime changes and via "Reload config".
# Daemon-relevant keys are pushed to every core with core.settings (D9).

[terminal]
font_family = "JetBrains Mono"     # bundled; installed families allowed
font_size = 13                     # px
line_height = 1.15
scrollback_lines = 10000           # D23 (enforced in the daemon)
scrollback_max_bytes = 8388608     # 8 MiB, D23
cursor_blink = false               # D23
ligatures = false                  # D23
kitty_graphics = false             # D23
right_click = "copy-paste"         # "copy-paste" | "none"

[shell]
windows = "auto"                   # auto = pwsh 7, else Windows PowerShell (D24); or a path
unix = "auto"                      # auto = login shell from passwd (D24); or a path

[shell_integration]                # D21
enabled = true
disabled_envs = []                 # e.g. ["wsl:Arch"]

[environments]
hidden = []                        # env ids not shown; docker-desktop* always hidden (D37)

[worktrees]
root_override = ""                 # D33; "" = <repo-parent>/<repo>.worktrees/<slug>
fetch_before_create = true         # D33
fetch_timeout_s = 10

[resume]
enabled = true                     # D41
max_parallel_agents = 2            # D41

[agents]
codex_no_daemon = "auto"           # D40: "auto" probes `codex --help`; true | false

[skills]
install = true                     # D47 opt-out

[notify]
taskbar_flash = true               # D30
bell_attention = true              # D30
os_toasts = false                  # D30, M5

[usage]                            # D48–D51
enabled = true
network = true                     # D50 master switch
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
max_fps = 60
[ui.harness_icons]                 # e.g. claude = "\u{ec82}"
[theme]                            # token overrides, e.g. bg = "#000000"
[keys]                             # action id = chord | "none" (D29), e.g. "tab.select_n" = "none";
                                   # Pi on Linux: "palette.open" = "ctrl+shift+space", "project.add" = "none"

[log]
level = "info"                     # overridden by ZOOKEEPR_LOG
```

Unknown keys warn; missing keys default (`#[serde(default)]`). The app writes a commented template once on first run and never rewrites the file.

### State shapes

```jsonc
// workspace.json (per env, daemon-owned, D52)
{ "version": 1, "env": "wsl:Ubuntu",
  "projects": [ { "id": "p_9f0c11aa", "name": "app", "root": "/home/u/src/app", "kind": "git", "order": 0,
                  "setup_approved": "sha256:3b1f…",
                  "worktrees": [ { "path": "/home/u/src/app.worktrees/login-fix", "port_base": 20010,
                                   "tab_order": ["t_7a01c3e2", "t_0b2f6c1e"] } ] } ],
  "terminals": [ { "id": "t_7a01c3e2", "worktree": "/home/u/src/app.worktrees/login-fix",
                   "kind": { "type": "agent", "harness": "claude", "session_id": "550e8400-…" },
                   "argv": ["claude", "--session-id", "550e8400-…"], "start_cwd": "/home/u/src/app.worktrees/login-fix",
                   "last_cwd": null, "title_user": null, "size": [130, 48],
                   "state": { "type": "running" }, "pid_start": [31337, 1765612340000], "retry": null,
                   "status": { "word": "blocked", "kind": "permission", "msg": "approve Bash: cargo test",
                               "seq": 41, "completion_gen": 3, "seen_gen": 2, "last_reason": "blocked",
                               "since_ms": 1765612345123 },
                   "created_by": { "type": "cli", "caller": "t_0b2f6c1e" } } ],
  "pending_setups": [ { "worktree": "/home/u/src/app.worktrees/ui-fix", "sha256": "sha256:9c0e…",
                        "agent": { "harness": "claude", "prompt": "Fix the sidebar overflow", "focus": false },
                        "state": { "type": "needs_approval" }, "created_ms": 1765612350000 } ] }

// core.json (per env, daemon-owned)
{ "version": 1, "pid": 4242, "build": "0.4.0+1a2b3c4d", "proto": 4, "started_ms": 1765612300000,
  "boot_id": "0b5c…", "boot_time_ms": 1765500000000, "clean_exit": false, "unclean_starts_ms": [1765612000000],
  "settings": { "shell": "auto", "scrollback_lines": 10000, "resume": { "enabled": true, "max_parallel_agents": 2 },
                "shell_integration": true, "skills_install": true,
                "worktrees": { "root_override": "", "fetch_before_create": true, "fetch_timeout_s": 10 },
                "agents": { "codex_no_daemon": "auto" },
                "usage": { "enabled": true, "network": true, "notice_shown": true, "claude": { "poll": true } },
                "envs_known": [ { "id": "native" }, { "id": "wsl:Ubuntu" } ] },
  "display": { "fg": "#d0d0d0", "bg": "#000000", "cursor": "#d0d0d0", "cell": [8, 15], "grid": [130, 48] } }

// ui.json (app, D9)
{ "version": 1, "window": { "x": 120, "y": 80, "w": 1280, "h": 800, "maximized": false },
  "sidebar": { "width": 248, "visible": true, "agents_collapsed": false },
  "env_order": ["native", "wsl:Ubuntu", "wsl:Arch"], "selected_env": "wsl:Ubuntu",
  "selection": { "wsl:Ubuntu": { "project": "p_9f0c11aa", "worktree": "w_5d1c9a07",
                                 "tab_per_worktree": { "w_5d1c9a07": "t_7a01c3e2" } } },
  "collapsed_projects": ["p_1c2d3e4f"], "mru_tabs": ["t_7a01c3e2", "t_0b2f6c1e"],
  "zoom": 0, "last_new_tab_kind": "claude", "usage_notice_shown": true }
```

`envs/wsl-<hash8>.json` (app): `{ "version": 1, "env": "wsl:Ubuntu", "name": "Ubuntu", "guid": "{…}", "saved_ms": …, "had_live_agents": true, "projects": […], "agents": […] }`.

### Atomic writes (D53)

Timing: lifecycle/resume-relevant writes are synchronous ([write discipline](#persistence-and-auto-resume-d41)); cosmetic changes are debounced 300–500 ms; `usage.json` 5 min; everything flushes on clean exit.

Publication procedure (the canonical file always exists):

1. `create_new <file>.tmp.<pid>` in the same directory → write → `sync_all`.
2. **Copy** the current file to `<file>.bak` (temp + fsync + rename of the backup itself); the current file is never removed or renamed away.
3. Replace: Unix `rename(tmp, file)` (atomic over the existing destination) followed by an fsync of the parent directory; Windows `ReplaceFileW(file, tmp, NULL, REPLACEFILE_IGNORE_MERGE_ERRORS)`, falling back to `MoveFileExW(MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)` when the destination does not yet exist. On the documented `ReplaceFileW` partial-failure codes (`ERROR_UNABLE_TO_MOVE_REPLACEMENT[_2]`) the original is intact or recoverable from `.bak`, and the write is retried once.
4. On any failure the temp file is deleted.

Load: a **missing** or unparsable primary → recover from `.bak` (a populated workspace is never mistaken for a new install when `.bak` exists); if the primary was unparsable it is first renamed to `<file>.corrupt-<unix>` (quarantined, never overwritten); both unusable → start empty and log loudly. `version` bump → one-shot migration ladder. Fault injection at each step is part of the store tests.

---

## Build, CI, packaging, dev setup

### Toolchain pins

| Item | Pin | Where |
|---|---|---|
| Rust | 1.100.1, edition 2024 (D16) | `rust-toolchain.toml` (components rustfmt, clippy; targets gnu, musl, msvc) |
| libghostty-vt | 1.1.0 source + deps tarballs, Windows GNU zip; sha256 (+ minisign when available) | `justfile fetch` → `third_party/` |
| Zig | 0.17.x, exact patch pinned after the M0 spike | CI env `ZIG_VERSION`, `AGENTS.md` |
| GPUI | `gpui = "=0.3.0"` and `gpui_platform = { version = "=0.3.0", features = ["x11", "wayland"] }` (the published crate enables neither Linux backend by default) (D25) | `Cargo.toml` |
| ConPTY | `Microsoft.Windows.Console.ConPTY` chosen in M0 (≥ 1.24.260710001), sha256 | `justfile fetch` |
| Fonts | exact upstream files + sha256; Symbols NF ≥ v3.5.1 | `assets/fonts/`, `licenses/` |
| Key crates | `rustix`, `windows-sys`, `uds_windows =1.2.1`, `ureq 3` + `rustls 0.23` (ring), `serde`, `serde_json`, `toml`, `clap`, `tracing`, `ttf-parser` | `Cargo.lock`, `--locked` |

Release profile: `lto = "fat"`, `codegen-units = 1`, `strip = true`, `panic = "unwind"`; `[profile.dev.package."*"] opt-level = 2`; never `target-cpu=native` (D18). Windows `+crt-static`.

### Linux build

`just fetch` → `cargo build --release -p zookeepr-app` (glibc; release builds run inside a pinned Ubuntu 22.04 container so the glibc 2.35 baseline holds, D3, D18) and `cargo build --release --target x86_64-unknown-linux-musl -p zookeepr` (mandatory fully static on Linux; `CC_x86_64_unknown_linux_musl` = `zig cc` wrapper). `just dev` runs the app under WSLg with `ZOOKEEPR_HOME=$PWD/.dev-home`.

### Windows build (D17)

Native MSVC on the Windows side, driven from WSL (D17). Rust MSVC toolchain + VS 2022 Build Tools (VC tools + Windows SDK, which provides `fxc.exe` for GPUI's D3D11 shaders). `just win` does, in order:

1. **Preflight** (`just win-preflight`): through `/mnt/c/Windows/System32/cmd.exe` (absolute path: `appendWindowsPath` may be off) check that `cargo`, `rustup` (with `1.100.1-x86_64-pc-windows-msvc`), `just`, `git`, the Windows SDK and `fxc.exe` (via `vswhere` + the SDK bin dir), and `pwsh` 7 (needed by `install.ps1` tests) resolve **on the Windows side**; print exactly what is missing.
2. **Sync**: a Windows-side clone at `C:\dev\zookeepr` (never built through `\\wsl$`) is updated to the **current WSL revision**: `git push` of the current `HEAD` to a local bare remote the Windows clone fetches from (`/mnt/c/dev/zookeepr.git`), then `git -C C:\dev\zookeepr checkout --force <sha>` via `cmd.exe`. Uncommitted WSL changes are synced as a temporary commit on a `wip/win-sync` ref, never by copying files.
3. **Linux artifact**: build `linux/zookeepr` (musl, static) in WSL and copy it to `C:\dev\zookeepr\target\stage\linux\zookeepr`, because the Windows zip and the WSL deploy need it and MSVC can't build it.
4. **Build**: `cmd.exe /c "cd /d C:\dev\zookeepr && just build-win"`; the `build-win` recipe (defined in the justfile, Windows-only) runs `just fetch` on the Windows side (ghostty zip, ConPTY nupkg), `cargo build --release --target x86_64-pc-windows-msvc`, and stages `zookeepr-app.exe`, `zookeepr.exe`, `ghostty-vt.dll` (if DLL mode), `conpty\`, `linux\zookeepr` into `%LOCALAPPDATA%\zookeepr-dev\`.
5. **Launch** with a dev `ZOOKEEPR_HOME` (whose WSL instance root is hashed from its full path, D52).

`just win-check` = `cargo xwin clippy --target x86_64-pc-windows-msvc` for fast checks only (D17); xwin release builds would need a version-matched `GPUI_SHADERS_DIR` and are not used.

### CI matrix (D18)

Hosted `ubuntu-22.04` runners retire on 2027-04-17, so every Linux job runs on `ubuntu-24.04`; the glibc artifact is built **inside a pinned Ubuntu 22.04 container** (image digest pinned) so the runtime baseline stays glibc 2.35 (D3, D18).

| Job | Runner | Steps |
|---|---|---|
| `deny` | ubuntu-24.04 | `cargo deny check` (advisories, licenses, bans, sources) |
| `linux` | ubuntu-24.04, container `ubuntu:22.04@sha256:…` | setup Zig, rust-cache (key + Zig + ghostty versions), `just fetch`, apt deps, `cargo fmt --check`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, `cargo test --locked --workspace`, musl `zookeepr` build, boundary checks (`cargo tree`: app ↛ `zookeepr`, proto ↛ ghostty/ureq/any I/O crate), `just notices-check`, bindings-freshness check |
| `smoke-2204` | ubuntu-24.04, clean `ubuntu:22.04` container with only runtime libs | unpack the built tarball, `zookeepr --version`, `zookeepr-app --smoke` under Xvfb, `ldd` shows no symbol newer than glibc 2.35 |
| `windows` | windows-2022 | `just fetch` (ghostty zip + ConPTY), clippy `-D warnings`, tests (real ConPTY with the bundled DLL), build |
| `compat` | ubuntu-24.04 | pinned earlier-protocol daemon fixture (the previous release once one exists) vs new client: N−1 handshake + smoke, N−2 stop/restart via the management envelope |

Actions pinned by SHA; concurrency cancel-in-progress.

### Release artifacts (D55)

`release.yml` on tag `v*`: Linux job → `zookeepr-<ver>-linux-x86_64.tar.gz` (`bin/zookeepr-app`, `bin/zookeepr` musl, `share/applications/zookeepr.desktop`, icon, `install.sh`, LICENSE, THIRD-PARTY-NOTICES, `licenses/`) and the `linux/zookeepr` artifact; Windows job → `zookeepr-<ver>-windows-x86_64.zip` (`zookeepr-app.exe`, `zookeepr.exe`, `ghostty-vt.dll` if used, `conpty\conpty.dll`, `conpty\x64\OpenConsole.exe`, `linux\zookeepr`, notices, `install.ps1`). Smoke: `zookeepr --version`, `zookeepr-app --smoke`, no `vcruntime140` import. `SHA256SUMS`, GitHub Release. Unsigned (SmartScreen documented). `install.ps1` → `%LOCALAPPDATA%\Programs\zookeepr`, Start-menu shortcut, no PATH change unless `-AddToPath`; `install.sh` → `~/.local/share/zookeepr` + `.desktop`, `~/.local/bin` symlink only with `--global` (D55).

### Dev setup from scratch (this box: Fedora 45 on WSL2, systemd on, WSLg)

Bootstrap order matters: the toolchain must exist before any `cargo` command, and the repo skeleton (with `rust-toolchain.toml` and the `justfile`) must be committed before the Windows clone is created.

```sh
# 1. Rust: install the pinned toolchain explicitly (works before rust-toolchain.toml exists)
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --default-toolchain 1.100.1 --profile minimal
. "$HOME/.cargo/env"
rustup component add rustfmt clippy && rustup target add x86_64-unknown-linux-musl x86_64-pc-windows-msvc
cd ~/projects/zookeepr && rustup show   # once rust-toolchain.toml exists, it selects the same 1.100.1

# 2. Zig 0.17.x (distro zig may be another minor; libghostty-vt refuses it)
v=0.17.0   # replace with the M0 pin
curl -LO https://ziglang.org/download/$v/zig-x86_64-linux-$v.tar.xz   # verify sha256 from download/index.json
mkdir -p ~/.local/opt ~/.local/bin && tar -xJf zig-x86_64-linux-$v.tar.xz -C ~/.local/opt
ln -sf ~/.local/opt/zig-x86_64-linux-$v/zig ~/.local/bin/zig && zig version

# 3a. System packages, Fedora (this box)
sudo dnf install -y gcc clang lld llvm pkgconf-pkg-config git just \
  libxkbcommon-devel libxkbcommon-x11-devel wayland-devel libX11-devel libxcb-devel \
  vulkan-loader-devel mesa-vulkan-drivers mesa-dri-drivers fontconfig-devel freetype-devel \
  glx-utils vulkan-tools google-noto-sans-cjk-fonts google-noto-emoji-fonts
# 3b. Same on Ubuntu 22.04 / CI
sudo apt-get install -y build-essential clang lld pkg-config git libxcb1-dev libxkbcommon-dev \
  libxkbcommon-x11-dev libwayland-dev libvulkan-dev mesa-vulkan-drivers libfontconfig-dev \
  libfreetype-dev mesa-utils vulkan-tools fonts-noto-cjk fonts-noto-color-emoji

# 4. Cargo tools (needs step 1's toolchain on PATH)
cargo install --locked cargo-deny cargo-about cargo-xwin

# 5. Fetch pinned artifacts, build, run under WSLg
just fetch && just dev

# 6. Windows side, only after the skeleton (rust-toolchain.toml, justfile with build-win) is committed:
just win-preflight && just win
```

WSLg checks: `echo $WAYLAND_DISPLAY $DISPLAY` → `wayland-0 :0`; `glxinfo -B` → `D3D12 (<GPU>)` (llvmpipe = software, still usable and a good potato test). Force X11 with `WAYLAND_DISPLAY= just dev`; force GL with `VK_LOADER_DRIVERS_DISABLE='*'`; software with `LIBGL_ALWAYS_SOFTWARE=1`. Windows side (once): `winget install Rustlang.Rustup Microsoft.VisualStudio.2022.BuildTools Git.Git Casey.Just Microsoft.PowerShell` with the "Desktop development with C++" workload (MSVC + Windows SDK, incl. `fxc.exe`), then `rustup toolchain install 1.100.1`. Zig on Windows is installed **temporarily for the M0 S2 spike** when testing the static-lib option, and kept only if M0 picks it.

### Testing strategy

| Layer | What | How |
|---|---|---|
| `zookeepr-proto` | frame codec (split/partial frames, 16 MiB cap), serde round-trips, N−1 handshake selection, management envelope frozen-shape fixtures, layout resolution (two same-basename homes, socket length < 108 bytes, `/mnt/wslg` rejection, `envs/` filenames) | unit |
| daemon logic | start classification (incl. Windows boot-time tolerance), crash window, safe mode, reconcile of `Running`/`Pending`/`Backoff`, retry rules (clean exit, close, stop vs failed resume), resume ordering, `restart_if_idle` vs concurrent spawn, `PendingSetup` lifecycle (two pending worktrees, idle exit, relaunch, approve, hash change, crash in `setup_running`), completion/seen generations and wait reasons, usage predicate timeline (new install, notice, focus changes, credential change, headless manual refresh) | pure unit tests (deciding code separate from IO) |
| `store/` | atomic publication with fault injection at every step; missing primary → `.bak`; quarantine | unit + temp dirs |
| `git/`, `worktree/` | porcelain parsers (fixtures), create/remove/prune flows, `.worktreeinclude`, guards, slow teardown vs CLI deadline (op id) | integration with real `git` in temp dirs |
| `pty/` | spawn `sh -c 'printf hi; exit 3'`, resize, kill, exit code; idle terminal (no wakeups), blocked writer, background descendant holding the slave (exit still reported); Windows `cmd /c echo` through bundled ConPTY | integration (Linux + windows-2022) |
| daemon e2e | survive client exit, crash → resume, repeated immediate startup crashes → safe mode, normal exit then immediate daemon kill → not resumed, idle exit at 60 s (shortened via test hook), attach paint + credit + repeated overflow while output continues, split UTF-8/CSI/OSC/alt-screen across the paint boundary, resize ordering, large paste rejection, slow reader / XOFF, abrupt GUI death (bridge exits, client uncounted), raw-mode DA/DSR/7501 probe helper (canonical mode off, reads to the protocol terminator, exactly one reply detached and attached) | isolated `ZOOKEEPR_HOME`, real PTYs, never a real instance socket |
| `zookeepr-vt` | recorded byte streams (claude, codex, pi, omp, vim, htop) → screen text/attrs; paint + continuation → re-parse equals screen; mode 9001 survives repaint and `set_from_terminal`; font fixture | `insta` snapshots |
| UI | `zookeepr-app --smoke` renders one frame and exits 0 | Linux under headless weston/Xvfb, Windows runner |
| compat | earlier-protocol daemon fixture vs new client (N−1, N−2 via envelope) | CI `compat` job |
| manual per release | harness × {Linux, WSL, Windows} status (working/blocked/done/interrupted); shortcut collisions incl. Pi `Ctrl+Shift+P/O`, Claude `Shift+Tab`, `Ctrl+Tab` MRU, readline digit args; IME/dead keys (US-Intl, DE, CJK) on Windows/X11/Wayland; WARP in a GPU-less Hyper-V VM; WSL fresh-home deploy, truncated deploy, link repair, headless CLI start with every WSL window closed, `wsl --shutdown` → resume; Windows GUI → bridge → daemon chain from Explorer/WT/VS Code; sandboxed agents | checklist in `docs/` |

Rules: every test sets `ZOOKEEPR_HOME` and never touches real harness homes or credentials; suite runs in seconds; no sleeps > 100 ms; real-agent tests are manual (they cost money).

---

## Performance budgets

This is the **one canonical budget matrix**; M0 measures the GPUI-dependent rows (D25), M1 measures the mirror/attach rows on the production mirror, and M5 re-checks all of them with the same method. Research docs' older budgets are superseded.

**Measurement conditions.**

| Item | Fixed value |
|---|---|
| Profiles | **P1 potato**: 2-core/4-thread x86-64 laptop CPU (≈ i5-7200U class), 8 GB RAM, Intel UHD 620-class iGPU, Windows 11 + WSL2 (Fedora/Ubuntu), 1080p 60 Hz. **P2 software**: GPU-less Hyper-V VM, 4 vCPU / 8 GB, Windows 11 on WARP; and Linux llvmpipe (`LIBGL_ALWAYS_SOFTWARE=1`) under X11 and Wayland. **P3 dev box**: recorded for reference, never the pass/fail profile. The log records CPU, RAM, compositor, selected GPU adapter and backend. |
| Build | release profile (D18), dist artifacts, no debug logging (`ZOOKEEPR_LOG=info`) |
| Content | terminal 130×48 at 13 px; fixtures: recorded Claude session replayed to fill 10,000 scrollback lines; `cat` of a fixed 100 MB mixed ANSI file; 200×60 full-screen redraw script |
| Runs | **warm** = second launch, caches hot; **cold** = after reboot (Windows) / `echo 3 > drop_caches` (Linux); RSS read after 60 s settle |
| Statistics | latencies: ≥ 30 samples, report p50 and p95, pass on p95; RSS/size: 5 runs, report max; idle: 3 × 60 s windows |
| Processes | measured **separately and summed**: `zookeepr-app`, each daemon, each `core connect` bridge (`zookeepr.exe` / `wsl.exe` + in-distro `zookeepr`), WSL keeper (`wsl.exe` + in-distro `core keepalive`) |

| Metric | Target (P1 unless stated) | How measured |
|---|---|---|
| App-owned timers while idle | **0** registered timers/animation frames in app, daemon, bridge, keeper when no output, window unfocused, usage footer with countdowns visible (countdown tick paused when unfocused) | trace instrumentation of every timer/`recv_timeout` arm; this is a pass/fail code property |
| Observed idle wakeups (same scenario) | daemon, bridge, keeper: ≤ 0.1/s each; app: ≤ 1/s incl. GPUI, compositor and driver wakeups, reported separately | `perf stat -e sched:sched_switch` / `pidstat -w`; Windows ETW CSwitch |
| First frame after launch | p95 < 300 ms warm, < 1 s cold; black from the first frame | process start → first present (trace log) |
| App RSS, 1 env, 1 visible terminal (10k lines) | ≤ 120 MB | VmRSS / Windows private working set |
| App RSS, 4 terminals (1 visible + LRU 2 + 1 detached) | < 150 MB | same |
| Daemon RSS | ≤ 15 MB idle + ≤ 10 MB per terminal at full scrollback | libghostty `MEMORY_USAGE` + RSS |
| Bridge / keeper RSS | ≤ 5 MB each (our process; `wsl.exe` reported separately) | same |
| Product total: native + 1 WSL env, 4 terminals each, 2 busy hidden LRU tabs | ≤ 280 MB summed; CPU of the busy-hidden case reported per process | sum of the above |
| Attach paint (10k lines) | p95 < 50 ms native, < 150 ms over `wsl.exe` | trace spans `terminal.attach` → `PAINT_END` fed |
| Throughput `cat` 100 MB | daemon parse ≥ 100 MB/s Linux; UI keeps ≥ 30 fps while it runs | timed `cat` in a visible tab |
| Keypress → photon | p50 ≤ 1 frame, p95 ≤ 2 frames at 60 Hz | high-speed capture, 30 presses (manual) |
| CLI round trip `zookeepr status` | p95 ≤ 5 ms Linux/WSL, ≤ 10 ms Windows | `hyperfine -N --runs 50` |
| Full redraw 200×60 on P2 (WARP, llvmpipe) | **≥ 30 fps** p5 frame rate — a gate, not a record | spike benchmark |
| Binaries | `zookeepr` musl ≤ 10 MB; `zookeepr-app` ≤ 25 MB incl. fonts | CI artifact size |
| Auto-resume of 6 agents on P1 | no UI frame > 100 ms; ≤ 2 agent spawns concurrent | trace |

---

## Risks

Ranked by impact × likelihood.

| # | Risk | Impact | Mitigation | Retired by |
|---|---|---|---|---|
| 1 | GPUI fails the gate: idle wakeups (one audit: 743 ms CPU/idle min), no guaranteed WARP adapter (D3D11 path doesn't request WARP explicitly), WSLg/llvmpipe glitches | High: UI stack swap | explicit `x11` + `wayland` features; the spike logs compositor, adapter/backend and RSS and must meet the [budget matrix](#performance-budgets) incl. ≥ 30 fps on P2; prefer a small documented backend fix in `PATCHES.md`; the winit + wgpu + glyphon fallback (D25) shares GPUI's wgpu paths, so it is adopted only after it passes the same gate on the failing configuration | M0 GPUI spike |
| 2 | OSC 7501 status breaks in transport or integration (callback wiring, probe reply path, ConPTY passthrough) although the 1.1.0 API exists | High: no status | M0 S1 callback + probe test on Linux; M0 S4 bidirectional ConPTY test; recorded harness streams in CI | M0 build + ConPTY spikes |
| 3 | Zig 0.17 static musl and Windows MSVC builds unproven (Herdr used 0.16); `ring` cross-C for musl; musl malloc slows parsing | High: no daemon binary | spike both targets; DLL default on Windows; `zig cc` for ring; measure and add an allocator if needed | M0 build spike |
| 4 | ConPTY drops OSC 7/133/7501 or their replies (inbox certainly; bundled version-dependent) | High for Windows-native status | test 1.24.260710001 vs newest 1.25.x both directions; pin + hash; degraded banner on inbox fallback (D20) | M0 ConPTY spike |
| 5 | Detached daemon lands in the GUI's kill job, or an outer launcher job (VS Code, some terminal hosts) forbids breakaway | High: closing the app kills every terminal | `BREAKAWAY_OK` on our bridge job, explicit breakaway, post-launch membership check, never accept fallback (`breakaway_denied`); M0 S5 on the real GUI → bridge → daemon chain from Explorer/WT/VS Code | M0 detach spike |
| 5a | WSL keeper launched via interop is not detached on the Windows side, or interop is missing (`WSL_INTEROP` stripped, binfmt lost) | High: headless WSL agents die with the last WSL window | daemon-owned keeper with relaunch, `persistence:"degraded"` surfaced everywhere; M0 S5 headless test (close every WSL window, wait past idle, reconnect) | M0 keepalive spike |
| 5b | `systemd-run` service starts against the wrong instance (env not inherited) or collides between isolated homes | High: dev/test runs touch real workspaces | allowlisted `--setenv`, instance-namespaced unit, socket-path self-check, two-home coexistence test | M0 S5 |
| 6 | Daemon crash kills all terminals (no holder) | Medium-High: lost builds/dev servers | panic isolation per thread, fuzz/soak PTY→VT path, auto-resume for agents/shells, holder seam kept | M1 + M5 soak |
| 6a | Crash loop resumes the crashing terminal forever, or resumes a normally exited one | Medium-High | synchronous marker + crash window before recovery; synchronous lifecycle writes; repeated-crash and exit-then-kill tests | M1 |
| 6b | Mirror corruption across repaint/resize (orphaned escape suffix, old-width bytes parsed at new width) | Medium-High: garbled screens | `PAINT_BEGIN/END`, continuation tracking, size owner + `SIZE_APPLIED`, input gating; split-sequence and resize tests | M1 |
| 6c | Non-systemd Linux: descendants that ignore SIGHUP outlive the daemon; resume duplicates a live agent | Medium | `killpg`, pid/start-time duplicate check before resume (`Stopped{still_running}`), documented weaker guarantee | M3 |
| 7 | Claude OAuth endpoint 429s / ToS; honest UA rejected | Medium: Claude usage missing, account risk perception | statusline primary, skip when fresh, single watched poller, Retry-After binding, notice, switches; statusline-only fallback | M4 |
| 8 | Codex OSC 7577 not emitted (older versions, non-eligible launches incl. Windows); `resume --last` picks the wrong session | Medium: wrong conversation resumed | authenticated 7577 where available; otherwise labelled `session_ambiguous`, never two panes on one guessed id; backoff to Stopped | M3 |
| 9 | Nerd Font licensing (aggregate incl. unlicensed Font Logos) | Medium: ship blocker | audit exact file; build without uncleared sets; `licenses/` | M0 audit, M5 notices |
| 10 | IME / dead keys broken in GPUI (Herdr patches Win1, L3, L6) | Medium: unusable for non-US users | test matrix; vendor + `PATCHES.md` only when bitten | M1 |
| 11 | Sandboxed agents (Claude bwrap, Codex workspace-write) can't `connect()` to the socket | Medium: CLI unusable inside sandboxes | `sandbox_denied` + skill hint to escalate; test Codex in WSL early | M3 |
| 12 | Resume storm on weak PCs (several Node agents) | Medium | shells first, 2 agents at a time, output-or-3 s gating, backoff | M3 |
| 13 | Old daemon / new app protocol drift during update windows; silent restart races a new spawn | Medium | one `proto` integer, additive-only within it, N/N−1, stable management envelope for any version, atomic `restart_if_idle`, CI `compat` job | M1 + CI |
| 14 | AF_UNIX on Windows: ACL inheritance, AV/EDR, long or non-ASCII `%LOCALAPPDATA%` paths (≥ 108 bytes) | Low-Medium | explicit owner DACL + socket ACL check + second-user denial test; < 108-byte check; named pipe fallback (overlapped I/O) only if needed | M0 AF_UNIX spike |
| 15 | Windows `.cmd` shims: 8191-char prompt limit, escaping | Low-Medium | real `.exe`, then node entry point; `prompt_too_long`/`prompt_unencodable` (no paste fallback, D40) | M3 |
| 15a | Hosted runner retirement (ubuntu-22.04 on 2027-04-17) silently raises the glibc baseline | Low-Medium | `ubuntu-24.04` runners + pinned 22.04 build container + clean 22.04 smoke job | CI setup |
| 15b | Default chords collide with harness shortcuts (Pi `Ctrl+Shift+P/O`) | Low-Medium | `[keys]` rebinding, "Send next chord to terminal", documented collisions, manual checks per harness | M1 + M3 |
| 15c | Same-user socket grants full terminal control; agents can drive each other | Low-Medium (accepted trust model) | owner-only socket, no elevated daemon by default, explicit `docs/security.md` | M5 docs |
| 16 | Double parse (daemon + mirror) memory/CPU | Low | attach visible + LRU 2 only; measure paint cost and two busy hidden LRU tabs; reduce hidden attachment if the budget fails | M1 measurement |
| 17 | GPUI Windows release needs `fxc.exe` on a Windows host | Low | native MSVC (D17); CI windows-2022 | M0 |
| 18 | `.worktreeinclude` on huge ignored trees (`node_modules`) | Low | listing intersection, measure; document | M2 |
| 19 | Git version spread (Ubuntu 20.04 git 2.25) | Low | `git_too_old` below 2.31; newline porcelain below 2.36 | M2 |
| 20 | WSL registry discovery incomplete or WSL not installed | Low | `wsl -l -q` fallback after confirming the WSL service exists (no installer launch) | M1 |

---

## What we take from Herdr / Orca / other ADEs, and what we cut

| Source | Take | Cut |
|---|---|---|
| Herdr core (`hc`) | framing `wire.rs`; lock/autostart dance (`client.rs`, `server.rs`); detached spawn (`platform/windows.rs:778-860`); PTY code shape incl. the cancellable poll over master + stop fd (`platform/unix.rs`, `windows_pty.rs`, `windows_env.rs`); `paint_with_reflow` + continuation appended outside the painter, zero-history recovery paints (`viewers.rs`); 7501 status store (`status.rs`, but with a completion generation instead of "any departure from working"); restart backoff (`kept.rs`); bundled ConPTY pin; static musl release | holder processes, tails, adoption, DRAIN; machines/SSH/iroh; templates, notes, parent/child; `hc attach` multi-viewer; query stripping relay; stitch; file put/edit; labels/doc CAS; executing OSC 7577-reported resume argv/cwd (we take only the validated UUID); separate 9001 mode scanner (ghostty 1.1.0 tracks it); sweeps; env capture/handoff; 2 Hz foreground polling; sessions; OpenRPC/plain mode; self-update; tokio |
| Herdr app | GPUI terminal painter (`RowOp`, `keep_rows`), sprites, Windows titlebar, sidebar arrangement (`defaults/layouts/main.json`), blocked > done > working > idle ranking, "seen" turn tracking, `hc connect` child-bridge pattern, `write_atomic` | ~40 vendored GPUI patches (start with none), QuickJS mods, right files panel, split layouts, one-global-distro WSL, keep-awake forever |
| Orca | worktree base probe order + `branch.<b>.base`; setup SHA-256 trust; no focus steal from CLI; skill-stub pattern (`orca skills get`); `--no-daemon` for Codex; `sandbox_denied` hint; usage sources, 15 min/5 min/backoff rules, 80/90 tone, stopped-distro "never boot" rule; Job Object + `dwFlags = 0`; "only lock holder touches the endpoint" | Electron/xterm.js, TS daemon + live handover (74 protocol versions), hooks into agent configs, WSL Node runtime/relay, UNC credential reads, 13 providers, spend/credits, bottom status bar, kanban, `orca.yaml` |
| Conductor | fetch-then-branch from `origin/<default>`, `.worktreeinclude`, 10-port block | Mac-only chat app, bundle size |
| Paradev | "Quit and stop all terminals" vs window close (D12), wait-for-setup before agent, Clear Status | hooks/wrappers for status |
| Claude Code agent view / cmux | needs-input-first attention, show the question text (7501 `msg`) | LLM summaries, hook-based status |
| Zed | BEL in unfocused terminal → attention (D30), MRU `Ctrl+Tab` | — |
| VS Code | sibling `<repo>.worktrees/<name>` default (D33) | — |
| Cursor/Grok Build | per-OS setup keys (`setup_windows`) | count-based auto-deletion ignoring git status |
| workmux / agent-deck | small CLI surface, `agent send/output` naming | tmux dependence, screen scraping |
| Ecosystem-wide anti-patterns | — | worktrees in temp dirs or inside the repo, telemetry, permission-bypass defaults, chatty WSL probing, one web renderer per terminal |

---

## Deferred past v1

Not v1 work (DECISIONS "Deferred past v1"); each needs its own decision to come back:

- Terminal scrollback search.
- Plain-URL detection and link opening (OSC 8 is parsed, no click action).
- Debug overlay.
- Bare-repository worktree layouts.
- Navigation history (`nav.back`).
- Cross-environment usage substitution.
- Saved screens on disk (scrollback stays memory-only).
- Harness hook fallbacks for status.
- A generic `exec` RPC (the subprocess runner stays daemon-internal).
- Holder processes and live daemon handover.
- Autostart at login.
