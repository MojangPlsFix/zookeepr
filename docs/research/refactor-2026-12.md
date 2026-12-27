# What to refactor, and when (2026-12-25)

> Research input, not authoritative. [`../DECISIONS.md`](../DECISIONS.md) wins.

The question (user, 2026-12-25): where does the code make new ideas slow or risky, and what of it is cheap enough to plan in?
Next are the web app (QR sign-in, no cloud), then Windows machines as servers. Read at `56cd342f` (alpha 6). N1 to N6 are done in alpha 7.

**Short answer: no big refactoring is due.** Unused code, copied code and dependencies are not a problem here. What costs time is
merging the documents, and what is risky is that the app handles the cores' news in two places, with and without a window. That
second path has a bug today (N1). For the web app the most useful part, the GPUI-free client, exists and type-checks for the browser.

## The table

Cost: XS = a few lines, S = one small slice, M = one slice with its own review, L = several slices.

| # | Change | Cost | Gain |
|---|---|---|---|
| **Do now** | | | |
| N1 | One handling of a lost connection, with or without a window | S | Fixes a bug: in the tray, a stopped WSL distro is started again |
| N2 | Documents that merge by themselves | XS | Two files are in 60 of 331 file conflicts since 2026-12-20 |
| N3 | One record per environment instead of four parallel lists | S | Base for W1; one place to add a field |
| N4 | The 11 method names and 12 parameter types that app and core each spell out go to `zookeepr-proto` | S | The browser would be the third copy |
| N5 | Delete what only tests call; correct the roadmap's "Several clients at once" | XS | About 300 lines; the web plan starts from what exists |
| N6 | Stop updating `PLAN.md` | XS | 65 of 283 product commits edit it, and DECISIONS wins anyway |
| **Do with the web app** | | | |
| W1 | Move the session's rules out of `ui/root` into `conn/` | M to L | Browser and desktop share them, if the web client is Rust |
| W2 | Let one app hold several connections to one core, one as a viewer | S | Without it a browser closes the desktop's connection |
| W3 | The core's last places that mean one app | S | Git state stays fresh for both; a phone does not change colours or settings |
| W4 | One list of what a signed-in device may ask | M | Security; the core has no such limit for an app |
| W5 | The removal lists know the web app's files | XS | A device's key does not outlive an uninstall |
| W6 | One frame for the app's dialogs; colours for CSS from `ui-spec.toml` | S | The QR dialog would be the eighth copy |
| W7 | Split the four busiest files at the 32 KB limit, before the web slices start | S | No slice has to split and build at once |
| **Leave** | Log and state-file twins, installers, Linux and Windows PTY, `RootView`, DECISIONS as many files, dependencies, test harness | | Reasons below |

**Order:** N1 first, since it is a bug (also a candidate for alpha 6). N2 before the next parallel wave. N3, N4 and N5 in any order, N3 and N4
not beside a slice that edits `ui/root` or `conn/env`. When alpha 7 is merged and no slice is open: W7, then W2 and W3 (they need no
browser), W4 with the gateway, W1 only after the spike that decides what the web client is written in.

## How it was measured

- *Commits*: author date from 2026-12-20, without merges: 500, of which 283 touch product source.
- *Conflicts*: all 211 merges since then done again with `git merge-tree`: **78 had conflicts**, 331 files in all. 29 of the 78 only in
  documents, 45 also in Rust. Conflicts of rebases and cherry-picks are not in it.
- *Copies*: equal runs of six or more lines between two files, whitespace and comments ignored.
- *Unused code*: every `pub` name that product code names once, by a text search, so names used by a macro or shared by two items are missed.
- *The browser*: `cargo check --target wasm32-unknown-unknown` in a scratch copy. That proves types, not that it runs.

## Do now

### N1. One handling of a lost connection

- **Evidence.** `RootView::apply` (`ui/root/session.rs`) handles 43 kinds of `Update`. `apply_headless` (`ui/root/tray_life.rs`) is a second
  version for the tray with 16 and `_ => {}` for the rest, so the compiler says nothing when a new one is missing. 25 of the 32
  commits to `tray_life.rs` also changed `session.rs`; 10 changed `apply_headless` itself.
