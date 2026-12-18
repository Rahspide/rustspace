English | [简体中文](zh/CONFIGURATION.md) | [Русский](ru/CONFIGURATION.md)

# Configuration

RustSpace reads environment variables at process start. For application settings with a `RUSTSPACE_` prefix, the older `SKILLROUTER_` name remains a fallback. When both are set, `RUSTSPACE_` wins. Reading a legacy name emits one deprecation warning per setting name.

Blank path settings are treated as unset. An explicitly empty `RUSTSPACE_MCP_TOKEN` causes startup to fail. The tables distinguish defaults from unset values.

## MCP listener and authentication

| `RUSTSPACE_*` variable | Fallback | Default | Purpose and behavior | Read at |
|---|---|---|---|---|
| `RUSTSPACE_MCP_ADDR` | `SKILLROUTER_MCP_ADDR` | `127.0.0.1:8081` | Address for the primary Streamable HTTP MCP listener. | `src/config.rs`; bound in `src/mcp.rs` |
| `RUSTSPACE_MCP_TOKEN` | `SKILLROUTER_MCP_TOKEN` | Unset | Non-empty value enables bearer authentication on `/mcp`; unset disables authentication with a startup warning; explicitly empty aborts startup. | `src/mcp.rs` |
| `RUSTSPACE_MCP_INTERNAL_ADDR` | `SKILLROUTER_MCP_INTERNAL_ADDR` | Unset | Optional second MCP listener without bearer authentication. | `src/mcp.rs` |
| `RUSTSPACE_MCP_ALLOWED_HOSTS` | `SKILLROUTER_MCP_ALLOWED_HOSTS` | No extra hosts | Comma-separated Host header allowlist additions; `localhost`, `127.0.0.1`, and `::1` are included by the server. | `src/mcp.rs` |

The MCP token protects the main `/mcp` route. The internal listener deliberately receives no token, so bind it only to a trusted interface. The service also exposes `/healthz`; the token middleware applies to `/mcp`, not the health route. The Host allowlist is separate from bearer authentication and does not authenticate clients.

The default listener uses loopback. Compose binds inside the container on `0.0.0.0` and publishes host ports `8081` and `7788` on loopback. Remote clients need a protected network path and TLS termination. Do not send bearer tokens over untrusted cleartext HTTP.

## Dashboard access control

| `RUSTSPACE_*` variable | Fallback | Default | Purpose and behavior | Read at |
|---|---|---|---|---|
| `RUSTSPACE_DASHBOARD_ADDR` | `SKILLROUTER_DASHBOARD_ADDR` | `127.0.0.1:7788` | Bind address for the dashboard, static frontend, and `/api/v1` routes. | `src/config.rs`; bound in `src/main.rs` |
| `RUSTSPACE_DASHBOARD_AUTH` | `SKILLROUTER_DASHBOARD_AUTH` | Unset | Optional HTTP Basic credential in `user:password` form. Unset means no dashboard authentication; malformed credentials fail closed. | `src/dashboard.rs` |
| `RUSTSPACE_DASHBOARD_DIST` | `SKILLROUTER_DASHBOARD_DIST` | Unset | Directory containing built frontend assets; used only when it exists. | `src/config.rs`; served in `src/dashboard.rs` |

Dashboard Basic authentication applies to dashboard routes and API routes, with `/api/v1/health` exempt. The exemption permits health checks and does not protect other endpoints. Keep an unauthenticated listener on a trusted interface.

## Models and embeddings

| Variable | Legacy name | Default | Purpose and behavior | Read at |
|---|---|---|---|---|
| `RUSTSPACE_LLM_URL` | `SKILLROUTER_LLM_URL` | Empty | Base URL for the OpenAI-compatible chat-completions endpoint. The client appends `/chat/completions`. Dashboard curator settings in `rustspace-settings.json` override environment values. | `src/config.rs`; used in `src/llm.rs` |
| `RUSTSPACE_LLM_PROTOCOL` | `SKILLROUTER_LLM_PROTOCOL` | `openai` | Wire format for `RUSTSPACE_LLM_URL`: `openai` (`POST {url}/chat/completions`) or `anthropic` (`POST {url}/messages`). Dashboard curator settings in `rustspace-settings.json` override environment values. | `src/config.rs`; `src/llm.rs` |
| `RUSTSPACE_LLM_MODEL` | `SKILLROUTER_LLM_MODEL` | Empty | Chat model name sent in the completion request. Dashboard curator settings in `rustspace-settings.json` override environment values. | `src/config.rs`; `src/llm.rs` |
| `RUSTSPACE_LLM_KEY` | `SKILLROUTER_LLM_KEY` | Empty | Chat credential: `Authorization: Bearer` under `openai`, `x-api-key` under `anthropic`. Dashboard curator settings override environment; explicit `clear_key` stores an empty key to suppress env fallback. | `src/config.rs`; `src/llm.rs` |
| `EMBEDDING_BASE_URL` | None | Empty | Base URL for the OpenAI-compatible embeddings endpoint; trailing slash is removed. | `src/config.rs`; `src/index.rs` |
| `EMBEDDING_MODEL` | None | Empty | Embedding model name. | `src/config.rs`; `src/index.rs` |
| `EMBEDDING_API_KEY` | None | Empty | Bearer credential for embedding requests. | `src/config.rs`; `src/index.rs` |

