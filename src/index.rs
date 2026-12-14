//! Index building: scan skill directories, parse `SKILL.md`, keep the FTS5
//! table and the embedding matrix in sync.
//!

use crate::config::Config;
use anyhow::{Context, Result};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, RootCertStore};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::net::{IpAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// Hard cap so a symlink loop cannot spin the walker forever.
const MAX_DEPTH: usize = 12;
/// Characters of the body that reach the embedding model.
/// Body characters that reach the embedding model. Matches the live pipeline
/// (`SKILL_EMBEDDING_MAX_CHARS = 800` in openspace/skill_engine/skill_ranker.py),
/// so vectors stay comparable with the captured golden set.
const EMBED_CHARS: usize = 800;

/// Characters of the body that reach the body FTS table. Enough to catch a
/// skill whose frontmatter says nothing but whose body names the tool.
const BODY_FTS_CHARS: usize = 4000;

/// The lexical document shape the live pipeline indexes: name, description and
/// category in one FTS row; the body in a second, lower-weighted one.
const HEAD_FTS: &str =
    "fts5(skill_id UNINDEXED, name, description, category, tokenize='porter unicode61')";
const BODY_FTS: &str = "fts5(skill_id UNINDEXED, body, tokenize='porter unicode61')";

const SCHEMA: &str = r#"
PRAGMA journal_mode=WAL;
PRAGMA synchronous=NORMAL;
PRAGMA busy_timeout=5000;
CREATE TABLE IF NOT EXISTS docs (
  skill_id TEXT PRIMARY KEY, name TEXT NOT NULL, description TEXT NOT NULL,
  path TEXT NOT NULL UNIQUE, category TEXT NOT NULL DEFAULT '',
  local_category_path TEXT NOT NULL DEFAULT '', tags_json TEXT NOT NULL DEFAULT '[]',
  total_selections INTEGER NOT NULL DEFAULT 0, completion_rate REAL NOT NULL DEFAULT 0,
  effective_rate REAL NOT NULL DEFAULT 0, is_active INTEGER NOT NULL DEFAULT 1,
  enabled INTEGER NOT NULL DEFAULT 1, content_hash TEXT NOT NULL, body TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS embeddings (skill_id TEXT PRIMARY KEY, dim INTEGER NOT NULL, vec BLOB NOT NULL);
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
"#;

#[derive(Debug, Default, Clone, serde::Serialize)]
pub struct IndexStats {
    pub scanned: usize,
    pub added: usize,
    pub updated: usize,
    pub removed: usize,
    pub embedded: usize,
    pub embedded_cached: usize,
    /// Directory entries that were symlinks and therefore not indexed. Links
    /// are never followed (the tree has self-referential ones), so this is the
    /// count of what the sweep deliberately left out.
    pub skipped_symlinks: usize,
}

/// Open (creating if needed) the index database and its schema.
pub fn open(db_path: &Path) -> Result<rusqlite::Connection> {
    let conn = Connection::open(db_path)
        .with_context(|| format!("open index db {}", db_path.display()))?;
    conn.busy_timeout(Duration::from_millis(5000))?;
    conn.execute_batch(SCHEMA).context("create index schema")?;
    ensure_fts(&conn).context("migrate fts schema")?;
    Ok(conn)
}

/// The file a skill actually lives in. The registry row is written by whatever
/// host imported the skill and may name a tree this one does not have
/// (`/home/opencode/optional-skills/...` vs `.local/optional-skills/...`), so
/// the recorded path is used only when it reads; the index records what the
/// sweep found, tried by id first and by name second.
pub fn skill_file(
    index_db: Option<&Path>,
    skill_id: &str,
    name: &str,
    recorded: &str,
) -> Option<PathBuf> {
    let recorded = skill_md(recorded);
    if recorded.is_file() {
        return Some(recorded);
    }
    let index_db = index_db.filter(|path| path.is_file())?;
    let conn = open(index_db).ok()?;
    let path: String = conn
        .query_row(
            "SELECT path FROM docs WHERE skill_id = ?1 OR name = ?2
              ORDER BY (skill_id = ?1) DESC LIMIT 1",
            params![skill_id, name],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten()?;
    let live = skill_md(&path);
    live.is_file().then_some(live)
}

/// A registry path is either the file or the skill directory it sits in.
fn skill_md(path: &str) -> PathBuf {
    let path = Path::new(path);
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
    {
        path.to_path_buf()
    } else {
        path.join("SKILL.md")
    }
}

/// Self-healing FTS schema: an index built by an older binary keeps its rows in
/// `docs`, so a shape mismatch only means drop, recreate and repopulate. No
/// re-embedding — the vectors are untouched.
fn ensure_fts(conn: &Connection) -> Result<()> {
    let head_ok = table_sql(conn, "docs_fts").is_some_and(|sql| sql.contains("category"));
    if !head_ok {
        conn.execute_batch(&format!(
            "DROP TABLE IF EXISTS docs_fts;
             CREATE VIRTUAL TABLE docs_fts USING {HEAD_FTS};"
        ))?;
        conn.execute(
            "INSERT INTO docs_fts (skill_id, name, description, category)
             SELECT skill_id, name, description, category FROM docs",
            [],
        )?;
        tracing::info!("docs_fts reshaped, repopulated from docs");
    }
    if table_sql(conn, "docs_body_fts").is_none() {
        conn.execute_batch(&format!(
            "DROP TABLE IF EXISTS docs_body_fts;
             CREATE VIRTUAL TABLE docs_body_fts USING {BODY_FTS};"
        ))?;
        conn.execute(
            &format!(
                "INSERT INTO docs_body_fts (skill_id, body)
                 SELECT skill_id, substr(body, 1, {BODY_FTS_CHARS}) FROM docs"
            ),
            [],
        )?;
        tracing::info!("docs_body_fts created, repopulated from docs");
    }
    Ok(())
}

fn table_sql(conn: &Connection, name: &str) -> Option<String> {
    conn.query_row(
        "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = ?1",
        [name],
        |r| r.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
}

/// Rebuild/refresh the index from the skill directories. Incremental: files
/// whose sha256 is unchanged keep their FTS row and embedding.
pub fn rebuild(cfg: &Config, conn: &mut rusqlite::Connection) -> Result<IndexStats> {
    let mut stats = IndexStats::default();

    let mut files = Vec::new();
    let mut skipped_symlinks = 0usize;
    for dir in &cfg.skill_dirs {
        walk(dir, 0, &mut files, &mut skipped_symlinks);
    }
    files.sort();
    files.dedup();
    stats.scanned = files.len();
    stats.skipped_symlinks = skipped_symlinks;

    // path -> content_hash of everything already indexed
    let existing: HashMap<String, String> = {
        let mut stmt = conn.prepare("SELECT path, content_hash FROM docs")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    let mut embedded_ids: HashSet<String> = {
        let mut stmt = conn.prepare("SELECT skill_id FROM embeddings")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };

    let legacy = match cfg.legacy_store.as_deref() {
        Some(path) => match load_legacy(path) {
            Ok(legacy) => legacy,
            Err(err) => {
                tracing::warn!(%err, "legacy store unreadable, flags default to active");
                Legacy::default()
            }
        },
        None => Legacy::default(),
    };

    let mut seen: HashSet<String> = HashSet::with_capacity(files.len());

    for (n, file) in files.iter().enumerate() {
        let raw = match std::fs::read(file) {
            Ok(bytes) => bytes,
            Err(err) => {
                tracing::warn!(path = %file.display(), %err, "unreadable SKILL.md, skipped");
                continue;
            }
        };
        let hash = sha256_hex(&raw);
        let path = file.to_string_lossy().to_string();
        seen.insert(path.clone());

        let rec = legacy.get(&path);
        let enrichment = Enrichment::from(rec);

        if existing.get(&path) == Some(&hash) {
            // Content unchanged: keep the FTS row and the vector, but refresh
            // the flags/counters, which move independently of the file. The
            // category also reaches the lexical index, so a changed category
            // rewrites the FTS row (no re-embedding).
            let old_category: String = conn
                .query_row("SELECT category FROM docs WHERE path = ?1", [&path], |r| {
                    r.get(0)
                })
                .unwrap_or_default();
            conn.execute(
                "UPDATE docs SET category = ?2, local_category_path = ?3,
                     total_selections = ?4, completion_rate = ?5, effective_rate = ?6,
                     is_active = ?7, enabled = ?8
                 WHERE path = ?1",
                params![
                    path,
                    enrichment.category,
                    enrichment.local_category_path,
                    enrichment.total_selections,
                    enrichment.completion_rate,
                    enrichment.effective_rate,
                    enrichment.is_active,
                    enrichment.enabled,
                ],
            )?;
            // Flags can flip a doc in or out of the active corpus; the body
            // FTS row is unchanged either way (the body is not re-read).
            let skill_id = conn
                .query_row("SELECT skill_id FROM docs WHERE path = ?1", [&path], |r| {
                    r.get::<_, String>(0)
                })
                .unwrap_or_default();
            if old_category != enrichment.category && !skill_id.is_empty() {
                conn.execute(
                    "UPDATE docs_fts SET category = ?2 WHERE skill_id = ?1",
                    params![skill_id, enrichment.category],
                )?;
            }
            if embedded_ids.contains(&skill_id) {
                stats.embedded_cached += 1;
            } else if !skill_id.is_empty() && !cfg.embed_url.trim().is_empty() {
                let (name, description, body): (String, String, String) = conn.query_row(
                    "SELECT name, description, body FROM docs WHERE path = ?1",
                    [&path],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )?;
                match embed(cfg, &name, &description, &body) {
                    Ok(vec) => {
                        store_embedding(conn, &skill_id, &vec)?;
                        embedded_ids.insert(skill_id);
                        stats.embedded += 1;
                    }
                    Err(err) => {
                        tracing::warn!(skill = %skill_id, %err, "embedding failed, lexical only");
                    }
                }
            }
            continue;
        }

        let text = String::from_utf8_lossy(&raw);
        let parsed = parse_skill(&text);
        let dir_name = file
            .parent()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let skill_id = parsed
            .name
            .clone()
            .filter(|n| !n.trim().is_empty())
            .unwrap_or(dir_name);
        let name = parsed.name.clone().unwrap_or_else(|| skill_id.clone());
        let description = parsed.description.clone().unwrap_or_default();

        let Enrichment {
            is_active,
            enabled,
            category,
            local_category_path,
            total_selections,
            completion_rate,
            effective_rate,
        } = enrichment;

        // One row per path: drop the previous row (possibly under an older
        // skill_id) before re-inserting, so UNIQUE(path) and PK(skill_id) agree.
        let previous_id: Option<String> = conn
            .query_row("SELECT skill_id FROM docs WHERE path = ?1", [&path], |r| {
                r.get(0)
            })
            .optional()?;
        if let Some(previous_id) = &previous_id {
            conn.execute("DELETE FROM docs WHERE path = ?1", [&path])?;
            conn.execute("DELETE FROM docs_fts WHERE skill_id = ?1", [previous_id])?;
            conn.execute(
                "DELETE FROM docs_body_fts WHERE skill_id = ?1",
                [previous_id],
            )?;
            conn.execute("DELETE FROM embeddings WHERE skill_id = ?1", [previous_id])?;
            embedded_ids.remove(previous_id);
        }
        // Frontmatter names repeat across categories (9 pairs live). The name
        // stays the skill_id; a second copy takes `name-2` instead of
        // overwriting the first.
        let base_id = skill_id;
        let mut skill_id = base_id.clone();
        let mut suffix = 1;
        loop {
            let owner: Option<String> = conn
                .query_row(
                    "SELECT path FROM docs WHERE skill_id = ?1",
                    [&skill_id],
                    |r| r.get(0),
                )
                .optional()?;
            match owner {
                None => break,
                Some(owner) if owner == path => break,
                Some(_) => {
                    suffix += 1;
                    skill_id = format!("{base_id}-{suffix}");
                }
            }
        }
        conn.execute(
            "INSERT INTO docs (skill_id, name, description, path, category, local_category_path,
                 tags_json, total_selections, completion_rate, effective_rate, is_active, enabled,
                 content_hash, body)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, '[]', ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                skill_id,
                name,
                description,
                path,
                category,
                local_category_path,
                total_selections,
                completion_rate,
                effective_rate,
                is_active,
                enabled,
                hash,
                parsed.body,
            ],
        )?;
        conn.execute(
            "INSERT INTO docs_fts (skill_id, name, description, category) VALUES (?1, ?2, ?3, ?4)",
            params![skill_id, name, description, category],
        )?;
        conn.execute(
            "INSERT INTO docs_body_fts (skill_id, body) VALUES (?1, ?2)",
            params![skill_id, body_head(&parsed.body)],
        )?;

        if previous_id.is_some() {
            stats.updated += 1;
        } else {
            stats.added += 1;
        }

        // ponytail: sequential requests; ~70 ms each locally. Add a small
        // worker pool only if indexing grows past a few thousand skills.
        if cfg.embed_url.trim().is_empty() {
            conn.execute("DELETE FROM embeddings WHERE skill_id = ?1", [&skill_id])?;
            embedded_ids.remove(&skill_id);
        } else {
            match embed(cfg, &name, &description, &parsed.body) {
                Ok(vec) => {
                    store_embedding(conn, &skill_id, &vec)?;
                    embedded_ids.insert(skill_id.clone());
                    stats.embedded += 1;
                }
                Err(err) => {
                    tracing::warn!(skill = %skill_id, %err, "embedding failed, lexical only");
                    conn.execute("DELETE FROM embeddings WHERE skill_id = ?1", [&skill_id])?;
                    embedded_ids.remove(&skill_id);
                }
            }
        }

        if (n + 1) % 200 == 0 {
            tracing::info!(
                done = n + 1,
                total = files.len(),
                added = stats.added,
                updated = stats.updated,
                embedded = stats.embedded,
                "indexing"
            );
        }
    }

    for path in existing.keys() {
        if seen.contains(path) {
            continue;
        }
        let skill_id: Option<String> = conn
            .query_row("SELECT skill_id FROM docs WHERE path = ?1", [path], |r| {
                r.get(0)
            })
            .ok();
        conn.execute("DELETE FROM docs WHERE path = ?1", [path])?;
        if let Some(skill_id) = skill_id {
            conn.execute("DELETE FROM docs_fts WHERE skill_id = ?1", [&skill_id])?;
            conn.execute("DELETE FROM docs_body_fts WHERE skill_id = ?1", [&skill_id])?;
            conn.execute("DELETE FROM embeddings WHERE skill_id = ?1", [&skill_id])?;
            embedded_ids.remove(&skill_id);
        }
        stats.removed += 1;
    }

    conn.execute(
        "INSERT INTO meta (key, value) VALUES ('last_rebuild', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [chrono_stamp()],
    )?;

    // The dashboard lists skills from the legacy store, not from `docs`; on a
    // fresh install that store is empty. Best effort, like the legacy read: a
    // store that cannot be written must not fail the index.
    if let Err(err) = seed_legacy(cfg, conn) {
        tracing::warn!(%err, "skill_records not seeded from the index");
    }

    if stats.skipped_symlinks > 0 {
        // One line per rebuild, not one per link: the sweep runs every few
        // minutes and the count is what the operator needs.
        tracing::warn!(
            skipped_symlinks = stats.skipped_symlinks,
            "symlinks skipped, not indexed: links are never followed"
        );
    }
    tracing::info!(
        scanned = stats.scanned,
        added = stats.added,
        updated = stats.updated,
        removed = stats.removed,
        embedded = stats.embedded,
        cached = stats.embedded_cached,
        skipped_symlinks = stats.skipped_symlinks,
        "index rebuilt"
    );
    Ok(stats)
}

/// Copy indexed docs into `skill_records` so the dashboard has something to
/// list. A row is skipped when its path normalizes to one already in the store
/// (`seed_key`, not exact paths: the store was written inside the OpenSpace
/// container and the host tree names the same file differently) or when the
/// store already holds the same `name` under another path. Rows already
/// covered are left untouched, so a second run is a no-op.
fn seed_legacy(cfg: &Config, conn: &Connection) -> Result<usize> {
    let Some(path) = cfg.legacy_store.as_deref() else {
        return Ok(0);
    };
    crate::schema::init_store(path)
        .map_err(|e| anyhow::anyhow!("create store schema in {}: {e}", path.display()))?;
    let mut store = Connection::open(path)
        .with_context(|| format!("open legacy store for seeding {}", path.display()))?;
    store.busy_timeout(Duration::from_millis(5000))?;

    let mut known: HashSet<String> = HashSet::new();
    let mut named: HashSet<String> = HashSet::new();
    {
        let mut stmt = store.prepare("SELECT path, name FROM skill_records")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        for row in rows {
            let (path, name) = row?;
            known.insert(seed_key(&path));
            named.insert(name);
        }
    }

    let mut docs_stmt = conn.prepare(
        "SELECT skill_id, name, description, path, category, is_active, enabled,
                content_hash
         FROM docs ORDER BY skill_id",
    )?;
    let mut docs = docs_stmt.query([])?;

    let tx = store.transaction()?;
    let mut seeded = 0usize;
    let mut name_clashes = 0usize;
    while let Some(row) = docs.next()? {
        let skill_id: String = row.get(0)?;
        let name: String = row.get(1)?;
        let description: String = row.get(2)?;
        let doc_path: String = row.get(3)?;
        let category: String = row.get(4)?;
        let is_active: i64 = row.get(5)?;
        let enabled: i64 = row.get(6)?;
        let content_hash: String = row.get(7)?;
        if !known.insert(seed_key(&doc_path)) {
            continue;
        }
        // A different path under the same name is the same skill: the legacy
        // store already lists it, and a second row would either duplicate the
        // dashboard entry or trip the skill_id key.
        if named.contains(&name) {
            name_clashes += 1;
            continue;
        }
        // `docs` keeps no clock of its own. The SKILL.md mtime is when the file
        // landed on this host, which is what "first seen" means on a fresh
        // install, and it does not drift between rebuilds.
        let secs = std::fs::metadata(&doc_path)
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|age| age.as_secs() as i64)
            .unwrap_or_else(crate::store::now_secs);
        // `trust_state` and `lineage_created_at` carry no schema default
        // (`trusted` would be a lie for an imported record), so both are set
        // here; everything else falls back to the DDL.
        let inserted = tx.execute(
            "INSERT OR IGNORE INTO skill_records
                (skill_id, name, description, path, category, is_active, enabled,
                 trust_state, lineage_content_hash,
                 lineage_created_at, first_seen, last_updated)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'provisional', ?8,
                     strftime('%Y-%m-%dT%H:%M:%S', ?9, 'unixepoch'),
                     strftime('%Y-%m-%dT%H:%M:%S', ?9, 'unixepoch'),
                     strftime('%Y-%m-%dT%H:%M:%S', ?9, 'unixepoch'))",
            params![
                skill_id,
                name,
                description,
                doc_path,
                category,
                is_active,
                enabled,
                content_hash,
                secs,
            ],
        )?;
        // The name only counts as taken once its row is in: an ignored insert
        // (a skill_id the store already holds) must not hide a later skill.
        if inserted > 0 {
            named.insert(name);
        }
        seeded += inserted;
    }
    tx.commit()?;
    if seeded > 0 || name_clashes > 0 {
        tracing::info!(
            seeded,
            skipped_by_name = name_clashes,
            "skill_records seeded from the index"
        );
    }
    Ok(seeded)
}

// ---------------------------------------------------------------- scanning

fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>, skipped: &mut usize) {
    if depth > MAX_DEPTH {
        return;
    }
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        // The skill tree contains self-referential directory symlinks
        // (`super-code/c/c/c/...`); following them multiplies a skill into
        // thousands of paths and would corrupt the index. They are skipped, not
        // followed, and counted so the operator can see what the sweep left out.
        if file_type.is_symlink() {
            *skipped += 1;
            continue;
        }
        let path = entry.path();
        // Hidden entries are never skills: a half-copied `.ss-evolve-*` work
        // directory, `.git`, or an editor's temp tree. Skip the whole branch.
        if path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with('.'))
        {
            continue;
        }
        if file_type.is_dir() {
            walk(&path, depth + 1, out, skipped);
        } else if path.file_name().is_some_and(|n| n == "SKILL.md") {
            out.push(path);
        }
    }
}

