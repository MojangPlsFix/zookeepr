> Non-authoritative research. Superseded by docs/DECISIONS.md wherever they conflict.

# Review: architecture & feasibility (gpt-6.3-astra)

> Review of DECISIONS/PLAN/ROADMAP, 2026-12-13. Resolutions were folded into DECISIONS.md; PLAN/ROADMAP were updated afterwards.

## Verdict

**The architecture is viable, but the plan is not implementation-ready.** Keep the per-environment daemon, authoritative VT, single GUI, and direct CLI. The biggest problems are missing replay synchronization, process lifetime guarantees, crash recovery, and upgrade coordination—not the choice of Rust, libghostty, or blocking threads.

I found several concrete failure cases affecting the user's core promises. These should be resolved in the design before M1. No builds or tests were run.

## Findings

### F1 [blocker] Preserve unfinished VT sequences across attach and repaint

**Where:** `docs/PLAN.md:304–320,389–392`; `docs/ROADMAP.md:102`.

`paint_with_reflow` is insufficient by itself. A PTY read can end halfway through an escape sequence or UTF-8 character. For example, the daemon consumes `ESC [ 31`, a viewer attaches, and the next read delivers `mHello`. The mirror receives `mHello` as printable text rather than completing the red-colour command. The same issue occurs during lag recovery.

