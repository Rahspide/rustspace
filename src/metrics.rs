//! Metrics for the skillrouter index: `skillrouter metrics` prints one
//! Prometheus text block to stdout.
//!
//! `--statsd HOST:PORT` also pushes the same numbers over UDP to Netdata's
//! statsd listener (running on the loopback address, port 8125 by default), so the
//! numbers become charts and reach Prometheus via netdata's `allmetrics`
//! endpoint without a netdata config change or restart.
//!
//! `--out PATH` appends the block to a file with a timestamp header, rotating
//! it by size (`SKILLROUTER_METRICS_LOG_MAX_BYTES`, `SKILLROUTER_METRICS_LOG_KEEP`).
//! The file is skillrouter's own history: no collector, no container log.

use anyhow::{Context, Result};
use std::fs;
use std::io::Write;
use std::net::UdpSocket;
use std::path::{Path, PathBuf};

use crate::config::Config;

/// Timings the p50/p95 gauges look at.
pub const WINDOW: usize = 50;

/// `<db dir>/metrics.jsonl` — one JSON number per line, in seconds.
fn timings_path(db: &Path) -> PathBuf {
    db.parent()
        .unwrap_or_else(|| Path::new("."))
        .join("metrics.jsonl")
}

pub fn run(cfg: &Config, args: &[String]) -> Result<()> {
    let mut statsd = None;
    let mut out: Option<PathBuf> = None;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--statsd" => statsd = Some(it.next().context("--statsd needs HOST:PORT")?.to_string()),
            "--out" => out = Some(PathBuf::from(it.next().context("--out needs a path")?)),
            other => anyhow::bail!(
                "unknown metrics flag {other}; expected --statsd HOST:PORT and/or --out PATH"
            ),
        }
    }

    let snap = Snapshot::collect(cfg);
    let block = snap.render();
    print!("{block}");
    if let Some(path) = out {
        append_snapshot(&path, &block, &log_limits())?;
    }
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

/// Rotation limits for `--out`. Defaults: 1 MiB per file, 10 files kept.
#[derive(Debug, Clone, Copy)]
struct LogLimits {
    max_bytes: u64,
    keep: usize,
}

const DEFAULT_LOG_MAX_BYTES: u64 = 1024 * 1024;
const DEFAULT_LOG_KEEP: usize = 10;

fn log_limits() -> LogLimits {
    LogLimits {
        max_bytes: env_number("SKILLROUTER_METRICS_LOG_MAX_BYTES", DEFAULT_LOG_MAX_BYTES),
        keep: env_number("SKILLROUTER_METRICS_LOG_KEEP", DEFAULT_LOG_KEEP),
    }
}

/// Garbage in a rotation variable falls back to the default with a warning: a
/// typo must not stop the timer that collects the numbers.
fn env_number<T>(name: &str, default: T) -> T
where
    T: std::str::FromStr + std::fmt::Display + Copy,
{
    match std::env::var(name) {
        Ok(raw) => parse_number(name, Some(&raw), default),
        Err(_) => default,
    }
}

fn parse_number<T>(name: &str, raw: Option<&str>, default: T) -> T
where
    T: std::str::FromStr + std::fmt::Display + Copy,
{
    let Some(raw) = raw.map(str::trim).filter(|raw| !raw.is_empty()) else {
        return default;
    };
    match raw.parse() {
        Ok(value) => value,
        Err(_) => {
            tracing::warn!("{name}={raw} is not a number; using {default}");
            default
        }
    }
}

/// One whole block per run: `create_dir_all`, rotate if the next write would
/// pass the limit, then a single `write_all` on an append handle. One write on
/// `O_APPEND` is what keeps two parallel timers from interleaving their blocks.
fn append_snapshot(path: &Path, block: &str, limits: &LogLimits) -> Result<()> {
    let entry = format!("# skillrouter metrics {}\n{block}", utc_now());
    if let Some(parent) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    let existing = fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
    if existing > 0 && existing + entry.len() as u64 > limits.max_bytes {
        rotate(path, limits.keep)?;
    }
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| format!("open metrics log {}", path.display()))?;
    file.write_all(entry.as_bytes())
        .with_context(|| format!("append metrics log {}", path.display()))?;
    Ok(())
}

/// `<path>` becomes `<path>.1`, older slots shift up; `<path>.<keep>` is
/// dropped first so the total never exceeds `keep` rotated files.
fn rotate(path: &Path, keep: usize) -> Result<()> {
    let keep = keep.max(1);
    let slot = |n: usize| -> PathBuf {
        let mut name = path.as_os_str().to_owned();
        name.push(format!(".{n}"));
        PathBuf::from(name)
    };
    match fs::remove_file(slot(keep)) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(error).with_context(|| format!("remove {}", slot(keep).display()));
        }
    }
    for n in (1..keep).rev() {
        if slot(n).exists() {
            fs::rename(slot(n), slot(n + 1))
                .with_context(|| format!("rotate {} to .{}", path.display(), n + 1))?;
        }
    }
    fs::rename(path, slot(1)).with_context(|| format!("rotate {}", path.display()))?;
    Ok(())
}

