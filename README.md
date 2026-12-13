# zookeepr

A minimal, OLED-black terminal multiplexer for coding agents (Claude Code, Codex, OhMyPi, Pi). It runs on Windows (with WSL) and Linux and is written in Rust, using libghostty-vt for terminal emulation. Projects and git worktrees are grouped per environment. Terminals keep running after the window closes, and agents can drive the app through the `zookeepr` CLI.

Status: **planning**. There is no code yet.

- [`docs/DECISIONS.md`](docs/DECISIONS.md): the decision record (authoritative)
- [`docs/PLAN.md`](docs/PLAN.md): the technical design
- [`docs/ROADMAP.md`](docs/ROADMAP.md): milestones and tasks
- [`docs/research/`](docs/research/): research inputs (Herdr, Orca, other ADEs, libghostty, GPUI, usage endpoints)

Inspired by [Herdr](https://github.com/herdrdev/herdr-app) and [Orca](https://github.com/stablyai/orca).

License: Apache-2.0 (planned; the LICENSE file is added in M0).
