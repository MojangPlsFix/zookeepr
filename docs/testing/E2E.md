# zookeepr — End-to-end and complex integration tests

Status: planning, 2026-12-14. Implements **D18b**. Authority: `docs/DECISIONS.md` → `docs/PLAN.md` → `docs/acceptance/*.md` and `docs/ui/ACCEPTANCE.md` → this file. If this file disagrees with a decision or a criterion, the decision or criterion wins and this file is fixed.

This file covers the tests that cross process boundaries: real daemons, real PTYs, real git, real sockets, the `core connect` bridges, the `zookeepr` CLI running inside managed terminals, the headless `zookeepr-app` window, and on Windows the native + WSL topology. It does not redefine the UI pixel harness (`docs/ui/TEST-PLAN.md`), the performance budgets (`PLAN.md` §Performance budgets, `just perf`) or mutation testing (D18a, `PLAN.md` §Mutation testing). It refers to them where they meet.

Notation: `<h>` is the test's isolated `ZOOKEEPR_HOME`. `<state>`, `<run>` and `<core>` are `<h>/state`, `<h>/run` and `<h>/core`, as in `acceptance/core.md`. "Fake `claude`" means the scripted stand-in from §2.4, never a real harness. Deadlines are limits on event waits, never sleeps.

---

## 1. Test pyramid and tiers

### 1.1 Tiers

| Tier | What belongs here | What never belongs here | Build | Runtime budget |
|---|---|---|---|---|
| **unit** (with **integration-fast**) | Deciding code with an injected `Clock` and fakes (`HttpTransport`, `Runner`, recording IO): state machines, start classification, crash window, retry and backoff, status and completion generations, porcelain parsers, layout and socket resolution, usage scheduling, CLI envelope mapping, app view-models. **Integration-fast** targets named `fast_*` test one crate in memory: codec property tests, envelope fixtures, store publication against a temp dir. | Spawning any process, binding a socket, opening a PTY, running git, the `test-hooks` or `ui-test` features | default features | Whole tier ≤ 60 s test time (target 15 s, AC-BUILD-26); one test ≤ 1 s |
| **int** (integration) | One subsystem against real dependencies: a real `zookeepr core serve` process in `<h>`, real PTYs, real git in temp repos, real Unix/AF_UNIX sockets, the real `core connect` bridge, fake harnesses (§2.4), the fake interop launcher, the fixture HTTP transport. Driven at the wire level (`TestApp`) or through the `Cli`. No `zookeepr-app` process, except the app-side suites INT-02 (S2) and INT-15, which use `AppDriver` against one daemon. | Whole user journeys across app + daemons + CLI; pixel assertions | `test-hooks` | One test ≤ 10 s (nextest `slow-timeout = 5 s`, terminated at 20 s). PR scale: ≤ 4 min wall |
| **e2e** | Whole user journeys across process boundaries (§3): `zookeepr-app` through `AppDriver` (§2.6), one daemon per environment, the `core connect` bridges, the CLI called from inside managed terminals, fake harnesses, and on Windows the native + WSL topology. Crash, restart, upgrade, close/reopen, reboot simulation. | Exhaustive input matrices (they belong in unit/int); pixel goldens (UI suite) | `test-hooks`, app with `ui-test` + `test-hooks` | One journey ≤ 30 s target, 90 s hard (PR); ≤ 300 s nightly; WSL soak journeys ≤ 600 s. PR scale: ≤ 4 min wall |
| **manual** | What automation cannot reach: real harnesses (they cost money), real sandboxes, real reboots, real WSL idle timeouts as evidence of record, launch from Explorer / Windows Terminal / VS Code, IME, keypress→photon, real desktops and taskbars. Evidence is recorded in `docs/checklists/release-evidence.md` (created by M5). | Anything an automated test can observe | release build | Per release (M5.X3, M5.X4) |

Two neighbours are referenced, not redefined: the **ui** suite (`docs/ui/TEST-PLAN.md`; FakeCore, no real daemon, ≤ 120 s) and the **perf** harness (`just perf`, `just perf-win`; release builds, real clocks, `#[ignore]` in `cargo test`).

**Placement rule.** A test lives in the lowest tier that can observe the failure. An e2e failure that reveals a logic bug gets a unit or integration-fast regression test in the same fix, so mutation testing (D18a) sees it. A journey asserts a few decisive observations per step and leaves exhaustive cases to the lower tiers; it cites the AC ids it exercises (§7) so the lower-tier test and the journey back each other up.

**Scale knob.** The same int and e2e tests run at two scales, selected by `ZOOKEEPR_TEST_SCALE`:
- `pr` (default): property tests 256 cases, storms of 50, a 10 MB flood, single crash loops.
- `nightly`: property tests 100 000 cases, storms of 1 000, a 100 MB flood, repeated loops, the full git and shell matrices.

A test reads its iteration counts only from `testkit::scale()`, never from literals.

### 1.2 Where each tier runs

| Tier | PR Linux (`ubuntu-24.04`, pinned `ubuntu:22.04` container) | PR Windows (`windows-2025`) | Nightly Linux | Nightly Windows | Nightly Windows + WSL1 (`e2e-wsl`, also PRs that change WSL code) | Release (`release.yml`) |
|---|---|---|---|---|---|---|
| unit + integration-fast | all | all | — (PR covers it) | — | — | via the release builds' test step |
| mutation (D18a) | `mutants-pr` on changed code of the critical modules (M0.B10) | — | — (`mutants-weekly.yml`, 14 shards on Saturdays: the critical modules and a third of the rest; M2.X2) | — | — | `mutation-gate` (M2.X2) |
| int | `pr` scale, all Linux suites | Windows suites at `pr` scale (INT-16, Windows parts of INT-03/05/07) | `nightly` scale, 4 shards, plus `systemd-linux`, `offline-guard`, `git-matrix`, `shell-matrix` | `nightly` scale, all Windows suites | real-WSL legs of INT-13 | — |
| e2e | fast tier: E2E-01 … E2E-12, E2E-14 (10 MB), E2E-15 (pseudo-WSL), E2E-16, E2E-17 (M1 runs only E2E-03, E2E-04 step 1 and E2E-11, see the milestone note below) | fast subset: E2E-03, E2E-04 (one crash), E2E-11, E2E-13 (a, c, e) | full tier, all Linux journeys, 4 shards; `flake-hunt` (fast tier × 5 seeds, M2) | full: every journey with a Windows column, E2E-13 complete | the `wsl` tests of E2E-20 … E2E-23 and the WSL variants of E2E-03, E2E-04, E2E-14, E2E-15 | `e2e-gate`: the tagged commit's nightly results must be green, and a stable tag needs the local WSL2 record (§5.3) |
| manual | — | — | — | — | automated *prechecks* of some manual WSL criteria (§3.3) | M5.X3, M5.X4 checklists |

**WSL2-only steps** (DECISIONS 2026-12-17): GitHub's hosted runners cannot run WSL2, so the `e2e-wsl` job imports its distros as WSL1. The tests that need WSL2 (platform `wsl2`, §2.7: the VM idle shutdown and the D7 keeper across it, `wsl --shutdown` and the `reboot` recovery, systemd, WSLg) run on the user's PC before each release through `just win-e2e-wsl2` (§5.3, §6), which records the result for the commit.

**Milestone note.** M1 ships the testkit (M1.X7), the int suites and three journeys: E2E-03, E2E-04 step 1 and E2E-11. In M1 they drive the daemon at the wire level (`TestApp`, `Cli`), because `AppDriver` is not built yet. M2 adds `AppDriver` (§2.6), `flake-hunt`, the quarantine policy (§5.6) and the `e2e-coverage` / `ui-coverage` lints. The remaining journeys land in the milestone whose features they exercise (the Milestone column of §3.1). Mutation runs always use the fast suites (§5.5); the nightly mutation run, its 90 % gate and the canary arrive with M2.X2.

### 1.3 Runtime budget for the PR fast tier

The PR columns are those of a PR that is ready for review. A draft runs the part `ci/affected.py` picks for its changes, on Windows only for platform code (DECISIONS 2026-12-25 "Development speed").

