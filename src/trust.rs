//! Trust promotion pass: provisional skills with repeated successes get a
//! deterministic check of their `SKILL.md` and move to `trusted` with no model
//! call. Failures demote in `analysis::report_result`; this pass is the way
//! back up.

use crate::config::Config;
use crate::evolution_authoring::validate_existing;
use crate::store::{Store, sha256_hex, stamp_iso};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::path::PathBuf;

/// Successes after the last failure needed before a skill is a candidate.
pub const MIN_SUCCESSES: usize = 2;
/// Candidates examined per pass; the loop stops after this many.
pub const MAX_CANDIDATES: usize = 20;

/// Outcome counters of one pass.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Report {
    /// Candidates (>=2 successes) that were validated.
    pub checked: usize,
    pub promoted: usize,
    pub rejected: usize,
    /// Throttled candidates or a lost race.
    pub skipped: usize,
    /// Store errors; the caller counts these as failed steps.
    pub failed: usize,
}

struct Provisional {
    skill_id: String,
    name: String,
    path: String,
}

struct SuccessEvidence {
    through_obs_id: i64,
    task_ids: Vec<String>,
}

enum Outcome {
    Promoted,
    Rejected,
    /// Already evaluated at this success barrier and file hash: does not use
    /// the candidate limit.
    Throttled,
    /// Lost a race: the conditional update found no provisional row.
    Skipped,
}

pub fn promote_pass(cfg: &Config, engine: &Store) -> Report {
    promote_pass_with_limit(cfg, engine, MAX_CANDIDATES)
}

pub fn promote_pass_with_limit(cfg: &Config, engine: &Store, limit: usize) -> Report {
    let mut report = Report::default();
    let provisional = match provisional_skills(engine) {
        Ok(rows) => rows,
        Err(error) => {
            report.failed += 1;
            tracing::warn!("trust pass: cannot list provisional skills: {error}");
            return report;
        }
    };
    let mut candidates = 0usize;
    for skill in provisional {
        if candidates >= limit {
            break;
        }
        let evidence = match success_evidence(engine, &skill.skill_id) {
            Ok(Some(evidence)) => evidence,
            Ok(None) => continue,
            Err(error) => {
                report.failed += 1;
                tracing::warn!(
                    "trust pass: cannot read observations for {}: {error}",
                    skill.skill_id
                );
                continue;
            }
        };
        match evaluate(cfg, engine, &skill, &evidence) {
            Ok(Outcome::Throttled) => report.skipped += 1,
            Ok(Outcome::Promoted) => {
                candidates += 1;
                report.checked += 1;
                report.promoted += 1;
            }
            Ok(Outcome::Rejected) => {
                candidates += 1;
                report.checked += 1;
                report.rejected += 1;
            }
            Ok(Outcome::Skipped) => {
                candidates += 1;
                report.skipped += 1;
            }
            Err(error) => {
                candidates += 1;
                report.failed += 1;
                tracing::warn!("trust pass: {} failed: {error}", skill.skill_id);
            }
        }
    }
    report
}

