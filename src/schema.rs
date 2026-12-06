//! First-run provisioning of the two databases the engine writes.
//!
//! `skillrouter.db` and `evidence.db` used to be created by the Python
//! OpenSpace service; a fresh checkout had neither, so every trajectory and
//! evolution insert failed on a missing table. The DDL in `schema/*.sql` is the
//! live schema verbatim (see the file headers), and every statement is guarded
//! with `IF NOT EXISTS`, so running this against a populated database is a
//! schema read and an empty transaction, not a migration.

use crate::store::{BUSY_TIMEOUT, EngineError};
use rusqlite::{Connection, OpenFlags};
use std::path::Path;

/// `skillrouter.db`: skills, trajectory events, analyses.
pub const STORE_SQL: &str = include_str!("../schema/store.sql");
/// `evidence.db`: evolution jobs, packets, decisions, candidates, actions.
pub const EVIDENCE_SQL: &str = include_str!("../schema/evidence.sql");

/// Create `skillrouter.db` and its tables if they are not there yet.
pub fn init_store(path: &Path) -> Result<(), EngineError> {
    init(path, STORE_SQL)
}

/// Create `evidence.db` and its tables if they are not there yet.
pub fn init_evidence(path: &Path) -> Result<(), EngineError> {
    init(path, EVIDENCE_SQL)
}

/// Open `path` read-write (creating the file and its parent directory) and run
/// `sql` in one transaction. Safe to call on an already-populated database.
pub fn init(path: &Path, sql: &str) -> Result<(), EngineError> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let mut conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
    )?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    let tx = conn.transaction()?;
    tx.execute_batch(sql)?;
    tx.commit()?;
    Ok(())
}
