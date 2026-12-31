# Accessibility

What zookeepr does for accessibility (D30a), what GPUI 0.3 lets it expose to screen readers, and how each part
is tested. Criteria: `docs/ui/ACCEPTANCE.md` §A11Y, §KEY, §STAT.

## Keyboard

- **Everything is reachable by keyboard** (AC-A11Y-04, AC-A11Y-06). Outside the terminal, `Tab` and `Shift+Tab`
  walk the chrome focus stops in the order of `docs/ui/FIXTURES.md` §7.2.1: rail buttons → hide panel → search →
  Attention → project filter (while it is open) → tree → Agents → tab strip → `+` → caption buttons → back to the rail. Each list (Attention, tree,
  Agents, tab strip) is one stop; the terminal zoom label (shown while the zoom is not 100 %) is a stop between `+` and the caption buttons; arrows, `Home` and `End` move inside it, `Enter` (and `Space` on buttons)
  activates. The terminal keeps `Tab` for the program running in it; chrome focus is entered with a chord
  (`Ctrl+Shift+E` tree, `Ctrl+Shift+A` agents, `Ctrl+Shift+O` search, `Ctrl+Shift+S` project filter, `Ctrl+Shift+P`
  palette). While the find line is open (`Ctrl+Shift+F`), its field and its two buttons are stops after the tab strip.
- The settings page is part of the walk: `Tab` goes from the search to the categories (one stop, ↑/↓ show another) and
  through the controls in view, ↑/↓ by row, ←/→ within one (AC-CONFIG-13).
- The palette, the Edit modal, confirmation dialogs, the Agents page and the list of errors walk their own stops.
- Cancelling an overlay returns focus to the control that opened it, the first one of a chain (palette → Edit
  modal), else to the terminal (AC-TERM-08, AC-KEY-07).
- The Projects header's filter glyph and `+` are focusable but no `Tab` stops (the cycle goes Attention → tree); the
  filter has its chord, and Add project is also the palette row `Add project…`. Row actions (`+`, `⋯`) on hover have palette equivalents.
- **Focus ring**: every focused control shows one 1 px ring (AC-A11Y-04/05): rows, cells and icon buttons an
  inset `muted` outline, inputs their `fg` hairline, text buttons an `fg_strong` border. The ring shows after
  keyboard input only (a click focuses without a ring, R3). A click on a tab, `+` or a caption button leaves focus
  where it was, so the terminal keeps its keys and an overlay opened by a click returns focus to the terminal.

## Contrast

Computed from `docs/ui/ui-spec.toml` (WCAG 2.x relative luminance); AC-A11Y-01/02 check the spec values in
`tests/ui/a11y/tokens.rs`.

| Text | on `bg` #000 | on `fill_hover` | on `fill_selected` | on `input_selection` #3a3a3a |
|---|---|---|---|---|
| `fg_strong` #f0f0f0 | 18.43 | 16.82 | 15.27 | 9.98 |
| `fg` #d0d0d0 | 13.62 | 12.43 | 11.28 | 7.37 |
| `muted` #8a8a8a | 6.08 | 5.55 | 5.04 | 3.29 (never selected: inputs draw their text in `fg_strong`) |
| status colours | ≥ 7.95 | ≥ 7.26 | ≥ 6.59 | — |

All chrome text pairs reach 4.5:1 (AA). `faint` (3.94:1) is for icons only and passes the 3:1 non-text minimum.

The terminal palette (`[colors.ansi]`) is the program's choice of colours, not chrome text, so AC-A11Y-01 does not
cover it. Selected terminal cells are filled with `input_selection` #3a3a3a under their text. The ratios below are
computed; the proposals are the nearest values reaching 4.5:1 (open: a ui-spec decision, the spec is unchanged).

| ANSI colour | on `default_bg` #000 | on selection #3a3a3a | Proposal |
|---|---|---|---|
| `black` #1e1e1e | 1.26 | 1.47 | none: a background colour by convention |
| `bright_black` #6b6b6b | **3.94** | **2.13** | #757575 (4.56 on #000, still 2.47 selected); #a3a3a3 reaches 4.51 selected |
| `red` #e06c75 | 6.57 | **3.56** | #e68991 (4.52 selected, 8.35 on #000) |
| `magenta` #c678dd | 7.13 | **3.86** | #cd8ae1 (4.51 selected, 8.32 on #000) |
| `blue` #61afef | 8.89 | 4.81 | — |
| `cyan` #56b6c2 | 8.87 | 4.80 | — |
| `green`, `yellow`, `white` | ≥ 10.42 | ≥ 5.64 | — |

