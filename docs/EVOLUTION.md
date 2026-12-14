English | [简体中文](zh/EVOLUTION.md) | [Русский](ru/EVOLUTION.md)

# Skill evolution

Evolution uses task outcomes as input to a reviewable pipeline. It never applies a candidate automatically. Intake runs inside `report_task_result` (`src/mcp.rs:533,546`): the report upgrades the analysis row and immediately writes the trigger job, packet, and candidate. `evolve --drain` retries stale analysis and authors admitted candidates; only an explicit `evolve --apply ID|all` changes active files.

## Pipeline

1. **Input and analysis.** `execute_task` records task context. `report_task_result` stores the caller's final outcome, then runs the analyzer synchronously and, when the row now carries suggestions, calls `drain_task` for that task. Failed analysis leaves the raw report available for retry. `evolve --drain` retries stale analysis according to `RUSTSPACE_ANALYZE_RETRY_MINUTES`; it does not create packets for tasks the reporter never analyzed.
2. **Intake and evidence.** Intake is the tail of `report_task_result`, not a step of `evolve --drain`. Suggestions become idempotent trigger jobs, evidence packets, decisions, and candidates. Intake uses a session/task checkpoint and merge keys to avoid duplicate work. Evidence records link source tasks and captured evidence.
3. **Candidate policy and admission.** FIX targets an existing skill; DERIVED proposes a variant of a parent; CAPTURED proposes a new skill. Triage may reject, defer, or admit. FIX admission requires a named target plus skill-file and lifecycle evidence. DERIVED needs parent/divergence evidence: the analyzer records the parent difference in the suggestion's structural `divergence` field, and the gate reads that field, not the free-text summary. CAPTURED requires source validation and its complete capture/evaluation contract. `evolve --admit ID|all` rechecks admission; `--source-validated` is an explicit operator assertion, not evidence. Naming one candidate (`--admit ID`) is itself the operator's override: its gates are kept on the admission row as warnings, and the candidate is set to `awaiting_authoring` whatever `blocked_reason` it waited at, so the next `--drain` authors it. `--admit all` keeps every gate and can only take candidates parked for a provisional-evolution reason.
4. **Authoring and validation.** `evolve --drain` authors admitted candidates. Validation checks metadata, body, sanitization and action-specific constraints; targets must remain under configured skill roots. FIX preserves frontmatter semantics and constrains size. CAPTURED requires semantic approval before apply. FIX semantic review is optional and warning-only. Behavior evaluation is disabled by default; the built-in worker cannot approve.
5. **Staging.** Artifacts and metadata are written below the evolution storage root in `staging/stage_<id>/`; evidence storage retains authoring, validation, and action records. Review the staged files, validation record, and evidence before applying.
6. **Explicit apply.** `evolve --apply ID|all` checks staged content and the current base hash. FIX writes a backup before replacing `SKILL.md`; create actions refuse an existing destination and install through a temporary sibling directory. A stale base hash refuses the action. Applying does not refresh the search index; run `rustspace index` afterward.
7. **Rollback.** Restore the recorded file backup after stopping writers, then reconcile registry and evidence lineage. Restoring a file alone does not roll database records back. For full rollback restore a consistent database-and-files snapshot and rebuild the index.
8. **Retry analysis.** Stale or failed analyzer rows can be offered again by `evolve --drain`; raw task reports remain stored. A model failure is reported rather than silently promoted.

## Inspect evidence

Use the dashboard's evolution jobs, packets, decisions, candidates, review items, actions, and evidence-reference routes. The evidence database stores links and snapshots used for admission and validation. Dashboard previews enforce allowed-root checks. See [HTTP API](HTTP_API.md) for routes and [Operations](OPERATIONS.md) for backups and scheduled intake.

Neither the index timer nor the evolution timer applies changes. `fix_skill` is a separate direct validated rewrite path and does not use this staged apply process.

## Records and state transitions

The legacy store holds skill registry rows, task events, and analysis results. The evidence store tracks trigger jobs, evidence packets, candidate proposals, admission decisions, validation outcomes, and action history. Those records retain provenance so a reviewer can trace an artifact back to task observations and source files. Consult `schema/store.sql` and `schema/evidence.sql` for the deployed column definitions; the evidence schema owns evolution-specific persistence.

