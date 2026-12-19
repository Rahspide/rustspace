//! Dashboard API: the `/api/v1` routes the React SPA calls, plus the built
//! `dist` served as static files. Paths and response key names follow
//! `openspace/entrypoints/dashboard/server.py` (the Flask app); the data comes
//! from the legacy OpenSpace SQLite store, read-only.
//!
//! Deviations from the Flask app, all deliberate:
//! * `db_path` (our index) is unused: the SPA reads the legacy store, and the
//!   index has no lineage/evidence data.
//! * The evolution audit rows live in `evidence.db` next to the skill store;
//!   it is opened read-only too, except the single POST reject route.
//! * `workflows/{id}` `trace` is built from metadata, `conversations.jsonl`,
//!   agent actions, trajectory and artifacts, in the Flask app's order. The
//!   trace items are not de-duplicated across `inputs`/`outputs` (the Flask
//!   `_dedupe_trace_items` step is skipped): same keys, possibly more items.
//! * `GET /search` is a standalone page (no SPA, no build step) and
//!   `GET /api/v1/search` answers from this service's own index, not the
//!   legacy store. Optional HTTP Basic auth via
//!   `RUSTSPACE_DASHBOARD_AUTH=user:password`; unset means open, and
//!   `/api/v1/health` stays open either way.
//! * Evidence previews and ref metadata go through the ported
//!   `evidence/redaction.py`: text is scrubbed, secret-named keys are masked,
//!   and readable files whose content looks secret are refused with 403.
//! * No defaults for `RUSTSPACE_WORKFLOW_ROOTS`: unset means no workflows.

use crate::config::{Config, env_var};
use crate::search;
use axum::{
    Json, Router,
    body::Body,
    extract::{Path as AxPath, Query, Request, State},
    http::{StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use regex::{Captures, Regex};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags, ToSql};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsStr;
use std::path::{Path as FsPath, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tower_http::services::{ServeDir, ServeFile};

// ---------------------------------------------------------------------------
// Router
// ---------------------------------------------------------------------------

/// Router with `/api/v1/*`, the `/search` page and the SPA fallback.
pub fn router(cfg: Config, db_path: PathBuf) -> Router {
    // The dashboard payloads mirror the legacy store; `db_path` is this
    // service's own index and only `/api/v1/search` reads it.
    let project_root = project_root_for(cfg.legacy_store.as_deref());
    let state = Arc::new(AppState {
        legacy: cfg.legacy_store.clone(),
        evidence: evidence_path_for(cfg.legacy_store.as_deref()),
        dist: cfg.dashboard_dist.clone(),
        roots: workflow_roots(&cfg),
        project_root,
        index_db: db_path,
        cfg,
        auth: DashboardAuth::from_env(),
    });

    let api = Router::new()
        .route("/health", get(health))
        .route(
            "/settings/evolution-interval",
            get(evolution_interval_setting).put(put_evolution_interval_setting),
        )
        .route("/settings/llm", get(llm_setting).put(put_llm_setting))
        .route("/settings/llm/test", post(test_llm_setting))
        .route("/search", get(api_search))
        .route("/overview", get(overview))
        .route("/skills", get(list_skills))
        .route("/skills/classes", get(skill_classes))
        .route("/skills/stats", get(skill_stats))
        .route("/skills/{skill_id}", get(skill_detail))
        .route("/skills/{skill_id}/lineage", get(skill_lineage))
        .route("/skills/{skill_id}/source", get(skill_source))
        .route("/evolution/jobs", get(evolution_jobs))
        .route("/evolution/jobs/{job_id}", get(evolution_job))
        .route("/evolution/packets/{packet_id}", get(evolution_packet))
        .route(
            "/evolution/decisions/{decision_id}",
            get(evolution_decision),
        )
        .route("/evolution/candidates", get(evolution_candidates))
        .route(
            "/evolution/candidates/{candidate_id}",
            get(evolution_candidate),
        )
        .route(
            "/evolution/candidates/{candidate_id}/reject",
            post(reject_candidate),
        )
        .route("/evolution/review-items", get(evolution_review_items))
        .route("/evolution/actions/{action_id}", get(evolution_action))
        .route("/quality-signals", get(quality_signals))
        .route("/quality-signals/jobs", get(quality_signal_jobs_route))
        .route("/evidence/refs/{ref_id}", get(evidence_ref))
        .route("/evidence/refs/{ref_id}/preview", get(evidence_ref_preview))
        .route("/workflows", get(list_workflows))
        .route("/workflows/{workflow_id}", get(workflow_detail))
        .route(
            "/workflows/{workflow_id}/artifacts/{*artifact_path}",
            get(workflow_artifact),
        )
        .fallback(api_not_found)
        .with_state(state.clone());

    let app = Router::new()
        .route("/search", get(search_page))
        .nest("/api/v1", api)
        .route("/api/{*rest}", get(api_not_found));

    // The layer goes on last so it also wraps the fallback: `layer` covers the
    // routes registered before it, and the fallback is one of them.
    let app = match state.dist.as_ref().filter(|dir| dir.is_dir()) {
        Some(dist) => {
            let index = dist.join("index.html");
            if index.is_file() {
                app.fallback_service(ServeDir::new(dist).fallback(ServeFile::new(index)))
            } else {
                app.fallback_service(ServeDir::new(dist))
            }
        }
        None => app.fallback(root_message),
    };
    app.layer(middleware::from_fn_with_state(state.clone(), require_auth))
}

#[derive(Clone)]
struct AppState {
    legacy: Option<PathBuf>,
    evidence: PathBuf,
    dist: Option<PathBuf>,
    roots: Vec<PathBuf>,
    project_root: PathBuf,
    /// This service's own index (`RUSTSPACE_DB`), read by `/api/v1/search`.
    index_db: PathBuf,
    cfg: Config,
    /// `None` = open dashboard; `Some` = HTTP Basic on every route but health.
    auth: Option<DashboardAuth>,
}

impl AppState {
    fn legacy_path(&self) -> Result<PathBuf, ApiError> {
        match self.legacy.as_deref() {
            Some(path) if path.is_file() => Ok(path.to_path_buf()),
            Some(path) => Err(ApiError::unavailable(format!(
                "legacy store not readable: {}",
                path.display()
            ))),
            None => Err(ApiError::unavailable("legacy store not configured")),
        }
    }

    fn frontend_dist(&self) -> Option<&FsPath> {
        self.dist
            .as_deref()
            .filter(|dir| dir.join("index.html").is_file())
    }
}

// ---------------------------------------------------------------------------
// Optional HTTP Basic auth
// ---------------------------------------------------------------------------

/// Expected credentials, held as a hash of the base64 token a client sends:
/// `Basic <token>`. Comparing digests keeps the check away from raw strings
/// and makes the compare length-independent. `token = None` means the env var
/// was set but unusable; every request is then refused (fail closed).
#[derive(Clone)]
struct DashboardAuth {
    token_sha: Option<[u8; 32]>,
}

impl DashboardAuth {
    fn from_env() -> Option<Self> {
        let raw = env_var("DASHBOARD_AUTH")?;
        let raw = raw.trim();
        if raw.is_empty() {
            return None;
        }
        let token = match raw.split_once(':') {
            Some((user, password)) if !user.is_empty() => {
                base64_encode(format!("{user}:{password}").as_bytes())
            }
            _ => {
                tracing::error!(
                    "RUSTSPACE_DASHBOARD_AUTH is set but not `user:password`; \
                     every request will be refused"
                );
                return Some(Self { token_sha: None });
            }
        };
        Some(Self {
            token_sha: Some(Sha256::digest(token.as_bytes()).into()),
        })
    }
}

/// Standard base64 with padding; only the auth token is encoded here.
fn base64_encode(input: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = u32::from(b[0]) << 16 | u32::from(b[1]) << 8 | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i)) as usize & 0x3f] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Same length, no early exit: fine for dashboard credential checks.
fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0u8;
    for (a, b) in left.iter().zip(right) {
        diff |= a ^ b;
    }
    diff == 0
}

fn unauthorized() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        [(header::WWW_AUTHENTICATE, "Basic realm=\"rustspace\"")],
        Json(json!({"error": "authentication required"})),
    )
        .into_response()
}

/// `/api/v1/health` stays open so probes and the metrics timer keep working.
async fn require_auth(
    State(state): State<Arc<AppState>>,
    request: Request,
    next: Next,
) -> Response {
    let Some(auth) = state.auth.as_ref() else {
        return next.run(request).await;
    };
    if request.uri().path().eq_ignore_ascii_case("/api/v1/health") {
        return next.run(request).await;
    }
    if let Some(expected) = auth.token_sha
        && let Some(token) = basic_token(&request)
    {
        let digest: [u8; 32] = Sha256::digest(token.as_bytes()).into();
        if constant_time_eq(&digest, &expected) {
            return next.run(request).await;
        }
    }
    unauthorized()
}

fn basic_token(request: &Request) -> Option<String> {
    let raw = request
        .headers()
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?;
    let (scheme, token) = raw.trim().split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("basic") {
        return None;
    }
    Some(token.trim().to_string())
}

fn evidence_path_for(legacy: Option<&FsPath>) -> PathBuf {
    if let Some(explicit) = env_var("EVOLUTION_EVIDENCE_DB_PATH")
        && !explicit.trim().is_empty()
    {
        return PathBuf::from(explicit);
    }
    legacy
        .and_then(|path| path.parent())
        .map(|dir| dir.join("evidence.db"))
        .unwrap_or_else(|| PathBuf::from("evidence.db"))
}

/// Working root the Flask app calls `PROJECT_ROOT`. Derived from the store
/// location (`<root>/.openspace/skillrouter.db` → `<root>`).
fn project_root_for(legacy: Option<&FsPath>) -> PathBuf {
    let parent = legacy.and_then(|path| path.parent());
    match parent {
        Some(dir) if dir.file_name() == Some(OsStr::new(".openspace")) => dir
            .parent()
            .map(FsPath::to_path_buf)
            .unwrap_or_else(|| dir.to_path_buf()),
        Some(dir) => dir.to_path_buf(),
        None => std::env::current_dir().unwrap_or_default(),
    }
}

/// Where the run recordings are read from. `RUSTSPACE_WORKFLOW_ROOTS` wins;
/// without it the default is the writer's own root (`recording::root`), so a
/// run recorded on this host is listed without extra configuration.
fn workflow_roots(cfg: &Config) -> Vec<PathBuf> {
    if let Some(raw) = env_var("WORKFLOW_ROOTS").filter(|raw| !raw.trim().is_empty()) {
        return raw
            .split(',')
            .filter(|part| !part.is_empty())
            .map(PathBuf::from)
            .collect();
    }
    vec![crate::recording::root(cfg)]
}

// ---------------------------------------------------------------------------
// Errors and request helpers
// ---------------------------------------------------------------------------

struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }

    fn unavailable(message: impl Into<String>) -> Self {
        Self::new(StatusCode::SERVICE_UNAVAILABLE, message)
    }

    fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, message)
    }
}

impl From<rusqlite::Error> for ApiError {
    fn from(err: rusqlite::Error) -> Self {
        ApiError::unavailable(format!("legacy store error: {err}"))
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(json!({ "error": self.message }))).into_response()
    }
}

async fn blocking<T, F>(work: F) -> Result<T, ApiError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, ApiError> + Send + 'static,
{
    match tokio::task::spawn_blocking(work).await {
        Ok(result) => result,
        Err(err) => Err(ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("worker failed: {err}"),
        )),
    }
}

fn bool_arg(query: &HashMap<String, String>, name: &str, default: bool) -> bool {
    match query.get(name) {
        None => default,
        Some(raw) => !matches!(raw.to_lowercase().as_str(), "0" | "false" | "no" | "off"),
    }
}

fn int_arg(query: &HashMap<String, String>, name: &str, default: i64) -> i64 {
    query
        .get(name)
        .and_then(|raw| raw.trim().parse::<i64>().ok())
        .unwrap_or(default)
}

fn limit_arg(query: &HashMap<String, String>, name: &str, default: i64) -> i64 {
    int_arg(query, name, default).clamp(1, 500)
}

/// Query integer that rejects non-numeric input with `400` instead of falling
/// back to the default.
fn strict_int_arg(
    query: &HashMap<String, String>,
    name: &str,
    default: i64,
) -> Result<i64, ApiError> {
    match query.get(name) {
        None => Ok(default),
        Some(raw) => raw
            .trim()
            .parse::<i64>()
            .map_err(|_| ApiError::new(StatusCode::BAD_REQUEST, format!("invalid {name}: {raw}"))),
    }
}

fn str_arg(query: &HashMap<String, String>, name: &str, default: &str) -> String {
    query
        .get(name)
        .cloned()
        .unwrap_or_else(|| default.to_string())
}

/// `_none_if_all`: blank or `all` lifts the filter.
fn none_if_all(value: &str) -> Option<String> {
    let text = value.trim();
    if text.is_empty() || text.eq_ignore_ascii_case("all") {
        None
    } else {
        Some(text.to_string())
    }
}

// ---------------------------------------------------------------------------
// SQLite helpers
// ---------------------------------------------------------------------------

fn open_ro(path: &FsPath) -> Result<Connection, ApiError> {
    // ponytail: the path is interpolated into a URI; dashboard store paths are
    // plain filesystem paths, so no percent-encoding. Use `Connection::open`
    // directly if a store ever lands under a name with `?` or `#`.
    let uri = format!("file:{}?mode=ro", path.display());
    let conn = Connection::open_with_flags(
        uri,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|err| ApiError::unavailable(format!("open {}: {err}", path.display())))?;
    conn.busy_timeout(Duration::from_millis(5000))?;
    // 8 MB cap: the default cache grows with every page touched, which showed
    // up as hundreds of MB of RSS on the long-lived dashboard process.
    conn.execute_batch("PRAGMA cache_size = -8000;")?;
    Ok(conn)
}

fn open_rw(path: &FsPath) -> Result<Connection, ApiError> {
    let conn = Connection::open(path)
        .map_err(|err| ApiError::unavailable(format!("open {}: {err}", path.display())))?;
    conn.busy_timeout(Duration::from_millis(5000))?;
    conn.execute_batch("PRAGMA cache_size = -8000;")?;
    Ok(conn)
}

fn table_exists(conn: &Connection, table: &str) -> Result<bool, ApiError> {
    let mut stmt = conn.prepare("SELECT 1 FROM sqlite_master WHERE type='table' AND name=?")?;
    let mut rows = stmt.query([table])?;
    Ok(rows.next()?.is_some())
}

fn sql_value(row: &rusqlite::Row, index: usize) -> Value {
    match row.get_ref(index) {
        Ok(ValueRef::Null) | Err(_) => Value::Null,
        Ok(ValueRef::Integer(value)) => json!(value),
        Ok(ValueRef::Real(value)) => json!(value),
        Ok(ValueRef::Text(bytes)) => json!(String::from_utf8_lossy(bytes)),
        Ok(ValueRef::Blob(_)) => Value::Null,
    }
}

fn row_map(names: &[String], row: &rusqlite::Row) -> Map<String, Value> {
    let mut map = Map::new();
    for (index, name) in names.iter().enumerate() {
        map.insert(name.clone(), sql_value(row, index));
    }
    map
}

fn query_maps(
    conn: &Connection,
    sql: &str,
    params: &[&dyn ToSql],
) -> Result<Vec<Map<String, Value>>, ApiError> {
    let mut stmt = conn.prepare(sql)?;
    let names: Vec<String> = stmt.column_names().map(|name| name.to_string()).collect();
    let rows = stmt.query_map(params, |row| Ok(row_map(&names, row)))?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

fn query_maps_values(
    conn: &Connection,
    sql: &str,
    values: Vec<rusqlite::types::Value>,
) -> Result<Vec<Map<String, Value>>, ApiError> {
    let mut stmt = conn.prepare(sql)?;
    let names: Vec<String> = stmt.column_names().map(|name| name.to_string()).collect();
    let rows = stmt.query_map(rusqlite::params_from_iter(values), |row| {
        Ok(row_map(&names, row))
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

fn placeholders(count: usize) -> String {
    vec!["?"; count].join(",")
}

fn escape_like(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

fn json_text_list(raw: &str) -> Vec<Value> {
    match serde_json::from_str::<Value>(raw) {
        Ok(Value::Array(items)) => items
            .into_iter()
            .filter(|item| !value_is_empty(item))
            .map(|item| Value::String(value_text(&item)))
            .collect(),
        _ => Vec::new(),
    }
}

fn json_text_object(raw: &str) -> Map<String, Value> {
    match serde_json::from_str::<Value>(raw) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

fn value_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn value_is_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.is_empty(),
        Value::Array(items) => items.is_empty(),
        Value::Object(map) => map.is_empty(),
        _ => false,
    }
}

fn as_str(map: &Map<String, Value>, key: &str) -> String {
    map.get(key).map(value_text).unwrap_or_default()
}

fn as_opt_str(map: &Map<String, Value>, key: &str) -> Option<String> {
    match map.get(key) {
        Some(Value::String(text)) if !text.is_empty() => Some(text.clone()),
        Some(Value::Null) | None => None,
        Some(other) => Some(value_text(other)),
    }
}

fn as_bool(map: &Map<String, Value>, key: &str) -> bool {
    match map.get(key) {
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(number)) => number.as_i64().unwrap_or(0) != 0,
        Some(Value::String(text)) => matches!(text.as_str(), "1" | "true" | "True"),
        _ => false,
    }
}

fn as_i64(map: &Map<String, Value>, key: &str) -> i64 {
    match map.get(key) {
        Some(Value::Number(number)) => number.as_i64().unwrap_or(0),
        Some(Value::String(text)) => text.parse().unwrap_or(0),
        _ => 0,
    }
}

fn take(map: &mut Map<String, Value>, key: &str) -> Option<Value> {
    map.remove(key)
}

fn take_list(map: &mut Map<String, Value>, key: &str) -> Vec<Value> {
    match take(map, key) {
        Some(Value::Array(items)) => items,
        Some(Value::String(text)) => json_text_list(&text),
        _ => Vec::new(),
    }
}

fn take_object(map: &mut Map<String, Value>, key: &str) -> Map<String, Value> {
    match take(map, key) {
        Some(Value::Object(inner)) => inner,
        Some(Value::String(text)) => json_text_object(&text),
        _ => Map::new(),
    }
}

fn round_to(value: f64, digits: i32) -> f64 {
    let factor = 10f64.powi(digits);
    (value * factor).round() / factor
}

fn ratio(numerator: i64, denominator: i64) -> f64 {
    if denominator == 0 {
        0.0
    } else {
        numerator as f64 / denominator as f64
    }
}

/// Microseconds since the Unix epoch for an ISO-8601 timestamp, naive or
/// offset-bearing. Used only for ordering and duration math.
pub(crate) fn ts_micros(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    if bytes.len() < 19 {
        return None;
    }
    let parse = |range: std::ops::Range<usize>| text.get(range)?.parse::<i64>().ok();
    let year = parse(0..4)?;
    let month = parse(5..7)?;
    let day = parse(8..10)?;
    let hour = parse(11..13)?;
    let minute = parse(14..16)?;
    let second = parse(17..19)?;
    let mut index = 19;
    let mut micros = 0i64;
    if bytes.get(index) == Some(&b'.') {
        index += 1;
        let start = index;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        let digits = text.get(start..index)?;
        let mut padded = digits.chars().take(6).collect::<String>();
        while padded.len() < 6 {
            padded.push('0');
        }
        micros = padded.parse().ok()?;
    }
    let mut offset_seconds = 0i64;
    match bytes.get(index) {
        Some(b'Z') | Some(b'z') => {}
        Some(sign @ (b'+' | b'-')) => {
            let sign = if *sign == b'-' { -1 } else { 1 };
            let hours = parse(index + 1..index + 3)?;
            let minutes = parse(index + 4..index + 6)?;
            offset_seconds = sign * (hours * 3600 + minutes * 60);
        }
        _ => {}
    }
    let days = days_from_civil(year, month, day);
    let seconds = days * 86_400 + hour * 3600 + minute * 60 + second - offset_seconds;
    Some(seconds * 1_000_000 + micros)
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let shifted_month = (month + 9) % 12;
    let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

// ---------------------------------------------------------------------------
// Evidence redaction — `openspace/skill_engine/evidence/redaction.py`
// ---------------------------------------------------------------------------

const SECRET_REDACTION: &str = "[REDACTED_SECRET]";

fn secret_key_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(r"(?i)(api[_-]?key|token|authorization|cookie|secret|password|credential)")
            .expect("secret key regex")
    })
}

fn secret_patterns() -> &'static [Regex; 5] {
    static PATTERNS: OnceLock<[Regex; 5]> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        [
            r#"(?i)\b([A-Z0-9_]*(?:API[_-]?KEY|TOKEN|SECRET|PASSWORD)[A-Z0-9_]*)\s*=\s*([^\s"']+)"#,
            r#"(?i)\b([A-Z0-9_]*(?:API[_-]?KEY|TOKEN|SECRET|PASSWORD)[A-Z0-9_]*)\s*:\s*([^\s"']+)"#,
            r"(?i)\bAuthorization\s*:\s*Bearer\s+[A-Za-z0-9._~+/=-]+",
            r"(?i)\bCookie\s*:\s*[^;\n]+(?:;[^\n]+)?",
            r"\bsk-[A-Za-z0-9_-]{16,}\b",
        ]
        .map(|pattern| Regex::new(pattern).expect("secret pattern"))
    })
}

fn is_redacted_value(value: &Value) -> bool {
    value.as_str().map(str::trim) == Some(SECRET_REDACTION)
}

fn text_contains_secret(text: &str) -> bool {
    let cleaned = text.replace(SECRET_REDACTION, "");
    secret_patterns()
        .iter()
        .any(|pattern| pattern.is_match(&cleaned))
}

pub(crate) fn redact_text(text: &str) -> String {
    let patterns = secret_patterns();
    let mut redacted = patterns[0]
        .replace_all(text, |captures: &Captures| {
            format!("{}={SECRET_REDACTION}", &captures[1])
        })
        .into_owned();
    redacted = patterns[1]
        .replace_all(&redacted, |captures: &Captures| {
            format!("{}: {SECRET_REDACTION}", &captures[1])
        })
        .into_owned();
    for pattern in &patterns[2..] {
        redacted = pattern
            .replace_all(&redacted, SECRET_REDACTION)
            .into_owned();
    }
    redacted
}

fn contains_secret(value: &Value) -> bool {
    match value {
        Value::Object(map) => map.iter().any(|(key, item)| {
            (secret_key_regex().is_match(key) && !is_redacted_value(item)) || contains_secret(item)
        }),
        Value::Array(items) => items.iter().any(contains_secret),
        Value::Null => false,
        Value::String(text) => text_contains_secret(text),
        other => text_contains_secret(&other.to_string()),
    }
}

fn redact_metadata(value: &Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, item)| {
                    let redacted = if secret_key_regex().is_match(key) {
                        json!(SECRET_REDACTION)
                    } else {
                        redact_metadata(item)
                    };
                    (key.clone(), redacted)
                })
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(redact_metadata).collect()),
        Value::String(text) => Value::String(redact_text(text)),
        other => other.clone(),
    }
}

// ---------------------------------------------------------------------------
// Static fallbacks
// ---------------------------------------------------------------------------

async fn api_not_found() -> ApiError {
    ApiError::not_found("not found")
}

async fn root_message() -> Json<Value> {
    Json(json!({
        "message": "RustSpace dashboard API is running.",
        "frontend": "No dashboard dist configured (RUSTSPACE_DASHBOARD_DIST).",
    }))
}

// ---------------------------------------------------------------------------
// Skills
// ---------------------------------------------------------------------------

/// Narrow projection of `skill_records`: every field the dashboard shows
/// except the two blobs `lineage_content_snapshot` (127 MB live) and
/// `lineage_content_diff` (124 MB live). Fetching those for every row is what
/// made the first port allocate hundreds of MB per request.
const SKILL_COLUMNS: &str = "sr.skill_id, sr.name, sr.description, sr.path, sr.is_active, \
     sr.enabled, sr.trust_state, sr.category, sr.visibility, sr.creator_id, \
     sr.lineage_origin, sr.lineage_revision_id, sr.lineage_generation, \
     sr.lineage_parent_revision_ids_json, sr.lineage_source_task_id, \
     sr.lineage_change_summary, sr.lineage_content_hash, sr.lineage_evolution_action_id, \
     sr.lineage_provenance_refs_json, sr.lineage_revision_metadata_json, \
     sr.lineage_created_at, sr.lineage_created_by, sr.total_selections, sr.total_applied, \
     sr.total_completions, sr.total_fallbacks, sr.first_seen, sr.last_updated";

const SKILL_USES_SQL: &str = "MAX(sr.total_selections, \
     (SELECT COUNT(*) FROM skill_events e WHERE e.skill_id = sr.skill_id AND e.event_type='invoked'))";

const SKILL_SCORE_SQL: &str = "COALESCE(ROUND(CAST(sr.total_completions AS REAL) * 100.0 \
     / NULLIF(MAX(sr.total_selections, \
     (SELECT COUNT(*) FROM skill_events e WHERE e.skill_id = sr.skill_id AND e.event_type='invoked')), 0), 1), 0.0)";

/// Side tables for a bounded set of skill ids (never the whole table set when a
/// page is enough).
#[derive(Default)]
struct SkillAux {
    tags: HashMap<String, Vec<Value>>,
    parents: HashMap<String, Vec<Value>>,
    deps: HashMap<String, (Vec<Value>, Vec<Value>)>,
    invocations: HashMap<String, i64>,
    trust: HashMap<String, (i64, i64)>,
}

impl SkillAux {
    fn load(conn: &Connection, ids: &[String]) -> Result<Self, ApiError> {
        let mut aux = SkillAux::default();
        if ids.is_empty() {
            return Ok(aux);
        }
        let marks = placeholders(ids.len());
        let values = || {
            ids.iter()
                .map(|id| rusqlite::types::Value::Text(id.clone()))
                .collect::<Vec<_>>()
        };
        for row in query_maps_values(
            conn,
            &format!("SELECT skill_id, tag FROM skill_tags WHERE skill_id IN ({marks})"),
            values(),
        )? {
            aux.tags
                .entry(as_str(&row, "skill_id"))
                .or_default()
                .push(json!(as_str(&row, "tag")));
        }
        for row in query_maps_values(
            conn,
            &format!(
                "SELECT skill_id, parent_skill_id FROM skill_lineage_parents WHERE skill_id IN ({marks})"
            ),
            values(),
        )? {
            aux.parents
                .entry(as_str(&row, "skill_id"))
                .or_default()
                .push(json!(as_str(&row, "parent_skill_id")));
        }
        for row in query_maps_values(
            conn,
            &format!(
                "SELECT skill_id, tool_key, critical FROM skill_tool_deps WHERE skill_id IN ({marks})"
            ),
            values(),
        )? {
            let entry = aux.deps.entry(as_str(&row, "skill_id")).or_default();
            let tool_key = json!(as_str(&row, "tool_key"));
            entry.0.push(tool_key.clone());
            if as_i64(&row, "critical") != 0 {
                entry.1.push(tool_key);
            }
        }
        for row in query_maps_values(
            conn,
            &format!(
                "SELECT skill_id, COUNT(*) AS n FROM skill_events \
                 WHERE event_type='invoked' AND skill_id IN ({marks}) GROUP BY skill_id"
            ),
            values(),
        )? {
            aux.invocations
                .insert(as_str(&row, "skill_id"), as_i64(&row, "n"));
        }
        for row in query_maps_values(
            conn,
            &format!(
                "SELECT skill_id, \
                    SUM(CASE WHEN outcome='success' THEN 1 ELSE 0 END) AS successes, \
                    SUM(CASE WHEN outcome='failure' THEN 1 ELSE 0 END) AS failures \
                 FROM skill_trust_observations WHERE skill_id IN ({marks}) GROUP BY skill_id"
            ),
            values(),
        )? {
            aux.trust.insert(
                as_str(&row, "skill_id"),
                (as_i64(&row, "successes"), as_i64(&row, "failures")),
            );
        }
        Ok(aux)
    }
}

/// One `skill_records` row without the two big blobs.
struct SkillMeta {
    skill_id: String,
    name: String,
    description: String,
    path: String,
    is_active: bool,
    enabled: bool,
    trust_state: String,
    category: String,
    visibility: String,
    creator_id: String,
    origin: String,
    revision_id: String,
    generation: i64,
    parent_revision_ids: Vec<Value>,
    source_task_id: Value,
    change_summary: String,
    content_hash: String,
    evolution_action_id: Value,
    provenance_refs: Vec<Value>,
    revision_metadata: Map<String, Value>,
    created_at: String,
    created_by: String,
    selections: i64,
    applied: i64,
    completions: i64,
    fallbacks: i64,
    first_seen: String,
    last_updated: String,
}

impl SkillMeta {
    fn from_row(row: &Map<String, Value>) -> Self {
        let skill_id = as_str(row, "skill_id");
        let revision_id = as_str(row, "lineage_revision_id");
        SkillMeta {
            name: as_str(row, "name"),
            description: as_str(row, "description"),
            path: as_str(row, "path"),
            is_active: as_bool(row, "is_active"),
            enabled: as_bool(row, "enabled"),
            trust_state: as_str(row, "trust_state"),
            category: as_str(row, "category"),
            visibility: as_str(row, "visibility"),
            creator_id: as_str(row, "creator_id"),
            origin: as_str(row, "lineage_origin"),
            revision_id: if revision_id.is_empty() {
                skill_id.clone()
            } else {
                revision_id
            },
            generation: as_i64(row, "lineage_generation"),
            parent_revision_ids: json_text_list(&as_str(row, "lineage_parent_revision_ids_json")),
            source_task_id: row
                .get("lineage_source_task_id")
                .cloned()
                .unwrap_or(Value::Null),
            change_summary: as_str(row, "lineage_change_summary"),
            content_hash: as_str(row, "lineage_content_hash"),
            evolution_action_id: row
                .get("lineage_evolution_action_id")
                .cloned()
                .unwrap_or(Value::Null),
            provenance_refs: json_text_list(&as_str(row, "lineage_provenance_refs_json")),
            revision_metadata: json_text_object(&as_str(row, "lineage_revision_metadata_json")),
            created_at: as_str(row, "lineage_created_at"),
            created_by: as_str(row, "lineage_created_by"),
            selections: as_i64(row, "total_selections"),
            applied: as_i64(row, "total_applied"),
            completions: as_i64(row, "total_completions"),
            fallbacks: as_i64(row, "total_fallbacks"),
            first_seen: as_str(row, "first_seen"),
            last_updated: as_str(row, "last_updated"),
            skill_id,
        }
    }
}

