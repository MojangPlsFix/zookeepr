> Non-authoritative research. Superseded by docs/DECISIONS.md wherever they conflict.

# Terminal core: libghostty-vt, PTYs, WSL

> **Research input, not authoritative.** This was written during planning on 2026-12-13. Where it disagrees with [`../DECISIONS.md`](../DECISIONS.md), the decision record wins. Superseded topics include: PTYs in the GUI process, the `zk`/`ZK_*` names, the `zk guest`/`zk-host` relay, passive-only usage, the right agent panel and `~/.cache` deploy paths. See [`../PLAN.md`](../PLAN.md) for the current design.

Scope: terminal emulation (VT parsing and screen state), PTYs on Linux and Windows (ConPTY), running shells and agents inside WSL distros from the Windows-native app, shell integration (cwd and command tracking), the process model, and performance budgets. Rendering pixels, fonts and layout belong to the UI chunk. This chunk only supplies frames and input encoding.

> Correction for the record: **Orca is not a Rust app.** It is Electron/TypeScript and uses xterm.js to emulate terminals (`orca/package.json:303-312`, `@xterm/xterm 6.1.0-beta`, `@xterm/headless`). Only some helpers are Rust: `native/orca-terminal-host` (a PTY host), `native/orca-sidecar` and `native/windows-*`. Its `src/main/ghostty/*` only imports Ghostty *config/themes* and never uses libghostty. Herdr is the Rust/libghostty reference. From Orca we take ideas only: the WSL lessons, the shell-integration scripts and the PTY-host wire format.

---

## TL;DR recommendation

1. **Emulator: libghostty-vt 1.1.0** (released 2026-12-10). Its C ABI has been stable since 1.0 (2026-11-06), and it needs **Zig 0.17.x** to build. We write our own thin `ghostty-vt-sys` crate and commit the bindgen output for each version bump, so the build needs no libclang. Linux links it **statically**: Zig builds it from the signed source and deps tarballs with `-Dcpu=baseline -Doptimize=ReleaseFast`. Windows links the **official prebuilt `ghostty-vt-1.1.0-x86_64-windows-gnu.zip`** through its import lib and ships `ghostty-vt.dll`. These are the ArchitectureBuild decisions, and I agree with them. A safe Rust wrapper of about 600 lines (`term::vt`) is the only code that touches FFI.
2. **libghostty-vt has no renderer.** We own rendering: it parses bytes and keeps screen state, and we draw. We use its **RenderState API** (row iterators plus per-row dirty bits and row IDs) to redraw only the rows that changed. Parsing runs on the PTY reader thread. The UI takes a frame at most once per vsync, only when something is dirty, and does **no work while idle**. There is no cursor-blink timer by default.
3. **PTYs: our own small `zk-pty` module, not `portable-pty`.** On Linux it uses `rustix` (openpt/grantpt/unlockpt, then setsid + TIOCSCTTY). On Windows it calls **ConPTY directly through `windows-sys`** with `dwFlags = 0`, a kill-on-close Job Object and a suspended start. This follows the shape of `herdr-core/.../platform/{unix,windows_pty}.rs` (Apache-2.0). `portable-pty 0.9.0` has not been released since 2025-02, hardcodes `INHERIT_CURSOR|WIN32_INPUT_MODE`, and pulls in `winapi`, `nix 0.28`, `serial2` and `lazy_static`.
4. **Bundle Microsoft's redistributable ConPTY** (`Microsoft.Windows.Console.ConPTY` NuGet, MIT, `conpty.dll` plus `OpenConsole.exe`), loaded by full path with a fallback to the inbox one in kernel32. Three reasons:
   - The inbox ConPTY swallows OSC 7501, OSC 10/11 and DA replies.
   - The bundled one is 8–44× faster.
   - With libghostty 1.1.0 it gets correct key delivery through **win32-input-mode** (mode 9001).
5. **WSL: one static musl multi-call binary `zk` per distro, started as `zk host --stdio` over `wsl.exe` stdio pipes.**
   - It owns **real Linux PTYs** inside the distro, so there is no ConPTY on that path. It also serves `exec` (git), foreground/cwd queries and the relay for the agent-control socket.
   - VT parsing stays in the GUI.
   - This is the pattern of Herdr (`hc connect` over `wsl.exe`, `herdr-app/src/hc.rs:1-25`) and of Orca's `orca-terminal-host` stdio bridge, shrunk to a thin host. The same binary is the `zk` CLI for agents (AgentsControl).
6. **WSL discovery and paths:**
   - List distros from the registry (`HKCU\Software\Microsoft\Windows\CurrentVersion\Lxss`). This never boots WSL and never triggers the installer. Fallback: `wsl.exe -l -q` with `WSL_UTF8=1` and UTF-16LE decoding.
   - Store WSL project paths **as Linux paths**. Derive `\\wsl.localhost\<distro>\…` by string conversion only when a Windows app must open a file.
   - Run **git inside the distro** via `zk host` exec. Never use Windows `git.exe` on UNC paths.
7. **Process model (proposal, Architecture decides):**
   - v1 keeps PTYs **in the GUI process**, plus one `zk host` child per WSL distro. Terminals die when the app quits, as in Alacritty, WezTerm and Windows Terminal.
   - We persist layout, cwd and the agent command, and offer resume (`claude --continue`, `codex resume --last`, `pi/omp --continue`) on restart.
   - The `PtyHost` trait (local versus stream-backed) leaves room for a survive-restart daemon later without a rewrite.
8. **Shell integration on by default:** inject **OSC 7 (cwd) and OSC 133 A/B/C/D (prompt and command, with exit code)** for bash, zsh, fish and pwsh, plus `PROMPT`-based OSC 9;9 for cmd. Use libghostty's `PWD_CHANGED` and `SEMANTIC_PROMPT` callbacks. Fallback cwd: `/proc/<fg-pgid>/cwd` on Linux and WSL, and the spawn cwd on Windows.
9. **Defaults for weak machines:**
   - Scrollback 10,000 lines with an 8 MiB cap per terminal.
   - Kitty graphics off (storage limit 0).
   - 64 KiB read buffer.
   - A 1 MiB credit window per terminal over the `zk host` pipe.
   - Reader and writer threads with 128 KiB stacks.
   - Hidden tabs keep parsing but **drop their RenderState**.
10. **Terminal env:**
    - Set: `TERM=xterm-256color`, `COLORTERM=truecolor`, `TERM_PROGRAM=zookeepr`, `TERM_PROGRAM_VERSION`, `ZK_TERMINAL_ID`, `ZK_SOCKET`, `ZK_CLI`, `ZK_BIN_DIR`, `ZK_ENV`. The last five were agreed with AgentsControl.
    - Strip inherited `TERM_PROGRAM*`, `TMUX`, `WT_SESSION`, `VTE_VERSION`, `KITTY_*`, `GHOSTTY_*`.

---

## How Herdr does it

### Architecture (much more than zookeepr needs)
Herdr has three tiers:

- **holder** (`herdr-core/crates/herdr-core/src/holder.rs:1-20`) owns every PTY and every child process. It keeps a "~1 MB tail per terminal so a core that crashed can rebuild screens".
- **core** (`hc`) parses with libghostty-vt and serves the CLI/RPC.
- **herdr-app** (GPUI) is a *client* that connects through `hc connect`. That is a framed stdio stream (9-byte header, channels DATA/CREDIT/CLOSE/RESIZE/FOCUS…, `herdr-app/src/hc.rs:1-25`, `WSL_HELLO_TIMEOUT = 45 s`).

The app keeps a **second libghostty terminal per pane** for rendering (`herdr-app/src/vt.rs`, 3.4k lines; `src/terminal.rs`, 6.7k lines). Every byte is parsed twice.

### libghostty binding
There are two independent hand-made bindings, both built from an **unpatched upstream ghostty git submodule**. `vendor/PATCHES.md` only patches gpui, quickjs and xim, never ghostty.

