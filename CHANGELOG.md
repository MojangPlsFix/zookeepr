# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.0-alpha.8] - 2026-12-31

### In short

- Click Update now, then Restart core. Your terminals and agents keep running.
- zookeepr no longer starts when you log in, unless you turn on "Start at login" in the settings.
- zookeepr now shows its own notifications, with sounds. In Settings, choose which come, or leave them to the system.
- Markdown, PDFs, pictures and diagrams open in the app, and Ctrl+click on a file name in a terminal opens it.
- Right-click a tab or project for its menu. Pin the tabs you want to keep in front.

### New

- zookeepr shows notifications itself, where you work, with its own look and sounds. In Settings leave them to the system or turn them off.
- Choose which notifications come: an agent waits for you, is done or failed, or a long command you started ended in a tab you are not looking at.
- Sixteen sounds for them, or a WAV file of your own. Settings can also leave you the sound alone.
- A notification goes away once you looked at the agent or it goes on, and the taskbar button shows how many agents wait for you.
- The file viewer opens Markdown and SVG rendered (`v` switches to the code), PDFs page by page, CSV as a table, GIFs that move, and Mermaid diagrams.
- Changed pictures show old beside new, and logs keep their colours.
- Ctrl+click on a file name in a terminal opens the file at its line; a right click on a link opens or copies it.
- Ctrl+F finds text in a file, a rendered text and the changes. Find a file lists the last ones first, and `main.rs:42` opens at that line.
- Changed files stand as a tree under their folders, or as a list: the `⋯` over them switches. A folder is staged with all below it.
- Changes fold, each worktree shows how many lines changed in it, and you are told when the branch you compare with is old.
- GitHub Copilot CLI is an agent like the others, with its status, updates, and its session after a restart.
- `Restart agent` in an agent's tab menu starts it again in the same conversation.
- Where the panel has room, Agents shows the last words of an agent under its name; a folded project shows when one inside is done, and Ctrl+Shift+J goes to the next that needs you.
- Pin a tab: it stays first and under Pinned at the top of the panel.
- Right-click a tab to close the others, copy its path or move it to another worktree. Its program goes on.
- A tab shows whether its command runs, worked or failed, and when something was written there since you looked.
- Rest the mouse on a tab to see its last lines. When not all tabs fit, a number at the edge says how many are out of sight.
- Arrows before the tabs, and the mouse's side buttons, go back and forward through what you were at.
- In a terminal: bold text is bold, scrolling is smooth, a button brings you back to the newest line, and the scrollbar can be dragged.
- A double click selects a whole path or address, three clicks a command's whole output. Ctrl+Shift+L clears the terminal and its history.
- "Copied" tells you a copy arrived; "Copy when selecting" in the settings copies what you select at once.
- Add project… takes a Git address too and clones it. Undo brings back a project, worktree or group you removed from the list, or that an agent took off it.
- Drag projects and worktrees into your order, give worktrees and tabs their own icon and colour, and drag a file into a terminal to type its path.
- Your own environment variables, for all or per project or worktree; "Paste .env" takes a whole file.
- Your own programs for the + menu have a page in the settings, with an icon and a colour for each. An agent can add one too (`zookeepr program`), and you are shown what it runs.
- The `zookeepr` command works in every terminal, not only inside zookeepr. In zookeepr's own terminals Tab completes it in bash, zsh, fish and PowerShell.
- A worktree's menu copies its path or branch, a project's name stays on top while you scroll, and branch counts are green and red.
- F11 fills the screen, and the palette starts with what you used last. A button marks everything as read.

### Changed

- zookeepr no longer starts when you log in, unless you turn on "Start at login" in the settings.
- A right click, `⋯` and `+` open a small menu at the pointer instead of the command palette.
- New tabs open beside the one in front. The projects and files panels open and close smoothly.
- One word and one look for one thing: an agent "waits for you", only that is yellow, and disabled buttons are clearly darker.
- zookeepr asks once before it sets itself up on a server, and goes into a WSL distro only when you add it with +.
- The setup that makes a Windows PC reachable from another is in Settings, under Environments.
- On Windows a tab is named after its program, pwsh and not C:\Program Files\PowerShell\7\pwsh.exe, also after a command ran in it.
- Closing the tab of your own program, such as btop or a dev server, asks first, as for any running program.
- A wrong value in the settings stays in its field with the reason, instead of going away without a word.
- The projects list scrolls to what comes to the front.
- Agents comment on your changes with `zookeepr changes comment` (`changes note` still works).
- A tab of an agent this version does not support says so instead of offering a resume that fails.

### Fixed

- An agent comes back with the options and limits it was started with, without what you allowed for one session, or its tab says what it cannot keep. Pi typed by hand too.
- A message from another agent no longer answers a starting agent's question, such as whether to trust a folder.
- What you do while something loads stays: a new tab no longer takes the front, menus and names you type stay open, and words go into the tab you see.
- Nothing that finishes by itself closes the settings or takes the keyboard from a field you are writing in.
- The shortcuts for agents work right after a start too, and what you type then goes to that agent.
- An agent that writes to another one which waits for your answer is no longer told how to answer it for you.
- After the core crashed, an agent no longer draws over itself.
- Choosing a tab of a server that is not connected connects it and then opens that tab.
- Actions in menus and the palette act on what you see, and closing, staging or saving a comment finishes, or says why not, wherever you are by then.
- Your unsaved comments and what you type in the Edit window are no longer lost. No comment is saved twice.
- Staging works again after a lost connection, and `+` puts a line in the right place when the file's last newline changed too.
- A project you add comes to the front, and a dragged tab drops where the pointer is. A tab keeps its name under the pointer.
- The tab of a file or of the changes is a tab like the others, and the front tab keeps its close button in a narrow window.
- Without a connection only old content is dim. A stopped WSL starts with one button and is connected again when you return.
- The mouse works in btop and similar programs, also when added as a program. After a restart or a lost connection a terminal keeps the shape of its cursor.
- A key that is held down does one thing, and a double click no longer presses what comes up under the pointer.
- After a very fast flood of output you can scroll back again, and selecting while a command prints no longer jumps.
- Very long commands in fish count as running.
- On Windows, the clipboard history, emoji panel and voice typing open at the text cursor, and a copy that failed is tried again or reported.
- On Windows, opening a project no longer asks another computer because of a link in it or a folder a printed file names.
- Copilot's usage shows for each account wherever its CLI is signed in, without gh.
- Icons given by name, and your own pictures on WSL and servers, show.
- A tab that came back as a shell no longer counts as a command you would lose by quitting.
- The usage window no longer reopens after the tray, no false crash is listed after a new build, and unchanged lines open without touching other files.
- With the files sidebar open, the terminal's scrollbar can be dragged where it is drawn.
- With many environments in a low window the settings button stays in reach, and a screen reader reads more names.
- A shortcut of yours that takes a default one's keys is no longer reported as a problem.
- Cancel on a server's sign-in no longer reads as if the server had refused it.
- On Linux Ctrl+C works in bash when zookeepr was started from a script, and programs in the background end with their tab.
- On Linux the tray icon also appears when the panel starts after zookeepr.
- On Linux, one huge message from another program can no longer fill the memory through the tray or notifications.

## [0.1.0-alpha.7] - 2026-12-28

### In short

