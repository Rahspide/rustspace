[English](../HTTP_API.md) | 简体中文 | [Русский](../ru/HTTP_API.md)

# HTTP API

## 通用行为

API 基础路径为 `/api/v1`。仪表板 SPA 默认使用此基础路径；前端可通过 `VITE_API_BASE_URL` 替换它。下文中的路由路径均相对于该基础路径。

JSON 错误使用 `{ "error": "message" }`。对于未知 API 路由和缺失记录，服务返回 `404`；配置的旧版存储不可用或 API 数据库操作不可用时返回 `503`；阻塞的工作线程或响应序列化失败时返回 `500`；仪表板身份验证失败时返回 `401`。各路由会在适用时列出其他状态码。

将 `RUSTSPACE_DASHBOARD_AUTH` 设为 `user:password`，即可要求仪表板请求使用 HTTP Basic 身份验证。发送 `Authorization: Basic <base64(user:password)>`。未设置该项或其值为空时，路由不受保护；非空但格式错误的设置会拒绝所有受保护请求。启用身份验证后，`GET /api/v1/health` 仍保持开放。没有其他 API 路由可以绕过身份验证。

JSON 响应类型使用标准 JSON 值：字符串、数字、布尔值、对象、数组和 `null`。注明为可选的字段可省略或为 null，具体情况见说明。若底层值缺失，数据库记录中可能会包含空字符串或空数组。

## 设置

这些路由与其他 `/api/v1` 路由一样受仪表板 HTTP Basic 身份验证保护；验证错误使用通用 `{ "error": "message" }` 格式。

### `GET /settings/llm`

返回 `200` 和 `{ provider: string|null, protocol: "openai"|"anthropic", url: string, model: string, key_configured: boolean, trust_semantic: boolean, trust_simulate: boolean, overrides: { provider: boolean, protocol: boolean, url: boolean, model: boolean, key: boolean, trust_semantic: boolean, trust_simulate: boolean } }`。API 不会返回密钥。`overrides` 中为 `true` 表示该字段由设置文件决定而不是环境变量/默认值；文件含 `llm_key` 字段时（包括 `clear_key` 写入的空字符串）`overrides.key` 为 `true`。

### `PUT /settings/llm`

接受含 `provider`、`protocol`、`url`、`model`、`key`、`clear_key`、`trust_semantic` 和 `trust_simulate` 的部分 JSON 对象；返回上述有效设置（含 `overrides`）。`provider`/`protocol`/`url`/`model` 为 `null` 或空字符串时，移除文件覆盖并回退到环境值/默认值。`key` 为空或缺省时保持不变。`clear_key:true` 明确写入空密钥并屏蔽环境密钥；若文件中没有 key 字段，则回退到环境值。更改当前 URL 时，若未提供新的非空 `key` 或 `clear_key:true`，返回 `400` `{ "error": "key_required_for_new_url" }`。无效值返回 `400`，写入失败返回 `500`。Unix 上文件以 `0600` 权限原子写入。

### `POST /settings/llm/test`

测试有效的策展器连接，返回 `200` 和 `{ ok: true, latency_ms: number }` 或 `{ ok: false, error: string }`。超时约 20 秒；错误中的 API 密钥会脱敏。

## 健康状态与搜索

### `GET /health`

没有查询参数或请求正文。成功时返回 `200`，内容如下：

- `status: string` — 存储打开时为 `"ok"`。
- `checked_at: string` — 本次检查的 UTC ISO-8601 时间戳（例如 `2026-12-19T12:00:00.000000Z`）。
- `project_root: string` — 已配置的项目根目录。
- `db_path: string`、`evidence_db_path: string` — 存储路径。
- `db_exists: boolean`、`evidence_db_exists: boolean` — 文件是否存在的标志。
- `frontend_dist_exists: boolean` — 仪表板索引是否可用。
- `workflow_roots: string[]`、`workflow_count: number` — 已配置的工作流根目录和发现的工作流数量。

旧版存储缺失、未配置或无法打开时返回 `503`；工作线程失败时返回 `500`。

### `GET /search` — HTML 页面

独立的 HTML 搜索页面，不是 API JSON 路由。没有参数或请求正文。返回 `200`，内容类型为 `text/html; charset=utf-8`。

### `GET /api/v1/search`

查询参数：

- `q: string` — 必需，搜索文本会去除首尾空白。文本为空或缺失时，返回 `400` 和 `{ "error": "empty query" }`。
- `limit: integer` — 可选，默认为 `20`，限制在 `1..=search::MAX_LIMIT` 范围内。

