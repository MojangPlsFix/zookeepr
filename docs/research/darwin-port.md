# What a macOS port still needs

macOS is not a supported platform (D3). This list comes from the OS split of ROADMAP Phase 1 ("Prepare for another OS"),
a type check for `aarch64-apple-darwin` from Linux (2026-12-21) and the manual workflow
[`macos-spike.yml`](../../.github/workflows/macos-spike.yml), which builds and runs the core on an Apple Silicon runner.

## State

- `ghostty-vt-sys`, `zookeepr-vt`, `zookeepr-proto` and `zookeepr` (library and binary) type-check without a warning.
  `just vt-lib aarch64-macos` builds the archive, also from Linux. libghostty's own ABI manifests
  (`src/terminal/c/abi/`) for `aarch64-macos` and `x86_64-linux-gnu` differ only in `max_alignment`, so both use
  `bindings_linux.rs`.
- **First run on Apple Silicon** (2026-12-22, `macos-15`, run
  [50922693399](https://github.com/MojangPlsFix/zookeepr/actions/runs/50922693399)): libghostty-vt, the four core crates
  and the binary build, link and start. A program runs on a PTY with input, output, resize and exit (`tests/pty_smoke.rs`).
  The daemon starts detached and refuses every client, as intended while it cannot identify the peer's user. So the
  first step of a port is `getpeereid`: the CLI, the app and the holder's daemon all stop there.
- `zookeepr-vt`'s `legacy_keys` fails: Alt+A arrives as `a`, not `ESC a`. libghostty treats Option as a character key on
  macOS by default; the port has to set its option-as-alt setting (a user preference on macOS).

## Core

A port adds `crates/zookeepr/src/ipc/platform/macos.rs` and `crates/zookeepr/src/pty/macos.rs` beside `linux.rs` and
picks them in the two `mod.rs`. Until then `unported.rs` stands there and refuses:

| Where | Missing | Until then |
|---|---|---|
| `ipc/platform/unported.rs:23` | the peer's user (`getpeereid`) | every client is refused |
| `ipc/platform/unported.rs:28` | boot id and time (`kern.bootsessionuuid`, `kern.boottime`) | logged as an error; no reboot is recognised |
| `ipc/platform/unported.rs:40` | the running executables (`proc_listpids`, `proc_pidpath`) | no old core copy is deleted |
| `ipc/platform/unported.rs:45` | nothing required: double fork and `setsid`; `launchd` would be a decision of its own | works as without systemd |
| `ipc/platform/unported.rs:55`, `:64` | `renameatx_np` with `RENAME_EXCL` and `RENAME_SWAP` | hard link and unlink; the exchange is refused |
| `ipc/platform/unported.rs:70` | the holder's watch of its run dir (`kqueue`) | refused |
| `pty/unported.rs:19` | a close-on-exec master in one step (none exists: hold a lock over `openpt` and `fork`) | a concurrent start can inherit it |
| `pty/unported.rs:25`, `:29`, `:33`, `:37` | process start time, parent, user and directory (`proc_pidinfo`) | panics; `sys_process` says "unknown" |
| `pty/unported.rs:41`, `:48`, `:52` | the foreground program (`proc_pidinfo`, `KERN_PROCARGS2`) | refused; `front_of` panics |

Outside those files, in `crates/zookeepr/src` unless named otherwise:

- `term/registry.rs:40`: the `/proc` root is handed down to `Pty::foreground` and `Session::cwd`; it belongs in the
  platform file.
- `crates/zookeepr-proto/src/layout.rs:16`: `SOCKET_MAX_BYTES` is 106; a macOS `sun_path` holds 103 bytes and the NUL.
- `crates/zookeepr-proto/src/layout.rs:57`: `Platform::detect` calls macOS `Linux`, so it gets the XDG directories.
- `env/sys.rs:31`, `term/registry.rs:764`: the login shell comes from `/etc/passwd`, which lists no macOS users.
- `git/script.rs:43`, `:46`: the time around `git status` comes from `/proc/uptime`; without it the slow-repository
  rule has no timing.
- `ipc/daemon.rs:238`, `layout/sys.rs:54`: `/proc` reads that only WSL reaches; nothing to do.

## Tests

- `agent/relaunch_sys.rs:214` and `usage/inject_sys.rs:70` use `mknodat`, which rustix does not have on macOS: the unit
  tests of `zookeepr` don't compile.
- `crates/zookeepr-testkit/src/lib.rs:23` to `:83` offers instances, processes and harnesses on Linux and Windows only,
  and `procs.rs` reads `/proc`: `agent_quit`, `pty_holder`, `resume_fresh`, `usage_e2e` and `wsl_keepalive` don't
  compile; the other suites that need it are gated to Linux or Windows.

## App

Not part of the spike. GPUI's Apple backend compiles its Metal shaders with Xcode, so the app cannot be checked from
Linux. Linux-only code there: `conn/mod.rs:558`, `dozen.rs:31`, `e2e_control.rs:195`, `notify_sys/mod.rs:15`,
`tray_sys/mod.rs:15`, `ui/terminal_view/paste.rs:72`, and the `not(windows)` window and title bar code
(`ui/titlebar.rs:35`, `ui/window.rs:200`).
