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
