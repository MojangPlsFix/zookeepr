# Audit lane unit1 (core unit tests, agent to model), checkout zk-wt/s7 @ c160693a
Read-only; nothing built or run. 576 tests in 79 files, all test code read (inline modules from `#[cfg(test)]`): R 561, F 5, C 7, D 3.
Marks per test: `audit-unit1.csv`. Paths below are under `crates/zookeepr/src/`. Line counts are estimates.

No test guarding security, data loss, the protocol or a state file was found that cannot fail.

## F (repair)
1. `core/timer.rs:183 sync_acks_after_due_deadlines_fired` (AC-CORE-36 file pointer). Second half says "A spurious timeout before the
   deadline fires nothing", but the script is `[Arm("x",10), Cancel("y")]` then Closed: no `Recv::Timeout` is ever delivered, and the fake
   (`:123-129`) moves `now` to the deadline on any Timeout, so it cannot express an early one. It only shows that a not-yet-due key does not
   fire. A `run()` that fired the next deadline on every `Recv::Timeout` passes. Fix: a script item that times out without advancing `now`.
   High. +5 lines.
2. `agent/hooks/ext.rs:48 it_reports_through_the_terminals_own_zookeepr`. Substring checks on `assets/hooks/zookeepr-session.ts`. Nothing
   found that executes that file: `zookeepr-testkit/src/fake_hooks.rs:181-183` only checks its marker line and reports by itself;
   `resume_typed.rs`/`e2e_17` check presence. A syntax error, a broken `enabled()`/`isRoot()` or wrong `--path` logic passes all of them,
   and omp/Pi then never report a session to resume. Fix: run the extension under node/bun with a fake `pi` object and fake exe (one test).
   Keep the needles until then. Medium-high (that no JS test exists: searched for the file name across the repo).
3. `env/shell_integration.rs:320 ensure_writes_missing_and_stale_scripts_and_leaves_current_ones`. "Leaves current ones" compares the mtime
   of a file written microseconds earlier; with coarse filesystem timestamps a rewrite can keep the same value [inference]. Fix: set the
   mtime to an old time before `ensure`. Low-medium. +2 lines.
4. `env/shell_integration.rs:563 scripts_carry_the_marks_and_chain_user_hooks`. Source-text needles. bash/zsh behaviour is run by
   `tests/shell_integration.rs` (`bash_osc7_133`, `zsh_osc7_133`, `*_preserved`); `:576` (`--rcfile || bash_profile`) is nearly free to
   satisfy. Fix: keep only the fish/pwsh needles (their tests skip where the shell is missing). Low. -20 lines.
5. `agent/harness_tests.rs:44 minimum_versions_and_session_id_ownership`: already in the first audit (min-version half). Not repeated.

## C (merge) / D (delete)
| Mark | Test | What already proves it | Conf. | Lines |
|---|---|---|---|---|
| D | `ipc/launch/policy_tests.rs:360 decision_table` | all 8 (caller, failure) cells run through `ensure_daemon`: `managed_never_spawns_or_locks` (Managed x Missing/Refused/Denied, AC-CORE-52), `other_connect_errors_are_unavailable_without_lock` (both x Other), `unmanaged_missing_or_refused_autostarts_once`, `unmanaged_permission_error_is_sandbox_denied_without_lock` | high | -18 |
| D | `agent/harness_tests.rs:168 only_claude_has_subcommands_after_the_end_of_options` | `agent/prompt_tests.rs::claude_refuses_only_prompts_that_name_a_subcommand` (incl. `mcp`), `pi_refuses_file_references_and_the_others_take_any_text` (Codex/Omp accept `update`, `login`; Pi accepts `update`); `operand_commands` has one caller, `check_text` | high | -7 |
| D | `cli/mod.rs:173 default_agent_wait_maps_to_115_s` | `cli/args_tests.rs::agent_verbs_map` (default `timeout_s:110`) + `cli/mod.rs::per_method_deadlines` (`timeout_s:110` -> 115 s, AC-CLI-08) | high | -12 |
| C | `agent/harness_tests.rs:243 claude_statusline_injected_when_unset` | `usage/inject.rs::tests::injected_when_unset` (same function, same exact JSON); argv placement: `settings_and_extra_arguments`. Repoint AC-USE-01 | medium-high | -16 |
| C | `agent/harness_tests.rs:260 claude_statusline_chains_user_scoped_setting` | `inject.rs::user_command_is_chained_byte_for_byte`, `repo_statusline_suppresses_injection`. Repoint AC-USE-02 | medium-high | -6 |
| C | `agent/harness_tests.rs:291 claude_statusline_respects_switches` | `inject.rs::respects_switches` + `harness_tests::resume_argv_table` (no settings, no `--settings`). Repoint AC-USE-05 | medium-high | -8 |
| C | `model/names.rs:59 validate_trims_and_rejects_blank_and_control` | `rejects_blank_control_and_reserved_names` (same bad list and trim through `validate_alias`/`validate_group_name`, which call `validate_name`) | high | -7 |
| C | `log.rs:263 plan_write_table`, `:330 oversized_record_is_cut_and_reported_whole`, `:392 panic_payload_text` | first audit, clean-up 2 (twin of `applog.rs`, owner decision). Not repeated | - | - |

