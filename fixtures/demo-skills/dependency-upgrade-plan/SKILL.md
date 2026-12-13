---
name: dependency-upgrade-plan
description: Plan a multi-version dependency upgrade with a reversible order of steps.
---

# dependency-upgrade-plan

Use when a library is several major versions behind and the changelog has no jump
path.

## Prepare

1. Read the release notes for every skipped major version. Collect breaking
   changes into one list and deduplicate overlaps.
2. Statement of the target: exact version, and the reason for stopping there.
3. Record the test suite baseline: what passes now, what already fails. Without
   the baseline, every new failure is ambiguous.
4. Check the runtime and language version requirements of the target version and
   whether they conflict with other pinned dependencies.

## Order

1. Upgrade in steps no larger than one major version. Walking through the
   intermediate versions costs a day; skipping them costs a week.
2. Do the mechanical renames and removals first, before behaviour changes.
3. Land each step as its own change, with the suite green, so a bisect later
   identifies the culprit.
4. Handle transitive conflicts by pinning deliberately, and keep the pin in one
   file that a reviewer can see.

## Risk

- For each breaking change, name the code that must adapt and whether a
  compatibility shim exists.
- If a shim exists, use it for the first step and remove it within a stated
  window; a permanent shim is a second code path.
- Keep the old lockfile available until the last step merges.

## Verify

- Baseline failures are identical to pre-upgrade failures.
- Deprecation warnings from the library are gone or explained.
- The packaged artefact runs, not only the test suite.
- Rollback is a single revert because each step is separate.

## Output

Report the target version, breaking changes with their code impact, steps landed,
remaining steps, and the rollback command.
