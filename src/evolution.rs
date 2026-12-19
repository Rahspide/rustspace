//! Evolution intake: the analyzer's suggestion list becomes a durable,
//! idempotent triage record.
//!
//! The chain is the spec's (§9-§11): trigger job → frozen packet → decision →
//! admission → candidate. This module stops at the candidate row; authoring,
//! validation and commit are the next step and are deliberately absent.
//!
//! `execution_analyses` lives in `skillrouter.db`, everything downstream in
//! `evidence.db`, so `drain` takes both stores. One transaction per task: a
//! crash leaves the task's checkpoint unwritten and the next drain redoes it.
//!
//! Idempotency is two-layered, as in the engine: `trigger_jobs.idempotency_key`
//! is unique per `analysis:task_finished:<session>:<task>`, and a
//! `trigger_checkpoints` row `analysis_intake:<session>:<task>` marks the task
//! consumed so a second drain adds no candidate rows.
//!
//! `session` has no column in this crate's stores; it is `RUSTSPACE_SESSION_ID`
//! when the caller exported it, else the literal `local`.

use crate::analysis::ANALYZER;
use crate::config::{Config, LlmProtocol, env_var};
use crate::store::{Store, sha256_hex, stamp_iso};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value, json};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Packet profile the ANALYSIS trigger uses (`policies.py`).
pub const PROFILE: &str = "analysis_current_task";
pub const SUBPROFILE: &str = "task_finished";

/// Default wait between `evolve --auto --watch` passes, in minutes.
/// `RUSTSPACE_EVOLVE_INTERVAL_MINUTES` overrides it.
pub const EVOLVE_INTERVAL_MINUTES: i64 = 30;

/// Upper bound for `RUSTSPACE_EVOLVE_INTERVAL_MINUTES`: one year in minutes.
/// Anything above is treated like junk and falls back to the default.
pub const EVOLVE_INTERVAL_MAX_MINUTES: i64 = 525_600;

/// How often `evolve --auto --watch` repeats its pass. The order is the
/// settings file (`<evolution_root>/../rustspace-settings.json`), then
/// `RUSTSPACE_EVOLVE_INTERVAL_MINUTES`, then [`EVOLVE_INTERVAL_MINUTES`].
/// Any level that is not an integer in `1..=EVOLVE_INTERVAL_MAX_MINUTES` is
/// skipped.
pub fn evolve_interval(cfg: &Config) -> EvolveInterval {
    let path = settings_path(&cfg.evolution_root);
    let from_file = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|value| {
            value
                .get("evolve_interval_minutes")
                .and_then(serde_json::Value::as_i64)
        })
        .filter(|minutes| valid_interval(*minutes));
    if let Some(minutes) = from_file {
        return EvolveInterval {
            minutes,
            source: IntervalSource::File,
        };
    }
    if let Some(minutes) = evolve_interval_minutes_of(env_var("EVOLVE_INTERVAL_MINUTES").as_deref())
    {
        return EvolveInterval {
            minutes,
            source: IntervalSource::Env,
        };
    }
    EvolveInterval {
        minutes: EVOLVE_INTERVAL_MINUTES,
        source: IntervalSource::Default,
    }
}

/// Minutes only, for the watch loop.
pub fn evolve_interval_minutes(cfg: &Config) -> i64 {
    evolve_interval(cfg).minutes
}

fn valid_interval(minutes: i64) -> bool {
    (1..=EVOLVE_INTERVAL_MAX_MINUTES).contains(&minutes)
}

/// Env level: `None` when the raw text is not a valid interval.
fn evolve_interval_minutes_of(raw: Option<&str>) -> Option<i64> {
    raw.and_then(|value| value.trim().parse::<i64>().ok())
        .filter(|minutes| valid_interval(*minutes))
}

/// Where the dashboard and the watch loop keep the setting:
/// sibling of `evolution_root` (`/data/openspace/evolution` →
/// `/data/openspace/rustspace-settings.json`).
pub fn settings_path(evolution_root: &Path) -> PathBuf {
    evolution_root
        .parent()
        .unwrap_or(evolution_root)
        .join("rustspace-settings.json")
}

/// The settings file as a JSON object; a missing, unreadable or non-object
/// file reads as empty. Callers only touch their own keys, so fields written
/// by another feature (or a newer binary) survive.
fn read_settings_map(path: &Path) -> Map<String, Value> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| match value {
            Value::Object(map) => Some(map),
            _ => None,
        })
        .unwrap_or_default()
}

/// Write the whole settings map atomically: temp file in the same directory
/// (0600, it may hold an API key; showing up on disk only after the rename),
/// then rename. Creates the parent directory if needed.
fn write_settings_map(path: &Path, map: &Map<String, Value>) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(
        ".rustspace-settings-{}-{}.tmp",
        std::process::id(),
        crate::store::mint_id("w", "settings")
    ));
    let body = Value::Object(map.clone()).to_string();
    let result = std::fs::write(&tmp, body)
        .and_then(|()| set_private_permissions(&tmp))
        .and_then(|()| std::fs::rename(&tmp, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[cfg(unix)]
fn set_private_permissions(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
}

#[cfg(not(unix))]
fn set_private_permissions(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

/// Write `{"evolve_interval_minutes": N}` atomically, keeping every other
/// field already in the file.
pub fn write_evolve_interval(path: &Path, minutes: i64) -> std::io::Result<()> {
    if !valid_interval(minutes) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("minutes must be between 1 and {EVOLVE_INTERVAL_MAX_MINUTES}"),
        ));
    }
    let mut map = read_settings_map(path);
    map.insert("evolve_interval_minutes".into(), json!(minutes));
    write_settings_map(path, &map)
}

// ---------------------------------------------------------------------------
// Curator LLM settings: stored in the same file, resolved file -> env ->
// default on every read so a dashboard change applies without a restart.
// ---------------------------------------------------------------------------

/// Providers the dashboard may store as `llm_provider`.
pub const LLM_PROVIDERS: [&str; 15] = [
    "openai",
    "anthropic",
    "gemini",
    "mistral",
    "deepseek",
    "openrouter",
    "groq",
    "xai",
    "together",
    "fireworks",
    "ollama",
    "lmstudio",
    "vllm",
    "llamacpp",
    "custom",
];

/// A partial update of the LLM section. `None` = leave the file field alone;
/// `Some(None)` = remove the override (fall back to env/default);
/// `Some(Some(v))` = write `v`.
#[derive(Clone, Default)]
pub struct LlmSettingsPatch {
    pub provider: Option<Option<String>>,
    pub protocol: Option<Option<String>>,
    pub url: Option<Option<String>>,
    pub model: Option<Option<String>>,
    /// Non-empty key to store; `None` (or a blank value) leaves it alone.
    pub key: Option<String>,
    /// Remove a key previously stored in the settings file.
    pub clear_key: bool,
    pub trust_semantic: Option<Option<bool>>,
    pub trust_simulate: Option<Option<bool>>,
}

impl std::fmt::Debug for LlmSettingsPatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LlmSettingsPatch")
            .field("provider", &self.provider)
            .field("protocol", &self.protocol)
            .field("url", &self.url)
            .field("model", &self.model)
            .field("key", &self.key.as_ref().map(|_| "<redacted>".to_string()))
            .field("clear_key", &self.clear_key)
            .field("trust_semantic", &self.trust_semantic)
            .field("trust_simulate", &self.trust_simulate)
            .finish()
    }
}

fn set_or_remove(map: &mut Map<String, Value>, key: &str, patch: &Option<Option<String>>) {
    match patch {
        None => {}
        Some(None) => {
            map.remove(key);
        }
        Some(Some(value)) => {
            map.insert(key.into(), json!(value));
        }
    }
}