没有请求正文。成功时返回 `200` 和 `{ results: SearchResult[], count: number, query: string }`。每个 `SearchResult` 包含 `skill_id: string`、`name: string`、`description: string`、`score: number`（四舍五入到小数点后三位）、`category: string`，以及可空的 `trust_state`、`trust_successes`、`trust_failures`。Trust 字段仅供参考，不影响排序。索引访问或搜索失败时返回 `503`；工作线程失败时返回 `500`。

## 总览与技能

### `GET /overview`

没有参数或请求正文。成功时返回 `200` 和 `OverviewResponse`：

- `health: object` — 包含 `status: string`、`checked_at: string`、`db_path: string`、`evidence_db_path: string`、`workflow_count: number`、`frontend_dist_exists: boolean`。
- `pipeline: PipelineStage[]` — 每项包含字符串类型的 `id`、`title` 和 `description`。
- `skills: object` — 包含 `summary: SkillStats`、`average_score: number`、`top: Skill[]`、`recent: Skill[]`。
- `workflows: object` — 包含 `total: number`、`average_success_rate: number`、`measured_count: number`、`average_step_success_rate: number|null`（已测量运行的 `step_statistics.success_rate` 平均值，范围 `0..1`；`measured_count` 为 `0` 时为 `null`）、`recent: WorkflowSummary[]`。

无法读取旧版存储时返回 `503`；工作线程或序列化失败时返回 `500`。

### `GET /skills`

查询参数：

- `active_only: boolean` — 默认为 `true`。值为 `0`、`false`、`no` 或 `off`（不区分大小写）时表示 false；提供其他值时表示 true。
- `limit: integer` — 默认为 `100`，限制在 `1..=500` 范围内。
- `sort: string` — 默认为 `score`；`updated` 按更新时间降序排列，`name` 按名称升序排列，其他值按评分排序。
- `query: string` — 默认为空；去除首尾空白后，不区分大小写地与技能名称、ID、说明或标签匹配。

没有请求正文。返回 `200` 和 `{ items: Skill[], count: number, active_only: boolean }`。`Skill` 字段：

- `skill_id`、`name`、`description`、`path`、`skill_dir: string`；
- `is_active`、`enabled: boolean`；`trust_state`、`category`、`visibility`、`creator_id: string`；
- `tags: string[]`；
- `lineage: SkillLineageMeta`，包含 `origin: string`、`revision_id: string`、`generation: number`、`parent_revision_ids: string[]`、`source_task_id: string|null`、`change_summary: string`、`content_hash: string`、`content_diff: string`、`content_snapshot: Record<string,string>`、`evolution_action_id: string|null`、`provenance_refs: string[]`、`revision_metadata: object`、`created_at: string`、`created_by: string`；
- `origin: string`、`generation: number`、`parent_skill_ids: string[]`；
- `tool_dependencies`、`critical_tools: string[]`；
- `total_selections`、`total_invocations`、`total_applied`、`total_completions`、`total_fallbacks`、`trust_successes`、`trust_failures: number`；
- `first_seen`、`last_updated: string`；
- `applied_rate`、`completion_rate`、`effective_rate`、`fallback_rate`、`score: number`；
- `latest_evolution_action_id: string|null`、`evolution_provenance_refs: string[]`。

存储失败时返回 `503`；工作线程或 JSON 序列化失败时返回 `500`。

### `GET /skills/classes`

查询参数：

- `query: string` — 默认为空；去除首尾空白后，不区分大小写地与技能名称、ID、说明或标签匹配。只要类中至少一个版本匹配，该类即匹配；指标仍按类的所有版本计算。
- `sort: string` — 默认为 `score`；`score` 先按 `best_score` 降序，再按 `total_selections` 降序，再按代表项名称的小写升序；`updated` 按 `latest_updated` 降序；`name` 按代表项名称的小写升序。
- `limit: integer` — 默认为 `50`，限制在 `1..=200` 范围内。非整数值返回 `400`。
- `offset: integer` — 默认为 `0`，负值按 `0` 处理。非整数值返回 `400`。

类是按 `skill_lineage_parents` 在全部 `skill_records` 行上得到的无向连通分量；指向不存在技能 ID 的边会被忽略。没有请求正文。成功时返回 `200` 和 `{ items: SkillClass[], count: number, total: number, limit: number, offset: number }`；`count` 是返回项数，`total` 是分页前匹配 `query` 的类数。每个 `SkillClass` 包含：

