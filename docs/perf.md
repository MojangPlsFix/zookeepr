# Performance results

PLAN §Performance budgets is the only budget matrix; this file records measurements against it. The M0 spikes keep
their own numbers (`docs/spikes/a-ghostty.md`, `b-gpui.md`); M1.X2 adds the production rows below, and M5.X5
re-checks every row on the PLAN profiles.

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

### Linux rows not run

| Row | Budget | Why |
|---|---|---|
| UI frame rate during `cat` (AC-BUD-12) | ≥ 30 fps | the app has no frame-rate trace yet |
| First frame after launch, cold (AC-BUD-04) | p95 < 1 s | needs `echo 3 > /proc/sys/vm/drop_caches` (root) between launches |
| App private memory, 1 visible terminal, 10k lines (AC-BUD-06) | ≤ 120 MB | needs a visible tab driven inside the app; the M1 app cannot be driven from outside |
| App private memory, 4 terminals: 1 visible + LRU 2 + 1 detached (AC-BUD-07) | < 150 MB | same as AC-BUD-06 |
| App idle timers (AC-BUD-01) | 0 | a code property checked by the UI `perf` area and the daemon idle-timer suite, not by this run |

### Windows native and WSL

All rows below are **blocked**: there are no MSVC Build Tools on the dev box, so no native Windows build or
`just perf-win` run exists. The same is true of the S3 Windows rows.

| Row | Budget | Result |
|---|---|---|
| `cat` 100 MB, Windows native, inbox vs bundled ConPTY (AC-BUD-12) | record | blocked (no MSVC) |
| `cat` 100 MB, WSL environment over `wsl.exe` (AC-BUD-12) | record | blocked (no MSVC) |
| Attach paint, 10k lines over `wsl.exe` (AC-BUD-11) | p95 < 150 ms | blocked (no MSVC) |
| Idle wakeups, Windows app, daemon, bridge, keeper (ETW CSwitch, AC-BUD-02) | ≤ 1/s app, ≤ 0.1/s others | blocked (no MSVC) |
| In-distro `core connect` and `core keepalive` RSS and wakeups (AC-BUD-09, AC-WSL) | ≤ 5 MB, ≤ 0.1/s | blocked (no MSVC; needs the Windows app's WSL environment) |
| First frame, Windows native and WARP (AC-BUD-04) | p95 < 300 ms warm | blocked (no MSVC) |
| App private memory, Windows (`PrivateUsage`, AC-BUD-05/06/07) | ≤ 40 / 120 / < 150 MB | blocked (no MSVC) |
| Product total, native + 1 WSL env (AC-BUD-10) | ≤ 280 MB | blocked (no MSVC) |