struct SkillRates {
    applied_rate: f64,
    completion_rate: f64,
    effective_rate: f64,
    fallback_rate: f64,
    score: f64,
}

impl SkillRates {
    fn compute(meta: &SkillMeta, invocations: i64) -> Self {
        let uses = meta.selections.max(invocations);
        SkillRates {
            applied_rate: round_to(ratio(meta.applied, uses), 4),
            completion_rate: round_to(ratio(meta.completions, meta.applied), 4),
            effective_rate: round_to(ratio(meta.completions, uses), 4),
            fallback_rate: round_to(ratio(meta.fallbacks, uses), 4),
            score: round_to(ratio(meta.completions, uses) * 100.0, 1),
        }
    }
}

fn skill_rates(aux: &SkillAux, meta: &SkillMeta) -> SkillRates {
    let invocations = aux.invocations.get(&meta.skill_id).copied().unwrap_or(0);
    SkillRates::compute(meta, invocations)
}

fn skill_value(conn: &Connection, aux: &SkillAux, meta: &SkillMeta) -> Result<Value, ApiError> {
    let blobs = query_maps(
        conn,
        "SELECT lineage_content_diff, lineage_content_snapshot FROM skill_records WHERE skill_id=?",
        &[&meta.skill_id],
    )?;
    let (content_diff, content_snapshot) = match blobs.first() {
        Some(row) => (
            as_str(row, "lineage_content_diff"),
            as_str(row, "lineage_content_snapshot"),
        ),
        None => (String::new(), String::from("{}")),
    };

    let parent_ids: Vec<Value> = aux.parents.get(&meta.skill_id).cloned().unwrap_or_default();
    let mut parent_revision_ids = meta.parent_revision_ids.clone();
    if parent_revision_ids.is_empty() {
        parent_revision_ids = parent_ids.clone();
    }
    let (tool_dependencies, critical_tools) =
        aux.deps.get(&meta.skill_id).cloned().unwrap_or_default();
    let tags = aux.tags.get(&meta.skill_id).cloned().unwrap_or_default();
    let invocations = aux.invocations.get(&meta.skill_id).copied().unwrap_or(0);
    let (trust_successes, trust_failures) =
        aux.trust.get(&meta.skill_id).copied().unwrap_or((0, 0));
    let rates = SkillRates::compute(meta, invocations);

    let lineage = json!({
        "origin": meta.origin,
        "revision_id": meta.revision_id,
        "generation": meta.generation,
        "parent_skill_ids": parent_ids,
        "parent_revision_ids": parent_revision_ids,
        "source_task_id": meta.source_task_id,
        "change_summary": meta.change_summary,
        "content_hash": meta.content_hash,
        "content_diff": content_diff,
        "content_snapshot": Value::Object(json_text_object(&content_snapshot)),
        "evolution_action_id": meta.evolution_action_id,
        "provenance_refs": meta.provenance_refs,
        "revision_metadata": Value::Object(meta.revision_metadata.clone()),
        "created_at": meta.created_at,
        "created_by": meta.created_by,
    });

    Ok(json!({
        "skill_id": meta.skill_id,
        "name": meta.name,
        "description": meta.description,
        "path": meta.path,
        "is_active": meta.is_active,
        "enabled": meta.enabled,
        "trust_state": meta.trust_state,
        "category": meta.category,
        "tags": tags,
        "visibility": meta.visibility,
        "creator_id": meta.creator_id,
        "lineage": lineage,
        "tool_dependencies": tool_dependencies,
        "critical_tools": critical_tools,
        "total_selections": meta.selections,
        "total_invocations": invocations,
        "total_applied": meta.applied,
        "total_completions": meta.completions,
        "total_fallbacks": meta.fallbacks,
        "trust_successes": trust_successes,
        "trust_failures": trust_failures,
        "first_seen": meta.first_seen,
        "last_updated": meta.last_updated,
        "skill_dir": skill_dir(&meta.path),
        "origin": meta.origin,
        "generation": meta.generation,
        "parent_skill_ids": parent_ids,
        "applied_rate": rates.applied_rate,
        "completion_rate": rates.completion_rate,
        "effective_rate": rates.effective_rate,
        "fallback_rate": rates.fallback_rate,
        "score": rates.score,
        "latest_evolution_action_id": meta.evolution_action_id,
        "evolution_provenance_refs": meta.provenance_refs,
    }))
}

fn skill_dir(path: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    FsPath::new(path)
        .parent()
        .map(|dir| dir.display().to_string())
        .unwrap_or_default()
}

fn analysis_value(conn: &Connection, row: &Map<String, Value>) -> Result<Value, ApiError> {
    let analysis_id = as_i64(row, "id");
    let mut judgments = Vec::new();
    for judgment in query_maps(
        conn,
        "SELECT skill_id, skill_applied, note FROM skill_judgments WHERE analysis_id=?",
        &[&analysis_id],
    )? {
        judgments.push(json!({
            "skill_id": as_str(&judgment, "skill_id"),
            "skill_applied": as_i64(&judgment, "skill_applied") != 0,
            "note": as_str(&judgment, "note"),
        }));
    }
    let suggestions = match serde_json::from_str::<Value>(&as_str(row, "evolution_suggestions")) {
        Ok(Value::Array(items)) => items,
        _ => Vec::new(),
    };
    let failed = json_text_list(&as_str(row, "skill_phase_failed_skill_ids"));
    Ok(json!({
        "task_id": as_str(row, "task_id"),
        "timestamp": as_str(row, "timestamp"),
        "task_completed": as_bool(row, "task_completed"),
        "execution_note": as_str(row, "execution_note"),
        "tool_issues": json_text_list(&as_str(row, "tool_issues")),
        "skill_judgments": judgments,
        "skill_phase_failed_skill_ids": failed,
        "evolution_suggestions": suggestions,
        "analyzed_by": as_str(row, "analyzed_by"),
        "analyzed_at": as_str(row, "analyzed_at"),
    }))
}

fn load_analyses(conn: &Connection, skill_id: &str, limit: i64) -> Result<Vec<Value>, ApiError> {
    let rows = query_maps(
        conn,
        "SELECT ea.* FROM execution_analyses ea \
         JOIN skill_judgments sj ON ea.id = sj.analysis_id \
         WHERE sj.skill_id = ? ORDER BY ea.timestamp DESC LIMIT ?",
        &[&skill_id, &limit],
    )?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows.iter().rev() {
        out.push(analysis_value(conn, row)?);
    }
    Ok(out)
}

/// One page of skills, handed out row by row: SQL does the filtering, ordering
/// and limiting; the narrow rows are small, and only a returned row fetches its
/// two blobs. The caller decides whether to collect or stream the values, so a
/// large page never exists twice in memory.
fn for_each_skill_value<F>(
    conn: &Connection,
    where_sql: &str,
    order_sql: &str,
    mut values: Vec<rusqlite::types::Value>,
    limit: i64,
    mut emit: F,
) -> Result<usize, ApiError>
where
    F: FnMut(Value) -> Result<(), ApiError>,
{
    values.push(rusqlite::types::Value::Integer(limit));
    let sql = format!(
        "SELECT {SKILL_COLUMNS} FROM skill_records sr{where_sql} ORDER BY {order_sql} LIMIT ?"
    );
    let rows = query_maps_values(conn, &sql, values)?;
    let metas: Vec<SkillMeta> = rows.iter().map(SkillMeta::from_row).collect();
    let ids: Vec<String> = metas.iter().map(|meta| meta.skill_id.clone()).collect();
    let aux = SkillAux::load(conn, &ids)?;
    let mut count = 0;
    for meta in &metas {
        emit(skill_value(conn, &aux, meta)?)?;
        count += 1;
    }
    Ok(count)
}

fn skill_page(
    conn: &Connection,
    where_sql: &str,
    order_sql: &str,
    values: Vec<rusqlite::types::Value>,
    limit: i64,
) -> Result<Vec<Value>, ApiError> {
    let mut out = Vec::new();
    for_each_skill_value(conn, where_sql, order_sql, values, limit, |value| {
        out.push(value);
        Ok(())
    })?;
    Ok(out)
}

fn score_order() -> String {
    format!("{SKILL_SCORE_SQL} DESC, {SKILL_USES_SQL} DESC, sr.last_updated DESC")
}

fn list_skill_query(
    active_only: bool,
    sort_key: &str,
    needle: &str,
) -> (String, String, Vec<rusqlite::types::Value>) {
    let mut clauses: Vec<String> = Vec::new();
    let mut values: Vec<rusqlite::types::Value> = Vec::new();
    if active_only {
        clauses.push("sr.is_active=1".to_string());
    }
    if let Some((clause, match_values)) = skill_match_condition(needle) {
        clauses.push(clause);
        values.extend(match_values);
    }
    let where_sql = if clauses.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", clauses.join(" AND "))
    };
    let order = match sort_key {
        "updated" => "sr.last_updated DESC".to_string(),
        "name" => "lower(sr.name)".to_string(),
        _ => score_order(),
    };
    (where_sql, order, values)
}

/// Case-insensitive name / id / description / tag match against `sr`.
fn skill_match_condition(needle: &str) -> Option<(String, Vec<rusqlite::types::Value>)> {
    if needle.is_empty() {
        return None;
    }
    let pattern = format!("%{}%", escape_like(needle));
    let clause = "(lower(sr.name) LIKE ? ESCAPE '\\' OR lower(sr.skill_id) LIKE ? ESCAPE '\\' \
         OR lower(sr.description) LIKE ? ESCAPE '\\' \
         OR EXISTS (SELECT 1 FROM skill_tags t WHERE t.skill_id = sr.skill_id \
                    AND lower(t.tag) LIKE ? ESCAPE '\\'))"
        .to_string();
    let values = (0..4)
        .map(|_| rusqlite::types::Value::Text(pattern.clone()))
        .collect();
    Some((clause, values))
}

/// Compact `skill_records` row for class aggregation (no lineage blobs).
struct SkillClassVersion {
    skill_id: String,
    name: String,
    is_active: bool,
    generation: i64,
    origin: String,
    trust_state: String,
    selections: i64,
    last_updated: String,
    score: f64,
}

struct SkillClass {
    representative_id: String,
    representative_name: String,
    member_ids: Vec<String>,
    version_count: usize,
    active_count: usize,
    best_score: f64,
    average_score: f64,
    latest_updated: String,
    origins: Vec<String>,
    tags: Vec<String>,
    total_selections: i64,
    trust_uniform: bool,
}

fn iso_order(text: &str) -> (i64, &str) {
    (ts_micros(text).unwrap_or(0), text)
}

/// Ordering where greater means a better representative: active, newer
/// generation, higher score, newer timestamp, then smaller skill id.
fn representative_order(left: &SkillClassVersion, right: &SkillClassVersion) -> std::cmp::Ordering {
    left.is_active
        .cmp(&right.is_active)
        .then_with(|| left.generation.cmp(&right.generation))
        .then_with(|| left.score.total_cmp(&right.score))
        .then_with(|| iso_order(&left.last_updated).cmp(&iso_order(&right.last_updated)))
        .then_with(|| right.skill_id.cmp(&left.skill_id))
}

fn union_find(parent: &mut [usize], mut index: usize) -> usize {
    while parent[index] != index {
        parent[index] = parent[parent[index]];
        index = parent[index];
    }
    index
}

fn union(parent: &mut [usize], left: usize, right: usize) {
    let left_root = union_find(parent, left);
    let right_root = union_find(parent, right);
    if left_root != right_root {
        parent[right_root] = left_root;
    }
}

/// Undirected connected components of `skill_lineage_parents`, computed from
/// the compact columns plus tags/parents only; lineage blobs stay in the
/// database until a page's representative is rendered.
fn build_skill_classes(conn: &Connection) -> Result<Vec<SkillClass>, ApiError> {
    let rows = query_maps(
        conn,
        &format!(
            "SELECT sr.skill_id, sr.name, sr.is_active, sr.lineage_generation, \
                    sr.lineage_origin, sr.trust_state, sr.total_selections, sr.last_updated, \
                    {SKILL_SCORE_SQL} AS score \
             FROM skill_records sr ORDER BY sr.skill_id"
        ),
        &[],
    )?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let versions: Vec<SkillClassVersion> = rows
        .iter()
        .map(|row| SkillClassVersion {
            skill_id: as_str(row, "skill_id"),
            name: as_str(row, "name"),
            is_active: as_bool(row, "is_active"),
            generation: as_i64(row, "lineage_generation"),
            origin: as_str(row, "lineage_origin"),
            trust_state: as_str(row, "trust_state"),
            selections: as_i64(row, "total_selections"),
            last_updated: as_str(row, "last_updated"),
            score: row.get("score").and_then(Value::as_f64).unwrap_or(0.0),
        })
        .collect();
    let index_by_id: HashMap<&str, usize> = versions
        .iter()
        .enumerate()
        .map(|(index, version)| (version.skill_id.as_str(), index))
        .collect();
    let mut parent: Vec<usize> = (0..versions.len()).collect();
    for row in query_maps(
        conn,
        "SELECT skill_id, parent_skill_id FROM skill_lineage_parents",
        &[],
    )? {
        let child = index_by_id.get(as_str(&row, "skill_id").as_str());
        let parent_id = index_by_id.get(as_str(&row, "parent_skill_id").as_str());
        if let (Some(&child), Some(&parent_index)) = (child, parent_id) {
            union(&mut parent, child, parent_index);
        }
    }
    let mut tags_by_skill: HashMap<String, Vec<String>> = HashMap::new();
    for row in query_maps(conn, "SELECT skill_id, tag FROM skill_tags", &[])? {
        tags_by_skill
            .entry(as_str(&row, "skill_id"))
            .or_default()
            .push(as_str(&row, "tag"));
    }
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for index in 0..versions.len() {
        let root = union_find(&mut parent, index);
        groups.entry(root).or_default().push(index);
    }
    let mut classes = Vec::with_capacity(groups.len());
    for members in groups.into_values() {
        let representative = members
            .iter()
            .map(|&index| &versions[index])
            .max_by(|left, right| representative_order(left, right))
            .expect("a class has at least one version");
        let mut origins = std::collections::BTreeSet::new();
        let mut tags = std::collections::BTreeSet::new();
        let mut active_count = 0usize;
        let mut best_score = f64::NEG_INFINITY;
        let mut sum_score = 0.0f64;
        let mut total_selections = 0i64;
        let mut latest_updated = "";
        let mut trust_uniform = true;
        let mut member_ids = Vec::with_capacity(members.len());
        for &index in &members {
            let version = &versions[index];
            member_ids.push(version.skill_id.clone());
            origins.insert(version.origin.clone());
            if let Some(skill_tags) = tags_by_skill.get(&version.skill_id) {
                tags.extend(skill_tags.iter().cloned());
            }
            if version.is_active {
                active_count += 1;
            }
            best_score = best_score.max(version.score);
            sum_score += version.score;
            total_selections += version.selections;
            if latest_updated.is_empty()
                || iso_order(&version.last_updated) > iso_order(latest_updated)
            {
                latest_updated = &version.last_updated;
            }
            if version.trust_state != representative.trust_state {
                trust_uniform = false;
            }
        }
        classes.push(SkillClass {
            representative_id: representative.skill_id.clone(),
            representative_name: representative.name.clone(),
            member_ids,
            version_count: members.len(),
            active_count,
            best_score,
            average_score: round_to(sum_score / members.len() as f64, 4),
            latest_updated: latest_updated.to_string(),
            origins: origins.into_iter().collect(),
            tags: tags.into_iter().collect(),
            total_selections,
            trust_uniform,
        });
    }
    Ok(classes)
}

fn sort_skill_classes(classes: &mut [SkillClass], sort_key: &str) {
    let lower_name = |class: &SkillClass| class.representative_name.to_lowercase();
    match sort_key {
        "updated" => classes.sort_by(|left, right| {
            iso_order(&right.latest_updated)
                .cmp(&iso_order(&left.latest_updated))
                .then_with(|| left.representative_id.cmp(&right.representative_id))
        }),
        "name" => classes.sort_by(|left, right| {
            lower_name(left)
                .cmp(&lower_name(right))
                .then_with(|| left.representative_id.cmp(&right.representative_id))
        }),
        _ => classes.sort_by(|left, right| {
            right
                .best_score
                .total_cmp(&left.best_score)
                .then_with(|| right.total_selections.cmp(&left.total_selections))
                .then_with(|| lower_name(left).cmp(&lower_name(right)))
                .then_with(|| left.representative_id.cmp(&right.representative_id))
        }),
    }
}

fn scalar_i64(conn: &Connection, sql: &str) -> Result<i64, ApiError> {
    let mut stmt = conn.prepare(sql)?;
    let mut rows = stmt.query([])?;
    Ok(match rows.next()? {
        Some(row) => row.get::<_, Option<i64>>(0)?.unwrap_or(0),
        None => 0,
    })
}

fn scalar_f64(conn: &Connection, sql: &str) -> Result<f64, ApiError> {
    let mut stmt = conn.prepare(sql)?;
    let mut rows = stmt.query([])?;
    Ok(match rows.next()? {
        Some(row) => row.get::<_, Option<f64>>(0)?.unwrap_or(0.0),
        None => 0.0,
    })
}

/// `_build_skill_stats`, computed in SQL plus a five-row page for the top list.
fn skill_summary(conn: &Connection) -> Result<Value, ApiError> {
    let mut by_category = Map::new();
    for row in query_maps(
        conn,
        "SELECT category AS key, COUNT(*) AS n FROM skill_records GROUP BY category",
        &[],
    )? {
        by_category.insert(as_str(&row, "key"), json!(as_i64(&row, "n")));
    }
    let mut by_origin = Map::new();
    for row in query_maps(
        conn,
        "SELECT lineage_origin AS key, COUNT(*) AS n FROM skill_records GROUP BY lineage_origin",
        &[],
    )? {
        by_origin.insert(as_str(&row, "key"), json!(as_i64(&row, "n")));
    }
    let mut by_trust_state = Map::new();
    for row in query_maps(
        conn,
        "SELECT trust_state AS key, COUNT(*) AS n FROM skill_records GROUP BY trust_state",
        &[],
    )? {
        by_trust_state.insert(as_str(&row, "key"), json!(as_i64(&row, "n")));
    }

    let total_skills = scalar_i64(conn, "SELECT COUNT(*) FROM skill_records")?;
    let total_classes = build_skill_classes(conn)?.len();
    let scored_skills = scalar_i64(
        conn,
        &format!("SELECT COUNT(*) FROM skill_records sr WHERE {SKILL_USES_SQL} > 0"),
    )?;
    let total_analyses = scalar_i64(conn, "SELECT COUNT(*) FROM execution_analyses")?;
    let evolution_candidates = scalar_i64(
        conn,
        "SELECT COUNT(*) FROM execution_analyses WHERE candidate_for_evolution=1",
    )?;

    let mut sums = Map::new();
    for row in query_maps(
        conn,
        "SELECT SUM(total_selections) AS sel, SUM(total_applied) AS app, \
                SUM(total_completions) AS comp, SUM(total_fallbacks) AS fb FROM skill_records",
        &[],
    )? {
        sums = row;
    }
    let total_selections = as_i64(&sums, "sel");
    let total_applied = as_i64(&sums, "app");
    let total_completions = as_i64(&sums, "comp");
    let total_fallbacks = as_i64(&sums, "fb");

    let mut lifecycle: BTreeMap<String, i64> = [
        "listed",
        "discovered",
        "invoked",
        "applied",
        "completed",
        "fallback",
    ]
    .into_iter()
    .map(|name| (name.to_string(), 0))
    .collect();
    for row in query_maps(
        conn,
        "SELECT e.event_type AS key, COUNT(*) AS n FROM skill_events e \
         LEFT JOIN skill_records sr ON sr.skill_id = e.skill_id GROUP BY e.event_type",
        &[],
    )? {
        let key = as_str(&row, "key");
        if let Some(slot) = lifecycle.get_mut(&key) {
            *slot = as_i64(&row, "n");
        }
    }
    let lifecycle_or_zero = |name: &str| lifecycle.get(name).copied().unwrap_or(0);
    let total_uses = total_selections.max(lifecycle_or_zero("invoked"));

    let average_score = scalar_f64(
        conn,
        &format!(
            "SELECT COALESCE(ROUND(AVG({}), 1), 0.0) FROM skill_records sr",
            SKILL_SCORE_SQL
        ),
    )?;
    let with_activity = scalar_i64(
        conn,
        &format!(
            "SELECT COUNT(*) FROM skill_records sr WHERE {SKILL_USES_SQL} > 0 \
             OR sr.total_applied > 0 OR sr.total_completions > 0 OR sr.total_fallbacks > 0 \
             OR EXISTS (SELECT 1 FROM skill_judgments sj \
                        JOIN execution_analyses ea ON ea.id = sj.analysis_id \
                        WHERE sj.skill_id = sr.skill_id)"
        ),
    )?;
    let with_recent = scalar_i64(
        conn,
        "SELECT COUNT(DISTINCT sj.skill_id) FROM skill_judgments sj \
         JOIN execution_analyses ea ON ea.id = sj.analysis_id \
         JOIN skill_records sr ON sr.skill_id = sj.skill_id",
    )?;
    let top = skill_page(conn, "", &score_order(), Vec::new(), 5)?;

    Ok(json!({
        "total_skills": total_skills,
        "total_skills_all": total_skills,
        "total_classes": total_classes,
        "scored_skills": scored_skills,
        "by_category": by_category,
        "by_origin": by_origin,
        "by_trust_state": by_trust_state,
        "total_analyses": total_analyses,
        "evolution_candidates": evolution_candidates,
        "total_selections": total_selections,
        "total_uses": total_uses,
        "total_applied": total_applied,
        "total_completions": total_completions,
        "total_fallbacks": total_fallbacks,
        "total_listed_events": lifecycle_or_zero("listed"),
        "total_discovered_events": lifecycle_or_zero("discovered"),
        "total_invoked_events": lifecycle_or_zero("invoked"),
        "total_applied_events": lifecycle_or_zero("applied"),
        "total_completed_events": lifecycle_or_zero("completed"),
        "total_fallback_events": lifecycle_or_zero("fallback"),
        "average_score": average_score,
        "skills_with_activity": with_activity,
        "skills_with_recent_analysis": with_recent,
        "top_by_effective_rate": top,
    }))
}

// ---------------------------------------------------------------------------
// Skill routes
// ---------------------------------------------------------------------------

async fn list_skills(
    State(state): State<Arc<AppState>>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let legacy = state.legacy_path()?;
    let active_only = bool_arg(&query, "active_only", true);
    let limit = limit_arg(&query, "limit", 100);
    let sort_key = str_arg(&query, "sort", "score").to_lowercase();
    let needle = str_arg(&query, "query", "").trim().to_lowercase();
    // The page is serialized straight into one response buffer: a 500-row page
    // carries ~120 MiB of lineage blobs, and building the `Value` tree for the
    // whole page first doubled that in RSS for no reason.
    let bytes = blocking(move || {
        let conn = open_ro(&legacy)?;
        let (where_sql, order_sql, values) = list_skill_query(active_only, &sort_key, &needle);
        // Reserve the page up front (virtual only: untouched pages cost no RSS).
        // Letting the buffer double instead leaves multi-MB heap chunks behind,
        // which is what kept RSS high after one large page.
        let capacity = (limit as usize)
            .saturating_mul(256 * 1024)
            .saturating_add(64 * 1024);
        let mut out: Vec<u8> = Vec::with_capacity(capacity);
        out.extend_from_slice(b"{\"items\":[");
        let mut first = true;
        let count = for_each_skill_value(&conn, &where_sql, &order_sql, values, limit, |value| {
            if !first {
                out.push(b',');
            }
            first = false;
            serde_json::to_writer(&mut out, &value)
                .map_err(|err| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))
        })?;
        out.extend_from_slice(
            format!("],\"count\":{count},\"active_only\":{active_only}}}").as_bytes(),
        );
        Ok(out)
    })
    .await?;
    Response::builder()
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(bytes))
        .map_err(|err| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))
}

async fn skill_classes(
    State(state): State<Arc<AppState>>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let legacy = state.legacy_path()?;
    let needle = str_arg(&query, "query", "").trim().to_lowercase();
    let sort_key = str_arg(&query, "sort", "score").to_lowercase();
    let limit = strict_int_arg(&query, "limit", 50)?.clamp(1, 200);
    let offset = strict_int_arg(&query, "offset", 0)?.max(0);
    let bytes = blocking(move || {
        let conn = open_ro(&legacy)?;
        let mut classes = build_skill_classes(&conn)?;
        if !needle.is_empty() {
            let (clause, values) = skill_match_condition(&needle).expect("needle is non-empty");
            let rows = query_maps_values(
                &conn,
                &format!("SELECT sr.skill_id AS id FROM skill_records sr WHERE {clause}"),
                values,
            )?;
            let matching: HashSet<String> = rows.iter().map(|row| as_str(row, "id")).collect();
            classes.retain(|class| class.member_ids.iter().any(|id| matching.contains(id)));
        }
        sort_skill_classes(&mut classes, &sort_key);
        let total = classes.len();
        let page: Vec<&SkillClass> = classes
            .iter()
            .skip(offset as usize)
            .take(limit as usize)
            .collect();
        let rep_ids: Vec<String> = page
            .iter()
            .map(|class| class.representative_id.clone())
            .collect();
        let mut representatives: HashMap<String, SkillMeta> = HashMap::new();
        if !rep_ids.is_empty() {
            let marks = placeholders(rep_ids.len());
            let values = rep_ids
                .iter()
                .map(|id| rusqlite::types::Value::Text(id.clone()))
                .collect::<Vec<_>>();
            for row in query_maps_values(
                &conn,
                &format!(
                    "SELECT {SKILL_COLUMNS} FROM skill_records sr WHERE sr.skill_id IN ({marks})"
                ),
                values,
            )? {
                let meta = SkillMeta::from_row(&row);
                representatives.insert(meta.skill_id.clone(), meta);
            }
        }
        let aux = SkillAux::load(&conn, &rep_ids)?;
        let mut out: Vec<u8> = Vec::new();
        out.extend_from_slice(b"{\"items\":[");
        let mut count = 0usize;
        for class in &page {
            let Some(meta) = representatives.get(&class.representative_id) else {
                continue;
            };
            let representative = skill_value(&conn, &aux, meta)?;
            let item = json!({
                "class_id": class.representative_id,
                "representative": representative,
                "version_count": class.version_count,
                "active_count": class.active_count,
                "best_score": class.best_score,
                "average_score": class.average_score,
                "latest_updated": class.latest_updated,
                "origins": class.origins,
                "tags": class.tags,
                "total_selections": class.total_selections,
                "trust_uniform": class.trust_uniform,
            });
            if count > 0 {
                out.push(b',');
            }
            write_json(&mut out, &item)?;
            count += 1;
        }
        out.extend_from_slice(
            format!(
                "],\"count\":{count},\"total\":{total},\"limit\":{limit},\"offset\":{offset}}}"
            )
            .as_bytes(),
        );
        Ok(out)
    })
    .await?;
    Response::builder()
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(bytes))
        .map_err(|err| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))
}

async fn skill_stats(State(state): State<Arc<AppState>>) -> Result<Json<Value>, ApiError> {
    let legacy = state.legacy_path()?;
    let body = blocking(move || {
        let conn = open_ro(&legacy)?;
        skill_summary(&conn)
    })
    .await?;
    Ok(Json(body))
}

async fn skill_detail(
    State(state): State<Arc<AppState>>,
    AxPath(skill_id): AxPath<String>,
) -> Result<Json<Value>, ApiError> {
    let legacy = state.legacy_path()?;
    let body = blocking(move || {
        let conn = open_ro(&legacy)?;
        let rows = query_maps(
            &conn,
            &format!("SELECT {SKILL_COLUMNS} FROM skill_records sr WHERE sr.skill_id=?"),
            &[&skill_id],
        )?;
        let Some(row) = rows.first() else {
            return Err(ApiError::not_found(format!("Unknown skill_id: {skill_id}")));
        };
        let meta = SkillMeta::from_row(row);
        let aux = SkillAux::load(&conn, std::slice::from_ref(&skill_id))?;
        let mut value = skill_value(&conn, &aux, &meta)?;
        let analyses = load_analyses(&conn, &skill_id, 10)?;
        let source = read_skill_source(&skill_id, &conn)?;
        if let Value::Object(map) = &mut value {
            map.insert("recent_analyses".into(), Value::Array(analyses));
            map.insert("source".into(), source);
        }
        Ok(value)
    })
    .await?;
    Ok(Json(body))
}

fn read_skill_source(skill_id: &str, conn: &Connection) -> Result<Value, ApiError> {
    let rows = query_maps(
        conn,
        "SELECT path FROM skill_records WHERE skill_id=?",
        &[&skill_id],
    )?;
    let path = rows
        .first()
        .map(|row| as_str(row, "path"))
        .unwrap_or_default();
    if path.is_empty() || !FsPath::new(&path).is_file() {
        return Ok(json!({"exists": false, "path": path, "content": Value::Null}));
    }
    match std::fs::read_to_string(&path) {
        Ok(content) => Ok(json!({"exists": true, "path": path, "content": content})),
        Err(_) => Ok(json!({"exists": false, "path": path, "content": Value::Null})),
    }
}

async fn skill_source(
    State(state): State<Arc<AppState>>,
    AxPath(skill_id): AxPath<String>,
) -> Result<Json<Value>, ApiError> {
    let legacy = state.legacy_path()?;
    let body = blocking(move || {
        let conn = open_ro(&legacy)?;
        if query_maps(
            &conn,
            "SELECT skill_id FROM skill_records WHERE skill_id=?",
            &[&skill_id],
        )?
        .is_empty()
        {
            return Err(ApiError::not_found(format!("Unknown skill_id: {skill_id}")));
        }
        read_skill_source(&skill_id, &conn)
    })
    .await?;
    Ok(Json(body))
}

