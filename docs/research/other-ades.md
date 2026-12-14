> Non-authoritative research. Superseded by docs/DECISIONS.md wherever they conflict.

# Other ADEs and agent multiplexers: what to copy, what to avoid

> **Research input, not authoritative.** This was written during planning on 2026-12-13. Where it disagrees with [`../DECISIONS.md`](../DECISIONS.md), the decision record wins. Superseded topics include: PTYs in the GUI process, the `zk`/`ZK_*` names, the `zk guest`/`zk-host` relay, passive-only usage, the right agent panel and `~/.cache` deploy paths. See [`../PLAN.md`](../PLAN.md) for the current design.

Survey date: 2026-12-13. Scope: desktop "agentic development environments" (ADEs), agent multiplexers and the agent features of editors and terminals, judged against zookeepr's constraints. Those constraints are: terminal-only, no chat view, no ACP, no remoting, Windows + WSL + Linux, potato-friendly, a persistent core daemon, auto-resume, tabs instead of splits, sibling `<repo>.worktrees/<name>` worktrees, Orca-style usage display, the `zookeepr` CLI, and Apache-2.0.

Facts come from each project's own docs or repo unless marked. Two comparison guides by Caprock (caprock.dev) are a competitor's marketing; this doc uses them only for platform and issue-count facts that link to primary sources. Unverified claims are marked `[INFERENCE]`.

---

## TL;DR

