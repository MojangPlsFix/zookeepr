# AGENTS.md

Rules for contributors and coding agents working on zookeepr.

## Sources of truth

- `docs/DECISIONS.md` is authoritative. When anything else (PLAN, ROADMAP, acceptance files, code) disagrees with
  it, DECISIONS wins. A decision changes only with the user's approval.
- Design: `docs/PLAN.md`. Tasks: `docs/ROADMAP.md`. Acceptance: `docs/ACCEPTANCE.md`, `docs/acceptance/*.md`,
  `docs/ui/*`. Test tiers: `docs/testing/E2E.md`.
- When a criterion is ambiguous or contradicts `DECISIONS.md`, stop and ask. Don't pick silently.
- A new AC id is the one `just ac-next <AREA>` prints (it reads every branch); `just ac-ids` fails on a duplicate.

## Commit rules (`docs/RULES.md`)

- Git hooks run the CI checks locally: pre-commit (fmt, file sizes, AC ids, byte-exact files, workflow shape) and
  pre-push (`just precheck`, Windows clippy included). Any `just` recipe installs them; `SKIP_ZK_HOOKS=1` skips one
  run, and CI still runs everything. Run `just precheck` before handing work off.
- `docs/RULES.md` pairs every recurring mistake with what enforces it. When a CI failure class recurs (two or more
  runs: `just ci-failures`, or a `recurring CI failure: <class>` issue), whoever hits it adds an enforcer and its
  ledger row in the same PR, at the highest level that works: architecture, types, a check that runs before the push,
  a test; prose here only for judgement calls.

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
- `unsafe` is denied workspace-wide except in `ghostty-vt-sys`, `zookeepr-vt` and the platform-syscall modules of `zookeepr` (`src/pty/unix.rs`, `src/pty/windows.rs`, `src/pty/windows/**`, `src/ipc/platform/**`) of `zookeepr-app` (`src/wsl_sys.rs`, `src/win_job.rs`, `src/tray_sys/**`, `src/motion_sys.rs`) and the test-only Windows console probe and process/pipe module in `zookeepr-testkit` (`src/probe/windows.rs`, `src/sys_windows.rs`, `src/sys_windows/**`), which opt in with a module-level `#![allow(unsafe_code)]`. Every `unsafe` block carries a `// SAFETY:` comment; deciding code never contains `unsafe`.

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
- Before a push, run what the change touches: `just test-affected` (ci/affected.sh maps changed files to suites,
  journeys and the UI suite, and says when Windows-specific code needs a native run). CI runs everything.
- Test tiers (`docs/testing/E2E.md` §6): unit tests and `fast_*` targets (`just test-unit`), integration suites
  (`just test-int <area>`), e2e journeys (`just e2e <id>`, `just e2e --tier fast`, `just e2e-coverage`), and the UI
  pixel suite (`just ui-test`, `just ui-report`).
- **Never** change `docs/ui/ui-spec.toml`, an acceptance file, a fixture or an approved golden to make a test pass.
  A value only changes when its decision changes in `DECISIONS.md`, in the same commit.
- Fix a failing journey at its cause, never with a longer deadline, a retry, a sleep over 100 ms, `#[ignore]` or a
  quarantine entry.

## Dogfooding (`docs/dogfooding.md`)

- You likely run inside a terminal of the user's daily-driver zookeepr. Never `zookeepr core stop` it (inside its
  terminals it is refused; never add `--force`), never `install.sh --uninstall --purge` it, never kill its cores or
  PTY holders. `core restart` keeps terminals, but restart only instances you started.
- Dev commands run without the hosting terminal's variables: use the `just` recipes, which drop `ZOOKEEPR_SOCKET`,
  `ZOOKEEPR_TERMINAL_ID`, `ZOOKEEPR_ENV` and `ZOOKEEPR_BIN_DIR` (and that bin dir from `PATH`). A dev binary run any
  other way gets `env -u ZOOKEEPR_SOCKET -u ZOOKEEPR_TERMINAL_ID -u ZOOKEEPR_ENV -u ZOOKEEPR_BIN_DIR` first: an explicit
  `ZOOKEEPR_SOCKET` wins over `ZOOKEEPR_HOME`.
- A test that starts `zookeepr` or `zookeepr-app` without the testkit's cleared environment drops them with
  `zookeepr_testkit::outside_terminal`.
- Changes to recipes, launch scripts, test helpers or the CLI's management commands: run `just dogfood-check`.

## Disk

- Build output is the disk cost; a Windows debug target of this workspace is tens of GB. Keep at most one Windows
  clone per agent, named `C:\dev\zk-<agent>` (`WIN_CLONE`/`WIN_BARE`), and delete it when the task ends.
- Parallel agents each get a worktree slot (`ci/agent.sh new|env|done s1…s12`): their own checkout and `target/`, so
  no agent builds a peer's half-written edit or waits on another build's cargo lock. Dependencies come from the shared
  sccache, `CARGO_BUILD_JOBS`/`NEXTEST_TEST_THREADS` keep the machine responsive, and the agent commits to
  `agent/<slot>` (never pushes); the orchestrator merges and runs `ci/agent.sh done <slot>`. File tools (read/edit/
  write) resolve relative paths against the main checkout, not the slot: always pass absolute paths under
  `../zk-wt/<slot>/`.
