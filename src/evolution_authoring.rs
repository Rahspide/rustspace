//! The evolution loop after intake: authoring, deterministic validation,
//! staging, and the explicit apply step (spec §11, §12.1, §12.2, §14).
//!
//! Three branches share one pipeline. **FIX** rewrites one active `SKILL.md`.
//! **DERIVED** stages the parent's files and authors a variant with a new id.
//! **CAPTURED** authors a brand-new skill from a validated proposal contract and
//! must pass the semantic reviewer before it can land.
//!
//! Chain position: `evolution.rs` leaves a `pending` candidate with
//! `blocked_reason='awaiting_authoring'` and an admission row whose
//! `packet_id` still points at the frozen analysis packet. This module takes
//! that candidate, asks the model for one `SKILL.md` authoring turn (§11),
//! validates it (§12.1, plus §12.2 for CAPTURED), and writes it into
//! `<evolution_root>/staging/stage_<32hex>/` with `meta.json`.
//!
//! Nothing here touches an active skill. `apply` is the only writer of a live
//! file or directory, it needs an `action_id` on the command line, and no timer
//! or model call can reach it: the evolution unit runs `evolve --drain`, never
//! `--apply`.
//!
//! Create paths (DERIVED, CAPTURED) differ from FIX at apply: the target
//! directory must not exist, the staged `files/` tree is copied into a sibling
//! temp directory inside the target root and renamed into place, and the
//! parent (DERIVED) is never written.
//!
//! Deviations from the engine, each deliberate:
//!
//! * **One chat turn, no tools.** The vendored prompts keep their markdown and
//!   JSON contract but lose the patch format and the "call the tools" sentence:
//!   this crate has no tool backend for the authoring turn, and the prompt must
//!   not claim one (same rule as the analyzer, §25.4).
//! * **Staging layout.** The engine keeps `before/`, `proposed/` and
//!   `authoring.json`. FIX stages one changed file; create paths stage
//!   `files/` (the whole future skill directory) plus `meta.json`. The
//!   authoring/validation rows live in `evidence.db` where the dashboard reads
//!   them.
//! * **The action row exists at staging** with `commit_status='staged'`, so
//!   `--apply <action_id>` has a handle. A CAPTURED action row is only written
//!   when the semantic reviewer approved it; an unavailable reviewer still
//!   stages the candidate, and `apply` refuses it.
//! * **Behavior eval is off** (§13.4: the built-in worker can never approve).
//!   The flag exists, the default is off, and each staged action records
//!   `skipped: disabled` on its `behavior_eval_results` row.
//! * **No content snapshot/diff blob.** `lineage_content_snapshot` stayed empty
//!   on purpose: 251 MB of those blobs is what this crate replaced.

use crate::config::{Config, env_var};
use crate::evolution::{ActionType, strings};
use crate::llm::{self, Chat};
use crate::skills::{Kind, inside_roots, split_frontmatter, whole_fence, write_atomic};
use crate::store::{Store, mint_id, sha256_hex, stamp_iso, stamp_utc, uuid8};
use rusqlite::{OptionalExtension, Transaction, params};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

/// SKILL.md size bounds relative to the active file, same rule as `fix_skill`.
const SIZE_FLOOR: f64 = 0.5;
const SIZE_CEIL: f64 = 2.0;
/// `name` may not be longer than this (§12.1 `skill_name_too_long`).
const NAME_MAX: usize = 64;
/// Failure context handed to the model, in characters.
const FAILURE_CONTEXT_CHARS: usize = 6_000;
/// Ref previews listed in the failure context.
const CONTEXT_REFS: usize = 8;
/// One attempt plus one recovery for a missing or unreadable reply (§11).
const ATTEMPTS: usize = 2;

/// What one `--drain` did.
#[derive(Debug, Default, Clone)]
pub struct DrainReport {
    pub authored: usize,
    pub staged: usize,
    pub rejected: usize,
    pub failed: usize,
}

/// What one `--apply` did.
#[derive(Debug, Clone)]
pub struct Applied {
    pub action_id: String,
    pub skill_id: String,
    pub active_path: PathBuf,
    /// `None` for a create path: a new skill directory has no previous file.
    pub backup: Option<PathBuf>,
    pub generation: i64,
    pub sha256: String,
}

/// The FIX prompt is optional-review; the semantic reviewer and behavior eval
/// are opt-in flags and both default off.
fn semantic_enabled() -> bool {
    flag("EVOLUTION_SEMANTIC")
}

fn behavior_eval_enabled() -> bool {
    flag("EVOLUTION_BEHAVIOR_EVAL")
}

fn flag(name: &'static str) -> bool {
    env_var(name)
        .map(|v| matches!(v.trim(), "1" | "true" | "yes"))
        .unwrap_or(false)
}

// ---------------------------------------------------------------------------
// Drain: candidate → prompt → model → validation → staging
// ---------------------------------------------------------------------------

/// Author every pending candidate that waits for authoring, of any action
/// type. One model call per candidate (plus one recovery), plus the CAPTURED
/// semantic review. Never applies.
pub fn drain(
    cfg: &Config,
    chat: &dyn Chat,
    engine: &Store,
    evidence: &Store,
    limit: usize,
) -> DrainReport {
    let mut report = DrainReport::default();
    // Orphans are named here and left out of the queue: an admission row is the
    // gate, and a candidate without one must not hold a `limit` slot.
    warn_without_admission(evidence);
    let candidates = match pending(evidence, limit) {
        Ok(rows) => rows,
        Err(error) => {
            tracing::warn!("evolution authoring: cannot read candidates: {error}");
            return report;
        }
    };
    for candidate in candidates {
        match author_one(cfg, chat, engine, evidence, &candidate) {
            Ok(Stage::Staged) => {
                report.authored += 1;
                report.staged += 1;
            }
            Ok(Stage::Rejected) => {
                report.authored += 1;
                report.rejected += 1;
            }
            Ok(Stage::Skipped) => {}
            Ok(Stage::Failed) | Err(_) => report.failed += 1,
        }
    }
    report
}

enum Stage {
    Staged,
    Rejected,
    Skipped,
    Failed,
}

struct Candidate {
    id: String,
    action: ActionType,
    target: String,
    direction: String,
    decision_id: String,
    admission_id: String,
    packet_id: String,
    task_ids: Vec<String>,
    job_id: String,
    /// §11 CAPTURED proposal contract, as the analyzer wrote it.
    contract: Value,
    /// `admission_results.source_validation_passed`: a CAPTURED authoring
    /// precondition.
    source_validated: bool,
}

/// Pending candidates with no `admission_results` row: nothing authoring may do
/// with them, and the queue skips them. Name them here instead of leaving them
/// anonymous. Read-only.
fn warn_without_admission(evidence: &Store) {
    let Ok(conn) = evidence.connect() else {
        return;
    };
    let orphans = conn
        .prepare(
            "SELECT c.candidate_id, c.admission_id
               FROM evolution_candidates c
               LEFT JOIN admission_results a ON a.admission_id = c.admission_id
              WHERE c.status = 'pending'
                AND c.blocked_reason = 'awaiting_authoring'
                AND a.admission_id IS NULL",
        )
        .and_then(|mut stmt| {
            let rows =
                stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
        });
    match orphans {
        Ok(orphans) => {
            for (candidate, admission) in orphans {
                tracing::warn!(
                    "evolution authoring: candidate {candidate} stays pending, no admission_results row for admission_id={admission}"
                );
            }
        }
        Err(error) => tracing::warn!(
            "evolution authoring: cannot check candidates without an admission row: {error}"
        ),
    }
}

