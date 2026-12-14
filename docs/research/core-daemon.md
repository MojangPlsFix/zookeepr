> Non-authoritative research. Superseded by docs/DECISIONS.md wherever they conflict.

# Core daemon: terminals that outlive the app

> **Research input, not authoritative.** This was written during planning on 2026-12-13. Where it disagrees with [`../DECISIONS.md`](../DECISIONS.md), the decision record wins. Superseded topics include: PTYs in the GUI process, the `zk`/`ZK_*` names, the `zk guest`/`zk-host` relay, passive-only usage, the right agent panel and `~/.cache` deploy paths. See [`../PLAN.md`](../PLAN.md) for the current design.

Scope: the persistent background process that owns terminals, so they survive closing zookeepr. Covers who owns VT state, the process topology on Windows/WSL/Linux, daemon start/stop/crash/upgrade, what state lives in the daemon versus the app, the wire protocol, persistence and auto-resume, binary layout, and what we cut from herdr-core.

This doc **reverses** the earlier "no daemon" decision (`_conflicts.md` C7 and glossary rows "WSL host mode", "Resume"; `architecture.md` TL;DR 1–2; `terminal-core.md` TL;DR 7) because of binding user decisions 1–2: terminals must survive closing the app, and agents resume automatically after a reboot or daemon crash. Names follow decision 7: the binaries are `zookeepr` and `zookeepr-app`, and env vars use the `ZOOKEEPR_` prefix. Wherever older docs say `zk`, `zk guest`, `zk host --stdio` or `ZK_*`, read the names below.

Reference repos (read-only): `/home/mojangplsfix/projects/_refs/{herdr-core,herdr-app,orca}`. Paths below are relative to `_refs/`.

---

## TL;DR

