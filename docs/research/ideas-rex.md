# Rex (Superlogical): what zookeepr could take

Read on 2026-12-26: the Rex docs, changelog and public pages, plus unofficial third-party descriptions (marked
**[unofficial]**). Rex was not installed or run; its source is closed. Facts about Rex carry a link. **[inferred]** =
my conclusion, not a documented statement. "Ours" = zookeepr 0.1.0-alpha.6 and its repository docs.

Effort: **S** = hours, **M** = a day or two, **L** = more. Verdict: **take / maybe / no**.

## 1. Summary

- Rex is a server that owns terminals and sessions, with Mac, Windows (alpha/beta), iOS and command-line clients,
  and libghostty-vt as its terminal engine ([what is Rex][whatis]). Its strengths: a documented, self-describing API;
  remote access in many forms; scripting in Lua; an open way for any program to report status and how to resume.
- zookeepr is ahead on keeping programs alive (a Rex server restart ends every program; our PTY holder does not) and
  on driving agents from the command line.
- Rex is ahead on: typing keys into and waiting on **any** terminal, keeping an agent's launch flags on resume,
  clipboard writes from programs, and using a remote machine's `localhost` links and files.
- Best five, in order:
  1. Send keys to a terminal (Ctrl+C, Esc, arrows) from the CLI: **S**, take.
  2. `terminal wait` for any terminal: **S–M**, take.
  3. Resume hand-started agents with the flags and config folder they were started with: **M**, take.
  4. Let programs write (never read) the clipboard: **S**, take; changes a current decision.
  5. Make a server's `localhost` link work by forwarding that one port on click: **M**, maybe; changes a current
     decision.
- Close and quit: closing or quitting a Rex app leaves the server and its programs running; only a server stop,
  restart, upgrade or reboot ends programs, and then only those with a resume rule come back (section 5).

## 2. Technical ideas

### 2.1 Persistence and moving sessions

| Idea | How Rex does it | Ours today | Gain for the user | Effort, difficulty | Verdict |
|---|---|---|---|---|---|
| Keep launch flags and config folder on resume | [Resume rules][rules]: per flag keep, drop or refuse; built-in rules for 7 agents keep variables such as `CLAUDE_CONFIG_DIR`, `CODEX_HOME` | Spawned agents keep their `--` arguments. Hand-typed ones resume with our built-in command only; flags and a hand-exported config folder are lost [inferred from code] | The agent comes back as it was: model, mode, account | M: read the running agent's command line (harder on Windows); a per-agent allow list | **take** (#3) |
| Declared programs start again after a reboot | A rule with `detect = true` saves any foreground program (`ssh`, `npm run dev`) and starts it again; `run` sets what to start ([rules][rules]) | Programs that report through OSC 7577 and our 5 agents come back; other commands become a fresh shell | Dev servers, log tails, ssh sessions return without the program knowing about us | S–M: an opt-in list in our config (`[[programs]]`); never from a repository | **take** |
| Same executable file on resume | Rex records the file the name found at first start and restarts that one; refuses a program found inside its own folder ([session restore][restore]) | Program looked up again in the login environment [inferred] | A changed `PATH` or a project's file cannot replace the agent | S | maybe |
| Show what will come back, and why not | `program_resume_records` lists records with `untrusted_reason` (`no_rule`, `flag_not_listed`, ...) ([session restore][restore], [API][api]) | Not shown | Debugging "why did this not resume" | S: a field in `terminal list` | maybe |
| Agents return after a server reboot without a client | `rex server install`: a system unit with linger, a Windows service or a sign-in entry ([server modes][modes], [Windows][winrun]) | Decided against: a server's agents wait until zookeepr connects | Unattended servers carry on | M: linger plus unit; agents then work with nobody watching | maybe (revisit) |
| Screen and history across a reboot | Client restart: full history. Server restart: the docs promise sessions, not history; changelog lines on "disk-snapshotted" terminals suggest contents now return [inferred] ([changelog][log]) | Never written to disk (deferred: "saved screens") | Read what happened before the reboot | M: privacy, disk writes, a purge | maybe (opt-in only) |

### 2.2 Protocol

