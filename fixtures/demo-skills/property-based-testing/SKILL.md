---
name: property-based-testing
description: Replace example-based tests with properties where invariants are clearer than cases.
---

# property-based-testing

Use when a function has a rule that holds for every input, and today you are
writing one example per rule.

## Find the properties

- Round trip: encode then decode returns the original value.
- Idempotence: applying twice equals applying once.
- Invariance: reordering input does not change output for unordered results.
- Monotonicity: a larger input never produces a smaller result.
- Bounds: output length, size or range stays inside a stated limit.
- Equivalence: the fast path and the reference path agree.

## Write the test

1. State the property as one assertion over generated values, not a loop over
   hand-written cases.
2. Constrain the generator to the input domain the function promises. A
   generator that emits values the function rejects tests nothing.
3. Keep a shrinking-friendly shape: fail with both the input and the seed.
   Print the seed unconditionally so a failure can be replayed.
4. Count the examples down for slow generators; a property with ten well-chosen
   cases beats a thousand random ones that time out.

## Keep example tests

Properties cover the general rule. Keep explicit examples for documented edge
cases, error messages and anything a reader learns from. Replace only the
examples that were standing in for a property.

## Watch for

- A property so weak it cannot fail. Mutate the implementation once and confirm
  the test goes red; if it stays green, the property is decorative.
- Generators that never reach the interesting region, such as only small
  integers or only valid unicode.
- Flaky properties caused by time, locale or hash ordering. Constrain them
  explicitly.

## Output

List properties added, the domain each generator covers, and the mutation you
used to prove the property can fail.
