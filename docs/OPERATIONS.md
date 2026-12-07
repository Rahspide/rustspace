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

## Judged parity timer

Configure the six-hour parity service to run `judged --golden /home/user/.local/share/opencode/skill-search/golden-v2-pool.json` with its endpoint, report and history paths. This change does not update the installed unit. Extend the judged pool when a report lists unjudged candidates; that verdict is inconclusive.

## Backup and rollback

Back up the three SQLite databases consistently (SQLite backup API or stopped writers), skill roots and evolution staging. Before an apply inspect its action and validation. FIX creates a timestamped file backup; restoring it does not roll back database lineage. For a full rollback stop writers, restore a mutually consistent snapshot of databases and files, and reindex. Apply is always an explicit operator action, never a timer action.

## Container deployment

compose can build `compose.yml` from the git host as `rustspace:latest`. Supply a host-local `.env` containing `SKILLROUTER_LLM_KEY`; it is not tracked or built into the image. compose must provision the file in the checked-out project directory before rendering. The named `/data` volume is writable by UID 65534; existing volumes and imported SQLite snapshots must be owned by that UID. The five host skill roots are read-only and must be traversable by UID 65534, including symlink targets. Run `docker compose run --rm skillrouter skillrouter index` initially and schedule reindexing separately; `serve` does not index. Import consistent SQLite backups into the volume if retaining history. The standalone `/search` page is available; the full dashboard requires a separately supplied `SKILLROUTER_DASHBOARD_DIST` mount. Host services referenced through `host.docker.internal` must listen on a Docker-reachable address, not only host loopback. Ports 8081 and 7788 conflict with existing listeners; coordinate cutover without running both on the same ports. Evolution apply cannot write to read-only skill roots. The compose service does not replace systemd index, evolution, metrics or parity timers.

## Network exposure

- The dashboard listens on loopback and on `HOST_LAN_IP:7788`; the reverse proxy
  (`dashboard.example.invalid`) proxies to the LAN address.
- The MCP endpoint listens on loopback and on `HOST_LAN_IP:8081` (route
  `mcp.example.invalid`), published at the user's request. It has **no
authentication** and exposes write tools (`fix_skill`, `upload_skill`), so it is
  meant for the trusted home network only.
- rmcp rejects unknown `Host` headers; `SKILLROUTER_MCP_ALLOWED_HOSTS` lists the
  LAN and proxy names it should accept.

### Workflow recordings

`execute_task` writes bounded, best-effort recordings next to the legacy store
under `recordings/<task_id>/`. Set `SKILLROUTER_RECORDINGS_DIR` to override the
write location. Set `SKILLROUTER_WORKFLOW_ROOTS` to that same directory (or a
comma-separated list of roots) for the dashboard to discover recordings. The
Compose configuration uses `/data/store/recordings`; an unset or missing
workflow root remains valid and shows no sessions. Recordings contain the task
query and report summary: avoid putting secrets in either. Existing secret
redaction is applied but cannot guarantee detection of every credential.