- Click Update now, then Restart core. Your terminals and agents keep running.
- Files and changes: the new button at the top right shows the files of your folder and what changed. Stage from there, or open a file in your editor.
- Comment on changed lines and send all comments to your agent at once.
- Windows PCs as servers: click + on the left, as for Linux. The dialog prepares the other PC for you.
- A message from another agent waits while you have a half-typed line, instead of joining it.
- Closed a tab by mistake? Ctrl+Shift+R opens it again, and an agent comes back with its conversation.

### New

- A sidebar on the right with the files of the open folder and what changed in them: not committed yet, staged, or against another branch.
- Comment on changed lines for your agent and send them all at once. Agents can leave comments for you, and explain their changes when you ask.
- In the changes, a single block or line can be staged and unstaged, not only the whole file.
- Files open in your editor at the line you look at: VS Code, Cursor, Zed or Sublime Text if installed, or the program you name on the settings page.
- zookeepr on Windows connects to Windows PCs and Windows Server over SSH, as it does to Linux servers.
- The dialog Add server prepares a Windows PC for SSH: copy the setup for another PC, or run it on this one.
- A closed tab can be opened again (Ctrl+Shift+R, or "Reopen closed tab…" in the palette); an agent comes back with its conversation.
- A worktree shows its branch when it has another name than its folder.
- While a message waits for your line, the window says who sent it and in which tab, and lets it in with a click.
- An agent you typed by hand comes back with its model, effort, folders and permission settings, not only with its session.
- Programs can copy to your clipboard (OSC 52), from WSL and servers too. They never read it; Settings can switch it off.
- Agents can wait for a command to end in a cmd.exe terminal too (terminal wait).
- Agents can list and show files, read what changed, and stage files with `zookeepr files` and `zookeepr changes`.
- The installer says in one sentence what your system lacks for zookeepr, and what to do.
- A message to an agent now says whether the agent took it (taken, or the error not_taken).
- Agents can press keys in a terminal and wait for a command to end or a text to appear (terminal send-key, terminal wait).

### Changed

- `agent wait` needs no `--until`.
- A tab or page that an agent shows waits until you have stopped typing, and never closes what you have open.
- The worktree you look at gets its numbers first, and a slow repository no longer holds back the branches of the others.
- A message from an agent waits while you may have a half-typed line in that terminal; if it is empty, a click lets it in.
- Codex, Pi and omp show their own logos, and Windows its present one.
- The core takes much less memory with many tabs: the history of quiet ones is compressed (10 full tabs: 89 MB before, 30 MB after).
- The bar that offers to restart the core says so once you have chosen it, and offers nothing more.
- A server is connected again as soon as the computer wakes up or its network is back.
- The Linux core is a sixth smaller, and the Linux app no larger, although files and changes came in.

### Fixed

- The notice after removing a worktree writes the branch's name as it is.
- A program that prints without a pause keeps its scrollback when zookeepr restarts or updates.
- On Linux, another program could cut the tray icon and the notifications off with one odd D-Bus message.
- Removing a worktree together with its branch no longer also says the branch is kept.
- A link on the last row of the screen can be followed in the cases where it could not.
- Reading a repository's status no longer runs its `core.fsmonitor` program.
- Jumping from prompt to prompt works after a restart or update of zookeepr, also in a tab that had been hidden.
- Uninstalling with --purge on Linux also removes the core copies when XDG_DATA_HOME is set, and the socket folder.
- Quit also asks about what runs in containers started from a terminal, and no longer names long Windows programs started from WSL.
- "Restart core" no longer removes the newest history lines of the tab in view.
- On Windows, typing into a restored tab no longer overwrites the line that says which command ended.
- A project that was slow once shows its new files again after a pause, not only after a restart.
- Core stop no longer hangs when a job has a file open on a network drive whose server is gone.
- An agent installed through npm and typed by hand is still known as that agent after the core restarts.
- An omp you started by hand in a shell stays listed as an agent after the window got another size.
- A file sent to a server right after you cancelled another one could fail on a slow connection.
- Usage follows a limit reset: the provider’s answer now replaces an older, higher number, also with the reload button.
- The Windows installer says when Windows blocks zookeepr, such as with Smart App Control, and then installs nothing.

## [0.1.0-alpha.6] - 2026-12-27

### In short

- Linux servers over SSH: click + on the left and type user@server. Your terminals and agents there keep running when you disconnect.
- OpenCode 1 and 2 as an agent, like Claude Code.
- There is one Quit now: it stops this computer's terminals, and they come back at the next start. To keep them running, close the window.
- Any folder can be a project, also without git. Only worktrees need git.
- Pictures that omp, Pi and other programs show appear in the terminal, on Windows, in WSL and on servers.
- Agents can manage servers and change settings for you. Passwords and fingerprints always stay with you.

### New

- Linux servers over SSH: click + on the left, type user@server, and use it like a WSL distro. Remove it again just as easily.
- Pictures that omp, Pi and other programs send with the kitty graphics protocol appear in the terminal, and are still there after an update or a restart of the core.
- Agents can rename and move tabs, move projects and worktrees, and look for a new zookeepr with `zookeepr update check`.
- Give Windows, a WSL distro or a server its own name, icon and colour: right-click it in the left bar. Distros and servers can be hidden there.
- Agents can list, add, connect, move and remove your servers with `zookeepr env`. Passwords and fingerprints stay with you.
- Drag the environments on the left into the order you like, or move them with Alt+Up and Alt+Down.
- Your own programs in the new-tab menu and the palette: add them as [[programs]] with a name and a command in config.toml.
- Agents can start your own programs by name with `zookeepr terminal new --program`.
- When a server is away, zookeepr says why, keeps trying, and shows its projects meanwhile. Nothing you type is sent late.
- The settings page shows zookeepr's version, build and system below its list of pages; a click copies them for a bug report.
- When you connect to a server, zookeepr shows its password question and its fingerprint in the window.
- Use a server from two computers: a terminal moves to where you open it, and what you stop on one is not started by the other.
- zookeepr looks for a new version every hour, and at once with Check now on the settings page or Check for updates in the palette.
- Agents can read and change settings with `zookeepr config`, such as the font size or a shortcut. You see each change.
- OpenCode 1 and 2 as an agent, like Claude Code: new tab, status, image paste, updates, and back in its session after a restart.
- Pictures and files up to 1 GiB pasted or dropped into a terminal on a server are sent there, with progress and Cancel, and their path is typed.
- Right-click a project or a worktree to create a worktree there.

### Changed

- Git is no longer needed: any folder can be a project, also on a server without git. Only worktrees need git, and zookeepr says so in plain words.
- A folder project becomes a git project by itself once you run `git init` there or install git.
- Adding a folder inside a home folder that is itself a git repository adds that folder, not all of home.
- The margins around the terminal are smaller, so more text fits.
- The settings are easier to read: everything stands in clear columns, and the keyboard shortcuts are in groups.
- On Linux, terminals started from an SSH session keep running after you log out.
- A new version no longer raises a system notification; the rail, the settings page and the tray menu show it.
- One Quit: it stops this computer's terminals, and they come back at the next start, as after `zookeepr core stop`. It asks when something would be lost.

### Fixed

