---
name: runbook-authoring
description: Write an operational runbook someone can follow at three in the morning.
---

# runbook-authoring

Use when an alert, a scheduled operation or a recovery procedure needs a written
procedure.

## Structure

1. Trigger: the alert name, the symptom a human notices, and how urgent it is.
2. Impact: what is degraded, for whom, and what is not affected.
3. Prerequisites: access, credentials location, tools, and the command to
   confirm each is working.
4. Diagnose: ordered checks that split the problem space. Each check states what
   a healthy and an unhealthy result look like.
5. Act: numbered steps for each diagnosed cause. One command per step, with the
   expected output.
6. Verify: how to confirm the service is healthy after the fix, beyond the alert
   clearing.
7. Escalate: who to reach, with which facts, and after how long.
8. Follow-up: what to record and which cleanup is needed.

## Rules

- Write for a tired reader: short sentences, explicit paths, no pronouns for
  services.
- Every command is copy-pasteable, with the substitution points marked.
- Destructive steps carry a warning and a backup step immediately before.
- State the blast radius of each action.
- No step refers to "the usual process" or to tribal knowledge.
- Include the rollback for each changing step.

## Rehearse

Run the runbook against a non-production instance with someone who did not write
it. Fix every place they hesitated. Time the procedure and put the duration in
the runbook.

## Output

Deliver the runbook, the rehearsal result, the gaps found, and the alert that
should link to it.
