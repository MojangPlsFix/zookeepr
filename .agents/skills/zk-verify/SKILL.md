---
name: zk-verify
description: >-
  Choose and run the right zookeepr checks for a change: the one command after the last edit, test tiers, native Windows
  runs from WSL, the mutation gate, and the definition of done. Use when testing a change, before handing off or pushing
  work, before ticking a ROADMAP task, when a mutant is missed, or when a change touches Windows, WSL, UI or dev-tooling code.
---

# Verify a zookeepr change

| When | Run |
|---|---|
| While editing | one test: `just test-unit <crate>`, `just test-int <area or target>`, `just e2e <id>`, `just ui-test <module>` |
| Once after the last edit | `just test-affected <base>` (your branch point), one to three minutes |
| A module of `ci/mutants-critical.txt` changed | `just mutants-diff <base>` too |
| Each merge | Windows, if `just test-affected` says platform code changed; the push hook runs `just precheck` |
| Pull request | CI: what changed while it is a draft, everything once it is ready |

Nothing on top of this: no whole suites, `just precheck` or Windows per agent. `ci/affected.py` picks by crate; a fix
whose test it did not run becomes a line of its REGRESSIONS. New behaviour is also
tried in the running program: that, not more test runs, found alpha 6's bugs.

- Areas of `test-int`: core, pty, cli, git, agent, usage, wsl, app, ssh. Recipes, launch scripts, test helpers and CLI management
  commands: `just dogfood-check`.
- Use the recipes: `cargo -p` or other features compile the workspace once more, and so does a shell with `CI` set.
- A test that starts `zookeepr` or `zookeepr-app` without the testkit's cleared environment drops the hosting terminal's
  variables with `zookeepr_testkit::outside_terminal`.

## Windows, from WSL

`ci/win.sh sync`, then `ci/win.sh run "test-int <area>"`, `ci/win.sh run "e2e <id>"` or `ci/win.sh run ui-test`, one at a time: a
parallel build makes UI and timing tests fail. (`run lint` ends with `no such command: deny` without cargo-deny there; fmt and
clippy passed.)

The user works on that PC. `ci/win.sh run` puts everything on a desktop of its own, where he sees nothing and which cannot take
his focus. Start no window, console or `explorer.exe` on his by hand
(what a desktop does not keep away: `docs/testing/E2E.md` §2.7). A test that needs the taskbar is skipped there
(`skipped(taskbar)`: the tray icon, `tray_windows`); only if you changed the tray, and with his consent, run it with
`ci/win.sh run --on-my-desktop "test-int tray_windows"`. CI has a taskbar and runs them all.

## Mutation gate (D18a)

- Zero missed mutants in changed code of the critical modules; `mutants-weekly.yml` judges them whole and a third of
  the rest each week (90 %). A new module that
  deletes, writes state, speaks the protocol, resumes or guards joins the list.
- Kill one with a fast unit test of the behaviour. Never weaken code, and never narrow `.cargo/mutants.toml` or the `mutants`
  nextest profile. `#[mutants::skip]` needs a `// mutants: <reason>` comment. Adding a new logic module's glob is expected.

## Definition of done (every ROADMAP task, `docs/ACCEPTANCE.md`)

1. The criteria naming the task's test files, milestone or area pass; journey steps cite their AC ids.
2. The table above is green. UI tasks: read the `just ui-report` side-by-side and put its path in the summary.
3. User-visible changes have their line in `changes/`.
4. `human-pending` criteria and `advisory` goldens are listed in the summary; neither counts as passed.
5. New or changed pictures go to the user as a page in his browser (skill `idea-deck`; `docs/ui/TEST-PLAN.md`, step 2 of "Approve"), never as a list of names.
What he answers `Looks good` to, he approves with one `just ui-golden-approve` line that you give him.
