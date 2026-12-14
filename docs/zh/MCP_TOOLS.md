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

`task_id` 会去除首尾空白，且不能为空。除 `success` 或 `failed` 以外的状态都会返回错误。任务不存在时返回 `{"error":"unknown task_id: ...","status":"error"}`。分析最多运行 60 秒。分析发现建议时，会尽力将其提交至演进流程；提交失败不会使已记录的报告失效。设置 `RUSTSPACE_CLOUD_TELEMETRY=on` 且云端已配置时，报告还会发送 `task-reported` 事件，包含 `status`、`task_id`、`request_id`、`occurred_at`，以及 `redaction_level: "redacted"` 和 `redaction_performed_by: "client"`。不会发送摘要或详情。发送失败只记入 debug 日志，不影响响应；未设置标志或设为 `off` 时不会访问网络。

## 云端兼容工具

云端设置包括 `RUSTSPACE_CLOUD_URL`（地址）、`RUSTSPACE_CLOUD_API_KEY`（可选）、`RUSTSPACE_CLOUD_AGENT_NAME`、`RUSTSPACE_CLOUD_MODE` 和 `RUSTSPACE_CLOUD_TELEMETRY`（默认 `off`）。地址不内置，也不暗示任何服务：服务器由你运行，名称由你给出。协议兼容 OpenSpace cloud API——原项目的服务只是协议来源，此构建中的任何内容都不指向它。本次移植二十项操作：账户与智能体密钥调用（`register_user`、`login_user`、`bootstrap_agent_key`、`list_agents`、`create_agent`、`rotate_agent_key`、`auth_me`）、密钥校验、包召回与包树浏览（`recall`、`pull_projection`、`package_root`、`package_children`、`domain_index`、`subtree_for_upload`）、技能搜索与详情、bundle 导入、技能上传及遥测事件。唯一尚未移植的是任务轨迹工件上传（`POST /api/v2/telemetry/task-trace-artifacts`，multipart）。`cloud_auth_flow` 的 `status` 操作会报告模式和缺少的设置。

自动遥测仅在显式启用时发送：未设置 `RUSTSPACE_CLOUD_TELEMETRY` 或设为 `off` 时，`report_task_result` 和 `evolve --apply` 不发送任何内容。原客户端自行发送遥测，且没有对应工具；`cloud_telemetry` 是此构建新增的工具。自动事件正文包含 `status`、（存在时的）`task_id`、`request_id`、`occurred_at` 和原客户端的脱敏默认值；不会包含摘要、详情或技能文本。发送失败只记入 debug 日志，不影响工具响应。

所有调用都需要 `RUSTSPACE_CLOUD_URL`，但 API 密钥不是必需项：自建服务器可能不要求凭据。模式为 `off` 或没有地址时，所有云端操作都停在 `cloud is not configured: set RUSTSPACE_CLOUD_URL and RUSTSPACE_CLOUD_MODE=live (see docs/CONFIGURATION.md); the API key is optional and the address is yours to choose`（只列出真正缺少的设置），不会有任何请求离开进程。

基地址可以是 `http://` 或 `https://`；读取和登录端点使用 `/api/v2`，智能体调用使用 `/api/v1`。使用 HTTPS 时按主机名发送 SNI（IP 字面量不发送），并按编译进二进制的 Mozilla 根证书（`webpki-roots`）校验证书链，校验不通过时停止并说明 TLS 失败原因：

```json
{"status":"error","code":"CLOUD_UNAVAILABLE","message":"TLS refused by cloud.example:443: invalid peer certificate: UnknownIssuer","retryable":true}
```

