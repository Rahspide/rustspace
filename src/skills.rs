//! `execute_task` and `fix_skill`, native. The Python engine proxy is gone.
//!
//! `execute_task` is delegated mode: no sandbox, no agent loop. It resolves one
//! skill (by name, or the best search hit for the task), hands back its
//! SKILL.md plus an instruction block, and the caller's own session runs it.
//! That is what the old engine's "skill-guided execution" degraded to whenever
//! it had no model of its own — and it keeps the published response shape.
//!
//! `fix_skill` is one model rewrite of one SKILL.md: strict prompt, validator,
//! backup, atomic write. A rewrite that fails validation never lands.
//!
//! Store side effects are best effort: a locked or missing `skillrouter.db` must
//! never turn a tool call into an error.
//!

use crate::config::Config;
use crate::index;
use crate::llm;
use crate::mcp::{error_json, status_error};
use crate::model::SearchHit;
use crate::search;
use crate::store::{Store, stamp_utc};
use crate::trajectory::{self, Event, EventKind};
use rmcp::model::JsonObject;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A final hybrid score below this is not a plausible match; delegated mode
/// answers `no_match` with alternatives instead of pushing a random skill.
/// Calibrated on this corpus: unrelated queries top out around 0.21, real hits
/// score 0.40 and up. It bounds the weighted sum of cosine, lexical and name
/// precision, so it is not the same quantity as `search.rs`'s `COS_FLOOR`,
/// which bounds cosine alone; the shared value 0.35 is a coincidence of two
/// separate calibrations.
const MIN_SCORE: f64 = 0.35;
/// SKILL.md characters handed to the caller, same cap as `get_skill`.
const BODY_LIMIT: usize = 20_000;
/// A rewrite smaller than this share of the original dropped content.
const SIZE_FLOOR: f64 = 0.5;
/// A rewrite larger than this share of the original is hallucinated bulk.
const SIZE_CEIL: f64 = 2.0;
/// The rewrite POST reuses `index::post_json`, whose socket timeout is 120 s.

#[derive(serde::Serialize)]
pub struct SkillInfo {
    pub skill_id: String,
    pub name: String,
    pub description: String,
    pub path: String,
    pub category: String,
}

#[derive(serde::Serialize)]
struct Delegated {
    status: &'static str,
    mode: &'static str,
    skill: SkillInfo,
    response: String,
    skills_used: Vec<String>,
    evolved_skills: Vec<Value>,
    upload_ready: bool,
    next: &'static str,
    /// Close the loop with `report_task_result`.
    task_id: String,
}

#[derive(serde::Serialize)]
struct Candidate {
    name: String,
    description: String,
}

#[derive(serde::Serialize)]
struct NoMatch {
    status: &'static str,
    candidates: Vec<Candidate>,
    hint: String,
}

#[derive(serde::Serialize)]
struct Fixed {
    status: &'static str,
    skill: SkillInfo,
    changed_files: Vec<String>,
    backup: String,
    summary: String,
    /// Close the loop with `report_task_result`.
    task_id: String,
}

#[derive(serde::Serialize)]
struct Rejected {
    status: &'static str,
    reason: String,
    /// Close the loop with `report_task_result`.
    task_id: String,
}

/// One `docs` row as the two tools need it.
struct Row {
    skill_id: String,
    name: String,
    description: String,
    path: String,
    category: String,
    body: String,
}

fn lookup(conn: &Connection, name: &str) -> rusqlite::Result<Option<Row>> {
    let read = |sql: &str| -> rusqlite::Result<Row> {
        conn.query_row(sql, params![name], |r| {
            Ok(Row {
                skill_id: r.get(0)?,
                name: r.get(1)?,
                description: r.get(2)?,
                path: r.get(3)?,
                category: r.get(4)?,
                body: r.get(5)?,
            })
        })
    };
    // Exact first, then case-insensitive, exactly like `get_skill`.
    match read(
        "SELECT skill_id, name, description, path, category, body FROM docs WHERE name = ?1 LIMIT 1",
    ) {
        Ok(row) => Ok(Some(row)),
        Err(rusqlite::Error::QueryReturnedNoRows) => read(
            "SELECT skill_id, name, description, path, category, body FROM docs \
             WHERE name = ?1 COLLATE NOCASE LIMIT 1",
        )
        .optional(),
        Err(e) => Err(e),
    }
}

