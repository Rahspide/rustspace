[English](../MCP_TOOLS.md) | 简体中文 | [Русский](../ru/MCP_TOOLS.md)

# MCP 工具

RustSpace 通过 Streamable HTTP 在 `/mcp` 提供 Model Context Protocol。默认监听地址为 `127.0.0.1:8081`；使用 `RUSTSPACE_MCP_ADDR` 配置。可选的 `RUSTSPACE_MCP_INTERNAL_ADDR` 会启动第二个监听器，该监听器具有相同的 MCP 路由和主机允许列表，但不启用 Bearer 身份验证。设置了 `RUSTSPACE_MCP_TOKEN` 时，外部监听器要求提供 `Authorization: Bearer <token>`。令牌为空时服务无法启动；未设置令牌时则不启用身份验证。`GET /healthz` 返回 `{"status":"ok"}`。

服务器默认允许 `localhost`、`127.0.0.1` 和 `::1` 主机。`RUSTSPACE_MCP_ALLOWED_HOSTS` 可添加以逗号分隔的主机。配置客户端 URL 时须包含 `/mcp`。请将 Bearer 令牌保存在客户端的机密存储或由环境变量提供的配置中。

## 连接客户端

### OpenCode

在 OpenCode 配置中添加远程 MCP 服务器。仅当监听器要求身份验证时才提供请求头：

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

未启用身份验证时，省略 `headers`。示例地址是默认的回环监听器；请使用 OpenCode 进程可访问的地址。

### Claude Code

注册 HTTP 端点：

```sh
claude mcp add --transport http rustspace http://127.0.0.1:8081/mcp
```

如果启用了身份验证，请使用 Claude Code 版本支持的请求头或机密配置方式设置 Bearer 请求头。不要将真实令牌写入共享文件。

### 通用 MCP 客户端

选择 Streamable HTTP，初始化 MCP 会话，然后调用 `tools/list` 和 `tools/call`。工具参数以 JSON 对象发送，并在需要时附上 Bearer Authorization 请求头。工具调用结果包含一个文本内容块，其中是序列化后的 JSON。即使 JSON 文本描述应用错误，协议层的结果仍会显示成功；请检查 `error` 或 `status` 字段。

## 结果约定

每次调用都会返回一个 MCP 文本块，其中以文本形式序列化了 JSON，且 `isError` 为 false。大多数失败会以 JSON 负载表示，而非 MCP 协议错误。七个兼容工具已发布的输出架构会将负载文本包装在必需的 `result` 字符串中。`get_skill`、`list_skills` 和 `report_task_result` 是 RustSpace 工具；它们序列化后的负载也会通过文本块返回。

以下架构会区分必需参数和可选参数。默认值为 `null` 表示可以省略参数，且实现会将其视为缺省。JSON 类型包括 `string`、`integer`、`boolean` 和字符串数组。

## 本地工具

### `search_skills`

搜索本地技能索引。实现采用混合搜索，并按评分从高到低返回最佳匹配项。

| 参数 | 类型 | 必需 | 默认值 | 说明 |
|---|---|---:|---|---|
| `query` | string | 是 | — | 搜索文本。 |
| `limit` | integer | 否 | `20` | 匹配项上限；最高为 100。 |

响应字段：

| 字段 | 类型 | 含义 |
|---|---|---|
| `results` | array | 搜索匹配项。 |
| `results[].skill_id` | string | 已编入索引的技能标识符。 |
| `results[].name` | string | 技能名称。 |
| `results[].description` | string | 技能说明。 |
| `results[].source` | string | 来源标签，目前为 `openspace-local`。 |
| `results[].score` | number | 搜索评分。 |
| `count` | integer | 返回的匹配项数量。 |
| `source` | string | 响应来源，目前为 `local`。 |

请求示例：

```json
{"query":"write a unit test","limit":5}
```

响应文本示例：

```json
{"results":[{"skill_id":"testing","name":"testing","description":"Testing procedures","source":"openspace-local","score":0.72}],"count":1,"source":"local"}
```

