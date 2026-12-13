English | [简体中文](zh/MCP_TOOLS.md) | [Русский](ru/MCP_TOOLS.md)

# MCP tools

RustSpace exposes the Model Context Protocol over Streamable HTTP at `/mcp`. The default listener address is `127.0.0.1:8081`; configure it with `RUSTSPACE_MCP_ADDR`. The optional `RUSTSPACE_MCP_INTERNAL_ADDR` starts a second listener with the same MCP routes and host allowlist but without bearer authentication. The external listener requires `Authorization: Bearer <token>` when `RUSTSPACE_MCP_TOKEN` is set. An empty token prevents startup; an unset token disables authentication. `GET /healthz` returns `{"status":"ok"}`.

The server allows `localhost`, `127.0.0.1`, and `::1` hosts by default. `RUSTSPACE_MCP_ALLOWED_HOSTS` adds comma-separated hosts. Configure the client URL to include `/mcp`. Keep the bearer token in the client's secret store or environment-backed configuration.

## Connect a client

### OpenCode

Add a remote MCP server to the OpenCode configuration. Supply the header only when the listener requires authentication:

```json
{
  "mcp": {
    "rustspace": {
      "type": "remote",
      "url": "http://127.0.0.1:8081/mcp",
      "headers": { "Authorization": "Bearer YOUR_TOKEN" }
    }
  }
}
```

Without authentication, omit `headers`. The sample address is the default loopback listener; use the address reachable from the OpenCode process.

### Claude Code

Register the HTTP endpoint:

```sh
claude mcp add --transport http rustspace http://127.0.0.1:8081/mcp
```

If authentication is enabled, configure the bearer header using the Claude Code version's supported header or secret mechanism. Do not put a real token in shared files.

### Generic MCP clients

Choose Streamable HTTP, initialize an MCP session, then call `tools/list` and `tools/call`. Send tool arguments as a JSON object and include the bearer Authorization header when required. Tool-call results contain one text content block holding serialized JSON. The protocol-level result is successful even when the JSON text describes an application error; inspect the `error` or `status` fields.

## Result conventions

Every call returns one MCP text block with JSON serialized as text and `isError` false. Most failures are JSON payloads rather than MCP protocol errors. The published output schemas for the seven compatibility tools wrap the payload text in a required `result` string. `get_skill`, `list_skills`, and `report_task_result` are RustSpace tools; their serialized payloads also arrive in the text block.

The schemas below distinguish required arguments from optional ones. `null` defaults mean an argument may be omitted and the implementation treats it as absent. JSON types are `string`, `integer`, `boolean`, and arrays of strings.

## Local tools

### `search_skills`

Search the local skill index. The implementation uses hybrid search and returns the best hits in score order.

| Argument | Type | Required | Default | Description |
|---|---|---:|---|---|
| `query` | string | Yes | — | Search text. |
| `limit` | integer | No | `20` | Maximum hit count; capped at 100. |

Response fields:

| Field | Type | Meaning |
|---|---|---|
| `results` | array | Search hits. |
| `results[].skill_id` | string | Indexed skill identifier. |
| `results[].name` | string | Skill name. |
| `results[].description` | string | Skill description. |
| `results[].source` | string | Source label, currently `openspace-local`. |
| `results[].score` | number | Search score. |
| `count` | integer | Number of returned hits. |
| `source` | string | Response source, currently `local`. |

Example request:

```json
{"query":"write a unit test","limit":5}
```

Example response text:

```json
{"results":[{"skill_id":"testing","name":"testing","description":"Testing procedures","source":"openspace-local","score":0.72}],"count":1,"source":"local"}
```

Scores and hits depend on the current index and search services. Search errors use `{"error":"..."}`. The requested limit defaults to 20 and cannot exceed `MAX_LIMIT` (100).

### `get_skill`

Read one indexed skill by name without a separate filesystem read. Lookup tries an exact name first, then a case-insensitive match. The body contains at most 20,000 Unicode characters.

| Argument | Type | Required | Default | Description |
|---|---|---:|---|---|
| `name` | string | Yes | — | Skill name, such as one returned by search or listing. |

Response fields:

| Field | Type | Meaning |
|---|---|---|
| `skill_id` | string | Indexed identifier. |
| `name` | string | Matched skill name. |
| `description` | string | Indexed description. |
| `path` | string | Indexed skill file path. |
| `category` | string | Indexed category. |
| `body` | string | Indexed body, truncated after 20,000 characters. |

Example request:

```json
{"name":"testing"}
```

Example response text:

```json
{"skill_id":"testing","name":"testing","description":"Testing procedures","path":"/skills/testing/SKILL.md","category":"workflow","body":"# Testing\n..."}
```

A missing name returns `{"error":"name is required"}`. A name absent from the index returns `{"error":"skill not found: <name>"}`. The path is metadata; the tool returns the indexed body rather than reading a path supplied by the caller.

### `list_skills`

List indexed skills in name order. By default, the query includes only rows whose `is_active` and `enabled` flags are both true.

| Argument | Type | Required | Default | Description |
|---|---|---:|---|---|
| `category` | string | No | `null` | Restrict results to the exact category. |
| `limit` | integer | No | `100` | Maximum rows on this page. |
| `offset` | integer | No | `0` | Number of matching rows to skip. |
| `include_inactive` | boolean | No | `false` | Include inactive or disabled rows when true. |

Response fields:

| Field | Type | Meaning |
|---|---|---|
| `items` | array | Rows on this page. |
| `items[].name` | string | Skill name. |
| `items[].description` | string | Skill description. |
| `items[].category` | string | Category. |
| `items[].is_active` | boolean | Indexed active flag. |
| `count` | integer | Number of rows on this page. |
| `total` | integer | Number of rows matching filters before pagination. |

Example request:

```json
{"category":"workflow","limit":20,"offset":0,"include_inactive":false}
```

Example response text:

```json
{"items":[{"name":"testing","description":"Testing procedures","category":"workflow","is_active":true}],"count":1,"total":1}
```

`include_inactive` includes rows with either `is_active=0` or `enabled=0`. Large unsigned limit and offset values are clamped to SQLite's signed 64-bit maximum before querying.

### `execute_task`

Select a local skill for a task and return the skill instructions to the caller. This is delegated execution: the caller's own session follows the returned instructions. The tool does not run a separate agent loop.

| Argument | Type | Required | Default | Description |
|---|---|---:|---|---|
| `task` | string | Yes | — | Task description. Must not be blank. |
| `skill_name` | string | No | — | Select this skill directly; exact name first, then case-insensitive lookup. |

Response on a selected skill:

| Field | Type | Meaning |
|---|---|---|
| `status` | string | `success`. |
| `mode` | string | `delegated`. |
| `skill` | object | Selected skill metadata: `skill_id`, `name`, `description`, `path`, `category`. |
| `response` | string | Skill body and instructions for the caller to perform the task. |
| `skills_used` | array of strings | Selected skill names. |
| `evolved_skills` | array | Empty in this implementation. |
| `upload_ready` | boolean | `false` in this implementation. |
| `next` | string | Instruction to run the skill in the caller's session. |
| `task_id` | string | Identifier to use with `report_task_result`. |

Example request:

```json
{"task":"Add validation to the CSV import","skill_name":"csv"}
```

Example response text:

```json
{"status":"success","mode":"delegated","skill":{"skill_id":"csv","name":"csv","description":"CSV handling","path":"/skills/csv/SKILL.md","category":"workflow"},"response":"# Skill: csv\n...\n## Now do this\n...","skills_used":["csv"],"evolved_skills":[],"upload_ready":false,"next":"run the skill in the caller's session","task_id":"task_0123456789abcdef01234567"}
```

The original OpenSpace `execute_task` also had `workspace_dir`, `max_iterations`, `skill_dirs`, and `search_scope`; RustSpace does not accept or use these arguments. When `skill_name` is omitted, the implementation searches for the task and selects the best hit only if its score is at least 0.35. Otherwise it returns `status: "no_match"` with up to three candidate names and descriptions and a hint. When supplied, `skill_name` selects the named skill directly, using exact-name lookup first and case-insensitive lookup as fallback. `response` includes at most 20,000 body characters. The implementation records invocation data best-effort.

### `fix_skill`

Ask the configured model to rewrite one skill's `SKILL.md` in the requested direction. A validated rewrite is backed up and atomically written; a rejected rewrite does not replace the file.

| Argument | Type | Required | Default | Description |
|---|---|---:|---|---|
| `skill_dir` | string | Yes in published schema | — | Skill directory. The implementation also accepts `skill_name` as an alternative. |
| `direction` | string | Yes | — | Requested change; must not be blank. |
| `skill_name` | string | No, implementation extension | — | Resolve a skill through the index when `skill_dir` is absent. |

Response when written:

| Field | Type | Meaning |
|---|---|---|
| `status` | string | `fixed`. |
| `skill` | object | Skill metadata: `skill_id`, `name`, `description`, `path`, `category`. |
| `changed_files` | array of strings | Contains `SKILL.md`. |
| `backup` | string | Path of the pre-fix backup. |
| `summary` | string | Character-count change and requested direction. |
| `task_id` | string | Identifier for `report_task_result`. |

