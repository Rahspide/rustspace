[English](AGENT_INSTALL.md) | [简体中文](zh/AGENT_INSTALL.md) | [Русский](ru/AGENT_INSTALL.md)

# Agent-driven installation

This guide lets a coding agent install RustSpace, expose its MCP server to a client, and verify skill search. The installer is non-interactive and idempotent. It never prints the token value.

## Copyable request

```text
Clone the RustSpace repository, then run `./scripts/install.sh --json --skills-dir <directory>` with the directory containing the skills to index. Read the JSON result and configure this MCP server in my OpenCode, Claude Code, or other MCP client using its `mcp_url` and `token_file`/`token_env` fields; do not reveal the token. Verify the connection by calling the `search_skills` MCP tool with a query matching an indexed skill and report the result. Do not push changes.
```

Replace `<directory>` with the path to one or more skill directories (comma-separated). Run the command from the repository root.

## What the installer does

1. Checks for Docker and Docker Compose. If either is missing, exits with code `2` and suggests the Cargo installation path.
2. Creates or reuses the token file (default `.env` in the repository root), sets permissions to `600`, and writes `RUSTSPACE_MCP_TOKEN` (48 hexadecimal characters), `SKILLS_DIR`, and `RUSTSPACE_MCP_ALLOWED_HOSTS`. `--rotate-token` generates a new token.
3. Writes `.rustspace-install.yml` with the selected ports.
4. Builds the image, runs a one-time `index`, and starts services with `up -d` unless `--no-start` is set.
5. Waits up to 120 seconds for health; timeout exits with code `3`.
6. Checks health, search, and MCP `initialize` and reports the result.

## Interactive configuration

Run `./scripts/install.sh --configure` to configure skill directories, ports, token, dashboard authentication, LLM, embeddings, cloud settings, and lexical weight interactively. It writes the settings to `.env` and `.rustspace-install.yml` in the repository root. Without a terminal, it exits with code `2`.

## LLM provider presets

The wizard offers presets for the chat endpoint. The four local ones (Ollama, LM Studio, vLLM, llama.cpp server) ask for the server address; press Enter to accept the proposed `http://host.docker.internal:<port>/v1` or type your own. Use `host.docker.internal` when the server runs on the same machine as Docker, and the server's own address (for example `http://192.168.1.50:11434/v1`) when it is reachable over the network. An address must start with `http://` or `https://` and name a host; a trailing `/` is dropped. Any other endpoint goes under `Custom URL`, which also asks for the protocol and model.

Without a terminal, pass `--llm-provider` together with `--llm-url`, which works with every preset and replaces the preset's address. A local provider also needs `--llm-model`, the name of the loaded model.

## Options and exit codes

| Option | Default / effect |
|---|---|
| `--skills-dir DIR` | Existing directories among `$HOME/.agents/skills`, `$HOME/.claude/skills`, and `$HOME/.local/optional-skills`; if none exist, `fixtures/demo-skills`; multiple directories may be comma-separated |
| `--mcp-port N` | `8081` |
| `--dashboard-port N` | `7788` |
| `--token-file PATH` | `.env` in repository root |
| `--rotate-token` | Replace the existing token |
| `--no-start` | Do not start services |
| `--json` | Emit one JSON object instead of a human-readable summary |
| `--dry-run` | Show planned actions without applying them |
| `-h`, `--help` | Show help |

Exit codes: `0` success, `1` error, `2` missing prerequisites, `3` health timeout.

## JSON result

With `--json`, output is one object with these keys; the token value is never included:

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

`compose_project` is the Docker Compose project name, usually the repository directory name. Values above illustrate the schema; URLs and counts depend on the selected options and indexed skills.

## Configure an MCP client

Use the returned `mcp_url` and supply the token from `token_file` as the `RUSTSPACE_MCP_TOKEN` environment variable. Keep the token private.

- **OpenCode:** add an MCP server entry in the OpenCode configuration with the returned MCP URL and an environment variable reference to `RUSTSPACE_MCP_TOKEN`.
- **Claude Code:** add the HTTP MCP server using the returned MCP URL and configure its authorization to use `RUSTSPACE_MCP_TOKEN` from the token file.
- **Generic MCP client:** connect to the returned HTTP MCP URL, then use the client’s supported authentication mechanism to send the token from `token_file`.

Client configuration formats vary; do not copy the token into chat or documentation.

## Verify and rerun

Call the MCP tool `search_skills` with a query that matches a skill in the selected directory. A successful response should return matching indexed skills. The installer also checks health, search, and MCP `initialize`.

Rerun the same install command to reconcile the installation. It is idempotent; use `--rotate-token` only when a new token is needed. `--dry-run` previews actions.

## Remove

From the repository root, remove the Compose services and volumes with:

```sh
docker compose -f compose.yml -f .rustspace-install.yml down -v
```

## Common failures

- **Docker or Compose missing:** install Docker and its Compose support, or use the Cargo installation path. The installer exits `2`.
- **Port occupied:** choose unused values with `--mcp-port N` and/or `--dashboard-port N`, then rerun.
- **Health timeout:** inspect Docker/Compose service output, resolve the underlying startup issue, and rerun. The installer waits up to 120 seconds and exits `3` on timeout.
- **Skills directory empty:** set `--skills-dir DIR` to a directory containing skills; multiple directories can be comma-separated. An empty directory yields no useful search matches.
