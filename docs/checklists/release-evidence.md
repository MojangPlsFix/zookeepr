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

## Website claims, alpha 7 (2026-12-27)

What backs `site/index.html`, for the release check of the page. Not evidence for a criterion. The page has no measured figure and no
list of requirements on purpose (DECISIONS "The website"); those stand in the README, and the installers say what a system lacks.

| On the page | Backed by |
|---|---|
| Attention, notification, tray | README "Quit semantics", "Agents"; CHANGELOG alpha 5 |
| Changes since the last commit or against main, comments sent as one message | README "Features"; `changes/files-and-changes.md`, `changes/notes-on-changes.md` |
| What survives closing, an update and a reboot; a closed tab | README "Updates", "Auto-resume"; `changes/closed-tabs.md` |
| Linux servers, and Windows PCs from Windows; pasted screenshots there | README "Servers over SSH"; `changes/windows-servers.md` |
| What agents may do | `zookeepr skill` (`GUIDE.md`), `docs/security.md` "Trust boundary" |
| The limits of Claude, Codex and Copilot | README "Using Claude, Codex or Copilot usage" |
| No account, no telemetry | `docs/security.md` |
| The window to try out | drawn in `site/demo-*.js` after the scenes `c3-main`, `f3-confirm`, `s-files`, `s-file`, `s-changes`, `s-comments*` and `s-site*`; Attention over all systems, the notification, the question before a working agent's tab closes, the choice "Send comments to" and the answer of `worktree create` are the program's |
| "Install zookeepr from … and read its skill." | README "For an agent that installs it" |
| The picture without JavaScript | `just site-assets shots` (scene `s-site`) |

"In good company", read on 2026-12-27:

| Claim | Source |
|---|---|
| Orca: an IDE; it has an editor, chat and browser | <https://orca.dev/>, <https://orca.dev/docs> |
| Learned from Orca: projects and worktrees; comments on the changes | DECISIONS D1; "Files and changes in a sidebar", <https://orca.dev/docs/review/annotate-ai-diff> |
| Herdr: agents in split panes; every part can be changed | <https://github.com/herdrdev/herdr-app>; <https://herdr.dev/>, "Your agent can change any part of it" |
| Learned from Herdr: which agent needs you; terminals that keep running | PLAN "What we take" (its sidebar and the order blocked, done, working, idle) and "PTY holder now"; `core/holder_proto.rs`, `ipc/holder/serve.rs` |
| Some of our terminal code is Herdr's | `THIRD-PARTY-NOTICES`, the files with "Derived from herdr-…" |
| Rex: apps for Mac, Windows (beta), iPhone and iPad | <https://www.superlogical.com/rex>, <https://www.superlogical.com/rex/download> |
| Learned from Rex: keys, waiting, options on resume | `research/ideas-rex.md` §1, points 1 to 3; DECISIONS "What we take from Rex, Pi roam and Herdr", 1, 2 and 4 |
| Our terminal engine is Ghostty's | libghostty-vt, `THIRD-PARTY-NOTICES` |
| zookeepr: one layout; files and changes to read and comment on; no editor, chat or browser | DECISIONS D2, README "Features" |

## Alpha 7: a Windows PC as a server

What the hosted runners cannot show (`docs/spikes/g-win-server.md` §9): they are servers without a desktop, a real network or the question for
administrator rights. Two PCs with Windows 11, both with the release candidate; `A` is the one you sit at, `B` the server.

| Step | Expected | Date | Build | Machine | Result |
|---|---|---|---|---|---|
| On `A`: Add server, `Copy the setup for a Windows PC`; on `B`: paste it into PowerShell as administrator | It installs, says what is open now (passwords, your key, private networks) and names `user@pc` | | | | human-pending |
| On `B`, another day: `Set up this PC as a server` | Windows asks first; "No" changes nothing; "Yes" opens a window that says the same and closes with Enter | | | | human-pending |
| Add `B` with a local, then with a Microsoft account; once as an administrator | It connects; the administrator is told once that a normal account is safer | | | | human-pending |
| zookeepr open at `B` with a terminal; connect from `A` | The same terminals on both, and typing shows on both | | | | human-pending |
| Nobody signed in at `B` after a restart; connect from `A`, start an agent, then sign in at `B` and open zookeepr | The agent is there; the banner says it was started over the network; `Restart it here` asks, then git's login works | | | | human-pending |
| An agent in a terminal of `B`, as an administrator: `net session` | "Access is denied" | | | | human-pending |
| `B` sleeps and wakes, changes from Wi-Fi to cable | `A` connects again by itself; the terminals ran on while `B` was awake | | | | human-pending |
| Paste a picture and drop a file from `A`; add a project; the files sidebar | They arrive on `B`, and nothing opens on `A` by itself | | | | human-pending |
| Smart App Control or another virus scan on `B` | It connects, or says why not | | | | human-pending |
| Remove the server with "Also stop everything and remove zookeepr there", with and without zookeepr installed on `B` | Without: `%LOCALAPPDATA%\zookeepr` is gone. With: it stays, and the app says so | | | | human-pending |

**Tried by an agent on 2026-12-27** (build 39c77491; one virtual Windows 11 Enterprise 25H2 with Secure Boot, TPM and the question for rights as
Windows sets it; the real app, driven by mouse and keyboard; a second client over the home network). It replaces no row above.

- **Setup:** the pasted text installed the server in 7 minutes and said what it opened. Pasted twice, it left one key. "No" to Windows changed nothing.
- **Accounts:** a normal one with its password, an administrator with a key and with the hint. The agent of the administrator had the medium level and
  got "Access is denied", while the login itself was elevated.
- **One core, both sides:** joined in both directions. In a core from outside `cmdkey` cannot save a login; after `Restart it here` it can. The
  button asked only while a program ran.
- **Interruptions:** 45 s without network and 60 s with the whole machine paused: the same core and terminal, back 4 to 12 s after the PC answered.
  A restart with nobody signed in: back after 34 s, the tab came again.
- **Two versions:** the older client started the newer core that lay there; the older app at the desktop joined it and says to update.
- **Work:** completion, project, worktree, files, changes, a pasted picture and a pasted file with an awkward name, the keys of a German keyboard.
- **Default shell** `cmd`, Windows PowerShell and Git's bash. **Defender** with that day's signatures found nothing.
- **Removal:** nothing of zookeepr was left in the profile; where it was installed it stayed, and the window said why.
- **Smart App Control switched on blocks zookeepr**, as our programs are not signed. Over SSH the window says so. With the README's command on a
  Windows that never had zookeepr: the script itself runs; then Windows refuses `zookeepr-app.exe`, or lets it pass and refuses its `ghostty-vt.dll`
  (box "Bad Image", 0xc0e90002), or `zookeepr.exe`; event 3077 names each. The same for the released alpha 6 and for a build of that day.
  The installer of alpha 6 ends with "installed" and, in the case of the DLL, "started"; the new one tries both programs first, names the reason and
  leaves nothing behind.
- **How to test that:** "On" in the registry is not enough. The state may say On while Windows still lets every program pass, also for a minute after a
  restart. A run counts only when a small program compiled on the spot is blocked right before it. What made it so: current signatures,
  `MpCmdRun -RemoveDefinitions -DynamicSignatures`, `VerifiedAndReputablePolicyState` 1, restart. `CI\TestFlags` 0x300 logs what passes (3090).

Not seen: a Microsoft account, real sleep (that machine has none), Wi-Fi, dragging a file with the mouse, a real agent with a login.