- `class_id: string` — 代表项的 `skill_id`；
- `representative: Skill` — 代表项的完整 `Skill` 对象，选择顺序为：活动版本优先，然后 `generation` 更高、`score` 更高、`last_updated` 更晚；
- `version_count: number`、`active_count: number` — 类的版本总数与活动版本数；
- `best_score: number`、`average_score: number` — 所有版本 `score` 的最大值与平均值；
- `latest_updated: string` — 所有版本中最大的 `last_updated`；
- `origins: string[]` — 排序去重后的 `lineage_origin` 值；
- `tags: string[]` — 所有版本排序去重后的标签；
- `total_selections: number` — 所有版本的总和；
- `trust_uniform: boolean` — 是否所有版本的 `trust_state` 都与代表项相同。

非法的 `limit` 或 `offset` 返回 `400`；存储失败返回 `503`；工作线程或 JSON 序列化失败返回 `500`。

### `GET /skills/stats`

没有参数或请求正文。成功时返回 `200` 和 `SkillStats`：

- `total_skills`、`total_skills_all`、`total_analyses`、`evolution_candidates`、`total_selections`、`total_uses`、`total_applied`、`total_completions`、`total_fallbacks: number`；
- `total_classes: number` — 按 `/skills/classes` 相同逻辑计算的技能类数；`scored_skills: number` — 使用次数大于零的技能记录数（`MAX(total_selections, invoked events) > 0`）；
- `by_category`、`by_origin`、`by_trust_state: Record<string,number>`；
- `total_listed_events`、`total_discovered_events`、`total_invoked_events`、`total_applied_events`、`total_completed_events`、`total_fallback_events: number`；
- `average_score: number`、`skills_with_activity: number`、`skills_with_recent_analysis: number`；
- `top_by_effective_rate: Skill[]`（最多五项）。

存储失败时返回 `503`；工作线程失败时返回 `500`。

### `GET /skills/{skill_id}`

路径参数 `skill_id: string` 用于标识技能。没有查询参数或请求正文。成功时返回 `200`，包含以上所有 `Skill` 字段，以及：

- `recent_analyses: ExecutionAnalysis[]` — 最多十项。每项包含 `task_id`、`timestamp`、`execution_note`、`analyzed_by`、`analyzed_at: string`；`task_completed: boolean`；`tool_issues: string[]`；`skill_judgments: {skill_id: string, skill_applied: boolean, note: string}[]`；`skill_phase_failed_skill_ids: string[]`；`evolution_suggestions: object[]`。
- `source: SkillSource` — 包含 `exists: boolean`、`path: string`、`content: string|null`。

ID 不存在时返回 `404` 和技能未知错误；存储失败时返回 `503`；工作线程失败时返回 `500`。

### `GET /skills/{skill_id}/source`

路径参数 `skill_id: string`。没有查询参数或请求正文。成功时返回 `200` 和 `SkillSource`：`exists: boolean`、`path: string`、`content: string|null`。源文件缺失或无法读取时返回 `exists: false` 和 `content: null`；技能未知时返回 `404`。存储失败时返回 `503`；工作线程失败时返回 `500`。

### `GET /skills/{skill_id}/lineage`

路径参数 `skill_id: string`。没有查询参数或请求正文。成功时返回 `200` 和 `{ skill_id: string, nodes: SkillLineageNode[], edges: SkillLineageEdge[], total_nodes: number }`。每个节点包含 `skill_id`、`name`、`description`、`origin`、`created_at`、`visibility`、`trust_state: string`；`generation`、`trust_successes`、`trust_failures`、`total_selections: number`；`is_active`、`enabled: boolean`；`tags: string[]`；`score`、`effective_rate: number`。每条边包含 `source: string`、`target: string`。节点集合包含该技能的父子技能群。ID 未知时返回 `404`；存储失败时返回 `503`；工作线程失败时返回 `500`。

## 演进记录

以证据为依据的演进路由会读取证据存储。除非路由另行说明其他字段，列表响应均使用 `{ items: T[], count: number }`。证据数据库文件不存在时，列表端点返回空列表；详情端点返回 `404`。

### `GET /evolution/jobs`

