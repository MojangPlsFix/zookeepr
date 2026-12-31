# Performance results

PLAN §Performance budgets is the only budget matrix; this file records measurements against it. The M0 spikes keep
their own numbers (`docs/spikes/a-ghostty.md`, `b-gpui.md`); M1.X2 adds the production rows below, and M5.X5
re-checks every row on the PLAN profiles: `just perf-budget` writes one dated report per platform and release into
[`docs/perf/`](perf/) (DECISIONS 2026-12-18), with the rows below plus armed timers read from
`/proc/<pid>/task/*/syscall` (timed waits) and `/proc/<pid>/fdinfo` (armed timerfds), the cold first frame, the app
with shown terminals, tray-only, an unfocused window with usage readings, the terminal's frame trace
(`ZOOKEEPR_LOG=info,zookeepr::perf::frames=debug`), the CLI round trip and binary sizes.

## 0.1.0-alpha.6

The [Linux report](perf/2026-12-25-linux.md) of 2026-12-25 (commit 18ef979, the P3 development PC, for reference only) ran on
a private Xvfb instead of the PC's own display, so that no window opened on it, while other work ran on the PC. Its frame rows
say `WSLg Wayland` and `XWayland`, but both are that Xvfb with a software renderer: their 21 fps say nothing about a real
display. No window manager gave the window the focus or took it, which the rows for an unfocused window need; they count as
failed with 0.00 wakeups/s. The timed wait in the timer rows is the software renderer's swapchain thread.

Over budget for real: the binaries (`zookeepr` 11.61 MB of 10, `zookeepr-app` 41.19 MB of 40) and the warm first frame (p95
303 ms of 300). Windows was not measured again: its numbers are those of alpha 1 below.

## Counting the lines of every worktree (2026-12-29)

20 dirty worktrees of one repository (2,000 files, 30 of them changed in each), a list refresh every 5 s as with agents at work, 40 s, debug build on
Linux, processor time of the core and of the git processes it starts:

| | Core | git |
|---|---|---|
| No window focused: nothing is counted | 0.1 s | 3.0 s |
| A window focused (AC-GIT-34) | 0.5 s | 6.2 s |

So the counts take 9 % of one core at most in this case, within the tenth they are held to; all 20 rows had their number after 12 s. One count is three git comparisons, about 0.1 s of processor
time in the zookeepr repository. Without a focused window there are none.

## Binary sizes (alpha 7, 2026-12-28)

MB are 10^6 bytes. Alpha 6 as released; the same code with the size profile of `Cargo.toml` and without GPUI's keyring and
`notify-rust` (`PATCHES.md`); and that with the files and changes of alpha 7 in the core and in the app's sidebar, and with the second D-Bus library of the Linux app. `just size-check` measures and judges.

| Program | Alpha 6 | Built for size | Alpha 7 as released | Budget |
|---|---|---|---|---|
| `zookeepr`, static musl | 12.07 | 9.39 (reckoned) | 10.10 | 11 |
| `zookeepr-app`, Linux | 41.40 | 36.90 | 40.48 | 42 |
| `zookeepr-app.exe` | 27.84 | 26.83 | 30.44 | 32 |
| `zookeepr.exe` | 11.00 | 7.69 | 8.64 | none |
| Linux package, compressed | 23.93 | 21.27 | 22.94 | none |

The budgets are those of 2026-12-27 (before: 10, 40 and 25). Since 2026-12-28 they are 11, 62 and 54, for PDF and for diagrams in the file page.
Markdown and SVG in the file page are 1.02 MB of the Linux app: 41.26 against 40.23, both built here on 2026-12-28.
Diagrams are 12.29 MB of it: 59.12 against 46.84, both built here on 2026-12-29, their engine built for size.
With PDF it was 46.57 before the pictures, tables and logs of the same day were merged; 47.42 with its engine built for speed.

zookeepr's own notifications are 0.19 MB of the Windows app: 54.09 against 53.90, over its budget. With what only dates, Markdown pages, PDF,
diagrams, SVG and screen readers use at `"s"` too, it is 53.91 (2026-12-30); neither terminal output nor drawing goes through those.

**One copy of what is generic** (2026-12-30, the same commit before and after, built here):

| Program | Before | After | Budget |
|---|---|---|---|
| `zookeepr-app.exe` | 53.94 | 52.27 | 54 |
| `zookeepr-app`, Linux | 61.21 | 60.42 | 62 |
| `zookeepr`, static musl | 10.48 | 10.51 | 11 |

What the bytes of the Windows app are, by the linker's map (`cargo rustc … -- -C link-arg=/MAP:FILE`), code, data and unwind data together:

| | Before | After |
|---|---|---|
| Diagrams: merman, its HTML and YAML readers | 12.57 | 12.57 |
| Our own code and the protocol | 12.08 | 11.17 |
| GPUI, its Windows platform, layout, accessibility | 6.56 | 6.55 |
| The fonts | 4.44 | 4.44 |
| PDF, with its fonts, Asian tables and colour profiles | 3.96 | 3.95 |
| Picture decoders | 3.61 | 2.63 |
| JSON, settings, log, dates, Markdown | 2.06 | 2.39 |
| Colours of code, search patterns with their Unicode tables | 1.95 | 1.95 |
| Reading and shaping fonts | 1.73 | 1.73 |
| SVG | 1.22 | 1.21 |
| Rust's `core`, `alloc` and `std` | 1.14 | 1.13 |
| The rest: C runtime, jump tables, function table, relocations | 2.62 | 2.56 |

- **Pictures, 0.98 MB.** What `image` reads with is generic, so GPUI, its Windows platform and the app each had every decoder and encoder, compiled for
  speed whatever `Cargo.toml` says of `image`. The app now decodes in `raster.rs` alone, without OpenEXR, and the platform's copy is gone (`PATCHES.md`).
- **Messages of a core, 0.51 MB.** They are read and written in `zookeepr-proto` (`json.rs`), which is built for size, once instead of
  once for each way they come. The core shares that code and grows by 0.02.
- **0.18 MB**: the records of the crate `log`, which nobody reads (feature `quiet`), and `image`, `simplecss`, `zune-inflate`, `alloc-stdlib` and
  `color` at `"s"`.

Speed, before and after in turns on a busy PC (load 20 to 35, so times spread by half; the least and the middle one count). The first five
rows compare the seven crates that got `"s"` on the same day without a measurement, and `image`, at 3 and at `"s"`; Linux where not said otherwise:

| | At 3, or before | At `"s"`, or after |
|---|---|---|
| A page of text of a PDF of 500, 893 px wide (`kurbo`, `pxfm`), median of 60, three runs | 13.2, 15.8, 14.0 ms | 15.7, 13.9, 9.4 ms |
| An SVG of 4,000 curves (`kurbo`), least of 15, three runs | 280, 252, 250 ms | 230, 233, 354 ms |
| An SVG with 20 embedded pictures (`data-url`, `imagesize`), least of 15, three runs | 88, 82, 87 ms | 84, 77, 98 ms |
| `docs/DECISIONS.md`, 452 KB, read (`pulldown-cmark`), least of 200, three runs | 5.7, 5.5, 5.9 ms | 5.7, 6.0, 6.0 ms |
| The time zone, first asked (`jiff-core`), least of three | 0.84 ms | 0.85 ms |
| A JPEG, a PNG and a WebP of 12 megapixels (`image`), least of 7 | 45, 109, 70 ms | 68, 138, 107 ms |
| Largest diagram, `docs/ROADMAP.md`, least of 9, three runs | 102, 89, 112 ms | 109, 95, 132 ms |
| A terminal's new screen, update + draw, median, three runs | 3.0, 3.0, 3.2 ms | 3.5, 3.1, 3.4 ms |
| The 200 × 60 grid, update + draw, median, three runs | 1.8, 1.7, 1.8 ms | 1.8, 1.8, 1.7 ms |
| Start to the first frame, Xvfb with a software renderer, median of 40 | 189 ms | 183 ms |
| Private memory 12 s after that, median of 8 | 43.5 MB | 43.6 MB |
| Windows: start to first frame and end (`--smoke`), processor time, median of 50 | 359 ms | 359 ms |

`accesskit_windows` runs only while a screen reader or the like asks, and was not measured. A large photo opens 25 to 40 ms later, off the UI thread.

Not done, for whoever looks for more: OpenEXR in GPUI's own copy (0.5 MB, needs a vendored `image` or GPUI), the paths of the builder's
crates in panic messages (0.09, needs a flag that differs by machine), and no unwinding (5.8, a panic would end the app).

The price of building for size, measured in the review before alpha 7 on Linux, against alpha 6 as released: a flood of 24 MB of output
costs 3 % more CPU time in the core, at the same throughput, and 300 full redraws cost 3.5 % more in the app (llvmpipe, no GPU).

The core's 9.39 is the measured 9.46 at `"z"` less the 0.07 of the unwind tables below. The sidebar is 2.3 MB of the Linux app and
3.0 of the Windows one, comments and Windows servers included. zbus 6.9 beside GPUI's zbus 5 is 0.8 of the Linux app.

What took the space in alpha 6 (symbol sizes of an unstripped build, MB):

- **Core**: its own code 2.7, `core`/`alloc`/`std` 1.8, HTTPS (aws-lc, rustls, ureq) about 1.9, libghostty-vt with its tables
  about 1.8, JSON and the protocol 1.0, unwind tables 1.0, clap 0.25. Nothing big is embedded; the texts are 22 KB.
- **Linux app**: its own code 5.5 with the generics it instantiates, the fonts 3.9, unwind tables 3.2, wgpu with naga 2.9, D-Bus
  with accessibility 3.8 (two versions of zbus), GPUI 2.4, picture decoders 2.2 (half of it formats that only GPUI asks for).

| Step | Core | Linux app |
|---|---|---|
| HTTPS, command line, settings, logs, D-Bus, icons, clipboard pictures at `opt-level = "s"` | −0.37 | −2.30 |
| The core, JSON and the protocol at `"s"` | −1.89 | with the row above |
| The core itself at `"z"` | −0.35 | |
| No unwind tables for aws-lc's C code, which calls no Rust | −0.07 | |
| No keyring, no `notify-rust`: 35 packages, the second zbus | | −2.21 |
| The messages of Wayland and X11 at `"s"` | | −0.08 |

Speed, alpha 6's profile against this one, alternating on a busy PC. Instructions and cycles are those in user space, counted by
the CPU; instructions repeat within 1 %, cycles and times spread by 10 to 20 %:

| | Before | Now |
|---|---|---|
| 200 MB of ANSI output through PTY holder and core, instructions | 10.36 G | 10.43 G |
| The same, cycles (least to most of 14 runs) | 7.3 to 8.2 G | 7.6 to 9.0 G |
| The same, share of our own code in those cycles (sampled, 3 runs) | 6.9 % | 11.2 % |
| The same, wall time | 4.0 to 7.7 s | 4.0 to 9.8 s |
| App: main thread per full redraw of a 200×60 grid, instructions | 51.2 M | 50.9 M |
| App: launch to first frame, CPU time | 255 ms | 250 ms |
| `zookeepr terminal list` with 13 terminals: the core's part, instructions | 0.60 M | 0.75 M (0.04 ms more) |

The four points of our own code are mostly locks that are no longer inlined: 1.6 µs for each 4 KB of output, one percent of all CPU
time of that path, since four fifths of it are the kernel's. libghostty-vt, which has the rest, is the same code. At `"s"` the core
loses half of that and is 0.4 MB over its budget.

Tried and not taken: `"z"` for the libraries (larger than `"s"`), folding identical functions with lld or more rounds of it in
MSVC's linker (under 0.1 MB), compressed fonts (1.6 MB, for 4 MB of memory and a later first frame), relative relocations
in the app (needs glibc 2.36), and the app's own crate at `"s"`: 3.3 MB less on Linux and on Windows (23.53 MB there, before the sidebar), but 4 % more
instructions for each full redraw.

## 0.1.0-alpha.1

The [Linux](perf/2026-12-21-linux.md) and [Windows](perf/2026-12-21-windows.md) reports are reference measurements
on P3, not certification of the P1 or P2 budgets. Linux/WSLg's warm first-frame p95 was 346 ms against a 300 ms
target; Windows CLI status p95 was 11.2 ms against a 10 ms target. The raw reports retain those misses.

The Linux fake-time UI checks initially aborted in the local graphics backend; the Windows run reported an
unexpected timer in one unfocused scenario. All 18 targeted timer and spinner checks subsequently passed on
both platforms with the no-GPU backend. The Windows WSL performance sample did not finish: the scratch guest
used a non-root default user, but the benchmark requires a writable `/root/zk-perf`. These runs do not certify
WSL performance or replace the manual P1/P2 checks.

## How the Linux rows are measured

