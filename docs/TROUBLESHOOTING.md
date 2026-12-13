English | [简体中文](../zh/TROUBLESHOOTING.md) | [Русский](../ru/TROUBLESHOOTING.md)

# Troubleshooting

| Symptom | Checks |
|---|---|
| Search returns no skills | Check `RUSTSPACE_DIRS`, real `SKILL.md` files, then run `rustspace index`; inspect scanned/added counts. Symlink entries are skipped. |
| A known skill is absent after index | Check whether its file path is reachable beneath a configured root and whether it is a symlink. Add the real target root and reindex. |
| Search finds names but misses body terms | Confirm the terms occur within the indexed body excerpt and inspect FTS rows in `index.db`; body FTS indexes a bounded excerpt. |
| Search returns irrelevant tail results | Check whether the query is common and whether embeddings are available. Rare-term gating and the 0.35 cosine floor apply only when lexical evidence qualifies. |
| Search ranking changed after weight edit | Verify `RUSTSPACE_W_LEX` is finite and between 0 and 1; restart the process because the value is cached once. |
| Search returns more than a requested cap | Search caps results at 100; inspect client behavior and route-specific defaults. |
| Dashboard has no skills on a fresh install | Confirm index completed, then inspect legacy-store seeding logs and `skill_records`; index rows and dashboard registry rows are in separate databases. |
| Search uses lexical-only ranking | Verify `EMBEDDING_BASE_URL`, `EMBEDDING_MODEL`, optional API key, index vectors, and service logs. Reindex to fill missing/stale document embeddings. |
| Index reports skipped symlinks | Configure the real target directory as a root; traversal intentionally does not follow links. |
| MCP returns 401 | Send `Authorization: Bearer <token>` matching `RUSTSPACE_MCP_TOKEN`; check the client uses the correct listener and token value. `/healthz` does not require auth. |
| MCP rejects Host header | Check the HTTP Host value and add the expected host to `RUSTSPACE_MCP_ALLOWED_HOSTS`; inspect service logs for rejection details. |
| MCP connects but a tool is unavailable | Check whether the tool is a cloud-compatibility operation; RustSpace does not contact the cloud service. Read the returned unavailable error. |
| MCP listener is unreachable | Confirm `RUSTSPACE_MCP_ADDR`, service state, bind address, and port ownership. A loopback listener is not reachable from another host. |
| Internal MCP listener is exposed | Check `RUSTSPACE_MCP_INTERNAL_ADDR` and host bindings; this listener has no authentication. Bind only on a trusted interface or unset it. |
| MCP fails on Host validation | Check the HTTP Host header and add the expected host to `RUSTSPACE_MCP_ALLOWED_HOSTS`. |
| Dashboard returns 401/403 | Check `RUSTSPACE_DASHBOARD_AUTH` syntax (`user:password`) and credentials. Health is exempt from dashboard auth. A malformed setting fails closed. |
| Dashboard API shows no data | Confirm it points at the expected legacy store and that `skill_records` exists; check index seed logs after a fresh index. |
| Dashboard has no frontend assets | Build the frontend and set `RUSTSPACE_DASHBOARD_DIST` to an existing `dist` directory; verify the service user can read it. |
| Dashboard works locally but not remotely | Check `RUSTSPACE_DASHBOARD_ADDR` and reverse-proxy/host binding. The default binds loopback and cannot accept remote connections directly. |
| Model request times out | Check chat/embedding endpoint reachability, model name, authentication, and server logs. HTTP calls have bounded socket timeouts; the analyzer has a bounded model wait. |
| Evolution candidate remains blocked | Inspect its evidence packet, admission decision, required evidence, validation, and blocked reason in dashboard/API. Do not bypass type-specific gates. |
| Evolution drain creates no staged file | Check pending candidate state, admission outcome, authoring logs, and configured evolution root; drain only authors eligible candidates. |
| Evolution apply refuses a candidate | Compare the current target with the recorded base hash and inspect validation/action records. Re-author or re-triage against current evidence; do not force stale content. |
| Apply succeeded but search is stale | Run `rustspace index`; apply changes files but does not refresh the derived index. |
| Analysis retry does not run | Check row age against `RUSTSPACE_ANALYZE_RETRY_MINUTES`, task report persistence, model endpoint, and `evolve --drain` output. |
| Search is lexical-only | Verify `EMBEDDING_BASE_URL`, `EMBEDDING_MODEL`, and optional API key. Check index logs for embedding failures and run indexing to fill or refresh embeddings. |
| Disk usage grows | Inspect `index.db`, legacy store, `evidence.db`, evolution staging, workflow recordings, and rotated metrics files. Configure metrics rotation and retention. Back up before removing data. |
| Metrics output is missing | Check the service arguments for `--out`, target directory permissions, timer activation, and journal output. Metrics without `--out` are not appended to a local history file. |
| Metrics files exceed expected retention | Inspect `RUSTSPACE_METRICS_LOG_MAX_BYTES` and `RUSTSPACE_METRICS_LOG_KEEP`; rotation is applied when appending the next block. |
| Parity run is inconclusive | Check baseline/report paths, MCP endpoint availability, fixture validity, and parity service logs. An inconclusive result does not establish parity. |
| Timer runs but action has no effect | Inspect the paired `.service` `ExecStart`, environment, user, and working paths; timers only activate the configured service command. |
| No dashboard frontend | Build the frontend and set `RUSTSPACE_DASHBOARD_DIST` to an existing `dist` directory. |
| Evolution candidate stays blocked | Inspect its evidence packet, admission decision, required evidence, validation, and blocked reason in the dashboard/API. `evolve --drain` retries stale analyses; it does not apply. |

