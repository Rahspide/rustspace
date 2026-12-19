English | [简体中文](zh/HTTP_API.md) | [Русский](ru/HTTP_API.md)

# HTTP API

## Common behavior

The API base path is `/api/v1`. The dashboard SPA uses this base path by default; `VITE_API_BASE_URL` can replace it in the frontend. Route paths below are relative to the base path.

JSON errors use `{ "error": "message" }`. The service returns `404` for unknown API routes and missing records, `503` when the configured legacy store or an API database operation is unavailable, `500` when a blocking worker or response serialization fails, and `401` when dashboard authentication fails. Individual routes list additional status codes where applicable.

Set `RUSTSPACE_DASHBOARD_AUTH` to `user:password` to require HTTP Basic authentication on dashboard requests. Send `Authorization: Basic <base64(user:password)>`. An unset or blank setting leaves routes open; a malformed nonblank setting denies every protected request. `GET /api/v1/health` remains open when authentication is enabled. No other API route bypasses authentication.

JSON response types use standard JSON values: string, number, boolean, object, array, and `null`. Fields described as optional may be absent or null where noted. Database-derived records can include empty strings or arrays when the underlying value is absent.

## Settings

Dashboard Basic authentication applies to these routes like other `/api/v1` routes; validation errors use the common `{ "error": "message" }` format.

### `GET /settings/llm`

Returns `200` with `{ provider: string|null, protocol: "openai"|"anthropic", url: string, model: string, key_configured: boolean, trust_semantic: boolean, trust_simulate: boolean, overrides: { provider: boolean, protocol: boolean, url: boolean, model: boolean, key: boolean, trust_semantic: boolean, trust_simulate: boolean } }`. The API never returns the key. `overrides` is `true` for a field decided by the settings file rather than env/default; `overrides.key` is `true` whenever the file has an `llm_key` field, including the empty one written by `clear_key`.

### `PUT /settings/llm`

Accepts a partial JSON object with fields `provider`, `protocol`, `url`, `model`, `key`, `clear_key`, `trust_semantic`, and `trust_simulate`; returns the effective settings payload above (including `overrides`). `null` or blank `provider`, `protocol`, `url`, or `model` removes that file override and falls back to environment/default. Empty or omitted `key` leaves the key unchanged. `clear_key: true` explicitly stores an empty key, suppressing an environment key; if the file has no key field, environment fallback applies. Setting a different active URL without a new non-empty `key` or `clear_key: true` returns `400` `{ "error": "key_required_for_new_url" }`. Invalid values return `400`; write failures return `500`. File overrides are written atomically with mode `0600` on Unix.

### `POST /settings/llm/test`

No body required. Tests the effective curator connection and returns `200` with `{ ok: true, latency_ms: number }` or `{ ok: false, error: string }`. The test times out after about 20 seconds; API keys are redacted from errors.

## Health and search

### `GET /health`

No query parameters or request body. Returns `200` with:

- `status: string` — `"ok"` when the store opens.
- `checked_at: string` — UTC ISO-8601 timestamp of this check (for example `2026-12-19T12:00:00.000000Z`).
- `project_root: string` — configured project root.
- `db_path: string`, `evidence_db_path: string` — store paths.
- `db_exists: boolean`, `evidence_db_exists: boolean` — file existence flags.
- `frontend_dist_exists: boolean` — whether the dashboard index is available.
- `workflow_roots: string[]`, `workflow_count: number` — configured workflow roots and discovered workflow count.

Returns `503` when the legacy store is missing, unconfigured, or cannot be opened; `500` on worker failure.

### `GET /search` — HTML page

Standalone HTML search page, not an API JSON route. No parameters or body. Returns `200` with `text/html; charset=utf-8`.

### `GET /api/v1/search`

Query parameters:

- `q: string` — required, trimmed search text. Empty or missing text returns `400` with `{ "error": "empty query" }`.
- `limit: integer` — optional, default `20`, clamped to `1..=search::MAX_LIMIT`.