查询参数：`status: string` 默认为空（为空或 `all` 时不进行筛选）；`limit: integer` 默认为 `100`，限制在 `1..=500` 范围内。没有请求正文。成功时返回 `200` 和 `{items: EvolutionJob[], count: number}`。每项任务包含 `job_id`、`trigger_type`、`status`、`reason`、`evidence_profile`、`subprofile`、`idempotency_key`、`created_at: string`；`reason_tags: string[]`；`scope: object`；`manifest_watermark`、`attempts: number`；`locked_at`、`completed_at`、`result_ref`、`error`、`updated_at: string|null`；`profile_fallback: boolean`；以及 `packet_ids`、`decision_ids`、`admission_ids`、`candidate_ids`、`validation_ids`、`action_ids: string[]`。旧版存储不可用或证据查询失败时返回 `503`；工作线程失败时返回 `500`。

### `GET /evolution/jobs/{job_id}`

路径参数 `job_id: string`。没有查询参数或请求正文。成功时返回 `200` 和一项 `EvolutionJob`，字段如上所述。ID 未知时返回 `404`；存储或查询失败时返回 `503`；工作线程失败时返回 `500`。

### `GET /evolution/packets/{packet_id}`

路径参数 `packet_id: string`。没有查询参数或请求正文。成功时返回 `200` 和从已存储 JSON 解析出的数据包对象；路由会保留数据包的对象字段。数据包未知、无效或不是对象时返回 `404`。存储或查询失败时返回 `503`；工作线程失败时返回 `500`。

### `GET /evolution/decisions/{decision_id}`

路径参数 `decision_id: string`。没有查询参数或请求正文。成功时返回 `200` 和一个对象，其中包含 `decision_id`、`trigger_job_id`、`packet_id`、`proposed_action`、`candidate_policy`、`reason_summary`、`analyzed_by`、`created_at: string`；`target_skill_ids`、`reason_tags`、`risks`、`candidate_ids`、`action_ids: string[]`；`confidence: number`；`source_analysis_id: number|null`；`noop_reason: string|null`；`evidence_claims: {claim: string, refs: string[], confidence: string}[]`；以及 `admission: Admission|null`。`Admission` 包含 `admission_id`、`decision_id`、`packet_id`、`outcome`、`reviewed_by`、`created_at: string`；`hard_failures`、`warnings`、`required_refs_checked: string[]`。ID 未知时返回 `404`；存储或查询失败时返回 `503`；工作线程失败时返回 `500`。

### `GET /evolution/candidates`

查询参数：`status: string` 默认为 `pending`；为空或 `all` 时不进行筛选。`limit: integer` 默认为 `100`，限制在 `1..=500` 范围内。没有请求正文。成功时返回 `200` 和 `{items: EvolutionCandidate[], count: number, status: string}`；`status` 会原样返回提供的值或默认值。每个候选项包含 `candidate_id`、`proposed_action`、`status`、`admission_id`、`decision_id`、`recurrence`、`merge_key`、`created_at`、`updated_at: string`；`source_task_ids`、`target_skill_ids`、`evidence_refs`、`similar_skill_ids`、`needed_evidence: string[]`；`decision_snapshot: object`；`recurrence_count: number`；`promoted_action_id`、`rejection_reason`、`blocked_reason: string|null`；`last_recheck_result: object|null`。旧版存储或证据存储不可用，或查询失败时返回 `503`；工作线程失败时返回 `500`。

### `GET /evolution/candidates/{candidate_id}`

路径参数 `candidate_id: string`。没有查询参数或请求正文。成功时返回 `200` 和一项 `EvolutionCandidate`，字段如上所列。ID 未知时返回 `404`；存储或查询失败时返回 `503`；工作线程失败时返回 `500`。

### `POST /evolution/candidates/{candidate_id}/reject`

路径参数 `candidate_id: string`。可选 JSON 请求正文 `{ "reason": string }`；缺失、空白或非字符串的 reason 会变为 `"manual reject"`。服务会将状态设为 `rejected`，更新 `updated_at`，清除 `promoted_action_id`、`blocked_reason` 和 `needed_evidence`。成功时返回 `200` 和更新后的 `EvolutionCandidate`。候选项未知或证据存储缺失时返回 `404`；数据库失败时返回 `503`；工作线程失败时返回 `500`。

### `GET /evolution/review-items`

