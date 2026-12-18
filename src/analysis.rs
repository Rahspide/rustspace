//! The caller's half of the loop: what happened after the skill was handed
//! over.
//!
//! `report_task_result` lands in `report_result`, which writes the thin row:
//! task outcome and the caller's note. `analyze` then reads that row, the
//! task's `skill_events` and the skill bodies, asks the model (§7), and
//! upgrades the same row in place with what the analyzer derives: tool issues,
//! per-skill `skill_applied` judgments, phase failures and evolution
//! suggestions — the input the evolution step consumes. `task_completed` is
//! not one of them: the row is a delegated report, so the caller's `status`
//! stays the truth and a contrary model verdict only becomes a note.
//!
//! The analyzer is tool-less on purpose (§25.4): the vendored prompt dropped
//! its `read`/`ls`/`bash` claim because nothing here can run tools, and the
//! prompt says so. The deviation is recorded at the prompt itself.
//!
//! `analyzed_by` decides who owns the row. The two report values mean "raw
//! outcome, not yet read"; `ANALYZER` means final. Anything else is a foreign
//! writer and is left alone.
//!
//! Counters (`skill_records.total_*`, `skill_events`, trust observations) are
//! written once by `report_result` from the task-level outcome. The analyzer
//! refines judgments only: re-applying §16.3's arithmetic here would count one
//! task twice.

use crate::llm::{Chat, chat_json};
use crate::store::{Store, stamp_iso};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::sync::{Arc, mpsc};
use std::time::Duration;

/// The analyzer's own marker in `execution_analyses.analyzed_by`. A row that
/// carries it is final; re-reporting the same task skips the model.
pub const ANALYZER: &str = "execution_analyzer";

/// `analyzed_by` values `analyze` may replace: rows written from a caller's
/// report, before anything read the trace.
pub const REPORT_ANALYZED_BY: [&str; 2] = ["task_result", "report_task_result"];

/// How long a report row may stay unanalyzed before `evolve --drain` offers it
/// to the analyzer again: a model timeout or a garbled reply leaves the row as
/// the report wrote it, so a later pass can still finish the job.
/// `RUSTSPACE_ANALYZE_RETRY_MINUTES` overrides it.
pub const RETRY_MINUTES: i64 = 30;

/// Rows one retry pass hands to the model at most, whatever `limit` the drain
/// was given: a model outage must not burn a hundred 60 s calls.
/// `RUSTSPACE_ANALYZE_RETRY_LIMIT` overrides it.
pub const RETRY_LIMIT: usize = 10;

/// A pass stops after this many failures in a row: the model is down or the
/// prompt is broken, and the remaining rows would fail the same way.
const RETRY_MAX_FAILURES: usize = 3;

/// Hard bound on the one model call. The transport's own socket timeout is
/// 120 s, so the call runs on a detached thread and the caller stops waiting
/// here; the thread is left to finish (and be dropped) on its own.
pub const ANALYZER_TIMEOUT: Duration = Duration::from_secs(60);

/// Per-skill cap on the `SKILL.md` body handed to the model (§7: 8 000).
const SKILL_BODY_CHARS: usize = 8_000;

/// What `report_result` found. The tool answers `recorded` for both success
/// outcomes; `AlreadyRecorded` is idempotence, not an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportOutcome {
    Recorded,
    /// `execution_analyses` already has this `task_id`; nothing was written.
    AlreadyRecorded,
    /// No `skill_events` row carries this `task_id`.
    UnknownTask,
}

/// What `analyze` did. `analyzed:false` always carries the reason; the raw row
/// is untouched in that case.
#[derive(Debug, Clone)]
pub struct Analyzed {
    pub analyzed: bool,
    pub reason: Option<String>,
    pub suggestions: usize,
}

fn not_analyzed(reason: impl Into<String>) -> Analyzed {
    Analyzed {
        analyzed: false,
        reason: Some(reason.into()),
        suggestions: 0,
    }
}

/// Record one reported task result in one transaction.
pub fn report_result(
    store: &Store,
    task_id: &str,
    completed: bool,
    summary: &str,
    details: Option<&str>,
) -> Result<ReportOutcome, String> {
    let conn = store
        .connect()
        .map_err(|e| format!("store unavailable: {e}"))?;
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;

    let skills = used_skills(&tx, task_id).map_err(|e| e.to_string())?;
    if skills.is_empty() {
        return Ok(ReportOutcome::UnknownTask);
    }
    if analysis_exists(&tx, task_id).map_err(|e| e.to_string())? {
        return Ok(ReportOutcome::AlreadyRecorded);
    }

    let now = stamp_iso();
    let note = compose_note(summary, details);
    let analysis_id =
        insert_analysis(&tx, task_id, completed, &note, &now).map_err(|e| e.to_string())?;
    for skill_id in &skills {
        write_skill_rows(&tx, analysis_id, skill_id, task_id, completed, &note, &now)
            .map_err(|e| e.to_string())?;
    }

    tx.commit().map_err(|e| e.to_string())?;
    Ok(ReportOutcome::Recorded)
}

/// Distinct skills the trajectory recorded for this task. `trajectory::record`
/// already resolved them to store ids when it could.
fn used_skills(conn: &Connection, task_id: &str) -> rusqlite::Result<Vec<String>> {
    let mut stmt = conn.prepare("SELECT DISTINCT skill_id FROM skill_events WHERE task_id = ?1")?;
    let rows = stmt.query_map([task_id], |r| r.get(0))?;
    rows.collect()
}

fn analysis_exists(conn: &Connection, task_id: &str) -> rusqlite::Result<bool> {
    let found: Option<i64> = conn
        .query_row(
            "SELECT id FROM execution_analyses WHERE task_id = ?1",
            [task_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(found.is_some())
}

fn insert_analysis(
    conn: &Connection,
    task_id: &str,
    completed: bool,
    note: &str,
    now: &str,
) -> rusqlite::Result<i64> {
    // Everything the analyzer derives stays empty or zero: no tool issues, no
    // phase failures, no suggestions, no candidate.
    conn.execute(
        "INSERT INTO execution_analyses
             (task_id, timestamp, task_completed, execution_note, tool_issues,
              skill_phase_failed_skill_ids, candidate_for_evolution,
              evolution_suggestions, analyzed_by, analyzed_at)
         VALUES (?1, ?2, ?3, ?4, '[]', '[]', 0, '[]', 'report_task_result', ?2)",
        params![task_id, now, completed as i64, note],
    )?;
    Ok(conn.last_insert_rowid())
}

/// One judgment, one counter bump, one `skill_events` row. A task-level report
/// says nothing per skill, so `skill_applied` follows the task and the note
/// stays empty; the analyzer refines both.
fn write_skill_rows(
    conn: &Connection,
    analysis_id: i64,
    skill_id: &str,
    task_id: &str,
    completed: bool,
    note: &str,
    now: &str,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO skill_judgments (analysis_id, skill_id, skill_applied, note)
         VALUES (?1, ?2, ?3, '')",
        params![analysis_id, skill_id, completed as i64],
    )?;
    let (event_type, applied, fallback) = if completed {
        ("completed", 1i64, 0i64)
    } else {
        ("fallback", 0, 1)
    };
    // §16.3 step 2. With applied = completed and no phase failures, the
    // completion lands only on a completed task and the fallback on the rest.
    conn.execute(
        "UPDATE skill_records
            SET total_applied = total_applied + ?2,
                total_completions = total_completions + ?2,
                total_fallbacks = total_fallbacks + ?3,
                last_updated = ?4
          WHERE skill_id = ?1",
        params![skill_id, applied, fallback, now],
    )?;
    conn.execute(
        "INSERT INTO skill_events
             (skill_id, skill_name, event_type, source, task_id, metadata, created_at)
         VALUES (?1, COALESCE((SELECT name FROM skill_records WHERE skill_id = ?1), ?1),
                 ?2, 'task_result', ?3, ?4, ?5)",
        params![
            skill_id,
            event_type,
            task_id,
            json!({"status": if completed { "success" } else { "failed" }, "summary": note})
                .to_string(),
            now
        ],
    )?;
    // Trust observations carry a FK to skill_records; a skill the store does
    // not know simply gets none. A success with no summary or details is not
    // evidence (the caller reported nothing); a failure is always one.
    if !completed || !note.is_empty() {
        conn.execute(
            "INSERT OR IGNORE INTO skill_trust_observations
                 (skill_id, observation_id, task_id, outcome, source, evidence_refs_json, created_at)
             SELECT ?1, ?2, ?3, ?4, 'task_result', ?5, ?6
              WHERE EXISTS (SELECT 1 FROM skill_records WHERE skill_id = ?1)",
            params![
                skill_id,
                format!("task:{task_id}"),
                task_id,
                if completed { "success" } else { "failure" },
                json!([format!("analysis:{task_id}")]).to_string(),
                now
            ],
        )?;
    }
    if !completed {
        demote_if_trusted(conn, skill_id, task_id, now)?;
    }
    Ok(())
}

/// A failure takes a trusted skill back to provisional, except an imported
/// skill that was never promoted here (the 2543 imported rows stay trusted).
/// The event is written only when the row actually moved.
fn demote_if_trusted(
    conn: &Connection,
    skill_id: &str,
    task_id: &str,
    now: &str,
) -> rusqlite::Result<()> {
    let changed = conn.execute(
        "UPDATE skill_records
            SET trust_state = 'provisional'
          WHERE skill_id = ?1
            AND trust_state = 'trusted'
            AND (lineage_origin <> 'imported'
                 OR EXISTS (SELECT 1 FROM skill_events
                             WHERE skill_id = ?1 AND event_type = 'trust_promoted'))",
        [skill_id],
    )?;
    if changed == 1 {
        conn.execute(
            "INSERT INTO skill_events
                 (skill_id, skill_name, event_type, source, task_id, metadata, created_at)
             VALUES (?1, COALESCE((SELECT name FROM skill_records WHERE skill_id = ?1), ?1),
                     'trust_demoted', 'task_result', ?2, ?3, ?4)",
            params![
                skill_id,
                task_id,
                json!({
                    "task_id": task_id,
                    "observation_id": format!("task:{task_id}"),
                    "reason": "task_failure",
                })
                .to_string(),
                now
            ],
        )?;
    }
    Ok(())
}

fn compose_note(summary: &str, details: Option<&str>) -> String {
    let summary = summary.trim();
    let details = details.map(str::trim).filter(|d| !d.is_empty());
    match (summary.is_empty(), details) {
        (true, None) => String::new(),
        (false, None) => summary.to_string(),
        (true, Some(d)) => d.to_string(),
        (false, Some(d)) => format!("{summary}\n\n{d}"),
    }
}

/// Analyze one reported task and upgrade its row in place.
///
/// Idempotency rule: a row whose `analyzed_by` is `ANALYZER` is final and this
/// returns `analyzed:true` without a model call, so re-reporting the same
/// `task_id` is safe and a failed analysis (row still a report row) is retried
/// by the next report. Rows owned by any other writer are left alone.
pub fn analyze(store: &Store, chat: &Arc<dyn Chat>, task_id: &str) -> Analyzed {
    let ctx = match load(store, task_id) {
        Ok(Some(ctx)) => ctx,
        Ok(None) => return not_analyzed(format!("unknown task_id: {task_id}")),
        Err(error) => return not_analyzed(format!("store unavailable: {error}")),
    };
    if ctx.analyzed_by == ANALYZER {
        return Analyzed {
            analyzed: true,
            reason: Some("already analyzed".into()),
            suggestions: 0,
        };
    }
    if !REPORT_ANALYZED_BY.contains(&ctx.analyzed_by.as_str()) {
        return not_analyzed(format!(
            "row written by '{}', not a report row",
            ctx.analyzed_by
        ));
    }

    let raw = match ask(chat, SYSTEM_PROMPT, &user_prompt(&ctx)) {
        Ok(raw) => raw,
        Err(reason) => return not_analyzed(reason),
    };
    let parsed = match parse(&raw, &ctx) {
        Ok(parsed) => parsed,
        Err(reason) => return not_analyzed(reason),
    };
    match write(store, &ctx, &parsed) {
        Ok(()) => Analyzed {
            analyzed: true,
            reason: None,
            suggestions: parsed.suggestions.len(),
        },
        Err(error) => not_analyzed(format!("store write failed: {error}")),
    }
}

/// What one self-healing pass did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Retried {
    pub analyzed: usize,
    pub failed: usize,
}