No request body. Returns `200` with `{ results: SearchResult[], count: number, query: string }`. Each `SearchResult` has `skill_id: string`, `name: string`, `description: string`, `score: number` (rounded to three decimals), `category: string`, and `trust_state`, `trust_successes`, `trust_failures` (nullable). Trust fields are informational only and do not affect ranking. Returns `503` if index access or search fails, and `500` on worker failure.

## Overview and skills

### `GET /overview`

No parameters or body. Returns `200` with `OverviewResponse`:

- `health: object` — `status: string`, `checked_at: string`, `db_path: string`, `evidence_db_path: string`, `workflow_count: number`, `frontend_dist_exists: boolean`.
- `pipeline: PipelineStage[]` — each item contains `id`, `title`, and `description` strings.
- `skills: object` — `summary: SkillStats`, `average_score: number`, `top: Skill[]`, `recent: Skill[]`.
- `workflows: object` — `total: number`, `average_success_rate: number`, `measured_count: number`, `average_step_success_rate: number|null` (mean of `step_statistics.success_rate` over measured runs, in `0..1`; `null` when `measured_count` is `0`), `recent: WorkflowSummary[]`.

Returns `503` if the legacy store cannot be read; `500` on worker or serialization failure.

### `GET /skills`

Query parameters:

- `active_only: boolean` — default `true`. Values `0`, `false`, `no`, and `off` (case-insensitive) mean false; any other supplied value means true.
- `limit: integer` — default `100`, clamped to `1..=500`.
- `sort: string` — default `score`; `updated` sorts by last update descending, `name` sorts by name ascending, and other values use score ordering.
- `query: string` — default empty; trimmed and matched case-insensitively against skill name, ID, description, or tags.

No body. Returns `200` with `{ items: Skill[], count: number, active_only: boolean }`. `Skill` fields:

- `skill_id`, `name`, `description`, `path`, `skill_dir: string`;
- `is_active`, `enabled: boolean`; `trust_state`, `category`, `visibility`, `creator_id: string`;
- `tags: string[]`;
- `lineage: SkillLineageMeta` with `origin: string`, `revision_id: string`, `generation: number`, `parent_revision_ids: string[]`, `source_task_id: string|null`, `change_summary: string`, `content_hash: string`, `content_diff: string`, `content_snapshot: Record<string,string>`, `evolution_action_id: string|null`, `provenance_refs: string[]`, `revision_metadata: object`, `created_at: string`, `created_by: string`;
- `origin: string`, `generation: number`, `parent_skill_ids: string[]`;
- `tool_dependencies`, `critical_tools: string[]`;
- `total_selections`, `total_invocations`, `total_applied`, `total_completions`, `total_fallbacks`, `trust_successes`, `trust_failures: number`;
- `first_seen`, `last_updated: string`;
- `applied_rate`, `completion_rate`, `effective_rate`, `fallback_rate`, `score: number`;
- `latest_evolution_action_id: string|null`, `evolution_provenance_refs: string[]`.

Returns `503` on store failure; `500` on worker or JSON serialization failure.

### `GET /skills/classes`

Query parameters:

- `query: string` — default empty; trimmed and matched case-insensitively against skill name, ID, description, or tags. A class matches when at least one of its versions matches; metrics still cover every version of the class.
- `sort: string` — default `score`; `score` orders by `best_score` descending, then `total_selections` descending, then lowercased representative name ascending; `updated` orders by `latest_updated` descending; `name` orders by lowercased representative name ascending.
- `limit: integer` — default `50`, clamped to `1..=200`. Non-integer values return `400`.
- `offset: integer` — default `0`, negative values clamp to `0`. Non-integer values return `400`.

Classes are the undirected connected components of `skill_lineage_parents` over all `skill_records` rows; edges to missing skill IDs are ignored. No body. Returns `200` with `{ items: SkillClass[], count: number, total: number, limit: number, offset: number }`; `count` is the number of returned items and `total` the number of classes matching `query` before pagination. Each `SkillClass` contains:

- `class_id: string` — the representative's `skill_id`;
- `representative: Skill` — full `Skill` object for the representative, chosen as active first, then higher `generation`, higher `score`, later `last_updated`;
- `version_count: number`, `active_count: number` — total versions and active versions in the class;
- `best_score: number`, `average_score: number` — maximum and mean `score` over all versions;
- `latest_updated: string` — maximum `last_updated` over all versions;
- `origins: string[]` — sorted unique `lineage_origin` values;
- `tags: string[]` — sorted unique tags of all versions;
- `total_selections: number` — sum over all versions;
- `trust_uniform: boolean` — whether every version has the representative's `trust_state`.

Invalid `limit` or `offset` returns `400`; store failures return `503`; worker or JSON serialization failure returns `500`.

### `GET /skills/stats`

No parameters or body. Returns `200` with `SkillStats`:

- `total_skills`, `total_skills_all`, `total_analyses`, `evolution_candidates`, `total_selections`, `total_uses`, `total_applied`, `total_completions`, `total_fallbacks: number`;
- `total_classes: number` — number of skill classes using the same logic as `/skills/classes`; `scored_skills: number` — number of skill records with uses greater than zero (`MAX(total_selections, invoked events) > 0`);
- `by_category`, `by_origin`, `by_trust_state: Record<string,number>`;
- `total_listed_events`, `total_discovered_events`, `total_invoked_events`, `total_applied_events`, `total_completed_events`, `total_fallback_events: number`;
- `average_score: number`, `skills_with_activity: number`, `skills_with_recent_analysis: number`;
- `top_by_effective_rate: Skill[]` (up to five).

Returns `503` on store failure; `500` on worker failure.

### `GET /skills/{skill_id}`

Path parameter `skill_id: string` identifies the skill. No query or body. Returns `200` with all `Skill` fields above, plus:

- `recent_analyses: ExecutionAnalysis[]` — up to ten entries. Each has `task_id`, `timestamp`, `execution_note`, `analyzed_by`, `analyzed_at: string`; `task_completed: boolean`; `tool_issues: string[]`; `skill_judgments: {skill_id: string, skill_applied: boolean, note: string}[]`; `skill_phase_failed_skill_ids: string[]`; `evolution_suggestions: object[]`.
- `source: SkillSource` — `exists: boolean`, `path: string`, `content: string|null`.

Returns `404` with an unknown-skill error if the ID does not exist; `503` on store failure; `500` on worker failure.

### `GET /skills/{skill_id}/source`

Path parameter `skill_id: string`. No query or body. Returns `200` with `SkillSource`: `exists: boolean`, `path: string`, `content: string|null`. A missing or unreadable source file returns `exists: false` and `content: null`; an unknown skill returns `404`. Store failures return `503`; worker failures return `500`.

### `GET /skills/{skill_id}/lineage`

Path parameter `skill_id: string`. No query or body. Returns `200` with `{ skill_id: string, nodes: SkillLineageNode[], edges: SkillLineageEdge[], total_nodes: number }`. Each node contains `skill_id`, `name`, `description`, `origin`, `created_at`, `visibility`, `trust_state: string`; `generation`, `trust_successes`, `trust_failures`, `total_selections: number`; `is_active`, `enabled: boolean`; `tags: string[]`; `score`, `effective_rate: number`. Each edge has `source: string`, `target: string`. The node set includes the skill's parent/child family. Unknown IDs return `404`; store failures return `503`; worker failures return `500`.

## Evolution records

Evidence-backed evolution routes read the evidence store. List responses use `{ items: T[], count: number }` unless the route documents additional fields. If the evidence database file is absent, list endpoints return an empty list; detail endpoints return `404`.

### `GET /evolution/jobs`