- **The bug.** With a window, a lost WSL connection first asks whether the distro still runs (`after_loss`). In the tray it goes straight to
  `schedule_retry`, and a retry runs `wsl.exe -d <distro>`, which starts it. So after `wsl --terminate` or `wsl --shutdown` with the window
  closed, zookeepr starts the distro again, against D37. Measured with a test in a scratch copy, a stand-in for `wsl.exe` and
  "it does not run" as the answer, 60 s of virtual time: **1 attempt with a window, 5 in the tray.** Not run on a real Windows PC.
  Alpha 5 has the same code. The tray path also never tries a server's other address (`wake_twins`).
- **Change.** The tray calls `after_loss` too. Its question goes through `AppConfig::distro_query`, as `connect_shown` does, so a test can
  answer it on Linux. Then the arms that are equal move into one function that both call, and the tray lists what it ignores by name.
- **Cost.** `tray_life.rs`, `session.rs`, `links.rs`, `quit_stop.rs`. Risk: medium, it is the reconnect. Test: the scratch test as a UI case
  (window, tray), the tray and `two_apps` suites, E2E-22 on Windows.
- **Gain.** The bug, and every later event is a decision for both cases. A gateway that works while the window is closed needs this.

### N2. Documents that merge by themselves

- **Evidence.** `docs/DECISIONS.md` conflicted in 35 merges, `docs/testing/E2E.md` in 25; the next file has 9. `CHANGELOG.md` had the same
  problem until `changes/` and `merge=union`.
- **DECISIONS.** Two branches append a section at the same place. Done again with `merge=union`, all 35 merge; 25 give the committed text but
  for blank lines or the order of sections. In the other 10 the merger had edited too, or both sides changed one row and union keeps both.
- **E2E.md.** 15 of the 25 include §7.1, four totals that `just e2e-coverage` computes itself and then compares with the typed ones.
- **Change.** `merge=union` for `DECISIONS.md` and for the two module lists `vm/mod.rs` and `tests/ui/main.rs` (6 conflicts each; a wrong result
  does not compile). `ci/merge-markers.sh` also refuses two rows with the same `| D<n> |`. §7.1 and its rule go; the script prints the totals.
  Not for `ROADMAP.md`, the acceptance files or `ui-spec.toml`: there union kept both versions of a changed line in most or all cases.
- **Cost.** `.gitattributes`, two scripts with their self-tests, one row in `RULES.md`. Risk: low.
- **Gain.** 14 of the 78 merges had conflicts in those two files alone; many more get shorter.
- **Not needed now**: deriving the lists of §7.2 and §7.3 from the tests. 12 merges conflicted there, but they are also a check.

### N3. One record per environment

- **Evidence.** `Session` in `ui/root.rs` holds `envs`, `retry`, `linked` and `stale`, four lists that must keep the same length and index. They are
  used by index in 12 files, filled in two places (`start_session`, `add_env`).
- **Change.** `linked` and `stale` become fields of `EnvConn`, `retry` a map by index: one list is left, without touching 200 uses of it.
- **Cost.** A few places in `ui/root`, mechanical, the compiler finds them. Risk: low, but it conflicts with any open slice there. Test: the UI
  suite's `root_wiring`, `env_switch`, `conn`, `servers`.
- **Gain.** The next state per environment is one field. W1 moves this record.

### N4. The protocol's names in one place

- **Evidence.** 11 method names (`events.subscribe`, `project.*`, `worktree.*`, `terminal.update`, `fs.complete`) are constants in the app's
  `conn/env.rs` and again in the core (`core/dispatch.rs`, `dispatch/workspace.rs`, `term_update.rs`, `fs_complete.rs`). `worktree.create` is in
  `zookeepr-proto` and still twice more. The core's 12 parameter types for them are private to it; the app writes them as `json!`.
- **Change.** Names and types move to `zookeepr-proto`, and app and core import them. The JSON stays the same.
- **Cost.** `proto/src/{worktree,terminal,msg}.rs`, the four core files, `conn/env.rs`, `conn/env/projects.rs`. Risk: low. Test: `fast_envelope` with
  one example for each type, the dispatch tests, `int_protocol`.
- **Gain.** A misspelled field does not compile. The browser and the device's list (W4) read the same names.

### N5. Dead code and a stale roadmap item

