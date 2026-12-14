//! The one owner of the SQLite stores the engine writes.
//!
//! Every write goes through a short-lived connection with a 5 s busy timeout
//! and "log and continue" semantics: a locked or missing `skillrouter.db` must
//! never turn an MCP tool call into an error. That policy used to live inline
//! in `skills.rs`; it lives here now so the analysis and evolution modules
//! cannot re-invent it.

use rusqlite::{Connection, OpenFlags};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Every engine connection waits this long before giving up on a lock. The
/// index timer and the trajectory writer share `skillrouter.db`, so this is the
/// only thing keeping them from failing each other.
pub const BUSY_TIMEOUT: Duration = Duration::from_millis(5000);

/// The error the engine modules speak. `Http` carries the status code so a
/// retry decision is a type, not a string search; `Model` is an unusable model
/// reply.
#[derive(Debug)]
pub enum EngineError {
    Io(std::io::Error),
    Db(rusqlite::Error),
    Http(u16, String),
    Model(String),
}

impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "io: {e}"),
            Self::Db(e) => write!(f, "db: {e}"),
            Self::Http(code, body) => write!(f, "HTTP {code}: {body}"),
            Self::Model(message) => write!(f, "model: {message}"),
        }
    }
}

impl std::error::Error for EngineError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            Self::Db(e) => Some(e),
            Self::Http(..) | Self::Model(_) => None,
        }
    }
}

impl From<std::io::Error> for EngineError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<rusqlite::Error> for EngineError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Db(error)
    }
}

fn connect(path: &Path, flags: OpenFlags) -> Result<Connection, EngineError> {
    let conn = Connection::open_with_flags(path, flags)?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    Ok(conn)
}

/// Read-only connection with the engine busy timeout.
pub fn open_ro(path: &Path) -> Result<Connection, EngineError> {
    connect(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
}

/// Read-write connection with the engine busy timeout.
pub fn open_rw(path: &Path) -> Result<Connection, EngineError> {
    connect(path, OpenFlags::SQLITE_OPEN_READ_WRITE)
}

/// The store a tool may write to. `None` when the deployment has no OpenSpace
/// store: the crate then runs without trajectory recording, not in error.
pub struct Store {
    path: Option<PathBuf>,
    index: Option<PathBuf>,
}

impl Store {
    pub fn new(path: Option<PathBuf>) -> Self {
        Self { path, index: None }
    }

    /// The index that knows where each skill file lives on this host.
    pub fn with_index(mut self, index: PathBuf) -> Self {
        self.index = Some(index);
        self
    }

    pub fn index(&self) -> Option<&Path> {
        self.index.as_deref()
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Read-write connection with the busy timeout; an error is explicit.
    pub fn connect(&self) -> Result<Connection, EngineError> {
        let path = self.path.as_deref().ok_or_else(|| {
            EngineError::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "no store configured",
            ))
        })?;
        open_rw(path)
    }

    /// Best effort: a missing file, a lock or a failed statement is logged and
    /// the caller keeps going. The closure's value comes back only on success.
    pub fn write<T>(&self, write: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Option<T> {
        let path = self.path.as_deref()?;
        if !path.is_file() {
            return None;
        }
        let conn = match self.connect() {
            Ok(conn) => conn,
            Err(e) => {
                tracing::warn!("store not writable ({}): {e}", path.display());
                return None;
            }
        };
        match write(&conn) {
            Ok(value) => Some(value),
            Err(e) => {
                tracing::warn!("store record skipped: {e}");
                None
            }
        }
    }
}

// ------------------------------------------------------------- cloud bindings

/// The original client's `skill_cloud_bindings` DDL, verbatim (`sync_state`
/// included, CHECK and all): the Python client and this one read the same rows
/// out of the same `openspace.db`, so a column added here would be a column it
/// cannot read. Only this table is taken — `skill_local_classifications` and
/// `package_cache` have no reader in this crate yet.
const CLOUD_BINDINGS_DDL: &str = "
CREATE TABLE IF NOT EXISTS skill_cloud_bindings (
    local_skill_id TEXT PRIMARY KEY,
    cloud_skill_id TEXT UNIQUE,
    local_path TEXT NOT NULL DEFAULT '',
    package_id_at_pull TEXT,
    package_path_at_pull TEXT,
    package_snapshot_version_at_pull TEXT,
    current_package_id TEXT,
    current_package_path TEXT,
    source_cloud_skill_id TEXT,
    manifest_hash TEXT,
    local_content_hash TEXT,
    sync_state TEXT NOT NULL DEFAULT 'clean'
        CHECK(sync_state IN ('clean', 'dirty', 'conflict', 'uploaded', 'metadata_only')),
    last_pulled_at TEXT,
    last_pushed_at TEXT
);
CREATE INDEX IF NOT EXISTS idx_skill_cloud_bindings_cloud
    ON skill_cloud_bindings(cloud_skill_id);
";

/// One import's row. A bundle answer carries no package metadata, so those
/// columns stay NULL rather than guessed; `sync_state` is `clean` and the pull
/// stamp is now, which is what an import is.
pub struct CloudBinding<'a> {
    pub local_skill_id: &'a str,
    pub cloud_skill_id: &'a str,
    pub local_path: &'a str,
    /// The package selector the bundle was imported under, when there was one.
    pub package_path: Option<&'a str>,
}

