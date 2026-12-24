# Acceptance criteria: Linux servers over SSH

Area **SSH**, for alpha 6. Source: DECISIONS.md "Linux servers over SSH (user and agent, 2026-12-24)", which wins, and the
tables of `docs/spikes/f-ssh.md`, whose sections (§) and threats (T1 to T9) the *Source* column names.

- **Test** names the slice that writes the proof (`docs/spikes/f-ssh.md`, "The slices") until there is one. The slice then puts its
  pointers there in place of the word; `just e2e-coverage` lists the criteria still without a test.
- **Where they run.** `integration`: the testkit's `Sshd` and `Relay` (`docs/testing/E2E.md` §2.15), without a network. What needs a
  real login manager runs in `crates/zookeepr-testkit/tests/ssh_lifetime.rs` against a real server (`docs/testing/E2E.md` §5.3a).
- **Texts** in quotation marks are the report's; `docs/ui/ui-spec.toml` has the exact ones. How a dialog or a state looks is in
  `docs/ui/ACCEPTANCE.md`.
- **Elsewhere already**: AC-ENV-15 and AC-ENV-24 (whose a record is, T8), AC-ENV-25 (no path of a server is opened here, T1),
  AC-ERR-07 (a server gets none of the app's errors, T4).

## A. The core on a server

| ID | Statement | Verify | Test | Source | M |
|---|---|---|---|---|---|
| AC-SSH-01 | On a server where linger is on for the user, a core started from a login over SSH (`SSH_CONNECTION` is set) is a user unit with its run dir in `$XDG_RUNTIME_DIR`. 14 s after the last logout, and after a killed `ssh`, the core and a program in a terminal still run, and `core status` says `durable`. | integration | Slice A, H | §2 | Alpha 6 |
| AC-SSH-02 | Without linger the core and its PTY holders are started by `setsid` with the run dir `<state>/run`, so they stay in the login's session. 14 s after the last logout, and after a killed `ssh`, the core and a program in a terminal still run and `core status` says `durable`: for a normal user and for root. | integration | Slice A, H | §2 | Alpha 6 |
| AC-SSH-03 | Without linger, where logind ends a user's processes at logout (`KillUserProcesses` and not in `KillExcludeUsers`), the core says `degraded` with the warning `logout_ends_terminals`. For root, whom logind spares by default, it says `durable`. | integration | Slice A, H | §2 | Alpha 6 |
| AC-SSH-04 | The start rule is one table over: login over SSH or not, linger, `KillUserProcesses`, `KillExcludeUsers`, `KillOnlyUsers`, a user systemd manager or none. Without `SSH_CONNECTION` every row gives what it gave before servers existed. | unit | Slice A | §2 | Alpha 6 |
| AC-SSH-05 | On a server without systemd a terminal's program outlives the connection that started its core. | integration | Slice A | §2 | Alpha 6 |
| AC-SSH-06 | A login that has `XDG_RUNTIME_DIR` finds the core that runs with its run dir in the state dir: the CLI and the bridge reach it, and no second core starts. | integration | Slice A | §2 | Alpha 6 |
| AC-SSH-07 | When a core that was started without linger ends, its PTY holders and their programs go on, and the next core takes them over. | integration | Slice A | §2 | Alpha 6 |
| AC-SSH-08 | A new `hello` with the id of an app closes that app's older connection before anything else is answered. A key and a request sent over the older one during a cut have no effect once the network is back, whether or not the tab was attached again. | integration | Slice A | §3 | Alpha 6 |
| AC-SSH-09 | A `hello` with another app's id, or with none (an older app, the CLI), closes nothing: two computers use one core at once. | integration | Slice A | §3, §7 | Alpha 6 |
| AC-SSH-10 | The bridge of a replaced connection ends on the server at once. | integration | Slice A | §3 | Alpha 6 |
| AC-SSH-11 | After a restart of the server its core starts as `class=Reboot` with the first connection: an agent with a saved session comes back with its resume arguments, one without starts fresh, a shell comes back, and a command comes back as a shell and is not run again. Before that connection no process of zookeepr runs, also with linger on. | integration | Slice A, H | §2 | Alpha 6 |

## B. The connection

| ID | Statement | Verify | Test | Source | M |
|---|---|---|---|---|---|
| AC-SSH-12 | One start of `ssh`, so one sign-in, checks the server, installs the core where it is missing and then is the bridge. The second connection finds it (`ok`) and sends no binary. | integration | Slice B | §1 | Alpha 6 |
| AC-SSH-13 | The remote script answers `ok`, `deployed`, `corrupt` (one bit flipped; the stream ends early), `noexec` (a home that runs no programs) or the system's own words for a full disk. Whenever it does not end in `ok` or `deployed`, nothing is published, no temporary file stays, and the next connection installs the core. | integration | Slice B | §1 | Alpha 6 |
| AC-SSH-14 | Whatever the login shell prints before the first answer, NUL and invalid UTF-8 included, is skipped, for bash, zsh, fish and tcsh as login shells. After 64 KiB without an answer the connection ends, and the error shows the first lines it got. | integration; unit | Slice B | §1 | Alpha 6 |
| AC-SSH-15 | After the first answer the stream is clean both ways: every byte value arrives unchanged, and the app sends nothing before the answer to the step before. | integration | Slice B | §1 | Alpha 6 |
| AC-SSH-16 | The bridge on the server reaches the user's own core whatever `ZOOKEEPR_*` variables the login brings. | integration | Slice B | §1 | Alpha 6 |
| AC-SSH-17 | The arguments of `ssh` are the ones of §4, with the destination and one command after `--`. With a user config that sets `RequestTTY force`, `RemoteCommand`, `ForwardAgent`, `LocalForward`, `LocalCommand` and `StdinNull` the connection still works, also through a jump host. | integration; unit | Slice B | §4 | Alpha 6 |
| AC-SSH-18 | On the server a login of zookeepr has no `SSH_AUTH_SOCK`, and no port of either machine is forwarded, also where the user's config asks for both. | integration | Slice B | §4, DECISIONS | Alpha 6 |
| AC-SSH-19 | An address that is empty, starts with `-`, has white space or a control character, or is longer than 512 bytes is refused before `ssh` runs, with a sentence that says why. | unit | `crates/zookeepr-app/src/vm/server.rs::tests::a_destination_is_what_ssh_takes_but_never_an_option` | §4 | Alpha 6 |
| AC-SSH-20 | `ssh` is `%SystemRoot%\System32\OpenSSH\ssh.exe` on Windows and the first `ssh` on `PATH` on Linux. Where it is missing or older than 8.4 the app says how to install it and runs no other program. | unit | Slice B | §4 | Alpha 6 |
| AC-SSH-21 | A connection the app makes by itself (at its start, after a loss) has `BatchMode=yes`, so no question can appear. Only the user's click connects without it. | integration; unit | Slice B | §4 | Alpha 6 |
| AC-SSH-22 | What `ssh` says and how it exits gives the reason: sign-in needed, unknown host, changed host key, not reachable (no name, no route, refused, timed out), a system the core does not run on, not installed, lost. | integration; unit | Slice B | §4, §6 | Alpha 6 |
| AC-SSH-23 | A connection whose network is cut ends within 20 s, and a new one works while the old one is still cut. | integration | Slice B, F | §3 | Alpha 6 |
| AC-SSH-24 | Installing fails 45 s after the last progress, never while bytes still pass: 11 MB at 2 Mbit/s are installed. | unit | Slice B | §1 | Alpha 6 |
| AC-SSH-25 | Which core stays: the same protocol and the same or a newer version connects and changes nothing; an older one is restarted when idle, else offered; an older core of another protocol gets the update banner; a newer one of another protocol gets "*name* runs a newer zookeepr. Update zookeepr on this PC." and no restart is offered. | unit | Slice B | §7 | Alpha 6 |
| AC-SSH-26 | A server that is not Linux on x86_64 gets nothing installed, and the text names its processor or system. | integration | Slice B, F | §7 | Alpha 6 |

## C. Questions

| ID | Statement | Verify | Test | Source | M |
|---|---|---|---|---|---|
| AC-SSH-27 | `ssh`'s questions for a passphrase, a password and a second factor appear in the window, and the answer goes to `ssh` once. Without an answer the sign-in fails and is not repeated. | integration; ui | Slice C | §4 | Alpha 6 |
| AC-SSH-28 | For an unknown host the window shows the name, the key type and the fingerprint, and sends that fingerprint, not `yes`. `ssh` writes `known_hosts`; zookeepr writes it never. | integration; ui | Slice C | §4 | Alpha 6 |
| AC-SSH-29 | For a changed host key the window has no button that accepts it. It shows the new fingerprint and `ssh-keygen -R <host>` to copy. | ui | Slice C, F | §4 | Alpha 6 |
| AC-SSH-30 | Only a question that starts with `Enter passphrase for key` is shown as one for a passphrase. Any other text is "*name* asks:" with control and hidden characters removed. | unit | Slice C | §4 | Alpha 6 |
| AC-SSH-31 | The way from `ssh` to the window is a socket only the user can open, with a token that is good for one connection. A caller without the token gets nothing and causes no dialog, and the socket goes away with the connection. | integration | Slice C | §4 | Alpha 6 |
| AC-SSH-32 | No answer appears in `app.log`, `core.log`, a kept error, a file, a process's arguments or a `Debug` text. | integration; unit | Slice C | §4 | Alpha 6 |

## D. A server that means harm

| ID | Statement | Verify | Test | Source | M |
|---|---|---|---|---|---|
| AC-SSH-33 | An image that a server names as a project's or a group's icon is not opened here, whatever its path: it has its default icon. | unit | `crates/zookeepr-app/src/conn/env/records_tests.rs::a_servers_image_icon_is_never_loaded_here` | T2 | Alpha 6 |
| AC-SSH-34 | `app.activate` works from the cores of this computer only, not from a server. A terminal of a server that asks for the focus gets it while that server is selected, and raises the window once in 5 s at most. Else its tab gets a mark until the user sees it: the window is not raised and the keyboard focus stays. | unit; ui | `crates/zookeepr-app/src/vm/trust.rs::tests::a_server_raises_the_window_only_while_it_is_selected`; `crates/zookeepr-app/src/conn/env/limits_tests.rs::what_is_not_a_servers_to_decide_is_dropped`; `crates/zookeepr-app/tests/ui/hostile_server.rs::a_server_takes_the_focus_only_while_it_is_selected` | T3 | Alpha 6 |
| AC-SSH-35 | What waits for the app from one core is limited to about 32 MiB of memory. A core that sends faster than the app reads is made to wait; the other environments, input and painting go on. A paint of a server makes no mirror larger than 2048 x 1024 cells. | unit; ui | `crates/zookeepr-app/src/conn/inbox.rs::tests::a_link_with_too_much_here_waits_until_the_batch_is_done_with`; `crates/zookeepr-app/src/conn/env/limits_tests.rs::a_paint_of_a_server_has_the_size_of_a_screen_at_most`; `crates/zookeepr-app/tests/ui/hostile_server.rs::a_flood_of_a_server_leaves_the_window_its_turns` | T5 | Alpha 6 |
| AC-SSH-36 | A terminal of a server whose id another environment has is not listed, whichever of them names it first, and never gets that one's view, input, paste or actions. Worktrees and projects are looked up in their own environment only. | unit; ui | `crates/zookeepr-app/src/conn/env/limits_tests.rs::a_server_cannot_have_another_environments_terminal`; `crates/zookeepr-app/tests/ui/hostile_server.rs::a_terminal_id_belongs_to_one_environment` | T6 | Alpha 6 |
| AC-SSH-37 | Keys and names of agents from a core are limited in length and number, each server's to 16, and a server renames none that another core named. | unit | `crates/zookeepr-app/src/vm/tabs/harness.rs::tests::a_core_cannot_have_names_kept_without_end`; `crates/zookeepr-app/src/conn/env/limits_tests.rs::a_server_names_a_few_harnesses_and_renames_none` | T7 | Alpha 6 |
| AC-SSH-38 | A server raises ten notifications at once and then one every 5 s, however many terminals it invents, and each names its server, also for a terminal the app does not know. | unit | `crates/zookeepr-app/src/vm/attention_server_tests.rs::a_server_that_invents_terminals_is_limited_as_a_whole`; `crates/zookeepr-app/src/vm/attention_server_tests.rs::a_servers_notification_always_names_it` | T9 | Alpha 6 |
| AC-SSH-61 | Clearing the errors on a server leaves the app's own. A question that a server's agents have opens only while that server is selected, or on a click that leads to it. The paths it completes in the add-project step are Linux paths of its own, never a share or a drive of this computer. | unit; ui | `crates/zookeepr-app/src/conn/env/limits_tests.rs::what_is_not_a_servers_to_decide_is_dropped`; `crates/zookeepr-app/src/conn/env/limits_tests.rs::a_server_completes_no_path_of_this_computer`; `crates/zookeepr-app/tests/ui/hostile_server.rs::a_server_takes_the_focus_only_while_it_is_selected` | T10 | Alpha 6 |
| AC-SSH-62 | Of a server at most 500 terminals, 500 projects and 2000 worktrees are kept, and no text longer than 4096 bytes. Its link ends when more than 1024 requests are unanswered or 256 MiB wait to be read by it. What a busy core sends comes unchanged. | unit | `crates/zookeepr-app/src/conn/env/limits_tests.rs::a_server_cannot_list_without_end`; `crates/zookeepr-app/src/conn/env/limits_tests.rs::no_message_brings_a_long_text`; `crates/zookeepr-app/src/conn/env/limits_tests.rs::a_server_that_never_answers_loses_its_link`; `crates/zookeepr-app/src/conn/env/limits_tests.rs::a_server_that_never_reads_loses_its_link`; `crates/zookeepr-app/src/conn/env/limits_tests.rs::an_honest_message_is_not_touched` | T11 | Alpha 6 |

## E. Servers in the window

| ID | Statement | Verify | Test | Source | M |
|---|---|---|---|---|---|
| AC-SSH-39 | A server is `[servers.<key>]` with `destination` and an optional `name`. The key is made from the host when it is added (`a-z`, `0-9` and `-`, 1 to 32, free), and never changes. An entry with another key or a refused address is a problem of `config.toml` and is not connected; the other entries work. | unit | Slice E | §6 | Alpha 6 |
| AC-SSH-40 | A server is added with one field. An address that is refused, or is there already, is said at the field, and nothing is saved. | ui | Slice E | §4, §6 | Alpha 6 |
| AC-SSH-41 | Order, selection, hidden state and snapshot stay when a server's name or address changes. One machine under two users is two servers. | unit; ui | Slice E | §6 | Alpha 6 |
| AC-SSH-42 | Removing a server says what still runs there, ends the connection and deletes the entry and its snapshot. Nothing on the server changes unless "Also remove zookeepr from *name*" is ticked, which it is not at first. | ui | Slice E | §7 | Alpha 6 |
| AC-SSH-43 | With that option the core stops, and its folder, its state, its command link and what the agent setup added are gone from the server; nothing else is. | integration | Slice E | §7 | Alpha 6 |
| AC-SSH-44 | Adding a server where the user signs in as root says once that agents there can change everything on it, and does not refuse. | ui | Slice E | §5, DECISIONS | Alpha 6 |
| AC-SSH-45 | A server never gets the user's `[shell]` paths: its core is told `auto`. | unit | Slice E | §6 | Alpha 6 |
| AC-SSH-46 | Usage, agent updates, the agent setup and its session hook work on a server as in a distro, with the server's own logins and files. No login or token leaves either machine. | integration | Slice E | §6 | Alpha 6 |
| AC-SSH-47 | Journey: add a server, create a project and run an agent and a shell there, close the window and open it again, find both running, then remove the server. | integration | Slice E | §8 | Alpha 6 |

## F. States and bad networks

| ID | Statement | Verify | Test | Source | M |
|---|---|---|---|---|---|
| AC-SSH-48 | Each state has its text and its button: connecting, installing, sign in needed, unknown host, identity changed, not reachable, another processor, a newer zookeepr there. | ui | Slice F | §4, §7, §8 | Alpha 6 |
| AC-SSH-49 | A lost or unreachable server is tried again after 0, 1, 2, 5, 10 and then every 30 s. A refused sign-in, an unknown or changed host and a system without a core wait for the user. | unit | Slice F; so far `crates/zookeepr-app/src/vm/server.rs::tests::only_what_may_pass_by_itself_is_tried_again` | §3, DECISIONS | Alpha 6 |
| AC-SSH-50 | While a server is away its tree stays, also after a restart of the app, and nothing typed or clicked then is sent later. | ui | Slice F | §3, §8 | Alpha 6 |
| AC-SSH-51 | After a cut of the network the terminals, their programs and their text are there again, and nothing the user did before the cut runs twice. | integration | Slice F | §3 | Alpha 6 |
| AC-SSH-52 | On a slow connection (10 Mbit/s, 150 ms round trip) 20 MB of output end in a repaint of the last screen instead of a backlog, and a request meanwhile is answered. | integration | Slice F | §1, D23 | Alpha 6 |
| AC-SSH-53 | At its start the app connects every server that is not hidden, side by side: one that does not answer delays no other environment. Nothing is booted by it. | unit; integration | Slice F | §6 | Alpha 6 |
| AC-SSH-54 | After a restart of a server the app says that its agents come back when zookeepr connects, and they do. | integration | Slice F | §2, DECISIONS | Alpha 6 |
| AC-SSH-55 | Where the core says `logout_ends_terminals`, the app says that programs end when the user disconnects, and offers to turn linger on. Only that click changes the server; where it is not allowed, the command to run there is shown. | ui; integration | Slice F | §2, DECISIONS | Alpha 6 |
| AC-SSH-56 | The tray and the closing dialog count and name a server's agents and terminals as those of the other environments. | ui | Slice F | §6 | Alpha 6 |

## G. Files and links

| ID | Statement | Verify | Test | Source | M |
|---|---|---|---|---|---|
| AC-SSH-57 | Text and paths pasted into a server's terminal are quoted for a POSIX shell, whatever program the terminal runs. | unit | Slice G | §6 | Alpha 6 |
| AC-SSH-58 | A pasted picture, and pasted or dropped files of up to 8 MiB each, are uploaded, and their paths on the server are pasted. A larger file or a folder pastes nothing and says why. | integration; ui | Slice G | §6 | Alpha 6 |
| AC-SSH-59 | A click on a link to `localhost`, `127.0.0.1` or `[::1]` in a server's terminal opens nothing and says "This address is on *name*, not on this PC." | unit; ui | Slice G | §6 | Alpha 6 |
| AC-SSH-60 | For a server "Open in the file manager" and an image as project icon are not offered. Adding a project completes the typed path from the server's own folders. | ui | Slice G | §6 | Alpha 6 |

## Coverage

| Rule of the decision | Criteria |
|---|---|
| An environment with a key that never changes; `[shell]` not sent | AC-ENV-15, AC-SSH-39, AC-SSH-41, AC-SSH-45 |
| The connection says whose something is | AC-ENV-24, AC-SSH-36 |
| The system's `ssh`, one connection, nothing stored | AC-SSH-12, AC-SSH-17, AC-SSH-20, AC-SSH-28, AC-SSH-32 |
| No agent and no port forwarded | AC-SSH-18 |
| Only a click may ask; known hosts | AC-SSH-21, AC-SSH-27, AC-SSH-28, AC-SSH-29, AC-SSH-49 |
| A core outlives its login; `degraded` and the offer | AC-SSH-01, AC-SSH-02, AC-SSH-03, AC-SSH-04, AC-SSH-05, AC-SSH-55 |
| After a restart agents wait for the connection | AC-SSH-11, AC-SSH-54 |
| A new `hello` closes the older connection | AC-SSH-08, AC-SSH-09 |
| What a server sends decides nothing here | AC-ENV-25, AC-ERR-07, AC-SSH-33, AC-SSH-34, AC-SSH-35, AC-SSH-36, AC-SSH-37, AC-SSH-38, AC-SSH-61, AC-SSH-62 |
| An older app never replaces a server's core | AC-SSH-25 |
| Root is allowed, and said | AC-SSH-44 |