/// Re-analyze the report rows older than `retry_minutes()`, oldest first, up to
/// `limit`. A row whose analysis failed stays a report row, so this is the same
/// call `report_task_result` makes, run again: `analyze` is idempotent, and a
/// row it already upgraded is not in the window (`analyzed_by` is `ANALYZER`).
pub fn retry_stale(store: &Store, chat: &Arc<dyn Chat>, limit: usize) -> Retried {
    retry_stale_with(store, chat, limit.min(retry_limit()), RETRY_MAX_FAILURES)
}

/// [`retry_stale`] with both bounds explicit, for the tests.
fn retry_stale_with(
    store: &Store,
    chat: &Arc<dyn Chat>,
    limit: usize,
    max_failures: usize,
) -> Retried {
    let mut done = Retried::default();
    let tasks = match stale(store, retry_minutes(), limit) {
        Ok(tasks) => tasks,
        Err(error) => {
            tracing::warn!("analysis retry: cannot read report rows: {error}");
            return done;
        }
    };
    let mut consecutive = 0usize;
    for task_id in tasks {
        let analyzed = analyze(store, chat, &task_id);
        if analyzed.analyzed {
            done.analyzed += 1;
            consecutive = 0;
            continue;
        }
        done.failed += 1;
        consecutive += 1;
        tracing::warn!(
            "analysis retry: task {task_id} still unanalyzed: {}",
            analyzed.reason.unwrap_or_default()
        );
        if consecutive >= max_failures {
            tracing::warn!("analysis retry: {consecutive} failures in a row, stopping this pass");
            break;
        }
    }
    done
}

/// The retry window in minutes: `RUSTSPACE_ANALYZE_RETRY_MINUTES` when it
/// parses to a positive integer, [`RETRY_MINUTES`] otherwise.
pub fn retry_minutes() -> i64 {
    retry_minutes_of(crate::config::env_var("ANALYZE_RETRY_MINUTES").as_deref())
}

/// The per-pass retry bound: `RUSTSPACE_ANALYZE_RETRY_LIMIT` when it parses to
/// a positive integer, [`RETRY_LIMIT`] otherwise.
pub fn retry_limit() -> usize {
    retry_limit_of(crate::config::env_var("ANALYZE_RETRY_LIMIT").as_deref())
}

fn retry_limit_of(raw: Option<&str>) -> usize {
    raw.and_then(|value| value.trim().parse::<usize>().ok())
        .filter(|limit| *limit > 0)
        .unwrap_or(RETRY_LIMIT)
}

fn retry_minutes_of(raw: Option<&str>) -> i64 {
    raw.and_then(|value| value.trim().parse::<i64>().ok())
        .filter(|minutes| *minutes > 0)
        .unwrap_or(RETRY_MINUTES)
}

/// Task ids whose row is still a report row and whose `analyzed_at` is at least
/// `minutes` old. `analyzed_at` is written by `stamp_iso`, so both sides are
/// `%Y-%m-%dT%H:%M:%S` UTC.
fn stale(store: &Store, minutes: i64, limit: usize) -> Result<Vec<String>, String> {
    let conn = store.connect().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare(
            "SELECT task_id FROM execution_analyses
              WHERE analyzed_by IN (?1, ?2)
                AND analyzed_at <= strftime('%Y-%m-%dT%H:%M:%S', 'now', ?3)
              ORDER BY analyzed_at
              LIMIT ?4",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(
            params![
                REPORT_ANALYZED_BY[0],
                REPORT_ANALYZED_BY[1],
                format!("-{minutes} minutes"),
                limit as i64
            ],
            |r| r.get::<_, String>(0),
        )
        .map_err(|e| e.to_string())?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|e| e.to_string())
}

/// One model call with the 60 s bound. The worker owns its strings and the
/// shared client; a timed-out worker is abandoned, not joined.
fn ask(chat: &Arc<dyn Chat>, system: &str, user: &str) -> Result<Value, String> {
    let (tx, rx) = mpsc::channel();
    let chat = Arc::clone(chat);
    let system = system.to_string();
    let user = user.to_string();
    std::thread::spawn(move || {
        let reply = chat_json::<Value>(chat.as_ref(), &system, &user).map_err(|e| e.to_string());
        let _ = tx.send(reply);
    });
    match rx.recv_timeout(ANALYZER_TIMEOUT) {
        Ok(reply) => reply,
        Err(mpsc::RecvTimeoutError::Timeout) => Err(format!(
            "model did not answer within {}s",
            ANALYZER_TIMEOUT.as_secs()
        )),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err("analyzer thread died".into()),
    }
}

/// One recorded task, everything the prompt needs.
struct Context {
    analysis_id: i64,
    task_id: String,
    completed: bool,
    note: String,
    analyzed_by: String,
    skills: Vec<Skill>,
    events: Vec<Event>,
}

struct Skill {
    id: String,
    name: String,
    category: String,
    description: String,
    path: String,
}

struct Event {
    skill_id: String,
    event_type: String,
    source: String,
    created_at: String,
    query: String,
    metadata: String,
}