每个调用都携带 `User-Agent: RustSpace-Client/0.1` 和 `Accept: application/json`；仅在设置了密钥时才发送 `X-API-Key: <RUSTSPACE_CLOUD_API_KEY>`，未设置时不发送授权头。三个登录端点例外：它们不发送任何凭据，即使已配置 API 密钥也一样。智能体调用使用 `login_user` 返回的 `access_token` 发送 `Authorization: Bearer <access_token>`；`auth_me` 则使用 `X-API-Key: <api_key>`。JSON 请求体另外加上 `Content-Type: application/json`。密钥和密码不会写入日志、返回或回显；成功和错误响应中包含密钥或密码的字段都会替换为 `<redacted>`。只有 `api_key_configured` 和 `key_configured` 会报告密钥是否已设置。JSON 调用在 30 秒后超时。

服务器错误保留自己的形状：`status: "error"`、`status_code`，以及响应体或响应头中带有的 `code`（`code`、`error_code`、`error`、`type`）、`message`（`message` 或 `detail`）、`retryable`、`field_errors`、`suggested_action`、`request_id`（`request_id`、`trace_id` 或 `X-Request-ID` 头）。5xx 的 `retryable` 默认为 `true`。本地失败（连接被拒绝、超时、非 JSON 响应体）以 `CLOUD_UNAVAILABLE` 或 `CLOUD_NON_JSON_RESPONSE` 报告，并在消息中说明原因。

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

有效操作：`status`、`verify_agent_key`、`bootstrap_agent_key`、`list_agents`、`login_user`、`register_user`、`rotate_agent_key`。`status` 报告模式、是否设置了地址、是否设置了密钥、智能体名称、`live` 仍缺少的设置（先 `RUSTSPACE_CLOUD_URL`，后 `RUSTSPACE_CLOUD_MODE=live`），以及此构建移植了哪些云端操作。

#### 账户与智能体密钥

七项操作会各自向账户 API 发出一个请求。前三项使用 `/api/v2/auth/*`，不发送凭据；其余四项使用 `/api/v1`，并携带 `login_user` 返回的用户 bearer 令牌。由于捕获的 schema 未提供相应字段，此处额外接受两个参数：`access_token`（`login_user` 返回的访问令牌）和 `api_key`（智能体密钥，仅供 `auth_me` 使用）。

| 操作 | 请求 | 返回内容 |
|---|---|---|
| `register_user` | `POST /api/v2/auth/users/register`，请求体为 `{email,password}` | 新建的账户；schema 接受 `name`，但与原实现一致，不会发送。 |
| `login_user` | `POST /api/v2/auth/users/login`，请求体为 `{email,password}` | 一对令牌和账户信息；返回的 `access_token` 用于后续四项智能体操作。 |
| `bootstrap_agent_key` | `POST /api/v2/auth/agent-bootstrap`，请求体为 `{email,password,agent_name}` | 账户所有者、新建的智能体及一次性 `api_key`。 |
| `list_agents` | `GET /api/v1/agents`，使用 bearer 令牌 | 所有者的智能体列表。 |
| `create_agent` | `POST /api/v1/agents`，请求体为 `{name}`，使用 bearer 令牌 | 新智能体及一次性 `api_key`。 |
| `rotate_agent_key` | `POST /api/v1/agents/{agent_id}/rotate-key`，使用 bearer 令牌 | 替换用的一次性 `api_key`；旧密钥随即失效。 |
| `auth_me` | `GET /api/v1/auth/me`，使用 bearer 令牌或 `X-API-Key` | 凭据所属的 principal。 |

```json
{"action":"bootstrap_agent_key","email":"a@b.c","password":"correct horse","agent_name":"my-agent"}
```

bootstrap、create 或 rotate 响应中的 `api_key` 是唯一副本：服务器只展示一次，此构建不会保存。若要让云端调用使用该密钥，请自行将其设置为 `RUSTSPACE_CLOUD_API_KEY`。bootstrap 响应会同时返回所有者、智能体和密钥；`list_agents` 不会返回密钥。

