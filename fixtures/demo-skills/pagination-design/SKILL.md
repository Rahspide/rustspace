---
name: pagination-design
description: Choose and implement pagination that stays correct under concurrent writes.
---

# pagination-design

Use when a list endpoint returns an unbounded collection or paginates by offset
over data that changes.

## Choose the mode

- Offset pagination: acceptable for small, mostly static sets where the UI shows
  page numbers. It skips and duplicates rows when items are inserted or deleted
  during a walk.
- Keyset pagination: the default for feeds and exports. Stable under writes,
  costs an index on the sort key.
- Cursor pagination: keyset with an opaque token. Use it when clients must not
  build keys themselves, and keep the token signed or at least validated.

## Rules

1. Always bound the page size and cap the maximum a client can request.
2. Define a total ordering. A sort key that is not unique makes keyset pages
   skip rows; add a tiebreaker such as the id.
3. Return a next cursor, not a page number, and be explicit that an empty page
   with no cursor is the end.
4. Never expose the raw primary key as a cursor if it leaks volume or ordering
   intent; encode and sign it.
5. Document the sort order and the stability guarantee. "Default order" without
   a definition is a bug report waiting to happen.
6. Export endpoints use the same mechanism with a longer-lived cursor.

## Verify

- Walking every page yields each row exactly once, with concurrent inserts and
  deletes running during the walk.
- The last page is identifiable without an extra request that returns nothing.
- The query plan uses the index for the sort key, and the plan does not degrade
  with depth.
- A client passing a malformed or expired cursor gets a clear error, not a 500.

## Output

Report the mode chosen, the ordering and tiebreaker, the index added, and the
concurrent-write test result.
