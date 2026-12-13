English | [简体中文](../zh/CONFIGURATION.md) | [Русский](../ru/CONFIGURATION.md)

# Configuration

RustSpace reads configuration from the process environment. For settings with a `RUSTSPACE_` prefix, the matching `SKILLROUTER_` name is a deprecated fallback. The `RUSTSPACE_` value wins when both names exist. The three embedding settings retain their unprefixed names.

## Environment variable reference

Defaults below describe the application unless noted. Empty means an empty string or unset value as indicated by the implementation. Source locations identify the environment read or default.

| Setting | Legacy name | Default | Purpose | Read at |
|---|---|---|---|---|
| `RUSTSPACE_DIRS` | `SKILLROUTER_DIRS` | `$HOME/.agents/skills,$HOME/.claude/skills,$HOME/.local/optional-skills` | Comma-separated skill roots; explicitly empty selects no roots. | `src/config.rs:74-89` |
| `RUSTSPACE_DB` | `SKILLROUTER_DB` | `$XDG_DATA_HOME/rustspace/index.db` | Search index database. | `src/config.rs:122` |
| `RUSTSPACE_LEGACY_STORE` | `SKILLROUTER_LEGACY_STORE` | `$XDG_DATA_HOME/rustspace/skillrouter.db` | Compatibility registry and trajectory store. | `src/config.rs:97-99` |
| `RUSTSPACE_EVOLUTION_EVIDENCE_DB_PATH` | `SKILLROUTER_EVOLUTION_EVIDENCE_DB_PATH` | `evidence.db` beside legacy store | Evolution evidence database. | `src/config.rs:100-109` |
| `RUSTSPACE_EVOLUTION_STORAGE_ROOT` | `SKILLROUTER_EVOLUTION_STORAGE_ROOT` | `evolution` beside legacy store | Base path; RustSpace appends `.openspace/evolution` to an explicit value. | `src/config.rs:110-118` |
| `RUSTSPACE_MCP_ADDR` | `SKILLROUTER_MCP_ADDR` | `127.0.0.1:8081` | Main MCP listener address. | `src/config.rs:129` |
| `RUSTSPACE_MCP_TOKEN` | `SKILLROUTER_MCP_TOKEN` | Unset | Bearer authentication for MCP. Unset disables auth with a warning; explicitly empty aborts startup. | `src/mcp.rs:69-73` |
| `RUSTSPACE_MCP_INTERNAL_ADDR` | `SKILLROUTER_MCP_INTERNAL_ADDR` | Unset | Optional separate unauthenticated MCP listener. | `src/mcp.rs:90` |
| `RUSTSPACE_MCP_ALLOWED_HOSTS` | `SKILLROUTER_MCP_ALLOWED_HOSTS` | Unset | Additional allowed Host header values. | `src/mcp.rs:78` |
| `RUSTSPACE_DASHBOARD_ADDR` | `SKILLROUTER_DASHBOARD_ADDR` | `127.0.0.1:7788` | Dashboard listener. | `src/config.rs:130` |
| `RUSTSPACE_DASHBOARD_DIST` | `SKILLROUTER_DASHBOARD_DIST` | Unset | Frontend asset directory served by dashboard. | `src/config.rs:131`; `src/dashboard.rs:754` |
| `RUSTSPACE_DASHBOARD_AUTH` | `SKILLROUTER_DASHBOARD_AUTH` | Unset | Optional Basic auth value in `user:password` form. | `src/dashboard.rs:177-188` |
| `RUSTSPACE_LLM_URL` | `SKILLROUTER_LLM_URL` | Empty | OpenAI-compatible chat endpoint URL. | `src/config.rs:135-138`; `src/llm.rs:47` |
| `RUSTSPACE_LLM_MODEL` | `SKILLROUTER_LLM_MODEL` | Empty | Chat model name. | `src/config.rs:139` |
| `RUSTSPACE_LLM_KEY` | `SKILLROUTER_LLM_KEY` | Empty | Chat endpoint credential. | `src/config.rs:140` |
| `EMBEDDING_BASE_URL` | — | Empty | OpenAI-compatible embedding endpoint URL. | `src/config.rs:123-126` |
| `EMBEDDING_MODEL` | — | Empty | Embedding model name. | `src/config.rs:127` |
| `EMBEDDING_API_KEY` | — | Empty | Embedding endpoint credential. | `src/config.rs:128` |
| `RUSTSPACE_W_LEX` | `SKILLROUTER_W_LEX` | `0.1` | Lexical ranking weight; finite values from 0 through 1 are accepted. | `src/search.rs:28-52` |
| `RUSTSPACE_WORKFLOW_ROOTS` | `SKILLROUTER_WORKFLOW_ROOTS` | Unset | Comma-separated roots used for workflow recordings. | `src/dashboard.rs:306` |
| `RUSTSPACE_RECORDINGS_DIR` | `SKILLROUTER_RECORDINGS_DIR` | `recordings` beside legacy store | Task recording output directory. | `src/recording.rs:11-21` |
| `RUSTSPACE_EVOLUTION_ALLOWED_READ_ROOTS` | `SKILLROUTER_EVOLUTION_ALLOWED_READ_ROOTS` | Unset | Colon-separated extra roots for evidence previews. | `src/dashboard.rs:3161` |
| `RUSTSPACE_SESSION_ID` | `SKILLROUTER_SESSION_ID` | `local` | Session scope for intake idempotency. | `src/evolution.rs:82` |
| `RUSTSPACE_ANALYZE_RETRY_MINUTES` | `SKILLROUTER_ANALYZE_RETRY_MINUTES` | `30` | Retry age threshold for failed or stale analysis. | `src/analysis.rs:312-315` |
| `RUSTSPACE_EVOLUTION_SEMANTIC` | `SKILLROUTER_EVOLUTION_SEMANTIC` | `false` | Enables optional semantic review in evolution authoring. | `src/evolution_authoring.rs:92-95` |
| `RUSTSPACE_EVOLUTION_BEHAVIOR_EVAL` | `SKILLROUTER_EVOLUTION_BEHAVIOR_EVAL` | `false` | Enables behavior-evaluation path. | `src/evolution_authoring.rs:96-99` |
| `RUSTSPACE_PIDFILE` | `SKILLROUTER_PIDFILE` | Unset | PID file used by process metrics. | `src/metrics.rs:103` |
| `RUSTSPACE_METRICS_LOG_MAX_BYTES` | `SKILLROUTER_METRICS_LOG_MAX_BYTES` | `1048576` | Metrics log rotation size threshold. | `src/metrics.rs:266-278` |
| `RUSTSPACE_METRICS_LOG_KEEP` | `SKILLROUTER_METRICS_LOG_KEEP` | `10` | Number of rotated metrics files retained. | `src/metrics.rs:267-278` |
| `HOME` | — | `.` | Fallback home used for default skill and data paths. | `src/config.rs:83-95` |
| `XDG_DATA_HOME` | — | `$HOME/.local/share` | Base for default database paths. | `src/config.rs:90-95` |
| `RUST_LOG` | — | `info` | Tracing filter used if the filter value parses successfully. | `src/main.rs:35-39` |

