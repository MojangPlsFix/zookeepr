# Windows and WSL worktree matrix (M5.X3)

What AC-WTREE-30, AC-GIT-19, AC-GIT-21 and AC-PROJ-08 ask of a release candidate, and where each cell is checked.
Evidence a person has to give is `human-pending` in `docs/checklists/release-evidence.md` (section M5.X3).

## What is automated

`crates/zookeepr/tests/worktree_matrix.rs` (INT-12, INT-16; `just test-int worktree_matrix`, from WSL
`just win-test-int worktree_matrix`). Each row runs against a real daemon and real git behind `git-shim`:

1. `worktree create` beside the repo, with a populated checkout;
2. a busy dev server in the worktree: `zk-test-serve` in a terminal whose cwd is the worktree. It listens on
   `127.0.0.1`, answers `200`, and holds its working directory as `npx http-server` does;
3. 10 `worktree list --refresh` (50 at `nightly` scale) that see a staged file in the worktree;
4. `worktree remove`: `terminals_closed` is exactly the dev server's terminal, the server stops answering, git forgets
   the worktree, and the result is `removed:true` with or without `leftover_path`, never a hang;
5. on Windows, every `git.exe` the daemon ran had `console_window_null` and `-c core.longpaths=true`.

| Row (test) | Windows (native) | Linux on ext4 | WSL2 `/mnt/c` (9P) |
|---|---|---|---|
| `repo_at_the_default_location`: `C:\dev\zk-s5\target\zk\…` on the PC, ext4 `target/zk/…` on Linux | pass | pass | n/a |
| `repo_in_a_path_with_spaces_and_unicode`: `src/Zoo Ä 東京/app`, dev-server port file in `Ports Ä 東京` | pass | pass | n/a |
| `repo_on_wsl_drvfs`: `/mnt/c/Users/Public/zk-matrix <pid>/src/Zoo Ä 東京/app` (`ZOOKEEPR_TEST_MATRIX_DRVFS` moves it) | n/a | skipped when `/mnt/c` is not 9p | pass |

Run on 2026-12-18 at the tip of `agent/s5` (on `wave15` b67039c). Windows: the user's PC, Windows 11 10.0.26300, git
2.56.0.windows.4, one `C:` volume, repo clone `C:\dev\zk-s5`. Linux: the PC's WSL2 distro (kernel 6.18.58.1, git
2.56.1), repo under the distro's ext4, so the "WSL ext4" and "WSL `/mnt/c`" cells here are the **Linux daemon in
WSL2**, the same code that runs in a distro. Every row ended `removed:true` with no `leftover_path`: the dev server's
terminal is closed before git removes the directory, so nothing holds it.

Observations:

- On `/mnt/c` (9P) a whole row took 9–61 s over several runs depending on the PC's load (5 refreshes), against 1.1–1.5 s
  on ext4 (10 refreshes) and 4–5 s on Windows. Once a refresh there exceeded the 1.5 s of AC-GIT-12, which drops
  untracked files from the status (`untracked:null`), so the test counts a staged file instead.
- The row uses the distro's own `git` (the shim runs the first `git` on `PATH`; no `git.exe` is involved in a Linux
  daemon). `ps` evidence for AC-GIT-21 stays manual.
- Paths with spaces and `Ä 東京` pass through the CLI, the daemon, ConPTY's argv (the port file) and git on both
  platforms; the root the daemon stores is byte-identical to the one typed.

## Not automatable here

Real distros need a scratch distro (`ci/wsl/setup.ps1`, M3.B2), which is not on `wave15` yet; the rows that need the
Windows app, a WSL environment driven from it, or a person watching the desktop are listed in
`docs/checklists/release-evidence.md` section M5.X3:

- the same matrix through the Windows app with a WSL environment (repo on the distro's ext4 and on `/mnt/c`);
- 20 refreshes, a create and a remove on a `C:` repo while watching for console windows (AC-GIT-19);
- a real `npx http-server` instead of `zk-test-serve`;
- the `/mnt/c` notice in the app and `ps` in the distro showing `/usr/bin/git` (AC-GIT-21).

## Change made for this task

The warning for `/mnt/*` repos that the matrix row and AC-GIT-21 name did not exist. `project.add` of a git project
under `/mnt/<drive>` in a WSL environment now shows the notice `copy.notice_drvfs` (DECISIONS, agent decisions
2026-12-18).
