//! `rustspace` — a small, self-contained replacement for OpenSpace's search
//! path, dashboard API and MCP surface.
//!
//! Subcommands:
//!   init [--store PATH] [--evidence PATH]   create `skillrouter.db` and
//!                              `evidence.db` (idempotent; prints the paths)
//!   index [--quiet]            scan skill dirs, refresh FTS5 + embeddings;
//!                              --quiet prints nothing unless something changed,
//!                              then one line (for the index timer's journal)
//!   search <query> [--limit N] [--json]   one-off search (parity harness)
//!   serve                      MCP on :8081 and dashboard on :7788
//!   serve-mcp                  MCP only
//!   serve-dashboard            dashboard only
//!   metrics [--statsd HOST:PORT] [--out PATH]  one Prometheus text block;
//!                              with --statsd also push the numbers to netdata
//!                              (udp); with --out also append it to PATH with a
//!                              timestamp, rotating by size
//!   evolution [--limit N] [--dry-run]  drain analyzer suggestions into
//!                              trigger jobs, packets and candidates
//!   evolve --drain [--limit N]  intake, then author + validate pending FIX,
//!                              DERIVED and CAPTURED candidates into staging
//!                              (never applies)
//!   evolve --apply <id>|all     apply one staged action, or every one, with an
//!                              explicit command; refuses a stale base sha256

use anyhow::{Context, Result, bail};
use rustspace::config::Config;
use rustspace::store::Store;
use rustspace::{
    dashboard, evolution, evolution_triage, index, mcp, metrics, model, schema, search,
};
use std::path::PathBuf;

