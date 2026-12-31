# zookeepr UI fixtures

Status: planning, 2026-12-14. These are the deterministic fixtures behind every scenario id used in `ACCEPTANCE.md` and `TEST-PLAN.md`.
The sample data is copied from the current mockups:
- `docs/mockups/layout-c3.html`: `TREE`, `AGENTS`, `USAGE`, `ICONS`, `COLORS`, `GLYPH_HITS`, `work()`, `claudeScreen()`;
- `docs/mockups/flows-v3.html`: `panel()`, `app()`, `termClaude`, `termCodex` and the palette frames.

Where the two mockups disagree, each scenario uses its own mockup's data (base `base-c3` or `base-f3`). §0 lists the conflicts the user must settle.

**How the implementation uses this file.**
- Transcribe §2–§4 into `crates/zookeepr-app/tests/ui/fixtures/{base-c3,base-f3,base-empty}.toml`, `scenarios/<id>.toml` and `screens/*.vt`.
- `harness/fixture.rs` loads them into `FakeCore` (one per environment), the temp `ZOOKEEPR_HOME` (`ui.json`, `config.toml`, `envs/*.json`) and `FakePlatformServices`.
- A scenario file is the base plus a delta plus steps. Test code never builds fixture data inline.

**Defaults for every scenario unless its row says otherwise.**
- Clock: `2026-12-13T14:32:00`, local offset `+00:00` (Sunday).
- Window: 1280×800 logical px, scale 1.0, visible and focused, custom titlebar (caption buttons drawn).
- Scheduler: `SEED=0`.
- Input mode: keyboard, mouse outside the window.
- Fonts: embedded only.
- Chords come from `ui-spec.toml [keys]`. Steps below name the **action** (`palette.open`); the harness looks up its chord.

---

## 0. Mockup conflicts (fixtures keep each mockup's data; the AC/ui-spec decides the rendering)

| # | c3 (layout-c3.html) | f3 (flows-v3.html) | Rule in DECISIONS/PLAN | Fixture handling |
|---|---|---|---|---|
| C1 | panel 264 px | panel 220 px | D26 [user]: resizable, default 220, 180–400, persisted | Default width comes from `ui-spec metrics.panel.width`; only `s-panel-resize` changes it (by dragging), never a fixture value |
| C2 | rail 45 px including its 1 px border | rail 44 px including border | D26 "44 px" | `metrics.rail_width` |
| C3 | Ubuntu rail icon U+F17C | U+F31B | none | Env icon comes from `ui-spec [icons]` by distro; fixtures store only `distro = "Ubuntu"` |
| C4 | idle glyph U+EBB5 | U+EABC | Resolved: D27 [user] thin circle U+EBB5 | `ui-spec status.idle.glyph` |
| C5 | Attention shows only the blocked ui-mockups, although zookeepr/main is `done` (unseen) | Attention lists blocked ui-mockups **and** done zookeepr | Resolved (user): Attention lists blocked and done-unseen agents (D39, M3.U2) | `base-c3` keeps `t_zk_codex` done and **unseen**, so c3-main renders **Attention 2**. c3's single-row drawing is superseded |
| C6 | Agents order: ui-mockups, Login rework, herdr-app, zookeepr, dotfiles | zookeepr, ui-mockups, Login rework, herdr-app, dotfiles, then mc-modpack (Windows) last | M3.U1: stable order env → project → worktree → tab | Fixture data is unchanged; the expected order is computed by the M3.U1 rule (env order = rail order: Windows, Ubuntu, Arch) |
| C7 | Section headers carry counts ("Projects 3") | Projects has no count | R9: count is a plain muted number | AC decides |
| C8 | Projects and groups have icons and colours | No project or group icons | R8: default icon is the muted folder | `base-f3` has no icon or colour set, so the app draws the default folder |
| C9 | Panel head has the hide-panel tool (U+EBF3) | No tool | R9: header actions on hover/focus | AC decides |
| C10 | Terminal line height 18 px | 18 px | Resolved (user, 2026-12-14): the font's natural line height, 17 px at 13 px (`ui-spec metrics.terminal`) | Terminal content in goldens follows the app's cell metrics |
| C11 | Login rework path (tooltip) derived as `~/src/zookeepr.worktrees/login` | `~/src/zookeepr-login` | D33a (worktree outside `<repo>.worktrees/`) | Both bases use `~/src/zookeepr-login` |
| C12 | — | f3-empty: "No projects added." + "Add project…" in the panel, empty centre | Resolved (user, 2026-12-14): f3's version; PLAN §States now matches | Fixture follows f3; copy comes from `ui-spec [copy]` |
| C13 | Filter icon U+EAF1 | Search icon U+EA6D | — | `ui-spec [icons]` |
| C14 | Mockup frames have a 1 px `--line` border (`.window`/`.frame`) | same | not part of the app | Mockup PNGs are reference only; goldens are app renders |
| C15 | Rail usage percentage below 80 % is `muted` | `fg` | Resolved (user): `muted` below 80 % | `ui-spec type.roles.rail_usage_value` |
| C16 | — | — | PLAN §States banner and notice wording ("… · Enter to start", "⚠ core disconnected — reconnecting", …) | Strings quoted in §7 are PLAN's originals, kept only so reviewers can identify the state. The normalized sentence-case copy in ACCEPTANCE §State copy and `ui-spec [copy]` (approved by the user) is what the tests assert |

---

## 1. Fixture file format

```toml
# tests/ui/fixtures/scenarios/<id>.toml
id = "c3-filter"
base = "base-c3"                        # base-c3 | base-f3 | base-empty | none (synthetic scenes) | another scenario id
mockup = "docs/mockups/png/c3-filter.png"  # omitted for s-* scenarios
available = "M2"                        # copied from ACCEPTANCE §Scenarios `Avail.`; `just ui-coverage` checks they agree

[window]
size = [1280, 800]
scale = 1.0
focused = true
visible = true
minimized = false
titlebar = "custom"                     # custom | ssd

[clock]
now = "2026-12-13T14:32:00+00:00"

[app]                                   # overrides of base [app]
panel_visible = true
files = "changes"                       # the sidebar is open on this side: files | changes

# ordered model edits applied to the base before connect (set / insert / remove by id)
[[delta]]
op = "set"
id = "t_zk_codex"
fields = { seen = false }

# ordered inputs after the first frame: action | keys | type | click | hover | wheel | core | advance | dispatch
[[step]]
action = "panel.search"

[[step]]
type = "log"

# documentation for reviewers; the asserts live in the AC tests
[expect]
focus = "panel.filter.input"
overlay = "none"
focus_ids = []                          # walk scenarios list the ids the walk must visit (TEST-PLAN §3.6)
```

`harness/fixture.rs` refuses a scenario file without `available`. Synthetic scenes (`base = "none"`) and the `s4-*` stubs carry it too.

Step kinds:
- `{ action = "palette.open" }` presses the chord bound to that action.
- `{ keys = "down" }` presses a literal non-chord key (arrows, enter, escape, tab, backspace, ctrl-a).
- `{ type = "log" }` types text.
- `{ click = "<ui-id>" }` and `{ hover = "<ui-id>" }` act at the element's centre. `{ wheel = "<ui-id>", lines = -20 }` scrolls by whole lines (negative = back).
- `{ core = "<env>", event = { … } }` makes FakeCore emit an event.
- `{ advance = "1s" }` moves the FakeClock and the TestDispatcher.
- `{ dispatch = "<app-action-id>", target = "<id>" }` invokes an app action directly. Use it only for actions whose UI entry point the scenario doesn't test.
- `{ drag = "<ui-id>", dx = 240, dy = 0 }` presses at the element's centre, moves by (dx, dy) logical px and releases.
- `{ dblclick = "<ui-id>" }` double-clicks at the element's centre.
- `{ window = [1280, 480] }` resizes the test window to that logical size.
- `{ restart = true }` drops the app root and rebuilds it from the same temp `ZOOKEEPR_HOME` (persisted `ui.json` included), with FakeCore still running.
- `{ capture = "<label>" }` records a `Shot` at this point (multi-capture scenarios); without it the scenario captures once, after the last step.
- `{ chooser = "<path>" }` makes the fake platform file chooser return that fixture path on its next open.
- A step may carry `expect_focus = "<ui-id>"`; walk scenarios use it to list the expected focus after that step.

---

## 2. `base-c3` (layout-c3.html)

```toml
[meta]
source = "docs/mockups/layout-c3.html"

[clock]
now = "2026-12-13T14:32:00+00:00"

[app]                          # ui.json + config.toml in the temp ZOOKEEPR_HOME
env_order = ["native", "wsl:Ubuntu", "wsl:Arch"]
selected_env = "wsl:Ubuntu"
selected = { "wsl:Ubuntu" = { project = "p_zookeepr", worktree = "w_ui_mockups", tab = "t_update_ui_plan" }, "native" = { project = "p_mc_modpack", worktree = "w_mc_main", tab = "t_mc_pwsh" } }
panel_visible = true
focus = "term"                 # the terminal of the active tab has focus
reduce_motion = false          # config [ui] reduce_motion
os_reduce_motion = false       # FakePlatformServices
ui_zoom = 1.0                  # UI zoom factor (1.0 = 100 %)
show = "zookeepr"
hidden_envs = []                 # config.toml [environments] hidden (AC-RAIL-22)
last_harness = "claude"
taskbar_theme = "dark"

# ---------- environments ----------
[[env]]
id = "native"
name = "Windows"
kind = "native"
state = "connected"
proto = "current"
persistence = "durable"
conpty = "bundled"

[[env]]
id = "wsl:Ubuntu"
name = "WSL · Ubuntu"
kind = "wsl"
distro = "Ubuntu"
state = "connected"
proto = "current"
persistence = "durable"
harnesses_on_path = ["claude", "codex", "omp", "pi"]   # FakeCore reports these as `harnesses` in welcome and core.status

[[env]]
id = "wsl:Arch"
name = "WSL · Arch"
kind = "wsl"
distro = "Arch"
state = "stopped"              # never connects; drawn from envs/wsl-<hash8>.json

# ---------- WSL · Ubuntu (tree order as drawn) ----------
[[project]]
env = "wsl:Ubuntu"
id = "p_zookeepr"
name = "zookeepr"
path = "~/src/zookeepr"
kind = "git"
default_branch = "main"
icon = "owl"
color = "clay"
open = true
order = ["w_zk_main", "w_ui_mockups", "w_fix_pty", "w_login", "g_experiments"]

[[worktree]]
id = "w_zk_main"
project = "p_zookeepr"
name = "main"
branch = "main"
path = "~/src/zookeepr"
main = true
git = { dirty = false, ahead = 0, behind = 0 }

[[worktree]]
id = "w_ui_mockups"
project = "p_zookeepr"
name = "ui-mockups"
branch = "ui-mockups"
path = "~/src/zookeepr.worktrees/ui-mockups"
base = "main"
git = { dirty = true, ahead = 2, behind = 1 }      # "* ↑2 ↓1"

[[worktree]]
id = "w_fix_pty"
project = "p_zookeepr"
name = "fix-pty"
branch = "fix-pty"
path = "~/src/zookeepr.worktrees/fix-pty"
base = "main"
git = { dirty = false, ahead = 0, behind = 1 }     # "↓1"; no tabs

[[worktree]]
id = "w_login"
project = "p_zookeepr"
name = "Login rework"
alias = true
branch = "feat/login"
path = "~/src/zookeepr-login"
base = "main"
git = { dirty = true, ahead = 2, behind = 0 }      # "* ↑2"

[[group]]
id = "g_experiments"
project = "p_zookeepr"
name = "Experiments"
icon = "flask"
color = "teal"
open = true
order = ["w_pty_spike", "w_log_replay"]

[[worktree]]
id = "w_pty_spike"
project = "p_zookeepr"
group = "g_experiments"
name = "pty-spike"
branch = "pty-spike"
path = "~/src/zookeepr.worktrees/pty-spike"
base = "main"
git = { dirty = false, ahead = 0, behind = 0 }

[[worktree]]
id = "w_log_replay"
project = "p_zookeepr"
group = "g_experiments"
name = "log-replay"
branch = "log-replay"
path = "~/src/zookeepr.worktrees/log-replay"
base = "main"
git = { dirty = false, ahead = 4, behind = 0 }     # "↑4"

[[project]]
env = "wsl:Ubuntu"
id = "p_herdr_app"
name = "herdr-app"
path = "~/src/herdr-app"
kind = "git"
default_branch = "main"
icon = "horse"
color = "slate"
open = true
order = ["w_herdr_main", "w_scrollback_log"]

[[worktree]]
id = "w_herdr_main"
project = "p_herdr_app"
name = "main"
branch = "main"
path = "~/src/herdr-app"
main = true
git = { dirty = false, ahead = 0, behind = 3 }     # "↓3"

[[worktree]]
id = "w_scrollback_log"
project = "p_herdr_app"
name = "scrollback-log"
branch = "scrollback-log"
path = "~/src/herdr-app.worktrees/scrollback-log"
base = "main"
git = { dirty = true, ahead = 0, behind = 0 }      # "*"

[[project]]
env = "wsl:Ubuntu"
id = "p_dotfiles"
name = "dotfiles"
path = "~/dotfiles"
kind = "git"
default_branch = "main"
open = false                                       # no icon, no colour → default folder, muted
order = ["w_dot_main"]

[[worktree]]
id = "w_dot_main"
project = "p_dotfiles"
name = "main"
branch = "main"
path = "~/dotfiles"
main = true
git = { dirty = false, ahead = 0, behind = 0 }

# ---------- tabs (terminals); `since` = last status change; tab order = array order per worktree ----------
[[tab]]
id = "t_update_ui_plan"
worktree = "w_ui_mockups"
kind = "agent"
harness = "claude"
title = "Update UI plan"
status = "blocked"
since = "2026-12-13T14:30:00+00:00"
msg = "Allow edit to docs/PLAN.md?"
seen = false
screen = "c3-claude"
active = true

[[tab]]
id = "t_zsh"
worktree = "w_ui_mockups"
kind = "shell"
harness = "shell"
title = "zsh"
screen = "shell-ui-mockups"

[[tab]]
id = "t_nvim"
worktree = "w_ui_mockups"
kind = "shell"
harness = "shell"
title = "nvim"
foreground_child = "nvim"
screen = "shell-ui-mockups"

[[tab]]
id = "t_login_codex"
worktree = "w_login"
kind = "agent"
harness = "codex"
title = "codex"
status = "working"
since = "2026-12-13T14:21:00+00:00"
msg = "Updating the token refresh path"
screen = "f3-codex"
active = true

[[tab]]
id = "t_herdr_omp"
worktree = "w_herdr_main"
kind = "agent"
harness = "omp"
title = "omp"
status = "working"
since = "2026-12-13T14:28:00+00:00"
msg = "Reading src/layout/tree.rs"
screen = "blank"
active = true

[[tab]]
id = "t_zk_codex"
worktree = "w_zk_main"
kind = "agent"
harness = "codex"
title = "codex"
status = "done"
since = "2026-12-13T13:54:00+00:00"
msg = "Tests pass, ready for review"
seen = false
screen = "blank"
active = true   # see C5

[[tab]]
id = "t_dot_pi"
worktree = "w_dot_main"
kind = "agent"
harness = "pi"
title = "pi"
status = "idle"
since = "2026-12-13T12:32:00+00:00"
screen = "blank"
active = true

# ---------- Windows (native): present so cross-environment views have data; no agents ----------
[[project]]
env = "native"
id = "p_mc_modpack"
name = "mc-modpack"
path = 'C:\Users\nokafor\src\mc-modpack'
kind = "git"
default_branch = "main"
open = true
order = ["w_mc_main"]

[[worktree]]
id = "w_mc_main"
project = "p_mc_modpack"
name = "main"
branch = "main"
path = 'C:\Users\nokafor\src\mc-modpack'
main = true
git = { dirty = false, ahead = 0, behind = 0 }

[[tab]]
id = "t_mc_pwsh"
worktree = "w_mc_main"
kind = "shell"
harness = "shell"
title = "pwsh"
screen = "blank"
active = true

# ---------- WSL · Arch cached snapshot (envs/wsl-<hash8>.json; stopped) ----------
[[project]]
env = "wsl:Arch"
id = "p_pkgbuilds"
name = "pkgbuilds"
path = "~/pkgbuilds"
kind = "git"
default_branch = "main"
open = true
order = ["w_pkg_main"]

[[worktree]]
id = "w_pkg_main"
project = "p_pkgbuilds"
name = "main"
branch = "main"
path = "~/pkgbuilds"
main = true

[[tab]]
id = "t_pkg_claude"
worktree = "w_pkg_main"
kind = "agent"
harness = "claude"
title = "Bump zig to 0.17.1"
status = "idle"
since = "2026-12-12T22:05:00+00:00"
screen = "blank"
active = true

# ---------- usage readings (token-free, per environment; fetched 3m ago) ----------
[[usage]]
env = "wsl:Ubuntu"
provider = "claude"
account = "you@example.com"
fetched_at = "2026-12-13T14:29:00+00:00"
windows = [
  { key = "five_hour",     label = "5-hour",          used_pct = 42, resets_at = "2026-12-13T16:45:00+00:00" },  # "resets in 2h 13m"
  { key = "weekly",        label = "Weekly",          used_pct = 18, resets_at = "2026-12-17T09:00:00+00:00" },  # "resets Thu 09:00"
  { key = "weekly_sonnet", label = "Weekly · Sonnet", used_pct = 31, resets_at = "2026-12-17T09:00:00+00:00" },
]

[[usage]]
env = "wsl:Ubuntu"
provider = "codex"
account = "you@example.com"
fetched_at = "2026-12-13T14:29:00+00:00"
windows = [
  { key = "five_hour", label = "5-hour", used_pct = 82, resets_at = "2026-12-13T15:10:00+00:00" },  # "resets in 38m"
  { key = "weekly",    label = "Weekly", used_pct = 47, resets_at = "2026-12-14T14:20:00+00:00" },  # "resets Mon 14:20"
]

[[usage]]
env = "wsl:Ubuntu"
provider = "copilot"
account = "mojangplsfix"
fetched_at = "2026-12-13T14:29:00+00:00"
windows = [
  { key = "premium", label = "Premium requests", used_pct = 93, resets_at = "2027-01-01T00:00:00+00:00" },  # "resets Jan 1"
]

[[usage]]
env = "native"
provider = "claude"
account = "you@example.com"
fetched_at = "2026-12-13T14:20:00+00:00"
windows = [
  { key = "five_hour", label = "5-hour", used_pct = 12, resets_at = "2026-12-13T18:02:00+00:00" },
  { key = "weekly",    label = "Weekly", used_pct = 18, resets_at = "2026-12-17T09:00:00+00:00" },
]
```

