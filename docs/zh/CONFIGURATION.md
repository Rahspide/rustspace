[English](../CONFIGURATION.md) | 简体中文 | [Русский](../ru/CONFIGURATION.md)

# 配置

RustSpace 在进程启动时读取环境变量。对于带 `RUSTSPACE_` 前缀的应用设置，旧名称 `SKILLROUTER_` 仍可作为备用项。两者同时设置时，优先使用 `RUSTSPACE_`。读取旧名称时，每个设置名称会输出一条弃用警告。

空白路径设置视为未设置。显式设置为空的 `RUSTSPACE_MCP_TOKEN` 会导致启动失败。下表区分默认值和未设置状态。

## MCP 监听器和身份验证

| `RUSTSPACE_*` 变量 | 备用名称 | 默认值 | 用途和行为 | 读取位置 |
|---|---|---|---|---|
| `RUSTSPACE_MCP_ADDR` | `SKILLROUTER_MCP_ADDR` | `127.0.0.1:8081` | 主 Streamable HTTP MCP 监听器的地址。 | `src/config.rs:129`；在 `src/mcp.rs:87-88` 绑定 |
| `RUSTSPACE_MCP_TOKEN` | `SKILLROUTER_MCP_TOKEN` | 未设置 | 非空值会在 `/mcp` 启用 Bearer 身份验证；未设置则禁用身份验证并在启动时警告；显式空值会中止启动。 | `src/mcp.rs:69-74` |
| `RUSTSPACE_MCP_INTERNAL_ADDR` | `SKILLROUTER_MCP_INTERNAL_ADDR` | 未设置 | 可选的第二个 MCP 监听器，不启用 Bearer 身份验证。 | `src/mcp.rs:87-96` |
| `RUSTSPACE_MCP_ALLOWED_HOSTS` | `SKILLROUTER_MCP_ALLOWED_HOSTS` | 无额外主机 | 以逗号分隔的 Host 标头允许列表附加项；服务器默认包含 `localhost`、`127.0.0.1` 和 `::1`。 | `src/mcp.rs:75-85` |

MCP 令牌保护主 `/mcp` 路由。内部监听器不会接收令牌，因此只能绑定到受信任的接口。服务也提供 `/healthz`；令牌中间件应用于 `/mcp`，不应用于健康检查路由。Host 允许列表独立于 Bearer 身份验证，不能用于验证客户端身份。

默认监听器使用回环地址。Compose 在容器内绑定到 `0.0.0.0`，并仅在回环地址发布主机端口 `8081` 和 `7788`。远程客户端需要受保护的网络通道和 TLS 终止。不要通过不受信任的明文 HTTP 发送 Bearer 令牌。

## 云端配置

| `RUSTSPACE_*` 变量 | 备用名称 | 默认值 | 用途和行为 | 读取位置 |
|---|---|---|---|---|
| `RUSTSPACE_CLOUD_URL` | `SKILLROUTER_CLOUD_URL` | 未设置 | 用户指定的云端 API 基地址；会追加 `/api/v2` 并去掉末尾斜杠。不假定任何地址，因此缺少它时 `live` 视为未配置。`http://` 或 `https://` 均可：TLS 证书按编译进二进制的根证书库校验。非机密。 | `src/config.rs:219-223`；`src/cloud.rs:61-70` |
| `RUSTSPACE_CLOUD_API_KEY` | `SKILLROUTER_CLOUD_API_KEY` | 未设置 | 可选凭据，放在 `X-API-Key` 中发送；未设置时请求完全不带授权头，因为自建服务器可能不需要。只报告是否设置；值不会写入日志，也不会出现在响应中。 | `src/config.rs:224`；`src/cloud.rs:88-104` |
| `RUSTSPACE_CLOUD_AGENT_NAME` | `SKILLROUTER_CLOUD_AGENT_NAME` | `rustspace-local-agent` | 云端工具报告的智能体名称。 | `src/config.rs:225-226` |
| `RUSTSPACE_CLOUD_MODE` | `SKILLROUTER_CLOUD_MODE` | `off` | `off` 或 `live`，去除空白后不区分大小写。其他值保持 `off` 并记录一条警告。只有 `live` 且设置了地址时才发送请求。 | `src/config.rs:69-90`；`src/mcp.rs:836-838` |
| `RUSTSPACE_CLOUD_TELEMETRY` | `SKILLROUTER_CLOUD_TELEMETRY` | `off` | 仅精确值 `on`（去除空白后不区分大小写）会在 `report_task_result` 后发送 `task-reported`，并在 `evolve --apply` 后发送 `evolve-reported`。其他值保持 `off` 并记录一条警告。需要 `RUSTSPACE_CLOUD_MODE=live` 和 `RUSTSPACE_CLOUD_URL`；任一缺失时均不发送。正文包含 `status`、（任务存在时的）`task_id`、`request_id`、`occurred_at` 和原客户端的脱敏默认值；不会发送摘要、详情或任何技能文本。发送失败只记入 debug 日志，不影响工具响应。 | `src/config.rs:152-176`；`src/cloud.rs:692-703`；`src/mcp.rs:565-579`；`src/main.rs:359-372` |