- Mutation scratch goes in `TMPDIR=$PWD/target/mutants-tmp-<name>` and outputs in `target/mutants-<name>`; delete both
  once the result is reported.
- Never kill processes by name or pattern (`pkill`, `killall`, `pkill -f`): other agents run the same programs.
  Stop only the process ids you started.
- Never use `git stash` in a slot: the stash is shared by every worktree of the repository, so another agent's
  `stash pop` takes yours. Commit work in progress on your branch instead.
- `just gc` removes every mutation tree and agent target under `target/` and every `C:\dev\zk-*`; run it after each
  wave.

## Getting started

- Toolchain: `rustup` (the pinned toolchain installs itself from `rust-toolchain.toml`), `zig` (builds C code for the
  static musl core, `just build-musl`) and a C toolchain. `just install-tools` installs the pinned cargo tools
  (nextest, mutants, deny, about, xwin, bindgen-cli).
- Terminal library: `just fetch` downloads the SHA-256 pinned libghostty-vt sources into `third_party/`, then
  `just vt-lib` builds `libghostty-vt.a` into `target/ghostty-vt/<target>/`. Point `GHOSTTY_VT_LIB_DIR` at that
  directory (e.g. `target/ghostty-vt`) when cargo builds `ghostty-vt-sys`.
- Build and run: `just build` (debug workspace), `just dev` (app under WSLg with an isolated `.dev-home`),
  `just wslg-soft` (same on software GL).
- Checks: `just fmt`, `just lint` (format, clippy `-D warnings`, cargo-deny, file sizes), `just boundary-check`,
  `just mutants-diff <base>` (the mutation gate on your diff). Run `just --list` for everything else.
- Tests by tier: `just test-unit [crate]` (unit + `fast_*`), `just test-int <area>` (core, pty, cli, git, agent,
  usage, wsl, app), `just e2e <id>` / `just e2e --tier fast|full`, `just ui-test` + `just ui-report`, `just perf`;
  `just test-affected` picks the right ones for your change. `just test` runs the whole workspace.
- Windows (from WSL): `ci/win.sh preflight|sync|run <recipe>` syncs the checkout into the Windows clone and runs a
  recipe there; `just win`, `just win-test-int`, `just win-e2e` and `just win-check` wrap it. Clean up with `just gc`
  (see Disk).
- Parallel agents: `ci/agent.sh new <slot>`, then `eval "$(ci/agent.sh env <slot>)"` and work in `../zk-wt/<slot>`
  on branch `agent/<slot>`; `ci/agent.sh list` shows slots, `ci/agent.sh done <slot>` is the orchestrator's.

## Review council

- Every wave (a collection of merged tasks) gets an independent review before its PR merges, by Claude Opus
  (`anthropic/claude-opus-5-5`) plus a second, cheaper GPT reviewer, Sol (`openai-codex/gpt-6.2-sol`, role `sol-review`), in
  parallel on the same diff with the same brief (correctness, decisions/acceptance drift, Windows/WSL behaviour, test
  gaps, security). GPT Astra (`openai-codex/gpt-6.3-astra:auto`) is expensive (one wave review used about a third of
  the user's 5-hour quota): it reviews only at the end of a milestone, before the milestone's last PR merges.
- Findings that make sense are fixed in the wave before merge; rejected ones are noted with the reason in the PR. If
  Astra hits a token or usage limit, stop it and proceed on the Opus review (which is always awaited); say so in the
  PR.
- Subagent models by task: Opus for open debugging/design and conflict-heavy merges, Sonnet for well-specified
  features with finished ACs, Haiku (`scout`/`sonic`) for search, data collection and mechanical edits.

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

## Release checklist

Releases are cut by pushing a tag `v<semver>`; alpha builds are `v0.1.0-alpha.N`. Every release, alphas included, is
published as the latest GitHub release, never a prerelease, since the one-line installs use `/releases/latest/`
(DECISIONS 2026-12-20; revisited at a stable 1.0); a version with a `-` suffix still counts as a pre-release for the
e2e gate. `release.yml` runs on the tag; `workflow_dispatch` on a branch is a dry run that does everything except
`publish`. Before tagging:

1. `CHANGELOG.md` has the version's section (the release notes come from it, `ci/release-notes.sh`).
2. The wave/milestone review council has finished and the ROADMAP items for the release are ticked.
3. `just lint`, `just notices-check`, `just licenses-check`, `just installers-check` and `just icons-check` are green.
4. Manual and `human-pending` evidence is recorded in `docs/checklists/release-evidence.md` (created by M5.X4;
   spike evidence stays in `docs/spikes/*.md`).

`release.yml` gates, all of which `publish` needs: `linux` (`just dist`, `just no-test-hooks`, artifact manifest),
`smoke-linux` (Ubuntu 22.04 runtime packages), `windows` (`just dist`, import check, `zookeepr-app --smoke`,
`just no-test-hooks`), `e2e-gate` (green `e2e-linux-full`, `e2e-windows-full` and `e2e-wsl` of the tagged commit,
dispatching `e2e-nightly.yml` if none) and `mutation-gate` (at least 90 % caught from the `mutants-nightly.yml`
shards of the tagged commit, plus the skips check). The gates can take hours. Any failure means no release is created:
fix the cause on the branch and tag a new `-alpha.N`; never retag, and never loosen a gate to publish.