`just perf` builds release binaries (static musl `zookeepr`, `zookeepr-app`, the testkit helpers) into
`target/perf/bin/` and runs `crates/zookeepr-testkit/tests/perf_m1.rs::perf_m1_linux`, which is `#[ignore]` in normal
suites. Each group runs in its own isolated `ZOOKEEPR_HOME`. The run rewrites the block between the Linux markers
and then fails if any row is over budget. The rows this run cannot measure are listed below the block.

- **Throughput.** 100 MB (10^6 bytes per MB) of the seeded ANSI mix (`zk-emit --ansi-mix`, seed 100) is written to
  a file and `cat`ed in a 130×48 terminal that is held at a `zk-test-block` gate until timing starts. The
  detached run is the daemon's parse alone: it times from the gate release to the terminal's exit event, and the
  PTY reader drains before that event is sent. The visible-tab run attaches an owner first and times until
  `CLOSE`, so the bridge and a mirror parsing in the test process are included. A third run `cat`s the file into a
  bare PTY that the test drains with no parser, which gives this machine's kernel ceiling for every PTY row. Median
  of 3. The row passes when the detached median is at least 75 % of the ceiling median from the same run
  (hardware-relative budget: user, 2026-12-14). The absolute MB/s are reported, and 100 MB/s stays a reported
  figure for the reference CI machine that never fails the row.
- **Attach paint.** `terminal.attach` is timed until its `PAINT_END` is fed into a mirror. History is 12 MB of the
  ANSI mix at 130 columns, which fills the scrollback to its cap (10 000 lines or 8 MiB, whichever binds first; the
  row shows the line count painted). PLAN's recorded Claude session fixture does
  not exist yet. The alt-screen fixture is a full alternate screen of the same mix. 30 samples; p50 and p95.
- **Memory.** `RssAnon` from `/proc/<pid>/status` is the private-memory metric (D25a), with `VmRSS` beside it. MB
  are 10^6 bytes. The daemon is measured with 0, 1 and 4 terminals at full scrollback, and the bridge is the
  testkit's `core connect` after the 4 paints. One run each (PLAN asks for the max of 5 runs).
