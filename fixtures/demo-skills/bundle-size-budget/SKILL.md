---
name: bundle-size-budget
description: Set and enforce a front-end bundle budget with evidence per dependency.
---

# bundle-size-budget

Use when first load is slow, or before adding a dependency to a browser bundle.

## Baseline

1. Build production output and record the compressed size per entry point and
   per route chunk. Uncompressed numbers are not a budget.
2. Record the initial load graph: what the first screen downloads before it is
   interactive.
3. Set a budget number and a change threshold. A budget without a threshold is a
   trend line, not a gate.

## Find the weight

- Sort modules by compressed size. The top five usually explain most of the
  total.
- Check for duplicate versions of the same library pulled by two dependencies.
- Check for whole-library imports where a single function is used.
- Check for server-only code, test fixtures and locale data in the client graph.
- Check polyfills for browsers outside the support matrix.

## Reduce

1. Remove before replacing. An unused dependency is the cheapest win.
2. Split by route so the first screen does not pay for the settings page.
3. Load heavy widgets lazily, on interaction or on visibility, with a real
   fallback.
4. Prefer platform features over a library when the platform support matches the
   stated matrix.
5. Keep a per-dependency justification: which feature, which alternative was
   rejected, and its cost in compressed bytes.

## Verify

- Build output shows the new size next to the budget.
- The gate fails when the budget is exceeded, and the failure message names the
  module that grew.
- First-load time measured on a throttled profile improves or holds.

## Output

Report baseline, top contributors with sizes, changes applied, new total, and the
gate configuration.