/// First `BODY_FTS_CHARS` characters of a body; the FTS index only needs the
/// opening, which is where a skill names its tools.
fn body_head(body: &str) -> String {
    body.chars().take(BODY_FTS_CHARS).collect()
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

#[derive(Debug, Default)]
struct Parsed {
    name: Option<String>,
    description: Option<String>,
    body: String,
}

/// Frontmatter reader. Handles quoted scalars, `>` / `|` block scalars and
/// plain indented continuation lines; unknown keys are ignored.
fn parse_skill(raw: &str) -> Parsed {
    let lines: Vec<&str> = raw.lines().collect();
    let unterminated = Parsed {
        name: None,
        description: None,
        body: raw.trim_end().to_string(),
    };
    if lines.first().map(|l| l.trim()) != Some("---") {
        return unterminated;
    }
    let Some(end) = lines
        .iter()
        .enumerate()
        .skip(1)
        .find(|(_, l)| l.trim() == "---")
        .map(|(i, _)| i)
    else {
        return unterminated;
    };

    let body = lines[end + 1..].join("\n").trim().to_string();
    let mut map: HashMap<String, String> = HashMap::new();
    let mut key: Option<String> = None;
    let mut value = String::new();

    for line in &lines[1..end] {
        let indented = line.starts_with(' ') || line.starts_with('\t');
        if indented || line.trim().is_empty() {
            if key.is_some() {
                let piece = line.trim();
                if !piece.is_empty() {
                    if !value.is_empty() {
                        value.push(' ');
                    }
                    value.push_str(piece);
                }
            }
            continue;
        }
        if let Some(k) = key.take() {
            map.insert(k, value.clone());
        }
        value.clear();
        if let Some((k, v)) = line.split_once(':') {
            let v = v.trim();
            if !is_block_marker(v) {
                value.push_str(&unquote(v));
            }
            key = Some(k.trim().to_string());
        }
    }
    if let Some(k) = key.take() {
        map.insert(k, value);
    }

    Parsed {
        name: map.get("name").cloned().filter(|s| !s.trim().is_empty()),
        description: map
            .get("description")
            .cloned()
            .filter(|s| !s.trim().is_empty()),
        body,
    }
}

fn is_block_marker(v: &str) -> bool {
    let mut chars = v.chars();
    match chars.next() {
        Some('>') | Some('|') => chars.all(|c| c == '-' || c == '+' || c.is_ascii_digit()),
        _ => false,
    }
}

fn unquote(v: &str) -> String {
    let bytes = v.as_bytes();
    if bytes.len() >= 2 {
        let (first, last) = (bytes[0], bytes[bytes.len() - 1]);
        if (first == b'"' && last == b'"') || (first == b'\'' && last == b'\'') {
            return v[1..v.len() - 1].to_string();
        }
    }
    v.to_string()
}

fn chrono_stamp() -> String {
    // ponytail: no chrono dependency; seconds since epoch is enough for a
    // "when was the index last built" marker.
    match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => format!("unix:{}", d.as_secs()),
        Err(_) => "unix:0".to_string(),
    }
}