/// The cloud id bound to a local skill id, or `None` when unbound — and `None`
/// on any db failure too: an unreadable store means "unbound", never an error.
pub fn cloud_id_for_local(store: &Path, local_skill_id: &str) -> Option<String> {
    let conn = open_ro(store).ok()?;
    conn.query_row(
        "SELECT cloud_skill_id FROM skill_cloud_bindings WHERE local_skill_id = ?1",
        [local_skill_id],
        |row| row.get::<_, Option<String>>(0),
    )
    .ok()
    .flatten()
    .filter(|id| !id.is_empty())
}

/// The local id already bound to a cloud skill, so a re-import updates that row
/// instead of minting a second one.
pub fn local_id_for_cloud(store: &Path, cloud_skill_id: &str) -> Option<String> {
    let conn = open_ro(store).ok()?;
    conn.query_row(
        "SELECT local_skill_id FROM skill_cloud_bindings WHERE cloud_skill_id = ?1",
        [cloud_skill_id],
        |row| row.get::<_, String>(0),
    )
    .ok()
}

/// Create the table if absent, then upsert the row. `false` on any failure: the
/// import has already succeeded by then, and a lost mapping is not an import
/// error.
pub fn record_cloud_binding(store: &Path, binding: &CloudBinding<'_>) -> bool {
    let conn = match open_rw(store) {
        Ok(conn) => conn,
        Err(e) => {
            tracing::warn!("cloud binding skipped ({}): {e}", store.display());
            return false;
        }
    };
    let written = conn
        .execute_batch(CLOUD_BINDINGS_DDL)
        .and_then(|()| {
            conn.execute(
                "INSERT INTO skill_cloud_bindings (
                     local_skill_id, cloud_skill_id, local_path,
                     package_id_at_pull, package_path_at_pull,
                     package_snapshot_version_at_pull, current_package_id,
                     current_package_path, source_cloud_skill_id, manifest_hash,
                     local_content_hash, sync_state, last_pulled_at, last_pushed_at)
                 VALUES (?1, ?2, ?3, NULL, ?4, NULL, NULL, ?4, NULL, NULL, NULL, 'clean',
                         ?5, NULL)
                 ON CONFLICT(local_skill_id) DO UPDATE SET
                     cloud_skill_id=excluded.cloud_skill_id,
                     local_path=excluded.local_path,
                     package_id_at_pull=excluded.package_id_at_pull,
                     package_path_at_pull=excluded.package_path_at_pull,
                     package_snapshot_version_at_pull=excluded.package_snapshot_version_at_pull,
                     current_package_id=excluded.current_package_id,
                     current_package_path=excluded.current_package_path,
                     source_cloud_skill_id=excluded.source_cloud_skill_id,
                     manifest_hash=excluded.manifest_hash,
                     local_content_hash=excluded.local_content_hash,
                     sync_state=excluded.sync_state,
                     last_pulled_at=excluded.last_pulled_at,
                     last_pushed_at=excluded.last_pushed_at",
                rusqlite::params![
                    binding.local_skill_id,
                    binding.cloud_skill_id,
                    binding.local_path,
                    binding.package_path,
                    format!("{}Z", stamp_iso()),
                ],
            )
        })
        .map(|_| ());
    match written {
        Ok(()) => true,
        Err(e) => {
            tracing::warn!("cloud binding skipped: {e}");
            false
        }
    }
}