- **Evidence.** 8 `pub` names have no use at all, 6 of them key bits in `vt/src/input.rs`; the others are `front_pid` and `holds_update_first`. About 56
  more are used by tests alone, 300 lines: `parse_list_verbose`, `apply_verbose`, `fmt_countdown`, `memory_usage`, `can_zoom_in`, `rollup`
  and small getters. A test's own switches (`set_test_*`) are not counted.
- **Change.** Delete the unused ones, and those whose test proves only themselves; a getter that shows a real state to a test stays. This is
  the open item "Clean up the tests". Look at each name first, since the search is by text.
- **Roadmap.** "Several clients at once" says that events go to one app and a second size owner detaches the first. Since alpha 6 notifications
  go to every app, a tab counts as seen in any, and the app that lost a terminal says so and can take it back. What is left is W2 and
  W3. The rate limit of notifications is still each app's own, which is right for two screens.
- **Cost.** XS. Risk: low. Test: the unit tier of the four crates.

### N6. `PLAN.md` ends

- **Evidence.** 154 of 283 product commits edit documents, 3.8 files on average: DECISIONS 114, acceptance 88, PLAN 65. PLAN has 229 KB, and
  `AGENTS.md` says that DECISIONS wins over it.
- **Change.** A line at its top: written before the code, no longer kept up. `AGENTS.md` names DECISIONS and the code instead.
- **Cost.** Two files. Risk: what stands only in PLAN gets old, and about 300 lines in the code cite one of its sections.

## Do with the web app
**What exists.** `vm/` and `conn/` are 33,000 lines without GPUI, `ui/` is mostly drawing: 11 % of its function lines name no GPUI
type, and those are small. `zookeepr-proto` type-checks for `wasm32-unknown-unknown` as it is. So does `zookeepr-app --no-default-features`
with one line more in the build script of `ghostty-vt-sys`, which refuses the target. Not shown: that it runs there, how big it is, and
that libghostty-vt builds for it. A client in TypeScript would use none of this but the protocol. **A short spike decides that first**, since W1
depends on it.

### W1. The session's rules out of `ui/root`

- **Evidence.** `ui/root` has 12,300 lines, 88 of the 184 app commits touch it. Some of it is no drawing: `batch.rs` decides that a terminal belongs
  to one environment and which of two addresses of a server stays, `links.rs` when to reconnect, `status.rs` counts.
- **Change.** The record of N3, the selected environment, `Batch` and the reconnect rules move to `conn/`, which returns what changed and when to
  ask again; `ui/root` keeps timers and views. Only what the browser really calls.
- **Cost.** `batch.rs`, `links.rs`, parts of `envs.rs`, `session.rs` and `tray_life.rs`. Risk: high, every connection runs through it. Test: the UI suite
  and the WSL and SSH journeys; the moved rules get unit tests without a window.
- **Not needed** when the browser shows one environment at a time or is not written in Rust.

### W2. Several connections, one a viewer

- **Evidence.** `Wire::hello_app` makes the id from the process and the environment, and the core closes the older connection with the same id. A gateway
  in the app's process would end the desktop's link. `EnvConn::attach` always sends `owner: true`, which takes the terminal from the desktop.
- **Change.** The id takes the device as well; the attach says whether it owns the size. The core needs nothing: it already gives an app with
  `owner: false` the output and takes its input, at the desktop's size. "Show it here" on the phone takes the size as a second PC does.
- **Cost.** `conn/mod.rs`, `conn/env.rs`, `vm/attach_plan.rs`. Risk: low. Test: `resize_owner` and `two_apps` with a viewer that types.
- **Watch out.** The id comes from Rust's `RandomState`, which has fixed keys on this browser target [from memory, check]. The gateway gives it.

### W3. The core's last places for one app

- **Evidence.** `ipc/server/git.rs::view_changed` refreshes only the project of the app that had the focus last (`Hub::app_view`). `core.settings` and
  `display.set` are kept as the last app sent them, and `EnvConn` sends `display.set` on every connection.
- **Change.** The refresh looks at the views of all apps, as notifications do. The web client sends neither message; `EnvConn` gets the display as an
  option, as it has the settings.
- **Cost.** `ipc/server/git.rs`, `git/refresh.rs`, `conn/env.rs`. Risk: low. Test: two apps on two projects, both refreshed.

### W4. What a device may ask

