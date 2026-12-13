---
name: authz-review
description: Check that every sensitive operation authorizes the caller on the server.
---

# authz-review

Use when adding an endpoint, a background job or a UI action that reads or
changes data owned by someone.

## Model

Write down three things before reading code: who can call this, whose data may
it touch, and what decision must be made at request time. Ambiguity here is the
defect; the code only reflects it.

## Checks

1. Authorization is enforced server-side. Hiding a button is not a control.
2. The subject comes from the authenticated session, never from a request body,
   query parameter or header the client controls.
3. Object access checks ownership or membership per object, not only per role.
   "Can read invoices" is not "can read invoice 8812".
4. Every code path reaches the check: early returns, bulk endpoints, batch jobs,
   export routes, websocket handlers and internal admin variants.
5. Deny by default. A missing rule must reject, not allow.
6. Tenant scoping is applied in the query, not filtered after the fetch.
7. Errors do not distinguish "not found" from "not yours" for unauthenticated
   callers.
8. Role and permission changes take effect without a re-login, or the document
   says why a token lifetime bounds staleness.

## Tests

For each sensitive operation add a negative test: caller without the permission
gets 403, caller with the permission but wrong object gets the same 403/404 as a
missing object, and the owner succeeds. A test suite that only proves the happy
path does not cover authorization.

## Output

Report operation, subject source, the check that protects it, the path that
bypassed it, and the negative tests added.
