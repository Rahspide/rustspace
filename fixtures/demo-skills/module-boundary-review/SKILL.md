---
name: module-boundary-review
description: Check that module dependencies follow the intended direction and stay acyclic.
---

# module-boundary-review

Use when a module imports something it should not, or a cycle forces a workaround.

## Map

1. Write down the intended layering: which modules may depend on which. If this
   does not exist, derive it from the imports and propose it for confirmation.
2. Draw the actual edges from imports. Include dynamic imports, plugin registries
   and anything wired by configuration.
3. Find cycles and upward edges. A cycle between two modules always means one
   responsibility sits in the wrong place.

## Diagnose

- Upward dependency: a lower layer knows about a higher one to call back. Replace
  with an interface declared by the lower layer and implemented by the upper one.
- Shared mutable state across a boundary: move it behind the owning module's API.
- Leaked internal types in a public signature: the boundary is nominal only.
- A utility module everyone imports: either it is a real shared module with an
  owner and a policy, or it is a dumping ground. Say which.

## Fix

1. Break cycles before moving code. Invert one edge; do not delete the edge.
2. Move the responsibility to the module that owns the data, not the one that
   happens to use it most.
3. Publish a narrow interface and keep the implementation internal.
4. Add an automated check that fails on a forbidden import, so the boundary
   survives the next change.

## Verify

- The dependency graph is acyclic and matches the intended layering.
- The forbidden-import check fails when you deliberately add one.
- No module gained a dependency it should not have during the fix.
- Public interfaces expose only types the boundary allows.

## Output

Report the intended layering, violated edges, cycles broken, the check added, and
dependencies left in place with justification.