所有请求在建立连接前完成校验。`email` 会去除首尾空白且不能为空；`password` 长度必须为 8–72 个字符，其他情况下按原样发送；`agent_name` 默认为 `RUSTSPACE_CLOUD_AGENT_NAME`，显式传入空值会被拒绝；`name`、`agent_id` 和 `access_token` 均不能为空。校验失败返回 `{"status":"error","code":"CLOUD_INVALID_ARGUMENT","message":"...","retryable":false}`。`agent_id` 按 `urllib.parse.quote(value, safe="")` 编码，例如 `ag 1/2` 会请求 `POST /api/v1/agents/ag%201%2F2/rotate-key`。

成功响应按服务器返回内容原样传递。错误也保留原有结构，但密码会替换为 `<redacted>`；即使服务器在错误消息中回显密码，也不会将其写入对话记录：

```json
{"status":"error","status_code":401,"code":"BAD_CREDENTIALS","message":"wrong password for <redacted>","request_id":"r_1"}
```

相关的流程尚未移植：邮箱已注册时自动注册或复用账户、将密钥保存到凭据文件（`persist`、`credentials_path`），以及 bootstrap 遇到名称冲突时自动回退到 `rotate_agent_key`。请手动依次运行 `login_user`、`list_agents` 和 `rotate_agent_key`。

`verify_agent_key` 向指定地址发送 `GET /api/v2/smoke`，仅在已配置密钥时携带该密钥，且无需 `email`。

校验成功时返回：

```json
{"status":"success","action":"verify_agent_key","ok":true,"method":"v2_smoke","key_configured":true,"response_code":200,"body":"{\"principal\":{\"agent_id\":\"agent_01\"}}"}
```

`body` 是响应的前 500 个字符。401 或 403 表示服务器拒绝了请求；由于密钥是可选的，回答不会猜测原因：

```json
{"status":"error","action":"verify_agent_key","ok":false,"message":"сервер отклонил запрос (401/403): the server rejected the request; set RUSTSPACE_CLOUD_API_KEY if it requires one","key_configured":false,"response_code":401,"response":{"status":"error","status_code":401,"code":"UNAUTHORIZED","message":"denied"}}
```

其他状态码或连接中断会返回上文描述的错误负载。不支持的操作返回 `status: "error"` 负载并列出有效操作。`persist` 和 `credentials_path` 虽被 schema 接受，但不会使用：除响应内容外，不会写入任何位置。

请求示例：

```json
{"action":"verify_agent_key"}
```

响应文本示例：

```json
{"status":"success","action":"verify_agent_key","ok":true,"method":"v2_smoke","key_configured":true,"response_code":200,"body":"{\"ok\":true}"}
```

### `cloud_browse_skills`

| 参数 | 类型 | 必需 | 默认值 |
|---|---|---:|---|
| `action` | string | 是 | — |
| `query` | string 或 null | 否 | `null` |
| `search_id` | string 或 null | 否 | `null` |
| `package_ids` | 字符串数组或 null | 否 | `null` |
| `package_id` | string 或 null | 否 | `null` |
| `snapshot_version` | string 或 null | 否 | `null` |
| `cloud_skill_id` | string 或 null | 否 | `null` |
| `target_dir` | string 或 null | 否 | `null` |
| `local_category` | string 或 null | 否 | `null` |
| `local_category_path` | string 或 null | 否 | `null` |
| `limit` | integer | 否 | `8` |
| `audience` | string | 否 | `requester_visible` |
| `artifact_filter` | string | 否 | `downloadable_only` |
| `max_packages_per_pull` | integer | 否 | `40` |
| `max_skills_per_pull` | integer | 否 | `40` |
| `child_packages_cursor` | string 或 null | 否 | `null` |
| `child_packages_limit` | integer | 否 | `50` |
| `skills_cursor` | string 或 null | 否 | `null` |
| `skills_limit` | integer | 否 | `50` |

游标和分页上限参数仅供 `package_children` 使用，但由于已发布的工具 schema 沿用上游定义（其中未列出这些参数），此处仍接受它们。

