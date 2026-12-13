English | [简体中文](../zh/SEARCH.md) | [Русский](../ru/SEARCH.md)

# Search and indexing

The indexer scans configured roots for `SKILL.md`, extracts metadata and body text, and stores searchable rows plus embedding bytes in the separate index database. It refreshes SQLite FTS5 lexical data and embeddings during `rustspace index`. Only actual files are traversed: symbolic links are skipped and counted as `skipped_symlinks` to avoid loops and duplicate paths. Add the real target directory to `RUSTSPACE_DIRS` when the skill is reachable only through a link.

## Ranking

Search combines cosine similarity, lexical BM25, and exact-name precision. The cosine coefficient is `0.85`; the lexical coefficient defaults to `0.1` and is configurable with `RUSTSPACE_W_LEX` in the range 0–1; exact precision contributes `0.2`. The lexical feature combines title/head matching and body matching, with body multiplied by `0.3`. A lexical match gives the full lexical weight; without lexical match, lexical influence is reduced to `0.05` of that weight. A non-lexical candidate below cosine `0.35` is excluded when lexical matches exist. Results are ordered by score; the API/MCP cap is 100 results.

When lexical candidates do not exist, cosine ranking remains available rather than returning an empty list. Invalid lexical-weight values fall back to `0.1` with a warning.

## Embeddings

Configure `EMBEDDING_BASE_URL`, `EMBEDDING_MODEL`, and optionally `EMBEDDING_API_KEY` for the OpenAI-compatible embedding service. Missing or unavailable embeddings trigger lexical-only search. Index rebuilds calculate embeddings for documents needing them; running `rustspace index` again refreshes the index and fills missing or stale embeddings. Model and endpoint changes require reindexing to make stored vectors consistent.

Use the index command's output and logs to inspect scanned, added, updated, removed, embedded, and skipped-symlink counts. A skill created or changed by evolution apply remains absent from search until reindexing.