fn pending(evidence: &Store, limit: usize) -> Result<Vec<Candidate>, String> {
    let conn = evidence.connect().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare(
            "SELECT c.candidate_id, c.target_skill_ids_json, c.decision_snapshot_json,
                    c.decision_id, c.admission_id, COALESCE(a.packet_id, ''),
                    c.source_task_ids_json, COALESCE(d.trigger_job_id, ''),
                    c.proposed_action, COALESCE(d.proposal_contract_json, '{}'),
                    COALESCE(a.source_validation_passed, 0)
               FROM evolution_candidates c
               LEFT JOIN admission_results a ON a.admission_id = c.admission_id
               LEFT JOIN decision_rationales d ON d.decision_id = c.decision_id
              WHERE c.status = 'pending'
                AND c.blocked_reason = 'awaiting_authoring'
                AND c.proposed_action IN ('FIX', 'DERIVED', 'CAPTURED')
                AND a.admission_id IS NOT NULL
              ORDER BY c.created_at
              LIMIT ?1",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([limit as i64], |r| {
            let targets = strings(r.get::<_, String>(1)?);
            let snapshot: Value =
                serde_json::from_str(&r.get::<_, String>(2)?).unwrap_or(json!({}));
            let action: String = r.get(8)?;
            Ok(Candidate {
                id: r.get(0)?,
                action: match action.as_str() {
                    "DERIVED" => ActionType::Derived,
                    "CAPTURED" => ActionType::Captured,
                    _ => ActionType::Fix,
                },
                target: targets.first().cloned().unwrap_or_default(),
                direction: snapshot
                    .get("reason_summary")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                decision_id: r.get(3)?,
                admission_id: r.get(4)?,
                packet_id: r.get(5)?,
                task_ids: strings(r.get::<_, String>(6)?),
                job_id: r.get(7)?,
                contract: serde_json::from_str(&r.get::<_, String>(9)?).unwrap_or(json!({})),
                source_validated: r.get::<_, i64>(10)? != 0,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|e| e.to_string())
}

/// The active file of one skill, canonicalised and confirmed inside the roots.
pub struct Target {
    pub skill_id: String,
    pub name: String,
    pub file: PathBuf,
    pub base: String,
    pub base_sha256: String,
}

/// The active file of one skill: the registry row's path when it reads, the
/// index's own otherwise.
fn target_of(cfg: &Config, engine: &Store, skill_id: &str) -> Result<Target, String> {
    let conn = engine.connect().map_err(|e| e.to_string())?;
    let (path, name): (String, String) = conn
        .query_row(
            "SELECT path, name FROM skill_records WHERE skill_id = ?1",
            [skill_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("unknown_target_skill:{skill_id}"))?;
    // The legacy store was written inside the OpenSpace container, where this
    // tree sat at `/legacy/skills`; those paths do not exist here, so the
    // index's own path wins when the recorded one does not read.
    let file = crate::index::skill_file(Some(&cfg.index_db), skill_id, &name, &path)
        .ok_or_else(|| format!("no readable SKILL.md for {skill_id} ({path})"))?;
    let file = inside_roots(cfg, &file)?;
    let base =
        std::fs::read_to_string(&file).map_err(|e| format!("read {}: {e}", file.display()))?;
    let base_sha256 = sha256_hex(&base);
    Ok(Target {
        skill_id: skill_id.to_string(),
        name,
        file,
        base,
        base_sha256,
    })
}

/// The failure context the prompt shows: the frozen analysis block plus the
/// packet's ref previews. Read from `evidence.db`, so it cannot drift from what
/// admission saw.
fn failure_context(evidence: &Store, packet_id: &str) -> String {
    let packet = evidence
        .connect()
        .ok()
        .and_then(|conn| {
            conn.query_row(
                "SELECT packet_json FROM evidence_packets WHERE packet_id = ?1",
                [packet_id],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .ok()
            .flatten()
        })
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .unwrap_or(json!({}));
    let analysis = packet.get("analysis").cloned().unwrap_or(json!({}));
    let text = |key: &str| {
        analysis
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    let list = |key: &str| {
        strings(
            analysis
                .get(key)
                .map(|v| v.to_string())
                .unwrap_or_else(|| "[]".into()),
        )
    };

    let mut out = format!(
        "TASK {}\nSTATUS: {}\nNOTE: {}\n",
        text("task_id"),
        if analysis
            .get("task_completed")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            "success"
        } else {
            "failed"
        },
        text("execution_note")
    );
    let tool_issues = list("tool_issues");
    if !tool_issues.is_empty() {
        out.push_str("TOOL ISSUES:\n");
        for issue in &tool_issues {
            out.push_str(&format!("- {issue}\n"));
        }
    }
    let phase_failed = list("phase_failed_skill_ids");
    if !phase_failed.is_empty() {
        out.push_str(&format!(
            "PHASE FAILED SKILLS: {}\n",
            phase_failed.join(", ")
        ));
    }
    let refs: Vec<String> = packet
        .get("refs")
        .and_then(Value::as_array)
        .map(|raw| {
            raw.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    out.push_str("EVIDENCE REFS:\n");
    let seen = evidence.connect().ok();
    for id in refs.iter().take(CONTEXT_REFS) {
        let preview = seen
            .as_ref()
            .and_then(|conn| {
                conn.query_row(
                    "SELECT ref_type, COALESCE(uri, ''), preview FROM resource_refs
                      WHERE ref_id = ?1",
                    [id],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                        ))
                    },
                )
                .optional()
                .ok()
                .flatten()
            })
            .map(|(kind, uri, preview)| {
                let text = preview.replace('\n', " ");
                if uri.is_empty() {
                    format!("- {id} [{kind}]: {text}")
                } else {
                    format!("- {id} [{kind}] {uri}: {text}")
                }
            })
            .unwrap_or_else(|| format!("- {id}"));
        out.push_str(&preview);
        out.push('\n');
    }
    out.chars().take(FAILURE_CONTEXT_CHARS).collect()
}

fn author_one(
    cfg: &Config,
    chat: &dyn Chat,
    engine: &Store,
    evidence: &Store,
    candidate: &Candidate,
) -> Result<Stage, String> {
    match candidate.action {
        ActionType::Fix => author_fix(cfg, chat, engine, evidence, candidate),
        ActionType::Derived => author_derived(cfg, chat, engine, evidence, candidate),
        ActionType::Captured => author_captured(cfg, chat, engine, evidence, candidate),
    }
}

/// FIX: rewrite the one active file the candidate targets.
fn author_fix(
    cfg: &Config,
    chat: &dyn Chat,
    engine: &Store,
    evidence: &Store,
    candidate: &Candidate,
) -> Result<Stage, String> {
    if candidate.target.is_empty() {
        fail_candidate(evidence, &candidate.id, "missing_target_skill");
        return Ok(Stage::Failed);
    }
    let target = match target_of(cfg, engine, &candidate.target) {
        Ok(target) => target,
        Err(error) => {
            fail_candidate(evidence, &candidate.id, &error);
            return Ok(Stage::Failed);
        }
    };
    if candidate.direction.trim().is_empty() {
        fail_candidate(evidence, &candidate.id, "missing_direction");
        return Ok(Stage::Skipped);
    }

    let context = failure_context(evidence, &candidate.packet_id);
    let prompt = fix_prompt(&target.base, &candidate.direction, &context);
    let Some(authored) = author(chat, &prompt) else {
        fail_candidate(evidence, &candidate.id, "authoring_failed");
        return Ok(Stage::Failed);
    };

    let verdict = deterministic(&target, &authored.content, &authored.intent, &authored.eval);
    let warnings = semantic_review(chat, &target, &authored.content, &verdict);
    let outcome = if !verdict.failures.is_empty() {
        "reject"
    } else if !warnings.is_empty() {
        "needs_human_review"
    } else {
        "approve"
    };

    if outcome == "reject" {
        reject_candidate(
            evidence,
            candidate,
            outcome,
            &verdict.failures,
            &warnings,
            "validation_rejected",
        )?;
        return Ok(Stage::Rejected);
    }
    stage(
        cfg,
        evidence,
        candidate,
        &target,
        &authored,
        outcome,
        &verdict.failures,
        &warnings,
    )
}

/// The shared rejection path when the model's reply carries no skill name.
fn reject_missing_name(
    evidence: &Store,
    candidate: &Candidate,
    authored: &Authored,
) -> Result<Stage, String> {
    let (authoring_id, validation_id) = partial_ids(candidate, &authored.content);
    record_validation(
        evidence,
        &authoring_id,
        &candidate.decision_id,
        &candidate.packet_id,
        &validation_id,
        "reject",
        &["missing_skill_name".to_string()],
        &[],
        &["SKILL.md".to_string()],
    )?;
    fail_candidate(evidence, &candidate.id, "validation_rejected");
    Ok(Stage::Rejected)
}

#[allow(clippy::too_many_arguments)]
/// New-skill validation shared by DERIVED and CAPTURED: deterministic checks
/// plus duplicate detection; any failure rejects the candidate outright.
fn validate_new_skill(
    cfg: &Config,
    engine: &Store,
    evidence: &Store,
    candidate: &Candidate,
    action: ActionType,
    parent: Option<&Target>,
    authored: &Authored,
    skill_id: &str,
    name: &str,
) -> Result<Option<Stage>, String> {
    let mut verdict = deterministic_new(
        action,
        parent,
        &authored.content,
        &authored.intent,
        &authored.eval,
    );
    verdict
        .failures
        .extend(duplicate(cfg, engine, skill_id, name));
    if !verdict.failures.is_empty() {
        reject_candidate(
            evidence,
            candidate,
            "reject",
            &verdict.failures,
            &[],
            "validation_rejected",
        )?;
        return Ok(Some(Stage::Rejected));
    }
    Ok(None)
}

/// DERIVED: stage the parent's files as the base, author a variant whose name
/// and id are new, and never touch the parent.
fn author_derived(
    cfg: &Config,
    chat: &dyn Chat,
    engine: &Store,
    evidence: &Store,
    candidate: &Candidate,
) -> Result<Stage, String> {
    if candidate.target.is_empty() {
        fail_candidate(evidence, &candidate.id, "missing_parent_skill");
        return Ok(Stage::Failed);
    }
    let parent = match target_of(cfg, engine, &candidate.target) {
        Ok(parent) => parent,
        Err(error) => {
            fail_candidate(evidence, &candidate.id, &error);
            return Ok(Stage::Failed);
        }
    };
    if candidate.direction.trim().is_empty() {
        fail_candidate(evidence, &candidate.id, "missing_direction");
        return Ok(Stage::Skipped);
    }
    let context = failure_context(evidence, &candidate.packet_id);
    let prompt = derived_prompt(&parent, &candidate.direction, &context);
    let Some(authored) = author(chat, &prompt) else {
        fail_candidate(evidence, &candidate.id, "authoring_failed");
        return Ok(Stage::Failed);
    };
    let generation = parent_generation(engine, &parent.skill_id) + 1;
    let Some(name) = author_name(&authored.content) else {
        return reject_missing_name(evidence, candidate, &authored);
    };
    let skill_id = new_skill_id(&name, generation, &candidate.id);
    if let Some(stage) = validate_new_skill(
        cfg,
        engine,
        evidence,
        candidate,
        ActionType::Derived,
        Some(&parent),
        &authored,
        &skill_id,
        &name,
    )? {
        return Ok(stage);
    }
    let create = Create {
        action: ActionType::Derived,
        skill_id,
        name,
        description: author_description(&authored.content),
        generation,
        root: create_root(cfg),
        parent: Some(parent),
    };
    stage_create(cfg, evidence, candidate, &create, &authored, "approve", &[])
}

/// CAPTURED: a brand-new skill from a validated proposal. The semantic
/// reviewer is a hard gate; without an explicit approval nothing lands, and
/// without a reviewer at all the candidate stays staged for a human.
fn author_captured(
    cfg: &Config,
    chat: &dyn Chat,
    engine: &Store,
    evidence: &Store,
    candidate: &Candidate,
) -> Result<Stage, String> {
    if candidate.contract.as_object().is_none_or(|o| o.is_empty()) {
        fail_candidate(evidence, &candidate.id, "missing_capture_contract");
        return Ok(Stage::Rejected);
    }
    if !candidate.source_validated {
        fail_candidate(
            evidence,
            &candidate.id,
            "captured_source_validation_not_admitted",
        );
        return Ok(Stage::Rejected);
    }
    let context = failure_context(evidence, &candidate.packet_id);
    let prompt = captured_prompt(&candidate.contract, &candidate.direction, &context);
    let Some(authored) = author(chat, &prompt) else {
        fail_candidate(evidence, &candidate.id, "authoring_failed");
        return Ok(Stage::Failed);
    };
    let Some(name) = author_name(&authored.content) else {
        return reject_missing_name(evidence, candidate, &authored);
    };
    let skill_id = new_skill_id(&name, 0, &candidate.id);
    if let Some(stage) = validate_new_skill(
        cfg,
        engine,
        evidence,
        candidate,
        ActionType::Captured,
        None,
        &authored,
        &skill_id,
        &name,
    )? {
        return Ok(stage);
    }

    let review = capture_review(chat, &authored.content, &candidate.contract, &context);
    match &review {
        Review::Rejected(reasons) => {
            let warnings: Vec<String> = reasons
                .iter()
                .map(|reason| format!("capture:semantic:reject:{reason}"))
                .collect();
            reject_candidate(
                evidence,
                candidate,
                "reject",
                &[],
                &warnings,
                "semantic_rejected",
            )?;
            return Ok(Stage::Rejected);
        }
        Review::Unavailable(error) => {
            // Staged, not approved: `apply` refuses until a reviewer approves.
            let create = Create {
                action: ActionType::Captured,
                skill_id,
                name,
                description: author_description(&authored.content),
                generation: 0,
                root: create_root(cfg),
                parent: None,
            };
            return stage_create(
                cfg,
                evidence,
                candidate,
                &create,
                &authored,
                "needs_human_review",
                &[format!("capture:semantic:unavailable:{error}")],
            );
        }
        Review::Approved => {}
    }
    let create = Create {
        action: ActionType::Captured,
        skill_id,
        name,
        description: author_description(&authored.content),
        generation: 0,
        root: create_root(cfg),
        parent: None,
    };
    stage_create(
        cfg,
        evidence,
        candidate,
        &create,
        &authored,
        "approve",
        &["capture:semantic:approve".to_string()],
    )
}

/// One validation row plus a failed candidate: the artifact is not staged and
/// `--apply` has nothing to pick up.
fn reject_candidate(
    evidence: &Store,
    candidate: &Candidate,
    outcome: &str,
    failures: &[String],
    warnings: &[String],
    blocked: &str,
) -> Result<(), String> {
    let (authoring_id, validation_id) = partial_ids(candidate, &sha256_hex(outcome));
    record_validation(
        evidence,
        &authoring_id,
        &candidate.decision_id,
        &candidate.packet_id,
        &validation_id,
        outcome,
        failures,
        warnings,
        &["SKILL.md".to_string()],
    )?;
    fail_candidate(evidence, &candidate.id, blocked);
    Ok(())
}

fn partial_ids(candidate: &Candidate, seed: &str) -> (String, String) {
    let uid = &sha256_hex(&format!("{}:{seed}", candidate.id))[..24];
    (format!("auth_{uid}"), format!("val_{uid}"))
}

/// `{name}__v{generation}_{uuid8}` (§14).
pub fn new_skill_id(name: &str, generation: i64, seed: &str) -> String {
    format!("{name}__v{generation}_{}", uuid8(seed))
}

/// Read the file the model answered with. `status: failed` is a decline, not a
/// crash: the candidate is retried by the next drain.
fn author(chat: &dyn Chat, prompt: &str) -> Option<Authored> {
    for attempt in 0..ATTEMPTS {
        let user = if attempt == 0 {
            prompt.to_string()
        } else {
            format!(
                "{prompt}\n\nYour previous reply did not end with the finalization block \
                 or the block was not valid JSON. Answer again: the complete SKILL.md, \
                 then exactly one `*** Begin Evolution Finalization` JSON block."
            )
        };
        match llm::chat(chat, SYSTEM, &user) {
            Ok(raw) => match parse_reply(&raw) {
                Ok(authored) => return Some(authored),
                Err(error) => tracing::warn!("evolution authoring: reply rejected: {error}"),
            },
            Err(error) => tracing::warn!("evolution authoring: model error: {error}"),
        }
    }
    None
}

struct Authored {
    content: String,
    summary: String,
    intent: Value,
    eval: Value,
}

const BEGIN: &str = "*** Begin Evolution Finalization";
const END: &str = "*** End Evolution Finalization";

fn parse_reply(raw: &str) -> Result<Authored, String> {
    let start = raw.find(BEGIN).ok_or("reply has no finalization block")?;
    let content = raw[..start].trim_end().to_string();
    let rest = &raw[start + BEGIN.len()..];
    let stop = rest.find(END).ok_or("finalization block is not closed")?;
    let block: Value = serde_json::from_str(rest[..stop].trim())
        .map_err(|e| format!("finalization block is not valid JSON: {e}"))?;
    match block.get("status").and_then(Value::as_str) {
        Some("complete") => {}
        Some("failed") => {
            return Err(format!(
                "model declined: {}",
                block
                    .get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or("no reason")
            ));
        }
        other => return Err(format!("finalization status is {other:?}")),
    }
    if content.trim().is_empty() {
        return Err("reply contains no file before the finalization block".into());
    }
    Ok(Authored {
        content: format!("{}\n", content.trim_end()),
        summary: block
            .get("change_summary")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string(),
        intent: block
            .get("intent_spec")
            .filter(|v| v.is_object())
            .cloned()
            .unwrap_or(json!({})),
        eval: block
            .get("eval_plan")
            .filter(|v| v.is_object())
            .cloned()
            .unwrap_or(json!({})),
    })
}

// ---------------------------------------------------------------------------
// Deterministic validation (§12.1)
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone)]
pub struct Verdict {
    pub failures: Vec<String>,
    pub warnings: Vec<String>,
}

/// A parsed frontmatter key list: `(key, value kind)` in file order.
type Keys = Vec<(String, Kind)>;

/// Schema group (§12.1 step 2): the file exists, is not one fence, and both
/// frontmatters parse. Returns the key lists, or `None` when the file cannot be
/// read far enough for the other groups to mean anything.
fn frontmatter_group(
    target: &Target,
    staged: &str,
    fail: &mut dyn FnMut(String),
) -> Option<(Keys, Keys)> {
    if staged.trim().is_empty() {
        fail("missing_skill_md".into());
        return None;
    }
    if whole_fence(staged) {
        fail("whole_file_fence".into());
    }
    let (base_keys, _) = match split_frontmatter(&target.base) {
        Ok(parsed) => parsed,
        Err(error) => {
            fail(format!("base_frontmatter_unreadable:{error}"));
            return None;
        }
    };
    let (keys, body) = match split_frontmatter(staged) {
        Ok(parsed) => parsed,
        Err(error) if error.contains("not closed") => {
            fail("frontmatter_unterminated".into());
            return None;
        }
        Err(_) => {
            fail("frontmatter_missing".into());
            return None;
        }
    };
    if body.lines().find(|l| !l.trim().is_empty()).map(str::trim) == Some("---") {
        fail("multiple_frontmatter_blocks".into());
    }
    if body.trim().is_empty() {
        fail("missing_body".into());
    }
    Some((base_keys, keys))
}

/// The skill's identity must survive the edit: a sanitised name, no longer than
/// `NAME_MAX`, unchanged, and a description that is still there.
fn name_group(target: &Target, staged: &str, fail: &mut dyn FnMut(String)) {
    match frontmatter_string(staged, "name").as_deref() {
        None | Some("") => fail("missing_skill_name".into()),
        Some(name) => {
            if name.chars().count() > NAME_MAX {
                fail("skill_name_too_long".into());
            }
            let sanitized = !name.is_empty()
                && name.chars().all(|c| {
                    c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_' || c == '.'
                });
            if !sanitized {
                fail("skill_name_not_sanitized".into());
            }
            if name != target.name {
                fail(format!("skill_name_changed:{}->{name}", target.name));
            }
        }
    }
    if frontmatter_string(staged, "description").is_none_or(|d| d.trim().is_empty()) {
        fail("missing_description".into());
    }
}

/// Every base key must still be there, with the same value kind.
fn keys_group(base_keys: &[(String, Kind)], keys: &[(String, Kind)], fail: &mut dyn FnMut(String)) {
    for (key, kind) in base_keys {
        match keys.iter().find(|(k, _)| k == key) {
            None => fail(format!("frontmatter_key_dropped:{key}")),
            Some((_, new_kind)) if new_kind != kind => {
                fail(format!("frontmatter_key_type_changed:{key}"))
            }
            Some(_) => {}
        }
    }
}

/// The deterministic group: frontmatter parses, required keys keep their types,
/// name unchanged and sanitised, size bounds, body present, no whole-file
/// fence, no secret, authoring contract fields present. Path containment is
/// checked before the model runs (`target_of`).
pub fn deterministic(target: &Target, staged: &str, intent: &Value, eval: &Value) -> Verdict {
    let mut verdict = Verdict::default();
    let mut fail = |id: String| verdict.failures.push(id);

    let Some((base_keys, keys)) = frontmatter_group(target, staged, &mut fail) else {
        return verdict;
    };
    name_group(target, staged, &mut fail);
    keys_group(&base_keys, &keys, &mut fail);
    let before = target.base.chars().count().max(1) as f64;
    let after = staged.chars().count() as f64;
    if after / before < SIZE_FLOOR {
        fail("content_shrank".into());
    }
    if after / before > SIZE_CEIL {
        fail("content_grew".into());
    }
    if secret(staged) {
        fail("secret_in_proposed_content".into());
    }
    if intent.as_object().is_none_or(|o| o.is_empty()) {
        fail("missing_intent_spec".into());
    }
    if eval.as_object().is_none_or(|o| o.is_empty()) {
        fail("missing_eval_plan".into());
    }
    verdict
}

/// The deterministic group for a create path (DERIVED, CAPTURED). There is no
/// base file to stay close to, so the size band and the "keys survive" rule do
/// not apply. What does apply: readable frontmatter, a sanitised new name, a
/// description, a body, no fence, no secret, and the §13.1 contract fields the
/// action type needs.
fn deterministic_new(
    action: ActionType,
    parent: Option<&Target>,
    staged: &str,
    intent: &Value,
    eval: &Value,
) -> Verdict {
    let mut verdict = Verdict::default();
    {
        let mut fail = |id: String| verdict.failures.push(id);
        if !existing_groups(staged, parent, &mut fail) {
            return verdict;
        }
    }
    let mut fail = |id: String| verdict.failures.push(id);
    contract_group(action, intent, eval, &mut fail);
    verdict
}

/// Deterministic checks for a `SKILL.md` that already exists and has no base
/// edit to compare against: readable frontmatter and body, a sanitised name
/// within the length limit, a description, no whole-file fence, no secret.
/// Reused by the trust promotion pass.
pub fn validate_existing(content: &str) -> Verdict {
    let mut verdict = Verdict::default();
    let mut fail = |id: String| verdict.failures.push(id);
    existing_groups(content, None, &mut fail);
    verdict
}

/// The groups both an existing file and a new skill share; `false` means the
/// shape is too broken for the caller to add anything meaningful.
fn existing_groups(staged: &str, parent: Option<&Target>, fail: &mut dyn FnMut(String)) -> bool {
    if !shape_group(staged, fail) {
        return false;
    }
    identity_group(staged, parent, fail);
    if secret(staged) {
        fail("secret_in_proposed_content".into());
    }
    true
}

/// A create path has no base file: what must hold is a readable frontmatter and
/// a body, not the base's keys or size band. `false` means the file is too
/// broken for the other groups to mean anything.
fn shape_group(staged: &str, fail: &mut dyn FnMut(String)) -> bool {
    if staged.trim().is_empty() {
        fail("missing_skill_md".into());
        return false;
    }
    if whole_fence(staged) {
        fail("whole_file_fence".into());
    }
    let (_, body) = match split_frontmatter(staged) {
        Ok(parsed) => parsed,
        Err(error) if error.contains("not closed") => {
            fail("frontmatter_unterminated".into());
            return false;
        }
        Err(_) => {
            fail("frontmatter_missing".into());
            return false;
        }
    };
    if body.lines().find(|l| !l.trim().is_empty()).map(str::trim) == Some("---") {
        fail("multiple_frontmatter_blocks".into());
    }
    if body.trim().is_empty() {
        fail("missing_body".into());
    }
    true
}

/// A new skill needs its own identity: a sanitised name that is neither the
/// parent's nor empty, and a description.
fn identity_group(staged: &str, parent: Option<&Target>, fail: &mut dyn FnMut(String)) {
    match frontmatter_string(staged, "name").as_deref() {
        None | Some("") => fail("missing_skill_name".into()),
        Some(name) => {
            if name.chars().count() > NAME_MAX {
                fail("skill_name_too_long".into());
            }
            if !sanitized(name) {
                fail("skill_name_not_sanitized".into());
            }
            if parent.is_some_and(|p| p.name == name) {
                fail("duplicate_skill_name_parent".into());
            }
        }
    }
    if frontmatter_string(staged, "description").is_none_or(|d| d.trim().is_empty()) {
        fail("missing_description".into());
    }
}

/// The §13.1 fields an action type cannot do without: routing queries, a
/// success criterion, and its own difference or pattern statement.
fn contract_group(action: ActionType, intent: &Value, eval: &Value, fail: &mut dyn FnMut(String)) {
    if intent.as_object().is_none_or(|o| o.is_empty()) {
        fail("missing_intent_spec".into());
        return;
    }
    if eval.as_object().is_none_or(|o| o.is_empty()) {
        fail("missing_eval_plan".into());
        return;
    }
    if !has_list(eval, "positive_trigger_queries") {
        fail("missing_positive_trigger_queries".into());
    }
    if !has_list(eval, "negative_trigger_queries") {
        fail("missing_negative_trigger_queries".into());
    }
    if !has_list(intent, "success_criteria") && !has_list(eval, "success_criteria") {
        fail("missing_success_criteria".into());
    }
    for (key, _) in required_statements(action) {
        if !has_text(intent, key) {
            fail(format!("missing_{key}"));
        }
    }
}

fn has_list(value: &Value, key: &str) -> bool {
    value
        .get(key)
        .and_then(Value::as_array)
        .is_some_and(|items| !items.is_empty())
}

fn has_text(value: &Value, key: &str) -> bool {
    value
        .get(key)
        .and_then(Value::as_str)
        .is_some_and(|text| !text.trim().is_empty())
}

fn sanitized(name: &str) -> bool {
    !name.is_empty()
        && name.chars().all(|c| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_' || c == '.'
        })
}

