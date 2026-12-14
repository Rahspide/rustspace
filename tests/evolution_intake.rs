//! Evolution intake against temp stores built from the live schema. Never the
//! production stores: both databases are copied structure only.

use rusqlite::{Connection, params};
use rustspace::analysis::ANALYZER;
use rustspace::evolution::{drain, drain_task, job_key};
use rustspace::store::Store;
use serde_json::{Value, json};
use std::path::PathBuf;

/// The engine tables the intake reads (`skillrouter.db`).
const ENGINE: &str = "
    CREATE TABLE skill_records (
        skill_id TEXT PRIMARY KEY, name TEXT NOT NULL,
        description TEXT NOT NULL DEFAULT '', category TEXT NOT NULL DEFAULT 'workflow',
        path TEXT NOT NULL DEFAULT '', is_active INTEGER NOT NULL DEFAULT 1,
        total_selections INTEGER NOT NULL DEFAULT 0,
        total_applied INTEGER NOT NULL DEFAULT 0,
        total_completions INTEGER NOT NULL DEFAULT 0,
        total_fallbacks INTEGER NOT NULL DEFAULT 0,
        last_updated TEXT NOT NULL
    );
    CREATE TABLE skill_events (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        skill_id TEXT NOT NULL, skill_name TEXT NOT NULL DEFAULT '',
        event_type TEXT NOT NULL, source TEXT NOT NULL DEFAULT '',
        task_id TEXT NOT NULL DEFAULT '', turn_id TEXT NOT NULL DEFAULT '',
        agent_id TEXT NOT NULL DEFAULT '', query TEXT NOT NULL DEFAULT '',
        metadata TEXT NOT NULL DEFAULT '{}', created_at TEXT NOT NULL
    );
    CREATE TABLE skill_trust_observations (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        skill_id TEXT NOT NULL, observation_id TEXT NOT NULL,
        task_id TEXT NOT NULL DEFAULT '', outcome TEXT NOT NULL,
        source TEXT NOT NULL DEFAULT '',
        evidence_refs_json TEXT NOT NULL DEFAULT '[]', created_at TEXT NOT NULL,
        UNIQUE(skill_id, observation_id)
    );
    CREATE TABLE execution_analyses (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        task_id TEXT NOT NULL UNIQUE, timestamp TEXT NOT NULL,
        task_completed INTEGER NOT NULL DEFAULT 0,
        execution_note TEXT NOT NULL DEFAULT '',
        tool_issues TEXT NOT NULL DEFAULT '[]',
        skill_phase_failed_skill_ids TEXT NOT NULL DEFAULT '[]',
        candidate_for_evolution INTEGER NOT NULL DEFAULT 0,
        evolution_suggestions TEXT NOT NULL DEFAULT '[]',
        analyzed_by TEXT NOT NULL DEFAULT '', analyzed_at TEXT NOT NULL
    );
";

