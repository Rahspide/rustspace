---
name: integration-test-fixtures
description: Build reusable fixtures for integration tests without shared mutable state.
---

# integration-test-fixtures

Use when integration tests duplicate setup code, or fight each other over a
shared database, port or temporary directory.

## Rules

- One fixture owns one resource. The fixture that starts a service stops it.
- Name per test, not per constant: schemas, buckets, queues and temp dirs get
  the test id in their name.
- No module-level global clients. The fixture hands a handle to the test.
- Prefer creation over truncation: create a fresh schema and drop it after the
  test. Truncating a shared table leaks state and hides ordering bugs.
- A fixture returns data. If setup has a side effect the test relies on, that
  side effect belongs in the assertion, not in the fixture.

## Steps

1. List every external resource the suite touches: database, cache, queue, file
   system, network port, clock.
2. Write one fixture per resource. Acquire, yield, release in `finally`, and
   fail loudly when acquisition fails instead of skipping the test.
3. Pick a scope that matches cost: per test for anything mutable, per session
   only for immutable reference data.
4. Replace hard-coded ports with an ephemeral port that the fixture reports.
5. Replace hard-coded paths with a directory the test owns.
6. Run the suite in file order, then reversed. Run one test alone. Compare.

## Checks

- A single test passes when executed by itself.
- Two runs in one process give the same result.
- No test reads a row another test wrote.
- Cleanup still runs when an assertion fails mid-test.
- A leaked resource shows up as a unique-name collision, not as silent reuse.

## Output

Report fixtures added, the resource each owns, and every test still depending on
shared state.