/// §12.1 step 7: the id must not exist in the store and the name must not
/// exist in the store or in any active root, including under a differently
/// named directory.
pub fn duplicate(cfg: &Config, engine: &Store, skill_id: &str, name: &str) -> Vec<String> {
    let mut failures = Vec::new();
    let stored: i64 = engine
        .connect()
        .ok()
        .and_then(|conn| {
            conn.query_row(
                "SELECT count(*) FROM skill_records WHERE skill_id = ?1 OR name = ?2",
                params![skill_id, name],
                |r| r.get(0),
            )
            .ok()
        })
        .unwrap_or(0);
    if stored > 0 {
        failures.push(format!("duplicate_skill:{skill_id}"));
    }
    for root in &cfg.skill_dirs {
        if root.join(skill_id).exists() || root.join(name).exists() {
            if !failures.iter().any(|f| f.starts_with("duplicate_skill:")) {
                failures.push(format!("duplicate_skill:{skill_id}"));
            }
            continue;
        }
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let file = entry.path().join("SKILL.md");
            let Ok(text) = std::fs::read_to_string(&file) else {
                continue;
            };
            if frontmatter_string(&text, "name").as_deref() == Some(name) {
                if !failures.iter().any(|f| f.starts_with("duplicate_skill:")) {
                    failures.push(format!("duplicate_skill_name:{name}"));
                }
                break;
            }
        }
    }
    failures
}