评分和匹配项取决于当前索引和搜索服务。搜索出错时返回 `{"error":"..."}`。请求数量默认为 20，且不能超过 `MAX_LIMIT`（100）。

### `get_skill`

按名称读取一个已编入索引的技能，无需另行读取文件系统。查找会先尝试精确名称，再尝试不区分大小写的匹配。正文最多包含 20,000 个 Unicode 字符。

| 参数 | 类型 | 必需 | 默认值 | 说明 |
|---|---|---:|---|---|
| `name` | string | 是 | — | 技能名称，例如搜索或列表返回的名称。 |

响应字段：

| 字段 | 类型 | 含义 |
|---|---|---|
| `skill_id` | string | 已编入索引的标识符。 |
| `name` | string | 匹配到的技能名称。 |
| `description` | string | 已编入索引的说明。 |
| `path` | string | 已编入索引的技能文件路径。 |
| `category` | string | 已编入索引的类别。 |
| `body` | string | 已编入索引的正文，超过 20,000 个字符时会截断。 |

请求示例：

```json
{"name":"testing"}
```

响应文本示例：

```json
{"skill_id":"testing","name":"testing","description":"Testing procedures","path":"/skills/testing/SKILL.md","category":"workflow","body":"# Testing\n..."}
```

缺少名称时返回 `{"error":"name is required"}`。名称不在索引中时返回 `{"error":"skill not found: <name>"}`。路径仅为元数据；工具返回的是已编入索引的正文，不会读取调用方提供的路径。

### `list_skills`

按名称顺序列出已编入索引的技能。默认情况下，查询仅包含 `is_active` 和 `enabled` 标志均为 true 的行。

| 参数 | 类型 | 必需 | 默认值 | 说明 |
|---|---|---:|---|---|
| `category` | string | 否 | `null` | 仅返回完全匹配该类别的结果。 |
| `limit` | integer | 否 | `100` | 本页的行数上限。 |
| `offset` | integer | 否 | `0` | 跳过的匹配行数。 |
| `include_inactive` | boolean | 否 | `false` | 为 true 时包含未启用或已停用的行。 |

响应字段：

| 字段 | 类型 | 含义 |
|---|---|---|
| `items` | array | 本页的行。 |
| `items[].name` | string | 技能名称。 |
| `items[].description` | string | 技能说明。 |
| `items[].category` | string | 类别。 |
| `items[].is_active` | boolean | 已编入索引的启用标志。 |
| `count` | integer | 本页的行数。 |
| `total` | integer | 分页前符合筛选条件的行数。 |

请求示例：

```json
{"category":"workflow","limit":20,"offset":0,"include_inactive":false}
```

响应文本示例：

```json
{"items":[{"name":"testing","description":"Testing procedures","category":"workflow","is_active":true}],"count":1,"total":1}
```

`include_inactive` 会包含 `is_active=0` 或 `enabled=0` 的行。查询前，较大的无符号 limit 和 offset 值会限制在 SQLite 有符号 64 位整数的最大值以内。

### `execute_task`

为任务选择一个本地技能，并向调用方返回技能指令。这是委派式执行：调用方自己的会话负责遵循返回的指令。此工具不会运行单独的智能体循环。

| 参数 | 类型 | 必需 | 默认值 | 说明 |
|---|---|---:|---|---|
| `task` | string | 是 | — | 任务说明。不能为空白。 |
| `skill_name` | string | 否 | — | 直接选择此技能；先精确匹配名称，再执行不区分大小写的查找。 |

选中技能时的响应：

| 字段 | 类型 | 含义 |
|---|---|---|
| `status` | string | `success`。 |
| `mode` | string | `delegated`。 |
| `skill` | object | 选中技能的元数据：`skill_id`、`name`、`description`、`path`、`category`。 |
| `response` | string | 技能正文及供调用方执行任务的指令。 |
| `skills_used` | array of strings | 选中的技能名称。 |
| `evolved_skills` | array | 此实现中为空。 |
| `upload_ready` | boolean | 此实现中为 `false`。 |
| `next` | string | 在调用方会话中运行该技能的指令。 |
| `task_id` | string | 与 `report_task_result` 一起使用的标识符。 |

