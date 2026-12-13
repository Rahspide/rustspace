[English](../AGENT_INSTALL.md) | [简体中文](AGENT_INSTALL.md) | [Русский](../ru/AGENT_INSTALL.md)

# 通过智能体安装 RustSpace

本指南帮助智能体安装 RustSpace、将 MCP 服务器连接到客户端，并验证技能搜索。安装脚本无需交互且支持幂等重复运行。它不会输出令牌值。

## 可复制的任务说明

```text
克隆 RustSpace 仓库，然后针对包含待索引技能的目录运行 `./scripts/install.sh --json --skills-dir <目录>`。读取 JSON 结果，并使用 `mcp_url` 和 `token_file`/`token_env` 字段在我的 OpenCode、Claude Code 或其他 MCP 客户端中配置此 MCP 服务器；不要泄露令牌。使用与已索引技能匹配的查询调用 MCP 工具 `search_skills` 验证连接，并报告结果。不要推送更改。
```

将 `<目录>` 替换为一个或多个技能目录的路径（多个路径以逗号分隔）。从仓库根目录运行命令。

## 安装脚本执行步骤

1. 检查 Docker 和 Docker Compose。缺少任一项时以代码 `2` 退出，并提示可通过 Cargo 安装。
2. 创建或复用令牌文件（默认是仓库根目录下的 `.env`），设置权限为 `600`，并写入 `RUSTSPACE_MCP_TOKEN`（48 个十六进制字符）、`SKILLS_DIR` 和 `RUSTSPACE_MCP_ALLOWED_HOSTS`。`--rotate-token` 会生成新令牌。
3. 使用所选端口创建 `.rustspace-install.yml`。
4. 构建镜像，运行一次 `index`，并在未指定 `--no-start` 时通过 `up -d` 启动服务。
5. 最多等待 120 秒以确认健康状态；超时则以代码 `3` 退出。
6. 检查健康状态、搜索和 MCP `initialize`，并报告结果。

## 交互式配置

运行 `./scripts/install.sh --configure`，即可交互配置技能目录、端口、令牌、仪表板身份验证、LLM、向量嵌入、云端和词法权重。LLM 提供 16 个选项：OpenAI、Anthropic、Gemini、Mistral、DeepSeek、OpenRouter、Groq、xAI、Together、Fireworks、Ollama、LM Studio、vLLM、llama.cpp、自定义地址和不使用模型。选择提供商后只需输入密钥；模型会自动填入，也可以修改。对于 Ollama、LM Studio、vLLM 和 llama.cpp 这四种本地提供商，配置向导会询问服务器地址。按 Enter 可保留建议地址 `http://host.docker.internal:<端口>/v1`，也可以填写自定义地址，包括网络中的服务器地址，例如 `http://192.168.1.50:11434/v1`。服务运行在容器中，无法通过 `127.0.0.1` 访问宿主机，因此需要使用 `host.docker.internal`。地址必须以 `http://` 或 `https://` 开头并包含主机名；末尾的 `/` 会被移除。`--llm-url` 适用于所有预设提供商，并会替换预设地址。智能体可使用 `--llm-provider`、`--llm-key`、`--llm-model` 和 `--llm-url` 参数配置。设置写入仓库根目录下的 `.env` 和 `.rustspace-install.yml`。没有终端时，命令以代码 `2` 退出。

## 选项和退出代码

| 选项 | 默认值 / 作用 |
|---|---|
| `--skills-dir DIR` | `$HOME/.agents/skills`、`$HOME/.claude/skills` 和 `$HOME/.local/optional-skills` 中现有的目录；如果这些目录都不存在，则使用 `fixtures/demo-skills`；多个目录可用逗号分隔 |
| `--mcp-port N` | `8081` |
| `--dashboard-port N` | `7788` |
| `--token-file PATH` | 仓库根目录下的 `.env` |
| `--rotate-token` | 替换现有令牌 |
| `--no-start` | 不启动服务 |
| `--json` | 输出单个 JSON 对象，而非文本摘要 |
| `--dry-run` | 显示计划操作但不执行 |
| `-h`、`--help` | 显示帮助 |

退出代码：`0` 成功，`1` 错误，`2` 缺少前置条件，`3` 健康检查超时。

## JSON 输出

使用 `--json` 时，输出包含以下键的单个对象；其中不包含令牌值：

```json
{
  "ok": true,
  "mcp_url": "http://localhost:8081/mcp",
  "dashboard_url": "http://localhost:7788",
  "token_file": ".env",
  "token_env": "RUSTSPACE_MCP_TOKEN",
  "skills_indexed": 0,
  "health": {"url": "http://127.0.0.1:7788/api/v1/health", "status": 200},
  "mcp": {"url": "http://127.0.0.1:8081/mcp", "status": 200},
  "compose_project": "integration",
  "next_steps": []
}
```

`compose_project` 是 Docker Compose 项目名称，通常是仓库目录名称。以上值仅用于展示结构；URL 和数量会根据所选选项及已索引技能而变化。

## 配置 MCP 客户端

使用返回的 `mcp_url`，并通过环境变量 `RUSTSPACE_MCP_TOKEN` 提供 `token_file` 中的令牌。请妥善保管令牌。

- **OpenCode：**在 OpenCode 配置中添加 MCP 服务器条目，填写返回的 MCP URL，并引用环境变量 `RUSTSPACE_MCP_TOKEN`。
- **Claude Code：**添加使用返回 URL 的 HTTP MCP 服务器，并将来自令牌文件的令牌配置为 `RUSTSPACE_MCP_TOKEN`，用于授权。
- **通用 MCP 客户端：**连接到返回的 HTTP MCP URL，然后通过客户端支持的认证方式发送 `token_file` 中的令牌。

客户端配置格式各不相同；不要将令牌复制到聊天或文档中。

## 验证和重复运行

使用与所选目录中某项技能匹配的查询调用 MCP 工具 `search_skills`。成功响应应返回匹配的已索引技能。安装脚本还会检查健康状态、搜索和 MCP `initialize`。

再次运行相同的安装命令即可协调安装状态。脚本支持幂等重复运行；仅在需要新令牌时使用 `--rotate-token`。`--dry-run` 可预览操作。

## 卸载

在仓库根目录运行以下命令，删除 Compose 服务和卷：

```sh
docker compose -f compose.yml -f .rustspace-install.yml down -v
```

## 常见故障

- **缺少 Docker 或 Compose：**安装 Docker 及其 Compose 支持，或使用 Cargo 安装。脚本以代码 `2` 退出。
- **端口被占用：**通过 `--mcp-port N` 和/或 `--dashboard-port N` 选择未占用的端口，然后重新运行。
- **未能等到健康状态：**检查 Docker/Compose 服务输出，解决启动问题后重新运行。脚本最多等待 120 秒，超时以代码 `3` 退出。
- **技能目录为空：**通过 `--skills-dir DIR` 指定包含技能的目录；多个目录以逗号分隔。空目录无法产生有用的搜索结果。