async fn skill_lineage(
    State(state): State<Arc<AppState>>,
    AxPath(skill_id): AxPath<String>,
) -> Result<Json<Value>, ApiError> {
    let legacy = state.legacy_path()?;
    let body = blocking(move || {
        let conn = open_ro(&legacy)?;
        lineage_payload(&conn, &skill_id)?
            .ok_or_else(|| ApiError::not_found(format!("Unknown skill_id: {skill_id}")))
    })
    .await?;
    Ok(Json(body))
}

/// Parent/child closure of one skill, bounded to the family (recursive CTE, so
/// unrelated skills never leave the database).
fn lineage_family(conn: &Connection, skill_id: &str) -> Result<Vec<String>, ApiError> {
    let rows = query_maps(
        conn,
        "WITH RECURSIVE fam(skill_id) AS ( \
             SELECT ? \
             UNION \
             SELECT p.parent_skill_id FROM skill_lineage_parents p \
             JOIN fam f ON p.skill_id = f.skill_id \
             UNION \
             SELECT p.skill_id FROM skill_lineage_parents p \
             JOIN fam f ON p.parent_skill_id = f.skill_id \
         ) SELECT skill_id FROM fam ORDER BY skill_id",
        &[&skill_id],
    )?;
    Ok(rows.iter().map(|row| as_str(row, "skill_id")).collect())
}

fn lineage_payload(conn: &Connection, skill_id: &str) -> Result<Option<Value>, ApiError> {
    if query_maps(
        conn,
        "SELECT skill_id FROM skill_records WHERE skill_id=?",
        &[&skill_id],
    )?
    .is_empty()
    {
        return Ok(None);
    }
    let family = lineage_family(conn, skill_id)?;
    let marks = placeholders(family.len());
    let values = family
        .iter()
        .map(|id| rusqlite::types::Value::Text(id.clone()))
        .collect::<Vec<_>>();
    let rows = query_maps_values(
        conn,
        &format!(
            "SELECT {SKILL_COLUMNS} FROM skill_records sr WHERE sr.skill_id IN ({marks}) \
             ORDER BY sr.skill_id"
        ),
        values,
    )?;
    let metas: Vec<SkillMeta> = rows.iter().map(SkillMeta::from_row).collect();
    let ids: Vec<String> = metas.iter().map(|meta| meta.skill_id.clone()).collect();
    let aux = SkillAux::load(conn, &ids)?;

    let mut nodes = Vec::with_capacity(metas.len());
    let mut edges = Vec::new();
    for meta in &metas {
        let rates = skill_rates(&aux, meta);
        let (trust_successes, trust_failures) =
            aux.trust.get(&meta.skill_id).copied().unwrap_or((0, 0));
        let tags = aux.tags.get(&meta.skill_id).cloned().unwrap_or_default();
        nodes.push(json!({
            "skill_id": meta.skill_id,
            "name": meta.name,
            "description": meta.description,
            "origin": meta.origin,
            "generation": meta.generation,
            "created_at": meta.created_at,
            "visibility": meta.visibility,
            "is_active": meta.is_active,
            "enabled": meta.enabled,
            "trust_state": meta.trust_state,
            "trust_successes": trust_successes,
            "trust_failures": trust_failures,
            "tags": tags,
            "score": rates.score,
            "effective_rate": rates.effective_rate,
            "total_selections": meta.selections,
        }));
        if let Some(parents) = aux.parents.get(&meta.skill_id) {
            for parent in parents {
                edges.push(json!({
                    "source": parent,
                    "target": meta.skill_id,
                }));
            }
        }
    }

    Ok(Some(json!({
        "skill_id": skill_id,
        "nodes": nodes,
        "edges": edges,
        "total_nodes": metas.len(),
    })))
}

// ---------------------------------------------------------------------------
// Health and overview
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// `/api/v1/search` — this service's own index, same ranking as the MCP tool
// ---------------------------------------------------------------------------

async fn api_search(
    State(state): State<Arc<AppState>>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    let text = query
        .get("q")
        .map(|raw| raw.trim().to_string())
        .unwrap_or_default();
    if text.is_empty() {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, "empty query"));
    }
    let limit = int_arg(&query, "limit", 20).clamp(1, search::MAX_LIMIT as i64) as usize;
    let db = state.index_db.clone();
    let cfg = state.cfg.clone();
    let legacy = state.legacy.clone();
    let body = blocking(move || {
        let conn = open_ro(&db)?;
        let mut hits = search::search(&cfg, &conn, &text, limit)
            .map_err(|err| ApiError::unavailable(format!("search failed: {err}")))?;
        crate::trust::attach_trust(legacy.as_deref().filter(|path| path.is_file()), &mut hits);
        let mut category = conn.prepare("SELECT category FROM docs WHERE skill_id = ?1")?;
        let mut results = Vec::with_capacity(hits.len());
        for hit in hits {
            let category: String = category
                .query_row([&hit.skill_id], |row| row.get(0))
                .unwrap_or_default();
            results.push(json!({
                "skill_id": hit.skill_id,
                "name": hit.name,
                "description": hit.description,
                "score": round_to(hit.score, 3),
                "category": category,
                "trust_state": hit.trust_state,
                "trust_successes": hit.trust_successes,
                "trust_failures": hit.trust_failures,
            }));
        }
        let count = results.len();
        Ok(json!({
            "results": results,
            "count": count,
            "query": text,
        }))
    })
    .await?;
    Ok(Json(body))
}

const SEARCH_PAGE: &str = include_str!("dashboard_search.html");

async fn search_page() -> Response {
    (
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        SEARCH_PAGE,
    )
        .into_response()
}

async fn health(State(state): State<Arc<AppState>>) -> Result<Json<Value>, ApiError> {
    let legacy = state.legacy_path()?;
    let evidence = state.evidence.clone();
    let frontend = state.frontend_dist().is_some();
    let roots = state.roots.clone();
    let project_root = state.project_root.clone();
    let body = blocking(move || {
        open_ro(&legacy)?;
        let workflows = discover_workflows(&roots);
        Ok(json!({
            "status": "ok",
            "checked_at": format!("{}Z", utc_now_string()),
            "project_root": project_root.display().to_string(),
            "db_path": legacy.display().to_string(),
            "evidence_db_path": evidence.display().to_string(),
            "db_exists": legacy.is_file(),
            "evidence_db_exists": evidence.is_file(),
            "frontend_dist_exists": frontend,
            "workflow_roots": roots.iter().map(|root| root.display().to_string()).collect::<Vec<_>>(),
            "workflow_count": workflows.len(),
        }))
    })
    .await?;
    Ok(Json(body))
}

const PIPELINE_STAGES: [(&str, &str, &str); 6] = [
    (
        "initialize",
        "Initialize",
        "Load LLM, grounding backends, recording, registry, analyzer, and evolver.",
    ),
    (
        "select-skills",
        "Skill Selection",
        "Select candidate skills and write selection metadata before execution.",
    ),
    (
        "phase-1-skill",
        "Skill Phase",
        "Run the task with injected skill context whenever matching skills exist.",
    ),
    (
        "phase-2-fallback",
        "Tool Fallback",
        "Fallback to tool-only execution when the skill-guided phase fails or no skills match.",
    ),
    (
        "analysis",
        "Execution Analysis",
        "Persist metadata, trajectory, and post-run execution judgments.",
    ),
    (
        "evolution",
        "Skill Evolution",
        "Trigger fix / derived / captured evolution and periodic quality checks.",
    ),
];

/// Serialize straight into the response buffer so the `Value` tree of a page is
/// built and dropped one skill at a time. Building the whole tree first (and
/// letting axum's `Json` copy it a second time) is what kept multi-MB chunk
/// allocations in the runtime workers.
fn write_json(out: &mut Vec<u8>, value: &Value) -> Result<(), ApiError> {
    serde_json::to_writer(&mut *out, value)
        .map_err(|err| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))
}

fn write_skill_array(conn: &Connection, out: &mut Vec<u8>, order: &str) -> Result<(), ApiError> {
    let mut first = true;
    for_each_skill_value(conn, "", order, Vec::new(), 5, |value| {
        if !first {
            out.push(b',');
        }
        first = false;
        write_json(out, &value)
    })?;
    Ok(())
}

async fn overview(State(state): State<Arc<AppState>>) -> Result<Response, ApiError> {
    let legacy = state.legacy_path()?;
    let evidence = state.evidence.clone();
    let frontend = state.frontend_dist().is_some();
    let roots = state.roots.clone();
    let project_root = state.project_root.clone();
    let bytes = blocking(move || {
        let conn = open_ro(&legacy)?;
        let summary = skill_summary(&conn)?;
        let average_score = summary.get("average_score").cloned().unwrap_or(json!(0.0));
        let dirs = discover_workflows(&roots);
        let summaries: Vec<Value> = dirs
            .iter()
            .map(|dir| {
                let session = load_session(dir);
                summary_value(dir, &roots, &project_root, &session)
            })
            .collect();

        let average_success = if summaries.is_empty() {
            0.0
        } else {
            let sum: f64 = summaries
                .iter()
                .map(|summary| {
                    summary
                        .get("success_rate")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0)
                })
                .sum();
            round_to(sum / summaries.len() as f64 * 100.0, 1)
        };
        let step_rates: Vec<f64> = summaries
            .iter()
            .filter_map(|summary| {
                let step = summary.get("step_statistics")?;
                if step.get("available").and_then(Value::as_bool) != Some(true) {
                    return None;
                }
                step.get("success_rate").and_then(Value::as_f64)
            })
            .collect();
        let measured_count = step_rates.len();
        let average_step_success_rate = if step_rates.is_empty() {
            None
        } else {
            Some(round_to(
                step_rates.iter().sum::<f64>() / step_rates.len() as f64,
                4,
            ))
        };

        let mut out: Vec<u8> = Vec::with_capacity(8 << 20);
        out.extend_from_slice(b"{\"health\":");
        write_json(
            &mut out,
            &json!({
                "status": "ok",
                "checked_at": format!("{}Z", utc_now_string()),
                "db_path": legacy.display().to_string(),
                "evidence_db_path": evidence.display().to_string(),
                "workflow_count": summaries.len(),
                "frontend_dist_exists": frontend,
            }),
        )?;
        out.extend_from_slice(b",\"pipeline\":");
        write_json(
            &mut out,
            &Value::Array(
                PIPELINE_STAGES
                    .iter()
                    .map(|(id, title, description)| {
                        json!({"id": id, "title": title, "description": description})
                    })
                    .collect(),
            ),
        )?;
        out.extend_from_slice(b",\"skills\":{\"summary\":");
        write_json(&mut out, &summary)?;
        out.extend_from_slice(b",\"average_score\":");
        write_json(&mut out, &average_score)?;
        out.extend_from_slice(b",\"top\":[");
        write_skill_array(&conn, &mut out, &score_order())?;
        out.extend_from_slice(b"],\"recent\":[");
        write_skill_array(&conn, &mut out, "sr.last_updated DESC")?;
        out.extend_from_slice(b"]},\"workflows\":{\"total\":");
        write_json(&mut out, &json!(summaries.len()))?;
        out.extend_from_slice(b",\"average_success_rate\":");
        write_json(&mut out, &json!(average_success))?;
        out.extend_from_slice(b",\"measured_count\":");
        write_json(&mut out, &json!(measured_count))?;
        out.extend_from_slice(b",\"average_step_success_rate\":");
        write_json(&mut out, &json!(average_step_success_rate))?;
        out.extend_from_slice(b",\"recent\":");
        write_json(
            &mut out,
            &Value::Array(summaries.iter().take(5).cloned().collect()),
        )?;
        out.extend_from_slice(b"}}");
        Ok(out)
    })
    .await?;
    Response::builder()
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(bytes))
        .map_err(|err| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))
}

// ---------------------------------------------------------------------------
// Evolution audit (evidence.db, read-only except the reject route)
// ---------------------------------------------------------------------------

// Explicit column lists: `SELECT *` here would carry packet snapshots and
// scope blobs into every list response.
const JOB_COLUMNS: &str = "job_id, trigger_type, reason, reason_tags_json, status, scope_json, \
     manifest_watermark, evidence_profile, subprofile, profile_fallback, idempotency_key, \
     attempts, locked_at, locked_by, created_at, scheduled_at, completed_at, error, result_ref";
const CANDIDATE_COLUMNS: &str = "candidate_id, proposed_action, status, admission_id, \
     source_task_ids_json, target_skill_ids_json, decision_id, decision_snapshot_json, \
     evidence_refs_json, similar_skill_ids_json, recurrence, recurrence_count, merge_key, \
     created_at, updated_at, promoted_action_id, rejection_reason, \
     last_recheck_result_json, blocked_reason, needed_evidence_json";
const DECISION_COLUMNS: &str = "decision_id, trigger_job_id, packet_id, proposed_action, \
     candidate_policy, target_skill_ids_json, reason_summary, reason_tags_json, confidence, \
     risks_json, source_analysis_id, noop_reason, analyzed_by, created_at";
const ADMISSION_COLUMNS: &str = "admission_id, decision_id, packet_id, outcome, \
     hard_failures_json, warnings_json, required_refs_checked_json, reviewed_by, created_at";
const VALIDATION_COLUMNS: &str = "validation_id, authoring_id, decision_id, packet_id, outcome, \
     deterministic_failures_json, semantic_warnings_json, changed_files_json, \
     provenance_refs_json, checked_at, checked_by";
const ACTION_COLUMNS: &str = "action_id, decision_id, trigger_job_id, authoring_id, validation_id, \
     action_type, commit_status, skill_id, parent_skill_ids_json, changed_files_json, \
     evidence_refs_json, staging_dir, active_target_dir, backup_dir, failure_reason, \
     created_at, committed_at";
const ACTION_FAILURE_COLUMNS: &str = "failure_id, action_id, phase, status, error, \
     details_json, created_at";
const REF_COLUMNS: &str = "ref_id, ref_type, uri, session_id, task_id, parent_task_id, turn_id, \
     agent_id, producer, created_at, reliability, role, content_hash, preview, metadata_json, \
     contains_secret, first_event_id, last_event_id, first_seen_watermark, last_seen_watermark";
const QUALITY_SIGNAL_COLUMNS: &str = "signal_id, merge_key, signal_type, subject_type, \
     subject_id, actionability, evidence_status, ref_id, source_watermark, \
     signal_write_watermark, created_at, updated_at";

fn ids_where(
    conn: &Connection,
    table: &str,
    id_column: &str,
    where_sql: &str,
    params: &[&dyn ToSql],
) -> Result<Vec<Value>, ApiError> {
    if !table_exists(conn, table)? {
        return Ok(Vec::new());
    }
    let sql =
        format!("SELECT {id_column} AS id FROM {table} WHERE {where_sql} ORDER BY {id_column}");
    let rows = query_maps(conn, &sql, params)?;
    Ok(rows
        .iter()
        .map(|row| as_str(row, "id"))
        .filter(|id| !id.is_empty())
        .map(Value::String)
        .collect())
}

fn ids_in(
    conn: &Connection,
    table: &str,
    id_column: &str,
    match_column: &str,
    values: &[Value],
) -> Result<Vec<Value>, ApiError> {
    let ids: Vec<String> = values
        .iter()
        .map(value_text)
        .filter(|id| !id.is_empty())
        .collect();
    if ids.is_empty() || !table_exists(conn, table)? {
        return Ok(Vec::new());
    }
    let placeholders = vec!["?"; ids.len()].join(",");
    let sql = format!(
        "SELECT {id_column} AS id FROM {table} WHERE {match_column} IN ({placeholders}) ORDER BY {id_column}"
    );
    let params: Vec<&dyn ToSql> = ids.iter().map(|id| id as &dyn ToSql).collect();
    let rows = query_maps(conn, &sql, &params)?;
    Ok(rows
        .iter()
        .map(|row| as_str(row, "id"))
        .filter(|id| !id.is_empty())
        .map(Value::String)
        .collect())
}

fn job_links(conn: &Connection, job_id: &str) -> Result<Map<String, Value>, ApiError> {
    let packet_ids = ids_where(
        conn,
        "evidence_packets",
        "packet_id",
        "trigger_job_id=?",
        &[&job_id],
    )?;
    let decision_ids = ids_where(
        conn,
        "decision_rationales",
        "decision_id",
        "trigger_job_id=?",
        &[&job_id],
    )?;
    let admission_ids = ids_in(
        conn,
        "admission_results",
        "admission_id",
        "decision_id",
        &decision_ids,
    )?;
    let candidate_ids = ids_in(
        conn,
        "evolution_candidates",
        "candidate_id",
        "decision_id",
        &decision_ids,
    )?;
    let action_ids = ids_where(
        conn,
        "evolution_actions",
        "action_id",
        "trigger_job_id=?",
        &[&job_id],
    )?;
    let validation_ids = ids_in(
        conn,
        "validation_results",
        "validation_id",
        "decision_id",
        &decision_ids,
    )?;
    let mut links = Map::new();
    links.insert("packet_ids".into(), Value::Array(packet_ids));
    links.insert("decision_ids".into(), Value::Array(decision_ids));
    links.insert("admission_ids".into(), Value::Array(admission_ids));
    links.insert("candidate_ids".into(), Value::Array(candidate_ids));
    links.insert("validation_ids".into(), Value::Array(validation_ids));
    links.insert("action_ids".into(), Value::Array(action_ids));
    Ok(links)
}

fn jobs_payload(
    conn: &Connection,
    status: Option<&str>,
    limit: i64,
) -> Result<Vec<Value>, ApiError> {
    if !table_exists(conn, "trigger_jobs")? {
        return Ok(Vec::new());
    }
    let rows = match status {
        None => query_maps(
            conn,
            &format!(
                "SELECT {JOB_COLUMNS} FROM trigger_jobs ORDER BY created_at DESC, job_id LIMIT ?"
            ),
            &[&limit],
        )?,
        Some(status) => query_maps(
            conn,
            &format!(
                "SELECT {JOB_COLUMNS} FROM trigger_jobs WHERE status=? \
                 ORDER BY created_at DESC, job_id LIMIT ?"
            ),
            &[&status, &limit],
        )?,
    };
    rows.iter().map(|row| job_value(conn, row)).collect()
}

fn job_value(conn: &Connection, row: &Map<String, Value>) -> Result<Value, ApiError> {
    let mut payload = row.clone();
    let job_id = as_str(&payload, "job_id");
    let reason_tags = take_list(&mut payload, "reason_tags_json");
    let scope = take_object(&mut payload, "scope_json");
    payload.insert("reason_tags".into(), Value::Array(reason_tags));
    payload.insert("scope".into(), Value::Object(scope));
    let fallback = as_bool(&payload, "profile_fallback");
    payload.insert("profile_fallback".into(), json!(fallback));
    for (key, value) in job_links(conn, &job_id)? {
        payload.insert(key, value);
    }
    Ok(Value::Object(payload))
}

fn job_value_by_id(conn: &Connection, job_id: &str) -> Result<Option<Value>, ApiError> {
    if !table_exists(conn, "trigger_jobs")? {
        return Ok(None);
    }
    let rows = query_maps(
        conn,
        &format!("SELECT {JOB_COLUMNS} FROM trigger_jobs WHERE job_id=?"),
        &[&job_id],
    )?;
    match rows.first() {
        Some(row) => Ok(Some(job_value(conn, row)?)),
        None => Ok(None),
    }
}

/// Run `query` against the evidence store read-only inside a blocking task
/// (empty item list when the store file is absent) and wrap the result in the
/// `{items, count}` shape the legacy dashboard expects.
async fn evidence_list(
    state: &AppState,
    query: impl FnOnce(&Connection) -> Result<Vec<Value>, ApiError> + Send + 'static,
) -> Result<Json<Value>, ApiError> {
    state.legacy_path()?;
    let evidence = state.evidence.clone();
    let body = blocking(move || {
        let items = if evidence.is_file() {
            let conn = open_ro(&evidence)?;
            query(&conn)?
        } else {
            Vec::new()
        };
        let count = items.len();
        Ok(json!({"items": items, "count": count}))
    })
    .await?;
    Ok(Json(body))
}

/// The `{id}` detail shape: one optional payload from the evidence store inside
/// a blocking task (absent store counts as absent payload), `404` with the
/// given message otherwise.
async fn evidence_one(
    state: &AppState,
    not_found: String,
    query: impl FnOnce(&Connection) -> Result<Option<Value>, ApiError> + Send + 'static,
) -> Result<Json<Value>, ApiError> {
    state.legacy_path()?;
    let evidence = state.evidence.clone();
    let body = blocking(move || {
        let payload = if evidence.is_file() {
            let conn = open_ro(&evidence)?;
            query(&conn)?
        } else {
            None
        };
        payload.ok_or_else(|| ApiError::not_found(not_found))
    })
    .await?;
    Ok(Json(body))
}

async fn evolution_jobs(
    State(state): State<Arc<AppState>>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    let status = none_if_all(&str_arg(&query, "status", ""));
    let limit = limit_arg(&query, "limit", 100);
    evidence_list(&state, move |conn| {
        jobs_payload(conn, status.as_deref(), limit)
    })
    .await
}

async fn evolution_job(
    State(state): State<Arc<AppState>>,
    AxPath(job_id): AxPath<String>,
) -> Result<Json<Value>, ApiError> {
    evidence_one(
        &state,
        format!("Unknown evolution job: {job_id}"),
        move |conn| job_value_by_id(conn, &job_id),
    )
    .await
}

async fn evolution_packet(
    State(state): State<Arc<AppState>>,
    AxPath(packet_id): AxPath<String>,
) -> Result<Json<Value>, ApiError> {
    evidence_one(
        &state,
        format!("Unknown evidence packet: {packet_id}"),
        move |conn| {
            if !table_exists(conn, "evidence_packets")? {
                return Ok(None);
            }
            Ok(query_maps(
                conn,
                "SELECT packet_json FROM evidence_packets WHERE packet_id=?",
                &[&packet_id],
            )?
            .first()
            .and_then(|row| serde_json::from_str::<Value>(&as_str(row, "packet_json")).ok())
            .filter(|value| value.is_object()))
        },
    )
    .await
}

fn decision_payload(conn: &Connection, decision_id: &str) -> Result<Option<Value>, ApiError> {
    if !table_exists(conn, "decision_rationales")? {
        return Ok(None);
    }
    let Some(row) = query_maps(
        conn,
        &format!("SELECT {DECISION_COLUMNS} FROM decision_rationales WHERE decision_id=?"),
        &[&decision_id],
    )?
    .into_iter()
    .next() else {
        return Ok(None);
    };

    let mut claims = Vec::new();
    if table_exists(conn, "decision_evidence_claims")? {
        for claim in query_maps(
            conn,
            "SELECT claim, refs_json, confidence FROM decision_evidence_claims WHERE decision_id=? ORDER BY id",
            &[&decision_id],
        )? {
            claims.push(json!({
                "claim": as_str(&claim, "claim"),
                "refs": json_text_list(&as_str(&claim, "refs_json")),
                "confidence": as_str(&claim, "confidence"),
            }));
        }
    }

    let mut decision = Map::new();
    decision.insert("decision_id".into(), json!(decision_id));
    decision.insert(
        "trigger_job_id".into(),
        json!(as_str(&row, "trigger_job_id")),
    );
    decision.insert("packet_id".into(), json!(as_str(&row, "packet_id")));
    decision.insert(
        "proposed_action".into(),
        json!(as_str(&row, "proposed_action")),
    );
    decision.insert(
        "candidate_policy".into(),
        json!(as_str(&row, "candidate_policy")),
    );
    decision.insert(
        "target_skill_ids".into(),
        Value::Array(json_text_list(&as_str(&row, "target_skill_ids_json"))),
    );
    decision.insert(
        "reason_summary".into(),
        json!(as_str(&row, "reason_summary")),
    );
    decision.insert(
        "reason_tags".into(),
        Value::Array(json_text_list(&as_str(&row, "reason_tags_json"))),
    );
    decision.insert("evidence_claims".into(), Value::Array(claims));
    decision.insert(
        "confidence".into(),
        row.get("confidence").cloned().unwrap_or(json!(0.0)),
    );
    decision.insert(
        "risks".into(),
        Value::Array(json_text_list(&as_str(&row, "risks_json"))),
    );
    decision.insert(
        "source_analysis_id".into(),
        row.get("source_analysis_id")
            .cloned()
            .unwrap_or(Value::Null),
    );
    decision.insert(
        "noop_reason".into(),
        row.get("noop_reason").cloned().unwrap_or(Value::Null),
    );
    decision.insert("analyzed_by".into(), json!(as_str(&row, "analyzed_by")));
    decision.insert("created_at".into(), json!(as_str(&row, "created_at")));
    decision.insert(
        "admission".into(),
        latest_admission(conn, decision_id)?.unwrap_or(Value::Null),
    );
    decision.insert(
        "candidate_ids".into(),
        Value::Array(ids_where(
            conn,
            "evolution_candidates",
            "candidate_id",
            "decision_id=?",
            &[&decision_id],
        )?),
    );
    decision.insert(
        "action_ids".into(),
        Value::Array(ids_where(
            conn,
            "evolution_actions",
            "action_id",
            "decision_id=?",
            &[&decision_id],
        )?),
    );
    Ok(Some(Value::Object(decision)))
}

fn latest_admission(conn: &Connection, decision_id: &str) -> Result<Option<Value>, ApiError> {
    if !table_exists(conn, "admission_results")? {
        return Ok(None);
    }
    let rows = query_maps(
        conn,
        &format!(
            "SELECT {ADMISSION_COLUMNS} FROM admission_results WHERE decision_id=? \
             ORDER BY created_at DESC, admission_id DESC LIMIT 1"
        ),
        &[&decision_id],
    )?;
    Ok(rows.into_iter().next().map(|row| {
        let mut payload = Map::new();
        payload.insert("admission_id".into(), json!(as_str(&row, "admission_id")));
        payload.insert("decision_id".into(), json!(as_str(&row, "decision_id")));
        payload.insert("packet_id".into(), json!(as_str(&row, "packet_id")));
        payload.insert("outcome".into(), json!(as_str(&row, "outcome")));
        payload.insert(
            "hard_failures".into(),
            Value::Array(json_text_list(&as_str(&row, "hard_failures_json"))),
        );
        payload.insert(
            "warnings".into(),
            Value::Array(json_text_list(&as_str(&row, "warnings_json"))),
        );
        payload.insert(
            "required_refs_checked".into(),
            Value::Array(json_text_list(&as_str(&row, "required_refs_checked_json"))),
        );
        payload.insert("reviewed_by".into(), json!(as_str(&row, "reviewed_by")));
        payload.insert("created_at".into(), json!(as_str(&row, "created_at")));
        Value::Object(payload)
    }))
}

async fn evolution_decision(
    State(state): State<Arc<AppState>>,
    AxPath(decision_id): AxPath<String>,
) -> Result<Json<Value>, ApiError> {
    evidence_one(
        &state,
        format!("Unknown evolution decision: {decision_id}"),
        move |conn| decision_payload(conn, &decision_id),
    )
    .await
}

fn candidate_value(row: &Map<String, Value>) -> Value {
    json!({
        "candidate_id": as_str(row, "candidate_id"),
        "proposed_action": as_str(row, "proposed_action"),
        "status": as_str(row, "status"),
        "admission_id": as_str(row, "admission_id"),
        "source_task_ids": json_text_list(&as_str(row, "source_task_ids_json")),
        "target_skill_ids": json_text_list(&as_str(row, "target_skill_ids_json")),
        "decision_id": as_str(row, "decision_id"),
        "decision_snapshot": Value::Object(json_text_object(&as_str(row, "decision_snapshot_json"))),
        "evidence_refs": json_text_list(&as_str(row, "evidence_refs_json")),
        "similar_skill_ids": json_text_list(&as_str(row, "similar_skill_ids_json")),
        "recurrence": as_str(row, "recurrence"),
        "recurrence_count": as_i64(row, "recurrence_count").max(1),
        "merge_key": as_str(row, "merge_key"),
        "created_at": as_str(row, "created_at"),
        "updated_at": as_str(row, "updated_at"),
        "promoted_action_id": as_opt_str(row, "promoted_action_id"),
        "rejection_reason": as_opt_str(row, "rejection_reason"),
        "last_recheck_result": if as_str(row, "last_recheck_result_json").is_empty() {
            Value::Null
        } else {
            Value::Object(json_text_object(&as_str(row, "last_recheck_result_json")))
        },
        "blocked_reason": as_opt_str(row, "blocked_reason"),
        "needed_evidence": json_text_list(&as_str(row, "needed_evidence_json")),
    })
}

fn candidates_payload(
    conn: &Connection,
    status: Option<&str>,
    limit: i64,
) -> Result<Vec<Value>, ApiError> {
    if !table_exists(conn, "evolution_candidates")? {
        return Ok(Vec::new());
    }
    let rows = match status {
        Some(status) => query_maps(
            conn,
            &format!(
                "SELECT {CANDIDATE_COLUMNS} FROM evolution_candidates WHERE status=? \
                 ORDER BY updated_at DESC, candidate_id LIMIT ?"
            ),
            &[&status, &limit],
        )?,
        None => query_maps(
            conn,
            &format!(
                "SELECT {CANDIDATE_COLUMNS} FROM evolution_candidates \
                 ORDER BY updated_at DESC, candidate_id LIMIT ?"
            ),
            &[&limit],
        )?,
    };
    Ok(rows.iter().map(candidate_value).collect())
}

async fn evolution_candidates(
    State(state): State<Arc<AppState>>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    state.legacy_path()?;
    let evidence = state.evidence.clone();
    let raw_status = str_arg(&query, "status", "pending");
    let status = none_if_all(&raw_status);
    let limit = limit_arg(&query, "limit", 100);
    let body = blocking(move || {
        let items = if evidence.is_file() {
            let conn = open_ro(&evidence)?;
            candidates_payload(&conn, status.as_deref(), limit)?
        } else {
            Vec::new()
        };
        let count = items.len();
        Ok(json!({"items": items, "count": count, "status": raw_status}))
    })
    .await?;
    Ok(Json(body))
}

async fn evolution_candidate(
    State(state): State<Arc<AppState>>,
    AxPath(candidate_id): AxPath<String>,
) -> Result<Json<Value>, ApiError> {
    evidence_one(
        &state,
        format!("Unknown evolution candidate: {candidate_id}"),
        move |conn| {
            if table_exists(conn, "evolution_candidates")? {
                Ok(query_maps(
                    conn,
                    &format!(
                        "SELECT {CANDIDATE_COLUMNS} FROM evolution_candidates WHERE candidate_id=?"
                    ),
                    &[&candidate_id],
                )?
                .first()
                .map(candidate_value))
            } else {
                Ok(None)
            }
        },
    )
    .await
}