**Derived values the c3 frames show** (for reviewers; the asserts live in ACs):
- Title `(1) zookeepr` (1 blocked agent).
- Rail:
  - Windows `muted`; WSL · Ubuntu selected with badge `1` in `blocked`; WSL · Arch `faint`.
  - Bottom: usage Claude `42%` (`muted`), Codex `82%` (`blocked`), Copilot `93%` (`error`), Open config.
  - Rail tooltips: "Claude: 5-hour 42% · weekly 18%", "Codex: 5-hour 82% · weekly 47%", "Copilot: premium requests 93%", "Open config", "WSL · Arch (stopped)".
- Panel head "WSL · Ubuntu"; the search row "Search everything" (the mockup drew the project filter there).
- Attention 2 (C5): the blocked row ui-mockups · Claude Code · `2m` · "Allow edit to docs/PLAN.md?", then the done-unseen row zookeepr · Codex · `38m` · "Tests pass, ready for review".
- Projects tree, in order:
  1. zookeepr (owl, clay)
  2. main [done]
  3. ui-mockups [blocked] `* ↑2 ↓1` (selected)
  4. fix-pty `↓1`
  5. Login rework [working] `feat/login` `* ↑2`
  6. Experiments (flask, teal)
  7. pty-spike
  8. log-replay `↑4`
  9. herdr-app (horse, slate)
  10. main [working] `↓3`
  11. scrollback-log `*`
  12. dotfiles (folder, collapsed)
- Agents (time since `since`): ui-mockups blocked claude `2m`; Login rework working codex `11m`; herdr-app working omp `4m`; zookeepr done codex `38m`; dotfiles idle pi `2h`. Labels: a main worktree shows its project's name. Order: see C6.
- Tab strip:
  - `Update UI plan` (claude icon, blocked glyph, `×`, active)
  - `zsh`
  - `nvim`
  - `+`
  - caption buttons minimize / maximize / close.
- Terminal: screen `c3-claude` (§3).
- Age format inferred from the mockups: `<1h → Nm`, `<24h → Nh`, `<7d → Nd`, else `Nw`.
- Reset format inferred: `in Hh Mm` / `in Mm` under 12 h; `Ddd HH:MM` under 7 days; `Mmm d` otherwise. `ui-spec [copy]`/AC is authoritative.

### Edit-modal catalogue data (c3 edit scenarios)

- **Curated icons**, in grid order (name, codepoint), from `ICONS`:
  - owl f03d2, horse f15bf, cat f011b, dog f0a43, penguin f0ec0, turtle f0cd7, rabbit f0907, elephant f07c6, snake f150e, bee f0fa1;
  - butterfly f1589, duck f01e5, fish f023a, jellyfish f0f01, kangaroo f1558, spider f11ea, bird f15c6, unicorn f15c2, koala f173f, panda f03da;
  - pig f0401, cow f019a, sheep f0cc6, dolphin f18b4, shark f18ba, bat f0b5f, ladybug f082d, snail f1677, rodent f1327, seal f047a;
  - folder f0256, code f0169, flask f0096, globe f01e7, terminal f018d, rocket f14df, package f03d7, book f14f7, database f1632, server f048b;
  - cloud f0163, home f06a1, heart f02d5, star f04d2, lightbulb f0336, key f030b, palette f0e0c, briefcase f0814;
  - then `Custom…`.

  The canonical list is `ui-spec [icons]`.
- **Swatches:** none, clay `#be8874`, sand `#b69d7c`, olive `#9fa578`, sage `#84a484`, teal `#76a7a7`, slate `#8696bb`, iris `#9992bf`, rose `#b889a1`, Custom.
- **Glyph search for "rust"**, expected hits in order (Symbols Nerd Font 3.5.1 names):
  1. `dev-rust` e7a8
  2. `seti-rust` e68b
  3. `md-language_rust` f1617
  4. `cod-workspace_trusted` ebc1
  5. `cod-workspace_untrusted` ebc2

  Then the action "Choose image…".
- **Custom colour `#7fb4ca`:** HSV ≈ (197.6°, 0.371, 0.792). In the 200×120 SV square the ring sits at (74.2, 25.0); on the 200 px hue strip the bar sits at x = 109.8.

---

## 3. Terminal screens (`fixtures/screens/*.vt`)

Each screen is a VT byte stream that FakeCore sends inside `PAINT_BEGIN … PAINT_END`. It is generated once from the text below by `harness/fixture.rs::build_screen` and checked in.
- Every screen hides the cursor (`CSI ? 25 l`).
- Default fg is the theme `fg`.
- Style keys:
  - `dim` = SGR `38;2;138;138;138`
  - `hi` = SGR `38;2;240;240;240`
  - `strong` = SGR `1;38;2;240;240;240`
  - `red` / `green` / `blue` / `cyan` / `magenta` = SGR `31` / `32` / `34` / `36` / `35`, mapped through the terminal palette `zookeepr-oled`.

  This covers the mockup `t-dim`, `t-strong`, `hi` and `a-*` classes.
- The grid is the size the app requests on attach. Content starts at row 1, column 1; the rest of the grid is blank.

**`c3-claude`** (layout-c3.html `claudeScreen()`, 84 columns). Text, exact:

```
> Update the UI section of docs/PLAN.md to match the round 3 design notes

● Read(docs/mockups/DESIGN-NOTES.md)
  └  Read 212 lines

● Update(docs/PLAN.md)

╭──────────────────────────────────────────────────────────────────────────────────╮
│ Edit file                                                                        │
│ ╭──────────────────────────────────────────────────────────────────────────────╮ │
│ │ docs/PLAN.md                                                                 │ │
│ │                                                                              │ │
│ │ 581   Status is always glyph + distinct Signal colour; resuming uses         │ │
│ │ 582 - Metrics: rows 24 px, labels 22 px (11 px Geist 500 uppercase),         │ │
│ │ 582 + Metrics: rows 24 px, section headers 24 px (12 px Geist 500,           │ │
│ │ 583 + sentence case), tab 32 px, UI text Geist 13/12 px,                     │ │
│ │ 584   terminal JetBrains Mono 13 px, padding 4/8/12/16 px.                   │ │
│ ╰──────────────────────────────────────────────────────────────────────────────╯ │
│ Do you want to make this edit to PLAN.md?                                        │
│ › 1. Yes                                                                         │
│   2. Yes, and don't ask again this session (shift+tab)                           │
│   3. No, and tell Claude what to do differently (esc)                            │
╰──────────────────────────────────────────────────────────────────────────────────╯
```

Styles:
- Line 1: `> ` dim.
- Lines 3 and 6: `● ` green; `Read` / `Update` strong.
- Line 4: dim throughout.
- All box-drawing characters and the `│ ` / ` │` borders: dim.
- `Edit file`: strong.
- Line numbers `581   ` and `584   `: dim.
- `582 - …`: red for the whole segment.
- `582 + …` and `583 + …`: green for the whole segment.
- `› 1. Yes`: blue.

**`f3-claude`** (flows-v3.html `termClaude`). Text:

```
~/src/zookeepr.worktrees/ui-mockups

✻ Claude Code · zookeepr

> Update the UI section of the plan for the round 3 mockups.

  I'll replace the uppercase label metric with the round 3
  header rule and point the theme section at DESIGN-NOTES.

  Update(docs/PLAN.md)
  - 583  Metrics: rows 24 px, labels 22 px (11 px Geist 500 uppercase),
  + 583  Metrics: rows 24 px, section headers 24 px (12 px Geist 500),
    584  tab 32 px, UI text Geist 13/12 px, terminal JetBrains Mono 13 px.

  Do you want to make this edit to PLAN.md?
  ❯ 1. Yes
    2. Yes, allow all edits during this session
    3. No, and tell Claude what to do differently
```

Styles:
- Line 1: dim.
- `✻`: magenta; `Claude Code`: hi; `· zookeepr`: dim.
- The `>` line: hi.
- `Update(docs/PLAN.md)`: dim.
- The `- 583` line: red. The `+ 583` line: green.
- `❯ 1. Yes`: cyan.

**`f3-codex`** (flows-v3.html `termCodex`). Text:

```
~/src/zookeepr-login

>_ OpenAI Codex · gpt-5-codex · ~/src/zookeepr-login

› Rework the login flow to use the device-code endpoint.

• Explored
  └ Read src/auth/session.rs, src/auth/device.rs
• Edited src/auth/device.rs +48 -12
• Edited src/auth/session.rs +9 -21
• Ran cargo test -p auth
  └ test result: ok. 31 passed; 0 failed

◦ Updating the token refresh path (1m 12s · esc to interrupt)
```

Styles:
- Line 1: dim.
- `>_ OpenAI Codex`: hi; the rest of that line: dim.
- The `›` line: hi.
- Both `└ …` lines: dim.
- `+48` and `+9`: green. `-12` and `-21`: red.
- The last line: dim.

