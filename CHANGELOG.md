# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- The `zookeepr` CLI has `<noun> <verb>` commands with JSON output and exit codes 0/1/2/3; `project add --folder`,
  `project list` and `project remove` work for plain folders.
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