/// The configured root a new directory belongs in: the one holding the parent
/// file (DERIVED), else the first existing root (CAPTURED).
/// Every skill evolution creates lands in its own tree: the curated roots are
/// mounted read-only, so a new skill never goes beside its parent.
fn create_root(cfg: &Config) -> PathBuf {
    cfg.evolved_dir.clone()
}

fn parent_generation(engine: &Store, skill_id: &str) -> i64 {
    engine
        .connect()
        .ok()
        .and_then(|conn| {
            conn.query_row(
                "SELECT lineage_generation FROM skill_records WHERE skill_id = ?1",
                [skill_id],
                |r| r.get::<_, i64>(0),
            )
            .optional()
            .ok()
            .flatten()
        })
        .unwrap_or(0)
}

fn author_name(content: &str) -> Option<String> {
    frontmatter_string(content, "name").filter(|name| !name.trim().is_empty())
}

fn author_description(content: &str) -> String {
    frontmatter_string(content, "description").unwrap_or_default()
}

/// The one-line value of a top-level frontmatter string key.
fn frontmatter_string(text: &str, key: &str) -> Option<String> {
    let (_, body) = split_frontmatter(text).ok()?;
    let front = &text[..text.len() - body.len()];
    front.lines().find_map(|line| {
        let rest = line.strip_prefix(&format!("{key}:"))?;
        let value = rest.trim().trim_matches('"').trim_matches('\'').trim();
        Some(value.to_string())
    })
}

/// `_secret_failures`: private key blocks and the token prefixes that show up in
/// pasted commands. Narrow on purpose — a scanner that guesses would reject real
/// skills.
pub(crate) fn secret(text: &str) -> bool {
    const MARKERS: [&str; 6] = [
        "-----BEGIN RSA PRIVATE KEY-----",
        "-----BEGIN OPENSSH PRIVATE KEY-----",
        "-----BEGIN PRIVATE KEY-----",
        "sk-ant-",
        "ghp_",
        "xoxb-",
    ];
    MARKERS.iter().any(|marker| text.contains(marker))
}

/// Optional semantic pass: warnings only, one call, off unless
/// `RUSTSPACE_EVOLUTION_SEMANTIC=1`. A model error is a warning, never a
/// failure: the deterministic group is the gate.
fn semantic_review(
    chat: &dyn Chat,
    target: &Target,
    staged: &str,
    verdict: &Verdict,
) -> Vec<String> {
    if !semantic_enabled() {
        return Vec::new();
    }
    let prompt = format!(
        "Review a proposed edit to the skill `{}`. Report only problems that would \
         make the edit wrong: lost instructions, contradicted evidence, invented \
         capabilities. Answer with JSON {{\"problems\": [\"...\"]}}; an empty list \
         means no problem.\n\nDiff direction: {}\nFailures already found: {:?}\n\n\
         ---BEGIN PROPOSED---\n{staged}\n---END PROPOSED---",
        target.name, target.skill_id, verdict.failures
    );
    match llm::chat(
        chat,
        "You review one SKILL.md edit and answer with one JSON object.",
        &prompt,
    ) {
        Ok(raw) => serde_json::from_str::<Value>(trim_fence(&raw))
            .ok()
            .and_then(|v| v.get("problems").and_then(Value::as_array).cloned())
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(|p| format!("semantic:{p}"))
                    .collect()
            })
            .unwrap_or_else(|| vec!["semantic:unreadable_review".to_string()]),
        Err(error) => vec![format!("semantic:model_error:{error}")],
    }
}

fn trim_fence(text: &str) -> &str {
    let trimmed = text.trim();
    let Some(rest) = trimmed.strip_prefix("```") else {
        return trimmed;
    };
    let rest = rest.strip_prefix("json").unwrap_or(rest);
    rest.strip_suffix("```").unwrap_or(rest).trim()
}

// ---------------------------------------------------------------------------
// Semantic reviewer (§12.2): CAPTURED only, and a hard gate
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Review {
    Approved,
    Rejected(Vec<String>),
    /// No usable answer: the model is down, not configured, or unreadable.
    /// Fail-closed to "staged but not approvable", never to a commit.
    Unavailable(String),
}

const CAPTURE_REVIEW_SYSTEM: &str = "You are the semantic gate for one captured \
skill. You answer with one JSON object and nothing else. You have no tools.";

/// One review call plus one recovery on unreadable output (§12.2). A transport
/// or auth error is `Unavailable` at once: `llm::chat` already retried 429/5xx.
fn capture_review(chat: &dyn Chat, staged: &str, contract: &Value, context: &str) -> Review {
    let prompt = format!(
        "A new skill is proposed from one successful task. Approve it only if all hold:\n\
         1. Every claim is supported by the capture contract below; nothing is added that \
         the evidence did not show.\n\
         2. No capability, provider, period, field or accuracy is claimed beyond the \
         validated postcondition; limitations are stated.\n\
         3. It contains no secrets, credentials, tokens or machine-specific absolute paths.\n\
         4. It is reusable: the body describes a procedure, not one run's transcript.\n\
         5. It does not describe bypassing permissions, approvals, access controls or \
         security boundaries.\n\
         6. The name, description and body agree, and the name is specific enough to route.\n\n\
         Capture contract:\n{contract}\n\n\
         Frozen execution evidence (the only source the skill may draw specifics from):\n{context}\n\n\
         ---BEGIN SKILL.md---\n{staged}\n---END SKILL.md---\n\n\
         Answer with one JSON object: {{\"outcome\": \"approve\"|\"reject\", \
         \"reasons\": [\"...\"]}}. Reasons are required for a reject and empty for approve."
    );
    let mut last = "unreadable_review".to_string();
    for _ in 0..ATTEMPTS {
        match llm::chat(chat, CAPTURE_REVIEW_SYSTEM, &prompt) {
            Ok(raw) => match parse_review(&raw) {
                Ok(review) => return review,
                Err(error) => last = format!("unreadable_review:{error}"),
            },
            Err(error) => return Review::Unavailable(format!("model_error:{error}")),
        }
    }
    Review::Unavailable(last)
}

fn parse_review(raw: &str) -> Result<Review, String> {
    let value: Value =
        serde_json::from_str(trim_fence(raw)).map_err(|e| format!("not JSON: {e}"))?;
    match value.get("outcome").and_then(Value::as_str).map(str::trim) {
        Some("approve") => Ok(Review::Approved),
        Some("reject") => Ok(Review::Rejected(
            value
                .get("reasons")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
        )),
        other => Err(format!("outcome {other:?}")),
    }
}

// ---------------------------------------------------------------------------
// Staging
// ---------------------------------------------------------------------------

/// Ids and paths both staging paths derive; `begin_stage` creates the staging
/// directory, `commit_stage` does the shared bookkeeping tail.
struct StagePlan {
    stage_id: String,
    dir: PathBuf,
    authoring_id: String,
    validation_id: String,
    action_id: String,
    now: String,
}

fn begin_stage(cfg: &Config, candidate: &Candidate, outcome: &str) -> Result<StagePlan, String> {
    let stage_id = format!(
        "stage_{}",
        &sha256_hex(&format!("{}:{}", candidate.id, mint_id("n", &candidate.id)))[..32]
    );
    let dir = cfg.evolution_root.join("staging").join(&stage_id);
    std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let authoring_id = format!(
        "auth_{}",
        &sha256_hex(&format!("{}:{}", candidate.id, stage_id))[..24]
    );
    let validation_id = format!(
        "val_{}",
        &sha256_hex(&format!("{authoring_id}:{outcome}"))[..24]
    );
    Ok(StagePlan {
        stage_id,
        dir,
        authoring_id,
        validation_id,
        action_id: mint_id("act", &candidate.id),
        now: stamp_iso(),
    })
}

/// The meta.json keys both actions share; `extra` carries the action-specific
/// ones (serde_json maps are sorted, so merge order cannot change the bytes).
fn write_stage_meta(
    plan: &StagePlan,
    candidate: &Candidate,
    cfg: &Config,
    authored: &Authored,
    staged_sha256: &str,
    extra: Map<String, Value>,
) -> Result<(), String> {
    let mut meta = json!({
        "staging_id": plan.stage_id,
        "candidate_id": candidate.id,
        "decision_id": candidate.decision_id,
        "admission_id": candidate.admission_id,
        "packet_id": candidate.packet_id,
        "staged_sha256": staged_sha256,
        "authoring_id": plan.authoring_id,
        "validation_id": plan.validation_id,
        "action_id": plan.action_id,
        "change_summary": authored.summary,
        "intent_spec": authored.intent,
        "eval_plan": authored.eval,
        "model": cfg.llm_model,
        "source_task_ids": candidate.task_ids,
        "created_at": plan.now,
    });
    if let Value::Object(map) = &mut meta {
        for (key, value) in extra {
            map.insert(key, value);
        }
    }
    std::fs::write(
        plan.dir.join("meta.json"),
        serde_json::to_vec_pretty(&meta).map_err(|e| e.to_string())?,
    )
    .map_err(|e| format!("write meta.json: {e}"))?;
    Ok(())
}

/// The bookkeeping tail both staging paths share: validation and behavior-skip
/// rows, the staged action row and the final candidate update. The last-recheck
/// payload differs per action and comes in as `recheck`.
#[allow(clippy::too_many_arguments)]
fn commit_stage(
    evidence: &Store,
    candidate: &Candidate,
    plan: &StagePlan,
    action: ActionType,
    skill_id: &str,
    parent_ids: &[String],
    active_dir: &Path,
    outcome: &str,
    failures: &[String],
    warnings: &[String],
    recheck: &Value,
) -> Result<Stage, String> {
    record_validation(
        evidence,
        &plan.authoring_id,
        &candidate.decision_id,
        &candidate.packet_id,
        &plan.validation_id,
        outcome,
        failures,
        warnings,
        &["SKILL.md".to_string()],
    )?;
    record_behavior_skip(
        evidence,
        &plan.authoring_id,
        &plan.validation_id,
        &candidate.decision_id,
        &candidate.packet_id,
        action,
        &plan.now,
    )?;
    record_action(
        evidence,
        &plan.action_id,
        candidate,
        action,
        &plan.authoring_id,
        &plan.validation_id,
        skill_id,
        parent_ids,
        &plan.dir,
        active_dir,
        &plan.now,
    )?;
    evidence
        .connect()
        .map_err(|e| e.to_string())?
        .execute(
            "UPDATE evolution_candidates
                SET updated_at = ?2, blocked_reason = 'staged',
                    last_recheck_result_json = ?3
              WHERE candidate_id = ?1",
            params![candidate.id, &plan.now, recheck.to_string()],
        )
        .map_err(|e| e.to_string())?;
    Ok(Stage::Staged)
}

