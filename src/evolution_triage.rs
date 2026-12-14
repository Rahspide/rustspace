//! Triage: one analyzer suggestion becomes a decision, an admission and a
//! durable candidate row (spec §10). Nothing here touches a skill directory.

use crate::evolution::{ActionType, Analysis, Suggestion, VOLATILE_TAGS, strings};
use crate::store::{Store, mint_id, sha256_hex, skill_base, stamp_iso};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

/// What one suggestion produced: no candidate, a new one, or a merge into a
/// pending one with the same `merge_key`.
pub(crate) enum Outcome {
    Rejected,
    Candidate,
    Merged,
}

/// The run context one suggestion is triaged in: the packet's refs, the
/// engine's known skill ids, and the job/checkpoint identity.
pub(crate) struct Job<'a> {
    pub ref_ids: &'a [&'a str],
    pub known: &'a [String],
    pub packet_id: &'a str,
    pub job_id: &'a str,
    pub session: &'a str,
    pub now: &'a str,
}

pub(crate) fn triage(
    tx: &Connection,
    analysis: &Analysis,
    suggestion: &Suggestion,
    job: &Job<'_>,
) -> Result<Outcome, String> {
    let (ref_ids, known) = (job.ref_ids, job.known);
    let (packet_id, job_id) = (job.packet_id, job.job_id);
    let (session, now) = (job.session, job.now);
    let action = suggestion.action;
    let targets = suggestion.targets.clone();
    let refs = classify(tx, ref_ids, &targets);
    let found = Match {
        files: &refs.files,
        lifecycle: &refs.lifecycle,
        friction: &refs.friction,
    };
    let proposal = propose(action, &targets, &found, tx, suggestion, ref_ids);

    let mut hard = base_failures(
        &proposal.claims,
        ref_ids,
        proposal.policy,
        &proposal.risks,
        proposal.park.is_some(),
    );
    hard.extend(action_gates(action, suggestion, known, &found));
    hard = unique(hard);
    let outcome = outcome_for(action, &hard);
    // A CAPTURED proposal whose contract is complete but cites no source
    // evidence is parked, not rejected: `--admit --source-validated` is the
    // operator's attestation that admits it as `reviewed_by='manual'`.
    let park = proposal.park.filter(|_| hard.is_empty());
    if let Some(reason) = park {
        // The admission row carries the reasons it is parked: the contract's
        // reference failures plus the park token, so `--admit` can explain it.
        hard = unique([proposal.risks.clone(), vec![reason.to_string()]].concat());
    }
    let warnings = warnings_for(action, outcome);
    let checked = unique(
        proposal
            .claims
            .iter()
            .flat_map(|(_, refs, _)| refs.clone())
            .collect(),
    );
    // §11: only a CAPTURED candidate whose capture contract produced no hard
    // failure carries `source_validation_passed`; authoring refuses the rest.
    let source_validated = action == ActionType::Captured && park.is_none() && hard.is_empty();

    let summary = summary_of(analysis, suggestion);
    let decision_id = decision_id(job_id, analysis, suggestion, action);
    let admission_id = admission_id(
        &decision_id,
        packet_id,
        outcome,
        &hard,
        &warnings,
        &checked,
        source_validated,
    );
    record(
        tx,
        &Triage {
            analysis,
            job_id,
            packet_id,
            action,
            targets: &targets,
            summary: &summary,
            divergence: &suggestion.divergence,
            category_path: &suggestion.local_category_path,
            proposal: &proposal,
            decision_id: &decision_id,
            admission_id: &admission_id,
            outcome,
            hard: &hard,
            warnings: &warnings,
            checked: &checked,
            source_validated,
            park,
            now,
        },
    )?;
    if outcome == "reject" {
        return Ok(Outcome::Rejected);
    }
    store_candidate(
        tx,
        &Triage {
            analysis,
            job_id,
            packet_id,
            action,
            targets: &targets,
            summary: &summary,
            divergence: &suggestion.divergence,
            category_path: &suggestion.local_category_path,
            proposal: &proposal,
            decision_id: &decision_id,
            admission_id: &admission_id,
            outcome,
            hard: &hard,
            warnings: &warnings,
            checked: &checked,
            source_validated,
            park,
            now,
        },
        ref_ids,
        session,
    )
}

/// Everything one triage pass learned, so the two writers take one argument.
struct Triage<'a> {
    analysis: &'a Analysis,
    job_id: &'a str,
    packet_id: &'a str,
    action: ActionType,
    targets: &'a [String],
    summary: &'a str,
    divergence: &'a str,
    category_path: &'a str,
    proposal: &'a Proposal,
    decision_id: &'a str,
    admission_id: &'a str,
    outcome: &'a str,
    hard: &'a [String],
    warnings: &'a [String],
    checked: &'a [String],
    source_validated: bool,
    park: Option<&'static str>,
    now: &'a str,
}

fn summary_of(analysis: &Analysis, suggestion: &Suggestion) -> String {
    if suggestion.direction.is_empty() {
        analysis.note.clone()
    } else {
        suggestion.direction.clone()
    }
}