async fn evolution_interval_setting(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Value>, ApiError> {
    let current = crate::evolution::evolve_interval(&state.cfg);
    Ok(Json(json!({
        "minutes": current.minutes,
        "source": current.source.as_str(),
    })))
}

async fn put_evolution_interval_setting(
    State(state): State<Arc<AppState>>,
    body: axum::body::Bytes,
) -> Result<Json<Value>, ApiError> {
    let invalid = || {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            format!(
                "expected {{\"minutes\": N}} with an integer between 1 and {}",
                crate::evolution::EVOLVE_INTERVAL_MAX_MINUTES
            ),
        )
    };
    let value: Value = serde_json::from_slice(&body).map_err(|_| invalid())?;
    let object = value
        .as_object()
        .filter(|obj| obj.len() == 1)
        .ok_or_else(invalid)?;
    let minutes = object
        .get("minutes")
        .and_then(Value::as_i64)
        .filter(|minutes| (1..=crate::evolution::EVOLVE_INTERVAL_MAX_MINUTES).contains(minutes))
        .ok_or_else(invalid)?;
    let path = crate::evolution::settings_path(&state.cfg.evolution_root);
    crate::evolution::write_evolve_interval(&path, minutes).map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("cannot write settings: {err}"),
        )
    })?;
    Ok(Json(json!({ "minutes": minutes, "source": "file" })))
}

fn llm_settings_payload(cfg: &Config) -> Value {
    let effective = crate::evolution::effective_llm(cfg);
    let overrides = crate::evolution::llm_overrides(cfg);
    json!({
        "provider": effective.provider,
        "protocol": effective.protocol.as_str(),
        "url": effective.url,
        "model": effective.model,
        "key_configured": effective.key_configured(),
        "trust_semantic": effective.trust_semantic,
        "trust_simulate": effective.trust_simulate,
        "overrides": overrides,
    })
}

async fn llm_setting(State(state): State<Arc<AppState>>) -> Result<Json<Value>, ApiError> {
    Ok(Json(llm_settings_payload(&state.cfg)))
}

const LLM_SETTING_KEYS: [&str; 8] = [
    "provider",
    "protocol",
    "url",
    "model",
    "key",
    "clear_key",
    "trust_semantic",
    "trust_simulate",
];

/// `null` or a blank string resets the override; a non-empty string sets it.
fn reset_string(raw: &Value, field: &str) -> Result<Option<String>, ApiError> {
    let invalid = || {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            format!("{field} must be a string or null"),
        )
    };
    match raw {
        Value::Null => Ok(None),
        Value::String(text) => {
            let text = text.trim();
            Ok((!text.is_empty()).then(|| text.to_string()))
        }
        _ => Err(invalid()),
    }
}

fn reset_bool(raw: &Value, field: &str) -> Result<Option<bool>, ApiError> {
    match raw {
        Value::Null => Ok(None),
        Value::Bool(value) => Ok(Some(*value)),
        _ => Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            format!("{field} must be a boolean or null"),
        )),
    }
}

fn parse_llm_patch(body: &[u8]) -> Result<crate::evolution::LlmSettingsPatch, ApiError> {
    let bad = |message: &str| ApiError::new(StatusCode::BAD_REQUEST, message.to_string());
    let value: Value = serde_json::from_slice(body)
        .map_err(|_| bad("expected a JSON object with llm settings"))?;
    let object = value
        .as_object()
        .ok_or_else(|| bad("expected a JSON object with llm settings"))?;
    if let Some(unknown) = object
        .keys()
        .find(|key| !LLM_SETTING_KEYS.contains(&key.as_str()))
    {
        return Err(bad(&format!("unknown setting: {unknown}")));
    }
    let mut patch = crate::evolution::LlmSettingsPatch::default();
    if let Some(raw) = object.get("provider") {
        let provider = reset_string(raw, "provider")?;
        if let Some(name) = &provider
            && !crate::evolution::LLM_PROVIDERS.contains(&name.as_str())
        {
            return Err(bad("provider must be one of the known presets or null"));
        }
        patch.provider = Some(provider);
    }
    if let Some(raw) = object.get("protocol") {
        let protocol = reset_string(raw, "protocol")?;
        if let Some(name) = &protocol
            && !matches!(name.as_str(), "openai" | "anthropic")
        {
            return Err(bad("protocol must be openai, anthropic or null"));
        }
        patch.protocol = Some(protocol);
    }
    if let Some(raw) = object.get("url") {
        let url = reset_string(raw, "url")?;
        if let Some(url) = &url
            && !(url.starts_with("http://") || url.starts_with("https://"))
        {
            return Err(bad("url must start with http:// or https://, or be null"));
        }
        patch.url = Some(url);
    }
    if let Some(raw) = object.get("model") {
        patch.model = Some(reset_string(raw, "model")?);
    }
    if let Some(raw) = object.get("key") {
        let Value::String(key) = raw else {
            return Err(bad("key must be a string"));
        };
        let key = key.trim();
        patch.key = (!key.is_empty()).then(|| key.to_string());
    }
    if let Some(raw) = object.get("clear_key") {
        let Value::Bool(clear) = raw else {
            return Err(bad("clear_key must be a boolean"));
        };
        patch.clear_key = *clear;
    }
    if let Some(raw) = object.get("trust_semantic") {
        patch.trust_semantic = Some(reset_bool(raw, "trust_semantic")?);
    }
    if let Some(raw) = object.get("trust_simulate") {
        patch.trust_simulate = Some(reset_bool(raw, "trust_simulate")?);
    }
    Ok(patch)
}

async fn put_llm_setting(
    State(state): State<Arc<AppState>>,
    body: axum::body::Bytes,
) -> Result<Json<Value>, ApiError> {
    let patch = parse_llm_patch(&body)?;
    let path = crate::evolution::settings_path(&state.cfg.evolution_root);
    crate::evolution::apply_llm_patch(&state.cfg, &path, &patch).map_err(|err| match err {
        crate::evolution::LlmPatchError::KeyRequiredForNewUrl => {
            ApiError::new(StatusCode::BAD_REQUEST, "key_required_for_new_url")
        }
        crate::evolution::LlmPatchError::Io(err) => ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("cannot write settings: {err}"),
        ),
    })?;
    Ok(Json(llm_settings_payload(&state.cfg)))
}

struct LlmTestResult {
    ok: bool,
    latency_ms: Option<u64>,
    error: Option<String>,
}

/// One tiny completion against the effective settings, bounded to 20 s. The
/// blocking transport (120 s socket timeout) runs on its own thread so a hung
/// endpoint cannot hold the request or a runtime worker that long.
fn check_llm_connection(cfg: &Config) -> LlmTestResult {
    let effective = crate::evolution::effective_llm(cfg);
    if effective.url.trim().is_empty() || effective.model.trim().is_empty() {
        return LlmTestResult {
            ok: false,
            latency_ms: None,
            error: Some("not configured".into()),
        };
    }
    let key = effective.key().to_string();
    let chat = crate::llm::HttpChat::effective(cfg);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let started = std::time::Instant::now();
        let outcome = crate::llm::chat(
            &chat,
            "You are a health check. Answer with one short word.",
            "Reply OK.",
        )
        .map(|_| started.elapsed().as_millis() as u64)
        .map_err(|error| crate::llm::redact_key(&format!("{error}"), &key));
        let _ = tx.send(outcome);
    });
    match rx.recv_timeout(std::time::Duration::from_secs(20)) {
        Ok(Ok(latency_ms)) => LlmTestResult {
            ok: true,
            latency_ms: Some(latency_ms),
            error: None,
        },
        Ok(Err(error)) => LlmTestResult {
            ok: false,
            latency_ms: None,
            error: Some(error),
        },
        Err(_) => LlmTestResult {
            ok: false,
            latency_ms: None,
            error: Some("timeout after 20s".into()),
        },
    }
}

async fn test_llm_setting(State(state): State<Arc<AppState>>) -> Result<Json<Value>, ApiError> {
    let cfg = state.cfg.clone();
    let outcome = tokio::task::spawn_blocking(move || check_llm_connection(&cfg))
        .await
        .unwrap_or_else(|err| LlmTestResult {
            ok: false,
            latency_ms: None,
            error: Some(format!("task join: {err}")),
        });
    let body = match (outcome.ok, outcome.latency_ms, outcome.error) {
        (true, Some(latency_ms), _) => json!({"ok": true, "latency_ms": latency_ms}),
        (_, _, Some(error)) => json!({"ok": false, "error": error}),
        _ => json!({"ok": false, "error": "unknown error"}),
    };
    Ok(Json(body))
}

async fn reject_candidate(
    State(state): State<Arc<AppState>>,
    AxPath(candidate_id): AxPath<String>,
    body: Option<Json<Value>>,
) -> Result<Json<Value>, ApiError> {
    state.legacy_path()?;
    let evidence = state.evidence.clone();
    let reason = body
        .and_then(|Json(value)| {
            value
                .get("reason")
                .and_then(Value::as_str)
                .map(|text| text.trim().to_string())
        })
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| "manual reject".to_string());
    let payload = blocking(move || {
        if !evidence.is_file() {
            return Err(ApiError::not_found(format!(
                "Unknown evolution candidate: {candidate_id}"
            )));
        }
        let conn = open_rw(&evidence)?;
        let updated_at = utc_now_string();
        let changed = conn.execute(
            "UPDATE evolution_candidates SET status='rejected', updated_at=?, \
                promoted_action_id=NULL, rejection_reason=?, blocked_reason=NULL, \
                needed_evidence_json='[]' WHERE candidate_id=?",
            rusqlite::params![updated_at, reason, candidate_id],
        )?;
        if changed == 0 {
            return Err(ApiError::not_found(format!(
                "Unknown evolution candidate: {candidate_id}"
            )));
        }
        let row = query_maps(
            &conn,
            &format!("SELECT {CANDIDATE_COLUMNS} FROM evolution_candidates WHERE candidate_id=?"),
            &[&candidate_id],
        )?
        .into_iter()
        .next()
        .ok_or_else(|| {
            ApiError::not_found(format!("Unknown evolution candidate: {candidate_id}"))
        })?;
        Ok(candidate_value(&row))
    })
    .await?;
    Ok(Json(payload))
}

// ---------------------------------------------------------------------------
// Review queue, quality signals, actions, evidence refs
// ---------------------------------------------------------------------------

fn review_summary(primary: &[Value], secondary: &[Value]) -> String {
    let values: Vec<String> = primary
        .iter()
        .chain(secondary.iter())
        .map(value_text)
        .filter(|text| !text.trim().is_empty())
        .take(3)
        .collect();
    if values.is_empty() {
        "needs human review".to_string()
    } else {
        values.join(", ")
    }
}

fn candidate_review_summary(candidate: &Value) -> String {
    let needed: Vec<String> = candidate
        .get("needed_evidence")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(value_text)
                .filter(|text| !text.is_empty())
                .collect()
        })
        .unwrap_or_default();
    if !needed.is_empty() {
        return format!(
            "needs evidence: {}",
            needed
                .iter()
                .take(3)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    match candidate.get("blocked_reason").and_then(Value::as_str) {
        Some(reason) if !reason.trim().is_empty() => reason.to_string(),
        _ => "pending candidate review".to_string(),
    }
}

fn review_items(conn: &Connection, limit: i64) -> Result<Vec<Value>, ApiError> {
    let mut items = Vec::new();
    let candidates = candidates_payload(conn, Some("pending"), limit).unwrap_or_default();
    for candidate in candidates {
        let candidate_id = candidate
            .get("candidate_id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        items.push(json!({
            "item_id": format!("candidate:{candidate_id}"),
            "item_type": "candidate",
            "status": candidate.get("status").and_then(Value::as_str).unwrap_or("pending"),
            "title": candidate.get("proposed_action").and_then(Value::as_str).unwrap_or("Candidate review"),
            "summary": candidate_review_summary(&candidate),
            "created_at": candidate.get("created_at").cloned().unwrap_or(json!("")),
            "updated_at": candidate.get("updated_at").cloned().unwrap_or(json!("")),
            "candidate_id": candidate_id,
            "decision_id": candidate.get("decision_id").cloned().unwrap_or(json!("")),
            "admission_id": candidate.get("admission_id").cloned().unwrap_or(json!("")),
            "packet_id": "",
            "validation_id": "",
            "action_kind": "inspect",
            "approval_available": false,
            "blocking_stage": "candidate",
            "review_note": "Audit-only candidate. It can be inspected or rejected, but it never auto-promotes into a skill.",
        }));
    }

    if table_exists(conn, "admission_results")? {
        for row in query_maps(
            conn,
            &format!(
                "SELECT {ADMISSION_COLUMNS} FROM admission_results \
                 WHERE outcome IN ('needs_human_review', 'human_review') \
                 ORDER BY created_at DESC, admission_id LIMIT ?"
            ),
            &[&limit],
        )? {
            let failures = json_text_list(&as_str(&row, "hard_failures_json"));
            let warnings = json_text_list(&as_str(&row, "warnings_json"));
            let admission_id = as_str(&row, "admission_id");
            items.push(json!({
                "item_id": format!("admission:{admission_id}"),
                "item_type": "admission",
                "status": as_str(&row, "outcome"),
                "title": "Admission needs review",
                "summary": review_summary(&failures, &warnings),
                "created_at": as_str(&row, "created_at"),
                "updated_at": as_str(&row, "created_at"),
                "candidate_id": "",
                "decision_id": as_str(&row, "decision_id"),
                "admission_id": admission_id,
                "packet_id": as_str(&row, "packet_id"),
                "validation_id": "",
                "action_kind": "inspect",
                "approval_available": false,
                "blocking_stage": "admission",
                "review_note": "Admission human review is inspect-only in the dashboard. It cannot be overridden to direct; add evidence or issue an explicit manual evolve request to produce a new job.",
            }));
        }
    }

    if table_exists(conn, "validation_results")? {
        for row in query_maps(
            conn,
            &format!(
                "SELECT {VALIDATION_COLUMNS} FROM validation_results \
                 WHERE outcome IN ('needs_human_review', 'human_review') \
                 ORDER BY checked_at DESC, validation_id LIMIT ?"
            ),
            &[&limit],
        )? {
            let failures = json_text_list(&as_str(&row, "deterministic_failures_json"));
            let warnings = json_text_list(&as_str(&row, "semantic_warnings_json"));
            let validation_id = as_str(&row, "validation_id");
            items.push(json!({
                "item_id": format!("validation:{validation_id}"),
                "item_type": "validation",
                "status": as_str(&row, "outcome"),
                "title": "Validation needs review",
                "summary": review_summary(&failures, &warnings),
                "created_at": as_str(&row, "checked_at"),
                "updated_at": as_str(&row, "checked_at"),
                "candidate_id": "",
                "decision_id": as_str(&row, "decision_id"),
                "admission_id": "",
                "packet_id": as_str(&row, "packet_id"),
                "validation_id": validation_id,
                "action_kind": "inspect",
                "approval_available": false,
                "blocking_stage": "validation",
                "review_note": "Validation human review is inspect-only in the dashboard. It cannot override validator warnings or commit staged edits; resolve the warning or rerun through a deliberate manual evolution path.",
            }));
        }
    }

    items.sort_by(|a, b| {
        let key = |value: &Value| {
            value
                .get("updated_at")
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
                .or_else(|| value.get("created_at").and_then(Value::as_str))
                .unwrap_or("")
                .to_string()
        };
        key(b).cmp(&key(a))
    });
    items.truncate(limit as usize);
    Ok(items)
}

async fn evolution_review_items(
    State(state): State<Arc<AppState>>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    let limit = limit_arg(&query, "limit", 100);
    evidence_list(&state, move |conn| review_items(conn, limit)).await
}

fn latest_admission_for_job(conn: &Connection, job_id: &str) -> Result<Option<Value>, ApiError> {
    let decision_ids = ids_where(
        conn,
        "decision_rationales",
        "decision_id",
        "trigger_job_id=?",
        &[&job_id],
    )?;
    let mut latest: Option<(String, Value)> = None;
    for decision_id in decision_ids {
        let Some(admission) = latest_admission(conn, &value_text(&decision_id))? else {
            continue;
        };
        let created = admission
            .get("created_at")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if latest
            .as_ref()
            .map(|(best, _)| created > *best)
            .unwrap_or(true)
        {
            latest = Some((created, admission));
        }
    }
    Ok(latest.map(|(_, admission)| admission))
}

fn not_triggerable_reason(
    signal_type: &str,
    actionability: &str,
    evidence_status: &str,
    raw_backref_count: usize,
    has_job: bool,
) -> String {
    if signal_type == "aggregate_without_incident" || evidence_status == "aggregate_only" {
        return "quality_signal_aggregate_only".into();
    }
    if actionability != "trigger_review" {
        return "quality_signal_not_trigger_review".into();
    }
    if !matches!(evidence_status, "complete" | "actionable_partial") {
        return "quality_signal_incomplete".into();
    }
    if raw_backref_count == 0 {
        return "missing_raw_backrefs".into();
    }
    if !has_job {
        return "quality_signal_job_missing".into();
    }
    String::new()
}

fn quality_signal_row(
    conn: &Connection,
    row: &Map<String, Value>,
    jobs: &HashMap<String, Map<String, Value>>,
) -> Result<Value, ApiError> {
    let ref_id = as_str(row, "ref_id");
    let reference = ref_value(conn, &ref_id)?.unwrap_or(Value::Null);
    let metadata = reference
        .get("metadata")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let raw_backrefs: usize = reference
        .get("raw_backrefs")
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0);
    let job = jobs.get(&ref_id);
    let admission = match job {
        Some(job) => latest_admission_for_job(conn, &as_str(job, "job_id"))?,
        None => None,
    };
    let admission = admission.unwrap_or(Value::Null);
    let meta_str = |key: &str| metadata.get(key).map(value_text).unwrap_or_default();
    let pick = |key: &str| {
        let value = as_str(row, key);
        if value.is_empty() {
            meta_str(key)
        } else {
            value
        }
    };
    let signal_type = pick("signal_type");
    let subject_type = pick("subject_type");
    let subject_id = pick("subject_id");
    let actionability = pick("actionability");
    let evidence_status = pick("evidence_status");
    let merge_key = pick("merge_key");
    let job_id = job.map(|job| as_str(job, "job_id")).unwrap_or_default();
    let reason = not_triggerable_reason(
        &signal_type,
        &actionability,
        &evidence_status,
        raw_backrefs,
        job.is_some(),
    );
    Ok(json!({
        "signal_ref": ref_id,
        "signal_type": signal_type,
        "subject_type": subject_type,
        "subject_id": subject_id,
        "tool_key": meta_str("tool_key"),
        "skill_id": meta_str("skill_id"),
        "actionability": actionability,
        "evidence_status": evidence_status,
        "merge_key": merge_key,
        "raw_backref_count": raw_backrefs,
        "job_id": job_id,
        "job_status": job.map(|job| as_str(job, "status")).unwrap_or_default(),
        "admission_status": admission.get("outcome").and_then(Value::as_str).unwrap_or(""),
        "admission_hard_failures": admission.get("hard_failures").cloned().unwrap_or(json!([])),
        "admission_warnings": admission.get("warnings").cloned().unwrap_or(json!([])),
        "not_triggerable_reason": reason,
    }))
}

fn quality_signal_jobs(conn: &Connection) -> Result<HashMap<String, Map<String, Value>>, ApiError> {
    let mut jobs = HashMap::new();
    if !table_exists(conn, "trigger_jobs")? {
        return Ok(jobs);
    }
    for row in query_maps(
        conn,
        &format!(
            "SELECT {JOB_COLUMNS} FROM trigger_jobs WHERE trigger_type='QUALITY_SIGNAL' \
             ORDER BY created_at DESC, job_id"
        ),
        &[],
    )? {
        let scope = json_text_object(&as_str(&row, "scope_json"));
        let refs = match scope.get("representative_execution_ids") {
            Some(Value::Array(items)) => items.iter().map(value_text).collect::<Vec<_>>(),
            _ => Vec::new(),
        };
        for ref_id in refs
            .into_iter()
            .filter(|ref_id| ref_id.starts_with("quality_signal:"))
        {
            jobs.entry(ref_id).or_insert_with(|| row.clone());
        }
    }
    Ok(jobs)
}

async fn quality_signals(
    State(state): State<Arc<AppState>>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    let limit = limit_arg(&query, "limit", 100);
    let subject_type = none_if_all(&str_arg(&query, "subject_type", ""));
    let subject_id = none_if_all(&str_arg(&query, "subject_id", ""));
    let actionability = none_if_all(&str_arg(&query, "actionability", ""));
    let not_triggerable = bool_arg(&query, "not_triggerable", false);
    evidence_list(&state, move |conn| {
        quality_signal_items(
            conn,
            &subject_type,
            &subject_id,
            &actionability,
            not_triggerable,
            limit,
        )
    })
    .await
}

fn quality_signal_items(
    conn: &Connection,
    subject_type: &Option<String>,
    subject_id: &Option<String>,
    actionability: &Option<String>,
    not_triggerable: bool,
    limit: i64,
) -> Result<Vec<Value>, ApiError> {
    if !table_exists(conn, "quality_signal_index")? {
        return Ok(Vec::new());
    }
    let mut clauses: Vec<String> = Vec::new();
    let mut params: Vec<&dyn ToSql> = Vec::new();
    if let Some(value) = subject_type {
        clauses.push("subject_type=?".into());
        params.push(value);
    }
    if let Some(value) = subject_id {
        clauses.push("subject_id=?".into());
        params.push(value);
    }
    if let Some(value) = actionability {
        clauses.push("actionability=?".into());
        params.push(value);
    }
    let where_sql = if clauses.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", clauses.join(" AND "))
    };
    // ponytail: `not_triggerable` filters in memory over a 500-row page instead
    // of the Flask app's paged scan; widen to the paged loop if a store ever
    // holds more than 500 non-triggerable signals.
    let fetch = if not_triggerable { 500 } else { limit };
    let sql = format!(
        "SELECT {QUALITY_SIGNAL_COLUMNS} FROM quality_signal_index {where_sql} \
         ORDER BY COALESCE(signal_write_watermark, source_watermark, 0) DESC, \
                  updated_at DESC, signal_id LIMIT ?"
    );
    params.push(&fetch);
    let rows = query_maps(conn, &sql, &params)?;
    let jobs = quality_signal_jobs(conn)?;
    let mut items = Vec::new();
    for row in &rows {
        let item = quality_signal_row(conn, row, &jobs)?;
        if not_triggerable
            && item
                .get("not_triggerable_reason")
                .and_then(Value::as_str)
                .unwrap_or("")
                .is_empty()
        {
            continue;
        }
        items.push(item);
        if items.len() as i64 >= limit {
            break;
        }
    }
    Ok(items)
}

async fn quality_signal_jobs_route(
    State(state): State<Arc<AppState>>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    let limit = limit_arg(&query, "limit", 100);
    evidence_list(&state, move |conn| quality_signal_job_items(conn, limit)).await
}

fn quality_signal_job_items(conn: &Connection, limit: i64) -> Result<Vec<Value>, ApiError> {
    if !table_exists(conn, "trigger_jobs")? {
        return Ok(Vec::new());
    }
    let mut items = Vec::new();
    for row in query_maps(
        conn,
        &format!(
            "SELECT {JOB_COLUMNS} FROM trigger_jobs WHERE trigger_type='QUALITY_SIGNAL' \
             ORDER BY created_at DESC, job_id LIMIT ?"
        ),
        &[&limit],
    )? {
        let scope = json_text_object(&as_str(&row, "scope_json"));
        let refs: Vec<String> = match scope.get("representative_execution_ids") {
            Some(Value::Array(values)) => values.iter().map(value_text).collect(),
            _ => Vec::new(),
        };
        let signal_refs: Vec<String> = refs
            .into_iter()
            .filter(|ref_id| ref_id.starts_with("quality_signal:"))
            .collect();
        if signal_refs.is_empty() {
            items.push(quality_signal_job_only(conn, &row, "")?);
            continue;
        }
        let signal_refs_len = signal_refs.len();
        for signal_ref in signal_refs {
            let mut found = false;
            if table_exists(conn, "quality_signal_index")? {
                for signal_row in query_maps(
                    conn,
                    &format!(
                        "SELECT {QUALITY_SIGNAL_COLUMNS} FROM quality_signal_index WHERE ref_id=? LIMIT 1"
                    ),
                    &[&signal_ref],
                )? {
                    let mut single = HashMap::new();
                    single.insert(signal_ref.clone(), row.clone());
                    items.push(quality_signal_row(conn, &signal_row, &single)?);
                    found = true;
                }
            }
            if !found || signal_refs_len == 0 {
                items.push(quality_signal_job_only(conn, &row, &signal_ref)?);
            }
        }
    }
    items.truncate(limit as usize);
    Ok(items)
}

fn quality_signal_job_only(
    conn: &Connection,
    row: &Map<String, Value>,
    signal_ref: &str,
) -> Result<Value, ApiError> {
    let admission = latest_admission_for_job(conn, &as_str(row, "job_id"))?.unwrap_or(Value::Null);
    Ok(json!({
        "signal_ref": signal_ref,
        "signal_type": as_str(row, "reason"),
        "subject_type": "",
        "subject_id": "",
        "tool_key": "",
        "skill_id": "",
        "actionability": "",
        "evidence_status": "",
        "merge_key": "",
        "raw_backref_count": 0,
        "job_id": as_str(row, "job_id"),
        "job_status": as_str(row, "status"),
        "admission_status": admission.get("outcome").and_then(Value::as_str).unwrap_or(""),
        "admission_hard_failures": admission.get("hard_failures").cloned().unwrap_or(json!([])),
        "admission_warnings": admission.get("warnings").cloned().unwrap_or(json!([])),
        "not_triggerable_reason": "",
    }))
}

fn validation_payload(conn: &Connection, validation_id: &str) -> Result<Option<Value>, ApiError> {
    if !table_exists(conn, "validation_results")? {
        return Ok(None);
    }
    let rows = query_maps(
        conn,
        &format!("SELECT {VALIDATION_COLUMNS} FROM validation_results WHERE validation_id=?"),
        &[&validation_id],
    )?;
    Ok(rows.into_iter().next().map(|row| {
        json!({
            "validation_id": as_str(&row, "validation_id"),
            "authoring_id": as_str(&row, "authoring_id"),
            "decision_id": as_str(&row, "decision_id"),
            "packet_id": as_str(&row, "packet_id"),
            "outcome": as_str(&row, "outcome"),
            "deterministic_failures": json_text_list(&as_str(&row, "deterministic_failures_json")),
            "semantic_warnings": json_text_list(&as_str(&row, "semantic_warnings_json")),
            "changed_files": json_text_list(&as_str(&row, "changed_files_json")),
            "provenance_refs": json_text_list(&as_str(&row, "provenance_refs_json")),
            "checked_at": as_str(&row, "checked_at"),
            "checked_by": as_str(&row, "checked_by"),
        })
    }))
}

fn action_payload(conn: &Connection, action_id: &str) -> Result<Option<Value>, ApiError> {
    if !table_exists(conn, "evolution_actions")? {
        return Ok(None);
    }
    let rows = query_maps(
        conn,
        &format!("SELECT {ACTION_COLUMNS} FROM evolution_actions WHERE action_id=?"),
        &[&action_id],
    )?;
    let Some(row) = rows.into_iter().next() else {
        return Ok(None);
    };
    let mut payload = Map::new();
    payload.insert("action_id".into(), json!(as_str(&row, "action_id")));
    payload.insert("decision_id".into(), json!(as_str(&row, "decision_id")));
    payload.insert(
        "trigger_job_id".into(),
        json!(as_str(&row, "trigger_job_id")),
    );
    payload.insert("authoring_id".into(), json!(as_str(&row, "authoring_id")));
    payload.insert("validation_id".into(), json!(as_str(&row, "validation_id")));
    payload.insert("action_type".into(), json!(as_str(&row, "action_type")));
    payload.insert("commit_status".into(), json!(as_str(&row, "commit_status")));
    payload.insert(
        "skill_id".into(),
        as_opt_str(&row, "skill_id")
            .map(Value::String)
            .unwrap_or(Value::Null),
    );
    payload.insert(
        "parent_skill_ids".into(),
        Value::Array(json_text_list(&as_str(&row, "parent_skill_ids_json"))),
    );
    payload.insert(
        "changed_files".into(),
        Value::Array(json_text_list(&as_str(&row, "changed_files_json"))),
    );
    payload.insert(
        "evidence_refs".into(),
        Value::Array(json_text_list(&as_str(&row, "evidence_refs_json"))),
    );
    payload.insert("staging_dir".into(), json!(as_str(&row, "staging_dir")));
    payload.insert(
        "active_target_dir".into(),
        json!(as_str(&row, "active_target_dir")),
    );
    payload.insert(
        "backup_dir".into(),
        as_opt_str(&row, "backup_dir")
            .map(Value::String)
            .unwrap_or(Value::Null),
    );
    payload.insert(
        "failure_reason".into(),
        as_opt_str(&row, "failure_reason")
            .map(Value::String)
            .unwrap_or(Value::Null),
    );
    payload.insert("created_at".into(), json!(as_str(&row, "created_at")));
    payload.insert(
        "committed_at".into(),
        as_opt_str(&row, "committed_at")
            .map(Value::String)
            .unwrap_or(Value::Null),
    );

    let validation_id = as_str(&row, "validation_id");
    let validation = if validation_id.is_empty() {
        Value::Null
    } else {
        validation_payload(conn, &validation_id)?.unwrap_or(Value::Null)
    };
    payload.insert("validation".into(), validation);
    let decision_id = as_str(&row, "decision_id");
    let decision = decision_payload(conn, &decision_id)?.unwrap_or(Value::Null);
    payload.insert("decision".into(), decision);

    let mut failures = Vec::new();
    if table_exists(conn, "evolution_action_failures")? {
        for failure in query_maps(
            conn,
            &format!(
                "SELECT {ACTION_FAILURE_COLUMNS} FROM evolution_action_failures \
                 WHERE action_id=? ORDER BY created_at"
            ),
            &[&action_id],
        )? {
            let mut item = failure;
            let details = take_object(&mut item, "details_json");
            item.insert("details".into(), Value::Object(details));
            failures.push(Value::Object(item));
        }
    }
    payload.insert("failures".into(), Value::Array(failures));
    Ok(Some(Value::Object(payload)))
}

