---
name: dead-code-sweep
description: Remove unreachable code safely, with evidence per candidate.
---

# dead-code-sweep

Use when a codebase carries code nobody calls and every change is slower than it
should be.

## Identify

1. Static search for references first: direct calls, dynamic imports, string
   lookups, reflection, configuration keys, templates, migrations.
2. Treat these as alive until proven otherwise: public API entry points, exported
   modules, handlers named in configuration, code invoked by a scheduler, code
   used by tests of a dependent project.
3. For each candidate record the evidence: no references, no dynamic access, no
   configuration entry.

## Remove

1. Remove in small batches, one concern per change, so a revert is cheap.
2. Delete tests of removed code in the same change. A test for dead code keeps it
   alive.
3. Delete related configuration, documentation and examples in the same change,
   or note them for a follow-up.
4. Watch for a candidate that only looks dead because a feature flag is off in
   the primary environment. Check every environment's configuration.

## Verify

- The project builds and the full test suite passes.
- No new warnings about unused imports or unreferenced symbols remain.
- Packaging does not reference removed paths; run the packaging step, not only
  the compile step.
- Grep after removal finds no stale mentions in docs, scripts or deployment
  manifests.

## When unsure

Mark the symbol deprecated with a date and a replacement instead of deleting.
Deleting something that a downstream consumer uses is worse than one release of
extra warnings.

## Output

Report candidates found, removed, kept with a reason, and the checks run.
