> Non-authoritative research. Superseded by docs/DECISIONS.md wherever they conflict.

# UI layout v2: sidebar, terminal tabs, agents, usage

> **Research input, not authoritative.** This was written during planning on 2026-12-13. Where it disagrees with [`../DECISIONS.md`](../DECISIONS.md), the decision record wins. Superseded topics include: PTYs in the GUI process, the `zk`/`ZK_*` names, the `zk guest`/`zk-host` relay, passive-only usage, the right agent panel and `~/.cache` deploy paths. See [`../PLAN.md`](../PLAN.md) for the current design.

Scope: window layout, sidebar structure, terminal tab strip, keyboard map, theme tokens and pixel metrics, plus the UI states that come with the new user decisions. This doc **replaces §6 "Window layout" and the binding table in §7 of `docs/research/ui-stack.md`**, and resolves `_conflicts.md` C17 in a new way. The GUI framework, grid painting, sprites, font bundling, OLED principles and the M0 gate in ui-stack.md all still apply.

Date: 2026-12-13. References: `_refs/herdr-app` (Apache-2.0), `_refs/orca` (MIT), Nerd Fonts v3.5.1 `glyphnames.json`.

Binding inputs (user decisions, these override the research docs):
- terminals live in a persistent core daemon that survives closing the window;
- agents auto-resume;
- no splits: a worktree's terminals are **tabs**;
- the **sidebar holds environments + projects + worktrees**, with the environment tabs inside the sidebar;
- sibling worktrees at `<repo>.worktrees/<name>`;
- usage display "like Orca" plus a manual reload;
- binary and CLI name `zookeepr` (GUI `zookeepr-app`), environment variable prefix `ZOOKEEPR_`.

---

## TL;DR

1. **One left sidebar, one tab strip, one terminal. No right panel.** From top to bottom the sidebar holds:
   1. an **environment segmented control** (`Win │ Ubuntu │ Arch`);
   2. a **PROJECTS** tree (project → worktree rows);
   3. an **AGENTS** section listing every agent in every environment, sorted blocked > done > working > idle;
   4. a **USAGE** footer with one line per provider account and a `↻` reload.

   The work column is a 32 px **tab strip** for the selected worktree's terminals, with the terminal below it. On Windows the tab strip row is also the custom titlebar. This copies Herdr's default arrangement (`herdr-app/defaults/layouts/main.json:219-303`: a 268 px sidebar split into top / spaces / agents / 32 px footer, and a work column of tabs over the terminal).
2. **Environments are segmented tabs, not collapsible sections.** Only one environment's project tree shows at a time, so a stopped WSL distro never fills the list with stale rows. Each segment shows a `!n` badge when it has blocked agents. With one environment (the Linux build, or Windows without WSL) the control is hidden.
3. **Worktree rows are one line (24 px):** branch, then `*` if dirty, `↑n↓m` when non-zero, and up to 3 agent status glyphs. Rows carry no other metadata.
4. **Tabs:** harness icon (Nerd Font codicons: `claude` U+EC82, `openai` U+EC81 for Codex, `md-pi` U+F03FF for Pi, `md-pi_box` U+F0400 for omp, `terminal` U+EA85 for shell), then the title, then a status glyph.
   - Width is 88–200 px, the same rules as Orca. When tabs don't fit, the strip scrolls and a `+N` chip appears.
   - **Closing a tab kills its process** (with a confirmation if an agent is working or blocked).
   - **Closing the window kills nothing.** The daemon keeps every terminal running.
5. **Keys:** only `Ctrl+Shift+<key>`, `Ctrl+Tab` and `Alt+<digit>` are taken. Zoom moves to Ctrl+wheel and the palette, because `Ctrl+-` and `Ctrl+Shift+-` would take emacs/readline undo. The command palette is the only menu, prompt and chooser.
6. **Attention is minimal:** the window title becomes `(N) zookeepr`, the taskbar flashes or the urgency hint is set once per new blocked agent, and the `!n` badges update. OS toasts are opt-in (M5).
7. **Usage follows Orca's rules:** used-% per window, warn at ≥80% and crit at ≥90% (`orca/.../usage-health-tone.ts:4-6`), stale values dimmed, errors hidden behind a tooltip, and a reload button (`UsageRefreshButton.tsx`). The reload glyph does not spin: it turns muted while fetching, because the app has no animations.

---

## What the references do

**Herdr** (`herdr-app`):
- **Default layout** (`defaults/layouts/main.json`):
  - The sidebar is a 268 px column (`:219`). It holds `sidebar-top` (46 px, `:229`), then `spaces` and `agents` blocks sharing the rest by weight 1:1 (`:253`, `:267`), then a 32 px `sidebar-footer` (`:283`).
  - The `work` column (`:298`) has a 46 px `tabs` block (`:303`) above the pane area, and an optional 368 px right `panel` for files/changes (`:372`).
  - So: the sidebar holds workspaces *and* agents, tabs go over the content, and there is no agents panel on the right.
- **Agents list:**
  - `RANK = { blocked: 4, done: 3, working: 2, idle: 1 }` (`defaults/mods/agents/main.js:53`).
  - Priority sort is by rank, then recency (`:245`).
  - Blocked rows get a "Needs you" pill, or a bare `!` in compact mode (`:215-216`).
  - Collapsing the sidebar shrinks it to a 44 px rail, chosen by width rather than a flag (`:16-25`).