async fn evolution_action(
    State(state): State<Arc<AppState>>,
    AxPath(action_id): AxPath<String>,
) -> Result<Json<Value>, ApiError> {
    evidence_one(
        &state,
        format!("Unknown evolution action: {action_id}"),
        move |conn| action_payload(conn, &action_id),
    )
    .await
}

fn ref_value(conn: &Connection, ref_id: &str) -> Result<Option<Value>, ApiError> {
    if !table_exists(conn, "resource_refs")? {
        return Ok(None);
    }
    let rows = query_maps(
        conn,
        &format!("SELECT {REF_COLUMNS} FROM resource_refs WHERE ref_id=?"),
        &[&ref_id],
    )?;
    let Some(row) = rows.into_iter().next() else {
        return Ok(None);
    };
    let observation = query_maps(
        conn,
        "SELECT raw_backrefs_json, watermark FROM resource_ref_observations \
         WHERE ref_id=? ORDER BY watermark DESC LIMIT 1",
        &[&ref_id],
    )?
    .into_iter()
    .next();
    let raw_backrefs = observation
        .as_ref()
        .map(|obs| json_text_list(&as_str(obs, "raw_backrefs_json")))
        .unwrap_or_default();
    let last_seen = observation
        .as_ref()
        .filter(|obs| obs.get("watermark").is_some())
        .map(|obs| json!(as_i64(obs, "watermark")))
        .unwrap_or_else(|| {
            row.get("last_seen_watermark")
                .cloned()
                .unwrap_or(Value::Null)
        });
    Ok(Some(json!({
        "ref_id": as_str(&row, "ref_id"),
        "ref_type": as_str(&row, "ref_type"),
        "uri": as_opt_str(&row, "uri"),
        "session_id": as_opt_str(&row, "session_id"),
        "task_id": as_opt_str(&row, "task_id"),
        "parent_task_id": as_opt_str(&row, "parent_task_id"),
        "turn_id": as_opt_str(&row, "turn_id"),
        "agent_id": as_opt_str(&row, "agent_id"),
        "producer": as_str(&row, "producer"),
        "created_at": as_str(&row, "created_at"),
        "reliability": as_str(&row, "reliability"),
        "role": as_str(&row, "role"),
        "hash": as_opt_str(&row, "content_hash"),
        "preview": as_str(&row, "preview"),
        "metadata": Value::Object(json_text_object(&as_str(&row, "metadata_json"))),
        "raw_backrefs": raw_backrefs,
        "contains_secret": as_bool(&row, "contains_secret"),
        "first_seen_watermark": row.get("first_seen_watermark").cloned().unwrap_or(Value::Null),
        "last_seen_watermark": last_seen,
    })))
}

async fn evidence_ref(
    State(state): State<Arc<AppState>>,
    AxPath(ref_id): AxPath<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    state.legacy_path()?;
    let evidence = state.evidence.clone();
    let include_preview = bool_arg(&query, "include_preview", true);
    let body = blocking(move || {
        let payload = if evidence.is_file() {
            let conn = open_ro(&evidence)?;
            ref_value(&conn, &ref_id)?
        } else {
            None
        };
        let mut payload = payload
            .ok_or_else(|| ApiError::not_found(format!("Unknown evidence ref: {ref_id}")))?;
        // The Flask store redacts preview and metadata on ingest and folds the
        // result into `contains_secret`; rows written before that (or by another
        // writer) are scrubbed and re-flagged here as well.
        if let Value::Object(map) = &mut payload {
            let preview = map.get("preview").cloned().unwrap_or(Value::Null);
            let metadata = map.get("metadata").cloned().unwrap_or_else(|| json!({}));
            let uri = map.get("uri").cloned().unwrap_or(Value::Null);
            let flagged = map
                .get("contains_secret")
                .and_then(Value::as_bool)
                .unwrap_or(false)
                || contains_secret(&json!({
                    "preview": preview,
                    "metadata": metadata,
                    "uri": uri,
                }));
            map.insert("preview".into(), redact_metadata(&preview));
            map.insert("metadata".into(), redact_metadata(&metadata));
            map.insert("contains_secret".into(), json!(flagged));
            if !include_preview || flagged {
                map.insert("preview".into(), json!(""));
            }
        }
        Ok(payload)
    })
    .await?;
    Ok(Json(body))
}

/// `_path_from_uri`, minus percent-decoding: dashboard refs use plain paths.
fn path_from_uri(uri: &str) -> Option<PathBuf> {
    let text = uri.split('#').next()?.trim();
    if text.is_empty() {
        return None;
    }
    if let Some(rest) = text.strip_prefix("file://") {
        return Some(PathBuf::from(rest));
    }
    if text.contains("://") {
        return None;
    }
    Some(PathBuf::from(text))
}

fn allowed_read_roots(state: &AppState) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    let mut push = |path: PathBuf| {
        let resolved = if path.is_file() {
            path.parent().map(FsPath::to_path_buf).unwrap_or(path)
        } else {
            path
        };
        let resolved = std::fs::canonicalize(&resolved).unwrap_or(resolved);
        if !roots.contains(&resolved) {
            roots.push(resolved);
        }
    };
    if let Some(parent) = state.evidence.parent() {
        push(parent.to_path_buf());
    }
    if let Some(legacy) = state.legacy.as_deref().and_then(|path| path.parent()) {
        push(legacy.to_path_buf());
    }
    if let Some(raw) = env_var("EVOLUTION_ALLOWED_READ_ROOTS") {
        for item in raw.split(':').filter(|item| !item.is_empty()) {
            push(PathBuf::from(item));
        }
    }
    roots
}

async fn evidence_ref_preview(
    State(state): State<Arc<AppState>>,
    AxPath(ref_id): AxPath<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    state.legacy_path()?;
    let evidence = state.evidence.clone();
    let roots = allowed_read_roots(&state);
    let max_chars = int_arg(&query, "max_chars", 2000).clamp(0, 8000);
    let body = blocking(move || {
        if !evidence.is_file() {
            return Err(ApiError::not_found(format!(
                "Unknown evidence ref: {ref_id}"
            )));
        }
        let conn = open_ro(&evidence)?;
        let reference = ref_value(&conn, &ref_id)?
            .ok_or_else(|| ApiError::not_found(format!("Unknown evidence ref: {ref_id}")))?;
        if reference
            .get("contains_secret")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            return Err(ApiError::new(StatusCode::FORBIDDEN, "contains_secret"));
        }
        let mut source = "preview";
        let mut original_length = reference
            .get("preview")
            .and_then(Value::as_str)
            .unwrap_or("")
            .chars()
            .count();
        let mut text = reference
            .get("preview")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if let Some(path) = reference
            .get("uri")
            .and_then(Value::as_str)
            .and_then(path_from_uri)
        {
            let resolved = std::fs::canonicalize(&path).unwrap_or(path.clone());
            if !roots.iter().any(|root| resolved.starts_with(root)) {
                return Err(ApiError::new(
                    StatusCode::FORBIDDEN,
                    "outside_allowed_roots",
                ));
            }
            if !resolved.is_file() {
                return Err(ApiError::new(StatusCode::NOT_FOUND, "missing_or_not_file"));
            }
            text = std::fs::read_to_string(&resolved)
                .map_err(|err| ApiError::new(StatusCode::NOT_FOUND, err.to_string()))?;
            source = "file";
            original_length = text.chars().count();
        }
        // A readable file whose content looks secret is refused, not scrubbed,
        // like the audit reader (`PacketAuditReadError`).
        if source == "file" && text_contains_secret(&text) {
            return Err(ApiError::new(StatusCode::FORBIDDEN, "contains_secret"));
        }
        let redacted = redact_text(&text);
        let truncated = redacted.chars().count() > max_chars as usize;
        let content: String = redacted.chars().take(max_chars as usize).collect();
        let mut ref_no_preview = reference.clone();
        if let Value::Object(map) = &mut ref_no_preview {
            map.insert("preview".into(), json!(""));
            let metadata = map.get("metadata").cloned().unwrap_or_else(|| json!({}));
            map.insert("metadata".into(), redact_metadata(&metadata));
        }
        Ok(json!({
            "ref": ref_no_preview,
            "ref_id": ref_id,
            "source": source,
            "content": content,
            "max_chars": max_chars,
            "original_length": original_length,
            "truncated": truncated,
        }))
    })
    .await?;
    Ok(Json(body))
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let era = if days >= 0 { days } else { days - 146_096 } / 146_097;
    let day_of_era = days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    (if month <= 2 { year + 1 } else { year }, month, day)
}

fn utc_now_string() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let seconds = now.as_secs() as i64;
    let micros = now.subsec_micros();
    let days = seconds.div_euclid(86_400);
    let rest = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{micros:06}",
        rest / 3600,
        (rest % 3600) / 60,
        rest % 60
    )
}

// ---------------------------------------------------------------------------
// Workflows
// ---------------------------------------------------------------------------

fn dir_mtime(dir: &FsPath) -> std::time::SystemTime {
    std::fs::metadata(dir)
        .and_then(|meta| meta.modified())
        .unwrap_or(std::time::UNIX_EPOCH)
}

fn discover_workflows(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut found: BTreeMap<String, PathBuf> = BTreeMap::new();
    for root in roots {
        if !root.exists() {
            continue;
        }
        scan_workflow_tree(root, &mut found, 0, 6);
    }
    let mut dirs: Vec<PathBuf> = found.into_values().collect();
    dirs.sort_by_key(|dir| std::cmp::Reverse(dir_mtime(dir)));
    dirs
}

fn scan_workflow_tree(
    dir: &FsPath,
    found: &mut BTreeMap<String, PathBuf>,
    depth: usize,
    max_depth: usize,
) {
    if depth > max_depth {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        if path.join("metadata.json").exists() || path.join("traj.jsonl").exists() {
            let key = std::fs::canonicalize(&path)
                .map(|resolved| resolved.display().to_string())
                .unwrap_or_else(|_| path.display().to_string());
            found.entry(key).or_insert(path);
        } else {
            scan_workflow_tree(&path, found, depth + 1, max_depth);
        }
    }
}

fn workflow_id(dir: &FsPath) -> String {
    let resolved = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let mut hasher = Sha256::new();
    hasher.update(resolved.display().to_string().as_bytes());
    let digest = hex(&hasher.finalize());
    let name = dir
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    format!("{name}_{}", &digest[..8])
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

struct Session {
    metadata: Map<String, Value>,
    trajectory: Vec<Value>,
    plans: Vec<Value>,
    decisions: Vec<String>,
    statistics: Value,
    agent_actions: Vec<Value>,
    /// `conversations.jsonl`, one object per line, `_line_no` added like the
    /// Flask loader does.
    conversation: Vec<Value>,
}

fn read_json_object(path: &FsPath) -> Map<String, Value> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default()
}

fn read_jsonl(path: &FsPath) -> Vec<Value> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                return None;
            }
            serde_json::from_str::<Value>(trimmed).ok()
        })
        .collect()
}

fn load_session(dir: &FsPath) -> Session {
    let traj_path = dir.join("traj.jsonl");
    let trajectory = read_jsonl(&traj_path);
    let statistics = if traj_path.exists() {
        trajectory_statistics(&trajectory)
    } else {
        Value::Object(Map::new())
    };
    let mut plans = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir.join("plans")) {
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                name.starts_with("plan_") && name.ends_with(".json")
            })
            .collect();
        files.sort();
        for file in files {
            if let Ok(text) = std::fs::read_to_string(&file)
                && let Ok(value) = serde_json::from_str::<Value>(&text)
            {
                plans.push(value);
            }
        }
    }
    let decisions = std::fs::read_to_string(dir.join("decisions.log"))
        .map(|text| text.lines().map(str::to_string).collect())
        .unwrap_or_default();
    Session {
        statistics,
        metadata: read_json_object(&dir.join("metadata.json")),
        trajectory,
        plans,
        decisions,
        agent_actions: read_jsonl(&dir.join("agent_actions.jsonl")),
        conversation: read_conversation(&dir.join("conversations.jsonl")),
    }
}

/// `_load_conversation_records`: dicts only, each tagged with its 1-based line.
fn read_conversation(path: &FsPath) -> Vec<Value> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .enumerate()
        .filter_map(|(index, line)| {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                return None;
            }
            let mut value: Value = serde_json::from_str(trimmed).ok()?;
            value
                .as_object_mut()?
                .insert("_line_no".into(), json!(index + 1));
            Some(value)
        })
        .collect()
}

fn trajectory_statistics(trajectory: &[Value]) -> Value {
    if trajectory.is_empty() {
        return json!({"total_steps": 0, "success_rate": 0.0, "backends": {}, "action_types": {}});
    }
    let mut success_count = 0i64;
    let mut backends = Map::new();
    let mut tools = Map::new();
    for step in trajectory {
        if step
            .get("result")
            .and_then(|result| result.get("status"))
            .and_then(Value::as_str)
            == Some("success")
        {
            success_count += 1;
        }
        let backend = step
            .get("backend")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string();
        bump(&mut backends, &backend);
        let tool = step
            .get("tool")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string();
        bump(&mut tools, &tool);
    }
    json!({
        "total_steps": trajectory.len(),
        "success_count": success_count,
        "success_rate": success_count as f64 / trajectory.len() as f64,
        "backends": backends,
        "tools": tools,
    })
}

fn bump(counter: &mut Map<String, Value>, key: &str) {
    let next = counter.get(key).and_then(Value::as_i64).unwrap_or(0) + 1;
    counter.insert(key.to_string(), json!(next));
}

fn project_label(path: &FsPath, project_root: &FsPath) -> String {
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let root = std::fs::canonicalize(project_root).unwrap_or_else(|_| project_root.to_path_buf());
    match resolved.strip_prefix(&root) {
        Ok(relative) => relative
            .components()
            .map(|part| part.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/"),
        Err(_) => path.display().to_string(),
    }
}

fn workflow_source_root(dir: &FsPath, roots: &[PathBuf]) -> Option<PathBuf> {
    let resolved = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    roots
        .iter()
        .find(|root| {
            let root_resolved = std::fs::canonicalize(root).unwrap_or_else(|_| (*root).clone());
            resolved == root_resolved || resolved.starts_with(&root_resolved)
        })
        .cloned()
}

fn workflow_log_folder(dir: &FsPath, root: Option<&FsPath>) -> PathBuf {
    let Some(root) = root else {
        return dir.to_path_buf();
    };
    let resolved = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let root_resolved = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let Ok(relative) = resolved.strip_prefix(&root_resolved) else {
        return dir.to_path_buf();
    };
    let parts: Vec<_> = relative.iter().collect();
    if parts.len() <= 1 {
        return root.to_path_buf();
    }
    root.join(parts[0])
}

fn metadata_instruction(metadata: &Map<String, Value>) -> String {
    if let Some(value) = metadata.get("instruction") {
        let text = value_text(value);
        if !text.is_empty() {
            return text;
        }
    }
    if let Some(text) = metadata
        .get("retrieved_tools")
        .and_then(|tools| tools.get("instruction"))
        .map(value_text)
        .filter(|text| !text.is_empty())
    {
        return text;
    }
    metadata
        .get("skill_selection")
        .and_then(|selection| selection.get("task"))
        .map(value_text)
        .unwrap_or_default()
}

fn extract_task_prompt(instruction: &str) -> String {
    let text = instruction.trim();
    if text.is_empty() {
        return String::new();
    }
    let mut offset = 0usize;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if trimmed
            .get(..5)
            .is_some_and(|head| head.eq_ignore_ascii_case("task:"))
        {
            let start = offset + (line.len() - trimmed.len()) + 5;
            let task = text.get(start..).unwrap_or("").trim();
            if !task.is_empty() {
                return task.to_string();
            }
        }
        offset += line.len();
    }
    if let Some(index) = text.to_lowercase().find("task:") {
        let task = text.get(index + 5..).unwrap_or("").trim();
        if !task.is_empty() {
            return task.to_string();
        }
    }
    text.to_string()
}

fn is_recording_task_id(value: &str) -> bool {
    let Some(rest) = value.strip_prefix("task_") else {
        return false;
    };
    let (hex, suffix) = match rest.split_once('_') {
        Some((head, tail)) => (head, Some(tail)),
        None => (rest, None),
    };
    if hex.len() < 8 || !hex.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return false;
    }
    match suffix {
        None => true,
        Some(tail) => {
            let bytes = tail.as_bytes();
            tail.is_ascii()
                && bytes.len() == 15
                && bytes[8] == b'_'
                && tail[..8].chars().all(|ch| ch.is_ascii_digit())
                && tail[9..].chars().all(|ch| ch.is_ascii_digit())
        }
    }
}

struct TaskIdentity {
    task_id: String,
    task_name: String,
    instruction: String,
    full_instruction: String,
    recording_task_id: String,
    benchmark_task_id: Option<String>,
    benchmark_task_run_id: Option<String>,
    benchmark_run_name: Option<String>,
    instruction_source: &'static str,
}

fn terminal_bench_parts(
    dir: &FsPath,
    project_root: &FsPath,
) -> (Option<String>, Option<String>, Option<String>) {
    let root = project_root
        .join("benchmarks")
        .join("terminal_bench")
        .join("runs");
    let resolved_dir = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let resolved_root = std::fs::canonicalize(&root).unwrap_or(root);
    let Ok(relative) = resolved_dir.strip_prefix(&resolved_root) else {
        return (None, None, None);
    };
    let parts: Vec<String> = relative
        .iter()
        .map(|part| part.to_string_lossy().into_owned())
        .collect();
    if parts.len() < 4 {
        return (parts.first().cloned(), None, None);
    }
    let task_run_id = parts[1].clone();
    let task_slug = task_run_id
        .split_once("__")
        .map(|(slug, _)| slug.to_string())
        .unwrap_or_else(|| task_run_id.clone());
    (Some(parts[0].clone()), Some(task_run_id), Some(task_slug))
}

fn task_identity(
    dir: &FsPath,
    metadata: &Map<String, Value>,
    project_root: &FsPath,
) -> TaskIdentity {
    let raw_task_name = as_str(metadata, "task_name");
    let recording_task_id = [as_str(metadata, "task_id"), raw_task_name.clone()]
        .into_iter()
        .find(|value| !value.is_empty())
        .unwrap_or_else(|| {
            dir.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        });
    let full_instruction = metadata_instruction(metadata);
    let task_prompt = extract_task_prompt(&full_instruction);
    let (benchmark_run_name, benchmark_task_run_id, benchmark_task_id) =
        terminal_bench_parts(dir, project_root);

    let task_name = if let Some(slug) = &benchmark_task_id {
        slug.clone()
    } else if !raw_task_name.is_empty() && !is_recording_task_id(&raw_task_name) {
        raw_task_name.clone()
    } else if !task_prompt.is_empty() {
        compact_text_str(&task_prompt, 96)
    } else {
        recording_task_id.clone()
    };
    let instruction = if task_prompt.is_empty() {
        full_instruction.clone()
    } else {
        task_prompt
    };
    TaskIdentity {
        task_id: recording_task_id.clone(),
        task_name,
        instruction_source: if instruction != full_instruction {
            "metadata.instruction.task_block"
        } else {
            "metadata.instruction"
        },
        instruction,
        full_instruction,
        recording_task_id,
        benchmark_task_id,
        benchmark_task_run_id,
        benchmark_run_name,
    }
}

fn summary_value(
    dir: &FsPath,
    roots: &[PathBuf],
    project_root: &FsPath,
    session: &Session,
) -> Value {
    let metadata = &session.metadata;
    let statistics = &session.statistics;
    let screenshots = dir.join("screenshots");
    let screenshot_count = std::fs::read_dir(&screenshots)
        .map(|entries| {
            entries
                .flatten()
                .filter(|entry| entry.path().extension() == Some(OsStr::new("png")))
                .count()
        })
        .unwrap_or(0);
    let video = ["screen_recording.mp4", "recording.mp4"]
        .iter()
        .find(|name| dir.join(name).exists())
        .map(|name| name.to_string());
    let id = workflow_id(dir);
    let video_url = video.map(|name| format!("/api/v1/workflows/{id}/artifacts/{name}"));

    let root = workflow_source_root(dir, roots);
    let folder = workflow_log_folder(dir, root.as_deref());
    let identity = task_identity(dir, metadata, project_root);

    let outcome = metadata
        .get("execution_outcome")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut start_time = as_str(metadata, "start_time");
    if start_time.is_empty() {
        start_time = String::new();
    }
    let mut end_time = as_str(metadata, "end_time");
    if end_time.is_empty()
        && let Some(last) = session.trajectory.last()
    {
        end_time = last.get("timestamp").map(value_text).unwrap_or_default();
    }
    let mut execution_time = outcome
        .get("execution_time")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    if execution_time == 0.0
        && !start_time.is_empty()
        && !end_time.is_empty()
        && let (Some(start), Some(end)) = (ts_micros(&start_time), ts_micros(&end_time))
    {
        execution_time = round_to((end - start) as f64 / 1_000_000.0, 2);
    }
    let total_steps = statistics
        .get("total_steps")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let success_count = statistics
        .get("success_count")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let mut status = outcome.get("status").map(value_text).unwrap_or_default();
    if status.is_empty() {
        status = if total_steps > 0 && success_count >= total_steps {
            "success".into()
        } else if total_steps > 0 && success_count > 0 {
            "partial".into()
        } else if total_steps > 0 {
            "error".into()
        } else if !session.trajectory.is_empty() {
            "completed".into()
        } else {
            "unknown".into()
        };
    }
    let iterations = outcome
        .get("iterations")
        .and_then(Value::as_i64)
        .filter(|value| *value != 0)
        .unwrap_or(session.trajectory.len() as i64);
    let recorded_status = outcome
        .get("status")
        .map(value_text)
        .filter(|status| !status.is_empty())
        .map(Value::String)
        .unwrap_or(Value::Null);
    let statistics_measured = total_steps > 0;
    let step_statistics = if statistics_measured {
        let rate = statistics
            .get("success_rate")
            .and_then(Value::as_f64)
            .unwrap_or_else(|| ratio(success_count, total_steps));
        json!({
            "available": true,
            "total_steps": total_steps,
            "success_count": success_count,
            "success_rate": rate,
        })
    } else {
        json!({
            "available": false,
            "total_steps": 0,
            "success_count": 0,
            "success_rate": Value::Null,
        })
    };

    json!({
        "id": id,
        "path": dir.display().to_string(),
        "log_root": root.as_ref().map(|path| path.display().to_string()),
        "log_root_label": root.as_ref().map(|path| project_label(path, project_root)),
        "log_folder": folder.display().to_string(),
        "log_folder_label": project_label(&folder, project_root),
        "log_relative_path": project_label(dir, project_root),
        "task_id": identity.task_id,
        "task_name": identity.task_name,
        "recording_task_id": identity.recording_task_id,
        "benchmark_task_id": identity.benchmark_task_id,
        "benchmark_task_run_id": identity.benchmark_task_run_id,
        "benchmark_run_name": identity.benchmark_run_name,
        "instruction_source": identity.instruction_source,
        "instruction": identity.instruction,
        "status": status,
        "recorded_status": recorded_status,
        "statistics_measured": statistics_measured,
        "step_statistics": step_statistics,
        "iterations": iterations,
        "execution_time": execution_time,
        "start_time": if start_time.is_empty() { Value::Null } else { json!(start_time) },
        "end_time": if end_time.is_empty() { Value::Null } else { json!(end_time) },
        "total_steps": total_steps,
        "success_count": success_count,
        // A recording without a trajectory has no step statistics; the rate
        // `recording::finish` wrote is the run's own outcome.
        "success_rate": statistics
            .get("success_rate")
            .or_else(|| metadata.get("success_rate"))
            .cloned()
            .unwrap_or(json!(0.0)),
        "backend_counts": statistics.get("backends").cloned().unwrap_or(json!({})),
        "tool_counts": statistics.get("tools").cloned().unwrap_or(json!({})),
        "agent_action_count": session.agent_actions.len(),
        "has_video": video_url.is_some(),
        "video_url": video_url,
        "screenshot_count": screenshot_count,
        "selected_skills": metadata
            .get("skill_selection")
            .and_then(|selection| selection.get("selected"))
            .cloned()
            .unwrap_or(json!([])),
    })
}

fn compact_text_str(text: &str, max_chars: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() > max_chars {
        let mut out: String = collapsed
            .chars()
            .take(max_chars.saturating_sub(1))
            .collect();
        out = out.trim_end().to_string();
        out.push_str("...");
        out
    } else {
        collapsed
    }
}

fn compact_text(value: &Value, max_chars: usize) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => compact_text_str(text, max_chars),
        other => compact_text_str(&other.to_string(), max_chars),
    }
}

fn compact_json(value: &Value, max_chars: usize) -> String {
    compact_text_str(&serde_json::to_string(value).unwrap_or_default(), max_chars)
}

fn trace_item(label: &str, value: &Value) -> Value {
    let kind = match value {
        Value::Object(_) | Value::Array(_) => "json",
        Value::Null | Value::Number(_) | Value::Bool(_) => "scalar",
        Value::String(_) => "text",
    };
    json!({
        "label": label,
        "kind": kind,
        "preview": compact_text(value, 520),
        "value": value,
    })
}

#[derive(Default)]
struct TraceEvent {
    timestamp: String,
    iteration: Option<i64>,
    harness: String,
    source: String,
    title: String,
    summary: String,
    based_on: Vec<String>,
    decision: String,
    impact: String,
    status: Option<String>,
    agent_name: Option<String>,
    tool_name: Option<String>,
    backend: Option<String>,
    inputs: Vec<Value>,
    outputs: Vec<Value>,
    metadata: Map<String, Value>,
    raw: Value,
}

fn push_event(events: &mut Vec<Value>, event: TraceEvent) {
    let sequence = events.len() + 1;
    let based_on: Vec<String> = event
        .based_on
        .iter()
        .map(|item| compact_text_str(item, 220))
        .filter(|item| !item.is_empty())
        .collect();
    events.push(json!({
        "event_id": format!("trace-{sequence:04}"),
        "sequence": sequence,
        "timestamp": event.timestamp,
        "iteration": event.iteration,
        "harness": event.harness,
        "source": event.source,
        "title": event.title,
        "summary": compact_text_str(&event.summary, 520),
        "based_on": based_on,
        "decision": compact_text_str(&event.decision, 520),
        "impact": compact_text_str(&event.impact, 520),
        "status": event.status,
        "agent_name": event.agent_name,
        "tool_name": event.tool_name,
        "backend": event.backend,
        "inputs": event.inputs,
        "outputs": event.outputs,
        "metadata": Value::Object(event.metadata),
        "raw": event.raw,
    }));
}

fn build_artifacts(dir: &FsPath, workflow_id: &str, metadata: &Map<String, Value>) -> Value {
    let mut screenshots = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir.join("screenshots")) {
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension() == Some(OsStr::new("png")))
            .collect();
        files.sort();
        for file in files {
            let name = file
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            let url = format!("/api/v1/workflows/{workflow_id}/artifacts/screenshots/{name}");
            screenshots
                .push(json!({"name": name, "path": format!("screenshots/{name}"), "url": url}));
        }
    }
    let init_screenshot = metadata.get("init_screenshot").and_then(Value::as_str);
    let init_url =
        init_screenshot.map(|path| format!("/api/v1/workflows/{workflow_id}/artifacts/{path}"));
    let video_url = ["screen_recording.mp4", "recording.mp4"]
        .iter()
        .find(|name| dir.join(name).exists())
        .map(|name| format!("/api/v1/workflows/{workflow_id}/artifacts/{name}"));
    json!({
        "init_screenshot_url": init_url,
        "screenshots": screenshots,
        "video_url": video_url,
    })
}

fn build_timeline(actions: &[Value], trajectory: &[Value]) -> Vec<Value> {
    let mut events = Vec::new();
    for action in actions {
        events.push(json!({
            "timestamp": action.get("timestamp").cloned().unwrap_or(json!("")),
            "type": "agent_action",
            "step": action.get("step").cloned().unwrap_or(Value::Null),
            "label": action.get("action_type").cloned().unwrap_or(json!("agent_action")),
            "agent_name": action.get("agent_name").cloned().unwrap_or(json!("")),
            "agent_type": action.get("agent_type").cloned().unwrap_or(json!("")),
            "details": action,
        }));
    }
    for step in trajectory {
        events.push(json!({
            "timestamp": step.get("timestamp").cloned().unwrap_or(json!("")),
            "type": "tool_execution",
            "step": step.get("step").cloned().unwrap_or(Value::Null),
            "label": step.get("tool").cloned().unwrap_or(json!("tool_execution")),
            "backend": step.get("backend").cloned().unwrap_or(json!("")),
            "status": step
                .get("result")
                .and_then(|result| result.get("status"))
                .cloned()
                .unwrap_or(json!("unknown")),
            "details": step,
        }));
    }
    events.sort_by(|a, b| {
        let left = (
            a.get("timestamp").map(value_text).unwrap_or_default(),
            a.get("step").and_then(Value::as_i64).unwrap_or(0),
        );
        let right = (
            b.get("timestamp").map(value_text).unwrap_or_default(),
            b.get("step").and_then(Value::as_i64).unwrap_or(0),
        );
        left.cmp(&right)
    });
    events
}

