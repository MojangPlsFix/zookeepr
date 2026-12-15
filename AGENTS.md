# AGENTS.md

Rules for contributors and coding agents working on zookeepr.

## Sources of truth

- `docs/DECISIONS.md` is authoritative. When anything else (PLAN, ROADMAP, acceptance files, code) disagrees with
  it, DECISIONS wins. A decision changes only with the user's approval.
- Design: `docs/PLAN.md`. Tasks: `docs/ROADMAP.md`. Acceptance: `docs/ACCEPTANCE.md`, `docs/acceptance/*.md`,
  `docs/ui/*`. Test tiers: `docs/testing/E2E.md`.
- When a criterion is ambiguous or contradicts `DECISIONS.md`, stop and ask. Don't pick silently.

## Crate boundaries (D14, CI-checked with `cargo tree`)

- `ghostty-vt-sys`: FFI bindings and linking only. Only `zookeepr-vt` may depend on it.
- `zookeepr-vt`: the safe wrapper; the only crate that uses `ghostty-vt-sys`.
- `zookeepr-proto`: pure types and frame codec over byte slices. No I/O dependency, no optional I/O feature; never
  depends on `ghostty-vt-sys`, `zookeepr-vt` or `ureq`.
- `zookeepr`: CLI and core daemon.
- `zookeepr-app`: GUI. Never depends on the `zookeepr` crate; reaches every environment through
  `zookeepr core connect`. `src/vm/` imports no `gpui`; `src/ui/` is rendering only.
- `zookeepr-testkit`: test-only (`publish = false`). Only ever a `[dev-dependencies]` entry; drives the binaries,
  never their crates.
- `unsafe` is denied workspace-wide except in `ghostty-vt-sys`, `zookeepr-vt` and the platform-syscall modules of `zookeepr` (`src/pty/unix.rs`, `src/pty/windows.rs`, `src/pty/windows/**`, `src/ipc/platform/**`) of `zookeepr-app` (`src/wsl_sys.rs`, `src/win_job.rs`, `src/tray_sys/**`) and the test-only Windows console probe and process/pipe module in `zookeepr-testkit` (`src/probe/windows.rs`, `src/sys_windows.rs`, `src/sys_windows/**`), which opt in with a module-level `#![allow(unsafe_code)]`. Every `unsafe` block carries a `// SAFETY:` comment; deciding code never contains `unsafe`.

## Code rules

- No tokio and no other async runtime. Threads and blocking IO.
- Deciding code is separate from IO: pure functions/state machines decide, thin shells perform the IO.
- Platform code is isolated: `#[cfg]` platform code lives only in `zookeepr/src/pty/` and
  `zookeepr/src/ipc/platform/` (and other `platform/` modules). Thin syscall wrappers are named `sys_*`.
- No abstraction before a second caller. Keep files under 32 KB (`just lint` runs `ci/file-size-check.py`; files in `ci/file-size-allow.txt` may only shrink).
- No new dependency without a stated reason (`docs/research/architecture.md` §12); `cargo-deny` must stay green.
- Copied Herdr files carry a "Derived from herdr-… <path>, Apache-2.0; modified" header (D19).
- Record user-visible changes in `CHANGELOG.md` (Keep a Changelog).

## Tests

- Every test runs under an isolated `ZOOKEEPR_HOME`, with no real harness homes, credentials or network, and no sleep
  over 100 ms (use an injected clock).
- Never run a bare dev `zookeepr` against your real home; use `just dev` (`ZOOKEEPR_HOME=$PWD/.dev-home`).
- Test tiers (`docs/testing/E2E.md` §6): unit tests and `fast_*` targets (`just test-unit`), integration suites
  (`just test-int <area>`), e2e journeys (`just e2e <id>`, `just e2e --tier fast`, `just e2e-coverage`), and the UI
  pixel suite (`just ui-test`, `just ui-report`).
- **Never** change `docs/ui/ui-spec.toml`, an acceptance file, a fixture or an approved golden to make a test pass.
  A value only changes when its decision changes in `DECISIONS.md`, in the same commit.
- Fix a failing journey at its cause, never with a longer deadline, a retry, a sleep over 100 ms, `#[ignore]` or a
  quarantine entry.

## Mutation gate (D18a)

- `just mutants-diff` must show zero missed mutants in your changed code. Fast unit tests kill mutants; logic covered
  only by e2e tests gets a unit test.
- **Never** weaken code, add `#[mutants::skip]` without a `// mutants: <reason>` comment, or narrow
  `.cargo/mutants.toml` / the `mutants` nextest profile to hide a missed mutant. Adding a new logic module's glob is
  expected.

## Definition of done (every ROADMAP task, `docs/ACCEPTANCE.md`)

1. Every criterion naming the task's test files, milestone or area passes.
2. Gates are green: fmt, clippy `-D warnings`, `cargo-deny`, notices, crate-boundary checks.
3. `just mutants-diff` shows zero missed mutants in changed code.
4. Integration suites and journeys covering the touched area pass, and journey steps cite their AC ids.
5. UI tasks: `just ui-test` passes and the `just ui-report` side-by-side is checked; put its path in the summary.
6. `human-pending` criteria and `advisory` goldens are listed in the summary; neither counts as passed.
7. Criteria apply only to scenarios and features available at the task's milestone.
