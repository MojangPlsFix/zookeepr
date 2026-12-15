# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- The `zookeepr` CLI has `<noun> <verb>` commands with JSON output and exit codes 0/1/2/3; `project add --folder`,
  `project list` and `project remove` work for plain folders.
- `project add <path>` adds git repositories: a path inside the repository or inside one of its linked worktrees
  adds the main checkout, adding it again returns the same project, and a directory outside any repository is
  refused with `not_a_repo` (use `--folder`). `worktree list` shows each worktree's branch, lock, prunable state and
  status (dirty counts, ahead/behind against its upstream), always as git lists them; `--refresh` reads them again.
  `project remove` closes the project's terminals and never touches the disk.
- `worktree create <name>` makes a worktree next to the repository, in `<repo>.worktrees/<name>`, on a new branch
  from a freshly fetched `origin/<default>` (offline it uses what it has), `--from <ref>`, an existing local branch
  or an `origin/<branch>` checked out as a tracking branch (`--existing`). A branch already checked out anywhere,
  even outside `<repo>.worktrees`, opens that worktree instead. Nothing is written to git config.
- `worktree remove <worktree>` refuses the main checkout, a locked worktree, the worktree it runs in, and one with
  uncommitted changes unless `--force`; it closes the worktree's terminals first, keeps the branch (warning about
  commits on no remote) unless `--delete-branch`, which never deletes an unmerged or the default branch, and
  reports a directory it could not delete instead of retrying.
- The app's New worktree (`Ctrl+Shift+N`) shows `Creating <branch>…` while git works, then makes the new worktree
  current with one focused shell tab in it. `Remove worktree…` and `Remove project…` (palette, tree `Delete`) ask
  first; a worktree can be removed keeping its branch or deleting it if merged, uncommitted changes are discarded
  only after a second confirmation, and refusals, unpushed commits, a kept branch or a folder left behind show in a
  bar above the terminal. `Open in Explorer` (`Open folder` on Linux) opens a worktree's folder; WSL paths open
  through their Windows path.
- Git status refreshes when a command finishes in a terminal (OSC 133), when a shell changes directory (OSC 7),
  when the window gains focus, and every 60 s for the selected project while the window is focused. While the
  window is unfocused or closed, no git runs.
- The panel's `Filter projects` field (`Ctrl+Shift+F`) filters the PROJECTS tree by project, group and worktree
  name, alias or branch: matches show with their parents, matched characters brighten, `Escape` clears.
- `Edit project…`, `Edit group…`, `Rename worktree…` and `New group…` open a small Edit modal: the name, then for
  projects and groups an icon (48 curated glyphs, any Symbols Nerd Font glyph by name or codepoint, or a PNG/SVG
  file) and a colour (eight swatches, none, or a custom colour from a picker or hex). Enter saves, `Escape` cancels.
- The palette lists exactly the actions the app can run now, then the current environment's worktrees (Enter
  makes one current). "Add project…" completes folder paths as you type; "Go to project…" lists every
  environment's projects; `Ctrl+Shift+N` opens "New worktree ›" with Create rows and the project's branches,
  `from…` picks the base. `Ctrl+Shift+T` opens a chooser of the programs on PATH when there is more than a shell.
- The app's "Add project…" adds a repository as a git project and any other directory as a plain folder; a
  `\\wsl.localhost\<distro>\…` or `\\wsl$\<distro>\…` path is added in that distro's environment.
- Closing the `zookeepr-app` window keeps the app running in the system tray (Windows notification area, Linux
  StatusNotifierItem) with its terminals connected. The tray menu has Open zookeepr, Quit (terminals keep running)
  and Quit and stop all terminals. Without a tray host, closing the window quits and the terminals keep running.
- `zookeepr-app` starts at login in the tray (`app.start_at_login`, on by default): a `HKCU\…\Run` entry on
  Windows, `~/.config/autostart/zookeepr.desktop` on Linux. Turning the setting off removes the entry; an autostart
  file you wrote yourself is never changed. `zookeepr-app --background` starts without a window.
- `config.toml` now applies to the app and its cores: `[keys]` rebindings, shell and scrollback settings, and
  hidden environments. Changes are picked up on window focus or with "Reload config"; "Open config" opens the file.
- `zookeepr-app` writes `app.log` in its state directory (5 MiB, one rotation, filtered by `ZOOKEEPR_LOG`),
  including each `core connect` bridge's errors; the CLI logs to stderr only.
- Tabs can be renamed and moved from the palette. A program that exits with a non-zero code keeps its tab with
  "Exited with code N" and Restart / Close tab.
- On Windows, the rail lists your WSL distros (except `docker-desktop*` and `[environments] hidden`); a stopped
  distro asks before starting.
- On Windows, `zookeepr-app` connects to running WSL distros: it deploys its bundled Linux core into
  `~/.local/share/zookeepr/core/<ver>-<hash>/` (under `~/.zookeepr-home/<hash>/` with `ZOOKEEPR_HOME`), checks its
  length and SHA-256 on every start, redeploys a missing or corrupt copy, and keeps `bin/zookeepr` linked to it. A
  failed deploy is logged in `app.log` as `deploy[<distro>]`.
- A WSL core keeps its distro running by itself, however it was started: it launches one hidden Windows-side
  `wsl.exe … core keepalive` and relaunches it if it goes away. Terminals in WSL are reported `durable` only while
  that keeper is connected; with WSL interop off, results and `core status` say `degraded` with the reason.
- A tab stays in its project after `cd` to another directory.
- Cargo workspace skeleton: `ghostty-vt-sys`, `zookeepr-vt`, `zookeepr-proto`, `zookeepr`, `zookeepr-app` and the
  test-only `zookeepr-testkit`.
- `zookeepr core serve` runs the per-environment core daemon (Linux): single instance per home, owner-only socket,
  exits after 60 s with no terminals and no clients.
- `zookeepr core status`, `zookeepr core stop` and `zookeepr core restart [--if-idle]`.
- Crash-loop protection: three unclean starts within five minutes start the daemon in safe mode without resuming
  terminals.
- Clients start the core daemon on demand (a versioned copy, detached; a systemd user service where available).
  Inside a zookeepr terminal they never start one: a missing or unreachable daemon exits 3 with `sandbox_denied`.
- `zookeepr-app` opens its window with a black first frame and the Rail layout: environment rail, collapsible panel
  (`Ctrl+Shift+B`), tab strip and terminal. Window position, size, maximized state and panel visibility are
  restored from `ui.json`.
- Zoom like a normal app: `Ctrl+=` (or `Ctrl++`), `Ctrl+-` and `Ctrl+0` zoom the terminal font in, out and back
  to 100 %, and so does `Ctrl+wheel` over the terminal. The command palette lists every level as `Zoom: N %` for
  the terminal and `UI zoom: N %` for the rail, panel and tab strip text (50–300 %). Both levels are kept in
  `ui.json`; the three chords can be rebound or turned off (`"none"`) under `[keys]`.
