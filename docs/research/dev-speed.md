# Development speed (2026-12-25)

What compiling and testing cost, what others do in Rust, and what each finding of alpha 6 would have needed. The rules are
in `DECISIONS.md` "Development speed".

## Where the time went

Seconds on the user's PC (24 threads, other agents building beside it), one function added to one file. "Before" is alpha 6.

| After one edit | Linux before | Linux now | Windows before | Windows now |
|---|---|---|---|---|
| Compile everything a hand-off ran, app logic | 256 | 32 | at least 127 | 26 |
| the same, core | 243 | 27 | | 43 |
| the same, protocol | 291 | 37 | | 46 |
| `just test-affected`, tests included: app / core or protocol | | 75 to 94 / 146 to 222 | | |
| Everything from nothing, compile only | 585 | 104 (new slot) | 597 | 222 |
| Size of `target/` | 28 GB | 12 GB | 31 GB | 8 GB |

"Before" is the sum of the recipes' builds (unit, e2e-build, int, e2e, UI, UI units, clippy, `vm-boundary`, `win-check`), each
with its own features and profile; "now" is the one build. Most of the difference:

- `CI=true` in the coding agents' shells. Cargo then turns incremental compilation off ("In environments with `CI` set, the
  default is `false`", [cargo configuration](https://doc.rust-lang.org/cargo/reference/config.html#buildincremental)).
- Up to six builds of our own crates per round, one per set of features. One set, `--workspace --all-features`, needs neither
  [hakari](https://docs.rs/cargo-hakari/latest/cargo_hakari/about/index.html) nor cargo's `feature-unification` (unstable).
- Debug information: line tables only halve the link time and the size of the binaries.
- sccache's server died with the agent's command that started it. It is a user service now; a new slot gets 98 % of its
  dependencies from it.

CI, one push of alpha 6's pull request: 41 minutes. 15 mutation shards of 22 to 35 minutes, and every job compiled all 600 crates:
rust-cache's key hashed our own manifests, so a new `[[test]]` missed it, and on a miss it drops what is older than a week.

## Measured and not taken

- **mold, Wild**: `cli_contract` links in 204 ms with rust-lld, 151 with mold, 114 with Wild; the app in 461, 313, 264. One to
  two seconds per round of 100 links.
- **Fewer test binaries** ([matklad](https://matklad.github.io/2021/02/27/delete-cargo-integration-tests.html)): all of them
  compile in half a minute after an edit.
- **Choosing by module** (the first version, 24 to 52 s): it missed the test of 6 of 15 fixes, with "every UI change runs these
  five modules" already in it. By crate it misses none, and the map went from 24 rules to one distinction.
- **A shared target directory**: cargo takes one worktree's crate for another's and runs the wrong code
  ([DocSpring](https://docspring.com/blog/posts/rust-git-worktrees-shared-cargo-build/)).
- **Cranelift**: needs nightly. **`opt-level = 1` for our crates**: 277 s instead of 83 s for a rebuild, to save 6 s of UI tests.

## What others do

- **Zed** ([run_tests.yml](https://github.com/zed-industries/zed/blob/main/.github/workflows/run_tests.yml)): a job
  `orchestrate` maps changed files to crates and runs nextest with `rdeps(…)`; everything on `main` and when the toolchain changes.
- **uv** ([plan.yml](https://github.com/astral-sh/uv/blob/main/.github/workflows/plan.yml)) and **ruff**
  ([ci.yaml](https://github.com/astral-sh/ruff/blob/main/.github/workflows/ci.yaml)): a first job decides from the changed paths and
  labels; ruff runs the rest on `main` whatever changed.
- **nextest**: [filtersets](https://nexte.st/docs/filtersets/reference/) for the selection,
  [archives](https://nexte.st/docs/ci-features/archiving/) to build once and run elsewhere.
- **cargo-mutants**: [`--in-diff`](https://mutants.rs/pr-diff.html) on pull requests, the whole tree
  [on a schedule](https://mutants.rs/ci.html).

## Alpha 6's findings

None was found by the mutation gate or by an existing test: reviewers ran the programs. Each has a test now, and
`ci/affected.py --selftest` holds that a change to the code runs it. "Review" means that no test finds that kind.

| Finding | Found by now |
|---|---|
| Keys went nowhere after `⋯` or "Try again" | UI `key_focus`, `lost_focus` (run with every UI change) |
| A tab moved by a command was not shown moved | UI `app_asks` |
| The running alpha 5 app called a renamed update command | integration `app_update` |
| "Check now" cut in a narrow window | UI `narrow`, `settings` |
| The dialog that removes a server said programs go on that end | unit tests of `vm/server_remove.rs`, journey 38 |
| Two computers on one server: tab, notifications, stop, removal | journey 41 |
| Removal left a linked folder; a script cut short did half its work | integration `ssh_scripts` |
| An IPv6 address or a port written the wrong way for ssh | unit tests of `vm/ssh_args.rs` |
| A changed address taken for the same server | unit tests of `conn/env.rs`, journey 40 |
| A full disk at the start of a core was not named | unit tests of `ipc/launch/policy.rs` |
| Merge markers in a document | `ci/merge-markers.sh`, at each commit |
| Wrong sentences in the documents and the app | Review |

## Windows, for the user to decide

Nothing here is set by a recipe. A [Dev Drive](https://learn.microsoft.com/en-us/windows/dev-drive/) for `C:\dev`, or a Defender
exclusion for it (`Add-MpPreference -ExclusionPath C:\dev`, as administrator), takes the virus scan out of every link; not
measured here. `C:` was 97 % full: the old build failed once for want of a paging file.