`claude_resume_argv_keeps_statusline` stays (only proof of `--continue` + `--settings`, AC-USE-03).

## Cost
No unit test in this lane exceeds about 1 s (slowest recorded, Windows dogfood). `mutant-timings.txt` shows build seconds (4-180 s) mostly
above test seconds per mutant, so what these save is small. The timings file keeps only the slowest platform, so Linux (mutation) values
are unknown [the savings below are estimates from the Windows figures]. Most valuable first:
1. `ipc/hub_tests.rs:57 concurrent_waits_never_leave_a_stale_timeout_armed` (0.90 s) and `:195 a_start_and_its_quick_exit_...` (0.91 s).
   Why: 2,000 rounds x 2 fresh scoped threads = 4,000 thread starts each. Change: two long-lived threads looping over a shared `Barrier`
   (one more wait at the end of each round for the assert). Same rounds, same race. Estimate: 0.6-0.8 s each on Windows.
2. `log.rs:285 rotate_once_at_5mib` (0.23 s, AC-PERSIST-19). Why: 12,288 appends of 1 KiB. Change: 16 KiB records (768 appends), same
   12 MiB and 5 MiB cap; widen the lower bound on `core.log.1` to 16 KiB. Estimate: up to 0.2 s if time is per append (not measured).
3. `core/restart_tests.rs:388 spawn_vs_restart_if_idle` (0.13 s, AC-UPG-09). Why: 1,000 seeds, but 4 spawn steps and at most 2 restart
   steps allow at most 15 distinct interleavings. Change: enumerate them all. Stronger proof, ~0.1 s. Needs AC-UPG-09 wording ("1 000
   seeded interleavings", also E2E.md:578) changed by its owner.
Not worth changing: `agent/hooks/sys_tests.rs:332` (0.76 s, 16 real races on real files; fewer rounds would lose proof), the 50 ms
"still blocked" waits in `ipc/hold.rs` and `sys_tests.rs:293`, and the 20/30 ms deadline waits in `cli/`.

## Patterns seen at least twice
1. A table restating a `match` beside behaviour tests that run every cell: `decision_table`, `only_claude_has_subcommands`,
   `default_agent_wait`.
2. The same pure function tested twice from two modules: the three statusline tests vs `usage/inject.rs`; `log.rs` vs `applog.rs`.
3. Text presence standing in for running a shipped script: `ext.rs` (TypeScript), `scripts_carry_the_marks` (shell).

## Looked at and kept
- `core/list_order.rs:246` reply table and `core/dispatch_tests.rs:186` route table look like restatements, but the first is what
  mutation runs see (the `tests/list_order.rs` proofs are not `fast_*`) and the second pins wire method names.
- `ipc/daemon.rs:707 hooks_are_ignored_without_the_feature`: its hook assert is compiled out with `test-hooks`; it does run in
  default-feature builds (mutation). Conditional assert, left to the silent-skip work.
- `model/service_tests.rs:6 fold_mixes_both_halves`: pins an internal mix, but is the only killer of its operator mutants.
