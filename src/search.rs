//! Search: BM25 over the lexical document (name + description + category in
//! `docs_fts`, body opening in `docs_body_fts`) plus an F2LLM embedding
//! re-rank over `name + description + body`, which is what the live
//! `skill_ranker` does. The hybrid score shape must stay comparable with
//! OpenSpace's so the golden set still matches.
//!
//! The live service never pre-filters: it scores the whole registry by BM25 and
//! re-ranks by embedding. Here every active doc is scored, so a skill that
//! shares no query term can still be the semantically right answer; BM25 only
//! lifts the docs whose text the query actually matched.
//!
//! The tail is the weak spot: a doc with no lexical signal at all reaches the
//! top-10 on cosine alone, whatever it is about. `COS_FLOOR` drops those below
//! a minimum similarity; a doc with any lexical match keeps competing. The
//! floor only applies when the query brought a term the corpus considers
//! specific (`RARE_TERM_DF`), otherwise a common word like "search" would
//! decide the tail on its own.
//!

use crate::config::{Config, env_var};
use crate::index;
use crate::model::SearchHit;
use anyhow::Result;
use rusqlite::Connection;
use std::collections::HashMap;
use std::sync::OnceLock;

/// Hybrid weights: cosine carries the semantic signal; BM25 helps rank
/// documents that match specific query terms.
const W_COS: f64 = 0.85;
const DEFAULT_W_LEX: f64 = 0.1;

/// The old `SKILLROUTER_W_LEX` is read as a fallback too, so the weight keeps
/// working across the rename.
fn lexical_weight(value: Result<String, std::env::VarError>) -> f64 {
    let weight = match value {
        Ok(value) => value.parse::<f64>().ok(),
        Err(std::env::VarError::NotPresent) => return DEFAULT_W_LEX,
        Err(std::env::VarError::NotUnicode(_)) => None,
    };
    match weight {
        Some(weight) if weight.is_finite() && (0.0..=1.0).contains(&weight) => weight,
        _ => {
            tracing::warn!("invalid RUSTSPACE_W_LEX; using default 0.1");
            DEFAULT_W_LEX
        }
    }
}

fn configured_lexical_weight() -> f64 {
    static WEIGHT: OnceLock<f64> = OnceLock::new();
    *WEIGHT.get_or_init(|| lexical_weight(env_var("W_LEX").ok_or(std::env::VarError::NotPresent)))
}
/// How much of the lexical term the body table can add. Only a fraction: the
/// body is noisy (examples, boilerplate) and must not outvote the head.
const W_BODY: f64 = 0.3;
/// Share of the query's words that appear whole in the skill name. BM25 already
/// scores the term frequency, but it cannot tell "docker container build" from
/// a skill that repeats "container" in its body; the name can. Worth enough to
/// break ties at the tail, not enough to outvote the cosine.
const W_PREC: f64 = 0.2;
/// Minimum cosine for a doc the query did not lexically match. Below it the
/// doc is not a candidate at all. The floor only applies when the query has a
/// lexical signal at all: for a query the corpus cannot match (another script,
/// a paraphrase) the cosine ranking is the only signal and must not be empty.
/// 0.35 rather than 0.3: the tail of the 0.3..0.35 band is where unrelated
/// skills slipped into the top-10 on cosine alone.
const COS_FLOOR: f64 = 0.35;
/// A floor needs a query that actually matched the corpus *and* a term the
/// corpus considers specific. Below `MIN_LEX_HITS` hits the match is accidental
/// — another script's stopwords ("что", "это") hit body text by chance — and
/// the cosine ranking is the only signal worth trusting.
const MIN_LEX_HITS: usize = 25;
/// Document-frequency cap for a term specific enough to trust. Common terms
/// behave like stopwords: their BM25 hits must not pull unrelated skills into
/// the tail.
const RARE_TERM_DF: i64 = 25;
/// Lexical share when no rare term matched: a stopword match still nudges a
/// doc, but must not outvote the cosine tail.
const W_LEX_WEAK: f64 = 0.05;

/// Ceiling on `limit`, whatever the caller asks for. The scoring buffer below
/// is sized from `limit` (`Vec::with_capacity`), so an MCP caller passing a
/// huge number would allocate it before a single row is scored. 100 is the
/// dashboard's own bound; the corpus is far smaller than that anyway.
pub const MAX_LIMIT: usize = 100;