Query parameters: `status: string` defaults to empty (empty or `all` disables filtering); `limit: integer` defaults to `100`, clamped to `1..=500`. No body. Returns `200` with `{items: EvolutionJob[], count: number}`. Each job has `job_id`, `trigger_type`, `status`, `reason`, `evidence_profile`, `subprofile`, `idempotency_key`, `created_at: string`; `reason_tags: string[]`; `scope: object`; `manifest_watermark`, `attempts: number`; `locked_at`, `completed_at`, `result_ref`, `error`, `updated_at: string|null`; `profile_fallback: boolean`; and `packet_ids`, `decision_ids`, `admission_ids`, `candidate_ids`, `validation_ids`, `action_ids: string[]`. Returns `503` if the legacy store is unavailable or evidence query fails; `500` on worker failure.

### `GET /evolution/jobs/{job_id}`

Path parameter `job_id: string`. No query or body. Returns `200` with one `EvolutionJob` as described above. Unknown IDs return `404`; store/query failures return `503`; worker failure returns `500`.

### `GET /evolution/packets/{packet_id}`

Path parameter `packet_id: string`. No query or body. Returns `200` with the packet object parsed from its stored JSON; the route preserves the packet's object fields. Unknown or invalid/non-object packet data returns `404`. Store/query failures return `503`; worker failure returns `500`.

### `GET /evolution/decisions/{decision_id}`

Path parameter `decision_id: string`. No query or body. Returns `200` with an object containing `decision_id`, `trigger_job_id`, `packet_id`, `proposed_action`, `candidate_policy`, `reason_summary`, `analyzed_by`, `created_at: string`; `target_skill_ids`, `reason_tags`, `risks`, `candidate_ids`, `action_ids: string[]`; `confidence: number`; `source_analysis_id: number|null`; `noop_reason: string|null`; `evidence_claims: {claim: string, refs: string[], confidence: string}[]`; and `admission: Admission|null`. `Admission` contains `admission_id`, `decision_id`, `packet_id`, `outcome`, `reviewed_by`, `created_at: string`; `hard_failures`, `warnings`, `required_refs_checked: string[]`. Unknown IDs return `404`; store/query failures return `503`; worker failure returns `500`.

### `GET /evolution/candidates`

Query parameters: `status: string` defaults to `pending`; empty or `all` disables filtering. `limit: integer` defaults to `100`, clamped to `1..=500`. No body. Returns `200` with `{items: EvolutionCandidate[], count: number, status: string}`; `status` echoes the supplied/default string. Each candidate has `candidate_id`, `proposed_action`, `status`, `admission_id`, `decision_id`, `recurrence`, `merge_key`, `created_at`, `updated_at: string`; `source_task_ids`, `target_skill_ids`, `evidence_refs`, `similar_skill_ids`, `needed_evidence: string[]`; `decision_snapshot: object`; `recurrence_count: number`; `promoted_action_id`, `rejection_reason`, `blocked_reason: string|null`; `last_recheck_result: object|null`. Returns `503` for unavailable legacy/evidence stores or query failures; `500` on worker failure.

### `GET /evolution/candidates/{candidate_id}`

Path parameter `candidate_id: string`. No query or body. Returns `200` with one `EvolutionCandidate` as listed above. Unknown IDs return `404`; store/query failures return `503`; worker failure returns `500`.

### `POST /evolution/candidates/{candidate_id}/reject`

Path parameter `candidate_id: string`. Optional JSON body `{ "reason": string }`; missing, blank, or non-string reason becomes `"manual reject"`. The service sets status to `rejected`, updates `updated_at`, clears `promoted_action_id`, `blocked_reason`, and `needed_evidence`. Returns `200` with the updated `EvolutionCandidate`. Unknown candidate or missing evidence store returns `404`; database failures return `503`; worker failure returns `500`.

### `GET /evolution/review-items`

