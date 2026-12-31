> Non-authoritative research. Superseded by docs/DECISIONS.md wherever they conflict.

# Agents: status detection and control API

> **Research input, not authoritative.** This was written during planning on 2026-12-13. Where it disagrees with [`../DECISIONS.md`](../DECISIONS.md), the decision record wins. Superseded topics include: PTYs in the GUI process, the `zk`/`ZK_*` names, the `zk guest`/`zk-host` relay, passive-only usage, the right agent panel and `~/.cache` deploy paths. See [`../PLAN.md`](../PLAN.md) for the current design.

Scope: (A) how zookeepr knows whether each coding agent is **working / blocked / done / idle**, for Claude Code, Codex, Pi (`pi`) and OhMyPi (`omp`). (B) how agents **drive zookeepr**: a small `zk` CLI over a local socket, plus a shipped skill. Part B also covers how zookeepr launches and resumes each harness.

Research date: 2026-12-13. Reference repos (read-only): `herdr-app`, `herdr-core` (Rust, Apache-2.0) and `orca` (MIT). Orca is an **Electron/TypeScript** app; only its helpers under `native/` are Rust (`orca-terminal-host`, `orca-sidecar`, `windows-*`). Everything Orca does for agent status and its CLI is TypeScript, so we borrow ideas from it, not code.

---

## TL;DR recommendation

