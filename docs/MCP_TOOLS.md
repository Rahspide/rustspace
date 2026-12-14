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

With `RUSTSPACE_CLOUD_TELEMETRY=on` and a configured cloud, the report also sends one `task-reported` event: `status` (`success` or `failed`), `task_id`, `request_id`, `occurred_at`, and the original client's `redaction_level: "redacted"` with `redaction_performed_by: "client"`. The summary and the details are never sent. A refused or failed send is a debug log line: the answer above is unchanged. With the flag unset or `off`, no request leaves and this tool never touches the network.

## Cloud compatibility tools

Settings are `RUSTSPACE_CLOUD_URL` (the address), `RUSTSPACE_CLOUD_API_KEY` (optional), `RUSTSPACE_CLOUD_AGENT_NAME`, `RUSTSPACE_CLOUD_MODE`, and `RUSTSPACE_CLOUD_TELEMETRY` (off by default). The address is not baked in and no service is implied: you run the server, you name it. The wire protocol is compatible with the OpenSpace cloud API — the original project's service is the source of the protocol only, and nothing here points at it. This build ports twenty actions: the account and agent-key calls, the key check, package recall and pull, the package tree, the server-side upload-placement read, the skill search, the skill detail, the skill and package bundle import, the skill upload, and telemetry. The task-trace artifact upload (`POST /api/v2/telemetry/task-trace-artifacts`, multipart) is what stays out. `cloud_auth_flow` with action `status` reports the configured mode and what is still missing.

Telemetry is automatic only when you ask: the original client sends it itself, while this build keeps it off unless `RUSTSPACE_CLOUD_TELEMETRY=on`, and then sends `task-reported` after `report_task_result` and `evolve-reported` after an `evolve --apply` run. The body carries `status`, `task_id`, `request_id`, `occurred_at` and the original's redaction defaults — never the summary, the details or any skill text — and a failed send is a debug log line that leaves the tool's answer untouched. The `cloud_telemetry` tool sends one event deliberately; the original has no such tool.

`RUSTSPACE_CLOUD_URL` is required for any call, and the API key is not: a server of your own may want no credential. With mode `off` or no URL, every cloud action stops at `cloud is not configured: set RUSTSPACE_CLOUD_URL and RUSTSPACE_CLOUD_MODE=live (see docs/CONFIGURATION.md); the API key is optional and the address is yours to choose` (only the missing settings are named) and no request leaves the process.

The base URL may be `http://` or `https://`; the client appends `/api/v2` for the reads and the sign-in endpoints and `/api/v1` for the agent calls. HTTPS presents the host as SNI (an IP literal sends none), verifies the chain against the Mozilla roots compiled into the binary (`webpki-roots`), and stops with a message naming the TLS failure when verification does not pass:

```json
{"status":"error","code":"CLOUD_UNAVAILABLE","message":"TLS refused by cloud.example:443: invalid peer certificate: UnknownIssuer","retryable":true}
```

Every call carries `User-Agent: RustSpace-Client/0.1` and `Accept: application/json`; `X-API-Key: <RUSTSPACE_CLOUD_API_KEY>` is sent only when the key is set, and a call without a key carries no authorization header at all. The three sign-in endpoints are the exception: they send no credential of any kind, not even a configured key. The agent calls send `Authorization: Bearer <access_token>` from `login_user`, or `X-API-Key: <agent api_key>` for `auth_me`. JSON bodies add `Content-Type: application/json`. The key and the password are never logged, echoed, or returned: only `api_key_configured` and `key_configured` report the key's presence, and any body that echoes the password — a success or an error — gets it replaced with `<redacted>`. JSON calls time out after 30 seconds.

A server error keeps its own shape: `status: "error"`, `status_code`, plus whichever of `code` (`code`, `error_code`, `error`, `type`), `message` (`message` or `detail`), `retryable`, `field_errors`, `suggested_action`, and `request_id` (`request_id`, `trace_id`, or the `X-Request-ID` header) the body or headers carry. `retryable` defaults to `true` for a 5xx. A local failure (connection refused, timeout, non-JSON body) reports `code: "CLOUD_UNAVAILABLE"` or `"CLOUD_NON_JSON_RESPONSE"` with a message naming the cause.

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

The `status` action reports the configured mode, whether a URL and a key are set, the agent name, the settings still missing for `live` (`RUSTSPACE_CLOUD_URL` first, `RUSTSPACE_CLOUD_MODE=live` second), and which cloud actions this build ports.

#### Account and agent keys