A trigger job progresses through intake and packet/candidate creation; duplicate task/session inputs are checkpointed and deduplicated. Candidate decisions can remain pending, be admitted, deferred, or rejected according to type-specific gates. Authoring produces a validation result and a staged action. Apply records success or refusal after checking the base state. A blocked candidate remains inspectable with its decision and reason; correcting inputs and rerunning intake/admission can produce a new outcome rather than bypassing the gate.

## Gates and evidence

Admission is deterministic and its failures are named tokens the operator can grep for. A FIX candidate needs five references (`src/evolution_triage.rs:748-762`): `missing_target_skill`, `missing_skill_file_ref`, `missing_skill_lifecycle_ref`, `missing_failure_evidence`, and the per-target `unknown_target_skill:<id>`. A DERIVED candidate needs `missing_parent_skill`, `missing_parent_skill_file_ref`, or `unknown_parent_skill:<id>`. A CAPTURED candidate needs `missing_capture_contract` plus the contract's own field tokens. Any of them parks the candidate as `admission_rejected` with the tokens in `needed_evidence_json`; `evolve --admit` rechecks and reports `selected`, `admitted`, `refused`.

Authoring validation names its failures the same way. The deterministic ones are `missing_intent_spec`, `missing_eval_plan`, `missing_positive_trigger_queries`, `missing_negative_trigger_queries`, `missing_success_criteria`, and the per-action statements: `missing_parent_difference` for DERIVED, `missing_observed_pattern` and `missing_generalization_boundary` for CAPTURED. Frontmatter faults are `frontmatter_missing`, `frontmatter_unterminated`, `frontmatter_key_dropped:<key>`, `skill_name_changed:<old>-><new>`, `content_shrank`, `content_grew`, `secret_in_proposed_content`. The reject row keeps the whole list in `validation_results.deterministic_failures_json`, so a rejected candidate is diagnosable without the model's text.

The authoring prompt carries one finalization JSON example per action type, generated from the same field list the validator reads, so the example and the gates cannot drift apart. A staged action's `changed_files_json` (exposed as `changed_files` on the action and validation rows) names what the model wrote relative to the skill root — `["SKILL.md"]` for FIX and DERIVED, the new file set for CAPTURED. Review it together with `staging_dir`, `base_sha256`, and `staged_sha256` before applying.

FIX changes an existing target and needs an identified skill plus skill-file and lifecycle evidence. DERIVED links a proposed specialization to its parent and requires parent/divergence support. CAPTURED introduces a new skill and must satisfy the capture contract, including source validation and evaluation evidence. The `--source-validated` option records an operator assertion; it does not manufacture source evidence. Review the candidate type, packet references, admission decision, and required evidence before enabling authoring.

Authoring validates frontmatter, body shape, sanitization, size or action constraints, and configured-root boundaries. FIX semantic review is opt-in and warning-only; CAPTURED requires semantic approval before apply. Behavior evaluation is opt-in, and the built-in worker cannot approve its own output. A failed gate leaves the proposal available for diagnosis; do not infer approval from a staged file alone.

The evidence database records decisions, validation, and actions; the legacy store retains skill/task lineage. Dashboard pages and evidence-reference API routes provide review views. See [HTTP API](HTTP_API.md), [Dashboard](DASHBOARD.md), and the schemas under `schema/` for the corresponding records. Keep report IDs and validation outcomes with operational change records.

## Stale and failed analysis

Task outcome persistence precedes model analysis. Rows whose analysis failed or is stale remain eligible for retry after `RUSTSPACE_ANALYZE_RETRY_MINUTES`; `evolve --drain` retries stale work before processing candidates. Inspect the task report and analysis error, confirm model endpoint and credentials, then rerun the drain. Repeated retries do not prove a suggestion: admission and authoring gates still apply.

## Apply and rollback discipline

Before `evolve --apply`, review the exact staged file, candidate decision, validation result, allowed target path, and base hash. Apply refuses stale content or a conflicting destination. FIX writes a timestamped backup before replacement; create actions install via a temporary sibling and refuse an existing destination. Save database and skill-root backups before a multi-file operational change. To roll back, stop competing writers, restore the matching file backup, then restore consistent database snapshots if lineage must also be reversed. Reindex after either apply or restore to reconcile search data.

The scheduled evolution service runs drain/authoring only. It cannot change active skill files. Only an operator-issued explicit apply command crosses the staging boundary.