// ---------------------------------------------------------------- legacy db

#[derive(Debug, Clone)]
struct LegacyRecord {
    is_active: i64,
    enabled: i64,
    total_selections: i64,
    total_applied: i64,
    total_completions: i64,
    total_invocations: i64,
    category: String,
    local_category_path: String,
}

impl LegacyRecord {
    fn completion_rate(&self) -> f64 {
        if self.total_applied > 0 {
            self.total_completions as f64 / self.total_applied as f64
        } else {
            0.0
        }
    }

    fn effective_rate(&self) -> f64 {
        let denom = self.total_selections.max(self.total_invocations);
        if denom > 0 {
            self.total_completions as f64 / denom as f64
        } else {
            0.0
        }
    }
}

/// Legacy records, keyed by exact path and by the path tail below a skills
/// root. The store was written inside the OpenSpace container, where the same
/// tree lives at `/legacy/skills`; on the host it is
/// `~/.local/optional-skills`, so exact paths only ever match by accident.
/// Flags and counters that come from the legacy store, defaults when absent.
#[derive(Debug, Clone)]
struct Enrichment {
    is_active: i64,
    enabled: i64,
    category: String,
    local_category_path: String,
    total_selections: i64,
    completion_rate: f64,
    effective_rate: f64,
}

impl From<Option<&LegacyRecord>> for Enrichment {
    fn from(rec: Option<&LegacyRecord>) -> Self {
        match rec {
            Some(rec) => Self {
                is_active: rec.is_active,
                enabled: rec.enabled,
                category: rec.category.clone(),
                local_category_path: rec.local_category_path.clone(),
                total_selections: rec.total_selections,
                completion_rate: rec.completion_rate(),
                effective_rate: rec.effective_rate(),
            },
            None => Self {
                is_active: 1,
                enabled: 1,
                category: String::new(),
                local_category_path: String::new(),
                total_selections: 0,
                completion_rate: 0.0,
                effective_rate: 0.0,
            },
        }
    }
}