Seven actions call the account API, each as one request. The first three are `/api/v2/auth/*` and present no credential; the other four are `/api/v1` with a user bearer token from `login_user`. They add two arguments beyond the table above, because the captured schema has no place for them: `access_token` (the `access_token` a login returned) and `api_key` (an agent key, for `auth_me` only).

| Action | Request | Returns |
|---|---|---|
| `register_user` | `POST /api/v2/auth/users/register` with `{email,password}` | the created user; `name` is accepted by the schema and, as in the original, not sent |
| `login_user` | `POST /api/v2/auth/users/login` with `{email,password}` | the token pair and the user; its `access_token` is what the four agent actions need |
| `bootstrap_agent_key` | `POST /api/v2/auth/agent-bootstrap` with `{email,password,agent_name}` | the owner and a new agent with its **one-time** `api_key` |
| `list_agents` | `GET /api/v1/agents`, bearer | the owner's agent array |
| `create_agent` | `POST /api/v1/agents` with `{name}`, bearer | another agent and its **one-time** `api_key` |
| `rotate_agent_key` | `POST /api/v1/agents/{agent_id}/rotate-key`, bearer | the replacement **one-time** `api_key`; the old one is retired |
| `auth_me` | `GET /api/v1/auth/me`, bearer or `X-API-Key` | the principal the credential belongs to |

```json
{"action":"bootstrap_agent_key","email":"a@b.c","password":"correct horse","agent_name":"my-agent"}
```

The `api_key` in a bootstrap, create or rotate answer is the only copy: the server shows it once, and this build stores nothing — set `RUSTSPACE_CLOUD_API_KEY` to it yourself if the cloud calls should use it. A bootstrap answer carries the owner and the agent beside the key; `list_agents` never carries a key at all.

Validation happens before any connection opens. `email` is trimmed and must not be empty; `password` is `8` to `72` characters and is otherwise sent untouched; `agent_name` defaults to `RUSTSPACE_CLOUD_AGENT_NAME`, and an explicit blank is refused; `name`, `agent_id` and `access_token` must be non-empty. A refusal is `{"status":"error","code":"CLOUD_INVALID_ARGUMENT","message":"...","retryable":false}`. An `agent_id` is percent-encoded the way `urllib.parse.quote(value, safe="")` encodes it, so `ag 1/2` asks `POST /api/v1/agents/ag%201%2F2/rotate-key`.

Answers are the server's own payload, unchanged. An error keeps its shape and gets the password replaced with `<redacted>`, so a server that echoes a bad password still cannot put it in a transcript:

```json
{"status":"error","status_code":401,"code":"BAD_CREDENTIALS","message":"wrong password for <redacted>","request_id":"r_1"}
```

What is not ported is the flow around these calls: register-or-reuse when the email exists, saving the key to a credentials file (`persist`, `credentials_path`), and the fallback to `rotate_agent_key` when a bootstrap reports a name conflict. Run the steps yourself: `login_user`, then `list_agents`, then `rotate_agent_key`.

`verify_agent_key` sends `GET /api/v2/smoke` to the configured address, with the key only if one is set, and needs no `email`. A successful check returns:

```json
{"status":"success","action":"verify_agent_key","ok":true,"method":"v2_smoke","key_configured":true,"response_code":200,"body":"{\"principal\":{\"agent_id\":\"agent_01\"}}"}
```

`body` is the first 500 characters of the response. A 401 or 403 means the server refused the request; the answer says so without guessing why, because the key is optional:

```json
{"status":"error","action":"verify_agent_key","ok":false,"message":"сервер отклонил запрос (401/403): the server rejected the request; set RUSTSPACE_CLOUD_API_KEY if it requires one","key_configured":false,"response_code":401,"response":{"status":"error","status_code":401,"code":"UNAUTHORIZED","message":"denied"}}
```

Any other status or a dead connection returns the error payload described above. An unsupported action returns a `status: "error"` payload listing valid actions. `persist` and `credentials_path` are accepted by the schema and not used: nothing is written outside the answer.

Example request:

```json
{"action":"verify_agent_key"}
```

Example response text:

```json
{"status":"success","action":"verify_agent_key","ok":true,"method":"v2_smoke","key_configured":true,"response_code":200,"body":"{\"ok\":true}"}
```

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
| `child_packages_cursor` | string or null | No | `null` |
| `child_packages_limit` | integer | No | `50` |
| `skills_cursor` | string or null | No | `null` |
| `skills_limit` | integer | No | `50` |

