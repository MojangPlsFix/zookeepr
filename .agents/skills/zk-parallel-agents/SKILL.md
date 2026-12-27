---
name: zk-parallel-agents
description: >-
  Run several coding agents on zookeepr in parallel: worktree slots, subagent briefs and models, merging a wave, the
  review council, and disk cleanup. Use when dispatching subagents that edit code, working inside a zk-wt slot, merging
  agent branches, reviewing a wave before its PR merges, or when builds have filled the disk.
---

# Parallel agents

## Slots

Each agent works in its own git worktree with its own `target/`. Slots are `s1` to `s12`; dependencies come from a shared
sccache. Give the next task to a slot whose `target/` is warm rather than to a new one.

- Orchestrator: `ci/agent.sh new <slot>` creates `../zk-wt/<slot>` on branch `agent/<slot>`; `ci/agent.sh list` shows them;
  `ci/agent.sh done <slot>` removes one after its merge.
- Agent: `eval "$(ci/agent.sh env <slot>)"`, work in the slot, commit to `agent/<slot>`, never push.
- File tools (read, edit, write) resolve relative paths against the main checkout, not the slot. Always pass absolute paths
  under `../zk-wt/<slot>/`.

## Brief a subagent

It sees none of the conversation. Give it the slot's absolute path, the files it owns (no two agents the same one) and the
observable result. Its check is `just test-affected <base>` once after its last edit; merging, Windows, `just precheck` and
pushing are the parent's. For a new acceptance id it runs `just ac-next <AREA>`.

Match the model to the task, and don't use Opus for everything. The user's latest instruction on models wins.

- Search, data collection, mechanical edits: Haiku (`scout`, `sonic`).
- Specified features and fixes: Sonnet or GPT Terra (`openai-codex/gpt-6.1-terra:auto`).
- Open debugging or design, conflict-heavy merges: Opus.

## Merge a wave

1. Merge each `agent/<slot>`, then `ci/agent.sh done <slot>` and delete the branch.
2. `just test-affected` once on the merged tree, native Windows once if it says so (`zk-verify`).
3. Push to a **draft** pull request: CI runs what changed. Hold the review council and fix what it finds.
4. `gh pr ready` runs everything and reports `ci-passed`; `gh pr ready --undo` for more work.
5. `just gc` after the wave.

## Review council

Every wave gets an independent review before its PR merges: Claude Opus plus the cheaper GPT reviewer Sol
(`openai-codex/gpt-6.2-sol`, role `sol-review`), in parallel, on the same diff with the same brief: correctness, drift from
decisions and acceptance, Windows/WSL behaviour, test gaps, security.

- GPT Astra (`openai-codex/gpt-6.3-astra:auto`) is expensive (one wave took about a third of the user's 5-hour quota). It
  reviews only at the end of a milestone, before the milestone's last PR merges. If it hits a limit, stop it, go on with
  the Opus review, and say so in the PR.
- Fix findings that make sense in the wave, before the merge. Note rejected ones with the reason in the PR.

## Disk

- One state of the code is about 8 GB of `target/`, on Windows too, and cargo keeps every earlier one. `ci/win.sh run` and
  `ci/agent.sh env` delete what a later build replaced (`ci/target-prune.py`, not while a cargo builds there); in the Windows
  clone all builds go above 40 GB, so that the next one is cold.
- At most one Windows clone per agent, named `C:\dev\zk-<agent>`
  (`WIN_CLONE`/`WIN_BARE`), deleted when the task ends.
- `just gc` removes every mutation tree and agent target under `target/` and every `C:\dev\zk-*`. Don't run it while an
  agent is still working.
