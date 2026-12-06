//! Metrics for the skillrouter index: `skillrouter metrics` prints one
//! Prometheus text block to stdout.
//!
//! `--statsd HOST:PORT` also pushes the same numbers over UDP to Netdata's
//! statsd listener (already running on this host at 127.0.0.1:8125), so the
//! numbers become charts and reach Prometheus via netdata's `allmetrics`
//! endpoint without a netdata config change or restart.

use anyhow::{Context, Result};
use std::fs;
use std::io::Write;
use std::net::UdpSocket;
use std::path::{Path, PathBuf};

use crate::config::Config;

/// Timings the p50/p95 gauges look at.
pub const WINDOW: usize = 50;

/// `<db dir>/metrics.jsonl` — one JSON number per line, in seconds.
pub fn timings_path(db: &Path) -> PathBuf {
    db.parent()
        .unwrap_or_else(|| Path::new("."))
        .join("metrics.jsonl")
}

/// Append one search duration. Nothing calls this yet: `search.rs` belongs to
/// another lane and only has to call it to make the percentile gauges live.
#[allow(dead_code, reason = "search.rs (another lane) will call this")]
pub fn record_search(db: &Path, seconds: f64) -> std::io::Result<()> {
    let mut line = serde_json::to_string(&seconds).map_err(std::io::Error::other)?;
    line.push('\n');
    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(timings_path(db))?
        .write_all(line.as_bytes())
}

pub fn run(cfg: &Config, args: &[String]) -> Result<()> {
    let mut statsd = None;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--statsd" => statsd = Some(it.next().context("--statsd needs HOST:PORT")?.to_string()),
            other => anyhow::bail!("unknown metrics flag {other}; expected --statsd HOST:PORT"),
        }
    }

    let snap = Snapshot::collect(cfg);
    print!("{}", snap.render());
    if let Some(addr) = statsd {
        snap.push_statsd(&addr)?;
    }
    Ok(())
}

struct Snapshot {
    up: bool,
    docs: i64,
    embeddings: i64,
    db_bytes: u64,
    timings: usize,
    p50: f64,
    p95: f64,
    /// `(label, bytes)` — "self", plus the pidfile process when it resolves.
    rss: Vec<(String, u64)>,
}

impl Snapshot {
    fn collect(cfg: &Config) -> Self {
        let db = &cfg.index_db;
        let db_bytes = fs::metadata(db).map(|m| m.len()).unwrap_or(0);
        let (up, docs, embeddings) = match rusqlite::Connection::open_with_flags(
            db,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        ) {
            Ok(conn) => {
                let _ = conn.busy_timeout(std::time::Duration::from_millis(5000));
                let count =
                    |sql: &str| conn.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap_or(0);
                (
                    true,
                    count("SELECT count(*) FROM docs WHERE is_active=1"),
                    count("SELECT count(*) FROM embeddings"),
                )
            }
            Err(err) => {
                tracing::warn!(%err, path = %db.display(), "index db unreadable");
                (false, 0, 0)
            }
        };

        let mut timings = last_timings(&timings_path(db));
        let p50 = percentile(&mut timings, 0.50);
        let p95 = percentile(&mut timings, 0.95);
        let n = timings.len();
        timings.clear();

        let mut rss = Vec::new();
        if let Some(bytes) = rss_bytes("self") {
            rss.push(("self".to_string(), bytes));
        }
        if let Ok(value) = std::env::var("SKILLROUTER_PIDFILE")
            && let Some(pid) = pidfile_pid(&value)
            && let Some(bytes) = rss_bytes(&pid.to_string())
        {
            rss.push((pid.to_string(), bytes));
        }

        Self {
            up,
            docs,
            embeddings,
            db_bytes,
            timings: n,
            p50,
            p95,
            rss,
        }
    }

