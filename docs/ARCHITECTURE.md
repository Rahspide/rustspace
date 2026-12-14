English | [简体中文](zh/ARCHITECTURE.md) | [Русский](ru/ARCHITECTURE.md)

# Architecture

RustSpace is a Rust service with three independent SQLite stores, an indexer, MCP and dashboard HTTP surfaces, and an optional model endpoint.

## Module map

| Module | Responsibility |
|---|---|
| `main` | CLI modes, store initialization, listener startup. |
| `config` | Environment configuration and legacy-name fallback. |
| `index` | Scan skill roots; maintain FTS5 rows, vectors, and seed missing legacy records. |
| `search` | Hybrid lexical, vector, and name-precision ranking. |
| `store`, `schema` | SQLite access and registry/evidence schema provisioning. |
| `model` | Shared response models. |
| `skills` | Task execution, skill lookup, and validated fix operations. |
| `trajectory`, `recording` | Task lifecycle and workflow recording. |
| `llm`, `analysis` | Model requests and task-outcome analysis. |
| `evolution`, `evolution_triage`, `evolution_authoring` | Intake, evidence policy, candidate authoring, validation, staging, and explicit apply. |
| `mcp` | Streamable HTTP MCP endpoints and tool dispatch. |
| `dashboard` | Dashboard API, static files, search page, workflow/evidence views. |
| `metrics` | Prometheus text and optional StatsD output. |
| `dashboard_search.html` | Lightweight dashboard search page source. |

## Storage and indexing

`index.db` contains `docs`, `docs_fts`, `docs_body_fts`, `embeddings`, and index metadata. Indexing reads real skill files, updates these tables, then seeds missing `skill_records` in the legacy store so a new dashboard can display indexed skills. It does not replace existing registry rows.

The legacy `skillrouter.db` contains the OpenSpace-compatible registry and related task/analysis data. `evidence.db` stores evolution jobs, evidence packets, candidates, decisions, validation, and actions. `schema/store.sql` and `schema/evidence.sql` define these stores; `index` provisions its own tables. `init` is idempotent provisioning, not a migration framework. Back up all three stores consistently with skill roots and evolution staging.

## Data flow

A search request enters through the dashboard search route or MCP tool. Both call the shared search implementation against `index.db`; that implementation reads active/enabled docs and optional vectors. Search returns name, description, ID, and score without mutating skill files. `execute_task` selects an eligible result, records context in the legacy store, and returns it to the caller. A later `report_task_result` persists the outcome before analysis runs.

Analysis suggestions enter evolution intake and produce evidence-linked jobs/candidates in `evidence.db`. Triage and authoring act on that evidence; validated output stays staged until explicit apply. Applying changes files under configured roots and records the action. It does not update the search index; run indexing afterward.

## Failures and concurrency

Synchronous SQLite and model work from MCP request handlers uses blocking workers where needed, leaving async request workers available. SQLite connections use a bounded busy timeout; index uses WAL. HTTP model calls have bounded timeouts. Query embedding failure falls back to lexical ranking. A missing vector still permits a lexical candidate, while nonmatching vectorless documents are excluded.

Task reports persist before analysis so failed analysis can be retried. Stale analysis retry is explicit or part of the evolve drain. Index store provisioning at startup is best-effort; initialization and evolution commands report operation failures. Index writes, legacy seeding, and evidence writes target separate databases; they are not one cross-database atomic transaction. Inspect each store if a partial failure occurs.

## HTTP surfaces

The MCP listener serves `/mcp` and `/healthz`. The dashboard serves `/search`, `/api/v1/*`, and an optional frontend distribution configured by `RUSTSPACE_DASHBOARD_DIST`. Dashboard and MCP listeners have separate addresses and authentication settings. Dashboard health and MCP health are open; protect other exposed routes according to configuration. Cloud compatibility tools reach only the endpoint set in `RUSTSPACE_CLOUD_URL`, for twenty actions — the account and agent-key calls, the key check, package recall and pull, the package tree (root, children, domain index, upload-placement subtree), skill search, skill detail, skill and package bundle import, skill upload, and telemetry — over HTTP or HTTPS, TLS verified against the roots compiled into the binary. The task-trace artifact upload stays unported, and automatic telemetry is sent only with `RUSTSPACE_CLOUD_TELEMETRY=on`. No cloud address is built in, and chat and embeddings use `RUSTSPACE_LLM_*` and `EMBEDDING_*`. Evolution authoring never applies automatically; explicit apply checks staged content and base hashes. See [Troubleshooting](TROUBLESHOOTING.md).
