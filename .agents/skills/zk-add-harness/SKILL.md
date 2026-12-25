---
name: zk-add-harness
description: >-
  Add a coding-agent harness to zookeepr (a new `agent spawn` program beside Claude Code, Codex, omp, Pi and OpenCode): the
  harness table entry, its session hook, the fake that tests it, its app icon, and what to check against the real
  program. Use when adding, removing or changing support for a harness, or when the `harness-names` test-policy rule
  fails because code needs a fact about one.
---

# Add a harness

Everything about a harness is its `Spec` (`crates/zookeepr/src/agent/harness.rs`). Code elsewhere asks for a fact and
never names a harness; a new question is a new `Spec` field answered for every harness.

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

1. `crates/zookeepr/src/agent/harness/<name>.rs`: a `SPEC`, copied from the closest harness. The compiler asks for every
   field. The module doc says how it takes an image, with the source.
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
- `crates/zookeepr/tests/agent_update.rs` is the same for its version and update; add the real one's sources to
  `agent/update/tests.rs`.
- `crates/zookeepr/tests/agent_seam.rs` is the whole path for a test-only fifth harness (launch, status, list, image
  path, resume). Add the real one's argv to `tests/agent_launch.rs`, `resume_e2e.rs` and, with a hook,
  `resume_typed.rs`, and its rows to the unit tests in `agent/harness_tests.rs` (they pin the real table).

## 5. The app (presentation only)

For its own icon and quick launch: a variant in `vm/tabs.rs` with its arms in `vm/tabs/harness.rs`, the glyph in
`icons.rs`, the action in `ui/actions.rs` and `vm/keymap.rs`. The icon and name are `ui-spec` values, so they need a
`docs/DECISIONS.md` entry.

## 6. Also name it

`crates/zookeepr/src/skill/GUIDE.md` and `SKILL.md`, `docs/PLAN.md` §Harness table, `CHANGELOG.md`. A usage rail entry is
separate work (`usage/`, a usage provider).

## Checks

`just test-unit zookeepr`, `just test-unit zookeepr-app`, `just test-int agent`, `just test-policy`,
`just win-check`, `just no-test-hooks`.

Last, the real program end to end: spawn with a prompt, watch its status, paste an image, lose the terminal and see it
resume, and type it into a shell tab to check the hook. A dev instance finds it in the real home only with
`ZOOKEEPR_ALLOW_REAL_HOME=1` (`docs/dogfooding.md`), which also installs its hooks in the user's real config: the
user decides and runs that.
