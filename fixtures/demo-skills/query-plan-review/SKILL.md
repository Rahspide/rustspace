---
name: query-plan-review
description: Read a query plan to find the scan that makes the query slow.
---

# query-plan-review

Use when a query is slow, a page load regressed, or a new index is proposed.

## Measure first

1. Capture the query text as the application sends it, with parameters, not as
   written in the source.
2. Measure on a data set with realistic size and distribution. A plan on ten rows
   proves nothing.
3. Take the plan with runtime statistics, and record the wall-clock time and rows
   returned alongside it.

## Read the plan

1. Find the largest cost node and the widest gap between estimated and actual
   rows. A bad estimate is a statistics problem before it is an index problem.
2. A sequential scan is correct for a small table or a large fraction of rows.
   Do not add an index to remove it without checking selectivity.
3. Look for repeated scans of the same table inside a loop, and for a join order
   that materialises the larger side first.
4. Check function calls on indexed columns in the predicate: they disable the
   index unless a matching expression index exists.
5. Check implicit casts between mismatched types.
6. Check sorting and grouping that spills to disk; raise the working memory only
   after the row estimate is fixed.

## Fix

- Update statistics, then re-measure. Many slow plans disappear here.
- Add a composite index matching equality columns first, then the range column,
  then the ordering. Verify the plan uses it and that write cost is acceptable.
- Rewrite a correlated subquery as a join when the plan repeats it.
- Paginate with a keyset predicate rather than a large offset.

## Verify

- The new plan shows the expected node and fewer rows read.
- Timing improves on the realistic data set, measured more than once.
- No other frequent query lost its index or regressed.

## Output

Report the query, plan before and after, the change, and the measured timings.
