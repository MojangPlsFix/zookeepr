---
name: zk-parallel-agents
description: >-
  Run several coding agents on zookeepr in parallel: worktree slots, subagent briefs and models, merging a wave, the
  review council, and disk cleanup. Use when dispatching subagents that edit code, working inside a zk-wt slot, merging
  agent branches, reviewing a wave before its PR merges, or when builds have filled the disk.
---

# Parallel agents

## Slots

Each agent works in its own git worktree with its own `target/`, so nobody builds a peer's half-written edit or waits on
its cargo lock. Slots are `s1` to `s12`; dependencies come from the shared sccache.

- Orchestrator: `ci/agent.sh new <slot>` creates `../zk-wt/<slot>` on branch `agent/<slot>`; `ci/agent.sh list` shows them;
  `ci/agent.sh done <slot>` removes one after its merge.
- Agent: `eval "$(ci/agent.sh env <slot>)"`, work in the slot, commit to `agent/<slot>`, never push.
- File tools (read, edit, write) resolve relative paths against the main checkout, not the slot. Always pass absolute paths
  under `../zk-wt/<slot>/`.

## Brief a subagent

It sees none of the conversation. Give it the slot's absolute path, the files it owns, the observable result, the checks to
run, and what the parent does instead (merging, native Windows runs, pushing). Two agents never own the same file. For a
new acceptance id it runs `just ac-next <AREA>`.

Match the model to the task, and don't use Opus for everything. The user's latest instruction on models wins.

- Search, data collection, mechanical edits: Haiku (`scout`, `sonic`).
- Specified features and fixes: Sonnet or GPT Terra (`openai-codex/gpt-6.1-terra:auto`).
- Open debugging or design, conflict-heavy merges: Opus.

## Merge a wave

1. Merge each `agent/<slot>`, then `ci/agent.sh done <slot>` and delete the branch.
2. Run the checks of the merged tree once (the `zk-verify` skill), native Windows included.
3. Hold the review council, fix what it finds, then open or update the PR.
4. `just gc` after the wave.

## Review council

Every wave gets an independent review before its PR merges: Claude Opus plus the cheaper GPT reviewer Sol
(`openai-codex/gpt-6.2-sol`, role `sol-review`), in parallel, on the same diff with the same brief: correctness, drift from
decisions and acceptance, Windows/WSL behaviour, test gaps, security.

- GPT Astra (`openai-codex/gpt-6.3-astra:auto`) is expensive (one wave took about a third of the user's 5-hour quota). It
  reviews only at the end of a milestone, before the milestone's last PR merges. If it hits a limit, stop it, go on with
  the Opus review, and say so in the PR.
- Fix findings that make sense in the wave, before the merge. Note rejected ones with the reason in the PR.

## Disk

- A Windows debug target is tens of GB. At most one Windows clone per agent, named `C:\dev\zk-<agent>`
  (`WIN_CLONE`/`WIN_BARE`), deleted when the task ends.
- `just gc` removes every mutation tree and agent target under `target/` and every `C:\dev\zk-*`. Don't run it while an
  agent is still working.