The `EMBEDDING_*` names have no prefixes. Chat settings configure task execution, `fix_skill`, and evolution authoring. Embedding settings configure vector generation during indexing and semantic search. Without a chat URL, model-backed operations that require chat return a configuration error. Without an embedding endpoint, indexing maintains lexical data but cannot create vectors through that endpoint.

`RUSTSPACE_LLM_MODEL` names the model at your endpoint. With `RUSTSPACE_LLM_PROTOCOL=anthropic` the request uses Anthropic's own protocol, because Anthropic publishes no OpenAI-compatible `/chat/completions`: the client posts to `{url}/messages` with `x-api-key` and `anthropic-version: 2023-06-01`, sends the model and `max_tokens` (1024, since the field is mandatory), and joins the `text` blocks of the reply's `content` array. A server error is reported with Anthropic's own `error.type` and `error.message`. Leave the default `openai` for every OpenAI-compatible endpoint, including local servers and gateways that front an Anthropic model.

Keep model credentials outside source control. The chat client places its key in the `Authorization: Bearer` header, or in `x-api-key` when the protocol is `anthropic`. Configure trusted endpoints because requests send task or skill content to the configured endpoint.

The dashboard's Evolution-page **Curator** settings update the curator provider, protocol, URL, model, key, `trust_semantic`, and `trust_simulate` without a restart. They are stored in the same `/data/openspace/rustspace-settings.json` file as the evolution interval, atomically with Unix mode `0600`; treat backups and transfers as containing a secret. Resolution is file → `RUSTSPACE_LLM_*`/legacy `SKILLROUTER_LLM_*` and `RUSTSPACE_TRUST_*` environment values → defaults. Settings are reread per trust pass/request; `evolve --auto --watch` creates its Chat client for each pass. In containers, local model URLs must use `host.docker.internal` or a reachable LAN address, not `127.0.0.1`.

## Data paths and skill roots

| `RUSTSPACE_*` variable | Fallback | Default | Purpose and behavior | Read at |
|---|---|---|---|---|
| `RUSTSPACE_DIRS` | `SKILLROUTER_DIRS` | `$HOME/.agents/skills,$HOME/.claude/skills,$HOME/.local/optional-skills` | Comma-separated skill roots scanned for `SKILL.md`. An explicitly empty value produces no roots. | `src/config.rs` |
| `RUSTSPACE_DB` | `SKILLROUTER_DB` | `$XDG_DATA_HOME/rustspace/index.db` | RustSpace search-index database. | `src/config.rs`; opened by `src/index.rs` |
| `RUSTSPACE_LEGACY_STORE` | `SKILLROUTER_LEGACY_STORE` | `$XDG_DATA_HOME/rustspace/skillrouter.db` | OpenSpace-compatible registry and trajectory store. Point it at `openspace.db` to share the store with the Python client. | `src/config.rs` |
| `RUSTSPACE_EVOLUTION_EVIDENCE_DB_PATH` | `SKILLROUTER_EVOLUTION_EVIDENCE_DB_PATH` | `evidence.db` beside the legacy store | Evidence and evolution database path. | `src/config.rs`; `src/dashboard.rs` |
| `RUSTSPACE_EVOLUTION_STORAGE_ROOT` | `SKILLROUTER_EVOLUTION_STORAGE_ROOT` | `evolution` beside the legacy store | Base directory; RustSpace appends `.openspace/evolution` to an explicit root. | `src/config.rs` |
| `RUSTSPACE_EVOLVED_DIR` | `SKILLROUTER_EVOLVED_DIR` | `evolved-skills` beside the legacy store | Where evolution writes the skills it creates. Always swept with the skill roots, so a new skill is searchable once indexed; created on the first apply. Curated roots can stay read-only. | `src/config.rs`; `src/evolution_authoring.rs` |
| `RUSTSPACE_WORKFLOW_ROOTS` | `SKILLROUTER_WORKFLOW_ROOTS` | Same root the recorder writes to: `RUSTSPACE_RECORDINGS_DIR`, else `recordings` beside the legacy store | Comma-separated roots used to discover workflow recordings in dashboard views. An explicit value replaces the default root entirely. | `src/dashboard.rs` |
| `RUSTSPACE_RECORDINGS_DIR` | `SKILLROUTER_RECORDINGS_DIR` | `recordings` beside the legacy store | Task recording output directory. | `src/recording.rs` |
| `RUSTSPACE_EVOLUTION_ALLOWED_READ_ROOTS` | `SKILLROUTER_EVOLUTION_ALLOWED_READ_ROOTS` | Unset | Colon-separated extra roots permitted for evidence previews. | `src/dashboard.rs` |
| `HOME` | None | `.` when unset | Fallback for default skill roots and data path. | `src/config.rs` |
| `XDG_DATA_HOME` | None | `$HOME/.local/share` | Base for default database paths. | `src/config.rs` |