**`c3-claude-history`** is `c3-claude` preceded by 120 lines of scrollback. History line *n* (1-based) reads `● Read(crates/zookeepr-app/src/ui/<f>.rs)`, where `<f>` cycles through `root`, `tabs`, `palette`, `theme`, `fonts`, `actions` (*n* mod 6). `● ` is green and `Read` is strong. The attach repaint includes this history.

**`shell-ui-mockups`** is one line, `~/src/zookeepr.worktrees/ui-mockups $ `, with the cursor shown (block, no blink) after it. **`blank`** is an empty screen with the cursor hidden.

---

## 4. `base-f3` (flows-v3.html)

Same envs, clock and `[app]` as `base-c3`, except:
- `selected = { "wsl:Ubuntu" = { project = "p_zookeepr", worktree = "w_ui_mockups", tab = "t_update_plan_md" } }`.
- WSL · Ubuntu shows usage for Claude and Codex only.
- No project or group has an icon or colour (C8).

```toml
[[project]]
env = "wsl:Ubuntu"
id = "p_zookeepr"
name = "zookeepr"
path = "~/src/zookeepr"
kind = "git"
default_branch = "main"
open = true
order = ["w_zk_main", "w_ui_mockups", "w_login", "w_fix_pty", "w_login_firefox", "g_experiments"]

[[worktree]]
id = "w_zk_main"
project = "p_zookeepr"
name = "main"
branch = "main"
path = "~/src/zookeepr"
main = true
git = { dirty = false, ahead = 0, behind = 0 }

[[worktree]]
id = "w_ui_mockups"
project = "p_zookeepr"
name = "ui-mockups"
branch = "ui-mockups"
path = "~/src/zookeepr.worktrees/ui-mockups"
git = { dirty = true, ahead = 2, behind = 1 }

[[worktree]]
id = "w_login"
project = "p_zookeepr"
name = "Login rework"
alias = true
branch = "feat/login"
path = "~/src/zookeepr-login"
git = { dirty = true, ahead = 2, behind = 0 }

[[worktree]]
id = "w_fix_pty"
project = "p_zookeepr"
name = "fix-pty"
branch = "fix-pty"
path = "~/src/zookeepr.worktrees/fix-pty"
git = { dirty = false, ahead = 0, behind = 1 }

[[worktree]]
id = "w_login_firefox"
project = "p_zookeepr"
name = "login-firefox"
branch = "fix/login-firefox"
path = "~/src/zookeepr.worktrees/login-firefox"
git = { dirty = false, ahead = 1, behind = 0 }

[[group]]
id = "g_experiments"
project = "p_zookeepr"
name = "Experiments"
open = true
order = ["w_pty_spike"]

[[worktree]]
id = "w_pty_spike"
project = "p_zookeepr"
group = "g_experiments"
name = "pty-spike"
branch = "pty-spike"
path = "~/src/zookeepr.worktrees/pty-spike"

[[project]]
env = "wsl:Ubuntu"
id = "p_herdr_app"
name = "herdr-app"
path = "~/src/herdr-app"
kind = "git"
default_branch = "main"
open = true
order = ["w_herdr_main"]

[[worktree]]
id = "w_herdr_main"
project = "p_herdr_app"
name = "main"
branch = "main"
path = "~/src/herdr-app"
main = true
git = { dirty = false, ahead = 0, behind = 0 }

[[project]]
env = "wsl:Ubuntu"
id = "p_dotfiles"
name = "dotfiles"
path = "~/dotfiles"
kind = "git"
default_branch = "main"
open = true
order = ["w_dot_main"]

[[worktree]]
id = "w_dot_main"
project = "p_dotfiles"
name = "main"
branch = "main"
path = "~/dotfiles"
main = true
git = { dirty = true, ahead = 0, behind = 0 }      # "*"

# git refs of p_zookeepr used by the New worktree palette; age = time since last commit on the ref
[[branch]]
project = "p_zookeepr"
name = "main"
kind = "local"
checked_out = "w_zk_main"
upstream = "origin/main"

[[branch]]
project = "p_zookeepr"
name = "ui-mockups"
kind = "local"
checked_out = "w_ui_mockups"

[[branch]]
project = "p_zookeepr"
name = "fix-pty"
kind = "local"
checked_out = "w_fix_pty"

[[branch]]
project = "p_zookeepr"
name = "feat/login"
kind = "local"
checked_out = "w_login"

[[branch]]
project = "p_zookeepr"
name = "fix/login-firefox"
kind = "local"
checked_out = "w_login_firefox"

[[branch]]
project = "p_zookeepr"
name = "pty-spike"
kind = "local"
checked_out = "w_pty_spike"

[[branch]]
project = "p_zookeepr"
name = "feat/login-sso"
kind = "local"
behind = 3
last_commit = "2026-12-08T11:40:00+00:00"   # "↓3  5d"

[[branch]]
project = "p_zookeepr"
name = "origin/main"
kind = "remote"
last_commit = "2026-12-13T09:12:00+00:00"

[[branch]]
project = "p_zookeepr"
name = "origin/hotfix/login-fix"
kind = "remote"
last_commit = "2026-12-11T14:32:00+00:00"   # "2d"

[[branch]]
project = "p_zookeepr"
name = "origin/feat/login-magic-link"
kind = "remote"
last_commit = "2026-12-05T10:00:00+00:00"   # "1w"

# tabs
[[tab]]
id = "t_update_plan_md"
worktree = "w_ui_mockups"
kind = "agent"
harness = "claude"
title = "Update PLAN.md"
status = "blocked"
since = "2026-12-13T14:30:00+00:00"
msg = "Allow edit to docs/PLAN.md?"
seen = false
screen = "f3-claude"
active = true

[[tab]]
id = "t_ui_shell"
worktree = "w_ui_mockups"
kind = "shell"
harness = "shell"
title = "shell"
screen = "shell-ui-mockups"

[[tab]]
id = "t_login_codex"
worktree = "w_login"
kind = "agent"
harness = "codex"
title = "codex"
status = "working"
since = "2026-12-13T14:20:00+00:00"
msg = "Updating the token refresh path"
screen = "f3-codex"
active = true

[[tab]]
id = "t_cargo_watch"
worktree = "w_login"
kind = "shell"
harness = "shell"
title = "cargo watch"
foreground_child = "cargo"
screen = "blank"

[[tab]]
id = "t_zk_codex"
worktree = "w_zk_main"
kind = "agent"
harness = "codex"
title = "codex"
status = "done"
since = "2026-12-13T14:28:00+00:00"
msg = "Tests pass, ready for review"
seen = false
screen = "blank"
active = true

[[tab]]
id = "t_zk_nvim"
worktree = "w_zk_main"
kind = "shell"
harness = "shell"
title = "nvim docs/PLAN.md"
last_active = "2026-12-12T14:32:00+00:00"   # "1d"
screen = "blank"

[[tab]]
id = "t_herdr_omp"
worktree = "w_herdr_main"
kind = "agent"
harness = "omp"
title = "Plan split-pane layout"
status = "working"
since = "2026-12-13T14:26:00+00:00"
msg = "Reading src/layout/tree.rs"
screen = "blank"
active = true

[[tab]]
id = "t_dot_pi"
worktree = "w_dot_main"
kind = "agent"
harness = "pi"
title = "pi"
status = "idle"
since = "2026-12-13T13:32:00+00:00"
screen = "blank"
active = true

# Windows (native)
[[project]]
env = "native"
id = "p_mc_modpack"
name = "mc-modpack"
path = 'C:\Users\nokafor\src\mc-modpack'
kind = "git"
default_branch = "main"
open = true
order = ["w_mc_main"]

[[worktree]]
id = "w_mc_main"
project = "p_mc_modpack"
name = "main"
branch = "main"
path = 'C:\Users\nokafor\src\mc-modpack'
main = true

[[tab]]
id = "t_mc_claude"
worktree = "w_mc_main"
kind = "agent"
harness = "claude"
title = "Upgrade to 1.21.4"
status = "working"
since = "2026-12-13T14:07:00+00:00"
msg = "Writing the upgrade plan to NOTES.md"
screen = "blank"
active = true

[[usage]]
env = "wsl:Ubuntu"
provider = "claude"
account = "you@example.com"
fetched_at = "2026-12-13T14:29:00+00:00"
windows = [ { key = "five_hour", label = "5-hour", used_pct = 42, resets_at = "2026-12-13T16:45:00+00:00" }, { key = "weekly", label = "Weekly", used_pct = 18, resets_at = "2026-12-17T09:00:00+00:00" } ]

[[usage]]
env = "wsl:Ubuntu"
provider = "codex"
account = "you@example.com"
fetched_at = "2026-12-13T14:29:00+00:00"
windows = [ { key = "five_hour", label = "5-hour", used_pct = 82, resets_at = "2026-12-13T15:10:00+00:00" }, { key = "weekly", label = "Weekly", used_pct = 47, resets_at = "2026-12-14T14:20:00+00:00" } ]
```

WSL · Arch is stopped with the same cached snapshot as `base-c3`.

**Derived f3 values** (for reviewers):
- Attention 2:
  1. ui-mockups [blocked] "Allow edit to docs/PLAN.md?" (2m)
  2. zookeepr [done] "Tests pass, ready for review" (4m)
- Agents 6: zookeepr done codex `4m`; ui-mockups blocked claude `2m`; Login rework working codex `12m`; herdr-app working omp `6m`; dotfiles idle pi `1h`; mc-modpack working claude `25m`. Order: see C6.
- Tree:
  1. zookeepr
  2. main [done]
  3. ui-mockups [blocked] `* ↑2 ↓1` (selected)
  4. Login rework [working] `feat/login` `* ↑2`
  5. fix-pty `↓1`
  6. login-firefox `↑1`
  7. Experiments
  8. pty-spike
  9. herdr-app
  10. main [working]
  11. dotfiles
  12. main [idle] `*`
- Tabs for ui-mockups: `Update PLAN.md` (claude, blocked, active, `×`), `shell`.

## 5. `base-empty` (f3-empty)

- Envs as in `base-c3`. WSL · Ubuntu is connected with **no projects, tabs or usage readings**. Windows is connected with no projects.
- WSL · Arch is stopped with **no** cached snapshot.
- Rail: no badge and no usage icons. Panel: head "WSL · Ubuntu"; no search row (nothing to find; the mockup draws none); header "Projects"; the line "No projects added."; the action "Add project…".
- Tab strip: only the caption buttons. Terminal area: empty `bg`. Title: `zookeepr`.

---

## 6. Mockup scenarios