- **Windows caption strip:** 32 px tall, with 46 px buttons (`src/window/titlebar.rs:32-34`). The `terminals.json` layout puts a `window_drag` tab bar at the top. This confirms that a tab strip can double as the titlebar.

**Orca** (`orca/src/renderer/src/components`):
- **Sidebar** (`sidebar/index.tsx:240-306`):
  - A header, then daemon banners (`SeveredTerminalDaemonBanner`, `StalledTerminalDaemonBanner`, `:253-254`), then WSL notices, then `WorktreeList` grouped by host and repo.
  - Per-host section headers carry stopped-distro and offline indicators (`worktree-list/rows/RepoWslDistroStoppedIndicator.tsx`, `HostSectionHeader.tsx`).
- **Tabs:**
  - Width is sized to content with an 88 px floor and a 220 px cap (`tab-bar/strip/tab-width-rules.ts:2,7`).
  - The strip scrolls on overflow (`tab-strip-overflow-navigation.ts`, `TabStripScrollIndicator.tsx`).
  - The tab activity glyph reuses the worktree roll-up (`terminal-tabs/terminal-tab-activity-status.ts:30-31`).
- **Usage:**
  - Shown as status-bar chips (`status-bar/StatusBarUsageArea.tsx`).
  - Three collapse levels: full, compact, and percent-only with a `+N` overflow (`composition/status-bar-usage-collapse.ts:1-6`).
  - A refresh button that spins while fetching (`StatusBarUsageArea.tsx:274-284`).
  - Health tone 80/90 (`usage/usage-health-tone.ts:4-6`); bars stay grey outside the details card (`:30-36`).
- **WSL stopped:** "`<distro>` is stopped" with a Start button. Only the click boots the distro (`wsl-host-stopped/WslHostStoppedNotice.tsx:10-12`).

What we take: Herdr's arrangement, Orca's tab widths, usage tone/reload/stopped-distro behaviour and its daemon-banner idea. What we drop: Orca's bottom status bar, cards, kanban and per-host grouping; Herdr's mods, sheets, the right files panel and the avatar rail.

---

## Mockups

Legend:
- Harness icons (Nerd Font glyphs, shown here as letters): `C` claude, `X` codex, `π` pi, `Ω` omp, `$` shell.
- Status: `!` blocked, `●` working, `✓` done, `○` idle, `↻` resuming.
- `▌` is the 2 px selection marker. `▔` is the 1 px active-tab underline.

### A. Default, 1280×800, Windows (chosen)

```
┌──────────────────────────────┬────────────────────────────────────────────────────────────────────────────────────────┐
│ ⊞ Win  │ ◆ Ubuntu !1 │ ◆ Arch │ C claude    ! │ $ pwsh       │ X codex     ● │ +                         ─   □   ✕ │ 32px: env segments | tab strip + caption buttons (drag in gaps)
│        ▔▔▔▔▔▔▔▔▔▔▔             │ ▔▔▔▔▔▔▔▔▔▔▔▔▔▔                                                                         │
├──────────────────────────────┼────────────────────────────────────────────────────────────────────────────────────────┤
│ PROJECTS                   + │ ╭───────────────────────────────────────────────╮                                     │
│ ▾ zookeepr                   │ │ ✻ Welcome to Claude Code                      │                                     │
│▌  ui-layout*  ↑2        ! ●  │ ╰───────────────────────────────────────────────╯                                     │
│   main                    ✓  │                                                                                        │
│   fix-pty        ↓1          │  Do you want to make this edit to ui-layout-v2.md?                                     │
│ ▸ herdr-app               ●  │  ❯ 1. Yes                                                                              │
│ ▸ dotfiles                   │    2. No                                                                               │
│                              │                                                                                        │
│                              │                                                                                        │
│                              │                         (terminal: ~130 cols × 50 rows)                               │
├──────────────────────────────┤                                                                                        │
│ AGENTS                     4 │                                                                                        │
│▌! C zookeepr/ui-layout   2m  │                                                                                        │
│ ✓ X zookeepr/main       41m  │                                                                                        │
│ ● Ω herdr-app/main  Arch 14m │                                                                                        │
│ ○ π dotfiles/main            │                                                                                        │
├──────────────────────────────┤                                                                                        │
│ USAGE                      ↻ │                                                                                        │
│ C  5h 42% · wk 18%   2h13m   │                                                                                        │
│ X  5h 12% · wk 48%   4d      │                                                                                        │
│ G  31%               18d     │                                                                                        │
└──────────────────────────────┴────────────────────────────────────────────────────────────────────────────────────────┘
  248 px sidebar + 1 px hairline | work column 1031 px
```

### B. Narrow, ~900×700

