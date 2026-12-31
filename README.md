<p align="center"><img src="assets/icons/zookeepr-readme.png" width="96" height="96" alt="zookeepr logo"></p>

<h1 align="center">zookeepr</h1>

<p align="center"><b>Agents run wild. You hold the keys.</b></p>

<p align="center">A terminal multiplexer for coding agents. See which one needs you, read what it changed, and answer on the line.<br>Claude Code, Codex, omp, Pi, OpenCode and Copilot side by side: on Windows, in WSL, on Linux and on your servers.</p>

<p align="center">
  <a href="https://github.com/MojangPlsFix/zookeepr/actions/workflows/ci.yml"><img src="https://github.com/MojangPlsFix/zookeepr/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="https://github.com/MojangPlsFix/zookeepr/releases"><img src="https://img.shields.io/github/v/release/MojangPlsFix/zookeepr?include_prereleases&label=release&color=000000" alt="Latest release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-000000" alt="License: Apache-2.0"></a>
</p>

<p align="center"><a href="https://mojangplsfix.github.io/zookeepr/">Website</a> · <a href="#install">Install</a> · <a href="https://github.com/MojangPlsFix/zookeepr/releases">Releases</a> · <a href="CHANGELOG.md">Changelog</a></p>

![zookeepr on Linux: an agent asks for permission and is answered, another finishes, then every process is killed like a power loss and the app starts again with both agents back in their sessions](docs/assets/demo.gif)

<sub>The real app, recorded in real time. The agents in it follow a script.</sub>

```powershell
# Windows, in PowerShell
irm https://github.com/MojangPlsFix/zookeepr/releases/latest/download/install.ps1 | iex
```

```sh
# Linux
curl -fsSL https://github.com/MojangPlsFix/zookeepr/releases/latest/download/install.sh | bash
```

