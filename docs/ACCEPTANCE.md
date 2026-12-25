# zookeepr — Acceptance criteria (index)

This is how the implementation agent checks its own work. Each criterion (`AC-<AREA>-<nn>`) has a binary statement, a verification method, a proposed test file, its source (`D<n>` in `DECISIONS.md`, a `PLAN.md` section, or a review finding) and its milestone. Nothing on the "Deferred past v1" list in `DECISIONS.md` has a criterion.

## Files

| File | Areas | Scope |
|---|---|---|
| [`acceptance/core.md`](acceptance/core.md) | CORE, PROTO, PERSIST, UPG, ENV, ERR | Daemon lifecycle, tray-only app, protocol and repaint, persistence and atomic writes, upgrades, paths and isolation, kept errors |
| [`acceptance/terminal-wsl.md`](acceptance/terminal-wsl.md) | PTY, VT, WSL, SHELL | PTYs and ConPTY, libghostty-vt, WSL deploy/bridge/keepalive, shell integration, the M0 spike gates S1/S2/S4/S5/S6 |
| [`acceptance/projects-git.md`](acceptance/projects-git.md) | PROJ, GIT, WTREE | Projects, groups, aliases, icons/colours (data), git status and refresh, worktree create/reuse/remove |
| [`acceptance/agents-cli.md`](acceptance/agents-cli.md) | AGENT, RESUME, CLI, SKILL, NOTIF | OSC 7501 status, harness launch/resume, auto-resume and safe mode, every CLI verb, skill stub, notification logic |
| [`acceptance/usage-build.md`](acceptance/usage-build.md) | USE, BUILD, PKG, LIC, SEC, BUD | Usage providers and polling, toolchain/CI (including the D18a mutation gate, BUILD-21 to 26), packaging/autostart/icons, licensing, security, performance budgets |
| [`acceptance/servers.md`](acceptance/servers.md) | SSH | Linux servers over SSH: the core there, the connection, its questions, what a hostile server cannot do, the window, bad networks, files and links |
| [`testing/E2E.md`](testing/E2E.md) | — | End-to-end and complex integration test plan (D18b): tiers (unit, int, e2e, manual), the test-only `zookeepr-testkit` harness, journeys E2E-01 … E2E-23 and suites INT-01 … INT-17 with their acceptance-criteria mapping (§7), CI jobs, flake and quarantine policy, the self-validation loop. Criteria keep their own statements; this file says which journey or suite exercises them |
| [`ui/ACCEPTANCE.md`](ui/ACCEPTANCE.md) | TOK, TYPE, RAIL, PANEL, TREE, TABS, TERM, STAT, USAGE, PAL, WT, MODAL, TRAY, KEY, A11Y, STATE, ERR, PERF, COPY | Every UI rule (DESIGN-NOTES R0–R18), every frame of the current mockups, states, keyboard, accessibility, copy |
| [`ui/ui-spec.toml`](ui/ui-spec.toml) | — | Every UI value (colours, metrics, type, motion, keys, limits, icons, copy). Tests load values from here and never hard-code them |
| [`ui/TEST-PLAN.md`](ui/TEST-PLAN.md) | — | UI test harness (GPUI `test-support`, pixel readback, element IDs, golden lifecycle, CI, `just ui-*`; the harness and the `ui-*` recipes are built by M1.U0, not by the S3 spike), manual checklists |
| [`ui/FIXTURES.md`](ui/FIXTURES.md) | — | Deterministic fixtures for every scenario (the mockup sample data plus `s-*` scenarios) |

About 1035 criteria in total. Per-file counts and the decision coverage matrix are at the end of each file.

## Result classes

