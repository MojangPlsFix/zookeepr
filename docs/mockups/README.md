# zookeepr UI/UX mockups

These are static HTML mockups of the chosen design (layout C · Rail, boxed tabs). The binding rules are in `DESIGN-NOTES.md`, and all tokens are in `shared/tokens.css` (true black, Geist, JetBrains Mono, Symbols Nerd Font Mono). Open the `.html` files in a browser while online (fonts load from CDNs), or view the rendered `png/` files. Rejected rounds and logo concepts were deleted; their outcomes are recorded in `DECISIONS.md` (D26, D27, D28a, D31).

| File | Shows |
|---|---|
| `DESIGN-NOTES.md` | How Zed, Sublime, VS Code, Ghostty and others style the same components; the AI-UI trope audit; binding rules R0–R18 |
| `layout-c3.html` | Main window. PNGs: `c3-main`, `c3-filter`, `c3-usage`, `c3-collapsed`, `c3-keyboard`, `c3-rename`, `c3-edit-project`, `c3-edit-worktree`, `c3-edit-custom-icon`, `c3-edit-custom-color` |
| `flows-v3.html` | Flows. PNGs: `f3-palette`, `f3-new-worktree`, `f3-new-worktree-agent` (**superseded**, user 2026-12-14: a new worktree opens a shell tab; agents start by quick launch from the tab strip), `f3-reuse`, `f3-go-to-session`, `f3-confirm`, `f3-empty`, `f3-tray-toast` |
| `skills-page.html` | Agents page (D47): per-environment Install / Update / Remove, still drawn for the skill alone (one setup per agent since 2026-12-22, not redrawn). PNGs: `s4-skills`, `s4-skills-installed` |
| `logo/zookeepr-mark.svg`, `logo/zookeepr-mark-16.svg` | **"On the terminal"**: the logo (app icon, Start menu / `.desktop`, installer, README) |
| `logo/zookeepr-tray.svg`, `logo/zookeepr-tray-16.svg` | **"Huddle"**: tray icon and toast app icon |

Acceptance criteria and UI tests built on these mockups are in `../ui/` (`ACCEPTANCE.md`, `ui-spec.toml`, `TEST-PLAN.md`, `FIXTURES.md`).