这些设置描述你自己运行或选择的云端服务器；它们本身不会连接任何服务，构建中也没有内置地址。协议与 OpenSpace cloud API 兼容：原项目的服务只是协议来源，不是访问目标。聊天与嵌入同样由你掌握——模型用 `RUSTSPACE_LLM_*`，向量用 `EMBEDDING_*`，与本节无关。

共移植二十项云端操作：密钥校验（`cloud_auth_flow` 的 `verify_agent_key`，`GET /api/v2/smoke`）、包召回与拉取（`recall`、`pull_projection`）、包树浏览（`package_root`、`package_children`、`domain_index`、`subtree_for_upload`）、技能搜索与详情（`search_skills`、`fetch_skill_detail`）、bundle 导入（`import_skill`、`import_package_bundle`）、技能上传（`upload_skill`）、遥测事件发送（`cloud_telemetry`），以及账户与智能体密钥操作（`register_user`、`login_user`、`bootstrap_agent_key`、`list_agents`、`create_agent`、`rotate_agent_key`、`auth_me`）。`subtree_for_upload` 调用 `GET /api/v2/packages/{id}/subtree-for-upload?snapshot_version=`。`cloud_telemetry` 接受事件、`payload` 和可选的 `task_id`/`status`；若缺少 `request_id` 和 `occurred_at`，会自动补上。只有设置 `RUSTSPACE_CLOUD_TELEMETRY=on` 才会在 `report_task_result` 后自动发送 `task-reported`，并在 `evolve --apply` 后发送 `evolve-reported`；发送失败不会影响主要响应。唯一尚未移植的是任务轨迹工件上传（`POST /api/v2/telemetry/task-trace-artifacts`）。本地绑定存储也已移植；`status` 操作会报告模式和缺少的设置。