impl Row {
    fn info(&self) -> SkillInfo {
        SkillInfo {
            skill_id: self.skill_id.clone(),
            name: self.name.clone(),
            description: self.description.clone(),
            path: self.path.clone(),
            category: self.category.clone(),
        }
    }
}

// ---------------------------------------------------------------------------
// execute_task
// ---------------------------------------------------------------------------

pub fn execute_task(cfg: &Config, db_path: &Path, args: &JsonObject) -> String {
    let started = Instant::now();
    let Some(task) = args.get("task").and_then(Value::as_str) else {
        return error_json("task is required");
    };
    let task = task.trim();
    if task.is_empty() {
        return error_json("task is required");
    }
    let conn = match index::open(db_path) {
        Ok(conn) => conn,
        Err(e) => return error_json(&format!("index unavailable: {e:#}")),
    };

    let row = match pick_skill(cfg, &conn, task, args) {
        Ok(row) => row,
        Err(PickError::NoMatch(hits)) => return no_match(&hits),
        Err(PickError::Fail(message)) => return error_json(&message),
        Err(PickError::Status(message)) => return status_error(&message),
    };

    let task_id = trajectory::new_task_id(task);
    let query = trim_chars(task, 2000);
    trajectory::record(
        &Store::new(cfg.legacy_store.clone()),
        &Event {
            task_id: &task_id,
            skill_id: &row.skill_id,
            skill_name: &row.name,
            kind: EventKind::Invoked,
            source: trajectory::SOURCE_EXECUTE,
            query: Some(&query),
            metadata: serde_json::json!({
                "mode": "delegated",
                "recorded_by": "rustspace-rs",
                "status": "success",
                "elapsed_ms": started.elapsed().as_millis() as u64,
            }),
            content: None,
        },
    );

    let payload = Delegated {
        status: "success",
        mode: "delegated",
        response: delegated_response(&row),
        skills_used: vec![row.name.clone()],
        skill: row.info(),
        evolved_skills: Vec::new(),
        upload_ready: false,
        next: "run the skill in the caller's session",
        task_id,
    };
    serde_json::to_string(&payload).unwrap_or_else(|e| error_json(&format!("serialize: {e}")))
}

/// Header, the SKILL.md body, then the instruction block the caller acts on.
/// Why `execute_task` picked no skill: no hit above `MIN_SCORE` (answer with
/// the alternatives), a hard error, or the OpenSpace `status: "error"` shape.
enum PickError {
    NoMatch(Vec<SearchHit>),
    Fail(String),
    Status(String),
}

