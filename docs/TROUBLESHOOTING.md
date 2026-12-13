English | [简体中文](../zh/TROUBLESHOOTING.md) | [Русский](../ru/TROUBLESHOOTING.md)

# Troubleshooting

| Symptom | Checks |
|---|---|
| Search returns no skills | Confirm `RUSTSPACE_DIRS` points to real directories containing `SKILL.md`; run `rustspace index` and inspect counts/logs. Symlinks are skipped and counted. |
| MCP returns 401 | Send `Authorization: Bearer <token>` matching `RUSTSPACE_MCP_TOKEN`; check the client uses the correct listener and token value. `/healthz` does not require auth. |
| MCP fails on Host validation | Check the HTTP Host header and add the expected host to `RUSTSPACE_MCP_ALLOWED_HOSTS`. |
| Dashboard returns 401/403 | Check `RUSTSPACE_DASHBOARD_AUTH` syntax (`user:password`) and credentials. Health is exempt from dashboard auth. A malformed setting fails closed. |
| Model request times out | Check chat/embedding endpoint reachability, model name, authentication, and server logs. HTTP calls have bounded socket timeouts; the analyzer has a bounded model wait. |
| Search is lexical-only | Verify `EMBEDDING_BASE_URL`, `EMBEDDING_MODEL`, and optional API key. Check index logs for embedding failures and run indexing to fill or refresh embeddings. |
| Disk usage grows | Inspect `index.db`, legacy store, `evidence.db`, evolution staging, workflow recordings, and rotated metrics files. Configure metrics rotation and retention. Back up before removing data. |
| No dashboard frontend | Build the frontend and set `RUSTSPACE_DASHBOARD_DIST` to an existing `dist` directory. |
| Evolution candidate stays blocked | Inspect its evidence packet, admission decision, required evidence, validation, and blocked reason in the dashboard/API. `evolve --drain` retries stale analyses; it does not apply. |

## Logs

RustSpace uses tracing with `RUST_LOG` and defaults to `info`. Service deployments write logs to their service manager journal; inspect the unit's output for startup, indexing, model, and MCP errors. For metrics history use `rustspace metrics --out PATH`; its configured rotation bounds retained output.