绑定存储使用原客户端的 `skill_cloud_bindings` 表，保存在旧版存储中（`RUSTSPACE_LEGACY_STORE`，默认为 `skillrouter.db`）。将其指向 `openspace.db`，即可与 Python 客户端共用数据库文件和表。导入会写入绑定；`fix`/`derive` 上传会通过绑定解析 `parent_local_skill_ids`。如果找不到对应记录，上传仍会以 `CLOUD_PARENT_IDS_UNRESOLVED` 结束。首次写入时会通过 `CREATE TABLE IF NOT EXISTS` 创建该表，不改动现有存储中的其他内容。详情请参阅 [MCP 工具文档](MCP_TOOLS.md#local-to-cloud-mapping-store)。

地址可以是 `http://` 或 `https://`：会追加 `/api/v2` 用于读取和登录端点，`/api/v1` 用于智能体调用。使用 `https://` 时，客户端按主机名（或 IP 字面量）发送 SNI，按 `webpki-roots` 校验证书链——这是编译进二进制的 Mozilla 根证书集合，运行时不会读取系统证书库——校验不通过时以 `CLOUD_UNAVAILABLE` 停止并说明 TLS 失败原因。聊天（`RUSTSPACE_LLM_URL`）和嵌入（`EMBEDDING_BASE_URL`）端点共用同一客户端，因此同样支持 `https://`。云端响应从首字节起最多读取 65 MiB；超过限制时返回 `CLOUD_RESPONSE_TOO_LARGE`，不会先缓冲完整响应。`mode` 为 `off` 或没有地址时，任何云端操作都会返回 `cloud is not configured: set RUSTSPACE_CLOUD_URL and RUSTSPACE_CLOUD_MODE=live (see docs/CONFIGURATION.md); the API key is optional and the address is yours to choose`（只列出真正缺少的设置）并且不发送请求。401 或 403 会中性报告为服务器拒绝了请求。密钥只通过 `X-API-Key` 头传递，未设置时完全不发送，也从不写入日志或响应。`cloud_browse_skills` 中的 `local_taxonomy` 和 `local_placement` 保持本地，不需要云端设置。

## 仪表板访问控制

| `RUSTSPACE_*` 变量 | 备用名称 | 默认值 | 用途和行为 | 读取位置 |
|---|---|---|---|---|
| `RUSTSPACE_DASHBOARD_ADDR` | `SKILLROUTER_DASHBOARD_ADDR` | `127.0.0.1:7788` | 仪表板、静态前端和 `/api/v1` 路由的绑定地址。 | `src/config.rs:130`；在 `src/main.rs:145-147,169-171` 绑定 |
| `RUSTSPACE_DASHBOARD_AUTH` | `SKILLROUTER_DASHBOARD_AUTH` | 未设置 | 可选 HTTP Basic 凭据，格式为 `user:password`。未设置表示仪表板无需身份验证；格式错误的凭据会默认拒绝访问。 | `src/dashboard.rs:177-196` |
| `RUSTSPACE_DASHBOARD_DIST` | `SKILLROUTER_DASHBOARD_DIST` | 未设置 | 包含已构建前端资源的目录；仅当目录存在时使用。 | `src/config.rs:131`；由 `src/dashboard.rs:115-125` 提供 |

仪表板 Basic 身份验证适用于仪表板路由和 API 路由，但 `/api/v1/health` 除外。该例外允许健康检查，不会保护其他端点。未启用身份验证的监听器应保留在受信任的接口上。

## 模型和向量嵌入

| 变量 | 旧名称 | 默认值 | 用途和行为 | 读取位置 |
|---|---|---|---|---|
| `RUSTSPACE_LLM_URL` | `SKILLROUTER_LLM_URL` | 空 | 兼容 OpenAI 的聊天补全端点的基础 URL。客户端会追加 `/chat/completions`。 | `src/config.rs:135-138`；由 `src/llm.rs:37-65` 使用 |
| `RUSTSPACE_LLM_PROTOCOL` | `SKILLROUTER_LLM_PROTOCOL` | `openai` | `RUSTSPACE_LLM_URL` 使用的协议格式：`openai` 或 `anthropic`。去除空白后不区分大小写；空值和未知值均使用 `openai`，未知值会记录警告。 | `src/config.rs:99-155,271`；`src/llm.rs:64-105` |
| `RUSTSPACE_LLM_MODEL` | `SKILLROUTER_LLM_MODEL` | 空 | 在补全请求中发送的聊天模型名称。 | `src/config.rs:139`；`src/llm.rs:39-46` |
| `RUSTSPACE_LLM_KEY` | `SKILLROUTER_LLM_KEY` | 空 | 聊天密钥：`openai` 使用 `Authorization: Bearer`，`anthropic` 使用 `x-api-key`。空值视为未设置。 | `src/config.rs:270`；`src/llm.rs:64-105` |
| `EMBEDDING_BASE_URL` | 无 | 空 | 兼容 OpenAI 的向量嵌入端点基础 URL；末尾斜杠会被移除。 | `src/config.rs:146-149`；`src/index.rs` |
| `EMBEDDING_MODEL` | 无 | 空 | 向量嵌入模型名称。 | `src/config.rs:150`；`src/index.rs` |
| `EMBEDDING_API_KEY` | 无 | 空 | 向量嵌入请求的 Bearer 凭据。 | `src/config.rs:151`；`src/index.rs` |

当 `RUSTSPACE_LLM_PROTOCOL=anthropic` 时，使用 Anthropic 自有协议：向 `{url}/messages` 发送 `POST` 请求，并携带 `x-api-key` 和 `anthropic-version: 2023-06-01` 标头。Anthropic 没有兼容 OpenAI 的 `/chat/completions` 端点。对于所有兼容 OpenAI 的端点，请保留默认值 `openai`。

`EMBEDDING_*` 名称没有前缀。聊天设置用于任务执行、`fix_skill` 和演进内容编写。向量嵌入设置用于索引期间生成向量和进行语义搜索。未设置聊天 URL 时，需要聊天的模型操作会返回配置错误。未配置向量嵌入端点时，索引仍会维护词法数据，但无法通过该端点创建向量。

请勿将模型凭据纳入源代码管理。若要在不把聊天密钥放入命令行的情况下交给安装程序，可先设置环境变量：`RUSTSPACE_LLM_KEY=... ./scripts/install.sh --llm-provider openai --llm-model <名称>`。未指定 `--llm-key` 时，安装程序会读取 `RUSTSPACE_LLM_KEY`，以 `600` 权限写入 `.env`，且不会输出密钥。`--llm-key` 仍可使用，并且优先级高于环境变量；但命令行参数会暴露在 `ps` 和 shell 历史记录中。聊天客户端会将密钥放入 `Authorization: Bearer` 标头；使用 `anthropic` 协议时则放入 `x-api-key`。请选择受信任的端点，因为请求会向配置的端点发送任务或技能内容。

## 数据路径和技能根目录

| `RUSTSPACE_*` 变量 | 备用名称 | 默认值 | 用途和行为 | 读取位置 |
|---|---|---|---|---|
| `RUSTSPACE_DIRS` | `SKILLROUTER_DIRS` | `$HOME/.agents/skills,$HOME/.claude/skills,$HOME/.local/optional-skills` | 以逗号分隔的技能根目录，扫描其中的 `SKILL.md`。显式设置为空时不使用任何根目录。 | `src/config.rs:96-110` |
| `RUSTSPACE_DB` | `SKILLROUTER_DB` | `$XDG_DATA_HOME/rustspace/index.db` | RustSpace 搜索索引数据库。 | `src/config.rs:145`；由 `src/index.rs:61-65` 打开 |
| `RUSTSPACE_LEGACY_STORE` | `SKILLROUTER_LEGACY_STORE` | `$XDG_DATA_HOME/rustspace/skillrouter.db` | 与 OpenSpace 兼容的注册表、轨迹和云端绑定存储。将其指向 `openspace.db`，即可与 Python 客户端共用存储及 `skill_cloud_bindings` 表。 | `src/config.rs:121-122` |
| `RUSTSPACE_EVOLUTION_EVIDENCE_DB_PATH` | `SKILLROUTER_EVOLUTION_EVIDENCE_DB_PATH` | 旧版存储旁的 `evidence.db` | 证据和演进数据库路径。 | `src/config.rs:125-132`；`src/dashboard.rs:280-287` |
| `RUSTSPACE_EVOLUTION_STORAGE_ROOT` | `SKILLROUTER_EVOLUTION_STORAGE_ROOT` | 旧版存储旁的 `evolution` | 基础目录；显式指定根目录时，RustSpace 会追加 `.openspace/evolution`。 | `src/config.rs:133-141` |
| `RUSTSPACE_WORKFLOW_ROOTS` | `SKILLROUTER_WORKFLOW_ROOTS` | 与记录器写入的根目录相同：`RUSTSPACE_RECORDINGS_DIR`，否则为旧版存储旁的 `recordings` | 以逗号分隔的根目录，用于在仪表板视图中发现工作流记录。显式设置的值会完全替换默认根目录。 | `src/dashboard.rs:306-317` |
| `RUSTSPACE_RECORDINGS_DIR` | `SKILLROUTER_RECORDINGS_DIR` | 旧版存储旁的 `recordings` | 任务记录输出目录。 | `src/recording.rs:11-24` |
| `RUSTSPACE_EVOLUTION_ALLOWED_READ_ROOTS` | `SKILLROUTER_EVOLUTION_ALLOWED_READ_ROOTS` | 未设置 | 以冒号分隔的额外根目录，允许用于预览证据。 | `src/dashboard.rs:3163` |
| `HOME` | 无 | 未设置时为 `.` | 默认技能根目录和数据路径的备用值。 | `src/config.rs:102-106,112-116` |
| `XDG_DATA_HOME` | 无 | `$HOME/.local/share` | 默认数据库路径的基础目录。 | `src/config.rs:112-118` |

`RUSTSPACE_DB` 与旧版存储分开，因为两个数据库的架构和写入方不同。配置解析不会创建数据目录；运行 `index` 时会创建索引数据库的父目录。Compose 服务会在 `/data` 挂载持久化存储，并在此处覆盖数据库路径。

RustSpace 会去除逗号分隔根目录两侧的空格，并丢弃空项。若 `RUSTSPACE_DIRS` 设置为空字符串，则不会回退到默认根目录。`HOME` 和 `XDG_DATA_HOME` 是标准环境变量，不是带前缀的应用设置。

## 搜索排序

| `RUSTSPACE_*` 变量 | 备用名称 | 默认值 | 用途和行为 | 读取位置 |
|---|---|---|---|---|
| `RUSTSPACE_W_LEX` | `SKILLROUTER_W_LEX` | `0.1` | 混合搜索使用的词法贡献权重。接受 `0` 到 `1` 之间的有限值；无效值会警告并回退到 `0.1`。 | `src/search.rs:28-52` |

RustSpace 只读取一次词法权重，并在进程中缓存。更改该值后需重启进程才能生效。此设置控制词法贡献；代码没有为每个排序项分别提供环境变量。

## 指标和分析重试

| `RUSTSPACE_*` 变量 | 备用名称 | 默认值 | 用途和行为 | 读取位置 |
|---|---|---|---|---|
| `RUSTSPACE_PIDFILE` | `SKILLROUTER_PIDFILE` | 未设置 | PID 文件路径或数字 PID，用于将另一个进程的 RSS 纳入指标。 | `src/metrics.rs:103-108,237-244` |
| `RUSTSPACE_METRICS_LOG_MAX_BYTES` | `SKILLROUTER_METRICS_LOG_MAX_BYTES` | `1048576` 字节 | `metrics --out` 写入快照时，触发日志轮转的大小阈值。 | `src/metrics.rs:266-278` |
| `RUSTSPACE_METRICS_LOG_KEEP` | `SKILLROUTER_METRICS_LOG_KEEP` | `10` 个轮转文件 | 保留的轮转指标文件数量；轮转至少保留一个文件。 | `src/metrics.rs:266-278,317-340` |
| `RUSTSPACE_ANALYZE_RETRY_MINUTES` | `SKILLROUTER_ANALYZE_RETRY_MINUTES` | `30` 分钟 | `evolve --drain` 重试失败或过期分析时使用的时间阈值。 | `src/analysis.rs:340-343` |
| `RUSTSPACE_ANALYZE_RETRY_LIMIT` | `SKILLROUTER_ANALYZE_RETRY_LIMIT` | `10` 条 | 单次重试可交给模型的行数，受 drain 的 `--limit` 限制；连续三次失败后该轮也会停止。 | `src/analysis.rs:50,346-353` |
| `RUSTSPACE_SESSION_ID` | `SKILLROUTER_SESSION_ID` | `local` | 演进证据接收幂等性的会话范围。 | `src/evolution.rs:82-85` |
| `RUSTSPACE_EVOLUTION_SEMANTIC` | `SKILLROUTER_EVOLUTION_SEMANTIC` | `false` | 启用演进内容编写的可选语义审核路径。 | `src/evolution_authoring.rs:92-95` |
| `RUSTSPACE_EVOLUTION_BEHAVIOR_EVAL` | `SKILLROUTER_EVOLUTION_BEHAVIOR_EVAL` | `false` | 启用演进内容编写的行为评估路径。 | `src/evolution_authoring.rs:96-99` |
| `RUST_LOG` | 无 | `info` | CLI 进程使用的追踪过滤器。 | `src/main.rs:34-39` |

`metrics` 命令会输出 Prometheus 文本块。`--statsd HOST:PORT` 通过 UDP 发送快照；`--out PATH` 会追加带时间戳的文本块，并按日志限制设置轮转文件。指标包括活动文档和向量嵌入数量、索引数据库大小、搜索耗时百分位、进程 RSS 以及数据库可读性。

`evolve --drain` 会使用配置的分钟窗口重试过期分析。演进开关默认禁用，并将 `1`、`true` 和 `yes` 视为真。其他值会使相应功能保持禁用。

## 旧名称和优先级

对于应用设置，可定义 `RUSTSPACE_<NAME>` 或对应的 `SKILLROUTER_<NAME>`。两者同时存在时，RustSpace 读取 `RUSTSPACE_` 的值。仅存在旧名称时，RustSpace 会读取该值，并针对该设置输出一次弃用警告。

无前缀输入包括 `EMBEDDING_BASE_URL`、`EMBEDDING_MODEL`、`EMBEDDING_API_KEY`、`HOME`、`XDG_DATA_HOME` 和 `RUST_LOG`。这些变量没有带前缀的旧名称别名。源代码测试中的 `UNIT_*` 名称是测试样例，不是运行时设置。

## 本地环境示例

此示例配置本地路径、回环监听器和端点凭据。请将端点值替换为环境中可用的服务。

```dotenv
RUSTSPACE_DIRS=./skills
RUSTSPACE_DB=./data/index.db
RUSTSPACE_LEGACY_STORE=./data/skillrouter.db
RUSTSPACE_MCP_ADDR=127.0.0.1:8081
RUSTSPACE_MCP_TOKEN=replace-with-a-private-token
RUSTSPACE_DASHBOARD_ADDR=127.0.0.1:7788
RUSTSPACE_LLM_URL=https://model.example/v1
RUSTSPACE_LLM_MODEL=model-name
RUSTSPACE_LLM_KEY=replace-with-a-private-key
EMBEDDING_BASE_URL=https://embedding.example/v1
EMBEDDING_MODEL=embedding-model
EMBEDDING_API_KEY=replace-with-a-private-key
```

请将凭据保存在已从版本控制中排除的环境文件或密钥管理器中。请为所选接口配置身份验证和网络控制。

## 启动和优先级详情

命令会在分派子命令前读取配置。`RUST_LOG` 用于配置追踪订阅器；无效的追踪过滤器会回退到 `info`。服务命令会尽力初始化旧版存储和证据架构；写入演进数据的命令则要求存储成功初始化。

`RUSTSPACE_` 和 `SKILLROUTER_` 的优先级规则适用于通过 `config::env_var` 读取的名称。`EMBEDDING_BASE_URL`、`EMBEDDING_MODEL`、`EMBEDDING_API_KEY`、`HOME`、`XDG_DATA_HOME` 和 `RUST_LOG` 直接读取，没有备用别名。仅在测试中使用的变量不属于本配置参考。

路径覆盖值会去除首尾空格，空白值会被忽略。逗号分隔列表中的每一项都会去除首尾空格，空项会被丢弃。主机允许列表使用逗号；证据预览根目录使用冒号。请遵循各设置所示的分隔符，不要照搬其他设置的分隔符。

## 容器配置

仓库中的 Compose 服务会覆盖容器内的监听器和数据路径。它设置 `RUSTSPACE_DIRS=/skills`、`RUSTSPACE_DB=/data/index.db`、`RUSTSPACE_LEGACY_STORE=/data/skillrouter.db` 和 `RUSTSPACE_EVOLUTION_EVIDENCE_DB_PATH=/data/evidence.db`。服务会在 `/data` 挂载持久化卷，并在 `/skills` 以只读方式挂载主机技能目录。

Compose 在容器内设置 `RUSTSPACE_MCP_ADDR=0.0.0.0:8081` 和 `RUSTSPACE_DASHBOARD_ADDR=0.0.0.0:7788`。主机端口发布配置仍为 `127.0.0.1:8081:8081` 和 `127.0.0.1:7788:7788`。这些设置描述不同的网络层：容器在其网络接口上监听，而主机仅在回环地址公开已发布端口。

Compose 会从主机变量获取模型 URL 和模型名称，缺少时传入空字符串。其显式环境变量列表不包含向量嵌入凭据。请通过可选的本地 `.env` 文件或其他环境机制添加所需值，并确保该文件不纳入版本控制。

## 路径默认值说明

`XDG_DATA_HOME` 默认为 `$HOME/.local/share`；若 `HOME` 也未设置，代码会使用 `.` 作为主目录备用值。三个标准技能根目录由该主目录与 `.agents/skills`、`.claude/skills` 和 `.local/optional-skills` 拼接而成。

旧版数据库默认位于数据主目录下的 `rustspace/skillrouter.db`。除非显式覆盖，证据数据库为旧版数据库旁的 `evidence.db`。除非显式覆盖，演进目录为该数据库旁的 `evolution`。若显式设置 `RUSTSPACE_EVOLUTION_STORAGE_ROOT`，RustSpace 会将 `.openspace/evolution` 追加到该基础路径。

索引数据库默认位于数据主目录下的 `rustspace/index.db`，与旧版数据库相互独立。迁移数据时请明确设置两个路径；更改索引路径不会迁移现有数据库文件。

## 搜索和向量嵌入运行方式

索引会扫描已配置根目录中的技能文件，并维护词法表。索引器可以复用缓存的向量；索引统计中的 `embedded_cached` 表示该数量。生成新向量需要配置向量嵌入端点和模型。索引实现会将技能内容提交到配置的端点，因此请为这些数据选择合适的端点。

存在向量时，混合搜索可以利用词法和语义信号。`RUSTSPACE_W_LEX` 控制词法贡献，且只接受 `0` 到 `1`（包含两端）之间的有限数值。无效文本或超出范围的值会产生警告，并使用默认值。词法权重缓存在进程级单元中，因此进程启动后更改该值不会影响正在运行的进程。

## 指标输出选项

`RUSTSPACE_PIDFILE` 接受包含进程 ID 的文件路径，也接受数字进程 ID。若可用，RustSpace 会从 Linux 进程状态文件读取所选进程的常驻集大小；若可用，也会报告自身 RSS。

仅当通过 `--out` 提供指标输出路径时，`RUSTSPACE_METRICS_LOG_MAX_BYTES` 和 `RUSTSPACE_METRICS_LOG_KEEP` 才控制文件轮转。无效数值会产生警告并回退到默认值。轮转保留的编号备份文件不超过配置数量；代码会将保留数量至少按一个处理。

指标快照以只读方式读取索引数据库。数据库成功打开时，`rustspace_up` 报告为 `1`；无法读取时报告为 `0`。搜索耗时百分位使用索引数据库目录下 `metrics.jsonl` 中最近的 50 条计时记录；没有计时数据时，百分位均为零。

## 分析和演进开关

`RUSTSPACE_ANALYZE_RETRY_MINUTES` 接受正整数。缺失、无效或非正值会使用编译时设定的 30 分钟重试窗口。`RUSTSPACE_ANALYZE_RETRY_LIMIT` 接受正整数，默认值为 10。命令 `evolve --drain` 会在清空待处理演进工作前重试过期分析条目。

`RUSTSPACE_EVOLUTION_SEMANTIC` 和 `RUSTSPACE_EVOLUTION_BEHAVIOR_EVAL` 是可选开关。解析器会在去除空格后识别区分大小写的字符串 `1`、`true` 和 `yes`。缺少值或其他所有字符串都会解析为 false。这些设置用于选择演进内容编写路径，本身不会运行演进命令。

`RUSTSPACE_SESSION_ID` 默认为 `local`，用于限定证据接收的幂等性范围。若不同会话需要不同的接收范围，请使用不同值。该值在演进接收期间读取，不会改变搜索索引的身份。
