# How a job is run

An agent asks for a worktree, and the core gives it one of its own.

```mermaid
flowchart LR
  A[Agent] -->|worktree new| B{Free name?}
  B -->|yes| C[Worktree]
  B -->|no| D[Next name]
  D --> B
  C --> E((Tab))
```

## What they say to each other

```mermaid
sequenceDiagram
  participant A as Agent
  participant C as Core
  A->>C: files.read
  C-->>A: the text
  Note over A,C: off the thread that draws
  A->>C: files.watch
```

1. The states of a tab:

   ```mermaid
   stateDiagram-v2
     [*] --> Idle
     Idle --> Working: prompt
     Working --> Idle: done
   ```

2. One with a mistake is its code:

   ```mermaid
   flowchart TD
     A[Agent] --> B[Core
   ```
