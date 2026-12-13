//! Best-effort, bounded dashboard recordings of delegated task runs.
use crate::config::env_var;
use crate::{config::Config, dashboard, store};
use serde_json::{Value, json};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::PathBuf,
};

/// Where recordings live: `RUSTSPACE_RECORDINGS_DIR`, else a `recordings`
/// directory beside the legacy store. The dashboard reads the same default.
pub(crate) fn root(cfg: &Config) -> PathBuf {
    env_var("RECORDINGS_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            cfg.legacy_store
                .as_deref()
                .and_then(|p| p.parent())
                .unwrap_or_else(|| std::path::Path::new("."))
                .join("recordings")
        })
}
fn dir(cfg: &Config, id: &str) -> io::Result<PathBuf> {
    if !id.starts_with("task_") || !id[5..].bytes().all(|b| b.is_ascii_hexdigit()) || id.len() != 29
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid task id",
        ));
    }
    Ok(root(cfg).join(id))
}
fn clean(s: &str, max: usize) -> String {
    dashboard::redact_text(s).chars().take(max).collect()
}
fn append(dir: &std::path::Path, value: Value) -> io::Result<()> {
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("conversations.jsonl"))?;
    let line = format!("{value}\n");
    // ponytail: 64 KiB ceiling; use rotation if recordings need long histories.
    if file.metadata()?.len().saturating_add(line.len() as u64) <= 65536 {
        file.write_all(line.as_bytes())?;
    }
    Ok(())
}
pub fn start(cfg: &Config, id: &str, query: &str, result: &Value) {
    if let Err(e) = start_inner(cfg, id, query, result) {
        tracing::warn!("recording start failed: {e}");
    }
}
fn start_inner(cfg: &Config, id: &str, query: &str, result: &Value) -> io::Result<()> {
    let dir = dir(cfg, id)?;
    fs::create_dir_all(&dir)?;
    let now = store::stamp_iso();
    let query = clean(query, 2000);
    let status = result["status"].as_str().unwrap_or("error");
    let skill = clean(result["skill"]["skill_id"].as_str().unwrap_or(""), 256);
    let meta = json!({"id":id,"task_id":id,"title":query,"task_name":query,"query":query,"instruction":query,"status":status,"started_at":now,"start_time":now,"model":null,"skill_selection":{"selected":[skill]},"execution_outcome":{"status":if status == "success" {"running"} else {status}},"success_rate":0.0});
    fs::write(dir.join("metadata.json"), serde_json::to_vec(&meta)?)?;
    append(
        &dir,
        json!({"type":"selection","timestamp":now,"status":status,"skill_id":skill,"candidate_count":result["candidates"].as_array().map_or(0, |a| a.len())}),
    )
}
pub fn finish(cfg: &Config, id: &str, completed: bool, summary: &str, analyzed: bool) {
    if let Err(e) = finish_inner(cfg, id, completed, summary, analyzed) {
        tracing::warn!("recording update failed: {e}");
    }
}
fn finish_inner(
    cfg: &Config,
    id: &str,
    completed: bool,
    summary: &str,
    analyzed: bool,
) -> io::Result<()> {
    let dir = dir(cfg, id)?;
    if !dir.is_dir() {
        return Ok(());
    }
    let path = dir.join("metadata.json");
    let mut meta: Value = serde_json::from_slice(&fs::read(&path)?)?;
    let now = store::stamp_iso();
    let status = if completed { "success" } else { "failed" };
    meta["status"] = json!(status);
    meta["finished_at"] = json!(now);
    meta["end_time"] = json!(now);
    meta["execution_outcome"]["status"] = json!(status);
    // The dashboard's overview reads this; a missing value counted every
    // successful run as 0 %.
    meta["success_rate"] = json!(if completed { 1.0 } else { 0.0 });
    if let (Some(start), Some(end)) = (
        meta["start_time"].as_str().and_then(dashboard::ts_micros),
        dashboard::ts_micros(&now),
    ) {
        let duration = (end - start).max(0) as f64 / 1_000_000.0;
        meta["duration"] = json!(duration);
        meta["execution_outcome"]["execution_time"] = json!(duration);
    }
    fs::write(path, serde_json::to_vec(&meta)?)?;
    append(
        &dir,
        json!({"type":"report","timestamp":now,"status":status,"summary":clean(summary, 1000),"analyzed":analyzed}),
    )
}
