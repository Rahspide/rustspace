English | [简体中文](../zh/SEARCH.md) | [Русский](../ru/SEARCH.md)

# Search and indexing

The index database is a derived search view. `rustspace index` walks each configured root, discovers `SKILL.md`, extracts frontmatter and body text, then updates `docs`, FTS5 tables, and embedding rows. It removes stale rows for files no longer found and reports scan, add, update, removal, embedding, and skipped-link counts.

## Stored representation

`docs` holds one active skill row: ID, display name, description, path, category, tags, content hash, and enabled/active flags. Its path is unique. `docs_fts` indexes `name`, `description`, and `category`; `docs_body_fts` indexes a body excerpt. Both use FTS5 with `porter unicode61`; `skill_id` is an unindexed association column.

The body FTS excerpt is capped at 4,000 characters. Document embeddings use the name, description, and up to 800 body characters. The vector is stored in `embeddings` as little-endian `f32` bytes with a dimension field. The index schema uses SQLite WAL, `synchronous=NORMAL`, and a 5,000 ms busy timeout.

The index (`index.db`) is separate from the OpenSpace-compatible registry (`skillrouter.db`). This prevents the Python/runtime writer and Rust index writer from contending on the same SQLite file. The indexer seeds missing `skill_records` rows in the legacy store from indexed docs after rebuilding; insertion is `OR IGNORE`, so it fills absent dashboard records without overwriting existing records. A seeding failure is logged and does not erase the index.

## Query and ranking

Search builds an FTS query from lowercased alphanumeric terms of at least two characters. Terms are quoted and prefix-matched, joined with `OR`. FTS5 BM25 ranks head and body matches separately; each set is normalized into 0..1, with the strongest match at 1. A flat BM25 set maps all its matches to 1.

The lexical feature is `min(1, head + 0.3 × body)`. The default final hybrid score is `0.85 × cosine + 0.1 × lexical + 0.2 × name_share`. `name_share` is the fraction of whole query words found in the skill name, from 0 to 1. The lexical weight comes from `RUSTSPACE_W_LEX` (legacy `SKILLROUTER_W_LEX` accepted), and must be finite and in 0..1; invalid values warn and use 0.1. The configured value is cached for the process lifetime.

When lexical results include at least 25 documents and at least one query term occurs in at most 25 head documents, the configured lexical weight applies. A non-lexical candidate is then excluded if cosine is below 0.35. Otherwise the lexical coefficient is reduced to 0.05 and no cosine floor is applied. This keeps common terms and queries with no corpus matches from suppressing semantic results.

Scores are not percentages. Cosine and normalized lexical values are each in 0..1; name precision is in 0..1. The weighted sum may exceed 1. Results sort descending and the requested limit is capped at 100; zero returns an empty list. Task execution uses a separate acceptance threshold of 0.40 for selecting a skill; do not treat that threshold as a search-result cutoff.

## Embeddings and fallback

Set `EMBEDDING_BASE_URL` and `EMBEDDING_MODEL` for an OpenAI-compatible embeddings endpoint; `EMBEDDING_API_KEY` is optional. The indexer creates vectors for documents that need them and refreshes stale/missing vectors during another `rustspace index` run. Reindex after changing endpoint/model so vectors share one representation. The query vector is requested at search time.

If the embedding endpoint is unset or query embedding fails, results use lexical matching. A document without a stored vector can still rank when it has a lexical match; nonmatching documents without vectors are omitted. If lexical results do not exist, available cosine scores still provide semantic search. If both embedding and lexical evidence are absent, there are no candidates to return.

## Roots and symbolic links

`RUSTSPACE_DIRS` is a comma-separated list of roots. Index traversal skips symbolic links and increments `skipped_symlinks`; it does not follow targets. This avoids loops and duplicate paths, including self-referential links in skill trees. Add the real target directory as a configured root when its linked entry must be indexed. The walker has a maximum depth of 12.

## Parity checks

The parity service invokes `tools/parity.py compare` with a golden baseline and MCP endpoint. It compares RustSpace results against captured reference results; inspect the generated report for pass, regression, or inconclusive outcomes. The timer and baseline locations are deployment-specific; review `deploy/rustspace-parity.service` and `.timer` before enabling. The parity harness tests comparative behavior; it does not alter index data or apply evolution actions.

## Operational checks

After changing a skill or applying an evolution artifact, run `rustspace index` or wait for the configured index timer. Confirm the counts and query the skill by a distinctive name. Check `docs`, FTS rows, and `embeddings` in `index.db` when results disagree with the source files. Check `skill_records` in the legacy store separately when the dashboard does not show indexed skills. Indexing and legacy seeding are distinct writes; inspect logs for the seed warning if the latter remains empty.

Configuration details and defaults: [Configuration](CONFIGURATION.md). Index ownership and query data flow: [Architecture](ARCHITECTURE.md). Troubleshooting: [Troubleshooting](TROUBLESHOOTING.md).