1. **One `zookeepr core` daemon per environment.** The Windows host gets one, each WSL distro gets one (running inside the distro), and native Linux gets one. The daemon owns the PTYs, an **authoritative libghostty-vt screen per terminal**, and the workspace model for its environment (projects → worktrees → terminals/tabs). It draws nothing. The GUI (`zookeepr-app`) is a client of every daemon. The agent CLI (`zookeepr …`) talks to its own environment's daemon directly, so **it works with the window closed**.
2. **The daemon parses, and the app re-parses (Herdr's model).** On attach, the daemon sends a **VT "paint"** built from its screen: history, screen, modes, cursor and title. Live raw bytes follow. The app feeds both into its own libghostty terminal for rendering and key/mouse encoding. Only the daemon answers terminal queries; the app drops its own replies.
   - We need this because resumed agents run with **no GUI attached** and still need DA/DSR/OSC replies. Codex exits when nobody answers its cursor-position query (openai/codex#2805, #4415).
   - The other options are worse. A raw replay ring can't answer queries and loses modes set before the ring's start. Cell diffs need a new, large protocol.
3. **The app attaches only to what it shows** (the visible tab plus a small LRU). Hidden terminals cost the app nothing. Status, title, cwd and exit reach the app as small events. Bytes are parsed twice only for the terminals on screen.
4. **Transport.** On every OS the frame is `[u32 stream][u8 kind][u32 len][payload]` (Herdr's `wire.rs`). Stream 0 carries JSON control messages and events. Each attach gets its own stream with byte-credit flow control. A viewer that falls 4 MiB behind gets a fresh paint, never a backlog. The endpoint is a local AF_UNIX socket on Linux, WSL and Windows (`uds_windows` until std's Windows AF_UNIX is stable). The app reaches a WSL daemon through `wsl.exe -d <distro> --exec …/zookeepr core connect`, a stdio⇄socket byte pump, the same as Herdr's `hc connect`.
5. **Start and lifetime.**
   - Any client (app, CLI, bridge) autostarts a missing daemon detached, guarded by `spawn.lock`. The daemon holds `core.lock` for its whole life.
   - Windows: `DETACHED_PROCESS | CREATE_BREAKAWAY_FROM_JOB` with a restricted handle list (herdr-core `platform/windows.rs:778-860`). All terminal children go into a **kill-on-close Job Object** owned by the daemon, so a dead daemon never leaves orphans that a resume would duplicate.
   - Linux: `systemd-run --user` transient service when a user manager is present, else `setsid`.
   - The daemon **exits after 60 s with no live terminals and no clients**.
6. **WSL keep-alive.** A WSL distro stops about 15 s after its last `wsl.exe` client exits, even with services running (`instanceIdleTimeout` default 15000; Herdr keeps a hidden `wsl.exe … tail -f /dev/null` alive for this reason, `herdr-app/src/wsl.rs:357-402`).
   - The app starts one hidden, detached `wsl.exe -d D --exec zookeepr core keepalive` per distro.
   - It lives exactly as long as that distro's daemon. Once the daemon idle-exits, the distro and VM can stop normally.
7. **Upgrades never kill live terminals silently.**
   - The daemon runs from a **versioned copy**: `…/zookeepr/core/<ver>-<hash8>/`. Installers can replace the app while an old daemon runs (Windows exe locks), and terminals' `PATH` points at the matching CLI.
   - Handshake: same `proto` → compatible, and the app shows "core update pending". It auto-restarts the daemon when the daemon has no live terminals, or when the user clicks Restart. Agents then resume.
   - Different `proto` → banner with a one-click "Restart core (N terminals; agents resume)".
   - **No holder processes and no live handover in v1.** That keeps the daemon to one process. The PTY module sits behind a seam so a Herdr-style holder can be added later if needed.
8. **Persistence and auto-resume.** `workspace.json` holds projects, worktrees, terminal records (argv, kind, cwd/last_cwd, harness + session id, order, size). The daemon writes it debounced and atomically. `core.json` records clean/unclean exit, boot id and recent start times.
   - On start the daemon resumes every terminal that was **lost** (reboot, crash, logout, planned restart), but never one that **exited** on its own.
     - Shells come back as login shells in their last cwd.
     - Agents come back with their harness's resume argv and stored session id.
     - Other commands come back as a fresh shell; they are never re-run (Herdr rule).
   - Guards against crash loops and resume storms:
     - Spawns are staggered: shells first, then agents one or two at a time.
     - Per-terminal backoff: 1.5 → 3 → 6 → 12 → 30 → 60 s (herdr `kept.rs:10-27`). After 5 rapid failures the terminal is marked stopped.
     - **Safe mode**: 3 unclean starts within 5 minutes in the same boot means nothing auto-resumes and the UI offers "Resume all".
9. **Binaries: two.**
   - `zookeepr` is the CLI plus the `core serve|connect|keepalive|stop|restart|status` modes. It links libghostty-vt **statically**: static musl on Linux (Herdr-core ships exactly this, `herdr-core/.github/workflows/release.yml`), and MSVC on Windows (static via Zig like herdr-core, or DLL beside it).
   - `zookeepr-app` is the GUI and also links libghostty-vt.
   - The CLI can no longer be "no ghostty". Architecture's crate rule changes accordingly.
10. **Size target: ~5–7k lines for the daemon plus CLI**, excluding git/worktree and harness logic. Compare herdr-core's ~44k and Orca's ~62k lines of TS daemon (`orca/src/main/daemon`, 608 files) with 74 protocol versions. We cut machines/SSH/iroh, via, templates, notes/parent-child, file put/edit, stitch, OSC 7577 resume, sweeps, env capture/handoff, holders/handover, OpenRPC/plain mode, multi-viewer size control, self-update and tokio (full table below).

---

## How Herdr does it

### Three tiers: holder → core → app
- **Holder** (`herdr-core/crates/herdr-core/src/holder.rs:1-4`): "owns every PTY, is every program's parent, always reads output. Spawn, pump, resize, signal, reap. No parsing, no policy."
  - It keeps a **~1 MB tail per terminal** (`TAIL_BYTES = 1 << 20`, `holder.rs:17`), so a core that crashed can rebuild screens.
  - It restarts a crashed core.
  - Wire: `[kind u8][terminal u32][len u32]` with JSON control and raw bytes (`holder_proto.rs:1-3`).
  - A `DRAIN` message tells an old-build holder to take no new terminals and exit once empty (`holder_proto.rs:22-23`; `runtime/holders.rs:148-179`).
- **Core** (`hc serve`, `server.rs:1-2,59-77`): one per session, guarded by `core.lock`, serving a Unix socket (named pipe on Windows).
  - It holds **one libghostty-vt `Screen` per live terminal** (`runtime.rs:1-2`).
  - It answers terminal queries itself. Its relay passes every byte to viewers except the queries the screen already answered (`relay.rs:1-8`).
  - It reads status only from OSC 7501 (`status.rs:1-3`; AGENTS.md "Status comes only from OSC 7501").
  - At startup it adopts terminals from every running holder by replaying their tails (`runtime/holders.rs:38`, `adopt` ~`:204-265`).
- **App** (`herdr-app`, GPUI) is a pure client through **one child process `hc connect`** that speaks the framed protocol on stdio (`herdr-app/src/hc.rs:1-2,369-500`).
  - The app keeps **a second libghostty terminal per pane**: "every byte is parsed twice" (`terminal-core.md:53`; `herdr-app/src/vt.rs`).

### Who owns VT state: the core, and viewers re-parse a paint
- `terminal.attach` returns a channel. The core sends a **first paint**, then raw live bytes (`viewers.rs:1-2,99-137,620-631`; `schema/README.md` "Attach streams").
- The paint comes from `Terminal::paint_with_reflow` (`crates/ghostty-vt/src/lib.rs:742-833`). It soft-resets the viewer and turns off mouse/paste/sync/kitty modes. Then it sends up to `history` scrollback lines through libghostty's **VT formatter**, then the screen with modes, cursor and title.
  - For an alternate-screen app it restores a **libghostty snapshot** (`snapshot()/restore()`, `lib.rs:854-870`), so the viewer also gets the hidden primary screen.
  - Herdr-app asks for `history: 2000` (`hc.rs` `attach`).
- ConPTY's win32-input-mode request (DEC 9001) is not kept by the screen. The relay tracks it separately and replays `CSI ?9001h/l` in the paint (`relay.rs:32-35,162`; schema README).
- Flow control: a stream starts with **256 KiB credit**. A viewer **>4 MiB behind gets a repaint instead of the backlog** (`wire.rs:27-30`; `schema/README.md:144-146`).
- Events: `events.subscribe` returns a snapshot plus `seq`. A slow subscriber gets `missed` and a fresh snapshot (`events.rs:1-2`).
  - `foreground` is polled "about twice a second" (`schema/README.md:182`). That is a potato cost we avoid.

### Start, single instance, detach
- `connect_or_start` connects, or takes `start.lock`, waits for `core.lock`, spawns `serve` detached and waits up to 15 s for the socket (`client.rs:85-139,267`).
- Windows: `spawn_detached` uses `DETACHED_PROCESS` plus `CREATE_BREAKAWAY_FROM_JOB` (retrying without breakaway on `ERROR_ACCESS_DENIED`). A `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` passes only NUL and the log handle, and there is deliberately **no new process group**, which "would turn off Ctrl+C for every program" (`platform/windows.rs:771-860`).
  - Pipes are `PIPE_REJECT_REMOTE_CLIENTS` with a DACL for the user + SYSTEM and an integrity label (`windows.rs:256-282`).
  - Note `windows.rs:42`: synchronous I/O on one pipe is serialized, so Herdr needs overlapped I/O.
- Linux: when a user systemd manager exists, cores and holders run as **`systemd-run --user` transient services**, so "a desktop crash, a logout or an ssh login ending can't take them along" (`platform/systemd.rs:1-4`).
  - Unit properties: `KillMode=process`, `OOMPolicy=continue`, an EnvironmentFile, and a shutdown-ordering guard (`systemd.rs:83-147,246-277`).
  - It also tries `loginctl enable-linger` (`systemd.rs:423-455`).
  - Fallback is a plain `setsid` (`platform/unix.rs:298-319`).
- Environment: a started core loads exports from the **login shell**, and a planned restart hands the old environment over (`restart.rs`, README "Install"). On Windows each spawn re-reads user/system env from the registry with `CreateEnvironmentBlock` (`platform/windows_env.rs:14-47`), so PATH changes appear without restarting the core.

### WSL
- With WSL configured, "herdr-core (`hc`) … run inside that distribution via `wsl.exe`" while the app stays on Windows (`herdr-app/src/wsl.rs:1-5`).
- Transport: the stdio of `wsl.exe -d D … hc connect` (`wsl.rs:420-449`, `core_bin.rs:37-44`), with `WSL_HELLO_TIMEOUT = 45 s` (`hc.rs:15`) for cold VM boots.
- **Keep-awake:** after connecting, the app starts a hidden `wsl.exe -d D --exec sh -c "exec tail -f /dev/null" herdr-app-keep-awake` through PowerShell, de-duplicated by a named mutex (`wsl.rs:357-402`, called at `hc.rs:491`).
  - On quit it is stopped **only if the user switched away from that distro** (`main.rs:219-223`). So the keeper deliberately outlives the app, and with it the distro and core.
- Only one distro is active at a time.

### Layout lives in the core, as an opaque document
- Herdr-app stores its shared layout ("Machine-owned layout documents", `mirror.rs:1`) **in the core** with `doc.get` / `doc.set` and a CAS `version` (`mirror_sync.rs:75-110`). Private view state (focus, recent, attention) stays app-side (`mirror.rs:44-61`).
- herdr-core itself refuses layout semantics: "Core is a runtime, not a multiplexer" (`herdr-core/AGENTS.md`).
- Lesson: terminals and the workspace that names them must live and die together, but a CAS-synced opaque blob means the CLI can't act on the layout. zookeepr makes the model typed and daemon-owned instead.

### Versioning and upgrade
- The app checks `hello`: `generation` must equal `GENERATION = 1`, the version must be ≥ `distribution/core-version`, and every method in `USES` must be present (`hc.rs:239-300`).
- herdr-core's API "only grows" and is checked against `released.openrpc.json` (`schema/README.md:13-18`).
- `hc update` restarts the core while **holders keep the programs running**, and the new core adopts them (README; `docs/security.md` "Updates").

### Resume
- `--keep` terminals that lose their program restart in place with a backoff (`kept.rs:10-27`). "Recovery starts a fresh shell, never reruns the task" (README:63).
- An optional `restore_screen` shows the lost program's last screen above the new shell (README:66-75).
- Programs may report their own resume argv via **OSC 7577**, authenticated with an HMAC token (`resume.rs:15`, `resume/protocol.rs`). zookeepr doesn't need this: it launches agents itself and knows their session ids (`agents.md:14,38`).

---

## How Orca does it

- **Two processes for one job.**
  - The TypeScript `DaemonServer` (`orca/src/main/daemon/`) owns sessions, **headless xterm.js emulation**, scrollback, snapshots and attach/replay.
  - The Rust `native/orca-terminal-host` owns only "live OS PTY handles, child process I/O, and process-tree inspection — and nothing else" (`orca/native/orca-terminal-host/README.md:3,26-31`).
  - The host can run detached behind a 0600 socket or an owner-only named pipe with a bearer token. It supports **live handover** between daemon versions (`README.md:9-13`).
  - It retires via an idle reaper 15 s after the last PTY exits.
- **Same VT ownership as Herdr.** The daemon serializes the headless emulator into ANSI snapshot fields (`snapshotAnsi`, `scrollbackAnsi`, `rehydrateSequences`, `modes`, `cwd`), and the renderer replays them into xterm.js (`protocol/terminal-snapshot.ts:11-35`, `emulation/headless-emulator-snapshot.ts`).
- **Cold restore after reboot.** It keeps durable per-session history logs and checkpoints on disk (`daemon/history/storage/*`, `history/restoration/*`) to repaint terminals after the process is gone.
- **The cost of a persistent daemon with handover:**
  - `PROTOCOL_VERSION = 74`, with a comment per bump, because "daemons survive app updates, so wire behavior must be version-gated" (`protocol/daemon-protocol-version.ts:1-35`).
  - Endpoint ownership races produced "twenty-three defects, all the same interleaving" (`daemon/AGENTS.md:7-18`).
  - A respawn throttle allows 5 attempts per 60 s (`launch/daemon-respawn-throttle.ts:12-13`), plus a 32 s recovery budget (`launch/daemon-recovery-budget.ts`).
  - About 62k lines of non-test TS in `src/main/daemon`.
- Host wire `pty-bridge-v1`: `[u32 BE len][u8 kind][payload]`, JSON commands and binary data tagged with the pty id. Per-session **16 MiB bounded write queue** on a writer thread. Windows children are started suspended and put into a kill-on-close Job Object (`README.md:20-24,47-60`).
- WSL: about 300 files, including a Node runtime inside the distro, interop repair and a guest relay (`architecture.md` "How Orca does it"). It confirms "stdio-framed guest per distro", which we keep.

**Takeaways:**
- Both references put the emulator in the long-lived process and ship a VT/ANSI repaint to the renderer on attach. We do the same.
- Avoid what made Orca's daemon expensive:
  - live handover;
  - two emulator implementations;
  - durable byte logs;
  - TCP or interop;
  - an ever-growing compatibility matrix. We use one `proto` integer and restart on mismatch.
- Take Orca's simple rule: **only the lock holder may touch the endpoint**.

---

## Options & tradeoffs

### 1. Who owns VT state

| Option | Reattach correctness (alt screen, modes, scrollback) | Queries with no GUI attached | Memory | Bandwidth over `wsl.exe` | CPU on potato | Build impact | Verdict |
|---|---|---|---|---|---|---|---|
| **A. Daemon buffers raw bytes (ring, e.g. 1 MiB); app replays** | Broken once the ring wraps. Mode-setting bytes (1049 alt screen, 2004 paste, kitty keys, 1000+ mouse) emitted earlier are gone, so keys encode wrongly and screens corrupt. Needs ad-hoc mode tracking, which becomes a parser anyway. | **None.** Agents resumed headless hang or exit on DA/DSR (Codex: openai/codex#2805). OSC 7501 query unanswered. | Ring per terminal (small) | Replays the whole ring on each attach | Lowest (no parse in daemon) | Daemon needs no ghostty | **No** |
| **B. Daemon parses (libghostty-vt); attach = VT paint + live bytes; app re-parses** (Herdr, Orca) | Exact, from the authoritative screen: history, alt screen + hidden primary, modes, cursor, title. Flaky viewers just get a repaint. | **Yes**: the daemon answers everything (DA1/2, DSR, OSC 10/11/7501, XTVERSION, 2048, CSI t) using display facts from the app | Daemon VT per terminal + app VT only for attached terminals | Paint (≈ history size, one-off) + raw bytes | Double parse only for attached terminals. libghostty is fast; agent output is KB/s. | Daemon links libghostty → static musl via Zig (herdr-core does it) | **Choose** |
| C. Daemon parses; app gets cell/row diffs, no VT in app | Exact | Yes | Lowest app memory | Row diffs for busy TUIs can exceed the raw byte rate; scrollback/selection/search need round trips | Single parse | New, large protocol (styles, graphemes, hyperlinks, cursor, modes for input encoding, scrollback paging). Nobody to copy. | No |
| D. Like B, but transfer **libghostty binary snapshots** instead of a VT paint | Most exact (incl. partial escape continuation, ordered READY-then-history for progressive load) | Yes | Same as B | Smaller than VT [INFERENCE] | Decode cheaper than re-parse | Snapshot format v1 is "a work in progress and doesn't carry a binary-compatibility guarantee" (lib.ghostty.org/vt/guide-snapshots.html), so daemon and app must have the **same** ghostty build; breaks during upgrade windows | Later optimisation only when builds match; v1 uses the VT paint |

Notes for B:
- The app's libghostty instance is a **mirror**. It registers no `WRITE_PTY` callback, so its replies are dropped, and only the daemon answers. That is simpler than Herdr's "strip answered queries" relay, which exists because Herdr viewers can be arbitrary real terminals (`hc attach`). We still port the 9001 tracking.
- The paint includes up to `scrollback` history (default 10,000 lines / 8 MiB cap, `terminal-core.md` TL;DR 9). [INFERENCE] That is roughly 1–2 MB of VT, about 10–20 ms to parse. It is measured in M0.
- The daemon keeps parsing even when nobody watches. That guarantees status, title, cwd and query replies, and the PTY is never blocked by a slow viewer.

### 2. Topology

| Option | Survives app close | WSL | Agent CLI without GUI | Complexity | Verdict |
|---|---|---|---|---|---|
| T1. App owns PTYs + non-persistent `zk host --stdio` per distro (old plan) | No | Host dies with the app | No | Lowest | Violates decision 1 |
| **T2. One daemon per environment (Windows host, each WSL distro, native Linux); app connects to each** | Yes | Daemon inside the distro; app via `wsl.exe … zookeepr core connect`; keep-alive client | **Yes**: each env's CLI talks to its local daemon | Medium: identical daemon code everywhere, one bridge mode | **Choose** |
| T3. One Windows daemon that also drives WSL PTYs via stdio hosts it spawns | Yes, while the Windows daemon lives | Windows daemon keeps `wsl.exe` hosts and thereby the distros alive | CLI in WSL needs a relay back to Windows | Two daemon kinds, a relay hop for every WSL byte, and Windows-only process supervision of Linux PTYs | No |
| T4. T2 + Herdr-style holder process per env (PTYs survive daemon crash/upgrade) | Yes, plus daemon crash/upgrade | Same | Same | +1 process type, a holder protocol, tail buffers and adoption (~1.8k lines in Herdr: `holder.rs`, `holder/output.rs`, `runtime/holders.rs`, `holder_proto.rs`) | Defer; keep a seam |

### 3. PTYs across daemon restart (crash or upgrade)

| Option | Unix | Windows | Cost | Verdict |
|---|---|---|---|---|
| **Die with the daemon; auto-resume** | Master close → SIGHUP | Kill-on-close job | 0 | **v1** |
| Holder process (Herdr) | ✓ | ✓ | ~1.8k lines + tails + drain/version logic | Later, if crashes/upgrades hurt in practice |
| FD passing (`SCM_RIGHTS`) to the new daemon | ✓ | ✗ (an HPCON can't be handed over; Orca bans it, `orca-terminal-host/README.md:31`) | Unix-only path | No |
| Live handover (Orca v69) | ✓ | ✓ | Very high (`daemon-live-handover*.ts`) | No |

Killing children when the daemon dies is required for correct auto-resume. Otherwise an orphaned `claude --resume <id>` and the resumed one fight over the same session.

### 4. Windows IPC endpoint

| Option | Notes | Verdict |
|---|---|---|
| **AF_UNIX socket file** (`uds_windows` 1.2.1, used by herdr-app `control.rs:9-11`) | Same blocking-thread code as Unix; Winsock allows concurrent send/recv on one socket; the ACL comes from `%LOCALAPPDATA%` (user-only). Needs Windows 10 build 17063+. std support is still nightly-only (`windows_unix_domain_sockets`, rust-lang/rust#150487; stabilization PR #165089 open), so switch to std when it lands. | **Choose** |
| Named pipe (herdr-core) | Explicit DACL plus integrity label and `PIPE_REJECT_REMOTE_CLIENTS`. Needs **overlapped I/O**, because sync I/O on one pipe is serialized (`herdr-core/.../windows.rs:42`), plus a second code path. | Fallback if AF_UNIX misbehaves (AV/EDR) |
| TCP loopback + token | Firewall prompts, port capture (Orca), remote-reachable mistakes | No |

### 5. Keeping a WSL distro alive after the app closes

| Option | Behaviour | Verdict |
|---|---|---|
| **K1. Detached hidden `wsl.exe -d D --exec zookeepr core keepalive`**, started by the app (breakaway from its job, no window). It connects to the daemon and exits when the daemon exits; the daemon accepts one keepalive. | Distro lives exactly as long as there is something to keep. After the daemon idle-exits, the distro stops ~15 s later and the VM ~60 s later (`instanceIdleTimeout` 15000, `vmIdleTimeout` 60000, learn.microsoft.com/windows/wsl/wsl-config). | **Choose** |
| K2. Herdr: `tail -f /dev/null` via PowerShell, kept forever | Distro never idles while Windows runs: RAM held on a potato | No |
| K3. Tell the user to set `instanceIdleTimeout=-1` | Global `.wslconfig`; we don't edit user config | Document only |
| K4. Daemon starts `wsl.exe` on itself via interop | Breaks when interop/binfmt is lost (microsoft/WSL#13885, Orca repairs it) or `WSL_INTEROP` is stripped | No |
| K5. Windows daemon owns WSL keepalives | Forces a Windows daemon for WSL-only users | No |

systemd inside WSL doesn't help: "WSL2 automatically shuts down the Linux distribution approximately 15 seconds after the last active wsl.exe session terminates, even if systemd services are running" (agents.stackoverflow.com TIL; microsoft/WSL#8854, #13416).

### 6. Detaching on Linux and WSL

| Option | Survives app exit | Survives logout | Escapes app cgroup / oomd | Verdict |
|---|---|---|---|---|
| **`systemd-run --user --collect --unit zookeepr-core-<hash8> -p KillMode=process -p OOMPolicy=continue`** when `/run/user/$UID/systemd/private` exists | ✓ | Only with linger; we don't force it. A logout is a graceful stop, then resume at next start. | ✓ | **Choose** (Herdr's approach minus env files, shutdown guard and auto-linger) |
| `setsid` + stdio to `/dev/null`/log (fallback; WSL without systemd) | ✓ | Depends on `KillUserProcesses` | ✗ (stays in the launching app's scope) | Fallback |
| Installed `systemd --user` unit / socket activation | ✓ | With linger | ✓ | Later (autostart option) |

The login environment is not captured: shells are login shells, and agents run via `$SHELL -lc 'exec "$@"'` (`agents.md:13`, `architecture.md` §3). That removes Herdr's whole env-capture/handoff machinery.

### 7. Upgrades

| Option | Live terminals on update | Cost | Verdict |
|---|---|---|---|
| **Old daemon keeps running from its versioned dir. Same `proto` → app uses it and auto-restarts it when no terminals are live; different `proto` → "Restart core" banner. A restart is planned: state saved, then terminals resume.** | Survive until the user (or idleness) restarts the core. Agents resume; plain processes (dev servers) end. | Small | **Choose** |
| Always restart the daemon on app update | Lost on every update | Smallest | No (surprising) |
| Holders + adoption (Herdr) / live handover (Orca) | Survive | Large | Later, if needed |

### 8. Workspace model ownership

| Option | CLI without GUI | Consistency | Verdict |
|---|---|---|---|
| **Daemon per env owns typed model (projects, worktrees, terminals/tabs)** | ✓ (`zookeepr worktree create`, `zookeepr spawn` work with the window closed) | Single writer per env; app is a projection | **Choose** |
| App owns model (old plan) | ✗ | App + daemon must agree on terminal ids | No |
| Opaque doc in daemon with CAS (herdr-app `doc.get/doc.set`) | ✗ (CLI can't interpret it) | Conflicts handled by app | No |

---

## Recommended design

### Process diagram

```mermaid
flowchart LR
  subgraph WIN["Windows host"]
    APP["zookeepr-app.exe<br/>GUI · libghostty mirror per attached tab<br/>ui.json"]
    WD["zookeepr.exe core serve<br/>(versioned copy, detached)<br/>PTYs via bundled ConPTY · VT · model<br/>kill-on-close Job Object"]
    WCLI["zookeepr.exe (CLI)<br/>agents in Windows tabs"]
    BR1["wsl.exe -d Ubuntu --exec zookeepr core connect<br/>(child of app, stdio pipes)"]
    KA1["wsl.exe -d Ubuntu --exec zookeepr core keepalive<br/>(detached, hidden, breakaway)"]
  end
  subgraph WSL["WSL distro 'Ubuntu'"]
    LD["zookeepr core serve<br/>(static musl, systemd-run --user or setsid)<br/>Linux PTYs · VT · model"]
    LCLI["zookeepr (CLI)<br/>agents in WSL tabs"]
  end
  APP -- "AF_UNIX %LOCALAPPDATA%\zookeepr\run\core.sock" --> WD
  WCLI -- same socket --> WD
  APP -- "stdio frames" --> BR1
  BR1 -- "unix socket" --> LD
  KA1 -. "holds distro alive while daemon lives" .-> LD
  LCLI -- "$ZOOKEEPR_SOCKET" --> LD
  WD --> WSH["pwsh / cmd / agents"]
  LD --> LSH["bash/zsh/fish · claude · codex · pi · omp"]
```

On native Linux there is only the app → `$runtime/zookeepr/core.sock` → daemon. There is no bridge and no keepalive.

### Binaries, install and on-disk layout

| Artifact | What | Linux | Windows |
|---|---|---|---|
| `zookeepr` | CLI verbs (AgentsControl owns the set) + `core serve` / `core connect` / `core keepalive` / `core stop` / `core restart` / `core status`. Links libghostty-vt + `zookeepr-core`. | Static `x86_64-unknown-linux-musl` (same file deployed into WSL) | `zookeepr.exe`, console subsystem, `+crt-static` |
| `zookeepr-app` | GUI, client of all env daemons | glibc build | `zookeepr-app.exe`, windows subsystem |
| Versioned core dir | Daemon runs **only** from here; terminals' `PATH` gets this dir first | `$XDG_DATA_HOME/zookeepr/core/<ver>-<hash8>/zookeepr` | `%LOCALAPPDATA%\zookeepr\core\<ver>-<hash8>\{zookeepr.exe, conpty.dll, OpenConsole.exe[, ghostty-vt.dll]}` |
| WSL deploy | App pipes `linux/zookeepr` bytes through `wsl.exe … sh -c 'mkdir -p … && cat > tmp && chmod 755 tmp && mv tmp final'` (as in `architecture.md` §3 step 2) | `~/.local/share/zookeepr/core/<ver>-<hash8>/zookeepr`, plus a symlink `~/.local/share/zookeepr/bin/zookeepr` to the current one for shells outside zookeepr | – |

- The launcher (in the shared client crate) makes sure the versioned copy exists: it copies from the install dir, tmp + rename, idempotent. Then it spawns from there.
- Old versioned dirs are deleted when unlocked/unused, keeping the newest two.
- This solves Windows exe/DLL locks during app updates and Linux `ETXTBSY` during tarball overwrites.

Runtime and state paths (one tree per env; `ZOOKEEPR_HOME` relocates all of it for tests/dev):

| Item | Linux / WSL | Windows |
|---|---|---|
| socket | `$ZOOKEEPR_SOCKET`, else `/run/user/$UID/zookeepr/core.sock` if that dir is ours, else `$XDG_STATE_HOME/zookeepr/run/core.sock` (dir 0700, owner-checked; `sun_path` ≤ 108 bytes) | `%LOCALAPPDATA%\zookeepr\run\core.sock` |
| locks | `$XDG_STATE_HOME/zookeepr/{core.lock,spawn.lock}` | `%LOCALAPPDATA%\zookeepr\state\{core.lock,spawn.lock}` |
| state | `workspace.json` (+`.bak`), `core.json`, `screens/` (optional), `core.log` (5 MiB single rotation) | same names under `state\` |
| app view | `$XDG_STATE_HOME/zookeepr/ui.json`, `envs/<env-id>.json` (cached last snapshot) | `%LOCALAPPDATA%\zookeepr\ui.json`, `envs\` |

- Under WSLg, `XDG_RUNTIME_DIR` points at `/mnt/wslg/runtime-dir`. The daemon ignores it there: it may be shared with the WSLg system distro [INFERENCE; verify in M0].
- Never put sockets on drvfs (`/mnt/c`).

### State ownership

| State | Owner | Persisted | Notes |
|---|---|---|---|
| PTY handles, child processes, Job Object | daemon | – | die with the daemon |
| Authoritative VT screen + scrollback per terminal | daemon | `screens/<id>.snap` only on a planned stop (optional, M5) | libghostty snapshot; same build only |
| Title, cwd (OSC 7 / `/proc` fallback on demand), OSC 133 marks, OSC 7501 status, bell/notify | daemon | `last_cwd` persisted | sent as events; no polling |
| Terminal record: id, worktree, order, kind (`shell`/`agent`/`command`), argv, start cwd, last cwd, harness + session id, size, state, exit | daemon | `workspace.json` | drives resume |
| Projects, worktrees (sibling `<repo>.worktrees/<name>`), tab order per worktree | daemon (per env) | `workspace.json` | ProjectsWorktrees owns semantics; git runs in the daemon |
| "Seen" marker per terminal (done → idle after viewed) | daemon | `workspace.json` | so the CLI and app agree after restarts |
| Display facts (fg/bg/cursor colour, cell px) | app → daemon | `core.json` (last facts, used while no app is attached) | for query answers |
| Daemon settings (shell override, scrollback, resume policy) | app pushes on connect; CLI can set | `core.json` | the daemon can't read the Windows-side config from WSL |
| Environment list, order, enabled distros | app | `config.toml` / `ui.json` | spans envs |
| Selection (env/project/worktree/tab), sidebar collapse, window geometry | app | `ui.json` | private view (Herdr `mirror.rs` "View") |
| Attached VT mirrors, render state, fonts | app | – | visible tab + LRU of 2 |
| Usage numbers | proposal: daemon per env reads that env's files; app aggregates and shows | cache per Usage chunk | see Interfaces |

### Protocol

**Framing** (all transports: socket, bridge stdio, CLI): `[stream u32 LE][kind u8][len u32 LE][payload]`, payload ≤ 16 MiB, DATA chunks ≤ 64 KiB.

| kind | name | direction | payload |
|---|---|---|---|
| 0 | MSG | both, stream 0 only | one JSON message |
| 1 | DATA | both, stream ≠ 0 | daemon→app: paint, then live PTY bytes. app→daemon: input bytes |
| 2 | CREDIT | app→daemon | u32 bytes consumed |
| 3 | CLOSE | both | app: detach (empty). daemon: `{"reason":"exited","code":0}` / `lost` / `killed` |
| 4 | RESIZE | app→daemon | u16 cols, u16 rows (PTY + VT resize; agents redraw on SIGWINCH) |
| 5 | FOCUS | app→daemon | u8 (daemon emits `CSI I/O` if mode 1004 is set) |

**Handshake** (first MSG each way):
```json
→ {"hello":{"proto":1,"client":"app|cli|bridge|keepalive","build":"0.3.0+1a2b3c4d"}}
← {"welcome":{"proto":1,"build":"0.3.0+1a2b3c4d","pid":4242,"started_ms":…,
   "env":{"kind":"linux|windows|wsl","distro":"Ubuntu","home":"/home/u","shell":"/bin/zsh","uid":1000},
   "features":[],"ghostty":"1.1.0","safe_mode":false,"live_terminals":5}}
← {"refused":{"kind":"proto_mismatch","have":2,"want":1,"live_terminals":5}}
```
- Rule: equal `proto` means compatible. Additive changes use optional fields (`#[serde(default)]`, unknown fields ignored) and `features`. Breaking changes bump `proto`.
- A `build` difference is informational: "core update pending".
- The CLI inside a terminal is the daemon's own versioned binary, so it always matches.

**Requests** (stream 0): `{"id":7,"m":"terminal.spawn","p":{…}}` → `{"id":7,"ok":{…}}` | `{"id":7,"err":{"kind":"not_found","msg":"…","hint":"…"}}`. Error kinds are stable strings (Herdr `rpc.rs` pattern).

| Method | Params → result | Used by |
|---|---|---|
| `core.info` | → welcome + counts, paths, start reason | app, CLI |
| `core.stop` | `{resume:false}` → ok. Ends all terminals, marks them stopped | CLI, app "Quit and stop terminals" |
| `core.restart` | → ok. Planned stop with `resume:true`; the client respawns the new build | app upgrade flow, CLI |
| `core.settings` | `{shell?, scrollback?, resume:{policy:"auto|ask|off", max_parallel_agents}}` → ok | app on connect |
| `core.resume_all` | → ok (leaves safe mode) | app banner |
| `display.set` | `{fg,bg,cursor,cell:[w,h]}` → ok | app on connect / theme change |
| `events.subscribe` | → `{seq, projects, worktrees, terminals, core}`; events follow on stream 0 | app |
| `project.add/remove/update` | path, name, order | app, CLI |
| `worktree.create/remove/refresh`, `git.status` | (ProjectsWorktrees defines args) | app, CLI |
| `terminal.spawn` | `{worktree?|cwd, kind, argv?, harness?, prompt?, title?, cols?, rows?}` → record | app, CLI |
| `terminal.attach` | `{id, cols, rows}` → `{stream, cols, rows}`; then paint + live DATA on `stream` | app |
| `terminal.kill` | `{id, signal?}` → ok (program ends; record → exited) | app, CLI |
| `terminal.close` | `{id}` → ok (kill + remove tab) | app, CLI |
| `terminal.resume` | `{id}` → record (respawn with resume argv; `conflict` if running) | app, CLI |
| `terminal.update` | `{id, title?, order?, seen?}` → record | app, CLI |
| `terminal.send` | `{id, text, enter?}` → ok (bracketed paste if mode 2004) | CLI |
| `terminal.read` | `{id, lines?}` → `{text, alt_screen, cursor:[x,y]}` from the daemon VT | CLI |
| `terminal.wait` | `{id, for:"idle|done|blocked|exit|any", timeout_ms}` → status | CLI |
| `exec` | `{argv, cwd?, stdin?, timeout_ms}` → `{code, stdout, stderr}` (capped) | app (e.g. `wslpath`) |
| `usage.get` / `usage.refresh` | (Usage chunk) | app manual reload |

**Events** (stream 0, no `id`, monotonically increasing `seq`):

| `ev` | Data | Notes |
|---|---|---|
| `upsert` | `{kind:"project|worktree|terminal", value}` | full record; terminal title/cwd/state changes coalesced to ≤4 Hz each |
| `remove` | `{kind, id}` | |
| `status` | `{terminal, status}` | OSC 7501 record (`status.rs` semantics) |
| `activity` | `{terminal}` | unseen output, ≤1 Hz per terminal |
| `bell` / `notify` | `{terminal, title?, body?}` | BEL, OSC 9 / 777 |
| `core` | `{safe_mode, update_pending, resuming:[ids]}` | banners |

**Backpressure:**
- PTY reader → daemon VT always (never blocked by clients).
- Per-attach credit window: 1 MiB (`terminal-core.md` TL;DR 9). A viewer more than 4 MiB behind has its backlog dropped; when credit returns it gets a fresh paint (Herdr `wire.rs:27-30`).
- Stream 0: if a client's outbound queue exceeds 8 MiB the daemon closes the connection, and the app reconnects and resubscribes (snapshot). That is simpler than Herdr's `missed` resync.
- Input: a writer thread per PTY with an 8 MiB queue. On overflow the input is dropped with an error event, so a stalled program (XOFF, SIGSTOP) never wedges the daemon (Orca `README.md:24`).

**Attach paint:** ported from Herdr `paint_with_reflow` (`ghostty-vt/src/lib.rs:742-833`, Apache-2.0).
- The daemon resizes VT and PTY to the attach size first, then paints: soft reset, history, primary/alt screen, modes, cursor, title, `CSI ?9001h/l` on Windows.
- The app creates a fresh libghostty terminal, feeds the paint, then the live bytes.
- Detach is a CLOSE frame; the app frees its mirror.

**Security:**
- Same OS user only. Unix: socket dir 0700 with owner check, plus `SO_PEERCRED` uid == ours.
- Windows: the socket file inherits the user-only ACL of `%LOCALAPPDATA%`.
- The daemon **refuses to run elevated** unless `ZOOKEEPR_ALLOW_ELEVATED=1`. Otherwise a non-elevated CLI could drive admin shells; Herdr instead adds an integrity label (`windows.rs:256-266`).
- Never TCP. Document it like `herdr-core/docs/security.md`: anyone who can reach the socket can run commands as you, and state files contain terminal output.

### Start, connect, stop

1. **Client connect** (app, CLI, bridge): connect to the socket.
   - On ENOENT/ECONNREFUSED: take `spawn.lock` (blocking, 15 s), re-try connect, ensure the versioned copy, spawn `core serve` detached, then wait ≤15 s (WSL first boot: the app's 45 s hello timeout covers VM start) for the socket (Herdr `client.rs:85-139`).
   - Autostart is skipped for `core status/stop`.
2. **Daemon start:** `File::try_lock(core.lock)`. On failure, exit 0 (someone else serves). As lock holder it may remove a stale socket file and bind (Orca's rule: only the owner touches the endpoint), then write `core.json` and load `workspace.json`.
3. **Classify the start** from `core.json`: `clean`, `reboot` (boot id changed: Linux `/proc/sys/kernel/random/boot_id`, Windows boot time from `GetTickCount64`), `crash` (unclean, same boot), or `crash_loop` (≥3 unclean starts in 5 min, same boot).
4. **Resume** (below), then serve.
5. **Stop:**
   - `core.stop` → terminals stopped (no auto-resume), `clean=true`.
   - `core.restart`, SIGTERM (logout, systemd stop) or a clean app-driven upgrade → terminals marked lost-resumable, optional screen save, `clean=true`.
   - Either way: SIGHUP/close every PTY (Windows: close the job), flush state, exit. The socket file is left behind; the next lock holder replaces it.
6. **Idle exit:** zero live terminals, and zero app/CLI clients (keepalive excluded), for 60 s → clean exit.
7. **Crash:** no handler. State is at most ~500 ms stale (debounced writes). The app sees EOF, reconnects with backoff (0, 1, 2, 5, 10, 30 s; 5 attempts per 60 s like Orca's throttle), and reconnecting autostarts the daemon, which classifies the start as `crash`.
8. **Windows logoff/shutdown:** a detached daemon gets no console event and is terminated. The next start sees an unclean start in a new boot (or the same boot after logoff) and resumes. One unclean start never triggers safe mode.
9. **`wsl --shutdown` / WSL update:** the VM is killed. The next connect sees `reboot` (new boot id) and resumes.

### Daemon lifecycle state machine

```mermaid
stateDiagram-v2
  [*] --> Spawning: client finds no socket (spawn.lock held)
  Spawning --> Starting: process runs
  Starting --> [*]: core.lock busy (another daemon serves)
  Starting --> Recovering: lock held · socket bound · state loaded
  Recovering --> Resuming: start = clean/reboot/crash and policy = auto
  Recovering --> SafeMode: start = crash_loop
  Recovering --> Serving: policy = ask/off (terminals → stopped)
  Resuming --> Serving: shells spawned · agents queued (staggered)
  SafeMode --> Serving: core.resume_all / per-terminal Resume
  Serving --> Idle: 0 live terminals and 0 clients
  Idle --> Serving: client connects / spawn
  Idle --> Exited: 60 s elapsed (clean)
  Serving --> Stopping: core.stop · core.restart · SIGTERM
  Stopping --> Exited: state flushed · PTYs hung up · clean=true
  Serving --> Crashed: panic · kill · VM shutdown · logoff
  Crashed --> [*]: next client autostarts → Recovering (crash/reboot)
  Exited --> [*]
```

### Terminal lifecycle and auto-resume

```mermaid
stateDiagram-v2
  [*] --> Pending: spawn / resume scheduled
  Pending --> Running: process started
  Pending --> Backoff: spawn failed / exited < 10 s after resume
  Backoff --> Pending: delay 1.5→3→6→12→30→60 s
  Backoff --> Stopped: 5 rapid failures
  Running --> Exited: program exited / killed (final; agents offer Resume)
  Running --> Lost: daemon stop(resume) · crash · reboot
  Lost --> Pending: next daemon start, policy auto, not safe mode
  Lost --> Stopped: safe mode / policy off / worktree missing
  Stopped --> Pending: user Resume
  Exited --> Pending: user Resume
  Exited --> [*]: tab closed
```

Resume rules (executed by the daemon, so they work with no GUI):

| Kind | Respawned as | cwd |
|---|---|---|
| `shell` | login shell with shell integration (TerminalCore) | `last_cwd` → start cwd → home |
| `agent` | `HarnessSpec.resume(session_id)` via the login-shell wrapper (`agents.md:13-14,197-199`) | worktree path (Codex resume is cwd-scoped) |
| `command` | fresh login shell, with a dim line "previous command `…` ended; not re-run" (Herdr rule, README:63) | `last_cwd` |

- Order: all shells first, then agents most-recently-active first, at most `max_parallel_agents` (default 2) starting at once. The next one starts after the previous emits output or after 3 s. This avoids a Node-agent stampede on weak PCs.
- If the worktree directory is gone, the terminal goes to `Stopped{reason:"worktree_missing"}` and is not resumed.
- Duplicate-session guard: a terminal is resumed only from `Lost`. A daemon never starts a second process for a terminal it believes is running.

### Threading (no tokio)
- One accept thread. Two threads per client (reader, writer with bounded queue).
- Two per PTY (reader that parses into that terminal's VT under a short mutex; writer).
- A 2-thread worker pool for git/exec. One persistence writer (debounced 300–500 ms, tmp + fsync + rename + `.bak`, per `architecture.md` §6).
- One timer thread that sleeps until the next deadline (backoff, idle exit, coalesced events).
- Thread stacks are 128 KiB. Idle means every thread is blocked: **zero wakeups**.

---

## Herdr-core features to cut

| Herdr-core feature (location) | Why cut / what replaces it |
|---|---|
| Machines, SSH, remote routing, iroh networking, invites, login, relay chains (`machines.rs`, `remote/*`, `network/*`, `cli/machine.rs`, `cli/network.rs`; deps iroh/hyper/rustls/aws-lc) | No remoting (product rule). Biggest dependency cut. |
| `via` sandbox launchers (`docs/via/vercel-sandbox.py`) | Remote/sandbox, out of scope |
| Templates (`templates.rs`, `docs/templates.md`) | Harness table in AgentsControl replaces roles |
| Parent/child terminals, notes, draft wait, `--outlive-parent` (`notes.rs`, `input.rs` gate) | No agent-to-agent orchestration in core v1; agents use `send`/`wait` |
| `hc attach` TUI client and multi-viewer size control, observers, `AUTOMATIC_INPUT`, FACTS negotiation (`attach.rs`, `viewers.rs` size control) | One GUI viewer; the app always leads; no `zookeepr attach` in v1 |
| Kitty graphics relay (`relay/graphics.rs`) | Graphics off by default (`terminal-core.md` TL;DR 9) |
| Query stripping for arbitrary viewers (`relay.rs`) | The app's mirror never answers; keep only the 9001 tracking |
| Stitch (scroll a full-screen app to read history, `stitch.rs`) | `terminal.read` returns screen + daemon scrollback only |
| File put/edit/read over the API (`put.rs`, `files.rs`, `api/put.rs`, `cli/file.rs`) | Agents use their own file tools |
| Labels and documents (`doc.get/set`, labels) | Typed model fields |
| OSC 7577 authenticated resume (`resume.rs`, `resume/*`) | We launch agents and know their resume argv |
| Holder processes, tails, adoption, DRAIN (`holder.rs`, `holder/*`, `runtime/holders.rs`, `holder_proto.rs`) | v1: PTYs die with the daemon, then auto-resume; seam kept |
| Cleanup tokens / sweeps of detached descendants (`sweep.rs`) | Job Object on Windows, SIGHUP on Unix |
| Login-env capture, restart env handoff, systemd env files, shutdown guard, auto linger (`restart.rs`, `platform/unix_login.rs`, `systemd.rs` extras) | Login shells + `$SHELL -lc` wrapper; plain `systemd-run --user` |
| Foreground polling at 2 Hz (`foreground.rs`) | On demand only (`/proc/<pgid>`) |
| Sessions (`HC_SESSION`) | `ZOOKEEPR_HOME` only |
| Plain JSON-RPC line mode, OpenRPC generation and released-schema compatibility tests (`rpc.rs` table, `schema/*`) | Framed mode only; one `proto` integer; the CLI is the only external client |
| Self-update, release manifests, package-manager detection (`releases.rs`, `cli/update.rs`, `client.rs:24-40`) | The app installer updates; versioned core dirs |
| macOS launchd/bundle/session code (`platform/macos_*`) | No macOS target |
| tokio runtime | Threads + std channels |
| Keep (`--keep` flag) as opt-in | Every zookeepr terminal is resumable by default; `exited` stays final |

Kept (ported or re-derived, Apache-2.0): the framing (`wire.rs`), the lock/autostart dance (`client.rs`, `server.rs`), PTY platform code (`platform/unix.rs`, `windows_pty.rs`, `windows_env.rs`), `paint_with_reflow` and the safe ghostty wrapper ideas (`ghostty-vt/src/lib.rs`), the 7501 status store (`status.rs`), the restart backoff (`kept.rs`), the registry writer (`runtime/persistence.rs`), and Windows detached spawn (`windows.rs:778-860`).

---

## Interfaces to other chunks

- **Architecture/Build**
  - Process model is now app + one daemon per env. This replaces "single GUI owns PTYs" and `zk guest` / `zk host --stdio`.
  - Binaries: `zookeepr` (CLI + core, links ghostty) and `zookeepr-app`.
  - Suggested crates:
    - `ghostty-vt-sys`;
    - `zookeepr-term` (safe VT wrapper incl. paint; used by daemon and app);
    - `zookeepr-proto` (frames, message types, client + autostart launcher; no ghostty; used by app and CLI);
    - `zookeepr-core` (daemon: PTY, registry, model, git, resume, server);
    - `zookeepr-cli` (bin `zookeepr`);
    - `zookeepr-app`.
  - The old "CLI must not link ghostty" CI check becomes "`zookeepr-proto` must not". Env vars: `ZOOKEEPR_HOME`, `ZOOKEEPR_SOCKET`, `ZOOKEEPR_TERMINAL_ID`, `ZOOKEEPR_ENV`, `ZOOKEEPR_BIN_DIR`, `ZOOKEEPR_LOG`.
  - Packaging: the Windows zip carries `linux/zookeepr` (musl) for WSL deploy, as before.
  - libghostty on Windows: static via Zig for `x86_64-windows-msvc` is proven by herdr-core (`crates/ghostty-vt/build.rs`, `release.yml` windows-2022 job). That avoids a DLL beside a PATH CLI. The DLL also works if TerminalCore keeps it, because the versioned dir copies it with the exe.
- **TerminalCore**
  - PTY spawning, ConPTY bundling, shell-integration injection and the terminal env move **into the daemon**.
  - The app's libghostty instance is a mirror: it registers no `WRITE_PTY` callback, and it encodes keys and mouse from mirrored modes (including win32-input-mode after the paint's `CSI ?9001h`).
  - Needed from TerminalCore: `paint(history)`, display facts → `set_display`, and continuation tracking off (no binary snapshots in v1).
- **UiStack**
  - Each env is a connection with states `disconnected | starting | ready | mismatch | safe_mode`.
  - The app attaches only the visible tab, plus an LRU of 2 detached-but-cached mirrors.
  - The tab strip and sidebar come from daemon events.
  - Banners: "core update pending", "restart core (N terminals)", "crashed repeatedly — Resume all".
  - Agent tabs show Resume on `exited`/`stopped`.
  - **Lazy env connect:** at app start, connect only to envs whose cached snapshot (`envs/<id>.json`) shows resumable terminals, plus the selected env. Others show cached projects until clicked, so idle WSL VMs aren't booted.
- **ProjectsWorktrees**
  - The model and git operations run in the env's daemon (`worktree.create` makes sibling `<repo>.worktrees/<name>`). Events are `upsert`/`remove`.
  - That chunk defines the args and validation; this doc defines transport and ownership.
- **AgentsControl**
  - The CLI connects to `$ZOOKEEPR_SOCKET` of its own env, so there is no relay through the app. Commands work with the window closed.
  - `HarnessSpec` (new/resume argv, session ids) lives in `zookeepr-core` because the daemon executes auto-resume.
  - Status = daemon-parsed OSC 7501. "Seen" lives in the daemon.
  - `agents.md`'s "restart restores agents as stopped" is replaced by auto-resume (user decision 2).
- **UsageTracking**
  - Proposal: usage sources that read local files/credentials run in the daemon of the env where the harness lives (e.g. `~/.codex`, `~/.claude` inside WSL), exposed as `usage.get` / `usage.refresh` (manual reload).
  - The app merges and shows. Network fetches, if any, stay opt-in per that chunk.
  - The Usage chunk decides "like Orca" sources; this doc only offers the transport.

---

## Risks & unknowns

1. **A daemon crash kills every terminal** (no holder). Auto-resume covers agents and shells, but running builds and dev servers are lost. Mitigations: panic isolation per thread (`panic=unwind`; a reader panic ends only its terminal), a fuzz/soak test of the PTY → VT path, and the holder seam if needed.
2. **Upgrades end non-agent processes** once the user restarts the core. Never forced; the core auto-restarts only when it has zero live terminals.
3. **Detached `wsl.exe` keepalive** needs a spike: `DETACHED_PROCESS` versus `CREATE_NO_WINDOW` for a console app, breakaway from the app's job, behaviour when launched from Windows Terminal or VS Code (kill-on-close jobs without breakaway, see `windows.rs:834-845`), and WSL auto-updates killing the VM [INFERENCE].
4. **Kill-on-close jobs from launchers** (VS Code, some terminals): if breakaway is denied, the Windows daemon dies with the launcher, as in Herdr. Detect it and warn ("terminals won't survive closing <launcher>").
5. **libghostty-vt static musl inside the daemon**: proven by herdr-core with Zig 0.16. We pin Zig 0.17 + libghostty 1.1.0 (`terminal-core.md`), and that combination is unverified for the musl/static and msvc-static targets → M0 spike. musl's malloc may slow parsing and fragment memory [INFERENCE]; measure, and consider a custom allocator passed through the C API.
6. **Double memory/CPU for attached terminals.** Bounded by visible + LRU 2. Measure an agent at 10k-line scrollback in M0.
7. **Resume storms on weak PCs** (several Node-based agents at once, each likely hundreds of MB [INFERENCE]). Mitigated by staggering and `max_parallel_agents`.
8. **Session-id resume may fail** (session pruned, Codex `--last` ambiguity per `_factcheck-agents.md:23`). The terminal then exits quickly and goes through backoff to `Stopped` with a visible reason; no infinite loop.
9. **AF_UNIX on Windows** under AV/EDR or unusual profiles (redirected `%LOCALAPPDATA%`, path > 108 bytes). Fallback: named pipe with overlapped I/O.
10. **Same-user trust:** any process of the user can drive the daemon and therefore run commands. Elevated-daemon refusal is a policy question (see open questions).
11. **WSLg `XDG_RUNTIME_DIR` sharing** and WSL without systemd (`/run/user` absent) → socket in the state dir. Must stay under 108 bytes; very long home paths fail loudly.
12. **Clock/boot detection on Windows** (fast startup/hibernate keeps the boot time). A misclassified start only changes crash-loop counting, not whether terminals resume.
13. **Logout on Linux without linger** stops the user manager and our service. That is a graceful stop, so terminals resume at the next start. Users who expect survival across logout must enable linger (documented, not automated).
14. **Old daemon and new app interplay during the update window:** the protocol must stay additive within a `proto`. A CI test runs the previous release's daemon against the new client [process risk].

## Open questions (with defaults)

1. **Autostart at login** so agents resume after reboot without opening zookeepr? Default: **no**. The daemon starts on the first app or CLI use, and resume happens then.
2. **Resume concurrency** on weak PCs? Default: shells immediately, agents **2 at a time**, no hard cap on the total.
3. **Non-agent commands** on resume: re-run or fresh shell? Default: **fresh shell** in the last cwd (never re-run).
4. **Quit behaviour:** Default: Quit leaves terminals running. The menu also has "Quit and stop all terminals".
5. **Show the previous screen above a resumed shell?** Default: only after a **planned restart** (upgrade); not after a crash or reboot.
6. **Idle exit timeout:** Default: **60 s** with no live terminals and no clients.
7. **Boot WSL at app start?** Default: only envs with resumable terminals, plus the selected env (lazy connect).
8. **Elevated Windows daemon:** Default: **refuse** with an explanation; `ZOOKEEPR_ALLOW_ELEVATED=1` overrides.
9. **WSL deploy path:** the glossary says `~/.cache/zookeepr/<version>/zk`. Default: `~/.local/share/zookeepr/core/<ver>-<hash8>/zookeepr`, because cache cleaners shouldn't delete a binary that is serving.
10. **Auto-restart an outdated core when it has 0 live terminals?** Default: **yes**, silently. With live terminals, always ask.
11. **Default size for terminals spawned via CLI while the app is closed?** Default: the last grid the app reported for that env, else 120×32.
12. **Linger:** should zookeepr offer to enable `loginctl enable-linger` so terminals survive logout on Linux? Default: **no**, only a documented tip.

## Work items

- [ ] Spike: detached daemon survives app exit on Windows (launched from Explorer, Windows Terminal, VS Code; breakaway allowed/denied) and Linux (`systemd-run --user`, `setsid`, GNOME app scope) (M0, S)
- [ ] Spike: WSL keepalive. Hidden detached `wsl.exe … core keepalive` keeps the distro alive; measure distro/VM stop after it exits, with and without systemd; check `XDG_RUNTIME_DIR` under WSLg (M0, S)
- [ ] Spike: libghostty-vt 1.1.0 + Zig 0.17 static for `x86_64-unknown-linux-musl` and `x86_64-pc-windows-msvc` in one `zookeepr` binary; record size, parse throughput, musl malloc impact (M0, M)
- [ ] Spike: AF_UNIX on Windows via `uds_windows`: concurrent reader/writer threads, ACL of `%LOCALAPPDATA%\zookeepr\run`, path limits (M0, S)
- [ ] Measure: VT paint size and time for 10k-line history and an alt-screen agent over the `wsl.exe` pipe; app memory with visible + LRU 2 mirrors (M0, S)
- [ ] `zookeepr-proto`: frame codec, message types, hello/welcome, client with `spawn.lock` autostart and versioned-copy launcher (M1, M)
- [ ] Daemon skeleton: `core.lock`, socket bind (owner-only), accept/client threads, stream 0 requests, events with seq, 8 MiB outbound cap (M1, M)
- [ ] PTY host inside the daemon: Unix openpty + SIGHUP, ConPTY (bundled) + kill-on-close Job Object + registry env refresh; per-PTY reader/writer threads (M1, L)
- [ ] Daemon VT per terminal: replies to PTY, display facts, focus, OSC 7/133/7501/title/bell/notify extraction → events (M1, M)
- [ ] Attach streams: resize-then-paint (port `paint_with_reflow` + 9001 tracking), 1 MiB credit, drop + repaint past 4 MiB, CLOSE reasons (M1, M)
- [ ] App client: one connection per env, reconnect/backoff throttle, attach visible + LRU 2, mirror never answers (M1, M)
- [ ] `zookeepr core connect` bridge and WSL deploy (versioned dir, symlink), 45 s hello timeout, stderr JSON errors (M1, M)
- [ ] `zookeepr core keepalive` + app-side detached spawn with breakaway (M1, S)
- [ ] Persistence: `workspace.json` writer (debounced, atomic, `.bak`), `core.json` start classification (clean/reboot/crash/crash_loop) (M1, S)
- [ ] Idle exit + `core stop/restart/status` (M1, S)
- [ ] CLI transport basics: `ls`, `read`, `send`, `wait` over the daemon (verbs per AgentsControl) (M1, S)
- [ ] Workspace model in the daemon: projects/worktrees/terminal order, CRUD + `upsert/remove` events, sibling worktree paths (with ProjectsWorktrees) (M2, M)
- [ ] App `ui.json` + cached `envs/<id>.json` snapshots; lazy env connect (M2, S)
- [ ] Auto-resume engine: shells, agents (`HarnessSpec.resume`), commands → shell; staggering; per-terminal backoff; `worktree_missing` (M3, M)
- [ ] Safe mode + `core.resume_all` + UI banner (M3, S)
- [ ] Agent spawn/resume via CLI with the window closed; default size from last app grid (M3, S)
- [ ] Usage transport `usage.get/refresh` in the daemon, if the Usage chunk adopts it (M4, S)
- [ ] Upgrade flow: build/proto mismatch states, auto-restart when idle, versioned-dir GC (M5, M)
- [ ] Saved screens on planned restart (libghostty snapshot, same build only) shown above resumed shells (M5, S)
- [ ] Hardening: refuse elevated daemon on Windows, `SO_PEERCRED` check, kill-on-close launcher warning, `docs/security.md` trust note (M5, S)
- [ ] End-to-end tests with real PTYs in isolated `ZOOKEEPR_HOME`: survive app exit, crash → resume, crash loop → safe mode, idle exit, previous-release daemon versus new client (M5, M)
