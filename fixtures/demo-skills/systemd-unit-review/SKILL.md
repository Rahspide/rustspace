---
name: systemd-unit-review
description: Review a systemd unit for restart behaviour, sandboxing and clean shutdown.
---

# systemd-unit-review

Use when a service is installed as a unit and its restarts are painful.

## Checks

1. `Type` matches the process: `simple` for foreground, `notify` only when the
   program sends readiness, `forking` only for a demon that really forks.
2. `ExecStart` uses an absolute path and no shell pipeline. A pipeline hides the
   exit status and escapes `KillMode`.
3. `Restart` and `RestartSec` are set deliberately. Pair an aggressive restart
   with a start-rate limit, otherwise a crash loop floods the journal.
4. `StopTimeout` exceeds the longest clean shutdown the program needs.
5. `User`, `Group` and file permissions are explicit; no `DynamicUser` combined
   with a static state directory without ownership handling.
6. Hardening: `NoNewPrivileges`, `ProtectSystem`, `ProtectHome`,
   `PrivateTmp`, and read-write access only to the paths the service writes.
7. Environment comes from an `EnvironmentFile` with mode 0600, not from inline
   `Environment=` lines that land in the unit file.
8. `WorkingDirectory` is set when the program reads relative paths.
9. Logging goes to the journal in a form that includes the unit name and a
   stable message prefix; no unbounded log file of its own.

## Operator view

- `systemctl status` shows one meaningful line after a restart.
- `journalctl -u <unit> -b` is enough to diagnose the last failure without
  reading the application's own log location.
- The unit is enabled only if it should survive a reboot. Verify after reboot.

## Output

Report each directive changed with the reason, the hardening applied, and the
restart behaviour confirmed by a kill test.
