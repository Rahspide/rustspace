English | [简体中文](../zh/OPERATIONS.md) | [Русский](../ru/OPERATIONS.md)

# Operations

## Build and deployment

Build the binary with `cargo build --release`; Compose builds the container from the source checkout (`docker compose build`). Compose uses a named data volume and mounts skill roots read-only. Verify ownership and read access for the container user before importing databases or skills. Use the checked-in unit files as templates; `deploy/cutover.sh` prints a reminder and does not install or enable units.

## Scheduled units

The deployment directory contains these services and timers:

| Unit | Function |
|---|---|
| `rustspace-index.service` / `.timer` | Run `rustspace index` periodically. |
| `rustspace-evolve.service` / `.timer` | Run `evolve --drain`; it does not apply actions. |
| `rustspace-metrics.service` / `.timer` | Emit metrics and optional StatsD output. |
| `rustspace-parity.service` / `.timer` | Run the parity harness against a configured baseline. |
| `rustspace-dashboard-local.service` | Dashboard-only listener on its configured local address. |

Inspect actual timer schedules with the unit files before enabling them. Do not start competing listeners on the same address. Index and evolution actions are separate; an apply always requires an explicit CLI command.

## Metrics and parity

`rustspace metrics` emits Prometheus text. `--statsd HOST:PORT` sends UDP metrics; `--out PATH` appends a timestamped block and rotates by size. `RUSTSPACE_METRICS_LOG_MAX_BYTES` defaults to 1048576 bytes and `RUSTSPACE_METRICS_LOG_KEEP` defaults to 10 rotated files. Rotation writes numbered siblings, with `.1` newest. The metrics timer unit can be configured with `--out` to retain local history.

The parity scripts capture and compare a baseline. A compare result distinguishes pass, regression, and inconclusive outcomes; retain reports as operational evidence. The parity timer depends on a valid baseline and harness paths configured in its service.

## Backup and rollback

Back up the index, legacy registry, and evidence databases consistently, along with skill roots and evolution staging. Use SQLite's backup API or stop writers for filesystem copies. Before applying an evolution action, inspect its staged artifact and validation. FIX creates a timestamped pre-apply backup. Restoring only the skill file does not reverse database lineage; restore a consistent database/files snapshot for a full rollback, then reindex.

## Containers and network exposure

Compose publishes MCP and dashboard ports according to `compose.yml`; review host bindings before deployment. The main MCP listener defaults to loopback in a native run. A configured bearer token protects `/mcp`, while `/healthz` stays open. Without a token, MCP is anonymous and logs a warning. A configured internal MCP listener has no authentication and must remain on a trusted interface. Use TLS or a protected tunnel for remote bearer traffic. Allowed Host headers are controlled by `RUSTSPACE_MCP_ALLOWED_HOSTS`.

Dashboard authentication is optional and its health endpoint is open. Do not publish an unauthenticated dashboard or MCP service to an untrusted network. Evolution apply needs writable skill roots; the Compose read-only skill mount prevents apply there.

## Workflow records

`execute_task` records task data under the configured recording directory. Set `RUSTSPACE_WORKFLOW_ROOTS` to directories the dashboard should discover. Recordings may contain task instructions and summaries; avoid placing secrets in those inputs. See [Configuration](CONFIGURATION.md) for all settings.