The cursor and page-limit arguments are only read by `package_children`; they are accepted here although the published tool schema is the captured upstream one, which does not list them.

Valid actions: `local_placement`, `local_taxonomy`, `recall`, `pull_projection`, `package_root`, `package_children`, `domain_index`, `subtree_for_upload`, `search_skills`, `fetch_skill_detail`, `import_skill`, `import_package_bundle`. The package-tree actions, including `subtree_for_upload`, are this build's own: the captured server has no such actions, so its unknown-action answer still lists the original eight. Unknown actions return `status: "error"`, code `UNKNOWN_CLOUD_BROWSE_ACTION`, the supplied action, valid actions, and a recommended sequence. The recommended sequence is `recall`, `pull_projection`, `search_skills`, `fetch_skill_detail`, `local_placement`, `import_skill`; the tree chain below stands in for the first two when you know no query.

For `local_taxonomy` and `local_placement`, a configured legacy store that exists yields `{"error":"local taxonomy is not ported: use the dashboard skills list in this build","status":"error"}`. If that store is absent or does not exist, the response is `{"error":"unable to open database file","status":"error"}`. These two stay local and need no cloud settings.

`search_skills` sends `POST /api/v2/skills/search` with `request_id` (generated as `skill-search-<hex>`), `query` (trimmed, required), `audience`, `limit` clamped to 1–50, `artifact_filter`, and `package_id` only when given. The cloud answer is returned as it arrives: `results[]` (`cloud_skill_id`, `title`, `summary`, `package_id`, `package_path`, `effective_visibility`, `manifest_hash`, `downloadable`, `metadata_only`, `score`, `snippet`), plus `audience`, `root_package_id`, `root_package_path`, `skill_search_id`, `requested_mode`, `served_mode`, `semantic_status`, and `fallback_reason`.

Example request:

```json
{"action":"search_skills","query":"validate imported CSV rows","limit":5}
```

Example response text:

```json
{"results":[{"cloud_skill_id":"cs_7f21","title":"CSV row validator","summary":"Checks rows before import","package_id":"pk_3","package_path":"root/data/quality","effective_visibility":"public","manifest_hash":"mh_9c","downloadable":true,"metadata_only":false,"score":0.83,"snippet":"validate rows"}],"audience":"requester_visible","root_package_id":"pk_1","root_package_path":"root","skill_search_id":"ss_5b","requested_mode":"semantic","served_mode":"lexical","semantic_status":"degraded","fallback_reason":"embedding_unavailable"}
```

`fetch_skill_detail` sends `GET /api/v2/skills/{cloud_skill_id}`, percent-encoding the id the way `urllib.parse.quote(value, safe="")` does, and returns the cloud answer unchanged: `authored_metadata{name,description}`, `title`, `summary`, `package_id`, `package_path`, `manifest_hash`.

Example request:

```json
{"action":"fetch_skill_detail","cloud_skill_id":"cs_7f21"}
```

Example response text:

```json
{"authored_metadata":{"name":"csv-row-validator","description":"Checks rows before import"},"title":"CSV row validator","summary":"Checks rows before import","package_id":"pk_3","package_path":"root/data/quality","manifest_hash":"mh_9c"}
```

`query` and `cloud_skill_id` are required for their actions; without them the tool returns a `CLOUD_UNAVAILABLE` payload and sends nothing.

#### `package_root`, `package_children`, `domain_index` and `subtree_for_upload`

The package tree is the way in when you know no query, and it is the same tree an upload places into: `package_root → package_children (page by page) → import_package_bundle`, or, for a destination, `domain_index → pick a sub-domain → import_package_bundle`. Each answer is returned as the cloud sent it; only the request is built here.

`package_root` sends `GET /api/v2/packages/root` with no arguments: the top of the tree, and the `package_id` to pass to `package_children`.

Example request:

```json
{"action":"package_root"}
```

`package_children` sends `GET /api/v2/packages/{package_id}/children`, percent-encoding the id the way `urllib.parse.quote(value, safe="")` does. Child packages and skills are paged independently, so each keeps its own cursor and its own limit: `audience` (default `requester_visible`), `child_packages_cursor` and `skills_cursor` (absent on the first page, taken from the previous answer after that), `child_packages_limit` and `skills_limit` (validated 1–200, both defaulting to 50 as in the original client). Empty cursors are dropped from the query exactly as `urllib.parse.urlencode` drops them.

Example request:

```json
{"action":"package_children","package_id":"pk_3","audience":"requester_visible","child_packages_limit":50,"skills_limit":50}
```