## MCP security

The main listener binds to loopback by default. An unset `RUSTSPACE_MCP_TOKEN` leaves MCP unauthenticated and emits a warning; an explicitly empty token is an error. When configured, `/mcp` requires a bearer token. `/healthz` remains unauthenticated. Protect credentials with a trusted transport or TLS-terminating proxy; do not send them over untrusted cleartext HTTP.

`RUSTSPACE_MCP_INTERNAL_ADDR` starts a separate unauthenticated listener when set. Bind it only to an interface reachable by trusted clients. `RUSTSPACE_MCP_ALLOWED_HOSTS` supplements accepted Host values; it does not replace network access controls. Container deployments can bind inside the container while publishing host ports only on loopback, as `compose.yml` does.

## Dashboard authorization

Dashboard Basic auth is optional. Set `RUSTSPACE_DASHBOARD_AUTH` to `user:password`; malformed values are rejected by dashboard configuration. The `/api/v1/health` endpoint is exempt from dashboard authentication. Keep the listener on a trusted interface when auth is unset, and use TLS when credentials cross an untrusted network.

`RUSTSPACE_DASHBOARD_DIST` selects the frontend directory. The server reports that no dashboard distribution is configured when this value is unset. The dashboard API can still run without the frontend bundle.

## Model and embeddings

`RUSTSPACE_LLM_URL`, `RUSTSPACE_LLM_MODEL`, and `RUSTSPACE_LLM_KEY` configure the OpenAI-compatible chat endpoint. Leave them empty when using features that do not require model calls. Supply the key through a protected environment or service-secret mechanism.

Set `EMBEDDING_BASE_URL`, `EMBEDDING_MODEL`, and optionally `EMBEDDING_API_KEY` for embedding requests. These variables do not use the legacy prefix aliases. Empty endpoint and model values leave semantic embedding unavailable; lexical indexing and search remain available.

## Data paths

`RUSTSPACE_DIRS` uses comma-separated roots. If the variable is missing, RustSpace derives its default roots from `HOME`; if present but empty, it selects none. `XDG_DATA_HOME` defaults to `$HOME/.local/share`. The index, legacy store, and evidence DB default below `$XDG_DATA_HOME/rustspace`.

An explicit `RUSTSPACE_EVOLUTION_EVIDENCE_DB_PATH` overrides the evidence database path. Otherwise it sits beside the legacy store. An explicit `RUSTSPACE_EVOLUTION_STORAGE_ROOT` receives the `.openspace/evolution` suffix; without it, the evolution directory sits beside the legacy store. Keep database and recording paths writable by the service account.

## Ranking weights

`RUSTSPACE_W_LEX` controls the lexical contribution to ranking. Its default is `0.1`. The implementation accepts finite values in the inclusive range 0 to 1; invalid values produce a warning and use the default. Change it only after comparing search results against your skill collection.

## Metrics and re-analysis

`RUSTSPACE_PIDFILE` supplies the process ID file path for metrics. `RUSTSPACE_METRICS_LOG_MAX_BYTES` controls the metrics log size threshold and defaults to `1048576`; `RUSTSPACE_METRICS_LOG_KEEP` defaults to `10` retained rotated files. Their numeric parsing behavior comes from the metrics implementation.

`RUSTSPACE_ANALYZE_RETRY_MINUTES` defaults to `30` and controls the retry age for failed or stale analysis. `RUSTSPACE_SESSION_ID` defaults to `local` and scopes intake idempotency. `RUSTSPACE_EVOLUTION_SEMANTIC` and `RUSTSPACE_EVOLUTION_BEHAVIOR_EVAL` default to `false`; they enable optional semantic review and behavior evaluation respectively. Boolean flags accept `1`, `true`, and `yes`.