## Logs

RustSpace uses tracing with `RUST_LOG` and defaults to `info`. Service deployments write logs to their service manager journal; inspect the unit's output for startup, indexing, model, and MCP errors. For metrics history use `rustspace metrics --out PATH`; its configured rotation bounds retained output.

## Persistence and runtime checks

For every issue, capture the command, exit status, service log excerpt, and database/path being inspected. Do not repair by deleting state before a backup; the index is rebuildable, while task history and evidence are not.

| Symptom | Cause | Check | Action |
|---|---|---|---|
| `rustspace index` cannot open the database | Parent directory is missing or not writable | Inspect `RUSTSPACE_DB`, directory permissions, and index logs | Create/authorize the configured data directory, then rerun indexing |
| SQLite reports a lock or busy error | Another writer is using the store | Check active RustSpace and Python processes and their database paths | Serialize writers, wait for the owner to finish, then retry |
| Dashboard inventory differs from search | Search and dashboard read different databases | Compare configured index path with legacy-store path and inspect both | Correct the path configuration or rerun index to seed missing legacy records |
| Search result is present but task execution rejects it | Search score is below task selection threshold | Inspect returned score and `MIN_SCORE` behavior in skill logs | Improve query specificity or skill metadata; do not lower thresholds without parity evidence |
| Reindex reports parse or file errors | Malformed frontmatter, unreadable file, or invalid root | Inspect the named file and command logs | Correct file metadata/permissions and rerun index |
| Embedding vectors disagree after model change | Stored document vectors use an earlier model | Check configured endpoint/model and embedding dimensions | Reindex documents with the selected model before comparing ranking |
| Evolution evidence preview is unavailable | Referenced path is outside allowed preview roots or no longer exists | Inspect reference path and `RUSTSPACE_EVOLUTION_ALLOWED_READ_ROOTS` | Add only an intended readable root or restore the referenced source |
| Recording is missing from dashboard | Recording root differs from dashboard discovery roots | Compare `RUSTSPACE_RECORDINGS_DIR` and `RUSTSPACE_WORKFLOW_ROOTS` | Point discovery at the intended directory and verify filesystem permissions |
| Apply cannot write in container | Skill mount is read-only | Inspect Compose volume mode and apply execution location | Apply from a controlled native process or intentionally configure scoped writable access |
| Restored file does not match action history | File backup and DB snapshots came from different points in time | Compare action timestamps, base hash, and backup timestamp | Restore a consistent file/database set, then rebuild the index |
| Scheduled unit keeps using old settings | Service manager retained old unit environment or executable path | Inspect installed unit, environment file, and process command line | Reload service-manager configuration and restart the intended unit using local deployment procedure |