fn tool_execution_event(
    step: &Value,
    timestamp: &str,
    iteration: Option<i64>,
    based_on_extra: &[String],
) -> TraceEvent {
    let result = step
        .get("result")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let status = result
        .get("status")
        .map(value_text)
        .unwrap_or_else(|| "unknown".into());
    let command = [step.get("command"), step.get("tool")]
        .into_iter()
        .flatten()
        .map(value_text)
        .find(|text| !text.is_empty())
        .unwrap_or_else(|| "tool".into());
    let tool_name = step
        .get("tool")
        .map(value_text)
        .unwrap_or_else(|| "tool".into());
    let evidence = result
        .get("evidence")
        .filter(|value| value.is_object())
        .cloned()
        .unwrap_or(json!({}));
    let output = ["stderr", "output", "stdout", "content"]
        .iter()
        .find_map(|key| result.get(*key).map(value_text))
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| command.clone());
    let mut based_on = vec![
        format!(
            "backend: {}",
            step.get("backend")
                .map(value_text)
                .unwrap_or_else(|| "unknown".into())
        ),
        format!("command: {}", compact_text_str(&command, 220)),
        compact_json(step.get("parameters").unwrap_or(&json!({})), 220),
    ];
    if !evidence.is_null()
        && evidence
            .as_object()
            .map(|map| !map.is_empty())
            .unwrap_or(false)
    {
        based_on.push(compact_json(&evidence, 220));
    }
    based_on.extend(based_on_extra.iter().cloned());
    TraceEvent {
        timestamp: if timestamp.is_empty() {
            step.get("timestamp").map(value_text).unwrap_or_default()
        } else {
            timestamp.to_string()
        },
        iteration,
        harness: "tool_execution".into(),
        source: "traj.jsonl".into(),
        title: format!("Executed {tool_name}"),
        summary: compact_text_str(&output, 520),
        based_on,
        decision: format!(
            "Ran {tool_name} through the {} harness.",
            step.get("backend")
                .map(value_text)
                .unwrap_or_else(|| "unknown".into())
        ),
        impact: format!(
            "Result status: {status}. {}",
            if step.get("screenshot_url").is_some_and(|url| !url.is_null()) {
                "A screenshot was captured."
            } else {
                "The result was recorded for later model context or audit."
            }
        ),
        status: Some(status),
        tool_name: Some(tool_name),
        backend: step
            .get("backend")
            .map(value_text)
            .filter(|text| !text.is_empty()),
        agent_name: step
            .get("agent_name")
            .map(value_text)
            .filter(|text| !text.is_empty()),
        inputs: vec![
            trace_item("Command", &json!(command)),
            trace_item("Parameters", step.get("parameters").unwrap_or(&json!({}))),
            trace_item(
                "Backend",
                &step.get("backend").cloned().unwrap_or(json!("unknown")),
            ),
        ],
        outputs: vec![
            trace_item(
                "Status",
                &result.get("status").cloned().unwrap_or(json!("unknown")),
            ),
            trace_item("Stdout", result.get("stdout").unwrap_or(&json!(""))),
            trace_item("Stderr", result.get("stderr").unwrap_or(&json!(""))),
            trace_item(
                "Output",
                result
                    .get("output")
                    .or_else(|| result.get("content"))
                    .unwrap_or(&json!("")),
            ),
            trace_item("Evidence", &evidence),
        ],
        metadata: {
            let mut map = Map::new();
            map.insert(
                "step".into(),
                step.get("step").cloned().unwrap_or(Value::Null),
            );
            map.insert(
                "server".into(),
                step.get("server").cloned().unwrap_or(Value::Null),
            );
            map.insert(
                "screenshot_url".into(),
                step.get("screenshot_url").cloned().unwrap_or(Value::Null),
            );
            map.insert("evidence".into(), evidence);
            map
        },
        raw: step.clone(),
    }
}

// ---------------------------------------------------------------------------
// Conversation-derived trace events (`conversations.jsonl`), ported from the
// Flask app's `_build_workflow_trace` record loop.
// ---------------------------------------------------------------------------

/// `_trace_value_key`: whitespace-collapsed, lowercased text of a value.
fn trace_value_key(value: &Value) -> String {
    let text = match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        other => serde_json::to_string(other).unwrap_or_default(),
    };
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// `_trace_text_overlaps`: same text, or a common 160-character prefix.
fn trace_text_overlaps(left: &Value, right: &Value, min_chars: usize) -> bool {
    let left = trace_value_key(left);
    let right = trace_value_key(right);
    if left.is_empty() || right.is_empty() {
        return false;
    }
    if left == right {
        return true;
    }
    if left.chars().count().min(right.chars().count()) < min_chars {
        return false;
    }
    let head = |text: &str| text.chars().take(min_chars).collect::<String>();
    left.starts_with(&head(&right)) || right.starts_with(&head(&left))
}

fn message_harness(message: &Value) -> &'static str {
    let Some(map) = message.as_object() else {
        return "state";
    };
    let role = as_str(map, "role").to_lowercase();
    let meta = map.get("_meta").and_then(Value::as_object);
    let meta_type = meta
        .map(|meta| as_str(meta, "type").to_lowercase())
        .unwrap_or_default();
    let attachment_type = meta
        .and_then(|meta| meta.get("attachment"))
        .and_then(Value::as_object)
        .map(|attachment| as_str(attachment, "type").to_lowercase())
        .unwrap_or_default();
    let name = as_str(map, "name").to_lowercase();
    let haystack = format!("{role} {meta_type} {attachment_type} {name}");
    if haystack.contains("memory") {
        return "memory";
    }
    if haystack.contains("skill") {
        return "skill";
    }
    match role.as_str() {
        "system" => "system",
        "assistant" => "model",
        "tool" => "tool_result",
        "user" => "input",
        _ => "state",
    }
}

fn message_meta(message: &Value) -> Value {
    message
        .get("_meta")
        .filter(|meta| meta.is_object())
        .cloned()
        .unwrap_or(json!({}))
}

/// `_meta_label`: `meta: <type>, attachment: <type>`, empty when neither.
fn meta_label(message: &Value) -> String {
    let meta = message_meta(message);
    let mut labels = Vec::new();
    if let Some(kind) = meta.get("type").map(value_text).filter(|t| !t.is_empty()) {
        labels.push(format!("meta: {kind}"));
    }
    if let Some(kind) = meta
        .get("attachment")
        .and_then(Value::as_object)
        .map(|attachment| as_str(attachment, "type"))
        .filter(|t| !t.is_empty())
    {
        labels.push(format!("attachment: {kind}"));
    }
    labels.join(", ")
}

fn content_block_text(item: &Value) -> String {
    let Some(map) = item.as_object() else {
        return match item {
            Value::String(text) => text.clone(),
            other => compact_json(other, 260),
        };
    };
    match as_str(map, "type").as_str() {
        "text" => as_str(map, "text"),
        "tool_result" => match map.get("content") {
            Some(Value::Array(items)) => items
                .iter()
                .map(content_block_text)
                .collect::<Vec<_>>()
                .join("\n"),
            other => other.map(value_text).unwrap_or_default(),
        },
        kind @ ("image" | "image_url" | "document") => {
            let source = map.get("source").or_else(|| map.get("image_url"));
            match source
                .and_then(Value::as_object)
                .and_then(|source| source.get("path"))
                .map(value_text)
                .filter(|path| !path.is_empty())
            {
                Some(path) => format!("[{kind}: {path}]"),
                None => format!("[{kind}]"),
            }
        }
        _ => compact_json(item, 260),
    }
}

/// `_message_text`: the content as text, blocks joined by newlines.
fn message_text(message: &Value) -> String {
    let content = match message {
        Value::Object(map) => map.get("content").cloned().unwrap_or(Value::Null),
        other => other.clone(),
    };
    match &content {
        Value::String(text) => text.clone(),
        Value::Array(items) => items
            .iter()
            .map(content_block_text)
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        other => compact_json(other, 500),
    }
}

fn tool_schema_label(item: &Value) -> String {
    let Some(map) = item.as_object() else {
        return value_text(item);
    };
    let name = map
        .get("name")
        .map(value_text)
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "tool".into());
    match map.get("backend").map(value_text).filter(|b| !b.is_empty()) {
        Some(backend) => format!("{name}@{backend}"),
        None => name,
    }
}

fn tool_call_name(tool_call: &Value) -> String {
    let function = tool_call.get("function").and_then(Value::as_object);
    function
        .and_then(|function| function.get("name"))
        .or_else(|| tool_call.get("name"))
        .map(value_text)
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "tool".into())
}

fn tool_call_id(tool_call: &Value) -> String {
    ["id", "tool_call_id", "tool_use_id"]
        .iter()
        .find_map(|key| tool_call.get(*key))
        .map(value_text)
        .unwrap_or_default()
}

fn tool_call_arguments(tool_call: &Value) -> Value {
    let function = tool_call.get("function").and_then(Value::as_object);
    let raw = function
        .and_then(|function| function.get("arguments"))
        .or_else(|| tool_call.get("arguments"))
        .or_else(|| tool_call.get("input"))
        .cloned()
        .unwrap_or(json!({}));
    match raw {
        Value::String(text) => match serde_json::from_str::<Value>(&text) {
            Ok(parsed) => parsed,
            Err(_) => json!({"raw": text}),
        },
        Value::Null => json!({}),
        other => other,
    }
}

fn tool_result_metadata(message: &Value) -> Value {
    message_meta(message)
        .get("tool_result_metadata")
        .filter(|meta| meta.is_object())
        .cloned()
        .unwrap_or(json!({}))
}

/// Python truthiness of a JSON value.
fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(number)) => number.as_f64().map(|n| n != 0.0).unwrap_or(false),
        Some(Value::String(text)) => !text.is_empty(),
        Some(Value::Array(items)) => !items.is_empty(),
        Some(Value::Object(map)) => !map.is_empty(),
    }
}

fn safe_int(value: Option<&Value>) -> Option<i64> {
    match value? {
        Value::Number(number) => number.as_i64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

fn iteration_decision(metadata: &Map<String, Value>) -> String {
    let count = metadata.get("tool_calls_count");
    if truthy(count) {
        return format!(
            "The model chose to request {} tool call(s).",
            count.map(value_text).unwrap_or_default()
        );
    }
    if metadata.get("has_tool_calls").and_then(Value::as_bool) == Some(false) {
        return "The model did not request tool execution in this iteration.".into();
    }
    "Recorded iteration metadata.".into()
}

fn human_title(value: &str) -> String {
    let normalized = value.replace(['_', '-'], " ");
    let normalized = normalized.trim();
    if normalized.is_empty() {
        return "State".into();
    }
    normalized
        .split(' ')
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => {
                    first.to_uppercase().collect::<String>() + &chars.as_str().to_lowercase()
                }
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// `iteration or '?'` for titles.
fn iteration_label(iteration: Option<i64>) -> String {
    iteration
        .filter(|value| *value != 0)
        .map(|value| value.to_string())
        .unwrap_or_else(|| "?".into())
}

fn agent_label(name: &str) -> Option<String> {
    Some(name.to_string()).filter(|name| !name.is_empty())
}

fn status_label(status: &str) -> Option<String> {
    Some(status.to_string()).filter(|status| !status.is_empty())
}

/// `_add_tool_execution_event`, including the step bookkeeping the caller does.
fn push_tool_execution(
    events: &mut Vec<Value>,
    emitted: &mut std::collections::HashSet<i64>,
    step: &Value,
    timestamp: &str,
    iteration: Option<i64>,
    based_on_extra: &[String],
) {
    if let Some(number) = safe_int(step.get("step")) {
        emitted.insert(number);
    }
    push_event(
        events,
        tool_execution_event(step, timestamp, iteration, based_on_extra),
    );
}

fn conversation_events(
    events: &mut Vec<Value>,
    conversation: &[Value],
    trajectory: &[Value],
    start_time: &str,
    full_instruction: &str,
) -> std::collections::HashSet<i64> {
    let instruction = Value::String(full_instruction.to_string());
    let mut by_call_id: HashMap<String, Vec<&Value>> = HashMap::new();
    for step in trajectory {
        if let Some(call_id) = step
            .get("result")
            .and_then(Value::as_object)
            .and_then(|result| result.get("evidence"))
            .and_then(Value::as_object)
            .and_then(|evidence| evidence.get("tool_call_id"))
            .map(value_text)
            .filter(|id| !id.is_empty())
        {
            by_call_id.entry(call_id).or_default().push(step);
        }
    }
    let mut emitted: std::collections::HashSet<i64> = std::collections::HashSet::new();

    for record in conversation {
        let Some(record_map) = record.as_object() else {
            continue;
        };
        let labels = RecordLabels::of(record_map, start_time);
        if labels.record_type == "setup" {
            push_setup_events(events, record_map, record, &labels, &instruction);
            continue;
        }
        if labels.record_type != "iteration" {
            push_state_event(events, record, &labels);
            continue;
        }
        push_iteration_events(
            events,
            record_map,
            record,
            &labels,
            &by_call_id,
            &mut emitted,
        );
    }
    emitted
}

/// The per-record fields every conversation-record handler needs, normalised once.
struct RecordLabels {
    record_type: String,
    timestamp: String,
    agent_name: String,
    line: Value,
}

impl RecordLabels {
    fn of(record_map: &Map<String, Value>, start_time: &str) -> Self {
        Self {
            record_type: record_map
                .get("type")
                .map(value_text)
                .filter(|text| !text.is_empty())
                .unwrap_or_else(|| "record".into()),
            timestamp: record_map
                .get("timestamp")
                .map(value_text)
                .filter(|text| !text.is_empty())
                .unwrap_or_else(|| start_time.to_string()),
            agent_name: as_str(record_map, "agent_name"),
            line: record_map.get("_line_no").cloned().unwrap_or(Value::Null),
        }
    }
}

fn push_setup_events(
    events: &mut Vec<Value>,
    record_map: &Map<String, Value>,
    record: &Value,
    labels: &RecordLabels,
    instruction: &Value,
) {
    let RecordLabels {
        agent_name,
        timestamp,
        line,
        ..
    } = labels;
    let messages: Vec<Value> = record_map
        .get("messages")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let tools: Vec<Value> = record_map
        .get("tools")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let prompt_roles: Vec<String> = messages
        .iter()
        .map(|message| {
            message
                .get("role")
                .map(value_text)
                .filter(|role| !role.is_empty())
                .unwrap_or_else(|| "message".into())
        })
        .collect();
    push_event(
        events,
        TraceEvent {
            harness: "input".into(),
            source: "conversations.jsonl".into(),
            title: format!(
                "{} prompt setup",
                if agent_name.is_empty() {
                    "Agent".to_string()
                } else {
                    agent_name.clone()
                }
            ),
            summary: format!(
                "{} prompt message(s), {} tool schema(s).",
                messages.len(),
                tools.len()
            ),
            timestamp: timestamp.clone(),
            agent_name: agent_label(agent_name),
            based_on: vec![
                "system prompts".into(),
                "user instruction".into(),
                "available tool schemas".into(),
            ],
            decision: "Constructed the initial model-call context.".into(),
            impact: "This is the base context the first model decision is conditioned on.".into(),
            inputs: vec![
                trace_item("Prompt message roles", &json!(prompt_roles)),
                trace_item("Tool schema count", &json!(tools.len())),
            ],
            outputs: vec![trace_item(
                "Prompt context",
                &json!({"messages": messages.len(), "tools": tools.len()}),
            )],
            metadata: {
                let mut map = Map::new();
                map.insert("line".into(), line.clone());
                map.insert("message_count".into(), json!(messages.len()));
                map.insert("tool_count".into(), json!(tools.len()));
                map
            },
            raw: record.clone(),
            ..TraceEvent::default()
        },
    );

    for (index, message) in messages.iter().enumerate() {
        let role = message
            .get("role")
            .map(value_text)
            .filter(|role| !role.is_empty())
            .unwrap_or_else(|| "message".into());
        let text = message_text(message);
        if role == "user" && trace_text_overlaps(&json!(text), instruction, 160) {
            continue;
        }
        push_event(events, TraceEvent {
            harness: message_harness(message).into(),
            source: "conversation.setup.messages".into(),
            title: format!("Setup {role} message"),
            summary: text.clone(),
            timestamp: timestamp.clone(),
            agent_name: agent_label(agent_name),
            based_on: vec![format!("setup message #{}", index + 1), meta_label(message)],
            decision: "Included this context in the model prompt.".into(),
            impact: "Influences the first model response and any later reconstructed conversation context.".into(),
            inputs: vec![
                trace_item("Role", &json!(role)),
                trace_item("Message metadata", &message_meta(message)),
            ],
            outputs: vec![trace_item("Prompt contribution", &json!(text))],
            metadata: {
                let mut map = Map::new();
                map.insert("line".into(), line.clone());
                map.insert("message_index".into(), json!(index + 1));
                map.insert("role".into(), json!(role));
                map
            },
            raw: message.clone(),
            ..TraceEvent::default()
        });
    }

    if !tools.is_empty() {
        let labels: Vec<String> = tools.iter().map(tool_schema_label).collect();
        push_event(
            events,
            TraceEvent {
                harness: "capability".into(),
                source: "conversation.setup.tools".into(),
                title: "Tool schema exposed to model".into(),
                summary: labels
                    .iter()
                    .take(32)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", "),
                timestamp: timestamp.clone(),
                agent_name: agent_label(agent_name),
                based_on: vec![format!("{} recorded schema(s)", tools.len())],
                decision: "Exposed callable tool schemas to the model.".into(),
                impact: "Tool-call decisions can only reference tools present in this schema set."
                    .into(),
                inputs: vec![trace_item("Schema count", &json!(tools.len()))],
                outputs: vec![trace_item("Callable tool names", &json!(labels))],
                metadata: {
                    let mut map = Map::new();
                    map.insert("line".into(), line.clone());
                    map.insert("tool_count".into(), json!(tools.len()));
                    map
                },
                raw: json!({"tools": tools}),
                ..TraceEvent::default()
            },
        );
    }
}

fn push_state_event(events: &mut Vec<Value>, record: &Value, labels: &RecordLabels) {
    let RecordLabels {
        record_type,
        timestamp,
        agent_name,
        line,
    } = labels;
    push_event(
        events,
        TraceEvent {
            harness: "state".into(),
            source: "conversations.jsonl".into(),
            title: format!("Conversation {record_type}"),
            summary: compact_json(record, 420),
            timestamp: timestamp.clone(),
            agent_name: agent_label(agent_name),
            decision: "Recorded conversation-side state.".into(),
            impact: "This state may affect replay and trace reconstruction.".into(),
            inputs: vec![trace_item("Conversation record", record)],
            outputs: vec![trace_item(
                "State record",
                &json!({"type": record_type, "line": line}),
            )],
            raw: record.clone(),
            ..TraceEvent::default()
        },
    );
}

fn push_iteration_events(
    events: &mut Vec<Value>,
    record_map: &Map<String, Value>,
    record: &Value,
    labels: &RecordLabels,
    by_call_id: &HashMap<String, Vec<&Value>>,
    emitted: &mut std::collections::HashSet<i64>,
) {
    let RecordLabels {
        timestamp,
        agent_name,
        line,
        ..
    } = labels;
    let iteration = safe_int(record_map.get("iteration"));
    let response_metadata = record_map
        .get("response_metadata")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let response_value = Value::Object(response_metadata.clone());
    let delta_messages = record_map
        .get("delta_messages")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    push_event(events, TraceEvent {
        harness: "state".into(),
        source: "conversation.iteration".into(),
        title: format!("Iteration {} boundary", iteration_label(iteration)),
        summary: compact_json(&response_value, 420),
        timestamp: timestamp.clone(),
        iteration,
        agent_name: agent_label(agent_name),
        based_on: vec!["conversation context before this iteration".into()],
        decision: iteration_decision(&response_metadata),
        impact: "Groups the model response, tool calls, tool results, and any injected follow-up context for this turn.".into(),
        inputs: vec![
            trace_item("Response metadata", &response_value),
            trace_item("Delta message count", &json!(delta_messages.len())),
        ],
        outputs: vec![trace_item(
            "Iteration group",
            &json!({"iteration": iteration, "delta_messages": delta_messages.len()}),
        )],
        metadata: {
            let mut map = response_metadata.clone();
            map.insert("line".into(), line.clone());
            map
        },
        raw: record.clone(),
        ..TraceEvent::default()
    });

    let ctx = DeltaCtx {
        agent_name,
        timestamp,
        iteration,
        response_value: &response_value,
        by_call_id,
    };
    for (message_index, message) in delta_messages.iter().enumerate() {
        if !message.is_object() {
            continue;
        }
        let role = as_str(message.as_object().unwrap(), "role");
        if role == "assistant" {
            push_assistant_delta(events, message, message_index, emitted, &ctx);
            continue;
        }

        let meta = tool_result_metadata(message);
        if role == "tool" || truthy(message.get("tool_call_id")) || truthy(Some(&meta)) {
            push_tool_result_delta(events, message, &meta, &ctx);
            continue;
        }

        push_injected_delta(events, message, message_index, &role, &ctx);
    }
}

/// Context shared by the delta-message handlers of one iteration record.
struct DeltaCtx<'a> {
    agent_name: &'a String,
    timestamp: &'a String,
    iteration: Option<i64>,
    response_value: &'a Value,
    by_call_id: &'a HashMap<String, Vec<&'a Value>>,
}

fn push_assistant_delta(
    events: &mut Vec<Value>,
    message: &Value,
    message_index: usize,
    emitted: &mut std::collections::HashSet<i64>,
    ctx: &DeltaCtx<'_>,
) {
    let DeltaCtx {
        agent_name,
        timestamp,
        iteration,
        response_value,
        by_call_id,
    } = *ctx;
    let tool_calls: Vec<Value> = message
        .get("tool_calls")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let content = message_text(message);
    let call_names: Vec<String> = tool_calls.iter().map(tool_call_name).collect();
    let has_calls = !call_names.is_empty();
    push_event(
        events,
        TraceEvent {
            harness: "model".into(),
            source: "conversation.delta.assistant".into(),
            title: format!("Model response {}", iteration_label(iteration)),
            summary: if content.is_empty() {
                format!("{} tool call(s), no assistant text.", tool_calls.len())
            } else {
                content.clone()
            },
            timestamp: timestamp.clone(),
            iteration,
            agent_name: agent_label(agent_name),
            based_on: vec![
                "setup context and previous deltas".into(),
                format!("response metadata: {}", compact_json(response_value, 180)),
            ],
            decision: if has_calls {
                format!("Requested tool(s): {}", call_names.join(", "))
            } else {
                "Produced assistant output without tool calls.".into()
            },
            impact: if has_calls {
                "Triggers tool execution before the next model iteration.".into()
            } else {
                "May complete the task or trigger stop/budget hooks.".into()
            },
            inputs: vec![
                trace_item(
                    "Context basis",
                    &json!(["setup context", "previous deltas"]),
                ),
                trace_item("Response metadata", response_value),
            ],
            outputs: vec![
                trace_item("Assistant content", &json!(content)),
                trace_item("Tool calls", &json!(tool_calls)),
            ],
            metadata: {
                let mut map = Map::new();
                map.insert("message_index".into(), json!(message_index + 1));
                map.insert("tool_calls_count".into(), json!(tool_calls.len()));
                map
            },
            raw: message.clone(),
            ..TraceEvent::default()
        },
    );

    for (tool_index, tool_call) in tool_calls.iter().enumerate() {
        let name = tool_call_name(tool_call);
        let call_id = tool_call_id(tool_call);
        let arguments = tool_call_arguments(tool_call);
        push_event(
            events,
            TraceEvent {
                harness: "tool_call".into(),
                source: "assistant.tool_calls".into(),
                title: format!("Tool call: {name}"),
                summary: compact_json(&arguments, 420),
                timestamp: timestamp.clone(),
                iteration,
                agent_name: agent_label(agent_name),
                tool_name: Some(name.clone()),
                based_on: vec![
                    if content.is_empty() {
                        "tool-call-only model response".into()
                    } else {
                        content.clone()
                    },
                    if call_id.is_empty() {
                        String::new()
                    } else {
                        format!("tool_call_id: {call_id}")
                    },
                ],
                decision: format!("Call {name} with the recorded arguments."),
                impact: "Transfers control from model reasoning to the selected tool harness."
                    .into(),
                inputs: if content.is_empty() {
                    Vec::new()
                } else {
                    vec![trace_item("Model response text", &json!(content))]
                },
                outputs: vec![
                    trace_item("Tool", &json!({"name": name, "id": call_id})),
                    trace_item("Arguments", &arguments),
                ],
                metadata: {
                    let mut map = Map::new();
                    map.insert("tool_call_id".into(), json!(call_id));
                    map.insert("tool_index".into(), json!(tool_index + 1));
                    map
                },
                raw: tool_call.clone(),
                ..TraceEvent::default()
            },
        );

        if !call_id.is_empty()
            && let Some(steps) = by_call_id.get(&call_id)
        {
            for step in steps {
                let stamp = step
                    .get("timestamp")
                    .map(value_text)
                    .filter(|text| !text.is_empty())
                    .unwrap_or_else(|| timestamp.clone());
                push_tool_execution(
                    events,
                    emitted,
                    step,
                    &stamp,
                    iteration,
                    &[format!("tool_call_id: {call_id}")],
                );
            }
        }
    }
}

fn push_tool_result_delta(
    events: &mut Vec<Value>,
    message: &Value,
    meta: &Value,
    ctx: &DeltaCtx<'_>,
) {
    let DeltaCtx {
        agent_name,
        timestamp,
        iteration,
        ..
    } = *ctx;
    let tool_name = message
        .get("name")
        .map(value_text)
        .or_else(|| meta.get("tool").map(value_text))
        .or_else(|| meta.get("tool_name").map(value_text))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "tool".into());
    let status = meta.get("status").map(value_text).unwrap_or_default();
    let call_ref = message
        .get("tool_call_id")
        .or_else(|| meta.get("tool_call_id"))
        .or_else(|| meta.get("tool_use_id"))
        .map(value_text)
        .unwrap_or_default();
    let text = message_text(message);
    push_event(
        events,
        TraceEvent {
            harness: "tool_result".into(),
            source: "conversation.delta.tool_result".into(),
            title: format!("Tool result: {tool_name}"),
            summary: text.clone(),
            timestamp: timestamp.clone(),
            iteration,
            agent_name: agent_label(agent_name),
            tool_name: Some(tool_name.clone()),
            status: status_label(&status),
            based_on: vec![format!("tool_call_id: {call_ref}"), compact_json(meta, 220)],
            decision: "Returned an observation to the conversation.".into(),
            impact:
                "This result becomes input for the next model decision and can change the plan."
                    .into(),
            inputs: vec![
                trace_item(
                    "Tool identity",
                    &json!({"name": tool_name, "tool_call_id": call_ref}),
                ),
                trace_item("Tool result metadata", meta),
            ],
            outputs: vec![trace_item("Tool result content", &json!(text))],
            metadata: meta.as_object().cloned().unwrap_or_default(),
            raw: message.clone(),
            ..TraceEvent::default()
        },
    );
}

fn push_injected_delta(
    events: &mut Vec<Value>,
    message: &Value,
    message_index: usize,
    role: &String,
    ctx: &DeltaCtx<'_>,
) {
    let DeltaCtx {
        agent_name,
        timestamp,
        iteration,
        ..
    } = *ctx;
    let harness = message_harness(message);
    let text = message_text(message);
    push_event(
        events,
        TraceEvent {
            harness: harness.into(),
            source: "conversation.delta.message".into(),
            title: format!("{} context update", human_title(harness)),
            summary: text.clone(),
            timestamp: timestamp.clone(),
            iteration,
            agent_name: agent_label(agent_name),
            based_on: vec![
                meta_label(message),
                format!(
                    "role: {}",
                    if role.is_empty() {
                        "unknown"
                    } else {
                        role.as_str()
                    }
                ),
            ],
            decision: "Injected a non-tool message into the conversation.".into(),
            impact:
                "This message is visible to later model calls and can redirect the next decision."
                    .into(),
            inputs: vec![trace_item("Injected message", message)],
            outputs: vec![trace_item("Conversation update", &json!(text))],
            metadata: {
                let mut map = Map::new();
                map.insert("message_index".into(), json!(message_index + 1));
                map.insert("role".into(), json!(role));
                map.insert("meta".into(), message_meta(message));
                map
            },
            raw: message.clone(),
            ..TraceEvent::default()
        },
    );
}

