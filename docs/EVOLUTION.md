English | [简体中文](../zh/EVOLUTION.md) | [Русский](../ru/EVOLUTION.md)

# Skill evolution

Evolution uses task outcomes as input to a reviewable pipeline. It never applies a candidate automatically. `evolution` performs intake only; `evolve --drain` may author and stage validated artifacts; only an explicit `evolve --apply ID|all` changes active files.

## Pipeline

1. **Input and analysis.** `execute_task` records task context. `report_task_result` stores the caller's final outcome, then analysis may extract suggestions. Failed analysis leaves the raw report available for retry. `evolve --drain` retries stale analysis according to `RUSTSPACE_ANALYZE_RETRY_MINUTES`.
2. **Intake and evidence.** Suggestions become idempotent trigger jobs, evidence packets, decisions, and candidates. Intake uses a session/task checkpoint and merge keys to avoid duplicate work. Evidence records link source tasks and captured evidence.
3. **Candidate policy and admission.** FIX targets an existing skill; DERIVED proposes a variant of a parent; CAPTURED proposes a new skill. Triage may reject, defer, or admit. FIX admission requires a named target plus skill-file and lifecycle evidence. DERIVED generally needs parent/divergence evidence. CAPTURED requires source validation and its complete capture/evaluation contract. `evolve --admit ID|all` rechecks admission; `--source-validated` is an explicit operator assertion, not evidence.
4. **Authoring and validation.** `evolve --drain` authors admitted candidates. Validation checks metadata, body, sanitization and action-specific constraints; targets must remain under configured skill roots. FIX preserves frontmatter semantics and constrains size. CAPTURED requires semantic approval before apply. FIX semantic review is optional and warning-only. Behavior evaluation is disabled by default; the built-in worker cannot approve.
5. **Staging.** Artifacts and metadata are written below the evolution storage root in `staging/stage_<id>/`; evidence storage retains authoring, validation, and action records. Review the staged files, validation record, and evidence before applying.
6. **Explicit apply.** `evolve --apply ID|all` checks staged content and the current base hash. FIX writes a backup before replacing `SKILL.md`; create actions refuse an existing destination and install through a temporary sibling directory. A stale base hash refuses the action. Applying does not refresh the search index; run `rustspace index` afterward.
7. **Rollback.** Restore the recorded file backup after stopping writers, then reconcile registry and evidence lineage. Restoring a file alone does not roll database records back. For full rollback restore a consistent database-and-files snapshot and rebuild the index.
8. **Retry analysis.** Stale or failed analyzer rows can be offered again by `evolve --drain`; raw task reports remain stored. A model failure is reported rather than silently promoted.

## Inspect evidence

Use the dashboard's evolution jobs, packets, decisions, candidates, review items, actions, and evidence-reference routes. The evidence database stores links and snapshots used for admission and validation. Dashboard previews enforce allowed-root checks. See [HTTP API](HTTP_API.md) for routes and [Operations](OPERATIONS.md) for backups and scheduled intake.

Neither the index timer nor the evolution timer applies changes. `fix_skill` is a separate direct validated rewrite path and does not use this staged apply process.
