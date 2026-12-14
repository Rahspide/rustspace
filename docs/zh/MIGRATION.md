[English](../MIGRATION.md) | 简体中文 | [Русский](../ru/MIGRATION.md)

# 从 Python OpenSpace 迁移

RustSpace 是 OpenSpace 的 Rust 实现。原项目由 Data Intelligence Lab@HKU 开发，采用 MIT 许可证；请参阅仓库中的 `NOTICE` 和 `LICENSE`。

## 保留的行为

RustSpace 保留了本地技能索引和混合搜索、MCP 工具接口、仪表板 API 和视图、任务轨迹、结果分析、有证据支持的演进，以及对现有 `skillrouter.db` 注册表的兼容访问。部分路径会读写旧版存储；它不是 Rust 搜索索引。索引默认使用独立的 `index.db`，避免不同写入程序争用同一数据库。

## 未移植的功能

云端设置可用：十八项操作针对用户通过 `RUSTSPACE_CLOUD_URL` 指定的地址工作——地址不内置，API 密钥可选，客户端支持 `http://` 和 `https://`，并按编译进二进制的 Mozilla 根证书校验 TLS 证书。已移植账户和智能体密钥操作（`register_user`、`login_user`、`bootstrap_agent_key`、`list_agents`、`create_agent`、`rotate_agent_key`、`auth_me`）、密钥校验、包召回与拉取、包树浏览、技能搜索、技能详情、bundle 导入和技能上传。本地绑定存储也已移植：导入会将 `skill_cloud_bindings` 记录写入旧版存储。Python 客户端在 `PROJECT_ROOT/.openspace/openspace.db` 中使用相同的表和 schema；将该文件设为 `RUSTSPACE_LEGACY_STORE`，两个客户端即可共享绑定。有绑定时，`fix`/`derive` 上传可解析父技能并发送 `requested_parent_cloud_skill_ids`；没有绑定时仍会以 `CLOUD_PARENT_IDS_UNRESOLVED` 停止。尚未移植：遥测、服务器端上传位置查询（`subtree-for-upload`）、账户流程编排（注册或复用账户、将密钥保存到凭据文件、bootstrap 后校验）、`skill_local_classifications` 和 `package_cache` 表，以及 `.cloud_skill.json`/`.upload_meta.json` sidecar 文件。本地分类/放置操作及其更丰富的云端流程也尚未完整实现。RustSpace 没有提供 Python TUI、Python API 或原始基准测试套件的对应实现。本仓库中的一致性测试框架是独立的比较工具，不是完整基准测试套件的移植版。

## 配置名称

重命名的设置采用 `RUSTSPACE_<suffix>` 替代 `SKILLROUTER_<suffix>`。如果未设置新名称，旧名称仍会作为回退并发出弃用警告；新名称优先级更高。例如：`SKILLROUTER_DIRS` → `RUSTSPACE_DIRS`、`SKILLROUTER_DB` → `RUSTSPACE_DB`，以及 `SKILLROUTER_MCP_TOKEN` → `RUSTSPACE_MCP_TOKEN`。向量嵌入设置仍为 `EMBEDDING_BASE_URL`、`EMBEDDING_MODEL` 和 `EMBEDDING_API_KEY`；`HOME`、`XDG_DATA_HOME` 和 `RUST_LOG` 也仍是未更改的系统输入。

## 数据和行为差异

旧版存储默认路径为 `$XDG_DATA_HOME/rustspace/skillrouter.db`；将 `RUSTSPACE_LEGACY_STORE` 设为现有 Python 存储路径，以保留注册表和轨迹访问。从重命名之前的版本升级时，如果 `rustspace` 数据目录尚不存在而 `skillrouter` 存在，RustSpace 会继续使用旧目录；若要迁移数据，请显式设置 `RUSTSPACE_*` 路径。Rust 搜索索引默认单独存放在 `$XDG_DATA_HOME/rustspace/index.db`；运行 `rustspace index`，根据已配置的技能根目录构建索引。演进证据默认存放在旧版存储旁的 `evidence.db` 中。

RustSpace 在索引时会跳过符号链接；技能更改后必须显式重新索引；搜索结果数量有上限；演进更改会先暂存，等待显式应用。云端调用只会发往 `RUSTSPACE_CLOUD_URL` 指定的地址，且仅在 `RUSTSPACE_CLOUD_MODE=live` 时进行。迁移前应审核监听器的身份验证和绑定默认值；未设置 MCP 令牌时，MCP 不受身份验证保护。

## 设置名称对照表

配置加载器会先检查 `RUSTSPACE_<suffix>`，仅在新名称缺失时才读取旧的 `SKILLROUTER_<suffix>` 名称。读取旧名称时会发出弃用警告。下表列出 RustSpace 中具有对应前缀名称的设置；向量嵌入和标准进程环境名称保持不变。

