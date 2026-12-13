---
name: adr-writing
description: Record an architecture decision with its context, options and consequences.
---

# adr-writing

Use when a choice constrains future work: storage engine, sync versus async
boundary, vendor library, data ownership, public contract shape.

## Shape

Title: one line naming the decision, in the past tense of the outcome.
Status: proposed, accepted, superseded by a link, or rejected.
Context: the forces that made a choice necessary, in neutral language. Include
the constraint that rules options out, such as a fixed deployment target or an
existing data set that cannot move.
Decision: the chosen option, one paragraph, no hedging.
Options considered: at least two, each with the reason it lost. An ADR with one
option is a press release.
Consequences: what becomes easy, what becomes hard, what is now expensive to
change, what monitoring or migration it forces.

## Rules

- One decision per record. Split coupled decisions and link them.
- Never edit an accepted record to change its decision. Supersede it and link
  both directions.
- Write the alternatives from the position of someone who preferred them.
- Dates and authors are part of the record; omit personal data beyond the name
  of the role that decided.
- Keep it short enough to read during review. If it needs a diagram, link one.

## Verify

- A reader who missed the discussion can reconstruct why the losing options
  lost.
- The consequences section names a real cost, not only benefits.
- The record links the change that implements it.

## Output

Return the record, the options with their rejection reasons, and the cost you
expect to pay in the next two quarters.