fn set_or_remove_bool(map: &mut Map<String, Value>, key: &str, patch: &Option<Option<bool>>) {
    match patch {
        None => {}
        Some(None) => {
            map.remove(key);
        }
        Some(Some(value)) => {
            map.insert(key.into(), json!(value));
        }
    }
}

#[derive(Debug)]
pub enum LlmPatchError {
    /// The effective URL changed without a new key or an explicit keyless
    /// choice: the stored key belonged to the old endpoint.
    KeyRequiredForNewUrl,
    Io(std::io::Error),
}

impl std::fmt::Display for LlmPatchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::KeyRequiredForNewUrl => write!(f, "key_required_for_new_url"),
            Self::Io(error) => write!(f, "{error}"),
        }
    }
}

fn normalized_url(url: &str) -> &str {
    url.trim().trim_end_matches('/')
}

/// Effective URL after the patch: the patched value, the patched reset (env
/// fallback) or the current effective value when the patch leaves it alone.
fn patched_url(cfg: &Config, patch: &LlmSettingsPatch) -> String {
    match &patch.url {
        Some(Some(url)) => url.clone(),
        Some(None) => cfg.llm_url.trim().trim_end_matches('/').to_string(),
        None => effective_llm(cfg).url,
    }
}

/// Merge a validated patch into the settings file, keeping interval and other
/// sibling fields, and write it atomically with mode 0600. Changing the
/// effective URL demands a new key or `clear_key` in the same patch.
pub fn apply_llm_patch(
    cfg: &Config,
    path: &Path,
    patch: &LlmSettingsPatch,
) -> Result<(), LlmPatchError> {
    let old_url = effective_llm(cfg).url;
    let new_url = patched_url(cfg, patch);
    let has_key = patch
        .key
        .as_deref()
        .map(str::trim)
        .is_some_and(|key| !key.is_empty());
    if normalized_url(&old_url) != normalized_url(&new_url) && !has_key && !patch.clear_key {
        return Err(LlmPatchError::KeyRequiredForNewUrl);
    }
    let mut map = read_settings_map(path);
    set_or_remove(&mut map, "llm_provider", &patch.provider);
    set_or_remove(&mut map, "llm_protocol", &patch.protocol);
    set_or_remove(&mut map, "llm_url", &patch.url);
    set_or_remove(&mut map, "llm_model", &patch.model);
    if patch.clear_key {
        // Explicit keyless choice: keep an empty field so env fallback cannot
        // bring the old key back.
        map.insert("llm_key".into(), json!(""));
    }
    if let Some(key) = patch
        .key
        .as_deref()
        .map(str::trim)
        .filter(|key| !key.is_empty())
    {
        map.insert("llm_key".into(), json!(key));
    }
    set_or_remove_bool(&mut map, "trust_semantic", &patch.trust_semantic);
    set_or_remove_bool(&mut map, "trust_simulate", &patch.trust_simulate);
    write_settings_map(path, &map).map_err(LlmPatchError::Io)
}

fn file_string(map: &Map<String, Value>, key: &str) -> Option<String> {
    map.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn env_bool(name: &'static str) -> Option<bool> {
    env_var(name).and_then(|raw| match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    })
}

fn semantic_override(map: &Map<String, Value>) -> Option<bool> {
    map.get("trust_semantic")
        .and_then(Value::as_bool)
        .or_else(|| env_bool("TRUST_SEMANTIC"))
}

fn simulate_override(map: &Map<String, Value>) -> Option<bool> {
    map.get("trust_simulate")
        .and_then(Value::as_bool)
        .or_else(|| env_bool("TRUST_SIMULATE"))
}

/// Effective curator LLM configuration: non-empty settings-file fields, then
/// env (`RUSTSPACE_LLM_*` via [`Config`]), then defaults. `Debug` never shows
/// the key.
#[derive(Clone, PartialEq, Eq)]
pub struct EffectiveLlm {
    pub provider: Option<String>,
    pub protocol: LlmProtocol,
    pub url: String,
    pub model: String,
    key: String,
    /// Effective trust gate flag: file bool -> env -> on when an LLM url is
    /// configured.
    pub trust_semantic: bool,
    /// Effective simulation flag: file bool -> env -> off.
    pub trust_simulate: bool,
}

impl EffectiveLlm {
    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn key_configured(&self) -> bool {
        !self.key.trim().is_empty()
    }
}

impl std::fmt::Debug for EffectiveLlm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EffectiveLlm")
            .field("provider", &self.provider)
            .field("protocol", &self.protocol)
            .field("url", &self.url)
            .field("model", &self.model)
            .field("key", &self.key_configured().then_some("<redacted>"))
            .field("trust_semantic", &self.trust_semantic)
            .field("trust_simulate", &self.trust_simulate)
            .finish()
    }
}

/// Resolve the curator LLM settings from the file, env and defaults.
pub fn effective_llm(cfg: &Config) -> EffectiveLlm {
    let map = read_settings_map(&settings_path(&cfg.evolution_root));
    let provider = file_string(&map, "llm_provider").or_else(|| env_string("LLM_PROVIDER"));
    let protocol = match file_string(&map, "llm_protocol").as_deref() {
        Some("anthropic") => LlmProtocol::Anthropic,
        Some("openai") => LlmProtocol::Openai,
        _ => cfg.llm_protocol,
    };
    let url = file_string(&map, "llm_url")
        .unwrap_or_else(|| cfg.llm_url.trim().trim_end_matches('/').to_string());
    let model = file_string(&map, "llm_model").unwrap_or_else(|| cfg.llm_model.trim().to_string());
    // A present `llm_key` (even the empty string written by `clear_key`)
    // decides the key; env only applies when the file has no key field.
    let key = match map.get("llm_key") {
        Some(value) => value.as_str().unwrap_or("").trim().to_string(),
        None => cfg.llm_key.clone(),
    };
    let configured = !url.trim().is_empty();
    let trust_semantic = semantic_override(&map).unwrap_or(configured);
    let trust_simulate = simulate_override(&map).unwrap_or(false);
    EffectiveLlm {
        provider,
        protocol,
        url,
        model,
        key,
        trust_semantic,
        trust_simulate,
    }
}

fn env_string(name: &'static str) -> Option<String> {
    env_var(name)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// Which curator LLM fields the settings file itself decides. Mirrors the
/// resolution in [`effective_llm`]: `key` is true when the file has an
/// `llm_key` field, including the empty string written by `clear_key`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct LlmOverrides {
    pub provider: bool,
    pub protocol: bool,
    pub url: bool,
    pub model: bool,
    pub key: bool,
    pub trust_semantic: bool,
    pub trust_simulate: bool,
}

/// File-level overrides of the effective curator LLM settings.
pub fn llm_overrides(cfg: &Config) -> LlmOverrides {
    let map = read_settings_map(&settings_path(&cfg.evolution_root));
    LlmOverrides {
        provider: file_string(&map, "llm_provider").is_some(),
        protocol: matches!(
            file_string(&map, "llm_protocol").as_deref(),
            Some("openai" | "anthropic")
        ),
        url: file_string(&map, "llm_url").is_some(),
        model: file_string(&map, "llm_model").is_some(),
        key: map.contains_key("llm_key"),
        trust_semantic: map.get("trust_semantic").and_then(Value::as_bool).is_some(),
        trust_simulate: map.get("trust_simulate").and_then(Value::as_bool).is_some(),
    }
}

/// Explicit trust-semantic override: settings-file bool, then
/// `RUSTSPACE_TRUST_SEMANTIC`. `None` keeps the trust pass default (gate on
/// when a chat is available, fail-closed otherwise).
pub fn trust_semantic_override(cfg: &Config) -> Option<bool> {
    let map = read_settings_map(&settings_path(&cfg.evolution_root));
    semantic_override(&map)
}

