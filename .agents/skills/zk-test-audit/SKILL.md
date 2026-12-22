---
name: zk-test-audit
description: >-
  Judge whether zookeepr tests are worth having: find tests that cannot fail, repeat other proof, copy the code they
  test or mock the behavior they assert, and remove or repair them safely. Use when writing or reviewing tests, when
  asked to audit, evaluate, prune or speed up the test suite, or when a refactor breaks tests although behavior is the
  same.
---

# Audit tests

Adapted from openclaw's `test-audit` skill (MIT).

A test earns its place by failing for a bug a user or caller would notice. Judge its assertions, not its name.

- Asked to evaluate: read-only. Report, change nothing.
- Asked to prune: work by owner, one subsystem per PR ([CAMPAIGN.md](CAMPAIGN.md)), never by a quota of deletions.
- Missing evidence means the test stays.

## Before writing a test

1. Name the bug it catches that no existing test catches. None: don't write it.
2. Extend an existing test or table first.
3. Test the public step nearest the user that still runs fast. If a helper's test passes while its caller is broken, test
   the caller.
4. See it fail once: break the product or seed the violation, then restore.

A missed mutant is a reason for a test only if the mutant changes behavior. Assert that behavior, not the mutated line.

## Junk patterns

- **Cannot fail:** no assertion, a value compared with itself, an expected value computed by the code under test, a loop
  over a list that may be empty, "nothing happened" checked before anything could have.
- **Fails for the wrong reason:** a refusal test that trips an earlier, unrelated guard.
- **Copies the code:** restated constants, lists, match tables or source text.
- **Proves the fake:** `FakeCore`, a fake harness or a fixture supplies the very result, order or acknowledgement that the
  real owner should produce.
- **Repeats proof:** the same rule at unit, integration, journey and UI level, with no level adding a failure of its own.
- **Pins the inside:** private call shapes, log wording or internal order that no user or caller depends on.
- **Test-only product code:** a parameter, getter or hook that only tests use. Seams behind `test-hooks` and injected
  clocks are fine when a real behavior needs them.
- **Promises more than it does:** the name or cited AC id says something the inputs or assertions never reach.
- **Costs too much:** seconds of real waiting, or a whole app, for a rule that a pure function decides.

## Always keep

- Security, data loss, wire protocol, state file formats and fixtures, migrations, platform differences, event order,
  packaging and release checks. Being slow or static is not a reason to remove one.
- The only proof of an acceptance criterion, and the only test that kills a mutant.
- User-approved goldens: only the user retires one.
- A test that fails today: it may have found a bug. Fix the owner.

## Evidence for each candidate

- `path::test` and the bug it would catch, or why it catches none.
- What still proves the contract, by `path::test`, after reading that test's assertions.
- AC ids that point to it (`docs/acceptance/`, `docs/ui/ACCEPTANCE.md`, `ci/test-pointer-allow.txt`).
- Whether it is the only killer of a mutant. `just mutants-diff` sees changed product code only, so after removing a test
  run cargo-mutants on the owner's file.
- Why it was added (`git log -S`), and which product seam or fixture its removal frees.

Give each one a mark: **R** retain, **F** keep the contract but repair the assertion, **C** merge into a named test,
**D** delete.

## After a change

1. Run the changed tests and the ones named as remaining proof.
2. `just e2e-coverage`, `just ui-coverage` and `just test-policy` pass; pointers name the tests that now prove each AC.
3. The mutation score of the owner's files did not drop.
4. Report marks by category, contracts kept, seams removed, and product and test lines before and after.