- **First frame.** The time from the spawn of `zookeepr-app` (wall clock) to the stamp of its
  `zookeepr::perf: first frame presented` record in `<state>/app.log`, written from the second next-frame callback
  after the window opens. Each launch is SIGKILLed once measured. Launch 0 (fresh home) is dropped. The next 30
  launches, 3 s apart, are the warm samples. An immediate relaunch after the kill took 1.5–3 s on WSLg, nearly
  all of it between `main` and GPUI's start, against 0.1–0.4 s from `main` with the gap. The row also shows the
  p50 from spawn to the app's `started` record, which covers exec, dynamic linking and the WSL Dozen re-exec. The
  app gets a writable `HOME` under the instance (the testkit's fake `HOME` has read-only `.config`/`.local`).
- **Idle wakeups.** With 4 quiet terminals (`cat`), the last launched app stays up. After a settle period the
  run waits up to 60 s for one second in which none of the three processes switched, so the app's first connect
  and paint are over (a busy machine stretches them). Then it takes 3 windows. In each window it sums the voluntary and involuntary context switches over every thread of
  the daemon, the app's `core connect` and the app. `perf` and `pidstat` are not installed on the dev box, so
  `/proc` is the method, as in the S3 spike. The window is 10 s by default (`ZOOKEEPR_PERF_IDLE_S=60` gives PLAN's
  60 s). Window focus is whatever the compositor gives a new window.

## How the Windows rows are measured

`just perf` on Windows (or `just perf-win` from WSL, which builds and stages the musl core first) builds release
binaries into `target/perf/bin/` (with `ghostty-vt.dll` and the bundled `conpty\`) and runs
`tests/perf_m1/windows.rs::perf_m1_windows` **outside cargo**: cargo puts its children in a kill-on-close job that
forbids breakaway, where a persistent core refuses to start (`breakaway_denied`, D10). The run rewrites the block
between the Windows markers.

- **Throughput.** Bundled vs inbox ConPTY: the inbox run deletes `install\conpty` before its daemon starts (D20
  fallback; `core.log` is checked). `zk-emit` writes the 100 MB seeded mix from memory, held at a pipe until timing
  starts. The ceiling is a bare pseudoconsole of the same flavour hosted by the test process (`sys_windows::conpty_drain`,
  64 KiB reads, no parse). 5 runs, ceiling and daemon interleaved; gated like Linux (≥ 75 %). ConPTY's rate swings
  between ~25 and ~50 MB/s from run to run on a busy desktop: the console host, not the daemon, is the limit.
- **Memory.** `PrivateUsage` (the `PagefileUsage` field of `SystemProcessInformation`), D25a. Tray-only is measured
  12 s after `WM_CLOSE` to the GPUI window, and 12 s after a `--background` start.
- **Idle wakeups.** Context switches per thread from `SystemProcessInformation` (the counter ETW's CSwitch events
  feed); CPU is user + kernel time. Registered distros are hidden in the instance's `config.toml`. The gate counts
  the process's own threads. Threads whose Win32 start address (`NtQueryInformationThread`) lies in a D3D11
  user-mode driver DLL (`nvwgf2umx.dll`, `amdxx64.dll`, `atidxx64.dll`, the Intel ones, `d3d10warp.dll`) are the
  driver's: they get their own, ungated row (D25a, 2026-12-15; the NVIDIA driver wakes at about the refresh rate
  while a device exists).
- **First frame.** Two rows: the GPUI window visible (`IsWindowVisible`, polled every ~1 ms; black before the GPU
  device exists), and the first content frame (the `first frame presented` stamp), which the gate applies to.
- **Adapter.** The D3D11 user-mode driver loaded in the app (Toolhelp module list).
- **WARP.** GPUI 0.3.0 has no WARP switch. `ZOOKEEPR_PERF_WARP_APP` names an app built against a throwaway copy of
  `gpui_renderer_d3d11` 0.3.0 whose `get_adapter` uses `IDXGIFactory4::EnumWarpAdapter` (`cargo build --release -p
  zookeepr-app --config patch.crates-io.gpui_renderer_d3d11.path='…'` in a separate clone; nothing is vendored).
- **WSL.** `ZOOKEEPR_PERF_WSL_DISTRO` names a throwaway distro (2026-12-15: Alpine 3.21.3 minirootfs imported as
  `zk-perf`, `util-linux-misc` added because busybox `setsid` has no `-f`, unregistered after the run). The musl core
  is piped in; the test client talks over `wsl.exe -d <distro> --exec … core connect`.
- **Black first frame** (S3, scripted, not in `just perf`): the window is set topmost when it appears and its client
  area is screen-captured every ~21 ms for 1.5 s; no capture had more than 0.3 % of pixels above luma 160, on NVIDIA
  and WARP.

## Results

<!-- perf:linux:begin (written by `just perf`; edit outside the markers) -->
### Linux

| Machine | |
|---|---|
| Date | 2026-12-14 20:28 UTC |
| Commit | 216e4bd + uncommitted changes |
| Profile | P3 dev box (reference only; PLAN judges on P1) |
| CPU | AMD Ryzen 7 9800X3D 8-Core Processor (16 threads) |
| RAM | 30.2 GiB |
| OS | Fedora Linux 45 (WSL) (kernel 6.18.58.1-microsoft-standard-WSL2) |
| WSL distro | FedoraLinux-45 |
| Display | WAYLAND_DISPLAY=wayland-0 DISPLAY=:0 |
| Build | release; zookeepr static musl (zig cc) |
| Binaries | /home/mojangplsfix/projects/zookeepr/target/perf/bin |
| Load average at start (1/5/15 min) | 2.84 / 9.17 / 6.91 |

Idle: 3 × 10 s windows after 5 s settle; latencies: 30 samples.

| Row | Budget | Measured | Result | Method / note |
|---|---|---|---|---|
| `cat` 100 MB, daemon parse, detached (AC-BUD-12) | ≥ 75 % of the bare-PTY ceiling (100 MB/s reported for the reference CI machine) | median 55 MB/s (min 55, max 58; n = 3); 81 % of the ceiling | PASS | gate release → the terminal's exit event (the reader drains before it); medians of the same run |
| `cat` 100 MB into a bare PTY, no parse (this machine's ceiling) | record | median 68 MB/s (min 61, max 70; n = 3) | record | the test process drains the master in 64 KiB reads; bounds every PTY row above |
| `cat` 100 MB in a visible tab: daemon → bridge → mirror | record | median 45 MB/s (min 44, max 48; n = 3) | record | owner attach with crediting; ends at `CLOSE`; the mirror parses in the test process |
| Attach paint, full scrollback (the 10k-line row), native (AC-BUD-11) | p95 < 50 ms | p95 15.1 ms, p50 12.7 ms (n = 30; 4689 lines, 769 KiB painted) | PASS | `terminal.attach` sent → `PAINT_END` fed into the mirror; 12 MB of the seeded ANSI mix fill the scrollback |
| Attach paint, alt-screen agent fixture | record | p95 1.1 ms, p50 0.9 ms (n = 30; 23 lines, 6 KiB painted) | record | a full alternate screen of the ANSI mix |
| Daemon memory, no terminal (AC-BUD-08) | ≤ 15 MB | 0.2 MB RssAnon (2.5 MB VmRSS) | PASS | gated on RssAnon (private memory, D25a); libghostty `MEMORY_USAGE` is not exposed yet |
| Daemon memory, 1 terminal at full scrollback (AC-BUD-08) | ≤ 25 MB | 8.6 MB RssAnon (12.6 MB VmRSS) | PASS | gated on RssAnon (private memory, D25a); libghostty `MEMORY_USAGE` is not exposed yet |
| Daemon memory, 4 terminals at full scrollback (AC-BUD-08) | ≤ 55 MB | 33.9 MB RssAnon (37.9 MB VmRSS) | PASS | gated on RssAnon (private memory, D25a); libghostty `MEMORY_USAGE` is not exposed yet |
| Bridge `core connect` memory (AC-BUD-09) | ≤ 5 MB | 0.1 MB RssAnon (1.8 MB VmRSS) | PASS | after carrying the paints of the 4 terminals |
| First frame after launch, warm (AC-BUD-04) | p95 < 300 ms | p95 131 ms, p50 122 ms (n = 30); spawn → `main` p50 3 ms | PASS | spawn → `zookeepr::perf: first frame presented` stamp in `app.log` (second next-frame callback); launches 3 s apart |
| Daemon idle wakeups, 4 quiet terminals (AC-BUD-02) | ≤ 0.1/s | max 0.00/s (0.00 / 0.00 / 0.00 per 10 s window) | PASS | voluntary + involuntary context switches over every thread; window focus as the compositor left it |
| Bridge `core connect` idle wakeups, 4 quiet terminals (AC-BUD-02) | ≤ 0.1/s | max 0.00/s (0.00 / 0.00 / 0.00 per 10 s window) | PASS | voluntary + involuntary context switches over every thread; window focus as the compositor left it |
| App idle wakeups, 4 quiet terminals (AC-BUD-02) | ≤ 1/s | max 0.00/s (0.00 / 0.00 / 0.00 per 10 s window) | PASS | voluntary + involuntary context switches over every thread; window focus as the compositor left it |
| App private memory, window open, 4 quiet terminals | record | 32.7 MB RssAnon (141.9 MB VmRSS) | record | after the idle windows; no tab is driven from outside the app |

<!-- perf:linux:end -->

The Linux rerun at 2026-12-15 05:23 UTC, checking the Windows idle-wakeup fix, measured app idle wakeups of 0.00 / 0.00 / 0.00 per 10 s window (PASS). The block above stays the 2026-12-14 run: the 05:23 run started at load average 22.7 (other builds), which skewed its throughput and first-frame rows (first frame p95 930 ms, p50 145 ms). The Windows-only transient could not occur on Linux, which has no WSL distros to hide.

### Linux rows not run

| Row | Budget | Why |
|---|---|---|
| UI frame rate during `cat` (AC-BUD-12) | ≥ 30 fps | the app has no frame-rate trace yet |
| First frame after launch, cold (AC-BUD-04) | p95 < 1 s | needs `echo 3 > /proc/sys/vm/drop_caches` (root) between launches |
| App private memory, 1 visible terminal, 10k lines (AC-BUD-06) | ≤ 120 MB | needs a visible tab driven inside the app; the M1 app cannot be driven from outside |
| App private memory, 4 terminals: 1 visible + LRU 2 + 1 detached (AC-BUD-07) | < 150 MB | same as AC-BUD-06 |
| App idle timers (AC-BUD-01) | 0 | a code property checked by the UI `perf` area and the daemon idle-timer suite, not by this run |

### UI frame times on a software renderer (M5.U2, 2026-12-18)

`just ui-frames` (release, `tests/ui/frames.rs`, `#[ignore]`): the UI harness on `gpu-headless`, 120 timed frames per
row after 10. A frame is the app's update with GPUI's draw of the window (layout, prepaint, paint: GPUI draws the
whole window for any change), then the raster of the scene read back to the CPU (a present does not read back, so
these are upper bounds). The terminal row also parses one screen of output per frame. Linux, P3 dev box (WSLg),
`llvmpipe (LLVM 23.1.6, 256 bits)` through lavapipe; load average 0.9 for the 16-thread run, 5.3 for the
`LP_NUM_THREADS=4` run (about P2's 4 vCPU).

| Frame | llvmpipe, 16 threads: total p50 / p95 / max (ms) | llvmpipe, 4 threads: p50 / p95 / max (ms) | update + draw p95 (ms) | glyph sprites |
|---|---|---|---|---|
| Tab strip: the hover moves to the next tab (c3-main, 1280 × 800) | 5.9 / 7.2 / 8.2 | 5.6 / 6.1 / 6.9 | 0.9–1.0 | 903 |
| Panel: the hover moves to the next tree row (c3-main, 1280 × 800) | 5.6 / 6.4 / 6.9 | 5.5 / 6.1 / 6.8 | 0.9–1.1 | 904 |
| Terminal: a new 122 × 43 screen of 256-colour text, parsed and painted (1015 × 768 px) | 6.5 / 7.3 / 7.7 | 7.0 / 7.8 / 10.4 | 1.4–1.5 | 5,247 |
| Gate grid: the static 200 × 60 grid redrawn (`s-gate-grid`) | 6.5 / 7.0 / 7.6 | 8.7 / 12.9 / 18.0 | 1.1–1.6 | 12,012 |

**The files and changes** (2026-12-27, the same box and renderer, release build, load average 16, other builds beside it), with the
terminal's row of the same run:

| Frame | total p50 / p95 / max (ms) | update + draw p95 (ms) | glyph sprites |
|---|---|---|---|
| Terminal: a new 124 × 44 screen of 256-colour text, parsed and painted | 5.7 / 6.5 / 8.5 | 2.3 | 5,457 |
| Changes: 79,000 lines of 100 files in one scroll, moved by the wheel (1280 × 800) | 4.5 / 6.0 / 9.5 | 1.2 | 2,303 |
| Changes: the same, a whole view further every frame, the diffs and colours arriving meanwhile | 6.0 / 22.8 / 56.6 | 7.9 | — |

**The find line** (2026-12-29, the same box, release build, three other builds beside it) over those 79,000 lines, all read, with a letter more or less of a
word that every line has, so 79,000 matches: 11.0 ms update + draw at the median of 120 keys, with the raster 38.0; the wheel over the changes took 1.5 and 5.8 in the
same run. Reading the 100 files for it took 7.3 s there; matches count and can be gone to while they come. With no find line open nothing is looked for.

**Markdown** (2026-12-28, the same box and renderer, release build): `docs/DECISIONS.md`, 364 KB in 1,122 blocks, is read in 3.2 ms on a
background thread. A view in which every block is new, as at the first look, takes 1.5 ms to lay out and draw. The app holds 25 MB more
with it open than with a file of one line, 3 of them only after scrolling through all of it, and draws nothing while it rests.

| Frame | total p50 / p95 / max (ms) | update + draw p95 (ms) | glyph sprites |
|---|---|---|---|
| Terminal: a new 124 × 44 screen of 256-colour text, parsed and painted | 4.2 / 4.7 / 5.1 | 1.4 | 5,457 |
| Markdown: `docs/DECISIONS.md`, scrolled by the wheel (1280 × 800) | 3.0 / 3.8 / 6.5 | 1.4 | 2,043 |
| Markdown: the same, a whole view further every frame | 3.8 / 5.1 / 7.3 | 2.8 | 1,971 |

With the smaller text of 2026-12-29 more of it is in sight: 3.6 / 5.3 / 7.3 by the wheel and 5.0 / 6.8 / 7.8 a view further, beside 5.4 / 6.6 / 7.8 of the
terminal in the same run.

**Diagrams** (2026-12-29, the same box, release build with the engine built for size), from the start of their process to the last pixel, at their own size, the
median of 9. They are drawn one at a time off the UI thread, those in sight alone.

| Diagram | Size | Time |
|---|---|---|
| The smallest of our own ten: a flowchart of `docs/PLAN.md` | 1,154 × 274 | 18 ms |
| The middle one: a state diagram of `docs/research/core-daemon.md` | 898 × 1,141 | 47 ms |
| The largest: the flowchart of `docs/ROADMAP.md` | 4,689 × 914 | 98 ms |

**PDF** (2026-12-28, the same box, release build with the engine built for size), drawn in its own process, 893 px wide.

| File | Opened in | A page, median / max |
|---|---|---|
| 500 pages of text, 0.7 MB | 7 ms | 18 / 30 ms (the first 60) |
| 5 pages scanned at 600 dpi, 56 MB | 108 ms | 178 / 182 ms |

Private memory of the app: 83 MB with a file of one line, 151 with the 500 pages, 181 after going through 240 of them; the process 5 MB. With the scan
243 and 58 MB. When the page is left the process is gone.

Frames of the 500 pages (2026-12-29, `just ui-frames`): 7.1 / 13.1 / 15.3 ms (p50 / p95 / max) scrolled by the wheel, 12.6 / 16.3 / 18.1 a whole view further
every frame, of which 7.5 (p95) are update and draw.

**Scrolling a terminal by pixels** (2026-12-29, the same box and renderer, release build, load average 22, other builds beside it): a
terminal of 124 × 44 scrolled back through 2,000 lines of 256-colour text. Whole rows are what it did before and does with reduced motion.

| Frame | total p50 / p95 / max (ms) | update + draw p50 / p95 (ms) | glyph sprites |
|---|---|---|---|
| By whole rows, three every frame | 5.2 / 6.6 / 9.8 | 1.2 / 1.6 | 5,463 |
| By 7 px every frame, between two rows | 5.7 / 8.0 / 11.2 | 1.1 / 1.8 | 5,583 |

A turn of the wheel was one such frame and is now one per refresh of the display for 120 ms; at rest there is none.

On llvmpipe every row stays far inside 33 ms (30 fps): the raster is 75–90 % of a frame and grows little with 13 × the
glyph sprites (gate grid against the chrome).

**WARP** (Windows 11, Ryzen 7 9800X3D, `Microsoft Basic Render Driver` through wgpu's D3D12, 2026-12-18).
gpui_renderer_wgpu 0.3.0 creates its wgpu instance with Vulkan and GL only, so `GPUI_DEVICE_ID=008c` alone found no
WARP adapter and the run took the RTX 5080. `just ui-frames` now builds against a throwaway copy with D3D12 added,
the way `just perf` builds its WARP app.

| Frame (WARP, wgpu D3D12) | total p50 / p95 / max (ms) | update + draw p50 / p95 (ms) | raster + readback p50 / p95 (ms) | fps at p95 | glyph sprites |
|---|---|---|---|---|---|
| Tab strip: the hover moves to the next tab | 31.7 / 34.4 / 35.6 | 1.2 / 1.6 | 30.4 / 32.8 | 29 | 991 |
| Panel: the hover moves to the next tree row | 32.5 / 34.4 / 36.4 | 1.4 / 1.9 | 31.1 / 32.8 | 29 | 992 |
| Terminal: a new 122 × 43 screen, parsed and painted | 152.7 / 286.5 / 401.4 | 3.3 / 6.7 | 147.3 / 283.2 | 3 | 5,247 |
| Gate grid: the static 200 × 60 grid redrawn | 274.9 / 357.5 / 395.3 | 1.4 / 3.3 | 266.3 / 355.4 | 3 | 12,012 |

On WARP the raster is nearly the whole frame and grows with the glyph sprites: about 30 ms for the chrome's 1,000,
150–290 ms for a full terminal's 5,000, and 270–360 ms for the gate grid's 12,000. So sprites dominate there, which is
the case where the roadmap names the optional `tiny-skia` sprite atlas. The shipped Windows renderer is
gpui_renderer_d3d11, not wgpu's D3D12, and these rows do not measure it: the D3D11-on-WARP frame time (and with it
AC-PERF-10's ≥ 30 fps p5 on WARP) is human-pending with M5.X5's WARP VM row, and the atlas question waits for it. The Intel-iGPU (P1) run is
human-pending.

### Memory per hidden tab (M5.T1, 2026-12-17)

`term_view::memory::hidden_tab_memory_{within,after}_10_s` in the UI suite (`#[ignore]`, one test per process, run
with `-- --ignored --exact … --nocapture`): 24 terminal views at 131×49 cells, each mirror holding 2,000 lines of
256-colour text plus a full screen, are shown once each and hidden again; the `RssAnon` delta over the 23 tabs
hidden after the baseline, divided by 23, is what one hidden tab holds beyond its mirror. Debug test build, Linux
(WSLg), `gpu-headless` backend, 3 runs each.

| Hidden tab holds (beyond its mirror) | Before (wave14) | After |
|---|---|---|
| hidden < 10 s | 3,853–3,974 KiB | 912–1,038 KiB (no shaped rows) |
| hidden > 10 s | 3,851–3,963 KiB | 61–96 KiB (no shaped rows, no render state) |
| each mirror (unchanged, D8) | 3,091–3,346 KiB | 3,096–3,366 KiB |

<!-- perf:windows:begin (written by `just perf` on Windows; edit outside the markers) -->
### Windows

| Machine | |
|---|---|
| Date | 2026-12-15 05:09 UTC |
| Commit | 7f4c445 |
| Profile | P3 dev box (reference only; PLAN judges on P1) |
| CPU | AMD Ryzen 7 9800X3D 8-Core Processor (16 threads) |
| RAM | 61.6 GiB |
| OS | Microsoft Windows 11 Pro 10.0.26300 |
| GPUs | AMD Radeon(TM) Graphics (driver 32.0.21045.29003); NVIDIA GeForce RTX 5080 (driver 32.0.16.2147) |
| Monitor scale (per-monitor DPI) | 100 %, 100 %, 100 % |
| Build | release; x86_64-pc-windows-msvc, +crt-static; bundled ConPTY 1.24.260710001 |
| Binaries | C:\dev\zk-gpui\target\perf\bin |
| CPU load at start | 65 % |

Idle: 3 × 10 s windows after 5 s settle; latencies: 30 samples.

| Row | Budget | Measured | Result | Method / note |
|---|---|---|---|---|
| `cat` 100 MB, daemon parse, detached, bundled ConPTY (AC-BUD-12) | ≥ 75 % of the bare bundled ConPTY ceiling | median 57 MB/s (min 30, max 62; n = 5); 102 % of the ceiling | PASS | gate release → the terminal's exit event; `zk-emit` writes the seeded mix from memory as the `cat` |
| `cat` 100 MB into a bare bundled ConPTY, no parse (this machine's ceiling) | record | median 56 MB/s (min 53, max 59; n = 5) | record | this process hosts the pseudoconsole and drains its output pipe in 64 KiB reads; ends at the pipe's EOF |
| `cat` 100 MB in a visible tab, bundled ConPTY: daemon → bridge → mirror | record | median 51 MB/s (min 25, max 54; n = 5) | record | owner attach with crediting; ends at `CLOSE`; the mirror parses in the test process |
| `cat` 100 MB, daemon parse, detached, inbox ConPTY (AC-BUD-12) | ≥ 75 % of the bare inbox ConPTY ceiling | median 10 MB/s (min 9, max 14; n = 5); 102 % of the ceiling | PASS | gate release → the terminal's exit event; `zk-emit` writes the seeded mix from memory as the `cat` |
| `cat` 100 MB into a bare inbox ConPTY, no parse (this machine's ceiling) | record | median 10 MB/s (min 9, max 13; n = 5) | record | this process hosts the pseudoconsole and drains its output pipe in 64 KiB reads; ends at the pipe's EOF |
| Attach paint, full scrollback (the 10k-line row), native (AC-BUD-11) | p95 < 50 ms | p95 12.7 ms, p50 11.3 ms (n = 30; 4689 lines, 769 KiB painted) | PASS | `terminal.attach` sent → `PAINT_END` fed into the mirror; 12 MB of the seeded ANSI mix through ConPTY fill the scrollback |
| Attach paint, alt-screen agent fixture | record | p95 0.6 ms, p50 0.5 ms (n = 30; 23 lines, 6 KiB painted) | record | a full alternate screen of the ANSI mix |
| Daemon memory, no terminal (AC-BUD-08) | ≤ 15 MB | 1.6 MB PrivateUsage (11.1 MB working set) | PASS | gated on PrivateUsage (private memory, D25a); the per-terminal ConPTY hosts are their own processes |
| Daemon memory, 1 terminal at full scrollback (AC-BUD-08) | ≤ 25 MB | 10.2 MB PrivateUsage (20.9 MB working set) | PASS | gated on PrivateUsage (private memory, D25a); the per-terminal ConPTY hosts are their own processes |
| Daemon memory, 4 terminals at full scrollback (AC-BUD-08) | ≤ 55 MB | 37.3 MB PrivateUsage (47.5 MB working set) | PASS | gated on PrivateUsage (private memory, D25a); the per-terminal ConPTY hosts are their own processes |
| Bridge `core connect` memory (AC-BUD-09) | ≤ 5 MB | 1.4 MB PrivateUsage (10.6 MB working set) | PASS | after carrying the paints of the 4 terminals |
| D3D11 adapter | record | hardware: NVIDIA (nvwgf2umx.dll) | record | the D3D11 user-mode driver loaded in the app process (Toolhelp module list) |
| Window visible (black) after launch, warm | record | p95 189 ms, p50 161 ms (n = 30) | record | spawn → the GPUI window is visible (`IsWindowVisible`, polled every ~1 ms); painted with the black class brush before the GPU device exists |
| First content frame after launch, warm (AC-BUD-04) | p95 < 300 ms | p95 356 ms, p50 322 ms (n = 30); spawn → `main` p50 16 ms | **FAIL** | spawn → `zookeepr::perf: first frame presented` stamp in `app.log` (second next-frame callback); launches 3 s apart |
| Daemon idle wakeups, 4 quiet terminals (AC-BUD-02) | ≤ 0.1/s | max 0.00/s (0.00 / 0.00 / 0.00 per 10 s window) | PASS | context switches over the process's own threads (`SystemProcessInformation`, the counter ETW's CSwitch events feed; GPU driver threads are the next row); the app window as Windows left it |
| Bridge `core connect` idle wakeups, 4 quiet terminals (AC-BUD-02) | ≤ 0.1/s | max 0.00/s (0.00 / 0.00 / 0.00 per 10 s window) | PASS | context switches over the process's own threads (`SystemProcessInformation`, the counter ETW's CSwitch events feed; GPU driver threads are the next row); the app window as Windows left it |
| App idle wakeups, 4 quiet terminals (AC-BUD-02) | ≤ 1/s | max 0.10/s (0.10 / 0.00 / 0.00 per 10 s window) | PASS | context switches over the process's own threads (`SystemProcessInformation`, the counter ETW's CSwitch events feed; GPU driver threads are the next row); the app window as Windows left it |
| App GPU driver threads idle wakeups | record | max 70.20/s (70.20 / 69.80 / 68.00 per 10 s window) | record | threads whose start address is in a D3D11 user-mode driver (`nvwgf2umx.dll`, `amdxx64.dll`, `d3d10warp.dll` …): the driver's, not the app's, so not gated (D25a) |
| Idle CPU, 4 quiet terminals | record | daemon 0.00 ms/s, bridge 0.00 ms/s, app 0.00 ms/s | record | user + kernel time over the idle windows |
| App private memory, window open, 4 quiet terminals (D25a) | ≤ 120 MB | 79.9 MB PrivateUsage (66.9 MB working set) | PASS | after the idle windows; no tab is driven from outside the app |
| App private memory, tray-only after the window closed (D25a, AC-BUD-05) | ≤ 40 MB | 17.6 MB PrivateUsage (43.5 MB working set) | PASS | 12 s after `WM_CLOSE` to the GPUI window (its close button) |
| App private memory, tray-only from `--background` (D25a, AC-BUD-05) | ≤ 40 MB | 10.8 MB PrivateUsage (26.1 MB working set) | PASS | 12 s after a `--background` start (no window ever opened; the bridge is connected); D3D11 driver loaded: unknown (no D3D11 driver module found) |
| D3D11 adapter (WARP) | record | WARP (d3d10warp.dll; no vendor D3D11 driver loaded) | record | the D3D11 user-mode driver loaded in the app process (Toolhelp module list) |
| Window visible (black) after launch, warm (WARP) | record | p95 170 ms, p50 126 ms (n = 30) | record | spawn → the GPUI window is visible (`IsWindowVisible`, polled every ~1 ms); painted with the black class brush before the GPU device exists |
| First content frame after launch, warm (WARP) (AC-BUD-04) | p95 < 300 ms | p95 273 ms, p50 190 ms (n = 30); spawn → `main` p50 15 ms | PASS | spawn → `zookeepr::perf: first frame presented` stamp in `app.log` (second next-frame callback); launches 3 s apart |
| Daemon idle wakeups, 4 quiet terminals (AC-BUD-02) | ≤ 0.1/s | max 0.00/s (0.00 / 0.00 / 0.00 per 10 s window) | PASS | context switches over the process's own threads (`SystemProcessInformation`, the counter ETW's CSwitch events feed; GPU driver threads are the next row); the app window as Windows left it |
| Bridge `core connect` idle wakeups, 4 quiet terminals (AC-BUD-02) | ≤ 0.1/s | max 0.00/s (0.00 / 0.00 / 0.00 per 10 s window) | PASS | context switches over the process's own threads (`SystemProcessInformation`, the counter ETW's CSwitch events feed; GPU driver threads are the next row); the app window as Windows left it |
| App (WARP) idle wakeups, 4 quiet terminals (AC-BUD-02) | ≤ 1/s | max 0.00/s (0.00 / 0.00 / 0.00 per 10 s window) | PASS | context switches over the process's own threads (`SystemProcessInformation`, the counter ETW's CSwitch events feed; GPU driver threads are the next row); the app window as Windows left it |
| App GPU driver threads idle wakeups (WARP) | record | max 0.00/s (0.00 / 0.00 / 0.00 per 10 s window) | record | threads whose start address is in a D3D11 user-mode driver (`nvwgf2umx.dll`, `amdxx64.dll`, `d3d10warp.dll` …): the driver's, not the app's, so not gated (D25a) |
| Idle CPU, 4 quiet terminals (WARP) | record | daemon 0.00 ms/s, bridge 0.00 ms/s, app 0.00 ms/s | record | user + kernel time over the idle windows |
| App private memory, window open, 4 quiet terminals (WARP) (D25a) | ≤ 120 MB | 32.4 MB PrivateUsage (63.5 MB working set) | PASS | after the idle windows; no tab is driven from outside the app |
| App private memory, tray-only after the window closed (WARP) (D25a, AC-BUD-05) | ≤ 40 MB | 12.8 MB PrivateUsage (39.1 MB working set) | PASS | 12 s after `WM_CLOSE` to the GPUI window (its close button) |
| App private memory, tray-only from `--background` (WARP) (D25a, AC-BUD-05) | ≤ 40 MB | 10.8 MB PrivateUsage (26.2 MB working set) | PASS | 12 s after a `--background` start (no window ever opened; the bridge is connected); D3D11 driver loaded: unknown (no D3D11 driver module found) |
| WSL rows | — | not run: `ZOOKEEPR_PERF_WSL_DISTRO` names no throwaway distro | record | the run pipes a core into the distro and ends every `zookeepr` process in it |

