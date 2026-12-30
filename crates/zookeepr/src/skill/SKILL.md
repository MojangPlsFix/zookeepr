---
name: zookeepr
description: Drive the zookeepr terminal app with the `zookeepr` CLI - list projects, create or remove git worktrees, open terminals, start Claude Code, Codex, Pi, omp, OpenCode or Copilot agents in a worktree, read or send to their terminals, check or wait on agent status. Use when the user mentions zookeepr, or asks to create a worktree or terminal, or to start, message or check another agent while ZOOKEEPR_TERMINAL_ID is set.
---
<!-- zookeepr:managed v1 -->
# zookeepr

If `ZOOKEEPR_TERMINAL_ID` is unset, you are not inside zookeepr: say so and stop.
Run `zookeepr skill` once and follow that guide; it matches the installed zookeepr.
Your own terminal is `$ZOOKEEPR_TERMINAL_ID`. Every command prints JSON; errors carry a `hint`.
If a `zookeepr` command fails with `sandbox_denied`, re-run it with escalated permissions.