查询参数：`limit: integer`，默认为 `100`，限制在 `1..=500` 范围内。没有请求正文。成功时返回 `200` 和 `{items: EvolutionReviewItem[], count: number}`。每项包含 `item_id`、`item_type`（`candidate`、`admission` 或 `validation`）、`status`、`title`、`summary`、`created_at`、`updated_at: string`；`action_kind: "inspect"`；`approval_available: boolean`；以及可选的 `candidate_id`、`decision_id`、`admission_id`、`packet_id`、`validation_id`、`blocking_stage`、`review_note: string`。存储或查询失败时返回 `503`；工作线程失败时返回 `500`。

### `GET /evolution/actions/{action_id}`

路径参数 `action_id: string`。没有查询参数或请求正文。成功时返回 `200` 和一个操作对象：`action_id`、`decision_id`、`trigger_job_id`、`authoring_id`、`validation_id`、`action_type`、`commit_status`、`staging_dir`、`active_target_dir`、`created_at: string`；`skill_id`、`backup_dir`、`failure_reason`、`committed_at: string|null`；`parent_skill_ids`、`changed_files`、`evidence_refs: string[]`；`validation: object|null`；`decision: object|null`；`failures: object[]`。每项失败还包含已存储的 `failure_id`、`action_id`、`phase`、`status`、`error`、`created_at` 字段以及 `details: object`。ID 未知时返回 `404`；存储或查询失败时返回 `503`；工作线程失败时返回 `500`。

## 质量信号

### `GET /quality-signals`

查询参数：`subject_type: string`、`subject_id: string` 和 `actionability: string` 默认为空；各值为空或 `all` 时禁用对应筛选。`not_triggerable: boolean` 默认为 false（值为 `0`、`false`、`no` 或 `off` 时表示 false；提供其他值时表示 true）。`limit: integer` 默认为 `100`，限制在 `1..=500` 范围内。没有请求正文。成功时返回 `200` 和 `{items: QualitySignalAuditRow[], count: number}`。每项包含 `signal_ref`、`signal_type`、`subject_type`、`subject_id`、`tool_key`、`skill_id`、`actionability`、`evidence_status`、`merge_key`、`job_id`、`job_status`、`admission_status`、`not_triggerable_reason: string`；`raw_backref_count: number`；`admission_hard_failures`、`admission_warnings: string[]`。信号索引缺失时返回空列表。存储或查询失败时返回 `503`；工作线程失败时返回 `500`。

### `GET /quality-signals/jobs`

查询参数 `limit: integer` 默认为 `100`，限制在 `1..=500` 范围内。没有请求正文。成功时返回 `200` 和 `{items: QualitySignalAuditRow[], count: number}`。字段与 `/quality-signals` 相同。列表从质量信号任务中生成信号条目；信号索引数据缺失时，条目中的信号元数据可能为空，原始反向引用数量为零。存储或查询失败时返回 `503`；工作线程失败时返回 `500`。

## 证据引用

### `GET /evidence/refs/{ref_id}`

路径参数 `ref_id: string`。查询参数 `include_preview: boolean` 默认为 true；表示 false 的值为 `0`、`false`、`no` 和 `off`（不区分大小写）。没有请求正文。成功时返回 `200` 和证据引用对象：

- `ref_id`、`ref_type`、`producer`、`created_at`、`reliability`、`role`、`preview: string`；
- `uri`、`session_id`、`task_id`、`parent_task_id`、`turn_id`、`agent_id`、`hash: string|null`；
- `metadata: object`、`raw_backrefs: string[]`、`contains_secret: boolean`；
- `first_seen_watermark`、`last_seen_watermark: number|null`。

响应会对类似机密的文本和元数据键做脱敏。当 `include_preview=false` 或记录标记为含有机密内容时，`preview` 为空。ID 未知时返回 `404`；存储或查询失败时返回 `503`；工作线程失败时返回 `500`。

### `GET /evidence/refs/{ref_id}/preview`

路径参数 `ref_id: string`。查询参数 `max_chars: integer` 默认为 `2000`，限制在 `0..=8000` 范围内。没有请求正文。成功时返回 `200` 和 `{ref: EvidenceRef, ref_id: string, source: string, content: string, max_chars: number, original_length: number, truncated: boolean}`。`source` 为 `preview` 或 `file`；此响应中的 `ref.preview` 为空。截断前会先对文本脱敏。引用未知时返回 `404`；引用标记为含机密内容、文件位于允许的根目录之外，或可读文件包含机密时返回 `403`。路径缺失或不是文件时返回 `404`。存储或查询失败时返回 `503`；工作线程失败时返回 `500`。

