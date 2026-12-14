English | [简体中文](zh/CONFIGURATION.md) | [Русский](ru/CONFIGURATION.md)

# Configuration

RustSpace reads environment variables at process start. For application settings with a `RUSTSPACE_` prefix, the older `SKILLROUTER_` name remains a fallback. When both are set, `RUSTSPACE_` wins. Reading a legacy name emits one deprecation warning per setting name.

Blank path settings are treated as unset. An explicitly empty `RUSTSPACE_MCP_TOKEN` causes startup to fail. The tables distinguish defaults from unset values.

## MCP listener and authentication

| `RUSTSPACE_*` variable | Fallback | Default | Purpose and behavior | Read at |
|---|---|---|---|---|
| `RUSTSPACE_MCP_ADDR` | `SKILLROUTER_MCP_ADDR` | `127.0.0.1:8081` | Address for the primary Streamable HTTP MCP listener. | `src/config.rs:129`; bound in `src/mcp.rs:87-88` |
| `RUSTSPACE_MCP_TOKEN` | `SKILLROUTER_MCP_TOKEN` | Unset | Non-empty value enables bearer authentication on `/mcp`; unset disables authentication with a startup warning; explicitly empty aborts startup. | `src/mcp.rs:69-74` |
| `RUSTSPACE_MCP_INTERNAL_ADDR` | `SKILLROUTER_MCP_INTERNAL_ADDR` | Unset | Optional second MCP listener without bearer authentication. | `src/mcp.rs:87-96` |
| `RUSTSPACE_MCP_ALLOWED_HOSTS` | `SKILLROUTER_MCP_ALLOWED_HOSTS` | No extra hosts | Comma-separated Host header allowlist additions; `localhost`, `127.0.0.1`, and `::1` are included by the server. | `src/mcp.rs:75-85` |

The MCP token protects the main `/mcp` route. The internal listener deliberately receives no token, so bind it only to a trusted interface. The service also exposes `/healthz`; the token middleware applies to `/mcp`, not the health route. The Host allowlist is separate from bearer authentication and does not authenticate clients.

The default listener uses loopback. Compose binds inside the container on `0.0.0.0` and publishes host ports `8081` and `7788` on loopback. Remote clients need a protected network path and TLS termination. Do not send bearer tokens over untrusted cleartext HTTP.

## Dashboard access control

| `RUSTSPACE_*` variable | Fallback | Default | Purpose and behavior | Read at |
|---|---|---|---|---|
| `RUSTSPACE_DASHBOARD_ADDR` | `SKILLROUTER_DASHBOARD_ADDR` | `127.0.0.1:7788` | Bind address for the dashboard, static frontend, and `/api/v1` routes. | `src/config.rs:130`; bound in `src/main.rs:145-147,169-171` |
| `RUSTSPACE_DASHBOARD_AUTH` | `SKILLROUTER_DASHBOARD_AUTH` | Unset | Optional HTTP Basic credential in `user:password` form. Unset means no dashboard authentication; malformed credentials fail closed. | `src/dashboard.rs:177-196` |
| `RUSTSPACE_DASHBOARD_DIST` | `SKILLROUTER_DASHBOARD_DIST` | Unset | Directory containing built frontend assets; used only when it exists. | `src/config.rs:131`; served in `src/dashboard.rs:115-125` |

Dashboard Basic authentication applies to dashboard routes and API routes, with `/api/v1/health` exempt. The exemption permits health checks and does not protect other endpoints. Keep an unauthenticated listener on a trusted interface.

## Models and embeddings

