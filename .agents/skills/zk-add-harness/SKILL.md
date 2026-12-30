---
name: zk-add-harness
description: >-
  Add or retire a coding-agent harness (an `agent spawn` program such as Claude Code, Codex, omp, Pi, OpenCode or Copilot): its one
  entry in the core, its one row in the app, its session hook, the fake that tests it, what to check against the real
  program, and how support ends without leaving anything on a user's machine. Use when adding, removing or changing
  support for a harness, or when the `harness-names` test-policy rule fails because code needs a fact about one.
---

# Add or retire a harness

Everything about a harness is its `Spec` (`crates/zookeepr/src/agent/harness.rs`). Code elsewhere asks for a fact and
never names a harness; a new question is a new `Spec` field answered for every harness. How the app shows it is its row in
`crates/zookeepr-app/src/vm/tabs/harness.rs`. To end support, go to "Retire a harness".

## 1. Check the real program first

Use a throwaway `HOME`, never the user's harness config. Record the answers and their source in
`docs/research/agents.md`.

- The `app` value of its OSC 7501 reports, and the first version that sends them.
- Does it say `done` at the end of a turn, or only `idle` (`reports_done`)?
- New session: can zookeepr choose the id, and with which flag? Is `--` the end of options? Does a prompt that equals a
  subcommand still run the subcommand? Is a leading `@` a file reference?
- Resume by id, by session file, and "continue the latest". Never a permission-bypass flag.
- Quit before the first message, then resume that id. If it fails, where is the transcript that is missing?
- Does it run a shared daemon that keeps the first terminal's environment?
- Session hook or extension: the file, the variables that move it, any trust step, what it sends.
- Image paste: paste the path of a PNG. Does it attach the file?
- Updates: the updater's arguments, whether it can ask a question, and where it reads the newest version, per kind of
  install (npm, native) and channel. Read its source or docs; never run a real updater. An answer over 256 KiB or behind
  a redirect does not work.
- What `--version` prints: the first `x.y.z` in it is the version.
- Windows: a real `.exe`, or an npm `.cmd` shim around a node entry point or an `.exe`?
- Two major versions under one name (OpenCode): one entry, as long as the arguments are the same. `min_versions` has one
  per major, and `updates.source` sees the installed version.

## 2. The table entry

1. `crates/zookeepr/src/agent/harness/<name>.rs`: a `SPEC`, copied from the closest harness, and its `mod tests` with
   what is true of this one alone. The compiler asks for every field. The module doc says how it takes an image, with the
   source.
   `updates` is the published source its own updater uses (fixed HTTPS address, text or one JSON field), the settings
   file that names its channel, and the updater's arguments. `None`: no version check and no update.
2. In `agent/harness.rs`: `mod <name>;` and one row in `table!` (the chooser order).

That is enough for launch, status, `agent list`, resume, versions and updates (`agent update`), the CLI's accepted values and the app (neutral icon, the
`Spec`'s name, in the new-tab chooser).

## 3. Only where the program needs it

- A session hook in a new config dir: a field in `hooks::Roots`, resolved in `hooks::roots`, its variable in
  `hooks::CONFIG_VARS`. A new way to install one: a `Hook` variant and its arms in `hooks::sys` (install, remove,
  inspect). The setup (`agent/setup.rs`) then has it by itself. The hook input
  read by `agent/report.rs` is the Claude Code and Codex `SessionStart` JSON; the extension asset
  `crates/zookeepr/assets/hooks/zookeepr-session.ts` uses the omp and Pi extension API, `zookeepr-session.tui.js` is a
  plugin of OpenCode's interface. `agent/hooks/ext_run_tests.rs` runs both in node and bun.
- `session_id`: `Launch` where zookeepr chooses the id, `ResumeCommand` where it is read from the OSC 7577
  `resume <uuid>` command (`resume::program::codex_thread`; another form needs its own parser), `Hook` where only the
  session hook tells it. With `Hook` a tab without the setup comes back as `unrecorded` says.
- `prompt`: `operand_prompt` (`-- <prompt>`), or an option of its own as one word (`--prompt=<prompt>`).
- `--settings` (`statusline`) and `--no-daemon` (`shared_daemon`, `[agents] codex_no_daemon`) reuse Claude Code's and
  Codex's settings.

## 4. Test it with the fake

- Teach the fake how it reads its argv: `invocation`, `min_version` and `npm_entry` in
  `crates/zookeepr-testkit/src/fake_harness.rs`; its hook in `fake_hooks.rs`.
- By themselves: `crates/zookeepr/tests/agent_seam.rs` and `agent_update.rs` are the whole path for a test-only extra harness
  (launch, status, list, image path, resume, update), and `agent_retired.rs` retires each one of the table in turn.
- What only this one does against a real core goes into a file of its own, as `tests/agent_opencode.rs`. With a hook, add its
  row to `resume_typed.rs`; with a composer, its recording to `user_line/agents.rs`.
- The tests of all harnesses (`agent/harness_tests.rs`, setup, hooks) go over the table and name none. One that needs some
  harness takes `supported()`, `Harness::Test` (retired in unit tests) or a `Mark` of its own.

## 5. The app (presentation only)

For its own mark and quick launch: `crates/zookeepr-app/assets/icons/<key>.svg` and one row in `vm/tabs/harness.rs`, at its
place in the core's order. The icon, the action, its title, its chord and its place on the settings page come from the row;
`just test-policy` compares it with the core's entry. The mark, name, title and chord are values of
`docs/ui/ui-spec.toml` (`[icons]`, `harness_names`, `quick_launch_actions`, `[keys]`), so they need a `docs/DECISIONS.md`
entry. The mark's licence goes into `about.hbs` (`just notices`).

## 6. Also name it

`crates/zookeepr/src/skill/GUIDE.md` and `SKILL.md`, `changes/<name>.md`. A usage rail entry is
separate work (`usage/`, a usage provider).

## Retire a harness

The user decides that support ends (`docs/DECISIONS.md`). It takes two releases, so that nothing stays behind and a user can
go back.

First release:

1. `retired: true` in its `Spec`. It is not offered, started or resumed; a core's start takes its hook out where the user had
   set it up, and the Agents page and its old tabs say that zookeepr no longer supports it. Records stay as they are.
2. Take its row and its svg (unless a usage provider has it too) out of the app, and its values out of `docs/ui/ui-spec.toml`.
3. Take it out of the texts of step 6, `README.md`, `site/` and `about.hbs`. One line in `changes/`.
4. Delete the tests that only it has: `rg -i <key> crates docs/acceptance docs/ui`. A golden goes only with the user's word.

A later release:

1. Move its key, name, `hook` (with the function that names its folder) and `skill` into a row of
   `crates/zookeepr/src/agent/harness/gone.rs`. The row never goes: a user may come from any release.
2. Delete `<name>.rs`, its `mod` line and its row in `table!`, then its arms in the testkit's `fake_harness.rs`, `fake_hooks.rs`
   and `fake.rs` and its fixtures.
3. Keep what its row in `gone.rs` needs: its folder in `hooks::Roots` with its variables, and its way to install (`Hook`), even
   when no other harness uses them.

## Checks

`just test-unit zookeepr`, `just test-unit zookeepr-app`, `just test-int agent`, `just test-policy`,
`just win-check`, `just no-test-hooks`.

Last, the real program end to end: spawn with a prompt, watch its status, paste an image, lose the terminal and see it
resume, and type it into a shell tab to check the hook. A dev instance finds it in the real home only with
`ZOOKEEPR_ALLOW_REAL_HOME=1` (`docs/dogfooding.md`), which also installs its hooks in the user's real config: the
user decides and runs that.
