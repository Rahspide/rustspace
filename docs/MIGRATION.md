English | [简体中文](../zh/MIGRATION.md) | [Русский](../ru/MIGRATION.md)

# Migration from Python OpenSpace

RustSpace is the Rust implementation of OpenSpace. The original project is by Data Intelligence Lab@HKU and is licensed under MIT; see the repository `NOTICE` and `LICENSE`.

## Retained behavior

RustSpace retains local skill indexing and hybrid search, the MCP tool surface, dashboard API and views, task trajectories, outcome analysis, evidence-backed evolution, and compatibility access to the existing `skillrouter.db` registry. The legacy store is read and written by selected paths; it is not the Rust search index. The index defaults to a separate `index.db` so independent writers do not contend on one database.

## Not ported

The cloud skill catalog and cloud authentication/upload are unavailable. MCP compatibility tools return explicit unavailable errors. Local taxonomy/placement actions and their richer cloud flows are also incomplete. The Python TUI, Python API, and original benchmark suite are not provided as RustSpace equivalents. The parity harness in this repository is a separate comparison tool, not a port of the full benchmark suite.

## Configuration names

For renamed settings, `RUSTSPACE_<suffix>` replaces `SKILLROUTER_<suffix>`. The old name remains a fallback when the new name is absent and emits a deprecation warning; the new name takes precedence. Examples: `SKILLROUTER_DIRS` → `RUSTSPACE_DIRS`, `SKILLROUTER_DB` → `RUSTSPACE_DB`, and `SKILLROUTER_MCP_TOKEN` → `RUSTSPACE_MCP_TOKEN`. Embedding settings remain `EMBEDDING_BASE_URL`, `EMBEDDING_MODEL`, and `EMBEDDING_API_KEY`; `HOME`, `XDG_DATA_HOME`, and `RUST_LOG` are also unchanged system inputs.

## Data and behavior differences

The default legacy store is `$XDG_DATA_HOME/rustspace/skillrouter.db`; set `RUSTSPACE_LEGACY_STORE` to the existing Python store path to preserve registry and trajectory access. The default Rust search index is a separate `$XDG_DATA_HOME/rustspace/index.db`; run `rustspace index` to build it from configured skill roots. Evolution evidence defaults beside the legacy store as `evidence.db`.

RustSpace skips symlinks during indexing, requires explicit indexing after skill changes, caps search results, and stages evolution changes for explicit apply. Cloud calls do not contact a cloud service. Review listener authentication and bind defaults before migration; an unset MCP token leaves MCP unauthenticated.