| Variable | Legacy name | Default | Purpose and behavior | Read at |
|---|---|---|---|---|
| `RUSTSPACE_LLM_URL` | `SKILLROUTER_LLM_URL` | Empty | Base URL for the OpenAI-compatible chat-completions endpoint. The client appends `/chat/completions`. | `src/config.rs:135-138`; used in `src/llm.rs:37-65` |
| `RUSTSPACE_LLM_PROTOCOL` | `SKILLROUTER_LLM_PROTOCOL` | `openai` | Wire format for `RUSTSPACE_LLM_URL`: `openai` (`POST {url}/chat/completions`) or `anthropic` (`POST {url}/messages`). Case-insensitive after trimming; an empty value is `openai`, and any other value stays `openai` and logs one warning. | `src/config.rs:99-155,271`; `src/llm.rs:64-105` |
| `RUSTSPACE_LLM_MODEL` | `SKILLROUTER_LLM_MODEL` | Empty | Chat model name sent in the completion request. | `src/config.rs:269`; `src/llm.rs:64-105` |
| `RUSTSPACE_LLM_KEY` | `SKILLROUTER_LLM_KEY` | Empty | Chat credential: `Authorization: Bearer` under `openai`, `x-api-key` under `anthropic`. Empty values are treated as unset. | `src/config.rs:270`; `src/llm.rs:64-105` |
| `EMBEDDING_BASE_URL` | None | Empty | Base URL for the OpenAI-compatible embeddings endpoint; trailing slash is removed. | `src/config.rs:146-149`; `src/index.rs` |
| `EMBEDDING_MODEL` | None | Empty | Embedding model name. | `src/config.rs:150`; `src/index.rs` |
| `EMBEDDING_API_KEY` | None | Empty | Bearer credential for embedding requests. | `src/config.rs:151`; `src/index.rs` |

The `EMBEDDING_*` names have no prefixes. Chat settings configure task execution, `fix_skill`, and evolution authoring. Embedding settings configure vector generation during indexing and semantic search. Without a chat URL, model-backed operations that require chat return a configuration error. Without an embedding endpoint, indexing maintains lexical data but cannot create vectors through that endpoint.

`RUSTSPACE_LLM_MODEL` names the model at your endpoint. With `RUSTSPACE_LLM_PROTOCOL=anthropic` the request uses Anthropic's own protocol, because Anthropic publishes no OpenAI-compatible `/chat/completions`: the client posts to `{url}/messages` with `x-api-key` and `anthropic-version: 2023-06-01`, sends the model and `max_tokens` (1024, since the field is mandatory), and joins the `text` blocks of the reply's `content` array. A server error is reported with Anthropic's own `error.type` and `error.message`. Leave the default `openai` for every OpenAI-compatible endpoint, including local servers and gateways that front an Anthropic model.

Keep model credentials outside source control. The chat client places its key in the `Authorization: Bearer` header, or in `x-api-key` when the protocol is `anthropic`. Configure trusted endpoints because requests send task or skill content to the configured endpoint.

## OpenSpace cloud

| `RUSTSPACE_*` variable | Fallback | Default | Purpose and behavior | Read at |
|---|---|---|---|---|
| `RUSTSPACE_CLOUD_URL` | `SKILLROUTER_CLOUD_URL` | Unset | Cloud API base you point at; `/api/v2` is appended and trailing slashes are removed. No endpoint is assumed, so `live` without it is not configured. `http://` or `https://`: TLS certificates are checked against the root store compiled into the binary. Not a secret. | `src/config.rs:219-223`; `src/cloud.rs:61-70` |
| `RUSTSPACE_CLOUD_API_KEY` | `SKILLROUTER_CLOUD_API_KEY` | Unset | Optional credential, sent as `X-API-Key`; without it a request carries no authorization header, because a server of your own may require none. Only its presence is reported; the value is never logged or returned. | `src/config.rs:224`; `src/cloud.rs:88-104` |
| `RUSTSPACE_CLOUD_AGENT_NAME` | `SKILLROUTER_CLOUD_AGENT_NAME` | `rustspace-local-agent` | Agent name the cloud tools report. | `src/config.rs:225-226` |
| `RUSTSPACE_CLOUD_MODE` | `SKILLROUTER_CLOUD_MODE` | `off` | `off` or `live`, case-insensitive after trimming. Any other value stays `off` and logs one warning. Only `live` with a URL sends requests. | `src/config.rs:69-90`; `src/mcp.rs:836-838` |
| `RUSTSPACE_CLOUD_TELEMETRY` | `SKILLROUTER_CLOUD_TELEMETRY` | `off` | `on` (exactly, case-insensitive after trimming) makes this build send `task-reported` after a `report_task_result` and `evolve-reported` after an `evolve --apply` run. Any other value stays `off` and logs one warning. Needs `RUSTSPACE_CLOUD_MODE=live` and `RUSTSPACE_CLOUD_URL`; with either missing nothing is sent. The body carries `status`, `task_id` (when the task has one), `request_id`, `occurred_at` and the original's `redaction` defaults — never the summary, the details or any skill text. A failed send is a debug log line and does not change the tool's answer. | `src/config.rs:152-176`; `src/cloud.rs:692-703`; `src/mcp.rs:565-579`; `src/main.rs:359-372` |

