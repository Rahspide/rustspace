---
name: etl-idempotency-review
description: Make a data pipeline safe to rerun after a partial failure.
---

# etl-idempotency-review

Use when a load job can fail halfway, or a retry has ever duplicated rows.

## Ask three questions

1. What identifies a record across runs? Natural key, stable hash of the source
   row, or source sequence. If the loader cannot name it, it cannot be
   idempotent.
2. What happens on a second run of the same batch? It must converge to the same
   state, not append.
3. How does the job know a batch completed? A watermark, a status row, or an
   atomic swap. Without one, retries are guesses.

## Patterns

- Upsert on the natural key, with an explicit conflict rule. Do not rely on the
  source being duplicate-free.
- Write each batch into a staging table keyed by batch id, validate, then merge
  in one transaction. A failed merge leaves the target untouched.
- Delete-and-insert inside one transaction for small dimensions; do not truncate
  a table that readers can see mid-window.
- Keep the source watermark in the same transaction as the load. A watermark
  written before the data commits loses rows on failure.
- Bound retries and make the retry interval longer than the longest batch.

## Checks

- Run the same batch twice: row counts and checksums are identical.
- Kill the job mid-batch, rerun: no duplicates, no missing rows.
- Run two workers on the same partition: only one wins, the other exits cleanly.
- Schema evolution in the source does not silently drop columns; unknown columns
  fail the load with a message.

## Output

Report the key chosen, the staging strategy, the failure test performed, and any
pipeline step that remains non-idempotent with the reason.