fn provisional_skills(engine: &Store) -> Result<Vec<Provisional>, String> {
    let conn = engine.connect().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare(
            "SELECT skill_id, name, path FROM skill_records
              WHERE trust_state = 'provisional' ORDER BY skill_id",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            Ok(Provisional {
                skill_id: row.get(0)?,
                name: row.get(1)?,
                path: row.get(2)?,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

/// Successes whose id is past the last failure's; `None` below two distinct
/// tasks. Task ids are distinct because `observation_id = task:{task_id}`.
fn success_evidence(engine: &Store, skill_id: &str) -> Result<Option<SuccessEvidence>, String> {
    let conn = engine.connect().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare(
            "SELECT id, task_id, outcome FROM skill_trust_observations
              WHERE skill_id = ?1 ORDER BY id",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([skill_id], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .map_err(|e| e.to_string())?;
    let mut observations = Vec::new();
    for row in rows {
        observations.push(row.map_err(|e| e.to_string())?);
    }
    let last_failure = observations
        .iter()
        .filter(|(_, _, outcome)| outcome == "failure")
        .map(|(id, _, _)| *id)
        .max()
        .unwrap_or(0);
    let mut successes = observations
        .into_iter()
        .filter(|(id, _, outcome)| outcome == "success" && *id > last_failure);
    let mut task_ids: Vec<String> = Vec::new();
    let mut through_obs_id = last_failure;
    let mut count = 0usize;
    if let Some((id, task_id, _)) = successes.next() {
        through_obs_id = id;
        task_ids.push(task_id);
        count = 1;
    }
    for (id, task_id, _) in successes {
        through_obs_id = id;
        if !task_ids.contains(&task_id) {
            task_ids.push(task_id);
            count += 1;
        }
    }
    if count < MIN_SUCCESSES {
        return Ok(None);
    }
    Ok(Some(SuccessEvidence {
        through_obs_id,
        task_ids,
    }))
}

fn evaluate(
    cfg: &Config,
    engine: &Store,
    skill: &Provisional,
    evidence: &SuccessEvidence,
) -> Result<Outcome, String> {
    let (content, path_reason) = match skill_path(cfg, skill) {
        Ok(path) => (
            path.and_then(|path| std::fs::read_to_string(path).ok()),
            None,
        ),
        Err(reason) => (None, Some(reason)),
    };
    let content_hash = content.as_deref().map(sha256_hex).unwrap_or_default();
    {
        let conn = engine.connect().map_err(|e| e.to_string())?;
        if throttled(
            &conn,
            &skill.skill_id,
            evidence.through_obs_id,
            &content_hash,
        )
        .map_err(|e| e.to_string())?
        {
            return Ok(Outcome::Throttled);
        }
    }
    let failures = match (&content, path_reason) {
        (_, Some(reason)) => vec![reason],
        (Some(text), None) => validate_existing(text).failures,
        (None, None) => vec!["skill_file_not_found".to_string()],
    };
    if !failures.is_empty() {
        record_rejection(engine, skill, evidence, &content_hash, &failures)?;
        return Ok(Outcome::Rejected);
    }
    if apply_promotion(engine, skill, evidence, &content_hash)? {
        Ok(Outcome::Promoted)
    } else {
        Ok(Outcome::Skipped)
    }
}

/// Recorded path first, then the index, then a direct scan of the skill roots.
/// A skill id that could step outside a root (`..`, separators, empty) never
/// reaches the join.
fn skill_path(cfg: &Config, skill: &Provisional) -> Result<Option<PathBuf>, String> {
    if let Some(path) = crate::index::skill_file(
        Some(&cfg.index_db),
        &skill.skill_id,
        &skill.name,
        &skill.path,
    ) {
        return Ok(Some(path));
    }
    if !safe_skill_id(&skill.skill_id) {
        return Err("invalid_skill_id".to_string());
    }
    Ok(cfg
        .skill_dirs
        .iter()
        .map(|root| root.join(&skill.skill_id).join("SKILL.md"))
        .find(|path| path.is_file()))
}

fn safe_skill_id(skill_id: &str) -> bool {
    !skill_id.is_empty()
        && skill_id != "."
        && skill_id != ".."
        && !skill_id.contains("..")
        && !skill_id.contains('/')
        && !skill_id.contains('\\')
        && !skill_id.contains('\0')
}

/// The last `trust_evaluated` already covered this success barrier and this
/// exact file; a new success or an edited file clears the throttle.
fn throttled(
    conn: &Connection,
    skill_id: &str,
    through_obs_id: i64,
    content_hash: &str,
) -> rusqlite::Result<bool> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT metadata FROM skill_events
              WHERE skill_id = ?1 AND event_type = 'trust_evaluated'
              ORDER BY id DESC LIMIT 1",
            [skill_id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(raw) = raw else { return Ok(false) };
    let value: Value = serde_json::from_str(&raw).unwrap_or_else(|_| json!({}));
    let last = value
        .get("through_obs_id")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let last_hash = value
        .get("content_hash")
        .and_then(Value::as_str)
        .unwrap_or_default();
    Ok(last >= through_obs_id && last_hash == content_hash)
}

fn record_rejection(
    engine: &Store,
    skill: &Provisional,
    evidence: &SuccessEvidence,
    content_hash: &str,
    failures: &[String],
) -> Result<(), String> {
    let conn = engine.connect().map_err(|e| e.to_string())?;
    let now = stamp_iso();
    insert_event(
        &conn,
        skill,
        "trust_evaluated",
        &json!({
            "through_obs_id": evidence.through_obs_id,
            "content_hash": content_hash,
            "verdict": "rejected",
            "reasons": failures,
        }),
        &now,
    )
    .map_err(|e| e.to_string())
}

/// Short transaction: the update only fires while the skill is still
/// `provisional`, so a concurrent change is never overwritten. Returns false
/// when no row moved; nothing is written then.
fn apply_promotion(
    engine: &Store,
    skill: &Provisional,
    evidence: &SuccessEvidence,
    content_hash: &str,
) -> Result<bool, String> {
    let conn = engine.connect().map_err(|e| e.to_string())?;
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let changed = tx
        .execute(
            "UPDATE skill_records SET trust_state = 'trusted'
              WHERE skill_id = ?1 AND trust_state = 'provisional'",
            [&skill.skill_id],
        )
        .map_err(|e| e.to_string())?;
    if changed != 1 {
        return Ok(false);
    }
    let now = stamp_iso();
    insert_event(
        &tx,
        skill,
        "trust_promoted",
        &json!({
            "through_obs_id": evidence.through_obs_id,
            "content_hash": content_hash,
            "successes": evidence.task_ids.len(),
            "task_ids": evidence.task_ids,
            "verdict": "approved",
        }),
        &now,
    )
    .map_err(|e| e.to_string())?;
    insert_event(
        &tx,
        skill,
        "trust_evaluated",
        &json!({
            "through_obs_id": evidence.through_obs_id,
            "content_hash": content_hash,
            "verdict": "approved",
        }),
        &now,
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(true)
}

fn insert_event(
    conn: &Connection,
    skill: &Provisional,
    event_type: &str,
    metadata: &Value,
    now: &str,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO skill_events
             (skill_id, skill_name, event_type, source, metadata, created_at)
         VALUES (?1, ?2, ?3, 'trust_pass', ?4, ?5)",
        params![
            skill.skill_id,
            skill.name,
            event_type,
            metadata.to_string(),
            now
        ],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::LlmProtocol;
    use crate::schema;

    const VALID: &str = "---\nname: alpha\ndescription: alpha skill\nallowed-tools:\n  - bash\n---\n\n# alpha\n\n1. Run the thing.\n";

    fn fixture(name: &str) -> (std::path::PathBuf, Config, Store) {
        let dir = std::env::temp_dir().join(format!("ss-trust-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let skills = dir.join("skills");
        let evolved = dir.join("evolved");
        std::fs::create_dir_all(&skills).unwrap();
        std::fs::create_dir_all(&evolved).unwrap();
        let db = dir.join("skillrouter.db");
        schema::init_store(&db).unwrap();
        let cfg = Config {
            skill_dirs: vec![skills, evolved.clone()],
            index_db: dir.join("index.db"),
            embed_url: String::new(),
            embed_model: String::new(),
            embed_key: String::new(),
            mcp_addr: String::new(),
            dashboard_addr: String::new(),
            dashboard_dist: None,
            legacy_store: Some(db.clone()),
            evidence_db: dir.join("evidence.db"),
            evolution_root: dir.join("evolution"),
            evolved_dir: evolved,
            llm_url: String::new(),
            llm_model: String::new(),
            llm_protocol: LlmProtocol::Openai,
            llm_key: String::new(),
        };
        let store = Store::new(Some(db));
        (dir, cfg, store)
    }

    fn add_skill(store: &Store, path: &str) {
        store
            .connect()
            .unwrap()
            .execute(
                "INSERT INTO skill_records
                     (skill_id, name, path, trust_state, lineage_origin,
                      lineage_created_at, first_seen, last_updated)
                 VALUES ('alpha__imp_1', 'alpha', ?1, 'provisional', 'FIXED',
                         '2026-12-06T00:00:00', '2026-12-06T00:00:00', '2026-12-06T00:00:00')",
                [path],
            )
            .unwrap();
    }

    fn observe(store: &Store, task_id: &str, outcome: &str) -> i64 {
        let conn = store.connect().unwrap();
        conn.execute(
            "INSERT INTO skill_trust_observations
                 (skill_id, observation_id, task_id, outcome, source, created_at)
             VALUES ('alpha__imp_1', ?1, ?2, ?3, 'task_result', '2026-12-06T00:00:00')",
            params![format!("task:{task_id}"), task_id, outcome],
        )
        .unwrap();
        conn.last_insert_rowid()
    }

    fn write_skill(dir: &std::path::Path, content: &str) -> String {
        let path = dir.join("skills/alpha/SKILL.md");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, content).unwrap();
        path.display().to_string()
    }

    fn trust_state(store: &Store) -> String {
        store
            .connect()
            .unwrap()
            .query_row(
                "SELECT trust_state FROM skill_records WHERE skill_id = 'alpha__imp_1'",
                [],
                |r| r.get(0),
            )
            .unwrap()
    }

    fn events(store: &Store, event_type: &str) -> Vec<Value> {
        let conn = store.connect().unwrap();
        let mut stmt = conn
            .prepare("SELECT metadata FROM skill_events WHERE event_type = ?1 ORDER BY id")
            .unwrap();
        let rows = stmt
            .query_map([event_type], |r| r.get::<_, String>(0))
            .unwrap();
        rows.map(|r| serde_json::from_str(&r.unwrap()).unwrap())
            .collect()
    }

    #[test]
    fn two_successes_on_different_tasks_promote_a_valid_skill() {
        let (dir, cfg, store) = fixture("promote");
        let path = write_skill(&dir, VALID);
        add_skill(&store, &path);
        observe(&store, "task_a", "success");
        let last = observe(&store, "task_b", "success");
        let report = promote_pass(&cfg, &store);
        assert_eq!(
            report,
            Report {
                checked: 1,
                promoted: 1,
                rejected: 0,
                skipped: 0,
                failed: 0
            }
        );
        assert_eq!(trust_state(&store), "trusted");
        let promoted = events(&store, "trust_promoted");
        assert_eq!(promoted.len(), 1);
        assert_eq!(promoted[0]["through_obs_id"], last);
        assert_eq!(promoted[0]["content_hash"], sha256_hex(VALID));
        assert_eq!(promoted[0]["successes"], 2);
        assert_eq!(promoted[0]["task_ids"], json!(["task_a", "task_b"]));
        assert_eq!(promoted[0]["verdict"], "approved");
        let evaluated = events(&store, "trust_evaluated");
        assert_eq!(evaluated.len(), 1);
        assert_eq!(evaluated[0]["verdict"], "approved");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn one_success_is_not_enough() {
        let (dir, cfg, store) = fixture("one");
        let path = write_skill(&dir, VALID);
        add_skill(&store, &path);
        observe(&store, "task_a", "success");
        let report = promote_pass(&cfg, &store);
        assert_eq!(report.checked, 0);
        assert_eq!(report.promoted, 0);
        assert_eq!(trust_state(&store), "provisional");
        assert!(events(&store, "trust_evaluated").is_empty());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn successes_before_the_last_failure_do_not_count() {
        let (dir, cfg, store) = fixture("barrier");
        let path = write_skill(&dir, VALID);
        add_skill(&store, &path);
        observe(&store, "task_a", "success");
        observe(&store, "task_b", "success");
        observe(&store, "task_c", "failure");
        observe(&store, "task_d", "success");
        // Only task_d is after the failure.
        assert_eq!(promote_pass(&cfg, &store).promoted, 0);
        assert_eq!(trust_state(&store), "provisional");
        observe(&store, "task_e", "success");
        assert_eq!(promote_pass(&cfg, &store).promoted, 1);
        let promoted = events(&store, "trust_promoted");
        assert_eq!(promoted[0]["task_ids"], json!(["task_d", "task_e"]));
        assert_eq!(trust_state(&store), "trusted");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn an_invalid_skill_is_rejected_and_stays_provisional() {
        let (dir, cfg, store) = fixture("rejected");
        let broken = "no frontmatter here";
        let path = write_skill(&dir, broken);
        add_skill(&store, &path);
        observe(&store, "task_a", "success");
        let last = observe(&store, "task_b", "success");
        let report = promote_pass(&cfg, &store);
        assert_eq!(
            report,
            Report {
                checked: 1,
                promoted: 0,
                rejected: 1,
                skipped: 0,
                failed: 0
            }
        );
        assert_eq!(trust_state(&store), "provisional");
        let evaluated = events(&store, "trust_evaluated");
        assert_eq!(evaluated.len(), 1);
        assert_eq!(evaluated[0]["verdict"], "rejected");
        assert_eq!(evaluated[0]["through_obs_id"], last);
        assert_eq!(evaluated[0]["content_hash"], sha256_hex(broken));
        assert!(
            evaluated[0]["reasons"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r == "frontmatter_missing")
        );
        assert!(events(&store, "trust_promoted").is_empty());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_missing_file_is_rejected_without_failing_the_pass() {
        let (dir, cfg, store) = fixture("missing");
        add_skill(&store, &dir.join("nope/SKILL.md").display().to_string());
        observe(&store, "task_a", "success");
        observe(&store, "task_b", "success");
        let report = promote_pass(&cfg, &store);
        assert_eq!((report.checked, report.rejected, report.failed), (1, 1, 0));
        let evaluated = events(&store, "trust_evaluated");
        assert_eq!(evaluated[0]["reasons"], json!(["skill_file_not_found"]));
        assert_eq!(trust_state(&store), "provisional");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn the_same_success_barrier_and_hash_are_skipped_until_things_change() {
        let (dir, cfg, store) = fixture("throttle");
        let path = write_skill(&dir, "no frontmatter here");
        add_skill(&store, &path);
        observe(&store, "task_a", "success");
        observe(&store, "task_b", "success");
        assert_eq!(promote_pass(&cfg, &store).rejected, 1);
        // Same observations, same file: skipped, no second event.
        let second = promote_pass(&cfg, &store);
        assert_eq!((second.checked, second.skipped), (0, 1));
        assert_eq!(events(&store, "trust_evaluated").len(), 1);
        // A new success clears the throttle.
        observe(&store, "task_c", "success");
        assert_eq!(promote_pass(&cfg, &store).rejected, 1);
        assert_eq!(events(&store, "trust_evaluated").len(), 2);
        // An edited file clears it too.
        std::fs::write(&path, VALID).unwrap();
        assert_eq!(promote_pass(&cfg, &store).promoted, 1);
        assert_eq!(trust_state(&store), "trusted");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn one_pass_examines_at_most_the_candidate_limit() {
        let (dir, cfg, store) = fixture("limit");
        for index in 0..3 {
            let skill_id = format!("skill_{index}");
            let path = dir.join(format!("skills/{skill_id}/SKILL.md"));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, VALID).unwrap();
            let conn = store.connect().unwrap();
            conn.execute(
                "INSERT INTO skill_records
                     (skill_id, name, path, trust_state, lineage_origin,
                      lineage_created_at, first_seen, last_updated)
                 VALUES (?1, ?1, ?2, 'provisional', 'FIXED',
                         '2026-12-06T00:00:00', '2026-12-06T00:00:00', '2026-12-06T00:00:00')",
                params![skill_id, path.display().to_string()],
            )
            .unwrap();
            for task in ["task_a", "task_b"] {
                conn.execute(
                    "INSERT INTO skill_trust_observations
                         (skill_id, observation_id, task_id, outcome, source, created_at)
                     VALUES (?1, ?2, ?3, 'success', 'task_result', '2026-12-06T00:00:00')",
                    params![skill_id, format!("task:{task}"), task],
                )
                .unwrap();
            }
        }
        let first = promote_pass_with_limit(&cfg, &store, 2);
        assert_eq!((first.checked, first.promoted), (2, 2));
        let second = promote_pass_with_limit(&cfg, &store, 2);
        assert_eq!((second.checked, second.promoted), (1, 1));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_conditional_update_leaves_a_changed_row_alone() {
        let (dir, cfg, store) = fixture("race");
        let path = write_skill(&dir, VALID);
        add_skill(&store, &path);
        observe(&store, "task_a", "success");
        observe(&store, "task_b", "success");
        let skill = provisional_skills(&store).unwrap().remove(0);
        let evidence = success_evidence(&store, &skill.skill_id).unwrap().unwrap();
        store
            .connect()
            .unwrap()
            .execute(
                "UPDATE skill_records SET trust_state = 'trusted'
                  WHERE skill_id = 'alpha__imp_1'",
                [],
            )
            .unwrap();
        assert!(
            !apply_promotion(&store, &skill, &evidence, &sha256_hex(VALID)).unwrap(),
            "row already changed must not be promoted again"
        );
        assert!(events(&store, "trust_promoted").is_empty());
        assert!(events(&store, "trust_evaluated").is_empty());
        let _ = cfg;
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn throttled_skills_do_not_consume_the_candidate_limit() {
        let (dir, cfg, store) = fixture("throttled-limit");
        let bad = "no frontmatter here";
        for index in 0..20 {
            let skill_id = format!("skill_{index:02}");
            let path = dir.join(format!("skills/{skill_id}/SKILL.md"));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, bad).unwrap();
            let conn = store.connect().unwrap();
            conn.execute(
                "INSERT INTO skill_records
                     (skill_id, name, path, trust_state, lineage_origin,
                      lineage_created_at, first_seen, last_updated)
                 VALUES (?1, ?1, ?2, 'provisional', 'FIXED',
                         '2026-12-06T00:00:00', '2026-12-06T00:00:00', '2026-12-06T00:00:00')",
                params![skill_id, path.display().to_string()],
            )
            .unwrap();
            let mut last = 0i64;
            for task in ["task_a", "task_b"] {
                conn.execute(
                    "INSERT INTO skill_trust_observations
                         (skill_id, observation_id, task_id, outcome, source, created_at)
                     VALUES (?1, ?2, ?3, 'success', 'task_result', '2026-12-06T00:00:00')",
                    params![skill_id, format!("task:{task}"), task],
                )
                .unwrap();
                last = conn.last_insert_rowid();
            }
            conn.execute(
                "INSERT INTO skill_events (skill_id, skill_name, event_type, source, metadata, created_at)
                 VALUES (?1, ?1, 'trust_evaluated', 'trust_pass', ?2, '2026-12-06T00:00:00')",
                params![
                    skill_id,
                    json!({
                        "through_obs_id": last,
                        "content_hash": sha256_hex(bad),
                        "verdict": "rejected",
                    })
                    .to_string()
                ],
            )
            .unwrap();
        }
        let path = dir.join("skills/zeta/SKILL.md");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, VALID).unwrap();
        let conn = store.connect().unwrap();
        conn.execute(
            "INSERT INTO skill_records
                 (skill_id, name, path, trust_state, lineage_origin,
                  lineage_created_at, first_seen, last_updated)
             VALUES ('zeta', 'zeta', ?1, 'provisional', 'FIXED',
                     '2026-12-06T00:00:00', '2026-12-06T00:00:00', '2026-12-06T00:00:00')",
            [path.display().to_string()],
        )
        .unwrap();
        for task in ["task_a", "task_b"] {
            conn.execute(
                "INSERT INTO skill_trust_observations
                     (skill_id, observation_id, task_id, outcome, source, created_at)
                 VALUES ('zeta', ?1, ?2, 'success', 'task_result', '2026-12-06T00:00:00')",
                params![format!("task:{task}"), task],
            )
            .unwrap();
        }
        let report = promote_pass(&cfg, &store);
        assert_eq!(
            report,
            Report {
                checked: 1,
                promoted: 1,
                rejected: 0,
                skipped: 20,
                failed: 0
            }
        );
        let state: String = conn
            .query_row(
                "SELECT trust_state FROM skill_records WHERE skill_id = 'zeta'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(state, "trusted");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_traversal_skill_id_is_rejected_without_touching_the_filesystem() {
        let (dir, cfg, store) = fixture("traversal");
        let conn = store.connect().unwrap();
        conn.execute(
            "INSERT INTO skill_records
                 (skill_id, name, path, trust_state, lineage_origin,
                  lineage_created_at, first_seen, last_updated)
             VALUES ('../escape', 'escape', ?1, 'provisional', 'FIXED',
                     '2026-12-06T00:00:00', '2026-12-06T00:00:00', '2026-12-06T00:00:00')",
            [dir.join("nope/SKILL.md").display().to_string()],
        )
        .unwrap();
        for task in ["task_a", "task_b"] {
            conn.execute(
                "INSERT INTO skill_trust_observations
                     (skill_id, observation_id, task_id, outcome, source, created_at)
                 VALUES ('../escape', ?1, ?2, 'success', 'task_result', '2026-12-06T00:00:00')",
                params![format!("task:{task}"), task],
            )
            .unwrap();
        }
        drop(conn);
        let report = promote_pass(&cfg, &store);
        assert_eq!((report.checked, report.rejected, report.failed), (1, 1, 0));
        let evaluated = events(&store, "trust_evaluated");
        assert_eq!(evaluated[0]["reasons"], json!(["invalid_skill_id"]));
        let state: String = store
            .connect()
            .unwrap()
            .query_row(
                "SELECT trust_state FROM skill_records WHERE skill_id = '../escape'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(state, "provisional");
        std::fs::remove_dir_all(dir).ok();
    }
}
