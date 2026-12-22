# Prune one subsystem

One subsystem, one PR. Finish each step before the next. The marks and evidence are those of [SKILL.md](SKILL.md).

1. **Baseline.** Pin the commit. Record test and support line counts, run times, the mutation result of the owner's files,
   and failures (possible product bugs, listed apart).
2. **Lanes.** Give every test file to exactly one lane, by the product code it proves, not by its folder. A lane is what one
   agent can read in full.
3. **Ledger, read-only.** The agent reads each test, its tables, the product owner and its callers. Every test gets a mark
   and its evidence; table rows get their own where they differ.
4. **Layers, read-only.** Across lanes, choose one keeper per contract. Prefer the real core over `FakeCore`, and a pure
   unit test over a journey where a pure function decides. List assertions to move and product seams to remove.
5. **Cutover.** Move assertions into the keepers first, then delete. One owner for shared helpers (`zookeepr-testkit`,
   `tests/ui` support). Update AC pointers and `ci/test-areas.txt`.
6. **Independent check.** Another agent compares the deletions with the keepers. For each contract that moved, break the
   product once, see the keeper fail, and restore it.
7. **Product bugs** found on the way get their own commit, with a test that failed before the fix.
8. **Prevent the next one.** A pattern found twice becomes a rule (`zk-rules` skill).
