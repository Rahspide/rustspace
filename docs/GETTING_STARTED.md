English | [简体中文](../zh/GETTING_STARTED.md) | [Русский](../ru/GETTING_STARTED.md)

# Getting started

## Build

RustSpace is the Rust implementation of OpenSpace. Build the binary from source with Rust and Cargo installed:

```sh
cargo build --release
```

For the container path, build and start the checked-in Compose service:

```sh
docker compose build
docker compose up -d skillrouter
```

Compose builds from this source checkout. Container startup does not create the search index; run the first indexing pass explicitly:

```sh
docker compose run --rm skillrouter rustspace index
```

A first build downloads and compiles the Rust dependency graph and can take several minutes; actual duration depends on network access, CPU, and whether Cargo has a warm cache. No fixed build time is promised.

## Configure a model and agent

Set `RUSTSPACE_LLM_URL`, `RUSTSPACE_LLM_MODEL`, and (when required) `RUSTSPACE_LLM_KEY` for the OpenAI-compatible chat endpoint. Set `RUSTSPACE_MCP_TOKEN` to a non-empty bearer token before exposing MCP beyond loopback. Keep credentials in an environment file or service secret mechanism, not in source control.

The default MCP listener is `127.0.0.1:8081`. Configure your MCP client to use the Streamable HTTP endpoint `http://127.0.0.1:8081/mcp`; add `Authorization: Bearer <token>` if a token is configured. For an agent on another host, use a protected network path and configure the listener, allowed Host headers, and TLS termination appropriately. See [Configuration](CONFIGURATION.md).

## First search

After indexing, search from the CLI:

```sh
cargo run --release -- search "review a pull request" --limit 5
```

Or ask the connected agent to call `search_skills` with `{"query":"review a pull request","limit":5}`. The MCP response contains JSON text with matching skill metadata and scores. See [MCP tools](MCP_TOOLS.md).

## First task

Ask the agent to call `execute_task` with a concrete task. The result includes a `task_id`. After the work finishes, call `report_task_result` with that ID, `status` set to `success` or `failed`, and a brief summary. This records the outcome and may start analysis; evolution staging still requires an explicit operator command and apply is never automatic.