#[derive(Debug, Default)]
struct Legacy {
    by_path: HashMap<String, LegacyRecord>,
    by_key: HashMap<String, LegacyRecord>,
}

/// `optional-skills/<cat>/<skill>/SKILL.md` — the part of a path that is stable
/// across the container mount and the host tree.
fn path_key(path: &str) -> String {
    for marker in ["/optional-skills/", "/.agents/skills/", "/agents-skills/"] {
        if let Some(idx) = path.find(marker) {
            return path[idx + marker.len()..].to_string();
        }
    }
    path.to_string()
}

/// The same idea as `path_key`, cut at the same markers plus the container
/// mount (`/legacy/skills/`) the store was written under. Two functions because
/// the seed has to match paths the read path never sees; the shapes stay the
/// same so `path_key` remains the stricter of the two.
fn seed_key(path: &str) -> String {
    for marker in [
        "/legacy/skills/",
        "/optional-skills/",
        "/.agents/skills/",
        "/agents-skills/",
    ] {
        if let Some(idx) = path.find(marker) {
            return path[idx + marker.len()..].to_string();
        }
    }
    path.to_string()
}

impl Legacy {
    fn get(&self, path: &str) -> Option<&LegacyRecord> {
        self.by_path
            .get(path)
            .or_else(|| self.by_key.get(&path_key(path)))
    }
}

