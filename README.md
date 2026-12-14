<p align="center"><img src="docs/assets/banner.svg" alt="RustSpace" width="900"></p>

# RustSpace

[![CI](https://github.com/Rahspide/rustspace/actions/workflows/ci.yml/badge.svg)](https://github.com/Rahspide/rustspace/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

RustSpace is a Rust service for developers who want to index, search, and review the evolution of agent skills through MCP and a web dashboard.

<p align="center"><img src="docs/assets/overview-dark.png" alt="RustSpace dashboard overview" width="900"></p>

[English](README.md) | [简体中文](README.zh-CN.md) | [Русский](README.ru.md)

## Features

- Indexes local `SKILL.md` files in SQLite and searches them with FTS5 and optional embeddings; falls back to lexical search when embeddings are not configured.
- Finds local model servers for the installer: `./scripts/find-llm.sh` on this machine, `--network` for the local /24, or `./scripts/install.sh --llm-provider auto`.
- Exposes skill search, task execution, task-result reporting, and skill repair over Streamable HTTP MCP. The OpenSpace cloud tool names remain available as compatibility entries and work against a compatible server you name in `RUSTSPACE_CLOUD_URL`: account and agent-key calls (register, login, agent bootstrap, agent list, agent create, key rotate, who am I), key check, skill search, skill detail, the package tree (root, children, domain index, upload-placement subtree), skill and package bundle import, skill upload, and telemetry events. Bootstrap, create and rotate answer with a one-time `api_key` the server shows once; this build stores nothing. No address is built in and the API key is optional. Automatic telemetry is opt-in: only with `RUSTSPACE_CLOUD_TELEMETRY=on` does `report_task_result` send `task-reported` and `evolve --apply` send `evolve-reported`; the task-trace artifact upload is not ported.
- Serves a dashboard for skills, runs, evidence, and evolution candidates; the bundle is about 700 KB.
- Records task evidence and stages proposed skill changes for explicit review; applying staged changes requires an explicit `evolve --apply` command.
- Provides CLI commands for indexing, searching, metrics, and evolution workflows.

## Requirements

- Linux with Docker and Docker Compose (development used Compose 5.8.1; other versions were not tested).
- `curl`, which the installer and `scripts/find-llm.sh` use for their checks.
- An OpenAI-compatible chat endpoint only for the LLM features listed under Limits; indexing and search run without one.

## Limits

- The installer is verified on Linux only; macOS and Windows were not tested.
- Skill evolution and skill authoring make model calls, so they need an OpenAI-compatible endpoint. Indexing, lexical search, and embeddings-only search do not.
- The OpenSpace cloud client registers and logs in users, bootstraps and rotates agent keys, reads the package tree (root, children, domain index, upload-placement subtree), recall, pull projection, skill search and skill detail, imports bundles, uploads and sends telemetry events; the task-trace artifact upload is not ported, and neither is the flow that saves a key to a credentials file.
- A local model server must listen on more than `127.0.0.1`, otherwise the container cannot reach it; the scanner probes ports 11434, 1234, 8000, and 8080.

## Quick start

Copy this line and give it to your agent, or run it yourself.

```sh
git clone https://github.com/Rahspide/rustspace.git && cd rustspace && ./scripts/install.sh
```

For interactive configuration, run `./scripts/install.sh --configure`.

The non-interactive script creates a token, starts the service, indexes skills, and prints connection details; see the [agent installation guide](docs/AGENT_INSTALL.md) for details and options.

<details><summary>Manual setup</summary>

The Compose file publishes MCP on `127.0.0.1:8081` and the dashboard on `127.0.0.1:7788`. Open `http://127.0.0.1:7788/` to view the dashboard. Set `SKILLS_DIR` in `.env` to scan another skill directory; the default is `./fixtures/demo-skills`.

The MCP listener rejects requests without a valid bearer token when `RUSTSPACE_MCP_TOKEN` is configured. An unset token disables authentication, so configure a non-empty token before exposing MCP beyond a trusted local environment. `RUSTSPACE_MCP_ALLOWED_HOSTS` adds accepted Host values; Compose allows `localhost:8081` and `127.0.0.1:8081`. The optional `RUSTSPACE_MCP_INTERNAL_ADDR` starts a separate listener without token authentication; bind it only to a trusted interface.

```sh
cp .env.example .env
# Set a non-empty RUSTSPACE_MCP_TOKEN in .env before startup.
docker compose build
docker compose run --rm rustspace rustspace index
docker compose up -d
```

</details>

## Connect an agent

Use the MCP endpoint `http://127.0.0.1:8081/mcp` and send the configured bearer token.

OpenCode (`opencode.json`):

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

Set `disabled` to `true` to disable the server entry. Add `headers` when authentication is configured.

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

Claude Code command-line setup:

```sh
claude mcp add --transport http rustspace http://127.0.0.1:8081/mcp
```

Add `--header "Authorization: Bearer YOUR_TOKEN"` when authentication is configured. Alternatively, add the server to `.mcp.json`:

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

Add a `headers` object with the `Authorization` bearer value for token authentication. For another MCP client, configure a Streamable HTTP server at `/mcp` and send `Authorization: Bearer <token>` on requests.

## Screenshots

| Skills | Skill detail |
|---|---|
| ![Skills](docs/assets/skills.png) | ![Skill detail](docs/assets/skill-detail.png) |

| Evolution | Runs |
|---|---|
| ![Evolution](docs/assets/evolution.png) | ![Runs](docs/assets/runs.png) |

| Trace | Light overview | Mobile |
|---|---|---|
| ![Trace](docs/assets/trace.png) | ![Light overview](docs/assets/overview-light.png) | ![Mobile](docs/assets/mobile.png) |

## Architecture

RustSpace separates skill indexing, the MCP service, the dashboard, and evidence-backed evolution storage. See [Architecture](docs/ARCHITECTURE.md).

## Documentation

See the [documentation index](docs/README.md) for Getting Started, Configuration, MCP Tools, CLI, Dashboard, HTTP API, Search, Evolution, Operations, Architecture, Migration, Troubleshooting, Development, and Agent Install.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for development checks and contribution guidance. Report vulnerabilities as described in [SECURITY.md](SECURITY.md).

## License and attribution

RustSpace is the Rust version of [OpenSpace](https://github.com/HKUDS/OpenSpace). The original project is by Data Intelligence Lab@HKU and is licensed under MIT. The Rust version is by Rahspide. See [LICENSE](LICENSE) and [NOTICE](NOTICE).
