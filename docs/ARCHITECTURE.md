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

## Module map

`main` parses CLI modes, initializes stores, and starts the MCP/dashboard listeners. `config` reads environment settings and legacy-name fallbacks. `store` owns SQLite connection helpers and writes. `schema` provisions the registry and evidence schemas; `index` owns its independent schema and rebuild lifecycle.

`model` defines shared search result structures. `search` performs FTS5, cosine, and name-precision ranking. `skills` implements task execution, skill selection, validated rewrites, and registry operations. `trajectory` persists task lifecycle events; `recording` writes workflow recordings. `llm` calls the configured chat completion service; `analysis` interprets task outcomes and retries stale analyses.

`evolution` ingests suggestions and deduplicates task evidence. `evolution_triage` applies admission policy. `evolution_authoring` creates, validates, stages, and explicitly applies candidate files. `mcp` exposes tools over HTTP. `dashboard` serves the dashboard API and static assets. `metrics` emits Prometheus and optional StatsD values. `dashboard_search.html` is the lightweight search page source.

## Storage and indexing

`index.db` contains `docs`, `docs_fts`, `docs_body_fts`, `embeddings`, and index metadata. Indexing reads real skill files, updates these tables, then seeds missing `skill_records` in the legacy store so a new dashboard can display indexed skills. It does not replace existing registry rows.

The legacy `skillrouter.db` contains the OpenSpace-compatible registry and related task/analysis data. `evidence.db` stores evolution jobs, evidence packets, candidates, decisions, validation, and actions. `schema/store.sql` and `schema/evidence.sql` define these stores; `index` provisions its own tables. `init` is idempotent provisioning, not a migration framework. Back up all three stores consistently with skill roots and evolution staging.

## Request data flow

A search request enters through the dashboard search route or MCP tool. Both call the shared search implementation against `index.db`; that implementation reads active/enabled docs and optional vectors. Search returns name, description, ID, and score without mutating skill files. `execute_task` selects an eligible result, records context in the legacy store, and returns it to the caller. A later `report_task_result` persists the outcome before analysis runs.

Analysis suggestions enter evolution intake and produce evidence-linked jobs/candidates in `evidence.db`. Triage and authoring act on that evidence; validated output stays staged until explicit apply. Applying changes files under configured roots and records the action. It does not update the search index; run indexing afterward.

## Failures and concurrency

Synchronous SQLite and model work from MCP request handlers uses blocking workers where needed, leaving async request workers available. SQLite connections use a bounded busy timeout; index uses WAL. HTTP model calls have bounded timeouts. Query embedding failure falls back to lexical ranking. A missing vector still permits a lexical candidate, while nonmatching vectorless documents are excluded.

Task reports persist before analysis so failed analysis can be retried. Stale analysis retry is explicit or part of the evolve drain. Index store provisioning at startup is best-effort; initialization and evolution commands report operation failures. Index writes, legacy seeding, and evidence writes target separate databases; they are not one cross-database atomic transaction. Inspect each store if a partial failure occurs.

## HTTP surfaces

The MCP listener serves `/mcp` and `/healthz`. The dashboard serves `/search`, `/api/v1/*`, and an optional frontend distribution configured by `RUSTSPACE_DASHBOARD_DIST`. Dashboard and MCP listeners have separate addresses and authentication settings. Dashboard health and MCP health are open; protect other exposed routes according to configuration. Cloud compatibility tools do not connect to a cloud backend. Evolution authoring never applies automatically; explicit apply checks staged content and base hashes. See [Troubleshooting](TROUBLESHOOTING.md).