**Evidence:** Herdr explicitly appends the continuation *outside* its painter (`_refs/herdr-core/crates/herdr-core/src/viewers.rs:619–636`) and handles unavailable continuations separately (`:42,244–274`). The [libghostty-vt 1.1.0 header](https://github.com/ghostty-org/ghostty/blob/vt-1.1.0/include/ghostty/vt/terminal.h#L2393-L2410) says continuation tracking is disabled by default; its [export API](https://github.com/ghostty-org/ghostty/blob/vt-1.1.0/include/ghostty/vt/terminal.h#L3351-L3377) is specifically designed for this.

**Fix:** Add to PLAN §Attach and M1.T9: “Enable bounded continuation tracking before the first PTY write. Capture the repaint and parser continuation at the same stream boundary, append the continuation last, then deliver only subsequent bytes. If continuation is unavailable, wait for a recoverable boundary and repaint rather than forwarding an orphaned suffix.” Test split UTF-8, CSI, OSC, alternate-screen transitions, and recovery after overflow.

### F2 [blocker] Make repaint a first-class, ordered protocol operation

**Where:** `docs/PLAN.md:280–289,304–320,367`; `docs/ROADMAP.md:85,102`.

The wire has only DATA for both paint and live bytes. A lagging mirror cannot distinguish a fresh paint from ordinary output, discard its old history, cancel a partially received escape, or determine when its input modes are usable again. A soft reset doesn't erase scrollback. Replaying full history into the existing mirror duplicates history; replacing it without an explicit boundary loses ordering.

Also, the 4 MiB lag limit can be smaller than the repaint itself. Treating paint as ordinary backlog can make an already-slow viewer repeatedly restart a paint it can never finish.

**Evidence:** Herdr distinguishes recovery paints, emits a cancellation prefix, and uses **zero history** for recovery (`_refs/herdr-core/crates/herdr-core/src/viewers.rs:608–636`). The current protocol specifies none of these semantics.

**Fix:** Add an ordered `PAINT_BEGIN`/`PAINT_END` operation or allocate a replacement stream on resync. Specify a fresh mirror, continuation handling, credit accounting, a single outstanding repaint, and bounded buffering of subsequent live output. Don't count the paint itself toward the live-backlog threshold. Gate input until the new mirror has authoritative modes. Add an end-to-end test that repeatedly overflows a stream while output continues.

### F3 [blocker] Prevent the GUI's own Windows job from killing the daemon

**Where:** `docs/PLAN.md:208,220`; `docs/ROADMAP.md:52–57,105,110–111`.

The GUI places `core connect` in a kill-on-close job. That bridge launches the native daemon. Windows child processes inherit their parent's job by default, and `CREATE_BREAKAWAY_FROM_JOB` requires the job to permit breakaway. The roadmap never requires that permission on the app's own job. Retrying without breakaway then puts the supposedly persistent daemon in the GUI-owned kill job. Closing the GUI kills the daemon and all its terminals.

Nested launcher jobs add another issue: successful breakaway from the immediate job does not guarantee escape from an outer one.

**Evidence:** Microsoft [Job Objects](https://learn.microsoft.com/en-us/windows/win32/procthread/job-objects), [Nested Jobs](https://learn.microsoft.com/en-us/windows/win32/procthread/nested-jobs), and [Process Creation Flags](https://learn.microsoft.com/en-us/windows/win32/procthread/process-creation-flags). The latter also says `CREATE_NO_WINDOW` is ignored with `DETACHED_PROCESS`.

**Fix:** Specify in PLAN and M1.T12: “The bridge job has `KILL_ON_JOB_CLOSE | BREAKAWAY_OK`; only bridges and disposable helpers belong to it. Persistent children launch detached with restricted handles and explicit breakaway. Never accept fallback membership in our own kill job. Check actual job membership after launch; handle restrictive outer jobs separately.” M0.S5 must exercise the **actual GUI → jobbed bridge → daemon** chain, not an isolated detached spawn.

### F4 [blocker] Pass the selected instance identity into systemd services

**Where:** `docs/PLAN.md:199–209,221,879–885`; `docs/ROADMAP.md:57,82,86`.

The chosen `systemd-run --user ... <bin> core serve` invocation starts a service in the user manager's environment, not the bridge's. A `ZOOKEEPR_HOME` set on the dev app or test client is therefore not guaranteed to reach the daemon. The launcher can wait for a test socket while the real daemon starts against the user's actual workspace, credentials and home. Differing XDG paths produce the same mismatch. The unit name keyed only by build hash also collides between isolated instances of the same build.

The roadmap tests `--scope`, which inherits the caller's environment and has different lifetime semantics from PLAN's transient service.

**Evidence:** [systemd-run(1)](https://man7.org/linux/man-pages/man1/systemd-run.1.html) explicitly distinguishes the clean service environment from an inherited synchronous scope. Herdr checks compatibility of runtime directories and explicitly passes service environment and unique unit names (`_refs/herdr-core/crates/herdr-core/src/platform/systemd.rs:55–65,100–145`).

**Fix:** Replace the service recipe in PLAN with an explicit, allowlisted bootstrap configuration containing resolved instance/state/socket paths, environment identity, and necessary session facts. Pass it via arguments or `--setenv`, never the whole caller environment. Namespace the unit by instance, not just version. Make M0.S5 use the production service invocation and prove two isolated homes can coexist without touching production.

### F5 [blocker] Make crash-loop protection durable before starting terminals

**Where:** `docs/PLAN.md:199–204,233–252,975–984,998`; `docs/ROADMAP.md:84,88–89,216–217`.

All state writes are debounced up to 500 ms, while a restart immediately begins recovery. A terminal whose initialization crashes the daemon before the debounce expires can crash every replacement before any unclean-start counter is persisted. Safe mode never activates. The startup sequence also says to write `core.json` before classifying the previous run. A normal terminal exit followed by a crash inside the debounce window can leave an obsolete `Running` record that is resumed against D41.

Windows `GetTickCount64` is elapsed milliseconds, not a stable boot identifier. Deriving an exact boot timestamp from wall clock minus uptime is sensitive to timer resolution and clock adjustments.

**Evidence:** D41 requires three unclean starts within five minutes and never resuming normal exits. [Microsoft's GetTickCount64 documentation](https://learn.microsoft.com/en-us/windows/win32/api/sysinfoapi/nf-sysinfoapi-gettickcount64) describes the value and its 10–16 ms resolution.

**Fix:** In PLAN §Persistence: “Read previous state first; classify and synchronously commit the new unclean-start marker and crash-window history **before any recovery spawn**. Synchronously commit lifecycle boundaries that change resume eligibility; debounce cosmetic metadata only. On recovery reconcile persisted Running/Pending/Backoff states explicitly.” Use a stable Windows boot identifier or make the rolling crash-window protection independent of exact boot-time equality. Test repeated immediate startup crashes and normal exit followed immediately by daemon death.

### F6 [blocker] Separate silent upgrade checks from recovery and close the restart race

**Where:** `docs/PLAN.md:179–194,199–204,227–228,294–302,329–330`; `docs/ROADMAP.md:298,302`.

The app silently restarts based on `welcome.live_terminals == 0`. The daemon may still have queued agent resumes or process a concurrent CLI spawn between that snapshot and `core.restart`. The silent restart can then terminate a newly launched terminal. An incompatible daemon is another dead end: it sends `refused`, while restart is defined as an ordinary negotiated RPC. A user who skips multiple releases is shown an action that has no specified transport.

**Evidence:** D11 explicitly prohibits silent restarts with live terminals. PLAN's `core.restart` has no precondition, and `refused` is the only defined response outside N/N−1.

**Fix:** Add a stable bootstrap lifecycle operation, independent of negotiated workspace RPCs. Define `restart_if_idle` as an atomic daemon-side transition which rejects live terminals, pending recovery, pending launches and active mutations, stops admitting new work before acknowledging, and returns `busy` otherwise. Define how a mismatched client requests a confirmed restart using the old launcher or a stable management envelope. Include protocol N−2 and concurrent spawn/upgrade tests in M5.D1.

### F7 [major] Fix first-install and interrupted WSL deployment

**Where:** `docs/PLAN.md:217–221`; `docs/ROADMAP.md:109,324`.

The deployment script creates the versioned directory but not `~/.local/share/zookeepr/bin`. On a fresh distro the final `ln -sfn` fails under `set -e`. The executable has already been renamed into place, so the next startup passes `test -x` and skips repairing the missing link.

The receiver also publishes whatever `cat` receives on EOF. A truncated transfer can leave an executable file that permanently passes `test -x` without being runnable.

**Evidence:** The commands on PLAN:217–218 provide the complete failure sequence without requiring any external dependency.

**Fix:** Change PLAN and M1.W2 to create both directories, verify the expected byte length and SHA-256 before publishing the temporary file, and always reconcile the stable link independently of binary presence. Remove temporary files on failure. Test an entirely empty home, a truncated pipe, an existing corrupted executable, and missing link repair.

### F8 [major] Cover CLI-only WSL sessions with a real lifetime policy

**Where:** `docs/PLAN.md:215–223,712,795–810`; `docs/ROADMAP.md:111,204,221`.

“A CLI call ... no keepalive needed: the caller keeps the distro alive” is true only while the caller remains alive. The advertised headless spawn returns immediately. Closing the last external WSL shell can leave the daemon and its PTYs without a Windows lifetime anchor. The GUI is also the only writer of the cached agent snapshot, so an agent created after GUI closure may not trigger the D42 boot policy after shutdown.

**Evidence:** Microsoft explicitly says [systemd services do not keep WSL instances alive](https://devblogs.microsoft.com/commandline/systemd-support-is-now-available-in-wsl/). `docs/research/core-daemon.md:185–195` identified this failure class already.

**Fix:** Add a separate M0.S5 scenario: launch via distro CLI with no GUI, close every ordinary WSL session, then reconnect after the idle timeout. In PLAN, define who acquires a keepalive when the first client is the CLI, how missing interop is surfaced, and what the post-reboot boot policy guarantees for headless-only launches. Do not promise unconditional preservation without a working lifetime anchor.

### F9 [major] Define one resize owner and ordered geometry changes

**Where:** `docs/PLAN.md:288,310–320,333,342,420–423`; `docs/ROADMAP.md:102,127`.

There is no daemon-to-viewer resize boundary. While bytes are already queued, the GUI can reflow its mirror immediately to the new size and then parse old-width output. The daemon parsed those same bytes at the old width. Wrapped lines, cursor addressing and alternate-screen contents can diverge. Hidden LRU viewers and a briefly overlapping reconnect also have no stated size ownership rule.

**Evidence:** [libghostty's resize API](https://github.com/ghostty-org/ghostty/blob/vt-1.1.0/include/ghostty/vt/terminal.h#L3182-L3212) reflows primary-screen contents, treats the alternate screen differently, releases synchronized output and may emit size reports. These operations are order-sensitive.

**Fix:** Add to PLAN §Protocol: “Only the active GUI attachment controls terminal size. A hidden or headless terminal retains its last valid geometry; CLI reads never resize. Serialize resize with VT writes and send an ordered size-applied marker before post-resize DATA; resize the mirror at that marker. Supersede stale attachments on reconnect.” The single-window decision means no multi-viewer negotiation machinery is necessary.

### F10 [major] Correct the Unix PTY descriptor and child-reaping model

**Where:** `docs/PLAN.md:106–114,396`; `docs/ROADMAP.md:98,100`.

The blocking reader and a master made `O_NONBLOCK` “for the writer” contradict each other. Duplicated descriptors share file-status flags, so both sides become nonblocking. A reader treating `WouldBlock` as failure disconnects quiet terminals; blindly retrying violates the idle budget.

Waiting for master EOF before `waitpid` is also incorrect when a descendant retains the slave after the direct program exits. That delays the actual exit event and can leave agent status and setup sequencing stuck.

**Evidence:** [dup(2)](https://man7.org/linux/man-pages/man2/dup.2.html) documents shared status flags. Herdr uses a cancellable poll over master and stop descriptors precisely for retained slave handles (`_refs/herdr-core/crates/herdr-core/src/platform/unix.rs:751–776,828–835`).

**Fix:** Choose either a blocking master with dedicated writer and explicit cancellation, or a nonblocking master with blocking `poll`/`ppoll` waits for both paths. Reap direct child exit independently of PTY EOF, allow bounded final-output draining, then close. Add tests for an idle terminal, blocked writes, and a background descendant holding the slave open.

### F11 [major] Don't equate SIGHUP with guaranteed Unix process-tree cleanup

**Where:** `docs/PLAN.md:83,89,203,209,396`; `docs/research/core-daemon.md:170,201`.

On Unix, closing the PTY master does not guarantee every descendant dies. A process may ignore SIGHUP, change session, or be in a different process group. The chosen `KillMode=process` explicitly tells systemd to leave non-main processes alone. Auto-resume after a daemon crash can therefore overlap an old process or a still-running dev server.

**Evidence:** [setsid(2)](https://man7.org/linux/man-pages/man2/setsid.2.html) describes who receives a hangup; [systemd.kill(5)](https://man7.org/linux/man-pages/man5/systemd.kill.5.html) explicitly discourages `KillMode=process` because processes can escape service lifetime.

**Fix:** Remove `KillMode=process` from the daemon service; retain the default control-group cleanup or use `mixed` with ordered graceful shutdown. Ensure old service cleanup completes before replacement recovery. Document the weaker non-systemd guarantee and verify old direct-child identity before automatically launching a duplicate. Keep this simpler than Herdr's holder/adoption system.

### F12 [major] Make workspace replacement genuinely atomic

**Where:** `docs/PLAN.md:998`; `docs/ROADMAP.md:84`.

Renaming current to `.bak` before renaming the new temporary file leaves a window where the canonical state file does not exist. A crash or failed second rename can leave a valid backup but no primary. The stated loader only distinguishes parse failures, not missing-primary recovery. A subsequent start can incorrectly treat a populated workspace as a new installation.

**Evidence:** [rename(2)](https://man7.org/linux/man-pages/man2/rename.2.html) provides atomic replacement when the destination remains in place. Windows provides [ReplaceFileW](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-replacefilew) with an optional backup.

**Fix:** Specify backup creation without first removing the canonical file, then a same-directory atomic replacement, followed by parent-directory synchronization where applicable. On Windows use the replacement API and account for its documented failure states. Recover from missing as well as unparsable primary files. Fault-inject interruption at each publication step.

### F13 [major] Capture Codex identity from its authenticated terminal signal where available

**Where:** `docs/PLAN.md:701,712,1125,1145`; `docs/ROADMAP.md:215`.

The “exactly one rollout written after spawn in this cwd” rule does **not** establish ownership. Two Codex panes started together can both observe the first saved rollout before the second is written; an existing session writing another turn can cause the same false attribution. Both terminals can then persist the same supposedly exact session ID. This is worse than the acknowledged `--last` ambiguity because it is incorrectly labelled reliable.

**Evidence:** OpenAI merged [PR #66383](https://github.com/openai/codex/pull/66383) on December 8 adding authenticated OSC 7577 saved-chat registration for eligible sessions. The [upstream implementation](https://github.com/openai/codex/commit/40ab6ca47a) currently restricts this to eligible Unix launches; it is not universal. [libghostty 1.1.0 supports bounded unknown OSC callbacks](https://github.com/ghostty-org/ghostty/blob/vt-1.1.0/include/ghostty/vt/terminal.h#L2454-L2481).

**Fix:** Update M3.A7 and PLAN: “For supported direct Codex launches, authenticate the per-pane 7577 report and extract only the validated thread UUID. Never execute reported argv or cwd; reconstruct resume from the built-in harness table. Otherwise retain ambiguous identity unless independently proven.” Keep D40's labelled fallback, but do not silently auto-bind two ambiguous panes to the same conversation. Test concurrent launches, an unrelated existing writer, and an in-session chat switch.

### F14 [major] Distinguish normal exits from failed resume attempts

**Where:** `docs/PLAN.md:244–254,264,479,712`; `docs/ROADMAP.md:129,216`.

Every resumed agent exiting within ten seconds is retried, including a user deliberately quitting immediately after reopening the app. A successful quick exit is a normal exit, not a failed launch. Retrying it up to five times violates D41. The state diagram also routes early process exits from `Pending`, even though the spawn has already transitioned to `Running`.

**Evidence:** D41 (`docs/DECISIONS.md:81`) says normal exits never auto-resume. PLAN:479 treats exit zero as a normal tab close.

**Fix:** Change PLAN and M3.A8 to retry only actual spawn failures or classified early resume failures without a user stop. Normal exit, explicit close, user cancellation and stop always terminate retry scheduling. Persist retry eligibility and cancel outstanding timers when a terminal is closed or its worktree removed.

### F15 [major] Persist pending setup approval and delayed agent intent

**Where:** `docs/PLAN.md:334–339,565–585,624–625,743,965–977`; `docs/ROADMAP.md:178,220`.

D44 now requires a headless `worktree create --agent` to return immediately with both setup and agent awaiting approval, then start them after GUI approval. The persistent model only has an approved hash on the project and generic terminal states. No pending record in the workspace or subscription snapshot identifies which worktree, command hash, harness and prompt must run. With no terminals or clients, the daemon idles out before the GUI arrives. Approval intent is then lost.

**Evidence:** D10/D44 and PLAN:202 specify that exact lifecycle. `worktree.approve_setup` currently receives only project and hash, inadequate for identifying distinct pending creates.

**Fix:** Add a durable `PendingSetup` record keyed by worktree/request with the reviewed command hash, optional agent launch intent and explicit lifecycle. Include it in `events.subscribe`, show pending approvals on reconnect, revalidate the hash before execution, and consume the intent exactly once. Define cancellation and stale-worktree handling. Change `agent:"held"` to `agent:"needs_approval"` and document `--skip-setup`.

### F16 [major] Route cross-process focus and clipboard requests explicitly

**Where:** `docs/PLAN.md:325–362,391,625,730–751`; `docs/ROADMAP.md:136,139`.

The amended D9 requires a second GUI launch to activate the existing window via the native core. D44 also promises optional focus for CLI-created entities. But neither the request table nor the event table has a native activation request or daemon-to-app focus event. The FOCUS frame goes the opposite direction and concerns terminal input mode 1004. Similarly, OSC 52 writes are promised to the app but have no wire event.

**Evidence:** PLAN:284–289 defines all non-JSON frames; PLAN:328–362 enumerates the stream-zero requests and events. `terminal.update` and `upsert` contain no focus intent.

**Fix:** Add `app.activate` and a connection-scoped `focus_requested {env, project?, worktree?, terminal?}` event handled by the active GUI. Specify no-op/`shown:false` when no GUI is attached, without restoring stale focus requests later. Add a bounded, policy-gated clipboard event or explicitly disable OSC 52 writes in v1. Cover these dispatch paths in M1.U21 and the CLI milestones.

### F17 [major] Correct the status generation and seen-state transitions

**Where:** `docs/PLAN.md:689–691,755`; `docs/ROADMAP.md:200–203,209–210`.

Incrementing `turn` whenever a report leaves `working` counts `working → blocked` as a completed turn. If that blocked report is seen, a subsequent direct `blocked → done` doesn't advance the counter, so the completed result displays as idle. Conversely, `working → idle` on cancellation can create a fictitious done notification. `error` also maps unconditionally to blocked even after being seen, contrary to D38.

**Evidence:** The [Program Status Protocol](https://www.superlogical.com/rex/docs/build/program-status#states) explicitly distinguishes blocked, idle on interruption, and completed work. The roadmap's own acceptance sequence includes working → blocked → done.

**Fix:** Replace the “leaves working” counter with a completion generation advanced on an actual terminal result, independent of blocked transitions. Preserve separate event sequence and seen-generation tracking. Define `agent wait --until turn-end` against that generation, with explicit support for harnesses that report only idle. Test observed blocked → direct done, cancellation, error seen, and repeat identical reports.

### F18 [major] Prevent ordinary application writes from escaping test and dev isolation

**Where:** `docs/PLAN.md:221,716,823,879–885`; `docs/ROADMAP.md:13,205,222,269`.

`ZOOKEEPR_HOME` claims to isolate everything, but skill installation still unconditionally targets the user's real `~/.claude` and `~/.agents`, providers inspect real credential locations, and the WSL mapping uses only the basename. Two distinct Windows test directories with the same basename therefore select the same guest state. A dev run can write user skills or encounter real credentials even if the core's state lives in a test directory.

**Evidence:** D52 and the roadmap test rule claim complete isolation; the listed path exceptions have no test-mode mapping.

**Fix:** Add a single resolved instance layout covering state, socket, skill roots, reporter stamps, deployed helper and provider fixture roots. In isolated mode disable real-home discovery and outbound provider calls unless explicitly configured for a manual dev run. Map the full normalized Windows instance path to a unique guest identifier rather than using its basename. Include a test with two same-basename homes.

### F19 [major] Reconcile Codex usage probing with the no-refresh guarantee

**Where:** `docs/PLAN.md:824,869–870`; `docs/ROADMAP.md:268`; `docs/DECISIONS.md:98–101`.

Launching `codex app-server` delegates credential management to another application. A freshness heuristic cannot guarantee that it will not refresh credentials, particularly when the credential is in the keyring and freshness cannot be inspected. This conflicts with the absolute D51 promise that credentials are never refreshed.

**Evidence:** `docs/research/usage-orca-parity.md:26–27,450–453` explicitly acknowledges that app-server can rotate tokens and that keyring-only launches accept this risk.

**Fix:** Prefer D48's HTTP alternative using existing, valid credentials. Remove automatic app-server fallback unless a verified read-only invocation exists. If app-server remains an explicit user-enabled source, amend D51 and the disclosure to distinguish zookeepr's own read-only handling from Codex's own credential behavior. Don't claim a guarantee the daemon cannot enforce.

### F20 [major] Give flow-controlled input a complete rejection and cancellation path

**Where:** `docs/PLAN.md:106–124,280–289,352–367`; `docs/ROADMAP.md:85,100`.

The plan promises explicit `input_overflow` errors, but the GUI sends raw DATA with no request ID and the event schema has no input rejection message. For a large bracketed paste, the writer can accept the start and part of the payload, then reject the terminator, leaving the foreground program in paste mode. Separately, a blocking bridge forwarding between stdin and socket needs to terminate its opposite direction when the GUI dies; otherwise an idle core can retain a counted client indefinitely.

**Evidence:** Only output has credit in PLAN:286; all terminal input shares DATA and no rejection event is listed at PLAN:356–362.

**Fix:** Specify all-or-nothing admission for logical paste/send operations with a maximum size, and a stream-specific asynchronous rejection event for raw input. Reserve reply capacity independently. Define bridge EOF semantics: either endpoint closing cancels forwarding, shuts down the socket, closes inherited handles and terminates the bridge; daemon sockets must also be shut down to unblock stuck writers. Add slow-reader, XOFF, large-paste and abrupt-GUI-death tests.

### F21 [minor] Make the GPUI gate test the actual published Linux backends

**Where:** `docs/PLAN.md:1011,1071,1097–1106,1118`; `docs/ROADMAP.md:46–49`.

The published `gpui_platform` 0.3.0 defaults only to `multithreaded` and disables default features on its Linux backend dependency. A plain version pin doesn't select X11 or Wayland. The proposed fallback is also not automatically an independent solution to Linux GPU failures: official GPUI already uses wgpu's Vulkan/GL paths. Finally, recording redraw FPS without requiring the stated 30 fps budget allows a nominally passing unusable software renderer.

**Evidence:** [Published gpui_platform manifest](https://docs.rs/crate/gpui_platform/0.3.0/source/Cargo.toml), [Linux backend](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_platform_linux/src/linux.rs), [wgpu backend selection](https://github.com/zed-industries/gpui/blob/v0.3.0/crates/gpui_renderer_wgpu/src/wgpu_context.rs#L494).

**Fix:** Specify `gpui = "=0.3.0"` and matching `gpui_platform` with explicit `x11` and `wayland` features. Require the spike to log actual compositor, selected adapter/backend, measured RSS, and ≥30 fps on the software paths. Test a fallback on the failing configuration before committing to a rewrite. Prefer a small documented backend fix when that resolves the problem.

### F22 [minor] Use filesystem-safe environment keys and correct socket byte limits

**Where:** `docs/PLAN.md:100,558,882–887`; `docs/ROADMAP.md:61,82,164`.

A literal `envs/wsl:Ubuntu.json` is not a normal Windows filename: `:` is reserved and has alternate-stream semantics on NTFS. The socket limit is also off by one: `uds_windows` rejects UTF-8 paths **greater than or equal to** 108 bytes, not just greater than 108. A Windows username containing non-ASCII characters can reach the limit with fewer than 108 characters.

**Evidence:** [Microsoft filename rules](https://learn.microsoft.com/en-us/windows/win32/fileio/naming-a-file); [uds_windows 1.2.1 source, lines 50–66](https://docs.rs/uds_windows/1.2.1/src/uds_windows/stdnet/mod.rs.html#50-66); [unix(7)](https://man7.org/linux/man-pages/man7/unix.7.html).

**Fix:** Specify an encoded or hashed environment filename, storing the original environment ID inside the file. Require pathname socket length `<108` encoded bytes including space for termination, and test the actual socket ACL and second-user denial, not only the parent directory's ACL.

### F23 [minor] Replace the invalid headless DA test with a raw-mode probe

**Where:** `docs/ROADMAP.md:76`.

`printf '\e[c'; read -t 2 r` waits for a newline, but DA replies are CSI sequences terminated by `c`, not newline. Ordinary canonical terminal input also buffers the response. A correct daemon can therefore fail this acceptance test.

**Evidence:** [termios(3)](https://man7.org/linux/man-pages/man3/termios.3.html) documents canonical buffering; [Bash read semantics](https://man7.org/linux/man-pages/man1/bash.1.html) document the default delimiter; the [Ghostty DA default response](https://github.com/ghostty-org/ghostty/blob/vt-1.1.0/include/ghostty/vt/terminal.h#L2105-L2116) is `CSI ? 62 ; 22 c`.

**Fix:** Replace the shell snippet with a small PTY test program that disables canonical mode and echo, writes DA/DSR/7501 queries, reads to their protocol terminators under a deadline, and asserts exactly one valid reply both detached and attached.

### F24 [minor] Retire superseded Ghostty uncertainties and obsolete mode tracking

**Where:** `docs/PLAN.md:164,383,390–392,1119,1145`; `docs/ROADMAP.md:39–42,96,102`.

OSC 7501 support is no longer an unknown in the specific pinned version. The 1.1.0 header defines `GHOSTTY_TERMINAL_OPT_PROGRAM_STATUS = 47` and explicitly documents the probe response through `WRITE_PTY`. The 1.1.0 release also tracks DEC 9001 itself, unlike the older Herdr implementation. Porting Herdr's separate raw mode scanner is unnecessary duplication. There is one important encoder detail: `ghostty_key_encoder_set_from_terminal` resets the win32-input option to false.

**Evidence:** [Versioned terminal header](https://github.com/ghostty-org/ghostty/blob/vt-1.1.0/include/ghostty/vt/terminal.h#L2624-L2644), [1.1.0 release notes](https://lib.ghostty.org/vt/release-notes.html), [key encoder API](https://lib.ghostty.org/vt/group__key.html#ga16be303f9f0eac2031ae8bce39ca4c4a).

**Fix:** Replace risk #2 with integration/transport verification. Keep M0.S1's callback test and M0.S4's ConPTY bidirectional test, but remove the speculative second 7501 parser. Read mode 9001 from Ghostty, explicitly reapply the encoder option after copying terminal state, and verify repaint preserves it.

## Out-of-sync after DECISIONS amendments

- **Remove obsolete issue lists:** `PLAN.md:7,81,202,707,737,767,1159–1167`; `ROADMAP.md:439–447`. Replace references to unresolved issues with the resolved decisions.
- **D9/D52:** `PLAN.md:97–100,328–362,882–885,981–993`; `ROADMAP.md:90,136,164,221`. Add `app.lock`, native-core activation routing, `envs_known` persistence, a safe cached-snapshot filename and explicit boot-policy handling.
- **D10:** `ROADMAP.md:89` should exclude **both** `keepalive` and `reporter`; clarify that SIGTERM is a resumable planned shutdown, not `core stop`. `PLAN.md:202` already has the correct accounting.
- **D13/D14:** `PLAN.md:157`; `ROADMAP.md:86,110,139,404,441`. Add `restart`, place autostart and endpoint logic exclusively in `zookeepr::ipc`, and test `core connect` for native as well as WSL. Remove the optional I/O feature proposal in `zookeepr-proto`. Static linking is mandatory on Linux only.
- **D40:** `PLAN.md:706–707`; `ROADMAP.md:99,212–214`. Resolve `.exe` or node entrypoint before `.cmd`, remove paste fallback and `prompt_sent:paste`, and return `prompt_too_long`/`prompt_unencodable`. The original prompt must never become keystrokes.
- **D44:** `PLAN.md:330–346,624–625,737,743,751–767`; `ROADMAP.md:89,139,178,189,220,236,269,424`. Add CLI `core restart` and `agent resume [<id>|--all]`; specify transport mappings, `env list` including the cached known environments, durable pending setup with both `needs_approval` results, and `--skip-setup`. Keep the existing hidden reporter but remove its provisional status.
- **D45:** `PLAN.md:884,1166`; `ROADMAP.md:52,58,82,443`. Exclude paths **under** `/mnt/wslg` even if owner/mode checks pass. The spike verifies exclusion rather than deciding whether to use that directory.
- **D50:** `PLAN.md:331,349,833–841,981–993`; `ROADMAP.md:257,262–265,275,279`. Include a disclosure acknowledgement in `core.settings` and cached daemon settings. Gate every automatic trigger, including credential changes, on acknowledgement and a current visible/focused watch. Clear the watch on connection EOF. Manual refresh bypasses disclosure/watch, not rate limits.
- **Additional naming discrepancies:** `ROADMAP.md:216,235–236,262,314` vs `PLAN.md:341,348,755,912–930`: use `[resume].enabled`, `terminal.new`, `usage.show`, consistent wait predicates, and `notify.os_toasts`. Change ROADMAP's generic `exec` RPC at `:91` to a daemon-internal worker operation unless a real client is identified.

## Things that are good and must not change

- **One authoritative VT per terminal in each environment's daemon.** The GUI mirror must never answer terminal queries. This avoids stalled unattended agents without inventing a cell-diff protocol.
- **One bridge per connected environment, not per terminal.** The native bridge is defensible for maintainability. Measure end-to-end CPU/RSS and latency across app, bridge, daemon and WSL processes, including two busy hidden LRU tabs; reduce hidden attachment if measurements require it.
- **The toolchain split is sound.** [Official Ghostty installation documentation](https://lib.ghostty.org/vt/installing.html) confirms Zig 0.17, offline dependency tarballs and the MSVC-compatible DLL/import library. Native MSVC plus the official DLL is the sensible default. Keep static-musl and bundled ConPTY as actual M0 integration gates.
- **Blocking threads are adequate.** No Tokio rewrite is justified. Keep bounded queues and explicit cancellation, and avoid treating a fixed 128 KiB stack or `panic=unwind` as a proven isolation guarantee.
- **Same-user local IPC is a reasonable v1 trust boundary**, provided documentation explicitly states it grants full terminal control and does not isolate agents from one another. Keep owner-only socket access, avoid elevated daemons by default, and avoid pretending a self-declared client role provides security.
- **Keep the minimal scope.** No splits, holder processes, remoting, generic resume-command execution, or secondary status parser. Drop M5's saved-screen persistence unless separately requested: it introduces sensitive on-disk terminal output and a second compatibility problem without helping live-window-close persistence.