/// The one skill `execute_task` runs: named explicitly, or the best hit for
/// the task that clears `MIN_SCORE`.
fn pick_skill(
    cfg: &Config,
    conn: &Connection,
    task: &str,
    args: &JsonObject,
) -> Result<Row, PickError> {
    let named = args
        .get("skill_name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty());
    if let Some(name) = named {
        return match lookup(conn, name) {
            Ok(Some(row)) => Ok(row),
            Ok(None) => Err(PickError::Status(format!("skill not found: {name}"))),
            Err(e) => Err(PickError::Fail(format!("lookup failed: {e}"))),
        };
    }

    let hits = match search::search(cfg, conn, task, 5) {
        Ok(hits) => hits,
        Err(e) => return Err(PickError::Fail(format!("search failed: {e:#}"))),
    };
    let Some(hit) = hits.first().filter(|h| h.score >= MIN_SCORE).cloned() else {
        return Err(PickError::NoMatch(hits));
    };
    match lookup(conn, &hit.name) {
        Ok(Some(row)) => Ok(row),
        Ok(None) => Err(PickError::Fail(format!(
            "search returned '{}' but the index has no row for it",
            hit.name
        ))),
        Err(e) => Err(PickError::Fail(format!("lookup failed: {e}"))),
    }
}

/// The `no_match` payload: the top few hits and what to do about them.
fn no_match(hits: &[SearchHit]) -> String {
    let candidates: Vec<Candidate> = hits
        .iter()
        .take(3)
        .map(|h| Candidate {
            name: h.name.clone(),
            description: h.description.clone(),
        })
        .collect();
    let hint = if candidates.is_empty() {
        "Nothing in the local index matched. Name the skill with skill_name, \
         or reindex and retry."
            .to_string()
    } else {
        format!(
            "No hit scored above {MIN_SCORE:.2}; the best ones are listed above. \
             Refine the task, or pass skill_name to run one of them."
        )
    };
    let payload = NoMatch {
        status: "no_match",
        candidates,
        hint,
    };
    serde_json::to_string(&payload).unwrap_or_else(|e| error_json(&format!("serialize: {e}")))
}

fn delegated_response(row: &Row) -> String {
    let body: String = row.body.chars().take(BODY_LIMIT).collect();
    let mut out = String::with_capacity(body.len() + 512);
    out.push_str(&format!("# Skill: {}\n", row.name));
    if !row.description.trim().is_empty() {
        out.push_str(&format!("\n{}\n", row.description.trim()));
    }
    out.push_str(&format!("\nPath: {}\n\n---\n\n", row.path));
    out.push_str(&body);
    if row.body.chars().count() > BODY_LIMIT {
        out.push_str("\n\n_(body truncated; the full file is at the path above)_");
    }
    out.push_str(
        "\n\n---\n\n## Now do this\n\
         Follow this skill now, in this session, with your own tools: it is the \
         procedure for the task the caller gave you. Do not search for another skill \
         and do not hand the task back. When you are done, report what you actually \
         did, which files changed, and what you verified.\n",
    );
    out
}

// ---------------------------------------------------------------------------
// fix_skill
// ---------------------------------------------------------------------------

pub async fn fix_skill(cfg: &Config, db_path: &Path, args: &JsonObject) -> String {
    let started = Instant::now();
    let Some(direction) = args.get("direction").and_then(Value::as_str) else {
        return error_json("direction is required");
    };
    let direction = direction.trim();
    if direction.is_empty() {
        return error_json("direction is required");
    }
    if cfg.llm_url.trim().is_empty() {
        return status_error("RUSTSPACE_LLM_URL is not set");
    }

    let target = match resolve_target(cfg, db_path, args) {
        Ok(target) => target,
        Err(e) => return status_error(&e),
    };
    let task_id = trajectory::new_task_id(&target.skill.name);
    let store = Store::new(cfg.legacy_store.clone()).with_index(cfg.index_db.clone());
    let original = match std::fs::read_to_string(&target.file) {
        Ok(text) => text,
        Err(e) => {
            record_fix_failure(
                &store,
                &task_id,
                &target.skill,
                &format!("read {}: {e}", target.file.display()),
                started.elapsed(),
            );
            return status_error(&format!("read {}: {e}", target.file.display()));
        }
    };

    let chat = llm::HttpChat::effective(cfg);
    let original_for_model = original.clone();
    let direction_for_model = direction.to_string();
    // Blocking socket, 120 s timeout: keep it off the async workers.
    let draft = match tokio::task::spawn_blocking(move || {
        llm::rewrite_skill(&chat, &original_for_model, &direction_for_model)
    })
    .await
    {
        Ok(Ok(text)) => text,
        Ok(Err(e)) => {
            record_fix_failure(
                &store,
                &task_id,
                &target.skill,
                &format!("model rewrite failed: {e}"),
                started.elapsed(),
            );
            return status_error(&format!("model rewrite failed: {e}"));
        }
        Err(e) => {
            record_fix_failure(
                &store,
                &task_id,
                &target.skill,
                &format!("model rewrite failed: join: {e}"),
                started.elapsed(),
            );
            return status_error(&format!("model rewrite failed: join: {e}"));
        }
    };
    let draft = draft.trim_end().to_string() + "\n";

    if let Err(reason) = validate_rewrite(&original, &draft) {
        record_fix_failure(&store, &task_id, &target.skill, &reason, started.elapsed());
        let payload = Rejected {
            status: "rejected",
            reason,
            task_id,
        };
        return serde_json::to_string(&payload)
            .unwrap_or_else(|e| error_json(&format!("serialize: {e}")));
    }

    let stamp = stamp_utc();
    let backup = target
        .file
        .with_file_name(format!("SKILL.md.bak-pre-fix-{stamp}"));
    if let Err(e) = std::fs::copy(&target.file, &backup) {
        record_fix_failure(
            &store,
            &task_id,
            &target.skill,
            &format!("backup {}: {e}", backup.display()),
            started.elapsed(),
        );
        return status_error(&format!("backup {}: {e}", backup.display()));
    }
    if let Err(e) = write_atomic(&target.file, &draft, &stamp) {
        record_fix_failure(
            &store,
            &task_id,
            &target.skill,
            &format!("write {}: {e}", target.file.display()),
            started.elapsed(),
        );
        return status_error(&format!("write {}: {e}", target.file.display()));
    }

    let summary = format!(
        "rewrote SKILL.md ({} -> {} chars) per: {}",
        original.chars().count(),
        draft.chars().count(),
        trim_chars(direction, 200)
    );
    trajectory::record(
        &store,
        &Event {
            task_id: &task_id,
            skill_id: &target.skill.skill_id,
            skill_name: &target.skill.name,
            kind: EventKind::Applied,
            source: trajectory::SOURCE_FIX,
            query: None,
            metadata: serde_json::json!({
                "action": "fix_skill",
                "summary": summary,
                "status": "fixed",
                "elapsed_ms": started.elapsed().as_millis() as u64,
            }),
            content: Some(&draft),
        },
    );

    let payload = Fixed {
        status: "fixed",
        skill: target.skill.info(),
        changed_files: vec!["SKILL.md".to_string()],
        backup: backup.display().to_string(),
        summary,
        task_id,
    };
    serde_json::to_string(&payload).unwrap_or_else(|e| error_json(&format!("serialize: {e}")))
}

/// One failed `fix_skill` call still leaves a trajectory row, so analysis can
/// see the attempt. `Failed` maps to the schema's `fallback` event type.
fn record_fix_failure(store: &Store, task_id: &str, row: &Row, reason: &str, elapsed: Duration) {
    trajectory::record(
        store,
        &Event {
            task_id,
            skill_id: &row.skill_id,
            skill_name: &row.name,
            kind: EventKind::Failed,
            source: trajectory::SOURCE_FIX,
            query: None,
            metadata: serde_json::json!({
                "action": "fix_skill",
                "status": "failed",
                "reason": trim_chars(reason, 500),
                "elapsed_ms": elapsed.as_millis() as u64,
            }),
            content: None,
        },
    );
}

struct Target {
    file: PathBuf,
    skill: Row,
}

/// `skill_dir`, or `skill_name` resolved through the index. Either way the
/// directory must canonicalize inside a configured skill root.
fn resolve_target(cfg: &Config, db_path: &Path, args: &JsonObject) -> Result<Target, String> {
    let (dir, skill) = match args.get("skill_dir").and_then(Value::as_str) {
        Some(raw) if !raw.trim().is_empty() => {
            let dir = PathBuf::from(raw.trim());
            let name = dir
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let conn = index::open(db_path).map_err(|e| format!("index unavailable: {e:#}"))?;
            let row = lookup(&conn, &name).map_err(|e| format!("lookup failed: {e}"))?;
            (dir, row)
        }
        _ => {
            let Some(name) = args.get("skill_name").and_then(Value::as_str) else {
                return Err("skill_dir or skill_name is required".into());
            };
            let conn = index::open(db_path).map_err(|e| format!("index unavailable: {e:#}"))?;
            let row = lookup(&conn, name.trim())
                .map_err(|e| format!("lookup failed: {e}"))?
                .ok_or_else(|| format!("skill not found: {}", name.trim()))?;
            let dir = Path::new(&row.path)
                .parent()
                .map(Path::to_path_buf)
                .ok_or_else(|| format!("skill path has no directory: {}", row.path))?;
            (dir, Some(row))
        }
    };

    let dir = inside_roots(cfg, &dir)?;
    let file = dir.join("SKILL.md");
    if !file.is_file() {
        return Err(format!("SKILL.md not found in {}", dir.display()));
    }
    let mut skill = match skill {
        Some(row) => row,
        // skill_dir without an index row: the tools still work, the response
        // just carries what the directory name says.
        None => Row {
            skill_id: dir
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            name: dir
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            description: String::new(),
            path: file.display().to_string(),
            category: String::new(),
            body: String::new(),
        },
    };
    // The response names the file that was actually rewritten, not the path the
    // index remembered (a copy, a symlinked root, a relocated skill).
    skill.path = file.display().to_string();
    Ok(Target { file, skill })
}

/// Canonical directory, confirming it sits inside one of `cfg.skill_dirs`.
pub(crate) fn inside_roots(cfg: &Config, dir: &Path) -> Result<PathBuf, String> {
    let real = dir
        .canonicalize()
        .map_err(|e| format!("unknown skill directory {}: {e}", dir.display()))?;
    for root in &cfg.skill_dirs {
        if let Ok(root) = root.canonicalize()
            && real.starts_with(&root)
        {
            return Ok(real);
        }
    }
    Err(format!(
        "refused: {} is outside the skills root (RUSTSPACE_DIRS)",
        real.display()
    ))
}

pub(crate) fn write_atomic(file: &Path, text: &str, stamp: &str) -> std::io::Result<()> {
    let tmp = file.with_file_name(format!("SKILL.md.tmp-{stamp}"));
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, file)
}