fn load(store: &Store, task_id: &str) -> Result<Option<Context>, String> {
    let conn = store.connect().map_err(|e| e.to_string())?;
    let row: Option<(i64, i64, String, String)> = conn
        .query_row(
            "SELECT id, task_completed, execution_note, analyzed_by
               FROM execution_analyses WHERE task_id = ?1",
            [task_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    let Some((analysis_id, completed, note, analyzed_by)) = row else {
        return Ok(None);
    };

    let mut stmt = conn
        .prepare(
            "SELECT skill_id, event_type, source, created_at, query, metadata
               FROM skill_events WHERE task_id = ?1 ORDER BY id",
        )
        .map_err(|e| e.to_string())?;
    let events: Vec<Event> = stmt
        .query_map([task_id], |r| {
            Ok(Event {
                skill_id: r.get(0)?,
                event_type: r.get(1)?,
                source: r.get(2)?,
                created_at: r.get(3)?,
                query: r.get(4)?,
                metadata: r.get(5)?,
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<rusqlite::Result<_>>()
        .map_err(|e| e.to_string())?;

    let mut ids: Vec<String> = Vec::new();
    for event in &events {
        if !ids.contains(&event.skill_id) {
            ids.push(event.skill_id.clone());
        }
    }
    let mut skills = Vec::with_capacity(ids.len());
    for id in ids {
        skills.push(load_skill(&conn, &id).map_err(|e| e.to_string())?);
    }

    Ok(Some(Context {
        analysis_id,
        task_id: task_id.to_string(),
        completed: completed != 0,
        note,
        analyzed_by,
        skills,
        events,
    }))
}

/// `skill_events` already carries the id on every row; the loader only needs
/// the distinct set, and `load_skill` fills in name/category/description/path.
fn load_skill(conn: &Connection, id: &str) -> rusqlite::Result<Skill> {
    let row: Option<(String, String, String, String)> = conn
        .query_row(
            "SELECT name, category, description, path FROM skill_records WHERE skill_id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let (name, category, description, path) =
        row.unwrap_or_else(|| (id.to_string(), String::new(), String::new(), String::new()));
    Ok(Skill {
        id: id.to_string(),
        name,
        category,
        description,
        path,
    })
}

fn skill_body(path: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    let Ok(text) = std::fs::read_to_string(path) else {
        return String::new();
    };
    // §7 caps each skill at 8 000 characters; char (not byte) truncation keeps
    // the string valid.
    if text.chars().count() > SKILL_BODY_CHARS {
        text.chars().take(SKILL_BODY_CHARS).collect()
    } else {
        text
    }
}

/// The analyzer's view of the task: the caller's report, the recorded
/// trajectory and the skills it names. This is the "packet" the spec's analyzer
/// consumes, minus recording refs the Rust port does not have.
fn user_prompt(ctx: &Context) -> String {
    let selected: Vec<&str> = ctx.skills.iter().map(|s| s.id.as_str()).collect();
    let mut skill_section = String::new();
    if !ctx.skills.is_empty() {
        let parts: Vec<String> = ctx
            .skills
            .iter()
            .map(|skill| {
                let description = if skill.description.is_empty() {
                    String::new()
                } else {
                    format!("\n**Description**: {}", skill.description)
                };
                format!(
                    "### {}\n**Name**: {}\n**Category**: {}\n**Path**: `{}`{}\n\n{}",
                    skill.id,
                    skill.name,
                    skill.category,
                    skill.path,
                    description,
                    skill_body(&skill.path)
                )
            })
            .collect();
        skill_section = format!("## Selected Skills\n\n{}", parts.join("\n\n---\n\n"));
    }

    let timeline: Vec<String> = ctx
        .events
        .iter()
        .filter(|e| e.source != "task_result")
        .map(|e| {
            format!(
                "- {} {} (source={}): {}{}",
                e.created_at,
                e.event_type,
                e.source,
                e.query,
                if e.metadata.is_empty() || e.metadata == "{}" {
                    String::new()
                } else {
                    format!(" {}", e.metadata)
                }
            )
        })
        .collect();
    let traj_summary = if timeline.is_empty() {
        "(no tool execution recorded for this task)".to_string()
    } else {
        timeline.join("\n")
    };

    let mut resource_info = String::new();
    let dirs: Vec<String> = ctx
        .skills
        .iter()
        .filter(|s| !s.path.is_empty())
        .map(|s| format!("  - {}: `{}`", s.id, s.path))
        .collect();
    if !dirs.is_empty() {
        resource_info.push_str("**Skill files**:\n");
        resource_info.push_str(&dirs.join("\n"));
        resource_info.push('\n');
    }
    resource_info.push_str(
        "No recording artifacts are available: the caller reported this task \
         through `report_task_result`, so the report, the stored trajectory and \
         the skill bodies above are the whole evidence.",
    );

    let task_description = ctx
        .events
        .iter()
        .find(|e| e.source != "task_result" && !e.query.is_empty())
        .map(|e| e.query.clone())
        .filter(|q| !q.trim().is_empty())
        .unwrap_or_else(|| ctx.note.clone());
    let status = if ctx.completed { "success" } else { "failed" };
    let conversation_log = format!(
        "[USER INSTRUCTION]\n{task_description}\n\n\
         [CALLER REPORT] task_id={} status={status}\n{}\n\n\
         [TRAJECTORY] {} event(s) for this task, see the timeline above.",
        ctx.task_id,
        ctx.note,
        ctx.events.len()
    );

    SYSTEM_PROMPT
        .replace("{task_description}", &task_description)
        .replace("{execution_status}", status)
        .replace("{iterations}", &ctx.events.len().to_string())
        .replace("{tool_list}", TOOL_LIST)
        .replace("{skill_section}", &skill_section)
        .replace("{traj_summary}", &traj_summary)
        .replace("{conversation_log}", &conversation_log)
        .replace("{selected_skill_ids_json}", &json!(selected).to_string())
        .replace("{resource_info}", &resource_info)
}

/// What the prompt says about tools. The engine's list is empty in the live
/// deployment (§7 caveat); here it is empty by design.
const TOOL_LIST: &str = "none — this analyzer runs without tools";

/// The engine's execution-analysis prompt, vendored from
/// `the upstream prompt reference`
/// (`_EXECUTION_ANALYSIS_TEMPLATE`, §18) with its structure and JSON contract
/// intact.
///
/// **Deviation (§25.4).** The original ends with a "### When you need more
/// information" section telling the model to use `read`, `ls` and `bash`, and
/// the resource block advertises the same tools. The analyzer here is
/// tool-less: the port has no tool backend for it and a single chat turn. That
/// section is dropped, the tool list reads "none", so the prompt no longer
/// claims a capability the caller does not have. Everything else — the reading
/// guide, the five analysis steps, the suggestion contract and the JSON shape —
/// is the engine's text.
pub const SYSTEM_PROMPT: &str = r#"You are an expert analyst evaluating an autonomous agent's task execution.
Your job is to assess how the agent used its skills and tools, trace the
reasoning and outcome of each iteration, and surface actionable insights.

## Task Context

**Task**: {task_description}
**Agent self-reported status**: {execution_status}
**Iterations used**: {iterations}
**Available tools**: {tool_list}

> This is the agent's **self-reported** status, not ground truth.
> ``success`` = agent output ``<COMPLETE>`` (may be wrong/premature);
> ``incomplete`` = iteration budget exhausted; ``error`` = code exception.
> You must independently judge actual task completion below.

{skill_section}

## Tool Execution Timeline (from traj.jsonl)

This is a structured summary of every tool invocation and its outcome:

{traj_summary}

## Agent Conversation Log

This shows the agent's reasoning (ASSISTANT), tool calls (TOOL_CALL),
tool results (TOOL_RESULT / TOOL_ERROR), and the user's original instruction.

**Reading guide**:
- ``[USER INSTRUCTION]`` — the original task from the user.
- ``[Iter N] ASSISTANT:`` — the agent's reasoning and decisions at iteration N.
- ``[Iter N] TOOL_CALL:`` — what tool the agent invoked and with what arguments.
- ``[Iter N] TOOL_ERROR:`` — tool returned an error (high priority for analysis).
- ``[Iter N] TOOL_RESULT:`` — tool returned successfully.
  Some tool results include an embedded summary from tool-specific execution.
- ``[Iter N] TOOL_RESULT_EVIDENCE:`` — a compact pointer for persisted large
  results, including tool name, tool call ID, and saved full-output path. Relative
  paths are under the recording directory listed below.

{conversation_log}

## Available Resources

{resource_info}

## Analysis Instructions

### 1. Per-iteration trace

For each agent iteration, identify:
- **What** the agent decided to do and **why** (from ASSISTANT content).
- **Which tool** was called and what happened (success / error / timeout).
- **Cause of next iteration**: did the agent retry due to error? Switch strategy?
  Follow a skill step? Or complete the task?

### 2. Task completion assessment

Did the agent **actually** accomplish the user's request?
Judge from conversation evidence (tool results, final output), **not** the
self-reported status.

- ``task_completed = true`` ONLY when the user's goal is genuinely fulfilled.
- Watch for mismatches: agent may claim ``<COMPLETE>`` after giving up or
  getting wrong results; conversely, it may finish the work but exhaust
  iterations without outputting ``<COMPLETE>``.
- Explain your reasoning in ``execution_note``.

### 3. Skill assessment

For each selected or dynamically retrieved skill (IDs: {selected_skill_ids_json}), produce one
``skill_judgments`` entry:
- ``skill_id``: Use the **exact skill_id** from the list above (e.g.
  ``weather__imp_a1b2c3d4``).  Do NOT use the human-readable name alone.
- ``skill_applied``: Was the skill's information **actually used** (not just injected)?
  - WORKFLOW skill: did the agent follow the prescribed steps?
  - TOOL_GUIDE skill: did the agent use the tool as the guide describes?
  - REFERENCE skill: did the agent rely on the knowledge for decisions?
- ``note``: Describe HOW the skill was used. If it wasn't applied, explain why.

If the execution metadata says the skill-guided phase failed and a later
tool-only fallback ran, judge whether the skill was applied, but do **not**
credit that skill for the final fallback success.
Also list those exact IDs in top-level ``skill_phase_failed_skill_ids`` so
quality counters can record fallback without crediting completion.

If no skills were selected, ``skill_judgments`` must be an empty list.

### 4. Tool issues (separate from skill assessment)

List **only tools that had actual problems** during this execution.
Do NOT list tools that worked correctly or were simply unused.

**Tool key format** — use the key that matches the tool list above:
- MCP tools: ``mcp:server_name:tool_name``
- Other tools: ``backend:tool_name``

For each problematic tool, include:
- The **symptom** (error, timeout, wrong output, semantic failure, etc.).
- The **likely cause** if you can infer it (network issue, tool bug, bad parameters,
  misleading description, etc.).
- Whether the issue is the **tool's fault** or the **agent's misuse** of the tool.

These issues are fed to a tool quality tracking system. If the tool returned HTTP 200
but the data is incorrect or unusable, still flag it — your qualitative judgment
complements the raw success/failure tracking.

### 5. Evolution suggestions

The skill library improves through execution feedback. **If something went wrong,
fix it. If something useful was learned, capture or derive it.** Actively look for evolution
opportunities — they are how the system gets smarter over time.

You may output **0 to N** suggestions. Each suggestion is one of three types:

| Type | When to use | ``target_skills`` |
|------|------------|-------------------|
| ``fix`` | A selected skill had **incorrect, outdated, or incomplete** instructions that caused failure, deviation, or unnecessary friction. The skill needs repair. | ``["skill_id"]`` — exactly 1 skill, use the exact skill_id |
| ``derived`` | A selected skill worked, but the execution revealed a **better approach** — improved steps, added error handling, broader scope, or useful edge-case handling. Worth creating an enhanced version. Can also **merge** multiple skills. | ``["parent_skill_id"]`` or ``["skill_id_a", "skill_id_b"]`` for merge |
| ``captured`` | The agent solved the task **without skill guidance** (or skills were not relevant) and the approach is **reusable** — a debugging technique, a tool usage pattern, a multi-step workflow, a non-obvious workaround. | ``[]`` (empty list) |

**One type per suggestion**: Each suggestion MUST have exactly one ``type`` — pick
``fix``, ``derived``, OR ``captured``. A single suggestion cannot be two types at once.
Different suggestions in the same analysis MAY have different types (e.g. one ``fix``
for a broken skill and one ``captured`` for a novel pattern are both fine).

**Guiding principles:**
- ``fix``: If the skill's instructions led the agent astray, caused errors, or missed
  important steps/caveats, it should be fixed. Suboptimal instructions that cost extra
  iterations also warrant a fix.
- ``derived``: If the agent found a meaningfully better way to accomplish what a skill
  describes — even if the original skill "worked" — suggest deriving a new version.
  The improvement should be generalizable beyond this specific task.
- ``captured``: Capture one useful pattern only when the trace contains both the
  executed procedure and a separate check that directly validates its claimed
  postcondition. Overall task success is neither required nor sufficient: a failed task
  may contain a validated subworkflow, while a completed task may contain an unvalidated
  technique.
- **Do NOT** capture trivial one-step operations or highly task-specific data unlikely to recur.
- **Do NOT** capture something that an existing selected skill already covers adequately.
- **Do NOT** capture a proposed correction that was never executed, or treat a command's
  zero exit status as proof that its computed answer is correct.

For each suggestion, specify:
- ``type``: ``"fix"`` | ``"derived"`` | ``"captured"``
- ``target_skills``: list of **exact skill_id(s)** from the selected skills above —
  ``["weather__imp_a1b2c3d4"]`` for fix (exactly 1),
  ``["skill_id_1"]`` or ``["skill_id_1", "skill_id_2"]`` for derived (1+ for merge),
  ``[]`` for captured
- ``category``: ``"tool_guide"`` | ``"workflow"`` | ``"reference"``
- ``local_category_path``: local package-taxonomy path for the resulting skill,
  e.g. ``"technology/computing/browser-automation"`` or
  ``"data/apis/weather/geocoding"``. For ``derived`` and ``captured``, inspect
  the Local taxonomy tree in the resource info and choose an existing path when
  it fits, otherwise create a nearby/finer child path.
- ``direction``: 1-2 sentences describing **what** to fix / derive / capture
- ``divergence``: required for ``derived``, omitted otherwise. One sentence naming
  how the proposed skill **differs from its parent**: what it adds, drops, narrows
  or handles that the parent does not. The gate reads this field, not ``direction``.
- ``capture_contract``: required for ``captured`` and omitted for other types. It
  defines exactly one reusable capability with:
  - ``capability``: one precise, reusable outcome
  - ``preconditions``: conditions under which the procedure applies
  - ``procedure_refs``: exact selected ref IDs showing the procedure was executed
  - ``validation_refs``: exact selected ref IDs from a different tool call or
    observation showing an independent readback, test, comparison, or postcondition
  - ``validation_summary``: what those validation refs establish
  - ``limitations``: known boundaries and claims that remain unverified

### Output format

Return **exactly one** JSON object (no markdown fences, no explanation outside JSON):

{
  "task_completed": true,
  "execution_note": "2-3 sentence overview of execution quality and outcome.",
  "tool_issues": [
    "mcp:server_name:tool_name — symptom; likely cause (tool fault / agent misuse)",
    "backend:tool_name — symptom; likely cause"
  ],
  "skill_judgments": [
    {
      "skill_id": "weather__imp_a1b2c3d4",
      "skill_applied": true,
      "note": "How the skill was used, deviations, and effectiveness."
    }
  ],
  "skill_phase_failed_skill_ids": ["weather__imp_a1b2c3d4"],
  "evolution_suggestions": [
    {
      "type": "fix",
      "target_skills": ["weather__imp_a1b2c3d4"],
      "category": "workflow",
      "local_category_path": "data/apis/weather",
      "direction": "What to fix and why."
    },
    {
      "type": "captured",
      "target_skills": [],
      "category": "workflow",
      "local_category_path": "data/apis/weather/geocoding",
      "direction": "Capture the source-validated geocoding fallback only.",
      "capture_contract": {
        "capability": "Resolve a place name with the demonstrated fallback API and verify the returned coordinates.",
        "preconditions": ["The fallback API is reachable."],
        "procedure_refs": ["tool_event:exact-procedure-ref"],
        "validation_refs": ["tool_event:exact-readback-ref"],
        "validation_summary": "A separate lookup checked that the coordinates resolve to the requested place.",
        "limitations": ["No evidence supports other providers or offline operation."]
      }
    }
  ]
}

**Rules**:
- ``skill_judgments`` must include exactly one entry per selected skill ID.
  If no skills were selected, ``skill_judgments`` must be ``[]``.
- ``skill_phase_failed_skill_ids``: exact selected skill IDs whose
  skill-guided phase failed before a later tool-only fallback completed the
  task. Use ``[]`` when no such fallback phase occurred.
- ``tool_issues``: ``"key — description"`` format (MCP: ``mcp:server:tool``, other: ``backend:tool``). ``[]`` if no problems.
- ``evolution_suggestions``: ``[]`` only if the execution revealed no issues to fix and no reusable patterns to capture.
  For ``fix``, ``target_skills`` must be a list with exactly 1 skill name from the selected skills.
  For ``derived``, ``target_skills`` must be a list with 1 or more skill names (multi = merge),
  and ``divergence`` must name the concrete difference from the parent skill.
  For ``captured``, ``target_skills`` must be ``[]``.
  For ``captured``, ``capture_contract`` is mandatory. Its procedure and validation
  refs must be non-empty, copied exactly from Selected refs, and come from distinct
  source observations. A tool event and tool result from the same tool call are not
  independent validation. If no independent validation exists, do not emit the suggestion.
  The capability may contain only outcomes established by the validation refs. If a
  check validates one subset, mode, period, field, or output property, narrow the
  capability to exactly that subset instead of capturing the broader procedure.
  Do not emit a captured suggestion when its own limitations admit that correctness
  or accuracy of the capability's primary output was not verified. Narrow the
  capability to the independently validated postcondition or emit no suggestion.
  Do not capture an incomplete security, integrity, privacy, or correctness safeguard
  with known bypasses merely because those bypasses are disclosed as limitations.
  Do not capture techniques framed as bypassing, circumventing, or evading a
  permission, approval, authorization, access-control, or security-control boundary.
  ``category``: one of ``"tool_guide"``, ``"workflow"``, ``"reference"``.
  ``local_category_path``: local package-taxonomy path; omit only when the Local
  taxonomy tree is unavailable and no reasonable placement can be inferred.
- ``execution_note``: substantive but concise (2-3 sentences).
"#;

/// What the model's JSON reduces to once ids are corrected and omitted
/// selected skills are filled in (§7 step 6).
struct Parsed {
    task_completed: bool,
    note: String,
    tool_issues: Vec<String>,
    judgments: Vec<Judgment>,
    phase_failed: Vec<String>,
    suggestions: Vec<Value>,
}

struct Judgment {
    skill_id: String,
    applied: bool,
    note: String,
}

/// Lenient in the engine's way: `"false"` is false, unknown skill ids are
/// dropped, a judgment is synthesised for every selected skill the model
/// omitted, and a suggestion only survives when its type, category and targets
/// are valid. A reply that is not a JSON object is the one hard failure.
fn parse(raw: &Value, ctx: &Context) -> Result<Parsed, String> {
    let Some(object) = raw.as_object() else {
        return Err("model answer is not a JSON object".into());
    };

    let tool_issues = object
        .get("tool_issues")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|issue| !issue.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();

    let mut judgments: Vec<Judgment> = Vec::new();
    let raw_judgments = object
        .get("skill_judgments")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    for item in raw_judgments {
        let Some(entry) = item.as_object() else {
            continue;
        };
        let raw_id = entry.get("skill_id").and_then(Value::as_str).unwrap_or("");
        let Some(skill_id) = correct_id(raw_id, &ctx.skills) else {
            continue;
        };
        if judgments.iter().any(|j| j.skill_id == skill_id) {
            continue;
        }
        judgments.push(Judgment {
            skill_id,
            applied: truthy(entry.get("skill_applied")),
            note: entry
                .get("note")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string(),
        });
    }
    for skill in &ctx.skills {
        if !judgments.iter().any(|j| j.skill_id == skill.id) {
            judgments.push(Judgment {
                skill_id: skill.id.clone(),
                applied: false,
                note: "Analyzer response omitted this selected skill; defaulted to \
                       not applied for quality accounting."
                    .into(),
            });
        }
    }

    let phase_failed = object
        .get("skill_phase_failed_skill_ids")
        .and_then(Value::as_array)
        .map(|items| {
            let mut ids: Vec<String> = Vec::new();
            for item in items {
                let raw = item.as_str().unwrap_or("");
                if let Some(id) = correct_id(raw, &ctx.skills)
                    && !ids.contains(&id)
                {
                    ids.push(id);
                }
            }
            ids
        })
        .unwrap_or_default();

    let suggestions = object
        .get("evolution_suggestions")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| suggestion(item, &ctx.skills))
                .collect()
        })
        .unwrap_or_default();

    Ok(Parsed {
        task_completed: truthy(object.get("task_completed")),
        note: object
            .get("execution_note")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string(),
        tool_issues,
        judgments,
        phase_failed,
        suggestions,
    })
}

/// One suggestion in the engine's `EvolutionSuggestion.to_dict()` shape
/// (`type`, `target_skills`, legacy `target_skill`, `category`,
/// `local_category_path`, `direction`, `divergence`, `capture_contract`).
/// Types and categories are the enum's wire values; anything else is dropped
/// rather than invented. `divergence` is only meaningful for `derived` and is
/// empty otherwise.
fn suggestion(item: &Value, skills: &[Skill]) -> Option<Value> {
    let entry = item.as_object()?;
    let kind = entry
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_lowercase();
    if !matches!(kind.as_str(), "fix" | "derived" | "captured") {
        return None;
    }
    let category = entry
        .get("category")
        .and_then(Value::as_str)
        .map(|c| c.trim().to_lowercase())
        .filter(|c| matches!(c.as_str(), "tool_guide" | "workflow" | "reference"));

    let mut targets: Vec<String> = Vec::new();
    for raw in entry
        .get("target_skills")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        if let Some(id) = correct_id(raw.as_str().unwrap_or(""), skills)
            && !targets.contains(&id)
        {
            targets.push(id);
        }
    }
    if kind == "fix" && targets.len() != 1 {
        return None;
    }
    if kind == "captured" {
        targets.clear();
    }
    if kind == "derived" && targets.is_empty() {
        return None;
    }

    let contract = entry
        .get("capture_contract")
        .filter(|value| value.is_object())
        .cloned();
    if kind == "captured" && contract.is_none() {
        return None;
    }

    let divergence = if kind == "derived" {
        entry
            .get("divergence")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
    } else {
        ""
    };

    Some(json!({
        "type": kind,
        "target_skills": targets,
        "target_skill": targets.first().cloned().unwrap_or_default(),
        "category": category,
        "local_category_path": entry
            .get("local_category_path")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim(),
        "direction": entry
            .get("direction")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim(),
        "divergence": divergence,
        "capture_contract": contract,
    }))
}

/// `_parse_analysis_bool` (§7 step 6): `"false"` must not become true.
fn truthy(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(n)) => n.as_f64() == Some(1.0),
        Some(Value::String(text)) => {
            matches!(text.trim().to_lowercase().as_str(), "true" | "yes" | "1")
        }
        _ => false,
    }
}

/// `_correct_skill_ids` in the lazy form: exact, then case-insensitive, then a
/// unique id sharing the name prefix before `__`. The engine's edit-distance
/// pass exists for garbled hex tails; a single known id per name prefix covers
/// the same case without inventing a nearest neighbour.
fn correct_id(raw: &str, skills: &[Skill]) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    if let Some(found) = skills.iter().find(|s| s.id == raw) {
        return Some(found.id.clone());
    }
    let lower = raw.to_lowercase();
    if let Some(found) = skills.iter().find(|s| s.id.to_lowercase() == lower) {
        return Some(found.id.clone());
    }
    let prefix = raw.split("__").next().unwrap_or(raw);
    let mut matching = skills
        .iter()
        .filter(|s| s.id.split("__").next() == Some(prefix));
    let first = matching.next()?;
    if matching.next().is_some() {
        return None;
    }
    Some(first.id.clone())
}