`domain_index` sends `GET /api/v2/packages/domain-index` with no arguments and returns the whole index at once — `snapshot_version` plus `nodes[]` carrying `package_id`, `package_path` and `package_kind` (sub-domain nodes included separately) — which is what a skill upload needs to name its destination.

Example request:

```json
{"action":"domain_index"}
```

`subtree_for_upload` sends `GET /api/v2/packages/{package_id}/subtree-for-upload`, percent-encoding the id the same way, with `snapshot_version` in the query when you pass it (taken from `domain_index`) and no query string when you do not. It is the server's own placement read for a subtree about to receive an upload; the answer is returned as the server sent it.

Example request:

```json
{"action":"subtree_for_upload","package_id":"pk_3","snapshot_version":"sv_2026_12_14"}
```

A blank `package_id`, or a page limit outside 1–200, is refused before any request leaves, with code `CLOUD_INVALID_ARGUMENT` and a message naming the bound. Import a chosen package with `import_package_bundle` and its `package_id`.

#### `recall` and `pull_projection`

These are the two pipeline steps before an import, so the chain is `recall → pull_projection → import_package_bundle`: recall finds packages, the pull picks the ones to take and yields their bundles, and the import writes them and points at `rustspace index`.

`recall` sends `POST /api/v2/recall/search` with `request_id` (generated as `recall-<hex>`), `query` (trimmed, required), `audience` (default `requester_visible`), `limit` (validated 1–50, default 10, never clamped), and `task_id` only when given. The answer is returned as it arrives and carries the ranked `packages[]` plus the `search_id` the next step needs.

Example request:

```json
{"action":"recall","query":"validate imported CSV rows","limit":5}
```