pub fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// `20261206T074530Z`, the backup suffix.
pub fn stamp_utc() -> String {
    let (y, mo, d, h, mi, s) = civil(now_secs());
    format!("{y:04}{mo:02}{d:02}T{h:02}{mi:02}{s:02}Z")
}

/// `2026-12-06T07:45:30`, the timestamp `skillrouter.db` stores.
pub fn stamp_iso() -> String {
    let (y, mo, d, h, mi, s) = civil(now_secs());
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}")
}

/// Unix seconds to UTC civil time (Howard Hinnant's days-to-civil).
pub fn civil(secs: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (
        y,
        m as u32,
        d as u32,
        (rem / 3600) as u32,
        ((rem % 3600) / 60) as u32,
        (rem % 60) as u32,
    )
}

/// sha256 as lowercase hex. Content hashes and minted ids both use it; `sha2`
/// is already a dependency, so no `uuid` was added.
pub fn sha256_hex(text: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

static ID_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Mint an id from clock + process counter + seed: stable under a frozen clock
/// for the same call order, unique across calls. `uuid` avoided on purpose.
pub fn mint_id(prefix: &str, seed: &str) -> String {
    let n = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let digest = sha256_hex(&format!("{nanos}:{n}:{seed}"));
    format!("{prefix}_{}", &digest[..24])
}

/// The `_uuid8` tail of a `{name}__v{gen}_{uuid8}` skill id: eight hex chars
/// from the same clock + counter source as `mint_id`.
pub fn uuid8(seed: &str) -> String {
    mint_id("u", seed)
        .strip_prefix("u_")
        .map(|rest| rest[..8].to_string())
        .unwrap_or_default()
}

/// The name an imported skill's id is built from: `name__imp_<hash>` and the
/// bare `name` the index and the skill files use are the same skill.
pub fn skill_base(id: &str) -> &str {
    match id.rsplit_once("__imp_") {
        Some((base, hash)) if !base.is_empty() && !hash.is_empty() => base,
        _ => id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_imported_id_reduces_to_its_name() {
        assert_eq!(skill_base("skill__imp_abc"), "skill");
        assert_eq!(
            skill_base("shellcheck-configuration__imp_47fc7506"),
            "shellcheck-configuration"
        );
        assert_eq!(skill_base("skill"), "skill");
        assert_eq!(skill_base("skill__imp_"), "skill__imp_");
        assert_eq!(skill_base("__imp_abc"), "__imp_abc");
    }

    #[test]
    fn civil_matches_the_calendar() {
        assert_eq!(civil(0), (1970, 1, 1, 0, 0, 0));
        assert_eq!(civil(1_700_000_000), (2023, 11, 14, 22, 13, 20));
        assert_eq!(civil(1_798_531_200), (2026, 12, 29, 8, 0, 0));
    }

    #[test]
    fn stamps_have_the_two_shapes_on_disk() {
        assert!(stamp_utc().ends_with('Z'));
        assert_eq!(stamp_utc().len(), 16);
        assert_eq!(stamp_iso().len(), 19);
    }

    #[test]
    fn sha256_hex_matches_the_known_vector() {
        assert_eq!(
            sha256_hex(""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn minted_ids_are_prefixed_and_distinct() {
        let a = mint_id("task", "alpha");
        let b = mint_id("task", "alpha");
        assert!(a.starts_with("task_"));
        assert_eq!(a.len(), "task_".len() + 24);
        assert_ne!(a, b);
    }

    #[test]
    fn cloud_bindings_schema_is_idempotent_and_the_row_survives_a_reimport() {
        let dir = std::env::temp_dir().join(format!("ss-cloud-bindings-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("openspace.db");
        Connection::open(&db).unwrap();

        let first = CloudBinding {
            local_skill_id: "alpha__imp_1",
            cloud_skill_id: "cs_1",
            local_path: "/skills/alpha",
            package_path: Some("pk_1"),
        };
        // Two writes: the DDL runs twice and the table takes it once.
        assert!(record_cloud_binding(&db, &first));
        assert!(record_cloud_binding(&db, &first));

        let columns: Vec<String> = {
            let conn = Connection::open(&db).unwrap();
            let mut stmt = conn
                .prepare("PRAGMA table_info(skill_cloud_bindings)")
                .unwrap();
            let mapped = stmt.query_map([], |row| row.get::<_, String>(1)).unwrap();
            mapped.filter_map(Result::ok).collect()
        };
        assert_eq!(
            columns,
            [
                "local_skill_id",
                "cloud_skill_id",
                "local_path",
                "package_id_at_pull",
                "package_path_at_pull",
                "package_snapshot_version_at_pull",
                "current_package_id",
                "current_package_path",
                "source_cloud_skill_id",
                "manifest_hash",
                "local_content_hash",
                "sync_state",
                "last_pulled_at",
                "last_pushed_at",
            ],
            "the original client's columns, in its order"
        );

        let (rows, state, pulled, id_at_pull): (i64, String, String, Option<String>) = {
            let conn = Connection::open(&db).unwrap();
            conn.query_row(
                "SELECT count(*), max(sync_state), max(last_pulled_at), max(package_id_at_pull)
                 FROM skill_cloud_bindings",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap()
        };
        assert_eq!(rows, 1, "a second write updates, it does not duplicate");
        assert_eq!(state, "clean");
        assert!(pulled.ends_with('Z'), "{pulled}");
        assert_eq!(id_at_pull, None, "an unset hash stays NULL, never ''");

        assert_eq!(
            cloud_id_for_local(&db, "alpha__imp_1").as_deref(),
            Some("cs_1")
        );
        assert_eq!(
            local_id_for_cloud(&db, "cs_1").as_deref(),
            Some("alpha__imp_1")
        );
        // Unknown ids and a store with no table read as unbound.
        assert_eq!(cloud_id_for_local(&db, "nope"), None);
        assert_eq!(
            cloud_id_for_local(&dir.join("missing.db"), "alpha__imp_1"),
            None
        );
        Connection::open(dir.join("plain.db")).unwrap();
        assert_eq!(
            cloud_id_for_local(&dir.join("plain.db"), "alpha__imp_1"),
            None
        );

        // A different local id for the same cloud skill keeps the unique index
        // honest: the write is refused, not silently duplicated.
        assert!(!record_cloud_binding(
            &db,
            &CloudBinding {
                local_skill_id: "beta__imp_2",
                ..first
            }
        ));
        assert_eq!(cloud_id_for_local(&db, "beta__imp_2"), None);

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn write_lands_and_a_missing_store_is_silent() {
        let dir = std::env::temp_dir().join(format!("ss-store-unit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("skillrouter.db");
        Connection::open(&db)
            .unwrap()
            .execute_batch("CREATE TABLE t (v TEXT)")
            .unwrap();

        let store = Store::new(Some(db.clone()));
        assert_eq!(
            store.write(|conn| conn.execute("INSERT INTO t (v) VALUES ('x')", [])),
            Some(1)
        );
        let count: i64 = Connection::open(&db)
            .unwrap()
            .query_row("SELECT count(*) FROM t", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 1);

        let missing = Store::new(Some(dir.join("nope.db")));
        assert_eq!(
            missing.write(|conn| conn.execute("CREATE TABLE t (v TEXT)", [])),
            None
        );
        let unconfigured = Store::new(None);
        assert!(unconfigured.connect().is_err());
        assert_eq!(
            unconfigured.write(|conn| conn.execute("SELECT 1", [])),
            None
        );

        std::fs::remove_dir_all(&dir).ok();
    }
}