/// The key part of a tool issue, when it looks like one (`backend:tool` or
/// `mcp:server:tool` before the em dash).
fn tool_key(issue: &str) -> Option<String> {
    let key = issue.split_whitespace().next().unwrap_or("");
    (key.contains(':') && !key.starts_with('—')).then(|| key.to_string())
}

/// Delegated mode: the row came from a caller's `report_task_result`, so the
/// caller's `status` is the completion truth. The analyzer is tool-less and
/// sees only the report and the stored trajectory; when its verdict disagrees
/// the disagreement lands in `execution_note`, never in `task_completed`.
/// Everything else the model derives (judgments, tool issues, suggestions) is
/// still written.
fn outcome(ctx: &Context, parsed: &Parsed) -> (bool, String) {
    let mut note = if parsed.note.is_empty() {
        ctx.note.clone()
    } else {
        parsed.note.clone()
    };
    if parsed.task_completed != ctx.completed {
        let judged = if parsed.task_completed {
            "complete"
        } else {
            "incomplete"
        };
        let caller = if ctx.completed { "success" } else { "failed" };
        let verdict = format!(
            "Analyzer judged the task {judged}; caller reported {caller}, kept as the ground truth."
        );
        note = if note.is_empty() {
            verdict
        } else {
            format!("{note}\n\n{verdict}")
        };
    }
    (ctx.completed, note)
}