/// UTC timestamp for a block header. SQLite already links the date formatting
/// that Prometheus consumers expect, so no date crate is added for one line.
fn utc_now() -> String {
    let unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0);
    rusqlite::Connection::open_in_memory()
        .and_then(|conn| {
            conn.query_row(
                "SELECT strftime('%Y-%m-%dT%H:%M:%SZ', ?1, 'unixepoch')",
                [unix as i64],
                |row| row.get(0),
            )
        })
        .unwrap_or_else(|_| unix.to_string())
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

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("skillrouter-metrics-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn slot(path: &Path, n: usize) -> PathBuf {
        PathBuf::from(format!("{}.{n}", path.display()))
    }

    fn rotated_count(path: &Path) -> usize {
        let dir = path.parent().unwrap();
        fs::read_dir(dir)
            .unwrap()
            .filter(|entry| {
                let name = entry
                    .as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .into_owned();
                name.starts_with(&format!("{}.", path.file_name().unwrap().to_string_lossy()))
            })
            .count()
    }

    #[test]
    fn appends_a_timestamped_block_and_creates_the_directory() {
        let dir = temp_dir("append");
        let path = dir.join("nested/deeper/metrics.log");
        let limits = LogLimits {
            max_bytes: DEFAULT_LOG_MAX_BYTES,
            keep: 3,
        };
        append_snapshot(&path, "# HELP a one\n", &limits).unwrap();
        append_snapshot(&path, "# HELP b two\n", &limits).unwrap();

        let text = fs::read_to_string(&path).unwrap();
        let headers: Vec<&str> = text
            .lines()
            .filter(|line| line.starts_with("# skillrouter metrics "))
            .collect();
        assert_eq!(headers.len(), 2);
        let stamp = headers[0].split(' ').nth(3).unwrap();
        assert!(stamp.ends_with('Z') && stamp.contains('T'), "{stamp}");
        assert!(text.contains("# HELP a one") && text.contains("# HELP b two"));
        assert_eq!(rotated_count(&path), 0);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn rotates_when_the_next_block_would_exceed_the_limit() {
        let dir = temp_dir("rotate");
        let path = dir.join("metrics.log");
        let block = format!("# HELP x filler\n{}\n", "z".repeat(100));
        let limits = LogLimits {
            max_bytes: 200,
            keep: 3,
        };
        append_snapshot(&path, &block, &limits).unwrap();
        assert_eq!(rotated_count(&path), 0);
        append_snapshot(&path, &block, &limits).unwrap();
        assert!(slot(&path, 1).exists());
        assert!(fs::metadata(&path).unwrap().len() < limits.max_bytes);
        let old = fs::read_to_string(slot(&path, 1)).unwrap();
        assert!(old.starts_with("# skillrouter metrics "));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn keeps_only_the_configured_number_of_files() {
        let dir = temp_dir("keep");
        let path = dir.join("metrics.log");
        let block = format!("{}\n", "z".repeat(120));
        let limits = LogLimits {
            max_bytes: 200,
            keep: 2,
        };
        for _ in 0..8 {
            append_snapshot(&path, &block, &limits).unwrap();
        }
        assert_eq!(rotated_count(&path), 2);
        assert!(slot(&path, 1).exists() && slot(&path, 2).exists());
        assert!(!slot(&path, 3).exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn garbage_rotation_variables_fall_back_to_defaults() {
        assert_eq!(parse_number("X", Some("abc"), 7u64), 7);
        assert_eq!(parse_number("X", Some("  "), 7u64), 7);
        assert_eq!(parse_number("X", None, 7u64), 7);
        assert_eq!(parse_number("X", Some("42"), 7u64), 42);

        // SAFETY: this test owns SKILLROUTER_METRICS_LOG_KEEP; no other test
        // reads or writes it, and the variable is restored before returning.
        unsafe { std::env::set_var("SKILLROUTER_METRICS_LOG_KEEP", "not-a-number") };
        assert_eq!(log_limits().keep, DEFAULT_LOG_KEEP);
        unsafe { std::env::set_var("SKILLROUTER_METRICS_LOG_KEEP", "3") };
        assert_eq!(log_limits().keep, 3);
        unsafe { std::env::remove_var("SKILLROUTER_METRICS_LOG_KEEP") };
    }
}
