English | [简体中文](../zh/MCP_TOOLS.md) | [Русский](../ru/MCP_TOOLS.md)

# MCP tools

RustSpace serves Streamable HTTP MCP at `/mcp`; `GET /healthz` is an unauthenticated health check. Set `RUSTSPACE_MCP_TOKEN` to require a bearer token. The live server lists nine tools. `fixtures/tools-schema.json` records seven compatibility tools inherited from the source interface; `get_skill` and `list_skills` are RustSpace additions.

All tool results use MCP text content containing serialized JSON. Errors use an `error` field; compatibility stubs use error responses. Examples show representative calls.

## Local tools

### `search_skills`

Required `query` string; optional `limit` integer (default 20, capped at 100). Returns JSON search results with skill metadata and scores.

```json
{"query":"write a unit test","limit":5}
```

### `get_skill`

Required `name` string. Returns `skill_id`, `name`, `description`, `path`, `category`, and `body`; body is truncated to 20,000 characters.

```json
{"name":"testing"}
```

### `list_skills`

Optional `category` string, `limit` integer (default 100), `offset` integer (default 0), `include_inactive` boolean (default false). Returns `items` (name, description, category, is_active), `count`, and `total`.

```json
{"category":"workflow","limit":20,"offset":0}
```

### `execute_task`

Required `task` string; optional `workspace_dir` string, `max_iterations` integer, `skill_dirs` string array, `search_scope` string (default `all`). Executes using local skills and the configured model. A successful result includes a `task_id`.

```json
{"task":"Add validation to the CSV import","search_scope":"all"}
```

### `fix_skill`

Required `skill_dir` and `direction` strings. Proposes a validated skill rewrite; successful direct writes preserve a backup. The path must be inside configured skill roots.

```json
{"skill_dir":"/skills/testing","direction":"Clarify when to use table-driven tests"}
```

### `report_task_result`

Required `task_id` string and `status` enum `success` or `failed`; optional `summary` and `details` strings. Records the result and may trigger analysis and evidence intake.

```json
{"task_id":"task-id-from-execute","status":"success","summary":"Added the validation and tests."}
```

A successful response resembles `{"status":"recorded","task_id":"...","analyzed":true}`.

## Compatibility tools

This build has no cloud backend. These names and schemas remain for compatibility, but calls report unavailable functionality.

- `cloud_auth_flow`: required `action`; optional `email`, `password`, `name`, `agent_name` (default `rustspace-local-agent`), `agent_id`, `persist` (default true), `credentials_path`. Actions: `bootstrap_agent_key`, `list_agents`, `login_user`, `register_user`, `rotate_agent_key`, `verify_agent_key`.
- `cloud_browse_skills`: required `action`; optional `query`, `search_id`, `package_ids`, `package_id`, `cloud_skill_id`, `target_dir`, `local_category`, `local_category_path`, `limit` (8), `audience` (`requester_visible`), `artifact_filter` (`downloadable_only`), `max_packages_per_pull` (40), `max_skills_per_pull` (40). Actions: `local_placement`, `local_taxonomy`, `recall`, `pull_projection`, `search_skills`, `fetch_skill_detail`, `import_skill`, `import_package_bundle`. Local placement and taxonomy are not ported either.
- `upload_skill`: required `skill_dir`; optional `visibility` (`private`), `cloud_package_path`, `cloud_package_id`, `cloud_parent_package_id`, `cloud_new_package_segment`, `cloud_sub_domain_package_id`, `cloud_package_query`, `cloud_package_path_prefix`, `cloud_package_limit` (12), `origin`, `parent_local_skill_ids`, `owner_agent_id`, `submitted_skill_id`, `content_diff`. It checks for `SKILL.md`, then reports that cloud upload is unavailable.

## Connect a client

OpenCode MCP configuration example:

```json
{"mcp":{"rustspace":{"type":"remote","url":"http://127.0.0.1:8081/mcp","headers":{"Authorization":"Bearer YOUR_TOKEN"}}}}
```

Omit `headers` if authentication is disabled. Keep tokens out of shared configuration where possible.

Claude Code can add the remote HTTP endpoint:

```sh
claude mcp add --transport http rustspace http://127.0.0.1:8081/mcp
```

Configure bearer credentials through the client's supported secure mechanism when authentication is enabled. A generic MCP client should use Streamable HTTP, initialize a session, call `tools/list`, then call `tools/call` with the selected tool and JSON arguments. Include the bearer Authorization header when required.