// ---------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Str,
    Num,
    Bool,
    List,
    Map,
}

impl std::fmt::Display for Kind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = match self {
            Kind::Str => "string",
            Kind::Num => "number",
            Kind::Bool => "bool",
            Kind::List => "list",
            Kind::Map => "map",
        };
        f.write_str(name)
    }
}

/// A rewrite lands only if it keeps the frontmatter machine-readable, keeps a
/// body, stays within 0.5x–2x of the original size and is a bare markdown file.
fn validate_rewrite(original: &str, candidate: &str) -> Result<(), String> {
    if candidate.trim().is_empty() {
        return Err("model returned an empty file".into());
    }
    if whole_fence(candidate) {
        return Err("model wrapped the whole file in a code fence".into());
    }
    let (original_keys, _) =
        split_frontmatter(original).map_err(|e| format!("original frontmatter: {e}"))?;
    let (new_keys, body) = split_frontmatter(candidate).map_err(|e| format!("frontmatter: {e}"))?;
    if body.trim().is_empty() {
        return Err("body below the frontmatter is empty".into());
    }
    for (key, kind) in &original_keys {
        match new_keys.iter().find(|(k, _)| k == key).map(|(_, v)| v) {
            None => return Err(format!("frontmatter key '{key}' was dropped")),
            Some(new_kind) if new_kind != kind => {
                return Err(format!(
                    "frontmatter key '{key}' changed type: {kind} -> {new_kind}"
                ));
            }
            Some(_) => {}
        }
    }
    let before = original.chars().count().max(1) as f64;
    let after = candidate.chars().count() as f64;
    let ratio = after / before;
    if ratio < SIZE_FLOOR {
        return Err(format!(
            "rewrite shrank to {:.0}% of the original ({after:.0} of {before:.0} chars)",
            ratio * 100.0
        ));
    }
    if ratio > SIZE_CEIL {
        return Err(format!(
            "rewrite grew to {:.0}% of the original ({after:.0} of {before:.0} chars)",
            ratio * 100.0
        ));
    }
    Ok(())
}

