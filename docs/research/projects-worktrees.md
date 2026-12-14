> Non-authoritative research. Superseded by docs/DECISIONS.md wherever they conflict.

# Projects, environments & git worktrees

> **Research input, not authoritative.** This was written during planning on 2026-12-13. Where it disagrees with [`../DECISIONS.md`](../DECISIONS.md), the decision record wins. Superseded topics include: PTYs in the GUI process, the `zk`/`ZK_*` names, the `zk guest`/`zk-host` relay, passive-only usage, the right agent panel and `~/.cache` deploy paths. See [`../PLAN.md`](../PLAN.md) for the current design.

Scope: the hierarchy Environment → Project → Worktree → Terminal, how zookeepr talks to git (Windows native, Linux, WSL), where worktrees go, the optional per-repo config file, what gets persisted and restored, and the `zk` commands this subsystem adds.

Reference revisions read: herdr-app `3b155aa` (2026-12-12), herdr-core `2df14d7` (2026-12-12), orca `a6551ed1` (2026-12-13).
Licences: Herdr is Apache-2.0, so copying code is fine if we keep the licence notice and list changes in NOTICE/THIRD-PARTY. Orca is MIT, so copying is fine if we keep the copyright notice. Note: **Orca is not a Rust app.** It is Electron/TypeScript. Only `native/orca-terminal-host`, `native/orca-sidecar` and `native/windows-*` are Rust, and none of the project or worktree logic is in them. From Orca we take ideas and conventions, not code.

---

## TL;DR recommendation

