# A chat view over ACP

Looked at on 2026-12-28 because the user thought of a chat view beside the terminal. He keeps it in mind; **nothing is decided**, and D2 (no chat view,
no ACP) stands. "Measured" was tried on this machine with small real tasks, everything else is read.

## Which agent speaks it

|  | omp 19.8.15 | Claude Code 2.1.358 | Codex 0.180.0 | Pi |
|---|---|---|---|---|
|How|`omp acp`, built in|adapter `@agentclientprotocol/claude-agent-acp` 0.120.1|adapter `@agentclientprotocol/codex-acp` 2.18.0|adapter `pi-acp` (one community developer)|
|Text, tools, edits as a diff|measured|measured|measured|read|
|Conversation opened again in a new process|measured|measured|measured|read|
|Model and thinking level|measured|measured|measured|read|
|Asks for permission|measured|read|read|Pi has no permissions|
|Questions (`elicitation/create`)|measured|measured|measured|only what extensions ask|
|Subagents as conversations of their own|no, one tool call|measured|measured|not found|
|Memory while idle|about 580 MB|about 300 MB with the adapter|about 285 MB with the adapter|not measured|

- Everywhere some commands exist only in the terminal, so a chat never replaces it.
- The adapters need Node on every machine. They bring their own Claude and Codex (820 MB together); without those 86 MB, with
  `CLAUDE_CODE_EXECUTABLE` and `CODEX_PATH` naming the installed programs. That the small form starts was not tried.
- omp also has its own `--mode rpc`; it is not needed for this.

## What it would take

1. The core starts the agent and speaks ACP (JSON lines over stdio), so WSL and servers work as well. The official Rust crate is async; the rule "no
   async runtime" leaves its types (`agent-client-protocol-schema`, 49 crates in its tree) or types of our own.
2. A chat agent has to survive `Restart core` as terminals do through their holders.
3. The window: formatted text (we have none), tool cards, permissions, questions, an input box. Diffs and code colours exist.
4. Switching between chat and terminal: end the one, open the same conversation in the other. Every app that does it lets only one side hold it.
5. The status of an agent would come from the protocol instead of hooks and titles.

The web app would use the same part of the core, and on a phone a chat reads better than a terminal.

## Risks

- **Claude subscriptions.** [Anthropic's rules](https://code.claude.com/docs/en/legal-and-compliance) do not let other developers "route requests
  through Free, Pro, Max, or Ultra plan credentials on behalf of their users"; signing in to the unmodified Claude Code is allowed. Its
  [help page](https://support.claude.com/en/articles/15036540-use-the-claude-agent-sdk-with-your-claude-plan) says that third-party apps on the Agent SDK still draw
  from the plan. Unclear for us: ask before releasing it for Claude. The way without the adapter is a view of the running terminal's
  own transcript, as Orca and wmux have it.
- **ACP v2 is in preview** and changes how a turn ends, drops `session/load` and modes. Start with v1, negotiated per connection.

Order proposed to the user: before the web app; omp first, then Codex, Claude, Pi.
