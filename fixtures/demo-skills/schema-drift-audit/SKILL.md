---
name: schema-drift-audit
description: Detect and reconcile differences between declared and live database schema.
---

# schema-drift-audit

Use when migrations are the source of truth but the database was changed by hand
at some point.

## Collect

1. Dump the live schema without data: tables, columns, types, nullability,
   defaults, indexes, constraints, sequences, owners.
2. Dump the schema produced by running all migrations from empty.
3. Diff the two dumps as text, then classify each difference.

## Classify

- Missing in migrations: an object created manually. It will vanish on the next
  rebuild. Add a migration that creates it, or a migration that drops it if it is
  a leftover.
- Extra in migrations: a migration that never ran, or ran partially. Check the
  migration state table before re-running anything.
- Type or default mismatch: a migration was edited after it had already shipped.
  Never edit an applied migration; add a new one.
- Index mismatch: an index added for a query that no longer exists, or dropped
  and recreated under another name.
- Owner or permission mismatch: usually environment-specific, record it as an
  operational difference rather than a migration.

## Reconcile

1. Take a backup before any change.
2. Write the missing migration idempotently: create when absent, and guard
   against existing data that violates the new constraint.
3. Test forward on a copy, then the rollback, then forward again.
4. Apply to the live database in the maintenance window stated in the change.

## Verify

- Migrations from empty produce a schema identical to production, byte for byte
  after normalising formatting.
- The migration state table has no unknown rows.
- Constraints that were added validate existing rows.

## Output

Report differences by class, migrations added, objects intentionally left for a
follow-up, and the diff command used.
