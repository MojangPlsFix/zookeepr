# AGENTS.md

Rules for contributors and coding agents working on zookeepr. This file loads in every session, so it holds only what
every task needs (`just agent-docs` caps its length). Procedures are skills in `.agents/skills/`, loaded on demand:

| Before you… | Read |
|---|---|
| test a change, call a task done, run native Windows checks, or fix a missed mutant | `.agents/skills/zk-verify/SKILL.md` |
| write, review, evaluate or prune tests | `.agents/skills/zk-test-audit/SKILL.md` |
| add or change a rule, check, skill or this file, or hit the same mistake or CI failure twice | `.agents/skills/zk-rules/SKILL.md` |
| add, change or retire a coding-agent harness | `.agents/skills/zk-add-harness/SKILL.md` |
| start subagents, use worktree slots, merge their work, run the review council, or free disk | `.agents/skills/zk-parallel-agents/SKILL.md` |
| prepare, tag or repair a release | `.agents/skills/zk-release/SKILL.md` |

## Sources of truth

- `docs/DECISIONS.md` is authoritative. When anything else (PLAN, ROADMAP, acceptance files, code) disagrees with
  it, DECISIONS wins. A decision changes only with the user's approval.
- `docs/PLAN.md` is the first design, no longer kept up: only its performance budgets count.
- Tasks: `docs/ROADMAP.md`. Acceptance: `docs/ACCEPTANCE.md`, `docs/acceptance/*.md`, `docs/ui/*`. Test tiers:
  `docs/testing/E2E.md`.
- When a criterion is ambiguous or contradicts `DECISIONS.md`, stop and ask. Don't pick silently.
- A new AC id is the one `just ac-next <AREA>` prints (it reads every branch); `just ac-ids` fails on a duplicate.

## Commands

- Set up once: `just install-tools`, `just fetch`, `just vt-lib`, then `export GHOSTTY_VT_LIB_DIR=$PWD/target/ghostty-vt`.
  Needs `rustup`, `zig` and a C toolchain; `rust-toolchain.toml` pins Rust.
- `just build`, `just dev` (the app with an isolated `.dev-home`), `just fmt`, `just lint`.
- `just test-affected` once after the last edit: every test your change can break, one to three minutes. More only as the `zk-verify`
  skill says; the pull request and the release run everything. `just --list` shows the rest.
- Git hooks run the fast checks on commit and `just precheck` on push. Any `just` recipe installs them. Don't skip them
  to get a push through: CI runs the same checks.

## Crate boundaries (D14, CI-checked with `cargo tree`)

- `ghostty-vt-sys`: FFI bindings and linking only. Only `zookeepr-vt` may depend on it.
- `zookeepr-vt`: the safe wrapper; the only crate that uses `ghostty-vt-sys`.
- `zookeepr-proto`: pure types and frame codec over byte slices. No I/O dependency, no optional I/O feature; never
  depends on `ghostty-vt-sys`, `zookeepr-vt` or `ureq`.
- `zookeepr`: CLI and core daemon.
- `zookeepr-app`: GUI. Never depends on the `zookeepr` crate; reaches every environment through
  `zookeepr core connect`. `src/vm/` and `src/conn/` import no `gpui`; `src/ui/` is rendering only.
- `zookeepr-testkit`: test-only (`publish = false`). Only ever a `[dev-dependencies]` entry; drives the binaries,
  never their crates.
- `unsafe` is denied workspace-wide except in `ghostty-vt-sys`, `zookeepr-vt` and the platform-syscall modules of `zookeepr` (`src/pty/unix.rs`, `src/pty/windows.rs`, `src/pty/windows/**`, `src/ipc/platform/**`) of `zookeepr-app` (`src/wsl_sys.rs`, `src/win_job.rs`, `src/tray_sys/**`, `src/sound_sys/**`, `src/display_sys/**`, `src/motion_sys.rs`, `src/run_sys.rs`, `src/watch_sys.rs`) and the test-only Windows console probe and process/pipe module in `zookeepr-testkit` (`src/probe/windows.rs`, `src/sys_windows.rs`, `src/sys_windows/**`), which opt in with a module-level `#![allow(unsafe_code)]`. Every `unsafe` block carries a `// SAFETY:` comment; deciding code never contains `unsafe`.

## Code rules

- No tokio and no other async runtime. Threads and blocking IO.
- Deciding code is separate from IO: pure functions/state machines decide, thin shells perform the IO.
- Platform code is isolated: `#[cfg]` platform code lives only in `zookeepr/src/pty/` and
  `zookeepr/src/ipc/platform/` (and other `platform/` modules). Thin syscall wrappers are named `sys_*`.
- No abstraction before a second caller. Keep files under 32 KB (`just lint` runs `ci/file-size-check.py`; files in `ci/file-size-allow.txt` may only shrink).
- No new dependency without a stated reason (`docs/research/architecture.md` §12); `cargo-deny` must stay green.
- Copied Herdr files carry a "Derived from herdr-… <path>, Apache-2.0; modified" header (D19).
- What the UI can do an agent can do: a new action comes with its CLI command, or `ci/agent-commands.txt` says why not.
- A change users notice adds one plain line in `changes/<name>.md` (format: `changes/README.md`), not in `CHANGELOG.md`.
- If the website or its interactive demo (`site/`) shows what you changed, change it there too, from real renders.

## Tests

- Every test runs under an isolated `ZOOKEEPR_HOME`, with no real harness homes, credentials or network, and no sleep
  over 100 ms (use an injected clock).
- **Never** change `docs/ui/ui-spec.toml`, an acceptance file, a fixture or an approved golden to make a test pass.
  A value only changes when its decision changes in `DECISIONS.md`, in the same commit.
- Fix a failing test at its cause, never with a longer deadline, a retry, a longer sleep, `#[ignore]` or a quarantine
  entry. Never weaken code or narrow the mutation config to hide a missed mutant.

## Safety on this machine (`docs/dogfooding.md`)

- You likely run inside a terminal of the user's daily-driver zookeepr. Never `zookeepr core stop` it, never add
  `--force`, never `install.sh --uninstall --purge` it, never kill its cores or PTY holders. `core restart` keeps
  terminals, but restart only instances you started.
- Never kill processes by name or pattern (`pkill`, `killall`): other agents and the user run the same programs. Stop
  only the process ids you started.
- Never run a bare dev `zookeepr` against the real home. The `just` recipes isolate it; any other way needs
  `env -u ZOOKEEPR_SOCKET -u ZOOKEEPR_TERMINAL_ID -u ZOOKEEPR_ENV -u ZOOKEEPR_BIN_DIR` and its own `ZOOKEEPR_HOME`.
- Never use `git stash`: every worktree of the repository shares it. Commit work in progress on your branch.
