English | [简体中文](zh/OPERATIONS.md) | [Русский](ru/OPERATIONS.md)

# Operations

## Build and deployment

Build the binary with `cargo build --release`; Compose builds the container from the source checkout (`docker compose build`). Compose uses a named data volume and mounts skill roots read-only. Verify ownership and read access for the container user before importing databases or skills. Use the checked-in unit files as templates; `deploy/cutover.sh` prints a reminder and does not install or enable units.

## Scheduled units

The deployment directory contains these services and timers:

| Unit | Function |
|---|---|
| `rustspace-index.service` / `.timer` | Run `rustspace index` periodically. |
| `rustspace-evolve.service` | Run `evolve --auto --watch`; it authors and applies staged actions after the gates pass. It has no timer: the service loop reads the interval from `/data/openspace/rustspace-settings.json` (or its environment fallback) and rereads it while waiting. |
| `rustspace-metrics.service` / `.timer` | Emit metrics and optional StatsD output. |
| `rustspace-parity.service` / `.timer` | Run the parity harness against a configured baseline. |
| `rustspace-dashboard-local.service` | Dashboard-only listener on its configured local address. |

Change the interval and curator settings in the dashboard's Evolution page or through the `/api/v1/settings/*` routes (Basic authentication follows other API routes). In production, `/data/openspace/rustspace-settings.json` holds these settings and can contain the curator API key. It is atomically written with Unix mode `0600`; include it in protected, consistent backups and preserve permissions when transferring. Environment variables provide fallbacks; settings are reread without restarting. Inspect actual timer schedules with the unit files before enabling them. Do not start competing listeners on the same address. Index and evolution are separate units; the evolve service applies staged actions itself, so the index timer must not be used as an apply step. `deploy/rustspace-evolve.service` is `Type=simple` with `Restart=on-failure` and `RestartSec=10`: the loop owns its own cadence and does not need a timer activation.

## Metrics and parity

`rustspace metrics` emits Prometheus text. `--statsd HOST:PORT` sends UDP metrics; `--out PATH` appends a timestamped block and rotates by size. `RUSTSPACE_METRICS_LOG_MAX_BYTES` defaults to 1048576 bytes and `RUSTSPACE_METRICS_LOG_KEEP` defaults to 10 rotated files. Rotation writes numbered siblings, with `.1` newest. The metrics timer unit can be configured with `--out` to retain local history.

The parity scripts capture and compare a baseline. Results are pass, regression, or inconclusive; retain reports as operational evidence. The parity timer requires valid baseline and harness paths in its service configuration.

## Backup and rollback

Back up the index, legacy registry, and evidence databases consistently, along with skill roots and evolution staging. Use SQLite's backup API or stop writers for filesystem copies. Before applying an evolution action, inspect its staged artifact and validation. FIX creates a timestamped pre-apply backup. Restoring only the skill file does not reverse database lineage; restore a consistent database/files snapshot for a full rollback, then reindex.

## Workflow records

`execute_task` records task data under the configured recording directory. Set `RUSTSPACE_WORKFLOW_ROOTS` to directories the dashboard should discover. Recordings may contain task instructions and summaries; avoid placing secrets in those inputs. See [Configuration](CONFIGURATION.md) for all settings.

## Unit inventory and schedule

The checked-in units are templates; they do not install themselves. Review each service's `ExecStart`, environment, user, and paths before copying it into a service manager. The timers are defined in `deploy/`; the evolve service has none, because `evolve --auto --watch` paces its own passes:

| Timer | Schedule in the unit | Service action |
|---|---|---|
| `rustspace-index.timer` | 2 minutes after boot, then 5 minutes after each activation | `rustspace index` |
| `rustspace-metrics.timer` | 60 seconds after boot and every 60 seconds; 1-second accuracy | Emit metrics |
| `rustspace-parity.timer` | Calendar hours 00, 06, 12, 18; also 10 minutes after boot; up to 5 minutes randomized delay | Compare parity baseline |

Index and metrics timers set `Persistent=false`; parity sets `Persistent=true`. Inspect the service and timer together before enabling: timer activation does not imply the correct endpoint, baseline, or data path is configured. `rustspace-dashboard-local.service` is dashboard-only. Avoid enabling a second process on an already-bound address.

`rustspace-evolve.service` runs `evolve --auto --watch` in the foreground and restarts itself on failure, so a container deployment runs the same loop as `docker exec rustspace /usr/local/bin/rustspace evolve --auto --watch` and disables the old timer. Do not enable both a timer-driven drain and the watch loop for the same store: two writers race on the same staged actions.

`deploy/cutover.sh` prints a deployment reminder; it does not install or enable units. A local deployment must define its own service-manager ownership, file permissions, environment loading, and rollback point.

## Metrics retention

`rustspace metrics` emits Prometheus text. `--statsd HOST:PORT` sends UDP metrics; `--out PATH` appends timestamped blocks. Rotation defaults to 1,048,576 bytes per file and 10 retained rotated files, controlled by `RUSTSPACE_METRICS_LOG_MAX_BYTES` and `RUSTSPACE_METRICS_LOG_KEEP`. The newest rotated file uses `.1`. Check free space and permissions on the output directory; a metrics timer without `--out` does not create local history. StatsD is optional and should target a reachable collector.

The parity service uses a baseline file, endpoint, harness, and report path from its unit configuration. Keep each report with the baseline revision and deployed RustSpace revision. A pass means the comparison ran successfully for that fixture; regression and inconclusive results need investigation. Do not treat skipped or missing baseline data as a pass.

## Backup and recovery sequence

Back up `index.db`, the legacy registry, `evidence.db`, configured skill roots, recordings if required, and evolution staging. Use SQLite's backup API or stop all writers before filesystem copies; copying a live database file alone can miss WAL state. Record timestamps and revisions so each database snapshot corresponds to the same skill files.

Before an apply, retain the staged artifact, validation record, and current base hash. FIX writes a timestamped backup before replacing the target. For a file-only recovery, stop index/evolution writers, restore the matching file, and run `rustspace index`. For lineage recovery, restore the matching legacy and evidence database snapshots as well as file state. Do not restore only one database if related action records must remain consistent.

## Containers and network exposure

Review `compose.yml` bindings and mount modes before startup. The native MCP default is loopback; a configured token protects `/mcp`, while `/healthz` is open. Without a token MCP is anonymous. A separately configured internal MCP listener has no authentication. Dashboard authentication is optional and its health endpoint is open. Keep unauthenticated listeners on trusted interfaces and use TLS or a protected transport for remote bearer traffic. Host validation uses `RUSTSPACE_MCP_ALLOWED_HOSTS`.

The Compose skill mount is read-only, so evolution apply cannot write skill files from that container. If applying from a native process, grant write access only to intended skill roots and preserve the configured root boundary. The service's exposed ports should match the host firewall and reverse-proxy policy; the documentation makes no assumption that a published container port is private.

## Updating a release

Build the new binary from the intended source revision with `cargo build --release`, and build the frontend if the deployment serves its distribution. Keep the prior binary/image and a consistent database/files backup. Review schema changes and configuration changes before swapping versions; `init` provisions schemas but is not a general migration runner. Stop scheduled writers during a coordinated cutover, deploy one version, initialize if required, run indexing, check health and a representative search, then inspect logs and parity evidence. Re-enable timers only after checks pass. On failure, stop the new writer and restore the prior executable plus matching data snapshot; rebuild the index from restored skills.

Do not infer a version from a successful `cargo build` alone. Record the source revision, build result, active binary/container identifier, and parity report for each operational update.
