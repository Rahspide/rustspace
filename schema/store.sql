-- skillrouter.db schema, dumped from the live OpenSpace database
-- (/data/rustspace/openspace.db, `.schema`). Definitions are verbatim;
-- the only change is the `IF NOT EXISTS` guard on every CREATE. `sqlite_sequence`
-- is omitted: SQLite creates it with the first AUTOINCREMENT table.
CREATE TABLE IF NOT EXISTS skill_records (
    skill_id               TEXT PRIMARY KEY,
    name                   TEXT NOT NULL,
    description            TEXT NOT NULL DEFAULT '',
    path                   TEXT NOT NULL DEFAULT '',
    is_active              INTEGER NOT NULL DEFAULT 1,
    enabled                INTEGER NOT NULL DEFAULT 1,
    trust_state            TEXT NOT NULL DEFAULT 'trusted',
    category               TEXT NOT NULL DEFAULT 'workflow',
    visibility             TEXT NOT NULL DEFAULT 'private',
    creator_id             TEXT NOT NULL DEFAULT '',
    lineage_origin         TEXT NOT NULL DEFAULT 'imported',
    lineage_revision_id    TEXT NOT NULL DEFAULT '',
    lineage_generation     INTEGER NOT NULL DEFAULT 0,
    lineage_parent_revision_ids_json TEXT NOT NULL DEFAULT '[]',
    lineage_source_task_id TEXT,
    lineage_change_summary TEXT NOT NULL DEFAULT '',
    lineage_content_hash   TEXT NOT NULL DEFAULT '',
    lineage_evolution_action_id TEXT,
    lineage_provenance_refs_json TEXT NOT NULL DEFAULT '[]',
    lineage_revision_metadata_json TEXT NOT NULL DEFAULT '{}',
    lineage_content_diff   TEXT NOT NULL DEFAULT '',
    lineage_content_snapshot TEXT NOT NULL DEFAULT '{}',
    lineage_created_at     TEXT NOT NULL,
    lineage_created_by     TEXT NOT NULL DEFAULT '',
    total_selections       INTEGER NOT NULL DEFAULT 0,
    total_applied          INTEGER NOT NULL DEFAULT 0,
    total_completions      INTEGER NOT NULL DEFAULT 0,
    total_fallbacks        INTEGER NOT NULL DEFAULT 0,
    first_seen             TEXT NOT NULL,
    last_updated           TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS skill_lineage_parents (
    skill_id        TEXT NOT NULL
        REFERENCES skill_records(skill_id) ON DELETE CASCADE,
    parent_skill_id TEXT NOT NULL,
    PRIMARY KEY (skill_id, parent_skill_id)
);
CREATE TABLE IF NOT EXISTS execution_analyses (
    id                      INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id                 TEXT NOT NULL UNIQUE,
    timestamp               TEXT NOT NULL,
    task_completed          INTEGER NOT NULL DEFAULT 0,
    execution_note          TEXT NOT NULL DEFAULT '',
    tool_issues             TEXT NOT NULL DEFAULT '[]',
    skill_phase_failed_skill_ids TEXT NOT NULL DEFAULT '[]',
    candidate_for_evolution INTEGER NOT NULL DEFAULT 0,
    evolution_suggestions   TEXT NOT NULL DEFAULT '[]',
    analyzed_by             TEXT NOT NULL DEFAULT '',
    analyzed_at             TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS skill_judgments (
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    analysis_id    INTEGER NOT NULL
        REFERENCES execution_analyses(id) ON DELETE CASCADE,
    skill_id       TEXT NOT NULL,
    skill_applied  INTEGER NOT NULL DEFAULT 0,
    note           TEXT NOT NULL DEFAULT '',
    UNIQUE(analysis_id, skill_id)
);
CREATE TABLE IF NOT EXISTS skill_tool_deps (
    skill_id TEXT NOT NULL
        REFERENCES skill_records(skill_id) ON DELETE CASCADE,
    tool_key TEXT NOT NULL,
    critical INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (skill_id, tool_key)
);
CREATE TABLE IF NOT EXISTS skill_tags (
    skill_id TEXT NOT NULL
        REFERENCES skill_records(skill_id) ON DELETE CASCADE,
    tag      TEXT NOT NULL,
    PRIMARY KEY (skill_id, tag)
);
CREATE TABLE IF NOT EXISTS skill_events (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    skill_id    TEXT NOT NULL,
    skill_name  TEXT NOT NULL DEFAULT '',
    event_type  TEXT NOT NULL,
    source      TEXT NOT NULL DEFAULT '',
    task_id     TEXT NOT NULL DEFAULT '',
    turn_id     TEXT NOT NULL DEFAULT '',
    agent_id    TEXT NOT NULL DEFAULT '',
    query       TEXT NOT NULL DEFAULT '',
    metadata    TEXT NOT NULL DEFAULT '{}',
    created_at  TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS skill_trust_observations (
    id                 INTEGER PRIMARY KEY AUTOINCREMENT,
    skill_id           TEXT NOT NULL
        REFERENCES skill_records(skill_id) ON DELETE CASCADE,
    observation_id     TEXT NOT NULL,
    task_id            TEXT NOT NULL DEFAULT '',
    session_id         TEXT NOT NULL DEFAULT '',
    outcome            TEXT NOT NULL CHECK(outcome IN ('success', 'failure')),
    source             TEXT NOT NULL DEFAULT '',
    evidence_refs_json TEXT NOT NULL DEFAULT '[]',
    created_at         TEXT NOT NULL,
    UNIQUE(skill_id, observation_id)
);
CREATE TABLE IF NOT EXISTS skill_cloud_bindings (
    local_skill_id TEXT PRIMARY KEY,
    cloud_skill_id TEXT UNIQUE,
    local_path TEXT NOT NULL DEFAULT '',
    package_id_at_pull TEXT,
    package_path_at_pull TEXT,
    package_snapshot_version_at_pull TEXT,
    current_package_id TEXT,
    current_package_path TEXT,
    source_cloud_skill_id TEXT,
    manifest_hash TEXT,
    local_content_hash TEXT,
    sync_state TEXT NOT NULL DEFAULT 'clean'
        CHECK(sync_state IN ('clean', 'dirty', 'conflict', 'uploaded', 'metadata_only')),
    last_pulled_at TEXT,
    last_pushed_at TEXT
);
CREATE TABLE IF NOT EXISTS skill_local_classifications (
    local_skill_id TEXT PRIMARY KEY,
    category TEXT NOT NULL
        CHECK(category IN ('workflow', 'tool_guide', 'reference')),
    local_category_path TEXT NOT NULL DEFAULT '',
    classification_confidence REAL,
    classification_rationale TEXT NOT NULL DEFAULT '',
    review_state TEXT NOT NULL DEFAULT 'auto'
        CHECK(review_state IN ('auto', 'needs_review', 'reviewed', 'conflict')),
    evidence_json TEXT NOT NULL DEFAULT '{}',
    updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS package_cache (
    package_id TEXT PRIMARY KEY,
    package_path TEXT NOT NULL DEFAULT '',
    projection_hash TEXT,
    serving_epoch TEXT,
    source_epoch TEXT,
    last_pulled_at TEXT
);
CREATE TABLE IF NOT EXISTS package_path_index (
                snapshot_version TEXT NOT NULL,
                normalized_package_path TEXT NOT NULL,
                package_id TEXT NOT NULL,
                package_path TEXT NOT NULL,
                root_sub_domain_package_id TEXT,
                parent_package_id TEXT,
                package_kind TEXT NOT NULL DEFAULT '',
                can_select_as_upload_target INTEGER NOT NULL DEFAULT 0,
                can_create_child_regular_package INTEGER,
                select_disabled_reason TEXT,
                fetched_from TEXT NOT NULL DEFAULT '',
                fetched_at TEXT,
                PRIMARY KEY (snapshot_version, normalized_package_path, package_id)
            );
CREATE TABLE IF NOT EXISTS tool_quality_records (
    tool_key                TEXT PRIMARY KEY,
    backend                 TEXT NOT NULL,
    server                  TEXT NOT NULL DEFAULT 'default',
    tool_name               TEXT NOT NULL,
    total_calls             INTEGER NOT NULL DEFAULT 0,
    success_count           INTEGER NOT NULL DEFAULT 0,
    total_execution_time_ms REAL    NOT NULL DEFAULT 0.0,
    first_seen              TEXT NOT NULL,
    last_updated            TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS tool_execution_history (
    id                INTEGER PRIMARY KEY AUTOINCREMENT,
    tool_key          TEXT NOT NULL
        REFERENCES tool_quality_records(tool_key) ON DELETE CASCADE,
    timestamp         TEXT NOT NULL,
    success           INTEGER NOT NULL,
    execution_time_ms REAL    NOT NULL DEFAULT 0.0,
    error_message     TEXT
);
CREATE TABLE IF NOT EXISTS tool_quality_meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_sr_category ON skill_records(category);
CREATE INDEX IF NOT EXISTS idx_sr_updated  ON skill_records(last_updated);
CREATE INDEX IF NOT EXISTS idx_sr_active   ON skill_records(is_active);
CREATE INDEX IF NOT EXISTS idx_sr_name     ON skill_records(name);
CREATE INDEX IF NOT EXISTS idx_lp_parent
    ON skill_lineage_parents(parent_skill_id);
CREATE INDEX IF NOT EXISTS idx_ea_task  ON execution_analyses(task_id);
CREATE INDEX IF NOT EXISTS idx_ea_ts    ON execution_analyses(timestamp);
CREATE INDEX IF NOT EXISTS idx_sj_skill    ON skill_judgments(skill_id);
CREATE INDEX IF NOT EXISTS idx_sj_analysis ON skill_judgments(analysis_id);
CREATE INDEX IF NOT EXISTS idx_td_tool ON skill_tool_deps(tool_key);
CREATE INDEX IF NOT EXISTS idx_skill_events_skill
    ON skill_events(skill_id, event_type, created_at);
CREATE INDEX IF NOT EXISTS idx_skill_events_task
    ON skill_events(task_id);
CREATE INDEX IF NOT EXISTS idx_skill_trust_outcome
    ON skill_trust_observations(skill_id, outcome, id);
CREATE INDEX IF NOT EXISTS idx_sr_enabled ON skill_records(enabled);
CREATE INDEX IF NOT EXISTS idx_sr_trust ON skill_records(trust_state);
CREATE INDEX IF NOT EXISTS idx_skill_events_agent ON skill_events(agent_id, turn_id);
CREATE INDEX IF NOT EXISTS idx_skill_cloud_bindings_cloud
    ON skill_cloud_bindings(cloud_skill_id);
CREATE INDEX IF NOT EXISTS idx_package_path_index_package_id_v2
                ON package_path_index(package_id);
CREATE INDEX IF NOT EXISTS idx_package_path_index_selectable_v2
                ON package_path_index(snapshot_version, can_select_as_upload_target);
CREATE INDEX IF NOT EXISTS idx_package_path_index_path_v2
                ON package_path_index(snapshot_version, normalized_package_path);
CREATE INDEX IF NOT EXISTS idx_tqr_backend ON tool_quality_records(backend);
CREATE INDEX IF NOT EXISTS idx_teh_key ON tool_execution_history(tool_key);
CREATE INDEX IF NOT EXISTS idx_teh_ts  ON tool_execution_history(timestamp);
