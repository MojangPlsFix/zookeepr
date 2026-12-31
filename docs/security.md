# Security

What zookeepr protects, what it does not, and what it keeps on disk.

## Trust boundary: your user account

zookeepr trusts **everything that runs as you** and nobody else.

- **Access to the core's socket is full terminal control.** Anything that can connect to it can create terminals, type into any terminal, read any screen and run commands as you. There is no password, no token and no per-client permission; zookeepr never listens on TCP.
- **Agents are not isolated from one another.** Every agent runs as you inside a terminal that has the socket's address in its environment (`ZOOKEEPR_SOCKET`), so one agent can read or drive another agent's terminal, answer its permission prompts, or start new terminals. The `zookeepr` command and the agent guide say agents should not do this to terminals they did not create, but nothing enforces it. Do not run an agent you do not trust next to ones holding secrets.
- **Client roles are not security.** The `client` name a connection gives in its handshake (`app`, `cli`, `keepalive`, `reporter`, …) only tells the core whether to count the connection when deciding to exit after 60 idle seconds. Any local client can claim any role.
- **Other users are refused.** On Linux, a connection whose peer user id (`SO_PEERCRED`) is not yours is closed, and the socket's folder must be owned by you with mode `0700`. On Windows, the folder is created with a user-only ACL and the socket file's ACL is checked as well. Root and Administrators can still read anything of yours; that is outside this model.
- **Agents and your environments.** An agent on this computer can list the environments of the window, add, change, connect and remove servers, and hide and move environments (`zookeepr env`), as it could by editing `config.toml`. It cannot put zookeepr into a WSL distro: only you add one, and one that an agent took out of the list comes back only by you. It answers no question for you: passwords, passphrases, codes, a new or changed fingerprint and the change that keeps programs running after a logout stay yours, and what it starts lets `ssh` ask nothing. The window tells you when a command added or removed a server or changed its address, and keeps each such line until you dismiss it or quit zookeepr. The terminal it names is what the command says of itself, and a command can say something else: do not rely on it. What counts is the address in the question when you sign in. Look at it before you answer.
- **Agents and your settings.** An agent on this computer can read the settings and change some (`zookeepr config`): looks, amounts, shortcuts. It can change your own programs (`zookeepr program`), starting none. Refused is what starts programs, uses a login, goes to the internet or answers a question for you. The window tells you every change with the old value, until you dismiss it. This is no wall: any program of yours can edit `config.toml`.
- **Sandboxes.** An agent whose sandbox forbids connecting to the socket gets `sandbox_denied` from the `zookeepr` command and nothing is started for it. Letting it through (escalating permissions) gives it everything above.

## Servers over SSH

A WSL distro belongs to you like the rest of the computer. A server may be shared, or somebody may have taken it over. So zookeepr trusts a server less than a distro, by one rule: **what a server sends is shown, and decides nothing on this computer.** The other direction has no such rule: whoever controls a server controls the terminals and agents that run on it, and sees what you type into them.

**Who is meant.** A server that sends whatever it likes over the connection (taken over, or a changed core); somebody between you and the server; another user of the server; another user of your computer. Not meant: programs that run as you on your own computer, and root on the server, who can read everything there. A server's terminals are drawn by the same code as every other terminal, so a fault in that code would be open to a server as it is to any program you run.

**What a server could try, and what stops it.** The numbers are the criteria in `docs/acceptance/`.

