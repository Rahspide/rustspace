[English](../GETTING_STARTED.md) | 简体中文 | [Русский](../ru/GETTING_STARTED.md)

# 快速开始

本指南将本地技能目录编入索引，并将 MCP 客户端连接到 RustSpace。

## 要求

- 容器运行方式需要 Docker Engine 和 Compose 插件。
- 从源码构建或使用本地 CLI 需要 Rust 和 Cargo。
- 包含技能文件夹且其中有 `SKILL.md` 的目录。演示 Compose 文件会挂载仓库中的演示样例。
- 仅在需要模型支持的功能时，才需要兼容 OpenAI 的聊天或向量嵌入端点。词法搜索和任务指导无需此类端点即可运行。

请从仓库根目录运行命令。示例使用回环地址，因此服务仅对本机开放。

## 使用 Docker Compose 安装

演示配置用于本地试用。它将状态保存在命名卷中，并在回环地址上发布 MCP 和仪表板端口。

```sh
docker compose -f compose.demo.yml build
```

此命令根据仓库 Dockerfile 构建 `rustspace:demo` 镜像。首次构建会下载依赖，耗时取决于缓存和网络状况。

```sh
docker compose -f compose.demo.yml run --rm rustspace index
```

此命令为 `rustspace` 服务创建临时容器，重建索引后移除容器。`--rm` 移除的是该容器，不是命名数据卷。服务名称由 Compose 配置决定；请使用所选 Compose 文件中的准确服务名称。

```sh
docker compose -f compose.demo.yml up -d
```

`up` 启动已配置的服务，`-d` 使其在后台运行。演示配置在 `127.0.0.1:8081` 发布 MCP，在 `127.0.0.1:7788` 发布仪表板。

`rustspace-demo-data` 卷会在替换容器时保留服务数据。停止服务但保留该卷：

```sh
docker compose -f compose.demo.yml down
```

演示配置以只读方式挂载 `fixtures/demo-skills`。若要使用自己的技能集合，主 Compose 文件支持 `SKILLS_DIR`；启动前请检查其中的卷和环境设置。不要将 MCP 直接发布到不受信任的网络。

## 使用 Cargo 安装

构建发布版二进制文件：

```sh
cargo build --release
```

Cargo 会编译软件包，并将二进制文件写入 `target/release`。使用逗号分隔的列表，通过 `RUSTSPACE_DIRS` 指定技能根目录；否则 RustSpace 会检查已配置的默认根目录。所有设置见[配置](CONFIGURATION.md)。

为已配置的根目录建立索引：

```sh
./target/release/rustspace index
```

该命令会输出 JSON 统计信息。`scanned` 统计发现的技能文件，`added` 和 `updated` 报告变更的记录，`removed` 报告已不存在的记录。`embedded` 统计本轮创建的向量；仅建立词法索引时，向量嵌入字段可能为空。符号链接会被跳过，不会跟随。索引数据库会创建在已配置的路径。

如需简洁输出，CLI 支持 `--quiet`；记录发生变化时，它会输出已扫描、新增、更新、删除、向量嵌入的数量以及耗时。没有变化时不输出摘要。

## 启动 RustSpace

默认的 `serve` 命令会同时启动 MCP 和仪表板监听器。运行发布版二进制文件：

```sh
./target/release/rustspace serve
```

如果未提供子命令，程序也会选择 `serve`。客户端连接期间请保持进程运行。MCP 默认地址为 `127.0.0.1:8081`；仪表板默认地址为 `127.0.0.1:7788`。

在 <http://127.0.0.1:7788> 打开仪表板。即使没有构建前端，Rust 仪表板 API 仍可用；但完整仪表板需要前端资源，并且 `RUSTSPACE_DASHBOARD_DIST` 必须指向这些资源。演示 Compose 配置不会挂载仪表板资源。

## 连接智能体

启用 MCP 身份验证时，请通过客户端支持的安全机制配置 Bearer 令牌。不要将真实令牌放入共享配置。

### OpenCode

在 OpenCode 配置中添加远程 MCP 条目：

```json
{"mcp":{"rustspace":{"type":"remote","url":"http://127.0.0.1:8081/mcp","headers":{"Authorization":"Bearer YOUR_TOKEN"}}}}
```

仅在禁用身份验证时省略 `headers`。客户端说明见 [MCP 工具](MCP_TOOLS.md)。

### Claude Code

注册端点：

```sh
claude mcp add --transport http rustspace http://127.0.0.1:8081/mcp
```

如需 Bearer 凭据，请使用客户端的安全凭据机制进行配置。

### 通用 MCP 客户端

在 `/mcp` 使用 Streamable HTTP。初始化 MCP 会话，发送 initialized 通知，调用 `tools/list`，然后通过 `tools/call` 调用工具。服务器要求时，发送 `Authorization: Bearer <token>`。健康检查端点为 `GET /healthz`。

## 首次搜索

请连接的智能体使用聚焦的查询和较小的数量限制调用 `search_skills`：

```json
{"query":"write a unit test","limit":5}
```

响应是包含序列化 JSON 搜索结果的 MCP 文本内容，其中包括技能元数据和评分。典型结果包含技能名称和数值评分；具体结果取决于已编入索引的集合和配置。不要将示例值视为某个特定安装的实际输出。

CLI 也可以搜索同一索引：

```sh
./target/release/rustspace search "write a unit test" --limit 5
```

CLI 会为每个命中项输出评分和技能名称。默认数量限制为 10；`--limit` 可更改该值。添加 `--json` 可获取 JSON 响应。

## 首个任务

请智能体调用 `execute_task` 并提供具体任务，例如：

```json
{"task":"Add validation to the CSV import"}
```

该工具会向调用方返回指导信息，成功时还会返回 `task_id`。实际工作由调用方执行；RustSpace 不会接管智能体所在工作区的执行。工作完成后，报告结果：

```json
{"task_id":"task-id-from-execute","status":"success","summary":"Added the validation and tests."}
```

任务未成功时使用 `failed`。`report_task_result` 会记录结果，并可能启动分析。演进暂存发生在该报告内部；应用已暂存的更改既可通过显式 `evolve --apply`，也可通过运行相同门槛的 `evolve --auto` 自动流程。

## 后续步骤

- 在公开监听器或启用身份验证之前，先阅读[配置](CONFIGURATION.md)。
- 查看 [MCP 工具](MCP_TOOLS.md)，了解工具参数、结果结构和兼容工具。
- 将 `RUSTSPACE_DIRS` 指向要编入索引的技能根目录；集合变更后再次运行 `index`。
