---
name: naming-consistency-pass
description: Align names across a codebase so the same concept stops having three names.
---

# naming-consistency-pass

Use when readers cannot tell whether two names mean the same thing, or a rename in
one layer did not reach the others.

## Build the vocabulary

1. Collect the nouns the domain uses: in code, schema, API, UI copy and errors.
2. Group synonyms. Each group has one concept and one canonical term.
3. Flag conflicts: a name used for two different concepts is worse than two names
   for one and must be fixed first.

## Choose the canonical term

- Prefer the term a domain expert uses, not the one that is easiest to type.
- Prefer the term already used in the public contract if the contract cannot
  change.
- State the grammatical class: noun for a value, verb phrase for an operation,
  adjective for a predicate. Inconsistent classes produce names like
  `userManager.process()` that mean nothing.
- Keep casing conventions per language and layer; consistency is about words, not
  letters.

## Apply

1. Rename in one layer at a time: domain, then persistence, then API, then UI.
   Widening the vocabulary in the middle of a rename is how migrations stall.
2. Do not rename a public API field without a deprecation path.
3. Update documentation, examples, log messages and error strings in the same
   change. Stale names in errors teach users the wrong vocabulary.
4. Add a short glossary to the project docs; the next contributor will otherwise
   invent a fourth synonym.

## Verify

- No build or test reference to an old name remains.
- Search for each discarded synonym returns nothing outside the changelog.
- The glossary matches the schema and the API reference.

## Output

Report concepts grouped, canonical terms chosen, renames applied per layer, and
names left inconsistent with the reason.
