> Non-authoritative research. Superseded by docs/DECISIONS.md wherever they conflict.

# Review: goals, scope & consistency (gpt-6.3-astra)

> Review of DECISIONS/PLAN/ROADMAP, 2026-12-13. Resolutions were folded into DECISIONS.md; PLAN/ROADMAP were updated afterwards.

## Verdict

The product direction covers the requested features well, but **the plan is not executable as written**. The principal blockers are first-run WSL deployment, headless persistence, and inconsistent CLI/daemon contracts. The roadmap also underestimates the work substantially and uses conflicting release gates.

## Findings

### F1 [blocker] Fix fresh-distro deployment before testing WSL persistence

**Where:** `docs/PLAN.md:217–220`; `docs/ROADMAP.md:109, 381`.

The deployment script creates the versioned directory but not `~/.local/share/zookeepr/bin`. On a fresh distro, `ln -sfn` fails because its destination directory does not exist. With `set -e`, deployment fails after the executable has already been installed. The next launch sees the executable and skips deployment, leaving the symlink permanently missing.

**Fix:** In PLAN step 2, replace `mkdir -p "$d"` with `mkdir -p "$d" "$HOME/.local/share/zookeepr/bin"`. Make symlink creation an idempotent reconciliation step even when the binary exists. Require M0.S5 and M1.W2 to start with a completely absent zookeepr data directory and verify both paths, including recovery from interrupted deployment.

### F2 [blocker] Give CLI-started WSL daemons a real keepalive

**Where:** `docs/PLAN.md:220–223`; `docs/ROADMAP.md:204, 218, 221`.

The app is the only specified process that starts the detached keepalive. The plan explicitly asserts that a headless CLI caller keeps the distro alive. But `zookeepr agent spawn` returns as soon as the agent starts; the caller can then close its shell and the last Windows-side WSL client can disappear. This fails the promised headless persistent-agent workflow.

**Evidence:** D7 (`docs/DECISIONS.md:22`) requires a keepalive for each WSL daemon. `docs/research/core-daemon.md:26` explains the idle shutdown, and `_refs/herdr-app/src/wsl.rs:357–402` implements a Windows-side keeper rather than relying on a Linux daemon.

**Fix:** Replace PLAN line 223 with an explicit headless launch contract: “A WSL daemon started without the app must acquire an independent Windows-side keeper before reporting durable terminal creation; if interop cannot establish it, report degraded persistence.” Add an M0.S5 gate: launch from a standalone WSL shell without the GUI, close **every** WSL window, wait past the distro idle threshold, and verify the same PTY and process are still present.

### F3 [blocker] Use a Windows-safe key for environment snapshots

**Where:** `docs/DECISIONS.md:22, 24, 107`; `docs/PLAN.md:100, 882, 989–992`; `docs/ROADMAP.md:164, 221`.

Environment IDs are literally `wsl:Ubuntu`, but cache filenames are `envs/<env-id>.json`. A colon is reserved in Windows filenames and can invoke NTFS alternate-stream syntax. The cache underpinning stopped-distro display and reboot-resume cannot be stored as an ordinary file under the specified name.