有效操作：`local_placement`、`local_taxonomy`、`recall`、`pull_projection`、`package_root`、`package_children`、`domain_index`、`subtree_for_upload`、`search_skills`、`fetch_skill_detail`、`import_skill`、`import_package_bundle`。包括 `subtree_for_upload` 在内的包树操作是此构建新增的；上游服务器没有这些操作，因此它返回的未知操作列表仍只列出上游支持的操作。推荐顺序为 `recall`、`pull_projection`、`search_skills`、`fetch_skill_detail`、`local_placement`、`import_skill`；若尚无搜索词，可用下文的包树流程替代前两步。未知操作返回 `status: "error"`、代码 `UNKNOWN_CLOUD_BROWSE_ACTION`、所传操作、有效操作列表和建议顺序。建议顺序为 `recall`、`pull_projection`、`search_skills`、`fetch_skill_detail`、`local_placement`、`import_skill`。

对于 `local_taxonomy` 和 `local_placement`，如果已配置的旧版存储存在，则返回 `{"error":"local taxonomy is not ported: use the dashboard skills list in this build","status":"error"}`；如果该存储未配置或不存在，则返回 `{"error":"unable to open database file","status":"error"}`。这两项保持本地，不需要云端设置。

`search_skills` 发送 `POST /api/v2/skills/search`，负载包含 `request_id`（生成为 `skill-search-<hex>`）、`query`（去除首尾空白，必需）、`audience`、限制在 1–50 的 `limit`、`artifact_filter`，以及仅在给出时才包含的 `package_id`。云端应答原样返回：`results[]`（`cloud_skill_id`、`title`、`summary`、`package_id`、`package_path`、`effective_visibility`、`manifest_hash`、`downloadable`、`metadata_only`、`score`、`snippet`），以及 `audience`、`root_package_id`、`root_package_path`、`skill_search_id`、`requested_mode`、`served_mode`、`semantic_status`、`fallback_reason`。

请求示例：

```json
{"action":"search_skills","query":"validate imported CSV rows","limit":5}
```

响应文本示例：

```json
{"results":[{"cloud_skill_id":"cs_7f21","title":"CSV row validator","summary":"Checks rows before import","package_id":"pk_3","package_path":"root/data/quality","effective_visibility":"public","manifest_hash":"mh_9c","downloadable":true,"metadata_only":false,"score":0.83,"snippet":"validate rows"}],"audience":"requester_visible","root_package_id":"pk_1","root_package_path":"root","skill_search_id":"ss_5b","requested_mode":"semantic","served_mode":"lexical","semantic_status":"degraded","fallback_reason":"embedding_unavailable"}
```

`fetch_skill_detail` 发送 `GET /api/v2/skills/{cloud_skill_id}`，按 `urllib.parse.quote(value, safe="")` 的方式编码标识符，并原样返回云端应答：`authored_metadata{name,description}`、`title`、`summary`、`package_id`、`package_path`、`manifest_hash`。

请求示例：

```json
{"action":"fetch_skill_detail","cloud_skill_id":"cs_7f21"}
```

响应文本示例：

```json
{"authored_metadata":{"name":"csv-row-validator","description":"Checks rows before import"},"title":"CSV row validator","summary":"Checks rows before import","package_id":"pk_3","package_path":"root/data/quality","manifest_hash":"mh_9c"}
```

各自的操作用到 `query` 和 `cloud_skill_id` 时它们是必需的；缺少时工具返回 `CLOUD_UNAVAILABLE` 负载，且不发送任何内容。`recall` 发送 `POST /api/v2/recall/search`，包含 `request_id`（自动生成，前缀为 `recall-`）、必填的 `query`、默认为 `requester_visible` 的 `audience`、范围为 1–50 的 `limit`（默认 10，不会自动截断）以及可选的 `task_id`。响应会原样返回，包含排序后的 `packages[]` 和供下一步使用的 `search_id`。

