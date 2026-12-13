---
name: log-retention-policy
description: Set log retention that satisfies debugging needs without exhausting disk.
---

# log-retention-policy

Use when disk usage grows without a bound, or when logs disappear before an
incident is understood.

## Decide

For each log stream answer: how long is it useful, who may read it, does it
contain personal data, and must it be retained for an audit obligation. The
shortest answer that still covers the incident response window wins.

## Configure

1. Rotate by both size and time. Size alone keeps a noisy day forever; time alone
   lets a burst fill the disk in an hour.
2. Compress on rotation and age out compressed files by count as well as by date.
3. Keep a separate, shorter retention for debug-level streams.
4. Journald: set `SystemMaxUse` and `MaxRetentionSec` explicitly; the default is
   a share of the filesystem, which is not a policy.
5. Application logs written to files must be reopened on rotation; a process
   holding the old descriptor writes to a deleted inode and loses data.
6. Alert on free-space percentage, not on absolute gigabytes.

## Privacy

Redact tokens, session identifiers, full request bodies and personal fields at
the logger, not during rotation. Retention of sensitive data should be measured
in days, not months.

## Cleanup

Delete by policy with a dry run first: list the files that would be removed, count
them, then remove. Never delete a log path that a running service holds open
without restarting it afterwards.

## Verify

- Rotation runs on schedule and the new file is written by the service.
- Total usage stays inside the declared budget after a simulated burst.
- A search for a two-week-old incident still returns results for the streams that
  matter.

## Output

Report the streams found, the policy per stream, disk budget, and the cleanup
performed with the count of files removed.
