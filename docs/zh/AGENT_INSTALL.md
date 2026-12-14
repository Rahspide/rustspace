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
2. 创建或复用令牌文件（默认是仓库根目录下的 `.env`），将权限设为 `600`，并写入 `RUSTSPACE_MCP_TOKEN`、`SKILLS_DIR` 和 `RUSTSPACE_MCP_ALLOWED_HOSTS`。无论现有令牌格式如何，都会保留原值，以便已配置的客户端继续使用；仅当令牌不存在或指定 `--rotate-token` 时，才生成新的 48 位十六进制令牌。
3. 使用所选端口创建 `.rustspace-install.yml`。
4. 构建镜像，运行一次 `index`，并在未指定 `--no-start` 时通过 `up -d` 启动服务。
5. 最多等待 120 秒以确认健康状态；超时则以代码 `3` 退出。
6. 检查健康状态、搜索和 MCP `initialize`，并报告结果。

## 交互式配置

运行 `./scripts/install.sh --configure`，即可交互配置技能目录、端口、令牌、仪表板身份验证、LLM、向量嵌入、云端和词法权重。LLM 提供 16 个选项：OpenAI、Anthropic、Gemini、Mistral、DeepSeek、OpenRouter、Groq、xAI、Together、Fireworks、Ollama、LM Studio、vLLM、llama.cpp、自定义地址和不使用模型。选择提供商后只需输入密钥；模型会自动填入，也可以修改。非交互运行时，建议通过环境变量 `RUSTSPACE_LLM_KEY` 传递密钥，而不是使用 `--llm-key`：若未设置该参数，安装程序会读取环境变量，将其以 `600` 权限写入 `.env`，且不会输出密钥。`--llm-key` 仍可使用，但密钥会出现在 `ps` 和 shell 历史记录中；两者同时设置时以参数为准。对于 Ollama、LM Studio、vLLM 和 llama.cpp 这四种本地提供商，配置向导建议使用 `http://127.0.0.1:<端口>/v1`，即您在本机直接访问服务器时使用的地址。按 Enter 可接受该地址，也可以自定义，例如将网络中的服务器设为 `http://server.local:11434/v1`。服务运行在容器中，其中的 `127.0.0.1` 指容器自身；因此，输入 `127.0.0.1` 或 `localhost` 后，安装程序会将服务配置改写为 `http://host.docker.internal:<端口>/v1`。计划和 JSON 中会同时显示两个地址：`llm.url` 和 `llm.container_url`。服务器必须允许来自 loopback 以外的连接，否则容器无法访问。请让服务器监听 `0.0.0.0`（Ollama 可设置 `OLLAMA_HOST=0.0.0.0`），或填写网络中的服务器地址。如果服务器仅监听 loopback，安装程序会发出警告，但不会中止。地址必须以 `http://` 或 `https://` 开头且包含主机名；末尾的 `/` 会被移除。

菜单项 `0` 会运行 `scripts/find-llm.sh` 并列出找到的服务器。默认只扫描本机：通过 `GET /v1/models` 探测（Ollama 也可能响应 `GET /api/tags`），检查端口 11434（Ollama）、1234（LM Studio）、8000（vLLM）和 8080（llama.cpp）。需要安装 `curl`、`ip` 和 `xargs`。`--network`（别名 `--lan`）会扫描本地 `/24` 网段，约需 20 秒；在服务器列表中按 `n` 可启动同样的扫描。`--local-only` 仍受支持；`--ports` 可指定端口，`--tsv` 和 `--json` 可选择输出格式。计划和 JSON 中的 `scan` 字段标明模式为 `local` 或 `network`。`url` 是主机端使用的地址，`container_url` 是服务使用的地址；`scope` 标明服务器是在本机（`local`）还是通过网络扫描（`network`）找到的，`reachable` 表示容器能否访问服务器。容器无法访问的服务器不会出现在可选项中。

无终端时，`--llm-provider auto` 默认仅扫描本机，并选择容器可访问的第一个服务器：Ollama、LM Studio、vLLM、llama.cpp，随后是其他兼容 OpenAI 的服务器。添加 `--llm-scan-network` 可扫描本地 `/24` 网段，网络中的服务器排在本机服务器之后。计划和 JSON 中的 `scan` 字段标明模式为 `local` 或 `network`。如果没有找到服务器，命令以代码 `1` 退出，并提示设置 `--llm-url`。`--llm-url` 适用于所有预设提供商，会替换预设地址，且同样会执行上述 `127.0.0.1` 改写。本地提供商还需要通过 `--llm-model` 指定已加载的模型。智能体可使用 `--llm-provider`、`--llm-key`、`--llm-model` 和 `--llm-url` 参数配置。设置写入仓库根目录下的 `.env` 和 `.rustspace-install.yml`。没有终端时，命令以代码 `2` 退出。

## 选项和退出代码

| 选项 | 默认值 / 作用 |
|---|---|
| `--skills-dir DIR` | `$HOME/.agents/skills`、`$HOME/.claude/skills` 和 `$HOME/.local/optional-skills` 中现有的目录；如果这些目录都不存在，则使用 `fixtures/demo-skills`；多个目录可用逗号分隔 |
| `--mcp-port N` | `8081` |
| `--dashboard-port N` | `7788` |
| `--token-file PATH` | 仓库根目录下的 `.env` |
| `--rotate-token` | 生成新令牌，不保留现有令牌 |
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
