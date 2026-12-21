# M0.S6: AF_UNIX on Windows through `uds_windows` (D45)

The spike code (`spikes/s6-uds`, `spike-s6.yml`) has been removed; this report is the evidence. Paths below refer to
commit c46c8be8, the last that has them: [spikes/s6-uds](https://github.com/MojangPlsFix/zookeepr/tree/c46c8be8/spikes/s6-uds),
[spike-s6.yml](https://github.com/MojangPlsFix/zookeepr/blob/c46c8be8/.github/workflows/spike-s6.yml). The product checks echo and non-ASCII paths in
`crates/zookeepr/tests/uds_windows.rs`, the DACLs in `core_windows.rs`; the second-user denial in
`ci/second-user-socket.ps1`, run by `e2e-nightly.yml`.

Date: 2026-12-14. Ran only on a GitHub `windows-2022` runner (image `20261207.389.1`, Windows Server 2022 Datacenter 10.0.20348, runner user `runneradmin`, which is the built-in Administrator, RID 500, elevated). No local Windows run: this box has no MSVC.
Spike: `spikes/s6-uds/` (standalone cargo project, `uds_windows =1.2.1`) driven by `spikes/s6-uds/run-gate.ps1`; workflow `.github/workflows/spike-s6.yml` (push to `spike/s6`, `workflow_dispatch`). Raw logs and `verdicts.md` are in the run's `s6-results` artifact.

## Verdict

**S6: PASS. `uds_windows` meets every gate item that can run in CI. The named-pipe fallback is not needed and was not run.** D45 stands unchanged (see [D45 decision](#d45-decision)). Three sub-items are NOT-RUN (manual): see the last section.

| S6 gate item (ROADMAP §M0) | Verdict | Measured |
|---|---|---|
| Concurrent reader and writer threads on one socket round-trip 1 GiB without corruption | PASS | 1 GiB through a client writer thread, server reader thread, channel, server writer thread, client reader (4 threads, two `try_clone`d sockets), a position-derived stream compared byte for byte: 7 runs, all `sent = server_in = server_out = received`, no mismatch. Throughput table below |
| Socket path < 108 UTF-8 bytes incl. terminator; longest `%LOCALAPPDATA%` documented; non-ASCII user-like component | PASS | 107 bytes bind/connect/round-trip, 108 bytes are rejected (`path must be shorter than SUN_LEN`, by `uds_windows`). **Max `%LOCALAPPDATA%` = 84 bytes** (83 with the PLAN's 106-byte margin). Non-ASCII components (2-, 3-, 4-byte characters mixed) bind, connect and are listed by `read_dir` under their exact name |
| `%LOCALAPPDATA%\zookeepr\run` and the socket are user-only (`icacls`) | PASS | `icacls` on the dir: exactly one ACE, `runneradmin:(OI)(CI)(F)`, not inherited. On the socket: exactly one ACE, `runneradmin:(F)`. SDDL read back through the API agrees (below) |
| A second local user's connect is denied | PASS | User `zkspike2` (created with `net user`, plain Users group, started with `Start-Process -Credential`, token SID `…-1003` ≠ owner `…-500`): connect to the user-only dir, to a socket whose own DACL is owner-only inside an otherwise open dir, and to the real `%LOCALAPPDATA%\zookeepr\run\core.sock` all fail with `WSAEACCES` (os error 10013, `ErrorKind::PermissionDenied`). Control: the same user connects (banner read) to an identical socket in a dir open to Users, so the denial is the ACL and not the harness |
| Works with Defender on | PASS | Defender was **not** on as found: runner image has real-time, behaviour and IOAV protection off and excludes `C:\` and `D:\`. Forced on (`Set-MpPreference`, exclusions removed): RTP, IOAV, behaviour monitor on; an EICAR probe file was blocked (scanning provably live); the gate re-ran with no change in result. Detections: only the EICAR probe |

Everything above is PASS from run [49239191976](https://github.com/MojangPlsFix/zookeepr/actions/runs/49239191976) (final). Earlier runs: [49234191292](https://github.com/MojangPlsFix/zookeepr/actions/runs/49234191292) (first gate run; the ACL checker compared SID strings and failed on SDDL's `LA` alias, fixed), [49234583175](https://github.com/MojangPlsFix/zookeepr/actions/runs/49234583175) (all PASS), [49234977777](https://github.com/MojangPlsFix/zookeepr/actions/runs/49234977777) (the gate step hung for 28 min while probing a stale socket with no per-process timeout; cancelled, cause not diagnosed because the in-progress job log is not retrievable; the final run added 30 s timeouts and the same probe returned immediately with `ConnectionRefused`). The step now also has `timeout-minutes: 15`.

## Throughput (final run, same runner, loopback AF_UNIX, 4 threads)

"Payload" is bytes echoed per second in each direction; both-ways is twice that. `jitter` draws every write and read size at random from 1..chunk.

| Run | Defender | Result | Elapsed | Payload each way / both ways |
|---|---|---|---|---|
| 1 GiB, 64 KiB chunks | as found (off) | PASS | 0.719 s | 1424 / 2849 MiB/s |
| 1 GiB, jitter ≤ 256 KiB | as found | PASS | 0.683 s | 1500 / 3000 MiB/s |
| 1 GiB, 1 MiB chunks | as found | PASS | 0.648 s | 1580 / 3160 MiB/s |
| 256 MiB, 4 KiB chunks | as found | PASS | 0.319 s | 801 / 1603 MiB/s |
| 256 MiB, jitter ≤ 1 KiB | as found | PASS | 1.494 s | 171 / 343 MiB/s |
| 1 GiB, 64 KiB chunks | on, no exclusions | PASS | 0.696 s | 1471 / 2942 MiB/s |
| 1 GiB, jitter ≤ 256 KiB | on, no exclusions | PASS | 0.651 s | 1573 / 3146 MiB/s |

Two earlier runs on other runner VMs gave 0.65–1.4 s for the 1 GiB runs (about 730–1580 MiB/s each way), so treat the numbers as "≥ 700 MiB/s on a shared runner". The core's real traffic is PTY output, orders of magnitude below this. Defender real-time scanning showed no consistent difference (on: 1471 and 1573 MiB/s; as found: 1424 and 1500 MiB/s; an earlier run had 1000 and 732 on versus 1170 and 1236 off, which is runner noise of the same size).

## Path length (D45, PLAN §IPC)

- `uds_windows 1.2.1` copies the path into `sockaddr_un.sun_path[108]` and rejects `bytes.len() >= 108`: at most **107 UTF-8 bytes plus the NUL**. Windows takes `sun_path` as UTF-8 (a path with `é`, `日`, `😀` binds, and `read_dir` returns the name unchanged).
- Fixed suffix `\zookeepr\run\core.sock` is 23 bytes, so **`%LOCALAPPDATA%` ≤ 84 bytes** (83 with the PLAN's "≤ 106 bytes + NUL" rule, which stays as the conservative limit; the measured boundary is one byte higher).
- For the standard layout `C:\Users\<name>\AppData\Local`, the username can be at most **61 bytes** (60 under the PLAN rule): 61 ASCII characters, 20 CJK characters (3 bytes each, plus one ASCII), or 15 emoji. `日` × 20 + `a` (61 bytes) passed, `日` × 21 (63 bytes) was rejected.
- Cases run (all `as-expected`): `C:\Users\<non-ASCII pad>\AppData\Local\zookeepr\run\core.sock` at 100, 105, 106, 107 (bind OK) and 108, 109, 110 bytes (rejected); the same under `%LOCALAPPDATA%\zk-s6-sim\<non-ASCII pad>\zookeepr\run\core.sock` at 105–107 (OK) and 108–109 (rejected); `C:\Users\zk-s6-Zoë-日本語-😀\…` (71 bytes, OK).
- A longer `%LOCALAPPDATA%` (redirected profiles, long or CJK usernames) must fail at resolution with a clear message, as PLAN says.

## ACL (D45, PLAN §IPC)

Implemented in the spike with `windows-sys`: `CreateDirectoryW` with a `SECURITY_ATTRIBUTES` descriptor so the dir is born with its DACL (no window with inherited ACEs), `O:<user SID>D:P(A;OICI;FA;;;<user SID>)`: protected, one Allow ACE, the user's own SID, no SYSTEM, no Administrators, no Users. The socket file created by `bind` inherits it.

```
dir   C:\Users\runneradmin\AppData\Local\zookeepr\run          O:LAD:P(A;OICI;FA;;;LA)
sock  C:\Users\runneradmin\AppData\Local\zookeepr\run\core.sock O:BAD:(A;ID;FA;;;LA)
icacls dir:  runnervm7itno\runneradmin:(OI)(CI)(F)
icacls sock: runnervm7itno\runneradmin:(F)
```
`LA` is SDDL's alias for this runner's RID-500 account (`S-1-5-21-…-500`).

Facts the M1 implementation must use:
1. **Compare SIDs, never SDDL strings.** SDDL prints well-known accounts as aliases (`LA`, `BA`, …); the spike's `verify_owner_only` resolves both sides with `ConvertStringSidToSid` + `EqualSid`.
2. The socket file's owner is `BUILTIN\Administrators` (`O:BA`) when the creating process is elevated, the dir owner is whatever we set (`O:<user>`). Administrators can always change the DACL; the gate is "other non-admin users", which is what Windows can offer.
3. An explicit protected DACL on the socket file itself works too (`SetNamedSecurityInfoW` on the reparse file, `O:BAD:PAI(A;;FA;;;LA)`); with the dir left open, the second user was still denied. So "the socket file's own ACL is checked too" is enforceable: `GetNamedSecurityInfoW` works on the socket and `icacls` reads it (no `/L` needed).
4. A process started with `-Credential` inherits `USERNAME`; identify the caller by token SID.

## Error shapes the M1.D5 launcher maps (info)

| Situation | Windows result |
|---|---|
| socket file missing | `WSAECONNREFUSED` 10061, `ErrorKind::ConnectionRefused` (not `NotFound`) |
| stale socket file (server killed) | same, 10061 |
| bind over an existing socket file | `WSAEADDRINUSE` 10048 (`AddrInUse`): the launcher must delete a stale file after a failed connect and lock check |
| ACL denies the caller | `WSAEACCES` 10013 (`PermissionDenied`) |

So the D43 mapping on Windows is: `ConnectionRefused` → "not running" (spawn path, unmanaged callers only), `PermissionDenied` → `sandbox_denied`. There is no `ENOENT` to key on.

## D45 decision

Keep D45: Windows uses AF_UNIX via `uds_windows =1.2.1` at `%LOCALAPPDATA%\zookeepr\run\core.sock`; the named-pipe-with-overlapped-I/O fallback is **not triggered** (NOT-RUN, nothing failed). No user sign-off is needed (the gate passed on the primary). Two refinements to record in D45/PLAN: (a) the measured limit is 107 bytes (PLAN's 106 is a safe margin, keep it); (b) ACL creation is "DACL at `CreateDirectoryW` time, only the user's SID, compare by SID".

## Pins

| What | Pin |
|---|---|
| `uds_windows` | `=1.2.1` (Cargo.toml), with `memoffset 0.9.1`, `tempfile 3.27.0` (as locked in `spikes/s6-uds/Cargo.lock`) |
| `windows-sys` | `0.61.2` (`>=0.60,<0.62` is what `uds_windows` allows) |
| Rust | `1.100.1` (`rustc 1.100.1 (20ddd0171 2026-11-25)`), `x86_64-pc-windows-msvc`, static CRT (`.cargo/config.toml`) |
| Runner | `windows-2022`, image `20261207.389.1`, Windows Server 2022 Datacenter 10.0.20348 |
| Defender | `AMProductVersion 4.18.26100.4`, `AMEngineVersion 1.1.26100.4`, signatures `1.463.656.0` (2026-12-07) |
| Actions | `actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1` (v7.0.1), `Swatinem/rust-cache@d1527c8f67ef9af357290475d4af4b0fab8f12e0` (v2.9.3), `actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9` (v7.0.2), local `setup-rust` |

## NOT-RUN (manual)

| Item | Why | Where |
|---|---|---|
| Defender on a real desktop (Defender with the default exclusions-free policy, SmartScreen, a third-party AV/EDR) | CI proves Defender real-time protection with no exclusions on Server 2022; a desktop SKU with cloud protection and behaviour monitoring in a user session was not available | manual: run `s6-uds echo` and `run-gate.ps1` on the local Windows machine once it has a toolchain, or the built `s6-uds.exe` from the run artifact build |
| Second user in a real interactive session (fast user switching), and a non-elevated token of the same user | CI used a created local user started through `Start-Process -Credential`; a standard (non-admin) interactive second user and UAC's filtered token of the *same* SID (should be allowed: same SID) were not exercised | manual, same checklist |
| Named-pipe fallback with overlapped I/O | not triggered; nothing in this gate failed | only if D45 is reopened |