fn push_metadata_events(
    events: &mut Vec<Value>,
    metadata: &Map<String, Value>,
    start_time: &str,
    identity: &TaskIdentity,
) {
    if !identity.instruction.is_empty() {
        push_event(events, TraceEvent {
        harness: "input".into(),
        source: "metadata.json".into(),
        title: format!("Task: {}", identity.task_name),
        summary: identity.instruction.clone(),
        timestamp: start_time.to_string(),
        based_on: vec![
            format!("recording_task_id: {}", identity.recording_task_id),
            format!(
                "benchmark_task_id: {}",
                identity.benchmark_task_id.clone().unwrap_or_else(|| "unknown".into())
            ),
        ],
        decision: "Accepted the task as the execution objective.".into(),
        impact: "Every later tool selection, skill selection, model prompt, and stop decision is scoped to this instruction.".into(),
        inputs: vec![
            trace_item("Task", &json!(identity.task_name)),
            trace_item("Recording id", &json!(identity.recording_task_id)),
            trace_item("Task prompt", &json!(identity.instruction)),
        ],
        metadata: {
            let mut map = Map::new();
            map.insert("recording_task_id".into(), json!(identity.recording_task_id));
            map.insert("benchmark_task_id".into(), identity.benchmark_task_id.clone().map(Value::String).unwrap_or(Value::Null));
            map.insert("benchmark_task_run_id".into(), identity.benchmark_task_run_id.clone().map(Value::String).unwrap_or(Value::Null));
            map.insert("instruction_source".into(), json!(identity.instruction_source));
            map
        },
        raw: json!({
            "instruction": identity.full_instruction,
            "task_prompt": identity.instruction,
            "task_id": metadata.get("task_id").cloned().unwrap_or(Value::Null),
        }),
        ..TraceEvent::default()
    });
    }

    if let Some(backends) = metadata
        .get("backends")
        .and_then(Value::as_array)
        .filter(|items| !items.is_empty())
    {
        let names: Vec<String> = backends.iter().map(value_text).collect();
        push_event(events, TraceEvent {
        harness: "capability".into(),
        source: "metadata.json".into(),
        title: "Enabled harness backends".into(),
        summary: names.join(", "),
        timestamp: start_time.to_string(),
        decision: format!("Enabled {} backend channel(s).", names.len()),
        impact: "Only tools from these backend harnesses can be recorded as executable trajectory steps.".into(),
        inputs: vec![trace_item("Recording config", &json!({"backends": backends}))],
        outputs: vec![trace_item("Enabled backends", &Value::Array(backends.clone()))],
        raw: json!({"backends": backends}),
        ..TraceEvent::default()
    });
    }

    if let Some(retrieved) = metadata.get("retrieved_tools").and_then(Value::as_object) {
        let tools = retrieved
            .get("tools")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let tool_names: Vec<String> = tools
            .iter()
            .filter_map(|tool| {
                ["name", "tool", "tool_key"]
                    .iter()
                    .find_map(|key| tool.get(*key).map(value_text))
                    .filter(|name| !name.is_empty())
            })
            .collect();
        let mut based_on = vec![format!("task: {}", identity.task_name)];
        if let Some(preselection) = retrieved
            .get("preselection_debug")
            .and_then(Value::as_object)
        {
            for key in [
                "search_mode",
                "total_candidates",
                "deferred_count",
                "non_deferred_count",
            ] {
                if let Some(value) = preselection.get(key) {
                    based_on.push(format!("{key}: {}", value_text(value)));
                }
            }
        }
        push_event(events, TraceEvent {
        harness: "capability".into(),
        source: "metadata.retrieved_tools".into(),
        title: "Retrieved tool inventory".into(),
        summary: if tool_names.is_empty() {
            "No retrieved tools recorded.".into()
        } else {
            tool_names.iter().take(24).cloned().collect::<Vec<_>>().join(", ")
        },
        timestamp: start_time.to_string(),
        based_on,
        decision: format!("Retrieved {} tool definition(s) for the model context.", tools.len()),
        impact: "This establishes the concrete tool-use surface before model decisions are made.".into(),
        inputs: vec![trace_item(
            "Preselection debug",
            retrieved.get("preselection_debug").unwrap_or(&json!({})),
        )],
        outputs: vec![trace_item("Retrieved tool names", &json!(tool_names))],
        metadata: {
            let mut map = Map::new();
            map.insert("tool_count".into(), json!(tools.len()));
            map.insert("retrieval_instruction_matches_task".into(), json!(false));
            map
        },
        raw: Value::Object(retrieved.clone()),
        ..TraceEvent::default()
    });
    }

    if let Some(selection) = metadata.get("skill_selection").and_then(Value::as_object) {
        let selected: Vec<String> = selection
            .get("selected")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .map(value_text)
                    .filter(|item| !item.trim().is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let available = selection
            .get("available_skills")
            .and_then(Value::as_array)
            .map(Vec::len)
            .unwrap_or(0);
        let method = selection
            .get("method")
            .map(value_text)
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| "unknown".into());
        push_event(events, TraceEvent {
        harness: "skill".into(),
        source: "metadata.skill_selection".into(),
        title: "Skill selection".into(),
        summary: if selected.is_empty() {
            "No skills selected.".into()
        } else {
            selected.join(", ")
        },
        timestamp: start_time.to_string(),
        based_on: vec![
            format!("method: {method}"),
            format!("available skills: {available}"),
            compact_text(selection.get("prompt").unwrap_or(&json!("")), 220),
        ],
        decision: if selected.is_empty() {
            "Continued without selected skills.".into()
        } else {
            format!("Selected {} skill(s).", selected.len())
        },
        impact: "Selected skills can inject task-specific guidance, while unselected skills stay out of the prompt.".into(),
        inputs: vec![
            trace_item("Available skills", &json!(available)),
            trace_item("Selection prompt", selection.get("prompt").unwrap_or(&json!(""))),
            trace_item("Selection method", &json!(method)),
        ],
        outputs: vec![trace_item("Selected skills", &json!(selected))],
        metadata: {
            let mut map = Map::new();
            map.insert("method".into(), json!(method));
            map.insert("selected_count".into(), json!(selected.len()));
            map.insert("available_count".into(), json!(available));
            map
        },
        raw: Value::Object(selection.clone()),
        ..TraceEvent::default()
    });
    }
}

fn push_agent_action_events(events: &mut Vec<Value>, actions: &[Value], start_time: &str) {
    for action in actions {
        if !action.is_object() {
            continue;
        }
        let related = action
            .get("related_tool_steps")
            .and_then(Value::as_array)
            .map(|items| items.iter().map(value_text).collect::<Vec<_>>())
            .unwrap_or_default();
        push_event(
            events,
            TraceEvent {
                harness: "agent_action".into(),
                source: "agent_actions.jsonl".into(),
                title: format!(
                    "Agent action: {}",
                    action
                        .get("action_type")
                        .map(value_text)
                        .unwrap_or_else(|| "action".into())
                ),
                summary: compact_json(
                    action
                        .get("output")
                        .or_else(|| action.get("reasoning"))
                        .or_else(|| action.get("input"))
                        .unwrap_or(&json!({})),
                    520,
                ),
                timestamp: action
                    .get("timestamp")
                    .map(value_text)
                    .unwrap_or_else(|| start_time.to_string()),
                agent_name: action
                    .get("agent_name")
                    .map(value_text)
                    .filter(|text| !text.is_empty()),
                decision: compact_json(
                    action
                        .get("output")
                        .or_else(|| action.get("reasoning"))
                        .unwrap_or(&json!({})),
                    520,
                ),
                impact: if related.is_empty() {
                    "Records the high-level agent decision for later audit.".into()
                } else {
                    format!("Linked tool steps: {}", related.join(", "))
                },
                inputs: vec![trace_item(
                    "Action input",
                    action.get("input").unwrap_or(&json!({})),
                )],
                outputs: vec![
                    trace_item("Reasoning", action.get("reasoning").unwrap_or(&json!({}))),
                    trace_item("Action output", action.get("output").unwrap_or(&json!({}))),
                ],
                metadata: {
                    let mut map = Map::new();
                    map.insert(
                        "action_type".into(),
                        action.get("action_type").cloned().unwrap_or(Value::Null),
                    );
                    map.insert(
                        "correlation_id".into(),
                        action.get("correlation_id").cloned().unwrap_or(Value::Null),
                    );
                    map.insert("related_tool_steps".into(), json!(related));
                    map
                },
                raw: action.clone(),
                ..TraceEvent::default()
            },
        );
    }
}

fn push_artifact_and_outcome_events(
    events: &mut Vec<Value>,
    artifacts: &Value,
    metadata: &Map<String, Value>,
) {
    let screenshot_count = artifacts
        .get("screenshots")
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0);
    let has_video = artifacts
        .get("video_url")
        .map(|value| !value.is_null())
        .unwrap_or(false);
    if screenshot_count > 0 || has_video {
        push_event(
            events,
            TraceEvent {
                harness: "artifact".into(),
                source: "workflow artifacts".into(),
                title: "Captured visual artifacts".into(),
                summary: format!(
                    "{screenshot_count} screenshot(s){}",
                    if has_video { " and video" } else { "" }
                ),
                timestamp: as_str(metadata, "end_time"),
                decision: "Archived visual evidence for the run.".into(),
                impact:
                    "Screenshots and video help verify UI or GUI-side effects outside text logs."
                        .into(),
                inputs: vec![trace_item("Artifact manifest", artifacts)],
                outputs: vec![
                    trace_item(
                        "Screenshots",
                        artifacts.get("screenshots").unwrap_or(&json!([])),
                    ),
                    trace_item(
                        "Video URL",
                        artifacts.get("video_url").unwrap_or(&Value::Null),
                    ),
                ],
                metadata: {
                    let mut map = Map::new();
                    map.insert("screenshot_count".into(), json!(screenshot_count));
                    map.insert("has_video".into(), json!(has_video));
                    map
                },
                raw: artifacts.clone(),
                ..TraceEvent::default()
            },
        );
    }

    if let Some(outcome) = metadata.get("execution_outcome").and_then(Value::as_object) {
        let outcome_value = Value::Object(outcome.clone());
        push_event(events, TraceEvent {
        harness: "outcome".into(),
        source: "metadata.execution_outcome".into(),
        title: "Execution outcome".into(),
        summary: compact_json(&outcome_value, 420),
        timestamp: as_str(metadata, "end_time"),
        status: outcome.get("status").map(value_text).filter(|text| !text.is_empty()),
        based_on: vec![
            format!("iterations: {}", outcome.get("iterations").map(value_text).unwrap_or_default()),
            format!("execution_time: {}", outcome.get("execution_time").map(value_text).unwrap_or_default()),
        ],
        decision: format!(
            "Finished with status {}.",
            outcome.get("status").map(value_text).unwrap_or_else(|| "unknown".into())
        ),
        impact: "Closes the trace and provides the task-level result used by workflow summaries.".into(),
        inputs: vec![
            trace_item("Iterations", outcome.get("iterations").unwrap_or(&Value::Null)),
            trace_item("Execution time", outcome.get("execution_time").unwrap_or(&Value::Null)),
        ],
        outputs: vec![trace_item("Final status", outcome.get("status").unwrap_or(&json!("unknown")))],
        raw: outcome_value,
        ..TraceEvent::default()
    });
    }
}

fn build_trace(
    workflow_id: &str,
    dir: &FsPath,
    session: &Session,
    artifacts: &Value,
    identity: &TaskIdentity,
) -> Value {
    let metadata = &session.metadata;
    let start_time = as_str(metadata, "start_time");
    let mut events = Vec::new();

    push_metadata_events(&mut events, metadata, &start_time, identity);

    let emitted_steps = conversation_events(
        &mut events,
        &session.conversation,
        &session.trajectory,
        &start_time,
        &identity.full_instruction,
    );

    push_agent_action_events(&mut events, &session.agent_actions, &start_time);

    for step in &session.trajectory {
        if safe_int(step.get("step")).is_some_and(|number| emitted_steps.contains(&number)) {
            continue;
        }
        push_event(
            &mut events,
            tool_execution_event(step, &start_time, None, &[]),
        );
    }

    push_artifact_and_outcome_events(&mut events, artifacts, metadata);

    let mut harness_counts = Map::new();
    let mut tools: Vec<String> = Vec::new();
    let mut agents: Vec<String> = Vec::new();
    let mut iterations: Vec<i64> = Vec::new();
    for event in &events {
        bump(
            &mut harness_counts,
            event
                .get("harness")
                .and_then(Value::as_str)
                .unwrap_or("unknown"),
        );
        if let Some(tool) = event.get("tool_name").and_then(Value::as_str) {
            tools.push(tool.to_string());
        }
        if let Some(agent) = event.get("agent_name").and_then(Value::as_str) {
            agents.push(agent.to_string());
        }
        if let Some(iteration) = event.get("iteration").and_then(Value::as_i64) {
            iterations.push(iteration);
        }
    }
    tools.sort();
    tools.dedup();
    agents.sort();
    agents.dedup();
    iterations.sort_unstable();
    iterations.dedup();

    json!({
        "summary": {
            "total_events": events.len(),
            "harness_counts": harness_counts,
            "agents": agents,
            "tools": tools,
            "iterations": iterations,
            "has_conversation_log": !session.conversation.is_empty(),
            "has_agent_actions": !session.agent_actions.is_empty(),
            "has_tool_trajectory": !session.trajectory.is_empty(),
            "source_files": {
                "metadata": dir.join("metadata.json").display().to_string(),
                "conversation": dir.join("conversations.jsonl").display().to_string(),
                "agent_actions": dir.join("agent_actions.jsonl").display().to_string(),
                "trajectory": dir.join("traj.jsonl").display().to_string(),
            },
            "workflow_id": workflow_id,
        },
        "events": events,
    })
}

fn agent_statistics(actions: &[Value]) -> Value {
    if actions.is_empty() {
        return json!({"total_actions": 0, "by_agent": {}, "by_type": {}});
    }
    let mut by_agent = Map::new();
    let mut by_type = Map::new();
    for action in actions {
        let agent = action
            .get("agent_name")
            .map(value_text)
            .unwrap_or_else(|| "unknown".into());
        let action_type = action
            .get("action_type")
            .map(value_text)
            .unwrap_or_else(|| "unknown".into());
        bump(&mut by_agent, &agent);
        bump(&mut by_type, &action_type);
    }
    json!({"total_actions": actions.len(), "by_agent": by_agent, "by_type": by_type})
}

async fn list_workflows(State(state): State<Arc<AppState>>) -> Result<Json<Value>, ApiError> {
    state.legacy_path()?;
    let roots = state.roots.clone();
    let project_root = state.project_root.clone();
    let body = blocking(move || {
        let dirs = discover_workflows(&roots);
        let items: Vec<Value> = dirs
            .iter()
            .map(|dir| {
                let session = load_session(dir);
                summary_value(dir, &roots, &project_root, &session)
            })
            .collect();
        let count = items.len();
        Ok(json!({"items": items, "count": count}))
    })
    .await?;
    Ok(Json(body))
}

async fn workflow_detail(
    State(state): State<Arc<AppState>>,
    AxPath(workflow_id): AxPath<String>,
) -> Result<Json<Value>, ApiError> {
    state.legacy_path()?;
    let roots = state.roots.clone();
    let project_root = state.project_root.clone();
    let body = blocking(move || {
        let dirs = discover_workflows(&roots);
        let Some(dir) = dirs
            .into_iter()
            .find(|dir| workflow_id_for(dir) == workflow_id)
        else {
            return Err(ApiError::not_found(format!(
                "Unknown workflow: {workflow_id}"
            )));
        };
        let session = load_session(&dir);
        let summary = summary_value(&dir, &roots, &project_root, &session);
        let identity = task_identity(&dir, &session.metadata, &project_root);
        let artifacts = build_artifacts(&dir, &workflow_id, &session.metadata);
        let timeline = build_timeline(&session.agent_actions, &session.trajectory);

        let mut trajectory = Vec::with_capacity(session.trajectory.len());
        for step in &session.trajectory {
            let mut step = step.clone();
            if let Some(screenshot) = step
                .get("screenshot")
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
            {
                let url = format!("/api/v1/workflows/{workflow_id}/artifacts/{screenshot}");
                if let Value::Object(map) = &mut step {
                    map.insert("screenshot_url".into(), json!(url));
                }
            }
            trajectory.push(step);
        }

        let trace = build_trace(&workflow_id, &dir, &session, &artifacts, &identity);
        let mut payload = summary;
        if let Value::Object(map) = &mut payload {
            map.insert("metadata".into(), Value::Object(session.metadata.clone()));
            map.insert("statistics".into(), session.statistics.clone());
            map.insert("trajectory".into(), Value::Array(trajectory));
            map.insert("plans".into(), Value::Array(session.plans.clone()));
            map.insert("decisions".into(), json!(session.decisions));
            map.insert(
                "agent_actions".into(),
                Value::Array(session.agent_actions.clone()),
            );
            map.insert(
                "agent_statistics".into(),
                agent_statistics(&session.agent_actions),
            );
            map.insert("timeline".into(), Value::Array(timeline));
            map.insert("artifacts".into(), artifacts);
            map.insert("trace".into(), trace);
        }
        Ok(payload)
    })
    .await?;
    Ok(Json(body))
}

fn workflow_id_for(dir: &FsPath) -> String {
    workflow_id(dir)
}

async fn workflow_artifact(
    State(state): State<Arc<AppState>>,
    AxPath((workflow_id, artifact_path)): AxPath<(String, String)>,
) -> Result<Response, ApiError> {
    state.legacy_path()?;
    let roots = state.roots.clone();
    let body = blocking(move || {
        let dirs = discover_workflows(&roots);
        let Some(dir) = dirs
            .into_iter()
            .find(|dir| workflow_id_for(dir) == workflow_id)
        else {
            return Err(ApiError::not_found(format!(
                "Unknown workflow: {workflow_id}"
            )));
        };
        let root = std::fs::canonicalize(&dir).unwrap_or(dir.clone());
        let target = root.join(&artifact_path);
        let resolved = std::fs::canonicalize(&target).unwrap_or(target);
        if !resolved.starts_with(&root) || !resolved.is_file() {
            return Err(ApiError::not_found("not found"));
        }
        let bytes = std::fs::read(&resolved)
            .map_err(|err| ApiError::not_found(format!("read artifact: {err}")))?;
        Ok((bytes, mime_for(&resolved)))
    })
    .await?;
    let (bytes, mime) = body;
    Response::builder()
        .header(header::CONTENT_TYPE, mime)
        .body(Body::from(bytes))
        .map_err(|err| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))
}

