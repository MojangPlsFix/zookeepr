# Acceptance criteria — projects, git and worktrees

Status: planning, 2026-12-14. Scope: areas **PROJ** (projects, plain folders, aliases, icon and colour storage, manual groups, move/rename, stable order, environment scoping, the app's snapshot cache for stopped environments), **GIT** (the `git` CLI in each environment, status parsing, refresh policy) and **WTREE** (worktree create, reuse, remove, repository inertness). Decisions: D31, D32, D33, D33a, D34, D35, D36, D37 (plain-folder part), plus the D9 snapshot content.

Not here: the Edit modal, picker, tinting and tree rendering (UI, `docs/ui/`); the CLI envelope, exit-code mapping and op-id mechanics in general (`agents-cli.md`, area CLI); `envs/*.json` file naming, atomic writes and `.bak` recovery (`core.md`, area PERSIST); WSL distro discovery, `docker-desktop*` filtering and never-boot discovery (`terminal-wsl.md`, area WSL); the auto-resume interaction with removed worktrees (`agents-cli.md`, area RESUME). Deferred items (bare-repository layouts, `.worktreeinclude` copying, `ZOOKEEPR_PORT`) have no criteria.

## Conventions and shared fixtures

- **Test rule (ROADMAP).** Every automated test runs under a fresh temp `ZOOKEEPR_HOME` in isolated mode, never touches a real socket, harness home or credential, and never sleeps longer than 100 ms for test synchronization. Child workloads that must stay alive use the blocking helper `zk-test-block` (a testkit bin, `crates/zookeepr-testkit/src/bin/zk-test-block.rs`, released by a pipe or signal), never `sleep N`. Time-dependent logic (debounce, 60 s fallback, fetch timeout, index-lock retry, `-uno` threshold, terminal-exit wait) is tested with an injected clock. The daemon-level e2e tests use the same virtual clock (`ZOOKEEPR_TEST_CLOCK` + wire `test.clock`) that the M1.D8 idle-exit tests use. Helpers live in the test-only crate `zookeepr-testkit` (`crates/zookeepr-testkit/src/...`); the integration test files stay in each crate's `tests/`. Waiting for an event or a file, in a polling loop with ≤ 10 ms sleeps and a bounded deadline, is allowed.
- **`repo` fixture** (`crates/zookeepr-testkit/src/repo.rs`): a bare `origin.git` with `main` (2 commits) and `origin/HEAD → main`, cloned to `<tmp>/src/app`, with user config isolated by `GIT_CONFIG_GLOBAL=<tmp>/gitconfig` and `GIT_CONFIG_NOSYSTEM=1` in the test's environment. Helpers: `push_upstream_commit()` (adds a commit to `origin` that the clone has not fetched), `linked(path, branch)` (plain `git worktree add` run by the test, not by zookeepr).
- **`git_shim`** (the testkit bin `crates/zookeepr-testkit/src/bin/git-shim.rs`, built by `just e2e-build`): installed as `git` (`git.exe` on Windows) first on the daemon's `PATH`. For each invocation it appends one JSON line to `$ZOOKEEPR_HOME/git-shim.log` with `{argv, cwd, ppid, start_ns, end_ns, stdin_is_null, env:{LC_ALL, GIT_TERMINAL_PROMPT, GIT_OPTIONAL_LOCKS}, console_window_null?}` (the last field only on Windows, from `GetConsoleWindow() == NULL`), then runs the real git from `ZOOKEEPR_TEST_REAL_GIT` and returns its exit code and output. Optional modes, chosen by the test through shim-only variables that zookeepr never reads: `SHIM_VERSION=<text>` (answer `--version` with this text), `SHIM_GATE=<fifo>` (block until the test releases the gate).
- **`tree_digest(path)`**: SHA-256 over the sorted relative paths, modes and contents of every file under `path`, `.git` included. It is used to prove that nothing changed on disk.
- **CLI results** are written as the `result` object of `{"ok":true,"result":…}`. Errors are written as `code` (exit 1) inside `{"ok":false,"error":{code,message,hint?}}`. Exit 2 is a clap usage error.
- **Definitions** (used verbatim by GIT and WTREE criteria):
  - **dirty**: `staged + unstaged + conflicted + (untracked or 0) > 0`. Ignored files never count.
  - **`ahead` / `behind`**: from `# branch.ab +A -B`, always against the upstream. There is no base-branch count. With no upstream: `upstream:null, ahead:0, behind:0`.

### Derived rules

PLAN leaves the following points open. The criteria below fix them so they can be tested. The implementation must follow them, or the owner amends PLAN and these criteria together.

| # | Rule | Used by |
|---|---|---|
| R1 | Withdrawn (scope review): zookeepr never writes git config, so no `branch.<b>.base` exists. | — |
| R2 | `worktree move <w> --group none` unassigns. `none` (case-insensitive) is therefore a reserved group name. | PROJ-19, PROJ-21 |
| R3 | An empty alias (`project rename P ""`, `worktree rename W ""`) clears the alias. A name that is only whitespace, or that contains U+0000–U+001F or U+007F, is `invalid_name`. | PROJ-11, PROJ-24 |
| R4 | The daemon validates icons by syntax only: name `^[a-z0-9]+(-[a-z0-9_]+)+$`, codepoint `U+` followed by 4–6 hex digits for a Unicode scalar value, or an existing regular `.png`/`.svg` file. The app checks whether a name exists in its glyph table. Colours are stored with lower-case hex; codepoints with upper-case hex. | PROJ-13…16 |
| R5 | While no attached app reports `focused:true`, the event triggers (OSC 133 D, OSC 7, agent state) only mark worktrees stale; no git runs. The stale set is refreshed once on the next focus. Explicit requests still run: mutations, `worktree list --refresh`, `git.refresh`. | GIT-15 |
| R6 | A native daemon rejects WSL UNC paths with `bad_request` and a hint naming `wsl:<distro>`. | GIT-20 |
| R7 | A new-branch create whose branch already exists locally but is not checked out fails with `invalid_branch` and the hint `--existing <b>`. | WTREE-12 |
| R8 | `--agent <h>` is resolved before any git mutation. A missing harness creates nothing. | WTREE-16 |
| R9 | `--existing origin/x` when a local `x` exists uses the local `x`. | WTREE-11 |
| R10 | The `HEAD` fallback base is the branch that the main checkout's HEAD names, or its commit SHA if HEAD is detached. | WTREE-04 |
| R11 | `--delete-branch` never deletes the project's default branch: `branch_kept_reason:"default_branch"`. | WTREE-23 |
| R12 | Withdrawn (scope review): the `ZOOKEEPR_WORKTREE_*` variables are cut. | — |
| R13 | `worktree create` on a folder project is rejected with `not_a_repo`. | PROJ-02 |
| R14 | `--from` together with `--existing`, or `--branch` together with `--existing`, is exit 2. | WTREE-07 |
| R15 | Worktrees are reordered with the wire method `worktree.update {id, order}` (PLAN names it), mirroring `project.update`. | PROJ-28 |

---

## PROJ — projects, metadata, order, scoping, snapshots

#### AC-PROJ-01 · Plain-folder project add and list
- **Statement:** `zookeepr project add --folder <tmp>/notes` exits 0 with `{id:/^p_[0-9a-f]{8}$/, name:"notes", env:"native", root:"<tmp>/notes", kind:"folder"}` and no `default_branch`. `project list` then returns exactly that project. `zookeepr project add --folder ~` (the open-question default for scratch shells) succeeds the same way with `name` equal to the home directory's basename. A new terminal in the project starts with cwd `<tmp>/notes`.
- **Verify:** integration · secondary e2e
- **Test:** `crates/zookeepr/tests/fast_model.rs::folder_project_add_and_list`
- **Source:** D37, D31; PLAN §Command table `project add`; M1.D11, M1.C2; RS-F15
- **Milestone:** M1

#### AC-PROJ-02 · Folder projects never call git
- **Statement:** A folder project has exactly one worktree in `worktree list --project notes`: `{main:true, path:"<tmp>/notes", branch:null, status:null}`. These steps leave `git-shim.log` with **0** lines whose `cwd` or `-C` argument is under `<tmp>/notes`: the add, a terminal emitting OSC 133 D and OSC 7, `app.view {focused:true, selected_project:<id>}`, 3 virtual minutes of focused time, and `worktree list --refresh`. `worktree create x --project notes` returns `not_a_repo` (R13) and creates no directory.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/projects_folder.rs::folder_project_never_invokes_git`
- **Source:** D37; PLAN §Data model ("Folder projects … never call git"); M2.G2
- **Milestone:** M2

#### AC-PROJ-03 · Non-repo without `--folder` is refused
- **Statement:** `zookeepr project add <tmp>/plain` (an existing, non-git directory) returns `not_a_repo`, and `hint` contains `--folder`. `workspace.json` is byte-identical before and after.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/projects_git.rs::non_repo_requires_folder_flag`
- **Source:** D37; PLAN §Command table, §Error codes
- **Milestone:** M2

#### AC-PROJ-04 · Missing or non-directory path
- **Statement:** `project add <tmp>/does-not-exist` and `project add <tmp>/file.txt` (a regular file) each return `path_not_found` and add nothing. Both checks also hold with `--folder`.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/fast_model.rs::missing_or_file_path_rejected`
- **Source:** PLAN §Command table `project add`
- **Milestone:** M1

#### AC-PROJ-05 · Git project resolves to the main checkout
- **Statement:** With the `repo` fixture, `project add <tmp>/src/app` returns `{kind:"git", root:"<tmp>/src/app", default_branch:"main", name:"app"}`. Adding these paths returns the **same `id`** with the same `root`, and `project list` keeps length 1:
  - `<tmp>/src/app/sub/dir`;
  - a linked worktree path `<tmp>/elsewhere/wt` (created by the test with plain git);
  - a symlink `<tmp>/link → <tmp>/src/app`.

  A submodule and a repository made with `--separate-git-dir` are projects at their top, never at the git directory that `git worktree list` names first (`projects_no_git.rs::a_submodule_is_a_project_at_its_top`).
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/projects_git.rs::add_resolves_to_main_checkout_and_dedupes`
- **Source:** D31; PLAN §Command table ("path inside a linked worktree resolves to main", idempotent on root); M2.G2, M2.D1 (same-physical-path guard)
- **Milestone:** M2

#### AC-PROJ-06 · Windows path dedupe ignores case and separators
- **Statement:** On Windows, `project add C:\src\app` and then `project add c:/SRC/App\` return the same `id`. The stored `root` is the first spelling, normalized to `C:\src\app` with no trailing separator.
- **Verify:** windows
- **Test:** `crates/zookeepr/tests/git_windows.rs::project_add_case_insensitive_dedupe`
- **Source:** D31, D53 (environment path syntax); M2.D1
- **Milestone:** M2

#### AC-PROJ-07 · Unique display names
- **Statement:** Add `<tmp>/a/app`, then `<tmp>/b/app`, then `<tmp>/c/app`. They get the names `app`, `app-2` and `app-3`. Removing `app` leaves the names of `app-2` and `app-3` unchanged. A later add of `<tmp>/d/app` gets `app-4`, so names are never reused while the other two exist.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/projects_git.rs::unique_names_suffix_on_clash`
- **Source:** PLAN §Data model (`name` "unique in env; -2 on clash"); M2.G2
- **Milestone:** M2

#### AC-PROJ-08 · Non-ASCII and space paths round-trip
- **Statement:** The `repo` fixture is cloned to `<tmp>/src/Zoo Ä 東京/app` (NFC bytes). Each of the following is byte-identical to the on-disk path:
  - `project add` `root`;
  - `worktree list` `path`;
  - the `workspace.json` `root`.

  `worktree create feat/login` creates `<tmp>/src/Zoo Ä 東京/app.worktrees/feat-login`. That worktree's `status` matches real git after one staged and one untracked file are added.
- **Verify:** integration · secondary windows (same test with `C:\…\Zoo Ä 東京\app`)
- **Test:** `crates/zookeepr/tests/projects_git.rs::non_ascii_and_space_paths`
- **Source:** D31, D33; M5.X3 (spaces and Unicode)
- **Milestone:** M2

#### AC-PROJ-09 · Project remove forgets and deletes nothing
- **Statement:** The project has 2 linked worktrees and 3 terminals across them. `project remove app` returns `{removed:true, terminals_closed:[3 ids]}`, and the 3 processes have exited when the call returns. These are unchanged before and after:
  - `tree_digest` of `<tmp>/src/app` and of both worktree directories;
  - `git branch --list`;
  - `git worktree list --porcelain`.

  The project no longer appears in `project list` or in `workspace.json`, and the shim log shows no `worktree remove`, `worktree prune` or `branch` invocation.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/projects_git.rs::remove_forgets_only`
- **Source:** D35 ("Nothing is ever cleaned up automatically"); PLAN §Command table `project remove`; M2.P7
- **Milestone:** M2

#### AC-PROJ-10 · Project remove with working agents needs `--force`
- **Statement:** A terminal in the project has emitted OSC 7501 `working`. `project remove app` returns `busy`, and the project and the terminal remain. `project remove app --force` then succeeds and closes that terminal. This needs the status store, so the criterion belongs to M3. M2 has no working-agent state; plain terminals never make `project remove` busy (AC-PROJ-09).
- **Verify:** e2e
- **Test:** `crates/zookeepr/src/model/workspace_tests.rs::remove_is_refused_while_an_agent_in_any_worktree_is_busy`; `crates/zookeepr/tests/cli_worktree.rs::project_remove_needs_force_for_a_working_agent_and_keeps_every_file`
- **Source:** PLAN §Command table `project remove` (`busy`); M3.A1
- **Milestone:** M3

#### AC-PROJ-11 · Project alias
- **Statement:**
  - `project rename app "My app"` returns the project with `alias:"My app"`, and `name` stays `app`.
  - `worktree list` still reports the same `branch` values.
  - `project rename app ""` sets `alias:null` (R3).
  - `project rename app` with no name, `--icon` or `--color` exits 2.
  - `project rename nope X` returns `project_not_found`.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/project_metadata.rs::project_alias_set_clear_and_usage_error`
- **Source:** D31 (alias; branch stays visible); PLAN §Command table preamble
- **Milestone:** M2

#### AC-PROJ-12 · Name validation
- **Statement:** These are each rejected with `invalid_name` and leave `workspace.json` byte-identical:
  - aliases `"   "`, `"a\nb"`, `"a\u0007b"` and `"x\u007f"` for projects and worktrees;
  - group names `""` and `"none"` (R2, R3);
  - a group name that already exists in the same project.

  Leading and trailing whitespace of a valid name is trimmed before it is stored.
- **Verify:** unit · secondary integration
- **Test:** `crates/zookeepr/src/model/groups_tests.rs::project_rename_codepoints_and_refusals`; `crates/zookeepr/src/model/groups_tests.rs::group_create_rules`; `crates/zookeepr/src/model/groups_tests.rs::worktree_alias_shows_as_its_name_and_keeps_the_branch`; `crates/zookeepr/src/model/groups_tests.rs::project_alias_set_and_cleared_keeping_name_and_choices` (partly: see ci/test-pointer-allow.txt)
- **Source:** D31; PLAN §Command table (`invalid_name`)
- **Milestone:** M2

#### AC-PROJ-13 · Nerd Font icon by name or codepoint
- **Statement:**
  - `project rename app --icon md-owl` stores `"icon":{"nf":"md-owl"}` in the project's `workspace.json` record. The alias, colour and groups are unchanged, because omitted fields stay as they are.
  - `--icon u+f03d2` stores `{"nf":"U+F03D2"}`.
  - `group create Pets --project app --icon cod-squirrel` stores the icon on the group.
  - Each value survives `core stop` and the autostart that follows.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/project_metadata.rs::nf_icon_name_and_codepoint`
- **Source:** D31 (custom icon: any Symbols NF glyph by name or codepoint); PLAN §Data model `Icon`; M2.P8
- **Milestone:** M2

#### AC-PROJ-14 · Image icon
- **Statement:** With caller cwd `<tmp>`, `project rename app --icon img/zebra.svg` stores `{"image":"<tmp>/img/zebra.svg"}`: an absolute path in the environment's syntax, and the file is not copied. `--icon <tmp>/img/zebra.png` (a valid PNG) is accepted the same way. These return `invalid_name` and change nothing:
  - a missing file;
  - a directory;
  - `zebra.gif`.

  Deleting the image afterwards does not break `project list` or the daemon's load of `workspace.json`.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/project_metadata.rs::image_icon_paths`
- **Source:** D31 (PNG or SVG custom icon); PLAN §Data model, §Command table (relative to caller cwd)
- **Milestone:** M2

#### AC-PROJ-15 · Colour storage
- **Statement:** Each swatch `clay`, `sand`, `olive`, `sage`, `teal`, `slate`, `iris` and `rose` is stored verbatim as `"color":"<name>"`. `--color #A1B2C3` is stored as `"#a1b2c3"`. These return `invalid_name`: `#abc`, `red`, `#12345g` and `a1b2c3`. The same rules apply to `group create` and `group rename`.
- **Verify:** unit · secondary integration
- **Test:** `crates/zookeepr-proto/tests/model_serde.rs::color_swatch_and_hex_rules`
- **Source:** D31 (8 muted swatches + custom hex); PLAN §Data model; `docs/mockups/layout-c3.html` swatch names
- **Milestone:** M2

#### AC-PROJ-16 · Invalid icons are rejected
- **Statement:** `--icon` values `U+110000`, `U+D800`, `U+ZZZZ`, `U+12`, `md owl`, `MD-OWL` and `-owl` each return `invalid_name`, and the record is unchanged (R4).
- **Verify:** unit
- **Test:** `crates/zookeepr-proto/tests/model_serde.rs::icon_syntax_validation`
- **Source:** PLAN §Command table ("Invalid choices are rejected with `invalid_name`")
- **Milestone:** M2

#### AC-PROJ-17 · Clearing icon and colour
- **Statement:** The project has an alias, an icon and a colour. `project rename app --icon none --color none` removes the `icon` and `color` keys from the project's `workspace.json` record, or sets them to null, and keeps the alias. `group rename Pets --project app --icon none` clears only the group's icon. The wire methods `project.rename` and `group.rename` with `{icon:"none"}` behave the same way.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/project_metadata.rs::clear_icon_and_color`
- **Source:** PLAN §Command table preamble; M2.P8 ("test persistence and clearing choices")
- **Milestone:** M2

#### AC-PROJ-18 · Manual group create
- **Statement:** `group create Features --project app --color sage` returns `{name:"Features", color:"sage"}`, and `workspace.json` `projects[app].groups` contains it. Creating `Features` again in `app` returns `invalid_name`. Creating `Features` in another project succeeds. `group create X --project nope` returns `project_not_found`.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/project_metadata.rs::group_create_rules`
- **Source:** D31 (manual groups); PLAN §Command table `group create`
- **Milestone:** M2

#### AC-PROJ-19 · Groups are one level deep
- **Statement:** Unknown fields are ignored (the protocol is additive). The wire request `group.create {project, name:"Sub", parent:"Features"}` therefore succeeds and creates a top-level group `Sub`, and `Features` is unchanged. `zookeepr group create Sub --parent Features` exits 2 (clap has no such flag). No group record has a `groups` or `parent` field, and no nesting ever occurs: `worktree move W --group Features/Sub` returns `group_not_found`. `group_not_found` is a canonical error code in PLAN's list.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/project_metadata.rs::groups_one_level_only`
- **Source:** D31 ("one level deep")
- **Milestone:** M2

#### AC-PROJ-20 · Move a worktree into and out of a group
- **Statement:**
  - `worktree move app/feat-login --group Features` returns the worktree with `group:"Features"`, and `workspace.json` has `"group":"Features"` on that `WorktreeMeta`.
  - `--group none` makes it unassigned (R2).
  - `--group Nope` and a group that exists only in another project both return `group_not_found`.
  - `worktree move app/nope --group Features` returns `worktree_not_found`.
  - `git worktree list --porcelain` and the `tree_digest` of the worktree are unchanged.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/project_metadata.rs::worktree_move_in_and_out`
- **Source:** D31 ("moving a worktree into a group is a UI and CLI action"); M2 exit
- **Milestone:** M2

#### AC-PROJ-21 · Group rename and remove
- **Statement:** Two worktrees are in `Features`.
  - `group rename Features Feats --project app` moves both members to `group:"Feats"` in a single write, so no read sees the old name on a member.
  - Renaming to an existing group name, or to `none`, returns `invalid_name`.
  - `group rename Feats --project app --color rose` keeps the name.
  - `group remove Feats --project app` leaves both worktrees listed and unassigned. The `tree_digest` of each worktree is unchanged and their terminals keep running.
  - `group remove Nope` returns `group_not_found`.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/project_metadata.rs::group_rename_and_remove_members`
- **Source:** D31; PLAN §Command table `group rename|remove`
- **Milestone:** M2

#### AC-PROJ-22 · No automatic grouping
- **Statement:** Create worktrees `feat/a`, `feat/b` and `fix/c`, and add one external worktree created with plain git. After a refresh, every worktree has `group:null`. `projects[app].groups` is exactly what it was before (empty), and no group is ever created without `group.create`.
- **Verify:** integration
- **Test:** `crates/zookeepr/src/model/groups_tests.rs::a_refresh_never_groups_anything` (partly: see ci/test-pointer-allow.txt)
- **Source:** D31 ("There is no automatic grouping")
- **Milestone:** M2

#### AC-PROJ-23 · Worktree alias keeps git info
- **Statement:** `worktree rename app/feat-login "Login rework"` returns `{name:"Login rework", branch:"feat/login", path:"…/app.worktrees/feat-login"}`. The directory name and `git worktree list` are unchanged. `worktree rename app/feat-login ""` restores `name:"feat-login"` (R3).
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/project_metadata.rs::worktree_alias_keeps_its_path` (partly: see ci/test-pointer-allow.txt)
- **Source:** D31 (alias on worktrees)
- **Milestone:** M2

#### AC-PROJ-24 · Metadata is never written to git
- **Statement:** Setup phase, before any hashing: create every fixture worktree and branch that AC-PROJ-20…23 need (`feat/a`, `feat/b`, `fix/c`, `feat/login`, one external worktree), because creating them is a legitimate git write (G11 writes branch metadata). Then record the digests below. Metadata phase: run only the metadata operations of AC-PROJ-11, AC-PROJ-13…23 (rename, alias, icon, colour, group create/rename/move/remove, reorder), with no `worktree create` or `remove`. Afterwards these are byte-identical to the recorded values:
  - `<tmp>/src/app/.git/config`;
  - every worktree's `.git` file;
  - `git config --list --show-origin` (with the test's isolated global config).

  Also, `tree_digest(<tmp>/src/app/.git)` is unchanged.
- **Verify:** integration
- **Test:** `crates/zookeepr-testkit/tests/journeys/e2e_09.rs::e2e_09_groups_aliases_icons_order_survive` (partly: see ci/test-pointer-allow.txt)
- **Source:** D31 ("Groups and aliases are zookeepr metadata in `workspace.json`, never written to git")
- **Milestone:** M2

#### AC-PROJ-25 · Metadata persists across restart and crash
- **Statement:** These all survive `core stop` followed by CLI autostart:
  - aliases, icons, colours and groups;
  - group assignments;
  - project and worktree order.

  They also survive `kill -9` of the daemon once the debounced write is on disk. The test waits for the `workspace.json` content, polling with a ≤ 500 ms deadline from the last change. `project add` and `project remove` are on disk **before** the CLI call returns (synchronous write), so a `kill -9` right after the reply keeps them.
- **Verify:** e2e
- **Test:** `crates/zookeepr/tests/project_metadata.rs::metadata_survives_stop_and_kill`
- **Source:** D31; PLAN §Persistence write discipline, §State shapes; M2 exit
- **Milestone:** M2

#### AC-PROJ-26 · Debounce timing of cosmetic writes
- **Statement:** With an injected clock, 10 alias changes 50 ms apart produce exactly 1 publication of `workspace.json`. It happens between 300 and 500 ms after the last change and contains the final value. A `project.add` in the middle of the burst is published synchronously, before its reply is sent.
- **Verify:** unit
- **Test:** `crates/zookeepr/src/store/tests.rs::cosmetic_debounce_300_500ms` (partly: see ci/test-pointer-allow.txt)
- **Source:** D53; PLAN §Atomic writes (timing)
- **Milestone:** M2

#### AC-PROJ-27 · Stable project order
- **Statement:** Add projects A, B, C: `project list` returns A, B, C. `project.update {id:C, order:0}` changes it to C, A, B, and the order stays C, A, B:
  - after `core stop` and autostart;
  - after adding D, which goes to the end;
  - after removing A, which keeps C before B.

  No refresh, git status change or agent activity changes the order.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/project_order.rs::project_order_user_defined_and_persisted`
- **Source:** D26, D31; PLAN §Panel and rail; M2.D1, M2.U1 (reorder persisted)
- **Milestone:** M2

#### AC-PROJ-28 · Stable worktree order
- **Statement:**
  - The main checkout is always first in `worktree list`.
  - Linked worktrees follow in user order, and a new one, created by zookeepr or externally, is appended at the end.
  - After a reorder with `worktree.update {id, order}` (R15), the order survives restart.
  - When a worktree vanishes, the others keep their relative order.
  - A worktree created externally after that is appended at the end.
  - A git commit, a status change or an alias change never reorders.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/project_order.rs::worktree_order_main_first_then_user_order`
- **Source:** D26, D31; M2.G3; ROADMAP dropped item ("main first, then last commit" superseded)
- **Milestone:** M2

#### AC-PROJ-29 · Stable ids
- **Statement:** A worktree's `id` matches `^w_[0-9a-f]{8}$` and does not change across re-lists, `core restart`, alias changes and group moves. In a unit test, the id for path `/home/u/app` differs between envs `native` and `wsl:Ubuntu`. A project's `p_` id does not change across restarts and is never reused for another root.
- **Verify:** unit · secondary integration
- **Test:** `crates/zookeepr/src/model/worktrees_tests.rs::worktree_id_from_env_and_path`; `crates/zookeepr/tests/project_metadata.rs::worktree_move_in_and_out`; `crates/zookeepr/tests/cli_contract.rs::projects_round_trip_on_the_wire_and_persist_across_restart` (partly: see ci/test-pointer-allow.txt)
- **Source:** D43 (opaque ids); PLAN §Data model (`w_` = fnv1a32(env + path))
- **Milestone:** M2

#### AC-PROJ-30 · Vanished worktrees and a failed listing
- **Statement:**
  - **Success path:** a worktree has an alias, a group and a running shell, and the test removes it with plain `git worktree remove --force`. The next **successful** G3 listing drops its `WorktreeMeta`: alias and group are gone from `workspace.json`, and a `remove {kind:"worktree"}` event is sent. Its terminal is closed.
  - **Failure path:** when G3 fails instead (shim exits 128) or times out, every `WorktreeMeta`, worktree entry and terminal stays unchanged, and no `remove` event is sent.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/projects_git.rs::vanished_worktree_dropped_only_on_successful_listing`
- **Source:** D31 ("always re-read from `git worktree list --porcelain`"); PLAN §Data model
- **Milestone:** M2

#### AC-PROJ-31 · Projects are scoped to their environment
- **Statement:** The project is added in `wsl:Ubuntu` from a WSL shell. Then:
  - `zookeepr project list` in WSL returns it with `env:"wsl:Ubuntu"` and a Linux `root` (`/home/<u>/src/app`).
  - `zookeepr.exe project list` on Windows does not contain it.
  - `zookeepr.exe worktree list --project <its p_ id>` returns `project_not_found`.
  - Each environment's `workspace.json` holds only its own projects, with paths in that environment's syntax.

  The unit part checks that selector resolution in one env never matches a record of another env.
- **Verify:** wsl (automatable on a Windows dev box with WSL2; not on hosted runners) · secondary unit
- **Test:** `crates/zookeepr/tests/projects_git.rs::selectors_resolve_in_own_env_only` (unit part); `docs/checklists/release-evidence.md` M5.X4 step "add project in WSL, list from Windows CLI"
- **Source:** D31, D43, D53; PLAN §Agent control CLI conventions
- **Milestone:** M2

#### AC-PROJ-32 · App routes WSL UNC paths to the distro
- **Statement:** The app's add-project routing maps:
  - `\\wsl.localhost\Ubuntu\home\u\src\app` → (`wsl:Ubuntu`, `/home/u/src/app`);
  - `\\wsl$\Ubuntu-22.04\home\u` → (`wsl:Ubuntu-22.04`, `/home/u`);
  - `\\?\UNC\wsl.localhost\Ubuntu\srv\x` → (`wsl:Ubuntu`, `/srv/x`);
  - `C:\src\app` → (`native`, `C:\src\app`);
  - `\\fileserver\share\app` → (`native`, unchanged).

  In the end-to-end check, adding a UNC path from the palette creates the project in the WSL daemon's `workspace.json` with a Linux root, and the native `git.exe` shim logs 0 lines.
- **Verify:** unit · secondary wsl (manual: palette "Add project" with a `\\wsl.localhost\…` path)
- **Test:** `crates/zookeepr-app/tests/unc_routing.rs::wsl_unc_paths_route_to_distro`
- **Source:** D32, D37; M1.W5, M2.P7 ("UNC path (GUI selection only)")
- **Milestone:** M2

#### AC-PROJ-33 · Snapshot cache content
- **Statement:** A connected `wsl:Ubuntu` has 2 projects, one with alias, icon, colour and a group containing one worktree. Within 500 ms (injected clock) of the last `upsert`, `envs/wsl-<hash8>.json` contains `{env:"wsl:Ubuntu", name:"Ubuntu", projects:[…]}`. The projects are in user order and each has:
  - `id`, `name`, `alias`, `icon`, `color`, `kind` and `root`;
  - `groups`;
  - `worktrees[{id, path, name, branch, main, group}]` in user order.

  The snapshot holds no git status counts (`ahead`, `behind`, `staged`, `unstaged`, `untracked`, `conflicted`). `envs/native.json` is maintained the same way for the native environment.
- **Verify:** unit
- **Test:** `crates/zookeepr-app/tests/env_snapshot.rs::snapshot_holds_project_tree_without_git_counts`
- **Source:** D9; PLAN §State ownership, §State shapes (`envs/wsl-<hash8>.json`); M2.D2
- **Milestone:** M2

#### AC-PROJ-34 · Stopped environment drawn from the cache only
- **Statement:** The app model for a stopped `wsl:Ubuntu` is built from its snapshot. Its project, group and worktree tree equals the snapshot, and every worktree has `status:None`. Building it, selecting the environment and filtering the panel search cause 0 `wsl.exe` spawns, 0 `core connect` children and 0 filesystem reads under `\\wsl$` or `\\wsl.localhost`, counted by the fake launcher and fake filesystem. With no snapshot file the tree is empty, and the spawn counts are still 0.
- **Verify:** unit
- **Test:** `crates/zookeepr-app/tests/env_snapshot.rs::stopped_env_renders_from_cache_without_boot`
- **Source:** D9, D37 ("Discovery never boots a distro"), D42; PLAN §States ("WSL distro stopped"); M2.D2
- **Milestone:** M2

#### AC-PROJ-35 · Snapshots across distros, rename, unregister and re-register
- **Statement:** With fake discovery, `Ubuntu` (GUID A) and `Debian` (GUID B) give two distinct snapshot files, and each tree stays separate after updates to both. The next steps behave as follows:

  | Step | Expected |
  |---|---|
  | Rename A to `Ubuntu-Work` | The same file is used and its `name` becomes `Ubuntu-Work`. Exactly one environment is listed for A, with A's tree. |
  | Unregister B | `Debian` is not listed as an environment, nothing for it is shown as live, and its file is not modified. |
  | Register `Debian` again (GUID C) | It uses `wsl-<hash8(C)>.json` and starts with an empty tree, never B's tree. |
- **Verify:** unit
- **Test:** `crates/zookeepr-app/tests/env_snapshot.rs::distro_rename_unregister_reregister`
- **Source:** D9; RS-F3, RA-F22; M2.D2; M2 exit (two distros)
- **Milestone:** M2

#### AC-PROJ-36 · Git is no prerequisite
- **Statement:** On a core whose PATH has no git:
  - `project add <dir>` outside every repository, the home folder included, adds a folder project with `waits_for: "repository"`. Only the `.git` entries of the directory and of those above it are read.
  - `project add <repo>`, or a path in it or in a linked worktree of it, adds the main checkout as a folder project with `waits_for: "git"`; with a git older than 2.31 it is `"newer_git"`.
  - `worktree create` there is refused with `not_a_repo`, `git_missing` or `git_too_old`; no message names an OS error.
  - Once git is there, or `git init` was run in the folder, it is a git project under the same id with its terminals: at `worktree create` or `worktree list --refresh`, when a window gets the focus, or after a command in one of its terminals while a window has the focus.
  - A repository added with `--folder` stays a folder. A git project whose git was removed keeps its worktrees in the list.
  - A folder that waits is added under its physical path. When git runs and makes no project of it (a worktree of a bare repository), `waits_for` goes and the refusals call it a plain folder.

  "No git" means none for the user's terminals either: the core runs the `git`, and the `sh` of a refresh, of the login shell's `PATH`, then of its own; in WSL no folder of a Windows drive counts (one letter below the automount root, which may be `/`), and on Windows the `PATH` of a new terminal does. Before the login shell has answered, a git the core finds itself is used if it is new enough; else `project add` waits for the answer, and `worktree list` answers at once with what is known.

  With or without git, a folder in a home folder that is itself a repository is not taken for that repository.
- **Verify:** integration · unit
- **Test:** `crates/zookeepr/tests/projects_no_git.rs`; `crates/zookeepr/src/git/find.rs`
- **Source:** user 2026-12-27; D37
- **Milestone:** M5

#### AC-PROJ-37 · What is the address of a repository
- **Statement:** `https://`, `http://` and `ssh://` addresses and `user@host:path` are addresses; so are `host/owner/repo` without a scheme on github.com, gitlab.com, bitbucket.org and codeberg.org, a `git clone <address>`, and a page in a repository of these four, which is cut to the repository (on GitLab in groups of any depth, up to `/-/`). `owner/repo`, `~/x`, `C:\x`, `C:/x` and `\\wsl.localhost\…` are folders. Any other scheme or transport helper (`file://`, `ext::`), a host or user that begins with `-`, and an address with a password or a token are refused, the last without repeating it in the answer, the log or an event; the user of an SSH address is no token for its length alone. An address whose folder would be a Git directory (`.git` in any case, with dots or spaces behind it, `git~1`, `.git:…`), `.` or `..` is refused too, decoded and without its `.git`. The core decides, whatever the app thought.
- **Verify:** unit · integration
- **Test:** `crates/zookeepr-proto/src/repo_address.rs`; `crates/zookeepr/tests/project_clone.rs::{what_is_no_address_of_a_repository_is_refused_and_a_secret_is_nowhere, no_checkout_becomes_a_git_directory}`
- **Source:** user 2026-12-28; D51
- **Milestone:** M5

#### AC-PROJ-38 · Where a clone goes
- **Statement:** Nothing is suggested. `project.clone_plan` answers for the folder the user chose: one that is there gets the repository in it, under the name git gives it, spaces and umlauts included, an empty folder too; one that is not there is the repository's own. A checkout of the same repository (over whichever protocol), as the folder or in it, is `exists` and only added (`cloned: false`); where anything else is it is the next free name (`zoo-2`). `project.clone` takes its path as it is, not there or empty, or refuses it (`path_exists`, `detail: "folder"` as for every fault of the folder); with `into` the path is the folder around it. A folder that is or lies in a Git directory, by its path or behind a link, is refused, once more when it is made. What comes into the folder while git runs is left alone and ends the clone. The finished clone, an empty repository too, is added as `project add` adds it.
- **Verify:** integration · unit
- **Test:** `crates/zookeepr/tests/project_clone.rs::{a_repository_goes_into_the_folder_that_is_chosen, a_command_without_a_folder_clones_into_its_own, a_folder_that_was_there_is_filled_or_left_alone, no_checkout_becomes_a_git_directory, a_repository_may_be_called_anything_else}`; `crates/zookeepr/src/clone/target.rs`, `crates/zookeepr/src/clone/sys_tests.rs`
- **Source:** user 2026-12-28
- **Milestone:** M5

#### AC-PROJ-39 · A clone signs in with what git has
- **Statement:** When an `http(s)` address wants a sign-in that git does not have, the same repository is tried over SSH; `origin` is then the address that worked. `ssh` runs with `BatchMode=yes` and no word about host keys, so an unknown host fails; a `core.sshCommand` (also one that counts for that folder or address only), `GIT_SSH_COMMAND` or `GIT_SSH` of the user's, in his login shell too, runs unchanged instead. When both fail the answer is one sentence (`needs_user`); git's own words are in the log only. Git may use only `https`, `ssh` and, for an `http` address, `http`, after a redirect too; it fetches no submodules, and the address stands behind `--`.
- **Verify:** integration · unit
- **Test:** `crates/zookeepr/tests/project_clone.rs::{a_private_repository_is_cloned_over_ssh_by_itself, when_both_ways_fail_one_sentence_says_so, the_users_own_ssh_is_respected}`; `crates/zookeepr/tests/project_clone.rs::submodules_are_not_fetched`; `crates/zookeepr/src/clone/git.rs`, `crates/zookeepr/src/clone/failure.rs`
- **Source:** user 2026-12-28; D34, D51
- **Milestone:** M5

#### AC-PROJ-40 · A clone that ends early leaves nothing
- **Statement:** Git works in a folder of the clone's own (`.zookeepr-clone-<8 hex>` beside the target, or in it when it is an empty folder), which becomes the target only when git is done. A cancel, a failure, a stop or restart of the core (which waits at most 3 s) ends git with all it started and deletes that folder and the folders made for it, and nothing that was there before. A file held open for a moment, which stops a move on Windows, does not end it. After a core that was killed the next one does so, by `clones.json`.
- **Verify:** integration · unit
- **Test:** `crates/zookeepr/tests/project_clone.rs::{a_clone_is_cancelled_with_everything_it_began, a_restart_ends_a_clone_and_a_silent_one_waits_for_it, the_next_core_cleans_up_after_one_that_was_killed, a_folder_that_was_there_is_filled_or_left_alone}`; `crates/zookeepr/src/clone/sys_tests.rs`
- **Source:** user 2026-12-28
- **Milestone:** M5

#### AC-PROJ-41 · One clone per target, and no silent one
- **Statement:** The same clone asked for twice is one, and both requests get its end; another repository to that target is refused (`conflict`). A clone has no total limit, but one from which nothing came for 5 minutes ends with a sentence (`timeout`); before the server's first word that is 15. A running clone is pending work: `core restart --if-idle` answers `busy`. The `core` event and the snapshot tell every window of the clones a window asked for; one that failed while there was none is told to the next, once.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/project_clone.rs::{one_target_has_one_clone, a_silent_server_ends_the_clone_after_minutes, a_window_that_comes_later_is_told, a_failure_waits_for_the_next_window_once}`
- **Source:** user 2026-12-28; D11
- **Milestone:** M5

#### AC-PROJ-42 · A removal from the list is undone
- **Statement:** After `Remove from list`, `Remove project…` and `Remove group` the notice says `{name} removed.` with `Undo` for 10 s, and the palette has `Undo last removal` until it was used or something else is removed; pressed while the core is not connected it is not used up. `project.undo_remove {id}` puts the project back in its place with its id, name, icon, colour, groups and the names and order of its worktrees, or shows the worktree again, or puts the group back in its place with those of its worktrees that are in no other one, and opens the tabs the removal closed as `terminal.reopen` does: an agent with its conversation, a shell in its folder, in their order and all of them, whatever `closed_tabs` says; the comments on its changes are there again, and a name that another project has by now gets a number; one that cannot be opened stays among the closed tabs. The core keeps the last ten removals while it runs: after that it is `project_not_found`, and `conflict` when the folder is in the list again; both are told in the notice. A core without the feature `project.undo_remove` is not asked, and no `Undo` is offered. Taken off by a command (`project remove`, `group remove`), the notice names the terminal that did it and how many tabs were closed (`copy.agent_taken_off`), has the same `Undo`, stays until it is dismissed and takes no focus; the palette can undo it too. `Delete worktree`, and so `worktree remove`, has no undo. Until the removal is undone or the project is added again, `terminal closed` lists its tabs with `off_list: true`, and `terminal reopen` of one is `worktree_not_found`; without a name it passes them by.
- **Verify:** e2e; interact; unit
- **Test:** `crates/zookeepr/tests/closed_tabs.rs::{a_removed_project_comes_back_with_its_tabs, the_tabs_of_a_removed_project_are_told, an_undone_removal_brings_back_all_tabs_and_the_comments}`; `crates/zookeepr-app/tests/ui/undo.rs`; `crates/zookeepr/src/model/workspace_undo_tests.rs`; `crates/zookeepr-app/src/conn/env/ops_tests.rs::what_is_off_the_list_can_be_brought_back`
- **Source:** DECISIONS "The small things of the panel" (user, 2026-12-29)
- **Milestone:** M5

#### AC-PROJ-44 · A picture chosen as an icon elsewhere
- **Statement:** A `.png` or `.svg` that is the icon of a project, a group, a worktree or a tab in a WSL distro or on a server is drawn like one of this computer. The core there gives it out over the connection (`files.icon`), 64 KiB at a time, up to 6 MiB; no path from elsewhere is opened here. On Windows a picture that a link leads to on another computer is refused; one chosen on a share by its own path is not. It is asked for once per connection, one after the other, at most 64 for an environment. Until it is here, and where it cannot be drawn, the icon is the thing's own. With a core that does not give it out there is none, and `Choose image…` is not offered in a distro; for a server it is not, as before.
- **Verify:** unit; integration; e2e
- **Test:** `crates/zookeepr-app/src/vm/far_picture.rs`; `crates/zookeepr/tests/git_files.rs::an_icon_is_given_out_and_nothing_else`, `::nothing_of_a_repository_leads_to_a_share`; `crates/zookeepr-app/tests/ui/own_icons.rs::ac_tree_32_a_picture_of_a_distro_or_a_server_is_drawn`; E2E-42
- **Source:** DECISIONS "One window to edit a project, group, worktree or tab"
- **Milestone:** M5

#### AC-PROJ-43 · A worktree has an icon and a colour
- **Statement:** `worktree rename app/fix --icon md-rocket --color teal` returns the worktree with `icon` and `color`, by the rules of AC-PROJ-13 to 17; its name stays. Both survive a new core, are nowhere in `workspace.json`, and go with the worktree: one created again at the same place has none.
- **Verify:** integration; unit
- **Test:** `crates/zookeepr/tests/cli_styles.rs::a_worktree_keeps_its_icon_until_it_goes`; `crates/zookeepr/src/model/groups_tests.rs::a_worktree_takes_an_icon_and_a_colour`
- **Source:** DECISIONS "One window to edit a project, group, worktree or tab" (user, 2026-12-29)
- **Milestone:** M5

---

## GIT — git CLI, parsing, refresh

#### AC-GIT-01 · How the runner invokes git
- **Statement:** Every daemon git invocation in the M2 git integration suite meets all of these conditions, checked on each `git-shim.log` line:
  - `env.LC_ALL == "C"`, `env.GIT_TERMINAL_PROMPT == "0"` and `env.GIT_OPTIONAL_LOCKS == "0"`;
  - `stdin_is_null == true`;
  - argv[0] resolves to `git` from the daemon's own `PATH`.

  The parsers produce identical results when the daemon runs with `LANG=de_DE.UTF-8` and `LC_MESSAGES=de_DE.UTF-8`.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/git_refresh.rs::linux_one_shell_per_project_refresh` (partly: see ci/test-pointer-allow.txt)
- **Source:** D32; PLAN §Git command table preamble
- **Milestone:** M2

#### AC-GIT-02 · `--no-optional-locks` on every status
- **Statement:**
  - Every logged `status` invocation (G5 and G12) has `--no-optional-locks` before `status`.
  - Behavioural check: the test touches the mtime of a tracked file without changing its content and triggers a refresh. Afterwards `.git/index` has the same mtime and bytes, and no `index.lock` existed during the refresh: the shim checks before and after each call, and an `fanotify`/`inotify` probe in the **test process** watches `.git` for a create.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/git_refresh.rs::status_never_rewrites_the_index`; `crates/zookeepr/tests/git_refresh.rs::linux_one_shell_per_project_refresh`; `crates/zookeepr/tests/git_refresh.rs::per_command_runs_status_only_in_the_triggered_worktree`; `crates/zookeepr/src/worktree/remove_tests.rs::busy_refusal_comes_after_the_guards_and_removes_nothing` (partly: see ci/test-pointer-allow.txt)
- **Source:** D32 ("Always pass `--no-optional-locks` for status")
- **Milestone:** M2

#### AC-GIT-03 · Timeout kills the whole tree
- **Statement:** The test repo has `protocol.ext.allow=always` and a remote `ext::sh -c "cat >/dev/null"` that never answers. A runner call `fetch` with a 100 ms timeout returns `timed_out:true` within 1 s. When it returns, git and its `sh` grandchild have exited (checked with `kill(pid, 0)` and `ESRCH`). On Windows, `taskkill`-free job-object termination is used.
- **Verify:** integration · secondary windows
- **Test:** `crates/zookeepr/tests/fast_exec.rs::timeout_kills_child_and_grandchildren` (partly: see ci/test-pointer-allow.txt)
- **Source:** PLAN §Git command table ("hard timeout with tree kill"); M1.D10
- **Milestone:** M1

#### AC-GIT-04 · Concurrency limits
- **Statement:** With `SHIM_GATE`, 5 projects are refreshed at once. The shim log shows at most 2 git processes alive at any moment (overlapping `start_ns`..`end_ns` intervals), and all 5 refreshes complete after the gate is released. Two mutations in the **same** project never overlap. Mutations in different projects may overlap, but the total stays ≤ 2. Beside these, at most 2 more read what somebody looks at and waits for: the files and changes of a worktree, its line count's questions and the status of AC-GIT-33. A clone (AC-PROJ-40) runs beside all of these.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/concurrent_cli.rs::sixteen_clients_mix_reads_and_mutations`; `crates/zookeepr/tests/worktree_create.rs::concurrent_creates_serialized_and_idempotent` (partly: see ci/test-pointer-allow.txt)
- **Source:** D15 (small worker pool); PLAN §Git command table ("≤ 2 concurrent git processes, 1 mutation per project at a time")
- **Milestone:** M2

#### AC-GIT-05 · Missing git, and never `git.exe` from Linux
- **Statement:** With no `git` on the daemon's PATH, what needs git returns `git_missing` with a `hint` that names git, and projects are added as AC-PROJ-36 says. A Linux daemon whose PATH contains only a fake `git.exe` does the same and never executes it. This proves a Linux or WSL daemon never uses Windows git through interop.
- **Verify:** integration · secondary wsl (automatable: WSL distro with `appendWindowsPath=true` and no Linux git)
- **Test:** `crates/zookeepr/tests/projects_no_git.rs::a_repository_without_git_is_a_folder_until_git_is_installed`; `crates/zookeepr/src/git/resolve.rs::spawn_failures_are_git_missing_others_git_failed`
- **Source:** D32 ("`git` in Linux/WSL", never Windows git on WSL paths); PLAN §Error codes
- **Milestone:** M2

#### AC-GIT-06 · Version gate and porcelain form
- **Statement:**
  - `SHIM_VERSION="git version 2.30.9"` makes `worktree create` return `git_too_old`, with a message naming 2.31 (`project add` adds a folder, AC-PROJ-36).
  - With `2.31.0`, G3 runs without `-z`.
  - With `2.36.0`, G3 runs with `-z`.
  - Version parsing gives `(2,45,1)` for `git version 2.45.1.windows.1`, `(2,39,5)` for `git version 2.39.5 (Apple Git-154)` and `(2,43,0)` for `git version 2.43.0`.
- **Verify:** unit · secondary integration
- **Test:** `crates/zookeepr/src/git/version.rs::tests::parse_and_gate`; `crates/zookeepr/tests/git_runner.rs::porcelain_form_by_version`
- **Source:** PLAN §Git command table (minimum 2.31; `-z` only on ≥ 2.36); Risk 19
- **Milestone:** M2

#### AC-GIT-07 · Worktree list parser
- **Statement:** Fixtures in both newline and `-z` form parse to identical records. Each case and its expected result:

  | Fixture case | Expected |
  |---|---|
  | Main checkout | `is_main:true` |
  | `branch refs/heads/feat/login` | `head:Branch("feat/login")` |
  | `detached` | `head:Detached(<sha>)` |
  | `locked` with no reason | `locked:Some("")` |
  | `locked on usb` | `locked:Some("on usb")` |
  | `prunable gitdir file points to non-existent location` | `prunable:Some(…)` |
  | Path with spaces | Parsed unchanged |
  | Non-ASCII path | Parsed unchanged |
  | Path containing `\n` (`-z` fixture only) | Parsed unchanged |

  A truncated final record is dropped, and the listing is reported as failed rather than partially applied.
- **Verify:** unit
- **Test:** `crates/zookeepr/tests/fast_git_porcelain.rs::worktree_list_newline_and_z_agree`; `crates/zookeepr/src/git/porcelain.rs::worktree_reasons`; `crates/zookeepr/src/git/list.rs::listing_maps_heads_locks_and_prunes_and_skips_bare`; `crates/zookeepr/tests/git_status.rs::worktree_list_follows_plain_git`; `crates/zookeepr/tests/fast_git_porcelain.rs::a_cut_off_worktree_listing_fails_instead_of_applying_a_part`; `crates/zookeepr/tests/fast_git_refresh.rs::a_shell_that_did_not_finish_listed_nothing`; `crates/zookeepr/tests/git_status.rs::a_cut_off_listing_changes_nothing`
- **Source:** D31; M2.G1
- **Milestone:** M2

#### AC-GIT-08 · Status v2 parser
- **Statement:** A `-z` fixture with these lines parses to `{branch:"feat/login", upstream:"origin/feat/login", ahead:2, behind:1, staged:3, unstaged:2, untracked:1, conflicted:1}`:
  - `# branch.oid <sha>`, `# branch.head feat/login`, `# branch.upstream origin/feat/login`, `# branch.ab +2 -1`;
  - entries `1 M.`, `1 .M`, `1 MM` and `2 R.` (with an original-path field);
  - `u UU`, `? new.txt` and `! ignored.log`.

  More fixtures:

  | Fixture | Expected |
  |---|---|
  | `# branch.head (detached)` | `branch:null` |
  | `# branch.oid (initial)` | Unborn |
  | No `branch.upstream` line | `upstream:null, ahead:0, behind:0` |
  | Output from `--untracked-files=no` | `untracked:null` |
- **Verify:** unit
- **Test:** `crates/zookeepr/src/git/porcelain.rs::status_headers`; `crates/zookeepr/src/git/porcelain.rs::status_records`; `crates/zookeepr/src/git/list.rs::status_counts_follow_the_definitions`
- **Source:** D32; M2.G1; PLAN §Command table `worktree list` status shape
- **Milestone:** M2

#### AC-GIT-09 · for-each-ref and batch parsers
- **Statement:**
  - G4 NUL records parse to `{ref, upstream, track, committer_unix}`, and an empty upstream becomes `None`.
  - An RS-separated batch with 3 worktree sections, where the middle section is malformed, yields statuses for the outer two and `status:null` for the middle one. The outer two are never shifted onto the wrong worktree.
- **Verify:** unit
- **Test:** `crates/zookeepr/src/git/porcelain.rs::for_each_ref_rows`; `crates/zookeepr/src/git/porcelain.rs::batch_sections` (partly: see ci/test-pointer-allow.txt)
- **Source:** M2.G1; PLAN §Git command table (RS-separated batch)
- **Milestone:** M2

#### AC-GIT-10 · Real status values end to end
- **Statement:** Worktree `feat/x` has an upstream `origin/feat/x`, 2 local commits not pushed and 1 upstream commit not pulled. Three commits were added to `origin/main` after branching. It also has 1 staged, 1 unstaged and 1 untracked file. `worktree list --refresh` returns, for that worktree:
  - `status:{upstream:"origin/feat/x", ahead:2, behind:1, staged:1, unstaged:1, untracked:1, conflicted:0}`, with `age_ms < 1000`;
  - no `base`, `base_ahead` or `base_behind` key anywhere in the worktree or its status.

  A worktree with no upstream returns `upstream:null, ahead:0, behind:0`. A detached-HEAD worktree returns `branch:null, detached:"<sha>"`. Over the whole scenario the shim log has no `rev-list --left-right` and no `config` invocation, and the repository's `.git/config` is byte-identical before and after.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/git_status.rs::status_ahead_behind_dirty_upstream_only`
- **Source:** D31 (dirty `*`, ahead/behind against the upstream), D33 (never writes git config); M2 exit; M2.G6
- **Milestone:** M2

#### AC-GIT-11 · Batched refresh per platform
- **Statement:**
  - On Linux, a refresh of a project with 3 worktrees spawns exactly one `sh` process. All its git invocations share one `ppid`, and that pid is a `sh` child of the daemon.
  - On Windows, a trigger in worktree A runs G5 only with `-C <A>`. G3/G4 run only at the root, and the other worktrees get no `status` invocation.
- **Verify:** integration · secondary windows
- **Test:** `crates/zookeepr/tests/git_refresh.rs::linux_one_shell_per_project_refresh`; `crates/zookeepr/tests/git_refresh.rs::per_command_runs_status_only_in_the_triggered_worktree`; `crates/zookeepr/tests/git_refresh_e2e.rs::osc133_d_refreshes_worktree` (partly: see ci/test-pointer-allow.txt)
- **Source:** PLAN §Git command table (batched `sh -s`; per-worktree on Windows); M2.G4
- **Milestone:** M2

#### AC-GIT-33 · The worktree he looks at comes first
- **Statement:** A refresh of a project with several worktrees reads the status of the one a window shows before anything else and tells it at once; the rest of the refresh leaves it out, so no status is read twice. It does not wait for the refreshes of other projects, and neither do `files.*` and `changes.*`. A core that has just started answers the app's `worktree.list` without waiting for git: git lists each project on its own, so their branches come one after the other however slow a status is. Everybody else's `worktree.list` still waits for git.
- **Verify:** unit, integration
- **Test:** `crates/zookeepr/tests/fast_git_refresh.rs::the_worktree_he_looks_at_comes_first_and_once`; `crates/zookeepr/tests/git_refresh.rs::the_worktree_he_looks_at_is_left_out_of_the_rest`
- **Source:** DECISIONS "The start with the sidebar open" (user, 2026-12-28)
- **Milestone:** M5

#### AC-GIT-12 · Slow repos switch to `-uno`
- **Statement:** With an injected clock and a fake runner:
  - A G5 of project P that takes 1.6 s makes the G5s for P of the next 32 s include `--untracked-files=no` and report `untracked:null`; after that pause (20 times the time taken, at least 30 s, at most 10 min) it is tried with them again.
  - A G5 that takes 1.4 s causes no switch.
  - Project Q is unaffected.
  - The switch lasts until the daemon restarts.
- **Verify:** unit
- **Test:** `crates/zookeepr/src/git/refresh.rs::tests::slow_status_downgrades_to_uno`
- **Source:** PLAN §Git command table G5 ("> 1.5 s → project switches to `-uno`" for a pause); M2.G4
- **Milestone:** M2

#### AC-GIT-13 · Index-lock retry for mutations
- **Statement:** With a fake runner and injected clock, a mutation (G11, G14 or G15) fails with stderr containing `index.lock': File exists`. It is retried exactly once, after an injected delay of 500 ms. Outcomes:
  - The retry succeeds: the operation succeeds.
  - The retry fails again: `git_failed`, with stderr truncated to ≤ 4096 bytes in `message`.
  - A read-only command (G3, G5) fails the same way: it is never retried.
- **Verify:** unit
- **Test:** `crates/zookeepr/src/git/run.rs::tests::index_lock_retry_once`
- **Source:** PLAN §Git command table ("retry once after 500 ms, then `git_failed`"); §Error codes
- **Milestone:** M2

#### AC-GIT-14 · Refresh triggers, scope and debounce
- **Statement:** The refresh policy is tested with an injected clock and with the app reporting `visible:true, focused:true`. Each case and its expected refresh:

  | Event | Expected refresh |
  |---|---|
  | OSC 133 D from a terminal in worktree A | Exactly 1 refresh of A at t+300 ms |
  | 5 OSC 133 D marks within 250 ms | 1 refresh of A |
  | OSC 7 cwd inside A | Refresh of A |
  | OSC 7 cwd outside every known worktree | A G3 re-list of the project |
  | Agent state change in A | Refresh of A |
  | `worktree.create` or `worktree.remove` | Immediate whole-project refresh, no debounce |
  | `app.view {focused:true}` | Selected project refreshed |
  | Second focus 2 s after the first | No extra refresh |
  | Third focus 5 s after the first | A second refresh |
- **Verify:** unit · secondary e2e
- **Test:** `crates/zookeepr/src/git/refresh.rs::tests::trigger_scope_and_debounce`; `crates/zookeepr/tests/git_refresh_e2e.rs::osc133_d_refreshes_worktree`
- **Source:** D36; PLAN §Refresh policy; M2.G5
- **Milestone:** M2

#### AC-GIT-15 · 60 s fallback and silence while unfocused
- **Statement:** These cases run with an injected clock:
  - **Focused:** with `visible:true, focused:true, selected_project:P`, P is refreshed by the timer at t = 60, 120 and 180 s. No other project is ever refreshed by the timer.
  - **Unfocused:** after `focused:false`, there are 0 timer refreshes for the next 600 s. OSC 133 D and agent state changes during that time run no git and only mark worktrees stale (R5). On the next `focused:true`, the stale worktrees are refreshed in one pass.
  - **App EOF or `visible:false`:** the timer is cleared.
  - **Explicit requests:** `worktree list --refresh` and mutations still run while unfocused.
  - **e2e check:** with the app unfocused for 10 virtual minutes and an idle terminal, `git-shim.log` gains 0 lines and `core.log` has no git span.
- **Verify:** unit · secondary e2e
- **Test:** `crates/zookeepr/src/git/refresh.rs::tests::fallback_only_selected_while_focused`; `crates/zookeepr/tests/git_refresh_e2e.rs::unfocused_ten_minutes_no_git`
- **Source:** D36; PLAN §Refresh policy; M2 exit ("With the window unfocused for 10 min, no `git` process starts")
- **Milestone:** M2

#### AC-GIT-16 · Single-flight per project
- **Statement:** While a refresh of P is in flight (held by `SHIM_GATE`), 3 more triggers for P arrive. After the gate is released, exactly 1 more refresh of P runs, for a total of 2. A trigger for project Q during that time runs in parallel, within the limit of 2 processes.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/git_refresh.rs::single_flight_with_one_pending_rerun`; `crates/zookeepr/tests/fast_exec.rs::concurrency_is_bounded_at_two`
- **Source:** PLAN §Refresh policy ("Single-flight per project"); M2.G4
- **Milestone:** M2

#### AC-GIT-17 · No filesystem watchers
- **Statement:**
  - On Linux, after adding 3 projects and creating 2 worktrees, `/proc/<daemon pid>/fd` has 0 links to `anon_inode:inotify` or `anon_inode:[fanotify]`.
  - Editing 100 files in a worktree while the app is unfocused produces 0 `upsert` events for that worktree over 60 virtual seconds.
  - `cargo deny check bans` fails if `notify`, `inotify`, `git2`, `libgit2-sys` or `gix` enter the `zookeepr` dependency graph.
- **Verify:** integration · secondary security (dependency ban in CI)
- **Test:** `crates/zookeepr/tests/no_fs_watchers.rs::daemon_holds_no_inotify_fds`; `deny.toml` `[bans]` checked by the CI `deny` job
- **Source:** D32 ("never gix/libgit2"), D36 ("No fs watchers"); M0.B6, M0.B7
- **Milestone:** M2

#### AC-GIT-18 · Refresh never mutates the repository
- **Statement:** Over the whole `git_status.rs` and `git_refresh_e2e.rs` suites, the git subcommands invoked by refresh and listing paths are only `--version`, `rev-parse`, `worktree list`, `for-each-ref`, and `status`, and for the line counts of dirty worktrees while a window is focused (AC-GIT-28, AC-GIT-34) `diff-index`, `diff-files` and `ls-files`, each with `--no-optional-locks` and `core.fsmonitor=false`, the two comparisons with `--no-ext-diff` and `--no-textconv`. These never appear: `fetch`, `gc`, `prune`, `worktree add`, `worktree remove`, `worktree prune`, `branch`, `checkout`, `reset`, `clean`, `stash`, `rev-list --left-right` and `config`.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/git_refresh_e2e.rs::refresh_runs_read_only_commands`
- **Source:** D35 (nothing automatic), D34; PLAN §Git command table; DECISIONS "Files and changes" (agent, 2026-12-27)
- **Milestone:** M2

#### AC-GIT-19 · Windows: `CREATE_NO_WINDOW` and long paths
- **Statement:** On the windows-2025 runner, the native daemon runs `git.exe` (the shim) during project add, refresh, create and remove. For every invocation, `console_window_null == true` and argv contains `-c core.longpaths=true`. A repo under a path of more than 260 characters can be added, refreshed, and can create and remove a worktree.
- **Verify:** windows · secondary manual (M5.X3 step: run 20 refreshes plus create plus remove on a `C:` repo while watching the desktop; no console window appears)
- **Test:** `crates/zookeepr/tests/git_windows.rs::no_console_window_and_longpaths`
- **Source:** D32; PLAN §Git command table; M1.D10, M1.T13; M2 exit ("no console window flashes")
- **Milestone:** M2

#### AC-GIT-20 · Native daemon refuses WSL UNC paths
- **Statement:** On Windows, `zookeepr.exe project add \\wsl.localhost\Ubuntu\home\u\app` and the `\\wsl$\Ubuntu\…` form both return `bad_request` with a `hint` containing `wsl:Ubuntu` (R6). The `git.exe` shim logs 0 invocations, and `workspace.json` is unchanged. No `worktree.*` request on the native daemon ever passes a `\\wsl…` path to git; this is covered by checking `-C` and cwd over the windows suite's shim log.
- **Verify:** windows
- **Test:** `crates/zookeepr/tests/git_windows.rs::native_refuses_wsl_unc_paths`
- **Source:** D32 ("Never Windows git on `\\wsl$` paths"); M2.P7
- **Milestone:** M2

#### AC-GIT-21 · WSL repo on drvfs uses Linux git
- **Statement:** In WSL, `project add /mnt/c/src/app` succeeds, and refresh, create and remove work. Each git process the daemon starts for it is the distro's Linux `git`; `ps` in the distro shows `/usr/bin/git`, and no `git.exe` starts on the Windows side. The UI warning for `/mnt/*` repos is covered in `docs/ui/`.
- **Verify:** wsl (manual: M5.X3 matrix row "repo in WSL `/mnt/c`")
- **Test:** `docs/checklists/release-evidence.md` M5.X3 "WSL `/mnt/c` repo"
- **Source:** D32, D53; M5.X3
- **Milestone:** M5

#### AC-GIT-22 · What changed, in its groups or against a branch
- **Statement:** `changes.list` gives staged and unstaged changes with their added and removed lines, new files with their lines, a deleted, renamed (with `old_path`) or binary file as such, a stopped merge as one `conflicted` file, and everything as new on a branch without a commit. Against a branch it compares from the merge base with the files, so that commits others added to that branch do not count; a tag and a branch without common history are compared with as they are, and a name that is no commit is `bad_request`. A changed submodule is one file.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/git_changes.rs::{the_two_groups_with_new_deleted_renamed_and_binary_files, a_stopped_merge_is_one_conflicted_file, an_unborn_branch_has_everything_new, against_a_branch_that_moved_on, a_dirty_submodule_is_one_file, what_it_can_be_compared_with}`
- **Source:** DECISIONS "Files and changes"
- **Milestone:** M5

#### AC-GIT-23 · Line endings and spacing
- **Statement:** Counts and hunks leave out lines that differ in their ending alone. A file whose endings changed names them (`endings`), with 0 added and removed where nothing else changed. With `ignore_spacing` a file that differs in spacing alone is not listed.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/git_changes.rs::{line_endings_are_named_and_never_counted, spacing_can_be_left_out}`
- **Source:** DECISIONS "Files and changes" (user)
- **Milestone:** M5

#### AC-GIT-24 · A repository's configuration starts nothing and changes nothing in what is read
- **Statement:** With a file monitor, an external diff, a text conversion, hooks and settings for prefixes, renames, colours, context and order set in the repository, `changes.list|diff|stage` run none of those programs and answer as without them. Comparing writes no index, also where a file was written again with the same content, which is no change. A `clean` filter applies, as in the status refresh. A name with a newline, one that is not UTF-8 and one that looks like a pathspec pattern stay one file each.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/git_changes.rs::{a_repository_cannot_start_programs_or_change_the_output, a_clean_filter_still_applies, strange_names, comparing_writes_no_index}`
- **Source:** DECISIONS "Files and changes" (agent)
- **Milestone:** M5

#### AC-GIT-25 · Hunks, moved lines and bounds
- **Statement:** `changes.diff` gives hunks with line numbers, marks lines moved between the files asked for, says where a file ends without a line ending, shows a new file as all added, and reads escape sequences and lines that look like headers as text. It never leaves out fewer than four unchanged lines in a row, at any context: between hunks git joins them, at the ends of a file the lines come from its new side. A file or an answer too large is cut and says `more`; the other files keep their diff.
- **Verify:** integration; unit
- **Test:** `crates/zookeepr/tests/git_changes.rs::{a_repository_cannot_start_programs_or_change_the_output, the_two_groups_with_new_deleted_renamed_and_binary_files, a_huge_file_leaves_the_others_their_diff}`; `crates/zookeepr/src/changes/patch.rs::tests`; `crates/zookeepr/tests/git_parts.rs::no_gap_is_shorter_than_four_lines`; `crates/zookeepr/src/changes/ends.rs::tests`
- **Source:** DECISIONS "Files and changes"
- **Milestone:** M5

#### AC-GIT-26 · Staging changes no file
- **Statement:** `changes.stage` puts whole files and folders into the index and takes them out again, a renamed file with its old name, also on a branch without a commit; no file of the worktree changes. A path without a change or out of the worktree is `bad_request`.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/git_changes.rs::{staging_moves_between_the_index_and_nothing_else, staging_and_unstaging_on_an_unborn_branch}`
- **Source:** DECISIONS "Files and changes" (user)
- **Milestone:** M5

#### AC-GIT-27 · The files of a worktree
- **Statement:** `files.list` gives one folder, folders first, without `.git`, with what git ignores marked. `files.read` gives text, a picture or says binary, cuts a large file with `more`, and refuses a FIFO, a device and a path out of the worktree without waiting. `files.part` gives any file whole in parts of 4 MiB; a file that is written meanwhile begins anew, and one that is as the asker knows it costs no part. `files.find` gives at most 100 of the tracked and new files git does not ignore, a match in the name first, and walks a folder without git.
- **Verify:** integration; unit
- **Test:** `crates/zookeepr/tests/git_files.rs`; `crates/zookeepr/src/files/path.rs::tests`; `crates/zookeepr/src/files/rank.rs::tests`
- **Source:** DECISIONS "Files and changes"
- **Milestone:** M5

#### AC-GIT-28 · The line count of a status
- **Statement:** The dirty worktree selected in a focused window has `status.lines`: what `changes.list` against the last commit adds up to, staged and not staged together, new files counted within the bounds of that list. The status is published first. While a window is visible without the focus a refresh keeps the numbers and counts nothing. A clean worktree has no `lines` and runs no command for them. (The other worktrees: AC-GIT-34.) A window that selects the worktree while a refresh of it is under way gets the number all the same. A project whose count took more than 1.5 s keeps the number it got and is not counted again for a pause of 20 times as long (30 s to 10 min); one quick count ends it. Longer than 4 s is no count.
- **Verify:** e2e; unit
- **Test:** `crates/zookeepr/tests/cli_changes.rs::files_and_changes_of_the_callers_worktree`; `crates/zookeepr/tests/git_lines.rs`; `crates/zookeepr/src/ipc/server/git/lines.rs::tests`
- **Source:** DECISIONS "Files and changes" (user; agent, 2026-12-27)
- **Milestone:** M5

#### AC-GIT-34 · The line counts of the other worktrees
- **Statement:** While a window is focused the dirty worktrees that none has selected get `status.lines` too, of every project of the environment: after the refresh that found them dirty, and those without a number, or with one from before their last change, as soon as the window has the focus. One is counted at a time, each at most every 10 s, and git works for them at most a tenth of the time; what changed in the meantime is counted when its time comes. Without a focused window what waits is dropped and nothing is counted; while one is visible a refresh keeps the numbers. The pause of a slow project (AC-GIT-28) holds for them too.
- **Verify:** e2e; unit
- **Test:** `crates/zookeepr/tests/git_lines.rs::the_other_worktrees_are_counted_in_their_turn`; `crates/zookeepr/src/ipc/server/git/lines/others.rs::tests`; `crates/zookeepr/src/ipc/server/git/lines.rs::tests::a_number_from_before_a_change_is_counted_anew`
- **Source:** DECISIONS "The small things of the panel" (user, 2026-12-29)
- **Milestone:** M5

#### AC-GIT-29 · Lines of a file into the index and out
- **Statement:** `changes.stage` with a `part` moves the chosen changed lines of one file into the index, or out of it, by `git apply --cached` of a patch made from git's bytes of a fresh diff: CRLF, a missing final newline and bytes that are no UTF-8 stay as the file has them, a new, deleted or renamed file in part; they stand in the index where the view has them, also beside a last line whose newline changed; no file on disk changes. A diff that no longer fits the file is `conflict` with `stale_diff`; lines beside a difference the view left out (spacing, line endings), and binary files, links and submodules, are refused. `FileDiff.stamp` is absent where nothing can be taken alone.
- **Verify:** integration; unit
- **Test:** `crates/zookeepr/tests/git_parts.rs`; `crates/zookeepr/src/changes/part.rs::tests`
- **Source:** DECISIONS "Files and changes" (user: `+` and `−`, in a second step one block)
- **Milestone:** M5

#### AC-GIT-32 · What trips a list, a diff or a stage
- **Statement:** A name that begins with a quote or ends in CR, and a FIFO in a tracked file's place, fail nothing. A change of the final newline alone, or of the mode alone, is named (`Change.only`), the first shown and stageable. A file added with `git add -N` is listed once, unstaged. An unmerged file is neither staged nor unstaged. The temporary index of a new file lies in the git directory, and a stage whose fresh patch is of other contents than the diff was is `stale_diff`.
- **Verify:** integration; unit
- **Test:** `crates/zookeepr/tests/git_edges.rs`; `crates/zookeepr/src/changes/stage.rs::tests`
- **Source:** DECISIONS "Files and changes"; review of alpha 7
- **Milestone:** M5

#### AC-GIT-30 · Notes on a change
- **Statement:** The core keeps notes per worktree in `notes.json`: path, side, lines, their code, text and author. Listing finds the lines again by their text nearest to where they were, or says nothing (`at` absent) when they are gone. They survive a restart and go with their worktree; after each change the apps get the event `notes`. At most 200 per worktree (the oldest done gives way), text at most 4096 bytes, 50 lines of code of 500 characters.
- **Verify:** integration; unit
- **Test:** `crates/zookeepr/tests/cli_notes.rs`; `crates/zookeepr/src/notes/`
- **Source:** DECISIONS "Files and changes" (comments in both directions)
- **Milestone:** M5

#### AC-GIT-31 · The notes go into the agent
- **Statement:** `changes.send_notes` types the user's draft notes into an agent as one message, by file and line, with the quoted code in a fence it cannot close and without escape or control characters; a note is `sent` only once delivered. Several lines into a terminal without bracketed paste are refused (`prompt_unencodable`). An agent that asks something is refused (`target_blocked`); `when:"idle"` waits for the end of its turn, gives up after ten minutes and sends nothing then. One of a kind waits per terminal and worktree: another is `conflict`, and one sent `now` takes its place. `changes.explain` asks an agent the same way to leave notes with `zookeepr changes comment`.
- **Verify:** integration; unit
- **Test:** `crates/zookeepr/tests/cli_notes.rs::drafts_reach_the_agent_and_only_then_are_sent`; `crates/zookeepr/src/notes/message.rs::tests`
- **Source:** DECISIONS "Files and changes" (sending, "explain your changes")
- **Milestone:** M5

---

## WTREE — worktree create, reuse, remove, inertness

#### AC-WTREE-01 · Default create from a fresh `origin/<default>`
- **Statement:** The test first runs `push_upstream_commit()`, giving `origin/main` a new commit N that the clone has not fetched. `zookeepr worktree create feat/login --project app` then exits 0 with:
  - `created:true, branch_created:true, base:"origin/main", fetched:true, focused:false`;
  - `worktree:{path:"<tmp>/src/app.worktrees/feat-login", branch:"feat/login", main:false}`.

  Afterwards:
  - `git -C <path> rev-parse HEAD` == N.
  - `git rev-parse feat/login@{u}` fails, because the branch has no upstream.
  - The shim log has `fetch --quiet --no-tags origin main` with `-C <tmp>/src/app` before `worktree add --no-track -b feat/login`.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/worktree_create.rs::default_new_branch_from_fetched_origin_default`
- **Source:** D33, D33a; PLAN §Create flow, §Git command table G8/G10/G11; M2 exit
- **Milestone:** M2

#### AC-WTREE-02 · Fetch failure is best-effort
- **Statement:** The `origin` URL points to a missing path, so the fetch fails at once. `worktree create feat/off` still exits 0 with `fetched:false, base:"origin/main"`, and HEAD is the stale `origin/main`.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/worktree_create.rs::offline_fetch_still_creates`
- **Source:** D33 ("best-effort"); M2 exit ("works offline")
- **Milestone:** M2

#### AC-WTREE-03 · Fetch timeout
- **Statement:** With a fake runner and injected clock, a G10 that never returns is killed at the fixed 10 s (there is no setting for it). Creation then continues with `fetched:false`, and G11 starts no later than 10 s + 100 ms of virtual time after G10.
- **Verify:** unit
- **Test:** `crates/zookeepr/src/worktree/create.rs::tests::fetch_timeout_continues`
- **Source:** D33 ("fixed ~10 s timeout, no config keys")
- **Milestone:** M2

#### AC-WTREE-04 · When no fetch runs, and the base fallbacks
- **Statement:**
  - `--from v1.0` (a tag) creates with `base:"v1.0"`, HEAD at `v1.0^{commit}`, and no fetch in the shim log.
  - A repo with no `origin` remote runs no fetch and uses `base:"main"` (local default).
  - A repo with no `origin` and only a `trunk` branch uses `base:"trunk"` (R10).
  - An unborn repo (no commits) returns `git_failed` with `<name> has no commit yet. Commit once, then create the worktree.` and creates no directory and no branch.
  - `--from does-not-exist` returns `invalid_branch` and creates nothing.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/worktree_create.rs::base_resolution_without_fetch`
- **Source:** D33, D33a ("any ref selectable"); PLAN §Create flow step 4
- **Milestone:** M2

#### AC-WTREE-05 · Default-branch probe order
- **Statement:** G8 resolves the default base in this order:

  | Refs present | Default base |
  |---|---|
  | `origin/HEAD → origin/develop`, and `origin/main` | `origin/develop` |
  | No `origin/HEAD`; `origin/main` and `origin/master` | `origin/main` |
  | Only `origin/master` | `origin/master` |
  | Local `main` only | `main` |
  | Local `master` only | `master` |
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/worktree_create.rs::default_base_probe_order`
- **Source:** D33; PLAN §Git command table G8
- **Milestone:** M2

#### AC-WTREE-06 · Slug rules
- **Statement:** Slug function, given (input, env) → slug:

  | Input | Env | Slug |
  |---|---|---|
  | `feat/login` | any | `feat-login` |
  | `Über Fix!` (NFD input) | any | `Über-Fix` (NFC) |
  | `a  //  b` | any | `a-b` |
  | `.hidden.` | any | `hidden` |
  | `x..y` | any | `x.y` |
  | `日本語` | any | `日本語` |
  | `CON` | native Windows | `CON_` |
  | `con.txt` | native Windows | `con.txt_` |
  | `LPT9` | native Windows | `LPT9_` |
  | `trail. ` | native Windows | `trail` |
  | `CON` | linux / wsl | `CON` |
  | `///` | any | error `invalid_name` |
- **Verify:** unit
- **Test:** `crates/zookeepr-proto/src/slug.rs::tests::slug_table`
- **Source:** D33 (`<slug>`); PLAN §Create flow step 3; M2.P1
- **Milestone:** M2

#### AC-WTREE-07 · Invalid names, branches and flag combinations
- **Statement:**
  - `worktree create "///"` returns `invalid_name`.
  - `worktree create ok --branch <b>` with `b` ∈ {`bad..name`, `-x`, `x.lock`, `a b`, `a~b`} returns `invalid_branch`. For each, no directory, no branch and no `worktree add` appear in the shim log.
  - `--branch x --existing y` exits 2.
  - `--existing y --from z` exits 2 (R14).
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/worktree_create.rs::invalid_names_and_flag_combinations`
- **Source:** PLAN §Command table `worktree create`, §Git command table G9
- **Milestone:** M2

#### AC-WTREE-08 · Sibling location
- **Statement:**
  - By default the worktree path is `<repo-parent>/<repo>.worktrees/<slug>`, with no branch prefix.
  - On Windows, `C:\src\app` gives `C:\src\app.worktrees\feat-login`.
  - `core.settings` has no key that relocates worktrees: the sibling path is the only location.
- **Verify:** integration · secondary windows
- **Test:** `crates/zookeepr/tests/worktree_create.rs::sibling_location_only`
- **Source:** D33 (no override setting); PLAN §Create flow step 3
- **Milestone:** M2

#### AC-WTREE-09 · Path conflict creates nothing
- **Statement:** An unrelated directory already exists at `<tmp>/src/app.worktrees/feat-login`. `worktree create feat/login` returns `path_exists`. Afterwards `git branch --list feat/login` is empty, the directory's `tree_digest` is unchanged and `git worktree list` is unchanged.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/worktree_create.rs::path_exists_rolls_back_nothing_created`
- **Source:** PLAN §Create flow step 3 (`path_exists`)
- **Milestone:** M2

#### AC-WTREE-10 · Existing local branch
- **Statement:** Local branch `feat/x` exists and is not checked out, and no `branch.feat/x.base` is involved. `worktree create x --existing feat/x` returns `created:true, branch_created:false`, and HEAD equals the tip of `feat/x`. The shim log shows `worktree add <path> feat/x` with no `-b`, and no fetch. No `config` invocation appears in the shim log.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/worktree_create.rs::existing_local_branch`
- **Source:** D33a; PLAN §Git command table G11 (local)
- **Milestone:** M2

#### AC-WTREE-11 · Remote branch makes a tracking branch
- **Statement:**
  - `origin/topic` exists and there is no local `topic`. `worktree create topic --existing origin/topic` returns `branch_created:true`. Local `topic` exists with `topic@{u} == origin/topic`, and the shim log shows `worktree add --track -b topic <path> origin/topic`.
  - When a local `topic` already exists, the same command uses the local branch: `branch_created:false`, and its upstream is unchanged (R9).
  - `--existing origin/nope` returns `invalid_branch`.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/worktree_create.rs::remote_branch_creates_tracking_branch`
- **Source:** D33a ("`origin/x` checks out a tracking branch `x`")
- **Milestone:** M2

#### AC-WTREE-12 · New branch that already exists
- **Statement:** Local `feat/z` exists and is not checked out. `worktree create feat/z` (the new-branch default) returns `invalid_branch` with a `hint` containing `--existing feat/z` (R7). No directory is created, and the tip of `feat/z` is unchanged.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/worktree_create.rs::new_branch_name_taken`
- **Source:** D33a; PLAN §Create flow step 2
- **Milestone:** M2

#### AC-WTREE-13 · A branch checked out anywhere is reused
- **Statement:**
  - The test runs `git worktree add <tmp>/elsewhere/y feat/y`, outside `app.worktrees/`, so zookeepr does not know about it. `worktree create y --existing feat/y` returns `created:false, branch_created:false`, with `worktree.path == "<tmp>/elsewhere/y"`. That worktree now appears in `worktree list --project app`. No directory is created under `app.worktrees/`, and the shim log has no `fetch` or `worktree add` for this call.
  - Running `worktree create feat/login` a second time returns `created:false` with the same `id`.
  - `worktree create m --existing main`, while `main` is checked out in the main checkout, returns the main worktree (`main:true, created:false`).
- **Verify:** integration · secondary e2e (palette flow, `docs/ui/`)
- **Test:** `crates/zookeepr/tests/worktree_create.rs::reuse_checkout_anywhere`
- **Source:** D33a; D44 ("returns that worktree"); M2.P9; M2 exit
- **Milestone:** M2

#### AC-WTREE-14 · Concurrent creates
- **Statement:**
  - Two CLI processes run `worktree create feat/c --project app` at the same time. Exactly one returns `created:true` and the other `created:false`, both with the same `worktree.id`, and the shim log has exactly one `worktree add`.
  - Two parallel creates with different names in the same project both succeed, and their `worktree add` intervals in the shim log do not overlap.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/worktree_create.rs::concurrent_creates_serialized_and_idempotent`
- **Source:** PLAN §Create flow step 1 (project mutation lock); M2.P1 (idempotent; per-project mutex)
- **Milestone:** M2

#### AC-WTREE-15 · Create continues after the client disconnects
- **Statement:** `worktree.create` sends an `op` progress frame first. The test kills the CLI right after that frame, with `SHIM_GATE` holding `worktree add`, then releases the gate. The worktree is created. `op.result {op}` returns the final `{created:true,…}`. A second `worktree create` with the same name returns `created:false`, so there is no duplicate.
- **Verify:** e2e
- **Test:** `crates/zookeepr/tests/cli_worktree.rs::create_survives_client_disconnect`
- **Source:** PLAN §Requests (long operations), §Agent control CLI conventions (deadline 900 s); RS-F7
- **Milestone:** M2 (the `status` listing is AC-WTREE-31, M3)

#### AC-WTREE-16 · An agent requested at creation starts at once
- **Statement:** With a fake `claude` executable on PATH in the isolated home, `worktree create feat/a --agent claude --prompt "hi there"` returns a `t_…` `agent_terminal`. The terminal is running (`terminal list` shows `running:true`), its argv contains `hi there` as one element, and no pending, approval or setup state exists anywhere in the result or in `workspace.json`. Other cases:
  - **Reuse:** the same command on an existing checkout (`created:false`) also starts the agent in that worktree.
  - **Missing harness:** `--agent pi` with no `pi` on PATH returns `harness_not_found`, and no directory and no branch are created (R8).
  - **Focus:** without `--focus`, `focused:false` is returned and the attached test client receives no `focus_requested` event.
- **Verify:** e2e
- **Test:** `crates/zookeepr/tests/worktree_agent.rs::create_with_agent_starts_immediately`
- **Source:** D34 ("an agent requested at creation starts right away"), D33a, D44; PLAN §Create flow step 6; M3.A12; M3 exit
- **Milestone:** M3

#### AC-WTREE-17 · Repository files are inert
- **Statement:** The repo fixture contains these files, each of which would create `$SENTINEL_<name>` if executed or interpreted:
  - `.zookeepr.toml` (`setup = "touch …"`);
  - `orca.yaml`, `conductor.json`, `.envrc`, `.vscode/tasks.json`;
  - `package.json` with `postinstall`, `Makefile` with a default target, an executable `setup.sh`;
  - `.worktreeinclude` listing `.env`, with `.env` present (ignored) in the main checkout.

  No git hooks are configured.

  After `project add`, refresh, create from all three sources and remove (the `--agent` path is AC-WTREE-32, M3):
  - no sentinel exists;
  - `.env` is absent from every new worktree;
  - every process the daemon spawned has argv[0] ∈ {`git`, `sh` (the refresh script), the requested shell or harness};
  - a malformed `.zookeepr.toml` causes no error, warning or log line that mentions it.

  Hooks that the user's own git config enables are run by git itself and are outside this rule.
- **Verify:** integration · secondary security
- **Test:** `crates/zookeepr/tests/repo_inertness.rs::repository_files_never_executed_or_read`
- **Source:** D34 ("never runs commands from a repository"; no repo config file); ROADMAP dropped items (setup scripts)
- **Milestone:** M2

#### AC-WTREE-18 · Worktree variables in terminals
- **Statement:** Withdrawn (scope review): `ZOOKEEPR_ROOT_PATH`, `ZOOKEEPR_WORKTREE_PATH` and `ZOOKEEPR_WORKTREE_NAME` are cut; `worktree current` (AC-WTREE-29) answers the same question.
- **Verify:** —
- **Test:** —
- **Source:** DECISIONS §Scope review
- **Milestone:** —

#### AC-WTREE-19 · Removal guards
- **Statement:** Each case below fails with exit 1:

  | Target | Error | Refused even with `--force`? |
  |---|---|---|
  | The main checkout | `is_main_worktree` | — |
  | A worktree locked with `git worktree lock --reason usb` | `locked_worktree` | Yes |
  | The caller's own worktree, by `ZOOKEEPR_TERMINAL_ID` of a terminal in it | `caller_inside` | Yes |
  | The caller's own worktree, by cwd inside it with no terminal id | `caller_inside` | Yes |
  | A dirty worktree with 1 staged, 1 unstaged, 1 untracked and 1 conflicted file, without `--force` | `dirty_worktree`, `message` containing `1 staged`, `1 unstaged`, `1 untracked`, `1 conflicted` | — |
  | A worktree with an agent displaying `working` or `blocked`, in one of its tabs or in its folder from a tab that was moved to another worktree (`crates/zookeepr/tests/cli_worktree.rs::a_worktree_stays_while_an_agent_works_in_it_from_another_tab`), without `--force` (wire: `stop_busy`, checked after the rows above, so a dirty or locked refusal stops no agent; M3; also `worktree.hide` without `force`, consistency fix 2026-12-16) | `busy` | — |

  After every refusal:
  - the worktree's `tree_digest` is unchanged;
  - the branch is unchanged;
  - `.git/worktrees/<id>` is unchanged;
  - every terminal in that worktree is still running, because terminals are closed only after the guards pass.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/worktree_remove.rs::guards_refuse_without_side_effects`; the `busy` row: `crates/zookeepr/src/term/control.rs::removal_refuses_while_any_agent_is_working_or_blocked` and E2E-31
- **Source:** D35; PLAN §Remove flow step 1; M2 exit
- **Milestone:** M2

#### AC-WTREE-20 · Forced removal and ignored files
- **Statement:** A dirty worktree with `--force` is removed (`removed:true`), and G14 runs with `--force`. A worktree whose only extra files are ignored (`node_modules/` listed in `.gitignore`) is not dirty: it is removed without `--force`, and G14 runs without `--force`.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/worktree_remove.rs::force_and_ignored_only`
- **Source:** D35; PLAN §Git command table G12/G14
- **Milestone:** M2

#### AC-WTREE-21 · Terminals close before git removes
- **Statement:** The worktree has 2 terminals: a shell, and `zk-test-block --ignore-hup` (the blocking test helper, released by a pipe or signal; it replaces a `sleep N` loop and ignores SIGHUP). Removing it returns `terminals_closed` with both ids, and both tabs are gone from the wire `terminal.list` (the CLI `terminal list` is M3.C2). Both processes have exited before the shim logs `start_ns` for G14. A terminal in another worktree keeps running. In the unit test, with an injected clock, a terminal still alive after the bounded 10 s wait means the removal returns `timeout` and does **not** run G14 (`git worktree remove`). The worktree directory and its branch stay intact (`tree_digest` and `git branch --list` unchanged), and the shim log has no `worktree remove` line.
- **Verify:** integration · secondary unit
- **Test:** `crates/zookeepr/tests/worktree_remove.rs::closes_terminals_before_remove`; `crates/zookeepr/src/worktree/remove.rs::tests::exit_wait_timeout_skips_remove`
- **Source:** D35 ("Close the worktree's terminals and wait for them to exit"); PLAN §Remove flow step 3
- **Milestone:** M2

#### AC-WTREE-22 · Branch kept by default, with an unpushed warning
- **Statement:** Removing `feat/x`, which has 2 local commits on no remote, exits 0 with:
  - `removed:true, branch:"feat/x", branch_deleted:false`;
  - `warnings` holding one entry that contains `2` and `feat/x`.

  `git branch --list feat/x` still lists it at the same tip, and the shim log has no `branch` invocation.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/worktree_remove.rs::branch_kept_and_unpushed_warning`
- **Source:** D35 ("Keep the branch"); PLAN §Remove flow step 2
- **Milestone:** M2

#### AC-WTREE-23 · `--delete-branch` is always safe
- **Statement:** With `--delete-branch`:

  | Case | Result |
  |---|---|
  | Branch merged into `main` | `branch_deleted:true`; the shim log shows `branch -d feat/m`, never `-D` |
  | Branch not merged | Worktree removed, `branch_deleted:false, branch_kept_reason:"not_merged"`, exit 0, tip unchanged |
  | Linked worktree on the project's default branch | `branch_deleted:false, branch_kept_reason:"default_branch"`, no `branch` invocation (R11) |
  | Detached worktree | `branch:null, branch_deleted:false`, no `branch` invocation |
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/worktree_remove.rs::delete_branch_safe_d_only`
- **Source:** D35 ("unless `--delete-branch` (safe `-d`)"); PLAN §Git command table G15
- **Milestone:** M2

#### AC-WTREE-24 · Leftover directory is reported, not retried
- **Statement:** On Linux, with euid ≠ 0, the test puts a file in a subdirectory with mode 0555, so git cannot fully delete the worktree. Removal returns `removed:true, leftover_path:"<path>"`:
  - the shim log shows exactly one G14;
  - `git worktree list` no longer lists the path;
  - the leftover directory still exists 60 virtual seconds later, so zookeepr never deletes it.

  If git still lists the worktree after G14 fails, the result is `git_failed` with git's stderr. On Windows the same cases hold, with a process holding an unshared handle on a file inside the worktree.
- **Verify:** integration · secondary windows
- **Test:** `crates/zookeepr/tests/worktree_remove.rs::leftover_path_reported_once`
- **Source:** D35; PLAN §Remove flow step 5 ("no retry loop"); M5.X3 (busy dev server)
- **Milestone:** M2

#### AC-WTREE-25 · Nothing is cleaned up automatically
- **Statement:** The scripted session is:
  - project add;
  - 3 creates;
  - `rm -rf` of one worktree directory, which makes it prunable;
  - 10 virtual minutes of focused refreshes;
  - `core restart`;
  - project remove, then add again.

  Afterwards the shim log contains no `worktree prune`, `worktree remove`, `branch -d`, `branch -D` or `gc`. The prunable worktree is listed with `prunable` set, and `.git/worktrees/<id>` still exists. All branches still exist.
- **Verify:** e2e
- **Test:** `crates/zookeepr/tests/worktree_remove.rs::no_automatic_cleanup_ever`
- **Source:** D2, D35 ("Nothing is ever cleaned up automatically")
- **Milestone:** M2

#### AC-WTREE-26 · Explicit prune
- **Statement:** Withdrawn (scope review): `worktree prune` is cut; prunable worktrees are only listed as such.
- **Verify:** —
- **Test:** —
- **Source:** DECISIONS §Scope review
- **Milestone:** —

#### AC-WTREE-27 · Remove deadline covers the bounded work
- **Statement:** A fake runner and injected clock simulate removal phases of 30 s (dirty check), 10 s (terminal exit), 600 s (G14, its hard timeout) and 10 s (branch). The CLI waits through all of them and returns the result: no `timeout` before 760 s. G14 itself can never run past its 600 s hard timeout, so the timeout subcase injects an extra delay after the phases complete (a fake runner stall after G14 returns, before the branch phase) that pushes the total beyond 760 s. The CLI then exits 1 with `timeout` and a `hint` containing the `op_…` id. The daemon still finishes, and `op.result` returns `removed:true`.
- **Verify:** unit · secondary e2e
- **Test:** `crates/zookeepr/src/cli/deadline.rs::tests::worktree_remove_deadline_760s`
- **Source:** PLAN §Agent control CLI conventions (deadlines); RS-F7; M2.P6
- **Milestone:** M2

#### AC-WTREE-28 · Worktree selectors
- **Statement:** `worktree remove` and `worktree rename` resolve the same worktree from each of these selectors:
  - its `w_` id;
  - `app/feat-login` (slug);
  - `app/feat/login` (branch);
  - its absolute path;
  - a path relative to the caller's cwd;
  - `current` from inside one of its terminals.

  A branch no listing has told yet (the core just started) makes git list the project once, not once per request.

  An unknown selector returns `worktree_not_found`. A `<project>/<x>` that matches one worktree's slug and another's branch returns `ambiguous`, with both ids in `hint`.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/cli_worktree.rs::selector_forms`
- **Source:** PLAN §Agent control CLI conventions (selectors), §Error codes
- **Milestone:** M2

#### AC-WTREE-29 · `worktree current`
- **Statement:** From a terminal in `feat-login`, `worktree current` returns that worktree. From a plain shell, with no `ZOOKEEPR_TERMINAL_ID` and cwd `<path>/src`, it returns the same worktree, resolved from the cwd. From cwd `<tmp>` it returns `not_in_worktree`.
- **Verify:** integration
- **Test:** `crates/zookeepr/tests/cli_worktree.rs::worktree_current_by_terminal_and_cwd`
- **Source:** PLAN §Command table `worktree current`, §Git command table G2
- **Milestone:** M2

#### AC-WTREE-31 · `status` lists a create op that outlived its client
- **Statement:** Continuing AC-WTREE-15 after the CLI was killed and the gate released, `zookeepr status` lists the op with `state:"done"`.
- **Verify:** e2e
- **Test:** `crates/zookeepr/tests/cli_worktree.rs::create_survives_client_disconnect`
- **Source:** PLAN §Requests (long operations); M3.C1
- **Milestone:** M3

#### AC-WTREE-32 · Repository files stay inert on the agent path
- **Statement:** With the AC-WTREE-17 repo fixture and a fake `claude` on PATH, `worktree create feat/a --agent claude --prompt "hi"` creates no sentinel, copies no `.env`, and spawns only `git`, the shell and the fake harness (argv[0] check as in AC-WTREE-17). A malformed `.zookeepr.toml` still produces no log line that mentions it.
- **Verify:** integration · secondary security
- **Test:** `crates/zookeepr/tests/repo_inertness.rs::agent_path_repository_files_inert`
- **Source:** D34; M3.A12
- **Milestone:** M3

#### AC-WTREE-33 · Remove from list hides without touching git
- **Statement:** `worktree.hide {id}` on a linked worktree sets `hidden:true` in `workspace.json` (absent when false; no schema bump: an older document reads as all listed), forgets its terminal records and ends their programs, and emits the project and the worktree; the folder, the git worktree and the branch are unchanged, and `worktree list` still shows it with `hidden: true`. The main checkout is refused with `is_main_worktree`. A git listing keeps it hidden. `worktree.hide {id, hidden:false}`, or a `worktree create` that reuses its checkout (`created:false`), lists it again without touching its terminals.
- **Verify:** unit · e2e
- **Test:** `crates/zookeepr/src/model/worktrees_tests.rs::hiding_keeps_the_worktree_and_forgets_its_terminals`, `::the_main_checkout_is_never_hidden`; `crates/zookeepr-testkit/tests/kit_app_driver.rs::remove_from_list_hides_until_picked_again`
- **Source:** user 2026-12-15 (DECISIONS §User decisions); D35
- **Milestone:** M2

#### AC-WTREE-30 · Windows and WSL matrix
- **Statement:** On a release candidate, create, refresh and remove with a busy dev server (`npx http-server` running in the worktree's terminal) each succeed for:
  - a repo on `C:`;
  - a repo on WSL ext4;
  - a repo on WSL `/mnt/c`;
  - a repo whose path contains spaces and `Ä 東京`.

  No console window appears. The removal reports `terminals_closed` with the dev-server terminal, and it reports either `removed:true` or `leftover_path`, never a hang.
- **Verify:** manual (M5.X3 checklist, one row per repo location)
- **Test:** `docs/checklists/release-evidence.md` M5.X3 "Windows/WSL worktree matrix"
- **Source:** D32, D33, D35; M5.X3
- **Milestone:** M5

---

## Coverage

| Decision | AC IDs | Not testable here / notes |
|---|---|---|
| D31 | PROJ-05, 07, 09, 11–30, 33; GIT-07, 10; WTREE-13 | "Renaming happens in a small modal", the icon/colour picker, colour tinting and row contents are UI → `docs/ui/`. |
| D32 | GIT-01–09, 11, 13, 17, 19–21, 24; PROJ-32 | — |
| "Files and changes in a sidebar" (core) | GIT-22–32 | The sidebar itself is UI → `docs/ui/`; the CLI is in `agents-cli.md`. |
| D33 | WTREE-01–09, 30; GIT-10 | "same as VS Code's default" is informational and has no criterion. |
| D33a | WTREE-01, 04, 10–14, 16 | Palette source chooser is UI → `docs/ui/`. |
| D34 | WTREE-16, 17; GIT-18 | Git hooks enabled by the user's own git config run inside git. They are out of scope, as stated in WTREE-17. |
| D35 | WTREE-19–25, 27; PROJ-09; GIT-18 | — |
| D36 | GIT-12, 14, 15, 16, 17 | The "unfocused → nothing" row is made testable through R5. |
| D37 | PROJ-01–04, 34 | The distro list, `docker-desktop*` filtering and never-boot discovery → `terminal-wsl.md` (WSL area). |
| D9 (snapshot part) | PROJ-33, 34, 35 | File naming and atomicity → `core.md` (PERSIST). |
| D44 (project/worktree/group verbs) | PROJ-01–23, 27–31; WTREE-01–16, 19–25, 27–29 (WTREE-18 and 26 withdrawn) | Envelope, exit codes 2/3 and op-id mechanics → `agents-cli.md` (CLI). |

Every decision in scope has at least one automated criterion. None was left untestable. Rules R2–R11 and R13–R15 fill gaps in PLAN (R1 and R12 are withdrawn).

**Status class:** every criterion resolves to `pass`, `fail`, `human-pending` (manual rows such as PROJ-31, GIT-19, GIT-21 and WTREE-30, which need recorded human evidence before their release gate) or `advisory`. Criteria stay binary. AC-PROJ-10 is M3 (status store) and AC-WTREE-31–32 are M3 splits of AC-WTREE-15 and AC-WTREE-17.

## Test files

| File | ACs | Created by |
|---|---|---|
| `crates/zookeepr-testkit/src/repo.rs` (fixtures, `tree_digest`) | all integration ACs | M1.X7 (folder, with M1.D11), extended in M2.G6 |
| `crates/zookeepr-testkit/src/bin/git-shim.rs` (shim binary, Unix and Windows) | GIT-01–06, 11, 16, 18–20; WTREE-01, 07, 10–14, 17, 19–25; PROJ-02, 09, 32 | M2.G6 |
| `crates/zookeepr/tests/projects_folder.rs` | PROJ-01, 02, 04 | M1.C2 (01, 04), M2.G2 (02) |
| `crates/zookeepr/tests/projects_git.rs` | PROJ-03, 05, 07, 08, 09, 10, 30, 31 | M2.G2, M2.P7 (PROJ-10: M3.A1) |
| `crates/zookeepr/tests/project_metadata.rs` | PROJ-11, 13, 14, 17–25 | M2.P8 |
| `crates/zookeepr/tests/project_order.rs` | PROJ-27, 28 | M2.D1, M2.U1 |
| `crates/zookeepr/src/workspace/{names,ids,persist}.rs` (unit `tests` modules) | PROJ-12, 26, 29 | M2.D1, M2.P8 |
| `crates/zookeepr-proto/tests/model_serde.rs` | PROJ-15, 16 | M2.P8 |
| `crates/zookeepr-app/tests/env_snapshot.rs` | PROJ-33, 34, 35 | M2.D2 |
| `crates/zookeepr-app/tests/unc_routing.rs` | PROJ-32 | M2.P7 (on M1.W5 helpers) |
| `crates/zookeepr/tests/git_runner.rs` | GIT-01, 03, 04, 05, 06 | M1.D10 (03), M2.G4 |
| `crates/zookeepr/src/git/{version,run,refresh}.rs` (unit `tests` modules) | GIT-06, 12, 13, 14, 15 | M2.G4, M2.G5 |
| `crates/zookeepr/tests/git_porcelain.rs` + `tests/fixtures/git/` | GIT-07, 08, 09 | M2.G1 |
| `crates/zookeepr/tests/git_status.rs` | GIT-02, 10, 11, 16 | M2.G4, M2.G6 |
| `crates/zookeepr/tests/git_changes.rs`, `crates/zookeepr/tests/git_files.rs`, `crates/zookeepr/src/{changes,files}/` (unit `tests` modules) | GIT-22–27 | Alpha 7 |
| `crates/zookeepr/tests/cli_changes.rs`, `crates/zookeepr/src/ipc/server/git/lines.rs` (unit) | GIT-28 | Alpha 7 |
| `crates/zookeepr/tests/git_parts.rs`, `crates/zookeepr/src/changes/part.rs` (unit) | GIT-29 | Alpha 7 |
| `crates/zookeepr/tests/git_edges.rs` | GIT-32 | Alpha 7 |
| `crates/zookeepr/tests/cli_notes.rs`, `crates/zookeepr/src/notes/` (unit `tests` modules) | GIT-30, 31 | Alpha 7 |
| `crates/zookeepr/tests/git_refresh_e2e.rs` | GIT-14, 15, 18 | M2.G5 |
| `crates/zookeepr/tests/no_fs_watchers.rs` + `deny.toml` `[bans]` | GIT-17 | M2.G5; bans in M0.B7 |
| `crates/zookeepr/tests/git_windows.rs` (windows-2025 only) | PROJ-06; GIT-11, 19, 20 | M2.G4, M2.P7 |
| `crates/zookeepr/src/worktree/{slug,create,remove}.rs` (unit `tests` modules); `zk-test-block` helper (`crates/zookeepr-testkit/src/bin/zk-test-block.rs`) | WTREE-03, 06, 21 | M2.P1, M2.P6 |
| `crates/zookeepr/tests/worktree_create.rs` | WTREE-01, 02, 04, 05, 07–14 | M2.P1, M2.P9 |
| `crates/zookeepr/tests/worktree_remove.rs` | WTREE-19–25 | M2.P6 |
| `crates/zookeepr/tests/cli_worktree.rs` | WTREE-15, 28, 29, 31 | M2.C1 (WTREE-31: M3.C1) |
| `crates/zookeepr/src/cli/deadline.rs` (unit `tests` module) | WTREE-27 | M2.P6 (on M1.C1 deadlines) |
| `crates/zookeepr/tests/repo_inertness.rs` | WTREE-17, 32 | M2.P1 (17); M3.A12 (32) |
| `crates/zookeepr/tests/worktree_agent.rs` | WTREE-16 | M3.A12 |
| `docs/checklists/release-evidence.md` (manual rows; created by M5) | PROJ-31 (M5.X4), GIT-19 (secondary), GIT-21, WTREE-30 (M5.X3) | M5.X3, M5.X4 |