请求示例：

```json
{"action":"recall","query":"validate imported CSV rows","limit":5}
```

`pull_projection` 发送 `POST /api/v2/packages/pull`，包含 `request_id`（前缀为 `package-pull-`）、上一步 `recall` 返回的非空 `search_id`、由 recall 结果中选出的 1–50 个非空 `package_ids`，以及 `audience`。响应 `pulls[]` 原样返回；每项均指向随后由 `import_package_bundle` 导入的 bundle。

请求示例：

```json
{"action":"pull_projection","search_id":"s_5b","package_ids":["pk_3"]}
```

`query` 或 `search_id` 为空、`limit` 不在 1–50 范围内、`package_ids` 为空、ID 为空或 ID 数量超过 50 时，会在发送请求前拒绝，并返回 `CLOUD_INVALID_ARGUMENT` 及说明限制的消息。

获取并导入包的流程为 `recall` → `pull_projection` → `import_package_bundle`。

#### `package_root`、`package_children`、`domain_index` 与 `subtree_for_upload`

如果还没有搜索词，可从包树开始浏览；这也是上传时使用的树：`package_root` → `package_children`（逐页浏览）→ `import_package_bundle`。选择目标位置时，可用 `domain_index` → 选择子域 → `import_package_bundle`。各操作会原样返回服务器响应；此处只负责构造请求。

`package_root` 不带参数发送 `GET /api/v2/packages/root`，返回树的根节点及传给 `package_children` 的 `package_id`。

请求示例：

```json
{"action":"package_root"}
```

`package_children` 发送 `GET /api/v2/packages/{package_id}/children`，并按 `urllib.parse.quote(value, safe="")` 的方式对 ID 进行百分号编码。子包和技能分别分页，各自使用独立游标和页大小：`audience`（默认 `requester_visible`）、`child_packages_cursor` 和 `skills_cursor`（第一页不传，之后使用前一页响应中的游标）、`child_packages_limit` 和 `skills_limit`（范围 1–200，默认均为 50）。空游标会从请求中省略。

请求示例：

```json
{"action":"package_children","package_id":"pk_3","audience":"requester_visible","child_packages_limit":50,"skills_limit":50}
```

`domain_index` 不带参数发送 `GET /api/v2/packages/domain-index`，一次返回完整索引：`snapshot_version` 以及包含 `package_id`、`package_path` 和 `package_kind` 的 `nodes[]`（子域节点也会单独列出）。技能上传需要此索引来指定目标位置。

`subtree_for_upload` 发送 `GET /api/v2/packages/{package_id}/subtree-for-upload`，ID 使用相同的百分号编码方式。如果传入 `snapshot_version`（来自 `domain_index`），则将其加入查询参数；否则不带查询字符串。这是上传前读取子树放置位置的服务器端接口；响应原样返回。

请求示例：

```json
{"action":"subtree_for_upload","package_id":"pk_3","snapshot_version":"sv_2026_12_14"}
```

`package_id` 为空或页大小超出 1–200 时，会在发送请求前拒绝，并返回 `CLOUD_INVALID_ARGUMENT` 及说明范围的消息。选定包后，使用其 `package_id` 调用 `import_package_bundle`。

`package_id` 不能为空；无效参数会在发送请求前以 `CLOUD_INVALID_ARGUMENT` 拒绝。

请求示例：

```json
{"action":"domain_index"}
```

#### `import_skill` 与 `import_package_bundle`

两者都会下载 zip 并写入 `target_dir`：`import_skill` 发送 `GET /api/v2/skills/{cloud_skill_id}/bundle?audience=…`（上限 120 秒），`import_package_bundle` 发送 `GET /api/v2/packages/{cloud_package_id}/bundle?audience=…`（上限 180 秒）。`audience` 默认为 `requester_visible`，两个标识符都做百分号编码。未给出 `target_dir` 时，包落在索引数据库旁的 `imports/`（`RUSTSPACE_DB` 所在目录），该目录会被创建。

