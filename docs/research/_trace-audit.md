> Non-authoritative research. Superseded by docs/DECISIONS.md wherever they conflict.

# Acceptance traceability audit (gpt-6.3-astra)

> Read-only audit of docs/acceptance/*.md and docs/ui/*, 2026-12-14. Finding numbers are referenced by the fix-up round.

## Counts

**970 criteria, 41 distinct area prefixes, 0 duplicate definitions, 0 prefixes defined outside their owner file.** The nine listed files comprise six criterion files and three UI support files. Counts below are from definitions, not references or the coverage summaries. All explicit numeric AC references resolve to existing definitions.

Paths in this audit are relative to `docs/`. In the decision matrix, `CORE-01` means `AC-CORE-01`; the area-to-file mapping is below.

| File | Total | Area counts |
|---|---:|---|
| `acceptance/core.md:26–263` | 143 | CORE 46, PROTO 42, PERSIST 23, UPG 14, ENV 18 |
| `acceptance/terminal-wsl.md:25–1095` | 145 | PTY 34, VT 29, WSL 57, SHELL 25 |
| `acceptance/projects-git.md:45–934` | 86 | PROJ 35, GIT 21, WTREE 30 |
| `acceptance/agents-cli.md:30–227` | 136 | AGENT 46, RESUME 26, CLI 36, SKILL 10, NOTIF 18 |
| `acceptance/usage-build.md:31–1350` | 135 | USE 45, SEC 13, BUILD 20, PKG 26, LIC 9, BUD 22 |
| `ui/ACCEPTANCE.md:129–538` | 325 | TOK 16, TYPE 14, RAIL 17, PANEL 31, TREE 23, TABS 19, TERM 11, STAT 14, USAGE 13, PAL 23, WT 13, MODAL 37, TRAY 25, KEY 14, A11Y 11, STATE 21, PERF 11, COPY 12 |
| `ui/ui-spec.toml` | 0 | Shared values; valid TOML |
| `ui/TEST-PLAN.md` | 0 | Harness, verification methods and checklists |
| `ui/FIXTURES.md` | 0 | Scenario data and steps |

Ownership agrees with `ACCEPTANCE.md:9–17`. Cross-file references such as CORE→WSL, CLI→WTREE and TRAY→NOTIF are references, not duplicate definitions.

## Decision coverage

The matrix maps the 59 decision IDs to the principal criteria that exercise them, including criteria whose statements cover a decision without citing it explicitly. It is not a claim that every clause of a mapped decision is tested.

| Decision | Covering AC areas and IDs |
|---|---|
| D1 | **No direct AC.** Indirect: CORE-01–02, TERM-01, AGENT-22–24 |
| D2 | WTREE-25 (automatic cleanup only); other non-goals lack direct checks |
| D3 | BUILD-12,15; PKG-14,26; BUD-20; TRAY-20; TERM-11 |
| D4 | **No direct citation.** Behavioral coverage: AGENT-17,22–24,46; CLI-21; TABS-15; WT-05 |
| D5 | BUD-01–02,12,17,22; VT-11; PERF-08; SKILL-09 |
| D6 | CORE-01–02,41–42; CLI-11 |
| D7 | WSL-07–10,12,32–45,57; SHELL-18; CORE-11; PROTO-09; AGENT-35; STATE-11 |
| D8 | CORE-01; PROTO-17,24–25,33,42; PTY-18,34; VT-12–14,17; TERM-09; BUD-07,11 |
| D9 | CORE-38–39; PROTO-37–39,41–42; PERSIST-20–23; ENV-15; PROJ-33–35; WSL-54; RAIL-14; PANEL-25; TRAY-25; KEY-12 |
| D10 | CORE-03–08,10–34; PERSIST-10–16; UPG-13; PTY-13,23–24,28; WSL-10–11,13,33,42; RESUME-24; STATE-18 |
| D11 | CORE-03,07,13,18,20; PROTO-10–14; UPG-01–14; CLI-06,18; PTY-22; WSL-34; PKG-11,25; STATE-12–13 |
| D12 | CORE-02,40–45; CLI-25; NOTIF-08; PKG-09,13,17–21; BUD-05; TABS-13; MODAL-30; TRAY-01–04,15,20,24; PERF-07 |
| D13 | VT-01,05,08; WSL-33,35,37,40; BUILD-15–16; PKG-01–02,04; BUD-16 |
| D14 | CORE-09; PROTO-35; VT-10; WSL-32; BUILD-02,08 |
| D15 | CORE-21,35–37; PROTO-22; PTY-08,19; WSL-44; GIT-04; USE-25; BUILD-08; BUD-01–02; PERF-01 |
| D16 | VT-01–03,05–11,29; PTY-22; BUILD-01–07,15–16,20; BUD-12–13 |
| D17 | BUILD-13,17–18 |
| D18 | BUILD-07,10–14; PKG-06; LIC-02,04 |
| D19 | LIC-01–05,08–09 |
| D20 | PTY-01–17,20–30; PKG-03; STATE-17 |
| D21 | SHELL-01–17; VT-15–16 |
| D22 | SHELL-13,18–22; PTY-15; UPG-05; ENV-17; WTREE-18; PKG-25 |
| D23 | VT-06,14,22–24,27–28; PROTO-20–21; PERSIST-18; SEC-13; BUD-08; TYPE-11; TERM-03 |
| D24 | SHELL-04,12,16,23–25 |
| D25 | BUD-01–02,04–06,15,20–21; TOK-16; PERF-01,05–07,10 |
| D26 | PROJ-27–28; NOTIF-13; TOK-05; RAIL-01,03,05,14–16; PANEL-01,29–30; TREE-17; TABS-19 |
| D27 | TOK-01,03,06–07,09–10,15; RAIL-04; PANEL-09; TREE-10; STAT-01,03,05–07,14; A11Y-02,07; STATE-07,20; PERF-02–04 |
| D28 | LIC-05–07; BUD-16; TYPE-01,07–08,10,13; TERM-05 |
| D28a | PKG-01,04,09–10,16,22–23; MODAL-06; TRAY-05–09,12,17,20 |
| D29 | RAIL-15; TREE-12; TABS-15–16; PAL-01,07,09,11–13,20; WT-01; KEY-01–04,06 |
| D30 | NOTIF-01–18; AGENT-12; VT-17; PKG-09–10; RAIL-06–07; STAT-14; TRAY-13–20,22–23 |
| D30a | STAT-07; USAGE-09; MODAL-11; A11Y-01–11 |
| D30b | RAIL-15; PANEL-06–07,10; PAL-15–16,18–19,23; KEY-06 |
| D31 | PROJ-01,05–30,33; GIT-07,10; WTREE-13; TREE-04,07–09,19,22; MODAL-01–25,32–36 |
| D32 | GIT-01–09,11,13,17,19–21; PROJ-32; WTREE-30; WSL-48,52 |
| D33 | WTREE-01–09,30; GIT-10; PROJ-08; WT-02 |
| D33a | WTREE-01,04,10–14,16; WT-02,04,07–09,11,13 |
| D34 | WTREE-16–17; GIT-18; AGENT-45; SKILL-08; WT-05–06,12 |
| D35 | WTREE-19–27,30; PROJ-09; GIT-18 |
| D36 | GIT-12,14–17; VT-15–16 |
| D37 | PROJ-01–04,32,34; WSL-20–25,53; CORE-43; SKILL-10; PAL-18; STATE-06 |
| D38 | AGENT-01–21,46; CLI-28–31; VT-03,16; NOTIF-03,06,14; PANEL-23 |
| D39 | AGENT-07–11,17; CLI-27; NOTIF-02; RAIL-07; TABS-18; STAT-09–11,14 |
| D40 | AGENT-22–44,46; RESUME-02–05; VT-19 |
| D41 | RESUME-01–26; PERSIST-12,15; AGENT-33; WSL-45,56; BUD-17; STAT-08; STATE-14–15,21 |
| D42 | CORE-45–46; PROJ-34; WSL-53–57; RESUME-26; STATE-06 |
| D43 | CLI-01–15; AGENT-35; PROTO-06,14; PROJ-29,31; WSL-35,52; SHELL-20; SEC-07; BUD-14 |
| D44 | CLI-16–35; AGENT-45; RESUME-22–23; CORE-17; PROTO-08,15,39–40; UPG-10; PROJ-01–23,27–31; WTREE-01–16,19–29; VT-18; SEC-10; USE-06–07,36–37; TREE-22; WT-06; KEY-11–13 |
| D45 | ENV-04–10,16; WSL-06,15–18; SEC-01–09,13 |
| D46 | PROTO-01–36; PTY-31–34; VT-04,20–21,25,27; WSL-33–34; CLI-22–24; BUD-11 |
| D47 | SKILL-01–10; CLI-05,34–36 |
| D48 | USE-01–20; LIC-09 |
| D49 | USE-21–22,44; RAIL-09 |
| D50 | USE-05,24–38,45; CLI-33; BUD-03; USAGE-07–08,12 |
| D51 | USE-12,14,17–18,22–23,35,39–43; SEC-11–13; BUILD-09,19; BUD-03; RAIL-08–11; STAT-12; USAGE-01,04–06,10–11,13 |
| D52 | ENV-01–04,09,11–18; CORE-25,39; PERSIST-01,19–21; WSL-13,31; SHELL-20; SKILL-01–02; USE-09,21,43; BUILD-19; PKG-19 |
| D53 | PERSIST-02–09,14–17,20,22; PROJ-06,26,31; GIT-21; WSL-48,51; SHELL-21; AGENT-32; USE-44 |
| D54 | WSL-01–05,26–31,57; SHELL-11 |
| D55 | PKG-01–08,11–16,24–26; BUILD-16; VT-09 |

**Coverage gaps:** D1 and D4 (`DECISIONS.md:11,14`) are the only decisions with no direct AC source citation. Neither is deferred. Both have behavioral proxies; D4 has substantially complete harness coverage and needs source tags, not duplicate tests. D2 has only a direct automatic-cleanup prohibition (`projects-git.md:879–891`), not coverage of all non-goals. D5's priority ordering is not itself a measurable performance target. More consequential partial-coverage gaps include D43's managed-terminal autostart prohibition and D34's repository-command prohibition, below.

## Deferred leakage

1. **Repository-controlled commands can be reintroduced through Claude statuslines.** `usage-build.md:32,39,46,78` AC-USE-01–03,07 derives a command from project/local `.claude/settings*.json`, injects it on launch and resume, then executes it via the reporter. This conflicts with D34 (`DECISIONS.md:73`, `PLAN.md:327,730`) even though `PLAN.md:902` describes that chain. Restrict execution to trusted user-scoped commands and add a repository-file sentinel case. Preserve D48 chaining for user configuration.

No positive criterion otherwise requires a deferred or rejected feature. The explicit `.zookeepr.toml`, setup script and `.worktreeinclude` fixtures in AC-WTREE-17 (`projects-git.md:779–797`) are **negative** tests. The same applies to AC-PROJ-22, AC-TREE-19, AC-MODAL-25, AC-KEY-02–03, AC-TREE-10 and AC-AGENT-16. `APPROVALS.toml` in `ui/TEST-PLAN.md:390–398` is golden-image governance, not repository setup approval. The bare `origin.git` fixture (`projects-git.md:10`) is a remote, not a bare-project layout. No AC requires `PendingSetup`, `ZOOKEEPR_PORT`, navigation history, saved screens, scrollback search, clickable URLs, hook fallbacks, a generic exec RPC, holder processes or live handover.

## Test feasibility

2. **The isolation sentinel cannot prove absence of reads.** AC-ENV-11–12 (`core.md:256–257`) fingerprints names, contents and mtimes, then claims to prove no discovery reads. Read-only access need not change any fingerprint. Instrument file opens or use an injected filesystem audit alongside the existing write check.

3. **The launcher suppresses its own test controls.** AC-CORE-24–25 (`core.md:69–70`) permits no test variables; `PLAN.md:241–242` applies the same allowlist on both Unix launch paths. AC-CORE-12,21, AC-PROTO-34–35 (`core.md:47,61,169,175`) depend on daemon-side test variables. The git shim and fake harnesses also need controlled PATH and variables (`projects-git.md:11`, `agents-cli.md:15`). Provide a test-build-only explicit bootstrap channel or launch the controlled daemon directly; retain a separate production allowlist test.

4. **Real-home paths bypass or contradict isolated execution.** AC-WSL-16–17 (`terminal-wsl.md:604–612`) and AC-SEC-04 (`usage-build.md:525–530`) bind or inspect `%LOCALAPPDATA%` despite isolated mode resolving `<h>/run`. AC-ENV-07 and AC-SEC-02 (`core.md:252`, `usage-build.md:502–510`) similarly expect XDG fallback despite `<h>/run` taking precedence. Test platform-default resolution with injected facts and perform real binds/ACL checks under the temporary root. AC-AGENT-39 (`agents-cli.md:73`) should explicitly use a recorder named `codex.exe`, not a real harness, per `ROADMAP.md:15`.

5. **The CLI cannot accept the oversized test argument.** AC-CLI-23 (`agents-cli.md:160`) sends a 1 MiB + 1 byte positional argument. Linux's per-argument limit and Windows's command-line limit prevent this reaching the daemon. Test the oversized payload over `terminal.send` as AC-PTY-31 already does (`terminal-wsl.md:241–246`); test CLI error mapping with a controlled rejected request.

6. **The metadata immutability test performs git mutations itself.** AC-PROJ-24 (`projects-git.md:248–255`) runs AC-PROJ-22 (`:234–235`), creating worktrees and branches, but requires `.git` and its config to remain byte-identical. G11 explicitly writes branch metadata (`PLAN.md:688`). Create all fixture worktrees before hashing and exercise only metadata edits afterward.

7. **The publication failure invariant is impossible after replacement.** AC-PERSIST-04 (`core.md:198`) demands unchanged primary bytes on every failure, while AC-PERSIST-02,03,05 (`:196–199`) allow a post-rename directory-fsync failure and Windows partial replacement. Split pre-publication failures from post-publication failures; require old-or-new complete recovery after the commit point (`PLAN.md:1100–1103`).

8. **Fixed long-running subprocess sleeps violate the literal no-long-sleep rule.** AC-PTY-09,10,12–15 (`terminal-wsl.md:84,91,105,112,119,126`), AC-RESUME-10 and AC-CLI-25 (`agents-cli.md:107,162`), AC-WTREE-21 (`projects-git.md:836`) use `sleep 1` through `sleep 1000`. These are mostly child workloads, not test synchronization. Replace them with a blocking helper controlled by a pipe/signal, or explicitly exempt non-synchronizing child workloads. Manual WSL waits and measurement windows are not fixed automated sleeps.

9. **The real-clock timeout scenarios cannot exercise their claimed paths.** AC-WTREE-27 (`projects-git.md:906–907`) holds G14 beyond 760 s although G14 has a 600 s hard timeout (`PLAN.md:691`). AC-USE-37 (`usage-build.md:393–398`) uses a 50 ms HTTP timeout and 300 ms CLI deadline while requiring a CLI-first timeout. Inject a delay after provider/git completion, or make the CLI deadline shorter in the timeout-specific subcase.

10. **The release feature check uses an invalid Cargo command.** AC-BUILD-19 (`usage-build.md:818`) calls `cargo tree … --release`; `cargo tree` has no release-profile switch. Inspect the resolved feature graph with the release build's target and feature flags, and retain the release binary checks of AC-ENV-18 (`core.md:263`).

11. **The UI fixture template is invalid TOML.** `ui/FIXTURES.md:55–60` places assignments on table-header lines and multiple assignments on one line. `tomllib` rejects the example at block line 5, column 11. Put each table header and assignment on a separate line; validate the example as well as the two successfully parsed base model blocks.

12. **The harness cannot obtain the painted text demanded by unit tests.** `ui/ACCEPTANCE.md:16,150–155,527–536` AC-TYPE-01–06 and AC-COPY-01–10 require painted text, fonts, weights and roles. `ui/TEST-PLAN.md:176–186,263` has neither a text-run member in `Shot` nor rendering in `unit`. Add an instrumented text-run capture and rendering test method, or separately assert pure view-model runs and actual shaped output.

13. **The text-colour probe cannot distinguish neutral tokens.** `ui/TEST-PLAN.md:283–286` claims black-to-muted, black-to-fg and black-to-fg_strong have different RGB lines. All are collinear. A fully covered `#d0d0d0` pixel fits `#f0f0f0` at alpha ≈0.867, above `text_min_coverage=0.6` (`ui-spec.toml:497–498`). AC-RAIL-04–06, AC-TABS-04 and AC-PANEL-08 can therefore pass the wrong colour. Assert the paint token and compare against a known glyph coverage mask.

14. **No-shadow scans compare unrelated underlying pixels.** AC-TOK-09 (`ui/ACCEPTANCE.md:137`) compares a uniform 8 px band to pixels 16 px away; `ui/TEST-PLAN.md:304` uses a 12 px ring equal to scrim/background. Text and hairlines behind an overlay need not be uniform. Compare the same coordinates against a matched base render, applying only the specified scrim.

15. **Real-system performance cannot pass the UI harness budget.** AC-PERF-05–07,09–11 (`ui/ACCEPTANCE.md:515–521`) require 180 s measurements, real presentation timing, settled RSS, a workload and software redraw; `ui/TEST-PLAN.md:270,356–362,442` provides simulated counters and a 2 s test/60 s suite limit. Move those checks to the release `just perf`/BUD harness, retaining short deterministic UI counters. AC-PERF-10 also needs `s-gate-grid` rather than the font sampler (`FIXTURES.md:1096–1097`), at a size that accommodates 60 × 15 px rows rather than 800 px.

16. **First-frame and GPU destruction tests do not observe their claims.** AC-TOK-16 and AC-TRAY-01 (`ui/ACCEPTANCE.md:144,420`) use a headless image and a zero-window fake. `ui/TEST-PLAN.md:27,224–231` explicitly renders offscreen without presenting; zero windows does not prove device destruction. Keep those as model/render checks and require the real presentation/resource traces of AC-BUD-04–05 (`usage-build.md:1213–1225`).

17. **The keyboard walk never visits the controls it claims to cover.** AC-A11Y-04–05, AC-MODAL-11 and AC-TREE-17 (`ui/ACCEPTANCE.md:472–473,388,243`) cite `s-keyboard-walk`. Its script (`FIXTURES.md:997`) never opens an Edit modal, presses Tab, reorders, traverses caption buttons or visits swatches. Add those steps and assert element-ID coverage, not just focus after the existing steps.

18. **Several visual fixtures lack the condition under test.** AC-TREE-19,21 (`ui/ACCEPTANCE.md:245,247`) require ungrouped branch families and a collapsed project with blocked agents; `FIXTURES.md:1017` adds neither. AC-STATE-21 (`ui/ACCEPTANCE.md:505`) needs a resumed command but `FIXTURES.md:1022` contains only a Codex tab. AC-PANEL-23 (`ui/ACCEPTANCE.md:213`) needs long/invisible input; `FIXTURES.md:1018` has short clean messages. Add explicit deltas for each case.

19. **Some acceptance predicates are qualitative or tautological.** AC-COPY-07 (`ui/ACCEPTANCE.md:533`) says data “looks real” and excludes unspecified “round placeholder numbers”; AC-PAL-21 (`:352`) says “short”; AC-VT-19 (`terminal-wsl.md:406`) uses an unspecified “documented bound” (`PLAN.md:473` only says bounded). Define exact fixture fields, a maximum length and a numeric OSC byte limit. AC-STAT-06 (`ui/ACCEPTANCE.md:300`) also needs intermediate captures: advancing exactly two 1 s spinner periods cannot detect other animations with the same period.

20. **Manual and unapproved checks are not binary passes.** `ACCEPTANCE.md:24–27` requires all criteria to pass but forbids counting manual checks as passed by the agent. AC-PANEL-30–31, AC-MODAL-32–37 and other goldens are advisory without approval (`ui/TEST-PLAN.md:340–342`). Define separate automated pass, human-pending and advisory statuses; require recorded human evidence before the corresponding release gate. OS-drawn tray/toast visuals are correctly assigned to manual checks, not direct GPUI probes.

## Cross-file conflicts

21. **Managed-terminal autostart is unsafe as specified.** D43 (`DECISIONS.md:92`) forbids autostart when `ZOOKEEPR_SOCKET` is set and includes `ENOENT`. AC-CLI-05 and AC-SEC-07 (`agents-cli.md:137,242`; `usage-build.md:551–556`) only test permission denial; the coverage note incorrectly says no decision covers `ENOENT`. `PLAN.md:212,851` and `ROADMAP.md:97,155` still prescribe general autostart. Add managed missing-socket and refused-socket cases, assert no lock/spawn, exit 3 and the D43 hint, and limit ordinary autostart to unmanaged callers.

22. **Safe worktree removal proceeds with a live terminal.** AC-WTREE-21 (`projects-git.md:836`) explicitly runs G14 at 10 s even if a terminal is still alive. D35 (`DECISIONS.md:74`) requires waiting for exit before removal; `PLAN.md:710–711` bounds the wait. Return `timeout` without G14 when the deadline expires; test that the directory and branch remain intact.

23. **Upgrade UI suppresses the required atomic idle check.** AC-STATE-12 (`ui/ACCEPTANCE.md:496`) says no restart request occurs before activation; AC-UPG-07–08 (`core.md:231–232`) and `PLAN.md:275` require `core.restart {if_idle:true}` even for live terminals, with `busy` possible at zero live terminals. Require the initial guarded call, forbid only unguarded restart before consent, and add a zero-live/pending-work fixture. Align the pending count of 3 with `FIXTURES.md:1057` (7), and make refused-state copy consistent with `PLAN.md:612` and AC-STATE-13.

24. **Protocol compatibility and nested-group rejection disagree.** AC-PROTO-13 (`core.md:133`) and `PLAN.md:363` ignore unknown fields. AC-PROJ-19 (`projects-git.md:204`) requires `bad_request` because `parent` is unknown. Reserve and explicitly reject `parent` as an unsupported semantic parameter while preserving general additive tolerance, or assert it is ignored and no nesting occurs.

25. **The canonical error list cannot satisfy the group tests.** AC-CLI-02 and AC-PROTO-06 (`agents-cli.md:134`, `core.md:126`) require every emitted error to be listed in `PLAN.md:851`. `group_not_found` is absent there but required by `PLAN.md:818,820–821`, AC-PROJ-19–21 (`projects-git.md:204,214,228`) and AC-CLI-20. Add it to the canonical list. Also specify whether the keeper-only `already` refusal (AC-WSL-40, `terminal-wsl.md:780–781`) is a separate handshake-code namespace.

26. **Ambiguous project-name fixture is unreachable.** AC-CLI-13 (`agents-cli.md:145`) requires two projects named `app`; AC-PROJ-07 (`projects-git.md:91`) and `PLAN.md:635` guarantee unique names. Use two equal aliases if selectors explicitly support them, or test ambiguity on a genuinely non-unique selector; retain the unique-name invariant.

27. **Reconnect timing demands six attempts in fewer than 60 seconds.** AC-CORE-22 (`core.md:62`), `PLAN.md:222` and `ROADMAP.md:97` give delays 0/1/2/5/10/30 s and a limit of five attempts per 60 s. With immediate failures the sixth would occur at 48 s. Specify that the rolling cap takes precedence and assert actual attempt times 0,1,3,8,18,60 s.

28. **Usage backoff and auth hold conflict.** AC-USE-29 (`usage-build.md:314`) requires seven consecutive automated failures; AC-USE-35 (`:374`) stops automatic sends after any three failures on the same token fingerprint. Define strikes as authentication-class failures only, test transient network/server failures through the full backoff sequence, and state actual 401 versus three-strike behavior in `ROADMAP.md:293`.

29. **The token-leak test forbids its own fixture transport's writes.** AC-USE-23 (`usage-build.md:257`) forbids writes outside `<h>/state` and `<h>/run`, but the transport (`:14`) appends requests to `<h>/test/http-requests.jsonl`. Exclude only the explicitly owned fixture log from the filesystem assertion, and keep production files in the token scan.

30. **Reporter stamp and manual throttle contracts differ.** AC-USE-09 and AC-ENV-01 (`usage-build.md:95–102`; `core.md:246`) correctly use `<h>/run/sl-…`, consistent with `PLAN.md:964`, but `PLAN.md:902` says `<state>/run`. AC-USE-30,32 (`usage-build.md:322–347`) use `throttled:[{provider,until_ms,reason}]`, matching `PLAN.md:838`; `PLAN.md:920` names `throttled_until`. Reference the resolved run directory and the command-table response shape throughout.

31. **Claude resume assertions become mutually exclusive at M4.** AC-RESUME-01,05,23 (`agents-cli.md:98,102,120`) require exact `claude --resume U` argv. AC-USE-03 (`usage-build.md:45–46`) and `PLAN.md:780,902` add `--settings` on every default resume. Disable injection explicitly in the core resume fixtures as AC-AGENT-22 already does, and test the enabled case in USE-03.

32. **The Windows release manifest omits required icons.** AC-PKG-01 (`usage-build.md:836–850`) allows only `icons\zookeepr-toast.png` and forbids additional files; D55 (`DECISIONS.md:119`) requires the app ICO and tray icons too. Enumerate those assets, align `PLAN.md:1157` and `ROADMAP.md:346`, and test the same raster sizes as AC-TRAY-11 (`ui-spec.toml:319–320`).

33. **Toast identity and payload have competing specifications.** AC-PKG-10 (`usage-build.md:935`) mandates `appLogoOverride` and Linux `image-data`; D28a (`DECISIONS.md:58`) permits a verified Windows `IconUri` first and specifies Linux `app_icon`. AC-NOTIF-14 (`agents-cli.md:223`) requires a harness/tab title, while AC-TRAY-17 (`ui/ACCEPTANCE.md:436`) and `ui-spec.toml:652–653` use the worktree as title and harness in attribution. Preserve D28a's conditional path, assert the selected platform route and standardize the payload on the explicit UI template.

34. **The notification timeline violates the rate limiter and transition rules.** AC-TRAY-13–14 (`ui/ACCEPTANCE.md:432–433`) and AC-NOTIF-05–06 (`agents-cli.md:214–215`) prohibit duplicate blocked notifications and two toasts within five seconds for one terminal. `FIXTURES.md:1024` permits a repeated blocked state at +6.5 s and both done +8 s and blocked +9 s for `t_herdr_omp`; it also omits the error/BEL cases promised at `ui/ACCEPTANCE.md:117`. Insert an actual working transition before +6.5 s, suppress the +9 s toast or move it past +13 s, and add the missing cases.

35. **Several shared UI hit tests contradict their own tokens.** AC-TOK-07 (`ui/ACCEPTANCE.md:135`) requires solid rounded-device-width hairlines while `TEST-PLAN.md:281,550` permits blended ones; at scale 1.5 a solid 2 px line exceeds the allowed summed coverage of 1.8. AC-TOK-08 (`:136`) requires every button border `line_strong` while AC-MODAL-28 (`:405`) requires focused Cancel `fg_strong`. AC-TYPE-02 (`:151`) permits only 11/12/13/15 px while the blocked UI-font glyph is explicitly 14 px (`ui-spec.toml:85–88,331`). Choose one snapping rule, exempt focused borders, and classify the blocked glyph outside normal text sizes.

36. **Chrome scanning rejects valid renders.** AC-TOK-01–04 (`ui/ACCEPTANCE.md:129–132`) omits the full colour-picker swatch row and forbids flat 8×8 colour regions, yet AC-MODAL-08 requires eight 14 px dots (`ui-spec.toml:111–119,258`). AC-TOK-02 also rejects valid scrim-dimmed neutrals: 40% of `#1c1c1c` is approximately `#0b0b0b`, within ±1 of forbidden `#0c0c0c` (`ui-spec.toml:17,32,45,496`). Mask swatches, prioritize documented valid blends, and restrict forbidden-value checks to unblended fills.

37. **Focus restoration has three incompatible targets.** AC-TERM-08 (`ui/ACCEPTANCE.md:286`) always sends focus to the terminal, AC-KEY-07 and AC-PAL-11 (`:456,342`) restore the prior element, and AC-USAGE-09 (`:322`) restores the trigger. Specify cancellation restores the invoker, successful navigation focuses its destination, and popover dismissal restores its trigger. Add nonterminal invoker cases.

38. **Fixture data disagrees with named scenarios.** `ui/ACCEPTANCE.md:79–80,86–87,91,108` versus `FIXTURES.md:1018–1019,1037,1039,1042,1080`: five versus four attention entries (AC-PANEL-20–21), no working agents versus working agents, 200% zoom versus one step (AC-A11Y-09), 14 tabs versus 18 (AC-TABS-11), exit 2 versus 1 (AC-STATE-16), and `p_zookeepr`/clay versus `p_dotfiles`/sage (AC-TREE-09). Make the fixture the single source and derive scenario summaries and expectations from it. Also correct native Claude's expected 12% (`FIXTURES.md:1049`): its windows are 12% and 18% (`:427–428`), so AC-RAIL-08–09 and AC-USE-41 require 18%.

39. **Remaining authoritative names and values need a clean cutover.** AC-PROJ-28 (`projects-git.md:39,295`) still calls the order method undecided although `PLAN.md:415` names `worktree.update`; use that literal. AC-ENV-08 (`core.md:253`) and `ROADMAP.md:93` correctly enforce 106 payload bytes plus NUL; make `PLAN.md:972` explicit. AC-PERSIST-12 (`core.md:206`) permits the `GetTickCount64` approach in `PLAN.md:285` that `ROADMAP.md:99` prohibits; adopt the stable boot identifier. Remove stale conflict notes about quarantine (`core.md:288` vs `ROADMAP.md:95`), base refs (`projects-git.md:25` vs `ROADMAP.md:175`), and blocked waits (`agents-cli.md:236` vs `ROADMAP.md:228`). The actual criteria already agree on those three.

## Milestone sanity

The following are real feature dependencies, not merely references to later rechecks or release checklists.

| Assigned too early | ACs and evidence | Earliest executable scope / fix |
|---|---|---|
| M0 → M1 | AC-VT-02 (`terminal-wsl.md:282–287`) requires the safe production wrapper; AC-LIC-06 (`usage-build.md:1140–1145`) checks embedded app font statics | M0.S1 raw FFI and M0.B9 source hashes can remain; production wrapper and embedded checks belong to M1.T1/U1 (`ROADMAP.md:65,106,129`). |
| M1 → M2 | AC-PROTO-41 (`core.md:186`) runs `env list`; AC-PERSIST-01,20 (`:195,214`) require environment caches or full per-env selection; AC-RAIL-14, AC-STATE-02,06 (`ui/ACCEPTANCE.md:182,486,490`) require persisted selection, completion and cached trees | M2.C1/D2/U2 (`ROADMAP.md:186,207,212`). Retain the M1 flat-project and connection checks only. |
| M1 → M3 | AC-CORE-03,04,06,15,41; AC-PROTO-08,37,40; AC-PERSIST-14; AC-UPG-05; AC-ENV-09,13,16 (`core.md:33–36,50,101,128,182,185,208,229,254,258,261`); AC-SEC-02,06,07 and AC-BUD-14 (`usage-build.md:508,544,552,1283–1288`) | `status`, `terminal` and `agent wait` CLI verbs land in M3.C1–C3 (`ROADMAP.md:262–264`). Use `project list`, `core status` and wire methods for M1, following `terminal-wsl.md:11`; keep actual CLI and latency assertions at M3. |
| M1/M2 → M3 | AC-CLI-03,07,12–13,18–20 (`agents-cli.md:135,139,144–145,155–157`); AC-PROJ-10, AC-WTREE-15,17,21 (`projects-git.md:121–126,762–767,788–798,835–840`); AC-CORE-45 (`core.md:105`); AC-WSL-39 (`terminal-wsl.md:772–777`) | Status, selectors, active-agent guards, resume, real agent launch and D42 boot policy require M3.A1/A8/A12/A13/C1–C3 (`ROADMAP.md:234,241,245–246,262–264`). Split the wire/folder cases from those later clauses. |
| M1/M2 → M3 UI | AC-RAIL-15, AC-TABS-13,15, AC-PAL-04,13, AC-KEY-06, AC-MODAL-30, AC-STATE-20, AC-COPY-08 (`ui/ACCEPTANCE.md:183,267,269,335,344,407,455,504,534`) | M1.U13 supplies a shell-only chooser; harness chooser/confirmation, safe mode and Go to session land in M3.U4/U5/U7/U11 (`ROADMAP.md:141–142,251,255–258`). Gate those cases at M3. |
| M1–M3 → M4 | AC-CORE-07 and AC-ENV-11 (`core.md:37,256`); AC-CLI-15 (`agents-cli.md:147`); AC-SEC-08 (`usage-build.md:558–566`); AC-RAIL-13,16, AC-TYPE-05, AC-KEY-07, AC-STAT-06, AC-COPY-09 (`ui/ACCEPTANCE.md:154,181,184,300,456,535`) | Reporter and usage CLI are M4.Q10/C1; usage values/popovers are M4.U2/U6 (`ROADMAP.md:297,304–308,312`). Split checks by feature rather than enforcing all named scenarios from the first milestone. |
| M1 → M4 generic UI scans | AC-TOK-01–04,08–12,15, AC-TYPE-01–03, AC-COPY-01–07,10–11, AC-KEY-14 (`ui/ACCEPTANCE.md:129–143,150–152,463,527–537`) include M2 Edit, M3 session/agent and M4 usage mockups | Introduce per-scenario availability metadata. Run each generic rule against all scenarios available at that milestone, expanding coverage as surfaces land. |
| M1/M3 → M5 | AC-TRAY-05 (`ui/ACCEPTANCE.md:424`) covers shipped icon assets, installer and README; AC-NOTIF-18 (`agents-cli.md:227`) requires `install.ps1`; AC-STATE-20 (`ui/ACCEPTANCE.md:504`) uses the production pending-upgrade scenario | Keep model/SVG and dev-shortcut tests early. Installed-path, generated assets and upgrade-state cases require M5.B2/B5/D1 (`ROADMAP.md:332,347,350–354`). |

## Verdict

**Not ready as a self-validation gate:** the 970 definitions are unique and correctly owned, but several cannot pass together or observe what they claim.  
**Highest priority:** enforce D43 and D34, preserve D35 removal safety, and reconcile upgrade, isolation and protocol contracts before implementation.  
**Then:** synchronize UI fixtures and methods, split milestone-dependent assertions, and distinguish automated passes from pending human or golden approval.