/// `limit` results for `query`, best first; `limit` is capped at [`MAX_LIMIT`].
pub fn search(
    cfg: &Config,
    conn: &rusqlite::Connection,
    query: &str,
    limit: usize,
) -> Result<Vec<SearchHit>> {
    let limit = limit.min(MAX_LIMIT);
    if limit == 0 {
        return Ok(Vec::new());
    }

    let match_expr = fts_query(query);
    let head = normalize_bm25(&fts_bm25(conn, "docs_fts", &match_expr)?);
    let body = normalize_bm25(&fts_bm25(conn, "docs_body_fts", &match_expr)?);
    // A query whose terms are all corpus-common (another script's stopwords, a
    // paraphrase) is answered by cosine alone: dropping docs below the floor on
    // the strength of a "search"-grade term only empties the useful list.
    let have_lexical = have_rare_term(conn, query)? && head.len().max(body.len()) >= MIN_LEX_HITS;
    let w_lex = if have_lexical {
        configured_lexical_weight()
    } else {
        W_LEX_WEAK
    };
    // The query vector is optional: without it the ranking stays lexical.
    let query_vec = if cfg.embed_url.trim().is_empty() {
        None
    } else {
        embed_query(cfg, query).ok()
    };
    let query_words = words(query);

    let mut scored: Vec<(f64, SearchHit)> = Vec::with_capacity(head.len().max(limit));
    let mut stmt = conn.prepare(
        "SELECT d.skill_id, d.name, d.description, e.vec
         FROM docs d LEFT JOIN embeddings e ON e.skill_id = d.skill_id
         WHERE d.is_active = 1 AND d.enabled = 1",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<Vec<u8>>>(3)?,
        ))
    })?;

    for row in rows {
        let (skill_id, name, description, blob) = row?;
        let matched = head.contains_key(&skill_id) || body.contains_key(&skill_id);
        let lex = lexical(
            head.get(&skill_id).copied().unwrap_or(0.0),
            body.get(&skill_id).copied().unwrap_or(0.0),
        );
        let prec = name_share(&query_words, &name);
        let score = match (blob.as_deref(), &query_vec) {
            (Some(bytes), Some(q)) => {
                let cos = cosine_bytes(q, bytes);
                // No term matched and no semantic pull either: not a candidate.
                if have_lexical && !matched && cos < COS_FLOOR {
                    continue;
                }
                W_COS * cos + w_lex * lex + W_PREC * prec
            }
            // No stored vector (embedding failed at index time): BM25 only,
            // which still beats the 0 a non-matching doc carries.
            _ => {
                if !matched {
                    continue;
                }
                lex + W_PREC * prec
            }
        };
        scored.push((score, SearchHit::new(skill_id, name, description, score)));
    }

    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    scored.truncate(limit);
    Ok(scored.into_iter().map(|(_, hit)| hit).collect())
}

/// `head + w*body`, capped at 1. The cap applies to this lexical share only:
/// a hit matching in both tables cannot lift the lexical part past that of one
/// matching only in the head, but the final score adds `W_COS * cos` and
/// `W_PREC * prec` on top and can therefore exceed 1.
fn lexical(head: f64, body: f64) -> f64 {
    (head + W_BODY * body).min(1.0)
}

/// BM25 of the query's FTS matches: `skill_id -> bm25` (more negative = better).
fn fts_bm25(conn: &Connection, table: &str, match_expr: &str) -> Result<HashMap<String, f64>> {
    if match_expr.is_empty() {
        return Ok(HashMap::new());
    }
    // `table` is a fixed identifier from this module, never user input.
    let mut stmt = conn.prepare(&format!(
        "SELECT f.skill_id, bm25({table}) AS rank
         FROM {table} f JOIN docs d ON d.skill_id = f.skill_id
         WHERE {table} MATCH ?1 AND d.is_active = 1 AND d.enabled = 1"
    ))?;
    let rows = stmt.query_map([match_expr], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)?))
    })?;
    Ok(rows.collect::<rusqlite::Result<HashMap<_, _>>>()?)
}

/// `"term1"* OR "term2"*` — terms lowercased, non-alphanumerics as separators,
/// single characters dropped because they match almost everything.
fn fts_query(query: &str) -> String {
    query_terms(query)
        .iter()
        .map(|t| format!("\"{t}\"*"))
        .collect::<Vec<_>>()
        .join(" OR ")
}

/// Query terms as the FTS expression uses them: lowercased words of two or
/// more characters.
fn query_terms(query: &str) -> Vec<String> {
    query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(|t| t.to_lowercase())
        .filter(|t| t.chars().count() >= 2)
        .collect()
}