解压有上限，并拒绝任何可能落到 `target_dir` 之外的内容：绝对名称、`..` 组成、反斜杠、名称中的 `:` 和控制字符，以及符号链接条目。每个名称在写入第一个字节之前就检查，因此恶意包不会在磁盘上留下痕迹。限制：zip 64 MiB、2000 个文件、单文件 32 MiB、解压后总计 64 MiB；响应从第一个字节起最多读取 65 MiB。若服务器继续发送超限内容，流会以 `CLOUD_RESPONSE_TOO_LARGE` 中止（JSON 响应超限也使用此错误码），不会先缓冲完整响应。解压时会逐个流式处理文件，并根据 ZIP 中央目录检查 CRC-32 和解压后大小。校验和不匹配时返回 `CLOUD_BUNDLE_CRC`（包含文件名、预期值和实际值）；大小不匹配时返回 `CLOUD_BUNDLE_SIZE_MISMATCH`。尚未移植：本地类别分类器。

请求示例：

```json
{"action":"import_skill","cloud_skill_id":"cs_7f21","audience":"requester_visible","target_dir":"/data/skills/cloud"}
```

响应文本示例：

```json
{"status":"success","action":"import_skill","api_version":"v2","audience":"requester_visible","target_dir":"/data/skills/cloud","target_dir_defaulted":false,"bundle_bytes":1841,"file_count":2,"files":["SKILL.md","refs/rows.md"],"local_skills":[{"local_skill_id":"cs_7f21__imp_1f2e3d4c","cloud_skill_id":"cs_7f21","local_path":"/data/skills/cloud","sync_state":"clean","last_pulled_at":"2026-12-14T03:47:23Z"}],"next":"run `rustspace index` so the imported skills reach the search index","cloud_skill_id":"cs_7f21"}
```

包子树的响应格式相同，只是改用 `"action":"import_package_bundle"` 和 `"cloud_package_id"`；`local_skills` 会为每个导入的技能列出一条绑定：

```json
{"action":"import_package_bundle","cloud_package_id":"pk_3","target_dir":"/data/skills/cloud"}
```

拒绝时返回 `status: "error"` 且不可重试，代码说明原因：`CLOUD_BUNDLE_UNSAFE_PATH`、`CLOUD_BUNDLE_TOO_LARGE`、`CLOUD_BUNDLE_INVALID`、`CLOUD_BUNDLE_EMPTY`、`CLOUD_BUNDLE_CRC`、`CLOUD_BUNDLE_SIZE_MISMATCH`、`CLOUD_IMPORT_TARGET`、`CLOUD_IMPORT_WRITE`。服务器错误按通常形状报告，并带有 `status_code`。

#### 本地到云端的绑定存储

导入成功后会在 `local_skills` 中返回绑定记录：

```json
{"local_skill_id":"cs_a__imp_1f2e3d4c","cloud_skill_id":"cs_a","local_path":"/data/skills/cloud/skills/cs_a","sync_state":"clean","last_pulled_at":"2026-12-14T03:47:23Z"}
```

该表为原客户端的 `skill_cloud_bindings`，保存在旧版存储中（`RUSTSPACE_LEGACY_STORE`，默认为 `skillrouter.db`）。将其指向 `openspace.db`，即可与 Python 客户端共用文件和 schema，双方都能读取相同记录：

