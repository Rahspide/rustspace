---
name: changelog-curation
description: Turn a raw commit range into a changelog readers can act on.
---

# changelog-curation

Use when preparing a release entry from a range of commits or merged changes.

## Collect

1. Fix the range: last released tag to the release commit.
2. Read the commits, not only their subjects. Subjects lie about scope.
3. Drop internal noise: reformatting, dependency lockfile bumps that change
   nothing visible, test-only changes, revert pairs that cancel out.

## Group

Use four headings and keep them in this order: Breaking, Added, Changed, Fixed.
A change may appear once. If it fits two groups, it is probably two changes.

Write each line as an effect on the reader: what they can now do, what stops
working, what they must do before upgrading. Name the endpoint, flag, file or
command. Link the change when a tracker exists.

## Breaking changes

State the old behaviour, the new behaviour, and the migration step. If a
deprecation is announced, state the removal version. Breaking entries go first
and are never buried in "Changed".

## Voice

- Past tense for what shipped, imperative for what the reader must do.
- No "various improvements", "minor fixes", "code cleanup". Either name the
  change or leave it out.
- No marketing. No emoji headings.

## Verify

- Every entry traces to at least one commit in the range.
- Every breaking entry has a migration instruction.
- Version and date match the tag.
- A reader on the previous version can decide whether to upgrade after reading
  the first three lines.

## Output

Give the draft entry, the commits counted, and the commits deliberately omitted
with a one-word reason each.
