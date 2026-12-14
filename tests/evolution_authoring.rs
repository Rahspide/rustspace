//! Authoring, validation, staging and apply against temp stores built from the
//! live schema (`evidence.db`, `skillrouter.db`) and a temp skill root. A
//! scripted `Chat` stands in for the model: these tests never call one.

use rusqlite::Connection;
use rustspace::analysis::ANALYZER;
use rustspace::config::Config;
use rustspace::evolution_authoring::{self, Target, deterministic};
use rustspace::llm::Chat;
use rustspace::store::{EngineError, Store, sha256_hex};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

const ENGINE: &str = "
    CREATE TABLE skill_records (
        skill_id TEXT PRIMARY KEY, name TEXT NOT NULL,
        description TEXT NOT NULL DEFAULT '', path TEXT NOT NULL DEFAULT '',
        is_active INTEGER NOT NULL DEFAULT 1,
        enabled INTEGER NOT NULL DEFAULT 1,
        trust_state TEXT NOT NULL DEFAULT 'trusted',
        category TEXT NOT NULL DEFAULT 'workflow',
        visibility TEXT NOT NULL DEFAULT 'private',
        creator_id TEXT NOT NULL DEFAULT '',
        lineage_origin TEXT NOT NULL DEFAULT 'imported',
        lineage_revision_id TEXT NOT NULL DEFAULT '',
        lineage_generation INTEGER NOT NULL DEFAULT 0,
        lineage_parent_revision_ids_json TEXT NOT NULL DEFAULT '[]',
        lineage_source_task_id TEXT,
        lineage_change_summary TEXT NOT NULL DEFAULT '',
        lineage_content_hash TEXT NOT NULL DEFAULT '',
        lineage_evolution_action_id TEXT,
        lineage_provenance_refs_json TEXT NOT NULL DEFAULT '[]',
        lineage_revision_metadata_json TEXT NOT NULL DEFAULT '{}',
        lineage_content_diff TEXT NOT NULL DEFAULT '',
        lineage_content_snapshot TEXT NOT NULL DEFAULT '{}',
        lineage_created_at TEXT NOT NULL DEFAULT '',
        lineage_created_by TEXT NOT NULL DEFAULT '',
        first_seen TEXT NOT NULL DEFAULT '',
        last_updated TEXT NOT NULL
    );
    CREATE TABLE skill_lineage_parents (
        skill_id TEXT NOT NULL, parent_skill_id TEXT NOT NULL,
        PRIMARY KEY (skill_id, parent_skill_id)
    );
    CREATE TABLE skill_events (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        skill_id TEXT NOT NULL, skill_name TEXT NOT NULL DEFAULT '',
        event_type TEXT NOT NULL, source TEXT NOT NULL DEFAULT '',
        task_id TEXT NOT NULL DEFAULT '', query TEXT NOT NULL DEFAULT '',
        metadata TEXT NOT NULL DEFAULT '{}', created_at TEXT NOT NULL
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
";

const EVIDENCE: &str = "
    CREATE TABLE trigger_jobs (
        job_id TEXT PRIMARY KEY, trigger_type TEXT NOT NULL, reason TEXT NOT NULL,
        reason_tags_json TEXT NOT NULL DEFAULT '[]', status TEXT NOT NULL,
        scope_json TEXT NOT NULL, manifest_watermark INTEGER NOT NULL,
        evidence_profile TEXT NOT NULL, subprofile TEXT NOT NULL,
        profile_fallback INTEGER NOT NULL DEFAULT 0,
        idempotency_key TEXT NOT NULL UNIQUE, attempts INTEGER NOT NULL DEFAULT 0,
        locked_at TEXT, locked_by TEXT, created_at TEXT NOT NULL,
        scheduled_at TEXT NOT NULL, completed_at TEXT, error TEXT, result_ref TEXT
    );
    CREATE TABLE trigger_checkpoints (
        checkpoint_name TEXT PRIMARY KEY, checkpoint_value TEXT NOT NULL,
        updated_at TEXT NOT NULL
    );
    CREATE TABLE resource_refs (
        ref_id TEXT PRIMARY KEY, ref_type TEXT NOT NULL, uri TEXT,
        session_id TEXT, task_id TEXT, parent_task_id TEXT, turn_id TEXT,
        agent_id TEXT, producer TEXT NOT NULL, created_at TEXT NOT NULL,
        reliability TEXT NOT NULL, role TEXT NOT NULL, content_hash TEXT,
        preview TEXT NOT NULL DEFAULT '', metadata_json TEXT NOT NULL DEFAULT '{}',
        contains_secret INTEGER NOT NULL DEFAULT 0,
        first_event_id TEXT NOT NULL, last_event_id TEXT NOT NULL,
        first_seen_watermark INTEGER NOT NULL, last_seen_watermark INTEGER NOT NULL
    );
    CREATE TABLE evidence_packets (
        packet_id TEXT PRIMARY KEY, trigger_job_id TEXT NOT NULL,
        packet_type TEXT NOT NULL, profile_name TEXT NOT NULL, subprofile TEXT NOT NULL,
        manifest_watermark INTEGER NOT NULL, build_status TEXT NOT NULL,
        redaction_status TEXT NOT NULL, missing_ref_types_json TEXT NOT NULL DEFAULT '[]',
        packet_json TEXT NOT NULL, packet_ref_id TEXT NOT NULL,
        created_at TEXT NOT NULL, updated_at TEXT NOT NULL
    );
    CREATE TABLE decision_rationales (
        decision_id TEXT PRIMARY KEY, trigger_job_id TEXT NOT NULL,
        packet_id TEXT NOT NULL, proposed_action TEXT NOT NULL,
        candidate_policy TEXT NOT NULL,
        target_skill_ids_json TEXT NOT NULL DEFAULT '[]',
        reason_summary TEXT NOT NULL DEFAULT '',
        reason_tags_json TEXT NOT NULL DEFAULT '[]',
        confidence REAL NOT NULL DEFAULT 0.0, risks_json TEXT NOT NULL DEFAULT '[]',
        source_analysis_id TEXT, noop_reason TEXT,
        analyzed_by TEXT NOT NULL DEFAULT '',
        proposal_contract_json TEXT NOT NULL DEFAULT '{}',
        created_at TEXT NOT NULL
    );
    CREATE TABLE admission_results (
        admission_id TEXT PRIMARY KEY, decision_id TEXT NOT NULL,
        packet_id TEXT NOT NULL, outcome TEXT NOT NULL,
        hard_failures_json TEXT NOT NULL DEFAULT '[]',
        warnings_json TEXT NOT NULL DEFAULT '[]',
        required_refs_checked_json TEXT NOT NULL DEFAULT '[]',
        source_validation_passed INTEGER NOT NULL DEFAULT 0,
        reviewed_by TEXT NOT NULL DEFAULT 'rule', created_at TEXT NOT NULL
    );
    CREATE TABLE evolution_candidates (
        candidate_id TEXT PRIMARY KEY, proposed_action TEXT NOT NULL,
        status TEXT NOT NULL, admission_id TEXT NOT NULL,
        source_task_ids_json TEXT NOT NULL DEFAULT '[]',
        target_skill_ids_json TEXT NOT NULL DEFAULT '[]',
        decision_id TEXT NOT NULL,
        decision_snapshot_json TEXT NOT NULL DEFAULT '{}',
        evidence_refs_json TEXT NOT NULL DEFAULT '[]',
        similar_skill_ids_json TEXT NOT NULL DEFAULT '[]',
        recurrence TEXT NOT NULL DEFAULT 'single',
        recurrence_count INTEGER NOT NULL DEFAULT 1,
        merge_key TEXT NOT NULL, created_at TEXT NOT NULL,
        updated_at TEXT NOT NULL, promoted_action_id TEXT,
        rejection_reason TEXT, last_recheck_result_json TEXT,
        blocked_reason TEXT, needed_evidence_json TEXT NOT NULL DEFAULT '[]'
    );
    CREATE TABLE evolution_actions (
        action_id TEXT PRIMARY KEY, decision_id TEXT NOT NULL,
        trigger_job_id TEXT NOT NULL, authoring_id TEXT NOT NULL,
        validation_id TEXT NOT NULL, action_type TEXT NOT NULL,
        commit_status TEXT NOT NULL, skill_id TEXT,
        parent_skill_ids_json TEXT NOT NULL DEFAULT '[]',
        changed_files_json TEXT NOT NULL DEFAULT '[]',
        evidence_refs_json TEXT NOT NULL DEFAULT '[]',
        staging_dir TEXT NOT NULL, active_target_dir TEXT NOT NULL,
        backup_dir TEXT, failure_reason TEXT, created_at TEXT NOT NULL,
        committed_at TEXT
    );
    CREATE TABLE validation_results (
        validation_id TEXT PRIMARY KEY, authoring_id TEXT NOT NULL,
        decision_id TEXT NOT NULL, packet_id TEXT NOT NULL, outcome TEXT NOT NULL,
        deterministic_failures_json TEXT NOT NULL DEFAULT '[]',
        semantic_warnings_json TEXT NOT NULL DEFAULT '[]',
        changed_files_json TEXT NOT NULL DEFAULT '[]',
        provenance_refs_json TEXT NOT NULL DEFAULT '[]',
        checked_at TEXT NOT NULL, checked_by TEXT NOT NULL
    );
    CREATE TABLE behavior_eval_results (
        eval_id TEXT PRIMARY KEY, authoring_id TEXT NOT NULL,
        validation_id TEXT NOT NULL, decision_id TEXT NOT NULL,
        packet_id TEXT NOT NULL, action_type TEXT NOT NULL,
        outcome TEXT NOT NULL, failures_json TEXT NOT NULL DEFAULT '[]',
        warnings_json TEXT NOT NULL DEFAULT '[]',
        contract_eval_json TEXT NOT NULL DEFAULT '{}',
        routing_eval_json TEXT NOT NULL DEFAULT '{}',
        trace_eval_json TEXT NOT NULL DEFAULT '{}',
        replay_eval_json TEXT NOT NULL DEFAULT '{}',
        contract_snapshot_json TEXT NOT NULL DEFAULT '{}',
        checked_at TEXT NOT NULL, checked_by TEXT NOT NULL
    );
";

const BASE: &str = "---\nname: alpha\ndescription: alpha skill\nallowed-tools:\n  - bash\n---\n\n# alpha\n\n1. Run the thing with `--force`.\n";

fn staged_edit(extra: &str) -> String {
    format!(
        "---\nname: alpha\ndescription: alpha skill\nallowed-tools:\n  - bash\n---\n\n# alpha\n\n1. Run the thing without `--force`.\n{extra}\n\n*** Begin Evolution Finalization\n{{
  \"status\": \"complete\",
  \"change_summary\": \"stop passing --force\",
  \"intent_spec\": {{\"capability\": \"alpha\", \"success_criteria\": [\"runs\"]}},
  \"eval_plan\": {{\"positive_trigger_queries\": [\"run alpha\"],
                  \"negative_trigger_queries\": [\"run beta\"]}},
  \"runtime_overlay\": null
}}\n*** End Evolution Finalization\n"
    )
}

