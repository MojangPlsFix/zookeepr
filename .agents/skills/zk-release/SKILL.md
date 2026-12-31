---
name: zk-release
description: >-
  Prepare, tag, publish and verify a zookeepr release, or repair one whose release workflow failed. Use when bumping the
  version, writing release notes, tagging v0.1.0-alpha.N, checking release gates, or when release.yml or its publish job
  fails.
---

# Release zookeepr

Pushing a tag `v<semver>` releases; alphas are `v0.1.0-alpha.N`. Tag only with the user's go-ahead. Every release, alphas
included, is published as the latest GitHub release, never as a prerelease, because the one-line installs use
`/releases/latest/` (DECISIONS 2026-12-20, revisited at a stable 1.0).

- [ ] The wave or milestone review council is finished and the release's ROADMAP items are ticked.
- [ ] `just deps-check`, and update what it lists as outdated before the release is cut: majors with their changelogs
      read, one commit per group, nothing under "Waiting" (younger than 7 days). What stays gets its reason in
      `ci/deps-held.toml`.
- [ ] `just ci-failures`: each class it flags is fixed at its cause and gets its enforcer (`zk-rules` skill). Nothing else
      reports them.
- [ ] On a branch `release/<version>`: the version in `Cargo.toml` and `Cargo.lock`; then
      `python3 ci/release-changes.py collect <version> <date>` writes the `CHANGELOG.md` section from `changes/`. Write its
      `### In short` (at most six plain bullets, what the user must do first) and show it to the user.
      `ci/release-notes.sh <version>` must print the notes.
- [ ] The website (`site/`, online with the merge to `main`): its statements and pictures hold for this version, it is short and has no benchmark figure or requirement; what
      the release adds for users is on it or left out on purpose (user, 2026-12-25). Show the user the page.
- [ ] `just lint`, `just notices-check`, `just licenses-check`, `just installers-check`, `just icons-check`.
- [ ] Manual and `human-pending` evidence is in `docs/checklists/release-evidence.md`. Budget misses stay visible in
      `docs/perf.md`.
- [ ] The PR is marked ready for review, green (`ci-passed`) and merged.
- [ ] CI on `main` is green for the merge commit. Watch it too, not only the slow gates.
- [ ] Then start the nightly on `main`: `gh workflow run e2e-nightly.yml --ref main`. The release reuses a run of the tagged
      commit.
- [ ] The last Saturday's `mutants-weekly.yml` on `main` is green, at most 10 days old and was cut into as many shards as the
      workflow has today (the gate refuses one with fewer). If not, start it too: `gh workflow run mutants-weekly.yml --ref
      main`, an hour and a quarter to two hours on fourteen of the twenty hosted runners.
- [ ] Merge nothing until the tag is pushed, or tag the exact commit the nightly tested.
- [ ] Green: tag that commit (annotated), push the tag, watch `release.yml`.
- [ ] Verify what users get: the release is the latest, its files match `SHA256SUMS`, and both one-line install URLs
      serve the new version.

## Gates `publish` needs

| Job | Proves |
|---|---|
| `linux`, `windows` | `just dist`, `just no-test-hooks`, the size budgets (`just size-check`; over budget: find what grew, only the user raises one), the artifact manifest; on Windows the import check and `--smoke` |
| `smoke-linux` | The package runs on Ubuntu 22.04 with the documented packages |
| `e2e-gate` | The tagged commit's nightly jobs are green (`e2e-*`, `int-*-full`, `systemd-linux`, `offline-guard`, `git-matrix`, `shell-matrix`; not `flake-hunt`), and a stable tag has its WSL2 record |
| `mutation-gate` | The last weekly mutation run (of an ancestor of the tag, at most 10 days old) or one of the tagged commit: every shard job succeeded and has a good baseline and a result for each of its mutants, at least 90 % are caught of the critical modules and of the week's third of the others, plus the skips check |

## When it fails

- Nothing is published. Fix the cause on a branch and tag a new `-alpha.N`. Never move or reuse a tag, and never loosen a
  gate to publish.
- The newest run decides, not an older green one. Red by chance: `gh run rerun <id> --failed`, then the gate's job again.
- `workflow_dispatch` on a branch rehearses everything except `publish`. After changing that job, run its shell steps
  locally in a checkout with the real artifacts. `v0.1.0-alpha.1` passed its rehearsal and then failed there, because the
  job downloaded into `assets/`, a directory the repository already has.
