# Pi Roam: what it is, and what zookeepr can use from it

Date: 2026-12-26. Research input, no decision. Read: [`earendil-works/pi`][repo] at commit `99807607` (2026-12-26), Pi's documentation of the same
day, zookeepr alpha 6 (`zk-wt/a7`). Nothing of Pi Roam was built or run, so everything here is **read**, not tried.
Conclusions of ours are marked **[inferred]**.

## 1. Summary

**What roam is.** Pi Roam is a separate product beside the Pi command line: a server on your own machine with its own chat agents, terminals and
plugins, which you and people you invite use in a browser on PC and phone. It is not a way to take a running `pi` terminal session with you.
It has been a public alpha since 2026-12-21 ([announcement][post], [docs][roam]).

- **For our web app it confirms the direction.** One web page for PC and phone, served by the user's own PC, a one-time link with a QR code, a list of
  devices that can be signed out, libghostty for the terminal, no app store. Small details are better than in our plan: how the page
  reconnects, how an answer is sent only once, and how the device's key is kept.
- **Its answer to "away from home" is not for us.** That is Radius, an account and relay of the maker. The relay [sees everything it passes on][rs119];
  there is no encryption from phone to PC past it. Without Radius the user brings Tailscale or a proxy, as in our plan.
- **It has no notifications on a closed page.** We found no push code in the server, the page, or the Mac and Windows apps (section 6 says how
  we searched). The iPhone and Android question is as open there as here.
- **It does not move sessions between machines.** The agent stays on the server; only the machine and folder in which it
  runs commands change. But the Pi command line and omp both have what we need to move one ourselves: a session file and `--fork <file>`.
- **zookeepr should not support Pi Roam as an agent.** It has no terminal interface, does not share sessions with `pi`, and brings its own terminals. Pi and omp in a
  tab already report status and resume to zookeepr.

**Five to take, in this order:** (1) reconnect rules for the page, (2) every answer has an id and arrives once, (3) the device's key in the page's storage
instead of a cookie, (4) continue a Pi or omp session on another machine, (5) omp's `--restore` after a crash.

## 2. Technical ideas

Effort: S hours, M a day or two, L more. Source paths are links into the commit above. Licence of all of it: MIT, so code may be taken with its notice.

### Web app

