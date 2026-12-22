# Idea pool

Ideas that came up and are **not planned**. Nothing here is a wish or a task: an idea moves to `ROADMAP.md` only when the
user asks for it. Read this before researching other tools again, and add what is new. Vote counts are from 2026-12-22.

## Open: no decision

|Idea|What it is|Who has it or asks for it|What it would take|
|---|---|---|---|
|Own programs in the new-tab menu|A name and a command in `config.toml` show in the new-tab menu and the palette. A program that reports OSC 7501 gets a status|Orca [#2284](https://github.com/stablyai/orca/issues/2284) (47)|Small to medium, app only: `terminal.new` takes an `argv` already. Adds no harness and no resume command (D4)|
|A second window|The lean answer to "no split panes": one terminal per tab stays|Orca [#6074](https://github.com/stablyai/orca/issues/6074) (126, shipped), Herdr app [#948](https://github.com/herdrdev/herdr-app/issues/948)|Large: needs "Several clients at once" (roadmap); D9 allows one app|
|An account per project|A project uses its own `CLAUDE_CONFIG_DIR` or `CODEX_HOME`, for example work and private|Orca [#23227](https://github.com/stablyai/orca/issues/23227), Omarchy's account switching|Large: usage, session hooks and resume must follow the folder; never tokens (D51)|
|Jujutsu workspaces|Beside git worktrees|Orca [#1082](https://github.com/stablyai/orca/issues/1082) (70), workmux (shipped)|Large: a second backend behind D31 and D32|
|Keep the PC awake while an agent works|Off by default; the screen may still turn off|VS Code, Claude desktop, Orca|Small, but few ask for it and a stuck status would drain a battery|

## Decided against

|Idea|Why|
|---|---|
|Sleeping tabs (stop an idle agent, resume it when opened)|User, 2026-12-22: closing the agent does the same|
|Chat view, phone apps, relays, bots, MCP server, plugins, split panes, editor, diff review, browser pane, cloud, sign-in|Non-goals (D2)|
|Switching accounts at a usage limit|Would store and rotate credentials (D51)|
|Automatic clean-up or hibernation|Nothing acts without the user (D35)|
|Setup scripts and settings from a repository|zookeepr never runs commands from a repository (D34)|
|`Alt+<digit>` for tabs|User (D29)|
|Themes, icon and font switches, transparency|Scope review (`DECISIONS.md`)|
|Summaries and branch names written by a model|Spends the user's quota|
|Agents started with permissions bypassed|Never a default|
|Error reports sent by themselves|GitHub takes no anonymous issues, and a server of our own would hold other people's data (2026-12-22)|