请求示例：

```json
{"task":"Add validation to the CSV import","skill_name":"csv"}
```

响应文本示例：

```json
{"status":"success","mode":"delegated","skill":{"skill_id":"csv","name":"csv","description":"CSV handling","path":"/skills/csv/SKILL.md","category":"workflow"},"response":"# Skill: csv\n...\n## Now do this\n...","skills_used":["csv"],"evolved_skills":[],"upload_ready":false,"next":"run the skill in the caller's session","task_id":"task_0123456789abcdef01234567"}
```

原版 OpenSpace `execute_task` 还接受 `workspace_dir`、`max_iterations`、`skill_dirs` 和 `search_scope`；RustSpace 不接受也不使用这些参数。省略 `skill_name` 时，实现会搜索任务，只有评分至少为 0.35 时才选择最佳匹配项。否则返回 `status: "no_match"`，并附上最多三个候选名称、说明和提示。提供 `skill_name` 时，工具直接选择指定技能，优先精确匹配名称，未匹配时再不区分大小写地查找。`response` 最多包含正文的 20,000 个字符。实现会尽力记录调用数据。

### `fix_skill`

要求已配置的模型按指定方向改写一个技能的 `SKILL.md`。通过验证的改写会先备份，再以原子方式写入；被拒绝的改写不会替换文件。

| 参数 | 类型 | 必需 | 默认值 | 说明 |
|---|---|---:|---|---|
| `skill_dir` | string | 已发布架构中必需 | — | 技能目录。实现也接受 `skill_name` 作为替代参数。 |
| `direction` | string | 是 | — | 要求的更改；不能为空白。 |
| `skill_name` | string | 否，实现扩展 | — | 当没有 `skill_dir` 时，通过索引解析技能。 |

写入成功时的响应：

| 字段 | 类型 | 含义 |
|---|---|---|
| `status` | string | `fixed`。 |
| `skill` | object | 技能元数据：`skill_id`、`name`、`description`、`path`、`category`。 |
| `changed_files` | array of strings | 包含 `SKILL.md`。 |
| `backup` | string | 修复前备份的路径。 |
| `summary` | string | 字符数变化和所要求的方向。 |
| `task_id` | string | 用于 `report_task_result` 的标识符。 |

模型输出被拒绝时返回 `{"status":"rejected","reason":"...","task_id":"..."}`。其他失败返回 `status: "error"` 和 `error` 字段。

请求示例：

```json
{"skill_dir":"/skills/testing","direction":"Clarify when to use table-driven tests"}
```

响应文本示例：

```json
{"status":"fixed","skill":{"skill_id":"testing","name":"testing","description":"Testing procedures","path":"/skills/testing/SKILL.md","category":"workflow"},"changed_files":["SKILL.md"],"backup":"/skills/testing/SKILL.md.bak-pre-fix-20261206T074530Z","summary":"rewrote SKILL.md (400 -> 430 chars) per: Clarify when to use table-driven tests","task_id":"task_0123456789abcdef01234567"}
```

目标目录必须解析到已配置的技能根目录内，且其中必须包含 `SKILL.md`。配置的 LLM URL 不能为空。验证器会拒绝空输出、整文件代码围栏、格式错误或缺失的前置元数据、空正文、原有前置元数据键被删除或更改类型，以及字符数不足原文一半或超过原文两倍的改写。工具会尽力记录失败。模型端点超时为 120 秒。

### `report_task_result`

记录调用方针对 `execute_task` 或 `fix_skill` 返回的 `task_id` 提交的完成情况。工具会存储一条分析记录，并尝试进行一次模型分析；即使分析或解析失败，记录仍会保留。

| 参数 | 类型 | 必需 | 默认值 | 说明 |
|---|---|---:|---|---|
| `task_id` | string | 是 | — | 任务工具返回的非空白任务标识符。 |
| `status` | string，`success` 或 `failed` | 是 | — | 任务是否成功。 |
| `summary` | string | 否 | `""` | 简短结果摘要。 |
| `details` | string | 否 | `null` | 可选的补充背景。 |