/// A `Chat` that answers from a script and counts its calls.
struct Scripted {
    replies: Mutex<Vec<Result<String, EngineError>>>,
    calls: AtomicUsize,
}

impl Scripted {
    fn new(replies: Vec<String>) -> Self {
        Self::with(replies.into_iter().map(Ok).collect())
    }

    fn with(replies: Vec<Result<String, EngineError>>) -> Self {
        Self {
            replies: Mutex::new(replies),
            calls: AtomicUsize::new(0),
        }
    }
}

impl Chat for Scripted {
    fn complete(&self, _system: &str, _user: &str) -> Result<String, EngineError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let content = self.replies.lock().unwrap().remove(0)?;
        Ok(json!({"choices": [{"message": {"content": content}}]}).to_string())
    }
}

struct Fixture {
    dir: PathBuf,
    cfg: Config,
    engine: Store,
    evidence: Store,
    skill_file: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn fixture(name: &str) -> Fixture {
    let dir = std::env::temp_dir().join(format!("ss-authoring-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let skills = dir.join("skills");
    std::fs::create_dir_all(skills.join("alpha")).unwrap();
    let skill_file = skills.join("alpha/SKILL.md");
    std::fs::write(&skill_file, BASE).unwrap();
    std::fs::write(skills.join("alpha/reference.md"), "parent reference\n").unwrap();
    std::fs::create_dir_all(dir.join("evolution")).unwrap();

    let engine_db = dir.join("skillrouter.db");
    let conn = Connection::open(&engine_db).unwrap();
    conn.execute_batch(ENGINE).unwrap();
    conn.execute(
        "INSERT INTO skill_records (skill_id, name, description, path, last_updated)
         VALUES ('alpha__imp_1', 'alpha', 'alpha skill', ?1, '2026-12-06T00:00:00')",
        [skill_file.to_str().unwrap()],
    )
    .unwrap();

    let evidence_db = dir.join("evidence.db");
    Connection::open(&evidence_db)
        .unwrap()
        .execute_batch(EVIDENCE)
        .unwrap();

    let evolved_dir = dir.join("evolved-skills");
    let cfg = Config {
        // Production appends the evolved tree to the configured roots; the
        // fixture does the same so a created skill is indexed like a curated one.
        skill_dirs: vec![skills.clone(), evolved_dir.clone()],
        evolved_dir,
        index_db: dir.join("index.db"),
        embed_url: "http://127.0.0.1:1/v1".into(),
        embed_model: "none".into(),
        embed_key: String::new(),
        mcp_addr: "127.0.0.1:0".into(),
        dashboard_addr: "127.0.0.1:0".into(),
        dashboard_dist: None,
        legacy_store: Some(engine_db.clone()),
        evidence_db: evidence_db.clone(),
        evolution_root: dir.join("evolution"),
        llm_url: "http://127.0.0.1:1/v1".into(),
        llm_model: "scripted".into(),
        llm_key: String::new(),
        llm_protocol: rustspace::config::LlmProtocol::Openai,
    };

    Fixture {
        dir,
        cfg,
        engine: Store::new(Some(engine_db)),
        evidence: Store::new(Some(evidence_db)),
        skill_file,
    }
}

/// The candidate the intake leaves behind: pending, awaiting authoring, with
/// its admission row and the frozen packet the prompt reads.
fn candidate(fixture: &Fixture, action: &str) {
    candidate_with(fixture, action, &json!({}), false, &["alpha__imp_1"]);
}

fn candidate_with(
    fixture: &Fixture,
    action: &str,
    contract: &Value,
    source_validated: bool,
    targets: &[&str],
) {
    let packet = json!({
        "packet_type": "analysis",
        "analysis": {
            "task_id": "task_1",
            "task_completed": action == "CAPTURED",
            "execution_note": "the skill said --force and the tool rejected it",
            "tool_issues": ["shell:bash bad flag --force"],
            "phase_failed_skill_ids": ["alpha__imp_1"],
        },
        "refs": ["analysis:task_1", "skill_file:alpha__imp_1:abc"],
    });
    let conn = fixture.evidence.connect().unwrap();
    conn.execute(
        "INSERT INTO evidence_packets
            (packet_id, trigger_job_id, packet_type, profile_name, subprofile,
             manifest_watermark, build_status, redaction_status, packet_json,
             packet_ref_id, created_at, updated_at)
         VALUES ('pkt_1', 'trg_1', 'analysis', 'analysis_current_task', 'task_finished',
                 0, 'built', 'none', ?1, 'packet:pkt_1', '2026-12-06T00:00:00',
                 '2026-12-06T00:00:00')",
        [packet.to_string()],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO admission_results
            (admission_id, decision_id, packet_id, outcome, source_validation_passed,
             reviewed_by, created_at)
         VALUES ('adm_1', 'dec_1', 'pkt_1', 'direct', ?1, 'rule', '2026-12-06T00:00:00')",
        [i64::from(source_validated)],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO decision_rationales
            (decision_id, trigger_job_id, packet_id, proposed_action, candidate_policy,
             target_skill_ids_json, reason_summary, proposal_contract_json, created_at)
         VALUES ('dec_1', 'trg_1', 'pkt_1', ?1, 'direct', ?2,
                 'stop passing --force', ?3, '2026-12-06T00:00:00')",
        rusqlite::params![action, json!(targets).to_string(), contract.to_string()],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO evolution_candidates
            (candidate_id, proposed_action, status, admission_id, source_task_ids_json,
             target_skill_ids_json, decision_id, decision_snapshot_json, merge_key,
             created_at, updated_at, blocked_reason)
         VALUES ('cand_1', ?1, 'pending', 'adm_1', '[\"task_1\"]', ?2,
                 'dec_1', '{\"reason_summary\":\"stop passing --force\"}', 'mk',
                 '2026-12-06T00:00:00', '2026-12-06T00:00:00', 'awaiting_authoring')",
        rusqlite::params![action, json!(targets).to_string()],
    )
    .unwrap();
}

fn row(fixture: &Fixture, sql: &str) -> String {
    fixture
        .evidence
        .connect()
        .unwrap()
        .query_row(sql, [], |r| r.get::<_, String>(0))
        .unwrap()
}

fn staged_dir(fixture: &Fixture) -> PathBuf {
    // A refused apply leaves the row `failed` with the artifacts still on disk.
    PathBuf::from(row(
        fixture,
        "SELECT staging_dir FROM evolution_actions
          WHERE commit_status IN ('staged', 'failed', 'committing')
          ORDER BY created_at DESC",
    ))
}

#[test]
fn an_explicit_admit_takes_a_candidate_at_any_park_and_authoring_runs() {
    let fixture = fixture("admit-explicit");
    parked(
        &fixture,
        "FIX",
        &json!({}),
        "stop passing --force",
        "",
        &["alpha__imp_1"],
        &["analysis:task_1", "skill_file:alpha__imp_1:abc"],
    );
    // The state 0.3.1 left a rejected candidate in: no automatic pass looks at
    // it, so no retry could ever rescue it.
    fixture
        .evidence
        .connect()
        .unwrap()
        .execute(
            "UPDATE evolution_candidates SET blocked_reason = 'validation_rejected'",
            [],
        )
        .unwrap();
    let automatic =
        rustspace::evolution_triage::admit(&fixture.engine, &fixture.evidence, "all", false)
            .expect("admit runs");
    assert_eq!(
        (automatic.selected, automatic.admitted, automatic.refused),
        (0, 0, 0)
    );
    assert_eq!(
        row(&fixture, "SELECT blocked_reason FROM evolution_candidates"),
        "validation_rejected"
    );

    let explicit =
        rustspace::evolution_triage::admit(&fixture.engine, &fixture.evidence, "cand_1", false)
            .expect("admit runs");
    assert_eq!(
        (explicit.selected, explicit.admitted, explicit.refused),
        (1, 1, 0)
    );
    assert_eq!(
        row(&fixture, "SELECT blocked_reason FROM evolution_candidates"),
        "awaiting_authoring"
    );
    assert_eq!(latest_admission(&fixture, "outcome"), "direct");
    assert_eq!(latest_admission(&fixture, "reviewed_by"), "manual");

    let chat = Scripted::new(vec![staged_edit("2. Never pass --force.")]);
    let drain =
        evolution_authoring::drain(&fixture.cfg, &chat, &fixture.engine, &fixture.evidence, 10);
    assert_eq!((drain.staged, drain.rejected), (1, 0));
}

#[test]
fn the_divergence_gate_reads_the_structural_field_not_the_summary() {
    // The summary still carries the words the old heuristic looked for; the
    // structural field is what decides now.
    let fixture = fixture("admit-divergence-flat");
    parked(
        &fixture,
        "DERIVED",
        &json!({}),
        "split the release workflow out as a variant, alternative and distinct step",
        "",
        &["alpha__imp_1"],
        &["analysis:task_1", "skill_file:alpha__imp_1:abc"],
    );
    let flat = rustspace::evolution_triage::admit(&fixture.engine, &fixture.evidence, "all", false)
        .expect("admit runs");
    assert_eq!((flat.admitted, flat.refused), (0, 1));
    assert_eq!(latest_admission(&fixture, "outcome"), "candidate");
    assert!(
        latest_admission(&fixture, "warnings_json").contains("no_derived_divergence"),
        "{}",
        latest_admission(&fixture, "warnings_json")
    );

    let stated = self::fixture("admit-divergence-structural");
    parked(
        &stated,
        "DERIVED",
        &json!({}),
        "Add the manual-release path from the task.",
        "adds a dry-run step the parent does not have",
        &["alpha__imp_1"],
        &["analysis:task_1", "skill_file:alpha__imp_1:abc"],
    );
    let admitted =
        rustspace::evolution_triage::admit(&stated.engine, &stated.evidence, "all", false)
            .expect("admit runs");
    assert_eq!((admitted.admitted, admitted.refused), (1, 0));
    assert_eq!(latest_admission(&stated, "outcome"), "direct");
    assert_eq!(
        row(&stated, "SELECT blocked_reason FROM evolution_candidates"),
        "awaiting_authoring"
    );
}

#[test]
fn a_staged_fix_applies_with_a_backup_and_a_lineage_bump() {
    let fixture = fixture("apply");
    candidate(&fixture, "FIX");
    let chat = Scripted::new(vec![staged_edit("2. Never pass --force.")]);
    let report =
        evolution_authoring::drain(&fixture.cfg, &chat, &fixture.engine, &fixture.evidence, 10);
    assert_eq!((report.authored, report.staged, report.rejected), (1, 1, 0));

    let dir = staged_dir(&fixture);
    assert!(dir.starts_with(fixture.dir.join("evolution/staging")));
    let staged = std::fs::read_to_string(dir.join("SKILL.md")).unwrap();
    assert!(staged.contains("without `--force`"), "{staged}");
    let meta: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("meta.json")).unwrap()).unwrap();
    assert_eq!(meta["base_sha256"], sha256_hex(BASE));
    assert_eq!(meta["staged_sha256"], sha256_hex(&staged));
    assert_eq!(
        row(&fixture, "SELECT outcome FROM validation_results"),
        "approve"
    );
    assert_eq!(
        row(&fixture, "SELECT outcome FROM behavior_eval_results"),
        "skipped: disabled"
    );
    assert_eq!(chat.calls.load(Ordering::SeqCst), 1, "one model call");
    assert_eq!(std::fs::read_to_string(&fixture.skill_file).unwrap(), BASE);

    let action_id = row(&fixture, "SELECT action_id FROM evolution_actions");
    let applied =
        evolution_authoring::apply(&fixture.cfg, &fixture.engine, &fixture.evidence, &action_id)
            .expect("apply");

    assert_eq!(
        std::fs::read_to_string(&fixture.skill_file).unwrap(),
        staged,
        "active file is the staged file"
    );
    let backup = applied.backup.clone().expect("FIX keeps a backup");
    assert!(backup.is_file(), "backup beside the active file");
    assert_eq!(std::fs::read_to_string(&backup).unwrap(), BASE);
    assert_eq!(applied.sha256, sha256_hex(&staged));
    assert_eq!(applied.generation, 1);

    assert_eq!(
        row(&fixture, "SELECT commit_status FROM evolution_actions"),
        "committed"
    );
    let (generation, hash, summary) = fixture
        .engine
        .connect()
        .unwrap()
        .query_row(
            "SELECT lineage_generation, lineage_content_hash, lineage_change_summary
               FROM skill_records WHERE skill_id = 'alpha__imp_1'",
            [],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(generation, 1);
    assert_eq!(hash, sha256_hex(&staged));
    assert_eq!(summary, "stop passing --force");
    let event: String = fixture
        .engine
        .connect()
        .unwrap()
        .query_row(
            "SELECT event_type FROM skill_events WHERE source = 'evolution_commit'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(event, "applied");
    assert_eq!(
        row(&fixture, "SELECT status FROM evolution_candidates"),
        "promoted"
    );
}

#[test]
fn a_container_era_legacy_path_does_not_block_authoring() {
    let fixture = fixture("legacy-path");
    candidate(&fixture, "FIX");
    // The legacy store remembers the container mount, not the local tree.
    fixture
        .engine
        .connect()
        .unwrap()
        .execute(
            "UPDATE skill_records SET path = '/legacy/skills/alpha/SKILL.md'
              WHERE skill_id = 'alpha__imp_1'",
            [],
        )
        .unwrap();
    // The sweep's index has the file that is actually on disk, under the bare
    // directory id; the legacy store's id carries the lineage suffix.
    let index = rustspace::index::open(&fixture.cfg.index_db).unwrap();
    index
        .execute(
            "INSERT INTO docs (skill_id, name, description, path, content_hash, body)
             VALUES ('alpha', 'alpha', 'alpha skill', ?1, 'seed', '')",
            [fixture.skill_file.to_str().unwrap()],
        )
        .unwrap();
    drop(index);

    let chat = Scripted::new(vec![staged_edit("2. Never pass --force.")]);
    let report =
        evolution_authoring::drain(&fixture.cfg, &chat, &fixture.engine, &fixture.evidence, 10);
    assert_eq!((report.authored, report.staged, report.failed), (1, 1, 0));
    let staged = std::fs::read_to_string(staged_dir(&fixture).join("SKILL.md")).unwrap();
    assert!(staged.contains("without `--force`"), "{staged}");
    assert_eq!(std::fs::read_to_string(&fixture.skill_file).unwrap(), BASE);
}

#[test]
fn apply_refuses_when_the_active_file_changed_after_staging() {
    let fixture = fixture("stale");
    candidate(&fixture, "FIX");
    let chat = Scripted::new(vec![staged_edit("2. Never pass --force.")]);
    evolution_authoring::drain(&fixture.cfg, &chat, &fixture.engine, &fixture.evidence, 10);

    let edited = format!("{BASE}\n3. Someone edited this meanwhile.\n");
    std::fs::write(&fixture.skill_file, &edited).unwrap();
    let action_id = row(&fixture, "SELECT action_id FROM evolution_actions");
    let error =
        evolution_authoring::apply(&fixture.cfg, &fixture.engine, &fixture.evidence, &action_id)
            .expect_err("stale base must be refused");
    assert!(error.contains("refused: base sha256"), "{error}");
    assert_eq!(
        std::fs::read_to_string(&fixture.skill_file).unwrap(),
        edited
    );
    // A refusal is recorded and stays retryable: the file is untouched, the
    // reason is on the row, and `--apply` takes it again.
    assert_eq!(
        row(&fixture, "SELECT commit_status FROM evolution_actions"),
        "failed"
    );
    let reason = row(&fixture, "SELECT failure_reason FROM evolution_actions");
    assert!(reason.contains("refused: base sha256"), "{reason}");
}

#[test]
fn deterministic_names_every_group_it_checks() {
    let target = Target {
        skill_id: "alpha__imp_1".into(),
        name: "alpha".into(),
        file: PathBuf::from("/tmp/alpha/SKILL.md"),
        base: BASE.into(),
        base_sha256: sha256_hex(BASE),
    };
    let intent = json!({"capability": "alpha"});
    let eval = json!({"replay_tasks": []});

    let fenced = format!("```markdown\n{}\n```", BASE);
    let verdict = deterministic(&target, &fenced, &intent, &eval);
    assert!(verdict.failures.contains(&"whole_file_fence".to_string()));
    assert!(
        verdict
            .failures
            .contains(&"frontmatter_missing".to_string())
    );

    let renamed = staged_edit("").replace("name: alpha", "name: beta");
    let verdict = deterministic(&target, &renamed, &intent, &eval);
    assert!(
        verdict
            .failures
            .iter()
            .any(|f| f.starts_with("skill_name_changed")),
        "{:?}",
        verdict.failures
    );

    let dropped = staged_edit("").replace("allowed-tools:\n  - bash\n", "");
    let verdict = deterministic(&target, &dropped, &intent, &eval);
    assert!(
        verdict
            .failures
            .contains(&"frontmatter_key_dropped:allowed-tools".to_string()),
        "{:?}",
        verdict.failures
    );

    let shrunk = "---\nname: alpha\ndescription: a\n---\nx\n";
    let verdict = deterministic(&target, shrunk, &json!({}), &eval);
    assert!(verdict.failures.contains(&"content_shrank".to_string()));
    assert!(
        verdict
            .failures
            .contains(&"missing_intent_spec".to_string())
    );

    let leaked = staged_edit("2. key -----BEGIN RSA PRIVATE KEY-----");
    let verdict = deterministic(&target, &leaked, &intent, &eval);
    assert!(
        verdict
            .failures
            .contains(&"secret_in_proposed_content".to_string())
    );

    let good = staged_edit("2. Never pass --force.");
    let good = good
        .split("*** Begin Evolution Finalization")
        .next()
        .unwrap();
    let verdict = deterministic(&target, good, &intent, &eval);
    assert!(verdict.failures.is_empty(), "{:?}", verdict.failures);
}

#[test]
fn a_reply_that_never_finalizes_is_retried_once_then_leaves_the_candidate_pending() {
    let fixture = fixture("no-finalization");
    candidate(&fixture, "FIX");
    let chat = Scripted::new(vec!["just prose, no block".into(), "still prose".into()]);
    let report =
        evolution_authoring::drain(&fixture.cfg, &chat, &fixture.engine, &fixture.evidence, 10);
    assert_eq!((report.staged, report.failed), (0, 1));
    assert_eq!(chat.calls.load(Ordering::SeqCst), 2, "one recovery attempt");
    assert!(!fixture.dir.join("evolution/staging").exists());
    assert_eq!(
        row(&fixture, "SELECT blocked_reason FROM evolution_candidates"),
        "authoring_failed"
    );
}

#[test]
fn a_candidate_without_an_admission_row_never_reaches_authoring() {
    let fixture = fixture("no-admission");
    candidate(&fixture, "FIX");
    // The row the gate turns on. Gone, the candidate stays pending and the
    // queue does not offer it.
    fixture
        .evidence
        .connect()
        .unwrap()
        .execute("DELETE FROM admission_results", [])
        .unwrap();

    let chat = Scripted::with(vec![Err(EngineError::Model("must not be called".into()))]);
    let report =
        evolution_authoring::drain(&fixture.cfg, &chat, &fixture.engine, &fixture.evidence, 10);
    assert_eq!((report.authored, report.staged, report.failed), (0, 0, 0));
    assert_eq!(chat.calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        row(&fixture, "SELECT status FROM evolution_candidates"),
        "pending"
    );
    assert_eq!(
        row(&fixture, "SELECT blocked_reason FROM evolution_candidates"),
        "awaiting_authoring"
    );
    assert_eq!(count(&fixture, "evolution_actions"), 0);
    assert_eq!(count(&fixture, "validation_results"), 0);
}

/// An orphan sorts first by `created_at`; the queue filters it out, so it does
/// not take the only slot the drain was given.
#[test]
fn an_orphan_does_not_hold_the_only_queue_slot() {
    let fixture = fixture("orphan-slot");
    candidate(&fixture, "FIX");
    fixture
        .evidence
        .connect()
        .unwrap()
        .execute(
            "INSERT INTO evolution_candidates
                (candidate_id, proposed_action, status, admission_id, source_task_ids_json,
                 target_skill_ids_json, decision_id, decision_snapshot_json, merge_key,
                 created_at, updated_at, blocked_reason)
             VALUES ('cand_0', 'FIX', 'pending', 'adm_missing', '[\"task_0\"]',
                     '[\"alpha__imp_1\"]', 'dec_0', '{\"reason_summary\":\"older\"}',
                     'mk_0', '2026-12-05T00:00:00', '2026-12-05T00:00:00',
                     'awaiting_authoring')",
            [],
        )
        .unwrap();

    let chat = Scripted::new(vec![staged_edit("2. Never pass --force.")]);
    let report =
        evolution_authoring::drain(&fixture.cfg, &chat, &fixture.engine, &fixture.evidence, 1);
    assert_eq!((report.authored, report.staged, report.failed), (1, 1, 0));
    assert_eq!(chat.calls.load(Ordering::SeqCst), 1);
    assert_eq!(count(&fixture, "evolution_actions"), 1);
    assert_eq!(
        row(
            &fixture,
            "SELECT status FROM evolution_candidates WHERE candidate_id = 'cand_0'"
        ),
        "pending"
    );
}

#[test]
fn a_declined_authoring_writes_no_action_row() {
    let fixture = fixture("declined");
    candidate(&fixture, "FIX");
    let reply = "*** Begin Evolution Finalization\n\
                 {\"status\": \"failed\", \"reason\": \"the failure is in the tool\"}\n\
                 *** End Evolution Finalization\n";
    let chat = Scripted::new(vec![reply.into(), reply.into()]);
    let report =
        evolution_authoring::drain(&fixture.cfg, &chat, &fixture.engine, &fixture.evidence, 10);
    assert_eq!(report.failed, 1);
    let actions: i64 = fixture
        .evidence
        .connect()
        .unwrap()
        .query_row("SELECT count(*) FROM evolution_actions", [], |r| r.get(0))
        .unwrap();
    assert_eq!(actions, 0);
}

#[test]
fn new_skill_id_matches_the_spec_format_and_is_unique() {
    let id = evolution_authoring::new_skill_id("alpha-variant", 3, "seed");
    let (name, rest) = id.split_once("__v").expect("__v marker");
    assert_eq!(name, "alpha-variant");
    let (generation, uuid) = rest.split_once('_').expect("generation_uuid");
    assert_eq!(generation, "3");
    assert_eq!(uuid.len(), 8, "{id}");
    assert!(uuid.chars().all(|c| c.is_ascii_hexdigit()), "{id}");
    assert_ne!(
        id,
        evolution_authoring::new_skill_id("alpha-variant", 3, "seed")
    );
}

/// The DERIVED reply: a new name, a new body, the finalization contract the
/// deterministic gate asks for.
fn derived_edit(name: &str) -> String {
    format!(
        "---\nname: {name}\ndescription: the alpha variant without --force\n\
         allowed-tools:\n  - bash\n---\n\n# {name}\n\n1. Run the tool.\n\
         2. Never pass `--force`; read the exit code instead.\n\n\
         *** Begin Evolution Finalization\n\
         {{\"status\": \"complete\", \"change_summary\": \"derive a variant without --force\", \
         \"intent_spec\": {{\"capability\": \"run the tool safely\", \
         \"parent_difference\": \"omits --force and checks the exit code\", \
         \"success_criteria\": [\"the tool exits 0\"]}}, \
         \"eval_plan\": {{\"positive_trigger_queries\": [\"run the tool safely\"], \
         \"negative_trigger_queries\": [\"force a rebuild\"], \
         \"replay_tasks\": [], \"judge_policy\": \"manual\", \
         \"success_criteria\": [\"no --force in the command\"]}}, \
         \"runtime_overlay\": null}}\n\
         *** End Evolution Finalization\n"
    )
}

fn capture_contract() -> Value {
    json!({
        "capability": "look up a place name and verify the coordinates",
        "preconditions": ["the geocoding API is reachable"],
        "procedure_refs": ["tool_event:1"],
        "validation_refs": ["tool_event:2"],
        "validation_summary": "a read-back lookup returned the requested place",
        "limitations": ["no evidence for other providers or offline use"],
    })
}

fn captured_edit(name: &str) -> String {
    format!(
        "---\nname: {name}\ndescription: resolve a place name and verify the coordinates\n---\n\n\
         # {name}\n\n1. Query the geocoding API for the place name at most once.\n\
         2. Read the coordinates back with a second lookup and compare.\n\
         3. Report the coordinates only when both lookups agree.\n\n\
         Limits: one provider, online only.\n\n\
         *** Begin Evolution Finalization\n\
         {{\"status\": \"complete\", \"change_summary\": \"capture the validated lookup\", \
         \"intent_spec\": {{\"capability\": \"resolve a place name with one provider\", \
         \"observed_pattern\": \"one lookup plus one read-back agreed\", \
         \"generalization_boundary\": \"one provider, online only\", \
         \"success_criteria\": [\"the read-back matches\"]}}, \
         \"eval_plan\": {{\"positive_trigger_queries\": [\"resolve a place name\"], \
         \"negative_trigger_queries\": [\"batch geocode a country\"], \
         \"replay_tasks\": [], \"judge_policy\": \"manual\", \
         \"success_criteria\": [\"coordinates resolve\"]}}, \
         \"runtime_overlay\": null}}\n\
         *** End Evolution Finalization\n"
    )
}

fn review(outcome: &str) -> String {
    json!({"outcome": outcome, "reasons": ["the body claims more than the evidence"]}).to_string()
}

#[test]
fn derivation_stages_the_parent_files_then_creates_a_new_directory() {
    let fixture = fixture("derived-apply");
    candidate(&fixture, "DERIVED");
    let chat = Scripted::new(vec![derived_edit("alpha-variant")]);
    let report =
        evolution_authoring::drain(&fixture.cfg, &chat, &fixture.engine, &fixture.evidence, 10);
    assert_eq!((report.staged, report.rejected), (1, 0));
    assert_eq!(chat.calls.load(Ordering::SeqCst), 1);

    let dir = staged_dir(&fixture);
    let meta: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("meta.json")).unwrap()).unwrap();
    assert_eq!(meta["action_type"], "DERIVED");
    assert_eq!(meta["create"], true);
    assert_eq!(meta["parent_skill_id"], "alpha__imp_1");
    assert_eq!(meta["generation"], 1);
    let skill_id = meta["skill_id"].as_str().unwrap();
    assert!(skill_id.starts_with("alpha-variant__v1_"), "{skill_id}");
    assert_eq!(
        std::fs::read_to_string(dir.join("files/reference.md")).unwrap(),
        "parent reference\n",
        "the parent's auxiliary files are staged"
    );
    assert_eq!(std::fs::read_to_string(&fixture.skill_file).unwrap(), BASE);

    let action_id = row(&fixture, "SELECT action_id FROM evolution_actions");
    let applied =
        evolution_authoring::apply(&fixture.cfg, &fixture.engine, &fixture.evidence, &action_id)
            .expect("apply");
    assert!(applied.backup.is_none(), "a create has no backup");
    let created = PathBuf::from(&applied.active_path);
    assert_eq!(created.parent().unwrap().file_name().unwrap(), skill_id);
    let body = std::fs::read_to_string(&created).unwrap();
    assert!(body.contains("alpha-variant"), "{body}");
    assert!(
        created.parent().unwrap().join("reference.md").is_file(),
        "parent files land in the new skill"
    );
    assert!(
        created.parent().unwrap().join(".skill_id").is_file(),
        "id sidecar"
    );
    assert_eq!(
        std::fs::read_to_string(&fixture.skill_file).unwrap(),
        BASE,
        "the parent is untouched"
    );

    let (origin, generation, parents) = fixture
        .engine
        .connect()
        .unwrap()
        .query_row(
            "SELECT lineage_origin, lineage_generation, lineage_parent_revision_ids_json
               FROM skill_records WHERE skill_id = ?1",
            [skill_id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(origin, "DERIVED");
    assert_eq!(generation, 1);
    assert_eq!(parents, "[\"alpha__imp_1\"]");
    let parents_in_table: i64 = fixture
        .engine
        .connect()
        .unwrap()
        .query_row(
            "SELECT count(*) FROM skill_lineage_parents WHERE parent_skill_id = 'alpha__imp_1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(parents_in_table, 1);
    assert_eq!(
        row(&fixture, "SELECT status FROM evolution_candidates"),
        "promoted"
    );
}

#[test]
fn a_derived_variant_cannot_reuse_the_parent_name() {
    let fixture = fixture("derived-duplicate");
    candidate(&fixture, "DERIVED");
    let chat = Scripted::new(vec![derived_edit("alpha")]);
    let report =
        evolution_authoring::drain(&fixture.cfg, &chat, &fixture.engine, &fixture.evidence, 10);
    assert_eq!((report.staged, report.rejected), (0, 1));
    let failures: String = fixture
        .evidence
        .connect()
        .unwrap()
        .query_row(
            "SELECT deterministic_failures_json FROM validation_results",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        failures.contains("duplicate_skill_name_parent"),
        "{failures}"
    );
    assert_eq!(
        row(&fixture, "SELECT blocked_reason FROM evolution_candidates"),
        "validation_rejected"
    );
    assert_eq!(count(&fixture, "evolution_actions"), 0);
}

#[test]
fn a_create_refuses_a_target_that_already_exists() {
    let fixture = fixture("create-exists");
    candidate(&fixture, "DERIVED");
    let chat = Scripted::new(vec![derived_edit("alpha-variant")]);
    evolution_authoring::drain(&fixture.cfg, &chat, &fixture.engine, &fixture.evidence, 10);

    let dir = staged_dir(&fixture);
    let meta: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("meta.json")).unwrap()).unwrap();
    let target =
        PathBuf::from(meta["root"].as_str().unwrap()).join(meta["skill_id"].as_str().unwrap());
    std::fs::create_dir_all(&target).unwrap();
    std::fs::write(target.join("SKILL.md"), "someone got here first\n").unwrap();

    let action_id = row(&fixture, "SELECT action_id FROM evolution_actions");
    let error =
        evolution_authoring::apply(&fixture.cfg, &fixture.engine, &fixture.evidence, &action_id)
            .expect_err("an existing target must be refused");
    assert!(error.contains("already exists"), "{error}");
    assert_eq!(
        std::fs::read_to_string(target.join("SKILL.md")).unwrap(),
        "someone got here first\n",
        "the refusal overwrites nothing"
    );
    assert_eq!(
        row(&fixture, "SELECT commit_status FROM evolution_actions"),
        "failed"
    );
    let reason = row(&fixture, "SELECT failure_reason FROM evolution_actions");
    assert!(reason.contains("already exists"), "{reason}");
}

/// A curated root in deployment is mounted read-only; the worst the test can do
/// is take the write bit away, which the probe sees the same way.
fn read_only(dir: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o555)).unwrap();
}

