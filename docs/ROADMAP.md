# zookeepr — Roadmap

Status: planning, 2026-12-13. `DECISIONS.md` is authoritative (cited as `D<n>`); `PLAN.md` explains the design; this file lists the work.
Every `## Work items` entry from `docs/research/*.md` and every plan delta in `research/other-ades.md §Implications` (cited as `OA-D<n>` so they don't collide with `D<n>`) is mapped to a task below, listed in [Deferred past v1](#deferred-past-v1), or listed in [Dropped / superseded work items](#dropped--superseded-work-items).

## Conventions

- **IDs**: `M<milestone>.<area><n>`, e.g. `M1.T6`. Areas: `B` build/CI, `S` spike, `D` daemon, `T` terminal, `W` environments/WSL, `G` git, `P` projects/worktrees, `A` agents, `U` UI, `C` CLI, `Q` usage, `X` tests/perf, `O` docs.
- **Size** (one engineer plus coding agents, including review, integration and the task's own tests): **S** = 0.5–1 engineer-day, **M** = 2–4, **L** = 5–10. [Effort](#effort) sums these per milestone; M1+ is re-estimated after M0.
- **Ordering**: a task with no `⟵` can start as soon as its milestone starts and runs in parallel with siblings. `⟵ X` means it starts after task X. Cross-milestone order is implied: nothing depends on a later milestone.
- **Contracts**: PLAN's command table, protocol tables (requests, events, frames) and `config.toml` sketch are the canonical names for CLI verbs, wire methods and config keys. PLAN's performance budget table is the only performance matrix. Research docs are background, never a spec.
- **Sources** (shorthand for `research/<file>.md §Work items` unless a section is named): `tc` terminal-core, `us` ui-stack, `ul` ui-layout-v2, `pw` projects-worktrees, `ag` agents, `u1` usage, `u2` usage-orca-parity, `ar` architecture, `cd` core-daemon, `OA-Dn` other-ades §Implications, `RA-Fn` / `RS-Fn` review findings in `research/_review-arch.md` / `research/_review-scope.md`.
- **Names**: binaries `zookeepr` (CLI + `core serve|connect|keepalive|stop|restart|status`) and `zookeepr-app` (GUI); crates `ghostty-vt-sys`, `zookeepr-vt`, `zookeepr-proto`, `zookeepr`, `zookeepr-app` (D13, D14); env vars `ZOOKEEPR_*`; env ids `native`, `wsl:<distro>`; files `core.sock`, `workspace.json`, `core.json`, `ui.json`, `app.lock`, `envs/native.json`, `envs/wsl-<hash8>.json`, `config.toml` (D9, D52).
- **Test rule** (`research/architecture.md §11`, D52): every automated test runs under a temp `ZOOKEEPR_HOME` (isolated mode: no real-home harness discovery, no outbound provider calls), never touches a real socket, real harness home or real credentials, and needs no sleep over 100 ms (time-dependent logic uses an injected clock). Real-agent runs are manual.

---

## M0 — Foundation & spikes

**Goal:** A reproducible dev setup on this Fedora 45 WSL2 box and on the Windows side, a five-crate workspace that is green in CI, and six spikes (S1–S6, reported in five docs) that settle the toolchain, framework, process-lifetime and IPC unknowns before any feature code exists. M0 is a **go/no-go milestone**: M1 starts only when every gate in the table below is PASS, or its fallback has passed the same gate and the user signed off.

**Exit criteria**
- In a fresh clone, `rustup show` installs 1.100.1 with the `x86_64-unknown-linux-musl` and `x86_64-pc-windows-msvc` targets. `just fetch && cargo build --workspace` passes on Linux.
- `just win-preflight` passes, and `just win` builds `zookeepr-app.exe` and `zookeepr.exe` with the native MSVC toolchain on the Windows side, driven from WSL (D17), stages the WSL-built `linux/zookeepr`, and launches the app with `ZOOKEEPR_HOME` set to a dev home.
- `ci.yml` is green (D18): `ubuntu-24.04` runners building the glibc app inside a pinned Ubuntu 22.04 container, a clean Ubuntu 22.04 smoke job, and `windows-2022`; fmt, clippy `-D warnings`, tests, `cargo-deny`, notices check, musl `zookeepr` build, crate-boundary checks.
- `docs/spikes/{a-ghostty (S1+S2),b-gpui,c-conpty,d-wsl-detach,e-uds}.md` each state PASS or FAIL per gate row below, with measured numbers, the backend/adapter/launcher used, and the decision made. A fallback's verdict includes its own rerun of the same gate.
- `DECISIONS.md` is updated with the exact pins: Zig 0.17.x, Windows libghostty-vt link mode (D16), ConPTY version (D20), `gpui`/`gpui_platform` version or the fallback stack (D25).
- The exact Symbols Nerd Font file's licence is cleared and the font fixture renders on every S3 platform before any font file is committed (D28).

### Go/no-go gates

Thresholds come from PLAN's performance budget table where one exists. **Any fallback reruns the same gate**; a fallback is never assumed to fix the failure.

| Spike | Settles | Pass (all required) | Fail action / fallback |
|---|---|---|---|
| **S1** libghostty-vt Linux | Zig 0.17.x pin; static musl `zookeepr` (D13, D16) | `libghostty-vt.a` builds with `-Dcpu=baseline` for `x86_64-linux-gnu` and `x86_64-linux-musl`; parse `\e[31mhi` and read back the red cell; `GHOSTTY_TERMINAL_OPT_PROGRAM_STATUS` callback fires for `ESC]7501;…ST` and `OSC 7501;?` replies through `WRITE_PTY`; continuation tracking exports a split CSI and a split UTF-8 sequence correctly; musl binary is static (`ldd` → "not a dynamic executable") ≤ 10 MB and runs in a clean Ubuntu 22.04 container and a fresh WSL Ubuntu; 100 MB parse ≥ 100 MB/s (glibc); musl ≤ 25 % slower than glibc | Build failure: retry with the `zig cc` musl wrapper, rerun. Throughput or musl slowdown miss: allocator passed through the C API, rerun. 7501 or continuation API missing: stop, ask the user to pin a newer libghostty-vt (no second 7501 parser, RA-F24). Static musl impossible: stop; D13 needs a user amendment. |
| **S2** libghostty-vt Windows | D16 link mode | The **chosen** mode links `zookeepr.exe` and `zookeepr-app.exe` with `+crt-static` and no unresolved symbols, **and at runtime** both exes pass the S1 parse test and the `OSC 7501;?` probe/reply; `dumpbin /dependents` lists no `vcruntime140` (and only `ghostty-vt.dll` beyond system DLLs in DLL mode) | Static (Zig MSVC lib) fails → DLL mode (D16 default), rerun the same runtime test. Both fail → Windows VT work (M1.T6 onward on Windows) is blocked; stop and ask the user. |
| **S3** GPUI gate | D25 GPUI vs fallback; exact pin | `gpui = "=0.3.0"` + `gpui_platform = "=0.3.0"` with explicit `x11` and `wayland` features; on Windows native, Windows WARP (Hyper-V VM without GPU-PV), WSLg Wayland, WSLg X11 (`WAYLAND_DISPLAY=`), llvmpipe (`just wslg-soft`): each run logs compositor, selected adapter and wgpu backend, RSS and fps; renders the font fixture correctly; 0 app-owned timers idle unfocused and observed app wakeups ≤ 1/s (3 × 60 s); first frame p95 < 300 ms warm, no white flash; RSS ≤ 120 MB; full redraw 200×60 ≥ 30 fps (p5) on P2 (WARP, llvmpipe); dead keys (US-Intl, DE) and one CJK IME commit text on Windows and Wayland | First a small documented backend fix (feature flag or a patch logged in `PATCHES.md`), rerun. Else prototype winit + wgpu + glyphon on the **failing** configuration and rerun the gate there (it shares wgpu, so it may fail the same way). Only then user sign-off before any `M1.U*` work. |
| **S4** ConPTY | D20 bundled version | Through bundled `conpty\conpty.dll` + `conpty\x64\OpenConsole.exe` with pwsh 7: OSC 7, OSC 133 A/B/C/D, OSC 7501 and OSC 9 reach the reader; a raw-mode probe program's DA1, DSR and `OSC 7501;?` queries get exactly one reply each back through ConPTY (bidirectional round trip) within 2 s; inbox ConPTY result recorded | Try newer `Microsoft.Windows.Console.ConPTY` versions, rerun. None passes the round trip → Windows status implementation (M3.A1 on native Windows) is blocked; Windows terminals ship "status degraded"; ask the user. |
| **S5** WSL deploy, lifetime, detach | D7/D10 process flags, D54 deploy, D45 `/mnt/wslg` exclusion | Deploy into a **fresh, empty** home creates the versioned dir and `bin/`, verifies length + SHA-256, publishes, links; a deploy truncated mid-pipe publishes nothing and cleans its temp file, and the next run succeeds; an existing corrupt binary is replaced; a missing `bin/zookeepr` link is reconciled although the binary exists; `XDG_RUNTIME_DIR` under `/mnt/wslg` is rejected and the `$XDG_STATE_HOME` fallback is used; prototype `core connect` pump round-trips 1 GiB with 0 corrupt bytes at ≥ 50 MB/s and p95 small-message round trip ≤ 5 ms; **headless**: a daemon started from a standalone WSL shell with no GUI launches its Windows-side keeper via interop, every WSL window is closed, after ≥ 3 min (past the WSL idle timeout) the same PTY and process are alive; with interop off the result is `persistence:"degraded"`; **Windows chain**: a test GUI puts the bridge in a `KILL_ON_JOB_CLOSE \| BREAKAWAY_OK` job, the bridge spawns the daemon detached with explicit breakaway, the membership check shows the daemon outside the app's job, and closing the GUI leaves daemon, keeper and PTY alive — when launched from Explorer, Windows Terminal and VS Code; VM stops ≤ idle timeout + 15 s after the keeper exits; **Linux**: the production `systemd-run --user` transient-service invocation (allowlisted `--setenv`, instance-namespaced unit, default cgroup cleanup, no `KillMode=process`) starts the daemon in the right instance; two isolated `ZOOKEEPR_HOME`s run side by side with distinct units and sockets and a sentinel real home stays untouched; `setsid` without systemd also passes | Deploy/link/`/mnt/wslg` failures: fix the script, rerun. A launcher whose outer job denies breakaway: detect it, show "terminals won't survive closing <launcher>", and Explorer launch must still pass. Headless keeper impossible: ship `persistence:"degraded"` only with user sign-off (D7). `systemd-run` failure: `setsid` fallback reruns the gate. Pump below threshold: profile and rerun before M1.W3. |
| **S6** `uds_windows` | D45 Windows transport | Concurrent reader and writer threads on one socket round-trip 1 GiB without corruption; the socket path is < 108 UTF-8 bytes incl. the terminator, measured with a non-ASCII username (longest supported `%LOCALAPPDATA%` documented); `%LOCALAPPDATA%\zookeepr\run` and the socket are user-only (`icacls`); a second local user's connect is denied; works with Defender on | Named pipes with overlapped I/O, rerun the same gate (concurrency, ACL, second-user denial). |

Production-mirror measurements (repaint size/time of a 10k-line history and an alt-screen agent over the pipe; app memory with visible + LRU 2 mirrors) are **not** M0 gates; they run on the real implementation in M1.X2.

### Build/CI
- [ ] **M0.B1** Linux dev env (S): confirm `/etc/os-release` (Fedora Linux 45 WSL); rustup installed with `--default-toolchain 1.100.1 --profile minimal` (or `none` only once `rust-toolchain.toml` exists), then `. "$HOME/.cargo/env"` and the musl + msvc targets **before** any `cargo` use; Zig 0.17.x from the ziglang tarball (sha256 from `download/index.json`) into `~/.local/opt` (Fedora's packaged zig may be another minor); `dnf` packages from PLAN §Dev setup; then `cargo install --locked cargo-deny cargo-about cargo-xwin` — `zig version` and `cargo --version` print the pinned versions. [ar §10, RS-F11]
- [ ] **M0.B2** Windows dev env + preflight (S) ⟵ B4: `winget` installs of rustup (then `rustup toolchain install 1.100.1` with the msvc target on Windows), VS 2022 Build Tools (C++ workload + Windows SDK), PowerShell 7, Git, just; `just win-preflight` (run from WSL through `/mnt/c/Windows/System32/cmd.exe`) checks `cl.exe`, the Windows SDK, `fxc.exe`, `pwsh.exe`, Windows-side `cargo`/`rustc` versions and `just`, and prints what is missing. The Windows clone `C:\dev\zookeepr` is created only after the B3/B4 commit, fed by `git pull` from the WSL repo; never build on `\\wsl$` or `/mnt/c`. Zig on Windows only temporarily for the S2 static-lib try. [us §10, D17, RS-F11]
- [ ] **M0.B3** Workspace skeleton (S) ⟵ B1: root `Cargo.toml` (resolver 3, edition 2024, workspace lints, release `lto="fat"`, `codegen-units=1`, `strip=true`), `rust-toolchain.toml`, `rustfmt.toml` (max_width 120), `.cargo/config.toml` (`+crt-static` for msvc), `.gitignore` (`target/`, `third_party/`, `.dev-home/`), stub crates `crates/{ghostty-vt-sys,zookeepr-vt,zookeepr-proto,zookeepr,zookeepr-app}` — `cargo build --workspace` passes; committed. [ar, tc]
- [ ] **M0.B4** `justfile` (M) ⟵ B3: `fetch` (libghostty-vt 1.1.0 source + deps tarballs, Windows zip, ConPTY nupkg, all SHA-256 pinned into `third_party/`), `dev` (runs with `ZOOKEEPR_HOME=$PWD/.dev-home`), `build`, `test`, `lint`, `win` (syncs the Windows clone to the current WSL revision, builds the musl `zookeepr` in WSL and stages it as `linux/zookeepr`, then runs `build-win` on the Windows side and launches), `build-win` (Windows-side `just fetch` + MSVC build + staging into `%LOCALAPPDATA%\zookeepr-dev\`), `win-preflight`, `win-check` (`cargo xwin clippy` only), `wslg-soft` (llvmpipe run: `LIBGL_ALWAYS_SOFTWARE=1 VK_LOADER_DRIVERS_DISABLE='*'`), `bindgen`, `notices`, `notices-check`, `dist` — `just fetch` fails on a wrong hash; committed before any Windows clone. [ar, tc `fetch-conpty`, us dev tooling, RS-F11]
- [ ] **M0.B5** `ghostty-vt-sys` (M) ⟵ S1, S2: link-only `build.rs`; Linux runs `zig build -Demit-lib-vt -Dcpu=baseline -Doptimize=ReleaseFast` for glibc (app) and musl (`zookeepr`) into `OUT_DIR`, static linking mandatory on Linux only; Windows uses the mode chosen in S2; no network in `build.rs`, a clear "run `just fetch`" error; committed `bindings_linux.rs` / `bindings_windows.rs` from `just bindgen` (allowlist `ghostty_.*`, `Ghostty.*`, `GHOSTTY_.*`); CI fails on stale bindings — builds with no libclang installed, and the S1 parse test passes through the crate on both OSes. [tc, ar]
- [ ] **M0.B6** `ci.yml` (M) ⟵ B4, B5: deny job; `linux` job on `ubuntu-24.04` building inside a pinned Ubuntu 22.04 container (glibc 2.35 baseline); `smoke-22.04` job running the built binaries' `--version` in a clean `ubuntu:22.04` container (extended to `zookeepr-app --smoke` by M5.B4); `windows-2022` job; Zig setup on Linux; rust-cache keyed on Zig + ghostty versions; Actions pinned by SHA; boundary checks: `cargo tree -p zookeepr-app` contains no `zookeepr` crate, `zookeepr-proto` has no I/O, ghostty or `ureq` dependency, only `zookeepr-vt` depends on `ghostty-vt-sys` (D14) — a PR violating any check fails. Needs the GitHub repo (user action). [ar, tc, us, D18, RS-F16]
- [ ] **M0.B7** Licensing (S): `LICENSE` (Apache-2.0), `deny.toml`, `about.toml` + `about.hbs`, `licenses/` (libghostty-vt MIT, ConPTY MIT + NOTICE, Geist OFL, JetBrains Mono OFL, Symbols Nerd Font per B9), generated `THIRD-PARTY-NOTICES`; `just notices-check` fails when `Cargo.lock` changes without regeneration. [ar, D19]
- [ ] **M0.B8** Repo docs stub (S): `AGENTS.md` (crate boundaries, no tokio, deciding code separate from IO, platform code isolated, `ZOOKEEPR_HOME` in every test, never run a bare dev `zookeepr`), `CLAUDE.md` = `@AGENTS.md`, `CHANGELOG.md`. `PATCHES.md` is created at the repo root only when a vendored patch is needed (D25). [ar, us]
- [ ] **M0.B9** Fonts (S) ⟵ B7: clear the licence of the exact Symbols Nerd Font Mono file (≥ v3.5.1) and record it in `licenses/`; record upstream URLs + SHA-256 for Geist, JetBrains Mono regular + italic and the symbols font; build the font fixture (claude/codex/omp/pi/shell icons, powerline, box drawing, block, braille, PUA glyphs at 1- and 2-cell widths, 100/125/150/200 % scale) used by S3 and later by M1.U9; commit fonts to `assets/fonts/` only after both. [D28, RS-F21]

### Spikes (each ends with a `docs/spikes/*.md` verdict against its gate row)
- [ ] **M0.S1** (a) libghostty-vt 1.1.0 on Linux (M) ⟵ B4. Minimal hand-written FFI test bin: parse + cell read, 7501 callback and probe reply, continuation export across a split CSI/UTF-8 read; musl static check; record binary size, 100 MB parse throughput, musl malloc slowdown vs glibc.
- [ ] **M0.S2** (a) libghostty-vt on Windows (S) ⟵ B2, B4. Try 1: the official prebuilt `ghostty-vt.dll` + import lib linked by MSVC into both exes. Try 2: a Zig-built `x86_64-windows-msvc` static lib. Run the gate's runtime test on the chosen mode; record the choice in D16 and D55.
- [ ] **M0.S3** (b) GPUI 0.3.0 gate (M) ⟵ B3, B9. `#000` window, Geist text, static 200×60 JetBrains Mono grid, the B9 font fixture; per-platform log of compositor, adapter, backend, RSS, first-frame time, redraw fps, idle wakeups (`perf stat`/`pidstat -w`, Windows Performance Monitor).
- [ ] **M0.S4** (c) ConPTY (S) ⟵ B2, B4. Small Rust bin driving bundled ConPTY + pwsh; a raw-mode probe program (no echo, reads to protocol terminators under a deadline), later reused by M1.X1.
- [ ] **M0.S5** (d) WSL deploy, keepalive, detach (L) ⟵ S1, B2. Deploy over the `wsl.exe` pipe to `~/.local/share/zookeepr/core/<ver>-<hash8>/zookeepr` (mkdir both dirs, length + SHA-256, rename, reconcile link; fault injection by truncating the pipe and corrupting the binary); prototype `core connect` pump; headless CLI-launched daemon + interop keeper with all WSL windows closed; the actual GUI → jobbed bridge → detached daemon chain from Explorer, Windows Terminal and VS Code, with job-membership checks and outer-job breakaway detection; with and without systemd in the distro; production `systemd-run --user` invocation with two isolated homes; `/mnt/wslg` exclusion check; VM stop timing.
- [ ] **M0.S6** (e) `uds_windows` (S) ⟵ B2. Two-thread echo test, path-length check with a non-ASCII username, `icacls` on the dir and socket, second-user connect attempt.

---

## M1 — Core daemon + terminal

**Goal:** A persistent per-environment `zookeepr core serve` owns PTYs and the authoritative VT. `zookeepr-app` reaches every environment through a `zookeepr core connect` child and renders one terminal with a tab strip per environment (native and `wsl:<distro>`), inside a minimal plain-folder project, and terminals survive closing the window.

**Depends on:** M0 (every gate PASS, or a fallback that passed the same gate with user sign-off). Re-estimate M1 from M0's measurements before starting it.

**Exit criteria**
- Linux: `zookeepr project add --folder ~` (or the palette "Add project"), open `zookeepr-app`, select the project, new tab, run `top`, close the window. `zookeepr core status` reports 1 live terminal. Reopen: the same `top` screen and the scrollback are there.
- Windows: same with a pwsh tab (bundled ConPTY) and a `wsl:Ubuntu` bash tab; the native environment is reached through `zookeepr core connect` too. After closing the app, `wsl.exe -l --running` still lists Ubuntu (the WSL daemon's own keeper); reopen shows both tabs live.
- Close every tab and the app: within 60 s ± 5 s the daemon exits (`core.log` says idle exit; keeper and reporter connections don't count), and in WSL the keeper exits too.
- `kill -9` the daemon: the app shows the frozen, dimmed frame and the reconnect banner, autostarts a new daemon, and `core.json` classifies the start as `crash` (the unclean-start marker was committed before any recovery). Tab records (title, cwd, order) come back from `workspace.json` as stopped (auto-resume is M3).
- A raw-mode PTY probe program (M1.X1) sends DA1, DSR and `OSC 7501;?` and receives exactly one correct reply each before its deadline, both with no app attached and with the app attached (the mirror never answers).
- `cd /tmp` in bash, zsh, fish and pwsh updates the tab's cwd from OSC 7; an existing user `PROMPT_COMMAND`/precmd still runs.
- The PLAN performance budget rows for throughput, idle timers/wakeups, first frame and attach paint pass on Linux and Windows, measured by that table's method (`cat` 100 MB parses at ≥ 100 MB/s with the UI ≥ 30 fps; 0 app-owned timers and the observed-wakeup limits with 4 quiet terminals in app, daemon, bridge and keeper; first frame p95 < 300 ms warm). Results in `docs/perf.md`.
- An e2e test repeatedly overflows an attach stream while output continues, with escape and UTF-8 sequences split at every boundary; the mirror always equals the daemon screen after `PAINT_END`.
- An app built with protocol N+1 talks to the pinned protocol-N fixture daemon (M1.X5); a client with an unsupported protocol gets `refused` and the app shows "core update pending"; `core status`, `core stop` and `core restart` still work across the mismatch through the stable management envelope.

### Daemon
- [ ] **M1.D1** Paths + instance layout (M): one resolved instance layout from `ZOOKEEPR_HOME` or the platform dirs (XDG / `%APPDATA%` / `%LOCALAPPDATA%`) covering state, sockets, systemd unit name, WSL deploy dir, skill roots, reporter stamps and provider credential roots; isolated mode turns off real-home harness discovery and outbound usage calls unless explicitly enabled; the WSL-side instance root is a hash of the full normalized Windows path; socket per D45 (`$ZOOKEEPR_SOCKET` → `$XDG_RUNTIME_DIR/zookeepr/` if owned, 0700 and **not under `/mnt/wslg`** → owner-checked 0700 `$XDG_STATE_HOME/zookeepr/run/`; Windows `%LOCALAPPDATA%\zookeepr\run\core.sock`); socket path < 108 encoded bytes incl. the terminator, else a loud error — unit tests for each fallback. [ar, pw persistence, cd, D45, D52, RA-F18, RA-F22]
- [ ] **M1.D2** Logging (S): `tracing` to `core.log`, 5 MiB with one rotation, `ZOOKEEPR_LOG` filter, panic hook; the CLI logs to stderr only; `core connect` stderr goes to the app log. [ar]
- [ ] **M1.D3** Atomic store (M): write + fsync a temp file, copy the current file to `.bak` **without removing it**, then rename over (Unix, plus parent-dir fsync) or `ReplaceFileW` (Windows, handling its documented partial-failure states); cosmetic writes debounced 300–500 ms, resume-relevant writes synchronous; synchronous flush on exit; on load a **missing** or unparsable primary is recovered from `.bak`; quarantine to `.bad-<ts>` (never overwrite); `version` field + migration ladder — fault injection at each publication step (after temp write, after backup copy, mid-replace) incl. a missing primary with a valid `.bak`. [pw, ar, cd, D53, RA-F12]
- [ ] **M1.D4** `zookeepr-proto` (M): frame `[u32 stream][u8 kind][u32 len]` with the PLAN frame kinds (MSG/DATA/CREDIT/CLOSE/RESIZE/FOCUS, `PAINT_BEGIN`/`PAINT_END`, the ordered `SIZE_APPLIED` marker), 16 MiB payload cap, 64 KiB DATA chunks; `hello`/`welcome`/`refused` with `proto` + `build` + `features` + client role (`app`, `cli`, `keepalive`, `reporter`); a **stable management envelope** for `hello`, `core status` and `core stop/restart` that every protocol version accepts; request/response/event envelopes with `seq`, stable error kinds, the `input_rejected` event, long-operation op ids (`op.result`, `op.done`), opaque `p_`/`w_`/`t_` ids; no I/O deps — split/partial-frame, oversize and envelope-compat tests. [cd §Protocol, tc wire, ar codec, ag proto, D11, D46, RA-F2, RA-F6]
- [ ] **M1.D5** Client + launcher in `zookeepr::ipc` (L) ⟵ D1, D4, S5, S6: connect; on ENOENT/ECONNREFUSED take `spawn.lock` (15 s), retry, ensure the versioned copy `…/zookeepr/core/<ver>-<hash8>/` (tmp + rename, idempotent, GC keeping the newest two), spawn `core serve` detached, wait ≤ 15 s; reconnect backoff 0/1/2/5/10/30 s, max 5 per 60 s. Windows: detached with explicit `CREATE_BREAKAWAY_FROM_JOB`, job membership checked after launch, membership in the app's kill job never accepted. Linux: `systemd-run --user` transient service with an allowlisted `--setenv` bootstrap env (instance paths, env id) and an instance-namespaced unit name, default cgroup cleanup (no `KillMode=process`); `setsid` without systemd. Endpoint resolution, autostart and launcher exist only here; the app has no socket code — two clients racing start exactly one daemon; two isolated homes start two units. [cd, D10, D11, D14, RA-F3, RA-F4, RA-F11]
- [ ] **M1.D6** `zookeepr core serve` skeleton (M) ⟵ D3, D4: `core.lock` via `File::try_lock` (busy → exit 0); only the lock holder unlinks a stale socket; owner-only bind; `SO_PEERCRED` uid check; accept thread + reader/writer per client; stream-0 dispatch; events with monotonic `seq`; a client whose outbound queue passes 8 MiB is shut down (socket shutdown unblocks stuck writers) and resubscribes. [cd, D45, RA-F20]
- [ ] **M1.D7** Start classification + records (M) ⟵ D6: read the previous state first, classify `clean`/`reboot`/`crash`/`crash_loop` (≥ 3 unclean in 5 min), and **synchronously** commit the unclean-start marker and crash-window history **before any recovery spawn**; boot id from `/proc/sys/kernel/random/boot_id` on Linux and a stable Windows boot identifier (no `GetTickCount64` arithmetic), with the rolling crash window independent of boot-id equality; terminal records (id, order, kind `shell|agent|command`, argv, start cwd, last cwd, size, state, exit) in `workspace.json`, lifecycle changes that affect resume eligibility (exit, close, stop) committed synchronously; persisted Running/Pending/Backoff states reconciled explicitly on start — tests: repeated immediate startup crashes reach safe mode on the third; a normal exit followed immediately by daemon death is not treated as lost. [cd, D10, D41, RA-F5]
- [ ] **M1.D8** Lifecycle (S) ⟵ D6: idle exit after 60 s with 0 live terminals and 0 clients, where `keepalive` and `reporter` roles don't count; timer thread sleeping to the next deadline; `core stop` (terminals Stopped, no resume), `core restart` (terminals Lost, clean exit, client respawns) and `core status`; SIGTERM = resumable planned shutdown (terminals Lost → auto-resume), not `core stop`. [cd, D10, D44]
- [ ] **M1.D9** Settings, display, app routing (M) ⟵ D6: `core.settings` with the daemon-relevant keys of PLAN's `config.toml` sketch (shell, shell integration, scrollback, `[resume]`, `[worktrees]`, `[agents]`, `[skills]`, `[usage]` incl. `usage.notice_shown`) plus `envs_known`; `display.set` (fg/bg/cursor colour, palette, cell px, grid) cached in `core.json` for answers while no app is attached; `app.view {visible, focused, selected_project?, visible_terminal?}` scoped to the app connection and cleared on disconnect; `app.activate` and `focus_requested {env, project?, worktree?, terminal?}` routed through the native core to the attached app and dropped (`shown:false`) when none is attached, never replayed later. [cd, D9, D44, RA-F16, RS-F5]
- [ ] **M1.D10** Internal subprocess runner (S) ⟵ D6: `{argv, cwd, stdin, timeout}` → capped `{code, stdout, stderr}` on a 2-thread worker pool with a global semaphore; kill on timeout; `CREATE_NO_WINDOW` on Windows. Daemon-internal only (no wire method) — used by git (M2), `wslpath` and usage (M4). [pw EnvExec, tc PtyHost::exec, D15, D32]
- [ ] **M1.D11** Minimal workspace model (S) ⟵ D3, D4: plain-folder projects (`project.add` with `--folder`, `project.list`, `project.remove`, `project.update`), each with its single implicit worktree, owning terminal tab records; `(env, root)` dedupe; stable user order; `upsert`/`remove` events; persisted in `workspace.json`; wire types in `zookeepr-proto`. M2.D1 extends it with git projects. [pw model, D31, D37, RS-F15]

### Terminal (PTY + VT)
- [ ] **M1.T1** `zookeepr-vt` core (M) ⟵ B5: safe new/free/resize/write; options: scrollback 10,000 lines / 8 MiB, kitty graphics off, mode 2027, palette, **continuation tracking enabled before the first PTY write**; every callback routed into a `Hooks` struct (write-PTY replies, title, bell, OSC 7, OSC 133, OSC 7501 program status, OSC 9/777, a bounded unknown-OSC hook for OSC 7577); OSC 52 clipboard writes are ignored (D44); mode 9001 is read from Ghostty, never from a separate scanner. The only crate with `unsafe` FFI. [tc term::vt, D23, D46, RA-F24]
- [ ] **M1.T2** Render path (M) ⟵ T1: RenderState + row/cell iterators → `Frame`; row cache keyed by row id; cursor and colours; render-hold with a 1 s cap. [tc]
- [ ] **M1.T3** Input encoders (M) ⟵ T1: key encoder (kitty, legacy, modifyOtherKeys via `setopt_from_terminal`, then the win32-input option reapplied from mode 9001 because `setopt_from_terminal` resets it), mouse encoder with pixel geometry, focus encode, paste encode with the safety check. [tc, RA-F24]
- [ ] **M1.T4** Text (M) ⟵ T1: `read_text(last_n)`, selection gestures + `selection_format_alloc`, select-all, viewport scroll + scrollbar. [tc]
- [ ] **M1.T5** Unix PTY via `rustix` (M): openpt/grantpt/unlockpt, IUTF8, setsid + TIOCSCTTY, resize, `tcgetpgrp` + `/proc` comm/cmdline/cwd; one descriptor model: nonblocking master with reader and writer each blocking in `poll` on the master plus a cancel pipe (no busy retry, no `WouldBlock` disconnects); direct-child exit reaped with `waitpid` independently of PTY EOF, then a bounded final-output drain and close; `killpg` HUP → KILL after 500 ms (the weaker non-systemd cleanup guarantee is documented) — real-PTY tests: `sh -c 'printf hi; exit 3'`; an idle terminal stays connected with 0 wakeups; a blocked write is cancellable; `sh -c 'sleep 30 & exit 0'` (background descendant holding the slave) reports exit within 1 s. [tc, ar, cd, D20, RA-F10, RA-F11]
- [ ] **M1.T6** Windows ConPTY via `windows-sys` (L) ⟵ S4: load `conpty\conpty.dll` by absolute path from the versioned dir (`OpenConsole.exe` at `conpty\x64\`), fall back to kernel32 with the `conpty_inbox` warning ("status degraded"); flags 0; kill-on-close Job Object for all children; suspended start; PATHEXT + `.cmd` via `cmd.exe /d /s /c` with BatBadBut-safe escaping; env block with a registry env refresh; waiter thread with close-while-draining; Ctrl+C as `0x03`; job-based foreground heuristic — test: `cmd /c echo` via the bundled ConPTY. [tc, ar, cd, D10, D20]
- [ ] **M1.T7** Terminal session in the daemon (M) ⟵ T1, T5|T6: reader thread (64 KiB buffer, 128 KiB stack) parses into that terminal's VT under a short mutex; writer thread with an 8 MiB bounded queue that reserves room for protocol replies independently; logical input (paste, `terminal send`) admitted all-or-nothing up to the size cap, raw input over the cap rejected whole with the `input_rejected` event (never a partial paste, never silently dropped); exit keeps the final screen and the code. [tc session, cd §Threading, ar TermSink, `_conflicts.md` C30, D15, D46, RA-F20]
- [ ] **M1.T8** VT → events (M) ⟵ T7, D6: replies go to the PTY even with no client; title, cwd (OSC 7, `/proc` fallback on demand), OSC 133 marks, bell, OSC 9/777 become events, coalesced to ≤ 4 Hz per field; `activity` ≤ 1 Hz per terminal. [cd]
- [ ] **M1.T9** Attach + ordered repaint (L) ⟵ T8: `terminal.attach` → `PAINT_BEGIN`, paint (port of Herdr `paint_with_reflow`, Apache-2.0 attribution, mode 9001 from Ghostty), the parser continuation captured at the same byte boundary and appended last, `PAINT_END`, then live DATA; the mirror is replaced fresh and input is held until `PAINT_END`; a recovery repaint has no history; one repaint outstanding, not counted toward the 4 MiB live-backlog limit; if no continuation is available, wait for a recoverable boundary instead of forwarding an orphaned suffix; 1 MiB credit window (paint bytes not credited); CLOSE reasons `exited`/`lost`/`killed`/`superseded`; detach = CLOSE — tests: split UTF-8, CSI and OSC at the attach boundary, alt-screen transitions, recovery after overflow. [cd, D8, D23, D46, RA-F1, RA-F2]
- [ ] **M1.T10** Resize ownership (S) ⟵ T9: only the active GUI attachment sets size; hidden and headless terminals keep their last valid geometry; CLI reads never resize; a resize is serialized with VT writes and followed by the ordered `SIZE_APPLIED` marker before any post-resize DATA, and the mirror resizes at the marker; a stale attachment is superseded on reconnect — test: resize with output queued in both directions keeps mirror and daemon screens equal. [D46, RA-F9]
- [ ] **M1.T11** Spawn plan (S) ⟵ T7: default shell (pwsh 7 → Windows PowerShell; Unix login shell), env from D22 (`TERM`, `COLORTERM`, `TERM_PROGRAM=zookeepr`, `TERM_PROGRAM_VERSION`, `ZOOKEEPR_TERMINAL_ID`, `ZOOKEEPR_ENV`, `ZOOKEEPR_SOCKET`, `ZOOKEEPR_BIN_DIR` prepended to PATH), strip list (`TERM_PROGRAM*`, `TMUX`, `WT_SESSION`, `VTE_VERSION`, `KITTY_*`, `GHOSTTY_*`), login vs non-login. [tc term::env, ar inject, D22, D24]
- [ ] **M1.T12** Shell integration (M) ⟵ T11: scripts for bash, zsh, fish, pwsh (OSC 7 + OSC 133) and a cmd `PROMPT` with cwd; they chain existing hooks; written under the versioned core data dir (not a cache dir); per-environment opt-out (`[shell_integration]`). [tc, D21]
- [ ] **M1.T13** Windows app-side job hygiene (S): the app's bridge job is `KILL_ON_JOB_CLOSE | BREAKAWAY_OK` and holds only `core connect` bridges and disposable helpers; persistent children (daemon, keeper) are launched by `zookeepr::ipc` with explicit breakaway (M1.D5); one `CREATE_NO_WINDOW` helper for every non-PTY child (never combined with `DETACHED_PROCESS`, which ignores it). [tc, D10, RA-F3]

### Environments / WSL
- [ ] **M1.W1** WSL discovery (S): registry `Lxss` (no process spawn) incl. registration GUIDs, `wsl.exe -l -q` UTF-16 fallback, `docker-desktop*` filter, default distro, running/stopped state, WSL-absent detection — discovery never boots a distro. [tc, pw, ar, D37]
- [ ] **M1.W2** WSL deploy (M) ⟵ S5, D5: pipe the bundled `linux/zookeepr` into `~/.local/share/zookeepr/core/<ver>-<hash8>/zookeepr` (under the instance root when `ZOOKEEPR_HOME` is set): mkdir the versioned dir **and** `~/.local/share/zookeepr/bin`, verify byte length and SHA-256 before publishing the temp file (chmod 755, rename), delete temp files on failure, and **always** reconcile the `bin/zookeepr` link even when the binary exists; GC keeps the newest two — tests: empty home, truncated pipe, existing corrupt executable, missing link repair; a second app start does not redeploy. [cd, tc, ar, D54, RA-F7, RS-F1]
- [ ] **M1.W3** `zookeepr core connect` bridge (M) ⟵ D5 (WSL path also ⟵ W2): stdio ⇄ socket pump with autostart, used for **every** environment (native directly, WSL via `wsl.exe -d <distro> --exec …`); EOF on either end shuts down both directions, closes inherited handles and exits; the app waits up to 45 s for `welcome` and shows "starting WSL…"; errors as one JSON line on stderr. [cd, D7, D14, D46, RA-F20]
- [ ] **M1.W4** Daemon-owned keeper (M) ⟵ W3, D8: the WSL daemon itself launches one hidden Windows-side `wsl.exe -d <distro> --exec … core keepalive` through interop (detached on the Windows side) before it reports any terminal as durable, whether started by the app or the CLI; the keeper connects with role `keepalive` and exits on daemon EOF; interop unavailable → results carry `persistence:"degraded"` and the environment shows it; a launcher whose job denies breakaway produces "terminals won't survive closing <launcher>". [cd, D7, RA-F8, RS-F2]
- [ ] **M1.W5** Path helpers (S): Linux ⇄ `\\wsl.localhost`/`\\wsl$`/`\\?\UNC`, drive ⇄ automount root, refusal rules; port Herdr `wsl.rs`/`guest_path` tests with Apache-2.0 attribution. [tc, pw]
- [ ] **M1.W6** Environment probe (S) ⟵ D6: once per daemon start: home, shell, login-shell PATH, automount root; git path/version lazily — no periodic probing, no login shell on hot paths. [tc, pw, OA-D13]

### UI
- [ ] **M1.U1** `fonts.rs` (S) ⟵ S3, B9: embed Geist, JetBrains Mono regular + italic, Symbols Nerd Font Mono ≥ v3.5.1 with licence texts; `ttf-parser` metrics and PUA lookup; a debug-build assert that `cod-claude`/`cod-openai` exist. [us, ul, D28]
- [ ] **M1.U2** `theme.rs` (S): OLED tokens (true `#000`, 1 px hairlines, hover/cursor split), state colours + glyphs from D27, terminal palette `zookeepr-oled`, `[theme]` hex overrides. [us, ul, D27]
- [ ] **M1.U3** Window bootstrap (S) ⟵ U1, U2: black first frame on Windows and Linux; window bounds persisted in `ui.json`. [us]
- [ ] **M1.U4** Root layout (M) ⟵ U3: top row (env cell | tab strip | caption) + sidebar column + terminal; sidebar drag 200–360 px, persisted width, auto 208 px below 1024 px, hidden below 720 px; no right panel (D26). [ul, us]
- [ ] **M1.U5** Titlebar (M) ⟵ U4: on Windows the tab strip is the caption (46×32 buttons, Snap Layouts control areas, drag regions in gaps; port Herdr `titlebar.rs`); Linux requests SSD and falls back to CSD with buttons and edge resize. [ul, us]
- [ ] **M1.U6** `sprites.rs` port from Herdr (S): box-drawing, block, braille, powerline; header "Derived from herdr-app …, Apache-2.0; modified". [us, D28]
- [ ] **M1.U7** `grid_paint.rs` (L) ⟵ T2, U6: port `RowOp`, `row_ops`, `keep_rows`, `paint_grid` without bidi/links/images/search; device-pixel snapping; cursor styles (no blink); scroll indicator. [us]
- [ ] **M1.U8** Cell metrics (M) ⟵ U1: ascent, descent, advance, underline from the bundled fonts; line-height multiplier; zoom via Ctrl+wheel and palette (no zoom chords). [us, ul]
- [ ] **M1.U9** Nerd Font icon fitting into 1 or 2 cells (S) ⟵ U1, U7: the M0.B9 font fixture becomes a regression check at 100/125/150/200 % scale. [us, RS-F21]
- [ ] **M1.U10** `terminal_view.rs` (L) ⟵ T3, T4, U7: focus, keys → encoder, mouse/scroll → encoder, selection + copy, bracketed paste, IME preedit via `EntityInputHandler`, visible-only painting, 6 ms drain pacing. [us]
- [ ] **M1.U11** Dead-key / IME matrix (M) ⟵ U10: US-Intl, DE and one CJK IME on Windows, X11 and Wayland/WSLg; vendor-patch only if broken (then log it in the root `PATCHES.md`). [us]
- [ ] **M1.U12** Attach manager (M) ⟵ W3, T9, T10: one `zookeepr core connect` child per environment (native included), attach only the visible tab plus an LRU of 2, free mirrors on detach, resize only from the active attachment; the app mirror never answers queries. [cd, D8, D14, RS-F15]
- [ ] **M1.U13** Tab strip (M) ⟵ U4: content-sized tabs 88–200 px; title sanitization (OSC title, spinner strip, rename); close slot; `+` chooser (shell in M1); horizontal scroll keeping the active tab in view with a `+N` chip; drag reorder persisted via `terminal.update`. [ul]
- [ ] **M1.U14** Close semantics (M) ⟵ U13, U19: `tab.close` (`Ctrl+Shift+W`) kills via the daemon with a confirmation when a foreground child runs; exit 0 closes the tab, non-zero keeps `[exited N]`; closing the window detaches; palette action "Quit and stop all terminals" stops every core. [ul, D12, RS-F15]
- [ ] **M1.U15** Connection states (M) ⟵ U12: frozen dimmed frames, input gated, reconnect banner, backoff + spawn-if-absent (through `core connect`), full resync on reattach, "core not running" fallback, `persistence:"degraded"` marker. [ul, cd, D7]
- [ ] **M1.U16** Environment segmented control (S) ⟵ W1: icons/labels, stopped/starting states, icon-only and `▾ n` overflow, hidden with one environment, `[`/`]` when the sidebar has focus. [ul, D26]
- [ ] **M1.U17** Environment chooser + stopped-distro row (S) ⟵ U16, U19: palette `Environment: <name>` entries (moved here from M2.U2); notice row + palette confirmation → start distro; audit that no UI path runs `wsl.exe` or touches UNC paths for a stopped distro. [ul, D37, RS-F15]
- [ ] **M1.U18** `text_input.rs` (M): single-line input with IME, selection, clipboard (from the gpui `input` example). [us]
- [ ] **M1.U19** Palette core + action registry (M) ⟵ U18: `palette.rs` actions and confirmation modes with a fuzzy scorer; `actions.rs` registry whose ids equal CLI method names where both exist; the default keymap is PLAN §Keybindings (canonical); `[keys]` rebinding / `"none"`; a "Send next chord to terminal" action (`terminal.send_next_chord`) for harness collisions (e.g. Pi's `Ctrl+Shift+P`/`O` on Linux); root dispatcher (palette → global → focused list → terminal); only `Ctrl+Shift+<key>`, `Ctrl+Tab` (MRU) and `Alt+<digit>` are global (D29). [us, ul, RS-F20]
- [ ] **M1.U20** `config.toml` (S): commented defaults template on first run, serde defaults, unknown keys warn, reload on focus and via "Reload config", "Open config" and "Open logs folder" actions; sections and keys exactly as PLAN's sketch (`[terminal]`, `[shell]`, `[shell_integration]`, `[environments]`, `[worktrees]`, `[resume]`, `[agents]`, `[skills]`, `[notify]`, `[usage]`, `[ui]`, `[theme]`, `[keys]`, `[log]`). [ar, pw, D52]
- [ ] **M1.U21** App single instance + activation (S) ⟵ D9, U12: `app.lock` in the app state dir; a second launch sends `app.activate` through the native core, the running app focuses its window, the second process exits; the app handles `focus_requested` and pushes `app.view` on focus/visibility/selection changes. [ar, D9, D44, RA-F16]
- [ ] **M1.U22** Minimal project list (S) ⟵ D11, U4: flat sidebar list of plain-folder projects, selection, palette "Add project" path prompt (`Ctrl+Shift+O`); tabs belong to the selected project. Grows into the PROJECTS tree in M2.U1. [RS-F15]

### CLI
- [ ] **M1.C1** CLI skeleton (M) ⟵ D5: clap derive, `zookeepr <noun> <verb>`, JSON envelope `{ok:true,result}` / `{ok:false,error:{code,message,hint?}}`, exit codes 0/1/2/3, socket permission errors mapped to `sandbox_denied` (hint: rerun with escalated permissions) and no daemon to `unavailable`, `--version`, caller context from `ZOOKEEPR_SOCKET`/`ZOOKEEPR_TERMINAL_ID`; per-method deadlines from PLAN (10 s default, overrides covering each long operation's full bounded execution); long operations return an op id first, and a CLI deadline exits with `timeout` plus the op id in `hint` (fetchable via `op.result`) instead of inviting a blind retry; `core serve|connect|keepalive|stop|restart [--if-idle]|status` over the management envelope — `zookeepr core status` with no daemon returns exactly `{"ok":true,"result":{"running":false}}`, exit 0, without autostarting. [ag, ar, D43, D44, RS-F6, RS-F7]
- [ ] **M1.C2** `project add|list|remove` for plain folders (S) ⟵ C1, D11: `--folder`, `--name`, `--focus` per PLAN's command table; git projects arrive in M2.C1. [RS-F15]

### Tests / perf
- [ ] **M1.X1** Real-PTY integration tests (M) ⟵ T5, T6, T9: Linux and Windows (bundled ConPTY) spawn/resize/kill/exit-code; daemon ↔ client over a real socket in a temp `ZOOKEEPR_HOME`; the raw-mode probe program (disables canonical mode and echo, writes DA1, DSR and `OSC 7501;?`, reads each reply to its protocol terminator under a deadline, asserts exactly one valid reply — DA1 = `CSI ? 62 ; 22 c`) run detached and attached; an OSC 52 write produces no clipboard event. [ar, RA-F23, RS-F15]
- [ ] **M1.X2** Benchmarks and passthrough checks (M) ⟵ U10, U12, W4: the PLAN budget rows that exist by M1 (`cat` 100 MB on Linux, Windows native inbox vs bundled, WSL; idle wakeups; first frame; attach paint of a 10k-line history and an alt-screen agent natively and over `wsl.exe`; RSS of app with visible + LRU 2 mirrors, daemon, `core connect` and keeper, separately and together); OSC 7/133/7501/9 through ConPTY (pwsh) and in WSL (bash); Windows interop from WSL children; Shift+Enter in Claude Code and Codex in all three environments; keymap collisions for Claude, Codex, Pi and omp (global chords, `Ctrl+Tab` MRU, `Alt+<digit>` vs readline, multiline input, "Send next chord to terminal") — numbers in `docs/perf.md`. [tc, RS-F12, RS-F20]
- [ ] **M1.X3** Isolation sentinel test (S) ⟵ D1, D5, W2: with sentinel real-home dirs (`~/.claude`, `~/.agents`, credential files, XDG dirs) made read-only and fingerprinted, a full daemon + CLI + deploy run under a temp `ZOOKEEPR_HOME` changes nothing outside it; two homes with the same basename map to different WSL instance roots and units. [D52, RA-F18, RS-F17]
- [ ] **M1.X4** Protocol e2e (M) ⟵ T9, T10, W3: repeated stream overflow while output continues with split sequences (exit criterion); resize with queued output; all-or-nothing logical input and `input_rejected`; bridge EOF semantics with a slow reader, XOFF from the program, a large paste, and abrupt GUI death (bridge exits, client count drops, idle exit still happens). [D46, RA-F1, RA-F2, RA-F9, RA-F20]
- [ ] **M1.X5** Protocol compat fixture (S) ⟵ D4: a pinned earlier-protocol daemon fixture (a tagged build of M1's first protocol) used by the CI `compat` job until a previous release exists; checks N−1 handshake, `refused`, and the management envelope. [D11, RS-F15]

---

## M2 — Projects & worktrees

**Goal:** Each daemon owns its environment's git projects and worktrees through the `git` CLI; the sidebar shows them; worktrees are created and removed safely from the palette and the CLI.

**Depends on:** M1.

**Exit criteria**
- `zookeepr project add ~/src/app` in WSL: the sidebar shows `app` with its main checkout and every linked worktree from `git worktree list --porcelain`, each with branch, dirty `*` and `↑n ↓m`.
- Palette "New worktree" `feat/login` creates `~/src/app.worktrees/feat-login` from `origin/main` after a best-effort fetch (≤ 10 s; works offline); `git config branch.feat/login.base` = `main`; files matched by `.worktreeinclude` and ignored (e.g. `.env`) are copied.
- A repo with `.zookeepr.toml` `setup = "pnpm install"` asks for approval once; the `setup` tab runs; a second worktree doesn't ask; editing `setup` asks again. `zookeepr worktree create` from the CLI never blocks: unapproved setup returns `setup:"needs_approval"` and a durable `PendingSetup` record shows in the app on reconnect.
- `zookeepr worktree remove` refuses the main checkout, a locked worktree, the caller's own worktree, and a dirty worktree without `--force`; it closes the worktree's tabs, waits for exit, keeps the branch; `--delete-branch` uses `git branch -d`. A slow teardown completes without a CLI timeout.
- Terminals in two worktrees get distinct `ZOOKEEPR_PORT` blocks ≥ 20000, plus `ZOOKEEPR_ROOT_PATH`, `ZOOKEEPR_WORKTREE_PATH`, `ZOOKEEPR_WORKTREE_NAME`.
- Projects and worktrees can be reordered from the keyboard; the order survives restart.
- With the window unfocused for 10 min, no `git` process starts (checked in `core.log`).
- A native Windows repo on `C:` works with `git.exe` and no console window flashes.
- Two WSL distros get separate `envs/wsl-<hash8>.json` snapshots; renaming or unregistering a distro neither collides nor leaves a stale entry shown as live.

### Daemon / model
- [ ] **M2.D1** Workspace model, git (M) ⟵ M1.D11: extend the M1 model with git projects (main checkout), Worktree records and `PendingSetup` records (see P4); same-physical-path guard; user-defined stable order for projects and worktrees; CRUD + `upsert`/`remove` events; all wire types in `zookeepr-proto`. [pw model, cd, D31, D44]
- [ ] **M2.D2** App view state + env snapshots (M) ⟵ D1: per-environment selection (project/worktree/tab) in `ui.json`; cached last snapshot per environment in `envs/native.json` / `envs/wsl-<hash8 of registration GUID, else of name>.json` storing the logical id `wsl:<distro>` and last-known name inside; the known-environment list pushed as `envs_known` for `env list`; connect to an environment lazily on selection — tests: two distros, distro rename, unregister and re-register. [cd, D9, D52, RA-F22, RS-F3]

### Git
- [ ] **M2.G1** Porcelain parsers with fixtures (M): `worktree list --porcelain` (newline and `-z`), `status --porcelain=v2 --branch -z`, `for-each-ref` NUL format, `rev-list --left-right --count`, RS-separated batch output. [pw]
- [ ] **M2.G2** Project resolution (M) ⟵ G1, D1: main checkout (a path inside a linked worktree resolves to main), plain-folder fallback, unique display names. Bare-repository layouts are deferred. [pw, D37]
- [ ] **M2.G3** Worktree listing (S) ⟵ G2: always re-read from git; drop vanished, add new; main first, then user order. [pw, D26, D31]
- [ ] **M2.G4** Status refresh (M) ⟵ G1: one batched script per project on Linux/WSL, per-worktree calls on Windows, through the internal runner (M1.D10); `--no-optional-locks`; single-flight per project with one pending rerun; auto-downgrade to `-uno` on slow repos. [pw, D32]
- [ ] **M2.G5** Refresh triggers (S) ⟵ G4: OSC 133 D, OSC 7, agent state changes, mutations, window focus (from `app.view`); 60 s fallback for the active project only while focused; no fs watchers. [pw, D36]
- [ ] **M2.G6** Git integration tests with real `git` in temp repos (M) ⟵ G2: add/list/remove worktrees, dirty, locked, detached HEAD. [ar §11]

### Projects / worktrees
- [ ] **M2.P1** Worktree create (M) ⟵ G3: slug and branch rules (Windows device names escaped in the native env), sibling `<repo-parent>/<repo>.worktrees/<slug>` or `worktrees.root_override`, no branch prefix; best-effort `git fetch --no-tags origin <default>` (`worktrees.fetch_timeout_s` = 10, `worktrees.fetch_before_create`); base = `.zookeepr.toml base` → `origin/<default>` → local default → `HEAD`; reuse an existing local or remote branch; write `branch.<b>.base`; idempotent; per-project mutex. [pw G8–G11, OA-D1, OA-D5, D33]
- [ ] **M2.P2** `.worktreeinclude` (S) ⟵ P1: gitignore syntax; copy files that match and are ignored (`ls-files --others --ignored --exclude-from` ∩ `--exclude-standard`, `--directory`), copied inside the environment; measure a repo with a big `node_modules`. [OA-D2, D34]
- [ ] **M2.P3** `.zookeepr.toml` (S): keys `base`, `setup`, `teardown`, `setup_windows`, `teardown_windows` (the `_windows` keys only in the native Windows env); read from the main checkout. [pw, OA-D2, D34]
- [ ] **M2.P4** Setup/teardown + `PendingSetup` (L) ⟵ P1, P3: SHA-256 approval stored per project, asked once via the palette; a durable `PendingSetup` record in `workspace.json` keyed by worktree, holding the command hash and (from M3.A12) the agent launch intent, with states `needs_approval` → `setup_running` → `setup_failed` | `agent_pending` → `completed`; it survives idle exit, is included in the `events.subscribe` snapshot, is revalidated against the current hash before running, and is consumed exactly once (a crash never silently re-runs setup); approving the hash for the project is shared, running is per record (`worktree.approve_setup {worktree, sha256}`, `worktree.cancel_setup {worktree}`); CLI callers get `setup:"needs_approval"` and never block; `--skip-setup` skips it; setup runs in a visible tab titled `setup`; teardown runs before removal and on failure shows its tab plus "Remove anyway". [pw, OA-D4, D34, D44, RA-F15, RS-F4]
- [ ] **M2.P5** Ports + worktree env (S) ⟵ D1: lowest free 10-port block ≥ 20000 per worktree, persisted in `workspace.json`, freed on removal; `ZOOKEEPR_ROOT_PATH`, `ZOOKEEPR_WORKTREE_PATH`, `ZOOKEEPR_WORKTREE_NAME`, `ZOOKEEPR_PORT` in every terminal and script of the worktree (Linux paths in WSL). [OA-D3, D22]
- [ ] **M2.P6** Worktree remove + prune (M) ⟵ G3, P4: guards (main, locked, `caller_inside`, dirty without `--force`), unpushed warning, teardown, close terminals and wait ≤ 10 s, `git worktree remove`, branch kept unless `--delete-branch` (safe `-d`), `leftover_path` reported; pending `PendingSetup` cancelled; returns an op id and the CLI deadline covers the whole bounded removal; `prune` runs `git worktree prune` only on request — test: slow teardown with an injected clock. [pw G12–G16, D35, RS-F7]
- [ ] **M2.P7** Project add/remove, git (S) ⟵ G2: environment from flag, UNC path (GUI selection only), caller's `ZOOKEEPR_ENV` or the selection; remove forgets the project and deletes nothing on disk. [pw §7]

### UI
- [ ] **M2.U1** PROJECTS tree (M) ⟵ D1, M1.U22: `uniform_list` project/worktree rows with branch, `*`, `↑↓`; collapse; `▌` selection vs cursor vs hover; ↑/↓/←/→/Enter/Esc keyboard nav; `Delete` → remove confirmation; reorder action for projects and worktrees (`project.move_up/move_down`, `worktree.move_up/move_down`: list-focused keys + palette, persisted in `workspace.json`); `worktree.next/prev` (`Ctrl+Shift+]`/`[`), `sidebar.focus` (`Ctrl+Shift+E`). [ul, us, D26, RS-F19]
- [ ] **M2.U2** Palette modes (M) ⟵ M1.U19: jump (env › project › worktree › tab), prompts (new worktree name/base, add project path with completion via `fs.complete`, rename tab), new-tab chooser. [ul, us]
- [ ] **M2.U3** Flows (M) ⟵ U1, U2, P1, P4, P6: add project (`Ctrl+Shift+O`), new worktree (`Ctrl+Shift+N`) with a pending row and the chooser after create, remove worktree/project, approve setup (command + SHA-256 shown) for each pending record on reconnect; "Open in Explorer" via `wslpath -w`. [ul, pw]

### CLI
- [ ] **M2.C1** Project/worktree verbs (M) ⟵ P1, P4, P6, P7: `env list` (own environment plus `envs_known`), `project add|list|remove` (git and folder), `worktree list|current|create|remove|prune` with the JSON shapes and error codes of **PLAN's command table** (incl. `--skip-setup`, `setup:"needs_approval"`); selectors are an id or a unique name/branch/path; caller environment only. [pw, ag, D44, RS-F6]

---

## M3 — Agents

**Goal:** Agents launched in any environment report status via OSC 7501, auto-resume after daemon loss, surface attention in the sidebar and window, and can drive zookeepr through the `zookeepr` CLI and its skill.

**Depends on:** M2.

**Exit criteria**
- For each harness (`claude`, `codex`, `pi`, `omp`) × environment (Linux, `wsl:<distro>`, Windows native): `zookeepr agent spawn <harness> --worktree <w> --prompt "…"` opens a tab with the harness icon, without stealing focus. The status goes working (amber `●`) → blocked (coral `!`) on a permission prompt → working → done (blue `✓`) at turn end; an interrupted run shows idle, never done. Versions and results go in `docs/harness-matrix.md`.
- With the window unfocused, a newly blocked agent sets the title to `(1) zookeepr` and flashes the taskbar (X11 urgency / xdg-activation on Linux) exactly once.
- `kill -9` the daemon while a Claude agent works: after reconnect the tab shows `↻ (resuming)` and runs `claude --resume <uuid>`; shells return in their last cwd; a `npm run dev` tab returns as a shell with "previous command … not re-run". A resumed agent the user quits cleanly is not retried. Three crashes within 5 min → safe-mode banner, nothing resumes until "Resume all" (or `zookeepr agent resume --all`).
- `zookeepr agent wait <t> --until turn-end` returns within 1 s of the completion transition with its reason (`done`, `error`, `interrupted`, `blocked`, `exited`), does not return on `working → blocked` alone, and returns `timed_out:true` after 110 s.
- With the app closed, `zookeepr agent spawn claude --cwd .` from a WSL shell autostarts the daemon and its keeper; every WSL window is closed for ≥ 3 min; the agent is still running and its tab is there when the app opens.
- Two worktrees created from the CLI with `--agent` and unapproved setup: the app is closed, the daemon idle-exits, the app is relaunched and both are approved; each setup runs exactly once and each agent starts only after its setup exits 0.
- Inside a managed terminal, `zookeepr skill` prints the guide; `~/.claude/skills/zookeepr/SKILL.md` and `~/.agents/skills/zookeepr/SKILL.md` exist with the marker in every environment (under the instance skill roots when `ZOOKEEPR_HOME` is set); with the opt-out set, both disappear.

### Agents (daemon)
- [ ] **M3.A1** Status store (M): register program-status per terminal; answer the `OSC 7501;?` probe; root records only (child `id` ignored); working/blocked cleared on process exit or OSC 133 A, done/error kept until seen; a **completion generation** advanced only on an actual result (`done`, `error`, or `idle` after `working` for harnesses that never report done), never on `working → blocked`, kept separate from the event `seq` and the seen generation; display states working / blocked (blocked, or error not yet seen) / done (unseen) / idle; interrupted (`working → idle`) shows idle; seen done/error become idle; `msg` sanitized (bidi, invisible chars) and truncated; "Clear status" — verify the probe reply on Linux, WSL and Windows bundled ConPTY. [ag, OA-D6, D38, D39, RA-F17, RS-F9]
- [ ] **M3.A2** Status tests (S) ⟵ A1: transitions incl. blocked → direct done after blocked was seen, cancellation, error seen, repeated identical reports; exit keeps done/error; seen logic; alert rules; Herdr cases ported with attribution where they match D38. [ag, RA-F17]
- [ ] **M3.A3** `HarnessSpec` table (S): new/resume/continue argv for claude/codex/pi/omp (`research/agents.md §2`), uuid v4 session ids, 7501 `app` mapping, minimum versions, a slot for the M4 statusline `--settings`. [ag, D40]
- [ ] **M3.A4** Launch wrapper (M) ⟵ A3: `$SHELL -lic 'PATH="$ZOOKEEPR_BIN_DIR:$PATH"; exec "$@"'` for bash/zsh, a fish variant, an `sh` fallback; on Windows resolve the real `.exe` or the node entry point before any `.cmd` shim, shims only via `cmd.exe /d /s /c`; the agent is the PTY's direct program. [ag, D40]
- [ ] **M3.A5** Per-environment probes (S) ⟵ A3: cached `codex --help` → add `--no-daemon` if supported (`agents.codex_no_daemon = "auto"`). [ag, D40]
- [ ] **M3.A6** Prompt delivery (S) ⟵ A4: argv only, never typed into a terminal; with only a shim available, a prompt over cmd.exe limits fails with `prompt_too_long` and an unencodable one with `prompt_unencodable`; result `prompt:"argv"|"none"`. [ag, D40]
- [ ] **M3.A7** Codex session id (M) ⟵ A4, M1.T1: where the installed Codex emits it, take the thread id from its authenticated per-pane OSC 7577 saved-chat registration (openai/codex#66383): authenticate the report, extract only the validated UUID, never execute reported argv or cwd; otherwise resume with `codex resume --last` in the worktree, labelled ambiguous, and never bind two panes to the same guessed id — tests (recorded fixtures): concurrent launches, an unrelated existing writer, an in-session chat switch. [ag, D40, RA-F13]
- [ ] **M3.A8** Auto-resume engine (M) ⟵ A3, M1.D7: `Lost` → `Pending` on start when `[resume].enabled`; shells first (login shell in `last_cwd` → start cwd → home), then agents most-recently-active first, `[resume].max_parallel_agents` (2) at a time (next after output or 3 s); commands → fresh shell with a dim "not re-run" line; backoff 1.5 → 60 s retries **only** spawn failures and classified unsuccessful early resume exits; a clean exit, explicit close or user stop ends retries at any elapsed time; retry eligibility persisted synchronously and timers cancelled when the terminal closes or its worktree is removed; 5 failures → `Stopped`; `worktree_missing` → `Stopped`; on Unix, verify the old direct child is gone before launching a duplicate; resume argv only from the harness table + stored id; never resume `Exited` — tests: immediate clean exit, explicit close, failed resume, genuine crash-loop suppression. [cd, pw restore, OA-D11, D41, RA-F14, RS-F8]
- [ ] **M3.A9** Safe mode (S) ⟵ A8: `crash_loop` start → nothing resumes; `core.resume_all` leaves it; event for the banner. [cd, D41]
- [ ] **M3.A10** Headless spawn (S) ⟵ A4, M1.W4: `agent spawn` with no app attached uses the last grid the app reported for this environment, else 120×32; in WSL the terminal is reported durable only after the keeper is up, else `persistence:"degraded"`. [cd, D7]
- [ ] **M3.A11** Attention events (S) ⟵ A1: raised on entering blocked/error, or done while not focused (from `app.view`); not raised when the terminal and window are focused; 1 per terminal per 5 s; BEL in an unfocused terminal with no 7501 status raises the same attention (`notify.bell_attention`); a "no status yet" hint after 30 s for known harnesses. [ag, OA-D10, D30]
- [ ] **M3.A12** Worktree + agent (S) ⟵ A4, M2.P4: `worktree create --agent <h> --prompt` stores the launch intent in the worktree's `PendingSetup` record and starts the agent in its own tab after `setup` exits 0 (`agent:"after_setup"`, or `agent:"needs_approval"` with setup unapproved); `--skip-setup` starts it immediately; on setup failure the palette offers "Start agent anyway"; `worktree.created`/`worktree.removed` events. [pw, OA-D4, D34, D44, RA-F15]
- [ ] **M3.A13** WSL boot policy (S) ⟵ M2.D2: at app start, connect (and so boot) only the distros whose cached `envs/wsl-<hash8>.json` snapshot had live agent terminals, plus the selected environment. [cd, D42]
- [ ] **M3.A14** Skill install (M): the daemon writes the stub `SKILL.md` to the instance skill roots (`~/.claude/skills/zookeepr/` and `~/.agents/skills/zookeepr/` in its own environment's home unless isolated); only when missing or marker-managed and different; atomic; never touches unmarked files; `[skills].install = false` removes marked copies; repos never touched. [ag §7, D47, D52]

### UI
- [ ] **M3.U1** AGENTS list (M) ⟵ A1: all environments in **stable order** (environment → project → worktree → tab; urgency lives in the Attention strip); environment tags; time-since with a 60 s tick only while focused; 40 % height cap + scroll; `+n idle` fold; Enter/click jumps; `agents.focus` (`Ctrl+Shift+A`). [ul, us, RS-F19]
- [ ] **M3.U2** Attention strip (S) ⟵ A1: blocked (oldest first), then done-unseen; harness icon · worktree · tab · `msg`; at most 2 visible rows plus a `+N` entry opening the rest in the palette; a minimum PROJECTS area is reserved; click focuses the tab; hidden when empty — checked at short window heights and 125–200 % scaling. [OA-D7, D26, RS-F19]
- [ ] **M3.U3** Badges (S) ⟵ A1: roll-up counts on worktree rows and collapsed projects, `!n` on environment segments. [OA-D7, ul]
- [ ] **M3.U4** Tab status (S) ⟵ A1: harness icon + status glyph per tab; done-unseen clears when the tab and the window are both focused; `tab.close` confirms when the agent is working or blocked. [ul, OA-D8, D12]
- [ ] **M3.U5** Resume UI (S) ⟵ A8: `↻` glyph and `(resuming)` title, one-line "resumed" marker, resume-failed line with Enter to start fresh, Resume/Shell actions on exited agents (Resume = `agent resume` → `terminal.resume`), safe-mode banner with "Resume all". [ul, ag, OA-D11]
- [ ] **M3.U6** Window attention (S) ⟵ A11: title `(N) zookeepr`; `FlashWindowEx` / X11 urgency / xdg-activation once per transition when unfocused or the tab is hidden (`notify.taskbar_flash`). [ul, us, D30]
- [ ] **M3.U7** Agent actions (S) ⟵ U1: `agent.next_attention` (`Ctrl+Shift+J`), `agent.next_blocked` (palette, unbound by default), `agent.clear` (`Ctrl+Shift+K`), new-tab chooser entries per harness. [ul, OA-D9]
- [ ] **M3.U8** Pending setup UI (S) ⟵ M2.U3, A12: pending `PendingSetup` records (incl. agent intent) shown on reconnect with approve (`worktree.approve_setup`) / cancel (`worktree.cancel_setup`). [RS-F4]

### CLI
- [ ] **M3.C1** `status`, `notify` (S): `status` returns version, protocol, environment, focused terminal (from `app.view`); `notify <text> [--title]` raises in-app attention tagged with the caller terminal, `{shown:false}` with no app. [ag, OA-D14]
- [ ] **M3.C2** `terminal new|list|send|read|close` (M): `terminal.new` with argv + env, `terminal.send` admitted all-or-nothing (`input_overflow` over the cap) as bracketed paste if mode 2004 then Enter after 50 ms, refusing a blocked target unless `--force`; `terminal.read --lines N` (default 60, max 2000) from the daemon VT, never resizing; `terminal.close`; no focus change unless `--focus`, which emits `focus_requested` to the attached app (dropped when none). [ag, cd, D44, D46]
- [ ] **M3.C3** `agent spawn|list|send|output|wait|clear|resume` (M) ⟵ A4, A1, A8: `spawn` persists harness, session, env, cwd; `wait --until turn-end|blocked|done|exit|any` (PLAN predicates) with server-side waiters on the completion generation, default timeout 110 s, result incl. `reason` and `completion_gen`; `output` = `terminal read` for agents; `clear` = Clear status; `resume <id>` → `terminal.resume`, `resume --all` → `core.resume_all`. [ag, OA-D14, D38, D44, RS-F6, RS-F9]
- [ ] **M3.C4** `zookeepr skill` guide (M) ⟵ C2, C3: `include_str!` guide (~120 lines) covering concepts, inspect-first, flows, rules (no focus steal, never answer another agent's prompt, `agent wait` over sleep loops, close only what you created), error kinds, WSL path note, worktree commands incl. `needs_approval` and `--skip-setup`; the stub points to it. [ag §7, pw]

### Tests
- [ ] **M3.X1** VT replay fixtures (M): recorded 7501/133 transitions for all four harnesses drive A1 in unit tests (no real agents), incl. `working → blocked → working → done`, interruption, error seen, and Codex OSC 7577 registrations. [ag, ar §11, RS-F9]
- [ ] **M3.X2** Manual harness matrix (M) ⟵ all above: 4 harnesses × 3 environments, results in `docs/harness-matrix.md`, incl. each harness's own shortcuts vs zookeepr's global chords; decide whether the omp OSC 133 deviation (D38) is needed. [ag, D38, RS-F20]
- [ ] **M3.X3** Pending setup e2e (S) ⟵ A12, M2.P4: the exit-criterion run (two pending worktrees, app closed, idle exit, relaunch, approval) in an isolated home with fake setup commands; each setup runs once, agents start after exit 0. [RS-F4]

---

## M4 — Usage

**Goal:** Orca-parity usage readings (Claude, Codex, Copilot) gathered by each environment's daemon, shown in the USAGE footer with a manual reload, and readable through `zookeepr usage`.

**Depends on:** M1 for everything except M4.Q11 (needs M3.A3 `HarnessSpec`) and M4.C1 (needs the M3.C4 skill guide); those can run in parallel with M2/M3.

**Exit criteria**
- The footer shows the selected environment's accounts: Claude 5 h / weekly, Codex 5 h / weekly, Copilot buckets, with reset countdowns; ≥ 80 % warn, ≥ 90 % critical (D51). Another environment's readings are never substituted.
- A Claude agent launched by zookeepr updates the Claude row within 1 s of a statusline tick, and a pre-existing user `statusLine` still renders (chained).
- ↻, palette "Reload usage" and `zookeepr usage refresh` (also with the window closed) fetch at any time, before or after the disclosure; a second request within 30 s joins or reports throttled; a 429 with `Retry-After: 120` delays the next fetch ≥ 120 s.
- On a fresh install no automatic fetch happens before the disclosure notice has been shown; with the window unfocused for 30 min, no provider request appears in `core.log`; a credential change while unwatched triggers no fetch; on refocus with data ≥ 5 min old, one fetch runs.
- `grep` for the access token over `core.log`, `usage.json` and captured protocol traffic finds nothing.
- `[usage] network = false` stops all HTTP and `gh` calls.

### Usage (daemon)
- [ ] **M4.Q1** Types (S): `Provider`, `Source`, `Status`, `Failure`, `WinKind`, `Window`, `AccountKey`, `Reading` with serde in `zookeepr-proto` (the app can't depend on `zookeepr`). [u2, u1]
- [ ] **M4.Q2** Time helpers (S): RFC 3339/ISO → unix s (offsets, fractions), epoch s/ms heuristic, `fmt_countdown`, edge-case tests. [u1]
- [ ] **M4.Q3** Protocol (S) ⟵ Q1: `usage.show`, `usage.refresh` (op id), `usage.claude_statusline`, `usage.changed` event; the watch comes from the connection-scoped `app.view` (M1.D9), cleared on EOF. [u2, cd]
- [ ] **M4.Q4** Scheduler thread (M) ⟵ Q3: `recv_timeout` loop; automatic fetch only when enabled ∧ network ∧ provider enabled ∧ disclosure acknowledged ∧ watched (window visible + focused, environment selected) ∧ not rate-limited; 15 min cadence; refetch on focus if ≥ 5 min old; credential changes invalidate cached state without bypassing that predicate; failure backoff 30 s → 15 min honouring `Retry-After`; manual reload bypasses disclosure and watch but not network/provider switches or `Retry-After`, ≥ 30 s apart, joins in-flight; per-fetch worker threads; change-only emit. [u2, u1, D50]
- [ ] **M4.Q5** Merge + stale policy (S): same-window max, older ignored, reset-passed drop, statusline stale-window rule, keep-through-error with 30 min / 24 h limits, clear on signed-out; tests. [u2, u1]
- [ ] **M4.Q6** Credential watch + auth hold (S): len + mtime signature → invalidation and hold reset; HMAC token fingerprint, 3 strikes then hold, one manual retry; skip expired Claude tokens (never refresh). Credential roots come from the instance layout. [u2, D51, D52]
- [ ] **M4.Q7** `http.rs` (S): `ureq` 3 + rustls with the ring provider, platform verifier, 10 s timeout, redirects off, 256 KiB cap, env proxy, `Retry-After` (delta and HTTP-date, 24 h cap), `User-Agent: zookeepr/<ver>`, hard-coded hosts only, off in isolated mode unless enabled; builds for musl and MSVC in CI. [u2, u1, D51, D52]
- [ ] **M4.Q8** Claude (M) ⟵ Q7: `.credentials.json` `claudeAiOauth` (plan from `subscriptionType`/`rateLimitTier`), `.claude.json` account id/email, `GET api.anthropic.com/api/oauth/usage`, mapping (5 h, weekly, `weekly_scoped`), error classification. [u2, u1, D48]
- [ ] **M4.Q9** Codex (S) ⟵ Q7: `auth.json` (mode, `account_id`, JWT `exp`, `last_refresh`), config override check, `GET chatgpt.com/backend-api/wham/usage` only, duration mapping (5 h, weekly, monthly). No `codex app-server`. [u2, u1, D48, RA-F19]
- [ ] **M4.Q10** Statusline reporter (S) ⟵ Q3: hidden verb `zookeepr usage report-claude` (D44): connects with role `reporter`, stdin cap, `"rate_limits"` prefilter, 15 s throttle (stamps under the instance layout), 200 ms socket timeout, silent, runs and prints the chained user statusline. [u2, u1, D10]
- [ ] **M4.Q11** Statusline injection (S) ⟵ Q10, M3.A3: detect the effective `statusLine` across user/project/local settings; inject a launch-scoped one via `claude --settings` on spawn and on auto-resume, chaining any existing statusline (`usage.claude.statusline`); never edit the user's files. [u2, u1, D48]
- [ ] **M4.Q12** Copilot (S): JSONC config and cache readers (env-local paths), `gh api --hostname … /copilot_internal/user` with login match and stderr classification, bucket mapping (AIC, Chat, Completions; entitlement-0 rule), fallback to `copilot-user-cache.json`. [u2, u1, D48]
- [ ] **M4.Q13** `usage.json` persistence (S) ⟵ Q5: per daemon, debounced and atomic, readings + backoff, never tokens. [u2, u1]
- [ ] **M4.Q14** Usage timeline test (S) ⟵ Q4, Q6: injected clock + fake providers: new install, first notice, focus changes, credential changes, headless manual refresh, `Retry-After`. [D50, RS-F10]

### UI
- [ ] **M4.U1** Watched gate (S) ⟵ Q3: focus/visibility/selected env sent as `app.view` (`visible` only on the selected environment's connection); only the selected environment's readings are shown. [u2, D49]
- [ ] **M4.U2** USAGE footer (M) ⟵ U1: per-account rows, tone 80/90, stale dim, hidden on error with the detail in the tooltip, `↻` (faint while running), one-line narrow form with provider details in the usage palette when space is short, countdown repaint only at minute/hour boundaries and paused while unfocused, three provider marks. [ul, u2, u1, D26, RS-F13, RS-F19]
- [ ] **M4.U3** Palette usage mode (S) ⟵ U2: per-provider details and refresh; "Reload usage" (`usage.refresh`). [ul, u2]
- [ ] **M4.U4** Collapsed layout C (S): `sidebar.toggle` (`Ctrl+Shift+B`), breadcrumb → jump palette, `!n` attention chip, usage ≥ 80 % chip. [ul]
- [ ] **M4.U5** Settings + notice (S): `[usage]` keys per PLAN (`enabled`, `network`, `show_remaining`, per-provider `enabled`, `usage.claude.poll`/`statusline`) pushed to daemons; the one-time network disclosure notice, whose acknowledgement is pushed as `usage.notice_shown` in `core.settings` before any automatic poll. [u2, u1, D50]

### CLI / docs
- [ ] **M4.C1** `usage show [--provider]`, `usage refresh [--provider]` (S) ⟵ Q4, M3.C4: throttled output when inside 30 s; `usage.refresh` returns an op id and the CLI deadline covers the selected provider chain (slow-provider test with a fake provider); a usage section in the `zookeepr skill` guide. [u2, u1, D44, RS-F7]
- [ ] **M4.O1** Notices (S): Orca (MIT) attribution for ported rules; `ureq`, rustls, ring licences via `cargo-about`. [u2, u1]

---

## M5 — Polish & release

**Goal:** Shippable v1: packaged, documented, upgrade-safe, inside PLAN's performance budgets on weak hardware.

**Depends on:** M4.

**Exit criteria**
- Pushing tag `v0.1.0` makes `release.yml` publish `zookeepr-<ver>-windows-x86_64.zip`, `zookeepr-<ver>-linux-x86_64.tar.gz` and `SHA256SUMS`.
- `install.ps1` on a clean Windows 11 VM and `install.sh` on clean Ubuntu 22.04 install, launch the app, and (Windows) deploy into a fresh WSL distro; uninstall leaves data unless `-Purge`.
- `zookeepr.exe` and `zookeepr-app.exe` don't import `vcruntime140`.
- Every row of PLAN's performance budget table is met and recorded in `docs/perf.md` for this release, on the profiles that table names (incl. WARP and llvmpipe).
- Installing a newer build while the old core has live terminals shows "Restart core (N terminals; agents resume)"; with 0 live terminals and nothing pending the core restarts silently through `restart_if_idle`; a concurrent CLI spawn during that restart is never killed; an N−2 core can still be stopped or restarted. CI runs the pinned earlier-protocol fixture against the new app (the previous release's daemon once one exists).
- `README.md`, `AGENTS.md` and `docs/security.md` are complete; `THIRD-PARTY-NOTICES` covers every shipped binary, font and DLL.

### Daemon
- [ ] **M5.D1** Upgrade flow (M): `update_pending` state; app speaks protocol N and N−1; atomic daemon-side `restart_if_idle` that first stops admitting new work, then returns `busy` if any terminal, pending recovery, pending launch or mutation exists; confirmation with live terminals; mismatched cores handled through the stable management envelope; versioned-dir GC — tests: N−2 stop/restart, concurrent spawn vs `restart_if_idle` (spawn either completes and the restart is `busy`, or is refused before admission), pending resume blocks silent restart. [cd, OA-D12, D11, RA-F6]
- [ ] **M5.D2** Hardening (S): refuse an elevated daemon on Windows unless `ZOOKEEPR_ALLOW_ELEVATED=1`; tests for `SO_PEERCRED` refusal. [cd, D45]
- [ ] **M5.X1** End-to-end tests (M): real PTYs in an isolated `ZOOKEEPR_HOME`: survive app exit, crash → resume, crash loop → safe mode, idle exit, earlier-protocol daemon vs new client. [cd]

### Terminal
- [ ] **M5.T1** Memory/perf (S): free RenderState for tabs hidden > 10 s; ConPTY rows = visible rows; drop GPU/atlas resources of hidden tabs. [tc, OA-D16]
- [ ] **M5.T2** `[terminal].cursor_blink` setting, off by default (S). [tc, D23]

### UI
- [ ] **M5.U1** OLED/AA on Windows (M): grayscale AA and gamma for light-on-black; patch the DirectWrite mode only if needed (root `PATCHES.md`). [us]
- [ ] **M5.U2** Perf + layout pass (M): idle repaint audit (only the focused 60 s tick), WARP/llvmpipe frame times for the terminal, sidebar and tab strip, optional `tiny-skia` sprite atlas if sprites dominate; short-window and 125–200 % layout checks; 900 and 1280 px screenshots in docs. [us, ul, OA-D16, RS-F19]
- [ ] **M5.U3** OS toasts, opt-in (S): `notify.os_toasts`; Windows AUMID; body `<env> › <project> › <worktree> — <harness>: <msg|needs input|done>`; click focuses the exact tab; OSC 9/777 and `zookeepr notify` feed it; CLI-spawned agents default to blocked-only. [ul, ag, OA-D10, D30]

### Build / release
- [ ] **M5.B1** `release.yml` (M): Linux job on `ubuntu-24.04` building in the pinned Ubuntu 22.04 container (glibc `zookeepr-app` + musl `zookeepr`); Windows zip with both exes, `ghostty-vt.dll` if S2 chose it, `conpty\conpty.dll` + `conpty\x64\OpenConsole.exe`, `linux\zookeepr` from the Linux job, LICENSE, notices, `install.ps1`; `--version` smoke; `vcruntime140` import check; `SHA256SUMS`; GitHub Release from `CHANGELOG.md`. [ar, tc, D18, D55]
- [ ] **M5.B2** Install scripts (M) ⟵ B1: `install.ps1` (verify SHA256SUMS, expand to `%LOCALAPPDATA%\Programs\zookeepr`, Start-menu shortcut, refuse while running, `-AddToPath` opt-in, uninstall with `-Purge`); `install.sh` (`~/.local/share/zookeepr`, opt-in `~/.local/bin` symlinks) + `.desktop` + SVG icon. [ar, D55]
- [ ] **M5.B3** Notices final (S): libghostty-vt bundled Zig deps from `deps/libghostty-vt.txt`, ConPTY MIT + NOTICE, Herdr-derived files list, GPUI, fonts (licence cleared in M0.B9); check whether Wayland-only distros need `dlopen` of `libxkbcommon-x11`. [tc, us, ar, D28]
- [ ] **M5.B4** UI smoke (M): `zookeepr-app --smoke` renders one frame and exits 0; CI runs it under headless weston/Xvfb, in the clean Ubuntu 22.04 smoke job, and on the Windows runner. [ar, D18]

### Tests
- [ ] **M5.X2** VT snapshot harness (M): `insta` snapshots from recorded claude/codex/pi/omp/vim/htop sessions. [ar §11]
- [ ] **M5.X3** Windows matrix (M): repo on `C:`, in WSL ext4, in WSL `/mnt/c` (warning shown), paths with spaces and Unicode, removal with a busy dev server. [pw]
- [ ] **M5.X4** Manual WSL release checklist (S): fresh distro deploy, upgrade redeploy, two distros at once, deploy failure shown on the environment, headless spawn with all WSL windows closed. [ar]
- [ ] **M5.X5** Budget verification (M): every row of PLAN's performance budget table on its stated profiles (release build, fixed terminal size and content, retained scrollback, warm and cold runs, percentiles and sample counts as the table specifies, GPU backend confirmed); app, daemon, `core connect` and keeper measured separately and together; "no app polling timers" verified separately from observed idle wakeups, incl. an unfocused window showing usage countdowns; recorded per release. [ar, us, RS-F13]

### Docs
- [ ] **M5.O1** `README.md` for users (S): install, environments, keyboard (incl. `[keys]` rebinding and "Send next chord to terminal"), quit semantics, auto-resume, `persistence:"degraded"`, usage disclosure, SmartScreen note.
- [ ] **M5.O2** `AGENTS.md` final for contributors (S): the M0 stub plus build/test recipes and the release checklist. [ar §12]
- [ ] **M5.O3** `docs/security.md` (S): same-user trust boundary (socket access grants full terminal control; agents are not isolated from one another; client roles are not security), socket and state locations, what is persisted (records with argv, cwd, titles, status `msg`; never screen contents or scrollback), elevated refusal, token handling, OSC 52 writes disabled. [ar, cd, D23, RS-F18]

---

## Deferred past v1

Per DECISIONS "Deferred past v1"; none of these is v1 work, and each needs its own decision to return:
terminal scrollback search · plain-URL detection and link opening (OSC 8 is parsed, no click action) · debug overlay · bare-repository worktree layouts · navigation history (`nav.back`) · cross-environment usage substitution · saved screens on disk · harness hook fallbacks · a generic `exec` RPC (the runner stays daemon-internal, M1.D10) · holder processes and live daemon handover · autostart at login.

---

## Critical path

```mermaid
flowchart LR
  B1[M0.B1 Linux env] --> B3[M0.B3 skeleton] --> B4[M0.B4 justfile + fetch]
  B4 --> B2[M0.B2 Windows env + preflight]
  B4 --> S1[S1 ghostty Linux/musl]
  B2 --> S2[S2 ghostty Windows link]
  B2 --> S4[S4 ConPTY]
  B2 --> S6[S6 uds_windows]
  B3 --> B9[M0.B9 fonts] --> S3[S3 GPUI gate]
  S1 & B2 --> S5[S5 WSL deploy/lifetime/detach]
  S1 & S2 --> B5[M0.B5 ghostty-vt-sys] --> B6[M0.B6 CI]
  B5 --> T1[M1.T1 zookeepr-vt] --> T2[M1.T2 render] --> U7[M1.U7 grid paint]
  T1 --> T7[M1.T7 session]
  T5[M1.T5 Unix PTY] --> T7
  S4 --> T6[M1.T6 ConPTY] --> T7
  T7 --> T8[M1.T8 events] --> T9[M1.T9 attach + repaint] --> T10[M1.T10 resize]
  D4[M1.D4 proto] --> D6[M1.D6 daemon] --> T8
  D4 & S5 & S6 --> D5[M1.D5 client/launcher] --> W3[M1.W3 core connect] --> W4[M1.W4 keeper]
  W3 & T10 --> U12[M1.U12 attach manager]
  S3 --> U1[M1.U1 fonts] --> U3[M1.U3 window]
  U7 --> U10[M1.U10 terminal view]
  U10 & U12 & W4 --> M1((M1 done))
  M1 --> M2D[M2.D1 model] --> G2[M2.G2/G3 git] --> P1[M2.P1 create] --> P4[M2.P4 setup + PendingSetup] --> M2((M2 done))
  M2 --> A3[M3.A3 harness table] --> A4[M3.A4 launch] --> A12[M3.A12 worktree + agent]
  A3 --> A8[M3.A8 auto-resume]
  M2 --> A1[M3.A1 status] --> C3[M3.C3 agent verbs] --> C4[M3.C4 skill guide]
  A8 & A12 & C4 --> M3((M3 done))
  M1 -. parallel lane .-> Q[M4.Q1–Q10, Q12–Q14, U1–U5]
  A3 --> Q11[M4.Q11 statusline injection]
  C4 --> QC1[M4.C1 usage verbs]
  Q & Q11 & QC1 --> M4((M4 done))
  M3 & M4 --> M5((M5 release))
```

The longest chain is M0.B1 → B3 → B4 → S1 (with S2 on the Windows side) → B5 → M1.T1 → T7 → T8 → T9 → T10 → U12 → M1 done → M2.D1 → G2/G3 → P1 → P4 → M3.A3 → A4 → A12 → M3 done → M5. The GPUI branch (B9 → S3 → U1 … U7 → U10) runs in parallel and is the biggest schedule risk: an S3 FAIL swaps every `M1.U*` task for the fallback stack. S5 is the longest spike and gates the client/launcher (M1.D5). M4 runs beside M2/M3 except Q11 (after M3.A3) and C1 (after M3.C4).

## M0 execution order

Current state (checked 2026-12-13): `/etc/os-release` = Fedora Linux 45 (WSL) on WSL2; the repo holds only `README.md` and `docs/`; git is installed, but no rustup, cargo, Zig, just, clang or `gh`; `cmd.exe`, `powershell.exe` and `wsl.exe` shims in `~/.local/bin` (`appendWindowsPath=false`); WSLg present (`wayland-0`, `:0`).

**Week 1 target: bootstrap, S1/S2 readiness, initial GPUI measurements.** Not all of M0: M0 is 4–8 engineer-weeks (see [Effort](#effort)), and its hardware-bound tests run serially.

1. **Linux toolchain (M0.B1).** `curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --default-toolchain 1.100.1 --profile minimal`; `. "$HOME/.cargo/env"`; `rustup target add x86_64-unknown-linux-musl x86_64-pc-windows-msvc`; `rustup component add rustfmt clippy`. Zig 0.17.x tarball verified against `ziglang.org/download/index.json` into `~/.local/opt`, symlinked into `~/.local/bin`. `sudo dnf install` the PLAN §Dev setup Fedora list. Then `cargo install --locked cargo-deny cargo-about cargo-xwin`. Check `glxinfo -B` (D3D12 vs llvmpipe).
2. **Skeleton + recipes (M0.B3, B4, B7, B8).** Five stub crates, `rust-toolchain.toml`, profiles, lints, `LICENSE`, `deny.toml`, `about.toml`/`about.hbs`, `AGENTS.md` stub, `CLAUDE.md`, and the `justfile` incl. `win`, `build-win` and `win-preflight`; `rustup show && cargo build --workspace`; **commit** — everything the Windows side needs exists before it is cloned.
3. **Windows toolchain + preflight (M0.B2).** Via `powershell.exe`: `winget install Rustlang.Rustup Microsoft.VisualStudio.2022.BuildTools Microsoft.PowerShell Git.Git Casey.Just`, add the C++ workload + Windows SDK; `rustup toolchain install 1.100.1` on Windows; `git clone \\wsl.localhost\<distro>\home\mojangplsfix\projects\zookeepr C:\dev\zookeepr`; `just win-preflight` green (`cl.exe`, SDK, `fxc.exe`, `pwsh.exe`, Windows `cargo`).
4. **`just fetch` (M0.B4).** libghostty-vt 1.1.0 source + deps tarballs, the Windows zip and the ConPTY nupkg, SHA-256 recorded in the `justfile`; Windows-side `just fetch` via `build-win`.
5. **Spike S1 + B5 Linux half.** Zig-build `libghostty-vt.a` for glibc and musl; FFI test bin (parse, cell read, 7501 callback and probe reply, continuation export); musl static check; numbers → `docs/spikes/a-ghostty.md`; then `ghostty-vt-sys` linking on Linux with `bindings_linux.rs`.
6. **S2 readiness.** First `just win` round trip (sync, musl `linux/zookeepr` built in WSL and staged, Windows build); DLL import-lib link attempt; Zig installed temporarily on Windows for the static-lib try.
7. **Fonts + S3 first measurements (M0.B9, S3).** Licence clearance and font fixture; GPUI hello grid on WSLg Wayland, X11 and `just wslg-soft`, then Windows native via `just win`, logging compositor/adapter/backend/RSS/fps.

**After week 1**, in this order where serial:
- **Parallelizable implementation (agents can run these concurrently):** S2 verdict + B5 Windows half, S4 probe program, S6 echo test, S5 deploy script and pump prototype, B6 CI (the user creates the GitHub repo; there is no `gh` here), and the spike-independent M1 starts: M1.D4 (`zookeepr-proto`), M1.T5 (Unix PTY), M1.D3 (atomic store).
- **Serial hardware/manual testing (one machine, one person):** WARP run in a GPU-less Hyper-V VM; Windows launcher matrix for S5 (Explorer, Windows Terminal, VS Code); headless S5 run with all WSL windows closed; systemd and non-systemd distros; second Windows user for S6; IME/dead-key checks for S3.
- **Close M0:** every gate row has a verdict (fallbacks rerun), DECISIONS pins updated with the user (D16, D20, D25, Zig), and M1+ re-estimated from the measurements.

---

## Effort

Derived from task sizes (S = 0.5–1, M = 2–4, L = 5–10 engineer-days; one engineer plus coding agents). Ranges exclude waiting on user actions and rework after a failed gate. **M1 onward must be re-estimated after M0**, once the spike verdicts and measurements are in.

| Milestone | S | M | L | Engineer-days |
|---|---|---|---|---|
| M0 | 9 | 5 | 1 | 20–39 |
| M1 | 23 | 31 | 5 | 99–197 |
| M2 | 6 | 12 | 1 | 32–64 |
| M3 | 18 | 11 | 0 | 31–62 |
| M4 | 18 | 3 | 0 | 15–30 |
| M5 | 9 | 10 | 0 | 25–49 |
| **Total** | 83 | 72 | 7 | **≈ 220–440** (≈ 11–22 engineer-months) |

Agent parallelism shortens implementation, not integration, manual hardware matrices (S3, S5, M1.X2, M3.X2, M5.X3/X4) or review; plan calendar time near the upper end.

---

## Dropped / superseded work items

Items from research work lists and earlier roadmap drafts that are not mapped above. Items renamed (e.g. a different crate or env-var prefix) but otherwise kept are mapped, not listed here. Scope cuts are in [Deferred past v1](#deferred-past-v1).

| Source | Item | Reason |
|---|---|---|
| tc | Separate PTY crate and a `term/` module in the GUI crate | D14 fixes five crates; PTYs live in the daemon (D6, D8). PTY code → `zookeepr::pty` (M1.T5/T6). |
| tc | Windows build from the prebuilt GNU zip's static lib | MSVC can't link the GNU static lib (D16); replaced by spike M0.S2 (DLL vs Zig MSVC static). |
| tc, ar | WSL stdio PTY-host helper and its serve loop (spawn/resize/exec/fs.write over stdio, HELLO probe, credit pause) | D7: a full daemon runs in the distro; the pipe carries the normal protocol via `core connect` (M1.W3). The probe → M1.W6, credits → M1.T9. |
| tc | `StreamHost` multiplexer over one `wsl.exe` per distro | One `core connect` connection per environment (M1.U12). |
| tc, ag, ar | In-distro guest socket + `ctl` relay frames so WSL CLI calls reach the Windows app | D43: the CLI talks to its own environment's daemon, no relay. |
| ag, ar | App-owned control socket (`control.rs`, `app.raise` via socket) | D14: the app has no socket code; activation goes through the native core (`app.activate`, M1.U21). |
| ar | Local PTY host inside the GUI process | D6/D8: PTYs only in the daemon. |
| ar | Guest link "limited-mode fallback" | No GUI-side PTY path to fall back to; a failed deploy is shown on the environment (M5.X4). |
| ar | `install-cli` command | D55: global install is an install-script option (M5.B2). |
| ar | Optional `--listen` persistent-terminal daemon "later" | Superseded: persistence is the v1 design (D6). |
| ar | `http` cargo feature so the CLI builds without TLS | D14 puts usage in the `zookeepr` crate; the app never links it. |
| ar | CI check that the CLI does not link libghostty / the VT crate | D13: `zookeepr` links libghostty-vt (statically on Linux). Replaced by the D14 boundary checks (M0.B6). |
| ar | Verify a `cargo xwin build` of the Windows app from WSL | D17: native MSVC for builds; `cargo-xwin` only for check (M0.B4 `win-check`). |
| ar, pw | Single app state file (old name `state.json`, renamed and split) | D52: `workspace.json` + `core.json` (daemon), `ui.json` (app). |
| ar | Packaging aarch64 musl binary | D3: arm64 later. |
| ar | scoop/winget manifests, `.deb`/`.rpm`, AppImage, signing | D55: later than v1. |
| earlier draft | Optional `client` I/O feature in `zookeepr-proto` shared by app and CLI | D14: endpoint, autostart and launcher only in `zookeepr::ipc`; the app spawns `core connect` (M1.D5, M1.W3). |
| earlier draft | `systemd-run --user --scope` detach test; `KillMode=process` | D10: transient service with allowlisted `--setenv`, instance-namespaced unit, default cgroup cleanup (M0.S5, M1.D5). |
| earlier draft | App-launched keepalive only | D7: the keepalive is the daemon's job, also when started headless (M1.W4). |
| earlier draft | `vendor/PATCHES.md` ledger stub in M0 | D25: root `PATCHES.md`, created only when a patch is needed. |
| earlier draft | `printf '\e[c'; read -t 2 r` DA acceptance test | Invalid (canonical mode, newline delimiter); replaced by the raw-mode probe program (M1.X1). |
| earlier draft | Public `exec` request on the wire | Deferred past v1; the subprocess runner is daemon-internal (M1.D10). |
| tc, us | Saved screens (`screens/<id>.snap`) on planned restart | D23: scrollback memory-only, screens never written to disk. |
| pw | Separate model crate | D14: model in `zookeepr`, wire types in `zookeepr-proto` (M1.D11, M2.D1). |
| pw | WSL git through the helper or `wsl.exe --exec env … git -C` from Windows | D32: git runs inside the WSL daemon. |
| pw | `.zookeepr.toml [worktree].copy` literal list | Replaced by `.worktreeinclude` (D34, OA-D2; M2.P2). |
| pw | `--wait-setup` flag (agents start immediately by default) | D34/D44: an agent requested at creation waits for setup exit 0 unless `--skip-setup` (M3.A12). |
| pw | Central `~/zookeepr/worktrees/<repo>/<name>` location and "no automatic fetch" | D33: sibling `<repo>.worktrees/<slug>` with best-effort fetch. |
| pw | Worktree sort "main first, then last commit" | D26: stable user order (M2.G3, M2.U1 reorder). |
| pw | Lazy per-project spawning on restore and `suspended` agent rows | D6/D41: the daemon keeps terminals alive and auto-resumes them. The cwd fallback and command→shell rules are kept in M3.A8. |
| pw, us | Project tabs in a top bar | D26: PROJECTS tree in the sidebar. |
| us | Right agent panel, two resizable sidebars, collapse rules below 1280 px | D26: one left sidebar, no right panel (M1.U4). |
| us | Top-bar usage meters with a popover | D26: USAGE footer (M4.U2) + palette mode (M4.U3). |
| us | Choose official `gpui` vs `gpui-fast` | D25: official `gpui` 0.3.x; the gate decides GPUI vs the non-GPUI fallback only. |
| us | Optional two-pane split | D2: split panes are a non-goal. |
| us | Ligatures toggle | D23: no ligatures; the item was "only if requested". |
| tc | Own OSC 7501 scanner in `zookeepr-vt` as a fallback; Herdr's raw mode-9001 scanner | libghostty-vt 1.1.0 parses OSC 7501 and tracks mode 9001 itself (D38, RA-F24). |
| ag | `raw` escape hatch and `version` verb | Not in D44; `--version` flag covers version. |
| ag | `terminal keys`, `terminal focus` | Not in D44; focus via `--focus` on creation (D44). |
| ag | `agent report` and the optional hook fallbacks (Claude `settings.json`, Codex `hooks.json`, pi/omp extensions) | D38: OSC 7501 only, no hooks in v1 (hook fallbacks deferred). |
| ag | "Restart restores agents as stopped" | D41: auto-resume. |
| ag | Skill installer in the app writing into WSL homes; Settings toggle UI | D47: each daemon writes into its own home; D29: config only, no settings UI (M3.A14). |
| ag | Prompt paste after the first OSC 7501 report for `.cmd` shims or prompts > 24 KiB (`prompt_sent: paste`) | D40: argv only; real `.exe`/node entry resolved first; otherwise `prompt_too_long` / `prompt_unencodable` (M3.A6). |
| ag | Codex session id from "exactly one new rollout in `$CODEX_HOME/sessions`" | D40: authenticated OSC 7577 where available, else labelled `--last` (M3.A7). |
| u1 | Usage service as an app thread with `EnvHome` list and a WSL "running" gate | D49: usage runs in each environment's daemon. |
| u1 | Network polls opt-in, with a first-enable dialog | D50: on by default; automatic polling gated on the one-time notice (M4.U5). |
| u1 | Codex rollout locator and tail scanner as the Codex source; per-pane Codex `total_token_usage` | D48: Codex uses `wham/usage` only. The token-count display has no source left. |
| u2 | `codex app-server` JSON-RPC (`account/rateLimits/read`) as a Codex usage source | D48/D51: app-server may refresh tokens; no automatic app-server use (M4.Q9). |
| u1 | `usage-report claude --chain` in M3 with a 10 s throttle | Merged into M4.Q10 (u2 version: 15 s throttle). |
| cd | CLI basics `ls`/`read`/`send`/`wait` in M1 | Renamed to the D44 verbs `terminal list`, `terminal read`, `terminal send`, `agent wait` (M3.C2/C3); transport in M1.C1. |
| OA-D9 | `nav.back` on `Alt+Left`; index numbers beside sidebar rows for `Alt+1…9` | Navigation history is deferred past v1; `Alt+<digit>` selects tabs per PLAN §Keybindings. |
| OA-D10 | Notification sound | Default was off; no decision asks for sound, so v1 ships none (attention is visual per D30). |
| OA-D14 | `--no-focus` flag and `status --json` | D44: no focus steal unless `--focus`; CLI output is always JSON (D43). |
| OA-D15 | Critical threshold at 95 % | D51: 90 %. |
| `_conflicts.md` | C7 "no daemon", glossary names, cache-dir deploy path | Superseded by D6, D13, D54. |