/// Effective trust simulation flag: settings-file bool, then
/// `RUSTSPACE_TRUST_SIMULATE`, then off.
pub fn trust_simulate(cfg: &Config) -> bool {
    let map = read_settings_map(&settings_path(&cfg.evolution_root));
    simulate_override(&map).unwrap_or(false)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntervalSource {
    File,
    Env,
    Default,
}

impl IntervalSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Env => "env",
            Self::Default => "default",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EvolveInterval {
    pub minutes: i64,
    pub source: IntervalSource,
}

/// Sleep chunk of the watch loop: the setting is re-read at least this often.
pub const WATCH_SLEEP_CHUNK_SECS: u64 = 60;

/// Seconds left until a pass that started `elapsed_since_last_pass_secs` ago
/// is due under `minutes`; `0` means run now.
pub fn watch_remaining_secs(elapsed_since_last_pass_secs: u64, minutes: i64) -> u64 {
    let total = (minutes.clamp(1, EVOLVE_INTERVAL_MAX_MINUTES) as u64).saturating_mul(60);
    total.saturating_sub(elapsed_since_last_pass_secs)
}

/// One sleep step: `None` when the next pass is already due, else a positive
/// duration no longer than [`WATCH_SLEEP_CHUNK_SECS`] so a setting change is
/// picked up quickly and the loop cannot spin.
pub fn watch_sleep_secs(elapsed_since_last_pass_secs: u64, minutes: i64) -> Option<u64> {
    match watch_remaining_secs(elapsed_since_last_pass_secs, minutes) {
        0 => None,
        remaining => Some(remaining.min(WATCH_SLEEP_CHUNK_SECS)),
    }
}

/// Reason tags that must not split a merge key: they describe this run, not
/// the proposal (`candidates.py` `_VOLATILE_TAGS`).
pub(super) const VOLATILE_TAGS: [&str; 5] = [
    "provisional_evolution_disabled",
    "admission_candidate",
    "fix_only_mode_non_fix",
    "low_confidence",
    "candidate",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionType {
    Fix,
    Captured,
    Derived,
}

impl ActionType {
    pub fn wire(self) -> &'static str {
        match self {
            Self::Fix => "FIX",
            Self::Captured => "CAPTURED",
            Self::Derived => "DERIVED",
        }
    }

    pub(super) fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_lowercase().as_str() {
            "fix" => Some(Self::Fix),
            "captured" => Some(Self::Captured),
            "derived" => Some(Self::Derived),
            _ => None,
        }
    }
}

/// What one drain did. Counts are rows this pass actually wrote.
#[derive(Debug, Default, Clone)]
pub struct DrainReport {
    pub tasks: usize,
    pub jobs: usize,
    pub packets: usize,
    pub candidates: usize,
    pub merged: usize,
    pub rejected: usize,
    pub skipped: usize,
    /// Tasks that could not be read, or that intake left for the next drain.
    pub failed: usize,
}

/// `analysis:task_finished:<session>:<task>` — the ANALYSIS policy's key.
pub fn job_key(session: &str, task_id: &str) -> String {
    format!("analysis:task_finished:{session}:{task_id}")
}

fn session_scope() -> String {
    env_var("SESSION_ID")
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "local".into())
}

/// How many analyses the next drain would pick up: rows whose checkpoint is
/// still absent.
pub fn pending_tasks(engine: &Store, evidence: &Store, limit: usize) -> Result<usize, String> {
    let session = session_scope();
    Ok(fresh_ids(engine, evidence, &session, None, limit)?.len())
}

/// Drain every pending analysis, oldest first.
pub fn drain(engine: &Store, evidence: &Store, limit: usize) -> DrainReport {
    run(engine, evidence, None, limit)
}

/// Drain one task by id (the `report_task_result` call path).
pub fn drain_task(engine: &Store, evidence: &Store, task_id: &str) -> DrainReport {
    run(engine, evidence, Some(task_id), 1)
}

fn run(engine: &Store, evidence: &Store, task: Option<&str>, limit: usize) -> DrainReport {
    let mut report = DrainReport::default();
    let session = session_scope();
    let rows = match pending(engine, evidence, &session, task, limit) {
        Ok(rows) => rows,
        Err(error) => {
            tracing::warn!("evolution intake: cannot read analyses: {error}");
            report.failed += 1;
            return report;
        }
    };
    for analysis in rows {
        match intake(engine, evidence, &analysis, &session) {
            Ok(done) if done.skipped => report.skipped += 1,
            Ok(done) => {
                report.tasks += 1;
                report.jobs += 1;
                report.packets += 1;
                report.candidates += done.candidates;
                report.merged += done.merged;
                report.rejected += done.rejected;
            }
            Err(error) => {
                report.failed += 1;
                tracing::warn!(
                    "evolution intake: task {} left for the next drain: {error}",
                    analysis.task_id
                );
            }
        }
    }
    report
}

pub(super) struct Analysis {
    pub(super) id: i64,
    pub(super) task_id: String,
    pub(super) completed: bool,
    pub(super) note: String,
    pub(super) phase_failed: Vec<String>,
    pub(super) tool_issues: Vec<String>,
    pub(super) suggestions: Vec<Suggestion>,
}

pub(super) struct Suggestion {
    pub(super) action: ActionType,
    pub(super) targets: Vec<String>,
    pub(super) local_category_path: String,
    pub(super) direction: String,
    pub(super) contract: Option<Value>,
    /// How a DERIVED skill differs from its parent; the §10 divergence gate
    /// reads this field instead of the free-text summary.
    pub(super) divergence: String,
}

impl Suggestion {
    /// Why [`Self::parse`] refused an entry; the intake logs it instead of
    /// dropping the proposal without a trace.
    fn reject_reason(item: &Value) -> String {
        if !item.is_object() {
            return "not a JSON object".to_string();
        }
        match item.get("type").and_then(Value::as_str) {
            Some(raw) => format!("unknown type '{raw}'"),
            None => "missing type".to_string(),
        }
    }

