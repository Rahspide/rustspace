//! First-run provisioning: an empty directory becomes two usable databases.
//!
//! The schema comes from `schema/*.sql`, which is the live OpenSpace DDL, so
//! these tests also check that the checked-in DDL is complete: a missing table
//! or a renamed column shows up as a failed insert, not as a surprise in
//! production.

use rusqlite::{Connection, params};
use serde_json::json;
use skillrouter::analysis::ANALYZER;
use skillrouter::evolution;
use skillrouter::schema;
use skillrouter::store::Store;
use skillrouter::trajectory::{self, Event, EventKind};
use std::collections::BTreeSet;
use std::path::PathBuf;

/// `skillrouter.db` (`/data/rustspace/openspace.db`, `.schema`).
const STORE_TABLES: [&str; 16] = [
    "execution_analyses",
    "package_cache",
    "package_path_index",
    "skill_cloud_bindings",
    "skill_events",
    "skill_judgments",
    "skill_lineage_parents",
    "skill_local_classifications",
    "skill_records",
    "skill_tags",
    "skill_tool_deps",
    "skill_trust_observations",
    "sqlite_sequence",
    "tool_execution_history",
    "tool_quality_meta",
    "tool_quality_records",
];

/// `evidence.db` (`/data/rustspace/evidence.db`, `.schema`).
const EVIDENCE_TABLES: [&str; 17] = [
    "admission_results",
    "behavior_eval_results",
    "decision_evidence_claims",
    "decision_rationales",
    "evidence_events",
    "evidence_packets",
    "evolution_action_failures",
    "evolution_actions",
    "evolution_candidates",
    "quality_signal_index",
    "resource_ref_links",
    "resource_ref_observations",
    "resource_refs",
    "sqlite_sequence",
    "trigger_checkpoints",
    "trigger_jobs",
    "validation_results",
];