Push to all required Linux checks green: **≤ 10 min** with a warm cache. `ci/budget.sh` counts the time from the start of the build job, without a job's own wait for a runner: that depends on what else is running, not on the tests.
- `linux` builds once: the workspace with all features (the justfile's `TEST_BUILD`), its binaries and a nextest archive (`cargo nextest archive`). Target ≤ 4 min warm.
- Warm includes `libghostty-vt.a`. Every Linux job restores it from the Actions cache (`.github/actions/vt-lib`, keyed on the source and deps pins, the `vt-lib` recipe, `ci/fetch.sh` and the Zig version) before it builds. rust-cache does not keep the ghostty-vt-sys build script's own Zig build, and that build takes 160 to 270 s per job, up to half of `linux`.
- Then `int-e2e-linux` reuses the archive (the int suites, then the fast e2e tier): ≤ 5 min. `ui-linux` and `mutants-pr` build for themselves beside it.
- Windows PR: ≤ 15 min wall clock (MSVC builds are slower), test time ≤ 6 min. It is required as well (D18b).

A job over budget fails with `budget exceeded` (not a retry). The fix is sharding, moving a check to its lowest tier, or moving a journey to nightly with the user's agreement. Assertions are never removed to save time.

---

## 2. Harness design

### 2.1 Crate `zookeepr-testkit`

A test-only workspace member at `crates/zookeepr-testkit/` (`publish = false`). It is **only ever a `[dev-dependencies]` entry** (of the workspace crates whose tests use it) and is never linked into a release binary.
- **Dependencies.** It depends on `zookeepr-proto` (codec, layout resolution) and `zookeepr-vt` (the `Mirror`). It never depends on the `zookeepr` or `zookeepr-app` crates. It drives their **binaries**, so the tests exercise exactly what ships, and D14's "app never depends on `zookeepr`" boundary is untouched.
- **Boundary check** (added to `just boundary-check`): `cargo tree --workspace -e normal,build -i zookeepr-testkit` prints nothing, and no `[dependencies]` table names it.
- **Binaries.** Cargo does not build a dev-dependency's binaries for another package's tests. `just e2e-build` therefore builds everything the tests run into `target/e2e/bin/`, and the tests find it through `ZOOKEEPR_TEST_BIN_DIR`. A missing binary fails with "run `just e2e-build`", never with a skip:
  - `zookeepr` with `test-hooks`;
  - `zookeepr-app` with `ui-test,test-hooks`;
  - on Windows, the musl `linux/zookeepr` with `test-hooks` (built in WSL, or downloaded from the Linux CI job);
  - the testkit helpers below.
- **No async runtime.** Threads and channels only, like the product (D15). The Linux `FakeSessionBus` uses a blocking D-Bus client. The `tokio` ban (AC-CORE-35) checks normal and build edges and stays green.

```
crates/zookeepr-testkit/
├─ src/
│  ├─ lib.rs            # re-exports, scale(), seed(), wait_for()
│  ├─ instance.rs       # Instance, TestHome, bootstrap.toml, mini install dir, cleanup
│  ├─ daemon.rs         # DaemonHandle: pid+start time, kill9, sigterm, wait_exit, core_status
│  ├─ wire.rs           # TestApp (wire-level app client through `core connect`), event recorder
│  ├─ mirror.rs         # Mirror (zookeepr-vt fed from attach frames), screen_dump comparison
│  ├─ repo.rs           # Repo builder, tree_digest, dirty/lock/conflict helpers
│  ├─ fake.rs           # FakeHarness: install, plan.toml, ctl, launch log
│  ├─ cli.rs            # Cli: unmanaged, managed, in-terminal
│  ├─ app_driver.rs     # AppDriver (M2): spawns zookeepr-app --e2e-control stdio
│  ├─ clock.rs          # Clock: virtual time across daemons and the app
│  ├─ bus.rs            # FakeSessionBus (Linux): private dbus-daemon, fake SNI watcher, fake Notifications
│  ├─ sshd.rs           # Sshd (Linux): a local OpenSSH server run by the test's user, and an `ssh` that knows it
│  ├─ relay.rs          # Relay: a slow, narrow or cut network between two programs of a test
│  ├─ journey.rs        # Journey runner: steps, AC tags, timeline
│  ├─ artifacts.rs      # collection on failure
│  ├─ procs.rs          # process registry, subreaper / job objects, leak check
│  └─ wsl.rs            # WslHost: distro control, instance roots, wsl.exe helpers (Windows only)
├─ src/bin/
│  ├─ zk-fake-harness.rs   # installed as claude, codex, pi, omp (+ .exe, .cmd shims on Windows)
│  ├─ zk-test-block.rs     # blocking child workload (§2.9)
│  ├─ zk-test-serve.rs     # the busy dev server of the Windows matrix (§2.9)
│  ├─ zk-probe.rs          # raw-mode DA1/DSR/OSC 7501;? probe (from M0.S4)
│  ├─ zk-emit.rs           # deterministic output generator (lines, split corpus, ANSI mix, hold points)
│  └─ git-shim.rs          # the git recorder from projects-git.md conventions
├─ tests/
│  ├─ e2e_journeys.rs      # E2E-01 … E2E-17, one module per journey
│  ├─ e2e_windows.rs       # E2E-13 (cfg windows)
│  ├─ e2e_wsl.rs           # E2E-20 … E2E-23 (cfg windows, needs ZOOKEEPR_TEST_WSL_DISTRO)
│  └─ int_storms.rs        # INT-02 S2 (needs AppDriver, M2)
└─ QUARANTINE.toml         # int + e2e quarantine (§5.6, M2); the UI suite keeps its own
```

The helpers that the acceptance files place under `crates/zookeepr/tests/support/`, `tests/common/`, `tests/bin/zk-test-block.rs`, `examples/git_shim.rs` and `tests/support/fake_harness.rs` live here instead. The AC *Test* fields in `docs/acceptance/*.md` already point here (re-pointing is done). The names used in criterion statements are kept: `TestHome`, `TestApp` (also called FAKEAPP), `Mirror`, `zk-test-block`, `zk-probe`, `git_shim`, `tree_digest`.

### 2.2 `Instance` — one isolated installation

```rust
let inst = Instance::builder()
    .virtual_clock()                      // §2.8
    .fake_harnesses(&["claude", "codex", "pi", "omp"])  // §2.4, on the daemon's PATH via bootstrap
    .git_shim()                           // PATH gets git-shim first, ZOOKEEPR_TEST_REAL_GIT = real git
    .http_fixture("usage-basic.json")     // <h>/test/http.json
    .build();                             // creates <h>, writes <h>/test/bootstrap.toml, nothing started
let audit = FsAudit::install(&inst);      // strace fs audit of every zookeepr process (below)
```

- **Fs audit (`FsAudit`, Linux).** Proves absence of reads, which fingerprints cannot (AC-ENV-11, AC-ENV-19), without product instrumentation. `FsAudit::install(&inst)` moves `<h>/install/zookeepr` to `zookeepr.real` behind a wrapper that runs it under `strace -f -ff -D -s 0 -e trace=%file,%desc`, so every CLI call, bridge (`TestApp`, the app's) and the daemons they start log one file per process under `<h>/test/fs-audit/`; `wrap` puts another binary (a WSL-style deployed copy) behind the same wrapper. `assert_clean(forbidden, allow)` waits for every traced process to exit and fails on any path under a forbidden root (fake HOME, `$XDG_RUNTIME_DIR`, …) that the `Allow` list (instance roots and their ancestors, exact paths such as `$XDG_RUNTIME_DIR/systemd/private`) does not cover. Lines after a process `exec`s a non-`zookeepr` program (a terminal's login shell reading its rc files) are the user's and not audited. `strace` is required (`ci/images/linux/packages.txt`); without it the audit fails, never skips.
- **Layout.** `<h>` is short: `/tmp/zk/<8 hex>` on Linux, `C:\zkt\<8 hex>` on Windows, because the socket path is capped at 106 bytes (AC-ENV-08, AC-WSL-16). A test that needs spaces or non-ASCII (AC-ENV-16, AC-ENV-09) asks for it with `.home_name("zk home/тест-🦒")`. Under `<h>`:
  - `state/`, `run/`, `core/` (the product's instance layout);
  - `home/`: the fake `HOME`/`USERPROFILE`, with sentinel `.claude`, `.agents`, `.codex`, `.config`, `.local` that are fingerprinted and read-only (AC-ENV-11);
  - `install/`: a mini install dir shaped like the release archive (`zookeepr`, `zookeepr-app`, `conpty\`, `ghostty-vt.dll` if used, `linux/zookeepr`). It holds copies on Windows (exe locks) and hard links on Linux. The real launcher copies from here into `core/<ver>-<hash8>/`, so the versioned-copy path is the production one (AC-UPG-01…03);
  - `fakebin/`, `fake/`, `src/` (repos), `providers/` (credential fixtures with the sentinel token), `autostart/` (isolated autostart root), `skills/`, `test/` (`bootstrap.toml`, `http.json`, `clock.json`, `boot_id`, logs), `artifacts/`.
- **Daemon start, two routes, both from the conventions in `acceptance/core.md`:**
  - **Autostart** (the default): the first unmanaged `Cli` call or `TestApp`/`AppDriver` connect runs the real launcher, which passes its allowlist plus exactly the entries of `<h>/test/bootstrap.toml` (AC-CORE-47).
  - **Direct**: `inst.start_daemon_direct(opts)` runs `zookeepr core serve` under the harness with the variables set. It is used for old-build and old-protocol daemons (E2E-06) and for the systemd/setsid detach tests that need explicit control.

  A daemon-side `ZOOKEEPR_TEST_*` hook (§2.10) reaches a daemon only by one of these two routes, never through the test's ambient environment. The testkit's own knobs (`ZOOKEEPR_TEST_SCALE`, `_SEED`, `_CAPS`, `_KEEP_ARTIFACTS`, `_BIN_DIR`, `_WSL_DISTRO`, `_ALLOW_WSL_SHUTDOWN`) are read only by the testkit and are never passed to a daemon. The idle-exit rule needs no hook: the virtual clock (§2.8) shortens it.
- **Handles.** `inst.daemon()` returns `DaemonHandle {pid, start_time, build, proto, env}` read from `core.status`. A daemon is identified by pid **and** process start time, so pid reuse is never mistaken for survival. Methods: `kill9()`, `sigterm()` (Linux), `terminate()` (Windows `TerminateProcess`), `wait_exit(deadline)`, `core_status()`, `screen_dump(t)` (wire `test.screen_dump`), `workspace_json()`, `core_json()`, `log()`.
- **Second instance.** `Instance::builder().env_id("wsl:Fake")` gives a second daemon with a different `ZOOKEEPR_ENV` and the fake interop launcher. The app can show it as a pseudo-WSL environment on Linux (E2E-15, §2.10).

### 2.3 `Repo` — git fixture builder

The `repo` fixture of `acceptance/projects-git.md`, generalised:

```rust
let repo = Repo::builder(&inst)
    .origin("app", |o| o.commits("main", 2).branch("hotfix/login-fix", 1))  // bare <h>/src/origin/app.git, origin/HEAD → main
    .clone("app")                                     // <h>/src/app
    .local_branch("feat/local", "main", 1)            // only in the clone
    .linked_elsewhere("feat/y", "<h>/elsewhere/y")    // plain `git worktree add`, outside app.worktrees/
    .build();
repo.push_upstream_commit("main");                    // origin moves, the clone has not fetched
repo.make_dirty(&wt, Dirty { staged: 1, unstaged: 1, untracked: 1, conflicted: 1 });
repo.lock(&wt, "usb");
let before = repo.tree_digest(&wt);                   // SHA-256 over paths, modes, contents, .git included
```

- **Isolation.** `GIT_CONFIG_GLOBAL=<h>/gitconfig` (with `init.defaultBranch=main`, user name and email) and `GIT_CONFIG_NOSYSTEM=1`, both for the test and, through bootstrap, for the daemon's git.
- **Stable SHAs.** Fixed `GIT_AUTHOR_DATE`/`GIT_COMMITTER_DATE` and identities, so commit SHAs and ages are the same on every run.
- **Speed.** A template repo is built once per test process and copied with `cp -a` per test (< 50 ms).
- **Git version.** The fixture records which `git --version` built it. The git matrix (INT-06) runs the same builders under each pinned git.

### 2.4 `FakeHarness` — scripted claude / codex / pi / omp

One Rust binary, `zk-fake-harness`, installed into `<h>/fakebin/` under the harness names: `claude`, `codex`, `pi`, `omp`. On Windows it is installed as `claude.exe`, `codex.exe` and `node.exe`, plus generated npm-style `.cmd` shims for AGENT-36…39. `argv[0]` decides which harness it plays (for `node.exe`, the npm entry point it is given). `FakeHarness::install` installs `pi` and `omp` on Windows as such shims. It replaces the POSIX-sh fakes of `acceptance/agents-cli.md` with the same observable contract (the `fake.log` record and the `emit`/`probe`/`exit`/`signal` control commands), so one implementation also works on Windows.

**On start** it appends one JSON line to `<h>/fake.log`:
```json
{"name":"claude","argv":[…],"cwd":"…","pid":…,"ppid":…,"start_time":…,"env":{"PATH":…,"FOO":…,"ZOOKEEPR_TERMINAL_ID":…,"ZOOKEEPR_SOCKET":…,"ZOOKEEPR_ENV":…,"ZOOKEEPR_BIN_DIR":…},"stdin_bytes_first_50ms":0,"script":"claude-turn.zkfake"}
```
It finds `<h>` from its own executable path (`<h>/fakebin/…`), because the terminal environment carries no `ZOOKEEPR_HOME` (D22). The record also carries `mode` (`new`, `resume`, `continue`, `open`, `help`, `version`), `session` (given, or the one `--continue`/`codex resume --last` picks: the newest of that harness in that cwd), `prompt` (the first positional) and, for `node <entry>`, `node_entry`. `--version` prints the minimum version of research/agents.md §5 in the harness's own shape, or `[<harness>] version` from the plan; `--help` and `--version` run no script. A resume of a missing session or a `--continue` with none exits 1 before any script, as the real harness does.

**Script selection.** `<h>/fake/plan.toml` maps launches to scripts. The first unconsumed matching entry wins, so the order of launches decides the scripts deterministically:
```toml
[[launch]]
harness = "claude"
argv = ["--session-id", "*", "**"]    # glob per element; ** = the rest
script = "claude-turn.zkfake"
times = 1
[[launch]]
harness = "claude"
argv = ["--resume", "*"]
script = "resume-idle.zkfake"
[codex]
help_lists_no_daemon = true           # what `codex --help` prints (AC-AGENT-24/25)
[default]
script = "idle.zkfake"                # log, then block on ctl until EOF or a signal
```

**Script language** (`.zkfake`; one command per line; `#` comments):

| Command | Effect |
|---|---|
| `emit 7501 state=<s> app=<a> [msg="…"] [id=<child>]` | writes `ESC ] 7501 ; …  ESC \` (msg base64-encoded per the spec) |
| `emit 7577 <uuid>` | writes the authenticated Codex saved-chat registration in the recorded fixture form (AC-AGENT-40): `<h>/fake/7577.fixture` with `{uuid}`, `{uuid64}` (its base64), `{pid}`, `{time}` filled in and `{mac}` signed with the pane's `OSC7577_TOKEN` (no token: nothing is written, as with Codex); only sensible in a `codex` launch |
| `emit 133 A\|B\|C\|D[;code]`, `emit 7 <path>`, `emit 2 <title>`, `emit 9 <text>`, `emit raw <escaped bytes>` | other OSC sequences and raw bytes |
| `print <text>` / `lines <n>` | plain output; `lines` prints `1`…`n` |
| `flood <bytes> <seed>` | the deterministic ANSI mix that `zk-emit` produces |
| `probe` | sends `OSC 7501;?`, blocks for exactly one reply, logs it (AC-AGENT-18) |
| `session create` / `session require` | creates `<h>/fake/sessions/<id>`, or exits 1 with `no such session` if it is missing (so a wrong `--resume` id fails like the real harness) |
| `session hook [<id>] [<source>]` | creates the session `<id>` (else this launch's), then runs the session hook zookeepr installed for this harness the way the harness does: Claude Code's `settings.json` and Codex's `hooks.json` (`$CLAUDE_CONFIG_DIR`/`$CODEX_HOME`, else `<h>/providers/<harness>`; Codex only when `config.toml` trusts it) `SessionStart` handlers whose matcher takes `<source>` (default `startup`), with the hook JSON (`session_id`, `transcript_path` = `<h>/fake/sessions/<id>`, `source`) on stdin; omp and Pi: what the installed extension runs; OpenCode: what the installed plugin runs; Copilot: the command in its own file of hooks, with the source `new` for a new session. Each run is logged to `<h>/fake/hooks.jsonl` (AC-RESUME-27) |
| `wait ctl [label]` | blocks until the test sends `next` on the control channel |
| `wait input <bytes>` | raw mode; blocks until these bytes arrive on stdin |
| `wait signal <SIG>` | blocks until the signal arrives (Windows: the console event standing in for it, `INT` = Ctrl+C, `TERM`/`HUP` = console close) |
| `cli <args…>` | runs `zookeepr <args>` found on `PATH` **inside the PTY**, as an agent would. Appends `{argv, exit, stdout, stderr, ms}` to `<h>/fake/<pid>.cli.jsonl` |
| `version <x.y.z>` | `<harness> --version` reports it from now on (a fake updater: a `[[launch]]` with `argv = ["update"]`) |
| `spawn-child [--setsid] [--ignore-hup] zk-test-block <pipe>` | starts a descendant for tree-kill and escape tests |
| `exit <code>` / `kill-self <SIG>` | ends the run |

**Control channel.** A FIFO `<h>/fake/<pid>.ctl` on Unix, a named pipe `\\.\pipe\zk-fake-<instance8>-<pid>` on Windows. The test side is `FakeHarness::ctl(pid)` with `next()`, `send("emit …")` (an ad-hoc command) and `close()`. `fake.launches()` parses `fake.log`; `fake.cli_calls(pid)` parses the CLI log.

**Session ids.** zookeepr generates them (D40). The fake only checks and records them: `claude --session-id U` runs `session create U`; `claude --resume U` runs `session require U`; `pi`/`omp --session-id` open or create. For Codex the id comes only from `emit 7577`.

### 2.5 `Cli` — the real binary with a managed-terminal environment

```rust
Cli::new(&inst).args(["project", "add", repo.path()]).run()        // unmanaged: ZOOKEEPR_HOME set, ZOOKEEPR_SOCKET unset
Cli::managed(&inst, &t).args(["status"]).run()                     // the env of terminal t, as recorded by its fake or zk-env dump:
                                                                   // ZOOKEEPR_SOCKET, _TERMINAL_ID, _ENV, _BIN_DIR, PATH (bin dir first)
Cli::managed(&inst, &t).socket("<h>/run/missing.sock").run()       // sandbox simulation (E2E-11)
t.run_cli(["worktree", "current"])                                 // really inside the PTY (fake `cli` command), result read back from the log
```

`CliOutput {exit, stdout, stderr, envelope, ms}` has `assert_ok() -> &Value` and `assert_err(code) -> &Value`; the latter checks exit 1 or 3 per the code. Every run is appended to `artifacts/cli.jsonl` with argv, the env diff against the test's base env, exit code, output and duration. `Cli` never inherits the developer's environment: its base env is the instance env plus `PATH=/usr/bin:/bin` (Windows: the system dirs).

### 2.6 `TestApp`, `Mirror` and `AppDriver`

**`TestApp`** (wire level, unchanged from the acceptance conventions) spawns `zookeepr core connect` and speaks `zookeepr-proto` on its stdio with `hello.client = "app"`. It can subscribe, send `app.view` and `display.set`, attach, credit, resize, and record every frame. `Mirror` is a `zookeepr-vt` terminal fed only from attach frames. `Mirror::assert_eq_screen(&dump)` compares cells, attributes, cursor, alt-screen and history with the daemon's `test.screen_dump`.

**`AppDriver`** (M2) drives the real `zookeepr-app` process: the headless window of `docs/ui/TEST-PLAN.md`, with production transport.
- **Build and launch.** The app is built with `ui-test,test-hooks` and launched as its own process with `--e2e-control stdio` (plus, in E2E-05, the exact command line from the login registration). The control channel is JSON lines on the inherited stdin/stdout pipes, so the app gains no socket code (D14).
- **Inside the app** (all behind `test-hooks`):
  - The window is the UI harness's headless window: `HeadlessAppContext` with `gpu-headless` (lavapipe) or `no-gpu` on Linux; `gpu-native-hidden` or `no-gpu` on Windows (TEST-PLAN §2.5).
  - The UI loop is pumped by control requests and by IO wake-ups from the real connection threads.
  - `CoreTransport` is the **production** one: it spawns `zookeepr core connect` for native and `wsl.exe -d … --exec …` for WSL.
  - `PlatformServices` is the recording fake from TEST-PLAN §2.1 (tray model, toasts, autostart registration under `<h>/autostart/`, window title, OS focus, the file manager). The exception is the tray suites that need a real StatusNotifierItem against `FakeSessionBus` (E2E-16, INT-15).
- **Assumption to confirm.** M0.S3 answers whether `HeadlessAppContext` can be pumped by external IO (S3 owns only that question; the UI harness is M1.U0). Fallback: the normal `Application` with a hidden window (Windows) or under `weston --backend=headless` (Linux), with the same control protocol.

| Control request | Effect / reply |
|---|---|
| `keys "ctrl-shift-p"`, `type "login-fix"`, `click <ui_id>`, `hover <ui_id>`, `action <action_id>` | input through the window's dispatcher (chords come from `ui-spec.toml [keys]`, never literals) |
| `press "altgr-q ctrl-shift-7"` | key presses on the keyboard of `ZOOKEEPR_TEST_KEYBOARD_LAYOUT`, each naming the key by the US key at its place; the app receives what that layout's platform delivers (Windows AltGr as Ctrl+Alt left to the text input, Linux as the character). Refused without the hook |
| `query` | `{title, focus, selection, ids[], text_runs[], banners[], tabs[], attention[], agents[], rail[], tray_menu, toasts[], platform_log[], app_view_sent[], perf, zoom{terminal, ui}, facts}` (`facts`: §2.14) |
| `wait {predicate, deadline_ms}` | pumps until a `query` predicate holds (JSONPath + value), or fails with the last state; the time it waits passes on the app's virtual clock (a user watching the window), as does each `AppDriver::idle` poll step of a journey's own polling loop |
| `window close` / `window focus true\|false` / `window size w h` | close to tray, OS focus change, resize |
| `tray open\|quit` | tray menu items (D12) |
| `leave` | the app ends without Quit: the tray host goes and the window closes (AC-TRAY-04), so the cores run on |
| `tray_row <label>` | clicks the tray menu's row that reads so |
| `toast activate <id>` | clicks a recorded notification (AC-NOTIF-09) |
| `advance <ms>` | moves the app's virtual clock (§2.8) |
| `shot <name>` | PNG into `artifacts/` (gpu backends only; journeys never gate on pixels) |
| `bridges` | pids of its `core connect` / `wsl.exe` children |

The test side adds `AppDriver::kill()` (SIGKILL / `TerminateProcess`, simulating an app crash), `pid()`, and relaunch with the same `<h>`.

- **Invariants after every step.** Each `AppDriver` step that changes the app's state (keys, typing, clicks, actions, window, tray and toast requests, `advance`, `wait`) is followed by the app invariant check of §2.14: the driver queries until no checked invariant is broken and fails the step with the broken ones and the full state after `PATIENCE`. `check_invariants()` adds the input probe (a marker typed into the visible shell is echoed on its input line, the last line on screen, then erased from it); journey helpers call it after each navigation. A journey that passes through a breaking state on purpose wraps those steps in `AppDriver::transient(|app| …)` with a comment; the state they end in is checked.
- **Mouse.** `click`/`click_shown <ui_id>` press and release at the middle of what is in sight of the drawn element through the window's own hit testing, so whatever covers it takes the press. Journeys click dialog buttons, palette rows, rail buttons and tree rows instead of running actions.
- **A second environment.** `app_driver::pseudo_env(&[("wsl:Fake", &other)])` sets `ZOOKEEPR_TEST_ENVS` for `AppDriver::launch_env`: the app lists `wsl:Fake` as a running distro and bridges it with `other`'s installed `zookeepr core connect` and exactly `other`'s environment, so its core is that instance's own daemon (Linux and Windows; its paths are the host's, so a journey adds its projects through `other`'s CLI). A server is `pseudo_env(&[("ssh:build", &other)])`, bridged the same way without `ssh`, for what the app does with a server; it is on the rail when `config.toml` has `[servers.build]`. A server over real `ssh` needs no hook: `config.toml` names `sshd::HOST` and the app's `PATH` starts with `Sshd::client_dir()` (§2.15). `AppDriver::ensure_project()` gives a tab its project when a journey has none (§2.14 I2).

### 2.7 Journeys, steps and AC tags

```rust
#[zk_journey(id = "E2E-04", milestone = "M3", platforms = "linux,windows", tier = "fast")]
fn e2e_04_crash_resume_safe_mode(j: &mut Journey) {
    let inst = j.instance(|b| b.virtual_clock().fake_harnesses(&["claude", "pi", "codex"]));
    j.step("kill -9 the daemon", &["AC-PERSIST-13"], || { … });
    …
}
```

- **The attribute macro** (testkit, test-only):
  - names the test `e2e_<nn>_…`;
  - registers its id, milestone, platforms and tier;
  - sets the nextest test group;
  - lists its ACs as the union of its steps' ACs. `just e2e-coverage` (M2) compares that list with §7.
- **Steps.** `j.step(name, acs, f)` records the step in `timeline.jsonl` with a monotonic timestamp. A failure names the step and its AC ids in `summary.md`.
- **Platform columns.** A journey whose platform list includes the current OS must run there; otherwise it is not compiled for that OS (`cfg`). It never skips at runtime.
- **WSL platforms.** A test that drives a real distro from the Windows side lives in the `e2e_wsl` binary (Windows only) and names exactly one platform: `wsl` (it runs under WSL1 and WSL2; CI's `e2e-wsl` runs it on WSL1) or `wsl2` (it needs WSL2; its name contains `_wsl2`, so `just e2e-wsl` leaves it out unless `--wsl2` asks for it, and only `just win-e2e-wsl2` runs it). A journey with steps of both kinds has one test of each; `just e2e-coverage` checks that a journey's tests together cover its §3.1 platforms.
- **Capabilities.** A skip is not a pass. A test that needs what an environment may lack (`root`, `unprivileged`: permissions are enforced, `userns`: an unprivileged user namespace, `systemd-user`, `dbus`, `sshd`, `ssh-server`: a real server to sign in to (§5.3a), `ssh-windows`: a Windows one (§5.3b), `zsh`, `fish`, `pwsh`, `xvfb`, `weston`, `taskbar`, `pixels`, `wsl`, `node` or `bun`, `drvfs`, `unelevated`: a core without administrator rights, `pwsh-store`) ends with `return zookeepr_testkit::skip_without(cap, why)`. `ZOOKEEPR_TEST_CAPS` lists what the job or machine has: the skip of a listed capability fails the test, and so does any skip on GitHub Actions when no list is set. Without a list (a developer machine) the test passes and records `skipped(cap)`, which the `just` test recipes print after the run (`ci/skips.sh`). Every workflow step that runs tests declares a list, and every capability is declared by a job on the test's OS (`just ci-lint` rule `test-caps`), except `drvfs` (WSL2) and `pwsh-store`, which run only by hand. `just test-policy` rejects a bare `return` in a test (`silent-skip`). As in the UI rule, a test skipped on every gating job counts as `fail` for its ACs (§5.6).
- **The desktop of whoever runs the tests.** A test shows him nothing and never takes his focus. In the app that is so by construction: the UI suite and `AppDriver` are given no file manager, tray or notifications but recorders, and links and files go to GPUI's test platform (`fast_env_audit` names the files that may start a program). For the rest `ci/win.sh run` starts the Windows tiers on a desktop of their own (`ci/win-desktop.ps1`: `CreateDesktop`, inherited by every process); real windows, Direct3D and the focus work there as usual, but there is no taskbar, so the two tests that need one (`tray_windows`, `tray_sys::windows::tests::notify_icon_added_and_removed`) skip as `taskbar` and run in CI. Not kept away by it: Explorer, notifications and the clipboard, which belong to the session; a new console with a window, which Windows hands to the user's terminal program (start console programs with `CREATE_NO_WINDOW`); and `just dogfood-check`, whose dev app is started by WMI, always on the user's desktop. `just perf-win` measures drawn windows and stays there on purpose.

### 2.8 `Clock` — injected time control

Product timers (idle exit, debounce, reconnect backoff, resume backoff, usage cadence, notification rate limit, op retention, kill escalation, fetch timeout) read an injected `Clock` (PLAN §Testing strategy; `acceptance/core.md` §Time). The testkit controls the **process-level** clocks:
- **Daemon.** The bootstrap sets `ZOOKEEPR_TEST_CLOCK=virtual`. The daemon's monotonic and wall clocks then start at the value in `<h>/test/clock.json` and move only through the `test-hooks` wire method `test.clock {advance_ms}`. It returns after every timer due at or before the new time has fired and its synchronous effects (state commits, events) are done. Effects that involve other processes (a spawn) are awaited by event.
- **App.** `AppDriver` sends `advance <ms>` to the app's FakeClock (TEST-PLAN §2.4). The app's timers, its reconnect backoff included, move only then. After a core goes away the app's immediate reconnect can still reach the dying core's listener and end with no `welcome` (more likely under load); its retry then waits one backoff step, so a journey that waits for a reconnect advances the app's clock while it waits (`envs2_steps::advance_until`), as wall time would pass.
- **One call.** `clock.advance(Duration)` advances every registered participant in a fixed order (daemons by env id, then the app) and persists the new offset in `clock.json`. A restarted daemon continues from the same virtual time, which the crash window and safe mode need (E2E-04, E2E-05).
- **Boot identity.** `ZOOKEEPR_TEST_BOOT_ID_FILE=<h>/test/boot_id` replaces `/proc/sys/kernel/random/boot_id` and the Windows boot identifier with `{"id":"A","booted_ms":…}`. `inst.simulate_reboot()` rewrites it (§3, E2E-05).
- **Real time** still flows for the OS: pipes, process exits, PTY reads. A test never asserts a real duration except as a deadline, and never mixes virtual-time assertions with wall-clock measurements. The throughput journey (E2E-14) uses the real clock on purpose.

### 2.9 `zk-test-block` and the other helper programs

- **`zk-test-block [--ignore-hup] [<pipe>]`** (contract in `acceptance/terminal-wsl.md` §Shared test fixtures). It blocks on a read of the pipe (EOF releases it) or until SIGTERM/SIGHUP; with `--ignore-hup` it ignores SIGHUP. On Windows it reads a named pipe and exits on `CTRL_CLOSE`/termination. `BlockHandle::new(&inst)` creates the pipe; dropping the handle releases the process. It replaces `sleep N` in every child workload.
- **`zk-test-serve <port-file>`** (M5.X3): the busy dev server. It listens on `127.0.0.1` at an OS-chosen port, publishes the port in `<port-file>` and answers every connection with `200 ok` until killed. It keeps the working directory it was started in, so a terminal started in a worktree holds that directory as `npx http-server` does.
- **`zk-probe`**: the raw-mode DA1 / DSR / `OSC 7501;?` probe (M0.S4, AC-VT-12/13, AC-PTY-02).
- **`zk-emit`**: deterministic output generator:
  - `--lines N`;
  - `--split-corpus` (the AC-PROTO-18 corpus, each sequence cut at every byte offset);
  - `--ansi-mix SIZE --seed S` (the 100 MB fixture is generated, never committed; it is made as it is written, 64 KiB per write as `cat` writes a file, so a hold point waits only for the bytes before it);
  - `--hold-at <offset>` (stops in the middle of a sequence until released on a pipe);
  - `--screen <file>` (writes a screen, writes it again after every terminal resize and runs until killed; the UI harness's FakeCore tabs, `docs/ui/TEST-PLAN.md` §2.3).
- **`git-shim`**: the recorder from `acceptance/projects-git.md` §Conventions. Its log is collected as an artefact.

### 2.10 Test hooks used by this plan

All exist only with the cargo feature `test-hooks`, which release builds never enable. Every hook name below is listed in `ci/test-hook-names.txt`, which `just no-test-hooks` reads (both created in M1.X7). AC-ENV-18, AC-BUILD-19 and `release.yml` all use that one file. The check also covers the `ui-test` feature, `--fixture`, `test.clock`, `test.release`, `test.screen_dump`, `--e2e-control` and `test/bootstrap.toml`. All hooks below are **adopted**.

| Hook | Where defined | Used by |
|---|---|---|
| `<h>/test/bootstrap.toml` passthrough; direct `core serve` | AC-CORE-47, conventions | every int/e2e |
| `ZOOKEEPR_TEST_FAULT=<point>` (`store.after_tmp`, `store.after_bak`, `store.mid_replace`, `store.before_dirsync`, `spawn.after_first`, `connect.eperm`, `proto.reject`, `send.overflow`: the first `terminal.send` of the run is refused with `input_overflow` before anything is written, AC-CLI-23), `ZOOKEEPR_TEST_CLIENT_QUEUE_CAP`, `ZOOKEEPR_TEST_PROTO`; wire `test.screen_dump`. `connect.eperm` makes the connect fail with `EPERM` (AC-CLI-05); `proto.reject` is the forced rejection | `acceptance/core.md`, `acceptance/agents-cli.md` | INT-02/03/05, E2E-03/06/11/16/17 |
| Fixture HTTP transport `<h>/test/http.json` + `http-requests.jsonl`; `ZOOKEEPR_TEST_HTTP_TIMEOUT_MS` (shortened HTTP timeout); its `published` key answers the harnesses' publishers by address (`tests/agent_update.rs`, `tests/session_update.rs`, with `ZOOKEEPR_TEST_UPDATE_TIMEOUT_MS`, the shortened updater time); HOLD point `usage.after_provider` (hold after provider completion) | `acceptance/usage-build.md` | E2E-10, INT-14 |
| `ZOOKEEPR_TEST_INTEROP_LAUNCHER` (fake interop launcher); `ZOOKEEPR_TEST_REGISTRY_FILE` (registry reader); `ZOOKEEPR_TEST_SPAWN_LOG` (spawn recorder); `ZOOKEEPR_TEST_PROC_ROOT` (`/proc` read counter) | `acceptance/terminal-wsl.md` | INT-13, E2E-15, INT-09 |
| `ZOOKEEPR_TEST_CLOCK=virtual` + wire `test.clock {advance_ms}`. It also covers idle exit; there is no `ZOOKEEPR_TEST_IDLE_MS` | §2.8 | most journeys |
| `ZOOKEEPR_TEST_BOOT_ID_FILE` | §2.8 | E2E-05, INT-08 |
| `ZOOKEEPR_TEST_BUILD=<ver+hash>`: overrides the reported build and the versioned-dir name, so an "old core" can run without an old binary | E2E-06 |
| `ZOOKEEPR_TEST_HOLD=<point>` + wire `test.release {point}`: holds a named step open (`worktree.create`, `worktree.remove.wait_exit`, `usage.fetch`, `usage.after_provider`, `resume.spawn`, `serve.signals`; a made reply before it is queued: `terminal.list`, `project.list`, `terminal.new`, `agent.spawn`, `agent.session_ready`, `agent.session_update`, `project.add`, `worktree.hide`, `op.done`). The acceptance files call this "hold-open" | E2E-06, E2E-07, INT-04 |
| `ZOOKEEPR_TEST_DESKTOP=free` (app): zookeepr shows its own notifications whatever the system says of a moment to disturb the user, and he counts as there; the hidden desktop of `ci/win.sh run` says that it is busy | `tests/notify_window.rs` |
| `ZOOKEEPR_TEST_POINTER=<file>` (app): where the pointer is (`x y`), with no window in front; the hidden desktop has neither | `tests/notify_window.rs` on Windows |
| `ZOOKEEPR_TEST_CONPTY=inbox`: forces the inbox-ConPTY path | E2E-13 |
| `ZOOKEEPR_TEST_JOB=<name>` (Windows): after its own breakaway and membership check, the daemon joins the named test job, so cleanup can kill the whole tree | §2.13 |
| `ZOOKEEPR_TEST_OUTER_JOB=none` (Windows): stands in for the job the core was started in. The UI suite's cores have it: a suite started from WSL is in a kill-on-close job, which would put the `degraded` banner above every terminal | UI suite |
| App `--e2e-control stdio` (M2); app `ZOOKEEPR_TEST_ENVS=<json>`: extra pseudo distros and servers `[{id: "wsl:<name>" or "ssh:<key>", argv, env, stopped?, offered?}]`, a distro listed as running (stopped with `stopped: true`) and added by the user (with `offered: true` only when `ui.json` or an older app's snapshot says so, AC-RAIL-30) and bridged by `argv` with exactly `env` (Linux and Windows); on Windows a `{id: "wsl:<distro>", real: true}` entry is a real distro instead: its running state from `wsl.exe -l --running -q`, the production deploy and `wsl.exe` bridge (§3.3) | §2.6, E2E-15, E2E-18, E2E-30, E2E-20 … E2E-23 |
| App `ZOOKEEPR_TEST_KEYBOARD_LAYOUT=de`: the app matches its chords as a German keyboard delivers them (`Ctrl+Shift+<digit>` by position, zoom and letters by character) and answers `press` requests. GPUI cannot type on a layout in a headless window, so the keystrokes a layout delivers are the vendored platform mappers' pinned ones (`vm::e2e_control::Layout`); `us` or unset leaves the platform's mapper | E2E-34 |

### 2.11 Logs and artefacts on failure

Each test owns `target/e2e-artifacts/<binary>/<test>/<seed>/`. It is filled when the test fails (a panic hook plus `Drop` checking `thread::panicking()`), or always with `ZOOKEEPR_TEST_KEEP_ARTIFACTS=1`. The seed, and so the directory, is the same for every run of a test, so the next run (`just e2e --repeat N`) moves a failed run's directory aside to `<seed>-failed-<n>` instead of clearing it.
- **`summary.md`**: failing step, its AC ids, seed, the reproduce command (`just e2e E2E-04 --seed 9137`), the last 50 lines of every `core.log`, and the leak-check result.
- **Daemon state per instance:** `core.log` (+ the rotated file), `core.json`, `workspace.json` (+ `.bak` and any `*.corrupt-*`), `usage.json`, `http-requests.jsonl`, `test/fs-audit/` (strace logs).
- **App state:** `app.log` (+ the rotated file; it carries each bridge's stderr), `ui.json`, `envs/*.json`, `config.toml`, the `AppDriver` control transcript, `query` snapshots at each step and at failure, `platform_log` (toasts, tray, autostart), and screenshots `shot-<step>.png` on gpu backends.
- **PTY transcripts:**
  - every attach stream the test or the app opened, as raw `t_<id>.vt` (the last 4 MiB) plus `t_<id>.paint-<n>.vt`;
  - the final `test.screen_dump` as `t_<id>.screen.txt`;
  - the `Mirror` text.
- **Wire transcript** of every `TestApp`: one JSON line per frame; DATA is summarised as length + SHA-256.
- **Processes:** `cli.jsonl`, `fake.log` and the `*.cli.jsonl` files, `git-shim.log`, and a process snapshot at failure (`ps -eo pid,ppid,pgid,sid,lstart,args` filtered to `<h>`; Windows: Toolhelp plus job membership).
- **WSL:** `wsl.exe -l -v`, `wsl --version`, the in-distro `core.log`, `journalctl --user -u 'zookeepr-core-*'`, and the keeper's stderr from the bridge log.
- **`timeline.jsonl`**: the steps, every recorded event and every process start/exit, merged on one monotonic axis.

Artefacts contain only fixture credentials (the sentinel token). A sentinel found outside the provider's own request log is already a test failure (AC-USE-22), never something to redact.

### 2.12 Determinism rules

1. **Isolation.** Every test uses a fresh `<h>` and the fake HOME. It never sets `ZOOKEEPR_ALLOW_NETWORK` or `ZOOKEEPR_ALLOW_REAL_HOME`, never touches a real instance socket, real harness home or real credentials (ROADMAP test rule, D52), and never runs a bare dev `zookeepr` outside `<h>`.
2. **Time.** Product timers run on virtual time (§2.8). Real waits are `wait_for(predicate, deadline)` on events, files or frames. Polling at ≤ 10 ms intervals is allowed. What a shell shows of typed text is waited for with `AppDriver::until_shell`, which ends once the screen stands still for `PATIENCE`: a busy runner took 2 s for each letter (CI run 52877546223), and a fixed time then looks like lost keys. No sleep exceeds 100 ms. Only the WSL soak journeys use **observation windows** (named; nightly in `e2e-wsl`, the WSL2 ones in `just win-e2e-wsl2`), because real WSL idle timeouts cannot be injected (`acceptance/terminal-wsl.md` §Verify methods).
3. **Seeds.** Every random choice (interleavings, fuzz inputs, kill timing, shard order) comes from `ZOOKEEPR_TEST_SEED`. The default seed is a hash of the test name, printed in `summary.md`. `flake-hunt` (M2) runs the fast tier with 5 other seeds.
4. **Environment.** The test process and `Cli` use `LANG=C.UTF-8`, `TZ=UTC`, no `TERM`, and an explicit `SHELL` (`/bin/bash` unless stated) with fixture rc files in the fake HOME. Grid 120×32 unless stated. Git identity and dates are fixed (§2.3).
5. **No network.** Providers go through the fixture transport and `gh` through a fake on the bootstrap `PATH`. The nightly `offline-guard` job proves it (§5.1).
6. **Assertions.** Assert sets unless order is the contract (resume order, attention order, event `seq`). Wait for a predicate, never for an event count. Read screens through `test.screen_dump` or `terminal read`, never by waiting for output to "settle".
7. **Pixels.** Journeys never gate on pixels. Pixel and golden criteria live in the UI suite. Screenshots are evidence only.
8. **Process identity** is pid + start time (§2.2).
9. **Non-root.** Tests run as an unprivileged user (CI user `zk`, uid 1000), because several criteria are meaningless as root (AC-CLI-05 `EACCES`, AC-SEC-01). Gating jobs reject a root run.
10. **Windows elevation.** Hosted Windows runners are elevated, so every Windows test sets `ZOOKEEPR_ALLOW_ELEVATED=1` except AC-SEC-09's, which drops elevation for its child (`acceptance/usage-build.md` conventions).

### 2.13 Parallel safety and cleanup

**Parallel safety.**
- **Separate state per test.** Every `Instance` has its own `<h>`, hence its own sockets, `core.lock`, `spawn.lock` and `app.lock`. Systemd unit names contain the instance hash (`zookeepr-core-<instance8>-…`, AC-ENV-13), and so do WSL instance roots (`$HOME/.zookeepr-home/<hash8 of the full Windows path>`, AC-WSL-31). Nothing binds a fixed TCP port; the local TLS server of AC-USE-42 binds port 0. Each Linux D-Bus test gets its own `FakeSessionBus` (`dbus-daemon --session --address=unix:path=<h>/bus`).
- **Process per test.** cargo-nextest (pinned in M0.B10) runs each test in its own process, which makes the subreaper and the job objects below per-test.
- **Nextest test groups** for shared resources:

  | Group | Max threads | Why |
  |---|---|---|
  | `systemd` | 4 | the user manager is shared |
  | `app-gpu` | 2 per runner | lavapipe is CPU-heavy |
  | `wsl-distro-<name>` | 1 | tests that terminate or stop that distro |
  | `wsl-shutdown` | 1, exclusive with every WSL group | `wsl --shutdown` stops every distro, the developer's own included: only `_wsl2` tests use it, and only with `ZOOKEEPR_TEST_ALLOW_WSL_SHUTDOWN=1`, which `just win-e2e-wsl2` sets for its run detached from WSL (§5.3) |
  | `windows-session` | 1 | second local user, job policies |
  | `perf` | 1 | — |

**Cleanup**, in `Instance`'s `Drop`, in this order:
1. **Graceful.** `core stop` through the management envelope (2 s deadline) for every daemon of the instance. `AppDriver` closes the app's stdin, then `kill`s it.
2. **Linux.** `Instance::builder()` sets `PR_SET_CHILD_SUBREAPER`, so double-forked daemons and orphaned terminal children reparent to the test process. Under systemd: `systemctl --user stop 'zookeepr-core-<instance8>-*'`, then wait until the units are inactive. Then SIGKILL every remaining process that matches either rule, and reap it:
   - a descendant of the test process;
   - a process whose `exe`, `cwd` or environment refers to `<h>`.
3. **Windows.**
   - The testkit creates a kill-on-close job `zk-test-<instance8>` and starts `AppDriver` inside it, suspended until it is assigned.
   - The bootstrap passes `ZOOKEEPR_TEST_JOB`, so the daemon joins that job after its own breakaway and membership check. AC-CORE-30's "not in the app's job" still holds, and the daemon's per-terminal jobs nest under it.
   - Closing the handle kills the tree.
   - Then terminate every process whose image path is under `<h>`, plus every `wsl.exe` whose command line contains the instance hash.
   - CORE-31's breakaway-denied test uses its own job and does not set the hook.
4. **WSL.** `core stop` inside the distro, `rm -rf` of the instance root through `wsl.exe -d D --exec`, and a check that `pgrep -f <root>` is empty.
5. **Leak check.** If step 2, 3 or 4 had to kill anything, the test fails with `leaked processes: …` (unless it had already failed). A leak is a cleanup bug in the product or the test, never noise.
6. **Remove `<h>`**, unless artefacts are being kept.

Cleanup never matches by program name (`pkill zookeepr` is forbidden). It matches only on `<h>`, the instance hash or the test's own process tree, so a developer's real zookeepr is never touched.

**Run-level holder audit.** Suites with their own temp homes (the bridge, attach and serve suites) only remove them: a PTY holder whose run dir is gone ends its programs and exits by itself (AC-CORE-60). `just test-unit`, `just test-int` and `just e2e` end with `ci/holder-audit.sh` (`zk-holder-audit`): a PTY holder started during the run whose test home is gone or whose test root's owner process is dead (a test killed before its `Drop`) gets 3 s to end, then the audit lists it, kills it and fails the run. It attributes a holder by its executable and (Linux) `ZOOKEEPR_HOME` only: under a test root (`target/zk/<8 hex>`, `/tmp/zk/<8 hex>`, `C:\zkt\<8 hex>`), or under the checkout or the temp dir; a live test root of a concurrent run never counts.

**Dogfooding canary** (`just dogfood-check`, `crates/zookeepr-testkit/tests/dogfood.rs`, AC-ENV-21, `docs/dogfooding.md`). zookeepr is developed inside zookeepr terminals, so the test runs themselves must not reach the instance hosting them. The check starts a canary instance with one shell terminal, then runs `just test-unit zookeepr`, `just test-int core`, `just e2e E2E-16`, a dev app launch and the holder audit with the developer's environment plus that terminal's `ZOOKEEPR_*` variables and bin dir on `PATH`. The canary must keep its core, holder and shell processes, its state and hook files, and see no connection (its core logs each accepted one at debug). It runs outside cargo and nextest from a copy of its binary; CI runs it from the test bundles in `dogfood-linux` and `dogfood-windows`.

### 2.14 App invariants

The catalogue of what must hold in every settled state of the real app (decision audit, 2026-12-17). `zookeepr-testkit/src/app_invariants.rs` checks the rows marked **step** after every `AppDriver` step, on `query`'s `facts` (`zookeepr-app/src/ui/root/e2e_facts.rs`: the selected environment, rail selection, the environment's and the tree's projects and worktrees, the strip and its pending tabs, the visible tab's attachment and mirror, every environment's attachments and last `app.view`, the open dialog and palette with the environment their target lives in, and the environment selected when the open notice, dialog and palette first showed). The others are a journey's own assertions.

| id | Must always hold | Checked |
|---|---|---|
| I1 | The rail selects the shown environment; the tree lists exactly its projects and only its worktrees | step |
| I2 | No tab outside a project: every tab is a terminal of the shown environment in one of its project worktrees | step (the tabs the app shows); E2E-18 asserts the core's `terminal list` |
| I3 | The strip is the shown environment's terminals of the selected worktree plus its pending tabs | step (membership; order is not checked) |
| I4 | The visible tab (window open, program running, connected, not pending) is in the strip, attached, has a mirror, holds no input, and a shell shows its prompt | step; `check_invariants()` adds the echo probe |
| I5 | At most 3 attachments with the window open (D8: the visible tab and an LRU of 2) | step (total across environments) |
| I6 | With the window open only the shown environment's last `app.view` is visible, naming the visible tab, or none while a page covers it; tray-only none | step (the views the app sent); the daemon's `status.app` in journeys |
| I7 | Typed keys reach only the visible tab's PTY | `check_invariants()` probe (echo on the visible tab) |
| I8 | An open dialog, palette step or notice belongs to the shown environment (its target lives there, it opened there); a dialog acts on something shown | step |
| I9 | Every drawn dialog or modal button lies inside the window, and a click resolves it | step (inside); clicks in E2E-18 |
| I10 | The title count equals blocked plus unseen errors across connected environments, the sum of the rail badges (a disconnected or stopped environment shows none, DECISIONS 2026-12-16) | step (title vs rail badges); E2E-15 (counts against each daemon's `agent list`) |
| I11 | An Attention row names an existing terminal | step (rows of the shown environment) |
| I12 | A toast click selects the toast's environment and makes its terminal the visible tab | `AppDriver::toast_activate` |
| I13 | No toast for the visible tab of the focused window; at most one per terminal per 5 s; none without the app | unit (`vm/attention.rs`) |
| I14–I26 | One daemon per environment and one app per home; tray-only attachments (I16, step via I5); daemon lifetime; CLI never starts a daemon; stored paths absolute; durable store; resume rules; seen rules; frozen input; `--focus`; discovery never boots; WSL durability | journeys (E2E-03/04/05/16/17/18/20–23; I5/I16 two environments and I24 `--focus`: E2E-30) |

---

### 2.15 `Sshd` and `Relay` — a server over SSH

`Sshd::start()` runs the system's own `sshd` as the test's user on 127.0.0.1, without a network, root or a service, and gives it a root of its own (`/tmp/zk/<8 hex>/`, removed with every process of it on drop). It needs the capability `sshd`: `Err(why)` ends the test with `return skip_without("sshd", &why)`. Where `openssh-server` is not installed, `ci/fetch-sshd.sh` unpacks the distro's package into `target/sshd/` without sudo.

```rust
let mut sshd = match Sshd::start() { Ok(s) => s, Err(why) => return skip_without("sshd", &why) };
let relay = Relay::to(sshd.addr());
sshd.via(relay.addr());                          // the client goes through the relay from now on
let out = sshd.run("echo $HOME");                // or sshd.ssh(): the Command, for a bridge
relay.cut();                                     // … heal(), close_all(), delay(…), rate(…)
```

- **The product's own `ssh`.** The app takes the first `ssh` on `PATH`: put `sshd.client_dir()` in front. That `ssh` is the system's with a config, a key and a `known_hosts` of the test's root, so no test reads or writes the user's `~/.ssh`. The destination is `sshd::HOST`.
- **The login.** `HOME` is `sshd.home()`; `shell(…)` picks the login shell, `env(…)` adds variables, and a start file written into the home prints what a user's would. `sshd` itself starts `<shell> -c "<command>"`.
- **What goes wrong at the sign-in.** `forget_host()` (unknown host), `change_host_key()`, `lock_key(passphrase)`, `refuse_key()`; `fingerprint()` is what `ssh` shows.
- **What goes wrong later.** `kill_connections()` (a killed `sshd-session`), `power_off()` and `power_on()` (every process gone, then the same address again).
- **`Relay`** (Linux and Windows) carries each way with a delay and at a rate. `cut()` stops everything, `cut_open()` only the connections open now. A cut loses nothing: what was sent meanwhile arrives after `heal()`, also from a side that has closed, as with the operating system's own late delivery.
- **What it cannot show**: passwords and second factors (`sshd` without root cannot check them), a real logout (no logind) and a real reboot. The first two are tried by hand on a real server; the logout runs in CI (§5.3a).

## 3. Journey catalogue

### 3.1 Summary

Processes: **APP** `zookeepr-app` (AppDriver) · **BR** `zookeepr core connect` bridge · **D** `zookeepr core serve` (per environment) · **CLI** `zookeepr` CLI (from the test or inside a terminal) · **FH** fake harness · **GIT** git through git-shim · **KA** `core keepalive` · **WSL** `wsl.exe`. Platforms: **L** Linux, **W** Windows native, **WSL** Windows + a real distro under WSL1 or WSL2 (CI's `e2e-wsl` runs WSL1), **WSL2** the steps that need WSL2 (the local `just win-e2e-wsl2`, §5.3). Tier: **fast** = PR, **full** = nightly only.

| ID | Journey | Processes | Platforms | Tier | Milestone |
|---|---|---|---|---|---|
| E2E-01 | First run → project → worktrees (new, local, remote) → agent → blocked → notification → focus → done → seen | APP BR D CLI FH GIT | L, W | fast | M2 (steps 1–4), M3 |
| E2E-02 | An agent uses the CLI from its terminal to create a worktree and spawn another agent while the window is closed; reopening shows it | APP BR D CLI FH GIT | L, W | fast | M3 |
| E2E-03 | Close window → terminals keep running → reopen → repaint equal, scrollback intact, split escape | APP BR D | L, W, WSL | fast (L, W) | M1, M2 (window, tray, relaunch) |
| E2E-04 | Daemon kill → auto-resume (shells first, agents 2 at a time) → safe mode after 3 crashes → Resume all | APP BR D CLI FH | L, W, WSL | fast (one crash) / full | M1 (step 1), M2 (banner), M3 |
| E2E-05 | Reboot simulation (boot id change) → tray-only login start → resume without a window | APP BR D FH | L, W | fast (L) | M3 |
| E2E-06 | Upgrade: build and protocol mismatch → Restart core prompt → guarded `restart_if_idle` (busy, idle, pending work) | APP BR D CLI | L, W | fast (L) | M2 (mismatch), M5 |
| E2E-07 | Worktree remove refusals (main, dirty, locked, caller inside) and a timeout that leaves the worktree intact | APP BR D CLI FH GIT | L, W | fast (L) | M2, M3 (caller-inside via agent) |
| E2E-08 | Reuse of an existing worktree for a branch (inside and outside `<repo>.worktrees/`) | APP BR D CLI GIT FH | L, W | fast (L) | M2, M3 |
| E2E-09 | Groups, aliases, icons, colours and manual order persist across restart, crash and app relaunch | APP BR D CLI GIT | L, W | fast (L) | M2 |
| E2E-10 | Usage: fixture provider HTTP → watched polling → 429 / Retry-After → manual refresh throttle → auth strikes | APP BR D CLI FH | L, W | fast (L) | M4 |
| E2E-11 | Managed-terminal CLI with an unreachable socket → `sandbox_denied`, nothing spawned | D CLI | L, W | fast | M1, M3 (`status`), M4 (reporter) |
| E2E-12 | Agents page: the question, one setup per agent installed, updated and removed, modified-file protection | APP BR D CLI GIT FH | L, W | fast (L) | M3 |
| E2E-13 | Windows: bundled vs inbox ConPTY, job-object cleanup, breakaway from the app's job | APP BR D CLI FH | W | fast (a, c, e) / full | M2, M3 (agents) |
| E2E-14 | `cat` of 100 MB in a visible tab without a UI stall | APP BR D | L, W, WSL | fast (10 MB) / full | M2 |
| E2E-15 | Multi-environment attention ordering, badges, title count and cross-environment notifications | APP BR D FH | L (pseudo-WSL), WSL | fast (L) | M3 |
| E2E-16 | Lifecycle and quit semantics: tray-only, second launch, an app that ends without Quit, Quit, no tray host, idle exit | APP BR D CLI | L, W | fast (L) | M2, M3 (no notification without the app, what Quit ended resumed) |
| E2E-17 | Isolation: a full product run touches nothing outside `<h>`; two homes side by side | APP BR D CLI FH GIT | L, W | fast (L) | M2, M4 (usage part) |
| E2E-18 | Two environments and the mouse under the app invariants: environment round trip with live input, toast clicks after a switch, every dialog button and the row menu by mouse, a dialog across a session switch, Add project by relative and `~` path, no tab without a project | APP BR D CLI FH GIT | L, W | fast | M3 |
| E2E-32 | Resume and CLI spawns through the app: keys typed while disconnected never arrive, the resumed tab repaints and takes keys, the agent resumes `--resume <id>`; CLI spawns in the same worktree, another worktree and the other environment never steal focus | APP BR D CLI FH GIT | L, W | fast | M3 |

| E2E-31 | Overlays by mouse under the app invariants: the close dialog of a running program (Cancel, scrim, Escape, Close tab), Remove worktree from a row's `⋯`, Remove from list while a program runs, an overlay across a window close and a daemon kill, palette scrim and row clicks, the Edit project modal | APP BR D CLI FH GIT | L, W | fast | M3 |
| E2E-33 | Paths and projects: the Add project… path forms (`~`, `~/repo`, `repo`, a trailing `/`, dot segments; on Windows `c:/…`) each added in its environment with one normalized absolute path, refusals that keep the step open, a WSL UNC path routed to its distro, and the CLI half of no terminal without a project (`not_in_project`; project removal and hiding a worktree close its terminals) | APP BR D CLI GIT | L, W | fast | M3 |
| E2E-34 | A German keyboard (`ZOOKEEPR_TEST_KEYBOARD_LAYOUT=de`): AltGr characters and an unbound `Ctrl+Shift+<digit>` reach the program, `Ctrl++`, `Ctrl+=` and `Ctrl+-` zoom, `Ctrl+Shift+]` and the quick-launch digits work by position | APP BR D | L, W | fast | M3 |
| E2E-35 | Errors: a core and an app that meet damaged state files, and an app that is killed: logged, counted at the gear, listed, repeated ones counted, printed by `zookeepr errors`, cleared; planted words nowhere | APP D CLI | L, W | fast | M5 |
| E2E-36 | Update now: an installed app finds a release on a stand-in for GitHub, survives a broken download, then replaces itself while a terminal runs; "In short" once | APP BR D CLI | L | fast | M5 |
| E2E-37 | Agents updated before their sessions come back: after a loss the question, the updater, then the sessions; with sessions open a wait that is called off, then their end, the update and their return | APP D CLI | L, W | fast | M5 |
| E2E-38 | A Linux server over SSH: added with one field, a project, a shell and an agent there, the window and the app closed and opened, removed with everything on it | APP D | L | fast | M5 |
| E2E-39 | A Linux server that goes away: a cut, a PC that slept, a laptop without its network, a restart of the server, and 20 MB over a slow connection | APP D | L | full | M5 |
| E2E-40 | One server in the list twice, and the program the Linux package puts on a server | APP D | L | fast | M5 |
| E2E-41 | Two computers on one server: a tab that moves between them, a notification for both, one that quits, and a stop that no app undoes | APP D | L | fast | M5 |
| E2E-42 | A program's pictures in a distro and on a server over SSH: drawn, and again after another environment, a restart of the core and one of the app | APP BR D CLI | L (pseudo-WSL) | fast | M5 |
| E2E-43 | A WSL distro is added by the user: a first start that enters none, one chosen behind `+` and there at the next start, and the first start after an app that connected every distro | APP BR D CLI GIT | L, W (pseudo-WSL) | fast | M5 |
| E2E-20 | WSL: deploy into a fresh distro home, bridge, mixed native + WSL app, a newer app and an old core, `/mnt/wslg` exclusion | APP BR D WSL GIT | WSL, WSL2 | full | M2, M3 |
| E2E-21 | WSL: headless CLI start, keepalive with every WSL window closed, interop off | D CLI KA WSL APP | WSL, WSL2 | full | M2, M3 |
| E2E-22 | WSL: distro terminate / `wsl --shutdown` → stopped from cache → selection → resume | APP BR D KA WSL FH | WSL, WSL2 | full | M3 |
| E2E-23 | WSL: D42 boot rule at login start (only distros with live agents, plus the selected one) | APP D WSL FH | WSL | full | M3 |
| E2E-30 | Two environments: `--focus` from the other environment (also tray-only), a stopped distro's snapshot, close/reopen and an app crash, a core restart beside a live tab | APP BR D CLI | L, W | fast | M3 |

### 3.2 Journeys (Linux and Windows native)

#### E2E-01 · First run to a seen agent

- **Setup:** an empty `<h>`, a `Repo` with origin `main` (2 commits), local `feat/local`, remote-only `hotfix/login-fix`, and a second clone with the same basename. The plan: `claude-turn.zkfake` (working → `wait ctl` → blocked "Allow edit?" → `wait input y` → working → done → `wait ctl`).
- **Steps:**
  1. **First run.** Launch `AppDriver`.
     - `query` shows environment buttons only and the empty panel (AC-STATE-01).
     - `<state>` holds the files of AC-PERSIST-01, and `envs/native.json` is created (AC-PERSIST-24).
     - The app's only path to the daemon is a `core connect` child (`bridges` = 1; AC-CORE-09).
     - The daemon received `core.settings` and `display.set` before `events.subscribe` (AC-PROTO-41).
  2. **Add project.** `click panel.tree.add_project`, then type a path prefix: the completions come from `fs.complete` (AC-STATE-02, AC-STATE-24). Enter adds the project, which resolves to the main checkout (AC-PROJ-05). Adding the second clone yields a suffixed unique name (AC-PROJ-07).
  3. **New worktree, new branch.** `Ctrl+Shift+N` and type `login-fix` (AC-WT-01, AC-WT-02, AC-WT-05). Choose "from…" `origin/main` (AC-WT-07). Exactly one `worktree.create` is sent (AC-WT-06).
     - `git-shim.log` shows a bounded `fetch origin main` before `worktree add`.
     - The path is `<h>/src/app.worktrees/login-fix` (AC-WTREE-01, AC-WTREE-08).
     - The tree row appears with branch and git status (AC-GIT-10).
  4. **Existing branches.** Create from the local `feat/local` (AC-WTREE-10). Create from the remote `origin/hotfix/login-fix`: a tracking branch `hotfix/login-fix` is created (AC-WTREE-11, AC-WT-09).
  5. **Agent with a prompt.** In `login-fix`, choose harness `claude` with prompt `fix the login bug`.
     - `fake.log` shows `["claude","--session-id",U,"fix the login bug"]` (prompt as one argv element, nothing typed into the PTY; AC-AGENT-22, AC-AGENT-26).
     - The agent starts at creation with no extra step (AC-WTREE-16).
     - A `status` event `working` reaches the app within 1 s (AC-AGENT-19).
  6. **Blocked while unfocused.** `window focus false`; send `ctl next`; the agent goes blocked.
     - Exactly one toast is recorded for that terminal (AC-NOTIF-01, AC-TRAY-13).
     - The title is `(1) zookeepr` (AC-NOTIF-10, AC-TRAY-23).
     - The attention row, tab glyph, tree glyph, Agents row and badge agree (AC-STAT-14).
     - An OSC 133 D or 7501 trigger while unfocused runs no git, only marks the worktree stale (AC-GIT-14).
  7. **Focus the tab from the notification.** `toast activate`: the window shows the environment, project, worktree and exact tab, with the terminal focused (AC-NOTIF-09, AC-TRAY-18). A wire `terminal.new {focus:true}` from a `cli` connection moves focus (AC-PROTO-40).
  8. **Done while watched.** `type "y"`: working, then done.
     - With the tab visible and focused, no toast is raised (AC-NOTIF-04).
     - The daemon sets seen and the glyph becomes idle (AC-AGENT-10, AC-STAT-10).
     - `zookeepr agent list` shows `seen:true` (AC-CLI-27).
     - A `zookeepr agent wait <t> --until turn-end`, started before `y`, returns `reason:"done"` (AC-CLI-28).
  9. **Done while not watched.** Spawn a second agent and switch to another tab. On done, one completion toast is raised (AC-NOTIF-03). Focusing its tab marks it seen.
- **ACs:** AC-STATE-01, AC-STATE-02, AC-STATE-24, AC-PERSIST-01, AC-PERSIST-24, AC-CORE-09, AC-PROTO-41, AC-PROJ-05, AC-PROJ-07, AC-WT-01, AC-WT-02, AC-WT-05, AC-WT-06, AC-WT-07, AC-WT-09, AC-WTREE-01, AC-WTREE-08, AC-WTREE-10, AC-WTREE-11, AC-WTREE-16, AC-AGENT-22, AC-AGENT-26, AC-AGENT-19, AC-AGENT-10, AC-NOTIF-01, AC-NOTIF-03, AC-NOTIF-04, AC-NOTIF-09, AC-NOTIF-10, AC-TRAY-13, AC-TRAY-18, AC-TRAY-23, AC-STAT-10, AC-STAT-14, AC-CLI-27, AC-CLI-28, AC-PROTO-40, AC-GIT-10, AC-GIT-14.

#### E2E-02 · An agent drives zookeepr while the window is closed

- **Setup:** E2E-01's project, with worktree `login-fix` running a fake `claude` whose script runs `cli` commands, and a plan for `codex` (emits `7577`, working, done).
- **Steps:**
  1. **Close the window.** `window close`. The window, renderer and atlases are dropped while the process stays (AC-TRAY-01). `zookeepr status` from the agent's terminal shows `app_attached:true`, `focused:false` and no `visible_terminal` (AC-CORE-41, AC-CORE-51).
  2. **The agent inspects.** It runs `cli worktree current`, which returns `login-fix` from `ZOOKEEPR_TERMINAL_ID` (AC-WTREE-29, AC-CLI-40). Its `hello.caller` carries the terminal and cwd (AC-CLI-09). `command -v zookeepr` is `$ZOOKEEPR_BIN_DIR/zookeepr`, in `<state>/terminal-bin` (AC-UPG-05, AC-PKG-25, AC-SHELL-20).
  3. **The agent creates.** It runs `cli worktree create api-fix --agent codex --prompt "add tests"`.
     - The command returns at once with `agent_terminal` (AC-AGENT-45).
     - Codex launches with the probed `--no-daemon` and the prompt as argv (AC-AGENT-24).
     - The headless grid is the last `display.set` grid (AC-AGENT-34), and `persistence` is reported (AC-AGENT-35, AC-CLI-26).
     - The app gets `upsert` events but no `focus_requested` (AC-PROTO-08, AC-PROTO-43, AC-CLI-14).
  4. **The agent waits and reads.** It runs `cli agent wait <t2> --until turn-end` while the test makes codex finish: `reason:"done"` (AC-CLI-28). `cli agent output <t2>` returns the screen text without resizing the PTY (AC-CLI-24).
  5. **Notify while tray-only.** The agent runs `cli notify "tests added"`, which returns `{shown:true}` tagged with the caller (AC-CLI-32). The tray-only app records a toast; codex's completion toast is recorded too (AC-NOTIF-08, AC-TRAY-15).
  6. **Reopen.** `tray open`. The tree shows `api-fix` with its codex tab. The bridge pid is unchanged, so there was no reconnect (AC-CORE-41). Attaching the codex tab paints a mirror equal to `test.screen_dump` (AC-PROTO-17).
  7. **Variant: no app.** `leave`, then the same agent commands. They all work with no app (AC-CLI-11), `focus` requests return `shown:false` and are not replayed when the app is relaunched (AC-CLI-14).
- **ACs:** AC-TRAY-01, AC-CORE-41, AC-CORE-51, AC-CLI-09, AC-CLI-11, AC-CLI-14, AC-CLI-24, AC-CLI-26, AC-CLI-28, AC-CLI-32, AC-CLI-40, AC-WTREE-29, AC-AGENT-24, AC-AGENT-34, AC-AGENT-35, AC-AGENT-45, AC-PROTO-08, AC-PROTO-17, AC-PROTO-43, AC-NOTIF-08, AC-TRAY-15, AC-SHELL-20, AC-UPG-05, AC-PKG-25.

#### E2E-03 · Close, keep running, reopen: repaint, scrollback, split escape

- **Setup:** a folder project and two shell tabs. Tab A runs `zk-emit --lines 5000`, then `zk-emit --split-corpus --hold-at <mid-CSI>`. Tab B is idle (it stays in the LRU).
- **Steps:**
  1. **Close.** `window close`: the window and its GPU resources are dropped while the process stays (AC-TRAY-01). A keeps producing output, and its OSC 2 title changes are coalesced into events (AC-VT-17). `zk-probe` in B gets exactly one DA1, DSR and `OSC 7501;?` reply each with the window closed (AC-VT-12) and with it open (AC-VT-13). OSC 10/11 colour queries are answered from the cached display facts (AC-VT-14).
  2. **Hold mid-sequence.** `zk-emit` stops after `ESC [ 3`, inside a CSI.
  3. **Reopen.** `tray open` (AC-TRAY-03) at a different window size.
     - The attach frames arrive in order: `PAINT_BEGIN` … `PAINT_END`, then live data (AC-PROTO-16).
     - The history holds `1`…`5000`, capped at 10,000 lines (AC-CORE-01, AC-VT-22).
     - The mirror equals `test.screen_dump` (AC-PROTO-17).
     - The size change goes through `RESIZE` and `SIZE_APPLIED`, and only the owner resizes (AC-PROTO-27).
  4. **Release the held sequence.** The suffix `1mHello` arrives. The mirror shows red `Hello`, never a literal `mHello` (AC-PROTO-18, AC-VT-20). Keys typed during the paint are delivered after `PAINT_END`.
  5. **LRU.** The hidden tab B parses but issues no paint calls (AC-TERM-09). Hidden for more than 10 s (`advance`), it frees its render state while its mirror stays attached; shown again, it paints the same screen and scrollback (AC-PERF-12).
  6. **App crash.** `AppDriver::kill()`.
     - The bridge exits within 1 s and the client count drops (AC-PROTO-35).
     - `app.view` is cleared (AC-PROTO-37).
     - A colour query is still answered from cached display facts (AC-PROTO-42).
     - Relaunch: `app.lock` is free and the new app is primary (AC-CORE-39); steps 3–4 repeat with equal results.
- **Windows:** pwsh tabs through the bundled ConPTY.
- **WSL:** steps 1–3 on a `wsl:` tab of a real distro (`e2e_03_wsl_close_reopen_full`, WSL1 in CI).
- **ACs:** AC-CORE-01, AC-TRAY-01, AC-TRAY-03, AC-PROTO-16, AC-PROTO-17, AC-PROTO-18, AC-PROTO-27, AC-PROTO-35, AC-PROTO-37, AC-PROTO-42, AC-VT-12, AC-VT-13, AC-VT-14, AC-VT-17, AC-VT-20, AC-VT-22, AC-CORE-39, AC-TERM-09, AC-PERF-12.

#### E2E-04 · Crash, auto-resume, safe mode, Resume all

- **Setup:** virtual clock; the app attached.
  - A shell with `cd <h>/src/app/sub`.
  - A second shell whose `last_cwd` is deleted before the crash.
  - A command tab `sh -c 'echo run >> <h>/marker; exec zk-test-block <pipe>'`.
  - Agents: `claude` (U1), `pi` (U2), `codex` that emitted `7577` (U3), and a second `codex` with no registration.
  - A terminal that exited with code 0, and one the user killed.
- **Steps:**
  1. **Crash and terminal loss.** `inst.daemon().kill9_with_holders()` kills the core and its PTY holders.
     - The app dims the screen and shows the disconnected banner (AC-STATE-08).
     - The bridge's stdout reaches EOF and the bridge exits within 1 s (AC-PROTO-35).
     - The stale socket is replaced only by the next lock holder (AC-CORE-06).
     - The app's reconnect autostarts the daemon; `core status` shows `start_class:"crash"` (AC-PERSIST-13).
     - The terminal created just before the kill is a record of the new daemon, and D41 resumes it: `pending`, then running (AC-PERSIST-14, one iteration; INT-05 loops it).
  2. **Resume order.** From `fake.log` and spawn records:
     - Both shells start before any agent; at most 2 agents are between launch and first output at any time (AC-RESUME-11).
     - Shell cwd follows the `last_cwd` → start cwd → home chain (AC-RESUME-09).
     - Claude gets exactly `["claude","--resume",U1]`, with no prompt and no typed bytes (AC-RESUME-01).
     - Pi gets `["pi","--session-id",U2]` (AC-AGENT-23).
     - Codex resumes U3 (AC-AGENT-40); the one without an id resumes `codex … resume --last`, labelled ambiguous (AC-RESUME-03).
     - The command tab comes back as a shell showing "not re-run", and `marker` keeps 1 line (AC-RESUME-10, AC-STATE-21).
     - Neither the exited nor the killed terminal is resumed (AC-RESUME-06, AC-RESUME-07).
     - Tabs show resuming, then running (AC-STAT-08). The banner clears and the mirrors resync (AC-STATE-10).
  3. **Failing resume.** The plan makes `pi`'s next resume exit 1 at once: `Backoff` with delays 1.5, 3, … on the virtual clock (AC-RESUME-15, AC-RESUME-16). Killing the daemon mid-backoff keeps the failure count (AC-RESUME-19). After 5 failures the app shows `resume_failed` (AC-STATE-15).
  4. **Crash loop.** Three `kill -9`s, each right after the daemon starts, within 5 virtual minutes.
     - The third start resumes nothing.
     - `welcome.safe_mode` and `zookeepr status` `core.safe_mode` are true, and lost terminals are `Stopped{safe_mode}` (AC-RESUME-20).
     - The app shows the safe-mode banner (AC-STATE-14). After `advance` past the fallback, it shows reconnect-failed copy while no core runs (AC-STATE-09).
  5. **Resume all.** `click term.banner:safe_mode` action sends `core.resume_all`. Safe mode is left and every lost terminal resumes (AC-RESUME-22). The CLI variant uses `zookeepr agent resume --all`, and `agent resume <t>` resumes a single one (AC-RESUME-23).
- **Windows:** step 1 terminates the core and PTY holders to model terminal loss. No fake `claude.exe` from the old tree is alive when the resume launches (AC-RESUME-24).
- **WSL:** step 1 and the resume of step 2 in a real distro (`e2e_04_wsl_crash_resume_full`, WSL1 in CI): `kill -9` of the in-distro core, the app's reconnect starts a new one through the deploy, and the shell and the fake agent resume.
- **PR fast tier:** steps 1–2 and 4–5; step 3 nightly.
- **ACs:** AC-CORE-06, AC-PROTO-35, AC-PERSIST-13, AC-PERSIST-14, AC-RESUME-01, AC-RESUME-03, AC-RESUME-06, AC-RESUME-07, AC-RESUME-09, AC-RESUME-10, AC-RESUME-11, AC-RESUME-15, AC-RESUME-16, AC-RESUME-19, AC-RESUME-20, AC-RESUME-22, AC-RESUME-23, AC-RESUME-24, AC-AGENT-23, AC-AGENT-40, AC-STATE-08, AC-STATE-09, AC-STATE-10, AC-STATE-14, AC-STATE-15, AC-STATE-21, AC-STAT-08.

#### E2E-05 · Reboot simulation

- **Setup:** `boot_id` = `{"id":"A"}`, virtual clock, `app.start_at_login = true` with the isolated autostart root `<h>/autostart/`. A shell, a blocked `claude` (U), and two earlier unclean starts recorded in the crash window.
- **Steps:**
  1. **Power-off.** `inst.simulate_reboot()` (the instance is built with `.boot_id("A")`):
     - SIGKILL (Windows: terminate) of the app, the bridges, the daemon and every terminal process;
     - rewrite `boot_id` to `{"id":"B","booted_ms":now-30s}`;
     - advance virtual time by 90 s.
  2. **Login start.** Launch the app with the exact command line from `<h>/autostart/zookeepr.desktop` (Windows: the Run value) plus `--e2e-control stdio`. It creates no window and shows the tray (AC-CORE-45, AC-PKG-20, AC-TRAY-24).
  3. **Classification.**
     - The autostarted daemon classifies the start as `reboot` (AC-PERSIST-12).
     - The two old entries are older than `booted_ms` and are cleared, so this start is not safe mode (AC-RESUME-21).
     - The shell and the agent resume with no window: `["claude","--resume",U]` (AC-RESUME-01).
     - The resumed agent's blocked report raises a tray-only toast (AC-NOTIF-08).
  4. **Open.** Clicking the toast opens the window on the agent's tab; the strip shows both resumed tabs, and the resumed shell takes keys (I12, I4).
  5. **Duplicate guard** (Linux without systemd). Run again, but keep the fake `claude` alive (it catches the SIGHUP the daemon's death sends through its PTY, `wait signal HUP`) and keep `boot_id` unchanged: `kill -9` of the daemon only. The agent becomes `Stopped{still_running}` and `fake.log` has no second claude launch (AC-RESUME-13).
- **WSL boot rule:** E2E-23.
- **ACs:** AC-PERSIST-12, AC-RESUME-01, AC-RESUME-13, AC-RESUME-21, AC-CORE-45, AC-PKG-20, AC-TRAY-24, AC-NOTIF-08.

#### E2E-06 · Upgrade and Restart core

- **Setup:** "old" daemons are started directly with `ZOOKEEPR_TEST_BUILD=0.0.1+0ld0ld00` from `<core>/0.0.1-0ld0ld00/`, and with `ZOOKEEPR_TEST_PROTO=N-1` for protocol cases. The app and CLI are the current build.
- **Steps:**
  - (a) **Build mismatch, idle.** The old core has 0 terminals. The app connects, sees `build ≠`, and sends exactly one `core.restart {if_idle:true}`. The core drains, the current build autostarts, and no banner remains (AC-STATE-12).
    - The new core runs from `<core>/<ver>-<hash8>/` (AC-UPG-01).
    - Its `started_ms` is ≥ the old pid's exit (AC-UPG-13).
  - (b) **Busy.** The old core has 2 live terminals.
    - `restart_if_idle` returns `busy`, the banner reads "Restart core (2 terminals keep running)", and pids are unchanged (AC-STATE-12, AC-STATE-23).
    - `zookeepr core restart --if-idle` also exits 1 `busy` (AC-UPG-10).
    - Confirming sends `{if_idle:false}`: the old core's terminals are persisted `lost`, then the new core plans them `pending` and resumes them, so they end up running (D41; AC-CLI-41, AC-RESUME-08).
  - (c) **Pending work.** 0 live terminals but a held `worktree.create` (`ZOOKEEPR_TEST_HOLD`), or an agent in `Backoff`: `restart_if_idle` is `busy`. Release the hold and the next check restarts.
  - (d) **Race.** 50 real races of `zookeepr terminal new` against `restart_if_idle`. Each run ends (spawn ok, restart busy) or (spawn busy, restart ok), and no spawned PTY pid dies (AC-UPG-09). The 1 000 seeded interleavings are a unit test.
  - (e) **Protocol mismatch.** The old core has proto N−1.
    - The app gets `refused`, enters Mismatch, and sends only management-envelope requests, never `events.subscribe` or `terminal.attach` (AC-UPG-11, AC-PROTO-10).
    - It shows the update banner (AC-STATE-13).
    - The current CLI exits 3 with `proto_mismatch` and the restart hint (AC-PROTO-14, AC-CLI-06).
    - `core status`, `core stop` and `core restart` work through the envelope (AC-UPG-12, AC-PROTO-11).
    - Confirm: the old core stops, the current one autostarts, the app connects, and the old core's terminals are resumed (D41, AC-RESUME-08).
  - (f) **Install-dir replacement.** The install-dir binary is replaced and then deleted while the daemon serves; both succeed, including on Windows with its exe lock (AC-UPG-02).
- **PR fast tier (Linux):** a, b, e.
- **ACs:** AC-UPG-01, AC-UPG-02, AC-UPG-09, AC-UPG-10, AC-UPG-11, AC-UPG-12, AC-UPG-13, AC-PROTO-10, AC-PROTO-11, AC-PROTO-14, AC-CLI-06, AC-CLI-41, AC-RESUME-08, AC-STATE-12, AC-STATE-13, AC-STATE-23.

#### E2E-07 · Worktree removal refusals and timeout

- **Setup:** a repo with worktrees `wt-clean` (with an unpushed commit), `wt-dirty`, `wt-locked`, and `wt-busy`. `wt-busy` has a shell, a `zk-test-block --ignore-hup` and a fake `claude`. A terminal in another worktree serves as the control.
- **Steps:**
  1. **Refusals.** Each case fails with exit 1:
     - the main checkout: `is_main_worktree`;
     - `wt-locked`: `locked_worktree`, even with `--force`;
     - `wt-dirty`: `dirty_worktree`, with counts `1 staged`, `1 unstaged`, `1 untracked`, `1 conflicted`.

     The same refusals appear as dialog errors in the app's remove dialog. After each one, `tree_digest`, the branch and `.git/worktrees/<id>` are unchanged, and every terminal keeps running (AC-WTREE-19).
  2. **Caller inside.** The fake `claude` in `wt-busy` runs `cli worktree remove current --force`: `caller_inside`, nothing changes (AC-CLI-43).
  3. **Timeout.** `ZOOKEEPR_TEST_HOLD=worktree.remove.wait_exit` makes the bounded 10 s wait see a terminal that has not exited; advance the virtual clock 10 s.
     - The result is `timeout`, and the shim log has no `worktree remove`.
     - The directory, branch, `.git/worktrees/<id>` and `tree_digest` are unchanged; the control terminal keeps running (AC-WTREE-21).
     - The CLI deadline covers the bounded phases; a stall beyond them gives `timeout` with the `op_…` id, and `op.result` returns the final result (AC-WTREE-27).
  4. **Successful removal.** Release the hold and remove `wt-busy` with `--force` from outside.
     - Its terminals have exited before git's `worktree remove` starts (AC-WTREE-21).
     - `--force` removes only ignored and untracked content as specified (AC-WTREE-20).
  5. **Branch handling.** Removing `wt-clean` keeps the branch and warns about the unpushed commit (AC-WTREE-22). `--delete-branch` uses a safe `-d` and keeps the default branch (AC-WTREE-23).
  6. **No automatic cleanup.** After all of this, the prunable entries and the leftover branches are still there (AC-WTREE-25).
  7. **Missing worktree on resume.** A worktree directory deleted outside zookeepr, followed by a crash: its terminals become `Stopped{worktree_missing}` and nothing spawns (AC-RESUME-12).
- **Windows (nightly):** the same refusals with `git.exe`. The leftover-path case runs in INT-12 (`worktree_remove.rs`), and removal next to a busy dev server runs in INT-12 and INT-16 (`worktree_matrix.rs`, M5.X3; results in `docs/windows-matrix.md`). Only the rows that need the Windows app, a real WSL distro or the desktop stay in the M5.X3 checklist.
- **ACs:** AC-WTREE-19, AC-WTREE-20, AC-WTREE-21, AC-WTREE-22, AC-WTREE-23, AC-WTREE-25, AC-WTREE-27, AC-CLI-43, AC-RESUME-12.

#### E2E-08 · Reuse an existing worktree

- **Setup:** `feat/y` is checked out by a plain `git worktree add <h>/elsewhere/y` that zookeepr does not know. `feat/z` is checked out in a zookeepr worktree.
- **Steps:**
  1. **Branch checked out outside zookeepr.** In the New worktree palette, type `feat/y`: no Create rows; the branch is listed first with "open worktree" end text (AC-WT-04, AC-WT-08). Enter returns `created:false, branch_created:false` with `path == <h>/elsewhere/y`.
     - The worktree joins the project tree.
     - Nothing is created under `app.worktrees/`, and the shim log has no `fetch` or `worktree add` (AC-WTREE-13).
  2. **CLI form with an agent.** `zookeepr worktree create z --existing feat/z --agent claude --prompt P` returns the existing worktree and starts the agent there (AC-AGENT-45).
  3. **New-branch name already taken.** `worktree create y2 --branch feat/y2` while `feat/y2` exists locally but is not checked out: `invalid_branch` with the hint `--existing feat/y2` (AC-WTREE-12).
  4. **Remote with a local twin.** `--existing origin/feat/q` when local `feat/q` exists uses the local branch (AC-WTREE-11, rule R9).
- **Golden** f3-reuse stays in the UI suite (AC-WT-13).
- **ACs:** AC-WTREE-11, AC-WTREE-12, AC-WTREE-13, AC-AGENT-45, AC-WT-04, AC-WT-08, AC-WT-13.

#### E2E-09 · Groups, aliases, icons and order survive restarts

- **Steps:**
  1. **Edit.** Through the Edit modal (`modal.name`, `modal.icon:<name>`, `modal.color:<swatch>`, `modal.btn:primary`):
     - a project alias, a Nerd Font icon by name and a colour (AC-PROJ-11, AC-PROJ-13);
     - a group `experiments` (AC-PROJ-18);
     - move a worktree into it (AC-PROJ-20);
     - a worktree alias; the branch stays visible (AC-PROJ-23).
  2. **Reorder** projects, worktrees and tabs through the palette reorder actions and a tab drag (AC-PROJ-27, AC-PROJ-28, AC-PERSIST-28).
  3. **Git untouched.** `git config --list --show-origin` and `.git/config` digests are unchanged (AC-PROJ-24).
  4. **Restart and crash.** `zookeepr core restart`, then everything is equal through both the CLI and the app tree. Advance past the 500 ms debounce, `kill -9`, and everything is equal again (AC-PROJ-25).
  5. **App relaunch.** Kill and relaunch the app: the selection and panel width come back from `ui.json`, and `envs/native.json` holds the edited tree (AC-PROJ-33).
  6. **Clear and remove.** Clearing the icon and colour (AC-PROJ-17) and removing the group, whose members become unassigned (AC-PROJ-21), also survive a restart.
- **ACs:** AC-PROJ-11, AC-PROJ-13, AC-PROJ-17, AC-PROJ-18, AC-PROJ-20, AC-PROJ-21, AC-PROJ-23, AC-PROJ-24, AC-PROJ-25, AC-PROJ-27, AC-PROJ-28, AC-PROJ-33, AC-PERSIST-28.

#### E2E-10 · Usage from fixture HTTP to auth hold

- **Setup:** `test-hooks` fixture transport scripted per provider:
  - Claude: 200 (5 h 42 %, weekly 18 %), 200, 429 with `Retry-After: 120`, then 200.
  - Codex: 401, 401, 401, then 200 after a credential change.
  - Copilot: a fake `gh` on the bootstrap `PATH`.

  Credential fixtures under `<h>/providers/` carry the sentinel token. Virtual clocks in the daemon and the app.
- **Steps:**
  1. **First fetch.** The window is visible and focused with `native` selected. The first fetch is at +1 s (AC-USE-27). The rail shows `42%` and the popover shows `5h 42% · wk 18%`; `usage.changed` fires only on change (AC-USE-38).
  2. **Cadence.** Advance 15 min: exactly one more call per provider (AC-USE-26).
  3. **Unwatched.** `window focus false`, advance 30 min: 0 calls (AC-USE-25). Refocus at +4 min 59 s: no call; at ≥ 5 min: one call (AC-USE-27).
  4. **Retry-After.** The Claude 429 arrives. ↻ inside the window returns `throttled … reason:"retry_after"` with 0 calls (AC-USE-30). After 120 s, ↻ sends.
  5. **Manual throttle.** A second ↻ within 30 s returns `min_interval` with 0 calls (AC-USE-32, AC-USAGE-07). A ↻ during a held automatic fetch joins it, so there is one call and both callers get the same readings (AC-USE-33).
  6. **Auth strikes.**
     - Three automatic Codex 401s put the provider in auth hold.
     - One manual refresh may send once; the next returns `auth_hold` (AC-USE-35).
     - The popover hides Codex's values and shows the reason (AC-USAGE-10).
     - Rewriting the credential file clears the hold.
  7. **Switches.**
     - `usage.codex.enabled=false`: `usage.refresh {provider:"codex"}` returns `usage_disabled` with 0 calls (AC-USE-34).
     - With the window hidden, a manual refresh still calls every enabled provider (AC-USE-31).
     - Providers are fetched in parallel; one hanging provider ends with `network` after the HTTP timeout and the others are returned (AC-USE-37).
  8. **Statusline.**
     - A fake `claude` launched with the injected `--settings` (AC-USE-01) pipes `rate_limits` into `zookeepr usage report-claude`; the daemon's reading updates (AC-USE-06).
     - OAuth polling is skipped while that reading is fresh (AC-USE-15).
  9. **Leaks and persistence.**
     - The sentinel appears in no frame, `usage.json`, `core.log` or artefact except the provider's own `http-requests.jsonl` (AC-USE-22).
     - The credential files are byte-identical and no refresh call was made (AC-USE-23).
     - Readings survive `core restart` via `usage.json` (AC-USE-44).
- **ACs:** AC-USE-01, AC-USE-06, AC-USE-15, AC-USE-22, AC-USE-23, AC-USE-25, AC-USE-26, AC-USE-27, AC-USE-30, AC-USE-31, AC-USE-32, AC-USE-33, AC-USE-34, AC-USE-35, AC-USE-37, AC-USE-38, AC-USE-44, AC-USAGE-07, AC-USAGE-10.

#### E2E-11 · Managed-terminal CLI without a reachable socket

- **Setup:** a running daemon and a shell terminal `t`. Each case runs `zookeepr project list` (and from M3 `zookeepr status`), both as a real command line typed into `t` and through `Cli::managed(&inst, &t)`.
- **Steps:**
  1. **`ENOENT`:** `ZOOKEEPR_SOCKET=<h>/run/missing.sock`.
  2. **`ECONNREFUSED`:** a stale socket file created by the testkit (bind, then close).
  3. **`EACCES`:** the socket path goes through a mode-000 directory. Tests never run as root (§2.12), so this case always runs.
  4. **`EPERM`:** FAULT point `connect.eperm` (§2.10).
- **Every case:**
  - exit 3, `error.code:"sandbox_denied"`, and a `hint` containing `escalated permissions` (AC-CLI-05, AC-SEC-07);
  - no `spawn.lock` taken, no `core serve` started, no `core.lock` or socket created for the bogus path, and the existing daemon's pid and start time are unchanged (AC-CORE-52);
  - the M3 `zookeepr status` form behaves the same (AC-SEC-17).
- **Reporter:** `printf '{}' | zookeepr usage report-claude` with no daemon exits silently and autostarts nothing (AC-CORE-53, AC-USE-10).
- **Control:** the identical missing and stale socket with `ZOOKEEPR_SOCKET` unset autostarts exactly one daemon (AC-CORE-03), which replaces the stale socket file left by a `kill -9` (AC-CORE-06).
- **Windows:** cases 1, 2 and 4.
- **ACs:** AC-CLI-05, AC-SEC-07, AC-SEC-17, AC-CORE-03, AC-CORE-06, AC-CORE-52, AC-CORE-53, AC-USE-10.

#### E2E-12 · Agents page

- **Setup:** a git repo project (for the inertness check) and fake `claude`, `codex` and `pi`; the app starts with no answer on record (`AppDriver::launch_unasked`; every other journey starts after a "Not now").
- **Steps:**
  1. **Nothing written before the answer.** The question `Set up your agents?` shows. Add the project, create a worktree with an agent, restart the core: no file under `<h>/skills/`, no hook under `<h>/providers/` (AC-SKILL-11, AC-SKILL-23, AC-PANEL-48).
  2. **Choose.** The page opens with one row per harness, none for omp, all Not set up (AC-SKILL-18, AC-SKILL-22, AC-PANEL-35).
  3. **Set up.** On `claude`: skill and session hook of that agent alone; Set up (AC-SKILL-13). `zookeepr skill install` changes nothing then.
  4. **Update setup.** The skill of an earlier build reads Setup outdated; Update setup makes it current (AC-SKILL-14).
  5. **Set up all, Remove.** Codex and Pi get theirs; removing Codex keeps the skill they share, removing Pi takes it (AC-SKILL-15, AC-SKILL-24, AC-PANEL-51).
  6. **Edited by you.** Append a line: the row reads Edited by you, the CLI verbs exit 1 with `conflict`, Remove and Set up take and bring the hook alone, and the file is byte-identical (AC-SKILL-16, AC-SKILL-17, AC-SKILL-26).
  7. **Next core.** After a core restart what was removed stays removed and nothing is asked (AC-SKILL-23, AC-SKILL-24).
  8. **Unwritable root.** `chmod 500 <h>/skills/claude`: Set up all fails only that agent, with the reason (AC-SKILL-21, AC-SKILL-27).
  9. **Repo untouched.** The repo's `tree_digest` is unchanged throughout (AC-SKILL-08).
- **Per-environment homes:** E2E-20.
- **ACs:** AC-SKILL-08, AC-SKILL-11, AC-SKILL-13, AC-SKILL-14, AC-SKILL-15, AC-SKILL-16, AC-SKILL-17, AC-SKILL-18, AC-SKILL-21, AC-SKILL-22, AC-SKILL-23, AC-SKILL-24, AC-SKILL-26, AC-SKILL-27, AC-PANEL-35, AC-PANEL-48, AC-PANEL-51.

#### E2E-13 · Windows: ConPTY, job objects, breakaway

Runs on `windows-2025` with `ZOOKEEPR_ALLOW_ELEVATED=1`.
- **Steps:**
  - (a) **Topology.** Launch the app.
    - Its job has `KILL_ON_JOB_CLOSE | BREAKAWAY_OK` and holds only bridges (AC-CORE-34).
    - The daemon is outside it (`IsProcessInJob` false; AC-CORE-30, AC-WSL-10).
    - The daemon runs from the versioned copy with `conpty\` and the VT DLL (AC-PTY-22, AC-UPG-01). The bundled `conpty.dll` is loaded by full path (AC-PTY-20).
    - A pwsh tab passes OSC 7/133/7501/9 (AC-PTY-01, AC-SHELL-04). The probe gets one reply each (AC-PTY-02).
    - `cmd /c echo` output arrives promptly and close does not deadlock (AC-PTY-29). Resize reaches the pseudoconsole (AC-PTY-30).
  - (b) **Inbox ConPTY.** `ZOOKEEPR_TEST_CONPTY=inbox`: the welcome warning is `conpty_inbox`, and the environment tooltip says "Status degraded (inbox ConPTY)" (AC-PTY-21, AC-STATE-17).
  - (c) **Close a tab.** Closing a tab whose pwsh started a `zk-test-block` grandchild kills that job tree only; the other tab lives (AC-PTY-23). Ctrl+C reaches the foreground program only (AC-PTY-25).
  - (d) **App killed.** `TerminateProcess` on the app: the app's job closes, the bridges die, and the daemon and terminals live (AC-CORE-34, AC-PROTO-35). The bridge's handles do not keep pipes open (AC-CORE-32).
  - (e) **Core and holder loss.** A core-only kill preserves the terminal tree; terminating the core and PTY holders ends it (AC-CORE-33, AC-PTY-24). The next start resumes without a duplicate `claude.exe` (AC-RESUME-24).
  - (f) **Launcher jobs.** The app runs inside a test outer job with `KILL_ON_JOB_CLOSE` and without `BREAKAWAY_OK`: the native core still starts, outside the app's job but inside the outer one, and reports `persistence:"degraded"` with "won't survive closing" (AC-WSL-11). A bridge started directly in a job without `BREAKAWAY_OK` fails with `breakaway_denied` and never leaves a daemon running (AC-CORE-31); the app's banner for that error is AC-STATE-18.
  - (g) **Harness resolution (M3).** A real `.exe` is preferred over `.cmd` (AC-AGENT-36). An npm shim resolves to its node entry (AC-AGENT-37). Shim-only prompt limits fail closed (AC-AGENT-38). A long prompt works with a real exe (AC-AGENT-39).
  - (h) **Install dir.** The install-dir exe can be replaced while the daemon runs (AC-UPG-02).
- **PR:** a, c, e. **Nightly:** all.
- **Manual remainder:** launch from Explorer, Windows Terminal and VS Code (AC-CORE-34, AC-WSL-10 manual parts).
- **ACs:** AC-CORE-30, AC-CORE-31, AC-CORE-32, AC-CORE-33, AC-CORE-34, AC-PTY-01, AC-PTY-02, AC-PTY-20, AC-PTY-21, AC-PTY-22, AC-PTY-23, AC-PTY-24, AC-PTY-25, AC-PTY-29, AC-PTY-30, AC-WSL-10, AC-WSL-11, AC-AGENT-36, AC-AGENT-37, AC-AGENT-38, AC-AGENT-39, AC-RESUME-24, AC-STATE-17, AC-STATE-18, AC-UPG-01, AC-UPG-02, AC-PROTO-35, AC-SHELL-04.

#### E2E-14 · 100 MB through a visible tab

- **Setup:** real clock. `zk-emit --ansi-mix 100M --seed 7 > <h>/flood.bin` (10 MB at PR scale). The app is visible and focused on tab A; tab B is a hidden LRU tab with a second, deliberately slow `TestApp` viewer attached.
- **Steps:**
  1. `type "cat <h>/flood.bin\n"` in A.
  2. While it runs, open and close the palette every 500 ms: each keystroke is reflected in `query` within 250 ms. That is a CI-relaxed functional bound; the ≥ 30 fps budget is measured by `just perf`, AC-PERF-09, AC-BUD-12.
  3. No app UI-thread stall exceeds 250 ms (from `perf` counters).
  4. Every live DATA payload is ≤ 64 KiB (AC-PROTO-05). The slow viewer never blocks the PTY reader (AC-PROTO-22): it gets recovery paints with no history once it is more than 4 MiB behind (AC-PROTO-21, AC-VT-27).
  5. After `cat` ends:
     - A's mirror equals `test.screen_dump` (AC-PROTO-17);
     - the scrollback is ≤ 10,000 lines, and daemon RSS stays within the per-terminal cap plus 15 MB (AC-VT-22);
     - Ctrl+C during a second run stops it promptly (on Windows that run is typed into `cmd.exe`, DECISIONS 2026-12-18: PowerShell/PowerShell#28299).
- **WSL:** steps 1, 4 and 5's screen check through a WSL bash tab (`e2e_14_wsl_flood_full`, 10 MB at `pr` scale; WSL1 in CI): the flood crosses the `wsl.exe` bridge.
- **ACs:** AC-PROTO-05, AC-PROTO-17, AC-PROTO-21, AC-PROTO-22, AC-VT-22, AC-VT-27, AC-PERF-09, AC-BUD-12 (functional precheck; the budget numbers are recorded by `just perf`).

#### E2E-15 · Attention across environments

- **Setup:** two environments in one app, a fake `claude` in each:
  - **Linux:** `native` plus a pseudo-WSL environment `wsl:Fake`, which is a second real daemon in its own instance root reached through `ZOOKEEPR_TEST_ENVS` (`e2e_15_attention_across_envs`).
  - **WSL:** `native` plus a real distro (`e2e_15_wsl_attention_full`: steps 1, 3 and 5).

  The window is focused on a native shell; the agents run unfocused (no `--focus`) and report through their control channels, one change at a time, so their order is known.
- **Steps:**
  1. **Blocked in both environments.** `wsl:Fake`'s agent blocks, then a native agent; a second native agent is done. Attention lists blocked oldest first across both environments, then done-unseen (AC-PANEL-20); the title is `(2) zookeepr` and each rail badge reads `1` (AC-RAIL-07, AC-NOTIF-10, AC-TRAY-23). The distro's agent raised a toast though native is shown and focused (AC-NOTIF-13).
  2. **Overflow.** Two rows and `+1` are drawn; clicking `+1` lists the third item in the palette (AC-PANEL-21).
  3. **Agreement.** The Agents list holds both environments' agents (AC-PANEL-25), each in the state its daemon's `agent list` reports (AC-AGENT-19); the tab and tree glyphs agree (AC-STAT-14).
  4. **Switching.** Activating the distro's toast shows its environment, worktree and tab (AC-NOTIF-13); a click on native's Attention row shows native, its worktree and that tab (AC-PANEL-22).
  5. **Seen.** An error in native's hidden agent counts as blocked (`(2)`); once it and the done agent are shown in the focused window they are seen in the daemon, the title reads `(1) zookeepr`, native's badge is gone and the distro's stays `1`.
  6. **Disconnect.** `wsl:Fake`'s daemon is killed and kept down (its `spawn.lock` held): its count leaves the title (`zookeepr`) and its badge goes (AC-RAIL-07), its rows leave Attention, while Agents keeps its cached agent (I10, I11).
  7. **Reconnect.** With the lock released the app's reconnect starts a new core, which resumes the agent; Attention has no duplicate, and the title and every agent's state match both daemons' `agent list` again.
- **ACs:** AC-PANEL-20, AC-PANEL-21, AC-PANEL-22, AC-PANEL-25, AC-RAIL-07, AC-NOTIF-10, AC-NOTIF-13, AC-TRAY-23, AC-STAT-14, AC-AGENT-19.

#### E2E-16 · Lifecycle and quit semantics

- **Setup:** Linux uses `FakeSessionBus`, with a fake StatusNotifierWatcher for the tray-host cases and without it for the no-host case. Windows uses the recording PlatformServices.
- **Steps:**
  1. **Tray menu.** `window close`, then the tray menu is Open zookeepr, Settings and Quit zookeepr (stops terminals) (AC-TRAY-02).
  2. **Second launch.** It sends `app.activate` through the native core; the first app shows its window, and the second exits 0 (AC-CORE-38, AC-TRAY-25).
  3. **The app ends without Quit.** `leave`: the app exits 0 and every bridge exits, while each daemon keeps its pid and terminals (AC-CORE-42). A later blocked status raises no notification (AC-TRAY-21).
  4. **Quit.** Relaunch, then `tray quit`: the question names the blocked agent alone (AC-MODAL-40); each core gets `core.stop {resume:true}`, terminals become `Lost`, and the daemons exit (AC-CORE-43). The next app start resumes the agent with its session, and the shell, in their tabs (AC-RESUME-39).
  5. **No tray host.** Without the watcher, `window close` quits the app and the cores keep running (AC-CORE-44, AC-TRAY-04).
  6. **Idle exit.** Only exited terminals remain (AC-CORE-14), plus a keeper-role and a reporter-role connection (AC-CORE-12), plus a CLI killed mid-request (AC-CORE-15). Advance 60 s virtual: the daemon exits 0 with `clean_exit:true` and the idle-exit log line (AC-CORE-16).
  7. **`core stop` shapes.** `zookeepr core stop` returns `{stopped:true, terminals:N}` (AC-CORE-17, AC-CLI-18), and the next start resumes them; after `core stop --no-resume` it resumes nothing (AC-RESUME-07).
  8. **App crash.** `kill -9` of the app frees `app.lock` (AC-CORE-39).
- **ACs:** AC-CORE-12, AC-CORE-14, AC-CORE-15, AC-CORE-16, AC-CORE-17, AC-CORE-38, AC-CORE-39, AC-CORE-42, AC-CORE-43, AC-CORE-44, AC-TRAY-02, AC-TRAY-03, AC-TRAY-04, AC-TRAY-21, AC-TRAY-25, AC-MODAL-40, AC-RESUME-07, AC-RESUME-39, AC-CLI-18.

#### E2E-17 · Isolation of a full product run

- **Setup:** the fake HOME's sentinel dirs are read-only and fingerprinted, and the strace fs audit (`FsAudit`) is installed.
- **Steps:**
  1. **Run everything.** In one instance: app, project, worktree, agent spawn, skills install, a usage refresh and a reporter post (M4), `core restart`, and app quit.
     - The fs audit shows no access outside `<h>` except system paths on the allowlist (AC-ENV-11, AC-ENV-19).
     - The sentinels are unchanged.
     - No harness configuration is written (AC-AGENT-16).
     - The isolated flags have their defaults (AC-ENV-12).
  2. **Shared layout.** The daemon's `core.status.paths` equals the layout that the CLI and the app resolve (AC-ENV-03).
  3. **Two homes side by side.** Two instances with the same basename run at the same time with distinct pids, sockets, locks and unit names (AC-ENV-13).
  4. **Spaces and non-ASCII.** A home named `zk home/тест-🦒` works end to end, through CLI verbs too (AC-ENV-16, AC-ENV-20).
  5. **Autostart and units.** Autostart registration is written only under `<h>/autostart/` (AC-PKG-19). No persistent systemd unit or Run entry for `zookeepr` exists afterwards (AC-WSL-55).
- **ACs:** AC-ENV-03, AC-ENV-11, AC-ENV-12, AC-ENV-13, AC-ENV-16, AC-ENV-19, AC-ENV-20, AC-PKG-19, AC-WSL-55, AC-AGENT-16.

#### E2E-18 · Two environments, sessions and dialogs under the app invariants

- **Setup:** two git-fixture instances; the second is the pseudo distro `wsl:Fake` (`pseudo_env`, §2.6). The §2.14 invariants are checked after every step. One test per path:
- **Steps:**
  1. **Round trip** (`e2e_18_env_round_trip_keeps_the_tab_live`). Both environments in the rail (AC-RAIL-03). Add the project by mouse, click its worktree, open a shell and run `echo zk$((6*7))`. Click the distro: its own tree; a shell there. Click native: the same tab, its output still there, and a new command prints (AC-RAIL-14, AC-TERM-08, AC-PROTO-25). The same back in the distro.
  2. **Toast after a switch** (`e2e_18_toast_after_env_switch_lands_live`). `zookeepr notify` from a native shell with the window unfocused, switch to the distro, click the toast: native, that tab, live input (AC-NOTIF-09, AC-NOTIF-13). Then the reverse direction.
  3. **Every dialog by mouse** (`e2e_18_every_dialog_button_by_mouse`). A working fake agent's tab `×`: Cancel, then Close tab (AC-TABS-13, AC-TABS-20, AC-MODAL-27, AC-MODAL-28). Remove a worktree: Cancel, Remove from list, Delete with the branch checkbox (AC-MODAL-38). A dirty worktree: Discard uncommitted changes? Cancel, then Discard and delete. The project row's `⋯` menu: click Remove project…, Cancel (AC-TREE-12). Remove project: Cancel, Remove project. Quit zookeepr while a program runs: Cancel; Quit, keep them running leaves the core as it is; then Quit stops it (AC-TRAY-03, AC-MODAL-40).
  4. **Dialog across a session switch** (`e2e_18_dialog_then_session_switch`). A working agent's close dialog in native, then a toast click into the distro: the dialog is gone and nothing was closed in either environment. A close dialog, then a click on the rail through its scrim: the dialog cancels and the environment stays (AC-MODAL-29). A close dialog whose tab closes under it: the dialog goes.
  5. **Add project paths** (`e2e_18_add_project_relative_and_home`). `code/app` resolves against the environment's home; `~/` completes the home's folders and `~/code/lib` is added; both stored absolute (AC-STATE-02, AC-STATE-24).
  6. **No tab without a project** (`e2e_18_no_tab_without_a_project`). With no project, the new-tab chords and `+` open no tab and the core has no terminal (AC-STATE-01, AC-STATE-05, AC-TABS-25). A project's tab closes when the project is removed.
- **ACs:** AC-RAIL-03, AC-RAIL-14, AC-STATE-01, AC-STATE-02, AC-STATE-05, AC-STATE-24, AC-TERM-08, AC-PROTO-25, AC-NOTIF-09, AC-NOTIF-13, AC-TABS-13, AC-TABS-20, AC-TABS-25, AC-TREE-12, AC-MODAL-27, AC-MODAL-28, AC-MODAL-29, AC-MODAL-38, AC-MODAL-40, AC-TRAY-03.

#### E2E-30 · Two environments across focus requests, a stopped distro, the window's lifecycle and a core restart

- **Setup:** two git-fixture instances; the second is the pseudo distro `wsl:Fake` (`pseudo_env`, §2.6; listed stopped with `stopped: true`). The §2.14 invariants are checked after every step. One test per path:
- **Steps:**
  1. **Focus from the other environment** (`e2e_30_focus_from_the_other_env`). Native shows a shell. The distro's CLI `terminal new --worktree` without `--focus` changes neither the environment, the worktree, the tab nor focus, and typed keys still reach the native shell (AC-KEY-11, I24). With `--focus` in the distro's second worktree the app shows the distro, that worktree and the new tab, live, and native keeps no attachment (AC-KEY-12, AC-RAIL-14). Tray-only with native selected, `--focus` in the distro's main worktree opens the window on the distro, that worktree (not the one it had current) and the tab, with the unfocused tab beside it (AC-KEY-12, AC-TRAY-01).
  2. **Stopped distro** (`e2e_30_stopped_env_snapshot`). A first run leaves a shell in each environment and Quits; the distro's core is killed. Relaunched with the distro listed stopped: no core starts for it (AC-STATE-06). Clicked, it shows its cached project, worktree and tab with the notice (AC-STATE-25). New tab, close and Remove project reach no core: the distro stays stopped and native's terminals and projects are unchanged. One click on the banner's Start connects the distro, and its shell, resumed, takes input (AC-STATE-34).
  3. **Close and reopen with two environments** (`e2e_30_close_reopen_two_envs`). Window close: both bridges stay, neither environment keeps an attachment, each core still counts the app, unfocused with no visible terminal (AC-TRAY-01, AC-CORE-41, I5, I16). Open: the distro's tab with its history, live, and native's tab live too, on the same bridges (AC-TRAY-03). App `kill -9`: both bridges end and both cores drop the app; the relaunch shows the distro's tab, live (AC-CORE-39, AC-RAIL-19).
  4. **Core restart beside a live tab** (`e2e_30_restart_core_keeps_the_other_env_live`). The distro shows a shell while `zookeepr core restart` replaces native's core: the distro's tab keeps echoing, its core keeps its pid, no connection banner shows (AC-TERM-08). Back in native, its shell was resumed by the new core and takes input (AC-RAIL-14, AC-CLI-41).
- **ACs:** AC-KEY-11, AC-KEY-12, AC-RAIL-14, AC-RAIL-19, AC-TRAY-01, AC-TRAY-03, AC-STATE-06, AC-STATE-25, AC-STATE-34, AC-TERM-08, AC-CORE-39, AC-CORE-41, AC-CLI-41.

#### E2E-32 · Resume and CLI spawns through the app

- **Setup:** the real app against the real daemon (§2.6), the §2.14 invariants checked after every step. One test per path:
- **Steps:**
  1. **Crash under a visible shell** (`e2e_32_crash_resume_takes_keys`). A shell tab (visible) and a fake `claude` (U) in a folder project. `kill -9` of the daemon while the test holds `spawn.lock`: the tab stays, frozen; `zkfrozen` typed now is not sent (AC-STATE-08). Release the lock: the replacement starts `crash` (AC-PERSIST-13), the same tab's shell resumes, repaints and echoes typed keys (I4, AC-STATE-10), and `zkfrozen` never reaches the shell, on the app's screen or in `terminal read` (I23). The agent resumes with exactly `["--resume",U]` and no typed bytes (AC-RESUME-01); both tabs stay live by mouse.
  2. **No focus steal** (`e2e_32_cli_spawns_never_steal_focus`). Two environments (§2.6 `wsl:Fake`). While keys are typed one at a time into the visible shell, the CLI runs `terminal new` in the same worktree, in another worktree, in the other environment, and `agent spawn` in the same worktree: the environment, tree selection, visible tab, keyboard focus and window stay as they were, no window request is made, and every key shows in the shell (I24, AC-KEY-11).
- **ACs:** AC-PERSIST-13, AC-RESUME-01, AC-STATE-08, AC-STATE-10, AC-KEY-11.

#### E2E-31 · Overlays by mouse under the app invariants

- **Setup:** git-fixture instances with the fake `claude`; the palette and window-close tests add the pseudo distro `wsl:Fake` (§2.6). Every overlay is driven by hit-tested clicks (`click_shown`); a scrim click lands on a rail button, tree row or tab beside the overlay's box. The §2.14 invariants run after every step, and I9 is also checked on buttons the window clips (`mouse_steps::buttons_reachable`). One test per path:
- **Steps:**
  1. **Close dialog** (`e2e_31_close_dialog_by_mouse`). A working fake agent's `×` opens the dialog (AC-TABS-13, AC-TABS-20, AC-MODAL-26, AC-MODAL-27). A click on Cancel, a click on the scrim (nothing under it acts) and Escape each keep the tab and its program (AC-MODAL-29). In a 960×540 window the buttons stay inside and Cancel still resolves it. A click on Close tab removes the tab and the core's terminal and kills the agent.
  2. **Remove worktree** (`e2e_31_remove_worktree_by_mouse`). The row's `⋯` → a click on Remove worktree… (AC-TREE-12); its scrim removes nothing; Remove from list hides the row and keeps the folder, git worktree and branch; Delete worktree on a clean worktree removes the folder and keeps the branch; on a dirty one the discard dialog's Cancel keeps it and Discard and delete removes it (AC-MODAL-38).
  3. **Remove from list while a program runs** (`e2e_31_remove_from_list_with_running_tabs`). A worktree with an idle shell and one running `zk-test-block`: Remove from list asks Close a running program? naming it; Cancel keeps everything; confirming closes both terminals and stops the program, hides the row and keeps the folder and branch (D35, user 2026-12-15).
  3b. **Busy agents** (`e2e_31_remove_worktree_with_busy_agents`; consistency fix 2026-12-16). `worktree remove` of a worktree whose agent is blocked is refused `busy` and changes nothing. Remove from list on a worktree with a working agent asks Close a working agent? (AC-TABS-20); Cancel keeps it; confirming stops the agent and keeps the folder and branch. Delete worktree on the blocked one, made dirty, asks Close an agent that waits for you?, then the discard question, whose Cancel keeps the worktree and the agent running (the core refuses `dirty_worktree` before it stops anything); deleting again and discarding stops it and deletes the folder, keeping the branch (AC-MODAL-38).
  4. **Across a window close and a daemon kill** (`e2e_31_overlay_across_window_close_and_daemon_kill`). A close dialog, the palette and the Edit modal, each open as the window closes, are gone when the tray reopens it, and nothing was closed in either environment (AC-TRAY-01, AC-MODAL-28). A close dialog, then `kill -9` of its daemon (spawn.lock held): the dialog goes while disconnected (AC-STATE-08); after the reconnect the terminal is listed again and the distro is untouched (I8).
  5. **Palette** (`e2e_31_palette_by_mouse`). A scrim click closes the palette and the terminal takes keys (AC-PAL-11, AC-TERM-08). The menu of `+`: a press beside it opens nothing, a click on Claude Code opens that tab as Enter on Shell opens a shell (AC-TABS-21, AC-MENU-03). A row's `⋯` menu: a press beside it closes it, Enter on Edit… and a click on it both open the modal (AC-MENU-04). The search: its scrim jumps nowhere, a click on the distro's shell switches there and Enter switches back (AC-PAL-15, AC-PAL-18).
  6. **Edit project** (`e2e_31_edit_project_by_mouse`). From the row's `⋯`: a click on an icon and a swatch, then Save, stores both (AC-MODAL-09, AC-MODAL-12); Cancel, a scrim click and Escape save nothing (AC-MODAL-29); in a 960×540 window Save and Cancel stay inside and Save still saves (AC-MODAL-01).
- **ACs:** AC-TABS-13, AC-TABS-20, AC-TABS-21, AC-MODAL-01, AC-MODAL-09, AC-MODAL-12, AC-MODAL-26, AC-MODAL-27, AC-MODAL-28, AC-MODAL-29, AC-MODAL-38, AC-TREE-12, AC-TRAY-01, AC-STATE-08, AC-TERM-08, AC-PAL-11, AC-PAL-15, AC-PAL-18, AC-PAL-24, AC-MENU-03, AC-MENU-04.

#### E2E-33 · Paths and projects

- **Setup:** git-fixture instances; the UNC test adds the pseudo distro `wsl:Fake` (§2.6). The §2.14 invariants run after every step. One test per path:
- **Steps:**
  1. **Add project path forms** (`e2e_33_add_project_path_forms`). In the palette's Add project step: `app` (a relative name resolves at the environment's home), `~/repo`, `~/code/lib/` and `~/code/../dots/./` (trailing separator and dot segments cleaned), and `~` itself are each added once, in the native environment, with one absolute path in the environment's syntax (I19: `workspace.json` holds no `~`, dot segment or trailing separator); `repo/`, `./repo` and `~/repo/.` are the first spelling again and add nothing; a folder that is not there is refused with the step still open and its message under the field (AC-STATE-02, AC-STATE-24, AC-PROJ-04). Windows adds `c:/…/x/` as `C:\…\x`, takes the same folder in another case as the same project and refuses `/src/x` (no drive); Linux refuses `c:/src/x` as a Windows path (AC-PROJ-06, AC-PROJ-32).
  2. **A UNC path routes to its distro** (`e2e_33_unc_path_routes_to_its_distro`). With native selected, `\\wsl$\Fake\…` is added in the distro's core with its Linux path, not in native's, and the environment stays (Linux hosts); `\\wsl$\Absent\…` is refused in both cores (AC-PROJ-32, AC-STATE-24).
  3. **The CLI half of no terminal without a project** (`e2e_33_cli_no_terminal_without_a_project`). With no project, `terminal new` and `agent spawn` are refused `not_in_project` with the `project add` hint, also with `--cwd` outside every project, and the window has no tab. With a project, a cwd beside its worktrees is still refused and one inside a worktree is placed there. `worktree.hide` closes the hidden worktree's terminals and its strip; `project remove` closes every terminal in the project and empties the window, leaving the folder, and a terminal is refused again (AC-CLI-21, AC-STATE-01, AC-MODAL-38, AC-PROJ-09).
- **ACs:** AC-STATE-01, AC-STATE-02, AC-STATE-24, AC-PROJ-04, AC-PROJ-06, AC-PROJ-09, AC-PROJ-32, AC-CLI-21, AC-MODAL-38.

#### E2E-34 · A German keyboard

- **Setup:** one git-fixture instance with a project of two worktrees; the app is launched with `ZOOKEEPR_TEST_KEYBOARD_LAYOUT=de` and the journey presses keys with `press`, by the US key at their place (§2.6). A shell tab reports the first key it reads (`keys_steps::arm_reader`). The §2.14 invariants run after every step, and a hidden tab's screen must stay byte-identical (I7). One test:
- **Steps** (`e2e_34_german_layout_chords`):
  1. **AltGr is text.** `AltGr+Q E 7 0 ß +` type `@ € { } \ ~` into the visible shell; no chord fires and no tab opens (AC-KEY-03).
  2. **An unbound chord reaches the program.** `Ctrl+Shift+7` arrives as `Ctrl+/` and the program reads that key (AC-KEY-03).
  3. **Zoom.** `Ctrl++` (the `+` key), `Ctrl+=` (`Ctrl+Shift+0`) and `Ctrl+-` (the `-` key) zoom the terminal and the next key the program reads is its own `x`; `Ctrl+0` resets (AC-KEY-02).
  4. **By position.** `Ctrl+Shift+]` (the German `+` key) selects the next worktree and `Ctrl+Shift+1` opens a shell in it, which the core places in that worktree (AC-KEY-10, AC-TABS-25).
  5. **The `Ü` key.** `Ctrl+Shift+[` selects the previous worktree (Windows delivers `Ctrl+Ü`, Linux `Ctrl+{` typing `Ü`; AC-KEY-10).
- **ACs:** AC-KEY-02, AC-KEY-03, AC-KEY-10, AC-TABS-25.

#### E2E-35 · Errors are seen and can be worked through

- **Setup:** one instance whose home's name is a planted project name. `workspace.json`, `ui.json` and their `.bak` hold valid JSON of the wrong shape with a project name, a prompt, a token and an account in it. The §2.14 invariants run after the steps. One test:
- **Steps** (`e2e_35_errors_seen_and_cleared`):
  1. **Logged and counted.** Core and app each log their two damaged files as errors; `rail.errors` shows 4 (AC-ERR-01, AC-ERR-05).
  2. **The list.** A click on the count lists the four and takes the count away. Each report is an address of at most 2000 bytes; no row or address holds a planted word (AC-ERR-04 to AC-ERR-06).
  3. **Again.** The app is killed, the core stopped, the files damaged again: the four now count 2 and the crash of the app is a fifth (AC-ERR-02, AC-ERR-05).
  4. **The CLI.** `zookeepr errors` gives each with its log lines; its text, its JSON and both files hold no planted word (AC-ERR-03, AC-ERR-04).
  5. **Clear.** `zookeepr errors --clear` empties the list and the one open in the window, opened from the settings page (AC-ERR-03, AC-ERR-05).
- **ACs:** AC-ERR-01, AC-ERR-02, AC-ERR-03, AC-ERR-04, AC-ERR-05, AC-ERR-06.

#### E2E-36 · Update now

- **Setup:** Linux. The binaries under test are installed by `dist/install.sh` into `<h>/test/share`; `ReleaseServer` (testkit) stands in for GitHub through `ZOOKEEPR_UPDATE_URL`. The newer release holds the same binaries with the last character of their version raised in place, so the app that starts is a real one of another version and build. One test:
- **Steps** (`e2e_36_update_with_an_open_terminal`):
  1. **Told quietly.** The first check finds the release: the rail's button, no card and no notification (AC-PKG-30, AC-RAIL-24).
  2. **A broken download.** The archive's connection ends half way: the card says so, the installed version stays, the download is gone (AC-PKG-31, AC-STATE-27).
  3. **Update now.** With a shell open the app replaces itself: the new files, the same core and shell process, input and output in the same tab (AC-PKG-31, AC-PKG-32). The driver follows the new app on the same control channel (`AppDriver::wait_replaced`).
  4. **In short once.** The card opens by itself, and not again after the next start (AC-STATE-27).
- **ACs:** AC-PKG-30, AC-PKG-31, AC-PKG-32, AC-RAIL-24, AC-STATE-27.

#### E2E-37 · Agents are updated before their sessions come back

- **Setup:** FAKE `claude` 2.1.356, 2.1.360 at a stand-in for its publisher, an updater that waits for the test; a shell and two idle agents in one worktree. Two tests:
- **Steps** (`e2e_37_update_before_the_restore`):
  1. **The question.** Core and PTY holder are killed: the shell is back, one dialog names Claude Code, both versions and 2 sessions, and no agent has started (AC-RESUME-37, AC-MODAL-39).
  2. **Update and resume.** The updater runs alone; once it ends both agents start with `--resume <id>` in their tabs, once each, and the installed version is the new one (AC-RESUME-37, AC-MODAL-39).
  3. **Current.** After the next loss they resume without a question or another updater (AC-RESUME-37).
- **Steps** (`e2e_37_update_with_sessions_open`):
  1. **The wait.** One agent works: `Update and resume` on the Agents page ends nothing, and `Cancel` calls it off (AC-AGENT-54, AC-PANEL-57).
  2. **The update.** Both idle for 5 s: they end, the updater runs alone, and both come back in the same tabs; the shell kept running (AC-AGENT-54, AC-PANEL-57).
- **ACs:** AC-RESUME-37, AC-AGENT-54, AC-MODAL-39, AC-PANEL-57.

#### E2E-38 · A Linux server, from adding it to removing it

- **Setup:** Linux. The testkit's `sshd` (§2.15) as the server `box`, with a repository and a FAKE `claude` of its own; the app's `ssh` is the client that knows it. Skipped where there is no `sshd`.
- **Steps** (`e2e_38_a_server_from_adding_to_removing`):
  1. **Add.** `+` on the rail, the address, Enter: one question whether zookeepr may be set up there, and nothing there before the yes; then the core is installed and connected (AC-SSH-40, AC-SSH-104, AC-RAIL-26, AC-SSH-12).
  2. **Use.** The first project by its path there, then a shell by its shortcut with no click in between, and an agent (AC-SSH-47, AC-KEY-17).
  3. **Close and open the window.** Both are there and run (AC-SSH-47).
  4. **Quit and start the app.** The server connects by itself, with the same two terminals (AC-SSH-21, AC-SSH-47).
  5. **Remove, with the tick.** The question counts both; afterwards nothing of zookeepr runs or lies on the server, and the entry and its snapshot are gone here (AC-SSH-42, AC-SSH-43).
- **ACs:** AC-KEY-17, AC-SSH-12, AC-SSH-21, AC-SSH-40, AC-SSH-42, AC-SSH-43, AC-SSH-47, AC-SSH-104, AC-RAIL-26.

#### E2E-39 · A Linux server that goes away and comes back

- **Setup:** as E2E-38, with a relay (§2.15) between the app's `ssh` and the server, which is in `config.toml` from the start. Two tests:
- **Steps** (`e2e_39_a_server_goes_away_and_comes_back_full`):
  1. **Tray and dialog.** They count the server's agent and shell (AC-SSH-56).
  2. **Cut.** Nothing passes and nobody is told: within 25 s the banner says that the connection is lost, the tree stays, what is typed goes nowhere, and native works; the closing dialog says that what runs on the server goes on (AC-SSH-23, AC-SSH-48, AC-SSH-50, AC-SSH-56).
  3. **Back.** The same tabs with their text, and nothing runs that was typed meanwhile; the agent was not started again (AC-SSH-49, AC-SSH-50, AC-SSH-51).
  4. **A PC that slept.** The old connection is dead and new ones pass: the app makes one by itself (AC-SSH-23, AC-SSH-51).
  5. **No network at the start.** The app shows the server's tree and connects native; when the window gets the focus it tries at once (AC-SSH-49, AC-SSH-50, AC-SSH-53).
  6. **Restart of the server.** Every process there was killed: the agent comes back with `--resume <id>`, the shell in its tab (AC-SSH-54).
  7. **Quit** ends nothing on the server (AC-SSH-56); `zookeepr core stop` there does, and the app says so (AC-SSH-77).
- **Steps** (`e2e_39_a_slow_network_ends_in_the_last_screen_full`): 10 Mbit/s and 150 ms round trip. 20 MB of output would take 16 s; the last screen is there within 5 s of its end, and a new shell opened meanwhile within 5 s (AC-SSH-52).
- **ACs:** AC-SSH-23, AC-SSH-48, AC-SSH-49, AC-SSH-50, AC-SSH-51, AC-SSH-52, AC-SSH-53, AC-SSH-54, AC-SSH-56, AC-SSH-77.

#### E2E-40 · One server twice, and the Linux package's own program

- **Setup:** Linux. The testkit's `sshd` (§2.15), known to the client by two names. Two tests; the second needs the static core (`just e2e-build-wsl`), which the nightly job `systemd-linux` has.
- **Steps** (`e2e_40_two_entries_for_one_server`):
  1. **The server.** Added, with a project and a shell (AC-SSH-40).
  2. **Again.** Added by its other name, nothing is asked, since zookeepr is there (AC-SSH-104), the dialog says which one it is, and Escape leaves no entry (AC-SSH-73).
  3. **In the file.** Its entry shows that text and lists nothing, its removal has no tick, and the first one's shell goes on (AC-SSH-73).
  4. **The other way.** The first is disconnected: the second connects and has the shell; the first, connected again, leads to it (AC-SSH-73).
  5. **Removed with the tick.** The sentence follows the tick; nothing of zookeepr is left, and the other entry does not put it back (AC-SSH-43, AC-SSH-73).
- **Steps** (`e2e_40_the_linux_packages_own_program_goes_to_the_server`):
  1. **A development build** beside the app, no `linux/`: the dialog says so, and nothing is put on the server (AC-SSH-72).
  2. **The static one** in its place is installed there and connects (AC-SSH-72).
- **ACs:** AC-SSH-40, AC-SSH-43, AC-SSH-72, AC-SSH-73, AC-SSH-104.

#### E2E-41 · Two computers on one server

- **Setup:** Linux. The testkit's `sshd` (§2.15) and two apps with a home each, `desk` and `laptop`; the laptop's `ssh` goes through a relay. An isolated app's core has a home by the app's on the server, so the laptop's is a link to the desk's.
- **Steps** (`e2e_41_two_computers_on_one_server`):
  1. **The tab moves.** The laptop opens the desk's tab: the desk says so, and neither its window's focus nor what is typed there takes it back or reaches the shell. Enter does, then the laptop's button (AC-SSH-75).
  2. **A notification** reaches both, also the desk, whose tab the laptop shows (AC-SSH-76).
  3. **Quit on the laptop.** The desk goes on with the same shell (AC-SSH-56).
  4. **Stopped by command.** `zookeepr core stop --force` in the shell: both apps say so, start nothing for 700 s nor when their window gets the focus, and with its button the desk has the core and the shell again (AC-SSH-77).
- **ACs:** AC-SSH-56, AC-SSH-75, AC-SSH-76, AC-SSH-77.

#### E2E-42 · A program's pictures

- **Setup:** Linux. Two instances as in E2E-30, `lib` in the pseudo distro; and the testkit's `sshd` (§2.15) with the project `~/work`. Each folder has a file with a picture of 3.75 MB as a program sends it.
- **Steps** (`e2e_42_pictures_in_a_distro`, `e2e_42_pictures_over_ssh`):
  1. **Shown.** `cat` prints it with the shell's echo off, as programs do; what is typed meanwhile runs, and the window's last paint drew one picture (AC-TERM-26).
  2. **Another environment and back**, `core restart` and a relaunch of the app: it is drawn again each time (AC-TERM-26, AC-CORE-63).
  3. **Cleared**, none is drawn.
  4. **Icons.** A PNG of 200 kB there becomes the icon of the project in the distro and of the tab on the server: it comes over the connection (AC-PROJ-44).
- **ACs:** AC-CORE-63, AC-PROJ-44, AC-TERM-26.

#### E2E-43 · A distro is added by the user

- **Setup:** Linux and Windows. An instance and two more as the distros `wsl:Fake` (with the project `lib`) and `wsl:Other`, which WSL has and the user did not add (`offered_env`, §2.10).
- **Steps** (`e2e_43_the_user_adds_a_distro`, `e2e_43_an_update_keeps_the_distro_in_use`):
  1. **First start.** The rail has this computer alone, the app one bridge, and no core runs in either distro (AC-RAIL-30).
  2. **Behind `+`** `Fake` is chosen, and nothing runs in it before the yes: then connected, shown, a shell works in it, and `ui.json` names it; nothing runs in `Other` (AC-RAIL-29). The next start has it without a question.
  3. **An update.** An app that connects every distro has a shell in `Fake`; its `ui.json` is made one of alpha 7. The next start has `Fake` with that shell, still running, and `Other` behind `+` (AC-RAIL-30).
- **ACs:** AC-RAIL-29, AC-RAIL-30.

### 3.3 WSL journeys (Windows + WSL1 in CI, WSL2 locally)

These run from the Windows side (`crates/zookeepr-testkit/tests/e2e_wsl.rs`) against throwaway distros imported fresh by `ci/wsl/setup.ps1` (§5.3) and named by `ZOOKEEPR_TEST_WSL_DISTRO`, `ZOOKEEPR_TEST_WSL_SECOND` and `ZOOKEEPR_TEST_WSL_NOINTEROP` (CI: `zk-e2e-ubuntu`, `zk-e2e-second`, `zk-e2e-nointerop`). The testkit refuses any distro whose name does not start with `zk-e2e-` or `zk-ci-`. The app sees only those distros: a `ZOOKEEPR_TEST_ENVS` entry `{"id": "wsl:<distro>", "real": true}` (§2.10) keeps the production deploy and `wsl.exe` bridge and the real discovery of that distro, and hides every other one.

**Classification** (DECISIONS 2026-12-17). Each journey's steps are split between a `wsl` test, which runs under WSL1 (CI's `e2e-wsl`) and WSL2 alike, and a `wsl2` test for what only WSL2 has: its VM and the idle timeouts that stop it (D7's keeper exists for them), `wsl --shutdown` with a new boot id, systemd and WSLg. The `wsl2` tests run in `just win-e2e-wsl2` on the user's PC; `wsl --shutdown` steps run only there, with `ZOOKEEPR_TEST_ALLOW_WSL_SHUTDOWN=1`, from a run detached from WSL. On a PC whose own distros keep the WSL2 VM up, the idle steps observe the distro's own stop (`instanceIdleTimeout`) and the VM's is a precheck left to M5.X4.

| Journey | `wsl` test (WSL1 CI and WSL2) | `wsl2` test (local WSL2 only) |
|---|---|---|
| E2E-20 | `e2e_20_deploy_bridge_full`: steps 1–4, step 5 without systemd (setsid), steps 6–9 | `e2e_20_systemd_wslg_wsl2_full`: step 5 with systemd, step 3's `/mnt/wslg` check |
| E2E-21 | `e2e_21_headless_keeper_full`: steps 1, 4, 5 and step 6 without the VM | `e2e_21_idle_wsl2_full`: steps 2 and 3, step 6's distro stop; `e2e_21_app_kill_wsl2_full`: step 7 |
| E2E-22 | `e2e_22_terminate_full`: steps 1 and 2 | `e2e_22_shutdown_wsl2_full`: step 3 |
| E2E-23 | `e2e_23_boot_rule_full`: every step, stopping the distros with `wsl --terminate` | — |
| E2E-03, E2E-04, E2E-14, E2E-15 (WSL variants) | `e2e_03_wsl_close_reopen_full`, `e2e_04_wsl_crash_resume_full`, `e2e_14_wsl_flood_full` (10 MB at `pr` scale), `e2e_15_wsl_attention_full` | — |
| INT-13 real-WSL legs | `int_wsl_deploy` with `ZOOKEEPR_TEST_WSL_DISTRO` | — |

WSL1 is a CI vehicle, not a product platform (D3 supports WSL2): it has no WSL2 VM, every start of a distro gets a new kernel boot id (a terminated distro restarts as `reboot`, E2E-22), and a keeper launched from a bridge's session runs in that session, so it dies with the app. The distro itself goes down with the app whose `wsl.exe` booted it, every other `wsl.exe` in it too (within 45 ms in 27 of 28 observed kills, 2026-12-25), and until it is down the WSL service refuses a new one with `Wsl/Service/0xd0000225`. The `wsl` tests that kill or relaunch the app therefore boot the distro with a `wsl.exe` of their own and keep that running; E2E-20, where the app has to boot it, ends the distro after the first kill and boots it itself; the keeper's survival is the `wsl2` tests'.

**Manual criteria.** Some criteria are `wsl (manual)` because real WSL idle timeouts cannot be injected. The journeys run them as **automated prechecks** with named observation windows. A precheck failure fails the nightly. A pass does **not** change the criterion's status: it stays `human-pending` until the M5.X4 checklist records human evidence (ACCEPTANCE §Result classes).

#### E2E-20 · Deploy, bridge, mixed environments

- **Steps:**
  1. **Discovery.** Launch the app on Windows with `ZOOKEEPR_HOME=<h>`. Discovery lists `zk-e2e-ubuntu` without booting stopped distros (`wsl.exe -l --running -q` is the same before, after and 60 s later; AC-WSL-21).
  2. **Fresh deploy.** Select `wsl:zk-e2e-ubuntu` (freshly imported, so its home is empty).
     - The deploy creates `$HOME/.zookeepr-home/<hash8>/core/<ver>-<hash8>/` and `bin/`, checks length and SHA-256, publishes, and links (AC-WSL-01 real pipe, AC-WSL-31).
     - A corrupted existing binary is re-deployed (AC-WSL-04).
     - A second start does not redeploy (AC-WSL-26).
  3. **Bridge.** It is `wsl.exe -d … --exec … core connect`.
     - `welcome.env.id` is `wsl:zk-e2e-ubuntu` (AC-PROTO-09, AC-ENV-17).
     - Either side's EOF ends the bridge (AC-WSL-33).
     - The socket is not under `/mnt/wslg` (AC-ENV-05; on the WSLg distro variant) and not on drvfs (AC-ENV-10).
  4. **State and shells.**
     - The distro's `workspace.json` holds Linux paths only (AC-PERSIST-22, AC-WSL-51).
     - A bash tab emits OSC 7/133 (AC-SHELL-01).
     - The scripts live in the versioned dir and the rc files are untouched (AC-SHELL-11).
     - The required variables are set (AC-SHELL-18).
     - `zk-probe` gets exactly one reply each with no app attached (AC-VT-12).
  5. **Systemd** (default distro): the daemon runs as the instance's transient service with the allowlisted env (AC-CORE-25, AC-WSL-13). `core stop` ends a re-sessioned `zk-test-block` (AC-PTY-13). The `zk-e2e-nosysd` variant uses setsid.
  6. **Projects and git.** Add a project inside the distro and create a worktree: the shim log shows Linux git, never `git.exe` (AC-GIT-05). Selectors resolve only in their own environment (AC-PROJ-31).
  7. **Mixed environments.** One app has a native pwsh tab and a WSL bash tab. Both stay live across `window close`/`open`; the cross-environment parts of E2E-15 rerun here.
  8. **Setup per environment.** The Agents page installs into the distro's home for `wsl:` and into the Windows home for `native`. A stopped distro shows its notice and is not booted (AC-SKILL-19, precheck).
  9. **A newer app and an old core.** With no app attached, the distro's core is replaced by one that reports an older build (`ZOOKEEPR_TEST_BUILD`) and stays idle; the app then starts and selects the distro: the idle old core is replaced silently by the bundled build (`restart_if_idle`) and the new core's build is the app's. With a live terminal in the old core instead, the app keeps it and shows the update banner ("Restart core (N terminals keep running)") rather than reusing it silently (AC-WSL-26).
- **ACs:** AC-WSL-01, AC-WSL-04, AC-WSL-21, AC-WSL-26, AC-WSL-31, AC-WSL-33, AC-PROTO-09, AC-ENV-05, AC-ENV-10, AC-ENV-17, AC-PERSIST-22, AC-WSL-51, AC-SHELL-01, AC-SHELL-11, AC-SHELL-18, AC-CORE-25, AC-WSL-13, AC-PTY-13, AC-GIT-05, AC-PROJ-31, AC-SKILL-19, AC-VT-12.

#### E2E-21 · Headless start and keepalive with every WSL window closed

- **Steps:**
  1. **Headless spawn.** `wsl --terminate zk-e2e-ubuntu`. Then, from the Windows side and with no app, run `wsl.exe -d zk-e2e-ubuntu --exec <root>/bin/zookeepr agent spawn claude --cwd ~`.
     - The result is `persistence:"durable"`, reported only after the keeper connected (AC-WSL-37, AC-WSL-38).
     - Exactly one keeper `wsl.exe … core keepalive` exists, detached on the Windows side.
     - A second keeper is refused (AC-WSL-40).
  2. **Survive idle.** Close every `wsl.exe` the test started, then observe for 90 s (> `instanceIdleTimeout` 15 s and `vmIdleTimeout` 60 s): the distro stays in `wsl -l --running`, and the same daemon pid, PTY and fake pid are alive (precheck of AC-WSL-08 and AC-WSL-45).
  3. **Open the app.** The terminal id is present and running (AC-WSL-45, precheck).
  4. **Keeper lost.** Kill the keeper: it is relaunched with backoff (AC-WSL-41).
  5. **No interop.** On `zk-e2e-nointerop`, `welcome`, `status`, `terminal new`, `agent spawn` and `worktree create` all carry `persistence:"degraded"`, and the UI shows `⚠ not durable` (AC-WSL-09, AC-WSL-39, AC-WSL-58).
  6. **Quit.** `Quit zookeepr` stops the WSL core too, and the keeper exits (AC-CORE-43). The VM stops within the idle timeout + 15 s (precheck of AC-WSL-12).
  7. **App killed.** With the app connected and a terminal running, kill the app: 5 s later the same core, keeper and program are alive (the WSL2 part of AC-WSL-10), and so is a Windows program another terminal started (AC-WSL-60).
- **ACs:** AC-WSL-08, AC-WSL-09, AC-WSL-10, AC-WSL-12, AC-WSL-37, AC-WSL-38, AC-WSL-39, AC-WSL-40, AC-WSL-41, AC-WSL-45, AC-WSL-58, AC-WSL-60, AC-CORE-43.

#### E2E-22 · Distro stop and start

- **Steps:**
  1. **Terminate an unselected distro.** With `native` selected and the distro running a shell and a fake `claude`, `wsl --terminate zk-e2e-ubuntu`.
     - The bridge EOFs.
     - The environment is drawn from its cached snapshot as stopped (AC-STATE-06, AC-STATE-25).
     - It is not booted again while unselected (`wsl -l --running` unchanged; AC-WSL-21).
  2. **Select it.** It shows `Starting …` (AC-STATE-07). It boots and connects; the start class follows how the core ended and the kernel boot id: `clean` under WSL2 with systemd (the terminate stops the unit with SIGTERM, a planned resumable shutdown), `crash` under WSL2 without it, `reboot` under WSL1 (every start of a distro has a new boot id); either way the shell and the agent resume, the agent with `--resume`.
  3. **Shutdown** (`wsl-shutdown` group, WSL2). `wsl --shutdown`, then select: the start class is `reboot`, and the agent and shell resume (precheck of AC-RESUME-26).
- **ACs:** AC-RESUME-26, AC-STATE-06, AC-STATE-07, AC-STATE-25, AC-WSL-21.

#### E2E-23 · D42 boot rule at login start

- **Setup:** two distros, `zk-e2e-ubuntu` (a running fake `claude`) and `zk-e2e-second` (a shell only). `native` is selected. The app saved snapshots with `had_live_agents` true and false (AC-WSL-54).
- **Steps:**
  1. **Stop everything.** Kill the app and `wsl --terminate` both distros (each stops as under `wsl --shutdown`; the `reboot` class is E2E-22 step 3's).
  2. **Login start.** Launch the app with the login command line.
     - Within 2 min, `wsl -l --running` lists `zk-e2e-ubuntu` only.
     - The app has a bridge to `zk-e2e-ubuntu` and none to `zk-e2e-second` (`AppDriver::bridges`), and `wsl -l --running` never lists `zk-e2e-second` (AC-WSL-53, AC-CORE-54); the app has no spawn recorder (`ZOOKEEPR_TEST_SPAWN_LOG` is the daemon's).
     - No window exists.
     - `tray open` shows the Ubuntu agent resumed with `claude --resume <uuid>` (precheck of AC-WSL-56; a real reboot stays manual).
- **ACs:** AC-CORE-54, AC-WSL-53, AC-WSL-54, AC-WSL-56.

---

## 4. Complex integration suites

### 4.1 Named suites

#### INT-01 · Protocol fuzzing of the frame codec

- **`crates/zookeepr-proto/tests/fast_codec_props.rs`** (integration-fast, so it is in the mutation suite). proptest properties:
  1. encode → decode round-trips arbitrary valid frames (every kind, stream rules, payloads up to 64 KiB, plus explicit 16 MiB and 16 MiB + 1 boundaries; AC-PROTO-03);
  2. an arbitrary chunking of a concatenated valid stream, including splits inside a header, decodes identically;
  3. arbitrary bytes never panic and never allocate beyond the header + cap before the length is validated (counting allocator);
  4. kind/stream violations are errors (AC-PROTO-04);
  5. arbitrary JSON in MSG either parses as a request/response shape or yields `bad_request`; unknown fields are ignored (AC-PROTO-06, AC-PROTO-44);
  6. handshake negotiation over an arbitrary `"proto": N` is exact-match only (AC-PROTO-10; roles are `app|cli|keepalive|reporter`), and management-envelope shapes match their frozen fixtures.

  Shrunk failures are committed to `proptest-regressions/`.
- **`crates/zookeepr/tests/proto_fuzz_live.rs`** (int). Generated frame sequences (a valid prefix, then a mutation) go to a live daemon on several connections. Invariants:
  - only the offending connection is closed;
  - the daemon lives;
  - a control `TestApp`'s event `seq` stays continuous and its terminal output intact;
  - the daemon's fd and thread counts return to baseline;
  - one bounded warn line per bad connection in `core.log`.
- **Scale:** PR 256 cases and 50 sequences; nightly 100 000 cases and 5 000 sequences. `cargo-fuzz` is not used: it needs a nightly toolchain, and D16 pins stable.

#### INT-02 · Reconnect storms (`crates/zookeepr/tests/reconnect_storm.rs`, `crates/zookeepr-testkit/tests/int_storms.rs`)

- **S1 (client churn).** 200 (nightly 1 000) `TestApp`s connect, subscribe, attach and are SIGKILLed in a seeded order on 4 threads while 4 terminals print. Afterwards:
  - counted clients are 0;
  - daemon threads, fds and RSS are back at baseline;
  - idle exit still fires on virtual time (AC-CORE-15, AC-PROTO-35).
- **S2 (app reconnect).** `AppDriver` while the daemon is `kill -9`ed at seeded moments, 20 times.
  - The reconnect schedule is 0, 1, 3, 8, 18, 60 s with at most 5 attempts per rolling 60 s (virtual app clock).
  - After each reconnect the snapshot replaces the state: no duplicate tabs, mirrors equal the screens (AC-STATE-10), and event `seq` is monotonic per connection (AC-PROTO-07).
- **S3 (ownership churn).** Two app connections fight for the size owner of one terminal. The newer one always supersedes (`CLOSE superseded`), and the sizes applied are ordered (AC-PROTO-29).
- **S4 (autostart storm).** 16 CLIs with no daemon start exactly one daemon (AC-CORE-04). A stale socket left by `kill -9` is replaced only by the lock holder (AC-CORE-06). Repeated 20 times (nightly 200).
- **S5 (waiters).** `agent wait` clients killed in bulk are dropped within 1 s each (AC-CORE-50).

#### INT-03 · Slow readers and backpressure (`attach_repaint.rs`, `input_admission.rs`, `input_queue.rs`, `bridge_eof.rs`, `resize_owner.rs`, plus `backpressure.rs`)

Seeded interleavings of output, credits, resizes and inputs: PR 50, nightly 500. Invariants:
- the uncredited live window never exceeds 1 MiB, and paint bytes are uncredited (AC-PROTO-20);
- a viewer more than 4 MiB behind gets a recovery paint and the mirror equals the screen after it, repeatedly while output continues (AC-PROTO-21, AC-VT-27);
- the PTY reader is never stalled by a viewer (AC-PROTO-22);
- an over-bound continuation defers the paint (AC-PROTO-19, AC-VT-21);
- `SIZE_APPLIED` precedes post-resize data (AC-PROTO-28);
- focus reporting follows mode 1004 (AC-PROTO-30);
- logical inputs are admitted or rejected whole, with `input_rejected` (AC-PROTO-31, AC-PTY-31…33);
- a bracketed paste is never split under XOFF or SIGSTOP (AC-PROTO-32);
- query replies are not starved by input (AC-PROTO-33, AC-PTY-34);
- a stuck stream-0 client is shut down without affecting others (AC-PROTO-34);
- a slow app reader of the bridge recovers (AC-PROTO-36);
- a blocked writer is cancellable on close (AC-PTY-09).

#### INT-04 · Concurrent CLI clients (`crates/zookeepr/tests/concurrent_cli.rs` + the named AC files)

16 processes mix reads (`status`, `terminal read`, `worktree list`) with mutations on 2 projects.
- Concurrent creates on one project serialize; on two projects they run in parallel within the git limit (AC-WTREE-14, AC-GIT-04).
- Refresh is single-flight (AC-GIT-16).
- Concurrent spawns get distinct ids, distinct ttys and durable records (AC-AGENT-33, AC-PTY-15).
- 8 launchers ensuring the same version leave one versioned dir (AC-UPG-03).
- Spawn vs `restart_if_idle` (AC-UPG-09).
- Long operations survive client disconnect and are fetchable by op id (AC-PROTO-15, AC-WTREE-15, AC-WTREE-31).
- CLI deadline → `timeout` with the op id, then `status` lists the op (AC-CLI-07, AC-CLI-38).
- Killed `agent wait` clients are uncounted (AC-CORE-50).

Invariants: no lost or duplicated record in `workspace.json`, every result envelope well-formed, `seq` monotonic for a subscribed observer.

#### INT-05 · Persistence fault injection (`crates/zookeepr/tests/persist_faults.rs`, `persistence.rs`, `store/tests.rs`)

- **Matrix.** `ZOOKEEPR_TEST_FAULT` ∈ {`store.after_tmp`, `store.after_bak`, `store.mid_replace`, `store.before_dirsync`, `spawn.after_first`} × the operations {`terminal.new`, `project.add`, session-id capture, exit, seen, settings}. The fault aborts the daemon at that point, then the next start runs. The file is either the old or the new state, never torn. A missing primary is recovered from `.bak` (AC-PERSIST-06). Primary and `.bak` both bad → start empty, loudly, with the bad files quarantined as `*.corrupt-<unix>` and never overwritten (AC-PERSIST-08).
- **Durability.**
  - `terminal.new` then `kill -9`, 50 times (nightly 500), wire and CLI forms: the terminal always exists after restart (AC-PERSIST-14, AC-PERSIST-26).
  - An exit is durable before its event (AC-PERSIST-15).
  - Flush on stop (AC-PERSIST-17).
  - Settings survive a headless restart (AC-PERSIST-23).
  - `usage.json` debounce (AC-USE-44).
- **Never on disk.** A sentinel string printed in a terminal appears in no file under `<h>` or the temp dirs (AC-PERSIST-18).
- **Rotation.** `core.log` rotates once at 5 MiB (AC-PERSIST-19).
- **Windows.** A reader looping over the name while the core's and the app's stores replace it 1000× never finds it locked or partial, and absent only in an antivirus stall of a rename, with `.bak` complete (AC-PERSIST-05).

#### INT-06 · Git porcelain fixture matrix

- **Matrix** (container images in §5.2):

  | Git | Why |
  |---|---|
  | **2.31.8** | minimum; newline porcelain |
  | **2.36.6** | first `-z` form |
  | **latest** | pinned latest stable, bumped deliberately |
  | Ubuntu 22.04's distro git | — |
  | Git for Windows (latest pinned) | Windows |
- **Runs** under every version:
  - runner env and null stdin (AC-GIT-01);
  - `--no-optional-locks` (AC-GIT-02);
  - timeout tree kill (AC-GIT-03);
  - the version gate and porcelain form (AC-GIT-06);
  - the parsers against fixtures **recorded from that version** (AC-GIT-07…09);
  - real status values (AC-GIT-10);
  - batched refresh per platform (AC-GIT-11);
  - worktree create, reuse and removal guards (AC-WTREE-01, 04, 05, 10, 11, 13, 19, 20).
- **Fixture drift.** `just git-fixtures-record` re-records the porcelain fixtures with each matrix git. The nightly fails when a version's output differs from the committed fixture in a way the parser does not accept, which catches upstream format drift early.
- **PR scale:** only the container's distro git. The matrix runs nightly.

#### INT-07 · Shell integration matrix (`crates/zookeepr/tests/shell_integration.rs`, `terminal_env.rs`)

- **Shells:**
  - Linux distro: bash 5.1, zsh 5.8, fish 3.3 (Ubuntu 22.04).
  - Linux latest: pinned bash, zsh 5.9, fish 4.x, pwsh 7 LTS.
  - Windows: pwsh 7, Windows PowerShell 5.1, cmd.
- **Each shell runs:**
  - OSC 7 and OSC 133 A/B/C/D after `cd` (AC-SHELL-01…05);
  - non-ASCII and space cwd (AC-SHELL-06);
  - user hooks preserved: `PROMPT_COMMAND`/precmd, `ZDOTDIR`, the fish prompt, the pwsh profile prompt (AC-SHELL-07…10);
  - scripts in the versioned dir, rc files untouched (AC-SHELL-11);
  - bash login/non-login order (AC-SHELL-12);
  - `ZOOKEEPR_BIN_DIR` first after rc files (AC-SHELL-13);
  - global opt-out (AC-SHELL-14);
  - unsupported shells start cleanly (AC-SHELL-16);
  - UTF-8 pwsh console (AC-SHELL-17);
  - required and stripped variables (AC-SHELL-18, AC-SHELL-19);
  - default shells (AC-SHELL-23, AC-SHELL-24);
  - a missing shell is a spawn error (AC-SHELL-25).
- **PR scale:** the container's distro shells plus Windows pwsh and cmd. The full matrix runs nightly.

### 4.2 Area suites

These hold the integration criteria that no journey and no named suite above covers; §7.3 assigns each one. The test files are the ones the acceptance files name.

| ID | Scope | Main test files | PR | Nightly |
|---|---|---|---|---|
| INT-08 | Daemon lifecycle, autostart, detach (systemd, setsid), bootstrap channel, versioned copy, layout and socket rules | `daemon_lifecycle.rs`, `autostart.rs`, `detach_linux.rs`, `bootstrap.rs`, `upgrade.rs`, `isolation.rs`, `protocol.rs`, `app_routing.rs`, `layout_fs.rs`, `security_socket.rs`, `idle_timers.rs` | L (systemd cases in `systemd-linux`) | L |
| INT-09 | PTY and VT against real PTYs | `pty_unix.rs`, `ignored_signals.rs`, `probe_replies.rs`, `vt_events.rs`, `attach_e2e.rs`, `pty_probe.rs` | L | L |
| INT-10 | Agent launch, status pipeline, Codex identity, resume rules with fake harnesses, notification delivery | `agent_launch.rs`, `fast_status_replay.rs`, `agent_status_e2e.rs`, `codex_session.rs`, `resume_e2e.rs`, `resume_typed.rs`, `resume_program.rs`, `agent_update.rs`, `session_update.rs`, `zookeepr-app/src/notify_sys/linux.rs` | L | L |
| INT-11 | CLI contract: envelopes, exit codes, selectors, `terminal`/`agent` verbs, `status`/`notify`, `skill` text, `errors` | `cli_contract.rs`, `cli_terminal.rs`, `cli_tabs.rs`, `variables.rs`, `cli_agent.rs`, `cli_status.rs`, `cli_skill.rs`, `cli_errors.rs`, `security_socket.rs` | L, W | L, W |
| INT-12 | Projects, metadata, order, git refresh, worktree flows not in a journey | `projects_folder.rs`, `projects_git.rs`, `projects_no_git.rs`, `project_clone.rs`, `project_metadata.rs`, `project_order.rs`, `git_status.rs`, `git_refresh_e2e.rs`, `no_fs_watchers.rs`, `worktree_create.rs`, `worktree_remove.rs`, `worktree_cli_e2e.rs`, `repo_inertness.rs`, `worktree_matrix.rs`, `git_changes.rs`, `git_files.rs`, `git_parts.rs`, `git_edges.rs`, `cli_changes.rs`, `cli_notes.rs` | L | L + git matrix |
| INT-13 | WSL deploy, bridge and keeper logic, simulated on Linux (deploy script under `sh` in a temp HOME; fake interop launcher). Real-WSL legs run in E2E-20/21 | `zookeepr-app/tests/wsl_deploy.rs`, `bridge.rs`, `wsl_keepalive.rs`, `env_probe.rs`, `wsl_paths_state.rs` | L | L + WSL |
| INT-14 | Usage reporter, HTTP client parameters, isolated-mode network, credential routing | `usage_reporter.rs`, `usage_http.rs`, `security_network.rs`, `usage_e2e.rs` | L | L, W |
| INT-15 | App-side integration with one real daemon: tray lifecycle and notifications on a private D-Bus, single instance, autostart registration, window identity, env snapshots | `zookeepr-app/tests/{tray_lifecycle,notify_dbus,notify_window,single_instance,autostart,smoke_identity,env_snapshot,unc_routing}.rs` | L | L, W |
| INT-16 | Windows platform: ConPTY details, ACLs, second user, elevation, `uds_windows`, Windows git, installer Pester tests | `pty_conpty.rs`, `windows_security.rs`, `uds_windows.rs`, `ci/second-user-socket.ps1` (e2e-nightly.yml), `git_windows.rs`, `worktree_matrix.rs`, `layout_fs.rs`, `ghostty-vt-sys/tests/smoke.rs`, `dist/tests/install_ps1.Tests.ps1` | W | W (`windows-session` group for the second-user tests) |
| INT-17 | Servers over SSH: the remote script, the connection, its questions, bad networks; the lifetime of a core on a real server | `ssh*.rs` (`sshd_relay.rs` is the test bed's own) | L | L (`ssh_lifetime` in `systemd-linux`) |

---

## 5. CI layout

### 5.1 Workflows and jobs

**`ci.yml`** (`pull_request` and `push` to `main`; actions pinned by SHA; `cancel-in-progress`). Existing jobs from PLAN §CI matrix and `ui/TEST-PLAN.md` §7 keep their shape (`deny`, `linux`, `smoke-2204`, `windows`, `mutants-pr`, `mutants-canary`, `ui-linux`, `ui-linux-gl`, `ui-windows`, `golden-guard`). New and changed jobs:

| Job | Runner / container | Matrix | Runs | Gating |
|---|---|---|---|---|
| `linux` (extended) | `ubuntu-24.04`, container `ghcr.io/<owner>/zk-ci:22.04@sha256:…` (§5.2), user `zk` | — | existing steps; `just test-unit`; `just e2e-build`; `cargo nextest archive --features test-hooks` → artifact `test-bins-linux` (1 day) | yes |
| `int-e2e-linux` | same image (lavapipe, `dbus-daemon`) | — | `just test-int` at `pr` scale, `just e2e --tier fast` and `just test-unit` as `zk`, then `just test-root` as root (AC-SEC-03) | yes |
| `windows` (extended) | `windows-2025` | — | existing steps; `just e2e-build`; nextest archive → `test-bins-windows` | yes |
| `int-e2e-windows` | `windows-2025` | — | INT-16 and the Windows parts of INT-03/05/07/11 at `pr` scale, then E2E-03, E2E-04 (one crash), E2E-11, E2E-13 (a, c, e) | yes |
| `test-policy` | `ubuntu-24.04` | — | `just e2e-coverage` (§7 lint, M2), the quarantine checks (§5.6, M2), the boundary rule for the testkit, the mutants filter check (no `fast_*` target uses the testkit; M2.X2) | yes |

**`e2e-nightly.yml`** (`schedule` daily 02:30 UTC on `main`, plus `workflow_dispatch`; `fail-fast: false`; artefacts with `if: always()`):

| Job | Runner | Matrix | Runs |
|---|---|---|---|
| `build-linux`, `build-windows` | as in PR | — | `just e2e-build`, nextest archives, musl `linux/zookeepr` with `test-hooks` (for WSL) |
| `int-linux-full` | Linux container | `shard: [1..4]` | `just test-int` with `ZOOKEEPR_TEST_SCALE=nightly` |
| `e2e-linux-full` | Linux container | `shard: [1..4]` | `just e2e --tier full` (E2E-14 at 100 MB) |
| `systemd-linux` | `ubuntu-24.04` VM, no container, `loginctl enable-linger` for the runner user | — | `ssh_lifetime` against the runner's own sshd (§5.3a); nextest group `systemd`: AC-CORE-25/26, AC-PTY-13, AC-WSL-13 and the systemd variants of E2E-04/E2E-16. [INFERENCE] The hosted image can run a user manager with linger; M0.S5 confirms. If not, these run in the local WSL2 run (`just win-e2e-wsl2`, systemd distros) |
| `offline-guard` | Linux container with `--network none` | — | `int-linux` and `e2e-linux` fast sets with no network at all (proves the fixture transport and `gh` fake cover every call) |
| `git-matrix` | Linux containers | `git: [2.31.8, 2.36.6, distro, latest]` | INT-06 |
| `shell-matrix` | Linux containers + `windows-2025` | `set: [linux-distro, linux-latest, windows]` | INT-07 |
| `int-windows-full`, `e2e-windows-full` | `windows-2025` | — | every Windows suite and journey at `nightly` scale, E2E-13 complete |
| `e2e-wsl` | `windows-2025` | — | `ci/wsl/setup.ps1` imports `zk-e2e-ubuntu`, `zk-e2e-second` and `zk-e2e-nointerop` as WSL1 (§5.3), then `just e2e-wsl` over `test-bins-windows` and `test-bins-wsl` (`build-linux`'s musl `zookeepr` with `test-hooks` and helpers): the `wsl` tests of E2E-20…23, the WSL variants of E2E-03/04/14/15 and the real-WSL legs of INT-13 (`int_wsl_deploy`) |
| `flake-hunt` (M2) | Linux container | `seed: [1..5]` | `just e2e --tier fast --seed ${seed}` (§5.6) |
| `report` | `ubuntu-24.04` | — | merges JUnit from every job → `e2e-report.md` (per journey, per AC result, skipped-everywhere ACs, flakes) in the job summary and as an artifact |

**`test-weekly.yml`** (Mondays 06:00 UTC):
- `flake-review` builds `flake-report.md` from the last 7 nightlies and the `main` PR runs (§5.6).
- `binary-size` and `binary-size-windows` build the programs with the release profile and hold them to their size budgets
  (`ci/size-check.py`, AC-BUD-16), as `release.yml` does with what it packs.

**`ci.yml`** also runs `e2e-wsl` (the same job, `pr` scale) on a pull request that is ready for review when `ci/affected.py` reports a WSL-relevant change (`wsl=true`: the app's WSL and connection code, the daemon's IPC, keeper, environment and layout code, the protocol, the WSL tests and `ci/wsl/`); `ci-passed` accepts its skip only then.

**`macos-spike.yml`** (`workflow_dispatch` only, required by nothing): builds libghostty-vt and the core crates on an Apple Silicon runner, then runs the PTY and daemon smoke as far as they get. macOS is not supported (D3); see `docs/research/darwin-port.md`.

**`release.yml`** gains `e2e-gate`, which the publishing job needs. It requires green `e2e-linux-full`, `e2e-windows-full` and `e2e-wsl` results and, since DECISIONS 2026-12-22, green `int-linux-full`, `int-windows-full`, `systemd-linux`, `offline-guard`, `git-matrix` and `shell-matrix` jobs (not `flake-hunt` or `report`) for the tagged commit, dispatching `e2e-nightly.yml` on that commit if none exist, and for a stable tag a passing WSL2 record of the commit (`refs/notes/e2e-wsl2`, §5.3); a pre-release without one publishes with a warning. It sits next to the existing `release-allowlist`, `no-test-hooks` (`just no-test-hooks`, which reads `ci/test-hook-names.txt`; §2.10) and `mutation-gate` jobs.

**Shape criteria.** AC-BUILD-10 lists the PR jobs, so adding `int-e2e-linux`, `int-e2e-windows` and `test-policy` changes the criterion together with `ci-lint` (§8).

### 5.2 Images and pins

- **`ci/images/linux/Dockerfile`** → `ghcr.io/<owner>/<repo>/ci-linux` (and the `smoke` target → `ci-linux-smoke`), published by `ci-image.yml` with the hash of its inputs (`ci/image-inputs.sh`) as tag, pinned by digest in `ci.yml`.
  - Base: `ubuntu:22.04@sha256:…`.
  - Packages from a date-pinned `snapshot.ubuntu.com` mirror: git, bash, zsh, fish, procps, `dbus-daemon`, `mesa-vulkan-drivers libvulkan1 libegl1`, `strace` (AC-USE-43), `iproute2`.
  - User `zk` (uid 1000); the Zig and Rust pins of PLAN.
  - A `-latest` variant adds pinned latest bash, zsh, fish and pwsh for `shell-matrix`.
- **`ci/images/git/Dockerfile`** builds git from the kernel.org tarball (SHA-256 pinned) for each matrix version.
- **Bumps.** Image digests, git versions and shell versions change only through a PR that updates the pins and passes the nightly matrix once (workflow dispatch on the branch).

### 5.3 WSL: hosted WSL1 in CI, WSL2 on the user's PC

DECISIONS 2026-12-17: no self-hosted runner. As Orca does (`windows-wsl-e2e.yml`, `setup-wsl-test-runtime`), CI uses GitHub's `windows-2025` image (WSL1 enabled, Store WSL installed) and imports its distros as WSL1, since hosted runners cannot run WSL2.

**Distros, `ci/wsl/setup.ps1 -Name <name> -Version 1|2 [-Variant default|nointerop] [-Root <dir>] [-Remove]`:**
1. Refuse any name that does not start with `zk-e2e-` or `zk-ci-`; unregister a stale distro of that name.
2. Download Ubuntu's WSL image (`ubuntu-24.04.4-wsl-amd64.wsl`) into `<root>\images\` unless already there, and refuse it unless its SHA-256 is the pinned one.
3. `wsl --import <name> <root>\distros\<name> <image> --version <1|2>`: a fresh, empty home on every run (AC-WSL-01).
4. As root: user `zk` (uid 1000) as the default user, Linux git, `/etc/wsl.conf` with `appendWindowsPath=false`, `[boot] systemd=true` on WSL2 (WSL1 has no systemd), and `[interop] enabled=false` for the `nointerop` variant; the image's first-run setup is removed.
5. Restart it and check that it starts as `zk` (and, with systemd, that the system reaches `running` or `degraded`). `-Remove` unregisters the distro and deletes its directory.

**CI (`e2e-wsl`, nightly and on WSL-relevant pull requests):** `build-linux` (nightly) or `musl-linux` (PR) builds the musl `zookeepr` with `test-hooks` and the testkit helpers (`just e2e-build-wsl` → `target/e2e/bin/linux/`, artifact `test-bins-wsl`). The Windows job unpacks `test-bins-windows` and `test-bins-wsl`, imports `zk-e2e-ubuntu`, `zk-e2e-second` and `zk-e2e-nointerop` as WSL1, records `wsl --version` and `wsl -l -v`, and runs `just e2e-wsl` (the `wsl` tests and `int_wsl_deploy`, never a `_wsl2` test). The runner is discarded after the job, so it needs no hygiene step.

**Local WSL2 (`just win-e2e-wsl2`, before each release):** from the WSL dev box it syncs the Windows clone (`ci/win.sh sync`), builds the musl test binaries here (`just e2e-build-wsl`) and stages them into the clone, then starts `ci/wsl/run-wsl2.ps1` on the Windows side **detached from WSL**, because `wsl --shutdown` (E2E-22 step 3) stops every distro, the dev box included. That script builds the Windows test binaries, imports the three distros as WSL2 under `zk-e2e-*` names, runs `just e2e-wsl --wsl2` (every `wsl` and `wsl2` test, `ZOOKEEPR_TEST_ALLOW_WSL_SHUTDOWN=1`), unregisters the distros and writes `target\e2e-wsl2\<commit>.json` in the clone (commit, result, nextest summary, `wsl --version`, date). The dev box follows its log until the run ends or WSL is shut down under it; `just win-e2e-wsl2 --record` (after WSL is back) copies that file into the note `refs/notes/e2e-wsl2` of the commit, which the user pushes with the tag (`git push origin refs/notes/e2e-wsl2`). The user's own distros are never touched (prefix rule), but their sessions end at the `wsl --shutdown` step.

**Within a run**, each test still uses its own isolated instance root (`$HOME/.zookeepr-home/<hash8 of the Windows <h>>`, AC-WSL-31). Distros are shared only through the nextest groups of §2.13.

### 5.3a A real SSH server

`crates/zookeepr-testkit/tests/ssh_lifetime.rs` proves what becomes of a core and its terminals after the last logout. That takes logind, PAM and a user manager, so it signs in to a real server: `ZOOKEEPR_TEST_SSH_SERVER` names a directory whose `config` (for `ssh -F`) knows four hosts, one per case: `plain`, `linger`, `killed` (logind ends the processes of this user at logout) and `root`. Without the variable the tests skip for `ssh-server`.

`crates/zookeepr-app/tests/ssh_connect/real_server.rs` makes the app's own connection to the host `linger` of the same `config`, from Linux and from Windows with its `ssh.exe`: installing, a cut upload, two apps at once, and the welcome of the static core.

- **CI** (`systemd-linux`, nightly): `ci/ssh-server.sh local <dir>` makes the runner such a server, with four users of its own and an sshd on `127.0.0.1:2222` that uses the distro's configuration.
- **Another machine**, one that may be thrown away: run `ci/ssh-server.sh users <key.pub>` there as root, and write the `config` by hand. `ci/ssh-server.sh remove` undoes it.
- The core is the static one of `just e2e-build-wsl`. Each test copies it into a folder of its own, which is `$HOME` of everything it starts, and removes both. Each waits 14 s after the logout, since a user manager lives on for 10 s; no two tests use one user, because the login of one would be the last login of the other.

### 5.3b A Windows server

`crates/zookeepr-app/tests/ssh_windows.rs` makes the app's own connection to Windows' own `sshd`, with a real core: `ZOOKEEPR_TEST_SSH_WINDOWS` names a directory whose `config` knows the hosts `plain` and `admin` (an administrator). Without the variable the tests skip for `ssh-windows`. CI (`int-e2e-windows`): `ci/ssh-windows.ps1 <dir>` makes the runner such a server, with two users of its own; it changes the machine for good and runs nowhere else.

### 5.4 Artefact retention

| Artefact | When uploaded | Retention |
|---|---|---|
| `test-bins-*` (build outputs for downstream jobs) | always | 1 day |
| JUnit XML (`target/nextest/*/junit.xml`) | always | 30 days |
| `e2e-artifacts-<job>-<shard>` (§2.11) | on failure; on `workflow_dispatch` with `keep=true` | PR 7 days; nightly 14 days |
| `e2e-wsl-artifacts` (incl. distro logs, `wsl` versions) | on failure and always for the provisioning log | 14 days |
| `e2e-report.md`, `flake-report.md` | always | 90 days |
| Release-run artefacts (`e2e-gate` evidence) | always | 90 days, and the report is attached to the GitHub Release |

Size cap: 200 MB per job upload. PTY transcripts keep only their last 4 MiB, and screenshots keep only the failing step plus its predecessor.

### 5.5 Mutation testing and e2e (D18a)

- **Profile.** Mutation runs use **only** the unit and integration-fast suites: nextest profile `mutants` with `default-filter = "kind(lib) | kind(bin) | binary(/^fast_/)"`, selected by `additional_cargo_test_args = ["--profile=mutants"]` in `.cargo/mutants.toml` (PLAN §Mutation testing, AC-BUILD-26; pins cargo-mutants 27.1.0 and cargo-nextest 0.9.152 in M0.B10). M0.B10 ships the PR gate; the nightly run, the 90 % gate, the canary and the scope/filter checks are M2.X2.
- **Naming.** No int or e2e target is ever named `fast_*`, and the `test-hooks`/`ui-test` features are never in `additional_cargo_args` or `additional_cargo_test_args`. `test-policy` also fails if a `fast_*` target imports `zookeepr_testkit`, because a target that spawns processes would make per-mutant runs slow and flaky, and a process timeout would count as "caught" without proving anything.
- **Why.** Each mutant costs a build plus the suite. Int and e2e take minutes and depend on process timing, and a mutant that only an e2e journey catches is a sign of a missing unit assertion.
- **Rule.** A missed mutant is killed by a new or stronger unit or integration-fast test (D18a), never by pointing at an e2e journey that happens to fail. Conversely, a logic bug first found by an e2e journey gets a unit or integration-fast regression test in the same fix, so the next mutant of that code is caught at the cheap tier.
- **Logic stays testable.** The e2e harness adds no logic to in-scope modules. Test hooks are thin IO-side switches outside the `examine_globs`, or excluded with a reason. A hook that needs a decision in `core/` (for example the virtual clock source) is injected through the existing `Clock` seam, so the deciding code is the same code the unit tests mutate.

### 5.6 Flake policy

- **Milestone.** The quarantine policy, `flake-hunt` and the `e2e-coverage` / `ui-coverage` lints arrive in M2. Until then M1 runs with `retries = 0` and no quarantine.
- **No silent retries.** nextest `retries = 0` in every profile. `test-policy` rejects any `retries` setting, any `#[ignore]` without `ZOOKEEPR_TEST_CAPS` or a perf/WSL marker, and any `--retries` flag in workflows or recipes. A failure is a failure.
- **Reproduce first.** `just e2e <id> --seed <s> --repeat 20`, plus `SEED`/`ZOOKEEPR_TEST_SEED` sweeps. Flakes come from unpinned variance (§2.12) and are fixed there.
- **Quarantine file.** `crates/zookeepr-testkit/QUARANTINE.toml` (int + e2e; the UI suite has its own):

  ```toml
  [[quarantine]]
  test = "e2e_journeys::e2e_04_crash_resume_safe_mode"   # nextest id: binary::name
  suite = "E2E-04"
  acs = ["AC-RESUME-20"]
  reason = "third start races the socket bind on Windows"
  issue = "https://github.com/<owner>/zookeepr/issues/123"   # required, must be an issue URL of this repository
  owner = "…"
  added = 2027-01-10
  expires = 2027-01-24                                       # at most 14 days after `added`
  approved_by = "user"                                       # only the user approves; the agent never edits this file
  ```

  A quarantined test **still runs** in a separate, non-gating step of the same job, and its result appears in `e2e-report.md`.
- **Cap.** At most **2 %** of int + e2e tests (counted from `cargo nextest list --profile int` and `--profile e2e`) may be quarantined. `test-policy` fails above the cap, on a missing or non-issue `issue` link, on an expired entry, and on a missing `approved_by`.
- **Never quarantinable**, because they guard against data loss, duplicate agents or escaping isolation: tests for AC-SEC-*, AC-ENV-11, AC-ENV-19, AC-CLI-05, AC-SEC-07, AC-PERSIST-14, AC-PERSIST-26, AC-RESUME-13, AC-RESUME-24, AC-CORE-31 and AC-UPG-09.
- **AC status.** A criterion whose only gating test is quarantined reports `fail` at milestone and release gates. Quarantine unblocks PRs, not milestones.
- **Detection.** `flake-hunt` runs the fast tier with 5 seeds nightly. A test that fails on some seeds and passes on others makes the run red and stands in `e2e-report.md` with its seeds. No issue is opened for it; a quarantine entry needs one, which whoever proposes the entry writes.
- **Weekly review** (`flake-review`, read by the user on Mondays):
  - per-test failure rates over 7 days, `flake-hunt`'s seeds included;
  - every quarantine entry with its days left.

  Each entry ends in one of: **fix** (entry removed); **delete the test** (only when it pins a mutable contract, per the hand-off rules); or **extend once** by ≤ 14 days with the user's approval. A second extension is not allowed.

---

## 6. Self-validation loop for the implementation agent

**After the last edit** `just test-affected` runs every test the changed files can break (`ci/affected.py`); this table is for work in progress.

**Which tier for which change:**

| Change touches | Run while working | Before hand-off |
|---|---|---|
| Pure logic (`core/`, `agent/`, `usage/`, `git/` parsers, `worktree/` decisions, `cli/` mapping, `zookeepr-proto`, app `vm/`) | `just test-unit <crate>` | `just mutants-diff` for a module of `ci/mutants-critical.txt`, plus the journeys that list the task's ACs |
| Frame codec or protocol | `just test-unit zookeepr-proto`, `just test-int INT-01` | `just test-int INT-03`, `just e2e E2E-03` |
| Daemon lifecycle, persistence, resume | `just test-int core` | `just e2e E2E-04 E2E-05 E2E-16` (+ E2E-06 for upgrade code) |
| PTY, VT, attach, input | `just test-int pty` | `just test-int INT-03`, `just e2e E2E-03 E2E-14` |
| Git, projects, worktrees | `just test-int git` | `just e2e E2E-01 E2E-07 E2E-08 E2E-09` |
| CLI verbs | `just test-int cli` | `just e2e E2E-02 E2E-11` |
| Agents, harness table, notifications | `just test-int agent` | `just e2e E2E-01 E2E-02 E2E-04 E2E-15` |
| App connection, tray, notifications UI | `just ui-test <area>` | `just e2e E2E-01 E2E-02 E2E-16` |
| Usage | `just test-int usage` | `just e2e E2E-10 E2E-17` |
| Skills | `just test-int agent` | `just e2e E2E-12` |
| Windows-only code (ConPTY, jobs, ACLs, launcher) | `just win-check`, `just win-test-int` | `just win-e2e E2E-13` (+ the Windows column of touched journeys) |
| WSL code (deploy, bridge, keeper, discovery, boot rule) | `just test-int wsl` (Linux simulation) | `just e2e-wsl <ids>` on the Windows host (developer-safe subset: no `wsl --shutdown`) |
| Test harness itself | `just test-unit zookeepr-testkit` | `just e2e --tier fast` |

**Steps:**
1. `just e2e-acs <task-id|AC|E2E-nn>` lists the journeys and suites whose AC lists intersect the task (from §7), with their milestone.
2. Write or extend the lowest-tier tests first (§1.1 placement rule). Then extend the journey steps for the task's ACs, tagged with their AC ids.
3. Run the commands from the table until green.
4. Run `just e2e --tier fast` once (target ≤ 5 min locally) and, from M2, `just e2e-coverage`.
5. On a failure: read `target/e2e-artifacts/<test>/<seed>/summary.md` and the timeline. Reproduce with `just e2e <id> --seed <s> --repeat 20`. Fix the cause; never raise a deadline, add a retry or quarantine.
6. **Hand-off** lists:
   - the journeys and suites run, with results;
   - the AC ids with `pass`, `fail` or `human-pending` (the WSL prechecks stay `human-pending`);
   - any artefact paths;
   - any proposed quarantine, as a request to the user, never an edit.

**Never, to make a test pass:**
- weaken or delete an assertion;
- lengthen a deadline without a reason recorded in the test;
- add a retry or a sleep over 100 ms;
- add `#[ignore]`;
- edit `QUARANTINE.toml`, an acceptance file or a fixture's expected values;
- special-case test hooks in product logic.

**Recipes** (justfile; added with the testkit in M1.X7; `just e2e-coverage` and the `flake-hunt` wiring come in M2):

| Recipe | Does |
|---|---|
| `just test-unit [crate]` | `cargo nextest run --profile default -E 'kind(lib) \| kind(bin) \| binary(/^fast_/)' [-p crate]` |
| `just test-int [INT-nn\|area\|filter…] [--seed S] [--partition …]` | `just e2e-build`, then `cargo nextest run --profile int --features test-hooks` filtered by suite id (from §4), area (`core`, `pty`, `git`, `cli`, `agent`, `usage`, `wsl`, `app`, `ssh`; suites and areas are declared in `ci/test-areas.txt`), a test target's name or a nextest filter; `ZOOKEEPR_TEST_SCALE` defaults to `pr` |
| `just e2e [E2E-nn…] [--tier fast\|full] [--seed S] [--repeat N] [--partition …]` | `just e2e-build`, then `cargo nextest run --profile e2e -E 'binary(e2e_journeys) \| binary(e2e_windows)'`. Ids map to `test(/^e2e_<nn>_/)`; the default is `--tier fast` |
| `just e2e <id>` | the same, for one journey (`just e2e E2E-04`) |
| `just e2e-build-wsl` | (Linux) builds the musl `zookeepr` with `test-hooks` and the testkit helpers (`zk-fake-harness`, `zk-test-block`, `zk-probe`, `zk-emit`, `git-shim`) for `x86_64-unknown-linux-musl` into `target/e2e/bin/linux/`, which the WSL tests pipe into the distro (the app's deploy finds `linux/zookeepr` beside it) |
| `just e2e-wsl [--wsl2] [E2E-nn…]` | (Windows) the WSL tests (`binary(e2e_wsl)`, `_wsl2` tests only with `--wsl2`) and `int_wsl_deploy` against the distros named by `ZOOKEEPR_TEST_WSL_DISTRO`, `ZOOKEEPR_TEST_WSL_SECOND` and `ZOOKEEPR_TEST_WSL_NOINTEROP` (defaults `zk-e2e-ubuntu`, `zk-e2e-second`, `zk-e2e-nointerop`, imported by `ci/wsl/setup.ps1`); needs `target/e2e/bin/linux/` (`just e2e-build-wsl` on Linux, or the `test-bins-wsl` artifact) |
| `just win-wsl-setup [--wsl2]`, `just win-e2e-wsl [E2E-nn…]` | from the WSL dev box: import the three test distros on the Windows side (`ci/wsl/setup.ps1`, WSL1 unless `--wsl2`), and run `just e2e-wsl` there through the `just win` sync with this checkout's `just e2e-build-wsl` staged; `just win-wsl-setup --remove` unregisters them |
| `just win-e2e-wsl2 [--record]` | the release-time WSL2 run of §5.3 (detached from WSL, `--wsl2`, `ZOOKEEPR_TEST_ALLOW_WSL_SHUTDOWN=1`); `--record` turns its result file into the commit's `refs/notes/e2e-wsl2` note |
| `just e2e-build` | builds `zookeepr` (`test-hooks`), `zookeepr-app` (`ui-test,test-hooks`) and the testkit helpers into `target/e2e/bin/` |
| `just win-test-int`, `just win-e2e [E2E-nn…]` | Windows-side runs through the `just win` sync |
| `just e2e-acs <task\|AC\|id>` | prints the journey/suite ↔ AC mapping from §7 |
| `just e2e-coverage` (M2) | the traceability lint: every AC id in §7 exists; every `e2e`/`integration`/`windows`/`wsl` criterion appears in §7.2 or §7.3; every journey whose milestone is reached has an `e2e_<nn>_*` test whose `#[zk_journey]` AC list equals its §7.2 row (`ci/e2e-coverage.py`). The milestone in progress is the highest with a ticked ROADMAP task; a journey's part in an earlier milestone is due, its part in the milestone in progress is due once every ROADMAP task of that milestone whose entry names the journey (e.g. M3.X4, M3.B2 for `E2E-20 … E2E-23`) is ticked, or, if none names it, once the whole milestone is ticked. A journey's tests are required once its first §3.1 milestone is due; they tag only ACs of its row, and once its last milestone is due they tag all of them (before that, the rest is printed as pending). The WSL-only journeys are due once M3.B2 provides the runner |
| `just e2e-artifacts [test]` | prints the latest `summary.md` and the artefact paths |
| `just git-fixtures-record` | re-records the INT-06 porcelain fixtures with the current git |

---

## 7. Traceability

### 7.1 Counts

`just e2e-coverage` prints how many criteria are traced, and how many of them in a journey, in a named INT suite and in §7.3.

UI criteria (`docs/ui/ACCEPTANCE.md`) cited in journeys keep their primary method in the UI suite. The journeys add evidence against real daemons; they do not replace the FakeCore tests.

### 7.2 Journey and suite → acceptance criteria

| Journey / suite | Acceptance criteria |
|---|---|
| E2E-01 | AC-STATE-01, AC-STATE-02, AC-STATE-24, AC-PERSIST-01, AC-PERSIST-24, AC-CORE-09, AC-PROTO-41, AC-PROJ-05, AC-PROJ-07, AC-WT-01, AC-WT-02, AC-WT-05, AC-WT-06, AC-WT-07, AC-WT-09, AC-WTREE-01, AC-WTREE-08, AC-WTREE-10, AC-WTREE-11, AC-WTREE-16, AC-AGENT-22, AC-AGENT-26, AC-AGENT-19, AC-AGENT-10, AC-NOTIF-01, AC-NOTIF-03, AC-NOTIF-04, AC-NOTIF-09, AC-NOTIF-10, AC-TRAY-13, AC-TRAY-18, AC-TRAY-23, AC-STAT-10, AC-STAT-14, AC-CLI-27, AC-CLI-28, AC-PROTO-40, AC-GIT-10, AC-GIT-14 |
| E2E-02 | AC-TRAY-01, AC-CORE-41, AC-CORE-51, AC-CLI-09, AC-CLI-11, AC-CLI-14, AC-CLI-24, AC-CLI-26, AC-CLI-28, AC-CLI-32, AC-CLI-40, AC-WTREE-29, AC-AGENT-24, AC-AGENT-34, AC-AGENT-35, AC-AGENT-45, AC-PROTO-08, AC-PROTO-17, AC-PROTO-43, AC-NOTIF-08, AC-TRAY-15, AC-SHELL-20, AC-UPG-05, AC-PKG-25 |
| E2E-03 | AC-CORE-01, AC-TRAY-01, AC-TRAY-03, AC-PROTO-16, AC-PROTO-17, AC-PROTO-18, AC-PROTO-27, AC-PROTO-35, AC-PROTO-37, AC-PROTO-42, AC-VT-12, AC-VT-13, AC-VT-14, AC-VT-17, AC-VT-20, AC-VT-22, AC-CORE-39, AC-TERM-09, AC-PERF-12 |
| E2E-04 | AC-CORE-06, AC-PROTO-35, AC-PERSIST-13, AC-PERSIST-14, AC-RESUME-01, AC-RESUME-03, AC-RESUME-06, AC-RESUME-07, AC-RESUME-09, AC-RESUME-10, AC-RESUME-11, AC-RESUME-15, AC-RESUME-16, AC-RESUME-19, AC-RESUME-20, AC-RESUME-22, AC-RESUME-23, AC-RESUME-24, AC-AGENT-23, AC-AGENT-40, AC-STATE-08, AC-STATE-09, AC-STATE-10, AC-STATE-14, AC-STATE-15, AC-STATE-21, AC-STAT-08 |
| E2E-05 | AC-PERSIST-12, AC-RESUME-01, AC-RESUME-13, AC-RESUME-21, AC-CORE-45, AC-PKG-20, AC-TRAY-24, AC-NOTIF-08 |
| E2E-06 | AC-UPG-01, AC-UPG-02, AC-UPG-09, AC-UPG-10, AC-UPG-11, AC-UPG-12, AC-UPG-13, AC-PROTO-10, AC-PROTO-11, AC-PROTO-14, AC-CLI-06, AC-CLI-41, AC-RESUME-08, AC-STATE-12, AC-STATE-13, AC-STATE-23 |
| E2E-07 | AC-WTREE-19, AC-WTREE-20, AC-WTREE-21, AC-WTREE-22, AC-WTREE-23, AC-WTREE-25, AC-WTREE-27, AC-CLI-43, AC-RESUME-12 |
| E2E-08 | AC-WTREE-11, AC-WTREE-12, AC-WTREE-13, AC-AGENT-45, AC-WT-04, AC-WT-08, AC-WT-13 |
| E2E-09 | AC-PROJ-11, AC-PROJ-13, AC-PROJ-17, AC-PROJ-18, AC-PROJ-20, AC-PROJ-21, AC-PROJ-23, AC-PROJ-24, AC-PROJ-25, AC-PROJ-27, AC-PROJ-28, AC-PROJ-33, AC-PERSIST-28 |
| E2E-10 | AC-USE-01, AC-USE-06, AC-USE-15, AC-USE-22, AC-USE-23, AC-USE-25, AC-USE-26, AC-USE-27, AC-USE-30, AC-USE-31, AC-USE-32, AC-USE-33, AC-USE-34, AC-USE-35, AC-USE-37, AC-USE-38, AC-USE-44, AC-USAGE-07, AC-USAGE-10 |
| E2E-11 | AC-CLI-05, AC-SEC-07, AC-SEC-17, AC-CORE-03, AC-CORE-06, AC-CORE-52, AC-CORE-53, AC-USE-10 |
| E2E-12 | AC-SKILL-08, AC-SKILL-11, AC-SKILL-13, AC-SKILL-14, AC-SKILL-15, AC-SKILL-16, AC-SKILL-17, AC-SKILL-18, AC-SKILL-21, AC-SKILL-22, AC-SKILL-23, AC-SKILL-24, AC-SKILL-26, AC-SKILL-27, AC-PANEL-35, AC-PANEL-48, AC-PANEL-51 |
| E2E-13 | AC-CORE-30, AC-CORE-31, AC-CORE-32, AC-CORE-33, AC-CORE-34, AC-PTY-01, AC-PTY-02, AC-PTY-20, AC-PTY-21, AC-PTY-22, AC-PTY-23, AC-PTY-24, AC-PTY-25, AC-PTY-29, AC-PTY-30, AC-WSL-10, AC-WSL-11, AC-AGENT-36, AC-AGENT-37, AC-AGENT-38, AC-AGENT-39, AC-RESUME-24, AC-STATE-17, AC-STATE-18, AC-UPG-01, AC-UPG-02, AC-PROTO-35, AC-SHELL-04 |
| E2E-14 | AC-PROTO-05, AC-PROTO-17, AC-PROTO-21, AC-PROTO-22, AC-VT-22, AC-VT-27, AC-PERF-09, AC-BUD-12 |
| E2E-15 | AC-PANEL-20, AC-PANEL-21, AC-PANEL-22, AC-PANEL-25, AC-RAIL-07, AC-NOTIF-10, AC-NOTIF-13, AC-TRAY-23, AC-STAT-14, AC-AGENT-19 |
| E2E-16 | AC-CORE-12, AC-CORE-14, AC-CORE-15, AC-CORE-16, AC-CORE-17, AC-CORE-38, AC-CORE-39, AC-CORE-42, AC-CORE-43, AC-CORE-44, AC-TRAY-02, AC-TRAY-03, AC-TRAY-04, AC-TRAY-21, AC-TRAY-25, AC-MODAL-40, AC-RESUME-07, AC-RESUME-39, AC-CLI-18 |
| E2E-17 | AC-ENV-03, AC-ENV-11, AC-ENV-12, AC-ENV-13, AC-ENV-16, AC-ENV-19, AC-ENV-20, AC-PKG-19, AC-WSL-55, AC-AGENT-16 |
| E2E-18 | AC-RAIL-03, AC-RAIL-14, AC-STATE-01, AC-STATE-02, AC-STATE-05, AC-STATE-24, AC-TERM-08, AC-PROTO-25, AC-NOTIF-09, AC-NOTIF-13, AC-TABS-13, AC-TABS-20, AC-TABS-25, AC-TREE-12, AC-MODAL-27, AC-MODAL-28, AC-MODAL-29, AC-MODAL-38, AC-MODAL-40, AC-TRAY-03 |
| E2E-32 | AC-PERSIST-13, AC-RESUME-01, AC-STATE-08, AC-STATE-10, AC-KEY-11 |

| E2E-31 | AC-TABS-13, AC-TABS-20, AC-TABS-21, AC-MODAL-01, AC-MODAL-09, AC-MODAL-12, AC-MODAL-26, AC-MODAL-27, AC-MODAL-28, AC-MODAL-29, AC-MODAL-38, AC-TREE-12, AC-TRAY-01, AC-STATE-08, AC-TERM-08, AC-PAL-11, AC-PAL-15, AC-PAL-18, AC-PAL-24, AC-MENU-03, AC-MENU-04 |
| E2E-33 | AC-STATE-01, AC-STATE-02, AC-STATE-24, AC-PROJ-04, AC-PROJ-06, AC-PROJ-09, AC-PROJ-32, AC-CLI-21, AC-MODAL-38 |
| E2E-34 | AC-KEY-02, AC-KEY-03, AC-KEY-10, AC-TABS-25 |
| E2E-35 | AC-ERR-01, AC-ERR-02, AC-ERR-03, AC-ERR-04, AC-ERR-05, AC-ERR-06 |
| E2E-36 | AC-PKG-30, AC-PKG-31, AC-PKG-32, AC-RAIL-24, AC-STATE-27 |
| E2E-37 | AC-RESUME-37, AC-AGENT-54, AC-MODAL-39, AC-PANEL-57 |
| E2E-38 | AC-KEY-17, AC-SSH-12, AC-SSH-21, AC-SSH-40, AC-SSH-42, AC-SSH-43, AC-SSH-47, AC-SSH-104, AC-RAIL-26 |
| E2E-39 | AC-SSH-23, AC-SSH-48, AC-SSH-49, AC-SSH-50, AC-SSH-51, AC-SSH-52, AC-SSH-53, AC-SSH-54, AC-SSH-56, AC-SSH-77 |
| E2E-40 | AC-SSH-40, AC-SSH-43, AC-SSH-72, AC-SSH-73, AC-SSH-104 |
| E2E-41 | AC-SSH-56, AC-SSH-75, AC-SSH-76, AC-SSH-77 |
| E2E-42 | AC-CORE-63, AC-PROJ-44, AC-TERM-26 |
| E2E-43 | AC-RAIL-29, AC-RAIL-30 |
| E2E-20 | AC-WSL-01, AC-WSL-04, AC-WSL-21, AC-WSL-26, AC-WSL-31, AC-WSL-33, AC-PROTO-09, AC-ENV-05, AC-ENV-10, AC-ENV-17, AC-PERSIST-22, AC-WSL-51, AC-SHELL-01, AC-SHELL-11, AC-SHELL-18, AC-CORE-25, AC-WSL-13, AC-PTY-13, AC-GIT-05, AC-PROJ-31, AC-SKILL-19, AC-VT-12 |
| E2E-21 | AC-WSL-08, AC-WSL-09, AC-WSL-10, AC-WSL-12, AC-WSL-37, AC-WSL-38, AC-WSL-39, AC-WSL-40, AC-WSL-41, AC-WSL-45, AC-WSL-58, AC-WSL-60, AC-CORE-43 |
| E2E-22 | AC-RESUME-26, AC-STATE-06, AC-STATE-07, AC-STATE-25, AC-WSL-21 |
| E2E-23 | AC-CORE-54, AC-WSL-53, AC-WSL-54, AC-WSL-56 |
| E2E-30 | AC-KEY-11, AC-KEY-12, AC-RAIL-14, AC-RAIL-19, AC-TRAY-01, AC-TRAY-03, AC-STATE-06, AC-STATE-25, AC-STATE-34, AC-TERM-08, AC-CORE-39, AC-CORE-41, AC-CLI-41 |
| INT-01 | AC-PROTO-03, AC-PROTO-04, AC-PROTO-06, AC-PROTO-10, AC-PROTO-44 |
| INT-02 | AC-CORE-04, AC-CORE-06, AC-CORE-15, AC-CORE-50, AC-PROTO-07, AC-PROTO-29, AC-PROTO-35, AC-STATE-10 |
| INT-03 | AC-PROTO-19, AC-PROTO-20, AC-PROTO-21, AC-PROTO-22, AC-PROTO-28, AC-PROTO-30, AC-PROTO-31, AC-PROTO-32, AC-PROTO-33, AC-PROTO-34, AC-PROTO-36, AC-PTY-09, AC-PTY-31, AC-PTY-32, AC-PTY-33, AC-PTY-34, AC-VT-21, AC-VT-27, AC-PROTO-49, AC-PTY-36 |
| INT-04 | AC-AGENT-33, AC-PTY-15, AC-WTREE-14, AC-WTREE-15, AC-WTREE-31, AC-UPG-03, AC-UPG-09, AC-PROTO-15, AC-CLI-07, AC-CLI-38, AC-CORE-50, AC-GIT-04, AC-GIT-16 |
| INT-05 | AC-PERSIST-05, AC-PERSIST-06, AC-PERSIST-08, AC-PERSIST-14, AC-PERSIST-15, AC-PERSIST-17, AC-PERSIST-18, AC-PERSIST-19, AC-PERSIST-23, AC-PERSIST-26, AC-USE-44 |
| INT-06 | AC-GIT-01, AC-GIT-02, AC-GIT-03, AC-GIT-06, AC-GIT-07, AC-GIT-08, AC-GIT-09, AC-GIT-10, AC-GIT-11, AC-GIT-33, AC-WTREE-01, AC-WTREE-04, AC-WTREE-05, AC-WTREE-10, AC-WTREE-11, AC-WTREE-13, AC-WTREE-19, AC-WTREE-20 |
| INT-07 | AC-SHELL-01, AC-SHELL-02, AC-SHELL-03, AC-SHELL-04, AC-SHELL-05, AC-SHELL-06, AC-SHELL-07, AC-SHELL-08, AC-SHELL-09, AC-SHELL-10, AC-SHELL-11, AC-SHELL-12, AC-SHELL-13, AC-SHELL-14, AC-SHELL-16, AC-SHELL-17, AC-SHELL-18, AC-SHELL-19, AC-SHELL-23, AC-SHELL-24, AC-SHELL-25, AC-SHELL-26, AC-SHELL-27 |

### 7.3 Criteria with `e2e`, `integration`, `windows` or `wsl` verification that no journey covers, and where they run

Each of these runs in the test file its criterion names. The suite below owns it (its job, tier and shard) and is where it is extended. Criteria marked † are CI-workflow or release-workflow steps, not test binaries.

| Assigned to | Criteria |
|---|---|
| INT-08 Daemon lifecycle and layout | AC-PERSIST-37, AC-PERSIST-38, AC-BUD-01, AC-CORE-05, AC-CORE-07, AC-CORE-18, AC-CORE-19, AC-CORE-21, AC-CORE-26, AC-CORE-27, AC-CORE-28, AC-CORE-37, AC-CORE-47, AC-CORE-48, AC-CORE-49, AC-CORE-55, AC-CORE-56, AC-CORE-57, AC-CORE-58, AC-CORE-60, AC-CORE-62, AC-CORE-64, AC-CORE-66, AC-ENV-07, AC-ENV-23, AC-ENV-08, AC-PROTO-26, AC-PROTO-39, AC-PROTO-47, AC-SEC-01, AC-SEC-02, AC-PERSIST-29, AC-PERSIST-30, AC-PERSIST-31, AC-PERSIST-32, AC-UPG-15, AC-ERR-08, AC-ERR-09, AC-RESUME-42, AC-RESUME-43, AC-PERSIST-35, AC-PERSIST-36, AC-PERSIST-40 |
| INT-09 PTY and VT | AC-PTY-04, AC-PTY-05, AC-PTY-07, AC-PTY-08, AC-PTY-10, AC-PTY-11, AC-PTY-12, AC-PTY-14, AC-PTY-38, AC-PTY-40, AC-PTY-41, AC-PTY-16, AC-PTY-17, AC-PTY-18, AC-PTY-19, AC-SEC-10, AC-VT-15, AC-VT-29, AC-VT-35 |
| INT-10 Agents and resume | AC-NOTIF-07, AC-NOTIF-23, AC-NOTIF-27, AC-NOTIF-25, AC-RESUME-47, AC-RESUME-48, AC-RESUME-49, AC-RESUME-50, AC-RESUME-51, AC-AGENT-58, AC-RESUME-45, AC-RESUME-46, AC-AGENT-57, AC-SKILL-03, AC-SKILL-12, AC-SKILL-20, AC-SKILL-25, AC-AGENT-15, AC-AGENT-17, AC-AGENT-48, AC-AGENT-55, AC-RESUME-30, AC-AGENT-18, AC-AGENT-21, AC-AGENT-25, AC-AGENT-27, AC-AGENT-29, AC-AGENT-30, AC-AGENT-31, AC-AGENT-32, AC-AGENT-41, AC-AGENT-43, AC-AGENT-44, AC-AGENT-47, AC-AGENT-49, AC-AGENT-50, AC-AGENT-51, AC-AGENT-52, AC-AGENT-53, AC-AGENT-54, AC-AGENT-56, AC-RESUME-37, AC-RESUME-38, AC-CLI-45, AC-CLI-46, AC-SEC-18, AC-NOTIF-21, AC-NOTIF-16, AC-NOTIF-17, AC-NOTIF-22, AC-RESUME-05, AC-RESUME-14, AC-RESUME-27, AC-RESUME-32, AC-RESUME-33, AC-RESUME-35, AC-RESUME-40, AC-RESUME-41, AC-RESUME-44 |
| INT-11 CLI contract | AC-CLI-01, AC-CLI-02, AC-CLI-03, AC-CLI-04, AC-CLI-10, AC-CLI-12, AC-CLI-13, AC-CLI-15, AC-CLI-16, AC-CLI-17, AC-CLI-19, AC-CLI-20, AC-CLI-21, AC-CLI-22, AC-CLI-23, AC-CLI-25, AC-CLI-29, AC-CLI-31, AC-CLI-34, AC-CLI-35, AC-CLI-37, AC-CLI-39, AC-CLI-42, AC-CLI-51, AC-CLI-55, AC-CLI-56, AC-CLI-57, AC-CLI-58, AC-CLI-59, AC-SEC-15, AC-SEC-16, AC-CLI-60, AC-CLI-61, AC-CLI-62, AC-CLI-63, AC-CLI-65, AC-CLI-67, AC-CLI-68, AC-CLI-69, AC-CLI-70 |
| INT-12 Projects, git, worktrees | AC-GIT-15, AC-GIT-17, AC-GIT-18, AC-PROJ-01, AC-PROJ-02, AC-PROJ-03, AC-PROJ-04, AC-PROJ-08, AC-PROJ-09, AC-PROJ-10, AC-PROJ-12, AC-PROJ-14, AC-PROJ-15, AC-PROJ-19, AC-PROJ-22, AC-PROJ-29, AC-PROJ-30, AC-PROJ-36, AC-WTREE-02, AC-WTREE-07, AC-WTREE-09, AC-WTREE-17, AC-WTREE-24, AC-WTREE-28, AC-WTREE-32, AC-WTREE-33, AC-GIT-22, AC-GIT-23, AC-GIT-24, AC-GIT-25, AC-GIT-26, AC-GIT-27, AC-GIT-28, AC-GIT-34, AC-GIT-29, AC-GIT-30, AC-GIT-31, AC-GIT-32, AC-PROJ-37, AC-PROJ-38, AC-PROJ-39, AC-PROJ-40, AC-PROJ-41, AC-PROJ-42, AC-PROJ-43, AC-PROJ-44 |
| INT-13 WSL logic on Linux | AC-WSL-02, AC-WSL-03, AC-WSL-05, AC-WSL-06, AC-WSL-27, AC-WSL-28, AC-WSL-29, AC-WSL-30, AC-WSL-34, AC-WSL-35, AC-WSL-42, AC-WSL-46, AC-WSL-61, AC-WSL-62 |
| INT-17 Servers over SSH | AC-SSH-01, AC-SSH-02, AC-SSH-03, AC-SSH-05, AC-SSH-06, AC-SSH-07, AC-SSH-08, AC-SSH-09, AC-SSH-10, AC-SSH-11, AC-SSH-62, AC-SSH-63, AC-SSH-64, AC-SSH-81, AC-SSH-88, AC-SSH-89, AC-SSH-90, AC-SSH-83, AC-SSH-84, AC-SSH-85, AC-SSH-86, AC-SSH-12, AC-SSH-103, AC-SSH-13, AC-SSH-14, AC-SSH-15, AC-SSH-16, AC-SSH-17, AC-SSH-18, AC-SSH-21, AC-SSH-22, AC-SSH-23, AC-SSH-26, AC-SSH-27, AC-SSH-28, AC-SSH-31, AC-SSH-32, AC-SSH-43, AC-SSH-46, AC-SSH-47, AC-SSH-51, AC-SSH-52, AC-SSH-53, AC-SSH-54, AC-SSH-55, AC-SSH-58, AC-SSH-92, AC-SSH-93, AC-SSH-94, AC-SSH-96, AC-SSH-97, AC-SSH-98, AC-SSH-99, AC-SSH-101, AC-SSH-102 |
| INT-14 Usage and network security | AC-SEC-08, AC-SEC-11, AC-SEC-12, AC-SEC-14, AC-SEC-19, AC-USE-04, AC-USE-07, AC-USE-08, AC-USE-09, AC-USE-21, AC-USE-42, AC-USE-43, AC-USE-46 |
| INT-15 App-side integration | AC-PKG-16, AC-PKG-17, AC-PKG-18, AC-PROJ-32 |
| INT-16 Windows platform | AC-ENV-09, AC-PKG-27, AC-GIT-19, AC-GIT-20, AC-PKG-07, AC-PKG-08, AC-PKG-09, AC-PKG-10, AC-PKG-11, AC-PKG-12, AC-PKG-13, AC-PROJ-06, AC-PTY-26, AC-PTY-27, AC-PTY-35, AC-SEC-04, AC-SEC-05, AC-SEC-06, AC-SEC-09, AC-VT-09, AC-WSL-15, AC-WSL-16, AC-WSL-17, AC-WSL-18, AC-WSL-52, AC-PTY-37, AC-PTY-39 |
| † `linux`, `smoke-2204`, `windows`, `deny`, `test-policy`/`ci-lint` jobs | AC-BUD-16, AC-PKG-28, AC-PKG-33, AC-BUILD-01, AC-BUILD-02, AC-BUILD-03, AC-BUILD-04, AC-BUILD-05, AC-BUILD-06, AC-BUILD-07, AC-BUILD-08, AC-BUILD-09, AC-BUILD-10, AC-BUILD-12, AC-BUILD-13, AC-BUILD-14, AC-BUILD-15, AC-BUILD-16, AC-BUILD-18, AC-BUILD-20, AC-BUILD-27, AC-BUILD-28, AC-BUILD-29, AC-BUILD-30, AC-CORE-35, AC-LIC-01, AC-LIC-02, AC-LIC-04, AC-LIC-05, AC-LIC-06, AC-LIC-08, AC-LIC-09, AC-PTY-03, AC-VT-01, AC-VT-05, AC-VT-08, AC-VT-10, AC-VT-11, AC-PKG-29 |
| † `mutants-pr` and `mutants-canary` jobs, `mutants-weekly.yml` (D18a, §5.5) | AC-BUILD-21, AC-BUILD-22, AC-BUILD-23, AC-BUILD-24, AC-BUILD-25, AC-BUILD-26 |
| † `release.yml` jobs | AC-BUILD-19, AC-LIC-03, AC-PKG-01, AC-PKG-02, AC-PKG-03, AC-PKG-04, AC-PKG-05, AC-PKG-06, AC-PKG-14, AC-PKG-15, AC-PKG-22 |
| `dogfood-linux`, `dogfood-windows` jobs (`just dogfood-check`, `docs/dogfooding.md`) | AC-CLI-44, AC-ENV-21, AC-ENV-22 |
| `just perf` / `just perf-win` (perf harness, `docs/perf.md`) | AC-BUD-09, AC-BUD-10, AC-BUD-11, AC-BUD-14, AC-BUD-19, AC-BUD-23, AC-WSL-07, AC-WSL-44 |
| Manual checklists only (`human-pending`) | AC-BUILD-17 (`docs/checklists/release-evidence.md::win-from-wsl`), AC-GIT-21 (M5.X3), AC-LIC-07 (M0.B9 review), AC-WSL-57 (M5.X4) |

**Manual criteria with an automated precheck** (they stay `human-pending` until the checklist evidence is recorded):
- AC-WSL-08, AC-WSL-12, AC-WSL-45 (E2E-21);
- AC-WSL-56 (E2E-23);
- AC-RESUME-26 (E2E-22);
- AC-SKILL-19 (E2E-20);
- the launcher parts of AC-CORE-34 and AC-WSL-10 (E2E-13 automates the job and membership parts only).

**Manual criteria with no automation here:**
- AC-AGENT-46 (real harness matrix);
- AC-CLI-36 (real sandboxes);
- AC-NOTIF-18, AC-NOTIF-20 (real Windows toasts);
- the manual parts of AC-CORE-42/43/45 (real login, real tray host).

---

## 8. Decisions needed

These are the points where this plan needs a change outside this file. Nothing here changes a product behaviour.

1. **Workspace shape (adopted).** AC-BUILD-02 allows five shipped crates plus the test-only `zookeepr-testkit`, which appears only in `[dev-dependencies]`; the testkit boundary rule (§2.1) is part of `boundary-check`.
2. **CI job list (adopted).** AC-BUILD-10 lists `int-e2e-linux`, `int-e2e-windows` and `test-policy`, and `ci-lint` checks the nightly and weekly workflows of §5.1.
3. **Test paths (adopted).** The *Test* fields of the acceptance files already point into the testkit (`crates/zookeepr-testkit/…`).
4. **Test hooks (adopted).** The hooks of §2.10 are in the plan, and `ci/test-hook-names.txt` (M1.X7) lists every name, including `test.clock`, `test.release` and `--e2e-control`.
5. **Fake harness (adopted).** The fake harness is one Rust binary instead of POSIX-sh scripts (M3.X3). The `fake.log` record and the control commands are kept, and script files select behaviour.
6. **AppDriver mode (open).** `AppDriver` (M2) depends on M0.S3 confirming that the headless window can be pumped by real IO (§2.6); the fallback is a hidden or weston-headless window.
7. **WSL runner (decided).** No self-hosted runner: CI runs WSL1 on hosted runners and the WSL2-only tests run locally before each release (DECISIONS 2026-12-17, §5.3).