| Attempt | What happens | Criterion |
|---|---|---|
| Send a path that is a program, or a network share that asks for your Windows sign-in | No path of a server is opened or loaded here: not in the file manager, not as an icon: a picture there comes over the connection, at most 6 MiB and 64 of them | AC-ENV-25, AC-SSH-33, AC-SSH-60 |
| Bring its terminal to the front while you type a password in another environment | It gets a mark. While you have that server selected and nothing is open over its terminal, a program there can change the tab and raise the window, also from the tray and over another program, once in 30 s | AC-SSH-34 |
| Claim to be another environment, or use the id of a terminal that you have elsewhere | The connection says what belongs to whom, never the server. An id that is in use already is not shown | AC-ENV-24, AC-SSH-36 |
| Send without end, or thousands of notifications | What waits is limited and the server has to wait. Notifications are limited per server, and each names it | AC-SSH-35, AC-SSH-37, AC-SSH-38 |
| Write a link or a title that looks like something else | As for every terminal: control characters are removed, only `http(s)` links open, on `Ctrl`+click, and a link that reads differently shows its address first | |
| Lead you to a page on your own `localhost` | No defence, only against confusion: a link that says `localhost`, `127.*`, `0.0.0.0` or `[::1]` does not open, and the text says where the address is. Other spellings, names that lead there and pages that redirect do open, as in every browser | AC-SSH-59 |
| Read your clipboard | Programs in a terminal cannot (see [Clipboard](#clipboard)) | AC-SEC-10 |
| Replace your clipboard | It can, as any program in a terminal can: at most 1 MiB of text at a time, to the app in use, and `clipboard_write = false` stops it (see [Clipboard](#clipboard)) | AC-SEC-10 |
| Ask the window about your other machines, or change its list or your settings (`zookeepr env`, `zookeepr config`) | Refused as a whole, by the connection it came over | AC-SSH-74 |
| Say that it runs Windows, or stop saying so | It gets the script for that system, which fails on another one. Whoever speaks before the sign-in (a jump host, somebody in between) can only make the connection fail. Its paths stay its own, whatever they look like (`C:\…`, `\\host\share`): none is opened here, and it completes drive paths and `~` only | AC-SSH-92, AC-SSH-97 |
| Say that it was started over the network, or that you are an administrator there | You read a sentence about it. `Restart it here` exists only for this computer's own core, and only your click uses it | AC-SSH-100, AC-SSH-102 |
| Speak to an agent on this computer | What `zookeepr env` tells an agent about a server holds no word that the server may have written | AC-CLI-48 |
| Learn about this computer | It gets none of the app's kept errors and none of your `[shell]` paths | AC-ERR-07, AC-SSH-45 |
| Use your keys to go on to other machines | Your SSH agent is never forwarded and no port is, also where your SSH config asks for it. Kerberos tickets are, where your config sets `GSSAPIDelegateCredentials yes`: homes on some servers need them | AC-SSH-18 |
| Ask for a passphrase in the name of `ssh` | Only `ssh`'s own question about a key file is shown as one. Everything else reads "*name* asks:". An `ssh` older than 8.5, which does not mark a server's question, is not used | AC-SSH-20, AC-SSH-30 |
| Write what looks like a message of `ssh`, or name a command for you to run | A message of the connection is shown as one of the connection to *name*. What the window says of your SSH config, and the commands it offers to copy, come from this computer (`ssh -G`) and never from the server. A server can still claim that its identity has changed; the command then forgets only the key of that server | AC-SSH-22, AC-SSH-29, AC-SSH-55 |

**The connection.** The system's own `ssh` makes it, with your keys, agent, config and known hosts. zookeepr itself listens nowhere, on the server or on this computer. Only the setup for a Windows PC, which you start yourself, turns on Windows' own SSH server (see [A Windows PC as a server](#a-windows-pc-as-a-server)).

- An unknown server is accepted only by you, after you see its fingerprint. A server whose key has changed cannot be accepted in the window at all: remove the old key with `ssh-keygen -R` once you know why it changed (AC-SSH-28, AC-SSH-29).
- A password, passphrase or second factor goes from the window to `ssh` once. zookeepr does not keep it, log it or offer it again (AC-SSH-27, AC-SSH-32). On the way it passes a socket that only your user can open, with a token for this one connection (AC-SSH-31).
- zookeepr asks only after you click. A connection that it makes by itself fails instead of asking (AC-SSH-21).
- What zookeepr sends to a server runs only when it arrived whole, on Windows too. When you remove zookeepr there, it deletes its own folders. On Linux, of a folder that a link or an XDG variable of yours leads to, only the files that have a name of zookeepr's go (AC-SSH-84, AC-SSH-85); `install.sh --purge` and `install.ps1 -Purge` keep to the same rules. On Windows it deletes `%LOCALAPPDATA%\zookeepr` and nothing beside it, and nothing at all where that folder is a link, where zookeepr was installed with its installer, or where `ZOOKEEPR_HOME` is set (AC-SSH-98). A zookeepr that you run there from an unzipped folder does not count as installed: its core stops and its list of projects goes too.
- An address can never be read as an option of `ssh`, which could start a program here (AC-SSH-19).

**What a server learns.** The app's version, the size and colours of the terminals, the settings of `[resume]`, `[agents]`, `[usage]` and `[shell_integration]`, your own variables that apply there (those for all terminals, and those of its projects and worktrees; its core keeps them as plain text in `core.json`), the limits of the scrollback, everything you type, paste or drop into its terminals with the names of the files, and, as with every use of `ssh`, your public keys, your address and what your own config sends (`SendEnv`). Logins of agents and providers are not copied: an agent on a server uses its own login there, and its usage is read there. Of what you do in zookeepr it learns what its own part of the window shows: while it is selected, whether the window has the focus and which of its tabs is in front. A program there that asks to be shown, or shows a file or the changes, is answered the same whatever you do, so it cannot tell when you type or what you have open.

**On the server** the core is the same as in a distro: it listens on a socket that only your user there can open, and installs itself in your home without root, for the first time only after your yes (AC-SSH-104): in `~/.local/share/zookeepr`, with a link `~/.local/bin/zookeepr` where nothing has that name (AC-SSH-103). It changes no file of your shell. Another user of the server can do as little as another user of this computer: neither reach the core nor read its files (AC-SEC-02, AC-SEC-03, AC-SEC-19).

**As root.** You can sign in as root; the core does not refuse it, as many home servers have no other user. The agents there can then change everything on that server, and the window says so once. A user of its own is the better choice.

### A Windows PC as a server

**What a connection does there.** `ssh` starts Windows PowerShell as you, without your profile and with `-ExecutionPolicy Bypass`, and sends it a script each time. The script writes only in `%LOCALAPPDATA%\zookeepr`: the program (`zookeepr.exe` and three files) in `core\<version>-<hash>`. Before every start it checks the length and SHA-256 of each file against what your app has, refuses a folder with anything else beside the program (but the core's own `shell`, which only terminals read), and keeps the files from being changed while they run (AC-SSH-102). It never starts another program: where a newer version lies there, the checked one starts that version's core.

**One core for both sides.** A sign-in over SSH joins the core that runs at that PC's desktop, and the app at the desktop joins one that was started from outside (AC-SSH-99). So what you open from outside is seen and can be typed into at that PC, by you. Only your Windows user can join: the core's folder and socket carry rights for you alone. An administrator of that PC can read everything of yours, as on any Windows. Signing out at that PC ends a core that was started at its desktop, with its terminals. A core that a sign-in over the network started cannot use the logins that Windows keeps (git's credential manager, `gh`). The window says so, and at that PC `Restart it here` starts it again at the desktop, after asking about what does not come back (AC-SSH-100).

**Administrators.** Windows gives an administrator who signs in over SSH all rights at once, without its question. The core gives them up: it, its terminals and your agents run as after a "No" to that question, whatever `ZOOKEEPR_ALLOW_ELEVATED` says (AC-SSH-94). So an agent does not get administrator rights by accident.

**This is no wall.** The script and the program that carries the connection do run with the rights of the sign-in, out of a folder that your normal programs can write, and the sign-in itself reads settings of your account that they can change. The checks above close the simple ways: a changed program, a library put beside it, a made-up newer version. They do not stop a program that runs as you on that PC, means to get administrator rights and waits for the right moment of your next connection. **Where programs you do not trust run, sign in as a user who is no administrator.** The window says so once, when you add a PC as an administrator.

**The setup.** In the app for Windows, Settings › Environments offers two lines. Nothing happens without your click (AC-SSH-101).

- `Reach another Windows PC from here` puts a text on your clipboard, with your public key if `~/.ssh` has one. You paste it into PowerShell as administrator on the other PC. It installs Windows' own OpenSSH server where it is missing, starts it now and with every start of Windows, adds your key to `C:\ProgramData\ssh\administrators_authorized_keys` and gives that file to Administrators and SYSTEM alone. It changes no `sshd_config`, no user and no group.
- `Reach this PC from another one`, beside it, runs the same text here without a key, after Windows asked you for administrator rights. Where that question is switched off, the click is all it takes.

It ends with the fingerprint that your other computer shows when it first connects, so you can compare the two.

What this opens, and the text says so when it ends:

- **Port 22, for private networks.** Where the SSH server did not start with Windows before, the text limits Windows' own firewall rule (`OpenSSH-Server-In-TCP`) to networks that are set to private; some versions of Windows have it for all. Where it did, somebody set it up already, and the rule stays as it is.
- **Passwords.** Windows' SSH server takes them, so every account of that PC that has one can be tried from those networks.
- **Your key opens every administrator account of that PC**, not only yours.

To undo it: `Stop-Service sshd; Set-Service sshd -StartupType Disabled`, and take your key out of `administrators_authorized_keys`.

**Look before you press Enter there.** The text goes through your clipboard into an administrator's PowerShell. For a minute after you copied it, zookeepr lets no program in a terminal replace it; other programs on your computer still can. It begins with `# Lets your other computers connect to this Windows PC over SSH.`

## Elevated processes

On Windows the core refuses to run elevated (as Administrator). A core run that way would hand an elevated shell to every process of your normal account that can reach the socket. Setting `ZOOKEEPR_ALLOW_ELEVATED=1` overrides the refusal; only do that deliberately. Over SSH the core is never elevated, also for an administrator (see [A Windows PC as a server](#a-windows-pc-as-a-server)).

## Where things live

| What | Linux (and inside WSL) | Windows |
|---|---|---|
| Socket `core.sock` | `$ZOOKEEPR_SOCKET`, else `$XDG_RUNTIME_DIR/zookeepr/` if that folder is yours with mode `0700` and not under `/mnt/wslg` (WSLg shares it between distros), else `~/.local/state/zookeepr/run/` (checked the same way). In an SSH login the order of the last two is the other way round, because `$XDG_RUNTIME_DIR` is deleted at logout; not with linger, nor where the home is on a network drive. A core that runs stays where it is | `%LOCALAPPDATA%\zookeepr\run\` |
| State: `workspace.json`, `core.json`, `usage.json`, `agent-versions.json`, `setup.json`, `notes.json`, `tabs.json`, `clones.json`, `marks.json`, `ui.json`, `errors.json`, `app-errors.json`, `envs\`, locks, logs | `$XDG_STATE_HOME/zookeepr/` (`~/.local/state/zookeepr/`) | `%LOCALAPPDATA%\zookeepr\` |
| Settings `config.toml` | `$XDG_CONFIG_HOME/zookeepr/` (`~/.config/zookeepr/`) | `%APPDATA%\zookeepr\` |
| Core programs `core/<version>-<hash>/` | `$XDG_DATA_HOME/zookeepr/` (`~/.local/share/zookeepr/`) | `%LOCALAPPDATA%\zookeepr\` |
| Agent setup, only after you agree: the skill | `~/.claude/skills/zookeepr/`, `~/.agents/skills/zookeepr/` | the same under `%USERPROFILE%` |
| Agent setup, only after you agree: the session hook | an entry in `~/.claude/settings.json`, in `~/.codex/hooks.json` and `config.toml`, a file `zookeepr-session.ts` in the `extensions` folder of omp and Pi, a file `plugins/zookeepr-session/tui.js` and an entry in `tui.jsonc` in `~/.config/opencode`, a file `zookeepr-session.json` in `~/.copilot/hooks` (or where `CLAUDE_CONFIG_DIR`, `CODEX_HOME` and the like point) | the same under `%USERPROFILE%` |

With `ZOOKEEPR_HOME=<folder>` everything moves under that folder. A WSL distro keeps its own copies of the Linux rows; the Windows app only writes a cached copy of each distro's project list (`envs\wsl-*.json`), and one of each server's (`envs\ssh-*.json`). A Windows PC that you reach over SSH keeps the Windows rows in your profile there, in the folder that its own zookeepr uses too, so both see one state.

zookeepr writes into an agent's own config only after you agree: it asks once, and the `Agents` page shows per environment what is set up and removes it again. It changes only its own entries, never overwrites a skill you edited, and keeps your choice in `setup.json` (which agents are set up, nothing about them). The session hook runs `zookeepr agent report-session` inside zookeepr's terminals, which tells the core the id of the session; elsewhere it does nothing. `[resume] harness_hooks = false` lets no hook in at all.

Logs (`app.log`, `core.log`, 5 MiB with one rotation) hold events and errors, not terminal output. Check them before attaching one to a bug report: file paths and project names can appear in them.

## Errors and reports

zookeepr keeps its own errors and crashes in `errors.json` and `app-errors.json`: what went wrong, when, how often, and which build and system. **Nothing is sent by itself.** "Report on GitHub" opens a new issue in your browser with one error filled in; you read it, change it and send it with your own account, or close the page.

- The kept errors and the filled-in report leave out terminal content, prompts, arguments, tokens, account names and project names; your home folder is `~`. What git, an agent or another program wrote goes only to the log.
- `zookeepr errors` prints them, for you or an agent, with the log lines around each, cleaned the same way. `zookeepr errors --clear` or "Clear list" in the window empties the list; the log keeps its lines.
- The Windows app sends its own errors to the core of each connected WSL distro, so that an agent there sees them too.
- Reports other people wrote are untrusted text. An agent that works through them should only read, and run no command they contain.

## What is saved to disk

`workspace.json` is a **list of records**, written so that terminals can resume after a restart:

- projects (folder, name, alias, groups) and worktrees (path, alias, tab order);
- in `tabs.json`, the options an agent you typed was started with, and a note of each closed tab, so it can be opened again: the same record without status or process, and without a command line that held a prompt; by default the last 20, for at most 7 days (`[terminal] closed_tabs`, `closed_tab_days`; 0 tabs keeps none);
- for each terminal: its kind (shell, agent or command) and, for an agent, the harness and the session id zookeepr generated for it; **the command line it was started with** (the program and its arguments, which include a prompt you gave an agent at start, so keep secrets out of prompts); start and last working directory; a title you set; size; state; the process id and start time used to check that an old process is gone; and the agent's status, including the one-line `msg` the agent reports (for example `approve Bash: cargo test`);
- in `clones.json`, while a clone runs, the folders it uses and git's process id. Its address is not in it;
- in `marks.json`, the icons and colours you gave worktrees and tabs, which tabs are pinned, and for a tab the variables of yours that move an agent's folder (such as `CLAUDE_CONFIG_DIR`), as it was started with them;
- `core.json` holds start times, the boot id, crash counts and a few settings; `ui.json` holds window size, panel layout, selections and zoom.

**Your own variables are written as plain text**, secrets among them: in `config.toml`, and in the `core.json` of every core that was given them, on this computer and on every distro and server you connect. A core gets those for all terminals and those of the projects and worktrees in its environment. A `~` at the start of a value is your home on the computer where the terminal runs; the files keep what you typed. The settings show the value of a variable whose name says that it is a secret as `hidden` until you click into its field; a line of a pasted `.env` that was not understood is named by its number.

**Never written:** screen contents, scrollback, the text you type, the rest of a terminal's environment, and provider credentials or tokens of agents. Scrollback (10,000 lines or 8 MiB per terminal by default) lives in the core's memory and goes away with it. After a restart, a resumed terminal starts fresh.

Files are replaced atomically (temp file, sync, rename), with a `.bak` of the previous version for `workspace.json` and `core.json`. On Linux the folder is yours alone (mode `0700`), whatever the rest of your home allows, unless you named it yourself with `ZOOKEEPR_STATE_DIR` or made it a link; on Windows it is as private as the rest of your profile. zookeepr does not encrypt the files.

## Files and changes

- The Files and Changes views and `zookeepr files` / `zookeepr changes` read your worktrees as you. A link in a worktree is followed, also out of it: what it leads to is shown as that file or folder. Whoever can ask could read it anyway.
- Comparing and staging run git in the worktree. Hooks, external diff and text conversion programs do not run for it; the repository's `clean` filters do, as for any `git status`.
- `notes.json` holds the notes on changes: their text and the lines of your files they quote, until you remove them or the worktree is gone.

## Credentials and tokens

- Usage display reads the sign-in files that Claude Code, Codex and GitHub Copilot already keep in the environment's home. Copilot's CLI is started to tell the numbers itself, with its own sign-in. The core never refreshes, stores or logs a token; error messages leave the value out.
- A credential goes only to that provider's own, built-in host, with redirects turned off and an honest `User-Agent: zookeepr/<version>`. Turn a provider off with `enabled = false` under its `[usage.*]` table.
- A core started under `ZOOKEEPR_HOME` (a test or development instance) reads no real credentials and makes no outbound call unless started with `ZOOKEEPR_ALLOW_NETWORK=1`.
- With the Claude statusline option on (`[usage.claude] statusline = true`), zookeepr adds a `--settings` argument to the Claude Code command line it starts so that Claude's own usage figures reach the core; it chains whatever statusline you configured.
- zookeepr never runs a command taken from a repository. The command used to resume an agent comes from a table built into the program, never from a project file, a terminal's output or a record's text; the only value read from an agent's output for this is a validated session id.

## Clipboard

**A program in a terminal can put text on your clipboard** (OSC 52, so that "copy" in an agent, an editor or tmux works, over SSH too). **It can never read it:** a query is not answered.

**The risk:** whatever prints to a terminal can replace what you copied, without a sign: a program you run, a server you connect to, and also text that only is shown, such as a `cat` of a file somebody made for this, a log line or a commit message. If you then paste into a shell, a form or a chat, you paste its text, not yours. So look at what you paste before you press Enter in a shell; zookeepr asks before an unbracketed paste of several lines, and a bracketed paste does not run until you press Enter.

- Only text of 1 byte to 1 MiB, only to the system's clipboard: the other selections (`p`, `s`) are ignored, and so is an empty write.
- It works from background tabs too. The text goes to one app: the one whose window had the focus last.
- A replay after a restart of the core writes nothing.
- For a minute after you copied the setup for a Windows PC nothing is taken: an administrator runs that text next.
- **Settings**, `Programs may copy` (`[terminal] clipboard_write = false` in `config.toml`), switches it off. An agent cannot change this key with `zookeepr config`.

## Pictures in a terminal

What a terminal prints can come from anyone: a log, a README, a server. So a picture in it is handled as untrusted:

- **No file is opened for it.** The protocol lets a program name a file or shared memory instead of sending the picture; zookeepr refuses that, so no text in a terminal makes it read, show or delete a file of yours.
- **It is unpacked away from the window**, in the app on a background thread, only up to the size it says it has, and only if that is allowed: 32 MiB as sent, 10,000 pixels a side, 40 million pixels. What does not add up is not shown. The core never unpacks pictures.
- **Memory is limited** for one terminal and for all together, in the core (128 MiB) and in the app (32 MiB as sent, up to 48 MiB while many large ones load, and 96 MiB of pixels). Pictures that are still coming count too. A flood drops older pictures and costs nothing but its own: other terminals, and their programs at a restart of zookeepr, are not touched.
- **It stays in its terminal**: nothing is drawn outside the terminal's own area, and a program can neither name nor get the pictures of another terminal.
- Pictures are kept in memory only, like the scrollback, and sent nowhere.

## Markdown, SVG, diagrams and PDF in the file page

A README or a drawing in a repository can come from anyone too. Rendered, it can do no more than its text could:

- **Nothing is loaded from the internet**, so looking at a file tells nobody. A picture in the web is a link. A link opens by a click alone, a web address only with `Ctrl` and with the address shown before; any other scheme does nothing.
- **Pictures come from the worktree alone**: no `..` out of it, no absolute path, no share, no link on the disk that leads out (a core older than alpha 8 follows such a link).
- **An SVG is drawn in a process of its own** that ends after 8 s and has 1 GiB of memory. It reads no file and no address that the drawing names, only what is embedded in it. No script runs.
- **A Mermaid diagram is drawn there too**: the same process turns its text into an SVG and draws that. Links, clicks and scripts in it do nothing, and its `init` line changes neither fonts nor limits.
- **A PDF is drawn in such a process too**, one for each open file, with 10 s for a page. Nothing in it is run or followed: no script, no action, no link, no other file. A font that it names and does not bring is taken from this system.
- **Markdown is read on a background thread** with limits on size, nesting, blocks, cells and time. No script and no style of the file counts. Past a limit the page shows the code.

## Network

Besides the usage requests above, the app and core make three kinds of network connections of their own. There is no telemetry.

**The check for a newer zookeepr.** At its start, then every hour, and when you click **Check now** or an agent runs `zookeepr update check`, the app asks `github.com` which release is the latest, and `api.github.com` for zookeepr's public release list when that is one it does not know yet, both with `User-Agent: zookeepr/<version>` and nothing else: no account, no id, nothing about your machine or projects. GitHub sees your IP address, as with any visit. `[app] check_updates = false` in `config.toml` turns the checks at the start and every hour off; your click and an agent's `zookeepr update check` still ask. An instance with its own `ZOOKEEPR_HOME` never asks, unless `ZOOKEEPR_UPDATE_URL` names a server.

**Update now** downloads the release from `github.com`, checks every file against the release's `SHA256SUMS`, and runs the release's own installer as you, never elevated. Nothing is downloaded or installed without that click. What this does and does not protect:

- `SHA256SUMS` comes from the same release as the files. It catches a damaged or incomplete download. It does **not** catch a release published by someone who took over the GitHub account: an update trusts that account, exactly as the first install did. Releases are not signed yet.
- The connection is HTTPS, checked against your system's certificates.
- `ZOOKEEPR_UPDATE_URL` makes the app look at, download and install from another server, plain HTTP included. Any program running as you could set it, and could as well replace zookeepr's files itself; do not set it for normal use.

**The version check of your installed agents.** While an app shows an environment, or when you run `zookeepr agent update`, its core asks each installed agent's publisher (`downloads.claude.ai`, `releases.openai.com`, `pi.dev`, `opencode.ai`, `api.github.com` for Copilot, or `registry.npmjs.org`) for the newest version, at most once a day (after a failed request again after an hour at the earliest). The request is a plain `GET` of a public address with `User-Agent: zookeepr/<version>`: no account, token or installed version. Which address is asked depends only on how the agent was installed (npm or not), its release channel and, for OpenCode, its major version: version 1 is looked up at `registry.npmjs.org`, version 2 at OpenCode's own update service, `opencode.ai`. `[agents] check_updates = false` in `config.toml` turns it off.

`zookeepr agent update <agent>` runs that agent's own updater (`claude update`, `codex update`, `omp update`, `pi update`, `opencode upgrade`, which stays on the major version you have, `copilot update`) as you, with your login environment; what it downloads and installs is the agent's maker's business. zookeepr never replaces an agent's files itself, never uses `sudo`, and shows the command instead for an install that belongs to root or a package manager. Any program running as you can start such an update, as it could run the updater itself. After a restart zookeepr offers to run it before your sessions come back, and with `[agents] update_before_resume = "always"` it runs it then without asking; `"never"` turns that off. The last lines of a failed updater are shown with tokens, passwords and address credentials removed; the removal goes by names and known forms, so look before you share them.

**Servers over SSH.** For each server you add, the app runs the system's `ssh` to the address you typed, at its start and again after a lost connection (see [Servers over SSH](#servers-over-ssh)). zookeepr opens no port on either side; the setup for a Windows PC turns on Windows' SSH server, which listens on port 22.

The Linux core is a static program and the app talks to the core over standard input and output, through `zookeepr core connect`. Under WSL the Windows app starts the Linux core with `wsl.exe` and copies it into the distro (`~/.local/share/zookeepr/core/…`) after checking its length and SHA-256; on a server it does the same through the one `ssh` connection: one file, or four for a server that runs Windows.
