<h1 align="center">
  <img src="assets/logo.svg" width="72" alt="Harbor"><br>
  Harbor handbook
</h1>

<p align="center">
  How we plan, build and review &middot; <a href="docs/guide.md">Guide</a> &middot; <a href="https://harbor.example">Website</a>
</p>

[![build](https://ci.example/build.svg)](https://ci.example/harbor) ![license](https://img.example/apache.svg)

Harbor keeps **every step** of a change in one place, from the *first idea* to the ~~deploy~~ release. Settings are in
`harbor.toml`, and <kbd>Ctrl</kbd>+<kbd>K</kbd> opens the command list. Questions go to https://harbor.example/ask.[^1]

## How a change goes

![Plan, build, review](assets/flow.svg)

- **Plan** it in a few lines
  - what the user gets
  - what it costs
- **Build** it in small steps
  1. a test that fails
  2. the change
- **Review** it with fresh eyes

* [x] Handbook written
* [ ] Everybody has read it

> A change nobody can explain is not done.

> [!NOTE]
> Drafts are open to everyone. See [Reviews](docs/guide.md#reviews).

> [!WARNING]
> `harbor reset` throws away local state.

### Commands

| Command | What it does | Time |
|:--------|--------------|-----:|
| `harbor up` | Starts the services this branch needs, and waits until they answer | 4 s |
| `harbor test` | Runs the tests your change can break | 40 s |
| `harbor ship` | Opens the pull request | 2 s |

```rust
/// The next step of `change`, if there is one.
fn next(change: &Change) -> Option<Step> {
    let done = change.steps.iter().filter(|step| step.done).count();
    change.steps.get(done).cloned() // nothing left: `None`
}
```

```mermaid
graph LR
  Plan --> Build --> Review
```

---

<details>
<summary>Why a handbook?</summary>

Water is H<sub>2</sub>O, and a page is read more often than it is written.

</details>

[^1]: Somebody answers within a day.