Rejected model output returns `{"status":"rejected","reason":"...","task_id":"..."}`. Other failures use `status: "error"` and an `error` field.

Example request:

```json
{"skill_dir":"/skills/testing","direction":"Clarify when to use table-driven tests"}
```

Example response text:

```json
{"status":"fixed","skill":{"skill_id":"testing","name":"testing","description":"Testing procedures","path":"/skills/testing/SKILL.md","category":"workflow"},"changed_files":["SKILL.md"],"backup":"/skills/testing/SKILL.md.bak-pre-fix-20261206T074530Z","summary":"rewrote SKILL.md (400 -> 430 chars) per: Clarify when to use table-driven tests","task_id":"task_0123456789abcdef01234567"}
```

A target directory must resolve inside a configured skill root, and it must contain `SKILL.md`. The configured LLM URL must be non-empty. The validator rejects empty output, a whole-file code fence, malformed or missing frontmatter, an empty body, dropped or retyped original frontmatter keys, and rewrites smaller than half or larger than twice the original character count. The tool records failure best-effort. The model endpoint timeout is 120 seconds.

### `report_task_result`

Record the caller's completion signal for a `task_id` returned by `execute_task` or `fix_skill`. The tool stores an analysis row and attempts one model analysis; the recorded row remains when analysis or parsing fails.

| Argument | Type | Required | Default | Description |
|---|---|---:|---|---|
| `task_id` | string | Yes | — | Non-blank task identifier returned by a task tool. |
| `status` | string, `success` or `failed` | Yes | — | Whether the task succeeded. |
| `summary` | string | No | `""` | Short outcome summary. |
| `details` | string | No | `null` | Optional extra context. |

Response fields on a recorded report:

| Field | Type | Meaning |
|---|---|---|
| `status` | string | `recorded`. |
| `task_id` | string | Recorded identifier. |
| `analyzed` | boolean | Whether model analysis completed. |
| `reason` | string, optional | Analysis failure reason; omitted when absent. |

Example request:

```json
{"task_id":"task_0123456789abcdef01234567","status":"success","summary":"Added the validation and tests."}
```

Example response text:

```json
{"status":"recorded","task_id":"task_0123456789abcdef01234567","analyzed":true}
```

`task_id` is trimmed and must be non-empty. Any status other than `success` or `failed` returns an error. An unknown task returns `{"error":"unknown task_id: ...","status":"error"}`. Analysis is bounded to 60 seconds. When analysis finds suggestions, evolution intake runs best-effort; intake failure does not invalidate the recorded report.

## Cloud compatibility tools

Cloud settings are available through `RUSTSPACE_CLOUD_URL`, `RUSTSPACE_CLOUD_API_KEY`, `RUSTSPACE_CLOUD_AGENT_NAME`, and `RUSTSPACE_CLOUD_MODE`. `cloud_auth_flow` with action `status` reports the configured mode and missing settings. With mode `off` or no API key, tools report “cloud not configured”; with mode `live` and a key, they report “configured, but the client is not included in this build.” The original cloud client has not been ported, so this build has no HTTPS client. The `open-space.cloud` service is operational. Other cloud operations do not authenticate, browse, import, upload, or contact a cloud service.

### `cloud_auth_flow`

| Argument | Type | Required | Default |
|---|---|---:|---|
| `action` | string | Yes | — |
| `email` | string or null | No | `null` |
| `password` | string or null | No | `null` |
| `name` | string or null | No | `null` |
| `agent_name` | string | No | `rustspace-local-agent` |
| `agent_id` | string or null | No | `null` |
| `persist` | boolean | No | `true` |
| `credentials_path` | string or null | No | `null` |

The `status` action reports the configured cloud mode and missing settings. Other supported actions are `bootstrap_agent_key`, `list_agents`, `login_user`, `register_user`, `rotate_agent_key`, and `verify_agent_key`. An unsupported action returns a `status: "error"` payload listing valid actions. A valid action still needs a non-empty `email`; otherwise it returns `email is required`. With valid arguments it returns exactly:

```json
{"error":"cloud auth is not configured: this build runs without the OpenSpace cloud backend","status":"error"}
```

Example request:

```json
{"action":"list_agents","email":"user@example.invalid"}
```

Example response text:

```json
{"error":"cloud auth is not configured: this build runs without the OpenSpace cloud backend","status":"error"}
```

The tool does not use password, name, agent, persistence, or credentials-path values to perform cloud operations in this build.