Query parameter: `limit: integer`, default `100`, clamped to `1..=500`. No body. Returns `200` with `{items: EvolutionReviewItem[], count: number}`. Each item contains `item_id`, `item_type` (`candidate`, `admission`, or `validation`), `status`, `title`, `summary`, `created_at`, `updated_at: string`; `action_kind: "inspect"`; `approval_available: boolean`; and optional `candidate_id`, `decision_id`, `admission_id`, `packet_id`, `validation_id`, `blocking_stage`, `review_note: string`. Store/query failures return `503`; worker failure returns `500`.

### `GET /evolution/actions/{action_id}`

Path parameter `action_id: string`. No query or body. Returns `200` with an action object: `action_id`, `decision_id`, `trigger_job_id`, `authoring_id`, `validation_id`, `action_type`, `commit_status`, `staging_dir`, `active_target_dir`, `created_at: string`; `skill_id`, `backup_dir`, `failure_reason`, `committed_at: string|null`; `parent_skill_ids`, `changed_files`, `evidence_refs: string[]`; `validation: object|null`; `decision: object|null`; `failures: object[]`. Each failure also contains the stored `failure_id`, `action_id`, `phase`, `status`, `error`, `created_at` fields and `details: object`. Unknown IDs return `404`; store/query failures return `503`; worker failure returns `500`.

## Quality signals

### `GET /quality-signals`

Query parameters: `subject_type: string`, `subject_id: string`, and `actionability: string` default to empty; empty or `all` disables each filter. `not_triggerable: boolean` defaults to false (values `0`, `false`, `no`, and `off` mean false; other supplied values mean true). `limit: integer` defaults to `100`, clamped to `1..=500`. No body. Returns `200` with `{items: QualitySignalAuditRow[], count: number}`. Each item contains `signal_ref`, `signal_type`, `subject_type`, `subject_id`, `tool_key`, `skill_id`, `actionability`, `evidence_status`, `merge_key`, `job_id`, `job_status`, `admission_status`, `not_triggerable_reason: string`; `raw_backref_count: number`; `admission_hard_failures`, `admission_warnings: string[]`. Missing signal index yields an empty list. Store/query failures return `503`; worker failure returns `500`.

### `GET /quality-signals/jobs`

Query parameter `limit: integer` defaults to `100`, clamped to `1..=500`. No body. Returns `200` with `{items: QualitySignalAuditRow[], count: number}`. Fields match `/quality-signals`. The list derives signal entries from quality-signal jobs; absent signal index data can yield entries with blank signal metadata and zero raw backrefs. Store/query failures return `503`; worker failure returns `500`.

## Evidence references

### `GET /evidence/refs/{ref_id}`

Path parameter `ref_id: string`. Query parameter `include_preview: boolean` defaults to true; false spellings are `0`, `false`, `no`, and `off` (case-insensitive). No body. Returns `200` with an evidence reference object:

- `ref_id`, `ref_type`, `producer`, `created_at`, `reliability`, `role`, `preview: string`;
- `uri`, `session_id`, `task_id`, `parent_task_id`, `turn_id`, `agent_id`, `hash: string|null`;
- `metadata: object`, `raw_backrefs: string[]`, `contains_secret: boolean`;
- `first_seen_watermark`, `last_seen_watermark: number|null`.

The response redacts secret-like text and metadata keys. It blanks `preview` when `include_preview=false` or the record is flagged as containing secret content. Unknown IDs return `404`; store/query failures return `503`; worker failure returns `500`.

### `GET /evidence/refs/{ref_id}/preview`

Path parameter `ref_id: string`. Query parameter `max_chars: integer` defaults to `2000`, clamped to `0..=8000`. No body. Returns `200` with `{ref: EvidenceRef, ref_id: string, source: string, content: string, max_chars: number, original_length: number, truncated: boolean}`. `source` is `preview` or `file`; `ref.preview` is blank in this response. Text is redacted before truncation. Unknown refs return `404`; refs flagged with secret content, files outside allowed roots, or readable files containing secrets return `403`. Missing/non-file paths return `404`. Store/query failures return `503`; worker failure returns `500`.

## Workflows

### `GET /workflows`