1. **Use a four-level model that the UI also follows:** `Environment` (`native` = Windows or Linux, or `wsl:<distro>`) → `Project` (a git repo's main checkout, or a plain folder) → `Worktree` (the main checkout plus linked worktrees, **listed from git every time and never stored as truth**) → `TerminalTab` (N per worktree; an agent is just a terminal whose launch is an agent).
2. **What "tabs per environment" means in the UI:** a small environment switcher on the far left of the top strip (hidden when there is only one environment, e.g. on Linux), then one tab per **project** of the active environment. The left sidebar lists the active project's worktrees and their terminals with agent-status dots. Environment and project tabs show an attention badge when a terminal under them is blocked or done.
3. **Git means the `git` CLI, run inside the project's environment, behind one `EnvExec` seam.** Windows projects use `git.exe` with `CREATE_NO_WINDOW`; Linux uses `git` directly. WSL projects go through terminal core's per-distro **`zk-host`** helper (`Env::exec(argv, cwd, env)` over the `wsl.exe` stdio that is already open), so there is no `wsl.exe` startup cost per call. We never run Windows git on `\\wsl$`/`\\wsl.localhost` paths, and we do not use gix or libgit2. Direct `wsl.exe --exec` is only a fallback for when `zk-host` is down.
4. **Default worktree location is central, per environment:** `~/zookeepr/worktrees/<repo>/<slug>`, where `~` is that environment's home (WSL ext4 home, `%USERPROFILE%` on Windows). Herdr and Orca do the same. It can be overridden per project. Branch = optional prefix (default none) + name; slug = sanitized branch. Store the base branch in `git config branch.<b>.base`, the same key Orca uses.
5. **Status refresh is event-driven, with no fs watchers.** Refresh when a terminal command finishes (OSC 133;D), when its cwd changes (OSC 7), when an agent changes state, after any zk/git mutation, and when the window regains focus. As a fallback, poll **only the active project** every 60 s while the window is focused (Herdr's `FOLDER_FALLBACK`). On Linux/WSL a whole-project refresh is **one `exec` of a small `sh` script** that runs `git status --porcelain=v2 --branch -z` for every worktree. Always pass `--no-optional-locks`.
6. **Optional per-repo `.zookeepr.toml` with only four keys:** `[worktree] base`, `copy` (literal paths copied from the main checkout), `setup` (runs in a visible "setup" terminal) and `teardown`. Repo-supplied commands run only after the user approves their SHA-256 once; the hash is stored in app state. `orca.yaml` is not read in v1.
7. **Removal is safe by default.** It refuses the main checkout, locked worktrees, the caller's own worktree, and dirty worktrees without `--force`. It closes the worktree's terminals and waits for exit (Windows cannot delete a cwd that is in use), then runs `git worktree remove`. **The branch is kept** unless `--delete-branch`, which uses safe `git branch -d`.
8. **Persistence:** user-edited `config.toml` (`%APPDATA%\zookeepr` or `~/.config/zookeepr`) and app-written `workspace.json` (`%LOCALAPPDATA%\zookeepr` or `~/.local/state/zookeepr`), both written atomically and debounced. `ZOOKEEPR_HOME` overrides both. All paths are stored in the environment's own syntax (Linux paths for WSL). All app state stays on the host OS.
9. **Restore is lazy.** Startup restores environments, projects and tab state without starting WSL distros. A project's terminals are respawned in their last cwd the first time it is shown. Agent tabs with a known session id are relaunched with the harness's resume flag. Resuming only reopens the session; it never sends a prompt.
10. **CLI** (over AgentsControl's socket): `zk env list`, `zk project add|list|remove`, `zk worktree list|current|create|remove|prune`. JSON results, stable error codes, idempotent create. `--agent/--prompt` on `worktree create` are handed to the agents subsystem.

---

## How Herdr does it

**There is no project concept; there are flat "spaces".**
- `herdr-app/src/model.rs:30-46`: `Space { id, name, folder, machine, tabs: Vec<Tab>, active, rest }`. A space is "a place to work, plus the folder its new terminals start in". If `name` is empty, the space is named after its first terminal's checkout (`Model::space_name`, `model.rs:~290-302`, which uses `FolderInfo.top`).
- `model.rs:11-28`: `Tab { id, name, root: Node, focused, before, zoomed, settled, rest }`. A tab is "a named piece of work" holding a split tree of terminal panes (`layout.rs`). `settled` keeps a tab running but out of the lists.
- `model.rs:85-96`: `Model { spaces, active, recent: Vec<Recent>, pane_folders, agents, folder_info }`. `Recent { name, folder }` (`model.rs:48-53`) remembers closed spaces.
- `model.rs:669-674`: `FolderInfo { top, branch }`, per terminal. This is all the git state Herdr keeps: the checkout top level and the branch.
- `model.rs:99-108`: attention priority is blocked > done > working > idle.
- `rest: serde_json::Map` on Space and Tab keeps fields from newer builds when an older build saves (forward compatibility).

**Git probing is cheap and event-driven.**
- `herdr-app/src/window.rs:6070-6093` `folder_info()` runs `git -C <cwd> rev-parse --show-toplevel --abbrev-ref HEAD`: one process gives top level and branch. "not a git repository" is the only answer it treats as "no repo"; other failures are retried.
- `window.rs:6061-6064` `recheck()` re-probes a terminal when its cwd changed, when it went from **busy to not busy** (a command finished, which may mean a checkout or commit), or after `FOLDER_FALLBACK = 60s` (`window.rs:6047-6049`) while the window is active. `window.rs:2810-2850` makes one probe per (machine, cwd) however many terminals share it, on the background executor.
- There are no fs watchers for git.

**Worktrees are a shipped JS "mod", not core code.** File: `herdr-app/defaults/mods/worktree/main.js`.
- Location: `worktrees.directory` setting, default `~/.herdr/worktrees`, layout `<dir>/<repo>/<branch-slug>` (`src/SKILL.md:200-205`).
- `slug()` (`main.js:30-37`) replaces anything that isn't a letter, mark, digit, `._-` with `-`; if nothing is left, it uses `branch-<fnv1a hash>`.
- `repoOf()` (`main.js:116-133`) uses `rev-parse --show-toplevel` and `rev-parse --path-format=absolute --git-common-dir`. Main checkout = common dir minus `/.git`. Handles the `<project>/.bare` layout.
- `checkouts()` (`main.js:44-62`) runs `worktree list --porcelain` plus `for-each-ref --format=%(refname:short)\t%(committerdate:unix) refs/heads`, skips `bare`/`prunable`, and sorts main first, then most recent commit.
- Create (`main.js:213-222`): `show-ref --verify refs/heads/<b>`. If the branch exists: `worktree add <path> <b>`. Otherwise `worktree add -b <b> <path> HEAD`. Then `space.new {folder: path}`: **one space per worktree**.
- Remove (`main.js:239-273`): status check (`--no-optional-locks -c core.fsmonitor=false status --porcelain`), a submodule unpushed-commit check, and a lock check. It then closes the space and **waits up to 10 s for its terminals to stop** before `worktree remove [--force]`. The branch is kept.

**WSL: one global distro.**
- `herdr-app/src/wsl.rs:1-5`: when `wsl` is set in settings, *all* local terminals and commands run inside that one distro, while the app and `~/.config/herdr-app` stay on Windows.
- `wsl.rs:420-449` `command()` builds `wsl.exe -d <distro> --cd <home> -e env PATH=<probed login PATH> -- /bin/sh -c EXEC_IN_DIR sh <dir> <program>`. `EXEC_IN_DIR` (`wsl.rs:405-417`) exists because `wsl.exe --cd` can print a chdir error and still run in `/`.
- `wsl.rs:569-602` `guest_path()` maps `\\wsl.localhost\<distro>\…`, `\\wsl$\…` and `\\?\UNC\…` to `/…` without spawning anything. `linux_path()`/`host_path()` (`wsl.rs:616-675`) fall back to a cached `wslpath`.
- `decode_output()` (`wsl.rs:549`) handles wsl.exe's UTF-16LE output.

**Persistence and restore.**
- `herdr-app/src/persist.rs:16-40` `write_atomic`: temp file + rename, keeps permissions, follows symlinks.
- The space/tab layout document is owned per machine by herdr-core and mirrored (`herdr-app/src/mirror.rs:1-60`, `Document`/`SharedSpace`/`SharedTab`). The per-screen view (selection, focus, recents, attention seen) goes to `view.json` (`window.rs:1449-1458`). App dir: `HERDR_APP_HOME`, otherwise `$XDG_CONFIG_HOME/herdr-app` (`mods.rs:66-69`).
- Terminals survive app restarts because **herdr-core** owns the PTYs (`herdr-core/docs/commands.md:52`: "stop parks kept terminals; next start resumes them or opens shells"). Agents may report a resume command over **OSC 7577** (`herdr-core/crates/herdr-core/src/resume.rs`), which core uses to relaunch them.

**What to take:**
- the `rev-parse` probes and the busy→idle refresh trigger;
- the central worktree directory and slug rules;
- "close terminals and wait, then remove";
- `write_atomic`;
- `guest_path`.

**What to cut:** machines/remote, mods-as-worktree-UI, the core-owned layout document and CAS mirroring, and the one-global-distro model (zookeepr needs several environments side by side).

---

## How Orca does it

Orca is far more complex than zookeepr needs. Its `src/main/git/worktrees/` alone has about 70 non-test modules.

**Model**
- `orca/src/shared/repository/repo-types.ts:44-85`: `Repo { id, path, displayName, badgeColor, kind: git|folder, worktreeBaseRef?, worktreeBasePath?, hookSettings?, connectionId (SSH), executionHostId, externalWorktreeVisibility, … }`.
- Per-worktree metadata (`shared/worktree/meta-types.ts:28+`): `displayName, comment, linkedIssue/PR/Linear/Jira, instanceId, taskFolder*, …`. Everything lives in one big `orca-data.json` (`main/persistence/loading-store/user-data-path.ts:14`) plus SQLite/profile stores.

**Locations and names**
- Default workspace dir `~/orca/workspaces` (`shared/orca-profiles/constants.ts:44-48`), with `nestWorkspaces: true` giving `<dir>/<repo>/<name>` (`shared/settings/default-global-settings.ts:46`; `main/ipc/worktrees/paths/worktree-logic.ts:38-64`).
- Per-repo override `worktreeBasePath`.
- For WSL repos, worktrees are **mirrored into the distro's home** (`~/orca/workspaces`) "avoiding slow 9p stats" (`worktree-logic.ts:225-260`).
- Branch prefix default is `git-username` (`default-global-settings.ts:52`).
- Sanitization (`paths/worktree-name-sanitization.ts`): NFC, keep letters/marks/digits/`._-`, strip `..` and edge dots, rewrite `.lock`, escape Windows device names. Device names are *not* escaped for WSL repos, because only Git for Windows rejects them.

**Base branch**
- Probe order is `origin/HEAD` → `origin/main` → `origin/master` → `main` → `master`, all in **one** `for-each-ref` call (`shared/git/refs/git-default-base-ref.ts:4-30`).
- New branches use `worktree add --no-track -b <b> <path> <base>^{commit}` (`main/git/worktrees/creation/worktree-add.ts:233-260`). Lineage is recorded with `git config --local branch.<b>.base <base>` (`worktree-add.ts:105-130`).

**orca.yaml** (repo root, e.g. `orca/orca.yaml` = `scripts.setup`)
- Schema: `shared/workspace-setup/orca-yaml-hook-types.ts`, parser `orca-yaml.ts:190`.
- Fields: `scripts.{setup,initialize,refresh,archive}`, `setupAgentStartupPolicy`, `defaultTabs`, `commands`, `secrets`, `environmentRecipes` (VMs), `worktree.{sharedDirectories, include}`.
- Setup gets `ORCA_ROOT_PATH`, `ORCA_WORKTREE_PATH`, `ORCA_WORKSPACE_NAME` (`main/workspace-hooks/setup-hook-env-vars.ts`).
- Repo-provided setup commands must match a user-approved **sha256** (`main/workspace-hooks/created-worktree-setup-trust.ts`).
- The `orca-per-workspace-env` skill (`skills/orca-per-workspace-env/SKILL.md`) is about disposable VM/cloud/SSH/container runtimes. **That is out of scope for zookeepr** (no remoting).

**Removal** (`main/git/worktrees/removal/*`)
- Clean-state preflight, at-risk ignored-file detection, submodule checks.
- Windows-specific deletion with long-path handling.
- The branch is kept by default. `--delete-branch` deletes only if the branch is *proven* merged into its base, and never deletes protected default branches (`worktree-branch-removal.ts:56-130`, `verified-merged-branch-guard.ts:31`).
- Archive hook runs before removal (`cli/specs/core.ts:84-105`).

**WSL git routing** (`main/git/command-runner/host-routing/wsl-command-resolution.ts:139-260`)
- A repo whose path is a WSL UNC path runs as `wsl.exe -d <distro> --exec /usr/bin/env PATH=<probed> HOME=<probed> LC_ALL=C … git -C <linuxPath> …` ("direct-git" mode, no login shell per call).
- It sets `GIT_OPTIONAL_LOCKS=0` (`git-environment/git-process-env.ts:26`) and `-c core.longpaths=true` for Windows git.

**Refresh**
- Git common-dir watchers run in a child process (parcel watcher; "unsubscribe races can corrupt the host heap"), plus polling with backoff and a native-upgrade poll (`main/ipc/worktrees/git/*`). That is too heavy for a potato.

**CLI** (`orca/src/cli/specs/worktree-create.ts:9`, `cli/specs/repo.ts`, `cli/specs/core.ts:84`)
- `orca repo add --path`
- `orca worktree create --name [--repo|--project] [--base-branch] [--branch] [--agent] [--prompt] [--setup run|skip|inherit] [--activate] [--json]`
- `orca worktree rm --worktree <sel> [--force] [--delete-branch] [--run-hooks]`
- `orca worktree current`
- Notable conventions: create does **not** switch the visible view unless `--activate`; idempotent retries via `--retry-request`; `rm` refuses `current`/`active` selectors.

**What to take:**
- the base-ref probe list;
- `branch.<b>.base`;
- the setup-trust hash;
- central nested directory;
- WSL "direct git" via `--exec env`;
- branch kept by default;
- `GIT_OPTIONAL_LOCKS=0`;
- CLI shape (no focus steal, `current`, explicit selectors).

**What to cut:**
- SSH/runtime hosts, VM recipes, project groups, task folders, issue/PR links, worktree visibility rules;
- merged-proof branch deletion (`git branch -d` is enough);
- watcher child processes, at-risk-ignored-file scans, sparse checkout, worktree move, YAML.

---

## Options & tradeoffs

### Git access

| Option | Pros | Cons | Verdict |
|---|---|---|---|
| **`git` CLI in the project's env** | Respects the user's config, hooks, credential helpers, LFS, `includeIf`, fsmonitor and safe.directory exactly. In WSL it is the distro's own git on ext4, which is fast and correct. No extra binary size. Herdr and Orca both do this. | Process spawn per call (~5–15 ms on Linux, ~20–50 ms on Windows, plus `wsl.exe` overhead for WSL; all [INFERENCE] estimates). Output must be parsed. | **Choose this** |
| `gix` (gitoxide) | Pure Rust, fast status. Has `worktree add` in recent releases ([gix/src/worktree/add.rs](https://github.com/GitoxideLabs/gitoxide/blob/main/gix/src/worktree/add.rs)). | A Windows-side library cannot reach WSL repos except via `\\wsl$` (9P: slow, wrong perms and line endings). Hooks don't run. Large dependency tree and compile time. Feature gaps vs git ([discussion #2810](https://github.com/GitoxideLabs/gitoxide/discussions/2810)). | No |
| `git2` (libgit2) | Mature. | C dependency (build pain on Windows). Same WSL problem. No `worktree remove` parity, partial config/hook support. | No |

### WSL command execution

| Option | Cost per refresh | Complexity | Verdict |
|---|---|---|---|
| One `wsl.exe --exec git` per git call | N spawns × ~100–300 ms wsl.exe startup | Lowest | Fallback only (zk-host down) |
| One `wsl.exe --exec sh -c '<loop>'` per project refresh (batch) | 1 wsl.exe spawn per project | Low | Superseded |
| **Terminal core's per-distro `zk-host` (`Env::exec` over its open stdio)** | ~0 wsl.exe cost; a guest fork+exec of git only | None for us: terminal core already ships it for PTYs | **Choose this.** We still batch (one `exec` of `sh` per project refresh) to save round trips |

### Worktree location

| Option | Pros | Cons |
|---|---|---|
| **Central per env: `~/zookeepr/worktrees/<repo>/<slug>`** | Never inside the repo (indexers, ripgrep and agents won't recurse into sibling checkouts). One place to clean. Always on the fast filesystem in WSL. Matches Herdr and Orca. | Repo-name collisions (solved with a `-2` suffix stored per project). On Windows it is on the profile drive, not necessarily the repo's drive. |
| Sibling `<repo>.worktrees/<slug>` | Same drive and filesystem as the repo; easy to find | Clutters the parent dir. Needs write access to the parent. A WSL repo under `/mnt/c` keeps everything on 9P. |
| In-repo `.worktrees/<slug>` (gitignored) | Discoverable | Nested checkouts confuse tools (rg, tsc, IDE file watchers, agents' globbing). Needs a `.gitignore` edit. |

### Status freshness

| Option | Pros | Cons |
|---|---|---|
| fs watching (`notify` on `.git/HEAD`, `index`, `refs`) | Instant | Unreliable across `\\wsl$` (ReadDirectoryChangesW over 9P) and inotify watch limits. Orca needed child-process watchers to stay stable. More RAM and handles. |
| Fixed polling of everything | Simple | Wastes CPU and battery. Keeps WSL distros awake. |
| **Event-driven + slow fallback for the active project** | Nearly free; catches the cases that matter (a command finished, an agent finished, focus returned) | External changes to background projects show up only when they become active or a trigger fires. That is acceptable. |

### Persistence format

| Option | Verdict |
|---|---|
| **`workspace.json` (serde_json) for app state + `config.toml` for user settings** | Choose this. serde_json is already needed for the socket protocol; TOML is pleasant to hand-edit. |
| SQLite | Overkill: fewer than 1 k records. Binary size and migrations. |
| All TOML | TOML is awkward for nested arrays of tables (terminals inside worktrees inside projects). |

### Per-repo config

| Option | Verdict |
|---|---|
| None (app settings only) | Too weak: users want `.env` copy and `pnpm install`. |
| **`.zookeepr.toml` with 4 keys** | Choose this. Tiny, committed with the repo, parsed with the `toml` crate we already depend on. |
| Read `orca.yaml` (`scripts.setup`, `worktree.include`) | Needs a YAML dependency and has different semantics (`sharedDirectories`). Open question; default no. |

---

## Recommended design for zookeepr

### 1. Data model (Rust)

```rust
// crate zk-model (pure data, serde). Runtime-only fields are marked #[serde(skip)].

/// "native" | "wsl:<distro>". Serialized as a string (stable CLI/JSON id).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum EnvId { Native, Wsl(String) }

/// Absolute path in the environment's own syntax: `C:\src\app` (native Windows),
/// `/home/u/app` (Linux or WSL). Never a `\\wsl$` UNC path. Never converted except
/// at the UI boundary (file dialogs, "open in Explorer").
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EnvPath(pub String);

pub struct Environment {
    pub id: EnvId,
    pub label: String,                 // "Windows", "Linux", "WSL · Ubuntu-24.04"
    pub projects: Vec<Project>,        // tab order = vec order
    pub active_project: Option<ProjectId>,
    #[serde(skip)] pub rt: EnvRuntime,
}
pub struct EnvRuntime {
    pub state: EnvState,               // Unknown | Stopped | Starting | Running | Missing (distro uninstalled)
    pub home: Option<EnvPath>,         // probed once: `printf %s "$HOME"` / %USERPROFILE%
    pub git: GitProbe,                 // Unknown | Missing | Found { exe: String, version: (u16, u16, u16) }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ProjectId(u64);             // random, rendered "p_1a2b3c4d"

pub struct Project {
    pub id: ProjectId,
    pub name: String,                  // GLOBALLY unique (CLI selector); default = repo dir name, "-2" on clash
    pub root: EnvPath,                 // main checkout (or the folder; for bare layouts, the dir holding .bare)
    pub kind: ProjectKind,
    pub worktrees_dir: EnvPath,        // resolved once at add time, editable in settings
    pub base_override: Option<String>, // user's per-project default base (beats .zookeepr.toml)
    pub setup_approved: Option<String>,// "sha256:<hex>" of the approved setup+teardown text
    pub worktree_ui: Vec<WorktreeUi>,  // persisted per-worktree UI state, keyed by path
    pub active_worktree: Option<EnvPath>,
    #[serde(skip)] pub rt: ProjectRuntime,
}
pub enum ProjectKind { Git, BareGit { common_dir: EnvPath }, Folder }

pub struct ProjectRuntime {
    pub worktrees: Vec<Worktree>,      // from `git worktree list`, main first, then by last commit
    pub repo_cfg: Option<RepoConfig>,  // parsed .zookeepr.toml of the MAIN checkout
    pub state: LoadState,              // Unloaded | Loading | Ready { at: Instant } | Error(String)
    pub refresh_pending: bool,         // single-flight coalescing
}

pub struct Worktree {                  // runtime only; rebuilt from git
    pub id: WorktreeId,                // fnv1a64(env_id + '\0' + path), rendered "w_xxxxxxxx"
    pub path: EnvPath,
    pub name: String,                  // basename(path); main checkout's name = project name
    pub is_main: bool,
    pub head: Head,
    pub locked: Option<String>,        // reason ("" if none given)
    pub prunable: Option<String>,
    pub managed: bool,                 // path is under project.worktrees_dir
    pub status: Option<GitStatus>,
}
pub enum Head { Branch(String), Detached(String /* short oid */), Unborn(String) }

pub struct GitStatus {
    pub upstream: Option<String>,
    pub ahead: u32, pub behind: u32,   // vs upstream (porcelain v2 `# branch.ab`)
    pub base: Option<String>,          // `branch.<b>.base` or the project default
    pub base_ahead: Option<u32>, pub base_behind: Option<u32>,
    pub staged: u32, pub unstaged: u32, pub conflicted: u32,
    pub untracked: Option<u32>,        // None when -uno is in effect (huge repo)
    pub checked_at: Instant,
}

/// Persisted UI state for one worktree (the only per-worktree data we store).
pub struct WorktreeUi {
    pub path: EnvPath,
    pub terminals: Vec<TerminalTab>,   // tab order
    pub active_terminal: Option<TermId>,
    pub collapsed: bool,               // sidebar fold
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TermId(u64);                // "t_…"; also exported as ZK_TERMINAL_ID

pub struct TerminalTab {
    pub id: TermId,
    pub title: Option<String>,         // user/agent-given; else derived (cwd basename / harness name)
    pub launch: Launch,
    pub cwd: EnvPath,                  // last known (OSC 7), restart dir on restore
    // Split layout: intentionally absent in v1 (one terminal per tab). A future
    // `layout: Option<SplitNode>` field can be added without migration (serde default).
}
pub enum Launch {
    Shell,                                              // env default shell
    Command { argv: Vec<String> },                      // e.g. setup, dev server
    Agent { harness: Harness, argv: Vec<String>,        // as launched
            session: Option<String> },                  // from hooks/AgentsControl, used for resume
}
pub enum Harness { Claude, Codex, Pi, Omp }

/// Parsed `.zookeepr.toml` (see §5).
pub struct RepoConfig { pub base: Option<String>, pub copy: Vec<String>, pub setup: Option<String>, pub teardown: Option<String> }
```

Rules:
- **Git is the source of truth for worktrees.** `WorktreeUi` entries whose path git no longer lists are dropped on the next successful listing; their terminals are closed. Worktrees git lists that have no `WorktreeUi` simply have no terminals yet. That includes worktrees created by agents with plain `git worktree add`, or by Orca or Herdr; they are shown with `managed: false`.
- A project is identified by `(EnvId, root)`. Adding the same root twice is idempotent. Adding a path *inside* a linked worktree resolves to the main checkout.
- `Folder` projects have exactly one pseudo-worktree (`is_main`, `head = Unborn("")`, no git calls), so terminals still work for non-repo folders.
- Live runtime objects (PTY, ghostty terminal, agent status) live in the terminal and agents subsystems, keyed by `TermId`. The model never holds them.

### 2. Environments

- **Linux / macOS host:** exactly one environment, `native` (label "Linux" / "macOS"). The environment switcher is hidden.
- **Windows host:** `native` ("Windows") plus `wsl:<distro>` entries.
  - Discovery: terminal core's `wsl::distros()`. It reads the registry (`HKCU\Software\Microsoft\Windows\CurrentVersion\Lxss`) and falls back to `wsl.exe -l -q` (UTF-16LE / `WSL_UTF8=1`). Running/Stopped state comes from `wsl.exe --list --verbose`, only when the switcher needs it.
  - Filter out `docker-desktop*`.
  - Shown by default: `native` + the default distro (first in `--list`, marked `*` in `--verbose`). Further distros are added by the user ("+" menu lists discovered distros) or implicitly when a project is added from a `\\wsl.localhost\<d>\…` path.
- **Don't wake sleeping distros.** At startup we only read saved state. A WSL environment is probed (home, git version) the first time its tab is activated or a CLI call targets it. Starting a distro costs seconds and hundreds of MB, which matters on a potato.
- Environment state shown in the UI: `Stopped` (grey; clicking starts it), `Missing` (distro uninstalled; projects kept but read-only), `git Missing` (banner: "install git in <distro>").

### 3. Git execution layer

A single function is the only place that spawns git:

```rust
pub struct GitOpts { pub timeout: Duration, pub stdin: Option<Vec<u8>> }
pub struct GitOut { pub code: i32, pub stdout: Vec<u8>, pub stderr: String }

pub trait EnvExec: Send + Sync {
    /// Run argv[0] with args inside `env`. `argv[0]` is "git" or "sh" (sh: Linux/WSL only).
    fn run(&self, env: &EnvId, argv: &[&str], opts: &GitOpts) -> io::Result<GitOut>;
}
pub fn git(exec: &dyn EnvExec, env: &EnvId, cwd: &EnvPath, args: &[&str], opts: &GitOpts) -> Result<GitOut, GitError>;
```

How each environment spawns:
- **Native Windows:** `Command::new(<git.exe resolved from PATH once>)`
  - `.creation_flags(CREATE_NO_WINDOW)` (0x08000000) so no console window flashes;
  - args `-c core.longpaths=true -C <cwd> <args>`.
- **Native Linux/macOS:** `git -C <cwd> <args>`.
- **WSL:** `Env::exec(env, ["<git>", "-C", <linuxpath>, …], cwd=None, env={LC_ALL=C, GIT_TERMINAL_PROMPT=0, GIT_OPTIONAL_LOCKS=0}) -> {status, stdout, stderr}` through terminal core's per-distro **`zk-host`**.
  - This avoids paying `wsl.exe` startup per call, and the guest process inherits the Linux environment, not the Windows one.
  - `<git>` is the absolute path probed once (`sh -lc 'command -v git'`), so a git installed by linuxbrew or nix is found without a login shell on every call. This is Orca's "direct-git" idea.
  - Always use `git -C` rather than relying on cwd.
  - **Fallback** if `zk-host` is not running or failed to deploy: `wsl.exe -d <distro> --exec env <vars> <git> -C <path> …` with `CREATE_NO_WINDOW`.
    - Never use `--cd` (Herdr: it can silently run in `/`).
    - Avoid empty argv elements: WSL before 2.5.4 rejects them (Orca note in `wsl-command-resolution.ts`).
    - Send scripts on stdin.
- **All environments:**
  - env `LC_ALL=C` (stable messages we can match), `GIT_TERMINAL_PROMPT=0` (never hang on credentials), `GIT_OPTIONAL_LOCKS=0`;
  - stdin null unless given;
  - hard timeout, after which the process (tree) is killed;
  - runs on a background worker. At most **2 concurrent** git processes globally, and **1 mutation at a time per project** (a per-project mutex queue).
- **Minimum git version: 2.31** (needed for `rev-parse --path-format=absolute`; porcelain v2 and `--no-optional-locks` are older). Use `worktree list -z` when git ≥ 2.36 ([2.36 release notes](https://github.com/git/git/blob/master/Documentation/RelNotes/2.36.0.adoc)), otherwise newline porcelain. Ubuntu 22.04 ships 2.34, so `-z` cannot be mandatory.
- **Never mix git binaries on one repo:**
  - A project added from a `\\wsl.localhost\<d>\…` or `\\wsl$\<d>\…` path goes to `wsl:<d>` with a Linux path (use Herdr's `guest_path` logic, `wsl.rs:569-602`, attributed).
  - A `/mnt/<drive>/…` path added to a WSL environment is allowed with a warning: "repo on a Windows drive: slow in WSL; line endings and filemode may differ from Windows git. Prefer the Windows environment."
  - The same repo must not be registered in both environments. Refuse if the root maps to the same physical path (compare via `wslpath -w`).

#### Git command table

| # | Operation | Command (args after `git`) | When | Timeout |
|---|---|---|---|---|
| G1 | Version | `--version` | Env probe (once) | 10 s |
| G2 | Resolve repo | `-C <p> rev-parse --path-format=absolute --show-toplevel --git-common-dir --is-bare-repository` (3 lines). Main = common dir minus `/.git`; for `.bare`, the parent. "not a git repository" ⇒ offer Folder project. | `project add`, `worktree current` | 10 s |
| G3 | List worktrees | `-C <root> worktree list --porcelain [-z]`. Parse records: `worktree`, `HEAD`, `branch refs/heads/…`, `detached`, `bare`, `locked [reason]`, `prunable [reason]` | Project load/refresh, after every mutation | 10 s |
| G4 | Branch catalogue | `-C <root> for-each-ref --format=%(refname)%00%(upstream:short)%00%(upstream:track,nobracket)%00%(committerdate:unix) refs/heads refs/remotes/origin` | Same batch as G3 (sorting, existence checks, create dialog completion) | 10 s |
| G5 | Worktree status | `-C <wt> --no-optional-locks status --porcelain=v2 --branch -z [--untracked-files=no]`. Parse `# branch.head/upstream/ab +A -B`; entries `1`/`2` count X≠`.` as staged and Y≠`.` as unstaged; `u` = conflicted; `?` = untracked | Refresh triggers (§6) | 10 s; if it takes >1.5 s, switch the project to `-uno` |
| G6 | Base lineage | `-C <wt> config --get branch.<b>.base` (exit 1 = unset) | With G5 | 5 s |
| G7 | Ahead/behind base | `-C <wt> rev-list --left-right --count <base>...HEAD` | With G5 when base is known | 5 s |
| G8 | Default base | `-C <root> for-each-ref --format=%(refname)%00%(symref) refs/remotes/origin/HEAD refs/remotes/origin/main refs/remotes/origin/master refs/heads/main refs/heads/master`. Take the first present, in that order (Orca's order); fall back to `HEAD` | `worktree create` without `--base` | 5 s |
| G9 | Validate branch | `check-ref-format --branch <b>` (prints the normalized name) | `worktree create` | 5 s |
| G10 | Fetch base (opt-in) | `-C <root> fetch --quiet --no-tags origin <branch-part-of-base>` | `create --fetch` | 120 s |
| G11a | Add, new branch | `-C <root> worktree add --no-track -b <b> <path> <base>`, then `-C <path> config branch.<b>.base <base>` | create | 600 s |
| G11b | Add, existing local branch | `-C <root> worktree add <path> <b>` (git refuses if it is checked out elsewhere ⇒ `branch_checked_out`) | create | 600 s |
| G11c | Add, remote-only branch | `-C <root> worktree add --track -b <b> <path> origin/<b>` | create | 600 s |
| G12 | Dirty check | `-C <wt> --no-optional-locks status --porcelain -z` (non-empty = dirty; count entries) | remove | 30 s |
| G13 | Unpushed info | `-C <wt> rev-list --count HEAD --not --remotes` (count only; shown as a warning, never blocks because the branch is kept) | remove | 10 s |
| G14 | Remove | `-C <root> worktree remove [--force] <path>` | remove | 600 s |
| G15 | Delete branch | `-C <root> branch -d <b>` (`-D` only with `--force-branch`). Refuse if `<b>` equals the resolved default-base branch name | `remove --delete-branch` | 10 s |
| G16 | Prune | `-C <root> worktree prune [--dry-run] -v` | Explicit `zk worktree prune` / UI action only (never automatic; an unmounted drive would look "gone") | 30 s |

Batch read: G3 + G4 + G5–G7 for all worktrees in **one** `exec` of `sh -s` (via `zk-host` on WSL, or directly on a native Linux host). The script goes on stdin, so there is no quoting trouble and no empty-arg issue:

```sh
# argv: $1=root, $2=untracked flag (normal|no), $3..=worktree paths (from the previous listing; first refresh lists only)
root=$1; u=$2; shift 2
printf '\036L\0'; git -C "$root" worktree list --porcelain; printf '\036R\0'
git -C "$root" for-each-ref --format='%(refname)%00%(upstream:short)%00%(upstream:track,nobracket)%00%(committerdate:unix)' refs/heads refs/remotes/origin
for d; do
  printf '\036S%s\0' "$d"; git -C "$d" --no-optional-locks status --porcelain=v2 --branch -z --untracked-files="$u"
  b=$(git -C "$d" symbolic-ref --quiet --short HEAD) && base=$(git -C "$d" config --get "branch.$b.base") \
    && { printf '\036B%s\0' "$base"; git -C "$d" rev-list --left-right --count "$base...HEAD"; }
done
```

`\036` (RS) separates sections. A missing section means that command failed, and we keep the previous value. Native Windows runs the same steps as separate `git.exe` calls (Git for Windows' `sh` is not guaranteed to be on PATH), and only for the worktrees whose trigger fired.

### 4. Worktree placement & naming

- **Root:** `project.worktrees_dir`, resolved at project add as `<worktrees.dir from config.toml, default "~/zookeepr/worktrees">/<repo-name>`.
  - `~` is the environment's home: WSL `$HOME` (ext4, fast); Windows `%USERPROFILE%`; Linux `$HOME`.
  - If `<repo-name>` is already used by another project in the same environment, append `-2`, `-3`, …. The result is stored, so it never changes later.
- **Inputs:** `name` (required) and optional `branch`.
  - `branch = branch.unwrap_or(config.branch_prefix + name)`; prefix default is empty. Validate with G9 and use git's normalized output.
  - `slug = sanitize(name)`: Herdr's slug rule (`main.js:30-37`): NFC; runs of chars outside `[\p{L}\p{M}\p{N}._-]` → `-`; trim `-` and `.`; collapse `..`.
  - For the **native Windows** environment only: suffix `_` on device names (`CON PRN AUX NUL COM1-9 LPT1-9`, case-insensitive, also with an extension) and strip trailing dots and spaces.
  - Empty result → `wt-<fnv32 hex>`.
  - Path = `worktrees_dir/<slug>`. If the path exists, fail with `path_exists`, unless it is already a registered worktree of this repo on the same branch: then it is the **idempotent success** case (`created: false`).
- **Base resolution order:** `--base` → `project.base_override` → `.zookeepr.toml [worktree].base` → G8 → `HEAD`.
- Lineage is stored in git (`branch.<b>.base`, G11a), not in our state, so it survives zookeepr reinstalls and is shared with Orca.
- No automatic fetch (offline-safe, no credential prompts). `--fetch` / a UI checkbox runs G10 first.

### 5. `.zookeepr.toml` (optional, committed at the repo root)

```toml
# All keys optional. Read from the MAIN checkout when a worktree is created / removed.
[worktree]
base     = "origin/main"                        # default base for new worktrees
copy     = [".env", ".env.local", "apps/web/.env.local"]  # literal relative paths (files or dirs), copied from the main checkout if present
setup    = "pnpm install"                       # runs in a visible "setup" terminal of each new worktree
teardown = "docker compose down"                # runs (headless, cwd = worktree) before removal
```

- **No globs and no YAML in v1.** `copy` entries are literal paths. Reject absolute paths and `..` components. Copy runs inside the environment:
  - WSL: one batched `sh` with `cp -R -- "$main/$p" "$wt/$p"` after `mkdir -p "$(dirname …)"`;
  - native: `std::fs`.
  - Missing sources go into the result's `copy_missing` and are not treated as errors.
- **Trust:** `setup`/`teardown` come from the repo, i.e. code we execute.
  - On the first create for a project whose `sha256(setup + "\0" + teardown)` ≠ `project.setup_approved`, the UI asks once ("Run `pnpm install` in new worktrees of *app*?") and stores the hash.
  - CLI callers get `setup: "needs_approval"` and the worktree is still created; `--setup run` does *not* bypass approval. An agent asking the user to click "Approve" is the intended flow.
  - Teardown with an unapproved hash is skipped and reported.
- **Setup execution:** spawn a `TerminalTab { title: "setup", launch: Command { argv: <env shell> -lc|-Command <setup> } }` in the new worktree. Exported env:
  - `ZK_ROOT_PATH` (main checkout)
  - `ZK_WORKTREE_PATH`
  - `ZK_WORKTREE_NAME`
  - `ZK_BRANCH`
  - `ZK_BASE`

  The tab stays open after exit and shows the exit code (the terminal core needs to keep dead terminals visible). Agents start immediately in their own tab, unless `--wait-setup`, in which case the agent tab starts when the setup terminal exits with 0. On non-zero exit it is not started, and the result or event says why.
- **Teardown:** runs headless via `EnvExec` (`sh -c` / `pwsh -Command`) with a 60 s timeout before G14. A failure blocks removal unless `--force`.

### 6. Refresh policy (status freshness at ~zero cost)

| Trigger | Scope | Debounce |
|---|---|---|
| Terminal OSC 133;D (command finished) or busy→idle | That terminal's worktree (G5–G7) | 300 ms |
| Terminal OSC 7 cwd change into another worktree, or `git checkout` detected via `# branch.head` change | That worktree, plus a listing if the cwd left all known worktrees | 300 ms |
| Agent state change (working → idle/done/blocked) | The agent's worktree | 300 ms |
| Any zk/UI mutation (create/remove/prune) | Whole project (G3+G4+statuses) | none |
| Project tab activated / environment activated | Whole project if older than 10 s | none |
| Window regains focus | Active project | ≥5 s apart |
| Fallback while window focused | Active project only | every 60 s (Herdr `FOLDER_FALLBACK`) |
| Window unfocused or minimized | **nothing** | — |

Refreshes are single-flight per project: a trigger during an in-flight refresh sets `refresh_pending`, and one more refresh runs afterwards. No fs watchers in v1.

### 7. Flows

**Add project** (`zk project add` / UI "+" tab / drag a folder in):
1. Pick the environment (explicit; or from a UNC path; or the caller's `ZK_ENV`; or the active environment).
2. Probe the environment if needed.
3. Run G2. If it is not a repo, offer a Folder project (CLI: `--folder`, otherwise error `not_a_repo`).
4. Dedupe on `(env, root)`.
5. Assign a unique name.
6. Compute `worktrees_dir`.
7. Push the tab, load the worktrees, save state.

**Create worktree:**
1. Resolve the project.
2. Take the project mutex.
3. Read `.zookeepr.toml`.
4. Resolve `branch` (G9) and `slug`/`path`.
5. Run the idempotency check (G3).
6. Resolve base (G8) and optionally fetch (G10).
7. Decide on the existing branch via G4: G11b if there is a local branch, G11c if only remote, otherwise G11a.
8. Copy files.
9. Release the mutex.
10. Refresh the project.
11. Create a shell terminal tab (and the setup tab and/or agent tab).
12. Focus it only if `--focus`. The UI path always focuses.
13. Emit the `worktree.created` event.

**Remove worktree:**
1. Resolve. Refuse if `is_main`, `locked`, or the caller's `ZK_TERMINAL_ID` is inside it (`caller_inside`).
2. Run G12. If dirty and not `--force`, return `dirty_worktree` with counts.
3. Run G13 (warning only).
4. Run teardown (if approved).
5. Close the worktree's terminals and **wait for the processes to exit (≤10 s)**. On Windows, a shell whose cwd is inside the directory makes deletion fail.
6. Run G14 (`--force` if dirty and forced, or if git asks because of submodules and the user forced).
7. If `--delete-branch`, run G15. A failure leaves `branch_deleted: false`, `branch_kept_reason: "not_merged"`.
8. Refresh and save.
9. If git reports success but the directory remains (Windows file locks: AV, editor, `node_modules` long paths), report `leftover_path` and do not loop.

**Restore on start:**
1. Load `config.toml` and `workspace.json`.
2. Build the environment and project tabs from state without spawning anything.
3. Select `active_env`/`active_project`.
4. For the **active project only**: probe its environment, load its worktrees, and spawn its terminals.
5. Every other project spawns on first activation (`restore.lazy = true`). Its agent rows show in the status sidebar as `suspended` (restorable), not `idle`.

Spawning a terminal on restore:
- `Shell` and `Command`: the env shell in `cwd`, falling back to the worktree root, then the project root. **Commands are not re-run** (a dev server is not restarted); they become a `Shell` in the same cwd, with the title kept.
- `Agent` with a session and `restore.agents = "resume"`: the harness resume argv from AgentsControl. Indicative: `claude --resume <id>`, `codex resume <id>`; pi/omp flags to be confirmed by AgentsControl.
- `Agent` with no session: a shell, with the title kept.

### 8. Persistence layout

| File | Windows | Linux | macOS (not targeted) | Owner |
|---|---|---|---|---|
| User config | `%APPDATA%\zookeepr\config.toml` | `$XDG_CONFIG_HOME/zookeepr/config.toml` (`~/.config/…`) | `~/Library/Application Support/zookeepr/config.toml` | User edits; app reads (hot-reload owned by UI/arch) |
| App state | `%LOCALAPPDATA%\zookeepr\workspace.json` | `$XDG_STATE_HOME/zookeepr/workspace.json` (`~/.local/state/…`) | same dir as config | App only |
| Override | `ZOOKEEPR_HOME=<dir>` puts both files in `<dir>` (dev, tests, portable) | | | |

- State is in `LOCALAPPDATA`, not `APPDATA`, because it holds machine-specific absolute paths that must not roam.
- Writes use temp + rename (port `herdr-app/src/persist.rs:16-40`, Apache-2.0 attribution) and are debounced 500 ms after a change.
- On clean exit, write synchronously. On a crash we lose at most the last 500 ms.
- On a parse failure, rename the file to `workspace.json.bad-<unix>` and start empty, with a toast. **Never overwrite a file we could not parse.**
- Concurrent writers are prevented by the single-instance lock (architecture chunk).

`config.toml` (sections owned by this chunk):

```toml
[environments]
wsl_distros = []                 # extra distros to show; [] = default distro only (Windows host)
show_native = true               # Windows host: show the "Windows" environment

[worktrees]
dir = "~/zookeepr/worktrees"     # per-env "~"; absolute paths allowed (env syntax)
branch_prefix = ""               # e.g. "zk/" or "jan/"
fetch_base = false               # default for --fetch

[restore]
lazy = true                      # spawn a project's terminals when first shown
agents = "resume"                # resume | shell | none
```

`workspace.json` (version 1):

```json
{
  "version": 1,
  "active_env": "wsl:Ubuntu-24.04",
  "environments": [
    { "id": "native", "active_project": "p_9f0c11aa", "projects": [
      { "id": "p_9f0c11aa", "name": "dotfiles-win", "root": "C:\\Users\\jan\\dotfiles", "kind": "git",
        "worktrees_dir": "C:\\Users\\jan\\zookeepr\\worktrees\\dotfiles",
        "base_override": null, "setup_approved": null, "active_worktree": "C:\\Users\\jan\\dotfiles",
        "worktree_ui": [ { "path": "C:\\Users\\jan\\dotfiles", "collapsed": false, "active_terminal": "t_0001",
          "terminals": [ { "id": "t_0001", "title": null, "launch": { "type": "shell" }, "cwd": "C:\\Users\\jan\\dotfiles" } ] } ] }
    ]},
    { "id": "wsl:Ubuntu-24.04", "active_project": "p_7c1e0b42", "projects": [
      { "id": "p_7c1e0b42", "name": "zookeepr", "root": "/home/jan/projects/zookeepr", "kind": "git",
        "worktrees_dir": "/home/jan/zookeepr/worktrees/zookeepr",
        "base_override": null, "setup_approved": "sha256:3b1f…",
        "active_worktree": "/home/jan/zookeepr/worktrees/zookeepr/fix-login",
        "worktree_ui": [
          { "path": "/home/jan/zookeepr/worktrees/zookeepr/fix-login", "collapsed": false, "active_terminal": "t_0003",
            "terminals": [
              { "id": "t_0002", "title": "setup", "launch": { "type": "command", "argv": ["bash", "-lc", "pnpm install"] }, "cwd": "/home/jan/zookeepr/worktrees/zookeepr/fix-login" },
              { "id": "t_0003", "title": null, "launch": { "type": "agent", "harness": "claude", "argv": ["claude"], "session": "0b2f6c1e-…" }, "cwd": "/home/jan/zookeepr/worktrees/zookeepr/fix-login" }
            ] } ] }
    ]}
  ],
  "recent": [ { "env": "native", "root": "C:\\src\\old-thing", "name": "old-thing" } ],
  "next_terminal": 4
}
```

- Enums use `#[serde(tag = "type", rename_all = "snake_case")]`.
- Unknown fields are ignored. On a `version` bump, run a one-shot migration function. No Herdr-style `rest` round-tripping: we have one writer and one version.
- `recent` is capped at 20 and used by the add-project dialog.

### 9. UI semantics (visuals belong to the UI chunk)

```
┌[ WIN][ WSL·Ubuntu ●]│ zookeepr ● │ dotfiles │ + ─────────────────────── usage ┐
│ worktrees            │ terminal tabs of active worktree:  shell │ claude ● │ + │
│ ▾ zookeepr  main ↑2  │                                                         │
│     shell            │                 (active terminal)                       │
│ ▾ fix-login  +3 ~1 ● │                                                         │
│     setup ✓          │                                                         │
│     claude  blocked  │                                                         │
│ + new worktree       │                                                         │
│──────────────────────│                                                         │
│ agents (all envs)    │                                                         │
└──────────────────────┴─────────────────────────────────────────────────────────┘
```

- Environment tabs: Nerd Font glyphs ( Windows,  Linux) + label. Hidden when there is exactly one environment. They carry a badge with the highest-priority attention among their projects.
- Project tabs: name only (no branch; branches are per worktree in the sidebar).
- Sidebar worktree row: name, branch if it differs from the name, `↑a ↓b` vs upstream (or vs base when there is no upstream), `+staged ~unstaged ?untracked`, `!conflicts`, agent dot.
- Worktree context menu: new terminal, new agent ▸, open folder (native: Explorer; WSL: `explorer.exe \\wsl.localhost\<d>\…` via `wslpath -w`), remove…, copy path.
- New-worktree dialog: name field (live-validated slug/branch preview), base (default prefilled), "fetch first", agent picker (none/claude/codex/pi/omp), optional prompt.

### 10. CLI commands (this subsystem)

AgentsControl owns transport, envelope, `--json`/human output and caller identity. This section defines the commands, arguments, semantics and result shapes. Every result is `{"ok":true,"result":…}` or `{"ok":false,"error":{"code","message","details"}}`.

**Selectors**
- `<project>` := project name | `p_…` id.
- `<worktree>` := `<project>` (main checkout) | `<project>/<name-or-branch>` | `w_…` | absolute path (env syntax) | `current` (the caller terminal's worktree, else the caller's cwd).
- The environment is implied by the project (names are globally unique). `--env` is only needed for `project add`.
- Defaults: when run inside a zookeepr terminal, `--project` defaults to the caller's project (from `ZK_TERMINAL_ID`).

| Command | Args | Semantics |
|---|---|---|
| `zk env list` | — | Environments with state; does **not** start stopped distros |
| `zk project list` | `[--env <id>]` | Projects in tab order |
| `zk project add <path>` | `[--env native\|wsl:<d>] [--name <n>] [--folder] [--focus]` | Idempotent on `(env, root)`. `<path>` in env syntax, or a `\\wsl.localhost\…` UNC (env inferred) |
| `zk project remove <project>` | `[--force]` | Forget only; files untouched. Refuses while agents are working unless `--force`; closes its terminals |
| `zk worktree list` | `[--project <p>] [--refresh]` | Worktrees with last-known status; `--refresh` waits for a fresh G3–G7 |
| `zk worktree current` | — | Resolves the caller's worktree |
| `zk worktree create` | `--name <n> [--project <p>] [--branch <b>] [--base <ref>] [--fetch] [--setup auto\|skip] [--wait-setup] [--agent claude\|codex\|pi\|omp] [--prompt <text>] [--focus]` | See flow §7. `auto` = run if approved. Never steals focus without `--focus` |
| `zk worktree remove <worktree>` | `[--force] [--delete-branch] [--force-branch] [--no-teardown]` | See flow §7. Refuses `current` resolving to the caller (`caller_inside`) |
| `zk worktree prune` | `[--project <p>] [--dry-run]` | G16 |

Worktree object (used by list/current/create):

```json
{ "id": "w_5d1c9a07", "project": "zookeepr", "env": "wsl:Ubuntu-24.04",
  "name": "fix-login", "path": "/home/jan/zookeepr/worktrees/zookeepr/fix-login",
  "main": false, "managed": true, "branch": "fix-login", "detached": null,
  "locked": null, "prunable": null,
  "status": { "upstream": null, "ahead": 0, "behind": 0, "base": "origin/main", "base_ahead": 3, "base_behind": 0,
              "staged": 0, "unstaged": 1, "untracked": 2, "conflicted": 0, "age_ms": 4200 },
  "terminals": [ { "id": "t_0003", "title": "claude", "kind": "agent", "harness": "claude", "agent_status": "blocked" } ] }
```

`worktree create` result:

```json
{ "created": true, "branch_created": true, "base": "origin/main",
  "worktree": { "…": "worktree object" },
  "copied": [".env"], "copy_missing": [".env.local"],
  "setup": "started",               // none | started | skipped | needs_approval
  "terminals": ["t_0004"], "agent_terminal": "t_0005" }
```

`worktree remove` result:

```json
{ "removed": "/home/jan/zookeepr/worktrees/zookeepr/fix-login", "terminals_closed": ["t_0003"],
  "teardown": "ok", "branch": "fix-login", "branch_deleted": false, "branch_kept_reason": "not_requested",
  "warnings": ["2 commits on fix-login are not on any remote"], "leftover_path": null }
```

Error codes:

| Code | Meaning |
|---|---|
| `env_unavailable` | Distro missing or failed to start |
| `git_missing` | — |
| `git_too_old` | — |
| `not_a_repo` | — |
| `project_not_found` | — |
| `worktree_not_found` | — |
| `ambiguous` | `details.candidates` lists the matches |
| `invalid_name` | — |
| `invalid_branch` | — |
| `path_exists` | — |
| `branch_checked_out` | `details.path` |
| `dirty_worktree` | `details.{staged,unstaged,untracked}` |
| `locked_worktree` | — |
| `is_main_worktree` | — |
| `caller_inside` | — |
| `teardown_failed` | — |
| `timeout` | — |
| `git_failed` | `details.stderr`, trimmed to 4 KiB |

Exit codes: 0 ok, 1 error, 2 usage.

The SKILL/AGENTS snippet (AgentsControl ships it) should say:
- prefer `zk worktree create --name … --agent …` over a raw `git worktree add`, so the app tracks it;
- never remove the worktree you are running in;
- `--delete-branch` is safe (refuses unmerged branches).

---

## Interfaces to other chunks

| Chunk | We need | We provide |
|---|---|---|
| **Architecture** | Process model decision. Placement of `EnvExec`: a GUI-process worker pool, or behind a core if split. Single-instance lock. Background worker/thread primitive and UI notification channel. `config.toml` ownership for shared sections. `ZOOKEEPR_HOME`. | The `zk-model` crate (pure data plus serde), a `zk-git` module (EnvExec + parsers, no UI deps), and the persistence file layout. |
| **Terminal core** | `Env::exec(argv, cwd, vars, stdin: &[u8], timeout) -> {status, timed_out, truncated, stdout, stderr}` on the per-distro `zk-host` and on LocalHost. On timeout the whole tree is killed (setsid + killpg TERM→KILL after 2 s; Windows job object). Output cap 1 MiB per stream with a `truncated` flag: a truncated batch is re-run one worktree per call, and a truncated single status falls back to `-uno`. `wsl::distros()`. `spawn(env, cwd: EnvPath, launch, extra_env) -> TermId`. Events: `CwdChanged(TermId, EnvPath)` (OSC 7), `CommandFinished(TermId, exit)` (OSC 133;D), `Exited(TermId, code)`. `close(TermId)` + `wait_exit(TermId, timeout)`. Dead terminals stay visible with the exit code. Per-env default shell and its "run command" form (`bash -lc`, `pwsh -Command`). | `TermId` allocation and persisted `TerminalTab`. Env vars to inject into every terminal: `ZK_TERMINAL_ID`, `ZK_ENV`, `ZK_PROJECT`, `ZK_WORKTREE_PATH` (and for setup: `ZK_ROOT_PATH`, `ZK_WORKTREE_NAME`, `ZK_BRANCH`, `ZK_BASE`). |
| **UI** | Environment switcher, project tabs, worktree sidebar rows, new-worktree / add-project / remove-confirm / setup-approval dialogs, toast for errors. | View model (`Environment`/`Project`/`Worktree`/`GitStatus`), attention rollup inputs, actions API (`add_project`, `create_worktree`, `remove_worktree`, `select_*`). |
| **Agents (AgentsControl)** | Socket/CLI transport and JSON envelope. Caller identity (`ZK_TERMINAL_ID` → worktree). Harness launch argv and **resume argv given a session id**. Session-id capture from hooks. Agent state change events (refresh trigger). Skill/AGENTS doc. | The `zk env/project/worktree` command handlers and result shapes above. A `worktree.created/removed` event. Lifecycle point at which an agent terminal is created in a new worktree (`--agent`, `--prompt`, `--wait-setup`). |
| **Usage** | — | — (no dependency) |

---

## Risks & unknowns

1. **WSL latency and distro start.**
   - Per-call `wsl.exe` costs ~100–300 ms; this is avoided by terminal core's `zk-host`, which makes us depend on it being deployed and alive (fallback: direct `wsl.exe`).
   - A stopped distro still takes seconds to boot.
   - Mitigations: batched reads (one `exec` per project refresh), no probing at startup, no background polling, lazy restore.
2. **Cross-OS repos.**
   - A repo under `/mnt/c` used from WSL has slow 9P and CRLF/filemode noise.
   - A repo in WSL opened by Windows tools via UNC is slow, and permissions break.
   - Worktree `.git` files contain absolute paths of one OS, so a worktree made by Linux git is invalid for Windows git (git ≥2.48 `worktree.useRelativePaths` only partly helps, [RelNotes 2.48](https://github.com/git/git/blob/master/Documentation/RelNotes/2.48.0.adoc)).
   - Mitigations: one environment per repo, UNC → WSL redirection, a warning for `/mnt/*`.
3. **Windows deletion failures.** Open handles (antivirus scanners, editors, a lingering dev server, `node_modules` long paths) can make `git worktree remove` fail or leave a partial directory. Mitigations: close terminals and wait, `core.longpaths=true`, report `leftover_path`, offer prune. Never `rm -rf` on our own.
4. **Huge repos.** Untracked scanning in `status` can take seconds. Mitigations: auto-switch to `-uno` above 1.5 s (`untracked: null`); serialize git processes; never refresh when unfocused.
5. **Concurrency with agents.** Agents run git in the same repo at the same time. Reads use `--no-optional-locks`. Mutations may hit `index.lock`/`config.lock`: retry once after 500 ms, then `git_failed`.
6. **Repo-supplied commands** (`setup`/`teardown`) are code execution. A hash approval prompt is the mitigation. The CLI path cannot self-approve.
7. **Git version spread:**
   - Ubuntu 20.04 (2.25) lacks `--path-format`, so we refuse with `git_too_old`;
   - 22.04 (2.34) lacks `worktree list -z`, so we use newline porcelain (paths with newlines are not supported).
8. **Resume flags for pi/omp** and how session ids are obtained are not verified here (AgentsControl). If unknown, restore falls back to a shell.
9. **WSL argument passing.** `wsl.exe` re-parses the Windows command line. Paths with quotes or backslashes, and empty args, are risky. Mitigations: scripts on stdin, `--exec`, quoting tests in CI on Windows.

---

## Open questions for the user

1. **Worktree location.** Central `~/zookeepr/worktrees/<repo>/<name>` (per environment home) or sibling `<repo>.worktrees/<name>`? *Default: central.*
2. **Branch prefix** for new worktree branches: none, a fixed prefix like `zk/`, or your git username (Orca's default)? *Default: none.*
3. **Should zookeepr also read `orca.yaml`** (`scripts.setup`, `worktree.include`) if no `.zookeepr.toml` exists, since you use Orca today? Costs one YAML dependency. *Default: no; `.zookeepr.toml` only.*
4. **Restoring agents on start.** Relaunch them with their resume flag (no prompt is sent), or just reopen shells? *Default: resume.*
5. **Which WSL distros appear** on Windows: only the default distro, plus others you add, or every installed distro? *Default: the default distro + Windows; others via "+".*
6. **Plain (non-git) folders as projects?** *Default: yes. One pseudo-worktree, terminals only.*
7. **Deleting the branch when removing a worktree.** *Default: keep the branch; offer a "delete branch (only if merged)" checkbox / `--delete-branch`.*

---

## Work items

- [ ] `zk-model` crate: `EnvId` (string serde), `EnvPath`, `Project`, `Worktree`, `GitStatus`, `TerminalTab`, `Launch`, ids (`p_`/`w_` fnv/`t_`) (M0, S)
- [ ] Persistence: path resolution (`APPDATA`/`LOCALAPPDATA`/XDG/`ZOOKEEPR_HOME`), `write_atomic` port with attribution, 500 ms debounce, sync write on exit, `.bad-<ts>` quarantine, `version` + migration hook (M0, M)
- [ ] `config.toml` sections `[environments]`, `[worktrees]`, `[restore]` with defaults (M0, S)
- [ ] Environment layer on Windows: consume `wsl::distros()` (terminal core), docker-desktop filter, default distro, Running/Stopped state; lazy probe of home and git path/version (M1, S)
- [ ] `EnvExec` implementation: native Windows (`CREATE_NO_WINDOW`, `core.longpaths`), native Linux, WSL via terminal core's `zk-host` `Env::exec` (fallback `wsl.exe --exec env … <git> -C`), timeouts with process kill, 2-process global semaphore, stdin scripts (M1, M)
- [ ] UNC ↔ WSL path mapping (port Herdr `guest_path`, Apache-2.0 notice) + `wslpath -w` for "open in Explorer" (M1, S)
- [ ] Git parsers with fixtures: `worktree list --porcelain` (newline and `-z`), `status --porcelain=v2 --branch -z`, `for-each-ref` NUL format, `rev-list --left-right --count`, RS-sectioned batch output (M2, M)
- [ ] Project add/remove/list + G2 resolution (main checkout, bare `.bare` layout, Folder fallback), unique names, `worktrees_dir` assignment, `(env, root)` dedupe, same-physical-path guard (M2, M)
- [ ] Worktree listing + merge with persisted `WorktreeUi` (drop vanished, sort main-first then last commit) (M2, S)
- [ ] Batched WSL/Linux status refresh script + native-Windows per-worktree path; single-flight per project; `-uno` auto-downgrade (M2, M)
- [ ] Refresh triggers wired to terminal events (OSC 133;D, OSC 7), focus, activation, 60 s focused fallback; nothing when unfocused (M2, S)
- [ ] Worktree create: slug/branch rules incl. Windows device names, G9, base resolution (G8), optional fetch, G11a/b/c, `branch.<b>.base`, idempotency, per-project mutex (M2, M)
- [ ] `.zookeepr.toml` parse (4 keys) + `copy` (literal paths, env-side copy) (M2, S)
- [ ] Setup approval (sha256, stored per project) + setup terminal + `--wait-setup` gating + teardown runner (M2, M)
- [ ] Worktree remove: guards (main/locked/caller_inside/dirty), unpushed warning, close-and-wait terminals, G14, safe G15, `leftover_path`, prune action (G16) (M2, M)
- [ ] UI: environment switcher (hidden with one env), project tabs, worktree sidebar rows with status/attention, new-worktree/add-project/remove/approve dialogs (with UI chunk) (M2, M)
- [ ] CLI handlers: `zk env list`, `zk project add|list|remove`, `zk worktree list|current|create|remove|prune` with JSON shapes and error codes above (M2, M)
- [ ] Hand `--agent/--prompt` in `worktree create` to the agents subsystem; emit `worktree.created/removed` events (M3, S)
- [ ] Restore: lazy per-project spawning, cwd fallback chain, command→shell downgrade, agent resume via AgentsControl argv, `suspended` status for not-yet-restored agents (M3, M)
- [ ] Windows test matrix: repo on C:, repo in WSL ext4, repo in WSL `/mnt/c` (warning), paths with spaces/unicode, removal with a busy dev server (M5, M)
- [ ] Skill/AGENTS text for worktree commands (with AgentsControl) (M3, S)
