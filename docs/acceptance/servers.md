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
| AC-SSH-01 | On a server where linger is on for the user, a core started from a login over SSH (`SSH_CONNECTION` is set) is a user unit with its run dir in `$XDG_RUNTIME_DIR`. 14 s after the last logout, and after a killed `ssh`, the core and a program in a terminal still run, and `core status` says `durable`. | integration | `crates/zookeepr-testkit/tests/ssh_lifetime.rs::with_linger_the_core_is_a_user_unit_that_stays` | §2 | Alpha 6 |
| AC-SSH-02 | Without linger the core and its PTY holders are started by `setsid` with the run dir `<state>/run`, so they stay in the login's session. 14 s after the last logout, and after a killed `ssh`, the core and a program in a terminal still run and `core status` says `durable`: for a normal user and for root. | integration | `crates/zookeepr-testkit/tests/ssh_lifetime.rs::without_linger_the_core_outlives_a_killed_connection`, `::for_root_the_core_outlives_a_closed_connection` | §2 | Alpha 6 |
| AC-SSH-03 | Without linger, where logind ends a user's processes at logout (`KillUserProcesses` and not in `KillExcludeUsers`), the core says `degraded` with the warning `logout_ends_terminals`. For root, whom logind spares by default, it says `durable`. | integration | `crates/zookeepr-testkit/tests/ssh_lifetime.rs::where_logind_ends_a_users_processes_the_core_says_so`, `::for_root_the_core_outlives_a_closed_connection` | §2 | Alpha 6 |
| AC-SSH-04 | The start rule is one table over: login over SSH or not, linger, `KillUserProcesses`, `KillExcludeUsers`, `KillOnlyUsers`, a user systemd manager or none. Without `SSH_CONNECTION` every row gives what it gave before servers existed. | unit | `crates/zookeepr/src/ipc/launch/detach_tests.rs::an_ssh_login_starts_what_outlives_it`; `crates/zookeepr/src/ipc/launch/detach_tests.rs::logind_spares_and_names_users`; `crates/zookeepr/src/ipc/launch/detach_tests.rs::only_an_ssh_login_to_a_linux_host_counts_and_what_it_starts_knows_it` | §2 | Alpha 6 |
| AC-SSH-05 | On a server without systemd a terminal's program outlives the connection that started its core. | integration | `crates/zookeepr-testkit/tests/ssh_core.rs::a_core_outlives_its_login_and_every_other_login_finds_it` | §2 | Alpha 6 |
| AC-SSH-06 | A login that has `XDG_RUNTIME_DIR` finds the core that runs with its run dir in the state dir: the CLI and the bridge reach it, and no second core starts. | integration | `crates/zookeepr-testkit/tests/ssh_core.rs::a_core_outlives_its_login_and_every_other_login_finds_it`; `crates/zookeepr/src/layout/sys.rs::tests::an_ssh_login_without_linger_puts_the_run_dir_in_the_state_dir` | §2 | Alpha 6 |
| AC-SSH-07 | When a core that was started without linger ends, its PTY holders and their programs go on, and the next core takes them over. | integration | `crates/zookeepr-testkit/tests/ssh_core.rs::a_core_outlives_its_login_and_every_other_login_finds_it`; `crates/zookeepr/tests/launch.rs::a_core_starts_where_its_holders_are` | §2 | Alpha 6 |
| AC-SSH-08 | A new `hello` with the id of an app closes that app's older connection before anything else is answered. A key and a request sent over the older one during a cut have no effect once the network is back, whether or not the tab was attached again. | integration | `crates/zookeepr-testkit/tests/ssh_core.rs::what_an_app_sent_before_a_cut_does_nothing_after_it_is_back`; `crates/zookeepr/tests/fast_serve.rs::a_new_hello_of_an_app_closes_its_older_connection` | §3 | Alpha 6 |
| AC-SSH-09 | A `hello` with another app's id, or with none (an older app, the CLI), closes nothing: two computers use one core at once. | integration | `crates/zookeepr-testkit/tests/ssh_core.rs::what_an_app_sent_before_a_cut_does_nothing_after_it_is_back`; `crates/zookeepr/tests/fast_serve.rs::a_new_hello_of_an_app_closes_its_older_connection` | §3, §7 | Alpha 6 |
| AC-SSH-10 | The bridge of a replaced connection ends on the server at once. | integration | `crates/zookeepr-testkit/tests/ssh_core.rs::what_an_app_sent_before_a_cut_does_nothing_after_it_is_back` | §3 | Alpha 6 |
| AC-SSH-11 | After a restart of the server its core starts as `class=Reboot` with the first connection: an agent with a saved session comes back with its resume arguments, one without starts fresh, a shell comes back, and a command comes back as a shell and is not run again. Before that connection no process of zookeepr runs, also with linger on. | integration | `crates/zookeepr-testkit/tests/ssh_reboot.rs::a_restarted_server_waits_for_the_connection_and_then_resumes` | §2 | Alpha 6 |
| AC-SSH-61 | A core that somebody at the server itself started, in a unit of a user manager without linger, outlives the app's connection over SSH: the bridge leaves one `core keepalive` in its login's session, which ends with the core. A caller without `SSH_CONNECTION`, or with linger, leaves none. | unit; a real server by hand | `crates/zookeepr/src/ipc/launch/detach_tests.rs::a_cgroup_tells_a_login_session_from_a_user_unit` | §2 | Alpha 6 |
| AC-SSH-62 | `core.linger` on a server whose logout ends the user's programs: the core turns linger on for its own user and moves itself, its holders and their programs into a scope of the user's manager. They run on as the same processes, a `core` event says `durable` without the warning, the answer is `kept`, and they outlive the last logout. Where the server refuses, the answer is `not_allowed` with the command to type, nothing changes, and the same request goes on once that was typed. What cannot be moved gives `next_start` and leaves the warning; without `loginctl` it is `no_loginctl`. Where no logout ends anything, and in WSL, on Windows and on a native host, it changes nothing. | integration; unit | `crates/zookeepr-testkit/tests/ssh_lifetime.rs::one_request_keeps_what_runs_from_ending_at_logout`; `crates/zookeepr/src/core/linger_tests.rs::the_answer_says_what_is_left_to_do`; `crates/zookeepr/src/core/linger_tests.rs::what_belongs_to_the_instance_moves_and_nothing_else`; `crates/zookeepr/tests/fast_serve.rs::linger_is_left_alone_where_nothing_ends_at_logout` | "Linux servers over SSH" | Alpha 6 |
| AC-SSH-63 | A core that somebody at the server started says `degraded` with `logout_ends_terminals` while an app is there over SSH, where logind ends a user's processes at logout and linger is off; without such an app it says what it always did. | integration; unit | `crates/zookeepr-testkit/tests/ssh_lifetime.rs::one_request_keeps_what_runs_from_ending_at_logout`; `crates/zookeepr/src/ipc/hub_tests.rs::a_logout_ends_a_session_always_and_a_unit_while_a_login_keeps_it` | "Linux servers over SSH" | Alpha 6 |

