# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- The `zookeepr` CLI has `<noun> <verb>` commands with JSON output and exit codes 0/1/2/3; `project add --folder`,
  `project list` and `project remove` work for plain folders.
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