/// The evidence tables the intake writes (`evidence.db`), as they are live.
const EVIDENCE: &str = "
    CREATE TABLE trigger_jobs (
        job_id TEXT PRIMARY KEY, trigger_type TEXT NOT NULL, reason TEXT NOT NULL,
        reason_tags_json TEXT NOT NULL DEFAULT '[]', status TEXT NOT NULL,
        scope_json TEXT NOT NULL, manifest_watermark INTEGER NOT NULL,
        evidence_profile TEXT NOT NULL, subprofile TEXT NOT NULL,
        profile_fallback INTEGER NOT NULL DEFAULT 0,
        idempotency_key TEXT NOT NULL UNIQUE, attempts INTEGER NOT NULL DEFAULT 0,
        locked_at TEXT, locked_by TEXT, created_at TEXT NOT NULL,
        scheduled_at TEXT NOT NULL, completed_at TEXT, error TEXT, result_ref TEXT
    );
    CREATE TABLE trigger_checkpoints (
        checkpoint_name TEXT PRIMARY KEY, checkpoint_value TEXT NOT NULL,
        updated_at TEXT NOT NULL
    );
    CREATE TABLE resource_refs (
        ref_id TEXT PRIMARY KEY, ref_type TEXT NOT NULL, uri TEXT,
        session_id TEXT, task_id TEXT, parent_task_id TEXT, turn_id TEXT,
        agent_id TEXT, producer TEXT NOT NULL, created_at TEXT NOT NULL,
        reliability TEXT NOT NULL, role TEXT NOT NULL, content_hash TEXT,
        preview TEXT NOT NULL DEFAULT '', metadata_json TEXT NOT NULL DEFAULT '{}',
        contains_secret INTEGER NOT NULL DEFAULT 0,
        first_event_id TEXT NOT NULL, last_event_id TEXT NOT NULL,
        first_seen_watermark INTEGER NOT NULL, last_seen_watermark INTEGER NOT NULL
    );
    CREATE TABLE evidence_packets (
        packet_id TEXT PRIMARY KEY, trigger_job_id TEXT NOT NULL,
        packet_type TEXT NOT NULL, profile_name TEXT NOT NULL,
        subprofile TEXT NOT NULL, manifest_watermark INTEGER NOT NULL,
        build_status TEXT NOT NULL, redaction_status TEXT NOT NULL,
        missing_ref_types_json TEXT NOT NULL DEFAULT '[]',
        packet_json TEXT NOT NULL, packet_ref_id TEXT NOT NULL,
        created_at TEXT NOT NULL, updated_at TEXT NOT NULL
    );
    CREATE TABLE decision_rationales (
        decision_id TEXT PRIMARY KEY, trigger_job_id TEXT NOT NULL,
        packet_id TEXT NOT NULL, proposed_action TEXT NOT NULL,
        candidate_policy TEXT NOT NULL,
        target_skill_ids_json TEXT NOT NULL DEFAULT '[]',
        reason_summary TEXT NOT NULL DEFAULT '',
        reason_tags_json TEXT NOT NULL DEFAULT '[]',
        confidence REAL NOT NULL DEFAULT 0.0,
        risks_json TEXT NOT NULL DEFAULT '[]', source_analysis_id TEXT,
        noop_reason TEXT, analyzed_by TEXT NOT NULL DEFAULT '',
        proposal_contract_json TEXT NOT NULL DEFAULT '{}',
        created_at TEXT NOT NULL
    );
    CREATE TABLE admission_results (
        admission_id TEXT PRIMARY KEY, decision_id TEXT NOT NULL,
        packet_id TEXT NOT NULL, outcome TEXT NOT NULL,
        hard_failures_json TEXT NOT NULL DEFAULT '[]',
        warnings_json TEXT NOT NULL DEFAULT '[]',
        required_refs_checked_json TEXT NOT NULL DEFAULT '[]',
        source_validation_passed INTEGER NOT NULL DEFAULT 0,
        reviewed_by TEXT NOT NULL DEFAULT 'rule', created_at TEXT NOT NULL
    );
    CREATE TABLE evolution_candidates (
        candidate_id TEXT PRIMARY KEY, proposed_action TEXT NOT NULL,
        status TEXT NOT NULL, admission_id TEXT NOT NULL,
        source_task_ids_json TEXT NOT NULL DEFAULT '[]',
        target_skill_ids_json TEXT NOT NULL DEFAULT '[]',
        decision_id TEXT NOT NULL,
        decision_snapshot_json TEXT NOT NULL DEFAULT '{}',
        evidence_refs_json TEXT NOT NULL DEFAULT '[]',
        similar_skill_ids_json TEXT NOT NULL DEFAULT '[]',
        recurrence TEXT NOT NULL DEFAULT 'single',
        recurrence_count INTEGER NOT NULL DEFAULT 1,
        merge_key TEXT NOT NULL, created_at TEXT NOT NULL,
        updated_at TEXT NOT NULL, promoted_action_id TEXT,
        rejection_reason TEXT, last_recheck_result_json TEXT,
        blocked_reason TEXT, needed_evidence_json TEXT NOT NULL DEFAULT '[]'
    );
    CREATE UNIQUE INDEX idx_candidates_pending_merge
      ON evolution_candidates(merge_key) WHERE status='pending';
