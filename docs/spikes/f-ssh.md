# Remote servers over SSH: proof and design

Date: 2026-12-24. For `docs/ROADMAP.md` "Remote servers over SSH". No product code: the client, the relay and the test
drivers were throwaway Python; the one piece worth keeping, the remote script, is in the [appendix](#appendix-the-remote-script).

**Tried with** the static core `0.1.0-alpha.4+8431c476` (musl release build, 11 032 320 bytes), unchanged; Windows 11 with
its own `ssh.exe` (OpenSSH 9.5p2) and Linux `ssh` 10.6p1; servers Rocky Linux 10 and Debian 13 (containers, x86_64,
systemd 257, `Linger=no`), as root and as a normal user; and an unprivileged `sshd` 10.6 on localhost.

How each claim is known: **[run]** tried here, **[read]** from our source or the program's documentation, **[inferred]**
concluded, not tried.

## Verdict

**It works with today's core over one plain `ssh` connection, on both systems. Three things must change before it is useful
or safe:**

1. **Terminals die about 10 s after the last login ends**, and the core calls them `durable` meanwhile. Started another way
   (`setsid`), they live on, with no setting changed on the server. [run]
2. **Input typed into a dead connection can reach the program after the app has reconnected.** [run]
3. **The app trusts a core like its own user.** With a server, that lets it open files on the PC, leak the Windows login's
   hash, and move the keyboard focus into its own terminal. [read]

| Question | Result |
|---|---|
| Deploy by hash, atomic, no scp or sftp | PASS [run] |
| Clean 8-bit stream, also behind shells that print, and zsh, fish, tcsh | PASS with a marker line [run] |
| Fast enough | PASS: 0.8 ms key echo from Windows on a LAN, 0.17–0.19 s to connect [run] |
| Survives a closed connection, a killed `ssh`, a network cut, the last logout | **FAIL as started today, PASS with `setsid`** [run] |
| Resume after a real reboot of the server | PASS, once the app connects again [run] |
| Password, passphrase, second factor, unknown and changed host key without a terminal | PASS through `SSH_ASKPASS` [run] |
| Input after a cut | No replay, but **late delivery** with Linux `ssh` [run] |

## 1. Deploy and bridge

### One connection, not three

The WSL deploy makes up to three `wsl.exe` calls (`check`, `deploy`, bridge). Over SSH each would be a login, and with a
password or a second factor each would ask again. Windows' `ssh.exe` cannot share a connection (no `ControlMaster`)
[inferred: known of it, not tried].
So one `ssh` runs one script that checks, takes the binary if it is missing, and then becomes the bridge:

1. `ssh … -- <destination> exec /bin/sh -c 'eval "$(head -c <N>)"' sh <nonce> <root> <key> <bytes> <sha256> <isolated>`;
   the app sends the script's `<N>` bytes on stdin.
2. The script answers with a line `<nonce> ok|missing|unsupported …`. On `missing` the app sends the binary; the script
   checks length, SHA-256 and that it runs, renames it into place, and answers `<nonce> deployed …`.
3. `exec <core> core connect` on the same stdin and stdout; only now does the app send `hello`.

The app sends nothing before the answer to the step before, so a `head` that reads ahead can swallow nothing that follows.

| Case [run] | Result |
|---|---|
| Fresh server, `ssh.exe` and Linux `ssh`, root and normal user | `missing`, then `deployed`, then `welcome` |
| Second connect | `ok`; `welcome` at once |
| One bit flipped; stream cut after 2 MiB | `corrupt …`; nothing published, no temp file left; the next run deploys |
| 4 MiB of free space | `head: … No space left on device`, exit 1, nothing left. The app must read this answer although its own write fails first (`EPIPE`) |
| Home mounted `noexec` | `noexec`, nothing left. **Today's `wsl-deploy.sh` would say `short or corrupt: N of N bytes`**: its `test -x` is false on such a mount. Check the hash first, then try `--version` |
| Core of another protocol | `refused {proto_mismatch, have: 2}`; management requests still work |

### Shells

`sshd` hands the command to the user's login shell as `<shell> -c "<text>"`.

| Login shell | Prints | Script as an argument (WSL's way) | One-line start, script on stdin |
|---|---|---|---|
| bash with a printing `.bashrc` | text, `\xff`, `\0` without a newline | works | works |
| zsh with a printing `.zshenv` | same | works | works |
| fish with a printing `config.fish` | same | works | works |
| tcsh with a printing `.cshrc` | text | **`Unmatched '''.`** | works |

[run; zsh and tcsh as real login shells through `sshd`, bash, fish and sh by the command `sshd` runs]

- What a shell prints goes to stdout before our first line, so **the app skips everything up to the nonce, at most 64 KiB**.
  With `exec`, nothing can print after the core took over.
- A server's `Banner` goes to stderr and the message of the day needs a terminal, so neither touches the stream. [run, banner]
- `a\r\nb\0\xffc` came back byte for byte through both programs, 11 MB up by hash, and 20 MB of frames down without one bad
  header. The bodies of the downstream flood were not compared. [run]
- A `.bashrc` that starts another shell without checking for a terminal breaks `scp` and git too; the app shows the first
  lines it got instead of the answer. [inferred]
- **The bridge command must clear `ZOOKEEPR_*`.** An inherited `ZOOKEEPR_SOCKET` sends the bridge to another core: my own
  local test did that. A server gets such variables only through `SendEnv`/`SetEnv`. [run locally]

### Speed

| Path | Connect to `welcome` | Request p50 / p95 | Key echo p50 / p95 / max |
|---|---|---|---|
| Windows process, `ssh.exe`, LAN (ping 0.7 ms) | 172–194 ms | 0.66 / 0.73 ms | **0.82 / 1.18 / 1.30 ms** |
| Same with `-C` | 176–196 ms | 0.57 / 0.65 ms | 0.73 / 1.01 / 1.47 ms |
| Linux `ssh`, LAN | 162–295 ms | 0.66 / 2.67 ms | 1.03 / 2.20 / 7.84 ms |
| Relay: 25 ms each way, 50 Mbit/s | 549 ms | 66 / 85 ms | 52 / 69 / 74 ms |
| Relay: 75 ms each way, 10 Mbit/s | 1 552 ms | 152 / 153 ms | 152 / 168 / 176 ms |

[run; echo is `cat` in an attached terminal, 300 keys on the LAN, 40 through the relay]

- **Flood of 20 MB**: 0.2 s from Windows on the LAN. At 10 Mbit/s and 150 ms round trip it is over after 3.0 s: 3.4 MB arrive
  and the rest is replaced by a repaint. D23's rule already does what the roadmap asks. Requests wait up to 0.9 s meanwhile. [run]
- **First deploy**: 1.5 s with `ssh.exe` started from WSL, 0.13 s with Linux `ssh`. [run] The file is 11.0 MB, 4.9 MB
  compressed: at 10 Mbit/s up that is 9 s or 4 s, at 2 Mbit/s 44 s or 20 s. [calculated] So **the 45 s limit must count from
  the last progress**, and the app says "Installing zookeepr on *name*…". `-C` is not needed for daily use.

## 2. Lifetime

### What survives the last logout

A program ran in a terminal; the connection was closed or `ssh` killed; the processes were looked at 14 s later.

| Start | User | `Linger` | `KillUserProcesses` | Core and program | Core says |
|---|---|---|---|---|---|
| `systemd-run --user` (today) | normal, root | no | no | **gone** | `durable` |
| `systemd-run --user` (today) | normal | yes | no | alive, also after killing `ssh` | `durable` |
| `systemd-run --user` (today) | normal | yes | yes | alive | `durable` |
| `setsid` | normal, root | no | no | **alive** | `durable` |
| `setsid` | normal | no | yes | **gone** | `durable` |
| `setsid` | root | no | yes | alive (root is excluded by default) | `durable` |
| system unit (`systemd-run`) | root | no | no | alive | `durable` |

[run, the same on Rocky 10 and Debian 13]

- **Why**: without linger the user manager starts with the first login and stops 10 s after the last
  (`UserStopDelaySec`), and `/run/user/<uid>` goes with it. [run] A `setsid` process stays in the login's session scope, which
  keeps the session, the manager and the runtime dir. Both distros ship `KillUserProcesses=no`. [run]
- **The core and the holders must start the same way.** A `setsid` core with its holder in a user unit survived too, but only
  because the core held the session: when that core ends, the manager stops the holder. [run; the last step inferred]
- **The socket belongs in the state dir** on such a server. A holder whose run dir disappears while no core is connected ends
  its programs by design ("PTY holder lifetime"). [read] A login that has `XDG_RUNTIME_DIR` still finds a core in the state
  dir, through `core.json`. [run]
- **Also survived**: a killed `sshd-session`, and a network cut (section 3). [run] **No systemd**: that is the `setsid` path;
  nothing ends such processes at logout. [inferred]

### Rule for a core started from an SSH login

1. Linger is on (`/var/lib/systemd/linger/<user>` exists): today's user unit.
2. Else `setsid` for the core and the holders, and the run dir under the state dir.
3. Else, if `KillUserProcesses` is on and the user is not in `KillExcludeUsers`: start as in 2, but report `degraded` with a new
   warning code. A normal user can read both values with `busctl get-property org.freedesktop.login1 …`. [run]

"From an SSH login" is `SSH_CONNECTION` in the caller's environment; that also covers `zookeepr` typed in the user's own SSH
session. A native Linux desktop keeps its present behaviour.

**Only case 3 needs a setting**, and the user's own server does not have it. The sentence:
> Programs on *name* end when you disconnect. To keep them running, run `sudo loginctl enable-linger <user>` there once.

Where polkit is installed, a user may turn linger on for himself without a password; without polkit it is `Access denied`.
[run on Debian, both ways]

### Reboot

A real `systemctl reboot` of both servers, with a shell, `sleep` and a stand-in for `claude` running [run]:

- `ssh` got through at the first try, 4 s and 9 s after the command, and the core started as `class=Reboot`.
- The agent came back with `--resume <its session id>`; one without a saved session started fresh, as D41 says. The shell came
  back, and the command became a shell, not run again.
- **Nothing runs until somebody connects**, also with linger on (0 zookeepr processes before). The app says so: "*name* was
  restarted. Your agents come back when zookeepr connects."

## 3. A cut connection

Packets of one connection were dropped by a firewall rule on the server. [run]

| | Linux `ssh` | `ssh.exe` |
|---|---|---|
| Cut for 7 s | the link lives; the key typed meanwhile arrives when the network is back | same |
| `ssh` gives up (`ServerAliveInterval=5`, `ServerAliveCountMax=3`) | 16.9 s after the cut | 16.7 s after the cut |
| New connection while the old one is still cut | 105 ms, terminals alive | 133 ms, terminals alive |
| The old bridge on the server | ends once the network is back | **still there 90 s later** |
| Key and request typed during the cut, tab **not** attached again | **both reach the program 10 s after the network is back** | did not arrive in 90 s |
| Same, tab attached again | dropped: the new attach replaced the old one | dropped |

- The app replays nothing. The late bytes are the operating system's: the closed socket goes on sending what was
  queued. A `worktree.remove` the app has already reported as failed could run the same way. [inferred from the request above]
- **Fix, in the core**: `hello` carries an id of the app instance; a new `hello` with the same id first closes that app's older
  connection. That drops late input and requests, and also the stale bridges.
- Without `ServerAlive*` neither side notices a cut soon: OpenSSH's default is `ClientAliveInterval 0` too. [read]
- The existing backoff (0, 1, 2, 5, 10, 30 s) fits lost connections. **It must not repeat a refused sign-in or host key**:
  after a few, `sshd` 9.8 and newer drops every connection from that address for a while (`PerSourcePenalties`). [run, by accident]

## 4. Which `ssh`, and how it asks

### The program

- Windows: `%SystemRoot%\System32\OpenSSH\ssh.exe` by absolute path, as for `wsl.exe`. Linux: the first `ssh` on `PATH`.
- **At least 8.4**, for `SSH_ASKPASS_REQUIRE` ([release notes](https://www.openssh.org/txt/release-8.4)). Windows 10 and 11
  have 9.5 since the [October 2024 update](http://jpwinsup.github.io/blog/2024/11/12/OpenSSH/OpenSSH_update_oct_2024). [read]
  Missing or older: say how to install it, do not fall back to another program.

### The command line

```
ssh -T -a -x -o ClearAllForwardings=yes -o RemoteCommand=none -o SessionType=default -o StdinNull=no
    -o ForkAfterAuthentication=no -o PermitLocalCommand=no -o Tunnel=no -o ControlMaster=no -o ControlPath=none
    -o ServerAliveInterval=5 -o ServerAliveCountMax=3 -o ConnectTimeout=15 [-o BatchMode=yes] -- <destination> <command>
```

- **Everything else is the user's `~/.ssh/config`**: alias, port, user, keys, `IdentityAgent`, `ProxyJump`, known hosts. With a
  config that sets `RequestTTY force`, `RemoteCommand`, `ForwardAgent`, `LocalForward`, `LocalCommand` and `StdinNull`, plain
  `ssh box cat` fails on both systems; with these options the 8-bit test passes, also through a jump host. [run, without
  `ConnectTimeout`]
- `StrictHostKeyChecking`, `UserKnownHostsFile` and `UpdateHostKeys` stay the user's own.
- **One field in the GUI**: `user@host`, an alias, or `ssh://user@host:2222`, which `ssh` takes itself. [read] (Since 2026-12-25 `ssh` gets `-p` and `user@host`: it takes no IPv6 address in that form.)
- **A name that starts with `-` is an attack**: `-oProxyCommand=…` as the host ran that command on Linux and on Windows. After
  `--` both refuse it (`hostname contains invalid characters`). [run] So always `--`, and the app refuses a destination that is
  empty, starts with `-`, or has white space or control characters.
- `-a` costs nothing: a forwarded agent would end with the connection and the core does not take over `SSH_AUTH_SOCK`. [read]

### Questions

`SSH_ASKPASS=<our program>` and `SSH_ASKPASS_REQUIRE=force`, without a window or a terminal. [run on both systems]

| Situation | What `ssh` asks | Without an answer |
|---|---|---|
| Key with a passphrase | `Enter passphrase for key '…': ` | sign-in fails |
| Password | `user@host's password: ` | sign-in fails |
| Second factor (keyboard-interactive) | `(user@host) <the server's text>` | sign-in fails |
| Unknown host | three lines with the fingerprint, `(yes/no/[fingerprint])?` | `Host key verification failed.` |
| **Changed host key** | **nothing: it refuses at once**, and stderr names the line in `known_hosts` | same |
| `BatchMode=yes`, any of these | nothing | fails at once |

- **Automatic connects use `BatchMode=yes`** (app start, reconnect), so no dialog ever appears by itself. When that fails for
  lack of an answer, the environment shows "Sign in needed" with a **Connect** button; only that click may ask.
- **Unknown host**: the dialog shows name, key type and fingerprint; the answer sent is the fingerprint shown, not `yes`. `ssh`
  writes `known_hosts`, never zookeepr.
- **Changed key**: no button that accepts it. "The identity of *name* has changed. If you did not reinstall it, someone may be
  intercepting the connection." With the fingerprint and the command `ssh-keygen -R <host>` to copy.
- **Secrets**: a masked field, handed to `ssh` once, never logged, kept or offered again. Someone who does not want to type it
  each time uses a key and an agent.
- **A server writes the second-factor text**, so it could imitate the passphrase question. OpenSSH puts `(user@host)` in front;
  only a prompt that *starts* with `Enter passphrase for key` is shown as one, everything else as "*name* asks:", without
  control characters.
- **How our program reaches the window** (proposed, not built): the app has no socket code (D14), so it starts one
  `zookeepr ssh-ask` child, which listens on an owner-only socket and speaks lines on stdio. `ssh` starts `zookeepr` as askpass;
  it finds the socket and a one-time token in its environment.

## 5. Trust

A WSL distro belongs to the PC's user. A server may be shared, or taken over. The rule: **what a server sends is shown, and
never decides anything on the PC.**

### What a hostile server can do today [read]

| # | Way | Where | Needed |
|---|---|---|---|
| T1, fixed in slice 0 | "Open in Explorer" treats every id that is not `wsl:` as native: `explorer.exe <path from the server>`, which starts a program or opens a share | `reveal_plan.rs` `reveal` | match on the kind; not offered for servers |
| T2 | A project icon `{image: path}` is loaded from the PC's disk without a click. On Windows `\\host\share\x.png` signs in there with the user's hash [inferred: not tried] | `ui/projects/cells.rs` | never a path from a server; its default icon |
| T3 | `focus_requested` and `app.activate` raise the window and switch to the server's tab: **what the user is typing, a password perhaps, goes there** | `session.rs` `activate`, `tray_life.rs` | `app.activate` from the native core only; a focus request from a server only while that server is selected, else an unread mark |
| T4, fixed in slice 0 | The app sends its own kept errors to every core that is not native | `conn/env/kept.rs` | never to a server |
| T5 | Frames up to 16 MiB go into an inbox without a limit; the credit window is only the core's promise | `conn/mod.rs` `Inbox` | a byte limit; beyond it the link ends |
| T6 | Terminal ids are unique per core, but views and image pastes look them up without the environment. Worktree ids are a hash of env and path, and a server calls itself `native`, so equal paths give equal ids | `ui/root/mirrors.rs`, `paste.rs` | key by environment and id |
| T7 | Harness keys and names from a core are kept for the life of the process | `vm/tabs/harness.rs` | limit count and length |
| T8, fixed in slice 0 | `welcome.env` (id, kind, automount root) and each record's `env` are the core's own claim; pasting uses the latter | `ui/root/paste.rs` | the connection says which environment it is |
| T9 | Notifications are limited per terminal (one in 5 s), and a server can invent terminals; one for an unknown terminal does not name its environment | `vm/attention.rs` | limit per server, always name it |
| T10, found and fixed in slice D | Events that decide without being asked: `errors {cleared}` empties the app's own error list; a `core` event with a new round opens a question that takes the keys, again and again; a completed path may be `\\host\share`, which the add-project step gives to the native core | `conn/env/incoming.rs`, `ui/root/{update_first,setup}.rs`, `vm/palette/text.rs` | dropped; asked only while that server is selected; only its own paths |
| T11, found and fixed in slice D | Sizes: a paint of 65535 x 65535 cells takes the memory at once; lists, texts and invented event names without end; events that make the app ask, never answered; input never read | `ui/terminal_view.rs`, `conn/env/*`, `conn/mod.rs` | limits (AC-SSH-35, AC-SSH-65) |

**Already right** [read]: titles, messages and notifications lose control and hidden characters, and toast XML is escaped; links
open only for `http(s)`, on Ctrl+click, and show their address when the text differs; clipboard access by programs (OSC 52) and
kitty graphics are off; frame headers are checked before the payload is read.

### What the PC shows a server

The app's version, colours and grid, the `[shell]`, `[resume]`, `[agents]` and `[usage]` settings, and what the user types or
pastes. Nothing listens on the PC, no port or agent is forwarded, no login or token is copied. `ssh` offers its public keys, as always.

### Root

It works, and is what many home servers have. The core refuses elevation only on Windows. The add dialog says once: "You sign in as
root: agents there can change everything on this server." Not refused.

## 6. The third kind of environment

- **Wire form `ssh:<key>`**, `EnvId::Ssh(ServerKey)`. The key is the entry's name in `config.toml`, `[a-z0-9-]`, 1 to 32
  characters, made from the host when the server is added and never changed:

  ```toml
  [servers.build]
  destination = "dev@build.example"   # whatever `ssh` takes
  name = "Build box"                  # optional, what the rail shows
  ```

  Order, selection, hidden state and snapshot (`envs/ssh-<key>.json`) hang on the key, so a new address or name keeps them. The
  same machine under two users is two entries.
- **The core on the server goes on calling itself `native`.** It cannot know the key, and two PCs may use different ones. The app
  puts the connection's id on everything it receives, in one place. `PROTO` stays 2.
- **One type for the kind, matched exhaustively.** T1 exists because the code asks "is it `wsl:`?" and takes the rest as native.

Slice 0 did all of this table but the server icon, connecting at the start (`vm/boot.rs`) and the texts of `vm/conn_state.rs`.

| Place that asked for `wsl:` | For a server |
|---|---|
| `proto/model.rs` `EnvId`; `proto/layout.rs` `env_snapshot_file` | third variant; `ssh-<key>.json` |
| `vm/wsl_id.rs`, `vm/rail.rs` (`env_label`, icon), `vm/env_chooser.rs`, `vm/settings.rs`, `vm/config.rs` (hidden) | name, server icon, "SSH · *name*" |
| `conn/mod.rs` `Launch`, `distro_running`; `wsl_deploy.rs` | its own launch; never asks `wsl.exe` about a server's name |
| `vm/boot.rs` | connects at start, `BatchMode=yes`; nothing is booted by it |
| `vm/conn_state.rs` texts ("closing WSL windows") | the sentences of this report |
| `reveal_plan.rs`, `open_path.rs`, `conn/mod.rs` `env_file_path`, `project_target` | refused or not offered |
| `vm/paste.rs` `PasteTarget::new` | always POSIX quoting (today `tcsh` on a server would get PowerShell's) |
| `conn/env/kept.rs` | T4 |
| Core: `detach.rs` `env_id`, `core/info.rs`, `core/keeper.rs`, `ipc/server.rs` | unchanged: a server's core is `native`, with no keeper |

### What a distro gets through the shared machine

| Feature | WSL | Server, alpha 6 | Later |
|---|---|---|---|
| Paste a picture | `terminal.put_file` | `terminal.put_part` (slice G), on the same connection | |
| Paste or drop files | path translated | sent with `terminal.put_part` in parts, up to 8 MiB each, else a sentence | larger, folders |
| Pick a folder | path typed with completion from the core | same | |
| Choose an image as project icon | path translated | not offered | upload |
| Open in the file manager | `\\wsl.localhost\…` | not offered | |
| Link to `localhost` | reaches the distro | not opened: "This address is on *name*, not on this PC." | port forwarding on request |
| Windows programs, keeper | yes | none, not needed | |
| Usage | the distro's own logins | the server's own logins, read there | |
| Agent updates, session hooks, skill | asked per environment | same | |
| `[shell] unix` | sent | `auto`: a path from the PC means nothing there | per server |

## 7. Versions

- **A core per app version** in `~/.local/share/zookeepr/core/<version>-<hash8>/`, as in WSL. Starting a core keeps the newest
  two and every one in use (AC-UPG-04). [read]
- **Two PCs can use one server**, which WSL never had. Today an app restarts an idle core of any *other* build, also a newer one,
  so two PCs with different versions would replace each other's core at every connect. [read, `vm/upgrade.rs`] For a server:

| Core on the server, against the app | What happens |
|---|---|
| Same protocol, same or newer version | connect, change nothing |
| Same protocol, older version | as today: restart when idle, else "Restart core (N terminals keep running)" |
| Other protocol, older core | the update banner, as today |
| Other protocol, **newer core** | "*name* runs a newer zookeepr. Update zookeepr on this PC." No restart is offered |

- **Removing a server** ends the connection and deletes the entry. The dialog says what still runs and offers "Also remove
  zookeepr from *name*" (off by default): stop, then delete the core folder, the state and what the setup added.
- **arm64** servers get "This server has an arm64 processor. zookeepr runs on x86_64 servers only for now." (D3); Windows
  servers stay out.

## 8. What alpha 6 must have

**Must**: the lifetime rule (section 2); one app, one connection (section 3); one-connection deploy; the ssh command line and
questions (section 4); T1 to T9; add, rename, reorder, remove; the states Connecting, Installing, Sign in needed, Identity
changed, Not reachable; the version rules; the cached tree while a server is away; POSIX pasting and small uploads; the threat
model in `docs/security.md` and a security review.

**May follow**: hosts offered from `~/.ssh/config` (typing an alias works without it), port forwarding, larger uploads, image
icons, a shell per server, compressed deploy, starting agents at boot, arm64, reconnecting at once when the PC wakes.

## Decision

Taken on 2026-12-24: DECISIONS.md "Linux servers over SSH (user and agent, 2026-12-24)", with the four recommendations at the
[end](#questions-for-the-user).

## Slices

Slice 0 is done (branch `alpha-6`). A to H can start at once: each file has one owner, and what two slices share exists
already. Paths without a crate are in `crates/zookeepr-app/src/`.

### What slice 0 left

| Name | Where | What it is, and who goes on with it |
|---|---|---|
| `EnvId::Ssh(ServerKey)`, `ServerKey::new`, `SERVER_KEY_MAX` | `zookeepr-proto/src/model.rs` | the third kind; `id.parse::<EnvId>()` gives the kind of any id, `Err` is no environment and never this computer |
| `env_snapshot_file` | `zookeepr-proto/src/layout.rs` | `envs/ssh-<key>.json`; F draws from it |
| `Server`, `Destination::new`, `End`, `End::retries` | `vm/server.rs` | a server's entry (E reads and writes it, B connects it), the check of an address, why a link ended (B says it, F shows it) |
| `Item::Why(End)`, then `Item::Ended` | `conn/mod.rs` | what B's starter thread sends when a link fails |
| `ConnState::{ended_by, end, retry_at}` | `vm/conn_state.rs` | a server that waits for the user is not tried again; F adds the texts |
| `Launch`, `Launch::open` → `Opened { child, build }` | `conn/launch.rs` | everything before the bridge, off the UI thread. B adds `Launch::server(&Server, asking: bool)` and its branch in `open`; the child's next byte must be the protocol's. C's questions are variables in `Launch::env` |
| `EnvConn::{read, record, records}` | `conn/env/records.rs` | every record becomes the connection's (T8). D takes a server's image icon out here (T2) |
| `Inbox::push` | `conn/inbox.rs` | D limits it by letting a link's reader wait, so nothing else changes; `Ended` and `NoWelcome` never wait |
| `RootView::{activate, show_focus}`, `Focus` | `ui/root/focus.rs` | D's rule for T3 |
| `RootView::{spawn_link, after_loss, schedule_retry, banner_action}` | `ui/root/links.rs` | F's reconnects and buttons |
| `on_rail` | `ui/root/envs.rs` | says no for every server until E lists them |
| `CoreOs::Server` | `vm/config.rs` | a server gets `[shell] = "auto"` |
| `reveal`, `env_label`, `PasteTarget::new` | `reveal_plan.rs`, `vm/{rail,paste}.rs` | done for servers: refused (T1), `SSH · <name>`, POSIX quoting |

**Where an id is kept or sent.** The app keeps ids as text in `ui.json` (order, selection), in `[environments] hidden` and
inside `envs/*.json`: an older app finds no such environment, starts on the first one and keeps the entries. It does not open
`envs/ssh-*.json`. A core never gets an environment's id from the app, and no core calls itself `ssh:`, so an older core meets
none. An id this build cannot read costs no record any more.

### What slice B left

| Name | Where | What it is, and who goes on with it |
|---|---|---|
| `Launch::server(&Server, asking)` | `conn/launch.rs` | E makes a server's launch with it, `asking` only from a click. `Launch::deploy` is a `Before::{Distro, Server}` now |
| Questions | `Launch::env` | C puts `SSH_ASKPASS`, `SSH_ASKPASS_REQUIRE=force` and its own variables there. While `asking`, nothing is timed until the server's first answer; dropping the link ends `ssh`, also while it asks |
| `End::{Unreachable(words), Ssh(words), NewerCore}` | `vm/server.rs` | new or changed reasons for F's texts. `words` is one clean line of `ssh` or empty; `NotInstalled(words)` can be a sentence of ours or the server's |
| `Item::Installing(percent)`, `EnvConn::installing` | `conn/mod.rs`, `conn/env.rs` | F shows "Installing"; each change comes as `Update::Phase` |
| No deadline in `EnvConn::connect` for a server | `conn/env.rs`, `Launch::times_itself` | the link gives itself up (`vm/ssh_deploy.rs` `patience`) and says `Unreachable`; `ConnState::welcome_deadline` still names 45 s, and nobody arms it |
| `EnvConn::on_server`, `Upgrade::server_welcome`; `Refused` by a newer core ends the link | `conn/env/incoming.rs`, `vm/upgrade.rs` | the version rules; F's banner needs no case for it, only a text for `End::NewerCore` |
| `RootView::after_loss` | `ui/root/links.rs` | F: a server goes through the distro's query, which answers `None` at once and reconnects |
| `Wire::queued` | `conn/mod.rs` | D's limit on what a server does not read |

### What slice E left

| Name | Where | What it is, and who goes on with it |
|---|---|---|
| `Config::servers()`, `Listed::{add, edit}`, `Step`, `AppConfig::change_servers` | `vm/config/servers.rs`, `ui/window.rs` | the entries, and the only way to change them |
| `failure(&Server, &End)`, `progress` | `vm/server_words.rs` | F: one sentence for each reason and its next step, and what a connection that comes about is doing; its banners can use both |
| `env_chooser::{notice, server_state}` | `vm/env_chooser.rs` | what the page of a server without a connection says, with the button Connect |
| `RootView::{connect_server, server_act}` | `ui/root/servers.rs` | the click that may ask. A server the user disconnected stays so (`linked`) until Connect or the next start |
| `follow_adding`, `follow_given_up` | `ui/root/servers.rs` | the add dialog follows its connection; when that fails, the link is ended, so nothing is tried again behind the dialog |
| `Removal::run` | `ssh_remove.rs`, `assets/ssh-remove.sh` | a second `ssh` takes zookeepr off a server; the link is ended before, or it would install the core again |

### The slices

| # | Slice | Owns | Done when |
|---|---|---|---|
| A | **Core on a server.** Start rule, run dir, `degraded` with the warning `logout_ends_terminals`, one connection per app (`Hello.app`) | `zookeepr/src/ipc/launch/*`, `ipc/platform/linux.rs`, `ipc/{hub,conn,daemon}.rs`, `core/{app,info}.rs`, `layout/sys.rs`, `zookeepr-proto/src/handshake.rs` | the tables of sections 2 and 3 pass as tests |
| B | **Connection.** Script, steps before `hello`, command line, `End` from what `ssh` says, version rules | new `assets/ssh-connect.sh`, `ssh_deploy.rs`, `vm/{ssh_deploy,ssh_args,ssh_end}.rs`; `conn/{mod,launch,upgrade}.rs`, `vm/{server,upgrade}.rs`, `wsl_deploy.rs` | the tables of section 1 pass; any askpass program can be plugged in |
| C | **Questions.** `zookeepr ssh-ask`, the askpass mode, the dialogs | new `zookeepr/src/ssh_ask/`; `zookeepr/src/{main.rs,cli/args.rs}`; new `conn/ask.rs`, `vm/ask.rs`, `ui/ask_dialog.rs`, `ui/root/ask.rs` | every row of the questions table; no secret in a log or a dump of the messages |
| D | **Limits on a core.** T2, T3, T5, T6, T7, T9 | `conn/inbox.rs`, `conn/env/records.rs`, `ui/root/{focus,batch,tray_life,toasts}.rs`, `vm/attention.rs`, `vm/tabs/harness.rs` | a fake hostile core in the tests gets nothing |
| E | **Servers in the GUI.** `[servers.<key>]`, add, name, reorder, remove, uninstall | new `vm/config/servers.rs`, `ui/server_dialog.rs`, `ui/root/servers.rs`; `vm/{config,settings,rail,env_chooser}.rs`, `vm/config/*`, `ui/{window,rail}.rs`, `ui/root/{envs,session,distros,settings}.rs` | journey: add, use, restart the app, remove |
| F | **States and bad networks.** The new states, banners, backoff, cached tree, tray counts, connecting at the start | `vm/{conn_state,boot}.rs`, `conn/env.rs`, `conn/env/incoming.rs`, `ui/root/{links,render,snapshots,tray}.rs` | cut, delay and reboot journeys |
| G | **Files and links.** Uploads, `localhost` links; no "Open in Explorer" and no image icon offered for a server | `vm/{paste,links,remove}.rs`, `vm/paste/*`, `conn/paste_path.rs`, `ui/terminal_view/*`, `ui/root/{paste,editing,flows}.rs` | the paste and link rows of section 6 |
| H | **Test bed and rules.** Unprivileged `sshd` on localhost, relay with cuts and delay, systemd job, `ssh:` in `ZOOKEEPR_TEST_ENVS`, `docs/security.md`, acceptance file, PLAN | new `zookeepr-testkit/src/{sshd,relay}.rs`; `vm/e2e_control.rs`, `e2e_control.rs`, workflows, `docs/` | A to G use it; security review done |

**All eight can be built at once.** What they still touch together:

- **One line each**: `mod` lines (`ui/root.rs`, `vm/mod.rs`, `ui/mod.rs`, `lib.rs`, `zookeepr/src/lib.rs`); a field in `RootView`
  or `Session` (`ui/root.rs`: C, E); the `Hello` literal in `Wire::hello` (`conn/mod.rs`, B's: A adds its field there); acceptance
  rows and `ui-spec.toml` copy (each slice its own).
- **T6 without new keys**: a server's terminal whose id another environment already lists is not listed (D, in `ui/root/batch.rs`),
  so the views and G's paste code keep looking up by terminal id.
- **Order of merging**: A, B, C, D and G in any order, then E, then F. Before E is merged no server is on the rail, so nothing of
  the others can show; F's journeys need A, B and E. H's `sshd` and relay come first if possible: B, C and F test with them.
- For H: `sshd` runs as a normal user from its extracted package with `UsePAM no`, `StrictModes no`, its own host key, and
  `SshdSessionPath`/`SshdAuthPath` (10.x); its config path must be absolute. [run] `PerSourcePenalties no`, or failing tests lock the rest out.

## Not proven

- The askpass child and its socket (section 4), and the T table in a running app: read, not tried.
- A real second-factor module, a security key, a Windows agent. A PAM password over keyboard-interactive was tried.
- Alpine and other BusyBox servers: the script uses `mv -T`, `find -mmin` and `mktemp`.
- A PC that sleeps; a laptop that changes networks; an internet path (the relay stands in for it).
- The real agents on a server: only a stand-in for `claude` ran.

## Questions for the user

1. **May a program on a server bring its tab to the front?** On this PC agents may (`--focus`). From a server it could catch what you
   type elsewhere. *Recommended: only while that server is selected, else a mark.*
2. **May zookeepr turn on linger with one click** where a server ends your programs at logout? It changes a setting there.
   *Recommended: yes, only on that click; where it is not allowed, show the command.*
3. **After a server restart, should agents wait until zookeepr connects, or start by themselves?** By themselves needs linger and a
   service on every server, and agents would work with nobody watching. *Recommended: wait, in alpha 6.*
4. **Is it fine that your SSH agent is never forwarded?** `git push` on a server then needs a key or login of its own there.
   *Recommended: yes; a forwarded agent lets the server use your keys as long as you are connected.*

## Appendix: the remote script

As tried, plus the `unset` line, which was not. `<nonce>` is random for each connection.

```sh
set -eu
# <nonce> <root> <key> <bytes> <sha256> <isolated 0|1>
m=$1 root=$2 key=$3 n=$4 s=$5 iso=$6
unset ZOOKEEPR_HOME ZOOKEEPR_SOCKET ZOOKEEPR_STATE_DIR ZOOKEEPR_ENV ZOOKEEPR_TERMINAL_ID ZOOKEEPR_BIN_DIR
say() { printf '\n%s %s\n' "$m" "$*"; }
case $(uname -s)/$(uname -m) in Linux/x86_64) ;; *) say unsupported "$(uname -s) $(uname -m)"; exit 0 ;; esac
case $root in /*) ;; *) root=$HOME/$root ;; esac
d=$root/core/$key b=$root/core/$key/zookeepr
whole() { test -f "$1" && test "$(wc -c <"$1")" -eq "$n" && test "$(sha256sum <"$1" | cut -d' ' -f1)" = "$s"; }
if test -x "$b" && whole "$b"; then say ok "$root"; else
    mkdir -p "$d" "$root/bin"
    find "$d" -maxdepth 1 -name '.z.*' -mmin +10 -exec rm -f {} +
    t=$(mktemp "$d/.z.XXXXXX"); trap 'rm -f "$t"' EXIT; trap 'exit 1' HUP INT TERM PIPE
    say missing "$root"
    head -c "$n" >"$t"; chmod 755 "$t"
    whole "$t" || { say corrupt "$(wc -c <"$t") of $n bytes"; exit 1; }
    "$t" --version >/dev/null 2>&1 || { say noexec "$root"; exit 1; }
    mv -f "$t" "$b"; trap - EXIT
    say deployed "$root"
fi
l=$root/bin/zookeepr.tmp.$$; mkdir -p "$root/bin"; ln -sfn "$b" "$l"; mv -Tf "$l" "$root/bin/zookeepr" || rm -f "$l"
if test "$iso" = 1; then export ZOOKEEPR_HOME="$root"; fi
exec "$b" core connect
```
