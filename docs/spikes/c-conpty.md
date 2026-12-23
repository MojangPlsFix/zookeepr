# M0.S4: ConPTY (bundled and inbox) with pwsh 7

The spike code (`spikes/s4-conpty`, `spike-s4.yml`) has been removed; this report is the evidence. Paths and commands
below refer to commit c46c8be8, the last that has them: [spikes/s4-conpty](https://github.com/MojangPlsFix/zookeepr/tree/c46c8be8/spikes/s4-conpty),
[spike-s4.yml](https://github.com/MojangPlsFix/zookeepr/blob/c46c8be8/.github/workflows/spike-s4.yml). The product checks the pin's gate in
`crates/zookeepr/tests/{conpty_passthrough,int_pty_windows}.rs`.

Date: 2026-12-14. Scope: ROADMAP M0.S4 and the §M0 gate row **S4**, plus D20 (ConPTY version). The spike ran on GitHub
Actions Windows runners because the local Windows box has no MSVC Build Tools.

## Verdict

**S4: PASS with the D20 pin, `Microsoft.Windows.Console.ConPTY` 1.24.260710001, and no fallback.** No newer version was
needed. The two newer releases tested (1.24.261001001 and 1.25.261109001) also pass every item. Inbox ConPTY (kernel32
`CreatePseudoConsole`) carries the OSC sequences out but **fails the round trip** on both Windows builds tested, so the
"status degraded" fallback in D20 is correct.

Every bundled item passed in 18 of 18 runs per version: 2 runners × 3 repeats × the `pwsh` and `direct` scenarios for the
round trip, and 2 × 3 runs of the `pwsh` scenario for the OSC items.

| S4 gate item | Bundled 1.24.260710001 (pin) | Measured |
|---|---|---|
| OSC 7 reaches the reader | PASS | `7;file://<host>/D:/a/zookeepr/zookeepr`, ST kept, from the pwsh prompt, 2 per run (first prompt and the prompt after the command) |
| OSC 133 A / B / C / D reach the reader | PASS | A, B and C 2 per run; D 1 per run (`133;D;0`), BEL kept. C comes from the `PSConsoleHostReadLine` wrapper (PSReadLine 2.4.5) |
| OSC 7501 reaches the reader | PASS | `7501;state=working:app=zk-s4` (ST) and `7501;state=done:app=zk-s4:msg=ZG9uZQ==` (BEL) arrive byte-exact, each with its own terminator |
| OSC 9 reaches the reader | PASS | `9;zk-s4 notify` byte-exact. Also seen (informational): `9;4;1;42` (progress) and `9;9;C:\zk-s4` (cwd). OpenConsole consumes none of these |
| DA1: exactly one reply, back through ConPTY, ≤ 2 s | PASS | 1 reply, `CSI ? 62 ; 22 c` (the host's libghostty-vt answer), first byte ≤ 0.2 ms after the write in all 36 runs; OpenConsole forwards the query and does not answer it itself |
| DSR (`CSI 5 n`): exactly one reply, round trip, ≤ 2 s | PASS | 1 reply, `CSI 0 n`, ≤ 0.2 ms; the query was forwarded to the terminal |
| DSR CPR (`CSI 6 n`): exactly one reply, round trip, ≤ 2 s | PASS | 1 reply, the host's sentinel `CSI 17 ; 42 R`, ≤ 0.2 ms. So OpenConsole forwards CPR and does not answer from its own buffer |
| `OSC 7501;?`: exactly one reply, round trip, ≤ 2 s | PASS | 1 reply, byte-equal to libghostty-vt 1.1.0's 80-byte reply (ST), ≤ 0.2 ms. The BEL form `OSC 7501;? BEL` also passes, and its reply ends in BEL |
| Inbox ConPTY result recorded | Recorded: **FAIL** (round trip) | [Inbox ConPTY](#inbox-conpty): OSC items pass; conhost answers DA1/DSR/CPR itself; the `OSC 7501;?` reply is dropped |
| Fallback (newer version) | not needed | 1.24.261001001 and 1.25.261109001 rerun the same gate: PASS, 18/18 each |

Items needing a real desktop:

| Item | Verdict | Why |
|---|---|---|
| Same gate in a real interactive desktop session (Windows 11 client SKU, user's inbox conhost) | NOT-RUN (manual) | CI runners are Server 2022/2025 in a service session. M1.X1 reruns `zk-probe` through bundled ConPTY on the dev box |
| Defender / SmartScreen with the unsigned `OpenConsole.exe` launched from `%LOCALAPPDATA%` on a real desktop | NOT-RUN (manual) | runners have real-time scanning configured by GitHub. Belongs to the M5 install checklist |

## Pins

| What | Pin |
|---|---|
| ConPTY (D20, chosen) | `Microsoft.Windows.Console.ConPTY` **1.24.260710001**, from the GitHub release asset `v1.24.11911.0` (justfile `CONPTY_URL`). nupkg SHA-256 `9382ad7becb7e4d84e300578d8e4f4df28f43d979d9055d978c42913c47e0e9d`; `conpty.dll` 1.24.2607.10001 `39fba2713e2495117b1591ae8c32a3b904bea7aa66069cf7815e2844c76d75d8`; `x64\OpenConsole.exe` 1.24.2607.10001 `b7fd936c2668b87b9ecf7b3366dc6568afc1c6f981874cba3e955a1c35cf8160`. The justfile and `ci/fetch.ps1` are unchanged |
| Tested, not chosen | 1.24.261001001 from nuget.org: nupkg `4d6aaddc1d2385c9f5897df28f33879f699f8f2783315d5204cf3d8c3616ac5f`, dll `5afea6c9480e2c7dfd195376dd10996b0ae25cdc6f014e6247fd8aedc8c34852`, OpenConsole `6f8e68dec4e8e5e15a54ecc8afa127b0e62139edc004ffbb4892125ff01d5737` |
| Tested, not chosen | 1.25.261109001 from nuget.org: nupkg `3d77f535df848e44225c2a8912ac844fecb23f3057732b639f3034b587496f09`, dll `e971856f89748dc3b458125e9afdd79b5e9574a7c937676116d3cbbd3b71f492`, OpenConsole `b17e48b07ef153b420f0a6e178bacd31fb4c3390e21ae746586213fc0719a775` |
| Runner windows-2022 | Windows Server 2022 Datacenter 21H2 build 20348.5870; inbox `conhost.exe` 10.0.20348.1, `kernel32.dll` 10.0.20348.5866 |
| Runner windows-2025 | Windows Server 2025 Datacenter 24H2 build 26100.33828; inbox `conhost.exe` 10.0.26100.1, `kernel32.dll` 10.0.26100.33822 |
| Shell | pwsh 7.6.10 (`C:\Program Files\PowerShell\7\pwsh.exe`), PSReadLine 2.4.5 |
| Rust / crates | Rust 1.100.1 (`rust-toolchain.toml`), `windows-sys` =0.61.2 (the version in the workspace lock), no other dependencies |
| Actions | `actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1` (v7.0.1), `taiki-e/install-action@062d82859d20a0f57c83c675991076a8024f2d02` (v2.91.1, `just@1.59.0`), `actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9` (v7.0.2); same pins as `ci.yml` |

## CI runs

- Round 1, single run per variant: <https://github.com/MojangPlsFix/zookeepr/actions/runs/49234716411> (success).
- Round 2, three repeats per variant plus the BEL-form probe. This is the run the numbers come from:
  <https://github.com/MojangPlsFix/zookeepr/actions/runs/49235191695> (success). Artifacts `spike-s4-windows-2022` and
  `spike-s4-windows-2025` hold every `*.report.txt`, `*.probe.txt`, raw `*.transcript.bin`, `environment.txt` and
  `summary.txt`.

## Method

`spikes/s4-conpty/` is a standalone cargo project that depends only on `windows-sys`.

- **`s4-conpty`** is the host and plays the outer terminal. It creates the pseudo console at 120×30 with `dwFlags = 0`:
  - Bundled mode loads `<dir>\conpty.dll` by absolute path with `LoadLibraryExW(…, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR |
    LOAD_LIBRARY_SEARCH_SYSTEM32)`, after checking that `<dir>\x64\OpenConsole.exe` exists. Without that file conpty.dll
    silently falls back to the inbox conhost.
  - Inbox mode takes `CreatePseudoConsole` from kernel32.
  - It records which console host process the call started: the child of the host process, found with a Toolhelp
    snapshot. In every bundled run that was `third_party\conpty…\x64\OpenConsole.exe`; in every inbox run it was
    `C:\Windows\System32\conhost.exe`.
  - The child is started with `EXTENDED_STARTUPINFO_PRESENT | CREATE_SUSPENDED`, assigned to a kill-on-close job and
    then resumed. It gets `STARTF_USESTDHANDLES` with null handles, so it does not inherit the runner's redirected stdio.
  - A reader thread scans the output for CSI and OSC sequences, across chunk boundaries, and answers immediately:
    - DA1 with `CSI ? 62 ; 22 c`, libghostty-vt's answer;
    - `CSI 5 n` with `CSI 0 n`;
    - `CSI 6 n` with the sentinel `CSI 17 ; 42 R`;
    - `OSC 7501;?` with libghostty-vt 1.1.0's reply, ending in the query's terminator.

    Because DA1 and CPR use values a console host would never produce, each reply the probe receives can be traced to
    the terminal or to the console host.
- **Scenario `pwsh`**:
  1. The host starts `pwsh -NoLogo -NoProfile -NoExit -EncodedCommand <integration>`, using the D21 shape. The
     integration's `prompt` emits `OSC 133;D;<exit>` (after the first prompt), `OSC 7` (ST), `OSC 133;A`, the prompt
     text and `OSC 133;B`. A `PSConsoleHostReadLine` wrapper, installed once PSReadLine is loaded, emits `OSC 133;C`.
  2. After the first `133;B`, the host types one command line into the pseudo console's input. The line runs
     `zk-probe`, then emits `OSC 7501` (one ST-terminated report and one BEL-terminated), `OSC 9;<msg>`, `OSC 9;4` and
     `OSC 9;9`.
  3. The host waits for `133;D` and types `exit`.
- **Scenario `direct`**: `zk-probe` is the pseudo console's only client, with no shell in between.
- **`zk-probe`** is the raw-mode probe M1.X1 reuses (the M1.X7 testkit takes it over):
  - On Windows it sets the console input mode to exactly `ENABLE_VIRTUAL_TERMINAL_INPUT` (no echo, no line input, no
    processed input), adds VT processing to the output, flushes typeahead and restores both modes on exit. On Unix it
    uses `stty -icanon -echo min 0 time 1`.
  - It writes each query in turn: `CSI c`, `CSI 5 n`, `CSI 6 n`, `OSC 7501;? ST` and `OSC 7501;? BEL`.
  - After each query it reads under a 2 s deadline until the reply's protocol terminator: the final byte for CSI,
    BEL or ST for OSC. It then keeps reading for a 500 ms grace period to catch duplicates.
  - A query passes with exactly one well-formed reply within 2 s.
  - The `raw=` field records every byte read, so echo or stray input would show up. In every run it contained exactly
    the reply.
- The host reads the probe's result file and combines it with what it saw on the output side:
  - `forwarded_to_terminal`: how many matching queries left ConPTY after the probe started;
  - `source`: `terminal` when the query was forwarded and the reply is byte-equal to the host's answer, `console-host`
    when the query never reached the terminal.

  A round-trip item passes only with exactly 1 reply, a time ≤ 2 s and source `terminal`.

### Numbers (round 2, both runners, all three bundled versions)

| Measure | Value |
|---|---|
| Probe replies per query (bundled) | exactly 1 in 180 of 180 query runs (5 queries × 36 runs) |
| Time from query write to the reply being readable (bundled) | ≤ 0.2 ms in all 180. The reply is already in the input buffer when the probe's `WriteFile` returns |
| `CreatePseudoConsole` | 1.3–2.9 ms; 5–10 ms on the first call of a job (cold) |
| pwsh start to first `OSC 133;B` | 393–847 ms |
| `ClosePseudoConsole` after the child exits (bundled / inbox) | ≤ 0.4 ms / ≤ 2.3 ms; reader EOF ≤ 2.7 ms after exit, one outlier of 515 ms (pin, pwsh) |

### Observed OpenConsole behaviour (input for M1.T6)

- **Startup.** The first output of every bundled run is `CSI 1 t`, `CSI c` (DA1), `CSI ? 1004 h` and `CSI ? 9001 h`.
  The DA1 has to be answered: the host answers it before the child prints anything, which matches PLAN's "WRITE_PTY
  wired before the first read". At close it sends `CSI ? 1004 l` and `CSI ? 9001 l`.
- **Forwarding.** All three bundled versions forward DA1, DSR 5, CPR and `OSC 7501;?` to the terminal and pass the
  terminal's replies through to a client with VT input enabled, unchanged and exactly once.
- **Extra CPR in 1.25.** 1.25.261109001 additionally issues its own `CSI 6 n` once at the end of the pwsh command (in
  every 1.25 pwsh run, about 5 ms before the next prompt) and consumes the answer itself. Our sentinel answer did no
  visible harm. A real terminal (libghostty-vt) answers with the true cursor.
- **Terminators.** OSC terminators are preserved (ST stays ST, BEL stays BEL), and OSC payloads arrive byte-exact.

## Inbox ConPTY

The inbox result is the same on both runners, in all 6 runs per scenario.

| Item | windows-2022 (conhost 10.0.20348) | windows-2025 (conhost 10.0.26100) |
|---|---|---|
| OSC 7, 133 A/B/C/D, 7501 (ST and BEL), 9, 9;4, 9;9 reach the reader | PASS | PASS |
| DA1 | FAIL: conhost answers `CSI ? 1 ; 0 c` itself; the query is never forwarded | FAIL: conhost answers `CSI ? 61 ; 6 ; 7 ; 21 ; 22 ; 23 ; 24 ; 28 ; 32 ; 42 c` itself |
| DSR 5 | FAIL: answered by conhost (`CSI 0 n`), not forwarded | FAIL: same |
| CPR | FAIL: answered by conhost from its own buffer (`CSI 1 ; 1 R` direct, `CSI 4 ; 1 R` under pwsh) | FAIL: same |
| `OSC 7501;?` (ST and BEL) | FAIL: forwarded to the terminal and answered, but conhost drops the reply, so 0 replies reach the probe within 2 s | FAIL: same |

Inbox conhost also delays a BEL-terminated OSC from a client that is not a shell. In the `direct` scenario the
`OSC 7501;? BEL` reached the terminal only when the probe exited, about 1.5 s after it was written. Under inbox ConPTY,
agents could still report status (OSC 7501 reports pass), but Claude and pi's `OSC 7501;?` probe can never succeed.
That is the "status degraded" case.

## D20 decision

**Bundle `Microsoft.Windows.Console.ConPTY` 1.24.260710001** (Herdr's pin, already in the justfile and `ci/fetch.ps1`):
`conpty.dll` + `x64\OpenConsole.exe`, at the hashes in [Pins](#pins). It passes every S4 item on Server 2022 and
Server 2025, with pwsh 7 and with a bare client.

- 1.24.261001001 (servicing) and 1.25.261109001 also pass and are drop-in upgrade candidates. Neither is needed for M0,
  so the pin is unchanged.
- The inbox fallback keeps `conpty_inbox` / "status degraded": inbox ConPTY cannot complete any query round trip on the
  tested builds.
- Implementation notes for M1.T6:
  - load by absolute path and check `x64\OpenConsole.exe` first, because conpty.dll silently falls back to the inbox
    conhost without it;
  - use `STARTF_USESTDHANDLES` with null handles;
  - wire `WRITE_PTY` before the first read, because of the startup DA1.

## 1.24 against 1.25 (2026-12-23)

The pin moved to **1.25.261221001** (release asset of Windows Terminal `v1.25.3551.0`): nupkg
`96fed34fb8bc8b48eca8b092ca5a11ea39235938ad92827490a108877dcff237`, `conpty.dll` 1.25.2612.21001
`e8df1f6736d612ce87e98f297df525886cd2e084c63957fef9788c514e3b4eed`, `x64\OpenConsole.exe`
`2e5cc8d417a065b55815b5ad8e9ade134a7fe6f964025f4ca7a81f32fd67d952`. AC-PTY-01 and AC-PTY-02: **PASS**
(`conpty_passthrough`, `int_pty_windows`). The inbox result is unchanged.

Windows 11 Pro 10.0.26300, Ryzen 7 9800X3D, the same binaries with only `conpty\` exchanged. Other builds ran on the machine,
so compare the columns, not the absolute numbers. The first five rows come from a bare host that alternates the versions, the
others from `just perf`, 1.25 and then 1.24.

| Measure | 1.24.260710001 | 1.25.261221001 |
|---|---|---|
| Start to the first output of `cmd`, p50 / p95 (n = 60) | 27.8 / 33.6 ms | 27.5 / 36.0 ms |
| Key to echo in `cmd`, p50 / p95 (n = 330) | 0.08 / 0.29 ms | 0.08 / 0.43 ms |
| Console host, private memory: idle / after 12 MB of output | 2.40 / 2.54 MB | 2.38 / 2.50 MB |
| Console host, CPU time for 100 MB, median of 5 | 1.83 s | 1.61 s |
| pwsh, 3000 lines with an OSC 7501 each, median of 4 | 0.72 s | 0.91 s (one CPR per line) |
| `cat` 100 MB: core / bare host | 38 / 35 MB/s | 34 / 37 MB/s |
| Attach paint, full scrollback, p95 | 14.0 ms | 12.7 ms |
| Core memory, 0 / 1 / 4 terminals | 1.8 / 10.5 / 37.2 MB | 1.8 / 10.7 / 37.1 MB |
| Idle wakeups of the core and the bridge | 0 | 0 |
| Size of the two files | 1.18 MB | 1.21 MB |
| `test-int` pty, INT-16, core, job and holder targets | 177 of 177 | 177 of 177 |
| `just e2e --tier fast`; E2E-13 full | 49 of 49; 6 of 6 | 49 of 49; 6 of 6 |

**Closing while the program still starts.** In both versions a pseudoconsole closed within some 10 ms of the start can leave the
child running, and Windows then shows "cmd.exe - Application Error 0xc0000142" (its console is gone while its DLLs load) until
the child ends. One run closed alternately on both versions, so equally often, until its time ran out; it did not record the
number of attempts. Children left after 5 s, by the delay before the close:

| Delay | 1.24 | 1.25 |
|---|---|---|
| 0 ms | 18 | 16 |
| 4 ms | 11 | 4 |
| 8 ms | 3 | 1 |
| 12 ms | 2 | 1 |

So 1.25 is not worse, and perhaps better from 4 ms on; one run on a loaded machine does not prove it. The core ends the terminal's
job after its grace, which ends such a child too. A probe must set `SetErrorMode(3)` and wait for output before it closes.

## Reproduce

Push to `spike/s4`, or dispatch `.github/workflows/spike-s4.yml`. It runs `just fetch`, fetches the two newer nupkgs
(SHA-256 pinned in the workflow), builds `spikes/s4-conpty` in release mode and runs every variant × scenario three times
on `windows-2022` and `windows-2025`. It prints the gate lines and uploads `results/`. The job fails only when the D20 pin
fails the pwsh-scenario gate on windows-2022. Locally on Windows with MSVC:

```powershell
just fetch
cargo build --release --manifest-path spikes/s4-conpty/Cargo.toml
$b = 'spikes\s4-conpty\target\release'
& "$b\s4-conpty.exe" --label pin --conpty-dir third_party\conpty --probe "$b\zk-probe.exe" --out results `
    --scenario pwsh --shell (Get-Command pwsh).Source
& "$b\s4-conpty.exe" --label inbox --inbox --probe "$b\zk-probe.exe" --out results --scenario direct
```

`zk-probe` also runs on Linux; there it is the M1.X1 probe for the Unix PTY and WSL. `cargo test` in
`spikes/s4-conpty` covers the VT scanner: sequences split across chunks, OSC aborted by ESC, DCS skipped, and the
escape round trip.
