> Non-authoritative research. Superseded by docs/DECISIONS.md wherever they conflict.

# Cross-document conflicts and canonical decisions

> **Research input, not authoritative.** This was written during planning on 2026-12-13. Where it disagrees with [`../DECISIONS.md`](../DECISIONS.md), the decision record wins. Superseded topics include: PTYs in the GUI process, the `zk`/`ZK_*` names, the `zk guest`/`zk-host` relay, passive-only usage, the right agent panel and `~/.cache` deploy paths. See [`../PLAN.md`](../PLAN.md) for the current design.

These are proposed planning decisions, not verified implementations. References identify the competing proposals; external facts should be checked at the linked primary sources before implementation. Milestone labels below are a single dependency-ordered proposal, not evidence that any work is done.

### C1: Guest helper name and deployment

**Sources:** `docs/research/terminal-core.md:16-21,355-360`; `docs/research/agents.md:15-17`; `docs/research/projects-worktrees.md:14-15`; `docs/research/architecture.md:12-14,286-300,384`.

**Conflict:** The same Linux multicall program is called `zk host --stdio`, `zk guest`, and `zk-host`; its deployment is either `~/.cache/zookeepr/<ver>/zk` with a bin symlink or `~/.local/share/zookeepr/bin/zk-<ver>-<hash>`.

**Proposed canonical resolution:** `zk host --stdio`, deployed lazily at `~/.cache/zookeepr/<version>/zk` with `~/.cache/zookeepr/bin/zk` pointing at it. `zk-host` is descriptive prose only, never another executable or command; use version plus content verification for updates.

### C2: Binary packaging and CLI name collision

**Sources:** `docs/research/terminal-core.md:355-359,526-529`; `docs/research/architecture.md:12-14,514-530,725-733`; `docs/research/agents.md:17`.

**Conflict:** Windows either embeds guest `zk` in the GUI or ships `linux/zk` separately; installation also adds `zk` globally despite the proposed opt-in and an existing namesake.

**Proposed canonical resolution:** Ship `zookeepr.exe`, `zk.exe`, and a separate `linux/zk` in the Windows zip; Linux ships `zookeepr` and static `zk`. Deploy that exact guest artifact on demand; prepend the appropriate binary directory only inside managed terminals, and make global PATH installation opt-in.

### C3: Environment IDs and terminal environment variables

**Sources:** `docs/research/projects-worktrees.md:12,192-198`; `docs/research/terminal-core.md:38-40,397-400`; `docs/research/agents.md:232-244`; `docs/research/usage.md:418`; `docs/research/architecture.md:258-262,301-305,360-374`.

**Conflict:** Native environment is `native`, `local`, or `linux`/`windows`; terminal identity is `ZK_TERMINAL_ID`, `ZK_TERMINAL`, or `ZK_PANE`; the latter proposals omit `ZK_CLI` and `ZK_BIN_DIR`.

**Proposed canonical resolution:** Stable environment ID `native` or `wsl:<distro>` everywhere, with OS separately represented as an environment kind. Every terminal receives `ZK_TERMINAL_ID`, `ZK_ENV`, `ZK_SOCKET`, `ZK_CLI`, and `ZK_BIN_DIR`; no aliases. `ZK_SOCKET` and `ZK_CLI` must be meaningful in that terminal's environment.

### C4: Environment inheritance and shell integration

**Sources:** `docs/research/agents.md:228-244`; `docs/research/terminal-core.md:38-40,391-410,475-476`; `docs/research/architecture.md:301-305`.

**Conflict:** Agents says no user environment is unset, terminal core removes terminal/multiplexer variables; its bash example replaces `PROMPT_COMMAND` while its risk section says never overwrite it. Native Linux shell login behavior also differs from architecture's `$SHELL -l` (`architecture.md:277-280`).

**Proposed canonical resolution:** Inherit user environment except a documented, minimal set of stale terminal-identification/multiplexer variables; set canonical `ZK_*` last. Preserve existing prompt hooks, with per-environment opt-out; use non-login shells on native Linux and login shells for WSL, testing each supported shell.

