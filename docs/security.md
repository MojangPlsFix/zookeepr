# Security

What zookeepr protects, what it does not, and what it keeps on disk.

## Trust boundary: your user account

zookeepr trusts **everything that runs as you** and nobody else.

- **Access to the core's socket is full terminal control.** Anything that can connect to it can create terminals, type into any terminal, read any screen and run commands as you. There is no password, no token and no per-client permission; zookeepr never listens on TCP.
- **Agents are not isolated from one another.** Every agent runs as you inside a terminal that has the socket's address in its environment (`ZOOKEEPR_SOCKET`), so one agent can read or drive another agent's terminal, answer its permission prompts, or start new terminals. The `zookeepr` command and the agent guide say agents should not do this to terminals they did not create, but nothing enforces it. Do not run an agent you do not trust next to ones holding secrets.
- **Client roles are not security.** The `client` name a connection gives in its handshake (`app`, `cli`, `keepalive`, `reporter`, …) only tells the core whether to count the connection when deciding to exit after 60 idle seconds. Any local client can claim any role.
- **Other users are refused.** On Linux, a connection whose peer user id (`SO_PEERCRED`) is not yours is closed, and the socket's folder must be owned by you with mode `0700`. On Windows, the folder is created with a user-only ACL and the socket file's ACL is checked as well. Root and Administrators can still read anything of yours; that is outside this model.
- **Sandboxes.** An agent whose sandbox forbids connecting to the socket gets `sandbox_denied` from the `zookeepr` command and nothing is started for it. Letting it through (escalating permissions) gives it everything above.

## Elevated processes

On Windows the core refuses to run elevated (as Administrator). A core run that way would hand an elevated shell to every process of your normal account that can reach the socket. Setting `ZOOKEEPR_ALLOW_ELEVATED=1` overrides the refusal; only do that deliberately.

## Where things live