- `herdr-app/crates/ghostty-sys/build.rs`:
  - Runs `zig build -Demit-lib-vt -Demit-xcframework=false -Doptimize=ReleaseFast -Dtarget=<x86_64-linux-gnu|x86_64-windows-msvc|…>`.
  - Copies **only the static archive** into the link search dir so the linker can't pick the `.so`. On MSVC that archive is `ghostty-vt-static.lib`.
  - Runs **bindgen 0.72** over `include/ghostty/vt.h` at build time. libclang falls back to Zig's builtin headers.
  - Panics with "Zig 0.16 required" (submodule pin `291fd050`).
- `herdr-core/crates/ghostty-vt/build.rs`:
  - Same Zig build plus `-Dcpu=baseline`, because "hc is copied to other machines… whose CPUs may lack this one's features".
  - On Windows it sanitizes `PATH` for Zig, because junctions break Zig's helpers.
  - Reads the version from `build.zig.zon`.
  - Uses a **hand-written FFI of ~150 lines** instead of bindgen (`crates/ghostty-vt/src/lib.rs:9-268`). Submodule pin `1e5cdb86`.
- API the core uses (`herdr-core/crates/ghostty-vt/src/lib.rs`):
  - `ghostty_terminal_new/set/get/vt_write/resize`.
  - The formatter (plain/VT), snapshot encode/decode, and key/mouse encoders.
  - Callbacks `WRITE_PTY`, `XTVERSION`, `TITLE_CHANGED`, `SIZE`, `COLOR_SCHEME`, `DEVICE_ATTRIBUTES`, `PROGRAM_STATUS` (OSC 7501 agent status: idle/working/done/blocked/error).
  - Mode 2027 (grapheme clustering) is on by default (`lib.rs:395-397`).
- API the app uses for drawing (`herdr-app/src/vt.rs`):
  - `ghostty_render_state_new/update/get/clean` plus row and cell iterators.
  - It checks `GHOSTTY_RENDER_STATE_DATA_DIRTY` (FALSE/PARTIAL/FULL) and per-row `ROW_DATA_DIRTY`, and caches rows by `ROW_DATA_ID` as `Rc<Vec<Cell>>` so a row that only moved is not rebuilt (`vt.rs:1856-1950`).
  - It also uses the selection-gesture API, search, OSC 8 hyperlinks (`ghostty_grid_ref_hyperlink_uri`), kitty graphics and `scroll_viewport`.
  - Scrollback is 10,000 lines / 10 MB (`vt.rs:726-779`).
  - The synchronized-output hold (mode 2026) is capped at `MAX_HOLD = 1 s` (`vt.rs:721-725`).
  - Output is processed in 6 ms turns (`terminal.rs:24`).

### PTYs
Herdr writes its own PTY code and does not use portable-pty.

- **Unix** (`herdr-core/crates/herdr-core/src/platform/unix.rs:813-900`):
  - `libc::openpty`, then CLOEXEC on both fds and `O_NONBLOCK` on the master.
  - `pre_exec { setsid(); ioctl(0, TIOCSCTTY) }`, resize via `TIOCSWINSZ`.
  - Foreground = `tcgetpgrp(master)`. Signals go to the group with `killpg`, and also to the foreground group.
- **Windows** (`platform/windows_pty.rs`):
  - ConPTY is loaded dynamically: first the bundled `conpty\conpty.dll` next to the exe, otherwise `kernel32` (`:29-66`).
  - `CreatePseudoConsole(..., 0, ...)`, so flags are 0.
  - A Job Object with `KILL_ON_JOB_CLOSE | BREAKAWAY_OK`. The child is started `CREATE_SUSPENDED`, assigned to the job, then resumed.
  - `STARTF_USESTDHANDLES` with INVALID handles, so the child doesn't write to the host's own stdio.
  - `.cmd` and `.bat` files (npm agent shims) are wrapped in `cmd /d /s /c` (`:100-130`, `:240-330`).
  - Ctrl+C is sent as byte `0x03`. A harder kill uses `TerminateJobObject`.
- **Bundled ConPTY**: `herdr-core/scripts/fetch-conpty.ps1` pins `Microsoft.Windows.Console.ConPTY 1.24.260710001` by sha256. Its comment: "Windows' own ConPTY swallows the answers hc gives programs (7501, DA)".
- **Windows foreground**: "a pseudo console has no foreground process group". The heuristic is the newest live child of a known shell inside the job (`platform/windows_foreground.rs:1-60`).
- **win32-input-mode**: ConPTY asks for `CSI ?9001h`. Without it "Shift+Enter… never reaches the program" (`herdr-app/src/win32_keys.rs:1-5`). The core strips 9001 toward outer terminals (`herdr-core/.../attach.rs:85-105`).