Other ways to install, and what your system needs: [Install](#install).

## Features

<table>
<tr><td width="52%">

**It tells you which agent needs you.** One that waits for you goes to the top of the panel with its question, a finished one stays until you look, and the rail counts them. Agents you are not looking at notify you when they wait for you, fail or finish.

</td><td><img src="docs/assets/attention.png" width="200" alt="The Attention section"> <img src="docs/assets/agents-list.png" width="200" alt="The Agents list with every status"></td></tr>
<tr><td>

**Read the changes, answer on the line.** The sidebar (`Ctrl+Shift+G`) shows the files of the worktree, Markdown, SVG and PDF rendered, and what changed in them: not committed yet, staged, or against another branch. Stage files, blocks or single lines. Comment on lines, and **Send** gives the agent all your comments as one message; agents can leave comments for you too. It is for reading: the editing stays with your agent or your editor.

</td><td><img src="docs/assets/changes.png" width="400" alt="An agent's changes with two comments between the lines, and the list of changed files"></td></tr>
<tr><td>

**Your work survives.** Every terminal runs in a small PTY holder process, so closing the window, updating or a core crash leaves the programs running. After a reboot, agents come back in the same conversation (`claude --resume`, `codex resume`, `omp --resume`, `pi --session`), including ones you started by hand (see [Auto-resume](#auto-resume)). `Ctrl+Shift+R` opens a tab again that you closed, an agent with its conversation.

</td><td><img src="docs/assets/resuming-crop.png" width="400" alt="A Codex tab marked resuming, back in its session"></td></tr>
<tr><td>

**Windows, WSL and servers in one window.** Windows itself and the WSL distros you add sit in the rail, each with its own projects, terminals and agents. Nothing to install inside WSL by hand: after your yes zookeepr copies its small Linux core in. [Servers](#servers-over-ssh) join them over SSH: Linux, and from Windows also other Windows PCs and Windows Server.

</td><td><img src="docs/assets/app.png" width="400" alt="The window with a Linux server selected in the rail, below Windows and WSL Ubuntu"></td></tr>
<tr><td colspan="2">

**Agents can drive it.** The `zookeepr` command inside a terminal lists projects, starts agents in new worktrees, sends them input or single keys, waits for them to finish a turn, and reads and stages changes (`zookeepr files`, `zookeepr changes`). `zookeepr env` adds, connects and removes your servers and `zookeepr config` changes settings; the window tells you what they changed, and passwords and fingerprints stay with you. Agents run as your user, so this is a rule and no sandbox ([Security](docs/security.md#trust-boundary-your-user-account)). `zookeepr agent update` shows which agents have a newer version and runs their own updaters.

</td></tr>
<tr><td>

**Usage meters.** Claude, Codex and Copilot limits in the rail, read from the credentials those tools already have, never stored, sent only to the provider.

</td><td><img src="docs/assets/usage-popover.png" width="300" alt="Claude's limits, opened from the rail"></td></tr>
<tr><td>

**Keyboard first.** Only `Ctrl+Shift` chords, `Ctrl+Tab`, the zoom keys, `F11` and `Ctrl+V` are zookeepr's; everything else reaches the program, and every chord can be rebound. `Ctrl+Shift+P` lists every action with its key.

</td><td><img src="docs/assets/palette-crop.png" width="400" alt="The command palette"></td></tr>
<tr><td colspan="2">

**Image paste and drag-drop.** Paste a screenshot into any agent, also in WSL and on a server: zookeepr saves it next to the terminal (inside WSL for a WSL tab, on the server for a server's) and pastes the path, which Claude Code, Codex, omp, Pi, OpenCode and Copilot attach. Dropped files paste as paths, quoted for the shell or agent in front.

**Tiny and fast.** Rust, [libghostty-vt](https://github.com/ghostty-org/ghostty) and [GPUI](https://www.gpui.rs/); no Electron. Measured on Linux ([`docs/perf.md`](docs/perf.md)): 0.00 wakeups/s for core, bridge and app with 4 quiet terminals; core private memory 0.2 MB with no terminal; first frame 290 ms (warm, p50, without a GPU).

**Private by default:** only your own user can reach your terminals, and nothing on disk holds screen contents ([`docs/security.md`](docs/security.md)).

</td></tr>
</table>

Screenshots come from the UI test harness at 2x, with its fixture data (`just site-assets`).

## For an agent that installs it

You are an agent and were asked to install zookeepr. It is a desktop app: it needs a person at a screen, and it is of no use in a container or on a server without one.

1. **Ask your user first**: say what you are about to run, and wait for a yes. It installs for this user only and needs no administrator rights: do not use `sudo` or an elevated PowerShell.
2. Run the one line for the system:
   - **Windows**, in PowerShell: `irm https://github.com/MojangPlsFix/zookeepr/releases/latest/download/install.ps1 | iex`. It starts the app at the end.
   - **Linux** on a desktop: `curl -fsSL https://github.com/MojangPlsFix/zookeepr/releases/latest/download/install.sh | bash`
   - **Inside WSL**: install it on Windows, not in the distro: `powershell.exe -NoProfile -Command "irm https://github.com/MojangPlsFix/zookeepr/releases/latest/download/install.ps1 | iex"`. zookeepr brings what the distro needs by itself.
   - **macOS** and ARM: there is no zookeepr yet. Say so and stop.
3. If it ends with a sentence about what is missing, tell your user that sentence. Do not work around it, and install no packages without asking. On Linux it is installed even when only the window lacks something, and the guide below works.
4. Read the guide for agents. It is a command of the program: `zookeepr skill`. A shell that ran before the install may not find it yet; the full paths are
   - Windows: `& "$env:LOCALAPPDATA\Programs\zookeepr\zookeepr.exe" skill`
   - Linux: `~/.local/share/zookeepr/bin/zookeepr skill`
   - from inside WSL: `powershell.exe -NoProfile -Command '& "$env:LOCALAPPDATA\Programs\zookeepr\zookeepr.exe" skill'`

   Where nothing can be installed, the same text is [`GUIDE.md`](crates/zookeepr/src/skill/GUIDE.md).
5. Tell your user to open zookeepr from the Start menu or the launcher, to add a project there, and to start you in one of its terminals. From there you can open worktrees and start other agents, when they ask you to. Adding zookeepr's hook and skill to your own settings is their choice; the app asks them.

## Works with

| | New tab | Comes back with |
|---|---|---|
| Claude Code | `Ctrl+Shift+2` | `claude --resume <id>` |
| Codex | `Ctrl+Shift+3` | `codex resume <id>` |
| omp | `Ctrl+Shift+4` | `omp --resume=<id>` |
| Pi | `Ctrl+Shift+5` | `pi --session <id>` |
| OpenCode 1 and 2 | the `+` menu | `opencode --session <id>` |
| GitHub Copilot CLI | the `+` menu | `copilot --session-id <id>` |

OpenCode needs version 1.15.0 or 2.1.0, or newer. zookeepr learns its session, and the status of version 1, from the plugin
that **Set up your agents?** adds. Without it a tab comes back with a new session, and version 1 shows no status. An
interrupted turn of OpenCode counts as a finished one, since it tells no difference. All terminals share the background
service of version 2; on native Windows it ends with the tab that started it, and the other tabs start it again.

Copilot needs version 1.0.107 or newer. While it asks whether it may trust a new folder, its tab shows it as idle.

Status uses [OSC 7501](https://www.superlogical.com/rex/docs/build/program-status), the open Program Status Protocol
[written by Mitchell Hashimoto](https://mitchellh.com/writing/program-status-osc7501). zookeepr shows valid root
status reports. Other programs still run in terminals.

## Status and roadmap

**Alpha.** Expect rough edges and breaking changes between releases. Terminal emulation is [libghostty-vt](https://github.com/ghostty-org/ghostty); the interface is [GPUI](https://www.gpui.rs/).

- Windows 10 22H2 / 11 x64 and Linux x86_64 only; no macOS build and no arm64 yet.
- The Linux app needs glibc 2.35 or newer (Ubuntu 22.04, Debian 12), a Vulkan driver and `libxkbcommon-x11`, also on Wayland. The installer says what is missing.
- The Windows build is not signed.
- Git is optional: every folder can be a project. Worktrees need git 2.31 or newer where the project is (Windows, the distro or the server).
- Screen contents are not saved: a resumed agent redraws its own history.
- Not planned for v1 ([D2](docs/DECISIONS.md)): split panes, a chat view, an editor. Deferred past v1: saved screens ([`docs/ROADMAP.md`](docs/ROADMAP.md)).

At 900 × 700 with the panel hidden (`Ctrl+Shift+B`):

![zookeepr at 900 × 700 with the panel hidden: the rail with the search on top, the worktree label in the tab strip and the terminal](docs/screenshots/zookeepr-900.png)

## Thank you

zookeepr would not exist without these.

- [Herdr](https://herdr.dev/): showed us how much it helps to see who is waiting. Some of our terminal code comes from there.
- [Orca](https://orca.dev/): showed us worktrees side by side, and comments right on a change.
- [Rex](https://www.superlogical.com/rex): showed us how agents can use a terminal themselves.

And [Ghostty](https://ghostty.org/), whose engine runs in every one of our terminals, and
[tmux](https://github.com/tmux/tmux/wiki), which kept them running long before any of us.

## Install

### Windows 10 22H2 / 11 (x64)

Paste this into PowerShell (no admin rights needed):

```powershell
irm https://github.com/MojangPlsFix/zookeepr/releases/latest/download/install.ps1 | iex
```

It downloads the latest release and its `SHA256SUMS`, checks the zip against it, copies the files to
`%LOCALAPPDATA%\Programs\zookeepr`, adds zookeepr to the Start menu and Settings › Apps › Installed apps, and starts it. It also adds
that folder to your user's `PATH`, so `zookeepr` is a command in every new terminal. It stops if zookeepr is running. Signing is not required for this installer.
For a specific version, or to leave your `PATH` as it is (`-NoPath`):

```powershell
& ([scriptblock]::Create((irm https://github.com/MojangPlsFix/zookeepr/releases/latest/download/install.ps1))) -Version 0.1.0-alpha.8 -NoPath
```

Going back to an earlier version keeps your projects, tabs and settings. Alpha 7, run after alpha 8, lists a few errors that a file is from a newer version, and does not save how its window looked until you update again; it leaves those files alone. It also shows a notice about settings it does not know, such as `[worktree_variables]`: it ignores them, and they count again after the update.

**Verify the installer first.** The one-liner runs `install.ps1` before anything checks it (the script then checks the zip). To check the script too, download it with `SHA256SUMS`, compare, then run it:

```powershell
$u = 'https://github.com/MojangPlsFix/zookeepr/releases/latest/download'
irm "$u/install.ps1" -OutFile install.ps1; irm "$u/SHA256SUMS" -OutFile SHA256SUMS
$want = (Select-String '^([0-9a-f]{64})\s+install\.ps1$' SHA256SUMS).Matches[0].Groups[1].Value
if ((Get-FileHash install.ps1 -Algorithm SHA256).Hash -ne $want) { throw 'install.ps1 does not match SHA256SUMS' }
powershell -ExecutionPolicy Bypass -File .\install.ps1
```

On Linux: `u=https://github.com/MojangPlsFix/zookeepr/releases/latest/download; curl -fsSL -O "$u/install.sh" -O "$u/SHA256SUMS" && sha256sum --ignore-missing -c SHA256SUMS && bash install.sh`. `SHA256SUMS` comes from the same release, so this catches a damaged or swapped download, not a compromised release (releases are not signed yet).

**If PowerShell closes while installing**, a virus scanner probably ended it: some of those that companies use stop a script that is loaded and run in one line. Install from the zip then, or run the line in Windows PowerShell instead of PowerShell 7.

**From the zip.** Download `zookeepr-<version>-windows-x86_64.zip` and `SHA256SUMS` from the [Releases](../../releases) page, unzip, and run `install.ps1` from the unzipped folder (right-click › Run with PowerShell, or `powershell -ExecutionPolicy Bypass -File .\install.ps1`). It verifies the zip when the zip and `SHA256SUMS` sit beside the script or beside the unzipped folder; from a bare unzipped folder it installs without a check and says so. The unzipped folder also runs as it is: start `zookeepr-app.exe`, keeping the files of the zip together (`ghostty-vt.dll`, `conpty\`, `linux\`, `icons\` belong beside the executables).

**Unsigned Windows builds.** zookeepr is not signed. Windows may warn when you open a browser-downloaded build; check the
zip against `SHA256SUMS`. **Where Smart App Control is on, Windows usually blocks zookeepr**, also when you install it with the
command above. It is on or off under Windows Security › App & browser control, and only on some PCs with Windows 11. It has no exception
for a single app. The rules of a company can block zookeepr too. The installer tries the programs first: when Windows blocks one,
it says so and installs nothing (since 0.1.0-alpha.7).

**Uninstall** from Settings › Apps › Installed apps › zookeepr › Uninstall. It stops zookeepr and the terminals it keeps running, removes the setup it added to your agents (session hooks and skills, also in WSL; a skill you edited stays), the shortcut, the `PATH` entry and the start-at-login entry, and then asks "Also delete settings and history?" (No keeps them). The same from a terminal: `powershell -ExecutionPolicy Bypass -File "$env:LOCALAPPDATA\Programs\zookeepr\install.ps1" -Uninstall` (add `-Purge` to delete your settings and saved state without asking; a folder of yours that holds them keeps your other files).

### Linux (x86_64, glibc 2.35 or newer, X11 or Wayland)

```sh
curl -fsSL https://github.com/MojangPlsFix/zookeepr/releases/latest/download/install.sh | bash
```

It downloads the latest release and its `SHA256SUMS`, checks the tarball, copies the files to `~/.local/share/zookeepr`, and adds a `.desktop` entry and icons so the app shows in your launcher. It links `zookeepr` and `zookeepr-app` into `~/.local/bin`, so they are commands in every terminal; where your shell does not look there, it prints the line to add and changes no file of your shell. `--no-link` at the end (after `bash -s --`) leaves the links out (`ZOOKEEPR_VERSION=<version>` before `bash` picks a version). Start **zookeepr** from the launcher. The command needs `bash`.

**Uninstall** with the same script; add `--purge` at the end to delete your settings and saved state too:

```sh
curl -fsSL https://github.com/MojangPlsFix/zookeepr/releases/latest/download/install.sh | bash -s -- --uninstall
```

**From the tarball.** Download `zookeepr-<version>-linux-x86_64.tar.gz` and `SHA256SUMS`, unpack, and run `./install.sh`. It verifies the tarball when both are beside the script (or beside the unpacked folder, named like the tarball), or when you pass `--version <version>` to download them; from a bare unpacked folder it installs without any check and says so. `--no-link` works here too. `./install.sh --uninstall` removes it (`--purge` also deletes your settings and saved state).

The app needs a few system libraries. On Ubuntu and Debian:

```sh
sudo apt install libxcb1 libxkbcommon0 libxkbcommon-x11-0 libvulkan1 libegl1 libwayland-client0 libwayland-egl1 mesa-vulkan-drivers
```

`mesa-vulkan-drivers` is only an example: you need a Vulkan driver for your GPU (or Mesa's software one). Use your distribution's package names on other distributions.

**Wayland-only systems still need `libxkbcommon-x11`.** The app is linked against it (together with `libxcb`) whether or not an X server is present; without it the app does not start at all, and it says so at the dynamic-loader level (`libxkbcommon-x11.so.0: cannot open shared object file`). It is a small library and does not need X11 to be running. The `zookeepr` command and its core are fully static and need no packages.

A system tray needs a StatusNotifierItem host (KDE, most panels, or the GNOME AppIndicator extension). Without one, closing the window exits the app; your terminals keep running and the next start picks them up.

### What the first start does

The first start writes a commented `config.toml` and opens a window with nothing in it. Use **Add project…** (palette, `Ctrl+Shift+P`) to pick a folder, or paste the address of a Git repository and choose the folder to clone it into (`zookeepr project clone <address>` clones into the current folder, as `git clone` does), then `Ctrl+Shift+T` for a tab. `zookeepr-app` does not start at login by itself: turn on **Settings › General › Start at login** (`start_at_login = true` under `[app]`) to have it in the tray as soon as you log in (no window).

### Updates

zookeepr asks GitHub for a newer version when it starts and every hour, and shows it on the rail, in the tray menu and on the settings page, never as a notification, with what is new and **Update now**. That downloads the release, checks it against its `SHA256SUMS`, installs it and restarts the app; your terminals keep running. Nothing is installed without the click. **Check now** on the settings page, or **Check for updates** in the palette, asks at once. Turn the check off on the settings page, or with `check_updates = false` under `[app]`. Running the install command again updates too; on Linux quit zookeepr and start it again after that (on Windows it asks you to quit first). What is sent and what the checksum does and does not prove: [Security](docs/security.md#network).

## Environments

An environment is a place where terminals run, each with its own core process:

- **Native**: Windows itself on Windows, the machine you are on in Linux. Windows tabs run `pwsh` (PowerShell 7) if it is installed, otherwise Windows PowerShell.
- **WSL distros** (Windows only): those you add. `+` below the environments lists the distros of your PC; zookeepr goes into none of them before you choose it. `docker-desktop*` is never listed.
- **Servers** you reach with SSH: Linux, and from Windows also Windows PCs and Windows Server. See [below](#servers-over-ssh).

Drag an environment's icon in the rail to move it, or press `Alt+↑` / `Alt+↓` while the icon has the focus. The palette has `Move environment up` and `down`.

Right-click an icon, or use `⋯` beside the environment's name, to give it its own name, icon and colour, or to hide it. **Settings › Environments** shows a hidden one again.

Choosing a distro behind `+` asks once whether to set it up. Then zookeepr starts it if it is stopped, copies zookeepr's Linux core into it (`~/.local/share/zookeepr`) and makes `zookeepr` a command in its terminals (a link in `~/.local/bin`, where nothing has that name). After that zookeepr connects it whenever it runs, and never boots it by itself except at its start, when it starts the distros that had live agents and the one you had selected. **Remove WSL distro…** in the same menu takes it out of zookeepr again; what is in the distro stays there until you uninstall zookeepr. Nothing needs installing inside WSL by hand. Keep projects on the distro's own file system (`~/…`); git is much slower under `/mnt/c`.

A core stays running while it has terminals. A core with no terminals and no app connected exits after 60 seconds. In a WSL distro with systemd it stays, and keeps the distro running, while something you [left running outside its tab](#quit-semantics) still runs.

### Servers over SSH

A server works like a WSL distro: it has its own projects, terminals, agents and usage, and its programs run there, not on your PC.

**Add one.** Click `+` below the environments (then `Server over SSH…`, if it lists WSL distros) and type `user@server`. Add `:2222` for another port, or type a name from your `~/.ssh/config`. **Settings › Environments** lists your servers, with `Connect`, `Disconnect`, `Edit` and `Remove`.

**Signing in.** zookeepr uses the SSH program of your PC, with your keys and settings. The first time it shows the server's fingerprint, and you decide whether it is the right one. If SSH needs a password, a passphrase or a code, a window asks for it. zookeepr never stores the answer and only asks after you click. With a key that needs no question it connects by itself, at its start and after a lost connection.

**A Windows PC as a server.** From zookeepr on Windows you can add another PC with Windows 11, or a Windows Server 2019 or newer, in the same way. It must accept SSH: **Settings › Environments** has **Reach another Windows PC from here**, which copies the setup for it, and **Reach this PC from another one**, which runs it on this PC (Windows asks for an administrator first). If zookeepr is open on that PC too, both show the same terminals.

**What it puts there** (on a Linux server). Nothing before you say yes to `Set up zookeepr on …?`, which it asks once. Then one program of about 10 MB, in `~/.local/share/zookeepr` (after updates also the one or two before it), and its records in `~/.local/state/zookeepr`. A link `~/.local/bin/zookeepr`, where nothing has that name, makes `zookeepr` a command in every terminal there, as in a WSL distro; if the shell does not look there, zookeepr tells you once. It needs no root and opens no port. Agents must be installed and signed in on the server. zookeepr adds its hook and skill to them only after you agree, as everywhere.

**What keeps running:**

| What happens | Programs on the server |
|---|---|
| You close zookeepr or switch off the PC | keep running |
| The connection drops | keep running; zookeepr connects again and shows them as they are now. What you type meanwhile is not sent |
| You log out of the server | keep running, unless the server ends them ([see below](#when-terminals-will-not-survive-persistence-degraded)) |
| The server restarts | end; agents and shells come back once zookeepr is connected again, not before |

**From two computers.** Both show the same projects and terminals, and both get the notifications. A terminal is open on one of them at a time: open it on the other and the first one says so, with **Show it here**. Quitting on one changes nothing for the other. `zookeepr core stop --force` in a terminal of the server stops them for both; each then shows that and offers **Start again**.

**Files.** Paste a picture or drop files into a terminal there: zookeepr sends them and types their path. Up to 32 files and 1 GB go at once, but no folders. If it takes a moment, a line over the terminal shows how far it is, with **Cancel**; you can go on typing meanwhile. The files are deleted when you close the terminal.

**Limits:**

- A server runs Linux on x86_64 or, reached from Windows, 64-bit Windows as above. Your PC needs OpenSSH 8.5 or newer; if it is missing or too old, zookeepr says so.
- Your SSH agent and ports are not forwarded, even if your SSH settings ask for it. `git push` on the server needs a key or login of its own there. A link to `localhost` in a server's terminal does not open.
- "Open in Explorer" and your own pictures as project icons are not offered for a server.

**Remove one** with `Remove` on the settings page. This only takes it off your list: programs there go on, and you can add the server again. Tick **Also stop everything and remove zookeepr there** to end its terminals and delete what zookeepr put on the server. The tick needs a connection and leaves a zookeepr alone that was installed on the server itself, or whose window was opened on that PC. If you linked its folder to another place, only zookeepr's files go there. Another computer that uses the server then says that zookeepr was removed, and installs it again only when you click **Set up…**. Uninstalling zookeepr from your PC changes nothing on your servers.

What a server can and cannot do to your PC: [Security](docs/security.md#servers-over-ssh).

## Keyboard

Only `Ctrl+Shift+<key>`, `Ctrl+Tab` / `Ctrl+Shift+Tab`, the zoom keys, `Ctrl+V` and `F11` are taken by zookeepr. Everything else, including other bare `Ctrl+<key>`, `Alt+<key>`, `Esc` and the other function keys, goes to the program in the terminal. Letters match the character on the key, so shortcuts work on any layout; `Ctrl+Shift+` with a digit or punctuation key means the key at that place on a US keyboard.

| Keys | Action |
|---|---|
| `Ctrl+Shift+P` | Command palette: every action, with its key |
| `Ctrl+Shift+T` | New tab (a chooser; Enter repeats the last kind) |
| `Ctrl+Shift+1` … `5` | New shell / Claude Code / Codex / omp / Pi tab in the current worktree (only programs found on `PATH`); OpenCode and Copilot have no key of their own until you give `tab.new_opencode` or `tab.new_copilot` one |
| `Ctrl+Shift+W` | Close tab (asks first if its agent works or waits for you) |
| `Ctrl+Shift+R` | Open the tab again that you closed last |
| `Ctrl+Tab`, `Ctrl+Shift+Tab` | Next, previous tab (left to right, like a browser) |
| Side buttons of the mouse | Back and forward through the tabs, files and changes you were at; for keys, give `nav.back` and `nav.forward` some |
| `Ctrl+Shift+]`, `Ctrl+Shift+[` | Next, previous worktree |
| `Ctrl+Shift+J` | The next agent that needs you: it asks, or it is done |
| `Ctrl+Shift+N` | New worktree |
| `Ctrl+Shift+O` | Search everything: open tabs, projects and worktrees of all environments |
| `Ctrl+Shift+F` | Find in the terminal, its history included (Enter and the arrow keys step, Esc closes) |
| `Ctrl+Shift+L` | Clear the terminal, its history too |
| `Ctrl`+click | Open a link in the terminal |
| `Ctrl+Shift+S` | Filter the projects list |
| `Ctrl+Shift+E`, `Ctrl+Shift+A` | Focus the projects list, the agents list |
| `Ctrl+Shift+B` | Show or hide the panel |
| `Ctrl+Shift+G` | Files and changes of the worktree |
| `Ctrl+Shift+.`, `Ctrl+Shift+,` | Next change, the change before |
| `Ctrl+Shift+C`, `Ctrl+Shift+V` (or `Ctrl+V`) | Copy, paste (there is no right-click copy or paste) |
| `Ctrl+Shift+PageUp`, `PageDown`, `Home`, `End` | Scroll the terminal by a page, to the top, to the bottom |
| `Ctrl+=` / `Ctrl++`, `Ctrl+-`, `Ctrl+0` | Zoom the terminal text in, out, back to 100 % (`Ctrl`+wheel too) |
| `F11` | Full screen, and back |

Without a mouse: in a list, arrows move, Enter opens, Esc leaves, the menu key or `Shift+F10` opens the menu of a right click, `[`/`]` switch environment, Delete removes, `Ctrl+Shift+↑`/`↓` reorder. The palette also holds actions without a key: `Add project…`, `Edit tab…`, `Mark everything as read`, `Copy path of worktree`, `Previous prompt`, `Next prompt`, `Open config file`, `Reload config`, `Open agents page`, `Set up all agents`, `Open logs folder`.

### Changing keys with `[keys]`

Some programs use the same chords. Pi on Linux uses `Ctrl+Shift+P` and `Ctrl+Shift+O`, which are zookeepr's palette and search; programs that use `Ctrl+-`, `Ctrl+0` or `Ctrl+=` collide with zoom, and programs that read `Ctrl+V` (Vim's block selection, a literal-next key) get a paste. With an image on the clipboard, a paste saves it next to the terminal and pastes its path, which Claude Code, Codex, omp, Pi, OpenCode and Copilot attach; with nothing pasteable, `Ctrl+V` reaches the program as `^V`. Rebind the zookeepr side in `config.toml` (palette › `Open config file`; `Reload config` or refocusing the window applies it). The file has a `[keys]` table already: put your lines into that one, a second one is an error:

```toml
[keys]
"palette.open" = "Ctrl+Shift+K"
"session.goto" = "Ctrl+Shift+H"
"zoom.out"     = "none"          # gives Ctrl+- back to the program
"edit.paste"   = "Ctrl+Shift+V"  # gives Ctrl+V (^V) back to the program, keeps Ctrl+Shift+V
```

The left side is the action id; the right side is a chord such as `Ctrl+Shift+K`, or `"none"` to unbind. The ids of the keys above are `palette.open`, `tab.new`, `tab.new_shell`, `tab.new_claude`, `tab.new_codex`, `tab.new_omp`, `tab.new_pi`, `tab.new_opencode`, `tab.new_copilot`, `tab.close`, `tab.reopen`, `tab.next`, `tab.prev`, `worktree.next`, `worktree.prev`, `worktree.create`, `session.goto`, `panel.search`, `sidebar.focus`, `agents.focus`, `sidebar.toggle`, `files.toggle`, `change.next`, `change.prev`, `edit.copy`, `edit.paste`, `edit.find`, `terminal.clear`, `agent.next_blocked`, `window.full_screen`, `scroll.page_up`, `scroll.page_down`, `scroll.top`, `scroll.bottom`, `zoom.in`, `zoom.out` and `zoom.reset`; the palette actions without a key (`project.add`, `tab.rename`, `scroll.prompt_prev`, `config.reload`, …) can be given one the same way. A chord other than `Ctrl+Shift+<key>`, `Ctrl+Tab`, `Ctrl+Shift+Tab`, a zoom key or `Ctrl+V` is ignored with a warning in `app.log` and the action keeps its key, because those chords belong to the terminal. `Ctrl+Shift+2` types `Ctrl+@` (NUL) with the old key encoding; it is taken by `New Claude Code tab`, so rebind `tab.new_claude` if you need it.

### Your own programs in the `+` menu

The settings under Programs, or `[[programs]]` entries in `config.toml`, add programs to the menu of `+` (`Ctrl+Shift+T`) and to the palette, below the built-in ones, for example lazygit or an agent zookeepr does not know:

```toml
[[programs]]
name = "lazygit"
command = "lazygit"
icon = "md-git"
color = "teal"

[[programs]]
name = "Dev server"
command = ["npm", "run", "dev"]
```

An agent can do it too when you ask for it (`zookeepr program add lazygit -- lazygit`); zookeepr shows you what it changed.

For a shortcut, search for the program's name in the settings under Keyboard shortcuts, or put `"program.lazygit" = "Ctrl+Shift+6"` into the `[keys]` table that the file already has.

`icon` and `color` are what the menu and the program's tabs show; leave them out for the usual sign. An icon is a glyph (`md-git`, `U+F02A2`) or the full path of a `.png` or `.svg`, a colour a name such as `teal` or `#7fb4ca`.

The command is a list, or a line that is split at spaces (quotes keep a part together). No shell reads it; for pipes or variables use one, such as `["sh", "-c", "…"]`. It runs in the current worktree of the environment you are in, and where the program is not installed, zookeepr says so. After a restart such a tab comes back as a shell, like any other command.

## Quit semantics

Closing zookeepr's window ends nothing. **Quit zookeepr** and `zookeepr core stop` stop your terminals, and both bring them back at the next start.

| You do | The app | Terminals on this computer |
|---|---|---|
| Close the window (✕, `Alt+F4`) | stays in the tray | keep running |
| Close the window where there is no tray | exits | keep running |
| Update zookeepr | restarts | keep running |
| The app crashes, or you end it in the Task Manager | is gone | keep running |
| Tray › **Open zookeepr**, or start the app again | opens | are as they were |
| Tray › **Quit zookeepr (stops terminals)**, also in the palette | exits | stop; they come back at the next start, as after a restart of the PC (see below) |
| `zookeepr core stop` | stays, and shows them as stopped with **Start again** | the same |
| `zookeepr core stop --no-resume` | the same | stop, and do **not** come back by themselves |

Quit asks first when something would be lost: an agent in the middle of its work, an agent that does not come back by itself, a program that runs in a terminal, or one that you left running outside its tab (see below). The question offers **Quit, keep them running** too. What runs on your servers always goes on; to stop it, run `zookeepr core stop --force` in a terminal there.

Programs that end by themselves are never restarted. Closing a *tab* ends its terminal and asks first when a program runs in it, also in the background.

**What you start with `nohup`, `setsid` or `tmux`** outlives its tab on Linux, in WSL and on servers. Node programs do not keep `nohup` and end with the tab: start them with `setsid` or `tmux`. What outlives its tab also goes on when you close the window or your last tab. Where systemd runs for your user, as on most Linux systems and in new WSL distros, Quit and `zookeepr core stop` end it: Quit asks first, and `core stop` names it in its answer. Without systemd it goes on after them too; in WSL only until Windows stops the distro, which zookeepr does not prevent once your last tab there and the window are closed. On Windows it ends with its tab, like everything else that was started there.

The tray menu also names the agents that need you, longest waiting first; a click opens that tab. Below them are the counts of the others and each provider's tightest usage limit. The tray icon has a dot while an agent waits for you.

## Auto-resume

Terminals keep running when the core restarts, is upgraded or crashes: a small PTY holder process runs every terminal's program (a planned restart keeps the exact screen; after a crash the screen is rebuilt from the last 1 MB of output). After a reboot, a holder that died, **Quit zookeepr** or `zookeepr core stop`, the next start brings back what was running:

- **Shells** start again in the directory they were last in.
- **Agents** start again with the agent's own resume command and the session it had (`claude --resume`, `codex resume`, `omp --resume`, `pi --session`, `opencode --session`, `copilot --session-id`, in the worktree). Shells start first, then agents two at a time, most recently active first. Agents you started by hand in a tab come back too, once they are set up: zookeepr asks "Set up your agents?" at the first start and adds a small session hook to each agent's own config (Claude Code and Codex `SessionStart` hooks, an omp and Pi extension, an OpenCode plugin, a file in Copilot's `hooks` folder) and the skill below. **Open agents page** in the palette shows it per environment and removes it again; `harness_hooks = false` under `[resume]` allows no hooks at all. The resume command always comes from zookeepr's built-in table, never from a terminal or a repository.
- **Other commands** come back as a fresh shell that says the command ended; they are not run again.
- Programs that exited, agents you ended, tabs you closed and everything stopped by `zookeepr core stop --no-resume` or an uninstall do not resume.

The screen contents and scrollback are not saved: a resumed terminal is new, and an agent redraws its own history.

A resume that fails (the program exits with an error within 10 seconds) is retried five times with growing delays, then the tab shows **Could not resume**. If the core itself crashed three times within five minutes, nothing resumes and a banner says **Core crashed repeatedly** with **Resume all**.

After a reboot, zookeepr resumes your agents when you open it; on Windows it also starts the WSL distros that had live agents. **Settings › General › Start at login** does that in the tray as soon as you log in; it is off until you turn it on. Agents with a newer version wait for your answer first (a row in the tray menu); **Settings › Agents** turns that question off. Turn all resuming off with `enabled = false` under `[resume]`.

### When terminals will not survive: `persistence: "degraded"`

`zookeepr status` and the banner on an environment tell you when terminals there could be lost, with a reason. They resume on the next start either way, but until then:

- **A WSL distro without a keeper.** WSL stops a distro when its last window closes. The core keeps it running with a hidden helper process started through Windows interop. If interop is turned off (`[interop] enabled=false` in `/etc/wsl.conf`) or the helper is not connected, the banner says terminals in that distro will not survive closing WSL windows. Turn interop on, or keep a WSL window open.
- **A core started inside a job that kills its children.** When whatever started zookeepr (an editor, a terminal, a CI runner) ends the processes it started, it ends the core too. The banner says "Closing the program that started zookeepr interrupts your terminals. They resume on the next start." Start the app from the Start menu or launcher instead.
- **A server that ends your programs when you log out.** Most servers do not. If yours does, the banner says "Programs on *name* end when you disconnect." Click **Keep them running** to change that for your user on the server. If only an administrator may do it, zookeepr shows the command to run there once.
- **Windows ConPTY fallback.** If `conpty\conpty.dll` or `conpty\x64\OpenConsole.exe` is missing next to the app, Windows terminals run on the system's older console. They work, but agent status is unreliable and the tooltip says `Status degraded (inbox ConPTY)`. Reinstall to restore them.

## Agents

`zookeepr` is on `PATH` inside every terminal that zookeepr opens and, as a rule, in all your others. Try `zookeepr status`, `zookeepr terminal list`, `zookeepr agent spawn --help`, and `zookeepr skill`, which prints a guide an agent can read. Nothing is written into your agents' folders until you agree: **Open agents page** or **Set up all agents** in the palette, or `zookeepr skill install` for the skill alone.

**Settings › Agents** shows which agents have a newer version and updates them with their own updaters. One with open sessions is updated once they are idle, and they come back in the same tabs.

A notification with a sound appears when an agent that you are not looking at waits for you, fails or finishes; clicking it opens its tab. So does the end of a command you typed that ran longer than 30 seconds. zookeepr shows them itself, in the lower right corner. Under **Notifications** on the settings page choose whether it does, your system does, you only hear a sound, or nothing comes (`show` under `[notify]`: `"zookeepr"`, `"system"`, `"sound"`, `"off"`), and which of them come with which sound. GNOME on Wayland lets no program place such a window, so there GNOME shows them.

### Pictures in the terminal

Programs that use the kitty graphics protocol show their pictures in zookeepr: omp and Pi, `yazi`, `kitten icat`, `chafa --format kitty` and others. They stay in place while you scroll and zoom, and are still there after zookeepr restarts. There is nothing to set up.

<img src="docs/assets/picture.png" width="500" alt="A bar chart between the lines of an agent's text">

Four things to know:

- **tmux inside zookeepr** keeps pictures to itself: a program there leaves an empty place. For omp, put `set -g allow-passthrough on` in `~/.tmux.conf`. To get text instead, set `PI_FORCE_IMAGE_PROTOCOL=none` for omp or `PI_IMAGE_PROTOCOL=none` for Pi before you start it in tmux.
- **Another editor or terminal started from zookeepr** (`code .`): omp in it leaves empty places too, because it was told that its terminal shows pictures. Start it from elsewhere, or with `env -u PI_FORCE_IMAGE_PROTOCOL code .`.
- **`ssh` typed into a terminal:** omp and Pi on the other side do not know that zookeepr shows pictures and write text. Add the server to zookeepr instead, or set `PI_FORCE_IMAGE_PROTOCOL=kitty` and `PI_KITTY_PLACEHOLDERS=1` (omp) or `PI_IMAGE_PROTOCOL=kitty` (Pi) there.
- **Limits:** a picture has up to 32 MB and 40 million pixels, and a terminal keeps 32 MB of them; older ones go first and leave their place empty. Of an animation you see the first picture. Pictures a program names by a file are refused; it then sends them itself.

## Files and settings

| | Windows | Linux |
|---|---|---|
| `config.toml` | `%APPDATA%\zookeepr\` | `~/.config/zookeepr/` |
| State, logs (`app.log`, `core.log`) | `%LOCALAPPDATA%\zookeepr\` | `~/.local/state/zookeepr/` |

Inside a WSL distro the Linux locations apply. **Open logs folder** in the palette opens the logs. Settings and state locations are listed in full, with what is stored, in [`docs/security.md`](docs/security.md). Setting `ZOOKEEPR_HOME=<folder>` gives an app, its cores and the `zookeepr` command a separate instance with everything under that folder.

## Using Claude, Codex or Copilot usage

The rail can show each provider's usage. The core reads the credentials those tools already have in the environment's own home (`~/.claude`, `~/.codex`, GitHub Copilot's), never stores or refreshes them, and sends them only to the provider's own server. Switch each provider off with `enabled = false` under `[usage.claude]`, `[usage.codex]` or `[usage.copilot]`.

## More

- [`docs/security.md`](docs/security.md): who can reach your terminals, and what is on disk
- [`CHANGELOG.md`](CHANGELOG.md): what changed
- [`THIRD-PARTY-NOTICES`](THIRD-PARTY-NOTICES) and [`licenses/`](licenses/): bundled software and fonts
- [`docs/DECISIONS.md`](docs/DECISIONS.md), [`docs/PLAN.md`](docs/PLAN.md), [`docs/ROADMAP.md`](docs/ROADMAP.md): how it is designed and built; [`AGENTS.md`](AGENTS.md) for contributors

License: Apache-2.0 (see [`LICENSE`](LICENSE)). Some code is derived from Herdr (also Apache-2.0); see `THIRD-PARTY-NOTICES`.