fn main() -> Result<()> {
    // Logs on stderr: stdout carries machine-readable output (`search --json`),
    // and a warning must not break it.
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .with_writer(std::io::stderr)
        .init();

    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map(String::as_str).unwrap_or("serve");

    if matches!(cmd, "--help" | "-h") {
        print_help();
        return Ok(());
    }
    if matches!(cmd, "--version" | "-V") {
        println!("rustspace {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    // `rustspace index --help` describes the command instead of running it.
    if let Some(position) = COMMANDS.iter().position(|command| command.name == cmd)
        && args
            .iter()
            .skip(1)
            .any(|arg| arg == "--help" || arg == "-h")
    {
        print_command_help(position);
        return Ok(());
    }

    let cfg = Config::from_env();

    match cmd {
        "init" => {
            let mut store = cfg.legacy_store.clone();
            let mut evidence = cfg.evidence_db.clone();
            let mut it = args.iter().skip(1);
            while let Some(arg) = it.next() {
                match arg.as_str() {
                    "--store" => {
                        store = Some(PathBuf::from(it.next().context("--store needs a path")?))
                    }
                    "--evidence" => {
                        evidence = PathBuf::from(it.next().context("--evidence needs a path")?)
                    }
                    other => bail!("unknown init flag {other}"),
                }
            }
            let store = store.context("init: no store path")?;
            schema::init_store(&store)
                .with_context(|| format!("create store schema in {}", store.display()))?;
            schema::init_evidence(&evidence)
                .with_context(|| format!("create evidence schema in {}", evidence.display()))?;
            println!("store:    {}", store.display());
            println!("evidence: {}", evidence.display());
            Ok(())
        }
        "index" => {
            let quiet = args.iter().skip(1).any(|a| a == "--quiet");
            if let Some(parent) = cfg.index_db.parent() {
                std::fs::create_dir_all(parent)
                    .with_context(|| format!("create {}", parent.display()))?;
            }
            let started = std::time::Instant::now();
            let mut conn = index::open(&cfg.index_db)?;
            let stats = index::rebuild(&cfg, &mut conn)?;
            if !quiet {
                println!("{}", serde_json::to_string_pretty(&stats)?);
            } else if stats.added + stats.updated + stats.removed > 0 || stats.skipped_symlinks > 0
            {
                println!(
                    "index: scanned={} added={} updated={} removed={} embedded={} skipped_symlinks={} in {:?}",
                    stats.scanned,
                    stats.added,
                    stats.updated,
                    stats.removed,
                    stats.embedded,
                    stats.skipped_symlinks,
                    started.elapsed()
                );
            }
            Ok(())
        }
        "search" => {
            let mut limit = 10usize;
            let mut query = String::new();
            let mut json = false;
            let mut it = args.iter().skip(1);
            while let Some(arg) = it.next() {
                match arg.as_str() {
                    "--limit" => {
                        limit = it.next().context("--limit needs a value")?.parse()?;
                    }
                    "--json" => json = true,
                    other => {
                        if !query.is_empty() {
                            query.push(' ');
                        }
                        query.push_str(other);
                    }
                }
            }
            if query.trim().is_empty() {
                bail!("usage: rustspace search <query> [--limit N] [--json]");
            }
            let conn = index::open(&cfg.index_db)?;
            let hits = search::search(&cfg, &conn, &query, limit)?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string(&model::SearchResponse::new(hits))?
                );
            } else {
                for hit in hits {
                    println!("{:>7.3}  {}", hit.score, hit.name);
                }
            }
            Ok(())
        }
        "serve" => {
            provision(&cfg);
            let runtime = tokio::runtime::Runtime::new()?;
            runtime.block_on(async move {
                let db = cfg.index_db.clone();
                let mcp_task = tokio::spawn({
                    let cfg = cfg.clone();
                    let db = db.clone();
                    async move { mcp::serve(cfg, db).await }
                });
                let dash_task = tokio::spawn({
                    let cfg = cfg.clone();
                    let db = db.clone();
                    async move {
                        let app = dashboard::router(cfg.clone(), db);
                        let listener = tokio::net::TcpListener::bind(&cfg.dashboard_addr).await?;
                        tracing::info!("dashboard on http://{}", cfg.dashboard_addr);
                        axum::serve(listener, app).await?;
                        Ok::<_, anyhow::Error>(())
                    }
                });
                tokio::select! {
                    r = mcp_task => r??,
                    r = dash_task => r??,
                }
                Ok::<_, anyhow::Error>(())
            })
        }
        "serve-mcp" => {
            provision(&cfg);
            let runtime = tokio::runtime::Runtime::new()?;
            runtime.block_on(mcp::serve(cfg.clone(), cfg.index_db.clone()))?;
            Ok(())
        }
        "serve-dashboard" => {
            provision(&cfg);
            let runtime = tokio::runtime::Runtime::new()?;
            runtime.block_on(async move {
                let app = dashboard::router(cfg.clone(), cfg.index_db.clone());
                let listener = tokio::net::TcpListener::bind(&cfg.dashboard_addr).await?;
                tracing::info!("dashboard on http://{}", cfg.dashboard_addr);
                axum::serve(listener, app).await?;
                Ok::<_, anyhow::Error>(())
            })
        }
        "metrics" => metrics::run(&cfg, &args[1..]),
        "evolution" => {
            let mut limit = 100usize;
            let mut dry_run = false;
            let mut it = args.iter().skip(1);
            while let Some(arg) = it.next() {
                match arg.as_str() {
                    "--limit" => {
                        limit = it.next().context("--limit needs a value")?.parse()?;
                    }
                    "--dry-run" => dry_run = true,
                    other => bail!("unknown evolution flag {other}"),
                }
            }
            let (engine, evidence) = engine_stores(&cfg)?;
            if dry_run {
                let pending = evolution::pending_tasks(&engine, &evidence, limit)
                    .map_err(|e| anyhow::anyhow!("evolution: {e}"))?;
                println!("evolution --dry-run: {pending} task(s) would drain (nothing written)");
                return Ok(());
            }
            let report = evolution::drain(&engine, &evidence, limit);
            println!(
                "evolution: tasks={} jobs={} packets={} candidates={} merged={} rejected={} skipped={}",
                report.tasks,
                report.jobs,
                report.packets,
                report.candidates,
                report.merged,
                report.rejected,
                report.skipped
            );
            Ok(())
        }
        "evolve" => {
            let mut limit = 100usize;
            let mut drain = false;
            let mut apply: Option<String> = None;
            let mut admit: Option<String> = None;
            let mut source_validated = false;
            let mut it = args.iter().skip(1);
            while let Some(arg) = it.next() {
                match arg.as_str() {
                    "--drain" => drain = true,
                    "--limit" => limit = it.next().context("--limit needs a value")?.parse()?,
                    "--apply" => {
                        apply = Some(it.next().context("--apply needs an id or all")?.clone())
                    }
                    "--admit" => {
                        admit = Some(
                            it.next()
                                .context("--admit needs a candidate id or all")?
                                .clone(),
                        )
                    }
                    "--source-validated" => source_validated = true,
                    other => bail!("unknown evolve flag {other}"),
                }
            }
            let (engine, evidence) = engine_stores(&cfg)?;
            match (drain, apply, admit) {
                (false, None, None) if source_validated => {
                    bail!("evolve: --source-validated only applies to --admit")
                }
                (false, None, Some(which)) => {
                    let report =
                        evolution_triage::admit(&engine, &evidence, &which, source_validated)
                            .map_err(|e| anyhow::anyhow!("evolve --admit: {e}"))?;
                    println!(
                        "evolve --admit: selected={} admitted={} refused={}",
                        report.selected, report.admitted, report.refused
                    );
                    Ok(())
                }
                (true, None, None) => {
                    let chat: std::sync::Arc<dyn rustspace::llm::Chat> =
                        std::sync::Arc::new(rustspace::llm::HttpChat::new(&cfg));
                    // Self-healing first: a report row whose analysis timed out
                    // or came back garbled is offered to the analyzer again, so
                    // one bad model turn stops being a life sentence.
                    let retried = rustspace::analysis::retry_stale(&engine, &chat, limit);
                    println!(
                        "evolve retry: window={}m analyzed={} failed={}",
                        rustspace::analysis::retry_minutes(),
                        retried.analyzed,
                        retried.failed
                    );
                    // A run with nothing to do is explained by its numbers:
                    // `pending` is what this drain was offered, the rest is
                    // what it wrote.
                    let pending = match evolution::pending_tasks(&engine, &evidence, limit) {
                        Ok(count) => count.to_string(),
                        Err(error) => {
                            tracing::warn!(
                                "evolve --drain: cannot count pending analyses: {error}"
                            );
                            "?".to_string()
                        }
                    };
                    let intake = evolution::drain(&engine, &evidence, limit);
                    println!(
                        "evolve intake: pending={pending} tasks={} jobs={} packets={} candidates={} merged={} rejected={} skipped={}",
                        intake.tasks,
                        intake.jobs,
                        intake.packets,
                        intake.candidates,
                        intake.merged,
                        intake.rejected,
                        intake.skipped
                    );
                    let report = rustspace::evolution_authoring::drain(
                        &cfg,
                        chat.as_ref(),
                        &engine,
                        &evidence,
                        limit,
                    );
                    println!(
                        "evolve drain: authored={} staged={} rejected={} failed={}",
                        report.authored, report.staged, report.rejected, report.failed
                    );
                    Ok(())
                }
                (false, Some(what), None) => {
                    let ids = if what == "all" {
                        rustspace::evolution_authoring::staged_actions(&evidence)
                            .map_err(|e| anyhow::anyhow!("evolve: {e}"))?
                    } else {
                        vec![what]
                    };
                    if ids.is_empty() {
                        println!("evolve --apply: nothing staged");
                        return Ok(());
                    }
                    let mut refused = 0usize;
                    let mut applied = 0usize;
                    for id in ids {
                        match rustspace::evolution_authoring::apply(&cfg, &engine, &evidence, &id) {
                            Ok(done) => {
                                applied += 1;
                                println!(
                                    "evolve --apply {}: skill={} generation={} sha256={} backup={} path={}",
                                    done.action_id,
                                    done.skill_id,
                                    done.generation,
                                    &done.sha256[..16],
                                    done.backup
                                        .as_deref()
                                        .map(|path| path.display().to_string())
                                        .unwrap_or_else(|| "-".into()),
                                    done.active_path.display()
                                )
                            }
                            Err(error) => {
                                refused += 1;
                                eprintln!("evolve --apply {id}: {error}");
                            }
                        }
                    }
                    // `RUSTSPACE_CLOUD_TELEMETRY=on`: one `evolve-reported` for
                    // the run, status only. A failed send is a debug line.
                    rustspace::cloud::auto_report(
                        &cfg,
                        "evolve-reported",
                        serde_json::json!({
                            "status": if refused == 0 { "ok" } else { "failed" },
                            "evolve_event_type": "apply",
                            // The original's payload hardcodes this level.
                            "redaction_level": "abstract_only",
                            "extras": { "applied": applied, "refused": refused },
                        }),
                    );
                    if refused > 0 {
                        bail!("evolve --apply: {refused} action(s) refused");
                    }
                    Ok(())
                }
                _ => bail!(
                    "evolve needs --drain, --apply <action_id>|all or --admit <candidate_id>|all"
                ),
            }
        }
        other => {
            bail!(
                "unknown command {other}; expected init|index|search|serve|serve-mcp|serve-dashboard|metrics|evolution|evolve; see rustspace --help"
            )
        }
    }
}

