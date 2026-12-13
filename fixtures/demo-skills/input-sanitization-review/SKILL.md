---
name: input-sanitization-review
description: Review validation and escaping of untrusted input at trust boundaries.
---

# input-sanitization-review

Use when data crosses a boundary: HTTP handler, message consumer, file import,
webhook, CLI argument.

## Find the boundary

Every boundary has one place where untrusted bytes become typed values. Validate
there once and let the rest of the code trust the type. Scattered checks are a
sign the boundary is missing.

## Checks

1. Validate shape first: type, length, range, allowed characters, allowed enum
   values. Reject unknown fields instead of ignoring them.
2. Validate before use, not after storage. A value that reached the database
   unvalidated is already the bug.
3. Escape at the sink, not at the source: parameterize SQL, escape HTML at
   render, quote shell arguments, encode path segments. Storing escaped data
   breaks every other consumer.
4. Never build a query, command or path by concatenation.
5. Path inputs resolve and then must stay inside the allowed root; reject `..`,
   absolute paths and symlink escapes.
6. Size limits are enforced before parsing, not after allocating.
7. Unmarshal into a strict schema; a permissive map of maps hides the contract.
8. Errors returned to the caller describe the rule, not the internals.

## Tests

Add one case per rejected rule, one for the worst accepted input at the size
limit, and one that proves an injection payload stays inert data. Test the
rejection message; it is part of the contract.

## Output

Report the boundary, the validation added, sinks that still escape nowhere, and
the tests covering each rule.