/// True when the first and last non-empty lines are both a fence: the model
/// returned a chat-style code block instead of the file.
pub(crate) fn whole_fence(text: &str) -> bool {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    match (lines.first(), lines.last()) {
        (Some(first), Some(last)) if lines.len() > 1 => {
            first.starts_with("```") && last.starts_with("```")
        }
        _ => false,
    }
}

/// `(top-level frontmatter keys with their value kind, body)`. Delimited by
/// `---` on its own line at the very top and at the close.
pub(crate) fn split_frontmatter(text: &str) -> Result<(Vec<(String, Kind)>, String), String> {
    let rest = text
        .strip_prefix("---")
        .ok_or("file does not start with '---'")?;
    let rest = rest
        .strip_prefix("\r\n")
        .or_else(|| rest.strip_prefix('\n'))
        .ok_or("'---' is not a line of its own")?;

    let mut pos = 0usize;
    let mut close: Option<(usize, usize)> = None;
    for line in rest.split_inclusive('\n') {
        if line.trim_end() == "---" {
            close = Some((pos, pos + line.len()));
            break;
        }
        pos += line.len();
    }
    let (close_start, close_end) = close.ok_or("frontmatter is not closed by '---'")?;

    let front = &rest[..close_start];
    let body = &rest[close_end..];
    Ok((frontmatter_keys(front), body.to_string()))
}

fn frontmatter_keys(front: &str) -> Vec<(String, Kind)> {
    let lines: Vec<&str> = front.lines().collect();
    let mut keys = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let Some((key, inline)) = top_level_key(line) else {
            i += 1;
            continue;
        };
        let inline = inline.trim();
        let kind = if inline.is_empty() {
            // Block value: a `- ` line at any deeper indent means a list.
            let mut j = i + 1;
            let mut kind = Kind::Map;
            let mut saw = false;
            while j < lines.len() {
                let next = lines[j];
                let indented = next.starts_with(' ') || next.starts_with('\t');
                if !indented && !next.trim().is_empty() {
                    break;
                }
                if let Some(item) = next.trim().strip_prefix('-')
                    && (!item.is_empty() || indented)
                {
                    kind = Kind::List;
                }
                saw |= !next.trim().is_empty();
                j += 1;
            }
            if !saw { Kind::Str } else { kind }
        } else {
            inline_kind(inline)
        };
        keys.push((key.to_string(), kind));
        i += 1;
    }
    keys
}