### C5: Socket paths, isolation, and ownership

**Sources:** `docs/research/agents.md:248-265`; `docs/research/architecture.md:356-374,378-384`; `docs/research/terminal-core.md:455-458`.

**Conflict:** Linux and guest socket fallbacks use state/cache or `/tmp`; `ZK_HOME` instance isolation and its WSL guest endpoint are unspecified by the other docs. A single fixed guest socket can route two app instances to the wrong host.

**Proposed canonical resolution:** `ZK_SOCKET` is authoritative; otherwise use `$XDG_RUNTIME_DIR/zookeepr/zk.sock` on Linux, `%LOCALAPPDATA%\zookeepr\zk.sock` on Windows, and an instance-specific guest socket under the distro runtime directory. If no runtime directory exists, use a short owner-checked 0700 per-user temporary directory; carry the instance endpoint through the host handshake, and never unlink another live listener.

### C6: Crate boundaries and dependency graph

**Sources:** `docs/research/terminal-core.md:243-257`; `docs/research/projects-worktrees.md:187-190,672-675`; `docs/research/agents.md:424-428`; `docs/research/architecture.md:14-15,216-255`.

**Conflict:** Proposed workspaces have four crates (`zk-pty`, `zk`, app and sys), five (`zk-core`, `zk-term`, `zk-cli`, `zk-app`, sys), or extra `zk-model`, `zk-git`, and `zk-proto` crates. Depending on an all-purpose core risks pulling GUI, VT or TLS into the musl CLI.

**Proposed canonical resolution:** Start with architecture's five crates: `ghostty-vt-sys`, `zk-term`, `zk-core`, `zk-cli` (`zk`), `zk-app` (`zookeepr`). Keep model, PTY, protocol, git, agents and usage as core modules; gate app-only dependencies and split a protocol crate only if needed to enforce a lean guest.

### C7: PTY ownership, persistence and daemon scope

**Sources:** `docs/research/terminal-core.md:23-27,220-235`; `docs/research/architecture.md:11-12,130-141,185-208`; `docs/research/projects-worktrees.md:19-20`.

**Conflict/gap:** In-GUI PTYs agree for native environments, but WSL PTYs are necessarily owned by a child host, and 'restore' can be mistaken for live process survival.

**Proposed canonical resolution:** One GUI owns native PTYs; one nonpersistent stdio host per active WSL distro owns its Linux PTYs. Closing/crashing the GUI terminates both; persist metadata only. No daemon, detach/reattach, remoting, or replay in v1.

### C8: VT thread ownership and render interface

**Sources:** `docs/research/terminal-core.md:236-240,296-311`; `docs/research/ui-stack.md:165-174,437-444`; `docs/research/architecture.md:16,333-347,643-649`.

**Conflict:** UI assigns every VT and 6 ms byte draining to the UI thread; terminal and architecture feed under a mutex on reader threads. The frame ownership and backpressure interface therefore cannot both be implemented as written.

**Proposed canonical resolution:** Reader/demultiplexer feeds each VT under a short per-terminal lock; UI owns model/render objects and pulls immutable dirty-row snapshots on coalesced wakes. Bound work and queues, never block UI on PTY I/O, and validate library thread-affinity assumptions before committing to this design.

### C9: Threads, scheduling, and idle claims

**Sources:** `docs/research/architecture.md:333-353`; `docs/research/ui-stack.md:165-180`; `docs/research/usage.md:215-234,303-308,380-386`; `docs/research/projects-worktrees.md:436-449`.

**Conflict:** A shared blocking pool, a dedicated usage thread, `async-channel`, and std channels are variously specified; zero wakeups conflicts with visible usage countdowns and focused git timers. A 60-second Codex read also contradicts 'passive sources ... don't poll'.