fn mime_for(path: &FsPath) -> &'static str {
    match path
        .extension()
        .map(|ext| ext.to_string_lossy().to_lowercase())
        .as_deref()
    {
        Some("html") => "text/html; charset=utf-8",
        Some("json") | Some("jsonl") => "application/json",
        Some("txt") | Some("log") | Some("md") => "text/plain; charset=utf-8",
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("svg") => "image/svg+xml",
        Some("mp4") => "video/mp4",
        Some("webm") => "video/webm",
        Some("css") => "text/css",
        Some("js") => "text/javascript",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tower::ServiceExt;

    #[tokio::test]
    async fn recorded_task_is_discoverable_and_has_trace() {
        let dir = std::env::temp_dir().join(crate::store::mint_id("recording_test", "route"));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("index.db");
        let legacy = dir.join("store.db");
        crate::schema::init_store(&legacy).unwrap();
        let conn = crate::index::open(&db).unwrap();
        conn.execute("INSERT INTO docs (skill_id,name,description,path,content_hash,body) VALUES ('alpha','alpha','demo','/demo','hash','body')", []).unwrap();
        drop(conn);
        let mut cfg = Config::from_env();
        cfg.legacy_store = Some(legacy.clone());
        cfg.llm_url = "invalid://no-network".into();
        let mcp = crate::mcp::Mcp {
            cfg: Arc::new(cfg.clone()),
            db_path: Arc::new(db.clone()),
        };
        let response = mcp
            .dispatch(
                "execute_task",
                json!({"task":"test workflow", "skill_name":"alpha"})
                    .as_object()
                    .unwrap(),
            )
            .await;
        let response: Value = serde_json::from_str(&response).unwrap();
        let task_id = response["task_id"].as_str().unwrap();
        let report = mcp
            .dispatch(
                "report_task_result",
                json!({"task_id":task_id,"status":"success","summary":"finished"})
                    .as_object()
                    .unwrap(),
            )
            .await;
        assert_eq!(
            serde_json::from_str::<Value>(&report).unwrap()["status"],
            "recorded"
        );
        let roots = vec![dir.join("recordings")];
        assert_eq!(discover_workflows(&roots).len(), 1);
        let state = Arc::new(AppState {
            legacy: Some(legacy),
            evidence: dir.join("evidence.db"),
            dist: None,
            roots,
            project_root: dir.clone(),
            index_db: db,
            cfg,
            auth: None,
        });
        let Json(list) = list_workflows(State(state.clone())).await.ok().unwrap();
        assert_eq!(list["count"], 1);
        assert_eq!(list["items"][0]["instruction"], "test workflow");
        let id = list["items"][0]["id"].as_str().unwrap().to_string();
        let Json(detail) = workflow_detail(State(state), AxPath(id))
            .await
            .ok()
            .unwrap();
        assert!(detail["trace"]["events"].as_array().unwrap().len() >= 2);
        assert_eq!(detail["status"], "success");
    }

    /// The writer and the reader agree on the recording root: a run recorded
    /// with no `RUSTSPACE_WORKFLOW_ROOTS` set is still listed.
    #[tokio::test]
    async fn a_default_recording_root_is_listed_without_workflow_roots() {
        // SAFETY: this test owns these names for its duration.
        unsafe {
            for name in [
                "RUSTSPACE_WORKFLOW_ROOTS",
                "SKILLROUTER_WORKFLOW_ROOTS",
                "RUSTSPACE_RECORDINGS_DIR",
                "SKILLROUTER_RECORDINGS_DIR",
            ] {
                std::env::remove_var(name);
            }
        }
        let dir = std::env::temp_dir().join(crate::store::mint_id("default_root", "roots"));
        std::fs::create_dir_all(&dir).unwrap();
        let legacy = dir.join("store.db");
        crate::schema::init_store(&legacy).unwrap();
        let db = dir.join("index.db");
        crate::index::open(&db).unwrap();
        let mut cfg = Config::from_env();
        cfg.legacy_store = Some(legacy.clone());

        let id = crate::trajectory::new_task_id("test workflow");
        crate::recording::start(&cfg, &id, "test workflow", &json!({"status": "success"}));

        let roots = workflow_roots(&cfg);
        assert_eq!(roots, vec![dir.join("recordings")]);
        let state = Arc::new(AppState {
            legacy: Some(legacy),
            evidence: dir.join("evidence.db"),
            dist: None,
            roots,
            project_root: dir.clone(),
            index_db: db,
            cfg,
            auth: None,
        });
        let Json(list) = list_workflows(State(state)).await.ok().unwrap();
        assert_eq!(list["count"], 1, "{list}");
        assert_eq!(list["items"][0]["instruction"], "test workflow");

        std::fs::remove_dir_all(&dir).ok();
    }

    /// `recording::finish` writes the run's own rate and the overview averages
    /// it: a recording without a trajectory used to report 0 % forever.
    #[tokio::test]
    async fn overview_reports_the_success_rate_a_recording_wrote() {
        for (status, expected) in [("success", 100.0), ("failed", 0.0)] {
            let dir = std::env::temp_dir().join(crate::store::mint_id("overview_rate", status));
            std::fs::create_dir_all(&dir).unwrap();
            let db = dir.join("index.db");
            let legacy = dir.join("store.db");
            crate::schema::init_store(&legacy).unwrap();
            let conn = crate::index::open(&db).unwrap();
            conn.execute("INSERT INTO docs (skill_id,name,description,path,content_hash,body) VALUES ('alpha','alpha','demo','/demo','hash','body')", []).unwrap();
            drop(conn);
            let mut cfg = Config::from_env();
            cfg.legacy_store = Some(legacy.clone());
            cfg.llm_url = "invalid://no-network".into();
            let mcp = crate::mcp::Mcp {
                cfg: Arc::new(cfg.clone()),
                db_path: Arc::new(db.clone()),
            };
            let started = mcp
                .dispatch(
                    "execute_task",
                    json!({"task":"test workflow", "skill_name":"alpha"})
                        .as_object()
                        .unwrap(),
                )
                .await;
            let started: Value = serde_json::from_str(&started).unwrap();
            let task_id = started["task_id"].as_str().unwrap().to_string();
            mcp.dispatch(
                "report_task_result",
                json!({"task_id":task_id, "status":status, "summary":"done"})
                    .as_object()
                    .unwrap(),
            )
            .await;

            let recordings = dir.join("recordings");
            let recording = std::fs::read_dir(&recordings)
                .unwrap()
                .flatten()
                .next()
                .unwrap()
                .path();
            let meta: Value = serde_json::from_str(
                &std::fs::read_to_string(recording.join("metadata.json")).unwrap(),
            )
            .unwrap();
            assert_eq!(meta["success_rate"], json!(expected / 100.0), "{status}");

            let state = Arc::new(AppState {
                legacy: Some(legacy),
                evidence: dir.join("evidence.db"),
                dist: None,
                roots: vec![recordings],
                project_root: dir.clone(),
                index_db: db,
                cfg,
                auth: None,
            });
            let response = overview(State(state)).await.ok().unwrap();
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            let overview: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(
                overview["workflows"]["average_success_rate"],
                json!(expected),
                "{status}"
            );

            std::fs::remove_dir_all(&dir).ok();
        }
    }

    #[test]
    fn redacts_assignments_bearer_cookies_and_sk_keys() {
        let text = "API_KEY=abc123\nDB_PASSWORD=hunter2\nAuthorization: Bearer eyJhbGciOiJIUzI1NiJ9.payload\nCookie: session=abc; theme=dark\nkey: sk-abcdefghijklmnopqrstuvwx\n";
        let redacted = redact_text(text);
        assert!(!redacted.contains("abc123"), "assignment value leaked");
        assert!(redacted.contains("API_KEY=[REDACTED_SECRET]"));
        assert!(!redacted.contains("hunter2"), "password leaked");
        assert!(redacted.contains("DB_PASSWORD=[REDACTED_SECRET]"));
        assert!(
            !redacted.contains("eyJhbGciOiJIUzI1NiJ9"),
            "bearer token leaked"
        );
        assert!(!redacted.contains("session=abc"), "cookie leaked");
        assert!(
            !redacted.contains("sk-abcdefghijklmnopqrstuvwx"),
            "sk key leaked"
        );
        assert!(!redacted.contains("theme=dark"), "cookie tail leaked");
    }

    #[test]
    fn redacts_vault_style_placeholder_values() {
        // The bare token is not matched by Flask's five patterns; as an assigned
        // value it is, which is how it appears in configs.
        let redacted = redact_text("VG_API_KEY=__VG_API_KEY_0e9ca1b6ceaa__");
        assert_eq!(redacted, "VG_API_KEY=[REDACTED_SECRET]");
        assert_eq!(
            redact_text("__VG_API_KEY_0e9ca1b6ceaa__"),
            "__VG_API_KEY_0e9ca1b6ceaa__",
            "bare placeholder stays, matching redaction.py"
        );
        assert!(contains_secret(&json!(
            "VG_API_KEY=__VG_API_KEY_0e9ca1b6ceaa__"
        )));
        assert!(!contains_secret(&json!("__VG_API_KEY_0e9ca1b6ceaa__")));
    }

    #[test]
    fn clean_text_is_unchanged() {
        let clean = "Run cargo fmt before the review; no credentials here.";
        assert_eq!(redact_text(clean), clean);
        assert!(!contains_secret(&json!(clean)));
    }

    #[test]
    fn redact_metadata_masks_secret_keys_recursively() {
        let metadata = json!({
            "token": "abc123",
            "headers": {"Authorization": "Bearer eyJhbGciOiJIUzI1NiJ9.payload", "accept": "json"},
            "nested": [{"password": "hunter2"}, "API_KEY=abc123", "plain"],
            "note": "no secrets",
        });
        let redacted = redact_metadata(&metadata);
        assert_eq!(redacted["token"], json!(SECRET_REDACTION));
        assert_eq!(
            redacted["headers"]["Authorization"],
            json!(SECRET_REDACTION)
        );
        assert_eq!(redacted["headers"]["accept"], json!("json"));
        assert_eq!(redacted["nested"][0]["password"], json!(SECRET_REDACTION));
        assert_eq!(redacted["nested"][1], json!("API_KEY=[REDACTED_SECRET]"));
        assert_eq!(redacted["nested"][2], json!("plain"));
        assert_eq!(redacted["note"], json!("no secrets"));
        assert!(contains_secret(&metadata));
        assert!(!contains_secret(&redacted));
    }

    #[tokio::test]
    async fn evolution_interval_setting_get_put_and_validation() {
        // SAFETY: this test owns these settings for its duration.
        unsafe {
            for name in [
                "RUSTSPACE_DASHBOARD_AUTH",
                "SKILLROUTER_DASHBOARD_AUTH",
                "RUSTSPACE_EVOLVE_INTERVAL_MINUTES",
                "SKILLROUTER_EVOLVE_INTERVAL_MINUTES",
            ] {
                std::env::remove_var(name);
            }
        }
        let dir = std::env::temp_dir().join(crate::store::mint_id("settings_route", "interval"));
        std::fs::create_dir_all(&dir).unwrap();
        let legacy = dir.join("store.db");
        crate::schema::init_store(&legacy).unwrap();
        let db = dir.join("index.db");
        crate::index::open(&db).unwrap();
        let mut cfg = Config::from_env();
        cfg.legacy_store = Some(legacy);
        cfg.evolution_root = dir.join("evolution");
        let app = router(cfg, db);

        async fn call(app: &Router, method: &str, body: Option<String>) -> (StatusCode, Value) {
            let request = Request::builder()
                .method(method)
                .uri("/api/v1/settings/evolution-interval")
                .header(header::CONTENT_TYPE, "application/json")
                .body(body.map(Body::from).unwrap_or_else(Body::empty))
                .unwrap();
            let response = app.clone().oneshot(request).await.unwrap();
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            (status, serde_json::from_slice(&bytes).unwrap())
        }

        let (status, body) = call(&app, "GET", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, json!({"minutes": 30, "source": "default"}));

        let (status, body) = call(&app, "PUT", Some(json!({"minutes": 15}).to_string())).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, json!({"minutes": 15, "source": "file"}));
        let file = dir.join("rustspace-settings.json");
        assert_eq!(
            serde_json::from_str::<Value>(&std::fs::read_to_string(&file).unwrap()).unwrap(),
            json!({"evolve_interval_minutes": 15})
        );
        let (status, body) = call(&app, "GET", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, json!({"minutes": 15, "source": "file"}));

        for bad in [
            json!({"minutes": 0}),
            json!({"minutes": -1}),
            json!({"minutes": 525_601}),
            json!({"minutes": "15"}),
            json!({"minutes": 15.5}),
            json!({"minutes": 15, "extra": true}),
            json!({}),
            json!([15]),
        ] {
            let (status, body) = call(&app, "PUT", Some(bad.to_string())).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");
            assert!(body["error"].is_string(), "{body}");
        }
        let (status, _) = call(&app, "PUT", Some("not json".into())).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, body) = call(&app, "GET", None).await;
        assert_eq!(
            (status, body["minutes"].as_i64()),
            (StatusCode::OK, Some(15))
        );

        let (status, body) = call(&app, "PUT", Some(json!({"minutes": 1}).to_string())).await;
        assert_eq!(
            (status, body["minutes"].as_i64()),
            (StatusCode::OK, Some(1))
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn redacted_marker_is_idempotent() {
        let once = redact_text("API_KEY=abc123");
        assert_eq!(redact_text(&once), once);
        assert!(!contains_secret(&json!({"token": SECRET_REDACTION})));
    }

    fn seed_search_index(dir: &std::path::Path) -> std::path::PathBuf {
        let db = dir.join("index.db");
        let conn = crate::index::open(&db).unwrap();
        for (id, name, desc) in [
            ("alpha", "alpha", "demo alpha"),
            ("beta", "beta", "demo beta"),
        ] {
            conn.execute(
                "INSERT INTO docs (skill_id, name, description, path, content_hash, body)
                 VALUES (?1, ?2, ?3, ?4, 'hash', 'demo body')",
                rusqlite::params![id, name, desc, format!("/{id}")],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO docs_fts (skill_id, name, description, category)
                 VALUES (?1, ?2, ?2, '')",
                rusqlite::params![id, name],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO docs_body_fts (skill_id, body) VALUES (?1, 'demo body')",
                [id],
            )
            .unwrap();
        }
        db
    }

    #[tokio::test]
    async fn search_payload_includes_trust_fields() {
        let dir = std::env::temp_dir().join(crate::store::mint_id("dash_search_trust", "route"));
        std::fs::create_dir_all(&dir).unwrap();
        let legacy = dir.join("store.db");
        crate::schema::init_store(&legacy).unwrap();
        let db = seed_search_index(&dir);
        {
            let conn = rusqlite::Connection::open(&legacy).unwrap();
            conn.execute(
                "INSERT INTO skill_records
                     (skill_id, name, path, trust_state, lineage_origin,
                      lineage_created_at, first_seen, last_updated)
                 VALUES ('alpha', 'alpha', '/alpha', 'trusted', 'FIXED',
                         '2026-12-06T00:00:00', '2026-12-06T00:00:00', '2026-12-06T00:00:00')",
                [],
            )
            .unwrap();
            for (obs, outcome) in [
                ("task:a", "success"),
                ("task:b", "success"),
                ("task:c", "failure"),
            ] {
                conn.execute(
                    "INSERT INTO skill_trust_observations
                         (skill_id, observation_id, task_id, outcome, source, created_at)
                     VALUES ('alpha', ?1, ?1, ?2, 'task_result', '2026-12-06T00:00:00')",
                    rusqlite::params![obs, outcome],
                )
                .unwrap();
            }
        }
        let mut cfg = Config::from_env();
        cfg.embed_url.clear();
        cfg.legacy_store = Some(legacy.clone());
        let state = Arc::new(AppState {
            legacy: Some(legacy),
            evidence: dir.join("evidence.db"),
            dist: None,
            roots: Vec::new(),
            project_root: dir.clone(),
            index_db: db,
            cfg,
            auth: None,
        });
        let query = HashMap::from([("q".to_string(), "demo".to_string())]);
        let Json(body) = api_search(State(state), Query(query)).await.ok().unwrap();
        let results = body["results"].as_array().unwrap();
        assert_eq!(results.len(), 2, "{body}");
        let alpha = results.iter().find(|r| r["skill_id"] == "alpha").unwrap();
        assert_eq!(alpha["trust_state"], "trusted");
        assert_eq!(alpha["trust_successes"], 2);
        assert_eq!(alpha["trust_failures"], 1);
        let beta = results.iter().find(|r| r["skill_id"] == "beta").unwrap();
        assert!(beta["trust_state"].is_null(), "{beta}");
        assert!(beta["trust_successes"].is_null(), "{beta}");
        assert!(beta["trust_failures"].is_null(), "{beta}");
        std::fs::remove_dir_all(&dir).ok();
    }

    static LLM_SETTINGS_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    fn clear_llm_settings_env() {
        // SAFETY: guarded by `LLM_SETTINGS_LOCK` in these tests.
        unsafe {
            for name in [
                "RUSTSPACE_DASHBOARD_AUTH",
                "SKILLROUTER_DASHBOARD_AUTH",
                "RUSTSPACE_LLM_URL",
                "SKILLROUTER_LLM_URL",
                "RUSTSPACE_LLM_PROTOCOL",
                "SKILLROUTER_LLM_PROTOCOL",
                "RUSTSPACE_LLM_MODEL",
                "SKILLROUTER_LLM_MODEL",
                "RUSTSPACE_LLM_KEY",
                "SKILLROUTER_LLM_KEY",
                "RUSTSPACE_LLM_PROVIDER",
                "SKILLROUTER_LLM_PROVIDER",
                "RUSTSPACE_TRUST_SEMANTIC",
                "SKILLROUTER_TRUST_SEMANTIC",
                "RUSTSPACE_TRUST_SIMULATE",
                "SKILLROUTER_TRUST_SIMULATE",
            ] {
                std::env::remove_var(name);
            }
        }
    }

    async fn settings_call(
        app: &Router,
        method: &str,
        uri: &str,
        body: Option<String>,
    ) -> (StatusCode, Value, String) {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::CONTENT_TYPE, "application/json")
            .body(body.map(Body::from).unwrap_or_else(Body::empty))
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, value, text)
    }

    fn serve_once(reply: String) -> String {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut request = Vec::new();
            let mut buf = [0u8; 4096];
            loop {
                let Ok(n) = stream.read(&mut buf) else { return };
                if n == 0 {
                    break;
                }
                request.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&request).to_string();
                if let Some((head, body)) = text.split_once("\r\n\r\n") {
                    let len = head
                        .lines()
                        .find_map(|line| {
                            let (name, value) = line.split_once(':')?;
                            name.eq_ignore_ascii_case("content-length")
                                .then(|| value.trim().parse::<usize>().ok())?
                        })
                        .unwrap_or(0);
                    if body.len() >= len {
                        break;
                    }
                }
            }
            let _ = stream.write_all(reply.as_bytes());
        });
        format!("http://{addr}")
    }

    fn http_reply(status: u16, body: &str) -> String {
        format!(
            "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    #[tokio::test]
    async fn llm_settings_get_put_validation_and_secret_never_echoed() {
        let _guard = LLM_SETTINGS_LOCK.lock().await;
        clear_llm_settings_env();
        let dir = std::env::temp_dir().join(crate::store::mint_id("settings_route", "llm"));
        std::fs::create_dir_all(&dir).unwrap();
        let legacy = dir.join("store.db");
        crate::schema::init_store(&legacy).unwrap();
        let db = dir.join("index.db");
        crate::index::open(&db).unwrap();
        let mut cfg = Config::from_env();
        cfg.legacy_store = Some(legacy);
        cfg.evolution_root = dir.join("evolution");
        cfg.llm_url.clear();
        cfg.llm_model.clear();
        cfg.llm_key.clear();
        cfg.llm_protocol = crate::config::LlmProtocol::Openai;
        let app = router(cfg, db);
        let uri = "/api/v1/settings/llm";

        let (status, body, _) = settings_call(&app, "GET", uri, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            body,
            json!({
                "provider": null,
                "protocol": "openai",
                "url": "",
                "model": "",
                "key_configured": false,
                "trust_semantic": false,
                "trust_simulate": false,
                "overrides": {
                    "provider": false,
                    "protocol": false,
                    "url": false,
                    "model": false,
                    "key": false,
                    "trust_semantic": false,
                    "trust_simulate": false,
                },
            })
        );

        let secret = "super-secret-key-123";
        let put = json!({
            "provider": "openai",
            "protocol": "anthropic",
            "url": "https://example.test/v1",
            "model": "m1",
            "key": secret,
            "trust_semantic": true,
            "trust_simulate": true,
        })
        .to_string();
        let (status, body, raw) = settings_call(&app, "PUT", uri, Some(put)).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(
            body,
            json!({
                "provider": "openai",
                "protocol": "anthropic",
                "url": "https://example.test/v1",
                "model": "m1",
                "key_configured": true,
                "trust_semantic": true,
                "trust_simulate": true,
                "overrides": {
                    "provider": true,
                    "protocol": true,
                    "url": true,
                    "model": true,
                    "key": true,
                    "trust_semantic": true,
                    "trust_simulate": true,
                },
            })
        );
        assert!(!raw.contains(secret), "PUT response leaked the key: {raw}");
        let file = dir.join("rustspace-settings.json");
        let file_text = std::fs::read_to_string(&file).unwrap();
        assert!(file_text.contains(secret), "the key is stored in the file");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let (status, body, raw) = settings_call(&app, "GET", uri, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["key_configured"], true);
        assert_eq!(body["protocol"], "anthropic");
        assert!(!raw.contains(secret), "GET response leaked the key: {raw}");

        // Null/blank resets the file override; key survives until clear_key.
        // The URL stays, so no new key is needed.
        let reset = json!({
            "provider": null,
            "protocol": "",
            "model": "",
            "trust_semantic": null,
            "trust_simulate": null,
        })
        .to_string();
        let (status, body, _) = settings_call(&app, "PUT", uri, Some(reset)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["provider"], Value::Null);
        assert_eq!(body["protocol"], "openai");
        assert_eq!(body["url"], "https://example.test/v1");
        assert_eq!(body["model"], "");
        assert_eq!(body["key_configured"], true);
        assert_eq!(
            body["trust_semantic"], true,
            "default follows configured url"
        );
        assert_eq!(body["trust_simulate"], false);
        assert_eq!(
            body["overrides"],
            json!({
                "provider": false,
                "protocol": false,
                "url": true,
                "model": false,
                "key": true,
                "trust_semantic": false,
                "trust_simulate": false,
            })
        );

        // A blank key leaves the stored key alone.
        let (status, body, raw) =
            settings_call(&app, "PUT", uri, Some(json!({"key": ""}).to_string())).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["key_configured"], true);
        assert!(!raw.contains(secret));

        // Changing the URL without a key or clear_key is refused: the stored
        // key belonged to the old endpoint.
        let (status, body, _) = settings_call(
            &app,
            "PUT",
            uri,
            Some(json!({"url": "https://changed.test/v1"}).to_string()),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["error"], "key_required_for_new_url");

        // A new URL with a key is accepted.
        let (status, body, raw) = settings_call(
            &app,
            "PUT",
            uri,
            Some(json!({"url": "https://changed.test/v1", "key": "second-secret"}).to_string()),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["url"], "https://changed.test/v1");
        assert_eq!(body["key_configured"], true);
        assert!(!raw.contains("second-secret"));

        // clear_key is an explicit keyless choice; the file holds an empty key.
        let (status, body, _) = settings_call(
            &app,
            "PUT",
            uri,
            Some(json!({"url": "https://keyless.test/v1", "clear_key": true}).to_string()),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["url"], "https://keyless.test/v1");
        assert_eq!(body["key_configured"], false);
        assert_eq!(
            body["overrides"]["key"], true,
            "clear_key leaves the key field in the file"
        );
        let raw_file: Value =
            serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(raw_file["llm_key"], "");

        // null url/model removes those file overrides.
        let (status, body, _) = settings_call(
            &app,
            "PUT",
            uri,
            Some(json!({"url": null, "model": null, "clear_key": true}).to_string()),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["overrides"]["url"], false);
        assert_eq!(body["overrides"]["model"], false);
        assert_eq!(body["overrides"]["key"], true);
        assert_eq!(body["url"], "");
        assert_eq!(body["model"], "");

        // The interval written earlier (or later) shares the file and survives.
        let (status, _, _) = settings_call(
            &app,
            "PUT",
            "/api/v1/settings/evolution-interval",
            Some(json!({"minutes": 9}).to_string()),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (status, _, _) =
            settings_call(&app, "PUT", uri, Some(json!({"model": "m2"}).to_string())).await;
        assert_eq!(status, StatusCode::OK);
        let raw_file: Value =
            serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(raw_file["evolve_interval_minutes"], 9);
        assert_eq!(raw_file["llm_model"], "m2");

        for bad in [
            json!({"protocol": "bedrock"}),
            json!({"protocol": 5}),
            json!({"provider": "unknown-provider"}),
            json!({"provider": 7}),
            json!({"url": "ftp://example.test"}),
            json!({"url": 5}),
            json!({"model": 5}),
            json!({"key": null}),
            json!({"key": 5}),
            json!({"clear_key": "yes"}),
            json!({"trust_semantic": "yes"}),
            json!({"trust_simulate": 1}),
            json!({"minutes": 15}),
            json!([]),
        ] {
            let (status, body, _) = settings_call(&app, "PUT", uri, Some(bad.to_string())).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");
            assert!(body["error"].is_string(), "{body}");
        }
        let (status, _, _) = settings_call(&app, "PUT", uri, Some("not json".into())).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let raw_file: Value =
            serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(raw_file["llm_model"], "m2", "rejected PUTs write nothing");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn llm_settings_test_endpoint_reports_ok_failure_and_not_configured() {
        let _guard = LLM_SETTINGS_LOCK.lock().await;
        clear_llm_settings_env();
        let dir = std::env::temp_dir().join(crate::store::mint_id("settings_route", "llm_test"));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("index.db");
        crate::index::open(&db).unwrap();
        let mut cfg = Config::from_env();
        cfg.legacy_store = Some(dir.join("store.db"));
        cfg.evolution_root = dir.join("evolution");
        cfg.llm_url.clear();
        cfg.llm_model.clear();
        cfg.llm_key.clear();
        let app = router(cfg, db);
        let test_uri = "/api/v1/settings/llm/test";
        let uri = "/api/v1/settings/llm";

        let (status, body, _) = settings_call(&app, "POST", test_uri, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, json!({"ok": false, "error": "not configured"}));

        // Local OpenAI-compatible endpoint: ok with a latency.
        let url = serve_once(http_reply(
            200,
            r#"{"choices":[{"message":{"role":"assistant","content":"OK"}}]}"#,
        ));
        let (status, _, _) = settings_call(
            &app,
            "PUT",
            uri,
            Some(json!({"url": url, "model": "test-model", "key": "test-secret-key"}).to_string()),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (status, body, raw) = settings_call(&app, "POST", test_uri, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["ok"], true, "{body}");
        assert!(body["latency_ms"].is_u64(), "{body}");
        assert!(!raw.contains("test-secret-key"));

        // Endpoint answers 401 and echoes the key in its body: the error must
        // not carry it back.
        let leak = "leak-secret-key";
        let bad_url = serve_once(http_reply(401, &format!("bad key {leak}")));
        let (status, _, _) = settings_call(
            &app,
            "PUT",
            uri,
            Some(json!({"url": bad_url, "model": "m", "key": leak}).to_string()),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (status, body, raw) = settings_call(&app, "POST", test_uri, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["ok"], false, "{body}");
        assert!(body["error"].is_string(), "{body}");
        assert!(!raw.contains(leak), "error leaked the key: {raw}");

        // Unreachable endpoint fails without a key.
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let closed_addr = closed.local_addr().unwrap();
        drop(closed);
        let (status, _, _) = settings_call(
            &app,
            "PUT",
            uri,
            Some(
                json!({"url": format!("http://{closed_addr}"), "model": "m", "clear_key": true})
                    .to_string(),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (status, body, _) = settings_call(&app, "POST", test_uri, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["ok"], false, "{body}");
        assert!(body["error"].is_string(), "{body}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[allow(clippy::too_many_arguments)]
    fn insert_test_skill(
        conn: &Connection,
        id: &str,
        name: &str,
        active: i64,
        generation: i64,
        origin: &str,
        trust: &str,
        selections: i64,
        completions: i64,
        updated: &str,
    ) {
        conn.execute(
            "INSERT INTO skill_records \
             (skill_id, name, description, is_active, lineage_origin, lineage_generation, \
              trust_state, total_selections, total_completions, lineage_created_at, \
              first_seen, last_updated) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10, ?10)",
            rusqlite::params![
                id,
                name,
                format!("description for {name}"),
                active,
                origin,
                generation,
                trust,
                selections,
                completions,
                updated
            ],
        )
        .unwrap();
    }

    fn add_test_tag(conn: &Connection, skill_id: &str, tag: &str) {
        conn.execute(
            "INSERT INTO skill_tags (skill_id, tag) VALUES (?1, ?2)",
            rusqlite::params![skill_id, tag],
        )
        .unwrap();
    }

    fn add_test_parent(conn: &Connection, skill_id: &str, parent_skill_id: &str) {
        conn.execute(
            "INSERT INTO skill_lineage_parents (skill_id, parent_skill_id) VALUES (?1, ?2)",
            rusqlite::params![skill_id, parent_skill_id],
        )
        .unwrap();
    }

    async fn get_json(app: &Router, uri: &str) -> (StatusCode, Value) {
        let request = Request::builder().uri(uri).body(Body::empty()).unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let value = serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| json!({"raw": String::from_utf8_lossy(&bytes).into_owned()}));
        (status, value)
    }

    fn class_test_app() -> (std::path::PathBuf, Router) {
        let dir = std::env::temp_dir().join(crate::store::mint_id("skill_classes", "route"));
        std::fs::create_dir_all(&dir).unwrap();
        let legacy = dir.join("store.db");
        crate::schema::init_store(&legacy).unwrap();
        {
            let conn = Connection::open(&legacy).unwrap();
            insert_test_skill(
                &conn,
                "s-root",
                "alpha root",
                0,
                0,
                "imported",
                "trusted",
                10,
                5,
                "2026-01-01T00:00:00",
            );
            insert_test_skill(
                &conn,
                "s-child",
                "Beta Child",
                1,
                1,
                "evolved",
                "provisional",
                20,
                15,
                "2026-02-01T00:00:00",
            );
            insert_test_skill(
                &conn,
                "s-grand",
                "Gamma Grand",
                1,
                2,
                "evolved",
                "trusted",
                4,
                4,
                "2026-03-01T00:00:00",
            );
            add_test_parent(&conn, "s-child", "s-root");
            add_test_parent(&conn, "s-grand", "s-child");
            // Parent node missing from skill_records: ignored.
            add_test_parent(&conn, "s-root", "ghost");
            add_test_tag(&conn, "s-root", "shared");
            add_test_tag(&conn, "s-root", "root-tag");
            add_test_tag(&conn, "s-child", "shared");
            add_test_tag(&conn, "s-child", "child-tag");
            add_test_tag(&conn, "s-grand", "grand-tag");

            insert_test_skill(
                &conn,
                "p-one",
                "zeta one",
                0,
                0,
                "imported",
                "trusted",
                5,
                5,
                "2026-04-01T00:00:00",
            );
            insert_test_skill(
                &conn,
                "p-two",
                "zeta two",
                1,
                1,
                "evolved",
                "trusted",
                10,
                5,
                "2026-02-20T00:00:00",
            );
            add_test_parent(&conn, "p-two", "p-one");
            add_test_tag(&conn, "p-one", "t");
            add_test_tag(&conn, "p-two", "t2");

            insert_test_skill(
                &conn,
                "solo",
                "Solo Skill",
                1,
                0,
                "imported",
                "trusted",
                5,
                1,
                "2026-02-15T00:00:00",
            );
        }
        let db = dir.join("index.db");
        crate::index::open(&db).unwrap();
        let mut cfg = Config::from_env();
        cfg.legacy_store = Some(legacy);
        (dir.clone(), router(cfg, db))
    }

    #[tokio::test]
    async fn skill_classes_components_metrics_query_sort_and_pagination() {
        let (dir, app) = class_test_app();

        let (status, body) = get_json(&app, "/api/v1/skills/classes").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let items = body["items"].as_array().unwrap();
        assert_eq!(body["count"], 3, "{body}");
        assert_eq!(body["total"], 3, "{body}");
        assert_eq!(body["limit"], 50, "{body}");
        assert_eq!(body["offset"], 0, "{body}");
        let ids: Vec<&str> = items
            .iter()
            .map(|item| item["class_id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, vec!["s-grand", "p-two", "solo"], "{body}");

        let chain = &items[0];
        assert_eq!(chain["representative"]["skill_id"], "s-grand");
        assert_eq!(
            chain["representative"]["parent_skill_ids"],
            json!(["s-child"])
        );
        assert_eq!(chain["representative"]["score"], 100.0);
        assert_eq!(chain["representative"]["trust_state"], "trusted");
        assert_eq!(chain["version_count"], 3);
        assert_eq!(chain["active_count"], 2);
        assert_eq!(chain["best_score"], 100.0);
        assert_eq!(chain["average_score"], 75.0);
        assert_eq!(chain["latest_updated"], "2026-03-01T00:00:00");
        assert_eq!(chain["origins"], json!(["evolved", "imported"]));
        assert_eq!(
            chain["tags"],
            json!(["child-tag", "grand-tag", "root-tag", "shared"])
        );
        assert_eq!(chain["total_selections"], 34);
        assert_eq!(chain["trust_uniform"], false);

        let pair = &items[1];
        assert_eq!(pair["class_id"], "p-two");
        assert_eq!(pair["version_count"], 2);
        assert_eq!(pair["active_count"], 1);
        assert_eq!(pair["best_score"], 100.0);
        assert_eq!(pair["average_score"], 75.0);
        assert_eq!(pair["latest_updated"], "2026-04-01T00:00:00");
        assert_eq!(pair["origins"], json!(["evolved", "imported"]));
        assert_eq!(pair["tags"], json!(["t", "t2"]));
        assert_eq!(pair["total_selections"], 15);
        assert_eq!(pair["trust_uniform"], true);

        // Query matches one child version and returns the whole class.
        let (status, body) = get_json(&app, "/api/v1/skills/classes?query=CHILD").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["total"], 1, "{body}");
        let items = body["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["class_id"], "s-grand");
        assert_eq!(items[0]["version_count"], 3);
        assert_eq!(items[0]["best_score"], 100.0);
        assert_eq!(items[0]["total_selections"], 34);

        // Query by tag of the root returns the class too.
        let (status, body) = get_json(&app, "/api/v1/skills/classes?query=root-tag").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["total"], 1, "{body}");
        assert_eq!(body["items"][0]["class_id"], "s-grand");

        let (status, body) = get_json(&app, "/api/v1/skills/classes?query=no-such-skill").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["items"], json!([]));
        assert_eq!(body["count"], 0);
        assert_eq!(body["total"], 0);

        // Sort orders.
        let (_, body) = get_json(&app, "/api/v1/skills/classes?sort=updated").await;
        let ids: Vec<&str> = body["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["class_id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, vec!["p-two", "s-grand", "solo"], "{body}");

        let (_, body) = get_json(&app, "/api/v1/skills/classes?sort=name").await;
        let ids: Vec<&str> = body["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["class_id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, vec!["s-grand", "solo", "p-two"], "{body}");

        // Pagination: total counts all filtered classes, count the page.
        let (status, body) = get_json(&app, "/api/v1/skills/classes?limit=1&offset=1").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["count"], 1, "{body}");
        assert_eq!(body["total"], 3, "{body}");
        assert_eq!(body["limit"], 1, "{body}");
        assert_eq!(body["offset"], 1, "{body}");
        assert_eq!(body["items"][0]["class_id"], "p-two");

        // Out-of-range values clamp; non-numeric values are 400.
        let (status, body) = get_json(&app, "/api/v1/skills/classes?limit=0&offset=-3").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["limit"], 1, "{body}");
        assert_eq!(body["offset"], 0, "{body}");
        let (status, body) = get_json(&app, "/api/v1/skills/classes?limit=9999").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["limit"], 200, "{body}");
        let (status, body) = get_json(&app, "/api/v1/skills/classes?limit=abc").await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert!(body["error"].is_string(), "{body}");
        let (status, body) = get_json(&app, "/api/v1/skills/classes?offset=nope").await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert!(body["error"].is_string(), "{body}");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn skill_stats_reports_total_classes_and_scored_skills() {
        let dir = std::env::temp_dir().join(crate::store::mint_id("skills_stats", "route"));
        std::fs::create_dir_all(&dir).unwrap();
        let legacy = dir.join("store.db");
        crate::schema::init_store(&legacy).unwrap();
        {
            let conn = Connection::open(&legacy).unwrap();
            insert_test_skill(
                &conn,
                "one",
                "one",
                1,
                0,
                "imported",
                "trusted",
                5,
                2,
                "2026-01-01T00:00:00",
            );
            insert_test_skill(
                &conn,
                "two",
                "two",
                1,
                1,
                "evolved",
                "trusted",
                0,
                0,
                "2026-01-02T00:00:00",
            );
            add_test_parent(&conn, "two", "one");
            insert_test_skill(
                &conn,
                "idle",
                "idle",
                1,
                0,
                "imported",
                "trusted",
                0,
                0,
                "2026-01-03T00:00:00",
            );
        }
        let db = dir.join("index.db");
        crate::index::open(&db).unwrap();
        let mut cfg = Config::from_env();
        cfg.legacy_store = Some(legacy);
        let app = router(cfg, db);

        let (status, body) = get_json(&app, "/api/v1/skills/stats").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["total_skills"], 3, "{body}");
        assert_eq!(body["total_classes"], 2, "{body}");
        assert_eq!(body["scored_skills"], 1, "{body}");
        // Existing keys remain.
        assert!(body["average_score"].is_number(), "{body}");
        assert!(body["top_by_effective_rate"].is_array(), "{body}");
        assert!(body["by_origin"].is_object(), "{body}");

        std::fs::remove_dir_all(&dir).ok();
    }

    fn write_workflow_fixture(dir: &FsPath, metadata: Value, trajectory: Option<&[Value]>) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("metadata.json"), metadata.to_string()).unwrap();
        if let Some(steps) = trajectory {
            let mut text = String::new();
            for step in steps {
                text.push_str(&step.to_string());
                text.push('\n');
            }
            std::fs::write(dir.join("traj.jsonl"), text).unwrap();
        }
    }

    #[test]
    fn workflow_summary_separates_recorded_status_and_measured_step_statistics() {
        let dir = std::env::temp_dir().join(crate::store::mint_id("wf_stats", "summary"));
        let root = dir.join("root");
        let recorded = root.join("recorded_only");
        write_workflow_fixture(
            &recorded,
            json!({
                "task_id": "task_recorded",
                "task_name": "recorded only",
                "execution_outcome": {"status": "success"},
                "start_time": "2026-12-01T10:00:00",
                "end_time": "2026-12-01T10:01:00",
            }),
            None,
        );
        let session = load_session(&recorded);
        let summary = summary_value(&recorded, std::slice::from_ref(&root), &dir, &session);
        assert_eq!(summary["status"], "success");
        assert_eq!(summary["recorded_status"], "success");
        assert_eq!(summary["statistics_measured"], false);
        assert_eq!(
            summary["step_statistics"],
            json!({
                "available": false,
                "total_steps": 0,
                "success_count": 0,
                "success_rate": null,
            })
        );
        assert_eq!(summary["total_steps"], 0);
        assert_eq!(summary["success_count"], 0);

        let measured = root.join("measured");
        let steps = vec![
            json!({"tool": "bash", "backend": "local", "result": {"status": "success"}}),
            json!({"tool": "bash", "backend": "local", "result": {"status": "success"}}),
            json!({"tool": "read", "backend": "local", "result": {"status": "success"}}),
            json!({"tool": "read", "backend": "local", "result": {"status": "error"}}),
        ];
        write_workflow_fixture(
            &measured,
            json!({
                "task_id": "task_measured",
                "task_name": "measured",
                "execution_outcome": {"status": "partial"},
            }),
            Some(&steps),
        );
        let session = load_session(&measured);
        let summary = summary_value(&measured, std::slice::from_ref(&root), &dir, &session);
        assert_eq!(summary["recorded_status"], "partial");
        assert_eq!(summary["statistics_measured"], true);
        assert_eq!(summary["step_statistics"]["available"], true);
        assert_eq!(summary["step_statistics"]["total_steps"], 4);
        assert_eq!(summary["step_statistics"]["success_count"], 3);
        assert_eq!(summary["step_statistics"]["success_rate"], 0.75);
        // Existing derived fields stay in place for compatibility.
        assert_eq!(summary["status"], "partial");
        assert_eq!(summary["total_steps"], 4);
        assert_eq!(summary["success_count"], 3);
        assert_eq!(summary["success_rate"], 0.75);

        // No recorded outcome at all: recorded_status is null, not the derived one.
        let unknown = root.join("no_outcome");
        write_workflow_fixture(&unknown, json!({"task_id": "task_unknown"}), None);
        let session = load_session(&unknown);
        let summary = summary_value(&unknown, std::slice::from_ref(&root), &dir, &session);
        assert_eq!(summary["recorded_status"], Value::Null);
        assert_eq!(summary["statistics_measured"], false);
        assert_eq!(summary["status"], "unknown");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn health_and_overview_report_checked_at_and_measured_workflow_stats() {
        let dir = std::env::temp_dir().join(crate::store::mint_id("wf_overview", "stats"));
        let root = dir.join("root");
        let unmeasured = root.join("unmeasured");
        write_workflow_fixture(
            &unmeasured,
            json!({
                "task_id": "task_unmeasured",
                "task_name": "unmeasured",
                "execution_outcome": {"status": "success"},
            }),
            None,
        );
        let measured = root.join("measured");
        write_workflow_fixture(
            &measured,
            json!({
                "task_id": "task_measured",
                "task_name": "measured",
                "execution_outcome": {"status": "success"},
            }),
            Some(&[
                json!({"result": {"status": "success"}}),
                json!({"result": {"status": "success"}}),
                json!({"result": {"status": "success"}}),
                json!({"result": {"status": "error"}}),
            ]),
        );
        let legacy = dir.join("store.db");
        crate::schema::init_store(&legacy).unwrap();
        let db = dir.join("index.db");
        crate::index::open(&db).unwrap();
        let mut cfg = Config::from_env();
        cfg.legacy_store = Some(legacy.clone());
        let state = Arc::new(AppState {
            legacy: Some(legacy),
            evidence: dir.join("evidence.db"),
            dist: None,
            roots: vec![root],
            project_root: dir.clone(),
            index_db: db,
            cfg,
            auth: None,
        });

        let Json(health_body) = health(State(state.clone())).await.ok().unwrap();
        let checked_at = health_body["checked_at"].as_str().unwrap();
        assert!(checked_at.ends_with('Z'), "{health_body}");
        assert!(ts_micros(checked_at).is_some(), "{health_body}");
        assert_eq!(health_body["status"], "ok");

        let response = overview(State(state.clone())).await.ok().unwrap();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        let checked_at = body["health"]["checked_at"].as_str().unwrap();
        assert!(checked_at.ends_with('Z'), "{body}");
        assert!(ts_micros(checked_at).is_some(), "{body}");
        assert_eq!(body["workflows"]["measured_count"], 1, "{body}");
        assert_eq!(
            body["workflows"]["average_step_success_rate"], 0.75,
            "{body}"
        );
        assert_eq!(body["workflows"]["average_success_rate"], 37.5, "{body}");
        let recent = body["workflows"]["recent"].as_array().unwrap();
        let measured_item = recent
            .iter()
            .find(|item| item["task_id"] == "task_measured")
            .unwrap();
        assert_eq!(measured_item["statistics_measured"], true);
        assert_eq!(measured_item["step_statistics"]["success_rate"], 0.75);
        let unmeasured_item = recent
            .iter()
            .find(|item| item["task_id"] == "task_unmeasured")
            .unwrap();
        assert_eq!(unmeasured_item["recorded_status"], "success");
        assert_eq!(unmeasured_item["statistics_measured"], false);
        assert_eq!(unmeasured_item["step_statistics"]["available"], false);
        assert_eq!(
            unmeasured_item["step_statistics"]["success_rate"],
            Value::Null
        );

        // No measured runs: average is null, not 0.
        let empty_state = Arc::new(AppState {
            legacy: state.legacy.clone(),
            evidence: state.evidence.clone(),
            dist: None,
            roots: Vec::new(),
            project_root: dir.clone(),
            index_db: state.index_db.clone(),
            cfg: state.cfg.clone(),
            auth: None,
        });
        let response = overview(State(empty_state)).await.ok().unwrap();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["workflows"]["measured_count"], 0, "{body}");
        assert_eq!(
            body["workflows"]["average_step_success_rate"],
            Value::Null,
            "{body}"
        );

        std::fs::remove_dir_all(&dir).ok();
    }
}