| Idea | How they do it | Ours today | Gain | Effort, difficulty | Verdict |
|---|---|---|---|---|---|
| **Reconnect rules made for phones** | Retry after 250 ms, doubling to 5 s; at once when the page is visible again, back online or on another network; an open connection silent for 25 s is replaced after a wake ([`connection.ts`][conn]) | The trial leaves it to the browser's event stream | A phone out of the pocket shows the live screen in a moment, not a frozen one | S; needs a sign of life from the PC every 15 s and tests with a fake clock | **take** |
| **An answer has an id and is sent once** | Each input has a `requestId`; a retry with the same id [counts once][once] | Planned: an age limit on late input. The unknown outcome after a cut is open | No double "yes", no lost answer without a word | S; the gateway keeps the last ids per device | **take** |
| **The device's key in the page's storage, no cookie** | [Kept in `localStorage`, sent with each connection][page]; [no cookie is ever set][ta-signin] | Trial: cookie. Its known fault: another server on the same name, for example a dev server, gets it too | That fault is gone; forged requests from other pages carry nothing | S before slice 2; the event stream must be read with `fetch`, and an installed iPhone app signs in again | **take** |
| **Old page notices a new version** | On each reconnect the page [asks which build is current][sw] and loads again | Not planned | After an update an open page does not speak an old protocol | S | **take** |
| **Count round trips in a test** | A test [delays the page by 80 ms each way][perf] and counts how many requests an open needs one after another | Trial measured with a slow connection by hand | The page stays quick over a mobile network, and nobody has to measure | S; the count, not the time, is checked, so it is not flaky | **take** |
| **Too slow page gets a new picture, not a queue** | More than 256 KiB unconfirmed: no more output until it catches up, then one [fresh screen][sock] | Same idea in the core's credit and the trial's rows | None beyond ours | | have it |
| **Unused devices end by themselves** | A sign-in unused for [400 days ends][signin]; the list shows browser, system and last use; ending it closes open connections at once | List with name, rights, last use, Remove | A phone sold long ago does not stay signed in | S; 90 days fits us better [inferred] | **take** |
| **Keyboard for terminals on Android** | Reads what changed in a hidden field, because keys arrive without a name there ([`keyboard-input.ts`][kbd]); a row with Ctrl, Alt, Esc, Tab, arrows, Paste | An ordinary answer field, better for agents. Typing into a plain shell is open | Shells on the phone work with autocorrect and swipe typing | M; real phones needed | maybe, with the "Terminals" right |
| **libghostty in the browser** | The official wasm build, on the page and [as a headless copy on the server][gwasm] (0.85 MB, 299 kB compressed); a page that does not fit is [scaled down][term] | Rows of text from the PC | None: text that wraps is easier to read on a phone than a shrunk terminal | L | no, our decision stands |
| **Whoever typed last sets the size** | Opening a terminal on the phone changes nothing; [typing takes the size][term] | Fit is a button; the desktop then says "opened on another computer" | Theirs would reflow the desktop at the first answer from a phone | | no |
| **The page starts without a network** | A service worker keeps [the page, never data][sw] | Planned icon and manifest with Tailscale | A quick start and a clear "not reachable" instead of a browser error | S, but only over HTTPS | maybe, with slice 4 |
| **Reach a dev server on the PC** | A port gets [an address of its own][ports], private or public, opened by people or agents, through Radius | Nothing | Look at what the agent built, on the phone | L; without a relay each port needs its own `tailscale serve` address. Careful: such pages must not reach each other ([their rule][origin]) | maybe, later |
| **Relay of the maker** | PC and phone both connect to Radius | Decided: no cloud | | | no |

### Sessions, machines, servers

| Idea | How they do it | Ours today | Gain | Effort, difficulty | Verdict |
|---|---|---|---|---|---|
| **Continue a session on another machine** | Not in roam. `pi --fork <file> --session-id <id>` makes a copy [in the current folder][fork]; omp has the same two flags | Sessions stay where they started | Start on the PC, go on at the server before it is switched off | M for Pi and omp where the project exists on both; L with branch and changes | **take**, after the web app |
| **Go on with a cut-off turn** | omp `--restore`: like resume, and then [finishes the interrupted turn and its subagents][omp]. Roam's agents do so by design ([start pass][startpass]) | The session comes back and waits | After a power cut the work goes on by itself | S to M; it spends quota without a click, so it needs the user's yes | **take** as a setting, off |
| **The agent stays, its hands move** | A session's folder can be [on another machine from the next command on][move] | The agent runs where its files are | One login and one history for all machines | L, and only for agents that let their tools be replaced | no |
| **Windows machine as a server: start by a logon task** | Their machine agent uses a [scheduled task at logon][agentsvc], not yet validated by them. They warn that what the SSH server starts [may end with the connection][job] | Open question of the planned spike | A second way if the first one fails | M as part of the spike | **take into the spike** |
| **A machine behind a router connects out** | [`pi-env agent`][agent] keeps one outgoing connection to Radius | `ssh` only | None without a relay | L | no |
| **Same protocol over any byte stream** | SSH, a local pipe or a relay channel carry [the same frames][proto]; a random word marks where the login's own output ends | The same with `core connect` and the nonce | | | have it |
| **Attach from a byte position** | The holder keeps the last [4 MiB with absolute positions][holder]; a client says where it stopped | The holder's 1 MiB is for crashes; after a cut the core sends an exact repaint | None: a repaint is smaller and exact | | no |
| **Input order beats bulk data** | Answers and keys go [before queued output][sched] | The same in the PTY holder (`core/holder_lane.rs`); the core keeps room for answers apart from output | | | have it |
| **Backup with a check for two writers** | A copy that another machine continued is [marked as diverged][backup]; the switch is still "coming soon" | No copies | Matters only for the move above: a copy must be a copy, with its own id | | rule for the move |
| **Many agents talk to each other by rules** | An [agent network][a2a] per place, one reply per message | Any agent may drive any terminal; the guide says what not to do | Less than it seems: same user, so no wall | L | no |