**Proposed canonical resolution:** No application Tokio runtime; use the GUI framework's own executor as required, blocking I/O on bounded workers, and one usage scheduler only if needed. Guarantee no app-owned periodic wakeups when unfocused and idle; explicitly allow coarse, visibility-gated usage and focused-project timers.

### C10: WSL protocol framing, fairness and execution limits

**Sources:** `docs/research/terminal-core.md:362-374`; `docs/research/architecture.md:307-329,717`; `docs/research/agents.md:259-265`; `docs/research/projects-worktrees.md:672-675`.

**Conflict:** Terminal core uses bidirectional `CTRL/DATA/CREDIT`, 1 MiB credit and 1 MiB exec output; architecture assigns distinct directional kinds, no credits and an 8 MiB cap; relay frames are also different.

**Proposed canonical resolution:** Specify one versioned little-endian frame protocol, with bounded frames, per-terminal credit and fair scheduling, plus explicit `ctl.open/request/response/close` and cancellation. Cap exec output at 1 MiB per stream with truncation reported; split git batches when truncated. This avoids unbounded memory and one noisy pane starving others.

### C11: WSL file access, distros and fallback

**Sources:** `docs/research/usage.md:20-24,342-350`; `docs/research/terminal-core.md:451-464,471`; `docs/research/architecture.md:142-148,682-686,701-710`; `docs/research/projects-worktrees.md:301-309,322-329`.

**Conflict:** Usage reads guest files over UNC while core/architecture offer `exec`; fallback ranges from direct `wsl.exe` git to degraded ConPTY or `/tmp`. A stale 'running' observation can race shutdown and accidentally start a distro; guest-home lookup can itself start it.

**Proposed canonical resolution:** Prefer the already-running guest host's bounded file/exec operations; never start a distro for background usage or skill installation. If no host is active, omit data rather than relying on a racy UNC check. For explicit user actions, report host failure and offer a visibly limited `wsl.exe` terminal; do not silently promise full agent control.

### C12: Environment visibility and WSL identity

**Sources:** `docs/research/projects-worktrees.md:301-309,716-722`; `docs/research/terminal-core.md:482-490`; `docs/research/ui-stack.md:300-320`; `docs/research/architecture.md:290-292`.

**Conflict:** All registered distros are shown vs only default and user-added distros; the switcher is hidden with one environment vs always showing `LOCAL`. Names are used as IDs even though a registry GUID can survive rename (`terminal-core.md:139-140`).

**Proposed canonical resolution:** Show all registered user distros as environment tabs, exclude `docker-desktop*`, hide the group if there is only one environment, and never boot at discovery. Persist stable distro identity where available, keeping `wsl:<current-name>` as the user-facing selector and updating on rename.

### C13: Path conversion correctness

**Sources:** `docs/research/terminal-core.md:376-387`; `docs/research/architecture.md:330-331`; `docs/research/projects-worktrees.md:333-337,582-588`.

**Conflict:** Core says all drive/automount conversions are string-only and `wslpath` never needed; architecture/projects use `wslpath` for ambiguous mappings and cross-environment duplicate detection.

**Proposed canonical resolution:** Convert only known WSL UNC forms structurally; ask the active guest's `wslpath` when translating other paths or proving identity. Never guess arbitrary mount mappings, never run Windows git on WSL filesystem paths, and avoid guest startup merely to display saved metadata.

### C14: libghostty, Zig, bindings and ConPTY

**Sources:** `docs/research/terminal-core.md:11-15,154-170,183-191`; `docs/research/architecture.md:19-21,443-460`; `docs/research/agents.md:99-101,420`.

**Conflict/gap:** There is broad agreement on libghostty-vt 1.1.0, but Zig is `0.17.x` versus `0.17.0`; ConPTY is a specific proposed `1.25.261109001` versus 're-check newest', and inbox fallback silently loses the status feature. Prebuilt Windows GNU import-library compatibility and actual ABI remain integration risks, not proven by the plans.

