---
name: openapi-contract-review
description: Review an API specification against the implementation and its consumers.
---

# openapi-contract-review

Use when a schema change ships, or a client reports a field that does not exist.

## Compare

1. Generate or read the served schema and diff it against the committed one. A
   committed file nobody generates from is documentation, not a contract.
2. For each operation compare: path, method, parameters and their location,
   request body shape, required fields, response shapes per status code, error
   shape.
3. Check nullability and optionality separately. A nullable field that clients
   read as always present is a breaking change when it is null.
4. Check enum values. Adding a value is breaking for clients that switch
   exhaustively; state the rule the project uses.
5. Check formats: dates, identifiers, money, pagination cursors.

## Breaking changes

Treat as breaking: removing a field, renaming one, tightening validation,
changing a type, making an optional field required, removing a status code,
changing the error shape, changing default pagination size.

Adding an optional request field or a response field is compatible only if
clients ignore unknown fields; verify that claim before relying on it.

## Verify

- The schema validates, and a linter reports no unresolved references.
- Every example in the schema is valid against its own schema.
- At least one generated client or contract test uses the schema and passes.
- The error responses are described and match what the server actually returns
  for a bad request, an unauthenticated call and a missing resource.

## Output

Report schema diff by operation, breaking entries with the migration note, and
any endpoint the schema omits.