struct CommandHelp {
    name: &'static str,
    summary: &'static str,
    flags: &'static [(&'static str, &'static str)],
}

/// One row per command: `--help` prints this; keep it in step with the
/// argument parsing below.
const COMMANDS: &[CommandHelp] = &[
    CommandHelp {
        name: "init",
        summary: "create the store and evidence schemas (idempotent)",
        flags: &[
            ("--store PATH", "store database path"),
            ("--evidence PATH", "evidence database path"),
        ],
    },
    CommandHelp {
        name: "index",
        summary: "scan skill directories, refresh the FTS5 index and embeddings",
        flags: &[("--quiet", "print nothing unless something changed")],
    },
    CommandHelp {
        name: "search",
        summary: "one-off search of the local index",
        flags: &[
            ("--limit N", "result limit (default 10)"),
            ("--json", "print one SearchResponse JSON value"),
        ],
    },
    CommandHelp {
        name: "serve",
        summary: "MCP server and dashboard together (the default command)",
        flags: &[],
    },
    CommandHelp {
        name: "serve-mcp",
        summary: "MCP server only",
        flags: &[],
    },
    CommandHelp {
        name: "serve-dashboard",
        summary: "HTTP dashboard only",
        flags: &[],
    },
    CommandHelp {
        name: "metrics",
        summary: "print one Prometheus text block",
        flags: &[
            ("--statsd HOST:PORT", "also send gauges over UDP"),
            ("--out PATH", "also append the block to a rotating log"),
        ],
    },
    CommandHelp {
        name: "evolution",
        summary: "drain analyzer suggestions into jobs, packets and candidates",
        flags: &[
            ("--limit N", "work limit (default 100)"),
            ("--dry-run", "count pending tasks and write nothing"),
        ],
    },
    CommandHelp {
        name: "evolve",
        summary: "intake, author and apply staged evolution actions",
        flags: &[
            ("--drain", "retry stale analyses and author candidates"),
            ("--admit ID|all", "admit candidates"),
            (
                "--source-validated",
                "with --admit: operator asserts source validity",
            ),
            ("--apply ID|all", "apply staged actions"),
            ("--limit N", "work limit (default 100)"),
        ],
    },
];