/// One transaction: the analysis row upgraded in place, its judgments replaced,
/// the observed tool keys attached. Counters are not touched (module docs).
fn write(store: &Store, ctx: &Context, parsed: &Parsed) -> Result<(), String> {
    let conn = store.connect().map_err(|e| e.to_string())?;
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let now = stamp_iso();
    let (completed, note) = outcome(ctx, parsed);

    tx.execute(
        "UPDATE execution_analyses
            SET task_completed = ?2,
                execution_note = ?3,
                tool_issues = ?4,
                skill_phase_failed_skill_ids = ?5,
                candidate_for_evolution = ?6,
                evolution_suggestions = ?7,
                analyzed_by = ?8,
                analyzed_at = ?9
          WHERE id = ?1",
        params![
            ctx.analysis_id,
            completed as i64,
            note,
            json!(parsed.tool_issues).to_string(),
            json!(parsed.phase_failed).to_string(),
            (!parsed.suggestions.is_empty()) as i64,
            Value::Array(parsed.suggestions.clone()).to_string(),
            ANALYZER,
            now
        ],
    )
    .map_err(|e| e.to_string())?;

    tx.execute(
        "DELETE FROM skill_judgments WHERE analysis_id = ?1",
        [ctx.analysis_id],
    )
    .map_err(|e| e.to_string())?;
    for judgment in &parsed.judgments {
        tx.execute(
            "INSERT INTO skill_judgments (analysis_id, skill_id, skill_applied, note)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                ctx.analysis_id,
                judgment.skill_id,
                judgment.applied as i64,
                judgment.note
            ],
        )
        .map_err(|e| e.to_string())?;
    }

    // §16.3 step 5, the LLM half: issue keys become `skill_tool_deps` for the
    // applied skills, or for every judged skill when none applied. `critical`
    // stays 0 and an unknown skill simply gets none.
    let keys: Vec<String> = parsed
        .tool_issues
        .iter()
        .filter_map(|i| tool_key(i))
        .collect();
    let applied: Vec<&str> = parsed
        .judgments
        .iter()
        .filter(|j| j.applied)
        .map(|j| j.skill_id.as_str())
        .collect();
    let targets: Vec<&str> = if applied.is_empty() {
        parsed
            .judgments
            .iter()
            .map(|j| j.skill_id.as_str())
            .collect()
    } else {
        applied
    };
    for key in &keys {
        for skill_id in &targets {
            tx.execute(
                "INSERT OR IGNORE INTO skill_tool_deps (skill_id, tool_key, critical)
                 SELECT ?1, ?2, 0
                  WHERE EXISTS (SELECT 1 FROM skill_records WHERE skill_id = ?1)",
                params![skill_id, key],
            )
            .map_err(|e| e.to_string())?;
        }
    }

    tx.commit().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::EngineError;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const SCHEMA: &str = "
        CREATE TABLE skill_events (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            skill_id TEXT NOT NULL, skill_name TEXT NOT NULL DEFAULT '',
            event_type TEXT NOT NULL, source TEXT NOT NULL DEFAULT '',
            task_id TEXT NOT NULL DEFAULT '', query TEXT NOT NULL DEFAULT '',
            metadata TEXT NOT NULL DEFAULT '{}', created_at TEXT NOT NULL
        );
        CREATE TABLE skill_records (
            skill_id TEXT PRIMARY KEY, name TEXT NOT NULL,
            description TEXT NOT NULL DEFAULT '',
            category TEXT NOT NULL DEFAULT 'workflow',
            path TEXT NOT NULL DEFAULT '',
            trust_state TEXT NOT NULL DEFAULT 'trusted',
            lineage_origin TEXT NOT NULL DEFAULT 'imported',
            total_selections INTEGER NOT NULL DEFAULT 0,
            total_applied INTEGER NOT NULL DEFAULT 0,
            total_completions INTEGER NOT NULL DEFAULT 0,
            total_fallbacks INTEGER NOT NULL DEFAULT 0,
            last_updated TEXT NOT NULL
        );
        CREATE TABLE skill_tool_deps (
            skill_id TEXT NOT NULL, tool_key TEXT NOT NULL,
            critical INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (skill_id, tool_key)
        );
        CREATE TABLE execution_analyses (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            task_id TEXT NOT NULL UNIQUE, timestamp TEXT NOT NULL,
            task_completed INTEGER NOT NULL DEFAULT 0,
            execution_note TEXT NOT NULL DEFAULT '',
            tool_issues TEXT NOT NULL DEFAULT '[]',
            skill_phase_failed_skill_ids TEXT NOT NULL DEFAULT '[]',
            candidate_for_evolution INTEGER NOT NULL DEFAULT 0,
            evolution_suggestions TEXT NOT NULL DEFAULT '[]',
            analyzed_by TEXT NOT NULL DEFAULT '', analyzed_at TEXT NOT NULL
        );
        CREATE TABLE skill_judgments (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            analysis_id INTEGER NOT NULL, skill_id TEXT NOT NULL,
            skill_applied INTEGER NOT NULL DEFAULT 0, note TEXT NOT NULL DEFAULT '',
            UNIQUE(analysis_id, skill_id)
        );
        CREATE TABLE skill_trust_observations (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            skill_id TEXT NOT NULL, observation_id TEXT NOT NULL,
            task_id TEXT NOT NULL DEFAULT '', outcome TEXT NOT NULL,
            source TEXT NOT NULL DEFAULT '',
            evidence_refs_json TEXT NOT NULL DEFAULT '[]',
            created_at TEXT NOT NULL,
            UNIQUE(skill_id, observation_id)
        );
    ";

    /// A `Chat` that answers from a script and counts the calls, so a test can
    /// prove the analyzer did not ask the model twice.
    struct Scripted {
        replies: Mutex<Vec<Result<String, EngineError>>>,
        calls: AtomicUsize,
    }

    impl Scripted {
        fn new(replies: Vec<Result<String, EngineError>>) -> Arc<Self> {
            Arc::new(Self {
                replies: Mutex::new(replies),
                calls: AtomicUsize::new(0),
            })
        }

        fn calls(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }
    }

    impl Chat for Scripted {
        fn complete(&self, _system: &str, _user: &str) -> Result<String, EngineError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.replies.lock().unwrap().remove(0)
        }
    }

    /// An OpenAI-shaped reply carrying `content`.
    fn reply(content: &str) -> String {
        json!({"choices": [{"message": {"role": "assistant", "content": content}}]}).to_string()
    }

    fn store(name: &str) -> (std::path::PathBuf, Store) {
        let dir = std::env::temp_dir().join(format!("ss-analysis-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("skillrouter.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        conn.execute(
            "INSERT INTO skill_records (skill_id, name, last_updated)
             VALUES ('alpha__imp_1', 'alpha', '2026-12-06T00:00:00')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO skill_events (skill_id, skill_name, event_type, source, task_id, query, created_at)
             VALUES ('alpha__imp_1', 'alpha', 'invoked', 'mcp_execute_task', 'task_x',
                     'bump the version in package.json', '2026-12-06T00:00:00')",
            [],
        )
        .unwrap();
        (dir, Store::new(Some(db)))
    }

    fn row(store: &Store) -> (i64, String, String, String, String, i64) {
        let conn = store.connect().unwrap();
        conn.query_row(
            "SELECT task_completed, execution_note, tool_issues, analyzed_by,
                    evolution_suggestions, candidate_for_evolution
               FROM execution_analyses",
            [],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )
        .unwrap()
    }

    #[test]
    fn a_success_report_writes_the_analysis_and_the_counters() {
        let (dir, store) = store("success");
        assert_eq!(
            report_result(&store, "task_x", true, "it worked", Some("no surprises")).unwrap(),
            ReportOutcome::Recorded
        );

        let conn = store.connect().unwrap();
        let (completed, note, analyzed_by): (i64, String, String) = conn
            .query_row(
                "SELECT task_completed, execution_note, analyzed_by FROM execution_analyses",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(
            (completed, note.as_str(), analyzed_by.as_str()),
            (1, "it worked\n\nno surprises", "report_task_result")
        );

        let (applied, completions, fallbacks): (i64, i64, i64) = conn
            .query_row(
                "SELECT total_applied, total_completions, total_fallbacks
                   FROM skill_records WHERE skill_id = 'alpha__imp_1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!((applied, completions, fallbacks), (1, 1, 0));

        let judgments: i64 = conn
            .query_row("SELECT count(*) FROM skill_judgments", [], |r| r.get(0))
            .unwrap();
        let events: String = conn
            .query_row(
                "SELECT event_type FROM skill_events WHERE source = 'task_result'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!((judgments, events.as_str()), (1, "completed"));
        let trust: (String, String) = conn
            .query_row(
                "SELECT observation_id, outcome FROM skill_trust_observations",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(trust, ("task:task_x".to_string(), "success".to_string()));

        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_failed_report_counts_a_fallback_and_is_idempotent() {
        let (dir, store) = store("failed");
        assert_eq!(
            report_result(&store, "task_x", false, "it broke", None).unwrap(),
            ReportOutcome::Recorded
        );
        assert_eq!(
            report_result(&store, "task_x", true, "second thought", None).unwrap(),
            ReportOutcome::AlreadyRecorded
        );

        let conn = store.connect().unwrap();
        let (analyses, events, fallbacks): (i64, i64, i64) = conn
            .query_row(
                "SELECT (SELECT count(*) FROM execution_analyses),
                        (SELECT count(*) FROM skill_events WHERE source = 'task_result'),
                        (SELECT total_fallbacks FROM skill_records WHERE skill_id = 'alpha__imp_1')",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!((analyses, events, fallbacks), (1, 1, 1));

        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_success_without_evidence_writes_no_observation() {
        let (dir, store) = store("empty-success");
        report_result(&store, "task_x", true, "   ", None).unwrap();
        let conn = store.connect().unwrap();
        let observations: i64 = conn
            .query_row("SELECT count(*) FROM skill_trust_observations", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(observations, 0);
        // A failure is evidence even with an empty note; use a second task so
        // the first is not already recorded.
        drop(conn);
        let conn = store.connect().unwrap();
        conn.execute(
            "INSERT INTO skill_events (skill_id, skill_name, event_type, source, task_id, created_at)
             VALUES ('alpha__imp_1', 'alpha', 'invoked', 'mcp_execute_task', 'task_y',
                     '2026-12-06T00:00:00')",
            [],
        )
        .unwrap();
        drop(conn);
        report_result(&store, "task_y", false, "", None).unwrap();
        let conn = store.connect().unwrap();
        let (observation_id, outcome): (String, String) = conn
            .query_row(
                "SELECT observation_id, outcome FROM skill_trust_observations",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            (observation_id.as_str(), outcome.as_str()),
            ("task:task_y", "failure")
        );

        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_failure_demotes_trusted_skills_except_unpromoted_imports() {
        let (dir, store) = store("demote");
        let conn = store.connect().unwrap();
        // Default row is an imported trusted skill: untouched.
        drop(conn);
        report_result(&store, "task_x", false, "it broke", None).unwrap();
        let conn = store.connect().unwrap();
        let state: String = conn
            .query_row(
                "SELECT trust_state FROM skill_records WHERE skill_id = 'alpha__imp_1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(state, "trusted");
        let demotions: i64 = conn
            .query_row(
                "SELECT count(*) FROM skill_events WHERE event_type = 'trust_demoted'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(demotions, 0);

        // A locally evolved (non-imported) trusted skill is demoted.
        conn.execute(
            "UPDATE skill_records SET lineage_origin = 'FIXED' WHERE skill_id = 'alpha__imp_1'",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO skill_events (skill_id, skill_name, event_type, source, task_id, created_at)
             VALUES ('alpha__imp_1', 'alpha', 'invoked', 'mcp_execute_task', 'task_y',
                     '2026-12-06T00:00:00')",
            [],
        )
        .unwrap();
        drop(conn);
        report_result(&store, "task_y", false, "still broke", None).unwrap();
        let conn = store.connect().unwrap();
        let state: String = conn
            .query_row(
                "SELECT trust_state FROM skill_records WHERE skill_id = 'alpha__imp_1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(state, "provisional");
        let metadata: String = conn
            .query_row(
                "SELECT metadata FROM skill_events WHERE event_type = 'trust_demoted'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let value: serde_json::Value = serde_json::from_str(&metadata).unwrap();
        assert_eq!(value["task_id"], "task_y");
        assert_eq!(value["observation_id"], "task:task_y");
        assert_eq!(value["reason"], "task_failure");

        // Back to trusted with a trust_promoted event: an imported origin is
        // then demoted too (it was promoted here).
        conn.execute(
            "UPDATE skill_records SET trust_state = 'trusted', lineage_origin = 'imported'
              WHERE skill_id = 'alpha__imp_1'",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO skill_events (skill_id, skill_name, event_type, source, created_at)
             VALUES ('alpha__imp_1', 'alpha', 'trust_promoted', 'trust_pass',
                     '2026-12-06T00:00:00')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO skill_events (skill_id, skill_name, event_type, source, task_id, created_at)
             VALUES ('alpha__imp_1', 'alpha', 'invoked', 'mcp_execute_task', 'task_z',
                     '2026-12-06T00:00:00')",
            [],
        )
        .unwrap();
        drop(conn);
        report_result(&store, "task_z", false, "broke again", None).unwrap();
        let conn = store.connect().unwrap();
        let state: String = conn
            .query_row(
                "SELECT trust_state FROM skill_records WHERE skill_id = 'alpha__imp_1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(state, "provisional");
        // A failure on a provisional skill writes no second demotion.
        let demotions: i64 = conn
            .query_row(
                "SELECT count(*) FROM skill_events WHERE event_type = 'trust_demoted'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(demotions, 2);

        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn an_unknown_task_writes_nothing() {
        let (dir, store) = store("unknown");
        assert_eq!(
            report_result(&store, "task_missing", true, "ghost", None).unwrap(),
            ReportOutcome::UnknownTask
        );
        let conn = store.connect().unwrap();
        let rows: i64 = conn
            .query_row("SELECT count(*) FROM execution_analyses", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 0);

        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn the_prompt_carries_the_packet_and_claims_no_tools() {
        let (dir, store) = store("prompt");
        report_result(&store, "task_x", true, "bumped to 2.0.0", None).unwrap();

        let conn = store.connect().unwrap();
        let ctx = load(&store, "task_x").unwrap().unwrap();
        drop(conn);
        let prompt = user_prompt(&ctx);

        assert!(prompt.contains("**Task**: bump the version in package.json"));
        assert!(prompt.contains("**Agent self-reported status**: success"));
        assert!(prompt.contains("### alpha__imp_1"));
        assert!(prompt.contains("none — this analyzer runs without tools"));
        // The one deviation: no `read`/`ls`/`bash` claim and no tool section.
        assert!(!prompt.contains("When you need more information"));
        assert!(!prompt.contains("``read``"));
        assert!(!prompt.contains("You have `read`, `ls`, and `bash`"));

        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn the_analyzer_upgrades_the_report_row_in_place() {
        let (dir, store) = store("upgrade");
        report_result(&store, "task_x", true, "bumped to 2.0.0", None).unwrap();

        let model = json!({
            "task_completed": "true",
            "execution_note": "The skill was followed end to end; npm registry read failed once.",
            "tool_issues": ["mcp:npm:view — 404 on a scoped package; tool fault"],
            "skill_judgments": [{
                "skill_id": "alpha__imp_9f9f9f9f",
                "skill_applied": "true",
                "note": "Followed the release workflow, retried the registry read."
            }],
            "skill_phase_failed_skill_ids": [],
            "evolution_suggestions": [{
                "type": "fix",
                "target_skills": ["alpha__imp_1"],
                "category": "workflow",
                "local_category_path": "engineering/release",
                "direction": "Ask for the registry mirror when the scoped read 404s."
            }]
        });
        let scripted = Scripted::new(vec![Ok(reply(&model.to_string()))]);
        let chat: Arc<dyn Chat> = scripted.clone();
        let analyzed = analyze(&store, &chat, "task_x");
        assert!(analyzed.analyzed, "{:?}", analyzed.reason);
        assert_eq!(analyzed.suggestions, 1);
        assert_eq!(scripted.calls(), 1);

        let (completed, note, issues, by, suggestions, candidate) = row(&store);
        assert_eq!(completed, 1);
        assert!(note.contains("skill was followed end to end"));
        assert!(issues.contains("mcp:npm:view"));
        assert_eq!(by, ANALYZER);
        assert!(suggestions.contains("\"type\":\"fix\""));
        assert!(suggestions.contains("\"target_skill\":\"alpha__imp_1\""));
        // divergence is a DERIVED-only field; other types store it empty.
        assert!(suggestions.contains("\"divergence\":\"\""));
        assert_eq!(candidate, 1);

        let conn = store.connect().unwrap();
        // The garbled hex tail was corrected onto the only alpha id.
        let (skill_id, applied, note): (String, i64, String) = conn
            .query_row(
                "SELECT skill_id, skill_applied, note FROM skill_judgments",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!((skill_id.as_str(), applied), ("alpha__imp_1", 1));
        assert!(note.contains("release workflow"));
        let dep: String = conn
            .query_row("SELECT tool_key FROM skill_tool_deps", [], |r| r.get(0))
            .unwrap();
        assert_eq!(dep, "mcp:npm:view");
        // Counters stay as the report wrote them: one task, one bump.
        let completions: i64 = conn
            .query_row(
                "SELECT total_completions FROM skill_records WHERE skill_id = 'alpha__imp_1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(completions, 1);

        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_derived_suggestion_keeps_its_divergence_through_storage() {
        let (dir, store) = store("derived-divergence");
        report_result(&store, "task_x", true, "it worked", None).unwrap();

        let model = json!({
            "task_completed": true,
            "execution_note": "A release variant was explored.",
            "evolution_suggestions": [{
                "type": "derived",
                "target_skills": ["alpha__imp_1"],
                "category": "workflow",
                "local_category_path": "engineering/release",
                "direction": "Add a dry-run release path.",
                "divergence": "  adds a dry-run step the parent lacks  ",
                "capture_contract": null
            }]
        });
        let chat: Arc<dyn Chat> = Scripted::new(vec![Ok(reply(&model.to_string()))]);
        assert!(analyze(&store, &chat, "task_x").analyzed);

        let (_completed, _note, _issues, _by, suggestions, candidate) = row(&store);
        assert_eq!(candidate, 1);
        let parsed: Value = serde_json::from_str(&suggestions).unwrap();
        assert_eq!(parsed[0]["type"], "derived");
        assert_eq!(
            parsed[0]["divergence"],
            "adds a dry-run step the parent lacks"
        );
        assert!(parsed[0]["capture_contract"].is_null());

        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn the_caller_status_survives_a_contrary_model_verdict() {
        let (dir, store) = store("truth-success");
        report_result(&store, "task_x", true, "release bumped and published", None).unwrap();

        // The tool-less analyzer cannot see the caller's commands, so its
        // completion verdict may be wrong; the caller's status stays the truth.
        let model = json!({
            "task_completed": false,
            "execution_note": "No tool evidence in the packet."
        });
        let chat: Arc<dyn Chat> = Scripted::new(vec![Ok(reply(&model.to_string()))]);
        assert!(analyze(&store, &chat, "task_x").analyzed);

        let (completed, note, _issues, by, _suggestions, _candidate) = row(&store);
        assert_eq!((completed, by.as_str()), (1, ANALYZER));
        assert!(note.contains("No tool evidence in the packet."));
        assert!(note.contains("Analyzer judged the task incomplete"));
        assert!(note.contains("caller reported success"));

        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_failed_report_stays_failed_when_the_model_says_otherwise() {
        let (dir, store) = store("truth-failed");
        report_result(&store, "task_x", false, "npm view failed with 404", None).unwrap();

        let model = json!({
            "task_completed": true,
            "execution_note": "The retry looked convincing."
        });
        let chat: Arc<dyn Chat> = Scripted::new(vec![Ok(reply(&model.to_string()))]);
        assert!(analyze(&store, &chat, "task_x").analyzed);

        let (completed, note, _issues, by, _suggestions, _candidate) = row(&store);
        assert_eq!((completed, by.as_str()), (0, ANALYZER));
        assert!(note.contains("The retry looked convincing."));
        assert!(note.contains("Analyzer judged the task complete"));
        assert!(note.contains("caller reported failed"));

        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_failed_report_stores_a_suggestion_and_an_omitted_skill_is_not_applied() {
        let (dir, store) = store("failure");
        report_result(
            &store,
            "task_x",
            false,
            "deploy failed",
            Some("ssh: connect timed out"),
        )
        .unwrap();

        let model = json!({
            "task_completed": false,
            "execution_note": "The deploy never reached the host; the skill worked but the tool failed.",
            "tool_issues": ["ssh:deploy — connection timed out; environment fault"],
            "skill_judgments": [],
            "skill_phase_failed_skill_ids": ["alpha__imp_1"],
            "evolution_suggestions": [{
                "type": "captured",
                "target_skills": [],
                "category": "reference",
                "local_category_path": "infra/deploy",
                "direction": "Capture the retry-with-backoff sequence that surfaced the timeout.",
                "capture_contract": {
                    "capability": "Retry an ssh deploy with backoff and surface the timeout.",
                    "preconditions": ["ssh reachable"],
                    "procedure_refs": ["tool_event:1"],
                    "validation_refs": ["tool_event:2"],
                    "validation_summary": "A second call timed out the same way.",
                    "limitations": ["No host was ever reached."]
                }
            }]
        });
        let chat: Arc<dyn Chat> = Scripted::new(vec![Ok(reply(&model.to_string()))]);
        assert!(analyze(&store, &chat, "task_x").analyzed);

        let conn = store.connect().unwrap();
        let (applied, note): (i64, String) = conn
            .query_row(
                "SELECT skill_applied, note FROM skill_judgments WHERE skill_id = 'alpha__imp_1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(applied, 0);
        assert!(note.contains("omitted"));
        let (failed, suggestions, candidate): (String, String, i64) = conn
            .query_row(
                "SELECT skill_phase_failed_skill_ids, evolution_suggestions,
                        candidate_for_evolution FROM execution_analyses",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(failed, "[\"alpha__imp_1\"]");
        assert!(suggestions.contains("\"type\":\"captured\""));
        assert!(suggestions.contains("\"capture_contract\":{"));
        assert_eq!(candidate, 1);
        // The reported failure is still on the row.
        let (completed, text): (i64, String) = conn
            .query_row(
                "SELECT task_completed, execution_note FROM execution_analyses",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(completed, 0);
        assert!(text.contains("deploy never reached the host"));

        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_malformed_answer_is_reported_and_the_raw_row_survives() {
        let (dir, store) = store("malformed");
        report_result(&store, "task_x", true, "it worked", None).unwrap();

        let chat: Arc<dyn Chat> = Scripted::new(vec![Ok(reply("I think it went fine."))]);
        let analyzed = analyze(&store, &chat, "task_x");
        assert!(!analyzed.analyzed);
        assert!(analyzed.reason.unwrap().contains("unreadable JSON"));

        let (completed, note, _issues, by, suggestions, candidate) = row(&store);
        assert_eq!(
            (completed, note.as_str(), by.as_str()),
            (1, "it worked", "report_task_result")
        );
        assert_eq!((suggestions.as_str(), candidate), ("[]", 0));

        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn re_analyzing_a_final_row_skips_the_model() {
        let (dir, store) = store("idempotent");
        report_result(&store, "task_x", true, "it worked", None).unwrap();

        let first = json!({"task_completed": true, "execution_note": "fine"});
        let chat: Arc<dyn Chat> = Scripted::new(vec![Ok(reply(&first.to_string()))]);
        assert!(analyze(&store, &chat, "task_x").analyzed);

        // A second call must not touch the model, even with a poisoned script.
        let again = Scripted::new(vec![Err(EngineError::Model("should not be called".into()))]);
        let dynamic: Arc<dyn Chat> = again.clone();
        let second = analyze(&store, &dynamic, "task_x");
        assert!(second.analyzed);
        assert_eq!(second.reason.as_deref(), Some("already analyzed"));
        assert_eq!(again.calls(), 0);

        std::fs::remove_dir_all(dir).ok();
    }

    /// A row still owned by the report and past the window gets the same
    /// `analyze` the report made; a fresh row is left for the report's own call.
    #[test]
    fn only_a_report_row_past_the_retry_window_is_analyzed_again() {
        let (dir, store) = store("retry-window");
        report_result(&store, "task_x", true, "it worked", None).unwrap();

        let model = json!({"task_completed": true, "execution_note": "fine"});
        let scripted = Scripted::new(vec![Ok(reply(&model.to_string()))]);
        let chat: Arc<dyn Chat> = scripted.clone();

        // Fresh: the report wrote it seconds ago, so the drain leaves it alone.
        assert_eq!(retry_stale(&store, &chat, 10), Retried::default());
        assert_eq!(scripted.calls(), 0);
        assert_eq!(row(&store).3, "report_task_result");

        // Backdated past the window: the analyzer runs and the row is final.
        store
            .connect()
            .unwrap()
            .execute(
                "UPDATE execution_analyses SET analyzed_at = '2026-01-01T00:00:00'",
                [],
            )
            .unwrap();
        let retried = retry_stale(&store, &chat, 10);
        assert_eq!((retried.analyzed, retried.failed), (1, 0));
        assert_eq!(scripted.calls(), 1);
        assert_eq!(row(&store).3, ANALYZER);

        // Idempotent: nothing left in the window, no second model call.
        assert_eq!(retry_stale(&store, &chat, 10), Retried::default());
        assert_eq!(scripted.calls(), 1);

        std::fs::remove_dir_all(dir).ok();
    }

    /// A failing model is bounded twice: by the pass's own limit and by three
    /// failures in a row, so a drain cannot collect a hundred 60 s timeouts.
    #[test]
    fn a_retry_pass_honours_its_limit_and_stops_after_three_failures() {
        let (dir, store) = store("retry-bounds");
        let tasks = ["task_a", "task_b", "task_c", "task_d", "task_e", "task_f"];
        for task in tasks {
            store
                .connect()
                .unwrap()
                .execute(
                    "INSERT INTO skill_events
                        (skill_id, skill_name, event_type, source, task_id, query, created_at)
                     VALUES ('alpha__imp_1', 'alpha', 'invoked', 'mcp_execute_task', ?1,
                             'bump the version', '2026-12-06T00:00:00')",
                    [task],
                )
                .unwrap();
            report_result(&store, task, true, "it worked", None).unwrap();
        }
        store
            .connect()
            .unwrap()
            .execute(
                "UPDATE execution_analyses SET analyzed_at = '2026-01-01T00:00:00'",
                [],
            )
            .unwrap();
        let failing = || {
            Scripted::new(
                tasks
                    .iter()
                    .map(|_| Err(EngineError::Model("model is down".into())))
                    .collect(),
            )
        };

        // The pass limit, with the failure bound out of the way.
        let scripted = failing();
        let chat: Arc<dyn Chat> = scripted.clone();
        let capped = retry_stale_with(&store, &chat, 2, usize::MAX);
        assert_eq!((capped.analyzed, capped.failed), (0, 2));
        assert_eq!(scripted.calls(), 2);

        // Three failures in a row end the pass even with room left.
        let scripted = failing();
        let chat: Arc<dyn Chat> = scripted.clone();
        let stopped = retry_stale_with(&store, &chat, 10, RETRY_MAX_FAILURES);
        assert_eq!((stopped.analyzed, stopped.failed), (0, 3));
        assert_eq!(scripted.calls(), 3);

        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn the_retry_limit_reads_the_env_override_and_ignores_junk() {
        assert_eq!(retry_limit_of(None), RETRY_LIMIT);
        assert_eq!(retry_limit_of(Some("3")), 3);
        assert_eq!(retry_limit_of(Some(" 25 ")), 25);
        assert_eq!(retry_limit_of(Some("0")), RETRY_LIMIT);
        assert_eq!(retry_limit_of(Some("-5")), RETRY_LIMIT);
        assert_eq!(retry_limit_of(Some("ten")), RETRY_LIMIT);
        assert_eq!(retry_limit_of(Some("")), RETRY_LIMIT);
    }

    #[test]
    fn the_retry_window_reads_the_env_override_and_ignores_junk() {
        assert_eq!(retry_minutes_of(None), RETRY_MINUTES);
        assert_eq!(retry_minutes_of(Some("5")), 5);
        assert_eq!(retry_minutes_of(Some(" 120 ")), 120);
        assert_eq!(retry_minutes_of(Some("0")), RETRY_MINUTES);
        assert_eq!(retry_minutes_of(Some("-5")), RETRY_MINUTES);
        assert_eq!(retry_minutes_of(Some("thirty")), RETRY_MINUTES);
        assert_eq!(retry_minutes_of(Some("")), RETRY_MINUTES);
    }
}
