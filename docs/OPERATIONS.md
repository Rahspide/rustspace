# Operations

## Installation and units

`deploy/cutover.sh` only prints a reminder; it does not install or enable anything. Build with `cargo build --release`, place the binary at `~/.local/bin/skillrouter`, review the unit files and their paths, copy chosen units to `~/.config/systemd/user/`, run `systemctl --user daemon-reload`, then explicitly enable the intended services and timers. Set environment in user unit overrides. Do not enable both dashboard listeners on the same address.

- `skillrouter.service`: `serve` (MCP and dashboard).
- `skillrouter-dashboard-local.service`: dashboard only at `127.0.0.1:7789`.
- `skillrouter-index.timer`: index every 5 minutes, first 2 minutes after boot.
- `skillrouter-evolve.timer`: `evolve --drain` every 30 minutes, first 5 minutes after boot; never applies.
- `skillrouter-metrics.timer`: metrics and UDP StatsD at `127.0.0.1:8125` every 60 seconds, first after 60 seconds.
- `skillrouter-parity.timer`: intended six-hourly baseline comparison plus boot run and randomized delay. Its checked-in `OnCalendar` is split across two lines; validate with `systemd-analyze verify` and correct locally before enabling. The parity service expects the harness and baseline at its configured paths.

## Metrics and parity

`skillrouter metrics` prints one Prometheus text block. `skillrouter metrics --statsd HOST:PORT` also sends UDP metrics. The harness requires an explicitly captured baseline:

```bash
python3 tools/parity.py capture --endpoint http://127.0.0.1:8081/mcp --out baseline.json
python3 tools/parity.py compare --baseline baseline.json --endpoint http://127.0.0.1:8081/mcp --report report.md
```

Compare writes Markdown and JSON; exit 0 means within thresholds, 1 regression, 2 inconclusive. Optional `--history-dir` retains timestamped reports with `--keep`.

## Backup and rollback

Back up the three SQLite databases consistently (SQLite backup API or stopped writers), skill roots and evolution staging. Before an apply inspect its action and validation. FIX creates a timestamped file backup; restoring it does not roll back database lineage. For a full rollback stop writers, restore a mutually consistent snapshot of databases and files, and reindex. Apply is always an explicit operator action, never a timer action.
