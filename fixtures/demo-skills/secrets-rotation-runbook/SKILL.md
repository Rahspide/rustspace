---
name: secrets-rotation-runbook
description: Rotate a credential across services without downtime or a broken deploy.
---

# secrets-rotation-runbook

Use when a key, token or certificate must be replaced because of expiry,
suspected exposure or a policy interval.

## Before touching anything

1. Inventory consumers: which services read this credential, from env, file,
   vault or config map, and which of them can reload without a restart.
2. Confirm multi-key overlap: the issuer must allow two valid credentials at
   once, or rotation needs a maintenance window. State which case applies.
3. Take a backup of the current value in the secret store's own versioning, not
   in the repository.
4. Write the rollback step before the rotation step. Rollback is: point the
   consumers back at the previous version and restart the ones that need it.

## Rotation

1. Issue the new credential alongside the old one.
2. Write it to the secret store as a new version; keep the old version readable.
3. Roll consumers in dependency order: leaf services first, then shared
   middleware, then anything that signs or validates.
4. Verify each consumer with a real request, not only a health check.
5. Revoke the old credential only after every consumer reports the new version
   in its logs or status endpoint.
6. Remove the old version from the store when the overlap window closes.

## Proving it

- Every consumer reports the new fingerprint.
- The old credential fails when used directly; keep that as a test.
- No process still holds the old value in memory: restart the ones that cache
  at boot.

## Notes

Never print a secret value in a ticket, a commit or a chat. Refer to versions and
fingerprints. Rotate inside one ownership boundary; a rotation that needs two
teams is a change request with a schedule.
