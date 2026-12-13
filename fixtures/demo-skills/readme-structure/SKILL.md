---
name: readme-structure
description: Rewrite a project README so a new reader can run it in ten minutes.
---

# readme-structure

Use when a README opens with architecture prose and never states how to run the
thing.

## Order

1. One sentence: what this is and who it is for.
2. Status line: stable, experimental or archived, and the supported platform.
3. Quick start: the shortest path from clone to a working local instance.
   Prerequisites, one command, one expected output line.
4. Configuration: table of variables, defaults and whether each is required.
5. Usage: the two or three operations most people perform, with real commands.
6. Operations: how to check health, where logs go, how to stop cleanly.
7. Troubleshooting: the failures a newcomer actually hits, with the fix.
8. Development: how to run tests and lint, if the reader may change the code.
9. License and contributing, linked rather than inlined.

## Rules

- Every command block is copy-pasteable and was run as written. No placeholders
  without a visible `<angle-bracket>` marker.
- No section assumes the reader read an earlier one to understand a command.
- Prefer a table over a paragraph for anything enumerable.
- Delete badges that do not render, links to removed tools, and screenshots of
  an interface that changed.
- Move deep design discussion to a separate document and link it.

## Verify

Run the quick start on a clean machine or container. Follow only the README.
Every failure you hit is a README defect, not user error.

## Output

Report the new section order, the commands you executed, and any claim you could
not verify.
