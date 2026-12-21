# M0.S5: WSL deploy, keepalive, detach (D7, D10, D45, D54)

The spike code (`spikes/s5-wsl`, with its raw `results/`) has been removed; this report is the evidence. Paths and commands
below refer to commit c46c8be8, the last that has them: [spikes/s5-wsl](https://github.com/MojangPlsFix/zookeepr/tree/c46c8be8/spikes/s5-wsl). The manual rows
([MANUAL](#manual)) no longer need it: the product is the repro (start `zookeepr-app.exe` the listed way instead of
`s5-gui.exe` or `run-gui.sh`).

Date: 2026-12-14. Ran locally on the dev box: Windows 11 26H2 (10.0.26300), WSL 3.0.5.0 (kernel 6.18.58.1, WSLg
1.0.79), VS 2026 Build Tools / MSVC 14.52, Windows Terminal 1.25.3131.0, VS Code 1.146.0. Everything that boots,
stops or reconfigures a distro ran in a **throwaway distro `zk-s5-test`** (`wsl --install Debian --name zk-s5-test`,
Debian 13, user `zk`, systemd switched on and off through `/etc/wsl.conf`), unregistered at the end. `FedoraLinux-45`
was only read.

Spike: `spikes/s5-wsl/` (standalone cargo project, `windows-sys` only on Windows). Built and staged by `build.sh`
into `C:\dev\zk-s5` (a private Windows clone, so the shared `C:\dev\zookeepr` was never touched):

| Piece | What it is |
|---|---|
| `deploy.sh` | The D54 deploy script, as the app would pass it to `wsl.exe -d <D> --exec /bin/sh -c …` |
| `s5` (Linux, musl) | `echo` (pump far end), `keepalive` (keeper's Linux half), `keeperd` (stand-in for the daemon-owned keeper launcher of M1.W4) |
| `s5-win.exe` | `deploy` (pipe + fault injection), `pump`, `probe`/`procs` (parent chain, job membership, windows), `closewin` (WM_CLOSE), `jobrun` (an outer launcher job) |
| `s5-gui.exe` | The test GUI (GUI subsystem, no args): records its launcher and outer job, creates the app's `KILL_ON_JOB_CLOSE \| BREAKAWAY_OK` job, starts both bridges in it, handshakes, checks job membership, holds, exits |
| `run-*.sh`, `wait-stop.sh`, `ps.sh` | WSL-side drivers for each row |

Binaries under test: musl `zookeepr` sha256 `af6482d3…` and a debug `zookeepr.exe` from a snapshot of the working
tree (`6946fb01`, includes M1.D5's uncommitted Windows launcher fixes: `WSAENETDOWN` = missing socket dir, and
"immediate job" breakaway acceptance). Raw logs and GUI reports: `spikes/s5-wsl/results/`.

## Verdict

**S5: PASS, with pins.** Every gate row passes with the prototype keeper launched through the distro init's interop
server (`/run/WSL/1_interop`); the PLAN's inherited-`WSL_INTEROP` recipe **fails** the Windows chain and is replaced
(pin P1). Two sub-items stay MANUAL (VM stop timing, a real double-click in the user's own Explorer/VS Code session).

| S5 gate item (ROADMAP §M0) | Verdict | Measured |
|---|---|---|
| Deploy into a fresh, empty home creates the versioned dir and `bin/`, verifies length + SHA-256, publishes, links | PASS | New user (no `~/.local`): `check` → `missing` (99 ms), `deploy` → `deployed` (96 ms); tree `core/0.1.0-af6482d3/zookeepr` 755, `bin/zookeepr` → it; the linked binary runs |
| Correct length with a wrong SHA-256 publishes nothing (AC-WSL-03) | PASS | Full 5 212 000 bytes, wrong hash: exit 1, `short or corrupt: 5212000 of 5212000 bytes`, only the empty dirs remain; the next run with the right hash deploys (rerun in a re-created `zk-s5-test`) |
| Truncated mid-pipe publishes nothing, cleans its temp file, next run succeeds | PASS | stdin closed after 2 MiB of 5.2 MB: exit 1, `short or corrupt: 2097152 of 5212000 bytes`, no binary, no `.z.*` temp, no link; `wsl.exe` killed after 2 MiB: exit 1, nothing published, no temp; the next run deploys in both cases |
| An existing corrupt binary is replaced | PASS | One flipped byte (same size, still executable) and a truncated binary: `check` → `corrupt`, redeployed, verified |
| A missing `bin/zookeepr` link is reconciled although the binary exists | PASS | Link deleted: `check` → `ok` and the link is back; a link to `/bin/true` is repointed too. Second start: `check` → `ok`, no redeploy |
| `XDG_RUNTIME_DIR` under `/mnt/wslg` rejected, `$XDG_STATE_HOME` fallback used | PASS | systemd off: `XDG_RUNTIME_DIR=/mnt/wslg/runtime-dir` (mode 0777) → socket `~/.local/state/zookeepr/run/core.sock`, run dir 0700. systemd on with `XDG_RUNTIME_DIR` forced to `/mnt/wslg/runtime-dir`: same fallback (see P5). Normal systemd case: `/run/user/1000/zookeepr/core.sock`, 0700 |
| `core connect` pump: 1 GiB, 0 corrupt bytes, ≥ 50 MB/s; p95 small-message RTT ≤ 5 ms | PASS | Windows process → `wsl.exe -d … --exec env ZOOKEEPR_SOCKET=… zookeepr core connect` (the real M1.W3 bridge) → Unix socket → echo. 3 runs: 1 GiB checked byte for byte, 0 corrupt, **778 / 786 / 826 MB/s** each way; 10 000 × 64 B one in flight: p50 0.23 ms, **p95 0.29 ms**, p99 0.36 ms, max 0.5–1.3 ms; first echo 48–67 ms after spawning `wsl.exe` |
| Headless: CLI-started daemon launches its keeper via interop, every WSL window closed, same PTY and process alive after ≥ 3 min | PASS (prototype keeper) | Daemon + `sleep` terminal started by the CLI in a standalone `conhost` window, `s5 keeperd --interop init` beside it, window closed with WM_CLOSE: after 202 s the distro still runs, **same daemon pid and PTY child pid**, with systemd and without. Control without keeper: distro stops within 15 s of closing the window and the daemon is gone (both modes) |
| With interop off the result is `persistence:"degraded"` | PASS (prototype) | `[interop] enabled=false`: `WSL_INTEROP` unset → keeperd reports `degraded` at once; through `1_interop` the launch hangs (`UtilAcceptVsock … accept4 failed 110`) and the 30 s connect deadline reports `degraded`. The production daemon still says `durable` unconditionally (M1.W4) |
| Windows chain: GUI job → bridge → detached daemon, membership check, closing the GUI leaves daemon, keeper and PTY alive — from Explorer, Windows Terminal, VS Code | PASS | Table below. Native daemon in **no job** after breakaway in all three; keeper `wsl.exe` outside the app job; after the GUI exits both bridges are gone (job closed), native daemon + OpenConsole + PING terminal alive, keeper alive, after 60–90 s more the distro still runs with the same WSL daemon and PTY pids |
| Outer job that denies breakaway: detect it, show "terminals won't survive closing <launcher>"; Explorer still passes | PASS (detection proven; warning not yet built) | No `ERROR_ACCESS_DENIED`: the daemon breaks out of the app job and **lands in the outer job** (`IsProcessInJob(daemon, NULL)` = yes), so closing the launcher kills it and its PTYs. That bit is the detection signal (P4). WSL survives the same launcher close (keeper under `wslhost.exe`, daemon in the VM) |
| VM stops ≤ idle timeout + 15 s after the keeper exits | PASS for the distro instance; VM stop MANUAL | Daemon stop + keeper EOF → `zk-s5-test` left the running list after **15.3–15.9 s** in 10 runs (`instanceIdleTimeout` default 15 s). One earlier sample, 45.5 s, followed an echo server's session end rather than a keeper exit (cause not diagnosed). The VM itself never stops here: `FedoraLinux-45` and `docker-desktop` share it |
| Linux: production `systemd-run --user` transient service starts the daemon in the right instance | PASS | `ZOOKEEPR_TEST_CALLER_ONLY=1` set in the caller is absent from the daemon's `/proc/<pid>/environ` (systemd and `setsid`). Unit `zookeepr-core-<instance8>-0.1.0-4a50406c.service`, `KillMode=control-group`, `OOMPolicy=continue`, `CollectMode=inactive-or-failed`, ExecStart from the instance's versioned copy; daemon env = the allowlist (`HOME LANG SHELL USER WSL_DISTRO_NAME WSL_INTEROP XDG_RUNTIME_DIR ZOOKEEPR_{ENV,HOME,SOCKET,STATE_DIR}`) plus systemd's own (`PATH LOGNAME INVOCATION_ID JOURNAL_STREAM MANAGERPID MEMORY_PRESSURE_* SYSTEMD_EXEC_PID`); `core stop` ends the unit and its terminal child |
| Two isolated `ZOOKEEPR_HOME`s side by side, distinct units and sockets, sentinel real home untouched | PASS | `/tmp/s5A/home` and `/tmp/s5B/home` (same basename): units `…-1ff21a4b-…` and `…-f6572060-…`, sockets under each home; stopping A leaves B running; fingerprint of the real home (with `~/.claude/.credentials.json`, `~/.agents/skills`, `~/.config`, `~/.local/state`) unchanged |
| `setsid` without systemd also passes | PASS | Same run with systemd off: daemon sid = pid, cgroup `/non-systemd`, env exactly the allowlist, two instances side by side, sentinel unchanged; the daemon survives the end of the CLI's `wsl.exe` session (its parent becomes the session's `Relay` process) |

## Acceptance map

`docs/acceptance/terminal-wsl.md` links its checklists to the anchors below. AC-WSL-11 was rewritten after S5 to the
accept-and-degrade behaviour (P4); the verdict column records the run against the old wording.

| AC | Verdict | Where |
|---|---|---|
| AC-WSL-01 fresh home | PASS | gate table |
| AC-WSL-02 truncated transfer | PASS | gate table |
| AC-WSL-03 wrong hash | PASS | gate table |
| AC-WSL-04 corrupt binary | PASS | gate table |
| AC-WSL-05 link reconciled | PASS | gate table |
| AC-WSL-06 `/mnt/wslg` | PASS | gate table |
| AC-WSL-07 pump | PASS (778–826 MB/s, p95 0.29 ms) | gate table |
| AC-WSL-08 headless keeper | PASS (prototype keeper; `wsl --shutdown` replaced by a fresh throwaway distro) | [S5 headless keeper](#s5-headless-keeper) |
| AC-WSL-09 interop off | PASS for the prototype keeper launcher; the real daemon's `welcome` still says `durable` (P6) | [S5 interop off](#s5-interop-off) |
| AC-WSL-10 chain + launcher matrix | PASS (Explorer, WT, VS Code automated; real double-click MANUAL) | [S5 launcher matrix](#s5-launcher-matrix) |
| AC-WSL-11 outer job denies breakaway | **FAIL as written**: its premise (the start fails with `breakaway_denied`) does not hold on Windows 26300; the daemon starts in the outer job. Detection works. AC-WSL-11 is now rewritten to the approved accept-and-degrade behaviour (P4); its product test belongs to M1.D5 | [S5 launcher matrix](#s5-launcher-matrix) |
| AC-WSL-12 VM stop | Instance stop PASS (15.3–15.9 s); VM stop MANUAL | [S5 VM stop timing](#s5-vm-stop-timing) |
| AC-WSL-13 `systemd-run` instance | PASS (and `setsid`) | gate table |
| AC-WSL-14 verdict | this report; no fallback used, no degraded sign-off needed | — |

## S5 launcher matrix

Prototype keeper with `--interop init` unless noted; systemd on unless noted. "Outer job" is what the GUI found with
`QueryInformationJobObject(NULL, …)` before creating its own job.

| Launch (automation) | GUI's parent chain | Outer job | Native daemon after breakaway | Keeper `wsl.exe` | After the GUI exits (+ idle wait) |
|---|---|---|---|---|---|
| Explorer (`explorer.exe C:\dev\zk-s5\win\s5-gui.exe`) | `explorer.exe ← svchost.exe` | `0x800` BREAKAWAY_OK | no job | under `wslhost.exe ← wslservice.exe`, not in app job, no window | all alive; distro up after 90 s, same pids |
| Explorer, systemd **off** | same | `0x800` | no job | same | all alive after 60 s |
| Windows Terminal (`wt.exe -w new cmd /c …`; the tab closes as soon as `cmd` exits) | `cmd.exe ← WindowsTerminal.exe` | none | no job | same | all alive after 60 s |
| VS Code (isolated `--user-data-dir`, `folderOpen` task in the integrated terminal; VS Code closed with WM_CLOSE while the GUI ran) | `pwsh.exe ← Code.exe (pty host) ← Code.exe` | none | no job | same | GUI survived closing VS Code; all alive after 60 s |
| `jobrun --breakaway` (outer `KILL_ON_JOB_CLOSE \| BREAKAWAY_OK`, closed mid-run) | `s5-win.exe` | `0x2800` | no job | same | launcher job closed → GUI killed; daemon, PTY, keeper alive |
| `jobrun` (outer `KILL_ON_JOB_CLOSE`, breakaway denied, closed mid-run) | `s5-win.exe` | `0x2000` | **in the outer job** (not the app's) | same | native daemon + PTY killed with the launcher; WSL daemon, PTY and keeper alive |
| Explorer, keeper with `--interop inherit` (PLAN's recipe) | `explorer.exe` | `0x800` | no job | **child of the bridge `wsl.exe`, in the app job** | keeper killed with the app; relaunch fails (`interop socket /run/WSL/195_interop is gone`); distro stopped, WSL daemon and PTY gone: **FAIL** |

Every bridge `wsl.exe` also starts a `wslhost.exe` and two `conhost.exe` in the app job; all die with it, which is
intended. VS Code 1.146 and Windows Terminal 1.25 put their terminals in no job at all; Explorer's job allows
breakaway. So the denying-job case comes from other hosts (CI runners, some IDEs/agents); this box's own WSL interop
runs Windows processes in a `0x800` job.

## S5 headless keeper

Standalone WSL window (`conhost.exe wsl.exe -d zk-s5-test --exec bash <script>`), no GUI, window closed with WM_CLOSE.

| Mode | systemd | Keeper | After WM_CLOSE on the window | After 200 s | Distro stop after daemon + keeper exit |
|---|---|---|---|---|---|
| none (control) | off | — | distro stopped within 15 s, daemon gone | — | — |
| none (control) | on | — | distro stopped within 15 s, daemon gone | — | — |
| init | off | `wsl.exe ← wslhost.exe ← wslservice.exe` | keeper alive | same daemon + PTY | 15.6 s |
| init | on | same; killed by PID → relaunched in 1.1 s | keeper alive | same daemon + PTY | 15.5 s |
| inherit | on | `wsl.exe ← (window's) wsl.exe` | keeper alive (separate console) | same daemon + PTY | 15.5 s |
| inherit, keeper killed after the window closed | on | relaunch: `interop socket … is gone` ×N | — | distro stopped, daemon gone | — |

The keeper connects back 101–211 ms after launch and shows no window. Observation, not relied on: when a session's
`wsl.exe` exits normally while a `setsid` daemon still hangs under that session's `Relay` process, WSL's per-session
`wslhost.exe` kept the instance running for > 5 min without any keeper; closing the window instead (CTRL_CLOSE) does
not.

## S5 interop off

`/etc/wsl.conf` `[interop] enabled=false`, distro restarted: `WSL_INTEROP` is unset, yet `/run/WSL/1_interop` exists
and the `WSLInterop` binfmt entry still reads `enabled` (it is VM-wide). `s5 keeperd --interop inherit` reports
`persistence=degraded (WSL_INTEROP is unset)` immediately and on every retry; `--interop init` launches `wsl.exe`,
which never runs (`UtilAcceptVsock:281: accept4 failed 110`), and reports `degraded (keeper did not connect within
30 s)`. The production daemon in the same distro answered `terminal new` and `core status` with
`"persistence":"durable"` (P6).

## S5 VM stop timing

Instance stop after the daemon and its keeper exit, measured by polling `wsl.exe -l --running -q` every 0.5 s from
the moment the stopping `wsl.exe` call returned: 15.6, 15.5, 15.5, 15.5, 15.7, 15.9, 15.5, 15.6, 15.6, 15.3 s
(`instanceIdleTimeout` 15 s). The VM (`vmIdleTimeout` 60 s) cannot stop on this box while `FedoraLinux-45` and
`docker-desktop` run: MANUAL item 1.

## Deploy costs

| Step | Time |
|---|---|
| `wsl.exe -d … --exec true` (running distro) | 100 ms |
| `check` (`test -x`, `wc -c`, `sha256sum` 5.2 MB, link reconcile) | 91–120 ms per `wsl.exe` call, of which `sha256sum` 4.3–4.7 ms and `zookeepr --version` 0.8–1.3 ms |
| `deploy` of 5.2 MB over the pipe (verify + publish + link) | 94–103 ms |

## Pins and decisions this implies

The user approved P1–P4 on 2026-12-14; they are in D7, D10 and D54, and P1–P7 are in PLAN §Detaching per OS and §WSL
deploy, connect, keepalive, with the matching AC rows (AC-WSL-01/02/04/09/11/26/37/39, AC-CORE-27/31). P4 as approved:
degraded only when the daemon's own job has `KILL_ON_JOB_CLOSE`. P3 in the product sweeps only `.z.*` temps older than
10 minutes, so concurrent deploys (AC-WSL-28) stay safe; the prototype sweeps all of them.

- **P1 (D7, PLAN §WSL step 4): the keeper is launched through the distro init's interop server**, i.e.
  `WSL_INTEROP=/run/WSL/1_interop setsid -f <wsl.exe> -d "$WSL_DISTRO_NAME" --exec <bin> core keepalive`, never with
  the daemon's inherited `WSL_INTEROP`. Interop requests are executed by whichever Windows process serves the socket:
  a session socket is served by that session's `wsl.exe`, so a keeper launched by a bridge-started daemon becomes a
  child of the bridge, inherits the app's kill job and dies with the app; and the socket disappears with the session,
  so no relaunch is possible. `1_interop` (a link to init's socket, `2_interop` under systemd) is served by
  `wslhost.exe` under `wslservice.exe`, outside every user job, for the lifetime of the instance.
- **P2 (D7): interop availability.** `WSL_INTEROP` unset in the daemon's env ⇒ `degraded` at once (the
  `WSLInterop` binfmt entry stays registered and `enabled` even with `[interop] enabled=false`, so it is no signal);
  otherwise `degraded` until the keeper connects, with a connect deadline (30 s in the prototype) and relaunch backoff.
- **P3 (D54, M1.W2): deploy is two `wsl.exe` calls, `check` then `deploy` only when needed**, and `check` verifies
  length + SHA-256 of the existing binary on every app start (≈ 5 ms inside a ≈ 100 ms `wsl.exe` round trip) instead
  of the PLAN's `test -x` + `readlink` probe plus a `core --version` corruption test: it catches a same-size bit flip
  that still executes. The script traps `HUP INT TERM PIPE` (a killed `wsl.exe` left no temp file) and sweeps stale
  `.z.*` temps before writing (SIGKILL cannot be trapped; safe under the app's single-instance lock).
- **P4 (D10, M1.D5/W4): an outer job that denies breakaway does not make the spawn fail.** With nested jobs,
  `CREATE_BREAKAWAY_FROM_JOB` leaves only the jobs that allow it; the daemon lands in the first one that does not.
  The PLAN's `ERROR_ACCESS_DENIED → breakaway_denied` path does not occur. Signal: `IsProcessInJob(daemon, NULL)`
  after breakaway (or, in the app, its own job's limits lacking `BREAKAWAY_OK`/`SILENT_BREAKAWAY_OK`). Approved
  handling (user, 2026-12-14; D10): accept the daemon; when its own job has `KILL_ON_JOB_CLOSE`, report
  `persistence:"degraded"` with "terminals won't survive closing <launcher>" (refusing would break every autostart under
  such hosts, including the `windows_job` CI test). WSL environments are unaffected (P1).
- **P5 (M1.D5): systemd detection** should test `/run/user/$UID/systemd/private`, as the PLAN says; the launcher
  keys it on `$XDG_RUNTIME_DIR/systemd/private`, so a systemd distro whose `XDG_RUNTIME_DIR` points into `/mnt/wslg`
  (older WSLg setups) silently falls back to `setsid` (measured: cgroup `/non-systemd`).
- **P6 (M1.W4):** the daemon reports `persistence:"durable"` unconditionally today (welcome, status, `terminal new`).
- **P7:** the keeper's `wsl.exe` must be found without assuming `/mnt/c` (automount root may differ; e.g.
  `wslpath -u 'C:\Windows\System32\wsl.exe'` or the automount root from M1.W6's probe).

## What M1 can build on

- **M1.W2 (deploy):** `spikes/s5-wsl/deploy.sh` is the tested script (check/deploy modes, traps, sweep, link
  reconcile); `s5-win deploy` shows the app-side IO (`CREATE_NO_WINDOW`, args after `sh -c … sh`, bytes on stdin, kill
  and truncation faults); `run-deploy.sh`'s ten cases are the W2 test list (empty home, truncated pipe, killed pipe,
  corrupt and truncated binary, missing and wrong link, no redeploy on second start, isolated `.zookeepr-home/<hash8>`
  root). GC was not part of S5.
- **M1.W4 (keeper):** the launch recipe of P1, the degraded rules of P2, relaunch after the keeper dies (1.1 s with
  backoff 0/1/2/5/10/30 s), keeper exit on daemon EOF and the measured ≈ 15.5 s instance stop afterwards; the outer-job
  warning of P4; P6 and P7.
- **M1.X3 (isolation sentinel):** two homes with the same basename map to different units (`instance8`) and sockets,
  and a fingerprint of a sentinel real home (`find -printf '%p %y %m %s %T@'` hashed) stays unchanged under systemd
  and under `setsid`; `run-linux.sh` is a working starting point.
- **M1.W3 (already done):** the bridge needs no change: ≈ 800 MB/s and 0.29 ms p95 through `wsl.exe`.

## MANUAL

1. **VM stop timing** (needs every distro stopped, which would end the user's session; do it at the end of a work
   session; never `wsl --shutdown`, which skips the idle path being measured): close all WSL windows and apps using
   WSL, run `spikes/s5-wsl/run-gui.sh explorer init` against a throwaway distro, wait for "distro stopped", then poll
   `Get-Process vmmemWSL -ErrorAction SilentlyContinue` every second until it disappears; expect ≈ 60 s
   (`vmIdleTimeout`) after the last distro stopped. Docker Desktop keeps the VM alive; quit it first.
2. **Real desktop launches** (the automation above starts Explorer through `explorer.exe <exe>`, whose parent was a
   `svchost`-started Explorer, and VS Code with an isolated profile): (a) double-click `C:\dev\zk-s5\win\s5-gui.exe` in
   an Explorer window; (b) in your own VS Code window, run `C:\dev\zk-s5\win\s5-gui.exe` in the integrated terminal,
   then close VS Code; (c) the same from a Windows Terminal tab, then close the whole WT window. Before each, write
   `s5-gui.cfg` as `run-gui.sh` does; after each, check `C:\dev\zk-s5\reports\gui-<pid>.txt` for "native: daemon … in
   any job: no" and that `zookeepr.exe core status` (with that `ZOOKEEPR_HOME`) still answers.

## Reproduce

```sh
spikes/s5-wsl/build.sh                                   # stage C:\dev\zk-s5
wsl.exe --install Debian --name zk-s5-test --location 'C:\Users\<you>\AppData\Local\zk-s5-test' --no-launch
# as root in zk-s5-test: useradd -m -u 1000 zk; /etc/wsl.conf: [boot] systemd=true|false, [user] default=zk
spikes/s5-wsl/run-deploy.sh
wsl.exe -d zk-s5-test --exec bash /mnt/c/dev/zk-s5/spike/run-linux.sh
C:\dev\zk-s5\win\s5-win.exe pump --distro zk-s5-test --bin <deployed zookeepr> --sock /tmp/s5echo.sock   # after `s5 echo`
RELAUNCH=1 spikes/s5-wsl/run-headless.sh init 200        # also: none, inherit
spikes/s5-wsl/run-gui.sh explorer|wt|vscode|jobrun-ok|jobrun-deny init|inherit [--close-launcher]
wsl.exe --unregister zk-s5-test
```
