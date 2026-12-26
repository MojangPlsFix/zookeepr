# Herdr: what to take for later versions

Date: 2026-12-26. Research only; nothing here is decided.

Read at these commits (all Apache-2.0, none ships a NOTICE file). Paths in this report are relative to them:

| Short | Repository | Commit | Latest release |
|---|---|---|---|
| `core:` | [herdr-core](https://github.com/herdrdev/herdr-core/tree/b7a5ad18f4c96ed49d1242d7aa43dc07abfde70e) (`hc`), sources under `crates/herdr-core/src/` | `b7a5ad1`, 2026-12-23 | 0.1.23, 2026-12-01, and 46 commits since |
| `app:` | [herdr-app](https://github.com/herdrdev/herdr-app/tree/3178841720b12451d9a09e21ec2a09a6b5279776) (desktop) | `3178841`, 2026-12-21 | 0.1.21, 2026-12-08, and 23 commits since |
| `tui:` | [herdr](https://github.com/herdrdev/herdr/tree/fc0f99a5c54e40e60270c4f91c20ebaef03bb924) (terminal program) | `fc0f99a5`, 2026-12-05 | 0.9.5, 2026-10-14 |

`zk:` is zookeepr's `alpha-7` at `76b31e78`. **[read]** = seen in source or documentation, **[inferred]** = concluded. Nothing was built or run, so no behaviour here is tried.
Effort: S hours, M a day or two, L more.

## 1 Summary

- **There are three Herdrs.** The terminal program (`tui:`) has its own server and moves slowly now. The desktop app is a client of `herdr-core`, a separate daemon, and that is where the work goes. What we copied comes from `core:` and `app:`, not from the terminal program.
- **What we copied is nearly current.** Our copies date from 2026-12-14 to 2026-12-21. Most later fixes are already in ours or solved another way ([table](#the-parts-we-copied)). Missing: the branch-drawing characters, and the name of a program whose folder we may not read.
- **The most useful find is a shutdown order for Linux.** Herdr's core is always stopped before the programs, so their end is not taken for "the user quit". Ours has this for Windows since today (`66a331e3`, merged into `alpha-7`), not for Linux and WSL.
- **Next best:** an agent's message waits while a person has an unfinished line in that terminal; one shared rule for "seen" across desktop and phone; reading a full-screen agent's history; and two answers to our open questions about Windows PCs as servers.
- **Herdr goes the way we do not want:** a "Herdr Network" with hosted relays and an account is in `core:` now, unreleased. Its pairing and rights rules are worth reading for the web app; the network is not worth copying.
- **Our plan for the web app holds.** Herdr's phone app is native and speaks SSH, which a browser cannot do.

## 2 Technical ideas

| Idea | How they do it | Ours today | Gain for the user | Effort, main difficulty | Verdict |
|---|---|---|---|---|---|
| **Stop the core before the programs on Linux** | a small `systemd` guard unit; holder `Before=`, core `After=` it (`core: platform/systemd.rs:153-190, 305`) | `zk: ipc/launch/detach.rs:192` sets no order; an exit with code 0 becomes a shell (`term/registry_report.rs:113, 280`) | agents come back after a reboot instead of being taken for quit | S; no `systemd` needs a second way | **take** |
| **Messages wait for a person's unfinished line** | counts typed characters per terminal, holds up to 60 s (`core: input.rs:39-190`; [README](https://github.com/herdrdev/herdr-core/blob/b7a5ad18f4c96ed49d1242d7aa43dc07abfde70e/README.md#draft-wait)) | `terminal send` checks only `blocked` (`zk: term/registry_send.rs:26`) | an agent's message is no longer glued to a half-typed line and sent with it | M; what counts as a draft | **take** |
| **"Seen" as a turn number** | label `herdr.seen=<turn>`, raised once per turn by whoever really looked ([labels.md](https://github.com/herdrdev/herdr-app/blob/3178841720b12451d9a09e21ec2a09a6b5279776/docs/labels.md)) | seen lives in the core, but the trial page could not mark it without becoming "the app" (`zk: docs/spikes/w-web.md` section 7) | read on the phone, done on the desktop | S inside slice 1 of the web app | **take** |
| **Read a full-screen agent's history** | scrolls the program with the wheel, joins overlapping pages, scrolls back (`core: stitch.rs:321`; `tui: src/server/alt_screen_read.rs`) | only the screen; "a full-screen program has no history" (`zk: DECISIONS.md:1585`) | `agent output --lines 200` works for full-screen agents; the phone could use it too | L; heuristics, and the person must not notice | **maybe** |
| **Windows PC as a server: outlive the login** | the terminal program starts its server through WMI when the SSH job would kill it (`tui: src/platform/windows.rs:1514-1590`); `core:` refuses with a hint (`platform/windows.rs:834-859`) | open question in `zk: ROADMAP.md`, "Windows machines, after Linux servers" | agents on a Windows PC keep running after the connection ends | done in our spike: leaving the job is enough | **no** need for WMI |
| **Reconnect at once when the PC wakes** | sleep and wake events of the system (`tui: src/platform/linux/power.rs`, `windows/power`) | listed as "may follow" in `zk: spikes/f-ssh.md` section 8; no such event is read | servers are back when the lid opens, not after a retry delay | S per system | **take** |
| **Compress the SSH connection** | asks for `Compression=yes` ([changelog 0.9.2](https://github.com/herdrdev/herdr/blob/fc0f99a5c54e40e60270c4f91c20ebaef03bb924/CHANGELOG.md)) | not set (`zk: vm/ssh_args.rs:48-60`) | faster repaints on slow links; the first install would shrink too | S; one option, but measure CPU and key echo on a LAN first | **take, measured** |
| **Device rights that end by themselves** | expiry per device; narrowing a right closes its open connection (`core: network/links.rs:13-35`, `network/chain.rs`) | plan: rights per device and Remove (`zk: w-web.md` sections 3, 5) | a borrowed tablet loses access on its own; a changed right counts at once | S in slices 1 and 2 | **take** (closing); **maybe** (expiry) |
| **Name of a program whose folder we may not read** | falls back to the folder the shell reported (`core: foreground.rs:24`, commit `1bd90b3`) | the whole lookup fails on `cwd` (`zk: pty/linux.rs:73`) | `sudo` and hardened programs still show their name | S | **take** |
| **Wait for text in a terminal** | `hc wait web --output ready`; ends also on exit, block or error ([commands](https://github.com/herdrdev/herdr-core/blob/b7a5ad18f4c96ed49d1242d7aa43dc07abfde70e/docs/commands.md#hc-wait)) | `agent wait` only for agents | an agent starts a dev server and goes on when it is ready, without a sleep loop | S to M; text split between reads, a match that was there before | **take** |
| **Helpers belong to who started them** | `wait --children any\|all`; helpers end with their parent; block, error and exit are typed into the parent (`core: notes.rs`) | `agent spawn --quiet`, then one `agent wait` per helper | one command for several helpers | M; ours should not type by itself or end helpers unasked | **maybe**: only the wait |
| **A check that the protocol only grows** | the last released API is in the repository and a test fails on a breaking change (`core: schema/README.md`, `tests/compat.rs`) | versions in the handshake; a mismatch is refused | newer app, older server keeps working | S to M | **maybe**; worth more with servers and a page |
| **Connect through any command** | `--via 'wsl.exe -d Ubuntu -e sh -c'`, `fly ssh console …` ([machines](https://github.com/herdrdev/herdr-core/blob/b7a5ad18f4c96ed49d1242d7aa43dc07abfde70e/docs/machines.md#use-another-way-in)) | `ssh`, WSL and this computer | containers, cloud sandboxes, WSL on another PC | M; it is a program started from the settings, so never from an agent | **maybe** |
| **Forward a port of a server** | `hc forward box 8080:80`, loopback only, only over its network (`core: stream/bridge.rs`); 19 community mods are named after ports or tunnels | off; `localhost` links of a server do not open (AC-SSH-59) | open an agent's dev server from the PC | M; a listening port here, and AC-SSH-59 must be rethought | **maybe** |
| **Old layouts kept** | up to 48 snapshots, at most one per 15 minutes ([session state](https://herdr.dev/tui/docs/session-state/)) | one `.bak` | a way back after a bad day | S | **maybe**; a few would do |
| **Last screen above the new shell after a reboot** | `restore_screen`, off by default (`core: kept.rs:139-145`) | deferred past version 1; screens never touch the disk | see where you were | M; output with secrets on disk | **no** for now |
| Live handoff of open terminals | descriptors sent to the new server, Unix only, still experimental (`tui: src/server/handoff.rs:29, 422`) | holder processes, on Windows too | none | | **no**, ours is better |
| Agent status read from the screen, rules updated from their site | `tui: src/detect/manifests/*.toml` | OSC 7501 only | few of our agents need it | | **no** |
| Plugins, mods, layouts | JavaScript in the window (`app:`), any program (`tui:`) | non-goal | | | **no** |
| Herdr Network, relays, account | [below](#herdr-network-unreleased) | no cloud | | | **no** |

### 2.1 Stop the core before the programs (Linux, WSL)

When a computer shuts down, `systemd` stops all units at the same time. Our core and our holder are separate units. The holder's unit takes its agents along with `SIGTERM`. **[inferred, not tried]** An agent that reacts to that signal faster than the core reacts to its own is recorded as `Exited`. If it leaves with code 0 the tab even turns into a shell. After the reboot neither comes back as an agent.

The commit of today, `66a331e3`, now in `alpha-7`, answers this for Windows: exit code `0x40010004` counts as lost, and `SetProcessShutdownParameters` ends the core first. On Linux it covers the *holder's* loss, not a single program's exit.

Herdr starts one more unit that does nothing and stays active. The holder is ordered before it, the core after it. `systemd` stops in reverse order, so the core has saved everything before any program hears of the end.

- **For us:** two `-p` options and one unit per instance, in `systemd_argv`. The core's own stop on `SIGTERM` already does the right thing.
- **Where there is no `systemd` unit** (servers without linger start with `setsid`): treat an exit as `lost` when the system says that it is stopping. The question to the system exists already (`ipc/platform/login.rs:107`, with `66a331e3`).
- **First step:** a test that stops both units together, with an agent that exits with 0 on `SIGTERM`. If it fails today, this is a fix and not an idea.
- The terminal program instead takes a short `logind` delay lock (`tui: src/platform/linux/shutdown.rs`). That needs D-Bus in the core; the order needs nothing.

### 2.2 Messages wait for an unfinished line

`agent send` pastes the text and presses Enter. If the user has typed half a sentence into that agent, both are sent as one.

Herdr's core follows what viewers type: printable characters count up, Backspace down, Enter, `Ctrl+C` and `Ctrl+U` empty it. While something is left, a message waits, at most 60 s after the last key. Keys typed while a message goes in are held and follow it. Answers that a terminal gives by itself do not count as typing.

- **For us:** the core sees all input already, and one queue per terminal exists. The app would have to mark input that is no typing (mouse reports, focus).
- **What the caller sees:** `agent send` should say that it waits and end with a clear error, not hang silently.
- **With the phone it matters more:** then two people's hands and several agents share one input line.
- Code: `core: input.rs` is 687 lines and could be taken with our usual header. A simpler rule, "a key within the last few seconds", covers much of it.

### 2.3 "Seen" as a turn number

Herdr's rule, shared by desktop and phone: the core counts finished turns; a client that really shows an agent writes the number it saw.

- An agent is "done" while its turn is higher than the number seen. Writing only ever raises it, so late or repeated writes do no harm.
- "Looking" means window in front *and* that agent drawn. A screen left on does not clear everything.
- Each client writes once per turn. So "mark as unread" on one device is not undone by a screen nobody watches.

**For us:** we have `completion_gen`. The viewer's request in slice 1 would be `seen {terminal, completion_gen}` instead of a second `app.view`. It solves the second fault of `w-web.md` section 7: a page can mark a result as read and never becomes the current app.

Also from their size rules ([API](https://github.com/herdrdev/herdr-core/blob/b7a5ad18f4c96ed49d1242d7aa43dc07abfde70e/schema/README.md#ordered-size-control), commit `659a754`): when the client that set the size leaves, **the size stays**. A client that comes back takes control only if nobody has it and its size fits. That is the right behaviour after "Fit" on a phone whose connection drops.

### 2.4 Read a full-screen agent's history

Both Herdr cores read more than the screen of a full-screen program. They send wheel steps, wait until the picture is still for 10 ms, find the overlap of old and new page by comparing rows, and scroll back down. They stop when the user presses a key, and answer "incomplete" with a reason in every doubtful case. It happens only while the agent is idle.

- **Gain:** a supervising agent can read a long answer instead of asking for a file. The phone page, which gets rows and not a terminal, could show more than one screen.
- **Price:** 950 lines in `core: stitch.rs` with special cases for scroll bars, pictures and pinned headers. It moves what the user is looking at, so the app must hold its picture meanwhile.
- **Smaller first step:** say in the answer that the program is full-screen and that this is all there is. Then decide by how often it hurts.

### 2.5 Windows PCs as servers

Herdr supports this in both programs. Its experience answers parts of the planned spike:

| Our question (`ROADMAP.md`) | What Herdr found |
|---|---|
| Does the core outlive the SSH session? | The core leaves `sshd`'s job, as ours does (`core: platform/windows.rs:834`). The terminal program uses WMI `Win32_Process.Create` instead (`tui: src/platform/windows.rs:1514`), which our spike does not need and which it saw refused to plain users. |
| Is an administrator's login elevated? | Their code expects that it can be. `core: platform/windows_session.rs` refuses to start an elevated core over SSH while the same user has a desktop session: the desktop app could not reach it. |
| Which core should answer? | The one the desktop runs. An SSH login joins it. |

- **Answered since** by our own trial, `zk: docs/spikes/g-win-server.md`: joining the desktop's core works, also from an elevated login; without one, a core with a filtered token. How Herdr does each step: [section 7](#7-windows-pcs-as-servers-herdr-beside-our-spike).
- **Small traps they fixed**, worth a line in the spike: named pipes with 512-byte buffers delay typing under load (`ccc7521a`; we use sockets); PowerShell prints progress into the stream (`8a20d0b7`); look for a Windows host before trying `/bin/sh` (`916fcf8d`). Windows `ssh.exe` cannot share a connection, as our spike says.

### The parts we copied

| Ours | Changes at Herdr since 2026-12-14, and earlier ones checked | State |
|---|---|---|
| `ui/sprites.rs` | `f68344d`, 2026-12-21: 62 branch-drawing characters U+F5D0–F60D (kitty's, used by git graph programs) | **missing**: ours ends at powerline (`is_sprite`, line 221). S, one file |
| `core/holder_proto.rs`, `ipc/holder/serve.rs` | whole last output kept over a handover (`3407043`), a slow core freezes nothing (`a5ed044`), terminals take turns (`8519dde`), stopped programs are woken to end (`59dfb26`) | all there, partly our own way (`saved_offset`, `core/holder_lane.rs`, `SIGCONT` in `pty/unix.rs`) |
| `vt/paint.rs` | `8789776`, 2026-12-18: ConPTY's key mode 9001 was answered as unknown, and Codex on Windows sent pasted messages wrongly | not needed: our libghostty 1.1.0 knows the mode itself (`modes.zig:426`). A test that asks for `CSI ? 9001 $ p` would prove it |
| `vt/callbacks.rs` | `1bd90b3`, the reported folder as a fallback | the parser is copied; its use in the process lookup is not (table above) |
| `pty/windows/env.rs` | `%ProgramFiles%` in `PATH` expanded (`c0a205e`) | there |
| `pty/windows*.rs`, `resume/*`, `term/files.rs` | no change since our copies; hardening of OSC 7577 (`2e8043a`) and uploads (`eec88f3`) is older than they are | assumed there **[inferred from the dates]**, not compared line by line |
| `terminal_view*`, `grid_paint.rs` | pictures held during a synchronised redraw (`3190cc0`), quick redraw after the mouse (`f83a1c2`) | not needed: ours paints pictures from the same held frame and has no fixed 33 ms clock |
| `titlebar.rs`, `wsl.rs` | only for their mods and file links | not needed |

**Answers of programs with pictures.** `0c5908c` (2026-12-08): a program may ask "can you show pictures?" and end the question with a status request instead of the usual one. The answer about the picture must come first. Their core asks the viewer, ours answers itself, so the order should hold; one test with `CSI 5 n` after the question would make sure.

### Herdr Network (unreleased)

In `core: network/` since 2026-12-07: about 9,900 lines, tests included, on [iroh](https://github.com/n0-computer/iroh), direct encrypted connections with post-quantum key exchange, and relays when nothing else works. The defaults are `cloud.herdr.dev` and two relays of theirs (`network.rs`); an own relay is possible. Devices are listed in a signed chain that every device checks. It is left out of help and changelog so far.

Useful for our pairing, without the network:

- **The invitation** lives 10 minutes, works once, and the PC keeps only its hash (`network/invites.rs`, `sync.rs:27`). As in our plan. It also shows **which device joined with it**, and the list of open ones can be cancelled.
- **Rights end in open connections**: any narrowing closes the connection and the client comes back under the new rule. Our core's limit per connection should do the same instead of changing a live one.
- **Unknown rights from a newer version count as "nobody".** Ours: an unknown right refuses.
- **Expiry survives sleep**: they wait in steps of 30 s, since a long timer is wrong after the PC slept.

## 3 UI ideas

| Idea | How they do it | Ours today | Gain | Effort | Verdict |
|---|---|---|---|---|---|
| **Phone: a compose field besides the terminal** | written text, pasted pictures and photos go as one paste, then Enter ([mobile](https://herdr.dev/mobile/)) | plan: a text field | long answers with autocorrect; send a screenshot from the phone | S; pictures M, over the upload that exists | **take** |
| **Phone: a key bar** with Esc, Ctrl, Tab and arrows, can be changed | the same page | plan: keys by name | menus of agents are usable | S; fixed set | **take** |
| **Phone: swipe to mark read or send Esc** | the same page | buttons | quick, but hidden and easy to hit by mistake | S | no; Esc by accident ends work |
| **Look into an agent without changing tabs** ("peek"), also by `Ctrl`+click on its id in text | `terminal.peek` ([commands](https://github.com/herdrdev/herdr-app/blob/3178841720b12451d9a09e21ec2a09a6b5279776/docs/commands.md)) | the tab opens | check on a helper and stay where you are | M; our ids are long, an address must be readable | maybe |
| **Screenshot of the window for agents** | `herdr-app shot` | nothing for users | an agent sees what the user means | M; shows other terminals, so ask the user | maybe |
| **Pinned agents on top** | shared between devices by a label | Attention first | watch one agent among many | S | maybe |
| **Hidden tabs as a number at each edge** | click jumps there ([0.1.21](https://github.com/herdrdev/herdr-app/blob/3178841720b12451d9a09e21ec2a09a6b5279776/CHANGELOG.md)) | tabs scroll, the search reaches the rest | see that more exist | S | maybe |
| **Full-screen programs reach the edge** | their background fills the rest of the terminal area | not compared | no stripes around Vim or htop | S to M; they needed four fixes for it | maybe |
| Spinners | the terminal program removed them and saved up to 95 % CPU in sessions made of redraws ([blog](https://herdr.dev/blog/ten-agents-three-clients-95-percent-less-cpu/)) | paced status changes | a reason to keep movement rare | | already our way |
| Themes, 899 layouts, 1,812 mods | [gallery](https://herdr.dev/gallery/) | decided against | | | no |

**What people build for themselves** is a free survey. Of the 1,813 mod addresses in the site's list, by words in the name (rough, some count twice): git, diff and review 134; files 99; usage and limits 95; sessions and history 63; tasks and boards 44; names 22; ports 19; machines 16; notifications 15. Usage we have. **History of sessions** is the largest wish that fits a terminal program and is not on our list: find an old conversation of a project and resume it.

## 4 What we do better, or on purpose otherwise

- **Agents come back after a reboot**, with their session, for five agents. Herdr's desktop app does it only for programs that tell the terminal how (OSC 7577; Pi does). Its front page still says that agents are not resumed.
- **Holders everywhere.** Terminals outlive updates and crashes on Windows too, with the exact screen. The terminal program's live handoff is Unix only and off by default.
- **Trust in servers.** We say what a server may do to the PC and enforce it. Herdr treats every machine as the user himself: a remote core can also call back.
- **SSH questions in the window**, with the fingerprint. Herdr shows a command to run in a terminal. We do not retry a refused sign-in at all; they do after 2, 5 and then 10 minutes, so that nobody gets banned.
- **No telemetry.** Theirs is on by default and sends a daily report (`app: docs/security.md`).
- **Nothing of the screen on the disk.** Their core saves screens in its state folder.
- **Shared by choice:** status only from the program itself. The terminal program, which read the screen for 22 agents, understands OSC 7501 since 2026-12-05 (`3e31b84e`). That confirms our way.
- **They carry more GPUI patches** (46 in their GPUI copies; `app: vendor/PATCHES.md`). Worth a look when a user reports it: accents and dead keys on Linux (L3) and Windows (Win1), Chinese and Japanese input after changing windows on X11 (L6), a second `wl_seat` (L5), half-screen snapping on Wayland (L1), and starting **without `libxkbcommon-x11`** (L7), which our README names as a requirement.

## 5 Close, quit, reboot, update: what survives

| | Herdr desktop with `hc` | Herdr terminal program | zookeepr |
|---|---|---|---|
| Close the window | programs run on | programs run on (detach) | run on |
| Quit the app | run on | run on | run on, or "Quit and stop all terminals" |
| Update | run on; the core is replaced behind its holders | the old server keeps running; `--handoff` moves live terminals (Unix, experimental) | run on; the core is replaced behind its holders |
| Core crashes | run on, screen rebuilt from the holder's last output | programs end **[inferred]** | run on, screen rebuilt from the last 1 MiB |
| Reboot | tabs come back with a shell in the folder; OSC 7577 programs resume; the last screen on request | layout, agents by their integration, screens on request | shells in their folder, agents with their session, no screens |
| Last SSH logout | needs linger; warns and shows the command | server runs in a session of its own | runs on, or a warning with a button |
| Closing a tab | ends the program; since 0.1.19 `nohup` and `setsid` programs live on, on Linux and macOS | ends it | ends it; programs that left the session can live on there too |

Sources: [README of the core](https://github.com/herdrdev/herdr-core/blob/b7a5ad18f4c96ed49d1242d7aa43dc07abfde70e/README.md), [session state](https://herdr.dev/tui/docs/session-state/), [front page](https://herdr.dev/), `zk: README.md`.

## 6 Read, and not read

**Read whole:** the documentation of the core (README, commands, machines, security, templates, API) and its agent manual; of the app (README, security, labels, mods page); the pages of the terminal program on session state, remote access, machines, agents, adding an agent, automation, plugins, Windows and troubleshooting; all seven blog posts; the site's start, core, download, guide, security, privacy and mobile pages; the changelogs of core and app.

**Read in part:** the pages on the socket API, configuration, command line, integrations, keyboard, installation, quick start and marketplace, and the terminal program's changelog (long outputs were cut; 0.8.x and what is older than 0.7.4 only by search). The source: holder, input, stitch, shutdown, foreground, Windows start and the parts of the network named above, with the commits since 2026-10-30 that touch copied files. Of the app's guide for agents only the first 140 lines, and its command list by name.

**Not read:** the Japanese and Chinese pages (translations), the config reference (generated), single gallery entries, issues and pull requests, macOS code, most of the app's mod engine, and the phone app, whose source is not among the public repositories.

**Open questions**

1. Does an agent's quick exit at a Linux shutdown really lose it today? Test first (2.1).
2. Do we survive a full disk and a system without free threads? Herdr had to fix both (`core:` 0.1.22, `tui:` 0.9.4). Uploads handle a full disk; the terminal records were not checked.

**Licence.** Everything named here is Apache-2.0. Taken code needs our "Derived from herdr-…" header and its line in `THIRD-PARTY-NOTICES`, as today. The terminal program was AGPL before 0.8.0; take nothing from older versions.

## 7 Windows PCs as servers: Herdr beside our spike

Added 2026-12-26, for the questions of `zk: docs/spikes/g-win-server.md` section 10. Read in source and documentation, nothing run. "Our trial" means that spike.

### 1. An administrator signs in over SSH

| | What happens |
|---|---|
| **Terminal program** | **Runs elevated.** Nothing refuses, nothing drops the rights: the start only looks at the job, not at the token (`tui: src/platform/windows.rs:1514`). Its pipe then admits only elevated programs of the same account, unless `allow_unelevated_clients` is set (`windows.rs:195-229`). The page says so: "including servers started through an elevated SSH login" ([Windows support](https://herdr.dev/tui/docs/windows-beta/)). |
| **Core and app** | **It depends on the desktop.** A running core that is not elevated is joined. If none runs and the same user has a desktop session, it **refuses** (`core: platform/windows_session.rs:13-26`): "refusing to start an elevated Windows core over SSH while this user has a desktop session: the desktop app could not access it". With no desktop session it **starts elevated** (line 18). `hc server start` typed over SSH skips the check (`windows.rs:364-366`; test `explicit_start_is_allowed_even_from_an_ssh_client`). |

- Neither makes a filtered token; no code for it exists in either.
- So an agent on a Herdr server has administrator rights whenever an administrator connected first and nobody was there. The core's security page advises against running it as administrator, but does not say that SSH does this.
- An elevated core also switches off resuming by OSC 7577 (`core: resume.rs:22`).

### 2. Started over SSH, then the user sits down (and the reverse)

**Neither program moves a server between sessions, and neither runs two for one named session.** Whoever comes later joins or is refused.

| Case | Terminal program | Core and app |
|---|---|---|
| Desktop first, then SSH | joins; no change of rights | joins (test `an_ssh_client_uses_an_existing_core_instead_of_starting_another`) |
| SSH first, **not elevated**, then desktop | joins the server from outside **[inferred: the pipe allows it, no code looks at the session]** | the same **[inferred]** |
| SSH first, **elevated**, then desktop | **refused**: use an administrator terminal, or stop the server there and restart it with `--allow-unelevated-clients`, which "closes panes" (`tui: src/platform/windows.rs:283-297`) | **refused**: "the Windows core exists but this process cannot access its pipe", with the advice to run `hc server stop` in an elevated terminal and open Herdr again (`core: platform/windows.rs:372-378`). The app shows this text (`app: src/hc.rs:350`) |
| Programs meanwhile | run on; end when the user follows the advice | the same; kept terminals come back as shells |

Nothing found tells the user that a joined server came from outside, and nothing offers to move it.

### 3. Logins kept by Windows with nobody signed in

**Nothing, in all three.** No mention of Credential Manager, DPAPI, `gh` or git's manager in code or documentation. The only relative is a macOS help text of the terminal program: tools that use the keychain fail when the server was started through SSH, so stop it and start it from the desktop ([troubleshooting](https://herdr.dev/tui/docs/troubleshooting/)). That is the same trouble, solved by hand.

### 4. Which clients, and how the program gets there

| | Terminal program | Core and app |
|---|---|---|
| Clients | Linux, macOS, Windows ([machines](https://herdr.dev/tui/docs/connecting-machines/)) | Linux, macOS, Windows **[read in `core: machines.rs`, which has no limit; no page lists them]** |
| Target | x64; arm64 "best effort" with the x64 build | x64 only: the installer stops on anything else (`core: distribution/install.ps1`) |
| Way there | the **client** downloads the release zip, checks it and copies it with `scp`, then runs an installer there (`tui: src/remote/attach.rs:1605-1660, 1142-1200`). The target needs no internet | the same (`core: machines.rs:605-645`). A Windows client also downloads the release and does not send its own files |
| Asks first? | yes, in a terminal; background connections never install | yes, in a terminal, or `--install`. **The app cannot**: it says to run `hc machine add` in a terminal (`app: defaults/mods/machine-add/main.js:205`) |
| By hand | installer line, or `HERDR_REMOTE_BINARY` with a zip | installer line |
| Passwords | in setup; background needs keys | on Windows clients keys or an agent only ([machines](https://github.com/herdrdev/herdr-core/blob/b7a5ad18f4c96ed49d1242d7aa43dc07abfde70e/docs/machines.md#add-a-machine-over-ssh)) |

They find out about Windows by trying: core sends its Linux line first and a `cmd` line if that fails. Each try is its own `ssh`, and so is each step of the installation. Ours reads the SSH greeting and uses one connection.

### 5. Setting up the target

**Both expect a working SSH server and touch nothing.** Neither installs or starts `sshd`, opens a firewall, or places a key. No page names the Windows steps: not the optional feature, not `administrators_authorized_keys`, not the private network. The terminal program's page asks for one thing: "You need normal SSH access to the remote machine. Verify it first: `ssh workbox`". The core's page says: "Use the same target you would give SSH".

### In five lines

1. **Ours is better on rights:** agents never run as administrator, and the core still starts with nobody there. Herdr runs elevated or refuses.
2. **Ours is better when somebody sits down:** the app always gets in and can offer to move the core. Herdr's user must find an elevated terminal and lose his programs.
3. **Ours is better at saying things:** one sentence about logins that Windows keeps, and one about what blocks the connection. Herdr has neither.
4. **Theirs is simpler and good enough on setup:** "first make `ssh name` work", then connect. That is the user's view too; the button that prepares the other PC is an extra which Herdr lacks, not a condition for the first release.
5. **Theirs is simpler and good enough for Linux clients:** the client fetches the Windows release and sends it. The same fetch would do for us, so Linux to Windows needs little beyond slice 1; and never moving a core by itself is acceptable at first, if joining always works.