记录报告时的响应字段：

| 字段 | 类型 | 含义 |
|---|---|---|
| `status` | string | `recorded`。 |
| `task_id` | string | 已记录的标识符。 |
| `analyzed` | boolean | 模型分析是否完成。 |
| `reason` | string，可选 | 分析失败原因；无此字段时省略。 |

请求示例：

```json
{"task_id":"task_0123456789abcdef01234567","status":"success","summary":"Added the validation and tests."}
```

响应文本示例：

```json
{"status":"recorded","task_id":"task_0123456789abcdef01234567","analyzed":true}
```

`task_id` 会去除首尾空白，且不能为空。除 `success` 或 `failed` 以外的状态都会返回错误。任务不存在时返回 `{"error":"unknown task_id: ...","status":"error"}`。分析最多运行 60 秒。分析发现建议时，会尽力将其提交至演进流程；提交失败不会使已记录的报告失效。

## 云端兼容工具

云端设置通过 `RUSTSPACE_CLOUD_URL`、`RUSTSPACE_CLOUD_API_KEY`、`RUSTSPACE_CLOUD_AGENT_NAME` 和 `RUSTSPACE_CLOUD_MODE` 配置。`cloud_auth_flow` 的 `status` 操作会显示模式和缺少的设置。模式为 `off` 或未配置密钥时，工具报告“云端未配置”；模式为 `live` 且已配置密钥时，报告“已配置，但客户端不属于此构建”。原项目的云端客户端尚未移植，因此此构建没有 HTTPS 客户端。`open-space.cloud` 服务正常运行。其他云端操作不会进行身份验证、浏览、导入或上传，也不会联系云服务。

### `cloud_auth_flow`

| 参数 | 类型 | 必需 | 默认值 |
|---|---|---:|---|
| `action` | string | 是 | — |
| `email` | string 或 null | 否 | `null` |
| `password` | string 或 null | 否 | `null` |
| `name` | string 或 null | 否 | `null` |
| `agent_name` | string | 否 | `rustspace-local-agent` |
| `agent_id` | string 或 null | 否 | `null` |
| `persist` | boolean | 否 | `true` |
| `credentials_path` | string 或 null | 否 | `null` |

`status` 操作会显示云端模式和缺少的设置。其他有效操作包括：`bootstrap_agent_key`、`list_agents`、`login_user`、`register_user`、`rotate_agent_key`、`verify_agent_key`。不支持的操作会返回 `status: "error"` 负载，并列出有效操作。有效操作仍要求 `email` 非空；否则返回 `email is required`。参数有效时，返回内容恰为：

```json
{"error":"cloud auth is not configured: this build runs without the OpenSpace cloud backend","status":"error"}
```

请求示例：

```json
{"action":"list_agents","email":"user@example.invalid"}
```

响应文本示例：

```json
{"error":"cloud auth is not configured: this build runs without the OpenSpace cloud backend","status":"error"}
```

此构建中的工具不会使用密码、名称、智能体、持久化或凭据路径值来执行云端操作。

### `cloud_browse_skills`

| 参数 | 类型 | 必需 | 默认值 |
|---|---|---:|---|
| `action` | string | 是 | — |
| `query` | string 或 null | 否 | `null` |
| `search_id` | string 或 null | 否 | `null` |
| `package_ids` | 字符串数组或 null | 否 | `null` |
| `package_id` | string 或 null | 否 | `null` |
| `cloud_skill_id` | string 或 null | 否 | `null` |
| `target_dir` | string 或 null | 否 | `null` |
| `local_category` | string 或 null | 否 | `null` |
| `local_category_path` | string 或 null | 否 | `null` |
| `limit` | integer | 否 | `8` |
| `audience` | string | 否 | `requester_visible` |
| `artifact_filter` | string | 否 | `downloadable_only` |
| `max_packages_per_pull` | integer | 否 | `40` |
| `max_skills_per_pull` | integer | 否 | `40` |