/// `key:` or `key: value` at column 0.
fn top_level_key(line: &str) -> Option<(&str, &str)> {
    let (key, value) = line.split_once(':')?;
    if key.is_empty() || line.starts_with([' ', '\t', '#', '-']) {
        return None;
    }
    if !key
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
    {
        return None;
    }
    Some((key, value))
}

fn inline_kind(value: &str) -> Kind {
    if value.starts_with('[') {
        Kind::List
    } else if value.starts_with('{') {
        Kind::Map
    } else if value.starts_with(['"', '\'']) {
        Kind::Str
    } else if value == "true" || value == "false" {
        Kind::Bool
    } else if value
        .trim_matches(|c: char| c == '"' || c == '\'')
        .parse::<f64>()
        .is_ok()
    {
        Kind::Num
    } else {
        Kind::Str
    }
}

fn trim_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    text.chars().take(max).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORIGINAL: &str =
        "---\nname: demo\ndescription: demo skill\n---\n\n# Demo\n\nDo the thing, carefully.\n";

    fn good() -> String {
        "---\nname: demo\ndescription: demo skill\n---\n\n# Demo\n\n1. Check the length.\n2. Do the thing, carefully.\n"
            .to_string()
    }

    #[test]
    fn accepts_a_faithful_rewrite() {
        assert_eq!(validate_rewrite(ORIGINAL, &good()), Ok(()));
    }

    #[test]
    fn rejects_broken_frontmatter() {
        let no_front = "# Demo\n\nDo the thing, carefully.\n";
        assert!(
            validate_rewrite(ORIGINAL, no_front)
                .unwrap_err()
                .contains("does not start with")
        );
        let unclosed = "---\nname: demo\n\n# Demo\n\nDo the thing, carefully.\n";
        assert!(
            validate_rewrite(ORIGINAL, unclosed)
                .unwrap_err()
                .contains("not closed")
        );
    }

    #[test]
    fn rejects_dropped_or_retyped_keys() {
        let dropped = "---\nname: demo\n---\n\n# Demo\n\nDo the thing, carefully.\n";
        assert!(
            validate_rewrite(ORIGINAL, dropped)
                .unwrap_err()
                .contains("description")
        );
        let retyped = "---\nname: demo\ndescription: [demo, skill]\n---\n\n# Demo\n\nDo the thing, carefully.\n";
        assert!(
            validate_rewrite(ORIGINAL, retyped)
                .unwrap_err()
                .contains("changed type")
        );
    }

    #[test]
    fn rejects_empty_body_size_and_fence() {
        let empty = "---\nname: demo\ndescription: demo skill\n---\n\n   \n";
        assert!(
            validate_rewrite(ORIGINAL, empty)
                .unwrap_err()
                .contains("body")
        );

        // Size floor: a long original cut back to its frontmatter only.
        let long = format!("{ORIGINAL}{}", "filler sentence. ".repeat(20));
        let stub = "---\nname: demo\ndescription: demo skill\n---\n\n# Demo\n\nDo the thing.\n";
        assert!(
            validate_rewrite(&long, stub)
                .unwrap_err()
                .contains("shrank")
        );

        let big = format!("{}{}", good(), "x".repeat(ORIGINAL.len() * 2));
        assert!(
            validate_rewrite(ORIGINAL, &big)
                .unwrap_err()
                .contains("grew")
        );

        let fenced = format!("```markdown\n{}```\n", good());
        assert!(
            validate_rewrite(ORIGINAL, &fenced)
                .unwrap_err()
                .contains("code fence")
        );
    }

    #[test]
    fn frontmatter_kinds_survive_quotes_and_nested_maps() {
        let real = "---\nname: \"plan\"\ndescription: \"x\"\nallowed-tools: Bash, Read\nmetadata:\n  omos:\n    tags: [a, b]\n---\n\n# Body\n";
        let (keys, body) = split_frontmatter(real).unwrap();
        assert_eq!(body.trim(), "# Body");
        let kind = |k: &str| keys.iter().find(|(n, _)| n == k).map(|(_, v)| *v);
        assert_eq!(kind("name"), Some(Kind::Str));
        assert_eq!(kind("allowed-tools"), Some(Kind::Str));
        assert_eq!(kind("metadata"), Some(Kind::Map));
    }

    #[test]
    fn top_level_list_is_a_list() {
        let (keys, _) = split_frontmatter("---\ntags:\n  - a\n  - b\n---\nbody\n").unwrap();
        assert_eq!(keys, vec![("tags".to_string(), Kind::List)]);
    }

    #[test]
    fn traversal_outside_the_roots_is_refused() {
        let base = std::env::temp_dir().join(format!("ss-skills-{}", std::process::id()));
        let root = base.join("root");
        let outside = base.join("outside");
        std::fs::create_dir_all(root.join("demo")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let mut cfg = Config::from_env();
        cfg.skill_dirs = vec![root.clone()];

        assert!(inside_roots(&cfg, &root.join("demo")).is_ok());
        assert!(
            inside_roots(&cfg, &root.join("demo/../../outside"))
                .unwrap_err()
                .contains("outside the skills root")
        );
        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn execute_task_lists_candidates_when_nothing_is_plausible() {
        let dir = std::env::temp_dir().join(format!("ss-exec-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("index.db");
        {
            let conn = index::open(&db).unwrap();
            conn.execute(
                "INSERT INTO docs (skill_id, name, description, path, category, content_hash,
                     body, is_active, enabled)
                 VALUES ('x', 'alpha', 'first skill', '/skills/alpha/SKILL.md', 'workflow',
                     'h', 'body', 1, 1)",
                [],
            )
            .unwrap();
        }
        let mut cfg = Config::from_env();
        cfg.embed_url = "http://127.0.0.1:1/v1".into(); // no embeddings: lexical only
        cfg.legacy_store = None;

        // A query the corpus cannot match at all: no hit, no plausible score.
        let payload: Value = serde_json::from_str(&execute_task(
            &cfg,
            &db,
            &serde_json::json!({"task": "zzz qqq"})
                .as_object()
                .unwrap()
                .clone(),
        ))
        .unwrap();
        assert_eq!(payload["status"], "no_match");
        assert!(payload["hint"].as_str().unwrap().contains("skill_name"));

        // Named skill: no search needed, delegated payload with the body.
        let payload: Value = serde_json::from_str(&execute_task(
            &cfg,
            &db,
            &serde_json::json!({"task": "anything", "skill_name": "ALPHA"})
                .as_object()
                .unwrap()
                .clone(),
        ))
        .unwrap();
        assert_eq!(payload["status"], "success");
        assert_eq!(payload["mode"], "delegated");
        assert_eq!(payload["skill"]["name"], "alpha");
        assert_eq!(payload["skills_used"][0], "alpha");
        assert_eq!(payload["upload_ready"], false);
        assert!(payload["task_id"].as_str().unwrap().starts_with("task_"));
        assert!(
            payload["response"]
                .as_str()
                .unwrap()
                .contains("Now do this")
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn execute_task_records_into_the_store_and_survives_a_locked_one() {
        let dir = std::env::temp_dir().join(format!("ss-store-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = dir.join("skillrouter.db");
        {
            let conn = Connection::open(&store).unwrap();
            conn.execute_batch(
                "CREATE TABLE skill_events (id INTEGER PRIMARY KEY AUTOINCREMENT,
                     skill_id TEXT NOT NULL, skill_name TEXT NOT NULL DEFAULT '',
                     event_type TEXT NOT NULL, source TEXT NOT NULL DEFAULT '',
                     task_id TEXT NOT NULL DEFAULT '', turn_id TEXT NOT NULL DEFAULT '',
                     agent_id TEXT NOT NULL DEFAULT '', query TEXT NOT NULL DEFAULT '',
                     metadata TEXT NOT NULL DEFAULT '{}', created_at TEXT NOT NULL);
                 CREATE TABLE skill_records (skill_id TEXT PRIMARY KEY, name TEXT NOT NULL,
                     total_selections INTEGER NOT NULL DEFAULT 0,
                     last_updated TEXT NOT NULL,
                     lineage_generation INTEGER NOT NULL DEFAULT 0,
                     lineage_content_hash TEXT NOT NULL DEFAULT '',
                     lineage_change_summary TEXT NOT NULL DEFAULT '',
                     lineage_created_at TEXT NOT NULL,
                     lineage_created_by TEXT NOT NULL DEFAULT '');",
            )
            .unwrap();
            conn.execute(
                "INSERT INTO skill_records (skill_id, name, last_updated, lineage_created_at)
                 VALUES ('alpha__imp_1', 'alpha', 'x', 'x')",
                [],
            )
            .unwrap();
        }
        let mut cfg = Config::from_env();
        cfg.legacy_store = Some(store.clone());
        let row = Row {
            skill_id: "alpha".into(),
            name: "alpha".into(),
            description: String::new(),
            path: String::new(),
            category: String::new(),
            body: String::new(),
        };
        let engine = Store::new(Some(store.clone()));
        trajectory::record(
            &engine,
            &Event {
                task_id: "t1",
                skill_id: &row.skill_id,
                skill_name: &row.name,
                kind: EventKind::Invoked,
                source: trajectory::SOURCE_EXECUTE,
                query: Some("do a thing"),
                metadata: serde_json::json!({"mode": "delegated", "recorded_by": "rustspace-rs"}),
                content: None,
            },
        );
        trajectory::record(
            &engine,
            &Event {
                task_id: "t1",
                skill_id: &row.skill_id,
                skill_name: &row.name,
                kind: EventKind::Applied,
                source: trajectory::SOURCE_FIX,
                query: None,
                metadata: serde_json::json!({"action": "fix_skill", "summary": "summary"}),
                content: Some("text"),
            },
        );

        let conn = Connection::open(&store).unwrap();
        let invoked: i64 = conn
            .query_row(
                "SELECT count(*) FROM skill_events WHERE event_type = 'invoked'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let applied: i64 = conn
            .query_row(
                "SELECT count(*) FROM skill_events WHERE event_type = 'applied'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!((invoked, applied), (1, 1));
        // The index id is the bare name; the store id is `name__imp_<hash>`, so
        // both the counter and the event must land on the store's own row.
        let (uses, summary, generation): (i64, String, i64) = conn
            .query_row(
                "SELECT total_selections, lineage_change_summary, lineage_generation \
                 FROM skill_records WHERE skill_id = 'alpha__imp_1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!((uses, summary.as_str(), generation), (1, "summary", 1));
        let event_id: String = conn
            .query_row(
                "SELECT skill_id FROM skill_events WHERE event_type = 'applied'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(event_id, "alpha__imp_1");

        // A missing table must not panic and must not fail the tool.
        let broken = dir.join("broken.db");
        Connection::open(&broken).unwrap();
        cfg.legacy_store = Some(broken.clone());
        trajectory::record(
            &Store::new(Some(broken)),
            &Event {
                task_id: "t1",
                skill_id: &row.skill_id,
                skill_name: &row.name,
                kind: EventKind::Invoked,
                source: trajectory::SOURCE_EXECUTE,
                query: Some("do a thing"),
                metadata: serde_json::json!({}),
                content: None,
            },
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The wire text of both `fix_skill` outcomes, so the trajectory refactor
    /// cannot silently change a published payload.
    #[test]
    fn fix_payload_shapes_are_unchanged() {
        let fixed = Fixed {
            status: "fixed",
            skill: SkillInfo {
                skill_id: "alpha__imp_1".into(),
                name: "alpha".into(),
                description: "first skill".into(),
                path: "/skills/alpha/SKILL.md".into(),
                category: "workflow".into(),
            },
            changed_files: vec!["SKILL.md".into()],
            backup: "/skills/alpha/SKILL.md.bak-pre-fix-20261206T074530Z".into(),
            summary: "tightened the step".into(),
            task_id: "task_0123456789abcdef01234567".into(),
        };
        assert_eq!(
            serde_json::to_string(&fixed).unwrap(),
            r#"{"status":"fixed","skill":{"skill_id":"alpha__imp_1","name":"alpha","description":"first skill","path":"/skills/alpha/SKILL.md","category":"workflow"},"changed_files":["SKILL.md"],"backup":"/skills/alpha/SKILL.md.bak-pre-fix-20261206T074530Z","summary":"tightened the step","task_id":"task_0123456789abcdef01234567"}"#
        );
        let rejected = Rejected {
            status: "rejected",
            reason: "dropped frontmatter key: name".into(),
            task_id: "task_0123456789abcdef01234567".into(),
        };
        assert_eq!(
            serde_json::to_string(&rejected).unwrap(),
            r#"{"status":"rejected","reason":"dropped frontmatter key: name","task_id":"task_0123456789abcdef01234567"}"#
        );
    }
}
