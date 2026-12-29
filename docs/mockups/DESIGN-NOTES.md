# zookeepr UI design notes (round 3)

Status: binding for the next mockup round, 2026-12-13. `DECISIONS.md` wins on conflict. D27 points here for selection and match styles.
Fixed by DECISIONS: true `#000`, 1 px hairlines, Geist / JetBrains Mono (Symbols Nerd Font Mono only as the fallback for text programs produce), chrome icons as SVG assets tinted by the colour tokens (D28 as amended 2026-12-17: the `ui-spec [icons]` glyph outlines, drawn with `svg()` so they stay anti-aliased at 125–150 % scaling; never icon-font text), the Signal palette (D27), colour only for state and always with a glyph, no left accent bars, no tinted block highlights, one animation (the spinning `loading` codicon), the palette as the only chooser and prompt (D29), manual groups only (D31), no setup scripts (D34).

Source code was read on 2026-12-13. Line numbers on `main` branches will drift.
Local refs: Herdr = `/home/mojangplsfix/projects/_refs/herdr-app`, Orca = `/home/mojangplsfix/projects/_refs/orca/src/renderer/src`.

## 1. How good tools solve the same problems

| Component | Pattern | Source |
|---|---|---|
| Selected row | A flat neutral fill across the full row. No bar and no hue. The text does not change weight. | Zed `crates/ui/src/components/list/list_item.rs:326-327` (`selected` → `ghost_element_selected` bg); Zed `crates/project_panel/src/project_panel.rs:664-682,6189-6200` (`marked` = `element_selected`); Zed theme `assets/themes/one/one.json:25-28` (`ghost_element.selected` is a grey); Herdr `defaults/mods/spaces/main.js:479` (`el.bg(t.selected)`, a rounded fill and no bar); Sublime Text filter rows have a row `bg` plus `selected_fg` (https://www.sublimetext.com/docs/themes.html, "filter label properties") |
| Hover | A fill fainter than the selection, and nothing else. | Zed `project_panel.rs:6195-6200` (`element_hover`); Herdr `spaces/main.js:480` and `defaults/layouts/terminals.json` (`hover: #ffffff0d`); Orca `assets/main.css:3121-3127` (4–5.5 % foreground wash) |
| Keyboard cursor vs selection | Two separate signals. The selection is a **fill**. Keyboard focus is a **1 px outline** around the row, drawn only while the list has focus and not right after a mouse click. | Zed `project_panel.rs:6216-6233,6309-6313` (`show_focused_border = !mouse_down && is_active && contains_focus`; `border_1` in `panel_focused_border`); VS Code `list.focusOutline` vs `list.activeSelectionBackground` (https://code.visualstudio.com/api/references/theme-color) |
| Match highlighting (tree filter, picker) | Matched characters get a **foreground colour** (and in Sublime, a separate selected-match colour). There is never a background block. | Zed `crates/ui/src/components/label/highlighted_label.rs:219-231` (`HighlightStyle { color: text_accent }`, no bg); Sublime `match_fg` / `selected_match_fg` (themes doc above); VS Code `list.highlightForeground` / `list.focusHighlightForeground`. Zed's `search.match_background` (`one.json:47`) is used only for editor buffer search, not for lists. |
| Filter vs highlight | Trees can either filter rows or highlight matching rows; VS Code supports both modes. Zed's picker shows "No matches" when nothing matches. | VS Code `src/vs/platform/list/browser/listService.ts:1446-1452` (`defaultFindMode: highlight \| filter`); Zed `crates/picker/src/picker.rs:224` |
| Text input | The picker query is a borderless 36 px row (`h_9 px_2p5`) with a full-width `Divider` under it. There is no box and no fill. | Zed `crates/picker/src/render.rs:96-126` |
| Inline rename / validation (**superseded by R6**: rename happens in a modal, not inline; only the validation-colour idea survives, as R6's `--error` line) | The row becomes the editor in place. The row's focus border carries the validation colour, and the error shows inline only when it happens. | Zed `project_panel.rs:6205-6233` (`validation_color_and_message` replaces the focused border colour); JetBrains https://plugins.jetbrains.com/docs/intellij/validation-errors.html ("inline… do not leave an empty space for the error in advance") |
| Tab strip | The active tab has left and right borders and **no bottom border**, so it opens into the content below. Inactive tabs have a bottom border and muted text. Every tab is separated by a border in the theme's normal `border` colour. | Zed `crates/ui/src/components/tab.rs:112-165`; Windows Terminal `tab.background: "terminalBackground"`, `showCloseButton: always\|hover\|never\|activeOnly`, `tabWidthMode: equal\|titleLength\|compact` (https://learn.microsoft.com/en-us/windows/terminal/customize-settings/themes, …/appearance); Herdr `defaults/mods/terminals-bar/main.js:116-131` (active = bg + edge; inactive = transparent border, dimmer text) |
| Minimal chrome | Show the tab bar only when there are 2 or more tabs. Mark the unfocused split by dimming it, not by adding an outline. | Ghostty `window-show-tab-bar = auto`, `unfocused-split-opacity` (https://ghostty.org/docs/config/reference); WezTerm `hide_tab_bar_if_only_one_tab`, `active_tab`/`inactive_tab` `fg/bg/intensity` (https://wezterm.org/config/appearance.html) |
| Tree indentation / guides | Default indent is 8 px. Indent guides are off until hover. | VS Code `listService.ts:1418-1430` (`workbench.tree.indent` 8, `renderIndentGuides` default `onHover`) |
| Status in a list | One character per state: `*` current, `-` last, `#` activity, `!` bell. A normal window shows no flag. | tmux(1) "window flags" and `window-status-current-style` (https://man7.org/linux/man-pages/man1/tmux.1.html); zellij `simplified_ui`, `pane_frames` (https://zellij.dev/documentation/options.html) |
| Git counters | `↑n` / `↓n` shown as plain text only when non-zero. | Herdr `spaces/main.js:461-462` |
| Section headers | Sentence case ("Projects", "Bots", "Activity") in small semibold muted text, with no letter-spacing. | Orca `components/sidebar/SidebarSectionHeader.tsx:106` (`text-xs font-semibold text-muted-foreground/80`). Orca's uppercase tracked labels (`project-admission/dialog/AddRepoStartSteps.tsx:166`, `workspace-card/details/WorktreeCardPorts.tsx:297`) are its weakest screens; don't copy them. |
| Selected icon button (rail) | The selected dock/panel button gets a toggled fill. There is no side bar. | Zed `crates/workspace/src/dock.rs:1528-1530` (`IconButton … .toggle_state(is_active_button)`) |
| Keyboard hints | Keys are rendered as **muted text**, with no keycap border. Raycast shows each action's shortcut on the right of that action; ↵ runs the primary action and ⌘K/Ctrl K opens the rest. | Zed `crates/ui/src/components/keybinding.rs:254-300` (`text_color(Muted)`, no border/bg); Raycast https://manual.raycast.com/action-panel |
| Palette copy | Placeholders say what to type: Zed's command palette uses "Execute a command...", its branch picker "Switch or type to create a branch…". When the query matches no branch, it becomes the item `Create Branch: "x"…`. | Zed `crates/command_palette/src/command_palette.rs:523-525`; `crates/git_ui/src/branch_picker.rs:1251-1258,1503-1511,1700` |
| New branch / existing branch in one list | One quick pick: "Create new branch...", "Create new branch from...", then local branches and remote branches in the same list. There are no tabs or segmented control. | VS Code `extensions/git/src/commands.ts:32-40,2924,3146` |
| Confirm dialog | The title is the question, followed by one detail line and Cancel + the action. "Esc" is shown as plain dim text, not a keycap. | Herdr `defaults/mods/confirm/main.js:25,42-49`; Herdr `defaults/mods/picker/main.js:258` |
| Current item in a picker | The current item is set in semibold. There is no badge. | Herdr `picker/main.js:229` |
| Usage chips | The label is muted and the value is in the foreground colour, with tabular numbers and `·` separators. | Orca `components/status-bar/usage/StatusBarProviderSegment.tsx:91-107,400-424` |
| Calm chrome | Navigation should recede ("don't compete for attention you haven't earned"). There are fewer icons and no coloured icon plates, and "structure should be felt not seen": fewer separators. | Linear https://linear.app/now/behind-the-latest-design-refresh; Linear limited how much blue "chrome" colour went into its system and went neutral: https://karrisaarinen.com/posts/how-we-redesigned-the-linear-ui/ ; JetBrains New UI "reduce visual complexity… progressively disclose" https://www.jetbrains.com/help/idea/new-ui.html |
| Empty states | One line with the reason ("No [entity] added") and one action. Sentence case. An ellipsis appears only when the action opens further input. | JetBrains https://plugins.jetbrains.com/docs/intellij/empty-state.html |

## 2. AI-generated UI tropes, and where our mockups have them

Sources: "LLM UI Smells & How to Avoid Them" (https://gist.github.com/birep/bb865b2799d3f86d55fde62d7911afbb, HN https://news.ycombinator.com/item?id=50783703) = **S**; StrictThemes "AI slop in UI: the tells" (https://strictthemes.com/guides/ai-slop-ui-tells) = **T**; `skill://redesign-existing-projects` = **K**; user feedback = **U**.

| # | Trope | Source | Where (file › selector / text) |
|---|---|---|---|
| 1 | Left accent bar on the selection | U | layout-c2 › `.tree.selected{border-left:2px}` (ui-mockups row), `.env.selected:before` (2 px rail pill); flows-v2 › `.env.selected`, `.tree.selected`, `.list-row.selected{border-left:2px solid #a9c8ff}` |
| 2 | Tinted selection and callout fills | U, S4 | flows-v2 › `.list-row.selected{background:#1b222a}` (blue), `.agent-options .on` (blue fill + blue border), `.notice{background:#101a17;border:#485b55}` (green callout) |
| 3 | Search matches as highlighted blocks | U | layout-c2 › `.highlight{background:#6e5725}` ("Log", "log"); flows-v2 › `.highlight{background:#4b4429}` ("plan", "PLAN") |
| 4 | Uppercase, letter-spaced micro-labels everywhere | S1, K ("All-caps subheaders everywhere") | layout-c2 › `.section-title` ATTENTION / PROJECTS / AGENTS (10 px, `.07em`); flows-v2 › `.sect` (`.08em`), "SESSIONS · ALL ENVIRONMENTS". `PLAN.md` §UI metrics once prescribed this ("11 px Geist 500 uppercase"); PLAN now follows R9 (user, 2026-12-14). |
| 5 | Step numbering eyebrows | S1 (`01 — FUNCTION…`) | flows-v2 › `.step` "01 / NEW BRANCH" … "04 / AGENT & CREATE" (mono, uppercase) |
| 6 | Grid of identical mini frames | S5, K ("three equal card columns") | flows-v2 › `#flow2-new-worktree.grid` (2×2 shrunken windows) |
| 7 | Keycap chips on every hint, plus footer hint bars | Zed/Raycast counter-pattern | flows-v2 › `.key` in every `.foot` (Tab, ↑ ↓, Enter, Esc); layout-c2 › `.search .key` "Ctrl+Shift+F" inside the field |
| 8 | Helper text that states the obvious | S7 ("a hint beside a button that repeats the button") | flows-v2 › "Cancel is the default action", "Tab change field", "↑ ↓ navigate", "Creates a local tracking branch"; layout-c2 › `.rename-hint` "Enter to save · Esc to cancel", "2 worktrees match “log”" |
| 9 | Context leakage: the UI explains its design or its backend | S2 | layout-c2 › usage `.pop-sub` "most constrained window in rail"; flows-v2 › "From ref · changeable", "Working indicator frames" (a spec demo inside a product dialog), "Agent starts after setup succeeds" / "Start an agent after setup" (setup was rejected, D34), "The existing worktree will be added to this project if needed" |
| 10 | Boxes inside boxes, a border around everything | S5, T3 | flows-v2 › overlay border › `.head` rule › `.segments` box › `.field` box › `.list` rule › `.foot` rule; `.notice` box inside the dialog; modal = `.head` bar + `h2` + `.actions` + `.foot` (three bands for one question). layout-c2 › `.search` box inside the panel, `.new-folder` box, usage `.usage-section` rules plus header and subheader |
| 11 | Double focus treatment ("weird shading") | U | layout-c2 › `.rename-input` (1 px border + 1 px outline at 1 px offset + `#111` fill), `.focused` outline around an already-bordered `.search`; flows-v2 › `.field.focus` (border + blue outline), `.button.default` (fill + outline at 2 px offset) |
| 12 | Segmented controls and chip rows for every choice | S5 | flows-v2 › `.segments` New/Local/Remote, `.toggle` Sessions/Projects, `.agent-options` claude/codex/pi/omp/none |
| 13 | A new grey per element, off-scale spacing, sizes that nearly match | T6, T7, T9 | layout-c2: 35 distinct hex colours, font sizes 9/10/11/12/13/15/16/17/18 px, paddings in 3, 4, 5, 6, 7, 8, 9, 10, 12, 13, 15, 16, 18, 22, 24 px. flows-v2: 24 hex colours and about 25 padding pairs. Colours outside the Signal palette: `#ffb454`, `#58c6ff`, `#72dfac`, `#ff7979`, `#ffbd66` (layout-c2); `#69c8ff`, `#ff9870`, `#83d6a0`, `#ffb095`, `#a9c8ff` focus blue (flows-v2); `--warn`, `--crit`, `--selection-bg #26344a` (`shared/tokens.css`) |
| 14 | Fake sample data | K ("Generic names") | layout-c2 › usage popover `alex@example.com` ×2, `@alex` |
| 15 | Ellipsis in placeholders and status labels | JetBrains ellipsis rule | layout-c2 › "Search projects…" |
| 16 | Redundant chrome | Linear "don't compete for attention" | layout-c2 › `.crumb` bar "zookeepr / ui-mockups / claude" repeats the tree selection and the tab |
| 17 | Decorative or invented status treatment | S3, D27 | flows-v2 › `.spin` is a CSS border ring (6 steps) instead of the `loading` codicon (8 steps); working glyph `ea71` vs `eb19` in layout-c2; blocked `!` drawn bold (600/700) beside regular-weight codicons; the "auto" tag on groups (`.group .auto`) belongs to the removed automatic grouping (D31) |
| 18 | "clean" written out, and other text for the normal state | S3 ("if a state is normal and perpetual, do not display a badge") | layout-c2 › git line "clean" under main, usage-popover, pty-spike |
| 19 | Monospace for things that aren't code | S1 | layout-c2 › `.when` "2m", `.badge`; flows-v2 › `.result-time`, `.step` |
| 20 | Stacked titles | S5 | flows-v2 modal › `.head` "Close terminal" + `.meta` + `h2` "Close a working agent?" with a spinner in the heading |

Skill items that do **not** apply here (DECISIONS overrides them): replacing `#000` with off-black, grain/noise, gradients, tinted shadows, 200–300 ms transitions, press scaling, glassmorphism, skeleton loaders. D27 allows one animation; everything else is static.

## Rules for zookeepr

**R0 Tokens (the only values a mockup may use).**
- Colours:
  - Background: `--bg #000`.
  - Lines: `--line #1c1c1c` (hairlines); `--line-strong #3a3a3a` (popover and dialog edges, control borders).
  - Row fills: `--fill-hover #0f0f0f`; `--fill-selected #1a1a1a`. These are the only non-black areas.
  - Text: `--fg-strong #f0f0f0`, `--fg #d0d0d0`, `--muted #8a8a8a` (6.1:1 on black, 5.0:1 on the selected fill).
  - Disabled and stopped: `--faint #6b6b6b` (3.9:1; icons only).
  - Status: the six Signal colours.
  - Text selection inside inputs: neutral `#3a3a3a`.
  - Delete `--surface`, `--surface-hi`, `--warn`, `--crit` and `--selection-bg` from `shared/tokens.css`.
- Type:
  - Geist at 11 px (rail numbers only), 12 px (secondary text, headers, hints), 13 px (rows, tabs, body) and 15 px (palette query, dialog title).
  - Weights 400 and 500. 600 is only for matched characters and dialog titles.
  - JetBrains Mono 12 px only for branch names, paths and git counters.
  - Times and percentages use Geist with tabular numbers.
- Spacing: 4 / 8 / 12 / 16 / 24 px. Rows are 24 px. Panel side padding is 12 px. Each indent step is 16 px. The tab strip and the panel head are both 32 px, so their bottom hairlines form one line, as in Linear's sidebar/tab alignment.

**R1 Current row** (the worktree shown in the work column, the palette's selected result). Full-bleed `--fill-selected` with the label in `--fg-strong`. No bar, no border, no hue, no weight change. The status glyph keeps its own colour. *Follows Zed `list_item.rs:326`, Herdr `spaces/main.js:479`.*

**R2 Hover.** Full-bleed `--fill-hover`, and the row's actions (`+`, `⋯`) appear at the right. Nothing else changes. *Follows Zed `element_hover`, Herdr `#ffffff0d`, Orca `main.css:3121`.*

**R3 Keyboard cursor.** While a list or tree has keyboard focus, the cursor row gets a **1 px inset `--muted` outline**. The selection is the fill (R1); the cursor is the outline. A row can have both. The outline is hidden after a mouse click and whenever the terminal has focus. This outline is the D30a focus ring for rows. *Follows Zed `project_panel.rs:6216-6233`, VS Code `list.focusOutline`.*

**R4 Matches** (panel filter, palette, pickers).
- Matched characters are `--fg-strong` at weight 600. The rest of the label stays `--fg`; secondary lines stay `--muted`. No background and no hue, because hues mean status.
- The panel filter removes non-matching rows. The ancestors of a match (project, group) stay visible in `--muted`.
- There is no match counter. Zero results show one `--muted` line, "No matches".

*Follows Zed `highlighted_label.rs:219-231`, Sublime `match_fg`/`selected_match_fg`, Zed `picker.rs:224`.*

**R5 Text input.**
- No box and no fill. A field is a row (28 px in the panel, 36 px in the palette): an optional leading icon, then the text, with a 1 px `--line` hairline under it.
- When the field has focus, that hairline turns `--fg`. This is the input's focus ring; never add an outline or offset ring on top.
- The caret is a 1 px `--fg-strong` bar at line height and does not blink. The block cursor is only for the terminal.
- The placeholder is `--muted` and short, with no ellipsis and no chord: "Filter projects", "Go to session", "Branch name".

*Follows Zed `picker/render.rs:96-126`.*

**R6 Edit modal** (rename, new group, icon and colour). *Changed by the user in round 4: renaming happens in a modal, not inline.*
- A small modal (≈ 420 px wide) over the dimmed backdrop. It has a title (e.g. "Edit project"), a name field in the R5 style, and, for projects and groups, an icon grid and a colour swatch row. There is one primary action plus Cancel, and the modal opens with focus in the name field.
- Enter saves and Esc cancels. Neither is explained on screen.
- Errors (empty name, duplicate group) go on one `--error` line under the field. Nothing is reserved in advance.
- Icon and Colour are separate labelled rows. The icon grid shows the curated set (animals first, then general glyphs) and ends with "Custom…". That opens a full Nerd Font name or codepoint search and "Choose image…" in the same modal. The colour row is none, 8 muted swatches and Custom (a hex field with a preview). The current choice is marked with a 1 px `--fg-strong` outline, never a filled highlight.

*Follows the Zed and VS Code rename dialogs, and Linear's project icon/colour picker.*

**R7 Tab strip.**
- 32 px on `#000`. The strip has a bottom `--line` hairline, and each tab has a right hairline.
- The **active tab has left and right hairlines and no bottom hairline**, so it opens into the terminal. Its text is `--fg-strong`; inactive tabs use `--muted`. No fills, no top accent line.
- A tab reads harness icon · title · status glyph. `×` shows only on the active and hovered tab. `+` is a plain glyph after the last tab.
- Width follows the title within 88–200 px (PLAN).

*Follows Zed `tab.rs:112-165`, Windows Terminal `terminalBackground` / `showCloseButton: activeOnly`.*

**R8 Tree.**
- Indent 16 px per level. Chevrons (codicon `chevron-down`/`chevron-right`, `--muted`) appear only on rows that fold. There are no indent guides (the tree is at most 3 levels).
- Projects and groups show chevron · icon · name. The icon is user-chosen (default: folder, `--muted`), and the user's colour tints only the icon (D31, round 4). Worktrees have no icon by themselves, only their status glyph; one the user gives them stands before the name (user, 2026-12-29).
- A worktree row is **one line, 24 px**: status glyph · name · branch (mono 12 `--muted`, only when the row is aliased; truncates first) · right-aligned counters `* ↑2 ↓1` (mono 12 `--muted`, only when non-zero).
- A clean worktree shows no "clean" text. A full tooltip shows branch and path (no base: the scope review dropped `branch.<b>.base`).
- Groups show chevron · icon · name: no trailing `/`, no tag.

*Follows VS Code `listService.ts:1418-1430`, Herdr `spaces/main.js:461-462`, tmux flags.*

**R9 Section headers.**
- "Attention", "Projects", "Agents" in sentence case: Geist 12/500, `--muted`, no letter-spacing, 24 px tall.
- A count is a plain `--muted` number right after the title.
- Header actions (`+`) appear on hover or focus.
- Attention is not drawn when it is empty.

*Follows Orca `SidebarSectionHeader.tsx:106`; S1; K. Confirmed by the user on 2026-12-14 after comparing Zed, VS Code, Linear, Orca and Herdr (DECISIONS §User decisions).*

**R10 Status.**
- One glyph per state in a 14 px box, using the D27 set and Signal colours. Blocked `!` uses the same weight as the codicons.
- Working is the `loading` codicon (`eb19`) stepped 8 times a second; the mockups show it with a static rotation.
- Colour is only on the glyph, never on row text, messages or backgrounds.
- Counts (the rail badge) are a number in the state colour, with no plate.
- Usage at ≥ 80 % uses the `blocked` colour and at ≥ 90 % the `error` colour. There are no extra warn/crit colours.

*Follows tmux flags, S3.*

**R11 Rail.**
- The selected environment gets a 32×32 `--fill-selected` square behind a `--fg-strong` icon. Others are `--muted`; stopped environments are `--faint`. No side pill.
- The trigger of an open popover uses the same fill, with no outline.

*Follows Zed `dock.rs:1528-1530`.*

**R12 Popovers and menus.**
- `#000`, 1 px `--line-strong` edge, no shadow, no radius beyond 2 px, 12 px padding, anchored to the trigger.
- Sections are separated by 12 px of space, not by rules.
- The header row is "Usage" plus the muted "3m ago" plus ↻ (tooltip "Refresh"). No explanatory subtitle.

*Follows Linear "structure should be felt", Orca usage chips.*

**R13 Modal vs inline vs palette.**
- Filtering is **inline**. Rename, new group, and icon and colour changes use the **Edit modal** (R6; user decision, round 4).
- Every prompt is a **palette** step, including New worktree (D29, PLAN §Palette). A short list to pick from is a small menu at the thing (user decision, 2026-12-29).
- A **dialog** is only for destructive confirmation: closing a working agent, removing a worktree, quitting and stopping all.
- A dialog is 420 px on `#000` with a `--line-strong` edge. Its title is the question (15/600), followed by one sentence of consequence. Buttons are right-aligned: "Cancel" (focused by default; focus = its 1 px border turns `--fg-strong`) and a verb + object action ("Close tab") in `--error` text.
- A dialog has no header bar, footer, hint row or icon in the title.

*Follows Herdr `confirm/main.js:42-49`, Raycast destructive actions.*

**R14 Palette.**
- 560 px wide, top-centred, black scrim at 60 %, `#000` with a `--line-strong` edge. The query row follows R5.
- Multi-step prompts show their path as `--muted` text at the left of the query row, for example `New worktree › login-fix ›`. No step numbers.
- Result rows are 28 px: status glyph · harness/kind icon · title, with an optional second line in `--muted` (path or agent message). Times are right-aligned `--muted` ("2m").
- Group headings ("Local branches", "Remote branches") are sentence-case R9 labels, used only when the list mixes kinds.
- No footer.

*Follows Zed picker, VS Code git checkout, Raycast.*

**R15 Keyboard hints.** Chords appear only right-aligned on palette action rows and in tooltips, as `--muted` Geist 12 plain text ("Ctrl+Shift+F"). No keycaps, no hint bars, no "↑↓ navigate / Enter / Esc" anywhere. *Follows Zed `keybinding.rs:254-300`, Raycast.*

**R16 Empty states.** One `--muted` line with the reason ("No projects added.") and one text action ("Add project…", with its chord as R15). No illustration, emoji or "Get started". *Follows JetBrains empty-state.*

**R17 Copy.**
- Sentence case everywhere. Actions are verb + object ("Close tab", "Open worktree"); headers are nouns.
- An ellipsis appears only on an action that opens another prompt.
- No exclamation marks or "please". The UI never explains its own design ("most constrained window") or restates a key.
- Sample data must look real: no "alex". Since 2026-12-27 the one invented account is `you@example.com` (DECISIONS "The website").

*Follows S2, S7, K, JetBrains.*

**R18 Mockup presentation.** One state per full 1280×800 frame, stacked vertically, with a one-sentence caption below. No 2×2 grids, no numbered steps, and no specification demos inside product UI. Every frame reuses the same chrome markup and CSS (`shared/chrome.css`). Today flows-v2 re-implements the rail, panel and tabs differently.

## Do / Don't

- Do mark the current row with a flat `#1a1a1a` fill. Don't use left bars, side pills or tinted (hued) fills.
- Do mark keyboard focus with one 1 px outline. Don't stack a border, an outline and an offset ring.
- Do show matches as bright, semibold characters. Don't put a background behind matched text.
- Do draw inputs as a row with a hairline that brightens on focus. Don't box or shade inputs.
- Do use a 1 px steady bar caret in UI fields. Don't use the terminal block cursor there.
- Do write sentence-case headers in Geist 12/500. Don't use uppercase tracked labels or `01 / STEP` eyebrows.
- Do put every chooser in the palette, as one list. Don't use segmented controls or chip rows to pick a mode.
- Do show a chord as muted plain text on its palette row. Don't draw keycaps, footer hint bars or Enter/Esc legends.
- Do use a dialog only for destructive confirmation, as question + one sentence + Cancel / verb. Don't add header bars, footers or "Cancel is the default action".
- Do let the absence of marks mean normal (clean, idle tab with no agent). Don't write out "clean", "auto" or "N matches".
- Do keep colour on the status glyph only, Signal tokens only. Don't use ad-hoc oranges, blues, salmons or greens.
- Do use 3 text greys, 4 type sizes and 4/8/12/16/24 spacing. Don't pick a new grey or padding per element.
- Do separate with space first and a hairline second. Don't nest boxes or wrap every group in a border.
- Do write literal copy about the user's task. Don't explain the implementation, setup or how the mockup works.
- Do use realistic sample data. Don't use `alex@example.com`, `@alex`, or round fake numbers.
- Do use mono only for branches, paths and counters. Don't use mono for times, badges or labels.
- Do show one state per full-size frame. Don't use 2×2 grids of shrunken windows.