/// True when at least one query term matches few enough head docs to be
/// specific (document frequency <= `RARE_TERM_DF`). Terms are alphanumeric
/// only, so quoting them into the FTS expression is safe.
fn have_rare_term(conn: &Connection, query: &str) -> Result<bool> {
    for term in query_terms(query) {
        let df: i64 = conn.query_row(
            "SELECT count(*) FROM docs_fts WHERE docs_fts MATCH ?1",
            [format!("\"{term}\"*")],
            |r| r.get(0),
        )?;
        if df <= RARE_TERM_DF {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Word tokens of a text: `\w+` lowercased, the same shape the reference
/// ranker's tokenizer uses (letters, digits and `_` stay together).
fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|t| !t.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// Share of the query words that appear as a whole word in `name`, 0..1.
/// Prefixes do not count: "serve" should not match "server".
fn name_share(query_words: &[String], name: &str) -> f64 {
    if query_words.is_empty() {
        return 0.0;
    }
    let name_words = words(name);
    let hits = query_words
        .iter()
        .filter(|q| name_words.iter().any(|n| n == *q))
        .count();
    hits as f64 / query_words.len() as f64
}

/// bm25 from SQLite is negative, more negative = better. Map the matches onto
/// 0..1 with the best at 1; a flat set maps everyone to 1.
fn normalize_bm25(bm25: &HashMap<String, f64>) -> HashMap<String, f64> {
    let best = bm25.values().fold(f64::INFINITY, |a, &b| a.min(b));
    let worst = bm25.values().fold(f64::NEG_INFINITY, |a, &b| a.max(b));
    let span = worst - best;
    bm25.iter()
        .map(|(id, &v)| {
            let norm = if span > f64::EPSILON {
                ((worst - v) / span).clamp(0.0, 1.0)
            } else {
                1.0
            };
            (id.clone(), norm)
        })
        .collect()
}

fn embed_query(cfg: &Config, query: &str) -> Result<Vec<f32>> {
    // The query goes in as written, as the live pipeline does; only documents
    // get the `name \n description \n body` shape.
    let payload = serde_json::json!({ "model": cfg.embed_model, "input": query.trim() });
    let body = index::post_json(
        &format!("{}/embeddings", cfg.embed_url),
        &payload,
        &cfg.embed_key,
    )?;
    index::parse_embedding(&body)
}

/// Cosine between the query and a stored little-endian f32 blob, read in
/// place: no 9 MB of `Vec<f32>` allocated per search.
fn cosine_bytes(query: &[f32], blob: &[u8]) -> f64 {
    let (chunks, _) = blob.as_chunks::<4>();
    let n = query.len().min(chunks.len());
    let (mut dot, mut na, mut nb) = (0.0f64, 0.0f64, 0.0f64);
    for i in 0..n {
        let x = query[i] as f64;
        let y = f32::from_le_bytes(chunks[i]) as f64;
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    if na == 0.0 || nb == 0.0 {
        0.0
    } else {
        dot / (na.sqrt() * nb.sqrt())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lexical_weight_defaults_and_validates() {
        assert_eq!(lexical_weight(Err(std::env::VarError::NotPresent)), 0.1);
        assert_eq!(
            lexical_weight(Err(std::env::VarError::NotUnicode("invalid".into()))),
            0.1
        );
        assert_eq!(lexical_weight(Ok("0.5".into())), 0.5);
        for value in ["bad", "NaN", "inf", "-0.1", "1.1"] {
            assert_eq!(lexical_weight(Ok(value.into())), 0.1);
        }
        assert_eq!(lexical_weight(Ok("0".into())), 0.0);
        assert_eq!(lexical_weight(Ok("1".into())), 1.0);
    }

    #[test]
    fn configured_weight_is_cached() {
        if std::env::var_os("RUSTSPACE_WEIGHT_TEST_CHILD").is_some() {
            assert_eq!(configured_lexical_weight(), 0.37);
            assert_eq!(configured_lexical_weight(), 0.37);
            return;
        }
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "search::tests::configured_weight_is_cached"])
            .env("RUSTSPACE_WEIGHT_TEST_CHILD", "1")
            .env("RUSTSPACE_W_LEX", "0.37")
            .output()
            .unwrap();
        assert!(output.status.success());
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
    }

    #[test]
    fn name_share_counts_whole_words_only() {
        let q = words("git commit hygiene");
        assert_eq!(name_share(&q, "git-commit-hygiene"), 1.0);
        assert!((name_share(&q, "git-message-hygiene") - 2.0 / 3.0).abs() < 1e-9);
        assert_eq!(name_share(&q, "commits"), 0.0);
        assert_eq!(name_share(&[], "git-commit-hygiene"), 0.0);
    }

    #[test]
    fn fts_query_keeps_two_letter_terms() {
        assert_eq!(fts_query("SQLite fts5 a b"), "\"sqlite\"* OR \"fts5\"*");
    }

    #[test]
    fn query_terms_are_lowercased_words() {
        assert_eq!(query_terms("SQLite fts5, a/b"), vec!["sqlite", "fts5"]);
        assert!(query_terms("  a / b ").is_empty());
    }
}