- git is found wherever your terminals find it, for example from Homebrew or Nix.
- A git submodule is added as a project at its own folder, not inside `.git`.
- Creating a worktree in a repository without a commit says that it needs one first.
- After a restart of the computer or a WSL distro, a tab could stay stopped because another program had its old process number.
- A big picture as the icon of a project or an environment is clear at its small size.
- A click on a tab still counts when the pointer moves a little before you release it.
- Terminals whose core crashed are found again when you come back through another kind of login.
- When you connect, add, edit or remove a server in the settings, you stay there, and its row shows the progress and what went wrong.
- After you click the gear or a usage icon and close it again, typing goes to the terminal.
- On Linux, other users of the computer can no longer read zookeepr's state files and logs.
- Shortcuts such as Ctrl+Shift+T work right after you add the first project with the mouse, without another click.
- A Windows terminal keeps its lines in place when the window grows, so the next command is no longer drawn over old output.
- Uninstalling with --purge or -Purge deletes only what is zookeepr's, also where its folders are links or lie elsewhere.
- With the window closed, zookeepr no longer starts a WSL distro again that you stopped, for example with `wsl --shutdown`.
- A restart or an update of zookeepr no longer ends your running programs when one terminal's screen is too large to carry over.
- On Windows, zookeepr could miss that a part of it in the background had ended, and terminals then stood still.
- A long line that a program had partly erased could lose a letter or shift after a restart or in a newly opened window.
- Shutting down the PC leaves no errors about lost terminals, and an agent that the shutdown ended comes back.
- A worktree you create or delete is no longer shown as "Creating…" or "Deleting…" for good when you close the window meanwhile.
- The tray menu is dark when Windows is.
- On Windows, ending zookeepr with its whole process tree in the Task Manager no longer ends your terminals.
- On Linux, in WSL and on servers, what you started with `nohup`, `setsid` or `tmux` keeps running when you close your last tab or restart the core. Quit asks before it ends it, and `zookeepr core stop` names what it ended.
- `zookeepr core stop` names every agent and program that it ended and that does not come back, also an agent you started by hand.
- After an update or a restart of the core, `zookeepr agent list`, `send` and `wait` still know an agent you started by hand in a shell.
- `<project>/<branch>` names a worktree right after the core started, not only once git was asked.

## [0.1.0-alpha.5] - 2026-12-24

### In short

- Hover over a link to see it, Ctrl+click to open it.
- Ctrl+Shift+F finds text in the terminal. The project filter is now Ctrl+Shift+S.
- The tray menu shows which agents need you, and takes you there.
- Agents can be updated before they resume, and while their sessions are open.
- "Quit and stop all terminals" says what ends, and your sessions come back at the next start.
- Windows programs started from a WSL terminal stay open when zookeepr quits.

### New

- Ctrl+Shift+F finds text in a terminal and its history; Enter, the arrow keys or two buttons step through the matches.
- Web addresses in a terminal are underlined under the pointer; Ctrl+click opens them in the browser.
- The tray menu shows which agents need you, the counts and your usage limits; a click opens the agent. The icon gets a dot while one waits.
- A setting for updating agents before their sessions resume: ask, always or never.
- After a restart zookeepr asks before it resumes agents that have a newer version: update them first, or resume them as they are.
- The Agents page updates agents with open sessions: they end once idle and come back in the same tabs, a never used one empty.

### Changed

- Windows terminals use Microsoft's newer console host (1.25): in PowerShell the prompt stays in place when the window changes size.
- Agents that report what they are doing no longer make zookeepr write to the disk several times a second.
- The project filter now opens with Ctrl+Shift+S, because Ctrl+Shift+F finds in the terminal.
- "Quit and stop all terminals" says what ends and offers to just quit. Its agents and tabs come back at the next start.

### Fixed

- After /clear or /resume an agent tab comes back with the conversation it showed last, not the one it was started with.
- A click on a button or row is no longer lost when something appears above it just then, such as a distro that connects.
- Dialogs, the Edit window and the usage details fit the narrowest window; buttons without room take a second line.
- An agent that a failed update removed is no longer offered for an update.
- Typing stays quick while several other terminals print a lot at once.
- Windows notifications get their icon back when its file was moved or deleted.
- "Quit and stop all terminals" in the tray menu brings an open window to the front, so its question is seen.
- When a core refuses "Restart core", its environment stays usable and offers the restart again.
- A tab whose program is not running no longer says that it could not show the terminal, for example after a restart.
- The question about setting up your agents also comes when the core on this computer is of another version.
- On Windows the tray icon and its menu are sharp at 125 %, 150 % and 200 % display scale.
- A finished agent you have not looked at yet stays in Attention when its session comes back after an update or a restart.
- A Windows program started in a WSL terminal, like VS Code or Explorer, stays open when zookeepr quits or updates.

## [0.1.0-alpha.4] - 2026-12-23

### In short

- To update from alpha 2: quit zookeepr in the tray, run the install command again, then click "Restart core". Your terminals keep running.
- From now on zookeepr tells you about new versions, and "Update now" installs them.
- New settings page behind the gear, keyboard shortcuts included.
- New Agents page: set up all your agents and update them in one place.
- One search on top finds open tabs, projects and worktrees everywhere.
- Errors now show in the app, and you can report them on GitHub. Nothing is sent by itself.

### New

- zookeepr looks once a day for newer versions of your installed agents; Settings, Agents turns it off.
- The Agents page and `zookeepr agent update` show which of your agents have a newer version and update them with their own updaters.
- `Set up all` sets up every agent in every running environment at once and says what it skipped and why.
- Agents page: skill and session hook are one setup per agent, with one status and one button to set it up or remove it.
- A mistake in config.toml shows in the window with its line; the other settings still apply.
- A development build says DEV in its window title, panel and tray and has a white taskbar icon, unlike the installed app.
- Errors are counted at the gear and listed, for agents with `zookeepr errors`, and can be reported on GitHub. Nothing is sent by itself.
- Ctrl+Shift+PageUp, PageDown, Home and End scroll the terminal, full-screen agents included; the palette jumps between prompts.
- Mark a finished agent as unread from the palette; it stays in Attention until you leave its tab and come back.
- One search on top of the panel finds open tabs, projects and worktrees in every environment (Ctrl+Shift+O).
- `agent spawn --quiet` starts a helper that notifies you only when it is blocked or fails.
- A settings page behind the gear: every setting with its default and a reset; config.toml keeps your comments and order.
- Change keyboard shortcuts in the settings by pressing them; a clash names the other action.
- Hovering a tab shows its whole title and its project and worktree.
- zookeepr tells you about a newer version and what is in it; "Update now" installs it, and your terminals keep running.
- Clicking a provider's usage icon shows only that provider, with a progress bar for each limit.
- A WSL distro you install or remove while zookeepr runs appears in or leaves the rail, without a restart.

### Changed

- zookeepr asks once before it adds anything to your agents, instead of adding session hooks on its own.
- A saved change to config.toml applies at once, also while zookeepr has the focus.
- With the panel hidden and no project yet, the window offers "Add project…" instead of staying black.
- The project filter now sits at the Projects header; click its icon or press Ctrl+Shift+F.
- A line in the rail separates the usage from the buttons below it.
- Release notes start with a short summary and use one line per change.

### Fixed

- The log level in config.toml now works for the app's log.
- Windows PowerShell works fully in zookeepr when zookeepr was started from PowerShell 7.
- The button that shows the panel again no longer goes missing when there is no project.
- While agents work, zookeepr no longer redraws or saves for changes you can't see, and typed characters show a frame sooner on Linux.
- Uninstalling also removes the session hook from your own Codex folder when the terminal names another one.
- Minimize, maximize and close no longer show a tooltip over the Windows snap layouts.
- On Windows, a change on the screen no longer sometimes shows one screen refresh late.
- On Windows, "Restart core" no longer fails now and then with "An invalid argument was supplied".
- zookeepr's core now starts also when a terminal keeper (PTY holder) dies at that very moment.
- On Windows, uninstalling no longer fails now and then because a program file is still in use for a moment.
- A WSL distro still in its first-run setup is no longer connected when zookeepr starts.

