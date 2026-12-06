# Architecture

## Modules

| Module | Responsibility |
|---|---|
| `index` | Scan skills, maintain FTS5 and embeddings, HTTP transport. |
| `search` | Combine lexical and vector search, filter and rank. |
| `store` | SQLite connections, IDs, timestamps and hashes. |
| `trajectory` | Task and skill lifecycle events. |
| `llm` | Chat completions and retry. |
| `analysis` | Analyze task outcomes and persist suggestions. |
| `evolution` | Intake, evidence packets and trigger checkpoints. |
| `evolution_triage` | Evidence policy, candidates and admission. |
| `evolution_authoring` | Model authoring, validation, staging and explicit apply. |
| `mcp` | Streamable HTTP MCP endpoints and tool dispatch. |
| `dashboard` | Dashboard routes, search UI, static frontend and evidence previews. |
| `metrics` | Prometheus text output and optional StatsD. |
| `schema` | Idempotent provisioning of store and evidence schemas. |
| `skills` | Skill execution guidance, direct validated `fix_skill` writes and filesystem operations. |

## Storage

Three SQLite files are independent: `index.db` is owned by the indexer and read by search; `skillrouter.db` is the skill registry, trajectories and analysis store; `evidence.db` holds evolution jobs, packets, candidates, decisions, validation and actions. `schema/*.sql` provisions the latter two; `index` owns its own DDL. `init` is idempotent provisioning, not a schema migration.

## Data flow

`execute_task` selects skills and records trajectory/task context, returning a task ID. A client calls `report_task_result` with that ID and success or failure. The raw report is recorded before model analysis; a failed or timed-out analysis leaves it intact. Intake converts analyzed suggestions to idempotent jobs and frozen evidence packets; triage may reject, park or admit a candidate. Authoring produces validated staging artifacts; only an explicit apply command can alter active skills. See [evolution](EVOLUTION.md).

MCP serves `/mcp` and `/healthz`. Dashboard serves `/search`, `/api/v1/search`, and `/api/v1` health, skills, evolution, evidence, quality and workflow routes; it may serve a configured static distribution. Its only mutation route is candidate rejection. Dashboard authentication is optional and unset by default; do not expose an unauthenticated listener to untrusted networks.

## Failure and concurrency

SQLite uses a 5-second busy timeout and short-lived store connections. Embedding/chat HTTP uses 120-second socket read/write timeouts. Chat retries once after 2 seconds on 429 or 5xx. The analyzer waits at most 60 seconds for its model call. Server startup provisions store and evidence best-effort, warning and continuing if provisioning fails; `init` and evolution commands fail instead. Search falls back to lexical-only if embeddings are unavailable. Behavior evaluation is disabled by default; the built-in worker cannot approve. Cloud compatibility tools do not connect to a cloud service; an external implementation is needed for cloud functionality.
