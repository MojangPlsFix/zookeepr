# Rules ledger

Mistakes that reached CI more than once, each paired with what now stops it, at the highest level that works:
architecture, then types, then a check that runs before the push (a lint or script in a git hook), then a test; prose
only for judgement calls. The `zk-rules` skill (`.agents/skills/zk-rules/`) is the procedure, after pstack's `/correct`
(cursor/plugins, `pstack/skills/correct`).

## Where checks run

- **pre-commit** (`.githooks/pre-commit`, seconds): a staged byte-exact (`-text`) file must keep its CRs,
  `cargo fmt --all --check` when Rust files are staged, `ci/file-size-check.py`, `ci/ac-ids-check.py`, and
  `just ci-lint` when a workflow, an action, the justfile or ci-lint itself is staged. `.githooks/pre-merge-commit`
  runs the same on a merge, where two branches' AC ids meet.
- **pre-push** (`.githooks/pre-push`): `just precheck`, which is every check below that needs no test run, Windows
  clippy included (`just win-check`, cargo-xwin), in about a minute once warm. Check out the outgoing commit with
  no tracked changes before pushing it, so the checks see what CI will build.
- **CI**: everything, plus the tests: on a draft pull request those of what changed (`ci/affected.py`), all of them once it is
  ready for review and on `main`. `ci-failures.yml` groups the failures of the last 100 `ci.yml` runs weekly and
  after a failed push to `main` (`ci/ci-failures.py`, `just ci-failures [N]` locally) and opens or updates its issue
  `recurring CI failure: <class>` for every class seen in two or more separate runs that no row below covers. It
  closes the issue once 15 green runs followed the last failure, or a row covers it; closing one by hand as fixed sticks
  until the class fails again.

Any `just` recipe sets `core.hooksPath=.githooks` in a checkout where it is unset (`just hooks` does it explicitly;
`ci/agent.sh new` too). The hooks drop the hosting zookeepr terminal's `ZOOKEEPR_*` variables and its bin dir from
`PATH` (docs/dogfooding.md) and work in worktrees. `SKIP_ZK_HOOKS=1 git commit …` (or `push`) skips them; CI still runs
everything.

## Ledger

`ci/ci-failures.py` matches its class ids against the Class column (globs allowed); a row whose Enforcer is `—` covers
nothing. A test that fails in two or more runs gets its own `test:<name>` issue: fix it at its cause
(AGENTS.md Tests), never with a retry or a longer deadline.