## [0.1.0-alpha.2] - 2026-12-22

### In short

- First public version, for Windows with WSL and for Linux.
- Run Claude Code, Codex, omp and Pi side by side, sorted by project and git worktree, and see which one needs you.
- Close the window or update zookeepr: your terminals keep running.
- After a reboot, your agents come back in the same conversation.
- See your Claude, Codex and Copilot limits.

### Details

First public alpha for Windows x64 (with WSL) and Linux x86_64. zookeepr groups Claude Code, Codex, omp
and Pi by project and git worktree, shows which agents need input, and keeps terminals running across core updates.
This is an alpha: keep your existing terminal available while trying it. The
[performance reports](https://github.com/MojangPlsFix/zookeepr/blob/main/docs/perf.md#010-alpha1) include reference
measurements from the development machine, not certification on the target hardware profiles.
`v0.1.0-alpha.1` was tagged but never published: its release job stopped before uploading anything.

### Added

- With `ZOOKEEPR_LOG=debug`, `core.log` records every `git` the core runs.
- Quitting an agent started from the UI keeps its tab open and returns to your login shell in the same folder.
  A Claude session with a known missing transcript no longer attempts a failing resume. Hand-typed Claude and
  Codex sessions clear their agent indicator when the shell prompt returns.
- A restored command tab shows its “not re-run” notice above the new shell prompt.

- One-line install: `irm https://github.com/MojangPlsFix/zookeepr/releases/latest/download/install.ps1 | iex` in
  PowerShell, or `curl -fsSL https://github.com/MojangPlsFix/zookeepr/releases/latest/download/install.sh | bash` on
  Linux, downloads the latest release, checks it against `SHA256SUMS` and installs it (`ZOOKEEPR_VERSION` picks
  another release). On Windows there is no SmartScreen prompt this way.
- Windows: zookeepr shows under Settings › Apps › Installed apps, with Uninstall. Uninstalling stops the app (it asks
  first), stops zookeepr's cores and the terminals they keep, removes the session hooks from Claude Code, Codex, omp
  and Pi, natively and in WSL, removes the shortcut, `PATH` entry and start-at-login entry, and then asks "Also delete
  settings and history?" (No keeps them). `install.ps1 -Uninstall` does the same.
- Claude Code, Codex, omp and Pi sessions you start by hand in a terminal tab come back in the same conversation
  after zookeepr's core restarts, updates or the machine reboots. zookeepr adds a small session hook to each
  harness's own config (Claude Code and Codex `SessionStart` hooks, an omp and Pi extension) the first time its core
  starts, and says so once; `/clear` and forks are followed. Set `harness_hooks = false` under `[resume]` to remove
  the hooks. Everything else in those files stays as it was: comments, symlinks, permissions and your own Codex
  hooks' trust. The agent now starts from the shell's own startup files, and quitting it leaves you in that shell.
- Programs that support the Program Resume Protocol (OSC 7577) come back after a reboot or a lost terminal with
  the command they reported, in the folder they reported, in any tab: omp 19.4.1 and later, Pi 1.7.0 and later,
  Codex 0.176.0 and later (Linux and WSL), and editors or tools that implement it. Each terminal gets a secret token
  of its own; reports that do not carry it are ignored, and the records are kept in a file only you can read. Where a
  program reports this way, its report is used instead of the session hook; the hooks stay for older versions and
  for Claude Code.
- Image paste works with every paste chord and in every agent (Claude Code, Codex, omp, Pi), also in WSL: the
  screenshot is saved next to the terminal (on the WSL side for a WSL tab, removed with the tab) and its path pasted,
  which the agent attaches. "Sending image…" shows when it takes a moment.
- Files dragged onto a terminal paste their paths, quoted for the shell and translated for WSL (`C:\x` becomes
  `/mnt/c/x`); copied files paste the same way. A file from another WSL distro is refused with a notice.
- A middle click pastes (the primary selection on Linux) when the program does not use the mouse.
- `Ctrl+C` copies the selection when there is one, like Windows Terminal; without a selection it interrupts as
  before.
- A multi-line paste into a program without bracketed paste asks before sending ("Paste N lines?").
- `zookeepr core stop --force`. Without `--force`, `core stop` typed in a zookeepr terminal of the core it would stop
  is refused, since it would end that terminal too; `core restart` keeps every terminal and is never refused.
  `install.sh --uninstall` (with or without `--purge`) asks for `--force` the same way; with `--force` it finishes on
  its own after the terminal closes (a log in `$TMPDIR` says how it went). Its `core stop` (also `install.ps1`'s, and the Windows
  uninstall's hook removal and `-Purge`) reaches the installed instance, not the one of the terminal it runs in.
- Windows: the Installed apps entry's Uninstall is always the `install.ps1` that installed, so installing an older
  release with a newer `install.ps1` keeps a working Uninstall.
- `docs/dogfooding.md`: using the released alpha as your daily terminal while developing zookeepr in it.

### Security

- Pasted text can no longer smuggle escape sequences: ESC shows as `␛`, other control characters are dropped, and a
  copied line with a trailing newline no longer runs by itself.

- Terminals keep running when the core restarts, is upgraded or crashes: a small PTY holder process now runs every
  terminal's program. A planned restart keeps the exact screen; after a crash the screen is rebuilt from the last
  1 MiB of output. Terminals are resumed only after a real loss (a reboot, a holder that died). The update banner
  now reads "Restart core (N terminals keep running)", or "Restart core (ends N terminals)" for a core from before
  this change, whose restart still ends its terminals.
- `Ctrl+V` pastes in the terminal, like Windows Terminal (beside `Ctrl+Shift+V` and `Shift+Insert`), in
  bracketed-paste markers when the program asked for them. Programs that need `Ctrl+V` get it back with
  `"edit.paste" = "Ctrl+Shift+V"` (or `"none"`) under `[keys]`. With only an image on the clipboard, `Ctrl+V` goes
  to the program, so Claude Code and Codex paste the image; copied files paste their paths.
- An environment whose agents finished while you looked elsewhere shows a small green dot on its rail icon until you
  have seen them, and its tooltip says how many ("1 agent done"). A blocked count takes the dot's place, and a
  disconnected or stopped environment shows neither.
- Adding a git project that lives on a Windows drive inside WSL (`/mnt/c/…`) shows a notice above the terminal: it
  works, but it is slow there, so prefer the Windows environment.
- The terminal zoom level is shown. While it is not 100 %, a muted label (`120%`) at the right end of the tab strip
  shows it; hover for "Reset zoom  Ctrl+0", click (or `Enter`/`Space` when focused) to go back to 100 %. After every
  zoom change (chord, `Ctrl+wheel`, palette) a pill `Zoom 120%` shows at the top of the terminal area for 1.2 s. No
  timer runs while it is hidden, and reduced motion only drops its slide.
- Release builds are gated on the tagged commit's nightly results: the caught-mutant ratio must be at least 90 % and
  the full Linux, Windows and WSL end-to-end tiers must be green. WSL runs under WSL1 in CI; a stable release also
  needs the WSL2-only checks recorded from a local run for its commit, and a pre-release without them says so in its
  release notes, which end with the end-to-end test report.
- Keyboard access to the whole window: outside the terminal, `Tab` and `Shift+Tab` walk the rail, the panel's hide
  button, the filter, Attention, the tree, Agents, the tab strip, `+` and the caption buttons. Lists are one stop
  each, with arrows, `Home` and `End` inside; the tab strip moves focus with ←/→ and activates with `Enter`.
  Every focused control shows a 1 px ring. A click on a tab, `+` or a caption button leaves the keys in the
  terminal.
- Screen readers (Narrator, NVDA, Orca) get names and roles for rail buttons, tabs, tree rows, Attention and Agents
  rows, palette rows, text fields, icon and colour cells, buttons and dialogs (title and body), with chords as
  keyboard shortcuts. `docs/accessibility.md` lists what is exposed and GPUI's limits (no spoken notifications,
  the terminal text is not exposed).
- The panel's hide button has its tooltip `Hide panel  Ctrl+Shift+B`.
- Scrollable lists (the Projects tree, Agents, the palette and the Agent skills page) show a thin scrollbar while
  their content overflows: drag it, or click beside it to jump a page. It stays while the list overflows, so
  nothing animates while idle.
- The Windows daemon refuses to run elevated (token elevation) unless `ZOOKEEPR_ALLOW_ELEVATED=1`: it exits 1 and
  logs why. `SO_PEERCRED` refusal of another uid is now tested on Linux, and `core.log` records `peer_uid_mismatch`.
- Upgrading the app no longer restarts a busy core behind your back. When the core runs another build, the app asks it
  to restart only if nothing would be lost; the core decides atomically (no new work is admitted while it checks). An
  idle core restarts silently into the new build. Otherwise the "Core update pending" banner offers
  "Restart core (N terminals; agents resume)", and only that action restarts it. A core of another protocol is only
  ever sent status, stop and restart requests.
- `README.md` for users: install (Windows zip and Linux tarball, the SmartScreen warning, the libraries Linux needs
  including `libxkbcommon-x11` on Wayland-only systems), environments, keys and `[keys]` rebinding, quit behaviour,
  auto-resume and what a degraded-persistence banner means. `docs/security.md` states who can reach your terminals
  and what is saved to disk.
- `THIRD-PARTY-NOTICES` now names libghostty-vt's bundled Zig packages and vendored simdutf, the ConPTY notices, the
  fonts, GPUI and the files derived from Herdr, with their licence texts in `licenses/libghostty-vt-deps/`;
  `just licenses-check` verifies the Herdr list against the file headers.
- Icon assets under `assets/icons/` (`zookeepr.ico` 16–256, the Linux hicolor PNGs and SVG, the tray, toast and README images), generated from the logo SVGs by `just icons` (the app icon is the white mark on a black rounded tile) with every 16 px size taken from the hand-drawn pixel SVGs; `just icons-check` verifies them. `zookeepr-app.exe` embeds the icon, and the toast image is now the shipped 256 px asset.
- `install.ps1` (Windows) installs a release zip for the current user: it checks the zip against `SHA256SUMS`,
  expands it to `%LOCALAPPDATA%\Programs\zookeepr`, adds a Start-menu shortcut (the toast identity `zookeepr.app`)
  and starts the app. It refuses while `zookeepr-app.exe` runs, changes `PATH` only with `-AddToPath`, and
  `-Uninstall` removes the install, shortcut, login entry and `PATH` entry (`-Purge` also deletes the settings and
  state and stops the core first).
- `install.sh` (Linux) installs a release tarball after checking `SHA256SUMS`: `~/.local/share/zookeepr`, a
  `.desktop` entry and the hicolor icons; `--global` adds `~/.local/bin` links, `--uninstall [--purge]` removes them.
  Nothing outside `~/.local/share` is written without `--global`, and `sudo` is never used.
- The rail shows the selected environment's usage: each provider's icon over its most constrained percentage, in
  the warning colour from 80 % and the error colour from 90 %, with a tooltip naming its windows; a provider in
  error shows its icon alone and the tooltip says why. Clicking a usage button (or Enter on it) opens the usage
  popover with every window, its reset time, the account and the last update; ↻ there and the palette's `Reload
  usage` ask the core for fresh readings. Escape or a click outside closes it.
- Usage: the daemon reads Claude, Codex and Copilot usage from its environment's own credentials while the app
  shows and focuses that environment, following the per-provider `[usage]` switches; an isolated instance makes no
  outbound call unless `ZOOKEEPR_ALLOW_NETWORK=1`.
- Release downloads: each release publishes `zookeepr-<version>-windows-x86_64.zip` (both programs with
  `ghostty-vt.dll`, the bundled ConPTY, the Linux core for WSL, icons and licences),
  `zookeepr-<version>-linux-x86_64.tar.gz` (the app, the static core, the desktop entry and icons), `install.ps1`,
  `install.sh` and `SHA256SUMS`; every release, alphas included, is marked as the latest one, so the one-line installs
  find it. The release notes list the Linux runtime packages.
- `zookeepr-app --smoke` opens the main window, draws one frame and exits 0 (1 when no window can be shown), without
  reading or writing any state or starting a core: a quick check that the app can render on this machine.

### Changed

- Turning `harness_hooks` off in one zookeepr instance (a dev build next to your installed one) leaves the session
  hook in place while another instance on the machine still keeps it, so that instance's terminals keep reporting
  their agents' sessions.
- Chrome icons (rail environments, search and settings, harness icons, tree folders and chevrons, `+`, `⋯`, `×`,
  Hide/Show panel, caption buttons, usage providers, status glyphs) are drawn from SVG instead of the icon font, so
  they stay sharp and anti-aliased at 125 % and 150 % display scaling. Shapes and sizes are unchanged.
- The palette, the row `⋯` menu, the dialogs, the Edit modal and the Agent skills page slide out briefly (80 ms)
  when they close, instead of vanishing; the app takes clicks and keys at once. Reduced motion closes them at once.
- Closing the palette, the Edit modal or a dialog returns focus to the control that opened it (a rail button, a
  tab, the tree), not always to the terminal.
- Hidden tabs use less memory: a tab you switch away from drops its drawn rows at once and, after 10 s hidden,
  its render state too (about 3.9 MB per hidden tab before, under 0.1 MB after). It keeps receiving output, and
  shows its screen and scrollback unchanged when you return to it.
- With the panel collapsed (`Ctrl+Shift+B`), the rail keeps its usage buttons at the same positions and with the same
  values as with the panel open.
- An agent's status glyph changes at most four times a second: a change after a quiet moment shows at once, those
  that follow within the quarter second show as the latest of them when it ends. The Agents and Attention times use
  tabular numerals, and every status glyph is an image named by its state (`Blocked`, `Working`, …) for screen
  readers.

### Fixed

- Installing from a PowerShell that runs as administrator no longer starts zookeepr as administrator too, where its
  core refuses to run: the installer says to start it from the Start menu.
- WSL and Linux: zookeepr finds its running core again when `XDG_RUNTIME_DIR` changed since the core started (for
  example, a distro whose user session was not up yet at the first launch).
- `install.sh --uninstall` removes nothing when the core still runs after it was asked to stop.
- When a terminal keeper (PTY holder) is still running but zookeepr's core cannot take it over, or a terminal it
  keeps cannot be reattached, the core now says so and does not start, instead of marking those terminals lost and
  starting their programs a second time.
- `install.sh --uninstall` and `install.ps1 -Uninstall` now notice that they run in a terminal of the zookeepr they
  would stop also when its state is in a directory of its own (Linux), and on Windows at all, and remove nothing there.
- `install.sh --uninstall` is refused while the zookeepr app runs (quit it from the tray icon, or add `--force` to
  have it quit), so the app can no longer start the core again, with its session hooks, during the uninstall. A core
  that cannot be stopped is now reported.
- Windows: an agent or program reporting how to resume in a terminal that was open during an update now comes back
  after a reboot.
- Settings that a newer version saved are no longer lost when this version saves its own.
- Add project: a folder picked with the arrow keys stays picked when the list of matching folders is refreshed a moment
  later, so Enter opens it instead of trying the half-typed path.
- An agent that quit while zookeepr's core was restarting gets its login shell in the same tab, instead of the tab
  waiting for it forever.
- A newer core can be checked, stopped and restarted by this version even when it sends values this version does not
  know, and the app then skips only the row or event it cannot read instead of reconnecting or emptying a list.
- Tab titles drop the same invisible characters as status messages (soft hyphen, Arabic letter mark, word joiner
  and the invisible operators too); zero-width joiners still stay, so joined emoji and Persian or Indic titles show.
- Windows: the core no longer takes over a run directory that other users may open. It refuses to start, and CLI
  commands report which directory it is, instead of silently replacing its permissions.
- Windows: a core that refuses to start now ends with an error instead of reporting success.
- In a zookeepr terminal, `zookeepr core status` now reports `sandbox_denied` when it cannot reach the core socket,
  instead of saying that no core runs.
- A tab no longer stays at an old state (for example an agent shown as working after it finished) when the change
  happened while the list of terminals, projects or worktrees was being read, or while a new terminal, agent,
  project or worktree was being announced.
- A terminal that fails to start or to be taken over after a core restart no longer leaves its program running
  unseen.
- Terminals that stay open across an upgrade now use the new version's `zookeepr`: CLI commands, the agent session
  hooks and the Claude usage statusline keep working in them, and `zookeepr core restart` typed there no longer starts
  the old version again. Terminals opened before this update still use the old one until reopened.
- `New worktree…` no longer waits forever to create when the connection to the core is lost or missing; it says why.
- A WSL distro hidden under a different letter case (`wsl:ubuntu` for `Ubuntu`) no longer gets a connection.
- A WSL distro taken off `[environments] hidden` connects as soon as the config is reloaded, instead of only after an
  app restart (a stopped one still starts only when you start it); a newly hidden one is disconnected.
- Linux: `install.sh --uninstall`, with or without `--purge`, now stops zookeepr's core and removes its session hooks
  from Claude Code, Codex, omp and Pi, as the Windows uninstall does.
- `zookeepr core status` no longer says that no core runs when something on the core's socket answers with something
  else; it reports the core as unavailable and shows the answer.
- In a distro that mounts Windows drives somewhere other than `/mnt/`, choosing an icon image and "Open in Explorer"
  now use that folder. A path Explorer cannot open safely shows an error instead.
- Auto-resume records what it starts and which hand-typed sessions it drops in one write: a failed write no longer
  starts anything, drops a session on its own, or lets two shells resume the same session.
- A terminal whose resume cannot start keeps its record as it was, so a hand-typed agent still comes back at the
  next recovery, and a stop or close made meanwhile stays.
- A failure while showing the output of a terminal that stays open across core restarts now ends that terminal,
  instead of leaving its program running behind a frozen screen. A terminal that cannot be taken over after a
  restart is restored like other lost terminals.
- An older zookeepr no longer sets aside, empties or overwrites state a newer one wrote. It says so and leaves the
  files as they are: the core does not start on a newer `workspace.json` or `core.json`, the app does not save over a
  newer `ui.json`, and opting out of the session hooks keeps them while a newer build still uses them.
- State files of an older version are migrated by the app as by the core, instead of being set aside as damaged.
- A list of worktrees that git did not finish printing (too long, or cut short) is no longer applied: it could drop
  worktrees that still exist and close their terminals.
- `core stop` answers only once the terminals are recorded as stopped: a core that died right after the answer could
  bring them back at the next start.
- A core restart starts the new core only once the old one has exited, also while it still waits for its terminals'
  processes.
- Coding agents that your shell's interactive startup file puts on `PATH` (`~/.zshrc`, `~/.bashrc`, `config.fish`)
  are offered in the new-tab chooser, also in WSL; before, only Shell was offered when, say, `~/.zshrc` added
  `~/.local/bin`. zookeepr also looks in `~/.local/bin`, `~/.bun/bin`, `~/.npm-global/bin` and nvm's node versions.
  Your startup file can check `ZOOKEEPR_RESOLVING_ENVIRONMENT=1` to skip what only a terminal needs.
- A PTY holder that no core can reach any more, because its runtime dir or the whole `ZOOKEEPR_HOME` was removed,
  now ends its terminals and exits instead of keeping their programs running forever.
- On Windows, symbols the terminal font lacks and that default to text presentation, such as the `✔` of Claude
  Code's ticked boxes, are drawn in the program's colour from Segoe UI Symbol, no longer as a small colour emoji.
  Emoji (wide, or asked for with `U+FE0F`) keep their colours.
- The palette's worktree rows show the worktree's agent glyph (a working spinner, a blocked `!`, …) before the name,
  as the tree does.
- On the tree's keyboard cursor row, the `+` and `⋯` actions now cover the row's git counters instead of drawing
  over them.
- A focused window no longer redraws every minute when no age on screen changes: the Agents ages' minute tick
  redraws only when one of them moves on (`3m`, or the hour of a `2h`), so a window of shells draws nothing while
  idle. Under software rendering each redraw woke every rasterizer thread.
- The usage rail no longer loses a provider when several usage fetches end at once: the core could send an older
  set of readings after a newer one, and the app kept the older one until the next change.
- With ClearType on, Windows text no longer has colour fringes (nor Linux text on GPUs that drew it subpixel): every
  window draws text with grayscale anti-aliasing, which also looks clean on OLED panels whose subpixels are not an
  RGB stripe.
- The core starts in a WSL1 distro: it no longer mistakes the distro's own filesystem for a Windows drive (drvfs)
  and refuses to open its socket there.
- In a WSL1 distro the core sees that interop works and launches its keeper, so its terminals are durable instead of
  degraded.
- A WSL distro stopped from outside (`wsl --terminate`, `wsl --shutdown`) is shown as stopped and is not booted again
  by the app's reconnect; it starts when you start it from the app.
- At 125–200 % display scale every hairline, focus ring and control edge is a solid line of whole pixels as wide as
  the scale rounds to: 2 px at 150 % (it was 1 px for borders, and 1 or 2 px for the rail and tab separators,
  depending on where they landed). The layout is unchanged.
- A click on a tree row's `⋯` (or `+`) opens its menu on the first click too, also right after the window was
  activated or a menu closed under a still pointer; it no longer folds the project.
- Narrowing the window no longer pushes the minimize, maximize and close buttons and the tabs off its right edge:
  the panel narrows, then hides on its own (and comes back when the window widens, without changing your
  setting), and the window stops shrinking where the buttons, `+` and one tab still fit.
- Collapsing the panel ends smoothly: the terminal shows in the room the panel leaves while it slides out, instead
  of appearing at once when the slide ends.
- The Agents section can be made as tall as you like with its splitter, also with only a few agents: it is limited
  only by the other sections' headers and the panel height, and keeps the height you dragged.
- The working spinner no longer skips a step when the window redraws at the moment it was due to turn.
- The working spinner turns in place: the arc stays on one circle inside its 14 px box instead of swinging around
  it. It steps eight times a second wherever it is drawn (a glyph shown only in the Agents list used to wait for
  some other redraw), and in an unfocused window it holds still instead of jumping a few steps each time the
  terminal output redrew the window.
- Dragging the panel edge or a section splitter keeps the resize cursor for the whole drag, also past the size
  limits or over the terminal, and nothing under the pointer reacts while the button is held (no row hover, no
  mouse report to a terminal program).
- A tab no longer freezes after a burst of output the app could not keep up with. When the app fell far enough
  behind that the core repainted the tab, the output it had received but not yet shown was never acknowledged, so
  each such repaint left less room for new output until the tab stopped updating (its program still ran).

- After the core crashed, the app reconnects to its replacement at once. Before, its reconnect could reach the
  crashed core while the system was still closing it, and then waited for the next retry; a `zookeepr` command run
  at that moment failed with `the core closed the connection`.

- Started at login (tray only, before any window was opened), the app now shows notifications for blocked, failed
  and finished agents, and clicking one opens the window on that tab; before, it showed none until a window had been
  opened once.

- `Add project ›` takes the folder the way a shell does: `test` or `src/app` is a folder under the environment's home,
  `~` and `~/…` are the home, an empty field lists the home's folders, and a folder that is not there says so with its
  full path instead of `is not an absolute path`.

- Palette rows, including the `⋯` row menus and the new-tab chooser, can be clicked: a click chooses the row as
  Enter does. A click on the dimmed area around the palette, a dialog or the Edit modal now only closes it; before,
  the click also reached the rail, tabs or tree underneath (switching environment or opening Go to session).
- A dialog, the Edit modal or the palette closes, as Cancel, when the visible tab or environment changes under it
  (Go to session, `terminal new --focus`, a notification click) or when the tab, worktree or project it asks about
  goes away. A confirmed action always goes to the environment the dialog was opened in, and a notice never
  outlives an environment switch.
- `terminal new --focus` in a worktree other than the current one shows that worktree with the new tab, also when
  the window was closed; before, the app switched environment but stayed on the worktree it had current and showed
  its old tab.
- `agent wait` no longer misses a turn end that is over before it looks (a short blocked spell, an exit followed by
  a resume), no longer returns `interrupted` or `cleared` for an earlier turn, keeps waiting on an agent whose
  resume is retrying instead of answering `exited`, accepts `current` among its terminals, and stops when its caller
  goes away. `--timeout` is capped at 600 s. A turn end landing just as the wait starts is now either part of what
  the wait starts from or reported by it; before, it could be dropped as already seen. With several agents, the
  turn end reported is the first one, also when two end at the same moment.
- `terminal send` and `agent send` never type into an agent that became blocked while the send was being checked,
  and `terminal close` without `--force` never closes an agent that started working while the close was being
  checked.
- A notification for a blocked, failed or finished agent shows the agent's current message; before, it could show
  the message before it while the status glyph was still catching up.
- A tab whose resume retries ran out shows `Could not resume` as soon as its last attempt exits; before, it showed
  an ordinary exit.
- After the app restarts (or is relaunched after a crash), a tab's output above the prompt stays; before, the first
  tab shown was resized to 80×24 and back, and the shell's redraw of a long prompt could erase the line above it.
  The tab strip also no longer empties for a moment while the projects load, so the visible tab stays shown.
- Switching to another environment and back, or clicking a notification after switching, shows the tab live again
  with its history; before, it came back as an empty screen with only a cursor that took no input. A hidden
  environment no longer keeps tabs attached.
- `terminal new --focus` (or `agent spawn --focus`) from an environment that is not shown now switches to that
  environment and shows the tab, also when the window opens from the tray.
- No tab opens outside a project: without one, `+` is gone from the tab strip, and `Ctrl+Shift+T`, the quick-launch
  shortcuts and the new-tab chooser open Add project instead of a shell in the home folder.
- A tab whose program starts again under the same id (an agent's early-exit retry, `agent resume` of an exited tab)
  shows the new program's output and takes keystrokes again; before, the visible tab stayed a dead screen. Keys
  typed while it attaches again wait for its first paint instead of being dropped.
- Go to session on a tab of a stopped WSL distro keeps the chosen tab through the start confirmation and shows it
  once the distro's lists arrive; before, you landed on whatever tab the distro showed first.
- The Agents list's keyboard cursor follows the rows drawn: with the idle agents folded, `Ctrl+Shift+A` starts on the
  first row shown, Down reaches `+n idle`, and Enter on it opens the fold.
- A worktree created from the app (or with `--from origin/<default>`) is based on a freshly fetched
  `origin/<default>`, like the default create.
- Typing the exact name of a checked-out branch in New worktree puts that branch first, so Enter opens its
  worktree instead of one whose name merely starts the same.
- Shortcuts work on non-US keyboard layouts such as German, on Windows and Linux. `Ctrl+Shift+1`…`5` (quick launch)
  are the digit-row keys on every layout, including French AZERTY, where the digits need Shift.
  `Ctrl+Shift+[`/`]` are the two keys right of P (German `Ü` and `+`), and now also work on US keyboards. Zoom
  follows the character typed: `Ctrl++` on the German `+` key or the keypad, `Ctrl+-` and `Ctrl+0`. Letter shortcuts
  are the key labelled with the letter (German `Z`). The app follows a layout switch while it runs.
- AltGr characters (German `@ € { } [ ] \ ~ |`) reach the terminal as text, and dead keys compose on Windows (`^`
  then `e` types `ê`; before, the next keys kept composing).
- A global shortcut whose action is unavailable (quick launch for a program not on PATH) no longer types its
  character into the terminal.
- On Windows, `workspace.json`, `core.json`, `ui.json` and `envs/*.json` no longer go briefly missing while they are
  saved, and a save no longer fails while an antivirus scan holds the file for a moment.

### Added

- Claude Code agents report their live 5-hour and weekly usage: every spawn and auto-resume passes a launch-scoped
  statusline (`claude --settings`), which chains your own `statusLine` from `~/.claude/settings.json` and is left out
  when the project's or local settings define one. Your settings files are never edited. Turn it off with
  `usage.claude.statusline = false`.
- Resuming agents show `↻` and `(resuming)` after their tab title. A resume that gave up reads `Could not resume`
  with `Start fresh` (also Enter) and `Close tab`; an agent that exited or was left unresumed offers `Resume`,
  `Shell` and `Close tab`. After repeated core crashes a banner reads `Core crashed repeatedly` with `Resume all`.
- The window title is `(N) zookeepr` while N agents are blocked in the connected environments.
- The new-tab chooser (`Ctrl+Shift+T`, `+`) lists Shell, Claude Code, Codex, omp and Pi, only those installed, and
  remembers the last one; `Ctrl+Shift+1`…`5` start a program's tab at once, or open the chooser when it is not
  installed. `Next blocked agent` (palette) shows the oldest blocked agent in any environment.
- OS notifications, on by default and also while the app sits in the tray: an agent that needs input, hits an
  error, or finishes while its tab is not in view raises a notification (`<worktree> needs input`, the agent's
  message, `harness · project · environment`), at most one per terminal every 5 s. `zookeepr notify <text>
  [--title T]` and terminal OSC 9/777 notifications show the same way. Clicking a notification opens the window on
  that exact tab. `[notify] os_toasts = false` turns them off. Windows shows toasts under the app's own
  AppUserModelID, which the app registers for the current user; Linux uses the desktop's notification service.
- Agent skills page (rail settings button, palette action "Manage agent skills"): per environment, the Claude Code
  and Codex / Pi / omp skill files with their status (Not installed, Installed, Update available, Modified by you)
  and Install, Update or Remove; files you modified are never written. A stopped WSL distro only offers to start it.
- `zookeepr agent list|send|output|wait|resume`: list agents with state, session id and a `session_ambiguous`
  label for a Codex resume without a captured id; send to and read an agent (`not_an_agent` for anything else); wait
  for an agent's turn to end (`--until turn-end`, 110 s check-ins) and learn whether it finished, failed, was
  interrupted, needs a person (`blocked`) or exited.
- `zookeepr skill` prints the agent guide from the binary, with no daemon involved.
- Agent status in the app: each agent tab shows its harness icon and a status glyph (working, blocked, done,
  idle, an unseen error, resuming) in the Signal colours; hovering the glyph shows the state and the agent's
  message. Worktree rows show the most urgent status of their tabs, a collapsed project shows how many of its
  agents are blocked, and each environment button in the rail shows its blocked agents (`1` … `9`, then `9+`).
- The working glyph turns in eight steps per second only while it is on screen in the focused window; it stays
  still with the OS reduced-motion setting or `[ui] reduce_motion = true`.
- Closing a working or blocked agent's tab asks first.
- `zookeepr worktree create <name> --agent claude|codex|omp|pi [--prompt TEXT]` starts the agent in its own tab of
  the new or reused worktree right away, with the prompt as its argument. A harness that is not installed fails with
  `harness_not_found` before any branch or directory is made.
- Codex agents on Linux and WSL remember their chat: the id Codex registers for its saved chat (OSC 7577,
  authenticated per tab) is stored with the tab, and a chat switch inside Codex updates it. Two tabs never keep the
  same chat.
- Terminals lost to a crash, reboot, `core restart` or SIGTERM come back on the next start: shells as a login shell
  in their last directory, agents through their harness's resume of the stored session, and commands as a fresh
  shell that says the command was not run again. Shells start first, then agents two at a time (retries too); a
  resume that fails or exits with an error right after starting is retried a few times, then stopped, and the wait
  before the next retry survives a daemon restart. Stopping a terminal while it waits to be retried ends its
  retries. A Codex agent without a remembered chat resumes its worktree's latest chat, and only one tab per
  worktree does so. Until they are back, `core restart --if-idle` refuses and the app's banner lists them.
  `[resume] enabled = false` turns this off.
- Safe mode: after three crashes within five minutes nothing resumes until `zookeepr agent resume --all`, which
  also resumes what was held back; `zookeepr agent resume <terminal>` restarts one terminal now (also one that
  ended earlier in this run, or one whose retries ran out), but refuses a second Codex tab that would resume the
  same latest chat.
- `zookeepr agent spawn claude|codex|omp|pi [--prompt TEXT | --prompt-file FILE]` starts a coding agent in a new
  tab. Claude Code, omp and Pi get a fresh session id (returned as `session_id`) so they can be resumed later; Codex
  gets `--no-daemon` when the installed version supports it (`[agents] codex_no_daemon`). The prompt is passed on
  the command line, never typed into the terminal. On Linux and WSL the agent starts through your login shell, so
  it sees the same `PATH` and environment as a command you type; on Windows the real program is run, not its
  `.cmd` wrapper. A prompt Windows cannot pass to a `.cmd`-only install fails with `prompt_too_long` or
  `prompt_unencodable`, and a program that is not installed fails with `harness_not_found`, without opening a tab.
- The daemon reports which agent programs are installed in its environment (`harnesses` in `zookeepr status`).
- An agent started with `zookeepr agent spawn` while the app is closed starts at the terminal size the app last
  used in that environment, else 120×32. Terminal records name an agent's program (`harness`).
- When the app starts, including the background start at login, it starts only the WSL distros that had running
  agents when it last saw them, plus the selected environment; other stopped distros stay stopped until you start
  them.
- `zookeepr status` reports the calling terminal's worktree and project, and the long operations (worktree create
  and remove) of the last 10 minutes with their results, including ones whose CLI was interrupted.
- `zookeepr notify <text> [--title T]` sends a notification to the app, tagged with the calling terminal; it
  returns `{"shown":false}` when no app is running.
- `zookeepr skill install` and `zookeepr skill remove [--target claude|agents]` install or remove a small
  `zookeepr` skill for Claude Code (`~/.claude/skills/zookeepr/`) and for Codex, Pi and omp
  (`~/.agents/skills/zookeepr/`) in the caller's environment. Nothing is written until you ask; an install updates a
  skill an earlier version wrote, and a `SKILL.md` you edited or wrote yourself is never overwritten or removed.
- The daemon tracks each terminal's agent status from the agent's own OSC 7501 reports (Claude Code, Codex, Pi,
  omp, also when started by hand in a shell tab): working, blocked (or an error you have not seen), done (a finished
  turn you have not seen) and idle. Clients get a `status` event on every change; a result stays until you look at
  that tab in a focused window (or `terminal.update {seen:true}`), and the status survives daemon restarts.
- Hovering a row of the Projects tree shows its actions on the right: `+` opens New worktree for that row's
  project, `⋯` opens the palette with that row's actions (rename, move, reorder, remove…). Hovering the Projects
  header, or giving its `+` keyboard focus, shows `+` (Add project).
- The app remembers, per environment, the selected project, worktree and each worktree's visible tab, and which
  environment was selected; they come back after a restart. It also keeps the last known projects, worktrees and
  tabs of every environment (`envs/native.json`, `envs/wsl-<id>.json` in the app state folder) and shows them at
  once on start, in muted text until the core answers. A stopped WSL distro shows its last known tree under its
  `<distro> is stopped` notice without being started; a renamed distro keeps its tree, a re-registered one starts
  empty. A `ui.json` from an earlier version keeps all its settings.
- `zookeepr terminal new|list|send|read|close` control terminal tabs from the command line. `terminal new` opens a
  shell (or the command after `--`) in a worktree (`--worktree`), a directory (`--cwd`) or, from inside a zookeepr
  terminal, that terminal's worktree, and never takes focus unless `--focus`. `terminal send` types text as one
  paste (bracketed when the program asked for it) and presses Enter 100 ms after the program got it, with no other
  input (another send, your typing) between the two (`--no-enter` to skip); it is
  refused whole when over 1 MiB (`input_overflow`), and refused for an agent waiting for your answer unless
  `--force`. `terminal read` returns the last 60 lines (up to 2000 with `--lines`) without resizing the terminal.
  `terminal close` ends the program and its child processes and removes the tab; an agent that is working or
  waiting for an answer needs `--force`. `current` names the calling terminal.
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
  first. A worktree can be removed from the list, which hides it in zookeepr and closes its tabs while its folder,
  git worktree and branch stay (picking its branch in New worktree brings it back; `worktree list` shows it as
  `hidden`), or deleted, keeping its branch unless "Also delete branch" is checked. Uncommitted changes are
  discarded only after a second confirmation, and refusals, unpushed commits, a kept branch or a folder left
  behind show in a bar above the terminal. `Open in Explorer` (`Open folder` on Linux) opens a worktree's folder; WSL paths open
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
