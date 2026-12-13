# Configuration

Environment is read by the process. Unless stated otherwise, unset variables use the defaults below. Paths use `$XDG_DATA_HOME`, default `$HOME/.local/share` (`HOME` defaults to `.`). Empty path overrides are ignored; `SKILLROUTER_DIRS` is different: an explicitly empty value means no roots. Lines identify the code reading each setting.

| Variable | Default | Effect; read at |
|---|---|---|
| `SKILLROUTER_DIRS` | `$HOME/.agents/skills,$HOME/.claude/skills,$HOME/.local/optional-skills` | Comma-separated skill roots; `src/config.rs:50` |
| `SKILLROUTER_DB` | `$XDG_DATA_HOME/skillrouter/index.db` | Search index; `src/config.rs:100` |
| `SKILLROUTER_LEGACY_STORE` | `$XDG_DATA_HOME/skillrouter/skillrouter.db` | Registry, trajectories and analysis store; `src/config.rs:75` |
| `SKILLROUTER_EVOLUTION_EVIDENCE_DB_PATH` | `evidence.db` beside the store | Evolution evidence database; `src/config.rs:80`, `src/dashboard.rs:280` |
| `SKILLROUTER_EVOLUTION_STORAGE_ROOT` | `evolution` beside the store | When set, uses `<value>/.openspace/evolution`; staging root; `src/config.rs:88` |
| `SKILLROUTER_MCP_ADDR` | `127.0.0.1:8081` | MCP bind address |
| `SKILLROUTER_MCP_TOKEN` | unset | Bearer token; unset permits anonymous access with a startup warning, empty fails startup |
| `SKILLROUTER_MCP_INTERNAL_ADDR` | unset | Optional separate unauthenticated MCP listener |
| `SKILLROUTER_MCP_ALLOWED_HOSTS` | unset | Additional comma-separated allowed Host headers |
| `SKILLROUTER_W_LEX` | `0.1` | Lexical ranking weight from 0 to 1; invalid values warn and fall back |
| `SKILLROUTER_DASHBOARD_ADDR` | `127.0.0.1:7788` | Dashboard bind address; `src/config.rs:111` |
| `SKILLROUTER_DASHBOARD_DIST` | unset | Optional static dashboard distribution; `src/config.rs:113` |
| `SKILLROUTER_DASHBOARD_AUTH` | unset | Dashboard Basic auth `user:password`; health remains open; malformed value fails closed; `src/dashboard.rs:177` |
| `SKILLROUTER_WORKFLOW_ROOTS` | unset | Comma-separated workflow roots; unset disables workflow discovery; `src/dashboard.rs:306` |
| `SKILLROUTER_RECORDINGS_DIR` | `recordings` beside the store | Root for task recordings |
| `SKILLROUTER_EVOLUTION_ALLOWED_READ_ROOTS` | unset | Colon-separated additional allowed evidence preview roots; store and evidence parents are already allowed; `src/dashboard.rs:3198` |
| `SKILLROUTER_SESSION_ID` | `local` | Session scope for intake idempotency; `src/evolution.rs:82` |
| `SKILLROUTER_ANALYZE_RETRY_MINUTES` | `30` | Minutes a report row may stay unanalyzed before `evolve --drain` re-analyzes it; `src/analysis.rs:314` |
| `SKILLROUTER_EVOLUTION_SEMANTIC` | false | Enable optional FIX semantic review, warnings only; `src/evolution_authoring.rs:92` |
| `SKILLROUTER_EVOLUTION_BEHAVIOR_EVAL` | false | Enable behavior-evaluation path, whose built-in worker cannot approve; `src/evolution_authoring.rs:96` |
| `SKILLROUTER_LLM_URL` | unset | OpenAI-compatible chat base URL; `src/config.rs:117` |
| `SKILLROUTER_LLM_MODEL` | unset | Chat model; `src/config.rs:121` |
| `SKILLROUTER_LLM_KEY` | empty | Chat bearer credential; `src/config.rs:123` |
| `SKILLROUTER_PIDFILE` | unset | PID file used for process metrics; `src/metrics.rs:103` |
| `SKILLROUTER_METRICS_LOG_MAX_BYTES` | `1048576` | Rotate the `metrics --out` file once the next block would pass this size; invalid values warn and fall back; `src/metrics.rs:266` |
| `SKILLROUTER_METRICS_LOG_KEEP` | `10` | Rotated files kept beside the live one (`.1` is newest); invalid values warn and fall back; `src/metrics.rs:267` |
| `EMBEDDING_BASE_URL` | unset | OpenAI-compatible embedding base URL; `src/config.rs:102` |
| `EMBEDDING_MODEL` | unset | Embedding model; `src/config.rs:106` |
| `EMBEDDING_API_KEY` | empty | Embedding bearer credential; `src/config.rs:108` |
| `XDG_DATA_HOME` | `$HOME/.local/share` | Base for default database paths; `src/config.rs:67` |
| `HOME` | `.` | Base for default skill roots and data home; `src/config.rs:60`, `src/config.rs:70` |
| `RUST_LOG` | `info` | Tracing filter via `EnvFilter`; `src/main.rs:35` |

Boolean flags accept `1`, `true`, or `yes` (case-sensitive). Socket read/write timeouts are fixed at 120 seconds, analysis waits at most 60 seconds, and SQLite busy timeout is 5 seconds; these are not environment settings. See [architecture](ARCHITECTURE.md).

## MCP security

The main MCP listener binds to loopback by default. When `SKILLROUTER_MCP_TOKEN` is unset, it permits anonymous access and emits only a startup warning; `fix_skill` can write skill files. Set a non-empty token for any non-loopback binding and use a protected transport. `SKILLROUTER_MCP_INTERNAL_ADDR` starts a separate tokenless listener even when the main listener has a token; restrict it to a trusted interface.