`pull_projection` sends `POST /api/v2/packages/pull` with `request_id` (generated as `package-pull-<hex>`, the original client's prefix), `search_id` from a prior `recall` (required, non-empty), `package_ids` (1–50 non-empty ids chosen from that recall), and `audience`. The answer (`pulls[]`) is returned as it arrives; each pull points at the bundle that `import_package_bundle` then writes.

Example request:

```json
{"action":"pull_projection","search_id":"s_5b","package_ids":["pk_3"]}
```

A blank `query`, a `limit` outside 1–50, a blank `search_id`, an empty `package_ids`, a blank id, or more than 50 ids is refused before any request leaves, with code `CLOUD_INVALID_ARGUMENT` and a message naming the bound.

#### `import_skill` and `import_package_bundle`

Both download a zip and write it under `target_dir`: `import_skill` sends `GET /api/v2/skills/{cloud_skill_id}/bundle?audience=…` (120 s bound), `import_package_bundle` sends `GET /api/v2/packages/{cloud_package_id}/bundle?audience=…` (180 s bound). `audience` defaults to `requester_visible` and both ids are percent-encoded. When `target_dir` is omitted the bundle lands in `imports/` beside the index database (`RUSTSPACE_DB`'s directory), and that directory is created.

Extraction is bounded and refuses anything that could land outside `target_dir`: absolute names, `..` components, backslashes, `:` and control characters in a name, and symlink entries. Every name is checked before the first byte is written, so a hostile bundle leaves the disk untouched. Each file's CRC-32 and uncompressed size are checked against the archive's central directory as it is decompressed (streamed, one file at a time); a mismatch stops the import with `CLOUD_BUNDLE_CRC` (naming the file, the expected and the actual checksum) or `CLOUD_BUNDLE_SIZE_MISMATCH`. Limits: 64 MiB of zip, 2000 files, 32 MiB per file, 64 MiB decompressed in total; the answer is read bounded at 65 MiB from the first byte, so a server that streams more is refused with `CLOUD_RESPONSE_TOO_LARGE` (the same code for a JSON answer over the bound) instead of buffered. Not ported: the local category classifiers.

A successful import also writes the mapping store (below), one row per imported skill, and reports them in `local_skills`:

```json
{"local_skill_id":"cs_a__imp_1f2e3d4c","cloud_skill_id":"cs_a","local_path":"/data/skills/cloud/skills/cs_a","sync_state":"clean","last_pulled_at":"2026-12-14T03:47:23Z"}
```

Example request:

```json
{"action":"import_skill","cloud_skill_id":"cs_7f21","audience":"requester_visible","target_dir":"/data/skills/cloud"}
```

Example response text:

```json
{"status":"success","action":"import_skill","api_version":"v2","audience":"requester_visible","target_dir":"/data/skills/cloud","target_dir_defaulted":false,"bundle_bytes":1841,"file_count":2,"files":["SKILL.md","refs/rows.md"],"local_skills":[{"local_skill_id":"cs_7f21__imp_1f2e3d4c","cloud_skill_id":"cs_7f21","local_path":"/data/skills/cloud","sync_state":"clean","last_pulled_at":"2026-12-14T03:47:23Z"}],"next":"run `rustspace index` so the imported skills reach the search index","cloud_skill_id":"cs_7f21"}
```

A package subtree answers the same with `"action":"import_package_bundle"` and `"cloud_package_id"`:

```json
{"action":"import_package_bundle","cloud_package_id":"pk_3","target_dir":"/data/skills/cloud"}
```

Refusals are `status: "error"` and not retryable, with the code naming the reason: `CLOUD_BUNDLE_UNSAFE_PATH`, `CLOUD_BUNDLE_TOO_LARGE`, `CLOUD_BUNDLE_INVALID`, `CLOUD_BUNDLE_EMPTY`, `CLOUD_BUNDLE_CRC`, `CLOUD_BUNDLE_SIZE_MISMATCH`, `CLOUD_IMPORT_TARGET`, `CLOUD_IMPORT_WRITE`. A server error is reported in the usual shape, with `status_code`.

#### Local-to-cloud mapping store

The table is the original client's `skill_cloud_bindings`, kept in the legacy `openspace.db` (`RUSTSPACE_LEGACY_STORE`) — the same file and the same schema the Python client uses, so both see the same rows:

| Column | Meaning |
|---|---|
| `local_skill_id` | Primary key: `<dir name>__imp_<8 hex>`, minted on the first import and kept on every later one. |
| `cloud_skill_id` | Unique cloud skill id this directory came from. |
| `local_path` | Absolute directory the skill was extracted to. |
| `package_id_at_pull`, `package_path_at_pull`, `package_snapshot_version_at_pull` | Package metadata from the pull. |
| `current_package_id`, `current_package_path` | Package the skill sits in now. |
| `source_cloud_skill_id`, `manifest_hash`, `local_content_hash` | Upload provenance. |
| `sync_state` | `clean`, `dirty`, `conflict`, `uploaded` or `metadata_only`. |
| `last_pulled_at`, `last_pushed_at` | ISO-8601 UTC (`…Z`) timestamps. |

It is written after a successful `import_skill` or `import_package_bundle`: `sync_state='clean'`, `last_pulled_at` now, `package_path_at_pull` and `current_package_path` set to the `cloud_package_id` the package was imported under. A re-import upserts the row keyed by `local_skill_id`, so it updates instead of duplicating. Anything the bundle answer does not carry — a separate package id, snapshot version, hashes — stays `NULL`; nothing is guessed.

A skill bundle is bound as one skill (its cloud id is the requested one). A package bundle is bound per directory under `skills/`, each named after its cloud skill id — the layout the original client writes and reads. A bundle with neither shape binds nothing.

The table makes `fix` and `derive` uploads work: `parent_local_skill_ids` are resolved through it to `requested_parent_cloud_skill_ids` on the wire. Without a row the upload still stops with `CLOUD_PARENT_IDS_UNRESOLVED`, now listing `missing_parent_local_skill_ids`, and the fix is to import or upload the parent first. Still missing: telemetry, the upload-placement read, and the `.cloud_skill.json`/`.upload_meta.json` sidecars the original writes next to an imported skill. The account and agent-key actions are ported (see above).

### `cloud_telemetry`

Send one telemetry event deliberately. The original client sends telemetry itself and has no such tool, so this is an addition to the surface, not a port of one.

| Argument | Type | Required | Default | Description |
|---|---|---:|---|---|
| `event` | string | Yes | — | One of `action-step-reported`, `task-reported`, `skill-use-reported`, `evolve-reported`, `usage-reported`. |
| `payload` | object | Yes | — | Event body, forwarded as it stands. |
| `task_id` | string or null | No | `null` | Folded into the body when the payload has no `task_id`. |
| `status` | string or null | No | `null` | Folded into the body when the payload has no `status`. |

Example request:

```json
{"event":"usage-reported","payload":{"cloud_skill_id":"cs_7f21","usage_count":1,"status":"ok"},"task_id":"task_0123456789abcdef01234567"}
```

The event name is checked against the five before a path is built; anything else is refused locally with code `CLOUD_INVALID_ARGUMENT` and a message listing them, and no request leaves. `payload` must be an object; a missing one is refused the same way. `request_id` and `occurred_at` are added when the body does not carry them: the id is `rustspace:<event>:<sha256-prefix>` over the body, so a retry of the same report reuses it, and the timestamp is RFC 3339 in UTC. Everything else is forwarded untouched and the server's answer is returned as it arrives.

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

The tool checks that `skill_dir` contains a file named `SKILL.md`. Missing `skill_dir` returns `{"error":"skill_dir is required"}`; a missing file returns `{"error":"SKILL.md not found in <dir>"}`. With a file present and no cloud settings, the response is:

```json
{"error":"cloud is not configured: set RUSTSPACE_CLOUD_URL and RUSTSPACE_CLOUD_MODE=live (see docs/CONFIGURATION.md); the API key is optional and the address is yours to choose"}
```

With cloud settings in place, the upload runs in one order and stops at the first gate that fails:

1. **Arguments.** `visibility` must be `public` or `private` (default `private`); `origin` must be `imported`, `captured`/`capture`, `derived`/`derive` or `fixed`/`fix` (default `imported`). Placement is `cloud_package_id`, or `cloud_parent_package_id` together with `cloud_new_package_segment` — never both forms. A non-`fix` origin needs package placement. `imported` and `capture` must not carry `parent_local_skill_ids`.
2. **Local trust.** The skill directory must have a record in the legacy store (`RUSTSPACE_LEGACY_STORE`, default `skillrouter.db` beside the index) whose `trust_state` is `trusted` and whose `path` is this directory (or its `SKILL.md`). The record is looked up by the `.skill_id` sidecar when the directory has one, otherwise by path and `is_active = 1`. A store that predates the `trust_state` column counts as trusted, which is what the original does. Refusals: `SKILL_TRUST_UNKNOWN`, `SKILL_RECORD_PATH_MISMATCH`, `SKILL_NOT_TRUSTED` (with `required_trust_state` and `actual_trust_state`).
3. **Secrets.** Every text file (`SKILL.md` and the usual text extensions) is scanned with the same two detectors the rest of the crate uses: the private-key and token-prefix markers of the evolution gate, and the redactor's pattern set. A hit returns `SKILL_UPLOAD_REDACTION_BLOCKED` with the file list — the file names, never the values.
4. **The wire.** `POST /api/v2/skills/upload` as `multipart/form-data` (180 s bound): `submitted_skill_id`, `origin_type`, `requested_visibility`, and, when given, `owner_agent_id`, `requested_package_id`, `requested_parent_package_id`, `requested_new_package_segment`, `snapshot_version_used`, `content_diff`, plus one `files` part per file named by its path inside the skill directory. A `fix` or `derive` origin resolves each `parent_local_skill_ids` entry to its cloud id through the mapping store and sends one `requested_parent_cloud_skill_ids` part per parent; `derive` needs at least one parent, `fix` exactly one. Sidecars (`.skill_id`, `.cloud_skill.json`, `.upload_meta.json`) are not sent, and symlinks inside the directory are skipped. The directory is capped at 64 MiB.

The answer carries what the server returned: `cloud_skill_id`, `package_id`, `package_path`, `manifest_hash`.

Example request:

```json
{"skill_dir":"/skills/testing","visibility":"private","origin":"imported","cloud_package_id":"pk_3"}
```

Example response text:

```json
{"status":"success","action":"upload_skill","api_version":"v2","cloud_skill_id":"cs_9","package_id":"pk_3","package_path":"root/data/quality","manifest_hash":"mh_1","local_skill_id":"testing__imp_1a2b","requested_visibility":"private","file_count":3}
```

A directory with `API_KEY=…` or a private-key block in it answers:

```json
{"status":"error","code":"SKILL_UPLOAD_REDACTION_BLOCKED","message":"skill upload blocked: secret-like content was found in skill files; remove or redact it before uploading","files":["SKILL.md"],"suggested_action":"remove_or_redact_skill_secrets_then_retry_upload_skill","retryable":false}
```

Not ported: the `.upload_meta.json` and `.cloud_skill.json` sidecars being written after a success, and the mapping row an upload would update with `sync_state='uploaded'`. The server-side placement read is ported as `cloud_browse_skills` action `subtree_for_upload`; the upload itself does not call it. A `fix`/`derive` upload whose parents are not in the mapping store stops with `CLOUD_PARENT_IDS_UNRESOLVED` and names them in `missing_parent_local_skill_ids`; importing the parent bundle first is what binds it.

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