| Idea | How Rex does it | Ours today | Gain | Effort, difficulty | Verdict |
|---|---|---|---|---|---|
| Attach by exact engine snapshot | The data stream sends a libghostty binary snapshot, then raw bytes; resize and theme arrive in the same stream as sequences marked with a per-stream secret so programs cannot fake them ([protocol][omarex] [unofficial]) | A VT repaint rebuilt from the screen; prompt marks are lost, so prompt jumps reach only prompts since the last attach; a recovery repaint has no history | Reattach and update keep everything; screen shows first, history loads after | M–L: our bindings already have encode and decode; pictures and the app mirror must fit | maybe |
| Resume a dropped stream by byte count | 60 s window: the client sends how many bytes it got, the server continues ([changelog][log], [protocol][omarex] [unofficial]) | Reconnect and repaint | Less data after short drops on slow links | L for little: our attach paint is already fast (p95 13 ms local) | no |
| Compress remote terminal data | Compressed for `ssh://` and Tailscale hosts ([changelog][log]) | `ssh` compresses only if the user's config says so [inferred] | Less lag and data on slow links to servers | S: `-o Compression=yes` or a setting; measure first | maybe |
| Old and new versions talk | An API revision range; the server translates for older clients, so no restart is forced ([API][api]) | Exact protocol match; terminals survive the core restart; a second computer on a server must be updated too | Fewer "update this computer" blocks | L, permanent upkeep | no for now |
| Event numbering and idempotent creates | Events carry a gapless `seq`; create calls take an `idempotency_key` ([API][api]) | Not in the CLI | An agent can retry `agent spawn` without starting two | S | maybe |
| Self-describing API | `rex api list / describe / call`, JSON Schemas, `/llms.txt` ([server API][serverapi]) | CLI plus printed guide; the wire is private | Little: our CLI covers it | M | no |

### 2.3 Remote and reconnect

