# SkillRouter

SkillRouter is a Rust rewrite of an earlier Python skill engine. It exposes agent skills through MCP, combining local search with task evidence and a reviewable evolution pipeline so clients can discover and improve skills without depending on the original engine.

## Features

- SQLite FTS5 and F2LLM-compatible embedding search, with lexical fallback.
- Skill lookup, registry metadata, task execution guidance and task-result analysis.
- Evidence-backed candidate triage, model authoring, validation and staging.
- Dashboard API, standalone search page, Prometheus text metrics and parity harness.
- Streamable HTTP MCP; cloud tools return disabled responses, not a cloud implementation.

```mermaid
flowchart LR
    C[MCP client] --> M[MCP server]
    M --> I[Search index SQLite]
    M --> S[Skill store SQLite]
    M --> L[LLM endpoint]
    I --> E[Embedding endpoint]
    S --> A[Analyzer and evolution]
    A --> V[Evidence SQLite and staging]
    A --> L
    D[Dashboard] --> I
    D --> S
    D --> V
```

## Quick start

Requires Rust, Cargo, curl, and Python 3 for extracting the MCP session header. This isolates all data in a temporary directory; replace the skill path with your own.

```bash
cargo build --release
export SKILLROUTER_HOME="$(mktemp -d)"
export XDG_DATA_HOME="$SKILLROUTER_HOME/data"
export SKILLROUTER_DIRS="$SKILLROUTER_HOME/skills"
mkdir -p "$SKILLROUTER_DIRS"
./target/release/skillrouter init
./target/release/skillrouter index
./target/release/skillrouter serve-mcp &
SERVER_PID=$!
curl --retry 10 --retry-connrefused --retry-delay 0 -sS -D "$SKILLROUTER_HOME/headers" -o "$SKILLROUTER_HOME/initialize" \
  -H 'Content-Type: application/json' -H 'Accept: application/json, text/event-stream' \
  -d '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"curl","version":"1"}}}' http://127.0.0.1:8081/mcp
SESSION=$(python3 -c 'import sys; print(next(x.split(":",1)[1].strip() for x in open(sys.argv[1]) if x.lower().startswith("mcp-session-id:")))' "$SKILLROUTER_HOME/headers")
curl -sS -o /dev/null -H 'Content-Type: application/json' -H 'Accept: application/json, text/event-stream' \
  -H "Mcp-Session-Id: $SESSION" -d '{"jsonrpc":"2.0","method":"notifications/initialized","params":{}}' http://127.0.0.1:8081/mcp
curl -sS -H 'Content-Type: application/json' -H 'Accept: application/json, text/event-stream' \
  -H "Mcp-Session-Id: $SESSION" -d '{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}' http://127.0.0.1:8081/mcp
kill "$SERVER_PID"
```

The first index can be empty. Embeddings require a running compatible endpoint; indexing and search can fall back to lexical search. Remove the temporary directory using your environment's safe cleanup procedure.

## Configuration

| Variable | Default | Purpose |
|---|---|---|
| `SKILLROUTER_DIRS` | `$HOME/.agents/skills,$HOME/.claude/skills,$HOME/.local/optional-skills` | Skill roots |
| `SKILLROUTER_DB` | `$XDG_DATA_HOME/skillrouter/index.db` | Search index |
| `SKILLROUTER_W_LEX` | `0.1` | Lexical ranking weight, range 0–1; production uses 0.5. Other weights remain constants. |
| `SKILLROUTER_MCP_ADDR` | `127.0.0.1:8081` | MCP listener |
| `SKILLROUTER_LLM_URL` | `http://127.0.0.1:PORT/v1` | Chat endpoint |
| `EMBEDDING_BASE_URL` | `http://127.0.0.1:PORT/v1` | Embedding endpoint |

See [configuration](docs/CONFIGURATION.md) for all settings and fallback paths.

## MCP tools

Each tool returns a text block containing a JSON payload; failures are payloads rather than MCP protocol errors. Required arguments are from `tools/list`.

| Tool | Purpose | Required arguments |
|---|---|---|
| `search_skills` | Search the skill index. | `query` |
| `execute_task` | Select skills and return task execution guidance. | `task` |
| `fix_skill` | Rewrite a skill with the chat model after validation and backup. | `skill_dir`, `direction` |
| `report_task_result` | Record completion and run analysis. | `task_id`, `status` |
| `get_skill` | Read indexed skill metadata and body. | `name` |
| `list_skills` | List indexed skills. | None |
| `cloud_auth_flow` | Cloud compatibility response; cloud is disabled. | `action` |
| `cloud_browse_skills` | Cloud compatibility response; cloud is disabled. | `action` |
| `upload_skill` | Cloud compatibility response; cloud is disabled. | `skill_dir` |

## Evolution

1. Task reports produce analysis and suggested actions.
2. Intake freezes evidence and triages FIX, CAPTURED, and DERIVED candidates.
3. Candidates requiring review must be admitted explicitly.
4. Authoring validates and stages changes; CAPTURED requires semantic approval.
5. **Evolution never auto-applies.** An operator must run `evolve --apply`.

Details: [evolution](docs/EVOLUTION.md), [architecture](docs/ARCHITECTURE.md), and [operations](docs/OPERATIONS.md).

## Development

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --quiet
```

## License & attribution

MIT; see [LICENSE](LICENSE) and [NOTICE](NOTICE).

Container deployment: see [operations](docs/OPERATIONS.md#container-deployment).