`RUSTSPACE_DB` is separate from the legacy store because each database has a different schema and writer. Configuration parsing does not create data directories; `index` creates the index database's parent when it runs. When `$XDG_DATA_HOME/rustspace` does not exist yet but the pre-rename `$XDG_DATA_HOME/skillrouter` does, the defaults resolve to the old directory and one warning is logged; an explicitly set variable always wins (`src/config.rs`). The Compose service mounts persistent storage at `/data` and overrides database paths there.

RustSpace trims comma-separated roots and discards empty entries. If `RUSTSPACE_DIRS` is set to an empty string, it does not fall back to default roots. `HOME` and `XDG_DATA_HOME` are standard environment variables, not prefixed application settings.

## Search ranking

| `RUSTSPACE_*` variable | Fallback | Default | Purpose and behavior | Read at |
|---|---|---|---|---|
| `RUSTSPACE_W_LEX` | `SKILLROUTER_W_LEX` | `0.1` | Lexical contribution weight used by hybrid search. Accepts finite values from `0` through `1`; invalid values fall back to `0.1` with a warning. | `src/search.rs` |

RustSpace reads the lexical weight once and caches it for the process. Restart the process to apply a changed value. The setting controls lexical contribution; the code does not expose a separate environment variable for every ranking term.

## Metrics and analysis retries

| `RUSTSPACE_*` variable | Fallback | Default | Purpose and behavior | Read at |
|---|---|---|---|---|
| `RUSTSPACE_PIDFILE` | `SKILLROUTER_PIDFILE` | Unset | PID file path or numeric PID used to include another process's RSS in metrics. | `src/metrics.rs` |
| `RUSTSPACE_METRICS_LOG_MAX_BYTES` | `SKILLROUTER_METRICS_LOG_MAX_BYTES` | `1048576` bytes | Metrics log size threshold before rotation when `metrics --out` writes a snapshot. | `src/metrics.rs` |
| `RUSTSPACE_METRICS_LOG_KEEP` | `SKILLROUTER_METRICS_LOG_KEEP` | `10` rotated files | Number of rotated metrics files retained; rotation keeps at least one slot. | `src/metrics.rs` |
| `RUSTSPACE_ANALYZE_RETRY_MINUTES` | `SKILLROUTER_ANALYZE_RETRY_MINUTES` | `30` minutes | Age threshold used when retrying failed or stale analyses during `evolve --drain`. | `src/analysis.rs` |
| `RUSTSPACE_ANALYZE_RETRY_LIMIT` | `SKILLROUTER_ANALYZE_RETRY_LIMIT` | `10` rows | Rows one retry pass may hand to the model, capped by the drain `--limit`; the pass also stops after three failures in a row. | `src/analysis.rs` |
| `RUSTSPACE_SESSION_ID` | `SKILLROUTER_SESSION_ID` | `local` | Session scope used for evolution evidence intake idempotency. | `src/evolution.rs` |
| `RUSTSPACE_EVOLVE_INTERVAL_MINUTES` | `SKILLROUTER_EVOLVE_INTERVAL_MINUTES` | `30` minutes | Fallback interval between `evolve --auto --watch` passes; a valid settings-file value takes precedence. | `src/evolution.rs` |
| `RUSTSPACE_EVOLUTION_SEMANTIC` | `SKILLROUTER_EVOLUTION_SEMANTIC` | `false` | Enables the optional semantic review path for evolution authoring. | `src/evolution_authoring.rs` |
| `RUSTSPACE_EVOLUTION_BEHAVIOR_EVAL` | `SKILLROUTER_EVOLUTION_BEHAVIOR_EVAL` | `false` | Enables the behavior-evaluation path for evolution authoring. | `src/evolution_authoring.rs` |
| `RUSTSPACE_TRUST_SEMANTIC` | `SKILLROUTER_TRUST_SEMANTIC` | On when an LLM URL is configured; otherwise off | Enables the trust curator LLM hard gate; settings-file value takes precedence. | Curator settings |
| `RUSTSPACE_TRUST_SIMULATE` | `SKILLROUTER_TRUST_SIMULATE` | `false` | Enables simulated task-plan review after static and semantic approval; settings-file value takes precedence. | Curator settings |
| `RUSTSPACE_TRUST_ERROR_COOLDOWN_MINUTES` | `SKILLROUTER_TRUST_ERROR_COOLDOWN_MINUTES` | `60` minutes | Retry delay after a curator LLM error; a changed protocol/URL/model fingerprint allows an earlier retry. | Trust evaluator |
| `RUSTSPACE_TRUST_LLM_CALL_BUDGET` | `SKILLROUTER_TRUST_LLM_CALL_BUDGET` | `12` calls | Maximum trust review/simulation model calls per `evolve --auto` pass; manual `--trust` is uncapped. | Trust evaluator |

