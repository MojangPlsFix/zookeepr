# M1.U11: keyboard layouts, AltGr and dead keys (manual matrix)

This is the manual half of M1.U11 (AC-TERM-11, MAN-IME) and of the layout rule in PLAN §Keybindings. Automated
coverage, which uses keystrokes in the shapes GPUI reports, lives in:
- `tests/fast_terminal_input.rs` `german_altgr_and_dead_keys_type_text`;
- `tests/ui/key.rs` `german_layout_chords_reach_the_app` and `german_altgr_and_dead_keys_reach_the_program_as_text`;
- the vendored mapper tests (`PATCHES.md`, key equivalents).

This matrix checks real layouts end to end. Record each run in `docs/checklists/release-evidence.md`: date, build
(`git rev-parse --short HEAD`), platform column and one result per step (`pass`, or `fail: <what happened>`).

Columns: **Win** (native Windows 11), **X11** (Linux X11, or WSLg with `WAYLAND_DISPLAY` unset), **WL** (Wayland:
WSLg or a native compositor).

## 0. Setup

1. Start a dev instance with `just dev` on Linux, or `just win launch` for Windows. Open one worktree with a shell
   tab, and keep a second worktree in the tree for step A6.
2. Make German (Germany, QWERTZ) the active keyboard:
   - **Win**: Settings → Time & language → Language & region → your language → Keyboards → Add a keyboard → German.
     Switch to it with `Win+Space` while zookeepr is in front; the taskbar shows `DEU`.
   - **X11**: run `setxkbmap de` in a terminal of the same X session; `setxkbmap -query` shows `layout: de`.
   - **WL**: on GNOME or KDE, add German in Settings → Keyboard and switch to it. On WSLg, make German the active
     Windows keyboard (`Win+Space`), then run `wsl --shutdown` and start the app again, so that the WSLg session
     comes up with it.
3. In the shell tab, run `cat -v` and leave it running for parts B and C: each typed character is echoed as is and
   control bytes show as `^X`. `Ctrl+C` ends it.

## A. App chords on German

Each chord acts once, and nothing appears in `cat -v`.

| # | Press | Expected | Win | X11 | WL |
|---|---|---|---|---|---|
| A1 | `Ctrl+Shift+1` | a new Shell tab opens (no palette) | | | |
| A2 | `Ctrl+Shift+2` … `Ctrl+Shift+5` | Claude, Codex, omp, Pi tabs open for the programs on PATH, nothing for the others | | | |
| A3 | `Ctrl++` (the `+` key next to `Ü`) | terminal text grows one zoom step | | | |
| A4 | `Ctrl+` keypad `+`, then `Ctrl+Shift+0` (`=`) | grows one more step each | | | |
| A5 | `Ctrl+-` (the `-` key next to `.`), then `Ctrl+` keypad `-`, then `Ctrl+0` | shrinks one step each, then back to 100 % | | | |
| A6 | `Ctrl+Shift++` (the `+` key), then `Ctrl+Shift+Ü` | next worktree, then back to the previous one | | | |
| A7 | `Ctrl+Shift+P`, `Escape`; `Ctrl+Shift+W` on an idle tab | palette opens and closes; the tab closes | | | |
| A8 | Put `sidebar.toggle = "Ctrl+Shift+Z"` under `[keys]` in config.toml (palette → Open config; save, then palette → Reload config). Press `Ctrl+Shift+Z` (the key labelled Z, at the US `Y`) twice, then `Ctrl+Shift+Y` | the panel hides, then shows; `Ctrl+Shift+Y` leaves it alone. Remove the line afterwards | | | |
| A9 | Switch to US (`Win+Space` / `setxkbmap us`) without restarting, then press `Ctrl+Shift+1` and `Ctrl+Shift+]` | a Shell tab opens; next worktree. The app follows the layout switch | | | |

Optional, on French (AZERTY: `setxkbmap fr`, or the French keyboard on Windows): `Ctrl+Shift+&` (the `1` key) opens a
Shell tab, and `Ctrl+Shift+à` (the `0` key, Shift types `0`) resets the zoom. On AZERTY the digits are the shifted
characters, so quick launch is `Ctrl+Shift` plus the digit-row key, as everywhere.

## B. AltGr characters reach the program as text

Type each one into `cat -v`. Expected: exactly the character appears, no `^[` (Escape) or `^X` prefix, and no app
action (no palette, no zoom change, no new tab).

| # | Press | Expected | Win | X11 | WL |
|---|---|---|---|---|---|
| B1 | `AltGr+Q` | `@` | | | |
| B2 | `AltGr+E` | `€` | | | |
| B3 | `AltGr+7`, `AltGr+8`, `AltGr+9`, `AltGr+0` | `{[]}` | | | |
| B4 | `AltGr+ß` | `\` | | | |
| B5 | `AltGr++` | `~`; the zoom does not change | | | |
| B6 | `AltGr+<` (the key left of `Y`) | `\|` | | | |
| B7 | `AltGr+M`, `AltGr+2`, `AltGr+3` | `µ²³` | | | |
| B8 | On Windows: left `Ctrl+Alt+Q` | `@` (Windows treats `Ctrl+Alt` as AltGr) | | n/a | n/a |

## C. Dead keys compose

Type each sequence into `cat -v`. `^` is the key left of `1`, and `´` is the key right of `ß`, with `` ` `` on
`Shift+´`.

| # | Press | Expected | Win | X11 | WL |
|---|---|---|---|---|---|
| C1 | `^`, then `a` | `â` | | | |
| C2 | `^`, then `e`, then `x` | `êx`: the key after the composed one types plainly (no `^x`) | | | |
| C3 | `´`, then `e` | `é` | | | |
| C4 | `Shift+´` (`` ` ``), then `a` | `à` | | | |
| C5 | `^`, then `Shift+A` | `Â` | | | |
| C6 | `^`, then Space | `^` | | | |
| C7 | `´`, then `b` | `´b` | | | |

## D. Text fields

Repeat B1, B3 and C1 in the palette query (`Ctrl+Shift+P`) and in the project filter (`Ctrl+Shift+S`). Expected:
the characters appear in the field and the palette stays open.

| # | Field | Win | X11 | WL |
|---|---|---|---|---|
| D1 | palette query | | | |
| D2 | panel filter | | | |

## E. US-International (dead keys only)

Switch to "United States-International" (Windows) or `setxkbmap us -variant intl` (X11), then type into `cat -v`:
`'` then `e` gives `é`; `"` then `a` gives `ä`; `` ` `` then `a` gives `à`; `~` then `n` gives `ñ`; `'` then Space
gives `'`. On US-International, `Ctrl+Shift+1` still opens a Shell tab.

| # | Win | X11 | WL |
|---|---|---|---|
| E1 | | | |