## 工作流

### `GET /workflows`

没有查询参数或请求正文。成功时返回 `200` 和 `{items: WorkflowSummary[], count: number}`。每项摘要包含：

- `id`、`path`、`task_id`、`task_name`、`instruction`、`status: string`；
- `recorded_status: string|null` — 原始 `metadata.execution_outcome.status`（未记录 outcome 时为 `null`）；
- `statistics_measured: boolean` — 仅当按轨迹测量了步骤统计时为 true；
- `step_statistics: {available: boolean, total_steps: number, success_count: number, success_rate: number|null}` — 测量得到的步骤统计；`available` 为 false 时计数为 `0`，`success_rate` 为 `null`。`success_rate` 与 `WorkflowSummary.success_rate` 一样使用 `0..1` 范围。顶层的 `status`、`total_steps`、`success_count` 和 `success_rate` 为兼容性保留；
- `log_root`、`log_root_label`、`log_folder`、`log_folder_label`、`log_relative_path`、`recording_task_id`、`benchmark_task_id`、`benchmark_task_run_id`、`benchmark_run_name`、`instruction_source: string|null`；
- `iterations`、`execution_time`、`total_steps`、`success_count`、`success_rate`、`agent_action_count`、`screenshot_count: number`；
- `start_time`、`end_time`、`video_url: string|null`；
- `backend_counts`、`tool_counts: Record<string,number>`；
- `has_video: boolean`、`selected_skills: string[]`。

旧版存储不可用时返回 `503`；工作线程失败时返回 `500`。

### `GET /workflows/{workflow_id}`

路径参数 `workflow_id: string`。没有查询参数或请求正文。成功时返回 `200`，包含所有 `WorkflowSummary` 字段，以及：

- `metadata: object`；
- `statistics: {total_steps: number, success_count: number, success_rate: number, backends: Record<string,number>, tools: Record<string,number>}`；
- `trajectory: object[]`、`plans: object[]`、`decisions: string[]`、`agent_actions: object[]`；
- `agent_statistics: {total_actions: number, by_agent: Record<string,number>, by_type: Record<string,number>}`；
- `timeline: WorkflowTimelineEvent[]`；每个事件包含 `timestamp`、`type`（`agent_action` 或 `tool_execution`）、`label: string`、`details: object`，以及可选的 `step: number`、`agent_name`、`agent_type`、`backend`、`status: string`；
- `trace: WorkflowTrace`；其中 `summary` 包含 `total_events: number`、`harness_counts: Record<string,number>`、`agents`、`tools: string[]`、`iterations: number[]`、`has_conversation_log`、`has_agent_actions`、`has_tool_trajectory: boolean`、`source_files: Record<string,string>`、`workflow_id: string`。`events` 包含 `WorkflowTraceEvent[]`；每个事件包含 `event_id`、`sequence: number`、`timestamp`、`harness`、`source`、`title`、`summary`、`decision`、`impact: string`；`iteration: number|null`、`status`、`agent_name`、`tool_name`、`backend: string|null`；`based_on: string[]`、`inputs`、`outputs: WorkflowTraceDatum[]`、`metadata`、`raw: object`。每项数据包含 `label`、`kind`、`preview: string`、`value: unknown`。
- `artifacts: {init_screenshot_url: string|null, screenshots: {name: string, path: string, url: string}[], video_url: string|null}`。

工作流未知时返回 `404`；存储失败时返回 `503`；工作线程失败时返回 `500`。

### `GET /workflows/{workflow_id}/artifacts/{*artifact_path}`

路径参数：`workflow_id: string`、`artifact_path: string`（通配路径可以包含多个路径段）。没有查询参数或请求正文。成功时返回 `200`，响应内容为产物字节，内容类型根据文件扩展名选择。该路由会将解析后的文件限制在工作流目录内。工作流未知、文件缺失、路径不是文件或路径位于工作流目录之外时返回 `404`；存储失败时返回 `503`；在适用情况下，工作线程、读取或响应失败时返回 `500`。

## 仪表板客户端未使用的已注册 API 路由

仪表板 API 客户端不会调用 `GET /skills/{skill_id}/source`、`GET /quality-signals/jobs`、`GET /evolution/packets/{packet_id}` 或 `GET /evolution/decisions/{decision_id}`。这些路由仍处于注册状态，可供通过身份验证的客户端使用。`/search` 上的独立 HTML 页面与 `/api/v1/search` 相互独立。
