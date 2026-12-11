# Operations

## Installation and units

`deploy/cutover.sh` only prints a reminder; it does not install or enable anything. Build with `cargo build --release`, place the binary at `~/.local/bin/skillrouter`, review the unit files and their paths, copy chosen units to `~/.config/systemd/user/`, run `systemctl --user daemon-reload`, then explicitly enable the intended services and timers. Set environment in user unit overrides. Do not enable both dashboard listeners on the same address.

- `skillrouter.service`: `serve` (MCP and dashboard).
- `skillrouter-dashboard-local.service`: dashboard only at `127.0.0.1:7789`.
- `skillrouter-index.timer`: index every 5 minutes, first 2 minutes after boot.
- `skillrouter-evolve.timer`: `evolve --drain` every 30 minutes, first 5 minutes after boot; never applies.
- `skillrouter-metrics.timer`: metrics and UDP StatsD at `127.0.0.1:8125` every 60 seconds, first after 60 seconds; add `--out` to the unit to keep history (see [Metrics and parity](#metrics-and-parity)).
- `skillrouter-parity.timer`: intended six-hourly baseline comparison plus boot run and randomized delay. Its checked-in `OnCalendar` is a single line; validate with `systemd-analyze verify` before enabling. The parity service expects the harness and baseline at its configured paths.

## Metrics and parity

`skillrouter metrics` prints one Prometheus text block. `skillrouter metrics --statsd HOST:PORT` also sends UDP metrics. `--out PATH` appends the block to `PATH` with a UTC timestamp header, and is the supported way to keep metric history on this host. No monitoring agent, sidecar or log scrape is involved: skillrouter writes the file itself, so the numbers survive without a collector and without growing the container or unit journal.

```bash
skillrouter metrics --out ~/.local/share/skillrouter/metrics.log
```

Rotation is built in. When the next block would push the file past `SKILLROUTER_METRICS_LOG_MAX_BYTES` (default 1048576) the file is renamed to `PATH.1`, older `<PATH>.2`… slots shift up, and only `SKILLROUTER_METRICS_LOG_KEEP` (default 10) rotated files are kept. A missing parent directory is created. Each run appends its block with a single write, so parallel `--out` runs on the same file do not interleave. Read history with `tail`, e.g. `tail -n 40 PATH`.

To enable collection, add `--out` to the metrics service unit (`deploy/skillrouter-metrics.service`) and point it at a path the service user owns:

```ini
ExecStart=%h/.local/bin/skillrouter metrics --statsd 127.0.0.1:8125 --out %h/.local/share/skillrouter/metrics.log
```

The harness requires an explicitly captured baseline:

```bash
python3 tools/parity.py capture --endpoint http://127.0.0.1:8081/mcp --out baseline.json
python3 tools/parity.py compare --baseline baseline.json --endpoint http://127.0.0.1:8081/mcp --report report.md
```

Compare writes Markdown and JSON; exit 0 means within thresholds, 1 regression, 2 inconclusive. Optional `--history-dir` retains timestamped reports with `--keep`.

## Judged parity timer

Configure the six-hour parity service to run `judged --golden ~/.local/share/skillrouter/golden-v2-pool.json` with its endpoint, report and history paths. This change does not update the installed unit. Extend the judged pool when a report lists unjudged candidates; that verdict is inconclusive.

## Backup and rollback

Back up the three SQLite databases consistently (SQLite backup API or stopped writers), skill roots and evolution staging. Before an apply inspect its action and validation. FIX creates a timestamped file backup; restoring it does not roll back database lineage. For a full rollback stop writers, restore a mutually consistent snapshot of databases and files, and reindex. Apply is always an explicit operator action, never a timer action.

## Container deployment

Docker Compose builds the image from the checked-out project directory (`docker compose build`). Supply a host-local `.env` containing `SKILLROUTER_LLM_KEY` and `SKILLROUTER_MCP_TOKEN`; it is not tracked or built into the image. Compose reads it from the project directory; it is optional, and the MCP token must be non-empty when it is set. The named `/data` volume is writable by UID 65534; existing volumes and imported SQLite snapshots must be owned by that UID. The mounted skill roots are read-only and must be traversable by UID 65534. Symlinks inside them are not followed and not indexed (see [Indexing](#indexing)); a skill reachable only through a link must be mounted at its real path. The skill root mount defaults to the bundled sample skills in `./fixtures/demo-skills`; set `SKILLS_DIR` to a host directory of skills. Run `docker compose run --rm skillrouter skillrouter index` initially and schedule reindexing separately; `serve` does not index. Import consistent SQLite backups into the volume if retaining history. The standalone `/search` page is available; the full dashboard requires a separately supplied `SKILLROUTER_DASHBOARD_DIST` mount. Host services referenced through `host.docker.internal` must listen on a Docker-reachable address, not only host loopback. Ports 8081 and 7788 conflict with existing listeners; coordinate cutover without running both on the same ports. Evolution apply cannot write to read-only skill roots. The compose service does not replace systemd index, evolution, metrics or parity timers.

`SKILLROUTER_W_LEX` sets the lexical ranking weight (range 0–1, default 0.1); production uses 0.5. Other weights remain constants for now.

## Indexing

`index` scans each configured skill root to a fixed depth and only records files named `SKILL.md`. Symlinks are never followed: the tree carries self-referential directory links (`super-code/c/c/c/...`) and following them would multiply one skill into thousands of paths and corrupt the index. A skipped link is logged at `warn` as `symlink skipped, not indexed: links are never followed` together with its path, and the sweep counts them in `skipped_symlinks`, printed by `skillrouter index` and in the `index rebuilt` journal line.

Diagnosing a skill that search cannot find: run `skillrouter index` and read the JSON (or the `--quiet` summary plus the journal). A non-zero `skipped_symlinks` with a matching path in the warnings means the skill lives behind a link; index its real directory by adding the target to `SKILLROUTER_SKILL_DIRS` or by replacing the link with a real directory. A missing entry with no symlink warning means the path is outside the configured roots, deeper than the scan depth, or its `SKILL.md` is unreadable (logged as `unreadable SKILL.md, skipped`).

`evolve --apply` writes files and registry rows only; it does not refresh the index. A newly created or rewritten skill stays invisible to `search_skills` until the next `skillrouter index` (or the index timer) runs. Run `skillrouter index` after a manual apply if the change must be searchable immediately.

## Network exposure

- The dashboard listens on loopback (`127.0.0.1:7788`). Publishing the port on a
  LAN address makes it reachable from the local network.
- The main MCP listener (`SKILLROUTER_MCP_ADDR`, container port 8081) requires
  `Authorization: Bearer <token>` on `/mcp` when `SKILLROUTER_MCP_TOKEN` is set;
  `/healthz` stays open. When unset, authentication is disabled with a warning.
  Compose requires the token in the host-local `.env`; it is supplied via
  environment only. Rotate it by editing `.env` and recreating the container.
- The optional internal listener (`SKILLROUTER_MCP_INTERNAL_ADDR`, container
  port 8083) is unauthenticated and is off by default. The example Compose file
  does not enable it; when you do, publish it on host loopback only. Do not
  expose it on the LAN.
- Publishing the MCP port on a LAN address transmits the bearer token in
  cleartext; put a TLS-terminating reverse proxy in front of it for remote access.
- rmcp rejects unknown `Host` headers; `SKILLROUTER_MCP_ALLOWED_HOSTS` lists the
  host names it should accept.

### Workflow recordings

`execute_task` writes bounded, best-effort recordings next to the legacy store
under `recordings/<task_id>/`. Set `SKILLROUTER_RECORDINGS_DIR` to override the
write location. Set `SKILLROUTER_WORKFLOW_ROOTS` to that same directory (or a
comma-separated list of roots) for the dashboard to discover recordings. The
Compose configuration uses `/data/recordings`; an unset or missing
workflow root remains valid and shows no sessions. Recordings contain the task
query and report summary: avoid putting secrets in either. Existing secret
redaction is applied but cannot guarantee detection of every credential.
