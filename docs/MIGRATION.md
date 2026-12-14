English | [简体中文](zh/MIGRATION.md) | [Русский](ru/MIGRATION.md)

# Migration from Python OpenSpace

RustSpace is the Rust implementation of OpenSpace. The original project is by Data Intelligence Lab@HKU and is licensed under MIT; see the repository `NOTICE` and `LICENSE`.

## Retained behavior

RustSpace retains local skill indexing and hybrid search, the MCP tool surface, dashboard API and views, task trajectories, outcome analysis, evidence-backed evolution, and compatibility access to the existing `skillrouter.db` registry. The legacy store is read and written by selected paths; it is not the Rust search index. The index defaults to a separate `index.db` so independent writers do not contend on one database.

## Not ported

Cloud settings are available: eighteen actions work against the endpoint set in `RUSTSPACE_CLOUD_URL`, which you supply — no address is built in, the API key is optional, and the client speaks both `http://` and `https://`, verifying TLS certificates against the Mozilla roots compiled into the binary. Ported: the account and agent-key calls (`register_user`, `login_user`, `bootstrap_agent_key`, `list_agents`, `create_agent`, `rotate_agent_key`, `auth_me`), the key check, package recall and pull, the package tree (`package_root`, `package_children`, `domain_index`), the skill search, the skill detail, the skill and package bundle import, and the skill upload. The local mapping store is also ported: imports write the original client's `skill_cloud_bindings` rows into the legacy store, which is the same table and schema the Python client keeps in `PROJECT_ROOT/.openspace/openspace.db` — set `RUSTSPACE_LEGACY_STORE` to that file and both clients read each other's bindings. With a binding in place a `fix` or `derive` upload resolves its parents and sends `requested_parent_cloud_skill_ids`; without one it still stops with `CLOUD_PARENT_IDS_UNRESOLVED`. Still missing: telemetry, the server-side upload-placement read (`subtree-for-upload`), the flow-level account orchestration (register-or-reuse, saving a key to a credentials file, post-bootstrap verification), the `skill_local_classifications` and `package_cache` tables, and the `.cloud_skill.json`/`.upload_meta.json` sidecars. Local taxonomy/placement actions and their richer cloud flows are also incomplete. The Python TUI, Python API, and original benchmark suite are not provided as RustSpace equivalents. The parity harness in this repository is a separate comparison tool, not a port of the full benchmark suite.

## Configuration names

For renamed settings, `RUSTSPACE_<suffix>` replaces `SKILLROUTER_<suffix>`. The old name remains a fallback when the new name is absent and emits a deprecation warning; the new name takes precedence. Examples: `SKILLROUTER_DIRS` → `RUSTSPACE_DIRS`, `SKILLROUTER_DB` → `RUSTSPACE_DB`, and `SKILLROUTER_MCP_TOKEN` → `RUSTSPACE_MCP_TOKEN`. Embedding settings remain `EMBEDDING_BASE_URL`, `EMBEDDING_MODEL`, and `EMBEDDING_API_KEY`; `HOME`, `XDG_DATA_HOME`, and `RUST_LOG` are also unchanged system inputs.

## Data and behavior differences

The default legacy store is `$XDG_DATA_HOME/rustspace/skillrouter.db`; set `RUSTSPACE_LEGACY_STORE` to the existing Python store path to preserve registry and trajectory access. When upgrading from a version before the rebrand, if the `rustspace` data directory does not exist yet and `skillrouter` does, RustSpace keeps using the old directory; set the `RUSTSPACE_*` paths explicitly to move the data. The default Rust search index is a separate `$XDG_DATA_HOME/rustspace/index.db`; run `rustspace index` to build it from configured skill roots. Evolution evidence defaults beside the legacy store as `evidence.db`.

RustSpace skips symlinks during indexing, requires explicit indexing after skill changes, caps search results, and stages evolution changes for explicit apply. Cloud calls go only to the address you set in `RUSTSPACE_CLOUD_URL`, and only in `RUSTSPACE_CLOUD_MODE=live`. Review listener authentication and bind defaults before migration; an unset MCP token leaves MCP unauthenticated.

## Setting-name map

The configuration loader checks `RUSTSPACE_<suffix>` first and reads the old `SKILLROUTER_<suffix>` name only when the new name is absent. A legacy read emits a deprecation warning. The following table covers settings with corresponding prefixed names used by RustSpace; embedding and standard process environment names remain unchanged.