fn load_legacy(path: &Path) -> Result<Legacy> {
    let uri = format!("file:{}?mode=ro&uri=true", path.display());
    let conn = Connection::open_with_flags(
        uri,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .with_context(|| format!("open legacy store {}", path.display()))?;
    conn.busy_timeout(Duration::from_millis(5000))?;

    let has_invocations = column_exists(&conn, "skill_records", "total_invocations");
    let inv = if has_invocations {
        "total_invocations"
    } else {
        "0"
    };

    let mut classifications: HashMap<String, (String, String)> = HashMap::new();
    if table_exists(&conn, "skill_local_classifications") {
        let mut stmt = conn.prepare(
            "SELECT local_skill_id, category, local_category_path FROM skill_local_classifications",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                (r.get::<_, String>(1)?, r.get::<_, String>(2)?),
            ))
        })?;
        classifications.extend(rows.flatten());
    }

    let sql = format!(
        "SELECT skill_id, path, is_active, enabled, total_selections, total_applied,
                total_completions, category, {inv}
         FROM skill_records ORDER BY skill_id"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], |r| {
        let skill_id: String = r.get(0)?;
        let path: String = r.get(1)?;
        let (category, local_category_path) = classifications
            .get(&skill_id)
            .cloned()
            .unwrap_or((r.get::<_, String>(7)?, String::new()));
        Ok((
            path,
            LegacyRecord {
                is_active: r.get(2)?,
                enabled: r.get(3)?,
                total_selections: r.get(4)?,
                total_applied: r.get(5)?,
                total_completions: r.get(6)?,
                total_invocations: r.get(8)?,
                category,
                local_category_path,
            },
        ))
    })?;
    let mut legacy = Legacy::default();
    for (path, rec) in rows.flatten() {
        // Duplicate paths keep the first (lowest) skill_id, deterministic.
        legacy.by_path.entry(path.clone()).or_insert(rec.clone());
        legacy.by_key.entry(path_key(&path)).or_insert(rec);
    }
    Ok(legacy)
}

fn table_exists(conn: &Connection, name: &str) -> bool {
    conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
        [name],
        |_| Ok(()),
    )
    .is_ok()
}

fn column_exists(conn: &Connection, table: &str, column: &str) -> bool {
    let Ok(mut stmt) = conn.prepare(&format!("PRAGMA table_info({table})")) else {
        return false;
    };
    let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(1)) else {
        return false;
    };
    rows.flatten().any(|name| name == column)
}

// ---------------------------------------------------------------- embeddings

fn store_embedding(conn: &Connection, skill_id: &str, vec: &[f32]) -> Result<()> {
    let mut bytes = Vec::with_capacity(vec.len() * 4);
    for v in vec {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    conn.execute(
        "INSERT INTO embeddings (skill_id, dim, vec) VALUES (?1, ?2, ?3)
         ON CONFLICT(skill_id) DO UPDATE SET dim = excluded.dim, vec = excluded.vec",
        params![skill_id, vec.len() as i64, bytes],
    )?;
    Ok(())
}

/// `name \n description \n body[:cap]` — the same text the live ranker embeds.
/// Name and description are kept whole; only a skill whose title block alone
/// overflows the cap gets its text cut.
fn embed_text_capped(name: &str, description: &str, body: &str, cap: usize) -> String {
    let prefix = format!("{name}\n{description}");
    if prefix.chars().count() >= cap {
        return prefix.chars().take(cap).collect();
    }
    let kept: String = body.chars().take(cap).collect();
    format!("{prefix}\n{kept}")
}

/// Embed one skill, retrying with a shorter body when the server rejects the
/// input length. Failure is not fatal: search stays lexical.
fn embed(cfg: &Config, name: &str, description: &str, body: &str) -> Result<Vec<f32>> {
    let mut last = None;
    // The live cap is 800; the ladder is kept for a server that still
    // rejects the text (it does not trigger at this size).
    for cap in [EMBED_CHARS, 4_000, 1_000] {
        let payload = serde_json::json!({
            "model": cfg.embed_model,
            "input": embed_text_capped(name, description, body, cap),
        });
        match post_json(
            &format!("{}/embeddings", cfg.embed_url),
            &payload,
            &cfg.embed_key,
        ) {
            Ok(body) => match parse_embedding(&body) {
                Ok(vec) => return Ok(vec),
                Err(err) => last = Some(err),
            },
            // The local F2LLM server answers an over-long input with 400 or,
            // for a body past its context window, 500 "Context size has been
            // exceeded". Both mean "shorter text", not "give up".
            Err(HttpError::Status(code, msg))
                if code == 400 || code == 413 || (code == 500 && msg.contains("Context")) =>
            {
                continue;
            }
            Err(err) => {
                last = Some(anyhow::anyhow!("{err}"));
                break;
            }
        }
    }
    Err(last.unwrap_or_else(|| anyhow::anyhow!("embedding failed")))
}

pub(crate) fn parse_embedding(body: &str) -> Result<Vec<f32>> {
    let value: serde_json::Value = serde_json::from_str(body).context("embedding json")?;
    let data = value
        .get("data")
        .and_then(|d| d.as_array())
        .and_then(|d| d.first())
        .and_then(|d| d.get("embedding"))
        .and_then(|e| e.as_array())
        .context("embedding payload has no data[0].embedding")?;
    let mut vec = Vec::with_capacity(data.len());
    for v in data {
        vec.push(v.as_f64().context("embedding value not a number")? as f32);
    }
    Ok(vec)
}

#[derive(Debug)]
pub(crate) enum HttpError {
    Status(u16, String),
    /// The answer was larger than the caller's ceiling; the read stopped there
    /// instead of buffering whatever the server kept sending.
    TooLarge(usize),
    Other(String),
}

impl std::fmt::Display for HttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HttpError::Status(code, body) => write!(f, "HTTP {code}: {body}"),
            HttpError::TooLarge(limit) => {
                write!(f, "response body is over the {limit} byte limit")
            }
            HttpError::Other(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for HttpError {}

/// The ceiling for the callers that expect a small JSON answer (chat,
/// embeddings).
pub(crate) const MAX_JSON_RESPONSE_BYTES: usize = 64 * 1024 * 1024;

/// One HTTP/1.1 exchange: method, URL, headers, optional body, timeout, and
/// the most bytes of answer it will read.
pub(crate) struct HttpRequest<'a> {
    pub method: &'a str,
    pub url: &'a str,
    pub headers: Vec<(String, String)>,
    pub body: Option<&'a [u8]>,
    pub timeout: Duration,
    pub max_body: usize,
}

/// The raw answer: status and decoded body (chunked or content-length).
pub(crate) struct HttpResponse {
    pub status: u16,
    pub body: Vec<u8>,
}

/// A parsed absolute URL: scheme, the authority as written (for `Host`), the
/// bare host (for TLS), the port and the path.
struct Target<'a> {
    secure: bool,
    authority: &'a str,
    host: &'a str,
    port: u16,
    path: &'a str,
}

