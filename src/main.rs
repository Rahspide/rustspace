//! `skillrouter` — a small, self-contained replacement for OpenSpace's search
//! path, dashboard API and MCP surface.
//!
//! Subcommands:
//!   index [--quiet]            scan skill dirs, refresh FTS5 + embeddings;
//!                              --quiet prints nothing unless something changed,
//!                              then one line (for the index timer's journal)
//!   search <query> [--limit N] [--json]   one-off search (parity harness)
//!   serve                      MCP on :8081 and dashboard on :7788
//!   serve-mcp                  MCP only
//!   serve-dashboard            dashboard only
//!   metrics [--statsd HOST:PORT]  one Prometheus text block; with --statsd
//!                              also push the numbers to netdata (udp)
//!   evolution [--limit N] [--dry-run]  drain analyzer suggestions into
//!                              trigger jobs, packets and candidates
//!   evolve --drain [--limit N]  intake, then author + validate pending FIX,
//!                              DERIVED and CAPTURED candidates into staging
//!                              (never applies)
//!   evolve --apply <id>|all     apply one staged action, or every one, with an
//!                              explicit command; refuses a stale base sha256

use anyhow::{Context, Result, bail};
use skillrouter::config::Config;
use skillrouter::store::Store;
use skillrouter::{dashboard, evolution, evolution_triage, index, mcp, metrics, model, search};

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map(String::as_str).unwrap_or("serve");
    let cfg = Config::from_env();

    match cmd {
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
            } else if stats.added + stats.updated + stats.removed > 0 {
                println!(
                    "index: scanned={} added={} updated={} removed={} embedded={} in {:?}",
                    stats.scanned,
                    stats.added,
                    stats.updated,
                    stats.removed,
                    stats.embedded,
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
                bail!("usage: skillrouter search <query> [--limit N] [--json]");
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
            let runtime = tokio::runtime::Runtime::new()?;
            runtime.block_on(mcp::serve(cfg.clone(), cfg.index_db.clone()))?;
            Ok(())
        }
        "serve-dashboard" => {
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
            let engine = Store::new(cfg.legacy_store.clone());
            if engine.path().is_none() {
                bail!("evolution: no openspace store (SKILLROUTER_LEGACY_STORE)");
            }
            if !cfg.evidence_db.is_file() {
                bail!(
                    "evolution: no evidence store at {}",
                    cfg.evidence_db.display()
                );
            }
            if dry_run {
                let evidence = Store::new(Some(cfg.evidence_db.clone()));
                let pending = evolution::pending_tasks(&engine, &evidence, limit)
                    .map_err(|e| anyhow::anyhow!("evolution: {e}"))?;
                println!("evolution --dry-run: {pending} task(s) would drain (nothing written)");
                return Ok(());
            }
            let report =
                evolution::drain(&engine, &Store::new(Some(cfg.evidence_db.clone())), limit);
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
            let engine = Store::new(cfg.legacy_store.clone());
            if engine.path().is_none() {
                bail!("evolve: no openspace store (SKILLROUTER_LEGACY_STORE)");
            }
            let evidence = Store::new(Some(cfg.evidence_db.clone()));
            if !cfg.evidence_db.is_file() {
                bail!("evolve: no evidence store at {}", cfg.evidence_db.display());
            }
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
                    let intake = evolution::drain(&engine, &evidence, limit);
                    println!(
                        "evolve intake: tasks={} jobs={} packets={} candidates={} merged={} rejected={} skipped={}",
                        intake.tasks,
                        intake.jobs,
                        intake.packets,
                        intake.candidates,
                        intake.merged,
                        intake.rejected,
                        intake.skipped
                    );
                    let chat = skillrouter::llm::HttpChat::new(&cfg);
                    let report = skillrouter::evolution_authoring::drain(
                        &cfg, &chat, &engine, &evidence, limit,
                    );
                    println!(
                        "evolve drain: authored={} staged={} rejected={} failed={}",
                        report.authored, report.staged, report.rejected, report.failed
                    );
                    Ok(())
                }
                (false, Some(what), None) => {
                    let ids = if what == "all" {
                        skillrouter::evolution_authoring::staged_actions(&evidence)
                            .map_err(|e| anyhow::anyhow!("evolve: {e}"))?
                    } else {
                        vec![what]
                    };
                    if ids.is_empty() {
                        println!("evolve --apply: nothing staged");
                        return Ok(());
                    }
                    let mut refused = 0usize;
                    for id in ids {
                        match skillrouter::evolution_authoring::apply(&cfg, &engine, &evidence, &id)
                        {
                            Ok(done) => println!(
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
                            ),
                            Err(error) => {
                                refused += 1;
                                eprintln!("evolve --apply {id}: {error}");
                            }
                        }
                    }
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
                "unknown command {other}; expected index|search|serve|serve-mcp|serve-dashboard|metrics|evolution|evolve"
            )
        }
    }
}