<!-- perf:windows:end -->

### Windows rows not measured or open (2026-12-15)

| Row | Why |
|---|---|
| WSL rows (idle wakeups, in-distro memory, product total) | Not run in the S3-fix reruns (no throwaway distro). The 00:20 UTC run stopped: two in-distro `core keepalive` processes were alive (a relaunched keeper beside the first), so the one-keeper assertion failed. In-distro RssAnon seen then: connect 0.09 MB, daemon 0.45 MB, keepalive 0.13 MB. The app's `wsl.exe` bridge exited before the product total was sampled |
| First content frame on NVIDIA | p95 356 ms: a measured hardware exception for user review (D25a), see below |
| DPI 125/150/200 % | Every monitor of the dev box is at 100 %; changing display scale is a user setting (MANUAL) |

### Windows S3 fixes (2026-12-15)

The block above is the 05:09 UTC run of `just perf`, with the app built from `C:\dev\zk-gpui`. The WARP app was built from the same tree with the throwaway WARP `gpui_renderer_d3d11` copy (see "WARP" above). The fixes since the 00:20 UTC run:
1. **Demand-driven vsync thread** (vendored `gpui_platform_windows`, `PATCHES.md`). It parks until a window requests a frame (`schedule_frame` / `frame_waker`), and it invalidates only the windows that asked. Before, it flushed DWM and invalidated every window on every vblank.
2. **GPU device created on a thread at startup, window shown black first** (vendored). An explicit windowed start creates the D3D11 device on a thread while the app loads its state. The first window is created and shown black (class brush, redirection bitmap) before the device is ready, and gets its renderer once the device is ready.
3. **Bundled fallback fonts** (vendored). Fallback families resolve in the app's registered font collection.
4. **Tray-only holds no GPU device** (app, `ui/window.rs` and `ui/tray.rs`). `--background` starts GPUI headless. Closing the window switches it to headless, and opening one switches back. With `QuitMode::Explicit`, closing the window keeps the app in the tray.
5. **Gate scope** (testkit, D25a): the idle-wakeup gate counts the app's own threads. GPU driver threads (start address in a D3D11 user-mode driver DLL) are a separate, ungated row.
6. **Distros hidden for real** (testkit, `show_only`). The harness read `wsl.exe -l -q` as UTF-16, but this machine sets `WSL_UTF8=1`, so the output was UTF-8 and the instance's `[environments] hidden` list came out garbled. Nothing was hidden: the app linked the running `FedoraLinux-45`, whose deploy failed (no `linux/zookeepr` beside the perf app). It then reconnected on its AC-CORE-22 backoff, at 1, 3, 8, 18 and 60 s. Each attempt woke the main thread, a thread-pool worker and `VSyncProvider`, because the phase change sets the title and redraws. That was the 2.8–4.6/s in the first two idle windows (04:10 UTC run) and 0.00/s afterwards. App tracing in a scratch build showed each retry at those times. The harness now asks for `WSL_UTF8=1` itself, as the app does (`wsl_sys`).

