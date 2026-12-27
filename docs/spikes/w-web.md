# The web app for browser and phone: trial and design

Date: 2026-12-25. For `docs/ROADMAP.md` "Browser companion" and DECISIONS "desktop and browser companion". Not authoritative.

How each claim is known: **[run]** tried here, **[read]** in source or documentation, **[inferred]** concluded, not tried.
**Not tried at all: a real phone, Windows, WSL, a server, a LAN address, Tailscale.** "Phone" below is Chromium 150 at 390 x 844 with touch.

## Verdict

**Build it as a small page of our own; the terminal is parsed on the PC, in the app, and sent as rows of text.** The trial does
that and works. No Rust in the browser, no xterm.js, no new process.

| Question | Decision |
|---|---|
| Client | Plain HTML, CSS and JavaScript, no build step; the gateway runs libghostty and sends changed rows |
| Gateway | Threads in `zookeepr-app`, also in the tray; every environment through `core connect` |
| Sign-in | QR with a one-use code of 5 minutes; one key per device; a list with Remove |
| VPN | Tailscale: `tailscale serve` in front of loopback, a real certificate. WireGuard: as at home |
| Home | `http` on the LAN address, sealed with a key from the QR; honest about its limit |
| Rights | Read and answer agents; starting agents and plain terminals are extra switches per device; the core enforces it |
| Notifications | None over `http`. Over HTTPS only through Google's or Apple's push service, so off until the user says so |
| Size | The phone watches at the desktop's size and wraps the text; it takes the size only on "Fit" |

## The trial

`crates/zookeepr-app/trial/web/`, a program of its own behind the feature `web-trial`, in no release build. It is a separate
program, not a command of `zookeepr`, because it uses the app's `conn/` and `vm/`, which the CLI cannot (D14).

```sh
cargo build -p zookeepr --bin zookeepr
cargo build -p zookeepr-app --no-default-features --features web-trial --bin zookeepr-web-trial
# clear every ZOOKEEPR_* variable first; the home must be one of your own
ZOOKEEPR_HOME=/tmp/zkw target/debug/zookeepr-web-trial    # prints address and QR; Enter makes a new code
```

It listens on 127.0.0.1 only, so a real phone cannot reach it. Tried with stand-in agents (OSC 7501, a question box, a prompt)
and a stand-in desktop that owned the size at 140 x 42 [run]:

- `Attention` first, then all agents, live, in the desktop's own order and words (`vm::agents`).
- A terminal with 400 lines of its past, live. Arrows, `1` and text with Enter reached the program as the desktop sends them. `Esc`,
  `Ctrl+C`, `y`, `n` use the same path and were not pressed.
- Key to new screen 4.5 to 6 ms on loopback. After 6,000 fast lines all 441 rows of the page equal the core's text.
- 20,000 lines at once: the page got 293 kB in 6 screens. A page that is slow gets the newest screen, not a queue.
- The QR code, read back from the terminal's own characters by a decoder, gives the address.
- With the height of an open keyboard (500 px) the question and the answer field stay in view.

Known faults, left: long lines that the terminal wrapped are not joined ("the / distro" in the picture; libghostty knows
which rows continue); a cursor on a rule breaks the rule; devices are forgotten at exit; the answers are not compressed.

## 1. The client

| | Rows from the gateway (trial) | xterm.js 6.0 | ghostty-web 0.4 | Rust and libghostty 1.1.0 in wasm |
|---|---|---|---|---|
| Download, gzip | 5 kB, font 57 kB | 105 kB | 185 kB | 253 kB, 288 kB with `vm/`; no page yet |
| 3,000 lines visible, CPU 4x slower, LAN | 0.36 to 0.51 s | 0.29 to 0.57 s | 0.42 to 0.51 s | not measured |
| the same on slow 4G | 1.6 to 1.7 s | 1.5 to 1.8 s | 1.9 to 2.2 s | not measured |
| Other widths than our core, of 32 hard strings | 0, it is the core's library | 12; 4 with the graphemes add-on | 1 | 0 [inferred] |
| Selecting text by touch | the browser's own: real text | not supported [read: [#5377][x1]] | a canvas | our work |

All [run] unless marked; three loads each, the trial in a debug build and uncompressed.

