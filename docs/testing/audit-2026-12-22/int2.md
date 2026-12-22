# Audit int2: core integration tests git_refresh .. wsl_keepalive (read-only, `zk-wt/s7`)

260 tests: **R 250, F 6, C 2, D 2**. Nothing built or run. Silent skips (peercred other-uid, elevated Windows program resume, drvfs row, root-only chmod rows, systemd) are out of scope and marked R for their content.
Paths below are under `crates/zookeepr/tests/`.

## F: cannot fail (or partly cannot), most important first

1. **`term_session.rs:527 screens_never_reach_disk`** (security, screen privacy). HIGH.
   - It runs an in-process `Session`, which is given no state, log or store path. The realistic bug (daemon, store, holder log or core.log writes screen text) is not in the code under test.
   - AC-VT-28 (`docs/acceptance/terminal-wsl.md:472`) requires daemon `core stop` / `kill -9` / `core restart` and a scan of all of `ZOOKEEPR_HOME`; it names this test as its proof. `ci/test-pointer-allow.txt` records "partly" for AC-PERSIST-18 only, not for AC-VT-28. A search for the sentinel strings in `crates/*/tests` finds no other scrollback scan.
   - Fix: replace with a daemon-level test (sentinel printed in a terminal, restart, kill -9, stop, byte scan of `<h>`), about +40 lines. The PTY holder keeps screens of live programs in memory, so only files are scanned.
2. **`resume_program.rs:207 a_program_that_clears_or_whose_cwd_is_gone_is_not_resumed`** (resume of a command the user quit on purpose). HIGH on the race, MEDIUM that a broken product passes [inference, needs a run].
   - `:255-256` asserts `launches == 1` as soon as the terminal is `running`. A resume runs later, from the shell's startup (`zookeepr __resume`), so "nothing was launched" is checked before anything could be.
   - `osc7577_tests` proves only that `clear=1` parses; `program_tests` has no clear case, so this is the only proof the record is dropped (AC-RESUME-32).
   - Fix: after `running`, `terminal send` `echo back-$((6*7))` and wait for `back-42` (a wrongly resumed fake holds the terminal). Same barrier for the forged tab at `:196-199`. ~+4 lines. To see it fail: ignore `Action::Clear`.
3. **`wsl_keepalive.rs:439 durable_only_after_keeper`**: prior audit 1.4 (`:453` reads a key that does not exist). Still present.
4. **`lifecycle_daemon.rs:233 reconcile_then_core_stop_marks_stopped_user`** (state file). HIGH.
   - `:246-250` accepts `lost|pending|running` for records seeded as `running` and `pending`: a daemon that never reconciles passes. The later `stopped{user}` assert does not depend on reconcile either.
   - The behaviour is covered indirectly by `resume_e2e::crash_resumes_claude_with_stored_id`; this test claims AC-PERSIST-11 "at daemon level".
   - Fix: assert core.log has `reconciled the previous run's terminals` (string already used by `core_restart_keeps_terminals_running`). +2 lines.
5. **`git_refresh_e2e.rs:212` inside `unfocused_ten_minutes_no_git`**. MEDIUM-HIGH.
   - `!unfocused_log.contains("git ")` : `src/git` and `src/exec` emit no tracing for a successful git run (only `git ... failed` warnings), so the assert holds while git runs.
   - AC-GIT-15 states "core.log has no git span"; no span exists. The shim-log count (`:210`) is the real proof; the rest of the test is sound.
   - Fix: delete `:206,211-215` and the clause in the AC, or add a span. -6 lines.
6. **`usage_e2e.rs:47 two_envs_never_substitute`**. LOW-MEDIUM.
   - `:52-56` "a reading of another environment": both instances are native, so `env_a == env_b` and the tag check cannot see a swap (AC-USE-21 "tagged with their own environment"). The pct and root asserts are real.
   - Fix: give one daemon `WSL_DISTRO_NAME`, or drop the loop.

## C / D