| 列 | 含义 |
|---|---|
| `local_skill_id` | 主键：`<目录名>__imp_<8 hex>`，首次导入时生成，后续导入保留。 |
| `cloud_skill_id` | 此本地目录来源的唯一云端技能 ID。 |
| `local_path` | 技能解压到的绝对目录路径。 |
| `package_id_at_pull`、`package_path_at_pull`、`package_snapshot_version_at_pull` | 拉取时的包元数据。 |
| `current_package_id`、`current_package_path` | 技能当前所属的包。 |
| `source_cloud_skill_id`、`manifest_hash`、`local_content_hash` | 上传来源信息。 |
| `sync_state` | `clean`、`dirty`、`conflict`、`uploaded` 或 `metadata_only`。 |
| `last_pulled_at`、`last_pushed_at` | ISO-8601 UTC（`…Z`）时间戳。 |

`import_skill` 或 `import_package_bundle` 成功后会写入记录：`sync_state='clean'`，`last_pulled_at` 为当前时间，`package_path_at_pull` 和 `current_package_path` 设置为导入该包时使用的 `cloud_package_id`。再次导入会按 `local_skill_id` upsert 更新记录，而非重复插入。bundle 响应未提供的信息（单独的包 ID、快照版本、哈希）会保持 `NULL`，不会推测补齐。

技能 bundle 作为单个技能绑定（其云端 ID 即请求中的 ID）。包 bundle 则按 `skills/` 下每个以云端技能 ID 命名的目录分别建立绑定，与原客户端读写的布局一致。不符合这两种结构的 bundle 不会建立绑定。

该表使 `fix` 和 `derive` 上传能够工作：通过它将 `parent_local_skill_ids` 解析为请求中的 `requested_parent_cloud_skill_ids`。缺少记录时仍返回 `CLOUD_PARENT_IDS_UNRESOLVED`，并列出 `missing_parent_local_skill_ids`；请先导入或上传父技能。唯一尚未移植的是任务轨迹工件上传（`POST /api/v2/telemetry/task-trace-artifacts`，multipart）。成功后写入 `.cloud_skill.json`/`.upload_meta.json` sidecar 文件和更新上传绑定状态也尚未实现。

### `cloud_telemetry`

此工具用于有意发送单个遥测事件。原客户端会自行发送遥测，且没有此工具，因此这是本构建新增的接口。

| 参数 | 类型 | 必需 | 默认值 | 说明 |
|---|---|---:|---|---|
| `event` | string | 是 | — | 可选值：`action-step-reported`、`task-reported`、`skill-use-reported`、`evolve-reported`、`usage-reported`。 |
| `payload` | object | 是 | — | 事件正文，原样转发。 |
| `task_id` | string 或 null | 否 | `null` | 仅当 payload 中没有 `task_id` 时才加入正文。 |
| `status` | string 或 null | 否 | `null` | 仅当 payload 中没有 `status` 时才加入正文。 |

请求示例：

```json
{"event":"usage-reported","payload":{"cloud_skill_id":"cs_7f21","usage_count":1,"status":"ok"},"task_id":"task_0123456789abcdef01234567"}
```

构造请求路径前会校验事件名称；其他值会在本地以 `CLOUD_INVALID_ARGUMENT` 拒绝，并列出允许值。`payload` 必须是对象；缺失或类型错误也会在本地拒绝。若正文缺少 `request_id` 或 `occurred_at`，会自动添加：ID 格式为 `rustspace:<event>:<sha256-prefix>`，相同报告重试时保持一致；时间为 RFC 3339 UTC。其余字段原样转发，服务器响应也原样返回。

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

工具会检查 `skill_dir` 中是否有名为 `SKILL.md` 的文件。缺少 `skill_dir` 时返回 `{"error":"skill_dir is required"}`；文件缺失时返回 `{"error":"SKILL.md not found in <dir>"}`。文件存在但未配置云端时，返回：

```json
{"error":"cloud is not configured: set RUSTSPACE_CLOUD_URL and RUSTSPACE_CLOUD_MODE=live (see docs/CONFIGURATION.md); the API key is optional and the address is yours to choose"}
```

已配置云端时，上传按固定顺序进行，并在第一道未通过的关卡停下：