Alternative for the selected cells: a terminal-only selection fill #292929 keeps `red` (4.55), `magenta` (4.94),
`blue` and `cyan` (≥ 6.1) at AA unchanged; `bright_black` #757575 on it is 3.16.

## Status without colour

Each status glyph has its own shape (grayscale-distinct, AC-A11Y-07), a tooltip with the state name and, for
assistive technology, an image node named by the state (`Blocked`, `Working`, …).

## Zoom and motion

- Terminal zoom `Ctrl+=`/`Ctrl++`, `Ctrl+-`, `Ctrl+0`, `Ctrl+wheel` and the palette rows `Zoom: N %`; UI zoom from
  the palette rows `UI zoom: N %` (rail, panel and tab strip text). Both persist in `ui.json` (AC-A11Y-09,
  `tests/ui/zoom.rs`). While the terminal zoom is not 100 %, the strip's label shows the level and resets it, and
  a pill `Zoom N%` shows after each change (AC-TABS-26, AC-TERM-12).
- Reduced motion: `ui.reduce_motion = true` or the OS setting stops the spinner (AC-STAT-07). The side panes, the palette
  and the dialogs are at their place at once instead of sliding, the wheel scrolls a terminal by whole lines, and a moving
  picture stands until it is clicked. GPUI reads no OS setting itself; the app does (`motion_sys.rs`).

## Screen readers (GPUI 0.3 limitations)

GPUI builds an AccessKit tree while assistive technology is connected: UI Automation on Windows (Narrator,
NVDA), AT-SPI on Linux (Orca). zookeepr gives its controls roles and names:

| Control | Role | Name |
|---|---|---|
| Rail buttons, `+`, caption buttons, hide panel, usage refresh | Button | tooltip text; its chord as keyboard shortcut |
| Tabs | Tab (selected = active) | title |
| Terminal zoom label | Button | `Zoom N%` (its value); description `Reset zoom`; shortcut `Ctrl+0` |
| Project tree, Agents list | Tree, List | `Projects`, `Agents`; the row with the keyboard is reported as focused |
| Tree rows | TreeItem (level, expanded, selected) | project, group or worktree name |
| Attention and Agents rows | Button / ListItem | `Open <worktree> · <harness>`; the agent message as description |
| Palette rows | ListBoxOption (selected) | row title; detail as description; chord as shortcut |
| Filter, palette query, settings search, `Find a variable`, `Name`, `Value`, `Hex colour`, `Glyph name or codepoint` | TextInput | its label or placeholder; the text as value, `hidden` for a secret variable without the focus |
| Settings page | Switch, RadioButton (toggled = chosen), Button, Heading | the setting and its whole value; `Reset <setting>` |
| Settings categories | ListBox, ListBoxOption (selected) | `Categories`; the category |
| Icon and colour cells, rows of the custom icons | Button (selected = current) | icon or colour name |
| Confirmation dialog | AlertDialog | title; body as description; buttons and option named by their text |
| Edit modal | Dialog | its title |
| Status glyphs | Image | the state name |

Limitations:

- **No live regions.** GPUI has no announcement API, so banners, status changes and zookeepr's own notifications are
  not spoken, only heard by their sounds. With **Settings › Notifications › System** the system shows them (D30), and
  its notification is the spoken path for agents that wait or are done.
- **The terminal grid is not exposed.** Its text has no accessibility nodes; a screen reader announces the tab,
  not the output. GPUI's `a11y_synthetic_children` would be the route; it is not used.
- **Nodes exist only for elements with an id and a role**, so plain labels (section headers, counts) are not in
  the tree; their information is in the names above.
- **Untested live.** No screen reader ran against the app in development (WSLg has no AT-SPI registry, M0.S7).
  The manual pass AC-A11Y-11 (MAN-SR: Narrator, Orca) is `human-pending`.

## Tests

- `tests/ui/a11y/walk.rs`: the `s-keyboard-walk` walk, focus after every key, the ring of each stop, the
  expected id set (AC-A11Y-04, AC-A11Y-05).
- `tests/ui/a11y/names.rs`: the AccessKit tree after activation names the controls (AC-A11Y-08); every
  pointer-only control has a keyboard path, a registered action or a key (AC-A11Y-06).
- `tests/ui/a11y/tokens.rs`: token contrast (AC-A11Y-01, AC-A11Y-02) and the measured contrast of painted text
  against the background under it in c3-main, f3-palette and c3-edit-project (AC-A11Y-03, pixel backends).
- `tests/ui/tabs/keys.rs`: roving focus in the strip and the caption buttons by keyboard.
- `src/vm/a11y.rs`: names from tooltips, the Tab keys, roving steps.