**Proposed canonical resolution:** Pin libghostty-vt 1.1.0 and Zig 0.17.0 together; Linux builds a baseline static library and Windows MSVC links the verified official DLL/import library, with committed bindings. Pin and hash one tested redistributable ConPTY pair; use inbox only with an explicit degraded-status indication. Verify artifact/toolchain claims against https://lib.ghostty.org/vt/installing.html and the actual release packages before implementation.

### C15: Windows build workflow and CI

**Sources:** `docs/research/architecture.md:169-174,462-466,715-715`; `docs/research/ui-stack.md:19-20,420-426,471-472`.

**Conflict:** Architecture treats `cargo xwin build` from WSL as the primary runnable Windows path; UI says GPUI's host-gated shaders make release cross-builds unsuitable and debug output nonportable. CI proposes `windows-2022` versus `windows-latest`.

**Proposed canonical resolution:** Native Windows MSVC + SDK/`fxc.exe` is the authoritative build and release path; use xwin only for checks unless an M0 spike proves the exact pinned GPUI build works. Pin one Windows CI image with the required SDK and use WSLg for Linux UI development.

### C16: UI framework, fonts and performance gate

**Sources:** `docs/research/ui-stack.md:11-16,145-160,222-241`; `docs/research/architecture.md:228-231,629-638`; `docs/research/usage.md:376-386`.

**Conflict/gap:** GPUI is recommended conditionally on an M0 gate, but architecture budgets assume a toolkit and refer to a patched Nerd Font, while usage asks for JetBrains Mono NF in chrome. RSS targets differ: 60 MB for one terminal versus under 150 MB for four, neither established by a comparable measurement.

**Proposed canonical resolution:** Spike exact-pinned official GPUI first; fall back only if measured requirements fail. Bundle Geist for chrome, JetBrains Mono regular/italic and Symbols Nerd Font Mono fallback, no duplicated patched fonts. Define comparable per-platform one- and four-terminal budgets after measurement; retain 300 ms first-frame and no app-owned unfocused idle timers as targets, not claims.

### C17: Layout, prompts and settings surfaces

**Sources:** `docs/research/ui-stack.md:18-19,298-351`; `docs/research/projects-worktrees.md:571-592`; `docs/research/usage.md:25-27,376-386,444-452`; `docs/research/agents.md:388-395`.

**Conflict:** UI puts usage in the top bar, agents at right, terminals in the left list, and has no menus/settings UI; projects draws terminal tabs, nested terminals, left agents and context menus; usage asks for sidebar footer and settings dialogs.

**Proposed canonical resolution:** One top row contains environment/project tabs and compact usage; left sidebar lists worktrees then selected worktree terminals; center is one terminal; optional right panel lists agents. Use the existing command palette for typed prompts, approval and opt-in disclosures, with config-file settings; no context menus, terminal tab strip, splits or persistent bottom bar in v1.

### C18: Status lifecycle, OSC 133 and source precedence

**Sources:** `docs/research/agents.md:11-13,148-174,342,397-408`; `docs/research/terminal-core.md:404-413`; `docs/research/projects-worktrees.md:436-449`.

**Conflict:** Agents' summary says all records clear on exit but its detailed rule retains `done`/`error`; it describes OSC 7501-only v1 yet includes `agent report` in the v1 command table. Projects uses OSC 133 for git refresh, which is not the same as using it to clear agent state.

**Proposed canonical resolution:** OSC 7501 is the only v1 status source, with no installed status hooks or `agent report` v1 command; keep `done`/`error` on exit until acknowledged, clear other states. OSC 133 may trigger git refresh but must never override status; unknown/unsupported harnesses display no inferred status.

### C19: Claude quota statusline versus agent launch

**Sources:** `docs/research/agents.md:11-14,184-200,228-244`; `docs/research/usage.md:129-130,250-260,418,433-435,463-465`; https://code.claude.com/docs/en/statusline ; https://code.claude.com/docs/en/cli-reference .

**Conflict:** OSC-only agent launching omits the `--settings` injection required for the proposed passive Claude quota; 'no hooks' is compatible with a launch-only statusline, but this changes Claude's one statusline slot and may overwrite the user's own.

