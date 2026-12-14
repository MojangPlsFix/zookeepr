> Non-authoritative research. Superseded by docs/DECISIONS.md wherever they conflict.

# Scope audit: what the user asked for vs what the plan contains

Audited: `docs/DECISIONS.md` (2026-12-13 amendment) and `docs/PLAN.md` (1313-line version, after the setup-script removal sync). Planning only.

**Why this audit exists.** Repo setup scripts showed up in the plan even though the user never asked for them. They came from `research/projects-worktrees.md §TL;DR 6` and `research/other-ades.md §Patterns 5, 8, 14`, then moved from research into a decision without the user signing off. This audit checks every other user-visible feature for the same problem.

**Classes.**
- **R**: the user asked for it. The source column quotes the user.
- **N**: a request can't be built correctly without it. The source column names that request.
- **A**: a planner added it. The source column names the research doc it came from.

Strict rule: if a request can be met without the item, the item is **A**, however sensible it is. "Picked a mockup that contained X" does not count as asking for X.

**Cost** is a planning estimate [INFERENCE], counting code, tests and the protocol/config surface:
- **S**: up to about 2 days.
- **M**: about 3–7 days.
- **L**: more than a week, or touches several subsystems.

## Table (A first)

| # | Feature / behaviour | Class | Source | Cost | Recommendation |
|---|---|---|---|---|---|
| A1 | **Attention block** in the panel: a second list of blocked and done-unseen agents, above PROJECTS | A | `other-ades.md §Patterns 3` (cmux, Claude agent view); `ui-layout-v2.md §Mockups`. It was in layout C, but the user never asked for it | M | **cut**. It repeats the AGENTS list and the rail badges, and a block of duplicate status is a common AI-dashboard trope. Keep AGENTS stable and use A2 to jump |
| A2 | `agent.next_attention` (`Ctrl+Shift+J`): jump to the most urgent agent | A | `other-ades.md §Patterns 3` (Herdr #2761, cmux ⌘⇧U) | S | **keep**. One key does the Attention block's job without the extra UI |
| A3 | Window-title count `(N) zookeepr` | A | `ui-layout-v2.md §States`, `other-ades.md` | S | **cut**. The custom titlebar shows no title, and toasts plus badges already cover it |
| A4 | Taskbar flash / X11 urgency / xdg-activation, plus `notify.taskbar_flash` | A | `ui-layout-v2.md` TL;DR 6 ("attention is minimal") | S | **cut**. It is redundant with the OS toasts the user asked for, and adds a third alert path per platform |
| A5 | BEL in an unfocused terminal raises attention, plus `notify.bell_attention` | A | `other-ades.md` (Zed) | S | **defer**. All four requested harnesses report OSC 7501, so this would only add noise from shell BELs |
| A6 | "Clear status" action, `Ctrl+Shift+K`, `agent clear` | A | `other-ades.md §Features` (Paradev's Clear Status) | S | **cut**. Hook-based tools need it because their state goes stale. With 7501 and seen-on-view, nothing goes stale |
| A7 | Tooltip "no status — update <harness> / not inside tmux" after 30 s | A | `agents.md` / `_factcheck-agents.md` (harness caveats) | S | **cut**. It needs a timer per terminal and nags about a correct state. Put the caveat in docs |
| A8 | One-time usage **disclosure notice** that gates automatic polling (`usage.notice_shown` pushed to every daemon) | A | `usage-orca-parity.md` ("a deliberate addition to Orca") | M | **cut**. The user confirmed "Claude usage polling on, like Orca" (D50). The gate adds cross-process state and a predicate term |
| A9 | Two usage master switches (`usage.enabled` and `usage.network`) on top of the per-provider switches | A | `usage-orca-parity.md` (Orca only toggles Claude OAuth) | S | **cut** one master switch. Keep `usage.<p>.enabled` and `usage.claude.poll` |
| A10 | `zookeepr usage show` / `usage refresh` CLI verbs | A | `usage-orca-parity.md` | S | **cut**. No agent workflow needs quota. The ↻ button and the palette action stay |
| A11 | Generalised `ModelWeekly` windows (Orca maps only one model) | A | `usage-orca-parity.md §Claude` | S | **keep**. It is nearly free and avoids hard-coding model names |
| A12 | Protocol N/N−1 compatibility, the "core update pending" state and the CI `compat` job with an earlier-protocol fixture | A | `core-daemon.md §Upgrades`, `_review-arch.md` | M | **defer**. There is no earlier release in v1. Require an exact match plus the restart prompt, and keep the stable management envelope (N10) |
| A13 | Manual **reordering** of projects and worktrees (drag, `Ctrl+Shift+↑/↓`, persisted `order`) | A | `ui-layout-v2.md`, `_review-scope.md F19` | M | **defer**. Manual groups (R) already let the user organise. Sort by name |
| A14 | Tab reordering (drag, `tab.move_left/right`, order stored in the daemon) | A | `ui-layout-v2.md §Tab strip` | M | **defer**. Creation order is enough for v1 |
| A15 | Tab rename (`title_user`) | A | `ui-layout-v2.md §Palette` prompts | S | **keep**. It reuses the alias mechanism the user asked for on worktrees, so it costs almost nothing |
| A16 | `+N` overflow chip that opens a palette filtered to the worktree's tabs | A | `ui-layout-v2.md §Tab strip` (Orca) | S | **cut**. A scrolling strip plus "Go to session" (R) covers it |
| A17 | `Ctrl+Tab` **MRU** switching across all tabs (hold Ctrl to keep cycling) | A | `other-ades.md` (Zed) | M | **cut**. It needs MRU state plus a hold-to-cycle overlay. Make `Ctrl+Tab`/`Ctrl+Shift+Tab` positional, like browsers |
| A18 | Positional `tab.next/prev` on `Ctrl+Shift+PgDn/PgUp` | A | `ui-layout-v2.md §Keyboard` | S | **cut** this as a second scheme. Positional switching moves to `Ctrl+Tab` (A17) |
| A19 | `worktree.next/prev` (`Ctrl+Shift+]` / `[`) | A | `ui-layout-v2.md §Keyboard` | S | **keep**. It is cheap keyboard reach, which supports the accessibility request |
| A20 | "Send next chord to terminal" action | A | no research source; added in PLAN for Pi's collisions (`_review-scope.md F20`) | S | **cut**. Rebinding under `[keys]` (N22) already solves the collision. Two fixes for one problem |
| A21 | `[theme]` token overrides | A | `ui-stack.md` | S | **cut**. The fixed OLED theme is the product, and overrides would let people break the contrast rules |
| A22 | `[ui.harness_icons]` overrides | A | `ui-layout-v2.md §Fonts` | S | **cut** |
| A23 | Config switches `cursor_blink`, `ligatures`, `kitty_graphics`, `line_height`, `ui.max_fps` | A | `terminal-core.md`, `ui-stack.md` | M | **cut** the switches and keep the D23 defaults fixed. Each `true` value means building blink, ligature shaping or the image protocol |
| A24 | `terminal.font_family`: any installed font | A | `ui-stack.md` | S | **defer**. The user specified the fonts (R12). Size and zoom stay |
| A25 | Right-click copy/paste, plus the `terminal.right_click` key | A | `ui-layout-v2.md §Keyboard` ("Windows Terminal style") | S | **keep** the behaviour, which Windows users expect. **Cut** the config key |
| A26 | Per-environment shell-integration opt-out (`disabled_envs`) | A | `terminal-core.md` | S | **cut**. One global switch is enough |
| A27 | `environments.hidden` | A | `terminal-core.md §E` | S | **keep**. It is tiny, and users with many distros need it |
| A28 | `worktrees.root_override` | A | `other-ades.md §Features` (Vibe Kanban #1620) | S | **cut**. The user chose sibling `<repo>.worktrees` |
| A29 | Base-branch tracking: write `git config branch.<b>.base`, plus "vs base" ahead/behind (G6/G7) | A | `projects-worktrees.md`, Orca (`other-ades.md §Orca`) | S | **cut**. It writes into the user's repo config, which is close to the no-repo-touching spirit of D34. Rows need only upstream ahead/behind (R) |
| A30 | Best-effort `git fetch origin <default>` before create, plus two config keys | A | `other-ades.md §Patterns 7` (Conductor, Emdash #1970) | S | **keep** the fetch, because a stale base is a real footgun for agents. **Cut** `fetch_before_create` and `fetch_timeout_s` |
| A31 | `worktree prune` (CLI, palette, long operation) | A | `projects-worktrees.md` | S | **cut**. It is rare git housekeeping (`git worktree prune`). Show prunable rows as such |
| A32 | Unpushed-commits warning on remove (G13) | A | `projects-worktrees.md` | S | **keep**. It protects work and costs one git call |
| A33 | `--delete-branch` on remove | A | `projects-worktrees.md`, `agents.md` | S | **keep**. It is the natural end of a worktree's life, and the safe `-d` only deletes merged branches |
| A34 | Project custom display names (aliases) | A | PLAN data model (the user asked for worktree names only) | S | **keep** as the single display name (`project rename`), with no separate `name` field. It shares the worktree mechanism |
| A35 | Plain-folder (non-git) projects | A | `projects-worktrees.md` | S | **keep**. It is cheap, and it answers the open "scratch shell" question (`~` as a project) |
| A36 | CLI verbs for organisation: `group create/rename/remove`, `worktree move`, `worktree rename`, `project rename` | A | D31/D44 (planners mirrored UI actions in the CLI) | S | **cut** from the CLI. Groups and names are for people. The user asked for agents to create worktrees, not file them |
| A37 | Duplicate verbs `agent send` / `agent output` (aliases of `terminal send/read`) | A | `other-ades.md §workmux / agent-deck` naming | S | **cut**. One verb per action. `terminal send/read` already handles agents |
| A38 | `zookeepr notify` | A | `agents.md §TL;DR 7`, `other-ades.md §Patterns 10` | S | **cut**. Agents already raise toasts through 7501 status (R) |
| A39 | `zookeepr env list` | A | D44 | S | **cut**. v1 commands only address the caller's own environment |
| A40 | `agent wait` variants beyond turn end (`--until blocked\|done\|exit\|any`) | A (the wait itself is Herdr parity, R20) | `agents.md §CLI`, `_review-scope.md F9` | M | **simplify**. Keep `--until turn-end`, with `reason` in the result (it already covers blocked and exit) |
| A41 | `--focus` flag, and CLI-created tabs never steal focus | A | `other-ades.md §Orca` | S | **keep**. Without it, agents would yank the user's view |
| A42 | Close-tab confirmation when the agent is working or blocked | A | `ui-layout-v2.md §Palette` prompts | S | **keep**. It prevents losing a running agent. One prompt |
| A43 | Command palette as the only menu, prompt and chooser; action ids equal CLI verbs | A | `ui-stack.md`, `ui-layout-v2.md §Palette` (Zed, Herdr) | M | **keep**. It is the one surface that replaces menus, a settings UI and the dialogs |
| A44 | `config.toml` instead of a settings UI; "Open config", "Reload config", reload on focus, "Open logs folder" | A | `ui-layout-v2.md §Palette` | S | **keep** "Open config" and "Open logs folder". **Cut** reload-on-focus and keep the explicit action |
| A45 | Collapsible and resizable panel (`Ctrl+Shift+B`, persisted width) | A | `ui-layout-v2.md §C`. It was in the layout C mockup; collapsing is in D26 | S | **keep** collapse. **Cut** the drag-resize and use a fixed 220 px |
| A46 | Showing the 7501 `msg` in tooltips and making it searchable | A | `other-ades.md §Patterns 1` | S | **keep**. It is free context for "what is it asking?" |
| A47 | Windows custom titlebar in the tab strip (46×32 caption buttons, Snap Layouts) | A | `ui-layout-v2.md` (port of Herdr's `titlebar.rs`). It was in the chosen layout | M | **keep**. On Windows 10 the native caption can't be `#000` (OLED, R10). The cheaper fallback is a Windows 11 `DWMWA_CAPTION_COLOR` black caption |
| A48 | Path completion in "Add project" (`fs.complete`) | A | `ui-layout-v2.md §Palette` | S | **keep**. A native picker can't browse WSL paths well |
| A49 | The new-tab chooser preselects the last-used kind | A | `ui-layout-v2.md §Tab strip` | S | **keep** (XS) |
| A50 | Skill stubs written into `~/.claude/skills/zookeepr/` and `~/.agents/skills/zookeepr/` (marker-managed, opt-out) | A (the printed guide is N27) | `agents.md §TL;DR 8` (Orca's `orca skills get` pattern) | S | **keep, but tell the user**. It writes into their home directories, which they should know before M3, like the setup-script surprise. Herdr only prints `hc --skill` |
| A51 | `ZOOKEEPR_ROOT_PATH`, `ZOOKEEPR_WORKTREE_PATH`, `ZOOKEEPR_WORKTREE_NAME` in every terminal (D22, PLAN §Terminal environment) | A | `other-ades.md §Patterns 5` (the setup-script env triple) | S | **cut**. This is a leftover of the removed setup scripts. `zookeepr worktree current` gives the same answer |
| A52 | Repo setup/teardown scripts, `.zookeepr.toml`, SHA-256 approval, `PendingSetup`, `.worktreeinclude`, port blocks | A | `projects-worktrees.md §TL;DR 6`, `other-ades.md §Patterns 5, 6, 8, 14` | L | **cut / deferred**. The user rejected them (D34). Already removed from DECISIONS and PLAN; only A51 remains |
| N1 | One daemon per environment; the WSL daemon runs inside its distro and is reached through `wsl.exe … core connect` | N | "Windows WSL support" + "terminals survive app close" | L | keep |
| N2 | WSL keepalive owned by the daemon, including a headless start from the CLI; `persistence: degraded` banner | N | "terminals survive app close"; "agents can use the app" with the window closed | M | keep |
| N3 | Daemon exits after 60 s with no terminals and no clients | N | "runs on any potato" (no lingering processes) | S | keep |
| N4 | Single app instance; a second launch focuses the running window | N | "run in background like Spotify" (a tray app must not run twice) | S | keep |
| N5 | Tray menu with Quit and "Quit and stop all terminals" | N | "like Spotify" + "terminals survive app close". Without it, the user has no way to stop the cores | S | keep |
| N6 | If no tray host exists, closing the window quits the app | N | the tray request (bare Linux WMs) | S | keep |
| N7 | Safe mode after 3 unclean starts, resume backoff, Resume / "Resume all" | N | "agents auto-resume" (otherwise a crash loop never ends) | M | keep |
| N8 | Shells resume in their last cwd; commands are never re-run (dim notice line) | N | "agents auto-resume" + "terminals survive" | S | keep |
| N9 | Resume shells first, then agents two at a time | N | "runs on any potato" + auto-resume | S | keep |
| N10 | Versioned core copies, a stable management envelope, and the "Restart core (N terminals; agents resume)" banner | N | "terminals survive app close" across app updates (Windows exe locks) | M | keep |
| N11 | Banners for breakaway denied, inbox ConPTY degraded and core disconnected | N | "terminals survive app close", status on Windows | S | keep |
| N12 | Bundled, hash-pinned ConPTY | N | "status area for agents" on Windows (the inbox ConPTY drops OSC 7501) | M | keep |
| N13 | Shell integration (OSC 7/133) for bash, zsh, fish, pwsh and cmd | N | auto-resume in the last cwd; "git info on rows" refresh triggers; status clearing | M | keep (but see A26) |
| N14 | Memory-only scrollback, capped at 10k lines / 8 MiB; attach only the visible tab plus an LRU of 2; zero idle wakeups | N | "as performant as possible + runs on any potato" | M | keep |
| N15 | Default shells (pwsh 7, else Windows PowerShell; login shell) with a config override | N | terminal tabs on Windows and Linux | S | keep |
| N16 | Sprite-drawn box, braille and powerline glyphs | N | the user-specified JetBrains Mono + NF icons rendering correctly | S | keep |
| N17 | Copy/paste chords; IME and dead keys | N | "terminals are tabs" (a usable terminal) | M | keep |
| N18 | Stopped distros dimmed, with a cached tree and "Enter to start"; discovery never boots a distro; `docker-desktop*` hidden | N | "projects per environment (WSL vs Windows)" + potato | S | keep |
| N19 | Per-environment attention badges on the rail | N | "status area for agents" when the agent is in a non-selected environment | S | keep |
| N20 | "Seen" tracking (done until seen, then idle) | N | "animated coloured status" (done must mean unseen) | S | keep |
| N21 | Generated session ids; Codex OSC 7577 capture | N | "agents auto-resume" | M | keep |
| N22 | Every chord rebindable under `[keys]` | N | requested harness Pi collides on `Ctrl+Shift+P/O`; "no Alt+digit" | S | keep |
| N23 | Agents launched through a login-shell wrapper; Windows `.exe`/node entry resolution; prompt passed as argv | N | "create worktree x … start agent" for the four harnesses on Windows and WSL | M | keep |
| N24 | Safe removal (refuse main, locked, caller's own or dirty; keep the branch; no automatic cleanup) | N | "project manager with worktrees" + correctness first | S | keep |
| N25 | `git` CLI inside each environment; event-driven refresh plus a 60 s poll only while focused | N | "status + git info on rows" | M | keep |
| N26 | Worktrees created outside zookeepr appear automatically | N | "reuse existing worktree" (D33a) | S | keep |
| N27 | `zookeepr skill` prints the version-matched guide | N | "agents can use the app … simple Herdr way" (Herdr's `hc --skill`) | S | keep |
| N28 | `status` and `core status/stop/restart`; op ids for long operations | N | the daemon request; CLI correctness for 10-minute git operations | S | keep |
| N29 | Usage fetched in each environment's own daemon; polls only while visible and focused; backoff and `Retry-After` | N | "usage … like Orca" + potato + WSL credentials | M | keep |
| N30 | Per-provider usage switches and `usage.claude.poll` | N | "like Orca" (Orca's OAuth toggle) | S | keep |
| N31 | Toast click opens the exact tab; at most one toast per terminal per 5 s; AUMID Start-menu shortcut | N | "OS notifications yes" | M | keep |
| N32 | Empty, no-tabs and disconnected states | N | "nice UX" | S | keep |
| N33 | Portable zip and tarball with `install.ps1` / `install.sh` and a `.desktop` file | N | Windows + Linux delivery | S | keep |
| N34 | Plain shell tab and the new-tab chooser | N | "terminals are tabs" | S | keep |
| R1 | Windows 10/11 + WSL2 and Linux (X11/Wayland); macOS not designed out | R | "platforms Windows+Linux (macOS untestable)", "Windows WSL support" | — | keep |
| R2 | libghostty-vt terminal core | R | "libghostty" | — | keep |
| R3 | Rust, performance first | R | "Rust + as performant as possible + runs on any potato" | — | keep |
| R4 | Harnesses Claude Code, Codex, omp, pi | R | "harnesses Claude Code/Codex/OhMyPi/Pi" | — | keep |
| R5 | Terminal only: no chat, ACP, remoting or MCP | R | "terminal only (no chat/ACP)", "no remoting" | — | keep |
| R6 | Persistent core daemon; terminals survive closing the app | R | "terminals survive app close (daemon)" | L | keep |
| R7 | Tray app that starts at login in the background | R | "run in background like Spotify (tray, start at login)" | M | keep |
| R8 | Auto-resume of agents | R | "agents auto-resume" | M | keep |
| R9 | OS notifications, on by default | R | "OS notifications yes" | M | keep |
| R10 | OLED `#000`, minimal; colour only for state; no gradients or shadows | R | "very minimal OLED design" | S | keep |
| R11 | Signal palette; working shown as a stepped spinning arc; reduced motion respected | R | "animated coloured status (Signal palette, spinning arc)" | S | keep |
| R12 | Geist UI, JetBrains Mono terminal, Symbols NF icons in tabs | R | "JetBrains Mono NF terminal font + Geist app font + NF icons in tabs" | S | keep |
| R13 | Layout C rail: environment rail + panel + work column | R | "layout C rail", "sidebar = environments + projects", "projects in tabs per environment" | M | keep |
| R14 | Boxed tabs over one terminal; no splits | R | "boxed tabs", "terminals are tabs" | M | keep |
| R15 | Modals and palette dim the background | R | "dimmed modals" | S | keep |
| R16 | No left accent bars; no tinted highlight blocks in inputs or results | R | "avoid this selection bar on the left", "what's this weird shading in the input editor?" | S | keep |
| R17 | Accessibility: AA contrast, focus ring, full keyboard access, zoom, reduced motion | R | "accessibility" | M | keep |
| R18 | No `Alt+digit` bindings | R | "no Alt+digit" | — | keep |
| R19 | Env → project → manual group → worktree → tabs; sibling `<repo>.worktrees/<slug>` | R | "project manager with worktrees", "manual folder groups", "sibling worktrees `<repo>.worktrees`" | L | keep |
| R20 | Agent-control CLI: `project add/list/remove`, `worktree list/current/create/remove`, `terminal new/list/send/read/close`, `agent spawn/list/wait/resume` | R | "agents can use the app like Orca/Herdr ('create worktree x in project x', simple Herdr way)" | L | keep (trim per A36–A40) |
| R21 | Custom names for worktrees | R | "custom names for worktrees" | S | keep |
| R22 | Rows show status glyph, branch, dirty flag and ahead/behind | R | "status + git info on rows" | S | keep |
| R23 | Panel search; "Go to project"; "Go to session" | R | "search projects or sessions" | M | keep |
| R24 | New worktree from a new, local or remote branch; open an existing checkout instead of failing | R | "new worktree from new/local/remote branch and reuse existing worktree" | M | keep |
| R25 | Usage for Claude, Codex and Copilot (Orca sources incl. the chained Claude statusline), polling on, manual ↻ | R | "usage for Claude/OpenAI/Copilot 'like Orca' + manual reload" | L | keep |
| R26 | Usage shown as icon + %, click for detail; 80/90 % tones; short `5h · wk` text when space allows; `show_remaining` | R | "usage icon+% with click detail" + "like Orca" (Orca's collapse levels and used/remaining) | S | keep (`show_remaining` could also go) |
| R27 | AGENTS list across environments | R | "status area for agents" | M | keep |
| R28 | CLI name `zookeepr`; Apache-2.0; native MSVC build | R | "CLI name `zookeepr`", "Apache-2.0", "native MSVC build" | S | keep |
| R29 | No repo setup scripts and no repo config file | R | "no repo setup scripts" ("where did I ask for such feature? No I don't want that") | — | keep |

## Other findings

- **The setup-script leftover in the current docs is A51.** D22 and PLAN §Terminal environment still export `ZOOKEEPR_ROOT_PATH`, `ZOOKEEPR_WORKTREE_PATH` and `ZOOKEEPR_WORKTREE_NAME`. That triple only existed for setup scripts.
- **D27 and PLAN §Theme point to `docs/mockups/DESIGN-NOTES.md`, which did not exist when this audit ran.** Either create the file or drop the reference.
- **Attention appears on five channels at once:** the Attention block, AGENTS, rail badges, the title count and the taskbar flash, plus toasts. Stacking signals like this is the "looks AI generated" pattern the user flagged. Keep two channels (AGENTS with rail badges, and toasts) and one jump key.
- **Config surface:** about 15 of the ~40 `config.toml` keys are A23–A28 knobs. Cutting them shrinks the template, the settings push (`core.settings`) and the tests.

## A items recommended for cutting (minimalism)

1. A1: Attention block (keep `Ctrl+Shift+J`, A2).
2. A3 and A4: title count and taskbar flash/urgency. A5, the BEL attention, is deferred.
3. A6 and A7: Clear status (`Ctrl+Shift+K`, `agent clear`) and the 30 s "no status" tooltip.
4. A8 and A9: the usage disclosure gate and the duplicate master switch. A10: `usage show/refresh` CLI.
5. A12: N−1 protocol compatibility and the compat CI job, deferred until a second release exists.
6. A13 and A14: manual project/worktree/tab reordering, deferred. A16: the `+N` chip.
7. A17 and A18: one tab-cycling scheme. Make `Ctrl+Tab` positional, and drop MRU and `PgUp/PgDn`.
8. A20: "Send next chord to terminal".
9. A21–A24 and A26: `[theme]`, `[ui.harness_icons]`, the blink/ligature/kitty/line-height/fps switches, `font_family` (deferred) and the per-env shell-integration opt-out.
10. A28, A29 and A31: `root_override`, `branch.<b>.base` writes and vs-base counts, and `worktree prune`.
11. A36–A39 and A40's extra modes: CLI group/move/rename verbs, `agent send/output` aliases, `notify`, `env list`, and every `agent wait --until` mode except `turn-end`.
12. A51: `ZOOKEEPR_ROOT_PATH`, `ZOOKEEPR_WORKTREE_PATH` and `ZOOKEEPR_WORKTREE_NAME`.
