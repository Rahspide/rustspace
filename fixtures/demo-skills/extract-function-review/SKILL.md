---
name: extract-function-review
description: Split an oversized function along real seams instead of arbitrary line counts.
---

# extract-function-review

Use when a function needs a comment to navigate, or a reviewer cannot review it in
one pass.

## Find the seams

1. Mark the phases: parse, validate, decide, persist, respond, log. Each phase is
   a candidate boundary.
2. Mark the inputs each phase reads from the outer scope. A phase that touches
   half the locals is not a seam yet.
3. Extract by meaning first: one function per decision with a name a reader can
   trust. Line count is an outcome, not a criterion.
4. A block used once is still worth extracting if it hides detail from a reader
   following the main path.

## Extract

1. Choose a name that states the effect, not the mechanics. If the name needs
   "and", the block is two blocks.
2. Pass inputs explicitly. No closure over mutable state, no reaching for a field
   of the enclosing object.
3. Return a value or a small struct. Multiple output parameters are a sign the
   block does two things.
4. Keep the extracted function pure where the surrounding code allows it; keep
   side effects at the call site.
5. Do not extract a wrapper that only forwards arguments. That adds a hop without
   information.

## Review the result

- Each function reads top to bottom without jumping.
- The original function reads as a summary of the operation.
- Error handling is not duplicated: a single place decides and returns.
- Tests still pass unchanged, and new unit tests cover the extracted decisions.

## Verify

- Diff shows only moves and renames plus the new signatures; no behaviour change.
- Coverage of the extracted unit is measured, not assumed.
- No function reached a parameter list longer than the project already tolerates.

## Output

Report functions extracted, their responsibility, leaked state that had to be
resolved, and any seam left in place with a reason.