**Proposed canonical resolution:** Keep status detection OSC-only, separately inject a quota reporter via launch-scoped `--settings` only when enabled and safe. Preserve an existing statusline by a verified faithful chain; if that cannot be guaranteed, do not replace it and show Claude quota as unavailable. Never edit user settings or infer quota.

### C20: Codex quota events and account attribution

**Sources:** `docs/research/usage.md:11-16,132-135,303-315,418`; `docs/research/agents.md:11-14,397-408,425-427`.

**Conflict:** Usage requests hook `transcript_path` and `AgentTurnEnded` although agents explicitly installs no hooks and supplies no transcript path; newest-rollout fallback can associate the wrong session/account.

**Proposed canonical resolution:** Derive turn-end notifications from OSC 7501 transitions and use a bounded, best-effort rollout tail with no hook dependency. Only attribute a reading when its account/environment is unambiguous; otherwise hide it rather than show another account's quota.

### C21: Resume policy and session identity

**Sources:** `docs/research/projects-worktrees.md:19-20,501-515,716-721`; `docs/research/terminal-core.md:23-27,482-485`; `docs/research/agents.md:14,184-200,228-234,442-447`.

**Conflict:** Project restore auto-resumes agents on activation; agent design restores stopped tabs with Resume. Projects asks hooks for session capture although agents generates IDs without hooks; Codex `resume --last` can select an unrelated session.

**Proposed canonical resolution:** Restore layout lazily without starting WSL; agent tabs are stopped with explicit Resume/Shell actions. Generate supported harness IDs at launch; preserve exact Codex IDs only when reliably known, and clearly label `resume --last` ambiguity rather than claim deterministic resume. No automatic prompts or rerunning arbitrary commands.

### C22: CLI verbs, flags, selectors and focus

**Sources:** `docs/research/projects-worktrees.md:594-607`; `docs/research/agents.md:316-345,375-381,442-446`; `docs/research/ui-stack.md:356-380`.

**Conflict:** Worktree creation takes `--name` versus positional branch, removal treats running terminals differently, project add supports folders in only one spec, and `--no-focus` contradicts recommended no-focus default. Worktree `current`/`prune` and usage commands are absent in the other command list.

**Proposed canonical resolution:** One `zk <noun> <verb>` spec: `worktree create --name NAME` with optional `--branch`, `--agent`, `--prompt`, and `--focus`; also expose `current` and `prune`. CLI-created terminals/agents never steal focus without `--focus`; UI actions focus. Support folder projects; reject removal of main/locked/caller worktree and dirty trees without force, but close other terminals cleanly before removal.

### C23: CLI response schema, errors and IDs

**Sources:** `docs/research/projects-worktrees.md:594-595,609-660`; `docs/research/agents.md:271-310,316-345`; `docs/research/architecture.md:356-361`.

**Conflict:** Worktree result is either an object or a creation envelope; project fields are ID versus name, IDs are `p3`/`w7`/`t12` versus `p_…`/`w_…`/`t_…`; errors use `kind` or `code` and incompatible granularities/exit codes. Projects delegates `--json` while agents emits JSON always.

**Proposed canonical resolution:** Versioned JSON-lines RPC with `{ok,result}` or `{ok:false,error:{code,message,details?,hint?}}`; always JSON for CLI commands except help/skill. Use opaque `p_`, `w_`, `t_` IDs consistently, IDs for references, and the richer project worktree/create/remove objects. Publish stable granular codes and exits 0 success, 1 command error, 2 usage, 3 transport failure.

### C24: Usage CLI and reporter schema

**Sources:** `docs/research/usage.md:250-260,418,463-477`; `docs/research/agents.md:271-282,316-345,424-427`.

**Conflict:** Agents explicitly says usage commands are not v1, while usage requires `zk usage-report claude`, `zk usage --json`, `zk usage refresh` and a request shape that omits the standard `v/args/caller` envelope.