The sidebar drops to 208 px. AGENTS hides idle rows behind a "+n idle" line. USAGE folds into a single line (the equivalent of Orca's level 2). Tabs shrink to their 88 px floor and then overflow.

```
┌─────────────────────────┬───────────────────────────────────────────────────────────┐
│ ⊞ Win│◆ Ubuntu !1│◆ Arch │ C claude ! │ $ pwsh   │ X codex ●│ +2  +        ─  □  ✕ │
├─────────────────────────┼───────────────────────────────────────────────────────────┤
│ PROJECTS              + │                                                           │
│ ▾ zookeepr              │                                                           │
│▌  ui-layout*  ↑2   ! ●  │                                                           │
│   main               ✓  │                 (terminal: ~87 cols × 43 rows)            │
│ ▸ herdr-app          ●  │                                                           │
├─────────────────────────┤                                                           │
│ AGENTS                3 │                                                           │
│ ! C zookeepr/ui-l…   2m │                                                           │
│ ✓ X zookeepr/main   41m │                                                           │
│ ● Ω herdr-a…  Arch  14m │                                                           │
│   +1 idle               │                                                           │
├─────────────────────────┤                                                           │
│ C 42 · X 12 · G 31    ↻ │                                                           │
└─────────────────────────┴───────────────────────────────────────────────────────────┘
```

### C. Sidebar collapsed (`Ctrl+Shift+B`, or automatic below 720 px)

The sidebar is hidden completely: no rail. The tab strip gains a leading `≡` toggle, a muted breadcrumb (click opens the palette in jump mode), and an attention chip `!2` that appears only when something is blocked. A usage chip appears only when some provider is at ≥80%.

```
┌──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────┐
│ ≡  Ubuntu › zookeepr › ui-layout  !2 │ C claude  ! │ $ pwsh       │ X codex  ● │ +       C 84%      ─   □   ✕ │
├──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────┤
│                                                                                                                      │
│                                    (terminal: ~162 cols × 50 rows)                                                   │
│                                                                                                                      │
└──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────┘
```

### Rejected arrangements

- **A′, right agents panel** (ui-stack v1 / C17 shape: projects on the left, agents and usage on the right).
  - At 1280 px two chrome columns leave about 760 px, roughly 95 columns. That is too narrow for Claude/Codex TUIs, which lay out at ≥100 columns.
  - It also has to collapse at 900 px anyway.
  - It splits "where is my agent" from "where is my worktree" across the screen.
- **A″, environments as collapsible sections** (Orca's per-host headers).
  - Every environment's tree is on screen at once, and with 2–3 WSL distros the list gets long.
  - A stopped distro's section would either show stale data or have to boot the distro to refresh, which Orca's E9 forbids.
  - The user asked for environment *tabs* in the sidebar.

**Choice: A.**
- It is a single chrome column. At 1280 px the terminal keeps about 130 columns, and about 162 with the sidebar collapsed.
- It is the same structure Herdr ships by default, so the arrangement is already proven.
- The sidebar order goes from scope to global: environment → its projects/worktrees → all agents → account usage.
- The tab strip doubles as the Windows titlebar, so no row is spent on a separate titlebar.

---

## Sidebar structure (exact)

Order from top to bottom, all on `bg #000` with 1 px `border` hairlines between sections:

### 1. Environment switcher (32 px, shares the top row with the tab strip)
- **Form:** a segmented control of equal-height text segments, each `icon label [badge]`.
  - Icons: `md-microsoft_windows` U+F05B3 for Windows; `linux-tux` U+F31A for WSL distros, or the distro logo if one exists in the font (`md-ubuntu` U+F0548, …).
  - Labels: `Win`, then the distro name as registered (`Ubuntu-24.04` is shortened to `Ubuntu` when unique).
  - The active segment is `fg_strong` with a 1 px `accent` underline. Inactive segments are `muted`.
  - Segments are separated by `faint` `│` glyphs. They have no fills or borders.
- **Badges:** `!n` in `blocked` colour when that environment has n blocked agents. Done/working counts are never shown on segments.
- **States:**
  - A stopped distro's segment shows its label in `faint`.
  - A distro that is starting shows `…` after the label.
  - A missing or unregistered distro is removed on the next list refresh.
- **Overflow:** when the segments don't fit, every segment becomes icon-only, with the full label in a tooltip. If that still doesn't fit, show the active segment plus a `▾ n` segment that opens the palette in "Environment:" mode.
- **Hidden** when only one environment exists: Linux builds, or Windows without WSL. The PROJECTS label then sits at the top.
- On Windows, any empty space in this cell is a window-drag region.
- Ordering: `Win` first, then distros in `wsl -l` order. Docker distros are excluded (consolidated question 2).

### 2. PROJECTS (fills the remaining height, scrolls; virtualized with `uniform_list`)
- **Label row (22 px):** `PROJECTS` in 11 px uppercase `muted`, then a right-aligned `+` (codicon `add` U+EA60) that runs `project.add` (palette path prompt, `Ctrl+Shift+O`).
- **Project row (24 px):**
  - A `▾`/`▸` chevron (codicon U+EAB4/U+EAB6), then the project name in 13 px `fg`.
  - When the project is collapsed, the right edge shows the single most urgent agent glyph in its worktrees.
  - Non-git folder projects show no chevron and behave as a single worktree.
  - Order is user-defined (CLI/palette `project.move`), with no drag-and-drop in v1.
- **Worktree row (24 px, indented 16 px):**
  - `branch` in 13 px: `fg` when selected, `muted` otherwise. A detached HEAD shows the short SHA.
  - The dirty marker is `*` appended in `muted`.
  - Ahead/behind is `↑n` / `↓m` in `faint`, 12 px, shown only when non-zero. It is measured against the upstream, or against the base if there is no upstream. The arrows are codicon `arrow_up` U+EAA1 / `arrow_down` U+EA9A spans.
  - On the right: up to 3 agent status glyphs, one per agent terminal, most urgent first, then `+n`.
  - The main checkout is always the first row and carries no extra marker; its tooltip says "main checkout".
- **Selection and focus:**
  - The selected worktree (the one shown in the tab strip) gets a 2 px `fg_strong` left marker `▌` and no fill. Leaving it unfilled keeps lit pixels low on OLED.
  - The keyboard cursor, while the sidebar has focus, gets a `surface_hi` fill.
  - Mouse hover gets a `surface` fill.
- **Hover affordances:** on hover, the project row shows a `+` that runs `worktree.create` for that project. No other buttons appear on hover. Removal is done via the palette or the `Delete` key.
- **New worktree flow:**
  1. The palette prompts `name` and pre-fills the branch with the same name.
  2. Base defaults to the default branch; `Tab` edits it.
  3. The worktree is created at `<repo>.worktrees/<name>` in the project's own environment.
  4. The new row is selected and the new-tab chooser opens (`Esc` = no tab).
  5. While git runs, a pending row is shown in `faint` with `…`.

### 3. AGENTS (content-sized, capped at 40% of sidebar height, then scrolls)
- **Label row (22 px):** `AGENTS` with the total count right-aligned. Clicking the label collapses the section to just the label, which then shows `!n` if anything is blocked.
- **Scope:** **all agents across all environments and projects**, including environments whose segment is not active.
- **Sort:** `blocked > done > working > idle` (Herdr `RANK`), then most recent state change first.
- **No section headers.** Unlike ui-stack v1's "NEEDS YOU / WORKING …" headers, the glyph column carries the grouping, which saves 4 rows.
- **Row (24 px):**
  - status glyph (14 px box),
  - harness icon,
  - `project/branch`, truncated in the middle,
  - a `faint` environment tag, only when the environment is not the active one,
  - time since the last change, right-aligned in `muted` 12 px. It reads `<1m`, `14m`, `2h` or `3d`, and recomputes only on repaint or a 60 s tick while the window is focused.
- **Click/Enter:** switch environment → expand the project → select the worktree → activate the tab → focus the terminal. Viewing a `done` agent turns it `idle` (Herdr semantics).
- **Narrow (sidebar < 230 px):** idle rows fold into `+n idle`.
- An agent whose environment is stopped (impossible while it runs) or whose daemon connection was lost shows the `faint` glyph.

### 4. USAGE footer (content-sized; hidden when no provider has data and none is configured)
- **Label row (22 px):** `USAGE`, with a right-aligned `↻` (codicon `refresh` U+EB37) that runs `usage.refresh`.
  - While a refresh runs, `↻` turns `faint` and ignores clicks. There is no spinner.
  - The tooltip shows "updated 3m ago".
- **Rows (18 px, 12 px JetBrains Mono so digits don't jitter):** one per deduplicated account.
  - The line shows: provider icon (`claude` U+EC82, `openai` U+EC81, `copilot` U+EC1E), the windows (`5h 42% · wk 18%` for Claude/Codex, `31%` monthly for Copilot), then the countdown to the next reset of the most-used window.
  - When there are 2+ accounts of one provider, the line also shows a short account label.
- **Tone** follows Orca:
  - `muted` normally, `warn` at ≥80% used, `crit` at ≥90%.
  - Dimmed to `faint` when stale (> 30 min, usage.md).
  - A window whose reset time has passed is dropped.
  - On error the row is hidden and the tooltip holds the reason.
- **Click a row:** opens the palette in "Usage" mode. It shows each window with its exact reset time, the source (statusline, rollout, cache or network) and the last update. It also offers "Refresh <provider>".
- **Narrow:** a single line, `C 42 · X 12 · G 31  ↻`, showing the max used-% per provider.

### 5. Resizing
- The sidebar width is set by dragging its right hairline (4 px hit zone), from 200 to 360 px. The default is 248. The width is persisted.
- The inner sections don't have drag handles. AGENTS and USAGE size to their content with caps, and PROJECTS takes the rest.

---

## Terminal tab strip

**Row:** 32 px, `bg`, with a bottom 1 px `border` hairline. On Windows it is the caption row:
- Caption buttons are 46×32 (Herdr `titlebar.rs:32-34`) and use GPUI window-control areas so Win11 Snap Layouts work.
- Space after the last tab is a drag region.

On Linux with SSD the row is identical, minus the caption buttons. On Linux CSD fallback the app draws the buttons.

**Tab content, left to right** (12 px horizontal padding, 6 px gaps):
1. **Harness icon** as a 14 px icon span in `Symbols Nerd Font Mono`. The harness comes from the launch spec (we launched it), not from guessing.

   | Harness | Glyph | Codepoint |
   |---|---|---|
   | Claude Code | `nf-cod-claude` | U+EC82 |
   | Codex | `nf-cod-openai` | U+EC81 |
   | Pi | `nf-md-pi` | U+F03FF |
   | OhMyPi (omp) | `nf-md-pi_box` | U+F0400 |
   | shell (pwsh/cmd) | `nf-cod-terminal_powershell` / `nf-cod-terminal_cmd` | U+EBC7 / U+EBC4 |
   | shell (bash/zsh/fish) | `nf-cod-terminal` | U+EA85 |

   `cod-claude` and `cod-openai` exist in Nerd Fonts **v3.5.1** (verified in its `glyphnames.json`; the request is in ryanoasis/nerd-fonts#2001). **Pin the Symbols font to ≥ v3.5.1.** The icons are overridable in config: `[ui.harness_icons]`.
2. **Title:** a user rename (palette `tab.rename`) wins. Otherwise the sanitized OSC 0/2 title, with leading spinner/braille glyphs stripped, capped at 40 characters. Otherwise the harness name, or the shell's executable name.
   - 13 px Geist.
   - The active tab is `fg_strong` with a 1 px `accent` underline. Inactive tabs are `muted`. A tab with unseen output gets no extra decoration: status glyphs already cover agents.
3. **Status glyph** (agents only): `!` `●` `✓` `○`, `✗` for error (shown in blocked colour), or `↻` while resuming.
4. **Close `✕`** (codicon `close` U+EA76): shown on hover and on the active tab only. Otherwise its 14 px slot is reused by the status glyph, so the width doesn't jump.

**Width:** sized to content with a minimum of 88 px and a maximum of 200 px (Orca `tab-width-rules.ts`). Long titles truncate first.

**`+` button** after the last tab: runs `tab.new` and opens the new-tab chooser in the palette:
- The rows are: `Shell`, `Claude Code`, `Codex`, `omp`, `Pi`, and any custom launch profiles from config.
- The last-used kind is preselected, so `Ctrl+Shift+T Enter` repeats it.
- Harnesses that aren't installed in the environment are shown `faint` with "not found on PATH".

**Overflow:**
- When tabs at 88 px don't fit, the strip scrolls horizontally (wheel or touchpad).
- The active tab is always scrolled into view.
- A `+N` chip before `+` counts the hidden tabs. Clicking it opens the palette filtered to this worktree's tabs.
- There are no arrow buttons and no multi-row strip.

**Reorder:** drag a tab within the strip, or use palette `tab.move_left` / `tab.move_right`. Tab order is stored by the core, so `zookeepr tab list` reports the same order.

**Close semantics:**
- `✕`, middle-click or `Ctrl+Shift+W` **kills the terminal's process tree in the daemon** (job object on Windows, process group plus SIGHUP on Linux/WSL) and removes the tab.
- Confirmation goes through a palette prompt ("Kill claude in zookeepr/ui-layout? Enter / Esc") **only** when the tab is an agent in `working` or `blocked`, or a shell with a foreground child other than itself.
- Process exits by itself:
  - exit code 0 → the tab closes (Windows Terminal's "graceful" mode);
  - non-zero → the tab stays and shows `[exited N] · Enter restart · Ctrl+Shift+W close` as a muted line in the grid.
  - An agent's `done`/`error` record that is still unacknowledged stays visible in AGENTS until the tab is closed or viewed (C18).
- Closing the last tab leaves the worktree empty (see States). It does not move to another worktree.
- **Closing the window** (`✕` caption, Alt+F4, or the WM close) detaches the GUI. It doesn't ask for confirmation and doesn't kill anything. Terminals and agents keep running in the core.
- Palette `app.quit_all` ("Quit zookeepr and kill all terminals") is the only way to stop everything. It confirms with the count, e.g. "7 terminals, 3 agents".

---

## Keyboard

Rules:
- The app may only take `Ctrl+Shift+<key>`, `Ctrl+Tab`/`Ctrl+Shift+Tab`, and `Alt+<digit>`.
- It never takes bare `Ctrl+<key>`, `Alt+<letter>`, `Esc`, `Shift+Tab` (Claude Code's mode cycle) or function keys.
- It never takes `Ctrl+Shift+-`: on US layouts that is `Ctrl+_`, readline/emacs undo.
- Every binding is in the action registry and can be rebound or set to `"none"` in config.
- Dispatch order is unchanged from ui-stack §7: palette → global → focused list → terminal.

| Action id | Keys | Notes |
|---|---|---|
| `palette.open` | `Ctrl+Shift+P` | Actions + jump targets |
| `tab.new` | `Ctrl+Shift+T` | New-tab chooser; Enter = last-used kind |
| `tab.close` | `Ctrl+Shift+W` | Kills the process (confirms only if agent busy/blocked) |
| `tab.next` / `tab.prev` | `Ctrl+Tab` / `Ctrl+Shift+Tab` | Within the selected worktree |
| `tab.select_n` | `Alt+1…8`, `Alt+9` = last | Was `project.select_n` in v1. Alt+digit is readline digit-argument; rebind if you use it |
| `worktree.next` / `worktree.prev` | `Ctrl+Shift+]` / `Ctrl+Shift+[` | Visible tree order, crosses projects within the environment |
| `worktree.create` | `Ctrl+Shift+N` | Palette prompt |
| `project.add` | `Ctrl+Shift+O` | Palette path prompt with completion in the active environment |
| `sidebar.focus` | `Ctrl+Shift+E` | Focus the PROJECTS tree (Explorer convention). Was `env.next` in v1 |
| `agents.focus` | `Ctrl+Shift+A` | Focus the AGENTS list |
| `agent.next_attention` | `Ctrl+Shift+J` | Jump to the most urgent agent (blocked, then done) |
| `sidebar.toggle` | `Ctrl+Shift+B` | Hide/show (layout C) |
| `edit.copy` / `edit.paste` | `Ctrl+Shift+C` / `Ctrl+Shift+V` | Also right-click copy/paste (Windows Terminal style) |
| `zoom.in/out/reset` | `Ctrl+wheel`, palette | No default chord (see rules) |

**Keys while a sidebar list has focus** (they are never delivered to the terminal):
- `↑/↓` move the cursor; `←/→` collapse or expand a project.
- `Enter` selects and focuses the terminal. `Esc` returns focus to the terminal.
- `[` and `]` switch environment.
- `Delete` runs `worktree.remove` (with a palette confirmation) on a worktree row, or `project.remove` on a project row. Removing a project only takes it out of the list; nothing is deleted on disk.
- In AGENTS, `Enter` jumps.

Environment switching is otherwise done by clicking a segment, with `[`/`]` in the focused sidebar, or with palette `Environment: <name>`. It is rare enough that it doesn't get a global chord.

**Palette scope.** It is the only overlay: 560 px wide, top-centred, `surface` background, `border_focus` border, 2 px radius. Its modes:
1. **Actions:** every registry action, with its key hint. These are the same ids as the `zookeepr` CLI.
2. **Jump:** fuzzy search over `env › project › worktree › tab` and over agents.
3. **Prompts:** new worktree (name/base), add project (path with completion via the core in that environment), rename tab, confirmations (kill tab, remove worktree, quit all, start a stopped distro).
4. **New-tab chooser.**
5. **Usage details** plus per-provider refresh.
6. `Open config`, `Reload config`, `Open logs folder`.

Not in the palette: file search, settings forms, git operations other than create/remove worktree, and any chat surface.

---

## Theme tokens and metrics

Tokens are carried over from ui-stack.md §5 unchanged except for the rows marked **Δ**.

| Token | Hex | Use (v2) |
|---|---|---|
| `bg` | `#000000` | Everything: window, sidebar, tab strip, terminal |
| `surface` | `#0c0c0c` | Palette background; **Δ** row hover |
| `surface_hi` | `#161616` | **Δ** keyboard cursor row in focused lists only. The selected worktree/tab gets no fill |
| `border` | `#1c1c1c` | 1 px hairlines: sidebar edge, section separators, under the tab strip |
| `border_focus` | `#3a3a3a` | Palette border, input underline |
| `fg` | `#d0d0d0` | Terminal fg, selected worktree label, project names |
| `fg_strong` | `#f0f0f0` | Active tab label, active environment segment, `▌` marker, palette query |
| `muted` | `#8a8a8a` | Inactive tabs/segments, unselected branches, section labels, times, usage text |
| `faint` | `#4a4a4a` | ↑↓ counts, separators, stopped-environment label, environment tags, stale usage, pending rows |
| `accent` | `= fg_strong` | 1 px underline on the active tab and the active environment segment |
| `working` | `#e5c07b` | `●` |
| `blocked` | `#f0705f` | `!`, `✗` (error), `!n` badges, title count |
| `done` | `#76a8ff` | `✓` |
| `idle` | `#5c5c5c` | `○` |
| `warn` | `#e5c07b` | Usage ≥ 80% |
| `crit` | `#f0705f` | **Δ** usage ≥ **90%** (Orca; was 95%), daemon-disconnected text |
| `selection_bg` | `#26344a` | Terminal and text selection |
| `scroll_thumb` | `#2a2a2a` | Terminal scroll indicator |

Status glyphs are always glyph + colour. In chrome they are drawn as explicit `Symbols Nerd Font Mono` spans in a 14 px box, so they never depend on Geist's coverage:
- blocked `!` (Geist text, bold)
- working `cod-circle_filled` U+EA71
- done `cod-check` U+EAB2
- idle `cod-circle` U+EABC
- error `cod-error` U+EA87
- resuming `cod-sync` U+EA77 (static, `muted`)

The terminal palette is unchanged.

**Pixel metrics** (logical px, ×scale factor, snapped to device pixels):

| Element | Value |
|---|---|
| Top row (environment segments \| tab strip \| caption) | 32 |
| Windows caption button | 46 × 32 |
| Sidebar width | 248 default, 200–360 drag, 208 auto at < 1024 px window, hidden at < 720 px |
| Section label row | 22, 11 px Geist 500 uppercase, +0.05em tracking, `muted`, 12 px left padding |
| Project / worktree / agent row | 24; worktree indent 16; 12 px side padding |
| Usage row | 18, JetBrains Mono 12 px |
| Tab | 32 tall, 12 px h-padding, 6 px gaps, width 88–200 |
| Icon box | 14 × 14 (status and harness icons in chrome) |
| UI text | Geist 13 px (400; 500 for active), secondary 12 px |
| Terminal | JetBrains Mono 13 px, line height ×1.15 rounded, padding 6 px horizontal / 4 px vertical |
| Hairlines | 1 px `border`; selection marker 2 px; active underline 1 px |
| Palette | 560 wide, rows 28, max 12 visible rows |
| Radius | 0 everywhere; palette 2 |

At 1280×800 on Windows (scale 1): the terminal is (1280 − 249 − 12) / 7.8 ≈ **130 columns** and (800 − 33 − 8) / 15 ≈ **50 rows**. Collapsed, it is ≈ 162 columns. [INFERENCE: JetBrains Mono advance = 0.6 em.]

---

## States

**Empty, no projects:**
- The sidebar shows the environment switcher and `PROJECTS +`, then one `muted` line: `No projects — Ctrl+Shift+O`.
- AGENTS and USAGE are hidden unless they have data.
- The terminal area is `bg` with three centred `muted` lines: `Add project  Ctrl+Shift+O`, `Command palette  Ctrl+Shift+P`, `zookeepr --help  (agents can drive the app)`.
- There is no splash screen, logo or onboarding.

**Worktree with no tabs:** the strip shows only `+`. The terminal area shows `New tab  Ctrl+Shift+T` centred.

**WSL distro stopped** (Orca E9: only an explicit action boots it):
- The segment label is `faint`.
- Selecting it shows the project tree from the last cached state, all `faint` and with no git counts, plus a top notice row: `Ubuntu is stopped · Enter to start`.
- Starting runs `wsl.exe -d <distro>` via the core. The label shows `…` until the host helper answers.
- Nothing in the GUI boots a distro implicitly: not usage reads (UNC), not git refresh, not hovering.
- Auto-resume is the exception. The core boots a distro at startup **only** if that distro had live agent terminals at the last shutdown (see open question 1).

**Daemon disconnected / reconnecting:**
- The GUI is a client of the core. If the control or stream connection drops:
  - every terminal freezes on its last frame, dimmed to 60%;
  - input is not sent;
  - the tab strip's right side shows `⚠ core disconnected — reconnecting` in `crit`, with codicon `debug_disconnect` U+EAD0;
  - the window title becomes `zookeepr — reconnecting`.
- The GUI retries attaching with backoff (250 ms → 5 s). If no core is listening it spawns one (the same start path as launch). When it reattaches, it requests full frames and the banner disappears.
- If the core had crashed, its terminals are gone. The restarted core runs auto-resume, and agent tabs show `↻` until their first status.
- After 30 s without success the banner changes to `core not running · Enter: restart · see logs` (palette `Open logs folder`).
- This follows Orca's daemon banners in the sidebar (`sidebar/index.tsx:253-254`), but as one line in the tab row so the sidebar layout stays stable.

**Agent resuming / resume failed:**
- After a restart, agent tabs reappear in their saved order, with glyph `↻` and title `claude (resuming)`.
- If the harness reports no resumable session, the terminal shows a `muted` line: `could not resume — Enter: start fresh · Ctrl+Shift+W: close`.
- Shell tabs are re-spawned at their last cwd. Scrollback from before the crash is not restored in v1.

**Agent blocked (attention), minimal by default:**
1. The window title becomes `(N) zookeepr`, where N is the number of blocked agents.
2. The taskbar flashes (`FlashWindowEx`, `FLASHW_TRAY | FLASHW_TIMERNOFG`, once per new blocked transition) and the X11 urgency hint / xdg-activation is set, but only when the window is unfocused or the agent's tab isn't visible.
3. The environment segment shows `!n`, plus the AGENTS row and the worktree and tab glyphs.

Not by default:
- OS toast: opt-in `notify.os = true`, M5. Unpackaged Windows apps need an AppUserModelID to show toasts.
- Sound.
- Focus stealing.
- Windows taskbar overlay icon.

While the GUI is closed, nobody is notified: the daemon has no notifier in v1. `zookeepr agent list` and the next GUI start show the state.

**Usage unavailable:**
- If no provider has data, the USAGE section is hidden.
- A provider that is configured but has no data shows `C  —` with a tooltip reason, e.g. "updates when Claude next runs".

---

## Deltas vs ui-stack.md

| Area | ui-stack.md (v1) | v2 (this doc) |
|---|---|---|
| Top row | Titlebar = environment group + project tabs + usage meters | Left cell: environment segments (sidebar top). Right: **terminal tab strip** + caption buttons. No project tabs, no usage in the top row |
| Environment switcher | Titlebar group `WIN WSL·Ubuntu` | Segmented control at the sidebar top, `!n` badges, hidden with one environment |
| Projects | Titlebar tabs, `Alt+digit` | Sidebar tree (project → worktree rows); `Alt+digit` now selects terminal tabs |
| Worktree rows | Branch + aggregated glyph | Branch, `*` dirty, `↑n↓m`, up to 3 agent glyphs |
| Terminals | Sidebar list under worktrees; "replaces a tab bar" | **Tab strip** above the terminal with harness icon, title, status, close; overflow scroll + `+N` |
| Terminal header line | `<agent> · <branch> · <cwd>` above the terminal | Removed (the tab and sidebar selection carry it; +1 terminal row) |
| Agents | Right panel 260 px with section headers, collapses < 1280 | Sidebar AGENTS section, no headers, capped at 40%; **no right panel** |
| Usage | Titlebar meters `cc 5h 42%`; crit ≥ 95% | Sidebar USAGE footer, one line per account + `↻` reload; crit ≥ **90%** (Orca) |
| Close semantics | Not specified (PTYs died with the app) | Tab close kills its process; window close detaches; `app.quit_all` kills everything |
| Keys | `Ctrl+Shift+E` env.next; `Ctrl+Shift+[ ]` project; `Ctrl+= - 0` zoom; `Ctrl+Shift+A` panel | `Ctrl+Shift+E` sidebar focus; `Ctrl+Shift+[ ]` worktree; zoom via Ctrl+wheel/palette; `Ctrl+Shift+O` add project; `Ctrl+Shift+A` agents list focus |
| Selection styling | `▌` marker + `surface_hi` | `▌` only for selection, `surface_hi` only for the keyboard cursor, `surface` for hover |
| New states | — | Daemon disconnected/reconnecting, resuming/resume-failed, distro stopped (no implicit boot) |
| Icons | Generic | Harness codicons pinned to Nerd Fonts ≥ v3.5.1 (`cod-claude`, `cod-openai`) |
| Persisted UI state | `active_project_per_env, …, agents_w, agents_visible` | Drops `agents_w`/`agents_visible`. Adds `collapsed_projects`, `agents_collapsed`. Tab order/titles move to core state |
| Module sketch | `titlebar.rs`, `sidebar.rs`, `agents_panel.rs` | `topbar.rs` (env cell + tab strip + caption), `sidebar/{envs,tree,agents,usage}.rs`, `tabs.rs`; `agents_panel.rs` removed |

This also supersedes `_conflicts.md` C17's canonical resolution ("top row with environment/project tabs…, no terminal tab strip…, optional right panel") and the glossary row "Display", following the new user decisions.

---

## Interfaces needed from other chunks

- **Core/daemon:**
  - A tab list per worktree with stable ids, order and title (OSC and user-renamed).
  - Harness kind, exit code, and the foreground-child check (for the close confirmation).
  - `kill(tab)`; attach/detach/reattach with full-frame resync; liveness events for the disconnect banner.
  - Resume state per tab (`resuming`/`failed`).
  - Distro run state and `start_distro`.
- **Projects:** a per-worktree `{branch | sha, dirty, ahead, behind}`, refreshed without booting stopped distros; a pending-create row; path completion for `project.add`.
- **Agents:** `{status, error_kind, since, seen}` per tab; the aggregate is computed in the UI (most urgent, top 3).
- **Usage:** merged `Vec<UsageRow>` with per-window `used_pct`, `resets_at`, `stale`, `source` and `error`; a `RefreshNow` that returns completion so `↻` can come back from `faint`.

---

## Open questions

1. **Auto-resume vs stopped WSL distros.** Should the core boot a distro after reboot just to resume its agents? Recommended default: **yes, only distros that had live agent terminals at shutdown**. Shell-only distros stay stopped until selected.
2. **Notifications while the GUI is closed.** Should the daemon send an OS toast when an agent blocks and no GUI is attached? Recommended default: **no in v1**; it is opt-in with `notify.os` (M5).
3. **Alt+digit for tabs** conflicts with readline's `digit-argument`. Keep the default (Windows Terminal and Herdr users expect it), or move to `Ctrl+Shift+1…9`? Recommended: **keep `Alt+digit`**; it is rebindable.
4. **Terminals outside projects** (a per-environment `~` scratch row)? Recommended: **no**. Add the home folder as a plain-folder project if wanted.
5. **Environment segment labels:** full distro name, or icon-only by default? Recommended: **label, falling back to icon-only on overflow**.

---

## Work items

- [ ] Root layout v2: top row (env cell \| tab strip \| caption) + sidebar column + terminal; sidebar drag-resize 200–360, persisted width, auto 208 at < 1024 px, auto-hide at < 720 px **(M0, M)**
- [ ] Windows caption row in the tab strip: 46×32 buttons, Snap Layouts control areas, drag regions in gaps (port of Herdr `titlebar.rs`); Linux SSD request + CSD fallback **(M0, M)**
- [ ] Theme v2 tokens (hover/cursor split, crit 90) and metrics consts; status glyph spans via Symbols NF; pin Symbols Nerd Font Mono ≥ v3.5.1 and assert `cod-claude`/`cod-openai` glyph ids exist at startup in debug builds **(M0, S)**
- [ ] Tab strip: content-sized tabs 88–200, harness icons, title sanitization (OSC title, spinner strip, rename), status/close slot, `+` chooser, horizontal scroll + active-in-view + `+N` chip, drag reorder **(M1, M)**
- [ ] Close semantics: `tab.close` kill via core with busy/blocked/foreground-child confirmation; graceful exit handling (0 closes, non-zero keeps `[exited N]`); window close = detach; `app.quit_all` **(M1, M)**
- [ ] Daemon connection states: frozen dimmed frames, input gating, reconnect banner, backoff + spawn-if-absent, full resync on reattach, "core not running" fallback **(M1, M)**
- [ ] Environment segmented control: icons/labels, `!n` badges, stopped/starting states, icon-only and `▾ n` overflow, hidden with one environment, `[`/`]` in focused sidebar **(M1, S)**
- [ ] WSL stopped-distro notice row + palette confirm → `start_distro`; audit that no UI path triggers UNC/`wsl.exe` on a stopped distro **(M1, S)**
- [ ] PROJECTS tree: project/worktree rows (`uniform_list`), branch/`*`/`↑↓`, top-3 agent glyphs, collapse, `▌` selection vs `surface_hi` cursor vs `surface` hover, keyboard nav, `Delete` → remove prompt **(M2, M)**
- [ ] Add-project and new-worktree flows in the palette (path completion via core; name/base prompt; sibling `<repo>.worktrees/<name>`; pending row; open chooser after create) **(M2, M)**
- [ ] Palette modes: actions, jump (env › project › worktree › tab, agents), prompts/confirmations, new-tab chooser, environment switch **(M2, M)**
- [ ] Keymap v2 in `actions.rs` (table above), with config rebind/`"none"`; remove zoom chords; Ctrl+wheel zoom **(M2, S)**
- [ ] AGENTS section: global sort (blocked > done > working > idle, then recency), env tags, time-since with focused-only 60 s tick, 40% cap + scroll, `+n idle` fold, jump on click/Enter, done → idle on view, `agent.next_attention` **(M3, M)**
- [ ] Resume UI: `↻` glyph/`(resuming)` title, resume-failed inline line with Enter-to-start-fresh **(M3, S)**
- [ ] Attention: `(N) zookeepr` title, `FlashWindowEx` / X11 urgency / xdg-activation once per transition when unfocused or tab hidden, `!n` badges **(M3, S)**
- [ ] USAGE footer: per-account rows, Orca tone 80/90, stale dim, hidden on error with tooltip, `↻` reload (faint while running), one-line narrow form, palette usage-details mode, collapsed-layout ≥80% chip **(M4, M)**
- [ ] Collapsed layout C: `≡` toggle, breadcrumb → jump palette, `!n` attention chip, usage warn chip **(M4, S)**
- [ ] Opt-in OS toasts (`notify.os`) incl. Windows AUMID handling **(M5, S)**
- [ ] Layout polish and budget check: idle repaint audit (no timers besides the focused 60 s tick), WARP/llvmpipe frame time for sidebar + tab strip, 900/1280 px screenshots in docs **(M5, S)**
