English | [简体中文](../zh/ARCHITECTURE.md) | [Русский](../ru/ARCHITECTURE.md)

# Architecture

RustSpace is a Rust service with three independent SQLite stores, an indexer, MCP and dashboard HTTP surfaces, and an optional model endpoint.

## Modules

| Module | Responsibility |
|---|---|
| `config` | Environment configuration and legacy-name fallback. |
| `index` | Scan skill roots; maintain FTS5 rows and embeddings. |
| `search` | Hybrid lexical, vector, and precision ranking. |
| `store`, `schema` | SQLite access and schema provisioning. |
| `model` | Shared response models. |
| `skills` | Task execution, skill lookup, and validated fix operations. |
| `trajectory`, `recording` | Task lifecycle and workflow recording. |
| `llm`, `analysis` | Model requests and task-outcome analysis. |
| `evolution`, `evolution_triage`, `evolution_authoring` | Intake, evidence policy, candidate authoring, validation, staging, and explicit apply. |
| `mcp` | Streamable HTTP MCP endpoints and tool dispatch. |
| `dashboard` | Dashboard API, static files, search page, workflow/evidence views. |
| `metrics` | Prometheus text and optional StatsD output. |

## Storage and indexing

`index.db` contains indexed skill metadata, text-search rows, and vector bytes. `skillrouter.db` retains the OpenSpace-compatible skill registry, task trajectories, and analysis records. `evidence.db` stores evolution jobs, packets, candidates, decisions, validation, and actions. The indexer owns its schema; `schema/*.sql` provisions the registry and evidence stores. `init` is idempotent provisioning, not a migration system.

Indexing walks configured roots to a bounded depth and selects files named `SKILL.md`. It does not follow symlinks; skipped links are counted and logged. See [Search](SEARCH.md).

## Data flow

A client calls `execute_task`; RustSpace searches the index and records task context in the registry. The client reports completion with `report_task_result`. Analysis may produce suggestions; intake creates evidence-linked candidates. Triage and authoring are separate steps. Validated artifacts remain staged until an explicit apply command changes active files. See [Evolution](EVOLUTION.md).

The MCP listener serves `/mcp` and `/healthz`. The dashboard serves `/search`, `/api/v1/*`, and an optional static distribution. Dashboard authentication is optional and MCP bearer authentication is optional unless configured; protect exposed listeners.

## Failures and concurrency

Synchronous SQLite and model work from MCP request handlers runs on blocking workers where needed, keeping async request workers available. SQLite operations use a bounded busy timeout. HTTP model clients use bounded timeouts; search can fall back to lexical ranking when embeddings are unavailable. Task reports persist before analysis so a failed analysis can be retried. Store provisioning during server startup is best-effort; explicit initialization and evolution commands report failures.

Cloud compatibility MCP tools do not connect to a cloud backend. Evolution authoring never applies automatically; explicit apply checks staged content and base hashes. See [Troubleshooting](TROUBLESHOOTING.md).