| `RUST_LOG` | None | `info` | Tracing filter used by the CLI process. | `src/main.rs` |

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

The checked-in Compose service overrides the listener and data paths for its container. It sets `RUSTSPACE_DIRS=/skills`, `RUSTSPACE_DB=/data/index.db`, `RUSTSPACE_LEGACY_STORE=/data/skillrouter.db`, `RUSTSPACE_EVOLUTION_EVIDENCE_DB_PATH=/data/evidence.db`, and `RUSTSPACE_EVOLVED_DIR=/data/evolved-skills`. It mounts persistent volume storage at `/data` and a host skills directory read-only at `/skills`: the curated root stays read-only, while evolution writes into the writable data volume.

Compose sets `RUSTSPACE_MCP_ADDR=0.0.0.0:8081` and `RUSTSPACE_DASHBOARD_ADDR=0.0.0.0:7788` inside the container. Host port publication remains `127.0.0.1:8081:8081` and `127.0.0.1:7788:7788`. These settings describe separate network layers: the container listens on its interfaces, while the host exposes the published ports only on loopback.

The Compose environment obtains model URLs and model names from host variables and supplies empty strings when absent. Embedding credentials are not included in its explicit environment list. Add the required values through the optional local `.env` or another environment mechanism, and keep that file out of version control.

## Interpreting path defaults

`XDG_DATA_HOME` defaults to `$HOME/.local/share`; when `HOME` is also unset, the code uses `.` as the home fallback. The three standard skill roots are formed by joining that home value with `.agents/skills`, `.claude/skills`, and `.local/optional-skills`.

The legacy database defaults to `rustspace/skillrouter.db` beneath the data home. Unless explicitly overridden, the evidence database is `evidence.db` beside the legacy database. Unless explicitly overridden, the evolution directory is `evolution` beside that database. An explicit `RUSTSPACE_EVOLUTION_STORAGE_ROOT` is treated as a base to which RustSpace appends `.openspace/evolution`.

The evolved skills directory defaults to `evolved-skills` beside the legacy store (for the Compose layout, `/data/evolved-skills`). It is appended to the configured skill roots, so it is indexed without a second setting, and it is created on the first `evolve --apply`.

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

`evolve --auto --watch` uses the interval in `<evolution_root>/../rustspace-settings.json` (`/data/openspace/rustspace-settings.json` in production), key `evolve_interval_minutes`, first. The dashboard Evolution page and `PUT /api/v1/settings/evolution-interval` can update it without a restart; the atomic file can also be edited manually. `GET` returns `minutes` and `source` (`file`, `env` or `default`). Valid values are integers from 1 through 525600. A missing, malformed or out-of-range file value falls through to `RUSTSPACE_EVOLVE_INTERVAL_MINUTES`, then `SKILLROUTER_EVOLVE_INTERVAL_MINUTES`, then 30. The environment value remains the fallback/default. The watch loop rereads while sleeping in chunks of at most 60 seconds; changes apply without restarting.

`RUSTSPACE_EVOLUTION_SEMANTIC` and `RUSTSPACE_EVOLUTION_BEHAVIOR_EVAL` are opt-in switches. The parser recognizes the case-sensitive strings `1`, `true`, and `yes` after trimming whitespace. Missing values and all other strings evaluate to false. These settings select paths within evolution authoring; they do not themselves run an evolution command.

`RUSTSPACE_SESSION_ID` defaults to `local` and scopes evidence intake idempotency. Choose distinct values when separate sessions need distinct intake scopes. The value is read during evolution intake; it does not change the identity of the search index.