/// §10 base gates: claims must exist, and every cited ref must be in the
/// packet. A `reject` policy from the adapter is a hard failure too.
fn base_failures(
    claims: &[(String, Vec<String>, String)],
    ref_ids: &[&str],
    policy: &str,
    risks: &[String],
    parked: bool,
) -> Vec<String> {
    let mut hard = Vec::new();
    // A parked CAPTURED proposal has no claims *because* its evidence is what
    // the operator attests; that is not a §10 failure, it is the park.
    if claims.is_empty() && !parked {
        hard.push("no_evidence_claims".to_string());
    }
    for (index, (_, refs, _)) in claims.iter().enumerate() {
        let missing: Vec<&String> = refs
            .iter()
            .filter(|r| !ref_ids.contains(&r.as_str()))
            .collect();
        hard.extend(
            [!missing.is_empty()]
                .into_iter()
                .filter(|hit| *hit)
                .flat_map(|_| {
                    [
                        format!("claim_{index}_missing_refs"),
                        "missing_refs".to_string(),
                    ]
                })
                .chain(missing.iter().map(|r| format!("missing_ref:{r}"))),
        );
    }
    if policy == "reject" {
        hard.push("decision_policy_reject".to_string());
        hard.extend(risks.iter().cloned());
    }
    hard
}

fn outcome_for(action: ActionType, hard: &[String]) -> &'static str {
    if !hard.is_empty() {
        return "reject";
    }
    if action == ActionType::Fix {
        return "direct";
    }
    // §10: DERIVED and CAPTURED land on `candidate` while provisional
    // evolution is disabled, which is this deployment's state.
    "candidate"
}

fn warnings_for(action: ActionType, outcome: &str) -> Vec<String> {
    // §10: DERIVED and CAPTURED wait as candidates while provisional evolution
    // is disabled; FIX reaches `direct` or is rejected.
    let holds = action != ActionType::Fix && outcome != "reject";
    vec!["provisional_evolution_disabled".to_string()]
        .into_iter()
        .filter(|_| holds)
        .collect()
}

fn unique(items: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in items {
        if !out.contains(&item) {
            out.push(item);
        }
    }
    out
}

fn decision_id(
    job_id: &str,
    analysis: &Analysis,
    suggestion: &Suggestion,
    action: ActionType,
) -> String {
    let payload = json!({
        "trigger_job_id": job_id,
        "task_id": analysis.task_id,
        "action": action.wire(),
        "targets": suggestion.targets,
        "local_category_path": suggestion.local_category_path,
        "direction": suggestion.direction,
        "proposal_contract": suggestion.contract.clone().unwrap_or(json!({})),
    });
    format!("dec_{}", &sha256_hex(&payload.to_string())[..24])
}

fn admission_id(
    decision_id: &str,
    packet_id: &str,
    outcome: &str,
    hard: &[String],
    warnings: &[String],
    refs: &[String],
    source_validated: bool,
) -> String {
    let payload = json!({
        "decision_id": decision_id,
        "packet_id": packet_id,
        "outcome": outcome,
        "hard_failures": hard,
        "warnings": warnings,
        "refs": refs,
        "source_validation_passed": source_validated,
    });
    format!("adm_{}", &sha256_hex(&payload.to_string())[..16])
}