";

struct Fixture {
    dir: PathBuf,
    engine: Store,
    evidence: Store,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn fixture(name: &str) -> Fixture {
    let dir = std::env::temp_dir().join(format!("ss-evolution-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("skills/alpha")).unwrap();
    std::fs::write(
        dir.join("skills/alpha/SKILL.md"),
        "---\nname: alpha\n---\n\n# alpha\n",
    )
    .unwrap();
    let engine_db = dir.join("skillrouter.db");
    let conn = Connection::open(&engine_db).unwrap();
    conn.execute_batch(ENGINE).unwrap();
    conn.execute(
        "INSERT INTO skill_records (skill_id, name, path, last_updated)
         VALUES ('alpha__imp_1', 'alpha', ?1, '2026-12-06T00:00:00')",
        [dir.join("skills/alpha/SKILL.md").to_str().unwrap()],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO skill_events (skill_id, skill_name, event_type, source, task_id, created_at)
         VALUES ('alpha__imp_1', 'alpha', 'invoked', 'mcp_execute_task', 'task_1',
                 '2026-12-06T00:00:00')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO skill_events (skill_id, skill_name, event_type, source, task_id, created_at)
         VALUES ('alpha__imp_1', 'alpha', 'fallback', 'mcp_execute_task', 'task_1',
                 '2026-12-06T00:00:01')",
        [],
    )
    .unwrap();

    let evidence_db = dir.join("evidence.db");
    Connection::open(&evidence_db)
        .unwrap()
        .execute_batch(EVIDENCE)
        .unwrap();

    Fixture {
        engine: Store::new(Some(engine_db)),
        evidence: Store::new(Some(evidence_db)),
        dir,
    }
}

fn analysis(fixture: &Fixture, suggestions: Value) {
    analysis_for(fixture, "task_1", suggestions);
}

fn analysis_for(fixture: &Fixture, task: &str, suggestions: Value) {
    let conn = fixture.engine.connect().unwrap();
    conn.execute(
        "INSERT INTO execution_analyses
            (task_id, timestamp, task_completed, execution_note,
             candidate_for_evolution, evolution_suggestions, analyzed_by, analyzed_at)
         VALUES (?1, '2026-12-06T00:00:02', 0,
                 'the skill told the caller to pass --force and the tool rejected it',
                 1, ?2, ?3, '2026-12-06T00:00:03')",
        params![task, suggestions.to_string(), ANALYZER],
    )
    .unwrap();
}

/// The same insert with the analyzer's verdict set, so a test can produce a
/// completed task or a recorded phase failure.
fn analysis_judged(fixture: &Fixture, completed: bool, phase_failed: &[&str], suggestions: Value) {
    let conn = fixture.engine.connect().unwrap();
    conn.execute(
        "INSERT INTO execution_analyses
            (task_id, timestamp, task_completed, execution_note,
             skill_phase_failed_skill_ids,
             candidate_for_evolution, evolution_suggestions, analyzed_by, analyzed_at)
         VALUES ('task_1', '2026-12-06T00:00:02', ?1,
                 'the skill told the caller to pass --force and the tool rejected it',
                 ?2, 1, ?3, ?4, '2026-12-06T00:00:03')",
        params![
            completed,
            json!(phase_failed).to_string(),
            suggestions.to_string(),
            ANALYZER
        ],
    )
    .unwrap();
}

/// The drain's own scope, so the test writes the checkpoint the code reads.
/// Both names are read, in the same order the code reads them.
fn session() -> String {
    ["RUSTSPACE_SESSION_ID", "SKILLROUTER_SESSION_ID"]
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .map(|value| value.trim().to_string())
        .find(|value| !value.is_empty())
        .unwrap_or_else(|| "local".into())
}

fn checkpoint(fixture: &Fixture, task: &str) {
    fixture
        .evidence
        .connect()
        .unwrap()
        .execute(
            "INSERT INTO trigger_checkpoints (checkpoint_name, checkpoint_value, updated_at)
             VALUES (?1, 'drained', '2026-12-06T00:00:04')",
            [format!("analysis_intake:{}:{task}", session())],
        )
        .unwrap();
}

fn fix(target: &str, direction: &str) -> Value {
    json!([{
        "type": "fix",
        "target_skills": [target],
        "target_skill": target,
        "category": "workflow",
        "local_category_path": "workflow/alpha",
        "direction": direction,
        "capture_contract": null
    }])
}

fn count(fixture: &Fixture, sql: &str) -> i64 {
    fixture
        .evidence
        .connect()
        .unwrap()
        .query_row(sql, [], |r| r.get(0))
        .unwrap()
}

#[test]
fn trigger_job_key_is_stable_and_scoped() {
    assert_eq!(
        job_key("ses_1", "task_1"),
        "analysis:task_finished:ses_1:task_1"
    );
    assert_eq!(job_key("ses_1", "task_1"), job_key("ses_1", "task_1"));
    assert_ne!(job_key("ses_1", "task_1"), job_key("ses_2", "task_1"));
    assert_ne!(job_key("ses_1", "task_1"), job_key("ses_1", "task_2"));
}

#[test]
fn a_failed_fix_becomes_one_candidate_and_a_second_drain_adds_nothing() {
    let fixture = fixture("fix-once");
    analysis(&fixture, fix("alpha__imp_1", "stop passing --force"));
    let first = drain_task(&fixture.engine, &fixture.evidence, "task_1");
    assert_eq!(first.candidates, 1, "one FIX candidate");
    assert_eq!(first.jobs, 1);
    assert_eq!(first.packets, 1);
    assert_eq!(first.rejected, 0);

    let (action, status, blocked, tasks, admission): (String, String, String, String, String) =
        fixture
            .evidence
            .connect()
            .unwrap()
            .query_row(
                "SELECT proposed_action, status, blocked_reason, source_task_ids_json,
                        admission_id FROM evolution_candidates",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .unwrap();
    assert_eq!(action, "FIX");
    assert_eq!(status, "pending");
    assert_eq!(blocked, "awaiting_authoring");
    assert_eq!(tasks, "[\"task_1\"]");
    let outcome: String = fixture
        .evidence
        .connect()
        .unwrap()
        .query_row(
            "SELECT outcome FROM admission_results WHERE admission_id = ?1",
            [&admission],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(outcome, "direct");
    assert_eq!(count(&fixture, "SELECT count(*) FROM trigger_jobs"), 1);
    assert_eq!(count(&fixture, "SELECT count(*) FROM evidence_packets"), 1);
    assert_eq!(
        count(&fixture, "SELECT count(*) FROM trigger_checkpoints"),
        1
    );
    let key: String = fixture
        .evidence
        .connect()
        .unwrap()
        .query_row("SELECT idempotency_key FROM trigger_jobs", [], |r| r.get(0))
        .unwrap();
    assert!(
        key.starts_with("analysis:task_finished:") && key.ends_with(":task_1"),
        "{key}"
    );

    let second = drain_task(&fixture.engine, &fixture.evidence, "task_1");
    // The checkpoint drops the row before the drain ever sees it, so the second
    // pass is empty rather than a skipped row.
    assert_eq!(second.tasks, 0);
    assert_eq!(second.skipped, 0);
    assert_eq!(second.candidates, 0);
    assert_eq!(
        count(&fixture, "SELECT count(*) FROM evolution_candidates"),
        1
    );
    assert_eq!(count(&fixture, "SELECT count(*) FROM trigger_jobs"), 1);
}

#[test]
fn a_fix_without_a_known_target_is_rejected_and_writes_no_candidate() {
    let fixture = fixture("fix-unknown");
    analysis(&fixture, fix("ghost__imp_9", "do something"));
    let report = drain_task(&fixture.engine, &fixture.evidence, "task_1");
    assert_eq!(report.candidates, 0);
    assert_eq!(report.rejected, 1);
    assert_eq!(
        count(&fixture, "SELECT count(*) FROM evolution_candidates"),
        0
    );
    let failures: String = fixture
        .evidence
        .connect()
        .unwrap()
        .query_row(
            "SELECT hard_failures_json FROM admission_results",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        failures.contains("unknown_target_skill:ghost__imp_9"),
        "{failures}"
    );
    assert!(failures.contains("missing_skill_file_ref"), "{failures}");
}

#[test]
fn a_fix_named_without_the_import_hash_still_finds_the_skill() {
    let fixture = fixture("fix-bare-name");
    // The store mints `alpha__imp_1`; an analysis that names the bare `alpha`
    // the index and SKILL.md carry must reach the same skill.
    analysis(&fixture, fix("alpha", "stop passing --force"));
    let report = drain_task(&fixture.engine, &fixture.evidence, "task_1");
    assert_eq!(report.rejected, 0);
    assert_eq!(report.candidates, 1);
    let failures: String = fixture
        .evidence
        .connect()
        .unwrap()
        .query_row(
            "SELECT hard_failures_json FROM admission_results",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(failures, "[]");
}

#[test]
fn a_phase_failed_skill_is_failure_evidence_for_a_completed_task() {
    let fixture = fixture("fix-phase-failed");
    // The analyzer marked the task done but recorded the skill's phase as
    // failed: that is the fallback signal, not a task without failure.
    fixture
        .engine
        .connect()
        .unwrap()
        .execute("DELETE FROM skill_events WHERE event_type = 'fallback'", [])
        .unwrap();
    analysis_judged(
        &fixture,
        true,
        &["alpha__imp_1"],
        fix("alpha__imp_1", "add a manual fallback"),
    );
    let report = drain_task(&fixture.engine, &fixture.evidence, "task_1");
    assert_eq!(report.rejected, 0);
    assert_eq!(report.candidates, 1);
    let (outcome, failures): (String, String) = fixture
        .evidence
        .connect()
        .unwrap()
        .query_row(
            "SELECT outcome, hard_failures_json FROM admission_results",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(outcome, "direct");
    assert_eq!(failures, "[]");
}

#[test]
fn a_phase_failed_ghost_skill_is_still_rejected() {
    let fixture = fixture("fix-phase-failed-ghost");
    analysis_judged(
        &fixture,
        true,
        &["alpha__imp_1"],
        fix("ghost", "do something"),
    );
    let report = drain_task(&fixture.engine, &fixture.evidence, "task_1");
    assert_eq!(report.candidates, 0);
    assert_eq!(report.rejected, 1);
    let failures: String = fixture
        .evidence
        .connect()
        .unwrap()
        .query_row(
            "SELECT hard_failures_json FROM admission_results",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        failures.contains("unknown_target_skill:ghost"),
        "{failures}"
    );
    assert!(failures.contains("missing_failure_evidence"), "{failures}");
}

#[test]
fn a_skill_file_ref_hashes_the_file_the_index_found() {
    let mut fixture = fixture("skill-file-index");
    // The registry row was written on a host with a different tree, so its path
    // is dead here; the index records where the sweep found the same skill.
    fixture
        .engine
        .connect()
        .unwrap()
        .execute(
            "UPDATE skill_records SET path = '/nonexistent/optional-skills/alpha/SKILL.md'
              WHERE skill_id = 'alpha__imp_1'",
            [],
        )
        .unwrap();
    let index_db = fixture.dir.join("index.db");
    rustspace::index::open(&index_db)
        .unwrap()
        .execute(
            "INSERT INTO docs (skill_id, name, description, path, content_hash, body)
             VALUES ('alpha', 'alpha', '', ?1, 'x', '# alpha')",
            [fixture.dir.join("skills/alpha/SKILL.md").to_str().unwrap()],
        )
        .unwrap();
    let engine = std::mem::replace(&mut fixture.engine, Store::new(None));
    fixture.engine = engine.with_index(index_db);

    analysis(&fixture, fix("alpha__imp_1", "stop passing --force"));
    let report = drain_task(&fixture.engine, &fixture.evidence, "task_1");
    assert_eq!(report.candidates, 1);

    let (hash, preview, uri): (String, String, String) = fixture
        .evidence
        .connect()
        .unwrap()
        .query_row(
            "SELECT content_hash, preview, uri FROM resource_refs
              WHERE ref_type = 'skill_file'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(hash.len(), 16, "sha256 prefix of the file body");
    assert!(preview.contains("# alpha"), "{preview}");
    assert_eq!(
        uri,
        fixture.dir.join("skills/alpha/SKILL.md").to_str().unwrap()
    );
    assert_eq!(
        count(
            &fixture,
            "SELECT count(*) FROM resource_refs WHERE ref_type = 'skill_file'
              AND content_hash IS NOT NULL AND content_hash != ''"
        ),
        1
    );
}

/// The reused ref keeps the first row, so a `uri` from a tree that moved has to
/// be rewritten; the content hash that makes the ref reusable stays.
#[test]
fn a_reused_skill_file_ref_repairs_a_dead_uri() {
    let mut fixture = fixture("skill-file-moved");
    fixture
        .engine
        .connect()
        .unwrap()
        .execute(
            "UPDATE skill_records SET path = '/nonexistent/optional-skills/alpha/SKILL.md'
              WHERE skill_id = 'alpha__imp_1'",
            [],
        )
        .unwrap();
    let index_db = fixture.dir.join("index.db");
    rustspace::index::open(&index_db)
        .unwrap()
        .execute(
            "INSERT INTO docs (skill_id, name, description, path, content_hash, body)
             VALUES ('alpha', 'alpha', '', ?1, 'x', '# alpha')",
            [fixture.dir.join("skills/alpha/SKILL.md").to_str().unwrap()],
        )
        .unwrap();
    let engine = std::mem::replace(&mut fixture.engine, Store::new(None));
    fixture.engine = engine.with_index(index_db);

    analysis(&fixture, fix("alpha__imp_1", "stop passing --force"));
    drain_task(&fixture.engine, &fixture.evidence, "task_1");
    let dead = "/home/opencode/optional-skills/alpha/SKILL.md";
    fixture
        .evidence
        .connect()
        .unwrap()
        .execute("UPDATE resource_refs SET uri = ?1", [dead])
        .unwrap();

    analysis_for(
        &fixture,
        "task_2",
        fix("alpha__imp_1", "stop passing --force"),
    );
    drain_task(&fixture.engine, &fixture.evidence, "task_2");

    let (uri, hash, metadata): (String, String, String) = fixture
        .evidence
        .connect()
        .unwrap()
        .query_row(
            "SELECT uri, content_hash, metadata_json FROM resource_refs
              WHERE ref_type = 'skill_file'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        uri,
        fixture.dir.join("skills/alpha/SKILL.md").to_str().unwrap()
    );
    assert_eq!(hash.len(), 16);
    assert!(metadata.contains("skills/alpha/SKILL.md"), "{metadata}");
    assert_eq!(
        count(
            &fixture,
            "SELECT count(*) FROM resource_refs WHERE ref_type = 'skill_file'"
        ),
        1
    );
}

#[test]
fn a_derived_suggestion_waits_as_a_candidate() {
    let fixture = fixture("derived");
    analysis(
        &fixture,
        json!([{
            "type": "derived",
            "target_skills": ["alpha__imp_1"],
            "target_skill": "alpha__imp_1",
            "category": "workflow",
            "local_category_path": "workflow/alpha",
            "direction": "split the release workflow out",
            "capture_contract": null
        }]),
    );
    let report = drain_task(&fixture.engine, &fixture.evidence, "task_1");
    assert_eq!(report.candidates, 1);
    let (action, warnings): (String, String) = fixture
        .evidence
        .connect()
        .unwrap()
        .query_row(
            "SELECT c.proposed_action, a.warnings_json
               FROM evolution_candidates c JOIN admission_results a
                 ON a.admission_id = c.admission_id",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(action, "DERIVED");
    assert!(
        warnings.contains("provisional_evolution_disabled"),
        "{warnings}"
    );
}

#[test]
fn a_captured_suggestion_without_a_contract_is_rejected() {
    let fixture = fixture("captured-no-contract");
    analysis(
        &fixture,
        json!([{
            "type": "captured",
            "target_skills": [],
            "target_skill": "",
            "category": "workflow",
            "local_category_path": "workflow/alpha",
            "direction": "capture the release workflow",
            "capture_contract": null
        }]),
    );
    let report = drain_task(&fixture.engine, &fixture.evidence, "task_1");
    assert_eq!(report.rejected, 1);
    let failures: String = fixture
        .evidence
        .connect()
        .unwrap()
        .query_row(
            "SELECT hard_failures_json FROM admission_results",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(failures.contains("no_evidence_claims"), "{failures}");
    assert!(failures.contains("decision_policy_reject"), "{failures}");
}

#[test]
fn a_captured_suggestion_with_an_incomplete_contract_is_still_rejected() {
    let fixture = fixture("captured-incomplete-contract");
    analysis(
        &fixture,
        json!([{
            "type": "captured",
            "target_skills": [],
            "target_skill": "",
            "category": "workflow",
            "local_category_path": "workflow/alpha",
            "direction": "capture the release workflow",
            "capture_contract": {
                "capability": "",
                "validation_summary": "",
                "procedure_refs": ["analysis:task_1"]
            }
        }]),
    );
    let report = drain_task(&fixture.engine, &fixture.evidence, "task_1");
    assert_eq!((report.candidates, report.rejected), (0, 1));
    assert_eq!(
        count(&fixture, "SELECT count(*) FROM evolution_candidates"),
        0
    );
    let failures: String = fixture
        .evidence
        .connect()
        .unwrap()
        .query_row(
            "SELECT hard_failures_json FROM admission_results",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(failures.contains("missing_capability"), "{failures}");
    assert!(
        failures.contains("missing_validation_summary"),
        "{failures}"
    );
}

#[test]
fn a_second_task_with_the_same_proposal_merges_into_one_candidate() {
    let fixture = fixture("merge");
    analysis(&fixture, fix("alpha__imp_1", "stop passing --force"));
    drain_task(&fixture.engine, &fixture.evidence, "task_1");

    // The same proposal from another task: one pending candidate, recurrence 2.
    fixture
        .engine
        .connect()
        .unwrap()
        .execute(
            "INSERT INTO skill_events (skill_id, skill_name, event_type, source, task_id, created_at)
             VALUES ('alpha__imp_1', 'alpha', 'invoked', 'mcp_execute_task', 'task_2',
                     '2026-12-06T01:00:00'),
                    ('alpha__imp_1', 'alpha', 'fallback', 'mcp_execute_task', 'task_2',
                     '2026-12-06T01:00:01')",
            [],
        )
        .unwrap();
    fixture
        .engine
        .connect()
        .unwrap()
        .execute(
            "INSERT INTO execution_analyses
                (task_id, timestamp, task_completed, execution_note,
                 candidate_for_evolution, evolution_suggestions, analyzed_by, analyzed_at)
             VALUES ('task_2', '2026-12-06T01:00:01', 0, 'same failure as task_1',
                     1, ?1, ?2, '2026-12-06T01:00:02')",
            params![
                fix("alpha__imp_1", "stop passing --force").to_string(),
                ANALYZER
            ],
        )
        .unwrap();
    let report = drain_task(&fixture.engine, &fixture.evidence, "task_2");
    assert_eq!(report.merged, 1);
    let (count, recurrence, tasks): (i64, i64, String) = fixture
        .evidence
        .connect()
        .unwrap()
        .query_row(
            "SELECT count(*), max(recurrence_count), max(source_task_ids_json)
               FROM evolution_candidates",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(count, 1);
    assert_eq!(recurrence, 2);
    assert!(
        tasks.contains("task_1") && tasks.contains("task_2"),
        "{tasks}"
    );
}

#[test]
fn a_retriage_keeps_a_candidate_that_already_left_the_intake_park() {
    let fixture = fixture("merge-keeps-admission");
    let derived = json!([{
        "type": "derived",
        "target_skills": ["alpha__imp_1"],
        "target_skill": "alpha__imp_1",
        "category": "workflow",
        "local_category_path": "workflow/alpha",
        "direction": "split the release workflow out",
        "capture_contract": null
    }]);
    analysis(&fixture, derived.clone());
    drain_task(&fixture.engine, &fixture.evidence, "task_1");
    let (before, decision): (String, String) = fixture
        .evidence
        .connect()
        .unwrap()
        .query_row(
            "SELECT admission_id, decision_id FROM evolution_candidates",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    // What `evolve --admit` does: a stricter admission and the authoring park.
    fixture
        .evidence
        .connect()
        .unwrap()
        .execute(
            "UPDATE evolution_candidates SET blocked_reason = 'awaiting_authoring'",
            [],
        )
        .unwrap();

    // The same proposal from another task re-triages into the same candidate.
    fixture
        .engine
        .connect()
        .unwrap()
        .execute(
            "INSERT INTO skill_events (skill_id, skill_name, event_type, source, task_id, created_at)
             VALUES ('alpha__imp_1', 'alpha', 'invoked', 'mcp_execute_task', 'task_2',
                     '2026-12-06T01:00:00'),
                    ('alpha__imp_1', 'alpha', 'fallback', 'mcp_execute_task', 'task_2',
                     '2026-12-06T01:00:01')",
            [],
        )
        .unwrap();
    fixture
        .engine
        .connect()
        .unwrap()
        .execute(
            "INSERT INTO execution_analyses
                (task_id, timestamp, task_completed, execution_note,
                 candidate_for_evolution, evolution_suggestions, analyzed_by, analyzed_at)
             VALUES ('task_2', '2026-12-06T01:00:01', 0, 'same failure as task_1',
                     1, ?1, ?2, '2026-12-06T01:00:02')",
            params![derived.to_string(), ANALYZER],
        )
        .unwrap();
    let second = drain_task(&fixture.engine, &fixture.evidence, "task_2");
    assert_eq!(second.merged, 1);
    let (blocked, after, after_decision): (String, String, String) = fixture
        .evidence
        .connect()
        .unwrap()
        .query_row(
            "SELECT blocked_reason, admission_id, decision_id FROM evolution_candidates",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(blocked, "awaiting_authoring");
    assert_eq!(after, before, "the admitted row stays attached");
    assert_eq!(
        after_decision, decision,
        "the decision stays with its admission row"
    );
}

/// The limit applies to what is left after the checkpoint dedupe, so a drained
/// history longer than the limit cannot starve a fresh analysis.
#[test]
fn a_drained_history_does_not_push_a_fresh_analysis_past_the_limit() {
    let fixture = fixture("dedupe-before-limit");
    for task in ["task_1", "task_2", "task_3"] {
        analysis_for(&fixture, task, fix("alpha__imp_1", "stop passing --force"));
        checkpoint(&fixture, task);
    }
    analysis_for(
        &fixture,
        "task_4",
        fix("alpha__imp_1", "stop passing --force"),
    );

    let report = drain(&fixture.engine, &fixture.evidence, 1);
    assert_eq!(
        report.tasks, 1,
        "the one row the limit kept is the fresh one"
    );
    assert_eq!(report.skipped, 0);
    assert_eq!(
        count(
            &fixture,
            "SELECT count(*) FROM trigger_checkpoints WHERE checkpoint_name LIKE '%:task_4'"
        ),
        1,
        "the fresh task was the one drained"
    );
    let key: String = fixture
        .evidence
        .connect()
        .unwrap()
        .query_row("SELECT idempotency_key FROM trigger_jobs", [], |r| r.get(0))
        .unwrap();
    assert!(key.ends_with(":task_4"), "{key}");
}