| Old name | New name | Purpose |
|---|---|---|
| `SKILLROUTER_DIRS` | `RUSTSPACE_DIRS` | Skill root list |
| `SKILLROUTER_DB` | `RUSTSPACE_DB` | Search index path |
| `SKILLROUTER_LEGACY_STORE` | `RUSTSPACE_LEGACY_STORE` | Existing OpenSpace registry path |
| `SKILLROUTER_EVOLUTION_EVIDENCE_DB_PATH` | `RUSTSPACE_EVOLUTION_EVIDENCE_DB_PATH` | Evidence database path |
| `SKILLROUTER_EVOLUTION_STORAGE_ROOT` | `RUSTSPACE_EVOLUTION_STORAGE_ROOT` | Evolution artifact root |
| `SKILLROUTER_MCP_ADDR` | `RUSTSPACE_MCP_ADDR` | MCP listener |
| `SKILLROUTER_MCP_TOKEN` | `RUSTSPACE_MCP_TOKEN` | MCP bearer token |
| `SKILLROUTER_MCP_INTERNAL_ADDR` | `RUSTSPACE_MCP_INTERNAL_ADDR` | Optional internal listener |
| `SKILLROUTER_MCP_ALLOWED_HOSTS` | `RUSTSPACE_MCP_ALLOWED_HOSTS` | Additional accepted Host values |
| `SKILLROUTER_W_LEX` | `RUSTSPACE_W_LEX` | Lexical ranking weight |
| `SKILLROUTER_DASHBOARD_ADDR` | `RUSTSPACE_DASHBOARD_ADDR` | Dashboard listener |
| `SKILLROUTER_DASHBOARD_DIST` | `RUSTSPACE_DASHBOARD_DIST` | Static frontend directory |
| `SKILLROUTER_DASHBOARD_AUTH` | `RUSTSPACE_DASHBOARD_AUTH` | Dashboard Basic auth |
| `SKILLROUTER_WORKFLOW_ROOTS` | `RUSTSPACE_WORKFLOW_ROOTS` | Discoverable workflow roots |
| `SKILLROUTER_RECORDINGS_DIR` | `RUSTSPACE_RECORDINGS_DIR` | Task recordings directory |
| `SKILLROUTER_SESSION_ID` | `RUSTSPACE_SESSION_ID` | Intake idempotency scope |
| `SKILLROUTER_ANALYZE_RETRY_MINUTES` | `RUSTSPACE_ANALYZE_RETRY_MINUTES` | Stale analysis age |
| `SKILLROUTER_LLM_URL` | `RUSTSPACE_LLM_URL` | Chat endpoint |
| `SKILLROUTER_LLM_MODEL` | `RUSTSPACE_LLM_MODEL` | Chat model |
| `SKILLROUTER_LLM_KEY` | `RUSTSPACE_LLM_KEY` | Chat credential |
| `SKILLROUTER_PIDFILE` | `RUSTSPACE_PIDFILE` | Process metric PID file |

`EMBEDDING_BASE_URL`, `EMBEDDING_MODEL`, `EMBEDDING_API_KEY`, `HOME`, `XDG_DATA_HOME`, and `RUST_LOG` do not use the prefix mapping. Metrics rotation and evolution feature settings also have prefixed names; see [Configuration](CONFIGURATION.md) for the complete list.

## Transition procedure

1. Inventory the Python service's skill roots, `skillrouter.db`, evidence database, recording paths, listener addresses, and secrets without copying credentials into shell history or documentation.
2. Stop Python writers before taking consistent SQLite backups. Preserve the existing legacy store by setting `RUSTSPACE_LEGACY_STORE` to its path; confirm the Rust process can read and write it as required.
3. Set `RUSTSPACE_DIRS` to real directories, not only symlink entries. Configure index and evidence paths explicitly when using a non-default layout.
4. Review MCP and dashboard bind/authentication settings. An unset MCP token is unauthenticated; keep the listener private or configure authentication before exposure.
5. Run `rustspace init` if required by the deployment, then `rustspace index`. Verify indexed docs, embeddings where configured, and the dashboard's legacy `skill_records` rows.
6. Compare representative MCP searches with the parity harness and inspect its report. Confirm task events and recordings land in the expected store/directories.
7. Enable the index and metrics timers only after verifying their service paths and logs. Enable evolution drain only after reviewing its gates; it stages artifacts but never applies them.
8. Keep Python disabled until the Rust deployment passes health, search, data, and parity checks. Retain the Python executable and matching backups for rollback; do not let both generations write the same SQLite databases concurrently.

The original OpenSpace project is attributed to Data Intelligence Lab@HKU and distributed under the MIT license; retain the repository's `NOTICE` and `LICENSE` when redistributing derived work.