| What | Linux (and inside WSL) | Windows |
|---|---|---|
| Socket `core.sock` | `$ZOOKEEPR_SOCKET`, else `$XDG_RUNTIME_DIR/zookeepr/` if that folder is yours with mode `0700` and not under `/mnt/wslg` (WSLg shares it between distros), else `~/.local/state/zookeepr/run/` (checked the same way) | `%LOCALAPPDATA%\zookeepr\run\` |
| State: `workspace.json`, `core.json`, `usage.json`, `agent-versions.json`, `setup.json`, `ui.json`, `errors.json`, `app-errors.json`, `envs\`, locks, logs | `$XDG_STATE_HOME/zookeepr/` (`~/.local/state/zookeepr/`) | `%LOCALAPPDATA%\zookeepr\` |
| Settings `config.toml` | `$XDG_CONFIG_HOME/zookeepr/` (`~/.config/zookeepr/`) | `%APPDATA%\zookeepr\` |
| Core programs `core/<version>-<hash>/` | `$XDG_DATA_HOME/zookeepr/` (`~/.local/share/zookeepr/`) | `%LOCALAPPDATA%\zookeepr\` |
| Agent setup, only after you agree: the skill | `~/.claude/skills/zookeepr/`, `~/.agents/skills/zookeepr/` | the same under `%USERPROFILE%` |
| Agent setup, only after you agree: the session hook | an entry in `~/.claude/settings.json`, in `~/.codex/hooks.json` and `config.toml`, a file `zookeepr-session.ts` in the `extensions` folder of omp and Pi (or where `CLAUDE_CONFIG_DIR`, `CODEX_HOME` and the like point) | the same under `%USERPROFILE%` |

With `ZOOKEEPR_HOME=<folder>` everything moves under that folder. A WSL distro keeps its own copies of the Linux rows; the Windows app only writes a cached copy of each distro's project list (`envs\wsl-*.json`).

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
- for each terminal: its kind (shell, agent or command) and, for an agent, the harness and the session id zookeepr generated for it; **the command line it was started with** (the program and its arguments, which include a prompt you gave an agent at start, so keep secrets out of prompts); start and last working directory; a title you set; size; state; the process id and start time used to check that an old process is gone; and the agent's status, including the one-line `msg` the agent reports (for example `approve Bash: cargo test`);
- `core.json` holds start times, the boot id, crash counts and a few settings; `ui.json` holds window size, panel layout, selections and zoom.

**Never written:** screen contents, scrollback, the text you type, terminal environment variables, and provider credentials or tokens. Scrollback (10,000 lines or 8 MiB per terminal by default) lives in the core's memory and goes away with it. After a restart, a resumed terminal starts fresh.

Files are replaced atomically (temp file, sync, rename), with a `.bak` of the previous version for `workspace.json` and `core.json`. They are readable by your user like the rest of your profile; zookeepr does not encrypt them.

## Credentials and tokens

- Usage display reads the sign-in files that Claude Code, Codex and GitHub Copilot already keep in the environment's home. The core never refreshes, stores or logs a token; error messages leave the value out.
- A credential goes only to that provider's own, built-in host, with redirects turned off and an honest `User-Agent: zookeepr/<version>`. Turn a provider off with `enabled = false` under its `[usage.*]` table.
- A core started under `ZOOKEEPR_HOME` (a test or development instance) reads no real credentials and makes no outbound call unless started with `ZOOKEEPR_ALLOW_NETWORK=1`.
- With the Claude statusline option on (`[usage.claude] statusline = true`), zookeepr adds a `--settings` argument to the Claude Code command line it starts so that Claude's own usage figures reach the core; it chains whatever statusline you configured.
- zookeepr never runs a command taken from a repository. The command used to resume an agent comes from a table built into the program, never from a project file, a terminal's output or a record's text; the only value read from an agent's output for this is a validated session id.

## Clipboard

A program in a terminal cannot read or write your clipboard: OSC 52 clipboard writes and reads are switched off in this version. Copy and paste go through `Ctrl+Shift+C` / `Ctrl+Shift+V` only.

## Network

Besides the usage requests above, the app and core make two kinds of network connections of their own. There is no telemetry.

**The check for a newer zookeepr.** At its start and then every 24 hours the app asks `api.github.com` for zookeepr's public release list, with `User-Agent: zookeepr/<version>` and nothing else: no account, no id, nothing about your machine or projects. GitHub sees your IP address, as with any visit. `[app] check_updates = false` in `config.toml` turns it off. An instance with its own `ZOOKEEPR_HOME` never asks, unless `ZOOKEEPR_UPDATE_URL` names a server.

**Update now** downloads the release from `github.com`, checks every file against the release's `SHA256SUMS`, and runs the release's own installer as you, never elevated. Nothing is downloaded or installed without that click. What this does and does not protect:

- `SHA256SUMS` comes from the same release as the files. It catches a damaged or incomplete download. It does **not** catch a release published by someone who took over the GitHub account: an update trusts that account, exactly as the first install did. Releases are not signed yet.
- The connection is HTTPS, checked against your system's certificates.
- `ZOOKEEPR_UPDATE_URL` makes the app look at, download and install from another server, plain HTTP included. Any program running as you could set it, and could as well replace zookeepr's files itself; do not set it for normal use.

**The version check of your installed agents.** While an app shows an environment, or when you run `zookeepr agent update`, its core asks each installed agent's publisher (`downloads.claude.ai`, `releases.openai.com`, `pi.dev` or `registry.npmjs.org`) for the newest version, at most once a day (after a failed request again after an hour at the earliest). The request is a plain `GET` of a public address with `User-Agent: zookeepr/<version>`: no account, token or installed version. Which address is asked depends only on how the agent was installed (npm or not) and its release channel. `[agents] check_updates = false` in `config.toml` turns it off. There is no telemetry and no check for zookeepr's own updates.

`zookeepr agent update <agent>` runs that agent's own updater (`claude update`, `codex update`, `omp update`, `pi update`) as you, with your login environment; what it downloads and installs is the agent's maker's business. zookeepr never replaces an agent's files itself, never uses `sudo`, and shows the command instead for an install that belongs to root or a package manager. Any program running as you can start such an update, as it could run the updater itself. After a restart zookeepr offers to run it before your sessions come back, and with `[agents] update_before_resume = "always"` it runs it then without asking; `"never"` turns that off. The last lines of a failed updater are shown with tokens, passwords and address credentials removed; the removal goes by names and known forms, so look before you share them.

The Linux core is a static program and the app talks to the core over standard input and output, through `zookeepr core connect`. Under WSL the Windows app starts the Linux core with `wsl.exe` and copies it into the distro (`~/.local/share/zookeepr/core/…`) after checking its length and SHA-256.