### WSL (`herdr-app/src/wsl.rs`)
- **Model**: one global setting, `wsl = "<distro>"`. Then "This computer" *is* that distro, and `hc`, local terminals and mod commands run inside it through `wsl.exe` (`wsl.rs:1-5`; `core_bin.rs` `command()`). Herdr cannot show a Windows environment and a WSL environment at the same time. **zookeepr needs both, side by side.**
- `host_command()` sets `WSL_UTF8=1`, so wsl.exe's own messages come out as UTF-8 (`:350-355`). `decode_output()` still detects UTF-16LE, either by BOM or by a heuristic on the zero bytes in odd positions (`:548-567`).
- Environment probe: run `sh -c` in the distro and ask the login shell for `$HOME`, `$SHELL` and `$PATH`, then merge PATH with the usual dirs (`~/.local/bin`, linuxbrew, mise, nix, cargo) (`:138-169`, `:314-339`). Probe failures back off for 5 s.
- Commands are started with **`-e`/`--exec`**, which skips WSL's shell expansion of `$…`. The command line is `wsl.exe -d D --cd ~ -e env -- PATH=… [HC_SESSION=…] /bin/sh -c EXEC_IN_DIR sh <dir> <program>`, because **`--cd` can print a chdir error and still run the program in `/`** (`:404-449`).
- Path conversion:
  - `guest_path()` turns `\\wsl.localhost\D\…` and `\\wsl$\D\…` into `/…` by string only, and handles `\\?\UNC\` (`:569-602`).
  - Other conversions use `wsl.exe -d D -e wslpath -a -u|-w`, with a 512-entry cache (`:604-646`).
  - Host paths containing `..`, a trailing dot or trailing space, or a backslash are refused (`:648-673`).
- Timed runs write to temp files instead of pipes, with a 1 MiB cap and a 30 s timeout (`:171-297`).
- A "keep-awake" `wsl.exe … tail -f /dev/null` is started via PowerShell so the VM stays up for hc (`:357-400`).
- `src/wsl/find-core.sh` locates or installs `hc` inside the guest. It skips Windows `.exe` files that interop would otherwise run.

### cwd and process
- Linux: `/proc/<pid>/cwd` (`herdr-app/src/process_cwd.rs`). OSC 7 is the fallback "when the OS denies the lookup" (`herdr-core/crates/herdr-core/src/SKILL.md:16`).
- Herdr does **not** inject shell integration for local shells. The only `ZDOTDIR` use is for remote shells (`herdr-app/src/remote_shell.rs:71`).

### What zookeepr cuts from Herdr
- The holder/core/app split and double parsing.
- Snapshots and replay, remote machines, mods (QuickJS), and the vendored GPUI patch stack.
- The keep-awake process, and installing or finding a separately versioned core inside the guest. Our `zk` is embedded in the app and versioned with it.
- The single-distro global WSL mode.

We keep:
- The Zig build flags, `-Dcpu=baseline`, and loading ConPTY from beside the exe with flags 0 and a Job Object.
- The `-e`/`--cd` lessons, UTF-16 decoding, the string-only UNC↔guest conversion, and the RenderState row cache.

---

## How Orca does it

- **Emulation**: xterm.js in the renderer and `@xterm/headless` in a TS daemon (`src/main/daemon/emulation/headless-emulator.ts`). Not relevant for libghostty.
- **PTY host**: `native/orca-terminal-host` (Rust; README):
  - "Owns live OS PTY handles, child process I/O, and process-tree inspection, and nothing else… **No VT emulation and no screen snapshots.**"
  - Wire `pty-bridge-v1` is `[u32 BE len][u8 kind][payload]` with a 16 MiB cap. `CMD_JSON 0x01`, `CMD_WRITE 0x02 [u32 pty_id][bytes]`, `EVT_JSON 0x81`, `EVT_DATA 0x82`.
  - Two modes: a stdio bridge, and a detached server on a `0600` Unix socket or a SID-DACL named pipe with a bearer token. The detached server supports live handover across daemon upgrades.
  - Unix: `IUTF8` on, SIGHUP then SIGKILL after 300 ms. A 16 MiB bounded write queue on a writer thread, and `O_NONBLOCK` masters so "Ctrl-S/XOFF or SIGSTOPped children cannot wedge the host".
  - Windows: "direct ConPTY via `CreatePseudoConsole` with `dwFlags = 0` (avoids `PSEUDOCONSOLE_INHERIT_CURSOR` hangs and `conpty.dll` search-order hijacking)". Suspended start, kill-on-close job.
  - **Our `zk host` borrows this shape** (MIT, attribute).
- **WSL** (`src/main/wsl/**`, around 300 files; Orca runs a whole Bun `orcad` inside each distro, which is far too much). Useful lessons:
  - Distro list: `wsl.exe --list --quiet`, with the registry `HKCU\…\Lxss` as fallback and as the stable identity (the GUID survives a rename) (`discovery/distro-catalog.ts:120-240`, `discovery/wsl-distro-registry-id.ts:1-22`).
  - `docker-desktop*` entries are filtered out (`discovery/wsl-distro-list-output.ts`).
  - "`wsl --list --running` never boots a distro".
  - When WSL is absent, a synchronous `wsl.exe` "could open the installer". Check the registry or service first.
  - "Use `--exec` to preserve guest argv. WSL's `--` expands `$name` even without a shell" (`src/shared/shell/wsl/wsl-login-shell-command.ts:8-20`). The login shell comes from `getent passwd`, run as `-ilc` for bash/zsh.
  - **About 180 ms per `wsl.exe` start on low-spec machines**, so Orca reuses one `wsl.exe` running a base64-framed `sh` command loop for sequential commands (`execution/wsl-command-loop.ts:1-25`).
  - Guest foreground and cwd: `ORCA_PANE_KEY` is injected into each pane's env, and a guest script greps `/proc/*/environ`, `stat`, `comm` and `cwd` in one call (`execution/wsl-guest-pane-processes.ts:1-35`), because "Windows sees only wsl.exe".
  - Git is routed `host` versus `wsl:<distro>` (`src/main/git/command-runner/host-routing/git-runs-in.ts`). Env vars are forwarded with `WSLENV` (`/p` translates paths).
- **Shell integration** (`src/main/pty/shell-startup/`):
  - Injected OSC 7 (percent-encoded, re-encoded only when the folder changes, `shell-cwd-report.ts:1-45`) and OSC 133 for bash, zsh (ZDOTDIR wrapper, `zsh-startup-wrapper-builder.ts`) and fish.
  - PowerShell gets an inline `-EncodedCommand` that wraps `prompt` and `PSConsoleHostReadLine` and sets UTF-8 console encoding (`powershell-osc133-bootstrap.ts:1-60`). It is inline because "dot-sourced files are blocked under Restricted/AllSigned".
- **Cut from Orca**: the daemon, handover, node-pty fallback, orcad-in-WSL, the dozens of WSL liveness and registration state machines, and the agent-specific shell wrappers.

---

## Options & tradeoffs

### A. Getting libghostty-vt into the build

| Option | Build deps | Windows | Maintenance | Verdict |
|---|---|---|---|---|
| **Own `ghostty-vt-sys` with committed bindgen output; Linux: Zig 0.17 builds the 1.1.0 tarball into a static lib; Windows: official prebuilt gnu zip (import lib + DLL)** | Zig on Linux and CI only; no libclang | No Zig needed on Windows; ships `ghostty-vt.dll` (needs only ntdll/kernel32/UCRT) | Regenerate the bindings at each bump. ABI is stable across 1.x, so bumps are low-risk | **Chosen** (agreed with ArchitectureBuild) |
| `libghostty-vt` crate (Uzaaft/libghostty-rs, MIT, by a Ghostty maintainer, `vendored` feature downloads the pinned tarball with sha256, MSVC+GNU Windows CI) | Zig 0.17 | Zig-built static for msvc works in their CI | crates.io `0.2.2` is from 2026-09 (pre-1.0). GitHub main (2026-12-10) pins **1.0.2**, so no win32-input yet | Fallback if we stop wanting our own sys crate |
| Herdr-style bindgen at build time + git submodule | Zig + libclang (LLVM on Windows) | Zig `-Dtarget=x86_64-windows-msvc` static (works, Herdr ships it) | Submodule churn; libclang trouble on Windows | No |
| Prebuilt-static crates (`ghostty-vt-sys 0.9` from gpui-cn, `ghostty-vt-rs-sys 0.4`) | none | varies | Third-party, small users, pinned to 1.0.1 | No |
| `alacritty_terminal` | none | yes | — | Violates the libghostty requirement |

Notes:
- **Zig version is strict.** "Every method that builds the library needs Zig 0.17. The build stops with an error on any other minor version" (lib.ghostty.org/vt/installing.html). Herdr's pins predate 1.0 and use Zig 0.16. Pin `zig 0.17.x` in CI and in `CONTRIBUTING`.
- **Windows MSVC and the static lib**: the official zip is GNU-ABI. "The static library works with clang, mingw and Zig, but not with MSVC's link.exe… With MSVC, use the DLL." If we ever want a single exe, Zig can build `-Dtarget=x86_64-windows-msvc` from source into a static archive. Herdr does this in `ghostty-sys/build.rs`, and libghostty-rs runs it in its Windows CI. The cost is that Windows developers then need Zig.
- **Build time**: a cold Zig ReleaseFast build of lib-vt takes about 1–3 min [INFERENCE, not measured]. It is cached in `OUT_DIR`/zig-cache after that. CI should cache the Zig cache. Use the `-deps.tar.gz` tarball for offline builds.
- What exists: **only libghostty-vt** is a public, stable C library. Ghostty's renderer and apprt are not available as a library. Minimal renderers to learn from: `ghostty-org/ghostling` (about 1,500 lines of C) and `libghostty-rs/example/ghostling_rs` (macroquad).
- License: libghostty-vt is MIT. It bundles simdutf (Apache-2.0/MIT), Highway (Apache-2.0) and Wuffs (Apache-2.0). Ship the license manifest from the tarball in THIRD-PARTY-NOTICES. It has no copyleft code.

### B. PTY implementation

| Option | Linux | Windows | Issues |
|---|---|---|---|
| **Own module (~250 lines Unix + ~350 lines ConPTY)** modeled on herdr-core (Apache-2.0) and orca-terminal-host (MIT) | `rustix` pty + `std::process::Command` | `windows-sys` | Full control of flags, job, close order. **Chosen** |
| `portable-pty 0.9.0` | ok | Sideloads `conpty.dll` from the search path (risk of DLL hijacking), **hardcodes `INHERIT_CURSOR|RESIZE_QUIRK|WIN32_INPUT_MODE`**. INHERIT_CURSOR waits for a `CSI 6n` reply before emitting anything (a hang risk documented by hyperpanes and Orca) | Last release 2025-02; old deps |
| `pty-process 0.5` | async Unix only | none | No Windows |
| `conpty 0.7` / `winpty-rs` | — | partial | Stale, or wraps winpty |

### C. ConPTY binary

| | Inbox (kernel32) | **Bundled `Microsoft.Windows.Console.ConPTY` (1.25.261109001 latest stable, MIT)** |
|---|---|---|
| OSC 7501 probe/reply, OSC 10/11, DA | dropped (Herdr; hcoona gist: OSC 10/11 0/10 vs 10/10) | passed |
| Throughput (hyperpanes GUI bench, MB/s) | dense 5.9, scrolling 7.9, scroll-region 0.4 | 98.6, 65.5, 17.6 |
| win32-input-mode / modified Enter | lossy | ok with libghostty 1.1 encoder |
| Size | 0 | about 1.1 MB (`conpty.dll` 109 KB + `OpenConsole.exe` about 1 MB) |

Layout next to `zookeepr.exe`: `conpty\conpty.dll` and `conpty\x64\OpenConsole.exe`, as in Herdr (`windows.rs:601`). Load it with `LoadLibraryExW(<full path>, LOAD_WITH_ALTERED_SEARCH_PATH)` and never by bare name. Note that the redistributable OpenConsole sends a **DA1 query (`CSI c`) at startup** and waits for the reply. libghostty answers it through `WRITE_PTY`, so that callback must be wired before the first read.

### D. Running shells in WSL from the Windows app

| Option | Pros | Cons |
|---|---|---|
| 1. `wsl.exe -d D --cd P` inside a ConPTY, one per terminal | Zero guest code; the Windows-native PTY path handles it | Each terminal costs one `wsl.exe` plus one `OpenConsole.exe` (about 15–25 MB [INFERENCE]) and about 180 ms+ to start. **All output is re-rendered by conhost.** The kitty keyboard protocol cannot cross ConPTY (its input parser only knows VT/win32-input), so modern agent TUIs lose Shift+Enter and other modified keys. Foreground process and cwd inside the guest are invisible (Orca needs an extra `/proc/*/environ` scan). Git needs a separate `wsl.exe` per call |
| **2. `zk host --stdio` per distro over `wsl.exe` pipes (no ConPTY)** | Real Linux PTYs: byte-exact OSC/CSI, kitty keyboard end to end, `tcgetpgrp` + `/proc` for foreground/cwd, one `wsl.exe` per *distro* (memory), cheap `exec` for git, a natural relay for the agent-control socket (WSL2 cannot reach Windows AF_UNIX sockets) | A second build target (`x86_64-unknown-linux-musl`, about 1 MB static) and a small framed protocol. Deployment into the distro (copy via stdin). Version skew is handled by a versioned path |
| 3. Run the Linux build of zookeepr inside WSLg | No Windows work | WSLg GPU and IME quality varies, and the user loses the native-Windows environment in the same window. Not the target |

**Choose option 2.** It is what Herdr effectively does (its core runs inside WSL and the app talks over `wsl.exe` stdio). Option 1 remains available to users anyway: a Windows-native tab running `wsl.exe` is just a program. It needs no special code.

### E. Distro discovery

| Method | Boots VM? | Encoding | Notes |
|---|---|---|---|
| **Registry `HKCU\Software\Microsoft\Windows\CurrentVersion\Lxss\{GUID}`**: `DistributionName`, `Version` (1/2), `BasePath`, `State`, `DefaultUid`; `DefaultDistribution` on the parent key | No, and no installer prompt | UTF-16 via API | Fast (µs). The GUID is a stable id across renames (Orca) |
| `wsl.exe -l -q` (or `-l -v`) | No | UTF-16LE unless `WSL_UTF8=1`; `-v` output is localized | Fallback only. Run with `CREATE_NO_WINDOW` and a 5 s timeout |
| `wsl.exe -l --running -q` | No | same | Only to show "stopped/running". Optional |

### F. Git in WSL repos (performance)

| | Cost per call | Correctness |
|---|---|---|
| Windows `git.exe` on `\\wsl.localhost\D\repo` | Every stat crosses the 9P/Plan9 server, so `git status` on a mid-size repo takes seconds [INFERENCE, widely reported] | `safe.directory` "dubious ownership", CRLF/filemode mismatches, Linux symlinks, hooks run on Windows |
| `wsl.exe -d D --cd repo -e git …` | 100–300 ms process start + a console per call (Orca: about 180 ms on low-spec) | Correct |
| **`zk host` `exec` request** | about 1 ms of IPC + git's own time | Correct. Same uid, env and PATH as the terminals |

### G. Process model

| | In-GUI (v1 proposal) | Separate daemon (Herdr/Orca) |
|---|---|---|
| Terminals survive window close/crash | No (WSL PTYs die when the pipe EOFs) | Yes |
| Code size | Small: no IPC for local terminals, one parse | +IPC, auth, handover, a second parser or a client mirror, upgrades, orphan cleanup |
| Memory | Single process | +1 process (+ duplicate screen state if the GUI mirrors) |
| Agent control API | Lives in the GUI (simple) | Lives in the daemon (works headless) |
| Crash blast radius | A GUI crash kills agents | Isolated |
| Upgrade story | Restart = respawn + agent `--continue` | Daemon version skew |

Recommendation: **in-GUI for v1**, with `PtyHost` abstraction so `zk host` can later run locally in a daemon mode (survive close) without touching the terminal widget. Architecture chunk owns the decision.

### H. Threading and redraw

| | Parse on UI thread | **Parse on reader thread under a mutex, UI pulls RenderState** |
|---|---|---|
| `cat 1GB` | UI stalls | UI stays at vsync; the reader is backpressured by the PTY |
| Complexity | lowest | one `Mutex<Vt>` + AtomicBool dirty + a waker; libghostty creates no threads and handles are not shared across threads, so the mutex is required |

---

## Recommended design for zookeepr

### Crate and module layout (minimal)
```
crates/
  ghostty-vt-sys/   # committed bindings.rs for libghostty-vt 1.1.0 + build.rs that only links
  zk-pty/           # no VT: unix.rs (rustix), conpty.rs (windows-sys), wire.rs (frame codec), exec.rs
  zk/               # Linux-only (musl static) multi-call bin: `zk <cli…>` (AgentsControl) | `zk host --stdio`
  zookeepr/         # GUI app
    src/term/
      vt.rs          # safe wrapper over ghostty-vt-sys (Terminal, RenderState, encoders, callbacks)
      session.rs     # one terminal: Vt + PTY handle + metadata + threads
      host.rs        # PtyHost trait; LocalHost (Linux/ConPTY) and StreamHost (zk host over wsl.exe)
      env.rs         # Env {Linux, Windows, Wsl{distro}}; spawn plans, env vars, shells
      wsl.rs         # distro discovery, zk deployment, path conversion
      shell/         # embedded integration scripts: zk.bash, zk.zsh(+.zshenv), zk.fish, zk.ps1
```
Size target for `term/` + `zk-pty` + `zk host`: about 3–4k lines of Rust. For comparison, Herdr's terminal widget plus vt module alone is about 10k lines.

### Core types
```rust
pub enum EnvKind { Linux, Windows, Wsl { distro: String } }       // ProjectsWorktrees owns Environment UI
pub struct SpawnSpec {
    pub env: EnvId,
    pub argv: Option<Vec<String>>,      // None = interactive shell; Some = program (agents)
    pub cwd: String,                    // env-native path (Linux path for WSL)
    pub vars: Vec<(String, String)>,    // extra env (ZK_* added by core)
    pub cols: u16, pub rows: u16, pub cell_px: (u16, u16),
    pub shell_integration: bool,
}
pub trait PtyHost: Send + Sync {
    fn spawn(&self, spec: &SpawnSpec, sink: Arc<dyn PtySink>) -> io::Result<Box<dyn Pty>>;
    fn exec(&self, argv: &[String], cwd: &str, vars: &[(String,String)], stdin: &[u8], timeout: Duration)
        -> io::Result<ExecOutput>;      // git etc.; LocalHost = std::process + CREATE_NO_WINDOW
}
pub trait Pty: Send + Sync {
    fn write(&self, bytes: Vec<u8>);                 // queued; never blocks the caller
    fn resize(&self, cols: u16, rows: u16, px: (u16, u16));
    fn signal(&self, s: Sig);                        // Int -> 0x03 on ConPTY; Hup/Kill -> killpg / TerminateJobObject
    fn foreground(&self) -> Option<ProcInfo>;        // {pid, name, argv, cwd}; on demand only
}
pub trait PtySink: Send + Sync {                     // implemented by Session; called on the reader thread
    fn output(&self, bytes: &[u8]);
    fn exited(&self, code: Option<i32>, signal: Option<i32>);
}
pub enum TermEvent {                                  // one app-wide channel: (TerminalId, TermEvent)
    Title(String), Pwd(String), Bell, Notification { title: String, body: String },
    Progress { state: u8, pct: Option<u8> },                 // OSC 9;4
    Prompt(PromptMark),                                       // OSC 133 A/B/C/D(+exit code)
    ProgramStatus(StatusReport),                              // OSC 7501 (root + child records)
    ClipboardWrite(String), Exited { code: Option<i32>, signal: Option<i32> },
}
```

### Session data flow
```
PTY reader thread (64 KiB buf, 128 KiB stack)
  read() -> lock(vt) -> vt.write(bytes)            // libghostty callbacks fire here:
                         WRITE_PTY  -> pty.write(reply)        (DA, DSR, 7501 '?', kitty query…)
                         TITLE/PWD/SEMANTIC_PROMPT/PROGRAM_STATUS/BELL/DESKTOP_NOTIFICATION/
                         PROGRESS_REPORT/CLIPBOARD_WRITE -> push into session.pending_events
         -> unlock -> send pending_events to app channel
         -> if !dirty.swap(true) { ui_waker.wake() }           // one wakeup per frame max
UI thread (on wake, at most once per vsync, only visible sessions):
  if dirty.swap(false): lock(vt); upd = render_state.begin_update(&vt); unlock; upd.end()
  if render_hold && held < 1 s: skip
  for row in rows: if row dirty or selection changed -> rebuild cell runs (row cache keyed by row id)
  hand Frame { rows: Vec<Rc<Row>>, cursor, colors, bg } to UiStack renderer
Writer thread: blocking write loop over an mpsc queue (16 MiB cap; drop + warn beyond)
Exit: Linux reader gets EIO/EOF -> waitpid -> exited(); Windows: waiter thread
      WaitForSingleObject(proc) -> ClosePseudoConsole (reader keeps draining) -> reader EOF -> exited()
```
- Large outputs: the reader holds the lock for at most one 64 KiB chunk, so the UI always gets the lock within about 1 ms (libghostty parses at hundreds of MB/s [INFERENCE from Ghostty benchmarks]).
- Hidden sessions: they keep parsing (agents still emit 7501 and 133) but **free their RenderState** after 10 s hidden. It is rebuilt with a full update when the tab is shown again.

### `term::vt` wrapper: libghostty-vt API surface we use
| Need | libghostty-vt 1.1 |
|---|---|
| Create/free, size | `ghostty_terminal_new(alloc, &t, cols, rows)`, `ghostty_terminal_free`, `ghostty_terminal_resize(t, cols, rows, cell_w, cell_h)` (reflows primary screen; ends render hold) |
| Feed bytes | `ghostty_terminal_vt_write(t, ptr, len)` (never fails) |
| Config | `ghostty_terminal_set`: `SCROLLBACK_MAX_BYTES`, `SCROLLBACK_MAX_LINES`, `KITTY_IMAGE_STORAGE_LIMIT=0`, `MODE_DEFAULT {2027,true}`, `DEFAULT_CURSOR_STYLE`, fg/bg/cursor/palette colors (bg `#000000`), `USERDATA` |
| Callbacks | `WRITE_PTY`, `TITLE_CHANGED`, `PWD_CHANGED` (OSC 7 / OSC 9;9 / OSC 1337 CurrentDir), `SEMANTIC_PROMPT` (OSC 133 with exit code and command), `PROGRAM_STATUS` (OSC 7501, registering it is what makes the `OSC 7501;?` probe get answered), `DESKTOP_NOTIFICATION` (OSC 9 / OSC 777), `PROGRESS_REPORT` (OSC 9;4), `BELL`, `CLIPBOARD_WRITE` (OSC 52, allowed), `CLIPBOARD_READ` (denied), `SIZE` (CSI 14/16/18 t, mode 2048), `COLOR_SCHEME` (always dark), `DEVICE_ATTRIBUTES` (library default), `XTVERSION` ("zookeepr X.Y"), `RENDER_HOLD` (mode 2026), `RESET` (RIS: clear our cached title/cwd/status) |
| Read state | `ghostty_terminal_get`: `TITLE`, `PWD`, `MODE` (2004 bracketed paste, 1004 focus, mouse modes, 9001), `SCROLLBAR`, `MEMORY_USAGE` (debug overlay) |
| Render | `ghostty_render_state_new/update/(begin/end)/get/clean`, `DATA_DIRTY` (FALSE/PARTIAL/FULL), `DATA_COLORS`, `DATA_CURSOR` (+visual style), row iterator (`ROW_DATA_ID`, `ROW_DATA_DIRTY`, `ROW_DATA_SELECTION`, `ROW_DATA_CELLS`), cells (`RAW`→`ghostty_cell_get WIDE`, `STYLE`, `FG_COLOR`, `BG_COLOR`, `GRAPHEMES_LEN/BUF`) |
| Scrollback | `ghostty_terminal_scroll_viewport` (delta/top/bottom/row), `SCROLLBAR {total, offset, len}` |
| Selection and copy | selection gesture API (click, double for word, triple for line, drag), `ghostty_terminal_select_all`, `ghostty_terminal_selection_format_alloc` (plain text) |
| Text for agents/API | formatter `FORMAT_PLAIN` with a selection over `POINT_HISTORY`/`POINT_ACTIVE` (last N lines), as `herdr-core/.../ghostty-vt/src/lib.rs:577-602` does |
| Keys | `ghostty_key_encoder_new` + `setopt_from_terminal` (kitty flags, modifyOtherKeys, cursor-key mode), `ghostty_key_event_set_{action,key,mods,consumed_mods,utf8,unshifted_codepoint,composing}`; **Windows ConPTY**: `GHOSTTY_KEY_ENCODER_OPT_WIN32_INPUT` when the terminal has mode 9001 set, plus `ghostty_key_event_set_win32` (VK, scan code, char from the OS key event) |
| Mouse | `ghostty_mouse_encoder_*` + `setopt_from_terminal` (X10/SGR/urxvt…, pixel geometry incl. padding) |
| Focus / paste | `ghostty_focus_encode` (only if mode 1004), `ghostty_paste_is_safe` + `ghostty_paste_encode` (bracketed if mode 2004) |
| Links | `ghostty_grid_ref_hyperlink_uri` (OSC 8). Plain-URL detection is ours (M5) |
| Search | `ghostty_search_*` (M5, optional) |

Not used in v1: snapshots/continuations (only needed for a daemon), kitty graphics, the HTML formatter, the unknown-sequence callback.

### Linux PTY (`zk-pty/unix.rs`; also the core of `zk host`)
- Open the pair: `rustix::pty::openpt(RDWR|NOCTTY|CLOEXEC)`, then `grantpt`, `unlockpt`, `ptsname`. Open the slave `O_RDWR|O_NOCTTY|O_CLOEXEC`. Set `IUTF8` in termios and set the initial `TIOCSWINSZ`. This avoids `-lutil` and works on glibc and musl.
- Spawn with `std::process::Command`: `env_clear().envs(...)`, stdio = slave dups, `pre_exec(|| { setsid(); ioctl(0, TIOCSCTTY, 0) })`. Interactive shells get `argv0 = "-bash"` (login) when the env plan asks for a login shell.
- Resize: `TIOCSWINSZ` with pixel sizes.
- Foreground: `tcgetpgrp(master)`, then read `/proc/<pgid>/{comm,cmdline}` and `readlink /proc/<pgid>/cwd`.
- Kill: `killpg(pid, SIGHUP)` plus SIGHUP to the foreground group. Escalate to `SIGKILL` after 500 ms (Orca uses 300 ms).
- Exit: when the reader sees `EIO`/0, call `waitpid`. Report the code or signal.

### Windows ConPTY (`zk-pty/conpty.rs`)
- Load `CreatePseudoConsole/ResizePseudoConsole/ClosePseudoConsole` from the bundled `conpty\conpty.dll` by full path, otherwise from kernel32 (`herdr-core/.../windows_pty.rs:29-66`).
- Plumbing: two anonymous pipes. `CreatePseudoConsole(size, in_r, out_w, 0, &hpc)` with **flags 0**. Then drop `in_r` and `out_w` on our side.
- Job Object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`. Start the child with `CreateProcessW(… EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | CREATE_SUSPENDED …)` and `PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE`. Set `STARTF_USESTDHANDLES` with INVALID handles. Then `AssignProcessToJobObject` and `ResumeThread`.
- Command line: resolve through `PATH`/`PATHEXT`, and wrap `.cmd`/`.bat` in `cmd.exe /d /s /c "…"`. npm installs `claude.cmd` and `codex.cmd` this way.
- Close order: a waiter thread calls `ClosePseudoConsole` *while the reader keeps draining*. On older builds, Close blocks if output is not being read.
- win32-input-mode: libghostty tracks mode 9001 (1.1.0), and the key path switches to Windows key records when it is set. Strip nothing.
- Every non-PTY helper process the GUI starts (`git.exe`, `wsl.exe`, `reg`) uses `CREATE_NO_WINDOW`, or a console window flashes (`herdr-app/src/spawn.rs`).
- The GUI process puts itself into a job too, so `wsl.exe` and `zk host` die if the GUI crashes.

### WSL: `zk host` (guest side of the WSL env)
**Deployment** happens lazily, the first time a terminal or `exec` is needed in distro D:
1. Start `wsl.exe -d D -e sh -c 'exec "$HOME/.cache/zookeepr/<ver>/zk" host --stdio'` with `WSL_UTF8=1`, `CREATE_NO_WINDOW` and piped stdio.
   - `-e` avoids `$` expansion.
   - The `zk` binary is embedded in `zookeepr.exe` via `include_bytes!`: x86_64 musl is about 1 MB, and aarch64 is optional.
2. Exit 126/127 means it is missing. Install it by piping the bytes: `wsl.exe -d D -e sh -c 'set -e; d=$HOME/.cache/zookeepr/<ver>; mkdir -p "$d/shell"; t=$(mktemp "$d/.zk.XXXXXX"); cat >"$t"; chmod 755 "$t"; mv -f "$t" "$d/zk"; ln -sfn "$d/zk" "$HOME/.cache/zookeepr/bin/zk"'`. Install the shell scripts the same way, using a small tar sent on stdin. Prune old `<ver>` dirs. This needs no automount assumptions and no DrvFs exec.
3. Handshake: `HELLO {proto, ver, uid, home, shell (getpwuid), login_path (one login-shell probe, cached), automount_root (from /etc/wsl.conf, default /mnt/)}`, with a 45 s timeout. The first VM boot can take several seconds, so the tab shows "starting <distro>…".

**Wire format** (borrowed from Orca's `pty-bridge-v1`): `[u32 LE len][u8 kind][payload]`, at most 16 MiB per frame.

| kind | dir | payload |
|---|---|---|
| `0x01 CTRL` | both | JSON: `spawn{id, argv?, cwd, vars, cols, rows, px, login}`, `resize{id,…}`, `signal{id, sig}`, `close{id}`, `exited{id, code, signal}`, `fg_query{req,id}` → `fg{req, pid, comm, argv, cwd}`, `exec{req, argv, cwd, vars, stdin_b64?, timeout_ms}` → `exec_done{req, status, timed_out, stdout_b64, stderr_b64}`. The child runs in its own session (`setsid`); on timeout the guest does `killpg(SIGTERM)` and then `SIGKILL` after 2 s, killing the whole guest process tree. Callers set the timeout (status reads 10 s, `git worktree add` up to 600 s). Also `ctl{conn, line}` both ways (agent-control relay, defined by AgentsControl), `error{req?, msg}` |
| `0x02 DATA` | both | `[u32 id][bytes]` (PTY output toward the GUI, input toward the guest) |
| `0x03 CREDIT` | GUI→guest | `[u32 id][u32 bytes]`: the guest stops reading a PTY once 1 MiB is unacknowledged (backpressure, like Herdr's CREDIT channel) |

**Guest behavior**:
- One reader thread per PTY and one stdout writer thread with a frame queue. Ordinary `exec` runs as a child per request: login PATH, `setsid`, `/dev/null` stdin unless stdin is supplied, and a 1 MiB output cap like Herdr's.
- Shells are spawned as **login shells** (the WSL default) from `pw_shell`. Agents run as `$SHELL -lic 'PATH="$ZK_BIN_DIR:$PATH"; exec "$@"' zk <argv>`.
- Children inherit the host's `WSL_INTEROP`, `WSL_DISTRO_NAME` and PATH. Windows interop (`explorer.exe .`, `code .`) therefore works [INFERENCE, verify in spike].
- On stdin EOF: SIGHUP all groups, SIGKILL after 500 ms, then exit. The `zk host` process keeps the distro running while zookeepr runs, so no keep-awake process is needed.

**GUI side** (`StreamHost` implements `PtyHost`): it multiplexes the frames to sessions and acknowledges credit after `vt.write`.

### WSL discovery and paths (`term::wsl`)
- Distros: `RegOpenKeyExW(HKCU, …\Lxss)` and enumerate subkeys for `DistributionName` and `Version`, then read `DefaultDistribution`. Filter `docker-desktop*`. If the key is missing, WSL is not installed and we show no WSL environments. Fallback: `wsl.exe -l -q` with `WSL_UTF8=1`, decoded with Herdr's UTF-16/UTF-8 heuristic (`wsl.rs:548-567`).
- Linux path to Windows path, for "open in Explorer/editor":
  - `/mnt/<x>/rest` under the automount root becomes `X:\rest`.
  - Anything else becomes `\\wsl.localhost\<distro>` + path with `\`.
  - Refuse `..`, trailing dot or space, and backslashes (Herdr `wsl.rs:648-673`).
- Windows path to Linux path, for drag-and-drop:
  - `\\wsl.localhost\D\…`, `\\wsl$\D\…` and `\\?\UNC\…` are converted by string (Herdr `guest_path`, `wsl.rs:569-602`).
  - `C:\x` becomes `<automount_root>c/x`.
  - `wslpath` is never needed per call.
- WSLENV is **not needed** for terminals, because `zk host` sets the env directly in `spawn`. If an ad-hoc `wsl.exe` command must forward vars, use `WSLENV=VAR/u` (`/p` for paths).

### Environments, shells and env vars (`term::env`)
| Env | Default shell | Login? | Spawn | cwd fallback |
|---|---|---|---|---|
| Linux | `$SHELL`, else `getpwuid().pw_shell`, else `/bin/sh` | no (the desktop session already has the env) | LocalHost (unix) | `/proc/<fg>/cwd` |
| Windows | `pwsh.exe` if on PATH, else `powershell.exe`. `cmd.exe` and Git Bash can be selected | n/a | LocalHost (ConPTY) | spawn cwd |
| WSL:D | `pw_shell` from `zk host` | **yes** | StreamHost | `/proc/<fg>/cwd` via `fg_query` |

Every terminal gets:
- `TERM=xterm-256color`, `COLORTERM=truecolor`, `TERM_PROGRAM=zookeepr`, `TERM_PROGRAM_VERSION`.
- `ZK_TERMINAL_ID`, `ZK_ENV` (`linux|windows|wsl:<D>`), `ZK_SOCKET`, `ZK_CLI`, `ZK_BIN_DIR` (agreed with AgentsControl). `ZK_BIN_DIR` is prepended to PATH at spawn *and again* by the injected integration after rc files, because some `/etc/profile` files reset PATH (Arch).

Removed from the inherited env: `TERM_PROGRAM*`, `TMUX*`, `STY`, `ZELLIJ*`, `WT_SESSION`, `WT_PROFILE_ID`, `VTE_VERSION`, `KITTY_*`, `GHOSTTY_*`, `ALACRITTY_*`, `WEZTERM_*`.

### Shell integration (cwd + command tracking)
The scripts are embedded in the app. On Linux they are written to `~/.cache/zookeepr/<ver>/shell/`, and inside WSL to the same path via the `zk host` install. They are deliberately small. Ghostty's `src/shell-integration/*` (MIT) and Orca's `shell-startup/*` (MIT) are the references.

| Shell | Injection (no user rc edits) | Emits |
|---|---|---|
| bash ≥4.4 | `bash --rcfile $D/zk.bash -i`. For login (WSL), `zk.bash` first sources `/etc/profile` and the first of `~/.bash_profile`, `~/.bash_login`, `~/.profile`, otherwise `~/.bashrc`, then installs hooks. `PROMPT_COMMAND` = `__zk_precmd` (133;D;$?, OSC 7, 133;A), `PS1+='\[\e]133;B\a\]'`, `PS0='\e]133;C\a'` | 7, 133 A/B/C/D |
| zsh | `ZDOTDIR=$D/zsh` with the user's ZDOTDIR saved in `ZK_USER_ZDOTDIR`. Our `.zshenv` restores ZDOTDIR, sources the user's `.zshenv`, and adds `precmd`/`preexec` hooks via `add-zsh-hook` | 7, 133 |
| fish ≥3.1 | Prepend `$D/fish` to `XDG_DATA_DIRS`. `fish/vendor_conf.d/zk.fish` adds `--on-event fish_prompt`, `fish_preexec`, `fish_postexec` | 7, 133 |
| pwsh / powershell | `-NoLogo -NoExit -EncodedCommand <b64 UTF-16LE>` that wraps the existing `prompt` after profiles have loaded, and sets the console to UTF-8 (Orca's approach; works under Restricted policy) | 7 (`file://localhost/C:/…`), 133 |
| cmd | env `PROMPT=$e]9;9;$P$e\$P$G` | OSC 9;9 cwd only |

- OSC 7 paths are percent-encoded and re-encoded only when `$PWD` changes (Orca).
- Exit codes come from 133;D.
- Opt-out is per environment in settings. AgentsControl does not depend on 133;A for status (omp emits its own marks), only on 7501 and exit.

### Agent-facing terminal API (for AgentsControl / control socket)
- `spawn(SpawnSpec) -> TerminalId`, `write(id, bytes)`.
- `paste(id, text, submit: bool)`: bracketed if 2004 is set, sanitized via `ghostty_paste_is_safe`. `submit` sends CR afterwards.
- `send_key(id, NamedKey, mods)` through the encoder.
- `read_text(id, last_n_lines)`: plain formatter, wraps joined.
- `foreground(id)`, `resize(id)`, `signal(id, Int|Hup|Kill)`, `close(id)`.
- The event stream of `TermEvent`.

### Performance budgets
| Metric | Target | How |
|---|---|---|
| Idle CPU | 0 wakeups/s with everything idle | No blink timer by default, no polling. Foreground/cwd only on events or API calls. Windows waiters block in the kernel |
| `cat` 100 MB (Linux) | ≥100 MB/s, UI responsive | Parse on the reader thread, coalesced frames, row cache |
| Windows native | bounded by OpenConsole (bundled: tens of MB/s) | Keep PTY rows equal to the visible rows (conhost repaint cost scales with rows, per the hyperpanes analysis) |
| WSL | about as fast as Linux, minus hvsocket pipe overhead | No ConPTY on the path, 1 MiB credit window |
| Memory per idle terminal | ≈1–2 MB [INFERENCE: page ≈ hundreds of KB + render state] | Free RenderState for hidden tabs, kitty graphics off |
| Scrollback per terminal | ≤8 MiB (10k lines) | `SCROLLBACK_MAX_BYTES` + `_LINES` |
| Threads per terminal | Linux 2 (reader, writer); Windows 3 (+ waiter); WSL 0 on Windows (+1 in the guest) | 128 KiB stacks |

---

## Interfaces to other chunks

- **UI (UiStack)**
  - *Provides*:
    - `Frame { rows: Vec<Rc<Row>>, cursor: Option<Cursor{x,y,shape,color}>, bg, fg, alt_screen }`, where each `Row` is a set of runs of cells (`text` grapheme, fg/bg RGB, bold/italic/faint/underline kind+color/strike, wide).
    - A `dirty` flag and a cross-thread `waker` hook (`Fn()` that wakes the event loop, e.g. `winit::EventLoopProxy`).
    - `scrollbar()`, selection ops, and `link_at(col,row)`.
  - *Needs*:
    - Cell metrics (w, h in px) for `resize` and size reports. Pixel padding for the mouse encoder.
    - Key events carrying a **physical key code** (W3C-style), mods, text (utf8), the unshifted codepoint, consumed mods and IME composing state. On Windows also **VK + scan code** (for win32-input-mode).
    - Mouse events (button, pos px, mods). Focus in/out. A hook to call `resize` at most once per frame during window drags.
    - Theme colors (bg `#000000`).
- **Projects/worktrees (ProjectsWorktrees)**
  - *Provides*: `Env` list (`Linux` | `Windows` | `Wsl{distro}` from the registry), `PtyHost::exec` per env (git runs inside the distro), path conversions (Linux ⇄ `\\wsl.localhost`, `X:\` ⇄ `/mnt/x`), `spawn` with cwd = worktree path.
  - *Needs*: nothing beyond env IDs. It owns which env a project belongs to.
- **Agents (AgentsControl)**: agreed in messages.
  - *Provides*:
    - `PROGRAM_STATUS` registered on every terminal, so the 7501 probe is answered. `TermEvent::ProgramStatus/Exited/Bell/Notification/Progress/Prompt/Title/Pwd`.
    - The agent-facing API above. Spawn with argv + env.
    - The `zk` multi-call binary (`zk host --stdio` mode + CLI mode) and the `ctl{conn,line}` relay frames from the in-WSL socket `$XDG_RUNTIME_DIR/zookeepr/guest.sock` (fallback `~/.cache/zookeepr/guest.sock`; `ZK_SOCKET` is authoritative).
    - `ZK_*` env.
  - *Needs*: the CLI implementation and the control-protocol schema.
- **Usage (UsageTracking)**
  - *Provides*: `exec` / read-file inside a WSL env (e.g. to read `~/.claude/.credentials.json` or `~/.codex/auth.json` in the distro), so no `\\wsl.localhost` reads that would boot the VM unexpectedly. Callers decide whether waking a stopped distro is acceptable.
- **Architecture (ArchitectureBuild)**
  - *Needs*: the final call on the process model. Zig 0.17 in CI. Packaging of `conpty\` + `ghostty-vt.dll` beside the exe, and the embedded musl `zk`. THIRD-PARTY-NOTICES (libghostty-vt + deps manifest, ConPTY MIT, Herdr Apache-2.0 NOTICE for adapted PTY/WSL code, Orca MIT for the wire format and scripts, Ghostty MIT for the shell scripts).

---

## Risks & unknowns

1. **ConPTY quirks still apply to Windows-native shells.** Resizing makes conhost repaint (duplicated or erased lines, see `herdr-core/.../kept.rs:148`), there is the scroll-region slowness, and the redistributable 1.24 "flush on idle" pacing (hyperpanes addendum C). Mitigations: bundle the latest pair, keep rows small. These are not fully fixable on our side.
2. **WSL startup and failure modes.** The first boot is slow (seconds). `wsl.exe` can hang when LxssManager is broken (use timeouts and a clear error state). Distros with `noexec` `$HOME`, or with a read-only or full disk, break the `zk` install (fallback: `/tmp`, then report). For WSL1 distros `zk` works but is slower [INFERENCE].
3. **Windows interop from the `zk host` children** (`code .`, `explorer.exe`) depends on `WSL_INTEROP` being inherited. To be verified in the M1 spike.
4. **Keyboard fidelity.** Kitty keyboard works on Linux and WSL, but Windows-native console apps get win32-input-mode via the libghostty 1.1 encoder, which is "98%" accurate without `set_win32` data. We must pass the VK and scan code from the UI framework, so UiStack must expose them.
5. **The libghostty pin and the Windows DLL.** We ship `ghostty-vt.dll` (about 1–2 MB) next to the exe. If we ever want a single exe, we switch to a Zig msvc static build. Bindings are committed, and every bump needs a regeneration script plus a CI check that they are fresh.
6. **`TERM_PROGRAM=zookeepr`** may disable features in harnesses that gate on known terminals (Herdr sets `ghostty`). The 7501 status protocol is probe-based and unaffected. It is still unknown whether Claude Code, Codex, pi or omp gate Shift+Enter or kitty keyboard on `TERM_PROGRAM` [INFERENCE: most probe `CSI ? u`].
7. **Shell-integration injection** may conflict with heavy user frameworks (oh-my-zsh, starship, PSReadLine customizations, `bash-preexec`). It needs a per-env opt-out, and we must never overwrite `PROMPT_COMMAND`, only prepend to it.
8. **Memory estimates are unmeasured.** Add a debug overlay that reads `GHOSTTY_TERMINAL_DATA_MEMORY_USAGE` and measure in M1.
9. **Mutex contention** between the reader and the UI under extreme output. Mitigated by 64 KiB chunks and the two-phase `begin_update`/`end`.

---

## Open questions for the user

1. **Should terminals survive closing zookeepr?** Recommended default: **no for v1.** Restore tabs, cwd and agents via `--continue`-style resume on start. A daemon mode can come later via `zk host`.
2. **Default Windows-native shell?** Recommended default: **pwsh (PowerShell 7) if installed, else Windows PowerShell.** cmd and Git Bash are selectable per environment.
3. **Inject shell integration automatically?** Recommended default: **yes**, with an opt-out per environment. Without it, Windows tabs can't follow `cd`.
4. **Scrollback per terminal?** Recommended default: **10,000 lines / 8 MiB**, configurable.
5. **`TERM_PROGRAM`: honest `zookeepr` or spoof `ghostty` like Herdr?** Recommended default: **`zookeepr`.** Switch only if a harness feature turns out to depend on it.
6. **Which WSL distros appear as environments?** Recommended default: **all registered user distros** (docker-desktop hidden), each as its own environment, never auto-started at app launch.

---

## Work items

M0 (skeleton)
- [ ] Workspace crates `ghostty-vt-sys`, `zk-pty`, `zk`, `zookeepr` with `term/` module stubs (M0, S)
- [ ] `ghostty-vt-sys`: link-only build.rs (Linux: Zig 0.17 builds the 1.1.0 source+deps tarball, `-Demit-lib-vt -Dcpu=baseline -Doptimize=ReleaseFast`, static; Windows: prebuilt gnu zip import lib) + `scripts/gen-bindings` (bindgen, allowlist `ghostty_.*`/`Ghostty.*`/`GHOSTTY_.*`, committed) + CI check that bindings are fresh (M0, M)
- [ ] CI: install Zig 0.17.x, cache the Zig cache; build `zk` for `x86_64-unknown-linux-musl` (M0, S)
- [ ] `scripts/fetch-conpty`: download `Microsoft.Windows.Console.ConPTY` (pinned version + sha256) into `conpty\` (M0, S)

M1 (terminal)
- [ ] `term::vt`: safe wrapper with new/free/resize/write, options (scrollback bytes+lines, kitty limit 0, mode 2027 default, colors), all callbacks listed above routed into a `Hooks` struct (M1, M)
- [ ] `term::vt` render path: RenderState + row/cell iterators → `Frame`, row cache keyed by row id with `Rc<Row>`, cursor/colors, render-hold handling with a 1 s cap (M1, M)
- [ ] `term::vt` input: key encoder (kitty/legacy/modifyOtherKeys via `setopt_from_terminal`; win32-input when mode 9001), mouse encoder with pixel geometry, focus encode, paste encode with the safety check (M1, M)
- [ ] `term::vt` text: `read_text(last_n)`, selection gestures + `selection_format_alloc`, select-all, viewport scroll + scrollbar (M1, M)
- [ ] `zk-pty::unix`: openpt/grantpt/unlockpt, IUTF8, setsid+TIOCSCTTY, resize, tcgetpgrp foreground (+/proc comm/cmdline/cwd), killpg HUP→KILL 500 ms, waitpid exit (M1, M)
- [ ] `zk-pty::conpty`: dynamic load (bundled full path → kernel32), flags 0, pipes, job object kill-on-close, suspended start, PATHEXT + `.cmd` wrapping, env block, waiter thread + close-while-draining, Ctrl+C as 0x03, job-based foreground heuristic (M1, L)
- [ ] `term::session`: reader thread (64 KiB, 128 KiB stack), writer thread with a bounded queue, dirty flag + waker, event fan-out to the app channel, exit handling (keep the final screen, show the exit code) (M1, M)
- [ ] `term::env`: shell detection per env, env-var plan (TERM/COLORTERM/TERM_PROGRAM/ZK_*, strip list), login vs non-login, agent argv wrapper `$SHELL -lic 'PATH=…; exec "$@"' zk …` (M1, S)
- [ ] Shell integration scripts (bash, zsh, fish, pwsh, cmd PROMPT) + writer to `~/.cache/zookeepr/<ver>/shell` + per-env opt-out (M1, M)
- [ ] `zk-pty::wire`: frame codec (CTRL json / DATA / CREDIT), 16 MiB cap, unit tests for split frames (M1, S)
- [ ] `zk host --stdio`: HELLO probe (home, shell, login PATH, automount root), spawn/resize/signal/close/exited, credit-based reader pause, fg_query, exec with caps/timeouts, EOF teardown (M1, L)
- [ ] `term::wsl`: registry distro listing (+`wsl.exe -l -q` UTF-16 fallback, docker-desktop filter, WSL-absent detection), lazy per-distro `zk host` start with 45 s hello timeout and "starting…" state, install-via-stdin + version dir + prune, `StreamHost` mux (M1, L)
- [ ] Path helpers: Linux ⇄ `\\wsl.localhost`/`\\wsl$`/`\\?\UNC`, drive ⇄ automount root, refusal rules; unit tests copied in spirit from Herdr `wsl.rs` tests (M1, S)
- [ ] GUI job object on Windows so `wsl.exe`/OpenConsole die with the app; `CREATE_NO_WINDOW` helper for all non-PTY processes (M1, S)
- [ ] Spike/benchmarks: `cat` 100 MB on Linux, Windows-native (inbox vs bundled ConPTY) and WSL via `zk host`; idle wakeups = 0; memory per terminal via `MEMORY_USAGE`; record results in docs (M1, M)
- [ ] Verify in the spike: OSC 7/133/7501/9 arrive through bundled ConPTY (pwsh) and through `zk host` (bash in WSL); Windows interop from `zk host` children; Shift+Enter in Claude Code/Codex in all three envs (M1, S)

M2 (projects/worktrees)
- [ ] Expose `PtyHost::exec` per env to ProjectsWorktrees (git inside WSL via `zk host`, `git.exe` with `CREATE_NO_WINDOW` on Windows) (M2, S)

M3 (agents)
- [ ] Agent-facing terminal API (spawn argv+env, paste+submit, send_key, read_text, foreground, signal) + `TermEvent` stream for AgentsControl (M3, M)
- [ ] `ctl{conn,line}` relay frames in `zk host` + the in-distro socket listener (`guest.sock`, 0700 dir); the CLI mode of the `zk` multi-call binary is owned by AgentsControl (M3, M)

M5 (polish/packaging)
- [ ] Free RenderState for tabs hidden >10 s; PTY rows = visible rows on ConPTY (M5, S)
- [ ] OSC 8 link click + plain-URL detection on Ctrl-hover; search via `ghostty_search_*` (M5, M)
- [ ] Packaging: `conpty\conpty.dll`, `conpty\x64\OpenConsole.exe`, `ghostty-vt.dll` beside the exe; embed musl `zk` (x86_64, optional aarch64); THIRD-PARTY-NOTICES (libghostty-vt + deps manifest, ConPTY MIT, Herdr Apache-2.0 NOTICE, Orca MIT, Ghostty MIT) (M5, S)
- [ ] Optional cursor blink setting (off by default), debug overlay with per-terminal memory (M5, S)
