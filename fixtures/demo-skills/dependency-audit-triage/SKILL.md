---
name: dependency-audit-triage
description: Triage dependency vulnerability reports by reachability instead of raw counts.
---

# dependency-audit-triage

Use when an audit job starts failing or a report lists hundreds of advisories.

## Triage order

1. Confirm the report is fresh: the lockfile it scanned must be the lockfile
   the build uses. A stale lockfile produces noise, not findings.
2. Separate direct from transitive. Only direct dependencies can be upgraded
   deliberately; transitive ones move by upgrading a parent.
3. For each finding, answer three questions: is the vulnerable code path
   reachable from our code, is the input attacker-controlled, is the dependency
   in the production artifact rather than a build or test tool.
4. Rank: reachable and attacker-controlled first, then reachable but internal
   only, then not reachable, then not shipped.

## Act

- Fixed version available: upgrade the direct dependency, run the tests, note
  the advisory id in the commit message.
- Fix requires a major bump: open a tracked item with the migration cost, apply
  a compensating control in the meantime, and record why the exposure is
  accepted.
- No fix: pin away from the broken range if a compatible version exists,
  otherwise document the exposure and the date it is re-evaluated.
- Never add a blanket ignore rule for a whole advisory class. Ignore single ids
  with a reason and an owner.

## Report shape

For each entry: package, current version, advisory id, severity as shipped,
reachability verdict, action, and date re-checked. Sum the counts at the top:
direct, transitive, reachable, accepted.

## Output

Give the counts, the upgrades applied, and the accepted exposures with reasons.