1. **The market has converged on one model:** a worktree per task, a sidebar that groups agents by project, a needs-input/done signal, setup/teardown scripts that receive *root / worktree path / name* env vars, and a CLI or MCP so agents can drive the app. zookeepr's plan already matches it. The differentiators left on the table are **native Windows + WSL that actually performs**, **reliable status**, and **low footprint**. Almost every competitor fails at least one of these.
2. **Windows is the most-requested missing feature in the category:**
   - cmux: [#1012](https://github.com/manaflow-ai/cmux/issues/1012), plus Linux [#330](https://github.com/manaflow-ai/cmux/issues/330) with 168+ thumbs-up.
   - Paradev/Superset: [#499](https://github.com/ParadevAI/Paradev/issues/499) and [#5209](https://github.com/ParadevAI/Paradev/issues/5209).
   - Claude Squad: [#275](https://github.com/smtg-ai/claude-squad/issues/275).
   - Conductor, Crystal and Sculptor have no Windows build at all.
   - Of the tools that do ship on Windows, Orca's WSL path is its most-reported performance area: [#9300](https://github.com/stablyai/orca/issues/9300), [#11363](https://github.com/stablyai/orca/issues/11363), [#35660](https://github.com/stablyai/orca/issues/35660), [#28167](https://github.com/stablyai/orca/issues/28167), [#53572](https://github.com/stablyai/orca/issues/53572).
3. **Hook-based status is flaky:** stuck "Running", false "Needs input", and subagent waits misreported ([cmux #1027](https://github.com/manaflow-ai/cmux/issues/1027), open since March 2026 with 5 unmerged fix PRs). Paradev ships a manual **Clear Status** button to compensate. This validates zookeepr's **OSC 7501-only** decision. Add the escape hatch anyway.
4. **Persistence via a background terminal owner is now table stakes:**
   - Paradev: terminals survive quit and update; "Quit Completely" kills them.
   - Conductor: a detached Bun sidecar survives restarts.
   - Herdr: herdr-core.
   - Claude Code agent view: a supervisor process.
   - All of them pair this with **resume-by-session-id after reboot**. zookeepr's user decisions 1 and 2 are mainstream, not exotic.
5. **Concrete deltas for the plan** (details in [Implications](#implications-for-the-zookeepr-plan)):
   - read **`.worktreeinclude`** (the convention shared by Claude Code, Conductor and Caprock) instead of a bespoke `copy` list;
   - export `ZOOKEEPR_ROOT_PATH`/`_WORKTREE_PATH`/`_WORKTREE_NAME`/`_PORT` (10-port block);
   - make the agent wait for setup;
   - fetch the base before creating a worktree;
   - add an **attention queue** at the top of the sidebar instead of re-sorting the tree;
   - make `agent.next_blocked` cycle blocked agents only, oldest first, independent of sort;
   - notifications that focus the terminal when clicked and show the 7501 `msg`;
   - an explicit "Quit and stop all terminals" action;
   - **no automatic worktree cleanup, ever**.

---

## Landscape status (December 2026)

| Status | Tools |
|---|---|
| Active, local, terminal-centric | Herdr (app + core), cmux (macOS app; Linux TUI), Warp, workmux, agent-deck, Claude Squad (slow: last release v1.0.20, Aug 2026), Claude Code agent view, Zed terminal threads |
| Active, local, chat-centric (agent runs behind a chat UI) | Conductor, Paradev (ex-Superset), Orca (terminal *and* chat), Emdash Classic, Jean, Xum (ex-Coder Mux), Nimbalyst, Sculptor, T3 Code, VS Code Agents window, Grok Build (ex-Cursor) Agents Window, Caprock |
| Dead, deprecated or pivoted | **Terragon** shut down 2026-02-09 (OSS snapshot, Apache-2.0). **Crystal** deprecated Feb 2026 in favour of Nimbalyst. **Vibe Kanban**: company (bloop) shut down 2026-04-10, community-maintained. **Emdash Classic**: "new development has moved to Emdash 2.0" (cloud). **Conductor**: acquired by Meta 2026-11-04, cloud shut down, local app "is back" since 2026-11-13. **Cursor**: renamed **Grok Build** 2026-11-30 and rewritten. **Superset**: renamed **Paradev** (Oct 2026). **Coder Mux**: renamed **Xum** after a trademark complaint. |

Lesson from the churn: **local tools that depend on a company's cloud die with the company.** zookeepr has no server component, so it cannot die this way.

---

## Per-tool notes

### Conductor (conductor.build)
A Mac-only, closed-source app built around chat with bundled harnesses: the Claude Agent SDK, Codex, Cursor, OpenCode via ACP, Muse and Antigravity.
- **Stack history:** it was Tauri 2 + React + a Rust core + Bun runners ([performance.dev](https://performance.dev/the-conductor-rewrite)). A Dec-2026 static audit of v0.103.0 shows a migration to **Electron 45 + a Rust/Swift `conductor-native-server` + a detached Bun `conductor-runtime` sidecar** that survives app restart and update, with a drain/handover of superseded runners ([OpenAgents audit](https://github.com/OpenAgentsInc/openagents/blob/main/docs/research/conductor/README.md)).
- **Worktrees:** under `~/conductor/workspaces/<repo>/<city-name>`. Each branches from `origin/<default>` **after fetching origin**. On the first chat, the agent is told to rename the branch to match the task.
- **Scripts:** setup and archive scripts, plus "Actions" (Run button) with a **Nonconcurrent** run mode for projects with fixed ports. Stop sends SIGTERM to the process group, then SIGKILL after 5 s.
- **Files and ports:** "Files to copy" uses `.worktreeinclude`. `CONDUCTOR_PORT` allocates **10 ports per workspace**. A gitignored `.context/` holds notes ([scripts](https://www.conductor.build/docs/reference/scripts), [worktrees](https://www.conductor.build/docs/concepts/git-worktrees)).
- **Memory:** it **kills idle agent processes and resumes them via `--resume <uuid>`** to reclaim memory.
- **Other:** it shows Claude account usage and has custom completion sounds ([0.93.0](https://www.conductor.build/changelog/0.93.0-conductor-is-joining-meta)).
- **Take:** port block, fetch-then-branch, `.worktreeinclude`, process-group stop.
- **Avoid:** Mac-only, chat-first, a 584 MB bundle.

### Paradev (formerly Superset, superset.sh)
An MIT Electron app. macOS is the supported target, the Linux AppImage is "experimental", and there is **no Windows build** ([README](https://github.com/superset-sh/superset)). It runs any CLI agent in a terminal or as a chat.
- **Worktrees:** `~/.superset/worktrees/<project>/<branch>` ([worktree-cleanup table](https://github.com/gregkop/worktree-cleanup/blob/main/references/agent-locations.md)).
- **Scripts:** `.paradev/config.json` with `setup`/`teardown`/`run`, layered over a per-user override and a `config.local.json` that has `before`/`after` arrays. Env vars are `SUPERSET_ROOT_PATH`/`_WORKSPACE_NAME`/`_WORKSPACE_PATH`. An experimental "**wait for setup before starting agents**" setting exists. When teardown fails, **Delete Anyway** is offered ([scripts](https://docs.superset.sh/setup-teardown-scripts)).
- **Status:** comes from **hooks and command wrappers installed into each agent's config**. The docs ship a **Clear Status** action for stuck indicators ([agent status](https://docs.paradev.com/agent-status)).
- **Persistence:** terminals belong to a **background terminal daemon** and survive window close, quit and update. A separate **"Quit Paradev Completely"** ends them. After a reboot, Claude Code and Codex sessions can be resumed ([keep agents running](https://docs.paradev.com/keep-agents-running)).
- **Control and usage:** a CLI, SDK and MCP server, plus a Usage page.

### Crystal → Nimbalyst
- **Crystal:** MIT, Electron/TypeScript, worktrees in `<repo>/worktrees/<name>`. Deprecated Feb 2026; the last release was v0.3.5, macOS and Linux only ([releases](https://github.com/stravu/crystal/releases)).
- **Nimbalyst (successor):** MIT, TypeScript desktop app for macOS/Windows/Linux. It adds WYSIWYG markdown and diagram editors, a session kanban and import of Claude Code sessions, and sends PostHog analytics ([repo](https://github.com/nimbalyst/nimbalyst), [Caprock comparison](https://caprock.dev/guides/crystal-alternatives)). It is chat- and editor-centric, so it is far outside zookeepr's scope.
- **Take:** worktrees *inside* the repo are an anti-pattern.

### Claude Squad (smtg-ai)
A Go TUI over **tmux**, AGPL-3.0, binary `cs`.
- **Worktrees:** `~/.claude-squad/worktrees/<branch>_<hex>`.
- **Status:** it captures the pane with `tmux capture-pane`, **hashes the content to detect "updated"**, and for Claude **string-matches the prompt text "No, and tell Claude what to do differently"** (`session/tmux/tmux.go:246-263`).
- **Keys:** `n`/`N` new (with prompt), `↵` attach, `ctrl-q` detach, `s` commit and push, `c` checkout (commit + pause), `r` resume, `tab` preview/diff, plus an `--autoyes` mode.
- **Windows:** the native binary fails because `creack/pty` is unsupported there ([#275](https://github.com/smtg-ai/claude-squad/issues/275)).
- **Take:** the minimal key set, and pause/resume.
- **Avoid:** screen scraping.

### cmux (manaflow-ai)
A native **Swift/AppKit macOS app embedding libghostty**. GPL-3.0; the server parts are BUSL. Windows and Linux are waitlisted, and the separate Rust "cmux TUI" ships for Linux only ([Caprock](https://caprock.dev/guides/cmux-windows)).
- **Sidebar and notifications:** vertical tabs show **git branch, linked PR, cwd, listening ports and the latest notification text**. **Notification rings** mark panes; a notification panel and **⌘⇧U "jump to latest unread"** cover the rest. The author's motivation: Claude's own notification body is always "Claude is waiting for your input", with no context ([README](https://github.com/manaflow-ai/cmux)).
- **Status:** read from OSC 9/99/777, `cmux notify` and installed hooks (`cmux hooks setup`). It is the subject of the long-running flakiness bug [#1027](https://github.com/manaflow-ai/cmux/issues/1027).
- **Restore:** layout, cwd and scrollback are restored on relaunch, with live processes only via opt-in tmux/zellij. Agent sessions resume from hook-saved IDs.
- **Resume safety:** custom resume commands auto-run only when trusted (signed prefixes). **Secret-looking env keys are stripped** before a resume binding is stored. `autoResumeAgentSessions` can be turned off.
- **Control:** a socket API and CLI.

### Vibe Kanban (BloopAI)
A Rust (axum) backend + React web UI, run via `npx`, Apache-2.0. Kanban issues → workspaces → agents with a log/chat view, plus an **MCP server** ([MCP docs](https://vibekanban.com/docs/integrations/vibe-kanban-mcp-server)).
- **Worktrees:** in **temp dirs**: `/var/tmp/vibe-kanban/worktrees` on Linux, `$TMPDIR` on macOS.
- **User complaints:** configurable paths ([#1620](https://github.com/BloopAI/vibe-kanban/issues/1620), [#1830](https://github.com/BloopAI/vibe-kanban/issues/1830)), and Windows/WSL path breakage: a WSL path mix-up ([#204](https://github.com/BloopAI/vibe-kanban/issues/204)), 8.3 short names ([#1598](https://github.com/BloopAI/vibe-kanban/issues/1598)) and another drive ([#1244](https://github.com/BloopAI/vibe-kanban/issues/1244)).
- **Status:** the company shut down 2026-04-10 ([blog](https://vibekanban.com/blog/shutdown)).

### Sculptor (Imbue)
Python backend + TypeScript UI (repo languages: Python 10.6 MB, TS 7.0 MB), MIT, open-sourced Nov 2026.
- **Platforms:** Mac (Apple Silicon) and Linux; **no Windows**.
- **Model:** chat-first, with workspace = isolated worktree. Docker containers are an *experimental* backend. Integrated harnesses are Claude Code and Pi, and "any terminal-based agent" can run ([README](https://github.com/imbue-ai/sculptor)).
- **Relevance:** low. Its bundled skills (fix-bug, spec) are a distribution idea zookeepr already has (a skill/guide shipped with the CLI).

### Emdash Classic (generalaction)
Electron/TypeScript, Apache-2.0, macOS/Windows/Linux, local SQLite, optional telemetry.
- **Worktrees:** default root `~/emdash/worktrees`, overridable per project and per machine.
- **`.emdash.json`:** `preservePatterns` (copies `.env`-like ignored files), `shellSetup` and `scripts.{prepare,setup,run,teardown}`.
- **Env vars:** `EMDASH_TASK_ID/NAME/PATH`, `EMDASH_ROOT_PATH`, `EMDASH_DEFAULT_BRANCH` and **`EMDASH_PORT` (10-port range)**, exported to **every terminal and agent**, not only to scripts ([project settings](https://emdash.com/docs/project-config)).
- **Status:** "marked entries" are added to agent user configs as hooks. Optional **tmux** keeps processes alive across disconnects.
- **Issues:** WSL agent detection [#2140](https://github.com/generalaction/emdash/issues/2140); "pull before making worktree" [#1970](https://github.com/generalaction/emdash/issues/1970); "requires origin for local-only repos" [#451](https://github.com/generalaction/emdash/issues/451). Its own `.scratch/performance-footprint` issues target terminal output streaming and retention costs ([repo](https://github.com/generalaction/emdash)).

### Jean (coollabsio)
A Go app on MyGo (system webview) with React 19, xterm.js and Pierre Diffs, Apache-2.0.
- **Platforms:** macOS tested; "Windows: Not fully tested"; Linux community-tested.
- **Model:** chat sessions per worktree (Plan/Build/Yolo modes), a multi-dock terminal, and GitHub/Linear/Sentry integrations. "Mr. Robot" polls issues and auto-creates worktrees. A headless `jean-server` offers web access. It has "usage and token tracking" ([README](https://github.com/coollabsio/jean)).
- **Relevance:** the opposite of minimal.

### Terragon (dead)
A cloud background-agent orchestrator, shut down 2026-02-09 ([terragonlabs.com](https://terragonlabs.com/)). It is cloud-only, so nothing transfers to zookeepr beyond the platform-risk lesson.

### Warp (ADE)
Rust with its own GPU UI framework (MIT); the app is AGPL-3.0 and runs on macOS/Windows/Linux. It has its own agent plus "**universal agent support**", which auto-detects 16 third-party CLI agents (Claude, Codex, OpenCode, Pi, Copilot…).
- **Agent features:** an agent toolbelt, a rich input editor (`Ctrl+G`), code-review comments, and **vertical tabs with live agent status**.
- **Notifications:** only for Claude/OpenCode (Warp plugin) and Codex (native config). Antigravity reports through structured notifications ([CLI agents](https://docs.warp.dev/agents/cli-agents/overview/)).
- **Worktrees:** Warp detects them but does not create or manage them; the docs tell you to run `git worktree add ../…` ([worktrees](https://docs.warp.dev/code/git-worktrees/)).
- **Remote Control:** publishes sessions to other devices. That is remoting, so it is out of scope.
- **Take:** vertical-tab status for third-party agents with zero config is the UX bar. Warp needs per-agent plugins for notifications; zookeepr gets them free from 7501.

### Zed (agent panel + Terminal Threads)
Rust/GPUI, GPL-3.0 editor (GPUI itself is Apache-2.0), native Windows and WSL projects.
- **Terminal Threads:** run any agent CLI in a terminal tracked in a **Threads Sidebar grouped by project**. **A BEL in an unfocused terminal triggers an OS notification**; clicking it focuses the terminal. `agent.terminal_init_command` auto-runs e.g. `claude` ([terminal threads](https://zed.dev/docs/ai/terminal-threads)).
- **Worktrees:** created from the title bar in **detached HEAD**. A **`create_worktree` task hook** gets `ZED_WORKTREE_ROOT` and `ZED_MAIN_GIT_WORKTREE`. Archiving a thread saves the worktree's git state and removes it from disk; restoring recreates it.
- **Switching:** a `Ctrl+Tab` switcher over recent threads ([parallel agents](https://zed.dev/docs/ai/parallel-agents)).
- **Persistence:** terminal threads are re-created on reopen (the init command re-runs), so processes do not survive.
- **Terminal:** `alacritty_terminal` `[INFERENCE]`.
- **Take:** BEL → notification as a universal fallback, and the MRU `Ctrl+Tab` switcher.

### Grok Build (formerly Cursor) Agents Window
Closed source. Cursor was renamed Grok Build on 2026-11-30 and "rewritten from scratch … 3-10x faster and uses less memory" ([heise](https://www.heise.de/en/news/AI-coding-Cursor-folds-into-Grok-Build-11544347.html)).
- **Worktrees:** `~/.cursor/worktrees/<repo>/<name>` (not configurable). Setup comes from `.cursor/worktrees.json` with **`setup-worktree-unix` / `setup-worktree-windows` / `setup-worktree`** (commands or a script path; `ROOT_WORKTREE_PATH` env).
- **Cleanup:** **automatic, capped at 25 worktrees per machine**, and it "**does not read git status**", so uncommitted work is deleted ([worktrees doc](https://cursor.com/docs/configuration/worktrees)).
- **Other:** `/best-of-n` runs one prompt across N models in N worktrees.
- **Take:** per-OS setup keys.
- **Avoid:** count-based auto-deletion.

### VS Code Agents window / agent sessions
MIT (Code-OSS), all platforms, WSL via Remote-WSL. The Agents window has a sessions list with status and change stats, a **Branch vs New Worktree** isolation choice with a **base-branch picker**, Alt+Enter to "send in background", drafts, an "Inbox grouping", and a grid of sessions ([agents window](https://code.visualstudio.com/docs/agents/run/agents-window)). It runs Copilot, Copilot CLI and other harnesses. The git extension's default worktree location is **`<parent>/<repo>.worktrees/<name>`** ([worktree-cleanup table](https://github.com/gregkop/worktree-cleanup/blob/main/references/agent-locations.md), citing `extensions/git/src/repository.ts`). That is exactly zookeepr's decision 5, so worktrees made by either tool land in the same place.

### Claude Code agent view (first-party, new)
`claude agents` (since May 2026) is a full-terminal list of background sessions **grouped Ready-for-review > Needs input > Working > Completed**.
- **Peek and reply:** `Space` peeks at the latest output or the pending question and lets you reply without attaching. `Enter`/`→` attaches; `←` detaches.
- **List management:** `Ctrl+T` pins, `Shift+↑/↓` reorders manually, `Alt+1..9` attaches by index, and filters such as `s:blocked`.
- **Supervisor:** keeps sessions alive without a terminal and survives sleep. **Sessions show as failed or stopped after shutdown** until resumed.
- **Summaries:** row text comes from a **Haiku-class model that spends the user's quota**.
- **Other:** a `--json` output and PR-status colouring ([agent view](https://code.claude.com/docs/en/agent-view)).
- **Worktrees:** `<repo>/.claude/worktrees/<name>`, which also reads **`.worktreeinclude`** ([.claude directory](https://code.claude.com/docs/en/claude-directory)).
- **Take:** needs-input-first grouping, stable manual order, and showing the question text.
- **Avoid:** LLM summaries.

### Ghostty itself
Ghostty 1.4.0 (2026-10-27) adds **no multiplexer or agent UI** and still has no Windows app ([release notes](https://ghostty.org/docs/install/release-notes/1-4-0)). The relevant pieces are in **libghostty-vt**:
- the OSC 7501 Program Status Protocol ([PR #14560](https://github.com/ghostty-org/ghostty/pull/14560));
- `GHOSTTY_SURFACE_ID` exported to child processes (a per-terminal identity, the same pattern as zookeepr's caller identity);
- hidden tabs releasing their GPU resources (385 → 18 MiB with 20 hidden tabs on macOS);
- the renderer sleeping when idle;
- idle scrollback compression (70-90 % RSS savings, macOS and 64-bit Linux).

All of these are directly relevant to a potato-friendly tab UI.

### tmux-based: agent-deck, workmux
- **agent-deck:** Go + Bubble Tea on tmux, MIT, macOS/Linux/**WSL** (run inside WSL, "not in PowerShell").
  - **Status:** from hooks where available, otherwise **screen reading**. Its table shows omp and Copilot as screen-only.
  - **Resume:** resumes conversations on restart for most harnesses.
  - **Control:** `session send` (types into a session), `session output`, `launch` (agents start agents), conversation fork and handoff.
  - **Other:** a cost/quota dashboard, plus a "conductor" watcher that reports via Telegram or Slack, which is remoting and out of scope ([README](https://github.com/asheshgoplani/agent-deck)).
- **workmux:** Rust, MIT, tmux/zellij/kitty/WezTerm backends.
  - **Worktrees:** a **sibling `<project>__worktrees/<name>` default** (`worktree_dir` supports `~` and `{project}`).
  - **`.workmux.yaml`:** hooks `post_create`/`pre_merge` (abort on fail)/`pre_remove`, `files: copy/symlink`, and **`base_branch: auto`** (configured main → `origin/HEAD` → main/master, no fetch).
  - **Hook env:** `WM_WORKTREE_PATH`/`WM_PROJECT_ROOT`.
  - **Lifecycle:** `workmux merge` = merge + delete worktree + close window + delete branch.
  - **Status:** hook-installed icons (🤖 working, 💬 waiting, ✅ done) **that auto-clear on focus** ([README](https://github.com/raine/workmux)).
  - **Reception:** popular precisely because it is "nothing too fancy".

### Xum (formerly Coder Mux)
Electron/TypeScript, AGPL-3.0, **its own agent loop and a chat UI** (not a terminal multiplexer, despite the name).
- **Worktrees:** `~/.xum/src/<project>/<workspace>`; the agent may switch branches freely ([worktree runtime](https://xum.cdr.dev/runtime/worktree.md)).
- **Other:** a costs tab, a git-divergence view, and an SSH runtime ([README](https://github.com/coder/mux)).
- **Relevance:** low.

### Orca (reference repo)
- **Stack:** Electron + xterm.js + node-pty (`orca/package.json`), with a TS `DaemonServer` and a thin Rust PTY host (`orca/native/orca-terminal-host/README.md`). MIT, macOS/Windows/Linux, first-class WSL.
- **Worktrees:** `~/orca/workspaces/<repo>/<name>` (`shared/orca-profiles/constants.ts:44-48`), configured by `orca.yaml` with `scripts.{setup,archive}` and `worktree.include`; repo commands are trusted by SHA-256.
- **Status:** hooks + OSC 7501 (`src/main/agent-hooks/README.md`).
- **Control and usage:** the `orca` CLI; usage for Claude/Codex/Copilot (the model for zookeepr decision 6). Persistence is daemon-based.
- **Warnings:**
  - its own daemon doc lists "twenty-three defects, all the same interleaving" of socket ownership (`src/main/daemon/AGENTS.md`);
  - its WSL issues are the best catalogue of what not to do (see [Anti-patterns](#anti-patterns--things-to-avoid));
  - it pre-fills permission-bypass flags such as `--dangerously-skip-permissions` for new agents ([Caprock](https://caprock.dev/guides/crystal-alternatives)).

### Herdr (reference repos)
- **Stack:** herdr-app (GPUI, Rust) + herdr-core `hc` daemon (Rust, libghostty-vt), Apache-2.0. Native Windows (bundled ConPTY) and Linux/macOS; WSL means **one global distro**.
- **Status:** **OSC 7501 only**, with "no screen detection, no agent registry" (`herdr-core/AGENTS.md:34-36`). Attention priority is blocked > done > working > idle (`herdr-app/src/model.rs:99-108`).
- **Worktrees:** a JS mod, `~/.herdr/worktrees/<repo>/<slug>` (`defaults/mods/worktree/main.js`). Terminals survive app close. No usage display.
- **Feedback from the older TUI's users:**
  - a **keybinding to jump to the next blocked agent without reordering** the panel ([#2761](https://github.com/herdrdev/herdr/discussions/2761));
  - **click a notification to focus its pane** ([#625](https://github.com/herdrdev/herdr/discussions/625));
  - stable index numbers ([#814](https://github.com/herdrdev/herdr/discussions/814));
  - silence done-notifications for orchestrated workers ([#2529](https://github.com/herdrdev/herdr/discussions/2529));
  - detect worktrees created by agents ([#2981](https://github.com/herdrdev/herdr/issues/2981));
  - native notifications ([herdr-app #120](https://github.com/herdrdev/herdr-app/issues/120)).

### Notable newcomers
- **T3 Code** (pingdotgg): MIT, macOS/Windows/Linux plus web and phone clients over a host server. A thread per task with an optional worktree, ACP agents. Chat-first ([repo](https://github.com/pingdotgg/t3code)). Stack not verified.
- **Caprock** (dspv): Apache-2.0 desktop app (Windows installer 7.7 MB) with agent terminal tabs per worktree. It **observes every Claude session on the machine**, including ones started outside it, shows plan windows with a **warning before the limit**, and reads `.worktreeinclude` ([repo](https://github.com/dspv/caprock), [Caprock](https://caprock.dev/guides/cmux-windows)).

---

## Comparison tables

### A. Stack, platforms, terminal, footprint, license

| Tool | Stack / UI toolkit | Windows | WSL | Linux | Terminal emulator | Perf / footprint notes | License |
|---|---|---|---|---|---|---|---|
| Conductor | Electron 45 + Rust/Swift server + Bun sidecar (was Tauri) | ✗ | ✗ | ✗ | xterm.js | 584 MB bundle; kills idle agents to reclaim RAM | Proprietary |
| Paradev (Superset) | Electron, TS | ✗ (#499) | ✗ | experimental | xterm.js `[INFERENCE]` | Electron | MIT |
| Crystal / Nimbalyst | Electron, TS | ✗ / ✓ | — | ✓ / ✓ | xterm.js `[INFERENCE]` | Nimbalyst sends PostHog analytics | MIT |
| Claude Squad | Go TUI + tmux | ✗ (#275) | ✓ `[INFERENCE]` | ✓ | tmux + host terminal | Tiny; polls `capture-pane` | AGPL-3.0 |
| cmux | Swift/AppKit + libghostty | ✗ (waitlist) | ✗ | TUI only | libghostty | Native, low RAM | GPL-3.0 (+BUSL server) |
| Vibe Kanban | Rust axum + React (browser) | ✓ (path bugs) | buggy | ✓ | xterm.js `[INFERENCE]` | npx + browser | Apache-2.0 |
| Sculptor | Python + TS | ✗ | ✗ | ✓ | built-in terminal | Optional Docker | MIT |
| Emdash Classic | Electron, TS | ✓ | detection bug #2140 | ✓ | xterm.js + node-pty `[INFERENCE]` | Own perf-footprint backlog | Apache-2.0 |
| Jean | Go (MyGo webview) + React | "not fully tested" | — | community | xterm.js | Webview | Apache-2.0 |
| Warp | Rust + own GPU UI | ✓ | ✓ | ✓ | own | Native | AGPL-3.0 (UI fw MIT) |
| Zed | Rust GPUI | ✓ | ✓ (remote) | ✓ | alacritty_terminal `[INFERENCE]` | Native | GPL-3.0 |
| Grok Build (Cursor) | Electron fork → rewritten | ✓ | ✓ | ✓ | own | "3-10x faster" claim | Proprietary |
| VS Code Agents | Electron | ✓ | ✓ (Remote-WSL) | ✓ | xterm.js | Electron | MIT |
| Claude agent view | Node TUI + supervisor | ✓ | ✓ | ✓ | host terminal | Haiku summaries cost quota | Proprietary |
| Ghostty 1.4 | Zig; Swift / GTK4 | ✗ | — | ✓ | libghostty | Hidden tabs free GPU; idle compression | MIT |
| agent-deck | Go + Bubble Tea + tmux | ✗ | ✓ | ✓ | tmux | Tiny | MIT |
| workmux | Rust + tmux/zellij/kitty/wezterm | ✗ | ✓ `[INFERENCE]` | ✓ | host | Tiny | MIT |
| Xum (Coder Mux) | Electron, TS | ✓ (install doc) | — | ✓ | xterm.js `[INFERENCE]` | Electron | AGPL-3.0 |
| Orca | Electron + xterm.js + node-pty + Rust PTY host | ✓ | ✓ (heavy, perf issues) | ✓ | xterm.js (+@xterm/headless) | Windows freezes with ~5 terminals (#11363) | MIT |
| Herdr app | Rust GPUI + Rust core | ✓ (bundled ConPTY) | one distro | ✓ (Vulkan) | libghostty-vt | Many vendored GPUI patches | Apache-2.0 |

### B. Worktrees, status, control, usage, persistence, UX

| Tool | Worktree location / naming | Base / setup / cleanup | Status detection | Agent-control API | Usage / quota | Terminals survive app close? | Notable UX |
|---|---|---|---|---|---|---|---|
| Conductor | `~/conductor/workspaces/<repo>/<city>` | fetch → `origin/<default>`; setup/archive scripts; `.worktreeinclude`; `CONDUCTOR_PORT` ×10 | SDK-level (chat) | HTTP API + CLI + MCP (cloud) | Claude account usage | Yes (detached sidecar); idle agents killed and resumed | Branch auto-rename, Run actions, nonconcurrent mode, completion sounds |
| Paradev | `~/.superset/worktrees/<project>/<branch>` | `.paradev/config.json` setup/teardown/run + local before/after; `SUPERSET_*` | Installed hooks + wrappers; "Clear Status" | CLI, SDK, MCP | Usage page | Yes (daemon); "Quit Completely" kills | Chime, dock badge, port list, wait-for-setup option |
| Crystal / Nimbalyst | `<repo>/worktrees/<name>` | — | SDK (chat) | — | — | No `[INFERENCE]` | Session kanban, import Claude sessions |
| Claude Squad | `~/.claude-squad/worktrees/<branch>_<hex>` | From HEAD | `capture-pane` hash + prompt string | — | — | Yes (tmux) | n/N/↵/ctrl-q/s/c/r keys, autoyes |
| cmux | Worktree script per workspace | — | OSC 9/99/777 + `cmux notify` + hooks (flaky #1027) | Socket + CLI | Only via its hosted router | Restores layout/scrollback; live only with tmux | Notification rings, ⌘⇧U latest unread, sidebar branch/PR/ports/last msg |
| Vibe Kanban | `/var/tmp/vibe-kanban/worktrees` | — | Executor (log/chat) | MCP server | — | Server process | Kanban, diff comments |
| Sculptor | Workspace = worktree (or container) | — | Integrated harness | — | — | — | Bundled skills |
| Emdash | `~/emdash/worktrees` (overridable) | `.emdash.json` prepare/setup/run/teardown + preservePatterns; `EMDASH_*` + `EMDASH_PORT` ×10 | Hooks in agent user config | — | — | Optional tmux | ⌘J script drawer, issue→task |
| Jean | Per worktree | Archive/restore, auto-archive on merge | Chat backends | Web access | Token tracking | Server mode | Magic prompts, Mr. Robot |
| Warp | Detects; user creates (`../x`) | — | Auto-detect CLI agent; notifications via plugins | Agent CLI, Remote Control | Credits | `[INFERENCE]` no | Vertical tabs + agent toolbelt, Ctrl+G editor |
| Zed | Title-bar picker, detached HEAD | `create_worktree` hook (`ZED_WORKTREE_ROOT`); archive removes, restore recreates | BEL → notification; Codex title | ACP (external) | — | No (re-runs init cmd) | Threads sidebar by project, Ctrl+Tab MRU |
| Grok Build | `~/.cursor/worktrees/<repo>/<name>` | `.cursor/worktrees.json` setup-unix/windows; **auto-delete >25, ignores git status** | Own agent | CLI `agent --worktree` | Plan | — | best-of-n |
| VS Code Agents | `<parent>/<repo>.worktrees/<name>` | Base picker per session | Own harnesses | — | Credits | Sessions persist | Inbox grouping, Alt+Enter background send, drafts |
| Claude agent view | `<repo>/.claude/worktrees/<name>` | `.worktreeinclude` | First-party | `claude agents --json`, `--bg` | `/usage` | Yes (supervisor); not across shutdown | Needs-input-first groups, Space peek+reply, pin, Alt+1..9 |
| agent-deck | Per-session picker | — | Hooks, else screen | `session send/output`, `launch` | Cost/quota dashboard | Yes (tmux); resumes after restart | Fork, handoff, groups |
| workmux | `<project>__worktrees/<name>` (sibling) | `post_create`/`pre_merge`/`pre_remove`; copy/symlink; `base_branch: auto` | Installed hooks; icons auto-clear on focus | CLI + `/worktree` skill | — | Yes (tmux) | `workmux merge` one-shot cleanup, dashboard |
| Xum | `~/.xum/src/<project>/<ws>` | — | Own agent | — | Costs tab | — | Git divergence view |
| Orca | `~/orca/workspaces/<repo>/<name>` | `orca.yaml` setup/archive + include; SHA-256 trust; `origin/HEAD` probe | Hooks + OSC 7501 | `orca` CLI | Claude/Codex/Copilot | Yes (daemon + Rust PTY host) | Fan one prompt to N agents |
| Herdr | `~/.herdr/worktrees/<repo>/<slug>` (mod) | Close terminals, wait, then remove | **OSC 7501 only** | `herdr-app do` socket, `hc` | — | Yes (herdr-core) | blocked>done>working>idle, "seen" turn tracking |

---

## Patterns worth adopting in zookeepr

Ranked by value ÷ cost. Every item respects: terminal-only, no ACP, no remoting, no chat.

1. **OSC 7501 as the only status source, and show its `msg`.**
   - *Why:* every hook-based tool (cmux, Paradev, Emdash, workmux, agent-deck) has stale or false states, or ships a "clear" button. Screen scraping (Claude Squad, agent-deck, Herdr 1) needs constant tuning. 7501 is in-band, works through ConPTY and WSL, and carries the question text that cmux users explicitly wanted.
   - *Cost:* already planned; showing `msg` is a tooltip/row field.
2. **Background terminal owner + resume-after-reboot by deterministic session id.**
   - *Why:* this is the mainstream expectation now (Paradev, Conductor, Herdr, Claude supervisor, agent-deck).
   - *Cost:* already decided (decisions 1 and 2). Copy Paradev's split between "quit the window" and "**Quit and stop all terminals**".
3. **An attention queue, separate from the tree, plus a "next blocked" key that ignores sort order.**
   - *Why:* Claude agent view puts needs-input first, cmux has ⌘⇧U, and Herdr #2761 shows that re-sorting the list breaks indexed jumps. Users want both stable positions *and* an attention-ordered jump.
   - *Cost:* S. It is a filtered view of the existing status records.
4. **Clicking a notification focuses the exact terminal, and the body has context.**
   - *Why:* Herdr #625 and herdr-app #120; Zed does this for BEL; cmux exists because Claude's body text is context-free.
   - *Cost:* S on Linux (D-Bus `ActionInvoked`). M on Windows (toast activation needs an AUMID/shortcut and an activation callback) `[INFERENCE]`.
5. **Lifecycle-script env-var triple + port block.**
   - *Why:* Conductor, Paradev, Emdash, Orca, workmux and Zed all converged on *root path / worktree path / name*. Conductor and Emdash add a **10-port block**, which solves the most common parallel-worktree failure: dev servers fighting over a port.
   - *Cost:* XS. Allocate it deterministically and persist it per worktree.
6. **`.worktreeinclude` for copying ignored files.**
   - *Why:* this is a shared convention (Claude Code, Conductor, Caprock): gitignore syntax, copying only files that are *also* ignored. A file that already exists in users' repos beats a bespoke `copy` key.
   - *Cost:* S. Let git do the matching inside the env (see D2). No glob crate is needed.
7. **Fetch, then branch from `origin/<default>`, best-effort.**
   - *Why:* Conductor's default; requested by Emdash users (#1970); avoids stale bases.
   - *Cost:* XS. A short timeout, with an offline and remote-less fallback (Emdash #451).
8. **Wait for setup before starting the agent.**
   - *Why:* Paradev added it as a setting, Orca has a policy for it, and Orca #24188 is the failure mode (the prompt is sent before the terminal is ready).
   - *Cost:* XS.
9. **Teardown failure never blocks removal; branch kept; no automatic cleanup.**
   - *Why:* Paradev offers "Delete Anyway"; Herdr and Orca keep the branch; Grok Build's count-based deletion destroys uncommitted work.
   - *Cost:* XS.
10. **Per-terminal identity env var for CLI attribution.**
    - *Why:* cmux mints a token at launch; Ghostty exports `GHOSTTY_SURFACE_ID`; Conductor exports `CONDUCTOR_SESSION_ID`. It is how `zookeepr notify` / `agent wait` know who is calling.
    - *Cost:* XS (probably already in the CLI design; rename it to the `ZOOKEEPR_` prefix).
11. **Auto-clear "done" on focus, tracked per turn.**
    - *Why:* workmux icons clear on focus, and Herdr's `turn`/`seen_turn` does the same. It stops the sidebar from being a wall of stale ✅.
    - *Cost:* already planned.
12. **Rich but cheap sidebar metadata per worktree:** branch, dirty count, ahead/behind.
    - *Why:* cmux's sidebar (branch/PR/cwd/ports), Xum's divergence view and Herdr #5564 ("show branch per pane").
    - *Cost:* S, taken from the existing status probe. Skip PRs and ports, which need network or polling.
13. **Render only the visible tab; release GPU resources for hidden ones; sleep when idle.**
    - *Why:* Ghostty 1.4 saw 385 → 18 MiB GPU with 20 hidden tabs; Orca and Emdash are fighting terminal-output costs in Electron.
    - *Cost:* belongs to the UI plan (tabs make this natural).
14. **Optional named "tab commands" (dev server, tests) from repo config.**
    - *Why:* Conductor Actions, Paradev `run`, Emdash `run`, cmux custom commands. In a terminal-only app this is just "open a tab running X in this worktree".
    - *Cost:* S. Defer to M5 unless it is cheap alongside setup.
15. **Mute notifications for agents started by other agents.**
    - *Why:* Herdr #2529; orchestrators already `agent wait` on their workers.
    - *Cost:* XS. Default "done" alerts off for terminals created via the CLI with an agent caller; "blocked" alerts stay on.

**Considered and rejected:**
- Claude-style peek+reply panels: tabs already are the peek.
- LLM row summaries: they cost quota, and 7501 `msg` suffices.
- Diff viewers and PR pills: terminal-only; use `git`/lazygit in a tab or open the editor.
- Branch auto-rename by the agent: magic, and it races with the user.
- Best-of-N fan-out: the CLI can script it.
- Kanban, automations, browser panes, mobile, cloud, SSH: all out of scope.

---

## Anti-patterns / things to avoid

1. **Installing hooks into users' agent configs** (Paradev, Emdash, cmux, workmux, agent-deck).
   - It pollutes `~/.claude`/`~/.codex`, and Codex needs `/hooks` trust.
   - It breaks across WSL path translation: Orca's users see `UtilTranslatePathList` errors for `agent-hooks\endpoint.cmd` on every shell ([#9300 comment](https://github.com/stablyai/orca/issues/9300)).
   - It produces stuck states ([cmux #1027](https://github.com/manaflow-ai/cmux/issues/1027): `idle_prompt` misread as needs-input, out-of-order turn IDs, subagent waits).
2. **Screen scraping and prompt-string matching** (Claude Squad's "No, and tell Claude…", agent-deck's screen fallback). It breaks on every agent UI change; Herdr 1's manifests were edited 10× in 3 months (agents.md §Herdr).
3. **One web renderer per terminal on Windows.** Orca: UI freezes with ~5 terminals ([#11363](https://github.com/stablyai/orca/issues/11363)); 10× renderer stalls over RDP ([#35660](https://github.com/stablyai/orca/issues/35660)). Emdash keeps a dedicated perf-footprint backlog for terminal output streaming and retention.
4. **Chatty WSL integration:**
   - periodic probing that keeps distros awake ([Orca #28167](https://github.com/stablyai/orca/issues/28167));
   - login shells on hot paths that block on `~/.profile` ([#14288](https://github.com/stablyai/orca/issues/14288));
   - many `wsl.exe` spawns per action, and git via `wsl.exe` piling up until the UI freezes ([#53572](https://github.com/stablyai/orca/issues/53572));
   - hybrid I/O over 9P/UNC ([#9300](https://github.com/stablyai/orca/issues/9300));
   - slower tool calls after restart with existing WSL sessions ([#12900](https://github.com/stablyai/orca/issues/12900));
   - a user asking for "no communication between host and client in any way" (#9300).
5. **Worktrees in temp dirs** (Vibe Kanban: lost on cleanup, and users demand configurable paths) or **inside the repo** (Crystal `<repo>/worktrees`, Claude `.claude/worktrees`, which need ignore rules and confuse tools that recurse).
6. **Automatic count-based worktree deletion that ignores git status** (Grok Build: cap of 25, "does not read git status").
7. **Pre-filling permission-bypass flags** (Orca's `--dangerously-skip-permissions` default). Never default to them.
8. **Auto-running persisted commands without trust, and persisting env secrets.** cmux had to add signed-prefix trust and secret-key stripping. zookeepr should build resume argv only from its built-in harness table plus a stored session id, and never store terminal env.
9. **Live daemon handover machinery.** Orca's daemon doc lists 23 defects of one socket-ownership race. Conductor needs `supersededAt` drain plus event outboxes. A persistent core is now required; keep it upgrade-boring (see D12).
10. **Scope creep that dilutes the core:** chat views, browsers, kanban, automations, mobile, cloud. Several projects with a cloud dependency died or pivoted in 2026 (Terragon, Vibe Kanban's company, Conductor Cloud, Emdash → 2.0 cloud). The minimal tmux tools (workmux, agent-deck) are praised precisely for staying small.
11. **Telemetry by default** (cmux Sentry + PostHog, Nimbalyst PostHog). zookeepr: none.
12. **Requiring an `origin` remote** to create worktrees (Emdash #451).

---

## Features users repeatedly ask for

| Request | Evidence | zookeepr status |
|---|---|---|
| Native Windows (and Linux) builds | cmux [#1012](https://github.com/manaflow-ai/cmux/issues/1012) (+51), [#330](https://github.com/manaflow-ai/cmux/issues/330) (+168); Paradev [#499](https://github.com/ParadevAI/Paradev/issues/499), [#5209](https://github.com/ParadevAI/Paradev/issues/5209); Claude Squad [#275](https://github.com/smtg-ai/claude-squad/issues/275) | Core goal |
| WSL that is first-class and fast | Orca [#21115](https://github.com/stablyai/orca/issues/21115) ("connect directly to WSL like VS Code"), [#9300](https://github.com/stablyai/orca/issues/9300), [#28167](https://github.com/stablyai/orca/issues/28167), [#24188](https://github.com/stablyai/orca/issues/24188); Emdash [#2140](https://github.com/generalaction/emdash/issues/2140); Vibe Kanban [#204](https://github.com/BloopAI/vibe-kanban/issues/204), [#1598](https://github.com/BloopAI/vibe-kanban/issues/1598), [#1244](https://github.com/BloopAI/vibe-kanban/issues/1244) | Core goal (environment per distro, guest per distro) |
| Reliable needs-input / running indicators | cmux [#1027](https://github.com/manaflow-ai/cmux/issues/1027) (+44, "the main feature I need"); Herdr [#803](https://github.com/herdrdev/herdr/issues/803) | OSC 7501 + Clear Status |
| Jump to the next agent needing attention without reordering | Herdr [#2761](https://github.com/herdrdev/herdr/discussions/2761) (prior PR closed on process), [#1117](https://github.com/herdrdev/herdr/discussions/1117) (keyboard agent selector); cmux ⌘⇧U | D9 |
| Click a notification → focus its pane; native OS notifications | Herdr [#625](https://github.com/herdrdev/herdr/discussions/625), [#1379](https://github.com/herdrdev/herdr/discussions/1379); herdr-app [#120](https://github.com/herdrdev/herdr-app/issues/120) | D10 |
| Show what the agent is asking without opening it | Herdr "Asks" plugin ([#2761 reply](https://github.com/herdrdev/herdr/discussions/2761)); cmux sidebar "latest notification text"; Claude peek | D7/D8 (7501 `msg`) |
| Configurable worktree directory | Vibe Kanban [#1620](https://github.com/BloopAI/vibe-kanban/issues/1620), [#1830](https://github.com/BloopAI/vibe-kanban/issues/1830) | Sibling default; consider a global override setting (D1) |
| Pull/fetch the base before creating a worktree | Emdash [#1970](https://github.com/generalaction/emdash/issues/1970); Conductor does it by default | D5 |
| Create worktrees in-app; show branch per terminal; detect externally created worktrees | Herdr [#137](https://github.com/herdrdev/herdr/issues/137), [#5564](https://github.com/herdrdev/herdr/discussions/5564), [#2981](https://github.com/herdrdev/herdr/issues/2981) | Planned (git is the source of truth) |
| Local-only repos (no remote) | Emdash [#451](https://github.com/generalaction/emdash/issues/451) | D5 fallback |
| Silence notifications for orchestrated workers | Herdr [#2529](https://github.com/herdrdev/herdr/discussions/2529) | D10 |
| Stable index numbers in the sidebar | Herdr [#814](https://github.com/herdrdev/herdr/discussions/814) | D9 |
| PR/CI status on the worktree | cmux [#4178](https://github.com/manaflow-ai/cmux/issues/4178) | **Out of scope** (network polling) |

---

## Implications for the zookeepr plan

These deltas apply to the existing chunk docs (`projects-worktrees.md`, `agents.md`, `ui-stack.md`, `architecture.md`, `usage.md`). Names follow the binding decisions: the `zookeepr` CLI and the `ZOOKEEPR_` env prefix.

**D1 — Worktree placement (decision 5 confirmed).**
- `<repo-parent>/<repo>.worktrees/<slug>` is the **same default as VS Code's git extension**, so worktrees made by either tool coexist. workmux uses the near-identical `<project>__worktrees`.
- Keep the Herdr slug rules and Orca's Windows device-name escaping (native env only).
- Add one global setting, `worktrees.root_override` (absent by default), because configurable roots are a repeat request.
- Branch name = name; no prefix by default.

**D2 — Replace `.zookeepr.toml [worktree].copy` with `.worktreeinclude`.**
- Semantics: gitignore syntax, and copy only files that match **and** are ignored. This is the Claude Code / Conductor / Caprock convention, so many repos already have the file.
- Implementation inside the env: `git -C <main> ls-files --others --ignored --exclude-from=.worktreeinclude --directory`, intersected with `git ls-files --others --ignored --exclude-standard --directory`, then copied inside the env (`cp -a` / `Copy-Item`).
- Risk: large ignored trees (`node_modules`). `--directory` keeps the listing at directory granularity, but must be measured `[INFERENCE]`.
- `.zookeepr.toml` keeps `base`, `setup`, `teardown`, plus an optional `setup_windows`/`teardown_windows` (Cursor's per-OS precedent) used only for the Windows-native env.

**D3 — Script and terminal environment.** Export the following to setup/teardown **and to every terminal in the worktree** (Emdash does both):
- `ZOOKEEPR_ROOT_PATH` (main checkout);
- `ZOOKEEPR_WORKTREE_PATH`;
- `ZOOKEEPR_WORKTREE_NAME`;
- `ZOOKEEPR_PORT`: the base of a 10-port block. Allocate the lowest free block ≥ 20000 per worktree, persist it in app state, and free it on removal.
- In WSL these are Linux paths.
- Plus the per-terminal identity `ZOOKEEPR_TERMINAL_ID` for CLI attribution, if it is not already in the agents chunk.

**D4 — Setup ordering.**
- Setup runs in a visible tab titled `setup`.
- An agent requested at creation time starts **after setup exits 0**, in its own tab.
- On non-zero exit the setup tab stays focused-able and marked error, and the palette offers "Start agent anyway".
- Teardown failure shows its tab and offers "Remove anyway". Removal never deletes the branch, and **there is no automatic cleanup**.
- Repo-supplied commands keep the SHA-256 approval already planned.

**D5 — Base resolution.**
- Before `worktree add`, run `git fetch --no-tags origin <default>` in the env with a ~10 s timeout, best effort.
- Base on `origin/<default>` when it exists; otherwise fall back to the local default, then `HEAD`.
- Works with no remote. Setting `worktrees.fetch_before_create = true`.

**D6 — Status (agents.md).**
- Unchanged core: OSC 7501 only; ignore child `id` records (avoids cmux's subagent false positives).
- Add:
  - a **"Clear status"** action per terminal, in the palette and via the CLI `zookeepr agent clear`;
  - store and display the 7501 `msg`, sanitized and truncated, in the tooltip, the attention row and the notification body.

**D7 — Sidebar ordering (replaces "sort order in the sidebar: blocked > done > working > idle").**
- The env → project → worktree tree keeps a **stable, user-defined order**.
- Each worktree row shows roll-up badges (●blocked count, ✓done-unseen count), and collapsed parents roll the counts up.
- An **Attention strip** above the tree lists blocked terminals (oldest `since_ms` first), then done-unseen. Each row shows harness icon · worktree · tab · `msg`, and clicking one focuses the tab.
- The strip is hidden when empty, so it costs nothing at idle.

**D8 — Tab strip.** Each tab shows its harness icon plus a status dot. Done-unseen clears when the tab is focused *and* the window is focused (planned `seen_turn`).

**D9 — Keybindings (ui-stack.md §7).**
- `agent.next_blocked` (`Ctrl+Shift+J`): cycle **blocked only**, across all envs, oldest first, wrapping, independent of sidebar order.
- Add `agent.next_attention` (`Ctrl+Shift+K`): blocked, then done-unseen.
- Add `nav.back` (`Alt+Left`): return to the previously focused tab after handling an interruption.
- Show index numbers beside sidebar rows so `Alt+1…9` targets are visible and stable.
- Keep `Ctrl+Tab` as **MRU** tab switching (Zed's behaviour) rather than positional `[INFERENCE: decide in UI chunk]`.

**D10 — Notifications.**
- **Raised for:** entering blocked/error, or done while the terminal is not focused.
- **Body:** `<env> › <project> › <worktree> — <harness>: <msg | "needs input" | "done">`.
- **Click:** focuses that exact tab and raises the window.
- **Not raised when** the terminal is focused and the window is focused.
- **Rate limit:** 1 per terminal per 5 s.
- **Taskbar/window:** title `(N) zookeepr`, plus a taskbar flash or urgency hint.
- **Sound:** off by default.
- **CLI-spawned agents:** terminals created with `zookeepr agent new` from another agent default to `notify = blocked-only`.
- **BEL:** in an unfocused terminal with *no* 7501 status, BEL raises a generic notification (Zed's fallback). It is cheap and covers harnesses without 7501.

**D11 — Quit semantics and resume (architecture.md).**
- Closing the window or quitting leaves the core running.
- A separate palette/tray action, **"Quit and stop all terminals"**, stops the core.
- Setting `agents.auto_resume = true` (cmux lets users turn it off).
- Resume argv comes only from the built-in harness table plus the stored session id. No user- or repo-supplied resume strings, and no persisted terminal env.
- Resumed tabs show a one-line "resumed" marker so users know the scrollback before it is gone.

**D12 — Core upgrades without handover.**
- Version the GUI↔core protocol. The GUI supports protocol N and N-1.
- A newer core binary is started only when the old core has no live terminals, or when the user confirms "Restart core (agents auto-resume; shells restart)".
- This is far simpler than Orca's or Conductor's live handover, and it is acceptable *because* decision 2 makes agent loss recoverable.

**D13 — WSL hygiene (architecture.md / projects-worktrees.md).**
- No periodic WSL probing.
- One long-lived guest per distro.
- No login shell on hot paths: probe the login env once per guest start.
- git runs inside the distro.
- The Windows host never reads repo files over `\\wsl$` on hot paths.
- The initial prompt goes as argv, never typed into a terminal that may not be ready.
- Each item maps to a specific Orca issue above.

**D14 — CLI surface (agents.md §6).** Confirm that the verbs other tools converged on exist in the `zookeepr` CLI:
- `worktree create [--base] [--agent <harness>] [--prompt] [--no-focus]`, with no focus steal by default, as in Orca;
- `agent send <id> <text>` (agent-deck `session send`);
- `agent output <id> [--lines N]` (agent-deck `session output`, Conductor `GetTerminalOutput`);
- `agent wait`;
- `agent clear`;
- `notify`;
- `status --json` (Claude `agents --json`).

No MCP server: the CLI plus a shipped skill/guide is enough. That matches decision 7 and Herdr.

**D15 — Usage (decision 6).**
- Keep Orca's sources and add the manual reload action.
- Add threshold colouring at ≥80 % and ≥95 % of a window, plus the reset time. Caprock's "warning before limit" is the requested behaviour; colour is the minimal form of it.
- No $-cost estimates (Caprock, agent-deck): out of scope, and misleading on flat plans.

**D16 — Footprint targets (ui-stack.md).**
- Paint only the active tab.
- Drop GPU and atlas resources for hidden tabs.
- Never wake while idle.
- Cap scrollback per terminal in the core.

Competitors' Electron and xterm.js stacks are what users complain about; the minimal native ones (cmux, Herdr, workmux) are what they praise.

---

## Sources

**Conductor**
- https://www.conductor.build/docs?format=md
- https://www.conductor.build/docs/concepts/workspaces-and-branches?format=md
- https://www.conductor.build/docs/concepts/git-worktrees?format=md
- https://www.conductor.build/docs/reference/scripts?format=md
- https://www.conductor.build/docs/api?format=md
- https://www.conductor.build/changelog/0.93.0-conductor-is-joining-meta
- https://www.conductor.build/changelog/0.94.2-conductor-is-back
- https://techcrunch.com/2026/11/04/meta-acquires-ai-coding-startup-conductor
- https://performance.dev/the-conductor-rewrite
- https://github.com/OpenAgentsInc/openagents/blob/main/docs/research/conductor/README.md

**Paradev / Superset**
- https://github.com/superset-sh/superset (README, now ParadevAI/Paradev)
- https://docs.superset.sh/setup-teardown-scripts
- https://docs.paradev.com/keep-agents-running
- https://docs.paradev.com/agent-status
- https://github.com/ParadevAI/Paradev/issues/499
- https://github.com/ParadevAI/Paradev/issues/5209

**Crystal / Nimbalyst**
- https://github.com/stravu/crystal/releases
- https://github.com/nimbalyst/nimbalyst
- https://caprock.dev/guides/crystal-alternatives

**Claude Squad**
- https://github.com/smtg-ai/claude-squad
- https://raw.githubusercontent.com/smtg-ai/claude-squad/main/session/tmux/tmux.go (lines 246-263, 478)
- https://github.com/smtg-ai/claude-squad/issues/275

**cmux**
- https://github.com/manaflow-ai/cmux (README: shortcuts, session restore, resume trust)
- https://github.com/manaflow-ai/cmux/issues/1027
- https://github.com/manaflow-ai/cmux/issues/1012
- https://github.com/manaflow-ai/cmux/issues/330
- https://github.com/manaflow-ai/cmux/issues/4178
- https://caprock.dev/guides/cmux-windows

**Vibe Kanban**
- https://vibekanban.com/blog/shutdown
- https://vibekanban.com/docs/integrations/vibe-kanban-mcp-server
- https://github.com/BloopAI/vibe-kanban/issues/204
- https://github.com/BloopAI/vibe-kanban/issues/1598
- https://github.com/BloopAI/vibe-kanban/issues/1244
- https://github.com/BloopAI/vibe-kanban/issues/1620
- https://github.com/BloopAI/vibe-kanban/issues/1830

**Sculptor**
- https://github.com/imbue-ai/sculptor
- https://api.github.com/repos/imbue-ai/sculptor/languages

**Emdash**
- https://github.com/generalaction/emdash
- https://emdash.com/docs/project-config
- https://github.com/generalaction/emdash/issues/2140
- https://github.com/generalaction/emdash/issues/1970
- https://github.com/generalaction/emdash/issues/451

**Jean, Terragon, Warp**
- Jean: https://github.com/coollabsio/jean
- Terragon: https://terragonlabs.com/
- Warp: https://docs.warp.dev/agents/cli-agents/overview/ · https://docs.warp.dev/code/git-worktrees/

**Zed**
- https://zed.dev/docs/ai/terminal-threads
- https://zed.dev/docs/ai/parallel-agents

**Grok Build / Cursor**
- https://cursor.com/docs/configuration/worktrees (served from docs.grok.com)
- https://www.heise.de/en/news/AI-coding-Cursor-folds-into-Grok-Build-11544347.html

**VS Code**
- https://code.visualstudio.com/docs/agents/run/agents-window

**Claude Code**
- https://code.claude.com/docs/en/agent-view
- https://code.claude.com/docs/en/claude-directory (`.worktreeinclude`)

**Ghostty**
- https://ghostty.org/docs/install/release-notes/1-4-0
- https://github.com/ghostty-org/ghostty/pull/14560

**agent-deck and workmux**
- agent-deck: https://github.com/asheshgoplani/agent-deck
- workmux: https://github.com/raine/workmux

**Xum (Coder Mux)**
- https://github.com/coder/mux
- https://xum.cdr.dev/runtime/worktree.md

**Orca**
- Issues:
  - https://github.com/stablyai/orca/issues/9300
  - https://github.com/stablyai/orca/issues/11363
  - https://github.com/stablyai/orca/issues/35660
  - https://github.com/stablyai/orca/issues/28167
  - https://github.com/stablyai/orca/issues/24188
  - https://github.com/stablyai/orca/issues/12900
  - https://github.com/stablyai/orca/issues/14288
  - https://github.com/stablyai/orca/issues/53572
  - https://github.com/stablyai/orca/issues/21115
- Local reference repo:
  - `_refs/orca/package.json` (xterm.js, node-pty)
  - `_refs/orca/README.md` (MIT, macOS/Windows/Linux)
  - `orca/src/main/daemon/AGENTS.md`
  - `orca/shared/orca-profiles/constants.ts:44-48`
  - `orca/src/main/agent-hooks/README.md` (via `docs/research/architecture.md` and `projects-worktrees.md`)

**Herdr**
- Issues and discussions:
  - https://github.com/herdrdev/herdr/discussions/2761
  - https://github.com/herdrdev/herdr/discussions/625
  - https://github.com/herdrdev/herdr/discussions/814
  - https://github.com/herdrdev/herdr/discussions/1117
  - https://github.com/herdrdev/herdr/discussions/1379
  - https://github.com/herdrdev/herdr/discussions/2529
  - https://github.com/herdrdev/herdr/discussions/5564
  - https://github.com/herdrdev/herdr/issues/137
  - https://github.com/herdrdev/herdr/issues/803
  - https://github.com/herdrdev/herdr/issues/2981
  - https://github.com/herdrdev/herdr-app/issues/120
- Local reference repos:
  - `_refs/herdr-app/README.md`
  - `herdr-core/AGENTS.md:34-36`
  - `herdr-app/src/model.rs:99-108`
  - `herdr-app/defaults/mods/worktree/main.js`

**Newcomers**
- T3 Code: https://github.com/pingdotgg/t3code
- Caprock: https://github.com/dspv/caprock

**Cross-tool worktree locations**
- https://github.com/gregkop/worktree-cleanup/blob/main/references/agent-locations.md
