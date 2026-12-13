English | [简体中文](../zh/CLI.md) | [Русский](../ru/CLI.md)

# CLI reference

The executable is `rustspace`; Cargo runs it with `cargo run -- <command>`. With no command, it starts `serve`.

| Command | Flags | Behavior |
|---|---|---|
| `init` | `--store PATH`, `--evidence PATH` | Idempotently provisions registry and evidence schemas. |
| `index` | `--quiet` | Rebuilds the search index; normal mode prints JSON statistics. Quiet mode prints only a changed-index summary. |
| `search <query>` | `--limit N`, `--json` | Searches indexed skills; default limit is 10. JSON emits the `SearchResponse`; text mode prints score and name. |
| `serve` | — | Starts MCP and dashboard listeners. |
| `serve-mcp` | — | Starts MCP only. |
| `serve-dashboard` | — | Starts dashboard only. |
| `metrics` | `--statsd HOST:PORT`, `--out PATH` | Prints Prometheus text; optional UDP StatsD output and timestamped rotating file append. |
| `evolution` | `--limit N`, `--dry-run` | Drains analyzer suggestions into evolution intake; default limit 100. Dry run only counts. |
| `evolve` | `--drain`, `--limit N`, `--apply ID\|all`, `--admit ID\|all`, `--source-validated` | Re-analyzes stale entries and drains/ authors candidates, explicitly admits candidates, or applies staged action(s). Default limit 100. |

Examples:

```sh
rustspace init
rustspace index
rustspace search "debug a flaky test" --limit 5 --json
rustspace evolution --dry-run --limit 20
rustspace evolve --drain
rustspace evolve --apply ACTION_ID
```

`--source-validated` applies only with `--admit`; it is an operator assertion. `evolve --drain` stages work but never applies it. Unknown commands and invalid flags fail with an error. See [Evolution](EVOLUTION.md) for admission and apply safety.