### The first five

**1. Reconnect rules made for phones (S).** A phone freezes a page in the background, and its connection can look open for minutes although it is dead.
Roam's loop is about 220 lines and does four things: a short first pause (250 ms, then doubling to 5 s, reset once a connection held for 10 s); a try at
once on four events (visible again, back from the browser's cache, online, network changed); a check whether the PC was heard within
25 s, else a new connection; and only one immediate try per wake, so that a PC that is off is not asked without pause. The PC sends a
sign of life every 15 s ([`socket-protocol.ts`][sock]). Each new connection starts with the whole screen. The event stream of our trial reconnects by itself, but it
does not notice a dead connection after a wake [inferred]. The rule belongs in slice 2 (sign of life) and slice 3 (page), as a pure function with a fake clock.

**2. An answer has an id and arrives once (S).** The dangerous moment is a cut after "yes" was sent: did it arrive? Sending again may answer the *next* question;
not sending may leave the agent waiting. Roam gives every input an id made on the page, and the second one with that id does nothing. For us: the page keeps an
unconfirmed answer visible as "not sent yet", asks again with the same id, and the gateway answers "had it". Two additions of ours [inferred]: the answer also names the
`seq` of the agent's status that the page showed, so an answer to an old question is refused, and the planned age limit stays.

**3. The device's key in the page's storage (S, but before slice 2).** A cookie is sent to every port of the same name. `spikes/w-web.md` section 3 calls this
harmless, as such a server runs as the user. But a dev server may be somebody else's code, and with the cookie it could speak as the phone. Storage belongs to one address
*with* its port. For the sealed `http` way at home the page must keep a key of its own anyway, so both ways would work alike [inferred].
Price: `EventSource` cannot send the key, so the stream is read with `fetch`; script on the page could read the key, so the strict CSP of the trial is a must; an
installed iPhone app does not get it and shows the QR sign-in once more.

**4. Continue a session on another machine (M, then L).** The steps for Pi: copy the session's `.jsonl` to the other environment, run `pi --fork <file>
--session-id <new id>` in the right worktree. Pi writes a new session there with [the new folder and the old history][fork] and leaves the first alone; omp
documents the same two flags and copies the session's artifacts too. zookeepr already chooses the id, knows the environments, and can send files to a server.
First version: the project exists on both sides, the agent is idle, and only the conversation goes; the window says that uncommitted work stays. Three rules:
only the user's click starts it, because a transcript holds whatever the agent saw; by default only *from* this computer to a
server, as a server is trusted less; and it is a copy, never "the same session" in two places. **Open:** Claude Code, Codex and OpenCode (not
looked at), whether the login on the other side has the same model, and how an agent copes with old absolute paths.

**5. omp goes on after a crash (S to M).** omp has `--restore <id>`: it opens the session, closes what was cut off, repeats or continues the turn, and starts
interrupted subagents again. It does nothing where the last turn was finished or the user stopped it. The [omp documentation][omp] says that omp announces the ability to the terminal
(`omp_restore=1`, an OSC 1337 variable). We would use it only for terminals that were *lost*, and only if a setting says so, because it
works and costs without a click. **Open:** omp's own resume report (OSC 7577) wins over our table today, so the reported command would need the other flag.
Pi has no such flag.

## 3. UI ideas

| Idea | How they do it | Ours today | Gain | Effort | Verdict |
|---|---|---|---|---|---|
| Sign in another device from any signed-in page | A one-time link and QR in the settings, [10 minutes, a new one replaces the old][signin] | QR only in the desktop app | A tablet without going to the PC | S | no: only the desktop should hand out access |
| Say why a link does not work elsewhere | On a `localhost` address the page says so and [offers the ways out][signin] | To be designed | Fewer dead QR codes when Tailscale is off | S | take |
| Used link, but still signed in | "You're already signed in", with Continue | To be designed | No fear after opening the old link again | S | take |
| Connection shown as one small sign | Amber while connecting, red when offline; what was there stays visible | Servers: cached list with the reason | The same words on the phone | S | take |
| Sign out asks in place | The question opens at the button, no dialog | Dialogs | Little | S | maybe |
| Watching only | A viewer's keys go nowhere, and the footer says "Watching only" | The "Read" right is planned | Clear why typing does nothing | S | take |
| Chat, panes, file view, plugins, roles for other people | The heart of roam | Non-goals (D2) | | L | no |

## 4. What we do better, or on purpose otherwise

- **Every agent, not one.** Roam has only its own agent; Claude Code, Codex, omp and the `pi` command line do not appear in it.
- **"Needs you" is known.** zookeepr shows blocked, done and failed from the agent's own report. In roam a session is working, failed or unread; its value
  ["needs-you" is set by nothing yet][needs], and questions are in a separate inbox.
- **WSL and Windows.** Roam's Windows version is called experimental, its server there [has no SSH hosts][sshwin], and we found nothing about WSL distros as machines.
- **Terminals outlive an update of the holder's program.** Under their machine agent's service, a restart or upgrade [ends the kept terminals][job]; our holders
  have a unit of their own.
- **No open door by default, no account, no relay.** Roam also listens on this computer only, until told otherwise.
- **Rights against accidents.** Roam has roles, but an agent has the full power of the user in the shell, and sandboxing is ["coming"][post]. We
  say the same in `docs/security.md`.
- **A lost holder socket.** Theirs [recreates it][holder]; ours ends its programs when no core is connected, since nothing could reach them. Ours is on purpose
  (a removed instance leaves nothing behind); the usual cause, the login folder deleted at logout, is avoided by both.
- **Prices of their way:** Node 26 is shipped along, one process per session, and the page needs Safari 26.2 or newer.

**Should zookeepr support roam?** No entry in the agent list. "Roam does not yet offer a good terminal interface" ([their words][post]). Who wants both can add `pi-roam server` under
`[[programs]]`; it stays in the foreground of its tab [inferred from its README]. `pi-roam` alone puts a server in the background, and one started in a tab may
end with the tab, surely on Windows, where a tab's processes end together [inferred, not tried]. Look again if a terminal client appears or if it opens `pi` sessions.

**omp has its own answer already.** `/collab` shows a running omp session in a browser, with a QR code, sealed so that its relay [cannot read it][collab]. Anyone
can use it in a zookeepr tab today. It is a relay of omp's maker, so zookeepr should not switch it on or hand out its links. Its design is a good
pattern, though: a read-only link and a full link differ by a second secret.

## 5. Close, quit, reboot, update: what survives

| Event | Pi Roam | zookeepr |
|---|---|---|
| Close the page or window | Agents and terminals go on | The same |
| Connection lost | The same; the page gets the whole screen again | The same |
| Server or core crashes | A supervisor starts it again; terminals run on; agents [continue unfinished runs][startpass] | Any client starts it again; terminals and agents run on without a break |
| Server or core restarts, update | Terminals run on, the agent's work resumes from its last saved step | Everything runs on, screens are exact |
| Quit the program | `pi-roam stop` ends the server and its agents; kept terminals have processes of their own and run on [inferred] | Quit leaves them; "Quit and stop all terminals" ends them and brings them back at the next start |
| Reboot | Conversations are in a database, terminals are gone. The Mac app can start at login; for the plain server we found no such thing | Terminals start again, agents resume their sessions |
| Another machine | Restoring a whole backup is written but [not switched on][backup] | Nothing |
| Update of the program | Builds lie side by side, the old one stays until nothing runs from it ([install][inst]) | The same with versioned copies |

## 6. Read and not read

**Read in full or nearly so.** Documentation: `roam`, `index`, `cli-integration`, `tmux`, `security`, `sessions`, `containerization`, `how-pi-works`, `session-format`, `rpc`,
`rpc-extension-ui`, `environment-variables`, `windows`, `termux`, `configuration`, `usage`, `sdk`; `settings`, `cli` and `json` in large part; of `extensions` the lifecycle and
events; of `terminal-setup` the parts on status, resume and multiplexers; of `durable` storing, resuming and signals.
Source: `apps/roam/README.md`, `docs/install.md`, `docs/radius-sharing.md`, the task part of `docs/README.md`, a third of `docs/sessions.md`; the READMEs of the plugins sign-in,
radius, terminals, ports, environments, ssh, backup, public-address, agent-to-agent; `packages/env` README, `protocol.md`, `agent.md`, `http.md` and
the holder; in code the terminal socket, viewer, session and keyboard, device and owner link, relay link and messages, service worker, page start, reconnect loop.
Also the [announcement][post], [Radius Roaming][radius], [one user's report with a phone][flavio], and omp's bundled documentation on
collab, session operations and the command line (version 19.8.14).

**Only searched or skimmed:** `target-api.md` (190,000 words), `base.md`, `page.md`, `performance.md`, the Mac and Windows apps' READMEs, Pi's changelog (latest part), and Chord's and Durable's
design documents. "No notifications" rests on a search of server, page and both apps for push, service worker and system notification calls.

**Not read:** the pages on models, providers, subscriptions, themes, keybindings, packages, skills, prompts, MCP, code mode, compaction, message types and single RPC commands were
at most opened, as they do not touch the question.

**Could not be read:** Radius itself, relay and account service, is not published, so what it stores is known only from Pi's side. Their issue tracker (Linear) is closed.
`https://pi.dev/roam` needs JavaScript and gave only its title. The site has no `llms.txt` or sitemap; the page list comes from its navigation.

**Open questions.** Does our event stream notice a dead connection on a real phone after an hour in the pocket? Does a Windows logon task run agents as well as an
SSH login does? Do Claude Code and Codex open a session file that was copied from another machine?

[repo]: https://github.com/earendil-works/pi/tree/99807607b652a36197568751315ed14405b5c9d4
[roam]: https://docs.earendil.com/pi/latest/roam
[post]: https://earendil.com/posts/pi-roam
[radius]: https://radius.earendil.com/docs/roaming.md
[flavio]: https://flaviocopes.com/pi-roam
[rs119]: https://github.com/earendil-works/pi/blob/99807607b652a36197568751315ed14405b5c9d4/apps/roam/docs/radius-sharing.md#L119
[conn]: https://github.com/earendil-works/pi/blob/99807607b652a36197568751315ed14405b5c9d4/packages/chord/src/surfaces/connection.ts#L10
[once]: https://github.com/earendil-works/pi/blob/99807607b652a36197568751315ed14405b5c9d4/apps/roam/docs/sessions.md?plain=1#L681
[page]: https://github.com/earendil-works/pi/blob/99807607b652a36197568751315ed14405b5c9d4/apps/roam/src/web/page.tsx#L6
[ta-signin]: https://github.com/earendil-works/pi/blob/99807607b652a36197568751315ed14405b5c9d4/apps/roam/docs/target-api.md?plain=1#L4922
[sw]: https://github.com/earendil-works/pi/blob/99807607b652a36197568751315ed14405b5c9d4/apps/roam/src/web/public/sw.js#L3
[perf]: https://github.com/earendil-works/pi/blob/99807607b652a36197568751315ed14405b5c9d4/apps/roam/docs/performance.md?plain=1#L183
[sock]: https://github.com/earendil-works/pi/blob/99807607b652a36197568751315ed14405b5c9d4/apps/roam/plugins/terminals/socket-protocol.ts#L12
[signin]: https://github.com/earendil-works/pi/blob/99807607b652a36197568751315ed14405b5c9d4/apps/roam/plugins/sign-in/README.md?plain=1#L60
[kbd]: https://github.com/earendil-works/pi/blob/99807607b652a36197568751315ed14405b5c9d4/apps/roam/plugins/terminals/keyboard-input.ts#L1
[gwasm]: https://github.com/earendil-works/pi/blob/99807607b652a36197568751315ed14405b5c9d4/apps/roam/plugins/terminals/vendor/ghostty/README.md
[term]: https://github.com/earendil-works/pi/blob/99807607b652a36197568751315ed14405b5c9d4/apps/roam/plugins/terminals/README.md?plain=1#L67
[ports]: https://github.com/earendil-works/pi/blob/99807607b652a36197568751315ed14405b5c9d4/apps/roam/plugins/ports/README.md
[origin]: https://github.com/earendil-works/pi/blob/99807607b652a36197568751315ed14405b5c9d4/packages/env/daemon/src/agent/origin.rs#L1
[fork]: https://github.com/earendil-works/pi/blob/99807607b652a36197568751315ed14405b5c9d4/packages/coding-agent/src/core/session-manager.ts#L1863
[omp]: https://github.com/can1357/oh-my-pi/blob/main/docs/session-operations-export-share-fork-resume.md
[collab]: https://github.com/can1357/oh-my-pi/blob/main/docs/collab.md
[startpass]: https://github.com/earendil-works/pi/blob/99807607b652a36197568751315ed14405b5c9d4/apps/roam/docs/target-api.md?plain=1#L4556
[move]: https://github.com/earendil-works/pi/blob/99807607b652a36197568751315ed14405b5c9d4/apps/roam/plugins/environments/README.md?plain=1#L52
[agentsvc]: https://github.com/earendil-works/pi/blob/99807607b652a36197568751315ed14405b5c9d4/packages/env/docs/agent.md?plain=1#L247
[agent]: https://github.com/earendil-works/pi/blob/99807607b652a36197568751315ed14405b5c9d4/packages/env/docs/agent.md
[job]: https://github.com/earendil-works/pi/blob/99807607b652a36197568751315ed14405b5c9d4/packages/env/docs/protocol.md?plain=1#L295
[proto]: https://github.com/earendil-works/pi/blob/99807607b652a36197568751315ed14405b5c9d4/packages/env/docs/protocol.md
[holder]: https://github.com/earendil-works/pi/blob/99807607b652a36197568751315ed14405b5c9d4/packages/env/daemon/src/kept/holder.rs#L23
[sched]: https://github.com/earendil-works/pi/blob/99807607b652a36197568751315ed14405b5c9d4/packages/env/docs/protocol.md?plain=1#L67
[backup]: https://github.com/earendil-works/pi/blob/99807607b652a36197568751315ed14405b5c9d4/apps/roam/plugins/backup/README.md?plain=1#L28
[a2a]: https://github.com/earendil-works/pi/blob/99807607b652a36197568751315ed14405b5c9d4/apps/roam/plugins/agent-to-agent/README.md
[needs]: https://github.com/earendil-works/pi/blob/99807607b652a36197568751315ed14405b5c9d4/apps/roam/docs/target-api.md?plain=1#L4260
[sshwin]: https://github.com/earendil-works/pi/blob/99807607b652a36197568751315ed14405b5c9d4/apps/roam/plugins/ssh/README.md?plain=1#L77
[inst]: https://github.com/earendil-works/pi/blob/99807607b652a36197568751315ed14405b5c9d4/apps/roam/docs/install.md?plain=1#L282
