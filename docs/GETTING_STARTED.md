English | [简体中文](zh/GETTING_STARTED.md) | [Русский](ru/GETTING_STARTED.md)

# Getting started

This guide indexes local skill directories and connects an MCP client to RustSpace.

## Requirements

- Docker Engine with the Compose plugin for the container path.
- Rust and Cargo for a source build or local CLI.
- A directory containing skill folders with `SKILL.md` files. The demo Compose file mounts the checked-in demo fixtures.
- An OpenAI-compatible chat or embedding endpoint only when you want model-backed capabilities. Lexical search and task guidance can run without one.

Run commands from the repository root. The examples use loopback addresses; they expose services only to the local machine.

## Install with Docker Compose

The demo configuration is intended for a local trial. It persists state in a named volume and publishes MCP and dashboard ports on loopback.

```sh
docker compose -f compose.demo.yml build
```

This builds the `rustspace:demo` image from the repository Dockerfile. The first build downloads dependencies and may take time depending on cache and network access.

```sh
docker compose -f compose.demo.yml run --rm rustspace index
```

This creates a temporary container for the `rustspace` service, rebuilds its index, then removes the container. `--rm` removes that container, not the named data volume. Compose configuration controls the service name; use the exact service name from the selected Compose file.

```sh
docker compose -f compose.demo.yml up -d
```

`up` starts the configured service and `-d` leaves it running in the background. The demo publishes MCP at `127.0.0.1:8081` and the dashboard at `127.0.0.1:7788`.

The `rustspace-demo-data` volume preserves service data between container replacements. To stop the service while preserving that volume:

```sh
docker compose -f compose.demo.yml down
```

The demo mounts `fixtures/demo-skills` read-only. For your own collection, the primary Compose file supports `SKILLS_DIR`; review its volume and environment settings before starting it. Do not publish MCP directly to an untrusted network.

## Install with Cargo

Build the release binary:

```sh
cargo build --release
```

Cargo compiles the package and writes the binary under `target/release`. Provide skill roots with `RUSTSPACE_DIRS` as a comma-separated list; otherwise RustSpace checks its configured default roots. See [Configuration](CONFIGURATION.md) for all settings.

Index the configured roots:

```sh
./target/release/rustspace index
```

The command prints JSON statistics. `scanned` counts discovered skill files, `added` and `updated` report changed records, and `removed` reports records no longer present. `embedded` counts vectors created during this pass; embedding fields may be unset for a lexical-only index. Symlinks are skipped rather than followed. The index database is created at the configured path.

For concise output, the CLI supports `--quiet`; when records change it prints scanned, added, updated, removed, embedded counts and elapsed time. With no changes it prints no summary.

## Start RustSpace

The default `serve` command starts MCP and dashboard listeners together. Run the release binary:

```sh
./target/release/rustspace serve
```

If no subcommand is provided, the program also selects `serve`. Keep the process running while clients connect. The default MCP address is `127.0.0.1:8081`; the dashboard defaults to `127.0.0.1:7788`.

Open the dashboard at <http://127.0.0.1:7788>. The Rust dashboard API is available without a built frontend, but the full dashboard requires frontend assets and `RUSTSPACE_DASHBOARD_DIST` to point to them. The demo Compose configuration does not mount dashboard assets.

## Connect an agent

When MCP authentication is enabled, configure the bearer token through your client's supported secret mechanism. Do not place a real token in shared configuration.

### OpenCode

Add a remote MCP entry to the OpenCode configuration:

```json
{"mcp":{"rustspace":{"type":"remote","url":"http://127.0.0.1:8081/mcp","headers":{"Authorization":"Bearer YOUR_TOKEN"}}}}
```

Omit `headers` only when authentication is disabled. See [MCP tools](MCP_TOOLS.md) for client notes.

### Claude Code

Register the endpoint:

```sh
claude mcp add --transport http rustspace http://127.0.0.1:8081/mcp
```

Configure any required bearer credential using the client's secure credential mechanism.

### Generic MCP client

Use Streamable HTTP at `/mcp`. Initialize an MCP session, send the initialized notification, call `tools/list`, then invoke a tool through `tools/call`. Send `Authorization: Bearer <token>` when the server requires it. The health endpoint is `GET /healthz`.

## First search

Ask the connected agent to call `search_skills` with a focused query and a small limit:

```json
{"query":"write a unit test","limit":5}
```

The response is MCP text content containing serialized JSON search results, including skill metadata and scores. A representative result has a skill name and numeric score; exact results depend on the indexed collection and configuration. Do not treat example values as output from a particular installation.

The CLI can also search the same index:

```sh
./target/release/rustspace search "write a unit test" --limit 5
```

The CLI prints each hit as a score followed by its skill name. Its default limit is 10; `--limit` changes that value. Add `--json` for a JSON response.

## First task

Ask the agent to call `execute_task` with a concrete task, for example:

```json
{"task":"Add validation to the CSV import"}
```

The tool returns guidance for the caller and, on success, a `task_id`. The caller performs the work; RustSpace does not take over the agent's workspace execution. After the work completes, report the outcome:

```json
{"task_id":"task-id-from-execute","status":"success","summary":"Added the validation and tests."}
```

Use `failed` when the task did not succeed. `report_task_result` records the result and may start analysis. Evolution staging happens inside that report; applying staged changes is either an explicit `evolve --apply` or an `evolve --auto` pass that runs the same gates.

## What next

- Read [Configuration](CONFIGURATION.md) before exposing listeners or enabling authentication.
- Review [MCP tools](MCP_TOOLS.md) for tool arguments, result shapes, and compatibility tools.
- Point `RUSTSPACE_DIRS` at the skill roots you want indexed, then run `index` again after changing the collection.
