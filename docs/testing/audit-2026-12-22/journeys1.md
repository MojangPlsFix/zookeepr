# Audit lane journeys1 (testkit + journey entry points), checkout zk-wt/s7, read-only, nothing built or run

134 tests: **R 130, F 3, C 0, D 1**. The journey entry points `tests/e2e_journeys.rs` / `e2e_wsl.rs` hold no tests (module lists only; the journey modules are not in this lane). `src/bin/*`, `bus/daemon/repo/resize/wire/replace_race`, `instance/create.rs`, `probe/{unix,windows}.rs`, `sys_windows/*.rs` hold no tests.

## F: cannot catch what is claimed

### F1. The "nothing typed into the PTY" oracle has no positive control and, on Linux, counts only newline-terminated input (HIGH for the missing control; MEDIUM-HIGH [inference] for cooked mode)
- `crates/zookeepr-testkit/tests/fake_harness.rs:168 planned_script_and_session_records` asserts `stdin_bytes_first_50ms == 0` with `Stdio::null()` stdin: 0 by construction. `rg` over `crates/` finds only `== 0` asserts of this field; nothing ever sees it non-zero.
- `crates/zookeepr-testkit/src/bin/zk-fake-harness.rs:330-345,369`: the 50 ms read runs before any raw mode (`Raw::on` is used only by `wait input`; Unix `console()` is empty, `:466`). A PTY in canonical mode delivers nothing to `read()` until a newline, so text injected without Enter is counted as 0.
- A fake that measures nothing, or a product that types a prompt/resume text without Enter, passes: `zookeepr/tests/agent_launch.rs:279,302`, journeys `e2e_01.rs:336`, `e2e_04.rs:442`, `e2e_05.rs:101`, `e2e_32_resume_app.rs:89`. AC-AGENT-26, AC-RESUME-01 ("no byte is typed").
- Fix: hold stdin raw for the 50 ms window; add a case with bytes (no newline) already in a PTY/pipe and assert the count. Confirm with a run: fake under a PTY, write `x` before start, read the launch record (today expected 0 [inference]). May expose a product bug. ~15 lines.

### F2. "Partial input does not unblock it" is never observed (LOW severity, high confidence)
- `tests/fake_harness.rs:302 blocked_turns_working_on_input`: writes `x`, flushes, writes `y\r` at once, then only compares total output. A `wait input` that unblocks on any byte gives identical output.
- Nothing else covers it (`script::tests` only parses `wait input`). Fix: after `x`, assert `rx.recv_timeout(100ms)` yields nothing. ~3 lines.

### F3. Dogfood "canary accepted no connection" passes if the log line stops matching (MEDIUM, high confidence)
- `tests/dogfood.rs:27,139,437`: counts `core.log` lines containing `"client connected"` (the product's debug text, `zookeepr/src/ipc/conn.rs:175`) and compares before == after. `connections_before` is never asserted > 0, so a reworded message or a changed log filter gives 0 == 0. The same count is the early-fail in `dev_launch` (`:298`).
- AC-ENV-21 ("accepted no connection"); the test is also the pointer for AC-ENV-22 and AC-CLI-44 (e2e). The other checks (state/hook hashes, same core and holder, shell alive, no signals) do not see a read-only connection such as `terminal list`.
- Fix: `assert!(connections_before > 0)` (the canary's own `TestApp` and `cli send` connected). 1 line.
- Note: the "no signal" check is vacuous on Windows by design (only the Unix prefix installs traps).

## D

### D1. `crates/zookeepr-testkit/src/cli.rs:315 exit_codes_per_error_code` (copies the code; MEDIUM)
- `exit_for` is `if TRANSPORT_CODES.contains(code) {3} else {1}`; the test loops over that same constant.
- Still proven: `zookeepr/src/cli/outcome_tests.rs::every_error_code_is_canonical_and_maps_to_1_or_3` (product table, AC-CLI-02); `cli.rs::assertions_check_exit_and_envelope` (helper gives 3 for `sandbox_denied`, rejects 1); every journey `assert_err` compares `exit_for` with the real exit.
- No AC pointer or allow-list entry. ~8 lines. testkit is outside `examine_globs`, so no mutant changes.

## Cost

Nothing in this lane runs per mutant (testkit is not in `.cargo/mutants.toml` `examine_globs`) and only one test exceeds 1 s, so there is **no speed-up worth much here**. Journey timings belong to the lane that owns `tests/journeys/`.

| Item | Recorded | Why | Option (estimates) |
|---|---|---|---|
| `dogfood.rs::dogfood_check` | step 24 s Linux / 36 s Windows (run 50914607156; job 73 s / 89 s) | real: runs a unit slice, `test-int core`, one journey, a dev launch, a core restart; AC-ENV-21 names each | keep; the job's setup costs more than the test |
| `tests/fake_harness.rs::back_to_back_writers_lose_no_line` | 1.12 s Windows | 300 control-channel writers to hit a reopen race | 100 writers, est. -0.7 s; weakens race detection, measure the hit rate first; not recommended |
| `fs_audit.rs::a_bridge_line_gives_the_wrapper_the_wrapped_binary_hash` | 0.62 s Linux unit | three meet-in-the-middle searches, each a 262k-entry map in a debug build | one search (`FNV_BASIS`→0), est. -0.4 s per unit run; the other pairs add little |
| `tests/fake_harness.rs::continue_and_open_or_create` | 0.56 s Windows | 14 process starts, each with the fake's 50 ms stdin window | keep |

Harness-wide: every FAKE launch in int and e2e waits 50 ms (`zk-fake-harness.rs:343`). It is the measurement window behind F1, so it stays.

## Patterns seen at least twice
1. **Absence assert on an instrument never shown to report presence** (F1, F3). Rule: an "nothing happened" check has a positive control on the same channel. Same class as the first audit's pattern 4.
2. **Self-referential lines inside otherwise good tests** (no mark): `journey.rs:484 assert!(now_ms() <= now_ms())`; `journey.rs:545 assert_eq!(keep_artifacts(), keep_from(var))` (line 546 is the real check); `cli.rs:316-318` (D1).

## Looked at and kept
- `fake_harness::tests::versions` / `version_and_help` share version strings; the unit adds override/unknown and the all-harness table.
- `emit::tests::hold_mid_csi_is_after_esc_bracket_3` is also asserted by `helpers.rs::emit_holds_mid_csi_until_released`, which is Linux only.
- `fake_hooks::the_codex_hash_is_codexs` and `zookeepr/src/agent/hooks/codex_tests.rs` pin the same vector for two independent implementations.
- `app_invariants` (12 tests): each rule has a failing and a passing state; the oracle returns nothing for `facts: null`, but journeys 03/05/13/18 read `facts` directly, so a lost key would not go unnoticed.
- `journey::panic_payload_text` is a third copy of the helper test the first audit reported; testkit cannot take it from either product crate.