/// `http://host[:port]/path` or `https://host[:port]/path`. `https` defaults
/// to 443 and `http` to 80; an explicit port wins. A bracketed IPv6 host is
/// unwrapped for TLS while `Host` keeps the brackets.
fn parse_target(url: &str) -> Result<Target<'_>, HttpError> {
    let (scheme, rest) = url
        .split_once("://")
        .ok_or_else(|| HttpError::Other(format!("not an absolute URL: {url}")))?;
    let secure = match scheme.to_ascii_lowercase().as_str() {
        "http" => false,
        "https" => true,
        _ => {
            return Err(HttpError::Other(format!(
                "unsupported scheme '{scheme}': only http:// and https:// URLs are supported"
            )));
        }
    };
    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    if authority.is_empty() {
        return Err(HttpError::Other(format!("no host in URL: {url}")));
    }
    let (host, port) = split_host_port(authority, if secure { 443 } else { 80 })
        .map_err(|e| HttpError::Other(format!("{e} in URL: {url}")))?;
    Ok(Target {
        secure,
        authority,
        host,
        port,
        path,
    })
}

fn split_host_port(authority: &str, default_port: u16) -> Result<(&str, u16), String> {
    if let Some(rest) = authority.strip_prefix('[') {
        let (host, tail) = rest
            .split_once(']')
            .ok_or_else(|| format!("unclosed IPv6 host '{authority}'"))?;
        let port = match tail.strip_prefix(':') {
            Some(port) => port.parse().map_err(|_| format!("bad port '{port}'"))?,
            None => default_port,
        };
        return Ok((host, port));
    }
    match authority.rsplit_once(':') {
        Some((host, port)) if !port.is_empty() => Ok((
            host,
            port.parse().map_err(|_| format!("bad port '{port}'"))?,
        )),
        _ => Ok((authority, default_port)),
    }
}

/// The TLS name to present: SNI for a DNS name, `ServerName::IpAddress` for a
/// literal IP, which also skips SNI as the RFC wants.
fn server_name(host: &str) -> Result<ServerName<'static>, HttpError> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(ServerName::IpAddress(ip.into()));
    }
    ServerName::try_from(host.to_string())
        .map_err(|e| HttpError::Other(format!("invalid TLS server name '{host}': {e}")))
}

/// The root store is built once and shared: webpki-roots is the Mozilla set,
/// compiled in, so no system certificate store is consulted at runtime.
fn tls_config() -> Arc<ClientConfig> {
    static CONFIG: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    CONFIG
        .get_or_init(|| {
            let roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            Arc::new(
                ClientConfig::builder()
                    .with_root_certificates(roots)
                    .with_no_client_auth(),
            )
        })
        .clone()
}

/// A rustls failure hides inside an `io::Error`; unwrap it so the message says
/// what actually went wrong (an unknown issuer, a name mismatch) instead of
/// "invalid data".
fn rustls_cause(error: &std::io::Error) -> Option<String> {
    let inner = error.get_ref()?;
    if let Some(tls) = inner.downcast_ref::<rustls::Error>() {
        return Some(tls.to_string());
    }
    let mut source = inner.source();
    while let Some(cause) = source {
        if let Some(tls) = cause.downcast_ref::<rustls::Error>() {
            return Some(tls.to_string());
        }
        source = cause.source();
    }
    None
}

fn read_error(e: &std::io::Error, addr: &str, timeout: Duration) -> HttpError {
    if let Some(tls) = rustls_cause(e) {
        return HttpError::Other(format!("TLS with {addr}: {tls}"));
    }
    if matches!(
        e.kind(),
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
    ) {
        return HttpError::Other(format!(
            "timeout: {addr} sent nothing within {}s",
            timeout.as_secs_f32()
        ));
    }
    HttpError::Other(format!("read {addr}: {e}"))
}

fn exchange<S: Read + Write>(
    mut stream: S,
    out: &[u8],
    addr: &str,
    timeout: Duration,
    max_body: usize,
) -> Result<HttpResponse, HttpError> {
    stream.write_all(out).map_err(|e| {
        if let Some(tls) = rustls_cause(&e) {
            return HttpError::Other(format!("TLS refused by {addr}: {tls}"));
        }
        HttpError::Other(format!("write {addr}: {e}"))
    })?;
    // One byte over the ceiling is enough to refuse, so a body that never ends
    // cannot fill memory: the read stops at `max_body + 1`.
    let mut raw = Vec::new();
    let mut chunk = [0u8; 32 * 1024];
    loop {
        let want = (max_body + 1 - raw.len()).min(chunk.len());
        if want == 0 {
            break;
        }
        match stream.read(&mut chunk[..want]) {
            Ok(0) => break,
            Ok(n) => raw.extend_from_slice(&chunk[..n]),
            Err(e) => return Err(read_error(&e, addr, timeout)),
        }
    }
    if raw.len() > max_body {
        return Err(HttpError::TooLarge(max_body));
    }
    parse_http_response(&raw)
}