| Scenario | Base | Window | Steps (after first frame) | Focus / overlay at capture | Shows |
|---|---|---|---|---|---|
| `c3-main` | base-c3 | 1280×800 @1 | none | `term` (t_update_ui_plan); none | Default state (§2 derived values) |
| `c3-filter` | base-c3 | default | `action panel.search`, `type "log"` | `panel.filter.input`; none | Rows in order: zookeepr (muted ancestor), Login rework (`Log` bright 600; branch `feat/login` with `log` bright), Experiments (muted ancestor), log-replay (`log` bright), herdr-app (muted ancestor), scrollback-log (`log` bright). main, ui-mockups, fix-pty, pty-spike, herdr main and dotfiles are hidden. The filter line stands under the Projects header, whose filter glyph stays drawn; the caret follows `log`. The search row, Attention and Agents are unchanged. |
| `c3-edit-project` | base-c3 | default | `dispatch project.edit target p_zookeepr` | `modal.name` (caret after `zookeepr`); modal + scrim | Title "Edit project". The name field shows the owl icon tinted clay and `zookeepr`. Info row: mono `~/src/zookeepr`. Label "Icon": 48-icon grid + "Custom…", owl outlined. Label "Colour": none + 8 swatches + "Custom", clay outlined. Buttons "Cancel" and "Save". |
| `c3-edit-custom-icon` | c3-edit-project | default | `click modal.icon.custom`, `type "rust"` | `modal.glyph_search` | Label "Custom icon" with a back chevron; search field `rust`. The 5 hits of §2 with mono codepoints at the right, the first filled (`fill_selected`), matched `rust` bright. Then "Choose image…". The colour row is unchanged. |
| `c3-edit-custom-color` | c3-edit-project | default | `click modal.color:custom`, `type "#7fb4ca"` into the hex field (replacing its content) | `modal.picker.hex` | "Custom" outlined. Name-field icon tinted `#7fb4ca`. SV square (ring at 74.2, 25.0), hue strip (bar at 109.8), hex field with a `#7fb4ca` dot and caret. |
| `c3-edit-worktree` | base-c3 | default | `dispatch worktree.rename target w_login` | `modal.name` with all text selected | Title "Edit worktree". Value "Login rework" on `input_selection`, no icon before it. Info row: git-branch icon U+EC6F + mono `feat/login`. Icon and colour rows with the first cell of each (`None`) outlined. Buttons "Cancel" / "Save". |
| `c3-rename` | base-c3 | default | `dispatch group.create target p_zookeepr`, `type "Experiments"`, `keys "enter"` | `modal.name` (caret), invalid | Title "New group in zookeepr". Name field: default folder icon, muted. Error line "Experiments already exists" in `error`, and the field hairline in `error`. Icon row: folder outlined. Colour row: none outlined. Buttons "Cancel" / "Create group". No `group.create` request reaches FakeCore. |
| `c3-usage` | base-c3 | default | `click rail.usage:claude` | `usage.popover` (focus inside); popover | `rail.usage:claude` filled. Popover bottom edge aligned with the trigger's. Head: Claude icon and name, "3m ago", ↻; account `you@example.com`; 5-hour 42% resets in 2h 13m; Weekly 18% resets Thu 09:00; Weekly · Sonnet 31% resets Thu 09:00, each over its bar. Codex's own popover: `you@example.com`, 5-hour **82%** (`blocked`) resets in 38m; Weekly 47% resets Mon 14:20. Copilot's: `mojangplsfix`, Premium requests **93%** (`error`) resets Jan 1. |
| `c3-collapsed` | base-c3 | **900×700** @1 | `action sidebar.toggle` | `term`; none | No panel. The strip starts with the show-panel tool + muted `ui-mockups`, then the tabs. The rail starts with the search, set apart from the environments below it; its bottom is unchanged, usage icons included. |
| `c3-keyboard` | base-c3 | default | `action sidebar.focus` (the cursor starts on the current row ui-mockups), `keys "down"` | `panel.tree.row:w_fix_pty` (cursor outline); ui-mockups keeps the fill | Cursor outline on fix-pty, selection fill on ui-mockups |
| `f3-palette` | base-f3 | default | `action palette.open`, `type "work"` | `palette.query.input`; palette + scrim | Group "Actions":<br>1. `New worktree…` with chord Ctrl+Shift+N (selected)<br>2. `Next worktree` Ctrl+Shift+]<br>3. `Previous worktree` Ctrl+Shift+[<br>4. `Edit worktree…`<br>5. `Move worktree to group…`<br>6. `Remove worktree…`<br>Group "Worktrees":<br>7. [working] `Login rework`, mono muted `feat/login`, end text `zookeepr`<br>`work` bright in every title. The mockup also draws `Prune worktrees`; the app has no such action (worktree prune is cut). |
| `f3-new-worktree` | base-f3 | default | `action worktree.create`, `type "login-fix"` | palette; path `New worktree ›` | Rows:<br>1. `Create branch login-fix from origin/main`, second line mono `~/src/zookeepr.worktrees/login-fix` (selected)<br>2. `Create branch login-fix from…`<br>Group "Local branches":<br>3. mono `fix/login-firefox` with bright `login-fi` and `x`, second line `~/src/zookeepr.worktrees/login-firefox`, end text "Open worktree"<br>Group "Remote branches":<br>4. mono `origin/hotfix/login-fix` with bright `login-fix`, end text `2d` |
| `f3-new-worktree-agent` | — | — | — | — | **Superseded** (user, 2026-12-14): no scenario file is built. A new worktree opens a shell tab (`s-new-worktree-shell`); agents start by quick launch (`s-quick-launch`). |
| `f3-reuse` | base-f3 | default | `action worktree.create`, `type "feat/login"` | palette; path `New worktree ›` | Group "Local branches":<br>1. mono `feat/login` (all bright), second line "Login rework · `~/src/zookeepr-login`", end text "Open worktree" (selected)<br>2. mono `feat/login-sso` (`feat/login` bright), end text `↓3  5d`<br>Group "Remote branches":<br>3. mono `origin/feat/login-magic-link`, end text `1w`<br>No "Create branch" row. Enter → `focus` moves to w_login; no `worktree.create`. |
| `f3-go-to-session` | base-f3 | default | `action session.goto`, `type "plan"` | palette | Rows:<br>1. [blocked] claude `Update PLAN.md` — "WSL · Ubuntu › zookeepr › ui-mockups · Allow edit to docs/PLAN.md?" — `2m` (selected)<br>2. [working] omp `Plan split-pane layout` — "WSL · Ubuntu › herdr-app › main · Reading src/layout/tree.rs" — `6m`<br>3. (no glyph) shell `nvim docs/PLAN.md` — "WSL · Ubuntu › zookeepr › main" — `1d`<br>4. [working] claude `Upgrade to 1.21.4` — "Windows › mc-modpack › main · Writing the upgrade plan to NOTES.md" — `25m` (only its message holds the query)<br>`plan`/`PLAN`/`Plan` bright. |
| `f3-confirm` | base-f3 | default | `click panel.tree.row:w_login` (tab t_login_codex active, terminal focused), `action tab.close` | `dialog.btn:cancel`; dialog + scrim | Title "Close a working agent?". Body "Codex is still working in Login rework. Closing the tab stops it." Buttons "Cancel" (focused, `fg_strong` edge) and "Close tab" (`error` text). Enter → dialog closes, tab kept, no `terminal.close`. |
| `f3-empty` | base-empty | default | none | none | §5 |
| `f3-tray-toast` | base-c3 | no app window (`visible = false`, tray-only) | `core wsl:Ubuntu` emits `t_update_ui_plan` working → blocked (msg "Allow edit to docs/PLAN.md?") at +1 s | — | **Not an app render.** The OS draws both. Tested as models + MAN-TRAY/TOAST. Tray menu model: "Open zookeepr" (default), separator, "Quit", "Quit and stop all terminals". Toast model (from the `[copy]` templates `toast_title_blocked`, `toast_body`, `toast_attribution`): app icon = Huddle (`zookeepr-tray-16.svg`), app name "zookeepr", title "ui-mockups waits for you", body "Allow edit to docs/PLAN.md?", attribution "Claude Code · zookeepr · WSL · Ubuntu", click target `{env wsl:Ubuntu, worktree w_ui_mockups, tab t_update_ui_plan}`. Icon route (D28a): the fixture's FakePlatform runs twice, with `aumid_icon_uri_verified = true` (route `aumid_icon_uri`, no `appLogoOverride`) and `false` (route `app_logo_override`, image `icons\zookeepr-toast.png`); with `os = "linux"` the route is `fdo_app_icon`. The mockup's taskbar clock (14:32, 13/12/2026) is OS chrome. |

---

## 7. Extra scenarios (`s-*`)

Base `c3-main` means base-c3 with no steps. "+" adds steps or deltas. Each scenario file carries `available` = the `Avail.` of ACCEPTANCE §Scenarios; this section is the single source of the data, counts and expected values those summaries and the criteria quote.

### 7.1 Motion, visibility, window state

| ID | Fixture | Purpose |
|---|---|---|
| `s-reduced-motion` | c3-main + config `[ui] reduce_motion = true` | Static working glyph at `motion.spinner_static_deg`, no animated sprite, no timer |
| `s-os-reduced-motion` | c3-main + `os_reduce_motion = true` (FakePlatformServices); at +2 s flip it to `false` | OS setting honoured live |
| `s-unfocused` | c3-main + window `focused = false` | The working glyph still turns (GPU rotation, no timer or redraw); no age tick; `app.view` sends `focused:false` |
| `s-minimized` | c3-main + `minimized = true` | Nothing drawn or armed |
| `s-tray-only` | c3-main + step "close window" (caption close) | Model check: 0 windows, 0 renderer handles, 0 atlases in the app counters; process alive; core events still received; 0 timers. GPU device destruction is the release `bench` trace (AC-BUD-05) |
| `s-spinner-steps` | c3-main, focused; captures at +0, +125, +333, +500 and +1000 ms | The `login-fix` working glyph is one animated sprite centred on its box, turning one turn per `motion.spinner_period_ms` at ≤ `motion.spinner_fps`; every capture shows the same box (no redraw moves it) |
| `s-first-frame` | c3-main, captured before FakeCore sends the snapshot (the first frame the app renders; the harness renders offscreen and does not present) | Every pixel is `bg` (AC-TOK-16). Presentation and timing are `bench` checks on release builds (AC-BUD-04, AC-PERF-06) |

### 7.2 Hover, focus, mouse

| ID | Fixture | Purpose |
|---|---|---|
| `s-hover-row` | c3-main + `hover panel.tree.row:w_fix_pty` | `fill_hover`, row actions visible, nothing else changes |
| `s-hover-project` | c3-main + `hover panel.tree.row:p_herdr_app` | Project row hover + its `+` action |
| `s-hover-tab` | c3-main + `hover tabs.tab:t_zsh` | `×` shows on the hovered tab |
| `s-hover-status` | c3-main + `hover tabs.tab.glyph:t_update_ui_plan` | Tooltip: first line `Blocked`, second muted line `Allow edit to docs/PLAN.md?` (AC-STAT-16) |
| `s-hover-header` | c3-main + `hover panel.tree.header` | The Projects header's filter glyph and `+` appear; they are absent at rest |
| `s-mouse-click-row` | c3-keyboard + `click panel.tree.row:w_fix_pty` | fix-pty becomes current (fill); the cursor outline is hidden after a mouse click (R3); fix-pty has no tabs |
| `s-panel-resize` | c3-main + steps:<br>1. `drag panel.resize dx = 240`, `capture "max"`<br>2. `drag panel.resize dx = -300`, `capture "min"`<br>3. `restart`, `capture "restored"`<br>4. `action palette.open`, `type "reset panel width"`, `keys "enter"`, `capture "reset"` | Widths 400 (clamped from 460), 180 (clamped from 100), 180 after restart (read from `ui.json`), 220 after Reset panel width (`ui.json` updated). The work column starts at rail + panel width each time. Focus is back on `term` after step 4 |
| `s-keyboard-walk` | c3-main; the full keyboard walk of §7.2.1 | Focus order, element-ID coverage, a visible ring at each step |
| `s-walk-tree` | c3-main; the tree walk of §7.2.2 | Tree keys, reorder requests, order kept across a restart |
| `s-walk-modal` | c3-edit-project; the modal walk of §7.2.3 | Edit-modal Tab order and arrow movement; `Escape` returns focus to the terminal; no request |
| `s-invoker-tree` | c3-keyboard (focus on `panel.tree.row:w_fix_pty`, cursor outline) + steps:<br>1. `action palette.open` (focus `palette.query.input`)<br>2. `keys "escape"` → `panel.tree.row:w_fix_pty`<br>3. `action palette.open`, `type "edit project"`, `keys "enter"` → `modal.name` (Edit project on `p_zookeepr`)<br>4. `keys "escape"` → `panel.tree.row:w_fix_pty`<br>5. `keys "delete"` → `dialog.btn:cancel` (remove `w_fix_pty`)<br>6. `keys "escape"` → `panel.tree.row:w_fix_pty` | Cancel restores the non-terminal invoker each time, with its cursor outline; FakeCore receives no `project.rename` and no `worktree.remove` |

#### 7.2.1 `s-keyboard-walk`

Base `c3-main`, focus `term`. The chrome Tab cycle (accepted default from the scope review, ACCEPTANCE §Proposed and derived values) is: `rail.env:native` → `rail.env:wsl:Ubuntu` → `rail.env:wsl:Arch` → `rail.add` → `rail.usage:claude` → `rail.usage:codex` → `rail.usage:copilot` → `rail.config` → `panel.head.more` → `panel.head.hide` → `panel.search` → attention list → `panel.filter.input` (while it is open) → tree → agents list → tab strip → `tabs.add` → `tabs.files` → `tabs.ctl:min` → `tabs.ctl:max` → `tabs.ctl:close` → back to the rail. Each list (attention, tree, agents, tab strip) is one Tab stop with roving focus moved by arrows. The terminal is not in the cycle: `Tab` there goes to the PTY, and chrome focus is entered with an action chord.

| # | Step | Focus after the step |
|---|---|---|
| 1 | `action sidebar.focus` | `panel.tree.row:w_ui_mockups` |
| 2 | `keys "tab"` | `panel.agents.row:t_zk_codex` (first in stable order) |
| 3 | `keys "down"` | `panel.agents.row:t_update_ui_plan` |
| 4 | `keys "tab"` | `tabs.tab:t_update_ui_plan` |
| 5 | `keys "right"` ×2 | `tabs.tab:t_zsh`, then `tabs.tab:t_nvim` |
| 6 | `keys "tab"` ×5 | `tabs.add`, `tabs.files`, `tabs.ctl:min`, `tabs.ctl:max`, `tabs.ctl:close` |
| 7 | `keys "tab"` ×11 | `rail.env:native`, `rail.env:wsl:Ubuntu`, `rail.env:wsl:Arch`, `rail.add`, `rail.usage:claude`, `rail.usage:codex`, `rail.usage:copilot`, `rail.config`, `panel.head.more`, `panel.head.hide`, `panel.search` |
| 8 | `keys "tab"` | `panel.attention.row:t_update_ui_plan` |
| 9 | `keys "down"` | `panel.attention.row:t_zk_codex` |
| 10 | `keys "tab"` | `panel.tree.row:w_ui_mockups` (cycle closed) |
| 11 | `action panel.search`, `keys "tab"` | `panel.filter.input`, then `panel.tree.row:w_ui_mockups` (left empty, the line closes) |
| 12 | `keys "shift-tab"` ×8 | back through attention, search, hide, `⋯`, config, copilot, codex to `rail.usage:claude` |
| 13 | `keys "enter"` | `usage.popover.refresh` (popover open) |
| 14 | `keys "escape"` | `rail.usage:claude` (trigger) |
| 15 | `action palette.open` | `palette.query.input` |
| 16 | `keys "down"` ×2 | `palette.query.input`; the selection moves to the third row (selected palette rows count as visited) |
| 17 | `keys "escape"` | `rail.usage:claude` (invoker) |
| 18 | `action palette.open`, `type "edit project"`, `keys "enter"` | `modal.name` (Edit project on `p_zookeepr`) |
| 19 | modal walk of §7.2.3, steps 1–8 | as listed there |
| 20 | `keys "escape"` | `rail.usage:claude` (invoker of the chain); no `project.rename` |
| 21 | `action sidebar.focus`, `keys "down"` | `panel.tree.row:w_fix_pty` |
| 22 | `keys "delete"` | `dialog.btn:cancel` |
| 23 | `keys "tab"` ×2 | `dialog.btn:action`, `dialog.btn:cancel` |
| 24 | `keys "escape"` | `panel.tree.row:w_fix_pty`; no `worktree.remove` |
| 25 | `keys "up"`, then the tree walk of §7.2.2 from step 2 | as listed there |

`expect.focus_ids` (the set the walk must cover, AC-A11Y-04): `rail.env:native`, `rail.env:wsl:Ubuntu`, `rail.env:wsl:Arch`, `rail.add`, `rail.usage:claude`, `rail.usage:codex`, `rail.usage:copilot`, `rail.config`, `panel.head.more`, `panel.head.hide`, `panel.search`, `panel.filter.input`, `panel.attention.row:t_update_ui_plan`, `panel.attention.row:t_zk_codex`, `panel.tree.row:w_ui_mockups`, `panel.tree.row:w_fix_pty`, `panel.tree.row:w_login`, `panel.tree.row:g_experiments`, `panel.tree.row:p_herdr_app`, `panel.agents.row:t_zk_codex`, `panel.agents.row:t_update_ui_plan`, `tabs.tab:t_update_ui_plan`, `tabs.tab:t_zsh`, `tabs.tab:t_nvim`, `tabs.add`, `tabs.files`, `tabs.ctl:min`, `tabs.ctl:max`, `tabs.ctl:close`, `usage.popover.refresh`, `palette.query.input`, `modal.name`, `modal.icon:owl`, `modal.icon:horse`, `modal.icon:duck`, `modal.color:clay`, `modal.color:sand`, `modal.btn:cancel`, `modal.btn:primary`, `dialog.btn:cancel`, `dialog.btn:action`.

#### 7.2.2 `s-walk-tree`

Base `c3-main`, focus `term`.

| # | Step | Focus after the step | Also expected |
|---|---|---|---|
| 1 | `action sidebar.focus` | `panel.tree.row:w_ui_mockups` | cursor on the current row |
| 2 | `keys "down"` ×2 | `w_fix_pty`, then `w_login` | |
| 3 | `keys "ctrl-shift-up"` | `w_login` | `w_login` above `w_fix_pty`; FakeCore receives one `worktree.update {id = "w_login", order}` |
| 4 | `keys "ctrl-shift-down"` | `w_login` | original order back; a second `worktree.update` |
| 5 | `keys "down"` | `g_experiments` | |
| 6 | `keys "left"`, then `keys "right"` | `g_experiments` | folds (children hidden), then unfolds |
| 7 | `keys "down"`, then `keys "left"` | `w_pty_spike`, then `g_experiments` | ← on a child moves to its parent |
| 8 | `keys "down"` ×3 | `w_pty_spike`, `w_log_replay`, `p_herdr_app` | |
| 9 | `keys "ctrl-shift-up"` | `p_herdr_app` | `p_herdr_app` above `p_zookeepr`; one `project.update {id = "p_herdr_app", order}` |
| 10 | `restart`, then `action sidebar.focus` | the current row | the tree order after restart equals the order before it (`p_herdr_app` first) |
| 11 | `keys "ctrl-shift-down"` on `p_herdr_app` (reach it with arrows) | `p_herdr_app` | original order back |
| 12 | `keys "down"`, `keys "enter"` | `term` | `w_herdr_main` current; its tab `t_herdr_omp` focused |
| 13 | `action sidebar.focus`, `keys "escape"` | `panel.tree.row:w_herdr_main`, then `term` | |

#### 7.2.3 `s-walk-modal`

Base `c3-edit-project` (opened by `dispatch` while `term` had focus), focus `modal.name`.

| # | Step | Focus after the step |
|---|---|---|
| 1 | `keys "tab"` | `modal.icon:owl` (current choice; `fg_strong` outline plus the `muted` focus outline) |
| 2 | `keys "right"` | `modal.icon:horse` |
| 3 | `keys "down"` | `modal.icon:duck` (10 columns: index 1 → 11) |
| 4 | `keys "tab"` | `modal.color:clay` (current choice) |
| 5 | `keys "right"` | `modal.color:sand` |
| 6 | `keys "tab"` | `modal.btn:cancel` |
| 7 | `keys "tab"` | `modal.btn:primary` |
| 8 | `keys "tab"` | `modal.name` (wraps) |
| 9 | `keys "escape"` | `term`; no request reaches FakeCore |

Arrow keys move focus only; the current choice (owl, clay) is unchanged until Enter or Space.

### 7.3 Filter and palette

| ID | Fixture | Purpose |
|---|---|---|
| `s-filter-focus-empty` | c3-main + `action panel.search` | The filter line opens under the Projects header: hairline `fg`, caret, placeholder "Filter projects" |
| `s-filter-nomatch` | s-filter-focus-empty + `type "zzz"` | One muted line "No matches" |
| `s-filter-project` | s-filter-focus-empty + `type "herdr"` | Project-name match: herdr-app with `herdr` bright |
| `s-palette-empty` | c3-main + `action palette.open` | Placeholder, first row selected, chords right-aligned muted |
| `s-palette-nomatch` | s-palette-empty + `type "qqq"` | "No matches" |
| `s-search-places` | c3-main + `action session.goto`, `type "log"` | Worktrees the query names, then the tab found by its worktree: Login rework (`feat/login`), log-replay, scrollback-log (each "Worktree"), codex in Login rework (`11m`) |
| `s-new-worktree-from` | f3-new-worktree + `keys "down"`, `keys "enter"` | Path `New worktree › login-fix › from ›`. Ref list: `origin/main` first (default), then local and remote branches from §4 |
| `s-new-worktree-shell` | f3-new-worktree + `keys "enter"`; FakeCore answers `worktree.create` with `w_login_fix` (path `~/src/zookeepr.worktrees/login-fix`, branch `login-fix`) and the following `terminal.new` with `t_login_fix_sh` (shell) | The palette closes after one Enter. FakeCore receives exactly `worktree.create {branch = "login-fix", from = "origin/main"}` (no `agent`, no `prompt`), then one `terminal.new` for a shell in `w_login_fix`; `w_login_fix` is current, `t_login_fix_sh` is its only tab, active and focused (AC-WT-05, AC-WT-06) |
| `s-new-tab-chooser` | c3-main + `action tab.new`, `capture "first"`; delta: `harnesses_on_path` of wsl:Ubuntu = `["claude", "codex", "omp"]` (pi missing) | FakeCore receives one `core.status`. Rows exactly Shell, Claude Code, Codex, omp, each with its chord (`Ctrl+Shift+1` … `Ctrl+Shift+4`); no Pi row; Claude Code preselected (last used). Then `keys "down"`, `keys "enter"` creates a Codex tab (FakeCore receives a create request for a `codex` tab) and `last_harness` becomes `codex`; a second `action tab.new` preselects Codex (AC-TABS-21) |
| `s-quick-launch` | c3-main; delta: `harnesses_on_path` of wsl:Ubuntu = `["claude", "codex", "omp"]` (pi missing); steps: `action tab.new_claude` (Ctrl+Shift+2), `type "hi"`, `capture "claude"`; `action tab.new_pi` (Ctrl+Shift+5), `capture "pi"`, `keys "escape"`; rewrite `config.toml` with `[keys] "tab.new_claude" = "none"`, `dispatch config.reload`, `keys "ctrl-shift-2"` | First: FakeCore receives one create request for a `claude` tab in `w_ui_mockups`; the new tab is last, active and focused, and `hi` goes to it. Second: the new-tab chooser opens (no Pi row) and nothing is created. Third: no create request; the key reaches the focused terminal (AC-TABS-25) |
| `s-rename-tab` | c3-main + `dispatch tab.rename target t_zsh`, `type "build"`, `keys "enter"`; then `dispatch tab.rename target t_zsh`, `type "x"`, `keys "escape"` | First: `Edit tab` with the name `zsh` selected; Enter sends exactly one `terminal.update {id = "t_zsh", title = "build"}`. Second: Escape sends nothing; the tab never becomes an editable field (AC-TABS-23) |
| `s-rail-settings` | c3-main + `click rail.config`; the tests change the text of `config.toml` and press the page's controls | The settings page in the terminal's place, focus on its first control; its categories, search, writes, resets, typing and shortcuts (AC-RAIL-15, AC-CONFIG-07 to 12, 15, 16); `Escape` returns focus to `rail.config` |
| `s-go-to-session-message` | c3-main + `action session.goto`, `type "token refresh"` | Exactly one row: `t_login_codex` (title `codex`), the second line carrying `Updating the token refresh path` with the matched characters bright (AC-PAL-26) |
| `s-errors` | Real root over a scripted core whose `errors.list` holds two errors (or that refuses a request); `click rail.errors` | The count above the gear, then the list with its two rows and buttons (AC-ERR-05, AC-ERR-06) |
| `s-hidden-distro` | c3-main + `config.toml` `[environments] hidden = ["wsl:Arch"]`; FakePlatform WSL discovery reports `Ubuntu`, `Arch`, `docker-desktop`, `docker-desktop-data` | The rail shows `native` and `wsl:Ubuntu` only; Agents and the search list nothing from Arch (its cached tree and `t_a*` agents are never loaded); `platform_log` holds no `wsl.exe` call for `Arch` and no entry for either docker-desktop distro (AC-RAIL-22) |
| `s-config-reload` | c3-main + steps: 1. rewrite `config.toml` with `[keys] "tab.new" = "Ctrl+Shift+Y"` and `[environments] hidden = ["wsl:Arch"]`; 2. `platform window_focus focused = true`; 3. `keys "ctrl-shift-y"`; 4. `platform window_focus focused = true` with the file unchanged; 5. rewrite `config.toml` with `hidden = []`; 6. `dispatch config.reload` | After 2: the rail has no Arch button and `Ctrl+Shift+Y` opens the new-tab chooser (3). After 4: no reload (one config read recorded in total up to here). After 6: Arch is back and the palette chord label is `Ctrl+Shift+Y` (AC-STATE-26) |
| `s-config-problem` | c3-main + `config = "[terminal]\nfont_size = \"big\"\n[notify]\nos_toast = false\n"` (the fixture key `config` is the text of `config.toml` at the start) | `term.banner:config` names line 2 and `+1 more`, with `Open config file` and `Dismiss`; the terminal keeps its 13 px font (AC-CONFIG-01, 06) |
| `s-settings` | c3-main + `config` with `font_size = 15`, `unix = "/home/daniel/.nix-profile/bin/fish"`, `hidden = ["wsl:Arch"]` and `"tab.new" = "Ctrl+Shift+Y"`; `click rail.config`, `click "settings.category:Terminal"` | The category `Terminal` with two changed keys, each with `Reset`; the shell's path cut in the middle (AC-CONFIG-14) |
| `s-settings-search` | The `config` of `s-settings`; `click rail.config`, `click settings.search`, `type "claude"` | What the search finds, below the names of its categories; none is filled (AC-CONFIG-14, 16) |
| `s-own-programs` | c3-main + `config` with the programs `lazygit` and `Dev server` and `"program.lazygit" = "Ctrl+Shift+6"`; `action tab.new` | The new-tab menu: Shell, then `lazygit` with its shortcut and `Dev server` without one, each with the terminal icon (AC-TABS-29, 30) |
| `s-opencode` | c3-main + two agent tabs in `w_ui_mockups`: `t_opencode` (opencode, `OC \| Tab icons`, working) and `t_opencode_asks` (opencode, `OC \| Release notes`, blocked) | OpenCode's mark in the tabs and the Agents list, beside the other agents' (AC-TABS-32) |
| `s-files` | c3-main + `w_ui_mockups` holds the files of `fixtures/files/storefront` (worktree field `files`: the trees `main`, `branch`, `staged` and `work`, each over the one before: the first commit, a commit of the branch, the index, the files); `action files.toggle`, `click "files.tree.row:src"`, `click "files.tree.row:src/cart"` | The sidebar with open folders, the marks of changed files and the ignored folder (AC-FILES-01, 03, 14) |
| `s-changes` | s-files + `action files.toggle`, `click files.side.changes`, `click "changes.row:staged/src/cart/promo.ts"`, `dispatch change.next` | Staged and not staged, the diff in one column under its headers, the button of the change gone to (AC-FILES-05, 07, 15, 19) |
| `s-changes-split` | s-files at 1600×900 + the same with `changes.row:unstaged/src/api/client.ts` and `click page.split` | Old beside new, changed words, moved lines and their legend (AC-FILES-07, 16) |
| `s-changes-list` | s-changes + `dispatch changes.as_list`, `click changes.menu` | One row for each changed file with its folder behind it, the check at `Show as list` (AC-FILES-97, 98) |
| `s-file` | s-files + `dispatch files.find`, `type "cartsum"`, `keys "enter"` | What the search finds, the file with its colours (AC-FILES-04, 06, 17) |
| `s-file-last` | s-files + three files opened from the tree, `dispatch files.find` | The two opened before the one on the page, with their time, over the tree (AC-FILES-86, 87, 95) |
| `s-changes-find` | s-changes + `keys "ctrl-f"`, `type "response"`, `keys "enter"` | The matches are marked, the second one outlined, the line below the file's header (AC-FILES-84, 85, 93) |
| `s-files-narrow` | s-files at 860×700 + `dispatch changes.show` | No sidebar and no button; the tab is read without them (AC-FILES-01, 18) |
| `s-comments` | c3-main + `w_ui_mockups` with the files of `storefront` as in `s-files` and comments (worktree field `comments`: in the core's `notes.json` before it starts), + a Codex tab `t_promo_codes` that works; `dispatch changes.show` | An agent's under its line, his on two lines, one whose line is gone (AC-FILES-21, 22, 25) |
| `s-comments-box` | s-comments + `[app] files = "changes"`, `click "changes.row:unstaged/src/cart/CartSummary.tsx"`, `keys` for the change after next and its comment with `type` | The box below the change, the count and the marks (AC-FILES-20, 24, 26) |
| `s-comments-send` | s-comments + `dispatch changes.show`, `click page.send` | One that works twice, one that asks grey and last (AC-FILES-23, 27) |
| `s-changes-none` | c3-main + a Codex tab in `w_fix_pty`; `click panel.tree.row:w_fix_pty`, `action files.toggle`, `click files.side.changes`, `dispatch changes.base`, `keys "enter"`, `dispatch changes.show` | Both say why there is nothing, at the top left (AC-FILES-28, 30) |
| `s-changes-bases` | c3-main + a Codex tab in `w_scrollback_log`; the same up to `dispatch changes.base` | `main` says how far it is behind `origin/main` (AC-FILES-28, 31) |
| `s-changes-old-base` | c3-main with `main` of herdr-app 412 behind + a Codex tab in `w_scrollback_log`; the same up to `dispatch changes.base`, `type main`, `keys enter`, `dispatch changes.show` | The line under `Against main` (AC-FILES-76, 77) |
| `s-changes-menu` | s-files at 1600×900 + `dispatch changes.show`, `click page.spacing`, `click page.split`, `click page.menu` | Each switch says what choosing it does (AC-FILES-29, 32) |
| `s-markdown` | c3-main at 1280×1500 + `w_ui_mockups` with the files of `fixtures/files/handbook`; `action files.toggle`, `click files.tree.row:README.md` | A README with a table, code, pictures, alerts, a footnote and the HTML that READMEs use (AC-FILES-42, 43, 52) |
| `s-markdown-narrow` | the same at 880×700 + `keys "pagedown pagedown"` | Columns that share the room, code that is cut at its edge (AC-FILES-42, 53) |
| `s-diagrams` | the same files at 1280×1500; `docs/diagrams.md` opened from the tree | A flowchart, a sequence, states in a list, and a mistake as code with its line (AC-FILES-78, 79, 83) |
| `s-svg` | the same files at 1280×800; `assets/flow.svg` opened from the tree | Black lines on nothing, on a ground of their own (AC-FILES-50, 54) |
| `s-changes-pictures` | c3-main at 1280×800 + `w_ui_mockups` with the files of `fixtures/files/gallery`; `action files.toggle`, `click files.side.changes`, `click changes.row:unstaged/assets/chart.png` | A changed PNG and SVG beside what they were, and an added PNG (AC-FILES-55, 56, 57) |
| `s-table` | the files of `s-changes-pictures` at 1280×800; `data/orders.csv` opened from the tree | A German spreadsheet's CSV as a table (AC-FILES-58, 59, 60, 61) |
| `s-log` | the files of `s-changes-pictures` at 1280×800; `logs/build.log` opened from the tree | A build log with colour codes (AC-FILES-62, 63, 64) |
| `s-pdf` | the same files at 1280×1100; `docs/report.pdf` opened from the tree (made by `tests/fixtures/pdf/make.py`) | The page in the standard fonts, its number in the bar (AC-FILES-70, 75) |
| `s-site` | base-site (`fixtures/base-site.toml`: `native`, `wsl:Ubuntu` and `ssh:build`, all connected, the server selected; invented names) + `config` with `[servers.build]` | For `ci/site-assets.sh`: the server is on the rail and its projects in the panel; Attention holds an OpenCode question and a finished Codex tab of the server |
| `s-site-changes` | s-site with the project `storefront`, its worktree `promo-codes` with `files/storefront` and two comments; `changes.show`, `files.toggle`, click `files.side.changes` | For `ci/site-assets.sh`: what the agent changed, two comments between the lines, and the list of files beside it |
| `s-site-changes-narrow` | s-site-changes at 446×480 + `changes.show` | For `ci/site-assets.sh`: the changes and a comment, to read on a phone |
| `s-site-picture` | s-site + `t_invoice_claude` as omp with the screen `site-picture` (written by `ci/site-demo/chart.py`) | For `ci/site-assets.sh`: the chart stands between the lines of text |
| `s-site-usage` | s-site + `click rail.usage:claude` | For `ci/site-assets.sh`: Claude's limits with their bars, beside the rail's three providers |
| `s-link` | c3-main with the screen `links` in `t_update_ui_plan`; `ctrl_hover [19, 6]` (Ctrl held, the pointer on that column and row of the terminal) | `PR #212` is underlined, its address and `Ctrl+click to open` in a tooltip below (AC-TERM-15, 16) |
| `s-link-hover` | c3-main with the screen `links` in `t_update_ui_plan`; `hover [50, 6]` (the pointer on that column and row of the terminal, no key held) | The address is underlined, `Ctrl+click to open` in a tooltip below (AC-TERM-14, 21) |
| `s-find` | c3-main; `action edit.find`, `type "px"`, `keys "enter enter"` | The matches are marked, the second newest outlined, the count reads `2 of 10`, the up and down buttons beside it (AC-TERM-17, 20) |
| `s-settings-small` | `s-settings` at 420×420 + `keys "tab enter"`, `type "200"`, `keys "enter"` | The categories above the rows, controls below their names, the open field with `Enter a whole number from 6 to 96.` in view (AC-CONFIG-13, 14) |
| `s-settings-broken` | c3-main + `config = "[terminal\n"`; `click rail.config` | `settings.broken` names line 1; no banner; every value faint (AC-CONFIG-10, 14) |
| `s-settings-update` | c3-main + `click rail.config`, as an app of version `0.1.0-alpha.3`; the test answers its release check with `0.1.0-alpha.4` | `General`: `Version 0.1.0-alpha.3` with `Update now` and `Check now`, `rail.update`, and the version below the categories (AC-CONFIG-14, 18, 19) |
| `s-settings-record` | The `config` of `s-settings`; `click rail.config`, `click "settings.category:Keyboard shortcuts"`, `keys "tab end enter ctrl-shift-w"` | The last shortcut reads `Press the keys`, below its action that `Ctrl+Shift+W` is the shortcut of `Close tab` (AC-CONFIG-12, 14) |
| `s-settings-notifications` | c3-main + `config = "[notify]\ncommands = false\nsound_failed = \"none\"\n"`; `click rail.config`, `click "settings.category:Notifications"` | `zookeepr`, `100 %`, and under `Tell me when` four rows: `Owl`, `Zookeeper's keys` and `None` with a switch each, and the switch of a long command (AC-CONFIG-14, 23) |
| `s-notices` | The scene `notices`, 432×298 at 1.0 and 1.25: `ui-mockups waits for you`, `zoo-showcase is done` with two symbols of a Nerd Font, `cargo test failed` | Three notifications as in the picture the user approved (AC-NOTIF-27) |
| `s-settings-sounds` | `s-settings-notifications` + `click "settings.control:notify.sound_done"` | The list at its field, `Zookeeper's keys` first, marked and with the check (AC-CONFIG-14, 23, 25) |
| `s-settings-variables` | c3-main over a `config.toml` with variables for all terminals and for the project zookeepr (`{home}` in it is the core's) + `click rail.config`, `Environment variables`, `Project zookeepr`, `DATABASE_URL` | The list with its own and the wider ones in grey (AC-CONFIG-14, 27) |
| `s-settings-variable` | `s-settings-variables` + `keys enter`, `click modal.second` | `Edit variable`: whom it is for, and the long value wrapped in its field (AC-CONFIG-14, 27) |
| `s-settings-programs` | c3-main over a `config.toml` with three `[[programs]]`, two with an icon and a colour, + `click rail.config`, `Programs`, `Dev server` | The list in the file's order with the icons (AC-CONFIG-14, 28) |
| `s-settings-program` | `s-settings-programs` + `keys enter` | `Edit program`: name, command, icon and colour (AC-CONFIG-14, 28) |

### 7.4 Statuses, Attention, Agents

| ID | Fixture | Purpose |
|---|---|---|
| `s-branch-families` | c3-main + deltas: `p_herdr_app` gains four ungrouped worktrees, appended to its `order`, all with `git = { dirty = false, ahead = 0, behind = 0 }` and no tabs:<br>• `w_feat_search` "scrollback-search", branch `feat/scrollback-search`<br>• `w_feat_tabs` "tab-groups", branch `feat/tab-groups`<br>• `w_fix_resize` "resize-flicker", branch `fix/resize-flicker`<br>• `w_fix_utf8` "utf8-paste", branch `fix/utf8-paste`<br>`p_herdr_app` has no `[[group]]` | No group rows under herdr-app: the four rows sit at level 1 in `order` (AC-TREE-19) |
| `s-all-statuses` | s-branch-families + deltas:<br>• `w_fix_pty` gets `t_fix_claude` (claude, title "Fix PTY resize", status **error**, since 14:25, msg "Tool call failed: cargo test exited 101", unseen)<br>• `w_pty_spike` gets `t_spike_omp` (omp, title "omp", status **resuming**, since 14:30)<br>• `w_log_replay` gets `t_replay_pi` (pi, status idle, since 13:02)<br>• `w_ui_mockups` adds tabs `t_s_working` (codex, "Refactor tree rows", working, since 14:29), `t_s_done` (pi, "Run tests", done, unseen, since 14:26), `t_s_idle` (omp, "omp", idle, since 14:15), `t_s_error` (claude, "Fix lints", error, unseen, since 14:24), `t_s_resuming` (codex, title "codex (resuming)", resuming, since 14:31)<br>• `t_dot_pi` → **blocked**, since 14:29, msg "Overwrite ~/.zshrc?", unseen; `p_dotfiles` stays collapsed (`open = false`)<br>`t_zsh` and `t_nvim` keep no status | All six glyphs and colours in the tree, the tabs and the Agents list; collapsed dotfiles shows blocked count `1` (AC-TREE-21); shells draw no glyph |
| `s-attention-overflow` | c3-main + deltas:<br>• `t_fix_claude` (claude, title "claude", blocked, since 14:27, unseen) on `w_fix_pty`. Its `msg` is the string "Run cargo test -p zookeepr-app?" with U+202E inserted after "test", U+200B and U+2066 appended, then padded with "x" to 2 100 bytes in UTF-8 (the fixture file writes the code points as `\u202E`, `\u200B`, `\u2066`)<br>• `t_herdr_omp` → done, since 14:31, msg "Split-pane layout plan written to PLAN.md", unseen<br>With `t_update_ui_plan` blocked and `t_zk_codex` done unseen that makes 4 items | Order: blocked oldest first (`t_fix_claude` 5m, `t_update_ui_plan` 2m), then done (`t_zk_codex` 38m, `t_herdr_omp` 1m). Header count `4`; 2 rows visible + `+2`. `t_fix_claude`'s row shows no U+202E/U+200B/U+2066, starts "Run cargo test -p zookeepr-app?", holds ≤ `limits.status_msg_max_bytes` bytes and ends in `…` on one line (AC-PANEL-23) |
| `s-attention-empty` | c3-main + `t_update_ui_plan` → working since 14:30; `t_zk_codex` seen → idle | Attention section absent; no rail badge; title `zookeepr` |
| `s-agents-overflow` | c3-main + 9 agent tabs. On `w_scrollback_log`: `t_a1` claude working "Trim scrollback ring" (since 14:31), `t_a2` codex idle (14:29). On `w_pty_spike`: `t_a3` omp working (14:27), `t_a4` pi idle (14:25). On `w_log_replay`: `t_a5` claude idle (14:19), `t_a6` codex working "Replay fixtures" (14:16). On `w_fix_pty`: `t_a7` pi idle (14:13). On `w_mc_main` (native): `t_a8` claude working "Upgrade to 1.21.4" (14:09). On `w_dot_main`: `t_a9` omp idle (14:01) | 14 agents (5 base + 9), 6 idle (`t_dot_pi`, `t_a2`, `t_a4`, `t_a5`, `t_a7`, `t_a9`): 40 % height cap + scroll; `+n idle` fold |
| `s-pinned` | c3-main with `pinned = true` on `t_update_ui_plan` (blocked) and `t_nvim` (a shell) | `Pinned` with those two above Attention; `t_update_ui_plan` in Attention and Agents as before, `t_nvim` in neither (AC-PANEL-59, 60) |
| `s-own-icons` | c3-main with `rocket` teal on `w_ui_mockups`, `penguin` iris on `w_fix_pty`, `palette` rose on `t_update_ui_plan`, `code` clay on `t_zsh`, both tabs pinned, and the colour sand on `p_dotfiles` | The icons before the names of the two worktrees, in the strip and in `Pinned`; Claude's logo in Attention and Agents; the folder of `dotfiles` in sand (AC-TREE-31, AC-TABS-46, AC-TREE-07) |
| `s-edit-tab` | s-own-icons + `dispatch tab.rename target t_zsh` | "Edit tab", `zsh` selected behind the tinted braces, the tab's folder below, the terminal's own icon in the first cell, braces and clay outlined (AC-MODAL-45) |
| `s-resuming` | c3-main + `t_login_codex` state resuming (title `codex (resuming)`); new tab `t_login_watch` on `w_login` (kind `command`, harness `shell`, title "cargo watch -x test", `command = "cargo watch -x test"`, `resume = "command_not_rerun"`: resumed as a fresh login shell); `click panel.tree.row:w_login` | ↻ glyph in the `resuming` colour; resumed marker. `t_login_watch` shows exactly one muted line `copy.resumed_command_note` with `cargo watch -x test` (AC-STATE-21) |
| `s-resume-failed` | c3-main + `t_login_codex` resume failed; select w_login | Failure line "could not resume — Enter: start fresh · Ctrl+Shift+W: close" (`[copy]`) |
| `s-notify` | The notification timeline of §7.11 | Triggers, the 5 s per-terminal rate limit, repeated statuses, payload templates, title and the notification click |
| `s-notify-no-toasts` | s-notify + `[app] show = "off"` | No toast at any step; title as in s-notify (AC-TRAY-16) |
| `s-cli-spawn` | c3-main + core wsl:Ubuntu emits a `terminal upsert` for `t_cli_codex` (codex, working, `w_fix_pty`, created by the CLI, `focus = false`) | Selection, active tab and focus are unchanged; the Agents list gains a row |
| `s-focus-requested` | s-cli-spawn + core emits `focus_requested {env "wsl:Ubuntu", worktree "w_fix_pty", terminal "t_cli_codex"}` | Selection moves to fix-pty / t_cli_codex; FakePlatform records a window activate |

### 7.5 Layout stress

| ID | Fixture | Purpose |
|---|---|---|
| `s-narrow` | c3-main at **900×700** with the panel visible | Panel + strip + terminal fit; truncation rules |
| `s-short-window` | c3-main at **1280×480** | The panel scrolls; search and the PROJECTS area stay reachable; Attention ≤ 2 rows |
| `s-panel-sections` | c3-main + `s-attention-overflow`'s deltas (4 Attention items) + `s-agents-overflow`'s 9 extra agent tabs; steps: `drag panel.split:agents dy = -120`, `capture "agents-up"`; `drag panel.split:agents dy = 400`, `capture "agents-min"`; `drag panel.split:attention dy = 400`, `capture "attention-max"`; `restart = true`, `capture "restored"`; `window = [1280, 480]`, `capture "short"`; `window = [1280, 800]`; `dblclick panel.split:agents`, `capture "agents-reset"`; `dispatch panel.reset_sections` | agents-up: Agents 120 px taller than its default 40 % cap, Projects shorter by the same amount. agents-min: Agents is its header plus one row. attention-max: Attention is content-sized with all 4 items and no `+N` (its cap is larger than its content), and Projects keeps at least its header plus 3 rows. restored: the same layout after the restart (`ui.json` `panel.attention_height`/`agents_height` set). short: Agents, then Attention shrink; the stored values are unchanged. agents-reset: Agents back to the 40 % default, `agents_height = null`. After the palette action both caps are `null` (AC-PANEL-42, AC-PANEL-43) |
| `s-line-height` | c3-main + `config.toml` `[terminal] line_height = 1.2` | Cells 8 × 20 px; the glyph rows sit 2 px lower than in c3-main's 8 × 17 cells (AC-TYPE-10) |
| `s-scale-125` | c3-main at scale **1.25** (image 1600×1000) | Hairlines, metrics, crisp glyphs |
| `s-scale-150` | c3-main at scale **1.5** (image 1920×1200) | same |
| `s-scale-200` | c3-main at scale **2.0** (image 2560×1600) | same |
| `s-ui-zoom` | c3-main + UI zoom 200 % (`ui.json` `"zoom": 5`, what the palette row `UI zoom: 200 %` stores) | Rail, panel and tab-strip text scale and their rows grow; no clipping and no overlap at 200 %; the terminal keeps its font size (AC-A11Y-09). UI zoom is set only from the palette's `UI zoom: N %` rows; `Ctrl+wheel` over the terminal, `Ctrl+=`/`Ctrl+-`/`Ctrl+0` and the `Zoom: N %` rows zoom the terminal font, exercised from c3-main |
| `s-long-names` | c3-main + a project `p_infra` "infrastructure-monorepo-platform-services" (`~/src/infrastructure-monorepo-platform-services`), group `g_long` "Long-running experiments and spikes", worktree `w_billing` alias "Migrate billing reconciliation to event sourcing", branch `feat/billing-reconciliation-event-sourcing-v2`, git `* ↑12 ↓3`, status working | Name and branch truncation order (branch first), counters never clipped |
| `s-tab-overflow` | c3-main + 15 extra shell tabs on `w_ui_mockups`, titles in order: "zsh 2", "cargo watch", "git log", "htop", "just dev", "tail core.log", "bacon", "lazygit", "python3", "make docs", "ssh build", "psql", "less PLAN.md", "watch df", "fish"; the last one is active | Horizontal scroll keeps the active tab fully in view (AC-TABS-22); the number of the others at the edge they are beyond (AC-TABS-35) |
| `s-tab-edges` | s-tab-overflow, then `tab.prev` eight times | A number at both edges, the left one with the sign of `t_update_ui_plan`, which is blocked (AC-TABS-35, 36) |
| `s-tab-edges-narrow` | s-tab-edges at 760 x 600 | One whole tab between the two numbers (AC-TABS-37) |
| `s-tab-pinned` | s-tab-overflow with `t_nvim` and `t_extra_03` pinned | Both stand still at the left, with a pin for the cross; one number at the right end (AC-TABS-43) |
| `s-tab-page` | c3-main, sidebar open, README.md opened from `t_update_ui_plan`, then `tab.next` | The file's tab between the agent's and the shell's, muted (AC-FILES-06) |
| `s-tab-long-title` | c3-main + `t_update_ui_plan` OSC title `⠋ Update the UI section of docs/PLAN.md to match the round 3 design notes` | Spinner prefix stripped; the title is capped at 40 characters (`Update the UI section of docs/PLAN.md to`), and the tab is ≤ max width with an ellipsis |
| `s-no-tabs` | c3-main + delta: remove `t_mc_pwsh`; step `click rail.env:native` (mc-modpack / `w_mc_main` becomes current, with no tabs; works with M1's flat project list) | The strip shows only `+`; the centre shows the text action "New tab" with `Ctrl+Shift+T` in its tooltip (`[copy]`) |
| `s-exited-tab` | c3-main + `t_zsh` exited with code 1; `click tabs.tab:t_zsh` | `[exited 1] · Enter restart · Ctrl+Shift+W close` |
| `s-term-scrolled` | c3-main, but `t_update_ui_plan` attaches with screen `c3-claude-history` (§3); then `wheel term lines = -20` | Terminal scrolled back 20 lines; the scroll thumb shows at the right edge (absent in c3-main) |

### 7.6 Environments and core states

| ID | Fixture | Purpose |
|---|---|---|
| `s-env-native` | c3-main + `click rail.env:native` | Panel "Windows": mc-modpack › main, tab `pwsh`. Rail usage shows only native readings: Claude `18%`, the most-constrained of its 5-hour 12 % and weekly 18 % windows; no Codex/Copilot (D49) |
| `s-wsl-stopped` | c3-main + `click rail.env:wsl:Arch` | Cached tree pkgbuilds › main in accessible muted text, no git counts; notice and banner "Arch is stopped", the banner with "Start Arch"; FakePlatform records no `wsl.exe` |
| `s-env-starting` | s-wsl-stopped + `click term.banner.action:Start Arch`; FakeCore wsl:Arch connects at +2 s; capture at +0.5 s and +2.5 s | Starting state, then connected |
| `s-disconnected` | c3-main + core wsl:Ubuntu `fail disconnect` at +0 s, reconnects keep failing; capture at +1 s | Frozen terminal dimmed by 60 %, input gated (keys produce no `terminal.send`), banner "⚠ core disconnected — reconnecting", title "zookeepr — reconnecting" |
| `s-disconnected-30s` | s-disconnected, capture at +31 s | "core not running · Enter: restart · see logs" |
| `s-degraded` | c3-main + wsl:Ubuntu `persistence = "degraded"` | Banner and env tooltip "⚠ terminals in Ubuntu won't survive closing WSL windows (no keepalive: interop unavailable)" |
| `s-conpty-degraded` | c3-main + native `conpty = "inbox"`; `hover rail.env:native` | `muted` "Status degraded (inbox ConPTY)" in the tooltip |
| `s-outer-kill-job` | c3-main + `click rail.env:native`; core native `fail outer_kill_job { launcher = "Visual Studio Code" }` (welcome `persistence = "degraded"`, warning `outer_kill_job`) | Banner and `rail.env:native` tooltip "Closing the program that started zookeepr interrupts your terminals. They resume on the next start." (`[copy] outer_kill_job`); no "can't start" text |
| `s-update` | c3-main as an app of version `0.1.0-alpha.3`; the tests answer its jobs: the release check with `0.1.0-alpha.4` (`Tabs keep their order.`, `It starts faster.`), the download with a failure | `rail.update` above the settings, the update card and its states (AC-RAIL-24, AC-STATE-27) |
| `s-update-pending` | c3-main + wsl:Ubuntu `proto = "current"`, a `welcome.build` different from the app's and `welcome.features = ["pty_holder"]`; FakeCore answers the guarded `core.restart {if_idle:true}` with `busy {live_terminals = 7, pending = 0}`; step: activate the banner action | First request: exactly one `core.restart {if_idle:true}`. Banner "Core update pending" with action "Restart core (7 terminals keep running)"; no `core.restart {if_idle:false}` until the action is activated, then exactly one |
| `s-update-pending-idle` | s-update-pending, but 0 live terminals and nothing pending: FakeCore answers the guarded restart with `ok` | One guarded request; no banner; no further restart request |
| `s-update-pending-work` | s-update-pending, but 0 live terminals and 1 queued resume: FakeCore answers `busy {live_terminals = 0, pending = 1}` | One guarded request; banner "Core update pending" with action "Restart core (0 terminals keep running)"; no unguarded restart before the action |
| `s-update-refused` | c3-main + wsl:Ubuntu hello answered `refused { code = "proto_mismatch", have = "N-2", live_terminals = 4 }` (management envelope only; no `features`: a core older than the PTY holder) | Banner "Core update pending" with action "Restart core (ends 4 terminals)"; the env still listed; until M5 the action is shown but not exercised |
| `s-safe-mode` | c3-main + wsl:Ubuntu welcome `start_class = "crash_loop"`; `t_update_ui_plan`, `t_login_codex`, `t_herdr_omp` and `t_dot_pi` are `lost`, not resumed | Banner "core crashed repeatedly — Resume all" |
| `s-second-launch` | c3-main + `minimized = true`; FakeCore native emits `app.activate` (from a second launch) | Window restored and focused; the second process logic returns exit 0 (unit) |
| `s-linux-ssd` | c3-main + `titlebar = "ssd"` (Linux compositor granted server-side decorations) | No caption buttons in the strip |
| `s-no-tray-host` | c3-main + `os = "linux"`, FakePlatformServices reports no StatusNotifierItem host; step: close the window (caption close) | The app quits (FakePlatform records the quit); FakeCore receives no `core stop`, so the cores keep running (D12) |

### 7.7 Usage

| ID | Fixture | Purpose |
|---|---|---|
| `s-usage-thresholds` | c3-main with two states. **A:** Claude 5-hour 79 %, Codex 5-hour 80 %, Copilot premium 89 %. **B:** Claude 90 %, Codex 100 %, Copilot 0 %. Other windows below these | 80 % / 90 % boundaries |
| `s-usage-error` | c3-main + the Codex reading replaced by error `stale_token` with no earlier value; `hover rail.usage:codex` | Value hidden; tooltip explains ("updates the next time Codex runs", `[copy]`) |
| `s-usage-none` | c3-main + no usage readings and every provider unavailable in wsl:Ubuntu | No usage icons in the rail |
| `s-usage-accounts` | c3-main with two states. **A:** Copilot `octo-made-up` premium 36 %, and as its other account `mona-made-up` chat 0 %, completions 91 %, read at 12:20. **B:** Copilot in error `missing_credentials` with the message "not signed in here; run copilot login" | Rail and popover of A: 36 % alone in the rail, two blocks in the popover; B: no number, the sentence |

### 7.8 Modals and dialogs

| ID | Fixture | Purpose |
|---|---|---|
| `s-edit-group` | c3-main + `dispatch group.edit target g_experiments` | "Edit group", name "Experiments", flask tinted teal; flask and teal outlined; no path info row |
| `s-edit-empty-name` | c3-edit-project + `keys "ctrl-a"`, `keys "backspace"`, `keys "enter"` | Empty-name error line (`[copy]`); the modal stays; no `project.rename` request |
| `s-glyph-codepoint` | c3-edit-custom-icon + `keys "ctrl-a"`, `type "U+F1617"`, `capture "uplus"`, `keys "ctrl-a"`, `type "f1617"`, `capture "hex"` | Both captures: single hit `md-language_rust` f1617, then "Choose image…" |
| `s-choose-image` | c3-edit-custom-icon + `chooser "fixtures/icons/split-16.png"`, `click modal.glyph.image`, then `click modal.btn:primary` | The fake file chooser opens filtered to PNG/SVG; the `modal.name` icon becomes `split-16.png` at 16 px, untinted (clay ignored); Save sends one `project.rename` with the image icon |
| `s-image-icon` | c3-main + `p_dotfiles` icon = image `fixtures/icons/split-16.png` (16×16; top 8 rows `#e06c75`, bottom 8 rows `#61afef`, opaque), colour `sage` | Shown untinted at 16 px; the colour applies only to glyph icons |
| `s-confirm-remove-worktree` | c3-main + `dispatch worktree.remove target w_fix_pty` | Destructive dialog: question title, one sentence, "Cancel" focused, verb + object action in `error` |
| `s-confirm-quit-stop-all` | c3-main + `action palette.open`, `type "Quit zookeepr"`, `keys "enter"` | Dialog; Cancel focused; the agents at work and the programs of the connected envs; on confirm FakeCore gets `core.stop` for each of them |
| `s-confirm-quit-stop-small` | `s-confirm-quit-stop-all` at 349×360, narrower than the minimum window | The dialog 317 px wide; `Quit` alone in a second line, right-aligned |
| `s-confirm-shell-child` | c3-main + `click tabs.tab:t_nvim` (`foreground_child = "nvim"`), `action tab.close` | Confirmation for a shell with a foreground child |

### 7.9 Tray and logo

| ID | Fixture | Purpose |
|---|---|---|
| `s-tray-light` | tray-only + `taskbar_theme = "light"` | Black Huddle 16 px variant; raster equals `zookeepr-tray-16.svg` pixel for pixel |
| `s-tray-dark` | tray-only + `taskbar_theme = "dark"` | White variant (inverted), pixel-exact |

### 7.10 M0 and font fixtures (synthetic, `base = "none"`)

| ID | Scene | Purpose |
|---|---|---|
| `s-gate-grid` | `#000` window sized to hold the whole grid: the Geist 13 px line "zookeepr gate" at (16, 16), then a static JetBrains Mono 13 px grid of 200×60 cells at (16, 40) filled with `ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789` repeated. Window = (16 + 200 × cell width + 16) × (40 + 60 × cell height + 16) logical px, with cell height `metrics.terminal.cell_height` = 17 px, so 1 076 px tall (1 632 × 1 076 at the 8 px cell width; the harness computes the exact size from the cell metrics and asserts the grid bounds lie inside the window) | M0.S3 render and readback; the 200×60 full-redraw fps (AC-PERF-10) is a `bench` on this window |
| `s-font-fixture` | Terminal-only window (no chrome), 1280×800 `#000`, rendered at each `ui-spec a11y.scales` value (1, 1.25, 1.5, 2). Rows:<br>(1) harness icons U+EC82 U+EC81 U+F0400 U+F03FF U+EA85 at 14 px<br>(2) powerline U+E0B0–U+E0B3<br>(3) box drawing `─│┌┐└┘├┤┬┴┼╭╮╯╰═║╔╗╚╝`<br>(4) blocks `▀▄█▌▐░▒▓`<br>(5) braille `⠁⠂⠄⡀⢀⣿`<br>(6) Nerd PUA in 1 cell (U+F0256) and 2 cells (U+F03D2) inside the terminal grid<br>(7) Geist 11/12/13/15 px at 400/500/600 "Projects 3 · 42%"<br>(8) JetBrains Mono regular + italic "feat/login ↑2 ↓1"<br>(9) ligature candidates `-> != == === <= >= =>` in the terminal grid, one glyph per cell | M0.B9 / M1.U1 / M1.U9; no missing glyphs; no ligatures (D23) |
| `s-no-system-fonts` | `c3-main` rendered twice: once with the production text system (system font discovery on: `CosmicTextSystem::new` on Linux, DirectWrite on Windows) and once with discovery returning no families (`CosmicTextSystem::new_without_system_fonts`) | The two images are pixel-identical, so nothing on screen comes from a system font (D28) |

### 7.11 `s-notify` notification timeline

Base `c3-main` with the window visible but **unfocused**; `w_ui_mockups` is current, so `t_update_ui_plan`'s tab is the visible one. Toasts follow the `[copy]` templates (AC-TRAY-17); the rate limit is `limits.notify_rate_limit_s` = 5 s per terminal, measured from the last toast that terminal actually raised. A toast fires on a transition into blocked or error, or into done while the tab is not focused; a repeated status without an intervening state is not a transition. There is no taskbar flash or urgency hint, and BEL raises nothing (scope review).

| t | Event | Toast | Title after | Why |
|---|---|---|---|---|
| +1 s | `t_update_ui_plan` working → blocked, msg "Allow edit to docs/PLAN.md?" | #1 blocked | `(1) zookeepr` | Transition while unfocused; payload equals the `f3-tray-toast` toast |
| +2 s | `t_update_ui_plan` → working | — | `zookeepr` | Not a trigger |
| +3 s | `t_update_ui_plan` → blocked (same msg) | suppressed | `(1) zookeepr` | Toast rate-limited (2 s after #1) |
| +3.5 s | `t_update_ui_plan` blocked again (same status and msg) | — | `(1) zookeepr` | Repeated status, not a transition |
| +4 s | `t_update_ui_plan` → working | — | `zookeepr` | Not a trigger |
| +6.5 s | `t_update_ui_plan` → blocked (same msg) | #2 blocked | `(1) zookeepr` | 5.5 s after #1 |
| +8 s | `t_herdr_omp` working → done, msg "Split-pane layout plan written to PLAN.md" | #3 done | `(1) zookeepr` | Finished while unfocused; other terminals are limited independently |
| +9 s | `t_login_codex` working → error, msg "Tool call failed: cargo test exited 101" | #4 error | `(2) zookeepr` | Error transition; unseen error counts as blocked |
| +12 s | FakePlatform focuses the window | — | `(2) zookeepr` | `t_update_ui_plan`'s tab is now visible in the focused window |
| +13 s | `t_herdr_omp` done → working | — | `(2) zookeepr` | Not a trigger |
| +13.5 s | `t_herdr_omp` → blocked, msg "Write the plan to PLAN.md?" | #5 blocked | `(3) zookeepr` | Tab hidden (`w_herdr_main` not current), so it fires with the window focused; 5.5 s after #3 |
| +14 s | `t_update_ui_plan` → working | — | `(2) zookeepr` | Not a trigger |
| +15 s | `t_update_ui_plan` → blocked (same msg) | — | `(3) zookeepr` | Its tab is visible in the focused window: no toast |
| +16 s | FakePlatform activates toast #5 | — | `(3) zookeepr` | Window shown and active; selects `wsl:Ubuntu` › herdr-app › main and focuses `t_herdr_omp` (AC-TRAY-18) |

Totals: 5 toasts. Payloads (title / body / attribution):

| Toast | Title | Body | Attribution |
|---|---|---|---|
| #1, #2 | ui-mockups waits for you | Allow edit to docs/PLAN.md? | Claude Code · zookeepr · WSL · Ubuntu |
| #3 | herdr-app is done | Split-pane layout plan written to PLAN.md | omp · herdr-app · WSL · Ubuntu |
| #4 | Login rework hit an error | Tool call failed: cargo test exited 101 | Codex · zookeepr · WSL · Ubuntu |
| #5 | herdr-app waits for you | Write the plan to PLAN.md? | omp · herdr-app · WSL · Ubuntu |

A main worktree is labelled with its project's name (§2), hence "herdr-app". The harness turns each `[[timeline]]` entry into an `advance` step to `t_ms` followed by the event:

```toml
id = "s-notify"
base = "base-c3"
available = "M3"

[window]
focused = false

[[delta]]
op = "set"
id = "t_update_ui_plan"
fields = { status = "working", since = "2026-12-13T14:31:00+00:00", msg = "Reading docs/PLAN.md" }

[[timeline]]
t_ms = 1000
core = "wsl:Ubuntu"
event = { kind = "status", terminal = "t_update_ui_plan", status = "blocked", msg = "Allow edit to docs/PLAN.md?" }
expect = { toast = "#1", title = "(1) zookeepr" }

[[timeline]]
t_ms = 2000
core = "wsl:Ubuntu"
event = { kind = "status", terminal = "t_update_ui_plan", status = "working" }
expect = { title = "zookeepr" }

[[timeline]]
t_ms = 3000
core = "wsl:Ubuntu"
event = { kind = "status", terminal = "t_update_ui_plan", status = "blocked", msg = "Allow edit to docs/PLAN.md?" }
expect = { toast = "suppressed", title = "(1) zookeepr" }

[[timeline]]
t_ms = 3500
core = "wsl:Ubuntu"
event = { kind = "status", terminal = "t_update_ui_plan", status = "blocked", msg = "Allow edit to docs/PLAN.md?" }
expect = { title = "(1) zookeepr" }

[[timeline]]
t_ms = 4000
core = "wsl:Ubuntu"
event = { kind = "status", terminal = "t_update_ui_plan", status = "working" }
expect = { title = "zookeepr" }

[[timeline]]
t_ms = 6500
core = "wsl:Ubuntu"
event = { kind = "status", terminal = "t_update_ui_plan", status = "blocked", msg = "Allow edit to docs/PLAN.md?" }
expect = { toast = "#2", title = "(1) zookeepr" }

[[timeline]]
t_ms = 8000
core = "wsl:Ubuntu"
event = { kind = "status", terminal = "t_herdr_omp", status = "done", msg = "Split-pane layout plan written to PLAN.md" }
expect = { toast = "#3", title = "(1) zookeepr" }

[[timeline]]
t_ms = 9000
core = "wsl:Ubuntu"
event = { kind = "status", terminal = "t_login_codex", status = "error", msg = "Tool call failed: cargo test exited 101" }
expect = { toast = "#4", title = "(2) zookeepr" }

[[timeline]]
t_ms = 12000
platform = { kind = "window_focus", focused = true }
expect = { title = "(2) zookeepr" }

[[timeline]]
t_ms = 13000
core = "wsl:Ubuntu"
event = { kind = "status", terminal = "t_herdr_omp", status = "working" }
expect = { title = "(2) zookeepr" }

[[timeline]]
t_ms = 13500
core = "wsl:Ubuntu"
event = { kind = "status", terminal = "t_herdr_omp", status = "blocked", msg = "Write the plan to PLAN.md?" }
expect = { toast = "#5", title = "(3) zookeepr" }

[[timeline]]
t_ms = 14000
core = "wsl:Ubuntu"
event = { kind = "status", terminal = "t_update_ui_plan", status = "working" }
expect = { title = "(2) zookeepr" }

[[timeline]]
t_ms = 15000
core = "wsl:Ubuntu"
event = { kind = "status", terminal = "t_update_ui_plan", status = "blocked", msg = "Allow edit to docs/PLAN.md?" }
expect = { title = "(3) zookeepr" }

[[timeline]]
t_ms = 16000
platform = { kind = "notification_activate", toast = "#5" }
expect = { focus = "term", selected = "wsl:Ubuntu/p_herdr_app/w_herdr_main/t_herdr_omp", title = "(3) zookeepr" }

[expect]
toasts = 5
```

The variant `s-notify-no-toasts` (§7.4) replays the same timeline with `[app] show = "off"`.


### 7.12 Agents page (`s4-skills`, `s4-skills-installed`)

Fixtures for the D47 page as the user changed it on 2026-12-22 (one setup per agent), `available = "M3"`. The mockup `docs/mockups/skills-page.html` (PNGs `s4-skills`, `s4-skills-installed`) still draws the skill alone and is not redrawn; element ids (TEST-PLAN §2.6) keep their names and the goldens stay advisory.

The `[[setup]]` rows are the harnesses of the page's environments and the state of each one's setup. FakeCore puts them as fake harnesses on the `PATH` of each connected environment's real core and brings their setup into that state before every run (`update_available`: the skill is missing; `modified`: the skill is edited), so the real root shows them; `tests/ui/skills.rs` also plays the page over a host with fake daemons that answer from the same rows.

- Base `base-c3`. Open the page with `action palette.open`, `type "manage agents"`, `keys "enter"`, from `term` focus (the invoker).
- Environments in rail order: `native` and `wsl:Ubuntu` connected, `wsl:Arch` stopped.

| Environment | Harness | Status in `s4-skills` | Action | Status in `s4-skills-installed` |
|---|---|---|---|---|
| `native` | `claude` | Set up | Remove | Set up |
| `native` | `codex` | Not set up | Set up | Set up |
| `wsl:Ubuntu` | `claude` | Setup outdated | Update setup | Set up |
| `wsl:Ubuntu` | `codex` | Edited by you | Remove (the session hook) | Edited by you |
| `wsl:Arch` | — | section shows only "Start Arch to set up its agents" | opens the palette start confirmation | unchanged |

Keyboard walk on `s4-skills` (AC-PANEL-39): focus starts on `skills.close`; `keys "down"` ×6 gives `skills.row.action:native:claude`, `skills.row.action:native:codex`, `skills.row.action:wsl:Ubuntu:claude`, `skills.row.action:wsl:Ubuntu:codex`, `skills.notice:wsl:Arch`, `skills.install_all`; one more `keys "down"` wraps to `skills.close`; `Tab` visits the same stops in the same order; `keys "escape"` returns focus to `term`. `expect.focus_ids` is those seven ids.

`s4-skills-installed` = `s4-skills` + `keys "down"` ×2, `keys "enter"` (Set up on `native`/`codex`), `keys "down"`, `keys "enter"` (Update setup on `wsl:Ubuntu`/`claude`): exactly two write requests, `setup.install {harnesses:["codex"]}` to `native` and `setup.install {harnesses:["claude"]}` to `wsl:Ubuntu`; none to `wsl:Arch`; one read each of `native` and `wsl:Ubuntu` on opening; FakePlatform records no `wsl.exe`.

```toml
id = "s4-skills"
available = "M3"
base = "base-c3"
scene = "app-root"
size = [1280.0, 800.0]
scales = [1.0]

# Installing writes into the core's homes: a delta that changes nothing gives this scenario a core of its own
# (`Fixture::core_key`), so no other scenario sees its harnesses.
[[delta]]
op = "set"
id = "p_zookeepr"
fields = { name = "zookeepr" }

[[setup]]
env = "native"
harness = "claude"
status = "installed"

[[setup]]
env = "native"
harness = "codex"
status = "not_installed"

[[setup]]
env = "wsl:Ubuntu"
harness = "claude"
status = "update_available"

[[setup]]
env = "wsl:Ubuntu"
harness = "codex"
status = "modified"

[[step]]
action = "palette.open"

[[step]]
type = "manage agents"

[[step]]
keys = "enter"

[expect]
focus = "skills.row.action:native:claude"
overlay = "none"
focus_ids = ["skills.close", "skills.row.action:native:claude", "skills.row.action:native:codex", "skills.row.action:wsl:Ubuntu:claude", "skills.row.action:wsl:Ubuntu:codex", "skills.notice:wsl:Arch", "skills.install_all"]
```

**Versions and updates** (AC-PANEL-53 to 56). A `[[setup]]` row may also carry `version` (what the fake harness says it is), `latest` (what its fake publisher answers; its updater installs it) and `updater = "waits"` (its updater never ends).

| Environment | Harness | Setup | `version` → `latest` |
|---|---|---|---|
| `native` | `claude` | Set up | 2.1.356 → 2.1.360 |
| `native` | `codex` | Not set up | 0.179.0, current |
| `wsl:Ubuntu` | `claude` | Setup outdated | 2.1.356 → 2.1.360 |
| `wsl:Ubuntu` | `codex` | Edited by you | 0.150.0 → 0.179.0, too old to report its status |

- `s-agent-updates` = `base-c3` with these rows, opened as `s4-skills`. `s-agent-updates-small` is the same at 420×420.
- `s-agent-updating` = the same rows with updaters that wait, + `click "skills.update_all"`: Claude Code reads `Updating…` in both environments, Codex in Ubuntu `Waiting…`; nothing reaches `wsl:Arch`.
- `s-agent-sessions` (AC-PANEL-57): the page over fake daemons (`tests/ui/skills/sessions.rs`). On `native` `claude` (2.1.356 → 2.1.360) has two idle sessions, `fix login` and `api`, and `main`, which nobody has written to; `codex` (0.178.0 → 0.179.0) one that works in a shell, `docs`; `omp` (19.4.1 → 19.8.10) one without a session, `notes`.
- `s-update-first` (AC-MODAL-39) = `base-c3` + a `core` event of `wsl:Ubuntu` that tells Claude Code (3 sessions) and Codex (1), both 2.1.356 → 2.1.360, as `asking`.
