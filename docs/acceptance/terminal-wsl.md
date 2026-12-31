# Acceptance criteria: terminal core, PTY, VT, WSL, shell

Status: planning, 2026-12-14. Scope is the PTY layer (rustix on Linux/WSL, ConPTY on Windows), the libghostty-vt binding as the daemon uses it, WSL environments (discovery, deploy, `core connect` bridge, keeper, boot rule, paths), and the shells that terminals start (integration scripts, default shells, terminal env). It also restates the M0 spike gates S1, S2, S4, S5 and S6 as acceptance criteria. The UI's display of these states (badges, banners, "starting WSL…", `⚠ not durable`) is specified in `docs/ui/`, not here.

Authority: `docs/DECISIONS.md` wins over everything here. Contract names (wire methods, frames, CLI fields, config keys) come from `docs/PLAN.md`. Deferred items (saved screens on disk, holder processes, scrollback search, a generic `exec` RPC) have no criteria.

## Conventions

- **IDs.** `AC-PTY-nn`, `AC-VT-nn`, `AC-WSL-nn`, `AC-SHELL-nn`. S6 (`uds_windows`) is filed under WSL because it is the Windows-host half of the environment transport that the bridge relies on; no other area in this file fits it.
- **Test rule** (ROADMAP conventions, D52). Every automated test runs under a fresh temp `ZOOKEEPR_HOME` (isolated mode), with `HOME`/`USERPROFILE` pointing at a temp dir when a shell or deploy script reads the home. No test touches a real instance socket, a real harness home or real credentials. No fixed sleep exceeds 100 ms: timer-driven behaviour (kill escalation, idle exit, backoff, coalescing, welcome timeout) uses the injected clock, and "within N s" means waiting on an event with a deadline of N s, not sleeping N s. The rule applies to test synchronization. Child workloads that must stay alive use `zk-test-block` (never `sleep N`), so no test waits on wall-clock durations.
- **Status class** (ROADMAP/ACCEPTANCE). Each criterion's result is `pass`, `fail`, `human-pending` (manual and manual-WSL checks: recorded human evidence is required before the release gate) or `advisory` (golden not yet approved). Criteria stay binary. Manual rows here (`wsl (manual)`, `manual`) report `human-pending` until evidence is recorded.
- **Wire vs CLI.** Criteria for M1 use the wire methods (`terminal.new`, `terminal.read`, `terminal.close`, `terminal.kill`, `core.status`) through the test client in the testkit (`crates/zookeepr-testkit/src/wire.rs`, `TestApp`), because the `terminal` CLI verbs land in M3.C2. Result and error fields are the same as the CLI's `Terminal` record and error codes in PLAN §Command table; a wire error is `{"id":…,"err":{"code":…}}`, the CLI form is `{"ok":false,"error":{"code":…}}` with exit 1.
- **Shared test fixtures** (created by the task named in [Test files](#test-files)):
  - `zk-probe`: the raw-mode probe program (canonical mode and echo off; writes a query; reads to the protocol terminator under a deadline; prints each reply as hex; exits non-zero on 0 or ≥ 2 replies). First written in M0.S4 as a prototype and kept as the testkit bin `crates/zookeepr-testkit/src/bin/zk-probe.rs` (moved there by M1.X7), reused by M1.X1.
  - `zk-test-block`: a blocking helper program for child workloads. It blocks on a pipe read (EOF releases it) or until it receives a signal (SIGTERM/SIGHUP), then exits 0. It ignores SIGHUP only when started with `--ignore-hup`. It replaces `sleep N` in every automated child workload. Lives in the testkit as `crates/zookeepr-testkit/src/bin/zk-test-block.rs` (M1.X7; M1.T5 uses it).
  - Spawn recorder (`ZOOKEEPR_TEST_SPAWN_LOG=<file>`): an injected process-spawn seam in the app and daemon that records argv, cwd, env and creation flags of every non-PTY child.
  - Fake interop launcher (`ZOOKEEPR_TEST_INTEROP_LAUNCHER`): a test hook that replaces the daemon's Windows-side keeper launch with a local `zookeepr core keepalive` process (or a launcher that fails), so keeper logic runs on plain Linux.
  - Registry reader (`ZOOKEEPR_TEST_REGISTRY_FILE=<file>`): an injected file that stands in for the `HKCU\…\Lxss` registry for WSL discovery.
  - `/proc` read counter (`ZOOKEEPR_TEST_PROC_ROOT=<dir>`): points the daemon's `/proc` reads at a counting directory (AC-PTY-14, the "read counter hook").
  - All of these exist only behind `test-hooks` and are listed in `ci/test-hook-names.txt` (conventions in `core.md`). The testkit-only knobs (`ZOOKEEPR_TEST_WSL_DISTRO`, `ZOOKEEPR_TEST_ALLOW_WSL_SHUTDOWN`, …) never reach the daemon. Windows-only journeys use `ZOOKEEPR_TEST_CONPTY` and `ZOOKEEPR_TEST_JOB`.
- **Verify methods.** `unit`, `integration`, `e2e`, `windows` (windows-2025 runner), `wsl` (Windows host with WSL2; each says *automatable* (CI's WSL1 `e2e-wsl`, or the local WSL2 run `just win-e2e-wsl2` for what needs WSL2; DECISIONS 2026-12-17) or *manual*), `perf`, `security`, `manual`. The real WSL idle timeouts (`instanceIdleTimeout` 15 s, `vmIdleTimeout` 60 s) cannot be injected, so criteria that depend on them are manual.

---

## PTY

### M0 spike S4: bundled ConPTY

#### AC-PTY-01 · Bundled ConPTY passes OSC 7, 133, 7501 and 9 to the reader
- **Statement:** A test program creates a pseudoconsole through the bundled `conpty\conpty.dll` with `OpenConsole.exe` at `conpty\x64\` and runs pwsh 7 with a script that prints `ESC]7;file://host/C:/x ESC\`, `ESC]133;A ESC\`, `ESC]133;B ESC\`, `ESC]133;C ESC\`, `ESC]133;D;0 ESC\`, one OSC 7501 report (fixture bytes from AC-VT-03) and `ESC]9;hello ESC\`. The bytes read from the pseudoconsole output pipe contain each of the 7 sequences exactly once, byte-identical to what was written, within 5 s of spawn.
- **Verify:** windows
- **Test:** `crates/zookeepr/tests/conpty_passthrough.rs::bundled_passes_osc_7_133_7501_9`
- **Source:** D20; ROADMAP S4 gate; PLAN Risks #2, #4
- **Milestone:** M0

#### AC-PTY-02 · Bundled ConPTY round-trips DA1, DSR and the 7501 probe
- **Statement:** Through the bundled ConPTY, with a libghostty-vt instance answering on the input side, `zk-probe` sends DA1 (`ESC[c`), DSR (`ESC[6n`) and `ESC]7501;? ESC\` in turn. Each query gets exactly one reply back through ConPTY within 2 s: DA1 = `ESC[?62;22c`, DSR = `ESC[<row>;<col>R` matching the cursor, and the 7501 probe reply equal to the AC-VT-03 fixture. `zk-probe` exits 0 for all three.
- **Verify:** windows
- **Test:** `crates/zookeepr/tests/int_pty_windows.rs::probe_detached_exactly_one_reply_each`, `::probe_attached_still_exactly_one_reply_each`
- **Source:** D20; ROADMAP S4 gate; RA-F23
- **Milestone:** M0

#### AC-PTY-03 · S4 verdict, pin and inbox record
- **Statement:** `docs/spikes/c-conpty.md` gives PASS or FAIL for AC-PTY-01 and AC-PTY-02 for every bundled `Microsoft.Windows.Console.ConPTY` version tried (starting at 1.24.260710001), and records the inbox ConPTY's result for the same checks. The chosen version is ≥ 1.24.260710001, is written into D20, and its nupkg SHA-256 is pinned in `just fetch`. `just fetch` with that hash altered by one hex digit exits non-zero and leaves no ConPTY files in `third_party/`. If no version passes, the report says "status degraded" for Windows terminals and records the user's sign-off.
- **Verify:** manual (review of the report and D20), plus integration for the hash check
- **Test:** `ci/fetch-selftest.sh`; `ci/fetch-selftest.ps1` (partly: see ci/test-pointer-allow.txt)
- **Source:** D20; ROADMAP S4 gate and fail action; M0 exit criteria
- **Milestone:** M0

### Unix PTY (rustix)

#### AC-PTY-04 · Output and exit code
- **Statement:** `terminal.new` with argv `["sh","-c","printf hi; exit 3"]` yields a terminal whose `terminal.read` text contains `hi`, whose record becomes `running:false, exit_code:3`, and an attached stream receives `CLOSE {"reason":"exited","code":3}`. All within 1 s of spawn.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/pty_unix.rs::printf_hi_exit_3`
- **Source:** D20; PLAN §PTY layer, §Testing strategy; ROADMAP M1.T5
- **Milestone:** M1

#### AC-PTY-05 · Session leader with a controlling terminal and IUTF8
- **Statement:** In a terminal running `sh -c 'ps -o sid= -p $$; tty; stty -a'`, the printed session id equals the shell's pid, `tty` prints `/dev/pts/<n>` (not "not a tty"), and `stty -a` lists `iutf8` (not `-iutf8`).
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/pty_unix.rs::child_is_session_leader_with_ctty_and_iutf8`
- **Source:** D20; PLAN §PTY layer
- **Milestone:** M1

#### AC-PTY-06 · No descriptor leaks into children
- **Statement:** With 2 other terminals open, a terminal running `sh -c 'ls -l /proc/$$/fd'` lists only fds 0, 1 and 2 (all pointing at its own `/dev/pts/<n>`). No listed fd points at `/dev/ptmx`, a socket, `core.lock`, `core.log`, `spawn.lock` or another terminal's pts.
- **Verify:** security
- **Test:** `crates/zookeepr/tests/pty_unix.rs::child_inherits_only_stdio`
- **Source:** D20 (`O_CLOEXEC` master and slave); PLAN §PTY layer, §Security
- **Milestone:** M1

#### AC-PTY-07 · Resize reaches the child
- **Statement:** A terminal spawned at 80×24 runs `sh -c 'trap "echo WINCH" WINCH; while :; do sleep 0.05; done'`. After a resize to 120 columns × 50 rows, the output contains `WINCH` exactly once, and a following `stty size` in a new terminal resized the same way prints `50 120`.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/pty_unix.rs::resize_sets_winsize_and_signals_once`
- **Source:** D20 (`TIOCSWINSZ`); ROADMAP M1.T5
- **Milestone:** M1

#### AC-PTY-08 · An idle terminal costs no wakeups and stays connected
- **Statement:** A terminal running `cat` (waiting on input) produces no output. Over a 100 ms window after its last output, the per-terminal reader, writer and waiter wakeup counters (test hook) do not change. Input `x\n` sent after the window is echoed back (`x` appears in `terminal.read`), and the terminal is still `running:true`: `EAGAIN` was never treated as a disconnect.
- **Verify:** integration (secondary: perf, the daemon idle-wakeup row of PLAN §Performance budgets, ≤ 0.1/s over 3 × 60 s)
- **Test:** `crates/zookeepr/tests/pty_unix.rs::idle_terminal_zero_wakeups_then_echoes`
- **Source:** D15, D20; PLAN §Threading model; RA-F10
- **Milestone:** M1

#### AC-PTY-09 · A blocked writer is cancellable
- **Statement:** A terminal runs `zk-test-block` (never reads stdin). `terminal.send` of 64 KiB chunks is repeated until the 8 MiB input queue is full and a send returns `input_overflow`. Then `terminal.close {force:true}` returns ok within 1 s, the terminal's writer thread has exited (daemon thread count back to its pre-spawn value), and the `zk-test-block` process is gone.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/pty_unix.rs::blocked_writer_cancelled_on_close`
- **Source:** D20; PLAN §Threading model; RA-F10
- **Milestone:** M1

#### AC-PTY-10 · Exit is reaped even when a descendant holds the slave
- **Statement:** `terminal.new` with `["sh","-c","zk-test-block & exit 0"]` reports `running:false, exit_code:0` within 1 s of spawn, although the background `zk-test-block` still holds the slave. The background `zk-test-block` receives SIGHUP and is gone within 1 s after the exit event.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/pty_unix.rs::background_descendant_does_not_delay_exit`
- **Source:** D20; PLAN §PTY layer; RA-F10; ROADMAP M1.T5
- **Milestone:** M1

#### AC-PTY-11 · Final output is drained before the exit event
- **Statement:** `["sh","-c","head -c 262144 /dev/zero | tr '\\0' x; exit 0"]`: by the time the exit event arrives, the daemon VT has parsed all 262,144 `x` bytes (the test hook byte counter for the terminal reads 262,144). With `["sh","-c","(while :; do echo y; done) & exit 0"]`, the exit event still arrives within 1 s of the direct child's exit (the drain is bounded at 200 ms).
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/pty_unix.rs::final_output_drained_and_bounded`
- **Source:** D20; PLAN §PTY layer
- **Milestone:** M1

#### AC-PTY-12 · Kill escalates from SIGHUP to SIGKILL after 500 ms
- **Statement:** For a terminal running `zk-test-block --ignore-hup`, `terminal.close {force:true}` sends SIGHUP to the process group first. With the injected clock advanced 499 ms the process is still alive; advanced to 500 ms it receives SIGKILL and is gone within 100 ms. A terminal whose program exits on SIGHUP never receives SIGKILL.
- **Verify:** integration (injected clock)
- **Test:** `crates/zookeepr/tests/pty_unix.rs::kill_hup_then_kill_after_500ms`
- **Source:** D20; PLAN §PTY layer
- **Milestone:** M1

#### AC-PTY-13 · Cleanup guarantee differs with and without systemd
- **Statement:** (a) Daemon launched as a `systemd-run --user` service: after `core stop`, a descendant started as `setsid zk-test-block --ignore-hup` inside a terminal is gone within 2 s (control-group cleanup). (b) Daemon launched with `setsid` (no systemd): after `core stop`, an ordinary `zk-test-block` in a terminal is gone within 1 s. The HUP-ignoring, re-sessioned descendant may survive, and `docs/security.md` states this weaker guarantee.
- **Verify:** integration (needs a user systemd instance for (a); secondary: wsl, automatable, for a systemd distro)
- **Test:** `crates/zookeepr-testkit/tests/wsl/e2e_20.rs::e2e_20_systemd_wslg_wsl2_full` (partly: see ci/test-pointer-allow.txt)
- **Source:** D10, D20; PLAN §Processes, §Detaching per OS; RA-F11
- **Milestone:** M1

#### AC-PTY-14 · Foreground process and cwd only on demand
- **Statement:** In a bash terminal running `cd /tmp && zk-test-block`, the foreground query (used by `tab.close` confirmation and `terminal list`) returns comm `zk-test-block` and cwd `/tmp`. `terminal list` also names the jobs in the background of a shell (`jobs`), whatever is in front: on Linux each process group of its session, beside its own and the one in front, of which one process has the terminal on fd 0, 1 or 2 (or streams this user may not read), or all have files and `/dev/null` there; on Windows what the shell started beside the newest, which is the one in front, and what is left in its job of a program that ended. What a prompt keeps running for itself on pipes (gitstatus, `oh-my-posh serve`) is neither a job nor in front. With no query made, the daemon performs 0 reads under `/proc/<pid>/` for that terminal over a 100 ms idle window (read counter, `ZOOKEEPR_TEST_PROC_ROOT`).
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/pty_unix.rs::foreground_and_cwd_on_demand_only`, `crates/zookeepr/src/pty/linux_jobs_tests.rs::jobs_are_the_other_groups_that_no_program_talks_to`, `crates/zookeepr/src/pty/win_plan_tests.rs::what_a_shell_runs_beside_the_program_in_front_is_behind_it`, `crates/zookeepr/tests/shell_jobs.rs::a_list_names_the_jobs_of_a_shell_and_no_helper_of_its_prompt`, `crates/zookeepr-app/tests/tray_lifecycle.rs::a_background_job_is_asked_about`
- **Source:** D20; PLAN §PTY layer ("never polled")
- **Milestone:** M1

#### AC-PTY-15 · Concurrent spawns get distinct terminals
- **Statement:** 16 `terminal.new` requests sent concurrently on 4 client connections, each running `sh -c 'echo "$ZOOKEEPR_TERMINAL_ID"; tty; exec zk-test-block'`, all succeed with 16 distinct `t_…` ids. The 16 `tty` outputs are distinct, and each terminal's echoed id equals its own id.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/pty_unix.rs::sixteen_concurrent_spawns_distinct`
- **Source:** D20, D22; shared contract (concurrent spawns)
- **Milestone:** M1

#### AC-PTY-16 · Non-ASCII and space cwd
- **Statement:** `terminal.new {cwd:"<tmp>/zk-ü 空 白"}` with `["sh","-c","pwd"]` prints the path byte-for-byte, and the record's `cwd` equals it. On Windows, the same with `C:\…\zk-ü 空 白` and pwsh `(Get-Location).Path` prints the identical string.
- **Verify:** integration (secondary: windows)
- **Test:** `crates/zookeepr/tests/pty_unix.rs::non_ascii_cwd` (partly: see ci/test-pointer-allow.txt)
- **Source:** D20; shared contract (non-ASCII paths)
- **Milestone:** M1

#### AC-PTY-17 · Spawn failures are errors, not running records
- **Statement:** `terminal.new` with argv `["/nonexistent/zk-nope"]`, and separately with `cwd:"/nonexistent"`, returns `err.code == "spawn_failed"`. `terminal.list` then has no record for it in state `running`. The CLI form (M3.C2) exits 1 with `{"ok":false,"error":{"code":"spawn_failed",…}}`.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/pty_unix.rs::missing_program_or_cwd_is_spawn_failed`
- **Source:** D20; PLAN §Command table (`terminal new` errors)
- **Milestone:** M1

#### AC-PTY-18 · Exit keeps the final screen and code
- **Statement:** After `["sh","-c","echo done-marker; exit 7"]` exits, `terminal.read` still returns text containing `done-marker`, and the record stays listed with `running:false, exit_code:7` until `terminal.close`.
- **Verify:** integration
- **Test:** `crates/zookeepr-testkit/tests/int_pty_probe.rs::spawn_resize_kill_and_exit_codes`; `crates/zookeepr/src/term/registry_tests.rs::records_lead_the_lifecycle_events`
- **Source:** D8; ROADMAP M1.T7
- **Milestone:** M1

#### AC-PTY-19 · A reader panic ends only its terminal
- **Statement:** With terminals A and B open, a test hook panics A's reader thread. A's record becomes `running:false`. B still echoes `ping\n` within 1 s, and `core.status` returns `running:true` with the same pid as before.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/pty_unix.rs::reader_panic_isolated`
- **Source:** D15; PLAN §Threading model (`panic = "unwind"`)
- **Milestone:** M1

### Windows ConPTY

#### AC-PTY-20 · Bundled ConPTY is loaded by full path from the versioned dir
- **Statement:** A daemon running from `<ZOOKEEPR_HOME>\core\<ver>-<hash8>\` spawns `cmd /c echo hi`. The loaded `conpty.dll` module path (`GetModuleFileNameW`) is `<versioned>\conpty\conpty.dll`, and the pseudoconsole host process image is `<versioned>\conpty\x64\OpenConsole.exe`. A decoy `conpty.dll` placed in the daemon's cwd and in a directory on `PATH` is not loaded. `core.status` `warnings` does not contain `conpty_inbox`.
- **Verify:** windows (secondary: security, DLL planting)
- **Test:** `crates/zookeepr-testkit/tests/journeys/e2e_13.rs::e2e_13_conpty_jobs`; `crates/zookeepr/tests/conpty_passthrough.rs::conpty_is_loaded_by_full_path_past_decoys_in_the_cwd_and_on_path`
- **Source:** D20; PLAN §PTY layer
- **Milestone:** M1

#### AC-PTY-21 · Inbox fallback is reported as degraded
- **Statement:** With `conpty\` removed from the versioned dir, `terminal.new` with `cmd /c echo hi` still succeeds through kernel32's ConPTY, and both `welcome.warnings` and `core.status` `warnings` contain `"conpty_inbox"`.
- **Verify:** windows
- **Test:** `crates/zookeepr/tests/core_windows.rs::the_conpty_hook_forces_the_inbox_conpty`; `crates/zookeepr-testkit/tests/journeys/e2e_13.rs::e2e_13_inbox_and_app_kill_full` (partly: see ci/test-pointer-allow.txt)
- **Source:** D20; PLAN §PTY layer
- **Milestone:** M1

#### AC-PTY-22 · Versioned copy carries the runtime DLLs
- **Statement:** After a client autostarts the daemon from an install dir, the versioned dir contains `zookeepr.exe`, `conpty\conpty.dll`, `conpty\x64\OpenConsole.exe`, and `ghostty-vt.dll` when S2 chose DLL mode, each SHA-256-identical to the install dir's copy. The daemon started from it passes AC-PTY-20.
- **Verify:** windows
- **Test:** `crates/zookeepr-testkit/tests/journeys/e2e_13.rs::e2e_13_conpty_jobs` (partly: see ci/test-pointer-allow.txt)
- **Source:** D11, D16, D20; PLAN §Upgrades and versioned copies
- **Milestone:** M1

#### AC-PTY-23 · Closing a terminal kills its whole process tree, and only that tree
- **Statement:** Terminal A runs `cmd /c "start /b ping -t 127.0.0.1 & ping -t 127.0.0.1"`; terminal B runs `ping -t 127.0.0.1`. `terminal.close {force:true}` on A leaves no process from A's tree (cmd and both pings, checked by a process snapshot of the pids recorded at spawn) within 2 s. B's ping is still running.
- **Verify:** windows
- **Test:** `crates/zookeepr/tests/cli_terminal.rs::close_kills_tree_busy_without_force`; `crates/zookeepr/tests/daemon_job_windows.rs::what_a_packaged_shell_started_ends_with_its_tab_and_with_a_killed_daemon` (partly: see ci/test-pointer-allow.txt)
- **Source:** D10, D20; PLAN §Detaching per OS (per-terminal kill-on-close job)
- **Milestone:** M1

#### AC-PTY-24 · Daemon death leaves no orphans
- **Statement:** With 3 terminals each running a `ping -t` grandchild, `TerminateProcess` on the daemon makes every recorded terminal pid and grandchild pid exit within 2 s.
- **Verify:** windows
- **Test:** `crates/zookeepr/tests/daemon_job_windows.rs::a_killed_daemon_leaves_no_console_host_or_program_behind` (partly: see ci/test-pointer-allow.txt)
- **Source:** D10, D20; PLAN §Processes
- **Milestone:** M1

#### AC-PTY-25 · Ctrl+C reaches the foreground program
- **Statement:** In a pwsh terminal running `ping -t 127.0.0.1`, sending byte `0x03` stops ping within 2 s. A new OSC 133 A (prompt) is observed and the pwsh process is still alive. This also holds for a terminal spawned by a daemon that was itself launched detached (no new process group was created).
- **Verify:** windows
- **Test:** `crates/zookeepr/tests/pty_windows.rs::ctrl_c_is_the_byte_0x03` (partly: see ci/test-pointer-allow.txt)
- **Source:** D20; PLAN §Detaching per OS, §PTY layer
- **Milestone:** M1

#### AC-PTY-26 · `.cmd` programs run through `cmd.exe /d /s /c` without injection
- **Statement:** `args.cmd` (`@echo off` + `echo [%1] [%2] [%3]`) on `PATH` is started via `terminal.new` with argv `["args","a b","x\" & echo INJECTED & \"","%PATH%"]`. PATHEXT resolution finds `args.cmd`, the recorded child command line starts with `cmd.exe /d /s /c`, and the output contains no line that is exactly `INJECTED`.
- **Verify:** security (windows)
- **Test:** `crates/zookeepr/tests/pty_windows.rs::a_cmd_file_on_path_gets_hostile_arguments_literally`; `crates/zookeepr/tests/pty_windows.rs::terminal_new_finds_a_cmd_shim_by_bare_name` (partly: see ci/test-pointer-allow.txt)
- **Source:** D20; PLAN §PTY layer
- **Milestone:** M1

#### AC-PTY-27 · Child env is rebuilt per spawn
- **Statement:** The environment-block provider (injected in the unit test; real `CreateEnvironmentBlock` on the runner) returns a block containing `ZOOKEEPR_TEST_REG_SENTINEL=1` that was added after the daemon started. The next `terminal.new` with pwsh prints `1` for `$env:ZOOKEEPR_TEST_REG_SENTINEL` without a daemon restart. A terminal spawned before the change does not see it.
- **Verify:** unit (secondary: windows, runner only, because it writes `HKCU\Environment`)
- **Test:** `crates/zookeepr/src/pty/win_plan_tests.rs::the_registry_refresh_keeps_the_daemons_profile` (partly: see ci/test-pointer-allow.txt)
- **Source:** D20; PLAN §Detaching per OS
- **Milestone:** M1

#### AC-PTY-28 · Creation flags
- **Statement:** The ConPTY spawn plan (pure function) produces `CreatePseudoConsole` `dwFlags == 0`. Child flags include `EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | CREATE_SUSPENDED` and exclude `CREATE_NEW_PROCESS_GROUP`. Job assignment precedes `ResumeThread` in the recorded call order. Every non-PTY helper (`git.exe`, `wsl.exe`) is created with `CREATE_NO_WINDOW` and never with `DETACHED_PROCESS`.
- **Verify:** unit
- **Test:** `crates/zookeepr/tests/git_windows.rs::no_console_window_and_longpaths` (partly: see ci/test-pointer-allow.txt)
- **Source:** D10, D20; PLAN §PTY layer, §Detaching per OS; RA-F3
- **Milestone:** M1

#### AC-PTY-29 · First output arrives promptly, and close does not deadlock while draining
- **Statement:** Through the bundled ConPTY, `cmd /c echo hi` delivers `hi` to the VT within 2 s of spawn and reports `exit_code:0` (OpenConsole's start-up DA1 is answered because `WRITE_PTY` is wired before the first read). For a terminal printing `for /l %i in (1,1,200000) do @echo %i`, `terminal.close {force:true}` returns within 2 s and the reader thread exits.
- **Verify:** windows
- **Test:** `crates/zookeepr/tests/pty_windows.rs::cmd_echo_runs_on_the_bundled_conpty` (partly: see ci/test-pointer-allow.txt)
- **Source:** D20; PLAN §PTY layer; ROADMAP M1.T6 test
- **Milestone:** M1

#### AC-PTY-30 · ConPTY resize
- **Statement:** A pwsh terminal spawned at 80×24 and resized to 120×50 prints `120x50` for `"$($Host.UI.RawUI.WindowSize.Width)x$($Host.UI.RawUI.WindowSize.Height)"`.
- **Verify:** windows
- **Test:** `crates/zookeepr/tests/pty_windows.rs::conpty_rows_are_the_visible_rows`
- **Source:** D20
- **Milestone:** M1

#### AC-PTY-35 · A larger ConPTY terminal keeps its screen where the console host has it
- **Statement:** `cmd.exe` in an 80×24 terminal prints `F1` to `F60`. After a resize to 80×40, `echo zk-after` stands on the prompt right below `F60`, its output below that, and `F1` to `F60` are all still there in order. The same holds after 80×28 then 80×45, after 120×40, after 80×16 then 80×40, and in pwsh. A Unix terminal at the same size change brings its scrollback down and keeps the cursor on the last row.
- **Verify:** windows (secondary: integration, unit)
- **Test:** `crates/zookeepr/tests/pty_windows/grown.rs::a_command_after_the_window_grew_is_not_drawn_over_old_output`; `crates/zookeepr/tests/term_session.rs::a_taller_terminal_shows_more_scrollback`; `crates/zookeepr-vt/tests/options.rs::a_resize_brings_scrollback_back_unless_it_is_off`
- **Source:** D20; DECISIONS "A Windows terminal that grows" (agent 2026-12-24)
- **Milestone:** M5

#### AC-PTY-36 · Programs hear how large a cell is
- **Statement:** With an app whose cells are 9×18 device pixels, the kernel's window size of an 80×24 terminal is 720×432 pixels. When the app's cells become 18×36 it is 1440×864 at once, and after a resize to 100×30 `CSI 14 t`, `CSI 16 t` and `CSI 18 t` are answered `4;1080;1800`, `6;36;18` and `8;30;100`. Before a cell's size is known there is no answer. In-band size reports (mode 2048) follow each change.
- **Verify:** integration (secondary: unit)
- **Test:** `crates/zookeepr/tests/attach_repaint.rs::programs_know_how_large_a_cell_is`; `crates/zookeepr-vt/tests/hooks.rs::size_queries_have_the_cells_in_pixels`
- **Source:** DECISIONS "Pictures in the terminals" (2026-12-25)
- **Milestone:** M5

#### AC-PTY-37 · Pictures pass the bundled ConPTY
- **Statement:** pwsh prints a graphics command between two words, one in two parts, placeholders and `CSI 16 t`: the reader gets all of it unchanged and in order. The answers `CSI 6;…t` and `ESC _G i=9;OK ESC \` reach the program whole.
- **Verify:** windows (secondary: unit)
- **Test:** `crates/zookeepr/tests/conpty_passthrough.rs::bundled_passes_pictures`; `crates/zookeepr/src/term/pictures/tests.rs::a_console_host_gets_an_answer_as_keys`
- **Source:** D20; DECISIONS "Pictures in the terminals" (2026-12-25)
- **Milestone:** M5

#### AC-PTY-38 · What is detached from a terminal ends only with a stop
- **Statement:** Where the PTY holder is a systemd unit, a job started with `nohup` and one with `setsid -f` run on after their tab is closed, after `core restart`, and as long as they run in a holder without a terminal. `terminal.detached` names them, a tmux server as `tmux` and once, and no login agent (`ssh-agent`), harness daemon or child of an agent. `core stop` ends them and names them in `ended`. Without a unit nothing is named, since nothing ends. A job with all three streams on files or `/dev/null` that is the shell's own ends with its tab and is one of its `jobs`.
- **Verify:** unit; integration (`systemd-user`)
- **Test:** `crates/zookeepr/tests/detached_systemd.rs::what_is_detached_ends_only_with_a_stop_that_names_it`, `crates/zookeepr/src/pty/linux_jobs_tests.rs::what_outlives_its_tab_is_detached`
- **Source:** user 2026-12-26 (closing the UI stops nothing); agent decision 2026-12-26
- **Milestone:** Alpha 6

### Input write queue

#### AC-PTY-31 · Logical input over 1 MiB is rejected whole
- **Statement:** The terminal runs a byte-counting reader (`zk-probe --count`). `terminal.send` of 1,048,577 bytes returns `input_overflow` and 0 of those bytes reach the PTY. A following 1-byte send `Z` is counted, so the total is exactly 1.
- **Verify:** integration (secondary: windows)
- **Test:** `crates/zookeepr/tests/term_session.rs::oversized_input_is_rejected_whole_with_an_event`
- **Source:** D46; PLAN §Attach, repaint, resize, input; RA-F20
- **Milestone:** M1

#### AC-PTY-32 · A full queue admits or rejects each input whole
- **Statement:** The counting reader is stopped (`SIGSTOP`). Bracketed pastes of 900 KiB (`ESC[200~` … `ESC[201~`) are sent until one returns `input_overflow`; the admitted total never exceeds 8 MiB. After `SIGCONT`, the bytes read equal exactly the sum of the admitted sends, and every admitted paste is received with both its `ESC[200~` and `ESC[201~` markers and nothing interleaved.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/term_session.rs::full_queue_admits_or_rejects_each_paste_whole`
- **Source:** D46; PLAN §Threading model; RA-F20
- **Milestone:** M1

#### AC-PTY-33 · Rejected raw input produces `input_rejected`
- **Statement:** On an attached stream: a raw DATA frame of 1,048,577 bytes produces the event `input_rejected {terminal, stream, bytes:1048577, reason:"too_large"}`. A DATA frame sent while the queue is full produces `reason:"overflow"`. A DATA frame to an exited terminal produces `reason:"not_running"`. None of these bytes reach the PTY.
- **Verify:** e2e
- **Test:** `crates/zookeepr/tests/term_session.rs::oversized_input_is_rejected_whole_with_an_event`, `crates/zookeepr/tests/term_session.rs::full_queue_admits_or_rejects_each_paste_whole`
- **Source:** D46; PLAN §Events; RA-F20
- **Milestone:** M1

#### AC-PTY-34 · Query replies have reserved capacity
- **Statement:** A program that does not read stdin until `SIGUSR1` is the terminal's child. The input queue is filled until `input_overflow`, then `SIGUSR1` makes the program write `ESC[c` and start reading. It reads exactly one `ESC[?62;22c` among the queued input. The reply was not refused and did not displace admitted input.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/term_session.rs::reply_reservation_holds_under_a_full_queue`
- **Source:** D8, D46; PLAN §Attach ("Reply capacity … reserved separately")
- **Milestone:** M1

#### AC-PTY-39 · Typing into a restored Windows tab leaves the line above it whole
- **Statement:** A tab that comes back with a line above its program ("Previous command … ended; not re-run") keeps that line whole while the user types: the console host is told that the terminal shows something already, and starts its screen where the cursor is.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/pty_restored_windows.rs::what_is_typed_into_a_restored_tab_leaves_the_line_above_it`
- **Source:** ROADMAP "Typing into a restored Windows tab before its prompt"
- **Milestone:** M5

#### AC-PTY-40 · A program gets every signal, whatever the core's caller ignores
- **Statement:** A core started by a caller that ignores signals (`nohup`, a script's `&`, the autostart of a window manager) starts, and runs its programs with `HUP`, `INT`, `QUIT`, `TERM`, `TSTP`, `TTIN`, `TTOU`, `CHLD` and `PIPE` at their default and none blocked: `Ctrl+C` ends a program, and one ends with its closed tab. So do the programs the core runs itself. A program that ignores a signal by its own choice goes on doing so.
- **Verify:** unit; integration
- **Test:** `crates/zookeepr/tests/pty_unix.rs::a_program_ignores_no_signal_that_we_do`, `crates/zookeepr/tests/ignored_signals.rs`
- **Source:** DECISIONS "Ignored signals stop at the core"
- **Milestone:** M5

#### AC-PTY-41 · A background program ends with its closed tab
- **Statement:** `sleep 3203 &` in a bash or zsh that waits at its prompt is gone within 1 s after its tab was closed, 40 times of 40. The program of a closed tab is hung up once, and its terminal stays open until it has exited or 500 ms are over. What was taken off the terminal (`nohup`, `disown`, `setsid`, tmux) goes on.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/pty_unix.rs::a_background_program_ends_with_the_closed_tab`
- **Source:** DECISIONS "A closed tab hangs its program up once"
- **Milestone:** M5

---

## VT

### M0 spike S1: libghostty-vt on Linux

#### AC-VT-01 · libghostty-vt builds for glibc and musl with a baseline CPU
- **Statement:** From the SHA-256-pinned libghostty-vt 1.1.0 source and dependency tarballs in `third_party/`, with the exact pinned Zig 0.17.x (candidate pin 0.17.1), `zig build -Demit-lib-vt -Dcpu=baseline -Doptimize=ReleaseFast` produces `libghostty-vt.a` for `x86_64-linux-gnu` and `x86_64-linux-musl` with no network access (build under `unshare -n`). `just fetch` with one tarball hash altered exits non-zero and publishes nothing for that tarball.
- **Verify:** integration (CI `linux` job)
- **Test:** `ci/fetch-selftest.sh` (partly: see ci/test-pointer-allow.txt)
- **Source:** D13, D16; ROADMAP S1 gate, M0.B4
- **Milestone:** M0

#### AC-VT-02 · Parse and read back a red cell (raw FFI)
- **Statement:** Writing `ESC[31mhi` into a new terminal (80×24) through the raw FFI (`ghostty-vt-sys`) gives cell (0,0) = `h` and (1,0) = `i`, both with foreground palette index 1 (red), and cell (2,0) empty with the default foreground. This holds in the glibc and the musl build. The safe `zookeepr-vt` wrapper is not required at M0; its check is AC-VT-30.
- **Verify:** unit
- **Test:** `crates/ghostty-vt-sys/tests/smoke.rs::parse_red_cell`
- **Source:** D16; ROADMAP S1 gate, M0.B5a
- **Milestone:** M0

#### AC-VT-03 · OSC 7501 callback and probe reply
- **Statement:** With `GHOSTTY_TERMINAL_OPT_PROGRAM_STATUS` enabled and a `WRITE_PTY` callback registered: one complete OSC 7501 report (fixture `crates/zookeepr-vt/tests/fixtures/osc7501_report.bin`, written with an `ST` terminator) fires exactly one program-status callback. `ESC]7501;? ESC\` produces exactly one `WRITE_PTY` reply, equal to `fixtures/osc7501_probe_reply.bin` (captured in S1 from the 1.1.0 behaviour documented in its header). A truncated report followed by `ESC\` fires no callback, and the next printable text renders normally.
- **Verify:** unit
- **Test:** `crates/zookeepr-vt/tests/hooks.rs::osc7501_callback_and_probe_reply`
- **Source:** D38 (parser side), D16; ROADMAP S1 gate; RA-F24
- **Milestone:** M0

#### AC-VT-04 · Continuation export across split CSI and UTF-8
- **Statement:** With continuation tracking enabled before the first write: after writing `ESC[3`, the exported continuation is exactly `ESC[3`. After writing the first 2 of the 4 bytes of U+1D11E (`F0 9D`), it is exactly `F0 9D`. In both cases a fresh terminal fed the exported paint, then the continuation, then the remaining bytes (`1mX` / `84 9E`) has the same cells and attributes as the original.
- **Verify:** unit
- **Test:** `crates/zookeepr-vt/tests/paint.rs::continuation_split_csi_and_utf8`
- **Source:** D46; ROADMAP S1 gate; RA-F1
- **Milestone:** M0

#### AC-VT-05 · Static musl `zookeepr` ≤ 11 MB that runs on clean systems
- **Statement:** The release `x86_64-unknown-linux-musl` `zookeepr` makes `ldd` print `not a dynamic executable`, is ≤ 11,000,000 bytes, and `zookeepr --version` exits 0 in a clean `ubuntu:22.04` container with no added packages. The same command exits 0 in a freshly installed WSL Ubuntu distro, with the binary copied in.
- **Verify:** integration (CI `smoke-2204` job), plus wsl (manual) for the fresh distro
- **Test:** `ci/smoke-2204.sh`; `.github/workflows/ci.yml::smoke-2204/cli-needs-no-packages`; `.github/workflows/release.yml::linux/binary-size` (partly: see ci/test-pointer-allow.txt)
- **Source:** D13, D16; ROADMAP S1 gate; PLAN §Performance budgets (Binaries)
- **Milestone:** M0

#### AC-VT-06 · Parse throughput and musl slowdown
- **Statement:** Parsing the fixed 100 MB mixed-ANSI fixture into a 130×48 terminal with 10,000-line scrollback runs at ≥ 100 MB/s with the glibc release build (best of 5). The musl build's time is ≤ 1.25 × the glibc time on the same machine. S1 records the numbers on the dev box; M1.X2 and M5.X5 re-check ≥ 100 MB/s on P1.
- **Verify:** perf
- **Test:** `crates/zookeepr-vt/tests/parse.rs::throughput_100mb_mixed_ansi` (on demand, once per libc)
- **Source:** D16, D23; ROADMAP S1 gate; PLAN §Performance budgets (Throughput)
- **Milestone:** M0

#### AC-VT-07 · S1 verdict and pins
- **Statement:** `docs/spikes/a-ghostty.md` gives PASS or FAIL with measured numbers for each item of AC-VT-01 to AC-VT-06 and names the exact Zig version. D16 and the CI `ZIG_VERSION` hold that exact version. Any fallback used (the `zig cc` musl wrapper, or an allocator passed through the C API) has its own rerun of every S1 item recorded. A missing 7501 or continuation API stops M0 with a user decision recorded, and no second 7501 parser is added.
- **Verify:** manual (report and DECISIONS review)
- **Test:** checklist `docs/spikes/a-ghostty.md`
- **Source:** D16; ROADMAP S1 gate and fail actions; RS-F12
- **Milestone:** M0

### M0 spike S2: libghostty-vt on Windows

#### AC-VT-08 · Windows link mode: static CRT, no `vcruntime140`
- **Statement:** With the link mode S2 chose, `zookeepr.exe` and `zookeepr-app.exe` build with `+crt-static` and no unresolved symbols. `dumpbin /dependents` on each lists no `vcruntime140*.dll`, `msvcp140*.dll` or `api-ms-win-crt-*`. In DLL mode the only non-system dependency is `ghostty-vt.dll`, checked against an allowlist of system DLLs. `dumpbin /headers` shows subsystem "Windows GUI" for `zookeepr-app.exe` and "Windows CUI" for `zookeepr.exe`.
- **Verify:** windows
- **Test:** `ci/dist-imports.ps1`; `ci/dist-win.ps1` (partly: see ci/test-pointer-allow.txt)
- **Source:** D13, D16; ROADMAP S2 gate, M5 exit (`vcruntime140`)
- **Milestone:** M0

#### AC-VT-09 · Windows runtime parse and probe in both link configurations
- **Statement:** Two S2 test executables, linked exactly like `zookeepr.exe` (console) and `zookeepr-app.exe` (GUI subsystem), each run the AC-VT-02 parse check and the AC-VT-03 probe check at runtime and exit 0. In DLL mode, `ghostty-vt.dll` sits beside each exe. `docs/spikes/a-ghostty.md` records the chosen mode, and D16 and D55 are updated. If static linking failed, the DLL mode's own rerun of this criterion is recorded.
- **Verify:** windows
- **Test:** `crates/ghostty-vt-sys/tests/smoke.rs::parse_red_cell` and `crates/zookeepr-vt/tests/hooks.rs::osc7501_callback_and_probe_reply` run on windows-2025 (the S2 executables are removed; [source](https://github.com/MojangPlsFix/zookeepr/tree/c46c8be8/spikes/s2-ghostty-win), verdict in `docs/spikes/a-ghostty.md`)
- **Source:** D16, D55; ROADMAP S2 gate and fail action
- **Milestone:** M0

#### AC-VT-10 · `ghostty-vt-sys` build hygiene
- **Statement:** With `third_party/` absent, `cargo build -p ghostty-vt-sys` fails with a message containing ``run `just fetch` ``. With `third_party/` present it builds on a machine without libclang installed and with networking blocked. The CI job fails when the committed `bindings_linux.rs` / `bindings_windows.rs` differ from `just bindgen` output.
- **Verify:** integration (CI)
- **Test:** `.github/workflows/ci.yml::lint-linux/bindings-fresh`; `ci/bindings-check.sh` (partly: see ci/test-pointer-allow.txt)
- **Source:** D14, D16; PLAN §libghostty-vt binding and build; ROADMAP M0.B5a, M0.B5b
- **Milestone:** M0

#### AC-VT-11 · Baseline CPU build runs on an old CPU model
- **Statement:** The musl `zookeepr` (with libghostty-vt built `-Dcpu=baseline`) runs its VT self-check under `qemu-x86_64 -cpu qemu64` (no SSE4.2, no AVX) and exits 0.
- **Verify:** integration (CI)
- **Test:** `.github/workflows/ci.yml::linux/musl-baseline-cpu-qemu`
- **Source:** D16, D5 ("any potato"); PLAN §libghostty-vt binding and build
- **Milestone:** M1

### Daemon VT behaviour

#### AC-VT-12 · Queries are answered with no client attached
- **Statement:** Daemon with 0 clients except the test's control connection, which does not attach. In a terminal, `zk-probe` sends DA1, `ESC[5n`, `ESC[6n` (after printing `abc` on row 1) and `ESC]7501;? ESC\`. Each gets exactly one reply within 2 s: `ESC[?62;22c`, `ESC[0n`, `ESC[1;4R`, and the AC-VT-03 probe fixture. This holds for Linux, Windows (bundled ConPTY) and WSL.
- **Verify:** integration (secondary: windows; wsl, automatable)
- **Test:** `crates/zookeepr-testkit/tests/int_pty_probe.rs::probe_detached_exactly_one_reply_each`; `crates/zookeepr/tests/int_pty_windows.rs::probe_detached_exactly_one_reply_each`; `crates/zookeepr-testkit/tests/wsl/variants.rs::e2e_03_wsl_close_reopen_full` (partly: see ci/test-pointer-allow.txt)
- **Source:** D8; ROADMAP M1 exit, M1.X1; RA-F23
- **Milestone:** M1

#### AC-VT-13 · The mirror never answers
- **Statement:** The same probe as AC-VT-12, with a test app client attached to that terminal (a mirror VT fed by paint and live DATA) and also with 2 attachments (visible + LRU), still yields exactly one reply per query. The mirror's VT has no `WRITE_PTY` callback registered.
- **Verify:** e2e
- **Test:** `crates/zookeepr-testkit/tests/int_pty_probe.rs::probe_attached_still_exactly_one_reply_each`; `crates/zookeepr-app/tests/ui/conn.rs::mirror_has_no_write_pty`
- **Source:** D8; PLAN §Attach (mirror registers no `WRITE_PTY`); ROADMAP M1 exit
- **Milestone:** M1

#### AC-VT-14 · Colour, size and version reports use cached display facts while headless
- **Statement:** After `display.set {fg:"#d0d0d0", bg:"#000000", cursor:"#d0d0d0", cell:[8,15], grid:[130,48]}`, the app client disconnects and the daemon is restarted (`core restart`) with no app attached. A new terminal (130×48, from the last reported grid) answers: OSC 10 query → colour `rgb:d0d0/d0d0/d0d0`; OSC 11 → `rgb:0000/0000/0000`; `ESC[18t` → `ESC[8;48;130t`; `ESC[16t` → `ESC[6;15;8t`; `ESC[14t` → `ESC[4;720;1040t`; XTVERSION `ESC[>q` → a DCS reply whose text is `zookeepr <ver>`, where `<ver>` matches `zookeepr --version`.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/fast_settings.rs::settings_persisted`; `crates/zookeepr/tests/agent_launch.rs::headless_spawn_grid` (partly: see ci/test-pointer-allow.txt)
- **Source:** D8, D23; PLAN §`zookeepr-vt` usage, §State ownership (display facts in `core.json`)
- **Milestone:** M1

#### AC-VT-15 · OSC 7 and friends become the terminal's cwd
- **Statement:** Writing `ESC]7;file://<hostname>/tmp/a%20b ESC\` sets the terminal's cwd (event `upsert` terminal `cwd`) to `/tmp/a b`, and `file://<hostname>/tmp/zk-%C3%BC` sets `/tmp/zk-ü`. `ESC]9;9;C:\x ESC\` sets `C:\x`, and `ESC]1337;CurrentDir=/srv ESC\` sets `/srv`. A malformed OSC 7 (`ESC]7;not a url ESC\`) leaves the cwd unchanged. On Windows a reported share (`\\server\share`, with either slash) is not taken: the cwd is then that of the program in front, as the system tells it.
- **Verify:** unit (`zookeepr-vt` hooks), secondary integration (daemon event); windows
- **Test:** `crates/zookeepr-vt/tests/hooks.rs::osc7_9_9_1337_cwd_decoding`, `crates/zookeepr/tests/term_events.rs::cwd_event_from_osc7`, `crates/zookeepr/tests/shell_integration_windows.rs::a_share_that_a_text_reports_is_no_folder_of_the_terminal`
- **Source:** D21, D36; PLAN §`zookeepr-vt` usage
- **Milestone:** M1

#### AC-VT-16 · OSC 133 marks with exit codes
- **Statement:** `ESC]133;A ESC\`, `;B`, `;C`, `;D;1` then `;D` (no code) produce 5 semantic-prompt hook calls in that order, with exit code 1 for the first D and "unknown" (`null` on the wire) for the second.
- **Verify:** unit
- **Test:** `crates/zookeepr-vt/tests/hooks.rs::osc133_order_and_exit_codes`
- **Source:** D21, D36, D38; PLAN §`zookeepr-vt` usage
- **Milestone:** M1

#### AC-VT-17 · Title and notifications become coalesced events
- **Statement:** OSC 2 `t1` → terminal `title` `t1`. BEL produces no event (BEL attention is cut). `ESC]9;hello ESC\` → `notify {body:"hello"}`. `ESC]777;notify;T;B ESC\` → `notify {title:"T", body:"B"}`. With the injected clock, 100 title changes within 1 s produce ≤ 4 `upsert` events for that terminal's title, the last carrying the final title. 1,000 output chunks within 1 s produce ≤ 1 `activity` event.
- **Verify:** integration (injected clock)
- **Test:** `crates/zookeepr/tests/term_events.rs::title_notify_and_coalescing`
- **Source:** D8; PLAN §Events; ROADMAP M1.T8
- **Milestone:** M1

#### AC-VT-18 · OSC 52 writes the clipboard and is never read
- **Statement:** `ESC]52;c;aGVsbG8= BEL` produces one `clipboard {terminal, text:"hello"}` event, to the current app, and no bytes to the PTY. `ESC]52;c;? BEL` writes no reply to the PTY (checked with `zk-probe`, which expects 0 replies). Writes to another selection, empty ones, ones that are not base64 or UTF-8 and ones over 1 MiB produce nothing. Several writes within 250 ms send the first at once and then the last; a replay after a restart of the core sends none.
- **Verify:** unit; security
- **Test:** `crates/zookeepr-vt/tests/hooks.rs::osc52_writes_the_clipboard_and_is_never_read`, `::a_clipboard_write_over_the_limit_is_ignored`; `crates/zookeepr/src/term/coalesce.rs::tests::a_copy_goes_at_once_and_a_burst_of_them_ends_with_the_last`; `crates/zookeepr-testkit/tests/int_pty_probe.rs::osc52_write_reaches_the_app_and_read_is_ignored`; `crates/zookeepr/tests/int_pty_windows.rs::osc52_write_and_read_get_no_reply`
- **Source:** D44 as amended (DECISIONS "Programs may write the clipboard"); ROADMAP M1.X1
- **Milestone:** M1

#### AC-VT-19 · The unknown-OSC hook is bounded
- **Statement:** `ESC]7577;<payload> ESC\`, with a payload of exactly 65,536 bytes (64 KiB), reaches the unknown-OSC hook exactly once with the payload intact. A payload of 65,537 bytes is not delivered. In both cases the text `ok` written afterwards renders in the expected cells. The 64 KiB limit is a **proposed value** (PLAN §`zookeepr-vt` usage only says "bounded"); PLAN and the `zookeepr-vt` constant must adopt it, or this criterion changes with them.
- **Verify:** unit
- **Test:** `crates/zookeepr-vt/tests/hooks.rs::unknown_osc_bounded`
- **Source:** D40 (OSC 7577 source); PLAN §`zookeepr-vt` usage
- **Milestone:** M1

#### AC-VT-20 · Paint plus continuation equals the screen at every split offset
- **Statement:** For the stream `A ESC[31m B F0 9D 84 9E C ESC]0;tït ESC\ D ESC[?1049h E` and every byte offset k: a paint exported after k bytes, plus its continuation, plus bytes k… fed into a fresh terminal, gives cells, attributes, title and active screen equal to the original. Characters such as `m`, `9E` or `;tït` never appear as printed text. Continuation tracking is on in the daemon's session VT before its first PTY byte: a daemon terminal whose child prints `C3`, then `BC` 50 ms later, with an attach between the two, shows `ü` in both daemon and mirror.
- **Verify:** unit (secondary: e2e for the daemon part)
- **Test:** `crates/zookeepr-vt/tests/paint.rs::continuation_every_split_offset`, `crates/zookeepr/tests/attach_e2e.rs::split_utf8_across_attach`
- **Source:** D46; PLAN §Attach (continuation tracking); RA-F1
- **Milestone:** M1

#### AC-VT-21 · An over-bound continuation defers the paint
- **Statement:** A child writes an OSC 2 title of 2 MiB (over the continuation bound) in 64 KiB pieces with 10 ms gaps. A test client attaches mid-sequence. `PAINT_BEGIN` is not sent before the OSC terminator has been parsed; the mirror never contains any character of the title payload as screen text; after `PAINT_END` mirror and daemon screens are equal.
- **Verify:** e2e
- **Test:** `crates/zookeepr/tests/attach_e2e.rs::overbound_osc_defers_paint`
- **Source:** D46; PLAN §Attach; RA-F1
- **Milestone:** M1

#### AC-VT-22 · Scrollback is capped at 10,000 lines in daemon and mirror
- **Statement:** In an 80×24 terminal, `seq 1 20000` leaves the next initial attach's `PAINT_BEGIN.history_lines` ≤ 10,000. Line `19977` is in the painted history and line `1` is not. The mirror's history after `PAINT_END` has the same line count as the daemon's.
- **Verify:** e2e
- **Test:** `crates/zookeepr/tests/attach_e2e.rs::scrollback_line_cap_10000`
- **Source:** D23; PLAN §Performance defaults, §`zookeepr-vt` usage
- **Milestone:** M1

#### AC-VT-23 · Scrollback is capped at 8 MiB per terminal
- **Statement:** 3,000 lines of 4,000 printable characters each (about 12 MB) leave the libghostty-vt scrollback byte accounting (`MEMORY_USAGE`) ≤ 8,388,608 bytes for that terminal. The daemon's RSS growth attributable to the terminal is ≤ 10 MB (PLAN budget: daemon ≤ 15 MB idle + ≤ 10 MB per terminal at full scrollback).
- **Verify:** unit (byte cap), perf (RSS)
- **Test:** `crates/zookeepr-vt/tests/options.rs::scrollback_byte_cap_8mib` (partly: see ci/test-pointer-allow.txt)
- **Source:** D23; PLAN §Performance budgets (Daemon RSS)
- **Milestone:** M1

#### AC-VT-24 · libghostty gets no program's graphics
- **Statement:** A `zookeepr-vt` terminal keeps no image unless pictures are enabled, and then only stamps (AC-VT-31). Without them, transmitting a valid 1×1 PNG with `ESC_Ga=T,f=100,i=1;<base64> ESC\` stores no image (image count 0, image bytes 0). No reply containing `;OK` is written to the PTY (`zk-probe` expects 0 replies). `xy` written afterwards renders at the cursor position the APC left.
- **Verify:** unit
- **Test:** `crates/zookeepr-vt/tests/options.rs::kitty_graphics_disabled`
- **Source:** D23; DECISIONS "Pictures in the terminals" (2026-12-25)
- **Milestone:** M1

#### AC-VT-25 · Mode 9001 drives the win32-input key encoder and survives repaint
- **Statement:** On a mirror VT that has parsed `ESC[?9001h`, the app's key path (`set_from_terminal`, then re-applying the win32-input option) encodes the key-down of `a` as a win32-input-mode sequence (begins `ESC[`, ends `_`, 6 numeric fields), not the byte `a`. After `ESC[?9001l` it encodes `a`. A fresh mirror built from a paint of a daemon terminal with mode 9001 set also encodes win32-input before any further live byte.
- **Verify:** unit
- **Test:** `crates/zookeepr-vt/tests/input.rs::mode_9001_encoder_reapplied_and_painted`
- **Source:** D46; PLAN §`zookeepr-vt` usage (mode 9001); RA-F24; ROADMAP M1.T3
- **Milestone:** M1

#### AC-VT-26 · Grapheme clustering (mode 2027) is on by default
- **Statement:** In a fresh daemon terminal, writing `👩‍👩‍👧` (U+1F469 ZWJ U+1F469 ZWJ U+1F467) advances the cursor by exactly 2 columns, and `terminal.read` returns the cluster as one grapheme followed by the next character written.
- **Verify:** unit
- **Test:** `crates/zookeepr-vt/tests/options.rs::mode_2027_default_on`
- **Source:** PLAN §`zookeepr-vt` usage (mode 2027 default on); ROADMAP M1.T1
- **Milestone:** M1

#### AC-VT-27 · A viewer more than 4 MiB behind gets a recovery repaint
- **Statement:** A test client attaches and stops sending CREDIT while the child writes 12 MiB. The daemon drops the backlog and sends `PAINT_BEGIN {recovery:true, history_lines:0}` (at most one outstanding), then `PAINT_END`, then live DATA. After the client resumes crediting and output stops, the mirror screen equals the daemon screen. The client never receives more than 4 MiB + one paint of uncredited bytes. (Wire-level details are owned by the protocol acceptance file; this criterion covers the D23 default.)
- **Verify:** e2e
- **Test:** `crates/zookeepr/tests/attach_e2e.rs::lagging_viewer_gets_recovery_paint`
- **Source:** D23, D46; PLAN §Attach; RA-F2
- **Milestone:** M1

#### AC-VT-28 · Screens and scrollback never reach disk
- **Statement:** A terminal prints `ZK-SCROLLBACK-SENTINEL-<uuid>` 100 times. After each of `core stop`, `kill -9` of the daemon followed by an autostart, and `core restart`, a byte search over every file under `ZOOKEEPR_HOME` (state, run, core, logs, `.bak`, quarantined files) and over files the daemon created in `$TMPDIR` finds 0 occurrences of the sentinel.
- **Verify:** security
- **Test:** `crates/zookeepr/tests/usage_e2e.rs::no_sentinel_reaches_a_file_or_a_reply`
- **Source:** D23 (memory only, screens never on disk), deferred list (saved screens); PLAN §Security; RS-F18
- **Milestone:** M1

#### AC-VT-29 · The handshake reports the pinned VT version
- **Statement:** `welcome.ghostty` equals `"1.1.0"` for the Linux, musl/WSL and Windows daemons.
- **Verify:** e2e (secondary: windows)
- **Test:** `crates/zookeepr/tests/attach_e2e.rs::welcome_reports_ghostty_1_1_0`
- **Source:** D16; PLAN §Handshake and versioning
- **Milestone:** M1

#### AC-VT-30 · Parse and read back a red cell (safe wrapper)
- **Statement:** Writing `ESC[31mhi` into a new terminal (80×24) through the `zookeepr-vt` wrapper gives cell (0,0) = `h` and (1,0) = `i`, both with foreground palette index 1 (red), and cell (2,0) empty with the default foreground, in the glibc and the musl build. Split from AC-VT-02, whose raw-FFI half stays at M0.
- **Verify:** unit
- **Test:** `crates/zookeepr-vt/tests/parse.rs::red_hi_cells`
- **Source:** D16; ROADMAP M1.T1
- **Milestone:** M1

#### AC-VT-31 · Stamps stand for pictures in the text
- **Statement:** With pictures enabled, a program's graphics command never reaches libghostty, whichever way its string starts and wherever the output is cut; the caller gets it in its place in the output. Only the core's stamps are taken in. A stamp moves with its text through scrolling, scrollback, reflow and clears, each screen has its own, and a repaint puts it back at its row, in the history too. A frame lists the pictures with their cells and order; placeholder text is blank for reading, copying and searching. After 20,000 stamps that scrolled out of the scrollback fewer than 1,100 are left, and of 20,000 places of one image at most 17,408, whatever wrote them. Pictures of one z are in the order they came.
- **Verify:** unit
- **Test:** `crates/zookeepr-vt/tests/graphics.rs`; `crates/zookeepr-proto/src/picture.rs`
- **Source:** DECISIONS "Pictures in the terminals" (2026-12-25)
- **Milestone:** M5

#### AC-VT-32 · The core speaks the kitty graphics protocol
- **Statement:** The core stores, shows, answers and deletes pictures as the protocol says: ids and numbers, parts, quiet, sizes from cells or pixels, offsets, crops, z, placeholders, every deletion, both screens, a full reset. A picture from a file or shared memory, an animation, a relative place and anything over a limit is refused with an error, and no path is opened. A flood keeps the newest within the limits, one terminal never gets another's picture, an app without pictures has text and cursor in the same cells, and the next core goes on with all of it, a picture cut in the middle included. Whatever bytes a program sends in whatever pieces, a viewer shows the core's screen and nothing is kept that no image is of (property test). The stamps of a screen take at most 1 MiB in a repaint, the oldest place goes first, of pictures on exactly the same place the newest four stay and those a viewer reads, and bytes of a picture on its way count as those of kept ones do, in a terminal and in all.
- **Verify:** unit
- **Test:** `crates/zookeepr/src/term/pictures/tests.rs`; `crates/zookeepr/src/term/pictures/limits_tests.rs`; `crates/zookeepr/src/term/pictures/command_tests.rs`; `crates/zookeepr/src/term/pictures/store.rs`
- **Source:** DECISIONS "Pictures in the terminals" (2026-12-25)
- **Milestone:** M5

#### AC-VT-33 · The history of a quiet terminal is compressed
- **Statement:** The history of a terminal that did nothing between two looks of the core (30 s apart) is compressed. Reading it gives back exactly what was there, and it is compressed again afterwards. A core without terminals is not woken for it.
- **Verify:** unit
- **Test:** `crates/zookeepr-vt/tests/history.rs::compressed_history_takes_a_fraction_and_reads_back_as_it_was`
- **Source:** DECISIONS "The history of quiet tabs is compressed"; ROADMAP Alpha 7
- **Milestone:** M5

---

#### AC-VT-34 · A repaint keeps a shell's prompts
- **Statement:** 30 prompts of two or three rows, some in the scrollback, some on the screen, some hidden by the alternate screen: after a repaint every jump to the previous or next prompt stops at the same row as in the source. What the shell prints next is no prompt because of it.
- **Verify:** unit
- **Test:** `crates/zookeepr-vt/tests/paint.rs::a_repaint_keeps_the_prompts`
- **Source:** DECISIONS "Pictures in the terminals" (2026-12-27)
- **Milestone:** M5

#### AC-VT-35 · Clearing leaves the prompt and the program
- **Statement:** Clearing a terminal takes its history and the rows above the prompt; a prompt of several rows and what is typed there go to the top, with the cursor at its place in them. Without a shell's marks the row of the cursor stays. On Windows what is typed next at the prompt of Windows PowerShell 5.1, PowerShell 7 and cmd stands behind it there, over several rows too, also beside a program of `start /b`; what a program that runs in cmd printed goes as in any other shell. A right prompt in the last row of a prompt does not cut off the rows before, also when a command prints the prompt; the user's prompt runs no more often than without zookeepr. A window whose size changes while a clear is on its way shows the same as the core afterwards. A terminal that an older holder runs is cleared as any other. What was selected in the rows that go is not selected any more. A program on the alternate screen, its hidden screen, and a program that has set margins, origin mode or a coloured pen keep their screen, and only the history goes. A mirror fed with the same bytes shows the same.
- **Verify:** unit, e2e
- **Test:** `crates/zookeepr-vt/tests/clear.rs`, `crates/zookeepr/tests/attach_e2e.rs::a_cleared_terminal_is_clear_for_everyone_and_runs_on`, `crates/zookeepr/tests/shell_integration_windows.rs::windows_powershell_goes_on_typing_behind_a_clear`, `crates/zookeepr/tests/shell_integration_windows.rs::a_program_in_cmd_is_cleared_and_goes_on`, `crates/zookeepr/tests/shell_integration.rs::a_right_prompt_begins_no_prompt`, `crates/zookeepr/tests/shell_integration.rs::zsh_runs_the_users_prompt_once`, `crates/zookeepr/tests/fast_attach_streams.rs::a_clear_that_meets_a_resize_leaves_the_mirror_equal`, `crates/zookeepr/src/term/session/clear_tests.rs::a_terminal_of_an_older_holder_is_cleared_too`
- **Source:** DECISIONS "The hands on the terminal" (2026-12-29)
- **Milestone:** M5

## WSL

### M0 spike S5: WSL deploy, lifetime, detach

#### AC-WSL-01 · Deploy into a fresh, empty home
- **Statement:** With `HOME` set to an empty temp dir, the PLAN deploy script's `check` prints `missing`; its `deploy` (run by `sh`, binary bytes on stdin, expected length `N` and SHA-256 `S` as arguments) exits 0. It leaves `$HOME/.local/share/zookeepr/core/<ver>-<hash8>/zookeepr` with mode `0755` and SHA-256 `S`, a `bin/` dir, and `bin/zookeepr` as a symlink to that file. A following `check` (PLAN step 1) prints `ok`. Through a real `wsl.exe -d <distro> --exec /bin/sh -c …` pipe into a distro whose `~/.local/share/zookeepr` does not exist, the result is identical.
- **Verify:** integration (script under `sh` in a temp `HOME`), plus wsl (automatable) for the real pipe
- **Test:** `crates/zookeepr-app/tests/int_wsl_deploy.rs::fresh_empty_home`
- **Source:** D54; ROADMAP S5 gate, M1.W2; RA-F7; RS-F1
- **Milestone:** M0

#### AC-WSL-02 · A truncated transfer publishes nothing and the next run succeeds
- **Statement:** Feeding 0, `N/2` and `N−1` bytes then EOF makes the script exit non-zero each time; so does a `wsl.exe` killed mid-pipe (real-WSL leg; the script traps `HUP INT TERM PIPE`). No `zookeepr` file exists in the versioned dir, no `.z.*` temp file remains, and `bin/zookeepr` is not created or changed. A `.z.*` temp older than 10 minutes (left by a SIGKILLed deploy) is removed by the next deploy. A following full deploy exits 0 with the correct SHA-256.
- **Verify:** integration
- **Test:** `crates/zookeepr-app/tests/int_wsl_deploy.rs::truncated_pipe_publishes_nothing`; `crates/zookeepr-app/tests/int_wsl_deploy.rs::killed_pipe_publishes_nothing` (partly: see ci/test-pointer-allow.txt)
- **Source:** D54; ROADMAP S5 gate; RA-F7
- **Milestone:** M0

#### AC-WSL-03 · Correct length with a wrong hash publishes nothing
- **Statement:** `N` bytes with one byte flipped make the script exit non-zero. Nothing is published and no temp file remains.
- **Verify:** integration
- **Test:** `crates/zookeepr-app/tests/int_wsl_deploy.rs::wrong_hash_publishes_nothing`
- **Source:** D54; RA-F7
- **Milestone:** M0

#### AC-WSL-04 · An existing corrupt binary is replaced
- **Statement:** With `core/<ver>-<hash8>/zookeepr` present as an executable file whose length or SHA-256 differs from `N`/`S` (variants: 0 bytes; 4 KiB of random bytes; the correct binary truncated; the correct binary with one byte flipped, same size, still executable), `check` prints `corrupt` and the connect sequence redeploys. Afterwards the file has SHA-256 `S`, `check` prints `ok` and `--version` succeeds.
- **Verify:** integration (secondary: wsl, automatable)
- **Test:** `crates/zookeepr-app/tests/int_wsl_deploy.rs::corrupt_existing_binary_replaced` (partly: see ci/test-pointer-allow.txt)
- **Source:** D54; ROADMAP S5 gate; PLAN §WSL deploy, connect, keepalive
- **Milestone:** M0

#### AC-WSL-05 · The link is reconciled even when the binary exists
- **Statement:** With a valid binary in place and (a) `bin/zookeepr` missing, (b) `bin/` missing, or (c) `bin/zookeepr` pointing to an older `<ver>-<hash8>`, connect leaves `bin/zookeepr` as a symlink to the current versioned binary, with 0 binary bytes piped (spawn recorder: no deploy step ran). A zookeepr installed in the distro itself keeps its `bin/zookeepr`: beside an `.install-manifest`, or where that is a file, no link is made.
- **Verify:** integration
- **Test:** `crates/zookeepr-app/tests/int_wsl_deploy.rs::link_reconciled_without_redeploy`; `crates/zookeepr-app/tests/int_wsl_deploy.rs::a_command_that_is_no_link_of_ours_stays`
- **Source:** D54; ROADMAP S5 gate, M1.W2; RA-F7; RS-F1
- **Milestone:** M0

#### AC-WSL-06 · The `/mnt/wslg` runtime dir is rejected
- **Statement:** Layout resolution with `XDG_RUNTIME_DIR=/mnt/wslg/runtime-dir` (owned by the user, mode 0700) and no `ZOOKEEPR_SOCKET` puts the socket at `$XDG_STATE_HOME/zookeepr/run/core.sock`, and the daemon creates that dir with mode 0700. The same holds when `XDG_RUNTIME_DIR` is a symlink that resolves under `/mnt/wslg`. `XDG_RUNTIME_DIR=/run/user/1000` (owned, 0700) is accepted.
- **Verify:** unit (pure layout), integration (symlink and mode)
- **Test:** `crates/zookeepr-proto/tests/fast_layout.rs::wslg_runtime_dir_rejected`; `crates/zookeepr-proto/tests/fast_layout.rs::socket_precedence`; `crates/zookeepr/tests/fast_layout_fs.rs::state_run_dir_owner_checked`; `crates/zookeepr/tests/launch.rs::a_runtime_dir_resolving_under_wslg_is_rejected_by_the_daemon`
- **Source:** D45; ROADMAP S5 gate, M1.D1; RS review D45 note
- **Milestone:** M0

#### AC-WSL-07 · Bridge pump throughput and latency
- **Statement:** The `core connect` pump, run through `wsl.exe -d <distro> --exec`, round-trips 1 GiB of random bytes with 0 differing bytes at ≥ 50 MB/s. Over 1,000 small messages (≤ 64 bytes), the round trip has p95 ≤ 5 ms. S5 measures the prototype; M1.X2 re-measures the product bridge.
- **Verify:** perf (wsl, automatable)
- **Test:** `crates/zookeepr/benches/bridge_pump.rs::wsl_1gib_and_small_rtt`
- **Source:** D7; ROADMAP S5 gate
- **Milestone:** M0

#### AC-WSL-08 · A headless daemon survives with every WSL window closed (prototype)
- **Statement:** Manual, with no `zookeepr-app` running:
  1. `wsl --shutdown`.
  2. Open a standalone WSL shell and start the S5 prototype daemon there, which launches its Windows-side keeper via interop. Start `sleep 100000` in a PTY and note its pid.
  3. Close every WSL window, including Windows Terminal and VS Code Remote.
  4. Wait ≥ 3 min.
  5. From `cmd.exe`, `wsl.exe -l --running -q` lists the distro.
  6. A new WSL shell finds the same daemon pid, the same PTY and the same `sleep` pid.

  Pass = 5 and 6 hold.
- **Verify:** wsl (manual; the real WSL idle timeout cannot be injected)
- **Test:** checklist `docs/spikes/d-wsl.md#s5-headless-keeper`
- **Source:** D7; ROADMAP S5 gate; RA-F8; RS-F2
- **Milestone:** M0

#### AC-WSL-09 · Interop unavailable means degraded, not silently durable (prototype)
- **Statement:** In a distro with `[interop] enabled=false` (so `WSL_INTEROP` is unset; the `WSLInterop` binfmt entry stays registered VM-wide and is no signal), the S5 prototype keeper launcher reports `persistence=degraded` at once and on every retry, without launching. A launch through `/run/WSL/1_interop` whose keeper never connects reports `degraded` at its 30 s connect deadline. The product daemon's `welcome` and terminal-creating results are AC-WSL-39.
- **Verify:** wsl (automatable)
- **Test:** checklist `docs/spikes/d-wsl.md#s5-interop-off`, automated in AC-WSL-39
- **Source:** D7; ROADMAP S5 gate
- **Milestone:** M0

#### AC-WSL-10 · GUI → jobbed bridge → detached daemon chain survives the GUI
- **Statement:** A test GUI creates a Job Object with `KILL_ON_JOB_CLOSE | BREAKAWAY_OK` and starts the bridge in it. The bridge spawns the daemon detached with `CREATE_BREAKAWAY_FROM_JOB`. `IsProcessInJob(daemon, app_job)` is false. After the GUI is terminated, the daemon, the WSL keeper and a PTY child are still alive 5 s later. Manually, the same chain started from Explorer, Windows Terminal and VS Code passes.
- **Verify:** windows (automatable part), manual (launcher matrix)
- **Test:** checklist `docs/spikes/d-wsl.md#s5-launcher-matrix`; `crates/zookeepr-app/tests/windows_job.rs::bridge_job_flags_and_daemon_survival`; `crates/zookeepr/src/ipc/launch/detach_tests.rs::spawn_flags`; `crates/zookeepr/tests/detach_windows.rs::a_bridge_started_core_and_its_terminals_outlive_the_launchers_job`; `crates/zookeepr-testkit/tests/wsl/e2e_21.rs::e2e_21_app_kill_wsl2_full` (partly: see ci/test-pointer-allow.txt)
- **Source:** D7, D10; ROADMAP S5 gate; RA-F3
- **Milestone:** M0

#### AC-WSL-11 · An outer job that denies breakaway is detected
- **Statement:** A test outer job with `KILL_ON_JOB_CLOSE` and without `BREAKAWAY_OK` runs the test GUI, whose own `KILL_ON_JOB_CLOSE | BREAKAWAY_OK` job holds the bridge. The bridge's start of a persistent core **succeeds** (S5: nested jobs do not fail `CREATE_BREAKAWAY_FROM_JOB`): `IsProcessInJob(daemon, app_job)` is false and `IsProcessInJob(daemon, NULL)` is true. The daemon's `welcome`, `core.status` and `terminal.new` result carry `persistence:"degraded"`, the warning `outer_kill_job` and the note `copy.outer_kill_job` ("Closing the program that started zookeepr interrupts your terminals. They resume on the next start."). Closing the outer job ends the daemon, as the warning says. Under an outer job with `BREAKAWAY_OK` (or one without `KILL_ON_JOB_CLOSE`), the daemon reports `durable`. A daemon left in the app's own kill job is still terminated and the start fails with `breakaway_denied`. Launched from Explorer, the same build passes AC-WSL-10 with `durable`.
- **Verify:** windows
- **Test:** `crates/zookeepr-testkit/tests/journeys/e2e_13.rs::e2e_13_launcher_job_full` (partly: see ci/test-pointer-allow.txt)
- **Source:** D10; ROADMAP S5 fail action; PLAN §Detaching per OS
- **Milestone:** M0

#### AC-WSL-12 · The VM stops after the keeper exits
- **Statement:** Manual: after the WSL daemon idle-exits (0 terminals, 0 counted clients, 60 s), its keeper exits, and the WSL VM stops ≤ `vmIdleTimeout` + 15 s later (`wsl.exe -l --running -q` is empty, `vmmem`/`vmmemWSL` is gone). The measured time is recorded in the S5 report.
- **Verify:** wsl (manual)
- **Test:** checklist `docs/spikes/d-wsl.md#s5-vm-stop-timing`
- **Source:** D7; ROADMAP S5 gate
- **Milestone:** M0

#### AC-WSL-13 · The production `systemd-run` invocation targets the right instance
- **Statement:** With a user systemd instance, the launcher starts unit `zookeepr-core-<instance8>-<ver>-<hash8>`. A variable `ZOOKEEPR_TEST_CALLER_ONLY=1` set in the caller is absent from the daemon's `/proc/<pid>/environ`; the allowlisted keys are present with the resolved values. `systemctl --user show -p KillMode <unit>` prints `KillMode=control-group`. Two isolated `ZOOKEEPR_HOME`s of the same build run at once with distinct unit names and socket paths. A fingerprinted sentinel real home is unchanged. In a distro without systemd, the `setsid` path passes the same instance checks.
- **Verify:** integration (needs user systemd), plus wsl (automatable) with and without systemd
- **Test:** `crates/zookeepr/tests/launch_systemd.rs::systemd_service_env_and_unit_isolated`; `crates/zookeepr-proto/tests/fast_layout.rs::isolated_layout_table`; `crates/zookeepr-testkit/tests/int_isolation.rs::same_basename_homes_map_to_distinct_instances`; `crates/zookeepr-testkit/tests/journeys/e2e_17.rs::e2e_17_isolation`; `crates/zookeepr/tests/launch_systemd.rs::the_setsid_path_passes_the_same_instance_checks`
- **Source:** D10, D52; ROADMAP S5 gate; RA-F4; RA-F11
- **Milestone:** M0

#### AC-WSL-14 · S5 verdict
- **Statement:** `docs/spikes/d-wsl.md` gives PASS or FAIL with numbers for AC-WSL-01 to AC-WSL-13 and names the launcher and adapter used. It records any fallback (fixed script, `setsid` instead of `systemd-run`, profiled pump) together with its full rerun. If a headless keeper is impossible, it records the user's sign-off for shipping `persistence:"degraded"`.
- **Verify:** manual (report review)
- **Test:** checklist `docs/spikes/d-wsl.md`
- **Source:** ROADMAP S5 gate and fail actions; RS-F12
- **Milestone:** M0

### M0 spike S6: `uds_windows` (Windows host transport)

#### AC-WSL-15 · Concurrent read and write on one AF_UNIX socket
- **Statement:** On Windows, one reader thread and one writer thread on the same `uds_windows` stream echo 1 GiB of random bytes through a server, with 0 differing bytes and no deadlock (completes within 120 s), with Defender real-time protection on.
- **Verify:** windows
- **Test:** `crates/zookeepr/tests/uds_windows.rs::two_thread_echo_1gib`
- **Source:** D45; ROADMAP S6 gate
- **Milestone:** M0

#### AC-WSL-16 · Socket path stays within 106 encoded bytes
- **Statement:** Two parts. (a) Platform-default resolution (`%LOCALAPPDATA%\zookeepr\run\core.sock`) is a unit test with **injected platform facts**: for the non-ASCII profile `C:\Users\Zoë-Δοκιμή\AppData\Local` the resolved path's UTF-8 length is ≤ 106 bytes (106 bytes plus the terminating NUL), and a resolved path of ≥ 107 bytes fails at resolution with an error naming the path and its byte length; it is never truncated. (b) The real bind runs in isolated mode under the temporary root: a socket in `<h>/run` whose directory name contains the same non-ASCII characters (path length ≤ 106 bytes) binds and accepts a connection. The real `%LOCALAPPDATA%` is never read or bound. The S6 report documents the longest supported `%LOCALAPPDATA%`.
- **Verify:** unit (layout, injected facts), windows (bind under temp root)
- **Test:** `crates/zookeepr-proto/tests/fast_layout.rs::socket_path_byte_limit`, `crates/zookeepr/tests/uds_windows.rs::non_ascii_profile_binds`
- **Source:** D45; ROADMAP S6 gate; RA-F22; shared contract (socket path length)
- **Milestone:** M0

#### AC-WSL-17 · Run dir and socket are user-only
- **Statement:** In isolated mode the daemon creates `<h>/run` and `core.sock` under the temporary root. `<h>/run` has a protected DACL with explicit ACEs for the current user only, and `core.sock` grants the current user only, explicitly or inherited from `<h>/run`.
- **Verify:** security (windows)
- **Test:** `crates/zookeepr/tests/core_windows.rs::core_serve_status_and_a_terminal_over_the_socket`
- **Source:** D45; ROADMAP S6 gate; PLAN §Security
- **Milestone:** M0

#### AC-WSL-18 · A second local user is denied
- **Statement:** A second standard local user (created by the test on the CI runner) tries to connect to the first user's `core.sock` and gets an access-denied error. The daemon logs no accepted connection from that user.
- **Verify:** security (windows, automatable on the runner)
- **Test:** `ci/second-user-socket.ps1`, run by `.github/workflows/e2e-nightly.yml::e2e-windows-full/second-user-socket`
- **Source:** D45; ROADMAP S6 gate
- **Milestone:** M0

#### AC-WSL-19 · S6 verdict
- **Statement:** `docs/spikes/e-uds.md` gives PASS or FAIL for AC-WSL-15 to AC-WSL-18. If `uds_windows` failed, the named-pipe fallback (overlapped I/O) reran all four with results recorded.
- **Verify:** manual (report review)
- **Test:** checklist `docs/spikes/e-uds.md`
- **Source:** ROADMAP S6 gate and fallback
- **Milestone:** M0

### Discovery (D37, WSL part)

#### AC-WSL-20 · Registry discovery lists user distros and spawns nothing
- **Statement:** The injected `HKCU\…\Lxss` has subkeys GUID1 (`Ubuntu`, Version 2, the `DefaultDistribution`), GUID2 (`docker-desktop`), GUID3 (`docker-desktop-data`), GUID4 (`Debian`) and GUID5 (`my-docker-desktop`). Discovery returns `wsl:Ubuntu` (default, GUID1), `wsl:Debian` and `wsl:my-docker-desktop`, each with its GUID. The spawn recorder shows 0 processes started.
- **Verify:** unit
- **Test:** `crates/zookeepr-app/src/wsl.rs::tests::registry_lists_user_distros_filters_docker_desktop`
- **Source:** D37; PLAN §WSL deploy, connect, keepalive; ROADMAP M1.W1
- **Milestone:** M1

#### AC-WSL-21 · Discovery never boots a stopped distro
- **Statement:** On a Windows host where distro `D` is stopped, start `zookeepr-app`, let discovery run, and open the environment list. Before and after, `wsl.exe -l --running -q` does not list `D`, and 60 s later it still does not.
- **Verify:** wsl (automatable)
- **Test:** `crates/zookeepr-testkit/tests/wsl/e2e_20.rs::e2e_20_deploy_bridge_full` (partly: see ci/test-pointer-allow.txt)
- **Source:** D37; ROADMAP M1.W1, M1.U17
- **Milestone:** M1

#### AC-WSL-22 · Hidden environments
- **Statement:** With `[environments] hidden = ["wsl:Debian"]`, discovery's visible list from the AC-WSL-20 registry is `wsl:Ubuntu` and `wsl:my-docker-desktop`. Removing the entry shows `wsl:Debian` again. `docker-desktop*` stays hidden even when `hidden = []`.
- **Verify:** unit
- **Test:** `crates/zookeepr-app/src/wsl.rs::tests::config_hidden_envs`
- **Source:** D37; PLAN §`config.toml` (`[environments]`)
- **Milestone:** M1

#### AC-WSL-23 · No WSL installed means no environments and no installer
- **Statement:** With no `Lxss` key and no WSL service present (injected), discovery returns 0 WSL environments and the spawn recorder shows 0 `wsl.exe` invocations.
- **Verify:** unit
- **Test:** `crates/zookeepr-app/src/wsl.rs::tests::wsl_absent_no_spawn`
- **Source:** D37; PLAN Risks #20; research terminal-core §E
- **Milestone:** M1

#### AC-WSL-24 · `wsl.exe -l -q` fallback decodes UTF-16LE and UTF-8 the same
- **Statement:** When the `Lxss` key cannot be enumerated but the WSL service exists, discovery runs `wsl.exe -l -q` with `WSL_UTF8=1`, `CREATE_NO_WINDOW` and a 5 s timeout. The outputs `Ubuntü-22.04\r\nDebian\r\n` in UTF-16LE with BOM, UTF-16LE without BOM, and UTF-8 all decode to `["Ubuntü-22.04","Debian"]`, with no stray NULs or `\r`. A timeout yields 0 environments and a logged error.
- **Verify:** unit
- **Test:** `crates/zookeepr-app/src/wsl.rs::tests::fallback_decodes_utf16_and_utf8`
- **Source:** D37; PLAN §WSL deploy, connect, keepalive
- **Milestone:** M1

#### AC-WSL-25 · Running state is checked only at start and when the chooser opens
- **Statement:** Over 10 min of injected time with no user action after app start and no registration changing, the spawn recorder shows exactly 1 `wsl.exe -l --running -q` (at start). Each opening of the step that adds a distro (AC-RAIL-29) adds exactly 1. (A distro registered meanwhile is not asked about, AC-RAIL-23.)
- **Verify:** unit
- **Test:** `crates/zookeepr-app/src/wsl.rs::tests::running_state_never_polled`
- **Source:** D37; PLAN §WSL deploy, connect, keepalive
- **Milestone:** M1

#### AC-WSL-59 · Readings while the app runs list installed distros only
- **Statement:** The injected `Lxss` has a registration with `State` 3 (installing), one with `State` 4 (uninstalling), `docker-desktop`, `Fresh` with `State` 1 and `RunOOBE` 1, and `Old` without `State`. A reading lists `Fresh` (in its first-run setup) and `Old`, with their GUIDs; app-start discovery lists the same two. The spawn recorder shows 0 processes. An unreadable key gives no reading, never an empty one.
- **Verify:** unit
- **Test:** `crates/zookeepr-app/src/wsl.rs::tests::readings_list_installed_registrations_only`
- **Source:** D37; DECISIONS 2026-12-22 (distros while the app runs)
- **Milestone:** M5

### Deploy in the product (D54)

#### AC-WSL-26 · A second start does not redeploy
- **Statement:** After a successful connect, a second app start (and a reconnect) with the binary and link in place runs only the `check` call, which prints `ok`: 0 deploy invocations, 0 binary bytes piped.
- **Verify:** integration (secondary: wsl, automatable)
- **Test:** `crates/zookeepr-app/tests/int_wsl_deploy.rs::second_start_no_redeploy`; `crates/zookeepr-app/tests/int_wsl_deploy.rs::fresh_empty_home`; `crates/zookeepr-app/src/vm/deploy.rs::check_then_deploy_then_bridge` (partly: see ci/test-pointer-allow.txt)
- **Source:** D54; ROADMAP M1.W2
- **Milestone:** M1

#### AC-WSL-27 · Deploy location rules
- **Statement:** Without `ZOOKEEPR_HOME`, the deploy root is `$HOME/.local/share/zookeepr`. With `XDG_CACHE_HOME=$HOME/.cache-x` set and `/mnt/c` present, no file is created under `/mnt/`, `$HOME/.cache`, `$XDG_CACHE_HOME` or `/tmp`. The shell-integration scripts (AC-SHELL-11) also live under the versioned dir.
- **Verify:** unit (path resolution), integration (fs observation)
- **Test:** `crates/zookeepr-proto/tests/fast_layout.rs::default_layout_per_os`; `crates/zookeepr-app/tests/int_wsl_deploy.rs::fresh_empty_home`; `crates/zookeepr/tests/shell_integration.rs::scripts_in_versioned_dir_rc_untouched` (partly: see ci/test-pointer-allow.txt)
- **Source:** D54; PLAN §Paths
- **Milestone:** M1

#### AC-WSL-28 · Concurrent deploys of the same version both succeed
- **Statement:** Two deploy scripts for the same `<ver>-<hash8>` run concurrently with full input. Both exit 0, the final binary has SHA-256 `S`, `bin/zookeepr` points at it, and no `.z.*` or `zookeepr.tmp` file remains.
- **Verify:** integration
- **Test:** `crates/zookeepr-app/tests/int_wsl_deploy.rs::concurrent_deploys_converge`
- **Source:** D54; shared contract (concurrent spawns)
- **Milestone:** M1

#### AC-WSL-29 · A failed deploy leaves no partial state and fails visibly
- **Statement:** With `$HOME/.local/share` made read-only (mode 0555), deploy exits non-zero and creates no file under the deploy root. The environment's connection state becomes failed, with the script's stderr in the app log under `bridge[<distro>]` or `deploy[<distro>]`, within the 45 s connect deadline. It does not stay "starting".
- **Verify:** integration (secondary: wsl, manual per M5.X4)
- **Test:** `crates/zookeepr-app/tests/int_wsl_deploy.rs::readonly_home_fails_clean` (partly: see ci/test-pointer-allow.txt)
- **Source:** D54; ROADMAP M5.X4 ("deploy failure shown on the environment")
- **Milestone:** M1

#### AC-WSL-30 · Old versioned dirs are garbage-collected
- **Statement:** With versioned dirs `v1` to `v4` (`v4` current, `v2` in use by a running daemon whose pid is alive), GC leaves `v2`, `v3` and `v4` and removes `v1`. `bin/zookeepr` still points into `v4`.
- **Verify:** integration
- **Test:** `crates/zookeepr/src/ipc/launch/versions.rs::tests::gc_keeps_newest_two_and_in_use`
- **Source:** D54; PLAN §WSL deploy (GC keeps the newest two dirs not in use); ROADMAP M1.W2
- **Milestone:** M1

#### AC-WSL-31 · Isolated instances map to a per-path WSL root
- **Statement:** Windows-side `ZOOKEEPR_HOME=C:\a\.dev-home` maps to the WSL root `$HOME/.zookeepr-home/<h1>/`, and `C:\b\.dev-home` maps to a different `<h2>`. `C:\a\.dev-home\` and `C:/a/.dev-home` both map to `<h1>`. Deploy, bridge and keeper argv all carry the same `ZOOKEEPR_HOME=$HOME/.zookeepr-home/<h1>` (spawn recorder). After a full deploy, connect and terminal run, the real `$HOME/.local/share/zookeepr` fingerprint is unchanged.
- **Verify:** unit (mapping), wsl (automatable)
- **Test:** `crates/zookeepr-proto/tests/fast_layout.rs::wsl_instance_root_full_path_hash`; `crates/zookeepr-app/tests/int_wsl_deploy.rs::isolated_instance_roots`; `crates/zookeepr-app/src/vm/deploy.rs::bridge_execs_the_versioned_binary_with_the_isolated_home`; `crates/zookeepr/tests/wsl_keepalive.rs::daemon_launches_one_detached_keeper`; `crates/zookeepr-testkit/tests/int_isolation.rs::sentinel_home_untouched_by_daemon_cli_and_deploy`
- **Source:** D52, D54; PLAN §WSL deploy step 5; RA-F18; RS-F17
- **Milestone:** M1

### `core connect` bridge

#### AC-WSL-32 · Bridge argv is an exec of an absolute path
- **Statement:** For `wsl:Ubuntü`, the app spawns exactly `wsl.exe -d Ubuntü --exec <absolute versioned bin> core connect`; in isolated mode it is `wsl.exe -d Ubuntü --exec env ZOOKEEPR_HOME=<root> <bin> core connect`. The argv contains no `sh`, `-c`, `--cd` or `$`. The process is created with `CREATE_NO_WINDOW` and placed in the app's bridge job. The distro name is passed byte-exact.
- **Verify:** unit (spawn recorder)
- **Test:** `crates/zookeepr-app/src/conn/launch.rs::wsl_launch_execs_the_deployed_core`; `crates/zookeepr-app/src/vm/deploy.rs::bridge_execs_the_versioned_binary_with_the_isolated_home` (partly: see ci/test-pointer-allow.txt)
- **Source:** D7, D14; PLAN §WSL deploy step 3
- **Milestone:** M1

#### AC-WSL-33 · Either side's EOF ends the bridge
- **Statement:** (a) When the app closes the bridge's stdin, the bridge exits within 1 s, and `core.status.app_attached` becomes false. (b) When the daemon closes the socket, the bridge closes stdout and exits within 1 s. (c) When the app process is killed, the bridge exits within 1 s, the daemon's counted clients drop to 0, and with 0 terminals the daemon idle-exits at 60 s of injected time.
- **Verify:** integration (native bridge on Linux), secondary wsl (automatable)
- **Test:** `crates/zookeepr/tests/bridge.rs::eof_either_side_exits`, `crates/zookeepr/tests/bridge.rs::app_death_allows_idle_exit`, `crates/zookeepr/tests/bridge_eof.rs::eof_either_side_ends_bridge`
- **Source:** D7, D46 (bridge EOF), D10; PLAN §Attach (bridge EOF semantics); RA-F20
- **Milestone:** M1

#### AC-WSL-34 · The bridge relays bytes verbatim
- **Statement:** 64 MiB of random bytes, including byte sequences that are not valid frames, pass through the bridge in each direction unchanged. A bridge built with protocol N+1 relays a protocol-N daemon's `welcome` byte-for-byte, so the handshake stays end-to-end.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/bridge.rs::verbatim_relay_any_version`
- **Source:** D7, D11; PLAN §WSL deploy step 3
- **Milestone:** M1

#### AC-WSL-35 · Bridge errors are one JSON line plus exit 3
- **Statement:** When the daemon cannot be reached or autostarted (state dir not writable), `zookeepr core connect` writes exactly one line to stderr that parses as JSON with string fields `code` (`unavailable`) and `message`, writes nothing to stdout, and exits 3.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/bridge.rs::error_one_json_line_exit_3`
- **Source:** D43 (exit 3 = transport), D7; ROADMAP M1.W3
- **Milestone:** M1

#### AC-WSL-36 · The app waits 45 s for `welcome`
- **Statement:** With a fake bridge that never answers, the environment stays "starting" until 45 s of injected time. At 45 s the bridge process is killed and the environment state becomes failed. A `welcome` at 44.9 s connects normally.
- **Verify:** unit (injected clock)
- **Test:** `crates/zookeepr-app/src/vm/conn_state/tests.rs::phase_is_starting_until_welcome_or_deadline`; `crates/zookeepr-app/src/vm/conn_state/tests.rs::no_welcome_within_45s_ends_attempt`; `crates/zookeepr-app/src/conn/env/tests.rs::no_welcome_within_45s_ends_attempt` (partly: see ci/test-pointer-allow.txt)
- **Source:** D7; PLAN §Autostart, locks, idle exit; ROADMAP M1.W3
- **Milestone:** M1

### Keeper (daemon-owned)

#### AC-WSL-37 · The daemon launches exactly one detached keeper, however it was started
- **Statement:** A WSL daemon (Linux test with the fake interop launcher; `WSL_DISTRO_NAME=Test`) started by `core connect` and, separately, by a CLI autostart launches exactly 1 keeper per daemon start. The argv is `<wsl.exe> -d Test --exec <bin> core keepalive`, or for an isolated instance `<wsl.exe> -d Test --exec env ZOOKEEPR_HOME=<h> <bin> core keepalive` (D52, PLAN §WSL step 5), where `<wsl.exe>` is `C:\Windows\System32\wsl.exe` under the probed automount root (not a hard-coded `/mnt/c`), and the launch environment has `WSL_INTEROP=/run/WSL/1_interop` whatever the daemon inherited. The keeper's session id differs from both the daemon's and the starting CLI shell's. The keeper connects with `client:"keepalive"`. After the starting shell exits, the keeper is still alive.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/wsl_keepalive.rs::daemon_launches_one_detached_keeper`
- **Source:** D7; PLAN §WSL deploy step 4; ROADMAP M1.W4; RA-F8; RS-F2
- **Milestone:** M1

#### AC-WSL-38 · Durable only after the keeper is connected
- **Statement:** With the keeper's connect delayed (fake launcher holds it), `terminal.new` returns `persistence:"degraded"` and `core.status` returns `persistence:"degraded"`. After the keeper's `hello` is accepted, the next `terminal.new` returns `persistence:"durable"` and `core.status` follows.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/wsl_keepalive.rs::durable_only_after_keeper`
- **Source:** D7; PLAN §WSL deploy step 4
- **Milestone:** M1

#### AC-WSL-39 · No interop means degraded everywhere
- **Statement:** With interop unavailable (`WSL_INTEROP` unset: the daemon launches nothing; separately, the fake launcher returning `ENOENT`, and a launched keeper that never connects within 30 s), `welcome.persistence`, `core.status.persistence` and the `persistence` field of a `terminal.new` result are all `"degraded"`. The calls still succeed. The `agent.spawn` (M3) and `worktree.create` (M2) results are covered by AC-WSL-58.
- **Verify:** integration (secondary: wsl, automatable, with interop disabled in `/etc/wsl.conf`)
- **Test:** `crates/zookeepr/tests/wsl_keepalive.rs::no_interop_degraded_everywhere`
- **Source:** D7; PLAN §WSL deploy step 4, §From WSL and with the window closed
- **Milestone:** M1

#### AC-WSL-40 · A second keeper is refused
- **Statement:** While a keeper is connected, a second `core keepalive` receives `{"refused":{"code":"already",…}}` and exits 3. `already` is a code in the keeper **handshake** namespace (the `refused` frame of the keeper protocol), not a CLI/wire error code; it never appears in the canonical error list. The first keeper stays connected and persistence stays `durable`.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/wsl_keepalive.rs::second_keeper_refused`
- **Source:** D7; PLAN §WSL deploy step 4
- **Milestone:** M1

#### AC-WSL-41 · A lost keeper is relaunched with backoff
- **Statement:** Killing the keeper while the daemon lives flips `core.status.persistence` to `"degraded"`. A new keeper is launched and persistence returns to `"durable"`. When every relaunch fails, consecutive attempts are ≥ 1 s apart and the gaps never shrink, measured in injected time. (The 1 s floor is derived: PLAN says "with backoff" and gives no schedule.) None is launched while the system says that it stops (agent, 2026-12-26).
- **Verify:** integration (injected clock)
- **Test:** `crates/zookeepr/tests/wsl_keepalive.rs::keeper_relaunch_backoff`, `…::no_keeper_boots_a_distro_that_stops`
- **Source:** D7; PLAN §WSL deploy step 4; PLAN Risks #5a
- **Milestone:** M1

#### AC-WSL-42 · The keeper ends with the daemon and is not a client
- **Statement:** With only the keeper connected and 0 terminals, the daemon idle-exits at 60 s of injected time (not earlier, not later than 60 s + 1 tick), and the keeper exits within 1 s of the daemon's EOF. After `core stop`, the keeper also exits within 1 s.
- **Verify:** integration (injected clock)
- **Test:** `crates/zookeepr/tests/wsl_keepalive.rs::keeper_not_counted_and_exits_on_eof`
- **Source:** D7, D10; PLAN §Autostart, locks, idle exit
- **Milestone:** M1

#### AC-WSL-43 · The app never launches a keeper
- **Statement:** During an app session that connects to `wsl:Test`, opens 2 terminals, hides to tray and quits, the app's spawn recorder shows 0 argv containing `core keepalive`.
- **Verify:** unit (app spawn recorder)
- **Test:** `crates/zookeepr-app/tests/wsl_connect.rs::app_never_spawns_keeper`
- **Source:** D7 ("the keepalive is the daemon's job, not the app's")
- **Milestone:** M1

#### AC-WSL-44 · Bridge and keeper stay small and quiet
- **Statement:** With 4 quiet terminals, the in-distro `core connect` and `core keepalive` processes each have RSS ≤ 5 MB and ≤ 0.1 observed wakeups/s over 3 × 60 s. Measured `wsl.exe` processes are reported separately. Recorded in `docs/perf.md`.
- **Verify:** perf (wsl, automatable)
- **Test:** `crates/zookeepr/benches/idle_processes.rs::bridge_keeper_rss_and_wakeups`
- **Source:** D7, D15; PLAN §Performance budgets (Bridge / keeper RSS, idle wakeups)
- **Milestone:** M5

#### AC-WSL-45 · A headless CLI-started WSL agent survives (product)
- **Statement:** Manual, with the app closed:
  1. `wsl --shutdown`.
  2. In a standalone WSL shell, `~/.local/share/zookeepr/bin/zookeepr agent spawn claude --cwd .` returns `ok:true` with `persistence:"durable"`.
  3. Note `result.terminal.id`.
  4. Close every WSL window and wait ≥ 3 min.
  5. `wsl.exe -l --running -q` lists the distro.
  6. Open `zookeepr-app`: that terminal id is present and running, and `zookeepr terminal list` in a new WSL shell shows the same id `running:true`.
- **Verify:** wsl (manual)
- **Test:** checklist `docs/checklists/release-evidence.md#headless-agent-spawn`
- **Source:** D7, D41; ROADMAP M3 exit, M5.X4
- **Milestone:** M3

### Environment probe and paths

#### AC-WSL-46 · One environment probe per daemon start
- **Statement:** A daemon start runs exactly 1 login-shell probe, which yields home, shell, login `PATH` and automount root (for bash, zsh and fish an interactive login run, plus one plain login run only when that one gives no `PATH`, AC-AGENT-47). After 200 `core.status` calls, 5 `terminal.new` calls and 10 min of injected time, the spawn recorder still shows 1 login-shell probe.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/env_probe.rs::single_probe_per_start`
- **Source:** PLAN §Detaching per OS (no env capture on hot paths); ROADMAP M1.W6; OA-D13
- **Milestone:** M1

#### AC-WSL-47 · Automount root comes from `/etc/wsl.conf`
- **Statement:** For an injected `/etc/wsl.conf` with `[automount]\nroot = /win/`, the probe reports `/win/`, and `C:\x\y` maps to `/win/c/x/y`. With no `root` key, the root is `/mnt/` and `C:\x` maps to `/mnt/c/x`.
- **Verify:** unit
- **Test:** `crates/zookeepr/tests/fast_env.rs::wsl_conf_variants`; `crates/zookeepr-app/src/wsl_tests.rs::custom_automount_root_drives`; `crates/zookeepr-app/src/wsl_tests.rs::linux_drive_round_trip` (partly: see ci/test-pointer-allow.txt)
- **Source:** PLAN §Paths, ROADMAP M1.W5/W6; research terminal-core
- **Milestone:** M1

#### AC-WSL-48 · UNC paths map to the distro and a Linux path without spawning
- **Statement:** `\\wsl.localhost\Ubuntu\home\u\app`, `\\wsl$\Ubuntu\home\u\app`, `\\?\UNC\wsl.localhost\Ubuntu\home\u\app` and `\\?\UNC\wsl$\Ubuntu\home\u\app` each map to (`wsl:Ubuntu`, `/home/u/app`). `\\wsl.localhost\Ubuntu\home\u\проект x` maps to `/home/u/проект x`. 0 processes are spawned.
- **Verify:** unit
- **Test:** `crates/zookeepr-app/src/wsl.rs::tests::unc_to_guest_path`
- **Source:** D53 (Linux paths for WSL), D32; ROADMAP M1.W5; research projects-worktrees (Herdr `guest_path`)
- **Milestone:** M1

#### AC-WSL-49 · Linux and drive paths map to Windows paths
- **Statement:** For distro `Ubuntu` with automount root `/mnt/`: `/home/u/a b/проект` → `\\wsl.localhost\Ubuntu\home\u\a b\проект`, `/mnt/c/Users/u` → `C:\Users\u`, and `C:\x\y` → `/mnt/c/x/y`. Each round trip gives back the input.
- **Verify:** unit
- **Test:** `crates/zookeepr-app/src/wsl.rs::tests::linux_drive_round_trip`
- **Source:** ROADMAP M1.W5; research terminal-core §path rules
- **Milestone:** M1

#### AC-WSL-50 · Unsafe paths are refused
- **Statement:** Converting a Linux path with a `..` component, a component ending in `.` or a space, or a backslash inside a component returns an error and produces no path.
- **Verify:** unit
- **Test:** `crates/zookeepr-app/src/wsl.rs::tests::refuses_dotdot_trailing_dot_space_backslash`
- **Source:** ROADMAP M1.W5 ("refusal rules"); research terminal-core (Herdr `wsl.rs:648-673`)
- **Milestone:** M1

#### AC-WSL-51 · WSL state stores Linux paths only
- **Statement:** A WSL daemon (`ZOOKEEPR_ENV=wsl:Test`), after `project.add {path:"<tmp>/app", folder:true}` and a terminal there, writes `workspace.json` in which `root`, `start_cwd` and `last_cwd` are absolute Linux paths. No string value in the file starts with `\\` or matches `^[A-Za-z]:\\`.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/fast_model.rs::workspace_json_linux_paths_only`
- **Source:** D53; PLAN §Paths
- **Milestone:** M1

#### AC-WSL-52 · Never Windows git on `\\wsl$` paths
- **Statement:** The native Windows daemon receives `project.add {path:"\\\\wsl.localhost\\Ubuntu\\home\\u\\app"}`, and separately the `\\wsl$\…` form. The request fails (CLI: `ok:false`, exit 1; error code `bad_request`, with a `hint` naming `wsl:Ubuntu`). (The code is derived: PLAN names no specific code for this case.) Across the whole Windows test suite, the spawn recorder shows 0 `git.exe` invocations whose argv or cwd contains `\\wsl.localhost\`, `\\wsl$\` or `\\?\UNC\wsl`.
- **Verify:** windows
- **Test:** `crates/zookeepr/tests/git_windows.rs::native_refuses_wsl_unc_paths` (partly: see ci/test-pointer-allow.txt)
- **Source:** D32, D43 (own environment only); PLAN §Git command table
- **Milestone:** M2

### Boot rule after reboot (D42)

#### AC-WSL-53 · Only distros with live agents, plus the selected one, are booted
- **Statement:** At app start, of distros that the user added (AC-RAIL-30; no other is ever connected), cached snapshots say `Ubuntu` `had_live_agents:true`, `Debian` `false`, `Arch` `false` and `Fedora` has no snapshot. All are stopped. With `ui.json` `selected_env:"wsl:Arch"`, the connect set is {`wsl:Ubuntu`, `wsl:Arch`}. With `selected_env:"native"` it is {`wsl:Ubuntu`}. Over 10 min of injected time with no user action, the spawn recorder shows 0 `wsl.exe` argv containing `-d Debian` or `-d Fedora`, and 0 file accesses under `\\wsl.localhost\Debian` or `\\wsl$\Debian`. This holds for both normal start and background (start-at-login, tray-only) start.
- **Verify:** unit
- **Test:** `crates/zookeepr-app/tests/wsl_boot_policy.rs::boots_live_agent_distros_and_selected_only`
- **Source:** D42, D12, D37; PLAN §Tray and login lifecycle; ROADMAP M3.A13
- **Milestone:** M3

#### AC-WSL-54 · The snapshot carries the live-agent flag
- **Statement:** When the app saves `envs/wsl-<hash8>.json` while that environment has ≥ 1 agent terminal with `running:true`, the file contains `"had_live_agents": true`, `"env": "wsl:Ubuntu"` and the GUID. After every agent there has exited, the next save writes `false`. The filename contains no `:`.
- **Verify:** unit
- **Test:** `crates/zookeepr-app/tests/wsl_boot_policy.rs::snapshot_live_agent_flag`
- **Source:** D42, D9; PLAN §State shapes; RS-F3
- **Milestone:** M3

#### AC-WSL-55 · Daemons never register for autostart
- **Statement:** After deploy, connect, terminals, idle exit and `core stop` in every environment, the following all hold. No file matching `*zookeepr*` exists under `~/.config/systemd/user/` (native Linux and WSL). `systemctl --user list-unit-files 'zookeepr*'` lists no enabled unit. The `[boot] command` in `/etc/wsl.conf` is unchanged. On Windows, no `HKCU\…\Run` value and no Task Scheduler task references `zookeepr.exe`; only a `zookeepr-app.exe` Run value exists, and only when `app.start_at_login = true`.
- **Verify:** integration (secondary: windows)
- **Test:** `crates/zookeepr-app/tests/autostart_windows.rs::only_app_run_entry`; `crates/zookeepr/tests/launch_systemd.rs::no_persistent_unit_registered`
- **Source:** D42, D12
- **Milestone:** M3

#### AC-WSL-56 · After a reboot, agents come back without opening the window
- **Statement:** Manual:
  1. With `app.start_at_login = true`, start a Claude agent in `wsl:Ubuntu` and a shell tab in `wsl:Debian`.
  2. Select `native` and reboot Windows.
  3. After login, within 2 min, `wsl.exe -l --running -q` lists `Ubuntu` and not `Debian`, and no zookeepr window is open.
  4. Opening the window from the tray shows the Ubuntu agent tab running a resume (`claude --resume <uuid>`).
- **Verify:** wsl (manual)
- **Test:** checklist `docs/checklists/release-evidence.md#reboot-boot-rule`
- **Source:** D42, D12, D41; ROADMAP M3 exit
- **Milestone:** M3

#### AC-WSL-57 · Release WSL checklist
- **Statement:** Manual, per release. Fresh-distro deploy passes AC-WSL-01. Installing build N+1 over N redeploys into a new `<ver>-<hash8>` and updates `bin/zookeepr`. Two distros are connected at once with separate daemons and separate `envs/wsl-<hash8>.json`. A deploy failure (read-only home) is shown on that environment. AC-WSL-45 passes.
- **Verify:** wsl (manual)
- **Test:** checklist `docs/checklists/release-evidence.md#release`
- **Source:** D54, D7, D42; ROADMAP M5.X4, M5 exit
- **Milestone:** M5

#### AC-WSL-58 · No interop degrades agent and worktree results
- **Statement:** With the interop launcher failing as in AC-WSL-39, the `persistence` field of `worktree.create` (M2) and `agent.spawn` (M3) results is `"degraded"`, and both calls succeed (CLI exit 0 where the CLI verb exists). Split from AC-WSL-39 so the M1 criterion needs no later feature.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/wsl_keepalive.rs::no_interop_degraded_agent_worktree`
- **Source:** D7; PLAN §WSL deploy step 4, §From WSL and with the window closed
- **Milestone:** M3

#### AC-WSL-60 · A Windows program started in a WSL terminal outlives the app
- **Statement:** What starts a core or a PTY holder detached in a distro gives it `WSL_INTEROP=/run/WSL/1_interop` when it has a `WSL_INTEROP` itself and that socket accepts a connection; terminals and what the core runs inherit it. With the socket missing or its server gone, the caller's own value stays. Without the variable (interop off, WSL1) none is set, and whether the core counts interop as available does not change. On WSL2, with a core started through the app's bridge (in the app's kill-on-close job) and `powershell.exe` running in a terminal, the app is killed: 5 s later the same `powershell.exe` runs. On WSL1 the program still ends with the app.
- **Verify:** unit; wsl (WSL2, automatable)
- **Test:** `crates/zookeepr/src/ipc/launch/detach_tests.rs::a_terminals_windows_programs_start_outside_the_session_that_started_the_core`; `crates/zookeepr/src/ipc/launch/detach_tests.rs::the_inits_interop_server_is_found_through_systemds_link`; `crates/zookeepr-testkit/tests/wsl/e2e_21.rs::e2e_21_app_kill_wsl2_full`
- **Source:** D7, D10; DECISIONS 2026-12-24 (Windows programs of WSL terminals)
- **Milestone:** M5

#### AC-WSL-61 · `zookeepr` is a command in every terminal of the distro
- **Statement:** `check` and `deploy` link `~/.local/bin/zookeepr` to `~/.local/share/zookeepr/bin/zookeepr` and make the folder where it is missing. A file, a folder or a link of any other kind with that name, a dangling one too, stays as it is; nothing is linked beside a zookeepr installed in the distro itself or by an isolated instance; and a link that cannot be made fails no deploy. `install.ps1 -Uninstall`, with and without `-Purge`, takes this link away and nothing else of that name; one that leads to a zookeepr of the distro's own stays.
- **Verify:** integration (secondary: wsl, automatable)
- **Test:** `crates/zookeepr-app/tests/int_wsl_deploy.rs::every_terminal_finds_the_command`; `crates/zookeepr-app/tests/ssh_scripts.rs::an_uninstall_takes_the_command_out_of_a_distro`
- **Source:** user 2026-12-28; D54
- **Milestone:** M5

#### AC-WSL-62 · A shell that does not look for `zookeepr` is told once
- **Statement:** A core whose login shell's `PATH` has no folder with a `zookeepr`, while `~/.local/bin/zookeepr` is the app's link, says `command_hidden` in the `warnings` of `welcome`, `core.status` and the `core` event; without that link, or with a `zookeepr` anywhere on that `PATH`, it does not. For a distro and for a server the app then shows one notice (`copy.command_hidden`) when that environment is selected, once and never again; for this computer it shows none. No file of a shell is changed.
- **Verify:** unit; interact; integration
- **Test:** `crates/zookeepr/src/env/command.rs::tests::only_a_link_of_the_app_that_no_folder_offers_is_hidden`; `crates/zookeepr/src/core/info.rs::tests::a_command_no_shell_finds_is_a_warning_while_it_is_so`; `crates/zookeepr-app/tests/ui/command_notice.rs::a_shell_that_does_not_find_the_command_is_told_once`; `crates/zookeepr-app/tests/ssh_remove.rs::zookeepr_leaves_with_everything_it_brought_and_nothing_else`
- **Source:** user 2026-12-28; DECISIONS "`zookeepr` in every terminal"
- **Milestone:** M5

---

## SHELL

#### AC-SHELL-01 · bash integration emits OSC 7 and 133
- **Statement:** In a bash (≥ 4.4) terminal with integration on and a temp `HOME`: the first prompt emits `OSC 133;A` then `OSC 133;B`. `cd /tmp` produces a cwd event `/tmp` from OSC 7. `true` emits `133;C` then `133;D;0`. `false` emits `133;D;1`. The bash argv contains `--rcfile <versioned dir>/shell/zookeepr.bash`.
- **Verify:** integration (secondary: wsl, automatable)
- **Test:** `crates/zookeepr/tests/shell_integration.rs::bash_osc7_133`
- **Source:** D21; PLAN §Shell integration; ROADMAP M1 exit
- **Milestone:** M1

#### AC-SHELL-02 · zsh integration emits OSC 7 and 133
- **Statement:** As AC-SHELL-01 for zsh: the child env has `ZDOTDIR=<versioned dir>/shell/zsh`, the user's original `ZDOTDIR` (or its absence) is saved in `ZOOKEEPR_USER_ZDOTDIR`, and A/B/C/D and the OSC 7 cwd behave the same.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/shell_integration.rs::zsh_osc7_133`
- **Source:** D21; PLAN §Shell integration
- **Milestone:** M1

#### AC-SHELL-03 · fish integration emits OSC 7 and 133
- **Statement:** As AC-SHELL-01 for fish ≥ 3.1: `<core>/shell` is the first entry of `XDG_DATA_DIRS` (as in AC-SHELL-11), fish reads `<entry>/fish/vendor_conf.d/zookeepr.fish` from it, and that file produces A/B/C/D and the OSC 7 cwd.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/shell_integration.rs::fish_osc7_133`
- **Source:** D21; PLAN §Shell integration
- **Milestone:** M1

#### AC-SHELL-04 · pwsh and Windows PowerShell integration
- **Statement:** pwsh 7 (Linux and Windows) and Windows PowerShell 5.1 are started with `-NoLogo -NoExit -EncodedCommand <b64>`. Each prompt emits `133;A` before and `133;B` after the prompt text. `Set-Location $env:TEMP` produces a cwd event equal to `(Get-Location).Path`. A command emits C and D with its success code (`0` for `$true`, non-zero after `cmd /c exit 3`). This still works when the process is started with `PSExecutionPolicyPreference=Restricted`.
- **Verify:** windows (secondary: integration for pwsh on Linux)
- **Test:** `crates/zookeepr/tests/shell_integration.rs::pwsh_osc7_133`; `crates/zookeepr/src/env/shell_integration.rs::pwsh_gets_the_encoded_command`; `crates/zookeepr/src/env/shell_integration.rs::kind_by_file_name`; `crates/zookeepr/tests/fast_shell_spawn.rs::unix_shells_with_an_integration_are_rewritten_and_stay_login_shells`; `crates/zookeepr/tests/shell_integration.rs::pwsh_user_prompt_preserved` (partly: see ci/test-pointer-allow.txt)
- **Source:** D21, D24; PLAN §Shell integration
- **Milestone:** M1

#### AC-SHELL-05 · cmd reports its cwd with OSC 9;9
- **Statement:** A cmd terminal has `PROMPT` exactly `$e]133;A$e\$e]9;9;$P$e\$P$G$e]133;B$e\`. After `cd /d C:\Windows`, through the bundled ConPTY, the terminal's cwd event is `C:\Windows` and the visible prompt is `C:\Windows>`.
- **Verify:** windows
- **Test:** `crates/zookeepr/tests/shell_integration_windows.rs::cmd_prompt_osc_9_9` (partly: see ci/test-pointer-allow.txt)
- **Source:** D21; PLAN §Shell integration
- **Milestone:** M1

#### AC-SHELL-06 · Non-ASCII and space cwd from every integration script
- **Statement:** For bash, zsh, fish and pwsh, `cd` into `<tmp>/zk-ü 空 白` produces a cwd event exactly equal to that path. The scripts percent-encode it and AC-VT-15 decodes it.
- **Verify:** integration (secondary: windows for pwsh)
- **Test:** `crates/zookeepr/tests/shell_integration.rs::non_ascii_cwd_all_shells`
- **Source:** D21; shared contract (non-ASCII paths)
- **Milestone:** M1

#### AC-SHELL-07 · bash keeps the user's prompt hooks
- **Statement:** With a temp-`HOME` `.bashrc` that sets (a) `PROMPT_COMMAND='echo USERHOOK'` or (b) on bash ≥ 5.1, `PROMPT_COMMAND=('echo USERHOOK')`, plus `PS1='USERPS1$ '`: each prompt prints `USERHOOK` exactly once, shows `USERPS1$ `, and still emits OSC 7 and 133 A/B. The user's command runs first (ours is prepended, never overwrites).
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/shell_integration.rs::bash_user_prompt_command_preserved`
- **Source:** D21; PLAN §Shell integration; ROADMAP M1 exit
- **Milestone:** M1

#### AC-SHELL-08 · zsh keeps the user's ZDOTDIR and hooks
- **Statement:** With `ZDOTDIR=$HOME/zdot` in the daemon env and `$HOME/zdot/{.zshenv,.zprofile,.zshrc}` each printing a marker, `.zshrc` defining `precmd() { print USERHOOK }` and an `add-zsh-hook chpwd` handler: each user file's marker appears exactly once (login shell), `USERHOOK` prints at each prompt, the chpwd handler runs on `cd`, and `echo $ZDOTDIR` inside the shell prints `$HOME/zdot`. With no user `ZDOTDIR`, `echo ${+ZDOTDIR}` inside the shell prints `0` (our `.zshenv` unsets it again) and the `$HOME/.zshrc` marker appears exactly once.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/shell_integration.rs::zsh_user_zdotdir_and_hooks_preserved`
- **Source:** D21; PLAN §Shell integration
- **Milestone:** M1

#### AC-SHELL-09 · fish keeps the user's prompt and data dirs
- **Statement:** A user `~/.config/fish/config.fish` that defines `function fish_prompt; echo -n 'USERPROMPT> '; end` gives the prompt `USERPROMPT> ` with 133 A/B around it, and OSC 7 is emitted on `cd`. Inside the shell, `XDG_DATA_DIRS` still contains every entry the daemon env had, in the original order, after ours (`<core>/shell`; fish finds our script at `<entry>/fish/vendor_conf.d`).
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/shell_integration.rs::fish_user_prompt_preserved`
- **Source:** D21; PLAN §Shell integration
- **Milestone:** M1

#### AC-SHELL-10 · pwsh keeps the user's profile prompt
- **Statement:** A user profile (`$PROFILE.CurrentUserCurrentHost` under the temp home/`USERPROFILE`) that defines `function prompt { "USERPROMPT> " }` gives the visible prompt `USERPROMPT> `, wrapped by 133 A/B, and OSC 7 is still emitted on `Set-Location`. Our wrapper is applied after profiles load.
- **Verify:** windows (secondary: integration on Linux pwsh)
- **Test:** `crates/zookeepr/tests/shell_integration.rs::pwsh_user_prompt_preserved`
- **Source:** D21; PLAN §Shell integration
- **Milestone:** M1

#### AC-SHELL-11 · Scripts live in the versioned core dir, and user rc files are never edited
- **Statement:** After spawning bash, zsh, fish and pwsh once each and exiting them, the integration scripts exist under `<core>/<ver>-<hash8>/shell/` (`zookeepr.bash`, `zsh/.zshenv`, `fish/vendor_conf.d/zookeepr.fish`, pwsh script), byte-identical to the copies embedded in `zookeepr`. Nothing was written under `$HOME/.cache`, `$XDG_CACHE_HOME` or `/tmp` for them. The SHA-256 of every pre-existing file in the temp `HOME` is unchanged, and no rc file (`.bashrc`, `.bash_profile`, `.profile`, `.zshrc`, `.zshenv`, `.zprofile`, `config.fish`, pwsh profile) was created. Shell history files are exempt. In WSL the scripts sit under the deploy root's `core/<ver>-<hash8>/shell/`.
- **Verify:** integration (secondary: wsl, automatable)
- **Test:** `crates/zookeepr/tests/shell_integration.rs::scripts_in_versioned_dir_rc_untouched`
- **Source:** D21, D54; PLAN §Shell integration; ROADMAP M1.T12
- **Milestone:** M1

#### AC-SHELL-12 · bash login and non-login sourcing order
- **Statement:** Login bash: with `~/.bash_profile`, `~/.bash_login` and `~/.profile` each echoing a marker, only the `.bash_profile` marker appears, exactly once. With only `~/.profile` present, its marker appears exactly once. Non-login bash: the `~/.bashrc` marker appears exactly once and no profile marker appears.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/shell_integration.rs::bash_login_and_nonlogin_sourcing`
- **Source:** D21, D24; PLAN §Shell integration; ROADMAP M1.T11 (login vs non-login)
- **Milestone:** M1

#### AC-SHELL-13 · `ZOOKEEPR_BIN_DIR` stays first in `PATH` after rc files
- **Statement:** A user `.bash_profile` with `export PATH=/usr/bin:/bin` (and the equivalent in `.zprofile`, `config.fish` and the pwsh profile) still leaves the first `PATH` entry inside the shell equal to `$ZOOKEEPR_BIN_DIR`. `command -v zookeepr` (pwsh: `(Get-Command zookeepr).Source`) resolves inside `$ZOOKEEPR_BIN_DIR`.
- **Verify:** integration (secondary: windows)
- **Test:** `crates/zookeepr/tests/shell_integration.rs::bin_dir_reprepended_after_rc`
- **Source:** D21, D22; PLAN §Shell integration
- **Milestone:** M1

#### AC-SHELL-14 · Global opt-out
- **Statement:** After `core.settings` with `shell_integration:{enabled:false}`, a new bash terminal's argv has no `--rcfile`. zsh gets no `ZDOTDIR` override, fish no added `XDG_DATA_DIRS` entry, pwsh no `-EncodedCommand`, and cmd no zookeepr `PROMPT`. After `cd /tmp`, the PTY output contains no `ESC]7;` and no `ESC]133;` bytes. The terminal's cwd as returned by `terminal.list` is `/tmp`, via the on-demand `/proc` fallback (Linux).
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/shell_integration.rs::global_opt_out_no_injection`
- **Source:** D21 (one global switch); PLAN §`config.toml` (`[shell_integration]`); ROADMAP M1.T8, M1.T12
- **Milestone:** M1

#### AC-SHELL-15 · Per-environment opt-out
- **Statement:** Withdrawn (scope review): per-environment shell-integration opt-out (`disabled_envs`) is cut; the one global switch is AC-SHELL-14.
- **Verify:** —
- **Test:** —
- **Source:** DECISIONS §Scope review
- **Milestone:** —

#### AC-SHELL-16 · Shells without integration still start cleanly
- **Statement:** With `[shell] unix = "/bin/sh"` (dash or busybox sh), a new terminal starts `sh` as a login shell with no injected flags or files, reaches a prompt within 2 s, runs `echo ok`, and `core.log` contains no error for it. Its cwd is available through the `/proc` fallback.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/shell_integration.rs::unsupported_shell_plain_login`
- **Source:** D21 (integration only for bash, zsh, fish, pwsh, cmd), D24
- **Milestone:** M1

#### AC-SHELL-17 · pwsh console is UTF-8
- **Statement:** In a pwsh terminal on Windows, `[Console]::OutputEncoding.WebName` prints `utf-8`, and `Write-Output 'ü空'` arrives in the daemon VT as the UTF-8 bytes `C3 BC E7 A9 BA`.
- **Verify:** windows
- **Test:** `crates/zookeepr/tests/shell_integration_windows.rs::pwsh_utf8_console`
- **Source:** D21; PLAN §Shell integration
- **Milestone:** M1

### Terminal environment (D22)

#### AC-SHELL-18 · Required variables are set
- **Statement:** In a native Linux terminal created by `terminal.new`, `env` shows `TERM=xterm-256color`, `COLORTERM=truecolor`, `TERM_PROGRAM=zookeepr`, and `TERM_PROGRAM_VERSION` equal to the version `zookeepr --version` prints. It also shows `ZOOKEEPR_TERMINAL_ID` equal to the returned `t_…` id, `ZOOKEEPR_ENV=native`, `ZOOKEEPR_SOCKET` equal to the daemon's resolved socket (`core.status.paths`), and `ZOOKEEPR_BIN_DIR` equal to `<state>/terminal-bin`, which is also the first entry of `PATH`. `PI_FORCE_IMAGE_PROTOCOL=kitty`, `PI_KITTY_PLACEHOLDERS=1`, `PI_IMAGE_PROTOCOL=kitty` and `PI_NO_DESKTOP_NOTIFY=1` are set unless the daemon's environment has them. On Windows (pwsh `$env:…`) the same holds. In WSL, `ZOOKEEPR_ENV` is `wsl:<$WSL_DISTRO_NAME>`. None of `ZOOKEEPR_ROOT_PATH`, `ZOOKEEPR_WORKTREE_PATH` or `ZOOKEEPR_WORKTREE_NAME` is set, in a linked worktree or anywhere else (`zookeepr worktree current` is the way to ask).
- **Verify:** integration (secondary: windows; wsl, automatable)
- **Test:** `crates/zookeepr/tests/fast_spawn.rs::required_vars_set`
- **Source:** D22, D7; PLAN §Terminal environment; ROADMAP M1.T11
- **Milestone:** M1

#### AC-SHELL-19 · Stale terminal variables are stripped
- **Statement:** The daemon is launched with `TERM_PROGRAM=vscode`, `TERM_PROGRAM_VERSION=1.0`, `TMUX=/tmp/t,1,0`, `TMUX_PANE=%1`, `WT_SESSION=x`, `WT_PROFILE_ID=y`, `VTE_VERSION=7000`, `KITTY_WINDOW_ID=1`, `KITTY_PID=2`, `GHOSTTY_RESOURCES_DIR=/g` and `GHOSTTY_BIN_DIR=/h`. A new terminal's env contains no variable named `TMUX*`, `WT_SESSION`, `WT_PROFILE_ID`, `VTE_VERSION`, `KITTY_*` or `GHOSTTY_*`, and `TERM_PROGRAM`/`TERM_PROGRAM_VERSION` hold zookeepr's values. On Windows, a daemon started from inside Windows Terminal (`WT_SESSION` set) gives terminals without `WT_SESSION`, and `PSModulePath` is dropped too: inherited from a PowerShell 7 it keeps Windows PowerShell from its own modules, and each PowerShell builds its own when it is absent (agent decision 2026-12-22). The app removes it for its bridges, WSL included.
- **Verify:** integration (secondary: windows)
- **Test:** `crates/zookeepr/tests/fast_spawn.rs::stale_vars_stripped`
- **Source:** D22; PLAN §Terminal environment
- **Milestone:** M1

#### AC-SHELL-20 · In-terminal CLI reaches its own daemon in isolated mode
- **Statement:** With the daemon under a temp `ZOOKEEPR_HOME` (non-default socket path), a terminal running `zookeepr status` prints `{"ok":true,…}` whose `result.caller.terminal` equals `$ZOOKEEPR_TERMINAL_ID` and whose `result.core.pid` equals the daemon's pid. Exit code is 0.
- **Verify:** e2e
- **Test:** `crates/zookeepr/tests/cli_status.rs::in_terminal_cli_hits_own_daemon`
- **Source:** D22, D43, D52; PLAN §Agent control CLI
- **Milestone:** M3

#### AC-SHELL-21 · Worktree variables use the environment's path syntax
- **Statement:** Withdrawn (scope review): `ZOOKEEPR_ROOT_PATH`, `ZOOKEEPR_WORKTREE_PATH` and `ZOOKEEPR_WORKTREE_NAME` are cut.
- **Verify:** —
- **Test:** —
- **Source:** DECISIONS §Scope review
- **Milestone:** —

#### AC-SHELL-22 · Terminal env is never persisted
- **Statement:** With `ZOOKEEPR_TEST_SECRET_SENTINEL=<uuid>` in the daemon's env, after spawning 3 terminals, `core stop`, and an autostart, no file under `ZOOKEEPR_HOME` contains `<uuid>`.
- **Verify:** security
- **Test:** `crates/zookeepr/tests/usage_e2e.rs::no_sentinel_reaches_a_file_or_a_reply`
- **Source:** D22; PLAN §Security ("terminal env is never persisted")
- **Milestone:** M1

### Default shells (D24)

#### AC-SHELL-23 · Windows default shell
- **Statement:** The shell resolver (injected file lookup) picks `pwsh.exe` when PowerShell 7 is found and `powershell.exe` when it is not. `[shell] windows = "C:\Windows\System32\cmd.exe"` picks cmd. On the windows-2025 runner (pwsh 7 installed), `terminal.new` with no argv starts a process whose image name is `pwsh.exe` and where `$PSVersionTable.PSVersion.Major` ≥ 7.
- **Verify:** unit (secondary: windows)
- **Test:** `crates/zookeepr/src/term/spawn.rs::tests::windows_default_pwsh7_then_windows_powershell`; `crates/zookeepr/src/term/spawn.rs::windows_default_pwsh7_then_windows_powershell` (partly: see ci/test-pointer-allow.txt)
- **Source:** D24; PLAN §Terminal environment; ROADMAP M1.T11
- **Milestone:** M1

#### AC-SHELL-24 · Unix default shell is the passwd login shell
- **Statement:** The resolver (injected passwd entry with shell `/usr/bin/zsh`, daemon env `SHELL=/bin/false`) picks `/usr/bin/zsh`. On a real system, `terminal.new` with no argv starts the shell named in field 7 of `getent passwd $(id -un)`, as a login shell (bash: `shopt -q login_shell` succeeds; otherwise `$0` starts with `-`). `[shell] unix = "/bin/sh"` overrides it.
- **Verify:** unit (secondary: integration)
- **Test:** `crates/zookeepr/src/term/spawn.rs::tests::unix_default_from_passwd_not_env`, `crates/zookeepr/tests/term_events.rs::default_unix_login_shell`
- **Source:** D24; PLAN §Terminal environment
- **Milestone:** M1

#### AC-SHELL-25 · A missing configured shell is a spawn error
- **Statement:** With `[shell] unix = "/nonexistent/zsh"` (or `windows = "C:\nope\pwsh.exe"`), `terminal.new` with no argv returns `err.code == "spawn_failed"`, and no running record is created. With an injected passwd entry naming a missing shell, the result is the same.
- **Verify:** integration (secondary: windows)
- **Test:** `crates/zookeepr/tests/fast_spawn.rs::missing_shell_spawn_failed`
- **Source:** D24; PLAN §Command table (`spawn_failed`)
- **Milestone:** M1

#### AC-SHELL-26 · zsh marks its first prompt under a theme that sets PS1
- **Statement:** With a temp-`HOME` `.zshrc` that adds a `precmd` hook after ours setting `PS1='THEME> '` (as Oh My Posh does), the first prompt still emits `133;A` before `THEME> ` (no `133;B` is required there), and every later prompt emits 133 A and B around it. A program that ends before the shell's first prompt (a resumed hand-typed agent, which then `exec`s the login shell) therefore sees its prompt return (AC-AGENT-48).
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/shell_integration.rs::zsh_first_prompt_marked_under_a_theme`
- **Source:** D21; Agent decisions (2026-12-20) "status of an agent that is gone"; Agent decisions (2026-12-21) "retest 5"
- **Milestone:** M3

#### AC-SHELL-27 · Tab completes the zookeepr command
- **Statement:** In our terminals `Tab` behind `zookeepr` completes its commands, options and fixed values in bash, zsh (with and without `compinit`), fish and PowerShell; where a name or a path of the user's is wanted the shell offers files. The integration script registers it and asks `zookeepr core complete` (hidden, reaches no core), which walks the grammar itself. What the user has set for `zookeepr` himself in bash and zsh stays, none of his files is written, and without shell integration there is no completion.
- **Verify:** integration; unit
- **Test:** `crates/zookeepr/tests/shell_integration.rs::bash_completes_the_command_line`; `crates/zookeepr/tests/shell_integration.rs::zsh_completes_the_command_line`; `crates/zookeepr/tests/shell_integration.rs::zsh_completes_without_its_completion_system`; `crates/zookeepr/tests/shell_integration.rs::fish_completes_the_command_line`; `crates/zookeepr/tests/shell_integration.rs::pwsh_completes_the_command_line`; `crates/zookeepr/src/cli/complete.rs`
- **Source:** DECISIONS "`Tab` completes zookeepr's commands (user, 2026-12-29)"
- **Milestone:** M5

---

## Coverage

| Decision / gate | Criteria | Not testable here (reason) |
|---|---|---|
| D7 (WSL daemon in distro, `core connect` bridge, daemon-owned keeper, headless start, degraded persistence) | AC-WSL-07, 08, 09, 10, 12, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 57, 58; AC-SHELL-18 | "UI shows it" (`⚠ not durable` and the degraded marker) is in `docs/ui/`. |
| D13 (two binaries, static musl `zookeepr` with static libghostty-vt, GUI subsystem app, `core` modes) | AC-VT-05, 08, 11; AC-WSL-33, 35, 37, 40 | The CLI *name* (`zookeepr`, not `zk`) is a packaging fact with no behaviour to test beyond every test invoking `zookeepr`. |
| D16 (Rust 1.100.1, libghostty-vt 1.1.0, Zig 0.17.x, `-Dcpu=baseline`, Windows link mode) | AC-VT-01, 02, 30, 06, 07, 08, 09, 10, 11, 29; AC-PTY-22 | The choice of the exact Zig patch and the Windows link mode is a process decision; it is checked by review of the S1/S2 reports and DECISIONS (AC-VT-07, AC-VT-09), not by a test. |
| D20 (own PTY module: rustix on Unix, ConPTY via `windows-sys`, bundled hash-pinned ConPTY, inbox fallback = degraded) | AC-PTY-01 – 30 | The ConPTY version choice is a process step (AC-PTY-03 checks the recorded pin and hash). |
| D21 (shell integration: OSC 7/133 for bash, zsh, fish, pwsh; cmd cwd prompt; preserved hooks; one global opt-out) | AC-SHELL-01 – 14, 16, 17 (AC-SHELL-15 withdrawn); AC-VT-15, 16 | — |
| D22 (terminal env vars, stripped vars) | AC-SHELL-13, 18, 19, 20, 22; AC-PTY-15 | AC-SHELL-21 withdrawn: the worktree path variables are cut. |
| D23 (scrollback 10,000 lines / 8 MiB in the daemon, pictures, 64 KiB read buffer, 4 MiB viewer repaint, memory-only scrollback) | AC-VT-06, 22, 23, 24, 27, 28, 31, 32; AC-PTY-36, 37 | Cursor blink and ligatures are fixed off with no config switch; rendering is covered in `docs/ui/`. The 64 KiB read buffer has no observable behaviour of its own; it is covered indirectly by the throughput criteria (AC-VT-06). |
| D24 (default shells) | AC-SHELL-04, 12, 16, 23, 24, 25 | — |
| D37, WSL part (all registered user distros except `docker-desktop*` are found, and added by the user: AC-RAIL-29 to 31; discovery never boots) | AC-WSL-20, 21, 22, 23, 24, 25, 59 | The plain-folder half of D37 belongs to the projects acceptance file. |
| D42 (boot only distros with live agents plus the selected one; daemons never autostart) | AC-WSL-53, 54, 55, 56 | The known headless limitation (an agent created while the app is closed only counts if the app saw it, PLAN §WSL deploy) is documented behaviour, not a criterion. |
| D54 (deploy path, lazy deploy over the pipe, mkdir both dirs, length + SHA-256 before publishing, temp cleanup, link always reconciled) | AC-WSL-01, 02, 03, 04, 05, 26, 27, 28, 29, 30, 31, 57; AC-SHELL-11 | — |
| S1 (libghostty-vt on Linux) | AC-VT-01, 02, 03, 04, 05, 06, 07 | The safe `zookeepr-vt` wrapper check (AC-VT-30) is M1, not an S1 gate. |
| S2 (libghostty-vt on Windows) | AC-VT-08, 09 | — |
| S4 (ConPTY) | AC-PTY-01, 02, 03 | — |
| S5 (WSL deploy, lifetime, detach) | AC-WSL-01 – 14 | The headless, launcher-matrix and VM-stop rows depend on real WSL idle timeouts and real launchers, so they are manual (AC-WSL-08, 10, 12). |
| S6 (`uds_windows`) | AC-WSL-15 – 19 | — |

Supporting decisions referenced but owned by other acceptance files: D8, D10, D11, D14, D15, D32, D43, D44, D45, D46, D52, D53. Criteria here only cover their terminal and WSL edges.

## Test files

| Test file | Criteria | Created by |
|---|---|---|
| `crates/zookeepr/tests/conpty_passthrough.rs` | AC-PTY-01 | M0.S4 |
| `crates/zookeepr/tests/int_pty_windows.rs` (+ `crates/zookeepr-testkit/src/bin/zk-probe.rs`) | AC-PTY-02 | M1.X1 |
| `scripts/tests/fetch_hash.sh` | AC-PTY-03, AC-VT-01 | M0.B4 |
| `docs/spikes/*.md` (`a-ghostty.md`, `c-conpty.md`, `d-wsl.md`, `e-uds.md`; the only home of spike evidence) | AC-PTY-03, AC-VT-05 (fresh distro), AC-VT-07, AC-WSL-08, 09, 10 (matrix), 12, 14, 19 | M0 close (S1–S6 verdicts) |
| `.github/workflows/ci.yml` jobs (`linux`, `smoke-2204`, `windows`) | AC-VT-01, 05, 08, 10, 11 | M0.B6 (AC-VT-11 step added in M1.T1) |
| `crates/ghostty-vt-sys/tests/smoke.rs` | AC-VT-02, 09 | M0.S1 / M0.B5a (AC-VT-02); M0.S2 / M0.B5b (AC-VT-09) |
| `crates/zookeepr-vt/tests/parse.rs` | AC-VT-30 | M1.T1 |
| `crates/zookeepr-vt/tests/hooks.rs` (+ `fixtures/osc7501_*.bin`) | AC-VT-03, 15, 16, 19 | M0.S1 fixtures; M1.T1 |
| `crates/zookeepr-vt/tests/paint.rs` | AC-VT-04, 20 | M0.S1; M1.T9 |
| `crates/zookeepr-vt/tests/paint_modes.rs` | AC-VT-04, 20 | M1.T9 |
| `crates/zookeepr-vt/tests/options.rs` | AC-VT-23, 24, 26 | M1.T1 |
| `crates/zookeepr-vt/tests/input.rs` | AC-VT-25 | M1.T3 |
| `crates/zookeepr-vt/tests/parse.rs` (`throughput_100mb_mixed_ansi`) | AC-VT-06 | M0.S1; M1.X2 |
| `crates/zookeepr/benches/daemon_rss.rs` | AC-VT-23 | M1.X2 |
| `crates/zookeepr/tests/pty_unix.rs` | AC-PTY-04 – 19 | M1.T5 (AC-PTY-17, 18, 19 with M1.T7) |
| `crates/zookeepr-testkit/src/bin/zk-test-block.rs` | AC-PTY-09, 10, 12, 13, 14, 15 (blocking child workload) | M1.X7 (used from M1.T5) |
| `crates/zookeepr/tests/pty_conpty.rs` | AC-PTY-16, 20 – 30; AC-SHELL-23 | M1.T6 |
| `crates/zookeepr/src/pty/conpty.rs` (unit tests) | AC-PTY-27, 28 | M1.T6 |
| `crates/zookeepr/src/ipc/platform/windows.rs` (unit tests) | AC-PTY-28 | M1.T13 / M1.D5 |
| `crates/zookeepr/tests/input_queue.rs` | AC-PTY-31 – 34 | M1.T7 |
| `crates/zookeepr/tests/probe_replies.rs` | AC-VT-12, 13, 14, 18 | M1.X1 |
| `crates/zookeepr/tests/vt_events.rs` | AC-VT-15, 17 | M1.T8 |
| `crates/zookeepr/tests/attach_e2e.rs` | AC-VT-20, 21, 22, 27, 29 | M1.T9 / M1.X4 |
| `crates/zookeepr/tests/usage_e2e.rs` | AC-VT-28 | M1.T7 |
| `crates/zookeepr-proto/src/layout.rs` (unit tests) | AC-WSL-06, 16, 27, 31 | M1.D1 (S5/S6 prototypes first) |
| `crates/zookeepr/tests/layout_fs.rs` | AC-WSL-06 | M1.D1 |
| `crates/zookeepr-app/tests/wsl_deploy.rs` | AC-WSL-01 – 05, 26 – 31 | M0.S5 (script); M1.W2 |
| `crates/zookeepr/benches/bridge_pump.rs` | AC-WSL-07 | M0.S5; M1.X2 |
| `crates/zookeepr/tests/launcher_windows.rs` | AC-WSL-10, 11 | M0.S5; M1.D5 |
| `crates/zookeepr/tests/systemd_launch.rs` | AC-WSL-13, 55 | M0.S5; M1.D5 |
| `crates/zookeepr/tests/uds_windows.rs` | AC-WSL-15, 16 | M0.S6 |
| `crates/zookeepr/tests/core_windows.rs` | AC-WSL-17 | M0.S6 |
| `ci/second-user-socket.ps1` (e2e-nightly.yml `e2e-windows-full`) | AC-WSL-18 | M0.S6 |
| `crates/zookeepr-app/tests/wsl_discovery.rs` | AC-WSL-20 – 25 | M1.W1 |
| `crates/zookeepr-app/src/wsl_tests.rs` | AC-WSL-59 | alpha 3 |
| `crates/zookeepr-app/tests/wsl_connect.rs` | AC-WSL-32, 36, 43 | M1.W3, M1.U12 |
| `crates/zookeepr/tests/bridge.rs` | AC-WSL-33, 34, 35 | M1.W3 / M1.X4 |
| `crates/zookeepr/tests/wsl_keepalive.rs` | AC-WSL-37 – 42 (AC-WSL-58 with M3.A1) | M1.W4 |
| `crates/zookeepr/src/ipc/launch/detach_tests.rs` | AC-WSL-60 | alpha 5 |
| `crates/zookeepr-app/tests/int_wsl_deploy.rs`, `crates/zookeepr-app/tests/ssh_scripts.rs` | AC-WSL-61 | alpha 8 |
| `crates/zookeepr/benches/idle_processes.rs` | AC-WSL-44 | M1.X2; M5.X5 |
| `crates/zookeepr/tests/env_probe.rs`, `crates/zookeepr/src/env/probe.rs` (unit tests) | AC-WSL-46, 47 | M1.W6 |
| `crates/zookeepr-app/tests/wsl_paths.rs` | AC-WSL-48, 49, 50 | M1.W5 |
| `crates/zookeepr/tests/wsl_paths_state.rs` | AC-WSL-51 | M1.D11 |
| `crates/zookeepr/tests/git_windows.rs` | AC-WSL-52 | M2.G6 |
| `crates/zookeepr-app/tests/wsl_boot_policy.rs` | AC-WSL-53, 54 | M3.A13 (snapshot writer from M2.D2) |
| `crates/zookeepr-app/tests/autostart_windows.rs` | AC-WSL-55 | M1.U24 |
| `docs/checklists/release-evidence.md` (created by M5; the single release and manual evidence file) | AC-WSL-45, 56, 57 | M3 exit and M5.X4 |
| `crates/zookeepr/tests/shell_integration.rs` | AC-SHELL-01 – 14, 16, 17, 26 | M1.T12 |
| `crates/zookeepr/tests/terminal_env.rs` | AC-SHELL-18 – 20, 22, 24, 25 | M1.T11 (AC-SHELL-20 with M3.C1) |
| `crates/zookeepr/src/env/shell.rs` (unit tests) | AC-SHELL-23, 24 | M1.T11 |