fn writable(dir: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn a_derived_skill_lands_in_the_evolved_tree_beside_a_read_only_parent() {
    let fixture = fixture("derived-evolved");
    candidate(&fixture, "DERIVED");
    let chat = Scripted::new(vec![derived_edit("alpha-variant")]);
    evolution_authoring::drain(&fixture.cfg, &chat, &fixture.engine, &fixture.evidence, 10);

    let parent_root = fixture.cfg.skill_dirs[0].clone();
    let parent_dir = fixture.skill_file.parent().unwrap().to_path_buf();
    read_only(&parent_dir);
    read_only(&parent_root);

    let action_id = row(&fixture, "SELECT action_id FROM evolution_actions");
    let applied =
        evolution_authoring::apply(&fixture.cfg, &fixture.engine, &fixture.evidence, &action_id)
            .expect("a create writes into the evolved tree");
    writable(&parent_root);
    writable(&parent_dir);

    assert!(
        applied.active_path.starts_with(&fixture.cfg.evolved_dir),
        "{}",
        applied.active_path.display()
    );
    assert!(applied.active_path.is_file());
    assert_eq!(
        row(&fixture, "SELECT commit_status FROM evolution_actions"),
        "committed"
    );
    assert_eq!(
        row(
            &fixture,
            "SELECT COALESCE(failure_reason, '') FROM evolution_actions"
        ),
        "",
        "a clean apply leaves no failure behind"
    );

    // Ownership: the directory and the file belong to the process that created
    // them, so the service can rewrite what it wrote.
    use std::os::unix::fs::MetadataExt;
    let owner = std::fs::metadata(&fixture.skill_file).unwrap().uid();
    assert_eq!(
        std::fs::metadata(applied.active_path.parent().unwrap())
            .unwrap()
            .uid(),
        owner
    );
    assert_eq!(
        std::fs::metadata(&applied.active_path).unwrap().uid(),
        owner
    );
}

#[test]
fn a_fix_in_a_read_only_root_says_so_and_retries_after_the_cause_is_gone() {
    let fixture = fixture("fix-read-only");
    candidate(&fixture, "FIX");
    let chat = Scripted::new(vec![staged_edit("2. Never pass --force.")]);
    evolution_authoring::drain(&fixture.cfg, &chat, &fixture.engine, &fixture.evidence, 10);
    let action_id = row(&fixture, "SELECT action_id FROM evolution_actions");
    let skill_dir = fixture.skill_file.parent().unwrap().to_path_buf();

    read_only(&skill_dir);
    let error =
        evolution_authoring::apply(&fixture.cfg, &fixture.engine, &fixture.evidence, &action_id)
            .expect_err("a read-only root cannot be rewritten");
    assert!(error.contains("read-only"), "{error}");
    assert!(
        error.contains(&skill_dir.display().to_string()),
        "the error names the path: {error}"
    );
    assert_eq!(
        row(&fixture, "SELECT commit_status FROM evolution_actions"),
        "failed"
    );
    assert!(
        row(
            &fixture,
            "SELECT COALESCE(failure_reason, '') FROM evolution_actions"
        )
        .contains("read-only")
    );
    assert_eq!(std::fs::read_to_string(&fixture.skill_file).unwrap(), BASE);

    // The same action applies once the cause is gone: `failed` is retryable.
    writable(&skill_dir);
    let applied =
        evolution_authoring::apply(&fixture.cfg, &fixture.engine, &fixture.evidence, &action_id)
            .expect("a failed action is retried");
    assert!(
        std::fs::read_to_string(&fixture.skill_file)
            .unwrap()
            .contains("without `--force`")
    );
    assert_eq!(applied.generation, 1);
    assert_eq!(
        row(&fixture, "SELECT commit_status FROM evolution_actions"),
        "committed"
    );
}

fn staged_meta(fixture: &Fixture) -> Value {
    serde_json::from_str(&std::fs::read_to_string(staged_dir(fixture).join("meta.json")).unwrap())
        .unwrap()
}

/// Make the bookkeeping fail exactly where a partial commit leaves its traces:
/// `finish` writes `committed`, so a trigger there fails only that last step.
fn break_finish(fixture: &Fixture, on: bool) {
    let sql = if on {
        "CREATE TRIGGER ss_finish_boom BEFORE UPDATE ON evolution_actions
          WHEN NEW.commit_status = 'committed'
          BEGIN SELECT RAISE(ABORT, 'boom'); END"
    } else {
        "DROP TRIGGER ss_finish_boom"
    };
    fixture
        .evidence
        .connect()
        .unwrap()
        .execute_batch(sql)
        .unwrap();
}

#[test]
fn a_retry_after_a_failed_finish_completes_the_create() {
    let fixture = fixture("create-retry");
    candidate(&fixture, "DERIVED");
    let chat = Scripted::new(vec![derived_edit("alpha-variant")]);
    evolution_authoring::drain(&fixture.cfg, &chat, &fixture.engine, &fixture.evidence, 10);
    let action_id = row(&fixture, "SELECT action_id FROM evolution_actions");
    let at = "SELECT COALESCE(failure_reason, '') FROM evolution_actions";

    break_finish(&fixture, true);
    let error =
        evolution_authoring::apply(&fixture.cfg, &fixture.engine, &fixture.evidence, &action_id)
            .expect_err("the bookkeeping fails");
    assert!(error.contains("bookkeeping failed"), "{error}");
    assert_eq!(
        row(&fixture, "SELECT commit_status FROM evolution_actions"),
        "failed"
    );
    assert!(row(&fixture, at).contains("bookkeeping failed"));

    break_finish(&fixture, false);
    let applied =
        evolution_authoring::apply(&fixture.cfg, &fixture.engine, &fixture.evidence, &action_id)
            .expect("the retry finishes what the first attempt wrote");
    assert_eq!(
        row(&fixture, "SELECT commit_status FROM evolution_actions"),
        "committed"
    );
    assert_eq!(row(&fixture, at), "", "a committed action has no failure");
    assert!(applied.active_path.is_file());
    let records: i64 = fixture
        .engine
        .connect()
        .unwrap()
        .query_row("SELECT count(*) FROM skill_records", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        records, 2,
        "the retry adds no second record: alpha plus the new skill"
    );
    let (generation, action): (i64, String) = fixture
        .engine
        .connect()
        .unwrap()
        .query_row(
            "SELECT lineage_generation, lineage_evolution_action_id
               FROM skill_records WHERE skill_id = ?1",
            [applied.skill_id.as_str()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(generation, 1, "the record was created once");
    assert_eq!(action, action_id);
}

#[test]
fn a_retry_after_a_failed_finish_completes_the_rewrite() {
    let fixture = fixture("rewrite-retry");
    candidate(&fixture, "FIX");
    let chat = Scripted::new(vec![staged_edit("2. Never pass --force.")]);
    evolution_authoring::drain(&fixture.cfg, &chat, &fixture.engine, &fixture.evidence, 10);
    let action_id = row(&fixture, "SELECT action_id FROM evolution_actions");

    break_finish(&fixture, true);
    let error =
        evolution_authoring::apply(&fixture.cfg, &fixture.engine, &fixture.evidence, &action_id)
            .expect_err("the bookkeeping fails");
    assert!(error.contains("bookkeeping failed"), "{error}");
    assert!(
        std::fs::read_to_string(&fixture.skill_file)
            .unwrap()
            .contains("without `--force`")
    );

    break_finish(&fixture, false);
    let applied =
        evolution_authoring::apply(&fixture.cfg, &fixture.engine, &fixture.evidence, &action_id)
            .expect("the retry finishes the write it already made");
    assert_eq!(
        row(&fixture, "SELECT commit_status FROM evolution_actions"),
        "committed"
    );
    assert_eq!(applied.generation, 1, "the lineage was bumped once");
    assert!(applied.backup.is_some(), "the retry keeps the backup");
}

#[test]
fn a_foreign_target_keeps_the_first_failure_reason() {
    let fixture = fixture("create-foreign");
    candidate(&fixture, "DERIVED");
    let chat = Scripted::new(vec![derived_edit("alpha-variant")]);
    evolution_authoring::drain(&fixture.cfg, &chat, &fixture.engine, &fixture.evidence, 10);
    let action_id = row(&fixture, "SELECT action_id FROM evolution_actions");
    let skill_id = staged_meta(&fixture)["skill_id"]
        .as_str()
        .unwrap()
        .to_string();
    let target = fixture.cfg.evolved_dir.join(&skill_id);
    std::fs::create_dir_all(&target).unwrap();
    std::fs::write(target.join("SKILL.md"), "someone got here first\n").unwrap();
    fixture
        .evidence
        .connect()
        .unwrap()
        .execute(
            "UPDATE evolution_actions
                SET commit_status = 'failed', failure_reason = 'created it but bookkeeping failed: boom'",
            [],
        )
        .unwrap();

    let error =
        evolution_authoring::apply(&fixture.cfg, &fixture.engine, &fixture.evidence, &action_id)
            .expect_err("a foreign directory is never overwritten");
    assert!(
        error.contains("already exists with other content"),
        "{error}"
    );
    assert_eq!(
        std::fs::read_to_string(target.join("SKILL.md")).unwrap(),
        "someone got here first\n"
    );
    let reason = row(
        &fixture,
        "SELECT COALESCE(failure_reason, '') FROM evolution_actions",
    );
    assert!(
        reason.contains("bookkeeping failed"),
        "the first cause survives the retry: {reason}"
    );
}

#[test]
fn a_committing_action_is_retried() {
    let fixture = fixture("committing");
    candidate(&fixture, "FIX");
    let chat = Scripted::new(vec![staged_edit("2. Never pass --force.")]);
    evolution_authoring::drain(&fixture.cfg, &chat, &fixture.engine, &fixture.evidence, 10);
    let action_id = row(&fixture, "SELECT action_id FROM evolution_actions");
    // A process that died after setting `committing` leaves the row there.
    fixture
        .evidence
        .connect()
        .unwrap()
        .execute(
            "UPDATE evolution_actions SET commit_status = 'committing'",
            [],
        )
        .unwrap();

    let applied =
        evolution_authoring::apply(&fixture.cfg, &fixture.engine, &fixture.evidence, &action_id)
            .expect("a committing action is retryable");
    assert_eq!(
        row(&fixture, "SELECT commit_status FROM evolution_actions"),
        "committed"
    );
    assert!(
        std::fs::read_to_string(&fixture.skill_file)
            .unwrap()
            .contains("without `--force`")
    );
    assert_eq!(applied.generation, 1);
}

#[test]
fn a_retry_clears_the_orphan_work_directory() {
    let fixture = fixture("orphan-work");
    candidate(&fixture, "DERIVED");
    let chat = Scripted::new(vec![derived_edit("alpha-variant")]);
    evolution_authoring::drain(&fixture.cfg, &chat, &fixture.engine, &fixture.evidence, 10);
    let action_id = row(&fixture, "SELECT action_id FROM evolution_actions");
    let skill_id = staged_meta(&fixture)["skill_id"]
        .as_str()
        .unwrap()
        .to_string();
    let orphan = fixture
        .cfg
        .evolved_dir
        .join(format!(".ss-evolve-{skill_id}-20200101T000000Z"));
    std::fs::create_dir_all(&orphan).unwrap();
    std::fs::write(orphan.join("SKILL.md"), "junk\n").unwrap();

    let applied =
        evolution_authoring::apply(&fixture.cfg, &fixture.engine, &fixture.evidence, &action_id)
            .expect("create");
    assert!(!orphan.exists(), "the orphaned work directory is gone");
    assert!(applied.active_path.is_file());
    assert_eq!(
        row(&fixture, "SELECT commit_status FROM evolution_actions"),
        "committed"
    );
}

#[test]
fn the_index_sweeps_a_skill_evolution_created() {
    let fixture = fixture("derived-indexed");
    candidate(&fixture, "DERIVED");
    let chat = Scripted::new(vec![derived_edit("alpha-variant")]);
    evolution_authoring::drain(&fixture.cfg, &chat, &fixture.engine, &fixture.evidence, 10);
    let action_id = row(&fixture, "SELECT action_id FROM evolution_actions");
    let applied =
        evolution_authoring::apply(&fixture.cfg, &fixture.engine, &fixture.evidence, &action_id)
            .expect("create");

    let mut conn = rustspace::index::open(&fixture.cfg.index_db).unwrap();
    rustspace::index::rebuild(&fixture.cfg, &mut conn).unwrap();
    let (indexed_id, indexed_name): (String, String) = conn
        .query_row(
            "SELECT skill_id, name FROM docs WHERE path = ?1",
            [applied.active_path.to_str().unwrap()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("the evolved tree is one of the swept roots");
    assert!(!indexed_id.is_empty());
    assert_eq!(indexed_name, "alpha-variant");
}

#[test]
fn captured_stages_then_applies_only_after_the_reviewer_approves() {
    let fixture = fixture("captured-apply");
    candidate_with(&fixture, "CAPTURED", &capture_contract(), true, &[]);
    let chat = Scripted::new(vec![captured_edit("geocode-lookup"), review("approve")]);
    let report =
        evolution_authoring::drain(&fixture.cfg, &chat, &fixture.engine, &fixture.evidence, 10);
    assert_eq!((report.staged, report.rejected), (1, 0));
    assert_eq!(chat.calls.load(Ordering::SeqCst), 2, "authoring + review");

    assert_eq!(
        row(&fixture, "SELECT outcome FROM validation_results"),
        "approve"
    );
    let warnings: String = fixture
        .evidence
        .connect()
        .unwrap()
        .query_row(
            "SELECT semantic_warnings_json FROM validation_results",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(warnings.contains("capture:semantic:approve"), "{warnings}");

    let action_id = row(&fixture, "SELECT action_id FROM evolution_actions");
    let applied =
        evolution_authoring::apply(&fixture.cfg, &fixture.engine, &fixture.evidence, &action_id)
            .expect("approved CAPTURED applies");
    assert!(applied.backup.is_none());
    let dir = applied.active_path.parent().unwrap().to_path_buf();
    assert!(
        applied
            .active_path
            .parent()
            .unwrap()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("geocode-lookup__v0_"),
        "{}",
        applied.active_path.display()
    );
    assert!(dir.join("SKILL.md").is_file());

    let (origin, generation) = fixture
        .engine
        .connect()
        .unwrap()
        .query_row(
            "SELECT lineage_origin, lineage_generation FROM skill_records WHERE skill_id = ?1",
            [&applied.skill_id],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
        )
        .unwrap();
    assert_eq!(origin, "CAPTURED");
    assert_eq!(generation, 0);
    assert_eq!(
        row(&fixture, "SELECT status FROM evolution_candidates"),
        "promoted"
    );
}

#[test]
fn a_captured_rejection_from_the_reviewer_leaves_nothing_applicable() {
    let fixture = fixture("captured-reject");
    candidate_with(&fixture, "CAPTURED", &capture_contract(), true, &[]);
    let chat = Scripted::new(vec![captured_edit("geocode-lookup"), review("reject")]);
    let report =
        evolution_authoring::drain(&fixture.cfg, &chat, &fixture.engine, &fixture.evidence, 10);
    assert_eq!((report.staged, report.rejected), (0, 1));
    assert_eq!(
        row(&fixture, "SELECT outcome FROM validation_results"),
        "reject"
    );
    assert_eq!(
        row(&fixture, "SELECT blocked_reason FROM evolution_candidates"),
        "semantic_rejected"
    );
    assert_eq!(count(&fixture, "evolution_actions"), 0);
    assert!(
        evolution_authoring::staged_actions(&fixture.evidence)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn an_unavailable_reviewer_stages_the_capture_but_apply_refuses_it() {
    let fixture = fixture("captured-unavailable");
    candidate_with(&fixture, "CAPTURED", &capture_contract(), true, &[]);
    let chat = Scripted::with(vec![
        Ok(captured_edit("geocode-lookup")),
        Err(EngineError::Http(401, "no key".into())),
    ]);
    let report =
        evolution_authoring::drain(&fixture.cfg, &chat, &fixture.engine, &fixture.evidence, 10);
    assert_eq!((report.staged, report.rejected), (1, 0));
    assert_eq!(
        row(&fixture, "SELECT outcome FROM validation_results"),
        "needs_human_review",
        "not configured is not an approval"
    );
    let action_id = row(&fixture, "SELECT action_id FROM evolution_actions");
    let error =
        evolution_authoring::apply(&fixture.cfg, &fixture.engine, &fixture.evidence, &action_id)
            .expect_err("no approval, no commit");
    assert!(error.contains("approving semantic review"), "{error}");
    let meta: Value = serde_json::from_str(
        &std::fs::read_to_string(staged_dir(&fixture).join("meta.json")).unwrap(),
    )
    .unwrap();
    assert!(
        !PathBuf::from(meta["root"].as_str().unwrap())
            .join(meta["skill_id"].as_str().unwrap())
            .exists(),
        "nothing was created"
    );
}

#[test]
fn a_captured_proposal_needs_its_source_validation() {
    let fixture = fixture("captured-unvalidated");
    candidate_with(&fixture, "CAPTURED", &capture_contract(), false, &[]);
    let chat = Scripted::new(vec![]);
    let report =
        evolution_authoring::drain(&fixture.cfg, &chat, &fixture.engine, &fixture.evidence, 10);
    assert_eq!(report.rejected, 1);
    assert_eq!(chat.calls.load(Ordering::SeqCst), 0, "no model call");
    assert_eq!(
        row(&fixture, "SELECT blocked_reason FROM evolution_candidates"),
        "captured_source_validation_not_admitted"
    );
}

fn count(fixture: &Fixture, table: &str) -> i64 {
    fixture
        .evidence
        .connect()
        .unwrap()
        .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

// ---------------------------------------------------------------------------
// `evolve --admit`: the §10 re-admission that makes DERIVED/CAPTURED reachable
// ---------------------------------------------------------------------------

/// The shape intake leaves while provisional evolution is off: a pending
/// candidate parked at `admission_candidate` with a `candidate` admission row.
fn parked(
    fixture: &Fixture,
    action: &str,
    contract: &Value,
    summary: &str,
    divergence: &str,
    targets: &[&str],
    refs: &[&str],
) {
    candidate_with(fixture, action, contract, false, targets);
    let conn = fixture.evidence.connect().unwrap();
    conn.execute_batch(
        "UPDATE admission_results
            SET outcome = 'candidate',
                warnings_json = '[\"provisional_evolution_disabled\"]';
         UPDATE decision_rationales SET candidate_policy = 'candidate';",
    )
    .unwrap();
    conn.execute(
        "UPDATE decision_rationales SET reason_summary = ?1",
        [summary],
    )
    .unwrap();
    conn.execute(
        "UPDATE evolution_candidates
            SET blocked_reason = 'admission_candidate', evidence_refs_json = ?1,
                decision_snapshot_json =
                    json_set(decision_snapshot_json, '$.divergence', ?2)",
        rusqlite::params![json!(refs).to_string(), divergence],
    )
    .unwrap();
    conn.execute(
        "INSERT OR IGNORE INTO resource_refs
            (ref_id, ref_type, producer, created_at, reliability, role,
             metadata_json, first_event_id, last_event_id,
             first_seen_watermark, last_seen_watermark)
         VALUES ('skill_file:alpha__imp_1:abc', 'skill_file', 'packet',
                 '2026-12-06T00:00:00', 'high', 'evidence',
                 '{\"skill_id\":\"alpha__imp_1\"}', '', '', 0, 0)",
        [],
    )
    .unwrap();
}

fn latest_admission(fixture: &Fixture, column: &str) -> String {
    fixture
        .evidence
        .connect()
        .unwrap()
        .query_row(
            &format!(
                "SELECT {column} || '' FROM admission_results
                  ORDER BY rowid DESC LIMIT 1"
            ),
            [],
            |r| r.get(0),
        )
        .unwrap()
}

#[test]
fn a_derived_candidate_is_admitted_then_stages_a_variant() {
    let fixture = fixture("admit-derived");
    parked(
        &fixture,
        "DERIVED",
        &json!({}),
        "split the release workflow out as a variant without --force",
        "adds a manual-release path the parent lacks",
        &["alpha__imp_1"],
        &["analysis:task_1", "skill_file:alpha__imp_1:abc"],
    );
    let report =
        rustspace::evolution_triage::admit(&fixture.engine, &fixture.evidence, "all", false)
            .expect("admit runs");
    assert_eq!(
        (report.selected, report.admitted, report.refused),
        (1, 1, 0)
    );
    assert_eq!(
        row(&fixture, "SELECT blocked_reason FROM evolution_candidates"),
        "awaiting_authoring"
    );
    assert_eq!(latest_admission(&fixture, "outcome"), "direct");
    assert_eq!(latest_admission(&fixture, "reviewed_by"), "rule");

    let chat = Scripted::new(vec![derived_edit("alpha-variant")]);
    let drain =
        evolution_authoring::drain(&fixture.cfg, &chat, &fixture.engine, &fixture.evidence, 10);
    assert_eq!((drain.staged, drain.rejected), (1, 0));
    let meta: Value = serde_json::from_str(
        &std::fs::read_to_string(staged_dir(&fixture).join("meta.json")).unwrap(),
    )
    .unwrap();
    assert!(
        meta["skill_id"]
            .as_str()
            .unwrap()
            .starts_with("alpha-variant__v1_"),
        "{}",
        meta["skill_id"]
    );
}

#[test]
fn a_derived_candidate_without_divergence_evidence_stays_parked() {
    let fixture = fixture("admit-derived-flat");
    parked(
        &fixture,
        "DERIVED",
        &json!({}),
        "keep passing --force in the release workflow",
        "",
        &["alpha__imp_1"],
        &["analysis:task_1", "skill_file:alpha__imp_1:abc"],
    );
    let report =
        rustspace::evolution_triage::admit(&fixture.engine, &fixture.evidence, "all", false)
            .expect("admit runs");
    assert_eq!((report.admitted, report.refused), (0, 1));
    assert_eq!(latest_admission(&fixture, "outcome"), "candidate");
    let warnings = latest_admission(&fixture, "warnings_json");
    assert!(warnings.contains("no_derived_divergence"), "{warnings}");
    assert!(
        warnings.contains("single_observation_allowed"),
        "{warnings}"
    );
    assert_eq!(
        row(&fixture, "SELECT blocked_reason FROM evolution_candidates"),
        "awaiting_divergence_evidence"
    );
    let chat = Scripted::new(vec![]);
    evolution_authoring::drain(&fixture.cfg, &chat, &fixture.engine, &fixture.evidence, 10);
    assert_eq!(chat.calls.load(Ordering::SeqCst), 0, "nothing to author");
}

#[test]
fn a_captured_candidate_needs_an_attestation_and_records_it_as_manual() {
    let fixture = fixture("admit-captured-manual");
    let contract = json!({
        "capability": "look up a place name and verify the coordinates",
        "validation_summary": "a read-back lookup returned the requested place",
    });
    parked(
        &fixture,
        "CAPTURED",
        &contract,
        "capture the validated lookup workflow",
        "",
        &[],
        &["analysis:task_1"],
    );

    // No source refs and no attestation: parked, with a reason row.
    let refused =
        rustspace::evolution_triage::admit(&fixture.engine, &fixture.evidence, "all", false)
            .expect("admit runs");
    assert_eq!((refused.admitted, refused.refused), (0, 1));
    assert_eq!(
        row(&fixture, "SELECT blocked_reason FROM evolution_candidates"),
        "captured_source_validation_not_admitted"
    );
    assert_eq!(latest_admission(&fixture, "outcome"), "reject");
    assert!(
        latest_admission(&fixture, "hard_failures_json")
            .contains("captured_source_validation_not_admitted"),
        "{}",
        latest_admission(&fixture, "hard_failures_json")
    );

    // The operator attests the source: admitted, recorded as manual.
    let admitted =
        rustspace::evolution_triage::admit(&fixture.engine, &fixture.evidence, "all", true)
            .expect("admit runs");
    assert_eq!((admitted.admitted, admitted.refused), (1, 0));
    assert_eq!(
        row(&fixture, "SELECT blocked_reason FROM evolution_candidates"),
        "awaiting_authoring"
    );
    assert_eq!(latest_admission(&fixture, "outcome"), "direct");
    assert_eq!(latest_admission(&fixture, "reviewed_by"), "manual");
    assert_eq!(latest_admission(&fixture, "source_validation_passed"), "1");
    assert!(
        latest_admission(&fixture, "warnings_json").contains("source_validation=manual"),
        "{}",
        latest_admission(&fixture, "warnings_json")
    );

    // The normal drain authors and stages it; the hard semantic gate still runs.
    let chat = Scripted::new(vec![captured_edit("geocode-lookup"), review("approve")]);
    let drain =
        evolution_authoring::drain(&fixture.cfg, &chat, &fixture.engine, &fixture.evidence, 10);
    assert_eq!((drain.staged, drain.rejected), (1, 0));
    assert_eq!(chat.calls.load(Ordering::SeqCst), 2, "authoring + review");
    assert_eq!(
        row(&fixture, "SELECT outcome FROM validation_results"),
        "approve"
    );
    assert!(
        row(
            &fixture,
            "SELECT semantic_warnings_json FROM validation_results"
        )
        .contains("capture:semantic:approve")
    );
}

/// Intake parks a CAPTURED proposal whose contract is complete but cites no
/// source refs; the operator's `--source-validated` attestation admits it and
/// the normal drain still runs the semantic gate.
#[test]
fn a_captured_proposal_without_source_refs_parks_for_manual_admission() {
    let fixture = fixture("captured-park-admit");
    fixture
        .engine
        .connect()
        .unwrap()
        .execute(
            "INSERT INTO execution_analyses
                (task_id, timestamp, task_completed, execution_note,
                 candidate_for_evolution, evolution_suggestions, analyzed_by, analyzed_at)
             VALUES ('task_1', '2026-12-06T00:00:02', 1,
                     'the geocode lookup answered and the read-back matched',
                     1, ?1, ?2, '2026-12-06T00:00:03')",
            [
                json!([{
                    "type": "captured",
                    "target_skills": [],
                    "target_skill": "",
                    "category": "workflow",
                    "local_category_path": "workflow/geocode",
                    "direction": "capture the validated geocode lookup",
                    "capture_contract": {
                        "capability": "look up a place name and verify the coordinates",
                        "validation_summary": "a read-back lookup returned the requested place"
                    }
                }])
                .to_string(),
                ANALYZER.to_string(),
            ],
        )
        .unwrap();

    let intake = rustspace::evolution::drain_task(&fixture.engine, &fixture.evidence, "task_1");
    assert_eq!(
        (intake.candidates, intake.rejected),
        (1, 0),
        "parked, not rejected"
    );
    assert_eq!(
        row(&fixture, "SELECT blocked_reason FROM evolution_candidates"),
        "captured_source_validation_not_admitted"
    );
    assert_eq!(latest_admission(&fixture, "outcome"), "candidate");
    let hard = latest_admission(&fixture, "hard_failures_json");
    assert!(hard.contains("missing_procedure_refs"), "{hard}");
    assert!(hard.contains("missing_validation_refs"), "{hard}");

    // No attestation yet: the candidate stays parked and nothing is authored.
    let refused =
        rustspace::evolution_triage::admit(&fixture.engine, &fixture.evidence, "all", false)
            .expect("admit runs");
    assert_eq!((refused.admitted, refused.refused), (0, 1));
    assert_eq!(
        row(&fixture, "SELECT blocked_reason FROM evolution_candidates"),
        "captured_source_validation_not_admitted"
    );

    // The operator attests the source: admitted as manual, awaiting authoring.
    let admitted =
        rustspace::evolution_triage::admit(&fixture.engine, &fixture.evidence, "all", true)
            .expect("admit runs");
    assert_eq!((admitted.admitted, admitted.refused), (1, 0));
    assert_eq!(
        row(&fixture, "SELECT blocked_reason FROM evolution_candidates"),
        "awaiting_authoring"
    );
    assert_eq!(latest_admission(&fixture, "reviewed_by"), "manual");

    let chat = Scripted::new(vec![captured_edit("geocode-lookup"), review("approve")]);
    let drain =
        evolution_authoring::drain(&fixture.cfg, &chat, &fixture.engine, &fixture.evidence, 10);
    assert_eq!((drain.staged, drain.rejected), (1, 0));
    assert_eq!(
        chat.calls.load(Ordering::SeqCst),
        2,
        "authoring + semantic review"
    );
    assert!(
        row(
            &fixture,
            "SELECT semantic_warnings_json FROM validation_results"
        )
        .contains("capture:semantic:approve")
    );
}

#[test]
fn an_unknown_derived_parent_is_refused_at_admission() {
    let fixture = fixture("admit-derived-ghost");
    parked(
        &fixture,
        "DERIVED",
        &json!({}),
        "split out a variant of a skill that does not exist",
        "narrows the parent to a single host",
        &["ghost__imp_9"],
        &["analysis:task_1", "skill_file:ghost__imp_9:abc"],
    );
    let report =
        rustspace::evolution_triage::admit(&fixture.engine, &fixture.evidence, "all", false)
            .expect("admit runs");
    assert_eq!(report.refused, 1);
    assert!(
        latest_admission(&fixture, "hard_failures_json")
            .contains("unknown_parent_skill:ghost__imp_9"),
        "{}",
        latest_admission(&fixture, "hard_failures_json")
    );
    assert_eq!(
        row(&fixture, "SELECT blocked_reason FROM evolution_candidates"),
        "admission_rejected"
    );
}