## B. The connection

| ID | Statement | Verify | Test | Source | M |
|---|---|---|---|---|---|
| AC-SSH-12 | One start of `ssh`, so one sign-in, checks the server, installs the core where it is missing and then is the bridge. The second connection finds it (`ready`) and sends no binary. Two apps that install at once both connect, and one program stays. | integration | `crates/zookeepr-app/tests/ssh_connect.rs::bed::a_fresh_server_gets_the_program_once`, `crates/zookeepr-app/tests/ssh_connect.rs::bed::two_apps_install_at_once`, `crates/zookeepr-app/src/conn/upgrade.rs::tests::installing_shows_until_the_bridge_runs_or_the_link_ends` | §1 | Alpha 6 |
| AC-SSH-13 | The remote script answers `ready`, `installed`, `damaged` (other bytes than were sent), `cannot-run` (a home that runs no programs), or the system's own words tell of a full disk. Whenever it does not end in `ready` or `installed`, also when the connection is cut or the user gives up, nothing is published, no temporary file stays, and the next connection installs the core. It works without `sha256sum`. | integration | `crates/zookeepr-app/tests/ssh_connect.rs::bed::a_server_that_cannot_have_it_says_why_and_keeps_nothing`, `crates/zookeepr-app/tests/ssh_connect.rs::bed::a_cut_upload_leaves_nothing`, `crates/zookeepr-app/tests/ssh_connect.rs::bed::a_damaged_program_is_replaced_with_and_without_sha256sum`, `crates/zookeepr-app/src/vm/ssh_deploy.rs::tests::a_failed_installation_says_what_the_server_found` | §1 | Alpha 6 |
| AC-SSH-14 | Whatever the login shell prints before the first answer, NUL and invalid UTF-8 included, is skipped, for bash, zsh, fish and tcsh as login shells. After 64 KiB without an answer the connection ends, and the error shows the first lines it got. | integration; unit | `crates/zookeepr-app/tests/ssh_connect.rs::bed::chatty_login_shells_are_no_matter`, `crates/zookeepr-app/tests/ssh_connect.rs::bed::a_server_that_cannot_have_it_says_why_and_keeps_nothing`, `crates/zookeepr-app/src/vm/ssh_deploy.rs::tests::a_server_that_never_answers_is_told_by_its_first_lines_and_its_length` | §1 | Alpha 6 |
| AC-SSH-15 | After the first answer the stream is clean both ways: every byte value arrives unchanged, and the app sends nothing before the answer to the step before. | integration | `crates/zookeepr-app/tests/ssh_connect.rs::bed::a_connection_that_ends_is_lost`, `crates/zookeepr-app/src/vm/ssh_deploy.rs::tests::what_a_login_shell_prints_is_skipped` | §1 | Alpha 6 |
| AC-SSH-16 | The bridge on the server reaches the user's own core whatever `ZOOKEEPR_*` variables the login brings. | integration | `crates/zookeepr-app/tests/ssh_connect.rs::bed::a_fresh_server_gets_the_program_once` | §1 | Alpha 6 |
| AC-SSH-17 | The arguments of `ssh` are the ones of §4, with the destination and one command after `--`. With a user config that sets `RequestTTY force`, `RemoteCommand`, `ForwardAgent`, `LocalForward`, `LocalCommand` and `StdinNull` the connection still works, also through a jump host. | integration; unit | `crates/zookeepr-app/tests/ssh_connect.rs::bed::the_users_config_cannot_take_the_stream_or_forward_anything`, `crates/zookeepr-app/src/vm/ssh_args.rs::tests::the_server_stands_behind_the_dashes` | §4 | Alpha 6 |
| AC-SSH-18 | On the server a login of zookeepr has no `SSH_AUTH_SOCK`, and no port of either machine is forwarded, also where the user's config asks for both. | integration | `crates/zookeepr-app/tests/ssh_connect.rs::bed::the_users_config_cannot_take_the_stream_or_forward_anything` | §4, DECISIONS | Alpha 6 |
| AC-SSH-19 | An address that is empty, starts with `-`, has white space or a control character, or is longer than 512 bytes is refused before `ssh` runs, with a sentence that says why. | unit | `crates/zookeepr-app/src/vm/server.rs::tests::a_destination_is_what_ssh_takes_but_never_an_option` | §4 | Alpha 6 |
| AC-SSH-20 | `ssh` is `%SystemRoot%\System32\OpenSSH\ssh.exe` on Windows and the first `ssh` on `PATH` on Linux. Where it is missing or older than 8.4 the app says how to install it and runs no other program. | unit | `crates/zookeepr-app/src/ssh_deploy.rs::tests::ssh_is_the_systems_own`, `crates/zookeepr-app/src/ssh_deploy.rs::tests::a_missing_or_old_ssh_is_said_and_not_used` | §4 | Alpha 6 |
| AC-SSH-21 | A connection the app makes by itself (at its start, after a loss) has `BatchMode=yes`, so no question can appear. Only the user's click connects without it. | integration; unit | `crates/zookeepr-app/src/vm/ssh_args.rs::tests::nothing_is_forwarded_and_only_a_click_may_ask`, `crates/zookeepr-app/tests/ssh_connect.rs::bed::a_dropped_link_ends_an_ssh_that_asks` | §4 | Alpha 6 |
| AC-SSH-22 | What `ssh` says and how it exits gives the reason: sign-in needed, unknown host, changed host key, not reachable (no name, no route, refused, timed out), a faulty config or no usable `ssh` here, a system the core does not run on, not installed, lost. | integration; unit | `crates/zookeepr-app/src/vm/ssh_end.rs::tests::what_ssh_says_tells_who_has_to_act`, `crates/zookeepr-app/tests/ssh_connect.rs::bed::a_failed_sign_in_says_who_has_to_act` | §4, §6 | Alpha 6 |
| AC-SSH-23 | A connection whose network is cut ends within 20 s, and a new one works while the old one is still cut. | integration | `crates/zookeepr-app/tests/ssh_connect.rs::bed::a_cut_network_ends_the_connection_within_20_s` (the way back in the window: Slice F) | §3 | Alpha 6 |
| AC-SSH-24 | Installing fails 45 s after the last progress, never while bytes still pass: 11 MB at 2 Mbit/s are installed. While a click lets `ssh` ask, nothing is timed before the first answer. | unit | `crates/zookeepr-app/src/vm/ssh_deploy.rs::tests::only_a_person_is_waited_for_without_an_end`, `crates/zookeepr-app/src/conn/launch.rs::tests::a_server_launch_times_itself_and_is_no_distro` | §1 | Alpha 6 |
| AC-SSH-25 | Which core stays: the same protocol and the same or a newer version connects and changes nothing; an older one is restarted when idle, else offered; an older core of another protocol gets the update banner; a newer one of another protocol gets "*name* runs a newer zookeepr. Update zookeepr on this PC." and no restart is offered. Where a newer version was installed, an older app starts that one, not its own, also when no core runs. Another binary of the same version (a developer's) is replaced as elsewhere. | unit | `crates/zookeepr-app/src/vm/upgrade.rs::tests::an_older_app_leaves_a_servers_core_alone`, `crates/zookeepr-app/src/conn/upgrade.rs::tests::an_older_app_restarts_no_core_of_a_server`, `crates/zookeepr-app/tests/ssh_connect.rs::bed::an_older_app_runs_the_newer_program_that_is_there` | §7 | Alpha 6 |
| AC-SSH-26 | A server that is not Linux on x86_64 gets nothing installed, and the text names its processor or system. | integration | `crates/zookeepr-app/tests/ssh_connect.rs::bed::a_server_that_cannot_have_it_says_why_and_keeps_nothing` (the text: Slice F) | §7 | Alpha 6 |

## C. Questions

| ID | Statement | Verify | Test | Source | M |
|---|---|---|---|---|---|
| AC-SSH-27 | `ssh`'s questions for a passphrase, a password and a second factor appear in the window, and the answer goes to `ssh` once. Without an answer the sign-in fails and is not repeated. | integration; ui | `crates/zookeepr/tests/ssh_ask.rs::each_caller_gets_its_own_answer`, `::with_ssh::a_locked_key_opens_with_the_answer`; `crates/zookeepr-app/tests/ui/ask.rs::a_password_goes_from_the_field_to_who_asked`, `::cancel_ends_the_link_and_nothing_is_tried_again` | §4 | Alpha 6 |
| AC-SSH-28 | For an unknown host the window shows the name, the key type and the fingerprint, and sends that fingerprint, not `yes`. `ssh` writes `known_hosts`; zookeepr writes it never. | integration; ui | `crates/zookeepr/tests/ssh_ask.rs::with_ssh::an_unknown_host_is_trusted_by_its_fingerprint`; `crates/zookeepr-app/tests/ui/ask.rs::trusting_a_host_is_a_choice_of_its_own` | §4 | Alpha 6 |
| AC-SSH-29 | For a changed host key the window has no button that accepts it. It shows the new fingerprint and `ssh-keygen -R <host>` to copy. | ui | `crates/zookeepr-app/src/vm/ask_tests.rs::a_changed_host_is_explained_and_never_accepted`; `crates/zookeepr-app/tests/ui/ask.rs::ac_modal_42_every_question_fits` | §4 | Alpha 6 |
| AC-SSH-30 | Only a question that starts with `Enter passphrase for key` is shown as one for a passphrase. Any other text is "*name* asks:" with control and hidden characters removed. | unit | `crates/zookeepr-app/src/vm/ask_tests.rs::a_servers_words_never_pass_for_ours` | §4 | Alpha 6 |
| AC-SSH-31 | The way from `ssh` to the window is a socket only the user can open, with a token that is good for one connection. A caller without the token gets nothing and causes no dialog, and the socket goes away with the connection. | integration | `crates/zookeepr/tests/ssh_ask.rs::a_stranger_gets_nothing_and_causes_nothing`, `::only_the_user_can_open_the_socket`, `::a_question_without_an_answer_fails_its_caller` | §4 | Alpha 6 |
| AC-SSH-32 | No answer appears in `app.log`, `core.log`, a kept error, a file, a process's arguments or a `Debug` text. | integration; unit | `crates/zookeepr/tests/ssh_ask.rs::an_answer_is_in_no_file_argument_or_variable`; `crates/zookeepr-app/tests/ui/ask.rs::a_password_goes_from_the_field_to_who_asked`; `crates/zookeepr-proto/src/ssh_ask.rs::tests::an_answer_reaches_the_listener_but_no_debug_text` | §4 | Alpha 6 |

## D. A server that means harm

| ID | Statement | Verify | Test | Source | M |
|---|---|---|---|---|---|
| AC-SSH-33 | An image that a server names as a project's icon is not opened here, whatever its path: the project has its default icon. | unit; ui | Slice D | T2 | Alpha 6 |
| AC-SSH-34 | `app.activate` works from the core of this computer only. A terminal of a server that asks for the focus gets it while that server is selected, else its tab gets a mark: the window is not raised and the keyboard focus stays. | unit; ui | Slice D | T3 | Alpha 6 |
| AC-SSH-35 | What waits for the app from one core is limited in bytes. A core that sends faster than the app reads is made to wait, memory stays bounded, and the other environments go on. | unit | Slice D | T5 | Alpha 6 |
| AC-SSH-36 | A terminal, worktree or project of a server whose id another environment already has never gets that one's view, input, paste or actions. | unit; ui | Slice D | T6 | Alpha 6 |
| AC-SSH-37 | Names and keys of agents from a core are limited in length and number. | unit | Slice D | T7 | Alpha 6 |
| AC-SSH-38 | Notifications are limited per server, however many terminals it invents, and each names its server, also for a terminal the app does not know. | unit | Slice D | T9 | Alpha 6 |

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
| A core outlives its login; `degraded` and the offer | AC-SSH-01, AC-SSH-02, AC-SSH-03, AC-SSH-04, AC-SSH-05, AC-SSH-55, AC-SSH-61, AC-SSH-62, AC-SSH-63 |
| After a restart agents wait for the connection | AC-SSH-11, AC-SSH-54 |
| A new `hello` closes the older connection | AC-SSH-08, AC-SSH-09 |
| What a server sends decides nothing here | AC-ENV-25, AC-ERR-07, AC-SSH-33, AC-SSH-34, AC-SSH-35, AC-SSH-36, AC-SSH-37, AC-SSH-38 |
| An older app never replaces a server's core | AC-SSH-25 |
| Root is allowed, and said | AC-SSH-44 |