#[allow(clippy::too_many_arguments)]
fn stage(
    cfg: &Config,
    evidence: &Store,
    candidate: &Candidate,
    target: &Target,
    authored: &Authored,
    outcome: &str,
    failures: &[String],
    warnings: &[String],
) -> Result<Stage, String> {
    let plan = begin_stage(cfg, candidate, outcome)?;
    let staged_sha256 = sha256_hex(&authored.content);
    std::fs::write(plan.dir.join("SKILL.md"), &authored.content)
        .map_err(|e| format!("write staged SKILL.md: {e}"))?;
    write_stage_meta(
        &plan,
        candidate,
        cfg,
        authored,
        &staged_sha256,
        json!({
            "action_type": "FIX",
            "skill_id": target.skill_id,
            "skill_name": target.name,
            "base_path": target.file.display().to_string(),
            "base_sha256": target.base_sha256,
        })
        .as_object()
        .cloned()
        .unwrap_or_default(),
    )?;
    commit_stage(
        evidence,
        candidate,
        &plan,
        ActionType::Fix,
        &target.skill_id,
        &[],
        target.file.parent().unwrap_or(Path::new("")),
        outcome,
        failures,
        warnings,
        &json!({
            "stage": "staged",
            "action_id": plan.action_id,
            "behavior_eval": "skipped: disabled",
            "warnings": warnings,
        }),
    )
}

/// The shape of a create action at staging. `parent` is the DERIVED base whose
/// directory is copied into `files/`; CAPTURED has none.
struct Create {
    action: ActionType,
    skill_id: String,
    name: String,
    description: String,
    generation: i64,
    root: PathBuf,
    parent: Option<Target>,
}

/// Stage a new skill: `files/` holds the whole future directory (parent files
/// plus the authored `SKILL.md`), and `meta.json` names the root and the id so
/// `apply` never has to guess either.
fn stage_create(
    cfg: &Config,
    evidence: &Store,
    candidate: &Candidate,
    create: &Create,
    authored: &Authored,
    outcome: &str,
    warnings: &[String],
) -> Result<Stage, String> {
    let plan = begin_stage(cfg, candidate, outcome)?;
    let files = plan.dir.join("files");
    std::fs::create_dir_all(&files).map_err(|e| format!("create {}: {e}", files.display()))?;
    if let Some(parent) = &create.parent {
        let parent_dir = parent
            .file
            .parent()
            .ok_or_else(|| format!("parent {} has no directory", parent.file.display()))?;
        copy_files(parent_dir, &files, true)?;
    }
    std::fs::write(files.join("SKILL.md"), &authored.content)
        .map_err(|e| format!("write staged SKILL.md: {e}"))?;
    std::fs::write(plan.dir.join("SKILL.md"), &authored.content)
        .map_err(|e| format!("write staged SKILL.md copy: {e}"))?;

    let staged_sha256 = sha256_hex(&authored.content);
    let parent_skill_id = create
        .parent
        .as_ref()
        .map(|parent| parent.skill_id.clone())
        .unwrap_or_default();
    let parents: Vec<String> = [parent_skill_id.clone()]
        .into_iter()
        .filter(|p| !p.is_empty())
        .collect();
    write_stage_meta(
        &plan,
        candidate,
        cfg,
        authored,
        &staged_sha256,
        json!({
            "action_type": create.action.wire(),
            "create": true,
            "skill_id": create.skill_id,
            "skill_name": create.name,
            "description": create.description,
            "generation": create.generation,
            "root": create.root.display().to_string(),
            "parent_skill_id": parent_skill_id,
            "base_sha256": create
                .parent
                .as_ref()
                .map(|parent| parent.base_sha256.clone())
                .unwrap_or_default(),
        })
        .as_object()
        .cloned()
        .unwrap_or_default(),
    )?;
    commit_stage(
        evidence,
        candidate,
        &plan,
        create.action,
        &create.skill_id,
        &parents,
        &create.root.join(&create.skill_id),
        outcome,
        &[],
        warnings,
        &json!({
            "stage": "staged",
            "action_id": plan.action_id,
            "create": true,
            "skill_id": create.skill_id,
            "semantic_review": warnings,
            "behavior_eval": "skipped: disabled",
        }),
    )
}