No query parameters or body. Returns `200` with `{items: WorkflowSummary[], count: number}`. Each summary contains:

- `id`, `path`, `task_id`, `task_name`, `instruction`, `status: string`;
- `recorded_status: string|null` — the raw `metadata.execution_outcome.status` (`null` when no outcome was recorded);
- `statistics_measured: boolean` — true only when step statistics were measured from a trajectory;
- `step_statistics: {available: boolean, total_steps: number, success_count: number, success_rate: number|null}` — measured step statistics; when `available` is false, counts are `0` and `success_rate` is `null`. `success_rate` is in `0..1`, like `WorkflowSummary.success_rate`. The top-level `status`, `total_steps`, `success_count`, and `success_rate` remain for compatibility;
- `log_root`, `log_root_label`, `log_folder`, `log_folder_label`, `log_relative_path`, `recording_task_id`, `benchmark_task_id`, `benchmark_task_run_id`, `benchmark_run_name`, `instruction_source: string|null`;
- `iterations`, `execution_time`, `total_steps`, `success_count`, `success_rate`, `agent_action_count`, `screenshot_count: number`;
- `start_time`, `end_time`, `video_url: string|null`;
- `backend_counts`, `tool_counts: Record<string,number>`;
- `has_video: boolean`, `selected_skills: string[]`.

Returns `503` if the legacy store is unavailable; `500` on worker failure.

### `GET /workflows/{workflow_id}`

Path parameter `workflow_id: string`. No query or body. Returns `200` with all `WorkflowSummary` fields plus:

- `metadata: object`;
- `statistics: {total_steps: number, success_count: number, success_rate: number, backends: Record<string,number>, tools: Record<string,number>}`;
- `trajectory: object[]`, `plans: object[]`, `decisions: string[]`, `agent_actions: object[]`;
- `agent_statistics: {total_actions: number, by_agent: Record<string,number>, by_type: Record<string,number>}`;
- `timeline: WorkflowTimelineEvent[]`; each event has `timestamp`, `type` (`agent_action` or `tool_execution`), `label: string`, `details: object`, and optional `step: number`, `agent_name`, `agent_type`, `backend`, `status: string`;
- `trace: WorkflowTrace`; `summary` has `total_events: number`, `harness_counts: Record<string,number>`, `agents`, `tools: string[]`, `iterations: number[]`, `has_conversation_log`, `has_agent_actions`, `has_tool_trajectory: boolean`, `source_files: Record<string,string>`, `workflow_id: string`. `events` contains `WorkflowTraceEvent[]`; each event has `event_id`, `sequence: number`, `timestamp`, `harness`, `source`, `title`, `summary`, `decision`, `impact: string`; `iteration: number|null`, `status`, `agent_name`, `tool_name`, `backend: string|null`; `based_on: string[]`, `inputs`, `outputs: WorkflowTraceDatum[]`, `metadata`, `raw: object`. Each datum has `label`, `kind`, `preview: string`, `value: unknown`.
- `artifacts: {init_screenshot_url: string|null, screenshots: {name: string, path: string, url: string}[], video_url: string|null}`.

Unknown workflows return `404`; store failures return `503`; worker failure returns `500`.

### `GET /workflows/{workflow_id}/artifacts/{*artifact_path}`

Path parameters: `workflow_id: string`, `artifact_path: string` (the wildcard path can contain path segments). No query or body. Returns `200` with the artifact bytes and a content type selected from the file extension. The route confines resolved files to the workflow directory. Unknown workflows, missing files, non-files, or paths outside the workflow directory return `404`; store failures return `503`; worker/read/response failures return `500` where applicable.

## Registered API routes not used by the dashboard client

The dashboard API client does not call `GET /skills/{skill_id}/source`, `GET /quality-signals/jobs`, `GET /evolution/packets/{packet_id}`, or `GET /evolution/decisions/{decision_id}`. These routes remain registered and available to authenticated clients. The standalone HTML page at `/search` is separate from `/api/v1/search`.
