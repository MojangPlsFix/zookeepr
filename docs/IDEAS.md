# Idea pool

Ideas that came up and are **not planned**. Nothing here is a wish or a task: an idea moves to `ROADMAP.md` only when the
user asks for it. Read this before researching other tools again, and add what is new. Vote counts are from 2026-12-22.

## Open: no decision

|Idea|What it is|Who has it or asks for it|What it would take|
|---|---|---|---|
|A second window|The lean answer to "no split panes": one terminal per tab stays|Orca [#6074](https://github.com/stablyai/orca/issues/6074) (126, shipped), Herdr app [#948](https://github.com/herdrdev/herdr-app/issues/948)|Large: needs "Several clients at once" (roadmap); D9 allows one app|
|An account per project|A project uses its own `CLAUDE_CONFIG_DIR` or `CODEX_HOME`, for example work and private|Orca [#23227](https://github.com/stablyai/orca/issues/23227), Omarchy's account switching|Large: usage, session hooks and resume must follow the folder; never tokens (D51)|
|Other programs on the core's line|An app in any language uses the protocol that our app uses, through `zookeepr core connect`|The user, 2026-12-27 ("in the future … nothing for now")|Works today for one's own program, but app and core have to match exactly. For others: a versioned promise which commands stay, a guide for outsiders, and rights per program (today who is on the line may do everything). The web app brings a sign-in and part of this|
|A chat view over ACP|The conversation as a chat, beside the terminal, with a switch between both|The user, 2026-12-28 ("keep it in the back of our minds")|Large, and D2 rules it out until he decides. What each agent can do, what it takes and the risks: [research](research/chat-acp.md)|
|An agent asks through the app|`zookeepr ask`: an agent hands over questions with pictures, options and before/after; they show as a page in the app, the tab waits under Attention, the answers go back to the agent as JSON|The user, 2026-12-28 ("that decision thing we always do, could we integrate that"), after three such pages in the browser|Medium: the Markdown page draws text and pictures, Attention and the way back exist. Works from WSL and servers, where a browser page does not, and later in the web app. Data only, never HTML of an agent's; not a chat. Proposed for alpha 8, waits for his word|
|A hint that the local `main` is old|"main is 400 commits behind origin/main" where one compares against it|Came up on 2026-12-28, when an old `main` made merged work look new|Small: the core knows both refs|
|More kinds of files on the file page|Jupyter notebooks as text, code and charts; SQLite tables with their rows|Offered to the user on 2026-12-28 beside those he took|Medium each. Not wanted: HTML (needs a browser: open it there), Word and Excel, video and sound|
|Jujutsu workspaces|Beside git worktrees|Orca [#1082](https://github.com/stablyai/orca/issues/1082) (70), workmux (shipped)|Large: a second backend behind D31 and D32|
|Ask Claude Code itself for its usage|Start the installed `claude` without a prompt and send `initialize`, then `get_usage` (`skipBehaviors`) over stream-json; no reading of the login|T3 Code|Tried 2026-12-22 with 2.1.355: same data in 0.7 s, about 160 MB for a moment. Anthropic calls it experimental. User: keep the current way; the way out if the direct call stops working or is forbidden|
|Keep the PC awake while an agent works|Off by default; the screen may still turn off|VS Code, Claude desktop, Orca|Small, but few ask for it and a stuck status would drain a battery|

- **A comment that needs no guessing (alpha 8, from the fifth review):** the core keeps the file as it was when a line was commented
  (in its own state, one copy for all comments of one version, deleted with the last of them) and lets a diff between that and
  the file now say where the lines went. Today they are found by their text and the lines beside them, and a block that stands
  twice word for word can still be mistaken: 16 of 88,911 lines near a change in the last 400 commits here.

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

## To discuss: what Rex, Pi roam and Herdr do (read on 2026-12-26)

The user asked for the three to be read through, above all for technical ideas, and to decide later what to take. Each report ends its ideas
with a verdict of the agent that read it; none is decided. [Rex](research/ideas-rex.md) · [Pi roam](research/ideas-pi-roam.md) ·
[Herdr](research/ideas-herdr.md) · the best 13 in plain words, to click through: `research/ideas-overview.html`.
