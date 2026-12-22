# zookeepr UI acceptance criteria

Status: planning, 2026-12-14. Companion files: [`ui-spec.toml`](ui-spec.toml) (every value these criteria reference), [`TEST-PLAN.md`](TEST-PLAN.md) (harness, element ids, methods in detail) and [`FIXTURES.md`](FIXTURES.md) (sample data, fake daemon, fixed clock).
Sources: `docs/DECISIONS.md` (authoritative, `D<n>`), `docs/mockups/DESIGN-NOTES.md` (rules `R0`–`R18`, Do/Don't lines `DD1`–`DD17` as numbered in [Coverage](#do--dont-lines--ac-ids)), the round-3 mockups `docs/mockups/layout-c3.html` (`c3:<line>`) and `flows-v3.html` (`f3:<line>`), `docs/PLAN.md` §UI and `docs/ROADMAP.md` (milestones).

The implementation agent uses this file to validate its own work. Every criterion is binary. A criterion passes when its primary method passes; the secondary method, when given, must pass too.

**Status classes.** Each criterion's recorded result is exactly one of:
- `pass` / `fail`: the automated methods ran on the gating job and passed or failed.
- `human-pending`: a `manual` criterion (primary or secondary method `manual`, including WSL-manual steps) whose automated parts pass but whose human evidence is not yet recorded. The agent never records it as `pass`. It becomes `pass` only when the matching MAN-* checklist result (OS build, compositor, date, person) is recorded in `docs/checklists/release-evidence.md`, and that record is required before the release gate of the criterion's milestone.
- `advisory`: a `golden` criterion whose baseline is not yet approved in `APPROVALS.toml` (TEST-PLAN §5). It never fails while advisory; after approval it is `pass`/`fail`. Advisory results must be resolved (approved or the render fixed) before the M5 release gate.

`skipped(backend)` is a per-job note, not a result: a criterion skipped on one CI job takes its result from the gating job that runs it (TEST-PLAN §7). Criteria whose status class can be `human-pending` or `advisory` are listed under [Status class](#status-class).

**Withdrawn.** A criterion whose statement reads `Withdrawn (scope review)` was cut by the user's scope review (`docs/DECISIONS.md`). It keeps its ID, is never renumbered or reused, has no scenario, method or milestone, is not run, and is excluded from the counts and from every coverage table.

## Conventions

**Fields.** `ID` is `AC-<AREA>-<nn>`. `Statement` is the observable pass condition; backticked dotted names such as `metrics.rail.width` or `colors.fill_selected` are keys in `ui-spec.toml`, and tests load them from there. `Scenario` lists the scenario ids the criterion runs on (all of them must pass). `Verify` is the primary method, then an optional secondary. `Source` cites the requirement; "derived" marks behaviour inferred from a rule rather than stated (see [Conflicts and gaps](#conflicts-and-gaps)). `Milestone` is the ROADMAP milestone whose tasks make the criterion testable; a criterion is enforced from that milestone on. A criterion runs on each listed scenario from the later of its own milestone and that scenario's availability (`Avail.` in [Scenarios](#scenarios)). Every criterion lists at least one scenario available at its own milestone, and its statement asserts no content that lands in a later milestone; `just ui-coverage` lints both.

**Methods.** `unit` view-model or logic test, no rendering. `probe` renders the scenario with GPUI `window.render_to_image()` (real GPU readback; Linux CI on Vulkan software rendering, as Herdr's `tests/shot_pixels.rs` does) and asserts pixel colours or geometry at coordinates computed from element bounds. `scan` checks whole images or regions. `layout` asserts element bounds from the layout tree (debug selectors). `interact` drives scripted keys and mouse on a test window, then asserts state and/or a render. `golden` is a perceptual diff against an approved baseline PNG with `limits.golden_yiq_threshold`, `limits.golden_max_diff_fraction` and `limits.golden_max_cluster_px`; goldens are advisory until the user approves the baselines (the mockup PNGs are the reference the user approves against, not the baselines themselves). `a11y` contrast math, focus order and accessible names. `text` renders the scenario through the harness (any backend, `no-gpu` included) and asserts on its text dump (below). `perf` counts wakeups, timers and frames in the harness under the fake clock; it is short and deterministic. `bench` is a real-time measurement on a release build in the release `just perf` harness (`crates/zookeepr-app/tests/perf_budgets.rs`, `#[ignore]` in `cargo test`, AC-BUD rows in `docs/acceptance/usage-build.md`); it is outside the UI suite and its runtime budget. `manual` only where automation is impossible; the statement is the checklist step.

**Regions.** A *chrome region* is every window pixel except: the terminal cell grid inside `term` padding, image icons, `modal.picker.sv`/`modal.picker.hue`, and anything the OS draws. Colour checks (`scan`) apply to chrome regions. A pixel *matches* a colour within `limits.probe_channel_tolerance`; anti-aliased pixels are accepted when they lie within `limits.scan_blend_distance` of a blend of two allowed colours; a pixel is *hued* when max−min channel exceeds `limits.chroma_neutral_max`. Probes sample flat interiors, never anti-aliased edges. *Swatch masks* are the `modal.color:*` cells and the `modal.picker.hex` preview dot: they show swatch or custom colours by design (AC-MODAL-08, AC-MODAL-17). Colour classification order: a pixel explained by an allowed colour or a documented blend (anti-aliasing between two allowed colours, `colors.scrim_opacity` or `colors.disconnected_dim_opacity` applied to an allowed colour) is that colour or blend; forbidden-colour matching applies only to unblended flat fills that nothing documented explains.

**Text dump.** For `text` copy and typography checks, each rendered scenario exports `Shot.text_runs` (TEST-PLAN §3.8): every chrome text run with string, element id, role, family, size, weight, colour token and bounds, recorded by the `ui_text` seam and cross-checked against the lines the instrumented text system actually shaped in that frame. "Painted text" in a statement means the runs of this dump that are visible (non-empty bounds inside their content mask) and were shaped.

**Element and fixture ids** are defined in `TEST-PLAN.md` (`rail.env:<env>`, `panel.tree.row:<id>`, `tabs.tab:<t-id>`, `palette.row:<key>`, `modal.*`, `dialog.*`, `usage.popover`, `term.banner:<kind>` …) and `FIXTURES.md` (`native`, `wsl:Ubuntu`, `wsl:Arch`; `p_zookeepr`, `g_experiments`, `w_ui_mockups`, `w_login`, `t_update_ui_plan` …).

## Scenarios

Every scenario uses a deterministic fixture: the mockups' sample data, a fixed clock, a fake daemon per environment, no real PTYs, networks or homes, and a 1280×800 window at scale 1 unless stated. `FIXTURES.md` is the single source of scenario data: the State and Delta columns below are summaries derived from it, and any count, value or id in a criterion that names a scenario comes from that scenario's fixture. On a mismatch the fixture wins and this file is corrected.

**Availability.** `Avail.` is the milestone from which a scenario can be built (its fixture loads and every step's action exists) and reaches the state its row describes. Base scenarios (`c3-main`, `c3-collapsed`, `f3-empty`) are available from M1 and render whatever surfaces exist at the current milestone: before M3 they draw no status glyphs, before M4 no usage buttons. Generic rules ("all mockup scenarios", "every scenario") run at milestone M over every scenario whose `Avail.` ≤ M, so their coverage expands as surfaces land. `FIXTURES.md` scenario files carry the same value as `available`; `just ui-coverage` fails when the two differ.

### Mockup scenarios (reference PNGs in `docs/mockups/png/`)

| Scenario | Mockup | Window | Avail. | State |
|---|---|---|---|---|
| `c3-main` | `layout-c3.html` | 1280×800 | M1 | Default state: terminal focused, `w_ui_mockups` current, its Claude Code session blocked on a permission prompt. Base scenario: draws only the surfaces of the current milestone. |
| `c3-filter` | `layout-c3.html` | 1280×800 | M2 | Panel filter `log`: matching worktrees, muted ancestors, bright matched characters. |
| `c3-usage` | `layout-c3.html` | 1280×800 | M4 | Usage popover opened from the Claude percentage in the rail. |
| `c3-collapsed` | `layout-c3.html` | **900×700** | M1 | Panel collapsed; rail stays; current worktree label at the left of the tab strip. Base scenario like `c3-main`. |
| `c3-keyboard` | `layout-c3.html` | 1280×800 | M2 | Panel has keyboard focus: cursor outline on `w_fix_pty`, `w_ui_mockups` still filled. |
| `c3-rename` | `layout-c3.html` | 1280×800 | M2 | New group in zookeepr with a duplicate name: red hairline and one-line error. |
| `c3-edit-project` | `layout-c3.html` | 1280×800 | M2 | Edit project on zookeepr: name focused, current icon (owl) and colour (clay) outlined. |
| `c3-edit-worktree` | `layout-c3.html` | 1280×800 | M2 | Rename worktree on Login rework: alias selected, branch on the info line. |
| `c3-edit-custom-icon` | `layout-c3.html` | 1280×800 | M2 | Custom icon search `rust` over the full Symbols Nerd Font set, image option last. |
| `c3-edit-custom-color` | `layout-c3.html` | 1280×800 | M2 | Custom colour `#7fb4ca`: SV square, hue strip, hex field; icon follows. |
| `f3-palette` | `flows-v3.html` | 1280×800 | M2 | Command palette filtered by `work`: worktree actions with chords, then one worktree. |
| `f3-new-worktree` | `flows-v3.html` | 1280×800 | M2 | New worktree `login-fix`: Create rows, then local and remote branches in one list. |
| `f3-new-worktree-agent` | `flows-v3.html` | 1280×800 | — | **Superseded** (user, 2026-12-14): a new worktree opens a shell tab, with no program or prompt step (`s-new-worktree-shell`). Not built; its PNG is no baseline and no criterion uses it. |
| `f3-reuse` | `flows-v3.html` | 1280×800 | M2 | `feat/login` already checked out: Open worktree instead of create. |
| `f3-go-to-session` | `flows-v3.html` | 1280×800 | M3 | Go to session `plan` across environments. |
| `f3-confirm` | `flows-v3.html` | 1280×800 | M3 | Close a working agent: question, one sentence, Cancel focused, Close tab in red. |
| `f3-empty` | `flows-v3.html` | 1280×800 | M1 | First run with no projects. |
| `s4-skills` | `skills-page.html` (in progress; PNG `s4-skills`) | 1280×800 | M3 | Agent skills page opened from the palette: per-environment sections with target rows in all four statuses, and a stopped `wsl:Arch` section. Stub until the mockup is final. |
| `s4-skills-installed` | `skills-page.html` (in progress; PNG `s4-skills-installed`) | 1280×800 | M3 | The same page after Install and Update; the "Modified by you" row is unchanged. Stub until the mockup is final. |
| `f3-tray-toast` | `flows-v3.html` | 2 × 1280×800 (OS surfaces) | M3 | Tray menu and blocked toast with the window closed. Both are drawn by the OS; automation covers the menu model, toast payload and route, rasters and behaviour; visuals are a manual check. The tray menu alone is available from M1 as `s-tray-only`. |

### Extra scenarios

Each is a base scenario plus a delta. Counts, ids and values are those of the scenario's fixture (`FIXTURES.md` §7).

| Scenario | Base | Avail. | Delta |
|---|---|---|---|
| `s-reduced-motion` | `c3-main` | M3 | `ui.reduce_motion = true`. |
| `s-os-reduced-motion` | `c3-main` | M3 | Fake platform reports OS reduced motion; `ui.reduce_motion = false`; at +2 s the OS setting turns off. |
| `s-spinner-steps` | `c3-main` | M3 | The focused window's turning working glyph: its animated sprite and captures at +125, +333, +500 and +1000 ms. |
| `s-unfocused` | `c3-main` | M1 | Window visible but unfocused. |
| `s-minimized` | `c3-main` | M1 | Window minimized. |
| `s-tray-only` | `c3-main` | M1 | Window closed to tray (zero windows); fake daemons keep emitting events. |
| `s-no-tray-host` | `c3-main` | M1 | Linux with no StatusNotifierItem host; then the window is closed. |
| `s-first-frame` | `c3-main` | M1 | Capture of the first frame the app renders after launch, before FakeCore sends the snapshot. Presentation and its timing are measured on release builds (AC-BUD-04). |
| `s-no-system-fonts` | `c3-main` | M1 | System font discovery returns no families. |
| `s-gate-grid` | — | M0 | Synthetic M0.S3 scene: one Geist line and a static 200×60 JetBrains Mono grid in a window sized to hold the whole grid. |
| `s-font-fixture` | — | M0 | Terminal-only window with the M0.B9 font fixture (harness icons, box drawing, block, braille, powerline, PUA at 1 and 2 cells, ligature candidates), run at each `a11y.scales` value. |
| `s-panel-resize` | `c3-main` | M1 | Drag `panel.resize` by +240 px from 220, then by −300 px; restart the app; then palette Reset panel width. |
| `s-hover-row` | `c3-main` | M2 | Pointer over `panel.tree.row:w_fix_pty`. |
| `s-hover-project` | `c3-main` | M2 | Pointer over `panel.tree.row:p_herdr_app`. |
| `s-hover-tab` | `c3-main` | M1 | Pointer over `tabs.tab:t_zsh`. |
| `s-hover-status` | `c3-main` | M3 | Pointer over `tabs.tab.glyph:t_update_ui_plan`. |
| `s-hover-header` | `c3-main` | M2 | Pointer over the Projects header. |
| `s-mouse-click-row` | `c3-keyboard` | M2 | Mouse click on `panel.tree.row:w_fix_pty`. |
| `s-keyboard-walk` | `c3-main` | M4 | Scripted walk (FIXTURES §7.2): the Tab cycle through every focus stop, list keys in the tree, agents list and tab strip, a tree reorder, the usage popover, the palette, an Edit modal (name, icon grid, colour row, buttons) and a remove dialog. Focus and a frame are recorded after every step, and the visited element ids are compared with the fixture's expected list. |
| `s-walk-tree` | `c3-main` | M2 | The tree segment of `s-keyboard-walk`: tree focus, ↑/↓, fold, reorder with `Ctrl+Shift+↑`/`↓`, Enter, `Escape`. |
| `s-walk-modal` | `c3-edit-project` | M2 | The Edit-modal segment of `s-keyboard-walk`: name → icon grid (arrows) → colour row (arrows) → Cancel → Save, then `Escape`. |
| `s-invoker-tree` | `c3-keyboard` | M2 | Overlays opened from a focused tree row (palette; Edit project through the palette; the remove dialog through `Delete`), each cancelled with `Escape`. |
| `s-filter-focus-empty` | `c3-main` | M2 | `Ctrl+Shift+F`, empty query. |
| `s-filter-nomatch` | `c3-main` | M2 | Filter query `zzz`. |
| `s-filter-project` | `c3-main` | M2 | Filter query `herdr` (matches a project name). |
| `s-palette-empty` | `c3-main` | M1 | Palette open with an empty query. |
| `s-palette-nomatch` | `c3-main` | M1 | Palette query `qqq`. |
| `s-go-to-project` | `c3-main` | M2 | Palette Go to project with an empty query: projects of `native`, `wsl:Ubuntu` and the cached `wsl:Arch`. |
| `s-new-tab-chooser` | `c3-main` | M3 | `Ctrl+Shift+T`; Pi is not on PATH (`harnesses` without `pi`); last used kind is Claude Code; Down then Enter creates a Codex tab, and a second `Ctrl+Shift+T` preselects Codex. |
| `s-quick-launch` | `c3-main` | M3 | Pi is not on PATH; terminal `t_update_ui_plan` focused; `Ctrl+Shift+2`, type `hi`; then `Ctrl+Shift+5`, `Escape`; then `[keys] "tab.new_claude" = "none"` and `Ctrl+Shift+2` again. |
| `s-rename-tab` | `c3-main` | M1 | Palette `Rename tab…` on `t_zsh`, type `build`, Enter; then `Rename tab…` again with `Escape`. |
| `s-rail-settings` | `c3-main` | M1 | Click `rail.config`: the settings page over an empty `config.toml`. |
| `s-go-to-session-message` | `c3-main` | M3 | `Ctrl+Shift+O`, query `token refresh`. |
| `s-hidden-distro` | `c3-main` | M1 | `config.toml` `[environments] hidden = ["wsl:Arch"]`; fake WSL discovery also reports `docker-desktop` and `docker-desktop-data`. |
| `s-config-reload` | `c3-main` | M1 | Config file rewritten with `[keys] "tab.new" = "Ctrl+Shift+Y"` and `hidden = ["wsl:Arch"]`; FakePlatform focus event; a second focus event with the file unchanged; file rewritten again and palette `Reload config`. |
| `s-config-problem` | `c3-main` | M5 | `config.toml` with a wrong `font_size` and an unknown key. |
| `s-settings` | `c3-main` | M5 | Click `rail.config` over a `config.toml` with a font size, a shell path, a hidden distro and a shortcut. |
| `s-settings-small` | `c3-main` | M5 | `s-settings` in a 420×420 window; `200` typed as the font size, Enter. |
| `s-settings-broken` | `c3-main` | M5 | Click `rail.config` over a `config.toml` that does not parse. |
| `s-settings-record` | `c3-main` | M5 | `s-settings`, `End`, Enter on the last shortcut, then `Ctrl+Shift+W`, which `Close tab` has. |
| `s-new-worktree-from` | `f3-new-worktree` | M2 | Enter on `Create branch login-fix from…`. |
| `s-new-worktree-shell` | `f3-new-worktree` | M2 | Enter on `Create branch login-fix from origin/main`; FakeCore answers `worktree.create` with the new worktree `w_login_fix`. |
| `s-line-height` | `c3-main` | M1 | `config.toml` `[terminal] line_height = 1.2`. |
| `s-panel-sections` | `c3-main` | M3 | `s-attention-overflow`'s 4 Attention items and `s-agents-overflow`'s 9 extra agents. Drag `panel.split:agents` up by 120 px, then down by 400 px; drag `panel.split:attention` down by 400 px; restart the app; window to 1280×`metrics.window.short_height` and back; double-click `panel.split:agents`; palette `Reset panel sections`. |
| `s-branch-families` | `c3-main` | M2 | `p_herdr_app` gains four ungrouped worktrees on `feat/*` and `fix/*` branches. |
| `s-all-statuses` | `s-branch-families` | M3 | Tabs covering working, blocked, unseen error, unseen done, idle, resuming and no status; `p_dotfiles` collapsed with its agent `t_dot_pi` blocked. |
| `s-attention-overflow` | `c3-main` | M3 | Two blocked agents (`t_fix_claude` since 14:27, `t_update_ui_plan` since 14:30) and two done-unseen agents (`t_zk_codex`, `t_herdr_omp`); `t_fix_claude`'s message carries bidi and invisible characters and is longer than `limits.status_msg_max_bytes`. |
| `s-attention-empty` | `c3-main` | M3 | No blocked or done-unseen agents (`t_update_ui_plan` working, `t_zk_codex` seen); working agents remain. |
| `s-agents-overflow` | `c3-main` | M3 | 14 agents (5 base + 9 added), 6 of them idle. |
| `s-short-window` | `c3-main` | M3 | Window 1280×`metrics.window.short_height`. |
| `s-narrow` | `c3-main` | M1 | Window 900×700 with the panel visible. |
| `s-scale-125` | `c3-main` | M1 | Scale factor 1.25. |
| `s-scale-150` | `c3-main` | M1 | Scale factor 1.5. |
| `s-scale-200` | `c3-main` | M1 | Scale factor 2.0. |
| `s-ui-zoom` | `c3-main` | M1 | UI zoom factor 2.0 (200 %) set in `ui.json`. |
| `s-long-names` | `c3-main` | M2 | A project, group and aliased worktree with very long names and branch. |
| `s-tab-overflow` | `c3-main` | M1 | 18 tabs in `w_ui_mockups` (3 base + 15 shell tabs); the last one is active. |
| `s-tab-long-title` | `c3-main` | M1 | Active tab OSC title of 71 characters prefixed with a braille spinner glyph and a space. |
| `s-term-scrolled` | `c3-main` | M1 | Terminal scrolled back 20 lines. |
| `s-no-tabs` | `c3-main` | M1 | `native` selected with `t_mc_pwsh` removed: the current `mc-modpack` (worktree `w_mc_main`) has no tabs. |
| `s-exited-tab` | `c3-main` | M1 | `t_zsh` exited with code 1, then selected. |
| `s-wsl-stopped` | `c3-main` | M1 | `wsl:Arch` selected (stopped) with a cached snapshot. |
| `s-env-starting` | `c3-main` | M1 | `wsl:Arch` started from its notice; fake connect pending (no `welcome` yet), then connected at +2 s. |
| `s-env-native` | `c3-main` | M1 | `native` (Windows) selected, with its own usage readings (Claude 5-hour 12 %, weekly 18 %). |
| `s-disconnected` | `c3-main` | M1 | Fake bridge for `wsl:Ubuntu` hits EOF at +0 s; reconnects keep failing; capture at +1 s. |
| `s-disconnected-30s` | `s-disconnected` | M1 | Capture at +31 s, past `limits.disconnected_fallback_s`. |
| `s-degraded` | `c3-main` | M1 | `wsl:Ubuntu` reports `persistence: "degraded"`. |
| `s-update-pending` | `c3-main` | M5 | `wsl:Ubuntu` build differs from the app (same protocol) with 7 live terminals; the guarded `core.restart {if_idle:true}` answers `busy {live_terminals:7, pending:0}`. |
| `s-update-pending-idle` | `c3-main` | M5 | As `s-update-pending`, with 0 live terminals and nothing pending; the guarded restart answers `ok`. |
| `s-update-pending-work` | `c3-main` | M5 | As `s-update-pending`, with 0 live terminals and 1 queued resume; the guarded restart answers `busy {live_terminals:0, pending:1}`. |
| `s-update-refused` | `c3-main` | M1 | `wsl:Ubuntu` refuses the handshake (`proto_mismatch`, proto N−2, `live_terminals:4`). |
| `s-safe-mode` | `c3-main` | M3 | Core reports safe mode (crash loop); four agents are `lost`, not resumed. |
| `s-resuming` | `c3-main` | M3 | `t_login_codex` resuming after a crash, plus the resumed command tab `t_login_watch`; `w_login` selected. |
| `s-resume-failed` | `c3-main` | M3 | `t_login_codex`'s resume failed; `w_login` selected. |
| `s-outer-kill-job` | `s-env-native` | M1 | The native core started inside a kill-on-close launcher job reports `persistence:"degraded"` with the warning `outer_kill_job`. |
| `s-conpty-degraded` | `c3-main` | M1 | Native core reports inbox ConPTY; pointer over `rail.env:native`. |
| `s-usage-thresholds` | `c3-main` | M4 | Two states of readings at the 80 % / 90 % boundaries. |
| `s-usage-error` | `c3-main` | M4 | Codex reading in `stale_token` error. |
| `s-usage-none` | `c3-main` | M4 | No usage readings and every provider unavailable in `wsl:Ubuntu`. |
| `s-image-icon` | `c3-main` | M2 | `p_dotfiles` icon set to the 16 px PNG fixture `split-16.png` and colour sage. |
| `s-choose-image` | `c3-edit-custom-icon` | M2 | Choose image… → the fake file chooser returns `split-16.png`; then Save. |
| `s-edit-group` | `c3-main` | M2 | Edit group on `g_experiments`. |
| `s-edit-empty-name` | `c3-edit-project` | M2 | Name cleared, then Enter. |
| `s-glyph-codepoint` | `c3-edit-custom-icon` | M2 | Glyph query `U+F1617` (capture), then `f1617` (capture). |
| `s-confirm-remove-worktree` | `c3-main` | M2 | Remove worktree on `w_fix_pty`. |
| `s-confirm-quit-stop-all` | `c3-main` | M1 | Quit and stop all terminals from the palette. |
| `s-confirm-shell-child` | `c3-main` | M1 | Close `t_nvim` (shell with a foreground child). |
| `s-cli-spawn` | `c3-main` | M3 | Fake daemon emits a new agent tab in `w_fix_pty` created by the CLI without `--focus` while keys are typed. |
| `s-focus-requested` | `s-cli-spawn` | M3 | Same tab created with `--focus` (`focus_requested`). |
| `s-notify` | `c3-main` | M3 | Window unfocused; scripted status timeline (FIXTURES §7.11): blocked, working, blocked within 5 s, a repeated blocked status, blocked after 5 s, done while unfocused, error, a blocked transition on a hidden tab after focusing, one on the visible tab, then a notification click. |
| `s-notify-no-toasts` | `s-notify` | M3 | Same timeline with `notify.os_toasts = false`. |
| `s-tray-dark` | `s-tray-only` | M1 | Windows taskbar dark (`SystemUsesLightTheme = 0`). |
| `s-tray-light` | `s-tray-only` | M1 | Windows taskbar light (`SystemUsesLightTheme = 1`). |
| `s-linux-ssd` | `c3-main` | M1 | Linux compositor grants server-side decorations. |
| `s-second-launch` | `c3-main` | M1 | Window minimized; a second `zookeepr-app` launch sends `app.activate`. |

## Criteria

### TOK · Tokens and theme

| ID | Statement | Scenario | Verify | Source | Milestone |
|---|---|---|---|---|---|
| AC-TOK-01 | Every chrome-region pixel is `colors.bg` or lies within `limits.scan_blend_distance` of a blend of two allowed colours: `colors.chrome_neutrals`, the six `status.*.color`, `status.error.color`-coloured text, the colour in effect (swatch or custom) for a visible project/group icon, the `swatches.*` colours inside the swatch masks (`modal.color:*` cells, `modal.picker.hex` preview dot), and their scrim-dimmed values. | all mockup scenarios except `f3-tray-toast` | scan | D27, R0, DD11, DD12 | M1 |
| AC-TOK-02 | No unblended flat chrome fill (a run of at least 3×3 device px of one colour outside glyph boxes and swatch masks) matches any `colors.forbidden` entry (deleted `--surface`, `--warn`, `--crit`, `--selection-bg`, legacy `--faint`, and the round-2 off-palette hues and greys) within `limits.probe_channel_tolerance`. A pixel that a documented blend explains is classified as that blend first (Conventions, Regions): for example, `colors.line` under the scrim (≈ `#0b0b0b`) is not a match for the forbidden `#0c0c0c`. | all mockup scenarios except `f3-tray-toast` | scan | R0, DESIGN-NOTES §2 tropes 2, 3, 13 | M1 |
| AC-TOK-03 | Flat interiors of `rail`, `panel`, the `tabs` gaps, `term` padding and every overlay (`usage.popover`, `modal`, `dialog`, `palette`, `tooltip`) equal `colors.bg` exactly. | `c3-main`, `s-palette-empty`, `s-confirm-shell-child`, `c3-usage`, `c3-edit-project`, `f3-palette`, `f3-confirm` | probe | D27, R0, R12, R13, R14 | M1 |
| AC-TOK-04 | Every non-black flat area of at least 8×8 px in a chrome region, outside the swatch masks, equals `colors.fill_hover`, `colors.fill_selected` or `colors.input_selection` (or its scrim-dimmed value); no other fill exists. The swatch dots required by AC-MODAL-08 and AC-MODAL-17 are the only exempt flat colour areas. | `c3-main`, `c3-filter`, `c3-usage`, `c3-collapsed`, `c3-keyboard`, `c3-rename`, `c3-edit-project`, `c3-edit-worktree`, `c3-edit-custom-icon`, `c3-edit-custom-color`, `f3-palette`, `f3-new-worktree`, `f3-reuse`, `f3-go-to-session`, `f3-confirm`, `f3-empty`, `s-hover-row` | scan | R0 ("the only non-black areas"), R1, R2 | M1 |
| AC-TOK-05 | The panel head bottom hairline and the tab strip bottom hairline are one continuous row of `colors.line` at y = `metrics.panel.head_height` − 1, broken only under the active tab; the rail right hairline (x = `metrics.rail.width`) and the panel right hairline run the full window height. | `c3-main` | probe | R0 (32 px alignment), R7, D26 | M1 |
| AC-TOK-06 | Every hairline is exactly `metrics.hairline` px: the pixel rows (or columns) on both sides of each sampled hairline are not `colors.line` (no doubled lines). | `c3-main`, `c3-usage` | probe | D27, R0 | M1 |
| AC-TOK-07 | Hairline snapping (`metrics.hairline_snap`, the one rule shared with TEST-PLAN §3.1 `probe_hairline` and MAN-DPI): at every scale each hairline's edges snap to device pixels and it renders as a solid run of round(scale) device pixels of `colors.line` (1 at 1.25, 2 at 1.5, 2 at 2.0), with no partial-intensity neighbour rows or columns. | `s-scale-125`, `s-scale-150`, `s-scale-200` | probe | D27, PLAN §Rendering pipeline 3 | M5 |
| AC-TOK-08 | The outer edge of `usage.popover`, `modal`, `dialog` and `palette`, and the border of every unfocused `modal.btn`/`dialog.btn`, samples as `colors.line_strong` at the midpoint of each side. A focused button's border is `colors.fg_strong` instead (AC-MODAL-28, AC-A11Y-04). | `s-palette-empty`, `s-confirm-shell-child`, `c3-usage`, `c3-edit-project`, `f3-confirm`, `f3-palette` | probe | R0, R12, R13, R14 | M1 |
| AC-TOK-09 | No shadow: in the 12 px band outside every overlay edge, each pixel equals the same coordinate in the matched base render (the frame captured just before the step that opened the overlay) with only the specified scrim applied (× (1 − `colors.scrim_opacity`) for the palette, Edit modal and dialogs; unchanged for `usage.popover`), within `limits.probe_channel_tolerance`. The bounds of the overlay's trigger and of the element that lost focus are excluded. | `s-palette-empty`, `s-confirm-shell-child`, `c3-usage`, `c3-edit-project`, `f3-palette`, `f3-confirm` | scan | D27, R12, DESIGN-NOTES §2 skip list | M1 |
| AC-TOK-10 | No gradient: every flat fill region (rows, rail buttons, overlays, buttons) has zero colour variance over its non-text, non-icon interior; the only multi-colour area in the app is `modal.picker.sv` and `modal.picker.hue`. | all mockup scenarios except `f3-tray-toast` | scan | D27, c3:152 | M1 |
| AC-TOK-11 | Corner radius never exceeds `metrics.radius_max`: on every overlay, rail button and button, the pixels at (left + `metrics.radius_max`, top) and (left, top + `metrics.radius_max`) already equal the edge colour. | `c3-main`, `s-confirm-shell-child`, `c3-usage`, `c3-edit-project`, `f3-confirm` | probe | R12 | M1 |
| AC-TOK-12 | Style audit: every padding, margin and gap in the chrome element tree is in `metrics.spacing` ∪ `metrics.spacing_exceptions`. | `c3-main`, `s-palette-empty`, `c3-edit-project`, `f3-palette` | unit | R0, DD12, DESIGN-NOTES §2 trope 13 | M1 |
| AC-TOK-13 | Withdrawn (scope review): `[theme]` overrides. There are no theme, harness-icon, font-family, blink, ligature, line-height or fps switches (D29). | — | — | — | — |
| AC-TOK-14 | Text selected inside an input (`modal.name` on open in Rename worktree) is backed by `colors.input_selection`; the selection rect has no other fill. | `c3-edit-worktree` | probe | R0 | M2 |
| AC-TOK-15 | While the palette, an Edit modal or a dialog is open, the whole window (rail, panel, tabs, terminal) is covered by the scrim: a base pixel of `colors.fill_selected` reads `fill_selected × (1 − colors.scrim_opacity)` ±1 and `colors.bg` stays `#000`. | `s-palette-empty`, `s-confirm-shell-child`, `f3-palette`, `c3-edit-project`, `f3-confirm` | probe | D27, R14 | M1 |
| AC-TOK-16 | The first frame the app renders after launch (harness capture before the snapshot arrives) has every pixel equal to `colors.bg` (no white or grey flash). The harness renders offscreen and cannot observe presentation, so the presented first frame is the secondary check: the release trace of AC-BUD-04 shows no non-black frame before the first `bg` present. | `s-first-frame` | probe, bench | D25, PLAN §Performance budgets (first frame, black) | M1 |

### TYPE · Typography and fonts

| ID | Statement | Scenario | Verify | Source | Milestone |
|---|---|---|---|---|---|
| AC-TYPE-01 | Text-run audit: every chrome text run uses `type.ui`, except roles `branch`, `git_counters`, `path` and `glyph_codepoint` (`type.mono`); no chrome text run holds an icon glyph (Private Use Area): chrome icons are `[icons]` SVG assets (D28 as amended 2026-12-17). | all mockup scenarios except `f3-tray-toast` | text | D28, R0, DD16 | M1 |
| AC-TYPE-02 | Every chrome text run size is in `type.sizes`; every mono chrome run is exactly `type.mono_size`. Glyph runs are not text and are exempt (`type.size_exempt_roles`): icon glyphs (`type.icon`, sized by `metrics.icon_*`) and the blocked status glyph (role `status_glyph`, `status.blocked.size`). | all mockup scenarios except `f3-tray-toast` | text | R0, R10, DD12 | M1 |
| AC-TYPE-03 | Every chrome text run weight is in `type.weights`, except matched characters and dialog/modal titles at `type.weight_emphasis`; no other run uses 600 or 700. | all mockup scenarios except `f3-tray-toast` | text | R0 | M1 |
| AC-TYPE-04 | Mono appears only for branch names, paths, git counters and glyph codepoints; times, badges, percentages, counts and labels are `type.ui`. | `c3-main`, `c3-usage`, `f3-go-to-session`, `f3-new-worktree` | text | R0, DD16, DESIGN-NOTES §2 trope 19 | M2 |
| AC-TYPE-05 | Times use tabular numerals: in `panel.agents` and `panel.attention` the right edges of all time labels share one x. (Usage values: AC-TYPE-15.) | `c3-main` | layout | R0 | M3 |
| AC-TYPE-06 | Each element listed in `type.roles` renders with that role's size, weight, family and colour token (role table lookup per element id in `Shot.text_runs`, then `probe_text` on the run). | `c3-main`, `s-palette-empty`, `c3-edit-project`, `f3-palette`, `f3-confirm` | text, probe | R0, R9, R13, R14 | M2 |
| AC-TYPE-07 | Fonts are embedded: c3-main rendered with system font discovery returning nothing is pixel-identical to the normal render. | `s-no-system-fonts` | probe | D28, PLAN §Fonts | M1 |
| AC-TYPE-08 | The bundled Symbols Nerd Font Mono cmap contains every codepoint in `[icons]`, `icons.curated` and `status.*.glyph`, and its version is ≥ `type.icon_min_version`. | `s-font-fixture` | unit | D28, PLAN §Fonts, M1.U1 | M1 |
| AC-TYPE-09 | Every chrome icon's ink bounds lie inside its box (`metrics.icon_box`, `metrics.icon_box_large` or `metrics.icon_small`). | `c3-main`, `c3-edit-project` | layout | PLAN §Fonts, R10 | M1 |
| AC-TYPE-10 | The terminal grid uses `type.mono` at `type.terminal_size` with cells of `metrics.terminal.cell_width` × `metrics.terminal.cell_height` (8 × 17 px: round(ascent − descent + line gap) from `metrics.terminal.font_*`, Ghostty's rule) and the baseline `metrics.terminal.baseline` px below each cell top. With `[terminal] line_height = 1.2` (`s-line-height`) cells are `metrics.terminal.cell_height_fixture` px tall, the same width, and the glyphs sit 2 px lower in the cell (the 3 extra px split 2 above, 1 below); values outside [`metrics.terminal.line_height_min`, `line_height_max`] clamp (unit). SGR 3 text renders with the JetBrains Mono italic face. | `c3-main`, `s-line-height` | unit, probe | D28, user 2026-12-14, PLAN §Rendering pipeline 4, PLAN §config [terminal] | M1 |
| AC-TYPE-11 | No ligatures: `->`, `!=` and `==` in the terminal shape to one glyph per cell. | `s-font-fixture` | unit | D23 | M1 |
| AC-TYPE-12 | Grayscale anti-aliasing: no text pixel whose token is neutral has chroma above `limits.chroma_neutral_max` (no subpixel fringes). | `c3-main`, `f3-palette` | scan | PLAN §Rendering pipeline 4, M5.U1 | M5 |
| AC-TYPE-13 | Font fixture (harness icons, box drawing, block, braille, powerline, PUA at 1 and 2 cells) at each `a11y.scales` value matches its approved baseline. | `s-font-fixture` | golden, probe | D28, PLAN §Fonts, M1.U9 | M1 |
| AC-TYPE-14 | Overlong names, branches, titles and accounts end in `…` inside their element bounds; no glyph is clipped mid-ink at the element edge. | `s-tab-long-title`, `s-long-names`, `c3-usage` | layout | R7, R8, c3:79-80 | M1 |
| AC-TYPE-15 | Percentages use tabular numerals: in `usage.popover` all value columns share one right edge. Split from AC-TYPE-05 (usage lands in M4). | `c3-usage` | layout | R0, D51 | M4 |

### RAIL · Environment rail

| ID | Statement | Scenario | Verify | Source | Milestone |
|---|---|---|---|---|---|
| AC-RAIL-01 | `rail` starts at x = 0, is `metrics.rail.width` wide and spans the window height, with a `colors.line` hairline at x = `metrics.rail.width`. | `c3-main` | layout | D26, PLAN §Layout | M1 |
| AC-RAIL-02 | Every `rail.env:*`, `rail.search` and `rail.config` button is `metrics.rail.button` square and horizontally centred in the rail; the first starts `metrics.rail.padding_top` below the top and consecutive buttons are `metrics.rail.gap` apart. | `c3-main` | layout | R11, c3:40-41 | M1 |
| AC-RAIL-03 | Top-to-bottom order: environment buttons in user order (`native`, `wsl:Ubuntu`, `wsl:Arch`), flexible space, `rail.search`, the usage group (empty until M4; its content is AC-RAIL-08's), `rail.config` last, `metrics.rail.padding_bottom` above the bottom edge, with 12 px between the bottom groups (search, usage group, config), as in c3-main.png: layout-c3's 4 px `.gap` spacer sits inside a flex column that already has a 4 px gap on each side of it (the 4 px `metrics.rail.group_gap` is the spacer alone). | `c3-main` | layout | D26, c3:297-310 | M1 |
| AC-RAIL-04 | Selected environment `rail.env:wsl:Ubuntu`: non-ink pixels inside the button equal `colors.fill_selected`, icon ink is `colors.fg_strong`, and columns left of the button are `colors.bg` for the button's full height (no side pill or bar). | `c3-main` | probe | R11, D27, DD1, DESIGN-NOTES §2 trope 1 | M1 |
| AC-RAIL-05 | Unselected environments have a `colors.bg` interior and `colors.muted` icon ink; the stopped `rail.env:wsl:Arch` icon ink is `colors.faint`. | `c3-main` | probe | R11, D26 | M1 |
| AC-RAIL-06 | `rail.env.badge:wsl:Ubuntu` reads `1` in `status.blocked.color` at `type.roles.rail_number`, offset `metrics.rail.badge_right`/`badge_bottom` inside the button, and the pixels behind the digit equal the button fill (no plate). | `c3-main` | probe | R10, D30, DD11 | M3 |
| AC-RAIL-07 | The badge count equals the environment's agents in the blocked display state (including unseen error) while it is connected; a disconnected or stopped environment shows none (DECISIONS 2026-12-16), so the window title's count is the badges' sum; the badge is absent at 0, reads `copy.rail_badge_overflow` (`9+`) above 9, and updates on the next status event. With no blocked agent, a connected environment with done-unseen agents shows a `metrics.rail.done_dot` (6 px) dot in `status.done.color` at the badge's offsets instead; the badge takes precedence, the dot goes once every done agent is seen, and the environment's tooltip names the count on a muted line (`copy.tooltip_env_done_one` `1 agent done`, `copy.tooltip_env_done`) (DECISIONS 2026-12-18). | `c3-main`, `s-attention-empty` | unit, interact | D30, D39, M3.U3 | M3 |
| AC-RAIL-08 | `rail.usage:*` buttons sit in the usage group in the order claude, codex, copilot, and are `metrics.rail.usage_button_width`×`usage_button_height` with a `metrics.rail.usage_icon` provider icon over the most-constrained percentage at `type.roles.rail_usage_value`; `42%` is `colors.muted`, `82%` is `status.blocked.color`, `93%` is `status.error.color`. | `c3-main` | probe | D51, R10, c3:47-51 | M4 |
| AC-RAIL-09 | Usage buttons show only the selected environment's accounts; switching environment replaces them and never shows another environment's reading. In `s-env-native` the only button is Claude at `18%`, the most-constrained of native's 5-hour 12 % and weekly 18 % windows; no Codex or Copilot button. | `c3-main`, `s-env-native` | unit, interact | D49, D51, M4.U1 | M4 |
| AC-RAIL-10 | A usage button appears only when the selected environment has a reading or an error for that provider (none on first run). | `f3-empty` | unit | D51, f3:325 (derived) | M4 |
| AC-RAIL-11 | A provider in error shows its icon with no percentage text, and its tooltip states the reason. | `s-usage-error` | probe, unit | D51 | M4 |
| AC-RAIL-12 | While `usage.popover` is open its trigger `rail.usage:claude` has a `colors.fill_selected` interior and no outline (edge pixels equal the fill). | `c3-usage` | probe | R11 | M4 |
| AC-RAIL-13 | Hover tooltips read exactly `Windows`, `WSL · Ubuntu`, `WSL · Arch (stopped)` and `copy.tooltip_settings`. (Search tooltip: AC-RAIL-20; usage tooltip: AC-RAIL-18.) | `c3-main` | interact | R15, c3:299-309 | M1 |
| AC-RAIL-14 | Clicking an environment button selects that environment and the panel switches to it; `[`/`]` in a focused list do the same. (Restoring the selection after restart: AC-RAIL-19.) | `c3-main` | interact | D26, PLAN §Keybindings | M1 |
| AC-RAIL-15 | `rail.config` (tooltip `copy.tooltip_settings`) opens the settings page in the work column (AC-CONFIG-07) and is filled like a selected environment while it is open; again, it closes the page. `Escape` on the page returns focus to `rail.config`. The page leads to the config file, the Agent skills page and the logs folder (`copy.settings_links`). (`rail.search`: AC-RAIL-20.) | `s-rail-settings` | interact | D26, User decisions 2026-12-22 | M1 |
| AC-RAIL-16 | With the panel collapsed the rail keeps identical bounds and environment, search and config buttons. (Usage icons: AC-RAIL-21.) | `c3-collapsed` | layout | D26, M1.U4 | M1 |
| AC-RAIL-17 | Environment icons follow kind: native Windows `icons.env_windows`, Ubuntu `icons.env_ubuntu`, Arch `icons.env_arch`, any other distro `icons.env_linux`. They are the SVG assets (D28 as amended 2026-12-17), anti-aliased at 125 % and 150 % scale: at least a third of each icon's outline pixels blend part-way into the fill. | `c3-main`, `s-env-native` | unit, probe | c3:299-301, f3:159-161 (see Conflicts) | M1 |
| AC-RAIL-18 | The Claude usage button's tooltip reads exactly `Claude: 5-hour 42% · weekly 18%`. Split from AC-RAIL-13. | `c3-main` | interact | R15, D51, c3:299-309 | M4 |
| AC-RAIL-19 | The per-environment selection (project, worktree, tab) is restored after an app restart. Split from AC-RAIL-14. | `c3-main` | interact | D9, D26, M2.D2 | M2 |
| AC-RAIL-20 | `rail.search` opens the palette in Go to session mode, and its tooltip reads exactly `copy.tooltip_go_to_session`. Split from AC-RAIL-13 and AC-RAIL-15. | `c3-main` | interact | D26, D29, D30b, R15, M3.U11 | M3 |
| AC-RAIL-21 | With the panel collapsed the rail keeps the same `rail.usage:*` buttons with identical bounds and values. Split from AC-RAIL-16. | `c3-collapsed` | layout | D26, D51, M4.U4 | M4 |
| AC-RAIL-22 | Hiding distros: an environment id listed in `config.toml` `[environments] hidden` (here `wsl:Arch`) has no `rail.env:*` button, no Agent skills section, and no rows in the Agents list, Attention, Go to project or Go to session, and adds nothing to a badge or to the window-title count; no connection or distro start is attempted for it. A reload that shows a distro again asks whether it runs at that moment (one `wsl.exe -l --running -q`) and connects it only on a positive answer; a failed or empty answer leaves it stopped, whatever was found at app start. `docker-desktop` and `docker-desktop-data` are never listed even when `hidden` is empty. | `s-hidden-distro` | unit, layout | D37, PLAN §config [environments] | M1 |

### PANEL · Panel: head, filter, sections, attention, agents, width; Agent skills page

| ID | Statement | Scenario | Verify | Source | Milestone |
|---|---|---|---|---|---|
| AC-PANEL-01 | `panel` starts at x = `metrics.rail.width` + 1, is `metrics.panel.width` (the default width) wide including its right hairline, and spans the window height. | `c3-main` | layout | D26, PLAN §Layout, M1.U4 | M1 |
| AC-PANEL-02 | `panel.head` is `metrics.panel.head_height` tall with the environment name `WSL · Ubuntu` at `type.roles.panel_head`, `metrics.panel.head_padding_left` from the left, and `panel.head.hide` (`metrics.panel.tool` square, `colors.muted`, tooltip `copy.tooltip_hide_panel`) `head_padding_right` from the right. | `c3-main` | layout, probe | R0, c3:56-58, c3:321 | M1 |
| AC-PANEL-03 | `panel.filter` is `metrics.panel.filter_height` tall with margins `filter_margin_top`/`filter_margin_x`/`filter_margin_bottom`, a `colors.muted` `icons.filter` glyph, the placeholder `copy.panel_filter_placeholder` in `colors.muted`, and a single `colors.line` hairline under it; its top, left and right edges and interior are `colors.bg` (no box, no fill). | `c3-main` | probe | R5, DD4, DESIGN-NOTES §2 tropes 7, 10 | M2 |
| AC-PANEL-04 | When `panel.filter` has focus its hairline is `colors.fg`, a `metrics.caret_width`×`metrics.caret_height_field` `colors.caret` bar follows the query (query text `colors.fg_strong`), and no outline or offset ring exists around the field. | `c3-filter`, `s-filter-focus-empty` | probe | R5, DD2, DD4, DD5, DESIGN-NOTES §2 trope 11 | M2 |
| AC-PANEL-05 | The caret does not blink: renders 600 ms and 1200 ms apart (fake clock) are pixel-identical in the caret rect, and no caret timer is armed. | `s-filter-focus-empty` | interact, perf | R5, DD5, `motion.caret_blink` | M2 |
| AC-PANEL-06 | `Ctrl+Shift+F` from terminal focus focuses `panel.filter` (hairline turns `colors.fg`); typed characters go to the filter and the fake PTY receives none. | `c3-main` | interact | D30b, PLAN §Keybindings `panel.search` | M2 |
| AC-PANEL-07 | Filter `log` leaves exactly these tree rows in order: `p_zookeepr`, `w_login`, `g_experiments`, `w_log_replay`, `p_herdr_app`, `w_scrollback_log`; `p_dotfiles` and non-matching worktrees are absent. | `c3-filter` | unit, probe | R4, D30b | M2 |
| AC-PANEL-08 | Ancestor rows (`p_zookeepr`, `g_experiments`, `p_herdr_app`) render name and chevron in `colors.muted` and keep their icon tint; matched characters (`Log`, `log` in names and in the mono branch `feat/login`) render `colors.fg_strong` at `type.weight_emphasis`, the rest of the label stays `colors.fg` and branches stay `colors.muted`. | `c3-filter` | probe | R4, c3:83, c3:87 | M2 |
| AC-PANEL-09 | No match background: within the bounds of every match run, non-ink pixels equal the row background (`colors.bg` or `colors.fill_selected`) and no pixel has chroma above `limits.chroma_neutral_max`. | `c3-filter`, `f3-palette`, `f3-go-to-session`, `f3-new-worktree`, `f3-reuse`, `c3-edit-custom-icon` | scan | R4, D27, DD3, DESIGN-NOTES §2 trope 3 | M2 |
| AC-PANEL-10 | Filtering is case-insensitive over worktree name, alias and branch, and over project and group names; a matching project or group is shown with its matched characters highlighted and all of its descendants. | `c3-filter`, `s-filter-project` | unit | D30b (descendants: derived) | M2 |
| AC-PANEL-11 | No match counter: no painted text contains `match` while filtering, and the Projects header count stays `3` (total projects). | `c3-filter` | text | R4, DD10, DESIGN-NOTES §2 trope 8 | M2 |
| AC-PANEL-12 | Zero results replace the tree rows with exactly one `colors.muted` line `copy.no_matches`; Attention and Agents are unchanged. | `s-filter-nomatch` | probe, unit | R4 | M2 |
| AC-PANEL-13 | `Escape` in a filter with a query clears it and restores the full tree; `Escape` with an empty query returns focus to the terminal. | `c3-filter` | interact | PLAN §Keybindings list keys (derived) | M2 |
| AC-PANEL-14 | Section headers read exactly `copy.section_attention`, `copy.section_projects`, `copy.section_agents`, are `metrics.panel.section_header_height` tall at `type.roles.section_header` with `metrics.panel_side_padding` inset, and the count is a plain `colors.muted` number `metrics.panel.section_header_gap` after the title. | `c3-main` | layout, probe | R9, DD6, DESIGN-NOTES §2 trope 4, user 2026-12-14 | M2 |
| AC-PANEL-15 | Header letter-spacing is zero: the measured header text width equals the shaped width of the same string at the same size and weight. | `c3-main` | layout | R9, DD6 | M2 |
| AC-PANEL-16 | Header actions (`+` on Projects) are absent at rest and appear only while the header is hovered or keyboard-focused. | `c3-main`, `s-hover-header` | probe | R9 | M2 |
| AC-PANEL-17 | Attention ends `metrics.panel.section_gap` above the Projects header with no hairline between them; `panel.agents` has a `colors.line` top hairline and `agents_padding_top`/`agents_padding_bottom` padding. | `c3-main` | layout, probe | R12, DD13, c3:66, c3:89 | M3 |
| AC-PANEL-18 | With no blocked or done-unseen agents, `panel.attention` (header and rows) is not drawn and the Projects header moves up to the filter. | `s-attention-empty` | layout | R9, M3.U2 | M3 |
| AC-PANEL-19 | `panel.attention.row:*` layout: status glyph in a `metrics.attention.lead` column, `colors.muted` harness icon and `colors.fg` worktree label, a right-aligned `type.roles.time`, and the message on a second line at `type.roles.secondary` aligned under the label; padding `metrics.attention.padding_y`/`padding_x`. | `c3-main` | layout, probe | M3.U2, c3:68-72 | M3 |
| AC-PANEL-20 | Attention lists blocked items (including unseen error) oldest first, then done-unseen oldest first, and the header count equals the number of items. In `s-attention-overflow` the order is `t_fix_claude`, `t_update_ui_plan`, `t_zk_codex`, `t_herdr_omp` and the count is `4`. | `s-attention-overflow` | unit | M3.U2, PLAN §Attention | M3 |
| AC-PANEL-21 | With no stored Attention cap (`panel.attention_height` null, the default), at most `limits.attention_max_rows` attention rows are drawn, followed by `panel.attention.more` reading `+N`; activating it opens the palette listing the remaining items. In `s-attention-overflow`: 2 rows, `+2`, and the palette lists `t_zk_codex` and `t_herdr_omp`. | `s-attention-overflow` | interact, layout | M3.U2 | M3 |
| AC-PANEL-22 | Click or Enter on an attention row selects its environment, project and worktree and focuses its tab (terminal focused); its tooltip reads `Open ui-mockups · Claude Code`. | `c3-main` | interact | PLAN §Panel and rail, c3:325 | M3 |
| AC-PANEL-23 | Status messages shown in attention rows, agent tooltips and Go to session have bidi controls and invisible characters removed and are ≤ `limits.status_msg_max_bytes`, truncated with `…` on one line. In `s-attention-overflow`, `t_fix_claude`'s message (U+202E, U+200B and U+2066 inside, 2 100 bytes in total) displays with none of those code points, starts `Run cargo test -p zookeepr-app?`, holds at most `limits.status_msg_max_bytes` bytes and ends in `…` within the row bounds. | `s-attention-overflow` | unit | PLAN §Agents (msg sanitizing), D38 | M3 |
| AC-PANEL-24 | `panel.agents.row:*`: status glyph · `colors.muted` harness icon (`metrics.tree.harness_icon_margin`) · worktree label · right-aligned time; rows keep a stable environment → project → worktree → tab order when statuses change. | `c3-main` | unit, layout | M3.U1 (order differs from c3:234; see Conflicts) | M3 |
| AC-PANEL-25 | The Agents list includes agents of every environment, including cached data of stopped environments. | `s-wsl-stopped` | unit | D9, PLAN §Panel and rail | M3 |
| AC-PANEL-26 | With no stored Agents cap (`panel.agents_height` null, the default), `panel.agents` never exceeds `limits.agents_max_height_fraction` of the panel height; past the cap, idle agents fold into one `+n idle` row and the rest scrolls. | `s-agents-overflow` | layout | M3.U1 | M3 |
| AC-PANEL-27 | `Ctrl+Shift+A` focuses the Agents list with the cursor outline on the first row; Enter focuses that agent's tab. | `c3-main` | interact | PLAN §Keybindings `agents.focus` | M3 |
| AC-PANEL-28 | At 1280×`metrics.window.short_height` the filter and at least `limits.projects_min_visible_rows` tree rows stay visible, Attention shows ≤ `limits.attention_max_rows` rows, and the panel scrolls instead of hiding controls. | `s-short-window` | layout | PLAN §Panel and rail, M3.U2 | M3 |
| AC-PANEL-29 | `Ctrl+Shift+B` or `panel.head.hide` collapses the panel; `tabs.worktree` then shows the show-panel tool (tooltip `copy.tooltip_show_panel`) and the current worktree label; the same chord restores the panel, and visibility survives restart. | `c3-collapsed` | interact | D26, M1.U4, M4.U4 | M1 |
| AC-PANEL-30 | Golden: c3-main matches its approved baseline. | `c3-main` | golden | D26, R0-R12 | M4 |
| AC-PANEL-31 | Golden: c3-filter matches its approved baseline. | `c3-filter` | golden | R4, R5 | M4 |
| AC-PANEL-32 | Dragging the panel's right edge (`panel.resize`, the hairline plus `metrics.panel.resize_hit` px either side) resizes the panel: its width follows the pointer, clamped to [`metrics.panel.width_min`, `metrics.panel.width_max`] (in `s-panel-resize` a drag of +240 px from 220 stops at 400, and a following drag of −300 px stops at 180); the work column reflows with no gap or overlap; the final width is written to `ui.json` and restored after an app restart. | `s-panel-resize` | interact, layout | D26, PLAN §App state files (`ui.json`), M1.U4 | M1 |
| AC-PANEL-33 | Keyboard access to the width: the palette action `copy.action_reset_panel_width` (id `panel.reset_width`) restores `metrics.panel.width` from any width and persists it; the drag handle itself is not a focus stop. | `s-panel-resize` | interact | D26, D30a, M1.U4 | M1 |
| AC-PANEL-34 | The Agent skills page (`skills.page`) opens from the palette action `copy.action_agent_skills` (`Manage agent skills`, id `skill.page`), also reached from the settings page (AC-RAIL-15); `Escape` closes it and restores focus to its invoker (AC-TERM-08 rule). | `s4-skills` | interact | D47, D29 | M3 |
| AC-PANEL-35 | One row per target per environment: a section per environment in rail order; each connected environment has exactly two rows, `skills.row:<env>:claude` (Claude Code → `~/.claude/skills`) and `skills.row:<env>:agents` (Codex, Pi, omp → `~/.agents/skills`); each row shows one status from `copy.skills_statuses` and at most one action from `copy.skills_actions` (Not installed → Install, Update available → Update, Installed → Remove, Modified by you → none). In `s4-skills` the rows are those of FIXTURES §7.12. | `s4-skills` | unit, layout | D47 | M3 |
| AC-PANEL-36 | Opening the page sends one `skill.status` to each connected environment's daemon. Activating a row's action sends exactly one request for that target to that row's environment daemon only: `skill.install {target}` for Install and Update, `skill.remove {target}` for Remove. The row shows the status from the reply (`s4-skills-installed` after Install on `native`/`agents` and Update on `wsl:Ubuntu`/`claude`). | `s4-skills`, `s4-skills-installed` | interact | D47, PLAN §Wire methods (`skill.*`), M3.A14 | M3 |
| AC-PANEL-37 | "Modified by you" files are never overwritten: such a row offers no Install or Update action, and no `skill.install` or `skill.remove` request for that target is sent from the page by click, keyboard or palette, including in `s4-skills-installed`. | `s4-skills`, `s4-skills-installed` | unit, interact | D47 | M3 |
| AC-PANEL-38 | A stopped environment's section shows only the line `copy.skills_start_env` (`Start Arch to manage skills` for `wsl:Arch`) and no rows; activating it opens the palette start confirmation, and no request reaches that environment and no distro start happens before confirmation. | `s4-skills` | interact, unit | D47, D37 | M3 |
| AC-PANEL-39 | Keyboard focus order on the page: focus starts on the first row action; Tab and ↑/↓ visit every row action and the stopped-environment line in section order, then wrap; each stop shows the AC-A11Y-04 ring; the visited ids equal the `s4-skills` expected list in FIXTURES §7.12. | `s4-skills` | interact | D47, D30a | M3 |
| AC-PANEL-40 | Golden: s4-skills matches its approved baseline. Advisory until the `skills-page.html` mockup is final and the baseline is approved. | `s4-skills` | golden | D47 | M3 |
| AC-PANEL-41 | Golden: s4-skills-installed matches its approved baseline. Advisory until the `skills-page.html` mockup is final and the baseline is approved. | `s4-skills-installed` | golden | D47 | M3 |
| AC-PANEL-42 | Section splitters: `panel.split:attention` (± `metrics.panel.resize_hit` px around the centre line of the `metrics.panel.section_gap` gap above the Projects header) and `panel.split:agents` (the `panel.agents` top hairline ± `resize_hit` px) resize their section. Dragging moves the boundary with the pointer, in both directions; Attention and Agents stop at their header plus `limits.section_min_rows` rows, and Projects, which gives and takes the space, gives down to its header row (user 2026-12-17: the Agents section is freely resizable, limited only by the other sections and the panel height). Over a band the pointer shows a row-resize cursor and the render is otherwise unchanged (nothing drawn). The dragged height is the section's cap: Attention with fewer rows stays content-sized and past its cap draws the rows that fit plus `+N`; Agents is drawn at its cap, also taller than its rows (the room stays empty below them, in `c3-main` a drag of −200 px grows it by 200 px), and scrolls past it. On drag end the cap is written to `ui.json` (`panel.attention_height`, `panel.agents_height`) and restored after a restart. A splitter exists only between two drawn sections. | `s-panel-sections` | interact, layout | user 2026-12-14, D26, PLAN §Panel and rail, M3.U13 | M3 |
| AC-PANEL-43 | Splitter reset and short windows: a double-click on a splitter resets that section, and the palette action `copy.action_reset_panel_sections` (id `panel.reset_sections`) resets both: the stored caps become `null` in `ui.json` and the defaults of AC-PANEL-21 and AC-PANEL-26 apply again. The splitters are not focus stops. When the window is too short for the stored caps, Projects gives its rows first (it keeps its header), then Agents shrinks and then Attention, never below their minimums (AC-PANEL-42; the panel scrolls past that, AC-PANEL-28); the stored values stay unchanged and apply again when the window grows back. | `s-panel-sections` | interact, layout | user 2026-12-14, D26, D30a, M3.U13 | M3 |
| AC-PANEL-44 | Overlay scrollbars on the scrollable chrome lists (the Projects tree, the Agents list, the palette's results, the Agent skills page; Attention never scrolls, the terminal is out of scope): a list shows a thumb (`<list>.scrollbar.thumb`) only while its content overflows its viewport, and keeps it while it does (no fade-out timer). The thumb is `metrics.scrollbar.thumb_width` wide, `metrics.scrollbar.inset` from the viewport's right edge, as long as the viewport's share of the content but at least `metrics.scrollbar.min_thumb`, and as far down its travel as the list is scrolled (at the top at offset 0, ending at the viewport's bottom at the end); `metrics.scrollbar.thumb_color` at rest, `thumb_color_active` while hovered or dragged; no track fill, no arrows. Dragging the thumb scrolls the list so the grabbed point stays under the pointer; a press on the track (`thumb_width` + 2 × `inset` at the right edge) beside the thumb scrolls one viewport towards the press, and the rows under the track get no click or hover; the wheel scrolls as before. Where a panel list's track lies under the panel edge's resize band (AC-PANEL-32), a press on the track goes to the scrollbar. In `c3-main` the tree fits (no thumb) until the Agents splitter takes its room; the palette's command list overflows (a thumb) until a query leaves a few rows. No timer fires and nothing redraws while idle. | `c3-main` | interact, layout, perf | accepted default 2026-12-17 (DECISIONS) | M5 |

### TREE · Projects tree

| ID | Statement | Scenario | Verify | Source | Milestone |
|---|---|---|---|---|---|
| AC-TREE-01 | Every tree row is `metrics.row_height` tall, and its content starts at panel x + `metrics.indent_base` + level × `metrics.indent_step` (levels 0, 1, 2 for project, worktree or group, grouped worktree). | `c3-main` | layout | R0, R8 | M2 |
| AC-TREE-02 | Project and group rows read chevron · icon · name: a `metrics.icon_small` `colors.muted` `icons.chevron_down` (open) or `icons.chevron_right` (closed) in the `metrics.tree.lead` slot, a `metrics.icon_box` icon, then the name (project `type.roles.project_name`, group `type.roles.row`); no trailing `/` and no tag. | `c3-main` | probe, unit | R8, DESIGN-NOTES §2 trope 17 | M2 |
| AC-TREE-03 | Only foldable rows (projects, groups) have chevrons; worktree rows never do. | `c3-main` | unit | R8 | M2 |
| AC-TREE-04 | A worktree row is one line: glyph slot · name · branch only when aliased (`w_login` shows `feat/login`, `w_ui_mockups` shows none) · counters right-aligned only when non-zero (`* ↑2 ↓1`, `↓1`, `* ↑2`, `↑4`, `↓3`, `*`). | `c3-main` | unit, probe | R8, D31 | M2 |
| AC-TREE-05 | A clean worktree with no agent (`w_pty_spike`) paints only its empty glyph slot and its name: no status glyph (D27), no counter text and no `clean`. | `c3-main` | probe, text | R8, DD10, DESIGN-NOTES §2 trope 18 | M2 |
| AC-TREE-06 | When a row is too narrow the branch truncates with `…` first; the name truncates only after the branch has shrunk to zero width. | `c3-main`, `s-ui-zoom` | layout | R8, c3:79-80 | M2 |
| AC-TREE-07 | A project or group without a chosen icon shows `icons.default_project_icon` in `colors.muted` (`p_dotfiles`). | `c3-main` | probe | R8, D31 | M2 |
| AC-TREE-08 | Colour tints only the glyph icon: `p_zookeepr` icon ink is `swatches.clay`, `p_herdr_app` is `swatches.slate`, `g_experiments` is `swatches.teal`; their names, chevrons, row backgrounds and any status glyphs stay unaffected. | `c3-main` | probe | D31, R6, R8 | M2 |
| AC-TREE-09 | An image icon (PNG or SVG) renders at `limits.custom_icon_px` with its own colours even when a colour is set (no tint): `p_dotfiles`'s icon shows `split-16.png`'s top half `#e06c75` and bottom half `#61afef` although its colour is sage. | `s-image-icon` | probe | D31 | M2 |
| AC-TREE-10 | Current row: `w_ui_mockups` is filled `colors.fill_selected` from the panel's left edge to its right hairline (exclusive), its name is `colors.fg_strong` at unchanged weight 400, its leftmost 4 px columns equal the fill (no bar), and its blocked glyph keeps `status.blocked.color`. | `c3-main` | probe | R1, D27, DD1, DESIGN-NOTES §2 trope 1 | M2 |
| AC-TREE-11 | Hover fills the full row `colors.fill_hover` and reveals the row actions (`+`, `⋯`) right-aligned in `colors.muted`; the pixel diff against c3-main is confined to that row's bounds. | `s-hover-row`, `s-hover-project` | probe | R2 | M2 |
| AC-TREE-12 | Row action `⋯` opens the palette filtered to that row's actions; `+` on a project opens New worktree for that project. | `s-hover-project` | interact | R2, D29 (derived) | M2 |
| AC-TREE-13 | Keyboard cursor: `panel.tree.row:w_fix_pty` has a `metrics.focus_outline` inset `colors.muted` outline on all four edges inside its bounds, while `w_ui_mockups` keeps its fill; a row may carry both. | `c3-keyboard` | probe | R3, DD2 | M2 |
| AC-TREE-14 | No cursor outline is drawn while the terminal has focus or after a mouse click in the tree. | `c3-main`, `s-mouse-click-row` | probe | R3 | M2 |
| AC-TREE-15 | `Ctrl+Shift+E` focuses the tree with the cursor on the current row; ↑/↓ move the cursor, ←/→ fold, unfold or move to the parent, Enter opens the worktree, `Escape` returns focus to the terminal. | `s-walk-tree` | interact | PLAN §Keybindings, M2.U1 | M2 |
| AC-TREE-16 | `Delete` on a focused worktree row opens the remove-worktree dialog. | `s-invoker-tree`, `s-confirm-remove-worktree` | interact | M2.U1, R13 | M2 |
| AC-TREE-17 | `Ctrl+Shift+↑`/`↓` in the focused tree move the project or worktree; the fake daemon receives the new order (`project.update {id, order}` for a project, `worktree.update {id, order}` for a worktree) and the order survives restart. | `s-walk-tree` | interact | D26, M2.U1, PLAN §Wire methods | M2 |
| AC-TREE-18 | A worktree tooltip contains its branch (or detached commit) and path. It shows no base branch: DECISIONS §Scope review (user, 2026-12-14) dropped `branch.<b>.base` and base tracking. | `c3-main` | interact | R8, scope review | M2 |
| AC-TREE-19 | Groups are manual only: `p_herdr_app` in `s-branch-families`, with ungrouped worktrees on `feat/scrollback-search`, `feat/tab-groups`, `fix/resize-flicker` and `fix/utf8-paste`, shows no group rows; nested groups are never offered. | `s-branch-families`, `s-all-statuses` | unit | D31, R8, DESIGN-NOTES §2 trope 17 | M2 |
| AC-TREE-20 | A worktree row's glyph is the most urgent display state among its tabs by `status.rollup_priority`. | `s-all-statuses` | unit | M3.U3 (priority derived) | M3 |
| AC-TREE-21 | A collapsed project containing blocked agents shows their count right-aligned in `status.blocked.color` with no plate: collapsed `p_dotfiles` with `t_dot_pi` blocked shows `1`. | `s-all-statuses` | probe | M3.U3, R10 | M3 |
| AC-TREE-22 | Worktree `upsert`/`remove` events from the fake daemon add and remove rows without moving the selection, the cursor or keyboard focus. | `c3-main` | unit | D31, D44 | M2 |
| AC-TREE-23 | Golden: c3-keyboard matches its approved baseline. | `c3-keyboard` | golden | R1, R3 | M4 |
| AC-TREE-24 | The palette actions `Move project up`/`down` and `Move worktree up`/`down` (ids `project.move_up`, `project.move_down`, `worktree.move_up`, `worktree.move_down`) send the same `project.update`/`worktree.update {id, order}` requests as `Ctrl+Shift+↑`/`↓` in AC-TREE-17 and move the row among its siblings (a worktree stays in its project or group); the first sibling's Move up and the last sibling's Move down send nothing. Order survives restart. | `c3-main` | interact | PLAN §Keybindings, D26, M2.U1 | M2 |

### TABS · Tab strip and titlebar

| ID | Statement | Scenario | Verify | Source | Milestone |
|---|---|---|---|---|---|
| AC-TABS-01 | `tabs` spans the work column, is `metrics.strip.height` tall, and has a `colors.line` bottom hairline. | `c3-main` | layout | R7, PLAN §Tab strip | M1 |
| AC-TABS-02 | Each `tabs.tab:*` has `metrics.strip.tab_padding_x` padding and `tab_gap` gaps, reads harness icon · title · status glyph (· close on the active tab), and its width is its content width clamped to [`limits.tab_min_width`, `limits.tab_max_width`]. | `c3-main`, `s-tab-long-title` | layout | R7, PLAN §Tab strip | M1 |
| AC-TABS-03 | Every tab has a `colors.line` right hairline; the active tab also has a left hairline, and the pixels under it at y = `metrics.strip.height` − 1 are `colors.bg` (no bottom hairline). | `c3-main` | probe | R7 | M1 |
| AC-TABS-04 | Active tab text and icon are `colors.fg_strong`, inactive are `colors.muted`; every tab interior is `colors.bg` and the top pixel row of the strip is `colors.bg` (no fill, no top accent). | `c3-main` | probe | R7, DESIGN-NOTES §2 trope 1 | M1 |
| AC-TABS-05 | `tabs.tab.close` (`icons.close`, `metrics.icon_small`, `colors.muted`) is drawn only on the active tab and on a hovered tab; hovering adds no fill. | `c3-main`, `s-hover-tab` | probe | R7 | M1 |
| AC-TABS-06 | `tabs.add` is a `metrics.strip.add_button` square right after the last tab with a `colors.muted` `icons.add` glyph and no border or fill. | `c3-main` | probe | R7 | M1 |
| AC-TABS-07 | With custom chrome, `tabs.ctl:min\|max\|close` are `metrics.strip.caption_button_width`×`caption_button_height` at the right end with `icons.minimize`/`maximize`/`window_close` in `colors.muted`; the space between `tabs.add` and them is a drag region. On Windows this custom titlebar replaces the OS frame and the strip paints no window-title text (the title lives on the OS window: AC-TRAY-23). | `c3-main` | layout, text | PLAN §Tab strip, M1.U5 | M1 |
| AC-TABS-08 | Linux with server-side decorations draws no caption buttons. | `s-linux-ssd` | layout | PLAN §Tab strip | M1 |
| AC-TABS-09 | Windows hit-testing returns caption in the drag gaps and min/max/close areas over `tabs.ctl:*` (Snap Layouts). | `c3-main` | unit | PLAN §Tab strip, M1.U5 | M1 |
| AC-TABS-10 | Tab title precedence: user rename, else the sanitized OSC title (spinner glyphs stripped, ≤ `limits.tab_title_max_chars` chars), else the harness or shell name. | `s-tab-long-title` | unit | PLAN §Tab strip | M1 |
| AC-TABS-11 | Withdrawn (scope review): the `+N` tab chip. Overflow is AC-TABS-22. | — | — | — | — |
| AC-TABS-12 | A tab without an agent (`t_zsh`, `t_nvim`) paints no status glyph or placeholder; an agent tab paints its glyph after the title. | `c3-main` | probe | R7, DD10 | M3 |
| AC-TABS-13 | `×`, middle-click and `Ctrl+Shift+W` close the tab through the fake daemon; for a shell with a foreground child the dialog comes first, and an idle shell closes at once. (Working or blocked agents: AC-TABS-20.) | `c3-main`, `s-confirm-shell-child` | interact | D12, PLAN §Tab strip, M1.U14 | M1 |
| AC-TABS-14 | Dragging a tab reorders it and the fake daemon receives `terminal.update {id, order}`; the order is kept by the daemon and survives an app restart. | `c3-main` | interact | PLAN §Tab strip, PLAN §Wire methods, M1.U13 | M1 |
| AC-TABS-15 | `Ctrl+Shift+T` opens a new shell tab in the current project through the fake daemon (M1's shell-only chooser). (Harness chooser: AC-TABS-21.) | `c3-main` | interact | PLAN §Tab strip, D29, M1.U13 | M1 |
| AC-TABS-16 | `Ctrl+Tab` and `Ctrl+Shift+Tab` select the next and previous tab positionally, left to right within the current worktree and wrapping at the ends, as a browser does. No MRU order is kept, no overlay appears while Ctrl is held, and `Ctrl+Shift+PageUp`/`PageDown` are not bound. Both chords are the defaults of `tab.next` and `tab.prev` and are rebindable under `[keys]`. | `c3-main` | interact | D29, PLAN §Keybindings (scope review) | M1 |
| AC-TABS-17 | Collapsed panel: `tabs.worktree` precedes the first tab with a `metrics.strip.collapsed_toggle_width` toggle, the label `ui-mockups` in `colors.muted`, padding `collapsed_label_padding_left`/`right`, and a right hairline. | `c3-collapsed` | layout, probe | c3:104-105, DESIGN-NOTES layout-c2 fix 10 | M1 |
| AC-TABS-18 | A done-unseen tab clears to idle only when both the tab and the window are focused. | `s-unfocused` | unit | M3.U4, D39 | M3 |
| AC-TABS-19 | Golden: c3-collapsed (900×700) matches its approved baseline. | `c3-collapsed` | golden | D26, R7 | M4 |
| AC-TABS-20 | Closing a working or blocked agent tab with `×`, middle-click or `Ctrl+Shift+W` shows the destructive dialog first; the fake daemon receives `terminal.close` only after `Close tab` is activated. Split from AC-TABS-13. | `f3-confirm` | interact | D12, PLAN §Tab strip, M3.U4 | M3 |
| AC-TABS-21 | `Ctrl+Shift+T` or `tabs.add` opens the new-tab chooser in the palette and sends one `core.status` to the environment's daemon. Its rows are `copy.harness_names` in that order, keeping only the shell and the kinds in the daemon's `harnesses`: a program not on PATH has no row at all, never a faint or disabled one (in `s-new-tab-chooser`: exactly Shell, Claude Code, Codex, omp). Each row shows its quick-launch chord from `[keys]` (`tab.new_<kind>`) right-aligned as `type.roles.keyboard_hint`. The last-used kind is preselected (Shell when it is hidden or unset); Enter on open creates it. After a Codex tab is created from the chooser, the next `Ctrl+Shift+T` preselects Codex (`last_new_tab_kind` in `ui.json`). Split from AC-TABS-15. | `s-new-tab-chooser` | interact | PLAN §Tab strip, D29, M3.U7, user 2026-12-14 | M3 |
| AC-TABS-22 | Overflow: when tabs overflow, the strip scrolls horizontally so the active tab is fully visible and no `+N` chip or other overflow control is drawn (no `tabs.overflow` element). Tabs out of view are reached by `Ctrl+Tab`, scrolling and Go to session. In `s-tab-overflow` (18 tabs, the last active) the content is wider than the strip, the active tab lies fully inside it, and no element id starts with `tabs.overflow`. | `s-tab-overflow` | layout, interact | PLAN §Tab strip, D29 (scope review), M1.U13 | M1 |
| AC-TABS-23 | Rename tab: the palette action `Rename tab…` (id `tab.rename`, palette only) opens a palette step with path `copy.palette_rename_tab_path` and the tab's current title as the selected query. Enter on a non-empty name sends exactly one `terminal.update {id, title}`, and the tab then shows that name in preference to any OSC title (AC-TABS-10), also after restart; `Escape` and Enter on an empty name send nothing. No tab ever becomes an inline editable field. | `s-rename-tab` | interact, unit | PLAN §Palette (rename tab), PLAN §Tab strip, PLAN §Wire methods, M1.U13 | M1 |
| AC-TABS-25 | Quick launch: with the terminal focused, `Ctrl+Shift+1` … `Ctrl+Shift+5` (`tab.new_shell`, `tab.new_claude`, `tab.new_codex`, `tab.new_omp`, `tab.new_pi`) send exactly one create request for that kind in the current worktree with no palette step; the new tab is appended, becomes active and has focus, and the keys typed after the chord reach it (`hi` in `s-quick-launch`). The chord belongs to the program, not to a chooser position. A chord for a program that is not on PATH opens the new-tab chooser and sends nothing (`Ctrl+Shift+5` for Pi). The palette lists the same actions as `copy.quick_launch_actions` with their chords, only for available programs. Each is rebindable or `"none"` under `[keys]`; with `"none"` the chord reaches the terminal and creates nothing. | `s-quick-launch` | interact | user 2026-12-14, D29, PLAN §Tab strip, PLAN §Keybindings, M3.U7 | M3 |
| AC-TABS-24 | Move tab: the palette actions `Move tab left` and `Move tab right` (ids `tab.move_left`, `tab.move_right`, palette only) move the active tab one place and send `terminal.update {id, order}` like the drag of AC-TABS-14; at the first or last tab the matching action sends nothing. The new order survives restart. | `c3-main` | interact | PLAN §Keybindings, PLAN §Tab strip, M1.U13 | M1 |
| AC-TABS-26 | Terminal zoom label: while the terminal zoom is not 100 % the strip shows `tabs.zoom` at its right end, left of the caption buttons (the drag gap keeps its place before it; tabs that overflow leave it its room), reading `copy.zoom_label` with the level of the step (`50%`, `67%`, … `300%`) in `colors.muted` at the `type.roles.tab_inactive` size, padded `metrics.strip.zoom_label_padding_x`; at 100 % no `tabs.zoom` exists. Under the pointer its text is `colors.fg_strong` and its tooltip is `copy.tooltip_reset_zoom`; a click or `Enter`/`Space` resets the terminal zoom to 100 % (the label is gone, the UI zoom is unchanged). It is a focus stop of the keyboard walk after `+` and before the caption buttons, with the 1 px ring. Its accessible name carries the value (`Zoom 120%`, description `Reset zoom`, shortcut `Ctrl+0`). | `c3-main` | layout, interact, a11y | User decision 2026-12-17 (terminal zoom indicator), D30a, AC-A11Y-09 | M1 |
| AC-TABS-27 | Narrow windows: the caption buttons (`tabs.ctl:min\|max\|close`, custom chrome on Windows and Linux CSD) always end at the window's right edge, side by side and unclipped; the work column keeps at least the caption buttons, the drag gap, `+` and one `tab_min_width` tab (`vm::tabs::work_min_width`, 304 px with custom chrome); in a narrow strip the zoom label (AC-TABS-26) gives way first, then the collapsed-panel label. As the window narrows the panel narrows to fit, down to `metrics.panel.width_min`, then collapses on its own as if toggled: no panel, the worktree label without the show-panel tool, `sidebar.toggle` and the actions that show the panel do nothing, and `ui.json`'s `panel.visible` and `panel.width` stay unchanged; widening the window brings it back at its width. The main window's minimum size is `metrics.window.min_width` × `metrics.window.min_height` (the rail, its hairline and the work column's minimum). At 300, 480 and 640 px wide the caption buttons are inside the window; with custom chrome the panel is narrowed at 640 and collapsed at 480 and 300. | `c3-main` | layout, interact | accepted default 2026-12-17 (DECISIONS), D26 | M5 |

### TERM · Terminal view chrome

| ID | Statement | Scenario | Verify | Source | Milestone |
|---|---|---|---|---|---|
| AC-TERM-01 | `term` fills the work column below `tabs` with `metrics.terminal.padding_y`/`padding_x` padding on `colors.bg`. | `c3-main` | layout | c3:107, f3:63 | M1 |
| AC-TERM-02 | Terminal cells use `colors.ansi` (colour 0 `colors.ansi.black`, bright black `colors.ansi.bright_black`) and default `colors.ansi.default_fg` on `default_bg`. | `c3-main` | probe | PLAN §Theme tokens, M1.U2 | M1 |
| AC-TERM-03 | The block cursor does not blink: renders 1 s apart are identical and no cursor timer is armed. | `c3-main` | interact, perf | D23, `motion.cursor_blink` | M1 |
| AC-TERM-04 | A `metrics.terminal.scroll_thumb_width` `colors.scroll_thumb` thumb shows at the right edge only while scrolled back. | `s-term-scrolled`, `c3-main` | probe | PLAN §Rendering pipeline 3 | M1 |
| AC-TERM-05 | Box-drawing, block, braille and powerline glyphs are sprites: the Claude dialog frame in c3-main has no gaps between rows or cells along its borders. | `c3-main` | probe | D28, PLAN §Rendering pipeline 3 | M1 |
| AC-TERM-06 | Nerd Font PUA icons in the grid fit within one or two cells. | `s-font-fixture` | probe | PLAN §Rendering pipeline 3, M1.U9 | M1 |
| AC-TERM-07 | At 125 % and 150 % the cell grid snaps to device pixels: no seams in a full-screen block-character fill. | `s-scale-125`, `s-scale-150` | probe | PLAN §Rendering pipeline 3 | M1 |
| AC-TERM-08 | The terminal has keyboard focus at launch. Focus follows one rule (shared with AC-KEY-07, AC-PAL-11 and AC-USAGE-09): cancelling an overlay restores focus to its invoker, so an overlay opened from the terminal returns focus to the terminal; a successful navigation (to a tab, worktree or session) focuses its destination, the target tab's terminal; dismissing a popover restores its trigger. Typed keys then reach the fake PTY of the focused terminal. | `c3-main`, `s-palette-empty`, `s-confirm-shell-child` | interact | PLAN §Palette (dispatch), R3 | M1 |
| AC-TERM-09 | Only the visible tab paints; LRU-attached tabs parse but issue no paint calls. | `c3-main` | perf | D8, PLAN §Rendering pipeline 4 | M1 |
| AC-TERM-10 | `Ctrl+Shift+C`/`V` copy and paste the selection; `Ctrl+C` copies a selection and clears it, else sends `^C`; `Ctrl+V` and `Shift+Insert` paste too (wrapped in bracketed-paste markers when the program enabled them), and `Ctrl+Insert` copies (DECISIONS 2026-12-18); right-click does neither (no right-click copy or paste). Without text on the clipboard, copied files paste their paths (quoted for the shell, translated for WSL, trailing space); with only an image every paste chord emits the image for `terminal.put_file` and the returned path is pasted, or, when the core cannot take files, the chord reaches the program as its own key (`Ctrl+V` as `^V`, `Shift+Insert` nothing); with nothing pasteable `Ctrl+V` is `^V`; `Alt+V` always reaches the program. Dropped files paste like copied ones; a middle click pastes unless the program tracks the mouse (DECISIONS 2026-12-18 and 2026-12-19, agent). | `c3-main` | interact | D29, PLAN §Keybindings (scope review) | M1 |
| AC-TERM-11 | Dead keys (US-Intl, DE) and one CJK IME commit text with visible preedit on Windows, X11 and Wayland. | `c3-main` | manual | M1.U11 | M1 |
| AC-TERM-12 | Terminal zoom pill: every change of the terminal zoom (`Ctrl+=`, `Ctrl+-`, `Ctrl+0`, `Ctrl+wheel`, a palette `copy.palette_zoom_row`, the zoom label) shows `term.zoom_pill` reading `copy.zoom_pill` with the new level, centred `metrics.zoom_pill.top` below the top of the terminal area, on `colors.bg` with a 1 px `colors.line_strong` edge, for `motion.zoom_pill_ms` after the last change, so a change inside that time re-arms it and the pill shows the latest level. A UI zoom change and a zoom command that changes nothing show no pill. One one-shot timer drives it: once it expires no timer is armed and the root is not notified (AC-PERF-01, AC-PERF-05), and while the pill is hidden none is armed. Reduced motion drops only the open slide: the pill still shows. | `c3-main` | interact, perf | User decision 2026-12-17 (terminal zoom indicator), D30a, AC-PERF-01 | M1 |

### STAT · Status glyphs and animation

| ID | Statement | Scenario | Verify | Source | Milestone |
|---|---|---|---|---|---|
| AC-STAT-01 | Each display state renders its `status.<state>.glyph` in `status.<state>.color`; blocked renders `status.blocked.text` in `type.ui` at `status.blocked.size`/`weight`. | `s-all-statuses` | probe, unit | D27, R10 | M3 |
| AC-STAT-02 | Each status glyph is centred in a `status.glyph_box` box inside the `status.lead_slot` slot; rows without a status keep the empty slot so names align. | `s-all-statuses`, `f3-go-to-session` | layout | R10, c3:29 | M3 |
| AC-STAT-03 | Colour stays on the glyph: in rows, tabs, attention and agents, every text pixel has chroma ≤ `limits.chroma_neutral_max`, and no background carries a status hue. | `c3-main`, `f3-go-to-session` | scan | R10, D27, DD11 | M3 |
| AC-STAT-04 | The blocked `!` is shaped at weight `status.blocked.weight` (never 600 or 700). | `s-all-statuses` | text | R10, DESIGN-NOTES §2 trope 17 | M3 |
| AC-STAT-05 | Working spinner (DECISIONS 2026-12-17): the `status.working.glyph` arc turns smoothly, clockwise at a constant rate, one turn per `motion.spinner_period_ms`, about its glyph box's centre; at every pose its ink stays inside the box on one ring. It is painted once as an animated sprite that the window turns before each present, so frames drawn meanwhile show the same glyph box. It keeps turning through a redraw, the palette opening and closing, an environment switch and back, a dialog, and the window losing and regaining focus; a glyph shown only in the Agents list turns too. | `c3-main`, `s-spinner-steps`, `s-env-native` | interact | D27, R10 | M3 |
| AC-STAT-06 | The spinner is the only animation that runs without input (the panel, open and close slides run only for `motion.panel_slide_ms` / `motion.open_slide_ms` / `motion.close_slide_ms` after a toggle, an open or a close, D27 as amended 2026-12-17): with no events, captures at +0, +62, +125, +250, +333, +500, +750, +1000, +1500 and +2000 ms (off-period and mid-step offsets included) are identical outside the working glyph boxes, the only sprites the window turns are working arcs, and no app timer fires and no view redraws during the 2 s (the spinner has no timer). (Usage popover: AC-STAT-15.) | `c3-main`, `f3-palette`, `f3-confirm` | scan, perf | D27, `motion.animations` | M3 |
| AC-STAT-07 | With `ui.reduce_motion = true` or the OS reduced-motion setting, the working glyph is static at `motion.spinner_static_deg` and no animation frame is requested. | `s-reduced-motion`, `s-os-reduced-motion` | interact, perf | D27, D30a | M3 |
| AC-STAT-08 | Resuming renders `status.resuming.glyph` statically in `status.resuming.color`, and the tab title gains ` (resuming)`. | `s-resuming` | probe, unit | PLAN §Theme tokens, PLAN §States, D41 | M3 |
| AC-STAT-09 | Display-state mapping: working → working; blocked → blocked; unseen error → blocked category drawn with `status.error.glyph`/`color`; unseen done → done; interrupted (working → idle) → idle, never done; seen done or error → idle; no status → no glyph. | `s-all-statuses` | unit | D39, PLAN §Agents | M3 |
| AC-STAT-10 | A done or error status becomes seen (glyph turns idle) once its tab is visible in the focused window, and the app sends the visibility through `app.view`. | `s-unfocused` | unit, interact | D39, PLAN §Agents | M3 |
| AC-STAT-11 | Withdrawn (scope review): Clear status (`Ctrl+Shift+K`, `agent.clear`). There is no Clear status action (D39). | — | — | — | — |
| AC-STAT-12 | Usage values ≥ `limits.usage_warn_pct` use `status.blocked.color` and values ≥ `limits.usage_crit_pct` use `status.error.color`; no other warn or critical colour exists. | `c3-usage` | unit, probe | R10, D51 | M4 |
| AC-STAT-13 | Twenty status events for one terminal within 1 s repaint its glyph at most `motion.status_coalesce_hz` times. | `c3-main` | perf | M1.T8 | M3 |
| AC-STAT-14 | For one terminal, the tree glyph, tab glyph, attention row, agents row, window title count and rail badge agree after every status event. | `c3-main`, `s-all-statuses` | unit | D27, D30, D39 | M3 |
| AC-STAT-15 | AC-STAT-06's captures and timer check also hold with the usage popover open: only working glyph boxes change, only status glyph arcs turn (one under the popover turns unseen) and no timer fires. Split from AC-STAT-06. The popover has no open slide (it is no palette, menu or dialog). | `c3-usage` | scan, perf | D27, D51, `motion.animations` | M4 |
| AC-STAT-16 | Agent message in tooltips: the tooltip of an agent's status glyph (tab, tree row, Agents row, Attention row) reads the state name on the first line and the sanitized status message (AC-PANEL-23) on a second `colors.muted` line; without a message it reads the state name only. In `s-hover-status` the tooltip of `tabs.tab.glyph:t_update_ui_plan` is `Blocked` then `Allow edit to docs/PLAN.md?`. | `s-hover-status` | interact, text | PLAN §Agents, D38, D39 (scope review) | M3 |

### USAGE · Usage

| ID | Statement | Scenario | Verify | Source | Milestone |
|---|---|---|---|---|---|
| AC-USAGE-01 | `usage.popover` is `metrics.popover.usage_width` wide, with left = `metrics.rail.width` + 1 + `metrics.rail.popover_gap` and its bottom aligned to the trigger's bottom, `metrics.popover.padding` padding, a `colors.line_strong` edge, `colors.bg` interior and radius ≤ `metrics.radius_max`. | `c3-usage` | layout, probe | R12, D51, c3:114, c3:500-504 | M4 |
| AC-USAGE-02 | The header row reads `copy.usage_title` (`type.roles.popover_title`), `3m ago` (`type.roles.time`) and the `icons.refresh` tool with tooltip `copy.tooltip_refresh`; there is no subtitle line. | `c3-usage` | probe, unit | R12, DESIGN-NOTES §2 trope 9 | M4 |
| AC-USAGE-03 | Provider blocks are separated by `metrics.popover.section_gap` of space; no `colors.line` or `colors.line_strong` pixel lies between them. | `c3-usage` | scan | R12, DD13 | M4 |
| AC-USAGE-04 | Provider title row: icon · name (`colors.fg`) · account right-aligned (`type.roles.secondary`, ellipsis); window lines: label `colors.muted` · value right-aligned (`type.roles.usage_value`) · reset text (`type.roles.usage_reset`), indented `metrics.popover.line_indent` in columns `value_column`/`reset_column`. | `c3-usage` | layout | D51, c3:118-125 | M4 |
| AC-USAGE-05 | Values render `82%` in `status.blocked.color`, `93%` in `status.error.color`, and the others in `colors.fg`. | `c3-usage` | probe | R10, D51 | M4 |
| AC-USAGE-06 | Content matches the fixture: accounts `n.okafor@fastmail.com` (Claude, Codex) and `mojangplsfix` (Copilot), window labels from `copy.usage_rows`, and the reset texts of c3-usage. | `c3-usage` | unit | D51, R17, DD15 | M4 |
| AC-USAGE-07 | ↻ click, Enter on the focused ↻, and palette Reload usage each send one `usage.refresh`; a second request within `limits.usage_manual_min_interval_s` sends no new fetch to the fake daemon. | `c3-usage` | interact | D50, M4.U3 | M4 |
| AC-USAGE-08 | `3m ago` and reset countdowns update only while the window is visible and focused; no countdown timer is armed otherwise. | `s-unfocused` | perf | PLAN §Usage display spec, D50 | M4 |
| AC-USAGE-09 | The popover opens on click and on Enter on a focused `rail.usage:*`; `Escape` or an outside click dismisses it and returns focus to its trigger `rail.usage:claude` (the popover rule of AC-TERM-08). | `c3-usage` | interact | M4.U6, D30a | M4 |
| AC-USAGE-10 | A provider in error hides its values in the popover and shows the reason on that provider's line. | `s-usage-error` | probe, unit | D51 | M4 |
| AC-USAGE-11 | The short-line formatter renders `5h 42% · wk 18%`; the rail shows only the percentage because it lacks the space. | `c3-main` | unit | D51 | M4 |
| AC-USAGE-12 | Withdrawn (scope review): the usage disclosure notice and the usage master switches. Polling is on by default with per-provider switches only (D50). | — | — | — | — |
| AC-USAGE-13 | Golden: c3-usage matches its approved baseline. | `c3-usage` | golden | R12, D51 | M4 |

### PAL · Palette, pickers, go-to

| ID | Statement | Scenario | Verify | Source | Milestone |
|---|---|---|---|---|---|
| AC-PAL-01 | `palette` is `metrics.palette.width` wide, `metrics.palette.top` from the top, horizontally centred, with a `colors.bg` interior, `colors.line_strong` edge, radius ≤ `metrics.radius_max`, and no footer below the list. | `s-palette-empty`, `f3-palette` | layout, probe | R14, D29 | M1 |
| AC-PAL-02 | `palette.query` is `metrics.palette.query_height` tall with `query_padding_x` padding, text at `type.roles.palette_query`, a `colors.fg` bottom hairline while focused, a `metrics.caret_height_palette` caret, and no box around it. | `s-palette-empty`, `f3-palette` | probe | R5, R14, DD4, DD5 | M1 |
| AC-PAL-03 | Multi-step prompts show their path as `colors.muted` text left of the query (`New worktree ›`, `New worktree › login-fix › from ›`); no step numbers or eyebrows. | `f3-new-worktree`, `s-new-worktree-from` | probe, unit | R14, DESIGN-NOTES §2 trope 5 | M2 |
| AC-PAL-04 | One-line result rows are `metrics.palette.row_height` tall: lead slot · `colors.muted` kind icon · title, and a right-aligned end text (chord or `type.roles.time`). (Two-line session rows: AC-PAL-25.) | `s-palette-empty`, `f3-palette` | layout | R14 | M1 |
| AC-PAL-05 | The selected row is filled `colors.fill_selected` across the palette width (leftmost 4 px equal the fill, no bar) and its title is `colors.fg_strong`. | `s-palette-empty`, `f3-palette`, `f3-go-to-session` | probe | R1, R14, DD1 | M1 |
| AC-PAL-06 | Action rows show their chord right-aligned as `type.roles.keyboard_hint` plain text (in `f3-palette`: `Ctrl+Shift+N`, `Ctrl+Shift+]`, `Ctrl+Shift+[`); no `colors.line`/`line_strong` pixel or fill surrounds the chord (no keycap). | `s-palette-empty`, `f3-palette` | probe | R15, DD8, DESIGN-NOTES §2 trope 7 | M1 |
| AC-PAL-07 | Displayed chords follow `[keys]`: rebinding an action to `Ctrl+Shift+Y` shows that chord on its row, and `"none"` shows no chord (`tab.new` in `s-palette-empty`; `worktree.create` in `f3-palette`). | `s-palette-empty`, `f3-palette` | unit | D29 | M1 |
| AC-PAL-08 | Group headings (`type.roles.palette_group_heading`, `metrics.palette.group_heading_height`) appear only when the list mixes kinds: f3-palette shows `Actions` and `Worktrees`, the new-tab chooser of `s-new-tab-chooser` shows none. | `f3-palette`, `s-new-tab-chooser` | unit | R14, R9 | M2 |
| AC-PAL-09 | Query `work` lists, in order: `worktree.create` (`New worktree…`), `worktree.next`, `worktree.prev`, `Rename worktree…`, `Move worktree to group…`, `Remove worktree…`, `Move worktree up`, `Move worktree down` (AC-TREE-24), then `wt:w_login` with its mono branch and the project name as end text; `work` is highlighted per R4. The mockup also draws `Prune worktrees`; the app does not (worktree prune is cut). | `f3-palette` | unit | D29, R4, f3:266-276, DECISIONS "f3-palette lists Move worktree up/down" | M2 |
| AC-PAL-10 | A query with no results shows exactly one `colors.muted` line `copy.no_matches`. | `s-palette-nomatch` | probe | R4 | M1 |
| AC-PAL-11 | ↑/↓ move the selection and Enter runs the selected item. Focus follows the AC-TERM-08 rule: `Escape` closes the palette and restores focus to its invoker (the terminal, or the tree row in `s-invoker-tree`); a navigation item focuses its destination's terminal; an action that opens another overlay hands focus to it, and cancelling that overlay returns focus to the original invoker. | `s-palette-empty`, `f3-palette`, `s-invoker-tree` | interact | D29, R14 | M1 |
| AC-PAL-12 | `Ctrl+Shift+P` opens the palette with the action list; every action that has a CLI verb uses the CLI method name as its id (`worktree.create`, `project.add`). | `s-palette-empty` | interact, unit | D29, PLAN §Palette and action registry | M1 |
| AC-PAL-13 | The palette is the only chooser and prompt: add project, move to group, the ref picker, Go to project and starting a stopped distro all open palette steps; the only other surfaces are tooltips, `usage.popover`, the Edit modal and destructive dialogs. (New-tab chooser and Go to session: AC-PAL-24.) | `s-go-to-project`, `s-new-worktree-from`, `s-wsl-stopped` | interact | D29, R13, DD7 | M2 |
| AC-PAL-14 | Choices are stacked list rows: branch choices in f3-new-worktree and harness choices in the new-tab chooser are `metrics.palette.row_height` rows in one column; no two option elements sit side by side (no segmented control or chip row). | `f3-new-worktree`, `s-new-tab-chooser` | layout | R14, DD7, DESIGN-NOTES §2 trope 12 | M2 |
| AC-PAL-15 | Go to session (`Ctrl+Shift+O`) opens with placeholder `copy.palette_session_placeholder`; it matches tab title, harness, worktree and status message across all environments, and rows are two-line: glyph · harness icon · title, then `Env › project › worktree · message`. | `f3-go-to-session` | unit, layout | D30b, M3.U11 | M3 |
| AC-PAL-16 | Query `plan` returns in order: `Update PLAN.md` (blocked, Claude), `Plan split-pane layout` (omp), `Upgrade to 1.21.4` (Windows › mc-modpack), `nvim docs/PLAN.md` (shell, no status); matches in titles and second lines are highlighted. | `f3-go-to-session` | unit | D30b, R4 | M3 |
| AC-PAL-17 | Agent messages in palette second lines are `colors.muted` (no hue). | `f3-go-to-session` | scan | R10, DESIGN-NOTES flows-v2 fix 3 | M3 |
| AC-PAL-18 | Choosing a session in a running environment switches to it and focuses the tab; choosing one in a stopped environment first shows the palette confirmation to start that distro. | `f3-go-to-session`, `s-wsl-stopped` | interact | D30b, D37, M1.U17 | M3 |
| AC-PAL-19 | Go to project lists projects of every environment; Enter selects the project in its environment. | `s-go-to-project` | unit, interact | D30b, M2.U4 | M2 |
| AC-PAL-20 | Withdrawn (scope review): Send next chord to terminal (D29). | — | — | — | — |
| AC-PAL-21 | The command-mode placeholder is exactly `copy.palette_command_placeholder`: at most `limits.placeholder_max_chars` characters, sentence case, without ellipsis or chord. | `s-palette-empty` | text | R5, R17 | M1 |
| AC-PAL-22 | Golden: f3-palette matches its approved baseline. | `f3-palette` | golden | R14, R15 | M2 |
| AC-PAL-23 | Golden: f3-go-to-session matches its approved baseline. | `f3-go-to-session` | golden | R14, D30b | M3 |
| AC-PAL-24 | The new-tab harness chooser and Go to session open as palette steps, not as separate surfaces. Split from AC-PAL-13. | `s-new-tab-chooser`, `f3-go-to-session` | interact | D29, D30b, R13, DD7, M3.U7, M3.U11 | M3 |
| AC-PAL-25 | Two-line result rows are `metrics.palette.row_height_two_line` tall: status glyph · `colors.muted` harness icon · title, a `type.roles.secondary` second line and a right-aligned `type.roles.time` end text. Split from AC-PAL-04. | `f3-go-to-session` | layout | R14, D30b, M3.U11 | M3 |
| AC-PAL-26 | Go to session searches the agent message: query `token refresh` lists exactly `t_login_codex` (message `Updating the token refresh path`), with the matched characters highlighted in the second line (AC-PAL-16 rules). | `s-go-to-session-message` | unit | D30b, PLAN §Palette (scope review) | M3 |

### WT · New-worktree flow

| ID | Statement | Scenario | Verify | Source | Milestone |
|---|---|---|---|---|---|
| AC-WT-01 | `Ctrl+Shift+N` or `New worktree…` opens the palette with path `copy.palette_new_worktree_path` and placeholder `copy.branch_placeholder`. | `f3-new-worktree` | interact | D29, R14, PLAN §Keybindings | M2 |
| AC-WT-02 | Typing `login-fix` lists: `Create branch login-fix from origin/main` with second line `~/src/zookeepr.worktrees/login-fix` (selected), `Create branch login-fix from…`, then `Local branches` and `Remote branches` groups with fuzzy matches. | `f3-new-worktree` | unit | D33, D33a, R14 | M2 |
| AC-WT-03 | Branch names and paths in these rows are mono; fuzzy-matched characters are `colors.fg_strong` at `type.weight_emphasis`. | `f3-new-worktree`, `f3-reuse` | probe | R0, R4 | M2 |
| AC-WT-04 | A branch checked out in any worktree shows end text `copy.open_worktree_end`; other branches show their age and non-zero counters (`↓3  5d`, `2d`, `1w`). | `f3-new-worktree`, `f3-reuse` | unit | D33a | M2 |
| AC-WT-05 | Enter on a Create row (`Create branch login-fix from origin/main`) closes the palette and sends exactly one `worktree.create` with branch and from and no `agent` or `prompt`; after its result the app sends one `terminal.new` for a shell in the new worktree, which becomes current with that shell tab active and focused. | `s-new-worktree-shell` | interact | user 2026-12-14, D34, PLAN §Create flow, M2.U3 | M2 |
| AC-WT-06 | No program or prompt step: after a Create, from-ref or reuse row the flow shows no further palette step, no palette item key starts with `harness:` and no prompt field appears. Agents start from the tab strip (AC-TABS-21, AC-TABS-25). | `s-new-worktree-shell`, `s-new-worktree-from`, `f3-reuse` | unit | user 2026-12-14, D34 | M2 |
| AC-WT-07 | `Create branch login-fix from…` opens a ref-chooser step; the chosen ref is sent as `from`. | `s-new-worktree-from` | interact | D33a | M2 |
| AC-WT-08 | When the query equals a branch already checked out (`feat/login`), no Create rows appear; that branch is first and selected with second line `Login rework · ~/src/zookeepr-login` and end text `Open worktree`; Enter opens that worktree, sends no create, and adds the worktree to the project if it was unknown. | `f3-reuse` | unit, interact | D33a | M2 |
| AC-WT-09 | Enter on a remote branch row (`origin/hotfix/login-fix`) sends a create for that remote branch, which checks out the tracking branch. | `f3-new-worktree` | interact | D33a | M2 |
| AC-WT-10 | The flow paints none of `copy.forbidden_phrases` (no explanation of tracking branches, setup or reuse). | `f3-new-worktree`, `f3-reuse` | unit | R17, DESIGN-NOTES §2 tropes 8, 9 | M2 |
| AC-WT-11 | Golden: f3-new-worktree matches its approved baseline. | `f3-new-worktree` | golden | R14, D33a | M2 |
| AC-WT-12 | Withdrawn (user, 2026-12-14): the golden of `f3-new-worktree-agent`, superseded by AC-WT-05 and AC-WT-06. | — | — | — | — |
| AC-WT-13 | Golden: f3-reuse matches its approved baseline. | `f3-reuse` | golden | D33a | M2 |
| AC-WT-14 | A worktree removed from the list (`hidden`) is absent from the tree and the palette's worktree rows but its branch still lists with end text `copy.open_worktree_end`; Enter on it sends `worktree.hide {hidden:false}` (no create), lists it again and makes it current. | `c3-main`, `f3-reuse` | interact | user 2026-12-15, D33a | M2 |

### MODAL · Edit modals, confirm dialogs, scrim

| ID | Statement | Scenario | Verify | Source | Milestone |
|---|---|---|---|---|---|
| AC-MODAL-01 | `modal` is `metrics.modal.width` wide, `metrics.modal.top` from the top, horizontally centred, with `metrics.modal.padding` padding, a `colors.bg` interior, `colors.line_strong` edge and radius ≤ `metrics.radius_max`, over the scrim. | `c3-edit-project` | layout, probe | R6, D31 | M2 |
| AC-MODAL-02 | The Edit modal opens with focus in `modal.name`: its hairline is `colors.fg` and the caret is visible; typing edits the name. | `c3-edit-project` | interact, probe | R6, PLAN §Edit modal | M2 |
| AC-MODAL-03 | `modal.title` reads `Edit project` at `type.roles.dialog_title`; the modal has no header bar, footer or hint row. | `c3-edit-project` | probe, unit | R6, R13 | M2 |
| AC-MODAL-04 | `modal.name` holds the tinted project icon and the name; `modal.info` shows the path in mono `colors.muted`, indented `metrics.modal.styled_indent`. | `c3-edit-project` | layout, probe | R6, c3:137-139 | M2 |
| AC-MODAL-05 | Labels read `copy.modal_icon_label` and `copy.modal_colour_label` at `type.roles.modal_label`, each `metrics.modal.label_margin_top` below the previous block, as separate rows. | `c3-edit-project` | probe, layout | D31, R6 | M2 |
| AC-MODAL-06 | The icon grid has `metrics.modal.icon_columns` columns, `icon_grid_gap` gaps and `icon_cell_height` cells, lists `icons.curated` in order (animals first), and ends with `copy.modal_custom_icon` spanning `custom_cell_span` columns. | `c3-edit-project` | layout, unit | D31, D28a, R6 | M2 |
| AC-MODAL-07 | The current icon and colour are marked by a 1 px inset `colors.fg_strong` outline; the cell interior stays `colors.bg` (no filled highlight). | `c3-edit-project` | probe | R6 | M2 |
| AC-MODAL-08 | The colour row lists None (`swatches.none_glyph`), the 8 swatches in `swatches.order` as `metrics.modal.swatch_dot` dots in `swatch_cell` cells (`swatch_gap` apart), then `copy.modal_custom_colour`. | `c3-edit-project` | layout, probe | D31, R6 | M2 |
| AC-MODAL-09 | Picking an icon or colour updates the `modal.name` icon at once; Save sends the rename with icon and colour; Cancel or `Escape` sends nothing. | `c3-edit-project` | interact | D31, M2.P8 | M2 |
| AC-MODAL-10 | Enter in the name field saves and `Escape` cancels; no painted text mentions Enter or Esc. | `c3-edit-project`, `c3-edit-worktree` | interact, text | R6, DD9, DESIGN-NOTES §2 trope 8 | M2 |
| AC-MODAL-11 | Tab moves focus name → icon grid → colour row → Cancel → primary; arrow keys move within the grid and the colour row; the focused cell shows a 1 px `colors.muted` inset outline, distinct from the `colors.fg_strong` current-choice outline. The focused ids equal the `s-walk-modal` expected list in FIXTURES §7.2. | `s-walk-modal` | interact | D30a, R3, R6 (derived) | M2 |
| AC-MODAL-12 | `modal.btn:cancel` (`type.roles.button`) and `modal.btn:primary` (`type.roles.button_primary`) are right-aligned, `metrics.modal.button_height` tall, `buttons_gap` apart, `buttons_margin_top` below the content, each with a `colors.line_strong` border. | `c3-edit-project` | layout, probe | R6, R13 | M2 |
| AC-MODAL-13 | Custom icon: the label `copy.modal_custom_icon_label` with a back chevron (tooltip `copy.modal_back_tooltip`), a focused search field with `icons.search`, `metrics.modal.glyph_row_height` result rows (16 px glyph · name with R4 match · mono codepoint at right), the first result filled `colors.fill_selected`, and a last row `copy.modal_choose_image`. | `c3-edit-custom-icon` | layout, probe | D31, R6 | M2 |
| AC-MODAL-14 | Full-set glyph search: `rust` returns `icons.glyph_search_fixture` in order; `U+F1617` and `f1617` both return `md-language_rust`. | `c3-edit-custom-icon`, `s-glyph-codepoint` | unit | D31 | M2 |
| AC-MODAL-15 | The glyph-name table is not decompressed at startup; it is decompressed on the first Custom icon open and reused afterwards; its compressed size is ≤ `limits.glyph_table_max_kib` KiB. | `c3-edit-custom-icon` | perf, unit | PLAN §Edit modal | M2 |
| AC-MODAL-16 | `Choose image…` opens the platform file chooser for PNG/SVG; the chosen image (`split-16.png` from the fake chooser) becomes the `modal.name` icon at `limits.custom_icon_px`, untinted, and Save sends it with the rename. | `s-choose-image` | interact | D31 | M2 |
| AC-MODAL-17 | Custom colour: `modal.picker.sv` (`metrics.picker.sv_width`×`sv_height`), `modal.picker.hue` (`sv_width`×`hue_height`) and `modal.picker.hex` (focused, with a `metrics.modal.swatch_dot` preview); typing `#7fb4ca` moves the SV ring and hue bar and retints the preview and the `modal.name` icon live. | `c3-edit-custom-color` | interact, probe | D31, R6 | M2 |
| AC-MODAL-18 | An invalid hex shows a one-line `status.error.color` message under the field and leaves the previous tint. | `c3-edit-custom-color` | interact | R6, D31 | M2 |
| AC-MODAL-19 | The picker is flat: no shadow or radius on `modal.picker.sv`/`hue`; the handles are 1 px `colors.picker_handle` outlines. | `c3-edit-custom-color` | probe | c3:152-158 | M2 |
| AC-MODAL-20 | Rename worktree: title `copy.modal_rename_worktree`, no icon in `modal.name`, the alias `Login rework` selected on open, `modal.info` = `icons.branch_info` + mono `feat/login`, and no Icon or Colour rows. | `c3-edit-worktree` | probe, unit | D31, R6 | M2 |
| AC-MODAL-21 | Edit group has the same structure as Edit project with title `copy.modal_edit_group`. | `s-edit-group` | unit | D31 | M2 |
| AC-MODAL-22 | New group: title `New group in zookeepr` and action `copy.modal_create_group`; a duplicate name turns the field hairline `status.error.color` and shows `Experiments already exists` at `type.roles.modal_error` directly under it; Enter sends nothing. | `c3-rename` | probe, interact | R6, D31 | M2 |
| AC-MODAL-23 | No space is reserved for errors: the modal is exactly (`metrics.modal.error_line_height` + `error_padding_top`) px taller with the error than without it. | `c3-rename` | layout | R6 | M2 |
| AC-MODAL-24 | Enter with an empty name shows a one-line `status.error.color` message and sends no request. | `s-edit-empty-name` | interact | R6 | M2 |
| AC-MODAL-25 | Rename is never inline: Rename worktree…, Rename project and New group each open the modal, and no tree row ever becomes an editable field. | `c3-edit-worktree`, `c3-rename` | interact | D31, R13 | M2 |
| AC-MODAL-26 | `dialog` is `metrics.dialog.width` wide, `metrics.dialog.top` from the top, horizontally centred, `metrics.dialog.padding` padding, `colors.line_strong` edge, `colors.bg` interior, over the scrim. | `s-confirm-shell-child`, `f3-confirm` | layout, probe | R13 | M1 |
| AC-MODAL-27 | Dialog content is exactly: title question (`type.roles.dialog_title`), one sentence (`type.roles.dialog_body`; the remove-worktree dialog has one sentence per action, user 2026-12-15), and right-aligned `Cancel` then the verb + object action in `status.error.color`; the remove-worktree dialog adds `Remove from list` between them and, for a branch other than the default, the checkbox `copy.confirm_option_delete_branch` (off on open, `metrics.dialog.option_*`) between the sentence and the buttons; no header bar, footer, hint row or icon. | `s-confirm-shell-child`, `f3-confirm`, `s-confirm-remove-worktree` | probe, text | R13, DD9, DESIGN-NOTES §2 trope 20, user 2026-12-15 | M1 |
| AC-MODAL-28 | `Cancel` has focus on open (border and text `colors.fg_strong`); Enter keeps the tab; Tab moves focus to `Close tab`, after which Enter closes it. | `s-confirm-shell-child`, `f3-confirm` | interact, probe | R13 | M1 |
| AC-MODAL-29 | `Escape` or a click on the scrim cancels a dialog or Edit modal. | `s-confirm-shell-child`, `f3-confirm`, `c3-edit-project` | interact | R6, R13 (scrim click: derived) | M1 |
| AC-MODAL-30 | A dialog appears only for destructive confirmation; at M1 that is closing a shell with a foreground child and Quit and stop all terminals, and closing an idle shell tab closes at once. (Removing a worktree: AC-MODAL-38; working or blocked agents: AC-TABS-20.) | `c3-main`, `s-confirm-shell-child`, `s-confirm-quit-stop-all` | interact | R13, D12, DD9 | M1 |
| AC-MODAL-31 | f3-confirm copy is exactly `copy.confirm_title_working`, `Codex is still working in Login rework. Closing the tab stops it.` and `copy.confirm_action_close_tab`; the other dialogs follow the same structure. | `f3-confirm`, `s-confirm-remove-worktree`, `s-confirm-quit-stop-all` | unit | R13, R17 | M3 |
| AC-MODAL-32 | Golden: c3-edit-project matches its approved baseline. | `c3-edit-project` | golden | R6, D31 | M2 |
| AC-MODAL-33 | Golden: c3-edit-custom-icon matches its approved baseline. | `c3-edit-custom-icon` | golden | R6, D31 | M2 |
| AC-MODAL-34 | Golden: c3-edit-custom-color matches its approved baseline. | `c3-edit-custom-color` | golden | R6, D31 | M2 |
| AC-MODAL-35 | Golden: c3-edit-worktree matches its approved baseline. | `c3-edit-worktree` | golden | R6, D31 | M2 |
| AC-MODAL-36 | Golden: c3-rename matches its approved baseline. | `c3-rename` | golden | R6 | M2 |
| AC-MODAL-37 | Golden: f3-confirm matches its approved baseline. | `f3-confirm` | golden | R13 | M3 |
| AC-MODAL-38 | Removing a worktree asks for destructive confirmation with the AC-MODAL-27 structure: `Cancel` · `copy.confirm_action_hide_worktree` · `copy.confirm_action_delete_worktree`. The fake daemon receives nothing until a button is activated; `Remove from list` sends `worktree.hide` and ignores the checkbox; either action first asks the close-tab question of its most urgent running tab (`copy.confirm_title_blocked` for a blocked agent, else `copy.confirm_title_working` for a working one, else `copy.confirm_title_running` for a program in front of a shell; consistency fix 2026-12-16), whose confirm forces past the core's `busy` guard; `Delete worktree` sends `worktree.remove` with `delete_branch` equal to the checkbox; a `dirty_worktree` refusal asks `copy.confirm_title_discard` and resends with `force`. Split from AC-MODAL-30. | `s-confirm-remove-worktree` | interact | R13, D35, DD9, M2.U3, user 2026-12-15 | M2 |

### TRAY · Tray, toast, notifications, logo

| ID | Statement | Scenario | Verify | Source | Milestone |
|---|---|---|---|---|---|
| AC-TRAY-01 | Closing the window drops the window, its renderer handle and its sprite/glyph atlases while the process keeps running and keeps receiving daemon events (model check: zero windows, zero live renderer and atlas handles in the app's counters, event handler still invoked). Device destruction itself is not observable with the fake platform; the secondary check is the release trace of AC-BUD-05 (GPU device count 0 in tray-only mode). | `s-tray-only` | interact, bench | D12, M1.U23 | M1 |
| AC-TRAY-02 | The tray menu model is exactly `copy.tray_open` (default item), a separator, `copy.tray_quit`, `copy.tray_quit_stop`. | `s-tray-only`, `f3-tray-toast` | unit | D12, f3:337-342 | M1 |
| AC-TRAY-03 | Open recreates the window with the previous selection; Quit exits and sends no stop to any core; Quit and stop all terminals stops every core, then exits; a connected core that cannot be sent the stop counts as not stopped, and the app stays open instead of waiting for an answer. | `s-tray-only` | interact | D12 | M1 |
| AC-TRAY-04 | With no tray host, closing the window quits the app and the cores keep running. | `s-no-tray-host` | interact | D12 | M1 |
| AC-TRAY-05 | In development builds the tray icon is rendered from the Huddle SVGs (`metrics.logo.tray`/`tray_16`, M1.U23 uses them directly) and the window icon from On the terminal (`metrics.logo.mark`/`mark_16`). (Shipped assets: AC-TRAY-26.) | `s-tray-only` | unit | D28a, PLAN §Logo, M1.U23 | M1 |
| AC-TRAY-06 | Every 16 px raster is rendered from the hand-drawn `*-16.svg` file, never downscaled from the large mark; larger sizes come from the full SVG. | `f3-tray-toast` | unit | D28a, PLAN §Logo | M5 |
| AC-TRAY-07 | The 16 px tray and mark rasters at 1× have only alpha 0 or 255 and a single RGB value per variant (white or black); no grey anti-aliasing pixels. | `f3-tray-toast`, `s-tray-dark` | probe | D28a, PLAN §Logo | M5 |
| AC-TRAY-08 | The 16 px Huddle raster is pixel-for-pixel the hand-drawn grid: every `rect` cell of `zookeepr-tray-16.svg` is opaque and every other pixel is transparent. | `f3-tray-toast`, `s-tray-light` | probe | D28a, PLAN §Logo | M5 |
| AC-TRAY-09 | The 16 px On the terminal raster is pixel-for-pixel `zookeepr-mark-16.svg` in the same way, and the 24 px app icon is rendered from `zookeepr-mark.svg`, not upscaled from 16 px. | `f3-tray-toast` | probe | D28a, PLAN §Logo | M5 |
| AC-TRAY-10 | On Windows the tray uses the white variant when the taskbar is dark and the black one when it is light (`SystemUsesLightTheme`), and switches when the setting changes. | `s-tray-dark`, `s-tray-light` | unit | PLAN §Logo | M1 |
| AC-TRAY-11 | The ICO contains every size in `metrics.logo.ico_sizes` and the Linux install ships hicolor PNGs at `metrics.logo.hicolor_sizes`. | `f3-tray-toast` | unit | PLAN §Logo, M5.B5 | M5 |
| AC-TRAY-12 | Golden (stand-in for OS-drawn surfaces): the white and black 16 px tray rasters and the 24 px app icon match their approved baselines. | `f3-tray-toast` | golden | D28a | M5 |
| AC-TRAY-13 | Notifications fire when an agent enters blocked or error, or finishes while its tab is not focused; none fires when that terminal and the window are focused, or for a repeated status that is not a transition. BEL raises no notification and no attention. The `s-notify` timeline raises exactly toasts #1–#5 of FIXTURES §7.11. | `s-notify` | unit | D30, M3.A11 (scope review) | M3 |
| AC-TRAY-14 | At most one notification per terminal per `limits.notify_rate_limit_s` (fixed clock); different terminals are limited independently. | `s-notify` | unit | D30 | M3 |
| AC-TRAY-15 | Notifications are raised in tray-only mode (no window). | `s-tray-only` | interact | D30, D12 | M3 |
| AC-TRAY-16 | `notify.os_toasts = false` suppresses every notification and the title count is unchanged; the timeline otherwise matches `s-notify` (FIXTURES §7.11). `os_toasts` is the only `[notify]` switch: no flash, urgency or BEL setting exists. | `s-notify-no-toasts` | unit | D30, PLAN §config [notify] (scope review) | M3 |
| AC-TRAY-17 | Toast payloads follow the `[copy]` templates, the one payload definition for every platform: title `copy.toast_title_blocked` / `toast_title_error` / `toast_title_done` by trigger, body `copy.toast_body` (the sanitized status message, else the tab title), attribution `copy.toast_attribution`; sentence case, no `!`. The blocked toast of `f3-tray-toast` is title `ui-mockups needs input`, body `Allow edit to docs/PLAN.md?`, attribution `Claude Code · zookeepr · WSL · Ubuntu`, Huddle app icon; the `s-notify` toasts equal the payloads listed in FIXTURES §7.11. | `f3-tray-toast`, `s-notify` | unit | D30, D28a, R17, f3:343-348 | M3 |
| AC-TRAY-18 | Activating a notification shows (or recreates) the window, selects its environment, project and worktree and focuses that exact tab. | `s-notify` | interact | D30 | M3 |
| AC-TRAY-19 | Platform route (D28a): Windows toasts carry the AppUserModelID of the `install.ps1` Start-menu shortcut; when the fake platform reports a verified registry AUMID `IconUri` for Huddle, the toast sets no `appLogoOverride`, otherwise it sets `appLogoOverride` to `icons\zookeepr-toast.png`. Linux calls `org.freedesktop.Notifications.Notify` with app name `zookeepr`, `app_icon` = the Huddle icon and a default action. The recorded platform call names the route taken (`aumid_icon_uri`, `app_logo_override` or `fdo_app_icon`). | `s-notify` | unit | D30, D28a, PLAN §Attention and notifications | M3 |
| AC-TRAY-20 | Manual check (Windows 11 and GNOME/KDE, dark and light taskbars, 100/125/150/200 %): the tray icon reads as the Huddle mark; the tray menu shows Open zookeepr (default), Quit, Quit and stop all terminals; a blocked agent raises a toast with the Huddle icon, title and message; clicking it opens that tab. | `f3-tray-toast` | manual | D12, D28a, D30, M5.B5 | M5 |
| AC-TRAY-21 | After Quit, a status change in any daemon raises no OS notification. | `s-tray-only` | unit | PLAN §Attention and notifications | M3 |
| AC-TRAY-22 | Withdrawn (scope review): the taskbar flash and urgency hint (D30). | — | — | — | — |
| AC-TRAY-23 | The window title is `(N) zookeepr` with N = blocked agents across connected environments (unseen errors included), and `zookeepr` when N = 0; it follows every status event (AC-STAT-14). It is set on the OS window (FakePlatform `set_title`), so the count shows in the taskbar, Alt-Tab and window list. On Windows with the custom titlebar no chrome text run paints the title, so the count is not drawn twice. | `c3-main`, `s-attention-empty` | unit, text | D30, D26, PLAN §Tab strip | M3 |
| AC-TRAY-24 | `app.start_at_login` (default true) registers the Run entry or autostart `.desktop` that launches tray-only with no window; setting it false removes the registration. | `s-tray-only` | unit | D12, M1.U24 | M1 |
| AC-TRAY-25 | A second launch sends `app.activate`; the running app raises its window and the second process exits 0. | `s-second-launch` | interact | D9, M1.U21 | M1 |
| AC-TRAY-26 | Shipped icon assets come from the right mark: the app ICO, Start-menu/`.desktop` hicolor PNGs, installer and README image from On the terminal; the tray rasters and the toast PNG from Huddle. The Windows zip's `icons\` holds exactly `metrics.logo.windows_zip_icons`: `zookeepr.ico` (On the terminal, `metrics.logo.ico_sizes`), `tray-dark.png` and `tray-light.png` (Huddle, `metrics.logo.tray_sizes`) and `zookeepr-toast.png` (Huddle). Split from AC-TRAY-05. | `f3-tray-toast` | unit | D28a, D55, PLAN §Logo, M5.B1, M5.B5 | M5 |

### KEY · Keyboard and focus

| ID | Statement | Scenario | Verify | Source | Milestone |
|---|---|---|---|---|---|
| AC-KEY-01 | The default keymap equals `[keys]` exactly (registry dump vs spec). | `c3-main` | unit | D29, PLAN §Keybindings | M1 |
| AC-KEY-02 | Every default global chord matches `keys.rules.global_patterns` and none matches `keys.rules.forbidden_global`, except `keys.rules.global_exceptions`: the zoom chords (`Ctrl+=`, `Ctrl++`, `Ctrl+-`, `Ctrl+0`) and `edit.paste`'s `Ctrl+V`, which are global and never reach the PTY (`"edit.paste" = "none"` gives the program `^V`; `Ctrl+V` with no text or files on the clipboard reaches it too, AC-TERM-10); no `Alt+<digit>` binding exists. | `c3-main` | unit, interact | D29 and its zoom (user, 2026-12-14) and `Ctrl+V` (user, 2026-12-18) exceptions | M1 |
| AC-KEY-03 | With the terminal focused, `Ctrl+C`, `Ctrl+P`, `Alt+1`, `Alt+F`, `Escape`, `Shift+Tab`, `F5` and `Ctrl+Shift+-` reach the fake PTY as encoded bytes and trigger no app action. | `c3-main` | interact | D29, PLAN §Keybindings | M1 |
| AC-KEY-04 | Rebinding under `[keys]` moves an action to the new chord; `"none"` disables it and the chord then reaches the terminal (`"zoom.out" = "none"` gives `Ctrl+-` to the program). | `c3-main` | interact | D29 | M1 |
| AC-KEY-05 | Dispatch order is palette → global → focused list → terminal: ↑/↓/Enter/`Escape` go to the open palette, else to the focused list, else to the terminal. | `f3-palette`, `c3-keyboard`, `c3-main` | interact | PLAN §Palette and action registry | M1 |
| AC-KEY-06 | `Ctrl+Shift+P` opens the palette and `Ctrl+Shift+F` focuses the panel filter, from any focus state. (`Ctrl+Shift+O`: AC-KEY-15.) | `c3-main` | interact | D29, D30b | M2 |
| AC-KEY-07 | Cancelling restores the invoker (the AC-TERM-08 rule): `Escape` closes the palette, the Edit modal and a dialog, each time returning focus to the element focused when the first overlay of the chain opened: the terminal in `s-palette-empty`, `s-confirm-shell-child` and `c3-edit-project`, and `panel.tree.row:w_fix_pty` with its cursor outline for each overlay of `s-invoker-tree`. (Popover dismissal: AC-USAGE-09.) | `s-palette-empty`, `s-confirm-shell-child`, `c3-edit-project`, `s-invoker-tree` | interact | R6, R13, R14 | M1 |
| AC-KEY-08 | Enter saves the Edit modal; Enter in a dialog activates the focused button (`Cancel` by default). | `c3-edit-project`, `f3-confirm` | interact | R6, R13 | M2 |
| AC-KEY-09 | Withdrawn (scope review): `Ctrl+Shift+J` next attention. There is no jump-to-most-urgent chord (D29). | — | — | — | — |
| AC-KEY-10 | `Ctrl+Shift+]`/`[` (`worktree.next`, `worktree.prev`) select the next/previous worktree in visible tree order; both are rebindable under `[keys]` and also run from the palette. | `c3-main` | interact | PLAN §Keybindings | M2 |
| AC-KEY-11 | No focus steal: a tab created through the CLI without `--focus` changes neither the current worktree, the active tab nor keyboard focus and does not raise the window; keys typed during the event keep reaching the original terminal. | `s-cli-spawn` | interact | D44, PLAN §Attention and notifications | M3 |
| AC-KEY-12 | `focus_requested` (CLI `--focus`) and `app.activate` select the target and raise the window. | `s-focus-requested` | interact | D44, D9 | M3 |
| AC-KEY-13 | Status, title, cwd and git `upsert` events never move focus or selection. | `c3-main` | unit | D44, PLAN §Attention and notifications | M2 |
| AC-KEY-14 | Chords appear only on palette action rows and in tooltips: across all scenario text dumps, no other painted text matches a chord pattern. | all mockup scenarios except `f3-tray-toast` | text | R15, DD8 | M1 |
| AC-KEY-15 | `Ctrl+Shift+O` opens Go to session from any focus state. Split from AC-KEY-06. | `c3-main` | interact | D29, D30b, M3.U11 | M3 |

### A11Y · Accessibility

| ID | Statement | Scenario | Verify | Source | Milestone |
|---|---|---|---|---|---|
| AC-A11Y-01 | Every text token in `colors.text_tokens`, `colors.text_tokens_state` and `status.*.color` reaches `a11y.text_contrast_min` on every `a11y.text_backgrounds` colour (computed from the spec), and no text run uses `colors.faint`. | `c3-main` | a11y | D30a, R0 | M1 |
| AC-A11Y-02 | Status glyphs reach `a11y.status_contrast_min` on `colors.bg`; faint icons, focus outlines (`colors.muted`), the focused input hairline (`colors.fg`) and swatches reach `a11y.non_text_contrast_min` on their backgrounds. | `c3-main` | a11y | D27, D30a | M1 |
| AC-A11Y-03 | Measured contrast: the peak ink colour of each painted text run against its sampled background is ≥ `a11y.text_contrast_min` (scrim-dimmed and disconnected-dimmed content exempt). | `c3-main`, `f3-palette`, `c3-edit-project` | a11y | D30a | M5 |
| AC-A11Y-04 | Keyboard walk: Tab and list keys visit every interactive element (rail buttons, filter, attention and tree rows, agents rows, tabs, add, caption buttons, usage popover, palette rows, modal fields, grid cells, swatches, buttons, dialog buttons). Element-ID coverage: the set of focused ids recorded over `s-keyboard-walk` contains every id of the fixture's expected list (FIXTURES §7.2), and the Tab cycle visits the focus stops in the listed order. Each focused element shows exactly one `a11y.focus_ring_px` ring (rows and cells: inset `colors.muted` outline; inputs: `colors.fg` hairline; buttons: `colors.fg_strong` border). | `s-keyboard-walk` | interact | D30a, R3, R5, R13, DD2 | M5 |
| AC-A11Y-05 | Single focus treatment: no element ever shows a border plus an outline or an offset ring at the same time (ring pixels form one 1 px loop). | `s-keyboard-walk` | scan | DD2, DESIGN-NOTES §2 trope 11 | M5 |
| AC-A11Y-06 | Every mouse-clickable element maps to an action id or a focusable element, so everything is reachable by keyboard. | `c3-main`, `c3-edit-project`, `f3-palette` | unit | D30a | M5 |
| AC-A11Y-07 | Status never depends on colour alone: grayscale renders of the six status glyphs are pairwise distinct (ink-mask overlap < 80 %), and each glyph exposes its state name as tooltip and accessible name. | `s-all-statuses` | probe, a11y | D27, D30a | M3 |
| AC-A11Y-08 | Where GPUI exposes them (M0.S7), controls have accessible names: rail buttons, tabs, tree rows, palette rows, `modal.name` (`Name`), `modal.picker.hex` (`Hex colour`), `modal.glyph_search` (`Glyph name or codepoint`); dialogs expose title and body as name and description. | `c3-main`, `c3-edit-custom-color`, `f3-confirm` | a11y | D30a, c3:436-466, f3:318 | M5 |
| AC-A11Y-09 | Zoom has two levels, each one of `type.zoom.steps` and persisted in `ui.json`. Terminal zoom: `Ctrl+=`/`Ctrl++`, `Ctrl+-`, `Ctrl+0`, `Ctrl+wheel` over the terminal and the palette rows `copy.palette_zoom_row` change the cell size, clamp at 50 % and 300 %, and survive a restart. UI zoom: the palette rows `copy.palette_ui_zoom_row` scale the rail, panel and tab strip text and text rows (×1.5 at 150 %, widths unchanged, every pixel unchanged at 100 %), with no text outside its element bounds and no overlapping elements at factor 2.0 (`s-ui-zoom`). Each level changes independently of the other. | `s-ui-zoom`, `c3-main` | layout, interact | D30a, D29 exception (user, 2026-12-14), M1.U8 | M1 |
| AC-A11Y-10 | At each `a11y.scales` value the layout scales proportionally, no chrome text is clipped, and the cell grid and hairlines stay crisp. | `s-scale-125`, `s-scale-150`, `s-scale-200` | layout | D30a, M5.U2 | M5 |
| AC-A11Y-11 | Manual screen-reader pass (Narrator, Orca): focus a tab, a tree row, the palette and the confirmation dialog, and confirm each is announced by name and role, or record the GPUI limitation in the M0.S7 verdict. | `c3-main`, `f3-confirm` | manual | D30a, M0.S7, M5.U3 | M5 |

### STATE · Empty, stopped, disconnected and banner states

| ID | Statement | Scenario | Verify | Source | Milestone |
|---|---|---|---|---|---|
| AC-STATE-01 | First run: the rail shows environment buttons only (no usage, no badge); the panel shows the head, `Projects` with no count, one `colors.muted` line `copy.empty_projects` and one `colors.fg` text action `copy.empty_projects_action`; no filter, Attention or Agents; `tabs` holds only the caption buttons; `term` is `colors.bg`. | `f3-empty` | unit, probe | R16, f3:203-208, user 2026-12-14 | M1 |
| AC-STATE-02 | `Add project…` (click or Enter) opens the palette add-project path prompt; its tooltip has no chord. (Path completion: AC-STATE-24.) | `f3-empty` | interact | R16, PLAN §Palette, M1.U22 | M1 |
| AC-STATE-03 | No illustration, emoji or `Get started`: in f3-empty the panel below the action row and the whole terminal area are `colors.bg`. | `f3-empty` | scan | R16 | M1 |
| AC-STATE-04 | Golden: f3-empty matches its approved baseline. | `f3-empty` | golden | R16 | M1 |
| AC-STATE-05 | A selected worktree with no tabs (before M2: a selected project with no tabs; `mc-modpack` in `s-no-tabs`) shows `tabs.add` in the strip and one text action `New tab` (chord in its tooltip) in the work column; no illustration. | `s-no-tabs` | probe, unit | PLAN §States, R16 | M1 |
| AC-STATE-06 | Stopped WSL selected: `rail.env:wsl:Arch` has the `colors.fill_selected` square with `colors.faint` icon; the panel shows a `panel.notice:stopped` line `Arch is stopped` with action `Start Arch`; the action opens a palette confirmation, and no distro start is attempted before it. (Cached tree: AC-STATE-25.) | `s-wsl-stopped` | interact, probe | PLAN §States, D37, D42, M1.U17 | M1 |
| AC-STATE-07 | While an environment connects (≤ `limits.wsl_connect_timeout_s`), the panel shows `Starting Arch` with no animation. | `s-env-starting` | unit | M1.W3, D27 | M1 |
| AC-STATE-08 | Disconnected: terminal and panel content read base × (1 − `colors.disconnected_dim_opacity`), keystrokes are not sent, `term.banner:disconnected` shows `icons.disconnected` in `status.error.color` with `Core disconnected, reconnecting`, and the window title is `copy.window_title_reconnecting`. | `s-disconnected` | probe, interact | PLAN §States, M1.U15 | M1 |
| AC-STATE-09 | After `limits.disconnected_fallback_s` the banner becomes `term.banner:reconnect_failed`: `Core not running` with actions `Restart core` and `Open logs folder`. | `s-disconnected-30s` | unit | PLAN §States | M1 |
| AC-STATE-10 | On reconnect the banner and dimming disappear and the screen is fully resynced (mirror equals the fake daemon screen). | `s-disconnected` | interact | M1.U15 | M1 |
| AC-STATE-11 | Persistence degraded: the environment tooltip and `term.banner:degraded` say `Terminals in Ubuntu won't survive closing WSL windows`; only the banner glyph is coloured. | `s-degraded` | unit, probe | D7, PLAN §States | M1 |
| AC-STATE-12 | Core update pending (`welcome.build` ≠ app build): the app first sends exactly one guarded `core.restart {if_idle:true}`, whatever the live-terminal count. On `busy` it shows `term.banner:update` reading `copy.update_pending_title` with the action `copy.restart_core_action`: `Restart core (7 terminals keep running)` in `s-update-pending` and `Restart core (0 terminals keep running)` in `s-update-pending-work` (0 live terminals, 1 queued resume). Only an unguarded restart is forbidden before consent: no `core.restart {if_idle:false}` is sent until the action is activated, and activating it sends exactly one. On `ok` (`s-update-pending-idle`) no banner appears and no further restart request is sent. | `s-update-pending`, `s-update-pending-work`, `s-update-pending-idle` | unit, interact | D11, PLAN §Handshake, M5.D1 | M5 |
| AC-STATE-13 | A refused (unsupported protocol) core shows `term.banner:update` reading `copy.update_pending_title` (`Core update pending`) with the action `Restart core (ends 4 terminals)` (`copy.restart_core_ends_action`: the refusal lists no `pty_holder` feature, so the core owns its PTYs), the count taken from `refused.live_terminals`, and the environment stays listed (activation: AC-STATE-12, M5). A refusing core that lists `pty_holder` gets `copy.restart_core_action` instead. | `s-update-refused` | unit | M1 exit criteria, D11, PLAN §States, DECISIONS "PTY holder now" (pre-holder cores) | M1 |
| AC-STATE-14 | Safe mode: `term.banner:safe_mode` reads `Core crashed repeatedly` with action `Resume all`, which sends `core.resume_all`. | `s-safe-mode` | interact | D41, M3.U5 | M3 |
| AC-STATE-15 | Resume failed: `term.banner:resume_failed` reads `Could not resume` with actions `Start fresh` and `Close tab`. | `s-resume-failed` | unit | PLAN §States, M3.U5 | M3 |
| AC-STATE-16 | A tab whose process exits non-zero stays open with `Exited with code 1` (`t_zsh` in `s-exited-tab`) and actions `Restart` and `Close tab`; exit 0 closes the tab. | `s-exited-tab` | unit, interact | PLAN §Tab strip | M1 |
| AC-STATE-17 | Inbox ConPTY: the Windows environment tooltip includes `Status degraded (inbox ConPTY)` in `colors.muted`. | `s-conpty-degraded` | unit | D20, PLAN §States | M1 |
| AC-STATE-18 | Launcher job (native): when the native core reports `persistence:"degraded"` with the warning `outer_kill_job`, `term.banner:degraded` and the `rail.env:native` tooltip read `copy.outer_kill_job`; no painted text contains `Can't start a persistent core`. | `s-outer-kill-job` | unit | D10 (S5 P4), user 2026-12-14, PLAN §States | M1 |
| AC-STATE-19 | Withdrawn (scope review): the "no status" tooltip. | — | — | — | — |
| AC-STATE-20 | Banners span the work column directly under `tabs` on `colors.bg` with a `colors.line` bottom hairline; only the glyph is coloured, text is `type.roles.row`, and actions are text, not filled buttons. (Safe-mode banner: AC-STATE-22; update banner: AC-STATE-23.) | `s-disconnected`, `s-degraded`, `s-update-refused` | probe | R10, R17, D27 (derived) | M1 |
| AC-STATE-21 | A resumed command tab (`t_login_watch` in `s-resuming`) shows exactly one `colors.muted` line `copy.resumed_command_note` with the command `cargo watch -x test`. | `s-resuming` | unit | D41, PLAN §Persistence (command resume), M3.A8 | M3 |
| AC-STATE-22 | The safe-mode banner follows the AC-STATE-20 layout. Split from AC-STATE-20. | `s-safe-mode` | probe | R10, R17, D27, D41, M3.U5 | M3 |
| AC-STATE-23 | The update-pending banner (production pending-upgrade flow) follows the AC-STATE-20 layout. Split from AC-STATE-20. | `s-update-pending` | probe | R10, R17, D11, M5.D1 | M5 |
| AC-STATE-24 | The add-project path prompt completes paths through `fs.complete`: typing a prefix lists the fake daemon's completions as palette rows. The text goes to the daemon as typed: an empty field, a plain name such as `test` and `~/…` are asked for unchanged (the daemon resolves them at its home, whose folders the empty field lists), and Enter submits the text unchanged. Split from AC-STATE-02. | `f3-empty` | interact | PLAN §Palette, PLAN §Wire methods `fs.complete`, M2.U2 | M2 |
| AC-STATE-25 | A stopped environment's panel shows its cached tree (`pkgbuilds › main` in `s-wsl-stopped`) in `colors.muted` without git counters. Split from AC-STATE-06. | `s-wsl-stopped` | probe, unit | PLAN §States, D9, D42, M2.D2 | M2 |
| AC-STATE-26 | Reload config on focus: when the window gains focus and the mtime of `config.toml` differs from the last load, the app reloads it; with an unchanged mtime a focus event reloads nothing; the palette action `Reload config` (id `config.reload`) reloads regardless. A reload applies changed `[keys]` (the new chord reaches its action and the palette chord labels follow, AC-PAL-07) and `[environments] hidden` (AC-RAIL-22) without a restart; an unparsable file keeps the previous settings in force (derived). (Saves while the window has focus: AC-CONFIG-04.) | `s-config-reload` | interact, unit | PLAN §config, PLAN §Palette (`Reload config`), D29 | M1 |

### CONFIG · `config.toml` in the app

| ID | Statement | Scenario | Verify | Source | Milestone |
|---|---|---|---|---|---|
| AC-CONFIG-01 | A problem in `config.toml` shows as `term.banner:config`, laid out as AC-STATE-20: `config.toml, line 2: font_size must be a number, not "big". Using 13. +1 more` with the actions `Open config` and `Dismiss`. Problems are a file that does not parse or cannot be read, a wrong value, an unknown key or section, and a shortcut that is none, not allowed (D29), of an unknown action or wanted by two actions. The first in file order that was not dismissed is named. The banner goes once the file is right; dismissed, it returns only for a different problem, or for the same one after it was fixed in between. | `s-config-problem` | unit, probe, interact | User decisions 2026-12-22, D52 | M5 |
| AC-CONFIG-02 | A wrong value falls back alone, to the value in force before (at the app's start: the default), and every other key of the file applies. A key takes the values of `vm::config::keys`; a new key without an entry there fails a test. Only a file that does not parse keeps every setting. | `s-config-problem` | unit | User decisions 2026-12-22 | M5 |
| AC-CONFIG-03 | A file that cannot be used at the app's start: no connect sends `core.settings` (the cores keep their last ones) and start at login is left as it is; once fixed, all of it applies as if new. | `s-config-problem` | unit, interact | User decisions 2026-12-22, D9 | M5 |
| AC-CONFIG-04 | While a window is open, a save of `config.toml` applies without a focus change: written in place, in halves, by rename, or behind a symbolic link (also one that is pointed elsewhere). A file that is gone or empty is left for the next focus. No timer runs while the file rests, and tray-only nothing is watched. | `s-config-reload` | unit, interact | User decisions 2026-12-22, D15 | M5 |
| AC-CONFIG-05 | `[log] level` (`error`, `warn`, `info`, `debug`, `trace`) sets what `app.log` holds, at the start and on every reload; a valid `ZOOKEEPR_LOG` wins over it. `core.log` does not follow it. | `s-config-reload` | unit | User decisions 2026-12-22 | M5 |
| AC-CONFIG-06 | Golden: s-config-problem matches its approved baseline. | `s-config-problem` | golden | AC-CONFIG-01 | M5 |
| AC-CONFIG-07 | The settings page (`settings.page`) takes the terminal's place in the work column, below the tabs: opened by `rail.config` or `copy.action_open_settings` (id `settings.open`), closed by `Escape`, its close button or the gear, with focus back where it was opened from. It is not modal: the palette and the global chords work over it, and showing a tab, a worktree or an environment closes it. No terminal counts as visible while it is open. Every key of `config.toml` has one place on it, in sections with a plain name, one line of what it does, its default, and where it does not apply at once, to what it applies; a key without one fails a test. The links are `copy.settings_links`. | `s-rail-settings` | unit, layout, interact | User decisions 2026-12-22 | M5 |
| AC-CONFIG-08 | A control writes its own key into `config.toml` and applies at once like an edit by hand. Every other byte stays: comments, order, unknown keys, line endings, a byte order mark. An untouched template line `#key = value` becomes the key at its place; else the key goes below the others of its section, or a new section to the end. `Reset`, offered while the file's value is wrong or not the default, takes the key out or restores the template's line; a set and a reset leave the file as it was. | `s-rail-settings` | unit, interact | User decisions 2026-12-22, D52 | M5 |
| AC-CONFIG-09 | Before a write the file is read again and right before it lands compared again: an edit from outside is never lost. The write is atomic, goes to the file behind a symbolic link and keeps its permissions. When it fails (a read-only file, a form of TOML the page does not change), the row says `Not saved:` with the reason and shows the value still in force. | `s-rail-settings` | unit, interact | User decisions 2026-12-22 | M5 |
| AC-CONFIG-10 | A file that does not parse is never written: the page names the mistake with its line (`settings.broken`, in the place of the banner), and only its links and close button can be used until the file is right. | `s-settings-broken` | unit, interact | User decisions 2026-12-22 | M5 |
| AC-CONFIG-11 | A number or a path is typed in its field: Enter saves, `Escape` leaves it as it was, leaving the field saves a right value and drops a wrong one. Enter on a wrong one keeps the field open and says the range. Memory is typed in MiB, a shell's empty path is `Automatic`, and a path longer than its field is cut in the middle, its accessible name is not. Hidden environments are a switch for each distro found and for each id the list still names. | `s-rail-settings` | unit, interact | User decisions 2026-12-22 | M5 |
| AC-CONFIG-12 | Shortcuts: choosing an action's shortcut waits for the new keys (`copy.settings_recording`); no action runs, `Escape` or leaving it cancels. A chord D29 does not allow says why; one that another action has names that action; neither is saved. The chord is written as its key on a US keyboard, whatever the layout types. `None` unbinds, `Reset` goes back, unless another action has the default by now. | `s-rail-settings` | unit, interact | User decisions 2026-12-22, D29 | M5 |
| AC-CONFIG-13 | `Tab` visits every control of the page in reading order; ↑/↓ move by row, ←/→ within one, `Home`/`End` to the first and last; the focused row scrolls into view, in the smallest window too, where the controls go below the names. A control that goes away (a pressed `Reset`) leaves the focus on its row. Every control has a role and a name of its own. | `s-settings-small` | interact, a11y | User decisions 2026-12-22, D30a | M5 |
| AC-CONFIG-14 | Goldens: s-settings, s-settings-small, s-settings-broken, s-settings-record match their approved baselines. | `s-settings`, `s-settings-small`, `s-settings-broken`, `s-settings-record` | golden | AC-CONFIG-07 | M5 |

### PERF · UI idle and animation cost

| ID | Statement | Scenario | Verify | Source | Milestone |
|---|---|---|---|---|---|
| AC-PERF-01 | Idle: with no output and the window unfocused or hidden, the app has 0 armed timers and 0 requested animation frames (`limits.idle_app_timers`). A visible working glyph's GPU rotation (AC-PERF-03) only re-presents the drawn frame and requests none. | `s-unfocused`, `s-minimized` | perf | D15, D25, PLAN §Performance budgets | M1 |
| AC-PERF-02 | Hidden, minimized or tray-only windows request no spinner frames even while agents are working: there the working glyph is static (no animated sprite). | `s-minimized`, `s-tray-only` | perf | D27, PLAN §Performance budgets | M3 |
| AC-PERF-03 | A visible working agent in a shown window, focused or not, is presented at most `motion.spinner_fps` times a second (≤ `motion.max_animation_fps`) while nothing else changes, without an app timer or a view redraw. With no working glyph on screen the frame has no animated sprite and nothing is presented for the spinner. | `c3-main` | perf | D27, PLAN §Performance budgets | M3 |
| AC-PERF-04 | No spinner timer exists, focused or not: the working glyph turns on the GPU (AC-PERF-03), also in an unfocused window (DECISIONS 2026-12-17); with no working agent or reduced motion nothing turns. | `f3-empty`, `s-unfocused`, `s-reduced-motion` | perf | D27, PLAN §Performance budgets | M3 |
| AC-PERF-05 | Idle wakeups. Harness part (short, deterministic): in `s-unfocused`, after `run_until_parked()`, advancing 180 s of fake time causes 0 renders, 0 `AppTimers` fires and 0 app-initiated transport writes. Real part (`bench`, release `just perf`, recorded as AC-BUD-02): observed app wakeups while idle are ≤ `limits.idle_app_wakeups_per_s` on P1 and P2 over 3 × 60 s windows. | `s-unfocused` | perf, bench | D25, PLAN §Performance budgets | M1 |
| AC-PERF-06 | First frame p95 < `limits.first_frame_ms_p95_warm` warm and < `limits.first_frame_ms_cold` cold, measured on release builds from the trace log (release `just perf`, recorded as AC-BUD-04). The harness counterpart is AC-TOK-16. | `s-first-frame` | bench | D25, PLAN §Performance budgets | M1 |
| AC-PERF-07 | App private memory (`RssAnon` on Linux, `PrivateUsage` on Windows, not total RSS) ≤ `limits.rss_tray_only_mb` tray-only after settling and ≤ `limits.rss_one_terminal_mb` with one visible terminal (release `just perf`, recorded as AC-BUD-05 and AC-BUD-06). | `s-tray-only`, `c3-main` | bench | D12, D25, PLAN §Performance budgets | M1 |
| AC-PERF-08 | Moving the pointer within one row causes no repaint; crossing into another row causes exactly one. | `s-hover-row` | perf | D5 (derived), R2 | M2 |
| AC-PERF-09 | While a visible tab receives the 100 MB flood the UI keeps ≥ `limits.ui_fps_during_flood` fps, and during auto-resume of 6 agents no UI frame exceeds `limits.resume_max_frame_ms` (release `just perf`, recorded as AC-BUD-12 and AC-BUD-17). | `c3-main` | bench | PLAN §Performance budgets | M5 |
| AC-PERF-10 | Full 200×60 redraw sustains ≥ `limits.software_redraw_fps_p5` fps (p5) on WARP and llvmpipe, on the `s-gate-grid` window, which holds all 60 rows of `metrics.terminal.cell_height` px (release `just perf`, recorded as AC-BUD-15). | `s-gate-grid` | bench | D25, M0.S3 | M1 |
| AC-PERF-11 | The UI suite runs each test within `limits.max_test_ms` and the whole suite within `limits.suite_budget_s`. `bench` checks (AC-PERF-05 real part, AC-PERF-06, AC-PERF-07, AC-PERF-09, AC-PERF-10, the secondary checks of AC-TOK-16 and AC-TRAY-01) are `#[ignore]` in the suite and do not count. | all mockup scenarios except `f3-tray-toast` | perf | ROADMAP Conventions (test rule) | M1 |
| AC-PERF-12 | Hidden tabs hold no paint resources: a hidden tab keeps no shaped grid rows, and once hidden for more than 10 s (fake clock) it frees its render state while its mirror keeps parsing. Shown again, it paints the screen it showed before it was hidden, with its scrollback intact; a show within the 10 s keeps the render state. The attach budget is unchanged (visible tab plus an LRU of `limits.lru_attached_tabs`). | `c3-main` | perf | D8, OA-D16, M5.T1 | M5 |

### COPY · Copy

| ID | Statement | Scenario | Verify | Source | Milestone |
|---|---|---|---|---|---|
| AC-COPY-01 | Sentence case: every chrome string in every scenario text dump starts with a capital letter or a `copy.proper_nouns` entry, and later words are lowercase unless they are proper nouns, user data, branches or paths. | all mockup scenarios except `f3-tray-toast` | text | R17, R9, DD6 | M1 |
| AC-COPY-02 | No uppercase micro-labels: no chrome run of two or more letters is all caps, except acronyms in `copy.proper_nouns`. | all mockup scenarios except `f3-tray-toast` | text | R9, DD6, DESIGN-NOTES §2 trope 4 | M1 |
| AC-COPY-03 | Action titles and button labels start with an imperative verb (for example Close, Open, New, Create, Edit, Rename, Move, Remove, Next, Previous, Add, Go to, Reload, Restart, Resume, Start, Quit, Save, Cancel, Choose, Hide, Show, Reset, Install, Update, Manage); headers are nouns. `Manage agent skills` conforms. Choice rows of the form `<Setting>: <value>`, built from a `[copy]` row template (`copy.palette_zoom_row`, `copy.palette_ui_zoom_row`, `copy.palette_environment_row`), are values to pick, not actions, and are exempt (Main, 2026-12-15). | `s-palette-empty`, `s-confirm-shell-child`, `f3-palette`, `f3-confirm`, `c3-edit-project` | text | R17 | M1 |
| AC-COPY-04 | An ellipsis appears only on actions that open another prompt (`New worktree…`, `Rename worktree…`, `Rename tab…`, `Add project…`, `Custom…`, `Choose image…`, `Create branch … from…`); placeholders, headers, status labels and tooltips never end in `…`. | all mockup scenarios except `f3-tray-toast` | text | R17, DESIGN-NOTES §2 trope 15 | M1 |
| AC-COPY-05 | No painted text contains `!` (except the blocked status glyph) or `please`. | all mockup scenarios except `f3-tray-toast` | text | R17 | M1 |
| AC-COPY-06 | No painted text contains any `copy.forbidden_phrases` entry (helper text, key legends, match counts, `clean`, `auto`, design explanations). | all mockup scenarios except `f3-tray-toast` | text | R15, R16, R17, DD10, DD14, DESIGN-NOTES §2 tropes 8, 9, 18 | M1 |
| AC-COPY-07 | Fixture realism, checked on exact fields: (a) no painted text and no fixture string field contains `copy.realism_forbidden` (`example.com`, `alex`, `lorem`, `foo@`, `user@`); (b) every account field (`usage.account`) and every painted account equals an entry of `copy.fixture_accounts`; (c) in `base-c3`, `base-f3` and every scenario delta except `s-usage-thresholds` (a boundary fixture), no `used_pct`, no git `ahead`/`behind` count and no displayed minute age (`Nm`) of 10 or more is a multiple of 10 (FIXTURES §2, §4, §7). | all mockup scenarios except `f3-tray-toast` | unit, text | R17, DD15, DESIGN-NOTES §2 trope 14 | M1 |
| AC-COPY-08 | Placeholders are exactly `copy.panel_filter_placeholder` and `copy.branch_placeholder`, each at most `limits.placeholder_max_chars` characters, with no chord inside any field. (Session and prompt placeholders: AC-COPY-14.) | `c3-main`, `f3-new-worktree` | text | R5, R15 | M2 |
| AC-COPY-09 | Relative times from the fixed clock render as `2m`, `11m`, `4m`, `38m`, `2h` (`c3-main` agents), `2m`, `6m`, `25m`, `1d` (`f3-go-to-session`) and `5d`, `2d`, `1w` (`f3-reuse`). (`3m ago`: AC-COPY-13.) | `c3-main`, `f3-go-to-session`, `f3-reuse` | text | R0, R12 | M3 |
| AC-COPY-10 | Every `[copy]` string bound to a scenario appears exactly (character for character) in that scenario's text dump. | all mockup scenarios except `f3-tray-toast` | text | R17 | M1 |
| AC-COPY-11 | No product surface shows specification or demo content (captions, glyph-frame strips, `Working indicator frames`); every scenario is one state per full `metrics.window.width`×`height` frame. | all mockup scenarios except `f3-tray-toast` | golden | R18, DD17, DESIGN-NOTES §2 tropes 6, 9 | M1 |
| AC-COPY-12 | Normal state is unmarked: idle shell tabs, clean worktrees and groups paint no badge, tag or status text. | `c3-main` | text | DD10, R8, R7 | M2 |
| AC-COPY-13 | The usage popover's last-update text from the fixed clock reads `3m ago`. Split from AC-COPY-09. | `c3-usage` | text | R12, D51, M4.U6 | M4 |
| AC-COPY-14 | The Go to session placeholder is exactly `copy.palette_session_placeholder`, at most `limits.placeholder_max_chars` characters, with no chord inside the field. Split from AC-COPY-08. | `f3-go-to-session` | text | R5, R15, M3.U11 | M3 |

## Conflicts and gaps

Main or the user should confirm the open entries. Each criterion uses the value named here; `ui-spec.toml` marks the same open entries `CONFLICT` or `PROPOSED`. Entries the user decided are listed under [Resolved by the user](#resolved-by-the-user-2026-12-14) (DECISIONS §User decisions 2026-12-14).

### Source conflicts (chosen value first)

| Topic | Chosen | Other source |
|---|---|---|
| Panel width | Decided (D26 [user]): resizable by dragging its edge, default `metrics.panel.width` = 220, clamped to `width_min` 180 / `width_max` 400, persisted in `ui.json` (AC-PANEL-32, AC-PANEL-33) | layout-c3 draws 264 (c3:55), inside the range. Goldens of c3 scenarios use the 220 default and will differ from the PNGs in panel width; branch truncation in `w_login` may appear at 220. |
| Rail width | 44 px plus a 1 px hairline (D26; c3:40 `45px` border-box) | f3:23 draws 44 including the hairline. |
| Ubuntu icon | `f31b` for Ubuntu, `f17c` for other distros | c3:300 uses `f17c` for Ubuntu; f3:160 uses `f31b`. |
| Filter icon | `eaf1` (c3:317) | f3:177 uses the search glyph `ea6d`. |
| Minor chrome values | c3: section count weight 500, panel head `fg_strong`, rail top padding 4, badge inset 2/1 | f3: 400, `fg`, 8, 0/0. |
| Static spinner angle | `motion.spinner_static_deg` = 0 (c3:35-37) | f3:14 leaves 45°. |

### Resolved by the user (2026-12-14)

Moved out of the table above; PLAN, ROADMAP and `ui-spec.toml` now carry the decided value (DECISIONS §User decisions 2026-12-14 has the research behind each).

| Topic | Decision | Criteria |
|---|---|---|
| Terminal line height | The font's natural line height, as Ghostty and Herdr: round(ascent − descent + line gap) = `metrics.terminal.cell_height` 17 px (cell 8 × 17, baseline 13) for JetBrains Mono at 13 px; `[terminal] line_height` (default 1.0, 0.8–2.0) and `[terminal] font_size` (13) are configurable. The mockups' 18 px lines are reference only; goldens come from the app. | AC-TYPE-10, AC-PERF-10 |
| Curated icon count | 48 entries as drawn (c3:245-256); D31 now says 48. | AC-MODAL-06 |
| Agents order | Stable environment → project → worktree → tab order (M3.U1); c3:234's order is superseded. | AC-PANEL-24 |
| Header metric | R9 kept after comparing Zed, VS Code, Linear, Orca and Herdr: sentence case, Geist 12/500, `muted`, 24 px rows. PLAN §Theme tokens says the same. | AC-PANEL-14, AC-PANEL-15 |
| Empty state | f3-empty and R16: `No projects added.` + `Add project…` in the panel, black work column; PLAN §States now says the same. | AC-STATE-01 – AC-STATE-04 |
| Attention badge | Plain number in the state colour (`1`, `9+`); PLAN §Attention and M3.U3 no longer say `!n`. | AC-RAIL-06, AC-RAIL-07 |
| Faint text | `faint` is for icons only. Programs not on PATH are hidden from the chooser (no faint entry); the ConPTY note is `muted`, and PLAN §States now says so. | AC-TABS-21, AC-STATE-17, AC-A11Y-01 |
| New-worktree steps | No program or prompt step: a new worktree opens one shell tab. `f3-new-worktree-agent` is superseded; agents start by quick launch from the tab strip (`Ctrl+Shift+1` … `5`, the `+` chooser). | AC-WT-05, AC-WT-06, AC-TABS-21, AC-TABS-25 (AC-WT-12 withdrawn) |
| Harness order | Shell, Claude Code, Codex, omp, Pi (`copy.harness_names`), the only order left now that the program step is gone. | AC-TABS-21 |
| Unseen error | Counts as blocked (D39) and draws `status.error.glyph` in `status.error.color`; PLAN §Agents names the colour. | AC-STAT-09, AC-PANEL-20 |
| Panel sections | `limits.projects_min_visible_rows` = 3 approved; resizable splitters between Attention, Projects and Agents (new). | AC-PANEL-28, AC-PANEL-42, AC-PANEL-43 |

### State copy normalized to R15 and R17

PLAN §States wording uses lowercase starts, key legends and the deleted `crit` token. The STATE criteria use this normalized copy, which the user approved (2026-12-14).

| PLAN | Normalized |
|---|---|
| `⚠ core disconnected — reconnecting` (`crit`) | `Core disconnected, reconnecting` with `icons.disconnected` in `status.error.color` |
| `core not running · Enter: restart · see logs` | `Core not running` + actions `Restart core`, `Open logs folder` |
| `Ubuntu is stopped · Enter to start` | `<distro> is stopped` + action `Start <distro>` |
| `starting WSL…` | `Starting <distro>` (no ellipsis on a status label) |
| `⚠ terminals in Ubuntu won't survive closing WSL windows (no keepalive: interop unavailable)` | `Terminals in Ubuntu won't survive closing WSL windows` (reason in the tooltip) |
| `core crashed repeatedly — Resume all` | `Core crashed repeatedly` + action `Resume all` |
| `could not resume — Enter: start fresh · Ctrl+Shift+W: close` | `Could not resume` + actions `Start fresh`, `Close tab` |
| `[exited N] · Enter restart · Ctrl+Shift+W close` | `Exited with code N` + actions `Restart`, `Close tab` |
| `status degraded (inbox ConPTY)` | `Status degraded (inbox ConPTY)` |
| `⚠ terminals won't survive closing <launcher>` (launcher job; the "can't start a persistent core" banner no longer exists, S5 P4) | `copy.outer_kill_job`: `Closing the program that started zookeepr interrupts your terminals. They resume on the next start.` (user, 2026-12-14) |
| `core update pending` | `Core update pending` |
| `Restart core (N terminals keep running)` | D11 wording, amended 2026-12-19 ("PTY holder now"): terminals keep running across a restart |
| `Restart core (ends N terminals)` | `copy.restart_core_ends_action` ("PTY holder now", pre-holder cores, 2026-12-19): a core without `pty_holder` ends its terminals on restart |

### Gaps without a mockup

These have criteria for tokens, rules and copy, but no golden until the user approves a render: banners (disconnected, degraded, launcher job, update, safe mode, resume failed), the stopped and starting environment notices, tooltip surfaces, hover row actions, the new-tab chooser and quick launch, the panel section splitters, the add-project path prompt, exited-tab line, attention `+N`, agents `+n idle`, Go to project, Edit group, the worktree without tabs, the Linux SSD titlebar, the panel resize handle, and toast copy for done and error (only the blocked toast is drawn; the done and error titles in `[copy]` are accepted defaults). The Agent skills page (`s4-skills`, `s4-skills-installed`) has scenario stubs and criteria; its mockup `docs/mockups/skills-page.html` is in progress, so its goldens stay advisory until the mockup is final and the baselines are approved.

### Proposed and derived values

- `metrics.window.short_height` (480): M3.U2 and PLAN name the behaviour, not the number. (`limits.projects_min_visible_rows` = 3 was approved by the user, 2026-12-14.)
- `status.rollup_priority` for worktree glyph roll-ups (M3.U3 gives no order).
- `copy.modal_edit_group` (`Edit group`), by symmetry with `Edit project`.
- Intermediate ICO and hicolor sizes in `metrics.logo`.
- Test tolerances in `[limits]` (shared with TEST-PLAN.md).
- Behaviours marked "derived": `Escape` in the filter, `⋯` row action, focused grid-cell outline, scrim click cancels, usage button presence, banner layout, descendants of a matching project, collapsed-project count.
- The chrome Tab cycle order of `s-keyboard-walk` (rail → panel → tab strip → caption buttons, one stop per list with arrows inside) and roving focus in the tab strip: derived from R3 and D30a (no source orders the regions); accepted as the default in the scope review.
- Accepted defaults (scope review, 2026-12-14; formerly PROPOSED): `copy.palette_command_placeholder` (`Type a command`), `limits.placeholder_max_chars` (24), `copy.resumed_command_note`, `copy.toast_title_error` and `copy.toast_title_done`, and the derived chrome Tab cycle order below. The bell toast title is cut with BEL attention.
- Accepted defaults (user, 2026-12-14; formerly PROPOSED): `copy.confirm_title_running` (`Close a running program?`), `copy.confirm_title_blocked` (`Close a blocked agent?`), the quit-and-stop dialog `copy.confirm_title_quit_stop`, `copy.confirm_body_quit_stop` and `copy.confirm_action_quit_stop`, `copy.tooltip_settings` (`Settings`: the rail button opens the settings palette, so the mockup tooltip `Open config` no longer fits) and `copy.rail_badge_overflow` (`9+`).
- Still PROPOSED: `copy.action_reset_panel_width`, `copy.action_reset_panel_sections` (`Reset panel sections`), `copy.quick_launch_actions` (`New Claude Code tab` …, Orca's wording), `copy.realism_forbidden`, `metrics.panel.resize_hit` (also the splitter band) and `copy.palette_rename_tab_path` (`Rename tab ›`, by symmetry with `New worktree ›`).
- Upgrade banner title: `copy.update_pending_title` (`Core update pending`) is shown with `copy.restart_core_action` (or `copy.restart_core_ends_action` for a core without `pty_holder`) for both the pending and the refused (mismatch) state, as PLAN §States lists one banner for both.
- Overlay positions are the mockup's fixed tops (`metrics.modal.top` 160, `metrics.dialog.top` 248, `metrics.palette.top` 64), horizontally centred; nothing states vertical centring.

## Coverage

### Mockup PNG → AC IDs

Criteria whose scenario is "all mockup scenarios" count for every PNG except `f3-tray-toast`; each runs on a PNG's scenario from that scenario's availability. The `s4-*` PNGs do not exist yet (mockup in progress).

| PNG | Golden | Probe / scan / layout | Other |
|---|---|---|---|
| `c3-main.png` | AC-PANEL-30, AC-COPY-11 | AC-TOK-01, AC-TOK-02, AC-TOK-03, AC-TOK-04, AC-TOK-05, AC-TOK-06, AC-TOK-10, AC-TOK-11, AC-TYPE-05, AC-TYPE-06, AC-TYPE-09, AC-TYPE-10, AC-TYPE-12, AC-RAIL-01, AC-RAIL-02, AC-RAIL-03, AC-RAIL-04, AC-RAIL-05, AC-RAIL-06, AC-RAIL-08, AC-PANEL-01, AC-PANEL-02, AC-PANEL-03, AC-PANEL-14, AC-PANEL-15, AC-PANEL-16, AC-PANEL-17, AC-PANEL-19, AC-PANEL-24, AC-TREE-01, AC-TREE-02, AC-TREE-04, AC-TREE-05, AC-TREE-06, AC-TREE-07, AC-TREE-08, AC-TREE-10, AC-TREE-14, AC-TABS-01, AC-TABS-02, AC-TABS-03, AC-TABS-04, AC-TABS-05, AC-TABS-06, AC-TABS-07, AC-TABS-12, AC-TERM-01, AC-TERM-02, AC-TERM-04, AC-TERM-05, AC-STAT-03, AC-STAT-06, AC-A11Y-09 | AC-TOK-12, AC-TYPE-01, AC-TYPE-02, AC-TYPE-03, AC-TYPE-04, AC-RAIL-07, AC-RAIL-09, AC-RAIL-13, AC-RAIL-14, AC-RAIL-15, AC-RAIL-17, AC-RAIL-18, AC-RAIL-19, AC-RAIL-20, AC-PANEL-06, AC-PANEL-22, AC-PANEL-27, AC-TREE-03, AC-TREE-18, AC-TREE-22, AC-TABS-09, AC-TABS-13, AC-TABS-14, AC-TABS-15, AC-TABS-16, AC-TERM-03, AC-TERM-08, AC-TERM-09, AC-TERM-10, AC-TERM-11, AC-STAT-05, AC-STAT-13, AC-STAT-14, AC-USAGE-11, AC-MODAL-30, AC-TRAY-23, AC-KEY-01, AC-KEY-02, AC-KEY-03, AC-KEY-04, AC-KEY-05, AC-KEY-06, AC-KEY-10, AC-KEY-13, AC-KEY-14, AC-KEY-15, AC-A11Y-01, AC-A11Y-02, AC-A11Y-03, AC-A11Y-06, AC-A11Y-08, AC-A11Y-11, AC-PERF-03, AC-PERF-07, AC-PERF-09, AC-PERF-11, AC-COPY-01, AC-COPY-02, AC-COPY-04, AC-COPY-05, AC-COPY-06, AC-COPY-07, AC-COPY-08, AC-COPY-09, AC-COPY-10, AC-COPY-12, AC-TABS-24, AC-TREE-24 |
| `c3-filter.png` | AC-PANEL-31, AC-COPY-11 | AC-TOK-01, AC-TOK-02, AC-TOK-04, AC-TOK-10, AC-PANEL-04, AC-PANEL-07, AC-PANEL-08, AC-PANEL-09 | AC-TYPE-01, AC-TYPE-02, AC-TYPE-03, AC-PANEL-10, AC-PANEL-11, AC-PANEL-13, AC-KEY-14, AC-PERF-11, AC-COPY-01, AC-COPY-02, AC-COPY-04, AC-COPY-05, AC-COPY-06, AC-COPY-07, AC-COPY-10 |
| `c3-usage.png` | AC-USAGE-13, AC-COPY-11 | AC-TOK-01, AC-TOK-02, AC-TOK-03, AC-TOK-04, AC-TOK-06, AC-TOK-08, AC-TOK-09, AC-TOK-10, AC-TOK-11, AC-TYPE-14, AC-TYPE-15, AC-RAIL-12, AC-STAT-12, AC-STAT-15, AC-USAGE-01, AC-USAGE-02, AC-USAGE-03, AC-USAGE-04, AC-USAGE-05 | AC-TYPE-01, AC-TYPE-02, AC-TYPE-03, AC-TYPE-04, AC-USAGE-06, AC-USAGE-07, AC-USAGE-09, AC-KEY-14, AC-PERF-11, AC-COPY-01, AC-COPY-02, AC-COPY-04, AC-COPY-05, AC-COPY-06, AC-COPY-07, AC-COPY-10, AC-COPY-13 |
| `c3-collapsed.png` | AC-TABS-19, AC-COPY-11 | AC-TOK-01, AC-TOK-02, AC-TOK-04, AC-TOK-10, AC-RAIL-16, AC-RAIL-21, AC-TABS-17 | AC-TYPE-01, AC-TYPE-02, AC-TYPE-03, AC-PANEL-29, AC-KEY-14, AC-PERF-11, AC-COPY-01, AC-COPY-02, AC-COPY-04, AC-COPY-05, AC-COPY-06, AC-COPY-07, AC-COPY-10 |
| `c3-keyboard.png` | AC-TREE-23, AC-COPY-11 | AC-TOK-01, AC-TOK-02, AC-TOK-04, AC-TOK-10, AC-TREE-13 | AC-TYPE-01, AC-TYPE-02, AC-TYPE-03, AC-KEY-05, AC-KEY-14, AC-PERF-11, AC-COPY-01, AC-COPY-02, AC-COPY-04, AC-COPY-05, AC-COPY-06, AC-COPY-07, AC-COPY-10 |
| `c3-rename.png` | AC-MODAL-36, AC-COPY-11 | AC-TOK-01, AC-TOK-02, AC-TOK-04, AC-TOK-10, AC-MODAL-22, AC-MODAL-23 | AC-TYPE-01, AC-TYPE-02, AC-TYPE-03, AC-MODAL-25, AC-KEY-14, AC-PERF-11, AC-COPY-01, AC-COPY-02, AC-COPY-04, AC-COPY-05, AC-COPY-06, AC-COPY-07, AC-COPY-10 |
| `c3-edit-project.png` | AC-MODAL-32, AC-COPY-11 | AC-TOK-01, AC-TOK-02, AC-TOK-03, AC-TOK-04, AC-TOK-08, AC-TOK-09, AC-TOK-10, AC-TOK-11, AC-TOK-15, AC-TYPE-06, AC-TYPE-09, AC-MODAL-01, AC-MODAL-02, AC-MODAL-03, AC-MODAL-04, AC-MODAL-05, AC-MODAL-06, AC-MODAL-07, AC-MODAL-08, AC-MODAL-12 | AC-TOK-12, AC-TYPE-01, AC-TYPE-02, AC-TYPE-03, AC-MODAL-09, AC-MODAL-10, AC-MODAL-29, AC-KEY-07, AC-KEY-08, AC-KEY-14, AC-A11Y-03, AC-A11Y-06, AC-PERF-11, AC-COPY-01, AC-COPY-02, AC-COPY-03, AC-COPY-04, AC-COPY-05, AC-COPY-06, AC-COPY-07, AC-COPY-10 |
| `c3-edit-worktree.png` | AC-MODAL-35, AC-COPY-11 | AC-TOK-01, AC-TOK-02, AC-TOK-04, AC-TOK-10, AC-TOK-14, AC-MODAL-20 | AC-TYPE-01, AC-TYPE-02, AC-TYPE-03, AC-MODAL-10, AC-MODAL-25, AC-KEY-14, AC-PERF-11, AC-COPY-01, AC-COPY-02, AC-COPY-04, AC-COPY-05, AC-COPY-06, AC-COPY-07, AC-COPY-10 |
| `c3-edit-custom-icon.png` | AC-MODAL-33, AC-COPY-11 | AC-TOK-01, AC-TOK-02, AC-TOK-04, AC-TOK-10, AC-PANEL-09, AC-MODAL-13 | AC-TYPE-01, AC-TYPE-02, AC-TYPE-03, AC-MODAL-14, AC-MODAL-15, AC-KEY-14, AC-PERF-11, AC-COPY-01, AC-COPY-02, AC-COPY-04, AC-COPY-05, AC-COPY-06, AC-COPY-07, AC-COPY-10 |
| `c3-edit-custom-color.png` | AC-MODAL-34, AC-COPY-11 | AC-TOK-01, AC-TOK-02, AC-TOK-04, AC-TOK-10, AC-MODAL-17, AC-MODAL-19 | AC-TYPE-01, AC-TYPE-02, AC-TYPE-03, AC-MODAL-18, AC-KEY-14, AC-A11Y-08, AC-PERF-11, AC-COPY-01, AC-COPY-02, AC-COPY-04, AC-COPY-05, AC-COPY-06, AC-COPY-07, AC-COPY-10 |
| `f3-palette.png` | AC-PAL-22, AC-COPY-11 | AC-TOK-01, AC-TOK-02, AC-TOK-03, AC-TOK-04, AC-TOK-08, AC-TOK-09, AC-TOK-10, AC-TOK-15, AC-TYPE-06, AC-TYPE-12, AC-PANEL-09, AC-STAT-06, AC-PAL-01, AC-PAL-02, AC-PAL-04, AC-PAL-05, AC-PAL-06 | AC-TOK-12, AC-TYPE-01, AC-TYPE-02, AC-TYPE-03, AC-PAL-07, AC-PAL-08, AC-PAL-09, AC-PAL-11, AC-KEY-05, AC-KEY-14, AC-A11Y-03, AC-A11Y-06, AC-PERF-11, AC-COPY-01, AC-COPY-02, AC-COPY-03, AC-COPY-04, AC-COPY-05, AC-COPY-06, AC-COPY-07, AC-COPY-10 |
| `f3-new-worktree.png` | AC-WT-11, AC-COPY-11 | AC-TOK-01, AC-TOK-02, AC-TOK-04, AC-TOK-10, AC-PANEL-09, AC-PAL-03, AC-PAL-14, AC-WT-03 | AC-TYPE-01, AC-TYPE-02, AC-TYPE-03, AC-TYPE-04, AC-WT-01, AC-WT-02, AC-WT-04, AC-WT-09, AC-WT-10, AC-KEY-14, AC-PERF-11, AC-COPY-01, AC-COPY-02, AC-COPY-04, AC-COPY-05, AC-COPY-06, AC-COPY-07, AC-COPY-08, AC-COPY-10 |
| `f3-new-worktree-agent.png` (superseded, user 2026-12-14) | — | — | — (the flow is covered by `s-new-worktree-shell`: AC-WT-05, AC-WT-06) |
| `f3-reuse.png` | AC-WT-13, AC-COPY-11 | AC-TOK-01, AC-TOK-02, AC-TOK-04, AC-TOK-10, AC-PANEL-09, AC-WT-03 | AC-TYPE-01, AC-TYPE-02, AC-TYPE-03, AC-WT-04, AC-WT-08, AC-WT-10, AC-KEY-14, AC-PERF-11, AC-COPY-01, AC-COPY-02, AC-COPY-04, AC-COPY-05, AC-COPY-06, AC-COPY-07, AC-COPY-09, AC-COPY-10 |
| `f3-go-to-session.png` | AC-PAL-23, AC-COPY-11 | AC-TOK-01, AC-TOK-02, AC-TOK-04, AC-TOK-10, AC-PANEL-09, AC-STAT-02, AC-STAT-03, AC-PAL-05, AC-PAL-15, AC-PAL-17, AC-PAL-25 | AC-TYPE-01, AC-TYPE-02, AC-TYPE-03, AC-TYPE-04, AC-PAL-16, AC-PAL-18, AC-PAL-24, AC-KEY-14, AC-PERF-11, AC-COPY-01, AC-COPY-02, AC-COPY-04, AC-COPY-05, AC-COPY-06, AC-COPY-07, AC-COPY-09, AC-COPY-10, AC-COPY-14 |
| `f3-confirm.png` | AC-MODAL-37, AC-COPY-11 | AC-TOK-01, AC-TOK-02, AC-TOK-03, AC-TOK-04, AC-TOK-08, AC-TOK-09, AC-TOK-10, AC-TOK-11, AC-TOK-15, AC-TYPE-06, AC-STAT-06, AC-MODAL-26, AC-MODAL-27, AC-MODAL-28 | AC-TYPE-01, AC-TYPE-02, AC-TYPE-03, AC-TABS-20, AC-MODAL-29, AC-MODAL-31, AC-KEY-08, AC-KEY-14, AC-A11Y-08, AC-A11Y-11, AC-PERF-11, AC-COPY-01, AC-COPY-02, AC-COPY-03, AC-COPY-04, AC-COPY-05, AC-COPY-06, AC-COPY-07, AC-COPY-10 |
| `f3-empty.png` | AC-STATE-04, AC-COPY-11 | AC-TOK-01, AC-TOK-02, AC-TOK-04, AC-TOK-10, AC-STATE-01, AC-STATE-03 | AC-TYPE-01, AC-TYPE-02, AC-TYPE-03, AC-RAIL-10, AC-KEY-14, AC-STATE-02, AC-STATE-24, AC-PERF-04, AC-PERF-11, AC-COPY-01, AC-COPY-02, AC-COPY-04, AC-COPY-05, AC-COPY-06, AC-COPY-07, AC-COPY-10 |
| `s4-skills.png` (in progress) | AC-PANEL-40, AC-COPY-11 | AC-TOK-01, AC-TOK-02, AC-TOK-10, AC-PANEL-35 | AC-TYPE-01, AC-TYPE-02, AC-TYPE-03, AC-PANEL-34, AC-PANEL-36, AC-PANEL-37, AC-PANEL-38, AC-PANEL-39, AC-KEY-14, AC-PERF-11, AC-COPY-01, AC-COPY-02, AC-COPY-04, AC-COPY-05, AC-COPY-06, AC-COPY-07, AC-COPY-10 |
| `s4-skills-installed.png` (in progress) | AC-PANEL-41, AC-COPY-11 | AC-TOK-01, AC-TOK-02, AC-TOK-10 | AC-TYPE-01, AC-TYPE-02, AC-TYPE-03, AC-PANEL-36, AC-PANEL-37, AC-KEY-14, AC-PERF-11, AC-COPY-01, AC-COPY-02, AC-COPY-04, AC-COPY-05, AC-COPY-06, AC-COPY-07, AC-COPY-10 |
| `f3-tray-toast.png` | AC-TRAY-12 | AC-TRAY-07, AC-TRAY-08, AC-TRAY-09 | AC-TRAY-02, AC-TRAY-06, AC-TRAY-11, AC-TRAY-17, AC-TRAY-20, AC-TRAY-26 |

### DESIGN-NOTES rules → AC IDs

| Rule | AC IDs |
|---|---|
| R0 Tokens | AC-TOK-01, AC-TOK-02, AC-TOK-03, AC-TOK-04, AC-TOK-05, AC-TOK-06, AC-TOK-08, AC-TOK-12, AC-TOK-14, AC-TYPE-01, AC-TYPE-02, AC-TYPE-03, AC-TYPE-04, AC-TYPE-05, AC-TYPE-06, AC-TYPE-15, AC-PANEL-02, AC-PANEL-30, AC-TREE-01, AC-WT-03, AC-A11Y-01, AC-COPY-09 |
| R1 Current row | AC-TOK-04, AC-PANEL-30, AC-TREE-10, AC-TREE-23, AC-PAL-05 |
| R2 Hover | AC-TOK-04, AC-PANEL-30, AC-TREE-11, AC-TREE-12, AC-PERF-08 |
| R3 Keyboard cursor | AC-PANEL-30, AC-TREE-13, AC-TREE-14, AC-TREE-23, AC-TERM-08, AC-MODAL-11, AC-A11Y-04 |
| R4 Matches | AC-PANEL-07, AC-PANEL-08, AC-PANEL-09, AC-PANEL-11, AC-PANEL-12, AC-PANEL-30, AC-PANEL-31, AC-PAL-09, AC-PAL-10, AC-PAL-16, AC-WT-03 |
| R5 Text input | AC-PANEL-03, AC-PANEL-04, AC-PANEL-05, AC-PANEL-30, AC-PANEL-31, AC-PAL-02, AC-PAL-21, AC-A11Y-04, AC-COPY-08, AC-COPY-14 |
| R6 Edit modal | AC-PANEL-30, AC-TREE-08, AC-MODAL-01, AC-MODAL-02, AC-MODAL-03, AC-MODAL-04, AC-MODAL-05, AC-MODAL-06, AC-MODAL-07, AC-MODAL-08, AC-MODAL-10, AC-MODAL-11, AC-MODAL-12, AC-MODAL-13, AC-MODAL-17, AC-MODAL-18, AC-MODAL-20, AC-MODAL-22, AC-MODAL-23, AC-MODAL-24, AC-MODAL-29, AC-MODAL-32, AC-MODAL-33, AC-MODAL-34, AC-MODAL-35, AC-MODAL-36, AC-KEY-07, AC-KEY-08 |
| R7 Tab strip | AC-TOK-05, AC-TYPE-14, AC-PANEL-30, AC-TABS-01, AC-TABS-02, AC-TABS-03, AC-TABS-04, AC-TABS-05, AC-TABS-06, AC-TABS-12, AC-TABS-19, AC-COPY-12, AC-TABS-22, AC-TABS-23, AC-TABS-24 |
| R8 Tree | AC-TYPE-14, AC-PANEL-30, AC-TREE-01, AC-TREE-02, AC-TREE-03, AC-TREE-04, AC-TREE-05, AC-TREE-06, AC-TREE-07, AC-TREE-08, AC-TREE-18, AC-TREE-19, AC-COPY-12, AC-TREE-24 |
| R9 Section headers | AC-TYPE-06, AC-PANEL-14, AC-PANEL-15, AC-PANEL-16, AC-PANEL-18, AC-PANEL-30, AC-PAL-08, AC-COPY-01, AC-COPY-02 |
| R10 Status | AC-TYPE-09, AC-RAIL-06, AC-RAIL-08, AC-PANEL-30, AC-TREE-21, AC-STAT-01, AC-STAT-02, AC-STAT-03, AC-STAT-04, AC-STAT-05, AC-STAT-12, AC-USAGE-05, AC-PAL-17, AC-STATE-20, AC-STATE-22, AC-STATE-23 |
| R11 Rail | AC-RAIL-02, AC-RAIL-04, AC-RAIL-05, AC-RAIL-12, AC-PANEL-30 |
| R12 Popovers and menus | AC-TOK-03, AC-TOK-08, AC-TOK-09, AC-TOK-11, AC-PANEL-17, AC-PANEL-30, AC-USAGE-01, AC-USAGE-02, AC-USAGE-03, AC-USAGE-13, AC-COPY-09, AC-COPY-13 |
| R13 Modal vs inline vs palette | AC-TOK-03, AC-TOK-08, AC-TYPE-06, AC-TREE-16, AC-PAL-13, AC-MODAL-03, AC-MODAL-12, AC-MODAL-25, AC-MODAL-26, AC-MODAL-27, AC-MODAL-28, AC-MODAL-29, AC-MODAL-30, AC-MODAL-31, AC-MODAL-37, AC-MODAL-38, AC-TABS-20, AC-PAL-24, AC-KEY-07, AC-KEY-08, AC-A11Y-04 |
| R14 Palette | AC-TOK-03, AC-TOK-08, AC-TOK-15, AC-TYPE-06, AC-PAL-01, AC-PAL-02, AC-PAL-03, AC-PAL-04, AC-PAL-05, AC-PAL-08, AC-PAL-11, AC-PAL-14, AC-PAL-22, AC-PAL-23, AC-PAL-24, AC-PAL-25, AC-WT-01, AC-WT-02, AC-WT-11, AC-KEY-07 |
| R15 Keyboard hints | AC-RAIL-13, AC-RAIL-18, AC-RAIL-20, AC-TABS-21, AC-PAL-06, AC-PAL-22, AC-KEY-14, AC-COPY-06, AC-COPY-08, AC-COPY-14 |
| R16 Empty states | AC-STATE-01, AC-STATE-02, AC-STATE-03, AC-STATE-04, AC-STATE-05, AC-STATE-24, AC-COPY-06 |
| R17 Copy | AC-USAGE-06, AC-PAL-21, AC-WT-10, AC-MODAL-31, AC-TRAY-17, AC-STATE-20, AC-STATE-22, AC-STATE-23, AC-COPY-01, AC-COPY-03, AC-COPY-04, AC-COPY-05, AC-COPY-06, AC-COPY-07, AC-COPY-10 |
| R18 Mockup presentation | AC-COPY-11 |

### Do / Don't lines → AC IDs

| # | Line | AC IDs |
|---|---|---|
| DD1 | Current row is a flat `#1a1a1a` fill; no left bars, side pills or hued fills. | AC-RAIL-04, AC-TREE-10, AC-PAL-05 |
| DD2 | Keyboard focus is one 1 px outline; no stacked border + outline + offset ring. | AC-PANEL-04, AC-TREE-13, AC-A11Y-04, AC-A11Y-05 |
| DD3 | Matches are bright semibold characters; no background behind matched text. | AC-PANEL-09 |
| DD4 | Inputs are a row with a hairline that brightens on focus; no boxed or shaded inputs. | AC-PANEL-03, AC-PANEL-04, AC-PAL-02 |
| DD5 | A 1 px steady bar caret in UI fields; no terminal block cursor there. | AC-PANEL-04, AC-PANEL-05, AC-PAL-02 |
| DD6 | Sentence-case headers in Geist 12/500; no uppercase tracked labels or `01 / STEP` eyebrows. | AC-PANEL-14, AC-PANEL-15, AC-COPY-01, AC-COPY-02 |
| DD7 | Every chooser is in the palette as one list; no segmented controls or chip rows. | AC-PAL-13, AC-PAL-14 |
| DD8 | A chord is muted plain text on its palette row; no keycaps, footer hint bars or Enter/Esc legends. | AC-PAL-06, AC-KEY-14 |
| DD9 | A dialog only for destructive confirmation (question + one sentence + Cancel / verb); no header bars, footers or "Cancel is the default action". | AC-MODAL-10, AC-MODAL-27, AC-MODAL-30 |
| DD10 | Absence of marks means normal; never write out "clean", "auto" or "N matches". | AC-PANEL-11, AC-TREE-05, AC-TABS-12, AC-COPY-06, AC-COPY-12 |
| DD11 | Colour only on the status glyph, Signal tokens only; no ad-hoc hues. | AC-TOK-01, AC-RAIL-06, AC-STAT-03 |
| DD12 | 3 text greys, 4 type sizes, 4/8/12/16/24 spacing; no new grey or padding per element. | AC-TOK-01, AC-TOK-12, AC-TYPE-02 |
| DD13 | Separate with space first, hairline second; no nested boxes. | AC-PANEL-17, AC-USAGE-03 |
| DD14 | Literal copy about the user's task; never explain implementation or setup. | AC-COPY-06 |
| DD15 | Realistic sample data; no `alex@example.com`, `@alex` or round fake numbers. | AC-USAGE-06, AC-COPY-07 |
| DD16 | Mono only for branches, paths and counters; never for times, badges or labels. | AC-TYPE-01, AC-TYPE-04 |
| DD17 | One state per full-size frame; no 2×2 grids of shrunken windows. | AC-COPY-11 |

### Decisions → AC IDs

| Decision | Topic | AC IDs |
|---|---|---|
| D5 | Priorities (potato hardware) | AC-PERF-08 |
| D7 | WSL keepalive / degraded persistence | AC-STATE-11 |
| D8 | Attach visible + LRU 2 | AC-TERM-09 |
| D9 | App state, snapshots, single instance | AC-RAIL-14, AC-RAIL-19, AC-PANEL-25, AC-TRAY-25, AC-KEY-12, AC-STATE-25 |
| D10 | Daemon lifecycle, launcher job (`outer_kill_job`) | AC-STATE-18 |
| D11 | Upgrades / restart core | AC-STATE-12, AC-STATE-13, AC-STATE-23 |
| D12 | Tray / background | AC-TABS-13, AC-TABS-20, AC-MODAL-30, AC-TRAY-01, AC-TRAY-02, AC-TRAY-03, AC-TRAY-04, AC-TRAY-15, AC-TRAY-20, AC-TRAY-24, AC-PERF-07 |
| D15 | Threads, no idle work | AC-PERF-01 |
| D20 | ConPTY degraded | AC-STATE-17 |
| D23 | Weak-machine terminal defaults | AC-TYPE-11, AC-TERM-03 |
| D25 | GPUI gate | AC-TOK-16, AC-PERF-01, AC-PERF-05, AC-PERF-06, AC-PERF-07, AC-PERF-10 |
| D26 | Layout C rail | AC-TOK-05, AC-RAIL-01, AC-RAIL-03, AC-RAIL-05, AC-RAIL-14, AC-RAIL-15, AC-RAIL-16, AC-RAIL-19, AC-RAIL-20, AC-RAIL-21, AC-PANEL-01, AC-PANEL-29, AC-PANEL-30, AC-PANEL-32, AC-PANEL-33, AC-PANEL-42, AC-PANEL-43, AC-TREE-17, AC-TABS-19, AC-TREE-24, AC-TABS-23, AC-TABS-24 |
| D27 | Theme, Signal palette, animation, scrim, no accent bars | AC-TOK-01, AC-TOK-03, AC-TOK-06, AC-TOK-07, AC-TOK-09, AC-TOK-10, AC-TOK-15, AC-RAIL-04, AC-PANEL-09, AC-TREE-10, AC-STAT-01, AC-STAT-03, AC-STAT-05, AC-STAT-06, AC-STAT-07, AC-STAT-14, AC-STAT-15, AC-TREE-05, AC-A11Y-02, AC-A11Y-07, AC-STATE-07, AC-STATE-20, AC-STATE-22, AC-PERF-02, AC-PERF-03, AC-PERF-04 |
| D28 | Fonts (terminal size and line height configurable, user 2026-12-14) | AC-TYPE-01, AC-TYPE-07, AC-TYPE-08, AC-TYPE-10, AC-TYPE-13, AC-TERM-05 |
| D28a | Logos | AC-MODAL-06, AC-TRAY-05, AC-TRAY-06, AC-TRAY-07, AC-TRAY-08, AC-TRAY-09, AC-TRAY-12, AC-TRAY-17, AC-TRAY-19, AC-TRAY-20, AC-TRAY-26 |
| D29 | Keyboard, palette | AC-RAIL-15, AC-RAIL-20, AC-TREE-12, AC-TABS-15, AC-TABS-16, AC-TABS-21, AC-TABS-25, AC-PAL-24, AC-KEY-15, AC-PAL-01, AC-PAL-07, AC-PAL-09, AC-PAL-11, AC-PAL-12, AC-PAL-13, AC-WT-01, AC-KEY-01, AC-KEY-02, AC-KEY-03, AC-KEY-04, AC-KEY-06, AC-TABS-22, AC-STATE-26 |
| D30 | Attention and notifications | AC-RAIL-06, AC-RAIL-07, AC-STAT-14, AC-TRAY-13, AC-TRAY-14, AC-TRAY-15, AC-TRAY-16, AC-TRAY-17, AC-TRAY-18, AC-TRAY-19, AC-TRAY-20, AC-TRAY-23 |
| D30a | Accessibility | AC-STAT-07, AC-USAGE-09, AC-PANEL-33, AC-PANEL-39, AC-MODAL-11, AC-A11Y-01, AC-A11Y-02, AC-A11Y-03, AC-A11Y-04, AC-A11Y-06, AC-A11Y-07, AC-A11Y-08, AC-A11Y-09, AC-A11Y-10, AC-A11Y-11, AC-TABS-26, AC-TERM-12 |
| D30b | Search | AC-RAIL-20, AC-PANEL-06, AC-PANEL-07, AC-PANEL-10, AC-PAL-15, AC-PAL-16, AC-PAL-18, AC-PAL-19, AC-PAL-23, AC-PAL-24, AC-PAL-25, AC-KEY-06, AC-KEY-15, AC-PAL-26 |
| D31 | Groups, aliases, Edit modal, icons, colours | AC-TREE-04, AC-TREE-07, AC-TREE-08, AC-TREE-09, AC-TREE-19, AC-TREE-22, AC-MODAL-01, AC-MODAL-05, AC-MODAL-06, AC-MODAL-08, AC-MODAL-09, AC-MODAL-13, AC-MODAL-14, AC-MODAL-16, AC-MODAL-17, AC-MODAL-18, AC-MODAL-20, AC-MODAL-21, AC-MODAL-22, AC-MODAL-25, AC-MODAL-32, AC-MODAL-33, AC-MODAL-34, AC-MODAL-35 |
| D33 | Worktree location | AC-WT-02 |
| D33a | Worktree sources and reuse | AC-WT-02, AC-WT-04, AC-WT-07, AC-WT-08, AC-WT-09, AC-WT-11, AC-WT-13 |
| D34 | No setup scripts; UI creates open a shell tab, agents by quick launch (user, 2026-12-14) | AC-WT-05, AC-WT-06, AC-TABS-25 |
| D35 | Safe worktree removal | AC-MODAL-38 |
| D37 | Stopped distros never boot implicitly | AC-PAL-18, AC-PANEL-38, AC-STATE-06, AC-RAIL-22 |
| D38 | OSC 7501 status | AC-PANEL-23 |
| D39 | Status display | AC-RAIL-07, AC-TABS-18, AC-STAT-09, AC-STAT-10, AC-STAT-14, AC-STAT-16 |
| D41 | Auto-resume, safe mode | AC-STAT-08, AC-STATE-14, AC-STATE-21, AC-STATE-22 |
| D42 | WSL boot policy | AC-STATE-06, AC-STATE-25 |
| D44 | CLI focus rules | AC-TREE-22, AC-KEY-11, AC-KEY-12, AC-KEY-13 |
| D47 | Agent skills page | AC-PANEL-34, AC-PANEL-35, AC-PANEL-36, AC-PANEL-37, AC-PANEL-38, AC-PANEL-39, AC-PANEL-40, AC-PANEL-41 |
| D49 | Usage per environment | AC-RAIL-09 |
| D50 | Usage polling | AC-USAGE-07, AC-USAGE-08 |
| D51 | Usage display | AC-TYPE-15, AC-RAIL-08, AC-RAIL-09, AC-RAIL-10, AC-RAIL-11, AC-RAIL-18, AC-RAIL-21, AC-STAT-12, AC-STAT-15, AC-USAGE-01, AC-USAGE-04, AC-USAGE-05, AC-USAGE-06, AC-USAGE-10, AC-USAGE-11, AC-USAGE-13, AC-COPY-13 |
| D55 | Release packaging | AC-TRAY-26 |

### Criteria per area and milestone

| Area | M1 | M2 | M3 | M4 | M5 | Active | Withdrawn |
|---|---|---|---|---|---|---|---|
| TOK | 13 | 1 | 0 | 0 | 1 | 15 | 1 |
| TYPE | 10 | 2 | 1 | 1 | 1 | 15 | 0 |
| RAIL | 11 | 1 | 3 | 7 | 0 | 22 | 0 |
| PANEL | 5 | 14 | 22 | 2 | 1 | 44 | 0 |
| TREE | 0 | 21 | 2 | 1 | 0 | 24 | 0 |
| TABS | 19 | 0 | 5 | 1 | 1 | 26 | 1 |
| TERM | 12 | 0 | 0 | 0 | 0 | 12 | 0 |
| STAT | 0 | 0 | 13 | 2 | 0 | 15 | 1 |
| USAGE | 0 | 0 | 0 | 12 | 0 | 12 | 1 |
| PAL | 10 | 7 | 8 | 0 | 0 | 25 | 1 |
| WT | 0 | 12 | 0 | 0 | 0 | 12 | 1 |
| MODAL | 5 | 31 | 2 | 0 | 0 | 38 | 0 |
| TRAY | 8 | 0 | 9 | 0 | 8 | 25 | 1 |
| KEY | 7 | 4 | 3 | 0 | 0 | 14 | 1 |
| A11Y | 3 | 0 | 1 | 0 | 7 | 11 | 0 |
| STATE | 17 | 2 | 4 | 0 | 2 | 25 | 1 |
| CONFIG | 0 | 0 | 0 | 0 | 14 | 14 | 0 |
| PERF | 6 | 1 | 3 | 0 | 2 | 12 | 0 |
| COPY | 9 | 2 | 2 | 1 | 0 | 14 | 0 |
| **All** | 135 | 98 | 78 | 27 | 37 | 375 | 9 |

New in the 2026-12-14 fix-up (appended; no existing ID renumbered): AC-TYPE-15, AC-RAIL-18–21, AC-PANEL-32–41, AC-TABS-20–21, AC-STAT-15, AC-PAL-24–25, AC-MODAL-38, AC-TRAY-26, AC-KEY-15, AC-STATE-22–25, AC-COPY-13–14. Each "Split from" note names the criterion whose later-milestone part it carries.

Counts are active criteria by milestone; withdrawn criteria are counted only in the last column. Total of IDs: 384 (375 active, 9 withdrawn).

Scope review (2026-12-14), no ID renumbered. Withdrawn: AC-TOK-13, AC-TABS-11, AC-STAT-11, AC-USAGE-12, AC-PAL-20, AC-TRAY-22, AC-KEY-09, AC-STATE-19. New, appended: AC-RAIL-22, AC-TREE-24, AC-TABS-22, AC-TABS-23, AC-TABS-24, AC-STAT-16, AC-PAL-26, AC-STATE-26.

Retest 2 (2026-12-18), no ID renumbered. Amended in place: AC-KEY-02 and AC-TERM-10 (`Ctrl+V` pastes; without text on the clipboard it reaches the program), AC-RAIL-07 (done dot).

New with M5.T1 (2026-12-17), appended: AC-PERF-12.

User decision (2026-12-17, terminal zoom indicator), appended: AC-TABS-26, AC-TERM-12.

Windows retest (2026-12-17), no ID renumbered. New, appended: AC-PANEL-44 (scrollbars), AC-TABS-27 (narrow windows). Amended in place: AC-PANEL-42 and AC-PANEL-43 (the Agents section is freely resizable), AC-STAT-06 (close slides).
Amended in place: AC-TABS-07, AC-TABS-14, AC-TABS-16, AC-TABS-21, AC-TERM-10, AC-PAL-09, AC-PAL-12, AC-PANEL-20, AC-PANEL-34, AC-PANEL-36, AC-PANEL-37, AC-RAIL-13, AC-RAIL-15, AC-KEY-10, AC-TRAY-13, AC-TRAY-16, AC-TRAY-17, AC-TRAY-23, AC-COPY-03, AC-COPY-04.

User decisions (2026-12-14), no ID renumbered. Withdrawn: AC-WT-12. New, appended: AC-PANEL-42, AC-PANEL-43, AC-TABS-25. Amended in place: AC-TOK-04, AC-TYPE-10, AC-PANEL-14, AC-PANEL-21, AC-PANEL-26, AC-TABS-21, AC-PAL-03, AC-PAL-08, AC-PAL-14, AC-WT-05 and AC-WT-06 (M3 → M2), AC-WT-10, AC-STATE-01, AC-STATE-18, AC-PERF-10, AC-COPY-14.

Orchestrator (2026-12-15), applying the scope review: AC-TREE-18 amended in place (no base branch in the worktree tooltip).

### Status class

- **Can be `human-pending`** (manual primary or secondary; needs a recorded MAN-* result before the milestone's release gate): AC-TERM-11 (MAN-IME), AC-TRAY-20 (MAN-TRAY-WIN, MAN-TRAY-LINUX, MAN-TOAST-WIN, MAN-TOAST-LINUX), AC-A11Y-11 (MAN-SR).
- **Can be `advisory`** (golden; advisory until the baseline is approved, then `pass`/`fail`): AC-TYPE-13, AC-PANEL-30, AC-PANEL-31, AC-PANEL-40, AC-PANEL-41, AC-CONFIG-06, AC-CONFIG-14, AC-TREE-23, AC-TABS-19, AC-USAGE-13, AC-PAL-22, AC-PAL-23, AC-WT-11, AC-WT-13, AC-MODAL-32–37, AC-TRAY-12, AC-STATE-04, AC-COPY-11. AC-PANEL-40 and AC-PANEL-41 also stay advisory until `docs/mockups/skills-page.html` is final.
- `bench` parts (AC-TOK-16, AC-TRAY-01 secondary; AC-PERF-05–07, 09, 10) are `pass`/`fail` from the release `just perf` record (`docs/perf.md`); without a record for the build under test they count as `fail` at the release gate.
- Every other criterion is `pass`/`fail`.
