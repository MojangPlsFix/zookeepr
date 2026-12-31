# zookeepr — Roadmap

Status: planning, 2026-12-13. `DECISIONS.md` is authoritative (cited as `D<n>`); `PLAN.md` is the first design, no longer kept up; this file lists the work.
Every `## Work items` entry from `docs/research/*.md` and every plan delta in `research/other-ades.md §Implications` (cited as `OA-D<n>` so they don't collide with `D<n>`) is mapped to a task below, listed in [Deferred past v1](#deferred-past-v1), or listed in [Dropped / superseded work items](#dropped--superseded-work-items).

## Conventions

- **IDs**: `M<milestone>.<area><n>`, e.g. `M1.T6`. Areas: `B` build/CI, `S` spike, `D` daemon, `T` terminal, `W` environments/WSL, `G` git, `P` projects/worktrees, `A` agents, `U` UI, `C` CLI, `Q` usage, `X` tests/perf, `O` docs.
- **Size** (one engineer plus coding agents, including review, integration and the task's own tests): **S** = 0.5–1 engineer-day, **M** = 2–4, **L** = 5–10. [Effort](#effort) sums these per milestone; M1+ is re-estimated after M0.
- **Ordering**: a task with no `⟵` can start as soon as its milestone starts and runs in parallel with siblings. `⟵ X` means it starts after task X. Cross-milestone order is implied: nothing depends on a later milestone.
- **Contracts**: `zookeepr-proto` has the names of the wire methods, the CLI and `config.toml` those of the verbs and keys (PLAN's tables are their first sketch). PLAN's performance budget table is the only performance matrix. Research docs are background, never a spec.
- **Sources** (shorthand for `research/<file>.md §Work items` unless a section is named): `tc` terminal-core, `us` ui-stack, `ul` ui-layout-v2, `pw` projects-worktrees, `ag` agents, `u1` usage, `u2` usage-orca-parity, `ar` architecture, `cd` core-daemon, `OA-Dn` other-ades §Implications, `RA-Fn` / `RS-Fn` review findings in `research/_review-arch.md` / `research/_review-scope.md`.
- **Names**: binaries `zookeepr` (CLI + `core serve|connect|keepalive|stop|restart|status`) and `zookeepr-app` (GUI); crates `ghostty-vt-sys`, `zookeepr-vt`, `zookeepr-proto`, `zookeepr`, `zookeepr-app` (D13, D14) plus the **test-only** `zookeepr-testkit` (dev-dependency only, never in a release graph; created in M1.X7, D18b); env vars `ZOOKEEPR_*`; env ids `native`, `wsl:<distro>`; files `core.sock`, `workspace.json`, `core.json`, `ui.json`, `app.lock`, `envs/native.json`, `envs/wsl-<hash8>.json`, `config.toml` (D9, D52).
- **Acceptance** ([`ACCEPTANCE.md`](ACCEPTANCE.md)): a task is done only when `just mutants-diff` shows no missed mutants in the code it changed (D18a; a missed mutant is fixed by a better test, never by a skip without a reason or by weaker code) and its acceptance criteria in `docs/acceptance/*.md` and `docs/ui/ACCEPTANCE.md` pass, as the Definition of done there describes. Each criterion names its test file, and every test file names the task that creates it. UI tasks also run `just ui-test` and review the `just ui-report` side-by-side report. A task whose area an integration suite or journey covers also runs that tier (`just test-int <area>`, `just e2e <id>`; `just e2e-acs <task>` lists them) and extends the journey steps for its criteria (`testing/E2E.md` §6). Never edit `ui/ui-spec.toml`, acceptance files, fixtures or approved goldens to make a test pass.
- **Test rule** (`research/architecture.md §11`, D52): every automated test runs under a temp `ZOOKEEPR_HOME` (isolated mode: no real-home harness discovery, no outbound provider calls), never touches a real socket, real harness home or real credentials, and needs no sleep over 100 ms (time-dependent logic uses an injected clock). Real-agent runs are manual. Integration and E2E tests use the `zookeepr-testkit` harness (`Instance`, `TestApp`, `Cli`, `AppDriver`, fake harnesses; `testing/E2E.md` §2) and follow the same rule; `retries = 0` everywhere, and a flaky test is fixed, never retried.

---

## Design (before M1)

The user chose Layout C · Rail and boxed tabs (D26); implementation follows the current decisions and [`mockups/DESIGN-NOTES.md`](mockups/DESIGN-NOTES.md). Use the D27 Signal palette and stepped spinning arc, not left accent bars, tinted highlight blocks or shaded input editors.

---

## M0 — Foundation & spikes

**Goal:** A reproducible dev setup on this Fedora 45 WSL2 box and on the Windows side, a five-crate workspace that is green in CI, and six spikes (S1–S6, reported in five docs) that settle the toolchain, framework, process-lifetime and IPC unknowns before any feature code exists. M0 is a **go/no-go milestone**: M1 starts only when every gate in the table below is PASS, or its fallback has passed the same gate and the user signed off.

**M0 status (2026-12-15):** five of six gates PASS: S1, S2, S4, S6 with no fallback, S5 with pins P1–P7. S3 Linux/WSLg half is PASS with fallback, user signed off (D25a, D28; `docs/spikes/b-gpui.md` §9: `gpui =0.3.0` + `gpui_platform =0.3.0`, vendored crate patches in `PATCHES.md`, the WSL-only Dozen re-exec, the private-memory metric, static Geist weights). The S3 Windows half is not closed: its open items are the NVIDIA first-frame exception and the manual DPI/IME/dead-key rows (see below). Production M1 work went ahead in parallel: the S5 prototype is now M1.W2/W4, and the S3 numbers come from the production app's `just perf` run (`docs/perf.md`). Verdicts are in the gate table; D16, D20, D45 and D55 hold the pins. B2's toolchain is in place (VS 2026 Build Tools, MSVC 14.52, SDK 26100; `just win-preflight` passes). S5 passed with pins P1–P7 (`docs/spikes/d-wsl.md`), approved by the user and applied to D7, D10, D54, PLAN §Detaching and §WSL, and AC-WSL-11: the keeper launches through `/run/WSL/1_interop`, deploy checks SHA-256 on every start, and a daemon inside an outer kill-on-close launcher job is accepted and reports `persistence:"degraded"`. **S3 Windows half, rerun 2026-12-15 after fixes:** WARP passes. On NVIDIA only the first content frame misses (p95 356 ms), a measured hardware exception awaiting user review (D25a). App idle wakeups pass: max 0.10/s, after the perf harness was fixed to hide the user's distros (gate table, `docs/perf.md`). M0 tasks still open: S3 (above). **Still open in M0:** user review of the NVIDIA first-frame exception; the S3 manual DPI/IME/dead-key rows; and the manual items (fresh-WSL-Ubuntu musl run, `docs/checklists/wsl-manual.md`; real-desktop Defender/SmartScreen runs for S2, S4 and S6; S6's second interactive user and non-elevated same-user token; M1.X1's `zk-probe` rerun through bundled ConPTY on the dev box; S5's VM-stop timing and real double-click launcher runs, `d-wsl.md` §MANUAL).

**Exit criteria**
- In a fresh clone, `rustup show` installs 1.100.1 with the `x86_64-unknown-linux-musl` and `x86_64-pc-windows-msvc` targets. `just fetch && cargo build --workspace` passes on Linux.
- `just win-preflight` passes, and `just win` builds `zookeepr-app.exe` and `zookeepr.exe` with the native MSVC toolchain on the Windows side, driven from WSL (D17), stages the WSL-built `linux/zookeepr`, and launches the app with `ZOOKEEPR_HOME` set to a dev home.
- `ci.yml` is green (D18): `ubuntu-24.04` runners building the glibc app inside a pinned Ubuntu 22.04 container, a clean Ubuntu 22.04 smoke job, and `windows-2025`; fmt, clippy `-D warnings`, tests, `cargo-deny`, notices check, musl `zookeepr` build, crate-boundary checks.
- `docs/spikes/{a-ghostty (S1+S2),b-gpui,c-conpty,d-wsl,e-uds}.md` each state PASS or FAIL per gate row below, with measured numbers, the backend/adapter/launcher used, and the decision made. A fallback's verdict includes its own rerun of the same gate.
- `DECISIONS.md` is updated with the exact pins: Zig (0.17.1, confirmed by S1), `cargo-mutants` 27.1.0 and `cargo-nextest` 0.9.152 (re-checked by M0.B10), Windows libghostty-vt link mode (D16), ConPTY version (D20), `gpui`/`gpui_platform` version or the fallback stack (D25).
- The exact Symbols Nerd Font file's licence is cleared and the font fixture renders on every S3 platform before any font file is committed (D28).
- `just mutants-diff` runs on the skeleton, the `mutants-pr` job is green on a clean PR (D18a, M0.B10); the canary, nightly run and 90 % report arrive with M2.X2.
- The S3 verdict also records whether the headless GPUI window (`HeadlessAppContext`) can be pumped by real external IO, which the E2E `AppDriver` needs (D18b, `testing/E2E.md` §2.6). If it cannot, E2E uses a hidden window (Windows) or `weston --backend=headless` (Linux) with the same control protocol (M2.X3).

### Go/no-go gates

Thresholds come from PLAN's performance budget table where one exists. **Any fallback reruns the same gate**; a fallback is never assumed to fix the failure.

| Spike | Settles | Pass (all required) | Fail action / fallback | Verdict (2026-12-15) |
|---|---|---|---|---|
| **S1** libghostty-vt Linux | Zig 0.17.x pin; static musl `zookeepr` (D13, D16) | `libghostty-vt.a` builds with `-Dcpu=baseline` for `x86_64-linux-gnu` and `x86_64-linux-musl`; parse `\e[31mhi` and read back the red cell; `GHOSTTY_TERMINAL_OPT_PROGRAM_STATUS` callback fires for `ESC]7501;…ST` and `OSC 7501;?` replies through `WRITE_PTY`; continuation tracking exports a split CSI and a split UTF-8 sequence correctly; musl binary is static (`ldd` → "not a dynamic executable") ≤ 10 MB and runs in a clean Ubuntu 22.04 container and a fresh WSL Ubuntu; 100 MB parse ≥ 100 MB/s (glibc); musl ≤ 25 % slower than glibc | Build failure: retry with the `zig cc` musl wrapper, rerun. Throughput or musl slowdown miss: allocator passed through the C API, rerun. 7501 or continuation API missing: stop, ask the user to pin a newer libghostty-vt (no second 7501 parser, RA-F24). Static musl impossible: stop; D13 needs a user amendment. | **PASS**, no fallback; Zig 0.17.1 confirmed. Docker 22.04 run PASS; fresh-WSL-Ubuntu run (AC-VT-05) is a manual item. [`a-ghostty.md`](spikes/a-ghostty.md) |
| **S2** libghostty-vt Windows | D16 link mode | The **chosen** mode links `zookeepr.exe` and `zookeepr-app.exe` with `+crt-static` and no unresolved symbols, **and at runtime** both exes pass the S1 parse test and the `OSC 7501;?` probe/reply; `dumpbin /dependents` lists no `vcruntime140` (and only `ghostty-vt.dll` beyond system DLLs in DLL mode) | Static (Zig MSVC lib) fails → DLL mode (D16 default), rerun the same runtime test. Both fail → Windows VT work (M1.T6 onward on Windows) is blocked; stop and ask the user. | **PASS with try 1** (official prebuilt `ghostty-vt.dll` + import lib, MSVC, `+crt-static`; windows-2025 CI). Real-desktop Defender/SmartScreen check is a manual item. [`a-ghostty.md#s2-windows`](spikes/a-ghostty.md#s2-windows) |
| **S3** GPUI gate | D25 GPUI vs fallback; exact pin | `gpui = "=0.3.0"` + `gpui_platform = "=0.3.0"` with explicit `x11` and `wayland` features; on Windows native, Windows WARP (Hyper-V VM without GPU-PV), WSLg Wayland, WSLg X11 (`WAYLAND_DISPLAY=`), llvmpipe (`just wslg-soft`): each run logs compositor, selected adapter and wgpu backend, private memory (`RssAnon` on Linux, `PrivateUsage` on Windows; D25a) and fps; renders the font fixture correctly; 0 app-owned timers idle unfocused and observed app wakeups ≤ 1/s (3 × 60 s); first frame p95 < 300 ms warm, no white flash; private memory ≤ 120 MB; zero-window tray-only mode keeps the process alive, destroys window and GPU resources, receives events and measures private memory ≤ 40 MB after settling (accepted exception: llvmpipe-GL 41.7 MiB); full redraw 200×60 ≥ 30 fps (p5) on P2 (WARP, llvmpipe); dead keys (US-Intl, DE) commit text on Windows, WSLg Wayland and X11, and a CJK IME commits text on Windows; the Linux CJK IME row is manual `human-pending` evidence in `docs/checklists/release-evidence.md`, run on a native Linux host or VM (WSLg's text-input support is a known limitation, not a gate) | First a small documented backend fix (feature flag or a patch logged in `PATCHES.md`), rerun. Else prototype winit + wgpu + glyphon on the **failing** configuration and rerun the gate there (it shares wgpu, so it may fail the same way). Only then user sign-off before any `M1.U*` work. | **Linux/WSLg half PASS with fallback, user signed off** (D25a). **Windows half (2026-12-15, after fixes): PASS on WARP; NVIDIA PASS except the first content frame, a measured hardware exception for user review (D25a)**, measured on the production app (`docs/perf.md` §Windows, "Windows S3 fixes"). Fixes: vendored `gpui_platform_windows` 0.3.0 (demand-driven vsync thread; GPU device created on a thread with the window shown black first; bundled fallback fonts; `PATCHES.md`) and the app's headless tray-only mode. The idle gate counts the app's own threads; GPU driver threads are an ungated row (D25a). PASS: D3D11 on the RTX 5080 and WARP; app own-thread idle wakeups max 0.10/s NVIDIA, 0.00/s WARP; window visible black at p95 189 ms NVIDIA / 170 ms WARP; first content frame p95 273 ms WARP; window PrivateUsage 79.9 / 32.4 MB; tray-only 17.6 / 12.8 MB after closing the window and 10.8 / 10.8 MB from `--background` (no D3D11 device; close-to-tray now keeps the app); Nerd Font icons render. Measured exception: first content frame p95 356 ms on NVIDIA (`D3D11CreateDevice` alone 200–250 ms). NVIDIA driver threads 68–70/s (ungated). MANUAL: DPI 125/150/200 %, IME and dead keys. [`b-gpui.md`](spikes/b-gpui.md) |
| **S4** ConPTY | D20 bundled version | Through bundled `conpty\conpty.dll` + `conpty\x64\OpenConsole.exe` with pwsh 7: OSC 7, OSC 133 A/B/C/D, OSC 7501 and OSC 9 reach the reader; a raw-mode probe program's DA1, DSR and `OSC 7501;?` queries get exactly one reply each back through ConPTY (bidirectional round trip) within 2 s; inbox ConPTY result recorded | Try newer `Microsoft.Windows.Console.ConPTY` versions, rerun. None passes the round trip → Windows status implementation (M3.A1 on native Windows) is blocked; Windows terminals ship "status degraded"; ask the user. | **PASS**, bundled 1.24.260710001 (D20), no fallback; inbox ConPTY FAILs the round trip (status degraded). Real-desktop run is a manual item. [`c-conpty.md`](spikes/c-conpty.md) |
| **S5** WSL deploy, lifetime, detach | D7/D10 process flags, D54 deploy, D45 `/mnt/wslg` exclusion | Deploy into a **fresh, empty** home creates the versioned dir and `bin/`, verifies length + SHA-256, publishes, links; a deploy truncated mid-pipe publishes nothing and cleans its temp file, and the next run succeeds; an existing corrupt binary is replaced; a missing `bin/zookeepr` link is reconciled although the binary exists; `XDG_RUNTIME_DIR` under `/mnt/wslg` is rejected and the `$XDG_STATE_HOME` fallback is used; prototype `core connect` pump round-trips 1 GiB with 0 corrupt bytes at ≥ 50 MB/s and p95 small-message round trip ≤ 5 ms; **headless**: a daemon started from a standalone WSL shell with no GUI launches its Windows-side keeper via interop, every WSL window is closed, after ≥ 3 min (past the WSL idle timeout) the same PTY and process are alive; with interop off the result is `persistence:"degraded"`; **Windows chain**: a test GUI puts the bridge in a `KILL_ON_JOB_CLOSE \| BREAKAWAY_OK` job, the bridge spawns the daemon detached with explicit breakaway, the membership check shows the daemon outside the app's job, and closing the GUI leaves daemon, keeper and PTY alive — when launched from Explorer, Windows Terminal and VS Code; VM stops ≤ idle timeout + 15 s after the keeper exits; **Linux**: the production `systemd-run --user` transient-service invocation (allowlisted `--setenv`, instance-namespaced unit, default cgroup cleanup, no `KillMode=process`) starts the daemon in the right instance; two isolated `ZOOKEEPR_HOME`s run side by side with distinct units and sockets and a sentinel real home stays untouched; `setsid` without systemd also passes | Deploy/link/`/mnt/wslg` failures: fix the script, rerun. A launcher whose outer job denies breakaway: detect it, show "terminals won't survive closing <launcher>", and Explorer launch must still pass. Headless keeper impossible: ship `persistence:"degraded"` only with user sign-off (D7). `systemd-run` failure: `setsid` fallback reruns the gate. Pump below threshold: profile and rerun before M1.W3. | **PASS with pins**, no fallback (prototype keeper; local run, throwaway distro, systemd on and off). Deploy/link/corrupt/truncate/`/mnt/wslg` PASS; pump 778–826 MB/s, p95 0.29 ms; headless keeper and Explorer/WT/VS Code chains PASS **only** with the keeper launched via `/run/WSL/1_interop` (inherited `WSL_INTEROP` FAILs: keeper lands in the app's kill job); outer job denying breakaway: no spawn failure, daemon lands in it, accepted and reported `degraded` (D10); distro stops 15.3–15.9 s after the keeper exits, VM stop MANUAL. Production follow-ups landed: M1.W2 (deploy from [`spikes/s5-wsl/deploy.sh`](https://github.com/MojangPlsFix/zookeepr/blob/c46c8be8/spikes/s5-wsl/deploy.sh)), M1.W4 (keeper recipe, degraded rules), M1.X3 (two-home and sentinel checks). MANUAL: VM stop timing, real double-click launcher runs (`d-wsl.md` §MANUAL). [`d-wsl.md`](spikes/d-wsl.md) |
| **S6** `uds_windows` | D45 Windows transport | Concurrent reader and writer threads on one socket round-trip 1 GiB without corruption; the socket path is < 108 UTF-8 bytes incl. the terminator, measured with a non-ASCII username (longest supported `%LOCALAPPDATA%` documented); `%LOCALAPPDATA%\zookeepr\run` and the socket are user-only (`icacls`); a second local user's connect is denied; works with Defender on | Named pipes with overlapped I/O, rerun the same gate (concurrency, ACL, second-user denial). | **PASS**, no fallback; D45 `uds_windows =1.2.1` stands. Real-desktop Defender and second-user checks are manual items. [`e-uds.md`](spikes/e-uds.md) |

Production-mirror measurements (repaint size/time of a 10k-line history and an alt-screen agent over the pipe; app memory with visible + LRU 2 mirrors) are **not** M0 gates; they run on the real implementation in M1.X2.

### Build/CI
- [x] **M0.B1** Verify the Linux dev env (S): most of it is already installed (see [Current state](#m0-execution-order)), so this is a verify-and-fill step. Confirm `/etc/os-release` (Fedora Linux 45 WSL); `. "$HOME/.cargo/env"` first, because `~/.cargo/bin` is not on PATH in non-login shells; `rustc --version` = 1.100.1 with the musl + msvc targets and `rustfmt`/`clippy`; `zig version` = 0.17.1 (candidate pin, S1 confirms; Fedora's packaged zig may be another minor); `just`, `clang`, `cargo-deny`, `cargo-about`, `cargo-mutants` 27.1.0 and `cargo-nextest` 0.9.152 present. Install what is missing: `cargo install --locked cargo-xwin`, the PLAN §Dev setup `dnf` packages not yet present (`perf`, `sysstat`, `hyperfine`, `fish`, `dbus-daemon`, `weston`, `xorg-x11-server-Xvfb`, `strace`, `xz`, `qemu-user`, `google-noto-sans-cjk-fonts`) and, optionally, `gh`. [ar §10, RS-F11]
- [x] **M0.B2** Windows dev env + preflight (S) ⟵ B4: `winget` installs of rustup (then `rustup toolchain install 1.100.1` with the msvc target on Windows), Visual Studio 2026 Build Tools 18.x (`Microsoft.VisualStudio.BuildTools` with `--add Microsoft.VisualStudio.Workload.VCTools --add Microsoft.VisualStudio.Component.Windows11SDK.26100 --includeRecommended`), PowerShell 7, Git, just; `just win-preflight` (run from WSL through `/mnt/c/Windows/System32/cmd.exe`) checks `cl.exe`, the Windows SDK, `fxc.exe`, `pwsh.exe`, Windows-side `cargo`/`rustc` versions and `just`, and prints what is missing. The bare remote is created once from WSL (`git init --bare -b wip/win-sync /mnt/c/dev/zookeepr.git`, `git remote add win /mnt/c/dev/zookeepr.git`, first push) and the Windows clone only after the B3/B4 commit with `git clone C:\dev\zookeepr.git C:\dev\zookeepr`; later syncs push `<sha>:refs/heads/wip/win-sync` and run `checkout --force <sha>` in the clone (PLAN §Windows build), never `git pull` from a WSL path; never build on `\\wsl$` or `/mnt/c`. Zig is not needed on Windows (S2 passed with the prebuilt DLL, D16). [us §10, D17, RS-F11]
- [x] **M0.B3** Workspace skeleton (S) ⟵ B1: root `Cargo.toml` (resolver 3, edition 2024, workspace lints, release `lto="fat"`, `codegen-units=1`, `strip=true`), `rust-toolchain.toml`, `rustfmt.toml` (max_width 120), `.cargo/config.toml` (`+crt-static` for msvc), `.gitignore` (`target/`, `third_party/`, `.dev-home/`), stub crates `crates/{ghostty-vt-sys,zookeepr-vt,zookeepr-proto,zookeepr,zookeepr-app}` — `cargo build --workspace` passes; committed. [ar, tc]
- [x] **M0.B4** `justfile` (M) ⟵ B3: `fetch` (libghostty-vt 1.1.0 source + deps tarballs, Windows zip, ConPTY nupkg, all SHA-256 pinned into `third_party/`), `dev` (runs with `ZOOKEEPR_HOME=$PWD/.dev-home`), `build`, `test`, `lint`, `win` (syncs the Windows clone to the current WSL revision through the bare remote and the `wip/win-sync` ref, builds the musl `zookeepr` in WSL and stages it as `linux/zookeepr`, then runs `build-win` on the Windows side and launches), `build-win` (Windows-side `just fetch` + MSVC build + staging into `%LOCALAPPDATA%\zookeepr-dev\`), `win-preflight`, `win-check` (`cargo xwin clippy` only), `wslg-soft` (llvmpipe run: `LIBGL_ALWAYS_SOFTWARE=1 VK_LOADER_DRIVERS_DISABLE='*'`), `bindgen`, `fetch-selftest` (a tampered artifact must make `fetch` fail), `perf` and `perf-win` (release-mode runners of the `#[ignore]` perf targets, locally and on the Windows side; the spikes, M1.X2 and M5.X5 add the measurements) — the owner of each recipe is PLAN §Recipes; `just fetch` fails on a wrong hash; committed before any Windows clone. [ar, tc `fetch-conpty`, us dev tooling, RS-F11]
- [x] **M0.B5a** `ghostty-vt-sys`, Linux half (M) ⟵ S1: link-only `build.rs`; runs `zig build -Demit-lib-vt -Dcpu=baseline -Doptimize=ReleaseFast` for glibc (app) and musl (`zookeepr`) into `OUT_DIR`, static linking mandatory on Linux only; no network in `build.rs`, a clear "run `just fetch`" error; committed `bindings_linux.rs` from `just bindgen` (allowlist `ghostty_.*`, `Ghostty.*`, `GHOSTTY_.*`); CI fails on stale bindings — builds with no libclang installed, and the S1 parse test passes through the crate on Linux. [tc, ar]
- [x] **M0.B5b** `ghostty-vt-sys`, Windows half (S) ⟵ S2, B5a: the Windows branch of `build.rs` uses the mode chosen in S2; committed `bindings_windows.rs`; the S1 parse test and the `OSC 7501;?` probe pass through the crate on Windows; the stale-bindings check covers both files. [tc, ar]
- [x] **M0.B6** `ci.yml` (M) ⟵ B4, B5a (the Linux jobs depend on B5a only; the `windows-2025` job joins when B5b lands): deny job; `linux` job on `ubuntu-24.04` building inside a pinned Ubuntu 22.04 container (glibc 2.35 baseline); `smoke-22.04` job running the built binaries' `--version` in a clean `ubuntu:22.04` container (extended to `zookeepr-app --smoke` by M5.B4); `windows-2025` job; Zig setup on Linux; rust-cache keyed on Zig + ghostty versions; Actions pinned by SHA; `just boundary-check` and `just ci-lint` (both created here; workflow-shape lints that later tasks extend) with the boundary checks: `cargo tree -p zookeepr-app` contains no `zookeepr` crate, `zookeepr-proto` has no I/O, ghostty or `ureq` dependency, only `zookeepr-vt` depends on `ghostty-vt-sys` (D14) — a PR violating any check fails. Needs the GitHub repo (user action). [ar, tc, us, D18, RS-F16]
- [x] **M0.B7** Licensing (S): `LICENSE` (Apache-2.0), `deny.toml`, `about.toml` + `about.hbs`, `licenses/` (libghostty-vt MIT, ConPTY MIT + NOTICE, Geist OFL, JetBrains Mono OFL, Symbols Nerd Font per B9), generated `THIRD-PARTY-NOTICES`; `just notices`, `just notices-check` (fails when `Cargo.lock` changes without regeneration) and `just licenses-check` (licence texts and hashes). [ar, D19]
- [x] **M0.B8** Repo docs stub (S): `AGENTS.md` (crate boundaries, no tokio, deciding code separate from IO, platform code isolated, `ZOOKEEPR_HOME` in every test, never run a bare dev `zookeepr`, start every shell batch with `. "$HOME/.cargo/env"` (`~/.cargo/bin` is not on PATH in non-login shells), the Definition of done and the never-edit-spec-to-pass rule from `ACCEPTANCE.md`), `CLAUDE.md` = `@AGENTS.md`, `CHANGELOG.md`. `PATCHES.md` is created at the repo root only when a vendored patch is needed (D25). [ar, us]
- [x] **M0.B9** Fonts (S) ⟵ B7: clear the licence of the exact Symbols Nerd Font Mono file (≥ v3.5.1) and record it in `licenses/`; record upstream URLs + SHA-256 for Geist, JetBrains Mono regular + italic and the symbols font; build the font fixture (claude/codex/omp/pi/shell icons, powerline, box drawing, block, braille, PUA glyphs at 1- and 2-cell widths, 100/125/150/200 % scale) used by S3 and later by M1.U9; commit fonts to `assets/fonts/` only after both. [D28, RS-F21]
- [x] **M0.B10** Mutation testing skeleton (S) ⟵ B4, B6: pin `cargo-mutants` 27.1.0 and `cargo-nextest` 0.9.152 (re-check that they are still current, record them in `DECISIONS.md`, `justfile` vars and PLAN's toolchain pins; `cargo install --locked <crate>@=<pin>`, also in M0.B1's dev env); `.cargo/mutants.toml` per PLAN §Mutation testing (`test_tool`, `timeout_multiplier`, `examine_globs` for the logic modules (including `store/**`, `env/**` and the app's `src/vm/*.rs`), `exclude_globs` + `exclude_re` for FFI, `zookeepr-vt` glue, platform syscalls, GPUI rendering, generated bindings); `.config/nextest.toml` profile `mutants` (unit tests + `fast_*` targets only, fail-fast, per-test `slow-timeout`); the `mutants` crate as a dependency of the in-scope crates; `additional_cargo_test_args = ["--profile=mutants"]` (not `additional_cargo_args`, so build invocations never see `--profile`; verified here against the pinned cargo-mutants); `ci/mutants-gate.sh` and the recipe `just mutants-diff`; the `ci.yml` job `mutants-pr` (a missed mutant in changed code fails it; `ci-lint` rule `mutants-pr-shape`); `AGENTS.md` gets the `just mutants-diff` rule (M0.B8). This task ships only those: the nightly run, the 90 % report and gate, the `mutants-canary` job and the scope and filter checks are M2.X2. [D18a]

### Spikes (each ends with a `docs/spikes/*.md` verdict against its gate row)
- [x] **M0.S7** Accessibility support check (S) ⟵ S3: investigate GPUI accessible names, keyboard focus and screen-reader support on Windows and Linux; record supported APIs and limitations in the S3 verdict and inform the M5 accessibility pass (D30a). This is part of the S3 investigation, not an additional framework gate. (Recorded in `b-gpui.md` §7; live screen-reader runs are manual MAN-SR in M5.U3.)
- [x] **M0.S1** (a) libghostty-vt 1.1.0 on Linux (M) ⟵ B4. Minimal hand-written FFI test bin: parse + cell read, 7501 callback and probe reply, continuation export across a split CSI/UTF-8 read; musl static check; record binary size, 100 MB parse throughput, musl malloc slowdown vs glibc.
- [x] **M0.S2** (a) libghostty-vt on Windows (S) ⟵ B2, B4. Try 1: the official prebuilt `ghostty-vt.dll` + import lib linked by MSVC into both exes. Try 2: a Zig-built `x86_64-windows-msvc` static lib. Run the gate's runtime test on the chosen mode; record the choice in D16 and D55.
- [ ] **M0.S3** (b) GPUI 0.3.0 gate (M) ⟵ B3, B9. `#000` window, Geist text, static 200×60 JetBrains Mono grid, the B9 font fixture; per-platform log of compositor, adapter, backend, private memory (`RssAnon` / `PrivateUsage`) including zero-window tray-only mode, first-frame time, redraw fps, idle wakeups (`perf stat`/`pidstat -w`, Windows Performance Monitor). Scope is the gate measurements, the S7 accessibility check and the `AppDriver` question only; the UI test harness is M1.U0. Dead keys (US-Intl, DE) are checked on Windows, WSLg Wayland and X11; the CJK IME on Windows, and on Linux on a native host or VM as manual `human-pending` evidence in `docs/checklists/release-evidence.md` (WSLg is a known limitation). It answers the `AppDriver` question: can the headless window be pumped by external IO wake-ups from real connection threads, or is a hidden window / `weston --backend=headless` needed (M2.X3)? [ui/TEST-PLAN.md, testing/E2E.md §2.6] **Open:** Linux half and WARP PASS. Still open: the user's decision on the NVIDIA first-content-frame exception (p95 356 ms, D25a (8)); and the manual DPI 125/150/200 %, dead-key and CJK IME rows (`b-gpui.md` §10).
- [x] **M0.S4** (c) ConPTY (S) ⟵ B2, B4. Small Rust bin driving bundled ConPTY + pwsh; a raw-mode probe program (no echo, reads to protocol terminators under a deadline), later reused by M1.X1.
- [x] **M0.S5** (d) WSL deploy, keepalive, detach (L) ⟵ S1, B2. Deploy over the `wsl.exe` pipe to `~/.local/share/zookeepr/core/<ver>-<hash8>/zookeepr` (mkdir both dirs, length + SHA-256, rename, reconcile link; fault injection by truncating the pipe and corrupting the binary); prototype `core connect` pump; headless CLI-launched daemon + interop keeper with all WSL windows closed; the actual GUI → jobbed bridge → detached daemon chain from Explorer, Windows Terminal and VS Code, with job-membership checks and outer-job breakaway detection; with and without systemd in the distro; production `systemd-run --user` invocation with two isolated homes; `/mnt/wslg` exclusion check; VM stop timing.
- [x] **M0.S6** (e) `uds_windows` (S) ⟵ B2. Two-thread echo test, path-length check with a non-ASCII username, `icacls` on the dir and socket, second-user connect attempt.

---

## M1 — Core daemon + terminal

**Goal:** A persistent per-environment `zookeepr core serve` owns PTYs and the authoritative VT. `zookeepr-app` reaches every environment through a `zookeepr core connect` child and renders one terminal with a tab strip per environment (native and `wsl:<distro>`), inside a minimal plain-folder project, and terminals survive closing the window.

**Depends on:** M0 (every gate PASS, or a fallback that passed the same gate with user sign-off). Re-estimate M1 from M0's measurements before starting it.

**Exit criteria**
- Linux: `zookeepr project add --folder ~` (or the palette "Add project"), open `zookeepr-app`, select the project, new tab, run `top`, close the window. `zookeepr core status` reports 1 live terminal. Reopen: the same `top` screen and the scrollback are there.
- Closing to tray releases window and GPU resources while events continue; Open restores the window, Quit leaves cores running, and Quit and stop all terminals stops them. Without a tray host, close quits the app and leaves cores running. Login starts the app tray-only by default; disabling `app.start_at_login` removes its registration.
- Windows: same with a pwsh tab (bundled ConPTY) and a `wsl:Ubuntu` bash tab; the native environment is reached through `zookeepr core connect` too. After closing the app, `wsl.exe -l --running` still lists Ubuntu (the WSL daemon's own keeper); reopen shows both tabs live.
- Close every tab and Quit the app from the tray: within 60 s ± 5 s the daemon exits (`core.log` says idle exit; keeper and reporter connections don't count), and in WSL the keeper exits too.
- `kill -9` the daemon: the app shows the frozen, dimmed frame and the reconnect banner, autostarts a new daemon, and `core.json` classifies the start as `crash` (the unclean-start marker was committed before any recovery). Tab records (title, cwd, order) come back from `workspace.json` as stopped (auto-resume is M3).
- A raw-mode PTY probe program (M1.X1) sends DA1, DSR and `OSC 7501;?` and receives exactly one correct reply each before its deadline, both with no app attached and with the app attached (the mirror never answers).
- `cd /tmp` in bash, zsh, fish and pwsh updates the tab's cwd from OSC 7; an existing user `PROMPT_COMMAND`/precmd still runs.
- The PLAN performance budget rows for throughput, idle timers/wakeups, first frame and attach paint pass on Linux and Windows, measured by that table's method (`cat` 100 MB parses at ≥ 100 MB/s with the UI ≥ 30 fps; 0 app-owned timers and the observed-wakeup limits with 4 quiet terminals in app, daemon, bridge and keeper; first frame p95 < 300 ms warm). Results in `docs/perf.md`.
- `just mutants-diff` gates every PR on its changed code (M0.B10, D18a); the nightly full run and the first baseline arrive in M2 (M2.X2).
- An e2e test repeatedly overflows an attach stream while output continues, with escape and UTF-8 sequences split at every boundary; the mirror always equals the daemon screen after `PAINT_END`.
- Protocol versions must match exactly (no N−1 support): a client whose protocol differs from the daemon's gets `refused` and the app shows "core update pending" with "Restart core"; `core status`, `core stop` and `core restart` still work across the mismatch through the stable management envelope.
- **E2E and integration tier (D18b, `testing/E2E.md`).** The PR fast tier is green on Linux and Windows (`e2e-linux`, `e2e-windows`) for the journeys this milestone keeps, driven at wire level through `TestApp`/`Mirror`/`Cli`/`DaemonHandle` (`AppDriver` arrives in M2.X3): E2E-03 (terminals keep running after the client leaves, reattach: repaint equal, scrollback intact, split escape), E2E-04 step 1 only (daemon `kill -9` → `start_class: crash` → reconnect; the banner, resume and safe-mode steps arrive with M2.X4 and M3) and E2E-11 (managed-terminal CLI with an unreachable socket → `sandbox_denied`, nothing spawned). E2E-06, E2E-13, E2E-14, E2E-16, the M1 slice of E2E-17 and the M1 parts of E2E-20 and E2E-21 move to M2 (M2.X4); until then the exit criteria above that they would automate are covered by their tasks' own tests and by manual checks. The int suites INT-01, INT-02, INT-03, INT-05, INT-07 and the M1 parts of INT-08, INT-09, INT-11, INT-13 and INT-16 pass at `pr` scale (`int-linux`, `int-windows`); INT-15 (the tray suite) moves to M2.X4. The nightly full tier is wired in M2.B1.

### Daemon
- [x] **M1.D1** Paths + instance layout (M): one resolved instance layout from `ZOOKEEPR_HOME` or the platform dirs (XDG / `%APPDATA%` / `%LOCALAPPDATA%`) covering state, sockets, systemd unit name, WSL deploy dir, skill roots, reporter stamps and provider credential roots; isolated mode turns off real-home harness discovery and outbound usage calls unless explicitly enabled; the WSL-side instance root is a hash of the full normalized Windows path; socket per D45 (`$ZOOKEEPR_SOCKET` → `$XDG_RUNTIME_DIR/zookeepr/` if owned, 0700 and **not under `/mnt/wslg`** → owner-checked 0700 `$XDG_STATE_HOME/zookeepr/run/`; Windows `%LOCALAPPDATA%\zookeepr\run\core.sock`); socket path < 108 encoded bytes incl. the terminator, else a loud error — unit tests for each fallback. [ar, pw persistence, cd, D45, D52, RA-F18, RA-F22]
- [x] **M1.D2** Logging (S): `tracing` to `core.log`, 5 MiB with one rotation, `ZOOKEEPR_LOG` filter, panic hook; the CLI logs to stderr only; `core connect` stderr goes to the app log. [ar]
- [x] **M1.D3** Atomic store (M): write + fsync a temp file, copy the current file to `.bak` **without removing it**, then rename over (Unix, plus parent-dir fsync; Windows a superseding rename, retried while another process's handle blocks it); cosmetic writes debounced 300–500 ms, resume-relevant writes synchronous; synchronous flush on exit; on load a **missing** or unparsable primary is recovered from `.bak`; quarantine to `.corrupt-<unix>` (never overwrite); `version` field + migration ladder — fault injection at each publication step (after temp write, after backup copy, mid-replace) incl. a missing primary with a valid `.bak`. [pw, ar, cd, D53, RA-F12]
- [x] **M1.D4** `zookeepr-proto` (M): frame `[u32 stream][u8 kind][u32 len]` with the PLAN frame kinds (MSG/DATA/CREDIT/CLOSE/RESIZE/FOCUS, `PAINT_BEGIN`/`PAINT_END`, the ordered `SIZE_APPLIED` marker), 16 MiB payload cap, 64 KiB DATA chunks; `hello`/`welcome`/`refused` with `proto` + `build` + `features` + client role (`app`, `cli`, `keepalive`, `reporter`); a **stable management envelope** for `hello`, `core status` and `core stop/restart` that every protocol version accepts; the wire `status` request, distinct from `core.status`, outside the envelope, with the CLI `status` shape as its result; request/response/event envelopes with `seq`, stable error kinds, the `input_rejected` event, long-operation op ids (`op.result`, `op.done`), opaque `p_`/`w_`/`t_` ids; no I/O deps — split/partial-frame, oversize, exact-match handshake and management-envelope frozen-shape tests. [cd §Protocol, tc wire, ar codec, ag proto, D11, D46, RA-F2, RA-F6]
- [x] **M1.D5** Client + launcher in `zookeepr::ipc` (L) ⟵ D1, D4, S5, S6: connect; inside a managed terminal (`ZOOKEEPR_SOCKET` set) never autostart: `ENOENT`/`ECONNREFUSED`/`EACCES`/`EPERM` → exit 3 `sandbox_denied`, no lock, no spawn (D43); for unmanaged callers on ENOENT/ECONNREFUSED take `spawn.lock` (15 s), retry (on Windows a missing or stale socket is `ConnectionRefused`/10061, never `NotFound`, and `bind` over an existing file is `AddrInUse`/10048: handle both, S6), ensure the versioned copy `…/zookeepr/core/<ver>-<hash8>/` (tmp + rename, idempotent, GC keeping the newest two), spawn `core serve` detached, wait ≤ 15 s; reconnect backoff 0/1/2/5/10/30 s, max 5 per 60 s. Windows: detached with explicit `CREATE_BREAKAWAY_FROM_JOB`, job membership checked after launch, membership in the app's kill job never accepted. Linux: `systemd-run --user` transient service with an allowlisted `--setenv` bootstrap env (instance paths, env id) and an instance-namespaced unit name, default cgroup cleanup (no `KillMode=process`); `setsid` without systemd. Endpoint resolution, autostart and launcher exist only here; the app has no socket code — two clients racing start exactly one daemon; two isolated homes start two units. [cd, D10, D11, D14, RA-F3, RA-F4, RA-F11]
- [x] **M1.D6** `zookeepr core serve` skeleton (M) ⟵ D3, D4: `core.lock` via `File::try_lock` (busy → exit 0); only the lock holder unlinks a stale socket; owner-only bind; `SO_PEERCRED` uid check; accept thread + reader/writer per client; stream-0 dispatch; events with monotonic `seq`; a client whose outbound queue passes 8 MiB is shut down (socket shutdown unblocks stuck writers) and resubscribes. [cd, D45, RA-F20]
- [x] **M1.D7** Start classification + records (M) ⟵ D6: read the previous state first, classify `clean`/`reboot`/`crash`/`crash_loop` (≥ 3 unclean in 5 min), and **synchronously** commit the unclean-start marker and crash-window history **before any recovery spawn**; boot id from `/proc/sys/kernel/random/boot_id` on Linux and a stable Windows boot identifier (no `GetTickCount64` arithmetic), with the rolling crash window independent of boot-id equality; terminal records (id, order, kind `shell|agent|command`, argv, start cwd, last cwd, size, state, exit) in `workspace.json`, lifecycle changes that affect resume eligibility (exit, close, stop) committed synchronously; persisted Running/Pending/Backoff states reconciled explicitly on start — tests: repeated immediate startup crashes reach safe mode on the third; a normal exit followed immediately by daemon death is not treated as lost. [cd, D10, D41, RA-F5]
- [x] **M1.D8** Lifecycle (S) ⟵ D6: idle exit after 60 s with 0 live terminals and 0 clients, where `keepalive` and `reporter` roles don't count; timer thread sleeping to the next deadline; `core stop` (terminals Stopped, no resume), `core restart` (terminals Lost, clean exit, client respawns) and `core status`; SIGTERM = resumable planned shutdown (terminals Lost → auto-resume), not `core stop`. [cd, D10, D44]
- [x] **M1.D9** Settings, display, app routing (M) ⟵ D6: `core.settings` with the daemon-relevant keys of PLAN's `config.toml` sketch (shell, shell integration, scrollback, `[resume]`, `[agents]`, per-provider `[usage]` switches); `display.set` (fg/bg/cursor colour, palette, cell px, grid) cached in `core.json` for answers while no app is attached; `app.view {visible, focused, selected_project?, visible_terminal?}` scoped to the app connection and cleared on disconnect; `app.activate` and `focus_requested {env, project?, worktree?, terminal?}` routed through the native core to the attached app and dropped (`shown:false`) when none is attached, never replayed later. [cd, D9, D44, RA-F16, RS-F5]
- [x] **M1.D10** Internal subprocess runner (S) ⟵ D6: `{argv, cwd, stdin, timeout}` → capped `{code, stdout, stderr}` on a 2-thread worker pool with a global semaphore; kill on timeout; `CREATE_NO_WINDOW` on Windows. Daemon-internal only (no wire method) — used by git (M2), `wslpath` and usage (M4). [pw EnvExec, tc PtyHost::exec, D15, D32]
- [x] **M1.D11** Minimal workspace model (S) ⟵ D3, D4: plain-folder projects (`project.add` with `--folder`, `project.list`, `project.remove`, `project.update`), each with its single implicit worktree, owning terminal tab records; `(env, root)` dedupe; stable user order; `upsert`/`remove` events; persisted in `workspace.json`; wire types in `zookeepr-proto`. M2.D1 extends it with git projects. [pw model, D31, D37, RS-F15]

### Terminal (PTY + VT)
- [x] **M1.T1** `zookeepr-vt` core (M) ⟵ B5a: safe new/free/resize/write; options: scrollback 10,000 lines / 8 MiB, kitty graphics off, mode 2027, palette, **continuation tracking enabled before the first PTY write**; every callback routed into a `Hooks` struct (write-PTY replies, title, OSC 7, OSC 133, OSC 7501 program status, OSC 9/777, a bounded unknown-OSC hook for OSC 7577); OSC 52 clipboard writes are ignored (D44); mode 9001 is read from Ghostty, never from a separate scanner. The only crate with `unsafe` FFI. [tc term::vt, D23, D46, RA-F24]
- [x] **M1.T2** Render path (M) ⟵ T1: RenderState + row/cell iterators → `Frame`; row cache keyed by row id; cursor and colours; render-hold with a 1 s cap. [tc]
- [x] **M1.T3** Input encoders (M) ⟵ T1: key encoder (kitty, legacy, modifyOtherKeys via `setopt_from_terminal`, then the win32-input option reapplied from mode 9001 because `setopt_from_terminal` resets it), mouse encoder with pixel geometry, focus encode, paste encode with the safety check. [tc, RA-F24]
- [x] **M1.T4** Text (M) ⟵ T1: `read_text(last_n)`, selection gestures + `selection_format_alloc`, select-all, viewport scroll + scrollbar. [tc]
- [x] **M1.T5** Unix PTY via `rustix` (M): openpt/grantpt/unlockpt, IUTF8, setsid + TIOCSCTTY, resize, `tcgetpgrp` + `/proc` comm/cmdline/cwd; one descriptor model: nonblocking master with reader and writer each blocking in `poll` on the master plus a cancel pipe (no busy retry, no `WouldBlock` disconnects); direct-child exit reaped with `waitpid` independently of PTY EOF, then a bounded final-output drain and close; `killpg` HUP → KILL after 500 ms (the weaker non-systemd cleanup guarantee is documented) — real-PTY tests: `sh -c 'printf hi; exit 3'`; an idle terminal stays connected with 0 wakeups; a blocked write is cancellable; `sh -c 'sleep 30 & exit 0'` (background descendant holding the slave) reports exit within 1 s. [tc, ar, cd, D20, RA-F10, RA-F11]
- [x] **M1.T6** Windows ConPTY via `windows-sys` (L) ⟵ S4: load `conpty\conpty.dll` by absolute path from the versioned dir (`OpenConsole.exe` at `conpty\x64\`), fall back to kernel32 with the `conpty_inbox` warning ("status degraded"); flags 0; kill-on-close Job Object for all children; suspended start; PATHEXT + `.cmd` via `cmd.exe /d /s /c` with BatBadBut-safe escaping; env block with a registry env refresh; waiter thread with close-while-draining; Ctrl+C as `0x03`; job-based foreground heuristic — test: `cmd /c echo` via the bundled ConPTY. [tc, ar, cd, D10, D20]
- [x] **M1.T7** Terminal session in the daemon (M) ⟵ T1, T5|T6: reader thread (64 KiB buffer, 128 KiB stack) parses into that terminal's VT under a short mutex; writer thread with an 8 MiB bounded queue that reserves room for protocol replies independently; logical input (paste, `terminal send`) admitted all-or-nothing up to the size cap, raw input over the cap rejected whole with the `input_rejected` event (never a partial paste, never silently dropped); exit keeps the final screen and the code. [tc session, cd §Threading, ar TermSink, `_conflicts.md` C30, D15, D46, RA-F20]
- [x] **M1.T8** VT → events (M) ⟵ T7, D6: replies go to the PTY even with no client; title, cwd (OSC 7, `/proc` fallback on demand), OSC 133 marks, OSC 9/777 become events, coalesced to ≤ 4 Hz per field; `activity` ≤ 1 Hz per terminal. [cd]
- [x] **M1.T9** Attach + ordered repaint (L) ⟵ T8: `terminal.attach` → `PAINT_BEGIN`, paint (port of Herdr `paint_with_reflow`, Apache-2.0 attribution, mode 9001 from Ghostty), the parser continuation captured at the same byte boundary and appended last, `PAINT_END`, then live DATA; the mirror is replaced fresh and input is held until `PAINT_END`; a recovery repaint has no history; one repaint outstanding, not counted toward the 4 MiB live-backlog limit; if no continuation is available, wait for a recoverable boundary instead of forwarding an orphaned suffix; 1 MiB credit window (paint bytes not credited); CLOSE reasons `exited`/`lost`/`killed`/`superseded`; detach = CLOSE — tests: split UTF-8, CSI and OSC at the attach boundary, alt-screen transitions, recovery after overflow. [cd, D8, D23, D46, RA-F1, RA-F2]
- [x] **M1.T10** Resize ownership (S) ⟵ T9: only the active GUI attachment sets size; hidden and headless terminals keep their last valid geometry; CLI reads never resize; a resize is serialized with VT writes and followed by the ordered `SIZE_APPLIED` marker before any post-resize DATA, and the mirror resizes at the marker; a stale attachment is superseded on reconnect — test: resize with output queued in both directions keeps mirror and daemon screens equal. [D46, RA-F9]
- [x] **M1.T11** Spawn plan (S) ⟵ T7: default shell (pwsh 7 → Windows PowerShell; Unix login shell), env from D22 (`TERM`, `COLORTERM`, `TERM_PROGRAM=zookeepr`, `TERM_PROGRAM_VERSION`, `ZOOKEEPR_TERMINAL_ID`, `ZOOKEEPR_ENV`, `ZOOKEEPR_SOCKET`, `ZOOKEEPR_BIN_DIR` prepended to PATH), strip list (`TERM_PROGRAM*`, `TMUX*`, `WT_SESSION`, `WT_PROFILE_ID`, `VTE_VERSION`, `KITTY_*`, `GHOSTTY_*`, as PLAN §Terminal environment), login vs non-login. [tc term::env, ar inject, D22, D24]
- [x] **M1.T12** Shell integration (M) ⟵ T11: scripts for bash, zsh, fish, pwsh (OSC 7 + OSC 133) and a cmd `PROMPT` with cwd; they chain existing hooks; written under the versioned core data dir (not a cache dir); one global switch (`[shell_integration] enabled`, no per-environment opt-out). [tc, D21]
- [x] **M1.T13** Windows app-side job hygiene (S): the app's bridge job is `KILL_ON_JOB_CLOSE | BREAKAWAY_OK` and holds only `core connect` bridges and disposable helpers; persistent children (daemon, keeper) are launched by `zookeepr::ipc` with explicit breakaway (M1.D5); one `CREATE_NO_WINDOW` helper for every non-PTY child (never combined with `DETACHED_PROCESS`, which ignores it). [tc, D10, RA-F3]

### Environments / WSL
- [x] **M1.W1** WSL discovery (S): registry `Lxss` (no process spawn) incl. registration GUIDs, `wsl.exe -l -q` UTF-16 fallback, `docker-desktop*` filter, user-hidden distros (`[environments] hidden`), default distro, running/stopped state, WSL-absent detection — discovery never boots a distro. [tc, pw, ar, D37]
- [x] **M1.W2** WSL deploy (M) ⟵ S5, D5: pipe the bundled `linux/zookeepr` into `~/.local/share/zookeepr/core/<ver>-<hash8>/zookeepr` (under the instance root when `ZOOKEEPR_HOME` is set): mkdir the versioned dir **and** `~/.local/share/zookeepr/bin`, verify byte length and SHA-256 before publishing the temp file (chmod 755, rename), delete temp files on failure, and **always** reconcile the `bin/zookeepr` link even when the binary exists; GC keeps the newest two — tests: empty home, truncated pipe, existing corrupt executable, missing link repair; a second app start does not redeploy. Start from S5's tested prototype (`docs/spikes/d-wsl.md` P3): [`spikes/s5-wsl/deploy.sh`](https://github.com/MojangPlsFix/zookeepr/blob/c46c8be8/spikes/s5-wsl/deploy.sh) (`check` on every start verifying length + SHA-256 and reconciling the link, `deploy` only on `missing`/`corrupt`, signal traps, age-limited `.z.*` sweep per PLAN), `s5-win deploy` for the app-side `wsl.exe` IO, and `run-deploy.sh`'s cases as the test list (empty home, stdin truncated, `wsl.exe` killed mid-pipe, wrong hash at full length, same-size bit flip, truncated binary, missing and wrong link, no redeploy on a second start, isolated `.zookeepr-home/<hash8>` root). [cd, tc, ar, D54, RA-F7, RS-F1]
- [x] **M1.W3** `zookeepr core connect` bridge (M) ⟵ D5 (WSL path also ⟵ W2): stdio ⇄ socket pump with autostart, used for **every** environment (native directly, WSL via `wsl.exe -d <distro> --exec …`); EOF on either end shuts down both directions, closes inherited handles and exits; the app waits up to 45 s for `welcome` and shows "starting WSL…"; errors as one JSON line on stderr. [cd, D7, D14, D46, RA-F20]
- [x] **M1.W4** Daemon-owned keeper (M) ⟵ W3, D8: the WSL daemon itself launches one hidden Windows-side `wsl.exe -d <distro> --exec … core keepalive` through interop (detached on the Windows side) before it reports any terminal as durable, whether started by the app or the CLI; the keeper connects with role `keepalive` and exits on daemon EOF; interop unavailable → results carry `persistence:"degraded"` and the environment shows it; a launcher whose job denies breakaway produces "terminals won't survive closing <launcher>". Per S5 (`docs/spikes/d-wsl.md` P1, P2, P6, P7; prototype [`spikes/s5-wsl/src/bin/s5.rs`](https://github.com/MojangPlsFix/zookeepr/blob/c46c8be8/spikes/s5-wsl/src/bin/s5.rs) `keeperd`/`keepalive`): launch with `WSL_INTEROP=/run/WSL/1_interop setsid -f <wsl.exe> …`, never the inherited `WSL_INTEROP`; find `wsl.exe` through `wslpath`/the automount root; `WSL_INTEROP` unset → `degraded` without a launch; `degraded` until the keeper's `hello`, 30 s connect deadline, relaunch backoff 0/1/2/5/10/30 s; the daemon stops reporting `durable` unconditionally. Tests to port: `run-headless.sh` (init, inherit and no-keeper control; keeper killed and relaunched) and `run-gui.sh` (Explorer/WT/VS Code chains, the inherit failure, outer jobs with and without breakaway). [cd, D7, RA-F8, RS-F2]
- [x] **M1.W5** Path helpers (S): Linux ⇄ `\\wsl.localhost`/`\\wsl$`/`\\?\UNC`, drive ⇄ automount root, refusal rules; port Herdr `wsl.rs`/`guest_path` tests with Apache-2.0 attribution. [tc, pw]
- [x] **M1.W6** Environment probe (S) ⟵ D6: once per daemon start: home, shell, login-shell PATH, automount root; git path/version lazily — no periodic probing, no login shell on hot paths. [tc, pw, OA-D13]

### UI
- [ ] **M1.U0** UI test harness (M) ⟵ S3: the harness of `ui/TEST-PLAN.md` — render, probe, scan, layout, perf and report helpers under `crates/zookeepr-app/tests/ui/`, the app's `ui-test` feature, `--fixture`, `ZOOKEEPR_TEST_UI_BACKEND` and `ZOOKEEPR_TEST_UI_REPORT`; the recipes `ui-test`, `ui-shots`, `ui-report`, `ui-golden-update`, `ui-golden-approve`, `ui-acs`, `ui-soft-vk` and `ui-soft-gl` (`ui-coverage` is M2.X5, and `ui-test` runs it once it exists); proves headless rendering on lavapipe, llvmpipe and WARP (TEST-PLAN §12). View models are `src/vm/*.rs`, never `src/ui/vm`. M1.X7 seeds `ci/test-hook-names.txt` with the `ui-test` feature, `--fixture` and the two variables, so U0 does not wait for X7. [ui/TEST-PLAN.md] **Open:** headless rendering is proven on lavapipe and llvmpipe only. The WARP pixel backend (`gpu-native-hidden`, TEST-PLAN §1.1/§12.3) has not been run on Windows, and the UI suite runs in no CI job.
- [x] **M1.U1** `fonts.rs` (S) ⟵ S3, B9: embed Geist, JetBrains Mono regular + italic, Symbols Nerd Font Mono ≥ v3.5.1 with licence texts; `ttf-parser` metrics and PUA lookup; a debug-build assert that `cod-claude`/`cod-openai` exist. [us, ul, D28]
- [x] **M1.U2** `theme.rs` (S): OLED tokens (true `#000`, 1 px hairlines, hover/cursor split), state colours + glyphs from D27, terminal palette `zookeepr-oled`; fixed, no user overrides. [us, ul, D27]
- [x] **M1.U3** Window bootstrap (S) ⟵ U0, U1, U2: black first frame on Windows and Linux; window bounds persisted in `ui.json`. [us]
- [x] **M1.U4** Root layout (M) ⟵ U3: persistent 44 px environment rail, collapsible panel (width and drag handle in M1.U25), boxed tab strip and one terminal; persist panel visibility; no right panel or splits. [ul, us, D26]
- [x] **M1.U5** Titlebar (M) ⟵ U4: on Windows the tab strip is the caption (46×32 buttons, Snap Layouts control areas, drag regions in gaps; port Herdr `titlebar.rs`); Linux requests SSD and falls back to CSD with buttons and edge resize. [ul, us]
- [x] **M1.U6** `sprites.rs` port from Herdr (S): box-drawing, block, braille, powerline; header "Derived from herdr-app …, Apache-2.0; modified". [us, D28]
- [x] **M1.U7** `grid_paint.rs` (L) ⟵ T2, U6: port `RowOp`, `row_ops`, `keep_rows`, `paint_grid` without bidi/links/images/search; device-pixel snapping; cursor styles (no blink); scroll indicator. [us]
- [x] **M1.U8** Cell metrics (M) ⟵ U1: ascent, descent, advance, underline from the bundled fonts with Ghostty's rule (cell height = round(ascent − descent + line gap): 8 × 17 px for JetBrains Mono at 13 px, `ui-spec metrics.terminal`); `[terminal] font_size` and `[terminal] line_height` (multiplier, default 1.0, 0.8–2.0, extra pixels split around the face) from `config.toml` (user, 2026-12-14); zoom via Ctrl+wheel and palette (no zoom chords). [us, ul]
- [x] **M1.U9** Nerd Font icon fitting into 1 or 2 cells (S) ⟵ U1, U7: the M0.B9 font fixture becomes a regression check at 100/125/150/200 % scale. [us, RS-F21] (AC-TYPE-13's golden stays `advisory` until the user approves the baseline.)
- [x] **M1.U10** `terminal_view.rs` (L) ⟵ T3, T4, U7: focus, keys → encoder, mouse/scroll → encoder, selection + copy, bracketed paste, IME preedit via `EntityInputHandler`, visible-only painting, 6 ms drain pacing. [us]
- [ ] **M1.U11** Dead-key / IME matrix (M) ⟵ U10: US-Intl and DE dead keys on Windows, X11 and Wayland/WSLg, and a CJK IME on Windows; the Linux CJK IME runs on a native Linux host or VM as manual `human-pending` evidence in `docs/checklists/release-evidence.md` (WSLg is a known limitation); vendor-patch only if broken (then log it in the root `PATCHES.md`). [us] **Open:** the matrix has not been run: AC-TERM-11 / MAN-IME (dead keys on Windows, X11 and WSLg Wayland; the Windows CJK IME) needs a manual run on the dev box, recorded in `docs/checklists/release-evidence.md`. The German layout, AltGr and dead-key steps are in `docs/checklists/u11-dead-keys.md`; their automated half (layout-aware keymap, AltGr text, Windows dead keys left to the platform) and the vendored keyboard-mapper patches (`PATCHES.md`) are done.
- [x] **M1.U12** Attach manager (M) ⟵ W3, T9, T10: one `zookeepr core connect` child per environment (native included), attach only the visible tab plus an LRU of 2, free mirrors on detach, resize only from the active attachment; the app mirror never answers queries. [cd, D8, D14, RS-F15]
- [x] **M1.U13** Tab strip (M) ⟵ U4: content-sized tabs 88–200 px; title sanitization (OSC title, spinner strip, rename); close slot; `+` chooser (shell in M1); horizontal scroll keeping the active tab in view (no `+N` chip); drag reorder and `tab.move_left/right` persisted via `terminal.update`; tab rename; the chooser preselects the last-used kind. [ul]
- [x] **M1.U14** Close semantics (M) ⟵ U13, U19: `tab.close` (`Ctrl+Shift+W`) kills via the daemon with a confirmation when a foreground child runs; exit 0 closes the tab, non-zero keeps `[exited N]`; closing the window destroys the window and GPU resources and keeps the tray client connected; palette action "Quit and stop all terminals" stops every core. [ul, D12, RS-F15]
- [x] **M1.U15** Connection states (M) ⟵ U12: frozen dimmed frames, input gated, reconnect banner, backoff + spawn-if-absent (through `core connect`), full resync on reattach, "core not running" fallback, `persistence:"degraded"` marker. [ul, cd, D7]
- [x] **M1.U16** Environment rail (S) ⟵ W1: persistent environment icon buttons, attention badges, stopped/starting states, search, settings and usage icons at bottom; keyboard navigation. [ul, D26]
- [x] **M1.U17** Environment chooser + stopped-distro row (S) ⟵ U16, U19: palette `Environment: <name>` entries (moved here from M2.U2); notice row + palette confirmation → start distro; audit that no UI path runs `wsl.exe` or touches UNC paths for a stopped distro. [ul, D37, RS-F15]
- [x] **M1.U18** `text_input.rs` (M): single-line input with IME, selection, clipboard (from the gpui `input` example). [us]
- [x] **M1.U19** Palette core + action registry (M) ⟵ U18: `palette.rs` actions and confirmation modes with a fuzzy scorer; `actions.rs` registry whose ids equal CLI method names where both exist; the default keymap is PLAN §Keybindings (canonical); `[keys]` rebinding / `"none"`; rebinding under `[keys]` is the only fix for harness collisions (e.g. Pi's `Ctrl+Shift+P`/`O` on Linux); root dispatcher (palette → global → focused list → terminal); only `Ctrl+Shift+<key>` and `Ctrl+Tab`/`Ctrl+Shift+Tab` (positional tab switching) are global (D29). [us, ul, RS-F20]
- [x] **M1.U20** `config.toml` (S): commented defaults template on first run, serde defaults, unknown keys warn, reload on focus and via "Reload config", "Open config" and "Open logs folder" actions; sections and keys exactly as PLAN's sketch (`[app]`, `[terminal]`, `[shell]`, `[shell_integration]`, `[environments]`, `[resume]`, `[agents]`, `[notify]`, `[usage]`, `[ui]`, `[keys]`, `[log]`). [ar, pw, D52]
- [x] **M1.U21** App single instance + activation (S) ⟵ D9, U12: `app.lock` in the app state dir; a second launch sends `app.activate` through the native core, the running app focuses its window, the second process exits; the app handles `focus_requested` and pushes `app.view` on focus/visibility/selection changes. [ar, D9, D44, RA-F16]
- [x] **M1.U25** Resizable panel (S) ⟵ U4, D9 `ui.json`: drag handle on the panel's right edge, default 220 px, clamped 180–400 px, width written to `ui.json` on drag end and restored at start, double-click resets to 220; keyboard focus ring and hit area ≥ 6 px; collapse/restore keeps the stored width. [ul, us, D26]
- [x] **M1.U22** Minimal project list (S) ⟵ D11, U4: flat panel list of plain-folder projects, selection, palette "Add project" path prompt; tabs belong to the selected project. Grows into the PROJECTS tree in M2.U1. [RS-F15]
- [x] **M1.U23** Tray and close-to-tray (M) ⟵ U3, U12, U21: Windows `Shell_NotifyIconW` via `windows-sys`; Linux StatusNotifierItem over D-Bus using `ksni` (assess transitive dependency and runtime cost, avoid a second async runtime). Destroy window and GPU resources but keep app and daemon-event connections alive; tray menu Open, Quit (cores keep running), Quit and stop all terminals. No SNI host: quit on close, cores keep running. Test reopen, both quit actions and no-host fallback. [D12]
- [x] **M1.U24** Start at login (M) ⟵ U20, U23: `app.start_at_login = true` by default, Windows HKCU Run entry and Linux `~/.config/autostart/zookeepr.desktop`; start tray-only, toggle updates registration, and test enable/disable and login. Implement in M1 so background lifecycle is usable from its introduction; M3 adds D42 agent recovery. [D12, D42]

### CLI
- [x] **M1.C1** CLI skeleton (M) ⟵ D5: clap derive, `zookeepr <noun> <verb>`, JSON envelope `{ok:true,result}` / `{ok:false,error:{code,message,hint?}}`, exit codes 0/1/2/3, socket permission errors, and any connect failure inside a managed terminal (`ENOENT`, `ECONNREFUSED`, `EACCES`, `EPERM`; D43, exit 3), mapped to `sandbox_denied` (hint: rerun with escalated permissions); no daemon for unmanaged callers → autostart, then `unavailable` on failure, `--version`, caller context from `ZOOKEEPR_SOCKET`/`ZOOKEEPR_TERMINAL_ID`; per-method deadlines from PLAN (10 s default, overrides covering each long operation's full bounded execution); long operations return an op id first, and a method deadline exits 1 with `timeout` plus the op id in `hint` (fetchable via `op.result`; a connect timeout is exit 3) instead of inviting a blind retry; `core serve|connect|keepalive|stop|restart [--if-idle]|status` over the management envelope — `zookeepr core status` with no daemon returns exactly `{"ok":true,"result":{"running":false}}`, exit 0, without autostarting. [ag, ar, D43, D44, RS-F6, RS-F7]
- [x] **M1.C2** `project add|list|remove` for plain folders (S) ⟵ C1, D11: `--folder`, `--name`, `--focus` per PLAN's command table; git projects arrive in M2.C1. [RS-F15]

### Tests / perf
- [x] **M1.X1** Real-PTY integration tests (M) ⟵ T5, T6, T9, X7: Linux and Windows (bundled ConPTY) spawn/resize/kill/exit-code; daemon ↔ client over a real socket in a temp `ZOOKEEPR_HOME`; the raw-mode probe program (disables canonical mode and echo, writes DA1, DSR and `OSC 7501;?`, reads each reply to its protocol terminator under a deadline, asserts exactly one valid reply — DA1 = `CSI ? 62 ; 22 c`) run detached and attached; an OSC 52 write produces no clipboard event. The probe (`zk-probe`), `TestHome` and `TestApp` come from the testkit (M1.X7), not per-crate `tests/support/` code. [ar, RA-F23, RS-F15]
- [ ] **M1.X2** Benchmarks and passthrough checks (M) ⟵ U10, U12, W4: the PLAN budget rows that exist by M1 (`cat` 100 MB on Linux, Windows native inbox vs bundled, WSL; idle wakeups; first frame; attach paint of a 10k-line history and an alt-screen agent natively and over `wsl.exe`; private memory of app with visible + LRU 2 mirrors, RSS of daemon, `core connect` and keeper, separately and together); OSC 7/133/7501/9 through ConPTY (pwsh) and in WSL (bash); Windows interop from WSL children; Shift+Enter in Claude Code and Codex in all three environments; keymap collisions for Claude, Codex, Pi and omp (global chords, positional `Ctrl+Tab`, readline digit arguments passed through, multiline input) — numbers in `docs/perf.md`. [tc, RS-F12, RS-F20] **Open:** the Linux and Windows-native `just perf` rows are in `docs/perf.md`. Not done yet:
  - WSL rows (`ZOOKEEPR_PERF_WSL_DISTRO`: `cat`, attach paint over `wsl.exe`, in-distro memory and wakeups, product total).
  - One Windows FAIL row: the NVIDIA first frame (exception pending, see M0.S3).
  - Linux rows not run: UI fps during `cat`, cold first frame, app memory with 1 visible terminal and with visible + LRU 2 (AC-BUD-06/07).
  - The OSC 7/133/7501/9 passthrough checks through ConPTY and WSL, and Windows interop from WSL children.
  - Shift+Enter in Claude Code and Codex in all three environments.
  - The harness keymap-collision checks.
- [x] **M1.X3** Isolation sentinel test (S) ⟵ D1, D5, W2: with sentinel real-home dirs (`~/.claude`, `~/.agents`, credential files, XDG dirs) made read-only and fingerprinted, a full daemon + CLI + deploy run under a temp `ZOOKEEPR_HOME` changes nothing outside it; two homes with the same basename map to different WSL instance roots and units. S5 ran this check by hand under systemd and `setsid` ([`spikes/s5-wsl/run-linux.sh`](https://github.com/MojangPlsFix/zookeepr/blob/c46c8be8/spikes/s5-wsl/run-linux.sh): two homes with basename `home` get units `…-1ff21a4b-…` and `…-f6572060-…` and separate sockets; a caller-only variable never reaches the daemon; a hashed `find -printf '%p %y %m %s %T@'` fingerprint of a sentinel home with `~/.claude/.credentials.json`, `~/.agents/skills`, `~/.config` and `~/.local/state` stays unchanged); X3 turns it into the automated test. [D52, RA-F18, RS-F17]
- [x] **M1.X4** Protocol e2e (M) ⟵ T9, T10, W3, X7: repeated stream overflow while output continues with split sequences (exit criterion); resize with queued output; all-or-nothing logical input and `input_rejected`; bridge EOF semantics with a slow reader, XOFF from the program, a large paste, and abrupt GUI death (bridge exits, client count drops, idle exit still happens). [D46, RA-F1, RA-F2, RA-F9, RA-F20]
- [x] **M1.X7** Test-only crate `zookeepr-testkit` (L) ⟵ D5, D6, W3: `crates/zookeepr-testkit/` (`publish = false`; a `[dev-dependencies]` entry only; depends on `zookeepr-proto` and `zookeepr-vt`, never on `zookeepr` or `zookeepr-app`, so it drives their **binaries**; threads, no async runtime, so the `tokio` ban holds). Contents: `Instance` / `TestHome` (short `<h>`, fake HOME with fingerprinted sentinels, mini install dir, `bootstrap.toml`, autostart or direct `core serve`), `DaemonHandle` (pid + start time, `kill9`, `wait_exit`, `core_status`), `TestApp` and `Mirror`, `Cli` (unmanaged and managed), `Clock` (virtual time across daemons), `Journey` with `#[zk_journey]` (steps tagged with AC ids, `timeline.jsonl`), artefacts on failure, a process registry with subreaper / job-object cleanup and the leak check, `ZOOKEEPR_TEST_SCALE` and `ZOOKEEPR_TEST_SEED` (testkit-only knobs, never passed to the daemon), and the helper binaries `zk-test-block`, `zk-probe`, `zk-emit`. Daemon-side hooks, all behind `test-hooks` and listed in `ci/test-hook-names.txt`: `ZOOKEEPR_TEST_CLOCK=virtual` + wire `test.clock`, `ZOOKEEPR_TEST_BOOT_ID_FILE`, `ZOOKEEPR_TEST_BUILD`, `ZOOKEEPR_TEST_HOLD` + `test.release` (through the existing `Clock` seam, outside the mutation scope). It also creates `ci/test-hook-names.txt`, the single list of hook names (every `ZOOKEEPR_TEST_` name in PLAN §Test hooks, the `test-hooks` and `ui-test` features, `--fixture`, `test.clock`, `test.release`, `test.screen_dump`, `--e2e-control`, `test/bootstrap.toml`), and `just no-test-hooks`, which AC-ENV-18, AC-BUILD-19 and `release.yml` all run; `justfile` recipes `test-unit`, `test-int`, `e2e`, `e2e-build` (binaries into `target/e2e/bin/`), `e2e-acs`, `e2e-artifacts`; nextest profiles `int` and `e2e` (`retries = 0`); the testkit rule added to `just boundary-check` (`cargo tree --workspace -e normal,build -i zookeepr-testkit` prints nothing, no `[dependencies]` entry); the AC *Test* paths re-pointed from `crates/zookeepr/tests/support/` and friends to the testkit. The testkit has its own unit tests (`just test-unit zookeepr-testkit`). [testing/E2E.md §2, §6, D14, D18b]
- [x] **M1.X9** M1 journeys and int suites (M) ⟵ X4, X7: E2E-03, E2E-04 (step 1) and E2E-11 at wire level through `TestApp`/`Mirror`/`Cli`/`DaemonHandle` on Linux, and on Windows E2E-03, E2E-04 (one crash) and E2E-11; the M1 parts of INT-08, INT-09 and INT-11. The window, tray and banner steps of these journeys, and the rest of the former M1 journey list, are M2.X4. Each journey cites its AC ids; the matching unit or `fast_*` regression test lands with any bug a journey finds. [testing/E2E.md §3, §7]
- [x] **M1.B1** E2E PR jobs in `ci.yml` (M) ⟵ X7, M0.B6: `int-linux` and `e2e-linux` (2 shards each; pinned image `ci/images/linux/Dockerfile`, lavapipe, `dbus-daemon`), `int-windows` and `e2e-windows`, `linux` and `windows` extended with `just test-unit`, `just e2e-build` and the `cargo nextest archive` artifacts, and `test-policy` (the no-retry check, `just no-test-hooks`, the testkit boundary rule, "no `fast_*` target imports the testkit"; the `just e2e-coverage`/`ui-coverage` lints and the quarantine checks join in M2.X5 and M2.B1); the recipes `win-test-int` and `win-e2e`; `ci-lint` updated for the new jobs (AC-BUILD-10); runtime budgets enforced: PR Linux ≤ 10 min warm, Windows ≤ 15 min, over budget fails with `budget exceeded`. Needs the GitHub repo (user action). [testing/E2E.md §1.3, §5.1]

---

## M2 — Projects & worktrees

**Goal:** Each daemon owns its environment's git projects and worktrees through the `git` CLI; the sidebar shows them; worktrees are created and removed safely from the palette and the CLI.

**Depends on:** M1.

**Exit criteria**
- `zookeepr project add ~/src/app` in WSL: the sidebar shows `app` with its main checkout and every linked worktree from `git worktree list --porcelain`, each with branch, dirty `*` and `↑n ↓m`.
- Palette "New worktree" `feat/login` creates `~/src/app.worktrees/feat-login` from `origin/main` after a best-effort fetch (≤ 10 s; works offline); no git config is written. New, existing local and remote branch sources are supported; a branch checked out anywhere opens its existing worktree.
- `zookeepr worktree remove` refuses the main checkout, a locked worktree, the caller's own worktree, and a dirty worktree without `--force`; it closes the worktree's tabs, waits for exit, keeps the branch; `--delete-branch` uses `git branch -d`.
- Rows show ahead/behind against the upstream only; no `branch.<b>.base` is written and no base ahead/behind is shown.
- Manual groups and project/worktree aliases persist across restart; worktrees can be moved into and out of groups. Edit modals rename projects, groups and worktrees; optional project/group icons and colours survive restart and tint only icons.
- Projects and worktrees can be reordered from the keyboard; the order survives restart.
- With the window unfocused for 10 min, no `git` process starts (checked in `core.log`).
- A native Windows repo on `C:` works with `git.exe` and no console window flashes.
- Two WSL distros get separate `envs/wsl-<hash8>.json` snapshots; renaming or unregistering a distro neither collides nor leaves a stale entry shown as live.
- **E2E and integration tier.** In the PR fast tier: the journeys deferred from M1 (M2.X3, M2.X4): E2E-06 (mismatch steps), E2E-13 (a, c, e; Windows), E2E-14 (10 MB flood), E2E-16, the M1 slice of E2E-17, the window, tray and banner steps of E2E-03 and E2E-04 step 1, and INT-15; the M1 parts of E2E-20 and E2E-21 (WSL) run in the WSL jobs of M3.B2 (WSL1 in CI, WSL2 locally); and E2E-01 steps 1–4 (first run → project → new, local and remote-tracking worktrees), E2E-07 (refusals for main, dirty and locked; a wait-exit timeout leaves the worktree intact), E2E-08 (reuse of an existing worktree inside and outside `<repo>.worktrees/`) and E2E-09 (groups, aliases, icons, colours and order survive restart, crash and app relaunch) on Linux, with the Windows column nightly; INT-04, INT-06 (the nightly git matrix) and INT-12 pass; `e2e-nightly.yml` exists and is green on `main` (M2.B1).
- The nightly mutation job (`mutants-nightly.yml`) runs sharded on `main`, publishes `mutants.out` and the report, and `docs/mutation-baseline.md` records the first caught ratio for the logic modules built so far; `mutants-canary` proves the PR gate goes red on a seeded untested function (M2.X2, D18a).
- `just e2e-coverage` and `just ui-coverage` run in the `test-policy` job (M2.X5); `flake-hunt` and the quarantine policy are live (M2.B1).

### Daemon / model
- [x] **M2.D1** Workspace model, git (M) ⟵ M1.D11: extend the M1 model with git projects (main checkout) and Worktree records; same-physical-path guard; user-defined stable order for projects and worktrees; CRUD + `upsert`/`remove` events; all wire types in `zookeepr-proto`. [pw model, cd, D31, D44]
- [x] **M2.D2** App view state + env snapshots (M) ⟵ D1: per-environment selection (project/worktree/tab) in `ui.json`; cached last snapshot per environment in `envs/native.json` / `envs/wsl-<hash8 of registration GUID, else of name>.json` storing the logical id `wsl:<distro>` and last-known name inside; connect to an environment lazily on selection — tests: two distros, distro rename, unregister and re-register. [cd, D9, D52, RA-F22, RS-F3] Selection and the cached tree/tabs restore at start (stale, muted, until the core answers); a stopped distro is drawn from its snapshot and is never connected before its confirmed start (D37), so selection connects nothing; running ones connect at start as in M1 (the boot rule is M3.A13). Tests: `vm/ui_state/tests.rs`, `vm/env_snapshot/tests.rs`, `tests/env_snapshot.rs`, `tests/ui/env_snapshot.rs`.

### Git
- [x] **M2.G1** Porcelain parsers with fixtures (M): `worktree list --porcelain` (newline and `-z`), `status --porcelain=v2 --branch -z`, `for-each-ref` NUL format, RS-separated batch output. [pw]
- [x] **M2.G2** Project resolution (M) ⟵ G1, D1: main checkout (a path inside a linked worktree resolves to main), plain-folder fallback, unique display names. Bare-repository layouts are deferred. [pw, D37]
- [x] **M2.G3** Worktree listing (S) ⟵ G2: always re-read from git; drop vanished, add new; main first, then user order. [pw, D26, D31]
- [x] **M2.G4** Status refresh (M) ⟵ G1: one batched script per project on Linux/WSL, per-worktree calls on Windows, through the internal runner (M1.D10); `--no-optional-locks`; single-flight per project with one pending rerun; auto-downgrade to `-uno` on slow repos. [pw, D32]
- [x] **M2.G5** Refresh triggers (S) ⟵ G4: OSC 133 D, OSC 7, agent state changes, mutations, window focus (from `app.view`); 60 s fallback for the active project only while focused; no fs watchers. [pw, D36]
- [x] **M2.G6** Git integration tests with real `git` in temp repos (M) ⟵ G2: add/list/remove worktrees, dirty, locked, detached HEAD. [ar §11]

### Projects / worktrees
- [x] **M2.P1** Worktree create (M) ⟵ G3: slug and branch rules (Windows device names escaped in the native env), sibling `<repo-parent>/<repo>.worktrees/<slug>` (no override), no branch prefix; best-effort fetch of origin default (fixed 10 s, no config keys), `--from` or `origin/<default>` → local default → `HEAD`; no git config written; idempotent; per-project mutex. [pw G8–G11, OA-D1, OA-D5, D33]
- [x] **M2.P6** Worktree remove (M) ⟵ G3: guards (main, locked, `caller_inside`, dirty without `--force`), unpushed warning, close terminals and wait ≤ 10 s, `git worktree remove`, branch kept unless `--delete-branch` (safe `-d`), `leftover_path` reported; returns an op id and the CLI deadline covers bounded removal; prunable worktrees are shown as such and there is no prune action. [pw G12–G16, D35, RS-F7]
- [ ] **M2.P8** Groups and aliases (M) ⟵ D1, G3: manual project folders one level deep, create/rename/remove and move membership, project/worktree aliases and optional project/group icon (`{"nf":"<name or U+XXXX>"}` or `{"image":"<path>"}`) and colour (swatch name or `#rrggbb`) in `workspace.json`; keep branch visible. Include protocol and CLI `project rename`, `worktree rename`, `worktree move --group`, `group create|rename|remove`, with `--icon <name|U+XXXX|path>` and `--color <swatch|#rrggbb>` on project rename and group create/rename per PLAN; test persistence and clearing choices. [D31] **Open:** done on folder projects (`project_metadata.rs`, `cli_worktree.rs`, `model_serde.rs`). The git-worktree criteria have no tests yet: AC-PROJ-22 (no automatic grouping), AC-PROJ-23 (a worktree alias keeps its branch and directory) and AC-PROJ-24 (metadata never touches git, `tree_digest`).
- [x] **M2.P9** Worktree sources and reuse (M) ⟵ P1: create from a new, existing local, or remote tracking branch; inspect all git-listed worktrees, including outside the sibling `<repo>.worktrees` directory, and open an existing checkout rather than creating another. Exercise all three sources and reuse from UI and CLI. [D33a]
- [x] **M2.P7** Project add/remove, git (S) ⟵ G2: environment from flag, UNC path (GUI selection only), caller's `ZOOKEEPR_ENV` or the selection; remove forgets the project and deletes nothing on disk. [pw §7]

### UI
- [x] **M2.U4** Panel search and Go to project (M) ⟵ U1, P8: filter projects, groups and worktrees by name, alias or branch; `Ctrl+Shift+S` focuses search; palette Go to project navigates across environments. [D30b]
- [x] **M2.U1** PROJECTS tree (M) ⟵ D1, M1.U22: `uniform_list` project/worktree rows with branch, `*`, `↑↓`; collapse; distinguish selection, cursor and hover without left bars or tinted blocks; ↑/↓/←/→/Enter/Esc keyboard nav; `Delete` → remove confirmation; reorder actions persisted in `workspace.json`; `worktree.next/prev` (`Ctrl+Shift+]`/`[`), `sidebar.focus` (`Ctrl+Shift+E`). [ul, us, D26, D27, RS-F19]
- [x] **M2.U2** Palette modes (M) ⟵ M1.U19: jump (env › project › worktree › tab; tab search across environments is Go to session, M3.U11), prompts (new worktree name/base, add project path with completion via `fs.complete`, rename tab), new-tab chooser. [ul, us]
- [x] **M2.U3** Flows (M) ⟵ U1, U2, P1, P6: add project from palette, new worktree (`Ctrl+Shift+N`) with source chooser and reuse of existing checkout (a created worktree opens one focused shell tab; no program or prompt step, user 2026-12-14; mockup `f3-new-worktree-agent` superseded), remove worktree/project; palette and modals dim background with a black scrim; "Open in Explorer" via `wslpath -w`. [ul, pw, D27, D33a]
- [ ] **M2.U5** Edit modal and icon/colour picker (L) ⟵ U1, P8, M1.U18: rename project, group or worktree in a small modal; new group uses the same pattern. Focus the name field, Enter saves, Esc cancels, and validation errors appear below it. Projects and groups have separate labelled icon and colour rows: 48 curated Symbols Nerd Font glyphs (30 animals, 18 general), full-set glyph-name search or pasted codepoint, PNG/SVG file icons shown untinted at 16 px; eight muted swatches, none and a custom colour via a compact SV-square + hue-strip picker linked to a hex field; curated icons lead with animals. Colour tints only glyph icons. Embed a lazily decompressed full glyph-name table from the bundled font release (estimated 100–300 KiB compressed; measure actual binary cost); exercise keyboard access, custom choices, persistence and clearing. [D31, design notes R6] **Open:** the modal, picker and 71 KiB `glyphnames.deflate` table are in. Still missing: tests for AC-MODAL-03 (title, no header/footer), 10 (Enter/Esc, no key hints painted), 12 (button layout), 19 (flat picker handles), 21 (Edit group structure) and 25 (rename is never inline); the binary-size cost is not recorded; goldens AC-MODAL-32–36 stay advisory.

### CLI
- [x] **M2.C1** Project/worktree verbs (M) ⟵ P1, P6, P7, P8, P9: `project add|list|remove|rename`, `worktree list|current|create|remove|rename|move`, `group create|rename|remove`; create supports `--branch`, `--from`, `--existing`, `--agent`, `--prompt` (agent launch implemented in M3.A12); use PLAN's JSON shapes and error codes; caller environment only. [pw, ag, D44, RS-F6]

### Tests
- [x] **M2.X1** Git fixtures and M2 journeys (M) ⟵ M1.X9, G6, P1, P6, P8, P9, U3: the `Repo` builder in the testkit (template repos copied per test, fixed identities and dates, bare origin, `linked_elsewhere`, `make_dirty`, `lock`, `tree_digest`, isolated `GIT_CONFIG_GLOBAL`) and `git-shim`; E2E-01 steps 1–4 (first run → project → new, local and remote-tracking worktrees), E2E-07 (refusals for main, dirty, locked; a timeout leaves the worktree intact, with `ZOOKEEPR_TEST_HOLD=worktree.create|worktree.remove.wait_exit`), E2E-08, E2E-09; INT-04 (concurrent CLI clients), INT-06 (porcelain fixture matrix, `just git-fixtures-record`) and INT-12. [testing/E2E.md §2.3, §3, §4] **Open:** `git-shim` and INT-12's suites exist. Missing:
  - the testkit `Repo` builder (`zookeepr-testkit/src/repo.rs`) and the M2 slices of E2E-01 (steps 1–4), E2E-07,
    E2E-08 and E2E-09 exist, with `ZOOKEEPR_TEST_HOLD` + `test.release`; the daemon suites still use their own
    `crates/zookeepr/tests/git_fixture/`;
  - INT-04 (`crates/zookeepr/tests/concurrent_cli.rs`), `just git-fixtures-record` and `just git-fixtures-check`
    (INT-06 for the git on `PATH`; the version matrix itself is M2.B1's `git-matrix` job) exist;
  - the M2.D2 steps (AC-PERSIST-24, AC-PROJ-33, the restored selection in E2E-09) are in.
- [x] **M2.B1** Nightly workflow (M) ⟵ M1.B1, M2.X1: `e2e-nightly.yml` (`int-linux-full` and `e2e-linux-full` × 4 shards at `ZOOKEEPR_TEST_SCALE=nightly`, `int-windows-full`, `e2e-windows-full`, `systemd-linux`, `offline-guard`, `git-matrix` over git 2.31.8 / 2.36.6 / distro / latest with `ci/images/git/Dockerfile`, `shell-matrix` for INT-07, `flake-hunt` × 5 seeds, `report` → `e2e-report.md`), `test-weekly.yml` (`flake-review`), artefact retention, and the quarantine policy (`QUARANTINE.toml`, issue link, 14-day expiry, 2 % cap, never-quarantinable ACs). Later milestones add their journeys to the same jobs. [testing/E2E.md §5.1, §5.4, §5.6] **Open:** the dispatch run (throwaway branch) is green except real failures owned elsewhere: `e2e_journeys::e2e_17::e2e_17_isolation` (Linux container, every seed: something under the fake HOME changed), `int_protocol::resize_with_queued_output` at `nightly` scale (its own `emitted < 3 MiB` precondition fails), `shell_integration::scripts_in_versioned_dir_rc_untouched` under pwsh 7.6 (`linux-latest`: plain pwsh does not exit within 5 s) and an `OpenConsole.exe` leak in `cli_worktree::selector_resolution_and_ambiguity` (Windows, intermittent), `worktree_create::listing_midway_through_an_add_is_listed_again` under git 2.31.8 (its fixture runs `git worktree add --lock --reason`, newer than 2.31), and a `flake-hunt` flake of `e2e_14::e2e_14_flood_visible_tab` (seed 2: the flood did not end). No Windows INT-07 test exists yet, so `shell-matrix (windows)` runs none. `e2e-wsl` and `wsl-image-refresh` are M3.B2.
- [x] **M2.X2** Mutation nightly, report, canary and checks (M) ⟵ M0.B10, M1.D4, M1.D6: everything M0.B10 leaves out. `mutants-nightly.yml` (daily + dispatch, 8 shards of `cargo mutants --shard k/8 --sharding round-robin --no-shuffle --jobs 2`, `mutants-shard-k` artifacts, a `report` job that publishes `report.md` + `report.html` and fails below 90 %); `ci/mutants-report.sh` and the recipes `mutants`, `mutants-report`; `mutants-skips-check`, `mutants-scope-check` (with `ci/mutants-scope.toml`) and `mutants-filter-check`, added to the `mutants-pr` job; the `mutants-canary` job and `just mutants-canary` (a seeded untested function turns the gate red, its tested version green, a hang-prone fixture counts as caught) with the fixtures under `ci/` and `ci/tests/mutants_*.sh`; the `ci-lint` rule `mutants-nightly-shape`. Run it once on the M1 logic modules (`zookeepr-proto` codec/layout, daemon decisions, `store/**`, `env/**`, VT-free session logic, the app's `src/vm/*.rs`) and record `docs/mutation-baseline.md`: mutant counts per outcome, ratio, suite wall time, shard time and the shard count chosen so each shard has ≥ 10 mutants; fix survivors with stronger tests (a skip only with a `// mutants:` reason) until the ratio is ≥ 90 %. Until this lands, the skip-reason rule is checked in review. [D18a]
- [x] **M2.X3** `AppDriver` and the app's headless control channel (M) ⟵ M1.X7, M0.S3, M1.U12, M1.U15, M1.U21, M1.U23: `zookeepr-app --e2e-control stdio` (JSON lines on inherited stdin/stdout, so the app gains no socket code): `keys`, `type`, `click`, `action`, `query`, `wait`, `window close|focus|size`, `tray open|quit|quit_and_stop`, `toast activate`, `advance`, `bridges`; the app built with `ui-test,test-hooks`, the UI loop pumped by control requests and by real connection-thread wake-ups, the production `CoreTransport`, and a recording `PlatformServices` (tray model, toasts, autostart under `<h>/autostart/`); `AppDriver::kill` and relaunch; `FakeSessionBus` (private `dbus-daemon`) for the Linux tray suites (INT-15, E2E-16). Falls back to a hidden window or `weston --backend=headless` if M0.S3 says the headless window cannot be pumped. `--e2e-control` is listed in `ci/test-hook-names.txt`. [testing/E2E.md §2.6, D18b]
- [x] **M2.X4** Journeys deferred from M1 (L) ⟵ X3, M1.X9, M1.U14, M1.U23, M1.U24, M1.T12: E2E-06 (mismatch steps), E2E-14 (10 MB at `pr` scale, 100 MB nightly), E2E-16, the M1 slice of E2E-17 and the window, tray and banner steps of E2E-03 and E2E-04 step 1 on Linux; on Windows E2E-13 (a, c, e; b, d, f nightly) with `ZOOKEEPR_TEST_CONPTY=inbox` and `ZOOKEEPR_TEST_JOB` (Windows-only hooks, appended to `ci/test-hook-names.txt`); INT-15; the M1 parts of E2E-20 and E2E-21 in the WSL jobs of M3.B2. Each journey cites its AC ids. [testing/E2E.md §3, §7] **Open:** not started. The testkit has `journeys/e2e_03`, `e2e_04` and `e2e_11` (wire level) only; no E2E-06, 13, 14, 16 or 17, no window/tray/banner steps, and no INT-15 `tray_lifecycle`. The Windows-only hooks `ZOOKEEPR_TEST_CONPTY`/`ZOOKEEPR_TEST_JOB` are listed in `ci/test-hook-names.txt`, but no code implements them.
- [x] **M2.X5** Coverage lints (S) ⟵ X4, M1.U0: `just e2e-coverage` (every AC id in E2E.md §7 exists; every `e2e`/`integration`/`windows`/`wsl` criterion appears in §7.2 or §7.3; every journey whose milestone is reached has an `e2e_<nn>_*` test whose `#[zk_journey]` AC list equals its row) and `just ui-coverage` (TEST-PLAN §6), both added to the `test-policy` job and, for `ui-coverage`, to `ui-test`. [testing/E2E.md §6, ui/TEST-PLAN.md §6] **Open:** the UI criteria and scenario fixtures missing when `ui-coverage` was introduced are listed in `ci/ui-coverage-allow.txt` (shrink-only); each UI task removes its entries as it adds the tests and fixtures.

---

## M3 — Agents

**Goal:** Agents launched in any environment report status via OSC 7501, auto-resume after daemon loss, surface attention in the sidebar and window, and can drive zookeepr through the `zookeepr` CLI and its skill.

**Depends on:** M2.

**Exit criteria**
- For each harness (`claude`, `codex`, `pi`, `omp`) × environment (Linux, `wsl:<distro>`, Windows native): `zookeepr agent spawn <harness> --worktree <w> --prompt "…"` opens a tab with the harness icon, without stealing focus. Status goes working (blue spinning arc) → blocked (amber glyph) on a permission prompt → working → done (green glyph) at turn end; an interrupted run shows idle, never done. Versions and results go in `docs/harness-matrix.md`.
- With the window unfocused, a newly blocked agent sets the title to `(1) zookeepr`; there is no taskbar flash or urgency hint and BEL never raises attention.
- With the window closed to tray, blocked/error and unfocused completion notifications appear by default, are limited to one per terminal per 5 s, and clicking opens the exact tab; `notify.show = "off"` suppresses them. Test Windows with the AUMID shortcut and Linux with a notification service.
- At login the tray app boots only distros with cached live agents plus the selected environment; no daemon is registered for autostart.
- `kill -9` the daemon while a Claude agent works: after reconnect the tab shows `↻ (resuming)` and runs `claude --resume <uuid>`; shells return in their last cwd; a `npm run dev` tab returns as a shell with "previous command … not re-run". A resumed agent the user quits cleanly is not retried. Three crashes within 5 min → safe-mode banner, nothing resumes until "Resume all" (or `zookeepr agent resume --all`).
- `zookeepr agent wait <t> --until turn-end` returns within 1 s of the completion transition with its reason (`done`, `error`, `interrupted`, `blocked`, `exited`), returns on `working → blocked` with `reason:"blocked"` while `completion_gen` stays unchanged (D38), and returns `timed_out:true` after 110 s; `--until` accepts only `turn-end`.
- With the app closed, `zookeepr agent spawn claude --cwd .` from a WSL shell autostarts the daemon and its keeper; every WSL window is closed for ≥ 3 min; the agent is still running and its tab is there when the app opens.
- A worktree created from the CLI with `--agent` and `--prompt` starts the requested agent immediately, including when reusing an existing checkout.
- Inside a managed terminal, `zookeepr skill` prints the guide. Nothing is written to `~/.claude/skills` or `~/.agents/skills` until the user installs: from the Agent skills page (or `zookeepr skill install`) both targets of that environment get a marked stub (under the instance skill roots when `ZOOKEEPR_HOME` is set), the page shows Installed, Update and Remove work, and a hand-edited or unmarked file shows "Modified by you" and is never overwritten.
- **E2E and integration tier.** Every journey of M1–M3 passes in its tier: E2E-01 complete (agent blocked → notification → focus → done → seen), E2E-02 (an agent drives zookeepr from its terminal while the window is closed), E2E-04 steps 2–5 (resume order, failing-resume backoff, crash loop → safe mode, Resume all), E2E-05 (reboot simulation and tray-only login start), E2E-07 (caller inside via an agent), E2E-08 (with `--agent`), E2E-11 (`status`), E2E-12 (skills page), E2E-13 (g; Windows), E2E-15 (attention across environments; pseudo-WSL on Linux), and INT-10; the full tier is green nightly. E2E-20 … E2E-23 pass on the self-hosted WSL runner (M3.B2); without it they are `human-pending` and run with `just e2e-wsl`.

### Agents (daemon)
- [x] **M3.A1** Status store (M): register program-status per terminal; answer the `OSC 7501;?` probe; root records only (child `id` ignored); working/blocked cleared on process exit or OSC 133 A, done/error kept until seen; a **completion generation** advanced only on an actual result (`done`, `error`, or `idle` after `working` for harnesses that never report done), never on `working → blocked`, kept separate from the event `seq` and the seen generation; display states working / blocked (blocked, or error not yet seen) / done (unseen) / idle; interrupted (`working → idle`) shows idle; seen done/error become idle; `msg` sanitized (bidi, invisible chars) and truncated; there is no "Clear status" — verify the probe reply on Linux, WSL and Windows bundled ConPTY. [ag, OA-D6, D38, D39, RA-F17, RS-F9]
- [x] **M3.A2** Status tests (S) ⟵ A1: transitions incl. blocked → direct done after blocked was seen, cancellation, error seen, repeated identical reports; exit keeps done/error; seen logic; alert rules; Herdr cases ported with attribution where they match D38. [ag, RA-F17]
- [x] **M3.A3** `HarnessSpec` table (S): new/resume/continue argv for claude/codex/pi/omp (`research/agents.md §2`), uuid v4 session ids, 7501 `app` mapping, minimum versions, a slot for the M4 statusline `--settings`. [ag, D40]
- [x] **M3.A4** Launch wrapper (M) ⟵ A3: `$SHELL -lic 'PATH="$ZOOKEEPR_BIN_DIR:$PATH"; exec "$@"'` for bash/zsh, a fish variant, an `sh` fallback; on Windows resolve the real `.exe` or the node entry point before any `.cmd` shim, shims only via `cmd.exe /d /s /c`; the agent is the PTY's direct program. [ag, D40]
- [x] **M3.A5** Per-environment probes (S) ⟵ A3: cached `codex --help` → add `--no-daemon` if supported (`agents.codex_no_daemon = "auto"`). [ag, D40]
- [x] **M3.A6** Prompt delivery (S) ⟵ A4: argv only, never typed into a terminal; with only a shim available, a prompt over cmd.exe limits fails with `prompt_too_long` and an unencodable one with `prompt_unencodable`; result `prompt:"argv"|"none"`. [ag, D40]
- [x] **M3.A7** Codex session id (M) ⟵ A4, M1.T1: where the installed Codex emits it, take the thread id from its authenticated per-pane OSC 7577 saved-chat registration (openai/codex#66383): authenticate the report, extract only the validated UUID, never execute reported argv or cwd; otherwise resume with `codex resume --last` in the worktree, labelled ambiguous, and never bind two panes to the same guessed id — tests (recorded fixtures): concurrent launches, an unrelated existing writer, an in-session chat switch. [ag, D40, RA-F13]
- [x] **M3.A8** Auto-resume engine (M) ⟵ A3, M1.D7: `Lost` → `Pending` on start when `[resume].enabled`; shells first (login shell in `last_cwd` → start cwd → home), then agents most-recently-active first, `[resume].max_parallel_agents` (2) at a time (next after output or 3 s); commands → fresh shell with a dim "not re-run" line; backoff 1.5 → 60 s retries **only** spawn failures and classified unsuccessful early resume exits; a clean exit, explicit close or user stop ends retries at any elapsed time; retry eligibility persisted synchronously and timers cancelled when the terminal closes or its worktree is removed; 5 failures → `Stopped`; `worktree_missing` → `Stopped`; on Unix, verify the old direct child is gone before launching a duplicate; resume argv only from the harness table + stored id; never resume `Exited` — tests: immediate clean exit, explicit close, failed resume, genuine crash-loop suppression. [cd, pw restore, OA-D11, D41, RA-F14, RS-F8]
- [x] **M3.A9** Safe mode (S) ⟵ A8: `crash_loop` start → nothing resumes; `core.resume_all` leaves it; event for the banner. [cd, D41]
- [x] **M3.A10** Headless spawn (S) ⟵ A4, M1.W4: `agent spawn` with no app attached uses the last grid the app reported for this environment, else 120×32; in WSL the terminal is reported durable only after the keeper is up, else `persistence:"degraded"`. [cd, D7]
- [x] **M3.A11** Attention events (S) ⟵ A1: raised on entering blocked/error, or done while not focused (from `app.view`); not raised when the terminal and window are focused; 1 per terminal per 5 s; BEL never raises attention and there is no "no status" tooltip timer. [ag, OA-D10, D30]
- [x] **M3.A12** Worktree + agent (S) ⟵ A4, M2.P1: `worktree create --agent <h> --prompt` immediately starts the agent in its own tab after creation or reuse, passing the prompt as argv; exercise both paths. [D34, D44]
- [x] **M3.A13** WSL boot policy (S) ⟵ M2.D2: at app start, including background login, connect (and so boot) only the distros whose cached `envs/wsl-<hash8>.json` snapshot had live agent terminals, plus the selected environment; daemons never register themselves for autostart. [cd, D42]
- [x] **M3.A14** Skill install (M): wire methods `skill.status`, `skill.install`, `skill.remove` and CLI `skill install|remove [--target claude|agents]` (acting on the caller's environment); the daemon writes the stub `SKILL.md` to its own environment's skill roots (`~/.claude/skills/zookeepr/` and `~/.agents/skills/zookeepr/`, instance roots when isolated) **only on an explicit request, never automatically**; four states (not installed, installed, update available, modified); marker-managed, atomic, idempotent; unmarked or modified files are never overwritten or deleted (`conflict`); repos never touched. [ag §7, D47, D52]

### UI
- [x] **M3.U10** Animated status (M) ⟵ A1: Signal palette working `#55c7ff`, blocked `#ffc044`, done `#65de9a`, idle `#a4a4a4`, error `#ff727c`, resuming `#c89aff`, each paired with a glyph (idle = thin circle U+EBB5; a worktree with no agent shows no glyph); working uses a stepped spinning arc at eight positions per second only while visible; honour OS reduced motion and `ui.reduce_motion`, cancel timers when hidden or no working agent is visible. [D27, D30a]
- [x] **M3.U11** Go to session (M) ⟵ A1, M2.U4: palette search across all environments for terminal and agent tabs by title, harness, worktree or status message; `Ctrl+Shift+O`, rebindable and with Pi collision handling. [D30b]
- [x] **M3.U1** AGENTS list (M) ⟵ A1: all environments in **stable order** (environment → project → worktree → tab; urgency lives in the Attention strip); environment tags; time-since with a 60 s tick only while focused; 40 % height cap + scroll; `+n idle` fold; Enter/click jumps; `agents.focus` (`Ctrl+Shift+A`). [ul, us, RS-F19]
- [x] **M3.U2** Attention strip (S) ⟵ A1: blocked (oldest first), then done-unseen; harness icon · worktree · tab · `msg`; at most 2 visible rows plus a `+N` entry opening the rest in the palette; a minimum PROJECTS area (header plus 3 rows, user 2026-12-14) is reserved; click focuses the tab; hidden when empty — checked at short window heights and 125–200 % scaling. [OA-D7, D26, RS-F19]
- [x] **M3.U3** Badges (S) ⟵ A1: roll-up counts on worktree rows and collapsed projects; on rail environment buttons a plain number in the state colour (`1` … `9`, then `9+`), no plate (user, 2026-12-14). [OA-D7, ul]
- [x] **M3.U4** Tab status (S) ⟵ A1: harness icon + status glyph per tab; done-unseen clears when the tab and the window are both focused; `tab.close` confirms when the agent is working or blocked; tab and row tooltips show the agent's sanitized `msg`. [ul, OA-D8, D12]
- [x] **M3.U5** Resume UI (S) ⟵ A8: `↻` glyph and `(resuming)` title, one-line "resumed" marker, resume-failed line with Enter to start fresh, Resume/Shell actions on exited agents (Resume = `agent resume` → `terminal.resume`), safe-mode banner with "Resume all". [ul, ag, OA-D11]
- [x] **M3.U6** Window title count (S) ⟵ A11: title `(N) zookeepr` (N = blocked agents across connected environments), updated on every transition; no taskbar flash or urgency hint. [ul, us, D30]
- [x] **M3.U7** Agent actions (S) ⟵ U1, A4: `agent.next_blocked` (palette, unbound by default); no jump-to-urgent chord and no clear-status action; new-tab chooser entries per harness in the order Shell, Claude Code, Codex, omp, Pi, listing only the programs the daemon reports in `harnesses` (`welcome`/`core.status`, resolved with the A4 lookup; unavailable ones hidden, never faint), each with its chord; quick launch `tab.new_shell` … `tab.new_pi` on `Ctrl+Shift+1` … `5` (palette "New Claude Code tab" …), a chord for a hidden program opening the chooser (user, 2026-12-14; AC-TABS-21, AC-TABS-25). [ul, OA-D9]
- [x] **M3.U9** OS notifications (M) ⟵ A11, M1.U23: app-owned, enabled by default (`notify.show`), including tray-only; blocked or error transitions and completion when the tab is unfocused, at most one per terminal per 5 s; click opens the exact tab. Windows uses a matching AUMID on the Start-menu shortcut (`install.ps1`, M5.B2); uninstalled dev builds need a dev shortcut with that AUMID for reliable toasts. Linux uses `org.freedesktop.Notifications`. Exercise notification and click while tray-only, rate limiting, and the opt-out. [D30]
- [x] **M3.U13** Panel section splitters (S) ⟵ U1, U2, M1.U25: drag handles between Attention and Projects (the gap) and Projects and Agents (the hairline), hit area ± `metrics.panel.resize_hit` px like the panel edge, row-resize cursor, not focus stops; each drag sets the section's height cap (Attention and Agents ≥ header + 1 row, Projects ≥ header + 3 rows), written to `ui.json` (`panel.attention_height`, `panel.agents_height`) on drag end and restored at start; double-click or palette "Reset panel sections" restores the defaults (2 rows + `+N`, 40 %); on short windows Agents then Attention shrink without changing the stored caps (user, 2026-12-14; AC-PANEL-42, AC-PANEL-43). [D26]
- [x] **M3.U12** Agent skills page (M) ⟵ A14, M1.U4: opened from the rail settings button and the palette action "Agent skills"; per environment (stopped WSL environments dimmed, actions disabled, never booted) lists the Claude Code and Codex / Pi / omp targets with status Not installed / Installed / Update available / Modified by you from `skill.status` and Install / Update / Remove via `skill.install` / `skill.remove` (one action per row, AC-PANEL-35); a stopped environment shows only its start line (AC-PANEL-38); status is read again after a refused write and when an environment connects; Modified shows no write action. [D47, D26]

### CLI
- [x] **M3.C1** `status`, `notify` (S): `status` (the wire request `status`, distinct from `core.status` and outside the management envelope) returns PLAN's CLI `status` shape: the `core.status` result, the caller, the focused terminal from `app.view`, and the recent `ops`; `notify <text> [--title]` raises in-app attention tagged with the caller terminal, `{shown:false}` with no app. The `notify` event reaches every subscribed app, which shows it as an OS notification tagged with the caller's tab (M3.U9). [ag, OA-D14]
- [x] **M3.C2** `terminal new|list|send|read|close` (M): `terminal.new` with argv + env, `terminal.send` admitted all-or-nothing (`input_overflow` over the cap) as bracketed paste if mode 2004 then Enter after 50 ms, refusing a blocked target unless `--force`; `terminal.read --lines N` (default 60, max 2000) from the daemon VT, never resizing; `terminal.close`; no focus change unless `--focus`, which emits `focus_requested` to the attached app (dropped when none). [ag, cd, D44, D46]
- [x] **M3.C3** `agent spawn|list|send|output|wait|resume` (M) ⟵ A4, A1, A8: `spawn` persists harness, session, env, cwd; `wait --until turn-end` (the only mode, D44) with server-side waiters on the completion generation, default timeout 110 s, result incl. `reason` and `completion_gen`; `send`/`output` = `terminal send`/`read` restricted to agents (`not_an_agent`); `resume <id>` → `terminal.resume`, `resume --all` → `core.resume_all`. [ag, OA-D14, D38, D44, RS-F6, RS-F9]
- [x] **M3.C4** `zookeepr skill` guide (M) ⟵ C2, C3: `include_str!` guide (~120 lines) covering concepts, inspect-first, flows, rules (no focus steal, never answer another agent's prompt, `agent wait` over sleep loops, close only what you created), error kinds, WSL path note and worktree commands; the stub points to it; `zookeepr skill` stays daemon-free. [ag §7, pw]

### Tests
- [ ] **M3.X1** VT replay fixtures (M) (synthesized streams in `tests/fixtures/vt/` drive the tests today; open until M3.X2 replaces them with real captures): recorded 7501/133 transitions for all four harnesses drive A1 in unit tests (no real agents), incl. `working → blocked → working → done`, interruption, error seen, and Codex OSC 7577 registrations. [ag, ar §11, RS-F9]
- [ ] **M3.X2** Manual harness matrix (M) ⟵ all above: 4 harnesses × 3 environments, results in `docs/harness-matrix.md`, incl. each harness's own shortcuts vs zookeepr's global chords; decide whether the omp OSC 133 deviation (D38) is needed. [ag, D38, RS-F20]
- [x] **M3.X3** Fake-harness binary (M) ⟵ A3, M1.X7: `zk-fake-harness` in the testkit, installed as `claude`, `codex`, `pi` and `omp` (`.exe` and npm-style `.cmd` shims on Windows; `argv[0]` picks the personality); `fake.log` launch records, `plan.toml` script selection, `.zkfake` scripts (`emit 7501|7577|133|7|2|9`, `probe`, `session create|require`, `wait ctl|input|signal`, `cli`, `spawn-child`, `exit`), a control channel (FIFO or named pipe), `FakeHarness` (`launches()`, `cli_calls()`, `ctl(pid)`). It replaces the POSIX-sh fakes of `acceptance/agents-cli.md` with the same `fake.log` and control contract. First consumers: the M3 launch, status and resume integration tests (INT-10) and M3.X4. Real harnesses are never used in automated tests. [testing/E2E.md §2.4]
- [x] **M3.X4** M3 journeys (L) ⟵ X3, A1–A14, C1–C4, U1–U13, M2.X1, M2.X3, M2.X4: E2E-01 complete (blocked → notification → focus → done → seen), E2E-02, E2E-04 steps 2–5 (resume order, failing-resume backoff on the virtual clock, crash loop → safe mode, Resume all), E2E-05 (reboot simulation, tray-only login start), E2E-07 (caller inside via an agent), E2E-08 (with `--agent`), E2E-11 (`status`), E2E-12 (skills), E2E-13 (g), E2E-15 (pseudo-WSL on Linux through the app's `ZOOKEEPR_TEST_ENVS=<json>`, listed in `ci/test-hook-names.txt`) and INT-10; `ZOOKEEPR_TEST_HOLD=resume.spawn`. [testing/E2E.md §3, §4]
- [x] **M3.B2** WSL e2e on GitHub's hosted runner (WSL1) plus a local WSL2 run (M) ⟵ M1.W4, M3.X4, M2.B1: (DECISIONS 2026-12-17: no self-hosted runner, as Orca does.) `ci/wsl/setup.ps1` imports throwaway distros (`zk-e2e-ubuntu`, `zk-e2e-second`, `zk-e2e-nointerop`; only `zk-e2e-*`/`zk-ci-*` names) fresh from Ubuntu's WSL image pinned by SHA-256, as WSL1 in CI and WSL2 locally; the journey framework's `wsl` (WSL1 and WSL2) and `wsl2` (WSL2 only, `_wsl2` in the name) platforms, the classification of E2E-20 … E2E-23 and the WSL columns of E2E-03/04/14/15 (`testing/E2E.md` §3.3) and the `e2e-coverage` rules for them; the `e2e-wsl` job on `windows-2025` in `e2e-nightly.yml` and in `ci.yml` for WSL-relevant pull requests (`ci/changes.sh` `wsl`), with the musl `test-bins-wsl` from `build-linux`/`musl-linux` (`just e2e-build-wsl`); `just e2e-wsl`, `just win-wsl-setup`, `just win-e2e-wsl` and the release-time `just win-e2e-wsl2` (`ci/win.sh`, `ci/wsl/run-wsl2.ps1`: the WSL2-only tests, detached from WSL, recorded per commit in `refs/notes/e2e-wsl2`); the `e2e-gate` requires `e2e-wsl` on every tag and the WSL2 record on a stable one; the app's real-distro `ZOOKEEPR_TEST_ENVS` entries; and the journeys E2E-20 … E2E-23 with the WSL variants of E2E-03/04/14/15, including a newer app replacing an idle old WSL core or showing the update banner. Needed by the M3 exit and in any case before M5 (`e2e-gate`). [testing/E2E.md §3.3, §5.3, DECISIONS 2026-12-17] (Done 2026-12-18: on the user's PC every `wsl` test passes under WSL1 (int_wsl_deploy, E2E-20 … E2E-23, the WSL variants of E2E-03/04/14/15) and under WSL2 with the `wsl2` tests of E2E-20 and E2E-21; E2E-22's `wsl --shutdown` test stops every distro, so it first runs in the user's own `just win-e2e-wsl2`, which also writes the first WSL2 record. Found and fixed on the way: WSL1's root taken for drvfs, WSL1 interop not detected (no keeper, every core degraded), and a terminated distro booted again by the app's reconnect.)

---

## M4 — Usage

**Goal:** Orca-parity usage readings (Claude, Codex, Copilot) gathered by each environment's daemon, shown in the USAGE footer with a manual reload (no `zookeepr usage` CLI verb).

**Depends on:** M1 for everything except M4.Q11 (needs M3.A3 `HarnessSpec`); it can run in parallel with M2/M3.

**Exit criteria**
- The footer shows the selected environment's accounts: Claude 5 h / weekly, Codex 5 h / weekly, Copilot buckets, with reset countdowns; ≥ 80 % warn, ≥ 90 % critical (D51). Another environment's readings are never substituted.
- A Claude agent launched by zookeepr updates the Claude row within 1 s of a statusline tick, and a pre-existing user `statusLine` still renders (chained).
- ↻ and palette "Reload usage" fetch at any time; a second request within 30 s joins or reports throttled; a 429 with `Retry-After: 120` delays the next fetch ≥ 120 s.
- Automatic polling is on by default with no disclosure notice and no master switch; with the window unfocused for 30 min, no provider request appears in `core.log`; a credential change while unwatched triggers no fetch; on refocus with data ≥ 5 min old, one fetch runs.
- `grep` for the access token over `core.log`, `usage.json` and captured protocol traffic finds nothing.
- Disabling a provider (`usage.<p>.enabled = false`) stops all HTTP and `gh` calls for it.
- **E2E and integration tier.** E2E-10 (fixture HTTP → watched polling → 429 / `Retry-After` → manual refresh throttle → authentication strikes) and the usage part of E2E-17 pass in the PR tier, INT-14 passes at both scales, and the nightly `offline-guard` job shows that no test needs the network.

### Usage (daemon)
- [x] **M4.Q1** Types (S): `Provider`, `Source`, `Status`, `Failure`, `WinKind`, `Window`, `AccountKey`, `Reading` with serde in `zookeepr-proto` (the app can't depend on `zookeepr`). [u2, u1]
- [x] **M4.Q2** Time helpers (S): RFC 3339/ISO → unix s (offsets, fractions), epoch s/ms heuristic, `fmt_countdown`, edge-case tests. [u1]
- [x] **M4.Q3** Protocol (S) ⟵ Q1: `usage.show` and `usage.refresh` (op id), both used by the app only (no CLI verbs), `usage.claude_statusline`, `usage.changed` event; the watch comes from the connection-scoped `app.view` (M1.D9), cleared on EOF. [u2, cd]
- [x] **M4.Q4** Scheduler thread (M) ⟵ Q3: `recv_timeout` loop; automatic fetch only when provider enabled ∧ watched (window visible + focused, environment selected) ∧ not rate-limited; 15 min cadence; refetch on focus if ≥ 5 min old; credential changes invalidate cached state without bypassing that predicate; failure backoff 30 s → 15 min honouring `Retry-After`; manual reload bypasses the watch but not provider switches or `Retry-After`, ≥ 30 s apart, joins in-flight; per-fetch worker threads; change-only emit. [u2, u1, D50]
- [x] **M4.Q5** Merge + stale policy (S): same-window max, older ignored, reset-passed drop, statusline stale-window rule, keep-through-error with 30 min / 24 h limits, clear on signed-out; tests. [u2, u1]
- [x] **M4.Q6** Credential watch + auth hold (S): len + mtime signature → invalidation and hold reset; HMAC token fingerprint, 3 authentication-class strikes (401/403) then hold, one manual retry; transient failures follow the 30 s → 15 min backoff instead; skip expired Claude tokens (never refresh). Credential roots come from the instance layout. [u2, D51, D52]
- [x] **M4.Q7** `http.rs` (S): `ureq` 3 + rustls with the ring provider, platform verifier, 10 s timeout, redirects off, 256 KiB cap, env proxy, `Retry-After` (delta and HTTP-date, 24 h cap), `User-Agent: zookeepr/<ver>`, hard-coded hosts only, off in isolated mode unless enabled; builds for musl and MSVC in CI. [u2, u1, D51, D52]
- [x] **M4.Q8** Claude (M) ⟵ Q7: `.credentials.json` `claudeAiOauth` (plan from `subscriptionType`/`rateLimitTier`), `.claude.json` account id/email, `GET api.anthropic.com/api/oauth/usage`, mapping (5 h, weekly, `weekly_scoped`), error classification. [u2, u1, D48]
- [x] **M4.Q9** Codex (S) ⟵ Q7: `auth.json` (mode, `account_id`, JWT `exp`, `last_refresh`), config override check, `GET chatgpt.com/backend-api/wham/usage` only, duration mapping (5 h, weekly, monthly). No `codex app-server`. [u2, u1, D48, RA-F19]
- [x] **M4.Q10** Statusline reporter (S) ⟵ Q3: hidden verb `zookeepr usage report-claude` (D44): connects with role `reporter`, stdin cap, `"rate_limits"` prefilter, 15 s throttle (stamps under the instance layout), 200 ms socket timeout, silent, runs and prints the chained user statusline. [u2, u1, D10]
- [x] **M4.Q11** Statusline injection (S) ⟵ Q10, M3.A3: detect the effective `statusLine` across user/project/local settings; inject a launch-scoped one via `claude --settings` on spawn and on auto-resume, chaining any existing statusline (`usage.claude.statusline`); never edit the user's files. [u2, u1, D48]
- [x] **M4.Q12** Copilot (S): JSONC config and cache readers (env-local paths), `gh api --hostname … /copilot_internal/user` with login match and stderr classification, bucket mapping (AIC, Chat, Completions; entitlement-0 rule), fallback to `copilot-user-cache.json`. [u2, u1, D48]
- [x] **M4.Q13** `usage.json` persistence (S) ⟵ Q5: per daemon, debounced and atomic, readings + backoff, never tokens. [u2, u1]
- [x] **M4.Q14** Usage timeline test (S) ⟵ Q4, Q6: injected clock + fake providers: new install, focus changes, credential changes, manual refresh, `Retry-After`. [D50, RS-F10]

### UI
- [x] **M4.U6** Usage detail popover (M) ⟵ U2: icon and most-constrained percentage per selected-environment account, short window text when space allows; click opens all windows, resets, account, last update and reload. Keyboard accessible. [D51]
- [x] **M4.U1** Watched gate (S) ⟵ Q3: focus/visibility/selected env sent as `app.view` (`visible` only on the selected environment's connection); only the selected environment's readings are shown. [u2, D49]
- [x] **M4.U2** Rail usage (M) ⟵ U1: selected-environment account icons and most-constrained percentages, 80/90 tones, errors hide values with tooltip details; show short window text when space allows. [ul, u2, u1, D26, D51]
- [x] **M4.U3** Usage action (S) ⟵ U2: palette "Reload usage" (`usage.refresh`), plus the detail popover in U6. [ul, u2, D51]
- [x] **M4.U4** Collapsed layout C (S): `sidebar.toggle` (`Ctrl+Shift+B`) collapses the panel while preserving the rail and its usage icons. [ul, D26]
- [x] **M4.U5** Settings (S): `[usage]` keys per PLAN (`show_remaining`, per-provider `enabled`, `usage.claude.poll`/`statusline`) pushed to daemons; no master switches and no disclosure notice. [u2, u1, D50]

### Docs
- [x] **M4.O1** Notices (S): Orca (MIT) attribution for ported rules; `ureq`, rustls, ring licences via `cargo-about`. [u2, u1]

### Tests
- [x] **M4.X1** Usage journeys (M) ⟵ Q4, Q6, Q7, Q10, Q14, U2, M3.X4: E2E-10 (fixture HTTP transport → watched polling → 429 / `Retry-After` → manual refresh throttle → authentication strikes and hold, with `ZOOKEEPR_TEST_HOLD=usage.fetch`), the usage part of E2E-17 (a usage refresh and a reporter post inside the isolation run) and INT-14; the nightly `offline-guard` run proves the fixture transport and the `gh` fake cover every call. [testing/E2E.md §3, §4]

---

## M5 — Polish & release

**Goal:** Shippable v1: packaged, documented, upgrade-safe, inside PLAN's performance budgets on weak hardware.

**First alpha (user, 2026-12-14):** the first installable build is cut once the app is usable day to day. It is the
first output of M5.B1 (`release.yml`) and M5.B2 (`install.ps1`/`install.sh`), published as the latest GitHub release
(not a prerelease, so the one-line installs of M5.B7 find it; DECISIONS 2026-12-20).

**Depends on:** M4.

**Exit criteria**
- Pushing tag `v0.1.0` makes `release.yml` publish `zookeepr-<ver>-windows-x86_64.zip`, `zookeepr-<ver>-linux-x86_64.tar.gz`, `install.ps1`, `install.sh` and `SHA256SUMS`.
- `install.ps1` on a clean Windows 11 VM and `install.sh` on clean Ubuntu 22.04 install, launch the app, and (Windows) deploy into a fresh WSL distro; uninstall leaves data unless `-Purge`.
- `zookeepr.exe` and `zookeepr-app.exe` don't import `vcruntime140`.
- Every row of PLAN's performance budget table is met and recorded in `docs/perf.md` for this release, on the profiles that table names (incl. WARP and llvmpipe).
- Installing a newer build while the old core has live terminals shows "Restart core (N terminals keep running)"; with 0 live terminals and nothing pending the core restarts silently through `restart_if_idle`; a concurrent CLI spawn during that restart is never killed; a core of any other protocol version can still be stopped or restarted through the management envelope. There is no N−1 support and no compat CI job.
- `README.md`, `AGENTS.md` and `docs/security.md` are complete; `THIRD-PARTY-NOTICES` covers every shipped binary, font and DLL.
- The nightly mutation report for the release commit shows a caught ratio ≥ 90 % (timeouts count as caught, unviable mutants excluded), every `#[mutants::skip]` is listed with its reason, and `release.yml` refuses the tag otherwise (M5.X6, D18a).
- `e2e-gate` is green for the tagged commit (M5.B6): `e2e-linux-full`, `e2e-windows-full` and `e2e-wsl` pass, i.e. every journey E2E-01 … E2E-17 on each platform it lists (E2E-06 and E2E-13 complete, E2E-14 at 100 MB) and E2E-20 … E2E-23 with the WSL variants (their `wsl` tests under WSL1 in `e2e-wsl`; for a stable tag, their `wsl2` tests in the passing local WSL2 record of the commit, `just win-e2e-wsl2`); no criterion is skipped on every gating job; no quarantined test guards a criterion of this release. WSL criteria with only manual evidence are `human-pending` and listed for the user (M5.X4).

### Daemon
- [x] **M5.D1** Upgrade flow (M): `update_pending` state; the app requires an exact protocol match (no N−1); atomic daemon-side `restart_if_idle` that first stops admitting new work, then returns `busy` if any terminal, pending recovery, pending launch or mutation exists; confirmation with live terminals; mismatched cores handled through the stable management envelope; versioned-dir GC — tests: stop/restart of a mismatched-protocol core through the envelope, concurrent spawn vs `restart_if_idle` (spawn either completes and the restart is `busy`, or is refused before admission), pending resume blocks silent restart. (Done: `core/restart.rs` holds the admission gate and the `restart_if_idle` decision, which `ipc::hub` applies under the registry lock; the app side is `conn/upgrade.rs`: the guarded restart is the only first request to a core of another build, `busy` shows the update banner, only its action sends `{if_idle:false}` (once), and a refusing core gets only the envelope. Versioned-dir GC is the M1.D5 collector every launch runs, the one after a restart included. Tests: `restart.rs` `restart_if_idle_table` and `spawn_vs_restart_if_idle`, `tests/upgrade.rs`, `conn/upgrade.rs`, UI `state_update.rs` (AC-STATE-12, AC-STATE-23). The E2E-06 journey steps for the guarded restart stay with M5.X1.) [cd, OA-D12, D11, RA-F6]
- [x] **M5.D2** Hardening (S): refuse an elevated daemon on Windows unless `ZOOKEEPR_ALLOW_ELEVATED=1`; tests for `SO_PEERCRED` refusal. [cd, D45]
- [x] **M5.X1** E2E release tier (M) ⟵ M3.X4, M4.X1, D1: completes the journey suite built in M1.X9, M2.X1, M2.X4, M3.X4 and M4.X1 instead of a separate real-PTY suite: E2E-06 with the guarded `restart_if_idle` steps (busy with live terminals, silent restart when idle, a concurrent spawn never killed, a pending resume blocks it, a mismatched-protocol core stopped through the envelope), the full tier on every platform column (E2E-13 complete, E2E-14 at 100 MB, E2E-15, the WSL journeys), and every criterion `just e2e-coverage` reports as skipped on all gating jobs. (Done: `journeys/e2e_06/restart.rs`, `e2e_06_build_mismatch` (fast: idle, busy, confirm) and `e2e_06_guarded_restart_full` (pending work, 50 races, install dir); the old cores run from `<core>/0.0.1-0ld0ld00/` with the daemon hook `ZOOKEEPR_TEST_BUILD`. E2E-13 complete, E2E-14 at 100 MB and E2E-15 already ran in `e2e-linux-full`/`e2e-windows-full`, passing at nightly scale on Linux and natively on Windows. `just e2e-coverage` leaves only the WSL journeys (E2E-20 … E2E-23 and the WSL columns of E2E-03, E2E-04, E2E-14, E2E-15) pending, catalogued for the self-hosted runner of M3.B2.) [cd, testing/E2E.md §3, §7]

### Terminal
- [x] **M5.T1** Memory/perf (S): free RenderState for tabs hidden > 10 s; ConPTY rows = visible rows; drop GPU/atlas resources of hidden tabs. (Done: a hidden view drops its shaped grid rows at once and its render state after 10 s on the scheduler clock, AC-PERF-12 in the UI suite and E2E-03 step 5; ConPTY was already created and resized at the visible grid, now pinned by `conpty_rows_are_the_visible_rows` in `pty_windows.rs`; the glyph atlas is per window and shared by the tabs, so it goes with the window, AC-TRAY-01; hidden-tab memory 3.9 MB → 0.06–0.10 MB in `docs/perf.md`.) [tc, OA-D16]

### UI
- [x] **M5.U3** Accessibility pass (M) ⟵ M0.S7: WCAG AA text contrast, visible 1 px focus rings, keyboard access to all controls, non-colour status cues, adjustable UI and terminal zoom, reduced motion and accessible names where supported; document GPUI screen-reader limitations and test supported paths. [D30a] (Done: chrome Tab cycle with roving lists and rings, `s-keyboard-walk` in `tests/ui/a11y/walk.rs` (AC-A11Y-04/05), invoker focus restore, AccessKit names and roles (`tests/ui/a11y/names.rs`, AC-A11Y-08, AC-A11Y-06), measured text contrast (`tests/ui/a11y/tokens.rs`, AC-A11Y-03), `docs/accessibility.md` with the ANSI contrast table and proposed values (ui-spec decision open). Human-pending: AC-A11Y-11 / MAN-SR screen-reader pass.)
- [x] **M5.U1** OLED/AA on Windows (M): grayscale AA and gamma for light-on-black; patch the DirectWrite mode only if needed (root `PATCHES.md`). [us] (Done: measured on the RTX 5080 box with ClearType on (`FontSmoothingType` 2; its monitors include an ASUS XG27AQDMG OLED). GPUI's platform default drew subpixel glyphs on every Windows window, and JetBrains Mono 13 px @1 alone had 2 390 fringed pixels. `ui::fonts::register` now sets GPUI's public `TextRenderingMode::Grayscale` for every window (app, `--fixture`, `--smoke`, E2E), so no `PATCHES.md` entry. Gamma needs no change: the system DirectWrite parameters are gamma 1.8 and grayscale enhanced contrast 1.0, which equal the wgpu defaults, and the light-on-dark contrast term is 0 for `fg`/`fg_strong`, as in Direct2D. Gamma-corrected ink mass is within 0.5 % of Linux (JetBrains Mono 13 px @1: 1 360 against 1 366; Geist 400: 1 299 against 1 299; Geist 600: 1 727 against 1 725), and DirectWrite's stems have more fully covered pixels (193 against 86). Tests in `tests/ui/type_/aa.rs`: AC-TYPE-12 `ac_type_12_app_glyphs_are_grayscale` rasterizes with the platform rasterizer as an app window asks (DirectWrite on Windows, no GPU needed) and checks that subpixel would fringe; `ac_type_12_neutral_text_has_no_hue` scans c3-main and f3-palette. The `type` area passes on Linux (llvmpipe) and on Windows `gpu-headless`. Human-pending: MAN-OLED side-by-side with Windows Terminal at 100 % and 150 %.)
- [x] **M5.U2** Perf + layout pass (M): idle repaint audit (only the focused 60 s tick), WARP/llvmpipe frame times for the terminal, sidebar and tab strip, optional `tiny-skia` sprite atlas if sprites dominate; short-window and 125–200 % layout checks; 900 and 1280 px screenshots in docs. [us, ul, OA-D16, RS-F19] (Done: the idle audit found nothing to fix: in a focused window only the Agents minute tick draws (`perf_focused_idle_only_the_minute_tick_repaints`). The 125–200 % check found 1 px hairlines at 150 % (GPUI rounds a stroke half toward zero). Strokes are now `round(scale)` device px, drawn over their boxes so the layout does not move (`theme::Hairlines`). `tests/ui/scale.rs` covers AC-TOK-07 and AC-A11Y-10 (with the new `s-scale-200`) at the default and the 349×360 window, and `ac_tabs_27_d` checks AC-TABS-27 at every scale. `just ui-frames` measures frame times, recorded in `docs/perf.md`: llvmpipe p95 6–13 ms. WARP, through wgpu's D3D12 (a throwaway gpui_renderer_wgpu copy), runs the chrome at about 29 fps and a full terminal or the 200×60 grid at about 3 fps, and its sprites dominate. Screenshots are in the README (`docs/screenshots/`). Human-pending: D3D11-on-WARP frame time (AC-PERF-10, the M5.X5 WARP VM row; the `tiny-skia` atlas question waits for it), Intel-iGPU run, MAN-DPI.)

### Build / release
- [x] **M5.B1** `release.yml` (M): Linux job on `ubuntu-24.04` building in the pinned Ubuntu 22.04 container (glibc `zookeepr-app` + musl `zookeepr`); Windows zip with both exes, `ghostty-vt.dll` beside both exes (S2, D16), `conpty\conpty.dll` + `conpty\x64\OpenConsole.exe`, `linux\zookeepr` from the Linux job, `icons\` (`zookeepr.ico`, `tray-dark.png`, `tray-light.png`, `zookeepr-toast.png`), LICENSE, notices, `install.ps1`; `--version` smoke; `vcruntime140` import check (both exes and `ghostty-vt.dll`); `just no-test-hooks` on the built artifacts; `just dist`; `SHA256SUMS`; GitHub Release from `CHANGELOG.md`. (Done: `ci/dist.sh`, `ci/dist-win.ps1`, `ci/dist-manifest.py`, `ci/dist-imports.ps1`; icons come from `assets/icons/` (M5.B5) and the install files from `dist/` (M5.B2); a pre-release version publishes a GitHub prerelease.) [ar, tc, D18, D55]
- [x] **M5.B2** Install scripts (M) ⟵ B1, B5: `install.ps1` (verify SHA256SUMS, expand to `%LOCALAPPDATA%\Programs\zookeepr`, Start-menu shortcut with the matching toast AUMID, refuse while running, a `Path` entry (`-NoPath` leaves it out), uninstall with `-Purge`); `install.sh` (`~/.local/share/zookeepr`, `~/.local/bin` symlinks, `--no-link` leaves them out) + `.desktop` and hicolor icons. [ar, D55]
- [x] **M5.B3** Notices final (S): libghostty-vt bundled Zig deps from `deps/libghostty-vt.txt`, ConPTY MIT + NOTICE, Herdr-derived files list, GPUI, fonts (licence cleared in M0.B9); check whether Wayland-only distros need `dlopen` of `libxkbcommon-x11`. [tc, us, ar, D28]
- [x] **M5.B4** UI smoke (M): `zookeepr-app --smoke` renders one frame and exits 0; CI runs it under headless weston/Xvfb, in the clean Ubuntu 22.04 smoke job, and on the Windows runner. (Done: `ci/smoke-display.sh`; weston runs nested in the Xvfb because its headless backend offers no `wl_seat`, which GPUI requires; AC-PKG-16 in `tests/smoke_identity.rs`.) [ar, D18]
- [x] **M5.B5** Icon assets (M): from the chosen marks (D28a), produce the following, with every 16 px size taken from the hand-drawn pixel SVGs:
  - **"On the terminal"** (`docs/mockups/logo/zookeepr-mark*.svg`): app icon ICO 16–256, Start-menu and `.desktop` hicolor PNGs, README image.
  - **"Huddle"** (`zookeepr-tray*.svg`): tray icons (white for dark taskbars, black for light), and the toast app icon referenced by the AUMID shortcut.

  Check rendering on light and dark taskbars at 100/125/150/200 % scale; `just icons-check` verifies the assets and sizes. M1's tray (M1.U23) uses these SVGs directly. [D28a]
- [x] **M5.B7** One-line install and Installed apps entry (S) ⟵ B1, B2: `irm …/releases/latest/download/install.ps1 | iex` (and `curl … | bash` on Linux) downloads, verifies and installs the latest release (or `ZOOKEEPR_VERSION`); `install.ps1` and `install.sh` become release assets in `SHA256SUMS`; tags publish as latest; HKCU Uninstall entry; uninstall stops the app, cores and PTY holders and removes the session hooks natively and in WSL (new hidden `zookeepr agent hooks remove`), then asks "Also delete settings and history?". [D55, User decisions 2026-12-20] (Done: `dist/install.ps1`, `dist/install.sh`, `release.yml` `one-line-install` and publish, AC-PKG-27, AC-PKG-28; Pester `installed_apps_entry`, `one_line_install`, `uninstall_keeps_data_unless_purge`; `install_sh.sh::piped_one_line_install`.)

### Tests
- [ ] **M5.X2** VT snapshot harness (M): `insta` snapshots from recorded claude/codex/pi/omp/vim/htop sessions. [ar §11]
- [x] **M5.X3** Windows matrix (M): repo on `C:`, in WSL ext4, in WSL `/mnt/c` (warning shown), paths with spaces and Unicode, removal with a busy dev server. [pw] (Done: `crates/zookeepr/tests/worktree_matrix.rs` (INT-12, INT-16) runs create, refreshes and a removal beside the new `zk-test-serve` dev server for the default location (`C:` on the PC), `Zoo Ä 東京` paths and, in the WSL2 Linux daemon, `/mnt/c` (skipped off WSL); all pass on the user's PC and in its WSL2, results in `docs/windows-matrix.md`. The `/mnt/*` warning did not exist: `project.add` of a git project under `/mnt/<drive>` in a WSL environment now shows `copy.notice_drvfs` (`vm/drvfs.rs`, DECISIONS 2026-12-18). `human-pending` in `docs/checklists/release-evidence.md` (created here, M5.X4 extends it): the matrix through the Windows app and a real WSL distro (`ci/wsl/setup.ps1` is not on this branch), a real `npx http-server`, the desktop watch for console windows, and `ps` showing `/usr/bin/git`.)
- [ ] **M5.X4** Manual WSL release checklist (S): fresh distro deploy, upgrade redeploy, two distros at once, deploy failure shown on the environment, headless spawn with all WSL windows closed. This task creates `docs/checklists/release-evidence.md`, the single file for release and manual evidence (including the `human-pending` rows such as the S3 Linux CJK IME check); spike evidence stays in `docs/spikes/*.md`. [ar]
- [x] **M5.X5** Budget verification (M): every row of PLAN's performance budget table on its stated profiles (release build, fixed terminal size and content, retained scrollback, warm and cold runs, percentiles and sample counts as the table specifies, GPU backend confirmed); app, daemon, `core connect` and keeper measured separately and together; "no app polling timers" verified separately from observed idle wakeups, incl. an unfocused window showing usage countdowns; recorded per release. [ar, us, RS-F13] (Done: `just perf-budget` runs the code-property tests (app timers, unfocused usage countdowns, working indicator, resume concurrency), then the M1.X2 harness with PLAN's statistics plus the rest of the table (`tests/perf_m1/budget*.rs`, `linux_budget.rs`, `windows_budget.rs`) and writes `docs/perf/<date>-<platform>.md` (DECISIONS 2026-12-18); armed timers are read from `/proc/<pid>/task/*/syscall` after the coalescing deadlines drain, the GPU backend from the mapped driver (Linux: lavapipe) or D3D11 module (Windows: NVIDIA), frame rates from the app's `zookeepr::perf::frames` trace. 2026-12-18 reports: Linux fails app idle wakeups with the window focused (1.8/s; 0.00 unfocused) and the `zookeepr-app` size (36.3 MB, Windows 21.5 MB); Windows fails the WSL idle rows (two in-distro `core keepalive` processes) and one warm first-frame tail (p95 539 ms, p50 218). **human-pending:** keypress → photon, every P1 (Intel iGPU) row, the WARP Hyper-V VM, Windows cold start after reboot, Linux tray-only (no SNI host in WSLg), llvmpipe GL (no libEGL).)
- [x] **M5.X6** Mutation release gate (S) ⟵ M3, M4, M2.X2: hold the ≥ 90 % gate for v1: add the `mutation-gate` job to `release.yml` (fetch the `mutants-report` of the tagged commit, dispatching `mutants-nightly.yml` first if none exists; fail below 90 %, computed as caught + timeout over caught + timeout + missed); refresh `docs/mutation-baseline.md` with the release numbers and the full skip list; fix survivors in M2–M4 modules with stronger tests rather than skips; confirm no skip lacks a `// mutants:` reason. [D18a] (Done: `mutation-gate` in `release.yml` (`ci/release-gate.py mutants`, then `ci/mutants-report.sh` on the shards, plus the skips check); `docs/mutation-baseline.md` has the release-gate procedure, the scope now (7 838 mutants in 160 files, 8 shards) and the skip list (none, every `exclude_globs` entry has its reason). **Open:** the release numbers and any survivors of the M2–M4 modules appear only in a full nightly of the release commit (about two hours on hosted runners); fix them with tests, never skips; a shard now holds about 980 mutants, so the shard count may need raising.)
- [x] **M5.B6** `e2e-gate` (S) ⟵ B1, M2.B1, M3.B2: `release.yml` job `e2e-gate` that the publishing job needs: it requires green `e2e-linux-full`, `e2e-windows-full` and `e2e-wsl` results for the tagged commit (dispatching `e2e-nightly.yml` on it if none exist) and attaches `e2e-report.md` to the GitHub Release ("attach" means the release body under a "Test report" heading, cut with a link to the `e2e-gate` artifact if it exceeds the body limit, so the release keeps exactly its assets, AC-PKG-06); `release.yml` also runs `just no-test-hooks`, which searches for every name in `ci/test-hook-names.txt` (AC-ENV-18, AC-BUILD-19). [testing/E2E.md §5.1, §2.10] (Done: `e2e-gate` in `release.yml` (`ci/release-gate.py e2e`, selftest, lint rule `e2e-gate`, `ci/tests/release_gate_lint.sh`); the three groups are required by name. Since M3.B2 (DECISIONS 2026-12-17) `e2e-wsl` is the WSL1 job of `e2e-nightly.yml`, required on every tag, and a stable tag also needs the passing WSL2 record of its commit (`refs/notes/e2e-wsl2`, `just win-e2e-wsl2`); a pre-release without one publishes with a warning in its release notes.)

### Docs
- [x] **M5.O1** `README.md` for users (S): install, environments, keyboard (incl. `[keys]` rebinding for harness collisions), quit semantics, auto-resume, `persistence:"degraded"`, SmartScreen note.
- [x] **M5.O2** `AGENTS.md` final for contributors (S): the M0 stub plus build/test recipes and the release checklist. [ar §12] (Done: `AGENTS.md` has Getting started (toolchain, `just fetch`/`vt-lib`, `just dev`, test tiers, `ci/win.sh`, `ci/agent.sh` slots) and the Release checklist (tag flow, `release.yml` gates); `docs/checklists/release-evidence.md` is linked as the M5.X4 deliverable.)
- [x] **M5.O3** `docs/security.md` (S): same-user trust boundary (socket access grants full terminal control; agents are not isolated from one another; client roles are not security), socket and state locations, what is persisted (records with argv, cwd, titles, status `msg`; never screen contents or scrollback), elevated refusal, token handling, OSC 52 writes disabled. [ar, cd, D23, RS-F18]

---

## Phase 1 before the first published alpha: cleanup, refactoring and extensibility

The next release attempt and all new features wait for this phase (user, 2026-12-21). Keep the desktop's behavior except
for the bugs these changes fix. Each item is independently reviewable; none requires reorganizing the Cargo workspace.

Order: the first wave is prototypes, resume and rollback, holder startup, the three WSL items and the OS seams, in
parallel, since they own different files. The harness item follows, because it shares the paste code with the WSL items.
Then one review of the merged result, the release checks on the new commit, and the tag.

- [x] **Clean up prototypes.** Retire a prototype-only workflow and its source only after mapping the behavior it
  proves to an equivalent current check, or preserving the uncovered repro. Keep `docs/spikes/` as decision
  evidence and keep the software-rendering tools used by `just ui-soft-gl`.
- [x] **Commit resume decisions atomically** (`ipc/resumer.rs`, `resume/plan.rs`). Persist a terminal's queued or
  stopped state together with any decision to forget its saved agent session. Test a failed write and two records
  claiming the same session: no launch from a partially committed plan and no duplicate resume.
- [x] **Restore the full record on failed spawn** (`term/registry.rs`). Keep one record-local transition and undo
  for local and held startup. On failure, restore all fields the attempted start changed without overwriting a
  newer stop or close. Test that a failed typed-agent launch leaves the session eligible for valid recovery.
- [x] **Give holder startup one cleanup owner** (`ipc/holder/link.rs`). A provisional owner cleans up until both
  I/O threads start; after that, the live attachment owns cleanup. Inject failure at both starts for spawn and
  adoption. Verify no orphan, duplicate exit callback or wrong live count.
- [x] **Terminals that outlive an upgrade keep working** (Fable review 1; gate for the tag). A terminal's `PATH`,
  `ZOOKEEPR_BIN_DIR`, session hook and usage reporter name the versioned directory of the core that started it. After an
  upgrade that changes the protocol they fail silently, and `core restart` typed there starts the old build again. They
  must always run the serving core's build. Test the direction that is missing: an old terminal against a new core.
  (Done: terminals use `<state>/terminal-bin`, whose `zookeepr` hands over to the serving core's build (`serving.rs`,
  Agent decisions 2026-12-21 and 2026-12-22; AC-UPG-15).)
- [x] **Old readers survive new values on the wire** (Fable review 2; gate for the tag). Every enum of the management
  envelope and of the additive messages gets an unknown case; one undecodable row or event costs that row, not the link.
- [x] **Old files stay readable** (Fable review 3; gate for the tag). Every state file has a version and a migration path
  in the core and the app, and a fixture as the alpha writes it. An older build never quarantines or empties a newer file.
- [x] **Lists and events keep their order** (Fable review 4). A list reply built while an event is published must not bring
  back the older row in the client. Fix it in the core (`ipc/hub.rs`, `ipc/conn.rs`), once for every client.
- [x] **`just test-affected` knows every test target** (Fable review 6): a check that each integration target is in a suite
  and each suite name exists.
- [ ] **Clean up the tests** (after the first alpha; audit of 2026-12-22, `docs/testing/audit-2026-12-22/`). Every test was
  read: 95 % stay. Merge or delete the ones marked C and D, one area per PR, by the `zk-test-audit` skill, with the
  product code only tests call and the second base64 codec. Delete the audit folder with the last PR.
- [x] **The client engine runs without the GUI** (Fable review 5). `zookeepr-app/src/conn/` builds and tests without
  `gpui`, and its decisions are in the mutation scope. A second client's shared part is extracted only when it exists.
- [x] **One rule for hidden characters** in titles, statuses and notifications (Fable review 8), in `zookeepr-proto`.
  The zero-width joiners U+200C/U+200D stay in titles (scripts and joined emoji need them) and are still removed from
  status messages (AC-PANEL-23).
- [x] **Holder follow-ups:** a panic of a held terminal's delivery thread ends that terminal; a link whose reader never
  started is not used; a failed adoption updates its record.
- [x] **Two intermittent failures of the 2026-12-21 nightly** (run 50908339399), fixed at their cause with the items they
  belong to: `attach_repaint::close_reasons` (a viewer missed the `Lost` close reason) and
  `launch_systemd::no_persistent_unit_registered` (the unit was still active 10 s after its idle time). Both were races in
  the tests: one read the viewer's frames before the last had arrived, the other moved the virtual clock once, sometimes
  before the daemon had seen its last client leave.
- [x] **Unify WSL visibility** (`vm/config.rs`, `vm/rail.rs`, `wsl.rs`). Discovery, rail and connection setup use
  the same case-insensitive distro policy. Test that a hidden running distro gets no connection but remains
  available for config reload.
- [x] **Share the WSL mount context for choosing and pasting files** (`ui/root/editing.rs`, `conn/paste_path.rs`).
  Use the selected distro's reported root and the existing converter. Preserve each caller's refusal or fallback
  policy. Test default and custom roots, native paths and same-distro versus foreign-distro paths.
- [x] **Reuse WSL path conversion for Explorer reveal** (`reveal_plan.rs`). Use the same mount context and
  converter so `/mnt/c` is not assumed to be a Windows drive in a distro mounted elsewhere. Test ordinary paths,
  a custom root and refused conversions; keep native Explorer and `xdg-open` behavior unchanged.
- [x] **Enforce the shared foundations.** The GPUI-free view-model boundary runs before the push and in CI
  (`just vm-boundary`). Put shared rules in one pure function, type or state transition, and test the same contract across its real
  callers. For recurring mistakes, pair the higher-level constraint and its check in the [rules ledger](RULES.md).
  No new trait or crate without a concrete boundary or a second caller.

- [x] **Prepare for another OS** (`pty/`, `ipc/platform/`; remaining Darwin work: [darwin-port.md](research/darwin-port.md)). Keep terminal lifecycle policy in the core; isolate
  OS-specific PTY and process identity, peer-user checks, and detached launch behind narrow platform calls.
  Separate Linux-only `/proc`, `SO_PEERCRED` and systemd code from portable Unix behavior rather than treating
  `cfg(unix)` as Linux. Exercise the same terminal launch, restart and cleanup contracts on existing platforms.
  Use an Apple Silicon macOS CI compile/link and core/PTY smoke spike to validate the boundary and identify
  remaining Darwin work, not to declare macOS supported.
- [ ] **Prepare for another harness** (`agent/harness.rs`, `agent/hooks/`, app harness and paste policy). Share
  stable harness IDs and capability data where the core and app both need them. Keep detection and launch, resume
  strategy, status/session reporting, optional hook installation and attachment behavior explicit per harness.
  Keep process and config I/O in the adapter that owns it. Exercise those contracts for Claude Code, Codex, omp
  and Pi with fake executables and isolated homes; add a fake harness to prove the extension path doesn't copy
  lifecycle, IPC or UI policy. No runtime plugin system or custom hook requirement for every harness.

**Exit:** Phase 1 items are merged with targeted regression tests and green Linux/Windows checks. Startup,
resume, WSL paths and harness behavior have explicit ownership and shared contracts. The Apple Silicon spike
records what passes and any remaining blockers; a shipping macOS build or a new real harness is not a Phase 1 gate.

## Deferred past v1

Per DECISIONS "Deferred past v1"; none of these is v1 work, and each needs its own decision to return:
debug overlay · bare-repository worktree layouts · navigation history (`nav.back`) · cross-environment usage substitution · saved screens on disk · harness hook fallbacks · a generic `exec` RPC (the runner stays daemon-internal, M1.D10) · holder processes and live daemon handover · `.worktreeinclude` copying ignored files · `ZOOKEEPR_PORT` port blocks (D34).

### Alpha 3: findings from using the alpha

The user's findings (2026-12-22) and known gaps. The commit that builds an item amends its decision, acceptance
criteria and mockup with it.

- [x] **One provider per usage popover** (user; amends D51, AC-USAGE-01 to 13). A click on a provider's icon in the rail
  shows only that provider: icon, name, account, age and ↻ in the head, then its windows. A click on another provider's
  icon while it is open switches to that one, a second click on the same icon closes it. Today every icon opens the
  same list of all providers.
- [x] **Progress bars in the usage popover** (user). Each window gets a thin bar under its label, value and reset text:
  neutral below 80 %, the blocked colour from 80 %, the error colour from 90 %, as the values today. With
  `show_remaining` the bar shows what is left, like the number. No animation; the number stays, so the bar is never the
  only cue.
- [x] **Tab tooltip** (user). Hovering a tab shows its whole title, and project and worktree on a `muted` second line.
  The title there is not cut at the strip's 40 characters (`vm/tabs.rs` `TITLE_MAX_CHARS`) but has its own higher limit,
  with the same cleaning. The status glyph and the close button keep their own tooltips.
- [x] **Scroll the terminal with the keyboard** (user, from the research of 2026-12-22). `Ctrl+Shift+PageUp`/`PageDown` by a
  page, `Ctrl+Shift+Home`/`End` to the top and bottom; "Previous prompt" and "Next prompt" in the palette. The wrapper has
  it (`zookeepr-vt` `Scroll`), the app uses only the wheel. The chords can be rebound for programs that read them.
- [x] **Mark as unread** (user, same). An action on an agent whose last turn is done or failed: it returns to Attention and
  stays there until its tab is left and entered again. The daemon keeps it beside "seen" (D39). (agent: the palette
  action `agent.mark_unread` without a default chord; "left" is the app's view showing another tab, environment or
  no window, not a focus change)
- [x] **Quiet helpers** (user, same). `zookeepr agent spawn --quiet`: no notification when that agent is done, still one when
  it is blocked or failed; Attention and Agents show it as before. The skill guide tells agents when to use it.
  (agent: only `agent spawn` takes it; `worktree create --agent` shares no option set with it)
- [x] **Settings page** (user; amends D9, D29, D52 and PLAN's non-goals). The rail's gear opens a page in the work column,
  like Agents, with every key of `config.toml` in sections, its default and a reset. It also leads to the
  config file, Agents and the logs folder. `config.toml` stays the only store and can still be edited by hand:
  - a change writes only its own key and keeps comments, order and unknown keys (`toml_edit`, already in `Cargo.lock`);
  - the file is read again before each write, and a symlinked one is written where it points;
  - a file that does not parse is never written: the page names the error and offers to open the file;
  - key bindings are recorded by pressing them, and a clash is shown before it is saved.
- [x] **Config problems are visible** (after the user's question; amends D52, AC-STATE-26, AC-PROTO-46). Today they only
  go to `app.log`:
  - an unusable file, a wrong value, an unknown key or a bad shortcut shows an error in the app (user): a banner under the
    tabs like the existing ones (AC-STATE-20), with the line, what is wrong, what applies instead and **Open config**.
    It stays until the file is fixed, then goes by itself; dismissed, it returns only for a new problem;
  - one wrong value falls back alone; today it makes the whole file count for nothing;
  - a file that is broken when the app starts no longer sends the defaults to the cores, which would, for example, put
    session hooks back that `harness_hooks = false` removed: the cores keep their last settings until it is fixed.
    Start at login is left alone too (`ui/window.rs` `reconcile_login` runs on the defaults today);
  - a saved change applies while the window has focus too. Today the file is checked only when the window gains focus, so
    an edit in a zookeepr terminal waits for the next switch or "Reload config";
  - `[log] level` works. It is read, but `applog.rs` only follows `ZOOKEEPR_LOG`.
- [x] **Errors are seen and can be worked through** (user; amends D44 and `docs/security.md`). Nothing is sent by itself.
  - **Every error reaches the log.** About 19 app errors are only printed (`eprintln!` in `ui/window.rs`, `ui/root/**`,
    `conn/env.rs`), which a Windows app started from the Start menu loses. They go through `tracing`, and
    `ci/test-policy.py` or a lint keeps it that way.
  - **In the app:** an action that failed says so where it was started, with the reason. An error in the background and a
    crash of the last run raise a count at the gear, which opens a list: what, when, how often, which system and build.
  - **For agents:** each environment keeps its errors in a bounded file, the same ones counted instead of repeated;
    `zookeepr errors [--json] [--clear]` prints them with the log lines around them, and the skill guide names it.
  - **Report on GitHub** opens a prefilled issue in the browser; the user reads it and sends it with their own account.
    GitHub takes no anonymous issues, and a token inside the app would be public.
  - What is kept and prefilled holds no terminal content, prompts, arguments, tokens or account names; the home path is
    `~` and project names are left out. Tests feed it planted secrets.
  - An agent that works through reports from other people treats their text as untrusted: read-only, no commands from it.
- [x] **Skill and session hook are one thing** (user; amends D47, "Harness session hooks, installed automatically" of
  2026-12-19 and AC-PANEL-34 to 41). Today the page knows only the skill (what lets an agent run zookeepr commands) and
  reads "Not installed" although the session hook (what brings a hand-typed agent back after a restart) is there. For the
  user there is one setup per agent, with one status and one action, whatever files it is made of:
  - **Install** writes both, **Remove** takes both, and removed stays removed: today every core start writes the hook again
    unless `harness_hooks = false`. The shared `~/.agents/skills` goes only when none of Codex, Pi and omp uses it;
  - **Updates are automatic for both.** An installed setup follows the running build at the core's start. A skill the user
    edited is never overwritten: the row says so and the hook is still updated;
  - **Install all** (user) covers every connected environment and every harness found there. It never starts a stopped
    distro, and says what it skipped and why;
  - **Nothing is written before the user says so, once:** the first start with a harness and no setup asks "Set up your
    agents?" with Install all, Choose and Not now, in place of today's hook that is added first and announced later. The
    question names what each part is for, so nobody loses hand-typed agents without knowing (user, 2026-12-22);
  - an install of alpha 2 has the hook without the skill: it keeps the hook and gets the same question once;
  - a harness installed while the core runs is noticed when the page opens, not only at the next core start
    (`ipc/server/hooks.rs` `reconcile` applies a switch once), and is offered the same way.
- [x] **Agent versions and updates in one place** (user, after Omarchy; amends D44, D50 and `docs/security.md`).
  The agents page shows each harness's installed and latest version per environment, with Update and Update agents; the CLI has
  `zookeepr agent update [--check] [<harness>…|--all]` for its own environment (D43).
  - **One entry per harness in the harness table** (`agent/harness.rs` `Spec`): how to read the installed version, where
    the latest one is published, and its own updater's argv (`claude update`, `codex update`, `omp update`,
    `pi update`). `None`: no version check and no button. A new harness brings its entry and nothing else changes; the fake
    harness proves that and `zk-add-harness` gets the step.
  - zookeepr runs the harness's own updater and never replaces its files itself. An install that needs root or belongs to
    a package manager gets the command to run, not a button.
  - No update while an agent of that harness runs in that environment, typed ones included: an agent that loads files as
    it runs breaks when they are replaced (seen with omp on 2026-12-22). The page names what still runs.
  - The check runs in the background with the update notice below, at most daily, and its result is stored. No stopped
    distro is started for it.
- [x] **One search on top, the filter at its list** (user; amends D26, D30b). The row on top of the panel, the rail's
  magnifier (on top of the rail, only while the panel is hidden) and `Ctrl+Shift+O` open one search over the open tabs,
  projects and worktrees of all environments; "Go to project" and "Go to session" are gone as separate modes. The
  project filter is a line under the Projects header, opened from its glyph or with `Ctrl+Shift+S`.
- [x] **Update notice** (proposed after the user's question; amends D55, D50's network rule and `docs/security.md`, which
  says "no update check"). The app asks GitHub for the latest release at its start and once a day, sends nothing about
  the user, and stays silent when that fails. A newer version shows once as a notification and stays visible in the app
  until it is installed, with its release notes and **Update now**: download, check against `SHA256SUMS`, quit the app,
  install, start again. Terminals keep running, as in an update by hand. Nothing is installed without that click, and
  `config.toml` and the settings page can turn the check off. The notice shows the release's **In short**, and so
  does the app once after an update. Test with a fake release server, a failed and a tampered
  download, and an update with open terminals.
- [x] **A dev build is recognizable.** `just dev` and `ci/win.sh launch` run beside the installed app with the same name
  and icon. Mark theirs in the window title, the tray icon and its tooltip, from the isolated `ZOOKEEPR_HOME`; a release
  in the normal home never shows it.
- [x] **Short changelogs that write themselves** (user). The notes of alpha 2 were 72,000 characters long: 48,000 of
  changelog and the test report `ci/release-gate.py` appends. From alpha 3:
  - the notes carry one line on the tests with a link and any waiver; the full report is an artifact of the run;
  - a release starts with **In short**: at most six lines in plain words, plus what the user has to do, if anything. Then
    New, Changed and Fixed, one line per change, without file names, criteria or internals; details belong in the docs;
  - each change brings its line as a small file (`changes/<name>.md`: kind and text) instead of editing `CHANGELOG.md`,
    which parallel branches always conflict in. CI fails when product code changes with neither a line nor a stated
    "nothing visible", and when a line is too long;
  - preparing a release collects the lines into `CHANGELOG.md` and removes the files; `ci/release-notes.sh` keeps
    publishing that section. An agent drafts **In short** and the user reads it before the tag;
- [x] **Uninstall finds a Codex hook in another `CODEX_HOME`.** Run from a terminal that sets its own (Orca does), the
  uninstall and `agent hooks remove` leave the hook in the user's own Codex folder and do not say so.
- [ ] **Two test problems:** the UI suite sometimes exceeds its time budget on a slow GitHub runner, and a Windows test
  that kills its core leaves the PTY holder running.
- [x] The WSL item [below](#wsl-systems-added-while-zookeepr-runs).

### Alpha 4: update agents before their sessions come back

- [x] **Ask before the restore** (user; amends D41). After a restart of the PC no agent runs, which is the safe moment to
  update. When lost agent sessions are about to resume and a stored check says their harness has a newer version, the
  app asks once per start: **Update and resume** or **Resume without updating**, with the harnesses, versions and
  environments. Then the sessions come back as today.
  - Only the agents of a harness with an update wait (a new gate in `ipc/resumer.rs`, beside safe mode). Shells and every
    other agent come back at once, and the start never waits for the network: the answer was stored before.
  - One harness is updated once per environment, different harnesses at the same time; each resumes when its own is done.
  - A failed or hanging update ends after a limit; its sessions resume on the installed version, with the reason shown.
  - No app attached: nothing to ask, resume without updating. A core that dies while asking or updating asks again or
    resumes, and never loses or doubles a session.
  - A setting: ask (default), always update, never.
- [x] **Update with sessions open.** For a harness whose agents are all idle or done, offer to end them, update and resume
  them in the same tabs. A working or blocked agent is never interrupted; the update waits for it.

- [x] **The tray menu tells what is going on** (user, 2026-12-22; amends D12, AC-TRAY-02 and AC-TRAY-20). Today it holds only
  Open, Quit and Quit and stop all. Top to bottom:
  - agents that need the user, at most three, longest waiting first, then `+N more`: name, project and worktree; a click
    opens that tab, as a toast does. Below them one line such as `3 working · 1 done`; nothing when no agent runs;
  - one line with each provider's tightest limit (`Claude 42 % · Codex 82 %`), from the readings already there: opening the
    menu asks nobody;
  - Open zookeepr, Settings, and `Update to <version>` when there is one;
  - `Quit (terminals keep running)` and `Quit and stop all terminals (N)`, so the difference is in the words.
  - The tray icon gets a small mark while an agent needs the user, and its tooltip the counts. Agents of every connected
    environment count, as the rail's badges do. Built when it opens or its content changes, never by a timer; names follow
    the rule for hidden characters.

- [x] **Small findings of the last alpha 3 reviews**, none of them met in ordinary use: a core that refuses a confirmed
  `Restart core` leaves its environment "starting" until the link ends; a native core of another protocol keeps the setup
  question from every other environment; an updater that removes its agent and fails is still offered until the last
  queued one ends; a user-wide `ZOOKEEPR_HOME` keeps the installed app from repairing its notification icon; the last
  lines of an updater can show stdout before stderr.
- [x] **Performance review leftovers** (agent, 2026-12-23; Fable's review of alpha 3).
  - Four or more terminals flooding at once delay the echo of the others (8 floods: p95 17 ms): all output of a holder
    shares one lock, one queue and one condvar (`ipc/holder/serve.rs`).
  - `workspace.json` is rewritten every 400 ms while statuses change; volatile status does not belong in it.
  - Windows: a parent killed between starting a child suspended and resuming it left the child suspended for ever, with
    its exe locked (seen twice with `core connect`). Only the app can still leave one (what the core and the holder start is
    born in their own job); closing that needs a `CreateProcessW` of its own with `PROC_THREAD_ATTRIBUTE_JOB_LIST`, about
    150 lines, or std's unstable API. Left as it is: DECISIONS, "Leftovers of the alpha 3 reviews in the core".
  - A save of `ui.json` also writes the snapshots that could have waited up to 60 s (`ui/root/snapshots.rs`).
- [x] **Libraries** (user asked, 2026-12-23: newer versions, unused ones). Checked for alpha 3: every direct dependency is
  used, the compatible updates are in, the rest of the duplicates come through GPUI.
  - `rustls` 0.23.46 → 0.23.49 and `ureq` 3.5.0 → 3.6.0 on aws-lc-rs instead of ring (amends D51).
  - ConPTY 1.24 → 1.25.261221001 (amends D20): the native suites pass; a DEV version of its own is still to be tried by hand.
  - `blocking` with smol-rs/blocking#84 has no release yet; the vendored copy stays (PATCHES.md).

Both moved here on 2026-12-23 (user):

- [x] **Ctrl+click opens a link.** The pointer over an address underlines it, Ctrl+click opens it in the browser: OSC 8 links and
  plain URLs, also across wrapped rows, `http` and `https` only. An OSC 8 link whose text is not its address tells the address first.
- [x] **Find in the terminal.** One line over the terminal steps through matches in the screen and the history
  (libghostty-vt's search), opened with `Ctrl+Shift+F`.

### Alpha 6

- [x] **`cmd.exe` after the window grows** (review of alpha 5): scrollback comes down and the core's cursor row differs from the
  console host's, so the next command is drawn over old output. On a ConPTY terminal keep the cursor's row when rows are added.

### Later, after alpha 4 (user, 2026-12-22)

- [x] **Own programs in the new-tab menu.** `[[programs]]` in `config.toml` (name and command) adds entries after the
  built-in ones and to the palette, for example lazygit or an agent zookeepr does not know. App only: `terminal.new` takes
  an `argv` already. It adds no harness and no resume command (D4); a program that reports OSC 7501 gets a status.
  (DECISIONS "Own programs in the new-tab menu".)

### Alpha 7

- [x] **Settings from a WSL distro.** An agent there reads and changes `config.toml` with `zookeepr config`, asked of the app
  like `zookeepr env`, instead of looking for the file on Windows. (DECISIONS "Agents and the settings".) Ships in alpha 6.

The rest of what was planned here ships in alpha 6 too (DECISIONS, 2026-12-25). Alpha 7 is now:

- [x] **Files and changes in a sidebar** (user, 2026-12-27; DECISIONS "Files and changes in a sidebar"):
  - [x] The core: folders, files, finding, changes, diffs, staging, and the commands `zookeepr files` and `zookeepr changes`.
  - [x] The app: the sidebar, the tab for a file and for the changes, one column or side by side.
  - [x] `+` and `−` for one block.
  - [x] Comments in both directions.
- [x] **Windows PCs as servers**, before the web app (user, 2026-12-26). First the spike of "Remote servers over SSH" below, with
  what [Herdr's code](research/ideas-herdr.md) shows: join the core that the app on that PC runs, never start an elevated one.
- [x] **What was chosen from Rex and Herdr** (user, 2026-12-26; DECISIONS "What we take from Rex, Pi roam and Herdr"):
  - [x] `zookeepr terminal send-key`: keys such as Ctrl+C, Esc and the arrows, never into a blocked agent without saying so.
  - [x] `zookeepr terminal wait`: until a program ends, with its exit code, or until a text appears (`--for`).
  - [x] A message of an agent waits while the user has an unfinished line in that terminal.
  - [x] An agent typed by hand comes back with its options, those that are safe to repeat.
  - [x] A closed tab can be opened again: the last 20, at most 7 days, both numbers in the settings.
  - [x] A server is connected again as soon as the PC wakes up; `ssh` compression is measured first.
  - [x] Programs may write to the clipboard (OSC 52), never read it.
  - [x] The history of quiet tabs is compressed, if a measurement shows that it pays.
- [ ] **Loose ends of Quit and of pictures** (the review before alpha 6, 2026-12-26):
  - [x] What runs in a control group below the PTY holder's unit (rootless containers with cgroupfs) ends with Quit unasked.
  - [ ] A detached `codex` run is not named: telling it from Codex's own daemon needs that daemon's command line, recorded once.
  - [x] `core stop` does not name agents that do not come back.
  - [x] Looking at a job's files can hang on a dead network mount, and with it `core stop`.
  - [x] A Windows program started from WSL with a name of over 15 characters is named although it stays open.
  - [ ] A holder that drains looks for detached programs before the released terminal is hung up. Looking later is not enough: it has
    to learn that the released program is gone, which a dropped PTY no longer reports.
  - [x] A picture that cannot be made holds up the next large one for good (over 96 MiB of pixels in one view).
  - [x] Of more than four pictures of the same size, cell and depth the lowest are lost, though the program named them.
- [x] **Typing into a restored Windows tab before its prompt.** What was typed landed inside the "Previous command … ended"
  line: the console host did not know of the line and took the first row for its own. It now asks where the cursor is.
- [ ] **The programs back under their size budget, and a check that keeps them there.** The musl core has 11.61 MB (budget 10; alpha 5
  had 11.05 already), the Linux app 41.19 MB (budget 40). Nothing measured it in CI (AC-BUD-16, AC-VT-05), so nobody saw it.
  Find what grew; only the user raises a budget. (DECISIONS, same name.)
  - [x] The Linux core and app, and the check in `release.yml` and `test-weekly.yml`.
  - [x] Budgets with room again: 11 MB for the core, 42 and 32 for the app on Linux and Windows (user, 2026-12-27).
  - [ ] The warm first frame, 303 ms p95 of 300, is measured again on a quiet PC.
- [x] **The mutation run shorter and even** (user, 2026-12-27): the critical modules whole, a third of the others each week, fourteen shards
  (DECISIONS "A shorter mutation run").
  - [x] A run of fourteen shards confirms the replayed times (`docs/mutation-baseline.md`).
- [x] **Dependencies**: `miniz_oxide` 0.9, `windows-sys` 0.101, `zbus` 6.9 for a fix; what stays out has its reason in `ci/deps-held.toml`.
- [ ] **What the third review of the pictures left** (2026-12-26), none of it met in ordinary use:
  - [x] Prompt marks are in no repaint: jumping to a prompt finds nothing after a restart of the core or in a tab opened again.
  - [x] A terminal that prints all the time comes back from its last 1 MiB of output, without the scrollback before it.
  - [ ] Developers only: a glibc holder grows 17 MB per restart, and the picture tests need nextest, for they share the store.
- [ ] **What the seventh review left** (2026-12-27), all of it old or rare:
  - [ ] Worktrees of a submodule land inside the checkout around it, which then shows them as untracked. Needs the user: D33 puts
    them beside the project.
  - [x] A folder that waits for git and has a `.git` logs a line at every focus of the window.
  - [ ] The thumb of the settings' category column lies 2 to 3 px over the chosen category's fill and focus ring.
  - [x] The core reads the foreground of every adopted shell before it looks whether its status names an agent; on Windows that is a
    snapshot of all processes per shell at each start.
  - [x] An agent typed by hand that runs as `node` (an npm shim) is not recognised after a restart of the core.
  - [ ] In a 349×360 window with a config error, the control that has the focus is cut at the bottom until one scrolls.
  - [x] A link on the screen's last row could not be followed where that row carries a wrap mark.
  - [ ] An elevated program in front on Windows (`Start-Process -Verb RunAs`) is not named at closing: it cannot be read. Needs
    one native check whether closing the tab ends it; if it does, its name alone is enough.
  - [x] Tests: the testkit's `kill_tree` takes the creation times from the table it builds the tree from, and the search for
    harnesses has rows for a kept `/mnt/wsl` and `/mnt/data`.
- **Known and left** (looked at 2026-12-27, not worth it):
  - A unit whose processes cannot be read counts as empty: `cgroup.procs` is readable by all, and a failed read means the unit is gone.
  - What an agent's tab detached inside its own session is not named: nothing tells it from the agent's own helpers.
  - A WSL distro without systemd names nothing detached: without a unit, that would be every process of the distro.
  - A tmux under a holder of alpha 5 ends with the last tab there: that holder's code runs on and cannot be changed.
  - A program left below a PowerShell from the Store is not named: Windows starts it outside the terminal's job.
  - `--folder` through a linked path stays a folder, as `--folder` says; `project remove` and add give the git project.
  - A submodule project of alpha 5 at `.git/modules/…` stays beside the one at its top: removing it once clears it.
  - A tracked file of gigabytes costs seconds and much memory at each look; the app's poll waits ten times as long as the last answer took.
  - A name that is no UTF-8 is listed with `\u{fffd}` and cannot be shown or staged.
  - `send-key ctrl+m` has no encoding.
  - Split index together with sparse index: `git apply --cached` of git 2.98 leaves a tree entry, also without zookeepr.
  - A reopened agent tab has a new id and cannot edit its earlier notes.
  - A second `terminal send` before the first command ended: the next wait is over with the first.
  - `GIT_CONFIG_COUNT=1` in git's environment replaces a `GIT_CONFIG_*` set of the user's own, and `core.fsmonitor`
    off also turns off git's own monitor: a full scan in a very large repository.
  - `install.sh --purge` leaves the empty `~/.claude/skills` and `~/.agents/skills`.
  - The README's `[keys]` example binds `session.goto` to `Ctrl+Shift+G`, now the sidebar's key.
  - A server learns from `--focus` whether its tab came or waited, so whether you type.
  - An agent's `done` reported while a crashed core is gone is lost: it stays `working` until its next report.
  - A wait whose core was killed with no app running ends with `unavailable` after about 30 s: nothing starts a core.
  - `worktree remove` of a worktree deleted on disk ends with git's own words; `--force` removes it.
  - `project add` refuses the worktree of a bare repository.
  - After a restart of the core `terminal wait --for` finds a text also where the terminal shows back the command sent before it: what was sent last is not handed over.
  - A usage error's JSON carries the first line only; the argument it names is on stderr.
  - With `XDG_CONFIG_HOME` or `XDG_DATA_HOME` set, `status` still reports `~/.config` and `~/.local/share`.
  - A frozen holder or core fails or delays calls until it runs again.
  - On a disk that is full at start, the error names the socket, not the program copy that could not be written.
  - The first `+` or `Ctrl+Shift+T` after a restart of the core opens a plain shell until the login `PATH` is known.
  - Keys typed while the core restarts are lost, as AC-STATE-08 says; with quick typing that is two or three characters.
  - An app with a core from before alpha 7's comments kept their text saves them by their line numbers alone; only unreleased builds are such.
  - Each file with a note on its old side costs one `diff --raw` of the repository per `changes.notes`.
  - nushell and tcsh give no login `PATH`: each needs a probe of its own, and tcsh has no login run with a command.
  - A wrapped wide character after a gap leaves one cell without background, underline or link after a repaint.
  - A changed core can stall the app for seconds with 160,000 pictures: only a server that was tampered with sends them, and it could as well send text.
  - The holder has all screens in memory during a restart: 721 MB took twelve terminals full of colour, for the second it lasts; plain text of
    the same length is 1 MB each. Writing them to disk instead is against D23.
  - Of more than four pictures without a name on one place the lowest go: nothing tells them from the frames of an animation.
  - A clock set back makes a Windows shell's children look older than it: closing still names them, as jobs.
  - A folder of more than 50,000 entries shows a part of them in the order the disk gives, and says that more are not shown.
  - The page of a worktree deleted on disk shows its last changes until the next look at it, about 45 s; staging there is refused.
  - After a crash of the core a half-typed line in a program that marks nothing is forgotten, so a message can join it; at
    a shell's prompt and in an agent's composer the screen still shows it. After the update from alpha 6 so is one at a shell's
    prompt, or typed ahead of it: alpha 6 kept no marks and said nothing of lines.
  - An agent that showed a question or a menu when the core crashed or alpha 6 was replaced holds messages until its composer
    comes back, and one whose composer zookeepr does not know until its next turn behind an Enter, or a click.
  - omp stands still for seconds now and then. Up pressed just then brings an old prompt back later, and until then its
    composer looks empty, so a message can join that. Only text counts as unread: many keys change nothing and are answered by
    nothing, and a message would wait behind each.
  - Behind `/model` in Pi, `agent send` may say `not_taken` though the command was taken and its menu is open.
  - What zsh's `push-line` (Esc q) put aside comes back by itself at the next prompt, and the message after that joins it.
  - A message waits though nothing is there, until a click, the next key or the next command: after a bare Esc in a shell; in
    a program that shows no prompt before the cursor (a dev server he pressed a key in), or only `> ` (node); after a password
    he did not enter; in Claude's `!` mode; in a menu that was left open; after text typed ahead and taken back in one go.
  - In a bash whose `PROMPT_COMMAND` is set as text again after the integration (`source ~/.bashrc`), only `C` still comes: a
    `terminal wait` there ends with its timeout.
  - A Claude typed by hand under alpha 6 and kept through the update comes back after a stop without its model and effort.
  - In a PowerShell whose `prompt` is defined again later, a wait ends without the exit code.
  - A prompt that draws itself every second is never quiet: a message waits there until he runs something or clicks.
  - A message typed into an agent whose composer zookeepr does not know has no `taken`. The user's own comments are refused
    there once he typed something, also when he cleared it, until that agent begins a turn: no message waits, so there is no click.
  - The number in the strip can lag behind the list by up to 20 s after changes made outside, and the list shows a file as staged for some seconds
    after a `git reset` elsewhere: nothing watches the files, both are looked at again.
  - `Add server` shows the server in the rail before its checks have passed; Cancel takes it out again.
  - A `SIGTERM` to the app reads as "did not close normally" at its next start.
  - The tab of the changes or of a file is not there again after a restart of the app.
  - A narrow tab shows `…` for its name once the close button appears, and on a full strip the page's tab covers the last
    tab's state.
  - An agent installed into a folder that is new on the login `PATH` is not found until the core restarts.
  - Settings opened from the tray have the keyboard on the first switch.
  - In a program that takes Windows' key records, closing a chooser with Enter sends it that key's release.
  - In a repository without a remote, removing a worktree whose branch has no commit of its own still says its commits are
    on no remote.
  - A link in a repository that leads out of it shows what it leads to, as every editor does; the core reads it with the user's own rights.
  - Text of a comment that was not saved is gone after a restart of the app, and after nine other worktrees.
  - An agent at work costs the app frames for its spinner, with or without the sidebar: half a core under software drawing.
  - No test feeds the holder's log time to `errors::prepare`: it hands it on to `Keeper::keep`, and the service is process-wide.
  - Windows PCs as servers (security review, 2026-12-27): an older app at that PC's desktop starts its own core where none runs, also when a
    newer one from outside ran before. It refuses the newer state and touches nothing.
  - Smart App Control, where it is switched on, usually blocks zookeepr on a Windows PC, installed with the README's command as well as sent
    over SSH. Microsoft's service judges each file anew, and not always alike: the released alpha 6 was blocked each time the block was really on.
    The installer says so and installs nothing. Only signed releases change it.
  - Removing zookeepr from a PC takes one that runs from an unzipped folder along: nothing there tells it from what an app brought.
  - The setup for a Windows PC, confirmed with another person's password, prepares that administrator's account, and names it at its end.
  - A Windows server that says it is Linux between a completion and Enter gets a typed drive path sent to this computer's core: a local folder,
    never a share.

### Alpha 8
- [x] **Clone a repository in `Add project…`** (user, 2026-12-28): paste an address, say which folder it goes into, and it is cloned, added and opened; also `zookeepr project clone`.
- [x] **Markdown and SVG rendered in the file page** (user, 2026-12-28), with a switch to the code.
- [x] **PDF in the file page** (user, 2026-12-28): pages, scrolling, zoom; no text selection yet. See DECISIONS "PDF in the file page, and a bigger app".
  Open: the bench record of its frame times (AC-FILES-72), the size of both apps with it, and which test leaves `zk-test-block` processes behind.
- [x] **Diagrams in Markdown** (user, 2026-12-28), drawn by `merman` in our colours: DECISIONS "Diagrams in Markdown". With it the Markdown page gets closer to the
  app's look: text 13 on 20, headings 18, 16, 14 and 13 in weight 500, less space; he sees before and after.
- [x] **More kinds of files** (user, 2026-12-28, "small and easy things sure gifs too"), after Markdown:
  - Changed pictures in Changes, old beside new; until now a line says `Binary file`.
  - CSV and TSV as a table whose head stays.
  - Logs with their colours instead of the escape codes.
  - GIFs that move.
- [x] **A distro is added by the user** (user, 2026-12-29, "so we don't just install ourselves like a worm without askin"): a new installation shows this computer and `+`; DECISIONS "A distro is added by the user".
- [ ] **Small things others have** (user, 2026-12-29): he chose 44 of 148 from the features of 19 apps that zookeepr lacks. In five parts:
  - **Terminal:** bold, clear all, back to the newest line, a scrollbar to drag, smooth scrolling, copy on select (off at first), double-click for a path, three clicks for a command's output, "Copied", no line breaks from
    the edge, `Ctrl`+click on a file name, a menu on links.
  - **Tabs:** more in their menu, move to a worktree, open beside the current one, a picture on hover (if it costs little), signs for running, worked, failed and new output; own variables (global, project, worktree), completion of `zookeepr`.
  - **Panel:** done inside a folded project, an agent's last message, lines per worktree, next agent that needs him, all read, last used first in the palette, a project's name that stays, F11, drag into order, undo, copy path and branch.
    Back and forward only after he saw pictures ("depends on the ui/ux design").
  - **Files:** search with the selection, in files and changes, last opened first, `main.rs:42`, fold and tick files, drag a file into the terminal.
  - **Notifications and agents:** a command ended, which ones come, a sound that he chooses from several, the number on the taskbar, restart an agent with its conversation. (Built 2026-12-29: DECISIONS "Notices, sounds and a restart of an agent".)
  Not wanted: more doors to other programs, and what the agents do themselves. The mouse pointer hides while typing already.
- [ ] **The web app** for the browser and the phone: `spikes/w-web.md`, DECISIONS "User direction (2026-12-21)" with what was
  added on 2026-12-25 (SolidJS, QR code, no cloud).
  With the four rules of [Pi roam and Herdr](research/ideas-pi-roam.md): reconnect at once, an answer counts once, the device's key out of reach of
  other programs, read on one device is read on all. Two screens on one terminal: see DECISIONS, 2026-12-26.

Ideas that are not planned are in [`IDEAS.md`](IDEAS.md).

### Phase 2 after alpha: new features

This phase starts after [Phase 1](#phase-1-before-the-first-published-alpha-cleanup-refactoring-and-extensibility) exits. Browser work
uses the shared contracts rather than adding a second implementation of existing behavior. D2 still applies.

#### Remote servers over SSH

**Goal:** add a machine such as `user@server` in the GUI and get it in the rail like a WSL distro, with its own projects,
worktrees, agents and usage. The core runs on the server, so its terminals keep running when the connection drops or
the PC is off. Comes in alpha 6 (user, 2026-12-24), before the browser companion; DECISIONS "Linux servers over SSH".

- [x] **Prove it with one Linux server.** (`docs/spikes/f-ssh.md`, with the slices A to H of what
  follows.) Run `zookeepr core connect` over the system's `ssh` and deploy the static Linux core the way the WSL deploy does
  (same check, versions and cleanup), in the user's home, without root. Nothing listens on the network but the server's own
  SSH. arm64 servers need an arm64 core (D3).
- [ ] **Settle the security rules first.** `ssh` owns keys, agent, config and known hosts: zookeepr stores no password or key
  and never accepts an unknown host by itself. Decide how `ssh` asks for a password, a passphrase or a host key in the
  GUI. Agent logins, tokens and usage stay on the server. Threat model in `docs/security.md`, and a security review.
- [ ] **Add, name, reorder and remove servers in the GUI**, with the hosts of `~/.ssh/config` offered. Removing one asks
  whether to uninstall the core there and says what still runs.
- [ ] **Bad networks.** Reconnect with backoff, no input replayed after a cut, a repaint instead of a backlog on a slow link,
  and a cached tree while the server is away. Test with an injected delay and cuts.
- [ ] **Windows machines, after Linux servers.** Windows has an optional OpenSSH server, so the same path may work, or reach
  the WSL distros of that machine. A spike answers what is unknown before anything is promised: whether the core and its
  terminals outlive the SSH session (sshd may end its process group), whether an administrator's login is elevated
  (the core refuses to run elevated), whether ConPTY and the agents work without a desktop session, and which login is
  needed for the user's credentials.

#### WSL systems added while zookeepr runs

- [x] A distro installed or removed while the app runs appears in or leaves the rail without a restart, and is never booted
  by the check (D37). Today discovery runs only at the app's start.

#### Browser companion

**Goal:** host a web client on the machine running zookeepr, while keeping the native GUI. The two can be open
at the same time and see the same live sessions. The browser does not run the daemon or store its own copy of
projects, worktrees or session records.

- [ ] **Prove the loopback companion with one environment.** A host-side gateway serves the web UI and reaches
  the existing daemon through `zookeepr core connect`, not a public core socket. Start with agent status, attaching
  to an existing terminal and replying. Desktop keeps setup and worktree management. Test that either client can
  close or reconnect without ending the terminal, and that attaching the browser does not steal desktop focus,
  notification routing or resize ownership. Keep browser access authenticated and same-origin even on loopback.
- [ ] **Several clients at once** (Fable review 7). The core no longer assumes one app: git state, settings, what was seen and
  what is told follow the rules in DECISIONS ("Several apps on one core"). What is left: one app with a second connection that only
  watches ([refactor-2026-12.md](research/refactor-2026-12.md) W2), and a list of what such a client may ask (W4). Roll-ups,
  Attention order, status pacing and the rate limit of notifications stay in each client.
- [ ] **Reuse decisions when the browser is a real second caller.** Keep PTYs, session restore, status and
  persisted project/worktree state authoritative in the core. Reuse shared protocol types and the attach/repaint
  contract; the gateway adapts them without inventing a second state model. Share pure view decisions and test
  fixtures where both clients actually need them. Add native and WSL environments through the existing host-side
  discovery/deploy and bridge paths. The two renderers, clipboard integration and desktop chrome stay separate.
- [ ] **Decide private remote hosting separately.** A browser with terminal input can execute commands as the
  host user. Before binding beyond loopback, define authentication, authorization, HTTPS/WSS, origin checks and
  session revocation. Test rejected access, reconnect and cleanup with isolated instances. Static site hosting
  alone does not provide terminal access; the gateway must run on, or have an authorized connection to, the
  machine with the core. Public multi-user hosting and full desktop feature parity are not part of this plan.

#### macOS support

- [ ] Finish the Apple Silicon port from the Phase 1 spike. Verify native terminal launch, clipboard and keyboard
  behavior, agent detection, restart and restore, and window/tray behavior on a Mac desktop. Add packaging and
  decide signing/notarization separately before publishing. Until these checks pass and D3 is updated, do not list
  macOS as supported.

## Parallel workstream: additional harness support

Adding real harnesses is independent of the macOS and browser work and is not an exit condition for either
post-alpha phase. Start each integration when its harness adapter contract is ready.

- [ ] Add harnesses individually against the shared contract. Record the OS versions and capabilities actually
  verified; retain the plain-terminal fallback where a harness does not report status or support automatic resume.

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
  S1 --> B5a[M0.B5a ghostty-vt-sys Linux] --> B6[M0.B6 CI]
  S2 & B5a --> B5b[M0.B5b ghostty-vt-sys Windows] -.-> B6
  B5a --> T1[M1.T1 zookeepr-vt] --> T2[M1.T2 render] --> U7[M1.U7 grid paint]
  T1 --> T7[M1.T7 session]
  T5[M1.T5 Unix PTY] --> T7
  S4 --> T6[M1.T6 ConPTY] --> T7
  T7 --> T8[M1.T8 events] --> T9[M1.T9 attach + repaint] --> T10[M1.T10 resize]
  D4[M1.D4 proto] --> D6[M1.D6 daemon] --> T8
  D4 & S5 & S6 --> D5[M1.D5 client/launcher] --> W3[M1.W3 core connect] --> W4[M1.W4 keeper]
  W3 & T10 --> U12[M1.U12 attach manager]
  S3 --> U1[M1.U1 fonts] --> U3[M1.U3 window]
  U7 --> U10[M1.U10 terminal view]
  S3 --> U0[M1.U0 UI test harness]
  D5 & D6 & W3 --> X7[M1.X7 zookeepr-testkit] --> X9[M1.X9 M1 journeys]
  X7 --> B1t[M1.B1 E2E PR jobs]
  U10 & U12 & W4 & X9 --> M1((M1 done))
  X7 & S3 & U12 --> AD[M2.X3 AppDriver] --> J2[M2.X4 deferred M1 journeys] --> M2
  M1 --> M2D[M2.D1 model] --> G2[M2.G2/G3 git] --> P1[M2.P1 create] --> M2((M2 done))
  M2 --> A3[M3.A3 harness table] --> A4[M3.A4 launch] --> A12[M3.A12 worktree + agent]
  A3 --> A8[M3.A8 auto-resume]
  M2 --> A1[M3.A1 status] --> C3[M3.C3 agent verbs] --> C4[M3.C4 skill guide]
  A3 & X7 --> FH[M3.X3 fake harness] --> X4[M3.X4 M3 journeys]
  AD --> X4
  X4 --> WSLR[M3.B2 WSL jobs: WSL1 CI + local WSL2]
  A8 & A12 & C4 & X4 --> M3((M3 done))
  M1 -. parallel lane .-> Q[M4.Q1–Q10, Q12–Q14, U1–U5]
  A3 --> Q11[M4.Q11 statusline injection]
  Q & Q11 --> M4((M4 done))
  M3 & M4 --> M5((M5 release))
  B6 --> B10[M0.B10 mutation skeleton] --> MX2[M2.X2 nightly + baseline] --> G["M5.X6 mutation gate ≥ 90 %"] --> M5
```

The longest chain is M0.B1 → B3 → B4 → S1 → B5a → M1.T1 → T7 → T8 → T9 → T10 → U12 → M1 done → M2.D1 → G2/G3 → P1 → M3.A3 → A4 → A12 → M3 done → M5. S2 and B5b run on the Windows side and gate only the Windows CI job and Windows VT work (B6's Linux jobs and M1.T1 wait for B5a only). The GPUI branch (B9 → S3 → U0, U1 … U7 → U10) runs in parallel and is the biggest schedule risk: an S3 FAIL swaps every `M1.U*` task for the fallback stack. S5 is the longest spike and gates the client/launcher (M1.D5). M4 runs beside M2/M3 except Q11 (after M3.A3).

The test lane (D18b) hangs off the daemon chain: the testkit (M1.X7, L) starts once the client/launcher, the daemon skeleton and the bridge exist (D5, D6, W3), the M1 journeys (M1.X9) run at wire level and close M1. The testkit is the one new serial dependency of M1: journeys cannot start before it. `AppDriver` (M2.X3) needs the M0.S3 verdict on pumping the headless window and the attach manager (U12); it and the deferred M1 journeys (M2.X4) close the M1 test lane early in M2. In M3 the fake harness (M3.X3) needs only the harness table (A3) and runs beside the agent tasks; the M3 journeys (M3.X4) close M3. The WSL jobs (M3.B2: WSL1 on the hosted runner, WSL2 locally before a release) must be done by the M3 exit and before M5 (`e2e-gate`); until then the WSL journeys are manual and `human-pending`, which blocks nothing else.

Mutation testing (D18a) is off the longest chain: M0.B10 (config, nextest profile, `mutants-diff`, the PR gate) starts once the CI skeleton (B6) exists, M2.X2 (nightly, report, canary, baseline) needs the first logic modules (M1.D4, M1.D6), and M5.X6 gates the release. Every task still pays for it in its own definition of done (`just mutants-diff`, no missed mutants in changed code).

## M0 execution order

Current state (checked 2026-12-14): `/etc/os-release` = Fedora Linux 45 (WSL) on WSL2; the repo holds only `README.md` and `docs/`; git is installed. Installed: rustup with Rust 1.100.1 and the musl and msvc targets, Zig 0.17.1, `just`, `clang`, `cargo-deny` 0.22.3, `cargo-about` 0.9.3, `cargo-mutants` 27.1.0 and `cargo-nextest` 0.9.152. `~/.cargo/bin` is not on PATH in non-login shells: run `. "$HOME/.cargo/env"` first (AGENTS.md says so, M0.B8). Missing: `cargo-xwin`, `gh`, the MSVC Build Tools on the Windows side, and the Fedora packages `perf`, `sysstat`, `hyperfine`, `fish`, `dbus-daemon`, `weston`, `xorg-x11-server-Xvfb`, `strace`, `xz`, `qemu-user` and `google-noto-sans-cjk-fonts`. `cmd.exe`, `powershell.exe` and `wsl.exe` shims in `~/.local/bin` (`appendWindowsPath=false`); WSLg present (`wayland-0`, `:0`).

**Week 1 target: bootstrap, S1/S2 readiness, initial GPUI measurements.** Not all of M0: M0 is 4–8 engineer-weeks (see [Effort](#effort)), and its hardware-bound tests run serially.

1. **Verify the Linux toolchain (M0.B1).** `. "$HOME/.cargo/env"`; check `rustc --version` (1.100.1), `rustup target list --installed` (musl + msvc), `rustup component list --installed` (rustfmt, clippy), `zig version` (0.17.1, the S1-confirmed pin) and the cargo tools; install only what is missing (the rustup one-liner and the Zig tarball from PLAN §Dev setup if a tool is absent). `sudo dnf install` the missing packages from the PLAN §Dev setup Fedora list, then `cargo install --locked cargo-xwin`. Check `glxinfo -B` (D3D12 vs llvmpipe).
2. **Skeleton + recipes (M0.B3, B4, B7, B8).** Five stub crates, `rust-toolchain.toml`, profiles, lints, `LICENSE`, `deny.toml`, `about.toml`/`about.hbs`, `AGENTS.md` stub, `CLAUDE.md`, and the `justfile` incl. `win`, `build-win` and `win-preflight`; `rustup show && cargo build --workspace`; **commit** — everything the Windows side needs exists before it is cloned.
3. **Windows toolchain + preflight (M0.B2).** Via `powershell.exe`: `winget install Rustlang.Rustup Microsoft.VisualStudio.BuildTools Microsoft.PowerShell Git.Git Casey.Just` (Build Tools 18.x = Visual Studio 2026, with `--override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --add Microsoft.VisualStudio.Component.Windows11SDK.26100 --includeRecommended"`); `rustup toolchain install 1.100.1` on Windows; create the bare remote from WSL (`git init --bare -b wip/win-sync /mnt/c/dev/zookeepr.git`, `git remote add win /mnt/c/dev/zookeepr.git`, `git push win HEAD:refs/heads/wip/win-sync`), then `git clone C:\dev\zookeepr.git C:\dev\zookeepr`; `just win-preflight` green (`cl.exe`, SDK, `fxc.exe`, `pwsh.exe`, Windows `cargo`).
4. **`just fetch` (M0.B4).** libghostty-vt 1.1.0 source + deps tarballs, the Windows zip and the ConPTY nupkg, SHA-256 recorded in the `justfile`; Windows-side `just fetch` via `build-win`.
5. **Spike S1 + B5a (Linux half).** Zig-build `libghostty-vt.a` for glibc and musl; FFI test bin (parse, cell read, 7501 callback and probe reply, continuation export); musl static check; numbers → `docs/spikes/a-ghostty.md`; then `ghostty-vt-sys` linking on Linux with `bindings_linux.rs`.
6. **S2 readiness.** First `just win` round trip (sync, musl `linux/zookeepr` built in WSL and staged, Windows build); DLL import-lib link attempt; Zig installed temporarily on Windows for the static-lib try.
7. **Fonts + S3 first measurements (M0.B9, S3).** Licence clearance and font fixture; GPUI hello grid on WSLg Wayland, X11 and `just wslg-soft`, then Windows native via `just win`, logging compositor/adapter/backend/private memory/fps.

**After week 1**, in this order where serial:
- **Parallelizable implementation (agents can run these concurrently):** S2 verdict + B5b (Windows half), S4 probe program, S6 echo test, S5 deploy script and pump prototype, B6 CI (the user creates the GitHub repo; there is no `gh` here), B10 mutation skeleton (after B6), and the spike-independent M1 starts: M1.D4 (`zookeepr-proto`), M1.T5 (Unix PTY), M1.D3 (atomic store).
- **Serial hardware/manual testing (one machine, one person):** WARP run in a GPU-less Hyper-V VM; Windows launcher matrix for S5 (Explorer, Windows Terminal, VS Code); headless S5 run with all WSL windows closed; systemd and non-systemd distros; second Windows user for S6; dead-key and Windows CJK IME checks for S3 (the Linux CJK IME row needs a native Linux host or VM and stays `human-pending`).
- **Close M0:** every gate row has a verdict (fallbacks rerun), DECISIONS pins updated with the user (D16, D20, D25, Zig), and M1+ re-estimated from the measurements.

---

## Effort

Derived from task sizes (S = 0.5–1, M = 2–4, L = 5–10 engineer-days; one engineer plus coding agents). Ranges exclude waiting on user actions and rework after a failed gate. **M1 onward must be re-estimated after M0**, once the spike verdicts and measurements are in.

| Milestone | S | M | L | Engineer-days |
|---|---|---|---|---|
| M0 | 12 | 5 | 1 | 21–42 |
| M1 | 23 | 36 | 6 | 113.5–227 |
| M2 | 4 | 19 | 2 | 50–100 |
| M3 | 16 | 17 | 1 | 47–94 |
| M4 | 17 | 5 | 0 | 18.5–37 |
| M5 | 9 | 12 | 0 | 28.5–57 |
| **Total** | 81 | 94 | 10 | **≈ 278.5–557** (≈ 14–28 engineer-months) |

The test lane (D18b, `testing/E2E.md`) is included: M1.X7 (L), M1.X9 (M), M1.B1 (M), M1.U0 (M), M2.X1 (M), M2.X2 (M), M2.X3 (M), M2.X4 (L), M2.X5 (S), M2.B1 (M), M3.X3 (M), M3.X4 (L), M3.B2 (M), M4.X1 (M) and M5.B6 (S) add about 36–72 engineer-days; M5.X1 is rewritten as the release tier at its previous size.

Agent parallelism shortens implementation, not integration, manual hardware matrices (S3, S5, M1.X2, M3.X2, M5.X3/X4) or review; plan calendar time near the upper end.

---

## Dropped / superseded work items

Items from research work lists and earlier roadmap drafts that are not mapped above. Items renamed (e.g. a different crate or env-var prefix) but otherwise kept are mapped, not listed here. Scope cuts are in [Deferred past v1](#deferred-past-v1).

| Source | Item | Reason |
|---|---|---|
| tc | Separate PTY crate and a `term/` module in the GUI crate | D14 fixes five crates; PTYs live in the daemon (D6, D8). PTY code → `zookeepr::pty` (M1.T5/T6). |
| tc | Windows build from the prebuilt GNU zip's static lib | MSVC can't link the GNU static lib (D16); replaced by spike M0.S2, which chose the prebuilt DLL + import lib over a Zig MSVC static lib. |
| tc, ar | WSL stdio PTY-host helper and its serve loop (spawn/resize/exec/fs.write over stdio, HELLO probe, credit pause) | D7: a full daemon runs in the distro; the pipe carries the normal protocol via `core connect` (M1.W3). The probe → M1.W6, credits → M1.T9. |
| tc | `StreamHost` multiplexer over one `wsl.exe` per distro | One `core connect` connection per environment (M1.U12). |
| tc, ag, ar | In-distro guest socket + `ctl` relay frames so WSL CLI calls reach the Windows app | D43: the CLI talks to its own environment's daemon, no relay. |
| ag, ar | App-owned control socket (`control.rs`, `app.raise` via socket) | D14: the app has no socket code; activation goes through the native core (`app.activate`, M1.U21). |
| ar | Local PTY host inside the GUI process | D6/D8: PTYs only in the daemon. |
| ar | Guest link "limited-mode fallback" | No GUI-side PTY path to fall back to; a failed deploy is shown on the environment (M5.X4). |
| ar | `install-cli` command | D55: the install scripts do it (M5.B2). |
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
| pw, OA-D4, earlier draft | Repository setup scripts, approvals and teardown (M2.P3/P4 and related UI/tests) | User rejected repo setup scripts; no per-repo config or commands in v1 (D34). Agents requested at creation start immediately. |
| pw | Central `~/zookeepr/worktrees/<repo>/<name>` location and "no automatic fetch" | D33: sibling `<repo>.worktrees/<slug>` with best-effort fetch. |
| pw | Worktree sort "main first, then last commit" | D26: stable user order (M2.G3, M2.U1 reorder). |
| pw | Lazy per-project spawning on restore and `suspended` agent rows | D6/D41: the daemon keeps terminals alive and auto-resumes them. The cwd fallback and command→shell rules are kept in M3.A8. |
| pw, us | Project tabs in a top bar | D26: PROJECTS tree in the sidebar. |
| us | Right agent panel, two resizable sidebars, collapse rules below 1280 px | D26: one left sidebar, no right panel (M1.U4). |
| us | Top-bar usage meters | D26/D51: rail usage icons and detail popover (M4.U2, M4.U6). |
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
| u1 | Network polls opt-in, with a first-enable dialog | D50: on by default, no disclosure notice and no master switch (M4.U5). |
| u1 | Codex rollout locator and tail scanner as the Codex source; per-pane Codex `total_token_usage` | D48: Codex uses `wham/usage` only. The token-count display has no source left. |
| u2 | `codex app-server` JSON-RPC (`account/rateLimits/read`) as a Codex usage source | D48/D51: app-server may refresh tokens; no automatic app-server use (M4.Q9). |
| u1 | `usage-report claude --chain` in M3 with a 10 s throttle | Merged into M4.Q10 (u2 version: 15 s throttle). |
| cd | CLI basics `ls`/`read`/`send`/`wait` in M1 | Renamed to the D44 verbs `terminal list`, `terminal read`, `terminal send`, `agent wait` (M3.C2/C3); transport in M1.C1. |
| OA-D9 | `nav.back` on `Alt+Left`; index numbers beside sidebar rows for `Alt+1…9` | Navigation history is deferred past v1; D29 reserves no digit chords and `Ctrl+Tab` switches tabs positionally. |
| OA-D10 | Notification sound | v1 shipped none. Since 2026-12-29 there are sounds, off at first (DECISIONS "Notices, sounds and a restart of an agent"). |
| OA-D14 | `--no-focus` flag and `status --json` | D44: no focus steal unless `--focus`; CLI output is always JSON (D43). |
| OA-D15 | Critical threshold at 95 % | D51: 90 %. |
| `_conflicts.md` | C7 "no daemon", glossary names, cache-dir deploy path | Superseded by D6, D13, D54. |
| scope audit | Jump-to-urgent chord, taskbar flash/urgency, BEL attention, Clear status (`Ctrl+Shift+K`, `agent clear`), the 30 s "no status" tooltip | Cut by the scope review (DECISIONS): D29, D30, D39. |
| user, 2026-12-14 | The new-worktree program and prompt step (mockup `f3-new-worktree-agent`, AC-WT-12) | Rejected: a new worktree opens a shell tab; agents start by quick launch (M2.U3, M3.U7). The CLI keeps `--agent`/`--prompt` (M3.A12). |
| scope audit | Usage disclosure notice, `usage.notice_shown`, `usage.enabled`/`usage.network`, `usage show\|refresh` CLI | Cut by the scope review (D50, D44); the wire methods and the ↻ button stay. |
| scope audit | Protocol N−1 support, the `+N` tab chip, MRU `Ctrl+Tab`, `Ctrl+Shift+PgUp/PgDn`, "Send next chord to terminal" | Cut by the scope review (D11, D29): exact protocol match, positional `Ctrl+Tab`, M1.X5 and the CI `compat` job removed. |
| scope audit | `[theme]`, `[ui.harness_icons]`, `cursor_blink`, `ligatures`, `kitty_graphics`, `ui.max_fps`, `terminal.font_family`, right-click copy/paste, `terminal.right_click`, `disabled_envs`, M5.T2 | Cut by the scope review: fixed defaults. (`[terminal] line_height` was cut here too and restored by the user on 2026-12-14: M1.U8.) |
| earlier plan | M1.X6 (nightly + baseline) and the nightly, report, canary, scope and filter parts of M0.B10 | Moved to M2.X2 (D18a). M0.B10 keeps only `.cargo/mutants.toml`, the nextest profile, `just mutants-diff` and the `mutants-pr` gate. |
| earlier plan | M1.X8 `AppDriver`; the `e2e-coverage` and `ui-coverage` lints; E2E-06, E2E-13, E2E-14, E2E-16, E2E-17 and E2E-20/21 as M1 journeys | Moved to M2.X3, M2.X5 and M2.X4; M1 keeps the testkit, the int suites and wire-level E2E-03, E2E-04 step 1 and E2E-11. |
| earlier plan | M0.B5 as one task; the UI test harness inside M0.S3 | M0.B5 split into B5a (Linux) and B5b (Windows); the harness is M1.U0. |
| scope audit | `worktrees.root_override`, `fetch_before_create`, `fetch_timeout_s`, `branch.<b>.base` writes, base ahead/behind (G6/G7), `worktree prune` (G16), `env list`, `ZOOKEEPR_ROOT_PATH`/`ZOOKEEPR_WORKTREE_PATH`/`ZOOKEEPR_WORKTREE_NAME` (M2.P5), `agent wait` modes other than `turn-end`, `agent clear` | Cut by the scope review (D22, D33, D44). The fetch stays, fixed at 10 s. |