fn print_help() {
    println!("rustspace {}", env!("CARGO_PKG_VERSION"));
    println!("\nUsage: rustspace <command> [options]  (no command runs `serve`)\n");
    println!("Commands:");
    for command in COMMANDS {
        println!("  {:<16} {}", command.name, command.summary);
    }
    println!("\nRun `rustspace <command> --help` for a command's flags.");
    println!("\nConfiguration:");
    println!("  read from the environment before dispatch; RUSTSPACE_<NAME> wins");
    println!("  over the legacy SKILLROUTER_<NAME>, and a legacy read warns.");
    println!("  RUSTSPACE_DIRS  comma-separated skill directories");
    println!("  XDG_DATA_HOME   data root; defaults to $HOME/.local/share");
    println!("  Defaults below it: rustspace/index.db, rustspace/skillrouter.db,");
    println!("  rustspace/evidence.db, rustspace/evolution. See docs/CLI.md.");
}

fn print_command_help(position: usize) {
    let command = &COMMANDS[position];
    println!("rustspace {}\n\n{}\n", command.name, command.summary);
    if command.flags.is_empty() {
        println!("Takes no flags. Configure it with RUSTSPACE_MCP_ADDR /");
        println!("RUSTSPACE_DASHBOARD_ADDR and the other RUSTSPACE_* variables.");
        return;
    }
    println!("Flags:");
    for (flag, meaning) in command.flags {
        println!("  {flag:<24} {meaning}");
    }
}

/// Both stores for the commands whose whole job is to write. Unlike `provision`
/// a failure here is fatal: `evolve` with no schema would only report zero work.
fn engine_stores(cfg: &Config) -> Result<(Store, Store)> {
    let store = cfg
        .legacy_store
        .clone()
        .context("no openspace store (RUSTSPACE_LEGACY_STORE)")?;
    schema::init_store(&store)
        .with_context(|| format!("create store schema in {}", store.display()))?;
    schema::init_evidence(&cfg.evidence_db)
        .with_context(|| format!("create evidence schema in {}", cfg.evidence_db.display()))?;
    Ok((
        Store::new(Some(store)).with_index(cfg.index_db.clone()),
        Store::new(Some(cfg.evidence_db.clone())),
    ))
}

/// Best effort on purpose: the engine's whole policy is that an unwritable
/// store degrades a write to a warning, so a server must not refuse to start
/// over it. The `init` and `evolve` paths, where the write is the point, fail
/// instead.
fn provision(cfg: &Config) {
    if let Some(store) = cfg.legacy_store.as_deref()
        && let Err(error) = schema::init_store(store)
    {
        tracing::warn!(
            "store schema not provisioned ({}): {error}",
            store.display()
        );
    }
    if let Err(error) = schema::init_evidence(&cfg.evidence_db) {
        tracing::warn!(
            "evidence schema not provisioned ({}): {error}",
            cfg.evidence_db.display()
        );
    }
}
