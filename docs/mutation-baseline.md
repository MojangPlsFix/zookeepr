# Mutation baseline (D18a, AC-BUILD-25)

First full nightly run of `mutants-nightly.yml` (M2.X2) on the logic modules built so far. The ratio is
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
| Shards | 8 (`--shard k/8 --sharding round-robin --no-shuffle --jobs 2`), every shard has far more than 10 mutants |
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
- M5.X6 refreshes these numbers and the skip list for the release.
