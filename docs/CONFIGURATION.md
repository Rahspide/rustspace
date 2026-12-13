English | [简体中文](../zh/CONFIGURATION.md) | [Русский](../ru/CONFIGURATION.md)

# Configuration

Every `RUSTSPACE_<suffix>` setting accepts the legacy `SKILLROUTER_<suffix>` name when the new name is unset. The new name wins; using the old name emits a deprecation warning. The three embedding settings retain their unprefixed names. `HOME` and `XDG_DATA_HOME` are standard path inputs.

| Setting | Legacy name | Default | Purpose | Read at |
|---|---|---|---|---|
| `RUSTSPACE_DIRS` | `SKILLROUTER_DIRS` | `$HOME/.agents/skills,$HOME/.claude/skills,$HOME/.local/optional-skills` | Comma-separated skill roots; explicit empty value means no roots. | `src/config.rs:74-89` |
| `RUSTSPACE_DB` | `SKILLROUTER_DB` | `$XDG_DATA_HOME/rustspace/index.db` | Search index database. | `src/config.rs:67-73,122` |
| `RUSTSPACE_LEGACY_STORE` | `SKILLROUTER_LEGACY_STORE` | `$XDG_DATA_HOME/rustspace/skillrouter.db` | OpenSpace-compatible registry and trajectory store. | `src/config.rs:98-100` |
| `RUSTSPACE_EVOLUTION_EVIDENCE_DB_PATH` | `SKILLROUTER_EVOLUTION_EVIDENCE_DB_PATH` | `evidence.db` beside the legacy store | Evolution evidence database. | `src/config.rs:102`, `src/dashboard.rs:280` |
| `RUSTSPACE_EVOLUTION_STORAGE_ROOT` | `SKILLROUTER_EVOLUTION_STORAGE_ROOT` | `evolution` beside the legacy store | Override base; RustSpace appends `.openspace/evolution`. | `src/config.rs:110` |
| `RUSTSPACE_MCP_ADDR` | `SKILLROUTER_MCP_ADDR` | `127.0.0.1:8081` | Main MCP listener. | `src/config.rs:129` |
| `RUSTSPACE_MCP_TOKEN` | `SKILLROUTER_MCP_TOKEN` | Unset | Bearer authentication for main MCP endpoint. | `src/mcp.rs:69` |
| `RUSTSPACE_MCP_INTERNAL_ADDR` | `SKILLROUTER_MCP_INTERNAL_ADDR` | Unset | Optional separate unauthenticated listener. | `src/mcp.rs:90` |
| `RUSTSPACE_MCP_ALLOWED_HOSTS` | `SKILLROUTER_MCP_ALLOWED_HOSTS` | Unset | Additional allowed Host headers. | `src/mcp.rs:78` |
| `RUSTSPACE_W_LEX` | `SKILLROUTER_W_LEX` | `0.1` | Lexical search weight; finite values from 0 to 1 accepted. | `src/search.rs:28-52` |
| `RUSTSPACE_DASHBOARD_ADDR` | `SKILLROUTER_DASHBOARD_ADDR` | `127.0.0.1:7788` | Dashboard bind address. | `src/config.rs:130` |
| `RUSTSPACE_DASHBOARD_DIST` | `SKILLROUTER_DASHBOARD_DIST` | Unset | Built frontend directory to serve. | `src/config.rs:131`, `src/dashboard.rs:754` |
| `RUSTSPACE_DASHBOARD_AUTH` | `SKILLROUTER_DASHBOARD_AUTH` | Unset | Basic authentication value `user:password`. | `src/dashboard.rs:177` |
| `RUSTSPACE_WORKFLOW_ROOTS` | `SKILLROUTER_WORKFLOW_ROOTS` | Unset | Comma-separated workflow recording roots. | `src/dashboard.rs:306` |
| `RUSTSPACE_RECORDINGS_DIR` | `SKILLROUTER_RECORDINGS_DIR` | `recordings` beside legacy store | Task recording output directory. | `src/recording.rs:11-21` |
| `RUSTSPACE_EVOLUTION_ALLOWED_READ_ROOTS` | `SKILLROUTER_EVOLUTION_ALLOWED_READ_ROOTS` | Unset | Colon-separated extra evidence preview roots. | `src/dashboard.rs:3161` |
| `RUSTSPACE_SESSION_ID` | `SKILLROUTER_SESSION_ID` | `local` | Session scope for intake idempotency. | `src/evolution.rs:82` |
| `RUSTSPACE_ANALYZE_RETRY_MINUTES` | `SKILLROUTER_ANALYZE_RETRY_MINUTES` | `30` | Retry age threshold for failed/stale analysis. | `src/analysis.rs:312-315` |
| `RUSTSPACE_EVOLUTION_SEMANTIC` | `SKILLROUTER_EVOLUTION_SEMANTIC` | `false` | Enable optional FIX semantic review. | `src/evolution_authoring.rs:92-95` |
| `RUSTSPACE_EVOLUTION_BEHAVIOR_EVAL` | `SKILLROUTER_EVOLUTION_BEHAVIOR_EVAL` | `false` | Enable behavior-evaluation path. | `src/evolution_authoring.rs:96-99` |
| `RUSTSPACE_LLM_URL` | `SKILLROUTER_LLM_URL` | Empty | OpenAI-compatible chat endpoint. | `src/config.rs:135`, `src/llm.rs:47` |
| `RUSTSPACE_LLM_MODEL` | `SKILLROUTER_LLM_MODEL` | Empty | Chat model name. | `src/config.rs:139` |
| `RUSTSPACE_LLM_KEY` | `SKILLROUTER_LLM_KEY` | Empty | Chat endpoint bearer credential. | `src/config.rs:140` |
| `RUSTSPACE_PIDFILE` | `SKILLROUTER_PIDFILE` | Unset | PID file used by process metrics. | `src/metrics.rs:103` |
| `RUSTSPACE_METRICS_LOG_MAX_BYTES` | `SKILLROUTER_METRICS_LOG_MAX_BYTES` | `1048576` | Metrics output rotation size threshold. | `src/metrics.rs:266-278` |
| `RUSTSPACE_METRICS_LOG_KEEP` | `SKILLROUTER_METRICS_LOG_KEEP` | `10` | Number of rotated metrics files to retain. | `src/metrics.rs:267-278` |
| `EMBEDDING_BASE_URL` | — | Empty | OpenAI-compatible embedding endpoint. | `src/config.rs` |
| `EMBEDDING_MODEL` | — | Empty | Embedding model name. | `src/config.rs` |
| `EMBEDDING_API_KEY` | — | Empty | Embedding endpoint credential. | `src/config.rs` |
| `HOME` | — | `.` | Default home used for skill roots and data path. | `src/config.rs` |
| `XDG_DATA_HOME` | — | `$HOME/.local/share` | Base for default database paths. | `src/config.rs` |
| `RUST_LOG` | — | `info` | Tracing filter. | `src/main.rs` |

## MCP security

The main listener defaults to loopback. An unset MCP token disables authentication and produces a startup warning; an explicitly empty token stops startup. With a token set, `/mcp` requires `Authorization: Bearer <token>`; `/healthz` remains open. `RUSTSPACE_MCP_INTERNAL_ADDR`, when configured, creates a separate unauthenticated listener. Bind it only to a trusted interface. Allowed Host entries supplement the accepted local hosts. Do not send bearer credentials over an untrusted cleartext network; use a protected transport or TLS-terminating proxy. Dashboard Basic auth is optional; `/api/v1/health` is exempt, so keep an open dashboard on a trusted network.

Unset path variables use `$XDG_DATA_HOME`, or `$HOME/.local/share` when unset. Path-valued overrides that are blank are ignored. Boolean evolution flags accept `1`, `true`, and `yes`.
