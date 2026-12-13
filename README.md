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

Requires Docker Compose, curl, and Python 3. Replace `<repository-url>` with the real URL, which will be set at publication. Start the demo with five bundled skills:

```bash
git clone <repository-url>
cd skillrouter
docker compose -f compose.demo.yml build
docker compose -f compose.demo.yml run --rm skillrouter skillrouter index
docker compose -f compose.demo.yml up -d
curl -fsS http://127.0.0.1:7788/search >/dev/null
# Open http://127.0.0.1:7788/search in a browser.
curl -sS -D headers.txt -o /dev/null \
  -H 'Content-Type: application/json' -H 'Accept: application/json, text/event-stream' \
  -d '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"curl","version":"1"}}}' http://127.0.0.1:8081/mcp
SESSION=$(python3 -c 'import sys; print(next(x.split(":",1)[1].strip() for x in open(sys.argv[1]) if x.lower().startswith("mcp-session-id:")))' headers.txt)
curl -sS -o /dev/null -H 'Content-Type: application/json' -H 'Accept: application/json, text/event-stream' \
  -H "Mcp-Session-Id: $SESSION" -d '{"jsonrpc":"2.0","method":"notifications/initialized","params":{}}' http://127.0.0.1:8081/mcp
curl -sS -H 'Content-Type: application/json' -H 'Accept: application/json, text/event-stream' \
  -H "Mcp-Session-Id: $SESSION" -d '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"search_skills","arguments":{"query":"python test"}}}' http://127.0.0.1:8081/mcp
docker compose -f compose.demo.yml down
```

The named volume persists the index. `/search` needs no dashboard assets; the full dashboard requires a separate assets mount and `SKILLROUTER_DASHBOARD_DIST` pointing to it. The demo leaves the LLM and embedding settings empty: `search_skills` uses lexical search without an LLM. `execute_task` also needs no LLM: it returns skill guidance for the caller to execute; model-backed operations such as `fix_skill` need an LLM.

To configure an LLM, copy `.env.example` to `.env`, set `SKILLROUTER_LLM_URL` to a reachable OpenAI-compatible base URL, `SKILLROUTER_LLM_MODEL` to its model, and `SKILLROUTER_LLM_KEY` if required. For a service on the Docker host, use `http://host.docker.internal:<port>/v1` on Docker Desktop. On Linux, add this mapping in a local Compose override under `services.skillrouter`:

```yaml
extra_hosts:
  - "host.docker.internal:host-gateway"
```

Run Compose with `-f compose.demo.yml -f <override-file>` on each command. The service must listen on an interface reachable from the container; host loopback is not container loopback. The HTTP client does not support HTTPS: use a local proxy or a plain-HTTP endpoint. Optional embedding settings are in `.env.example`.

Without an embedding URL, indexing and search use lexical-only mode. `fix_skill` and `report_task_result` analysis require an LLM; a report is still recorded if analysis cannot run.

## Configuration

| Variable | Default | Purpose |
|---|---|---|
| `SKILLROUTER_DIRS` | `$HOME/.agents/skills,$HOME/.claude/skills,$HOME/.local/optional-skills` | Skill roots |
| `SKILLROUTER_DB` | `$XDG_DATA_HOME/skillrouter/index.db` | Search index |
| `SKILLROUTER_W_LEX` | `0.1` | Lexical ranking weight, range 0–1; production uses 0.5. Other weights remain constants. |
| `SKILLROUTER_MCP_ADDR` | `127.0.0.1:8081` | MCP listener |
| `SKILLROUTER_LLM_URL` | unset | Chat endpoint; model-backed tools are disabled without it |
| `SKILLROUTER_LLM_MODEL` | unset | Chat model |
| `EMBEDDING_BASE_URL` | unset | Embedding endpoint; unset uses lexical search |
| `EMBEDDING_MODEL` | unset | Embedding model |

See [configuration](docs/CONFIGURATION.md) for all settings and fallback paths.

## MCP exposure

MCP binds to `127.0.0.1:8081` by default. If `SKILLROUTER_MCP_TOKEN` is unset, the server only warns at startup and allows anonymous access, including the write tool `fix_skill`. Set a non-empty token before binding to a non-loopback address; use a protected transport for remote access. `SKILLROUTER_MCP_INTERNAL_ADDR` enables a separate **tokenless** listener: keep it on a trusted interface, preferably loopback. An explicitly empty token fails startup.

## MCP tools

Each tool returns a text block containing a JSON payload; failures are payloads rather than MCP protocol errors. Required arguments are from `tools/list`.

| Tool | Purpose | Required arguments |
|---|---|---|
| `search_skills` | Search the skill index. `limit` defaults to 20 and is capped at 100. | `query` |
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
