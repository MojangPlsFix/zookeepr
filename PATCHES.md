# Vendored crate patches

D25 ledger. Each patched crate is a full copy of the crates.io release under `vendor/<crate>-<version>/`. It is wired in with `[patch.crates-io]`, and its diff against the published source is in `vendor/<crate>-<version>.diff`.

Today only the M0.S3 spike (`spikes/s3-gpui/Cargo.toml`) uses these patches; the workspace does not. S3's Linux half passed with these fixes (user signed off 2026-12-14, D25a), so the app workspace takes the same `[patch.crates-io]` entries in M1. The copies live in `vendor/`, the location PLAN's tree reserves.

Measurements are in `docs/spikes/b-gpui.md` ("Fallback rerun").

Rules:
- Drop a patch as soon as an upstream release contains the fix. Then delete the copy, the diff and the entry here.
- Every vendored line that differs from upstream carries a `zookeepr patch` comment.

## blocking 1.7.0: idle pool threads never exit

| | |
|---|---|
| Upstream | `blocking` 1.7.0 (crates.io, checksum `a70e4329df6cb94385eed412ec92375c3cdd8a6e502493d1229b6414e4036dfa`) |
| Copy / diff | `vendor/blocking-1.7.0/` / `vendor/blocking-1.7.0.diff` (1 hunk in `src/lib.rs`, +7 / −5) |
| Upstream issue | https://github.com/smol-rs/blocking/issues/83 (closed) |
| Upstream fix | https://github.com/smol-rs/blocking/pull/84, merged; no release yet (crates.io latest is still 1.7.0) |
| Pulled in by | zbus (`accesskit_unix`, ashpd portal), smol and oo7 in `gpui_platform_linux` |

**Why.** 1.7.0 (smol-rs/blocking#75) changed the idle exit condition in `Executor::main_loop` from "timed out with an empty queue" to "over the thread limit **and** timed out with an empty queue". The default limit is 500, so a pool thread never retires. Each idle `blocking-N` thread then wakes every 500 ms forever from `cvar.wait_timeout(500 ms)`. The spike measured two such threads at 4.08 wakeups/s in every configuration, windowed and tray-only, against a gate of ≤ 1/s.

**Diff.** This is the `main_loop` hunk of upstream PR #84, verbatim apart from the comment. A thread stops when the queue is empty and it either timed out or the pool is over its limit:
- `if (Some(thread_count) > limit) && (timed_out && queue.is_empty())` becomes
- `if queue.is_empty() && (timed_out || over_limit)`.

The PR's tests are not vendored.

**Effect.** No `blocking-*` thread is left once the app idles. Idle unfocused wakeups (3 × 60 s) went from 4.08/s to 0.08–0.18/s on WSLg Wayland, X11 and llvmpipe, and that remainder is the sampler itself.

**Drop when.** `blocking` ≥ 1.7.1 (or whatever release contains #84) is on crates.io and the lock file resolves to it.

## gpui_platform_linux 0.3.0: X11 refresh timer runs while the window is idle

| | |
|---|---|
| Upstream | `gpui_platform_linux` 0.3.0 (crates.io, checksum `661f1ddbc3dd778f083f4bdffc931dfc13ad02c6d4c1b6b434c4b85dbcf12f51`), accepted by the user on 2026-12-14 (D25a); a dependency of the pinned `gpui_platform =0.3.0` |
| Copy / diff | `vendor/gpui_platform_linux-0.3.0/` / `vendor/gpui_platform_linux-0.3.0.diff` (`src/linux/x11/{client,window}.rs`, +75 / −2; 69 added lines are code, not comments) |
| Upstream | No released fix. The same design is in two Zed PRs: https://github.com/zed-industries/zed/pull/66449 (closed unmerged; no X11 measurement) and https://github.com/zed-industries/zed/pull/67766 (open as of 2026-12-14) |

**Why.** `X11ClientState::start_refresh_loop` re-arms a calloop timer at the display rate (60 Hz on WSLg) for every visible window. It calls GPUI's frame callback even when nothing is dirty, and GPUI returns early. The spike measured 60 main-thread wakeups/s for an idle, unfocused, unchanged window (163/s with Dozen, 64/s without), against a gate of ≤ 1/s. Wayland does not have this problem: it is demand-driven through `PlatformWindow::schedule_frame`. The X11 backend implemented neither `schedule_frame` nor `frame_waker`, so GPUI had no way to tell it that nothing needs drawing.

**Diff.** The patch makes the X11 refresh loop demand-driven, the way the Wayland backend already works:
- `window.rs`:
  - A per-window `FrameDemand` with `requested` and `parked` cells and a clone of the client's calloop `Ping`.
  - `PlatformWindow::schedule_frame` and `frame_waker` call `FrameDemand::request`. This sets `requested`, and if the timer is parked it clears `parked` and pings.
  - `request` borrows no client or window state, so GPUI can call it inside any update.
- `client.rs`:
  - The client owns the `Ping`. It is created next to the XCB connection, and its source is registered with the client's other sources, so it is removed with them.
  - The ping handler calls the existing `update_refresh_loop` for windows that have `requested` set. For a visible window that restarts the timer.
  - Each timer tick clears `requested` before GPUI's frame callback. If no `schedule_frame` or waker call came during the tick, the tick sets `parked` and stores `RefreshState::Hidden { refresh_rate }`. A visible window in that state is restarted by the next ping, or by a visibility change as before. The tick then returns `TimeoutAction::Drop`.
  - Expose events still redraw directly, and hiding or showing a window behaves as before.

Compared with Zed PR #67766, this patch parks after 1 tick without demand instead of 4. It also reuses `Hidden` instead of adding a `Parked` state, which keeps the diff smaller.

**Size.** Accepted by the user although it is over the ~50-line guideline: 69 code lines, most of them rustfmt line breaks and the struct and registration plumbing. The logic itself is about 25 lines. It touches two files and changes no public API.

**Effect.** WSLg X11 idle unfocused (3 × 60 s) went from 163.3/s (64.1/s without Dozen) to 0.10–0.15/s with the sampler included. Full redraw still runs at vsync: 60.0 fps mean, 58.3 p5. Tray mode and window reopen behave as before.

**Drop when.** A `gpui_platform_linux` release has a demand-driven X11 refresh loop (Zed #67766 or equivalent), and D25's exact pin moves to that release.
