---
name: backup-restore-drill
description: Prove a backup restores into a working system, not just that it exists.
---

# backup-restore-drill

Use on a schedule, and whenever the data model or backup tooling changes.

## Prepare

1. List what is backed up: database, object storage, configuration, secrets
   references. Anything not on the list is not backed up, regardless of intent.
2. Record the expected restore time and the acceptable data loss window. These
   two numbers decide the backup frequency and the drill scope.
3. Restore into an isolated environment with the same major versions as
   production. A restore onto a different engine version proves nothing.

## Drill

1. Take the newest backup, not a hand-picked good one.
2. Restore from scratch into an empty target. No partial pre-seeding.
3. Start the application against the restored data and run a read-only smoke
   check: the newest record exists, counts match within the expected window,
   authentication works.
4. Compare row counts or object counts against the source at backup time, and
   state the acceptable delta.
5. Time each step. The total is the number that goes into the runbook.
6. Destroy the isolated environment afterwards; keep the timing report.

## Failure handling

When the drill fails, do not patch production tooling mid-drill. Record the
failing step, the error, and the gap in coverage. A backup that has never been
restored is a hypothesis.

## Verify

- Restore completed inside the expected time.
- Data loss is inside the declared window.
- The application started without manual repair.
- Encryption keys or credentials needed for restore were available without the
  production host.

## Output

Report backup age, restore duration, data delta, the smoke check result, and the
steps that needed manual intervention.