Each criterion is binary. Its **result** in a run is one of four classes:
- **`pass`** or **`fail`**: an automated test ran.
- **`human-pending`**: a `manual` or manual `wsl` criterion. It needs recorded human evidence (a checklist line with date, machine and result in `docs/checklists/release-evidence.md`, the single release and manual evidence file created by M5; M0 spike verdicts live only in `docs/spikes/*.md`) before its release gate (M5.X3/X4). The agent never marks it passed. The real-WSL journeys (E2E-20 … E2E-23 and the WSL variants of other journeys) count as `human-pending` until they run automatically (M3.B2: CI's WSL1 `e2e-wsl`, and the local WSL2 run `just win-e2e-wsl2` for the WSL2-only tests, DECISIONS 2026-12-17); once they run, they become `pass`/`fail`. A WSL2-only test counts by the recorded local run of the commit.
- **`advisory`**: a golden comparison whose baseline the user has not yet approved. It reports a diff but doesn't block until approved; after that it becomes `pass`/`fail`.

A milestone gate requires every criterion of that milestone to be `pass`, except `human-pending` ones, which are listed for the user, and `advisory` ones, which become blocking once approved.

On top of the criteria there is the **mutation gate** (D18a, `acceptance/usage-build.md` AC-BUILD-21 to 26). It is not a criterion with a result of its own, and it cannot be `human-pending` or `advisory`:
- **Per task / per PR (from M0.B10):** `just mutants-diff` (the PR job `mutants-pr` runs the same gate) must show zero **missed** mutants in the code the change touched, in the modules of `ci/mutants-critical.txt` (DECISIONS 2026-12-25 "Development speed"). A *timeout* counts as caught, *unviable* mutants are ignored. A task with a missed mutant is not done, even when all its criteria `pass`. M0.B10 ships only `.cargo/mutants.toml`, `.config/nextest.toml`, `just mutants-diff` and the `mutants-pr` gate.
- **Per milestone / release (from M2.X2):** the weekly report keeps the caught ratio, `(caught + timeout) / (caught + timeout + missed)`, at or above 90 % for the in-scope code (logic modules of `zookeepr-proto`, `zookeepr` and the `zookeepr-app` view models, `src/vm/*.rs`, including `vm/attention.rs`, `vm/reconnect.rs` and `vm/mirror_lru.rs`). The full run, the 90 % report and gate, the `mutants-canary` job and the scope and filter checks are M2.X2 work. The M5 release gate requires the ratio of the last good weekly run, or of a run of the tagged commit.
- **Skips:** a `#[mutants::skip]` is allowed only with a `// mutants: <reason>` comment on the line above (CI-checked from M2.X2, by review before), and every skip is listed in the report.

## Definition of done (for every ROADMAP task)

A task is done only when all of these hold:
1. Every criterion that names the task's test files, or the task's milestone and area, **passes**.
2. `just test-affected` is green. The project gates (fmt, clippy `-D warnings`, `cargo-deny`, notices, the crate-boundary checks) run with the push, every suite on the pull request that is ready for review.
3. `just mutants-diff` shows zero missed mutants in the task's changed code of the critical modules. A missed mutant is fixed by a better test, never by a skip without a reason or by weaker code (and never by adding exclusions to `.cargo/mutants.toml`). Fast unit tests are what kill mutants, so a task whose logic is covered only by e2e tests gets a unit test.
4. For a task in an area that an integration suite or journey covers (`testing/E2E.md` §4, §7.2; `just e2e-acs <task>` lists them): the tier runs green for the touched area, with `just test-int <area>` or `just e2e <id>` while working and `just test-affected` before hand-off (from M2 also `just e2e-coverage`; until then M1 has only the int suites and journeys E2E-03, E2E-04 step 1 and E2E-11), and the journey steps for the task's criteria exist and cite their AC ids. A failing journey is fixed at its cause, with a unit or `fast_*` regression test in the same change when it exposes a logic bug; never by a longer deadline, a retry, a sleep over 100 ms, `#[ignore]` or a quarantine entry (`testing/E2E.md` §6).
5. For UI tasks: `just ui-test` passes for the touched areas. Then open the `just ui-report` side-by-side report (mockup PNG ↔ app render ↔ diff) and check every UI criterion in scope. Put the report path in the summary.
6. `human-pending` criteria are listed in the summary with the checklist step to perform. `advisory` goldens are listed with their diff. Neither counts as passed.
7. Criteria apply only to scenarios and features available at the task's milestone. Each UI scenario carries availability metadata (`ui/FIXTURES.md`), and generic scans run over the scenarios available so far.

## Rules for the implementation agent

- **Never** weaken code, add a `#[mutants::skip]` without a `// mutants: <reason>` comment, or narrow `.cargo/mutants.toml` (more exclusions, fewer `examine_globs`) or the `mutants` nextest profile to make a missed mutant disappear. Fix it with a new or stronger test. Adding a new logic module's glob is expected; narrowing the scope needs a change to D18a (with the user's approval).
- **Never** change `ui/ui-spec.toml`, an acceptance file, a fixture or an approved golden to make a test pass. A value only changes when the decision behind it changes in `DECISIONS.md` (with the user's approval). The criterion and the spec value then change in the same commit.
- Golden baselines start as advisory. The user approves them once against the mockup PNGs (`just ui-golden-update`, then review). After that they are locked, and CI rejects unapproved changes.
- Every test runs under an isolated `ZOOKEEPR_HOME`, with no real harness homes, credentials or network, and no sleep over 100 ms (use an injected clock).
- When a criterion is ambiguous or contradicts `DECISIONS.md`, stop and ask. Don't pick silently.

## Open conflicts the acceptance writers resolved by default

The files list these under "Conflicts and gaps" or "Rules". The chosen value applies until the user says otherwise:
- **Panel width:** 220 px (D26). `layout-c3.html` draws 264 px, so c3 goldens will differ from the PNGs there.
- **Idle glyph:** U+EBB5, the thin circle (D27); status set 01's U+EABC is superseded.
- **Decided 2026-12-14** (`DECISIONS.md` §Resolved by the user): rail usage values are muted below 80 %; status messages are in sentence case with action buttons (`ui/ACCEPTANCE.md` §State copy); the Attention block lists done-unseen agents as well as blocked ones (D39), so the c3-main mockup, which shows only the blocked one, differs there.
- **Quarantine file name:** `<file>.corrupt-<unix>`.
- **Socket path:** at most 106 bytes plus NUL.
- **Managed-terminal CLI** never autostarts a daemon (D43). Worktree removal that times out waiting for terminals doesn't remove anything (D35).
- **Claude statusline** chaining is user-scoped only; repo-defined statuslines are never run by zookeepr (D34, D48).
- **Test hooks** (`ZOOKEEPR_TEST_*` env vars, the wire methods `test.clock`, `test.release` and `test.screen_dump`, the `test-hooks` and `ui-test` cargo features, `--fixture`, `--e2e-control`, `<h>/test/bootstrap.toml`) exist only in test builds. Every hook name is listed once in `ci/test-hook-names.txt` (created by M1.X7 with the recipe `just no-test-hooks`); AC-ENV-18, AC-BUILD-19 and `release.yml` all read that file. The `ZOOKEEPR_TEST_*` knobs (`SCALE`, `SEED`, `CAPS`, …) are read only by the testkit and never reach the daemon unless a hook explicitly says so.
