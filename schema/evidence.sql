-- evidence.db schema, dumped from the live evolution store
-- (/data/rustspace/evidence.db, `.schema`). Definitions are verbatim;
-- the only change is the `IF NOT EXISTS` guard on every CREATE. `sqlite_sequence`
-- is omitted: SQLite creates it with the first AUTOINCREMENT table.
CREATE TABLE IF NOT EXISTS evidence_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    event_id TEXT NOT NULL UNIQUE,
    event_type TEXT NOT NULL,
    producer TEXT NOT NULL,
    created_at TEXT NOT NULL,
    session_id TEXT,
    task_id TEXT,
    parent_task_id TEXT,
    turn_id TEXT,
    agent_id TEXT,
    severity TEXT NOT NULL DEFAULT 'info',
    idempotency_key TEXT NOT NULL UNIQUE,
    metadata_json TEXT NOT NULL DEFAULT '{}'
);
CREATE TABLE IF NOT EXISTS resource_refs (
    ref_id TEXT PRIMARY KEY,
    ref_type TEXT NOT NULL,
    uri TEXT,
    session_id TEXT,
    task_id TEXT,
    parent_task_id TEXT,
    turn_id TEXT,
    agent_id TEXT,
    producer TEXT NOT NULL,
    created_at TEXT NOT NULL,
    reliability TEXT NOT NULL,
    role TEXT NOT NULL,
    content_hash TEXT,
    preview TEXT NOT NULL DEFAULT '',
    metadata_json TEXT NOT NULL DEFAULT '{}',
    contains_secret INTEGER NOT NULL DEFAULT 0,
    first_event_id TEXT NOT NULL,
    last_event_id TEXT NOT NULL,
    first_seen_watermark INTEGER NOT NULL,
    last_seen_watermark INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS resource_ref_observations (
    ref_id TEXT NOT NULL,
    watermark INTEGER NOT NULL,
    event_id TEXT NOT NULL,
    ref_type TEXT NOT NULL,
    uri TEXT,
    session_id TEXT,
    task_id TEXT,
    parent_task_id TEXT,
    turn_id TEXT,
    agent_id TEXT,
    producer TEXT NOT NULL,
    created_at TEXT NOT NULL,
    content_hash TEXT,
    preview TEXT NOT NULL DEFAULT '',
    metadata_json TEXT NOT NULL DEFAULT '{}',
    reliability TEXT NOT NULL,
    role TEXT NOT NULL,
    raw_backrefs_json TEXT NOT NULL DEFAULT '[]',
    contains_secret INTEGER NOT NULL DEFAULT 0,
    observed_at TEXT NOT NULL,
    PRIMARY KEY (ref_id, watermark)
);
CREATE TABLE IF NOT EXISTS resource_ref_links (
    derived_ref_id TEXT NOT NULL,
    raw_ref_id TEXT NOT NULL,
    link_type TEXT NOT NULL DEFAULT 'derived_from',
    metadata_json TEXT NOT NULL DEFAULT '{}',
    PRIMARY KEY (derived_ref_id, raw_ref_id, link_type)
);
CREATE INDEX IF NOT EXISTS idx_resource_refs_scope_type_watermark
  ON resource_refs(session_id, task_id, ref_type, first_seen_watermark, last_seen_watermark);
CREATE INDEX IF NOT EXISTS idx_resource_refs_type_watermark
  ON resource_refs(ref_type, first_seen_watermark, last_seen_watermark);
CREATE INDEX IF NOT EXISTS idx_resource_refs_agent_task
  ON resource_refs(session_id, agent_id, task_id, ref_type);
CREATE INDEX IF NOT EXISTS idx_resource_refs_parent_task
  ON resource_refs(session_id, parent_task_id, ref_type, first_seen_watermark, last_seen_watermark);
CREATE INDEX IF NOT EXISTS idx_resource_ref_observations_ref_watermark
  ON resource_ref_observations(ref_id, watermark);
CREATE INDEX IF NOT EXISTS idx_evidence_events_scope_type_id
  ON evidence_events(session_id, task_id, event_type, id);
CREATE INDEX IF NOT EXISTS idx_resource_ref_links_raw
  ON resource_ref_links(raw_ref_id);
CREATE TABLE IF NOT EXISTS evidence_packets (
    packet_id TEXT PRIMARY KEY,
    trigger_job_id TEXT NOT NULL,
    packet_type TEXT NOT NULL,
    profile_name TEXT NOT NULL,
    subprofile TEXT NOT NULL,
    manifest_watermark INTEGER NOT NULL,
    build_status TEXT NOT NULL,
    redaction_status TEXT NOT NULL,
    missing_ref_types_json TEXT NOT NULL DEFAULT '[]',
    packet_json TEXT NOT NULL,
    packet_ref_id TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_evidence_packets_trigger
  ON evidence_packets(trigger_job_id, packet_type, manifest_watermark);
CREATE TABLE IF NOT EXISTS decision_rationales (
    decision_id TEXT PRIMARY KEY,
    trigger_job_id TEXT NOT NULL,
    packet_id TEXT NOT NULL,
    proposed_action TEXT NOT NULL,
    candidate_policy TEXT NOT NULL,
    target_skill_ids_json TEXT NOT NULL DEFAULT '[]',
    reason_summary TEXT NOT NULL DEFAULT '',
    reason_tags_json TEXT NOT NULL DEFAULT '[]',
    confidence REAL NOT NULL DEFAULT 0.0,
    risks_json TEXT NOT NULL DEFAULT '[]',
    source_analysis_id TEXT,
    noop_reason TEXT,
    analyzed_by TEXT NOT NULL DEFAULT '',
    proposal_contract_json TEXT NOT NULL DEFAULT '{}',
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_decision_rationales_trigger
  ON decision_rationales(trigger_job_id, packet_id, created_at);
CREATE TABLE IF NOT EXISTS decision_evidence_claims (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    decision_id TEXT NOT NULL,
    claim TEXT NOT NULL,
    refs_json TEXT NOT NULL DEFAULT '[]',
    confidence TEXT NOT NULL DEFAULT 'low'
);
CREATE INDEX IF NOT EXISTS idx_decision_claims_decision
  ON decision_evidence_claims(decision_id);
CREATE TABLE IF NOT EXISTS admission_results (
    admission_id TEXT PRIMARY KEY,
    decision_id TEXT NOT NULL,
    packet_id TEXT NOT NULL,
    outcome TEXT NOT NULL,
    hard_failures_json TEXT NOT NULL DEFAULT '[]',
    warnings_json TEXT NOT NULL DEFAULT '[]',
    required_refs_checked_json TEXT NOT NULL DEFAULT '[]',
    source_validation_passed INTEGER NOT NULL DEFAULT 0,
    reviewed_by TEXT NOT NULL DEFAULT 'rule',
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_admission_results_decision
  ON admission_results(decision_id, packet_id, created_at);
CREATE TABLE IF NOT EXISTS validation_results (
    validation_id TEXT PRIMARY KEY,
    authoring_id TEXT NOT NULL,
    decision_id TEXT NOT NULL,
    packet_id TEXT NOT NULL,
    outcome TEXT NOT NULL,
    deterministic_failures_json TEXT NOT NULL DEFAULT '[]',
    semantic_warnings_json TEXT NOT NULL DEFAULT '[]',
    changed_files_json TEXT NOT NULL DEFAULT '[]',
    provenance_refs_json TEXT NOT NULL DEFAULT '[]',
    checked_at TEXT NOT NULL,
    checked_by TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_validation_results_authoring
  ON validation_results(authoring_id, decision_id, checked_at);
CREATE TABLE IF NOT EXISTS behavior_eval_results (
    eval_id TEXT PRIMARY KEY,
    authoring_id TEXT NOT NULL,
    validation_id TEXT NOT NULL,
    decision_id TEXT NOT NULL,
    packet_id TEXT NOT NULL,
    action_type TEXT NOT NULL,
    outcome TEXT NOT NULL,
    failures_json TEXT NOT NULL DEFAULT '[]',
    warnings_json TEXT NOT NULL DEFAULT '[]',
    contract_eval_json TEXT NOT NULL DEFAULT '{}',
    routing_eval_json TEXT NOT NULL DEFAULT '{}',
    trigger_eval_json TEXT NOT NULL DEFAULT '{}',
    replay_eval_json TEXT NOT NULL DEFAULT '{}',
    contract_snapshot_json TEXT NOT NULL DEFAULT '{}',
    checked_at TEXT NOT NULL,
    checked_by TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_behavior_eval_results_authoring
  ON behavior_eval_results(authoring_id, validation_id, checked_at);
CREATE TABLE IF NOT EXISTS evolution_candidates (
    candidate_id TEXT PRIMARY KEY,
    proposed_action TEXT NOT NULL,
    status TEXT NOT NULL,
    admission_id TEXT NOT NULL,
    source_task_ids_json TEXT NOT NULL DEFAULT '[]',
    target_skill_ids_json TEXT NOT NULL DEFAULT '[]',
    decision_id TEXT NOT NULL,
    decision_snapshot_json TEXT NOT NULL DEFAULT '{}',
    evidence_refs_json TEXT NOT NULL DEFAULT '[]',
    similar_skill_ids_json TEXT NOT NULL DEFAULT '[]',
    recurrence TEXT NOT NULL DEFAULT 'single',
    recurrence_count INTEGER NOT NULL DEFAULT 1,
    merge_key TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    promoted_action_id TEXT,
    rejection_reason TEXT
, last_recheck_result_json TEXT, blocked_reason TEXT, needed_evidence_json TEXT NOT NULL DEFAULT '[]');
CREATE INDEX IF NOT EXISTS idx_candidates_status
  ON evolution_candidates(status, updated_at);
CREATE INDEX IF NOT EXISTS idx_candidates_admission
  ON evolution_candidates(admission_id);
CREATE UNIQUE INDEX IF NOT EXISTS idx_candidates_pending_merge
  ON evolution_candidates(merge_key)
  WHERE status='pending';
CREATE TABLE IF NOT EXISTS evolution_actions (
    action_id TEXT PRIMARY KEY,
    decision_id TEXT NOT NULL,
    trigger_job_id TEXT NOT NULL,
    authoring_id TEXT NOT NULL,
    validation_id TEXT NOT NULL,
    action_type TEXT NOT NULL,
    commit_status TEXT NOT NULL,
    skill_id TEXT,
    parent_skill_ids_json TEXT NOT NULL DEFAULT '[]',
    changed_files_json TEXT NOT NULL DEFAULT '[]',
    evidence_refs_json TEXT NOT NULL DEFAULT '[]',
    staging_dir TEXT NOT NULL,
    active_target_dir TEXT NOT NULL,
    backup_dir TEXT,
    failure_reason TEXT,
    created_at TEXT NOT NULL,
    committed_at TEXT
);
CREATE INDEX IF NOT EXISTS idx_evolution_actions_status
  ON evolution_actions(commit_status, created_at);
CREATE INDEX IF NOT EXISTS idx_evolution_actions_trigger
  ON evolution_actions(trigger_job_id, decision_id, created_at);
CREATE INDEX IF NOT EXISTS idx_evolution_actions_decision_status
  ON evolution_actions(decision_id, commit_status, committed_at);
CREATE TABLE IF NOT EXISTS evolution_action_failures (
    failure_id TEXT PRIMARY KEY,
    action_id TEXT NOT NULL,
    phase TEXT NOT NULL,
    status TEXT NOT NULL,
    error TEXT NOT NULL,
    details_json TEXT NOT NULL DEFAULT '{}',
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_evolution_action_failures_action
  ON evolution_action_failures(action_id, created_at);
CREATE TABLE IF NOT EXISTS trigger_jobs (
    job_id TEXT PRIMARY KEY,
    trigger_type TEXT NOT NULL,
    reason TEXT NOT NULL,
    reason_tags_json TEXT NOT NULL DEFAULT '[]',
    status TEXT NOT NULL,
    scope_json TEXT NOT NULL,
    manifest_watermark INTEGER NOT NULL,
    evidence_profile TEXT NOT NULL,
    subprofile TEXT NOT NULL,
    profile_fallback INTEGER NOT NULL DEFAULT 0,
    idempotency_key TEXT NOT NULL UNIQUE,
    attempts INTEGER NOT NULL DEFAULT 0,
    locked_at TEXT,
    locked_by TEXT,
    created_at TEXT NOT NULL,
    scheduled_at TEXT NOT NULL,
    completed_at TEXT,
    error TEXT,
    result_ref TEXT
);
CREATE INDEX IF NOT EXISTS idx_trigger_jobs_status_sched
  ON trigger_jobs(status, scheduled_at);
CREATE INDEX IF NOT EXISTS idx_trigger_jobs_scope_task
  ON trigger_jobs(trigger_type, reason, status);
CREATE TABLE IF NOT EXISTS trigger_checkpoints (
    checkpoint_name TEXT PRIMARY KEY,
    checkpoint_value TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS quality_signal_index (
  signal_id TEXT PRIMARY KEY,
  merge_key TEXT NOT NULL UNIQUE,
  signal_type TEXT NOT NULL,
  subject_type TEXT NOT NULL,
  subject_id TEXT NOT NULL,
  actionability TEXT NOT NULL,
  evidence_status TEXT NOT NULL,
  ref_id TEXT NOT NULL,
  source_watermark INTEGER,
  signal_write_watermark INTEGER,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_quality_signal_subject
  ON quality_signal_index(subject_type, subject_id);
CREATE INDEX IF NOT EXISTS idx_quality_signal_triggerable
              ON quality_signal_index(
                actionability,
                evidence_status,
                signal_write_watermark
              )
            ;