The minimum-power adapter (`DXGI_GPU_PREFERENCE_MINIMUM_POWER`) was measured in a 03:58 UTC run and reverted. The AMD iGPU drives only the 239 Hz monitor and the window opens on the NVIDIA-driven primary, so the NVIDIA driver loaded anyway. Results with it:
- first frame p95 491 ms (p50 355);
- window PrivateUsage 136 MB;
- driver-thread wakeups unchanged at 68/s.

| Row | Before (00:20 UTC) | After (05:09 UTC) |
|---|---|---|
| App idle wakeups, own threads, NVIDIA | 776.1/s (all threads) | max 0.10/s (0.10 / 0.00 / 0.00 per window) |
| GPU driver threads idle wakeups, NVIDIA (not gated) | (included above) | 68–70/s |
| App idle wakeups, own threads, WARP | 722.6/s (all threads) | max 0.00/s |
| Window visible (black), p95 (p50), NVIDIA / WARP | not measured | 189 ms (161) / 170 ms (126) |
| First content frame p95 (p50), NVIDIA | 518 ms (482) | 356 ms (322), hardware exception |
| First content frame p95 (p50), WARP | 294 ms (268) | 273 ms (190) |
| Tray-only after the window closed, NVIDIA / WARP | the app exited | 17.6 MB / 12.8 MB |
| Tray-only from `--background`, NVIDIA / WARP | 64.5 MB (D3D11 on NVIDIA) / 11.8 MB | 10.8 MB / 10.8 MB (no D3D11 driver loaded) |
| Window private memory, NVIDIA / WARP | 80.3 MB / 31.3 MB | 79.9 MB / 32.4 MB |
| Nerd Font icons in the chrome | missing-glyph boxes | rendered (rail, search, settings, panel toggle; screen capture) |