struct Fixture {
    dir: PathBuf,
    store_db: PathBuf,
    evidence_db: PathBuf,
    store: Store,
    evidence: Store,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// An empty directory, then `init` — with the parent of both databases missing,
/// so directory creation is exercised too.
fn fresh(name: &str) -> Fixture {
    let dir = std::env::temp_dir().join(format!("ss-schema-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let store_db = dir.join("data/skillrouter.db");
    let evidence_db = dir.join("data/evidence.db");
    schema::init_store(&store_db).unwrap();
    schema::init_evidence(&evidence_db).unwrap();
    Fixture {
        store: Store::new(Some(store_db.clone())),
        evidence: Store::new(Some(evidence_db.clone())),
        dir,
        store_db,
        evidence_db,
    }
}

fn tables(path: &PathBuf) -> BTreeSet<String> {
    let conn = Connection::open(path).unwrap();
    let mut stmt = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
        .unwrap();
    let rows = stmt.query_map([], |r| r.get::<_, String>(0)).unwrap();
    rows.collect::<rusqlite::Result<_>>().unwrap()
}

fn integrity(path: &PathBuf) -> String {
    Connection::open(path)
        .unwrap()
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap()
}

fn count(store: &Store, sql: &str) -> i64 {
    store
        .connect()
        .unwrap()
        .query_row(sql, [], |r| r.get(0))
        .unwrap()
}

#[test]
fn init_creates_both_databases_with_the_live_table_sets() {
    let fixture = fresh("tables");

    assert!(fixture.store_db.is_file());
    assert!(fixture.evidence_db.is_file());
    assert_eq!(integrity(&fixture.store_db), "ok");
    assert_eq!(integrity(&fixture.evidence_db), "ok");

    let store_tables = tables(&fixture.store_db);
    let evidence_tables = tables(&fixture.evidence_db);
    let expected_store: BTreeSet<String> = STORE_TABLES.iter().map(|s| s.to_string()).collect();
    let expected_evidence: BTreeSet<String> =
        EVIDENCE_TABLES.iter().map(|s| s.to_string()).collect();
    assert_eq!(
        store_tables, expected_store,
        "skillrouter.db table set differs from the live database"
    );
    assert_eq!(
        evidence_tables, expected_evidence,
        "evidence.db table set differs from the live database"
    );
}

#[test]
fn init_again_is_a_no_op() {
    let fixture = fresh("idempotent");
    let before = (
        tables(&fixture.store_db),
        tables(&fixture.evidence_db),
        count(&fixture.store, "SELECT count(*) FROM skill_records"),
        count(
            &fixture.evidence,
            "SELECT count(*) FROM evolution_candidates",
        ),
    );

    schema::init_store(&fixture.store_db).unwrap();
    schema::init_evidence(&fixture.evidence_db).unwrap();

    let after = (
        tables(&fixture.store_db),
        tables(&fixture.evidence_db),
        count(&fixture.store, "SELECT count(*) FROM skill_records"),
        count(
            &fixture.evidence,
            "SELECT count(*) FROM evolution_candidates",
        ),
    );
    assert_eq!(before, after);
    assert_eq!(integrity(&fixture.store_db), "ok");
    assert_eq!(integrity(&fixture.evidence_db), "ok");
}

#[test]
fn trajectory_and_evolution_insert_into_a_fresh_pair() {
    let fixture = fresh("write");

    fixture
        .store
        .connect()
        .unwrap()
        .execute(
            "INSERT INTO skill_records
                 (skill_id, name, path, lineage_created_at, first_seen, last_updated)
             VALUES ('alpha__imp_1', 'alpha', '/skills/alpha/SKILL.md',
                     '2026-12-06T00:00:00', '2026-12-06T00:00:00', '2026-12-06T00:00:00')",
            [],
        )
        .unwrap();

    let task_id = trajectory::new_task_id("alpha");
    trajectory::record(
        &fixture.store,
        &Event {
            task_id: &task_id,
            skill_id: "alpha",
            skill_name: "alpha",
            kind: EventKind::Invoked,
            source: trajectory::SOURCE_EXECUTE,
            query: Some("rename files"),
            metadata: json!({"task_id": task_id}),
            content: None,
        },
    )
    .expect("trajectory::record must write into a freshly initialized store");
    assert_eq!(
        count(&fixture.store, "SELECT count(*) FROM skill_events"),
        1
    );
    assert_eq!(
        count(
            &fixture.store,
            "SELECT total_selections FROM skill_records WHERE skill_id = 'alpha__imp_1'"
        ),
        1
    );

    // One analyzer suggestion, enough to walk intake to a candidate row.
    fixture
        .store
        .connect()
        .unwrap()
        .execute(
            "INSERT INTO execution_analyses
                 (task_id, timestamp, task_completed, execution_note,
                  candidate_for_evolution, evolution_suggestions, analyzed_by, analyzed_at)
             VALUES (?1, '2026-12-06T00:00:02', 0,
                     'the skill asks for a flag the tool rejects',
                     1, ?2, ?3, '2026-12-06T00:00:03')",
            params![
                task_id,
                json!([{
                    "type": "fix",
                    "target_skills": ["alpha__imp_1"],
                    "target_skill": "alpha__imp_1",
                    "category": "workflow",
                    "local_category_path": "workflow/alpha",
                    "direction": "drop the bogus flag",
                    "capture_contract": null
                }])
                .to_string(),
                ANALYZER
            ],
        )
        .unwrap();

    let report = evolution::drain(&fixture.store, &fixture.evidence, 10);
    assert_eq!(report.tasks, 1);
    assert_eq!(report.candidates, 1, "one candidate expected: {report:?}");
    assert_eq!(
        count(&fixture.evidence, "SELECT count(*) FROM trigger_jobs"),
        1
    );
    assert_eq!(
        count(
            &fixture.evidence,
            "SELECT count(*) FROM evolution_candidates WHERE status = 'pending'"
        ),
        1
    );

    // Re-running init over populated databases must not touch the rows.
    schema::init_store(&fixture.store_db).unwrap();
    schema::init_evidence(&fixture.evidence_db).unwrap();
    assert_eq!(
        count(
            &fixture.evidence,
            "SELECT count(*) FROM evolution_candidates"
        ),
        1
    );
    assert_eq!(
        count(&fixture.store, "SELECT count(*) FROM skill_events"),
        1
    );
}