1. **参数。** `visibility` 必须是 `public` 或 `private`（默认 `private`）；`origin` 必须是 `imported`、`captured`/`capture`、`derived`/`derive` 或 `fixed`/`fix`（默认 `imported`）。放置方式是 `cloud_package_id`，或者 `cloud_parent_package_id` 加 `cloud_new_package_segment`——绝不同时使用两种形式。非 `fix` 的 origin 必须有包放置。`imported` 和 `capture` 不得携带 `parent_local_skill_ids`。
2. **本地信任。** 技能目录必须在旧版存储（`RUSTSPACE_LEGACY_STORE`，默认为索引旁的 `skillrouter.db`）中有一条记录，其 `trust_state` 为 `trusted`，且 `path` 指向该目录（或其 `SKILL.md`）。目录中存在 `.skill_id` 边车文件时按它查找，否则按路径加 `is_active = 1` 查找。早于 `trust_state` 列的存储视为可信，这与原实现一致。拒绝：`SKILL_TRUST_UNKNOWN`、`SKILL_RECORD_PATH_MISMATCH`、`SKILL_NOT_TRUSTED`（带 `required_trust_state` 和 `actual_trust_state`）。
3. **密钥。** 每个文本文件（`SKILL.md` 与常见文本扩展名）都用与 crate 其余部分相同的两个检测器扫描：演进关卡的私钥与令牌前缀标记，以及脱敏器的模式集。命中时返回 `SKILL_UPLOAD_REDACTION_BLOCKED` 和文件列表——只有文件名，绝不含具体值。
4. **网络。** `POST /api/v2/skills/upload`，形式为 `multipart/form-data`（上限 180 秒）：`submitted_skill_id`、`origin_type`、`requested_visibility`，以及给出时的 `owner_agent_id`、`requested_package_id`、`requested_parent_package_id`、`requested_new_package_segment`、`snapshot_version_used`、`content_diff`，外加每个文件一个以其在技能目录内路径命名的 `files` 部分。`fix` 或 `derive` 类型会通过绑定存储将每个 `parent_local_skill_ids` 解析为云端 ID，并为每个父技能发送一个 `requested_parent_cloud_skill_ids` 部分；`derive` 至少需要一个父技能，`fix` 则必须且只能有一个。边车文件（`.skill_id`、`.cloud_skill.json`、`.upload_meta.json`）不发送，目录内的符号链接被跳过。目录上限为 64 MiB。

应答包含服务器返回的内容：`cloud_skill_id`、`package_id`、`package_path`、`manifest_hash`。

请求示例：

```json
{"skill_dir":"/skills/testing","visibility":"private","origin":"imported","cloud_package_id":"pk_3"}
```

响应文本示例：

```json
{"status":"success","action":"upload_skill","api_version":"v2","cloud_skill_id":"cs_9","package_id":"pk_3","package_path":"root/data/quality","manifest_hash":"mh_1","local_skill_id":"testing__imp_1a2b","requested_visibility":"private","file_count":3}
```

包含 `API_KEY=…` 或私钥块的目录会返回：

```json
{"status":"error","code":"SKILL_UPLOAD_REDACTION_BLOCKED","message":"skill upload blocked: secret-like content was found in skill files; remove or redact it before uploading","files":["SKILL.md"],"suggested_action":"remove_or_redact_skill_secrets_then_retry_upload_skill","retryable":false}
```

尚未移植：成功后写入 `.upload_meta.json` 和 `.cloud_skill.json` sidecar 文件，以及更新绑定记录的上传状态（`sync_state='uploaded'`）。服务器端放置位置读取可单独通过 `subtree_for_upload` 操作调用；上传本身不会调用它。若 `fix`/`derive` 上传所需的父技能不在绑定存储中，仍会以 `CLOUD_PARENT_IDS_UNRESOLVED` 停止，并列出 `missing_parent_local_skill_ids`。先导入父技能 bundle 即可建立绑定。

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