- **Evidence.** The core answers 67 methods. Which role may call one is checked in single places (`usage`, `errors`, `report`, `app.view`); everything
  else is open to any app, `core.stop` included. A new role is no way out: an older core refuses a role it does not know.
- **Change.** The gateway passes a named list of methods and refuses the rest, the names from N4. A new method is refused until somebody adds it.
- **Cost.** New code in the gateway and a chapter in `docs/security.md`. Risk: high, a browser with terminal input is a shell. Test: every method
  of the table is either in the list or refused, and a device whose access was taken back is cut off at once.

### W5. The removal lists

- **Evidence.** What an uninstall may delete is a list of file names in four places: one text in `ssh-remove.sh`, `install.sh` and `install.ps1`, which a test
  keeps equal, and `$OwnNames` in `install.ps1`, which nothing compares. A name that is missing stays on the disk. In this PC's Linux
  folders none is missing from the first list; the second was not tried on a Windows folder.
- **Change.** A test that starts a real core and app, and compares every name in their home with both lists. The file with the devices' keys is the first
  case it must catch.
- **Cost.** One test beside `ssh_scripts.rs`, one in `install_ps1.Tests.ps1`. Risk: none for the user.

### W6. Dialog frame and colours

- **Evidence.** Seven views draw the same dimmed background, and the dialogs among them the same box (`ask_dialog`, `close_confirm`,
  `edit_modal`, `server_dialog`, `errors`, `skills`, `palette`); the first two share 44 lines. `theme.rs` repeats the colours of `ui-spec.toml`.
- **Change.** One function for background and place, used by the QR dialog and the four real dialogs. The web page's CSS variables are made from
  `ui-spec.toml` by a script with a check, as `just icons-check` does.
- **Cost.** Five files in `ui/`, one script. Risk: low, the pixel tests see a difference.

### W7. The four busy files at the limit

- **Evidence.** 39 of 1,184 Rust files are over 31,000 bytes. That is seldom a problem: one of the 500 commits says it split a file for its size. Four
  are full, busy and in the web app's way: `conn/env.rs` (33 commits), `conn/env/incoming.rs` (29), `ipc/conn.rs` (25), `ui/window.rs` (24).
- **Change.** Moves only: the `Update` and `Pending` types out of `env.rs`; the replies out of `incoming.rs`; `perform` and what it calls (480 of 772
  lines) out of `ipc/conn.rs`; the file system, the login entry and `AppConfig` out of `window.rs`.
- **Cost.** S each. Risk: none for behaviour, but every open branch conflicts, so only between two waves.

## Leave

| What | Evidence | Why |
|---|---|---|
| `log.rs` and `applog.rs` | 91 equal lines, the biggest copy in the product | 3 commits each, never together; one home needs a crate with I/O (D14) |
| State files: `store/` and `vm/ui_state.rs` | Same steps written twice, the rules already in `proto/statefile.rs` | 9 and 16 commits, 2 together. Again when a third program writes state files |
| Linux and Windows PTY | 90 equal lines | Same shape, other system calls; 5 commits together |
| `install.sh` and `install.ps1` | 12 of 14 commits to the first also changed the second | They run where no zookeepr is yet. Windows servers bring more PowerShell: decide after that spike |
| Servers are Linux | `/bin/sh` scripts, 355 lines, behind `Before::Server` | One place already. No abstraction before the Windows spike |
| `RootView` as one type | 569 functions in 43 files | A cut through all of it is a rewrite; N1, N3 and W1 take the parts that hurt |
| DECISIONS as one file per decision | 276 KB, 54 places name a section by its title | Union (N2) takes the conflicts away |
| A new wire method | 21 to 62 source files in the 8 commits that added one | Most of it is the feature. N4 removes the double part |
| Dialogs and commands | `zookeepr env` calls the dialogs' own functions | Already one way |
| Dependencies | Every one is used, most with their reason in `Cargo.toml` | None that a few lines replace is worth it: `hmac` is used once, but on tokens |
| Test harness | 273 pairs of test files share runs, 2,920 lines | Worst in the product's own server set up five times (`DaemonInfo { … }` in `tests/`); merge them when that type next changes |
| CI, mutation tests, build time, number of test programs | | Slice s1 measures and changes them; `.cargo/mutants.toml` and `ci/mutants-scope.toml` list the same globs |
