//! Engine store and trajectory contracts, against a temp database built from
//! the live schema. Never the production store.

use rusqlite::Connection;
use serde_json::json;
use skillrouter::store::Store;
use skillrouter::trajectory::{self, Event, EventKind};

/// The subset of `skillrouter.db` the trajectory writer touches.
const SCHEMA: &str = "
    CREATE TABLE skill_events (
        skill_id TEXT NOT NULL,
        skill_name TEXT NOT NULL DEFAULT '',
        event_type TEXT NOT NULL,
        source TEXT,
        task_id TEXT NOT NULL DEFAULT '',
        turn_id TEXT,
        agent_id TEXT,
        query TEXT,
        metadata TEXT,
        created_at TEXT NOT NULL
    );
    CREATE TABLE skill_records (
        skill_id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        total_selections INTEGER NOT NULL DEFAULT 0,
        last_updated TEXT,
        lineage_generation INTEGER NOT NULL DEFAULT 0,
        lineage_content_hash TEXT NOT NULL DEFAULT '',
        lineage_change_summary TEXT NOT NULL DEFAULT '',
        lineage_created_at TEXT,
        lineage_created_by TEXT
    );
";

fn temp_store(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ss-engine-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("skillrouter.db");
    let conn = Connection::open(&db).unwrap();
    conn.execute_batch(SCHEMA).unwrap();
    conn.execute(
        "INSERT INTO skill_records (skill_id, name) VALUES ('alpha__imp_1', 'alpha')",
        [],
    )
    .unwrap();
    db
}

#[test]
fn trajectory_writes_one_event_and_bumps_the_counter() {
    let db = temp_store("trajectory");
    let task_id = trajectory::new_task_id("alpha");
    trajectory::record(
        &Store::new(Some(db.clone())),
        &Event {
            task_id: &task_id,
            skill_id: "alpha",
            skill_name: "alpha",
            kind: EventKind::Invoked,
            source: trajectory::SOURCE_EXECUTE,
            query: Some("do a thing"),
            metadata: json!({"mode": "delegated", "recorded_by": "skillrouter-rs"}),
            content: None,
        },
    )
    .expect("record");

    let conn = Connection::open(&db).unwrap();
    let rows: i64 = conn
        .query_row("SELECT count(*) FROM skill_events", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 1);
    let (skill_id, event_type, stored_task): (String, String, String) = conn
        .query_row(
            "SELECT skill_id, event_type, task_id FROM skill_events",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(skill_id, "alpha__imp_1");
    assert_eq!(event_type, "invoked");
    assert_eq!(stored_task, task_id);
    let selections: i64 = conn
        .query_row(
            "SELECT total_selections FROM skill_records WHERE skill_id = 'alpha__imp_1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(selections, 1);

    std::fs::remove_dir_all(db.parent().unwrap()).ok();
}

#[test]
fn applied_event_moves_the_lineage_generation() {
    let db = temp_store("lineage");
    trajectory::record(
        &Store::new(Some(db.clone())),
        &Event {
            task_id: "task_1",
            skill_id: "alpha",
            skill_name: "alpha",
            kind: EventKind::Applied,
            source: trajectory::SOURCE_FIX,
            query: None,
            metadata: json!({"action": "fix_skill", "summary": "tightened the step"}),
            content: Some("# alpha\n"),
        },
    )
    .expect("record");

    let conn = Connection::open(&db).unwrap();
    let (generation, summary, hash): (i64, String, String) = conn
        .query_row(
            "SELECT lineage_generation, lineage_change_summary, lineage_content_hash
               FROM skill_records WHERE skill_id = 'alpha__imp_1'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(generation, 1);
    assert_eq!(summary, "tightened the step");
    assert_eq!(hash, skillrouter::store::sha256_hex("# alpha\n"));
    let event_type: String = conn
        .query_row("SELECT event_type FROM skill_events", [], |r| r.get(0))
        .unwrap();
    assert_eq!(event_type, "applied");

    std::fs::remove_dir_all(db.parent().unwrap()).ok();
}