有效操作：`local_placement`、`local_taxonomy`、`recall`、`pull_projection`、`search_skills`、`fetch_skill_detail`、`import_skill`、`import_package_bundle`。未知操作会返回 `status: "error"`、代码 `UNKNOWN_CLOUD_BROWSE_ACTION`、提供的操作、有效操作和建议顺序。建议顺序为 `recall`、`pull_projection`、`search_skills`、`fetch_skill_detail`、`local_placement`、`import_skill`。

对于 `local_taxonomy` 和 `local_placement`，如果已配置的旧版存储存在，则返回 `{"error":"local taxonomy is not ported: use the dashboard skills list in this build","status":"error"}`。如果该存储未配置或不存在，则返回 `{"error":"unable to open database file","status":"error"}`。其他所有有效操作均返回：

```json
{"error":"cloud browsing is not configured: this build runs without the OpenSpace cloud backend","status":"error"}
```

请求示例：

```json
{"action":"search_skills","query":"testing","limit":8}
```

响应文本示例：

```json
{"error":"cloud browsing is not configured: this build runs without the OpenSpace cloud backend","status":"error"}
```

### `upload_skill`

| 参数 | 类型 | 必需 | 默认值 |
|---|---|---:|---|
| `skill_dir` | string | 是 | — |
| `visibility` | string | 否 | `private` |
| `cloud_package_path` | string 或 null | 否 | `null` |
| `cloud_package_id` | string 或 null | 否 | `null` |
| `cloud_parent_package_id` | string 或 null | 否 | `null` |
| `cloud_new_package_segment` | string 或 null | 否 | `null` |
| `cloud_sub_domain_package_id` | string 或 null | 否 | `null` |
| `cloud_package_query` | string 或 null | 否 | `null` |
| `cloud_package_path_prefix` | string 或 null | 否 | `null` |
| `cloud_package_limit` | integer | 否 | `12` |
| `origin` | string 或 null | 否 | `null` |
| `parent_local_skill_ids` | 字符串数组或 null | 否 | `null` |
| `owner_agent_id` | string 或 null | 否 | `null` |
| `submitted_skill_id` | string 或 null | 否 | `null` |
| `content_diff` | string 或 null | 否 | `null` |

工具会检查 `skill_dir` 中是否包含名为 `SKILL.md` 的文件，然后报告上传不可用。缺少 `skill_dir` 时返回 `{"error":"skill_dir is required"}`；文件缺失时返回 `{"error":"SKILL.md not found in <dir>"}`。文件存在时，返回：

```json
{"error":"cloud upload is not configured: this build runs without the OpenSpace cloud backend"}
```

请求示例：

```json
{"skill_dir":"/skills/testing","visibility":"private"}
```

响应文本示例：

```json
{"error":"cloud upload is not configured: this build runs without the OpenSpace cloud backend"}
```

## 常见工作流程

### 查找技能

使用面向任务的查询调用 `search_skills`。对合适的结果，使用 `get_skill` 获取完整的已编入索引元数据和正文；需要按类别浏览或分页时，使用 `list_skills`。

```json
{"query":"validate imported CSV rows","limit":5}
```

### 使用技能执行任务

使用具体任务调用 `execute_task`。在调用方会话中遵循返回的 `response`。如果自动匹配返回 `no_match`，请检查 `candidates`、细化查询，或通过实现支持的 `skill_name` 参数明确选择技能。

```json
{"task":"Validate imported CSV rows and add tests"}
```

### 报告结果

完成任务后，调用 `report_task_result`，提供返回的 `task_id`、`success` 或 `failed`，以及简洁、客观的摘要。补充背景有助于分析时，可添加 `details`。

```json
{"task_id":"task_0123456789abcdef01234567","status":"success","summary":"Added row validation and tests; test suite passed."}
```

### 提议修正技能

使用技能目录和具体的 `direction` 调用 `fix_skill`。检查结果：`fixed` 会提供备份路径；`rejected` 会说明候选内容未通过验证的原因。使用 `report_task_result` 报告最终任务结果。

```json
{"skill_dir":"/skills/testing","direction":"Add explicit guidance for table-driven tests"}
```