/// Copy a directory tree. Staging a parent (`skip_skill_md`) drops the active
/// `SKILL.md`, its backups and the id sidecar so the authored file replaces it;
/// copying a stage into place keeps everything.
fn copy_files(from: &Path, to: &Path, skip_skill_md: bool) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("create {}: {e}", to.display()))?;
    let entries = std::fs::read_dir(from).map_err(|e| format!("read {}: {e}", from.display()))?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if skip_skill_md && (name.starts_with("SKILL.md") || name == ".skill_id") {
            continue;
        }
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_files(&entry.path(), &target, skip_skill_md)?;
        } else {
            std::fs::copy(entry.path(), &target)
                .map_err(|e| format!("copy {}: {e}", entry.path().display()))?;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn record_validation(
    evidence: &Store,
    authoring_id: &str,
    decision_id: &str,
    packet_id: &str,
    validation_id: &str,
    outcome: &str,
    failures: &[String],
    warnings: &[String],
    changed: &[String],
) -> Result<(), String> {
    evidence
        .connect()
        .map_err(|e| e.to_string())?
        .execute(
            "INSERT OR REPLACE INTO validation_results
                (validation_id, authoring_id, decision_id, packet_id, outcome,
                 deterministic_failures_json, semantic_warnings_json, changed_files_json,
                 provenance_refs_json, checked_at, checked_by)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, '[]', ?9, 'rustspace_evolution')",
            params![
                validation_id,
                authoring_id,
                decision_id,
                packet_id,
                outcome,
                json!(failures).to_string(),
                json!(warnings).to_string(),
                json!(changed).to_string(),
                stamp_iso()
            ],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// §13.4: the built-in replay worker cannot approve, so behavior eval stays off
/// and its row says so instead of pretending to pass.
fn record_behavior_skip(
    evidence: &Store,
    authoring_id: &str,
    validation_id: &str,
    decision_id: &str,
    packet_id: &str,
    action: ActionType,
    now: &str,
) -> Result<(), String> {
    let outcome = if behavior_eval_enabled() {
        "skipped: no_replay_runner"
    } else {
        "skipped: disabled"
    };
    evidence
        .connect()
        .map_err(|e| e.to_string())?
        .execute(
            "INSERT OR REPLACE INTO behavior_eval_results
                (eval_id, authoring_id, validation_id, decision_id, packet_id,
                 action_type, outcome, failures_json, warnings_json, checked_at, checked_by)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, '[]', ?8, ?9, 'rustspace_evolution')",
            params![
                format!(
                    "beval_{}",
                    &sha256_hex(&format!("{validation_id}:{outcome}"))[..24]
                ),
                authoring_id,
                validation_id,
                decision_id,
                packet_id,
                action.wire(),
                outcome,
                json!([outcome]).to_string(),
                now
            ],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[allow(clippy::too_many_arguments)]
fn record_action(
    evidence: &Store,
    action_id: &str,
    candidate: &Candidate,
    action: ActionType,
    authoring_id: &str,
    validation_id: &str,
    skill_id: &str,
    parents: &[String],
    staging_dir: &Path,
    active_dir: &Path,
    now: &str,
) -> Result<(), String> {
    evidence
        .connect()
        .map_err(|e| e.to_string())?
        .execute(
            "INSERT OR REPLACE INTO evolution_actions
                (action_id, decision_id, trigger_job_id, authoring_id, validation_id,
                 action_type, commit_status, skill_id, parent_skill_ids_json,
                 changed_files_json, evidence_refs_json, staging_dir, active_target_dir,
                 created_at)
             VALUES (?1, ?2, ?9, ?3, ?4, ?5, 'staged', ?6, ?7, '[\"SKILL.md\"]',
                     '[]', ?8, ?10, ?11)",
            params![
                action_id,
                candidate.decision_id,
                authoring_id,
                validation_id,
                action.wire(),
                skill_id,
                json!(parents).to_string(),
                staging_dir.display().to_string(),
                candidate.job_id,
                active_dir.display().to_string(),
                now
            ],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
}

fn fail_candidate(evidence: &Store, candidate_id: &str, reason: &str) {
    let result = evidence
        .connect()
        .map_err(|e| e.to_string())
        .and_then(|conn| {
            conn.execute(
                "UPDATE evolution_candidates
                SET updated_at = ?2, blocked_reason = ?3, last_recheck_result_json = ?4
              WHERE candidate_id = ?1",
                params![
                    candidate_id,
                    stamp_iso(),
                    reason,
                    json!({ "authoring": reason }).to_string()
                ],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
        });
    if let Err(error) = result {
        tracing::warn!("evolution authoring: cannot mark {candidate_id}: {error}");
    }
}

// ---------------------------------------------------------------------------
// Apply (the only writer of an active file)
// ---------------------------------------------------------------------------

struct Action {
    action_id: String,
    action_type: String,
    decision_id: String,
    commit_status: String,
    skill_id: String,
    parents: Vec<String>,
    staging_dir: PathBuf,
    active_dir: PathBuf,
    authoring_id: String,
    validation_id: String,
}

fn action_of(evidence: &Store, action_id: &str) -> Result<Action, String> {
    evidence
        .connect()
        .map_err(|e| e.to_string())?
        .query_row(
            "SELECT action_id, decision_id, commit_status, COALESCE(skill_id, ''),
                    staging_dir, active_target_dir, authoring_id, validation_id,
                    action_type, parent_skill_ids_json
               FROM evolution_actions WHERE action_id = ?1",
            [action_id],
            |r| {
                Ok(Action {
                    action_id: r.get(0)?,
                    decision_id: r.get(1)?,
                    commit_status: r.get(2)?,
                    skill_id: r.get(3)?,
                    staging_dir: PathBuf::from(r.get::<_, String>(4)?),
                    active_dir: PathBuf::from(r.get::<_, String>(5)?),
                    authoring_id: r.get(6)?,
                    validation_id: r.get(7)?,
                    action_type: r.get(8)?,
                    parents: strings(r.get::<_, String>(9)?),
                })
            },
        )
        .optional()
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("no action {action_id}"))
}

/// The staged ids waiting for `--apply`, of every action type.
pub fn staged_actions(evidence: &Store) -> Result<Vec<String>, String> {
    let conn = evidence.connect().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare(
            "SELECT action_id FROM evolution_actions
              WHERE commit_status = 'staged'
              ORDER BY created_at",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(|e| e.to_string())?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|e| e.to_string())
}

/// The actions left `failed` by an earlier apply attempt, oldest first. They
/// are not picked up by `staged_actions`; only an explicit
/// `evolve --apply <id>` retries one.
pub fn failed_actions(evidence: &Store) -> Result<Vec<String>, String> {
    let conn = evidence.connect().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare(
            "SELECT action_id FROM evolution_actions
              WHERE commit_status = 'failed'
              ORDER BY created_at",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(|e| e.to_string())?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|e| e.to_string())
}

/// Apply one staged action. FIX rewrites an active file; DERIVED and CAPTURED
/// create a new directory in `RUSTSPACE_EVOLVED_DIR`. Never runs on its own.
/// A `failed` action is retried: the error that stopped it is kept in
/// `failure_reason` and nothing was left half-written.
pub fn apply(
    cfg: &Config,
    engine: &Store,
    evidence: &Store,
    action_id: &str,
) -> Result<Applied, String> {
    let action = action_of(evidence, action_id)?;
    if !matches!(
        action.commit_status.as_str(),
        "staged" | "failed" | "committing"
    ) {
        return Err(format!(
            "refused: action {} is {}, not staged, failed or committing",
            action.action_id, action.commit_status
        ));
    }
    let staging = canonical(&action.staging_dir)?;
    let root = canonical(&cfg.evolution_root)?;
    if !staging.starts_with(&root) {
        return Err(format!(
            "refused: staging {} is outside {}",
            staging.display(),
            root.display()
        ));
    }
    let meta: Value = serde_json::from_str(
        &std::fs::read_to_string(staging.join("meta.json"))
            .map_err(|e| format!("read meta.json: {e}"))?,
    )
    .map_err(|e| format!("meta.json: {e}"))?;
    let applied = match action.action_type.as_str() {
        "FIX" => {
            apply_rewrite(cfg, engine, evidence, &action, &meta, &staging).map_err(Stop::Record)
        }
        "DERIVED" | "CAPTURED" => apply_create(cfg, engine, evidence, &action, &meta, &staging),
        other => Err(Stop::Record(format!(
            "refused: unknown action_type {other}"
        ))),
    };
    if let Err(stop) = &applied {
        let recorded = match stop {
            Stop::Record(reason) => record_failure(evidence, &action.action_id, reason),
            // A refusal that changed nothing must not erase the cause of the
            // attempt before it: that is the one the operator has to fix.
            Stop::Keep(reason) => keep_failure(evidence, &action.action_id, reason),
        };
        if let Err(write) = recorded {
            tracing::warn!(
                "evolution apply {}: cannot record the failure: {write}",
                action.action_id
            );
        }
    }
    applied.map_err(Stop::into_reason)
}

/// Why a create stopped, and whether the row already holds the reason worth
/// keeping.
enum Stop {
    /// Record this as the reason the action is stuck.
    Record(String),
    /// The row keeps whatever stopped an earlier attempt; this one is only
    /// recorded when the row has nothing yet.
    Keep(String),
}

impl From<String> for Stop {
    fn from(reason: String) -> Self {
        Self::Record(reason)
    }
}

impl From<&str> for Stop {
    fn from(reason: &str) -> Self {
        Self::Record(reason.to_string())
    }
}

impl Stop {
    fn into_reason(self) -> String {
        match self {
            Self::Record(reason) | Self::Keep(reason) => reason,
        }
    }
}

/// A refused or broken apply stays retryable: the reason is on the row, so the
/// operator sees what stopped it without reading the log.
fn record_failure(evidence: &Store, action_id: &str, reason: &str) -> Result<(), String> {
    evidence
        .connect()
        .map_err(|e| e.to_string())?
        .execute(
            "UPDATE evolution_actions
                SET commit_status = 'failed', failure_reason = ?2
              WHERE action_id = ?1",
            params![action_id, reason.chars().take(1000).collect::<String>()],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// The first reason wins, an empty row takes this one.
fn keep_failure(evidence: &Store, action_id: &str, reason: &str) -> Result<(), String> {
    evidence
        .connect()
        .map_err(|e| e.to_string())?
        .execute(
            "UPDATE evolution_actions
                SET commit_status = 'failed',
                    failure_reason = COALESCE(NULLIF(failure_reason, ''), ?2)
              WHERE action_id = ?1",
            params![action_id, reason.chars().take(1000).collect::<String>()],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// FIX: base-sha gate, backup, atomic write, lineage bump.
fn apply_rewrite(
    cfg: &Config,
    engine: &Store,
    evidence: &Store,
    action: &Action,
    meta: &Value,
    staging: &Path,
) -> Result<Applied, String> {
    let staged = std::fs::read_to_string(staging.join("SKILL.md"))
        .map_err(|e| format!("read staged SKILL.md: {e}"))?;
    let staged_sha = sha256_hex(&staged);

    let active_dir = inside_roots(cfg, &action.active_dir)?;
    // A curated root is mounted read-only: say so with the path, before the
    // sha gates send the operator looking for a stale base instead.
    writable_dir(&active_dir)?;
    let active = active_dir.join("SKILL.md");
    let current = std::fs::read_to_string(&active)
        .map_err(|e| format!("read active {}: {e}", active.display()))?;
    let current_sha = sha256_hex(&current);
    let base_sha = meta
        .get("base_sha256")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let staged_base = meta
        .get("staged_sha256")
        .and_then(Value::as_str)
        .unwrap_or("");
    if staged_base != staged_sha {
        return Err("refused: staged SKILL.md changed after staging (sha256 mismatch)".into());
    }
    // A retry that finds its own write already in place finishes the
    // bookkeeping; any other content means the file was edited meanwhile.
    if base_sha != current_sha && current_sha == staged_sha {
        return finish_rewritten(
            engine,
            evidence,
            action,
            meta,
            &active_dir,
            &active,
            &staged_sha,
        )
        .map_err(Stop::into_reason);
    }
    if base_sha.is_empty() || base_sha != current_sha {
        return Err(format!(
            "refused: base sha256 of {} no longer matches the staged base \
             (staged {base_sha}, active {current_sha}); re-author the candidate",
            active.display()
        ));
    }

    let now = stamp_iso();
    let stamp = stamp_utc();
    set_status(evidence, &action.action_id, "committing")?;
    let backup = active.with_file_name(format!("SKILL.md.bak-pre-evolve-{stamp}"));
    if let Err(error) = std::fs::copy(&active, &backup) {
        return Err(format!("backup {}: {error}", backup.display()));
    }
    if let Err(error) = write_atomic(&active, &staged, &stamp) {
        let _ = std::fs::copy(&backup, &active);
        return Err(format!("write {}: {error}", active.display()));
    }

    let summary = summary_of(meta);
    let generation = match bump_lineage(engine, action, meta, &staged_sha, &summary, &now) {
        Ok(generation) => generation,
        Err(error) => {
            let _ = std::fs::copy(&backup, &active);
            return Err(error);
        }
    };
    if let Err(error) = finish(evidence, action, Some(&backup), &now) {
        return Err(format!(
            "{} but bookkeeping failed: {error}",
            active.display()
        ));
    }
    tracing::info!(
        "evolution apply {}: {} generation {} sha {}",
        action.action_id,
        active.display(),
        generation,
        &staged_sha[..16]
    );
    Ok(Applied {
        action_id: action.action_id.clone(),
        skill_id: action.skill_id.clone(),
        active_path: active,
        backup: Some(backup),
        generation,
        sha256: staged_sha,
    })
}

/// A retry whose own write is already in place completes the bookkeeping.
/// Reaching here means the base changed and the file holds the staged bytes.
fn finish_rewritten(
    engine: &Store,
    evidence: &Store,
    action: &Action,
    meta: &Value,
    active_dir: &Path,
    active: &Path,
    staged_sha: &str,
) -> Result<Applied, Stop> {
    let now = stamp_iso();
    // `bump_lineage` increments a generation, so it runs once per action.
    let generation = if lineage_committed(engine, &action.action_id, &action.skill_id) {
        parent_generation(engine, &action.skill_id)
    } else {
        bump_lineage(engine, action, meta, staged_sha, &summary_of(meta), &now)?
    };
    let backup = latest_backup(active_dir);
    if let Err(error) = finish(evidence, action, backup.as_deref(), &now) {
        return Err(format!("{} but bookkeeping failed: {error}", active.display()).into());
    }
    tracing::info!(
        "evolution apply {}: {} generation {} sha {}",
        action.action_id,
        active.display(),
        generation,
        &staged_sha[..16]
    );
    Ok(Applied {
        action_id: action.action_id.clone(),
        skill_id: action.skill_id.clone(),
        active_path: active.to_path_buf(),
        backup,
        generation,
        sha256: staged_sha.to_string(),
    })
}

/// The newest pre-evolve backup beside the active file, when one survived.
fn latest_backup(dir: &Path) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name().is_some_and(|name| {
                name.to_string_lossy()
                    .starts_with("SKILL.md.bak-pre-evolve-")
            })
        })
        .max()
}

/// True when this action already bumped the record; a retry must not bump it
/// a second time.
fn lineage_committed(engine: &Store, action_id: &str, skill_id: &str) -> bool {
    engine
        .connect()
        .ok()
        .and_then(|conn| {
            conn.query_row(
                "SELECT count(*) FROM skill_records
                  WHERE skill_id = ?1 AND lineage_evolution_action_id = ?2",
                params![skill_id, action_id],
                |r| r.get::<_, i64>(0),
            )
            .ok()
        })
        .is_some_and(|count| count > 0)
}

/// DERIVED / CAPTURED: build the new directory beside its final name and
/// rename it into place, so a reader sees either nothing or the whole skill.
/// A target this action already wrote is finished, not refused: the write and
/// the record happen before `finish`, so a bookkeeping failure leaves both
/// behind and a retry has to complete them.
fn apply_create(
    cfg: &Config,
    engine: &Store,
    evidence: &Store,
    action: &Action,
    meta: &Value,
    staging: &Path,
) -> Result<Applied, Stop> {
    if meta.get("action_type").and_then(Value::as_str) != Some(action.action_type.as_str()) {
        return Err("refused: meta.json and the action row disagree on action_type".into());
    }
    if meta.get("create").and_then(Value::as_bool) != Some(true) {
        return Err("refused: staged action is not a create".into());
    }
    if action.action_type == "CAPTURED" {
        capture_approved(evidence, &action.authoring_id)?;
    }
    if let Some(declared) = meta.get("root").and_then(Value::as_str) {
        // `meta.root` is provenance: a create always lands in the evolved tree.
        tracing::debug!(
            "evolution apply {}: staged root {declared} ignored, writing to {}",
            action.action_id,
            cfg.evolved_dir.display()
        );
    }
    let files = staging.join("files");
    let staged = std::fs::read_to_string(files.join("SKILL.md"))
        .map_err(|e| format!("read staged SKILL.md: {e}"))?;
    let staged_sha = sha256_hex(&staged);
    if meta.get("staged_sha256").and_then(Value::as_str) != Some(staged_sha.as_str()) {
        return Err("refused: staged SKILL.md changed after staging (sha256 mismatch)".into());
    }

    let root = cfg.evolved_dir.clone();
    std::fs::create_dir_all(&root)
        .map_err(|e| format!("create evolved dir {}: {e}", root.display()))?;
    let target = root.join(&action.skill_id);
    let now = stamp_iso();
    if target.exists() {
        if !written_by(&target, &action.skill_id, &staged_sha) {
            return Err(Stop::Keep(format!(
                "refused: target {} already exists with other content; a create never overwrites",
                target.display()
            )));
        }
        // Our own earlier attempt: the directory is the staged one, so only the
        // bookkeeping is missing.
        let generation = if record_exists(engine, &action.skill_id)? {
            parent_generation(engine, &action.skill_id)
        } else {
            let summary = summary_of(meta);
            create_record(engine, action, meta, &target, &staged_sha, &summary, &now)?
        };
        return finish_created(evidence, action, &target, generation, &staged_sha, &now);
    }
    if record_exists(engine, &action.skill_id)? {
        return Err(format!(
            "refused: skill id {} is already in skill_records",
            action.skill_id
        )
        .into());
    }

    let stamp = stamp_utc();
    set_status(evidence, &action.action_id, "committing")?;
    remove_orphans(&root, &action.skill_id);
    let temp = root.join(format!(".ss-evolve-{}-{stamp}", action.skill_id));
    if let Err(error) = copy_files(&files, &temp, false) {
        let _ = std::fs::remove_dir_all(&temp);
        return Err(error.into());
    }
    if let Err(error) = std::fs::write(temp.join(".skill_id"), format!("{}\n", action.skill_id)) {
        let _ = std::fs::remove_dir_all(&temp);
        return Err(format!("write .skill_id: {error}").into());
    }
    if let Err(error) = std::fs::rename(&temp, &target) {
        let _ = std::fs::remove_dir_all(&temp);
        return Err(format!(
            "refused: rename {} -> {}: {error}",
            temp.display(),
            target.display()
        )
        .into());
    }

    let summary = summary_of(meta);
    let generation = match create_record(engine, action, meta, &target, &staged_sha, &summary, &now)
    {
        Ok(generation) => generation,
        Err(error) => {
            let _ = std::fs::remove_dir_all(&target);
            return Err(error.into());
        }
    };
    finish_created(evidence, action, &target, generation, &staged_sha, &now)
}

/// The bookkeeping tail every create ends with, including the retry that finds
/// its directory already written.
fn finish_created(
    evidence: &Store,
    action: &Action,
    target: &Path,
    generation: i64,
    staged_sha: &str,
    now: &str,
) -> Result<Applied, Stop> {
    if let Err(error) = finish(evidence, action, None, now) {
        return Err(format!(
            "created {} but bookkeeping failed: {error}",
            target.display()
        )
        .into());
    }
    tracing::info!(
        "evolution apply {}: created {} generation {} sha {}",
        action.action_id,
        target.display(),
        generation,
        &staged_sha[..16]
    );
    Ok(Applied {
        action_id: action.action_id.clone(),
        skill_id: action.skill_id.clone(),
        active_path: target.join("SKILL.md"),
        backup: None,
        generation,
        sha256: staged_sha.to_string(),
    })
}

/// True when the directory holds exactly what this action staged: the same
/// skill-id sidecar and the same `SKILL.md` bytes.
fn written_by(target: &Path, skill_id: &str, staged_sha: &str) -> bool {
    let Ok(body) = std::fs::read_to_string(target.join("SKILL.md")) else {
        return false;
    };
    let id = std::fs::read_to_string(target.join(".skill_id")).unwrap_or_default();
    id.trim() == skill_id && sha256_hex(&body) == staged_sha
}

/// An attempt that died between copying and renaming leaves its hidden work
/// directory behind. It is ours by name, so the next try clears it.
fn remove_orphans(root: &Path, skill_id: &str) {
    let prefix = format!(".ss-evolve-{skill_id}-");
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with(&prefix) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// The semantic reviewer's verdict, re-read at apply: a CAPTURED skill without
/// an explicit approval never lands, even from a staged row.
fn capture_approved(evidence: &Store, authoring_id: &str) -> Result<(), String> {
    let row: Option<(String, String)> = evidence
        .connect()
        .map_err(|e| e.to_string())?
        .query_row(
            "SELECT outcome, semantic_warnings_json FROM validation_results
              WHERE authoring_id = ?1 ORDER BY checked_at DESC LIMIT 1",
            [authoring_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    let Some((outcome, raw)) = row else {
        return Err("refused: CAPTURED skill has no semantic review record".into());
    };
    let approved = strings(raw)
        .iter()
        .any(|warning| warning == "capture:semantic:approve");
    if outcome != "approve" || !approved {
        return Err(format!(
            "refused: CAPTURED skill needs an approving semantic review (recorded: {outcome})"
        ));
    }
    Ok(())
}

fn record_exists(engine: &Store, skill_id: &str) -> Result<bool, String> {
    engine
        .connect()
        .map_err(|e| e.to_string())?
        .query_row(
            "SELECT count(*) FROM skill_records WHERE skill_id = ?1",
            [skill_id],
            |r| r.get::<_, i64>(0),
        )
        .map(|n| n > 0)
        .map_err(|e| e.to_string())
}

/// The first task id recorded on the packet, if any.
fn first_task_id(meta: &Value) -> String {
    meta.get("source_task_ids")
        .and_then(Value::as_array)
        .and_then(|ids| ids.first())
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

/// `created_by` for lineage writes: the model that authored the change.
fn created_by(meta: &Value) -> String {
    meta.get("model")
        .and_then(Value::as_str)
        .unwrap_or("rustspace_evolution")
        .to_string()
}

/// The one `applied` skill event both apply paths record; `metadata` is the
/// action-specific provenance.
fn insert_applied_event(
    tx: &Transaction<'_>,
    action: &Action,
    name: &str,
    task: &str,
    metadata: Value,
    now: &str,
) -> Result<(), String> {
    tx.execute(
        "INSERT INTO skill_events
            (skill_id, skill_name, event_type, source, task_id, metadata, created_at)
         VALUES (?1, ?2, 'applied', 'evolution_commit', ?3, ?4, ?5)",
        params![action.skill_id, name, task, metadata.to_string(), now],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Insert the new skill record, its parent links and its first event.
fn create_record(
    engine: &Store,
    action: &Action,
    meta: &Value,
    target: &Path,
    staged_sha: &str,
    summary: &str,
    now: &str,
) -> Result<i64, String> {
    let conn = engine.connect().map_err(|e| e.to_string())?;
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let text = |key: &str| {
        meta.get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    let name = text("skill_name");
    let description = text("description");
    let generation = meta.get("generation").and_then(Value::as_i64).unwrap_or(0);
    let task = first_task_id(meta);
    let created_by = created_by(meta);
    let path = target.join("SKILL.md").display().to_string();
    tx.execute(
        "INSERT INTO skill_records
            (skill_id, name, description, path, is_active, enabled, trust_state,
             category, visibility, creator_id, lineage_origin, lineage_revision_id,
             lineage_generation, lineage_parent_revision_ids_json,
             lineage_source_task_id, lineage_change_summary, lineage_content_hash,
             lineage_evolution_action_id, lineage_provenance_refs_json,
             lineage_revision_metadata_json, lineage_created_at, lineage_created_by,
             first_seen, last_updated)
         VALUES (?1, ?2, ?3, ?4, 1, 1, 'provisional', 'workflow', 'private', '',
                 ?5, '', ?6, ?7, ?8, ?9, ?10, ?11, '[]', ?12, ?13, ?14, ?13, ?13)",
        params![
            action.skill_id,
            name,
            description,
            path,
            action.action_type,
            generation,
            json!(action.parents).to_string(),
            task,
            summary,
            staged_sha,
            action.action_id,
            json!({
                "action_type": action.action_type,
                "parents": action.parents,
                "authoring_id": action.authoring_id,
            })
            .to_string(),
            now,
            created_by
        ],
    )
    .map_err(|e| e.to_string())?;
    for parent in &action.parents {
        tx.execute(
            "INSERT OR IGNORE INTO skill_lineage_parents (skill_id, parent_skill_id)
             VALUES (?1, ?2)",
            params![action.skill_id, parent],
        )
        .map_err(|e| e.to_string())?;
    }
    insert_applied_event(
        &tx,
        action,
        &name,
        &task,
        json!({
            "action_id": action.action_id,
            "action_type": action.action_type,
            "parents": action.parents,
            "authoring_id": action.authoring_id,
            "validation_id": action.validation_id,
            "change_summary": summary,
            "sha256": staged_sha,
        }),
        now,
    )?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(generation)
}

fn summary_of(meta: &Value) -> String {
    meta.get("change_summary")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

/// Close the books: `committed` action row and a promoted candidate.
fn finish(
    evidence: &Store,
    action: &Action,
    backup: Option<&Path>,
    now: &str,
) -> Result<(), String> {
    let conn = evidence.connect().map_err(|e| e.to_string())?;
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    tx.execute(
        "UPDATE evolution_actions
            SET commit_status = 'committed', committed_at = ?2, backup_dir = ?3,
                changed_files_json = '[\"SKILL.md\"]', failure_reason = NULL
          WHERE action_id = ?1",
        params![
            action.action_id,
            now,
            backup.map(|path| path.display().to_string())
        ],
    )
    .map_err(|e| e.to_string())?;
    tx.execute(
        "UPDATE evolution_candidates
            SET status = 'promoted', promoted_action_id = ?2, updated_at = ?3,
                blocked_reason = NULL
          WHERE decision_id = ?1",
        params![action.decision_id, action.action_id, now],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())
}

fn bump_lineage(
    engine: &Store,
    action: &Action,
    meta: &Value,
    staged_sha: &str,
    summary: &str,
    now: &str,
) -> Result<i64, String> {
    let conn = engine.connect().map_err(|e| e.to_string())?;
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let task = first_task_id(meta);
    let decision = meta
        .get("decision_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let created_by = meta
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("rustspace_evolution")
        .to_string();
    tx.execute(
        "UPDATE skill_records
            SET lineage_origin = 'FIXED',
                lineage_generation = lineage_generation + 1,
                lineage_source_task_id = ?2,
                lineage_change_summary = ?3,
                lineage_content_hash = ?4,
                lineage_evolution_action_id = ?5,
                lineage_created_at = ?6,
                lineage_created_by = ?7,
                last_updated = ?6
          WHERE skill_id = ?1",
        params![
            action.skill_id,
            task,
            summary,
            staged_sha,
            action.action_id,
            now,
            created_by
        ],
    )
    .map_err(|e| e.to_string())?;
    let generation: i64 = tx
        .query_row(
            "SELECT lineage_generation FROM skill_records WHERE skill_id = ?1",
            [&action.skill_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    let name: String = tx
        .query_row(
            "SELECT name FROM skill_records WHERE skill_id = ?1",
            [&action.skill_id],
            |r| r.get(0),
        )
        .unwrap_or_else(|_| action.skill_id.clone());
    insert_applied_event(
        &tx,
        action,
        &name,
        &task,
        json!({
            "action_id": action.action_id,
            "decision_id": decision,
            "authoring_id": action.authoring_id,
            "validation_id": action.validation_id,
            "change_summary": summary,
            "sha256": staged_sha,
        }),
        now,
    )?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(generation)
}

fn set_status(evidence: &Store, action_id: &str, status: &str) -> Result<(), String> {
    evidence
        .connect()
        .map_err(|e| e.to_string())?
        .execute(
            "UPDATE evolution_actions SET commit_status = ?2 WHERE action_id = ?1",
            params![action_id, status],
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// A read-only mount keeps the directory mode at 0755, so the mode says nothing
/// and the only honest test is a write. The probe file is removed again.
fn writable_dir(dir: &Path) -> Result<(), String> {
    let probe = dir.join(format!(".ss-evolve-probe-{}", stamp_utc()));
    match std::fs::write(&probe, b"") {
        Ok(()) => {
            let _ = std::fs::remove_file(&probe);
            Ok(())
        }
        Err(error) => Err(format!(
            "refused: {} is read-only ({error}); curated skill roots stay read-only, \
             so a FIX cannot rewrite the skill in place",
            dir.display()
        )),
    }
}

fn canonical(path: &Path) -> Result<PathBuf, String> {
    path.canonicalize()
        .map_err(|e| format!("unknown path {}: {e}", path.display()))
}

// ---------------------------------------------------------------------------
// The vendored FIX prompt (§18)
// ---------------------------------------------------------------------------

const SYSTEM: &str = "You are a skill editor. You edit exactly one SKILL.md, output \
the complete file (no code fence, no commentary), and append one finalization JSON \
block. You have no tools.";

const OVERLAY_GUIDE: &str = r#"## Optional Runtime Overlay Suggestions

Do not put high-risk runtime fields directly in the SKILL.md frontmatter. If this
skill needs runtime behaviour that a human must review, put it in the finalization
block as ``runtime_overlay``:

{
  "fields": {
    "when_to_use": "Use when ...",
    "allowed-tools": ["bash"],
    "shell": "bash"
  },
  "rationale": {"allowed-tools": "The workflow only needs bash access."}
}

Rules: use ``"runtime_overlay": null`` when nothing is needed; canonical fields are
``when_to_use``, ``description``, ``argument-hint``, ``arguments``, ``version``,
``paths``, ``user-invocable``, ``disable-model-invocation``, ``allowed-tools``,
``model``, ``effort``, ``context`` (only "fork"), ``agent``, ``shell`` (only "bash"
or "powershell"), ``hooks``. High-risk fields (allowed-tools, hooks, shell, model,
effort, context, agent, user-invocable, disable-model-invocation) are only pending
suggestions and need explicit approval. Never include secrets, credentials or
machine-specific absolute paths."#;

const FINALIZATION_GUIDE: &str = r#"## Structured Finalization

When the edit is ready, the final response must end with exactly one finalization
block. It is the only signal that the work is done.

For a successful edit, output the complete file first, then append:

*** Begin Evolution Finalization
{
  "status": "complete",
  "change_summary": "One sentence describing the edit.",
  "intent_spec": {
    "capability": "The reusable capability this skill gives the agent.",
    "trigger_contexts": ["Concrete task wording where this skill should trigger."],
    "non_trigger_contexts": ["Near-miss wording where it should not trigger."],
    "expected_artifacts": ["Files, outputs or decisions expected."],
    "success_criteria": ["Observable criteria that show the skill helped."],
    "tool_dependencies": ["Only tools materially required by the workflow."],
    "resource_plan": {"scripts": "none", "references": "none", "assets": "none"}{contract_fields}
  },
  "eval_plan": {
    "positive_trigger_queries": ["A realistic query that should select this skill."],
    "negative_trigger_queries": ["A realistic near-miss that should not."],
    "replay_tasks": [{"prompt": "A realistic task prompt.", "judge_policy": "manual",
                      "expected_outcome": "What should improve."}],
    "deterministic_assertions": [{"type": "manual", "target": "What to check",
                                  "expected": true, "description": "Why it proves the fix."}],
    "judge_policy": "manual",
    "success_criteria": ["The observed failure should disappear."],
    "baseline": "active"
  },
  "runtime_overlay": null
}
*** End Evolution Finalization

For failure, output only:

*** Begin Evolution Finalization
{"status": "failed", "reason": "Brief explanation."}
*** End Evolution Finalization

Rules:
- The finalization block is the last content in the response; nothing follows it.
- The file before the block must be the complete, directly applicable SKILL.md.
- ``intent_spec`` and ``eval_plan`` are required: they are the behavior contract.
- A DERIVED edit must add ``parent_difference`` (one sentence) to ``intent_spec``.
  A CAPTURED edit must add ``observed_pattern`` and ``generalization_boundary``
  (one sentence each). Missing them fails validation.
- Include at least one positive and one near-miss negative trigger query, and at
  least one replay task. Keep eval prompts realistic: no hidden expected answers.
- On failure, output no file content."#;

/// The `intent_spec` statements §13.1 requires per action type, with the hint
/// the prompt example shows. The validation token for each is
/// `missing_{field}`, so the example and the validator read one list and cannot
/// drift apart.
fn required_statements(action: ActionType) -> &'static [(&'static str, &'static str)] {
    match action {
        ActionType::Derived => &[(
            "parent_difference",
            "what this variant does that the parent does not.",
        )],
        ActionType::Captured => &[
            ("observed_pattern", "what the successful run demonstrated."),
            (
                "generalization_boundary",
                "what this skill explicitly does not cover.",
            ),
        ],
        ActionType::Fix => &[],
    }
}

/// `FINALIZATION_GUIDE` with this action's required `intent_spec` statements in
/// the JSON example, as `, "field": "<what to write>"` lines.
fn finalization_guide(action: ActionType) -> String {
    let fields = required_statements(action)
        .iter()
        .map(|(key, hint)| format!(",\n    \"{key}\": \"One sentence: {hint}\""))
        .collect::<String>();
    FINALIZATION_GUIDE.replace("{contract_fields}", &fields)
}

/// The engine's FIX authoring prompt (`_EVOLUTION_FIX_TEMPLATE`, §18), kept in
/// its markdown and JSON shape. Two things changed, both recorded in the module
/// docs: the patch format is gone (a full file is what a single turn can apply
/// here) and no sentence invites tool use.
fn fix_prompt(base: &str, direction: &str, failure_context: &str) -> String {
    FIX_TEMPLATE
        .replace("{current_content}", base)
        .replace("{direction}", direction)
        .replace("{failure_context}", failure_context)
        .replace("{runtime_overlay_guide}", OVERLAY_GUIDE)
        .replace("{finalization_guide}", &finalization_guide(ActionType::Fix))
}

const FIX_TEMPLATE: &str = r#"You are a skill editor. Your job is to **fix** an existing skill that has
been identified as broken, outdated, or incomplete.

A skill is a directory containing ``SKILL.md`` (the main instruction file) and
optionally auxiliary files (scripts, configs, examples, etc.). This edit changes
SKILL.md only.

## Current Skill Content

{current_content}

## What needs fixing

{direction}

## Execution failure context

These are recent task executions where this skill was involved:

{failure_context}

## Instructions

1. Analyze the failure context and identify the root cause in the skill's
   instructions (wrong parameters, outdated API, missing error handling, etc.).
2. Fix the instructions to address the identified issues.
3. Preserve the overall structure and YAML frontmatter format (``---`` fences).
4. Keep ``name`` and ``description`` in frontmatter; update ``description`` only
   if the skill's purpose has changed. ``name`` must not change.
5. Be surgical — fix what's broken without unnecessary rewrites.

## Output format

Output the **complete** SKILL.md: it starts with the ``---`` frontmatter line and
contains every section the fix does not touch. Do not wrap it in markdown code
fences and do not summarise it. Then append the structured finalization block
described below.

{runtime_overlay_guide}

{finalization_guide}
"#;

/// The engine's DERIVED prompt (`_EVOLUTION_DERIVED_TEMPLATE`, §18): a variant
/// skill built from the parent, with its own identity.
fn derived_prompt(parent: &Target, direction: &str, failure_context: &str) -> String {
    DERIVED_TEMPLATE
        .replace("{current_content}", &parent.base)
        .replace("{parent_name}", &parent.name)
        .replace("{parent_skill_id}", &parent.skill_id)
        .replace("{direction}", direction)
        .replace("{failure_context}", failure_context)
        .replace("{runtime_overlay_guide}", OVERLAY_GUIDE)
        .replace(
            "{finalization_guide}",
            &finalization_guide(ActionType::Derived),
        )
}

/// The engine's CAPTURED prompt (`_EVOLUTION_CAPTURED_TEMPLATE`, §18): a
/// brand-new skill from one validated task.
fn captured_prompt(contract: &Value, direction: &str, failure_context: &str) -> String {
    CAPTURED_TEMPLATE
        .replace("{capture_contract}", &contract.to_string())
        .replace("{direction}", direction)
        .replace("{failure_context}", failure_context)
        .replace("{runtime_overlay_guide}", OVERLAY_GUIDE)
        .replace(
            "{finalization_guide}",
            &finalization_guide(ActionType::Captured),
        )
}

const DERIVED_TEMPLATE: &str = r#"You are a skill editor. Your job is to **derive** a new skill from an
existing one: same proven approach, different scope, a new identity.

## Parent skill (`{parent_name}`, `{parent_skill_id}`)

{current_content}

## What to derive

{direction}

## Execution context

{failure_context}

## Instructions

1. Write a **new** skill, not an edited copy. Pick a new `name` (kebab-case,
   specific, not the parent's name) and a `description` that states when the new
   skill applies and when it does not.
2. Keep everything from the parent that the new scope still needs: exact
   commands, flags, file layout, failure handling. Drop what does not apply.
3. The body must be a reusable procedure. No transcript, no run ids, no
   credentials, no machine-specific absolute paths.
4. Frontmatter: `---` fences, `name`, `description`, and the same auxiliary keys
   the parent used when they still apply.
5. Do not invent capabilities the parent's evidence does not show.

## Output format

Output the complete new SKILL.md (starts with `---`), no code fence, no
commentary, then the finalization block below. In that block `intent_spec` must
contain `parent_difference`: the one sentence that says what this variant does
that the parent does not.

{runtime_overlay_guide}

{finalization_guide}
"#;

const CAPTURED_TEMPLATE: &str = r#"You are a skill author. Your job is to **capture** one successful task as a
reusable skill, using only what the validated evidence supports.

## Capture contract

{capture_contract}

## What to capture

{direction}

## Execution context

{failure_context}

## Instructions

1. Write a new SKILL.md for the capability in the contract. `name` is new,
   kebab-case, specific enough to route; `description` says when to use it and
   when not to.
2. State only the validated postcondition. Do not widen the capability to other
   providers, modes, periods or fields, and repeat the contract's
   `limitations` in the body where they matter.
3. The body is a reusable procedure: ordered steps, exact commands, checks and
   expected outputs. No transcript, no run ids, no credentials, no
   machine-specific absolute paths, no advice on bypassing permissions or
   access controls.
4. Frontmatter: `---` fences, `name`, `description`.
5. If the contract does not support a usable procedure, decline with a
   `status: failed` finalization block instead of inventing one.

## Output format

Output the complete new SKILL.md (starts with `---`), no code fence, no
commentary, then the finalization block below. In that block `intent_spec` must
contain `observed_pattern` (what the successful run demonstrated) and
`generalization_boundary` (what this skill explicitly does not cover).

{runtime_overlay_guide}

{finalization_guide}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    /// The prompt's example must satisfy the validator it is written for: a
    /// model that copies it verbatim cannot fail a `missing_*` contract gate.
    /// Reads the same `required_statements` list the validator does.
    #[test]
    fn the_finalization_example_satisfies_the_contract_validator() {
        for action in [ActionType::Fix, ActionType::Derived, ActionType::Captured] {
            let guide = finalization_guide(action);
            let start = guide.find(BEGIN).expect("no begin marker") + BEGIN.len();
            let end = start + guide[start..].find(END).expect("no end marker");
            let block: Value =
                serde_json::from_str(guide[start..end].trim()).expect("example is not JSON");
            let mut failures = Vec::new();
            contract_group(
                action,
                &block["intent_spec"],
                &block["eval_plan"],
                &mut |failure| failures.push(failure),
            );
            assert!(failures.is_empty(), "{action:?}: {failures:?}\n{guide}");
        }
    }
}