/// Minimal HTTP/1.1 client: `http://` and `https://`, one request per
/// connection (`Connection: close`), read until the peer closes or the read
/// passes `max_body`, whichever comes first. HTTPS runs over the same
/// `TcpStream` wrapped in `rustls::StreamOwned`; the certificate chain and the
/// server name are always verified against the compiled-in Mozilla roots.
pub(crate) fn http_request(request: &HttpRequest<'_>) -> Result<HttpResponse, HttpError> {
    let target = parse_target(request.url)?;
    let (authority, path) = (target.authority, target.path);

    let mut head = format!(
        "{} {path} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n",
        request.method
    );
    for (name, value) in &request.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    if let Some(body) = request.body {
        head.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
    } else {
        head.push_str("\r\n");
    }

    // Head and body go out in one write: a server that answers after reading
    // once (the test mocks do) must already have the whole request.
    let mut out = head.into_bytes();
    if let Some(body) = request.body {
        out.extend_from_slice(body);
    }

    let addr = format!("{}:{}", target.host, target.port);
    let stream =
        TcpStream::connect(&addr).map_err(|e| HttpError::Other(format!("connect {addr}: {e}")))?;
    let timeout = Some(request.timeout);
    let _ = stream.set_read_timeout(timeout);
    let _ = stream.set_write_timeout(timeout);
    if target.secure {
        let conn = rustls::ClientConnection::new(tls_config(), server_name(target.host)?)
            .map_err(|e| HttpError::Other(format!("TLS setup for {addr}: {e}")))?;
        exchange(
            rustls::StreamOwned::new(conn, stream),
            &out,
            &addr,
            request.timeout,
            request.max_body,
        )
    } else {
        exchange(stream, &out, &addr, request.timeout, request.max_body)
    }
}

fn parse_http_response(raw: &[u8]) -> Result<HttpResponse, HttpError> {
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| HttpError::Other("malformed response: no header end".into()))?;
    let head = String::from_utf8_lossy(&raw[..split]).to_string();
    let rest = &raw[split + 4..];

    let mut lines = head.lines();
    let status_line = lines.next().unwrap_or_default();
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|c| c.parse().ok())
        .ok_or_else(|| HttpError::Other(format!("bad status line: {status_line}")))?;
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect();
    let find = |name: &str| {
        headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    };

    let body = if find("transfer-encoding")
        .is_some_and(|v| v.to_ascii_lowercase().contains("chunked"))
    {
        dechunk(rest)
    } else if let Some(len) = find("content-length").and_then(|v| v.trim().parse::<usize>().ok()) {
        if rest.len() < len {
            return Err(HttpError::Other(format!(
                "short body: {} of {len} bytes",
                rest.len()
            )));
        }
        rest[..len].to_vec()
    } else {
        rest.to_vec()
    };

    Ok(HttpResponse { status, body })
}

/// Minimal HTTP/1.1 JSON POST, 120 s. Kept for the embedding, rewrite and chat
/// callers, which all want a JSON body and a text answer.
pub(crate) fn post_json(
    url: &str,
    payload: &serde_json::Value,
    bearer: &str,
) -> Result<String, HttpError> {
    let mut headers = vec![("Content-Type".to_string(), "application/json".to_string())];
    if !bearer.is_empty() {
        headers.push(("Authorization".to_string(), format!("Bearer {bearer}")));
    }
    post_json_headers(url, payload, headers)
}

/// The same POST with the caller's own headers, for a protocol that is not
/// `Authorization: Bearer` (Anthropic wants `x-api-key`).
pub(crate) fn post_json_headers(
    url: &str,
    payload: &serde_json::Value,
    headers: Vec<(String, String)>,
) -> Result<String, HttpError> {
    let body = payload.to_string();
    let response = http_request(&HttpRequest {
        method: "POST",
        url,
        headers,
        body: Some(body.as_bytes()),
        timeout: Duration::from_secs(120),
        max_body: MAX_JSON_RESPONSE_BYTES,
    })?;
    let text = String::from_utf8_lossy(&response.body).to_string();
    if !(200..300).contains(&response.status) {
        return Err(HttpError::Status(
            response.status,
            text.chars().take(300).collect(),
        ));
    }
    Ok(text)
}