**Proposed canonical resolution:** In M4 add `zk usage` and `zk usage refresh`, plus internal `zk usage-report claude`; all socket requests use the same versioned envelope and `args`. Reporter is internal to the launcher, does not expose credentials, and fails without interrupting Claude.

### C25: State files, override semantics and recovery

**Sources:** `docs/research/projects-worktrees.md:18,517-531`; `docs/research/architecture.md:18,376-392`; `docs/research/usage.md:211-214,462`.

**Conflict:** `workspace.json`/`ZOOKEEPR_HOME` puts both files in one directory, versus `state.json`/`ZK_HOME` with config/state/cache/run subdirectories; usage introduces a separate `usage.json`. Recovery is `.bad` quarantine or `.bak` restoration.

**Proposed canonical resolution:** Use `ZK_HOME` with `config/`, `state/`, `cache/`, `run/`; otherwise XDG config/state on Linux and APPDATA/LOCALAPPDATA on Windows. Store user configuration in `config.toml`, app workspace/UI state in `state.json`, and non-secret quota snapshots in `state/usage.json`. Debounce writes, write temp+sync+replace, retain one backup and quarantine corrupt files before recovery; never overwrite unparseable state.

### C26: Usage network security, provider coverage and TLS

**Sources:** `docs/research/usage.md:11-20,127-152,283-300,323-338,418-435`; `docs/research/architecture.md:345-347,682-685,769`; https://code.claude.com/docs/en/legal-and-compliance .

**Conflict:** Usage recommends `ureq` rustls/aws-lc; architecture specifies ring; both call polling optional, but the product explicitly disallows remoting and Anthropic credential use may be restricted. `gh --hostname <host>` also conflicts with a claim that credential destinations are all hard-coded.

**Proposed canonical resolution:** No remote-control or remote execution; usage is a read-only optional outbound exception, with all network polling off by default and separate explicit per-provider disclosure. Prefer passive data; if polling is authorized, pin approved destinations, disable redirects, never refresh/persist tokens, and use one blocking HTTP implementation with a single tested TLS provider; do not claim a provider's terms permit credential access without review.

### C27: Usage persistence, freshness, and display behavior

**Sources:** `docs/research/usage.md:19-27,211-214,237-245,376-386`; `docs/research/ui-stack.md:310-320,404-410`.

**Conflict:** Missing/error values are both hidden and supposed to have hover details; snapshots persist for up to 24 h but a provider's fallback cache is allowed seven days. The report assumes a same-window percentage is always monotonic across all providers, without evidence.

**Proposed canonical resolution:** Show last valid snapshot dimmed with age/source and an accessible error detail while valid, otherwise hide the provider; 24 h is the UI freshness ceiling, not the cache-file acceptance rule. Apply same-window monotonic merge only where the provider's semantics support it; do not suppress legitimate quota corrections.

### C28: Skill installation, WSL startup, settings, and PATH

**Sources:** `docs/research/agents.md:18,359-395,442-445`; `docs/research/projects-worktrees.md:305-309`; `docs/research/architecture.md:525-536,729-733`; `docs/research/ui-stack.md:346-354`.

**Conflict:** First-run/update skill installation into every enabled distro can boot WSL, contradicting lazy startup; its Settings toggle conflicts with file-only settings, and globally installing `zk` collides with existing tools.

**Proposed canonical resolution:** Install marker-managed skills only on explicit opt-in or first active use of that environment; never touch projects or wake a distro in the background. Control via config and palette actions, respect user-edited unmarked files, and leave global PATH unchanged by default.

### C29: Prompt delivery, timeouts, and synchronous results

**Sources:** `docs/research/agents.md:111-115,228-232,259-267,338-339,462-465`; `docs/research/projects-worktrees.md:599-607`.

**Conflict:** Spawn success is defined as process started, but `prompt_sent` can require waiting 30 seconds for an OSC report; `--wait-setup` can exceed generic CLI timeouts, and >24 KiB fallback is not part of the launch table.

