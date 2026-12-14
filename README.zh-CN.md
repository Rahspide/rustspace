<p align="center"><img src="docs/assets/banner.svg" alt="RustSpace" width="900"></p>

# RustSpace

[![CI](https://github.com/Rahspide/rustspace/actions/workflows/ci.yml/badge.svg)](https://github.com/Rahspide/rustspace/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

RustSpace 是一个用 Rust 编写的服务，供开发者通过 MCP 和 Web 仪表板索引、搜索并审查智能体技能的演进。

<p align="center"><img src="docs/assets/overview-dark.png" alt="RustSpace 仪表板总览" width="900"></p>

[English](README.md) | [简体中文](README.zh-CN.md) | [Русский](README.ru.md)

## 功能

- 将本地的 `SKILL.md` 文件索引到 SQLite，并使用 FTS5 和可选的向量嵌入进行搜索；未配置嵌入时回退到词法搜索。
- 通过 Streamable HTTP MCP 提供技能搜索、任务执行、任务结果上报和技能修复。原始 OpenSpace 云端工具仍作为兼容功能保留，并与用户通过 `RUSTSPACE_CLOUD_URL` 指定的兼容服务器通信：注册和登录账户、引导创建与轮换智能体密钥、列出和创建智能体、密钥校验与身份查询（`auth_me`）、搜索技能及查看详情、浏览包树、导入技能或包的 bundle、上传技能。引导创建、创建智能体和轮换密钥时，服务器会返回一次性 `api_key`；此构建不会保存该密钥。服务地址不内置，API 密钥为可选项；自动遥测默认关闭，只有显式设置 `RUSTSPACE_CLOUD_TELEMETRY=on` 才会发送。任务轨迹工件上传（`POST /api/v2/telemetry/task-trace-artifacts`）尚未移植。
- 为安装程序查找本地模型服务器：运行 `./scripts/find-llm.sh` 扫描本机，添加 `--network` 扫描本地 `/24` 网段，或使用 `./scripts/install.sh --llm-provider auto`。
- 提供仪表板，用于查看技能、运行、证据和演进候选；仪表板资源包约 700 KB。
- 记录任务证据，并将提议的技能变更暂存以供显式审查；应用暂存的变更需要显式执行 `evolve --apply` 命令。
- 提供用于索引、搜索、指标和演进流程的 CLI 命令。

## 需求

- Linux，已安装 Docker 和 Docker Compose（开发时使用 Compose 5.8.1；其他版本未经测试）。
- `curl`，安装程序和 `scripts/find-llm.sh` 会用它执行检查。
- 仅“限制”部分列出的 LLM 功能需要兼容 OpenAI 的聊天端点；索引和搜索无需配置该端点。

## 限制

- 安装程序仅在 Linux 上验证过；macOS 和 Windows 未经测试。
- 技能演进和技能编写会调用模型，因此需要兼容 OpenAI 的端点。索引、词法搜索和仅使用向量嵌入的搜索不需要该端点。
- OpenSpace 云端客户端支持注册和登录账户、管理账户与智能体密钥、读取包树（包括上传放置子树）和包投影、搜索技能及查看详情、导入 bundle、上传技能和发送遥测事件。仅设置 `RUSTSPACE_CLOUD_TELEMETRY=on` 才会自动发送遥测。任务轨迹工件上传（`POST /api/v2/telemetry/task-trace-artifacts`）尚未移植；将密钥保存到凭据文件的流程也未提供。
- 本地模型服务器必须监听 `127.0.0.1` 以外的地址，否则容器无法访问；扫描器会探测端口 11434、1234、8000 和 8080。

## 快速开始

复制此命令并交给智能体，或自行运行。

```sh
git clone https://github.com/Rahspide/rustspace.git && cd rustspace && ./scripts/install.sh
```

交互式配置请运行 `./scripts/install.sh --configure`。

该脚本无需交互，会自行创建令牌、启动服务、索引技能并打印连接参数。交互配置向导会询问模型提供商，只需提供密钥。详情和选项请参阅[智能体安装指南](docs/zh/AGENT_INSTALL.md)。

<details><summary>手动安装</summary>

Compose 文件将 MCP 发布在 `127.0.0.1:8081`，将仪表板发布在 `127.0.0.1:7788`。打开 `http://127.0.0.1:7788/` 查看仪表板。在 `.env` 中设置 `SKILLS_DIR` 可扫描其他技能目录；默认值为 `./fixtures/demo-skills`。

配置了 `RUSTSPACE_MCP_TOKEN` 时，MCP 监听器会拒绝没有有效 bearer 令牌的请求。未设置令牌则不进行身份验证，因此在将 MCP 暴露到受信任的本地环境之外之前，请配置一个非空令牌。`RUSTSPACE_MCP_ALLOWED_HOSTS` 用于添加接受的 Host 值；Compose 允许 `localhost:8081` 和 `127.0.0.1:8081`。可选的 `RUSTSPACE_MCP_INTERNAL_ADDR` 会启动一个不带令牌身份验证的独立监听器；请仅将其绑定到受信任的网络接口。

```sh
cp .env.example .env
# 启动前在 .env 中设置非空的 RUSTSPACE_MCP_TOKEN。
docker compose build
docker compose run --rm rustspace rustspace index
docker compose up -d
```

</details>

## 连接智能体

使用 MCP 端点 `http://127.0.0.1:8081/mcp`，并发送配置的 bearer 令牌。

OpenCode（`opencode.json`）：

```json
{
  "mcp": {
    "rustspace": {
      "type": "remote",
      "url": "http://127.0.0.1:8081/mcp"
    }
  }
}
```

配置了身份验证时添加 `headers`。将 `disabled` 设为 `true` 可禁用该服务器条目。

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

Claude Code 命令行设置：

```sh
claude mcp add --transport http rustspace http://127.0.0.1:8081/mcp
```

配置了身份验证时添加 `--header "Authorization: Bearer YOUR_TOKEN"`。也可以将服务器添加到 `.mcp.json`：

```json
{
  "mcpServers": {
    "rustspace": {
      "type": "http",
      "url": "http://127.0.0.1:8081/mcp"
    }
  }
}
```

使用令牌身份验证时，添加一个带有 `Authorization` bearer 值的 `headers` 对象。对于其他 MCP 客户端，请配置一个位于 `/mcp` 的 Streamable HTTP 服务器，并在请求中发送 `Authorization: Bearer <token>`。

## 截图

| 技能 | 技能详情 |
|---|---|
| ![技能](docs/assets/skills.png) | ![技能详情](docs/assets/skill-detail.png) |

| 演进 | 运行 |
|---|---|
| ![演进](docs/assets/evolution.png) | ![运行](docs/assets/runs.png) |

| 追踪 | 浅色总览 | 移动端 |
|---|---|---|
| ![追踪](docs/assets/trace.png) | ![浅色总览](docs/assets/overview-light.png) | ![移动端](docs/assets/mobile.png) |

## 架构

RustSpace 将技能索引、MCP 服务、仪表板和基于证据的演进存储分离。参见[架构](docs/zh/ARCHITECTURE.md)。

## 文档

参见[文档索引](docs/zh/README.md)，其中包含入门、配置、MCP 工具、CLI、仪表板、HTTP API、搜索、演进、运维、架构、迁移、故障排除、开发和智能体安装等内容。

## 贡献

参见 [CONTRIBUTING.md](CONTRIBUTING.md)，了解开发检查和贡献指南。按照 [SECURITY.md](SECURITY.md) 中的说明报告安全漏洞。

## 许可与署名

RustSpace 是 [OpenSpace](https://github.com/HKUDS/OpenSpace) 的 Rust 版本。原始项目由 Data Intelligence Lab@HKU 开发，采用 MIT 许可。Rust 版本由 Rahspide 开发。参见 [LICENSE](LICENSE) 和 [NOTICE](NOTICE)。
