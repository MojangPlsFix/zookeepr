---
name: zk-rules
description: >-
  Turn a recurring mistake into something that stops it, and decide where guidance belongs: a check, AGENTS.md, a skill
  or a doc. Use when the same mistake or CI failure class happens twice, when the user corrects something already
  discussed, when `just ci-failures` flags a class, or before editing AGENTS.md, docs/RULES.md or a skill.
---

# Write a rule that holds

Prose gets forgotten and costs context in every session. Prefer something that fails.

## 1. Confirm it recurs

`just ci-failures` groups the failures of recent CI runs by class and flags what came back after a green run. That, or a
second correction from the user, is a recurrence. No workflow reports it by itself: the `zk-release` skill has it run
before each release. Fix a one-off without adding a rule. Read the class's row in `docs/RULES.md` first: if an
enforcer exists, find out why it missed this case and extend it.

## 2. Pick the highest level that works

1. Architecture: make the mistake impossible (one owner, one code path).
2. Types: make the wrong state unrepresentable.
3. A check that runs before the push: extend an existing one (`ci/test-policy.py`, `ci/ci-lint.py`, clippy) before adding
   a script. It belongs in `just precheck` and in CI.
4. A test.
5. Prose, only for judgement calls no check can make.

A check needs a seeded violation that it rejects (`--selftest`, or a fixture in `ci/tests/`), and a message that says what
to do instead.

## 3. Record it

Add or extend the row in `docs/RULES.md` (class, mistake, enforcer, where it runs, evidence) in the same PR as the
enforcer. Whoever hits a recurring class does this. A rule that changes behaviour or scope also needs a
`docs/DECISIONS.md` entry, and the user's approval.

## Where prose goes

| It is… | Put it in |
|---|---|
| Needed in nearly every session, and an agent gets it wrong without it | `AGENTS.md` |
| A procedure of several steps, or needed only for one kind of task | A skill in `.agents/skills/` |
| Background, design or evidence | `docs/`, linked from the skill or `AGENTS.md` |
| True of one file | A comment in that file |
| Something the code, `just --list` or a check already says | Nowhere |

Say each thing once. When you add to `AGENTS.md`, look for a line to move out or delete.

## Write or change a skill

- One coherent job per skill, taken from work actually done here: the commands that worked, and the gotchas. Leave out
  what a capable agent already knows.
- `.agents/skills/zk-<name>/SKILL.md`, with `name` equal to the folder. omp and Codex read that directory; Claude Code reads
  `.claude/skills/`, so add the link: `ln -s ../../.agents/skills/zk-<name> .claude/skills/zk-<name>`.
- Only the description is loaded up front and it decides whether the skill is used: say what it does, then "Use when" with
  the situations and words that should trigger it.
- Keep the body far below 500 lines. Put long reference material in a file beside it and say when to read it.
- Add a row to the table in `AGENTS.md`, for tools that don't discover skills.
- Correct a skill when following it went wrong. Delete it when a check replaces it.
- Run `just agent-docs`: it checks the length of `AGENTS.md`, the frontmatter, the links, and that every recipe and path
  named still exists.

These are for people developing zookeepr. The skill zookeepr installs for its users is `crates/zookeepr/src/skill/`.