fn dechunk(mut data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(pos) = data.windows(2).position(|w| w == b"\r\n") {
        let size_line = std::str::from_utf8(&data[..pos]).unwrap_or("");
        let size = usize::from_str_radix(size_line.split(';').next().unwrap_or("").trim(), 16)
            .unwrap_or(0);
        data = &data[pos + 2..];
        if size == 0 || data.len() < size {
            break;
        }
        out.extend_from_slice(&data[..size]);
        data = data.get(size + 2..).unwrap_or(&[]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A temp tree plus a throwaway index row: the registry path is the stale
    /// one, the index remembers where the sweep found the file.
    fn skill_fixture(name: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("ss-skill-file-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("skills/alpha")).unwrap();
        std::fs::write(dir.join("skills/alpha/SKILL.md"), "# alpha\n").unwrap();
        let index_db = dir.join("index.db");
        let conn = open(&index_db).unwrap();
        conn.execute(
            "INSERT INTO docs (skill_id, name, description, path, content_hash, body)
             VALUES ('alpha', 'alpha', '', ?1, 'x', '# alpha')",
            [dir.join("skills/alpha/SKILL.md").to_str().unwrap()],
        )
        .unwrap();
        (dir, index_db)
    }

    #[test]
    fn hidden_directories_and_files_are_never_indexed() {
        let dir = std::env::temp_dir().join(format!("ss-hidden-{}-walk", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("ok")).unwrap();
        std::fs::write(dir.join("ok/SKILL.md"), "# ok\n").unwrap();
        // A half-copied evolution work directory and its file: neither is a skill.
        std::fs::create_dir_all(dir.join(".ss-evolve-x-20260101T000000Z")).unwrap();
        std::fs::write(dir.join(".ss-evolve-x-20260101T000000Z/SKILL.md"), "# x\n").unwrap();
        std::fs::write(dir.join(".SKILL.md"), "# hidden\n").unwrap();

        let (mut found, mut skipped) = (Vec::new(), 0);
        walk(&dir, 0, &mut found, &mut skipped);
        assert_eq!(found, vec![dir.join("ok/SKILL.md")]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_recorded_path_wins_when_it_reads() {
        let (dir, index_db) = skill_fixture("recorded");
        let recorded = dir.join("skills/alpha/SKILL.md");
        assert_eq!(
            skill_file(
                Some(&index_db),
                "alpha__imp_1",
                "alpha",
                recorded.to_str().unwrap()
            ),
            Some(recorded.clone())
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_unreadable_recorded_path_falls_back_to_the_index() {
        let (dir, index_db) = skill_fixture("indexed");
        assert_eq!(
            skill_file(
                Some(&index_db),
                "alpha__imp_1",
                "alpha",
                "/nonexistent/optional-skills/alpha/SKILL.md"
            ),
            Some(dir.join("skills/alpha/SKILL.md"))
        );
        // A directory is enough: the file is `SKILL.md` inside it.
        assert_eq!(
            skill_file(
                Some(&index_db),
                "alpha__imp_1",
                "alpha",
                "/nonexistent/optional-skills/alpha"
            ),
            Some(dir.join("skills/alpha/SKILL.md"))
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn neither_path_reading_gives_no_file() {
        let (dir, index_db) = skill_fixture("missing");
        assert_eq!(
            skill_file(
                Some(&index_db),
                "ghost__imp_1",
                "ghost",
                "/nonexistent/optional-skills/ghost/SKILL.md"
            ),
            None
        );
        assert_eq!(
            skill_file(None, "alpha__imp_1", "alpha", "/nope/x.md"),
            None
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn path_key_cuts_every_marker_to_the_tail() {
        for path in [
            "/container/optional-skills/cat/x/SKILL.md",
            "/home/u/.agents/skills/cat/x/SKILL.md",
            "/home/u/agents-skills/cat/x/SKILL.md",
        ] {
            assert_eq!(path_key(path), "cat/x/SKILL.md", "{path}");
        }
    }

    #[test]
    fn different_markers_with_one_tail_share_a_key() {
        assert_eq!(
            path_key("/home/u/.agents/skills/cat/x/SKILL.md"),
            path_key("/home/u/agents-skills/cat/x/SKILL.md")
        );
    }

    #[test]
    fn a_path_without_a_marker_is_its_own_key() {
        assert_eq!(
            path_key("/srv/skills/cat/x/SKILL.md"),
            "/srv/skills/cat/x/SKILL.md"
        );
    }

    #[test]
    fn legacy_get_matches_across_markers() {
        let record = LegacyRecord {
            is_active: 1,
            enabled: 1,
            total_selections: 4,
            total_applied: 2,
            total_completions: 1,
            total_invocations: 4,
            category: "workflow".to_string(),
            local_category_path: String::new(),
        };
        let stored = "/home/u/agents-skills/cat/x/SKILL.md";
        let legacy = Legacy {
            by_path: HashMap::from([(stored.to_string(), record.clone())]),
            by_key: HashMap::from([(path_key(stored), record)]),
        };

        let found = legacy
            .get("/home/u/.agents/skills/cat/x/SKILL.md")
            .expect("the tail matches, so the host path finds the record");
        assert_eq!(found.total_selections, 4);
    }

    #[test]
    fn url_scheme_picks_the_default_port_and_keeps_an_explicit_one() {
        let https = parse_target("https://api.example/v1/chat").unwrap();
        assert!(https.secure);
        assert_eq!(
            (https.host, https.port, https.path),
            ("api.example", 443, "/v1/chat")
        );

        let http = parse_target("http://api.example").unwrap();
        assert!(!http.secure);
        assert_eq!((http.host, http.port, http.path), ("api.example", 80, "/"));

        let explicit = parse_target("https://api.example:8443/v1").unwrap();
        assert_eq!((explicit.host, explicit.port), ("api.example", 8443));
        assert_eq!(
            explicit.authority, "api.example:8443",
            "Host keeps the port"
        );

        let ipv6 = parse_target("https://[::1]:9443/x").unwrap();
        assert_eq!((ipv6.host, ipv6.port), ("::1", 9443));

        assert!(parse_target("ftp://host/x").is_err());
        assert!(parse_target("https://host:notaport/x").is_err());
    }

    #[test]
    fn tls_server_name_is_a_dns_name_for_a_host_and_an_ip_for_an_address() {
        assert!(matches!(
            server_name("api.openai.com").unwrap(),
            ServerName::DnsName(_)
        ));
        assert!(matches!(
            server_name("127.0.0.1").unwrap(),
            ServerName::IpAddress(_)
        ));
        assert!(matches!(
            server_name("::1").unwrap(),
            ServerName::IpAddress(_)
        ));
    }

    #[test]
    fn https_to_a_self_signed_server_reports_a_certificate_error() {
        use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
        use std::net::TcpListener;

        let issued = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
        let certs = vec![CertificateDer::from(issued.cert.der().to_vec())];
        let key =
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(issued.signing_key.serialize_der()));
        let server_config = rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(certs, key)
            .unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            if let Ok((socket, _)) = listener.accept() {
                let conn = rustls::ServerConnection::new(Arc::new(server_config)).unwrap();
                let mut stream = rustls::StreamOwned::new(conn, socket);
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
            }
        });

        let url = format!("https://127.0.0.1:{port}/");
        let Err(error) = http_request(&HttpRequest {
            method: "GET",
            url: &url,
            headers: Vec::new(),
            body: None,
            timeout: Duration::from_secs(5),
            max_body: MAX_JSON_RESPONSE_BYTES,
        }) else {
            panic!("a self-signed certificate must be refused");
        };
        server.join().unwrap();
        let message = error.to_string();
        assert!(message.to_lowercase().contains("certificate"), "{message}");
    }

    #[test]
    fn a_body_over_the_read_bound_stops_the_read() {
        use std::io::Write;
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut request = [0u8; 4096];
            let _ = stream.read(&mut request);
            // No Content-Length, no end: the bound has to stop the read.
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\n\r\n");
            let _ = stream.write_all(&[b'x'; 4096]);
        });
        let url = format!("http://{addr}/");
        let error = match http_request(&HttpRequest {
            method: "GET",
            url: &url,
            headers: Vec::new(),
            body: None,
            timeout: Duration::from_secs(5),
            max_body: 1024,
        }) {
            Ok(response) => panic!(
                "a 4096 byte body over a 1024 byte bound must be refused, got HTTP {}",
                response.status
            ),
            Err(error) => error,
        };
        server.join().unwrap();
        assert!(matches!(error, HttpError::TooLarge(1024)), "{error}");
    }
}
