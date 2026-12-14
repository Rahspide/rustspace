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
2. Creates or reuses the token file (default `.env` in the repository root), sets permissions to `600`, and writes `RUSTSPACE_MCP_TOKEN`, `SKILLS_DIR`, and `RUSTSPACE_MCP_ALLOWED_HOSTS`. A token already in the file is kept as it is, whatever its shape, so configured clients keep working; a new 48-hexadecimal token is generated only when there is none or `--rotate-token` is given.
3. Writes `.rustspace-install.yml` with the selected ports.
4. Builds the image, runs a one-time `index`, and starts services with `up -d` unless `--no-start` is set.
5. Waits up to 120 seconds for health; timeout exits with code `3`.
6. Checks health, search, and MCP `initialize` and reports the result.

## Interactive configuration

Run `./scripts/install.sh --configure` to configure skill directories, ports, token, dashboard authentication, LLM, embeddings, cloud settings, and lexical weight interactively. It writes the settings to `.env` and `.rustspace-install.yml` in the repository root. Without a terminal, it exits with code `2`.

## LLM provider presets

The wizard offers 16 presets for the chat endpoint. The four local ones (Ollama, LM Studio, vLLM, llama.cpp server) ask for the server address and propose `http://127.0.0.1:<port>/v1`: the address you would open yourself. Press Enter to accept it or type your own, for example `http://server.local:11434/v1` for a machine on the network. An address must start with `http://` or `https://` and name a host; a trailing `/` is dropped.

The service runs in a container, where `127.0.0.1` is the container itself. An address you enter as `127.0.0.1` or `localhost` is therefore written to `.env` as `http://host.docker.internal:<port>/v1`, and `--dry-run` shows both (`llm.url` and `llm.container_url`). The server has to accept connections from outside loopback, otherwise the container cannot reach it: start it on `0.0.0.0` (for Ollama `OLLAMA_HOST=0.0.0.0`) or point at a server on the network. The installer warns about a loopback-only server but does not stop.

## Find a local model server

Menu item `0` runs `scripts/find-llm.sh` and offers the servers it finds. The script probes `GET /v1/models` on this machine (Ollama may answer `GET /api/tags`) and names each one by port: 11434 Ollama, 1234 LM Studio, 8000 vLLM, 8080 llama.cpp. It needs `curl`, `ip` and `xargs`.

Only this machine is probed by default. `--network` (alias `--lan`) sweeps the local `/24`, which takes about twenty seconds; the menu offers the same sweep as `n` in the server list, and `--llm-scan-network` does it for `--llm-provider auto`.

```sh
./scripts/find-llm.sh               # table: your address, the container address, kind, reachable, scope
./scripts/find-llm.sh --tsv         # url, container_url, kind, reachable, models, scope
./scripts/find-llm.sh --json        # {"servers":[{"url","container_url","kind","reachable","models","listen","scope"}]}
./scripts/find-llm.sh --network     # add the local /24 sweep
./scripts/find-llm.sh --ports 11434 --timeout 2
```

`url` is the address you recognise (`127.0.0.1` here, the host's address on the network); `container_url` is the one the service uses; `scope` says whether the server was found on this machine (`local`) or by the sweep (`network`). `reachable` is false when the server answers only on loopback, and such a server cannot be selected in the menu. Exit codes: `0` servers found, `1` none, `2` error or `curl` missing.

Without a terminal, `--llm-provider auto` runs the same scan, this machine only, and takes the first server the container can reach: Ollama, LM Studio, vLLM, llama.cpp, then anything OpenAI-compatible. `--llm-scan-network` adds the `/24` sweep and puts servers on the network after the local ones. `--llm-model` overrides the model it picks, and `--llm-url` skips the scan entirely. When nothing answers, it exits `1` and asks for `--llm-url`.

`--llm-url` works with every preset and replaces the preset's address, and the `127.0.0.1` rewrite above applies to it too. A local provider also needs `--llm-model`, the name of the loaded model.

Pass the model key in the environment: `RUSTSPACE_LLM_KEY=... ./scripts/install.sh --llm-provider openai --llm-model ...`. The installer reads `RUSTSPACE_LLM_KEY` when `--llm-key` is absent, writes it to `.env` with mode `600`, and never prints it. `--llm-key` still works but warns, because a command-line key is visible in `ps` and the shell history; the flag wins when both are set.


## Options and exit codes

| Option | Default / effect |
|---|---|
| `--skills-dir DIR` | Existing directories among `$HOME/.agents/skills`, `$HOME/.claude/skills`, and `$HOME/.local/optional-skills`; if none exist, `fixtures/demo-skills`; multiple directories may be comma-separated |
| `--mcp-port N` | `8081` |
| `--dashboard-port N` | `7788` |
| `--token-file PATH` | `.env` in repository root |
| `--rotate-token` | Generate a new token instead of keeping the one in the file |
| `--no-start` | Do not start services |
| `--llm-provider NAME` | Provider preset, `custom`, `auto` (find a local server) or `none`; the local presets take `--llm-url` and need `--llm-model` |
| `--llm-url URL` | Any `--llm-provider`: replaces the preset address and skips the `auto` scan; a loopback address is written as `http://host.docker.internal:<port>` |
| `--llm-key KEY` | Key for `--llm-provider`; prefer the `RUSTSPACE_LLM_KEY` environment variable, which wins when the flag is absent, because a flag is visible in `ps` |
| `--llm-scan-network` | `--llm-provider auto` and menu item `0` also sweep the local `/24` |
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
