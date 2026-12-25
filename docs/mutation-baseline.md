# Mutation baseline (D18a, AC-BUILD-25)

First full nightly run of `mutants-weekly.yml` (M2.X2) on the logic modules built so far. The ratio is
`(caught + timeout) / (caught + timeout + missed)`, computed by `ci/mutants-report.sh`; the threshold is 90 %.

| Item | Value |
|---|---|
| Run | https://github.com/MojangPlsFix/zookeepr/actions/runs/49450993581 (2026-12-15, `workflow_dispatch`-equivalent run of the workflow on a throwaway branch) |
| Mutants generated | 3 309 in 72 files (`cargo mutants --list`), 413–414 per shard |
| caught | 2 737 |
| timeout (counted as caught) | 34 |
| missed | 0 |
| unviable (excluded) | 538 |
| **Caught ratio** | **100.0 %** (threshold 90 %) |
| Skips (`#[mutants::skip]` / `exclude_re` attributes in `crates/`) | none; the report lists them with `file:line` and reason |
| Shards | 16 since 2026-12-22, 8 before (`--shard k/16 --sharding round-robin --no-shuffle --jobs 2`), every shard has far more than 10 mutants |
| Shard wall time | about 40–55 min on ubuntu-24.04 (baseline 70–93 s build + 2–4 s test, then 413 mutants at 4–8 s each); `timeout-minutes: 240` |
| Mutation suite (nextest profile `mutants`, build excluded) | 8–9 s (`just mutants-filter-check`, budget 60 s) |
| `mutants-canary` job | about 1.5 min with warm caches: red, green and hang cases plus the report on the real outcomes |

The shard count stays at 8 (about 410 mutants each); with more modules landing, raise it when a shard passes
about 90 min.

## Test memory cap

Test binaries of mutation runs execute under `ci/mutants-limit-mem.sh` (`ulimit -v`, 4 GiB, installed by
`ci/mutants-gate.sh` as the cargo target runner; override with `MUTANTS_TEST_MEM_KIB`). Reason: a mutant can turn a
loop endless while it pushes into a `Vec` (for example `==` to `!=` in `Flow::drain`, `term/flow.rs`). cargo-mutants'
timeout fires only after seconds, and in that time the hosted 16 GB runner ran out of memory and lost contact with
GitHub, which lost the whole shard (twice, shard 2). With the cap the allocation fails, the test process aborts and
the mutant is caught. Builds and linking are not limited (a limit on the whole tree made `rust-lld` fail and inflated
the unviable count).

## Notes

- The first attempt of shard 7 failed its unmutated baseline on `fast_launch::versioned_copy_atomic_idempotent`, a race in
  `ipc/launch/copy.rs::ensure` (since fixed); the failed job was re-run and passed.
## Release gate (M5.X6)

`release.yml` job `mutation-gate` holds the 90 % threshold for every release. It checks that every skip has its reason
(`ci/check-mutants-skips.sh`), finds the `mutants-weekly.yml` run to judge (`ci/release-gate.py mutants`:
a `schedule` or `workflow_dispatch` run of the tagged commit whose artifacts hold every `mutants-shard-k`, or since
2026-12-25 the last one of an ancestor, if it is green and at most 10 days old; with neither it dispatches the workflow on the tag and waits), downloads the shards and lets `ci/mutants-report.sh` judge them, the one
place the ratio and the threshold live. The release run's `mutation-gate` artifact and job summary hold that report:
the release numbers, the missed mutants (none allowed to drop the ratio below 90 %) and the skip list. The table above
is the first nightly; the numbers of a release are in its own report, because a fresh nightly takes about two hours
on hosted runners and cannot be made at the desk.

Scope at the start of the M5 gate (`cargo mutants --list`, nothing run): **7 838 mutants in 160 files**, 980 per shard
at 8 shards (the first run had 3 309 in 72 files). At 4–8 s per mutant a shard now takes roughly 65–130 min, past the
90 min line above and inside the 240 min job limit; raise the shard count (`mutants-weekly.yml`, the lint rule
`mutants-weekly-shape` checks that the denominator equals the matrix) when the report shows a shard over 90 min.

Skips at the same point: none. `ci/check-mutants-skips.sh` passes, `ci/check-mutants-skips.sh --list` prints nothing,
no `#[mutants::skip]` or `exclude_re` attribute exists in `crates/`, and every `exclude_globs` entry of
`.cargo/mutants.toml` carries a reason (the gate checks both again for the tagged commit, and `report.md` lists any
skip with `file:line` and reason).