**Proposed canonical resolution:** Spawn returns immediately with explicit prompt delivery state (`pending`, `argv`, `paste`, or failure); asynchronous state transitions are observable via status/wait. Never paste until a verified ready signal, never silently send to a trust dialog; expose explicit longer timeouts for setup/create and report failures.

### C30: Input queue overflow and terminal correctness

**Sources:** `docs/research/terminal-core.md:296-311,367-374`; `docs/research/architecture.md:335-344`.

**Conflict/gap:** Terminal core says to drop writes beyond a 16 MiB queue, potentially losing pasted code, commands, or protocol replies; architecture requires responsive nonblocking UI but specifies no overflow semantics.

**Proposed canonical resolution:** Bound queues and apply backpressure; reject oversized user/API writes with an explicit error and preserve ordering, reserving capacity for terminal protocol replies. Never silently drop accepted input or output.

### C31: Milestones and prerequisites

**Sources:** `docs/research/terminal-core.md:495-529`; `docs/research/architecture.md:744-769`; `docs/research/agents.md:450-470`; `docs/research/projects-worktrees.md:725-738`; `docs/research/ui-stack.md:491-518`; `docs/research/usage.md:456-477`.

**Conflict:** WSL host is M1 in terminal core but M2 in architecture; its socket relay is M1 in agents but M3 in terminal/architecture. Persistence is M0 vs M1; project `EnvExec` is M1 vs M2; quota reporter is M3 while its service is M4. A usable Windows+WSL terminal cannot wait for an M2 foundation.

**Proposed canonical resolution:** **M0** exact framework/toolchain gate, workspace, config/state and protocol skeleton. **M1** native terminals plus WSL discovery, deployment, host/exec, CLI relay and status plumbing end to end. **M2** projects/worktrees and their UI/CLI. **M3** four harness launch/resume, skill and status UX. **M4** all quota sources/reporter/usage UI and opt-in network. **M5** packaging, hardening and measured optimization; no earlier milestone depends on later implementation.

### C32: Unnecessary scope and safety defaults

**Sources:** `docs/research/projects-worktrees.md:376-433,456-500`; `docs/research/agents.md:316-345,397-408`; `docs/research/ui-stack.md:204-211,346-354`; `docs/research/architecture.md:130-141,719-720`.

**Conflict/gap:** Extra hook installers, force-branch deletion, arbitrary shell setup/teardown, polling, automatic global writes, and potential future daemon increase scope or risk against minimal/terminal-only/no-remoting goals. Some are presented as essential despite being optional.

**Proposed canonical resolution:** Preserve terminal-only operation, no chat/ACP, no remote access and no persistent daemon. Require approval for repo commands, keep branches by default and never add force deletion in v1; defer optional hook installers, rich notifications, splits, links/search and network polling until core needs justify them.

## Canonical glossary

| Concept | Canonical name/value |
|---|---|
| GUI binaries | `zookeepr` / `zookeepr.exe` |
| CLI / WSL host binary | `zk` / `zk.exe`; static Linux `linux/zk` in Windows zip |
| WSL host mode | `zk host --stdio`; one child per active distro, no daemon |
| WSL deployment | `~/.cache/zookeepr/<version>/zk`; `~/.cache/zookeepr/bin/zk` symlink |
| Environment IDs | `native`, `wsl:<distro>`; platform is a separate kind |
| Terminal variables | `ZK_TERMINAL_ID`, `ZK_ENV`, `ZK_SOCKET`, `ZK_CLI`, `ZK_BIN_DIR` |
| Control transport | local JSON-lines socket, versioned envelope; guest relay over bounded stdio frames |
| Native endpoint | Linux `$XDG_RUNTIME_DIR/zookeepr/zk.sock`; Windows `%LOCALAPPDATA%\zookeepr\zk.sock`; secure per-user fallback |
| Guest endpoint | instance-specific socket under guest runtime dir, passed as `ZK_SOCKET` |
| Instance override | `ZK_HOME/{config,state,cache,run}` |
| Configuration / state | `config.toml`; `state.json`; non-secret `usage.json` in state dir |
| Workspace crates | `ghostty-vt-sys`, `zk-term`, `zk-core`, `zk-cli`, `zk-app` |
| Emulator / build | libghostty-vt 1.1.0, Zig 0.17.0, Linux static / Windows DLL |
| Windows PTY | pinned bundled ConPTY pair; full-path load, flagged degraded inbox fallback |
| Status | OSC 7501; OSC 133 only for shell/git events |
| Resume | explicit Resume, never automatic process restart |
| Display | GPUI conditional on M0 gate; OLED black; one terminal, project tabs, worktree sidebar, optional agents panel, compact top usage |
| Fonts | Geist UI; JetBrains Mono + italic; Symbols Nerd Font Mono fallback |
| Usage | passive first; network opt-in, no token refresh; no remote app control |
| Milestones | M0 foundation/gate; M1 terminal + WSL + relay; M2 projects; M3 agents; M4 usage; M5 release/polish |