- **Start time decides nothing**; the three are alike. The first screen is 157 kB, 12 kB with gzip, so compression will help on 4G.
- **Width decides.** A program places its text by the core's widths; a client that counts `⚠️` or `🫠` differently draws a broken screen.
- **Wrapping decides.** At 13 px a phone has 47 columns, the desktop 140. Text in rows can wrap (`Read`) or scroll sideways (`Exact`). A
  terminal emulator can only do the second, or shrink.
- **Keyboard.** The answer is an ordinary text field, so autocorrect, dictation and Japanese input are the phone's own. Typing into xterm.js on
  Android has open problems [read: [#2403][x2], [#3600][x3]]. Keys go by name; libghostty encodes them for the program's modes, as on the desktop.
- **Rust in the browser works**: `zookeepr-proto`, `zookeepr-vt` and `vm/` build for `wasm32-unknown-unknown`, link to libghostty and
  parse correctly [run]. It would still need a renderer, touch and keyboard in Rust, and gives nothing that rows do not.
- **Kept in step by hand:** the colours and about 200 lines of page. Order, words, widths, colours of cells and key encoding are shared.
- **Price:** a libghostty mirror on the PC for each open terminal of a phone, and no scrolling while the connection is gone. The trial's
  process had 33 MB (debug build).

Transport: one `text/event-stream` down, small `POST`s up. No WebSocket, so no crate for one; the browser reconnects by itself.

## 2. Where the gateway lives

**In the app's process, on threads, with its own connection to each core.** The app is the only program that reaches Windows, WSL and servers,
and it stays in the tray when the window closes (D12).

- Not in a core: it knows only its own environment, and under WSL's normal network the LAN does not reach a distro [read: [Microsoft][wsl]].
- Not its own process: it would need the app's deploy code, sign-ins and settings again.
- **It follows the app.** It connects only where the app is connected and never retries alone, so it cannot start a stopped distro (D37) or
  need the reconnect rules (W1).
- **Quit ends the phone's access**, and so does a sleeping PC. The settings page says so.
- A server's second connection signs in again. It works with a key or an SSH agent; where `ssh` would ask, the phone shows that environment as not
  available. Sharing the app's one connection is possible later, as the protocol carries many streams.
- A server with the PC off is not reachable. That needs a gateway on the server: not in this plan.

Dependencies: `qrcodegen` (one file, no dependencies), `getrandom` and `httparse` (both in the tree), and for home an AEAD
(`chacha20poly1305`). No HTTP framework: the page needs 5 files, 1 stream and about 8 requests.

## 3. Sign-in

- **The QR** holds `http(s)://<address>/#<code>`: 128 random bits. After the `#`, so the browser sends it to nobody and no log has it; the
  page takes it out of the address bar at once.
- **The code** works once, for 5 minutes, and is void after 5 wrong tries or when the dialog closes. Only one exists at a time.
- **The device** gets its own 128-bit key. The PC keeps only its SHA-256, with name, rights and last use, in `web-devices.json` (user only).
- **Remove** ends the device's open streams at once. Turning the feature off closes the port and keeps the devices.

Checked with `curl` against the trial [run]: a foreign `Host` (DNS rebinding) 421; a foreign or missing `Origin` 403; a form's content type 405;
no key 401; the right code after five wrong ones 403; a used code 403; a core method by name 404.

| Who | What he can do |
|---|---|
| Has a photo of the QR | Sign in, if he is on the same network, within 5 minutes, and before the user. The dialog names each device that signs in, with Remove beside it |
| Has the unlocked phone | All that this device may, until it is removed. No second password: the phone's lock is the lock |
| Another web page in the phone's browser | Nothing: `Host`, `Origin`, `SameSite=Strict`, no CORS, no framing, a strict CSP |
| Another program of the same user on the PC | Everything, as today: it can use the core's socket |

A cookie does not know ports: another server on the same name (a dev server that an agent started) is sent it too. It runs as the user already, so
this opens nothing new, but the guide should say it.

## 4. Encryption

What a plain page on a LAN name gets [run in Chromium]: `isSecureContext` false, no WebCrypto, no service worker, no clipboard API.
`crypto.getRandomValues` works. A **self-signed certificate** after "proceed anyway" gives a secure context, but the service worker is refused
("An SSL certificate error occurred"), so still no push, and every phone warns.

| Program | What it does [read] |
|---|---|
| Orca | A native phone app; LAN or its own relay; NaCl encryption over a plain WebSocket, the PC's key in the code; the code lives 10 minutes; a list of allowed methods |
| [OpenCode][oc] | `pair`: one-use link, 5 minutes, QR, session cookie, `http` on localhost; away only through a public relay |
| [Home Assistant][ha] | `http` at home; the app asks to allow it only on the home network; outside, VPN, own certificate or its cloud |
| [Syncthing][st] | Localhost only until changed; TLS optional |
| VS Code `serve-web` | Localhost and a token in the address |
| [code-server][cs] | Says that web views need a secure context, and that self-signed certificates do not work on an iPad |

**VPN: Tailscale Serve.** `tailscale serve 7681` gives `https://<pc>.<tailnet>.ts.net` and passes it to loopback [[read][ts]]. zookeepr then opens
no port at all, the certificate is real, and the page can be installed. It works at home too. It protects from everybody outside the user's
tailnet. Its price: HTTPS certificates must be on in the tailnet, and the PC's name appears in the public list of certificates [from memory].

**WireGuard and home: `http` to the PC's private address, sealed by the page.** The code from the QR never crosses the network; both sides derive a
key from it, and everything after is ChaCha20-Poly1305 with a counter. In JavaScript 7.8 kB, and 3 ms for the first screen at a 4x slower CPU [run].

- *It stops* somebody who listens on the same Wi-Fi. With a plain cookie he could copy it and type to the agents for good.
- *It does not stop* somebody who changes traffic on that network: he can send the phone another page. Over WireGuard the tunnel stops both.
- *It cannot have* an installed app or notifications.
- Chrome shows no warning for private addresses [[read][ch]]. Safari was not checked.

Not chosen: an own certificate authority on the phone (many steps on each phone, and its stolen key could imitate other sites); a public
name for private addresses (needs a domain and a server of ours).

## 5. What a device may ask

The device never names a core method. The gateway knows these requests and nothing else:

| Right | Requests |
|---|---|
| **Read** (always) | The lists; the text of an agent's terminal; mark as seen |
| **Answer** (on) | Text and keys to a terminal *while an agent runs in it*; Fit |
| **Start agents** (off) | An installed agent in a listed worktree, with a prompt; no other arguments |
| **Terminals** (off) | Shells and commands: read, type, open. "This phone can then run anything on this PC" |
| never | Settings, removing, closing, `core.stop`, servers, updates, other devices |

**Honest limit:** who may answer an agent can tell it to run a command. "Answer" keeps out accidents and plain shells, not a thief. Only "Read" is harmless.

**Enforced twice.** The gateway has the table above. The core gets a field in `hello` that limits this connection (`ConnState::admit` already
decides by connection what may be asked). The core is needed for "while an agent runs in it": when the agent ends, its tab may be a shell
again, and only the core knows that in time. A core without the feature gets no phone connection.

## 6. Notifications

- **Page open:** the count in the title, and the list.
- **Page closed, `http`:** impossible on both systems.
- **Page closed, HTTPS:** Web Push. The PC sends an encrypted message to the phone maker's service (Google, Apple, Mozilla), which wakes the
  phone. No server of ours, but not "no cloud": they see when, how large and to which phone, not the text. On iOS only after "Add to
  Home Screen" [[read][ap]].
- **Without any service:** Android only, with a second app (ntfy) and an own server. Nothing on iOS.

## 7. Two screens, one terminal

The core already does the right thing for a watcher: with `owner: false` the page got everything and typed, and the size stayed 140 x 42 [run].
**Fit** attaches as the owner: the terminal became 47 x 38 and the desktop's stream ended with `superseded` [run], which the app shows as "opened on another
computer" with "Show it here". So Fit is a button, never automatic. The words should say "on another device".

**Two faults found, both in the core's idea of "the app":**
- With no desktop connected, `terminal new --focus` answered `focused: true`, though only the page was there [run]. A page must never be the current app.
- The page sends no `app.view`, so a result read on the phone stays unseen on the desktop [run]. If it sent one, it would become the
  current app [read]. It needs a view that counts as seen and is no window.

## 8. The refactoring plan

| | For this design |
|---|---|
| N1 lost connection in the tray | **First.** The gateway follows the app's connections also without a window |
| W3 the core's places for one app | **First**, with the two faults of section 7 (slice 1) |
| W4 what a device may ask | Slice 1 (core) and 2 (gateway) |
| W7 full files | Only `ipc/conn.rs` (32,040 bytes) before slice 1 and `ui/window.rs` before slice 3 |
| W6 dialog frame, colours for CSS | With slice 3 |
| W5 removal lists | With slice 2: `web-devices.json` is the first case |
| W1, W2, N4 | **Not needed**: no Rust client; a `hello` without the app's id and `owner: false` were enough, without a change |

## 9. Slices

Each ends usable or invisible; the feature stays off until 5.

1. **The core knows a viewer.** `proto/handshake.rs`, `core/app.rs`, `core/dispatch/admission.rs`, `ipc/conn.rs`, `ipc/hub/apps.rs`,
   `ipc/server/git.rs`, `term/`. *Tests:* each of the 67 methods is allowed or refused by name, so a new one is refused until decided; a viewer is
   never the current app; its view marks as seen; input is refused once the agent ended; `resize_owner`, `two_apps`.
2. **The gateway.** `zookeepr-app/src/web/`: `http`, `doors`, `rows` decide without IO; `serve` and `link` do it. Wrapped rows joined, gzip.
   *Tests:* the table of section 3 as fast tests; a request in every split; limits; a removed device is cut off; rows equal the core's text (the trial's
   check) at random sizes; a real core with a second app; `security_network` still finds no port when off.
3. **The page and the settings.** Page files in `zookeepr-app/web/`, a settings page `Phone` (on/off, QR, devices, rights), `zookeepr web status` and
   `web remove`. Making a code stays the user's alone (`ci/agent-commands.txt`). *Tests:* UI cases for the dialog; one journey in a headless
   browser on Linux; accessibility names.
4. **Tailscale.** The `https` name, cookie `Secure`, manifest and icons, the guide. *First step:* does the event stream pass `tailscale serve`
   without delay? *Tests:* the name in `Host` and `Origin`; by hand an iPhone and an Android phone.
5. **Home and WireGuard.** Choice of address, sealing, Windows' firewall question. *Tests:* a recorded session shows no text and no key; a repeated or
   changed message is refused; it listens on the chosen address only; by hand both phones and Windows.
6. **WSL and servers**, starting agents. *Tests:* the WSL and SSH journeys with a page; a stopped distro stays stopped.
7. **Web Push**, if the user wants it. Sent by `zookeepr`, which has the cryptography (`aws-lc-rs`) and HTTPS already.

## 10. Risks

- **Real phones.** The keyboard, selection and reconnecting after sleep are not proven. Do slice 4's first step and a hand test before finishing slice 3.
- **A network port in the app.** Slices 2 and 5 get their own security review; `docs/security.md` says today "zookeepr never listens on TCP".
- **Late input.** After a cut, a `POST` may arrive when the user has moved on. Give each one an age limit, as the core's stop has.
- **iOS copies the cookie into an installed app once** [[read][ios], not tried with `HttpOnly`]. Else the user signs in a second time there.
- **A browser in CI** is new. If it is flaky, keep the journey by hand rather than retry it.

## 11. Questions for the user

1. **May a new phone answer agents at once?** Whoever has the phone can then make an agent run commands. *Recommended: yes*; "Start agents" and
   "Terminals" are separate switches, off at first.
2. **At home without a VPN: is "safe from listeners, not from an attacker inside your Wi-Fi" enough?** *Recommended: yes, as a second choice with
   this sentence beside it*; the guide recommends Tailscale also at home.
3. **Notifications on a closed phone go through Google or Apple, encrypted. Is that still "no cloud" for you?** *Recommended: offer it, off at first.*
   Without it there are none.
4. **The phone works only while the PC is on and zookeepr runs, at least in the tray. Enough for now?** *Recommended: yes*; servers without the PC come later.

[x1]: https://github.com/xtermjs/xterm.js/issues/5377
[x2]: https://github.com/xtermjs/xterm.js/issues/2403
[x3]: https://github.com/xtermjs/xterm.js/issues/3600
[wsl]: https://learn.microsoft.com/en-us/windows/wsl/networking
[oc]: https://opencode.ai/docs/cli/web
[ha]: https://companion.home-assistant.io/docs/getting_started/connection-security-level
[st]: https://docs.syncthing.net/users/guilisten
[cs]: https://coder.com/docs/code-server/guide
[ts]: https://tailscale.com/docs/features/tailscale-serve
[ch]: https://chromium.googlesource.com/chromium/src/+/main/docs/security/ask-before-http/ask-before-http-adoption-guide.md
[ap]: https://developer.apple.com/documentation/usernotifications/sending-web-push-notifications-in-web-apps-and-browsers
[ios]: https://openpwa.net/lab/behaviour/storage-isolation-and-cookie-copy