fn record(tx: &Connection, t: &Triage<'_>) -> Result<(), String> {
    let reasons: Vec<&str> = t.proposal.reasons.clone();
    tx.execute(
        "INSERT OR IGNORE INTO decision_rationales
            (decision_id, trigger_job_id, packet_id, proposed_action, candidate_policy,
             target_skill_ids_json, reason_summary, reason_tags_json, confidence,
             risks_json, source_analysis_id, noop_reason, analyzed_by,
             proposal_contract_json, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, NULL,
                 'rustspace_evolution', ?12, ?13)",
        params![
            t.decision_id,
            t.job_id,
            t.packet_id,
            t.action.wire(),
            t.proposal.policy,
            json!(t.targets).to_string(),
            t.summary.chars().take(1000).collect::<String>(),
            json!(reasons).to_string(),
            t.proposal.confidence,
            json!(t.proposal.risks).to_string(),
            t.analysis.id.to_string(),
            t.analysis
                .suggestions
                .first()
                .and_then(|s| s.contract.clone())
                .unwrap_or(json!({}))
                .to_string(),
            t.now
        ],
    )
    .map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT OR IGNORE INTO admission_results
            (admission_id, decision_id, packet_id, outcome, hard_failures_json,
             warnings_json, required_refs_checked_json, source_validation_passed,
             reviewed_by, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'rule', ?9)",
        params![
            t.admission_id,
            t.decision_id,
            t.packet_id,
            t.outcome,
            json!(t.hard).to_string(),
            json!(t.warnings).to_string(),
            json!(t.checked).to_string(),
            i64::from(t.source_validated),
            t.now
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// What one suggestion claims, before the §10 gates run.
struct Proposal {
    claims: Vec<(String, Vec<String>, String)>,
    policy: &'static str,
    confidence: f64,
    reasons: Vec<&'static str>,
    risks: Vec<String>,
    /// `Some(blocked_reason)` parks the candidate instead of rejecting it.
    park: Option<&'static str>,
}

/// The packet refs a proposal may cite, by role.
struct Match<'a> {
    files: &'a [String],
    lifecycle: &'a [String],
    friction: &'a [String],
}

fn propose(
    action: ActionType,
    targets: &[String],
    found: &Match<'_>,
    tx: &Connection,
    suggestion: &Suggestion,
    ref_ids: &[&str],
) -> Proposal {
    match action {
        ActionType::Fix => fix_proposal(targets, found),
        ActionType::Derived => derived_proposal(targets, found),
        ActionType::Captured => {
            let contract = suggestion.contract.clone().unwrap_or(json!({}));
            captured_proposal(tx, &contract, ref_ids)
        }
    }
}

fn claim(text: &str, refs: &[String], confidence: &str) -> Option<(String, Vec<String>, String)> {
    (!refs.is_empty()).then(|| (text.to_string(), refs.to_vec(), confidence.to_string()))
}

fn fix_proposal(targets: &[String], found: &Match<'_>) -> Proposal {
    let Match {
        files,
        lifecycle,
        friction,
    } = found;
    let claims: Vec<_> = [
        claim(
            "target skill was selected, invoked, or applied in this scope",
            lifecycle,
            "high",
        ),
        claim(
            "failure or friction is visible in runtime, transcript, or tool evidence",
            friction,
            "medium",
        ),
        claim(
            "target skill source is available for downstream admission",
            files,
            "high",
        ),
    ]
    .into_iter()
    .flatten()
    .collect();
    let named = !targets.is_empty();
    let risks: Vec<String> = [
        (!named, "FIX proposal did not name a target skill"),
        (
            named && files.is_empty(),
            "FIX target skill has no skill_file ref in the packet",
        ),
        (
            named && lifecycle.is_empty(),
            "FIX target skill lacks lifecycle evidence in the packet",
        ),
        (
            friction.is_empty(),
            "FIX suggestion lacks direct failure or friction refs",
        ),
    ]
    .into_iter()
    .filter(|(hit, _)| *hit)
    .map(|(_, text)| text.to_string())
    .collect();
    let direct = !targets.is_empty() && !files.is_empty() && !lifecycle.is_empty();
    let (policy, confidence) = if direct {
        ("direct", 0.72)
    } else {
        ("reject", 0.25)
    };
    Proposal {
        claims,
        policy,
        confidence,
        reasons: vec!["analyzer_adapter", "fix"],
        risks,
        park: None,
    }
}

fn derived_proposal(targets: &[String], found: &Match<'_>) -> Proposal {
    let (files, lifecycle) = (found.files, found.lifecycle);
    let claims: Vec<_> = [
        claim(
            "parent skill source is available for derived-skill review",
            files,
            "high",
        ),
        claim(
            "packet contains task evidence for a possible workflow divergence",
            lifecycle,
            "medium",
        ),
    ]
    .into_iter()
    .flatten()
    .collect();
    let missing_source = !targets.is_empty() && files.is_empty();
    let risks = if missing_source {
        vec!["DERIVED target skill has no skill_file ref in the packet".to_string()]
    } else {
        Vec::new()
    };
    Proposal {
        claims,
        policy: if missing_source {
            "reject"
        } else {
            "candidate"
        },
        confidence: if missing_source { 0.2 } else { 0.55 },
        reasons: vec!["analyzer_adapter", "derived", "candidate_default"],
        risks,
        park: None,
    }
}

fn captured_proposal(tx: &Connection, contract: &Value, ref_ids: &[&str]) -> Proposal {
    let procedure = contract_refs(contract, "procedure_refs");
    let validation = contract_refs(contract, "validation_refs");
    let claims: Vec<_> = [
        claim(
            "capture contract procedure was executed in the source trace",
            &procedure,
            "high",
        ),
        claim(
            "capture contract postcondition was checked by separate source evidence",
            &validation,
            "high",
        ),
    ]
    .into_iter()
    .flatten()
    .collect();
    let fields = contract_field_failures(contract);
    let evidence = contract_ref_failures(tx, &procedure, &validation, ref_ids);
    let complete = fields.is_empty();
    let (policy, confidence, park) = if !complete {
        ("reject", 0.2, None)
    } else if evidence.is_empty() {
        ("candidate", 0.8, None)
    } else {
        (
            "candidate",
            0.45,
            Some("captured_source_validation_not_admitted"),
        )
    };
    let risks = if complete { evidence } else { fields };
    Proposal {
        claims,
        policy,
        confidence,
        reasons: vec![
            "analyzer_adapter",
            "captured",
            "candidate_default",
            "source_validation_contract",
        ],
        risks,
        park,
    }
}

/// The candidate row, inserted or merged into a pending one with the same
/// `merge_key` (`candidates.py` `_insert_or_merge`).
fn store_candidate(
    tx: &Connection,
    t: &Triage<'_>,
    ref_ids: &[&str],
    session: &str,
) -> Result<Outcome, String> {
    let key = merge_key(
        t.action,
        t.targets,
        t.summary,
        t.category_path,
        &t.proposal.reasons,
        tx,
        ref_ids,
    );
    let existing: Option<String> = tx
        .query_row(
            "SELECT candidate_id FROM evolution_candidates
              WHERE merge_key = ?1 AND status = 'pending'",
            [&key],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    existing.map_or_else(
        || insert_candidate(tx, t, ref_ids, session, key),
        |candidate_id| merge_candidate(tx, t, ref_ids, &candidate_id),
    )
}

fn candidate_snapshot(t: &Triage<'_>) -> String {
    json!({
        "decision_id": t.decision_id,
        "proposed_action": t.action.wire(),
        "reason_summary": t.summary,
        "divergence": t.divergence,
        "reason_tags": t.proposal.reasons,
        "risks": t.proposal.risks,
        "confidence": t.proposal.confidence,
    })
    .to_string()
}

/// `direct` has no authoring step yet; the candidate row is where it waits.
fn blocked_reason(t: &Triage<'_>) -> &'static str {
    if let Some(park) = t.park {
        return park;
    }
    ["admission_candidate", "awaiting_authoring"][usize::from(t.outcome == "direct")]
}

fn insert_candidate(
    tx: &Connection,
    t: &Triage<'_>,
    ref_ids: &[&str],
    session: &str,
    key: String,
) -> Result<Outcome, String> {
    let nonce = mint_id("n", session);
    let candidate_id = format!(
        "cand_{}",
        &sha256_hex(&format!("{key}:{}:{nonce}", t.admission_id))[..20]
    );
    tx.execute(
        "INSERT OR IGNORE INTO evolution_candidates
            (candidate_id, proposed_action, status, admission_id, source_task_ids_json,
             target_skill_ids_json, decision_id, decision_snapshot_json,
             evidence_refs_json, similar_skill_ids_json, recurrence, recurrence_count,
             merge_key, created_at, updated_at, blocked_reason, needed_evidence_json)
         VALUES (?1, ?2, 'pending', ?3, ?4, ?5, ?6, ?7, ?8, '[]', 'single', 1, ?9,
                 ?10, ?10, ?11, '[]')",
        params![
            candidate_id,
            t.action.wire(),
            t.admission_id,
            json!([t.analysis.task_id]).to_string(),
            json!(t.targets).to_string(),
            t.decision_id,
            candidate_snapshot(t),
            json!(ref_ids).to_string(),
            key,
            t.now,
            blocked_reason(t)
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(Outcome::Candidate)
}

/// A second observation of the same proposal merges into the pending row.
fn merge_candidate(
    tx: &Connection,
    t: &Triage<'_>,
    ref_ids: &[&str],
    candidate_id: &str,
) -> Result<Outcome, String> {
    let mut tasks = strings(column(tx, candidate_id, "source_task_ids_json")?);
    if !tasks.contains(&t.analysis.task_id) {
        tasks.push(t.analysis.task_id.clone());
    }
    let mut sources = strings(column(tx, candidate_id, "evidence_refs_json")?);
    for r in ref_ids {
        if !sources.iter().any(|s| s == r) {
            sources.push((*r).to_string());
        }
    }
    // A re-triage of the same proposal must not undo a later decision: once the
    // candidate left the intake parks (`--admit`, authoring, validation) it keeps
    // that admission row and park, and only its evidence/recurrence move.
    let current = column(tx, candidate_id, "blocked_reason")?;
    let advanced = !current.is_empty() && !intake_park(&current);
    let admission_id = if advanced {
        column(tx, candidate_id, "admission_id")?
    } else {
        t.admission_id.to_string()
    };
    // The kept admission row belongs to the decision that produced it, so its
    // `decision_id` and snapshot stay together rather than pointing at the
    // incoming triage.
    let (decision_id, snapshot) = if advanced {
        (
            column(tx, candidate_id, "decision_id")?,
            column(tx, candidate_id, "decision_snapshot_json")?,
        )
    } else {
        (t.decision_id.to_string(), candidate_snapshot(t))
    };
    let blocked = if advanced {
        current
    } else {
        blocked_reason(t).to_string()
    };
    tx.execute(
        "UPDATE evolution_candidates
            SET admission_id = ?2, source_task_ids_json = ?3, target_skill_ids_json = ?4,
                decision_id = ?5, decision_snapshot_json = ?6, evidence_refs_json = ?7,
                recurrence = ?8, recurrence_count = ?9, updated_at = ?10,
                blocked_reason = ?11, needed_evidence_json = '[]'
          WHERE candidate_id = ?1",
        params![
            candidate_id,
            admission_id,
            json!(tasks).to_string(),
            json!(t.targets).to_string(),
            decision_id,
            snapshot,
            json!(sources).to_string(),
            if tasks.len() > 1 {
                "repeated"
            } else {
                "single"
            },
            tasks.len() as i64,
            t.now,
            blocked
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(Outcome::Merged)
}

/// The parks intake itself writes; anything else means the candidate has moved
/// on (admitted, authoring, validation) and keeps its state across a re-triage.
fn intake_park(reason: &str) -> bool {
    matches!(
        reason,
        "admission_candidate"
            | "admission_rejected"
            | "awaiting_divergence_evidence"
            | "captured_source_validation_not_admitted"
    )
}

fn column(tx: &Connection, candidate_id: &str, name: &str) -> Result<String, String> {
    tx.query_row(
        &format!("SELECT {name} FROM evolution_candidates WHERE candidate_id = ?1"),
        [candidate_id],
        |r| r.get(0),
    )
    .map_err(|e| e.to_string())
}

/// The per-action hard gates from §10 that this packet can answer.
fn action_gates(
    action: ActionType,
    suggestion: &Suggestion,
    known: &[String],
    found: &Match<'_>,
) -> Vec<String> {
    match action {
        ActionType::Fix => fix_gates(suggestion, known, found),
        ActionType::Derived => derived_gates(suggestion, known, found),
        ActionType::Captured => Vec::new(),
    }
}

fn unknown_targets(suggestion: &Suggestion, known: &[String], prefix: &str) -> Vec<String> {
    suggestion
        .targets
        .iter()
        .filter(|t| !known.iter().any(|k| same_skill(k, t)))
        .map(|t| format!("{prefix}:{t}"))
        .collect()
}

/// The three target/file gates both FIX and DERIVED share, with per-action
/// gate names; FIX adds its lifecycle/friction gates on top.
fn hard_gates(
    suggestion: &Suggestion,
    known: &[String],
    found: &Match<'_>,
    unknown_prefix: &str,
    target_gate: &str,
    file_gate: &str,
) -> Vec<String> {
    let mut hard = Vec::new();
    if suggestion.targets.is_empty() {
        hard.push(target_gate.to_string());
    }
    hard.extend(unknown_targets(suggestion, known, unknown_prefix));
    if suggestion.targets.len() == 1 && found.files.is_empty() {
        hard.push(file_gate.to_string());
    }
    hard
}

fn fix_gates(suggestion: &Suggestion, known: &[String], found: &Match<'_>) -> Vec<String> {
    let mut hard = hard_gates(
        suggestion,
        known,
        found,
        "unknown_target_skill",
        "missing_target_skill",
        "missing_skill_file_ref",
    );
    if found.lifecycle.is_empty() {
        hard.push("missing_skill_lifecycle_ref".to_string());
    }
    if found.friction.is_empty() {
        hard.push("missing_failure_evidence".to_string());
    }
    hard
}

fn derived_gates(suggestion: &Suggestion, known: &[String], found: &Match<'_>) -> Vec<String> {
    hard_gates(
        suggestion,
        known,
        found,
        "unknown_parent_skill",
        "missing_parent_skill",
        "missing_parent_skill_file_ref",
    )
}

fn contract_refs(contract: &Value, key: &str) -> Vec<String> {
    contract
        .get(key)
        .and_then(Value::as_array)
        .map(|raw| {
            raw.iter()
                .filter_map(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// `capture_contract_failures`: the deterministic half our refs can answer.
/// `ponytail:` the limitation-disclaimer regex and the observation-key overlap
/// check are not ported; no producer writes those fields yet.
fn contract_field_failures(contract: &Value) -> Vec<String> {
    if contract.as_object().is_none_or(|o| o.is_empty()) {
        return vec!["missing_capture_contract".to_string()];
    }
    contract_fields(contract)
}

fn contract_fields(contract: &Value) -> Vec<String> {
    let text = |key: &str| {
        contract
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string()
    };
    [
        (text("capability").is_empty(), "missing_capability"),
        (
            text("validation_summary").is_empty(),
            "missing_validation_summary",
        ),
    ]
    .into_iter()
    .filter(|(hit, _)| *hit)
    .map(|(_, name)| name.to_string())
    .collect()
}

fn contract_ref_failures(
    tx: &Connection,
    procedure: &[String],
    validation: &[String],
    ref_ids: &[&str],
) -> Vec<String> {
    let mut failures: Vec<String> = [
        (procedure.is_empty(), "missing_procedure_refs"),
        (validation.is_empty(), "missing_validation_refs"),
    ]
    .into_iter()
    .filter(|(hit, _)| *hit)
    .map(|(_, name)| name.to_string())
    .collect();
    if procedure.iter().any(|r| validation.contains(r)) {
        failures.push("procedure_validation_refs_overlap".to_string());
    }
    let all = [procedure, validation].concat();
    if all.iter().any(|r| !ref_ids.contains(&r.as_str())) {
        failures.push("capture_contract_missing_refs".to_string());
    }
    failures.extend(kind_failures(
        &ref_kinds(tx, procedure),
        &ref_kinds(tx, validation),
    ));
    failures
}

fn ref_kinds(tx: &Connection, ids: &[String]) -> Vec<String> {
    ids.iter()
        .filter_map(|id| {
            tx.query_row(
                "SELECT ref_type FROM resource_refs WHERE ref_id = ?1",
                [id],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .ok()
            .flatten()
        })
        .collect()
}

fn kind_failures(procedure: &[String], validation: &[String]) -> Vec<String> {
    let mut failures = Vec::new();
    if !procedure.is_empty()
        && !procedure.iter().any(|k| {
            matches!(
                k.as_str(),
                "file_history" | "skill_event" | "tool_event" | "tool_result"
            )
        })
    {
        failures.push("procedure_refs_lack_execution".to_string());
    }
    if !procedure.is_empty()
        && procedure.iter().all(|k| {
            matches!(
                k.as_str(),
                "background_task_result" | "memory_ref" | "recording_ref"
            )
        })
    {
        failures.push("fallback_only_procedure_evidence".to_string());
    }
    if !validation.is_empty()
        && !validation.iter().any(|k| {
            matches!(
                k.as_str(),
                "behavior_eval_result_ref" | "tool_event" | "tool_result"
            )
        })
    {
        failures.push("validation_refs_lack_observation".to_string());
    }
    failures
}

/// One pass over the packet's refs: which of them can back a FIX file claim,
/// a lifecycle claim and a friction claim.
#[derive(Default)]
struct Refs {
    files: Vec<String>,
    lifecycle: Vec<String>,
    friction: Vec<String>,
}

fn classify(tx: &Connection, ref_ids: &[&str], targets: &[String]) -> Refs {
    let mut out = Refs::default();
    let Ok(mut stmt) = tx.prepare(
        "SELECT ref_id, ref_type, metadata_json FROM resource_refs
          WHERE ref_id IN (SELECT value FROM json_each(?1))",
    ) else {
        return out;
    };
    let Ok(rows) = stmt.query_map([json!(ref_ids).to_string()], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    }) else {
        return out;
    };
    for (id, kind, metadata) in rows.flatten() {
        let meta: Value = serde_json::from_str(&metadata).unwrap_or(json!({}));
        match kind.as_str() {
            "skill_file" | "skill_event" | "skill_record" => {
                if targets.is_empty() || targets_skill(&meta, &id, targets) {
                    let bucket = if kind == "skill_file" {
                        &mut out.files
                    } else {
                        &mut out.lifecycle
                    };
                    bucket.push(id);
                }
            }
            "execution_analysis" if phase_failed_for(&meta, targets) => out.friction.push(id),
            _ if is_friction(&kind, &meta) => out.friction.push(id),
            _ => {}
        }
    }
    out
}

fn targets_skill(meta: &Value, id: &str, targets: &[String]) -> bool {
    let skill_id = meta.get("skill_id").and_then(Value::as_str).unwrap_or("");
    targets
        .iter()
        .any(|t| same_skill(t, skill_id) || id.contains(t.as_str()))
}

/// The store mints `<name>__imp_<hash>` for imported skills while an analysis,
/// a skill file and the index may name the bare `<name>`: both are one skill.
fn same_skill(a: &str, b: &str) -> bool {
    a == b || skill_base(a) == skill_base(b)
}

/// A target the analyzer listed in `skill_phase_failed_skill_ids` failed its
/// skill-guided phase: §10's fallback signal, i.e. failure evidence.
fn phase_failed_for(meta: &Value, targets: &[String]) -> bool {
    meta.get("phase_failed_skill_ids")
        .and_then(Value::as_array)
        .is_some_and(|ids| {
            ids.iter()
                .filter_map(Value::as_str)
                .any(|id| targets.iter().any(|t| same_skill(id, t)))
        })
}

/// §10's friction sources: a failed runtime snapshot or tool ref, or a
/// `fallback` skill event.
fn is_friction(kind: &str, meta: &Value) -> bool {
    let status = meta
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_lowercase();
    let failed = !matches!(
        status.as_str(),
        "" | "success" | "ok" | "completed" | "passed"
    );
    let tool = matches!(
        kind,
        "runtime_snapshot" | "tool_event" | "tool_result" | "tool_incident"
    );
    tool && (failed || meta.get("error_type").is_some() || meta.get("error_message").is_some())
}

/// `_merge_key`: identity that survives a retried job and a second observation.
fn merge_key(
    action: ActionType,
    targets: &[String],
    summary: &str,
    category_path: &str,
    tags: &[&str],
    tx: &Connection,
    ref_ids: &[&str],
) -> String {
    let mut skills: Vec<String> = targets.iter().map(|t| t.trim().to_string()).collect();
    skills.sort();
    let semantic = semantic_identity(summary, category_path);
    let mut kept: Vec<String> = tags
        .iter()
        .map(|t| t.trim().to_lowercase())
        .filter(|t| !t.is_empty() && !VOLATILE_TAGS.contains(&t.as_str()))
        .collect();
    kept.sort();
    kept.dedup();
    [
        action.wire().to_string(),
        format!("skills={}", skills.join(",")),
        format!("semantic={semantic}"),
        format!("tags={}", kept.join(",")),
        format!("refs={}", ref_histogram(tx, ref_ids)),
    ]
    .join("|")
}

fn semantic_identity(summary: &str, category_path: &str) -> String {
    if summary.trim().is_empty() && category_path.is_empty() {
        return String::new();
    }
    let payload = json!({
        "summary": summary.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase(),
        "category_path": category_path.to_lowercase(),
    });
    sha256_hex(&payload.to_string())[..20].to_string()
}

/// `ref_type:count` pairs, sorted: the ref shape the merge key is built from.
fn ref_histogram(tx: &Connection, ref_ids: &[&str]) -> String {
    let Ok(mut stmt) = tx.prepare(
        "SELECT ref_type, count(*) FROM resource_refs
          WHERE ref_id IN (SELECT value FROM json_each(?1))
          GROUP BY ref_type ORDER BY ref_type",
    ) else {
        return String::new();
    };
    let rows = stmt
        .query_map([json!(ref_ids).to_string()], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })
        .map(|rows| rows.flatten().collect::<Vec<_>>())
        .unwrap_or_default();
    rows.iter()
        .map(|(kind, count)| format!("{kind}:{count}"))
        .collect::<Vec<_>>()
        .join(",")
}

// ---------------------------------------------------------------------------
// `evolve --admit`: §10 admission re-run for parked DERIVED/CAPTURED candidates
// ---------------------------------------------------------------------------
//
// Intake parks both branches at `blocked_reason='admission_candidate'` while
// provisional evolution is off, so nothing ever authors them. `--admit` is the
// operator's explicit "provisional evolution is allowed for these" signal: it
// replays the §10 policy with that switch on, writes a fresh `admission_results`
// row, and lets `--drain` pick the candidate up. It never stages or applies.

/// What one `--admit` pass did.
#[derive(Debug, Default, Clone)]
pub struct AdmitReport {
    pub selected: usize,
    pub admitted: usize,
    pub refused: usize,
}

/// §10 `bugfix_should_be_fix` heuristic over the same text; a warning only.
const BUGFIX_TERMS: [&str; 6] = ["bug", "broken", "regression", "fix", "error", "fails"];

/// One parked candidate, as the admission policy needs it.
struct Parked {
    candidate_id: String,
    action: ActionType,
    decision_id: String,
    packet_id: String,
    targets: Vec<String>,
    /// The packet's ref list the candidate was triaged against.
    refs: Vec<String>,
    contract: Value,
    summary: String,
    /// The suggestion's structural parent difference; empty on candidates
    /// triaged before the field existed.
    divergence: String,
    /// `source_validation_passed` on the admission row the candidate points at.
    source_validated: bool,
}

/// The outcome of one re-admission.
struct Verdict {
    outcome: &'static str,
    hard: Vec<String>,
    warnings: Vec<String>,
    checked: Vec<String>,
    source_validated: bool,
    reviewed_by: &'static str,
}

/// Re-run §10 admission for every parked candidate (or one id), with provisional
/// evolution allowed. `source_validated` is the operator's attestation for a
/// CAPTURED proposal that carries no source evidence of its own.
///
/// Naming one candidate is itself the operator's attestation: its admission
/// gates are recorded as warnings and it goes to authoring whatever
/// `blocked_reason` it waits at. `all` keeps every gate, so an automatic pass
/// cannot launder a rejected candidate.
pub fn admit(
    engine: &Store,
    evidence: &Store,
    which: &str,
    source_validated: bool,
) -> Result<AdmitReport, String> {
    let explicit = which != "all";
    let mut conn = evidence.connect().map_err(|e| e.to_string())?;
    let engine_conn = engine.connect().map_err(|e| e.to_string())?;
    let parked = parked(&conn, which, explicit)?;
    let now = stamp_iso();
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let mut report = AdmitReport {
        selected: parked.len(),
        ..AdmitReport::default()
    };
    for candidate in &parked {
        let mut verdict = readmit(&tx, &engine_conn, candidate, source_validated);
        if explicit {
            // What the gates said stays on the row, as the record of an override.
            verdict.warnings.append(&mut verdict.hard);
            verdict.outcome = "direct";
            verdict.reviewed_by = "manual";
        }
        write(&tx, candidate, &verdict, &now)?;
        if verdict.outcome == "direct" {
            report.admitted += 1;
        } else {
            report.refused += 1;
        }
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(report)
}

fn parked(conn: &Connection, which: &str, explicit: bool) -> Result<Vec<Parked>, String> {
    // The intake park plus this command's own refusals: a second pass with an
    // attestation must be able to rescue what the first one parked. A named
    // candidate is taken at any `blocked_reason`; `all` keeps the pick.
    let mut stmt = conn
        .prepare(&format!(
            "SELECT c.candidate_id, c.proposed_action, c.decision_id,
                    COALESCE(d.packet_id, ''),
                    COALESCE(d.target_skill_ids_json, c.target_skill_ids_json),
                    c.evidence_refs_json, COALESCE(d.proposal_contract_json, '{{}}'),
                    COALESCE(d.reason_summary, ''), c.decision_snapshot_json,
                    COALESCE(a.source_validation_passed, 0)
               FROM evolution_candidates c
               LEFT JOIN decision_rationales d ON d.decision_id = c.decision_id
               LEFT JOIN admission_results a ON a.admission_id = c.admission_id
              WHERE c.status = 'pending'
                AND ({} = 1 OR c.blocked_reason IN (
                     'admission_candidate', 'admission_rejected',
                     'awaiting_divergence_evidence', 'captured_source_validation_not_admitted'
                ))
                AND (?1 = 'all' OR c.candidate_id = ?1)
              ORDER BY c.created_at, c.candidate_id",
            i64::from(explicit)
        ))
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([which], |r| {
            let action: String = r.get(1)?;
            let summary: String = r.get(7)?;
            let snapshot: Value =
                serde_json::from_str(&r.get::<_, String>(8)?).unwrap_or(json!({}));
            let summary = if summary.is_empty() {
                snapshot
                    .get("reason_summary")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string()
            } else {
                summary
            };
            Ok(Parked {
                candidate_id: r.get(0)?,
                action: ActionType::parse(&action).unwrap_or(ActionType::Captured),
                decision_id: r.get(2)?,
                packet_id: r.get(3)?,
                targets: strings(r.get::<_, String>(4)?),
                refs: strings(r.get::<_, String>(5)?),
                contract: serde_json::from_str(&r.get::<_, String>(6)?).unwrap_or(json!({})),
                divergence: snapshot
                    .get("divergence")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string(),
                summary,
                source_validated: r.get::<_, i64>(9)? != 0,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|e| e.to_string())
}

fn readmit(tx: &Connection, engine: &Connection, c: &Parked, attest: bool) -> Verdict {
    match c.action {
        ActionType::Captured => captured_readmit(tx, c, attest),
        ActionType::Derived => derived_readmit(tx, engine, c),
        // FIX never parks at `admission_candidate`; say so rather than invent one.
        ActionType::Fix => verdict(
            "reject",
            vec!["not_an_admission_candidate".to_string()],
            Vec::new(),
            Vec::new(),
            false,
            "rule",
        ),
    }
}

/// §10 `_admit_captured`. Source validation is never inferred: it is either the
/// admission row's rule verdict or the operator's `--source-validated`
/// attestation, which waives only the *missing source evidence* failures.
fn captured_readmit(tx: &Connection, c: &Parked, attest: bool) -> Verdict {
    let mut hard = contract_field_failures(&c.contract);
    let procedure = contract_refs(&c.contract, "procedure_refs");
    let validation = contract_refs(&c.contract, "validation_refs");
    let checked = unique([procedure.clone(), validation.clone()].concat());
    let mut warnings = Vec::new();
    let mut source_validated = false;
    let mut reviewed_by = "rule";
    if hard.is_empty() {
        let refs: Vec<&str> = c.refs.iter().map(String::as_str).collect();
        let refs_ok = contract_ref_failures(tx, &procedure, &validation, &refs).is_empty();
        if c.source_validated || refs_ok {
            source_validated = true;
        } else if attest {
            source_validated = true;
            reviewed_by = "manual";
            warnings.push("source_validation=manual".to_string());
        } else {
            hard.push("captured_source_validation_not_admitted".to_string());
        }
    }
    let outcome = if hard.is_empty() { "direct" } else { "reject" };
    verdict(
        outcome,
        hard,
        warnings,
        checked,
        source_validated,
        reviewed_by,
    )
}

/// §10 `_admit_derived`: provisional evolution is allowed here, so the only
/// remaining condition is that the decision text shows a divergence.
fn derived_readmit(tx: &Connection, engine: &Connection, c: &Parked) -> Verdict {
    let mut hard = Vec::new();
    if c.targets.is_empty() {
        hard.push("missing_parent_skill".to_string());
    }
    for target in &c.targets {
        let known = engine
            .query_row(
                "SELECT 1 FROM skill_records WHERE skill_id = ?1",
                [target],
                |_| Ok(()),
            )
            .optional()
            .unwrap_or(None)
            .is_some();
        if !known {
            hard.push(format!("unknown_parent_skill:{target}"));
        }
    }
    let refs: Vec<&str> = c.refs.iter().map(String::as_str).collect();
    let found = classify(tx, &refs, &c.targets);
    if c.targets.len() == 1 && found.files.is_empty() {
        hard.push("missing_parent_skill_file_ref".to_string());
    }
    let checked = found.files;
    let mut warnings = Vec::new();
    if hard.is_empty() {
        // The analyzer's own structural statement, not a word in the summary:
        // a DERIVED suggestion without it has no parent difference on record.
        if c.divergence.is_empty() {
            warnings.push("no_derived_divergence".to_string());
        }
        let text = c.summary.to_lowercase();
        if BUGFIX_TERMS.iter().any(|term| text.contains(term)) {
            warnings.push("bugfix_should_be_fix".to_string());
        }
        // §10's normal path: a single observation is allowed for DERIVED.
        warnings.push("single_observation_allowed".to_string());
    }
    let outcome = if !hard.is_empty() {
        "reject"
    } else if warnings.iter().any(|w| w == "no_derived_divergence") {
        "candidate"
    } else {
        "direct"
    };
    verdict(outcome, hard, warnings, checked, false, "rule")
}

fn verdict(
    outcome: &'static str,
    hard: Vec<String>,
    warnings: Vec<String>,
    checked: Vec<String>,
    source_validated: bool,
    reviewed_by: &'static str,
) -> Verdict {
    Verdict {
        outcome,
        hard: unique(hard),
        warnings: unique(warnings),
        checked: unique(checked),
        source_validated,
        reviewed_by,
    }
}

fn write(tx: &Connection, c: &Parked, v: &Verdict, now: &str) -> Result<(), String> {
    let id = admission_id(
        &c.decision_id,
        &c.packet_id,
        v.outcome,
        &v.hard,
        &v.warnings,
        &v.checked,
        v.source_validated,
    );
    tx.execute(
        "INSERT OR IGNORE INTO admission_results
            (admission_id, decision_id, packet_id, outcome, hard_failures_json,
             warnings_json, required_refs_checked_json, source_validation_passed,
             reviewed_by, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            id,
            c.decision_id,
            c.packet_id,
            v.outcome,
            json!(v.hard).to_string(),
            json!(v.warnings).to_string(),
            json!(v.checked).to_string(),
            i64::from(v.source_validated),
            v.reviewed_by,
            now
        ],
    )
    .map_err(|e| e.to_string())?;
    tx.execute(
        "UPDATE evolution_candidates
            SET admission_id = ?2, blocked_reason = ?3, updated_at = ?4
          WHERE candidate_id = ?1",
        params![c.candidate_id, id, blocked_after(v), now],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Where the candidate waits after the pass: authoring for `direct`, a specific
/// park for anything else.
fn blocked_after(v: &Verdict) -> &'static str {
    match v.outcome {
        "direct" => "awaiting_authoring",
        _ if v
            .hard
            .iter()
            .any(|f| f == "captured_source_validation_not_admitted") =>
        {
            "captured_source_validation_not_admitted"
        }
        _ if v.warnings.iter().any(|w| w == "no_derived_divergence") => {
            "awaiting_divergence_evidence"
        }
        _ => "admission_rejected",
    }
}