### `cloud_browse_skills`

| Argument | Type | Required | Default |
|---|---|---:|---|
| `action` | string | Yes | — |
| `query` | string or null | No | `null` |
| `search_id` | string or null | No | `null` |
| `package_ids` | array of strings or null | No | `null` |
| `package_id` | string or null | No | `null` |
| `cloud_skill_id` | string or null | No | `null` |
| `target_dir` | string or null | No | `null` |
| `local_category` | string or null | No | `null` |
| `local_category_path` | string or null | No | `null` |
| `limit` | integer | No | `8` |
| `audience` | string | No | `requester_visible` |
| `artifact_filter` | string | No | `downloadable_only` |
| `max_packages_per_pull` | integer | No | `40` |
| `max_skills_per_pull` | integer | No | `40` |

Valid actions: `local_placement`, `local_taxonomy`, `recall`, `pull_projection`, `search_skills`, `fetch_skill_detail`, `import_skill`, `import_package_bundle`. Unknown actions return `status: "error"`, code `UNKNOWN_CLOUD_BROWSE_ACTION`, the supplied action, valid actions, and a recommended sequence. The recommended sequence is `recall`, `pull_projection`, `search_skills`, `fetch_skill_detail`, `local_placement`, `import_skill`.

For `local_taxonomy` and `local_placement`, a configured legacy store that exists yields `{"error":"local taxonomy is not ported: use the dashboard skills list in this build","status":"error"}`. If that store is absent or does not exist, the response is `{"error":"unable to open database file","status":"error"}`. Every other valid action returns:

```json
{"error":"cloud browsing is not configured: this build runs without the OpenSpace cloud backend","status":"error"}
```

Example request:

```json
{"action":"search_skills","query":"testing","limit":8}
```

Example response text:

```json
{"error":"cloud browsing is not configured: this build runs without the OpenSpace cloud backend","status":"error"}
```

### `upload_skill`

| Argument | Type | Required | Default |
|---|---|---:|---|
| `skill_dir` | string | Yes | — |
| `visibility` | string | No | `private` |
| `cloud_package_path` | string or null | No | `null` |
| `cloud_package_id` | string or null | No | `null` |
| `cloud_parent_package_id` | string or null | No | `null` |
| `cloud_new_package_segment` | string or null | No | `null` |
| `cloud_sub_domain_package_id` | string or null | No | `null` |
| `cloud_package_query` | string or null | No | `null` |
| `cloud_package_path_prefix` | string or null | No | `null` |
| `cloud_package_limit` | integer | No | `12` |
| `origin` | string or null | No | `null` |
| `parent_local_skill_ids` | array of strings or null | No | `null` |
| `owner_agent_id` | string or null | No | `null` |
| `submitted_skill_id` | string or null | No | `null` |
| `content_diff` | string or null | No | `null` |

The tool checks that `skill_dir` contains a file named `SKILL.md`, then reports that upload is unavailable. Missing `skill_dir` returns `{"error":"skill_dir is required"}`; a missing file returns `{"error":"SKILL.md not found in <dir>"}`. With a file present, the response is:

```json
{"error":"cloud upload is not configured: this build runs without the OpenSpace cloud backend"}
```

Example request:

```json
{"skill_dir":"/skills/testing","visibility":"private"}
```

Example response text:

```json
{"error":"cloud upload is not configured: this build runs without the OpenSpace cloud backend"}
```

## Typical workflows

### Find a skill

Call `search_skills` with a task-oriented query. Use `get_skill` for the full indexed metadata and body of a promising result; use `list_skills` when you need category browsing or paging.

```json
{"query":"validate imported CSV rows","limit":5}
```

### Execute a task with a skill

Call `execute_task` with a concrete task. Follow the returned `response` in the caller's session. If automatic matching returns `no_match`, inspect `candidates`, refine the query, or explicitly select a skill with the implementation-supported `skill_name` argument.

```json
{"task":"Validate imported CSV rows and add tests"}
```

### Report the outcome

After performing the task, call `report_task_result` with the returned `task_id`, `success` or `failed`, and a concise factual summary. Add `details` when more context helps analysis.

```json
{"task_id":"task_0123456789abcdef01234567","status":"success","summary":"Added row validation and tests; test suite passed."}
```

### Propose a skill correction

Call `fix_skill` with the skill directory and a specific `direction`. Review its result: `fixed` includes a backup path; `rejected` explains why the candidate did not pass validation. Report the resulting task outcome with `report_task_result`.

```json
{"skill_dir":"/skills/testing","direction":"Add explicit guidance for table-driven tests"}
```
