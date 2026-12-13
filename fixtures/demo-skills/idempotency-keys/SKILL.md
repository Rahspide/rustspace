---
name: idempotency-keys
description: Make a mutating endpoint safe to retry with an idempotency key.
---

# idempotency-keys

Use for endpoints that create resources or money-like effects, where a client
retry must not duplicate work.

## Contract

1. The client sends a key with the request. The key is opaque, unique per logical
   operation, and reused only for retries of that operation.
2. The server stores the key with a fingerprint of the request: method, path and
   body hash.
3. First request: perform the operation, store the key with the response.
4. Retry with the same key and the same fingerprint: return the stored response,
   including the original status code.
5. Retry with the same key and a different fingerprint: reject with a conflict
   error. Silently serving the old response hides a client bug.
6. Concurrent requests with the same key: one wins, the other waits or is
   rejected. Use an insert-if-absent on the key as the lock.

## Storage

- Persist keys in durable storage, scoped to the account, with a retention
  window longer than any client retry policy.
- Store the response body and status, not just a flag.
- Expire keys on a schedule; an unbounded table becomes a slow lookup.

## Verify

- Two identical requests create one resource.
- A request with an altered body and the same key returns a conflict.
- A retry after the first response was lost returns the original payload.
- Client retries with backoff stop after the documented attempt count.

## Output

Report the endpoint, key scope, storage, retention, conflict behaviour, and the
test proving a double submit creates one resource.