**Evidence:** [Microsoft Windows filename rules](https://learn.microsoft.com/en-us/windows/win32/fileio/naming-a-file#naming-conventions).

**Fix:** Amend D9/D52 and their consumers to distinguish logical IDs from storage keys: “`envs/native.json` and `envs/wsl-<registration-guid>.json`; the file contains the logical environment ID and last-known name.” Keep display/CLI IDs unchanged. Test separate distros, rename, unregister/re-register and cache discovery on Windows.

### F4 [blocker] Persist pending setup and agent requests across idle exit

**Where:** `docs/PLAN.md:202–205, 339, 569–584, 624–625, 743, 965–977`; `docs/ROADMAP.md:178, 220`.

A headless `worktree create --agent …` awaiting setup approval can leave zero live terminals and zero clients. The daemon then exits after 60 seconds. Neither the workspace schema nor the approval method specifies how the requested setup, prompt, harness, target, or continuation survives. The approval method takes only project and hash; multiple pending worktrees can share both.

**Evidence:** D44 (`docs/DECISIONS.md:89`) requires nonblocking creation and **both** setup and agent to start after later approval. D10 mandates the idle exit.

**Fix:** Add a durable `PendingSetup` record keyed by worktree/request ID, with approved command hash, launch intent and explicit states `needs_approval`, `setup_running`, `setup_failed`, `agent_pending`, `completed`. Define approval and cancellation against that record, distinguish shared hash approval from individual execution, and specify crash behavior that never silently re-runs setup. Add an M3 exit test covering two pending worktrees, GUI closed, daemon idle exit, relaunch and approval. Return `needs_approval` for both requested operations and support `--skip-setup`.

### F5 [major] Add the missing focus, settings and visibility protocol paths

**Where:** `docs/PLAN.md:281–289, 328–362, 483, 640–652, 730`; `docs/ROADMAP.md:90, 136, 234–236`.

The request/event tables do not route second-instance activation or CLI `--focus` requests to the running GUI. A terminal `upsert` has no focus intent, and `FOCUS` is the opposite direction: app→daemon terminal focus reporting. There is also no general app focus/selected-project subscription for stopping Git refresh or satisfying `status`’s promised focused terminal. `core.settings` omits `[worktrees]` and `[agents]` settings that affect daemon behavior.

**Evidence:** D9 and D44 require all these cross-process behaviors; the app owns selection while the daemon handles creation.

**Fix:** Add `app.activate` request/event via the native core, an explicit `focus_requested {env, project?, worktree?, terminal?}` event after successful CLI creation, and `app.view {visible, focused, selected_project?, visible_terminal?}` scoped to the app connection and cleared on disconnect. Include worktree and agent settings in `core.settings`. Specify no focus change for ordinary upserts, and no deferred surprise focus when the app is closed. Assign these paths to M1.D9/U21 and M2/M3 CLI tasks.

### F6 [major] Resolve the CLI contract before implementing callers

**Where:** `docs/PLAN.md:324–350, 730–767`; `docs/ROADMAP.md:139, 181, 189, 234–236, 262, 282, 424`.

The roadmap directs implementation to obsolete research instead of the current command table. `docs/research/projects-worktrees.md:599–606` still specifies `zk`, cross-environment `--env`, `--wait-setup`, `--force-branch` and other dropped options. Other conflicts include `terminal.spawn` vs `terminal.new`, `usage.get` vs `usage.show`, `agent wait … change` vs `done|any`, and no-daemon `core status` exit 3 vs `{running:false}`. `agent resume` is explicitly dropped despite amended D44.

**Fix:** Make PLAN's command and protocol tables the canonical implementation contract; remove references to research as specifications in M2.C1 and M1.U19. Add the amended verbs and define their wire mappings (`agent resume <id>` → `terminal.resume`; `agent resume --all` → `core.resume_all`; `core restart` → controlled restart). Choose one no-daemon result, preferably successful `{running:false}` for status, and specify identical wait conditions and result shapes everywhere. Limit UNC/environment routing to GUI project selection; CLI mutation remains environment-local.

### F7 [major] Prevent CLI timeouts while valid daemon operations are still running

**Where:** `docs/PLAN.md:595–611, 629–634, 730, 824, 839`; `docs/ROADMAP.md:180, 268, 282`.

The default CLI timeout is ten seconds, with exceptions only for creation and `agent wait`. Worktree removal can involve a 30-second dirty check, 60-second teardown, ten-second terminal shutdown and a 600-second Git operation. A Codex usage refresh can require 30 seconds to initialize app-server and another ten seconds for RPC. The CLI will report transport failure while the daemon may still complete a destructive operation, encouraging unsafe retries.

**Fix:** Add explicit per-method deadlines to PLAN: removal must cover its full bounded execution, usage refresh must cover the selected provider chain, and long operations should return a request ID with an observable final result if the client disconnects. Test a slow teardown and slow Codex initialization without sleeping in unit tests.

### F8 [major] Do not treat every early resumed-agent exit as a crash

**Where:** `docs/PLAN.md:244–265, 712`; `docs/ROADMAP.md:216, 229`.

The plan says any resumed agent exiting within ten seconds enters backoff and eventually stops as failed. That includes users intentionally quitting a successfully resumed agent five seconds after it launches. It also contradicts the diagram’s `Running → Exited` transition and D41’s rule that normally exited commands never auto-resume.

**Fix:** Replace the time-only rule with: “Retry launch failures and unsuccessful exits during resume initialization. Successful exits and user-requested closes transition to `Exited`/removed without retry, irrespective of elapsed time.” Add tests for immediate clean exit, explicit tab close, failed resume and genuine crash-loop suppression.

### F9 [major] Separate completion, interruption and permission waits

**Where:** `docs/PLAN.md:689–691, 755, 778–783`; `docs/ROADMAP.md:200–203, 209–210, 236`.

The `turn` counter increments on **any** departure from working. The display maps unseen `idle` to done, so an interrupted run can appear successfully completed. Using that same counter for `agent wait --until turn-end` can also wake a supervising agent on a permission request rather than completion.

**Evidence:** `_refs/herdr-core/crates/herdr-core/src/status.rs:176–190` explicitly counts blocked, interrupted, cleared and exited transitions as turn ends. [OhMyPi’s upstream status implementation](https://github.com/can1357/oh-my-pi/blob/main/packages/coding-agent/src/utils/run-status.ts) distinguishes interrupted `idle` from completed `done`.

**Fix:** Define a separate change sequence and completion state in PLAN. Display `idle` as idle; only actual unseen `done` is successful completion. Specify `wait --until turn-end` behavior for blocked, error, cleared, interrupted and exited, including a reason in the response. Add real recorded transitions for all four harnesses to M3.X1, including `working → blocked → working → done`.

### F10 [major] Enforce disclosure before every automatic usage fetch

**Where:** `docs/PLAN.md:331, 349, 833–841, 980–993`; `docs/ROADMAP.md:255–257, 263–265, 279`.

The scheduler fetches one second after watch and forces a fetch on credential changes. The disclosure flag exists only in `ui.json`; no daemon-side acknowledgement or gate appears in the protocol, scheduler or persisted settings. An implementation following these tables can poll before disclosure, or while unwatched on a credential change.

**Evidence:** Amended D50 (`docs/DECISIONS.md:100`) makes disclosure a prerequisite for automatic polling.

**Fix:** Add `usage.notice_shown` to pushed settings, default false. Spell out the automatic predicate: enabled, network enabled, provider enabled, disclosure shown, selected, focused, visible, and not rate-limited. Credential changes should invalidate cached state without bypassing that predicate. Explicit manual refresh bypasses disclosure/watch, but not network/provider disablement or `Retry-After`. Add a timeline test for a new installation, first notice, focus changes, credential changes and headless manual refresh.

### F11 [major] Make the Fedora-to-MSVC bootstrap actually runnable

**Where:** `docs/PLAN.md:1020–1024, 1041–1071`; `docs/ROADMAP.md:29–34, 370–383`.

The machine is indeed Fedora Linux 45 WSL (`/etc/os-release`) on a WSL2 kernel (`/proc/version`). However, installing rustup with `--default-toolchain none` does not provide a usable project toolchain before M0.B3 creates `rust-toolchain.toml`. M0.B1 nevertheless requires Cargo commands first. The Windows clone is made before the skeleton commit; `just win` then invokes an unspecified `build-win` recipe, and the instructions never define how the WSL-produced musl artifact reaches the Windows checkout. S2 tries Zig on Windows while PLAN says install it only *after* deciding on static linking.

**Fix:** Split bootstrap from normal clone setup. First create the toolchain file or explicitly install 1.100.1, then source Cargo’s env and install tools. Create/commit the skeleton and recipes before cloning or synchronizing Windows. Add `build-win` to B4, explicitly synchronize the current WSL revision, build and stage `linux/zookeepr` from WSL, fetch Windows dependencies on the Windows side and install Zig temporarily for S2 if testing static linking. Add a preflight for the Windows SDK, `fxc.exe`, PowerShell 7 when required, and Windows-side tool resolution.

### F12 [major] Make M0 an actual go/no-go milestone

**Where:** `docs/ROADMAP.md:19–26, 39–61, 366–383`; `docs/PLAN.md:1093–1108, 1118–1123`.

The six spikes produce five reports, which is fine if explicitly grouped, but several have no meaningful failure path. S2 defaults to DLL if static linking fails without requiring the DLL to pass runtime tests. S3 records RSS and redraw FPS without pass thresholds. S4 does not say what happens if every bundled ConPTY fails. S5 records throughput, latency, detach and repaint results without acceptance thresholds; it also requests app mirror measurements before the mirror implementation exists in M1.

**Fix:** Add a pass/fail/fallback table for S1–S6. Require the selected Windows link mode to run the parse/status probe, S4 to pass its protocol round trip or block Windows status implementation, S3 to meet published RSS/redraw gates, and S5 to pass fresh install, headless retention, idle shutdown and realistic attach budgets. Move production-mirror measurements to M1.X2 or explicitly budget a disposable M0 mirror prototype. Rerun the same gate on any fallback rather than assuming it solves the failure.

### F13 [major] Replace obsolete release budgets with one reproducible matrix

**Where:** `docs/ROADMAP.md:78, 297, 327`; `docs/PLAN.md:1093–1108`.

M5 requires two superseded research budgets. `docs/research/architecture.md:635–640` specifies 60 MB GUI RSS, a removed `zk guest`, and a 10 ms WSL CLI target. `docs/research/ui-stack.md:406–414` specifies a 20 MB release binary and a different throughput workload. PLAN instead sets 120 MB GUI RSS, 25 MB app size, and 5 ms Linux/WSL. These are different pass/fail outcomes for the same build.

The idle and responsiveness benchmarks are also underspecified: process context switches are not equivalent to app-owned timers, one-frame input latency is not defined statistically, and per-process RSS omits bridge/keeper costs from the product total.

**Fix:** Replace M5’s research references with one named PLAN table. Specify CPU/RAM/GPU or VM profiles, GPU backend confirmation, release build, fixed terminal dimensions/content, actual retained scrollback, warm/cold runs, percentile and sample counts. Measure app, daemon, `core connect` and keeper separately and together. Separate “no application polling timers” from observed idle CPU/wakeups. Include unfocused windows showing usage countdowns, and explicitly pause countdown ticks when unfocused.

### F14 [major] Rebaseline the first week and critical path

**Where:** `docs/ROADMAP.md:8–10, 29–61, 336–383`.

The first week claims all M0 work through CI and signed-off spikes. M0 alone contains six M-sized tasks, or **12–24 engineer-days** by its own sizing, before eight S-sized tasks. Even the diagram’s sequential B4 → S1 → B5 → B6 chain takes at least eight days. The first-week checklist also omits B5’s actual binding/build integration. The critical-path prose claims T9 → U10 and A8 → Q11 dependencies not present in the task list or diagram.

**Fix:** Rename this section “M0 execution order,” explicitly target the first week at bootstrap plus S1/S2 readiness and initial GPUI measurements, add B5 and its prerequisites, and separate parallelizable implementation from serial hardware testing and integration. Reconcile diagram and task dependencies. Re-estimate M1 after M0 rather than treating agent parallelism as eliminating engineering, integration and manual-test time.

### F15 [major] Remove circular milestone assumptions and invalid exit tests

**Where:** `docs/ROADMAP.md:72–79, 127–139, 163–164, 185, 204, 249, 282, 298`; `docs/PLAN.md:536–538, 1033, 1084`.

Several gates need capabilities not yet scheduled:

- M1 must open a new tab in an empty installation, but PLAN requires a project and M2 introduces project creation.
- M1 `U14` needs palette actions from `U19`; `U17` needs an environment chooser scheduled in M2; attach manager `U12` omits the actual `core connect` child dependency.
- M4’s “everything except Q10/Q11 can start after M1” includes C1 editing the M3 skill guide.
- First release `v0.1.0` must run compatibility CI against a previous release that does not exist.
- M1’s `printf '\e[c'; read -t 2 r` waits for a newline that a DA reply does not contain. [XTerm DA syntax](https://invisible-island.net/xterm/ctlseqs/ctlseqs.html) ends in `c`; [Bash `read`](https://www.gnu.org/software/bash/manual/html_node/Bash-Builtins.html) defaults to newline.

**Fix:** Introduce a minimal plain-folder project/terminal fixture in M1, or move basic project add and its model into M1. Add the missing edges, make C1 depend on M3.C4, and use a pinned earlier protocol fixture until a previous release exists. Replace the DA check with a raw-mode PTY helper that validates the exact reply bytes before timeout.

### F16 [major] Avoid a CI runner retirement during v1 development

**Where:** `docs/DECISIONS.md:38`; `docs/PLAN.md:1020, 1028–1033`; `docs/ROADMAP.md:24, 34, 318`.

Ubuntu 22.04 is both the compatibility baseline and the chosen GitHub-hosted runner. GitHub has already announced brownouts starting March 2027 and retirement on **17 April 2027**. The roadmap’s own sizes make this a relevant v1 release risk.

**Evidence:** [GitHub runner-images announcement #14254](https://github.com/actions/runner-images/issues/14254).

**Fix:** Specify a supported `ubuntu-24.04` hosted runner with a pinned Ubuntu 22.04 build container/sysroot for the glibc 2.35 artifact. Run a clean Ubuntu 22.04 compatibility smoke test independently. Do not silently raise the runtime glibc baseline when changing runner labels.

### F17 [major] Protect real user homes during dev and isolated tests

**Where:** `docs/DECISIONS.md:107`; `docs/PLAN.md:217–221, 716, 823, 879–885, 1087`; `docs/ROADMAP.md:13, 222`.

`ZOOKEEPR_HOME` is supposed to isolate everything, but skill installation writes into real `~/.claude` and `~/.agents`, the reporter uses a shared temporary location, and the WSL deployment path is established before applying the dev-home override. The Windows-to-WSL mapping uses only the basename, so two projects each using `.dev-home` share the same WSL dev daemon/state.

**Fix:** Add an explicit isolation rule: “With `ZOOKEEPR_HOME` set, resolve deployment, skills, runtime, logs, statusline stamps and provider fixtures beneath that root. Never read or mutate real harness homes or credentials in automated tests.” Derive the mapped WSL root from a collision-resistant hash of the full Windows dev-home path, and pass it to deploy, connect, keepalive and daemon startup alike. Add a sentinel-home isolation test.

### F18 [major] Keep sensitive scrollback out of release storage

**Where:** `docs/PLAN.md:269, 882–885`; `docs/ROADMAP.md:303, 332`.

PLAN guarantees scrollback stays in memory. M5.D2 introduces persisted screen snapshots and M5.O3 says state files hold terminal output. This adds sensitive command output, source code and possibly credentials to disk without an agreed retention, protection or deletion policy. A planned restart does not need saved screens to satisfy the user’s persistence requirement.

**Fix:** Delete M5.D2 from v1 and change M5.O3 to document the actual persisted metadata, argv, status text and relevant privacy limits. Keep screen history memory-only. If disk-backed screen restoration is desired later, treat it as a separate user-approved feature.

### F19 [minor] Bound the attention strip and make sidebar ordering stable

**Where:** `docs/PLAN.md:467–475, 526`; `docs/ROADMAP.md:225–227`.

PLAN deliberately keeps AGENTS in stable tree order and uses Attention for urgency. M3.U1 instead reorders AGENTS by urgency and recency, duplicating Attention and causing rows to move underneath keyboard navigation. Attention itself has no height cap; enough two-line alerts can consume the whole sidebar despite AGENTS’ 40% cap. A multi-account footer adds further unbounded rows.

**Fix:** Change M3.U1 to stable environment/project/worktree/tab order. Define Attention as at most two visible alerts plus a `+N` palette entry, keep provider details in the existing usage palette when space is constrained, reserve a minimum PROJECTS area, and test at short window heights and 125–200% scaling. Add an action for adjusting the promised user-defined project/worktree order, which currently has neither drag-and-drop nor a specified palette command.

### F20 [minor] Document actual harness shortcut collisions

**Where:** `docs/PLAN.md:487–505`; `docs/ROADMAP.md:134, 143`.

The global key policy protects standard shell keys, Claude’s Shift+Tab and Ctrl+Shift+- undo, but it does not make the defaults collision-free. Pi’s previous-model action is Ctrl+Shift+P on native Linux and its reverse tree filter is Ctrl+Shift+O, both intercepted globally. The roadmap also references `ui-layout-v2.md:318–320`, where Ctrl+Tab is positional within a worktree rather than the cross-worktree MRU required by PLAN.

**Evidence:** [Pi keybindings reference](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/keybindings.md#models-and-thinking); [Claude keyboard reference](https://code.claude.com/docs/en/interactive-mode#keyboard-shortcuts).

**Fix:** Make PLAN’s keymap canonical. Add a small documented “pass next chord to terminal” palette action or concrete `[keys]` examples for disabling conflicts. Extend M1.X2/M3.X2 to check Pi and omp as well as Claude/Codex, including shortcuts, multiline input, Ctrl+Tab MRU and readline digit arguments.

### F21 [minor] Distinguish the requested font from the proposed fallback composition

**Where:** `docs/DECISIONS.md:58`; `docs/PLAN.md:24, 479, 530`; `docs/ROADMAP.md:118, 228, 321`.

Nerd Font tab icons are explicitly covered; this is **not** a missing tab-icon feature. However, the original request names JetBrains Mono Nerd Font, while the implementation uses unpatched JetBrains Mono plus Symbols Nerd Font Mono. That is a reasonable size optimization but not literally the same font. Research treats the choices as alternatives (`docs/research/ui-stack.md:485`), and the fact check does not establish pixel-identical rendering.

**Fix:** Mark the packaging choice as a default implementation of the requested appearance rather than an explicit user choice. Add a font fixture with Claude, Codex, omp, Pi, shell, Powerline, box drawing and PUA glyphs at one/two-cell widths and multiple DPI scales. Move exact-file licensing clearance to M0.B7 before the fonts are committed or distributed.

### F22 [minor] Trim optional features before expanding the terminal core

**Where:** `docs/ROADMAP.md:91, 167–168, 230–231, 303, 308–309, 313–314`; `docs/PLAN.md:390–391, 845`.

The strongest scope-cut candidates are persisted screens, terminal search, plain-URL detection and link opening, debug overlay, bare-repository layouts, optional navigation history, and cross-environment usage substitution. These add independent behavior and testing obligations without being necessary for the requested terminal/worktree/agent workflow. The generic `exec` wire request is also unnecessary when Git, usage and path helpers already live in the daemon. OSC 52 writes are promised but have no corresponding protocol event or roadmap task.

**Fix:** Move those optional additions to a post-v1 list. Keep the subprocess runner daemon-internal, not a generic remote execution method; explicitly deny OSC 52 in v1 unless clipboard integration is deliberately specified. Keep usage local to the selected environment. Preserve the requested core features rather than reducing harness/platform coverage to compensate for scope.

## Out-of-sync after DECISIONS amendments

| Resolution | Locations to update |
|---|---|
| D9/D14: every GUI connection uses `core connect`; no app socket code | PLAN:81, 1159–1163; ROADMAP:86, 110, 127, 439–441. Delete optional `zookeepr-proto` client feature proposal; put launcher in `zookeepr::ipc`. |
| D9/D52: `app.lock`, second launch via native core, cached environment snapshots | PLAN:328–362, 882, 986–993; ROADMAP:12, 136, 164, 445, 447. Add actual activation request/event, lock path and safe snapshot keys. |
| D10: keepalive and reporter excluded from idle client count | PLAN:202, 1162; ROADMAP:89, 442. Keep both exclusions in implementations and tests. |
| D13/D16: Linux static, Windows selected link mode | PLAN:157, 1161; ROADMAP:404. Remove universal-static wording; add `restart` to binary mode lists. |
| D40: resolve real executable/node entry point; argv-only prompts | PLAN:706–707, 1167; ROADMAP:212, 214. Delete the 24 KiB/OSC-ready paste fallback and `prompt_sent: paste`; use `prompt_too_long` and `prompt_unencodable`. |
| D44: amended commands, `env list`, setup approvals | PLAN:330–346, 624–625, 737, 743, 755–767, 1164–1165; ROADMAP:139, 178, 189, 217, 220, 236, 269, 424, 444. Add `agent resume`, `core restart`, pushed known environments, both `needs_approval` results and `--skip-setup`; keep `usage report-claude` hidden. |
| D45: always exclude WSLg runtime directories | PLAN:884, 1166; ROADMAP:52, 58, 82, 381, 443. Change the spike from reconsidering safety to verifying rejection of `/mnt/wslg` and correct fallback. |
| D50: disclosure-gated automatic fetching | PLAN:331, 833–841, 982–983; ROADMAP:263–265, 279, 446. Push and enforce acknowledgement; manual refresh remains explicit. |
| All resolved questions | Remove both obsolete “Issues found in DECISIONS.md” sections, PLAN:1159–1167 and ROADMAP:439–447, and their inline cross-references, including PLAN:7. |
| Other naming/default drift | ROADMAP:33 uses `bindings_unix.rs` vs PLAN:163 `bindings_linux.rs`; ROADMAP:36 creates `vendor/PATCHES.md` vs PLAN:145/D25 root `PATCHES.md` only when needed; ROADMAP:89 SIGTERM planned stop vs PLAN:203 resumable shutdown; ROADMAP:216 `agents.auto_resume` vs PLAN:922 `[resume].enabled`; ROADMAP:314 `notify.os` vs PLAN:932–935 `notify.os_toasts`; ROADMAP:318 ConPTY paths must match PLAN:397,1039 and `_refs/herdr-core/scripts/fetch-conpty.ps1:28–29`. |
| Superseded product names | No active `zk`, `ZK_*`, `zk-host`, `zk guest`, `zk-core` or `state.json` contract remained in the four primary documents outside historical explanations. The live risk is ROADMAP:189 importing the obsolete research CLI contract and ROADMAP:297 importing obsolete research performance budgets. |

## Things that are good and must not change

- The local, per-environment authoritative daemon and GUI-as-client design, including direct in-distro CLI access.
- Native MSVC builds, WSL2-first development, static-musl deployment, and testing software rendering rather than assuming GPU availability.
- One sidebar, environment segments, projects/worktrees, one terminal, tab icons, and no splits/chat/ACP/remoting.
- Explicit support for Claude Code, Codex, OhMyPi and Pi, plus Claude/Codex/Copilot usage and manual refresh.
- Sibling worktrees, explicit removal safeguards, no automatic cleanup, and nonblocking approval-gated setup.
- OSC 7501 as the primary status contract, no routine scraping or invasive hook installation, and no permission-bypass defaults.

This was a read-only planning review. No builds, installations or runtime measurements were performed.