    /// The analyzer's stored shape (`analysis::suggestion`): `type`,
    /// `target_skills`, `direction`, `divergence`, `capture_contract`,
    /// `local_category_path`.
    fn parse(item: &Value) -> Option<Self> {
        let entry = item.as_object()?;
        let action = ActionType::parse(entry.get("type").and_then(Value::as_str)?)?;
        let targets = entry
            .get("target_skills")
            .and_then(Value::as_array)
            .map(|raw| {
                raw.iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        Some(Self {
            action,
            targets,
            local_category_path: entry
                .get("local_category_path")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string(),
            direction: entry
                .get("direction")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string(),
            contract: entry
                .get("capture_contract")
                .filter(|v| v.is_object())
                .cloned(),
            divergence: entry
                .get("divergence")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string(),
        })
    }
}

/// The task ids one drain would take: unconsumed analyses, oldest first,
/// capped at `limit` **after** the checkpoint dedupe. The rows that already
/// have a checkpoint are dropped before the cap, so a long history cannot push
/// fresh rows out of a small drain.
fn fresh_ids(
    engine: &Store,
    evidence: &Store,
    session: &str,
    task: Option<&str>,
    limit: usize,
) -> Result<Vec<i64>, String> {
    let consumed = consumed_tasks(evidence, session)?;
    let conn = engine.connect().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare(
            "SELECT id, task_id FROM execution_analyses
              WHERE candidate_for_evolution = 1
                AND analyzed_by = ?1
                AND (?2 IS NULL OR task_id = ?2)
              ORDER BY id",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![ANALYZER, task], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })
        .map_err(|e| e.to_string())?;
    let mut ids = Vec::new();
    for row in rows {
        let (id, task_id) = row.map_err(|e| e.to_string())?;
        if consumed.contains(&task_id) {
            continue;
        }
        ids.push(id);
        if ids.len() == limit {
            break;
        }
    }
    Ok(ids)
}

/// Task ids this session already drained: one checkpoint row per task, written
/// with the packet.
fn consumed_tasks(evidence: &Store, session: &str) -> Result<HashSet<String>, String> {
    let conn = evidence.connect().map_err(|e| e.to_string())?;
    let prefix = format!("analysis_intake:{session}:");
    let mut stmt = conn
        .prepare(
            "SELECT checkpoint_name FROM trigger_checkpoints
              WHERE substr(checkpoint_name, 1, length(?1)) = ?1",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([&prefix], |r| r.get::<_, String>(0))
        .map_err(|e| e.to_string())?;
    let mut tasks = HashSet::new();
    for row in rows {
        let name = row.map_err(|e| e.to_string())?;
        if let Some(task_id) = name.strip_prefix(&prefix) {
            tasks.insert(task_id.to_string());
        }
    }
    Ok(tasks)
}

fn pending(
    engine: &Store,
    evidence: &Store,
    session: &str,
    task: Option<&str>,
    limit: usize,
) -> Result<Vec<Analysis>, String> {
    let ids = fresh_ids(engine, evidence, session, task, limit)?;
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let conn = engine.connect().map_err(|e| e.to_string())?;
    let marks = vec!["?"; ids.len()].join(", ");
    let sql = format!(
        "SELECT id, task_id, task_completed, execution_note,
                skill_phase_failed_skill_ids, tool_issues, evolution_suggestions
           FROM execution_analyses
          WHERE id IN ({marks})
          ORDER BY id"
    );
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(&ids), |r| {
            let task_id: String = r.get(1)?;
            let raw: String = r.get(6)?;
            let suggestions = serde_json::from_str::<Value>(&raw)
                .ok()
                .and_then(|v| v.as_array().cloned())
                .unwrap_or_default()
                .iter()
                .filter_map(|item| match Suggestion::parse(item) {
                    Some(suggestion) => Some(suggestion),
                    None => {
                        tracing::warn!(
                            "evolution intake: task {task_id}: dropping evolution suggestion ({}): {item}",
                            Suggestion::reject_reason(item)
                        );
                        None
                    }
                })
                .collect();
            Ok(Analysis {
                id: r.get(0)?,
                task_id,
                completed: r.get::<_, i64>(2)? != 0,
                note: r.get(3)?,
                phase_failed: strings(r.get::<_, String>(4)?),
                tool_issues: strings(r.get::<_, String>(5)?),
                suggestions,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|e| e.to_string())
}

pub(super) fn strings(raw: String) -> Vec<String> {
    serde_json::from_str::<Value>(&raw)
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

#[derive(Default)]
struct Done {
    skipped: bool,
    candidates: usize,
    merged: usize,
    rejected: usize,
}

pub(crate) use crate::evolution_triage::{Job, Outcome, triage};

struct Frozen {
    skills: Vec<(String, String, String)>,
    events: Vec<(i64, String, String)>,
    trust: Value,
}

fn freeze(engine: &Store, analysis: &Analysis) -> Frozen {
    let Ok(conn) = engine.connect() else {
        return Frozen {
            skills: Vec::new(),
            events: Vec::new(),
            trust: json!({}),
        };
    };
    let events = events(&conn, &analysis.task_id);
    let skills = known_skills(&conn, analysis, &events);
    let trust = trust_counts(&conn, &skills);
    Frozen {
        skills,
        events,
        trust,
    }
}

fn intake(
    engine: &Store,
    evidence: &Store,
    analysis: &Analysis,
    session: &str,
) -> Result<Done, String> {
    let job = Trigger::new(analysis, session);
    let conn = evidence.connect().map_err(|e| e.to_string())?;
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let mut done = Done::default();
    if job.checkpoint_seen(&tx)? {
        done.skipped = true;
        return Ok(done);
    }

    // The engine rows come from `skillrouter.db` and are read before this
    // transaction; everything below reads through `tx`, because a second
    // connection would not see the rows this transaction writes.
    let frozen = freeze(engine, analysis);
    let refs = build_refs(analysis, &frozen, engine.index());
    let ref_ids: Vec<&str> = refs.iter().map(|r| r.ref_id.as_str()).collect();
    let (packet, packet_id) = packet_of(analysis, session, &ref_ids, &frozen);
    job.insert(&tx, packet["scope"].clone())?;
    write_refs(&tx, &refs, analysis, session, &job.now)?;
    write_packet(&tx, &job, &packet, &packet_id)?;

    let known: Vec<String> = frozen.skills.iter().map(|(id, _, _)| id.clone()).collect();
    for suggestion in &analysis.suggestions {
        let ctx = Job {
            ref_ids: &ref_ids,
            known: &known,
            packet_id: &packet_id,
            job_id: &job.job_id,
            session,
            now: &job.now,
        };
        match triage(&tx, analysis, suggestion, &ctx) {
            Ok(Outcome::Rejected) => done.rejected += 1,
            Ok(Outcome::Candidate) => done.candidates += 1,
            Ok(Outcome::Merged) => done.merged += 1,
            Err(error) => tracing::warn!(
                "evolution intake: suggestion skipped for {}: {error}",
                analysis.task_id
            ),
        }
    }

    job.complete(&tx, &packet_id)?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(done)
}

/// The trigger job and its checkpoint: one per `(session, task)`.
struct Trigger<'a> {
    analysis: &'a Analysis,
    key: String,
    checkpoint: String,
    job_id: String,
    now: String,
}

impl<'a> Trigger<'a> {
    fn new(analysis: &'a Analysis, session: &'a str) -> Self {
        let key = job_key(session, &analysis.task_id);
        Self {
            analysis,
            checkpoint: format!("analysis_intake:{session}:{}", analysis.task_id),
            job_id: format!("trg_{}", &sha256_hex(&key)[..24]),
            key,
            now: stamp_iso(),
        }
    }

    fn checkpoint_seen(&self, tx: &Connection) -> Result<bool, String> {
        tx.query_row(
            "SELECT checkpoint_value FROM trigger_checkpoints WHERE checkpoint_name = ?1",
            [&self.checkpoint],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .map(|seen| seen.is_some())
        .map_err(|e| e.to_string())
    }

    fn insert(&self, tx: &Connection, scope: Value) -> Result<(), String> {
        tx.execute(
            "INSERT OR IGNORE INTO trigger_jobs
                (job_id, trigger_type, reason, reason_tags_json, status, scope_json,
                 manifest_watermark, evidence_profile, subprofile, profile_fallback,
                 idempotency_key, created_at, scheduled_at)
             VALUES (?1, 'ANALYSIS', 'task_finished', ?2, 'running', ?3, 0, ?4, ?5, 0,
                     ?6, ?7, ?7)",
            params![
                self.job_id,
                json!(["checkpoint:task_session_persisted"]).to_string(),
                scope.to_string(),
                PROFILE,
                SUBPROFILE,
                self.key,
                self.now
            ],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
    }

    fn complete(&self, tx: &Connection, packet_id: &str) -> Result<(), String> {
        tx.execute(
            "UPDATE trigger_jobs
                SET status = 'completed', completed_at = ?2, result_ref = ?3
              WHERE job_id = ?1",
            params![self.job_id, self.now, packet_id],
        )
        .map_err(|e| e.to_string())?;
        tx.execute(
            "INSERT OR REPLACE INTO trigger_checkpoints
                (checkpoint_name, checkpoint_value, updated_at)
             VALUES (?1, ?2, ?3)",
            params![self.checkpoint, self.analysis.id.to_string(), self.now],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
    }
}

/// The packet the analysis is frozen into, and its deterministic id.
fn packet_of(
    analysis: &Analysis,
    session: &str,
    ref_ids: &[&str],
    frozen: &Frozen,
) -> (Value, String) {
    let packet = json!({
        "packet_type": "analysis",
        "profile_name": PROFILE,
        "subprofile": SUBPROFILE,
        "manifest_watermark": 0,
        "scope": {
            "session_id": session,
            "task_id": analysis.task_id,
            "source_task_ids": [analysis.task_id],
        },
        "analysis": {
            "analysis_id": analysis.id,
            "task_id": analysis.task_id,
            "task_completed": analysis.completed,
            "execution_note": analysis.note,
            "phase_failed_skill_ids": analysis.phase_failed,
            "tool_issues": analysis.tool_issues,
        },
        "refs": ref_ids,
        "trust": frozen.trust,
    });
    let mut hashed = packet.clone();
    hashed["packet_id"] = json!("");
    let id = format!("pkt_{}", &sha256_hex(&hashed.to_string())[..24]);
    (packet, id)
}

fn write_refs(
    tx: &Connection,
    refs: &[Ref],
    analysis: &Analysis,
    session: &str,
    now: &str,
) -> Result<(), String> {
    for r in refs {
        let event = format!("evt_{}", &sha256_hex(&r.ref_id)[..24]);
        let inserted = tx
            .execute(
                "INSERT OR IGNORE INTO resource_refs
                (ref_id, ref_type, uri, session_id, task_id, producer, created_at,
                 reliability, role, content_hash, preview, metadata_json,
                 contains_secret, first_event_id, last_event_id,
                 first_seen_watermark, last_seen_watermark)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 0, ?13, ?13, 0, 0)",
                params![
                    r.ref_id,
                    r.ref_type,
                    r.uri,
                    session,
                    analysis.task_id,
                    r.producer,
                    now,
                    r.reliability,
                    r.role,
                    r.content_hash,
                    r.preview,
                    r.metadata.to_string(),
                    event
                ],
            )
            .map_err(|e| e.to_string())?;
        if inserted == 0 {
            refresh_dead_uri(tx, r)?;
        }
    }
    Ok(())
}

/// A reused ref keeps its first row (the id is the content hash), so a `uri`
/// recorded in a tree that has since moved would keep pointing at nothing.
/// Rewrite it only when the stored path no longer reads and the new one does.
fn refresh_dead_uri(tx: &Connection, r: &Ref) -> Result<(), String> {
    let Some(new_uri) = r.uri.as_deref().filter(|uri| Path::new(uri).is_file()) else {
        return Ok(());
    };
    let stored: String = tx
        .query_row(
            "SELECT COALESCE(uri, '') FROM resource_refs WHERE ref_id = ?1",
            [&r.ref_id],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;
    if stored.is_empty() || Path::new(&stored).is_file() {
        return Ok(());
    }
    tx.execute(
        "UPDATE resource_refs SET uri = ?2, metadata_json = ?3 WHERE ref_id = ?1",
        params![r.ref_id, new_uri, r.metadata.to_string()],
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

fn write_packet(
    tx: &Connection,
    job: &Trigger<'_>,
    packet: &Value,
    packet_id: &str,
) -> Result<(), String> {
    tx.execute(
        "INSERT OR IGNORE INTO evidence_packets
            (packet_id, trigger_job_id, packet_type, profile_name, subprofile,
             manifest_watermark, build_status, redaction_status,
             missing_ref_types_json, packet_json, packet_ref_id, created_at, updated_at)
         VALUES (?1, ?2, 'analysis', ?3, ?4, 0, 'built', 'none', '[]', ?5, ?6, ?7, ?7)",
        params![
            packet_id,
            job.job_id,
            PROFILE,
            SUBPROFILE,
            packet.to_string(),
            format!("packet:{packet_id}"),
            job.now
        ],
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// One packet reference (`resource_refs` row, materialised view only).
struct Ref {
    ref_id: String,
    ref_type: &'static str,
    uri: Option<String>,
    producer: &'static str,
    reliability: &'static str,
    role: &'static str,
    content_hash: Option<String>,
    preview: String,
    metadata: Value,
}

/// What the packet freezes from `skillrouter.db`, read before the evidence
/// transaction opens.
fn build_refs(analysis: &Analysis, frozen: &Frozen, index: Option<&Path>) -> Vec<Ref> {
    let mut refs = analysis_refs(analysis);
    refs.extend(skill_refs(&frozen.skills, index));
    refs.extend(event_refs(&frozen.events));
    refs
}

/// The analyzer's own row, plus the runtime snapshot §10 reads friction from.
fn analysis_refs(analysis: &Analysis) -> Vec<Ref> {
    vec![
        Ref {
            ref_id: format!("analysis:{}", analysis.task_id),
            ref_type: "execution_analysis",
            uri: None,
            producer: "rustspace_analysis",
            reliability: "persisted",
            role: "primary",
            content_hash: None,
            preview: analysis.note.chars().take(200).collect(),
            metadata: json!({
                "task_completed": analysis.completed,
                "phase_failed_skill_ids": analysis.phase_failed,
                "tool_issues": analysis.tool_issues,
                "suggestion_count": analysis.suggestions.len(),
            }),
        },
        Ref {
            ref_id: format!("runtime_snapshot:task:{}", analysis.task_id),
            ref_type: "runtime_snapshot",
            uri: None,
            producer: "rustspace_trajectory",
            reliability: "runtime",
            role: "supporting",
            content_hash: None,
            preview: String::new(),
            metadata: json!({
                "status": if analysis.completed { "success" } else { "failed" },
                "stop_reason": if analysis.completed { "" } else { "error" },
            }),
        },
    ]
}

/// The skill file the packet freezes: the registry path when it reads, the
/// index's own when it does not. An unresolvable file keeps an empty hash
/// instead of a ref that pretends to have content.
fn skill_refs(skills: &[(String, String, String)], index: Option<&Path>) -> Vec<Ref> {
    skills
        .iter()
        .map(|(skill_id, path, name)| {
            let file = crate::index::skill_file(index, skill_id, name, path);
            let (hash, preview) = file
                .as_deref()
                .map(file_digest)
                .unwrap_or((String::new(), String::new()));
            let uri = file
                .as_deref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| path.clone());
            Ref {
                ref_id: format!("skill_file:{skill_id}:{hash}"),
                ref_type: "skill_file",
                uri: Some(uri.clone()),
                producer: "skill_store",
                reliability: "persisted",
                role: "supporting",
                content_hash: Some(hash),
                preview,
                metadata: json!({ "skill_id": skill_id, "path": uri }),
            }
        })
        .collect()
}

fn event_refs(events: &[(i64, String, String)]) -> Vec<Ref> {
    events
        .iter()
        .map(|(row_id, skill_id, event_type)| Ref {
            ref_id: format!("skill_event:{skill_id}:{event_type}:{row_id}"),
            ref_type: "skill_event",
            uri: None,
            producer: "skill_store",
            reliability: "runtime",
            role: "supporting",
            content_hash: None,
            preview: format!("{event_type} {skill_id}"),
            metadata: json!({
                "skill_id": skill_id,
                "skill_ids": [skill_id],
                "event_type": event_type,
                "status": if event_type == "fallback" { "failed" } else { "success" },
            }),
        })
        .collect()
}

fn file_digest(path: &Path) -> (String, String) {
    match std::fs::read_to_string(path) {
        Ok(body) => {
            let preview = body.chars().take(200).collect();
            (sha256_hex(&body)[..16].to_string(), preview)
        }
        Err(_) => (String::new(), String::new()),
    }
}

fn known_skills(
    conn: &Connection,
    analysis: &Analysis,
    events: &[(i64, String, String)],
) -> Vec<(String, String, String)> {
    let mut ids: Vec<String> = analysis
        .suggestions
        .iter()
        .flat_map(|s| s.targets.clone())
        .collect();
    for (_, skill_id, _) in events {
        ids.push(skill_id.clone());
    }
    ids.sort();
    ids.dedup();
    ids.into_iter()
        .filter_map(|id| {
            conn.query_row(
                "SELECT path, name FROM skill_records WHERE skill_id = ?1",
                [&id],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()
            .ok()
            .flatten()
            .map(|(path, name)| (id, path, name))
        })
        .collect()
}

fn events(conn: &Connection, task_id: &str) -> Vec<(i64, String, String)> {
    let Ok(mut stmt) = conn.prepare(
        "SELECT id, skill_id, event_type FROM skill_events WHERE task_id = ?1 ORDER BY id",
    ) else {
        return Vec::new();
    };
    let rows = stmt.query_map([task_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)));
    rows.map(|rows| rows.filter_map(Result::ok).collect())
        .unwrap_or_default()
}

/// Trust context §9.4 calls a secondary trigger source: recorded, not acted on.
fn trust_counts(conn: &Connection, skills: &[(String, String, String)]) -> Value {
    let mut out = serde_json::Map::new();
    for (skill_id, _, _) in skills {
        let mut row = serde_json::Map::new();
        for outcome in ["success", "failure"] {
            let count: i64 = conn
                .query_row(
                    "SELECT count(*) FROM skill_trust_observations
                      WHERE skill_id = ?1 AND outcome = ?2",
                    params![skill_id, outcome],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            row.insert(outcome.to_string(), json!(count));
        }
        out.insert(skill_id.to_string(), Value::Object(row));
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    static EVOLVE_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn interval_cfg(tag: &str) -> (Config, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(crate::store::mint_id("evolve_interval", tag));
        std::fs::create_dir_all(&dir).unwrap();
        let mut cfg = Config::from_env();
        cfg.evolution_root = dir.join("evolution");
        (cfg, dir)
    }

    fn clear_evolve_env() {
        // SAFETY: guarded by `EVOLVE_ENV_LOCK` in these tests.
        unsafe {
            std::env::remove_var("RUSTSPACE_EVOLVE_INTERVAL_MINUTES");
            std::env::remove_var("SKILLROUTER_EVOLVE_INTERVAL_MINUTES");
        }
    }

    #[test]
    fn the_evolve_interval_defaults_to_30_and_ignores_junk_env() {
        let _guard = EVOLVE_ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        clear_evolve_env();
        let (cfg, dir) = interval_cfg("default");
        let current = evolve_interval(&cfg);
        assert_eq!(current.minutes, EVOLVE_INTERVAL_MINUTES);
        assert_eq!(current.source, IntervalSource::Default);
        assert_eq!(evolve_interval_minutes(&cfg), EVOLVE_INTERVAL_MINUTES);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_evolve_interval_parses_env_and_ignores_junk() {
        assert_eq!(evolve_interval_minutes_of(None), None);
        assert_eq!(evolve_interval_minutes_of(Some("5")), Some(5));
        assert_eq!(evolve_interval_minutes_of(Some(" 120 ")), Some(120));
        assert_eq!(evolve_interval_minutes_of(Some("0")), None);
        assert_eq!(evolve_interval_minutes_of(Some("-5")), None);
        assert_eq!(evolve_interval_minutes_of(Some("thirty")), None);
        assert_eq!(evolve_interval_minutes_of(Some("")), None);
        assert_eq!(
            evolve_interval_minutes_of(Some("525600")),
            Some(EVOLVE_INTERVAL_MAX_MINUTES)
        );
        assert_eq!(evolve_interval_minutes_of(Some("525601")), None);
        assert_eq!(
            evolve_interval_minutes_of(Some("999999999999999999999999")),
            None
        );
    }

    #[test]
    fn env_fallback_sets_interval_and_source() {
        let _guard = EVOLVE_ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        clear_evolve_env();
        let (cfg, dir) = interval_cfg("env");
        // SAFETY: guarded by `EVOLVE_ENV_LOCK`.
        unsafe { std::env::set_var("RUSTSPACE_EVOLVE_INTERVAL_MINUTES", "45") };
        let current = evolve_interval(&cfg);
        assert_eq!(current.minutes, 45);
        assert_eq!(current.source, IntervalSource::Env);
        // Junk new name falls back to the default, not the legacy name
        // (the new name still wins over the old one when set).
        // SAFETY: as above.
        unsafe { std::env::set_var("RUSTSPACE_EVOLVE_INTERVAL_MINUTES", "0") };
        let current = evolve_interval(&cfg);
        assert_eq!(
            (current.minutes, current.source),
            (EVOLVE_INTERVAL_MINUTES, IntervalSource::Default)
        );
        // SAFETY: as above.
        unsafe {
            std::env::remove_var("RUSTSPACE_EVOLVE_INTERVAL_MINUTES");
            std::env::set_var("SKILLROUTER_EVOLVE_INTERVAL_MINUTES", "12");
        }
        let current = evolve_interval(&cfg);
        assert_eq!(current.minutes, 12);
        assert_eq!(current.source, IntervalSource::Env);
        clear_evolve_env();
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn file_beats_env_and_roundtrips_atomically() {
        let _guard = EVOLVE_ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        clear_evolve_env();
        let (cfg, dir) = interval_cfg("file");
        // SAFETY: guarded by `EVOLVE_ENV_LOCK`.
        unsafe { std::env::set_var("RUSTSPACE_EVOLVE_INTERVAL_MINUTES", "45") };
        let path = settings_path(&cfg.evolution_root);
        assert_eq!(path, dir.join("rustspace-settings.json"));
        write_evolve_interval(&path, 7).unwrap();
        let raw: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(raw, json!({"evolve_interval_minutes": 7}));
        let current = evolve_interval(&cfg);
        assert_eq!(current.minutes, 7);
        assert_eq!(current.source, IntervalSource::File);
        // No temp files left beside the settings file.
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name() != "rustspace-settings.json")
            .map(|entry| entry.path())
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
        clear_evolve_env();
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn bounds_are_one_and_525600() {
        let _guard = EVOLVE_ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        clear_evolve_env();
        let (cfg, dir) = interval_cfg("bounds");
        let path = settings_path(&cfg.evolution_root);
        for minutes in [1, EVOLVE_INTERVAL_MAX_MINUTES] {
            write_evolve_interval(&path, minutes).unwrap();
            assert_eq!(evolve_interval(&cfg).minutes, minutes);
        }
        assert!(write_evolve_interval(&path, 0).is_err());
        assert!(write_evolve_interval(&path, -1).is_err());
        assert!(write_evolve_interval(&path, EVOLVE_INTERVAL_MAX_MINUTES + 1).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn bad_file_values_fall_back_to_env_or_default() {
        let _guard = EVOLVE_ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        clear_evolve_env();
        let (cfg, dir) = interval_cfg("badfile");
        let path = settings_path(&cfg.evolution_root);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let cases = [
            "not json".to_string(),
            "[]".to_string(),
            json!({}).to_string(),
            json!({"other": 5}).to_string(),
            json!({"evolve_interval_minutes": "5"}).to_string(),
            json!({"evolve_interval_minutes": 5.5}).to_string(),
            json!({"evolve_interval_minutes": 0}).to_string(),
            json!({"evolve_interval_minutes": -5}).to_string(),
            json!({"evolve_interval_minutes": 525601}).to_string(),
            json!({"evolve_interval_minutes": 1e300}).to_string(),
        ];
        for body in cases {
            std::fs::write(&path, &body).unwrap();
            let current = evolve_interval(&cfg);
            assert_eq!(
                (current.minutes, current.source),
                (EVOLVE_INTERVAL_MINUTES, IntervalSource::Default),
                "{body}"
            );
        }
        // Broken file with a valid env falls back to env.
        // SAFETY: guarded by `EVOLVE_ENV_LOCK`.
        unsafe { std::env::set_var("RUSTSPACE_EVOLVE_INTERVAL_MINUTES", "9") };
        std::fs::write(&path, "{broken").unwrap();
        let current = evolve_interval(&cfg);
        assert_eq!((current.minutes, current.source), (9, IntervalSource::Env));
        // Unknown sibling fields do not hide a valid value.
        std::fs::write(
            &path,
            json!({"evolve_interval_minutes": 11, "theme": "dark"}).to_string(),
        )
        .unwrap();
        let current = evolve_interval(&cfg);
        assert_eq!(
            (current.minutes, current.source),
            (11, IntervalSource::File)
        );
        clear_evolve_env();
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn watch_sleep_chunks_at_60s_and_reacts_to_interval_changes() {
        // Default interval: never sleep the whole 1800 s at once.
        assert_eq!(watch_remaining_secs(0, 30), 1800);
        assert_eq!(watch_sleep_secs(0, 30), Some(60));
        assert_eq!(watch_sleep_secs(1740, 30), Some(60));
        assert_eq!(watch_sleep_secs(1799, 30), Some(1));
        // Due exactly when elapsed reaches the interval.
        assert_eq!(watch_sleep_secs(1800, 30), None);
        assert_eq!(watch_sleep_secs(2000, 30), None);
        // Smaller interval: the next pass comes as soon as elapsed reaches it.
        assert_eq!(watch_sleep_secs(300, 5), None);
        assert_eq!(watch_sleep_secs(299, 5), Some(1));
        // Larger interval: the deadline moves out, chunk stays 60 s.
        assert_eq!(watch_remaining_secs(0, 120), 7200);
        assert_eq!(watch_sleep_secs(0, 120), Some(60));
        // No busy-loop: a fresh pass always gets a positive sleep.
        for minutes in [1, 5, 30, EVOLVE_INTERVAL_MAX_MINUTES] {
            assert!(watch_sleep_secs(0, minutes).is_some_and(|secs| secs >= 1));
        }
        // Junk minutes are clamped to a valid range instead of spinning.
        assert!(watch_sleep_secs(0, 0).is_some_and(|secs| secs >= 1));
    }

    #[test]
    fn suggestion_parse_reads_the_structural_divergence_field() {
        let parsed = Suggestion::parse(&json!({
            "type": "derived",
            "target_skills": ["alpha__imp_1"],
            "local_category_path": "workflow/alpha",
            "direction": "split the release workflow out",
            "divergence": "  adds a dry-run step the parent lacks ",
            "capture_contract": null
        }))
        .expect("derived suggestion parses");
        assert_eq!(parsed.action, ActionType::Derived);
        assert_eq!(parsed.divergence, "adds a dry-run step the parent lacks");

        let fix = Suggestion::parse(&json!({
            "type": "fix",
            "target_skills": ["alpha__imp_1"],
            "direction": "stop passing --force"
        }))
        .expect("fix suggestion parses");
        assert_eq!(fix.divergence, "");
    }

    fn clear_llm_env() {
        // SAFETY: guarded by `EVOLVE_ENV_LOCK` in these tests.
        unsafe {
            for name in [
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

    fn patch(
        provider: Option<Option<&str>>,
        protocol: Option<Option<&str>>,
        url: Option<Option<&str>>,
        model: Option<Option<&str>>,
    ) -> LlmSettingsPatch {
        LlmSettingsPatch {
            provider: provider.map(|v| v.map(str::to_string)),
            protocol: protocol.map(|v| v.map(str::to_string)),
            url: url.map(|v| v.map(str::to_string)),
            model: model.map(|v| v.map(str::to_string)),
            ..LlmSettingsPatch::default()
        }
    }

    #[test]
    fn llm_settings_resolve_file_then_env_then_default() {
        let _guard = EVOLVE_ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        clear_evolve_env();
        clear_llm_env();
        let (mut cfg, dir) = interval_cfg("llm-priority");
        cfg.llm_url = String::new();
        cfg.llm_model = String::new();
        cfg.llm_key = String::new();
        cfg.llm_protocol = LlmProtocol::Openai;
        let path = settings_path(&cfg.evolution_root);

        // Defaults: nothing configured.
        let effective = effective_llm(&cfg);
        assert_eq!(effective.provider, None);
        assert_eq!(effective.protocol, LlmProtocol::Openai);
        assert_eq!(effective.url, "");
        assert_eq!(effective.model, "");
        assert!(!effective.key_configured());
        assert!(!effective.trust_semantic);
        assert!(!effective.trust_simulate);
        assert_eq!(trust_semantic_override(&cfg), None);
        assert!(!trust_simulate(&cfg));

        // Env/config values are the fallback.
        cfg.llm_url = "http://env.test/v1".into();
        cfg.llm_model = "env-model".into();
        cfg.llm_key = "env-secret-key".into();
        cfg.llm_protocol = LlmProtocol::Anthropic;
        let effective = effective_llm(&cfg);
        assert_eq!(effective.url, "http://env.test/v1");
        assert_eq!(effective.model, "env-model");
        assert_eq!(effective.protocol, LlmProtocol::Anthropic);
        assert_eq!(effective.key(), "env-secret-key");
        assert!(effective.key_configured());
        assert!(
            effective.trust_semantic,
            "default semantic follows configured"
        );

        // File fields win over env.
        apply_llm_patch(
            &cfg,
            &path,
            &LlmSettingsPatch {
                provider: Some(Some("openai".into())),
                protocol: Some(Some("openai".into())),
                url: Some(Some("https://file.test/v1".into())),
                model: Some(Some("file-model".into())),
                key: Some("file-secret-key".into()),
                ..LlmSettingsPatch::default()
            },
        )
        .unwrap();
        let effective = effective_llm(&cfg);
        assert_eq!(effective.provider.as_deref(), Some("openai"));
        assert_eq!(effective.protocol, LlmProtocol::Openai);
        assert_eq!(effective.url, "https://file.test/v1");
        assert_eq!(effective.model, "file-model");
        assert_eq!(effective.key(), "file-secret-key");
        assert!(!format!("{effective:?}").contains("file-secret-key"));

        // null resets the override: env wins again. Changing the effective URL
        // needs clear_key (a new key was not supplied).
        let reset = LlmSettingsPatch {
            clear_key: true,
            ..patch(Some(None), Some(None), Some(None), Some(None))
        };
        apply_llm_patch(&cfg, &path, &reset).unwrap();
        let effective = effective_llm(&cfg);
        assert_eq!(effective.provider, None);
        assert_eq!(effective.protocol, LlmProtocol::Anthropic);
        assert_eq!(effective.url, "http://env.test/v1");
        assert_eq!(effective.model, "env-model");
        // clear_key is an explicit keyless choice: the stored empty field
        // suppresses the env key too.
        assert_eq!(effective.key(), "");
        assert!(!effective.key_configured());
        let raw: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(raw["llm_key"], "");

        // A real env variable is picked up by Config::from_env and used too.
        // SAFETY: guarded by `EVOLVE_ENV_LOCK`.
        unsafe { std::env::set_var("RUSTSPACE_LLM_URL", "http://real-env.test/v1") };
        cfg.llm_url = Config::from_env().llm_url;
        assert_eq!(effective_llm(&cfg).url, "http://real-env.test/v1");
        clear_llm_env();
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn llm_settings_preserve_foreign_fields_are_private_and_keep_the_interval() {
        let _guard = EVOLVE_ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        clear_evolve_env();
        clear_llm_env();
        let (cfg, dir) = interval_cfg("llm-file");
        let path = settings_path(&cfg.evolution_root);
        write_evolve_interval(&path, 11).unwrap();
        apply_llm_patch(
            &cfg,
            &path,
            &LlmSettingsPatch {
                model: Some(Some("m".into())),
                key: Some("top-secret-key".into()),
                ..LlmSettingsPatch::default()
            },
        )
        .unwrap();
        let raw: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(raw["evolve_interval_minutes"], 11);
        assert_eq!(raw["llm_model"], "m");
        assert_eq!(raw["llm_key"], "top-secret-key");
        assert_eq!(evolve_interval(&cfg).minutes, 11);
        // Writing the interval again keeps the LLM fields.
        write_evolve_interval(&path, 12).unwrap();
        let raw: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(raw["evolve_interval_minutes"], 12);
        assert_eq!(raw["llm_model"], "m");
        assert_eq!(raw["llm_key"], "top-secret-key");
        // The secret is not in any Debug output.
        let effective = effective_llm(&cfg);
        assert!(!format!("{effective:?}").contains("top-secret-key"));
        let debug_patch = format!(
            "{:?}",
            LlmSettingsPatch {
                key: Some("top-secret-key".into()),
                ..LlmSettingsPatch::default()
            }
        );
        assert!(!debug_patch.contains("top-secret-key"), "{debug_patch}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn trust_flags_from_the_file_override_env() {
        let _guard = EVOLVE_ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        clear_evolve_env();
        clear_llm_env();
        let (mut cfg, dir) = interval_cfg("trust-flags-file");
        cfg.llm_url = "http://env.test/v1".into();
        let path = settings_path(&cfg.evolution_root);
        // SAFETY: guarded by `EVOLVE_ENV_LOCK`.
        unsafe {
            std::env::set_var("RUSTSPACE_TRUST_SEMANTIC", "0");
            std::env::set_var("RUSTSPACE_TRUST_SIMULATE", "0");
        }
        assert_eq!(trust_semantic_override(&cfg), Some(false));
        assert!(!trust_simulate(&cfg));
        apply_llm_patch(
            &cfg,
            &path,
            &LlmSettingsPatch {
                trust_semantic: Some(Some(true)),
                trust_simulate: Some(Some(true)),
                ..LlmSettingsPatch::default()
            },
        )
        .unwrap();
        assert_eq!(trust_semantic_override(&cfg), Some(true));
        assert!(trust_simulate(&cfg));
        let effective = effective_llm(&cfg);
        assert!(effective.trust_semantic);
        assert!(effective.trust_simulate);
        // Resetting the file flags falls back to env.
        apply_llm_patch(
            &cfg,
            &path,
            &LlmSettingsPatch {
                trust_semantic: Some(None),
                trust_simulate: Some(None),
                ..LlmSettingsPatch::default()
            },
        )
        .unwrap();
        assert_eq!(trust_semantic_override(&cfg), Some(false));
        assert!(!trust_simulate(&cfg));
        clear_llm_env();
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn changing_the_url_requires_a_key_or_clear_key() {
        let _guard = EVOLVE_ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        clear_evolve_env();
        clear_llm_env();
        let (mut cfg, dir) = interval_cfg("llm-url-key");
        cfg.llm_url = "http://env.test/v1".into();
        cfg.llm_key = "env-secret-key".into();
        let path = settings_path(&cfg.evolution_root);

        // New URL, no key, no clear_key: refused, file untouched.
        let refused = apply_llm_patch(
            &cfg,
            &path,
            &LlmSettingsPatch {
                url: Some(Some("https://new.test/v1".into())),
                ..LlmSettingsPatch::default()
            },
        );
        assert!(matches!(refused, Err(LlmPatchError::KeyRequiredForNewUrl)));
        assert!(!path.exists());

        // New URL with a key: accepted.
        apply_llm_patch(
            &cfg,
            &path,
            &LlmSettingsPatch {
                url: Some(Some("https://new.test/v1".into())),
                key: Some("new-secret".into()),
                ..LlmSettingsPatch::default()
            },
        )
        .unwrap();
        let effective = effective_llm(&cfg);
        assert_eq!(effective.url, "https://new.test/v1");
        assert_eq!(effective.key(), "new-secret");

        // Model/protocol changes on the same URL need no key.
        apply_llm_patch(
            &cfg,
            &path,
            &LlmSettingsPatch {
                model: Some(Some("m2".into())),
                protocol: Some(Some("anthropic".into())),
                ..LlmSettingsPatch::default()
            },
        )
        .unwrap();
        let effective = effective_llm(&cfg);
        assert_eq!(effective.url, "https://new.test/v1");
        assert_eq!(effective.model, "m2");
        assert_eq!(effective.protocol, LlmProtocol::Anthropic);
        assert_eq!(effective.key(), "new-secret");

        // Another URL with clear_key: accepted, keyless even with env key.
        apply_llm_patch(
            &cfg,
            &path,
            &LlmSettingsPatch {
                url: Some(Some("https://third.test/v1".into())),
                clear_key: true,
                ..LlmSettingsPatch::default()
            },
        )
        .unwrap();
        let effective = effective_llm(&cfg);
        assert_eq!(effective.url, "https://third.test/v1");
        assert_eq!(effective.key(), "");
        assert!(!effective.key_configured());
        let raw: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(raw["llm_key"], "");
        clear_llm_env();
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn llm_overrides_report_which_fields_the_file_decides() {
        let _guard = EVOLVE_ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        clear_evolve_env();
        clear_llm_env();
        let (mut cfg, dir) = interval_cfg("llm-overrides");
        cfg.llm_protocol = LlmProtocol::Anthropic;
        let path = settings_path(&cfg.evolution_root);
        let none = LlmOverrides {
            provider: false,
            protocol: false,
            url: false,
            model: false,
            key: false,
            trust_semantic: false,
            trust_simulate: false,
        };

        // No file yet: everything comes from env/default.
        assert_eq!(llm_overrides(&cfg), none);

        // Only the interval in the file: still no LLM overrides.
        write_evolve_interval(&path, 15).unwrap();
        assert_eq!(llm_overrides(&cfg), none);

        // File fields flip their own flags only.
        std::fs::write(
            &path,
            json!({
                "llm_model": "file-model",
                "llm_url": "https://file.test/v1",
                "llm_key": "file-secret",
                "trust_semantic": true,
            })
            .to_string(),
        )
        .unwrap();
        assert_eq!(
            llm_overrides(&cfg),
            LlmOverrides {
                provider: false,
                protocol: false,
                url: true,
                model: true,
                key: true,
                trust_semantic: true,
                trust_simulate: false,
            }
        );

        // clear_key stores an empty key field: override stays, key is not configured.
        apply_llm_patch(
            &cfg,
            &path,
            &LlmSettingsPatch {
                clear_key: true,
                ..LlmSettingsPatch::default()
            },
        )
        .unwrap();
        let effective = effective_llm(&cfg);
        assert!(!effective.key_configured());
        assert!(llm_overrides(&cfg).key);

        // Blank/whitespace strings and non-bool trust values are not overrides.
        std::fs::write(
            &path,
            json!({
                "llm_model": "  ",
                "llm_url": 5,
                "llm_provider": "openai",
                "trust_simulate": "yes",
            })
            .to_string(),
        )
        .unwrap();
        let overrides = llm_overrides(&cfg);
        assert!(!overrides.model);
        assert!(!overrides.url);
        assert!(!overrides.key);
        assert!(!overrides.trust_semantic);
        assert!(!overrides.trust_simulate);
        assert!(overrides.provider);

        // Only valid protocol names count as a file override.
        std::fs::write(&path, json!({"llm_protocol": "bogus"}).to_string()).unwrap();
        assert!(!llm_overrides(&cfg).protocol);
        assert_eq!(
            effective_llm(&cfg).protocol,
            LlmProtocol::Anthropic,
            "invalid file value falls back to env/config"
        );
        std::fs::write(&path, json!({"llm_protocol": "anthropic"}).to_string()).unwrap();
        assert!(llm_overrides(&cfg).protocol);
        assert_eq!(effective_llm(&cfg).protocol, LlmProtocol::Anthropic);
        std::fs::remove_dir_all(&dir).ok();
    }
}
