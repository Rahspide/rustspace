---
name: flaky-test-triage
description: Isolate nondeterministic tests and decide whether to fix, quarantine or delete them.
---

# flaky-test-triage

Use when a test passes and fails on unchanged code, or a suite disagrees between
runs.

## Triage

1. Reproduce before theorising: run the suspect test 20 times in the same
   process, then 20 times in fresh processes.
2. Classify the cause. Most flakes are one of: unseeded randomness, wall-clock
   or timezone dependence, ordering between tests, shared mutable state, network
   or filesystem timing, an unawaited async task, a genuine race in the product.
3. Only the last category is a product bug. The rest are test defects and must
   be fixed in the test.
4. Never retry your way to green. A retry loop converts a visible defect into an
   intermittent one.

## Fix by cause

- Unseeded randomness: inject a seed, print it on failure, replay that seed.
- Time dependence: inject a clock or freeze time at the boundary; never sleep
  for a duration the test assumes.
- Ordering: make each test create what it reads, or sort the collection under
  assertion.
- Shared state: give the test its own namespace; see `integration-test-fixtures`.
- Async: await the completion signal the code already exposes; poll a condition
  with a deadline instead of sleeping a constant.
- Real race: reduce it to a deterministic reproduction, fix in the product, keep
  the reproduction as a regression test.

## Quarantine

If the cause cannot be found in one pass, mark the test skipped with a tracking
reference and an expiry date, keep it in the suite, and add the breakage to the
release notes. A silently deleted test is worse than a quarantined one.

## Output

State the cause class, the change that removes it, and the command proving the
test is stable across repeated runs.
