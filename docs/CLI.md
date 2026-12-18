English | [简体中文](zh/CLI.md) | [Русский](ru/CLI.md)

# CLI reference

Run the executable as `rustspace`; Cargo invokes it with `cargo run -- <command>`. With no command, `serve` runs. The process reads its RustSpace configuration from the environment before dispatching the command. For each `RUSTSPACE_<NAME>`, it prefers the new name over the legacy `SKILLROUTER_<NAME>`; a legacy read logs a deprecation warning. The data root uses `XDG_DATA_HOME`, or `$HOME/.local/share` when unset. Defaults include `rustspace/index.db`, `rustspace/skillrouter.db`, `rustspace/evidence.db`, and `rustspace/evolution` beneath that root. `RUSTSPACE_DIRS` is a comma-separated skill directory list; unset uses `.agents/skills`, `.claude/skills`, and `.local/optional-skills` under `HOME`. See [Configuration lookup order](#configuration-lookup-order) for variable precedence and defaults.

## Help and version

```sh
rustspace --help       # or -h
rustspace index --help # flags of one command
rustspace --version    # or -V
```

`--help` as the first argument prints the command list with a one-line summary of each and the configuration lookup rules, then exits 0. After a known command, `--help` prints that command's summary and flags instead of running it. `--version` prints `rustspace <version>` from `Cargo.toml` and exits 0. The configuration is still read only for real commands, so the help and version output never depends on the environment. An unknown command keeps exiting nonzero with the accepted names in the error.

## Commands

### `init`

```sh
rustspace init [--store PATH] [--evidence PATH]
```

Create or initialize the store and evidence schemas. Paths default to `RUSTSPACE_LEGACY_STORE` and `RUSTSPACE_EVOLUTION_EVIDENCE_DB_PATH` (or their configuration defaults). Prints the selected `store:` and `evidence:` paths to stdout. Missing option values, unknown flags, missing store configuration, and schema failures return an error on stderr.

### `index`

```sh
rustspace index [--quiet]
```

Scan configured skill directories and rebuild the index database. Without flags, print pretty JSON indexing statistics to stdout. `--quiet` suppresses output when nothing changed; otherwise print one summary line with scanned, added, updated, removed, embedded counts and elapsed time. Errors go to stderr.

### `search`

```sh
rustspace search <query> [--limit N] [--json]
```

Search the local index. The default result limit is 10. `--limit N` sets a parsed unsigned limit; query words are joined with spaces, so quote a multiword query conventionally. `--json` prints one compact `SearchResponse` JSON value; without it, each result prints a score and name. An empty query, invalid limit, database failure, or serialization failure returns an error on stderr.

```sh
rustspace search "debug a flaky test" --limit 5 --json
```

### `serve`, `serve-mcp`, `serve-dashboard`

```sh
rustspace serve
rustspace serve-mcp
rustspace serve-dashboard
```

`serve` provisionally initializes configured legacy and evidence schemas, then starts MCP and dashboard servers concurrently. `serve-mcp` starts MCP only; `serve-dashboard` starts the HTTP dashboard only. MCP defaults to `127.0.0.1:8081` and dashboard to `127.0.0.1:7788`; configure their addresses with `RUSTSPACE_MCP_ADDR` and `RUSTSPACE_DASHBOARD_ADDR`. Schema provisioning failures are warnings in server mode. Startup/runtime errors go to stderr; successful servers remain in the foreground and print no command result to stdout.

### `metrics`

```sh
rustspace metrics [--statsd HOST:PORT] [--out PATH]
```

Print a Prometheus text block to stdout. `--statsd HOST:PORT` also sends gauge values over UDP to the supplied endpoint. `--out PATH` appends the block with a timestamp header and rotates the log by size. `RUSTSPACE_METRICS_LOG_MAX_BYTES` and `RUSTSPACE_METRICS_LOG_KEEP` set rotation limits; defaults are 1 MiB and 10 rotated files. Unknown flags, missing values, file errors, or UDP errors return an error on stderr. Unreadable index data is reported in tracing logs and yields down/zero gauges.

```sh
rustspace metrics --out ./metrics.prom --statsd 127.0.0.1:8125
```

### `evolution`

```sh
rustspace evolution [--limit N] [--dry-run]
```

Drain analyzer suggestions into jobs, packets, and candidates. The default limit is 100. `--dry-run` counts pending tasks, prints the count to stdout, and writes nothing. Normal mode prints task/job/packet/candidate and merged/rejected/skipped counts. Errors go to stderr.

### `evolve`

```sh
rustspace evolve --drain [--limit N]
rustspace evolve --admit CANDIDATE_ID|all [--source-validated]
rustspace evolve --apply ACTION_ID|all
rustspace evolve --auto [--limit N]
rustspace evolve --auto --watch
rustspace evolve --trust [--limit N] [--simulate]
```

`--limit N` sets the work limit (default 100). `--drain` retries stale analyses, drains intake and authors candidates into staging; it does not apply staged actions. `--admit ID|all` admits selected candidates. `--source-validated` is valid only with `--admit` and records the operator's source-validation assertion. `--apply ID|all` applies one or all staged actions; each success reports action, skill, generation, hash prefix, backup and active path. An empty apply selection prints that nothing is staged. Per-action apply failures go to stderr; if any action is refused, the command exits with an error after processing selections. The command requires exactly one operation mode; invalid combinations and missing values fail to stderr.

`--auto` runs one pass in a fixed order: drain (retry/intake/authoring), `admit all`, drain again so the freshly admitted candidates get authored, then `apply all` over the `staged` actions. `--limit N` bounds both drain steps. A failing step or action is logged to stderr and the remaining steps still run; the pass then exits nonzero when any step failed. `--apply all` takes only `staged` actions, so a `failed` one stays for a manual `evolve --apply <id>`; when such actions exist the pass prints `evolve auto: failed actions=N (retry manually: evolve --apply <id>)`.

`--auto --watch` runs the first pass immediately, then waits for the configured interval in sleep chunks of at most 60 seconds. It rereads the setting while waiting: lowering it can start the next pass earlier, while raising it moves the pass later. Changes take effect without restarting; interval changes log `evolve auto: interval -> N min`. `--auto` runs trust evaluation after apply and prints `evolve trust: checked=N promoted=M rejected=R skipped=K deferred=D failed=F`; deferred candidates are not errors. Auto allows at most 12 model calls per pass by default (`RUSTSPACE_TRUST_LLM_CALL_BUDGET`), shared by review and simulation. `--trust` runs once; use `--limit N` to cap candidates, and `--simulate` to require simulation. Manual trust has no model-call budget. `failed>0` exits nonzero. `--auto` is mutually exclusive with `--drain`, `--apply`, `--admit`, `--source-validated` and `--trust`; `--simulate` requires `--trust`; `--watch` requires `--auto` and runs until interrupted.

```sh
rustspace evolve --drain --limit 20
rustspace evolve --admit CANDIDATE_ID --source-validated
rustspace evolve --apply ACTION_ID
rustspace evolve --auto --limit 50
rustspace evolve --auto --watch
```

## Configuration lookup order

`Config::from_env` runs before command dispatch. For supported RustSpace names, the lookup order is `RUSTSPACE_NAME`, then legacy `SKILLROUTER_NAME`, then the default. A present new-name value wins even when blank. Path and nonblank helpers treat whitespace-only values as unset; plain string settings may remain blank. Legacy-name reads emit a deprecation warning. The following variables are read by the CLI configuration:

| Variable | Purpose and default |
|---|---|
| `RUSTSPACE_DIRS` | Comma-separated skill directories; default directories are `.agents/skills`, `.claude/skills`, and `.local/optional-skills` under `HOME` (or `.` if missing). |
| `XDG_DATA_HOME` | Data directory root; defaults to `$HOME/.local/share` (or `./.local/share` if `HOME` is missing). |
| `RUSTSPACE_DB` | Search index path; default `$XDG_DATA_HOME/rustspace/index.db`. |
| `RUSTSPACE_LEGACY_STORE` | Legacy store path; defaults to `$XDG_DATA_HOME/rustspace/skillrouter.db`. |
| `RUSTSPACE_EVOLUTION_EVIDENCE_DB_PATH` | Evidence DB path; defaults beside the legacy store as `evidence.db`. |
| `RUSTSPACE_EVOLUTION_STORAGE_ROOT` | Evolution artifacts root; appends `.openspace/evolution` to the configured value. |
| `EMBEDDING_BASE_URL` | Embedding API base URL; defaults to empty. |
| `EMBEDDING_MODEL` | Embedding model; defaults to empty. |
| `EMBEDDING_API_KEY` | Embedding API key; defaults to empty. |
| `RUSTSPACE_MCP_ADDR` | MCP listener; defaults to `127.0.0.1:8081`. |
| `RUSTSPACE_DASHBOARD_ADDR` | Dashboard listener; defaults to `127.0.0.1:7788`. |
| `RUSTSPACE_DASHBOARD_DIST` | Optional frontend `dist` directory; unset disables built frontend serving. |
| `RUSTSPACE_LLM_URL`, `RUSTSPACE_LLM_MODEL`, `RUSTSPACE_LLM_KEY` | Chat endpoint, model, and bearer key; each defaults to empty. |

## Output and exit status

Commands send normal results to stdout. Diagnostics from `anyhow` and per-action refusal messages go to stderr; tracing output follows the configured tracing subscriber and `RUST_LOG` filter (default `info`). The CLI does not define custom numeric exit codes: successful completion returns status 0, and a propagated error returns nonzero. `evolve --auto` returns nonzero when any step or apply failed; `--auto --watch` keeps running instead. Long-running server commands keep running until a server task exits or fails.

Unknown commands print the accepted command names in an error. See [Evolution](EVOLUTION.md) for admission and apply behavior, and [HTTP API](HTTP_API.md) for dashboard endpoints.