| Class | Mistake | Enforcer | Runs in | First seen (evidence) |
|---|---|---|---|---|
| `rustfmt` | Unformatted Rust, mostly `#[cfg(windows)]` files edited without a local `cargo fmt` | `.githooks/pre-commit` (`cargo fmt --all --check`); `just precheck` | pre-commit, pre-push, CI `linux/fmt` | 2026-12-15: `ipc/platform/windows.rs`; wave15 `timeline_tests.rs`; fix-ups cbc132a0, 18e66f56, 0bce1872 |
| `clippy-windows`, `compile-windows` | Windows-only code that fails clippy or does not build (unused imports, a redundant clone, a unix-only helper) | `just win-check` (cargo-xwin clippy on `x86_64-pc-windows-msvc`) in `just precheck` | pre-push, CI `windows/clippy` | 2026-12-14: `fast_env` unused imports; 2026-12-15 `ui_state_windows` redundant clone; c6a95236 |
| `clippy`, `compile` | Linux clippy warnings, a target that does not build | `cargo clippy --workspace --all-targets --all-features -D warnings` in `just precheck` | pre-push, CI `lint-linux/clippy` | 2026-12-15: a test target that did not build (ui-ci-fixturecore) |
| `file-size` | A Rust file over 32 KB | `ci/file-size-check.py` | pre-commit, pre-push, CI `lint-linux/file-size` | 2026-12-17: splits 86472c4b, 64347189, 79f0a466, 08a8c7f3, 179da603; CI 2026-12-20 (wave20) |
| `ac-id-duplicate` | Parallel agents claiming the same next AC id | `ci/ac-ids-check.py` (`just ac-ids`); `just ac-next <AREA>` reads every branch | pre-commit, pre-merge-commit, pre-push, CI `test-policy/ac-ids` | 2026-12-20: AC-AGENT-47, AC-RESUME-30/31 (renumbered 32–34, 0b5c34ac), AC-PKG-27 |
| `merge-markers` | A merge committed with a conflict marker left in a text file, or with both versions of one decision (`docs/DECISIONS.md` keeps both sides) | `ci/merge-markers.sh` | pre-commit, pre-merge-commit, pre-push, CI `test-policy/merge-markers` | 2026-12-25: 86f10d91, the agents' guide (alpha 6, review round 3) |
| `e2e-traceability`, `ui-traceability` | E2E.md §7 rows or AC assignments out of step with the acceptance files; a due UI AC without its test; a `Test:` pointer that names a file, test, CI step or heading that does not exist | `just e2e-coverage` (rule `pointers`, `ci/test_pointers.py`; unproven criteria in the shrink-only `ci/test-pointer-allow.txt`), `just ui-coverage` | pre-push, CI `test-policy` | 2026-12-15: `ui-coverage` (ui-ci-fixturecore); d4523eea, c493d7d0; 2026-12-21: 266 pointers named nothing |
| `mutants-scope` | A new logic module outside `ci/mutants-scope.toml`'s globs; a glob of `ci/mutants-critical.txt` or `ci/mutants-weekly.txt` that names nothing | `just mutants-scope-check` | pre-push, CI `mutants-pr-checks` | 2026-12-19: c493d7d0 |
| `mutants-filter`, `mutants-skips` | The mutation suite admits a slow or testkit target; a skip without its reason | `just mutants-filter-check`, `just mutants-skips-check` | CI `mutants-pr-checks` (the filter check times the suite) | 2026-12-18: wave15, twice |
| `missed-mutants` | Changed logic of a critical module (`ci/mutants-critical.txt`) without a unit test that kills its mutants | `just mutants-diff <base>` (zk-verify skill) | after a change to such a module, CI `mutants-pr`; the rest: `mutants-weekly.yml` | 2026-12-15: `conn_state.rs`; wave15 `wsl.rs`; wave20 `term/files.rs` |
| `herdr-notices`, `licenses` | A Herdr-derived file missing from THIRD-PARTY-NOTICES' list, or listed without its header; licence texts and hashes | `just licenses-check` (rule `herdr-headers`) | pre-push, CI `deny` | 2026-12-17: f3db10d1; c493d7d0 |
| `notices-drift` | `Cargo.lock` changed without `just notices`; a byte-exact (`-text`) file such as THIRD-PARTY-NOTICES rewritten with LF endings | `just notices-check`; `.githooks/pre-commit` refuses a `-text` file that lost every CR | pre-commit, pre-push, CI `lint-linux` | 2026-12-20: wave21 (the unicode-script licence lost its CRLF; fixed in 96c1277e) |
| `test-policy:unit-root-safe` | Unit tests that make IO fail through permission bits, which root ignores (CI runs the unit tier as root); Windows tests that assume a non-elevated token | `ci/test-policy.py` rule `unit-root-safe`; `ZOOKEEPR_ALLOW_ELEVATED` in ci.yml's env | pre-push, CI `test-policy` | 2026-12-17: 4fe65569 (elevated runners); 2026-12-20 `files_tests.rs` as root (e7f2f789) |
| `test-policy:no-long-sleep`, `test-policy:no-retries` | Timing flakes under load: fixed sleeps, wall-clock deadlines, retries | `ci/test-policy.py` rules `no-long-sleep`, `no-retries`; e2e-nightly `flake-hunt` and the quarantine policy (E2E.md §5.6) | pre-push, CI `test-policy`, nightly | 2026-12-17: 6359f3fe (four parallel-load flakes); 56a51b75 |
| `test-policy:test-areas` | A test target in no `just test-int` area, or a suite naming a target that is gone | `ci/test-areas.txt` (read by the justfile) and `ci/affected.py`; `ci/test-policy.py` rule `test-areas` | pre-push, CI `test-policy` | 2026-12-21: refactoring review finding 6 (25 unresolved names, 37 targets in no suite) |
| `test-policy:harness-names` | Lifecycle, IPC or UI code comparing with a named harness, so a new harness had to be added at every such site | `ci/test-policy.py` rule `harness-names` (names read from `agent/harness.rs`) | pre-push, CI `test-policy` | 2026-12-21: refactoring review "Harness contract": `resumer.rs`, `resume/plan.rs`, `registry*.rs`, `agent_ops.rs` and four app files |
| `test-policy:silent-skip` | A test that returns early when something is missing and so passes without checking (AC-SEC-03's other-uid test never ran; the Windows program resume skipped on every runner) | `ci/test-policy.py` rule `silent-skip`: a skip is `zookeepr_testkit::skip_without(cap, why)`, which fails where the job declares `cap` (testing/E2E.md §2.7) | pre-push, CI `test-policy` | 2026-12-22 test audit |
| `test-caps` | A test skipping for a capability that no CI job has, so it runs nowhere; a test job that declares nothing | `just ci-lint` rule `test-caps` (`ci/ci_lint_caps.py`) | pre-commit, pre-push, CI `deny/ci-lint` | 2026-12-22 test audit: `ZOOKEEPR_TEST_CAPS` set by no workflow |
| `test-policy:agent-commands` | A new thing in the UI that an agent cannot do: servers, own programs and the order of environments came without a command | `ci/test-policy.py` rule `agent-commands`: every action of the app has its CLI command in `ci/agent-commands.txt`, one the guide names, or the reason why there is none. What is no action (a setting, a button of a page) needs a reviewer | pre-push, CI `test-policy` | 2026-12-24: the user, "make sure any new UI features can also be controlled by an agent" |
| `test-policy:defaulted-assert` | `.all()` or a negated `contains` over a value `unwrap_or_default()` emptied, which passes on a missing key or file | `ci/test-policy.py` rule `defaulted-assert` | pre-push, CI `test-policy` | 2026-12-22 test audit: `wsl_keepalive.rs` asserted over a key that does not exist |
| `evidence-gate` | A release gate that counts "nothing checked" as green (missing mutation shards, no mutant judged) | `ci/release-gate.py` (every job the nightly workflow declares, every shard job) with its selftest; `ci/mutants-report.sh --full-tree` with each shard's plan (`ci/tests/mutants_report.sh`); ci-lint `release-mutation-gate` | `release.yml`, mutants-weekly, pre-push | 2026-12-22 test audit |
| `changes-gate` | A partial run that passes for a full one: a skipped job counted as green, the check of a draft or of a run started by hand that satisfies the ruleset, an older green run that outvotes a newer red one | `ci/ci-passed.sh` and `just ci-lint` rule `changes-gate` (`ci/tests/changes_gate_lint.sh`); `ci/release-gate.py --selftest` | pre-push, CI `ci-passed`, `test-policy` | 2026-12-25: partial runs on drafts |
| `missed-test` | `just test-affected` green although the test of the change did not run | `ci/affected.py` picks by crate and holds each such fix in REGRESSIONS (`--selftest`) | pre-push, CI `changes` | 2026-12-25: a map by module missed 6 of 15 fixes |
| `slow-build` | Every edit compiled from scratch: `CI` set by a coding agent's shell turns incremental compilation off; one more feature set or `-p` per recipe; a cache key that hashes our own manifests | `unexport CI` in the justfile and `ci/agent.sh env`; `TEST_BUILD` in the justfile; `.github/actions/rust-cache` (`just ci-lint` rule `cache-key`, `ci/cache-key.sh --selftest`) | every recipe, CI | 2026-12-25: 250 s of compiling per edit; all 600 crates in every push of alpha 6 from the day `main`'s cache was a week old |
| `test-policy:*` | The other test-policy rules (no testkit in a `fast_*` target) | `ci/test-policy.py` (`just test-policy`) | pre-push, CI `test-policy` | — |
| `agent-docs` | AGENTS.md growing into a manual every session loads; a skill that a harness can't load or that names a recipe or path that is gone | `just agent-docs` (`ci/agent-docs-check.py`) | pre-push, CI `test-policy` | 2026-12-21: AGENTS.md at 166 lines, a procedure in most sections |
| `changelog-lines` | Release notes nobody reads (72,000 characters for alpha 2), and `CHANGELOG.md` conflicts in every parallel wave | `just changes-check` (`ci/release-changes.py`): one line of at most 160 characters per change in `changes/`, a short summary per release | pre-push, CI `changes` and `test-policy` | 2026-12-22: user on the alpha 2 notes |
| `test:fast_env_audit::a_test_can_stand_in_for_whatever_reaches_the_desktop` | App code that a UI test runs on the desktop of whoever runs it: `every_palette_row_runs` opened its project folder in the user's Explorer | architecture: the app is given its file manager, tray and notifications by `ui/window.rs` alone, and a test's app has none or a recorder; the audit names every file that may start a program | `just test-unit`, CI | 2026-12-26: user, two Explorer windows left on `C:\zkt` |
| `leaked-processes` | Tests that leave PTY holders or cores running | `ci/holder-audit.sh` in `just test-unit`, `test-int`, `e2e` | local test runs, CI | 2026-12-20: 0e70cce6 |
| `workflow-shape` | Workflow shape: an unpinned action, a job outside the documented set, shellcheck findings in `run:` scripts | `just ci-lint` with actionlint and shellcheck required (`CI_LINT_REQUIRE_ACTIONLINT=1`) | pre-commit (workflow, action or justfile staged), pre-push, CI `deny/ci-lint` | 2026-12-14: SC2012 three times on ci/b1; 2026-12-17 SC2086 (wave13, 5889dc2b) |
| `crate-boundary` | A crate dependency D14 forbids; `gpui` or `crate::ui` reached from the app's view models and client engine (`src/vm/`, `src/conn/` and what they import), which must stay GPUI-free | `just boundary-check` (`cargo tree`); `just vm-boundary` (clippy of `zookeepr-app` without the `gui` feature, where neither exists) | pre-push, CI `test-policy/boundary-check`, `lint-linux/vm-boundary` | 2026-12-14; the view-model rule was a CI-only test until ROADMAP "Enforce the shared foundations" |
| `job-budget` | A CI job slower than its budget | `ci/budget.sh` (runner time without queueing: CI only) | CI | 2026-12-14 |
| `bindings-drift`, `cargo-deny`, `icons` | Stale committed bindings; a denied licence, source or advisory; stale icon assets | `just bindings-check`, `cargo deny check` (`just lint`), `just icons-check` | CI `lint-linux`, `deny` | — |
| `test:e2e_20::e2e_20_deploy_bridge_full` | A test's own `wsl.exe` refused by the WSL service (`Wsl/Service/0xd0000225`) right after an app was killed | commands go through the shell that holds the distro (`zookeepr_testkit::wsl::hold`), not a new `wsl.exe`; the test, not the app, boots the distro it holds | architecture | 2026-12-18, 2026-12-22 (#22) |
| `infra:*` | GitHub's own failures: container pull, artifact transfer, runner set-up | none possible: reported, never flagged | CI | 2026-12-16: Docker pull (wave13) |