| 旧名称 | 新名称 | 用途 |
|---|---|---|
| `SKILLROUTER_DIRS` | `RUSTSPACE_DIRS` | 技能根目录列表 |
| `SKILLROUTER_DB` | `RUSTSPACE_DB` | 搜索索引路径 |
| `SKILLROUTER_LEGACY_STORE` | `RUSTSPACE_LEGACY_STORE` | 现有 OpenSpace 注册表路径 |
| `SKILLROUTER_EVOLUTION_EVIDENCE_DB_PATH` | `RUSTSPACE_EVOLUTION_EVIDENCE_DB_PATH` | 证据数据库路径 |
| `SKILLROUTER_EVOLUTION_STORAGE_ROOT` | `RUSTSPACE_EVOLUTION_STORAGE_ROOT` | 演进产物根目录 |
| `SKILLROUTER_MCP_ADDR` | `RUSTSPACE_MCP_ADDR` | MCP 监听器 |
| `SKILLROUTER_MCP_TOKEN` | `RUSTSPACE_MCP_TOKEN` | MCP 承载令牌 |
| `SKILLROUTER_MCP_INTERNAL_ADDR` | `RUSTSPACE_MCP_INTERNAL_ADDR` | 可选的内部监听器 |
| `SKILLROUTER_MCP_ALLOWED_HOSTS` | `RUSTSPACE_MCP_ALLOWED_HOSTS` | 额外允许的 Host 值 |
| `SKILLROUTER_W_LEX` | `RUSTSPACE_W_LEX` | 词法排序权重 |
| `SKILLROUTER_DASHBOARD_ADDR` | `RUSTSPACE_DASHBOARD_ADDR` | 仪表板监听器 |
| `SKILLROUTER_DASHBOARD_DIST` | `RUSTSPACE_DASHBOARD_DIST` | 静态前端目录 |
| `SKILLROUTER_DASHBOARD_AUTH` | `RUSTSPACE_DASHBOARD_AUTH` | 仪表板 Basic 身份验证 |
| `SKILLROUTER_WORKFLOW_ROOTS` | `RUSTSPACE_WORKFLOW_ROOTS` | 可发现的工作流根目录 |
| `SKILLROUTER_RECORDINGS_DIR` | `RUSTSPACE_RECORDINGS_DIR` | 任务记录目录 |
| `SKILLROUTER_SESSION_ID` | `RUSTSPACE_SESSION_ID` | 接收幂等性范围 |
| `SKILLROUTER_ANALYZE_RETRY_MINUTES` | `RUSTSPACE_ANALYZE_RETRY_MINUTES` | 分析过期时长 |
| `SKILLROUTER_LLM_URL` | `RUSTSPACE_LLM_URL` | 对话端点 |
| `SKILLROUTER_LLM_MODEL` | `RUSTSPACE_LLM_MODEL` | 对话模型 |
| `SKILLROUTER_LLM_KEY` | `RUSTSPACE_LLM_KEY` | 对话凭据 |
| `SKILLROUTER_PIDFILE` | `RUSTSPACE_PIDFILE` | 进程指标 PID 文件 |

`EMBEDDING_BASE_URL`、`EMBEDDING_MODEL`、`EMBEDDING_API_KEY`、`HOME`、`XDG_DATA_HOME` 和 `RUST_LOG` 不使用此前缀映射。指标轮换和演进功能设置也有带前缀的名称；完整列表见[配置](CONFIGURATION.md)。

## 迁移步骤

1. 清点 Python 服务的技能根目录、`skillrouter.db`、证据数据库、记录路径、监听地址和机密；不要将凭据复制到 shell 历史记录或文档中。
2. 停止 Python 写入程序，再执行一致的 SQLite 备份。将 `RUSTSPACE_LEGACY_STORE` 设为现有旧版存储的路径以保留该存储；确认 Rust 进程具备所需的读写权限。
3. 将 `RUSTSPACE_DIRS` 设为实际目录，而不是只配置符号链接。若使用非默认布局，应显式配置索引和证据路径。
4. 检查 MCP 和仪表板的绑定/身份验证设置。未设置 MCP 令牌时不会进行身份验证；应将监听器保持为私有，或在暴露前配置身份验证。
5. 若部署需要，运行 `rustspace init`，然后运行 `rustspace index`。验证已索引文档、已配置时的向量嵌入，以及仪表板所需的旧版 `skill_records` 行。
6. 使用一致性测试框架比较有代表性的 MCP 搜索并检查报告。确认任务事件和记录写入预期的存储/目录。
7. 只有在验证服务路径和日志后，才启用索引和指标定时器。审核演进门槛后再启用 drain；它只会暂存产物，绝不会应用。
8. 在 Rust 部署通过健康状态、搜索、数据和一致性检查之前，保持 Python 服务禁用。保留 Python 可执行文件和匹配的备份以便回滚；不要让两个版本同时写入相同的 SQLite 数据库。

原 OpenSpace 项目归功于 Data Intelligence Lab@HKU，并依据 MIT 许可证发布；重新分发衍生作品时，应保留仓库中的 `NOTICE` 和 `LICENSE`。