    fn render(&self) -> String {
        let mut out = String::with_capacity(1024);
        gauge_line(
            &mut out,
            "skillrouter_index_docs",
            "Active skill documents in the index.",
            "",
            &self.docs.to_string(),
        );
        gauge_line(
            &mut out,
            "skillrouter_index_embeddings",
            "Embedding rows in the index.",
            "",
            &self.embeddings.to_string(),
        );
        gauge_line(
            &mut out,
            "skillrouter_db_bytes",
            "Size of the index db file (WAL excluded).",
            "",
            &self.db_bytes.to_string(),
        );
        if self.timings == 0 {
            out.push_str("# note: no search timings yet, metrics.jsonl is empty — p50/p95 are 0\n");
        }
        gauge_line(
            &mut out,
            "skillrouter_search_seconds_p50",
            "Median of the last 50 recorded search durations.",
            "",
            &format!("{:.6}", self.p50),
        );
        gauge_line(
            &mut out,
            "skillrouter_search_seconds_p95",
            "p95 of the last 50 recorded search durations.",
            "",
            &format!("{:.6}", self.p95),
        );
        push_meta(
            &mut out,
            "skillrouter_process_rss_bytes",
            "Resident set size of a skillrouter process.",
        );
        for (pid, bytes) in &self.rss {
            out.push_str(&format!(
                "skillrouter_process_rss_bytes{{pid=\"{pid}\"}} {bytes}\n"
            ));
        }
        gauge_line(
            &mut out,
            "skillrouter_up",
            "1 when the index db is readable.",
            "",
            &u8::from(self.up).to_string(),
        );
        out
    }

    fn push_statsd(&self, addr: &str) -> Result<()> {
        let num = |v: f64| format!("{v:.6}");
        let mut lines = vec![
            format!("skillrouter.index_docs:{}|g", self.docs),
            format!("skillrouter.index_embeddings:{}|g", self.embeddings),
            format!("skillrouter.db_bytes:{}|g", self.db_bytes),
            format!("skillrouter.p50_seconds:{}|g", num(self.p50)),
            format!("skillrouter.p95_seconds:{}|g", num(self.p95)),
            format!("skillrouter.up:{}|g", u8::from(self.up)),
        ];
        if let Some((_, bytes)) = self.rss.iter().find(|(pid, _)| pid == "self") {
            lines.push(format!("skillrouter.rss_bytes:{bytes}|g"));
        }
        if let Some((_, bytes)) = self.rss.iter().find(|(pid, _)| pid != "self") {
            lines.push(format!("skillrouter.rss_server_bytes:{bytes}|g"));
        }
        let payload = lines.join("\n") + "\n";
        UdpSocket::bind("0.0.0.0:0")
            .and_then(|s| s.send_to(payload.as_bytes(), addr))
            .with_context(|| format!("push statsd to {addr}"))?;
        Ok(())
    }
}

fn gauge_line(out: &mut String, name: &str, help: &str, labels: &str, value: &str) {
    push_meta(out, name, help);
    out.push_str(&format!("{name}{labels} {value}\n"));
}

fn push_meta(out: &mut String, name: &str, help: &str) {
    out.push_str(&format!("# HELP {name} {help}\n# TYPE {name} gauge\n"));
}

fn last_timings(path: &Path) -> Vec<f64> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut values: Vec<f64> = text
        .lines()
        .filter_map(|line| serde_json::from_str(line.trim()).ok())
        .collect();
    if values.len() > WINDOW {
        values.drain(..values.len() - WINDOW);
    }
    values
}

/// Nearest-rank percentile; `values` is sorted in place. Empty → 0.
fn percentile(values: &mut [f64], p: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(|a, b| a.total_cmp(b));
    let rank = ((p * values.len() as f64).ceil() as usize).max(1);
    values[rank.min(values.len()) - 1]
}

fn rss_bytes(pid: &str) -> Option<u64> {
    let text = fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let kb: u64 = text.lines().find_map(|line| {
        let rest = line.strip_prefix("VmRSS:")?;
        rest.split_whitespace().next()?.parse().ok()
    })?;
    Some(kb * 1024)
}

/// The env value may be a pidfile path or a bare pid.
fn pidfile_pid(value: &str) -> Option<u32> {
    let raw = fs::read_to_string(value).unwrap_or_else(|_| value.to_string());
    raw.trim().parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentile_is_nearest_rank() {
        let mut v: Vec<f64> = (1..=50).map(|n| n as f64).collect();
        assert_eq!(percentile(&mut v, 0.5), 25.0);
        assert_eq!(percentile(&mut v, 0.95), 48.0);
        assert_eq!(percentile(&mut [], 0.95), 0.0);
    }

    #[test]
    fn pidfile_accepts_path_and_number() {
        let dir = std::env::temp_dir().join(format!("skillrouter-metrics-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("serve.pid");
        fs::write(&path, "4242\n").unwrap();
        assert_eq!(pidfile_pid(path.to_str().unwrap()), Some(4242));
        assert_eq!(pidfile_pid("4242"), Some(4242));
        assert_eq!(pidfile_pid("/nonexistent/x"), None);
        let _ = fs::remove_dir_all(dir);
    }
}