These settings describe a cloud endpoint you run or choose; nothing here connects to a service on its own and no address is built in. The protocol is compatible with the OpenSpace cloud API v2 — the original project's service is the source of the protocol, not a destination. Chat and embeddings stay yours as well: `RUSTSPACE_LLM_*` for the model and `EMBEDDING_*` for vectors, independent of this section.

What works: the key check (`cloud_auth_flow` action `verify_agent_key`, which calls `GET /api/v2/smoke`), package recall and pull (`cloud_browse_skills` actions `recall` and `pull_projection`, which send `POST /api/v2/recall/search` and `POST /api/v2/packages/pull`), the package tree (`cloud_browse_skills` actions `package_root`, `package_children`, `domain_index` and the upload-placement read `subtree_for_upload`, which send `GET /api/v2/packages/root`, `GET /api/v2/packages/{package_id}/children`, `GET /api/v2/packages/domain-index` and `GET /api/v2/packages/{package_id}/subtree-for-upload?snapshot_version=…`), the skill search (`cloud_browse_skills` action `search_skills`, `POST /api/v2/skills/search`), the skill detail (`cloud_browse_skills` action `fetch_skill_detail`, `GET /api/v2/skills/{cloud_skill_id}`), the bundle imports (`cloud_browse_skills` actions `import_skill` and `import_package_bundle`, which unzip `GET /api/v2/skills/{id}/bundle` and `GET /api/v2/packages/{id}/bundle` under `target_dir`, `imports/` beside the index database by default), the upload (`upload_skill`, `POST /api/v2/skills/upload` as multipart, gated on a `trusted` record in the legacy store and on a secret scan of the skill's text files), and telemetry (the `cloud_telemetry` tool, `POST /api/v2/telemetry/{event}` for `action-step-reported`, `task-reported`, `skill-use-reported`, `evolve-reported` and `usage-reported`, plus the flag-gated automatic `task-reported` and `evolve-reported` described above). Extraction refuses absolute paths, `..`, backslashes and symlink entries, checks each file's CRC-32 and uncompressed size, and is bounded to 2000 files, 32 MiB per file and 64 MiB in total. `cloud_auth_flow` action `status` reports the mode, whether a URL is set, whether a key is set (it is optional), the agent name, and the settings still missing for `live`. The account and agent-key actions also work, one request each: `register_user`, `login_user`, `bootstrap_agent_key`, `list_agents`, `create_agent`, `rotate_agent_key` and `auth_me` (`POST /api/v2/auth/users/register`, `POST /api/v2/auth/users/login`, `POST /api/v2/auth/agent-bootstrap`, `GET` and `POST /api/v1/agents`, `POST /api/v1/agents/{id}/rotate-key`, `GET /api/v1/auth/me`). What does not work: the task-trace artifact upload (`POST /api/v2/telemetry/task-trace-artifacts`, multipart). Twenty actions are ported in all, and the local-to-cloud mapping store is ported with them.

Automatic telemetry is opt-in only: with `RUSTSPACE_CLOUD_TELEMETRY` unset or `off`, `report_task_result` and `evolve --apply` send nothing at all. The original client sends telemetry itself and has no telemetry tool, so `cloud_telemetry` is this build's addition.

The mapping store is the original client's `skill_cloud_bindings` table, kept in the legacy database itself (`RUSTSPACE_LEGACY_STORE`, `skillrouter.db` by default; point it at `openspace.db` to share one file with the Python client, which uses the same schema). Imports write it, and a `fix`/`derive` upload reads it to resolve `parent_local_skill_ids`; without a row the upload stops with `CLOUD_PARENT_IDS_UNRESOLVED`. The table is created with `CREATE TABLE IF NOT EXISTS` on the first write, so an existing store gains the table and nothing else. Details are in [MCP_TOOLS.md](MCP_TOOLS.md#local-to-cloud-mapping-store).

The URL may be `http://` or `https://`: the base gets `/api/v2` appended. For `https://` the client sends SNI for the host name (or an IP literal), verifies the chain against `webpki-roots` — the Mozilla root set compiled into the binary, so no system store is read at runtime — and stops with a `CLOUD_UNAVAILABLE` message naming the TLS failure when verification does not pass. The same client serves the chat (`RUSTSPACE_LLM_URL`) and embedding (`EMBEDDING_BASE_URL`) endpoints, so both accept `https://` too. With `mode` `off` or no URL every cloud action returns `cloud is not configured: set RUSTSPACE_CLOUD_URL and RUSTSPACE_CLOUD_MODE=live (see docs/CONFIGURATION.md); the API key is optional and the address is yours to choose` — naming only the settings that are actually missing — and sends no request. A 401 or 403 is reported neutrally as the server refusing the request. The key travels only in the `X-API-Key` header, is omitted entirely when unset, and is never logged or returned. `cloud_browse_skills` `local_taxonomy` and `local_placement` stay local and need no cloud settings.

## Data paths and skill roots

| `RUSTSPACE_*` variable | Fallback | Default | Purpose and behavior | Read at |
|---|---|---|---|---|
| `RUSTSPACE_DIRS` | `SKILLROUTER_DIRS` | `$HOME/.agents/skills,$HOME/.claude/skills,$HOME/.local/optional-skills` | Comma-separated skill roots scanned for `SKILL.md`. An explicitly empty value produces no roots. | `src/config.rs:96-110` |
| `RUSTSPACE_DB` | `SKILLROUTER_DB` | `$XDG_DATA_HOME/rustspace/index.db` | RustSpace search-index database. | `src/config.rs:145`; opened by `src/index.rs:61-65` |
| `RUSTSPACE_LEGACY_STORE` | `SKILLROUTER_LEGACY_STORE` | `$XDG_DATA_HOME/rustspace/skillrouter.db` | OpenSpace-compatible registry, trajectory and cloud-binding store. Point it at `openspace.db` to share the store (and the `skill_cloud_bindings` table) with the Python client. | `src/config.rs:121-122` |
| `RUSTSPACE_EVOLUTION_EVIDENCE_DB_PATH` | `SKILLROUTER_EVOLUTION_EVIDENCE_DB_PATH` | `evidence.db` beside the legacy store | Evidence and evolution database path. | `src/config.rs:125-132`; `src/dashboard.rs:280-287` |
| `RUSTSPACE_EVOLUTION_STORAGE_ROOT` | `SKILLROUTER_EVOLUTION_STORAGE_ROOT` | `evolution` beside the legacy store | Base directory; RustSpace appends `.openspace/evolution` to an explicit root. | `src/config.rs:133-141` |
| `RUSTSPACE_WORKFLOW_ROOTS` | `SKILLROUTER_WORKFLOW_ROOTS` | Same root the recorder writes to: `RUSTSPACE_RECORDINGS_DIR`, else `recordings` beside the legacy store | Comma-separated roots used to discover workflow recordings in dashboard views. An explicit value replaces the default root entirely. | `src/dashboard.rs:306-317` |
| `RUSTSPACE_RECORDINGS_DIR` | `SKILLROUTER_RECORDINGS_DIR` | `recordings` beside the legacy store | Task recording output directory. | `src/recording.rs:11-24` |
| `RUSTSPACE_EVOLUTION_ALLOWED_READ_ROOTS` | `SKILLROUTER_EVOLUTION_ALLOWED_READ_ROOTS` | Unset | Colon-separated extra roots permitted for evidence previews. | `src/dashboard.rs:3163` |
| `HOME` | None | `.` when unset | Fallback for default skill roots and data path. | `src/config.rs:102-106,112-116` |
| `XDG_DATA_HOME` | None | `$HOME/.local/share` | Base for default database paths. | `src/config.rs:112-118` |

`RUSTSPACE_DB` is separate from the legacy store because each database has a different schema and writer. Configuration parsing does not create data directories; `index` creates the index database's parent when it runs. When `$XDG_DATA_HOME/rustspace` does not exist yet but the pre-rename `$XDG_DATA_HOME/skillrouter` does, the defaults resolve to the old directory and one warning is logged; an explicitly set variable always wins (`src/config.rs:75-89`). The Compose service mounts persistent storage at `/data` and overrides database paths there.

RustSpace trims comma-separated roots and discards empty entries. If `RUSTSPACE_DIRS` is set to an empty string, it does not fall back to default roots. `HOME` and `XDG_DATA_HOME` are standard environment variables, not prefixed application settings.

## Search ranking

| `RUSTSPACE_*` variable | Fallback | Default | Purpose and behavior | Read at |
|---|---|---|---|---|
| `RUSTSPACE_W_LEX` | `SKILLROUTER_W_LEX` | `0.1` | Lexical contribution weight used by hybrid search. Accepts finite values from `0` through `1`; invalid values fall back to `0.1` with a warning. | `src/search.rs:28-52` |

RustSpace reads the lexical weight once and caches it for the process. Restart the process to apply a changed value. The setting controls lexical contribution; the code does not expose a separate environment variable for every ranking term.

## Metrics and analysis retries

| `RUSTSPACE_*` variable | Fallback | Default | Purpose and behavior | Read at |
|---|---|---|---|---|
| `RUSTSPACE_PIDFILE` | `SKILLROUTER_PIDFILE` | Unset | PID file path or numeric PID used to include another process's RSS in metrics. | `src/metrics.rs:103-108,237-244` |
| `RUSTSPACE_METRICS_LOG_MAX_BYTES` | `SKILLROUTER_METRICS_LOG_MAX_BYTES` | `1048576` bytes | Metrics log size threshold before rotation when `metrics --out` writes a snapshot. | `src/metrics.rs:266-278` |
| `RUSTSPACE_METRICS_LOG_KEEP` | `SKILLROUTER_METRICS_LOG_KEEP` | `10` rotated files | Number of rotated metrics files retained; rotation keeps at least one slot. | `src/metrics.rs:266-278,317-340` |
| `RUSTSPACE_ANALYZE_RETRY_MINUTES` | `SKILLROUTER_ANALYZE_RETRY_MINUTES` | `30` minutes | Age threshold used when retrying failed or stale analyses during `evolve --drain`. | `src/analysis.rs:340-343` |
| `RUSTSPACE_ANALYZE_RETRY_LIMIT` | `SKILLROUTER_ANALYZE_RETRY_LIMIT` | `10` rows | Rows one retry pass may hand to the model, capped by the drain `--limit`; the pass also stops after three failures in a row. | `src/analysis.rs:50,346-353` |
| `RUSTSPACE_SESSION_ID` | `SKILLROUTER_SESSION_ID` | `local` | Session scope used for evolution evidence intake idempotency. | `src/evolution.rs:82-85` |
| `RUSTSPACE_EVOLUTION_SEMANTIC` | `SKILLROUTER_EVOLUTION_SEMANTIC` | `false` | Enables the optional semantic review path for evolution authoring. | `src/evolution_authoring.rs:92-95` |
| `RUSTSPACE_EVOLUTION_BEHAVIOR_EVAL` | `SKILLROUTER_EVOLUTION_BEHAVIOR_EVAL` | `false` | Enables the behavior-evaluation path for evolution authoring. | `src/evolution_authoring.rs:96-99` |
| `RUST_LOG` | None | `info` | Tracing filter used by the CLI process. | `src/main.rs:34-39` |

The metrics command prints a Prometheus text block. `--statsd HOST:PORT` sends the snapshot over UDP; `--out PATH` appends a timestamped block and rotates files using the log-limit settings. Metrics include active document and embedding counts, index database size, search timing percentiles, process RSS, and database readability.

`evolve --drain` retries stale analyses using the configured minute window. The evolution switches default to disabled and treat `1`, `true`, and `yes` as true. Other values leave each feature disabled.

## Legacy names and precedence

For application settings, define either `RUSTSPACE_<NAME>` or its `SKILLROUTER_<NAME>` counterpart. When both exist, RustSpace reads the `RUSTSPACE_` value. When only the legacy name exists, RustSpace reads it and emits a deprecation warning once for that setting.

Unprefixed inputs are `EMBEDDING_BASE_URL`, `EMBEDDING_MODEL`, `EMBEDDING_API_KEY`, `HOME`, `XDG_DATA_HOME`, and `RUST_LOG`. They have no legacy prefixed aliases. `UNIT_*` names in source tests are test fixtures, not runtime settings.

## Example local environment

The example configures local paths, loopback listeners, and endpoint credentials. Replace endpoint values with services available in your environment.

```dotenv
RUSTSPACE_DIRS=./skills
RUSTSPACE_DB=./data/index.db
RUSTSPACE_LEGACY_STORE=./data/skillrouter.db
RUSTSPACE_MCP_ADDR=127.0.0.1:8081
RUSTSPACE_MCP_TOKEN=replace-with-a-private-token
RUSTSPACE_DASHBOARD_ADDR=127.0.0.1:7788
RUSTSPACE_LLM_URL=https://model.example/v1
RUSTSPACE_LLM_PROTOCOL=openai
RUSTSPACE_LLM_MODEL=model-name
RUSTSPACE_LLM_KEY=replace-with-a-private-key
EMBEDDING_BASE_URL=https://embedding.example/v1
EMBEDDING_MODEL=embedding-model
EMBEDDING_API_KEY=replace-with-a-private-key
```

Store credentials in an environment file excluded from version control or in a secret manager. Configure authentication and network controls for the interface you choose.

To hand the chat key to the installer without putting it on a command line, export it first: `RUSTSPACE_LLM_KEY=... ./scripts/install.sh --llm-provider openai --llm-model <name>`. The installer reads `RUSTSPACE_LLM_KEY` when `--llm-key` is absent, writes the value to `.env` with mode `600`, and never prints it. `--llm-key` remains available and wins over the variable, but a flag is visible in `ps` and in the shell history.

## Startup and precedence details

The command reads configuration before dispatching its subcommand. `RUST_LOG` configures the tracing subscriber; an invalid tracing filter falls back to `info`. The service commands provision the legacy and evidence schemas on a best-effort basis, while commands that write evolution data require the stores to initialize successfully.

The `RUSTSPACE_` and `SKILLROUTER_` precedence rule applies to names read through `config::env_var`. `EMBEDDING_BASE_URL`, `EMBEDDING_MODEL`, `EMBEDDING_API_KEY`, `HOME`, `XDG_DATA_HOME`, and `RUST_LOG` are read directly and have no fallback alias. Variables used only inside tests are not part of this configuration reference.

For path overrides, surrounding whitespace is trimmed and a blank value is ignored. For comma-separated lists, RustSpace trims each item and drops empty items. Host allowlist entries use commas; evidence preview roots use colons. Follow the separator shown for each setting rather than copying the delimiter from another setting.

## Container configuration

The checked-in Compose service overrides the listener and data paths for its container. It sets `RUSTSPACE_DIRS=/skills`, `RUSTSPACE_DB=/data/index.db`, `RUSTSPACE_LEGACY_STORE=/data/skillrouter.db`, and `RUSTSPACE_EVOLUTION_EVIDENCE_DB_PATH=/data/evidence.db`. It mounts persistent volume storage at `/data` and a host skills directory read-only at `/skills`.

Compose sets `RUSTSPACE_MCP_ADDR=0.0.0.0:8081` and `RUSTSPACE_DASHBOARD_ADDR=0.0.0.0:7788` inside the container. Host port publication remains `127.0.0.1:8081:8081` and `127.0.0.1:7788:7788`. These settings describe separate network layers: the container listens on its interfaces, while the host exposes the published ports only on loopback.

The Compose environment obtains model URLs and model names from host variables and supplies empty strings when absent. Embedding credentials are not included in its explicit environment list. Add the required values through the optional local `.env` or another environment mechanism, and keep that file out of version control.

## Interpreting path defaults

`XDG_DATA_HOME` defaults to `$HOME/.local/share`; when `HOME` is also unset, the code uses `.` as the home fallback. The three standard skill roots are formed by joining that home value with `.agents/skills`, `.claude/skills`, and `.local/optional-skills`.

The legacy database defaults to `rustspace/skillrouter.db` beneath the data home. Unless explicitly overridden, the evidence database is `evidence.db` beside the legacy database. Unless explicitly overridden, the evolution directory is `evolution` beside that database. An explicit `RUSTSPACE_EVOLUTION_STORAGE_ROOT` is treated as a base to which RustSpace appends `.openspace/evolution`.

The index database defaults to `rustspace/index.db` beneath the data home. It remains distinct from the legacy database. Set both paths intentionally if moving data; changing the index path does not migrate existing database files.

## Search and embedding operation

Indexing scans the configured roots for skill files and maintains its lexical tables. The indexer can reuse cached vectors; `embedded_cached` in the index statistics reports that count. New vectors require a configured embedding endpoint and model. The indexing implementation submits skill content to the configured endpoint, so choose an endpoint appropriate for that data.

Hybrid search can use lexical and semantic signals when vectors exist. `RUSTSPACE_W_LEX` controls lexical contribution and accepts only a finite number in the inclusive range `0` to `1`. Invalid text or out-of-range values produce a warning and use the default. The lexical weight is cached in a process-wide cell, so changing it after startup does not update the running process.

## Metrics output options

`RUSTSPACE_PIDFILE` accepts either a file containing a process ID or a numeric process ID directly. RustSpace reads the selected process's resident set size from the Linux process status file when available. It also reports its own RSS when available.

`RUSTSPACE_METRICS_LOG_MAX_BYTES` and `RUSTSPACE_METRICS_LOG_KEEP` control rotation only when a metrics output path is supplied with `--out`. Invalid numeric values fall back to their defaults with a warning. A rotation retains no more than the configured number of numbered backup files; the rotation code treats the keep value as at least one.

The metrics snapshot reads the index database read-only. It reports `rustspace_up` as `1` when the database opens and `0` when it cannot be read. Search timing percentiles use the last 50 timing entries in the index database directory's `metrics.jsonl`; absent timing data yields zero percentiles.

## Analysis and evolution switches

`RUSTSPACE_ANALYZE_RETRY_MINUTES` accepts a positive integer. Missing, invalid, or non-positive values use the compiled retry window of 30 minutes. `RUSTSPACE_ANALYZE_RETRY_LIMIT` accepts a positive integer and defaults to 10. The command `evolve --drain` retries stale analysis entries before draining pending evolution work.

`RUSTSPACE_EVOLUTION_SEMANTIC` and `RUSTSPACE_EVOLUTION_BEHAVIOR_EVAL` are opt-in switches. The parser recognizes the case-sensitive strings `1`, `true`, and `yes` after trimming whitespace. Missing values and all other strings evaluate to false. These settings select paths within evolution authoring; they do not themselves run an evolution command.

`RUSTSPACE_SESSION_ID` defaults to `local` and scopes evidence intake idempotency. Choose distinct values when separate sessions need distinct intake scopes. The value is read during evolution intake; it does not change the identity of the search index.