## Consolidated open questions for the user

Defaults below resolve duplicate questions across the six docs; they are recommendations, not assumptions of approval.

1. **Should live terminals survive app exit?** No; restore layout and offer explicit agent Resume. (`docs/research/terminal-core.md:482-485`; `docs/research/architecture.md:725-728`; `docs/research/agents.md:442-447`; `docs/research/projects-worktrees.md:716-721`.)
2. **Which Windows shell, WSL environments, and shell integration?** Prefer pwsh then Windows PowerShell; show all registered user distros except Docker entries without booting them; inject shell integration with per-env opt-out. (`docs/research/terminal-core.md:482-490`; `docs/research/projects-worktrees.md:716-722`.)
3. **Terminal defaults?** 10,000 lines / 8 MiB scrollback, honest `TERM_PROGRAM=zookeepr`, blink and ligatures off. (`docs/research/terminal-core.md:482-490`; `docs/research/ui-stack.md:479-487`.)
4. **Layout and font?** No splits; one environment/project titlebar row, collapsible right agent panel, custom Windows titlebar and native Linux decorations where available; Geist + JetBrains Mono with bundled Symbols fallback; blue done glyph. (`docs/research/ui-stack.md:479-487`; `docs/research/usage.md:446-452`.)
5. **Worktree defaults?** Central `~/zookeepr/worktrees/<repo>/<name>` per environment, no branch prefix, keep branches, allow plain-folder projects, do not read `orca.yaml`. (`docs/research/projects-worktrees.md:713-723`.)
6. **Skill and focus policy?** Managed skill installation opt-in or on first active use, never wake WSL; no focus stealing from agent CLI unless `--focus`; do not pre-trust worktrees; enable Codex `--no-daemon` only if supported. (`docs/research/agents.md:442-448`; `docs/research/projects-worktrees.md:305-309`.)
7. **Claude quota integration?** Enable launch-only statusline injection only when it safely preserves any existing statusline; otherwise show no value. No permanent settings edit. (`docs/research/usage.md:433-435,446-448`; https://code.claude.com/docs/en/statusline.)
8. **Quota polling and Copilot?** Ship passive Copilot cache support; leave all unofficial network polling off unless separately opted in and disclosed; use an honest user agent. (`docs/research/usage.md:446-452`; https://code.claude.com/docs/en/legal-and-compliance.)
9. **CLI name and global install?** Use `zk` inside managed terminals; global PATH registration is opt-in because it may collide. (`docs/research/architecture.md:719-733`.)
10. **License, targets and distribution?** Apache-2.0; Windows 10 22H2/11 x64 + WSL2 and Linux x86_64 glibc ≥2.35; unsigned Windows portable zip and Linux tarball, ARM and installers later. (`docs/research/architecture.md:725-739`.)
11. **Windows development toolchain?** Use native Windows MSVC/SDK for runnable builds, with xwin as an optional check if SDK license/download is acceptable. (`docs/research/ui-stack.md:420-426`; `docs/research/architecture.md:737-739`.)