**Black first state.** A scripted capture of the client area every ~25 ms after the window first became visible showed it black (mean luma 0.3, no pixel above luma 160) until the first frame, then the UI. DirectComposition content presents over the black redirection surface.

**GPU driver threads (not gated).** Per-thread context switches for a settled window, with thread start addresses from `NtQueryInformationThread`:
- An `nvwgf2umx.dll` thread wakes 61–77/s while a D3D11 device or a present involving the NVIDIA adapter exists.
- It stays with `D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS`, with DirectComposition off, and with the device on the AMD iGPU (cross-adapter present).
- It is absent on WARP and in tray-only mode.
- The app cannot stop it, so the gate counts the app's own threads and reports driver threads separately (D25a, 2026-12-15).

**First content frame on NVIDIA: measured hardware exception (for user review, D25a).** Phase stamps (temporary, removed) on quiet launches:
- process start to `main`: 15–25 ms;
- the app's startup before GPUI: about 100–120 ms, now overlapped with device creation;
- `D3D11CreateDevice` on the RTX 5080: 240–250 ms, and about 200 ms for each further device;
- window creation: about 30 ms;
- first draw and present: about 20–40 ms.

On WARP the same path is 273 ms p95. The window is visible and black at 189 ms p95 on NVIDIA. The content frame waits for the NVIDIA driver's device creation, which the app cannot shorten on this adapter. The gate row stays FAIL; the exception is recorded, not applied to the gate.