1. **Status comes from OSC 7501 (Program Status Protocol) only, with no hooks installed in v1.** All four target harnesses report OSC 7501 natively: Claude Code ≥ 2.1.295, Pi ≥ 1.1.0, omp (verified 18.10.3), Codex (verified 0.163.0). libghostty-vt parses OSC 7501 and answers the `OSC 7501;?` probe once the embedder registers the callback. That means no config edits in users' home dirs, it works through WSL and the PTY, and it needs no IPC. Herdr-core does exactly this (`herdr-core/AGENTS.md:34`: "Status comes only from OSC 7501").
2. **The status model is borrowed from Herdr** (`herdr-app/src/model.rs`). Store the raw 7501 word and show `working`, `blocked` (blocked or error), `done` (a finished turn the user hasn't seen) or `idle`. Sort by priority: blocked > done > working > idle. Records are cleared when the agent process exits. **OSC 133 is not honored**, because omp emits its own prompt marks.
3. **Agents run as the PTY's direct program**, as `$SHELL -lic 'PATH="$ZK_BIN_DIR:$PATH"; exec "$@"' zk <argv>` (Unix/WSL; the wrapper is shared with TerminalCore) or a resolved `.exe` (Windows). When the agent exits, the terminal ends. That exit is the clean signal that ends the status, and it lets the UI offer **Resume**.
4. **Sessions are deterministic, so resume needs no hooks.** zookeepr creates the session id itself: `claude --session-id <uuid>` / `--resume <uuid>`, `pi --session-id <id>` and `omp --session-id <uuid>` (these two open-or-create). Codex has no id flag, so it uses `codex resume --last`, which is scoped to the worktree cwd. The initial prompt is passed as a positional argv. On Windows `.cmd` shims, the prompt is pasted after the first 7501 report instead.
5. **Control transport: one JSON line each way over a local stream socket.** Linux uses AF_UNIX at `$XDG_RUNTIME_DIR/zookeepr/zk.sock`. Windows uses AF_UNIX via `uds_windows` (Herdr precedent: `herdr-app/src/control.rs:10`). **Inside WSL, the per-distro guest host** (`zk host --stdio`, started by the app via `wsl.exe -d <distro> --exec`; agreed with TerminalCore/ArchitectureBuild) listens on `$XDG_RUNTIME_DIR/zookeepr/guest.sock` and relays frames over its existing stdio pipe to the app. There's no TCP, no interop and no named pipe across the VM boundary.
6. **Auth: same-user trust only** (as in Herdr/hc): socket dirs are mode 0700, there is no token, and nothing listens on the network. Context comes from env: `ZK_TERMINAL_ID`, `ZK_SOCKET`, `ZK_ENV`, `ZK_CLI`, `ZK_BIN_DIR`. None of the names contain KEY/SECRET/TOKEN, so harness env scrubbing never drops them.
7. **`zk` is a tiny separate binary** (no GUI deps, fast start; the same `zk-proto` crate is used on both sides). On Windows it's `zk.exe` beside the app. In WSL it's one static musl multi-call `zk` (argv0 `zk` runs the CLI, `zk host --stdio` runs the guest host), deployed to `~/.cache/zookeepr/<ver>/zk` with a `~/.cache/zookeepr/bin/zk` symlink. Its v1 commands cover projects, worktrees, terminals, agents and `notify`. `agent wait` lets agents block on another agent's status without sleep loops.
8. **Ship one stub skill in two locations per environment home**, never in repos: `~/.claude/skills/zookeepr/SKILL.md` (Claude Code) and `~/.agents/skills/zookeepr/SKILL.md` (Codex, Pi and omp all read it). The stub tells the agent to run `zk skill`, which prints the **version-matched** guide built into the binary. This is the same pattern as Orca's `orca skills get orca-cli` and Herdr's `hc --skill`.
9. **Cut from Herdr/Orca:** Orca's ~200-file hook system (loopback HTTP server, 23 per-agent installers, the WSL Node relay, permission decisions), Herdr's OSC 7577 authenticated-resume protocol, process-tree detection, title/screen heuristics, sub-agent trees, templates and machines.
10. **Hooks stay a documented, opt-in fallback** for M5 (`zk agent report`), only if a harness regresses. The idempotent install design is specified below so it can be built later without redesign.

---

## How Herdr does it

### Status: OSC 7501 only (herdr-core) plus attention rules (herdr-app)

- **Parsing** is done by libghostty-vt. `herdr-core/crates/ghostty-vt/src/lib.rs:336` registers `on_program_status`, which turns `ffi::ProgramStatus` into `StatusReport { state, kind, progress, id, app, title, message }`. The registration is `set(ffi::OPT_PROGRAM_STATUS, …)` at `lib.rs:428`. Reports are queued and drained with `take_status_reports()` (`lib.rs:465`). libghostty only answers the `?` probe while this callback is set: "The terminal only answers the support query (`OSC 7501 ; ?`) while the effect is set" ([ghostty PR #14560](https://github.com/ghostty-org/ghostty/pull/14560)).
- **Record store**: `herdr-core/crates/herdr-core/src/status.rs`.
  - Each report replaces its record. Root and child records are capped at 256, `clear` removes a subtree, and `reset()` on program exit drops everything.
  - A **turn counter** increments each time the root leaves `working` (`status.rs:70-80`). `Change.stuck` flags a new blocked/error.
- **Policy**: herdr-core states "No screen detection, no agent registry, no vendor-specific logic" (`herdr-core/AGENTS.md:34-36`). Herdr **1** (the older TUI) used TOML detection manifests that matched Claude's spinner glyphs in the title. Mitchell Hashimoto points out they were edited 10 times in 3 months ([mitchellh.com](https://mitchellh.com/writing/program-status-osc7501)). Herdr 2 dropped that approach.
- **App-side model**: `herdr-app/src/model.rs:56-80`. `Agent { word, app, seen, turn, seen_turn, seq, since }`.
  - `priority()` orders blocked(4) > done(3) > working(2) > idle(1).
  - `status()` maps `blocked|error → blocked` and turns a finished turn into `done` until it is seen, `idle` after.
  - `alert()` fires on entering blocked/error, and on leaving busy while the user isn't looking (`model.rs:560-575`).
- **Identity** comes from 7501 `app` plus the foreground process name. The name→icon table is `herdr-app/defaults/programs.json`: `claude` matches `claude-code`, `omp` matches `oh-my-pi`, and `codex` runs `["codex","--no-daemon"]`. Foreground facts come from `/proc/<pid>/comm` about twice a second (`herdr-core/crates/herdr-core/src/foreground.rs`) and are used for icons only, never for status.
- **Resume**: OSC 7577, a private HMAC-authenticated "resume command" report keyed by the `OSC7577_TOKEN` env var (`herdr-core/crates/herdr-core/src/resume.rs:15`, `resume/protocol.rs:108`). Only programs that know about it emit it. **Cut for zookeepr**: we launch agents ourselves, so we already know their resume argv.
- **Windows**: herdr-core bundles `conpty\conpty.dll` + `OpenConsole.exe`, because Windows' own ConPTY "drops input escape sequences agents answer with" (`herdr-core/crates/herdr-core/src/platform/windows_pty.rs:29`). In-box ConPTY v1 also strips unknown OSC output; v2 (Windows Terminal 1.22+/NuGet `Microsoft.Windows.Console.ConPTY`, MIT) forwards the original bytes ([noctty ConPTY catalog](https://github.com/nanasess/noctty/blob/main/docs/windows-vt-conformance.md)).

### Control API

- **herdr-app** (`src/control.rs`, `src/commands.rs`, `src/SKILL.md`):
  - `herdr-app do <command> [--arg value | json]`, `ls`, `status`, `commands`, `shot`.
  - Transport is a Unix socket at `$HERDR_APP_HOME/herdr-app.sock` (`uds_windows::UnixListener` on Windows), with **one JSON line each way**, a thread per connection, and a 5 s reply timeout (45 s for spawns).
  - Commands are defined once in a `COMMANDS` table (`commands.rs:28`) that drives keys, menus, the CLI and docs. Examples: `space.new {name, folder, argv, task, focus}`, `tab.new`, `pane.split`, `terminal.send_key`, `agent.focus`.
  - Errors are `{ "error": "…" }` with exit code 1 (2 for usage).
  - A second launch raises the running window (`raise_running`).
- **hc / herdr-core** (`docs/commands.md`, `crates/herdr-core/src/SKILL.md`, `docs/security.md`):
  - Commands: `hc run [--bg] [--name] [--cwd] argv|template task`, `send <t> <text>` (paste + Enter; refuses while `blocked` unless `--force`), `read`, `keys`, `interrupt`, `wait [--children any|all] [<t> --output re]`, `get`, `ls`, `kill`, `rm`, `label`, `events`, `schema` (OpenRPC).
  - Transport: Unix socket at `$XDG_RUNTIME_DIR/herdr-core/<session>.sock` (dir 0700). On Windows, named pipes ACL'd to the user plus SYSTEM. No password: "Other programs running as your account are part of the trust boundary."
  - Env: `HC_TERMINAL_ID`, `HC_TERMINAL_SOCKET` (`api/run.rs:244`), `TERM_PROGRAM=ghostty`.
  - Error shape: `{error:{kind,message,hint}}`.
  - Task delivery (`docs/templates.md`): wait for the agent's **first 7501 report** (30 s), then paste the task. `ready: quiet` exists for agents without 7501.
- **Skill shipping**: `hc --skill` prints the guide from the binary. `herdr-app/src/SKILL.md` is the app-side guide; `defaults/AGENTS.md` (1.5k lines) documents mods and layouts, which zookeepr doesn't need.
- **WSL** (`herdr-app/src/wsl.rs`): with `wsl` set, **herdr-core runs inside the distro** and the app stays on Windows (`wsl.rs:1-5`). Agents in WSL therefore talk to a Linux `hc` over a Linux socket. This is the same shape as TerminalCore's `zk host` decision.

## How Orca does it

(Orca is TypeScript/Electron; its Rust is limited to native helpers such as `native/windows-agent-hook`.)

- **Two status channels** (`src/main/agent-hooks/README.md`):
  1. **Managed hooks** for about 23 agents, from `installation/managed-agent-hook-registry.ts`. Each POSTs to a loopback HTTP hook server using a port and token from env (`ORCA_AGENT_HOOK_PORT/TOKEN`).
  2. **OSC 7501** parsed from PTY output, with Orca answering the probe.
  - "Hooks win; OSC 7501 fills in" whenever hooks are off, not installed, or silent for 2 minutes (`server/program-status/hook-precedence.ts`).
  - The README's verified matrix (updated 2026-11-17):

    | Agent | OSC 7501 | Probe | States | Kinds |
    |---|---|---|---|---|
    | Claude 2.1.302 | yes | probe required | all 5 | all 3 kinds, children |
    | pi 1.3.0 | yes | probe required (`PI_PROGRAM_STATUS=1` forces) | all 5 | all 3 kinds |
    | omp 18.10.3 | yes | sends without asking | all 5 | permission, question |
    | Codex 0.163.0 | yes | sends without asking | all 5 | **no kinds** |

  - Hooks are kept only because 7501 carries no prompt text, session id or tool input, which Orca needs for its chat view, previews and resume. **zookeepr needs none of those** (terminal only, no chat view).
- **Claude hooks**:
  - `src/main/claude/hook-service.ts` and `claude/hooks/claude-managed-hook-events.ts` write about 15 events into `~/.claude/settings.json`: SessionStart, UserPromptSubmit, Stop, StopFailure, SubagentStart/Stop, PreToolUse, PostToolUse(+Failure), PermissionRequest, PostCompact, Elicitation, SessionEnd and more.
  - Events are version-gated per Claude release. There is a statusline install, a Windows `.exe` hook binary (`native/windows-agent-hook`), and a PreToolUse *decision* protocol.
  - This is an enormous maintenance surface.
- **Codex hooks**:
  - `src/main/codex/hooks/**` writes `~/.codex/hooks.json` **plus trust entries in `config.toml`**. Codex only runs non-managed hooks after a hash-based trust review (`/hooks`) ([Codex hooks docs](https://developers.openai.com/codex/hooks)).
  - Orca also adds `--no-daemon` after probing `codex --help` (`src/main/pty/shell-startup/codex-no-daemon-launch-command.ts`).
- **pi/omp**: managed TS extensions (`src/main/pi/managed-extensions/agent-status`, `legacy-omp-overlay-migration.ts`) and omp session lookup (`src/main/omp/omp-session-*.ts`).
- **Agent identity**: from hook payloads, plus process-root evidence on Windows (`agent-hooks/observations/windows-hook-root-evidence.ts`) and the 7501 `app` mapped via `APP_TO_AGENT_TYPE` (`src/shared/program-status/agent-status-projector.ts:29`, e.g. `claude-code → claude`).
- **WSL**: a Node relay inside the guest (`src/wsl-guest/wsl-agent-hook-relay.ts`) forwards guest-loopback hooks over framed stdio to Windows Orca. Its comment warns that a lingering listener lets WSL localhost forwarding capture the freed Windows port.
- **CLI** (`src/cli/**`, `skills/orca-cli/SKILL.md`):
  - `orca` connects via Unix socket or named pipe, found from a runtime metadata file, and speaks a JSON-RPC envelope with keepalive frames (`src/cli/runtime/connection/transport.ts:51-71`).
  - The skill is a **stub**: resolve the executable (`ORCA_CLI_COMMAND` env first), then run `orca skills get orca-cli` to load the version-matched guide.
  - It also advises retrying with escalated permissions on `runtime_access_denied`, i.e. when a sandbox blocked the socket.

**What to take from Orca:** the verified 7501 matrix, the skill-stub pattern, `--no-daemon` for Codex, and the sandbox-escalation hint. **What to cut:** everything hook-related.

## Options & tradeoffs

### A. Status detection

| Option | Works across WSL/ConPTY | Install footprint | Maintenance | Covers our 4 harnesses | Verdict |
|---|---|---|---|---|---|
| **OSC 7501 via libghostty-vt** | Yes, in-band on the PTY. Needs ConPTY **v2** on Windows-native; WSL uses `zk host` Linux PTYs, so no ConPTY | none | ~150 LOC, spec-stable (rev 0.4) | Yes (versions above) | **v1 primary and only** |
| Harness hooks → `zk agent report` | Needs socket relay; hooks have no tty (Claude: "command hooks run … without a controlling terminal", [hooks ref](https://code.claude.com/docs/en/hooks)) | Edits `~/.claude/settings.json`, `~/.codex/hooks.json` (+ trust review), pi/omp extension files, in **every** env home | High: event sets change per version (Orca gates by Claude version) | Yes | Opt-in fallback (M5), only if needed |
| Title glyph / screen regex | Yes | none | Very high: Herdr 1 edited Claude rules 10× in 3 months; Claude drops the glyph once the terminal answers 7501 | Fragile | Reject |
| Output-idle heuristic (no bytes for N s) | Yes | none | Low, but wrong: cannot tell blocked from done, and spinners keep output busy | Weak | Reject (also Herdr's rule) |
| Process tree / foreground pgrp | Linux only; invisible across zk host unless relayed; ConPTY needs Toolhelp walking | none | Medium | Identity only, not state | Reject for v1 (launched harness + 7501 `app` give identity) |
| OSC 9 / 777 / BEL notifications | Yes (in-band) | none | Low | One-shot events, no state | Optional: forward as desktop toast (M5) |

### B. Control transport for agents inside WSL (app on Windows)

| Option | Works in WSL2 | Extra parts | Notes | Verdict |
|---|---|---|---|---|
| Windows AF_UNIX socket from Linux | **No** (WSL1 only; [microsoft/WSL#5961](https://github.com/microsoft/WSL/issues/5961)) | none | | Reject |
| TCP 127.0.0.1 on Windows | Only with mirrored networking; NAT mode needs host IP + firewall | port mgmt, token | Network surface, flaky | Reject |
| Interop: Linux calls `zk.exe` (`/mnt/c/...`) | Usually (interop on by default) | WSLENV plumbing, path translation | Breaks with `interop=false`, `automount` off, some sandboxes; ~100 ms per call | Reject now that zk host exists |
| **zk host relay**: guest Unix socket → zk host → stdio pipe → app | **Yes** | none new (zk host already exists per TerminalCore) | Native Linux semantics, same `zk` code path as Linux | **Chosen** |
| In-band request over the tty (kitty `@`-style DCS) | Yes | none | The reply would arrive as keyboard input to the agent's TUI, which would eat it; agent tool subprocesses often have no ctty | Reject (fine for 7501, which is one-way) |

### C. Initial prompt delivery

| Option | Pros | Cons | Verdict |
|---|---|---|---|
| **Positional argv** (`claude "…"`, `codex "…"`, `pi "…"`, `omp "…"`) | Atomic, no readiness race, no screen reading | Windows `.cmd` shims force cmd.exe quoting (BatBadBut class); command-line limit ~32 k on Windows | **Default** |
| Paste after first 7501 report (Herdr templates) | Works for any program, any length | 30 s readiness wait; a trust dialog may be open | Fallback: Windows `.cmd`/`.bat` targets and prompts > 24 KiB |
| Type the full command into a shell | Shell PATH/aliases | Per-shell quoting (bash/zsh/fish/pwsh/cmd), echoes the prompt into history | Reject |

### D. Skill/doc distribution

| Option | Verdict |
|---|---|
| Write into project `AGENTS.md`/`CLAUDE.md` | Reject: never touch users' repos |
| **Stub skill in `~/.claude/skills` + `~/.agents/skills`; full guide from `zk skill`** | **Chosen.** The stub rarely changes, so user files are written rarely, and the guide always matches the binary |
| Full guide written as the skill | Version skew after app updates |

## Recommended design for zookeepr

### 1. Status model

**Inputs** come from terminal core:
- one `ProgramStatus` event per OSC 7501 report (decoded strings from libghostty);
- one `ChildExited { code }` event per terminal.

**Per-terminal record** (UI-thread owned, about 200 bytes):

```rust
pub enum Word { Idle, Working, Done, Blocked, Error }      // raw 7501 root word
pub enum Kind { Permission, Question, Auth }

pub struct AgentStatus {
    pub word: Option<Word>,      // None: never reported, or cleared
    pub kind: Option<Kind>,      // blocked only
    pub app: Option<SmolStr>,    // 7501 `app`, e.g. "claude-code"
    pub msg: Option<String>,     // ≤ 2048 bytes; sanitized (bidi/invisible chars stripped) before display
    pub turn: u32,               // +1 whenever the word leaves Working (Herdr status.rs:70)
    pub seen_turn: u32,          // turn the user last looked at
    pub since_ms: u64,           // last word change
}
```

**Rules** (the spec's lifetime section plus Herdr's attention rules):
- Only the **root record** (empty `id`) is applied. Child records (Claude subagents) are ignored in v1. `state=clear` with no id clears the root; with an id, it is ignored.
- On `ChildExited`: `Working|Blocked|Idle → None`; `Done|Error` stay, as the spec says ("survive process exit").
- **OSC 133 is not used** to drop records. omp writes its own 133 prompt marks, which would wipe its `working` state ([oh-my-pi#17145](https://github.com/can1357/oh-my-pi/issues/17145)). Because agents are the PTY's direct program (§3), process exit is enough.
- A full reset (RIS) arrives from libghostty as a clear, which is handled the same way.
- **Displayed state** (`fn shown(&self) -> Shown`):
  - `Working → working`
  - `Blocked | Error → blocked`; the glyph differs for error, and the `kind`/`msg` go in the tooltip
  - `Done | Idle` with `turn > seen_turn → done`
  - `Done | Idle` otherwise `→ idle`
  - `None → no badge`, so it renders as a plain shell
- **Seen**: when a terminal is focused *and* the window is focused, set `seen_turn = turn`. A `done` that you watched happen becomes `idle` immediately.
- **Sort order** in the sidebar: blocked > done > working > idle, then `since_ms` descending.
- **Alerts** (handed to the UI/notification layer):
  - entering `blocked|error` from anything else → alert "needs input" (unless the terminal is focused and the window is focused);
  - leaving `working` while not looking → alert "done".
  - Rate limit: 1 per terminal per 5 s; the spec says terminals SHOULD rate-limit.
- **No-status hint**: a known-harness terminal with no 7501 report 30 s after spawn shows a dim tooltip, e.g. "no status – update Claude Code to ≥ 2.1.295 / don't run it inside tmux / unset `CLAUDE_CODE_DISABLE_TERMINAL_TITLE`". There's no other detection.
- **Cost**: O(1) per report, no timers except the alert rate limit, and no polling or process scanning, so it's fine on any potato.

**`app` → harness mapping** (for terminals where the user typed the agent by hand):

| 7501 `app` | harness |
|---|---|
| `claude-code` | `claude` |
| `codex` | `codex` |
| `pi` | `pi` |
| `omp`, `oh-my-pi` | `omp` |
| `opencode` | `opencode` |
| anything else | `other` (status still shown) |

### 2. Per-harness table

| | **Claude Code** (`claude`) | **Codex** (`codex`) | **Pi** (`pi`, [earendil-works/pi](https://github.com/earendil-works/pi), formerly badlogic/pi-mono) | **OhMyPi** (`omp`, [can1357/oh-my-pi](https://github.com/can1357/oh-my-pi)) |
|---|---|---|---|---|
| Status mechanism | OSC 7501 native, **needs the probe answered** ([terminal-config](https://code.claude.com/docs/en/terminal-config#see-session-status-in-your-terminal)) | OSC 7501 native, sent without probing, **no `kind`** (Orca matrix) | OSC 7501 native, probe required; `PI_PROGRAM_STATUS=1` forces, `=0` disables | OSC 7501 native, sent without probing, `kind` permission/question |
| Min version | 2.1.295 | 0.163.0 (verified by Orca; 7501 merged ~Oct 9, [openai/codex#52725](https://github.com/openai/codex/pull/52725)) | 1.1.0 | 18.10.3 (verified by Orca) |
| 7501 `app` | `claude-code` | `codex` [INFERENCE: Orca maps it identity] | `pi` | `omp` (awslabs CAO provider notes `app=omp`); Herdr also matches `oh-my-pi` |
| Gotchas | No status inside tmux (Claude asks tmux, not us), or with `CLAUDE_CODE_DISABLE_TERMINAL_TITLE=1`; workspace-trust dialog in new worktrees | Add `--no-daemon` (shared daemon would take the first terminal's identity and die with it: `herdr-app/defaults/AGENTS.md:1112`); dir trust prompt on new dirs | none known | Emits OSC 133 marks (do not honor 133) |
| Hook install location (**v1: none**; M5 fallback only) | `~/.claude/settings.json` (or `$CLAUDE_CONFIG_DIR/settings.json`), key `hooks` | `$CODEX_HOME/hooks.json` (default `~/.codex/hooks.json`, `%USERPROFILE%\.codex\hooks.json`) + user must trust it via `/hooks` | `~/.pi/agent/extensions/zookeepr.ts` | omp extension dir [INFERENCE: `~/.omp/agent/extensions/`, verify against [omp docs](https://github.com/can1357/oh-my-pi/blob/main/docs/extensions.md)] |
| Skill location | `~/.claude/skills/zookeepr/SKILL.md` | `~/.agents/skills/zookeepr/SKILL.md` ([Codex skills](https://developers.openai.com/codex/skills)) | `~/.agents/skills/…` ([pi skills](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/skills.md)) | `~/.agents/skills/…` (omp's `agents` provider; omp ignores `~/.claude/skills`, per [omp skills.md](https://github.com/can1357/oh-my-pi/blob/main/docs/skills.md)) |
| New session | `claude --session-id <uuid> [prompt]` | `codex [--no-daemon] [prompt]` | `pi --session-id <id> [prompt]` | `omp --session-id <uuid> [prompt]` |
| Resume (known id) | `claude --resume <uuid>` | `codex [--no-daemon] resume --last` (scoped to cwd) or `codex resume <id>` | `pi --session-id <id>` (opens or creates) | `omp --session-id <uuid>` (opens or creates) |
| Continue (unknown id) | `claude --continue` | `codex resume --last` | `pi --continue` | `omp --continue` |
| Initial prompt | positional `"query"` ([CLI ref](https://code.claude.com/docs/en/cli-reference)) | positional `PROMPT` | positional message ([pi CLI](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/cli.md)) | positional; later positionals become later turns ([omp CLI](https://github.com/can1357/oh-my-pi/blob/main/docs/cli-reference.md)) |

Each `--session-id` flag is documented in the CLI references linked above (Claude: "must be a valid UUID"; pi: letters, digits, `.`, `_`, `-`; omp: lowercase UUID). `--no-daemon` is probed once per environment (`codex --help` contains `--no-daemon`) and cached alongside the env probe.

### 2a. Updates (checked 2026-12-22)

What each harness's own updater installs, and where that version is published. Read from the updaters' sources and
docs; the addresses were fetched on that day.

| | Updater | Where it takes the version from | What zookeepr asks |
|---|---|---|---|
| Claude Code | `claude update` ([setup docs](https://code.claude.com/docs/en/setup#update-claude-code)); follows `autoUpdatesChannel` (`latest`, the default, or `stable`) of `settings.json`. Homebrew, WinGet, apt, dnf and apk installs update with their package manager | native: `downloads.claude.ai/claude-code-releases/{latest,stable}` (plain text, 7 bytes); npm: the package's dist-tags `latest` / `stable`. Both had 2.1.356 / 2.1.352 | the same, by install and channel |
| Codex | `codex update` ([`update_action.rs`](https://github.com/openai/codex/blob/main/codex-rs/tui/src/update_action.rs)): the package manager that installed it (`npm install -g @openai/codex`, bun, pnpm, brew) or the [standalone installer](https://chatgpt.com/codex/install.sh) with `CODEX_NON_INTERACTIVE=1` | standalone: `releases.openai.com/codex/channels/latest` (`tag_name`, 58 KB), GitHub's latest release as the fallback; npm: `latest` | standalone: that channel file; under `node_modules`: `registry.npmjs.org/@openai/codex/latest`. A pre-release would be "updated" back to the last release, so an older published version is never offered |
| omp | `omp update` ([`update-cli.ts`](https://github.com/can1357/oh-my-pi/blob/main/packages/coding-agent/src/cli/update-cli.ts)); `--check` only looks; `--canary` / `--stable` switch the channel | the npm dist-tag `latest` or `canary` for every kind of install, a registry of the user's `.npmrc` included | the dist-tags of `@oh-my-pi/pi-coding-agent`; `canary` when the installed version is one |
| Pi | `pi update` ([`package-manager-cli.ts`](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/src/package-manager-cli.ts)): Pi alone, not its extensions; npm, pnpm, yarn, bun or its managed install | `pi.dev/api/latest-version` ([`version-check.ts`](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/src/utils/version-check.ts)) for every kind of install | the same (78 bytes) |

| OpenCode 1 | `opencode upgrade` ([`installation/index.ts`](https://github.com/anomalyco/opencode/blob/v1.19.6/packages/opencode/src/installation/index.ts)): the package manager that installed it (npm, bun, pnpm, yarn, Homebrew, Scoop, Chocolatey) or its install script; stays on 1 without `--major` (checked 2026-12-25) | npm: `latest` of `opencode-ai`; Homebrew, Scoop and Chocolatey: their own index | `registry.npmjs.org/opencode-ai/latest` (`version`) |
| OpenCode 2 | `opencode upgrade`: npm, bun, pnpm, Homebrew or its native install (checked 2026-12-25) | its own service, `opencode.ai/update/api/latest/cli/<kind of install>` | `opencode.ai/update/api/latest/cli/npm` (`version`, under 1 KB); now and then it answers 503, then the version is unknown until the next check |

- None of them asks a question on these paths [INFERENCE from the sources; no updater was run]. They get no input anyway.
  OpenCode 1 is the exception: a program file that no known installer owns makes it ask `Install anyways?` and wait
  (observed with a copied binary). zookeepr stops it at its 10 min and shows the question.
- Not known to zookeepr, so an offered update may end without a change, which is then reported: Claude Code's
  `minimumVersion`, `DISABLE_UPDATES` and managed settings, an npm mirror that lags, omp's `update.channel` switched
  without an update since.

### 2b. OpenCode 1 and 2 (checked 2026-12-25)

One program name, two programs: OpenCode 1 (npm `opencode-ai`) and OpenCode 2 (npm `@opencode/cli`), of which the one
found first on the `PATH` runs. Read from the sources of 1.19.6 and 2.6.7
([anomalyco/opencode](https://github.com/anomalyco/opencode)) and tried on Linux and native Windows with throwaway homes and a
scripted model server. The plugin was tried on 1.15.0, 1.17.0, 1.18.0, 1.19.6, 2.1.0 and 2.6.7.

| | OpenCode 1 | OpenCode 2 |
|---|---|---|
| Tested from | 1.15.0 | 2.1.0; 2.0.x tells no status |
| `--version` | `1.19.6` | `opencode v2.6.7` |
| Where a session runs | in the terminal's own process | in one background service per user, shared by its terminals, the web and the desktop app |
| OSC 7501 | none; zookeepr's plugin sends it | native, `app=opencode`, after the probe is answered; kinds `permission` and `question`; a child report per session |
| End of a turn | `idle` | `idle`; `done` only with its experiment `terminal-results` |
| New session | none before the first message; `--session <unknown id>` ends with `Session not found` | none before the first message; `--session <unknown id>` creates it |
| Resume, continue | `--session ses_…`, `--continue` | the same |
| Prompt | `--prompt=<text>`, sent at the start | the same |
| Plugin of the interface | an entry in `tui.jsonc` or `tui.json`, function `tui(api)` | each folder of `<config>/plugins` with a `tui.js`, function `setup(context)`; it does not read `tui.jsonc` |
| Pasted image path | attached as `[Image 1]` | the same |
| Skills | `~/.agents/skills` | the same |

- **The prompt is one word.** An operand is the folder to open, and `--prompt --help` in two words prints the help.
- **An interrupted or failed turn looks like a finished one**: all three end in `idle`. So `idle` after `working` counts as
  a result.
- **The service of 2 keeps the terminals apart.** Its interface uploads the environment of its terminal for each session, so
  the commands of an agent see their own `ZOOKEEPR_TERMINAL_ID` (seen with two terminals on one service). The service
  itself, and the MCP servers it starts, have the environment of the terminal that started it first. `--standalone` would
  give every terminal a server of its own; Herdr does not use it and neither do we.
- **On Linux and WSL the service lives on** when the tab that started it closes or zookeepr stops, being in a session of its
  own. **On native Windows it ends with that tab**, whose job object ends every program started in it (Herdr's does too).
  The other tabs start a new one within seconds; a message sent right then stayed in the input field, unsent, and a turn
  underway in them stops [INFERENCE].
- **2 removes `OSC7577_TOKEN` and does not report how to resume itself**, so the plugin is the only source of the session.
- **The config folder** is `$OPENCODE_CONFIG_DIR`, else `$XDG_CONFIG_HOME/opencode`, else `~/.config/opencode`, on Windows too.
- **Herdr** ([`herdr-tui-session.js`](https://github.com/herdrdev/herdr-app), fc0f99a5) solves the session the same way: a plugin in
  the interface's process, one plain object for both versions, that polls the route. Orca starts a server of its own only
  for accounts it manages.
- **Windows:** the npm packages install a `.cmd` shim whose target is a real `opencode.exe`, which zookeepr starts directly.
- **`OPENCODE_CONFIG_DIR` and version 1:** with a plugin of the interface it installs its npm package `@opencode-ai/plugin` in
  that folder at the first start, and the screen can stay empty until that is done (once up to a minute on a busy Windows
  computer). It does not do so in the usual config folder.
- **Seen without our plugin too:** 1 sometimes drops an Enter that comes within the first second.

### 2c. GitHub Copilot CLI (checked 2026-12-30)

`@github/copilot` 1.0.129 (npm), run in a throwaway home without network against a local model; `copilot --help`, `copilot help environment|hooks|input|permissions`, https://docs.github.com/copilot/how-tos/copilot-cli and https://github.com/github/copilot-cli.

- **Status**: OSC 7501 with `app=copilot`, by itself since 1.0.107: `working`, `done`, `idle`, `error`, `blocked` with `permission` or `question`. While it asks whether to trust the folder: `idle`.
- **Its input box has two looks**: `┃` in a frame of half blocks where it has truecolor (`COLORTERM`) and the terminal answers for its background (OSC 11), as in zookeepr; else `❯` between two rules.
- **Session**: `--session-id <uuid>` opens or creates it, also after a quit before the first message. `--resume=<id>` fails for one it does not know; its value is optional, so it stands in the same word. `--continue` takes the latest of the repository.
- **Resume report**: OSC 7577 `copilot --resume=<id>` with its permission options, since 1.0.119, after the first message; not with a `COPILOT_HOME`, nor with `--sandbox`.
- **Prompt**: `-i`, `--interactive <prompt>`; there is no operand. A prompt that looks like an option has to stand in the same word.
- **Hook**: every `*.json` in `<config>/hooks`, `{"version": 1, "hooks": {"SessionStart": [{"type": "command", "bash": …, "powershell": …, "timeoutSec": …}]}}`. With the event in Pascal case the input has Claude Code's names (`hook_event_name`, `session_id`, `source`), without a transcript. It runs at the first message of a session, not when one is only opened; `source` is `new` or `resume`. It inherits the terminal's variables.
- **A Copilot in the shell of another**: that shell has `COPILOT_AGENT_SESSION_ID`, the outer session, and the hooks of the inner one inherit it.
- **Folders**: `$COPILOT_HOME`, else `~/.copilot`; cache `$COPILOT_CACHE_HOME`, else `$XDG_CACHE_HOME/copilot`, `~/.cache/copilot` or `%LOCALAPPDATA%\copilot`. Skills also from `~/.agents/skills`.
- **Images**: a pasted path of an image is attached (`copilot help input`; not tried).
- **Updates**: `copilot update` asks nothing and reads `api.github.com/repos/github/copilot-cli/releases/latest` for npm and standalone alike (its program text); `tag_name` is `v<version>`. By itself it also downloads newer versions into its cache and runs those.
- **`--version`**: `GitHub Copilot CLI 1.0.129.` It asks no network, writes no log and nothing into its folder (traced with 1.0.107 and 1.0.129), with or without `--no-auto-update`. Where that version was never started it unpacks itself into its cache first, as its first start does.
- **Installs**: npm (a node entry, `npm-loader.js`; a `.cmd` on Windows), winget and its own script (one program file).

### 2d. Options a hand-typed agent comes back with (checked 2026-12-27)

The table is `Spec::options` in `crates/zookeepr/src/agent/harness/<name>.rs`: model, effort, profile, added folders and
permission settings (restrictions too, since leaving one out would give more access than was typed). Sources:

| Program | Read from |
|---|---|
| Claude Code | `claude --help` of 2.1.358; `--add-dir`, `--disallowedTools` and `--tools` take every following word |
| Codex | `codex --help` and `codex resume --help` of 0.180.0; effort is `-c model_reasoning_effort=…` |
| omp | `omp --help` of 19.8.14 |
| Pi | [`docs/cli.md`](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/cli.md) and `src/cli/args.ts` |
| OpenCode | 1: [CLI docs](https://opencode.ai/docs/cli/); 2: [`commands.ts`](https://github.com/anomalyco/opencode/blob/v2/packages/cli/src/commands/commands.ts), whose interface takes no `--model` |
| Copilot | `copilot --help` of 1.0.129. What takes a value or none (`--resume`, `--allow-tool`) is not listed, since its next word may be an option |

Seen on Linux: Claude Code's native program, Copilot (1.0.129), OpenCode (1.19.6) and omp under `bun` keep their arguments in `/proc/<pid>/cmdline`. Pi (1.6.1) does not: it sets
Node's `process.title`, which leaves `pi` and nothing but zero bytes, so its extension tells zookeepr `process.argv`. omp
(19.4.1), Pi (1.7.0) and Codex (0.176.0, not on Windows) also report how to resume themselves over OSC 7577, which
takes precedence: those come back with what they chose to report.

### 2e. Folders (checked 2026-12-30)

The variables that move where a program keeps its settings, its login or its conversations, as its own code names them (`Spec::folder_vars`); `HOME` moves all of them.

| Harness | Variables |
|---|---|
| Claude Code (2.1.358) | `CLAUDE_CONFIG_DIR`: everything, transcripts under `projects/` too; `~` is not expanded, and `.claude.json` moves into it |
| Codex (0.180.0) | `CODEX_HOME`: everything; `CODEX_SQLITE_HOME`: its database |
| omp | `PI_CODING_AGENT_DIR`, `PI_CONFIG_DIR` (the name of its folder), `PI_CODING_AGENT_SESSION_DIR`, `XDG_DATA_HOME`, `XDG_STATE_HOME` |
| Pi | `PI_CODING_AGENT_DIR`, `PI_CODING_AGENT_SESSION_DIR` |
| OpenCode (1.19.6) | `OPENCODE_CONFIG_DIR`, `XDG_CONFIG_HOME`: settings and plugins; `XDG_DATA_HOME`, `XDG_STATE_HOME`, `OPENCODE_DB`: conversations and login |
| Copilot | `COPILOT_HOME`: everything |

### 2f. What a first character does in a prompt (checked 2026-12-30)

Each program was started with the prompt as its launch passes it, in a folder it trusts, against a made-up model.

| Prompt | Claude Code 2.1.358, omp 19.9.0, Pi 1.12.0, OpenCode 2.7.0 | Codex 0.180.0, Copilot 1.0.129 |
|---|---|---|
| `!touch x` | text for the model | **runs `touch x`** without a question; not with a space or a second `!` before it |
| `/exit`, `/help` | its own commands, where it has them | the same; Copilot `/allow-all` too |
| `@file`, `#note`, `$x`, `&x` | text, or the file for the model; Pi attaches `@file` | text, or the file for the model |

Typed into its composer (pasted, then Enter), in OpenCode all of it is text (checked 2026-12-31):

| Harness | Runs at once | Behind |
|---|---|---|
| Claude Code | `!touch x` | nothing |
| Codex | `!touch x` | control characters, which it drops (U+0001, U+0085); behind a blank it is text |
| omp | `!touch x`, `!!…`; `$ …` and `$$ …` as Python, not `$x` nor a `$ …` that looks copied from a shell (`$ cargo test`, `$ a \| b`) | any blank, also U+00A0, U+3000, U+FEFF, U+2028 |
| Pi, Copilot | `!touch x` | the same blanks |

### 3. Agent launch

`HarnessSpec` is a static table in code, not user config in v1:

```rust
pub struct HarnessSpec {
    pub key: &'static str,                 // "claude" | "codex" | "pi" | "omp"
    pub program: &'static str,             // executable name
    pub app_ids: &'static [&'static str],  // 7501 app values
    pub new: fn(&Launch) -> Vec<String>,   // argv for a new session
    pub resume: fn(&Launch) -> Vec<String>,// argv to resume (session id known or not)
    pub session_id: SessionId,             // Uuid | None (codex)
}
pub struct Launch { pub session: Option<String>, pub prompt: Option<String>, pub extra: Vec<String> }
```

**Persisted per agent terminal** (owned by the projects/persistence chunk):

```json
{ "terminal": "t12", "harness": "claude", "session": "550e8400-…", "env": "wsl:Ubuntu-24.04",
  "cwd": "/home/u/src/app.wt/feat-x", "project": "p3", "worktree": "w7", "extra": ["--model","opus"] }
```

**Wrapping per environment.** The agent is the PTY program, so exit equals end of status. These are ownership notes for terminal core:
- **Linux / WSL (spawned by the `zk host` guest)**: argv is `[$SHELL, "-lic", "PATH=\"$ZK_BIN_DIR:$PATH\"; exec \"$@\"", "zk", <harness argv…>]`. PATH is prepended again because some `/etc/profile`s reset it (Arch). A login-interactive shell is needed so PATH from `.bashrc`/nvm is loaded (Herdr's `installed_here` uses `-lic` for the same reason). For fish, use `exec $argv`. For unknown shells (nu, etc.), fall back to `/bin/sh -c 'exec "$@"'` (Herdr `programs.rs:150`). `$SHELL` is probed once per env.
- **Windows native**: resolve `program` via PATH + PATHEXT.
  - A `.exe` is spawned directly with the prompt in argv.
  - A `.cmd`/`.bat` runs as `cmd.exe /d /s /c <shim> <args>` **without** the prompt. The prompt is pasted after the first 7501 report (≤ 30 s, then give up and report `prompt_sent:false`).
- **Exited terminal**: the UI shows `exited <code>` with **[Resume]**, which runs `resume` argv in the same slot, and **[Shell]**, which opens a plain shell. `zk agent resume <t>` does the same.
- **App restart**: agent terminals come back as *stopped* with Resume. Nothing auto-starts, which keeps a weak PC calm. An optional setting can add auto-resume later.
- **Env added for every terminal** (terminal core sets these; values decided with TerminalCore):
  - `ZK_TERMINAL_ID=t12`
  - `ZK_SOCKET=<socket path valid in that env>`
  - `ZK_CLI=<absolute path of zk in that env>`
  - `ZK_ENV=linux|windows|wsl:<distro>`
  - `ZK_BIN_DIR=<dir holding zk>`, also prepended to PATH at spawn and again by the shell integration after rc files
  - `TERM=xterm-256color`, `COLORTERM=truecolor`
  - `TERM_PROGRAM=zookeepr` (TerminalCore's choice). Herdr uses `ghostty` so harnesses enable their Ghostty-specific features; 7501 is probe-based and doesn't care. Revisit only if a harness degrades its keyboard handling.
  - No user env is ever unset.

### 4. Control transport

```text
            Linux app                     Windows app
 zk ──AF_UNIX──► $XDG_RUNTIME_DIR/        zk.exe ──AF_UNIX (uds_windows)──► %LOCALAPPDATA%\zookeepr\zk.sock
                 zookeepr/zk.sock
                                          WSL distro D:
                                          zk ──AF_UNIX──► guest.sock ◄ zk host --stdio ══stdio frames══► app
```

- **Endpoints**:
  - Linux: `$XDG_RUNTIME_DIR/zookeepr/zk.sock`, else `~/.local/state/zookeepr/zk.sock`. The dir is created 0700, and an existing dir with wrong permissions is refused, not repaired.
  - Windows: `%LOCALAPPDATA%\zookeepr\zk.sock` (AF_UNIX, Windows 10 1803+; profile ACL = user only).
  - WSL guest: `zk host` binds `$XDG_RUNTIME_DIR/zookeepr/guest.sock`, else `~/.cache/zookeepr/guest.sock`.
  - The client picks `ZK_SOCKET` if set, else the platform default.
- **Single instance**: on startup the app tries `connect()`. If that succeeds, it sends `{"v":1,"cmd":"app.raise"}` and exits (Herdr `control.rs:77`). Otherwise it removes the stale file and binds.
- **Framing**: one request line (UTF-8 JSON, ≤ 1 MiB) and one response line per connection, then close. A thread is spawned per connection (`std::os::unix::net` / `uds_windows`) and the request is posted to the UI thread over a channel. There's no async runtime and no keep-alive.
- **zk host relay frames** (added to TerminalCore's stdio protocol): `ctl.open {conn}`, `ctl.req {conn, line}`, `ctl.resp {conn, line}`, `ctl.close {conn}`. The app overwrites `caller.env` with `wsl:<distro>` from the pipe it came on. zk host imposes no timeout of its own; the client sets it.
- **Timeouts**:
  - client read timeout: default 10 s;
  - `terminal new` / `agent spawn` / `worktree create`: 60 s;
  - `agent wait`: `--timeout` + 5 s.
  - The server never lets a request hang the UI thread. Long work (git) runs off-thread and replies later.
- **Auth**: none beyond same-user OS permissions, as in hc (`herdr-core/docs/security.md`). Document in the skill that zk can control every zookeepr terminal.
- **Sandboxes**: Claude's bash sandbox (bwrap) and Codex's Linux sandbox may block `connect()` to sockets outside the workspace. zk maps `EACCES`/`EPERM`/`ENOENT`-under-sandbox to error kind `sandbox_denied`, with the hint "re-run this zk command with escalated permissions" (Orca does the same for `runtime_access_denied`).

### 5. Wire protocol (crate `zk-proto`, serde only)

```json
// request
{ "v": 1, "cmd": "worktree.create",
  "args": { "project": "zookeepr", "branch": "feat/x" },
  "caller": { "terminal": "t12", "env": "wsl:Ubuntu-24.04", "cwd": "/home/u/src/zookeepr" } }

// success
{ "ok": true, "result": { … } }

// failure
{ "ok": false, "error": { "kind": "not_found", "message": "no project named 'zookepr'", "hint": "zk project list" } }
```

- **Error kinds**: `bad_request`, `not_found`, `ambiguous`, `conflict`, `blocked` (target agent needs a person), `git_failed`, `env_unavailable` (distro stopped), `timeout`, `sandbox_denied` (client), `unavailable` (client: app not running), `internal`.
- **Exit codes**: 0 ok · 1 command error · 2 usage · 3 app unreachable.
- **Versioning**: `v` is the major version, and the server rejects other majors with `bad_request`. New optional args and result fields are additive, and clients ignore unknown fields. `zk version` prints the client version and protocol, and the app's version when reachable.
- **Selectors**: every `project`/`worktree`/`terminal` arg accepts an id (`p3`, `w7`, `t12`) or a unique human key: project name, branch name (unique within the project), worktree path, or terminal name. Omitted selectors default from `caller.terminal` (its project/worktree). Paths are interpreted **in the caller's environment**, so a relative path resolves against `caller.cwd` and zk never translates them.

**Result objects:**

```json
// Env
{ "id": "wsl:Ubuntu-24.04", "kind": "wsl", "name": "Ubuntu-24.04", "home": "/home/u", "online": true }

// Project
{ "id": "p3", "name": "zookeepr", "env": "wsl:Ubuntu-24.04", "path": "/home/u/src/zookeepr", "default_branch": "main" }

// Worktree
{ "id": "w7", "project": "p3", "branch": "feat/x", "path": "/home/u/src/zookeepr.wt/feat-x", "main": false, "head": "3f2a9c1" }

// Terminal
{ "id": "t12", "name": "claude · feat/x", "env": "wsl:Ubuntu-24.04", "project": "p3", "worktree": "w7",
  "cwd": "/home/u/src/zookeepr.wt/feat-x", "harness": "claude", "running": true, "exit_code": null, "focused": false }

// Agent (status row)
{ "terminal": "t12", "harness": "claude", "app": "claude-code", "state": "blocked", "kind": "permission",
  "msg": "approve Bash: cargo test", "since": 1765612345123, "seen": false, "session": "550e8400-…",
  "project": "p3", "worktree": "w7" }
```

In Agent rows, `state` takes the values `working`, `blocked`, `done`, `idle` or `none`; `raw` (the 7501 word) is included only with `--raw`.

### 6. `zk` v1 command spec

The CLI form is `zk <noun> <verb>` and maps 1:1 to `cmd = "<noun>.<verb>"`. Output is always pretty JSON on stdout (errors too), except `skill`/`--help`. Arguments use `clap` derive, so `--help` is generated and exact; agents rely on it.

| Command | Args | Result |
|---|---|---|
| `zk version` | none | `{client, protocol, app?}` |
| `zk skill` | none | prints the full guide (text, built in via `include_str!`) |
| `zk status` | none | `{app_version, protocol, envs:[Env], focused:{terminal}}` |
| `zk raw <cmd> [json]` | escape hatch | raw result |
| `zk env list` | none | `[Env]` |
| `zk project list` | `[--env E]` | `[Project]` |
| `zk project add <path>` | `[--env E] [--name N]` | `Project` (path must be a git repo root in that env) |
| `zk project remove <project>` | none | `{removed:"p3"}` (forgets it only; no disk changes) |
| `zk worktree list` | `[--project P]` | `[Worktree]` |
| `zk worktree create <branch>` | `[--project P] [--base REF]` | `Worktree`. Reuses an existing branch; else creates `branch` from `--base` (default: the project's default branch). Path layout comes from the worktrees chunk |
| `zk worktree remove <worktree>` | `[--force] [--delete-branch]` | `{removed:"w7"}`. Refuses with `conflict` if running terminals exist or the tree is dirty, unless `--force` (closes its terminals, `git worktree remove --force`) |
| `zk terminal list` | `[--project P] [--worktree W]` | `[Terminal]` |
| `zk terminal new` | `[--worktree W \| --project P \| --cwd DIR] [--name N] [--no-focus] [-- argv…]` | `Terminal` (no argv: the env's shell) |
| `zk terminal send <t> <text>` | `[--no-enter] [--force]` | `{sent:true}`. Pasted, bracketed if the program enabled mode 2004, then Enter after a 50 ms gap. Refuses with `blocked` while the target is blocked unless `--force` (hc semantics) |
| `zk terminal keys <t> <key>…` | keys like `enter esc ctrl+c up tab` | `{sent:n}` |
| `zk terminal read <t>` | `[--lines N=60, max 2000]` | `{terminal, cols, rows, text}`: last N lines of scrollback + screen, trailing spaces trimmed |
| `zk terminal focus <t>` | none | `{focused:"t12"}` (only when the user asked to see it) |
| `zk terminal close <t>` | none | `{closed:"t12"}` (SIGHUP/close PTY) |
| `zk agent spawn <harness>` | `[--worktree W \| --project P \| --cwd DIR] [--prompt TEXT \| --prompt-file F] [--name N] [--no-focus] [-- extra…]` | `{terminal:Terminal, harness, session, prompt_sent:"argv"\|"paste"\|"none"}`. Success means the terminal started, not that the agent is ready |
| `zk agent resume <t>` | none | `Terminal` (relaunch with resume argv; `conflict` if still running) |
| `zk agent list` | `[--project P] [--state S]` | `[Agent]` sorted by attention priority |
| `zk agent wait <t>…` | `[--until turn-end\|blocked\|exit\|change] [--timeout S=110]` | `{terminal, state, msg, timed_out}`. Returns on the first matching terminal; `turn-end` = left `working`. Default 110 s stays under Claude's 2-min Bash default; `timed_out:true` is a check-in, not a failure |
| `zk agent report <state>` | `[--kind K] [--msg TEXT] [--terminal T=$ZK_TERMINAL_ID]` | `{ok}`. Same effect as a 7501 root report; fallback channel for scripts/hooks |
| `zk notify <text>` | `[--title T]` | `{shown:true}`. Desktop/in-app notification, tagged with the caller terminal |

Typical agent flows (these go in the guide):

```sh
zk worktree create feat/login --project app         # "create worktree x in project y"
zk agent spawn claude --worktree feat/login --no-focus --prompt "Fix the login redirect bug; run tests."
zk agent wait t14 --until turn-end                   # repeat on timed_out:true
zk terminal read t14 --lines 80
zk terminal send t14 "Also add a regression test."
```

**Server-side waiting**: the server keeps `Vec<Waiter { terminals, until, deadline, reply }>`. Every status change and exit checks the waiters (usually 0–3). A single timer wheel isn't needed: each waiter gets a `sleep(deadline)` thread that sends a timeout if nothing else has replied yet.

### 7. Skill and guide shipping

**Stub** (written verbatim to `~/.claude/skills/zookeepr/SKILL.md` and `~/.agents/skills/zookeepr/SKILL.md` in each env home):

```markdown
---
name: zookeepr
description: Drive the zookeepr terminal app with the `zk` CLI - list projects, create or remove git worktrees, open terminals, start Claude Code, Codex, pi or omp agents in a worktree, read or send to their terminals, check or wait on agent status. Use when the user mentions zookeepr, or asks to create a worktree/terminal or start, message, or check another agent while ZK_TERMINAL_ID is set.
---
<!-- zookeepr:managed v1 — edit this line out to stop zookeepr from updating the file -->
# zookeepr
If `ZK_TERMINAL_ID` is unset you are not inside zookeepr: say so and stop.
Run `"$ZK_CLI" skill` (or `zk skill`) once and follow that guide; it matches the installed app.
Your own terminal is `$ZK_TERMINAL_ID`. All output is JSON; errors carry a `hint`.
If zk fails with `sandbox_denied`, re-run that command with escalated permissions.
```

**Guide** (`zk skill`, about 120 lines, in `crates/zk/src/GUIDE.md`). It covers:
- concepts (environment > project > worktree > terminal; ids vs names);
- inspect first (`zk status`, `project list`, `agent list`);
- the flows above;
- the rules:
  - create/focus tabs only when asked (`--no-focus` otherwise);
  - never answer another agent's permission prompt: tell your user;
  - use `agent wait`, never sleep loops;
  - close/remove only what you created;
  - the prompt goes in `--prompt`, not via `send`;
  - `blocked` means a person is needed;
- error kinds;
- the WSL note: paths are in your own environment.

These rules adapt `herdr-app/src/SKILL.md` and `herdr-core/.../SKILL.md`; the wording is our own.

**Install** (owned by `skills.rs` in the app):
- When: on first run and after each app update, for every **enabled** env: Windows `%USERPROFILE%`, Linux `$HOME`, and each WSL distro `$HOME` via zk host `fs.write`.
- Write when the file is missing, or when it carries the `zookeepr:managed` marker and its content differs. Write to a temp file, then rename.
- Never touch a file whose marker was removed.
- `zk raw app.skills '{"remove":true}'` and a Settings toggle remove both copies, but only if they are still marked.
- Respect `CLAUDE_CONFIG_DIR` when set in that env [INFERENCE: Claude reads `$CLAUDE_CONFIG_DIR/skills`; verify].

### 8. Hook fallback (designed, not built in v1)

Build this only if a harness drops or breaks 7501. It goes through one channel: `zk agent report` (socket), never a tty write, since hooks have no tty.
- **Guard**: every hook command is `[ -n "$ZK_TERMINAL_ID" ] && "$ZK_CLI" agent report <state> --hook <harness> || true`, with a PowerShell twin on Windows. Agents run outside zookeepr are therefore unaffected and never fail.
- **Marker**: every managed entry's command contains `--hook`. Install = parse → drop entries whose command contains `"$ZK_CLI" agent report` → append ours → write atomically, with one-time backup `*.zk-bak`. Uninstall = the same filter, nothing appended. If parsing fails, abort and report; never overwrite.
- **Claude** (`settings.json` → `hooks`):
  - `UserPromptSubmit → working`
  - `Notification` matcher `permission_prompt|elicitation_dialog → blocked`
  - `Notification` matcher `idle_prompt → idle`
  - `Stop → done`
  - Event names per the [hooks reference](https://code.claude.com/docs/en/hooks).
- **Codex**: `$CODEX_HOME/hooks.json` with `UserPromptSubmit`, `PermissionRequest`, `Stop`. The user must approve it in `/hooks` (hash trust); zookeepr must not bypass trust. Don't use `notify` in `config.toml`: it is a single value and would clobber the user's own.
- **pi/omp**: a 20-line TS extension calling `zk agent report` on agent start/end events (`pi.on(...)`; [pi extensions](https://pi.dev/docs/latest/extensions), [omp hooks](https://omp.sh/docs/hooks)).
- **Precedence** if both sources speak: the latest report wins, with no 2-minute rules like Orca's.

## Interfaces to other chunks

- **Terminal core (TerminalCore)**, which I need:
  1. `OPT_PROGRAM_STATUS` registered for every terminal (so libghostty answers `OSC 7501;?`), with reports forwarded as `(terminal, StatusReport)`. Probe replies (`write_pty` responses) must be flushed back to the PTY promptly, also through zk host.
  2. `ChildExited{code}` per terminal.
  3. Spawn with argv + env + cwd in any env, including the login-shell `exec` wrapper.
  4. `read_text(lines)`, `paste(text)` (bracketed when mode 2004 is set), `encode_key(name)`.
  5. Optional bell, OSC 9/777 callbacks.
  6. Windows-native ConPTY **v2** bundled (`conpty.dll` + `OpenConsole.exe`), otherwise Claude/pi never get the probe reply.
  7. zk host: relay frames `ctl.*`, `fs.read`/`fs.write` for skill install, multi-call as `zk`, and `ZK_*` env.

  Already agreed by message.
- **I provide to terminal core**: `HarnessSpec` argv builders and the `ZK_*` env contract.
- **UI**: I provide `AgentStatus::shown()`, priority sort, alert events `{terminal, kind: NeedsInput|Done, title, msg}` and the no-status hint text. I need: a sidebar list grouped env > project, a focus+window-focus signal for `seen`, Resume/Shell buttons on exited agent terminals, desktop notifications (Linux D-Bus / Windows toast) with rate limiting, and a "New agent" menu (harness × worktree).
- **Projects/worktrees**: I need `project.list/add/remove` and `worktree.list/create/remove` as plain functions returning the shapes above. Git runs in the right env (zk host `exec` for WSL). Persistence of the agent-terminal record (§3) belongs there too. Selector resolution (name → id) belongs there as well.
- **Usage (UsageTracking)**: no dependency. `zk` could later expose `usage.show`; this is not in v1.
- **Architecture**: crates are `zk-proto` (serde types + framing), `zk` (CLI bin, depends on `zk-proto`, `clap`, `serde_json`, and `uds_windows` on Windows), and in-app `control.rs` (listener + dispatch) and `agents.rs` (status store, harness table, wait). One app instance per user. Startup cost is near zero: bind one socket and start one thread.

## Risks & unknowns

1. **ConPTY on Windows-native**: in-box ConPTY v1 strips unknown OSC and drops probe replies, so status silently never appears. Mitigation: bundle ConPTY v2 (Herdr does). Microsoft hasn't formally declared the NuGet package supported for third parties ([microsoft/terminal#15065](https://github.com/microsoft/terminal/issues/15065)). It is MIT and signed.
2. **Harness regressions / version skew**: older Claude/Codex/pi/omp give no status, and one harness may change 7501 behavior. Mitigations: the no-status hint, the documented hook fallback (§8), and a release checklist to re-verify the four harnesses against each version, like Orca's matrix.
3. **Sandboxed agents** (Codex workspace-write, Claude bash sandbox) may be unable to `connect()` to the socket, so `zk` calls fail. Mitigation: the `sandbox_denied` error + skill hint. [INFERENCE] Not tested; test Codex in WSL early (M3).
4. **Trust dialogs in fresh worktrees** (Claude workspace trust, Codex directory trust) can hold back the argv prompt or block a spawned agent. They show as `blocked` only if the harness reports it. Codex reports no `kind`, so it might show nothing.
5. **Codex resume `--last`** picks the wrong session if several Codex sessions share a worktree. Upgrade path: read `$CODEX_HOME/sessions/**/rollout-*.jsonl` `session_meta.cwd` to capture the id.
6. **tmux inside a zookeepr terminal**: Claude asks tmux, so status is lost. Document it; don't fix it.
7. **The 7501 spec is young** (rev 0.4, no license on the spec text, governance open). Parsing lives in libghostty, which limits our exposure.
8. **WSL quoting of argv prompts** through `wsl.exe → zk host spawn`: [INFERENCE] safe because zk host receives argv frames, not a command line. Verify newlines and quotes survive.
9. **Skill locations drift** (e.g., if Claude starts reading `~/.agents/skills` too, you get duplicate skills). That is harmless: identical content, and omp dedups.

## Open questions for the user

1. **Auto-install the skill stub into `~/.claude/skills` and `~/.agents/skills` (Windows home + each WSL distro + Linux)?** Recommended: **yes, on by default**, with a toggle in Settings and removal on toggle-off. The files are tiny and marked as managed.
2. **Should `zk agent spawn` / `zk terminal new` focus the new tab by default?** Recommended: **no, unless the user asked** (`--focus` opt-in for agents). The guide tells agents to pass `--focus` only on request; humans using the UI menu always get focus.
3. **Restore agents after an app restart: auto-resume or show a Resume button?** Recommended: **Resume button**, to save CPU/RAM on weak machines.
4. **Pre-trust new worktrees for Claude/Codex** (edit `~/.claude.json` / `config.toml` trust entries) so spawned agents don't stall on trust dialogs? Recommended: **no in v1**. It edits more user config; revisit if it proves annoying.
5. **Add `--no-daemon` to Codex automatically?** Recommended: **yes** (Herdr and Orca both do), when `codex --help` advertises it.

## Work items

- [ ] `zk-proto` crate: `Request{v,cmd,args,caller}`, `Response`, `ErrorKind`, result structs (Env, Project, Worktree, Terminal, Agent), line framing ≤ 1 MiB (M0, S)
- [ ] App `control.rs`: socket bind (Linux `$XDG_RUNTIME_DIR/zookeepr`, Windows `%LOCALAPPDATA%` via `uds_windows`), 0700 dir check, single-instance `app.raise`, thread-per-connection → UI channel → reply (M0, S)
- [ ] `zk` CLI binary: clap derive for all v1 commands, `ZK_SOCKET`/`ZK_TERMINAL_ID` caller context, exit codes 0/1/2/3, `sandbox_denied`/`unavailable` mapping, `zk version`, `zk raw` (M0, M)
- [ ] Commands `status`, `env list`, `notify` (M0, S)
- [ ] Register `OPT_PROGRAM_STATUS` per terminal + consume reports; verify the `OSC 7501;?` reply reaches the PTY (Linux, WSL via zk host, Windows ConPTY v2) (M1, S)
- [ ] `agents.rs` status store: root-record apply, clear, exit rule (no OSC 133), turn/seen_turn, `shown()`, priority sort, msg sanitizing (bidi/invisible chars) (M1, M)
- [ ] Unit tests for the status state machine: transitions, exit keeps done/error, seen logic, alert rules; port Herdr test cases with attribution (Apache-2.0) (M1, S)
- [ ] Commands `terminal list/new/send/keys/read/focus/close` incl. bracketed paste + 50 ms Enter gap and blocked-refusal (M1, M)
- [ ] zk host relay: guest socket listener + `ctl.open/req/resp/close` frames; multi-call `zk` mode; `ZK_*` env injection (coordinate with TerminalCore) (M1, M)
- [ ] Commands `project list/add/remove`, `worktree list/create/remove` wired to the projects chunk, selector resolution (id or unique name/branch/path) (M2, M)
- [ ] `HarnessSpec` table for claude/codex/pi/omp: new/resume/continue argv, session-id generation (uuid v4), `app` id mapping (M3, S)
- [ ] Launch wrapper per env: `$SHELL -lic 'PATH="$ZK_BIN_DIR:$PATH"; exec "$@"'` (bash/zsh), fish variant, sh fallback; Windows PATH+PATHEXT resolution, `.cmd` → cmd.exe without prompt (M3, M)
- [ ] Per-env probes cached: login shell, `codex --help` → `--no-daemon` (M3, S)
- [ ] Prompt delivery: argv default; paste-after-first-7501 fallback (30 s, `prompt_sent` result) for Windows shims and > 24 KiB prompts (M3, S)
- [ ] Commands `agent spawn/resume/list/report`; persist the agent-terminal record (harness, session, env, cwd, extra) (M3, M)
- [ ] `agent wait` waiters (until turn-end|blocked|exit|change, timeout 110 s default) (M3, S)
- [ ] Exited-agent UI hooks: Resume / Shell actions; restart restores agents as stopped (M3, S)
- [ ] Alert events + rate limit (1 per terminal per 5 s) → notification layer; no-status hint after 30 s for known harnesses (M3, S)
- [ ] Guide `GUIDE.md` (`zk skill`) + stub `SKILL.md`; skill installer for Windows/Linux homes and each WSL distro via zk host `fs.write`, marker-guarded, atomic; Settings toggle + removal (M3, M)
- [ ] Manual verification matrix: each harness × {Linux, WSL, Windows-native} shows working/blocked/done; record versions in `docs/` (M3, M)
- [ ] Optional: bell / OSC 9 / OSC 777 → in-app/desktop notification (M5, S)
- [ ] Optional fallback hooks (`zk agent report --hook`): Claude settings.json, Codex hooks.json (user trusts via `/hooks`), pi/omp extension; idempotent install/uninstall with backup; only if a harness regresses (M5, L)
- [ ] Codex session-id capture from `$CODEX_HOME/sessions` rollout files to replace `resume --last` (M5, S)
