---
name: rate-limit-design
description: Design rate limits that protect the service without punishing normal clients.
---

# rate-limit-design

Use when an endpoint is expensive, public, or abused by a single caller.

## Define the unit

1. Choose the limiting key: caller identity for authenticated traffic,
   address for anonymous, account for shared credentials. Keying by address alone
   penalises everyone behind one network.
2. Choose the scope: per endpoint, per endpoint group, or global per caller.
   Start per endpoint group; per endpoint limits are easier to bypass.
3. Choose the window: a short burst allowance plus a longer sustained rate.
   A single fixed window lets a caller spend the whole budget at the boundary.

## Choose the algorithm

- Token bucket: allows bursts, memory cheap, the usual choice.
- Sliding window counter: smooth, slightly more state.
- Leaky bucket: smooth output, no bursts, good for outbound calls.

## Respond

1. Return the documented status code, a machine-readable error, and headers
   stating the limit, the remaining budget and the retry delay.
2. Never queue the request past the timeout.
3. Do not count requests rejected by validation against the budget unless abuse is
   the concern.
4. Fail open or closed deliberately when the limiter backend is unavailable, and
   write the choice down. A limiter outage must not become a service outage.

## Verify

- Two callers do not share a budget by accident.
- A burst of the allowed rate passes; one above it is rejected with a clear
  message.
- The retry delay header matches the actual wait.
- Limits are documented in the API reference next to the endpoint.

## Output

Report key, scope, window and algorithm, the response contract, and the load test
result.
