---
name: zk-verify
description: >-
  Choose and run the right zookeepr checks for a change: test tiers, native Windows runs from WSL, the mutation gate,
  and the definition of done. Use when testing a change, before handing off or pushing work, before ticking a ROADMAP
  task, when a mutant is missed, or when a change touches Windows, WSL, UI or dev-tooling code.
---

# Verify a zookeepr change

1. Run `just test-affected`. It maps the changed files to suites, journeys and the UI suite, and says when
   Windows-specific code needs a native run.
2. Run what it lists, narrowest first. CI runs everything; don't run `just test` (the whole workspace) to check one area.
3. Run `just mutants-diff <base>` for changed logic, with the branch point as the base.
4. Run `just precheck` last, on the committed tree.

## Test tiers (`docs/testing/E2E.md` §6)

| Tier | Command |
|---|---|
| Unit tests and `fast_*` targets | `just test-unit [crate]` |
| Integration suites | `just test-int <area>`: core, pty, cli, git, agent, usage, wsl, app, ssh, or a test target's name |
| Journeys | `just e2e <id>`, `just e2e --tier fast`; `just e2e-coverage` for AC traceability |
| UI pixels | `just ui-test [filter]`, then read the `just ui-report` side-by-side |
| Performance | `just perf` |
| Recipes, launch scripts, test helpers, CLI management commands | `just dogfood-check` |

A test that starts `zookeepr` or `zookeepr-app` without the testkit's cleared environment drops the hosting terminal's
variables with `zookeepr_testkit::outside_terminal`.

## Windows, from WSL

`just win-check` (in precheck) only lints. For behaviour, run natively: `ci/win.sh sync`, then `ci/win.sh run lint`,
`ci/win.sh run "test-int <area>"`, `ci/win.sh run "e2e <id>"` or `ci/win.sh run ui-test`.

- `lint` ends with `no such command: deny` when cargo-deny isn't installed on the Windows side. It is the last step, so
  fmt and clippy passed.
- Run one Windows job at a time: a parallel build makes UI and timing tests fail for no other reason.

## Mutation gate (D18a)

- Zero missed mutants in changed code. Fast unit tests kill mutants; logic covered only by e2e tests gets a unit test.
- Never weaken code, and never narrow `.cargo/mutants.toml` or the `mutants` nextest profile. `#[mutants::skip]` needs a
  `// mutants: <reason>` comment. Adding a new logic module's glob is expected.
- Mutation scratch goes in `TMPDIR=$PWD/target/mutants-tmp-<name>`, output in `target/mutants-<name>`; delete both after
  reporting.

## Definition of done (every ROADMAP task, `docs/ACCEPTANCE.md`)

1. Every criterion naming the task's test files, milestone or area passes, for scenarios available at its milestone.
2. `just precheck` is green and `just mutants-diff` shows zero missed mutants.
3. Integration suites and journeys covering the touched area pass, and journey steps cite their AC ids.
4. UI tasks: `just ui-test` passes and the `just ui-report` side-by-side is checked; put its path in the summary.
5. User-visible changes have their line in `changes/`.
6. `human-pending` criteria and `advisory` goldens are listed in the summary; neither counts as passed.
