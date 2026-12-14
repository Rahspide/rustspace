[English](../ARCHITECTURE.md) | 简体中文 | [Русский](../ru/ARCHITECTURE.md)

# 架构

RustSpace 是一项 Rust 服务，包含三个相互独立的 SQLite 存储、一个索引器、MCP 和仪表板 HTTP 接口，以及一个可选的模型端点。

## 模块图

| 模块 | 职责 |
|---|---|
| `main` | CLI 模式、存储初始化、监听器启动。 |
| `config` | 环境配置和旧名称回退。 |
| `index` | 扫描技能根目录；维护 FTS5 行、向量，并为旧版存储补齐缺失记录。 |
| `search` | 结合词法、向量和名称精确度进行排序。 |
| `store`、`schema` | SQLite 访问，以及注册表/证据架构配置。 |
| `model` | 共享响应模型。 |
| `skills` | 任务执行、技能查找和经过验证的修复操作。 |
| `trajectory`、`recording` | 任务生命周期和工作流记录。 |
| `llm`、`analysis` | 模型请求和任务结果分析。 |
| `evolution`、`evolution_triage`、`evolution_authoring` | 接收、证据策略、候选编写、验证、暂存和显式应用。 |
| `mcp` | 可流式传输的 HTTP MCP 端点和工具分派。 |
| `dashboard` | 仪表板 API、静态文件、搜索页、工作流/证据视图。 |
| `metrics` | Prometheus 文本和可选的 StatsD 输出。 |
| `dashboard_search.html` | 轻量仪表板搜索页的源文件。 |

## 存储与索引

`index.db` 包含 `docs`、`docs_fts`、`docs_body_fts`、`embeddings` 和索引元数据。索引过程读取实际技能文件、更新这些表，然后在旧版存储中补齐缺失的 `skill_records`，以便新仪表板显示已索引的技能。它不会替换现有注册表行。

旧版 `skillrouter.db` 包含兼容 OpenSpace 的注册表及相关任务/分析数据。`evidence.db` 存储演进任务、证据包、候选项、决策、验证和操作。`schema/store.sql` 和 `schema/evidence.sql` 定义这些存储；`index` 会配置自己的表。`init` 是幂等的架构配置操作，不是迁移框架。要一致地备份这三个存储、技能根目录和演进暂存数据。

## 数据流

搜索请求通过仪表板搜索路由或 MCP 工具进入。两者都会针对 `index.db` 调用共享搜索实现；该实现会读取处于活动/启用状态的文档和可选向量。搜索会返回名称、描述、ID 和评分，不会修改技能文件。`execute_task` 会选择符合准入条件的结果，在旧版存储中记录上下文并将其返回给调用方。之后，`report_task_result` 会先持久化结果，再启动分析。

分析建议进入演进接收流程，在 `evidence.db` 中生成关联证据的任务/候选项。分诊和编写会基于这些证据开展；已验证的输出会一直保留在暂存区，直到显式应用。应用会更改配置根目录下的文件并记录操作，但不会更新搜索索引；之后应运行索引。

## 故障与并发

MCP 请求处理器中的同步 SQLite 和模型工作会在需要时使用阻塞工作器，从而让异步请求工作器保持可用。SQLite 连接使用有界忙碌超时；索引使用 WAL。HTTP 模型请求设置了有界超时。查询向量嵌入失败时会回退到词法排序。缺少向量的文档仍可作为词法候选项；没有匹配项且无向量的文档会被排除。

任务报告会在分析前持久化，因此分析失败后可以重试。过期分析的重试是显式操作，或属于 evolve drain 流程的一部分。启动时的索引存储配置采用尽力而为方式；初始化和演进命令会报告操作失败。索引写入、旧版记录补齐和证据写入分别针对不同数据库，并不构成跨数据库原子事务。发生部分失败时，应分别检查各个存储。

## HTTP 接口

MCP 监听器提供 `/mcp` 和 `/healthz`。仪表板提供 `/search`、`/api/v1/*`，以及由 `RUSTSPACE_DASHBOARD_DIST` 配置的可选前端发行版。仪表板和 MCP 监听器使用独立的地址和身份验证设置。仪表板健康检查和 MCP 健康检查端点可公开访问；应按配置保护其他暴露的路由。云兼容工具只访问 `RUSTSPACE_CLOUD_URL` 中设置的端点，可通过 HTTP 或 HTTPS 执行二十项操作：账户与智能体密钥调用、密钥校验、包召回与包树浏览（含上传位置子树）、技能搜索与详情查询、bundle 导入、技能上传及发送遥测事件。任务轨迹工件上传（`POST /api/v2/telemetry/task-trace-artifacts`）尚未移植。只有设置 `RUSTSPACE_CLOUD_TELEMETRY=on` 才会自动发送遥测；TLS 按编译进二进制的根证书进行校验。云端地址不内置；聊天和向量嵌入使用 `RUSTSPACE_LLM_*` 与 `EMBEDDING_*`。演进编写绝不会自动应用；显式应用会检查暂存内容和基准哈希。另见[故障排除](TROUBLESHOOTING.md)。
