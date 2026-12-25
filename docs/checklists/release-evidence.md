# Release and manual evidence

The single file for manual and release evidence (ROADMAP M5.X4). Every `human-pending` criterion gets a row here
before its release gate: **date**, **build** (`git rev-parse --short HEAD` of the release candidate), **machine** and
**result** (`pass`, or `fail: <what happened>`). An agent never fills a result in. Spike verdicts stay in
`docs/spikes/*.md`; the other sections of this file arrive with M5.X4 and the checklists that name it.

## M5.X3 Windows/WSL worktree matrix

AC-WTREE-30, AC-GIT-19 (secondary manual step), AC-GIT-21. The automated half is `crates/zookeepr/tests/worktree_matrix.rs`
(results in `docs/windows-matrix.md`): create, refreshes and removal beside a busy `zk-test-serve`, on Windows `C:`,
in a path with spaces and `Ä 東京`, and in the Linux daemon on ext4 and `/mnt/c`. These rows cover what it cannot:
the Windows app, a WSL environment driven from it, a real dev server and the desktop.

Setup: a release build installed with `install.ps1`, one WSL distro with git and Node (`npx http-server` runs in
the worktree's terminal), a Windows repo and a distro repo.

Each row: add the repo, create a worktree (`New worktree…`), start `npx http-server` in its terminal, trigger 20
refreshes (focus the window, edit a file, `zookeepr worktree list --refresh`), then remove the worktree from the
palette. Expected: no console window flashes at any point (Windows rows), the removal reports the dev server's
terminal closed and ends with `removed:true` or a "left behind" notice, never a hang.

| Row | Repo location | Extra check | Date | Build | Machine | Result |
|---|---|---|---|---|---|---|
| Windows `C:` | `C:\src\app`, environment `native` | watch the desktop for console windows over the whole row (AC-GIT-19) | | | | human-pending |
| Windows spaces and Unicode | `C:\src\Zoo Ä 東京\app` | the project, worktree and tab names show the exact characters | | | | human-pending |
| WSL ext4 | `~/src/app`, environment `wsl:<distro>` | `ps` in the distro shows `/usr/bin/git`, no `git.exe` runs | | | | human-pending |
| WSL spaces and Unicode | `~/src/Zoo Ä 東京/app`, `wsl:<distro>` | as above | | | | human-pending |
| WSL `/mnt/c` repo | `/mnt/c/src/app`, `wsl:<distro>` | adding it shows `app is on a Windows drive, which is slow in WSL. Prefer the Windows environment.` above the terminal; `ps` shows `/usr/bin/git`, no `git.exe` (AC-GIT-21) | | | | human-pending |

Real-distro scratch runs of the same rows need `ci/wsl/setup.ps1` (M3.B2, on `agent/s9` at the time of writing, not
on `wave15`): once it lands, `just win-wsl-setup` provides the distro and these rows can run in it.

## Website claims, 0.1.0-alpha.6 (2026-12-25)

What backs `site/index.html`, for the release check of the page. Not evidence for a criterion.

| On the page | Backed by |
|---|---|
| Servers, WSL, what keeps running, limits of servers | README "Environments", `docs/security.md` "Servers over SSH" |
| Updates of zookeepr and of agents, resuming, asking before a hook | README "Updates", "Auto-resume"; CHANGELOG alpha 4 and 5 |
| Attention, notifications, tray | README "Quit semantics", "Agents"; CHANGELOG alpha 5 |
| What agents may do and not | `zookeepr skill` (`GUIDE.md`), `docs/security.md` "Trust boundary" |
| Names and icons, own programs, settings, shortcuts, find, links | README "Environments", "Keyboard"; CHANGELOG alpha 4 to 6 |
| Usage, files up to 1 GiB | README "Using Claude, Codex or Copilot usage", "Linux servers over SSH"; `usage/copilot.rs` |
| The four numbers and the app's size | [`docs/perf/2026-12-25-linux.md`](../perf/2026-12-25-linux.md), conditions in [`docs/perf.md`](../perf.md) |
| Pictures and film | `just site-assets` (scenes `s-site*`, `s-resuming`, `s-all-statuses`, `f3-palette`; the film is the real app with stand-in agents) |

The comparison, read on 2026-12-25:

| Claim | Source |
|---|---|
| Orca: IDE with chat view, editor, diff review, browser | <https://orca.dev/docs> |
| Orca: macOS, Windows, Linux; phone app | <https://orca.dev/download> |
| Orca: SSH and WSL hosts | <https://orca.dev/docs/ssh>, <https://orca.dev/docs/wsl-hosts> |
| Herdr: terminal program with panes, SSH machines, plugins | <https://herdr.dev/tui/docs/concepts/>, <https://herdr.dev/tui/docs/connecting-machines/>, <https://herdr.dev/tui/docs/plugins/> |
| Herdr: desktop app with panes, SSH machines, mods | <https://github.com/herdrdev/herdr-app> |
| Herdr: ideas and code in zookeepr | `THIRD-PARTY-NOTICES`, DECISIONS D1, D19 |
| tmux: runs in a terminal, panes, detach, SSH drops | <https://github.com/tmux/tmux/wiki/Getting-Started> |