| Idea | How Rex does it | Ours today | Gain | Effort, difficulty | Verdict |
|---|---|---|---|---|---|
| Server `localhost` links work | Click: Rex forwards the port and opens the browser; sign-in callbacks are forwarded too; the TCP bytes travel inside its own protocol ([CLI reference][cliref], [changelog][log]) | The link does not open, by decision: no port is forwarded | Dev servers and agent logins on a server work from the PC | M: a tunnel stream over our existing connection; loopback only, on click | **maybe** (#5) |
| Programs on a server open things on the PC | `BROWSER=rex-open`, `rex open URL\|FILE` ([CLI reference][cliref]) | None | `gh auth login`, docs, images open locally | M, with the row above; a server acting on the PC conflicts with our trust rule | maybe (click to confirm) |
| Download a file from a server | Ctrl/Cmd-click a file link; `rex cp` both ways ([CLI reference][cliref]) | Upload by drop only | Get a report or screenshot out without scp | M: size limit, never open what arrives | maybe |
| Listening ports of a terminal | `ports` method and `ports_changed` event ([events][events], [Lua reference][luaref]) | None | See which tab serves which port; pairs with forwarding | M: per platform; avoid polling | maybe |
| SSH agent forwarding | `rex forward ssh-agent` ([CLI reference][cliref]) | Never forwarded, by design | `git push` from a server with the PC's keys | S | no (a taken-over server could use the keys) |
| Share one SSH login | Several connections to a host share one login ([changelog][log]) | One connection, `ControlMaster=no` | None today | - | no |

### 2.4 Terminal engine, speed, rendering

| Idea | How Rex does it | Ours today | Gain | Effort, difficulty | Verdict |
|---|---|---|---|---|---|
| Compress idle scrollback | Idle terminals are parked and "disk-snapshotted" ([changelog][log]); an unofficial client calls `ghostty_terminal_compress` ([protocol][omarex]) | libghostty offers it and our bindings have it; we do not call it. About 9 MB private memory for one full terminal (our perf report) | Less memory with many agents | S: call when a terminal is detached or quiet, without adding an idle timer; measure | **take** (measure first) |
| Own control group per terminal | On Linux with systemd each terminal has its own cgroup, so `systemd-oomd` stops only the greedy one ([changelog][log]) | One unit for the PTY holder (`OOMPolicy=continue` already set). A group-wide kill would take every terminal [inferred] | One runaway build does not end all agents on a server | M: a scope per terminal, keeping our cleanup | maybe |
| Fewer threads for quiet terminals | Idle PTYs share one `epoll` loop ([changelog][log]) | One reader thread per PTY (decided) | Small memory saving | M | no |
| Idle terminals written to disk | [changelog][log] | Screens never touch the disk | Memory | L | no |
| Lock-free render update, raw row cells, only dirty rows | Used by the unofficial client against the same library ([protocol][omarex]) | We already use `begin_update` | Little; compare `CELLS_RAW` if profiling shows cell reads | S | no action |
| Test by simulation and fuzzing | Antithesis and fuzz tests ([changelog][log]) | Unit, integration, E2E, mutation | Finds crashes in parser and protocol | M for fuzzing the frame parser | maybe |

### 2.5 Agent status and control

| Idea | How Rex does it | Ours today | Gain | Effort, difficulty | Verdict |
|---|---|---|---|---|---|
| Child records for sub-agents | OSC 7501 ids like `root/child`, up to 256; shown in hover cards; only the main status notifies ([protocol][status]) | Root records only (decided) | See what sub-agents do or wait for | M | maybe |
| Progress and kind of block | `progress` 0–100 and `permission / question / auth` are shown ([protocol][status]) | Parsed; not shown in the app [inferred from code search] | "Needs a login" vs "needs a yes" at a glance | S | maybe |
| Ask what runs and how input is read | `process` (foreground, children, last exit) and `input_mode` (echo off = password prompt) ([Lua reference][luaref]) | Foreground check for close only | An agent does not type into a password prompt | S–M | maybe |
| Tell the agent at start that it is inside | The hook gives the agent its session and terminal id ([agent skill][skill]) | Skill stub keys on `ZOOKEEPR_TERMINAL_ID`; hooks only report the session | Little; costs context in every session | S | no |

### 2.6 Command line and scripting

| Idea | How Rex does it | Ours today | Gain | Effort, difficulty | Verdict |
|---|---|---|---|---|---|
| Send keys | `rex send-key ctrl+c` ([CLI][cli]) | Paste plus Enter only | Agents can interrupt, answer menus, quit a pager | S | **take** (#1) |
| Wait on any terminal | `rex wait TARGET [--for]` gives the exit status; `run --wait` ([CLI][cli], [shell scripting][shell]) | `agent wait` only | "Run tests in a tab, wait, read" without sleep loops | S–M | **take** (#2) |
| Events stream | `rex events --json` ([CLI][cli], [events][events]): exit, bell, directory, title, status, ports | None | Scripts react without polling | S–M: the core already has the events | maybe |
| Environment for a new terminal | `run/split --env` ([CLI reference][cliref]) | None | Set variables per task | S | maybe |
| Richer read | `capture --format text\|html\|vt --unwrap --trim`, whole scrollback ([CLI][cli]) | `terminal read`, at most 2000 lines | Unwrapped lines are easier for agents | S (`--unwrap`) | maybe |
| Act on another machine | `-S ssh://...`, `--host` ([CLI reference][cliref]) | The CLI acts on its own environment only (`env`, `config` excepted) | An agent on the PC starts work on a server | M–L: trust rules between environments | maybe |
| Several texts and keys in one write | `input` with parts `text / paste / key` ([Lua reference][luaref]) | - | Comes with send-keys | S | with #1 |

### 2.7 Sandboxing and security

| Idea | How Rex does it | Ours today | Gain | Effort, difficulty | Verdict |
|---|---|---|---|---|---|
| Clipboard write from programs | OSC 52 write allowed and rate limited, read asks ([Mac settings][macset], [changelog][log]) | OSC 52 off both ways | Copy from inside an agent, editor or tmux, also over SSH | S plus a decision | **take** (#4) |
| Confirm a new device on the PC | Pairing link open 5 min; the owner checks the same code on both sides and confirms ([API][api]) | Web app plan has a one-use QR code, `Host`/`Origin` checks; no confirm step noted | A photographed QR code is not enough | S, while building alpha 7 | **take** |
| Administrator policy file | File, MDM or registry turns features off; invalid = locked down ([device policy][policy]) | None | Companies only | M | no |
| Own authentication | Planned in Rex; today trust is how you connect ([adopt at work][adopt]) | Own user only, no TCP | - | - | no |
| Post-quantum TLS | [post-quantum][pq] | We use the system `ssh`; no TLS of ours yet | Relevant for the web app | - | no action |

### 2.8 Updates, configuration, extension points

| Idea | How Rex does it | Ours today | Gain | Effort, difficulty | Verdict |
|---|---|---|---|---|---|
| Server channels and a version page | Settings shows the server's version and compatibility, and can use a signed preview ([changelog][log]) | Update check and **Update now** | Little | - | no |
| Stop only if idle; stop without saving | `rex server stop --if-idle`, `--discard` ([CLI reference][cliref]) | `core stop`, `restart_if_idle` internally | Little | S | no |
| Lua config, actions, events, timers, prompts | [Lua scripts][lua], [actions][actions]; `rex.ui.pick/input` appear on any app | `[[programs]]`, `[keys]`, CLI | Scripting without a second program | L, a permanent surface | no |
| Check the config | `rex config check` lists warnings and rules in force ([config][config]) | Errors are shown by the app | An agent can check its own edit | S | maybe |
| Block and network plugins | 1.1.0 preview, undocumented ([changelog][log]) | None | Not our goal | L | no |

### 2.9 The five best

**1. Send keys (`zookeepr terminal send-key t_… ctrl+c`).** `terminal send` can only paste text and press Enter. An
agent cannot stop a hung command, leave a pager, press Esc or move in a menu. The app already encodes keys through
libghostty, so the core needs a key-name parser and one request; the web app will need the same request. Keep the
rule that nothing is sent into a blocked agent without an explicit override, since a single key can approve a prompt.

**2. `zookeepr terminal wait t_…`.** Return when the program ends, with its exit status, or after a time limit, in the
shape of `agent wait`. Rex has the exit part. Our own addition, not a Rex feature: `--for TEXT` returning when the
output contains a string ("Listening on"), which covers dev servers that never exit.

**3. Resume with the same flags.** Rex filters the saved command through a rule per agent: keep flags that shape the
session (`--model`), drop those that name a session or start a task, refuse the rest. The built-in rules also keep
permission-skip flags ([third-party reading][cottynew] [unofficial]); whether we do is a decision of its own. We would
only ever keep what the user typed, never add. A flag not on the list means resuming without it, as today.

**4. Clipboard writes.** Today a program cannot put anything on the clipboard, so copy commands inside agents and
editors over SSH do nothing [inferred for specific programs]. Proposal: write only, never read; size limit; only from
the terminal the user is looking at in a focused window; off switch. The risk: any output, such as a `cat` of a
crafted file, could replace the clipboard, which is why the limits and our existing paste warning matter.

**5. `localhost` links on servers.** On Ctrl+click of `http://localhost:5173` in a server tab, ask once, listen on the
PC's loopback only and carry the connection as a new stream inside the connection we already have (no second `ssh`
login; Windows' `ssh` cannot reuse one [general knowledge]). Close it with the app. This amends the rule "no port is
forwarded": the click would be the user's act, and a server still could not open it by itself. It also fixes agent
logins whose callback goes to `localhost`.

### 2.10 Command line and agent skill, side by side

| | Rex ([CLI][cli], [skill][skill]) | zookeepr |
|---|---|---|
| Shape | Sessions, windows, panes; tables by default, `--json` | Projects, worktrees, tabs; always JSON, error code and hint |
| Terminals | new, run, split, send, **send-key**, capture, **wait**, kill, cp, forward, events | new, list, send, read, rename, move, close |
| Agents | No agent commands; status through events and scripts | spawn, send, output, wait, update, resume; refuses to type into a blocked agent; worktrees |
| Remote | Any server with `-S`, pane on another host with `--host` | Own environment only, plus `env` to manage servers |
| Skill | `rex skill setup / status / remove / show`; guide comes from the installed `rex`; status says `current`, `outdated`, `missing`, `foreign`, ...; `--dry-run`, `--project` | Stub that runs `zookeepr skill` (same idea); set up and removed on the Agents page |
| Hooks and agents | Claude Code, Codex, Antigravity (skill only: OpenCode, Pi) | Claude Code, Codex, omp, Pi, OpenCode |

Worth taking from the skill: a command that says whether our skill and hooks are current per agent, so an agent can
check the setup (S, maybe).

### 2.11 Rex features with no gain for zookeepr

- Splits, floating panes, moving windows between sessions: we have no split panes, on purpose.
- Lua actions, key modes, key sequences, custom UI: a second scripting surface; agents already use our CLI.
- Block plugins, file browser and viewer blocks: not a plugin host.
- Shared server, login server, multi-user, device policy: single user.
- Built-in Tailscale, Tailcat relays, pairing over relays, iOS app: needs services of a vendor; our web app is
  LAN/Tailscale without a cloud.
- Network plugins (`rex-net-*`), FreeBSD server: no user need.
- `xterm-rex` terminfo and ssh guard: we do not add a terminal type [inferred: we use a standard one].
- Voice (`microphone`, `speaker` forwarding), Mac-only actions and settings: platform features we do not target.
- Community MCP server: our CLI and skill cover it.

## 3. UI ideas

| Idea | How Rex does it | Ours today | Gain | Effort, difficulty | Verdict |
|---|---|---|---|---|---|
| Undo close / reopen closed tab | Closed panes are held up to 10 minutes (setting 0–5, API 600 s) ([Mac settings][macset], [API][api]) | Closing a tab ends it | A wrong click costs nothing | S–M: for agents, reopen by session id instead of holding a process | **take** |
| Notifications withdrawn once seen | Cleared when the pane is viewed or the status moves on ([protocol][status]) | Toasts stay [inferred] | No stale alerts | S; platform dependent | maybe |
| Confirm before closing a finished, unread agent | "Automatic" asks when working, waiting or just finished ([Mac settings][macset]) | Asks for working, blocked or a running child | A result is not thrown away | S | maybe |
| Progress and block kind on the tab | See 2.5 | Not shown | Glanceable | S | maybe |
| Activity view across machines | Picker and activity view of statuses ([protocol][status]) | Attention list and unread mark | Already have | - | have |
| Mute one tab | Tab menu ([changelog][log]) | Not found in our docs | Quiet a noisy agent | S | maybe |
| Keyboard copy mode | Copy mode: move, select, search and yank by keyboard ([Mac actions][macact]) | Mouse selection, find, prompt jumps | Copy without a mouse | M | maybe |
| Global show/hide hotkey (quick terminal) | [Mac actions][macact] | None | Jump to agents from any program | S–M; Wayland needs a portal | maybe |
| Reconnecting strip over the faded last screen | [changelog][log] | Reconnect messages; not compared | Clearer on flaky links | S | maybe |

Already there: find, prompt jumps, palette search, paste warning, image paste and drop, link address shown when the
text differs, project colours and icons. No gain: themes and shaders, composer, tear-off panes, navigate back
(already deferred), custom sounds.

## 4. What we do better, or differently on purpose

- **Programs survive our own restarts.** A PTY holder keeps every program through core crash, restart and update. A
  Rex server restart or upgrade ends the programs ([upgrading][upg]).
- **Resume works without setup rules per program** for five agents, with retries, a crash-loop guard and an update
  offer before sessions return. Rex tries once ([session restore][restore]) and Claude Code needs its hook
  ([rules][rules]).
- **Agent control:** `agent spawn/send/output/wait`, worktrees, refusal to type into a blocked agent.
- **Nothing of a screen on disk.** Rex saves restart commands in plain text ([session restore][restore]); so do we
  (command lines in `workspace.json`), but neither should be read as safe for secrets.
- **Smaller surface:** only the own user, no TCP listener, no account, no relay; SSH servers run no listening port.
- **Windows and WSL are first class.** Rex's Windows app is alpha/beta and resume on Windows arrived late
  ([changelog][log], [Windows][winrun]).
- **No command from a repository is ever run**, and no scripting runtime runs with the user's rights.

## 5. Close, quit, reboot, update: what survives

### Rex

| Event | Programs | Sessions, tabs, panes | Screens and history | Agent sessions |
|---|---|---|---|---|
| Close or quit the app | keep running: the server runs on with no app connected ([what is Rex][whatis]) | kept; the app restores windows, positions and selection ([changelog][log]) | full ([session restore][restore]) | untouched |
| Close a pane or tab | ends, unless held for Undo Close ([Mac settings][macset]) | removed | gone | resume record dropped |
| `rex server stop` | all end ([Windows][winrun]) | saved and restored; `--discard` deletes them | see 2.1: not promised | only with a trusted resume record or `detect` rule, else a shell in the last folder |
| Reboot | end | restored when the server starts (boot unit, service, sign-in entry or first connection) | as above | as above, without any client if the server starts |
| App update | keep running ([changelog][log]) | restored | full | untouched |
| Server upgrade, Linux | personal and account servers keep the old version running; a shared server restarts and ends every program ([upgrading][upg]) | restored | - | by rules |
| Server upgrade, Windows | stop it yourself; the page says programs "don't come back today" ([upgrading][installup]) | layouts saved | - | the changelog and session restore say resume works on Windows: the docs disagree |

Also: without systemd linger, logging out of Linux ends a personal server ([server modes][modes]). Resume is off for
a server run as root or SYSTEM. Not documented: what **Close Window** does to the session it showed, and any "quit
and stop everything" (there is Stop Server in Settings).

### zookeepr

| Event | Programs | Comes back |
|---|---|---|
| Close the window | keep running (tray) | - |
| Quit, released (alpha 6): two entries | **Quit (terminals keep running)** keeps them; **Quit and stop all terminals** ends them | the second: at next start |
| Quit, decided 2026-12-26 for the next version: one **Quit zookeepr** | ends terminals of this PC and its WSL distros; servers run on | at next start |
| Core or app update, core crash | keep running (PTY holder) | - |
| Reboot | end | shells in last folder, agents with their session, declared by OSC 7577 too; other commands as a fresh shell; screens not saved |
| Server reboot | end | when a zookeepr connects |

The one-Quit decision matches Rex's split: closing keeps everything running, stopping brings it back.

## 6. Pages and files read, and not read

**Read**

- All 44 documentation pages through [llms-full.txt][full] (features, customize, automate, build, Linux, FreeBSD,
  Windows, server, reference for CLI, API, Lua, events, Mac and iOS actions and settings, security, community).
- The [changelog][log], September to 24 December 2026.
- [Product page](https://www.superlogical.com/rex), [download](https://www.superlogical.com/rex/download),
  [vision](https://www.superlogical.com/vision), the two update posts
  ([public testing](https://www.superlogical.com/updates/public-testing-beginning),
  [available to everyone](https://www.superlogical.com/updates/rex-available-to-everyone)),
  [package index](https://pkgs.superlogical.com/rex/), the author's post on
  [OSC 7501](https://mitchellh.com/writing/program-status-osc7501).
- **[unofficial]**: [how Rex works](https://nowa.im/cotty/research/studies/2026-11-how-rex-works),
  [what others build on Rex][cottynew], [protocol specification][omarex],
  [protocol notes](https://github.com/grikomsn/rex-gnome/blob/main/docs/protocol.md),
  [service anatomy](https://serviceanatomy.com/en/articles/rex).
- zookeepr: README, CHANGELOG, `docs/DECISIONS.md` (parts), `docs/security.md`, `docs/IDEAS.md`,
  `docs/perf.md` and reports (parts), `docs/spikes/w-web.md`, the agent skill and guide, parts of the source.

**Not read, and why**

- Rex's source: closed; no public repository under [github.com/superlogical](https://github.com/superlogical).
- The text of `rex skill show`: not published; needs an installed Rex.
- Community Discord and community MCP: need a Discord account.
- The web client at rex.superlogical.com: behind a company login.
- Posts on X, and tools other people build on Rex beyond the study above.
- Block plugins: Rex has not documented them.

**Open points:** whether screen contents come back after a server restart; what Close Window does to a session; the
Windows resume contradiction. Nothing was measured: speed statements are Rex's own.

[full]: https://www.superlogical.com/rex/docs/llms-full.txt
[whatis]: https://www.superlogical.com/rex/docs/what-is-rex
[restore]: https://www.superlogical.com/rex/docs/features/session-restore
[rules]: https://www.superlogical.com/rex/docs/customize/resume-rules
[config]: https://www.superlogical.com/rex/docs/customize/config
[actions]: https://www.superlogical.com/rex/docs/customize/actions
[cli]: https://www.superlogical.com/rex/docs/automate/cli
[skill]: https://www.superlogical.com/rex/docs/automate/agent-skill
[shell]: https://www.superlogical.com/rex/docs/automate/shell-scripting
[serverapi]: https://www.superlogical.com/rex/docs/automate/server-api
[lua]: https://www.superlogical.com/rex/docs/automate/lua-scripts
[status]: https://www.superlogical.com/rex/docs/build/program-status
[modes]: https://www.superlogical.com/rex/docs/linux/server-modes
[upg]: https://www.superlogical.com/rex/docs/linux/upgrading
[winrun]: https://www.superlogical.com/rex/docs/windows/running
[installup]: https://www.superlogical.com/rex/docs/windows/installation
[cliref]: https://www.superlogical.com/rex/docs/reference/cli
[api]: https://www.superlogical.com/rex/docs/reference/api
[events]: https://www.superlogical.com/rex/docs/reference/events
[luaref]: https://www.superlogical.com/rex/docs/reference/lua
[macact]: https://www.superlogical.com/rex/docs/reference/mac-actions
[macset]: https://www.superlogical.com/rex/docs/reference/mac-settings
[policy]: https://www.superlogical.com/rex/docs/server/device-policy
[adopt]: https://www.superlogical.com/rex/docs/security/adopt-rex-at-work
[pq]: https://www.superlogical.com/rex/docs/security/post-quantum
[log]: https://www.superlogical.com/rex/changelog
[omarex]: https://github.com/exdzy/omarex/blob/main/docs/protocol-spec.md
[cottynew]: https://nowa.im/cotty/research/studies/2026-12-what-others-build-on-rex/
