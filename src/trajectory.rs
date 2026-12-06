//! Trajectory recording: the one writer of the rows a tool call leaves in
//! `skillrouter.db`.
//!
//! `execute_task` and `fix_skill` both go through `record`; analysis and
//! evolution will append here too. Recording is best effort and never fails a
//! caller (`Store::write` logs and continues).
//!
//! The Python engine wrote `skill_events` on selection and on application and
//! bumped the `skill_records` counters/lineage in the same transaction. This
//! module keeps those rows and adds `task_id`, `status` and elapsed time to the
//! event metadata so a later analysis can close the loop.

use crate::store::{Store, mint_id, sha256_hex, stamp_iso};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;

/// `skill_events.source` for `execute_task`.
pub const SOURCE_EXECUTE: &str = "mcp_execute_task";
/// `skill_events.source` for `fix_skill`.
pub const SOURCE_FIX: &str = "mcp_fix_skill";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventKind {
    /// The skill was selected and handed to the caller; bumps `total_selections`.
    Invoked,
    /// The skill file changed; bumps the `lineage_*` block.
    Applied,
    /// The call did not produce a trace to apply; recorded as a `fallback`
    /// event, the schema's only "did not complete" type.
    Failed,
}

impl EventKind {
    pub fn wire(self) -> &'static str {
        match self {
            Self::Invoked => "invoked",
            Self::Applied => "applied",
            Self::Failed => "fallback",
        }
    }
}

/// One trajectory entry. The plan's shape carried `task_id`, skill, kind,
/// source and metadata; `skill_name`, `query` and `content` are here because
/// the existing `skill_events` rows and the lineage hash need them.
pub struct Event<'a> {
    pub task_id: &'a str,
    pub skill_id: &'a str,
    pub skill_name: &'a str,
    pub kind: EventKind,
    pub source: &'a str,
    /// Stored in `skill_events.query`; the caller owns the truncation.
    pub query: Option<&'a str>,
    pub metadata: Value,
    /// New file contents for `Applied`, hashed into `lineage_content_hash`.
    pub content: Option<&'a str>,
}

/// One `task_id` per tool call. Deterministic prefix, random tail.
pub fn new_task_id(seed: &str) -> String {
    mint_id("task", seed)
}

/// Append one event and its counters in one short transaction.
pub fn record(store: &Store, event: &Event<'_>) -> Option<()> {
    store.write(|conn| {
        let tx = conn.unchecked_transaction()?;
        let id = store_skill_id(&tx, event.skill_id, event.skill_name)?;
        let now = stamp_iso();
        let event_skill_id = id.as_deref().unwrap_or(event.skill_id);

        match event.kind {
            EventKind::Invoked => {
                insert_event(&tx, event, event_skill_id, event.query.unwrap_or(""), &now)?;
                if let Some(id) = id {
                    tx.execute(
                        "UPDATE skill_records
                            SET total_selections = total_selections + 1, last_updated = ?2
                          WHERE skill_id = ?1",
                        params![id, now],
                    )?;
                }
            }
            EventKind::Applied => {
                let hash = event.content.map(sha256_hex).unwrap_or_default();
                let summary = event
                    .metadata
                    .get("summary")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if let Some(id) = &id {
                    tx.execute(
                        "UPDATE skill_records
                            SET lineage_generation = lineage_generation + 1,
                                lineage_content_hash = ?2,
                                lineage_change_summary = ?3,
                                lineage_created_at = ?4,
                                lineage_created_by = ?5,
                                last_updated = ?4
                          WHERE skill_id = ?1",
                        params![id, hash, summary, now, event.source],
                    )?;
                }
                insert_event(&tx, event, event_skill_id, "", &now)?;
            }
            EventKind::Failed => {
                insert_event(&tx, event, event_skill_id, event.query.unwrap_or(""), &now)?;
            }
        }
        tx.commit()
    })
}

fn insert_event(
    conn: &Connection,
    event: &Event<'_>,
    skill_id: &str,
    query: &str,
    now: &str,
) -> rusqlite::Result<usize> {
    conn.execute(
        "INSERT INTO skill_events
             (skill_id, skill_name, event_type, source, task_id, query, metadata, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            skill_id,
            event.skill_name,
            event.kind.wire(),
            event.source,
            event.task_id,
            query,
            event.metadata.to_string(),
            now
        ],
    )
}

/// The store keeps imported skills under `name__imp_<hash>` while the index
/// keeps the bare name, so the id is resolved by id first, then by name.
fn store_skill_id(conn: &Connection, id: &str, name: &str) -> rusqlite::Result<Option<String>> {
    if let Some(found) = conn
        .query_row(
            "SELECT skill_id FROM skill_records WHERE skill_id = ?1",
            [id],
            |r| r.get::<_, String>(0),
        )
        .optional()?
    {
        return Ok(Some(found));
    }
    conn.query_row(
        "SELECT skill_id FROM skill_records WHERE name = ?1 LIMIT 1",
        [name],
        |r| r.get::<_, String>(0),
    )
    .optional()
}