| Mark | Test | Already proven by | Conf. | Lines | AC pointer to move |
|---|---|---|---|---|---|
| D | `worktree_create.rs:300 sibling_location_only` | `default_new_branch_from_fetched_origin_default` (same create, `path == sibling(repo,"feat-login")`, checkout present); unit `worktree/create_tests.rs::sibling_location_only` (POSIX and `C:\` spelling) | high | -17 | AC-WTREE-08 names this test (`projects-git.md:703`); e2e_01 also tags it |
| D | `pty_windows.rs:434 resize_reaches_the_program` | `int_pty_windows::spawn_resize_kill_and_exit_codes` (same `mode con` → 101, through the daemon); `pty_windows::conpty_rows_are_the_visible_rows` | medium-high | -11 | none found |
| C | `resume_fresh.rs:128 a_claude_agent_with_its_transcript_resumes` → `resume_e2e::crash_resumes_claude_with_stored_id` (add the `kind.session_id` assert) | Linux: that test asserts the same argv plus cwd, prompt, count. Windows: `resume_windows::no_duplicate_after_daemon_kill` asserts `--resume u` | medium | -8 | AC-RESUME-35 and -01 (`agents-cli.md`) name it |
| C | `projects_git.rs:318 selectors_resolve_in_own_env_only` → proto `model_tests` (worktree id differs by env, `:84-87`) | The project half cannot fail: `:334 assert_ne!(ids)` compares values of the test's own counter, and two separate `Workspace` values cannot share records. AC-PROJ-31 is also tagged by WSL e2e_20 | medium | -23 | AC-PROJ-31 "unit part" (`projects-git.md:328`) |

## Cost (CI timings; all savings are estimates, nothing measured)

No test of this lane is in a unit or `fast_*` binary, so none runs per mutant. Most valuable first:

1. **`store_windows` 16.9 s** (nightly Windows). Why: 1000 durable publishes of 4 KiB, each a flush. Change: 200 at PR scale, keep 1000 nightly via `zookeepr_testkit::scale()`. The old `ReplaceFileW` bug failed on every write, so 200 keeps it. ~-13 s per PR Windows run (PR recorded 14.3 s). Apply the same to `ui_state_windows` (other lane).
2. **`worktree_matrix` 2 × 15.7 s**. Why: nightly scale runs 10×5 = 50 refreshes, each a CLI process plus git. Change: ×2 instead of ×5 (20 is AC-GIT-19's own manual figure). ~-7 s per row.
3. **`resume_e2e::backoff_count_survives_crash` 5.6 s**. Why: waits the real 1.5 s and 3 s retry delays. Change: `virtual_clock()` and `clock().advance`, as `failing_resumes` already does. ~-4.5 s.
4. **`git_refresh_e2e` (5.4 + 5.1 + 3.8 s)**. Why: `SETTLE` = 300 ms real time at each of ~10/7/3 absence checks, on a virtual clock. Change: 150 ms. ~-3 s in total per platform; check flake margin on Windows (git start time is what it has to cover).
5. **`worktree_create::default_base_probe_order` 8 s** (Windows). Why: five full fixtures (init, commits, push). Order is pinned by unit `create_tests::default_base_order`; keep the real-git cases that parse refs differently (`develop` symbolic-ref, `localmaster`). ~-4.5 s. Confidence medium: check mutants of `worktree` first.
6. **`usage_wired` 4.0 s**. Why: 1.8 + 0.3 + 1.8 s of sleeps to prove absence on the wall clock. Change: run it on the virtual clock (`Instance::virtual_clock` + `http_script`). ~-3.5 s.
7. **`resume_typed::hand_typed_claude_checks_explicit_and_derived_transcripts` 5.1 s**. Why: five daemons one after another. Change: run the five cases on scoped threads. ~-3.5 s.
8. **`upgrade::concurrent_spawn_never_killed` 12.1 s** (nightly Linux). Why: 50 races, each may stop and restart a daemon. 50 is the AC-UPG-09 e2e figure as coded (`RACES`); no change recommended without the owner.
9. Deletes above save ~1.9 s (sibling) and <1 s (resize) on Windows.

Slow but justified: `repository_files_never_executed_or_read` (strace), `no_automatic_cleanup_ever` (AC asks 10 minutes of refreshes), `pty_holder` and `worktree_remove` (real processes and git).

## Patterns seen at least twice

1. **Absence checked with no barrier or channel**: `resume_program:255`, `git_refresh_e2e:212`, `term_session::screens_never_reach_disk`. Rule: an absence assert needs a positive control in the same channel, or an event that must come after the thing that should not happen.
2. **Accepted set or compared values include the unfixed input**: `lifecycle_daemon:246`, `usage_e2e:54`, `projects_git:334`, prior `wsl_keepalive:453`.
3. **Real-clock waiting where a virtual clock exists**: `backoff_count_survives_crash`, `usage_wired`.

## Notes
All 50 files read in full (the two support files `launch_home/mod.rs`, `shell_integration/rig.rs` included; they hold no tests). Product code was read or searched only for the non-R candidates.
