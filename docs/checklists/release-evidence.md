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
